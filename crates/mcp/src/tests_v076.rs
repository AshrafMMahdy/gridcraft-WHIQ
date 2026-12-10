//! WHIQ 0.7.6: the defects a test investigation found on v0.7.5 (VBA and protection, formulas,
//! charts). Each test drives the MCP tools the way the platform's agents do; the files are built
//! with XlsxWriter (`tests/mcp-contract/fixtures/make_vba_protection.py`) or by the tools.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{Headless, Server};

fn server() -> Server {
    Server::new(Box::new(Headless::new()))
}

fn call(s: &mut Server, name: &str, args: Value) -> Value {
    let line = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": name, "arguments": args}}).to_string();
    let reply: Value = serde_json::from_str(&s.handle_line(&line).expect("reply")).expect("JSON");
    assert!(reply.get("error").is_none(), "{reply}");
    reply["result"].clone()
}

/// A call that must succeed: its structured result.
fn ok(s: &mut Server, name: &str, args: Value) -> Value {
    let r = call(s, name, args.clone());
    assert_eq!(r["isError"], false, "{name} {args}: {r}");
    r["structuredContent"].clone()
}

/// A call that must fail: its error object.
fn err(s: &mut Server, name: &str, args: Value) -> Value {
    let r = call(s, name, args.clone());
    assert_eq!(r["isError"], true, "{name} {args} should fail: {r}");
    r["structuredContent"]["error"].clone()
}

/// A workbook made the way a person makes one (item 63.3): a new workbook, each sheet named and its rows written, the first sheet
/// active again at the end.
fn book(s: &mut Server, sheets: &[(&str, Value)]) {
    ok(s, "new", json!({}));
    for (i, (name, rows)) in sheets.iter().enumerate() {
        let cmd = if i == 0 {
            json!({"command": "sheet.rename", "params": {"sheet": 0, "name": name}})
        } else {
            json!({"command": "home.insertSheet", "params": {"name": name, "before": i}})
        };
        ok(s, "execute", cmd);
        ok(s, "execute", json!({"command": "range.setValues", "params": {"range": format!("'{name}'!A1"), "values": rows}}));
    }
    ok(s, "execute", json!({"command": "sheet.activate", "params": {"sheet": 0}}));
}

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("gridcraft-mcp-v076-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A copy of a committed fixture in the test folder (the fixture itself is never written).
fn fixture(name: &str, copy: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/mcp-contract/fixtures").join(name);
    let to = dir().join(copy);
    std::fs::copy(&src, &to).unwrap();
    to
}

fn open(path: &Path) -> (Server, Value) {
    let mut s = server();
    let v = ok(&mut s, "open", json!({"path": path.to_str().unwrap()}));
    (s, v)
}

fn save(s: &mut Server, path: &Path) -> Value {
    ok(s, "save", json!({"path": path.to_str().unwrap(), "overwrite": true}))
}

/// One part of a saved package, as text.
fn part(path: &Path, name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut f = z.by_name(name).unwrap_or_else(|_| panic!("{name} is not in {}", path.display()));
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    s
}

fn has_part(path: &Path, name: &str) -> bool {
    zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap().by_name(name).is_ok()
}

fn names(z: &Path) -> Vec<String> {
    let z = zip::ZipArchive::new(std::fs::File::open(z).unwrap()).unwrap();
    z.file_names().map(str::to_string).collect()
}

fn text(v: &Value) -> String {
    v.to_string()
}

fn sheet<'a>(info: &'a Value, name: &str) -> &'a Value {
    info["sheets"].as_array().unwrap().iter().find(|s| s["name"] == name).unwrap_or_else(|| panic!("no sheet {name}: {info}"))
}

// ---------------------------------------------------------------- 1. codeName

#[test]
fn vba_code_names_and_the_other_workbook_and_sheet_properties_survive_a_save() {
    let src = fixture("vba-button.xlsm", "codename.xlsm");
    let (mut s, _) = open(&src);
    ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "Data!B2", "input": 11}}));
    let out = dir().join("codename-saved.xlsm");
    save(&mut s, &out);
    let wb = part(&out, "xl/workbook.xml");
    let pr = wb.split("<workbookPr").nth(1).and_then(|t| t.split('>').next()).unwrap_or_default().to_string();
    assert!(pr.contains("codeName=\"ThisWorkbook\""), "workbookPr: {pr}");
    assert!(pr.contains("defaultThemeVersion=\"124226\""), "the other workbookPr attributes stay: {pr}");
    // Sheet parts are written in order; find each sheet's part by its rows.
    let data = part(&out, "xl/worksheets/sheet1.xml");
    let inputs = part(&out, "xl/worksheets/sheet2.xml");
    assert!(data.contains("<sheetPr codeName=\"Sheet1\""), "{}", &data[..400.min(data.len())]);
    assert!(data.contains("<outlinePr summaryBelow=\"0\"/>"), "outlinePr stays: {}", &data[..400.min(data.len())]);
    assert!(data.contains("fitToPage=\"1\"") && data.contains("<tabColor"));
    assert!(inputs.contains("<sheetPr codeName=\"InputSheet\""), "{}", &inputs[..300.min(inputs.len())]);
    assert!(has_part(&out, "xl/vbaProject.bin"));
    // And the model reads them back: a second save keeps them too.
    let (mut t, _) = open(&out);
    let again = dir().join("codename-again.xlsm");
    save(&mut t, &again);
    assert!(part(&again, "xl/workbook.xml").contains("codeName=\"ThisWorkbook\""));
    assert!(part(&again, "xl/worksheets/sheet2.xml").contains("codeName=\"InputSheet\""));
}

