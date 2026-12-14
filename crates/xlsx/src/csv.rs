//! CSV import and export (RFC 4180 with the usual real-world leniency).

use std::sync::Arc;

use gridcraft_core::parse::parse_input;
use gridcraft_core::{CellRef, MAX_COLS, MAX_ROWS, RangeRef, Value};
use gridcraft_model::{Cell, NumFmt, Sheet, StyleId, Workbook};

use crate::{CsvOptions, IoError};

/// Windows-1252 code points for bytes 0x80–0x9F (others map to Latin-1).
const CP1252: [u32; 32] = [
    0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019,
    0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
];

/// Windows-1256 (Arabic) code points for bytes 0x80–0xFF.
const CP1256: [u32; 128] = [
    0x20AC, 0x067E, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0679, 0x2039, 0x0152, 0x0686, 0x0698, 0x0688,
    0x06AF, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x06A9, 0x2122, 0x0691, 0x203A, 0x0153, 0x200C, 0x200D, 0x06BA,
    0x00A0, 0x060C, 0x00A2, 0x00A3, 0x00A4, 0x00A5, 0x00A6, 0x00A7, 0x00A8, 0x00A9, 0x06BE, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x00AF,
    0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00B4, 0x00B5, 0x00B6, 0x00B7, 0x00B8, 0x00B9, 0x061B, 0x00BB, 0x00BC, 0x00BD, 0x00BE, 0x061F,
    0x06C1, 0x0621, 0x0622, 0x0623, 0x0624, 0x0625, 0x0626, 0x0627, 0x0628, 0x0629, 0x062A, 0x062B, 0x062C, 0x062D, 0x062E, 0x062F,
    0x0630, 0x0631, 0x0632, 0x0633, 0x0634, 0x0635, 0x0636, 0x00D7, 0x0637, 0x0638, 0x0639, 0x063A, 0x0640, 0x0641, 0x0642, 0x0643,
    0x00E0, 0x0644, 0x00E2, 0x0645, 0x0646, 0x0647, 0x0648, 0x00E7, 0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x0649, 0x064A, 0x00EE, 0x00EF,
    0x064B, 0x064C, 0x064D, 0x064E, 0x00F4, 0x064F, 0x0650, 0x00F7, 0x0651, 0x00F9, 0x0652, 0x00FB, 0x00FC, 0x200E, 0x200F, 0x06D2,
];

/// The single-byte code page a text that is not UTF-8 was written in, told from its bytes (WHIQ
/// item 30, owner: "Arabic CSV: encoding detected from the bytes"). Arabic in Windows-1256 is
/// words with no ASCII letter holding an Arabic letter's byte; Western text in Windows-1252 has
/// its accented letters inside words of ASCII letters ("café"). Whichever kind of word is the more
/// common decides. A word of symbols both code pages share (€, £, °, «», a dash) counts for
/// neither.
pub fn single_byte_code_page(bytes: &[u8]) -> u16 {
    // The bytes that are an Arabic letter in Windows-1256 and an accented Latin letter in
    // Windows-1252 (the letters both pages share, à â ç è é ê ë î ï ô ù û ü, and × ÷, left out).
    let arabic = |b: u8| matches!(b, 0xC1..=0xD6 | 0xD8..=0xDF | 0xE1 | 0xE3..=0xE6 | 0xEC | 0xED | 0xF0..=0xF3 | 0xF5 | 0xF6 | 0xF8 | 0xFA);
    let (mut arabic_words, mut mixed_words) = (0usize, 0usize);
    for word in bytes.split(|b| b.is_ascii_whitespace() || b.is_ascii_punctuation() || b.is_ascii_digit()) {
        if !word.iter().any(|b| *b >= 0x80) {
            continue;
        }
        if word.iter().any(u8::is_ascii_alphabetic) {
            mixed_words += 1;
        } else if word.iter().any(|b| arabic(*b)) {
            arabic_words += 1;
        }
    }
    if arabic_words > mixed_words { 1256 } else { 1252 }
}

/// Decodes CSV bytes: UTF-8/UTF-16 BOMs, else UTF-8, else the single-byte code page its bytes
/// show ([`single_byte_code_page`]: Windows-1256 Arabic or Windows-1252 Western).
pub fn decode_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let utf16 = |b: &[u8], le: bool| -> String {
        let units = b.as_chunks::<2>().0.iter().map(|c| if le { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) });
        char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect()
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) if single_byte_code_page(bytes) == 1256 => bytes
            .iter()
            .map(|&b| match b {
                0x80..=0xFF => char::from_u32(CP1256.get((b - 0x80) as usize).copied().unwrap_or(0xFFFD)).unwrap_or('\u{FFFD}'),
                _ => b as char,
            })
            .collect(),
        Err(_) => bytes
            .iter()
            .map(|&b| match b {
                0x80..=0x9F => char::from_u32(CP1252.get((b - 0x80) as usize).copied().unwrap_or(0xFFFD)).unwrap_or('\u{FFFD}'),
                _ => b as char,
            })
            .collect(),
    }
}

