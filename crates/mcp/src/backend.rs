//! Where MCP tool calls end up: a control-channel method call.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::{Value, json};

/// WHIQ: the state of the open document, kept after every call so it can be auto-saved from
/// another thread (SIGTERM, eviction) without asking the busy worker.
#[derive(Clone, Debug)]
pub struct DocSnapshot {
    /// Identifies the document (a new or reopened one has another).
    pub uid: u64,
    pub wb: std::sync::Arc<gridcraft_engine::model::Workbook>,
    pub title: String,
    pub path: Option<String>,
    pub dirty: bool,
    pub cells: u64,
    /// WHIQ (item 76): what the cells in memory take (a sheet not loaded, or moved to disk, takes nothing), and the session's action
    /// journal (the active document's snapshot only), for `server_status`'s room.
    pub resident_bytes: u64,
    pub journal_bytes: u64,
    pub sheets: Vec<String>,
    /// WHIQ: the document handle calls name it by (`document: "doc-7"`).
    pub handle: String,
    /// WHIQ: every open document (the active one included), for server_status.
    pub open: Vec<OpenDoc>,
    /// WHIQ: the other open documents as they stand (their own `others` empty), so auto-save
    /// covers every workbook with unsaved work, not only the active one.
    pub others: Vec<DocSnapshot>,
}

impl DocSnapshot {
    /// The active document and every other open one.
    pub fn all(&self) -> impl Iterator<Item = &DocSnapshot> {
        std::iter::once(self).chain(self.others.iter())
    }
}

/// WHIQ (item 29.8): what an answer's `documents_touched` is worked out from — each open document's handle, file, revision (bumped by
/// every change) and saves (bumped by every save to its file).
#[derive(Clone, Debug, PartialEq)]
pub struct DocState {
    pub handle: String,
    pub path: Option<String>,
    pub revision: u64,
    pub saves: u64,
}

/// WHIQ: an open document as server_status lists it.
#[derive(Clone, Debug)]
pub struct OpenDoc {
    pub handle: String,
    pub title: String,
    pub path: Option<String>,
    pub dirty: bool,
    pub active: bool,
}

/// WHIQ: the handle of the document with this uid.
pub fn handle_of(uid: u64) -> String {
    format!("doc-{uid}")
}

/// Something that answers control-channel methods (`engine.execute`, `engine.commands`,
/// `document.inspect`, `sheet.read`, `ui.screenshot`, …).
pub trait Backend {
    /// Call one method. `Ok` carries the `result`, `Err` the error message.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String>;
    /// True when a real UI is attached (`ui.screenshot` and dialogs work).
    fn has_ui(&self) -> bool;
    /// Short human description ("headless", "connected to 127.0.0.1:7979").
    fn describe(&self) -> String;
    /// WHIQ (item 76): what the engine had to say between commands (memory pressure: the journal let go, a sheet that could not
    /// leave memory), taken once, for the answer's warnings. A desktop app shows them itself.
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// WHIQ: the active document as it stands (`None` when the backend can't say).
    fn snapshot(&self) -> Option<DocSnapshot> {
        None
    }
    /// WHIQ: the user name comments, notes and saves carry from now on; returns the previous one.
    fn set_user(&mut self, _name: &str) -> Option<String> {
        None
    }
    /// WHIQ: record `name` as the workbook's last modifier (and author when it has none) before
    /// a save.
    fn stamp_author(&mut self, _name: &str) {}
    /// WHIQ: close every document and start over with a blank one (eviction frees the memory).
    fn reset(&mut self) {}
    /// WHIQ: whether documents have handles here (the headless server; a running app has none).
    fn has_handles(&self) -> bool {
        false
    }
    /// WHIQ (item 29.8): every open document's state (none where the backend cannot say).
    fn doc_states(&self) -> Vec<DocState> {
        vec![]
    }
    /// WHIQ: the handle of the active document (`None` when the backend has no handles).
    fn active_document(&self) -> Option<String> {
        None
    }
    /// WHIQ: make the document with this handle the active one. `Err` carries the handles that
    /// are open (empty when the backend has no handles).
    fn select_document(&mut self, _handle: &str) -> Result<(), Vec<String>> {
        Err(vec![])
    }
    /// WHIQ: remember where the active workbook stands, for a `batch` (or one call) that is undone
    /// as a whole when it fails. Marks nest: each one is closed by one [`Backend::end_batch`] or
    /// [`Backend::end_call`], innermost first. False when the backend cannot roll back.
    fn begin_batch(&mut self) -> bool {
        false
    }
    /// WHIQ: end a `batch`: `keep` true makes its changes one undo step (`label`), false puts the
    /// workbook back as it was at [`Backend::begin_batch`]. True when that was done.
    fn end_batch(&mut self, _keep: bool, _label: &str) -> bool {
        false
    }
    /// WHIQ: end one call's mark: `ok` leaves the workbook as the call left it (its undo steps
    /// too); otherwise the workbook goes back as it was at [`Backend::begin_batch`]. True when
    /// that undid a change.
    fn end_call(&mut self, _ok: bool) -> bool {
        false
    }
    /// WHIQ: after a call unwound (a panic or a stop), every mark it left open is dropped and the
    /// workbook goes back to the first: as it was before the call. True when that undid a change.
    fn abandon_call(&mut self) -> bool {
        false
    }
    /// WHIQ: the automation read and write roots in force.
    fn roots(&self) -> (Option<std::path::PathBuf>, Option<std::path::PathBuf>) {
        (None, None)
    }
}