#[test]
fn a_copied_sheet_gets_a_code_name_of_its_own() {
    let src = fixture("vba-button.xlsm", "codename-copy.xlsm");
    let (mut s, _) = open(&src);
    ok(&mut s, "execute", json!({"command": "sheet.move", "params": {"sheet": "Inputs", "to": 2, "copy": true}}));
    let out = dir().join("codename-copy-saved.xlsm");
    save(&mut s, &out);
    let all: Vec<String> = names(&out).into_iter().filter(|n| n.starts_with("xl/worksheets/sheet")).collect();
    let mut code_names: Vec<String> =
        all.iter().filter_map(|n| part(&out, n).split("codeName=\"").nth(1).and_then(|t| t.split('"').next()).map(str::to_string)).collect();
    code_names.sort();
    let before = code_names.len();
    code_names.dedup();
    assert_eq!(before, 3, "every sheet has a code name: {code_names:?}");
    assert_eq!(code_names.len(), 3, "no two sheets share one: {code_names:?}");
}

// ---------------------------------------------------------------- 2. structure lock

fn locked_book() -> Server {
    let mut s = server();
    book(&mut s, &[("A", json!([[1]])), ("B", json!([[2]])), ("Hid", json!([[3]]))]);
    ok(&mut s, "execute", json!({"command": "sheet.hide", "params": {"sheet": "Hid"}}));
    ok(&mut s, "execute", json!({"command": "review.protectWorkbook", "params": {"on": true}}));
    s
}

#[test]
fn a_structure_lock_refuses_every_sheet_change_excel_refuses() {
    let mut s = locked_book();
    let before = ok(&mut s, "inspect", json!({}));
    let tries = [
        ("execute", json!({"command": "sheet.rename", "params": {"sheet": "A", "name": "Renamed"}})),
        ("execute", json!({"command": "home.insertSheet", "params": {"name": "New"}})),
        ("execute", json!({"command": "home.deleteSheet", "params": {"sheet": "B"}})),
        ("execute", json!({"command": "sheet.move", "params": {"sheet": "A", "to": 1}})),
        ("execute", json!({"command": "sheet.move", "params": {"sheet": "A", "to": 2, "copy": true}})),
        ("execute", json!({"command": "sheet.hide", "params": {"sheet": "B"}})),
        ("execute", json!({"command": "sheet.unhide", "params": {"sheet": "Hid"}})),
        ("execute", json!({"command": "sheet.tabColor", "params": {"sheet": "A", "color": "#FF0000"}})),
    ];
    for (tool, args) in tries {
        let e = err(&mut s, tool, args.clone());
        assert_eq!(e["code"], "protected", "{tool} {args}: {e}");
    }
    let after = ok(&mut s, "inspect", json!({}));
    let shape = |v: &Value| {
        v["sheets"].as_array().unwrap().iter().map(|x| (x["name"].clone(), x["visibility"].clone(), x["tabColor"].clone())).collect::<Vec<_>>()
    };
    assert_eq!(shape(&before), shape(&after));
    // Unprotected, the same calls go through.
    ok(&mut s, "execute", json!({"command": "review.protectWorkbook", "params": {"on": false}}));
    ok(&mut s, "execute", json!({"command": "sheet.rename", "params": {"sheet": "A", "name": "Renamed"}}));
    ok(&mut s, "execute", json!({"command": "sheet.tabColor", "params": {"sheet": "B", "color": "#FF0000"}}));
}

// ---------------------------------------------------------------- 3. VML-only form controls

#[test]
fn an_old_style_form_button_with_no_controls_part_is_kept_and_named() {
    let src = fixture("vba-button.xlsm", "button.xlsm");
    let (mut s, opened) = open(&src);
    assert!(text(&opened).to_lowercase().contains("form control"), "the open says the button is kept: {opened}");
    ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "Data!B3", "input": 21}}));
    let out = dir().join("button-saved.xlsm");
    save(&mut s, &out);
    let data = part(&out, "xl/worksheets/sheet1.xml");
    assert!(data.contains("<legacyDrawing"), "the sheet keeps its VML drawing");
    let vml: Vec<String> = names(&out).into_iter().filter(|n| n.ends_with(".vml")).collect();
    assert_eq!(vml.len(), 1, "{vml:?}");
    let v = part(&out, &vml[0]);
    assert!(v.contains("<x:FmlaMacro>[0]!RunReport</x:FmlaMacro>") && v.contains("ObjectType=\"Button\""), "{v}");
    // With a note on the same sheet both are in the one drawing.
    ok(&mut s, "execute", json!({"command": "review.newNote", "params": {"cell": "Data!A2", "text": "check"}}));
    let out2 = dir().join("button-note.xlsm");
    save(&mut s, &out2);
    let vml: Vec<String> = names(&out2).into_iter().filter(|n| n.ends_with(".vml")).collect();
    let v = part(&out2, &vml[0]);
    assert!(v.contains("[0]!RunReport") && v.contains("ObjectType=\"Note\""), "{v}");
}

