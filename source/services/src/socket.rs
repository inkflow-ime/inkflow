//! One duplex connection owned by a single live plugin instance.
use super::{POOL, SLOTS, connections};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value as V, json};
use std::{path::Path, time::Duration};
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{
        Message, client::IntoClientRequest, http::HeaderName, protocol::WebSocketConfig,
    },
};
pub struct Socket {
    name: String,
    task: JoinHandle<()>,
    send: mpsc::Sender<Message>,
    events: mpsc::Receiver<V>,
}
impl Drop for Socket {
    fn drop(&mut self) {
        self.task.abort()
    }
}
pub fn valid_url(url: &str) -> bool {
    (url.starts_with("wss://") || url.starts_with("ws://")) && url.into_client_request().is_ok()
}
async fn run(
    endpoint: V,
    config: V,
    mut rx: mpsc::Receiver<Message>,
    tx: &mpsc::Sender<V>,
) -> Result<(), &'static str> {
    let url = endpoint["url"].as_str().ok_or("invalid_endpoint")?;
    let mut req = url.into_client_request().map_err(|_| "invalid_endpoint")?;
    if config["url"] == url {
        for (k, v) in config["headers"].as_object().into_iter().flatten() {
            let header = HeaderName::from_bytes(k.as_bytes()).map_err(|_| "invalid_header")?;
            let value = v
                .as_str()
                .ok_or("invalid_header")?
                .parse()
                .map_err(|_| "invalid_header")?;
            req.headers_mut().insert(header, value);
        }
    } else if endpoint["requiresConnection"] == true {
        return Err("connection_missing");
    }
    let _permit = SLOTS.try_acquire().map_err(|_| "connection_busy")?;
    let limits = WebSocketConfig::default()
        .max_message_size(Some(1 << 20))
        .max_frame_size(Some(1 << 20));
    let wait = Duration::from_millis(
        endpoint["timeout_ms"]
            .as_u64()
            .unwrap_or(10000)
            .clamp(100, 30000),
    );
    let (mut ws, _) = timeout(wait, connect_async_with_config(req, Some(limits), true))
        .await
        .map_err(|_| "connect_timeout")?
        .map_err(|_| "handshake_failed")?;
    tx.send(json!({"type":"socket.open"}))
        .await
        .map_err(|_| "cancelled")?;
    loop {
        tokio::select! {
            out=rx.recv()=>{
                let Some(msg)=out else{return Ok(())};
                let closing=msg.is_close();
                timeout(wait,ws.send(msg)).await.map_err(|_|"send_timeout")?.map_err(|_|"outcome_unknown")?;
                if closing{return Ok(())}
            }
            frame=ws.next()=>{
                let Some(msg)=frame else{return Err("connection_lost")};
                let event=match msg.map_err(|_|"connection_lost")?{
                    Message::Text(text)=>json!({"type":"socket.text","body":text.as_str()}),
                    Message::Binary(bytes)=>json!({"type":"socket.binary","base64":STANDARD.encode(&bytes)}),
                    Message::Close(_)=>{let _=ws.flush().await;return Ok(())}
                    Message::Ping(_)=>{ws.flush().await.map_err(|_|"connection_lost")?;continue}
                    _=>continue,
                };
                tx.send(event).await.map_err(|_|"cancelled")?;
            }
        }
    }
}
impl Socket {
    pub fn open(work: &Path, source: &V, name: &str) -> Result<Self, &'static str> {
        let endpoint = source["sockets"]
            .get(name)
            .ok_or("invalid_endpoint")?
            .clone();
        let config = connections(work)["plugins"]
            [source["id"].as_str().ok_or("invalid_project")?][name]
            .clone();
        let config =
            if config["install"].is_string() && config["install"] == source["$object"]["install"] {
                config
            } else {
                V::Null
            };
        let (send, rx) = mpsc::channel(8);
        let (tx, events) = mpsc::channel(8);
        let task = POOL.as_ref().ok_or("runtime")?.spawn(async move {
            let event = match run(endpoint, config, rx, &tx).await {
                Ok(()) => json!({"type":"socket.closed"}),
                Err(reason) => json!({"type":"socket.failed","reason":reason}),
            };
            let _ = tx.send(event).await;
        });
        Ok(Self {
            name: name.into(),
            task,
            send,
            events,
        })
    }
    pub fn send(&self, cmd: &V, bytes: Option<Vec<u8>>) -> Result<(), &'static str> {
        let msg = if let Some(s) = cmd["text"].as_str() {
            Message::Text(s.to_owned().into())
        } else if let Some(s) = cmd["base64"].as_str() {
            Message::Binary(STANDARD.decode(s).map_err(|_| "invalid_base64")?.into())
        } else if cmd["audio"] == true {
            let data = bytes.ok_or("missing_audio")?;
            if data.len() > 1 << 20 {
                return Err("frame_limit");
            }
            Message::Binary(data.into())
        } else if cmd["close"] == true {
            Message::Close(None)
        } else {
            return Err("invalid_frame");
        };
        self.send.try_send(msg).map_err(|_| "backpressure")
    }
    pub fn poll(&mut self) -> Option<V> {
        let mut event = match self.events.try_recv() {
            Ok(e) => e,
            Err(mpsc::error::TryRecvError::Empty) => return None,
            Err(_) => json!({"type":"socket.failed","reason":"connection_lost"}),
        };
        event["name"] = json!(self.name);
        Some(event)
    }
}
