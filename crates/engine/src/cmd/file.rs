//! File menu: new, open, save, close, export, properties, options.

use serde_json::{Value as Json, json};

use super::*;
use crate::DocState;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "file.new", "New Workbook", ["File"], Some("Cmd+N"), "{sample?: \"budget\"|\"sales\"|\"grades\"}", always, new_workbook),
        cmd!(noundo "file.open", "Open…", ["File"], Some("Cmd+O"), "{path} | {name, base64}, plus {password} for a password-protected workbook (xlsx, xlsm, xls import, xlsb and ods data import, csv, tsv, txt, json)", always, open),
        cmd!(noundo "file.save", "Save", ["File"], Some("Cmd+S"), "{path?} (xlsx by default; .csv/.tsv/.json/.html/.pdf by extension)", has_doc, save),
        cmd!(noundo "file.saveAs", "Save As…", ["File"], Some("Cmd+Shift+S"), "{path} (.xlsx, .csv, .tsv, .json, .html, or .pdf: a PDF of the active sheet)", has_doc, save_as),
        cmd!(query "file.saveBytes", "Encode Workbook", [], None, "{format?: xlsx|csv|tsv|json|html} → {base64}", has_doc, save_bytes),
        cmd!(noundo "file.close", "Close", ["File"], Some("Cmd+W"), "{force?: bool}", has_doc, close),
        cmd!(noundo "file.exportCsv", "Export as CSV", ["File", "Export"], None, "{path, sheet?, range?} (range: only those cells, e.g. \"A1:L500000\"; streamed, no size limit)", has_doc, |s, p| export(s, p, "csv")),
        cmd!(
            noundo "file.exportHtml",
            "Save as Web Page",
            ["File", "Export"],
            None,
            "{path, sheet?, range?: \"A1:G40\" (Excel's Selection: only those cells; default the sheet's used range)} — one table with the columns' widths and each cell's formatting, as Word's Insert Text from File and PowerPoint's Paste take it",
            has_doc,
            |s, p| export(s, p, "html")
        ),
        cmd!(
            "file.properties",
            "Properties",
            ["File"],
            None,
            "{title?, subject?, author?, company?, keywords?, description?, lastModifiedBy?}",
            has_doc,
            properties
        ),
        cmd!(
            query "file.options",
            "Options",
            ["File"],
            None,
            "{} → {calculation: {mode, iterative, maxIterations, maxChange}} for the active workbook (the interface opens File › Options; change settings with their own commands, e.g. formulas.calculationOptions, view.theme, app.language.set)",
            always,
            options
        ),
        cmd!(noundo "window.activate", "Switch Window", ["Window"], None, "{index}", has_doc, activate_window),
    ]
}

fn new_workbook(s: &mut Session, p: &Json) -> Result<Json> {
    let i = match str_param(p, "sample") {
        Some(name) => {
            let wb = crate::sample::build(name).ok_or_else(|| bad("file.new", format!("unknown sample `{name}`")))?;
            let title = crate::sample::title(name);
            s.add_document(DocState::new(wb, None, title))
        }
        None => s.new_workbook(),
    };
    Ok(json!({"index": i, "title": s.doc()?.display_title()}))
}

fn open(s: &mut Session, p: &Json) -> Result<Json> {
    // WHIQ (item 78): a relative path is the file's place in the read root, and the workbook keeps that place (it kept the path as
    // sent, and the answer named it under the process's working folder, where no such file is)
    let resolved = str_param(p, "path").map(|x| crate::file_access::resolve_relative(x, crate::file_access::Access::Read));
    let path_param = resolved.as_deref();
    // WHIQ: an .xlsx package is read straight from its file (never whole into memory; its
    // sheets stream from the zip). Everything else is read as bytes.
    #[cfg(not(target_arch = "wasm32"))]
    if str_param(p, "base64").is_none()
        && let Some(path) = path_param
        && !s.documents().iter().any(|d| d.path.as_deref() == Some(path))
        && let Some((wb, warnings)) = crate::io::open_xlsx_file(path)?
    {
        return adopt_opened(s, p, path.to_string(), wb, warnings, false, false, gridcraft_xlsx::Format::Xlsx);
    }
    let (name, bytes) = if let Some(b) = str_param(p, "base64") {
        (str_param(p, "name").unwrap_or("Book.xlsx").to_string(), crate::io::base64_decode(b).ok_or_else(|| bad("file.open", "invalid base64"))?)
    } else if let Some(path) = path_param {
        // Already open? Switch to it.
        if let Some(i) = s.documents().iter().position(|d| d.path.as_deref() == Some(path)) {
            s.set_active(i);
            return Ok(json!({"index": i, "alreadyOpen": true}));
        }
        (path.to_string(), crate::io::read_file(path)?)
    } else {
        s.ui_requests.push(crate::UiRequest::Dialog("open".into(), json!({})));
        return ok();
    };
    let sniffed = gridcraft_xlsx::sniff(&bytes);
    let encrypted = sniffed == gridcraft_xlsx::Format::Encrypted;
    let (wb, warnings) = crate::io::open_bytes_with_password(&name, &bytes, str_param(p, "password"))?;
    drop(bytes);
    let imported =
        matches!(crate::io::FileKind::from_path(&name), Some(crate::io::FileKind::Ods | crate::io::FileKind::Xlsb | crate::io::FileKind::Xls))
            || matches!(sniffed, gridcraft_xlsx::Format::Ods | gridcraft_xlsx::Format::Xlsb | gridcraft_xlsx::Format::Xls);
    adopt_opened(s, p, name, wb, warnings, imported, encrypted, sniffed)
}

