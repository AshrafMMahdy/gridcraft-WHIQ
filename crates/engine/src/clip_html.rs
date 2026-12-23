//! Reading the HTML flavour of the system clipboard on paste.
//!
//! Spreadsheets put an HTML table on the clipboard next to the tab-separated text. The text holds
//! what each cell *shows* ("Rp10,000.00"), which en-US input parsing can't always turn back into a
//! number. The HTML of the common sources also carries the underlying number as a cell attribute:
//! `x:num="10000"` (Excel, Excel for the web) and `sdval="10000"` (LibreOffice Calc). Paste uses
//! it to keep such cells numeric (#257). Only the page's text, its tables' structure and these two
//! attributes are read; everything else in the markup is ignored.

/// Widest `colspan` honoured (the sheet's column count).
const MAX_SPAN: usize = gridcraft_core::MAX_COLS as usize;

/// One table cell: its visible text and the number the source recorded for it, if any.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HtmlCell {
    pub text: String,
    pub num: Option<f64>,
}

/// The cells of `html`, row by row, as [`read_page`] reads them. Empty when the page holds no text.
pub(crate) fn table_cells(html: &str) -> Vec<Vec<HtmlCell>> {
    read_page(html).rows
}

/// WHIQ (review of item 78): what a page pastes as, with its spanned cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HtmlTable {
    /// Row by row; a cell spanning columns or rows leaves empty cells where it reaches, so every row's cells stay in their columns
    /// (a cell below a `rowspan` slid left into the spanned column).
    pub rows: Vec<Vec<HtmlCell>>,
    /// The spanned cells, (row, column, rows, columns), each more than one cell: Excel pastes them merged.
    pub spans: Vec<(usize, usize, usize, usize)>,
    /// The cells spanning rows that still reach down (kept short as the rows are read).
    down: Vec<(usize, usize, usize, usize)>,
}

/// The largest `rowspan` the HTML standard allows.
const MAX_ROWSPAN: usize = 65_534;

/// Tags that end a block of text outside a table: what came before them is a row of its own.
const BLOCKS: &[&str] = &[
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "ul",
    "ol",
    "dl",
    "dt",
    "dd",
    "blockquote",
    "pre",
    "hr",
    "br",
    "section",
    "article",
    "header",
    "footer",
    "nav",
    "aside",
    "main",
    "figure",
    "figcaption",
    "address",
    "body",
];

