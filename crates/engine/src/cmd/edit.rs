//! Cell entry, selection, undo/redo, clipboard, clear, fill, find & replace.

use gridcraft_core::{CellRef, MAX_ROWS, RangeRef, Value};
use gridcraft_model::{Cell, Formula, StyleId};
use serde_json::{Value as Json, json};

use super::*;
use crate::selection::{current_region, jump};
use crate::{Clipboard, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("cell.set", "Enter Cell", [], None, "{cell?: \"B2\", input: \"text, number or =formula\", sheet?, array?: bool}", has_doc, cell_set),
        cmd!(
            "range.setValues",
            "Set Values",
            [],
            None,
            "{range?: \"A1\", values: [[...]] (rows of numbers/strings/bools/null; strings starting with = are formulas)}",
            has_doc,
            range_set_values
        ),
        cmd!(
            "range.fill",
            "Fill Range With Input",
            [],
            Some("Ctrl+Enter"),
            "{range?, input}: enters the same input in every selected cell (relative formulas adjust)",
            has_doc,
            range_fill
        ),
        cmd!(noundo "selection.set", "Select", [], None, "{range: \"A1:B2,D4\" | cell, active?: \"A1\", sheet?}", has_doc, selection_set),
        cmd!(noundo "selection.move", "Move Selection", [], None, "{dr, dc, extend?: bool, jump?: bool (Ctrl+arrow), page?: bool}", has_doc, selection_move),
        cmd!(noundo "selection.next", "Next Cell in Selection", [], None, "{forward?: true, byRow?: false} (Enter/Tab inside a selection)", has_doc, selection_next),
        cmd!(noundo "edit.selectAll", "Select All", ["Edit"], Some("Cmd+A"), "{} (current region first, then the whole sheet)", has_doc, select_all),
        cmd!(noundo "selection.currentRegion", "Select Current Region", [], Some("Ctrl+Shift+8"), "{}", has_doc, select_region),
        cmd!(noundo "selection.row", "Select Entire Row", [], Some("Shift+Space"), "{}", has_doc, select_row),
        cmd!(noundo "selection.column", "Select Entire Column", [], Some("Ctrl+Space"), "{}", has_doc, select_col),
        cmd!(noundo "edit.goTo", "Go To…", ["Home", "Editing", "Find & Select"], Some("Ctrl+G"), "{reference: \"B5\" | \"Sheet2!A1:C3\" | name}", has_doc, go_to),
        cmd!(noundo "edit.goToSpecial", "Go To Special…", ["Home", "Editing", "Find & Select"], None, "{kind: blanks|constants|formulas|comments|lastCell|currentRegion|visible|conditionalFormats|dataValidation|errors|numbers|text}", has_doc, go_to_special),
        cmd!(noundo "edit.undo", "Undo", ["Edit"], Some("Cmd+Z"), "{steps?: 1}", can_undo, undo),
        cmd!(noundo "edit.redo", "Redo", ["Edit"], Some("Cmd+Y"), "{steps?: 1}", can_redo, redo),
        cmd!(noundo "edit.copy", "Copy", ["Home", "Clipboard"], Some("Cmd+C"), "{range?, html?: bool} → {range, text, html?} (html: a styled HTML table, only when requested and small enough)", has_doc, copy),
        cmd!(noundo "edit.cut", "Cut", ["Home", "Clipboard"], Some("Cmd+X"), "{range?, html?: bool} → {range, text, html?} (html: a styled HTML table, only when requested and small enough)", has_doc, cut),
        cmd!(
            "edit.paste",
            "Paste",
            ["Home", "Clipboard"],
            Some("Cmd+V"),
            "{at?: \"C3\", text?: \"tab-separated text from the system clipboard\", html?: \"the clipboard's HTML flavour; cells the source recorded as numbers (x:num, sdval) stay numbers\", path?: \"a file holding what would be on the clipboard, instead of text/html: a web page (.html) or tab-separated text (.txt, .tsv)\"}",
            has_doc,
            paste
        ),
        cmd!(
            "edit.pasteSpecial",
            "Paste Special…",
            ["Home", "Clipboard"],
            Some("Ctrl+Cmd+V"),
            "{what: all|formulas|values|formats|comments|validation|allExceptBorders|columnWidths|formulasAndNumberFormats|valuesAndNumberFormats, operation?: none|add|subtract|multiply|divide, skipBlanks?, transpose?, link?}",
            has_clipboard,
            paste_special
        ),
        cmd!(noundo "edit.clearClipboard", "Cancel Copy", [], Some("Escape"), "{}", has_doc, clear_clipboard),
        cmd!("edit.clearAll", "Clear All", ["Home", "Editing", "Clear"], None, "{range?}", has_doc, |s, p| clear(s, p, "all")),
        cmd!("edit.clearFormats", "Clear Formats", ["Home", "Editing", "Clear"], None, "{range?}", has_doc, |s, p| clear(s, p, "formats")),
        cmd!("edit.clearContents", "Clear Contents", ["Home", "Editing", "Clear"], Some("Delete"), "{range?}", has_doc, |s, p| clear(
            s, p, "contents"
        )),
        cmd!("edit.clearComments", "Clear Comments and Notes", ["Home", "Editing", "Clear"], None, "{range?}", has_doc, |s, p| clear(
            s, p, "comments"
        )),
        cmd!("edit.clearHyperlinks", "Clear Hyperlinks", ["Home", "Editing", "Clear"], None, "{range?}", has_doc, |s, p| clear(s, p, "hyperlinks")),
        cmd!("edit.fillDown", "Fill Down", ["Home", "Editing", "Fill"], Some("Cmd+D"), "{range?}", has_doc, |s, p| fill_dir(s, p, 1, 0)),
        cmd!("edit.fillRight", "Fill Right", ["Home", "Editing", "Fill"], Some("Cmd+R"), "{range?}", has_doc, |s, p| fill_dir(s, p, 0, 1)),
        cmd!("edit.fillUp", "Fill Up", ["Home", "Editing", "Fill"], None, "{range?}", has_doc, |s, p| fill_dir(s, p, -1, 0)),
        cmd!("edit.fillLeft", "Fill Left", ["Home", "Editing", "Fill"], None, "{range?}", has_doc, |s, p| fill_dir(s, p, 0, -1)),
        cmd!(
            "edit.autoFill",
            "AutoFill",
            [],
            None,
            "{source: \"A1:A2\", target: \"A1:A10\", mode?: series|alternate|copy|formats|values}: the fill-handle drag (alternate = Ctrl+drag: a lone number counts up, any other series copies)",
            has_doc,
            auto_fill
        ),
        cmd!(
            "edit.fillSeries",
            "Series…",
            ["Home", "Editing", "Fill"],
            None,
            "{range?, direction?: columns|rows, type?: linear|growth|date|autofill, step?: 1, stop?, dateUnit?: day|weekday|month|year}",
            has_doc,
            fill_series
        ),
        cmd!("edit.flashFill", "Flash Fill", ["Home", "Editing", "Fill"], Some("Ctrl+E"), "{range?}", has_doc, flash_fill),
        cmd!(noundo "edit.find", "Find…", ["Home", "Editing", "Find & Select"], Some("Cmd+F"), "{what, matchCase?, wholeCell?, lookIn?: formulas|values, byColumns?, all?: bool, within?: sheet|workbook}", has_doc, find),
        cmd!(
            "edit.replace",
            "Replace…",
            ["Home", "Editing", "Find & Select"],
            Some("Ctrl+H"),
            "{what, with, matchCase?, wholeCell?, all?: true, within?: sheet|workbook}",
            has_doc,
            replace
        ),
        cmd!(
            "edit.formatPainter",
            "Format Painter",
            ["Home", "Clipboard"],
            None,
            "{range?: \"A1:B2\" (the cells whose formats are picked up; the selection when left out; \"Data!A1\" names their sheet), apply?: \"C3:D4\" (the cells they are pasted onto; \"Sheet2!C3\" names their sheet), sticky?: bool} — a call without `apply` picks up; with `apply` it pastes what was picked up, or picks up `range` and pastes it in one call",
            has_doc,
            format_painter
        ),
        cmd!(noundo "edit.beginEdit", "Edit Cell", [], Some("F2"), "{}", has_doc, begin_edit),
    ]
}

// ---------------------------------------------------------------- entry

/// WHIQ: what entering a formula did besides storing it: the text it was corrected to (missing
/// closing parentheses added, as Excel does) and warnings (a function nobody knows).
#[derive(Clone, Debug, Default)]
pub(crate) struct EntryNotes {
    pub corrected_to: Option<String>,
    pub warnings: Vec<String>,
}

/// Whether typed input is a formula (`=…`, or `+`/`-` followed by a name or a parenthesis).
fn is_formula_input(input: &str) -> bool {
    input.starts_with('=')
        || (input.len() > 1
            && (input.starts_with('+') || input.starts_with('-'))
            && gridcraft_core::parse::parse_number_text(input).is_none()
            && input.chars().nth(1).is_some_and(|c| c.is_ascii_alphabetic() || c == '('))
}

/// WHIQ: parses a formula as typed. Excel closes the parentheses left open at the end of a
/// formula: only those are added, and only when the formula stops early (an "unexpected end"
/// error); any other error is reported where it is, with its position (1-based, counted in the
/// text as typed, `=` included). `Ok` carries the corrected body when parentheses were added.
pub(crate) fn parse_entry(input: &str) -> std::result::Result<(gridcraft_formula::Expr, Option<String>), String> {
    let body = input.strip_prefix('=').unwrap_or(input);
    let lead = input.len() - body.len();
    let err = match gridcraft_formula::parse(body) {
        Ok(e) => return Ok((e, None)),
        Err(e) => e,
    };
    if err.pos >= body.len()
        && let Ok(toks) = gridcraft_formula::lexer::tokenize(body)
    {
        use gridcraft_formula::lexer::Tok;
        let open: i64 = toks
            .iter()
            .map(|t| match t.tok {
                Tok::LParen | Tok::Func(_) => 1,
                Tok::RParen => -1,
                _ => 0,
            })
            .sum();
        // AGREED LIMIT (owner, 2026-11-28): up to 64 missing `)` are added — why: item 26 rule 6, "Necessary limits - agreed" (classified
        // in item 76) — Excel's own 64 levels of nesting; past it the formula is refused with the parser's words.
        if (1..=64).contains(&open) {
            let fixed = format!("{body}{}", ")".repeat(open as usize));
            if let Ok(e) = gridcraft_formula::parse(&fixed) {
                return Ok((e, Some(fixed)));
            }
        }
    }
    let at = lead + body.get(..err.pos.min(body.len())).map_or(0, |t| t.chars().count()) + 1;
    Err(format!("{} at character {at}", err.msg))
}

/// `There's a problem with this formula in Sheet1!B2 (=SUM(1,,): …`, the input shortened.
fn formula_problem(wb: &gridcraft_model::Workbook, sheet: usize, at: CellRef, input: &str, msg: &str) -> EngineError {
    let name = wb.sheet(sheet).map(|s| gridcraft_formula::quote_sheet(&s.name)).unwrap_or_default();
    // WHIQ (item 76): the whole formula (its first 200 characters were shown); a formula is at most Excel's 8,192
    EngineError::Other(format!("There's a problem with this formula in {name}!{} ({input}): {msg}", at.a1()))
}

/// Levenshtein distance, bounded (`None` past `max`).
fn distance(a: &str, b: &str, max: usize) -> Option<usize> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    // WHIQ (item 76): any length (a name over 64 characters got no suggestion); the length difference bounds the work
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev.get(j).copied().unwrap_or(usize::MAX).saturating_add(usize::from(ca != cb));
            let del = prev.get(j + 1).copied().unwrap_or(usize::MAX).saturating_add(1);
            let ins = cur.get(j).copied().unwrap_or(usize::MAX).saturating_add(1);
            if let Some(c) = cur.get_mut(j + 1) {
                *c = sub.min(del).min(ins);
            }
        }
        prev = cur;
    }
    prev.last().copied().filter(|d| *d <= max)
}

/// WHIQ: the built-in function whose name is closest to `name` (`VLOKUP` → `VLOOKUP`).
pub(crate) fn closest_function(name: &str) -> Option<&'static str> {
    let up = name.to_ascii_uppercase();
    let max = (up.chars().count() / 3).clamp(1, 3);
    let names = gridcraft_functions::all().iter().map(|f| f.name).chain(gridcraft_calc::SPECIAL_FUNCTIONS.iter().copied());
    let mut best: Option<(usize, &'static str)> = None;
    for n in names {
        if let Some(d) = distance(&up, n, max)
            && best.is_none_or(|(bd, bn)| d < bd || (d == bd && n < bn))
        {
            best = Some((d, n));
        }
    }
    best.map(|(_, n)| n)
}

/// WHIQ: warnings for the functions in `expr` that are neither built in nor a LAMBDA name of the
/// workbook (`_xludf.` calls are user-defined on purpose and not named).
pub(crate) fn unknown_function_warnings(expr: &gridcraft_formula::Expr, wb: &gridcraft_model::Workbook, sheet: usize, at: &str) -> Vec<String> {
    let mut seen: Vec<String> = vec![];
    expr.walk(&mut |e| {
        if let gridcraft_formula::Expr::Call(name, _) = e
            && !name.starts_with("_xludf.")
            && !gridcraft_calc::is_known_function(name)
            && wb.name(name, sheet).is_none()
            && !seen.iter().any(|x| x.eq_ignore_ascii_case(name))
        {
            seen.push(name.clone());
        }
    });
    seen.iter()
        .map(|n| match closest_function(n) {
            Some(c) => format!("{at}: {n} is not a function Excel knows, so the cell shows #NAME?; did you mean {c}?"),
            None => format!("{at}: {n} is not a function Excel knows, so the cell shows #NAME? (list_functions finds the right name)"),
        })
        .collect()
}

/// What typing `input` into a cell produces (constant or formula, plus an automatic number
/// format). Inherits the destination's cell, row or column style, including its number
/// format, before parsing. Errors when the formula can't be parsed.
pub(crate) fn input_to_cell(input: &str, sheet: usize, at: CellRef, wb: &mut gridcraft_model::Workbook) -> Result<Option<Cell>> {
    input_to_cell_noted(input, sheet, at, wb, &mut EntryNotes::default())
}

/// WHIQ (item 26, 26.3.1): Excel holds at most 32,767 characters in a cell, and cuts a longer one when it opens the file; a write
/// of longer text is refused, in words (it was stored and saved whole). A file read keeps what the file holds.
pub(crate) fn text_fits_cell(input: &str, wb: &gridcraft_model::Workbook, sheet: usize, at: CellRef) -> Result<()> {
    match too_long_for_cell(input, wb, sheet, at) {
        Some(fact) => Err(EngineError::Other(format!("{fact}. Nothing was written: split the text over several cells"))),
        None => Ok(()),
    }
}

