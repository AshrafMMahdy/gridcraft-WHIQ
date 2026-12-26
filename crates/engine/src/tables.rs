//! Table styles: how a cell inside a table looks (our own palettes, keyed by the familiar
//! `TableStyleLight1…21 / Medium1…28 / Dark1…11` names so files round-trip).

use gridcraft_core::{CellRef, RangeRef};
use gridcraft_model::*;

/// (family, number) from a style name, e.g. `TableStyleMedium2` → ("Medium", 2).
pub fn parse_style_name(name: &str) -> (&'static str, u32) {
    let rest = name.strip_prefix("TableStyle").unwrap_or(name);
    for fam in ["Light", "Medium", "Dark"] {
        if let Some(n) = rest.strip_prefix(fam) {
            let k = n.parse::<u32>().unwrap_or(2).max(1); // the gallery starts at 1; 0 would underflow `n - 1`
            return (fam, k);
        }
    }
    ("Medium", 2)
}

/// Accent theme slot (4..=9) for a style number; 1 and every 7th style are neutral (dk1).
fn accent_for(n: u32) -> Option<u8> {
    let k = (n.saturating_sub(1)) % 7;
    if k == 0 { None } else { Some(3 + k as u8) }
}

/// Header/band/body colours for a table style.
pub struct TableLook {
    pub header_fill: Option<Color>,
    pub header_font: Color,
    pub header_bold: bool,
    pub band_fill: Option<Color>,
    pub body_fill: Option<Color>,
    pub line: Option<Color>,
    pub total_top: Option<Color>,
}

pub fn look(style: &str) -> TableLook {
    let (fam, n) = parse_style_name(style);
    let acc = accent_for(n);
    let base = |tint: i16| match acc {
        Some(a) => Color::Theme(a, tint),
        None => Color::Theme(1, if tint == 0 { 0 } else { tint.clamp(-1000, 1000) }),
    };
    let neutral_light = |tint: i16| match acc {
        Some(a) => Color::Theme(a, tint),
        None => Color::Theme(0, -((1000 - tint).clamp(0, 1000) / 6)),
    };
    match fam {
        "Light" => {
            let group = (n - 1) / 7; // 0: lines only, 1: banded header line, 2: grid
            TableLook {
                header_fill: None,
                header_font: if group == 0 { base(-250) } else { Color::Auto },
                header_bold: true,
                band_fill: Some(neutral_light(800)),
                body_fill: None,
                line: Some(base(0)),
                total_top: Some(base(0)),
            }
        }
        "Dark" => TableLook {
            header_fill: Some(Color::Theme(1, 0)),
            header_font: Color::Theme(0, 0),
            header_bold: true,
            band_fill: Some(base(-250)),
            body_fill: Some(base(0)),
            line: None,
            total_top: Some(Color::Theme(0, 0)),
        },
        _ => TableLook {
            header_fill: Some(base(0)),
            header_font: Color::Theme(0, 0),
            header_bold: true,
            band_fill: Some(neutral_light(800)),
            body_fill: None,
            line: if (n - 1) / 7 == 0 { None } else { Some(base(400)) },
            total_top: Some(base(0)),
        },
    }
}

/// The style a table gives a cell (merged over the cell's own style: explicit fills/fonts win).
pub fn table_cell_style(wb: &Workbook, sheet: usize, t: &Table, c: CellRef) -> Style {
    let own = wb.sheet(sheet).map(|sh| wb.styles.get(sh.style_id(c)).clone()).unwrap_or_default();
    let mut s = own.clone();
    let lk = look(&t.style);
    let is_header = t.header_row && c.row == t.range.start.row;
    let is_total = t.totals_row && c.row == t.range.end.row;
    let data_row = c.row.saturating_sub(t.range.start.row + t.header_row as u32);
    let data_col = c.col - t.range.start.col;
    let explicit_fill = own.fill.pattern != PatternType::None;
    if is_header {
        if let Some(f) = lk.header_fill
            && !explicit_fill
        {
            s.fill = Fill::solid(f);
        }
        if own.font.color == Color::Auto {
            s.font.color = lk.header_font;
        }
        s.font.bold = s.font.bold || lk.header_bold;
        if let Some(l) = lk.line {
            s.borders.bottom = BorderLine { style: BorderStyle::Thin, color: l };
        }
    } else if is_total {
        s.font.bold = true;
        if let Some(l) = lk.total_top {
            s.borders.top = BorderLine { style: BorderStyle::Double, color: l };
        }
    } else {
        let band = (t.banded_rows && data_row.is_multiple_of(2)) || (t.banded_cols && data_col.is_multiple_of(2));
        if !explicit_fill {
            if band {
                if let Some(f) = lk.band_fill {
                    s.fill = Fill::solid(f);
                }
            } else if let Some(f) = lk.body_fill {
                s.fill = Fill::solid(f);
            }
        }
        if let Some(l) = lk.line
            && t.style.contains("Light")
            && c.row == t.range.end.row
        {
            s.borders.bottom = BorderLine { style: BorderStyle::Thin, color: l };
        }
    }
    if (t.first_col && c.col == t.range.start.col) || (t.last_col && c.col == t.range.end.col) {
        s.font.bold = true;
    }
    if t.style.starts_with("TableStyleDark") && !is_header && own.font.color == Color::Auto {
        s.font.color = Color::Theme(0, 0);
    }
    s
}

