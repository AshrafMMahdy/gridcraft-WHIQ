//! WHIQ: `formulas.recalculate` — every formula recomputed, the errors listed (the cached values
//! are what a saved file carries).

use serde_json::{Value as Json, json};

use super::*;

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        noundo "formulas.recalculate",
        "Recalculate Workbook",
        [],
        None,
        "{} → {formulas, cells, errors: [{cell, error}] (first 100), errorCount} — a full recalculation of every formula (cached values are what the file saves)",
        has_doc,
        recalculate
    )]
}

fn q(name: &str) -> String {
    format!("{}!", gridcraft_formula::quote_sheet(name))
}

/// `formulas.recalculate`: everything recomputed, the errors listed.
fn recalculate(s: &mut Session, _: &Json) -> Result<Json> {
    let was_clean = !s.doc()?.is_dirty();
    let r = s.execute("formulas.calculateNow", json!({}))?;
    // Recomputing changes no input: a saved workbook stays saved.
    if was_clean && let Ok(d) = s.doc_mut() {
        d.saved = d.wb.clone();
    }
    let d = s.doc()?;
    let mut formulas = 0u64;
    let mut errors = Vec::new();
    let mut error_count = 0u64;
    for sh in &d.wb.sheets {
        for (c, cell) in sh.cells.iter() {
            if cell.formula.is_none() {
                continue;
            }
            formulas += 1;
            if let gridcraft_core::Value::Error(e) = sh.value(c) {
                error_count += 1;
                // (item 26, B49: every error cell is listed; the MCP cuts the list to 25 with the total and a file)
                errors.push(json!({"cell": format!("{}{}", q(&sh.name), c.a1()), "error": e.as_str()}));
            }
        }
    }
    Ok(json!({"formulas": formulas, "cells": r["cells"], "errors": errors, "errorCount": error_count}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> Session {
        Session::new()
    }

    /// WHIQ: table slicers are written (slicer, cache, frame, name) and read back.
    #[test]
    fn table_slicers_round_trip_through_xlsx() {
        let mut s = s();
        s.new_workbook();
        s.execute("range.setValues", json!({"range": "A1", "values": [["Region", "Units"], ["North", 1], ["South", 2], ["North", 3]]})).unwrap();
        s.execute("insert.table", json!({"range": "A1:B4", "name": "Sales"})).unwrap();
        s.execute("insert.slicer", json!({"table": "Sales", "column": "Region", "at": "E2", "columns": 2})).unwrap();
        s.execute("slicer.toggle", json!({"value": "South"})).unwrap();
        let d = s.doc().unwrap();
        let before = d.wb.sheet(0).unwrap().slicers.clone();
        assert_eq!(before.len(), 1);
        let bytes = crate::io::save_bytes(&d.wb, "s.xlsx").unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).unwrap();
        let names: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().to_string()).collect();
        assert!(
            names.contains(&"xl/slicers/slicer1.xml".to_string()) && names.contains(&"xl/slicerCaches/slicerCache1.xml".to_string()),
            "{names:?}"
        );
        let mut wbx = String::new();
        std::io::Read::read_to_string(&mut z.by_name("xl/workbook.xml").unwrap(), &mut wbx).unwrap();
        assert!(wbx.contains("<definedName name=\"Slicer_Region\">#N/A</definedName>") && wbx.contains("x15:slicerCaches"), "{wbx}");
        let (back, report) = crate::io::open_bytes("s.xlsx", &bytes).unwrap();
        assert!(report.iter().all(|w| !w.contains("slicer")), "{report:?}");
        let after = &back.sheet(0).unwrap().slicers;
        assert_eq!(after.len(), 1, "{after:?}");
        assert_eq!((after[0].table.as_str(), after[0].column.as_str(), after[0].columns), ("Sales", "Region", 2));
        assert_eq!(after[0].anchor.cell, before[0].anchor.cell);
        assert!(back.names.iter().all(|n| !n.name.starts_with("Slicer_")), "the cache name is the writer's");
        // Saved again: still one slicer, one name.
        let again = crate::io::save_bytes(&back, "s.xlsx").unwrap();
        let (back2, _) = crate::io::open_bytes("s.xlsx", &again).unwrap();
        assert_eq!(back2.sheet(0).unwrap().slicers.len(), 1);
    }

    #[test]
    fn recalculate_lists_errors() {
        let mut s = s();
        s.new_workbook();
        s.execute("cell.set", json!({"cell": "A1", "input": "=1/0"})).unwrap();
        s.execute("cell.set", json!({"cell": "A2", "input": "=2+2"})).unwrap();
        let r = s.execute("formulas.recalculate", json!({})).unwrap();
        assert_eq!(r["formulas"], 2);
        s.doc_mut().unwrap().saved = s.doc().unwrap().wb.clone();
        s.execute("formulas.recalculate", json!({})).unwrap();
        assert!(!s.doc().unwrap().is_dirty(), "recalculating a saved workbook leaves it saved");
        assert_eq!(r["errorCount"], 1);
        assert_eq!(r["errors"][0]["error"], "#DIV/0!");
    }
}
