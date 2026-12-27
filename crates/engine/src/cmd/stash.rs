//! WHIQ (point 159): GridCraft's own workbook data — recorded scripts, custom views, the Watch Window list, scenarios —
//! kept as text in hidden defined names, which Excel keeps when it saves the file. Excel will not open a file holding a
//! name whose formula passes its 8,192-character limit (measured by the local session: 8,158 opens, 8,244 does not), so a
//! long text is spread over several names — `key`, `key_2`, `key_3` … — each within the limit as the file writes it.

use gridcraft_model::{DefinedName, Workbook};

/// Which piece of `key`'s text a name holds (1 for `key` itself), or none.
fn piece(name: &str, key: &str) -> Option<usize> {
    if name.eq_ignore_ascii_case(key) {
        return Some(1);
    }
    let rest = name.get(..key.len()).filter(|h| h.eq_ignore_ascii_case(key)).and(name.get(key.len()..))?;
    rest.strip_prefix('_').and_then(|n| n.parse::<usize>().ok()).filter(|n| *n >= 2)
}

/// Is `name` one of the names `key`'s text is kept in?
pub(crate) fn holds(name: &str, key: &str) -> bool {
    piece(name, key).is_some()
}

/// The text kept under `key`: its pieces in order, joined (a workbook-level name, `key` first).
pub(crate) fn get(wb: &Workbook, key: &str) -> Option<String> {
    let mut parts: Vec<(usize, &DefinedName)> = wb.names.iter().filter(|n| n.scope.is_none()).filter_map(|n| Some((piece(&n.name, key)?, n))).collect();
    parts.sort_by_key(|p| p.0);
    let mut out = String::new();
    for (i, (n, name)) in parts.iter().enumerate() {
        // a piece missing in the middle: what follows it is not this text
        if *n != i + 1 {
            break;
        }
        out.push_str(&text_of(&name.formula)?);
    }
    (!parts.is_empty()).then_some(out)
}

/// Keeps `text` under `key` (hidden, workbook-level), in as many names as Excel's formula limit needs; empty text removes
/// it.
pub(crate) fn set(wb: &mut Workbook, key: &str, text: &str, comment: &str) {
    wb.names.retain(|n| !(n.scope.is_none() && holds(&n.name, key)));
    let chars: Vec<char> = text.chars().collect();
    let mut start = 0;
    let mut n = 1;
    while start < chars.len() {
        // the most characters from `start` whose name, as the file writes it, stays within Excel's limit
        let mut end = chars.len();
        loop {
            let f = quoted(&chars[start..end]);
            let len = gridcraft_xlsx::name_formula_for_file(&f).encode_utf16().count();
            if len <= gridcraft_formula::MAX_FORMULA_LEN || end == start + 1 {
                break;
            }
            let fit = (end - start) * gridcraft_formula::MAX_FORMULA_LEN / len;
            end = start + fit.clamp(1, end - start - 1);
        }
        let name = if n == 1 { key.to_string() } else { format!("{key}_{n}") };
        wb.names.push(DefinedName { name, scope: None, formula: quoted(&chars[start..end]), comment: comment.to_string(), hidden: true });
        start = end;
        n += 1;
    }
}

fn quoted(cs: &[char]) -> String {
    let s: String = cs.iter().collect();
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// The text of one stored name: one quoted constant, or — read back from a file — the constants the writer joined with
/// `&` (`("…"&"…")`, a file's constant holding at most 255 characters). Read here, not with the formula parser, so that a
/// store written by an earlier GridCraft past the parser's limit still reads (a store that did not read back would be
/// overwritten empty by the next save).
pub(crate) fn text_of(formula: &str) -> Option<String> {
    let body = formula.trim_start();
    let mut it = body.strip_prefix('=').unwrap_or(body).chars().peekable();
    let (mut out, mut depth, mut want_text) = (String::new(), 0usize, true);
    while let Some(c) = it.next() {
        match c {
            c if c.is_whitespace() => {}
            '(' if want_text => depth += 1,
            ')' if !want_text && depth > 0 => depth -= 1,
            '&' if !want_text => want_text = true,
            '"' if want_text => {
                loop {
                    match it.next()? {
                        '"' if it.peek() == Some(&'"') => {
                            it.next();
                            out.push('"');
                        }
                        '"' => break,
                        ch => out.push(ch),
                    }
                }
                want_text = false;
            }
            _ => return None,
        }
    }
    (!want_text && depth == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WHIQ (point 159): a store past Excel's formula limit is spread over names each within it, as the file writes them, and
    /// reads back whole, from the workbook and from the saved file.
    #[test]
    fn a_long_store_is_kept_in_names_excel_opens() {
        let mut wb = Workbook::new();
        let text: String = (0..3000).map(|i| format!("{{\"step\":{i},\"q\":\"\\\"x\\\"\"}}")).collect::<Vec<_>>().join(",");
        assert!(text.len() > 3 * gridcraft_formula::MAX_FORMULA_LEN);
        set(&mut wb, "_sc_scripts", &text, "");
        let names: Vec<&DefinedName> = wb.names.iter().filter(|n| holds(&n.name, "_sc_scripts")).collect();
        assert!(names.len() >= 4, "{} names", names.len());
        for n in &names {
            let file = gridcraft_xlsx::name_formula_for_file(&n.formula);
            assert!(file.encode_utf16().count() <= gridcraft_formula::MAX_FORMULA_LEN, "{}: {}", n.name, file.len());
            assert!(n.hidden);
        }
        assert_eq!(get(&wb, "_sc_scripts").as_deref(), Some(text.as_str()));
        let bytes = gridcraft_xlsx::write_xlsx(&wb).unwrap();
        let (back, _) = gridcraft_xlsx::read_xlsx(&bytes).unwrap();
        assert_eq!(get(&back, "_sc_scripts").as_deref(), Some(text.as_str()), "read back from the file");
        // a shorter store replaces the longer one whole: no piece of the old text is left behind
        set(&mut wb, "_sc_scripts", "{}", "");
        assert_eq!(wb.names.iter().filter(|n| holds(&n.name, "_sc_scripts")).count(), 1);
        assert_eq!(get(&wb, "_sc_scripts").as_deref(), Some("{}"));
        // another key's names are not this one's
        assert!(!holds("_sc_scripts_view", "_sc_scripts") && !holds("_sc_scripts_1", "_sc_scripts") && holds("_SC_SCRIPTS_3", "_sc_scripts"));
    }
}
