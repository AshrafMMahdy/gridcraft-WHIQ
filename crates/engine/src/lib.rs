//! The GridCraft engine façade.
//!
//! Every user-visible action is a command with a stable id (`cell.set`, `home.bold`,
//! `data.sortAscending`…) and JSON parameters. The egui UI, the CLI, the control channel and MCP
//! all go through [`Session::execute`], so every action is scriptable and journaled.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod catalog;
pub mod cf;
mod clip_html;
pub mod cmd;
pub mod display;
pub mod file_access;
pub mod fill;
pub mod io;
pub mod links;
pub mod outline;
pub mod paper;
pub mod pivot;
pub mod pivot_calc;
pub mod pressure;
// WHIQ: the workbook as preview HTML and Markdown, by windows.
pub mod preview;
pub mod sample;
pub mod selection;
pub mod tables;

use std::sync::Arc;

use gridcraft_calc::Calc;
use gridcraft_core::{CellRef, RangeRef};
use gridcraft_model::Workbook;
use serde::Serialize;
use serde_json::Value as Json;

pub use cmd::{CommandInfo, CommandSpec, command_specs, find_command, register_test_command};
pub use gridcraft_calc as calc;
pub use gridcraft_core as core;
pub use gridcraft_formula as formula;
pub use gridcraft_model as model;
pub use gridcraft_numfmt as numfmt;
/// WHIQ: the export text layout (fonts, shaping).
pub use gridcraft_text as text;
pub use gridcraft_xlsx as xlsx;
pub use selection::Selection;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("unknown command `{0}`")]
    UnknownCommand(String),
    #[error("command `{0}` is not available right now: {1}")]
    Disabled(String, String),
    #[error("invalid parameters for `{cmd}`: {msg}")]
    BadParams { cmd: String, msg: String },
    #[error("no workbook open")]
    NoDocument,
    #[error("{0}")]
    Other(String),
    #[error("internal error in `{0}` (the workbook was kept as it was): {1}")]
    Internal(String, String),
    /// WHIQ: the call was cancelled (see `gridcraft_core::cancel`).
    #[error("cancelled: `{0}` was stopped at a safe point; the workbook is as it was before it")]
    Cancelled(String),
}

pub type Result<T> = std::result::Result<T, EngineError>;

/// WHIQ: the state of the active workbook at a point in time ([`Session::mark`]).
#[derive(Clone, Debug)]
pub struct CallMark {
    uid: u64,
    wb: Arc<Workbook>,
    saved: Arc<Workbook>,
    saves: u64,
    selection: Selection,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    revision: u64,
}

#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub label: String,
    pub wb: Arc<Workbook>,
    pub selection: Selection,
}

/// The clipboard: a block of cells (with formulas and styles) or marching-ants reference.
#[derive(Clone, Debug)]
pub struct Clipboard {
    /// Source workbook snapshot, sheet and range.
    pub wb: Arc<Workbook>,
    pub sheet: usize,
    pub range: RangeRef,
    /// The range as copied, before whole rows/columns were trimmed to the used range
    /// (Insert Copied Cells inserts whole lines for a row or column copy).
    pub selected: RangeRef,
    pub cut: bool,
    /// Document uid of the source (a cut only moves within the same workbook).
    pub doc_uid: u64,
    /// Plain text (tab-separated) for the system clipboard.
    pub text: String,
    /// A multi-area copy: the areas as selected (for the marquee). `wb` then holds them slid
    /// together into one block at `range`. Empty for a single-range copy.
    pub areas: Vec<RangeRef>,
}

/// In-cell edit mode as shown in the status bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum Mode {
    #[default]
    Ready,
    Enter,
    Edit,
    Point,
}

