//! WHIQ item 29.8 (owner, 2026-11-30): the tools an agent is given, in the vocabulary GridCraft, WordCraft and DeckCraft share
//! (`new`, `open`, `save`, `close`, `inspect`, `render`, `execute`, with `list_commands`, `batch`, `export_markdown`,
//! `server_status`, `job_status`, `cancel`), plus the workbook's own reading basic (`read_range`; item 64: `write_range` was the
//! command range.setValues under a second name, and went).
//! Everything else is one of the engine's commands, run with `execute` or in a `batch`. A tool that was a command under a second
//! name is gone as a tool; where it did more than its command (a check, a default, an answer that says what was done), that rule
//! now runs when the command is called (`route`), so nothing it did is lost. The old tools stay inside as the implementations the
//! new ones and the rules call; a call by an old name from outside is an unknown tool (no old names, owner 2026-11-14).

use serde_json::{Map, Value, json};

use crate::backend::Backend;
use crate::contract::ToolError;
use crate::tools::{Args, exec};

/// The tools an agent is given, in this order.
pub const AGENT_TOOLS: &[&str] = &[
    "list_commands",
    "execute",
    "batch",
    "new",
    "open",
    "save",
    "close",
    "inspect",
    "read_range",
    "export_markdown",
    "render",
    "server_status",
    "job_status",
    "cancel",
];

/// The platform's own (its preview pane, its supervisor's memory release): listed with `_meta["whiq/audience"] = "platform"`,
/// which a supervisor reads to keep them off an agent's list; they answer any client that calls them.
pub const PLATFORM_TOOLS: &[&str] = &["render_preview", "evict"];

/// A public name and the internal tool it runs (the rest are the same name inside and out).
const RENAMED: &[(&str, &str)] = &[
    ("execute", "execute_command"),
    ("new", "new_workbook"),
    ("open", "open_workbook"),
    ("close", "close_workbook"),
    ("inspect", "inspect_workbook"),
];

/// The names a client may call: the agent's tools, the platform's, the desktop-only ones (a call without the desktop app says it
/// needs it) and, when enabled, the contract tests' hooks.
/// The name an agent knows a tool by (the answers and errors name it so): `save_workbook` is `save`, `render_sheet` is `render`.
pub fn public_name(internal: &str) -> &str {
    match internal {
        "save_workbook" | "export_pdf" | "export_range" => "save",
        "render_range" | "render_sheet" => "render",
        _ => RENAMED.iter().find(|(_, i)| *i == internal).map_or(internal, |(p, _)| p),
    }
}

pub fn callable_names() -> Vec<String> {
    let mut v: Vec<String> = AGENT_TOOLS.iter().chain(PLATFORM_TOOLS).chain(crate::whiq::DESKTOP_ONLY.iter()).map(|s| s.to_string()).collect();
    if crate::whiq::test_hooks_from_env() {
        v.extend(["debug_sleep".to_string(), "debug_panic".to_string()]);
    }
    v
}