// ---------------------------------------------------------------- 4. protection permissions

#[test]
fn sheet_protection_permissions_round_trip() {
    let src = fixture("protected-perms.xlsx", "perms.xlsx");
    let (mut s, _) = open(&src);
    ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "Locked!B2", "input": 5}}));
    let out = dir().join("perms-saved.xlsx");
    save(&mut s, &out);
    let x = part(&out, "xl/worksheets/sheet1.xml");
    let p = x.split("<sheetProtection").nth(1).and_then(|t| t.split("/>").next()).unwrap_or_default().to_string();
    assert!(!p.contains("objects=\"1\"") && !p.contains("scenarios=\"1\""), "objects and scenarios stay editable: {p}");
    assert!(p.contains("insertHyperlinks=\"0\"") && p.contains("pivotTables=\"0\"") && p.contains("formatCells=\"0\""), "{p}");
    // A sheet protected with the defaults protects objects and scenarios, as Excel does.
    ok(&mut s, "execute", json!({"command": "review.protectSheet", "params": {"sheet": "Open"}}));
    save(&mut s, &out);
    let x = part(&out, "xl/worksheets/sheet2.xml");
    assert!(x.contains("objects=\"1\"") && x.contains("scenarios=\"1\"") && !x.contains("insertHyperlinks=\"0\""), "{x}");
}

// ---------------------------------------------------------------- 5. protection refusals

#[test]
fn protection_refusals_say_protected_and_what_can_still_be_edited() {
    let src = fixture("protected-perms.xlsx", "refuse.xlsx");
    let (mut s, _) = open(&src);
    let e = err(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "Locked!A2", "input": "x"}}));
    assert_eq!(e["code"], "protected", "{e}");
    let next = e["next_step"].as_str().unwrap();
    assert!(next.contains("Locked") && next.contains("B2:B4") && next.contains("ask the owner to unprotect"), "{next}");
    let e = err(&mut s, "execute", json!({"command": "range.setValues", "params": {"range": "Locked!A3", "values": [["y"]]}}));
    assert_eq!(e["code"], "protected", "{e}");
    // An unlocked cell is written.
    ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "Locked!B3", "input": 7}}));
    // Allow Edit Ranges are named too.
    ok(&mut s, "execute", json!({"command": "review.unprotectSheet", "params": {"sheet": "Locked"}}));
    ok(
        &mut s,
        "execute",
        json!({"command": "review.allowEditRanges", "params": {"sheet": "Locked", "action": "add", "title": "Items", "range": "A2:A4"}}),
    );
    ok(&mut s, "execute", json!({"command": "review.protectSheet", "params": {"sheet": "Locked"}}));
    let e = err(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "Locked!A1", "input": "x"}}));
    assert!(e["next_step"].as_str().unwrap().contains("Items"), "{e}");
    // The workbook's structure.
    ok(&mut s, "execute", json!({"command": "review.protectWorkbook", "params": {"on": true}}));
    let e = err(&mut s, "execute", json!({"command": "sheet.rename", "params": {"sheet": "Open", "name": "Other"}}));
    assert_eq!(e["code"], "protected", "{e}");
    assert!(e["next_step"].as_str().unwrap().contains("ask the owner to unprotect"), "{e}");
    // The readers say so.
    let info = ok(&mut s, "inspect", json!({}));
    assert_eq!(info["structureProtected"], true, "{info}");
    let locked = sheet(&info, "Locked");
    assert_eq!(locked["protected"], true);
    assert!(text(&locked["protection"]).contains("B2:B4") && text(&locked["protection"]).contains("Items"), "{locked}");
    let md = ok(&mut s, "export_markdown", json!({}));
    let md = md["markdown"].as_str().unwrap();
    assert!(md.contains("structure is protected") && md.contains("protected sheet"), "{md}");
    let pv = ok(&mut s, "render_preview", json!({"sheet": "Locked"}));
    assert_eq!(pv["structure_protected"], true);
    assert_eq!(pv["sheets"][0]["protected"], true, "{}", pv["sheets"]);
    assert!(pv["html"].as_str().unwrap().contains("protected"));
}

// ---------------------------------------------------------------- 6. macros dropped on .xlsx

#[test]
fn saving_a_macro_workbook_as_xlsx_warns_that_the_macros_are_dropped() {
    let src = fixture("vba-button.xlsm", "macros.xlsm");
    let (mut s, _) = open(&src);
    let v = save(&mut s, &dir().join("macros.xlsx"));
    assert!(text(&v["warnings"]).contains("macro"), "{v}");
    let v = save(&mut s, &dir().join("macros-again.xlsm"));
    assert!(!text(&v).contains("macros were not saved"), "{v}");
}

// ---------------------------------------------------------------- 7–9. formulas