/// Gallery list of style names.
pub fn gallery() -> Vec<String> {
    let mut v = Vec::new();
    for n in 1..=21 {
        v.push(format!("TableStyleLight{n}"));
    }
    for n in 1..=28 {
        v.push(format!("TableStyleMedium{n}"));
    }
    for n in 1..=11 {
        v.push(format!("TableStyleDark{n}"));
    }
    v
}

/// Editing a table's header row renames the column, as in Excel: an empty or repeated header
/// gets a unique name written back into the cell, and structured references follow the rename.
pub(crate) fn sync_headers(cx: &mut crate::cmd::Ctx) {
    if cx.wb.sheets.iter().all(|s| s.tables.is_empty()) {
        return;
    }
    // (sheet, table name, table range, old column name, new column name)
    let mut renames: Vec<(usize, String, RangeRef, String, String)> = Vec::new();
    let heads: Vec<(usize, RangeRef)> = (0..cx.wb.sheets.len())
        .flat_map(|si| cx.wb.sheet(si).into_iter().flat_map(move |sh| sh.tables.iter().filter(|t| t.header_row).map(move |t| (si, t.range))))
        .map(|(si, r)| (si, RangeRef::new(r.start, CellRef::new(r.start.row, r.end.col))))
        .collect();
    // A structural edit can move anything into a header row: then every header is checked.
    let changed: std::collections::BTreeSet<(usize, CellRef)> = if cx.structural {
        heads.iter().flat_map(|(s, r)| r.iter().map(move |c| (*s, c))).collect()
    } else {
        cx.changed.iter().filter(|(si, c)| heads.iter().any(|(s, r)| s == si && r.contains(*c))).copied().collect()
    };
    // Per table: lower-case column name → column, and the next number to try for a repeated name
    // (both kept up to date, so a wide header row stays linear).
    type Names = (std::collections::HashMap<String, usize>, std::collections::HashMap<String, usize>);
    let mut names: std::collections::HashMap<(usize, usize), Names> = std::collections::HashMap::new();
    for (si, c) in changed {
        let Some(sh) = cx.wb.sheet(si) else { continue };
        let Some(ti) = sh.tables.iter().position(|t| t.header_row && c.row == t.range.start.row && t.range.contains(c)) else { continue };
        let Some(t) = sh.tables.get(ti) else { continue };
        let col = (c.col - t.range.start.col) as usize;
        let Some(old) = t.columns.get(col).map(|x| x.name.clone()) else { continue };
        // A text header names its column as it is: a number format only changes how it looks (an
        // accounting format pads text with spaces), and the file writes the name into the cell.
        let value = sh.value(c);
        let text = match value.as_text() {
            Some(t) => t.to_string(),
            None => crate::display::cell_text(&cx.wb, sh, c),
        };
        // Headers hold constant text: a formula (or a spilled value) there becomes its text.
        let is_text = value.is_text() && sh.cell(c).is_some_and(|x| x.formula.is_none());
        if text == old && is_text {
            continue;
        }
        let (taken, next) = names
            .entry((si, ti))
            .or_insert_with(|| (t.columns.iter().enumerate().map(|(i, x)| (x.name.to_lowercase(), i)).collect(), Default::default()));
        if taken.get(&old.to_lowercase()) == Some(&col) {
            taken.remove(&old.to_lowercase());
        }
        let base = if text.trim().is_empty() { format!("Column{}", col + 1) } else { text.clone() };
        let k = next.entry(base.to_lowercase()).or_insert(2);
        let mut name = base.clone();
        while taken.contains_key(&name.to_lowercase()) {
            name = format!("{base}{k}");
            *k += 1;
        }
        taken.insert(name.to_lowercase(), col);
        let (table, range) = (t.name.clone(), t.range);
        let Some(sh) = cx.wb.sheet_mut(si) else { continue };
        if let Some(x) = sh.tables.get_mut(ti).and_then(|t| t.columns.get_mut(col)) {
            x.name = name.clone();
        }
        // Headers are text: a number typed there, or a generated name, is written back as text.
        if name != text || !is_text {
            let style = sh.style_id(c);
            sh.cells.set(c, Cell { value: gridcraft_core::Value::text(name.as_str()), style, ..Default::default() });
        }
        if !old.eq_ignore_ascii_case(&name) {
            renames.push((si, table, range, old, name));
        }
    }
    if renames.is_empty() {
        return;
    }
    // Structured references follow the new names.
    for i in 0..cx.wb.sheets.len() {
        let formulas: Vec<(CellRef, std::sync::Arc<Formula>)> =
            cx.wb.sheets.get(i).map(|s| s.cells.iter().filter_map(|(c, x)| x.formula.clone().map(|f| (c, f))).collect()).unwrap_or_default();
        for (c, f) in formulas {
            let Some(e) = f.expr() else { continue };
            let mut hit = false;
            let ne = e.map(&mut |x| match x {
                gridcraft_formula::Expr::Struct(mut st) => {
                    for (si, table, range, old, name) in &renames {
                        let this = if st.table.is_empty() { i == *si && range.contains(c) } else { st.table.eq_ignore_ascii_case(table) };
                        if this {
                            for end in [&mut st.col_start, &mut st.col_end].into_iter().flatten() {
                                if end.eq_ignore_ascii_case(old) {
                                    *end = name.clone();
                                    hit = true;
                                }
                            }
                        }
                    }
                    gridcraft_formula::Expr::Struct(st)
                }
                o => o,
            });
            if hit && let Some(cell) = cx.wb.sheet_mut(i).and_then(|s| s.cells.get_mut(c)) {
                cell.formula = Some(std::sync::Arc::new(Formula::from_expr(ne)));
            }
        }
    }
    cx.structural = true;
}

