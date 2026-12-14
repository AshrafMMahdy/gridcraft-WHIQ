//! Opening and saving files: XLSX, legacy XLS import, XLSB and ODS data import, CSV/TSV, JSON (debug), HTML export.

use std::fmt::Write as _;

use gridcraft_core::{CellRef, RangeRef};
use gridcraft_model::{Sheet, Workbook};

use crate::{EngineError, Result};

/// The function library's answers to what the XLSX reader and writer need to know about functions
/// (which names are built in, which parameters take a single value) (upstream #417), passed on every
/// read and write here. Built in: what the calculator knows, its special functions included.
pub const XLSX_FUNCTIONS: gridcraft_xlsx::FunctionInfo = gridcraft_xlsx::FunctionInfo {
    is_builtin: gridcraft_calc::is_known_function,
    is_scalar_arg: |name, i| gridcraft_functions::lookup(name).is_none_or(|s| s.is_scalar_arg(i)),
};

/// File formats GridCraft reads or writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Xlsx,
    /// Excel 97-2003 workbook (import only).
    Xls,
    Xlsb,
    Ods,
    Csv,
    Tsv,
    Json,
    Html,
}

impl FileKind {
    pub fn from_path(path: &str) -> Option<FileKind> {
        let ext = std::path::Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "xlsx" | "xlsm" | "xltx" | "xltm" => FileKind::Xlsx,
            "xls" | "xlt" => FileKind::Xls,
            "xlsb" => FileKind::Xlsb,
            "ods" => FileKind::Ods,
            "csv" => FileKind::Csv,
            "tsv" | "tab" | "txt" => FileKind::Tsv,
            "json" | "scjson" => FileKind::Json,
            "html" | "htm" => FileKind::Html,
            _ => return None,
        })
    }
}

/// The error for an encrypted workbook opened without a password contains this. The interface
/// asks for the password when it sees it; programmatic callers pass `password` instead.
pub const PASSWORD_REQUIRED: &str = "is password-protected. Enter its password to open it.";
/// The error for a wrong password contains this.
pub const WRONG_PASSWORD: &str = "The password is incorrect.";
/// The first open warning of a workbook decrypted with its password.
pub const DECRYPTED_NOTICE: &str = "This workbook was password-protected. GridCraft saves it without the password.";

/// Parses a file's bytes into a workbook. `name` picks the format by extension when the bytes
/// don't say. An encrypted workbook needs [`open_bytes_with_password`].
pub fn open_bytes(name: &str, bytes: &[u8]) -> Result<(Workbook, Vec<String>)> {
    open_bytes_with_password(name, bytes, None)
}

/// [`open_bytes`], first decrypting a password-protected workbook with `password`. Errors never
/// quote the password.
pub fn open_bytes_with_password(name: &str, bytes: &[u8], password: Option<&str>) -> Result<(Workbook, Vec<String>)> {
    crate::register_hooks();
    if gridcraft_xlsx::sniff(bytes) != gridcraft_xlsx::Format::Encrypted {
        let (mut wb, warnings) = open_plain(name, bytes)?;
        fit_imported_rows(&mut wb);
        return Ok((wb, warnings));
    }
    // A scheme no password opens is said straight away, rather than after asking for one.
    let decrypt_error = |e: gridcraft_xlsx::DecryptError| EngineError::Other(decrypt_message(name, e));
    let Some(password) = password else {
        gridcraft_xlsx::check_encryption(bytes).map_err(decrypt_error)?;
        return Err(EngineError::Other(format!("'{name}' {PASSWORD_REQUIRED}")));
    };
    let plain = gridcraft_xlsx::decrypt(bytes, password).map_err(decrypt_error)?;
    if gridcraft_xlsx::sniff(&plain) == gridcraft_xlsx::Format::Encrypted {
        return Err(EngineError::Other(format!("We can't open '{name}': the encrypted file is damaged (it holds another encrypted file).")));
    }
    let (mut wb, mut warnings) = open_plain(name, &plain)?;
    fit_imported_rows(&mut wb);
    warnings.insert(0, DECRYPTED_NOTICE.into());
    Ok((wb, warnings))
}

/// Excel auto-fits rows to their tallest font when opening a file: rows without a user-set
/// height grow to fit their content. Rows the file made taller keep their height — our
/// line-height estimate can differ from Excel's, and shrinking files that already look
/// right would be a visible regression. Custom-height rows are left alone entirely.
fn fit_imported_rows(wb: &mut Workbook) {
    for si in 0..wb.sheets.len() {
        let Some(sh) = wb.sheet(si) else { continue };
        // WHIQ: a sheet left on disk keeps the row heights its file carries (reading it for this
        // would defeat leaving it there).
        if !sh.cells.is_resident() {
            continue;
        }
        let mut rows: Vec<u32> = sh.cells.iter().map(|(c, _)| c.row).collect();
        rows.sort_unstable();
        rows.dedup();
        for row in rows {
            let before = wb.sheet(si).and_then(|sh| sh.rows.get(&row)).and_then(|i| i.size);
            crate::cmd::auto_row_height(wb, si, row);
            let Some(before) = before else { continue };
            let after = wb.sheet(si).and_then(|sh| sh.rows.get(&row)).and_then(|i| i.size);
            if after.is_none_or(|a| before > a + 0.5)
                && let Some(sh) = wb.sheet_mut(si)
            {
                sh.rows.entry(row).or_default().size = Some(before);
            }
        }
    }
}

/// What to tell the user when an encrypted workbook can't be decrypted. Never quotes the password.
fn decrypt_message(name: &str, e: gridcraft_xlsx::DecryptError) -> String {
    match e {
        gridcraft_xlsx::DecryptError::WrongPassword => format!("{WRONG_PASSWORD} Check that Caps Lock is off and try again."),
        gridcraft_xlsx::DecryptError::Unsupported(scheme) => {
            format!("'{name}' uses {scheme} encryption, which GridCraft can't open yet. Remove the password in Excel and try again.")
        }
        gridcraft_xlsx::DecryptError::Malformed(detail) => format!("We can't open '{name}': the encrypted file is damaged ({detail})."),
    }
}