#[test]
fn a_name_cannot_start_with_a_dot() {
    let mut s = server();
    ok(&mut s, "new", json!({}));
    for bad in ["=.F35", "=SUM(.A1)", "=?X"] {
        let e = err(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "B2", "input": bad}}));
        assert_eq!(e["code"], "invalid_argument", "{bad}: {e}");
        assert!(e["reason"].as_str().unwrap().contains("B2"), "the cell is named: {e}");
    }
    // Decimals without a leading zero are numbers, not names.
    assert_eq!(ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "B3", "input": "=.5+1"}}))["value"], "1.5");
}

#[test]
fn only_missing_parentheses_are_added_and_only_at_the_end() {
    let mut s = server();
    ok(&mut s, "new", json!({}));
    let v = ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "A1", "input": "=SUM((1+2"}}));
    assert_eq!(v["corrected_to"], "=SUM((1+2))", "{v}");
    assert_eq!(v["value"], "3");
    let v = ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "A2", "input": "=1+2"}}));
    assert!(v.get("corrected_to").is_none(), "{v}");
    // The real error is reported where it is, not after a run of added `)`.
    let e = err(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "A3", "input": "=IF(A1>0,\"yes\" \"no\""}}));
    let r = e["reason"].as_str().unwrap();
    assert_eq!(e["code"], "invalid_argument", "{e}");
    assert!(r.contains("character 16") && !r.contains("))"), "{r}");
    let e = err(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "A4", "input": "=SUM(1,2))"}}));
    assert!(e["reason"].as_str().unwrap().contains("character 10"), "{e}");
}

#[test]
fn formula_writes_say_what_happened() {
    let mut s = server();
    ok(&mut s, "new", json!({}));
    let v = ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "C1", "input": "=VLOKUP(A1,A1:B3,2,FALSE)"}}));
    assert!(text(&v["warnings"]).contains("VLOOKUP"), "{v}");
    let v = ok(&mut s, "execute", json!({"command": "range.setValues", "params": {"range": "A5", "values": [["=SUM(1,2", "=SUMM(1)"]]}}));
    assert!(text(&v).contains("=SUM(1,2)") && text(&v["warnings"]).contains("SUM"), "{v}");
    let e = err(&mut s, "execute", json!({"command": "range.setValues", "params": {"range": "A7", "values": [[1, 2], [3, "=1+*2"]]}}));
    assert_eq!(e["code"], "invalid_argument");
    assert!(e["reason"].as_str().unwrap().contains("B8"), "{e}");
    // Every syntax refusal is invalid_argument, and evaluate_formula agrees with set_cell.
    for bad in ["=\"abc", "=1+", "=SUM(1,2))", "=.F35", "=#NOPE!"] {
        let a = err(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "D1", "input": bad}}));
        let b = err(&mut s, "execute", json!({"command": "formulas.evaluate", "params": {"formula": bad}}));
        assert_eq!(a["code"], "invalid_argument", "{bad}: {a}");
        assert_eq!(b["code"], "invalid_argument", "{bad}: {b}");
    }
    let v = ok(&mut s, "execute", json!({"command": "formulas.evaluate", "params": {"formula": "=SUM(1,2"}}));
    assert_eq!(v["corrected_to"], "=SUM(1,2)", "{v}");
    assert_eq!(v["result"], 3.0, "{v}");
    let v = ok(&mut s, "execute", json!({"command": "formulas.evaluate", "params": {"formula": "=VLOKUP(1,A1:B2,2)"}}));
    assert!(text(&v["warnings"]).contains("VLOOKUP"), "{v}");
}

#[test]
fn an_unknown_function_is_saved_as_excel_saves_a_user_defined_one() {
    // WHIQ item 30 (upstream #417): a function GridCraft does not know is what Excel treats as a
    // user-defined function: it takes its range argument whole, and its result may be an array, so
    // typed without `@` it is a dynamic-array formula (`cm`), and with `@` a plain one, as Excel
    // saves them (Excel shows a legacy file's `=MYUDF(A1:A3)` as `=@MYUDF(A1:A3)`).
    let mut s = server();
    ok(&mut s, "new", json!({}));
    ok(&mut s, "execute", json!({"command": "range.setValues", "params": {"range": "A1", "values": [[1, 2], [3, 4]]}}));
    ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "C1", "input": "=VLOKUP(A1,A1:B2,2,FALSE)"}}));
    ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "C2", "input": "=SQRT(A1:A2)"}}));
    ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "C3", "input": "=@VLOKUP(A1,A1:B2,2,FALSE)"}}));
    let out = dir().join("unknown-fn.xlsx");
    save(&mut s, &out);
    let x = part(&out, "xl/worksheets/sheet1.xml");
    let cell = |r: &str| x.split(&format!("<c r=\"{r}\"")).nth(1).and_then(|t| t.split("</c>").next()).unwrap_or_default().to_string();
    let c1 = cell("C1");
    assert!(c1.contains("cm=\"1\""), "C1: {c1}");
    // Its range argument is not taken for a single value: no `@` is written into it.
    assert!(c1.contains("VLOKUP(A1,A1:B2,2,FALSE)") && !c1.contains("SINGLE"), "C1: {c1}");
    let c3 = cell("C3");
    assert!(!c3.contains("cm=\"1\"") && !c3.contains("t=\"array\"") && c3.contains("<f>VLOKUP(A1,A1:B2,2,FALSE)</f>"), "C3: {c3}");
    // A known function that intersects a range is still a dynamic-array formula, as Excel saves it.
    let c2 = x.split("<c r=\"C2\"").nth(1).and_then(|t| t.split("</c>").next()).unwrap_or_default().to_string();
    assert!(c2.contains("cm=\"1\""), "C2: {c2}");
}