/// WHIQ (owner, 2026-12-15, after item 78: "Excel would paste the whole page"): the whole page in order, as Excel pastes a web page —
/// each block of text outside a table (a heading, a paragraph, a list item) a row of one cell, each table's rows as its grid, a
/// table nested in a cell read as that cell's text. The page's title, scripts and styles are not read. (Only its first table was read,
/// and the rest of the page left out.) WHIQ (point 127, Excel 16 opening a page): a table's caption is a row above it, merged across
/// the table; a heading, a paragraph and a table are each followed by an empty row before what comes next on the page.
pub(crate) fn read_page(html: &str) -> HtmlTable {
    let mut t = HtmlTable::default();
    // WHIQ (item 68): HTML larger than this process's memory budget is not read (the paste says so)
    if html.len() > crate::display::clipboard_budget() {
        return t;
    }
    let mut cell: Option<(HtmlCell, usize, usize)> = None;
    let mut block = String::new();
    // tables open around the point read (1: a table of the page; more: a table nested in one of its cells), and where the table of
    // the page began
    let (mut depth, mut table_start) = (0usize, 0usize);
    // the open table's caption, as it is read, and the row it was set in; the row the open table began at (its caption's or its own)
    let (mut caption, mut caption_row, mut table_first): (Option<String>, Option<usize>, usize) = (None, None, 0);
    // a heading or paragraph open (the rows there were when it opened), and an empty row owed before the next row of the page
    let (mut spaced, mut gap): (Option<usize>, bool) = (None, false);
    let mut rest = html;
    while !rest.is_empty() {
        let lt = rest.find('<').unwrap_or(rest.len());
        let text = rest.get(..lt).unwrap_or_default();
        match (depth, cell.as_mut(), caption.as_mut()) {
            (0, ..) => block.push_str(text),
            (_, Some((c, ..)), _) => c.text.push_str(text),
            (1, None, Some(c)) => c.push_str(text),
            _ => {}
        }
        rest = rest.get(lt..).unwrap_or_default();
        if rest.is_empty() {
            break;
        }
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").and_then(|e| after.get(e + 3..)).unwrap_or_default();
            continue;
        }
        let Some(gt) = tag_end(rest) else { break };
        let tag = rest.get(1..gt).unwrap_or_default();
        rest = rest.get(gt + 1..).unwrap_or_default();
        let closing = tag.starts_with('/');
        let body = tag.trim_start_matches('/');
        let name_end = body.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(body.len());
        let name = body.get(..name_end).unwrap_or_default().to_ascii_lowercase();
        let attrs = body.get(name_end..).unwrap_or_default();
        match (name.as_str(), closing) {
            // (the head's other tags hold no text; `</head>` may be left out, so the head is not skipped as a whole)
            ("style" | "script" | "title", false) => {
                // Not the page's text: skip to the closing tag.
                let end = format!("</{name}");
                rest = find_ci(rest, &end).and_then(|i| rest.get(i..)).unwrap_or_default();
            }
            ("table", false) => {
                depth += 1;
                if depth == 1 {
                    text_row(&mut t, &mut block, &mut gap);
                    if std::mem::take(&mut gap) {
                        t.rows.push(Vec::new());
                    }
                    table_start = t.rows.len();
                    table_first = table_start;
                    (caption, caption_row) = (None, None);
                    t.down.clear();
                } else if let Some((c, ..)) = cell.as_mut() {
                    c.text.push(' ');
                }
            }
            ("table", true) if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    end_table(&mut t, &mut cell, table_start);
                    caption_span(&mut t, caption_row, table_start);
                    gap = t.rows.len() > table_first;
                } else if let Some((c, ..)) = cell.as_mut() {
                    c.text.push(' ');
                }
            }
            ("tr", false) if depth == 1 => {
                finish(&mut t, &mut cell);
                pad_row(&mut t);
                t.rows.push(Vec::new());
                let r = t.rows.len() - 1;
                t.down.retain(|&(sr, _, nr, _)| r < sr.saturating_add(nr));
            }
            ("td" | "th", false) if depth == 1 => {
                finish(&mut t, &mut cell);
                if t.rows.len() == table_start {
                    t.rows.push(Vec::new());
                }
                let num = attr(attrs, "x:num").or_else(|| attr(attrs, "sdval")).and_then(|v| v.trim().parse::<f64>().ok()).filter(|n| n.is_finite());
                let span = attr(attrs, "colspan").and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, MAX_SPAN);
                let rows = attr(attrs, "rowspan").and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, MAX_ROWSPAN);
                cell = Some((HtmlCell { text: String::new(), num }, span, rows));
            }
            ("td" | "th", true) | ("tr", true) if depth == 1 => finish(&mut t, &mut cell),
            ("caption", false) if depth == 1 => {
                finish(&mut t, &mut cell);
                caption = Some(String::new());
            }
            ("caption", true) if depth == 1 => {
                let text = decode(&caption.take().unwrap_or_default());
                if !text.is_empty() {
                    // set first, it heads the table; set after rows (HTML allows it), it stays where it was read, unmerged
                    let first = t.rows.len() == table_start;
                    t.rows.push(vec![HtmlCell { text, num: None }]);
                    if first {
                        caption_row = Some(table_start);
                        table_start = t.rows.len();
                    }
                }
            }
            // inside a cell, a line break or a nested table's cell boundary is a space
            ("br" | "td" | "th" | "tr" | "p" | "div" | "li", _) if depth > 0 => {
                if let Some(c) = cell.as_mut().map(|(c, ..)| &mut c.text).or(caption.as_mut()) {
                    c.push(' ');
                }
            }
            (n, _) if depth == 0 && BLOCKS.contains(&n) => {
                text_row(&mut t, &mut block, &mut gap);
                // a heading or paragraph that wrote a row is followed by an empty one (one opened inside another closes it, as in HTML)
                if SPACED.contains(&n) {
                    if spaced.take().is_some_and(|k| t.rows.len() > k) {
                        gap = true;
                    }
                    if !closing {
                        spaced = Some(t.rows.len());
                    }
                }
            }
            _ => {}
        }
    }
    if depth > 0 {
        end_table(&mut t, &mut cell, table_start);
        caption_span(&mut t, caption_row, table_start);
    }
    text_row(&mut t, &mut block, &mut gap);
    t
}