#[cfg(test)]
mod tests {
    use gridcraft_core::Value;
    use serde_json::json;

    use crate::Session;

    #[test]
    fn editing_a_header_renames_the_column() {
        let mut s = Session::new();
        s.new_workbook();
        s.execute("range.setValues", json!({"range": "A1", "values": [["a", "b", "c"], [1, 2, 3]]})).unwrap();
        s.execute("insert.table", json!({"range": "A1:C2", "header": true})).unwrap();
        s.execute("cell.set", json!({"cell": "E1", "input": "=SUM(Table1[a])"})).unwrap();
        s.execute("cell.set", json!({"cell": "A1", "input": "zz"})).unwrap();
        s.execute("edit.clearContents", json!({"range": "B1"})).unwrap();
        s.execute("cell.set", json!({"cell": "C1", "input": "ZZ"})).unwrap();
        let get = |s: &mut Session, a: &str| s.execute("cell.get", json!({"cell": a})).unwrap();
        assert_eq!(get(&mut s, "E1")["formula"], "=SUM(Table1[zz])");
        assert_eq!(get(&mut s, "E1")["value"], json!(1.0));
        let d = s.doc().unwrap();
        let sh = d.wb.sheet(0).unwrap();
        let names: Vec<&str> = sh.tables[0].columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["zz", "Column2", "ZZ2"]);
        assert_eq!(sh.value(gridcraft_core::CellRef::new(0, 1)), Value::from("Column2"));
        assert_eq!(sh.value(gridcraft_core::CellRef::new(0, 2)), Value::from("ZZ2"));
        s.execute("range.setValues", json!({"range": "A1", "values": [["x", "x", 5]]})).unwrap();
        let sh = s.doc().unwrap().wb.sheet(0).unwrap();
        let names: Vec<&str> = sh.tables[0].columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["x", "x2", "5"]);
        assert_eq!(sh.value(gridcraft_core::CellRef::new(0, 2)), Value::from("5"));
    }

    /// WHIQ (point 133): a table made over its header row alone is two rows, the header and one empty data row, as Excel's Insert
    /// Table makes it; deleting every data row of a table leaves one empty data row, as in Excel. A workbook with a table of only its
    /// header row does not open in Excel.
    #[test]
    fn a_table_always_has_a_data_row() {
        let mut s = Session::new();
        s.new_workbook();
        s.execute("range.setValues", json!({"range": "A1", "values": [["date", "status"]]})).unwrap();
        let made = s.execute("insert.table", json!({"range": "A1:B1", "header": true})).unwrap();
        assert!(made["note"].as_str().is_some_and(|n| n.contains("A1:B1 is the header and row 2 an empty data row")), "{made}");
        let range = |s: &mut Session, i: usize| s.doc().unwrap().wb.sheet(0).unwrap().tables[i].range.a1();
        let v = |s: &Session, a: &str| s.doc().unwrap().wb.sheet(0).unwrap().value(gridcraft_core::CellRef::parse(a).unwrap()).clone();
        assert_eq!(range(&mut s, 0), "A1:B2");
        // its data rows deleted with the sheet rows: one empty data row stays, the next row being free
        s.new_workbook();
        s.execute("range.setValues", json!({"range": "A1", "values": [["date", "status"], ["d1", "ok"], ["d2", "ok"]]})).unwrap();
        s.execute("insert.table", json!({"range": "A1:B3", "header": true})).unwrap();
        let said = s.execute("home.deleteRows", json!({"rows": "2:3"})).unwrap();
        assert_eq!(range(&mut s, 0), "A1:B2");
        assert!(v(&s, "A2").is_empty());
        assert!(said["note"].as_str().is_some_and(|n| n.ends_with("kept one empty data row (A2:B2) under its header, as an Excel table always has one.")), "{said}");
        // the row under it taken: the cells there are shifted down to make room (Excel's insertRowShift), a formula follows them
        s.new_workbook();
        s.execute("range.setValues", json!({"range": "A1", "values": [["date", "status"], ["d1", "ok"], ["d2", "ok"], ["next", ""]]})).unwrap();
        s.execute("insert.table", json!({"range": "A1:B3", "header": true})).unwrap();
        s.execute("range.setValues", json!({"range": "D1", "values": [["=A4"]]})).unwrap();
        let moved = s.execute("home.deleteRows", json!({"rows": "2:3"})).unwrap();
        assert!(moved["note"].as_str().is_some_and(|n| n.contains("the cells that were there moved down one row")), "{moved}");
        assert_eq!(range(&mut s, 0), "A1:B2");
        assert!(v(&s, "A2").is_empty());
        assert_eq!(v(&s, "A3"), Value::from("next"));
        assert_eq!(v(&s, "D1"), Value::from("next"));
        // a total row: the empty data row goes between the header and the totals
        s.execute("range.setValues", json!({"range": "F1", "values": [["n"], [1], [2]]})).unwrap();
        s.execute("insert.table", json!({"range": "F1:F3", "header": true})).unwrap();
        let t2 = s.doc().unwrap().wb.sheet(0).unwrap().tables[1].name.clone();
        s.execute("table.totalRow", json!({"table": t2, "on": true})).unwrap();
        let totals = s.doc().unwrap().wb.sheet(0).unwrap().tables[1].totals_row;
        let before = range(&mut s, 1);
        s.execute("home.deleteRows", json!({"rows": "2:3"})).unwrap();
        let after = range(&mut s, 1);
        assert!(totals);
        assert_eq!((before.as_str(), after.as_str()), ("F1:F4", "F1:F3"));
        // the saved file: the table's ref has its data row
        let dir = std::env::temp_dir().join(format!("gc-table-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.xlsx");
        s.execute("file.saveAs", json!({"path": file.to_string_lossy()})).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("xl/tables/table1.xml").unwrap(), &mut xml).unwrap();
        assert!(xml.contains("ref=\"A1:B2\""), "{xml}");
    }

    /// WHIQ (point 133, review): a table with only its header row, as another tool may write it, is read with one empty data row
    /// when the row under it is free, and the open says so; when the row is taken it is left as read and the open says what to do.
    #[test]
    fn a_header_only_table_from_a_file_is_given_its_row_at_open() {
        let dir = std::env::temp_dir().join(format!("gc-bare-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (free, taken) = (dir.join("free.xlsx"), dir.join("taken.xlsx"));
        for (file, below) in [(&free, ""), (&taken, "busy")] {
            let mut s = Session::new();
            s.new_workbook();
            s.execute("range.setValues", json!({"range": "A1", "values": [["date", "status"], ["d1", "ok"], [below, ""]]})).unwrap();
            s.execute("insert.table", json!({"range": "A1:B2", "header": true})).unwrap();
            s.execute("range.setValues", json!({"range": "A2", "values": [[below, ""]]})).unwrap();
            // as another tool writes it: the table's ref over its header alone
            let wb = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().wb);
            std::sync::Arc::make_mut(&mut wb.sheets[0]).tables[0].range = gridcraft_core::RangeRef::parse("A1:B1").unwrap();
            s.execute("file.saveAs", json!({"path": file.to_string_lossy()})).unwrap();
        }
        let mut s = Session::new();
        let a = s.execute("file.open", json!({"path": free.to_string_lossy()})).unwrap();
        assert_eq!(s.doc().unwrap().wb.sheet(0).unwrap().tables[0].range.a1(), "A1:B2");
        assert!(a.to_string().contains("had only its header row, which Excel will not open: it is read with one empty data row (A2:B2)"), "{a}");
        let mut t = Session::new();
        let b = t.execute("file.open", json!({"path": taken.to_string_lossy()})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(t.doc().unwrap().wb.sheet(0).unwrap().tables[0].range.a1(), "A1:B1");
        assert!(b.to_string().contains("the row under its header is taken: insert a row under the header"), "{b}");
    }

    /// WHIQ (point 133): a list validation's items typed without `=` are saved quoted, as Excel's Data Validation dialog stores
    /// them (bare, Excel reads them as a formula and will not open the workbook); a range source keeps its formula; both read back.
    #[test]
    fn a_typed_list_is_saved_quoted() {
        let mut s = Session::new();
        s.new_workbook();
        s.execute("data.validation", json!({"range": "B2:B9", "type": "list", "formula1": "draft,complete,non-working"})).unwrap();
        s.execute("range.setValues", json!({"range": "E1", "values": [["a"], ["b"]]})).unwrap();
        s.execute("data.validation", json!({"range": "C2:C9", "type": "list", "formula1": "=$E$1:$E$2"})).unwrap();
        // a typed list over Excel's 255 characters: refused in words, nothing changed
        let long = (0..60).map(|i| format!("item{i}")).collect::<Vec<_>>().join(",");
        let n = s.doc().unwrap().wb.sheet(0).unwrap().validations.len();
        let e = s.execute("data.validation", json!({"range": "D2:D9", "type": "list", "formula1": long})).unwrap_err().to_string();
        assert!(e.contains("at most 255 characters") && e.contains("give their range"), "{e}");
        assert_eq!(s.doc().unwrap().wb.sheet(0).unwrap().validations.len(), n);
        // counted as Excel counts, in UTF-16 units: 130 characters outside the basic plane are 260
        let wide = "\u{1F3D7}".repeat(130);
        assert!(s.execute("data.validation", json!({"range": "D2:D9", "type": "list", "formula1": wide})).is_err());
        let dir = std::env::temp_dir().join(format!("gc-dv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("v.xlsx");
        s.execute("file.saveAs", json!({"path": file.to_string_lossy()})).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("xl/worksheets/sheet1.xml").unwrap(), &mut xml).unwrap();
        assert!(xml.contains("<formula1>\"draft,complete,non-working\"</formula1>"), "{xml}");
        assert!(xml.contains("<formula1>$E$1:$E$2</formula1>"), "{xml}");
        let mut t = Session::new();
        t.execute("file.open", json!({"path": file.to_string_lossy()})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let d = t.doc().unwrap();
        let items: Vec<Vec<String>> = d.wb.sheet(0).unwrap().validations.iter().map(|v| crate::cmd::data::list_items(&d.wb, 0, v)).collect();
        assert!(items.contains(&vec!["draft".to_string(), "complete".to_string(), "non-working".to_string()]), "{items:?}");
        assert!(items.contains(&vec!["a".to_string(), "b".to_string()]), "{items:?}");
    }

    #[test]
    fn go_to_a_table_selects_its_data() {
        let mut s = Session::new();
        s.new_workbook();
        s.execute("range.setValues", json!({"range": "A1", "values": [["a", "b"], [1, 2], [3, 4]]})).unwrap();
        s.execute("insert.table", json!({"range": "A1:B3", "header": true})).unwrap();
        assert_eq!(s.execute("edit.goTo", json!({"reference": "Table1"})).unwrap()["selection"], "A2:B3");
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;

    #[test]
    fn zero_numbered_styles_do_not_underflow() {
        assert_eq!(parse_style_name("TableStyleLight0"), ("Light", 1));
        assert_eq!(parse_style_name("TableStyleMedium0"), ("Medium", 1));
        for name in ["TableStyleLight0", "TableStyleMedium0", "TableStyleDark0"] {
            let _ = look(name);
        }
    }
}