/// Parses bytes that aren't encrypted.
fn open_plain(name: &str, bytes: &[u8]) -> Result<(Workbook, Vec<String>)> {
    let kind = FileKind::from_path(name);
    let sniffed = gridcraft_xlsx::sniff(bytes);
    // (an empty .csv / .tsv / .txt is empty text: a blank sheet, as Excel opens it — item 26 blind review: it was refused)
    let sniffed = if bytes.is_empty() && matches!(kind, Some(FileKind::Csv | FileKind::Tsv)) { gridcraft_xlsx::Format::Csv } else { sniffed };
    if sniffed == gridcraft_xlsx::Format::Xls {
        let (wb, report) = gridcraft_xlsx::read_xls(bytes).map_err(|e| EngineError::Other(format!("We can't open '{name}': {e}")))?;
        return Ok((wb, report.warnings));
    }
    if sniffed == gridcraft_xlsx::Format::LegacyBinary {
        return Err(EngineError::Other(format!(
            "'{name}' is a legacy binary file but not an Excel workbook (no workbook stream). GridCraft can't open it."
        )));
    }
    // Content wins over the extension: an ODS or XLSB package is imported as what it is,
    // whatever it is called; the extension only decides when the bytes don't say.
    let import = match sniffed {
        gridcraft_xlsx::Format::Ods => Some(FileKind::Ods),
        gridcraft_xlsx::Format::Xlsb => Some(FileKind::Xlsb),
        // An XLSX package is never read as ODS/XLSB just because of its name.
        gridcraft_xlsx::Format::Xlsx => None,
        _ => kind.filter(|k| matches!(k, FileKind::Ods | FileKind::Xlsb)),
    };
    if let Some(import) = import {
        let read = if import == FileKind::Ods { gridcraft_xlsx::read_ods } else { gridcraft_xlsx::read_xlsb };
        let (wb, report) = read(bytes).map_err(|e| EngineError::Other(format!("We can't import '{name}': {e}")))?;
        return Ok((wb, report.warnings));
    }
    // Text named `.xlsx` is read as text.
    if sniffed == gridcraft_xlsx::Format::Xlsx || (kind == Some(FileKind::Xlsx) && sniffed != gridcraft_xlsx::Format::Csv) {
        let (wb, report) =
            gridcraft_xlsx::read_xlsx_with(bytes, XLSX_FUNCTIONS).map_err(|e| EngineError::Other(format!("We can't open '{name}': {e}")))?;
        return Ok((wb, report.warnings));
    }
    match kind {
        Some(FileKind::Json) => {
            let mut wb: Workbook = serde_json::from_slice(bytes).map_err(|e| EngineError::Other(format!("not a GridCraft JSON workbook: {e}")))?;
            wb.styles.rebuild_index();
            // (item 26, B23: a JSON workbook with no sheets is refused; it opened as a new blank workbook)
            if wb.sheets.is_empty() {
                return Err(EngineError::Other(format!("'{name}' is a GridCraft JSON workbook with no sheets: there is nothing to open")));
            }
            Ok((wb, vec![]))
        }
        Some(FileKind::Tsv) if sniffed != gridcraft_xlsx::Format::Csv => {
            Err(EngineError::Other(format!("GridCraft can't open '{name}': it is named as tab-separated text but does not hold text")))
        }
        Some(FileKind::Tsv) => {
            let opts = gridcraft_xlsx::CsvOptions { delimiter: b'\t', ..Default::default() };
            let (mut wb, notes) = gridcraft_xlsx::read_csv_noted(bytes, &opts).map_err(|e| EngineError::Other(e.to_string()))?;
            // Tab is what makes it a .tsv/.txt; saved as .csv it gets the CSV default.
            wb.csv_delimiter = None;
            rename_first_sheet(&mut wb, name);
            Ok((wb, notes))
        }
        // (item 26, B19: text is read as delimited text, and one that is not named .csv says so; anything else that is not a kind
        // GridCraft reads is refused — it was read as CSV, its bytes parsed as values)
        Some(FileKind::Html) => Err(EngineError::Other(format!(
            "GridCraft saves HTML but does not open it: '{name}' can't be opened; paste its table into a workbook with edit.paste {{path}}"
        ))),
        _ if sniffed == gridcraft_xlsx::Format::Csv => {
            let opts = gridcraft_xlsx::CsvOptions { delimiter: 0, ..Default::default() };
            let (mut wb, mut notes) = gridcraft_xlsx::read_csv_noted(bytes, &opts).map_err(|e| EngineError::Other(e.to_string()))?;
            if kind != Some(FileKind::Csv) {
                notes.insert(0, format!("'{name}' holds text, not a workbook: it was read as delimited text"));
            }
            rename_first_sheet(&mut wb, name);
            Ok((wb, notes))
        }
        _ => Err(EngineError::Other(format!(
            "GridCraft can't open '{name}': it is not text nor a kind of file it reads (.xlsx, .xlsm, .xltx, .xltm, .xls, .xlsb, .ods, .csv, .tsv, .txt, .json)"
        ))),
    }
}

/// A CSV opens as a sheet named after the file (like Excel).
fn rename_first_sheet(wb: &mut Workbook, path: &str) {
    let stem = std::path::Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("Sheet1");
    let clean: String = stem.chars().filter(|c| !matches!(c, ':' | '\\' | '/' | '?' | '*' | '[' | ']')).take(31).collect();
    let clean = clean.trim_matches('\'').to_string();
    // "History" is reserved (see `Workbook::check_sheet_name`): keep the default name instead.
    if !clean.is_empty()
        && !clean.eq_ignore_ascii_case("History")
        && let Some(sh) = wb.sheet_mut(0)
    {
        sh.name = clean;
    }
}

/// Encodes a workbook in the format chosen by `path`'s extension.
pub fn save_bytes(wb: &Workbook, path: &str) -> Result<Vec<u8>> {
    // An unknown or missing extension is refused rather than written as an XLSX under that name:
    // a typo like `.cvs` would otherwise produce a file no other app recognises.
    let Some(kind) = FileKind::from_path(path) else {
        let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);
        return Err(EngineError::Other(format!("{name}: unknown file format. Save as .xlsx, .csv, .tsv, .json or .html.")));
    };
    save_bytes_as(wb, path, kind)
}

/// Encodes a workbook as `kind`, whatever `path`'s extension says.
pub fn save_bytes_as(wb: &Workbook, path: &str, kind: FileKind) -> Result<Vec<u8>> {
    let bytes = save_bytes_unchecked(wb, path, kind)?;
    check_cells_read(wb)?;
    Ok(bytes)
}

/// WHIQ: a save of cells that could not be read back (their file changed or was lost) is refused,
/// whatever the format: the sheet would be written empty.
pub fn check_cells_read(wb: &Workbook) -> Result<()> {
    for sh in &wb.sheets {
        if let Some(why) = sh.cells.load_failure() {
            return Err(EngineError::Other(format!("sheet \"{}\" could not be read back, so nothing was saved: {why}", sh.name)));
        }
    }
    Ok(())
}

fn save_bytes_unchecked(wb: &Workbook, path: &str, kind: FileKind) -> Result<Vec<u8>> {
    let sheet = wb.active_sheet;
    match kind {
        // The extension picks the package kind; only the macro-enabled kinds (.xlsm, .xltm) carry
        // the VBA project, so any other name saves without it, as Excel does.
        FileKind::Xlsx => gridcraft_xlsx::write_xlsx_with(wb, gridcraft_xlsx::XlsxKind::from_path(path), XLSX_FUNCTIONS)
            .map_err(|e| EngineError::Other(e.to_string())),
        FileKind::Xls => {
            Err(EngineError::Other("Excel 97-2003 (.xls) is supported for import only. Save as .xlsx or another supported export format.".into()))
        }
        FileKind::Xlsb => Err(EngineError::Other("XLSB is supported for data import only. Save as .xlsx or another supported export format.".into())),
        FileKind::Ods => Err(EngineError::Other("ODS is supported for data import only. Save as .xlsx or another supported export format.".into())),
        // A workbook read from CSV keeps the separator it was read with (a `;` file stays `;`).
        FileKind::Csv => wb.sheet(sheet).map(|sh| csv(wb, sh, wb.csv_delimiter.unwrap_or(b','))).transpose().map(Option::unwrap_or_default),
        FileKind::Tsv => wb.sheet(sheet).map(|sh| csv(wb, sh, b'\t')).transpose().map(Option::unwrap_or_default),
        FileKind::Json => serde_json::to_vec_pretty(wb).map_err(|e| EngineError::Other(e.to_string())),
        FileKind::Html => to_html(wb, sheet).map(String::into_bytes),
    }
}

/// WHIQ: save `wb` to `path` as `kind` (by the extension when `None`). An `.xlsx` streams into
/// the file (its sheets compressed row by row: nothing of the file is held whole in memory);
/// other formats are encoded first. Returns the bytes written.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_to_path(wb: &Workbook, path: &str, kind: Option<FileKind>) -> Result<u64> {
    save_to_path_stamping(wb, path, kind, true)
}

/// WHIQ (item 68): [`save_to_path`] of a workbook whose save time the caller has set on it already (the document's own save, which
/// keeps them, so that a later save keeps when it was created and the file opened again is what the document holds).
#[cfg(not(target_arch = "wasm32"))]
pub fn save_to_path_stamped(wb: &Workbook, path: &str, kind: Option<FileKind>) -> Result<u64> {
    save_to_path_stamping(wb, path, kind, false)
}