/// The shared end of `file.open`: the read workbook becomes a document.
#[allow(clippy::too_many_arguments)]
fn adopt_opened(
    s: &mut Session,
    p: &Json,
    name: String,
    mut wb: gridcraft_model::Workbook,
    mut warnings: Vec<String>,
    imported: bool,
    encrypted: bool,
    sniffed: gridcraft_xlsx::Format,
) -> Result<Json> {
    // WHIQ (item 26, C10): a large workbook whose sheets stay on disk is not recalculated at open (its formulas show the values the
    // file stored); a smaller one is. The open says which.
    if wb.sheets.iter().any(|sh| !sh.cells.is_resident()) {
        warnings.push(
            "the workbook is large: its sheets stay on disk until used, and its formulas show the values the file stored (it was not recalculated at open); recalculate to compute them".to_string(),
        );
    }
    // WHIQ (point 133, review): a table with no data row (only its header, or its header and totals) — written so by another tool; Excel
    // will not open such a file — is read with one empty data row under its header when that row is free, and said; when the row is
    // taken it is left as read, and said with the way to give it one
    for sh in wb.sheets.iter_mut() {
        let sheet_name = sh.name.clone();
        let bare: Vec<(String, gridcraft_core::RangeRef, bool)> = sh
            .tables
            .iter()
            .filter(|t| t.header_row && t.range.height() == 1 + u32::from(t.totals_row))
            .map(|t| (t.name.clone(), t.range, t.totals_row))
            .collect();
        for (table, r, totals) in bare {
            let row = r.start.row + 1;
            if row >= gridcraft_core::MAX_ROWS {
                continue;
            }
            let slot = gridcraft_core::RangeRef::new(gridcraft_core::CellRef::new(row, r.start.col), gridcraft_core::CellRef::new(row, r.end.col));
            let free = !totals && slot.iter().all(|c| sh.value(c).is_empty()) && !sh.tables.iter().any(|o| o.name != table && o.range.intersects(&slot));
            if free && let Some(t) = std::sync::Arc::make_mut(sh).tables.iter_mut().find(|t| t.name == table) {
                t.range = gridcraft_core::RangeRef::new(r.start, gridcraft_core::CellRef::new(row, r.end.col));
                warnings.push(format!(
                    "table {table} on {} had only its header row, which Excel will not open: it is read with one empty data row ({}), as Excel keeps a table",
                    sheet_name,
                    slot.a1()
                ));
            } else {
                warnings.push(format!(
                    "table {table} on {} has no data row (only its header{}), which Excel will not open, and the row under its header is taken: insert a row under the header inside the table before saving it for Excel",
                    sheet_name,
                    if totals { " and total row" } else { "" }
                ));
            }
        }
    }
    // (item 78: the file's place, `name` — a relative path resolved in the read root, as file.open read it)
    let from_file = str_param(p, "path").is_some();
    wb.source_dir = from_file.then_some(name.as_str()).and_then(crate::io::source_dir);
    let title = if imported {
        format!("{} (imported).xlsx", std::path::Path::new(&name).file_stem().and_then(|n| n.to_str()).unwrap_or("Book"))
    } else {
        std::path::Path::new(&name).file_name().and_then(|n| n.to_str()).unwrap_or("Book").to_string()
    };
    // An import has no save target: ordinary Save must ask for a new destination. Neither does a
    // workbook decrypted with its password, so Save never replaces the encrypted original with
    // an unprotected copy.
    let path = from_file.then(|| name.clone()).filter(|_| !imported && !encrypted);
    // Replace an untouched blank Book1 like Excel does.
    if s.documents().len() == 1
        && s.active().is_some_and(|d| d.path.is_none() && !d.is_dirty() && d.undo.is_empty() && d.wb.sheets.iter().all(|sh| sh.cells.is_empty()))
    {
        s.close_document(0);
    }
    let mut doc = DocState::new(wb, path, title);
    if crate::io::FileKind::from_path(&name).is_none() && sniffed == gridcraft_xlsx::Format::Xlsx {
        doc.content_kind = Some(crate::io::FileKind::Xlsx);
    }
    let i = s.add_document(doc);
    // The decrypted-workbook notice is for the info bar, not a message box.
    let shown: Vec<&str> = warnings.iter().map(String::as_str).filter(|w| *w != crate::io::DECRYPTED_NOTICE).collect();
    if !shown.is_empty() {
        // AGREED LIMIT (owner, 2026-11-28): the desktop's message box shows 5 import warnings and counts the rest (the answer's
        // `warnings` holds every one) — why: item 26 rules 3 and 8 (a list shown with its count; the desktop app) (classified in item
        // 76) — arbitrary by agreement.
        let mut message = shown.iter().take(5).copied().collect::<Vec<_>>().join("\n\n");
        if shown.len() > 5 {
            message.push_str(&format!("\n\n{} additional import warnings.", shown.len() - 5));
        }
        s.ui_requests.push(crate::UiRequest::Message(message));
    }
    let d = s.doc()?;
    Ok(
        json!({"index": i, "title": d.display_title(), "sheets": d.wb.sheets.iter().map(|s| s.name.clone()).collect::<Vec<_>>(), "warnings": warnings}),
    )
}

