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
    assert_eq!(most, (32 << 20) / gridcraft_model::CELL_BYTES, "the open workbook's half of the budget, a loaded cell's memory each");
    // a fill past it: refused in words, naming the cells, the most and the budget, and the way to do it in parts
    let e = s.execute("range.fill", json!({"range": "A1:Z100000", "input": "1"})).unwrap_err().to_string();
    assert!(e.contains("2600000 cells") && e.contains(&format!("{most} cells")) && e.contains("64 MB memory budget") && e.contains("in parts"), "{e}");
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
