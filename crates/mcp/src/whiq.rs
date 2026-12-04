//! WHIQ: the tools the platform needs on top of upstream's, and the contract pipeline every
//! `tools/call` goes through ([`run_tool`]): forgiving names and arguments, `caller` identity,
//! `overwrite`, eviction, errors with a code / reason / next step, trimmed results and
//! `structuredContent`.

use std::path::{Path, PathBuf};

use gridcraft_engine::core::{CellRef, RangeRef};
use serde_json::{Map, Value, json};

use crate::backend::{Backend, DocSnapshot};
use crate::contract::{self, ToolError};
use crate::tools::{Args, Hints, ToolResult, check_arguments, exec, pick};

// ---------------------------------------------------------------- settings and state

/// Limits and identity for one server.
#[derive(Clone, Debug)]
pub struct Settings {
    /// `--author NAME`: who the work is done for, unless a call names its own `caller`.
    pub author: Option<String>,
    /// read_range returns at most this many cells per call (the rest via `continue_from`).
    pub max_read_cells: u64,
    /// `GRIDCRAFT_MCP_TEST_HOOKS=1`: the `debug_sleep` / `debug_panic` tools exist (contract tests).
    pub test_hooks: bool,
    /// A save over an existing file keeps it as `OLD_<name>` unless the call passes `overwrite:
    /// true`. Off (`--automation-no-old-copies`): saves replace files, a supervisor keeps backups.
    pub old_copies: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            author: None,
            // AGREED LIMIT (owner, 2026-11-28): 10,000 cells — read_range's part when `max_cells` is not given; the rest is named by next_range — why: item 26 rule 4, "Defaults - agreed" — arbitrary by agreement (a part of 10,000 short cells fits the answer rule).
            max_read_cells: 10_000,
            test_hooks: test_hooks_from_env(),
            old_copies: true,
        }
    }
}

/// WHIQ: tools that open or start a document (it becomes the active one; the result names its
/// `document` handle).
pub(crate) const OPENS_DOCUMENT: &[&str] = &["open_workbook", "new_workbook", "build_workbook"];

/// WHIQ: the files a tool reads, for a supervisor that stages them (`_meta["whiq/files"]`, the
/// same field WordCraft and DeckCraft carry): `read` lists the arguments naming existing files
/// the call reads; `opens` says the call opens or starts the document the server works on (the
/// file of the first `read` argument when one is given). Tools that read no file have no entry.
pub(crate) fn files_meta(name: &str) -> Option<Value> {
    // (item 29.8) the commands `execute` and `batch` run that read a file the call names: their parameters naming it, for a
    // supervisor that stages them (`commands`: command id → the params keys)
    if matches!(name, "execute_command" | "batch") {
        return Some(json!({"read": [], "opens": false, "commands": {
            "insert.picture": ["path"], "data.fromTextCsv": ["path"], "data.getData": ["path"], "pageLayout.background": ["path"]
        }}));
    }
    let (read, opens): (&[&str], bool) = match name {
        "open_workbook" => (&["path"], true),
        "new_workbook" | "build_workbook" => (&[], true),
        // WHIQ: a preview or read of a file names it; the call leaves the active workbook as it was.
        "render_preview" | "export_markdown" => (&["path"], false),
        _ => return None,
    };
    Some(json!({"read": read, "opens": opens}))
}

/// `GRIDCRAFT_MCP_TEST_HOOKS=1` turns on the tools the contract tests use to provoke a slow call
/// or a panic.
pub fn test_hooks_from_env() -> bool {
    std::env::var("GRIDCRAFT_MCP_TEST_HOOKS").is_ok_and(|v| v == "1")
}

/// Why the open document was closed, and where its work went.
#[derive(Clone, Debug, PartialEq)]
pub struct Eviction {
    pub reason: String,
    /// The auto-saved copy (`<name>.recovered-<stamp>.xlsx`), when there was unsaved work.
    pub recovered: Option<PathBuf>,
    /// WHIQ: the recovered files of the other open workbooks that had unsaved work.
    pub others: Vec<PathBuf>,
    /// The file the document came from, if any.
    pub original: Option<String>,
    /// WHIQ: every document that was open, by handle, with its own recovered file and original:
    /// a save names its document and gets that document's work.
    pub docs: Vec<EvictedDoc>,
}

/// One document closed by an eviction.
#[derive(Clone, Debug, PartialEq)]
pub struct EvictedDoc {
    pub handle: String,
    pub recovered: Option<PathBuf>,
    /// WHIQ (item 26): it had unsaved work and the auto-save failed: why. Its changes since the last save are lost.
    pub lost: Option<String>,
    pub original: Option<String>,
}

impl Eviction {
    fn error(&self) -> ToolError {
        let lost = self.docs.first().and_then(|d| d.lost.clone());
        let (reason, next) = match (&self.recovered, &self.original) {
            (None, o) if lost.is_some() => (
                format!(
                    "{}; its unsaved work could NOT be auto-saved ({}): the changes since it was last saved are lost",
                    self.reason,
                    lost.as_deref().unwrap_or_default()
                ),
                match o {
                    Some(o) => format!("tell the user; call open with path \"{o}\" (the last saved state) and make those changes again"),
                    None => "tell the user; the workbook was never saved: call new and build it again".to_string(),
                },
            ),
            (Some(r), _) => (
                format!("{}; your work is auto-saved at {}", self.reason, r.display()),
                format!("call open with path \"{}\" and carry on", r.display()),
            ),
            (None, Some(o)) => (format!("{}; it had no unsaved changes", self.reason), format!("call open with path \"{o}\" and carry on")),
            (None, None) => (format!("{}; it had no unsaved changes", self.reason), "call new or open to carry on".to_string()),
        };
        let lost_others: Vec<String> = self.docs.iter().skip(1).filter_map(|d| d.lost.as_ref().map(|w| format!("{} ({w})", d.handle))).collect();
        let reason = if lost_others.is_empty() {
            reason
        } else {
            format!("{reason}; the unsaved work of {} could NOT be auto-saved and is lost", lost_others.join(", "))
        };
        let reason = if self.others.is_empty() {
            reason
        } else {
            format!(
                "{reason}; the other open workbooks' unsaved work is auto-saved at {}",
                self.others.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
            )
        };
        let mut e = ToolError::new("evicted", reason, next);
        if let Some(r) = &self.recovered {
            e = e.with("recovered_path", json!(r.display().to_string()));
        }
        if !self.others.is_empty() {
            let all: Vec<String> = self.recovered.iter().chain(self.others.iter()).map(|p| p.display().to_string()).collect();
            e = e.with("recovered_paths", json!(all));
        }
        if let Some(o) = &self.original {
            e = e.with("original_path", json!(o));
        }
        e
    }
}

/// WHIQ: `save_workbook` (or `execute_command` `file.save` / `file.saveAs`) of a workbook the
/// server closed: its auto-saved copy (or its unchanged original) is copied to the path asked,
/// which is the save. `None` when the call is no such save, or when the format asked is not the
/// copy's (that needs the workbook open again; the `evicted` answer says so).
fn save_evicted(name: &str, a: &Value, ev: &Eviction, overwrite: bool) -> Option<Result<Value, ToolError>> {
    let failed = |e: String| ToolError::new("failed", e, "check the path and the write root, or open the workbook again and save it");
    let params = match name {
        "save_workbook" => a.clone(),
        "execute_command" if matches!(a.get("command").and_then(Value::as_str), Some("file.save" | "file.saveAs")) => {
            a.get("params").cloned().unwrap_or(Value::Null)
        }
        _ => return None,
    };
    // The document the call names (the active one when it names none).
    let want = a.get("document").and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(crate::backend::handle_of)));
    let (recovered, original) = match (&want, ev.docs.is_empty()) {
        (_, true) => (ev.recovered.clone(), ev.original.clone()),
        (Some(h), false) => match ev.docs.iter().find(|d| &d.handle == h) {
            Some(d) => (d.recovered.clone(), d.original.clone()),
            None => {
                let open: Vec<&str> = ev.docs.iter().map(|d| d.handle.as_str()).collect();
                return Some(Err(failed(format!("no workbook closed by the eviction has the handle `{h}` (they were: {})", open.join(", ")))));
            }
        },
        (None, false) => ev.docs.first().map_or((None, None), |d| (d.recovered.clone(), d.original.clone())),
    };
    // WHIQ (item 26): unsaved work whose auto-save failed is lost: a "save" of the unchanged original would say it was saved
    let doc = match &want {
        Some(h) => ev.docs.iter().find(|d| &d.handle == h),
        None => ev.docs.first(),
    };
    if let Some(why) = doc.and_then(|d| d.lost.as_ref()) {
        return Some(Err(ToolError::new(
            "evicted",
            format!(
                "not saved: the server closed this workbook ({}) and could not auto-save its unsaved work ({why}), so the changes since it was last saved are lost",
                ev.reason
            ),
            original.as_ref().map_or("tell the user; call new and build it again, then save".to_string(), |o| {
                format!("tell the user; call open with path \"{o}\" (the last saved state), make those changes again, then save")
            }),
        )));
    }
    let source = recovered.as_ref().map(|p| p.display().to_string()).or_else(|| original.clone())?;
    let target = params.get("path").and_then(Value::as_str).map(String::from).or_else(|| original.clone())?;
    let kind = |p: &str| gridcraft_engine::io::FileKind::from_path(p);
    let xlsx_family = |p: &str| kind(p) == Some(gridcraft_engine::io::FileKind::Xlsx);
    if !(xlsx_family(&source) && xlsx_family(&target))
        || gridcraft_engine::xlsx::XlsxKind::from_path(&source) != gridcraft_engine::xlsx::XlsxKind::from_path(&target)
    {
        return None;
    }
    let same = std::fs::canonicalize(&source).ok().zip(std::fs::canonicalize(&target).ok()).is_some_and(|(x, y)| x == y);
    let copy = || -> Result<u64, String> {
        if same {
            return std::fs::metadata(&source).map(|m| m.len()).map_err(|e| format!("{source}: {e}"));
        }
        let mut src = std::fs::File::open(&source).map_err(|e| format!("{source}: {e}"))?;
        let mut n = 0;
        gridcraft_engine::io::write_file_with(&target, &mut |f| {
            n = std::io::copy(&mut src, f).map_err(|e| gridcraft_engine::EngineError::Other(format!("{source}: {e}")))?;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        Ok(n)
    };
    let _ = gridcraft_engine::io::save_policy::take_reports();
    let r = gridcraft_engine::io::save_policy::allow_overwrite(overwrite, copy);
    let reports = gridcraft_engine::io::save_policy::take_reports();
    Some(r.map_err(failed).map(|bytes| {
        let abs = |p: &str| std::path::absolute(p).map(|x| x.display().to_string()).unwrap_or_else(|_| p.to_string());
        let mut v = json!({
            "path": abs(&target),
            "bytes": bytes,
            "saved_from": abs(&source),
            "evicted": {"reason": ev.reason, "recovered_path": recovered.as_ref().map(|p| p.display().to_string()), "original_path": original},
            "next_step": format!(
                "saved. The workbook had been closed by the server ({}); the save wrote its work from {source}. Call open {{path: \"{}\"}} to edit it further",
                ev.reason,
                abs(&target)
            ),
        });
        if let Some(old) = reports.iter().find_map(|r| r.previous_renamed_to.clone()) {
            v["previous_file_renamed_to"] = json!(old.display().to_string());
        }
        v
    }))
}

/// What a server keeps between calls.
#[derive(Debug, Default)]
pub struct CallState {
    pub settings: Settings,
    /// Set when the document was evicted; cleared by open_workbook / new_workbook / build_workbook.
    pub evicted: Option<Eviction>,
    /// Said once, on the next successful call (e.g. recovered files found at start).
    pub notices: Vec<String>,
    /// Warnings about this call found before it ran (a tool name read in another spelling).
    pub call_warnings: Vec<String>,
    /// WHIQ (item 26, A32): a workbook was opened, created or built in this session (else the calls work on the blank workbook
    /// the server starts with, and the first one says so).
    pub opened: bool,
    pub blank_said: bool,
}

// ---------------------------------------------------------------- definitions

fn string(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}
fn boolean(desc: &str) -> Value {
    json!({"type": "boolean", "description": desc})
}
#[allow(dead_code)]
fn number(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}
fn int(desc: &str) -> Value {
    json!({"type": "integer", "minimum": 0, "description": desc})
}
fn obj(props: Value, required: &[&str]) -> Value {
    let mut o = json!({"type": "object", "properties": props, "additionalProperties": false});
    if !required.is_empty() {
        o["required"] = json!(required);
    }
    o
}
fn tool(name: &str, title: &str, desc: &str, schema: Value, hints: Hints) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": desc,
        "inputSchema": schema,
        "annotations": {
            "title": title,
            "readOnlyHint": hints.read_only,
            "destructiveHint": hints.destructive,
            "idempotentHint": hints.idempotent,
            "openWorldHint": false,
        },
    })
}

/// WHIQ: tools whose answer carries one large text (kept whole, sent as its own content block).
// AGREED LIMIT (owner, 2026-11-28): the preview's HTML and the Markdown read are not cut by the answer-size rule: they page by their own window (2,000,000 cells at most) and part size (1 KB to 64 MB) — why: item 26 rule 6, "Necessary limits - agreed" — necessary because a cut page cannot be drawn.
const BIG_TEXT: &[(&str, &str)] = &[("render_preview", "html"), ("export_markdown", "markdown")];

/// Tools that write files: they take `overwrite`.
pub(crate) const WRITES_FILES: &[&str] =
    &["save_workbook", "export_pdf", "render_range", "render_sheet", "build_workbook", "screenshot", "export_range", "render_preview"];

/// Tools that work without an open document (they stay available after an eviction).
const NEEDS_NO_DOCUMENT: &[&str] = &[
    "open_workbook",
    "new_workbook",
    "build_workbook",
    "server_status",
    "job_status",
    "list_jobs",
    "list_commands",
    "list_functions",
    "debug_sleep",
    "cancel",
    "evict",
    "roundtrip_check",
    // WHIQ: these read a file named by `path` (an open workbook by `document` otherwise).
    "render_preview",
    "export_markdown",
];