#[cfg(not(target_arch = "wasm32"))]
fn save_to_path_stamping(wb: &Workbook, path: &str, kind: Option<FileKind>, stamp: bool) -> Result<u64> {
    let kind = match kind.or_else(|| FileKind::from_path(path)) {
        Some(k) => k,
        None => return save_bytes(wb, path).map(|b| b.len() as u64),
    };
    if matches!(kind, FileKind::Csv | FileKind::Tsv) {
        // WHIQ: delimited text streams a row at a time (no size cap but the disk).
        let delimiter = if kind == FileKind::Tsv { b'\t' } else { wb.csv_delimiter.unwrap_or(b',') };
        let Some(sh) = wb.sheet(wb.active_sheet) else { return Ok(0) };
        return export_csv_range(wb, sh, sh.used_range(), delimiter, path).map(|(_, n)| n);
    }
    if kind != FileKind::Xlsx {
        let bytes = save_bytes_as(wb, path, kind)?;
        write_file(path, &bytes)?;
        return Ok(bytes.len() as u64);
    }
    let xk = gridcraft_xlsx::XlsxKind::from_path(path);
    // WHIQ: the file says when it was created (kept from the file it was read from) and saved (now).
    let stamped = if stamp { Some(stamp_saved(wb)) } else { None };
    let wb = stamped.as_ref().unwrap_or(wb);
    let mut n = 0;
    write_file_with(path, &mut |f| {
        {
            let mut w = std::io::BufWriter::with_capacity(1 << 20, &mut *f);
            gridcraft_xlsx::write_xlsx_into_with(wb, xk, &mut w, XLSX_FUNCTIONS).map_err(|e| EngineError::Other(e.to_string()))?;
            std::io::Write::flush(&mut w).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        }
        n = f.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(())
    })?;
    Ok(n)
}

/// WHIQ: `wb` with its save time (`modified`) set to now, and `created` too when it has none.
#[cfg(not(target_arch = "wasm32"))]
fn stamp_saved(wb: &Workbook) -> Workbook {
    let mut w = wb.clone();
    stamp_now(&mut w);
    w
}

/// WHIQ: set the save time (`modified`) to now, and `created` too when it has none.
pub fn stamp_now(w: &mut Workbook) {
    if let Some(now) = w3cdtf_now() {
        if w.props.created.is_empty() {
            w.props.created = now.clone();
        }
        w.props.modified = now;
    }
}

/// Now as W3CDTF (`2026-10-31T08:09:10Z`), the form OOXML core properties take.
pub fn w3cdtf_now() -> Option<String> {
    let secs = (gridcraft_core::date::unix_now_ms()? / 1000.0).floor() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = gridcraft_core::date::civil_from_days(days);
    Some(format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60))
}

#[cfg(target_arch = "wasm32")]
pub fn save_to_path_stamped(wb: &Workbook, path: &str, kind: Option<FileKind>) -> Result<u64> {
    save_to_path(wb, path, kind)
}

#[cfg(target_arch = "wasm32")]
pub fn save_to_path(wb: &Workbook, path: &str, kind: Option<FileKind>) -> Result<u64> {
    let bytes = match kind {
        Some(k) => save_bytes_as(wb, path, k)?,
        None => save_bytes(wb, path)?,
    };
    write_file(path, &bytes)?;
    Ok(bytes.len() as u64)
}

/// [`save_bytes`] for the file at `path`: relative paths to linked workbooks are rewritten for
/// its folder, so they still name the same files.
pub fn save_file_bytes(wb: &Workbook, path: &str) -> Result<Vec<u8>> {
    match source_dir(path).and_then(|f| gridcraft_xlsx::rebase_links(wb, &f)) {
        Some(rebased) => save_bytes(&rebased, path),
        None => save_bytes(wb, path),
    }
}

/// The folder of the file at `path`, which relative paths to linked workbooks are relative to.
pub fn source_dir(path: &str) -> Option<std::path::PathBuf> {
    std::path::absolute(path).ok()?.parent().map(std::path::Path::to_path_buf)
}

/// Save As CSV/Text writes "the text and values as they are displayed in cells" with "all
/// characters in each cell" (Microsoft Support, *Excel formatting and features that are not
/// transferred to other file formats*): number formats applied, never column-width `#####`.
/// WHIQ: the cells of `range` (or nothing for `None`, an empty sheet) of `sh` written to `path`
/// as delimited text, a row at a time, with values as Save As CSV writes them. Returns (rows,
/// bytes).
#[cfg(not(target_arch = "wasm32"))]
pub fn export_csv_range(wb: &Workbook, sh: &Sheet, range: Option<RangeRef>, delimiter: u8, path: &str) -> Result<(u64, u64)> {
    if let Some(r) = range {
        check_disk_for_csv(wb, sh, r, delimiter, path)?;
    }
    let mut rows = 0;
    let mut n = 0;
    write_file_with(path, &mut |f| {
        {
            let mut w = std::io::BufWriter::with_capacity(1 << 20, &mut *f);
            if let Some(r) = range {
                rows = gridcraft_xlsx::write_csv_range_into(sh, r, delimiter, &mut w, |c| csv_text(wb, sh, c))
                    .map_err(|e| EngineError::Other(e.to_string()))?;
            }
            std::io::Write::flush(&mut w).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        }
        // The cells just written may not have been readable: then the file is not the sheet.
        check_cells_read(wb)?;
        n = f.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(())
    })?;
    Ok((rows, n))
}

/// WHIQ: a delimited export streams to the file whatever the size of the data, and its rows are
/// ragged, so a sparse sheet costs what its data costs. The one refusal left is the disk's: when
/// the folder cannot hold the file. The size of the text is known only by writing it, so the
/// check is cheap in the usual case (an estimate from the shape of the data, below the free
/// space: go ahead; a disk that fills up part way is reported by the write, with the temporary
/// file removed) and exact when the estimate reaches the free space (the text is counted first,
/// nothing written).
#[cfg(not(target_arch = "wasm32"))]
fn check_disk_for_csv(wb: &Workbook, sh: &Sheet, r: RangeRef, delimiter: u8, path: &str) -> Result<()> {
    let Some(free) = free_space_for(path) else { return Ok(()) };
    let rows = u64::from(r.end.row.saturating_sub(r.start.row)) + 1;
    let estimate = rows.saturating_mul(2).saturating_add(sh.cells.len() as u64);
    if estimate < free {
        return Ok(());
    }
    struct Count(u64);
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 += b.len() as u64;
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    gridcraft_xlsx::write_csv_range_into(sh, r, delimiter, &mut count, |c| csv_text(wb, sh, c)).map_err(|e| EngineError::Other(e.to_string()))?;
    if count.0 > free {
        return Err(EngineError::Other(format!(
            "{path}: the CSV is {} MiB and the disk has {} MiB free; free space or export to another drive inside the write root (nothing was written)",
            count.0 >> 20,
            free >> 20
        )));
    }
    Ok(())
}

/// Free bytes on the disk that holds `path`'s folder (`None` when the system does not say).
#[cfg(not(target_arch = "wasm32"))]
fn free_space_for(path: &str) -> Option<u64> {
    let path = crate::file_access::resolve_relative(path, crate::file_access::Access::Write);
    let abs = std::path::absolute(&path).ok()?;
    let dir = abs.parent()?;
    fs4::available_space(dir).ok()
}

/// One cell's text in a delimited file.
fn csv_text(wb: &Workbook, sh: &Sheet, c: CellRef) -> String {
    // General's grid-width formatting rounds large identifiers to scientific notation.
    // Delimited files have no column width, so preserve the whole numeric value instead.
    if wb.styles.get(sh.style_id(c)).num_fmt.as_str().eq_ignore_ascii_case("General")
        && let gridcraft_core::Value::Number(number) = sh.value(c)
        && number.is_finite()
    {
        number.to_string()
    } else {
        crate::display::value_text(wb, sh, c)
    }
}