/// Read/write timeout on the control connection.
// AGREED LIMIT (owner, 2026-11-28): 30 s for the app to answer a command, 2 s to connect, a reply of at most 256 MB (--connect mode
// only) — why: item 26 rule 5, "Timers, memory, and safety - agreed" — arbitrary by agreement; past 30 s the answer says the command may
// have run.
const IO_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest reply line accepted from the app (guards against a runaway peer).
const MAX_REPLY: u64 = 256 * 1024 * 1024;

/// A running GridCraft app, reached through its loopback control port.
pub struct Remote {
    addr: String,
    conn: Option<(BufReader<TcpStream>, TcpStream)>,
    next_id: u64,
    /// The request of the call in progress reached the app (it may have run).
    sent: bool,
}

impl Remote {
    /// Connect to `addr` (`127.0.0.1:7979`), failing fast when nothing is listening.
    pub fn connect(addr: &str) -> std::io::Result<Self> {
        let mut r = Self { addr: addr.to_string(), conn: None, next_id: 1, sent: false };
        r.reconnect()?;
        Ok(r)
    }

    pub fn addr(&self) -> &str {
        &self.addr
    }

    fn reconnect(&mut self) -> std::io::Result<()> {
        self.conn = None;
        let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, format!("cannot resolve {}", self.addr));
        for sa in self.addr.to_socket_addrs()? {
            match TcpStream::connect_timeout(&sa, Duration::from_secs(2)) {
                Ok(s) => {
                    s.set_nodelay(true).ok();
                    s.set_read_timeout(Some(IO_TIMEOUT)).ok();
                    s.set_write_timeout(Some(IO_TIMEOUT)).ok();
                    let read = s.try_clone()?;
                    self.conn = Some((BufReader::new(read), s));
                    return Ok(());
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn roundtrip(&mut self, line: &str) -> std::io::Result<String> {
        // a connection the app closed since the last call (it restarted) is opened again before anything is sent on it: a request
        // written into a closed connection counts as sent and is never resent (A38)
        if self.conn.as_ref().is_some_and(|(_, w)| !open(w)) {
            self.conn = None;
        }
        if self.conn.is_none() {
            self.reconnect()?;
        }
        let Some((reader, writer)) = self.conn.as_mut() else {
            return Err(std::io::Error::new(std::io::ErrorKind::NotConnected, "not connected"));
        };
        writer.write_all(line.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        self.sent = true;
        let mut reply = String::new();
        let n = std::io::Read::take(reader, MAX_REPLY).read_line(&mut reply)?;
        if n == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "control channel closed"));
        }
        Ok(reply)
    }
}

/// Whether the app still holds the connection open: nothing is waiting to be read on it, not its end (a closed one reads 0 bytes at
/// once; a reply that came after its call was answered is not ours either).
fn open(w: &TcpStream) -> bool {
    if w.set_nonblocking(true).is_err() {
        return false;
    }
    let mut b = [0u8; 1];
    let alive = matches!(w.peek(&mut b), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock);
    w.set_nonblocking(false).is_ok() && alive
}

impl Backend for Remote {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let line = json!({"id": id, "method": method, "params": params}).to_string();
        // One retry with a fresh connection (the app may have restarted) — only when the request was never sent: one the app received
        // may have run, and is never sent twice (WHIQ item 26, A38: a call that timed out was sent again and could run twice).
        self.sent = false;
        let reply = match self.roundtrip(&line) {
            Ok(r) => r,
            Err(e) if self.sent => {
                self.conn = None;
                return Err(format!(
                    "the GridCraft app at {} did not answer ({e}): the command may have run there; inspect shows the workbook before you try again",
                    self.addr
                ));
            }
            Err(_) => {
                self.conn = None;
                self.roundtrip(&line).map_err(|e| {
                    self.conn = None;
                    format!("GridCraft app at {} is not reachable: {e}", self.addr)
                })?
            }
        };
        let v: Value = serde_json::from_str(reply.trim()).map_err(|e| format!("bad reply from app: {e}"))?;
        if v.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(v.get("result").cloned().unwrap_or(Value::Null))
        } else {
            Err(v.get("error").and_then(Value::as_str).unwrap_or("unknown error").to_string())
        }
    }

    fn has_ui(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        format!("connected to the GridCraft app at {}", self.addr)
    }
}