/// The blocks Excel follows with an empty row (as the paragraph spacing of the page): headings and paragraphs. (A table is too.)
const SPACED: &[&str] = &["p", "h1", "h2", "h3", "h4", "h5", "h6"];

/// A block of text read outside a table becomes a row of one cell (nothing when it holds only spaces), after the empty row owed
/// to the heading, paragraph or table before it.
fn text_row(t: &mut HtmlTable, block: &mut String, gap: &mut bool) {
    let text = decode(block);
    block.clear();
    if !text.is_empty() {
        if std::mem::take(gap) {
            t.rows.push(Vec::new());
        }
        t.rows.push(vec![HtmlCell { text, num: None }]);
    }
}

/// A table's caption row (`row`) merged across the table read from `start`, as Excel sets it.
fn caption_span(t: &mut HtmlTable, row: Option<usize>, start: usize) {
    let Some(r) = row else { return };
    let width = t.rows.get(start..).unwrap_or_default().iter().map(Vec::len).max().unwrap_or(0);
    if width > 1 {
        if let Some(cells) = t.rows.get_mut(r) {
            cells.resize(width, HtmlCell::default());
        }
        t.spans.push((r, 0, 1, width));
    }
}

/// The table of the page ends: its last cell closed, its last row filled, a cell spanning rows past its last row cut to it.
fn end_table(t: &mut HtmlTable, cell: &mut Option<(HtmlCell, usize, usize)>, start: usize) {
    finish(t, cell);
    pad_row(t);
    let end = t.rows.len();
    for s in t.spans.iter_mut().filter(|s| s.0 >= start) {
        s.2 = s.2.min(end - s.0);
    }
    t.spans.retain(|&(_, _, nr, nc)| nr > 1 || nc > 1);
    t.down.clear();
}

/// Whether column `c` of row `r` is covered by a cell above that spans rows down to it.
fn covered(spans: &[(usize, usize, usize, usize)], r: usize, c: usize) -> bool {
    spans.iter().any(|&(sr, sc, nr, nc)| sr < r && r < sr.saturating_add(nr) && sc <= c && c < sc.saturating_add(nc))
}

/// Fills the columns at the end of the last row that a cell above covers.
fn pad_row(t: &mut HtmlTable) {
    let r = t.rows.len().saturating_sub(1);
    let HtmlTable { rows, down, .. } = t;
    let Some(row) = rows.last_mut() else { return };
    while row.len() < MAX_SPAN && covered(down, r, row.len()) {
        row.push(HtmlCell::default());
    }
}

/// Closes the open cell (if any) into the last row, decoding its text: first the columns a cell above covers are left empty,
/// then the cell, then the columns it spans.
fn finish(t: &mut HtmlTable, cell: &mut Option<(HtmlCell, usize, usize)>) {
    let Some((mut c, span, rows)) = cell.take() else { return };
    c.text = decode(&c.text);
    if t.rows.is_empty() {
        t.rows.push(Vec::new());
    }
    let r = t.rows.len() - 1;
    let HtmlTable { rows: all, spans, down, .. } = t;
    let Some(row) = all.last_mut() else { return };
    while row.len() < MAX_SPAN && covered(down, r, row.len()) {
        row.push(HtmlCell::default());
    }
    let col = row.len();
    row.push(c);
    let span = span.min(MAX_SPAN.saturating_sub(col).max(1));
    row.extend(std::iter::repeat_n(HtmlCell::default(), span.saturating_sub(1)));
    if span > 1 || rows > 1 {
        spans.push((r, col, rows, span));
    }
    if rows > 1 {
        down.push((r, col, rows, span));
    }
}