// ---------------------------------------------------------------- 10–12. charts

fn combo_book(s: &mut Server) {
    ok(s, "new", json!({}));
    ok(s, "execute", json!({"command": "range.setValues", "params": {"range": "A1", "values": [["Month", "Sales", "Margin"], ["Jan", 100, 0.2], ["Feb", 150, 0.25], ["Mar", 120, 0.3]]}}));
}

#[test]
fn inspect_and_markdown_describe_each_chart() {
    let mut s = server();
    book(&mut s, &[("Data", json!([["Month", "Sales", "Margin"], ["Jan", 100, 0.2], ["Feb", 150, 0.25], ["Mar", 120, 0.3]]))]);
    ok(
        &mut s,
        "execute",
        json!({"command": "insert.chart", "params": {"range": "A1:C4", "type": "combo", "title": "Sales and margin", "at": "E2", "y_title": "Sales",
               "y2_title": "Margin", "series": [{"type": "column"}, {"type": "line", "secondary": true}]}}),
    );
    let info = ok(&mut s, "inspect", json!({}));
    let ch = &sheet(&info, "Data")["charts"][0];
    assert_eq!(ch["title"], "Sales and margin", "{ch}");
    assert_eq!(ch["anchor"]["cell"], "E2", "{ch}");
    assert_eq!(ch["type"], "combo");
    assert_eq!(ch["y2_title"], "Margin");
    let series = ch["series"].as_array().expect("series listed");
    assert_eq!(series.len(), 2);
    assert_eq!(series[0]["kind"], "column");
    assert_eq!(series[0]["axis"], "primary");
    assert_eq!(series[1]["kind"], "line");
    assert_eq!(series[1]["axis"], "secondary");
    assert!(series[1]["values"].as_str().unwrap().contains("$C$2:$C$4"), "{ch}");
    let md = ok(&mut s, "export_markdown", json!({}));
    let md = md["markdown"].as_str().unwrap();
    assert!(md.contains("Sales and margin") && md.contains("E2") && md.contains("secondary") && md.contains("$C$2:$C$4"), "{md}");
}

