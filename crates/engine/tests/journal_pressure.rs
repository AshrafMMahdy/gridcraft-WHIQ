//! WHIQ (item 76): the action journal keeps every command while this process is within its memory budget; past it (sheets already
//! moved out of memory) its oldest half goes and that is said — never a step of a recording in progress, whose start moves with it.
//! It dropped its oldest 5,000 at 10,000 without a word, and a recording across the drop saved the wrong steps. A process of its own:
//! the test installs a memory probe that reads over the budget.

use gridcraft_engine::Session;
use serde_json::json;

fn over_budget() -> Option<u64> {
    Some(u64::MAX)
}

#[test]
fn memory_pressure_lets_the_oldest_commands_go_but_never_a_recording() {
    let mut s = Session::new();
    s.new_workbook();
    for i in 0..10 {
        s.execute("cell.set", json!({"cell": format!("A{}", i + 1), "input": i})).unwrap();
    }
    s.execute("automate.recordActions", json!({})).unwrap();
    let before = s.journal.len();
    // from here on the process reads as past its budget
    gridcraft_core::memory::set_probe(over_budget);
    gridcraft_core::memory::set_budget(1 << 20);
    for i in 0..6 {
        s.execute("cell.set", json!({"cell": format!("B{}", i + 1), "input": i})).unwrap();
    }
    assert!(s.journal.len() < before + 6, "the oldest commands went ({} kept)", s.journal.len());
    let notes = s.take_memory_notes();
    assert!(notes.iter().any(|n| n.contains("commands of the action journal were let go") && n.contains("a recording in progress keeps every step")), "{notes:?}");
    let r = s.execute("automate.recordActions", json!({"stop": true, "name": "Six"})).unwrap();
    assert_eq!(r["steps"], json!(6), "every recorded step, none of those before it: {r}");
    gridcraft_core::memory::set_budget(0);
}