#[derive(Clone, Debug)]
pub struct DocState {
    pub wb: Arc<Workbook>,
    pub calc: Calc,
    pub selection: Selection,
    pub undo: Vec<HistoryEntry>,
    pub redo: Vec<HistoryEntry>,
    pub path: Option<String>,
    pub saved: Arc<Workbook>,
    /// WHIQ: how many times a command saved the workbook to its file (`saved` also moves on a
    /// view change of a clean workbook; a call that is undone tells the two apart with this).
    pub saves: u64,
    pub revision: u64,
    pub uid: u64,
    pub title: String,
    /// Per-sheet selection memory.
    pub sheet_selections: Vec<Selection>,
    /// Allow Edit Ranges unlocked with their password in this session: (sheet name, title).
    pub unlocked_ranges: Vec<(String, String)>,
    /// The format `path`'s content was recognised as when its extension doesn't name one (an
    /// XLSX called `budget.dat`): Save writes it back in that format.
    pub content_kind: Option<io::FileKind>,
}

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
// AGREED LIMIT (owner, 2026-11-28): 100 undo steps — older ones are dropped; an undo of more says how many it could — why: item 26
// rule 5, "Timers, memory, and safety - agreed" — necessary because each step holds a copy of the workbook's changed sheets.
const UNDO_LIMIT: usize = 100;

impl DocState {
    pub fn new(mut wb: Workbook, path: Option<String>, title: String) -> DocState {
        let mut calc = Calc::new();
        // WHIQ: sheets left on disk by the reader stay there: the graph is built from them and the
        // values the file carries stand (a full calculation would read every sheet).
        if wb.sheets.iter().any(|s| !s.cells.is_resident()) {
            calc.load_graph(&mut wb);
        } else {
            calc.recalc_all(&mut wb);
        }
        let wb = Arc::new(wb);
        let sel = Selection::at(wb.active().map(|s| s.view_active).unwrap_or_default());
        DocState {
            saved: wb.clone(),
            saves: 0,
            wb,
            calc,
            selection: sel,
            undo: vec![],
            redo: vec![],
            path,
            revision: 1,
            uid: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            title,
            sheet_selections: vec![],
            unlocked_ranges: vec![],
            content_kind: None,
        }
    }
    pub fn is_dirty(&self) -> bool {
        !Arc::ptr_eq(&self.wb, &self.saved)
    }
    pub fn sheet_index(&self) -> usize {
        self.wb.active_sheet
    }
    /// Records the view state that is saved with the file (`sheetView topLeftCell`, the active
    /// cell): the first visible cell of the scrolling area per sheet index in `tops`, and the
    /// active sheet's active cell. View state never makes the workbook dirty.
    pub fn store_view(&mut self, tops: &[(usize, CellRef)]) {
        let active = self.selection.active;
        let si = self.wb.active_sheet;
        let changed = tops.iter().any(|(i, c)| self.wb.sheets.get(*i).is_some_and(|sh| sh.view_top_left != *c))
            || self.wb.sheets.get(si).is_some_and(|sh| sh.view_active != active);
        if !changed {
            return;
        }
        let dirty = self.is_dirty();
        let wb = Arc::make_mut(&mut self.wb);
        for (i, c) in tops {
            if let Some(sh) = wb.sheets.get_mut(*i)
                && sh.view_top_left != *c
            {
                Arc::make_mut(sh).view_top_left = *c;
            }
        }
        if let Some(sh) = wb.sheets.get_mut(si)
            && sh.view_active != active
        {
            Arc::make_mut(sh).view_active = active;
        }
        if !dirty {
            self.saved = self.wb.clone();
        }
    }
    pub fn display_title(&self) -> String {
        self.path
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.title.clone())
    }
}

/// Engine-side preferences.
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    /// After pressing Enter, move the selection: "down", "right", "up", "left", "none".
    pub enter_direction: String,
    pub autocomplete: bool,
    pub user_name: String,
    pub default_font: String,
    pub default_font_size: f32,
    pub sheets_in_new_workbook: usize,
    pub r1c1: bool,
    /// Words added with Add to Dictionary.
    pub user_dictionary: Vec<String>,
    /// View › Show › Formula Bar (an application option in Excel, not saved in the file).
    pub formula_bar: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            enter_direction: "down".into(),
            autocomplete: true,
            user_name: "GridCraft User".into(),
            default_font: gridcraft_model::DEFAULT_FONT.into(),
            default_font_size: gridcraft_model::DEFAULT_FONT_SIZE,
            sheets_in_new_workbook: 1,
            r1c1: false,
            user_dictionary: vec![],
            formula_bar: true,
        }
    }
}

/// Requests from commands to the UI (open a dialog, show a message…).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum UiRequest {
    Dialog(String, Json),
    Message(String),
    /// Start editing the active cell (F2) with optional initial text.
    EditCell(Option<String>),
    OpenUrl(String),
}