#[test]
fn chart_set_series_one_past_the_last_adds_a_series_as_select_data_does() {
    let mut s = server();
    combo_book(&mut s);
    let id = ok(&mut s, "execute", json!({"command": "insert.chart", "params": {"range": "B2:B4", "type": "line", "at": "J2"}}))["chart"].as_u64().unwrap();
    let set = |s: &mut Server, p: Value| ok(s, "execute", json!({"command": "chart.setSeries", "params": p}));
    set(&mut s, json!({"chart": id, "series": 1, "values": "Sheet1!B2:B4", "categories": "Sheet1!A2:A4", "name": "Sales"}));
    set(&mut s, json!({"chart": id, "series": 2, "values": "Sheet1!C2:C4", "categories": "Sheet1!A2:A4", "name": "Margin", "color": "#2CA02C"}));
    let info = ok(&mut s, "inspect", json!({}));
    let ch = sheet(&info, "Sheet1")["charts"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    assert_eq!(ch["series"].as_array().unwrap().len(), 2, "{ch}");
    assert_eq!((ch["series"][1]["values"].as_str(), ch["series"][1]["name"].as_str()), (Some("Sheet1!C2:C4"), Some("Margin")), "{ch}");
    // Past the next one, or a new one without values, is refused in words.
    let e = err(&mut s, "execute", json!({"command": "chart.setSeries", "params": {"chart": id, "series": 4, "values": "Sheet1!C2:C4"}}));
    assert!(e.to_string().contains("or 3 to add one"), "{e}");
    let e = err(&mut s, "execute", json!({"command": "chart.setSeries", "params": {"chart": id, "series": 3, "name": "x"}}));
    assert!(e.to_string().contains("give its `values`"), "{e}");
}

#[test]
fn insert_chart_makes_a_dual_axis_combo_and_a_series_can_be_moved_to_the_secondary_axis() {
    let mut s = server();
    combo_book(&mut s);
    let v = ok(
        &mut s,
        "execute",
        json!({"command": "insert.chart", "params": {"range": "A1:C4", "type": "combo", "title": "Dual", "y_title": "Sales", "y2_title": "Margin",
               "series": [{"type": "column"}, {"type": "line", "secondary": true}]}}),
    );
    let id = v["chart"].as_u64().unwrap();
    let info = ok(&mut s, "inspect", json!({}));
    let ch = &sheet(&info, "Sheet1")["charts"][0];
    assert_eq!(ch["series"][1]["axis"], "secondary", "{ch}");
    assert_eq!(ch["series"][0]["axis"], "primary", "{ch}");
    // An existing chart: one series moved to the secondary axis as a line.
    let v = ok(&mut s, "execute", json!({"command": "insert.chart", "params": {"range": "A1:C4", "type": "column", "at": "J2"}}));
    let second = v["chart"].as_u64().unwrap();
    ok(&mut s, "execute", json!({"command": "chart.setSeries", "params": {"chart": second, "series": 2, "secondary": true, "type": "line"}}));
    let info = ok(&mut s, "inspect", json!({}));
    let ch = sheet(&info, "Sheet1")["charts"].as_array().unwrap().iter().find(|c| c["id"] == second).unwrap().clone();
    assert_eq!(ch["type"], "combo", "{ch}");
    assert_eq!(ch["series"][1]["axis"], "secondary", "{ch}");
    assert_eq!(ch["series"][1]["kind"], "line", "{ch}");
    // A file holds both axes and the secondary axis' title.
    let out = dir().join("dual.xlsx");
    save(&mut s, &out);
    let charts: Vec<String> = names(&out).into_iter().filter(|n| n.starts_with("xl/charts/chart")).collect();
    assert_eq!(charts.len(), 2);
    let all: String = charts.iter().map(|c| part(&out, c)).collect();
    assert!(all.matches("<c:valAx>").count() >= 4, "two value axes per chart");
    assert!(all.contains("Margin"), "the secondary axis title");
    let (mut t, _) = open(&out);
    let info = ok(&mut t, "inspect", json!({}));
    let first = sheet(&info, "Sheet1")["charts"].as_array().unwrap().iter().find(|c| c["title"] == "Dual").unwrap().clone();
    assert_eq!(first["y2_title"], "Margin", "{first}");
    assert_eq!(first["y_title"], "Sales", "{first}");
    assert_eq!(first["series"][1]["axis"], "secondary");
    let _ = id;
}

// ---------------------------------------------------------------- G2. corpus run: controls, pivots

#[test]
fn excel_2010_form_controls_keep_their_drawing_twin() {
    let src = fixture("form-controls-2010.xlsx", "controls.xlsx");
    let (mut s, _) = open(&src);
    ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "B2", "input": 21}}));
    let out = dir().join("controls-saved.xlsx");
    save(&mut s, &out);
    let sheet = part(&out, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<controls>") && sheet.contains("<drawing ") && sheet.contains("<legacyDrawing"), "{sheet}");
    let drawings: Vec<String> = names(&out).into_iter().filter(|n| n.starts_with("xl/drawings/drawing") && n.ends_with(".xml")).collect();
    assert_eq!(drawings.len(), 1, "{:?}", names(&out));
    let d = part(&out, &drawings[0]);
    for sid in ["_x0000_s1025", "_x0000_s1026"] {
        assert!(d.contains(&format!("<a14:compatExt spid=\"{sid}\"/>")), "{sid} twin: {d}");
    }
    assert!(d.contains("id=\"1025\"") && d.contains("Requires=\"a14\""), "{d}");
    // Saved twice, still one twin per control.
    let (mut t, _) = open(&out);
    let again = dir().join("controls-again.xlsx");
    save(&mut t, &again);
    let d: String =
        names(&again).into_iter().filter(|n| n.starts_with("xl/drawings/drawing") && n.ends_with(".xml")).map(|n| part(&again, &n)).collect();
    assert_eq!(d.matches("a14:compatExt").count(), 2, "{d}");
}

#[test]
fn pivot_tables_that_share_a_cache_keep_sharing_it() {
    let src = fixture("pivot-shared-cache.xlsx", "shared-cache.xlsx");
    let (mut s, _) = open(&src);
    ok(&mut s, "execute", json!({"command": "cell.set", "params": {"cell": "Data!C2", "input": 11}}));
    let out = dir().join("shared-cache-saved.xlsx");
    save(&mut s, &out);
    let caches: Vec<String> =
        names(&out).into_iter().filter(|n| n.starts_with("xl/pivotCache/pivotCacheDefinition") && n.ends_with(".xml")).collect();
    let tables: Vec<String> = names(&out).into_iter().filter(|n| n.starts_with("xl/pivotTables/pivotTable") && n.ends_with(".xml")).collect();
    assert_eq!(tables.len(), 2, "{:?}", names(&out));
    assert_eq!(caches.len(), 1, "one cache for both tables, as the file had it: {caches:?}");
    assert_eq!(part(&out, "xl/workbook.xml").matches("<pivotCache ").count(), 1);
    // Both tables name it, and a second save keeps it so.
    let (mut t, _) = open(&out);
    let again = dir().join("shared-cache-again.xlsx");
    save(&mut t, &again);
    assert_eq!(names(&again).iter().filter(|n| n.starts_with("xl/pivotCache/pivotCacheDefinition") && n.ends_with(".xml")).count(), 1);
    let info = ok(&mut t, "inspect", json!({}));
    assert!(text(&info).contains("Pivot2"));
}

// ---------------------------------------------------------------- WHIQ 0.7.7 (hosted test 2026-11-01)