fn ext(a: &Value) -> String {
    a.get("path")
        .and_then(Value::as_str)
        .and_then(|p| std::path::Path::new(p).extension())
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// The internal tool a public call runs, and its arguments.
/// The arguments only a PDF reads (its page setup and pages).
const PDF_ONLY: &[&str] = &[
    "pages",
    "paper",
    "orientation",
    "fit_width",
    "fit_to_page",
    "repeat_header_rows",
    "margins",
    "gridlines",
    "headings",
    "header",
    "footer",
    "fonts",
    "standard_fonts",
];

pub fn to_internal(name: &str, args: &Value) -> String {
    if let Some((_, inner)) = RENAMED.iter().find(|(p, _)| *p == name) {
        return inner.to_string();
    }
    match name {
        // one picture tool: a range, or the whole sheet
        "render" => {
            if args.get("range").and_then(Value::as_str).is_some_and(|r| !r.trim().is_empty()) { "render_range" } else { "render_sheet" }.to_string()
        }
        // one save: the workbook's own formats save it (it is on that file after); any other writes a copy and the workbook stays on
        // its file (a PDF with page setup, a range or sheet as CSV; a whole sheet as CSV / TSV / HTML is file.save's copy, as before)
        "save" => match ext(args).as_str() {
            "pdf" => "export_pdf",
            // no path and a PDF's own settings: the PDF in the answer, as export_pdf gave it
            "" if PDF_ONLY.iter().any(|k| args.get(*k).is_some_and(|v| !v.is_null())) => "export_pdf",
            "csv" | "tsv" if args.get("range").is_some() || args.get("sheet").is_some() => "export_range",
            _ => "save_workbook",
        }
        .to_string(),
        other => other.to_string(),
    }
}

/// (item 29.8, point 162) The commands that only read: they change neither the workbook nor a file — the reads (cells, sheets,
/// finds, lists, inspections, checks) and the moves of the selection, as Excel's own are. The platform lets a planning chat and its
/// read-only advisor run them. The active sheet is view state (switching it leaves the workbook as saved), so the moves between
/// sheets read too. `file.previewHtml` reads only without `path` (with it the page is written to that file: the `params.path` rule).
pub const READ_COMMANDS: &[&str] = &[
    // reads
    "cell.get", "sheet.read", "sheet.markdown", "file.previewHtml", "document.inspect", "selection.stats", "history.list", "app.commands",
    "formulas.evaluate", "formulas.evaluateFormula", "formulas.functions", "formulas.recentlyUsed", "formulas.nameManager",
    "formulas.errorChecking", "edit.find", "review.listComments", "review.workbookStatistics", "review.checkAccessibility",
    "review.spelling", "review.thesaurus", "data.validate", "insert.chartRecommendations", "pivot.list", "pivot.fields",
    "pivot.fieldList", "slicer.list", "xml.read",
    // moves of the selection and between sheets
    "selection.set", "selection.move", "selection.next", "selection.currentRegion", "selection.row", "selection.column",
    "edit.selectAll", "edit.goTo", "edit.goToSpecial", "edit.copy", "sheet.activate", "sheet.next", "sheet.previous",
];

/// (item 29.8) `_meta["whiq/reads_when"]`: the values of an argument with which a call only reads (every value at the path one of
/// them).
fn reads_when(name: &str) -> Option<Value> {
    match name {
        "execute" => Some(json!({"command": READ_COMMANDS, "params.path": [null]})),
        "batch" => Some(json!({"commands[].command": READ_COMMANDS, "commands[].params.path": [null]})),
        _ => None,
    }
}

/// (point 162) `_meta["whiq/writes_when"]`: the arguments that, set, make a call of a tool that otherwise only reads change something.
/// A close without `discard` loses nothing (a workbook with unsaved changes stays open, refused), as closing a workbook in Excel that
/// was only read; `discard: true` drops the unsaved changes.
fn writes_when(name: &str) -> Option<Value> {
    match name {
        "close" => Some(json!(["discard"])),
        _ => None,
    }
}

/// The definitions as `tools/list` answers them.
pub fn public_definitions(has_ui: bool) -> Vec<Value> {
    let all = crate::whiq::all_definitions();
    let get = |n: &str| all.iter().find(|d| d["name"] == n).cloned();
    let mut out = Vec::new();
    for &name in AGENT_TOOLS {
        let def = match name {
            "save" => merged("save", &["save_workbook", "export_pdf", "export_range"], &all, SAVE_DESC),
            "render" => merged("render", &["render_range", "render_sheet"], &all, RENDER_DESC),
            _ => {
                let inner = RENAMED.iter().find(|(p, _)| *p == name).map(|(_, i)| *i).unwrap_or(name);
                let Some(mut d) = get(inner) else { continue };
                d["name"] = json!(name);
                if let Some(desc) = DESCRIPTIONS.iter().find(|(n, _)| *n == name).map(|(_, d)| *d) {
                    d["description"] = json!(desc);
                }
                let mut meta = serde_json::Map::new();
                if let Some(fm) = crate::whiq::files_meta(inner) {
                    meta.insert("whiq/files".into(), json!(fm));
                }
                // (item 29.8) the calls that only read, for the platform's Plan mode and its read-only advisor
                if let Some(rw) = reads_when(name) {
                    meta.insert("whiq/reads_when".into(), rw);
                }
                if let Some(ww) = writes_when(name) {
                    meta.insert("whiq/writes_when".into(), ww);
                }
                if meta.is_empty() {
                    if let Some(m) = d.as_object_mut() {
                        m.remove("_meta");
                    }
                } else {
                    d["_meta"] = Value::Object(meta);
                }
                d
            }
        };
        out.push(def);
    }
    for &name in PLATFORM_TOOLS {
        if let Some(mut d) = get(name) {
            let mut meta = d.get("_meta").cloned().unwrap_or(json!({}));
            meta["whiq/audience"] = json!("platform");
            d["_meta"] = meta;
            out.push(d);
        }
    }
    if has_ui {
        out.extend(crate::whiq::DESKTOP_ONLY.iter().filter_map(|n| get(n)));
    }
    if crate::whiq::test_hooks_from_env() {
        out.extend(["debug_sleep", "debug_panic"].iter().filter_map(|n| get(n)));
    }
    out
}

/// One definition from several: the first's annotations, every property of each (the first description of a property wins).
fn merged(name: &str, from: &[&str], all: &[Value], desc: &str) -> Value {
    let mut props = Map::new();
    let mut base = None;
    for f in from {
        let Some(d) = all.iter().find(|d| d["name"] == *f) else { continue };
        if base.is_none() {
            base = Some(d.clone());
        }
        if let Some(p) = d["inputSchema"]["properties"].as_object() {
            for (k, v) in p {
                props.entry(k.clone()).or_insert(v.clone());
            }
        }
    }
    let mut d = base.unwrap_or(json!({}));
    d["name"] = json!(name);
    d["description"] = json!(desc);
    d["inputSchema"] = json!({"type": "object", "properties": props, "additionalProperties": false});
    if let Some(m) = d.as_object_mut() {
        m.remove("_meta");
    }
    d
}

const SAVE_DESC: &str = "Write the workbook to a file; the format follows the extension. .xlsx (default), .xlsm, the templates .xltx and .xltm, and .json save the \
workbook: it is on that file after (without `path`, saved where it is). Any other writes a copy and the workbook stays on its file: \
.pdf with page setup (paper, orientation, fit_to_page / fit_width, margins, repeat_header_rows, gridlines, headings, header / \
footer, pages; every sheet with `sheets`; the setup is kept on the sheet; without `path` the PDF comes back in the answer), .csv / \
.tsv of the active sheet or of `range` / `sheet` (streamed: any size), .html.";

const RENDER_DESC: &str = "A PNG picture of a range (`range`) or of a whole sheet (no `range`: its print area, else everything used, \
charts included, scaled to fit `max_pixels`), exactly as it prints: fills, borders, number formats, fonts, merged cells, conditional \
formats, charts, pictures and shapes; Arabic and other complex scripts shaped. Inline, or saved to `path`.";

/// The renamed tools' descriptions (the others keep theirs).
const DESCRIPTIONS: &[(&str, &str)] = &[
    (
        "execute",
        "Run any GridCraft command by id with its params — every ribbon and menu action is a command (list_commands finds them and \
         says their params). E.g. {\"command\": \"home.insertRows\", \"params\": {\"rows\": \"Data!5:7\"}}, {\"command\": \"format.range\", \
         \"params\": {\"range\": \"A1:D1\", \"bold\": true, \"fillColor\": \"#DDEBF7\"}}, {\"command\": \"data.sort\", \"params\": {\"range\": \
         \"A1:D50\", \"keys\": [\"C desc\"]}}. A parameter the command does not read is refused. Opening, creating, saving and closing \
         are the tools new / open / save / close. For an edit no command makes, xml.read and xml.write edit the file's XML directly \
         (checked as Excel reads it, all or nothing, one undo step) — a command first.",
    ),
    ("new", "Create a new workbook and make it active: blank, or a built-in sample (\"budget\", \"sales\", \"grades\")."),
    (
        "open",
        "Open a workbook file (.xlsx, .xlsm, the templates .xltx and .xltm, .xls, .xlsb, .ods, .csv, .tsv, .txt, .json) and make it active. Excel 97-2003 .xls imports \
         values, formulas and number formats; XLSB and ODS import worksheet data and cached formula values only (see `warnings`). An \
         .xlsx, .xlsm, .xltx or .xltm is also checked for what a save would drop (`would_drop`: said only when something would).",
    ),
    (
        "close",
        "Close an open workbook (by its `document` handle, default the active one) to free its memory. A workbook with unsaved changes \
         stays open unless `discard: true`. The other open workbooks are untouched.",
    ),
    (
        "inspect",
        "Summary of the workbook: title, path, dirty flag, sheets (name, used range, cell count, tables, charts, merges, filters, freeze \
         panes, comments), defined names, selection and active cell, calculation mode and undo/redo history.",
    ),
];

// ------------------------------------------------------------------ commands: the rules the old tools carried

/// Lifecycle commands: each is a tool of its own (one way to open, make, save and close a workbook, with its handle and checks).
const LIFECYCLE: &[(&str, &str)] = &[
    ("file.open", "open"),
    ("file.openBytes", "open"),
    ("file.new", "new"),
    ("file.save", "save"),
    ("file.saveAs", "save"),
    ("file.close", "close"),
];

/// A command run by `execute` or in a `batch` is refused when it is one of the workbook's lifecycle (it is a tool).
pub fn lifecycle_refusal(cmd: &str) -> Option<ToolError> {
    LIFECYCLE.iter().find(|(c, _)| c.eq_ignore_ascii_case(cmd)).map(|(c, tool)| {
        ToolError::new("invalid_argument", format!("`{c}` is the tool `{tool}`"), format!("call {tool}: it gives the workbook's handle and checks"))
    })
}

/// The commands that run a rule the old tool carried, by id.
pub const ROUTED: &[&str] = &[
    "format.range",
    "formulas.evaluate",
    "insert.chart",
    "insert.table",
    "data.sort",
    "data.filterBy",
    "home.insertRows",
    "home.insertColumns",
    "home.deleteRows",
    "home.deleteColumns",
    "sheet.rename",
    "home.insertSheet",
    "home.deleteSheet",
    "chart.delete",
    "table.convertToRange",
    "review.newComment",
    "review.newNote",
    "review.deleteComment",
    "edit.find",
    "edit.replace",
    "formulas.functions",
];

/// The parameters a routed command reads beyond the engine's own (the tool it replaced read them), as list_commands shows them.
pub const EXTRAS: &[(&str, &str)] = &[
    ("formulas.functions", "offset?, limit?: page the list"),
    ("data.filterBy", "range?: the cells to filter (AutoFilter on their region; default: the selection's)"),
    ("home.insertRows", "sheet? (or a prefix: \"Data!5:7\")"),
    ("home.deleteRows", "sheet? (or a prefix: \"Data!5:7\")"),
    ("home.insertColumns", "sheet? (or a prefix: \"Data!C:D\")"),
    ("home.deleteColumns", "sheet? (or a prefix: \"Data!C:D\")"),
    ("chart.delete", "sheet?: the chart's sheet (default: the active one)"),
    ("table.convertToRange", "clear?: bool (also clear its cells)"),
    ("edit.find", "sheet?: that sheet only (default: the whole workbook)"),
    ("edit.replace", "sheet?: that sheet only (default: the whole workbook)"),
];

/// `more` inside the first `{…}` of a parameter summary (before its closing brace).
fn with_extra(params: &str, more: &str) -> String {
    let mut depth = 0i32;
    for (i, ch) in params.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return format!("{}, {more}{}", &params[..i], &params[i..]);
                }
            }
            _ => {}
        }
    }
    format!("{params} — also {more}")
}

