//! WHIQ (item 76): commands that hold or write cells in proportion to a range are bounded by this process's memory budget, refused
//! in words past it (they cut or refused at fixed counts — 2,000,000 to 20,000,000 cells — without a reason); Format Painter paints
//! whole columns as their own format with no bound (76.3); the action journal lets its oldest commands go only under memory pressure,
//! never a step of a recording in progress. A process of its own: the test sets a small budget and a memory probe.

use gridcraft_core::{CellRef, RangeRef};
use gridcraft_engine::Session;
use serde_json::json;

#[test]
fn the_memory_budget_bounds_cells_in_words_and_whole_columns_take_a_format() {
    let mut s = Session::new();
    s.new_workbook();
    s.execute("cell.set", json!({"cell": "A1", "input": "x"})).unwrap();
    s.execute("home.bold", json!({"range": "A1"})).unwrap();
    s.execute("cell.set", json!({"cell": "C5", "input": "kept"})).unwrap();
    gridcraft_core::memory::set_budget(64 << 20);
    let most = gridcraft_engine::pressure::max_cells();
    // the cells held, counted from the workbook itself: every cell of every sheet at the engine's estimate of a loaded cell
    let held: u64 = s.doc().unwrap().wb.sheets.iter().map(|sh| sh.cells.len() as u64).sum::<u64>() * gridcraft_model::CELL_BYTES;
    assert!(held > 0, "the cells are counted");
    assert_eq!(most, ((64 << 20) - held) / 2 / gridcraft_model::CELL_BYTES, "half of what the cells leave free of the budget");
    let c = gridcraft_engine::pressure::count;
    // a fill past it: refused in words, naming the cells, what fits and the budget, and the way to do it in parts
    let e = s.execute("range.fill", json!({"range": "A1:Z100000", "input": "1"})).unwrap_err().to_string();
    assert!(
        e.contains("2,600,000 cells")
            && e.contains(&format!("{} more fit now", c(most)))
            && e.contains("64 MB memory budget")
            && e.contains("in parts"),
        "{e}"
    );
    // every area of the command together: two areas each under it, together past it, are refused before either is filled
    let half = most / 2 + 10;
    let e = s.execute("range.fill", json!({"range": format!("A1:A{half},C1:C{half}"), "input": "1"})).unwrap_err().to_string();
    assert!(e.contains(&format!("{} cells", c(2 * half))), "{e}");
    assert!(s.doc().unwrap().wb.active().unwrap().cell(CellRef::parse("A2").unwrap()).is_none(), "nothing was filled");
    // Format Painter: a refusal past the budget leaves the earlier pick-up as it was (review of item 78)
    s.execute_headless_all_read("edit.formatPainter", json!({"range": "B5", "sticky": true})).unwrap();
    let e = s.execute_headless_all_read("edit.formatPainter", json!({"range": "A1", "apply": "E1:Z100000"})).unwrap_err().to_string();
    assert!(e.contains("painting the formats over E1:Z100000") && e.contains("memory budget"), "{e}");
    let held = s.format_painter.clone().unwrap();
    assert_eq!((held.2, held.3), (RangeRef::parse("B5").unwrap(), true), "the earlier pick-up stays");
    // …and whole columns take one row's formats as their own, with no bound (76.3: "C:D" was refused past 2,000,000 cells)
    let r = s.execute_headless_all_read("edit.formatPainter", json!({"range": "A1", "apply": "C:D", "sticky": false})).unwrap();
    assert_eq!(r["applied"], json!("Sheet1!C:D"), "{r}");
    let d = s.doc().unwrap();
    let sh = d.wb.active().unwrap();
    let bold = |c: &str| d.wb.styles.get(sh.style_id(CellRef::parse(c).unwrap())).font.bold;
    assert!(bold("C1") && bold("D1048576") && bold("C5"), "the columns' own format, and the cell the column held");
    assert_eq!(sh.value(CellRef::parse("C5").unwrap()), gridcraft_core::Value::text("kept"), "formats only");
    assert!(!bold("E1"), "only the columns painted");
    gridcraft_core::memory::set_budget(0);
}