/// `The text for Sheet1!A1 is 40,000 characters long; …` when `input` is longer than a cell holds.
pub(crate) fn too_long_for_cell(input: &str, wb: &gridcraft_model::Workbook, sheet: usize, at: CellRef) -> Option<String> {
    // (UTF-16 units, as Excel counts them: an emoji is 2 of the 32,767 — blind review; a byte count is never below it)
    let max = gridcraft_functions::MAX_TEXT;
    let n = if input.len() <= max { return None } else { input.encode_utf16().count() };
    if n <= max {
        return None;
    }
    let name = wb.sheet(sheet).map(|s| format!("{}!{}", gridcraft_formula::quote_sheet(&s.name), at.a1())).unwrap_or_else(|| at.a1());
    Some(format!(
        "The text for {name} is {} characters long; an Excel cell holds at most 32,767 (Excel cuts a longer one when it opens the file)",
        with_thousands(n)
    ))
}

fn with_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// [`input_to_cell`] that also says what the entry did (`notes`).
pub(crate) fn input_to_cell_noted(
    input: &str,
    sheet: usize,
    at: CellRef,
    wb: &mut gridcraft_model::Workbook,
    notes: &mut EntryNotes,
) -> Result<Option<Cell>> {
    text_fits_cell(input, wb, sheet, at)?;
    let style = wb.sheet(sheet).map(|sh| sh.style_id(at)).unwrap_or_default();
    if input.is_empty() {
        let c = Cell { value: Value::Empty, formula: None, style };
        return Ok(if c.is_blank() { None } else { Some(c) });
    }
    let fmt_is_text = wb.styles.get(style).num_fmt.as_str() == "@";
    if fmt_is_text {
        return Ok(Some(Cell { value: Value::text(input), formula: None, style }));
    }
    if is_formula_input(input) {
        // Excel closes missing parentheses at the end for you; other errors are reported.
        let (expr, fixed) = parse_entry(input).map_err(|m| formula_problem(wb, sheet, at, input, &m))?;
        notes.corrected_to = fixed.map(|f| format!("={f}"));
        let name = wb.sheet(sheet).map(|s| format!("{}!{}", gridcraft_formula::quote_sheet(&s.name), at.a1())).unwrap_or_else(|| at.a1());
        notes.warnings.extend(unknown_function_warnings(&expr, wb, sheet, &name));
        let expr = wb.name_call_case(expr);
        check_arg_counts(&expr).map_err(|e| formula_problem(wb, sheet, at, input, &e.to_string()))?;
        let mut cell = Cell::formula(Formula::from_expr(expr));
        cell.style = style;
        // Formulas whose result is a date/time get a format from functions like TODAY().
        if wb.styles.get(style).num_fmt.as_str() == "General" {
            let f = cell.formula.as_ref().map(|f| f.text.to_ascii_uppercase()).unwrap_or_default();
            let auto = if f.starts_with("TODAY(")
                || f.starts_with("DATE(")
                || f.starts_with("EDATE(")
                || f.starts_with("EOMONTH(")
                || f.starts_with("WORKDAY(")
            {
                Some("m/d/yyyy")
            } else if f.starts_with("NOW(") {
                Some("m/d/yyyy h:mm")
            } else if f.starts_with("TIME(") {
                Some("h:mm AM/PM")
            } else {
                None
            };
            if let Some(code) = auto {
                cell.style = wb.styles.derive(style, |s| s.num_fmt = gridcraft_model::NumFmt::new(code));
            }
        }
        return Ok(Some(cell));
    }
    let parsed = gridcraft_core::parse::parse_input(input, wb.date_system);
    let mut style = style;
    if let Some(code) = parsed.format {
        let cur = wb.styles.get(style).num_fmt.as_str().to_string();
        if cur == "General" {
            style = wb.styles.derive(style, |s| s.num_fmt = gridcraft_model::NumFmt::new(code));
        }
    }
    // Wrap text automatically when the input has line breaks (Alt+Enter).
    if input.contains('\n') && !wb.styles.get(style).align.wrap {
        style = wb.styles.derive(style, |s| s.align.wrap = true);
    }
    Ok(Some(Cell { value: parsed.value, formula: None, style }))
}

/// Like Excel, a formula that calls a built-in function with too few or too many arguments is
/// refused when it's entered, rather than stored to show `#VALUE!`. Functions the registry doesn't
/// hold (special forms like LET, LAMBDA, OFFSET, INDIRECT, SUBTOTAL), defined LAMBDA names and
/// unknown functions are skipped.
fn check_arg_counts(expr: &gridcraft_formula::Expr) -> Result<()> {
    let mut bad = None;
    expr.walk(&mut |e| {
        if bad.is_none()
            && let gridcraft_formula::Expr::Call(name, args) = e
            && let Some(spec) = gridcraft_functions::lookup(name)
            && !spec.accepts(args.len())
        {
            let few = args.len() < spec.min_args;
            bad = Some(format!("{} has too {} arguments. Use {}", spec.name, if few { "few" } else { "many" }, spec.signature));
        }
    });
    match bad {
        Some(msg) => Err(EngineError::Other(msg)),
        None => Ok(()),
    }
}

fn cell_set(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let at = match cell_param_on(s, p, "cell", sheet)? {
        Some(c) => c,
        None => s.doc()?.selection.active,
    };
    // Both spellings take a string, number or boolean, as typed (#697).
    let input =
        any_param(p, "input").or_else(|| any_param(p, "value")).map(json_to_input).ok_or_else(|| bad("cell.set", "missing `input` (or `value`)"))?;
    let array = bool_param(p, "array").unwrap_or(false);
    let d = s.doc()?;
    if let Some(sh) = d.wb.sheet(sheet)
        && sh.is_protected()
        && d.wb.styles.get(sh.style_id(at)).protection.locked
        && let Some(m) = locked_cell_error(sh, at, &d.unlocked_ranges)
    {
        return Err(EngineError::Other(m));
    }
    let active_sheet = s.doc()?.wb.active_sheet;
    let mut notes = EntryNotes::default();
    edit(s, |cx| {
        if array {
            // Legacy Ctrl+Shift+Enter array formula over the selection, when the selection holds
            // the cell; a cell elsewhere (or on another sheet) gets a one-cell array.
            let selected = cx.sel.current();
            let range = if sheet == active_sheet && selected.contains(at) { selected } else { RangeRef::cell(at) };
            // A table header can't hold an array's value, and a table resizes under it.
            if !range.is_single() && cx.wb.sheet(sheet).is_some_and(|sh| sh.tables.iter().any(|t| t.range.intersects(&range))) {
                return Err(EngineError::Other("Multi-cell array formulas aren't allowed in tables.".into()));
            }
            let mut cell = input_to_cell_noted(&input, sheet, range.start, &mut cx.wb, &mut notes)?.unwrap_or_default();
            if let Some(f) = cell.formula.as_mut() {
                std::sync::Arc::make_mut(f).array = Some(range);
            }
            let sh = cx.sheet_mut(sheet)?;
            // The array takes the whole range: other cells in it lose their contents.
            // WHIQ (item 76): every cell of the range that holds something, read from the cells there are (it looked at the first
            // 1,000,000 places and left the rest's contents without a word)
            let held: Vec<(CellRef, gridcraft_model::StyleId)> = sh
                .cells
                .iter_range(range)
                .filter(|(c, x)| *c != range.start && (!x.value.is_empty() || x.formula.is_some()))
                .map(|(c, x)| (c, x.style))
                .collect();
            for (c, style) in held {
                sh.set_cell(c, Cell { style, ..Cell::default() });
            }
            sh.set_cell(range.start, cell);
            cx.touch(sheet, range.start);
            return Ok(Json::Null);
        }
        let cell = input_to_cell_noted(&input, sheet, at, &mut cx.wb, &mut notes)?;
        let sh = cx.sheet_mut(sheet)?;
        match cell {
            Some(c) => sh.set_cell(at, c),
            None => {
                sh.remove_cell(at);
            }
        }
        cx.touch(sheet, at);
        Ok(Json::Null)
    })?;
    let v = s.doc()?.wb.sheet(sheet).map(|sh| sh.value(at)).unwrap_or_default();
    let mut out = json!({"cell": at.a1(), "value": v.display()});
    // WHIQ: what the entry did to the formula.
    if let Some(c) = notes.corrected_to {
        out["corrected_to"] = json!(c);
    }
    if !notes.warnings.is_empty() {
        out["warnings"] = json!(notes.warnings);
    }
    Ok(out)
}