/// list_commands' entries with the parameters each route adds (item 29.8: the tool a command replaced read them; list_commands
/// says so, so an agent finds them where it finds the command).
pub fn with_extras(list: &mut serde_json::Value) {
    let Some(l) = list.as_array_mut() else { return };
    for c in l.iter_mut() {
        let Some((_, more)) = EXTRAS.iter().find(|(id, _)| c.get("id").and_then(serde_json::Value::as_str) == Some(*id)) else { continue };
        let p = c.get("params").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
        c["params"] = serde_json::json!(with_extra(&p, more));
    }
}

/// The chart types insert.chart takes (the engine's, by these names).
const CHART_TYPES: &[&str] = &[
    "column",
    "bar",
    "line",
    "pie",
    "doughnut",
    "area",
    "scatter",
    "bubble",
    "radar",
    "combo",
    "histogram",
    "waterfall",
    "funnel",
    "treemap",
    "sunburst",
    "boxWhisker",
    "stock",
];

/// The list_commands entry of `format.range` (a command of the MCP: several formats of a range in one step, one undo step).
pub fn format_range_entry() -> Value {
    json!({
        "id": "format.range",
        "label": "Format cells (several formats at once)",
        "menu": "Home",
        "shortcut": null,
        "enabled": true,
        "params": "{range, bold?, italic?, underline?, fontName?, fontSize?, fontColor?: \"#RRGGBB\"|\"auto\", fillColor?: \"#RRGGBB\"|\"none\", \
    numberFormat?: General|Number|Currency|Accounting|Comma|Percentage|Short Date|Long Date|Time|Fraction|Scientific|Text or a format code, \
    horizontalAlign?: left|center|right|justify, wrapText?: bool, direction?, borders?: preset | {preset, style?, color?}} — every \
    format given, as one undo step; all or nothing",
    })
}