/// WHIQ (item 76, review): whole columns painted write the cells where a row with its own format crosses them (the row's format
/// would win there), take the source's own cells and formatted rows when whole columns were picked up, undo as one step, and a
/// shape that does not fit from the cell clicked is refused in words, as Excel's paste refuses it.
#[test]
fn whole_columns_painted_as_excel_does() {
    let mut s = Session::new();
    s.new_workbook();
    let d = |s: &Session| s.doc().unwrap().wb.clone();
    let bold = |s: &Session, c: &str| {
        let wb = d(s);
        let sh = wb.active().unwrap();
        wb.styles.get(sh.style_id(CellRef::parse(c).unwrap())).font.bold
    };
    let italic = |s: &Session, c: &str| {
        let wb = d(s);
        let sh = wb.active().unwrap();
        wb.styles.get(sh.style_id(CellRef::parse(c).unwrap())).font.italic
    };
    s.execute("cell.set", json!({"cell": "A1", "input": "x"})).unwrap();
    s.execute("home.bold", json!({"range": "A1"})).unwrap();
    // row 7 has its own format: italic
    s.execute("home.italic", json!({"range": "7:7"})).unwrap();
    assert!(italic(&s, "C7"));
    s.execute_headless_all_read("edit.formatPainter", json!({"range": "A1", "apply": "C:D"})).unwrap();
    assert!(bold(&s, "C7") && !italic(&s, "C7"), "the crossing cell takes the painted format, as Excel writes it");
    assert!(bold(&s, "D1000") && italic(&s, "B7"), "the column's own format; row 7 elsewhere untouched");
    s.execute("edit.undo", json!({})).unwrap();
    assert!(!bold(&s, "C7") && italic(&s, "C7") && !bold(&s, "D1000"), "one undo step takes it all back");
    // whole columns picked up: column A's own format, its cells, and its formatted rows go to F on another sheet
    s.execute("home.underline", json!({"range": "A:A"})).unwrap();
    s.execute("cell.set", json!({"cell": "A3", "input": "y"})).unwrap();
    s.execute("home.fillColor", json!({"range": "A3", "color": "#FFFF00"})).ok();
    s.execute_headless_all_read("edit.formatPainter", json!({"range": "A:A"})).unwrap();
    s.execute("home.insertSheet", json!({"name": "Two"})).unwrap();
    s.execute_headless_all_read("edit.formatPainter", json!({"apply": "Two!F:F"})).unwrap();
    let wb = d(&s);
    let two = wb.sheet(wb.sheet_index("Two").unwrap()).unwrap();
    let src = wb.sheet(0).unwrap();
    for c in ["1", "3", "7", "500"] {
        let (a, f) = (CellRef::parse(&format!("A{c}")).unwrap(), CellRef::parse(&format!("F{c}")).unwrap());
        assert_eq!(wb.styles.get(two.style_id(f)), wb.styles.get(src.style_id(a)), "F{c} shows what A{c} shows");
    }
    // a shape that runs past the sheet's end from the cell clicked is refused in words
    s.execute("sheet.activate", json!({"sheet": "Sheet1"})).unwrap();
    s.execute_headless_all_read("edit.formatPainter", json!({"range": "A:A", "sticky": true})).unwrap();
    let e = s.execute_headless_all_read("edit.formatPainter", json!({"apply": "D5"})).unwrap_err().to_string();
    assert!(e.contains("do not fit from D5") && e.contains("whole columns go on whole columns"), "{e}");
    let r = s.execute_headless_all_read("edit.formatPainter", json!({"apply": "D1"})).unwrap();
    assert_eq!(r["applied"], json!("Sheet1!D:D"), "from row 1 the whole column fits: {r}");
    // the whole sheet painted from one row: the rows with their own format take it as their own (no cell per column), as formatting
    // the whole sheet does
    let held_before = d(&s).active().unwrap().cells.len();
    s.execute_headless_all_read("edit.formatPainter", json!({"range": "A1", "apply": "A1:XFD1048576"})).unwrap();
    assert!(bold(&s, "XFD7") && bold(&s, "Z1048576") && !italic(&s, "Q7"), "row 7's own format is the painted one");
    assert_eq!(d(&s).active().unwrap().cells.len(), held_before, "no crossing cells written");
    // cells picked up with different formats: a formatted row takes each column's own on its crossing cells (a row holds one format)
    s.execute("home.insertSheet", json!({"name": "P"})).unwrap();
    s.execute("home.bold", json!({"range": "B1"})).unwrap();
    s.execute("home.italic", json!({"range": "5:5"})).unwrap();
    s.execute_headless_all_read("edit.formatPainter", json!({"range": "A1:B1", "apply": "A1:XFD1048576"})).unwrap();
    assert!(bold(&s, "B5") && bold(&s, "D5") && bold(&s, "B6") && bold(&s, "D6"), "B's format in B, D, … on row 5 as elsewhere");
    assert!(!bold(&s, "A5") && !italic(&s, "A5") && !italic(&s, "C5") && !bold(&s, "C6"), "A's format in A, C, …");
}