/// Byte index of the `>` that closes the tag `rest` starts with; a `>` inside a quoted attribute
/// value (an inline `mso-number-format` condition such as `[>=1000]`) doesn't end it.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in rest.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// Case-insensitive ASCII search.
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h.get(i..i + n.len()).is_some_and(|w| w.eq_ignore_ascii_case(n)))
}

/// The value of attribute `name` in a tag's attribute text (quoted or bare). A bare attribute
/// without `=` has no value.
fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut s = attrs;
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if s.is_empty() {
            return None;
        }
        let key_end = s.find(|c: char| c.is_whitespace() || c == '=' || c == '/').unwrap_or(s.len());
        let key = s.get(..key_end).unwrap_or_default();
        s = s.get(key_end..).unwrap_or_default().trim_start();
        let mut value = None;
        if let Some(after) = s.strip_prefix('=') {
            let after = after.trim_start();
            let (v, next) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let inner = after.get(1..).unwrap_or_default();
                    let end = inner.find(q).unwrap_or(inner.len());
                    (inner.get(..end).unwrap_or_default(), inner.get(end + 1..).unwrap_or_default())
                }
                _ => {
                    let end = after.find(char::is_whitespace).unwrap_or(after.len());
                    (after.get(..end).unwrap_or_default(), after.get(end..).unwrap_or_default())
                }
            };
            value = Some(v);
            s = next;
        }
        if key.eq_ignore_ascii_case(name) {
            return value;
        }
        if key.is_empty() && value.is_none() {
            // Stray character (e.g. a lone '='): skip it so the loop always advances.
            let mut chars = s.chars();
            chars.next();
            s = chars.as_str();
        }
    }
}