#[test]
fn structural_tools_confirm_and_a_sheetless_batch_op_names_the_active_sheet() {
    let mut s = server();
    book(&mut s, &[("Costs", json!([["Item"], [1], [2], [3]])), ("Overview", json!([["x"]]))]);
    let r = ok(&mut s, "execute", json!({"command": "home.insertRows", "params": {"rows": "2", "sheet": "Costs"}}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["sheet"], "Costs", "{r}");
    assert!(r.get("inserted_rows").is_some(), "{r}");
    let r = ok(&mut s, "execute", json!({"command": "home.deleteRows", "params": {"rows": "2", "sheet": "Costs"}}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(r.get("deleted_rows").is_some(), "{r}");
    let r = ok(&mut s, "execute", json!({"command": "sheet.rename", "params": {"sheet": "Overview", "name": "Summary"}}));
    assert_eq!(r["renamed"]["to"], "Summary", "{r}");
    // A batch op with no sheet acts on the active sheet: the result says which, and several sheets warn.
    let r = ok(
        &mut s,
        "batch",
        json!({"commands": [{"command": "cell.set", "params": {"cell": "B2", "input": 5}}, {"command": "cell.set", "params": {"cell": "Costs!C2", "input": 6}}]}),
    );
    let res = r["results"].as_array().unwrap();
    assert!(res[0]["sheet"].is_string(), "{r}");
    assert!(res[1].get("sheet").is_none(), "{r}");
    let w = r["warnings"].to_string();
    assert!(w.contains("named no sheet"), "{r}");
    // (item 29.8) a workbook-wide operation names no cells: no such warning (edit.replace, a defined name whose refersTo has its sheet)
    let r = ok(
        &mut s,
        "batch",
        json!({"commands": [{"command": "edit.replace", "params": {"what": "zzz-none", "with": "y"}}, {"command": "formulas.defineName", "params": {"name": "Rate", "refersTo": "=Costs!$C$2"}}]}),
    );
    assert!(!r["warnings"].to_string().contains("named no sheet"), "{r}");
}

/// WHIQ 2026-11-02 (pilot): `add_sheet` without a position appends after the LAST sheet, as its description says — the
/// engine's Excel "+" default (after the active sheet) put an agent's new sheets at position 1 of a built workbook.
#[test]
fn add_sheet_without_a_position_appends_at_the_end() {
    let mut s = server();
    book(&mut s, &[("Basis", json!([[1]])), ("Findings", json!([[2]]))]);
    ok(&mut s, "execute", json!({"command": "sheet.activate", "params": {"sheet": "Basis"}}));
    ok(&mut s, "execute", json!({"command": "home.insertSheet", "params": {"name": "L1"}}));
    ok(&mut s, "execute", json!({"command": "home.insertSheet", "params": {"name": "L2", "before": 0}}));
    let wb = ok(&mut s, "inspect", json!({}));
    let names: Vec<String> = wb["sheets"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap_or_default().to_string()).collect();
    assert_eq!(names, ["L2", "Basis", "Findings", "L1"], "{wb}");
}

/// (item 29.8, the before/after jobs) A filter set on a table's cells is saved as the table's filter: the rows it hides were saved
/// hidden with no filter on them (the sheet's filter is never written over a table), so Excel showed hidden rows and no filter.
#[test]
fn a_filter_on_a_table_is_saved_as_the_tables_filter() {
    let mut s = server();
    book(&mut s, &[("Acts", json!([["id", "trade"], [1, "Civil"], [2, "MEP"], [3, "Civil"], [4, "MEP"]]))]);
    ok(&mut s, "execute", json!({"command": "insert.table", "params": {"range": "Acts!A1:B5"}}));
    let f = ok(&mut s, "execute", json!({"command": "data.filterBy", "params": {"range": "Acts!A1:B5", "column": "B", "values": ["Civil"]}}));
    assert!(f.to_string().contains("hiddenRows"), "{f}");
    let path = std::env::temp_dir().join(format!("gc-table-filter-{}.xlsx", std::process::id()));
    save(&mut s, &path);
    let table = part(&path, "xl/tables/table1.xml");
    assert!(table.contains("<filterColumn colId=\"1\">") && table.contains("Civil"), "{table}");
    let sheet = part(&path, "xl/worksheets/sheet1.xml");
    assert!(!sheet.contains("<autoFilter"), "no sheet filter over the table: {sheet}");
    let _ = std::fs::remove_file(&path);
}

/// (item 29.8, blind review L2) save does what its schema says: a .pdf with `sheet` is that sheet's PDF (`sheet` was ignored, the
/// active sheet printed), and a .tsv of a range is tab-separated under its own name (it was written x.tsv.csv, as CSV).
#[test]
fn save_prints_the_sheet_asked_and_writes_tsv() {
    let mut s = server();
    book(&mut s, &[("First", json!([["a", 1]])), ("Second", json!([["b", 2], ["c", 3]]))]);
    let dir = std::env::temp_dir().join(format!("gc-save-l2-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("second.pdf");
    let v = ok(&mut s, "save", json!({"path": pdf.to_str().unwrap(), "sheet": "Second", "overwrite": true}));
    assert!(!v.to_string().contains("`sheet`"), "sheet is read: {v}");
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"), "{v}");
    let tsv = dir.join("part.tsv");
    let v = ok(&mut s, "save", json!({"path": tsv.to_str().unwrap(), "range": "Second!A1:B2", "overwrite": true}));
    assert_eq!(std::fs::read_to_string(&tsv).unwrap().lines().next(), Some("b\t2"), "{v}");
    assert!(!dir.join("part.tsv.csv").exists(), "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// (item 29.8.1) A PivotTable keeps Excel 2010's options (hideValuesRow) and the hidden items of a field in no area through a save;
/// those hidden items filter its records, as in Excel; the agent sees them and changes them in place.
#[test]
fn a_pivot_keeps_its_2010_options_and_the_hidden_items_of_a_field_in_no_area() {
    let path = fixture("pivot-shared-cache.xlsx", "hidden-items.xlsx");
    let (mut s, v) = open(&path);
    assert!(v.get("would_drop").is_none() && v.get("save_check").is_none(), "a save drops nothing now: {v}");
    let out = dir().join("hidden-items-saved.xlsx");
    save(&mut s, &out);
    for n in ["xl/pivotTables/pivotTable1.xml", "xl/pivotTables/pivotTable2.xml"] {
        let x = part(&out, n);
        assert!(x.contains("<x14:pivotTableDefinition hideValuesRow=\"1\"/>"), "{n}: {x}");
        assert!(x.contains("<item x=\"1\" h=\"1\"/>"), "{n}: Nuts hidden: {x}");
    }
    // the agent sees the field (PivotTable2 has no slicer on it: PivotTable1's slicer keeps its own selection)
    let f = ok(&mut s, "execute", json!({"command": "pivot.fields", "params": {"pivot": "PivotTable2"}}));
    assert_eq!(f["hiddenItems"], json!([{"field": "Product", "selected": ["Bolts"]}]), "{f}");
    let f1 = ok(&mut s, "execute", json!({"command": "pivot.fields", "params": {"pivot": "PivotTable1"}}));
    assert_eq!(f1["hiddenItems"], json!([]), "the slicer owns it there: {f1}");
    // the totals are Excel's: Bolts only (North 10 + 2), then every product once the hidden items are cleared
    let north = |s: &mut Server| -> Value {
        ok(s, "execute", json!({"command": "pivot.refresh", "params": {"pivot": "PivotTable2"}}));
        let r = ok(s, "read_range", json!({"range": "Pivot2!A1:B12"}));
        r["values"].as_array().unwrap().iter().find(|row| row[0] == "North").map(|row| row[1].clone()).unwrap_or(Value::Null)
    };
    assert_eq!(north(&mut s), json!(12.0));
    ok(&mut s, "execute", json!({"command": "pivot.filter", "params": {"pivot": "PivotTable2", "field": "Product", "selected": null}}));
    assert_eq!(ok(&mut s, "execute", json!({"command": "pivot.fields", "params": {"pivot": "PivotTable2"}}))["hiddenItems"], json!([]));
    assert_eq!(north(&mut s), json!(17.0));
    // a slicer on that field takes the hidden items over (the PivotTable still shows Bolts only, without a refresh), and gives them
    // back when deleted, as Excel leaves a deleted slicer's filter on its PivotTables
    let path = fixture("pivot-shared-cache.xlsx", "hidden-items-3.xlsx");
    let (mut s, _) = open(&path);
    let north_now = |s: &mut Server| -> Value {
        let r = ok(s, "read_range", json!({"range": "Pivot2!A1:B12"}));
        r["values"].as_array().unwrap().iter().find(|row| row[0] == "North").map(|row| row[1].clone()).unwrap_or(Value::Null)
    };
    ok(&mut s, "execute", json!({"command": "sheet.activate", "params": {"sheet": "Pivot2"}}));
    let sl = ok(&mut s, "execute", json!({"command": "insert.slicer", "params": {"pivot": "PivotTable2", "column": "Product"}}));
    assert_eq!(ok(&mut s, "execute", json!({"command": "pivot.fields", "params": {"pivot": "PivotTable2"}}))["hiddenItems"], json!([]));
    assert_eq!(north_now(&mut s), json!(12.0), "the slicer's selection is the hidden items: {sl}");
    ok(&mut s, "execute", json!({"command": "slicer.delete", "params": {"slicer": sl["slicer"]}}));
    let f = ok(&mut s, "execute", json!({"command": "pivot.fields", "params": {"pivot": "PivotTable2"}}));
    assert_eq!(f["hiddenItems"], json!([{"field": "Product", "selected": ["Bolts"]}]), "{f}");
    assert_eq!(north_now(&mut s), json!(12.0));
    // a field put in an area takes its hidden items with it
    let path = fixture("pivot-shared-cache.xlsx", "hidden-items-2.xlsx");
    let (mut s, _) = open(&path);
    ok(&mut s, "execute", json!({"command": "pivot.addField", "params": {"pivot": "PivotTable2", "field": "Product", "area": "columns"}}));
    let f = ok(&mut s, "execute", json!({"command": "pivot.fields", "params": {"pivot": "PivotTable2"}}));
    assert_eq!(f["hiddenItems"], json!([]), "{f}");
    assert_eq!(f["filters"], json!([{"field": "Product", "selected": ["Bolts"], "report": false}]), "{f}");
}