fn err(code: &str, reason: impl Into<String>, next: impl Into<String>) -> ToolError {
    ToolError::new(code, reason, next)
}

fn obj_of(p: &Value) -> Args {
    p.as_object().cloned().unwrap_or_default()
}

/// Runs a routed command: the old tool's rule, then the command with every parameter it reads (`run` refuses one it does not).
/// None when `cmd` has no rule (the caller runs it as it is).
pub fn route(
    b: &mut dyn Backend,
    cmd: &str,
    p: &Value,
    run: &dyn Fn(&mut dyn Backend, &str, Value) -> Result<Value, String>,
) -> Option<Result<Value, ToolError>> {
    let id = ROUTED.iter().find(|r| r.eq_ignore_ascii_case(cmd))?;
    let a = obj_of(p);
    let classify = |b: &mut dyn Backend, e: String| crate::whiq::classify(b, "execute", &a, &e);
    let r: Result<Value, ToolError> = match *id {
        "format.range" => match crate::tools::check_against("format.range", &crate::tools::format_range_schema(), p) {
            Err(e) => Err(err("invalid_argument", e, "list_commands with query \"format.range\" gives its parameters; fix them and call again")),
            Ok(()) => crate::tools::format_range(b, &a).map_err(|e| classify(b, e)),
        },
        "formulas.evaluate" => crate::tools::evaluate_formula(b, &a).map_err(|e| classify(b, e)),
        // `offset` and `limit` page the list, as the tool list_functions did
        "formulas.functions" => {
            let mut q = obj_of(p);
            q.remove("offset");
            q.remove("limit");
            run(b, "formulas.functions", Value::Object(q)).map(|v| crate::whiq::paged(v, &a)).map_err(|e| classify(b, e))
        }
        // a scatter chart is drawn with straight lines unless `line: false` (or subtype lines)
        "insert.chart" => {
            let mut q = p.clone();
            // a chart type in any case ("Column"), as the tool insert_chart read it
            if let Some(t) = q.get("type").and_then(Value::as_str).and_then(|t| CHART_TYPES.iter().find(|c| c.eq_ignore_ascii_case(t))) {
                q["type"] = json!(t);
            }
            let scatter = q.get("type").and_then(Value::as_str).is_some_and(|t| t.eq_ignore_ascii_case("scatter"));
            let subtype = q.get("subtype").and_then(Value::as_str).unwrap_or("").to_string();
            if scatter && q.get("line").is_none() && !subtype.eq_ignore_ascii_case("lines") {
                q["line"] = json!(true);
            }
            run(b, "insert.chart", q).map_err(|e| classify(b, e))
        }
        // (item 26, B15) `header` left out is true: the first row is the header
        "insert.table" => {
            let mut q = p.clone();
            if q.get("header").is_none_or(Value::is_null) {
                q["header"] = json!(true);
            }
            run(b, "insert.table", q).map_err(|e| classify(b, e))
        }
        // (item 26, B17) a key whose column is not a column letter, or whose order is not asc / desc, is refused
        "data.sort" => {
            let bad = |e: String| err("invalid_argument", format!("data.sort: {e}"), "each key is a column letter (\"B\") or {column: \"B\", order: \"asc\" | \"desc\"}");
            match a.get("keys").and_then(Value::as_array).ok_or_else(|| "`keys` must be an array".to_string()).and_then(|k| crate::tools::sort_keys(k)) {
                Err(e) => Err(bad(e)),
                Ok(keys) => (|| {
                    let mut q = p.clone();
                    q["keys"] = Value::Array(keys);
                    // (item 63, 2026-12-09) a range on another sheet is selected first, as Excel's sort and data.filterBy do: the
                    // command sorts the active sheet (the prefix was dropped and the active sheet's cells sorted)
                    if let Some(r) = q.get("range").and_then(Value::as_str).filter(|r| r.contains('!')) {
                        exec(b, "selection.set", json!({"range": r}))?;
                    }
                    run(b, "data.sort", q)
                })()
                .map_err(|e| classify(b, e)),
            }
        }
        // `range` names the cells to filter (AutoFilter on its region); the command filters the selection's region
        "data.filterBy" => (|| {
            let mut q = p.clone();
            if let Some(r) = q.as_object_mut().and_then(|o| o.remove("range")) {
                exec(b, "selection.set", json!({"range": r}))?;
            }
            run(b, "data.filterBy", q)
        })()
        .map_err(|e| classify(b, e)),
        // (item 26, B50) a sheet prefix in rows / cols names the sheet; the answer says what was done and where
        "home.insertRows" | "home.insertColumns" | "home.deleteRows" | "home.deleteColumns" => {
            let key = if id.ends_with("Rows") { "rows" } else { "cols" };
            let what = match *id {
                "home.insertRows" => "inserted_rows",
                "home.insertColumns" => "inserted_columns",
                "home.deleteRows" => "deleted_rows",
                _ => "deleted_columns",
            };
            (|| {
                let a = crate::whiq::span_sheet(&a, key)?;
                let mut q = obj_of(p);
                q.remove("sheet");
                q.insert(key.into(), json!(crate::whiq::span(&a, key)));
                let v = crate::whiq::with_sheet(b, &a, |b| run(b, id, Value::Object(q)))?;
                crate::whiq::confirmed(b, &a, v, json!({ what: crate::whiq::span(&a, key) }))
            })()
            .map_err(|e| classify(b, e))
        }
        "sheet.rename" => run(b, "sheet.rename", p.clone())
            .map(|v| {
                if v.is_null() {
                    json!({"ok": true, "renamed": {"from": a.get("sheet").cloned().unwrap_or(Value::Null), "to": a.get("name").cloned().unwrap_or(Value::Null)}})
                } else {
                    v
                }
            })
            .map_err(|e| classify(b, e)),
        // no position given: after the LAST sheet (Excel's own default puts it after the active sheet)
        "home.insertSheet" => {
            let mut q = p.clone();
            if q.get("before").is_none_or(Value::is_null) {
                q["before"] = json!(u32::MAX);
            }
            run(b, "home.insertSheet", q).map_err(|e| classify(b, e))
        }
        // (item 26, B52) a delete names what it deletes
        "home.deleteSheet" => {
            if a.get("sheet").is_none_or(Value::is_null) {
                Err(err(
                    "invalid_argument",
                    "home.deleteSheet: say which sheet to delete with `sheet` (its name, or its index from 0)",
                    format!("inspect lists the sheets: {}", crate::whiq::sheet_names(b).join(", ")),
                ))
            } else {
                run(b, "home.deleteSheet", p.clone()).map_err(|e| classify(b, e))
            }
        }
        "chart.delete" => {
            if a.get("chart").is_none_or(Value::is_null) {
                Err(err("invalid_argument", "chart.delete: say which chart to delete with `chart` (its id)", "inspect lists each sheet's charts and their ids"))
            } else {
                let mut q = obj_of(p);
                q.remove("sheet");
                crate::whiq::with_sheet(b, &a, |b| run(b, "chart.delete", Value::Object(q))).map_err(|e| classify(b, e))
            }
        }
        // the table by its name in any case; `clear: true` also clears its cells
        "table.convertToRange" => crate::whiq::delete_table(b, &a),
        // a cell given as Sheet!A1 names the sheet
        "review.newComment" | "review.newNote" | "review.deleteComment" => {
            let cell = a.get("cell").and_then(Value::as_str).unwrap_or("").to_string();
            let (sheet, at) = crate::whiq::split_sheet(&cell);
            let mut sa = a.clone();
            if let Some(sh) = sheet {
                sa.insert("sheet".into(), json!(sh));
            }
            let mut q = obj_of(p);
            q.remove("sheet");
            if !cell.is_empty() {
                q.insert("cell".into(), json!(at));
            }
            crate::whiq::with_sheet(b, &sa, |b| run(b, id, Value::Object(q))).map_err(|e| classify(b, e))
        }
        // every match at once ({sheet, cell, value}); no match is an empty list, not an error
        "edit.find" => crate::whiq::find_command(b, &a, run),
        // Replace All, naming the cells it changed; no match replaces nothing, not an error
        "edit.replace" => crate::whiq::replace_command(b, &a, run),
        _ => return None,
    };
    Some(r)
}