fn save(s: &mut Session, p: &Json) -> Result<Json> {
    // WHIQ (item 78): a relative path is its place in the write root, kept on the workbook and named in the answer so (it was kept
    // as sent, and named under the process's working folder)
    let given = str_param(p, "path").map(|x| crate::file_access::resolve_relative(x, crate::file_access::Access::Write));
    let path = match given.or_else(|| s.active().and_then(|d| d.path.clone())) {
        Some(p) => p,
        None => {
            s.ui_requests.push(crate::UiRequest::Dialog("saveAs".into(), json!({})));
            return ok();
        }
    };
    // A PDF is a print of the sheet (Page Setup applies), not a copy of the workbook: the
    // document keeps its file and its unsaved changes.
    if std::path::Path::new(&path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return super::print::export_pdf(s, &json!({"path": path}));
    }
    let d = s.doc_mut()?;
    // The document's own file keeps the format its content had when opened; any other path
    // goes by its extension. Relative paths to linked workbooks are rewritten for the new folder.
    let kind = crate::io::FileKind::from_path(&path).or(d.content_kind.filter(|_| d.path.as_deref() == Some(path.as_str())));
    // WHIQ (item 68): a save that becomes the document's file keeps the times it writes (when created, when saved) on the
    // document: the next save kept no creation time (it wrote a new one), and opening the file again said a save "would drop" both
    let own = matches!(kind, Some(crate::io::FileKind::Xlsx | crate::io::FileKind::Json));
    let before = own.then(|| d.wb.props.clone());
    if own {
        crate::io::stamp_now(std::sync::Arc::make_mut(&mut d.wb));
    }
    let rebased = crate::io::source_dir(&path).and_then(|f| gridcraft_xlsx::rebase_links(&d.wb, &f));
    let wb = rebased.as_ref().unwrap_or(&d.wb);
    // WHIQ: an .xlsx streams into the file.
    let saved = if own { crate::io::save_to_path_stamped(wb, &path, kind) } else { crate::io::save_to_path(wb, &path, kind) };
    let bytes = match saved {
        Ok(b) => b,
        Err(e) => {
            // a save that failed leaves the document's times as they were
            if let Some(p) = before {
                std::sync::Arc::make_mut(&mut d.wb).props = p;
            }
            return Err(e);
        }
    };
    // WHIQ: a macro-enabled workbook saved in a format without macros loses them: say so.
    let mut warnings: Vec<String> = vec![];
    if wb.vba_project.is_some() && !matches!(kind, Some(crate::io::FileKind::Json)) && !gridcraft_xlsx::XlsxKind::from_path(&path).is_macro_enabled()
    {
        let stem = std::path::Path::new(&path).file_stem().and_then(|x| x.to_str()).unwrap_or("book");
        warnings.push(format!(
            "the workbook's macros (VBA project) were not saved: {path} has no room for them. Save it as .xlsm (e.g. {stem}.xlsm) to keep the macros; the workbook still holds them"
        ));
    }
    // Only a full-fidelity format clears the dirty flag and becomes the document's file.
    if matches!(kind, Some(crate::io::FileKind::Xlsx | crate::io::FileKind::Json)) {
        d.saved = d.wb.clone();
        d.saves += 1;
        d.path = Some(path.clone());
    }
    let mut out = json!({"path": path, "bytes": bytes});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

fn save_as(s: &mut Session, p: &Json) -> Result<Json> {
    if str_param(p, "path").is_none() {
        s.ui_requests.push(crate::UiRequest::Dialog("saveAs".into(), json!({})));
        return ok();
    }
    save(s, p)
}

fn save_bytes(s: &mut Session, p: &Json) -> Result<Json> {
    let fmt = str_param(p, "format").unwrap_or("xlsx");
    let d = s.doc()?;
    let bytes = crate::io::save_bytes(&d.wb, &format!("x.{fmt}"))?;
    let name = format!("{}.{fmt}", std::path::Path::new(&d.display_title()).file_stem().and_then(|x| x.to_str()).unwrap_or("Book"));
    Ok(json!({"name": name, "base64": crate::io::base64_encode(&bytes), "bytes": bytes.len()}))
}

fn close(s: &mut Session, p: &Json) -> Result<Json> {
    let force = bool_param(p, "force").unwrap_or(false);
    let d = s.doc()?;
    if d.is_dirty() && !force {
        s.ui_requests.push(crate::UiRequest::Dialog("saveChanges".into(), json!({"title": d.display_title()})));
        return Ok(json!({"closed": false, "dirty": true}));
    }
    let i = s.active_index();
    s.close_document(i);
    Ok(json!({"closed": true}))
}

fn export(s: &mut Session, p: &Json, ext: &str) -> Result<Json> {
    let path = str_param(p, "path").ok_or_else(|| bad("file.export", "missing `path`"))?.to_string();
    // WHIQ (item 29.8): a .tsv path asked of the CSV export is tab-separated, under its own name (it was written x.tsv.csv, as CSV)
    let ext = if ext == "csv" && path.to_ascii_lowercase().ends_with(".tsv") { "tsv" } else { ext };
    let d = s.doc()?;
    let mut wb = (*d.wb).clone();
    // WHIQ (item 68): the sheet `sheet` names, else the one the range names ("Sheet2!A1:G40" exported the active sheet's cells)
    let sheet = target_sheet(s, p)?;
    if let (Some(named), Some(text)) = (any_param(p, "sheet"), str_param(p, "range"))
        && let (Some(prefix), _) = super::split_sheet(text)
        && wb.sheet_index(&prefix) != Some(sheet)
    {
        return Err(bad("file.export", format!("`sheet` ({named}) and `range` ({text}) name different sheets; send one of them")));
    }
    wb.active_sheet = sheet;
    // a range as given, its sheet's name taken off; whole columns or rows are the part of them that holds data, as a copy takes them
    let range_of = |cmd: &str, text: &str, eg: &str| -> Result<gridcraft_core::RangeRef> {
        let r =
            gridcraft_core::RangeRef::parse(super::split_sheet(text).1).ok_or_else(|| bad(cmd, format!("`{text}` is not a range (e.g. {eg})")))?;
        if !(r.is_full_cols() || r.is_full_rows()) {
            return Ok(r);
        }
        let used = wb.sheet(sheet).and_then(|sh| sh.used_range()).unwrap_or(gridcraft_core::RangeRef::cell(r.start));
        Ok(r.intersection(&used.union(&gridcraft_core::RangeRef::cell(r.start))).unwrap_or(r))
    };
    let target = if path.ends_with(&format!(".{ext}")) { path.clone() } else { format!("{path}.{ext}") };
    // WHIQ: `range` exports only those cells (the bulk read: read_range with `path`), streamed.
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(ext, "csv" | "tsv")
        && let Some(text) = str_param(p, "range")
    {
        let r = range_of("file.exportCsv", text, "A1:L500000")?;
        let sh = wb.sheet(wb.active_sheet).ok_or_else(|| bad("file.exportCsv", "no such sheet"))?;
        let delimiter = if ext == "tsv" { b'\t' } else { wb.csv_delimiter.unwrap_or(b',') };
        let (rows, bytes) = crate::io::export_csv_range(&wb, sh, Some(r), delimiter, &target)?;
        return Ok(json!({"path": target, "bytes": bytes, "range": r.a1(), "rows": rows, "columns": r.width()}));
    }
    // WHIQ (item 68): Save as Web Page of a range, as Excel's "Selection"
    #[cfg(not(target_arch = "wasm32"))]
    if ext == "html"
        && let Some(text) = str_param(p, "range")
    {
        let r = range_of("file.exportHtml", text, "A1:G40")?;
        let html = crate::io::to_html_range(&wb, wb.active_sheet, Some(r))?;
        crate::io::write_file(&target, html.as_bytes())?;
        // the rows and columns written: hidden ones are left out, as Excel leaves them out of a web page
        let (rows, columns) = wb.sheet(wb.active_sheet).map_or((0, 0), |sh| {
            (
                (r.start.row..=r.end.row).filter(|x| !sh.is_row_hidden(*x)).count(),
                (r.start.col..=r.end.col).filter(|x| sh.col_width(*x) > 0.0).count(),
            )
        });
        let mut out = json!({"path": target, "bytes": html.len(), "range": r.a1(), "sheet": wb.sheet(wb.active_sheet).map(|sh| sh.name.clone()), "rows": rows, "columns": columns});
        if rows < r.height() as usize || columns < r.width() as usize {
            out["note"] = json!(format!(
                "{} hidden rows and {} hidden columns of {} were left out, as Excel leaves them out of a web page",
                r.height() as usize - rows,
                r.width() as usize - columns,
                r.a1()
            ));
        }
        return Ok(out);
    }
    let bytes = crate::io::save_to_path(&wb, &target, None)?;
    Ok(json!({"path": target, "bytes": bytes}))
}

fn properties(s: &mut Session, p: &Json) -> Result<Json> {
    const KEYS: [&str; 7] = ["title", "subject", "author", "company", "keywords", "description", "lastModifiedBy"];
    // WHIQ (item 68): reading them changes nothing (the workbook was marked changed, and saving stamped new times)
    if !KEYS.iter().any(|k| any_param(p, k).is_some()) {
        return Ok(serde_json::to_value(&s.doc()?.wb.props).unwrap_or_default());
    }
    edit(s, |cx| {
        let pr = &mut cx.wb.props;
        for (k, slot) in [
            ("title", &mut pr.title),
            ("subject", &mut pr.subject),
            ("author", &mut pr.author),
            ("company", &mut pr.company),
            ("keywords", &mut pr.keywords),
            ("description", &mut pr.description),
            ("lastModifiedBy", &mut pr.last_modified_by),
        ] {
            if let Some(v) = str_param(p, k) {
                *slot = v.to_string();
            }
        }
        Ok(serde_json::to_value(&cx.wb.props).unwrap_or_default())
    })
}

/// File › Options: reports the workbook-level settings and asks the interface to show its Options
/// page. Nothing changes here; every setting has its own command.
fn options(s: &mut Session, _: &Json) -> Result<Json> {
    s.ui_requests.push(crate::UiRequest::Dialog("options".into(), json!({})));
    let calculation = s.active().map(|d| {
        let c = &d.wb.calc;
        let mode = match c.mode {
            gridcraft_model::CalcMode::Automatic => "automatic",
            gridcraft_model::CalcMode::AutomaticExceptTables => "automaticExceptTables",
            gridcraft_model::CalcMode::Manual => "manual",
        };
        json!({"mode": mode, "iterative": c.iterative, "maxIterations": c.max_iterations, "maxChange": c.max_change})
    });
    Ok(json!({"calculation": calculation}))
}

fn activate_window(s: &mut Session, p: &Json) -> Result<Json> {
    let i = u32_param(p, "index").ok_or_else(|| bad("window.activate", "missing `index`"))? as usize;
    if i >= s.documents().len() {
        return Err(bad("window.activate", "no such window"));
    }
    s.set_active(i);
    ok()
}