/// Picks comma, semicolon or tab: the candidate with the most consistent count per line
/// (outside quotes) over the first non-blank lines. A candidate must appear on every such line, otherwise comma wins.
pub fn sniff_delimiter(text: &str, quote: char) -> u8 {
    let mut best = (b',', 0usize, 0usize);
    for d in [',', ';', '\t'] {
        let mut counts = vec![];
        let mut n = 0usize;
        let mut in_q = false;
        let mut blank = true;
        // AGREED LIMIT (owner, 2026-11-28): the first 64K characters and 20 non-blank lines — what the separator is found from — why:
        // item 26 rule 5, "Timers, memory, and safety - agreed" — arbitrary by agreement (the separator found is said when the file opens).
        for ch in text.chars().take(64 * 1024) {
            if !in_q && ch == '\n' {
                // Blank lines carry no delimiter evidence.
                if !blank {
                    counts.push(n);
                }
                n = 0;
                blank = true;
                if counts.len() >= 20 {
                    break;
                }
                continue;
            }
            if ch != '\r' {
                blank = false;
            }
            if ch == quote {
                in_q = !in_q;
            } else if !in_q && ch == d {
                n += 1;
            }
        }
        if !blank {
            counts.push(n);
        }
        let min = counts.iter().copied().min().unwrap_or(0);
        let total: usize = counts.iter().sum();
        if min > 0 && (min, total) > (best.1, best.2) {
            best = (d as u8, min, total);
        }
    }
    best.0
}