// ------------------------------------------------------------------ what a call did to the open documents

/// `documents_touched` with the workbook active after the call when it is another than before (`active`): the one a path-less call
/// acts on next. A read that opens a file for itself (export_markdown of a path) leaves the active one where it was.
pub fn with_active(t: Option<Value>, before: Option<String>, after: Option<String>) -> Option<Value> {
    // (a document opened in the place of the one before it under the same handle is a change of the active document too)
    let opened = |a: &str| t.as_ref().and_then(|t| t["opened"].as_array()).is_some_and(|o| o.iter().any(|d| d["document"] == a));
    match after.filter(|a| before.as_deref() != Some(a.as_str()) || opened(a)) {
        Some(a) => {
            let mut t = t.unwrap_or_else(|| json!({}));
            t["active"] = json!(a);
            Some(t)
        }
        None => t,
    }
}

/// A document's file as an answer names it: absolute (as the platform's staging paths are).
fn abs_path(p: &str) -> String {
    std::path::absolute(p).map(|a| a.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string())
}

/// What a call did to the open workbooks, from their state before and after it: opened, closed, saved (to its file, the
/// workbook's own format) and changed; an opened workbook with its file (none for a new one). A supervisor reads it instead of guessing from the tool's name; empty lists are left out.
pub fn touched(before: &[crate::backend::DocState], after: &[crate::backend::DocState]) -> Option<Value> {
    let find = |l: &[crate::backend::DocState], h: &str| l.iter().find(|d| d.handle == h).cloned();
    let mut opened = vec![];
    let mut closed = vec![];
    let mut saved = vec![];
    let mut changed = vec![];
    for d in after {
        match find(before, &d.handle) {
            None => opened.push(json!({"document": d.handle, "path": d.path.as_deref().map(abs_path)})),
            Some(o) => {
                if d.saves > o.saves {
                    saved.push(json!({"document": d.handle, "path": d.path}));
                }
                if d.revision > o.revision {
                    changed.push(json!(d.handle));
                }
            }
        }
    }
    for d in before {
        if find(after, &d.handle).is_none() {
            closed.push(json!(d.handle));
        }
    }
    let mut v = Map::new();
    for (k, l) in [("opened", opened), ("closed", closed), ("saved", saved), ("changed", changed)] {
        if !l.is_empty() {
            v.insert(k.into(), Value::Array(l));
        }
    }
    (!v.is_empty()).then_some(Value::Object(v))
}

