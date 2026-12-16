//! WHIQ (item 76): the action journal keeps every command while it fits, with the open workbook's cells, in their half of this
//! process's memory budget; past it its oldest commands go and that is said — never a step of a recording in progress, whose start
//! moves with it. It dropped its oldest 5,000 at 10,000 without a word, and a recording across the drop saved the wrong steps.
//! Counted in bytes, so it holds without a memory probe (the desktop app, the CLI). A process of its own: the budget is global.

use gridcraft_engine::Session;
use serde_json::json;

#[test]
fn the_journal_lets_its_oldest_commands_go_past_its_share_but_never_a_recording() {
    let mut s = Session::new();
    s.new_workbook();
    // big commands: each journal entry holds its values
    let big = |col: &str| json!({"range": format!("{col}1"), "values": (0..200).map(|i| vec![json!(format!("{i:0>300}"))]).collect::<Vec<_>>()});
    for col in ["A", "B", "C", "D"] {
        s.execute("range.setValues", big(col)).unwrap();
    }
    s.execute("automate.recordActions", json!({})).unwrap();
    let before = s.journal.len();
    assert!(s.take_memory_notes().is_empty(), "nothing let go while it fits");
    // a budget whose half holds the cells and about two of those commands
    let cells = s.doc().unwrap().resident_bytes();
    gridcraft_core::memory::set_budget(2 * (cells + 2 * 80_000));
    for i in 0..3 {
        s.execute("cell.set", json!({"cell": format!("Z{}", i + 1), "input": i})).unwrap();
    }
    assert!(s.journal.len() < before + 3, "the oldest commands went ({} kept of {})", s.journal.len(), before + 3);
    let notes = s.take_memory_notes();
    assert!(
        notes.iter().any(|n| n.contains("commands of the action journal") && n.contains("a recording in progress keeps every step")),
        "{notes:?}"
    );
    let r = s.execute("automate.recordActions", json!({"stop": true, "name": "Three"})).unwrap();
    assert_eq!(r["steps"], json!(3), "every recorded step, none of those before it: {r}");
    gridcraft_core::memory::set_budget(0);
}