/// HTML text to plain text: entities decoded, whitespace runs (and `<br>`) collapsed to one
/// space, trimmed. The text only serves to match a cell with the tab-separated text.
fn decode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(rest.get(..amp).unwrap_or_default());
        rest = rest.get(amp..).unwrap_or_default();
        let semi = rest.get(..12).unwrap_or(rest).find(';');
        let entity = semi.and_then(|e| rest.get(1..e));
        let ch = entity.and_then(|e| match e {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ => {
                let n = e
                    .strip_prefix("#x")
                    .or_else(|| e.strip_prefix("#X"))
                    .map(|h| u32::from_str_radix(h, 16))
                    .or_else(|| e.strip_prefix('#').map(str::parse::<u32>));
                n.and_then(Result::ok).and_then(char::from_u32)
            }
        });
        match (ch, semi) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = rest.get(e + 1..).unwrap_or_default();
            }
            _ => {
                out.push('&');
                rest = rest.get(1..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    let mut text = String::with_capacity(out.len());
    let mut space = false;
    for c in out.chars() {
        if c.is_whitespace() && c != '\u{a0}' {
            space = true;
            continue;
        }
        if space && !text.is_empty() {
            text.push(' ');
        }
        space = false;
        text.push(c);
    }
    text
}

/// Same-looking text: non-breaking spaces as spaces, whitespace runs collapsed, trimmed.
pub(crate) fn normalized(s: &str) -> String {
    s.replace('\u{a0}', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A number format that shows `n` exactly as `shown` ("Rp10,000.00" for 10000 →
/// `"Rp"#,##0.00`), inferred from the text around the digits. `None` unless the format renders
/// `shown` back character for character.
pub(crate) fn format_for(shown: &str, n: f64) -> Option<String> {
    let shown = normalized(shown);
    let start = shown.find(|c: char| c.is_ascii_digit())?;
    let end = shown.rfind(|c: char| c.is_ascii_digit()).map(|i| i + 1)?;
    let core = shown.get(start..end)?;
    let mut prefix = shown.get(..start)?.to_string();
    let suffix = shown.get(end..)?;
    if core.chars().any(|c| !(c.is_ascii_digit() || c == ',' || c == '.')) {
        return None;
    }
    if n < 0.0 {
        // A one-section format shows the minus sign itself, in front of everything.
        prefix = prefix.strip_prefix('-')?.to_string();
    }
    let decimals = core.split_once('.').map_or(0, |(_, f)| f.len());
    let mut code = String::new();
    let quote = |s: &str| if s.is_empty() { String::new() } else { format!("\"{}\"", s.replace('"', "")) };
    code.push_str(&quote(&prefix));
    code.push_str(if core.contains(',') { "#,##0" } else { "0" });
    if decimals > 0 {
        code.push('.');
        code.push_str(&"0".repeat(decimals.min(30)));
    }
    code.push_str(&quote(suffix));
    let rendered = gridcraft_numfmt::text_function(&gridcraft_core::Value::number(n), &code, gridcraft_core::date::DateSystem::D1900).ok()?;
    (normalized(&rendered) == shown).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_excel_and_libreoffice_cell_values() {
        let excel = r#"<html><head><style>td{mso-number-format:General}</style></head><body><table>
            <!--StartFragment--><tr height=20><td class=xl65 x:num="10000">Rp10,000.00</td><td x:str>Name</td></tr>
            <tr><td colspan=2 x:num="2.5">2.50 &amp; up</td><td>x</td></tr><!--EndFragment--></table></body></html>"#;
        let rows = table_cells(excel);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0], HtmlCell { text: "Rp10,000.00".into(), num: Some(10000.0) });
        assert_eq!(rows[0][1], HtmlCell { text: "Name".into(), num: None });
        assert_eq!(rows[1].len(), 3, "colspan keeps the next cell in its column");
        assert_eq!(rows[1][0].text, "2.50 & up");
        assert_eq!(rows[1][2].text, "x");

        let calc = r#"<table cellspacing="0" border="0"><colgroup width="85"></colgroup><tr>
            <td height="17" align="right" sdval="10000" sdnum="1033;0;[$Rp-421]#,##0.00"><font face="Liberation Sans">Rp10,000.00</font></td></tr></table>"#;
        assert_eq!(table_cells(calc), vec![vec![HtmlCell { text: "Rp10,000.00".into(), num: Some(10000.0) }]]);

        let quoted_gt = r#"<table><tr><td style='mso-number-format:"\[>=1000\]0"' x:num="1500">1500</td></tr></table>"#;
        assert_eq!(table_cells(quoted_gt), vec![vec![HtmlCell { text: "1500".into(), num: Some(1500.0) }]]);
    }

    #[test]
    fn hostile_markup_does_not_panic() {
        for html in [
            "",
            "<",
            "<td",
            "<table><td x:num=>",
            "<table><tr><td colspan=999999999>a",
            "&#xFFFFFFFF;&",
            "<table><td x:num='1e999'>1</td>",
            "<!--",
            "<style>",
            "<table><table><td>",
        ] {
            let _ = table_cells(html);
        }
        assert_eq!(table_cells("<table><td x:num='1e999'>1</td></table>")[0][0].num, None);
        assert!(table_cells("<table><tr><td colspan=999999999>a</td></tr></table>")[0].len() <= MAX_SPAN);
    }

    #[test]
    fn infers_a_format_that_shows_the_same_text() {
        assert_eq!(format_for("Rp10,000.00", 10000.0).as_deref(), Some("\"Rp\"#,##0.00"));
        assert_eq!(format_for("1 234 kr", 1234.0), None, "space grouping is not reproduced");
        assert_eq!(format_for("10.000,00 €", 10000.0), None, "comma decimals don't render back in en-US");
        assert_eq!(format_for("-Rp5", -5.0).as_deref(), Some("\"Rp\"0"));
        assert_eq!(format_for("12 EUR", 12.0).as_deref(), Some("0\" EUR\""));
    }
}
