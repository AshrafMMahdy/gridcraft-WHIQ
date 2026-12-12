//! WHIQ (item 68): a copy, its HTML, a paste's HTML and a web page are bounded by this process's
//! memory budget, and reaching it is said in words (a copy over 2,000,000 cells was cut to 2,000 rows
//! by 1,000 columns without a word; the HTML stopped at 10,000 cells or 4 MB, a web page at 100,001
//! rows). A process of its own: the test sets a small budget the other tests must not see.

use gridcraft_engine::Session;
use serde_json::json;

#[test]
fn the_memory_budget_bounds_copies_and_web_pages_in_words() {
    let mut s = Session::new();
    s.new_workbook();
    s.execute("range.setValues", json!({"range": "A1:B2", "values": [["a", "b"], ["c", "d"]]})).unwrap();
    gridcraft_core::memory::set_budget(64);
    // a copy larger than the budget is refused, naming the used range
    let e = s.execute("edit.copy", json!({"range": "A1:J10"})).unwrap_err().to_string();
    assert!(e.contains("64 MB") || e.contains("memory budget"), "{e}");
    assert!(e.contains("used range is A1:B2") && e.contains("nothing was copied"), "{e}");
    // a copy within it whose HTML is not: the text, and the HTML left out in words
    let r = s.execute("edit.copy", json!({"range": "A1:B2", "html": true})).unwrap();
    assert!(r.get("html").is_none() && r["text"].as_str().is_some(), "{r}");
    assert!(r["note"].as_str().is_some_and(|n| n.contains("memory budget") && n.contains("`text` holds the cells")), "{r}");
    // a paste whose HTML is over it reads the text, and says so
    let r = s
        .execute("edit.paste", json!({"at": "D1", "text": "1\t2", "html": format!("<table><tr><td>{}</td></tr></table>", "x".repeat(100))}))
        .unwrap();
    assert!(r["note"].as_str().is_some_and(|n| n.contains("read from the text alone")), "{r}");
    // a web page over it is refused, nothing written
    let dir = std::env::temp_dir().join(format!("gc-clip-budget-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("page.html");
    let e = s.execute("file.exportHtml", json!({"path": out.to_str().unwrap(), "range": "A1:B2"})).unwrap_err().to_string();
    assert!(e.contains("memory budget") && e.contains("nothing was written"), "{e}");
    assert!(!out.exists());
    gridcraft_core::memory::set_budget(0);
    let _ = std::fs::remove_dir_all(&dir);
}