pub(crate) fn json_to_input(v: &Json) -> String {
    match v {
        Json::Null => String::new(),
        Json::Bool(b) => {
            if *b {
                "TRUE".into()
            } else {
                "FALSE".into()
            }
        }
        Json::Number(n) => n.to_string(),
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn range_set_values(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let start = target_range(s, p)?.start;
    let Some(rows) = any_param(p, "values").and_then(Json::as_array) else { return Err(bad("range.setValues", "missing `values` (array of rows)")) };
    if rows.len() > MAX_ROWS as usize {
        return Err(bad("range.setValues", "too many rows"));
    }
    let mut count = 0;
    let mut corrected: Vec<Json> = vec![];
    let mut warnings: Vec<String> = vec![];
    edit(s, |cx| {
        for (ri, row) in rows.iter().enumerate() {
            // WHIQ: a safe point for `cancel` (the runner restores the workbook).
            gridcraft_core::cancel::checkpoint();
            gridcraft_core::progress::step_in("writing cells", ri as u64, rows.len() as u64);
            // WHIQ (item 26, B2 / B3): a row that is not a list, a cell that is an object or a list, and cells past the sheet's edge
            // are refused (they were one cell, the text of the JSON, and dropped)
            let Some(cols) = row.as_array() else {
                return Err(bad(
                    "range.setValues",
                    format!("row {} of `values` is not a list of cells: each row is an array, e.g. [[1, 2], [3, 4]]", ri + 1),
                ));
            };
            for (ci, v) in cols.iter().enumerate() {
                let Some(at) = start.offset(ri as i64, ci as i64) else {
                    return Err(bad(
                        "range.setValues",
                        format!(
                            "the values run past the sheet's last column (XFD) or row (1,048,576): row {}, cell {} from {}",
                            ri + 1,
                            ci + 1,
                            start.a1()
                        ),
                    ));
                };
                if v.is_object() || v.is_array() {
                    return Err(bad(
                        "range.setValues",
                        format!(
                            "the value for {} is {}: a cell takes text, a number, true / false or null",
                            at.a1(),
                            if v.is_object() { "an object" } else { "a list" }
                        ),
                    ));
                }
                let input = json_to_input(v);
                let cell = match v {
                    Json::Number(n) => Some(Cell {
                        value: Value::number(n.as_f64().unwrap_or(0.0)),
                        formula: None,
                        style: cx.wb.sheet(sheet).map(|sh| sh.style_id(at)).unwrap_or_default(),
                    }),
                    Json::Bool(b) => {
                        Some(Cell { value: Value::Bool(*b), formula: None, style: cx.wb.sheet(sheet).map(|sh| sh.style_id(at)).unwrap_or_default() })
                    }
                    _ => {
                        let mut notes = EntryNotes::default();
                        let cell = input_to_cell_noted(&input, sheet, at, &mut cx.wb, &mut notes)?;
                        // (item 26, B4: every one is listed; a caller's answer-size and list rules cut long lists, saying so)
                        if let Some(c) = notes.corrected_to {
                            corrected.push(json!({"cell": at.a1(), "corrected_to": c}));
                        }
                        warnings.extend(notes.warnings);
                        cell
                    }
                };
                let sh = cx.sheet_mut(sheet)?;
                match cell {
                    Some(c) => sh.set_cell(at, c),
                    None => {
                        sh.remove_cell(at);
                    }
                }
                cx.touch(sheet, at);
                count += 1;
            }
        }
        Ok(())
    })?;
    let mut out = json!({"cells": count});
    // WHIQ: formulas the entry corrected, and functions nobody knows.
    if !corrected.is_empty() {
        out["corrected"] = json!(corrected);
    }
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

fn range_fill(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let ranges = target_ranges(s, p)?;
    let input = str_param(p, "input").unwrap_or("").to_string();
    let origin = s.doc()?.selection.active;
    // WHIQ (item 76): bounded by the memory budget, every area together, said in words before anything is filled (it was "range too
    // large" past 2,000,000 cells)
    crate::pressure::cells_fit_or(
        ranges.iter().map(|r| r.count()).sum(),
        &format!("filling {}", ranges.iter().map(|r| r.a1()).collect::<Vec<_>>().join(",")),
        "fill the rows that hold data, or fill in parts",
    )?;
    edit(s, |cx| {
        let base = input_to_cell(&input, sheet, origin, &mut cx.wb)?;
        for r in &ranges {
            for at in r.iter() {
                let mut cell = base.clone().unwrap_or_default();
                if let Some(f) = &cell.formula
                    && let Some(e) = f.expr()
                {
                    let shifted = gridcraft_formula::adjust::shift_relative(e, at.row as i64 - origin.row as i64, at.col as i64 - origin.col as i64);
                    cell.formula = Some(std::sync::Arc::new(Formula::from_expr(shifted)));
                }
                cell.style = cx.wb.sheet(sheet).and_then(|sh| sh.cell(at)).map(|c| c.style).unwrap_or(cell.style);
                cx.sheet_mut(sheet)?.set_cell(at, cell);
                cx.touch(sheet, at);
            }
        }
        Ok(Json::Null)
    })
}

// ---------------------------------------------------------------- selection

fn selection_set(s: &mut Session, p: &Json) -> Result<Json> {
    if any_param(p, "sheet").is_some() {
        let i = target_sheet(s, p)?;
        s.doc_mut()?.wb_switch_sheet(i);
    } else if let Some(r) = str_param(p, "range").or_else(|| str_param(p, "cell"))
        && let (Some(_), _) = split_sheet(r)
    {
        let i = target_sheet(s, p)?;
        s.doc_mut()?.wb_switch_sheet(i);
    }
    let ranges = target_ranges(s, p)?;
    let active = cell_param(s, p, "active")?;
    let d = s.doc_mut()?;
    let active = active.or_else(|| ranges.last().map(|r| r.start)).unwrap_or_default();
    let mut sel = crate::Selection { active, anchor: ranges.last().map(|r| r.start).unwrap_or(active), ranges };
    if let Some(sh) = d.wb.active() {
        sel.expand_merges(sh);
    }
    d.selection = sel;
    Ok(json!({"selection": d.selection.a1(), "active": d.selection.active.a1()}))
}

impl crate::DocState {
    /// Switches the active sheet, remembering each sheet's selection.
    pub fn wb_switch_sheet(&mut self, i: usize) {
        if i >= self.wb.sheets.len() || i == self.wb.active_sheet {
            return;
        }
        let cur = self.wb.active_sheet;
        if self.sheet_selections.len() < self.wb.sheets.len() {
            self.sheet_selections.resize(self.wb.sheets.len(), crate::Selection::default());
        }
        if let Some(slot) = self.sheet_selections.get_mut(cur) {
            *slot = self.selection.clone();
        }
        // The active sheet is view state: change it without making the workbook dirty.
        let dirty = self.is_dirty();
        let wb = std::sync::Arc::make_mut(&mut self.wb);
        wb.active_sheet = i;
        if !dirty {
            self.saved = self.wb.clone();
        }
        self.selection = self.sheet_selections.get(i).cloned().unwrap_or_default();
    }
}

fn selection_move(s: &mut Session, p: &Json) -> Result<Json> {
    let dr = any_param(p, "dr").and_then(Json::as_i64).unwrap_or(0);
    let dc = any_param(p, "dc").and_then(Json::as_i64).unwrap_or(0);
    let extend = bool_param(p, "extend").unwrap_or(false);
    let jmp = bool_param(p, "jump").unwrap_or(false);
    let d = s.doc_mut()?;
    let Some(sheet) = d.wb.active() else { return Err(EngineError::NoDocument) };
    let sel = &mut d.selection;
    // Extension moves the far corner, not the active cell.
    let from = if extend { sel.moving_end() } else { sel.active };
    // Skip hidden rows/columns and step over merged areas.
    let mut to = if jmp {
        jump(sheet, from, dr.signum(), dc.signum())
    } else {
        let mut t = from.offset_clamped(dr, dc);
        // WHIQ (item 76): every hidden row or column is stepped over, to the sheet's edge (it stopped on a hidden one after 100,000)
        while sheet.is_row_hidden(t.row) || sheet.is_col_hidden(t.col) {
            let n = t.offset_clamped(dr.signum(), dc.signum());
            if n == t {
                break;
            }
            t = n;
        }
        if !extend && let Some(m) = sheet.merge_at(from) {
            // Leaving a merged cell moves from its edge.
            if dr > 0 {
                t = CellRef::new(m.end.offset_clamped(dr, 0).row, from.col);
            } else if dc > 0 {
                t = CellRef::new(from.row, m.end.offset_clamped(0, dc).col);
            }
        }
        t
    };
    if let Some(m) = sheet.merge_at(to)
        && !extend
    {
        to = m.start;
    }
    if extend {
        sel.extend_to(to);
        sel.expand_merges(sheet);
    } else {
        *sel = crate::Selection::at(to);
        if let Some(m) = sheet.merge_at(to) {
            sel.ranges = vec![m];
        }
    }
    Ok(json!({"selection": sel.a1(), "active": sel.active.a1()}))
}

fn selection_next(s: &mut Session, p: &Json) -> Result<Json> {
    let fwd = bool_param(p, "forward").unwrap_or(true);
    let by_row = bool_param(p, "byRow").unwrap_or(false);
    let d = s.doc_mut()?;
    d.selection.cycle(fwd, by_row);
    Ok(json!({"active": d.selection.active.a1()}))
}

fn select_all(s: &mut Session, _: &Json) -> Result<Json> {
    let d = s.doc_mut()?;
    let Some(sheet) = d.wb.active() else { return Err(EngineError::NoDocument) };
    let region = current_region(sheet, d.selection.active);
    let all = RangeRef::all();
    let r = if region.is_single() || d.selection.current() == region { all } else { region };
    let active = d.selection.active;
    d.selection = crate::Selection { active, anchor: r.start, ranges: vec![r] };
    Ok(json!({"selection": d.selection.a1()}))
}

fn select_region(s: &mut Session, _: &Json) -> Result<Json> {
    let d = s.doc_mut()?;
    let Some(sheet) = d.wb.active() else { return Err(EngineError::NoDocument) };
    let r = current_region(sheet, d.selection.active);
    let active = d.selection.active;
    d.selection = crate::Selection { active, anchor: r.start, ranges: vec![r] };
    Ok(json!({"selection": d.selection.a1()}))
}

fn select_row(s: &mut Session, _: &Json) -> Result<Json> {
    let d = s.doc_mut()?;
    let r = d.selection.current();
    let active = d.selection.active;
    d.selection = crate::Selection { active, anchor: CellRef::new(r.start.row, 0), ranges: vec![RangeRef::rows(r.start.row, r.end.row)] };
    Ok(json!({"selection": d.selection.a1()}))
}

fn select_col(s: &mut Session, _: &Json) -> Result<Json> {
    let d = s.doc_mut()?;
    let r = d.selection.current();
    let active = d.selection.active;
    d.selection = crate::Selection { active, anchor: CellRef::new(0, r.start.col), ranges: vec![RangeRef::cols(r.start.col, r.end.col)] };
    Ok(json!({"selection": d.selection.a1()}))
}

pub(super) fn go_to(s: &mut Session, p: &Json) -> Result<Json> {
    let Some(reference) = str_param(p, "reference").or_else(|| str_param(p, "range")) else { return Err(bad("edit.goTo", "missing `reference`")) };
    // A defined name or table?
    let d = s.doc()?;
    let resolved = if RangeRef::parse(split_sheet(reference).1).is_none() {
        let sheet = d.wb.active_sheet;
        if let Some(n) = d.wb.name(reference, sheet) {
            n.formula.clone()
        } else if let Some((si, ti)) = d.wb.table(reference) {
            // As in Excel, a table's name stands for its data, without the header and totals rows.
            let t = d.wb.sheet(si).and_then(|sh| sh.tables.get(ti)).map(|t| t.data_range().unwrap_or(t.range).a1()).unwrap_or_default();
            format!("'{}'!{}", d.wb.sheet(si).map(|s| s.name.clone()).unwrap_or_default(), t)
        } else {
            return Err(EngineError::Other("Reference isn't valid.".into()));
        }
    } else {
        reference.to_string()
    };
    let resolved = resolved.replace('$', "");
    selection_set(s, &json!({"range": resolved}))
}

fn go_to_special(s: &mut Session, p: &Json) -> Result<Json> {
    const CMD: &str = "edit.goToSpecial";
    let kind = str_param(p, "kind").unwrap_or("blanks");
    let d = s.doc()?;
    let Some(sheet) = d.wb.active() else { return Err(EngineError::NoDocument) };
    if kind == "lastCell" {
        let c = sheet.used_range().map(|r| r.end).unwrap_or_default();
        return selection_set(s, &json!({"cell": c.a1()}));
    }
    if kind == "currentRegion" {
        return select_region(s, &json!({}));
    }
    // WHIQ (item 76): any scope (it was "range too large" past 4,000,000 cells), as Excel: one cell selected looks at the whole sheet,
    // a selection at each of its areas. The kinds that need a value look at what is held within the used range (a whole sheet costs
    // what it holds); notes, rules and visible cells are found as ranges, empty cells included. What is selected is bounded by the
    // memory it takes and said in words.
    let single = d.selection.is_single_cell();
    let whole = RangeRef::new(CellRef::new(0, 0), CellRef::new(gridcraft_core::MAX_ROWS - 1, gridcraft_core::MAX_COLS - 1));
    // the areas without their overlaps, so a cell in two of them is found and counted once
    let mut areas: Vec<RangeRef> = Vec::new();
    for a in if single { vec![whole] } else { d.selection.ranges.clone() } {
        add_disjoint(&mut areas, a);
    }
    let used = sheet.used_range();
    let held_areas: Vec<RangeRef> = areas.iter().filter_map(|a| used.and_then(|u| u.intersection(a))).collect();
    let mut hits: Vec<CellRef> = Vec::new();
    let mut found: Vec<RangeRef> = Vec::new();
    // a hit is held as a cell position (or, for notes, rules and visible cells, as an area) until the selection is made: 16 bytes
    // each, within what a command may take
    let room = crate::pressure::room_bytes();
    let most = room / 16;
    let what = match kind {
        "blanks" => "the blank cells".to_string(),
        "visible" => "the visible cells".to_string(),
        "comments" | "notes" => "the cells with notes".to_string(),
        "conditionalFormats" => "the cells with conditional formats".to_string(),
        "dataValidation" => "the cells with data validation".to_string(),
        k => format!("the cells with {k}"),
    };
    let full = |n: usize, unit: &str| -> Result<()> {
        if n as u64 > most {
            return Err(EngineError::Other(format!(
                "selecting {what} finds more than {} {unit}: each is held while the selection is made, 16 bytes a {}, and a command may \
take {} — half of what the open workbook's cells (about {}) leave free of this process's {} memory budget ({}). Nothing was selected: {}",
                crate::pressure::count(most),
                unit.trim_end_matches('s'),
                crate::pressure::mb(room),
                crate::pressure::mb(crate::pressure::held_bytes()),
                crate::pressure::mb(gridcraft_core::memory::budget()),
                gridcraft_core::memory::budget_source(),
                if most == 0 { crate::pressure::no_room() } else { "look in a smaller range".to_string() }
            )));
        }
        Ok(())
    };
    match kind {
        "constants" | "formulas" | "errors" | "numbers" | "text" => {
            for area in &held_areas {
                let spilled = sheet.spill.keys().filter(|c| area.contains(**c) && sheet.cell(**c).is_none()).copied();
                let held: Vec<CellRef> = sheet.cells.iter_range(*area).map(|(c, _)| c).chain(spilled).collect();
                for c in held {
                    let cell = sheet.cell(c);
                    let v = sheet.value(c);
                    let ok = match kind {
                        "constants" => cell.is_some_and(|x| x.formula.is_none() && !x.value.is_empty()),
                        "formulas" => cell.is_some_and(|x| x.formula.is_some()),
                        "errors" => v.is_error(),
                        "numbers" => v.is_number(),
                        _ => v.is_text(),
                    };
                    if ok {
                        hits.push(c);
                        full(hits.len(), "cells")?;
                    }
                }
            }
        }
        "blanks" => {
            for area in &held_areas {
                for c in area.iter() {
                    if c.col == area.start.col {
                        gridcraft_core::cancel::checkpoint();
                    }
                    if sheet.value(c).is_empty() {
                        hits.push(c);
                        full(hits.len(), "cells")?;
                    }
                }
            }
        }
        "comments" | "notes" => {
            hits.extend(sheet.comments.keys().filter(|c| areas.iter().any(|a| a.contains(**c))).copied());
            full(hits.len(), "cells")?;
        }
        "conditionalFormats" | "dataValidation" => {
            let rules: Vec<RangeRef> = if kind == "conditionalFormats" {
                sheet.cond_formats.iter().flat_map(|cf| cf.ranges.iter().copied()).collect()
            } else {
                sheet.validations.iter().flat_map(|dv| dv.ranges.iter().copied()).collect()
            };
            // each rule's ranges within each area, less what an earlier rule already found (two rules on one cell: one cell)
            for r in rules {
                gridcraft_core::cancel::checkpoint();
                for a in &areas {
                    if let Some(x) = r.intersection(a) {
                        add_disjoint(&mut found, x);
                        full(found.len(), "areas")?;
                    }
                }
            }
        }
        "visible" => {
            // the runs of visible rows and of visible columns in each area, crossed: ranges, not cells (one cell selected: the used range)
            let scopes: Vec<RangeRef> = if single { used.into_iter().collect() } else { areas.clone() };
            for a in &scopes {
                let runs = |lo: u32, hi: u32, hidden: &dyn Fn(u32) -> bool| -> Vec<(u32, u32)> {
                    let mut out: Vec<(u32, u32)> = Vec::new();
                    for i in lo..=hi {
                        if hidden(i) {
                            continue;
                        }
                        match out.last_mut() {
                            Some(last) if last.1 + 1 == i => last.1 = i,
                            _ => out.push((i, i)),
                        }
                    }
                    out
                };
                let rows = runs(a.start.row, a.end.row, &|r| sheet.is_row_hidden(r));
                let cols = runs(a.start.col, a.end.col, &|c| sheet.is_col_hidden(c));
                for (r0, r1) in &rows {
                    for (c0, c1) in &cols {
                        found.push(RangeRef::new(CellRef::new(*r0, *c0), CellRef::new(*r1, *c1)));
                        full(found.len(), "areas")?;
                    }
                }
            }
        }
        _ => return Err(bad(CMD, format!("unknown kind `{kind}`"))),
    }
    // Row by row, as Excel lists them; a cell found twice once.
    hits.sort_unstable_by_key(|c| (c.row, c.col));
    hits.dedup();
    let mut ranges = coalesce(&hits);
    ranges.extend(found);
    if ranges.is_empty() {
        return Err(EngineError::Other("No cells were found.".into()));
    }
    let count: u64 = ranges.iter().map(|r| r.count()).sum();
    let first = ranges.iter().map(|r| r.start).min_by_key(|c| (c.row, c.col)).unwrap_or_default();
    let d = s.doc_mut()?;
    d.selection = crate::Selection { active: first, anchor: first, ranges };
    Ok(json!({"selection": d.selection.a1(), "count": count}))
}

/// `a` less `b`: up to four ranges (above, below, left and right of their overlap).
fn subtract(a: RangeRef, b: RangeRef) -> Vec<RangeRef> {
    let Some(i) = a.intersection(&b) else { return vec![a] };
    let mut out = Vec::new();
    if i.start.row > a.start.row {
        out.push(RangeRef::new(a.start, CellRef::new(i.start.row - 1, a.end.col)));
    }
    if i.end.row < a.end.row {
        out.push(RangeRef::new(CellRef::new(i.end.row + 1, a.start.col), a.end));
    }
    if i.start.col > a.start.col {
        out.push(RangeRef::new(CellRef::new(i.start.row, a.start.col), CellRef::new(i.end.row, i.start.col - 1)));
    }
    if i.end.col < a.end.col {
        out.push(RangeRef::new(CellRef::new(i.start.row, i.end.col + 1), CellRef::new(i.end.row, a.end.col)));
    }
    out
}

/// Add `r` to `out` without what `out` already covers, so the ranges stay disjoint (their cell counts add up to the cells covered).
fn add_disjoint(out: &mut Vec<RangeRef>, r: RangeRef) {
    let mut pieces = vec![r];
    for e in out.iter() {
        pieces = pieces.into_iter().flat_map(|p| subtract(p, *e)).collect();
        if pieces.is_empty() {
            return;
        }
    }
    out.extend(pieces);
}

/// Merges cells into vertical runs per column (a compact multi-area selection).
fn coalesce(cells: &[CellRef]) -> Vec<RangeRef> {
    let mut sorted = cells.to_vec();
    sorted.sort_by_key(|c| (c.col, c.row));
    let mut out: Vec<RangeRef> = Vec::new();
    for c in sorted {
        if let Some(last) = out.last_mut()
            && last.start.col == c.col
            && last.end.col == c.col
            && last.end.row + 1 == c.row
        {
            last.end.row = c.row;
            continue;
        }
        out.push(RangeRef::cell(c));
    }
    // WHIQ (item 76): every area found (the selection kept its first 2,000 and the answer counted them all)
    out
}

// ---------------------------------------------------------------- history

// WHIQ (item 26, B25): `steps` is 1 or more (0 was 1), and the answer says how many were undone or redone when fewer were there.
fn history_steps(p: &Json, cmd: &str) -> Result<u32> {
    match u32_param(p, "steps") {
        None => Ok(1),
        Some(n) if n >= 1 => Ok(n),
        Some(n) => Err(bad(cmd, format!("`steps` is 1 or more (got {n})"))),
    }
}

fn undo(s: &mut Session, p: &Json) -> Result<Json> {
    let steps = history_steps(p, "edit.undo")?;
    let d = s.doc_mut()?;
    let mut label = String::new();
    let now = d.wb.clone();
    let mut done = 0u32;
    for _ in 0..steps {
        let Some(e) = d.undo.pop() else { break };
        done += 1;
        let cur = crate::HistoryEntry { label: e.label.clone(), wb: d.wb.clone(), selection: d.selection.clone() };
        d.redo.push(cur);
        label = e.label.clone();
        d.wb = e.wb;
        d.selection = e.selection;
    }
    super::extra::keep_watch_list(&now, &mut d.wb);
    d.calc.rebuild(&d.wb);
    d.revision += 1;
    let mut out = json!({"undone": label, "steps": done});
    if done < steps {
        out["note"] = json!(format!("{done} of the {steps} steps asked were undone: the history holds no more (it keeps the last 100)"));
    }
    Ok(out)
}

fn redo(s: &mut Session, p: &Json) -> Result<Json> {
    let steps = history_steps(p, "edit.redo")?;
    let d = s.doc_mut()?;
    let mut label = String::new();
    let now = d.wb.clone();
    let mut done = 0u32;
    for _ in 0..steps {
        let Some(e) = d.redo.pop() else { break };
        done += 1;
        let cur = crate::HistoryEntry { label: e.label.clone(), wb: d.wb.clone(), selection: d.selection.clone() };
        d.undo.push(cur);
        label = e.label.clone();
        d.wb = e.wb;
        d.selection = e.selection;
    }
    super::extra::keep_watch_list(&now, &mut d.wb);
    d.calc.rebuild(&d.wb);
    d.revision += 1;
    let mut out = json!({"redone": label, "steps": done});
    if done < steps {
        out["note"] = json!(format!("{done} of the {steps} steps asked were redone: there was no more to redo"));
    }
    Ok(out)
}

// ---------------------------------------------------------------- clipboard

fn copy_impl(s: &mut Session, p: &Json, cut: bool) -> Result<Json> {
    let multiple = || EngineError::Other("This action won't work on multiple selections.".into());
    let sheet = target_sheet(s, p)?;
    let ranges = target_ranges(s, p)?;
    if ranges.len() > 1 && cut {
        return Err(multiple());
    }
    // The selection as made (untrimmed), for Insert Copied Cells.
    let selected = ranges.first().copied().unwrap_or_default();
    let d = s.doc()?;
    let Some(sh) = d.wb.sheet(sheet) else { return Err(EngineError::NoDocument) };
    let trim = |range: RangeRef| {
        if range.is_full_cols() || range.is_full_rows() {
            let used = sh.used_range().unwrap_or(RangeRef::cell(range.start));
            range.intersection(&used.union(&RangeRef::cell(range.start))).unwrap_or(range)
        } else {
            range
        }
    };
    let (wb, range, areas) = if ranges.len() > 1 {
        let areas: Vec<RangeRef> = ranges.iter().map(|r| trim(*r)).collect();
        let (wb, block) = slide_together(&d.wb, sheet, &areas).ok_or_else(multiple)?;
        (std::sync::Arc::new(wb), block, areas)
    } else {
        (d.wb.clone(), trim(ranges.first().copied().unwrap_or_default()), Vec::new())
    };
    // WHIQ (item 68): a copy is bounded by this process's memory budget, refused in words past it (over 2,000,000 cells it was cut
    // to the first 2,000 rows by 1,000 columns without a word); each cell takes at least one character of the text
    let budget = crate::display::clipboard_budget();
    if range.count() > budget as u64 {
        return Err(EngineError::Other(format!(
            "copying {} ({} cells) would take more than this process's {} MB memory budget (--max-memory-mb), so nothing was copied: copy the cells that hold data{}, or write the range to a file with file.exportCsv {{range}} (streamed)",
            range.a1(),
            range.count(),
            budget >> 20,
            sh.used_range().map(|u| format!(" (the sheet's used range is {})", u.a1())).unwrap_or_default()
        )));
    }
    let text = crate::display::range_text(&wb, sheet, range);
    // The HTML rendering is for the host clipboard (UI), so agents and scripts get it only when they ask for it.
    let html = if any_param(p, "html").and_then(Json::as_bool) == Some(true) { crate::io::range_html(&wb, sheet, range, &text) } else { None };
    let clip = Clipboard { wb, sheet, range, cut, doc_uid: d.uid, text: text.clone(), areas, selected };
    s.clipboard = Some(clip);
    let mut result = json!({"range": range.a1(), "text": text});
    let asked = any_param(p, "html").and_then(Json::as_bool) == Some(true);
    if let Some(html) = html {
        result["html"] = Json::String(html);
    } else if asked {
        // WHIQ (item 68): the HTML left out of a large copy is said (it was simply missing), with the way to carry the formatting
        result["note"] = json!(format!(
            "the HTML of {} would be larger than this process's {} MB memory budget (--max-memory-mb), so it was not made; `text` holds the cells",
            range.a1(),
            crate::display::clipboard_budget() >> 20
        ));
    }
    Ok(result)
}

/// Excel copies a multi-area selection only when the areas line up: all cover the same rows (they
/// slide together side by side, left to right) or all cover the same columns (stacked, top to
/// bottom), without overlapping. Returns a copy of the workbook whose sheet holds the areas packed
/// into one block at the first area's place, and that block. Formulas travel as their values, as
/// in Excel. `None` when the areas don't line up.
fn slide_together(wb: &gridcraft_model::Workbook, sheet: usize, areas: &[RangeRef]) -> Option<(gridcraft_model::Workbook, RangeRef)> {
    let first = *areas.first()?;
    let across = areas.iter().all(|a| a.start.row == first.start.row && a.end.row == first.end.row);
    let down = areas.iter().all(|a| a.start.col == first.start.col && a.end.col == first.end.col);
    let mut sorted = areas.to_vec();
    if across {
        sorted.sort_by_key(|a| a.start.col);
    } else if down {
        sorted.sort_by_key(|a| a.start.row);
    } else {
        return None;
    }
    if sorted.windows(2).any(|w| matches!(w, [a, b] if a.intersects(b))) {
        return None;
    }
    let anchor = sorted.first()?.start;
    let (h, w) = if across {
        (first.height(), sorted.iter().map(RangeRef::width).fold(0u32, u32::saturating_add))
    } else {
        (sorted.iter().map(RangeRef::height).fold(0u32, u32::saturating_add), first.width())
    };
    let block = RangeRef::new(anchor, anchor.offset(i64::from(h) - 1, i64::from(w) - 1)?);
    let src = wb.sheet(sheet)?;
    let mut out = wb.clone();
    let dst = out.sheet_mut(sheet)?;
    dst.take_cells(block);
    dst.spill.retain(|c, _| !block.contains(*c));
    dst.spill_ranges.retain(|c, _| !block.contains(*c));
    dst.comments.retain(|c, _| !block.contains(*c));
    dst.merges.retain(|m| !m.intersects(&block));
    if across {
        dst.cols.retain(|c, _| !(block.start.col..=block.end.col).contains(c));
    } else {
        dst.rows.retain(|r, _| !(block.start.row..=block.end.row).contains(r));
    }
    let mut next = if across { anchor.col } else { anchor.row };
    for a in &sorted {
        let (dr, dc) = if across { (0, i64::from(next) - i64::from(a.start.col)) } else { (i64::from(next) - i64::from(a.start.row), 0) };
        let cells = src.cells.iter_range(*a).map(|(c, _)| c).chain(src.spill.keys().copied().filter(|c| a.contains(*c)));
        for c in cells {
            let Some(to) = c.offset(dr, dc) else { continue };
            let style = src.cell(c).map(|x| x.style).unwrap_or_default();
            dst.set_cell(to, Cell { value: src.value(c), formula: None, style });
            if let Some(picture) = src.cell_pictures.get(&c) {
                dst.cell_pictures.insert(to, picture.clone());
            }
        }
        for (c, comment) in src.comments.iter().filter(|(c, _)| a.contains(**c)) {
            if let Some(to) = c.offset(dr, dc) {
                dst.comments.insert(to, comment.clone());
            }
        }
        for m in src.merges.iter().filter(|m| a.contains_range(m)) {
            if let (Some(s), Some(e)) = (m.start.offset(dr, dc), m.end.offset(dr, dc)) {
                dst.merges.push(RangeRef::new(s, e));
            }
        }
        // Column widths (side by side) or row heights and hidden rows (stacked) follow their cells.
        if across {
            for (c, info) in src.cols.range(a.start.col..=a.end.col) {
                dst.cols.insert(next.saturating_add(c.saturating_sub(a.start.col)), *info);
            }
        } else {
            for (r, info) in src.rows.range(a.start.row..=a.end.row) {
                dst.rows.insert(next.saturating_add(r.saturating_sub(a.start.row)), *info);
            }
        }
        next = next.saturating_add(if across { a.width() } else { a.height() });
    }
    Some((out, block))
}

fn copy(s: &mut Session, p: &Json) -> Result<Json> {
    copy_impl(s, p, false)
}
fn cut(s: &mut Session, p: &Json) -> Result<Json> {
    copy_impl(s, p, true)
}
fn clear_clipboard(s: &mut Session, _: &Json) -> Result<Json> {
    s.clipboard = None;
    s.format_painter = None;
    ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    All,
    Formulas,
    Values,
    Formats,
    Comments,
    Validation,
    AllExceptBorders,
    ColumnWidths,
    FormulasAndNumberFormats,
    ValuesAndNumberFormats,
}

/// WHIQ (item 78): `path`, a file holding what would be on the clipboard (the engines share no clipboard, so a file carries it, as
/// DeckCraft's Paste takes it): a web page as its HTML, a tab-separated text file as its text. Returns the params with that
/// flavour in place of `path`, or `None` when no `path` was sent.
fn clipboard_file(p: &Json) -> Result<Option<Json>> {
    let Some(path) = str_param(p, "path") else { return Ok(None) };
    if str_param(p, "text").is_some() || str_param(p, "html").is_some() {
        return Err(bad("edit.paste", "send `path`, or `text` / `html`, not both: nothing was pasted"));
    }
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let web = matches!(ext.as_str(), "html" | "htm" | "xhtml");
    if !web && !matches!(ext.as_str(), "txt" | "tsv" | "text") {
        let instead = match ext.as_str() {
            "csv" => "a CSV file: bring it in with data.fromTextCsv {path} (a new sheet, as Excel's From Text/CSV), or open it",
            "xlsx" | "xlsm" | "xlsb" | "xls" | "xltx" | "xltm" | "ods" => {
                "a workbook: open it, copy the range there (edit.copy) and paste it here, both workbooks open at once"
            }
            "docx" | "docm" | "doc" | "dotx" | "odt" | "rtf" => {
                "a document: save it (or the part with the table) as a web page (.html) and paste that file"
            }
            "mht" | "mhtml" => "a web archive: save it as a web page (.html) and paste that file",
            "json" => "a JSON file: bring it in with data.getData {path} (an array of objects becomes a table on a new sheet)",
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "svg" | "emf" | "wmf" => "a picture: insert it with insert.picture {path}",
            _ => "not a web page or a text file",
        };
        return Err(bad(
            "edit.paste",
            format!(
                "`path` is a web page (.html) or a tab-separated text file (.txt, .tsv) holding what to paste; {path} is {instead}, so nothing was pasted"
            ),
        ));
    }
    // (read whole, so at most this process's memory budget, said in words past it)
    let budget = gridcraft_core::memory::budget();
    if let Some(len) = crate::io::file_len(path)?
        && len > budget
    {
        return Err(bad(
            "edit.paste",
            format!(
                "{path} is {} MB and is read whole into memory, past this process's {} MB memory budget (--max-memory-mb), so nothing was pasted: paste a smaller part of it",
                len >> 20,
                budget >> 20
            ),
        ));
    }
    // (review of item 78: decoded as the CSV reader decodes — a byte-order mark (UTF-8, UTF-16), else UTF-8, else the single-byte
    // code page its bytes show; it was read as UTF-8 only: Excel's "Unicode Text" pasted as NULs, a Windows-1252 £ or m² as �)
    let bytes = crate::io::read_file(path)?;
    let body = gridcraft_xlsx::decode_text(&bytes);
    let mut q = p.clone();
    if let Some(o) = q.as_object_mut() {
        o.remove("path");
        o.insert((if web { "html" } else { "text" }).into(), Json::String(body));
    }
    Ok(Some(q))
}

fn paste(s: &mut Session, p: &Json) -> Result<Json> {
    if let Some(q) = clipboard_file(p)? {
        return paste(s, &q);
    }
    // External text (from the system clipboard) when it differs from ours.
    if let Some(text) = str_param(p, "text")
        && s.clipboard.as_ref().is_none_or(|c| c.text.trim_end_matches(['\r', '\n']) != text.trim_end_matches(['\r', '\n']))
    {
        return paste_text(s, p, text);
    }
    // WHIQ (item 68): HTML alone (a web page, sent without its text) is pasted from its cells, as Excel pastes HTML (it went to our
    // own clipboard, or "Nothing to paste."); the whole page, its text and every table in order (owner, 2026-12-15)
    if str_param(p, "text").is_none()
        && let Some(html) = str_param(p, "html")
    {
        let rows = crate::clip_html::table_cells(html);
        if rows.is_empty() {
            return Err(bad(
                "edit.paste",
                if html.len() > crate::display::clipboard_budget() {
                    "the HTML is larger than this process's memory budget (--max-memory-mb), so it was not read; nothing was pasted"
                } else {
                    "the HTML holds no text and no table, so nothing was pasted"
                },
            ));
        }
        let field = |t: &str| if t.contains(['\t', '\n', '\r', '"']) { format!("\"{}\"", t.replace('"', "\"\"")) } else { t.to_string() };
        let text = rows.iter().map(|r| r.iter().map(|c| field(&c.text)).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n");
        return paste_text(s, p, &text);
    }
    if s.clipboard.is_none() {
        // (review of item 78: the refusal names the ways in)
        return Err(bad(
            "edit.paste",
            "Nothing to paste: the clipboard is empty. Copy cells first (edit.copy), or send `text` (tab-separated), `html`, or `path` (a web page or a tab-separated text file)",
        ));
    }
    paste_special(s, &json!({"what": "all", "at": any_param(p, "at").cloned().unwrap_or(Json::Null)}))
}

fn paste_text(s: &mut Session, p: &Json, text: &str) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let at = cell_param_on(s, p, "at", sheet)?.unwrap_or(s.doc()?.selection.current().start);
    let rows: Vec<Vec<String>> = parse_tsv(text);
    // The HTML flavour, when the host passed it: the number behind each cell's shown text, and (review of item 78) its merged
    // cells, merged again as Excel pastes them, when its table is the one pasted (as many rows)
    let table = str_param(p, "html").map(crate::clip_html::read_page).unwrap_or_default();
    let spans: Vec<RangeRef> = if table.rows.len() == rows.len() {
        table
            .spans
            .iter()
            .filter_map(|&(r, c, nr, nc)| {
                let a = at.offset(r as i64, c as i64)?;
                Some(RangeRef::new(a, a.offset_clamped(nr.min(rows.len() - r) as i64 - 1, nc as i64 - 1)))
            })
            .filter(|m| !m.is_single())
            .collect()
    } else {
        Vec::new()
    };
    let html = table.rows;
    let h = rows.len();
    let w = rows.iter().map(Vec::len).max().unwrap_or(0);
    edit(s, |cx| {
        for (ri, row) in rows.iter().enumerate() {
            for (ci, v) in row.iter().enumerate() {
                let Some(c) = at.offset(ri as i64, ci as i64) else { continue };
                // (item 26, 26.3.1: text too long for a cell is refused — the fallback below kept it whole)
                text_fits_cell(v, &cx.wb, sheet, c)?;
                let mut cell = input_to_cell(v, sheet, c, &mut cx.wb).unwrap_or_else(|_| Some(Cell::value(Value::text(v.as_str()))));
                if let Some(cl) = cell.as_mut() {
                    numeric_from_html(cl, v, html.get(ri).and_then(|r| r.get(ci)), &mut cx.wb);
                }
                let sh = cx.sheet_mut(sheet)?;
                match cell {
                    Some(cell) => sh.set_cell(c, cell),
                    None => {
                        sh.remove_cell(c);
                    }
                }
                cx.touch(sheet, c);
            }
        }
        if !spans.is_empty() {
            let sh = cx.sheet_mut(sheet)?;
            sh.merges.retain(|m| !spans.iter().any(|n| n.intersects(m)));
            sh.merges.extend(spans.iter().copied());
        }
        if h > 0 && w > 0 {
            let end = at.offset_clamped(h as i64 - 1, w as i64 - 1);
            *cx.sel = crate::Selection { active: at, anchor: at, ranges: vec![RangeRef::new(at, end)] };
        }
        Ok(())
    })?;
    let mut out = json!({"rows": h, "cols": w});
    if !spans.is_empty() {
        out["merged"] = json!(spans.iter().map(RangeRef::a1).collect::<Vec<_>>());
    }
    // WHIQ (item 68): HTML too large to read is said (the numbers it records were not taken, without a word)
    if str_param(p, "html").is_some_and(|t| t.len() > crate::display::clipboard_budget()) {
        out["note"] = json!(format!(
            "the clipboard's HTML is larger than this process's {} MB memory budget (--max-memory-mb), so the cells were read from the text alone",
            crate::display::clipboard_budget() >> 20
        ));
    }
    Ok(out)
}

/// A pasted cell that came out as text ("Rp10,000.00" isn't en-US input) becomes the number the
/// source recorded for it in its HTML, with a format that shows the same text when one can be
/// inferred and the cell has none. The HTML cell must show the same text as the tab-separated
/// field, so HTML that belongs to another copy (or a table laid out differently) changes nothing.
fn numeric_from_html(cell: &mut Cell, field: &str, html: Option<&crate::clip_html::HtmlCell>, wb: &mut gridcraft_model::Workbook) {
    let Some(hc) = html else { return };
    let Some(n) = hc.num else { return };
    if cell.formula.is_some() || !matches!(cell.value, Value::Text(_)) || wb.styles.get(cell.style).num_fmt.as_str() == "@" {
        return;
    }
    if crate::clip_html::normalized(&hc.text) != crate::clip_html::normalized(field) {
        return;
    }
    cell.value = Value::number(n);
    if wb.styles.get(cell.style).num_fmt.as_str() == "General"
        && let Some(code) = crate::clip_html::format_for(field, n)
    {
        cell.style = wb.styles.derive(cell.style, |s| s.num_fmt = gridcraft_model::NumFmt::new(&code));
    }
}

/// Tab-separated text with Excel-style quoting.
pub(crate) fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut at_start = true;
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if at_start => {
                quoted = true;
                at_start = false;
            }
            '\t' => {
                row.push(std::mem::take(&mut field));
                at_start = true;
            }
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                at_start = true;
            }
            _ => {
                field.push(c);
                at_start = false;
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

fn paste_special(s: &mut Session, p: &Json) -> Result<Json> {
    let Some(clip) = s.clipboard.clone() else {
        return Err(bad("edit.pasteSpecial", "Nothing to paste: the clipboard is empty; copy cells first (edit.copy or edit.cut)"));
    };
    let what = match str_param(p, "what").unwrap_or("all") {
        "all" => What::All,
        "formulas" => What::Formulas,
        "values" => What::Values,
        "formats" => What::Formats,
        "comments" | "notes" => What::Comments,
        "validation" => What::Validation,
        "allExceptBorders" => What::AllExceptBorders,
        "columnWidths" => What::ColumnWidths,
        "formulasAndNumberFormats" => What::FormulasAndNumberFormats,
        "valuesAndNumberFormats" => What::ValuesAndNumberFormats,
        other => return Err(bad("edit.pasteSpecial", format!("unknown `what`: {other}"))),
    };
    let op = str_param(p, "operation").unwrap_or("none").to_string();
    let skip_blanks = bool_param(p, "skipBlanks").unwrap_or(false);
    let transpose = bool_param(p, "transpose").unwrap_or(false);
    let link = bool_param(p, "link").unwrap_or(false);
    if link && !clip.areas.is_empty() {
        return Err(EngineError::Other("This action won't work on multiple selections.".into()));
    }
    let dest_sheet = target_sheet(s, p)?;
    let sel = s.doc()?.selection.current();
    let at = cell_param_on(s, p, "at", dest_sheet)?.unwrap_or(sel.start);
    let src = clip.range;
    let (h, w) = if transpose { (src.width(), src.height()) } else { (src.height(), src.width()) };
    // Tile the copy over a larger destination that is a multiple of its size.
    let tile = sel.height() % h == 0
        && sel.width() % w == 0
        && !sel.is_single()
        && cell_param_on(s, p, "at", dest_sheet)?.is_none()
        && !sel.is_full_cols()
        && !sel.is_full_rows();
    // WHIQ (item 76): a tiled paste over any selection the memory budget holds, refused in words past it (past 4,000,000 cells one
    // copy was pasted instead, without a word)
    if tile {
        crate::pressure::cells_fit_or(sel.count(), &format!("pasting the copy over {}", sel.a1()), "paste over a smaller range, or in parts")?;
    }
    let (tiles_r, tiles_c) = if tile { (sel.height() / h, sel.width() / w) } else { (1, 1) };
    let same_doc = s.doc()?.uid == clip.doc_uid;
    let cut_move = clip.cut && same_doc && what == What::All;
    let src_wb = clip.wb.clone();
    let Some(src_sheet) = src_wb.sheet(clip.sheet) else { return Err(EngineError::Other("The copied sheet no longer exists.".into())) };
    let src_sheet_name = src_sheet.name.clone();
    edit(s, |cx| {
        // Styles from another workbook must be re-interned.
        let mut style_map = std::collections::HashMap::new();
        let mut map_style = |id: StyleId, wb: &mut gridcraft_model::Workbook| -> StyleId {
            if same_doc {
                return id;
            }
            *style_map.entry(id).or_insert_with(|| wb.styles.intern(src_wb.styles.get(id).clone()))
        };
        let mut moved_formulas = Vec::new();
        let mut moved_pictures = std::collections::BTreeMap::new();
        if cut_move {
            // Remove the source first (contents and formats), and fix references to it.
            let source = cx.sheet_mut(clip.sheet)?;
            moved_pictures = source.cell_pictures.iter().filter(|(c, _)| src.contains(**c)).map(|(c, p)| (*c, p.clone())).collect();
            let taken = source.take_cells(src);
            for (c, _) in &taken {
                cx.touch(clip.sheet, *c);
            }
            moved_formulas = taken;
        }
        for tr in 0..tiles_r {
            for tc in 0..tiles_c {
                for r in 0..src.height() {
                    for c in 0..src.width() {
                        let sc = CellRef::new(src.start.row + r, src.start.col + c);
                        let (dr, dc) = if transpose { (c, r) } else { (r, c) };
                        let Some(dest) = at.offset((tr * h + dr) as i64, (tc * w + dc) as i64) else { continue };
                        let src_cell = if cut_move {
                            moved_formulas.iter().find(|(k, _)| *k == sc).map(|(_, v)| v.clone())
                        } else {
                            src_sheet.cell(sc).cloned()
                        };
                        let src_val = src_sheet.value(sc);
                        let src_picture = if cut_move { moved_pictures.get(&sc) } else { src_sheet.cell_pictures.get(&sc) }.cloned();
                        if skip_blanks && src_picture.is_none() && src_val.is_empty() && src_cell.as_ref().is_none_or(|x| x.formula.is_none()) {
                            continue;
                        }
                        let old = cx.wb.sheet(dest_sheet).and_then(|sh| sh.cell(dest)).cloned().unwrap_or_default();
                        let old_picture = cx.wb.sheet(dest_sheet).and_then(|sh| sh.cell_pictures.get(&dest)).cloned();
                        let mut new_picture = old_picture.clone();
                        let mut new = old.clone();
                        let shift = |cell: &Cell| -> Option<std::sync::Arc<Formula>> {
                            let f = cell.formula.as_ref()?;
                            let e = f.expr()?;
                            if cut_move {
                                // A moved formula still reads cells on its original sheet. Qualify
                                // those references before the workbook-wide move adjustment below.
                                let e = if dest_sheet != clip.sheet {
                                    e.map(&mut |x| match x {
                                        gridcraft_formula::Expr::Ref(mut r) if r.sheet == gridcraft_formula::SheetSel::Current => {
                                            r.sheet = gridcraft_formula::SheetSel::Named(src_sheet_name.clone());
                                            gridcraft_formula::Expr::Ref(r)
                                        }
                                        other => other,
                                    })
                                } else {
                                    e
                                };
                                let mut moved = Formula::from_expr(e);
                                // The array range moves with its formula.
                                let (dr, dc) = (dest.row as i64 - sc.row as i64, dest.col as i64 - sc.col as i64);
                                moved.array = f.array.and_then(|a| Some(RangeRef::new(a.start.offset(dr, dc)?, a.end.offset(dr, dc)?)));
                                return Some(std::sync::Arc::new(moved));
                            }
                            let moved =
                                gridcraft_formula::adjust::shift_relative(e, dest.row as i64 - sc.row as i64, dest.col as i64 - sc.col as i64);
                            Some(std::sync::Arc::new(Formula::from_expr(moved)))
                        };
                        if link {
                            let sheet_prefix = if dest_sheet == clip.sheet && same_doc {
                                String::new()
                            } else {
                                format!("{}!", gridcraft_formula::quote_sheet(&src_sheet_name))
                            };
                            new.formula = Some(std::sync::Arc::new(Formula::new(&format!("={sheet_prefix}{}", sc.a1()))));
                            new.value = Value::Empty;
                            new_picture = None;
                        } else {
                            let sc_cell = src_cell.clone().unwrap_or_default();
                            match what {
                                What::All | What::AllExceptBorders => {
                                    new_picture = src_picture.clone();
                                    new.formula = shift(&sc_cell);
                                    new.value = if new.formula.is_some() { Value::Empty } else { sc_cell.value.clone() };
                                    let st = map_style(sc_cell.style, &mut cx.wb);
                                    new.style = if what == What::AllExceptBorders {
                                        let borders = cx.wb.styles.get(old.style).borders;
                                        cx.wb.styles.derive(st, |s| s.borders = borders)
                                    } else {
                                        st
                                    };
                                }
                                What::Formulas | What::FormulasAndNumberFormats => {
                                    new_picture = src_picture.clone();
                                    new.formula = shift(&sc_cell);
                                    new.value = if new.formula.is_some() { Value::Empty } else { sc_cell.value.clone() };
                                    if what == What::FormulasAndNumberFormats {
                                        let nf = src_wb.styles.get(sc_cell.style).num_fmt.clone();
                                        new.style = cx.wb.styles.derive(old.style, |s| s.num_fmt = nf);
                                    }
                                }
                                What::Values | What::ValuesAndNumberFormats => {
                                    new_picture = src_picture.clone();
                                    new.formula = None;
                                    new.value = src_val.clone();
                                    if what == What::ValuesAndNumberFormats {
                                        let nf = src_wb.styles.get(sc_cell.style).num_fmt.clone();
                                        new.style = cx.wb.styles.derive(old.style, |s| s.num_fmt = nf);
                                    }
                                }
                                What::Formats => new.style = map_style(sc_cell.style, &mut cx.wb),
                                What::Comments | What::Validation | What::ColumnWidths => {}
                            }
                            // Operations combine numbers with what is already there.
                            if op != "none"
                                && matches!(what, What::All | What::Values | What::ValuesAndNumberFormats | What::Formulas)
                                && new.formula.is_none()
                            {
                                if old_picture.is_some() || new_picture.is_some() {
                                    new_picture = None;
                                    new.value = Value::Error(gridcraft_core::CellError::Value);
                                }
                                let a = old.value.clone();
                                let b = new.value.clone();
                                // Numbers stored as text take part (multiplying by 1 turns them into
                                // numbers); other text and errors stay as they are.
                                if let (Ok(x), Ok(y)) = (a.to_number(), b.to_number())
                                    && (a.is_number() || a.is_empty() || a.is_text())
                                    && (b.is_number() || b.is_empty())
                                {
                                    new.value = match op.as_str() {
                                        "add" => Value::number(x + y),
                                        "subtract" => Value::number(x - y),
                                        "multiply" => Value::number(x * y),
                                        "divide" => {
                                            if y == 0.0 {
                                                Value::Error(gridcraft_core::CellError::Div0)
                                            } else {
                                                Value::number(x / y)
                                            }
                                        }
                                        _ => b.clone(),
                                    };
                                } else if (a.is_text() || a.is_error()) && (b.is_number() || b.is_empty()) {
                                    new.value = a;
                                }
                                // A formula already there is kept and combined with the pasted number.
                                if let Some(f) = &old.formula
                                    && let Ok(y) = b.to_number()
                                    && (b.is_number() || b.is_empty())
                                    && let Some(sym) = match op.as_str() {
                                        "add" => Some('+'),
                                        "subtract" => Some('-'),
                                        "multiply" => Some('*'),
                                        "divide" => Some('/'),
                                        _ => None,
                                    }
                                {
                                    let text = format!("=({}){sym}{}", f.text, gridcraft_core::number_to_text(y));
                                    new.formula = Some(std::sync::Arc::new(Formula::new(&text)));
                                    new.value = Value::Empty;
                                }
                            }
                        }
                        // The copied cell's validation rule replaces whatever rule the destination had.
                        if !link && matches!(what, What::All | What::AllExceptBorders | What::Validation) {
                            let rule = src_sheet.validations.iter().find(|dv| dv.ranges.iter().any(|r| r.contains(sc))).cloned();
                            let sh = cx.sheet_mut(dest_sheet)?;
                            super::data::remove_validation_cells(&mut sh.validations, &[RangeRef::new(dest, dest)]);
                            if let Some(mut dv) = rule {
                                // Relative references move with the rule, as pasted formulas do.
                                let first = dv.ranges.first().map_or(sc, |r| r.start);
                                dv.f1 = super::data::move_rule_formula(&dv.f1, first, dest);
                                dv.f2 = dv.f2.map(|f| super::data::move_rule_formula(&f, first, dest));
                                dv.ranges = vec![RangeRef::new(dest, dest)];
                                sh.validations.push(dv);
                            }
                        }
                        match what {
                            What::Comments => {
                                if let Some(cm) = src_sheet.comments.get(&sc).cloned() {
                                    cx.sheet_mut(dest_sheet)?.comments.insert(dest, cm);
                                }
                            }
                            What::ColumnWidths => {
                                if let Some(info) = src_sheet.cols.get(&sc.col).copied() {
                                    cx.sheet_mut(dest_sheet)?.cols.insert(dest.col, info);
                                }
                            }
                            What::All => {
                                if let Some(cm) = src_sheet.comments.get(&sc).cloned() {
                                    cx.sheet_mut(dest_sheet)?.comments.insert(dest, cm);
                                }
                                cx.sheet_mut(dest_sheet)?.set_cell(dest, new);
                            }
                            _ => cx.sheet_mut(dest_sheet)?.set_cell(dest, new),
                        }
                        if let Some(picture) = new_picture {
                            cx.sheet_mut(dest_sheet)?.cell_pictures.insert(dest, picture);
                        }
                        cx.touch(dest_sheet, dest);
                    }
                }
            }
        }
        // Merged areas inside the copied block travel with it.
        if matches!(what, What::All | What::Formats) && !transpose {
            let merges: Vec<RangeRef> = src_sheet.merges.iter().filter(|m| src.contains_range(m)).copied().collect();
            for m in merges {
                let dr = at.row as i64 - src.start.row as i64;
                let dc = at.col as i64 - src.start.col as i64;
                if let (Some(a), Some(b)) = (m.start.offset(dr, dc), m.end.offset(dr, dc)) {
                    let nm = RangeRef::new(a, b);
                    let sh = cx.sheet_mut(dest_sheet)?;
                    sh.merges.retain(|x| !x.intersects(&nm));
                    sh.merges.push(nm);
                }
            }
        }
        if cut_move {
            // References elsewhere to the moved block now point to its new place.
            let dest_name = cx.wb.sheet(dest_sheet).map(|s| s.name.clone()).unwrap_or_default();
            let e = if dest_sheet == clip.sheet {
                gridcraft_formula::adjust::Edit::Move { from: src, to_row: at.row, to_col: at.col }
            } else {
                gridcraft_formula::adjust::Edit::MoveToSheet { from: src, to_sheet: dest_name, to_row: at.row, to_col: at.col }
            };
            rewrite_all_formulas(&mut cx.wb, &src_sheet_name, &e);
            cx.structural = true;
        }
        let end = at.offset_clamped((tiles_r * h) as i64 - 1, (tiles_c * w) as i64 - 1);
        *cx.sel = crate::Selection { active: at, anchor: at, ranges: vec![RangeRef::new(at, end)] };
        Ok(())
    })?;
    if cut_move {
        s.clipboard = None;
    }
    Ok(json!({"pasted": s.doc()?.selection.a1()}))
}

/// Applies a reference adjustment to every cell formula and defined name in the workbook.
pub(crate) fn rewrite_all_formulas(wb: &mut gridcraft_model::Workbook, target: &str, e: &gridcraft_formula::adjust::Edit) {
    use gridcraft_formula::adjust::Edit;
    // Rows and columns inserted or deleted on the target sheet move its legacy array ranges too
    // (a cut moves its arrays itself).
    let moves_arrays = matches!(e, Edit::Insert { .. } | Edit::Delete { .. } | Edit::InsertCells { .. } | Edit::DeleteCells { .. });
    for si in 0..wb.sheets.len() {
        let host = wb.sheets.get(si).map(|s| s.name.clone()).unwrap_or_default();
        let keys: Vec<(CellRef, std::sync::Arc<Formula>)> =
            wb.sheets.get(si).map(|s| s.cells.iter().filter_map(|(c, cell)| cell.formula.clone().map(|f| (c, f))).collect()).unwrap_or_default();
        if keys.is_empty() {
            continue;
        }
        let on_target = moves_arrays && host.eq_ignore_ascii_case(target);
        let Some(sheet) = wb.sheet_mut(si) else { continue };
        for (c, f) in keys {
            let Some(expr) = f.expr() else { continue };
            let new = gridcraft_formula::adjust::adjust(expr, &host, target, e);
            let text = gridcraft_formula::print(&new);
            let array = match f.array {
                Some(a) if on_target => super::sheet::map_range(a, e),
                a => a,
            };
            if (text != f.text || array != f.array)
                && let Some(cell) = sheet.cells.get_mut(c)
            {
                let mut nf = Formula::from_expr(new);
                nf.array = array;
                cell.formula = Some(std::sync::Arc::new(nf));
            }
        }
    }
    for n in wb.names.iter_mut() {
        if let Ok(expr) = gridcraft_formula::parse(&n.formula) {
            // Names are workbook-level: unqualified refs don't occur; qualified ones adjust.
            let new = gridcraft_formula::adjust::adjust(expr, "\u{0}", target, e);
            n.formula = gridcraft_formula::print(&new);
        }
    }
}

// ---------------------------------------------------------------- clear

fn clear(s: &mut Session, p: &Json, what: &str) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let ranges = target_ranges(s, p)?;
    // Delete on checkboxes works in two passes (as in Excel): checked boxes are unchecked first,
    // and only when every box in the selection is unchecked are the boxes removed.
    let uncheck_only = what == "contents" && {
        let d = s.doc()?;
        d.wb.sheet(sheet).is_some_and(|sh| {
            ranges.iter().any(|r| {
                r.intersection(&sh.used_range().unwrap_or(RangeRef::cell(r.start))).is_some_and(|r| {
                    sh.cells.iter_range(r).any(|(c, x)| x.value == Value::Bool(true) && super::extra::is_checkbox_cell(&d.wb, sh, c))
                })
            })
        })
    };
    edit(s, |cx| {
        for r in &ranges {
            let r = match cx.wb.sheet(sheet).and_then(|sh| sh.used_range()) {
                Some(u) => match r.intersection(&u) {
                    Some(x) => x,
                    None => continue,
                },
                None => continue,
            };
            let cells: Vec<(CellRef, Cell)> =
                cx.wb.sheet(sheet).map(|sh| sh.cells.iter_range(r).map(|(c, x)| (c, x.clone())).collect()).unwrap_or_default();
            // Report every stored cell we touch, even beyond a million coordinates in a sparse
            // selection. Removed formula anchors must also reach calc so their spills disappear.
            cx.changed.extend(cells.iter().map(|(c, _)| (sheet, *c)));
            let mut cells = cells;
            if what == "contents" {
                for (_, cell) in cells.iter_mut() {
                    let checkbox = cx.wb.styles.get(cell.style).num_fmt.as_str() == "checkbox";
                    cell.formula = None;
                    if checkbox && uncheck_only {
                        cell.value = Value::Bool(false);
                    } else {
                        cell.value = Value::Empty;
                        if checkbox {
                            cell.style = cx.wb.styles.derive(cell.style, |st| st.num_fmt = gridcraft_model::NumFmt::new("General"));
                        }
                    }
                }
            }
            let sh = cx.sheet_mut(sheet)?;
            for (c, mut cell) in cells {
                match what {
                    "all" => {
                        sh.remove_cell(c);
                    }
                    "contents" => {
                        sh.set_cell(c, cell);
                    }
                    "formats" => {
                        cell.style = StyleId::DEFAULT;
                        sh.cells.set(c, cell);
                    }
                    _ => {}
                }
            }
            if matches!(what, "all" | "comments") {
                sh.comments.retain(|c, _| !r.contains(*c));
            }
            if matches!(what, "all" | "hyperlinks") {
                sh.hyperlinks.retain(|c, _| !r.contains(*c));
            }
            if matches!(what, "all" | "formats") {
                let mut unmerged = false;
                sh.merges.retain(|m| {
                    let keep = !r.contains_range(m);
                    unmerged |= !keep;
                    keep
                });
                if unmerged {
                    // An empty merge can block a spill without storing any cells in this range.
                    // As in Unmerge, retry blocked formula anchors that could reach the freed area.
                    let reach = RangeRef::new(CellRef::new(0, 0), r.end);
                    let blocked: Vec<_> = sh
                        .cells
                        .iter_range(reach)
                        .filter(|(_, cell)| cell.formula.is_some() && cell.value == Value::Error(gridcraft_core::CellError::Spill))
                        .map(|(c, _)| (sheet, c))
                        .collect();
                    cx.changed.extend(blocked);
                }
            }
        }
        Ok(Json::Null)
    })
}

// ---------------------------------------------------------------- fill

fn fill_dir(s: &mut Session, p: &Json, dr: i64, dc: i64) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let mut r = target_range(s, p)?;
    // Whole rows or columns fill only where the sheet has content (nothing on an empty sheet).
    if r.is_full_cols() || r.is_full_rows() {
        match s.doc()?.wb.sheet(sheet).and_then(|sh| sh.used_range()).and_then(|u| r.intersection(&u)) {
            Some(u) => r = u,
            None => return Ok(Json::Null),
        }
    }
    // WHIQ (item 76): bounded by the memory budget, said in words (it was "range too large" past 5,000,000 cells)
    crate::pressure::cells_fit_or(r.count(), &format!("filling {}", r.a1()), "fill the rows that hold data, or fill in parts")?;
    // With one row selected, Fill Down copies from the row above (Excel behaviour).
    if dr == 1 && r.height() == 1 {
        r.start.row = r.start.row.saturating_sub(1);
    }
    if dc == 1 && r.width() == 1 {
        r.start.col = r.start.col.saturating_sub(1);
    }
    let src = if dr == 1 {
        RangeRef::new(r.start, CellRef::new(r.start.row, r.end.col))
    } else if dr == -1 {
        RangeRef::new(CellRef::new(r.end.row, r.start.col), r.end)
    } else if dc == 1 {
        RangeRef::new(r.start, CellRef::new(r.end.row, r.start.col))
    } else {
        RangeRef::new(CellRef::new(r.start.row, r.end.col), r.end)
    };
    edit(s, |cx| {
        crate::fill::fill(cx, sheet, src, r, crate::fill::FillMode::Copy)?;
        Ok(Json::Null)
    })
}

fn auto_fill(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let src = str_param(p, "source").and_then(RangeRef::parse).map_or_else(|| target_range(s, p), Ok)?;
    let Some(target) = str_param(p, "target").and_then(RangeRef::parse) else { return Err(bad("edit.autoFill", "missing `target`")) };
    let mode = match str_param(p, "mode").unwrap_or("series") {
        "copy" => crate::fill::FillMode::Copy,
        "alternate" => crate::fill::FillMode::Alternate,
        "formats" => crate::fill::FillMode::Formats,
        "values" => crate::fill::FillMode::ValuesOnly,
        _ => crate::fill::FillMode::Series,
    };
    // WHIQ (item 76): bounded by the memory budget, said in words (it was "range too large" past 5,000,000 cells)
    crate::pressure::cells_fit_or(target.count().max(src.count()), &format!("filling {}", target.a1()), "fill a smaller range, or in parts")?;
    edit(s, |cx| {
        crate::fill::fill(cx, sheet, src, target, mode)?;
        *cx.sel = crate::Selection { active: src.start, anchor: src.start, ranges: vec![target.union(&src)] };
        Ok(Json::Null)
    })
}

fn fill_series(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let r = target_range(s, p)?;
    let rows = str_param(p, "direction").map(|d| d == "rows").unwrap_or(r.width() > r.height());
    let kind = str_param(p, "type").unwrap_or("linear").to_string();
    let step = f64_param(p, "step").unwrap_or(1.0);
    let stop = f64_param(p, "stop");
    let unit = str_param(p, "dateUnit").unwrap_or("day").to_string();
    edit(s, |cx| {
        crate::fill::series(cx, sheet, r, rows, &kind, step, stop, &unit)?;
        Ok(Json::Null)
    })
}

fn flash_fill(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let r = target_range(s, p)?;
    let n = edit(s, |cx| crate::fill::flash_fill(cx, sheet, r.start))?;
    if n == 0 {
        return Err(EngineError::Other(
            "We looked at all the data next to your selection and didn't see a pattern for filling in values for you.".into(),
        ));
    }
    Ok(json!({"filled": n}))
}

// ---------------------------------------------------------------- find & replace

fn matches(hay: &str, what: &str, case: bool, whole: bool) -> bool {
    let (h, w) = if case { (hay.to_string(), what.to_string()) } else { (hay.to_lowercase(), what.to_lowercase()) };
    let has_wild = w.contains(['*', '?']);
    if has_wild {
        let pat = if whole { w } else { format!("*{w}*") };
        return wildcard(&h, &pat);
    }
    if whole { h == w } else { h.contains(&w) }
}

/// `*`/`?` wildcard match with `~` escapes.
pub(crate) fn wildcard(text: &str, pat: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let mut p: Vec<(char, bool)> = Vec::new();
    let mut it = pat.chars();
    while let Some(c) = it.next() {
        if c == '~' {
            if let Some(n) = it.next() {
                p.push((n, true));
            }
        } else {
            p.push((c, false));
        }
    }
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == ('?', false) || (p[pi].0 == t[ti] && p[pi] != ('*', false))) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == ('*', false) {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == ('*', false) {
        pi += 1;
    }
    pi == p.len()
}

fn find(s: &mut Session, p: &Json) -> Result<Json> {
    let what = str_param(p, "what").unwrap_or("").to_string();
    if what.is_empty() {
        return Err(bad("edit.find", "missing `what`"));
    }
    let case = bool_param(p, "matchCase").unwrap_or(false);
    let whole = bool_param(p, "wholeCell").unwrap_or(false);
    let values = str_param(p, "lookIn") == Some("values");
    let by_cols = bool_param(p, "byColumns").unwrap_or(false);
    let all = bool_param(p, "all").unwrap_or(false);
    let workbook = str_param(p, "within") == Some("workbook");
    s.last_find = Some(p.clone());
    let d = s.doc()?;
    let sheets: Vec<usize> = if workbook { (0..d.wb.sheets.len()).collect() } else { vec![d.wb.active_sheet] };
    let mut hits: Vec<(usize, CellRef, String)> = Vec::new();
    for si in sheets {
        let Some(sh) = d.wb.sheet(si) else { continue };
        let mut cells: Vec<(CellRef, String)> = sh
            .cells
            .iter()
            .filter_map(|(c, cell)| {
                let text = if values || cell.formula.is_none() || crate::display::formula_hidden(&d.wb, sh, c) {
                    crate::display::cell_text(&d.wb, sh, c)
                } else {
                    cell.input_text()
                };
                matches(&text, &what, case, whole).then_some((c, text))
            })
            .collect();
        if by_cols {
            cells.sort_by_key(|(c, _)| (c.col, c.row));
        }
        hits.extend(cells.into_iter().map(|(c, t)| (si, c, t)));
    }
    if hits.is_empty() {
        return Err(EngineError::Other(format!("We couldn't find what you were looking for: {what}")));
    }
    if all {
        let list: Vec<Json> =
            hits.iter().map(|(si, c, t)| json!({"sheet": d.wb.sheet(*si).map(|s| s.name.clone()), "cell": c.a1(), "value": t})).collect();
        return Ok(json!({"count": list.len(), "results": list}));
    }
    // Next hit after the active cell.
    let cur = (d.wb.active_sheet, d.selection.active);
    let key = |si: usize, c: CellRef| if by_cols { (si, c.col, c.row) } else { (si, c.row, c.col) };
    let next = hits.iter().find(|(si, c, _)| key(*si, *c) > key(cur.0, cur.1)).or_else(|| hits.first()).cloned();
    let Some((si, c, t)) = next else { return Err(EngineError::Other("not found".into())) };
    let dd = s.doc_mut()?;
    dd.wb_switch_sheet(si);
    dd.selection = crate::Selection::at(c);
    Ok(json!({"cell": c.a1(), "sheet": si, "value": t, "count": hits.len()}))
}

fn replace(s: &mut Session, p: &Json) -> Result<Json> {
    let what = str_param(p, "what").unwrap_or("").to_string();
    let with = str_param(p, "with").unwrap_or("").to_string();
    if what.is_empty() {
        return Err(bad("edit.replace", "missing `what`"));
    }
    let case = bool_param(p, "matchCase").unwrap_or(false);
    let whole = bool_param(p, "wholeCell").unwrap_or(false);
    let all = bool_param(p, "all").unwrap_or(true);
    let workbook = str_param(p, "within") == Some("workbook");
    let active = s.doc()?.selection.active;
    let n = edit(s, |cx| {
        let sheets: Vec<usize> = if workbook { (0..cx.wb.sheets.len()).collect() } else { vec![cx.wb.active_sheet] };
        let mut n = 0;
        for si in sheets {
            let cells: Vec<(CellRef, String)> =
                cx.wb.sheet(si).map(|sh| sh.cells.iter().map(|(c, _)| (c, sh.input_text(c))).collect()).unwrap_or_default();
            for (c, text) in cells {
                if !all && c != active {
                    continue;
                }
                if !matches(&text, &what, case, whole) {
                    continue;
                }
                let new = if whole {
                    with.clone()
                } else if case {
                    text.replace(&what, &with)
                } else {
                    replace_ci(&text, &what, &with)
                };
                // (item 26, 26.3.1: a replacement that makes the text too long for a cell is refused, said as itself)
                if let Some(fact) = too_long_for_cell(&new, &cx.wb, si, c) {
                    return Err(bad("edit.replace", format!("replacing in {} makes it too long. {fact}. Nothing was replaced", c.a1())));
                }
                // WHIQ (item 26, B48): a replacement that makes a formula invalid is refused, as Excel refuses it (it was stored as text)
                let cell = input_to_cell(&new, si, c, &mut cx.wb).map_err(|e| {
                    bad("edit.replace", format!("replacing in {} makes `{new}`, which is not a valid formula ({e}); nothing was replaced", c.a1()))
                })?;
                let sh = cx.sheet_mut(si)?;
                match cell {
                    Some(cell) => sh.set_cell(c, cell),
                    None => {
                        sh.remove_cell(c);
                    }
                }
                cx.touch(si, c);
                n += 1;
            }
        }
        Ok(n)
    })?;
    Ok(json!({"replaced": n}))
}

fn replace_ci(text: &str, what: &str, with: &str) -> String {
    let lower = text.to_lowercase();
    let w = what.to_lowercase();
    if lower.len() != text.len() || w.is_empty() {
        return text.replace(what, with);
    }
    let mut out = String::new();
    let mut i = 0;
    while let Some(pos) = lower.get(i..).and_then(|s| s.find(&w)) {
        out.push_str(text.get(i..i + pos).unwrap_or(""));
        out.push_str(with);
        i += pos + w.len();
    }
    out.push_str(text.get(i..).unwrap_or(""));
    out
}

// ---------------------------------------------------------------- format painter

fn format_painter(s: &mut Session, p: &Json) -> Result<Json> {
    // WHIQ (item 78): the source may be named (`range`), the target may name its sheet, a target that is not a range is refused in
    // words (it was taken as a new pick-up, answering null), and both steps say what they did (each answered null)
    let sheet_named = |s: &Session, key: &str, t: &str| -> Result<(usize, RangeRef)> {
        let d = s.doc()?;
        let (name, body) = split_sheet(t.trim());
        let sheet = match name {
            Some(n) => d.wb.sheet_index(&n).ok_or_else(|| bad("edit.formatPainter", format!("no sheet named `{n}` (in `{key}`: `{t}`)")))?,
            None => d.wb.active_sheet,
        };
        let r = RangeRef::parse(body.trim()).ok_or_else(|| {
            bad("edit.formatPainter", format!("`{key}` is not a range: `{t}`; send cells like \"C3:D4\" (\"Sheet2!C3\" names their sheet)"))
        })?;
        Ok((sheet, r))
    };
    let sticky = bool_param(p, "sticky");
    let apply = match any_param(p, "apply") {
        None => None,
        Some(Json::String(t)) => Some(sheet_named(s, "apply", t)?),
        Some(v) => return Err(bad("edit.formatPainter", format!("`apply` is a range of cells like \"C3:D4\"; it was sent as {v}"))),
    };
    let source = match any_param(p, "range") {
        None => None,
        Some(Json::String(t)) => Some(sheet_named(s, "range", t)?),
        Some(v) => return Err(bad("edit.formatPainter", format!("`range` is a range of cells like \"A1:B2\"; it was sent as {v}"))),
    };
    // (review of item 78: a refused paste leaves the pick-up as it was before the call)
    let prior = s.format_painter.clone();
    if source.is_some() || apply.is_none() {
        let d = s.doc()?;
        let (sheet, src) = source.unwrap_or((d.wb.active_sheet, d.selection.current()));
        s.format_painter = Some((d.wb.clone(), sheet, src, sticky.unwrap_or(false)));
    }
    let Some((dest_sheet, dest)) = apply else {
        let (_, sheet, src, sticky) = s.format_painter.clone().ok_or(EngineError::NoDocument)?;
        let name = s.doc()?.wb.sheet(sheet).map(|sh| sh.name.clone()).unwrap_or_default();
        return Ok(json!({"picked_up": format!("{}!{}", gridcraft_formula::quote_sheet(&name), src.a1()), "sticky": sticky}));
    };
    let Some((wb, sheet, src, held)) = s.format_painter.clone() else {
        return Err(bad(
            "edit.formatPainter",
            "nothing was picked up, so nothing was pasted: send `range` (the cells whose formats to copy) with `apply`",
        ));
    };
    // `sticky` sent with a paste keeps the painter after it (true) or ends it (false), as clicking the painter again does
    let sticky = sticky.unwrap_or(held);
    let (h, w) = (src.height(), src.width());
    // A single cell takes the shape picked up, as a paste does; a shape that runs past the sheet's end is refused in words, as
    // Excel's paste refuses it (it was cut at the edge without a word, and whole columns picked up were painted shifted down)
    let dest = if dest.is_single() {
        let (end_row, end_col) = (u64::from(dest.start.row) + u64::from(h) - 1, u64::from(dest.start.col) + u64::from(w) - 1);
        if end_row >= u64::from(gridcraft_core::MAX_ROWS) || end_col >= u64::from(gridcraft_core::MAX_COLS) {
            s.format_painter = prior;
            return Err(bad(
                "edit.formatPainter",
                format!(
                    "the formats picked up ({}, {h} rows by {w} columns) do not fit from {}: the sheet ends at row 1,048,576 and column XFD. \
Apply them to the same shape higher up or further left{}",
                    src.a1(),
                    dest.start.a1(),
                    if src.is_full_cols() {
                        " — whole columns go on whole columns (e.g. \"D:E\")"
                    } else if src.is_full_rows() {
                        " — whole rows go on whole rows (e.g. \"5:6\")"
                    } else {
                        ""
                    }
                ),
            ));
        }
        RangeRef::new(dest.start, dest.start.offset_clamped(h as i64 - 1, w as i64 - 1))
    } else {
        dest
    };
    // WHIQ (item 76.3): whole columns (or whole rows) painted with formats that do not change down them — one row picked up, or whole
    // columns picked up — take them as the columns' own format, as Excel does, with no fixed limit: the line's format, and the cells
    // that must carry it themselves — those the line holds, those where a row (a column) has its own format (which would win over the
    // column's on an empty cell), and, from whole columns picked up, the source's own cells and formatted rows. Anything else is
    // painted cell by cell. Both are bounded by the memory budget and said in words (it was refused past 2,000,000 cells, a whole
    // column with it).
    let lines_cols = dest.is_full_cols() && (h == 1 || src.is_full_cols());
    let lines_rows = !lines_cols && dest.is_full_rows() && (w == 1 || src.is_full_rows());
    if !lines_cols
        && !lines_rows
        && let Err(e) = crate::pressure::cells_fit_or(
            dest.count(),
            &format!("painting the formats over {}", dest.a1()),
            "paint a smaller range, or pick up one row (or one column) to paint whole columns (or rows)",
        )
    {
        s.format_painter = prior;
        return Err(e);
    }
    let active = s.doc()?.wb.active_sheet;
    let same = std::sync::Arc::ptr_eq(&wb, &s.doc()?.wb) || s.doc()?.wb.styles == wb.styles;
    let painted = edit(s, |cx| {
        let Some(src_sheet) = wb.sheet(sheet) else { return Err(bad("edit.formatPainter", "the sheet the formats were picked up from is gone")) };
        if lines_cols || lines_rows {
            use std::collections::{BTreeSet, HashMap};
            let whole_src = if lines_cols { src.is_full_cols() } else { src.is_full_rows() };
            let (first, last, src_first, span) =
                if lines_cols { (dest.start.col, dest.end.col, src.start.col, w) } else { (dest.start.row, dest.end.row, src.start.row, h) };
            // (line, position along it) of a cell
            let split = |c: CellRef| if lines_cols { (c.col, c.row) } else { (c.row, c.col) };
            let cell_at = |line: u32, along: u32| if lines_cols { CellRef::new(along, line) } else { CellRef::new(line, along) };
            // What each side holds, read once (not once per line: a whole sheet painted visited every row 16,384 times)
            let held_by_line = |sh: &gridcraft_model::Sheet, r: RangeRef| {
                let mut m: HashMap<u32, Vec<u32>> = HashMap::new();
                for (c, _) in sh.cells.iter_range(r) {
                    let (l, a) = split(c);
                    m.entry(l).or_default().push(a);
                }
                m
            };
            let crossing_styled = |sh: &gridcraft_model::Sheet| -> Vec<u32> {
                if lines_cols {
                    sh.rows.iter().filter(|(_, i)| i.style.is_some()).map(|(r, _)| *r).collect()
                } else {
                    sh.cols.iter().filter(|(_, i)| i.style.is_some()).map(|(c, _)| *c).collect()
                }
            };
            let dest_sh = cx.wb.sheet(dest_sheet).ok_or(EngineError::NoDocument)?;
            let dest_held = held_by_line(dest_sh, dest);
            // The whole sheet painted: the crossing rows (columns) take the format as their own, as formatting the whole sheet does —
            // from the one row (column) picked up, or each from its own line when the whole sheet was picked up — not a cell per line.
            let whole_sheet = dest.is_full_rows() && dest.is_full_cols();
            // A row (column) takes one format: the shortcut holds only when what was picked up has one format along the crossing line
            // (one cell, or cells formatted alike); cells picked up with different formats are painted on the crossing cells.
            let one_format = whole_src || {
                let along = if lines_cols { src.start.row } else { src.start.col };
                let mut styles = (0..span).map(|k| src_sheet.style_id(cell_at(src_first + k, along)));
                let first_style = styles.next();
                styles.all(|st| Some(st) == first_style)
            };
            let mut crossing: BTreeSet<u32> = BTreeSet::new();
            if whole_sheet && one_format && (!whole_src || (src.is_full_rows() && src.is_full_cols())) {
                let lines: Vec<u32> =
                    crossing_styled(dest_sh).into_iter().chain(if whole_src { crossing_styled(src_sheet) } else { Vec::new() }).collect();
                for l in lines {
                    let st = if whole_src {
                        (if lines_cols { src_sheet.rows.get(&l) } else { src_sheet.cols.get(&l) }).and_then(|i| i.style)
                    } else {
                        Some(src_sheet.style_id(CellRef::new(src.start.row, src.start.col)))
                    };
                    let st = st.map(|st| if same { st } else { cx.wb.styles.intern(wb.styles.get(st).clone()) });
                    let sh = cx.sheet_mut(dest_sheet)?;
                    let map = if lines_cols { &mut sh.rows } else { &mut sh.cols };
                    match st {
                        Some(st) => map.entry(l).or_default().style = Some(st),
                        None => {
                            if let Some(i) = map.get_mut(&l) {
                                i.style = None;
                            }
                        }
                    }
                }
            } else {
                crossing.extend(crossing_styled(dest_sh));
                if whole_src {
                    crossing.extend(crossing_styled(src_sheet));
                }
            }
            let dest_sh = cx.wb.sheet(dest_sheet).ok_or(EngineError::NoDocument)?;
            let dest_held = if whole_sheet { held_by_line(dest_sh, dest) } else { dest_held };
            let src_held = if whole_src { held_by_line(src_sheet, src) } else { HashMap::new() };
            let most = crate::pressure::max_cells();
            let mut written: u64 = 0;
            for line in first..=last {
                let sl = src_first + (line - first) % span;
                // the source's format at a position along the line (one row picked up: that row's cell)
                let src_style = |along: u32| {
                    src_sheet.style_id(if whole_src {
                        cell_at(sl, along)
                    } else {
                        cell_at(sl, if lines_cols { src.start.row } else { src.start.col })
                    })
                };
                let intern =
                    |cx: &mut crate::cmd::Ctx, st: gridcraft_model::StyleId| if same { st } else { cx.wb.styles.intern(wb.styles.get(st).clone()) };
                let line_style = if whole_src {
                    (if lines_cols { src_sheet.cols.get(&sl) } else { src_sheet.rows.get(&sl) }).and_then(|i| i.style)
                } else {
                    Some(src_style(0))
                };
                let line_style = line_style.map(|st| intern(cx, st));
                let mut along: BTreeSet<u32> = crossing.clone();
                along.extend(dest_held.get(&line).into_iter().flatten().copied());
                along.extend(src_held.get(&sl).into_iter().flatten().copied());
                written = written.saturating_add(along.len() as u64);
                if written > most {
                    return Err(EngineError::Other(crate::pressure::past_cells(
                        &format!(
                            "painting the formats over {} writes more than {most} cells (the cells there, and where rows or columns have their own format)",
                            dest.a1()
                        ),
                        "paint fewer columns (or rows) at a time",
                    )));
                }
                let styles: Vec<(CellRef, gridcraft_model::StyleId)> = along.into_iter().map(|a| (cell_at(line, a), src_style(a))).collect();
                gridcraft_core::cancel::checkpoint();
                let sh = cx.sheet_mut(dest_sheet)?;
                let map = if lines_cols { &mut sh.cols } else { &mut sh.rows };
                match line_style {
                    Some(st) => map.entry(line).or_default().style = Some(st),
                    None => {
                        if let Some(i) = map.get_mut(&line) {
                            i.style = None;
                        }
                    }
                }
                for (c, st) in styles {
                    let st = intern(cx, st);
                    cx.sheet_mut(dest_sheet)?.set_style(c, st);
                    cx.touch(dest_sheet, c);
                }
            }
            if dest_sheet == active {
                *cx.sel = crate::Selection::range(dest);
            }
            return Ok(());
        }
        for c in dest.iter() {
            let sc = CellRef::new(src.start.row + (c.row - dest.start.row) % h, src.start.col + (c.col - dest.start.col) % w);
            let st = src_sheet.style_id(sc);
            let st = if same { st } else { cx.wb.styles.intern(wb.styles.get(st).clone()) };
            cx.sheet_mut(dest_sheet)?.set_style(c, st);
            cx.touch(dest_sheet, c);
        }
        if dest_sheet == active {
            *cx.sel = crate::Selection::range(dest);
        }
        Ok(())
    });
    if let Err(e) = painted {
        s.format_painter = prior;
        return Err(e);
    }
    if sticky {
        if let Some(p) = s.format_painter.as_mut() {
            p.3 = true;
        }
    } else {
        s.format_painter = None;
    }
    let d = s.doc()?;
    let named = |i: usize| d.wb.sheet(i).map(|sh| gridcraft_formula::quote_sheet(&sh.name)).unwrap_or_default();
    let from = wb.sheet(sheet).map(|sh| gridcraft_formula::quote_sheet(&sh.name)).unwrap_or_default();
    Ok(json!({"from": format!("{from}!{}", src.a1()), "applied": format!("{}!{}", named(dest_sheet), dest.a1()), "sticky": sticky}))
}

fn begin_edit(s: &mut Session, _: &Json) -> Result<Json> {
    s.ui_requests.push(crate::UiRequest::EditCell(None));
    ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_set_takes_numbers_for_input_and_value() {
        // #697: a JSON number for `input` used to clear the cell instead of entering it.
        let mut s = Session::new();
        s.new_workbook();
        s.execute("cell.set", json!({"cell": "A1", "input": 123.5})).unwrap();
        s.execute("cell.set", json!({"cell": "A2", "value": 77})).unwrap();
        s.execute("cell.set", json!({"cell": "A3", "input": true})).unwrap();
        s.execute("cell.set", json!({"cell": "A4", "input": "=A1+A2"})).unwrap();
        let get = |s: &mut Session, a: &str| s.execute("cell.get", json!({"cell": a})).unwrap();
        assert_eq!(get(&mut s, "A1")["value"], json!(123.5));
        assert_eq!(get(&mut s, "A2")["value"], json!(77.0));
        assert_eq!(get(&mut s, "A3")["value"], json!(true));
        assert_eq!(get(&mut s, "A4")["value"], json!(200.5));
        assert!(s.execute("cell.set", json!({"cell": "A5"})).is_err());
    }

    #[test]
    fn a_cell_takes_at_most_32767_characters_as_excel() {
        // WHIQ (item 26, 26.3.1): a longer write is refused in words and writes nothing; a cell that already holds more keeps it
        let mut s = Session::new();
        s.new_workbook();
        let get = |s: &mut Session, a: &str| s.execute("cell.get", json!({"cell": a})).unwrap();
        let len = |v: &Json| v["value"].as_str().map_or(0, |t| t.chars().count());
        s.execute("cell.set", json!({"cell": "A1", "input": "é".repeat(32_767)})).unwrap();
        assert_eq!(len(&get(&mut s, "A1")), 32_767, "32,767 characters (not bytes) fit");
        // UTF-16 units, as Excel counts them: an emoji is 2 (16,384 emoji are 32,768 units)
        let e = s.execute("cell.set", json!({"cell": "A3", "input": "😀".repeat(16_384)})).unwrap_err().to_string();
        assert!(e.contains("A3 is 32,768 characters long"), "{e}");
        s.execute("cell.set", json!({"cell": "A3", "input": "😀".repeat(16_383)})).unwrap();
        // a link's text and Flash Fill's values are held to it too
        let e = s.execute("insert.link", json!({"cell": "A4", "target": "https://example.com", "text": "l".repeat(40_000)})).unwrap_err().to_string();
        assert!(e.contains("A4 is 40,000 characters long"), "{e}");
        let e = s.execute("cell.set", json!({"cell": "A2", "input": "x".repeat(40_000)})).unwrap_err().to_string();
        assert!(e.contains("A2 is 40,000 characters long") && e.contains("at most 32,767") && e.contains("Nothing was written"), "{e}");
        assert_eq!(get(&mut s, "A2")["value"], Json::Null);
        // a text-formatted cell and a value list alike; the whole write is refused, its other cells too
        s.execute("range.setValues", json!({"range": "C1", "values": [["kept"]]})).unwrap();
        let e = s.execute("range.setValues", json!({"range": "C1", "values": [["new"], ["y".repeat(32_768)]]})).unwrap_err().to_string();
        assert!(e.contains("C2 is 32,768 characters long"), "{e}");
        assert_eq!(get(&mut s, "C1")["value"], json!("kept"));
        // a paste (the system clipboard's text) that holds one over-long cell
        let e = s.execute("edit.paste", json!({"text": format!("a\t{}", "z".repeat(33_000)), "at": "E1"})).unwrap_err().to_string();
        assert!(e.contains("F1 is 33,000 characters long"), "{e}");
        assert_eq!(get(&mut s, "E1")["value"], Json::Null);
        // a replacement that makes a cell too long
        s.execute("cell.set", json!({"cell": "G1", "input": "ab".repeat(10_000)})).unwrap();
        let e = s.execute("edit.replace", json!({"what": "a", "with": "aaa", "all": true})).unwrap_err().to_string();
        assert!(e.contains("replacing in G1 makes it too long") && e.contains("40,000 characters"), "{e}");
        assert_eq!(len(&get(&mut s, "G1")), 20_000);
        // a cell a file brought in longer than Excel holds is read whole, and Text to Columns refuses a part too long for a cell
        let long = format!("{},b", "w".repeat(40_000));
        std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().wb)
            .sheet_mut(0)
            .unwrap()
            .set_cell(CellRef::parse("H1").unwrap(), Cell::value(Value::text(long.as_str())));
        assert_eq!(len(&get(&mut s, "H1")), 40_002);
        let e = s.execute("data.textToColumns", json!({"range": "H1", "delimiters": [","], "destination": "I1"})).unwrap_err().to_string();
        assert!(e.contains("I1 is 40,000 characters long"), "{e}");
        assert_eq!(get(&mut s, "J1")["value"], Json::Null, "nothing of the split was written");
    }

    #[test]
    fn legacy_array_entry() {
        let mut s = Session::new();
        s.new_workbook();
        s.execute("range.setValues", json!({"range": "B2", "values": [[1], [2]]})).unwrap();
        s.execute("cell.set", json!({"cell": "C4", "input": "old"})).unwrap();
        s.execute("selection.set", json!({"range": "C2:C4"})).unwrap();
        s.execute("cell.set", json!({"cell": "C2", "input": "=B2:B3*2", "array": true})).unwrap();
        let get = |s: &mut Session, a: &str| s.execute("cell.get", json!({"cell": a})).unwrap();
        assert_eq!(get(&mut s, "C3")["value"], json!(4.0));
        // Past the result Excel shows #N/A; the old content of the range is replaced.
        assert_eq!(get(&mut s, "C4")["text"], "#N/A");
        let bar = s.doc().unwrap().wb.active().unwrap().cell(CellRef::parse("C2").unwrap()).map(|c| c.bar_text());
        assert_eq!(bar.as_deref(), Some("{=B2:B3*2}"));
    }

    #[test]
    fn an_array_entered_outside_the_selection_covers_only_its_cell() {
        // Found by the command-sequence fuzzer: the array took the selection's range even with
        // `cell` elsewhere (or on another sheet), so its formula sat outside its own range and the
        // selected cells were wiped.
        let mut s = Session::new();
        s.new_workbook();
        s.execute("cell.set", json!({"cell": "K20", "input": "keep"})).unwrap();
        s.execute("selection.set", json!({"range": "K20:K22"})).unwrap();
        s.execute("cell.set", json!({"cell": "H5", "input": "=1+1", "array": true})).unwrap();
        let sh = s.doc().unwrap().wb.active().unwrap();
        let f = sh.cell(CellRef::parse("H5").unwrap()).and_then(|c| c.formula.clone()).unwrap();
        assert_eq!(f.array, Some(RangeRef::parse("H5").unwrap()));
        assert_eq!(sh.value(CellRef::parse("K20").unwrap()), Value::text("keep"));
    }

    #[test]
    fn wildcards() {
        assert!(wildcard("hello", "h*o"));
        assert!(wildcard("hello", "h?llo"));
        assert!(!wildcard("hello", "h?lo"));
        assert!(wildcard("a*b", "a~*b"));
        assert!(!wildcard("axb", "a~*b"));
        assert!(wildcard("", "*"));
    }

    #[test]
    fn tsv() {
        assert_eq!(parse_tsv("a\tb\n1\t2\n"), vec![vec!["a", "b"], vec!["1", "2"]]);
        assert_eq!(parse_tsv("\"x\ty\"\tz"), vec![vec!["x\ty", "z"]]);
        assert_eq!(parse_tsv("\"he said \"\"hi\"\"\""), vec![vec!["he said \"hi\""]]);
    }

    #[test]
    fn paste_special_operations_keep_text_errors_and_formulas() {
        let mut s = Session::new();
        s.new_workbook();
        s.execute(
            "range.setValues",
            json!({"range": "A1", "values": [["'123", "Total", "=NA()", "=B3*2", 5], [1, null, null, null, null], [null, 4, null, null, null]]}),
        )
        .unwrap();
        let get = |s: &mut Session, a: &str| s.execute("cell.get", json!({"cell": a})).unwrap();
        assert_eq!(get(&mut s, "A1")["value"], "123");
        s.execute("edit.copy", json!({"range": "A2"})).unwrap();
        s.execute("selection.set", json!({"range": "A1:E1"})).unwrap();
        s.execute("edit.pasteSpecial", json!({"what": "values", "operation": "multiply"})).unwrap();
        assert_eq!(get(&mut s, "A1")["value"], json!(123.0));
        assert_eq!(get(&mut s, "B1")["value"], "Total");
        assert_eq!(get(&mut s, "C1")["value"]["error"], "#N/A");
        assert_eq!(get(&mut s, "D1")["formula"], "=(B3*2)*1");
        assert_eq!(get(&mut s, "D1")["value"], json!(8.0));
        assert_eq!(get(&mut s, "E1")["value"], json!(5.0));
    }

    #[test]
    fn replace_case_insensitive() {
        assert_eq!(replace_ci("Apple apple APPLE", "apple", "pear"), "pear pear pear");
    }
}
