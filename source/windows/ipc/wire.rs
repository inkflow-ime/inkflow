use inkflow_core::session::{self, KeyResult, Page};

#[allow(dead_code)]
#[path = "../../bindings/generated/pipe.rs"]
mod protocol;
pub use protocol::*;

pub struct Key {
    pub before_cursor: String,
    pub code: u32,
    pub command: String,
    pub token: u64,
    pub row: u32,
    pub private: bool,
    pub flags: u32,
    pub paired: bool,
}

pub fn context(mut reader: impl std::io::Read) -> Option<(String, u64, u8)> {
    let mut header = [0; 14];
    reader.read_exact(&mut header).ok()?;
    if &header[..4] != CONTEXT || header[4] > 128 {
        return None;
    }
    let source = u64::from_le_bytes(header[6..].try_into().ok()?);
    if source == 0 || !matches!(header[5], ROLE_INPUT | ROLE_FEEDBACK | ROLE_PLUGIN) {
        return None;
    }
    let mut app = vec![0; header[4] as usize];
    reader.read_exact(&mut app).ok()?;
    let app = String::from_utf8(app).ok()?;
    (app.is_empty() || inkflow_core::valid_app(&app)).then_some((app, source, header[5]))
}

pub fn request(bytes: &[u8; REQUEST]) -> Option<(Key, usize)> {
    if bytes[20] > 7 {
        return None;
    }
    let key = Key {
        command: String::new(),
        before_cursor: String::new(),
        code: u32::from_le_bytes(bytes[4..8].try_into().ok()?),
        token: u64::from_le_bytes(bytes[8..16].try_into().ok()?),
        row: u32::from_le_bytes(bytes[16..20].try_into().ok()?),
        private: bytes[20] & 1 != 0,
        flags: u32::from_le_bytes(bytes[21..25].try_into().ok()?) | u32::from(bytes[20] & 2 != 0),
        paired: bytes[20] & 4 != 0,
    };
    if key.flags & 0xfff2 != 0
        || (key.flags & 4 != 0 && key.flags & 8 == 0)
        || (key.code >= 65536 && key.code < 0x1000000 && key.flags != 0)
    {
        return None;
    }
    let valid = match key.code {
        session::PREV | session::NEXT => key.row == 0,
        COMMITTED => (1..=65536).contains(&key.row) && key.token == 0 && bytes[20] == 0,
        FOCUS | BLUR | MODE_ZH | MODE_EN | TEXT_PRESS | DELETE_PRESS | ENTER_PRESS => {
            key.row == 0 && key.token == 0 && bytes[20] == 0
        }
        EDIT_CONTROL => key.token == 0 && key.row == 1 && bytes[20] == 0,
        PLUGIN_OFFERS => key.token == 0 && key.row == 0 && bytes[20] == 0,
        EDIT_ATTACH => key.token != 0 && key.token & 3 == 0 && key.row == 0 && bytes[20] == 0,
        PLUGIN_COMMAND => key.token == 0 && (1..=512).contains(&key.row) && bytes[20] == 0,
        session::DRAFT_KEY => {
            key.token == 0
                && !key.private
                && matches!(key.row,32..=126|session::UP..=session::ENTER)
        }
        session::FINAL_TEXT => {
            key.token == 0
                && !key.private
                && (1..=session::COMMAND_BYTES).contains(&(key.row as usize))
        }
        session::UI => key.token != 0 && (1..=session::COMMAND_BYTES).contains(&(key.row as usize)),
        session::DELIVERED => key.row <= 3 && key.token != 0 && !key.private,
        session::OFFER => key.row == 0 && key.token == 0 && !key.private,
        session::POLL => key.row == 0 && key.token != 0,
        session::PICK | session::HIGHLIGHT => {
            key.row < session::MAX_CANDIDATES as u32 && key.token != 0
        }
        session::REMOVE | session::FIRST | session::LAST => {
            key.row < session::MAX_CANDIDATES as u32 && key.token != 0
        }
        session::ROUTING => key.row == 0 && key.token == 0,
        session::ACTION_FIRST..=session::ACTION_LAST => {
            key.row == 0 && key.token != 0 && !key.private
        }
        32..=126
        | 0x10000a0..=0x100d7ff
        | 0x100e000..=0x110ffff
        | session::UP..=session::ENTER
        | session::FINISH
        | session::PUNCT
        | session::WIDTH
        | session::EXPAND..=session::SYLLABLE_RIGHT
        | session::F1..=session::F8
        | session::COMMIT_RAW
        | session::ERASE_SYLLABLE => key.row == 0 && key.token == 0,
        _ => false,
    };
    let before = u16::from_le_bytes(bytes[25..27].try_into().ok()?) as usize;
    if before != 0 && (key.private || before > 1024 || !matches!(key.code,
        33..=126 | 0x10000a0..=0x100d7ff | 0x100e000..=0x110ffff))
    {
        return None;
    }
    (&bytes[..4] == MAGIC && valid).then_some((key, before))
}

