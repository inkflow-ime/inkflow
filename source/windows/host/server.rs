use super::{Runtime, Session, sample, wire};
use inkflow_core::session::{Edit, Events};
use std::sync::Arc;
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Write},
    rc::Rc,
    sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel},
    thread,
    time::{Duration, Instant},
};

// A dedicated connection owns at most one edit. Never queue controls behind
// engine I/O, and never grant this connection access to a composition or editor.
fn plugins(
    file: &mut File,
    events: &Events,
    source: u64,
    app: &str,
    connection: u64,
) -> Option<()> {
    let mut edit: Option<Edit> = None;
    let mut bytes = [0; wire::REQUEST];
    while file.read_exact(&mut bytes).is_ok() {
        let (key, 0) = wire::request(&bytes)? else { return None };
        if !matches!(
            key.code,
            wire::PLUGIN_OFFERS | wire::PLUGIN_COMMAND | wire::EDIT_ATTACH | wire::EDIT_CONTROL
        ) || (edit.is_some() && key.code != wire::EDIT_CONTROL)
        {
            return None;
        }
        let mut payload = vec![0; key.row as usize];
        file.read_exact(&mut payload).ok()?;
        let command = std::str::from_utf8(&payload).ok()?;
        let mut data = Vec::new();
        let ok = match key.code {
            wire::PLUGIN_OFFERS => {
                if let Some(snapshot) = events.offers(source, app, connection) {
                    data = snapshot.into_bytes();
                    true
                } else {
                    false
                }
            }
            wire::EDIT_CONTROL => {
                let ticket = edit.as_ref()?;
                match command.as_bytes() {
                    [b'P'] => {
                        data = ticket.poll()?;
                        if data.first() == Some(&3) {
                            let permit = ticket.delivery_revision()?;
                            data.extend_from_slice(permit.as_bytes());
                        }
                        true
                    }
                    [b'V'] => {
                        data = ticket.delivery_revision()?.into_bytes();
                        true
                    }
                    [op @ (b'U' | b'S' | b'C')] => ticket.signal(*op),
                    _ => return None,
                }
            }
            wire::EDIT_ATTACH => {
                edit = events.attach(source, app, connection, key.token);
                edit.is_some()
            }
            wire::PLUGIN_COMMAND if command.split('/').nth(1)? == app => {
                events.route(source, command, true)
            }
            _ => return None,
        };
        if data.len() + 9 > wire::MAX_BYTES {
            return None;
        }
        let size = (1 + data.len() as u32).to_le_bytes();
        file.write_all(&[wire::MAGIC.as_slice(), &size, &[u8::from(ok)], &data].concat())
            .ok()?;
    }
    Some(())
}

fn dispatch(session: &mut Session, key: wire::Key) -> Option<Vec<u8>> {
    if !session.page.composing && key.token == 0 {
        session.set_private(key.private);
    }
    if key.code == inkflow_core::session::ROUTING {
        return wire::reply(
            &session.page,
            &Default::default(),
            0,
            &session.routing(),
            session.routing_serial(),session.receipt_id(),
        );
    }
    if key.code == inkflow_core::session::DELIVERED {
        match key.row {
            0 => session.acknowledge(key.token),
            1 => session.failed_delivery(key.token, "failed"),
            2 => session.failed_delivery(key.token, "partial"),
            _ => session.failed_delivery(key.token, "unknown"),
        }
        return wire::reply(
            &session.page,
            &Default::default(),
            0,
            &session.routing(),
            session.routing_serial(),session.receipt_id(),
        );
    }
    if key.code == inkflow_core::session::FINAL_TEXT {
        if key.private || key.command.contains('\0') {
            return None;
        }
        let result = session.final_text(key.command).ok()?;
        return wire::reply(
            &session.page,
            &result,
            0,
            &session.routing(),
            session.routing_serial(),session.receipt_id(),
        );
    }
    let reply = if key.code == inkflow_core::session::DRAFT_KEY {
        session.draft_key(key.row)
    } else if key.code == inkflow_core::session::UI {
        session.ui_command(key.token, &key.command)
    } else {
        session.live_input(key.code, key.flags, key.token, key.row, &key.before_cursor)
    };
    let mut result = match reply {
        Ok(result) => result,
        Err(5) => return Some(wire::empty()),
        Err(_) => return None,
    };
    let trailing = if key.code != inkflow_core::session::DRAFT_KEY && (key.paired || session.pending_pair()) && !key.private {
        let bytes = session.complete_pair(key.code, &mut result);
        if bytes == 0 {0} else {
            let text = result.commit.as_deref()?;
            u16::try_from(text.get(text.len().checked_sub(bytes)?..)?.encode_utf16().count()).ok()?
        }
    } else {
        0
    };
    wire::reply(
        &session.page,
        &result,
        trailing,
        &session.routing(),
        session.routing_serial(),session.receipt_id(),
    )
}

enum Message {
    Open(u64, String, u64),
    Feedback(u64, String, u32, u32),
    Key(u64, wire::Key, Instant, SyncSender<Option<Vec<u8>>>),
    Closed(u64),
}