// ------------------------------------------------------------------ the instructions

pub const INSTRUCTIONS: &str = "GridCraft is a spreadsheet app (an Excel clone). Cells use A1 notation (\"B2\", \"A1:D10\", \
\"Sheet2!A1:B3\"). The tools: new / open make or open a workbook and answer with its `document` handle — pass it \
as `document` to act on that workbook while others are open (default: the active one); save writes it (its own formats save it, any \
other — PDF, CSV, HTML — writes a copy); close frees one. read_range reads values (formulas: true the formulas, formatted: true \
the displayed text), export_markdown reads any size as text, \
inspect summarizes the workbook, render draws a range or sheet as a picture. Every other action is a command, run with execute \
or many in one call with batch (one undo step, undone as a whole when one fails unless keepGoing): list_commands {query: \
\"conditionalFormat\"} gives a command's full params (query: the whole list is long). The common ones: range.setValues {range: \"A1\", values: [[\"Item\", \"Cost\"], [\"Rent\", 1200]]} writes a block from its top-left cell \
(strings starting with = are formulas, others read as typed: \"12%\", \"1/2/2024\") · cell.set {cell, input} · cell.get {cell} · format.range {range, bold, fillColor, numberFormat, \
borders…} · home.insertRows / home.deleteRows {rows: \"Sheet!5:7\"} · home.insertColumns / home.deleteColumns {cols} · \
home.insertSheet {name, before?} · sheet.rename {sheet, name} · home.deleteSheet {sheet} · insert.chart {range, type, title, at: \
\"H2\", xTitle?, yTitle?} · chart.set {chart, type?, title?, legend?} · chart.setSeries {chart, series: n, values?, categories?} · \
chart.delete {chart} · insert.table {range, style?} · table.convertToRange {table, clear?} · data.sort {range, keys: [\"C desc\"] or \
[{column: \"C\", order: \"desc\"}]} · data.filterBy {range, column, values} · home.conditionalFormat {range, rule: {type: \
cellIs|expression|colorScale|dataBar|iconSet|…, operator?, value?, formula?, preset?: lightRedFill|greenFill|…}} · data.validation \
{range, type, formula1} · \
edit.find {what} · edit.replace {what, with} · review.newComment / review.newNote {cell, text} · review.listComments · \
formulas.defineName {name, refersTo} · formulas.evaluate {formula} (without changing a cell) · formulas.recalculate · \
formulas.functions {search} · edit.undo / edit.redo {steps} · selection.set {range}. Answers: a failure says what to do next \
(`next_step`); `busy` means retry after `retry_after_ms`; a long call answers with a `job_id` to poll with job_status (cancel \
stops it, the workbook as it was before it); server_status always answers. A save never replaces an existing file silently: it \
becomes OLD_<name> (overwrite: true replaces it). A long answer is paged (`continue_from`) or kept whole in a file it names. \
`documents_touched` in an answer says which workbooks the call opened, closed, saved or changed. Edits, fills, formats and \
searches have no fixed cell count: what one holds or writes at once is bounded by this process's memory budget (server_status \
gives `memory.cells_one_command_may_add`), and past it the command is refused in words with the way to do it in parts. The few \
fixed windows (a preview's rows and columns, a PivotChart's points) say their number in their tool's description.";