/// Tools that run on the dispatcher thread, never queued behind document work.
pub const CONTROL_TOOLS: &[&str] = &["server_status", "job_status", "list_jobs", "cancel"];

/// The WHIQ tools (definitions only; the global arguments are added by [`with_globals`]).
pub fn definitions() -> Vec<Value> {
    let mut v = vec![
        tool(
            "server_status",
            "Server status",
            "Health of this GridCraft server: version, memory in use, the open document (title, path, unsaved changes, sheets, \
             cells), jobs running or finished, whether a call is in progress, the read/write roots, the author, and any \
             recovered (auto-saved) files waiting to be reopened. Always answers at once, even while a long call runs.",
            obj(json!({}), &[]),
            crate::tools::READ,
        ),
        tool(
            "cancel",
            "Cancel",
            "Stop the call in progress (no job_id) or a running job (job_id). It stops at the next safe point — between \
             formulas of a recalculation, rows being read, written or drawn, steps of a build — and the workbook is left exactly \
             as it was before that call. Answers at once ({cancelled, status}); the stopped call or job then ends with code \
             `cancelled` (job status `cancelled`). queued: true also drops calls waiting behind it.",
            obj(
                json!({
                    "job_id": string("The job to stop (from a call's answer or server_status); default: the call in progress"),
                    "queued": boolean("Also drop the calls waiting behind the running one (each answers `cancelled`)"),
                }),
                &[],
            ),
            crate::tools::SET,
        ),
        tool(
            "job_status",
            "Job status",
            "Progress and result of a job: status (running, done, failed, cancelled), progress 0..1, stage, steps and the stages \
             passed, then its result (or error). Long work (opening a very large file, a full recalculation, exporting or \
             rendering many pages, or any call that runs past --job-after-ms) answers with a job_id at once; poll this tool \
             with it. The result survives client timeouts. Without job_id: every job this server knows, each with its status and progress.",
            obj(json!({"job_id": string("The job id a call returned, e.g. \"job-3\"")}), &[]),
            crate::tools::READ,
        ),
        tool(
            "evict",
            "Evict",
            "For a supervisor: auto-save the open workbook's unsaved work to a recovered file inside the write root and close it. \
             The next call that needs it answers `evicted` with the file to reopen.",
            obj(json!({"reason": string("Why (shown to the agent)")}), &[]),
            crate::tools::SET,
        ),
        tool(
            "export_range",
            "Export range",
            "Write a range (default: the sheet's used range) as a CSV file and answer with its path, row and column counts: the \
             way to read a large range in one call (read_range returns a window per call). Values are written as Save As CSV writes \
             them. Streamed a row at a time, so any size works.",
            obj(
                json!({
                    "path": string("The .csv file to write (inside the write root)"),
                    "range": string("Range, e.g. \"A1:L500000\" or \"Sheet2!A:F\" (default: the used range)"),
                    "sheet": string("Sheet name (default: the active sheet)"),
                }),
                &["path"],
            ),
            crate::tools::SET,
        ),
    ];
    v.extend(more_definitions());
    v.extend(editing_definitions());
    v.extend(preview_definitions());
    v
}

/// WHIQ: the preview the platform's pane shows, the reading the agent does, and batches.
fn preview_definitions() -> Vec<Value> {
    let window = || {
        json!({
            "path": string("An .xlsx/.xlsm/.csv… file to read (inside the read root). It is opened once and kept open (its `document` handle comes back) so the next windows are quick; the active workbook stays the active one. Default: the `document` workbook"),
            "document": string("An open workbook's handle (default: the active one, when no `path` is given)"),
            "sheet": {"type": ["string", "integer"], "description": "Sheet name (any case) or 0-based index (default: the first visible sheet)"},
            "row_start": int("First row of the window, 1-based (default 1)"),
            "row_count": int("Rows in the window (default: a screenful, 100); no limit on the sheet's size"),
            "col_start": {"type": ["integer", "string"], "description": "First column, 1-based or letters (\"AA\"); default 1"},
            "col_count": int("Columns in the window (default: the used columns, at most 30)"),
        })
    };
    let mut preview = window();
    for (k, v) in [
        (
            "format",
            enumeration(
                "page (default): a whole self-contained HTML page with every visible sheet's tab; sheet: the window's <div class=\"sheet on\"> alone, to swap into a page; rows: the window's <tr> rows alone, to append under a table drawn with the same columns",
                &["page", "sheet", "rows"],
            ),
        ),
        ("headings", boolean("Row numbers and column letters (default true)")),
        ("other_sheets", boolean("In a page, also draw the first screenful of the other sheets so their tabs show at once (default true)")),
        (
            "max_cells",
            int("Most cells this window may draw (default 100000, at most 2000000); a larger window comes back in part with `window.next_rows`"),
        ),
        ("title", string("Name on the page (default: the file name)")),
        ("html_path", string("Write the HTML into this file (inside the write root) instead of returning it")),
    ] {
        preview[k] = v;
    }
    let mut md = window();
    md["row_count"] = int("Page size: most rows in this answer (default: as many as fit in max_bytes)");
    md["col_count"] = int("Columns to read (default: through the last used column)");
    for (k, v) in [
        (
            "continue_sheets",
            boolean("Go on into the sheets after `sheet` (default: true when no sheet is named, so one call reads a whole small workbook)"),
        ),
        ("formulas", boolean("Formula text (\"=SUM(B2:B9)\") instead of values for formula cells")),
        ("keep_empty_rows", boolean("Keep rows with nothing in them (default false: they are left out; every row carries its number)")),
    ] {
        md[k] = v;
    }
    vec![
        tool(
            "render_preview",
            "Render preview",
            "The workbook as one self-contained HTML page for a preview pane, drawn by GridCraft from its own model: sheet tabs, \
             cell values as displayed (number formats), fills, fonts, borders, alignment, merged cells, column widths, row \
             heights, frozen panes (sticky), conditional formats, table styles, sparklines, charts as inline SVG and pictures \
             where they sit; each formula cell carries its formula (data-f). No row or column limit: the call draws a window \
             (sheet, row_start, row_count, col_start, col_count; default the first screenful of the first sheet) and answers \
             with `window` (what was drawn, `more_rows`, `next_rows`) and `sheets` (each sheet's used range, rows and \
             columns) so the pane pages as the user scrolls. The HTML is `structuredContent.html` (and the second content \
             block).",
            obj(preview, &[]),
            // Like render_range: it can write a file (`html_path`).
            crate::tools::OVERWRITE,
        ),
        tool(
            "export_markdown",
            "Export as Markdown",
            "A sheet's content as Markdown tables (the row number first, column letters as the header; values as \
             displayed) for reading, any size: pages by `row_start` / `row_count` and by `max_bytes`, and `next` says where to \
             go on ({sheet, row_start}). Without `sheet` it reads every visible sheet in order, each under a `## Sheet (A1:F200)` \
             heading. The answer lists every sheet's used range, rows and columns (`sheets`). The text is \
             `structuredContent.markdown` (and the second content block).",
            obj(md, &[]),
            crate::tools::READ,
        ),
        tool(
            "batch",
            "Batch",
            "Run several commands in ONE call, in order, as one undo step: each operation is {\"command\": id, \"params\": {…}}, the \
             same as execute runs (list_commands finds the ids and their params). \
             Transactional by default: when one fails, the workbook is put back as it was before the batch (`rolled_back`) and \
             the error says which (`failed_at`, `results`). keepGoing: true runs the rest past a failure and keeps what worked; \
             transactional: false stops at the failure and keeps what ran before it. Example: {\"commands\": [{\"command\": \
             \"range.setValues\", \"params\": {\"range\": \"A1\", \"values\": [[\"Item\", \"Cost\"], [\"Rent\", 1200]]}}, \
             {\"command\": \"format.range\", \"params\": {\"range\": \"A1:B1\", \"bold\": true, \"fillColor\": \"#DDEBF7\"}}, \
             {\"command\": \"home.mergeCenter\", \"params\": {\"range\": \"D1:F1\"}}]}",
            obj(
                json!({
                    "commands": {"type": "array", "description": "The operations, in order: {command, params?}", "items": {"type": "object"}},
                    "keepGoing": boolean("Run the rest past a failure and keep what worked (default false)"),
                    "transactional": boolean("Put the workbook back as it was when an operation fails (default true unless keepGoing)"),
                }),
                &[],
            ),
            crate::tools::ANY,
        ),
    ]
}

const PAPERS: &[&str] = &["Letter", "Legal", "A4", "A3", "A5", "Tabloid", "Executive", "Ledger", "B5"];

/// The authoring, rendering and editing tools.
fn more_definitions() -> Vec<Value> {
    let png_common = || {
        json!({
            "sheet": string("Sheet name (default: the active sheet)"),
            "scale": number("Pixels per sheet pixel, 0.1–8 (default 2; 1 = 96 dpi)"),
            "gridlines": boolean("Draw gridlines (default true)"),
            "headings": boolean("Draw row numbers and column letters (default false)"),
            "path": string("Write the PNG here (inside the write root). Without it the picture comes back inline (up to 2 MB)"),
        })
    };
    let mut range_props = png_common();
    range_props["range"] = string("Range to draw, e.g. \"A1:F20\" or \"Sheet2!B2:H30\"");
    let mut sheet_props = png_common();
    sheet_props["max_pixels"] = int("Longest side in pixels (default 4000): the scale shrinks to fit");
    vec![
        tool(
            "render_range",
            "Render range",
            "A PNG picture of a range exactly as it prints: fills, borders, number formats, fonts, merged cells, conditional \
             formats, charts, pictures and shapes. Arabic and other complex scripts are shaped and right-to-left; right-to-left \
             sheets are mirrored. Give `path` to save the file, or get the picture inline.",
            obj(range_props, &["range"]),
            crate::tools::OVERWRITE,
        ),
        tool(
            "render_sheet",
            "Render sheet",
            "A PNG picture of a whole sheet (its print area, else everything used, charts included), scaled to fit `max_pixels`.",
            obj(sheet_props, &[]),
            crate::tools::OVERWRITE,
        ),
        tool(
            "export_pdf",
            "Export PDF",
            "Export the active sheet (or every sheet) to PDF with page setup: paper, orientation, fit to width, repeat header \
             rows, margins, gridlines, headings, header/footer. Every font is embedded as a subset (Latin in the cell's family \
             or its open substitute, Arabic shaped), so the PDF looks the same everywhere and its text can be selected; \
             `standard_fonts: true` gives the smallest file. The page \
             setup given is kept on the sheet (it prints the same way next time).",
            obj(
                json!({
                    "path": string("Destination .pdf (inside the write root). Without it the PDF comes back as base64"),
                    "sheets": enumeration("Which sheets (default: active)", &["active", "all"]),
                    "sheet": string("The sheet, by name (default: the active one)"),
                    "range": string("Print only this range of the active sheet, e.g. \"A1:H60\""),
                    "paper": enumeration("Paper size", PAPERS),
                    "orientation": enumeration("Page orientation", &["portrait", "landscape"]),
                    "fit_width": boolean("Fit all columns on one page width (pages run down as needed)"),
                    "fit_to_page": boolean("Fit the whole print area on one page"),
                    "repeat_header_rows": string("Rows repeated at the top of every page, e.g. \"1:1\" or \"1:2\""),
                    "margins": {"type": "object", "description": "Margins in inches: {left, right, top, bottom, header, footer}"},
                    "gridlines": boolean("Print gridlines"),
                    "headings": boolean("Print row and column headings"),
                    "header": string("Page header, e.g. \"&CQuarterly report\""),
                    "footer": string("Page footer, e.g. \"&CPage &P of &N\""),
                    "standard_fonts": boolean("Smallest file: PDF base fonts for plain Latin text (Arabic and other scripts stay embedded). Default false: every font embedded as a subset, so the PDF looks the same everywhere"),
                    "fonts": enumeration("Finer choice: embedded (default), auto (= standard_fonts), standard (base fonts only; non-Latin text is lost)", &["embedded", "auto", "standard"]),
                    "pages": string("Only these pages of the export, e.g. \"3\" or \"2-5\" (numbered as in the whole export)"),
                }),
                &[],
            ),
            crate::tools::OVERWRITE,
        ),
    ]
}