#[derive(Default)]
pub struct Session {
    docs: Vec<DocState>,
    active: usize,
    pub clipboard: Option<Clipboard>,
    pub prefs: Prefs,
    pub mode: Mode,
    /// Commands run so far, without their passwords ([`cmd::journal_params`]).
    pub journal: Vec<(String, Json)>,
    pub ui_requests: Vec<UiRequest>,
    /// Format painter source style (sticky when double-clicked).
    pub format_painter: Option<(Arc<Workbook>, usize, RangeRef, bool)>,
    /// Find state (last search).
    pub last_find: Option<Json>,
    /// View › Show › Ruler is off (rulers in Page Layout view; an application option).
    pub hide_ruler: bool,
    /// Journal position where action recording started.
    pub recording: Option<usize>,
    /// Windows hidden with View › Hide.
    pub hidden_windows: Vec<usize>,
    /// Draw tab tool: "" (select), "pen" or "eraser"; pen colour and width.
    pub draw_tool: String,
    pub draw_color: String,
    pub draw_width: f32,
    /// Review › Show Comments: the Comments pane is open.
    pub comments_pane: bool,
    /// Review › Notes › Show All Notes: every note is displayed. An application display setting
    /// (like Excel's comment indicator option), so it's not saved in the file.
    pub show_all_notes: bool,
    /// WHIQ: what the memory pressure pass could not do ([`Session::take_memory_notes`]).
    pub memory_notes: Vec<String>,
    /// WHIQ (item 76): about how much memory the journal holds ([`pressure::json_bytes`]), counted with the open workbook's
    /// cells against their share of the memory budget.
    pub journal_bytes: u64,
    /// WHIQ (item 76): the journal's first trim was said (it is said once a session).
    pub journal_trim_said: bool,
}

/// What the calculator reaches through the engine, set before any workbook is opened or
/// calculated: GETPIVOTDATA builds a read file's report index here (WHIQ item 30). Every way in —
/// a session, or a file opened without one (`gridcraft-cli check`) — sets it.
pub(crate) fn register_hooks() {
    let _ = gridcraft_model::PIVOT_INDEXER.set(pivot::index_cells);
}

impl Session {
    pub fn new() -> Session {
        register_hooks();
        Session::default()
    }
    pub fn documents(&self) -> &[DocState] {
        &self.docs
    }
    pub fn active_index(&self) -> usize {
        self.active
    }
    pub fn set_active(&mut self, i: usize) {
        if i < self.docs.len() {
            self.active = i;
        }
    }
    pub fn active(&self) -> Option<&DocState> {
        self.docs.get(self.active)
    }
    pub fn active_mut(&mut self) -> Option<&mut DocState> {
        self.docs.get_mut(self.active)
    }
    pub fn doc(&self) -> Result<&DocState> {
        self.active().ok_or(EngineError::NoDocument)
    }
    pub fn doc_mut(&mut self) -> Result<&mut DocState> {
        self.active_mut().ok_or(EngineError::NoDocument)
    }
    pub fn add_document(&mut self, d: DocState) -> usize {
        self.docs.push(d);
        self.active = self.docs.len() - 1;
        self.active
    }
    pub fn close_document(&mut self, i: usize) {
        if i < self.docs.len() {
            self.docs.remove(i);
            if self.active >= self.docs.len() {
                self.active = self.docs.len().saturating_sub(1);
            }
        }
    }
    /// A new blank workbook titled `BookN`.
    pub fn new_workbook(&mut self) -> usize {
        let n = (1..).find(|n| !self.docs.iter().any(|d| d.title == format!("Book{n}") && d.path.is_none())).unwrap_or(1);
        let mut wb = Workbook::new();
        for _ in 1..self.prefs.sheets_in_new_workbook.clamp(1, 255) {
            let name = wb.next_sheet_name();
            wb.sheets.push(Arc::new(gridcraft_model::Sheet::new(name)));
        }
        self.add_document(DocState::new(wb, None, format!("Book{n}")))
    }

    pub fn commands(&self) -> Vec<CommandInfo> {
        command_specs().iter().map(|c| c.info(self)).collect()
    }