fn csv(wb: &Workbook, sh: &Sheet, delimiter: u8) -> Result<Vec<u8>> {
    gridcraft_xlsx::write_csv(sh, delimiter, |c| csv_text(wb, sh, c)).map_err(|e| EngineError::Other(e.to_string()))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn html_cell_css(wb: &Workbook, sh: &Sheet, c: CellRef) -> String {
    let st = wb.styles.get(sh.style_id(c));
    let mut css = String::new();
    if st.font.bold {
        css.push_str("font-weight:bold;");
    }
    if st.font.italic {
        css.push_str("font-style:italic;");
    }
    if let Some(h) = st.font.color.hex(&wb.theme) {
        let _ = write!(css, "color:{h};");
    }
    if st.fill.pattern != gridcraft_model::PatternType::None
        && let Some(h) = st.fill.fg.hex(&wb.theme)
    {
        let _ = write!(css, "background:{h};");
    }
    let v = sh.value(c);
    let align = match st.align.h {
        gridcraft_model::HAlign::Center => "center",
        gridcraft_model::HAlign::Right => "right",
        gridcraft_model::HAlign::Left => "left",
        _ if v.is_number() => "right",
        _ => "left",
    };
    let _ = write!(css, "text-align:{align};");
    // WHIQ (item 68): as Excel's web page and its copy write a cell: its font where it is not the workbook's, its own borders
    // (never the gridlines, which are not borders), wrapping and vertical alignment
    if !st.font.name.is_empty() && st.font.name != gridcraft_model::DEFAULT_FONT {
        let _ = write!(css, "font-family:'{}';", st.font.name.replace(['\'', '"', ';', '<', '>'], ""));
    }
    if (st.font.size - gridcraft_model::DEFAULT_FONT_SIZE).abs() > f32::EPSILON && st.font.size > 0.0 {
        let _ = write!(css, "font-size:{}pt;", st.font.size);
    }
    match (st.font.underline != gridcraft_model::Underline::None, st.font.strike) {
        (true, true) => css.push_str("text-decoration:underline line-through;"),
        (true, false) => css.push_str("text-decoration:underline;"),
        (false, true) => css.push_str("text-decoration:line-through;"),
        _ => {}
    }
    for (side, line) in [("top", &st.borders.top), ("right", &st.borders.right), ("bottom", &st.borders.bottom), ("left", &st.borders.left)] {
        if line.is_none() {
            continue;
        }
        use gridcraft_model::BorderStyle as B;
        let kind = match line.style {
            B::Dashed | B::MediumDashed | B::DashDot | B::MediumDashDot | B::DashDotDot | B::MediumDashDotDot | B::SlantDashDot => "dashed",
            B::Dotted | B::Hair => "dotted",
            B::Double => "double",
            _ => "solid",
        };
        let color = line.color.hex(&wb.theme).unwrap_or_else(|| "#000000".into());
        let _ = write!(css, "border-{side}:{}px {kind} {color};", line.style.width());
    }
    if st.align.wrap {
        css.push_str("white-space:normal;");
    }
    match st.align.v {
        gridcraft_model::VAlign::Top => css.push_str("vertical-align:top;"),
        gridcraft_model::VAlign::Center => css.push_str("vertical-align:middle;"),
        _ => {}
    }
    css
}

/// An HTML fragment for the same range as `plain_text`, previously produced by
/// `display::range_text`. `None` when it would be larger than this process's memory budget
/// ([`crate::display::clipboard_budget`]; the copy says so); never a partial table.
pub(crate) fn range_html(wb: &Workbook, sheet: usize, r: RangeRef, plain_text: &str) -> Option<String> {
    if plain_text.len() > crate::display::clipboard_budget() {
        return None;
    }
    let sh = wb.sheet(sheet)?;
    let mut out = ClipboardHtml(String::new());
    out.write_str("<table style=\"border-collapse:collapse;font-family:Calibri,Carlito,Arial,sans-serif;font-size:11pt\">").ok()?;
    for row in r.start.row..=r.end.row {
        if sh.is_row_hidden(row) {
            continue;
        }
        out.write_str("<tr>").ok()?;
        for col in r.start.col..=r.end.col {
            let c = CellRef::new(row, col);
            let span = if let Some(merged) = sh.merges.iter().find(|m| m.contains(c)).and_then(|m| m.intersection(&r)) {
                let first_row = (merged.start.row..=merged.end.row).find(|&row| !sh.is_row_hidden(row))?;
                if c != CellRef::new(first_row, merged.start.col) {
                    continue;
                }
                let rows = (first_row..=merged.end.row).filter(|&row| !sh.is_row_hidden(row)).count();
                format!(" rowspan=\"{rows}\" colspan=\"{}\"", merged.width())
            } else {
                String::new()
            };
            let css = html_cell_css(wb, sh, c);
            write!(out, "<td style=\"padding:2px 4px;white-space:pre-wrap;{css}\"{span}>").ok()?;
            // Use the visible selected cell, even when the merge's original anchor
            // is outside the range or hidden. This matches the plain-text copy.
            let text = crate::display::cell_text(wb, sh, c);
            let mut chars = text.chars().peekable();
            while let Some(ch) = chars.next() {
                match ch {
                    '&' => out.write_str("&amp;"),
                    '<' => out.write_str("&lt;"),
                    '>' => out.write_str("&gt;"),
                    '"' => out.write_str("&quot;"),
                    '\r' => {
                        if chars.peek() == Some(&'\n') {
                            chars.next();
                        }
                        out.write_str("<br>")
                    }
                    '\n' => out.write_str("<br>"),
                    _ => out.write_char(ch),
                }
                .ok()?;
            }
            out.write_str("</td>").ok()?;
        }
        out.write_str("</tr>").ok()?;
    }
    out.write_str("</table>").ok()?;
    Some(out.0)
}

/// Enforce the budget while escaping, before HTML expansion can allocate a large string.
struct ClipboardHtml(String);

impl std::fmt::Write for ClipboardHtml {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        if s.len() > crate::display::clipboard_budget().saturating_sub(self.0.len()) {
            return Err(std::fmt::Error);
        }
        self.0.push_str(s);
        Ok(())
    }
}

/// A sheet as a standalone HTML table (Save as Web Page).
pub fn to_html(wb: &Workbook, sheet: usize) -> Result<String> {
    to_html_range(wb, sheet, None)
}