/// The authoring and in-place editing tools.
fn editing_definitions() -> Vec<Value> {
    vec![
        tool(
            "build_workbook",
            "Build workbook",
            "Create a complete workbook from JSON in one call and (with `path`) save it: sheets with a header row and rows of \
             values (strings starting with = are formulas), per-column number formats and widths, a frozen header, an \
             AutoFilter or a formatted table, merges, conditional formats, validation, right-to-left sheets, and native charts \
             (bar, column, line, pie, doughnut, area, scatter, combo with a secondary axis; title, axis titles, series by \
             range). Scatter series are solid straight lines with markers by default (`line: false` = markers only, \
             `markers: false` = the line alone, `line_width` in points, `color`; on the chart or per series), e.g. one \
             production line per trade. Formatting in the same call: `styles` [{range, bold, italic, font_size, font_color, \
             fill, borders, align, v_align, wrap, number_format}] per sheet, a cell object with its own look ({\"value\": \"\", \
             \"fill\": \"#3B82F6\"} paints a Gantt bar), `row_heights` in points, `column_widths`, `freeze` (\"C2\"). \
             `literal_strings: true` stores every string as the text it is (\"2.10\", \"1,234\", \"=x\", \"+5\"; no leading \
             apostrophe needed) and ISO dates (\"2026-04-03\", \"2026-04-03T08:30\") as dates shown yyyy-mm-dd; a single cell \
             can say {\"text\": \"2.10\"}, {\"date\": \"2026-04-03\"}, {\"formula\": \"=SUM(B2:B9)\"}. The result's \
             `document` handle names this workbook in later calls. Formulas are recalculated so the file opens with correct values. Example: {\"path\": \"report.xlsx\", \
             \"sheets\": [{\"name\": \"Sales\", \"header\": [\"Region\", \"Units\"], \"rows\": [[\"North\", 10], [\"Total\", \"=SUM(B2:B2)\"]], \
             \"columns\": [{\"width\": 20}, {\"format\": \"#,##0\"}], \"freeze_header\": true, \"table\": \"TableStyleMedium2\", \
             \"charts\": [{\"type\": \"column\", \"title\": \"Units\", \"series\": [{\"name\": \"Units\", \"values\": \"B2:B2\", \"categories\": \"A2:A2\"}]}]}]}",
            obj(
                json!({
                    "sheets": {"type": "array", "description": "Sheets: {name, header?, rows (cells: a value, or {text | formula | date | number | value + type?, plus look keys or style: {…}}), start?, columns?: [{header?, width?, format?}], number_formats?, column_widths?, freeze_header?, freeze?: \"C2\" | {rows, columns}, autofilter?, table?, header_style?, merges?, rtl?, charts?, conditional_formats?, validations?, styles?: [{range, bold?, italic?, underline?, font?, font_size?, font_color?, fill?, align?, v_align?, wrap?, indent?, rotation?, number_format?, borders?: \"all\" | \"outside\" | {top?, bottom?, left?, right?: \"thin\" | {style, color}}}], row_heights?: [{row, height (points)}] | {\"3\": 20}, literal_strings?, iso_dates?}", "items": {"type": "object"}},
                    "charts": {"type": "array", "description": "Charts naming their sheet: {sheet, type|kind: bar|column|col|line|pie|doughnut|area|scatter|combo, title?, x_title|xTitle?, y_title|yTitle?, series: [{name, values|valRange, categories|catRange|xRange, type?, secondary?, color?, line?, markers?, line_width?}], lineSeries? (combo lines), data?: \"A1:C9\" (or areas over the same rows or columns, \"A1:A9,D1:D9\", as Excel), scatter: line? (default true: solid straight lines), markers? (default true), line_width? (points, default 2.25), color? (\"#RRGGBB\", every series), at?: \"H2\" | anchor?: {fromCol, fromRow, toCol, toRow}, legend?, hideLegend?, data_labels?, stacked?, width?, height?} (also accepted per sheet)", "items": {"type": "object"}},
                    "path": string("Save the workbook here (inside the write root); without it the workbook stays open unsaved"),
                    "literal_strings": boolean("Every sheet: strings are stored as the text they are, never read as numbers, formulas or dates (ISO dates excepted, see iso_dates). Default false: strings are typed input, as in Excel"),
                    "iso_dates": boolean("With literal_strings: ISO dates and date-times are dates, shown yyyy-mm-dd (default true)"),
                    "title": string("Document title"),
                    "author": string("Document author (default: the caller)"),
                    "company": string("Company"),
                    "subject": string("Subject"),
                }),
                &["sheets"],
            ),
            crate::tools::OVERWRITE,
        ),
        tool(
            "close_workbook",
            "Close workbook",
            "Close an open workbook (by its `document` handle, default the active one) to free its memory. A workbook with \
             unsaved changes stays open unless `discard: true`. The other open workbooks are untouched.",
            obj(json!({"discard": boolean("Close even with unsaved changes (they are lost). Default false")}), &[]),
            crate::tools::OVERWRITE,
        ),
    ]
}

fn enumeration(desc: &str, values: &[&str]) -> Value {
    json!({"type": "string", "enum": values, "description": desc})
}

/// The WHIQ tools that upstream's dispatcher doesn't know.
pub(crate) fn dispatch_extra(b: &mut dyn Backend, name: &str, a: &Args) -> Result<Value, String> {
    match name {
        "render_range" | "render_sheet" => render(b, name, a),
        // (item 29.8) `sheet`: that sheet's PDF (save's schema has it; it was the active sheet's whatever `sheet` said)
        "export_pdf" => with_sheet(b, a, |b| export_pdf(b, a)),
        "build_workbook" => {
            let mut p = Value::Object(a.clone());
            // The caller (or --author) is the new workbook's author and last modifier.
            let user = b.set_user("GridCraft User").inspect(|u| {
                b.set_user(u);
            });
            if let Some(u) = user.filter(|u| !u.is_empty() && u != "GridCraft User") {
                if p.get("author").is_none() {
                    p["author"] = json!(u);
                }
                p["last_modified_by"] = json!(u);
            }
            let mut v = exec(b, "file.build", p)?;
            v["next_step"] = json!(if a.get("path").is_some() {
                "the workbook is saved and open: edit it further, or render to look at it"
            } else {
                "the workbook is open: save with a path to keep it"
            });
            Ok(v)
        }
        "close_workbook" => {
            let handle = b.active_document();
            let discard = a.get("discard").and_then(Value::as_bool).unwrap_or(false);
            // (item 26, B56: closing unsaved work without `discard` only queued the desktop's "save changes?" dialog, which a call
            // with no window refuses — so the unsaved work is said here, before the close)
            if !discard && exec(b, "document.inspect", json!({}))?["dirty"] == true {
                return Err("the workbook has unsaved changes: save it first, or pass discard: true to close it anyway".into());
            }
            let r = exec(b, "file.close", json!({"force": true}))?;
            if r["closed"] != true {
                return Err(format!("the workbook was not closed: {r}"));
            }
            Ok(json!({"closed": handle, "active_document": b.active_document()}))
        }
        // WHIQ (2026-11-01): these commands answer null — the tool says what it did and where, so an agent need not read back.
        // (a sheet prefix in rows / cols names the sheet, as `sheet` does: item 26, it was dropped and the active sheet changed)
        // WHIQ: no position given → after the LAST sheet, as the tool says (the engine's own default is Excel's "+":
        // after the active sheet, which put an agent's second new sheet at position 1).
        other => Err(format!("unknown tool `{other}`")),
    }
}