    /// Runs a command by id. Undoable commands record a history step when the workbook changed.
    /// WHIQ (owner, 2026-11-05 "Undo the call"): a command that fails — an error, a panic or a
    /// stop — leaves the workbook exactly as it was before it (cells, selection, undo and redo)
    /// and records no history step.
    pub fn execute(&mut self, id: &str, params: Json) -> Result<Json> {
        let spec = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
        if let Err(why) = (spec.enabled)(self) {
            return Err(EngineError::Disabled(id.to_string(), why));
        }
        let mut before = self.mark();
        // WHIQ (item 76): what the open workbook's cells hold, for the commands' room ([`pressure::room_bytes`]) — set here, on the
        // thread and for the session that runs the command
        pressure::set_held(self.docs.get(self.active).map_or(0, DocState::resident_bytes), self.journal_bytes);
        let params = if params.is_null() { Json::Object(Default::default()) } else { params };
        // WHIQ: a sheet that cannot fit in the memory budget by itself is refused with the numbers.
        if let Some(e) = self.sheet_too_large_for(id, &params) {
            return Err(e);
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (spec.run)(self, &params)));
        let result = match result {
            Ok(r) => r,
            Err(p) if gridcraft_core::cancel::is_cancelled(&*p) => {
                // WHIQ: a cancellation unwinds like a failure: the workbook goes back as it was.
                self.restore(before, true);
                return Err(EngineError::Cancelled(id.to_string()));
            }
            Err(p) => {
                let msg =
                    p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".into());
                // Restore the workbook as it was.
                self.restore(before, true);
                return Err(EngineError::Internal(id.to_string(), msg));
            }
        };
        // WHIQ: a command that failed while a stop was asked for (a nested command was
        // cancelled) is rolled back and reported cancelled as a whole.
        let result = match result {
            Err(e) if gridcraft_core::cancel::requested() && !matches!(e, EngineError::Cancelled(_)) => {
                let _ = e;
                self.restore(before.take(), true);
                Err(EngineError::Cancelled(id.to_string()))
            }
            Err(e) => {
                // WHIQ: an ordinary failure half way (after steps that changed the workbook) is
                // undone too; a command that changed nothing before failing is left alone.
                self.restore(before.take(), false);
                Err(e)
            }
            r => r,
        };
        if spec.journal && result.is_ok() {
            // WHIQ (item 76): every command is kept while the journal and the open workbook's cells fit in their share of the
            // memory budget; past it the oldest go, never a step of a recording in progress, and that is said
            // ([`Session::relieve_memory`]). It dropped its oldest 5,000 at 10,000 without a word, and a recording across the
            // drop saved the wrong steps.
            let kept = cmd::journal_params(&params);
            self.journal_bytes = self.journal_bytes.saturating_add(pressure::journal_entry_bytes(id, &kept));
            self.journal.push((id.to_string(), kept));
        }
        if spec.undoable
            && result.is_ok()
            && let Some(CallMark { uid, wb, selection: sel, .. }) = before
            && let Some(d) = self.docs.iter_mut().find(|d| d.uid == uid)
            && !Arc::ptr_eq(&d.wb, &wb)
        {
            d.undo.push(HistoryEntry { label: spec.label.trim_end_matches('…').to_string(), wb, selection: sel });
            if d.undo.len() > UNDO_LIMIT {
                d.undo.remove(0);
            }
            d.redo.clear();
            d.revision += 1;
        }
        // WHIQ: between commands, sheets not in use leave memory when the workbook outgrows its share.
        #[cfg(not(target_arch = "wasm32"))]
        self.relieve_memory();
        result
    }

    /// WHIQ: where the active workbook stands now, for a batch of commands that is undone as a
    /// whole when one fails ([`Session::rollback_to`]) or kept as one undo step
    /// ([`Session::squash_since`]).
    pub fn mark(&self) -> Option<CallMark> {
        let d = self.active()?;
        Some(CallMark {
            uid: d.uid,
            wb: d.wb.clone(),
            saved: d.saved.clone(),
            saves: d.saves,
            selection: d.selection.clone(),
            undo: d.undo.clone(),
            redo: d.redo.clone(),
            revision: d.revision,
        })
    }

    /// WHIQ: the workbook of `m` back as it was (cells, selection, undo and redo, saved or not);
    /// false when that workbook is no longer open.
    pub fn rollback_to(&mut self, m: CallMark) -> bool {
        self.restore_to(m, false)
    }

    /// WHIQ: whether the workbook of `m` changed since (its cells, formats or structure).
    pub fn changed_since(&self, m: &CallMark) -> bool {
        self.docs.iter().find(|d| d.uid == m.uid).is_some_and(|d| !Arc::ptr_eq(&d.wb, &m.wb))
    }

    /// [`Session::rollback_to`]; `rebuild_calc` rebuilds the calculation state even when the
    /// workbook did not change (after a panic or a stop it may be half updated).
    fn restore_to(&mut self, m: CallMark, rebuild_calc: bool) -> bool {
        let Some(d) = self.docs.iter_mut().find(|d| d.uid == m.uid) else { return false };
        if !Arc::ptr_eq(&d.wb, &m.wb) {
            d.wb = m.wb;
            d.calc.rebuild(&d.wb);
        } else if rebuild_calc {
            d.calc.rebuild(&d.wb);
        }
        // Unsaved or not as before (a view change keeps a clean workbook clean by moving `saved`);
        // after a save during the call the file holds that save, so the workbook is unsaved.
        if d.saves == m.saves {
            d.saved = m.saved;
        }
        d.selection = m.selection;
        d.undo = m.undo;
        d.redo = m.redo;
        d.revision = m.revision;
        true
    }

    /// The state before a command that failed back ([`Session::execute`]); nothing when no
    /// workbook was open.
    fn restore(&mut self, before: Option<CallMark>, rebuild_calc: bool) {
        if let Some(m) = before {
            self.restore_to(m, rebuild_calc);
        }
    }

    /// WHIQ: the undo steps recorded since `m` become one step labelled `label` (undo goes back to
    /// the workbook of `m` at once).
    pub fn squash_since(&mut self, m: &CallMark, label: &str) {
        let Some(d) = self.docs.iter_mut().find(|d| d.uid == m.uid) else { return };
        if Arc::ptr_eq(&d.wb, &m.wb) {
            return;
        }
        d.undo = m.undo.clone();
        d.undo.push(HistoryEntry { label: label.to_string(), wb: m.wb.clone(), selection: m.selection.clone() });
        if d.undo.len() > UNDO_LIMIT {
            d.undo.remove(0);
        }
        d.redo.clear();
    }

    pub fn run(&mut self, id: &str, params: Json) -> std::result::Result<Json, String> {
        self.execute(id, params).map_err(|e| e.to_string())
    }

    pub fn take_ui_requests(&mut self) -> Vec<UiRequest> {
        std::mem::take(&mut self.ui_requests)
    }

    /// Runs a command for a caller with no UI (MCP, CLI): queued UI requests are dropped, and a command that only
    /// queued a file dialog because it got no file (`file.open`, `file.saveAs`, `file.save` on a workbook with no
    /// file yet, `data.getData`) is an error instead of a silent success — and, like any failure, leaves the
    /// workbook as it was.
    /// WHIQ (item 26, fault B54): execute_headless for a caller that names a command and its parameters itself (MCP
    /// execute_command, a batch's command): a parameter the command never read — unknown, or misspelt — refuses the call too, and
    /// the workbook stays as it was.
    pub fn execute_headless_all_read(&mut self, id: &str, params: Json) -> Result<Json> {
        // (a key sent as null is no parameter; a key the command's own description names is its parameter, however it is read)
        let named = find_command(id).map_or("", |c| c.params);
        // WHIQ (item 68): named as one of its keys — at the top of its `{…}`, where a key stands (after `{`, `,` or another key's
        // `|`), followed by `?`, `:`, `,`, `|` or `}` — not a word of a value's description: sheet.activate {"name": …} passed
        // because its `{sheet: index | name}` holds the word, and answered the active sheet unchanged, without a word
        let documented = |k: &str| {
            named.match_indices(k).any(|(i, _)| {
                let before = &named[..i];
                let (mut brace, mut nest) = (0i32, 0i32);
                for c in before.chars() {
                    match c {
                        '{' => brace += 1,
                        '}' => brace -= 1,
                        '[' | '(' => nest += 1,
                        ']' | ')' => nest -= 1,
                        _ => {}
                    }
                }
                let seg = &before[before.rfind(['{', ',']).map_or(0, |p| p + 1)..];
                let seg = seg.trim();
                let key_place = brace == 1 && nest == 0 && !seg.contains(':') && (seg.is_empty() || seg.ends_with('|'));
                let after = named[i + k.len()..].trim_start_matches('?').trim_start();
                key_place && (after.is_empty() || after.starts_with([':', ',', '|', '}']))
            })
        };
        let keys: Vec<String> = params
            .as_object()
            .map(|o| o.iter().filter(|(k, v)| !v.is_null() && !documented(k)).map(|(k, _)| k.clone()).collect())
            .unwrap_or_default();
        let before = self.mark();
        // (a command that fails has read only what it read before failing, so a real parameter it had not reached yet would be
        // named unknown: this check is for a command that ran — review of item 78; a check before running needs every command's
        // parameters declared, ledger item 83)
        let r = self.execute_headless(id, params)?;
        let unread = cmd::unread(&keys);
        if unread.is_empty() {
            return Ok(r);
        }
        if let Some(m) = before {
            self.rollback_to(m);
        }
        let list = unread.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
        Err(EngineError::BadParams {
            cmd: id.to_string(),
            msg: format!(
                "{list} {} not read by `{id}` (unknown or misspelt; list_commands gives its parameters); nothing was changed",
                if unread.len() == 1 { "is" } else { "are" }
            ),
        })
    }

    pub fn execute_headless(&mut self, id: &str, params: Json) -> Result<Json> {
        let before = self.mark();
        cmd::begin_reads();
        let r = self.execute(id, params);
        // WHIQ (item 26, fault B54): a parameter the command could only read as absent, because of its type, refuses the call and
        // leaves the workbook as it was (it ran with the default instead, without a word)
        let wrong = cmd::misreads();
        // WHIQ (item 78): on a failed command too, the parameter of the wrong type named first: it was read as absent, which is
        // likely why the command failed (edit.paste {path: 5} answered only "Nothing to paste.")
        if !wrong.is_empty() {
            let _ = self.take_ui_requests();
            if let Some(m) = before {
                self.rollback_to(m);
            }
            let also = match &r {
                Err(EngineError::BadParams { msg, .. }) => format!(" (the command also answered: {msg})"),
                Err(e) => format!(" (the command also answered: {e})"),
                Ok(_) => String::new(),
            };
            return Err(EngineError::BadParams { cmd: id.to_string(), msg: format!("{}; nothing was changed{also}", wrong.join("; ")) });
        }
        let requests = self.take_ui_requests();
        let asked_for_file = requests.iter().any(|q| matches!(q, UiRequest::Dialog(name, _) if name == "open" || name == "saveAs"));
        if r.is_ok() && asked_for_file {
            if let Some(m) = before {
                self.rollback_to(m);
            }
            let what = match id {
                "file.open" => "`path` or `base64`",
                "data.getData" | "data.fromTextCsv" => "`path` or `text`",
                _ => "`path`",
            };
            let msg = format!("missing {what}: programmatic calls never open dialogs");
            return Err(EngineError::BadParams { cmd: id.to_string(), msg });
        }
        // WHIQ (item 26, B56): a command that only asked for a dialog (it was given too little to act) and changed nothing is refused,
        // naming the dialog; it answered ok having done nothing
        // (a change makes a new workbook: the same one is no change)
        let changed = match (before.as_ref(), self.active()) {
            (Some(m), Some(d)) => !Arc::ptr_eq(&m.wb, &d.wb) || m.uid != d.uid,
            (None, None) => false,
            _ => true,
        };
        // (a command that answers something — file.options' settings, the Solver's saved model — is not refused: item 26 blind
        // review; only one that answers nothing at all)
        if r.as_ref().is_ok_and(|v| v.is_null() || v.as_object().is_some_and(serde_json::Map::is_empty))
            && !changed
            && let Some(UiRequest::Dialog(name, _)) = requests.iter().find(|q| matches!(q, UiRequest::Dialog(..)))
        {
            return Err(EngineError::BadParams {
                cmd: id.to_string(),
                msg: format!("it would open the {name} dialog: give its parameters instead (list_commands shows them); nothing was changed"),
            });
        }
        r
    }
}

/// Convenience: the active workbook's active sheet.
pub fn active_sheet(s: &Session) -> Option<&gridcraft_model::Sheet> {
    s.active().and_then(|d| d.wb.active())
}

pub fn cell(r: u32, c: u32) -> CellRef {
    CellRef::new(r, c)
}

#[cfg(test)]
mod tests;