/// WHIQ (item 68): Save as Web Page of `range` (Excel's "Selection"), else of the sheet's used range: one HTML table with the
/// columns' widths and each cell's formatting, as Excel writes its web page — a page Word's Insert Text from File and
/// PowerPoint's Paste take as a table. Gridlines are not drawn: they are not borders (Excel's web page has none).
pub fn to_html_range(wb: &Workbook, sheet: usize, range: Option<RangeRef>) -> Result<String> {
    let Some(sh) = wb.sheet(sheet) else { return Ok(String::new()) };
    let mut out = String::new();
    let _ = write!(
        out,
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title><style>table{{border-collapse:collapse;font-family:'{}',Carlito,Arial,sans-serif;font-size:{}pt}}td{{padding:2px 4px;white-space:nowrap}}</style></head><body><table>",
        esc(&sh.name),
        gridcraft_model::DEFAULT_FONT,
        gridcraft_model::DEFAULT_FONT_SIZE
    );
    if let Some(r) = range.or_else(|| sh.used_range()) {
        let shown_col = |col: u32| sh.col_width(col) > 0.0;
        // the columns' widths (pixels at 96 per inch, written in points)
        for col in (r.start.col..=r.end.col).filter(|c| shown_col(*c)) {
            let _ = write!(out, "<col style=\"width:{}pt\">", (sh.col_width(col) * 0.75 * 100.0).round() / 100.0);
        }
        // WHIQ (item 68): bounded by this process's memory budget, said when reached (it was 100,001 rows, unagreed)
        let budget = crate::display::clipboard_budget();
        for row in r.start.row..=r.end.row {
            if sh.is_row_hidden(row) {
                continue;
            }
            out.push_str("<tr>");
            for col in (r.start.col..=r.end.col).filter(|c| shown_col(*c)) {
                let c = CellRef::new(row, col);
                // a merged area spans what of it is shown in the range, its text in the first shown cell there (a hidden first row
                // or column left the whole area out)
                let merged = sh.merges.iter().find(|m| m.contains(c)).and_then(|m| m.intersection(&r).map(|v| (*m, v)));
                let span = match merged {
                    Some((_, v)) => {
                        let rows = (v.start.row..=v.end.row).filter(|rr| !sh.is_row_hidden(*rr));
                        let cols = (v.start.col..=v.end.col).filter(|cc| shown_col(*cc));
                        let first = (rows.clone().next(), cols.clone().next());
                        if first != (Some(row), Some(col)) {
                            continue;
                        }
                        format!(" rowspan=\"{}\" colspan=\"{}\"", rows.count(), cols.count())
                    }
                    None => String::new(),
                };
                let at = merged.map_or(c, |(m, _)| m.start);
                let css = html_cell_css(wb, sh, at);
                let _ = write!(out, "<td style=\"{css}\"{span}>{}</td>", esc(&crate::display::cell_text(wb, sh, at)));
            }
            out.push_str("</tr>");
            if out.len() > budget {
                return Err(EngineError::Other(format!(
                    "the web page of {} would be larger than this process's {} MB memory budget (--max-memory-mb), so nothing was written: export a smaller range, save as .xlsx, or export the cells with file.exportCsv (streamed)",
                    r.a1(),
                    budget >> 20
                )));
            }
        }
    }
    out.push_str("</table></body></html>");
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_file(path: &str) -> Result<Vec<u8>> {
    // WHIQ: the automation read root applies to every file a command reads; a relative path
    // lies inside it.
    let path = &crate::file_access::resolve_relative(path, crate::file_access::Access::Read);
    crate::file_access::check_read(path).map_err(EngineError::Other)?;
    let meta = std::fs::metadata(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    // WHIQ: a file read whole into memory (CSV, ODS, XLS, XLSB, a picture) may be at most this
    // process's memory budget, and the answer says so; an .xlsx is never read this way (it
    // streams, `open_xlsx_file`).
    let budget = gridcraft_core::memory::budget();
    if meta.len() > budget {
        return Err(EngineError::Other(format!(
            "{path} is {} MB; this kind of file is read whole into memory, and this process may use {} MB (--max-memory-mb). Save it as .xlsx (which GridCraft streams) or raise the engine's memory limit",
            meta.len() >> 20,
            budget >> 20
        )));
    }
    std::fs::read(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

/// WHIQ: the size of the file at `path`, inside the read root; `None` when it cannot be told (the read that follows says why).
#[cfg(not(target_arch = "wasm32"))]
pub fn file_len(path: &str) -> Result<Option<u64>> {
    let path = &crate::file_access::resolve_relative(path, crate::file_access::Access::Read);
    crate::file_access::check_read(path).map_err(EngineError::Other)?;
    Ok(std::fs::metadata(path).ok().map(|m| m.len()))
}

#[cfg(target_arch = "wasm32")]
pub fn file_len(_path: &str) -> Result<Option<u64>> {
    Ok(None)
}

/// WHIQ: the file at `path` opened for reading, inside the read root (readers that stream it).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_for_read(path: &str) -> Result<std::fs::File> {
    let path = &crate::file_access::resolve_relative(path, crate::file_access::Access::Read);
    crate::file_access::check_read(path).map_err(EngineError::Other)?;
    std::fs::File::open(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

/// WHIQ: an `.xlsx` (or `.xlsm`, `.xltx`…) package read straight from its file: never whole into
/// memory, every sheet streamed from the zip. `Ok(None)` when the file is not such a package
/// (the caller reads it as bytes).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_xlsx_file(path: &str) -> Result<Option<(Workbook, Vec<String>)>> {
    crate::register_hooks();
    let path = &crate::file_access::resolve_relative(path, crate::file_access::Access::Read);
    crate::file_access::check_read(path).map_err(EngineError::Other)?;
    let file = std::fs::File::open(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    if gridcraft_xlsx::sniff_file(&file) != gridcraft_xlsx::Format::Xlsx {
        return Ok(None);
    }
    let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);
    let (mut wb, report) =
        gridcraft_xlsx::read_xlsx_file_with(file, XLSX_FUNCTIONS).map_err(|e| EngineError::Other(format!("We can't open '{name}': {e}")))?;
    fit_imported_rows(&mut wb);
    Ok(Some((wb, report.warnings)))
}

#[cfg(target_arch = "wasm32")]
pub fn read_file(path: &str) -> Result<Vec<u8>> {
    Err(EngineError::Other(format!("{path}: no file system in the browser")))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_file(path: &str, bytes: &[u8]) -> Result<()> {
    write_file_with(path, &mut |f| {
        use std::io::Write as _;
        f.write_all(bytes).map_err(|e| EngineError::Other(format!("{path}: {e}")))
    })
}

/// WHIQ: [`write_file`] with the bytes written by `fill` straight into the temporary file (a
/// workbook streamed from the model, a file copied): the same root check, atomic rename and
/// `OLD_` policy, and nothing of the file held in memory.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_file_with(path: &str, fill: &mut dyn FnMut(&mut std::fs::File) -> Result<()>) -> Result<()> {
    // WHIQ: the automation write root applies to every file a command writes; a relative path
    // lies inside it.
    let path = &crate::file_access::resolve_relative(path, crate::file_access::Access::Write);
    crate::file_access::check_write(path).map_err(EngineError::Other)?;
    // Write to a temporary file, flush it to disk, then rename: a crash never leaves a
    // half-written workbook.
    let tmp = format!("{path}.sctmp");
    let cleanup = |e: std::io::Error| {
        // A write or rename that fails (full disk, the workbook locked by another app) leaves
        // no temporary file beside the user's workbook.
        let _ = std::fs::remove_file(&tmp);
        EngineError::Other(format!("{path}: {e}"))
    };
    {
        let mut f = std::fs::File::create(&tmp).map_err(cleanup)?;
        if let Err(e) = fill(&mut f) {
            drop(f);
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        f.sync_all().map_err(cleanup)?;
    }
    let target = std::path::Path::new(path);
    // WHIQ: an existing file is never replaced silently while the keep-old policy is on
    // (`gridcraft-cli mcp`): it is renamed `OLD_<name>` first, unless the call allowed
    // overwriting or this process wrote that file itself.
    let kept = match save_policy::keep_old_for(target) {
        Some(old) => {
            std::fs::rename(target, &old).map_err(cleanup)?;
            Some(old)
        }
        None => None,
    };
    if let Err(e) = std::fs::rename(&tmp, path) {
        if let Some(old) = &kept {
            let _ = std::fs::rename(old, target);
        }
        return Err(cleanup(e));
    }
    // The rename itself reaches the disk once the folder is flushed (best effort: not every
    // platform lets a folder be opened).
    if let Some(dir) = target.parent().filter(|d| !d.as_os_str().is_empty())
        && let Ok(d) = std::fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    save_policy::wrote(target, kept);
    Ok(())
}

/// WHIQ: what a save does with a file already at its destination, and the report of what it did.
///
/// Off by default (upstream behaviour: a save replaces the file). `gridcraft-cli mcp` turns the
/// keep-old policy on for the whole process ([`save_policy::keep_old_files`]): an existing file is
/// renamed `OLD_<name>` (`OLD_<stem>-2.<ext>`… when that name is taken too) before the new one is
/// put in its place, unless the call runs inside [`save_policy::allow_overwrite`] or the file is
/// one this process saved itself earlier. Every rename is reported ([`save_policy::take_reports`]).
#[cfg(not(target_arch = "wasm32"))]
pub mod save_policy {
    use std::cell::{Cell, RefCell};
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    static KEEP_OLD: AtomicBool = AtomicBool::new(false);
    static OWN: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

    thread_local! {
        static OVERWRITE: Cell<bool> = const { Cell::new(false) };
        static REPORTS: RefCell<Vec<Report>> = const { RefCell::new(Vec::new()) };
    }

    /// One file a save put in place.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Report {
        pub path: PathBuf,
        /// Where the file that was there before went (`OLD_<name>`), if there was one.
        pub previous_renamed_to: Option<PathBuf>,
    }

    /// Turn the keep-old policy on (or off) for the whole process.
    pub fn keep_old_files(on: bool) {
        KEEP_OLD.store(on, Ordering::SeqCst);
    }

    pub fn keeps_old_files() -> bool {
        KEEP_OLD.load(Ordering::SeqCst)
    }

    /// Run `f` with overwriting allowed on this thread (`overwrite: true` on a call).
    pub fn allow_overwrite<T>(on: bool, f: impl FnOnce() -> T) -> T {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                OVERWRITE.with(|o| o.set(self.0));
            }
        }
        let _restore = Restore(OVERWRITE.with(|o| o.replace(on)));
        f()
    }

    /// The saves made on this thread since the last call.
    pub fn take_reports() -> Vec<Report> {
        REPORTS.with(|r| std::mem::take(&mut *r.borrow_mut()))
    }

    fn key(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
    }

    fn own(path: &Path) -> bool {
        let k = key(path);
        OWN.lock().map(|g| g.as_ref().is_some_and(|s| s.contains(&k))).unwrap_or(false)
    }

    /// The name the file at `target` must be moved to before it is replaced, if it must be.
    pub(crate) fn keep_old_for(target: &Path) -> Option<PathBuf> {
        // WHIQ parity pass: every existing file is kept, the server's own earlier saves too (the
        // contract's rule in every craft app: only `overwrite: true` replaces a file).
        if !keeps_old_files() || OVERWRITE.with(Cell::get) || !target.is_file() {
            return None;
        }
        Some(old_name(target))
    }

    /// Whether this process wrote `path` earlier (kept for callers that ask).
    pub fn written_here(path: &Path) -> bool {
        own(path)
    }

    /// `dir/OLD_<name>`, or the first free `dir/OLD_<N>_<name>` (N from 2): the names every
    /// craft app uses.
    pub fn old_name(target: &Path) -> PathBuf {
        let dir = target.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let first = dir.join(format!("OLD_{name}"));
        if !first.exists() {
            return first;
        }
        // (item 26, A33: no count — past 9,999 the first OLD_ copy was overwritten, against "an OLD_ file is never replaced")
        (2..=u64::MAX).map(|n| dir.join(format!("OLD_{n}_{name}"))).find(|p| !p.exists()).unwrap_or(first)
    }

    pub(crate) fn wrote(target: &Path, previous: Option<PathBuf>) {
        if let Ok(mut g) = OWN.lock() {
            g.get_or_insert_with(HashSet::new).insert(key(target));
        }
        REPORTS.with(|r| r.borrow_mut().push(Report { path: target.to_path_buf(), previous_renamed_to: previous }));
    }
}

#[cfg(target_arch = "wasm32")]
pub fn write_file(path: &str, _bytes: &[u8]) -> Result<()> {
    Err(EngineError::Other(format!("{path}: no file system in the browser")))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk.first().copied().unwrap_or(0), chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.split_once(',').filter(|(h, _)| h.starts_with("data:")).map(|(_, b)| b).unwrap_or(s);
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        let v = B64.iter().position(|&x| x == c)? as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Pixel size of a PNG or JPEG from its header.
pub fn image_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        let w = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
        let h = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
        return Some((w, h));
    }
    if data.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 9 < data.len() {
            if *data.get(i)? != 0xFF {
                i += 1;
                continue;
            }
            let marker = *data.get(i + 1)?;
            let len = u16::from_be_bytes([*data.get(i + 2)?, *data.get(i + 3)?]) as usize;
            if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                let h = u16::from_be_bytes([*data.get(i + 5)?, *data.get(i + 6)?]) as u32;
                let w = u16::from_be_bytes([*data.get(i + 7)?, *data.get(i + 8)?]) as u32;
                return Some((w, h));
            }
            i += 2 + len;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_export_writes_every_row() {
        // WHIQ (item 68): no 100,001-row cap; the memory budget bounds a web page (tests/clipboard_budget.rs)
        let mut wb = Workbook::new();
        let sh = wb.sheet_mut(0).unwrap();
        sh.set_value(CellRef::new(0, 0), gridcraft_core::Value::text("near"));
        sh.set_value(CellRef::new(149_999, 0), gridcraft_core::Value::text("far"));
        let html = String::from_utf8(save_bytes(&wb, "book.html").unwrap()).unwrap();
        assert!(html.contains(">near</td>") && html.contains(">far</td>"));
        assert_eq!(html.matches("<tr>").count(), 150_000);
    }

    #[test]
    fn macros_are_saved_only_into_xlsm() {
        let mut wb = Workbook::new();
        wb.vba_project = Some(b"vba".to_vec());
        let has_macros = |path: &str| {
            let bytes = save_bytes(&wb, path).unwrap();
            gridcraft_xlsx::read_xlsx(&bytes).unwrap().0.vba_project.is_some()
        };
        assert!(has_macros("book.xlsm"));
        assert!(has_macros("BOOK.XLSM"));
        assert!(!has_macros("book.xlsx"), "an .xlsx never carries a VBA project");
        assert!(has_macros("book.xltm"), "a macro-enabled template keeps the VBA project");
        assert!(!has_macros("book.xltx"), "a macro-free template never carries a VBA project");
        assert!(wb.vba_project.is_some(), "the open workbook keeps its macros");
    }

    #[test]
    fn csv_named_history_does_not_get_the_reserved_sheet_name() {
        for file in ["History.csv", "hIsToRy.csv", "history.tsv"] {
            let (wb, _) = open_bytes(file, b"1\n").unwrap();
            let name = wb.sheets[0].name.clone();
            assert!(wb.check_sheet_name(&name, Some(0)).is_ok(), "{file} opened as {name:?}");
        }
        let (wb, _) = open_bytes("Sales.csv", b"1\n").unwrap();
        assert_eq!(wb.sheets[0].name, "Sales");
    }

    /// A save that can't be put in place (here a folder already has the workbook's name, as
    /// with a file another app holds locked) fails without leaving `<name>.sctmp` behind.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn failed_save_leaves_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!("gridcraft-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let blocked = dir.join("Book1.xlsx");
        std::fs::create_dir(&blocked).unwrap();
        assert!(write_file(blocked.to_str().unwrap(), b"workbook").is_err());
        assert!(!dir.join("Book1.xlsx.sctmp").exists(), "the temporary file is removed");
        // An ordinary save still works and leaves only the workbook.
        let ok = dir.join("Book2.xlsx");
        write_file(ok.to_str().unwrap(), b"workbook").unwrap();
        assert_eq!(std::fs::read(&ok).unwrap(), b"workbook");
        assert!(!dir.join("Book2.xlsx.sctmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// WHIQ: with the keep-old policy on, a save never replaces a file silently: the previous
    /// file becomes `OLD_<name>` (then `OLD_2_<name>`, `OLD_3_<name>`…), even the process's own
    /// earlier save (parity pass), and overwriting needs `allow_overwrite`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn keep_old_policy_renames_the_previous_file() {
        let dir = std::env::temp_dir().join(format!("gridcraft-keep-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let book = dir.join("Book.xlsx");
        std::fs::write(&book, b"customer").unwrap();
        save_policy::keep_old_files(true);
        let _ = save_policy::take_reports();
        write_file(book.to_str().unwrap(), b"v1").unwrap();
        assert_eq!(std::fs::read(dir.join("OLD_Book.xlsx")).unwrap(), b"customer");
        assert_eq!(std::fs::read(&book).unwrap(), b"v1");
        let r = save_policy::take_reports();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].previous_renamed_to.as_deref(), Some(dir.join("OLD_Book.xlsx").as_path()));
        // Our own save is kept too, under the next free OLD_ name.
        write_file(book.to_str().unwrap(), b"v2").unwrap();
        assert_eq!(save_policy::take_reports()[0].previous_renamed_to.as_deref(), Some(dir.join("OLD_2_Book.xlsx").as_path()));
        assert_eq!(std::fs::read(dir.join("OLD_2_Book.xlsx")).unwrap(), b"v1");
        // Another file already there, with OLD_ taken: OLD_2_<name>.
        let other = dir.join("Other.xlsx");
        std::fs::write(&other, b"a").unwrap();
        std::fs::write(dir.join("OLD_Other.xlsx"), b"older").unwrap();
        write_file(other.to_str().unwrap(), b"b").unwrap();
        assert_eq!(std::fs::read(dir.join("OLD_2_Other.xlsx")).unwrap(), b"a");
        assert_eq!(std::fs::read(dir.join("OLD_Other.xlsx")).unwrap(), b"older");
        // overwrite: true replaces without a copy.
        let third = dir.join("Third.csv");
        std::fs::write(&third, b"a").unwrap();
        save_policy::allow_overwrite(true, || write_file(third.to_str().unwrap(), b"b")).unwrap();
        assert!(!dir.join("OLD_Third.csv").exists());
        save_policy::keep_old_files(false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A minimal compound (CFB/OLE2) file — FAT in sector 0, directory in sector 1 — holding a
    /// root entry and the given stream names.
    fn cfb(streams: &[&str]) -> Vec<u8> {
        let mut b = vec![0u8; 512 * 3];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        put(0, &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
        put(30, &9u16.to_le_bytes());
        put(44, &1u32.to_le_bytes());
        put(48, &1u32.to_le_bytes());
        put(68, &0xFFFF_FFFEu32.to_le_bytes());
        for i in 1..109 {
            put(76 + i * 4, &0xFFFF_FFFFu32.to_le_bytes());
        }
        put(512, &0xFFFF_FFFDu32.to_le_bytes());
        put(516, &0xFFFF_FFFEu32.to_le_bytes());
        for (k, name) in std::iter::once("Root Entry").chain(streams.iter().copied()).enumerate() {
            let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            put(1024 + k * 128, &units);
            put(1024 + k * 128 + 64, &(units.len() as u16 + 2).to_le_bytes());
        }
        b
    }

    /// Cut-list rows as a CAD/CAM program exports them: `;`-separated, CRLF, part codes in the last
    /// two columns, a part name containing a comma.
    const CUT_LIST: &str = "1;511;184;P3_L1_led;2162PE;16;1MM_2162PE;1MM_2162PE;;;1244121406FB;\r\n\
                            1;562.5;510;Komoda, lijevo;2162PE;19;1MM_2162PE;;;;12441214071A;124412140710\r\n";

    #[test]
    fn csv_save_keeps_the_separator_it_was_opened_with() {
        let (wb, _) = open_bytes("cut list.csv", CUT_LIST.as_bytes()).unwrap();
        assert_eq!(wb.csv_delimiter, Some(b';'));
        assert_eq!(String::from_utf8(save_bytes(&wb, "cut list.csv").unwrap()).unwrap(), CUT_LIST);
        // Save As another .csv name keeps it too; a comma file stays a comma file (quoting only
        // fields that contain the separator in use).
        assert_eq!(String::from_utf8(save_bytes(&wb, "copy.CSV").unwrap()).unwrap(), CUT_LIST);
        let commas = "\"Komoda, lijevo\",b\r\n1,x;y\r\n";
        let (wb, _) = open_bytes("plain.csv", commas.as_bytes()).unwrap();
        assert_eq!(String::from_utf8(save_bytes(&wb, "plain.csv").unwrap()).unwrap(), commas);
        // A tab-separated file named .csv round-trips with tabs.
        let tabs = "a\tb\r\n1\t2\r\n";
        let (wb, _) = open_bytes("tabs.csv", tabs.as_bytes()).unwrap();
        assert_eq!(String::from_utf8(save_bytes(&wb, "tabs.csv").unwrap()).unwrap(), tabs);
    }

    #[test]
    fn csv_save_of_a_workbook_not_read_from_csv_uses_commas() {
        let mut wb = Workbook::new();
        if let Some(sh) = wb.sheet_mut(0) {
            sh.set_value(CellRef::new(0, 0), gridcraft_core::Value::text("a"));
            sh.set_value(CellRef::new(0, 1), gridcraft_core::Value::Number(1.0));
        }
        assert_eq!(save_bytes(&wb, "new.csv").unwrap(), b"a,1\r\n");
        // Through .xlsx the CSV origin is gone, as in Excel.
        let (from_csv, _) = open_bytes("cut list.csv", CUT_LIST.as_bytes()).unwrap();
        let (reopened, _) = open_bytes("book.xlsx", &save_bytes(&from_csv, "book.xlsx").unwrap()).unwrap();
        assert_eq!(reopened.csv_delimiter, None);
        assert!(String::from_utf8(save_bytes(&reopened, "again.csv").unwrap()).unwrap().starts_with("1,511,184,"));
        // A .tsv/.txt saved as .csv gets commas; as .tsv it keeps tabs.
        let (tsv, _) = open_bytes("list.txt", b"a\tb\r\n").unwrap();
        assert_eq!(save_bytes(&tsv, "list.csv").unwrap(), b"a,b\r\n");
        assert_eq!(save_bytes(&tsv, "list.tsv").unwrap(), b"a\tb\r\n");
    }

    #[test]
    fn encrypted_workbook_is_reported_not_misread() {
        let file = gridcraft_xlsx::testing::encrypt_workbook(b"package", "pw");
        let msg = open_bytes("secret.xlsx", &file).unwrap_err().to_string();
        assert!(msg.contains(PASSWORD_REQUIRED), "got: {msg}");
        assert!(!msg.contains("zip"), "must not surface the zip error: {msg}");
        // A compound file naming the streams but unreadable is damage: no password is asked for,
        // and none helps.
        let file = cfb(&["EncryptionInfo", "EncryptedPackage"]);
        for password in [None, Some("pw")] {
            let msg = open_bytes_with_password("secret.xlsx", &file, password).unwrap_err().to_string();
            assert!(msg.contains("damaged") && !msg.contains(PASSWORD_REQUIRED), "got: {msg}");
        }
    }

    #[test]
    fn encryption_no_password_opens_is_reported_without_asking_for_one() {
        let info: &[u8] = &[3, 0, 2, 0, 4, 0, 0, 0]; // Standard header flags: RC4, not AES
        let file = gridcraft_xlsx::testing::compound_file(&[("EncryptionInfo", info), ("EncryptedPackage", &[0; 8])]);
        let msg = open_bytes("rc4.xlsx", &file).unwrap_err().to_string();
        assert!(msg.contains("RC4") && !msg.contains(PASSWORD_REQUIRED), "got: {msg}");
        let irm = gridcraft_xlsx::testing::compound_file(&[("EncryptedPackage", &[0; 8])]);
        let msg = open_bytes("irm.xlsx", &irm).unwrap_err().to_string();
        assert!(msg.contains("rights-management") && !msg.contains("damaged"), "got: {msg}");
    }

    #[test]
    fn other_compound_files_are_not_called_encrypted() {
        let err = open_bytes("old.doc", &cfb(&["WordDocument", "\u{5}SummaryInformation"])).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("not an Excel workbook"), "got: {msg}");
        assert!(!msg.contains("password"), "got: {msg}");
    }

    /// Save As CSV/TSV writes cells as displayed: number formats applied, formula results,
    /// whole values in narrow columns (never `#####`), quoting unchanged.
    #[test]
    fn csv_writes_displayed_text() {
        use gridcraft_core::{CellError, Value};
        use gridcraft_model::{Cell, Formula, LineInfo, NumFmt, StyleId};
        let mut wb = Workbook::new();
        let mut styled = |code: &str| wb.styles.derive(StyleId::DEFAULT, |s| s.num_fmt = NumFmt::new(code));
        let (date, money, pct, frac, text, fixed, thousands) =
            (styled("yyyy-mm-dd"), styled("$#,##0.00"), styled("0.0%"), styled("# ?/?"), styled("@"), styled("0.00"), styled("#,##0"));
        let sh = wb.sheet_mut(0).unwrap();
        let cells = [
            ("A1", Cell { value: Value::Number(46023.0), formula: None, style: date }),
            ("B1", Cell { value: Value::Number(1234.5), formula: None, style: money }),
            ("C1", Cell { value: Value::Number(0.125), formula: None, style: pct }),
            ("D1", Cell { value: Value::Number(1.5), formula: None, style: frac }),
            ("E1", Cell { value: Value::text("007"), formula: None, style: text }),
            ("F1", Cell { value: Value::Error(CellError::NA), formula: None, style: money }),
            ("G1", Cell { value: Value::Bool(true), formula: None, style: StyleId::DEFAULT }),
            ("A2", Cell { value: Value::Number(46024.0), style: date, ..Cell::formula(Formula::new("A1+1")) }),
            ("B2", Cell { value: Value::Number(12345678.9), formula: None, style: fixed }),
            ("C2", Cell { value: Value::Number(-0.25), formula: None, style: StyleId::DEFAULT }),
            ("D2", Cell { value: Value::Number(1234567.0), formula: None, style: thousands }),
        ];
        for (a, c) in cells {
            sh.set_cell(CellRef::parse(a).unwrap(), c);
        }
        // Column B is far too narrow for its numbers: the grid shows #####, the file must not.
        sh.cols.insert(1, LineInfo { size: Some(1.0), ..Default::default() });
        sh.show_formulas = true;
        let csv = String::from_utf8(save_bytes(&wb, "out.csv").unwrap()).unwrap();
        assert_eq!(csv, "2026-01-01,\"$1,234.50\",12.5%,1 1/2,007,#N/A,TRUE\r\n2026-01-02,12345678.90,-0.25,\"1,234,567\"\r\n");
        let tsv = String::from_utf8(save_bytes(&wb, "out.tsv").unwrap()).unwrap();
        assert!(tsv.starts_with("2026-01-01\t$1,234.50\t12.5%\t"), "{tsv}");
    }

    #[test]
    fn delimited_exports_preserve_general_precision_and_explicit_number_formats() {
        use gridcraft_core::Value;
        use gridcraft_model::{Cell, NumFmt, StyleId};
        let mut workbook = Workbook::new();
        let scientific = workbook.styles.derive(StyleId::DEFAULT, |style| style.num_fmt = NumFmt::new("0.00E+00"));
        let sheet = workbook.sheet_mut(0).unwrap();
        sheet.set_cell(CellRef::new(0, 0), Cell { value: Value::Number(124412140710.0), ..Default::default() });
        sheet.set_cell(CellRef::new(0, 1), Cell { value: Value::Number(1.23456789012345), ..Default::default() });
        sheet.set_cell(CellRef::new(0, 2), Cell { value: Value::Number(124412140710.0), style: scientific, ..Default::default() });
        for (path, separator) in [("data.csv", ","), ("data.tsv", "\t")] {
            let output = String::from_utf8(save_bytes(&workbook, path).unwrap()).unwrap();
            assert_eq!(output, format!("124412140710{separator}1.23456789012345{separator}1.24E+11\r\n"));
        }
    }

    #[test]
    fn template_extension_saves_template_content_type() {
        let bytes = save_bytes(&Workbook::new(), "Budget.xltx").unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut types = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("[Content_Types].xml").unwrap(), &mut types).unwrap();
        assert!(
            types.contains(
                r#"PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml""#
            ),
            "{types}"
        );
    }

    #[test]
    fn content_wins_over_a_mismatched_extension() {
        let mut wb = Workbook::new();
        wb.sheet_mut(0).unwrap().set_value(CellRef::new(0, 0), gridcraft_core::Value::Number(7.0));
        let package = save_bytes(&wb, "book.xlsx").unwrap();
        for name in ["book.xlsx", "book.ods", "book.xlsb", "book.csv"] {
            let (opened, _) = open_bytes(name, &package).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(opened.sheet(0).unwrap().value(CellRef::new(0, 0)), gridcraft_core::Value::Number(7.0), "{name}");
        }
        for name in ["data.xlsx", "data.csv"] {
            let (opened, _) = open_bytes(name, b"a,b\n1,2\n").unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(opened.sheet(0).unwrap().value(CellRef::new(0, 1)), gridcraft_core::Value::text("b"), "{name}");
        }
    }

    /// Two cells at the grid's opposite corners (17 GB of commas when rows were padded) export to
    /// a few MB, with no refusal, and read back to the same two cells.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn whiq_a_two_corner_sheet_exports_small_and_reads_back() {
        let mut wb = Workbook::new();
        let last = CellRef::new(gridcraft_core::MAX_ROWS - 1, gridcraft_core::MAX_COLS - 1);
        wb.sheet_mut(0).unwrap().set_value(CellRef::new(0, 0), gridcraft_core::Value::text("a"));
        wb.sheet_mut(0).unwrap().set_value(last, gridcraft_core::Value::text("b"));
        let dir = std::env::temp_dir().join(format!("gridcraft-two-corners-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("corners.csv");
        let path = path.to_str().unwrap();
        let sh = wb.sheet(0).unwrap();
        let (rows, bytes) = export_csv_range(&wb, sh, sh.used_range(), b',', path).unwrap();
        assert_eq!(rows, u64::from(gridcraft_core::MAX_ROWS));
        assert!(bytes < 5 << 20, "{bytes} bytes");
        let (back, _) = open_bytes("corners.csv", &std::fs::read(path).unwrap()).unwrap();
        let back = back.sheet(0).unwrap();
        assert_eq!(back.cells.len(), 2);
        assert_eq!(back.value(CellRef::new(0, 0)), gridcraft_core::Value::text("a"));
        assert_eq!(back.value(last), gridcraft_core::Value::text("b"));
        assert!(free_space_for(path).is_some_and(|f| f > 0), "the free space of the disk is known");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Cells whose spill file was damaged are not saved as an empty sheet, in any format.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn whiq_a_damaged_spill_refuses_every_save() {
        let mut wb = Workbook::new();
        wb.sheet_mut(0).unwrap().set_value(CellRef::new(0, 0), gridcraft_core::Value::text("precious"));
        let sheet = std::sync::Arc::get_mut(&mut wb.sheets[0]).unwrap();
        assert!(sheet.cells.spill().unwrap());
        let path = sheet.cells.describe_source().unwrap().trim_start_matches("spill file ").to_string();
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(0).unwrap();
        let dir = std::env::temp_dir().join(format!("gridcraft-damaged-spill-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.csv", "a.tsv", "a.json", "a.xlsx", "a.html"] {
            let target = dir.join(name);
            let err = save_to_path(&wb, target.to_str().unwrap(), None).unwrap_err().to_string();
            assert!(err.contains("could not be read back"), "{name}: {err}");
            assert!(!target.exists(), "{name}: nothing was written");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