fn client(mut file: File, id: u64, sender: SyncSender<Message>, events: Option<Arc<Events>>) {
    let Some((app, source, role)) = wire::context(&mut file) else {
        return;
    };
    if role == wire::ROLE_PLUGIN {
        if let Some(events) = events {
            let _ = plugins(&mut file, &events, source, &app, id);
            events.disconnect(id);
        }
        return;
    }
    let feedback = role == wire::ROLE_FEEDBACK;
    if !feedback && sender.send(Message::Open(id, app.clone(), source)).is_err() {
        return;
    }
    let (tx, rx) = sync_channel(1);
    let mut request = [0u8; wire::REQUEST];
    let mut bound = false;
    while file.read_exact(&mut request).is_ok() {
        // Leave room for the reply within the client's 200 ms transfer limit.
        let deadline = Instant::now() + Duration::from_millis(170);
        let Some((mut key, before)) = wire::request(&request) else {
            break;
        };
        let notice = matches!(
            key.code,
            wire::FOCUS
                | wire::COMMITTED
                | wire::BLUR
                | wire::MODE_ZH
                | wire::MODE_EN
                | wire::ENTER_PRESS
                | wire::DELETE_PRESS
                | wire::TEXT_PRESS
        );
        if feedback != notice
            || matches!(
                key.code,
                wire::PLUGIN_OFFERS | wire::PLUGIN_COMMAND | wire::EDIT_ATTACH | wire::EDIT_CONTROL
            )
        {
            break;
        }
        if feedback {
            // One foreground source per feedback connection. Reject a second
            // bind, or any notification arriving before the initial focus.
            if bound != (key.code != wire::FOCUS) {
                break;
            }
            if sender
                .send(Message::Feedback(source, app.clone(), key.code, key.row))
                .is_err()
            {
                break;
            }
            bound = key.code != wire::BLUR;
            if file.write_all(&wire::empty()).is_err() || !bound {
                break;
            }
            continue;
        }
        if before != 0 {
            let mut bytes = vec![0; before];
            if file.read_exact(&mut bytes).is_err() {
                break;
            }
            let Ok(text) = String::from_utf8(bytes) else { break };
            if text.contains('\0') || text.chars().count() > 256 {
                break;
            }
            key.before_cursor = text;
        } else if matches!(
            key.code,
            inkflow_core::session::UI | inkflow_core::session::FINAL_TEXT
        ) {
            let mut bytes = vec![0; key.row as usize];
            if file.read_exact(&mut bytes).is_err() {
                break;
            }
            let Ok(text) = String::from_utf8(bytes) else {
                break;
            };
            key.command = text;
        }
        if sender
            .try_send(Message::Key(id, key, deadline, tx.clone()))
            .is_err()
        {
            sample::send(wire::SAMPLE_QUEUE_FULL, 1);
            break;
        }
        let Ok(Some(bytes)) = rx.recv_timeout(
            deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(10),
        ) else {
            if Instant::now() >= deadline {
                sample::send(wire::SAMPLE_TIMEOUT, 1);
            }
            break;
        };
        if file.write_all(&bytes).is_err() {
            break;
        }
    }
    if !feedback {
        let _ = sender.send(Message::Closed(id));
    } else if bound {
        let _ = sender.send(Message::Feedback(source, app, wire::BLUR, 0));
    }
}

pub fn run(rt: Rc<Runtime>) -> io::Result<()> {
    rt.notify_routes(super::listener::route_counter()?);
    let (tx, rx) = sync_channel(64);
    let events = rt.plugin_client();
    let listener = thread::spawn(move || {
        super::listener::accept(wire::PIPE_VERSION, move |file, id| {
            client(file, id, tx.clone(), events.clone())
        })
    });
    serve_input(rt,rx);
    listener
        .join()
        .map_err(|_| io::Error::other("pipe listener failed"))?
}

fn serve_input(rt: Rc<Runtime>, rx: std::sync::mpsc::Receiver<Message>) {
    let mut sessions = HashMap::<u64, Session>::new();
    // Match the shared core's 30s idle policy. Sleep without a periodic
    // wakeup after trimming. Session::idle preserves unfinished compositions.
    let mut rest_at: Option<Instant> = None;
    loop {
        // Focus and feedback messages do not extend the dictionary lifetime.
        let message = if let Some(due) = rest_at {
            if Instant::now() >= due {
                for session in sessions.values_mut() {
                    session.idle();
                }
                rest_at = None;
                continue;
            }
            match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            let Ok(message) = rx.recv() else { break };
            message
        };
        match message {
            Message::Feedback(source, app, code, count) => {
                use inkflow_core::session::Event;
                match code {
                    wire::FOCUS => rt.focus_events(source, &app),
                    wire::BLUR => rt.blur_events(source),
                    wire::COMMITTED => rt.publish(source, Event::Committed(count)),
                    wire::MODE_ZH => rt.publish(source, Event::Chinese),
                    wire::MODE_EN => rt.publish(source, Event::English),
                    wire::ENTER_PRESS => rt.publish(source, Event::Enter),
                    wire::DELETE_PRESS => rt.publish(source, Event::Delete),
                    wire::TEXT_PRESS => rt.publish(source, Event::Typing),
                    _ => unreachable!(),
                }
            }

            Message::Open(id, app, source) => {
                let mut session = Session::new(rt.clone());
                session.bind_source(&app, source);
                sessions.insert(id, session);
            }
            Message::Closed(id) => {
                sessions.remove(&id);
                if sessions.is_empty() {
                    rest_at = None;
                }
            }
            Message::Key(id, key, deadline, tx) => {
                let reply = if Instant::now() >= deadline {
                    None
                } else {
                    sessions.get_mut(&id).and_then(|s| dispatch(s,key))
                };
                let _ = tx.send(reply);
                rest_at = Some(Instant::now() + Duration::from_secs(30));
            }
        }
    }
}
