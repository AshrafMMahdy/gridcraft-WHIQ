//! WHIQ: memory pressure. A workbook's cells are the only thing that grows with its size; a sheet
//! that is not being used is written to disk (or, when the file it came from can give it back,
//! simply dropped) and read again the first time a cell of it is looked at. This runs between
//! commands, when nothing borrows the workbook, and replaces the sheet in every snapshot that
//! shares it (the saved copy, the undo and redo steps, the clipboard), so the memory really goes.
//! A refusal is stated, and only for a sheet that cannot fit in the budget by itself.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use gridcraft_model::{Sheet, Workbook};
use serde_json::Value as Json;

use crate::{DocState, EngineError, Session};

/// What the cells of one open workbook may take: half the process's memory budget (the rest is
/// for the calculation graph, the undo steps and the commands themselves).
pub fn share() -> u64 {
    gridcraft_core::memory::budget() / 2
}

thread_local! {
    /// What the open workbook's cells and the journal held when the last command ended ([`Session::relieve_memory`]), on the
    /// thread that runs the session's commands.
    static HELD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// About what the open workbook's cells and the action journal held when the last command ended.
pub fn held_bytes() -> u64 {
    HELD.with(std::cell::Cell::get)
}

/// WHIQ (item 76): the most cells a command may add at once — those that still fit in the open workbook's share of the memory
/// budget beside what its cells and the journal already hold, at the memory a loaded cell takes ([`gridcraft_model::CELL_BYTES`],
/// the estimate memory pressure uses). Every command that holds or writes cells in proportion to a range it is given is bounded
/// by this, not by a fixed count.
pub fn max_cells() -> u64 {
    share().saturating_sub(held_bytes()) / gridcraft_model::CELL_BYTES
}

/// WHIQ (item 76): `Err` in words when `n` cells (what `what` would hold or write, every area of the command together) are past
/// [`max_cells`]: the count, the most and why, and `instead` — the way to do it in parts. It replaces the fixed counts (2,000,000
/// to 20,000,000 cells) that cut such work without a word or refused it as "range too large".
pub fn cells_fit(n: u64, what: &str, instead: &str) -> Result<(), String> {
    if n <= max_cells() {
        return Ok(());
    }
    Err(past_cells(&format!("{what} takes {n} cells"), instead))
}

/// The refusal of a command that `takes` (e.g. "selecting the blank cells of A1:D9 finds more than 2,000,000 cells") more cells
/// than [`max_cells`]: why, and `instead`. Nothing was done.
pub fn past_cells(takes: &str, instead: &str) -> String {
    let budget = gridcraft_core::memory::budget();
    format!(
        "{takes}; {} more fit now: the open workbook's cells and the action journal may take half of this process's {} memory \
budget ({}), and they hold about {} of it. Nothing was done: {instead}",
        max_cells(),
        mb(budget),
        gridcraft_core::memory::budget_source(),
        mb(held_bytes())
    )
}

/// `bytes` in MB (of 1,048,576 bytes): whole when it is a whole number of MB ("16 MB"), else rounded UP to a tenth ("16.1 MB"),
/// so a size just past a limit never reads as the limit itself.
pub fn mb(bytes: u64) -> String {
    if bytes.is_multiple_of(1 << 20) {
        format!("{} MB", bytes >> 20)
    } else {
        let tenths = (bytes * 10).div_ceil(1 << 20);
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

/// WHIQ (item 76): what a long answer (a list of every error cell, of every misspelled word) may hold while it is built: the memory
/// that still fits beside the open workbook and the journal. Past it the command is refused in words, never cut.
pub struct AnswerRoom {
    used: u64,
    room: u64,
}

impl AnswerRoom {
    pub fn new() -> Self {
        AnswerRoom { used: 0, room: max_cells().saturating_mul(gridcraft_model::CELL_BYTES) }
    }

    /// Count `entry` against the room; `Err` in words (`what` the list, `instead` the way to ask for less) once past it.
    pub fn take(&mut self, entry: &Json, what: &str, instead: &str) -> Result<(), EngineError> {
        self.used = self.used.saturating_add(json_bytes(entry));
        if self.used <= self.room {
            return Ok(());
        }
        Err(EngineError::Other(format!(
            "{what} runs past the memory that fits ({} beside the open workbook and the action journal, of this process's {} memory \
budget, {}). Nothing was listed: {instead}",
            mb(self.room),
            mb(gridcraft_core::memory::budget()),
            gridcraft_core::memory::budget_source()
        )))
    }
}

impl Default for AnswerRoom {
    fn default() -> Self {
        Self::new()
    }
}

/// About how much memory a JSON value holds (its text, and the cost of each node).
pub fn json_bytes(v: &Json) -> u64 {
    match v {
        Json::Null | Json::Bool(_) | Json::Number(_) => 16,
        Json::String(t) => 24 + t.len() as u64,
        Json::Array(a) => 24 + a.iter().map(json_bytes).sum::<u64>(),
        Json::Object(o) => 48 + o.iter().map(|(k, v)| 24 + k.len() as u64 + json_bytes(v)).sum::<u64>(),
    }
}

/// A journal entry's memory: its command id and its parameters.
pub fn journal_entry_bytes(id: &str, params: &Json) -> u64 {
    24 + id.len() as u64 + json_bytes(params)
}

/// [`cells_fit`] as the engine's error.
pub(crate) fn cells_fit_or(n: u64, what: &str, instead: &str) -> Result<(), EngineError> {
    cells_fit(n, what, instead).map_err(EngineError::Other)
}

/// Commands that never read a sheet's cells, so a sheet too large to read is no reason to refuse
/// them (saving it, closing it, moving to another sheet).
fn needs_no_cells(id: &str) -> bool {
    id.starts_with("file.") || id.starts_with("window.") || id.starts_with("sheet.") || id.starts_with("view.")
}

#[cfg(not(target_arch = "wasm32"))]
type Swaps = Vec<(Arc<Sheet>, Arc<Sheet>)>;

/// Puts the new sheets of `swaps` in the workbook `h` (a copy of it, so the same old workbook
/// is the same new one wherever it is held).
#[cfg(not(target_arch = "wasm32"))]
fn swap_in(h: &mut Arc<Workbook>, swaps: &Swaps, done: &mut HashMap<*const Workbook, Arc<Workbook>>, keep: &mut Vec<Arc<Workbook>>) {
    let key = Arc::as_ptr(h);
    if let Some(n) = done.get(&key) {
        *h = n.clone();
        return;
    }
    if !h.sheets.iter().any(|s| swaps.iter().any(|(old, _)| Arc::ptr_eq(s, old))) {
        return;
    }
    let mut w = (**h).clone();
    for s in &mut w.sheets {
        if let Some((_, new)) = swaps.iter().find(|(old, _)| Arc::ptr_eq(s, old)) {
            *s = new.clone();
        }
    }
    let new = Arc::new(w);
    // The old workbook stays alive until every holder is done, so its address is not reused.
    keep.push(h.clone());
    done.insert(key, new.clone());
    *h = new;
}

impl DocState {
    /// About how much memory the cells of the open workbook take now.
    pub fn resident_bytes(&self) -> u64 {
        self.wb.sheets.iter().map(|s| s.cells.resident_bytes()).sum()
    }

    /// Takes the cells of sheets other than the active one out of memory, largest first, until the
    /// workbook is within `share`. Returns the sheets that left memory and what could not be done
    /// (a disk that refused a write: the sheet stays where it is, nothing is lost).
    #[cfg(not(target_arch = "wasm32"))]
    fn relieve(&mut self, share: u64) -> (Swaps, Vec<String>) {
        let mut notes = Vec::new();
        let mut swaps: Swaps = Vec::new();
        let total = self.resident_bytes();
        if total <= share {
            return (swaps, notes);
        }
        let active = self.wb.active_sheet;
        let mut candidates: Vec<(usize, u64)> = self
            .wb
            .sheets
            .iter()
            .enumerate()
            .filter(|(i, s)| *i != active && s.cells.is_resident())
            .map(|(i, s)| (i, s.cells.resident_bytes()))
            .filter(|(_, b)| *b > 0)
            .collect();
        candidates.sort_by_key(|c| std::cmp::Reverse(c.1));
        let mut freed = 0u64;
        for (i, bytes) in candidates {
            if total.saturating_sub(freed) <= share {
                break;
            }
            let Some(old) = self.wb.sheets.get(i).cloned() else { continue };
            let mut new = (*old).clone();
            match new.cells.spill() {
                Ok(true) => {
                    freed += bytes;
                    swaps.push((old, Arc::new(new)));
                }
                Ok(false) => {}
                Err(e) => notes.push(format!("sheet \"{}\" stays in memory, it could not be written to disk: {e}", old.name)),
            }
        }
        (swaps, notes)
    }
}

impl Session {
    /// Between commands: when the open workbook's cells are past their share of the memory
    /// budget, move the sheets in use least out of memory. Failures are said ([`Session::memory_notes`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn relieve_memory(&mut self) {
        let Some(d) = self.docs.get_mut(self.active) else { return };
        let (swaps, notes) = d.relieve(share());
        let mut keep = Vec::new();
        if !swaps.is_empty() {
            let mut done = HashMap::new();
            swap_in(&mut d.wb, &swaps, &mut done, &mut keep);
            swap_in(&mut d.saved, &swaps, &mut done, &mut keep);
            for e in d.undo.iter_mut().chain(d.redo.iter_mut()) {
                swap_in(&mut e.wb, &swaps, &mut done, &mut keep);
            }
            if let Some(c) = &mut self.clipboard {
                swap_in(&mut c.wb, &swaps, &mut done, &mut keep);
            }
            if let Some((wb, ..)) = &mut self.format_painter {
                swap_in(wb, &swaps, &mut done, &mut keep);
            }
        }
        // WHIQ (item 76): the open workbook's cells and the action journal together past their share with the sheets moved out: the
        // journal lets its oldest commands go until they fit — never a step of a recording in progress, whose start moves with
        // it — and that is said. Counted in bytes, so it holds without a memory probe (desktop, CLI).
        if self.journal.is_empty() {
            self.journal_bytes = 0;
        }
        let cells = self.docs.get(self.active).map_or(0, DocState::resident_bytes);
        let room = share().saturating_sub(cells);
        if self.journal_bytes > room {
            let keep_from = self.recording.unwrap_or(self.journal.len());
            let (mut n, mut freed) = (0usize, 0u64);
            while n < keep_from && self.journal_bytes.saturating_sub(freed) > room {
                let (id, p) = &self.journal[n];
                freed += journal_entry_bytes(id, p);
                n += 1;
            }
            if n > 0 {
                self.journal.drain(..n);
                self.journal_bytes = self.journal_bytes.saturating_sub(freed);
                if let Some(r) = self.recording.as_mut() {
                    *r -= n;
                }
                self.memory_notes.push(format!(
                    "the oldest {n} commands of the action journal (Record Macro, recently used functions) were let go: with the open \
workbook's cells they passed half of this process's {} memory budget ({}); a recording in progress keeps every step",
                    mb(gridcraft_core::memory::budget()),
                    gridcraft_core::memory::budget_source()
                ));
            }
        }
        HELD.with(|h| h.set(cells.saturating_add(self.journal_bytes)));
        for n in notes {
            log::warn!("{n}");
            if !self.memory_notes.contains(&n) {
                self.memory_notes.push(n);
            }
        }
    }

    /// The reason a command cannot run: it would read a sheet that alone needs more memory than
    /// this process may use. `None` for everything else, including a sheet too large that is only
    /// saved or left.
    pub(crate) fn sheet_too_large_for(&self, id: &str, params: &Json) -> Option<EngineError> {
        if needs_no_cells(id) {
            return None;
        }
        let d = self.active()?;
        let si = crate::cmd::target_sheet(self, params).ok()?;
        let sh = d.wb.sheet(si)?;
        let need = sh.cells.loaded_bytes();
        let budget = gridcraft_core::memory::budget();
        if sh.cells.is_resident() || need <= budget {
            return None;
        }
        Some(EngineError::Other(format!(
            "sheet \"{}\" is too large to read here: its {} cells need about {} MB in memory and this engine process may use {} MB \
(--max-memory-mb, set by the platform from the machine's memory; WHIQ_ENGINE_PROC_MB). Nothing was changed. Save the workbook (a save streams it sheet by sheet), \
or split this sheet into several",
            sh.name,
            sh.cells.len(),
            need >> 20,
            budget >> 20
        )))
    }

    /// What the memory pressure pass could not do, since the last time this was taken.
    pub fn take_memory_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.memory_notes)
    }
}