/// Splits CSV text into records of fields.
fn parse_records(text: &str, delim: char, quote: char, mut on_record: impl FnMut(Vec<String>) -> bool) {
    let mut field = String::new();
    let mut record: Vec<String> = vec![];
    let mut in_q = false;
    let mut chars = text.chars().peekable();
    let mut field_started_quoted = false;
    while let Some(c) = chars.next() {
        if in_q {
            if c == quote {
                if chars.peek() == Some(&quote) {
                    field.push(quote);
                    chars.next();
                } else {
                    in_q = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        if c == quote && field.is_empty() && !field_started_quoted {
            in_q = true;
            field_started_quoted = true;
        } else if c == delim {
            record.push(std::mem::take(&mut field));
            field_started_quoted = false;
        } else if c == '\r' || c == '\n' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            record.push(std::mem::take(&mut field));
            field_started_quoted = false;
            if !on_record(std::mem::take(&mut record)) {
                return;
            }
        } else {
            field.push(c);
        }
    }
    if !field.is_empty() || !record.is_empty() || field_started_quoted {
        record.push(field);
        on_record(record);
    }
}

pub fn read_csv(bytes: &[u8], opts: &CsvOptions) -> Result<Workbook, IoError> {
    read_csv_noted(bytes, opts).map(|(wb, _)| wb)
}

/// WHIQ (item 26, B20 / B21 / B22): [`read_csv`] with what the reader decided or could not keep, in words: a text that is not
/// UTF-8 read as Windows-1252, the separator it found, rows or columns past the sheet's edge not loaded (Excel warns too).
pub fn read_csv_noted(bytes: &[u8], opts: &CsvOptions) -> Result<(Workbook, Vec<String>), IoError> {
    let mut notes = Vec::new();
    let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]) || bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if !bom && std::str::from_utf8(bytes).is_err() {
        notes.push(if single_byte_code_page(bytes) == 1256 {
            "the file is not UTF-8 text: its bytes read as Windows-1256 (Arabic), and it was read so; if its text shows wrongly, save the file as UTF-8 and open it again".to_string()
        } else {
            "the file is not UTF-8 text: it was read as Windows-1252 (Western European); text in another code page shows wrongly: save the file as UTF-8 and open it again".to_string()
        });
    }
    let text = decode_text(bytes);
    let quote = if opts.quote == 0 { '"' } else { opts.quote as char };
    let delim = if opts.delimiter == 0 { sniff_delimiter(&text, quote) } else { opts.delimiter } as char;
    if delim == quote {
        return Err(IoError::Format("the delimiter and quote character must differ".into()));
    }
    if opts.delimiter == 0 {
        let name = match delim {
            ',' => "commas",
            ';' => "semicolons",
            '\t' => "tabs",
            _ => "another character",
        };
        notes.push(format!("the fields were read as separated by {name}, the separator found in the file's first lines"));
    }
    let (mut rows_cut, mut cols_cut) = (false, false);
    let mut wb = Workbook::new();
    wb.date_system = opts.date_system;
    wb.csv_delimiter = u8::try_from(delim).ok();
    let mut sheet = Sheet::new("Sheet1");
    let mut styles = std::mem::take(&mut wb.styles);
    let mut fmt_cache: Vec<(&'static str, StyleId)> = vec![];
    let mut row: u32 = 0;
    let (mut formulas, mut not_formulas) = (0usize, 0usize);
    parse_records(&text, delim, quote, |rec| {
        if row >= MAX_ROWS {
            rows_cut = true;
            return false;
        }
        // A blank line is an empty row.
        for (col, f) in rec.into_iter().enumerate() {
            if col as u32 >= MAX_COLS {
                cols_cut = true;
                break;
            }
            if f.is_empty() {
                continue;
            }
            let pos = CellRef::new(row, col as u32);
            // WHIQ (item 78): a field that starts with "=" and reads as a formula is entered as one, as Excel opens a CSV (it was
            // kept as text without a word); one that does not read stays text, and the answer says how many of each. A field that
            // starts with "+" or "-" and is not a number is a formula too, as Excel (and GridCraft's typing) takes it (review of item 78)
            let signed = (f.starts_with('+') || f.starts_with('-')) && matches!(parse_input(&f, opts.date_system).value, Value::Text(_));
            let formula = (opts.parse_values && opts.formulas && f.len() > 1 && (f.starts_with('=') || signed))
                .then(|| gridcraft_formula::parse(f.strip_prefix('=').unwrap_or(&f)).is_ok());
            if formula == Some(true) {
                formulas += 1;
                sheet
                    .cells
                    .set(pos, Cell { value: Value::Empty, formula: Some(Arc::new(gridcraft_model::Formula::new(&f))), style: StyleId::DEFAULT });
                continue;
            }
            if formula == Some(false) {
                not_formulas += 1;
                sheet.cells.set(pos, Cell::value(Value::Text(Arc::from(f))));
                continue;
            }
            let cell = if opts.parse_values {
                let p = parse_input(&f, opts.date_system);
                let style = match p.format {
                    Some(code) => match fmt_cache.iter().find(|(c, _)| *c == code) {
                        Some((_, id)) => *id,
                        None => {
                            let id = styles.derive(StyleId::DEFAULT, |s| s.num_fmt = NumFmt::new(code));
                            fmt_cache.push((code, id));
                            id
                        }
                    },
                    None => StyleId::DEFAULT,
                };
                Cell { value: p.value, formula: None, style }
            } else {
                Cell::value(Value::Text(Arc::from(f)))
            };
            sheet.cells.set(pos, cell);
        }
        row += 1;
        true
    });
    wb.styles = styles;
    wb.sheets = vec![Arc::new(sheet)];
    if formulas > 0 {
        notes.push(format!("{formulas} field(s) starting with \"=\", \"+\" or \"-\" were entered as formulas, as Excel opens a CSV"));
    }
    if not_formulas > 0 {
        notes.push(format!("{not_formulas} field(s) starting with \"=\", \"+\" or \"-\" do not read as formulas and were kept as text"));
    }
    if rows_cut {
        notes.push(format!("the file has more rows than a sheet holds ({MAX_ROWS}): the rows after it were not loaded"));
    }
    if cols_cut {
        notes.push(format!("some lines have more fields than a sheet has columns ({MAX_COLS}): the fields after it were not loaded"));
    }
    Ok((wb, notes))
}

/// Writes the sheet's used range as CSV (CRLF line ends, UTF-8 without BOM). `cell_text` gives
/// each cell's field text: the caller decides how values look (Save As CSV writes them as
/// displayed, number formats applied); quoting is done here.
///
/// WHIQ: rows are written ragged (see [`write_csv_range_into`]), so two cells far apart make a
/// file of a few bytes, not the whole rectangle between them (`A1` and `XFD1048576` were 16 GiB of
/// commas), and there is no size cap: the file is as big as the data.
pub fn write_csv(sheet: &Sheet, delimiter: u8, cell_text: impl FnMut(CellRef) -> String) -> Result<Vec<u8>, IoError> {
    let mut out = Vec::new();
    if let Some(r) = sheet.used_range() {
        write_csv_range_into(sheet, r, delimiter, &mut out, cell_text)?;
    }
    Ok(out)
}

/// The spilled arrays crossing each row of a range, for rows asked in increasing order.
struct RowSpills {
    /// Spill ranges that reach the range, by first row.
    all: Vec<RangeRef>,
    next: usize,
    active: Vec<RangeRef>,
}

impl RowSpills {
    fn new(sheet: &Sheet, range: RangeRef) -> Self {
        let mut all: Vec<RangeRef> = sheet
            .spill_ranges
            .values()
            .filter(|s| s.end.row >= range.start.row && s.start.row <= range.end.row && s.end.col >= range.start.col && s.start.col <= range.end.col)
            .copied()
            .collect();
        all.sort_by_key(|s| s.start.row);
        RowSpills { all, next: 0, active: Vec::new() }
    }

    fn at(&mut self, row: u32) -> &[RangeRef] {
        while let Some(s) = self.all.get(self.next).filter(|s| s.start.row <= row) {
            self.active.push(*s);
            self.next += 1;
        }
        self.active.retain(|s| s.end.row >= row);
        &self.active
    }
}

/// WHIQ: the cells of `range` as CSV streamed into `w` a row at a time: no size cap (the disk is
/// the bound) and nothing held but one row. Returns the rows written.
///
/// Rows are RAGGED: the empty cells at the end of a row are dropped (the row ends at its last
/// non-empty cell), so a sparse sheet costs what its data costs, not the area of its used range.
/// Two things keep it readable by tools that take the width from the first row and skip blank
/// lines (pandas, Excel): the FIRST row is padded to the width of the range, and a row with
/// nothing in it is one empty quoted field (`""`), not an empty line. Every line starts at the
/// range's first column, and a reader puts each field back in its cell (a row with fewer fields
/// leaves the rest empty). Only the cells that exist (stored, or spilled into) are asked for text.
pub fn write_csv_range_into(
    sheet: &Sheet,
    range: RangeRef,
    delimiter: u8,
    w: &mut dyn std::io::Write,
    mut cell_text: impl FnMut(CellRef) -> String,
) -> Result<u64, IoError> {
    let delim = if delimiter == 0 { ',' } else { delimiter as char };
    let (c0, c1) = (range.start.col, range.end.col);
    let mut spills = RowSpills::new(sheet, range);
    let mut line = String::new();
    let mut rows = 0u64;
    for row in range.start.row..=range.end.row {
        // WHIQ: a safe point for `cancel` in a long export.
        gridcraft_core::cancel::checkpoint();
        line.clear();
        // The column of the last field written (the line starts "before" the first column).
        let mut prev: Option<u32> = None;
        let mut field = |col: u32, t: String, line: &mut String| {
            if t.is_empty() {
                return;
            }
            let gap = col - prev.unwrap_or(c0);
            line.extend(std::iter::repeat_n(delim, gap as usize));
            prev = Some(col);
            if t.contains(delim) || t.contains('"') || t.contains('\n') || t.contains('\r') {
                line.push('"');
                line.push_str(&t.replace('"', "\"\""));
                line.push('"');
            } else {
                line.push_str(&t);
            }
        };
        let crossing = spills.at(row);
        if crossing.is_empty() {
            for (col, _) in sheet.cells.row(row, c0, c1) {
                field(col, cell_text(CellRef::new(row, col)), &mut line);
            }
        } else {
            // Spilled values are not stored cells: walk the columns up to the last one that can
            // hold anything.
            let spill_end = crossing.iter().map(|s| s.end.col.min(c1)).max().unwrap_or(c0);
            let stored_end = sheet.cells.row(row, c0, c1).map(|(c, _)| c).last().unwrap_or(c0);
            for col in c0..=spill_end.max(stored_end) {
                field(col, cell_text(CellRef::new(row, col)), &mut line);
            }
        }
        // The first row is as wide as the range: readers that take their width from it (pandas) see
        // every later row fit. A row with nothing in it is one empty quoted field, not an empty
        // line, which readers skip.
        if row == range.start.row {
            match prev {
                Some(p) => line.extend(std::iter::repeat_n(delim, (c1 - p) as usize)),
                None if c1 > c0 => line.extend(std::iter::repeat_n(delim, (c1 - c0) as usize)),
                None => line.push_str("\"\""),
            }
        } else if prev.is_none() {
            line.push_str("\"\"");
        }
        line.push_str("\r\n");
        w.write_all(line.as_bytes()).map_err(|e| IoError::Zip(format!("writing the CSV: {e}")))?;
        rows += 1;
    }
    Ok(rows)
}