/// What a save would drop from the .xlsx / .xlsm at `path`: the workbook saved into a scratch file and compared with the file part
/// by part (neither package held in memory; binary parts compare by their zip CRC). `opened`: the workbook as the open just read
/// it from that file (item 29.8, blind review H2: it was read a second time — on a 200,000-row workbook 3.8 s and 220 MB more);
/// without it the file is read here.
pub(crate) fn roundtrip_value(path: &str, opened: Option<std::sync::Arc<gridcraft_engine::model::Workbook>>) -> Result<Value, String> {
    gridcraft_engine::core::progress::step_in("round trip: reading", 0, 2);
    let wb = match opened {
        Some(wb) => wb,
        None => std::sync::Arc::new(match gridcraft_engine::io::open_xlsx_file(path).map_err(|e| format!("{path}: {e}"))? {
            Some((wb, _)) => wb,
            None => {
                let bytes = gridcraft_engine::io::read_file(path).map_err(|e| e.to_string())?;
                gridcraft_engine::io::open_bytes(path, &bytes).map_err(|e| format!("{path}: {e}"))?.0
            }
        }),
    };
    gridcraft_engine::core::progress::step_in("round trip: saving and comparing", 1, 2);
    let kind = gridcraft_engine::xlsx::XlsxKind::from_path(path);
    static SCRATCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let scratch = std::env::temp_dir().join(format!(
        "gridcraft-roundtrip-{}-{}.xlsx",
        std::process::id(),
        SCRATCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let r = (|| -> Result<Value, String> {
        {
            let f = std::fs::File::create(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
            let mut w = std::io::BufWriter::with_capacity(1 << 20, f);
            gridcraft_engine::xlsx::write_xlsx_into_with(&wb, kind, &mut w, gridcraft_engine::io::XLSX_FUNCTIONS).map_err(|e| format!("{path}: {e}"))?;
            std::io::Write::flush(&mut w).map_err(|e| e.to_string())?;
        }
        let before = gridcraft_engine::io::open_for_read(path).map_err(|e| e.to_string())?;
        let after = std::fs::File::open(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
        crate::roundtrip::compare_readers(std::io::BufReader::new(before), std::io::BufReader::new(after)).map_err(|e| format!("{path}: {e}"))
    })();
    let _ = std::fs::remove_file(&scratch);
    let mut v = r?;
    v["path"] = json!(path);
    if v["lossless"] != true {
        v["next_step"] = json!("the parts listed under problems would change on save: tell the owner before editing, or keep the original file");
    }
    Ok(v)
}

/// (item 29.8, owner 2026-11-30, D2 A; the templates too, item 29.8.4) the open of an .xlsx, .xlsm, .xltx or .xltm says what a save would drop (`would_drop`), so the agent knows
/// before it edits a customer's workbook; nothing is said when nothing would be. A check that cannot be made says so.
fn save_check(b: &dyn Backend, v: &mut Value, a: &Args) {
    let Some(path) = a.get("path").and_then(Value::as_str) else { return };
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "xlsx" | "xlsm" | "xltx" | "xltm") || !v.is_object() {
        return;
    }
    // a file that is not a package (text named .xlsx, read as delimited text: the answer's warnings say so) has no parts to keep
    let mut magic = [0u8; 4];
    let read = gridcraft_engine::io::open_for_read(path)
        .map_err(|e| e.to_string())
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic).map_err(|e| e.to_string()));
    if read.is_err() || &magic != b"PK\x03\x04" {
        return;
    }
    // the workbook the open just read, when it is that file with nothing changed (an open of a file already open with edits is
    // read again from the file)
    let same = |p: &str| std::fs::canonicalize(p).ok().zip(std::fs::canonicalize(path).ok()).is_some_and(|(x, y)| x == y);
    let opened = b.snapshot().filter(|s| !s.dirty && s.path.as_deref().is_some_and(same)).map(|s| s.wb);
    match roundtrip_value(path, opened) {
        Ok(r) if r["lossless"] == true => {}
        Ok(r) => {
            v["would_drop"] = r["problems"].clone();
            v["next_step"] = json!("a save would drop what would_drop lists: tell the user before editing, or keep the original file");
        }
        Err(e) => v["save_check"] = json!(format!("what a save would drop could not be checked: {e}")),
    }
}

/// WHIQ (item 26, fault B50): the arguments with `sheet` set from a sheet prefix of `key` ("Data!5:7"); a prefix and a `sheet`
/// that name two sheets are refused.
pub(crate) fn span_sheet(a: &Args, key: &str) -> Result<Args, String> {
    let Some((Some(prefix), _)) = a.get(key).and_then(Value::as_str).map(|r| split_sheet(r.trim())) else { return Ok(a.clone()) };
    match a.get("sheet").and_then(Value::as_str) {
        Some(s) if !s.eq_ignore_ascii_case(&prefix) => Err(format!("`{key}` names the sheet \"{prefix}\" and `sheet` names \"{s}\": give one sheet")),
        _ => {
            let mut out = a.clone();
            out.insert("sheet".into(), json!(prefix));
            Ok(out)
        }
    }
}

/// `"7"` → `"7:7"`, `"C"` → `"C:C"`, `"5-7"` → `"5:7"`; a sheet prefix is taken off (span_sheet made it the `sheet`).
pub(crate) fn span(a: &Args, key: &str) -> String {
    let raw = match a.get(key) {
        Some(Value::String(t)) => t.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    };
    let t = split_sheet(raw.trim()).1.trim().replace('-', ":").replace(' ', "");
    if t.contains(':') { t } else { format!("{t}:{t}") }
}

/// Runs `f` with `sheet` (when given) active, then puts the previous active sheet back.
/// The name of the workbook's active sheet (document.inspect), if it says.
fn active_sheet_name(b: &mut dyn Backend) -> Option<String> {
    let info = b.call("document.inspect", json!({})).ok()?;
    let i = info["activeSheet"].as_u64()? as usize;
    let sh = info["sheets"].as_array()?.get(i)?.clone();
    sh.as_str().map(str::to_string).or_else(|| sh["name"].as_str().map(str::to_string))
}

/// A structural command's null answer made a confirmation: what it did and on which sheet (WHIQ, 2026-11-01).
pub(crate) fn confirmed(b: &mut dyn Backend, a: &Args, v: Value, what: Value) -> Result<Value, String> {
    if !v.is_null() {
        return Ok(v);
    }
    let sheet = a.get("sheet").and_then(Value::as_str).map(str::to_string).or_else(|| active_sheet_name(b));
    let mut out = what;
    out["ok"] = json!(true);
    out["sheet"] = json!(sheet);
    Ok(out)
}

/// The sheet an operation names (its `sheet`, or a `Sheet!A1` range / cell), if any.
/// The reference keys an operation names cells with.
const CELL_KEYS: [&str; 6] = ["range", "cell", "ref", "target", "rows", "cols"];

/// Whether operation `op` names cells (a reference key): only then can it land on the wrong sheet.
fn names_cells(op: &Value) -> bool {
    let o = op.get("params").unwrap_or(op);
    CELL_KEYS.iter().any(|k| o.get(*k).and_then(Value::as_str).is_some_and(|r| !r.trim().is_empty()))
}

fn named_sheet(op: &Value) -> Option<String> {
    let o = op.get("params").or_else(|| op.get("args")).or_else(|| op.get("arguments")).unwrap_or(op);
    if let Some(s) = o.get("sheet").and_then(Value::as_str) {
        return Some(s.to_string());
    }
    CELL_KEYS
        .iter()
        .find_map(|k| o.get(*k).and_then(Value::as_str))
        .and_then(|r| r.rsplit_once('!').map(|(sh, _)| sh.trim_matches('\'').to_string()))
}

pub(crate) fn with_sheet(b: &mut dyn Backend, a: &Args, f: impl FnOnce(&mut dyn Backend) -> Result<Value, String>) -> Result<Value, String> {
    let Some(sheet) = a.get("sheet").and_then(Value::as_str) else { return f(b) };
    let before = b.call("document.inspect", json!({}))?["activeSheet"].as_u64();
    exec(b, "sheet.activate", json!({"sheet": sheet}))?;
    let r = f(b);
    if let Some(i) = before {
        let _ = exec(b, "sheet.activate", json!({"sheet": i}));
    }
    r
}

/// Largest inline picture (bytes of PNG). The picture is an image block of its own, outside the answer-size rule.
// AGREED LIMIT (owner, 2026-11-28): 2 MiB — a picture larger than this is not returned inline, said ("pass `path`") — why: item 26 rule 5, "Timers, memory, and safety - agreed" — arbitrary by agreement.
const MAX_INLINE_PNG: usize = 2 * 1024 * 1024;

fn render(b: &mut dyn Backend, name: &str, a: &Args) -> Result<Value, String> {
    let mut p = pick(a, &["range", "sheet", "scale", "gridlines", "headings", "path"]);
    if name == "render_sheet" {
        p["maxPixels"] = json!(a.get("max_pixels").and_then(Value::as_f64).unwrap_or(4000.0));
        if let Some(o) = p.as_object_mut() {
            o.remove("range");
        }
    }
    if let Some(r) = a.get("range").and_then(Value::as_str)
        && let (Some(sheet), _) = split_sheet(r)
    {
        p["sheet"] = json!(sheet);
    }
    let mut v = exec(b, "file.renderPng", p)?;
    if let Some(data) = v.as_object_mut().and_then(|o| o.remove("base64")) {
        let size = v["bytes"].as_u64().unwrap_or(0) as usize;
        if size > MAX_INLINE_PNG {
            return Err(format!(
                "the picture is too large to return inline ({size} bytes): pass `path` to save it, or a lower `scale` (render it in parts too large)"
            ));
        }
        v["__image"] = json!({"data": data, "mimeType": "image/png"});
    }
    Ok(v)
}

fn export_pdf(b: &mut dyn Backend, a: &Args) -> Result<Value, String> {
    let mut setup = Map::new();
    for (from, to) in [
        ("paper", "paper"),
        ("orientation", "orientation"),
        ("margins", "margins"),
        ("gridlines", "gridlines"),
        ("headings", "headings"),
        ("header", "header"),
        ("footer", "footer"),
    ] {
        if let Some(v) = a.get(from).filter(|v| !v.is_null()) {
            setup.insert(to.into(), v.clone());
        }
    }
    if a.get("fit_width").and_then(Value::as_bool) == Some(true) {
        setup.insert("fitWidth".into(), json!(1));
        setup.insert("fitHeight".into(), json!(0));
    }
    if let Some(rows) = a.get("repeat_header_rows").and_then(Value::as_str) {
        let rows = rows.trim();
        let rows = match rows.parse::<u32>() {
            Ok(n) if n >= 1 => format!("1:{n}"),
            _ => rows.trim_start_matches('$').to_string(),
        };
        setup.insert("titleRows".into(), json!(rows));
    }
    let all = a.get("sheets").and_then(Value::as_str) == Some("all");
    if !setup.is_empty() {
        let sheets: Vec<String> = if all {
            b.call("document.inspect", json!({}))?["sheets"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|s| s["name"].as_str().map(str::to_string))
                .collect()
        } else {
            vec![]
        };
        if sheets.is_empty() {
            exec(b, "pageLayout.pageSetup", Value::Object(setup.clone()))?;
        }
        for sh in sheets {
            let mut p = setup.clone();
            p.insert("sheet".into(), json!(sh));
            exec(b, "pageLayout.pageSetup", Value::Object(p))?;
        }
    }
    let mut p = pick(a, &["path", "sheets", "range", "fit_to_page", "pages"]);
    if let Some(o) = p.as_object_mut()
        && let Some(f) = o.remove("fit_to_page")
    {
        o.insert("fitToPage".into(), f);
    }
    if a.get("standard_fonts").and_then(Value::as_bool) == Some(true) {
        p["standardFonts"] = json!(true);
    } else {
        p["fonts"] = json!(a.get("fonts").and_then(Value::as_str).unwrap_or("embedded"));
    }
    let v = exec(b, "file.exportPdf", p)?;
    // an inline PDF is base64 text in the answer: one larger than the answer-size rule can carry is refused with the way to
    // get it (item 26: the trim replaced it with "ask for a smaller part", and a cut base64 is no PDF)
    if let Some(data) = v.get("base64").and_then(Value::as_str)
        && data.len() > crate::answer_cap::MAX_ANSWER_CHARS - 4096
    {
        return Err(format!("the PDF is too large to return inline ({} bytes of base64): pass `path` to save it in the write root", data.len()));
    }
    Ok(v)
}

/// WHIQ: the tools that drive the desktop app's window (they work only with `--connect` to a running app).
pub const DESKTOP_ONLY: [&str; 1] = ["screenshot"];

/// WHIQ: the tools as `tools/list` answers them: without a desktop app attached (`has_ui` false: the headless
/// server), the desktop-only tools are not listed — hidden, not removed: their code stays, and a call to one still
/// answers that it needs the desktop app.
pub fn listed_tools(has_ui: bool) -> Vec<Value> {
    crate::agent::public_definitions(has_ui)
}

/// Upstream's and the WHIQ tools with the test hooks when enabled.
pub fn all_definitions() -> Vec<Value> {
    let mut defs = crate::tools::tool_definitions();
    if test_hooks_from_env() {
        defs.extend(with_globals(vec![
            tool(
                "debug_sleep",
                "Debug: sleep",
                "Contract-test hook: hold the document for `ms` milliseconds.",
                obj(json!({"ms": int("Milliseconds")}), &[]),
                crate::tools::READ,
            ),
            tool("debug_panic", "Debug: panic", "Contract-test hook: panic inside a call.", obj(json!({}), &[]), crate::tools::READ),
        ]));
    }
    defs
}

/// Adds `caller` and `async` to every tool, `overwrite` to the ones that write files, and
/// `offset`/`limit` to the list tools.
pub fn with_globals(mut tools: Vec<Value>) -> Vec<Value> {
    for t in &mut tools {
        let name = t["name"].as_str().unwrap_or("").to_string();
        if let Some(files) = files_meta(&name) {
            t["_meta"] = json!({"whiq/files": files});
        }
        let read_only = t["annotations"]["readOnlyHint"].as_bool() == Some(true);
        let Some(props) = t["inputSchema"]["properties"].as_object_mut() else { continue };
        props.insert("caller".into(), string("Who this call is for: the author of comments and of the file's last-modified-by (default --author)"));
        if !CONTROL_TOOLS.contains(&name.as_str()) {
            props.insert("async".into(), boolean("Answer at once with a job_id (default: long work becomes a job by itself)"));
            // WHIQ (item 26): a read-only tool pages a long answer by size (continue_from; calling it again changes nothing). Any other
            // tool's long answer is cut by structure and saved whole to a file (answer_cap): it takes no continue_from, as calling it
            // again would repeat its changes.
            // (read_range pages by range: its answer names the next range to read)
            if read_only && name != "read_range" {
                props.entry("continue_from").or_insert(int("Resume an answer cut by size"));
            }
            // (item 29.8) a command that changes nothing pages as the read tools it replaced did (list_comments, list_functions…)
            if name == "execute_command" {
                props.entry("continue_from").or_insert(int("Resume an answer cut by size (a command that changed nothing: a read)"));
            }
            if name == "export_markdown" {
                props.insert(
                    "max_bytes".into(),
                    int("Largest page of Markdown to return (default and most: 114688, the answer-size rule less the room for the rest of the answer; at least 1024)"),
                );
            }
        }
        if !CONTROL_TOOLS.contains(&name.as_str()) && !OPENS_DOCUMENT.contains(&name.as_str()) && !NEEDS_NO_DOCUMENT.contains(&name.as_str()) {
            props.insert("document".into(), string("The workbook's handle (default: the active one)"));
        }
        if WRITES_FILES.contains(&name.as_str()) {
            props.insert("overwrite".into(), boolean("Replace an existing file (default: it is kept as OLD_<name>)"));
        }
        if matches!(name.as_str(), "list_commands" | "list_functions") {
            props.insert("offset".into(), int("Skip this many items (continue_from of a trimmed result)"));
            props.insert("limit".into(), int("Return at most this many items"));
        }
        if name == "read_range" {
            // (item 26: 1 to 1,000,000, the engine's most for one read; outside it the call is refused, it was clamped)
            props.insert(
                "max_cells".into(),
                // AGREED LIMIT (owner, 2026-11-28): 1,000,000 cells — the most one read_range part asks for (sheet.read's own most) — why: item 26 rule 6, "Necessary limits - agreed" — necessary because a part is held in memory whole before it is cut to the answer.
                json!({"type": "integer", "minimum": 1, "maximum": 1_000_000, "description": "Most cells to return in one call (default 10000, at most 1000000); the rest is reached with next_range"}),
            );
        }
    }
    tools
}

// ---------------------------------------------------------------- the pipeline

/// Runs one tool through the whole contract. `name` must be a known tool (resolve it with
/// [`contract::normalize_tool_name`] first).
pub fn run_tool(b: &mut dyn Backend, st: &mut CallState, name: &str, args: &Value) -> ToolResult {
    let mut warnings = std::mem::take(&mut st.call_warnings);
    // (item 26, A32: the first call that works on the blank workbook the server starts with says so)
    // (checked once, on the workbook itself: a session started on a file — --in, --sample, the app's workbook with --connect — is
    // not on the blank one; item 26 blind review)
    // (item 29.8) a command that reads no workbook (the function list, a removed tool once) is not "on the blank workbook" either
    let reads_no_document =
        name == "execute_command" && args.get("command").and_then(Value::as_str).is_some_and(|c| c.eq_ignore_ascii_case("formulas.functions"));
    if !st.opened
        && !st.blank_said
        && !NEEDS_NO_DOCUMENT.contains(&name)
        && !CONTROL_TOOLS.contains(&name)
        && !reads_no_document
        && args.get("document").is_none()
    {
        st.blank_said = true;
        let blank = b.call("document.inspect", json!({})).is_ok_and(|i| {
            i["path"].is_null() && i["dirty"] != true && i["sheets"].as_array().is_some_and(|s| s.len() == 1 && s[0]["usedRange"].is_null())
        });
        if blank {
            warnings.push(
            "no workbook was opened or created in this session: this call worked on the blank workbook the server starts with (Book1); open or new first, or save with a path to keep this one".into(),
            );
        }
    }
    let defs = all_definitions();
    let Some(def) = defs.iter().find(|d| d["name"] == name) else {
        let names: Vec<&str> = defs.iter().filter_map(|d| d["name"].as_str()).collect();
        let near = contract::closest(name, names.iter().copied(), 3);
        return ToolResult::failure(
            &ToolError::new(
                "not_found",
                format!("there is no tool `{name}`"),
                "call tools/list to see the tools; the closest are listed in `closest`",
            )
            .with("closest", json!(near)),
        );
    };
    let empty = Map::new();
    let raw = match args {
        Value::Object(o) => o,
        Value::Null => &empty,
        _ => {
            return ToolResult::failure(&ToolError::new(
                "invalid_argument",
                "tool arguments must be a JSON object",
                format!("pass the arguments as an object, e.g. {}", example_args(def)),
            ));
        }
    };
    let (mut a, mut fixes) = contract::normalize_args(&def["inputSchema"], raw);
    warnings.append(&mut fixes);
    // `continue_from` (the shared continuation) on a tool that pages with `offset`.
    if def["inputSchema"]["properties"]["offset"].is_object()
        && !a.contains_key("offset")
        && let Some(n) = raw.get("continue_from").and_then(Value::as_u64)
    {
        a.insert("offset".into(), json!(n));
    }
    if let Err(e) = check_arguments(name, &Value::Object(a.clone())) {
        return ToolResult::failure(&invalid_argument(def, &e));
    }
    if let Some(ev) = &st.evicted
        && !NEEDS_NO_DOCUMENT.contains(&name)
    {
        // WHIQ: a save is never lost to an eviction: the workbook's auto-saved copy (or its
        // unchanged original) is written where the save asks, byte for byte, without opening it.
        let overwrite = !st.settings.old_copies || raw.get("overwrite").is_some_and(|v| v.as_bool() == Some(true));
        if let Some(r) = save_evicted(name, &Value::Object(a.clone()), ev, overwrite) {
            return match r {
                Ok(v) => ToolResult::json(&v),
                Err(e) => ToolResult::failure(&e),
            };
        }
        return ToolResult::failure(&ev.error());
    }
    // WHIQ: `document` names the workbook a call acts on; the active one is restored after.
    let target = a.get("document").and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(crate::backend::handle_of)));
    let restore = match &target {
        None => None,
        Some(h) => {
            let before = b.active_document();
            match b.select_document(h) {
                Ok(()) => before,
                Err(_) if !b.has_handles() => {
                    return ToolResult::failure(&ToolError::new(
                        "not_available",
                        "document handles exist in the headless server only",
                        "leave out `document`: the call acts on the app's active workbook",
                    ));
                }
                Err(open) => {
                    let near = contract::closest(h, open.iter().map(String::as_str), 3);
                    return ToolResult::failure(
                        &ToolError::new(
                            "not_found",
                            format!("no open workbook has the handle `{h}` (closed, evicted or never opened)"),
                            "use a handle from server_status `documents`, or open the file again with open",
                        )
                        .with("closest", json!(near))
                        .with("open_documents", json!(open)),
                    );
                }
            }
        }
    };
    let caller = raw.get("caller").and_then(Value::as_str).map(str::to_string).or_else(|| st.settings.author.clone());
    let overwrite = !st.settings.old_copies
        || raw.get("overwrite").is_some_and(|v| v.as_bool() == Some(true) || v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true")));
    let previous_user = caller.as_deref().and_then(|c| b.set_user(c));
    // Saves carry who saved; exports and renders change nothing in the workbook.
    let stamp = caller.as_deref().filter(|_| name == "save_workbook");
    let _ = gridcraft_engine::io::save_policy::take_reports();
    // (item 29.8) what the call does to the open workbooks, from their state before and after it
    let docs_before = b.doc_states();
    let active_before = b.active_document();
    let r = gridcraft_engine::io::save_policy::allow_overwrite(overwrite, || {
        whole(b, name, "call", |b| {
            if let Some(c) = stamp {
                b.stamp_author(c);
            }
            dispatch(b, st, name, &a, &mut warnings)
        })
    });
    if let Some(p) = previous_user {
        b.set_user(&p);
    }
    // The document a call opened stays active; otherwise the one active before comes back (when
    // it is still open), so calls without a handle keep acting where they did.
    let handle = OPENS_DOCUMENT.contains(&name).then(|| b.active_document()).flatten();
    if let Some(prev) = restore
        && !OPENS_DOCUMENT.contains(&name)
    {
        let _ = b.select_document(&prev);
    }
    let reports = gridcraft_engine::io::save_policy::take_reports();
    let docs_touched = crate::agent::with_active(crate::agent::touched(&docs_before, &b.doc_states()), active_before, b.active_document());
    match r {
        Ok(v) => {
            if matches!(name, "open_workbook" | "new_workbook" | "build_workbook") {
                st.evicted = None;
                st.opened = true;
            }
            let mut v = v;
            if let (Some(h), Some(o)) = (&handle, v.as_object_mut()) {
                o.insert("document".into(), json!(h));
            }
            // (item 29.8) a command that changed no workbook is a read: its long answer pages by size, as the read tools the
            // commands replaced did, and is not cut to 25 by the list rule of a call that changes something
            let changed_nothing = docs_touched.is_none();
            if let Some(t) = docs_touched {
                if !v.is_object() {
                    v = json!({"result": v});
                }
                v["documents_touched"] = t;
            }
            let read_only = def["annotations"]["readOnlyHint"].as_bool() == Some(true) || (name == "execute_command" && changed_nothing);
            let from = raw
                .get("continue_from")
                .and_then(Value::as_u64)
                // (read_range pages by range and takes no continue_from: it is not read here either)
                .filter(|_| read_only && name != "read_range" && !def["inputSchema"]["properties"]["offset"].is_object())
                .unwrap_or(0);
            // WHIQ: a preview's HTML and a read's Markdown are paged by their tools (window,
            // max_bytes), not cut by the result trim; they also come as their own content block.
            let mut big = None;
            if let (Some(key), Some(o)) = (BIG_TEXT.iter().find(|(t, _)| *t == name).map(|(_, k)| *k), v.as_object_mut())
                && let Some(Value::String(t)) = o.remove(key)
            {
                big = Some((key, t));
            }
            // WHIQ (item 26): the answer-size rule, the platform's (answer_cap). A read-only tool pages by size under it; any other
            // tool's answer over it is cut by structure, the whole answer saved in the write root.
            // a picture is its own content block, not part of the JSON the rule measures (item 26: it was replaced by "ask for a
            // smaller part" when the trim counted it)
            let image = v.as_object_mut().and_then(|o| o.remove("__image"));
            let mut v = if read_only {
                // (a page that still does not fit — no list to page, or one item larger than the rule — is cut by structure, the
                // whole answer in the write root: item 26 blind review, a get_cell of a long text was replaced by "too large")
                let dir = b.roots().1;
                crate::answer_cap::cap(contract::trim_from(v, from as usize, crate::answer_cap::MAX_ANSWER_CHARS), name, dir.as_deref(), "")
            } else {
                // (the list rule first: a tool that changes the workbook lists 25 of a long list, with the total and the file)
                let dir = b.roots().1;
                crate::answer_cap::cap(crate::answer_cap::listed(v, name, dir.as_deref()), name, dir.as_deref(), "")
            };
            warnings.append(&mut st.notices);
            if !v.is_object() && (reports.iter().any(|r| r.previous_renamed_to.is_some()) || !warnings.is_empty()) {
                v = json!({"result": v});
            }
            let renamed: Vec<Value> = reports
                .iter()
                .filter_map(|r| {
                    r.previous_renamed_to.as_ref().map(|old| json!({"path": r.path.display().to_string(), "previous": old.display().to_string()}))
                })
                .collect();
            if !renamed.is_empty() {
                for r in &reports {
                    if let Some(old) = &r.previous_renamed_to {
                        warnings.push(format!(
                            "{} already existed: it was renamed to {} (pass overwrite: true to replace a file instead)",
                            r.path.display(),
                            old.display()
                        ));
                    }
                }
                v["notice"] = json!(format!(
                    "an existing file was kept: {} (pass overwrite: true to replace instead)",
                    renamed.iter().filter_map(|r| r["previous"].as_str()).collect::<Vec<_>>().join(", ")
                ));
                v["previous_files_renamed"] = Value::Array(renamed);
            }
            if !warnings.is_empty() {
                match v.get_mut("warnings").and_then(Value::as_array_mut) {
                    Some(list) => list.extend(warnings.into_iter().map(Value::String)),
                    None => v["warnings"] = json!(warnings),
                }
            }
            // (item 26, from DeckCraft's blind review: what is added after the rules — the warnings, the renamed files — is held to them
            // too: 25 of a long list with its total and the file, and the answer within the rule)
            let dir = b.roots().1;
            for k in ["warnings", "previous_files_renamed"] {
                if v.get(k).and_then(Value::as_array).is_some_and(|a| a.len() > crate::answer_cap::LISTED)
                    && let Value::Object(cut) = crate::answer_cap::listed(json!({ k: v[k].take() }), name, dir.as_deref())
                {
                    for (kk, vv) in cut {
                        v[kk] = vv;
                    }
                }
            }
            let v = crate::answer_cap::cap(v, name, dir.as_deref(), "");
            let mut r = ToolResult::json(&v);
            if let Some((key, text)) = big {
                if let Some(s) = r.structured.as_mut().and_then(Value::as_object_mut) {
                    s.insert(key.to_string(), json!(text));
                }
                r.content.push(json!({"type": "text", "text": text}));
            }
            if let Some(img) = image {
                r.content.push(json!({"type": "image", "data": img["data"], "mimeType": img["mimeType"]}));
            }
            r
        }
        // (item 29.8) a failed call names what it did all the same: a batch past a failure keeps the operations before it
        Err(e) => {
            let mut r = ToolResult::failure(&e);
            if let (Some(t), Some(Value::Object(sc))) = (docs_touched, r.structured.as_mut()) {
                sc.insert("documents_touched".into(), t);
            }
            r
        }
    }
}