pub fn empty() -> Vec<u8> {
    [MAGIC.as_slice(), &[0; 4]].concat()
}

// The last section is independently decodable by the renderer. It omits the
// committed text and engine token. All strings have a u16 length in UTF-16 units.
pub fn reply(
    page: &Page,
    result: &KeyResult,
    trailing: u16,
    routes: &str,
    serial: u32,
    receipt:u64,
) -> Option<Vec<u8>> {
    let caret = page.display.get(..page.caret)?.encode_utf16().count();
    let anchor = page.display.get(..page.focus_end)?.encode_utf16().count();
    let mut bytes = Vec::with_capacity(256);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&serial.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(routes.len()).ok()?.to_le_bytes());
    bytes.extend_from_slice(routes.as_bytes());
    bytes.extend_from_slice(&page.token.to_le_bytes());
    bytes.extend_from_slice(&receipt.to_le_bytes());
    // Keep navigation outside the theme payload. The page number supplies has-prev.
    let actions = page
        .actions
        .get(page.selected as usize)
        .copied()
        .unwrap_or(0) as u16;
    let mut flags = actions << ACTION_SHIFT;
    if page.resuming {
        flags |= RESUMING;
    }
    if page.pending {
        flags |= PENDING;
    }
    if page.composing {
        flags |= COMPOSING;
    }
    if result.handled {
        flags |= HANDLED;
    }
    if page.has_next {
        flags |= HAS_NEXT;
    }
    if page.tool != 0 {
        flags |= TOOL;
    }
    if page.url {
        flags |= URL;
    }
    for bits in page.continuation() {
        bytes.extend_from_slice(&bits.to_le_bytes());
    }
    bytes.extend_from_slice(&flags.to_le_bytes());
    bytes.extend_from_slice(&trailing.to_le_bytes());
    bytes.extend_from_slice(&u16::try_from(caret).ok()?.to_le_bytes());
    bytes.extend_from_slice(&u16::try_from(anchor).ok()?.to_le_bytes());
    bytes.extend_from_slice(&(page.button_count() as u16).to_le_bytes());
    string(&mut bytes, page.status())?;
    string(&mut bytes, &page.display)?;
    string(&mut bytes, result.commit.as_deref().unwrap_or(""))?;
    bytes.extend_from_slice(&(page.selected as u16).to_le_bytes());
    bytes.extend_from_slice(&(page.words.len() as u16).to_le_bytes());
    bytes.extend_from_slice(&(1 + page.offset / page.size.max(1)).to_le_bytes());
    string(&mut bytes, &page.details.to_string())?;
    for (word, note) in page.words.iter().zip(&page.annotations) {
        string(&mut bytes, word)?;
        string(&mut bytes, note)?;
    }
    let size = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    Some(bytes)
}

fn string(bytes: &mut Vec<u8>, s: &str) -> Option<()> {
    let len = u16::try_from(s.encode_utf16().count()).ok()?;
    if bytes.len() + 2 + 2 * usize::from(len) > MAX_BYTES || s.contains('\0') {
        return None;
    }
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    Some(())
}