/// An example of a tool's arguments from its schema: the required ones with placeholders.
fn example_args(def: &Value) -> String {
    let schema = &def["inputSchema"];
    let mut o = Map::new();
    for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let p = &schema["properties"][r];
        let ex = match p["type"].as_str() {
            Some("array") => json!([]),
            Some("boolean") => json!(true),
            Some("number" | "integer") => json!(1),
            Some("object") => json!({}),
            _ => match p["enum"].as_array().and_then(|e| e.first()) {
                Some(first) => first.clone(),
                None => json!(format!("<{r}>")),
            },
        };
        o.insert(r.to_string(), ex);
    }
    Value::Object(o).to_string()
}

fn invalid_argument(def: &Value, msg: &str) -> ToolError {
    let props: Vec<&str> = def["inputSchema"]["properties"].as_object().map(|p| p.keys().map(String::as_str).collect()).unwrap_or_default();
    ToolError::new(
        "invalid_argument",
        msg,
        format!("call {} again with arguments like {}", def["name"].as_str().unwrap_or("the tool"), example_args(def)),
    )
    .with("accepted_arguments", json!(props))
}

fn dispatch(b: &mut dyn Backend, st: &mut CallState, name: &str, a: &Args, warnings: &mut Vec<String>) -> Result<Value, ToolError> {
    match name {
        "server_status" => Ok(status_value(b.snapshot().as_ref(), b.roots(), &st.settings, json!({"jobs": []}))),
        "evict" => Ok(json!({"evicted": [], "note": "eviction exists under `gridcraft-cli mcp`"})),
        "job_status" if a.get("job_id").is_none() => Ok(json!({"jobs": []})),
        "job_status" => Err(ToolError::new(
            "not_found",
            "this server runs calls synchronously and has no jobs",
            "the result of every call is in its own answer; jobs exist under `gridcraft-cli mcp`",
        )),
        "debug_sleep" => {
            let ms = a.get("ms").and_then(Value::as_u64).unwrap_or(1000).min(600_000);
            // Sleeps in 5 ms steps, each a safe point for `cancel` (no clock: wasm-safe).
            let steps = ms.div_ceil(5);
            for k in 0..steps {
                gridcraft_engine::core::cancel::checkpoint();
                gridcraft_engine::core::progress::step_in("sleeping", k, steps);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Ok(json!({"slept_ms": ms}))
        }
        "cancel" => Ok(json!({"cancelled": false, "status": "not_running", "next_step": "no call is running: nothing to stop"})),
        "debug_panic" => provoked_panic(),
        "read_range" => read_range(b, st, a),
        "export_range" => export_range(b, a),
        "render_preview" => render_preview(b, st, a),
        "export_markdown" => export_markdown(b, st, a),
        "batch" => batch(b, a, warnings),
        // WHIQ (item 26, B52): a delete names what it deletes (with none it deleted the active sheet, or the sheet's last chart); a
        // sheet named by text is the sheet of that name ("2" was the third sheet unless one was named "2"), by a number its index
        "list_commands" => {
            let mut v = b.call("engine.commands", pick(a, &["search"])).map_err(|e| classify(b, name, a, &e))?;
            crate::agent::with_extras(&mut v);
            // (item 29.8) the MCP's own command: several formats of a range in one step
            let q = a.get("search").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
            let entry = crate::agent::format_range_entry();
            // a substring of its id or label, as the engine's own entries are searched
            let label = entry["label"].as_str().unwrap_or("").to_ascii_lowercase();
            let hit = q.is_empty() || "format.range".contains(q.as_str()) || label.contains(q.as_str());
            if hit && let Some(l) = v.as_array_mut() {
                l.insert(0, entry);
            }
            Ok(paged(v, a))
        }
        "execute_command" => execute_command(b, a, warnings),
        "open_workbook" => {
            let mut v = crate::tools::dispatch(b, name, a).map_err(|e| classify(b, name, a, &e))?;
            save_check(b, &mut v, a);
            Ok(v)
        }
        _ => crate::tools::dispatch(b, name, a).map_err(|e| classify(b, name, a, &e)),
    }
}

/// WHIQ (owner, 2026-11-05 "Undo the call"): one call (or one operation of a `batch`) runs whole
/// or not at all: when it fails after some of its steps changed the workbook, the workbook goes
/// back to how it was before it and the error says so (`rolled_back`). A `batch` keeps its own
/// rule (undone as a whole unless keepGoing / transactional: false).
fn whole(b: &mut dyn Backend, name: &str, what: &str, f: impl FnOnce(&mut dyn Backend) -> Result<Value, ToolError>) -> Result<Value, ToolError> {
    if name == "batch" {
        return f(b);
    }
    b.begin_batch();
    let r = f(b);
    let undone = b.end_call(r.is_ok());
    r.map_err(|mut e| {
        if !undone {
            return e;
        }
        e.reason = format!("{} — nothing of this {what} was applied: the workbook is as it was before it", e.reason);
        e.next_step = format!("send the {what} again with that fixed: {}", e.next_step);
        e.with("rolled_back", json!(true))
    })
}

// ---------------------------------------------------------------- preview, Markdown, batch

/// Whether two paths name the same file (relative ones inside `root`).
fn same_file(a: &str, b: &str, root: Option<&Path>) -> bool {
    let abs = |p: &str| {
        let pb = PathBuf::from(p);
        let pb = match root {
            Some(r) if pb.is_relative() => r.join(&pb),
            _ => pb,
        };
        std::fs::canonicalize(&pb).unwrap_or(pb)
    };
    abs(a) == abs(b)
}

/// Runs `f` on the workbook a call names: the file `path` (the open workbook with that file, else
/// the file opened and kept open), else the `document` / active one. The active workbook is the
/// same after the call. Returns `f`'s answer and, for a `path`, `{document, opened, path}`.
fn on_file(
    b: &mut dyn Backend,
    st: &CallState,
    a: &Args,
    tool: &str,
    f: impl FnOnce(&mut dyn Backend) -> Result<Value, ToolError>,
) -> Result<(Value, Option<Value>), ToolError> {
    let Some(path) = a.get("path").and_then(Value::as_str).map(str::trim).filter(|p| !p.is_empty()).map(str::to_string) else {
        if let Some(ev) = &st.evicted {
            return Err(ev.error());
        }
        return f(b).map(|v| (v, None));
    };
    let before = b.active_document();
    let root = b.roots().0;
    let open: Vec<(String, Option<String>)> =
        b.snapshot().map(|s| s.open.iter().map(|o| (o.handle.clone(), o.path.clone())).collect()).unwrap_or_default();
    let found = open.iter().find(|(_, p)| p.as_deref().is_some_and(|p| same_file(p, &path, root.as_deref()))).map(|(h, _)| h.clone());
    let (handle, opened) = match found {
        Some(h) => {
            if b.select_document(&h).is_err() && b.has_handles() {
                return Err(ToolError::new("not_found", format!("{path} was open but could not be selected"), "call again"));
            }
            (h, false)
        }
        None => {
            exec(b, "file.open", json!({"path": path})).map_err(|e| classify(b, tool, a, &e))?;
            (b.active_document().unwrap_or_default(), true)
        }
    };
    let r = f(b);
    if let Some(prev) = before
        && prev != handle
    {
        let _ = b.select_document(&prev);
    }
    let v = r?;
    Ok((v, Some(json!({"document": handle, "opened": opened, "path": path}))))
}

/// render_preview: the engine's `file.previewHtml` on the workbook the call names.
fn render_preview(b: &mut dyn Backend, st: &CallState, a: &Args) -> Result<Value, ToolError> {
    let mut p = pick(a, &["sheet", "row_start", "row_count", "col_start", "col_count", "format", "headings", "other_sheets", "max_cells", "title"]);
    if let Some(h) = a.get("html_path") {
        p["path"] = h.clone();
    }
    let (mut v, file) = on_file(b, st, a, "render_preview", |b| exec(b, "file.previewHtml", p).map_err(|e| classify(b, "render_preview", a, &e)))?;
    if let Some(f) = file {
        v["document"] = f["document"].clone();
        v["opened"] = f["opened"].clone();
        v["source"] = f["path"].clone();
    }
    let w = &v["window"];
    v["next_step"] = json!(if w["more_rows"] == true {
        format!(
            "draw the next rows with render_preview {{sheet: {}, row_start: {}, row_count: {}}} (format \"rows\" appends to this table)",
            w["sheet"], w["next_rows"]["row_start"], w["row_count"]
        )
    } else {
        "the window holds the rest of the sheet; other sheets: pass `sheet`".to_string()
    });
    Ok(v)
}

/// export_markdown: the engine's `sheet.markdown`, paged by rows and bytes.
fn export_markdown(b: &mut dyn Backend, st: &CallState, a: &Args) -> Result<Value, ToolError> {
    let mut p = pick(a, &["sheet", "continue_sheets", "row_start", "row_count", "col_start", "col_count", "formulas", "keep_empty_rows"]);
    // a page size the answer-size rule can carry, refused otherwise (it was clamped silently): the rule less 16 KiB, the room the
    // answer's other fields and the escaping of the text take (item 26 blind review: a page of the rule's whole size was an answer
    // of 135,476 characters)
    // AGREED LIMIT (owner, 2026-11-28): 1,024 to 114,688 bytes of Markdown a page, 114,688 when not given — the answer-size rule (131,072) less 16 KiB — why: item 26 rule 2, "Answer Size - Agreed, unify it" — necessary because a page must fit the rule with the answer around it.
    let most = crate::answer_cap::MAX_ANSWER_CHARS as u64 - 16 * 1024;
    let max_bytes = match a.get("max_bytes").and_then(Value::as_u64) {
        None => most,
        Some(m) if (1024..=most).contains(&m) => m,
        Some(m) => {
            return Err(ToolError::new(
                "invalid_argument",
                format!("max_bytes {m} is outside 1024..{most}"),
                format!("give max_bytes from 1024 to {most} (the answer-size rule, with room for the rest of the answer), or leave it out"),
            ));
        }
    };
    p["max_bytes"] = json!(max_bytes);
    let (mut v, file) = on_file(b, st, a, "export_markdown", |b| exec(b, "sheet.markdown", p).map_err(|e| classify(b, "export_markdown", a, &e)))?;
    if let Some(f) = file {
        v["document"] = f["document"].clone();
        v["opened"] = f["opened"].clone();
        v["source"] = f["path"].clone();
    }
    v["next_step"] = json!(match v.get("next") {
        Some(n) => format!(
            "call export_markdown again with sheet: {}, row_start: {}{} for the next page",
            n["sheet"],
            n["row_start"],
            if n["continue_sheets"] == true { ", continue_sheets: true" } else { "" }
        ),
        None => "that is everything asked for".to_string(),
    });
    Ok(v)
}

/// delete_table / the command table.convertToRange: the table by its name in any case (Excel's Convert to Range); `clear: true` also
/// clears its cells.
pub(crate) fn delete_table(b: &mut dyn Backend, a: &Args) -> Result<Value, ToolError> {
    let name = "execute";
    let table = a.get("table").and_then(Value::as_str).unwrap_or("").to_string();
    let info = b.call("document.inspect", json!({})).map_err(|e| classify(b, name, a, &e))?;
    let found = info["sheets"].as_array().into_iter().flatten().find_map(|sh| {
        sh["tables"].as_array().into_iter().flatten().find(|t| t["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&table))).map(|t| {
            (
                sh["name"].as_str().unwrap_or("").to_string(),
                t["name"].as_str().unwrap_or("").to_string(),
                t["range"].as_str().unwrap_or("").to_string(),
            )
        })
    });
    let Some((sheet, tname, range)) = found else {
        return Err(ToolError::new("not_found", format!("there is no table `{table}`"), "inspect lists each sheet's tables"));
    };
    let mut v = exec(b, "table.convertToRange", json!({"table": tname})).map_err(|e| classify(b, name, a, &e))?;
    if a.get("clear").and_then(Value::as_bool) == Some(true) && !range.is_empty() {
        exec(b, "edit.clearAll", json!({"range": format!("{}!{range}", quote_sheet(&sheet))})).map_err(|e| classify(b, name, a, &e))?;
    }
    if !v.is_object() {
        v = json!({});
    }
    v["deleted"] = json!(tname);
    v["range"] = json!(format!("{}!{range}", quote_sheet(&sheet)));
    Ok(v)
}

/// The parameters of edit.find and edit.replace as the tools `find` and `find_replace` took them (item 29.8): every match unless
/// `all: false`; the whole workbook unless `sheet` names one sheet (or `within` says) — Excel's dialog starts on the sheet, the tools
/// searched the workbook, and the agents' skills rely on that. `sheet` itself is not the engine's (the sheet is made active). (A find
/// also looks at the values as shown unless `lookIn` says.)
fn search_scope(a: &Args) -> Value {
    let mut p = a.clone();
    p.remove("sheet");
    // a number or true / false to find (or to put in) is its text, as the tools took it ("42")
    for k in ["what", "with"] {
        if let Some(v) = p.get_mut(k).filter(|v| v.is_number() || v.is_boolean()) {
            *v = json!(v.to_string());
        }
    }
    p.entry("all").or_insert(json!(true));
    if !p.contains_key("within") {
        p.insert("within".into(), json!(if a.get("sheet").is_some_and(|s| !s.is_null()) { "sheet" } else { "workbook" }));
    }
    Value::Object(p)
}

/// The command edit.find (item 29.8, was the tool `find`): every match at once ({sheet, cell, value}) unless `all: false`; no match is
/// an empty list, not an error.
pub(crate) fn find_command(
    b: &mut dyn Backend,
    a: &Args,
    run: &dyn Fn(&mut dyn Backend, &str, Value) -> Result<Value, String>,
) -> Result<Value, ToolError> {
    let mut p = search_scope(a);
    // the values as shown ("80.00"), as the tool searched (Excel's dialog starts on formulas: `lookIn: "formulas"` asks for that)
    if p.get("lookIn").is_none() {
        p["lookIn"] = json!("values");
    }
    match with_sheet(b, a, |b| run(b, "edit.find", p.clone())) {
        Ok(v) => Ok(v),
        Err(e) if e.contains("couldn't find") => Ok(json!({"count": 0, "results": [], "note": "no cell matches"})),
        Err(e) => Err(classify(b, "execute", a, &e)),
    }
}

/// The command edit.replace (item 29.8, was the tool `find_replace`): Replace All by default, naming the cells it changed (found
/// first); no match replaces nothing, not an error.
pub(crate) fn replace_command(
    b: &mut dyn Backend,
    a: &Args,
    run: &dyn Fn(&mut dyn Backend, &str, Value) -> Result<Value, String>,
) -> Result<Value, ToolError> {
    let p = search_scope(a);
    let mut probe = json!({"what": p["what"], "all": true, "lookIn": "formulas"});
    for k in ["matchCase", "wholeCell", "within"] {
        if let Some(v) = p.get(k) {
            probe[k] = v.clone();
        }
    }
    let cells: Vec<Value> = match with_sheet(b, a, |b| exec(b, "edit.find", probe.clone())) {
        Ok(v) => v["results"].as_array().cloned().unwrap_or_default().into_iter().map(|r| json!({"sheet": r["sheet"], "cell": r["cell"]})).collect(),
        Err(e) if e.contains("couldn't find") => vec![],
        Err(e) => return Err(classify(b, "execute", a, &e)),
    };
    if cells.is_empty() {
        return Ok(json!({"replaced": 0, "cells": [], "note": "no cell contains it"}));
    }
    let mut v = with_sheet(b, a, |b| run(b, "edit.replace", p.clone())).map_err(|e| classify(b, "execute", a, &e))?;
    if !v.is_object() {
        v = json!({"result": v});
    }
    v["cells"] = json!(cells);
    Ok(v)
}

/// One operation of a batch: its label and its answer. (Item 29.8: an operation is a command, `{command, params}`, run as `execute`
/// runs it — the commands a removed tool was carry that tool's rule; the short ops and tool calls a batch also took named the same
/// actions a second and third time.)
fn batch_op(b: &mut dyn Backend, op: &Value, warnings: &mut Vec<String>) -> Result<(String, Value), (String, ToolError)> {
    let shape = || {
        ToolError::new(
            "invalid_argument",
            "each operation is a command: {\"command\": id, \"params\": {…}}",
            "e.g. {\"command\": \"range.setValues\", \"params\": {\"range\": \"A1\", \"values\": [[1, 2]]}}; list_commands finds the ids",
        )
    };
    let Some(o) = op.as_object() else { return Err(("?".into(), shape())) };
    let Some(cmd) = o.get("command").and_then(Value::as_str) else { return Err(("?".into(), shape())) };
    // the contract tests' panic inside a batch (test hooks only)
    if cmd == "debug.panic" && test_hooks_from_env() {
        return provoked_panic().map(|v| (cmd.to_string(), v)).map_err(|e| (cmd.to_string(), e));
    }
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "command" | "params")) {
        return Err((
            cmd.to_string(),
            ToolError::new(
                "invalid_argument",
                format!("`{k}` is not part of an operation (only command and params)"),
                "put the command's arguments in `params`",
            ),
        ));
    }
    let mut a = Map::new();
    a.insert("command".into(), json!(cmd));
    a.insert("params".into(), o.get("params").cloned().filter(|p| !p.is_null()).unwrap_or(json!({})));
    // an operation that fails half way leaves nothing of itself (a format.range whose colour fails after its bold), as a call does
    whole(b, "execute", "operation", |b| execute_command(b, &a, warnings)).map(|v| (cmd.to_string(), v)).map_err(|e| (cmd.to_string(), e))
}

/// batch: a list of operations in one call, one undo step, undone as a whole on a failure
/// (unless keepGoing / transactional: false).
fn batch(b: &mut dyn Backend, a: &Args, warnings: &mut Vec<String>) -> Result<Value, ToolError> {
    let ops = a.get("commands").and_then(Value::as_array).cloned().unwrap_or_default();
    if ops.is_empty() {
        return Err(ToolError::new(
            "invalid_argument",
            "batch needs `commands`: a list of operations",
            "pass {\"commands\": [{\"command\": \"range.setValues\", \"params\": {\"range\": \"A1\", \"values\": [[1, 2]]}}, {\"command\": \"format.range\", \"params\": {\"range\": \"A1:B1\", \"bold\": true}}]}",
        ));
    }
    let keep_going = a.get("keepGoing").or_else(|| a.get("keep_going")).and_then(Value::as_bool).unwrap_or(false);
    let transactional = a.get("transactional").and_then(Value::as_bool).unwrap_or(!keep_going);
    let total = ops.len();
    let label = format!("Batch ({total} operations)");
    b.begin_batch();
    let mut results = Vec::with_capacity(total);
    let mut failed = 0usize;
    for (i, op) in ops.iter().enumerate() {
        gridcraft_engine::core::progress::step_in("batch operations", i as u64, total as u64);
        // A safe point between operations: the whole batch is undone.
        if gridcraft_engine::core::cancel::requested() {
            let rolled = b.end_batch(false, &label);
            return Err(ToolError::new(
                "cancelled",
                format!("cancelled before operation {} of {total}", i + 1),
                if rolled {
                    "the workbook is as it was before the batch: send it again to do it"
                } else {
                    "the operations before it ran (see results)"
                },
            )
            .with("results", json!(results))
            .with("stopped_at", json!(i))
            .with("rolled_back", json!(rolled)));
        }
        // WHIQ (2026-11-01): an operation that names no sheet acts on the ACTIVE one — the result says which, and a
        // workbook of several sheets gets a warning (a hosted run overwrote another sheet's formula this way, silently).
        // (item 29.8) only an operation that gives a cell, range, row or column reference: a workbook-wide one (edit.replace, a
        // defined name whose refersTo names its sheet, recalculate) acts on no sheet, and warned wrongly
        let implicit = if names_cells(op) && named_sheet(op).is_none() { active_sheet_name(b) } else { None };
        match batch_op(b, op, warnings) {
            Ok((name, v)) => {
                let mut r = json!({"index": i, "op": name, "ok": true, "result": v});
                if let Some(sh) = implicit {
                    let several = b.call("document.inspect", json!({})).ok().and_then(|x| x["sheets"].as_array().map(Vec::len)).unwrap_or(1) > 1;
                    if several {
                        warnings.push(format!("operation {} (`{name}`) named no sheet: it acted on the active sheet \"{sh}\" — name the sheet (Sheet!A1) when the workbook has several", i + 1));
                    }
                    r["sheet"] = json!(sh);
                }
                results.push(r)
            }
            Err((name, e)) => {
                failed += 1;
                results.push(json!({"index": i, "op": name, "ok": false, "error": e.to_value()}));
                if e.code == "cancelled" || !keep_going {
                    let rolled = if transactional {
                        b.end_batch(false, &label)
                    } else {
                        b.end_batch(true, &label);
                        false
                    };
                    let next = if rolled {
                        "nothing of the batch was kept (the workbook is as it was before it): fix that operation and send the batch again".to_string()
                    } else {
                        format!("{}; the operations before it ran (see results); send the rest as a new batch", e.next_step)
                    };
                    return Err(ToolError::new(&e.code, format!("operation {} of {total} (`{name}`) failed: {}", i + 1, e.reason), next)
                        .with("results", json!(results))
                        .with("failed_at", json!(i))
                        .with("rolled_back", json!(rolled)));
                }
            }
        }
    }
    b.end_batch(true, &label);
    Ok(json!({"results": results, "ran": total, "ok": total - failed, "failed": failed, "transactional": transactional, "undo_steps": 1}))
}

/// The contract tests' way to prove a panic inside a call loses no work (test hooks only).
#[allow(clippy::panic)]
fn provoked_panic() -> Result<Value, ToolError> {
    panic!("debug_panic: provoked by the contract tests")
}

pub(crate) fn paged(v: Value, a: &Args) -> Value {
    let offset = a.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = a.get("limit").and_then(Value::as_u64).map(|l| l as usize);
    contract::page(v, offset, limit)
}

/// execute_command with the command id matched in any spelling.
fn execute_command(b: &mut dyn Backend, a: &Args, warnings: &mut Vec<String>) -> Result<Value, ToolError> {
    let cmd = a.get("command").and_then(Value::as_str).unwrap_or("").to_string();
    let p = match a.get("params") {
        None | Some(Value::Null) => json!({}),
        Some(v @ Value::Object(_)) => v.clone(),
        Some(_) => return Err(ToolError::new("invalid_argument", "`params` must be an object", "pass params as {\"key\": value}")),
    };
    // (item 26, B54: a parameter of the wrong type, or one the command never reads, is refused and nothing is changed)
    let run = |b: &mut dyn Backend, id: &str, p: Value| b.call("engine.execute", json!({"command": id, "params": p, "unread_refused": true}));
    // (item 29.8) opening, making, saving and closing are tools; a command a removed tool was runs that tool's rule
    if let Some(e) = crate::agent::lifecycle_refusal(&cmd) {
        return Err(e);
    }
    if let Some(r) = crate::agent::route(b, &cmd, &p, &run) {
        return r;
    }
    match run(b, &cmd, p.clone()) {
        Ok(v) => Ok(v),
        Err(e) if e.contains("unknown command") => {
            let ids = command_ids(b);
            let sq = contract::squash(&cmd);
            if let Some(id) = ids.iter().find(|i| contract::squash(i) == sq) {
                warnings.push(format!("command `{cmd}` was read as `{id}`"));
                let id = id.clone();
                return run(b, &id, p).map_err(|e| classify(b, "execute_command", a, &e));
            }
            Err(classify(b, "execute_command", a, &e))
        }
        Err(e) => Err(classify(b, "execute_command", a, &e)),
    }
}

fn command_ids(b: &mut dyn Backend) -> Vec<String> {
    b.call("engine.commands", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|c| c["id"].as_str().map(str::to_string))
        .collect()
}

pub(crate) fn sheet_names(b: &mut dyn Backend) -> Vec<String> {
    b.call("document.inspect", json!({}))
        .ok()
        .and_then(|v| v["sheets"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| s["name"].as_str().map(str::to_string))
        .collect()
}

/// `Sheet2!A1:B3` → (`Some("Sheet2")`, `"A1:B3"`); quotes are removed from the sheet name.
pub(crate) fn split_sheet(r: &str) -> (Option<String>, &str) {
    match r.rsplit_once('!') {
        Some((s, rest)) => {
            let s = s.trim();
            let s = s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')).map(|x| x.replace("''", "'")).unwrap_or_else(|| s.to_string());
            (Some(s), rest)
        }
        None => (None, r),
    }
}

/// `Sheet 2` → `'Sheet 2'`; plain names as they are.
pub(crate) fn quote_sheet(s: &str) -> String {
    if s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') && !s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "''"))
    }
}

/// WHIQ: a range written as CSV (the bulk read): streamed by the engine, any size.
fn export_range(b: &mut dyn Backend, a: &Args) -> Result<Value, ToolError> {
    let path = a.get("path").and_then(Value::as_str).unwrap_or("").to_string();
    let given = a.get("range").and_then(Value::as_str).map(str::to_string);
    let (prefix, rest) = match &given {
        Some(g) => {
            let (s, r) = split_sheet(g);
            (s, Some(r.to_string()))
        }
        None => (None, None),
    };
    let sheet = prefix.or_else(|| a.get("sheet").and_then(Value::as_str).map(str::to_string));
    let info = b.call("document.inspect", json!({})).map_err(|e| classify(b, "export_range", a, &e))?;
    let sheets = info["sheets"].as_array().cloned().unwrap_or_default();
    let found = match &sheet {
        Some(w) => sheets.iter().find(|s| s["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(w))),
        None => info["activeSheet"].as_u64().and_then(|i| sheets.get(i as usize)),
    };
    let Some(found) = found else {
        let names: Vec<&str> = sheets.iter().filter_map(|s| s["name"].as_str()).collect();
        return Err(ToolError::new("not_found", format!("there is no sheet `{}`", sheet.unwrap_or_default()), "inspect lists the sheets")
            .with("sheets", json!(names)));
    };
    let used = found["usedRange"].as_str().map(str::to_string);
    let range = match rest.or(used) {
        Some(r) => r,
        // (item 26, B37: nothing is written, so the answer names no file)
        None => return Ok(json!({"written": false, "rows": 0, "note": format!("the sheet holds no data: nothing was written to {path}")})),
    };
    let mut p = json!({"path": path, "range": range});
    if let Some(n) = found["name"].as_str() {
        p["sheet"] = json!(n);
    }
    let mut v = exec(b, "file.exportCsv", p).map_err(|e| classify(b, "export_range", a, &e))?;
    v["next_step"] = json!("read the CSV file (it holds the whole range)");
    Ok(v)
}

/// read_range that never floods the caller: at most `max_cells` cells per call, and no answer over the answer-size rule; a cut
/// answer says `truncated`, the part it holds (`range`), `next_range` to ask for next and, after a row cut, `then_range`.
fn read_range(b: &mut dyn Backend, st: &CallState, a: &Args) -> Result<Value, ToolError> {
    let cap = a.get("max_cells").and_then(Value::as_u64).unwrap_or(st.settings.max_read_cells).max(1);
    let mut p = pick(a, &["range", "sheet", "formulas", "formatted"]);
    let given = a.get("range").and_then(Value::as_str).map(str::to_string);
    let (prefix, rest) = match &given {
        Some(g) => {
            let (s, r) = split_sheet(g);
            (s, r.to_string())
        }
        None => (None, String::new()),
    };
    let info = b.call("document.inspect", json!({})).map_err(|e| classify(b, "read_range", a, &e))?;
    let sheets = info["sheets"].as_array().cloned().unwrap_or_default();
    let wanted = prefix.clone().or_else(|| a.get("sheet").and_then(Value::as_str).map(str::to_string));
    let sheet = match &wanted {
        Some(w) => sheets.iter().find(|s| s["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(w))),
        None => info["activeSheet"].as_u64().and_then(|i| sheets.get(i as usize)),
    };
    let Some(sheet) = sheet else {
        let names: Vec<&str> = sheets.iter().filter_map(|s| s["name"].as_str()).collect();
        return Err(ToolError::new(
            "not_found",
            format!("there is no sheet `{}`", wanted.unwrap_or_default()),
            "use one of the sheets in `closest` (inspect lists them all)",
        )
        .with("closest", json!(contract::closest(&prefix.unwrap_or_default(), names.iter().copied(), 5)))
        .with("sheets", json!(names)));
    };
    let sheet_name = sheet["name"].as_str().unwrap_or("").to_string();
    let used = sheet["usedRange"].as_str().and_then(RangeRef::parse);
    let requested = if given.is_some() { RangeRef::parse(&rest) } else { used };
    // (whole rows or columns are read within the used range, as sheet.read reads them: the part is labelled by what is read —
    // item 26 blind review: "5:7" was answered as A5:B5 for the cells C6:D6)
    let requested = requested.map(|r| match used {
        Some(u) if r.is_full_cols() || r.is_full_rows() => r.intersection(&u).unwrap_or(RangeRef::cell(r.start)),
        None if r.is_full_cols() || r.is_full_rows() => RangeRef::cell(r.start),
        _ => r,
    });
    let Some(mut r) = requested else {
        // Unparseable (the engine words the error) or an empty sheet.
        return b.call("sheet.read", p).map_err(|e| classify(b, "read_range", a, &e));
    };
    // (item 26, A7: a range larger than one read is read within the sheet's used range, and the answer says so)
    let mut narrowed = None;
    if r.count() > cap
        && let Some(u) = used
    {
        let asked = r;
        r = match r.intersection(&u) {
            Some(x) => x,
            None => {
                return Ok(
                    json!({"range": r.a1(), "sheet": sheet_name, "values": [], "note": format!("the range holds no data: the sheet's data is in {}", u.a1())}),
                );
            }
        };
        if r != asked {
            narrowed = Some(format!("{} is larger than one read: it was read within the sheet's used range, {}", asked.a1(), r.a1()));
        }
    }
    let q = quote_sheet(&sheet_name);
    // the part this call reads: the whole range when it is no larger than one read; else its first rows, or, for a row wider than
    // one read, the first cells of that row
    let width = u64::from(r.width());
    let part = if r.count() <= cap {
        r
    } else if width > cap {
        RangeRef::new(r.start, CellRef::new(r.start.row, r.start.col.saturating_add(cap as u32 - 1)))
    } else {
        let rows = (cap / width).max(1) as u32;
        RangeRef::new(r.start, CellRef::new(r.start.row.saturating_add(rows - 1).min(r.end.row), r.end.col))
    };
    p["range"] = json!(format!("{q}!{}", part.a1()));
    if let Some(o) = p.as_object_mut() {
        o.remove("sheet");
    }
    let mut v = b.call("sheet.read", p).map_err(|e| classify(b, "read_range", a, &e))?;
    let kept = fit_read(&mut v, part, &q);
    if kept != r {
        said_part(&mut v, &q, r, kept);
    }
    if let Some(n) = narrowed {
        v["note"] = json!(n);
    }
    Ok(v)
}

/// WHIQ (item 26, fault A8): the answer says the part of `whole` it holds and what to read next — the rows after it, or, when it
/// holds the first cells of a row, the rest of that row (`next_range`) and then the rows after it (`then_range`). (A row cut in a
/// range of several rows named only the rest of that row: an agent that followed it never read the rows below.)
fn said_part(v: &mut Value, q: &str, whole: RangeRef, part: RangeRef) {
    let rest_of_row = (part.end.col < whole.end.col)
        .then(|| RangeRef::new(CellRef::new(part.end.row, part.end.col + 1), CellRef::new(part.end.row, whole.end.col)));
    let rows_after = (part.end.row < whole.end.row).then(|| RangeRef::new(CellRef::new(part.end.row + 1, whole.start.col), whole.end));
    let (next, then) = match rest_of_row {
        Some(n) => (Some(n), rows_after),
        None => (rows_after, None),
    };
    let name = |x: RangeRef| format!("{q}!{}", x.a1());
    v["range"] = json!(part.a1());
    v["total_cells"] = json!(whole.count());
    v["returned_cells"] = json!(part.count());
    let Some(next) = next else { return };
    v["truncated"] = json!(true);
    v["next_range"] = json!(name(next));
    v["next_step"] = json!(match then {
        Some(t) => {
            v["then_range"] = json!(name(t));
            format!("call read_range with range \"{}\" for the rest of this row, then \"{}\" for the rows after it", name(next), name(t))
        }
        None => format!("call read_range with range \"{}\" for the next part", name(next)),
    });
}

/// WHIQ (item 26, fault A8): an answer of read_range larger than the answer-size rule is cut HERE to the whole rows that fit (one
/// row too large: the cells of it that fit; one cell too large: the start of its text, said in `cell_cut`), so that the answer
/// names exactly the part it holds and the next range starts right after it. (The size trim after it cut the rows and kept the
/// next range of the whole part: an agent that followed it skipped rows; a cell larger than the answer came back as no rows, and
/// the next range skipped it.) Answers the part the answer holds: `part` when it fits.
fn fit_read(v: &mut Value, part: RangeRef, q: &str) -> RangeRef {
    let budget = crate::answer_cap::MAX_ANSWER_CHARS - 4096;
    let size = |x: &Value| serde_json::to_string(x).map_or(0, |t| t.len());
    if size(v) <= budget {
        return part;
    }
    let Some(rows) = v["values"].as_array().cloned() else { return part };
    let mut room = budget.saturating_sub(
        size(&{
            let mut o = v.clone();
            o["values"] = json!([]);
            o
        }) + 1024,
    );
    let mut k = 0;
    for row in &rows {
        let n = size(row) + 1;
        if n > room {
            break;
        }
        room -= n;
        k += 1;
    }
    if k > 0 {
        v["values"] = Value::Array(rows[..k].to_vec());
        return RangeRef::new(part.start, CellRef::new(part.start.row + k as u32 - 1, part.end.col));
    }
    // one row larger than the answer can hold: the cells of it that fit
    let Some(mut cells) = rows.first().and_then(Value::as_array).cloned() else { return part };
    let mut m = 0;
    for c in &cells {
        let n = size(c) + 1;
        if n > room {
            break;
        }
        room -= n;
        m += 1;
    }
    if m == 0 {
        // one cell larger than the answer can hold: the start of its text, and the cell said (no other read holds more of it;
        // export_range writes the whole cell to a file)
        let at = format!("{q}!{}", part.start.a1());
        if let Some(t) = cells.first().and_then(Value::as_str).map(str::to_string) {
            let (mut used, mut shown) = (2usize, 0usize);
            for ch in t.chars() {
                let w = match ch {
                    '"' | '\\' | '\n' | '\r' | '\t' | '\u{08}' | '\u{0c}' => 2,
                    c if (c as u32) < 0x20 => 6,
                    c => c.len_utf8(),
                };
                if used + w > room {
                    break;
                }
                used += w;
                shown += 1;
            }
            let total = t.chars().count();
            cells[0] = json!(t.chars().take(shown).collect::<String>());
            v["cell_cut"] = json!({
                "cell": at,
                "characters": total,
                "shown": shown,
                "note": format!("{at} holds {total} characters, more than one answer holds: the first {shown} are here; save with a .csv path and `range` writes the whole cell to a CSV file"),
            });
        }
        m = 1;
    }
    v["values"] = json!([cells[..m].to_vec()]);
    RangeRef::new(part.start, CellRef::new(part.start.row, part.start.col + m as u32 - 1))
}

// ---------------------------------------------------------------- errors

/// Turns an engine or backend message into an error the agent can act on.
pub fn classify(b: &mut dyn Backend, tool: &str, a: &Args, msg: &str) -> ToolError {
    let m = msg.to_ascii_lowercase();
    let msg = format!("{}: {msg}", crate::agent::public_name(tool));
    let path = a.get("path").and_then(Value::as_str).unwrap_or("");
    let (read_root, write_root) = b.roots();
    if m.contains("automation path rejected") || m.contains("automation filesystem access is not granted") {
        let root = if m.contains("read") { read_root.clone().or(write_root.clone()) } else { write_root.clone().or(read_root.clone()) };
        let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "book.xlsx".into());
        let next = match &root {
            Some(r) => format!("use a path inside {}: e.g. the relative name \"{name}\" resolves to {}", r.display(), r.join(&name).display()),
            None => "this server has no root for that kind of access; ask the operator".to_string(),
        };
        let mut e = ToolError::new("outside_root", msg, next);
        if let Some(r) = read_root {
            e = e.with("read_root", json!(r.display().to_string()));
        }
        if let Some(w) = write_root {
            e = e.with("write_root", json!(w.display().to_string()));
        }
        return e;
    }
    // WHIQ: protection refusals say what is protected and what can still be edited.
    if m.contains("on a protected sheet")
        || m.contains("is on a protected sheet")
        || m.contains("needs its password before it can be changed")
        || m.contains("workbook is protected")
        || m.contains("sheet is protected with a password")
    {
        return protected_error(b, a, msg, &m);
    }
    // WHIQ: every formula the engine refuses to store is an argument to fix.
    if m.contains("problem with this formula") || m.contains("has too few arguments") || m.contains("has too many arguments") {
        return ToolError::new(
            "invalid_argument",
            msg,
            "fix the formula where the reason says (characters count from the `=`) and send it again; the command formulas.evaluate checks a formula without writing it, formulas.functions finds a function's name",
        );
    }
    // (item 26, 26.3.1) Excel's 32,767 characters in a cell
    if m.contains("an excel cell holds at most 32,767") {
        // (a Replace that makes a cell too long is answered as itself: "in parts" does not fit it — blind review)
        let next = if m.contains("replacing in") {
            "replace with shorter text, or only on one `sheet` or with `whole_cell` — nothing was replaced"
        } else if m.contains("header of column") {
            "shorten the header, then create the table again"
        } else {
            "send the text again in parts, one cell each (write_range takes a row of them)"
        };
        return ToolError::new("invalid_argument", msg, next);
    }
    if m.starts_with("cancelled:") || m.contains(": cancelled:") {
        return ToolError::new("cancelled", msg, "the call was stopped as asked and changed nothing; run it again when you need it");
    }
    if m.contains("no ui in headless mode") {
        return ToolError::new(contract::code::UNSUPPORTED, msg, "use render for a picture of the cells, or connect to the desktop app");
    }
    if m.contains(&gridcraft_engine::io::WRONG_PASSWORD.to_ascii_lowercase()) {
        return ToolError::new("wrong_password", msg, "call open again with the right `password`");
    }
    if m.contains("password-protected") {
        return ToolError::new("password_required", msg, "call open again with `password`");
    }
    if m.contains("unknown command") {
        let wanted = a.get("command").and_then(Value::as_str).unwrap_or("");
        let ids = command_ids(b);
        let near = contract::closest(wanted, ids.iter().map(String::as_str), 5);
        return ToolError::new("not_found", msg, "use one of the command ids in `closest`, or list_commands with a search word")
            .with("closest", json!(near));
    }
    if m.contains("unknown sheet") || m.contains("no sheet") || (m.contains("sheet") && m.contains("not found")) {
        let names = sheet_names(b);
        let wanted = a
            .get("sheet")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| a.get("range").or(a.get("cell")).and_then(Value::as_str).and_then(|r| split_sheet(r).0))
            .unwrap_or_default();
        let near = contract::closest(&wanted, names.iter().map(String::as_str), 5);
        return ToolError::new("not_found", msg, "use one of the sheet names in `sheets`").with("closest", json!(near)).with("sheets", json!(names));
    }
    if m.contains("no such file") || m.contains("os error 2") || m.contains("cannot find the file") || m.contains("cannot find the path") {
        let near = nearby_files(path);
        return ToolError::new(
            "not_found",
            msg,
            if near.is_empty() {
                "check the path; relative paths resolve inside the read root".to_string()
            } else {
                "did you mean one of the files in `closest`?".to_string()
            },
        )
        .with("closest", json!(near));
    }
    // (item 26, A30: a file in use is retried; a permission refused is not, and says so)
    let name = || Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "the file".into());
    if m.contains("os error 32") || m.contains("os error 33") || m.contains("being used by another process") {
        // AGREED LIMIT (owner, 2026-11-28): 5 s — the wait an agent is told before retrying a file another program holds — why: item 26 rule 5, "Timers, memory, and safety - agreed" — arbitrary by agreement.
        return ToolError::new("locked", msg, format!("{} is open in another program: close it there and retry, or save under another name", name()))
            .with("retry_after_ms", json!(5000));
    }
    if m.contains("os error 5)") || m.contains("permission denied") || m.contains("access is denied") {
        return ToolError::new(
            "locked",
            msg,
            format!(
                "{} or its folder cannot be changed by this server (read-only, or no permission): save under another name or in another folder inside the write root",
                name()
            ),
        );
    }
    if m.contains("no space left") || m.contains("os error 28") || m.contains("os error 112") || m.contains("disk full") {
        return ToolError::new(
            "disk_full",
            msg,
            "free space on the disk (or save to another drive inside the write root) and save again; the workbook is still open",
        );
    }
    if m.contains("no workbook open") {
        return ToolError::new("no_document", msg, "call new, open or build_workbook first");
    }
    if m.contains("is not available right now") {
        return ToolError::new("not_available", msg, "inspect shows the current state (selection, sheets); change it and try again");
    }
    // WHIQ: a limit of this process's memory says how to get more memory, not to ask for less.
    if m.contains("--max-memory-mb") {
        return ToolError::new(
            "too_large",
            msg,
            "the workbook needs more memory than this engine process may use: ask the administrator to raise the engine memory limit (WHIQ_ENGINE_PROC_MB), or split the workbook",
        );
    }
    if m.contains("too large") || m.contains("too many") || m.contains("too tall") || m.contains("larger than") || m.contains("read it in parts") {
        // (item 26, A30: a file too large to open has no smaller part to ask for)
        if matches!(tool, "open_workbook" | "render_preview" | "export_markdown") && !path.is_empty() {
            return ToolError::new(
                "too_large",
                msg,
                "this file is too large for this engine process to open: save it as .xlsx if it is another kind (that one is read in parts), split it, or ask the administrator to raise the engine memory limit (WHIQ_ENGINE_PROC_MB)",
            );
        }
        return ToolError::new("too_large", msg, "ask for a smaller part: a range like A1:D500, fewer rows, or fewer pages");
    }
    if m.contains("out of range") || m.contains("beyond the last") || m.contains("no page ") {
        return ToolError::new(contract::code::OUT_OF_RANGE, msg, "ask for rows, columns or pages that exist (inspect shows the used range)");
    }
    if m.contains("internal error") {
        return ToolError::new(
            contract::code::INTERNAL,
            msg,
            "the workbook was kept as it was before this call; try again with simpler input or another way",
        );
    }
    if m.contains("not reachable") || m.contains("control channel closed") {
        return ToolError::new(contract::code::NOT_AVAILABLE, msg, "start the app with `gridcraft --control PORT`, or use the headless server");
    }
    if m.contains("invalid parameters")
        || m.contains("missing")
        || m.contains("must be")
        || m.contains("invalid")
        || m.contains("expected")
        || m.contains("not a valid")
        || m.contains("unknown")
        || m.contains("bad ")
    {
        let next = if tool == "execute_command" {
            let cmd = a.get("command").and_then(Value::as_str).unwrap_or("");
            format!("list_commands with search \"{cmd}\" shows the command's parameters; fix them and call again")
        } else {
            "fix the arguments named in the reason and call again (tools/list has each tool's schema)".to_string()
        };
        return ToolError::new("invalid_argument", msg, next);
    }
    ToolError::new("failed", msg, "check the arguments against the tool's schema; inspect shows the current state")
}

/// WHIQ: a refusal by sheet or workbook protection: code `protected`, and a next step naming the
/// sheet, the cells and Allow Edit Ranges that can still be edited, and who can unprotect it.
fn protected_error(b: &mut dyn Backend, a: &Args, msg: String, lower: &str) -> ToolError {
    if lower.contains("workbook is protected") {
        return ToolError::new(
            "protected",
            msg,
            "the workbook's structure is protected: no sheet can be inserted, deleted, renamed, moved, copied, hidden, unhidden or given a tab colour. \
             Work in the sheets that exist (their cells can still be edited unless the sheet itself is protected), or ask the owner to unprotect the workbook (Review › Protect Workbook)",
        )
        .with("protected", json!("workbook"));
    }
    let info = b.call("document.inspect", json!({})).unwrap_or(Value::Null);
    let sheets = info["sheets"].as_array().cloned().unwrap_or_default();
    // The sheet the engine named (`sheet "Data"`), else the one the call names, else the active one.
    let named = msg.rfind("sheet \"").and_then(|i| {
        let rest = msg.get(i + 7..)?;
        rest.get(..rest.rfind("\")")?).map(str::to_string)
    });
    let wanted = named
        .or_else(|| a.get("sheet").and_then(Value::as_str).map(str::to_string))
        .or_else(|| a.get("range").or(a.get("cell")).and_then(Value::as_str).and_then(|r| split_sheet(r).0))
        .or_else(|| info["activeSheet"].as_u64().and_then(|i| sheets.get(i as usize)).and_then(|s| s["name"].as_str()).map(str::to_string))
        .unwrap_or_default();
    let sh = sheets.iter().find(|s| s["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&wanted))).cloned().unwrap_or(Value::Null);
    let name = sh["name"].as_str().unwrap_or(&wanted).to_string();
    let pr = &sh["protection"];
    let cells: Vec<String> = pr["unlockedCells"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let more = pr["unlockedMore"].as_u64().unwrap_or(0);
    let ranges: Vec<String> = pr["editRanges"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let refs: Vec<&str> = r["ranges"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            format!(
                "\"{}\" ({}{})",
                r["title"].as_str().unwrap_or(""),
                refs.join(","),
                if r["password"] == true { ", unlocked with its password" } else { "" }
            )
        })
        .collect();
    let mut can = vec![];
    if !cells.is_empty() {
        can.push(format!("its unlocked cells {}{}", cells.join(", "), if more > 0 { format!(" (and {more} more)") } else { String::new() }));
    }
    if !ranges.is_empty() {
        can.push(format!("its Allow Edit Ranges {}", ranges.join(", ")));
    }
    let next = if can.is_empty() {
        format!(
            "sheet \"{name}\" is protected and has no unlocked cells or Allow Edit Ranges: ask the owner to unprotect it (Review › Unprotect Sheet)"
        )
    } else {
        format!(
            "sheet \"{name}\" is protected: you can still write {}. For anything else ask the owner to unprotect the sheet (Review › Unprotect Sheet)",
            can.join(" and ")
        )
    };
    ToolError::new("protected", msg, next)
        .with("protected", json!("sheet"))
        .with("sheet", json!(name))
        .with("unlocked_cells", json!(cells))
        .with("edit_ranges", pr["editRanges"].clone())
}

/// Files next to `path` whose names are close to its name (only inside the read root, if any).
fn nearby_files(path: &str) -> Vec<String> {
    if path.is_empty() {
        return vec![];
    }
    let p = Path::new(path);
    let dir = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => match gridcraft_engine::file_access::current().and_then(|r| r.read_root().map(Path::to_path_buf)) {
            Some(r) => r,
            None => PathBuf::from("."),
        },
    };
    let dir_text = dir.to_string_lossy().into_owned();
    if gridcraft_engine::file_access::check_read(&dir_text).is_err() {
        return vec![];
    }
    let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { return vec![] };
    let names: Vec<String> = std::fs::read_dir(&dir)
        .map(|it| it.filter_map(|e| e.ok()).take(5000).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    contract::closest(&name, names.iter().map(String::as_str), 5).into_iter().map(|n| dir.join(n).display().to_string()).collect()
}

// ---------------------------------------------------------------- status

/// Resident memory of this process in bytes (Linux), else `None`.
pub fn rss_bytes() -> Option<u64> {
    // Resident set size on Linux, working set on Windows, resident size on macOS.
    if let Some(m) = memory_stats::memory_stats() {
        return Some(m.physical_mem as u64);
    }
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages.saturating_mul(4096))
}

/// The fonts exports embed (craft-fonts), in the shape every craft app reports: how many faces,
/// the families, the default Latin family and the Arabic fallback.
fn fonts_value() -> Value {
    let faces = gridcraft_engine::text::faces();
    let mut families: Vec<&str> = Vec::new();
    for f in faces {
        if !families.contains(&f.family) {
            families.push(f.family);
        }
    }
    let arabic = families.iter().find(|f| f.to_ascii_lowercase().contains("arabic")).copied();
    json!({"source": "craft-fonts", "faces": faces.len(), "families": families, "default": gridcraft_engine::text::resolve_family("Calibri"), "arabic": arabic})
}

/// The committed (virtual) size of this process as the operating system counts it.
fn committed_bytes() -> Option<u64> {
    memory_stats::memory_stats().map(|m| m.virtual_mem as u64).filter(|b| *b > 0)
}

/// Where the memory figures come from (the same words in every craft app).
fn memory_source() -> &'static str {
    if cfg!(target_os = "windows") {
        "GetProcessMemoryInfo: WorkingSetSize (rss), PagefileUsage (committed)"
    } else if cfg!(target_os = "macos") {
        "task_info(MACH_TASK_BASIC_INFO): resident_size (rss), virtual_size (committed)"
    } else if cfg!(target_os = "linux") {
        "/proc/self: resident set size (rss), virtual size (committed)"
    } else {
        "memory-stats"
    }
}

/// What server_status answers. `extra` adds the runtime's part (jobs, busy, limits).
pub fn status_value(snap: Option<&DocSnapshot>, roots: (Option<PathBuf>, Option<PathBuf>), settings: &Settings, extra: Value) -> Value {
    let stem = |t: &str| Path::new(t).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| t.to_string());
    let doc: Vec<Value> = match snap {
        None => vec![],
        Some(s) => {
            let active = json!({
                "document": s.handle,
                "name": stem(&s.title),
                "title": s.title,
                "path": s.path,
                "dirty": s.dirty,
                "active": true,
                "sheets": s.sheets,
                "cells": s.cells,
            });
            // WHIQ: every open workbook with its handle, the active one first.
            std::iter::once(active)
                .chain(s.open.iter().filter(|o| !o.active).map(
                    |o| json!({"document": o.handle, "name": stem(&o.title), "title": o.title, "path": o.path, "dirty": o.dirty, "active": false}),
                ))
                .collect()
        }
    };
    let (read, write) = roots;
    let rss = rss_bytes();
    let mut v = json!({
        "server": "gridcraft",
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": crate::server::PROTOCOL_VERSION,
        "pid": std::process::id(),
        "memory": {"rss_bytes": rss, "committed_bytes": committed_bytes(), "limit_bytes": Value::Null, "measured": rss.is_some(), "source": memory_source(), "budget_bytes": gridcraft_engine::core::memory::budget(), "budget_source": gridcraft_engine::core::memory::budget_source()},
        "fonts": fonts_value(),
        "documents": doc,
        "roots": {"read": read.map(|p| p.display().to_string()), "write": write.map(|p| p.display().to_string())},
        "author": settings.author,
        "current_call": Value::Null,
        "jobs": [],
        "recovered_files": [],
        "evicted": [],
        "limits": {"max_answer_chars": crate::answer_cap::MAX_ANSWER_CHARS, "max_read_cells": settings.max_read_cells, "old_copies": settings.old_copies},
    });
    if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
        for (k, x) in e {
            o.insert(k, x);
        }
    }
    v
}
