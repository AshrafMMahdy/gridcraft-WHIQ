//! Insert tab: tables, charts, sparklines, pictures, shapes, hyperlinks, comments and notes,
//! conditional formatting (Home › Styles) and symbols.

use gridcraft_core::{CellRef, MAX_ROWS, RangeRef};
use gridcraft_model::*;
use serde_json::{Value as Json, json};

use super::*;
use crate::selection::current_region;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "insert.table",
            "Table",
            ["Insert", "Tables"],
            Some("Cmd+T"),
            "{range?, header?: true, style?: \"TableStyleMedium2\", name?}",
            has_doc,
            insert_table
        ),
        cmd!(
            "home.formatAsTable",
            "Format as Table",
            ["Home", "Styles"],
            None,
            "{range?, style: \"TableStyleMedium2\", header?}",
            has_doc,
            insert_table
        ),
        cmd!("table.totalRow", "Total Row", ["Table", "Table Style Options"], None, "{table?, on?: bool}", has_doc, |s, p| table_flag(
            s, p, "totals"
        )),
        cmd!("table.bandedRows", "Banded Rows", ["Table", "Table Style Options"], None, "{table?, on?}", has_doc, |s, p| table_flag(
            s,
            p,
            "bandedRows"
        )),
        cmd!("table.bandedColumns", "Banded Columns", ["Table", "Table Style Options"], None, "{table?, on?}", has_doc, |s, p| table_flag(
            s,
            p,
            "bandedCols"
        )),
        cmd!("table.headerRow", "Header Row", ["Table", "Table Style Options"], None, "{table?, on?}", has_doc, |s, p| table_flag(s, p, "header")),
        cmd!("table.firstColumn", "First Column", ["Table", "Table Style Options"], None, "{table?, on?}", has_doc, |s, p| table_flag(
            s, p, "firstCol"
        )),
        cmd!("table.lastColumn", "Last Column", ["Table", "Table Style Options"], None, "{table?, on?}", has_doc, |s, p| table_flag(s, p, "lastCol")),
        cmd!("table.style", "Table Styles", ["Table", "Table Styles"], None, "{table?, style}", has_doc, table_style),
        cmd!("table.rename", "Table Name", ["Table", "Properties"], None, "{table?, name}", has_doc, table_rename),
        cmd!("table.convertToRange", "Convert to Range", ["Table", "Tools"], None, "{table?}", has_doc, table_convert),
        cmd!(
            "table.totalFunction",
            "Totals Function",
            [],
            None,
            "{table?, column: \"Sales\", function: sum|average|count|countNums|max|min|stdDev|var|none}",
            has_doc,
            table_total_fn
        ),
        cmd!(
            "insert.chart",
            "Insert Chart",
            ["Insert", "Charts"],
            None,
            "{range?: one block \"A1:D9\", or areas over the same rows or columns as Excel's selection of several (\"A1:A9,D1:D9\": the first the categories, each other a series), sheet?: the sheet the chart goes on when the range is on another (default: the range's sheet), type?: column|bar|line|pie|doughnut|area|scatter|bubble|radar|combo|histogram|waterfall|funnel|treemap|sunburst|boxWhisker|stock, subtype?: clustered|stacked|stacked100|markers|lines, title?, xTitle?, yTitle?, y2Title?, series?: [{type?, secondary?, name?: text, or \"=Sheet1!$B$1\" for a cell, color?}] (by series order; a secondary series makes a dual-axis combo), at?: \"H2\", width?, height?: points, 20 to 10,000 (default 480 x 288), scatter only: line?: bool, markers?: bool, lineWidth?: pt, color?: \"#RRGGBB\"}",
            has_doc,
            insert_chart
        ),
        cmd!(
            "insert.recommendedCharts",
            "Recommended Charts",
            ["Insert", "Charts"],
            None,
            "{range?, type?, subtype?} (no type: the first of insert.chartRecommendations; the ribbon button opens the dialog)",
            has_doc,
            |s, p| insert_chart(s, &if any_param(p, "type").is_some() { p.clone() } else { with(p, "type", json!("auto")) })
        ),
        cmd!(
            query "insert.chartRecommendations",
            "Chart Recommendations",
            [],
            None,
            "{range?} → [{type, subtype, label}] chart types that suit the data's shape, best first",
            has_doc,
            |s, p| Ok(Json::Array(recommend_charts(s, p)?.into_iter().map(|(t, sub, label)| json!({"type": t, "subtype": sub, "label": label})).collect()))
        ),
        cmd!(
            "chart.set",
            "Chart Properties",
            ["Chart Design"],
            None,
            "{chart?: id, sheet?, type?, title?, legend?: none|bottom|top|left|right, dataLabels?, gridlines?, style?, xTitle?, yTitle?, y2Title? (secondary axis), at?, width?, height?, dx?, dy?}",
            has_doc,
            chart_set
        ),
        cmd!(
            "chart.setSeries",
            "Format Data Series",
            ["Chart Design", "Type"],
            None,
            "{chart?: id, sheet?, series: 1-based number (the number after the last adds a series, as Select Data ▸ Add; it needs `values`), type?: column|bar|line|area|scatter, subtype?, secondary?: bool (plot on the secondary axis), name?: text as written, or \"=Sheet1!$B$1\" for a cell, values?: a range \"Sheet1!$B$2:$B$9\", categories?: a range, color?: \"#RRGGBB\", scatter only: line?: bool, markers?: bool, lineWidth?: pt} (a series of its own type or on the secondary axis makes the chart a combo)",
            has_doc,
            chart_set_series
        ),
        cmd!("chart.switchRowColumn", "Switch Row/Column", ["Chart Design", "Data"], None, "{chart?}", has_doc, chart_switch),
        cmd!("chart.delete", "Delete Chart", [], None, "{chart?}", has_doc, chart_delete),
        cmd!(
            "insert.sparkline",
            "Sparklines",
            ["Insert", "Sparklines"],
            None,
            "{range: \"B2:M2\", location: \"N2\", type?: line|column|winLoss, markers?}",
            has_doc,
            insert_sparkline
        ),
        cmd!(
            "insert.picture",
            "Picture",
            ["Insert", "Illustrations"],
            None,
            "{path? | base64?: \"...\", mime?, at?: \"B2\", width?, height?, alt?, mode?: moveOnly|moveAndSize|absolute, placement?: cell|overCells, lockAspect?: bool (default true: one side follows the other; both given, the width wins)} — a picture is held whole in memory (at most this process's memory budget); a picture placed in a cell is a PNG or JPEG of at most 16 MiB, 8,192 pixels a side and 16 million pixels",
            has_doc,
            insert_picture
        ),
        cmd!(
            "insert.shape",
            "Shapes",
            ["Insert", "Illustrations"],
            None,
            "{kind: rectangle|roundedRectangle|ellipse|triangle|line|arrow|textBox, at?, width?, height?, text?, fill?, line?}",
            has_doc,
            insert_shape
        ),
        cmd!(
            "insert.icons",
            "Icons",
            ["Insert", "Illustrations"],
            None,
            "{name: chart|table|sum|filter|lock|comment|picture|book|folder|search|calc|check|… , at?, size?: 48, color?: hex}",
            has_doc,
            insert_icon
        ),
        cmd!("insert.textBox", "Text Box", ["Insert", "Text"], None, "{at?, width?, height?, text?}", has_doc, |s, p| insert_shape(
            s,
            &with(p, "kind", json!("textBox"))
        )),
        cmd!("shape.setText", "Edit Text Box", [], None, "{id: textBox id, text: string}", has_doc, shape_set_text),
        cmd!("object.delete", "Delete Object", [], None, "{kind: chart|image|shape, id}", has_doc, delete_object),
        cmd!(
            "object.move",
            "Move Object",
            [],
            None,
            "{kind: chart|image|shape, id, at?: \"C3\", dx?, dy?, width?: 1 to 10,000 points (a chart 20 to 10,000), height?: 0 to 10,000 (a chart 20 to 10,000), lockAspect?: bool (an image: default true — one side follows the other; both given, the width wins)}",
            has_doc,
            move_object
        ),
        cmd!(
            "object.setAnchorMode",
            "Object Properties",
            [],
            None,
            "{kind: chart|image|shape, id, mode: moveAndSize|moveOnly|absolute}",
            has_doc,
            set_anchor_mode
        ),
        cmd!(
            "insert.link",
            "Link",
            ["Insert", "Links"],
            Some("Cmd+K"),
            "{cell?, target: \"https://…\" | \"Book.xlsx\" | \"Sheet2!A1\" | \"mailto:…\", text?, tooltip?, remove?: bool}",
            has_doc,
            insert_link
        ),
        cmd!(
            "link.open",
            "Open Hyperlink",
            [],
            None,
            "{url?: \"https://…\" | \"mailto:…\" | \"Sheet2!A1\", cell?} (default: the cell's link); only http, https and mailto are opened, any other scheme is an error; the UI asks before opening",
            has_doc,
            open_link
        ),
        cmd!("review.newNote", "New Note", ["Review", "Notes"], Some("Shift+F2"), "{cell?, text, author?}", has_doc, |s, p| comment(s, p, false)),
        cmd!("review.newComment", "New Comment", ["Review", "Comments"], Some("Cmd+Shift+F2"), "{cell?, text, author?}", has_doc, |s, p| comment(
            s, p, true
        )),
        cmd!("review.replyComment", "Reply", [], None, "{cell?, text, author?}", has_doc, reply_comment),
        cmd!("review.resolveComment", "Resolve Thread", [], None, "{cell?, resolved?: true}", has_doc, resolve_comment),
        cmd!("review.deleteComment", "Delete Comment", ["Review", "Comments"], None, "{cell?}", has_doc, delete_comment),
        cmd!("review.showNote", "Show/Hide Note", ["Review", "Notes"], None, "{cell?}", has_doc, show_note),
        cmd!(
            "insert.symbol",
            "Symbol",
            ["Insert", "Symbols"],
            None,
            "{char: \"€\"} (inserted at the end of the active cell's text)",
            has_doc,
            insert_symbol
        ),
        cmd!(
            "home.conditionalFormat",
            "Conditional Formatting",
            ["Home", "Styles"],
            None,
            "{range?, rule: {type: cellIs|expression|containsText|beginsWith|endsWith|blanks|noBlanks|errors|noErrors|duplicate|unique|top10|aboveAverage|timePeriod|colorScale|dataBar|iconSet, operator?, value?, value2?, formula?, text?, rank?, bottom?, percent?, below?, period?, colors?: [..], color?, set?, style?: {font..fill..}|preset: lightRedFill|redText|yellowFill|greenFill|redBorder|lightRedFillDarkRedText…}}",
            has_doc,
            add_cf
        ),
        cmd!("home.clearRules", "Clear Rules", ["Home", "Styles", "Conditional Formatting"], None, "{range?|sheet: true}", has_doc, clear_cf),
        cmd!(
            "home.manageRules",
            "Manage Rules…",
            ["Home", "Styles", "Conditional Formatting"],
            None,
            "{delete?: index, moveUp?: index, moveDown?: index}",
            has_doc,
            manage_cf
        ),
    ]
}

fn with(p: &Json, k: &str, v: Json) -> Json {
    let mut m = p.as_object().cloned().unwrap_or_default();
    m.insert(k.into(), v);
    Json::Object(m)
}

fn block(s: &Session, p: &Json) -> Result<RangeRef> {
    if any_param(p, "range").is_some() {
        return target_range(s, p);
    }
    let d = s.doc()?;
    let sh = d.wb.active().ok_or(EngineError::NoDocument)?;
    let sel = d.selection.current();
    if !sel.is_single() {
        return Ok(sel);
    }
    Ok(current_region(sh, d.selection.active))
}

// ---------------------------------------------------------------- tables

fn insert_table(s: &mut Session, p: &Json) -> Result<Json> {
    let r = block(s, p)?;
    let sheet = target_sheet(s, p)?;
    // WHIQ (point 133): a header row alone is a table of two rows, the header and an empty data row, as Excel's Insert Table makes
    // it (a table of only its header row, written so, is a workbook Excel will not open)
    let asked = r;
    let r = if r.height() == 1 && bool_param(p, "header") == Some(true) && r.end.row + 1 < MAX_ROWS {
        RangeRef::new(r.start, CellRef::new(r.end.row + 1, r.end.col))
    } else {
        r
    };
    let d = s.doc()?;
    if d.wb.sheet(sheet).is_some_and(|sh| sh.tables.iter().any(|t| t.range.intersects(&r))) {
        return Err(EngineError::Other("A table can't overlap another table.".into()));
    }
    let arrays = |sh: &gridcraft_model::Sheet| {
        sh.cells.iter().any(|(_, x)| x.formula.as_ref().and_then(|f| f.array).is_some_and(|a| !a.is_single() && a.intersects(&r)))
    };
    if d.wb.sheet(sheet).is_some_and(arrays) {
        return Err(EngineError::Other("Multi-cell array formulas aren't allowed in tables.".into()));
    }
    if r.count() > 50_000_000 {
        return Err(bad("insert.table", "range too large"));
    }
    let header = bool_param(p, "header").unwrap_or_else(|| {
        let sh = d.wb.sheet(sheet);
        sh.is_some_and(|sh| (r.start.col..=r.end.col).all(|c| sh.value(CellRef::new(r.start.row, c)).is_text()) && r.height() > 1)
    });
    let name = str_param(p, "name")
        .map(str::to_string)
        .unwrap_or_else(|| (1..).map(|n| format!("Table{n}")).find(|n| d.wb.table(n).is_none()).unwrap_or_else(|| "Table".into()));
    if !valid_table_name(&name) {
        return Err(EngineError::Other("The name that you entered is not valid.".into()));
    }
    if d.wb.table(&name).is_some() || d.wb.names.iter().any(|n| n.name.eq_ignore_ascii_case(&name)) {
        return Err(EngineError::Other("The name entered already exists. Enter a unique name.".into()));
    }
    // Without a header row, the data moves down a row to make room for one: never a table with it.
    let moves_a_table = |sh: &gridcraft_model::Sheet| {
        sh.tables.iter().any(|t| t.range.end.row >= r.start.row && t.range.start.col <= r.end.col && t.range.end.col >= r.start.col)
    };
    if !header && d.wb.sheet(sheet).is_some_and(moves_a_table) {
        return Err(EngineError::Other("This operation isn't allowed: it would shift cells in a table on your worksheet.".into()));
    }
    let style = table_style_named(p)?;
    let id = d.wb.next_object_id();
    edit(s, |cx| {
        // Without a header row, insert one with generic names.
        let r = if header {
            r
        } else {
            let sh = cx.sheet_mut(sheet)?;
            // The header row pushes the data down one row: never off the end of the sheet.
            let last = RangeRef::new(CellRef::new(MAX_ROWS - 1, r.start.col), CellRef::new(MAX_ROWS - 1, r.end.col));
            if sh.cells.iter_range(last).any(|(_, x)| x.formula.is_some() || !x.value.is_empty()) {
                return Err(EngineError::Other("To prevent possible loss of data, cells can't be pushed off the end of the worksheet.".into()));
            }
            sh.cells.shift_rows_in_cols(r.start.col, r.end.col, r.start.row, 1);
            sh.cell_pictures = std::mem::take(&mut sh.cell_pictures)
                .into_iter()
                .filter_map(|(c, v)| {
                    let dest = if c.col >= r.start.col && c.col <= r.end.col && c.row >= r.start.row { c.offset(1, 0) } else { Some(c) };
                    dest.map(|c| (c, v))
                })
                .collect();
            for (i, c) in (r.start.col..=r.end.col).enumerate() {
                sh.set_value(CellRef::new(r.start.row, c), gridcraft_core::Value::text(format!("Column{}", i + 1)));
            }
            cx.structural = true;
            RangeRef::new(r.start, CellRef::new((r.end.row + 1).min(MAX_ROWS - 1), r.end.col))
        };
        let sh = cx.sheet_mut(sheet)?;
        let mut names: Vec<String> = Vec::new();
        // Lower-case names taken, and the next suffix for each header, so that thousands of equal
        // headers don't take cubic time.
        let mut taken = std::collections::HashSet::new();
        let mut next_suffix = std::collections::HashMap::new();
        for c in r.start.col..=r.end.col {
            let mut n = sh.value(CellRef::new(r.start.row, c)).display();
            if n.is_empty() {
                n = format!("Column{}", c - r.start.col + 1);
            }
            let base = n.clone();
            let key = base.to_ascii_lowercase();
            let mut k = next_suffix.get(&key).copied().unwrap_or(2);
            while taken.contains(&n.to_ascii_lowercase()) {
                n = format!("{base}{k}");
                k += 1;
            }
            next_suffix.insert(key, k);
            taken.insert(n.to_ascii_lowercase());
            // (item 26, 26.3.1 — blind review: a header made unique by its number could pass Excel's 32,767)
            if n.len() > gridcraft_functions::MAX_TEXT && n.encode_utf16().count() > gridcraft_functions::MAX_TEXT {
                return Err(bad(
                    "insert.table",
                    format!(
                        "the header of column {} would be {} characters with the number that tells it from an equal one; an Excel cell holds at most 32,767 — shorten the header",
                        c - r.start.col + 1,
                        n.encode_utf16().count()
                    ),
                ));
            }
            // Headers are text.
            sh.set_value(CellRef::new(r.start.row, c), gridcraft_core::Value::text(n.as_str()));
            names.push(n);
        }
        sh.tables.push(Table {
            id,
            name: name.clone(),
            range: r,
            header_row: true,
            totals_row: false,
            columns: names
                .into_iter()
                .map(|n| TableColumn { name: n, totals: TotalsFn::None, totals_label: None, formula: None, unique_name: None, xml: None })
                .collect(),
            style,
            banded_rows: true,
            banded_cols: false,
            first_col: false,
            last_col: false,
            filter_button: true,
            filter: vec![],
            table_type: None,
            connection_id: None,
        });
        cx.structural = true;
        let mut out = json!({"table": name, "range": r.a1()});
        if r != asked {
            out["note"] = json!(format!("A header row alone is a table of two rows, as Excel's Insert Table makes it: {} is the header and row {} an empty data row.", asked.a1(), r.end.row + 1));
        }
        Ok(out)
    })
}

fn find_table(s: &Session, p: &Json) -> Result<(usize, usize)> {
    let d = s.doc()?;
    if let Some(n) = str_param(p, "table") {
        return d.wb.table(n).ok_or_else(|| bad("table", format!("no table named `{n}`")));
    }
    let sheet = d.wb.active_sheet;
    let sh = d.wb.sheet(sheet).ok_or(EngineError::NoDocument)?;
    let ti = sh
        .tables
        .iter()
        .position(|t| t.range.contains(d.selection.active))
        .ok_or_else(|| EngineError::Disabled("table".into(), "select a cell in a table".into()))?;
    Ok((sheet, ti))
}

fn table_flag(s: &mut Session, p: &Json, which: &str) -> Result<Json> {
    let (si, ti) = find_table(s, p)?;
    let on = bool_param(p, "on");
    edit(s, |cx| {
        let sh = cx.sheet_mut(si)?;
        let Some(t) = sh.tables.get_mut(ti) else { return Ok(Json::Null) };
        match which {
            "totals" => {
                let v = on.unwrap_or(!t.totals_row);
                if v != t.totals_row {
                    if v && t.range.end.row.saturating_add(1) >= MAX_ROWS {
                        return Err(EngineError::Other("There's no room below the table for the total row.".into()));
                    }
                    t.totals_row = v;
                    if v {
                        t.range.end.row += 1;
                        if let Some(first) = t.columns.first_mut() {
                            first.totals_label = Some("Total".into());
                        }
                        if t.columns.len() > 1
                            && let Some(last) = t.columns.last_mut()
                            && last.totals == TotalsFn::None
                        {
                            last.totals = TotalsFn::Sum;
                        }
                    } else {
                        let row = t.range.end.row;
                        t.range.end.row = t.range.end.row.saturating_sub(1);
                        let (c0, c1) = (t.range.start.col, t.range.end.col);
                        for c in c0..=c1 {
                            sh.remove_cell(CellRef::new(row, c));
                        }
                    }
                    write_totals(sh, ti);
                    cx.structural = true;
                }
            }
            "bandedRows" => t.banded_rows = on.unwrap_or(!t.banded_rows),
            "bandedCols" => t.banded_cols = on.unwrap_or(!t.banded_cols),
            "firstCol" => t.first_col = on.unwrap_or(!t.first_col),
            "lastCol" => t.last_col = on.unwrap_or(!t.last_col),
            "header" => {
                t.filter_button = on.unwrap_or(!t.filter_button);
                if !t.filter_button {
                    t.filter.clear();
                }
            }
            _ => {}
        }
        Ok(Json::Null)
    })
}

/// Writes the totals row cells (labels and SUBTOTAL formulas).
fn write_totals(sh: &mut Sheet, ti: usize) {
    let Some(t) = sh.tables.get(ti).cloned() else { return };
    if !t.totals_row {
        return;
    }
    let row = t.range.end.row;
    for (i, col) in t.columns.iter().enumerate() {
        let c = CellRef::new(row, t.range.start.col + i as u32);
        if let Some(code) = col.totals.subtotal_code() {
            let f = format!("=SUBTOTAL({code},{}[{}])", t.name, col.name);
            sh.set_cell(c, Cell { formula: Some(std::sync::Arc::new(Formula::new(&f))), value: gridcraft_core::Value::Empty, style: sh.style_id(c) });
        } else if let Some(l) = &col.totals_label {
            sh.set_value(c, gridcraft_core::Value::text(l.as_str()));
        } else {
            sh.remove_cell(c);
        }
    }
}

fn table_total_fn(s: &mut Session, p: &Json) -> Result<Json> {
    let (si, ti) = find_table(s, p)?;
    let col = str_param(p, "column").ok_or_else(|| bad("table.totalFunction", "missing `column`"))?.to_string();
    let f = match str_param(p, "function").unwrap_or("sum") {
        "average" => TotalsFn::Average,
        "count" => TotalsFn::Count,
        "countNums" => TotalsFn::CountNums,
        "max" => TotalsFn::Max,
        "min" => TotalsFn::Min,
        "stdDev" => TotalsFn::StdDev,
        "var" => TotalsFn::Var,
        "none" => TotalsFn::None,
        _ => TotalsFn::Sum,
    };
    edit(s, |cx| {
        let sh = cx.sheet_mut(si)?;
        if let Some(t) = sh.tables.get_mut(ti)
            && let Some(i) = t.column_index(&col)
            && let Some(c) = t.columns.get_mut(i)
        {
            c.totals = f;
        }
        write_totals(sh, ti);
        cx.structural = true;
        Ok(Json::Null)
    })
}

fn table_style(s: &mut Session, p: &Json) -> Result<Json> {
    let (si, ti) = find_table(s, p)?;
    let style = table_style_named(p)?;
    edit(s, |cx| {
        if let Some(t) = cx.sheet_mut(si)?.tables.get_mut(ti) {
            t.style = style.clone();
        }
        Ok(Json::Null)
    })
}

/// Table names follow the Microsoft name rules, as the xlsx writer does: letters, digits, `_` and `.`,
/// starting with a letter, `_` or `\`. Anything else (a hyphen, say) would read as an operator inside a
/// structured reference, and the writer would rename the table on save.
fn valid_table_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '\\')
        && CellRef::parse(name).is_none()
        && name.chars().enumerate().all(|(i, c)| c.is_alphanumeric() || c == '_' || c == '.' || (i == 0 && c == '\\'))
}

fn table_rename(s: &mut Session, p: &Json) -> Result<Json> {
    let (si, ti) = find_table(s, p)?;
    let name = str_param(p, "name").ok_or_else(|| bad("table.rename", "missing `name`"))?.to_string();
    if !valid_table_name(&name) {
        return Err(EngineError::Other("The name that you entered is not valid.".into()));
    }
    if s.doc()?.wb.table(&name).is_some_and(|x| x != (si, ti)) {
        return Err(EngineError::Other("The name entered already exists. Enter a unique name.".into()));
    }
    edit(s, |cx| {
        let old = cx.wb.sheet(si).and_then(|sh| sh.tables.get(ti)).map(|t| t.name.clone()).unwrap_or_default();
        if let Some(t) = cx.sheet_mut(si)?.tables.get_mut(ti) {
            t.name = name.clone();
        }
        // Structured references follow the rename.
        for i in 0..cx.wb.sheets.len() {
            let keys: Vec<(CellRef, std::sync::Arc<Formula>)> =
                cx.wb.sheets.get(i).map(|s| s.cells.iter().filter_map(|(c, x)| x.formula.clone().map(|f| (c, f))).collect()).unwrap_or_default();
            // A bare name that is also a defined name resolves to the defined name, so it is not the table.
            let shadowed = cx.wb.name(&old, i).is_some();
            let Some(sh) = cx.wb.sheet_mut(i) else { continue };
            for (c, f) in keys {
                let Some(e) = f.expr() else { continue };
                let ne = e.map(&mut |x| match x {
                    gridcraft_formula::Expr::Struct(mut st) if st.table.eq_ignore_ascii_case(&old) => {
                        st.table = name.clone();
                        gridcraft_formula::Expr::Struct(st)
                    }
                    gridcraft_formula::Expr::Name(n) if !shadowed && n.eq_ignore_ascii_case(&old) => gridcraft_formula::Expr::Name(name.clone()),
                    o => o,
                });
                if let Some(cell) = sh.cells.get_mut(c) {
                    cell.formula = Some(std::sync::Arc::new(Formula::from_expr(ne)));
                }
            }
        }
        cx.structural = true;
        Ok(Json::Null)
    })
}

fn table_convert(s: &mut Session, p: &Json) -> Result<Json> {
    let (si, ti) = find_table(s, p)?;
    edit(s, |cx| {
        // Apply the table look as plain formatting, then drop the table.
        let wb = &mut cx.wb;
        let Some(t) = wb.sheet(si).and_then(|sh| sh.tables.get(ti)).cloned() else { return Ok(Json::Null) };
        let looks: Vec<(CellRef, Style)> = t.range.iter().map(|c| (c, crate::tables::table_cell_style(wb, si, &t, c))).collect();
        for (c, st) in looks {
            let id = wb.styles.intern(st);
            if let Some(sh) = wb.sheet_mut(si) {
                sh.set_style(c, id);
            }
        }
        if let Some(sh) = wb.sheet_mut(si) {
            sh.tables.remove(ti);
        }
        cx.structural = true;
        Ok(Json::Null)
    })
}

// ---------------------------------------------------------------- charts

/// WHIQ (item 26, B13): a chart type and subtype by name; one that is none of them is refused, naming the ones there are (an
/// unknown type or subtype was a clustered column chart, or the type's first kind, without a word).
pub fn chart_kind(t: &str, sub: &str) -> Result<ChartKind> {
    Ok(match (t, sub) {
        ("column", "" | "clustered") => ChartKind::ColumnClustered,
        ("column", "stacked") => ChartKind::ColumnStacked,
        ("column", "stacked100") => ChartKind::ColumnStacked100,
        ("bar", "stacked") => ChartKind::BarStacked,
        ("bar", "stacked100") => ChartKind::BarStacked100,
        ("bar", "" | "clustered") => ChartKind::BarClustered,
        ("line", "markers") => ChartKind::LineMarkers,
        ("line", "stacked") => ChartKind::LineStacked,
        ("line", "") => ChartKind::Line,
        ("pie", "") => ChartKind::Pie,
        ("doughnut", "") => ChartKind::Doughnut,
        ("area", "stacked") => ChartKind::AreaStacked,
        ("area", "") => ChartKind::Area,
        ("scatter", "lines") => ChartKind::ScatterLines,
        ("scatter", "" | "markers") => ChartKind::Scatter,
        ("bubble", "") => ChartKind::Bubble,
        ("radar", "") => ChartKind::Radar,
        ("histogram", "") => ChartKind::Histogram,
        ("waterfall", "") => ChartKind::Waterfall,
        ("funnel", "") => ChartKind::Funnel,
        ("treemap", "") => ChartKind::Treemap,
        ("sunburst", "") => ChartKind::Sunburst,
        ("boxWhisker", "") => ChartKind::BoxWhisker,
        ("stock", "") => ChartKind::Stock,
        ("combo", "") => ChartKind::Combo,
        _ => {
            return Err(bad(
                "chart",
                format!(
                    "unknown chart `{t}`{}: the types are column, bar, line, pie, doughnut, area, scatter, bubble, radar, histogram, waterfall, funnel, treemap, sunburst, boxWhisker, stock, combo; the subtypes column / bar: clustered, stacked, stacked100; line: markers, stacked; area: stacked; scatter: markers, lines",
                    if sub.is_empty() { String::new() } else { format!(" with subtype `{sub}`") }
                ),
            ));
        }
    })
}

// AGREED LIMIT (owner, 2026-11-28): 20 to 10,000 points — a chart's width and height; outside them refused — why: item 26 rule 6,
// "Necessary limits - agreed" — necessary because a chart must be drawable (a smaller one has no room for its plot, a larger one
// outgrows the sheet's drawing layer); it was clamped without a word (B12).
pub(crate) fn chart_size(cmd: &str, what: &str, v: f64) -> Result<f32> {
    if v.is_finite() && (20.0..=10_000.0).contains(&v) {
        Ok(v as f32)
    } else {
        Err(bad(cmd, format!("`{what}` is a size in points from 20 to 10,000 (got {v})")))
    }
}

/// WHIQ (item 29.8.3): the data of a chart — one block, or several areas as Excel takes a selection of several ("A1:A9,D1:D9"):
/// over the same rows they are columns side by side, over the same columns rows one under another, read as one block of their
/// rows and columns (its first column, or row, the categories when it holds labels). Excel needs such a selection to form a
/// rectangle; areas that do not line up, or overlap, are refused.
#[derive(Clone, Debug)]
pub struct ChartBlock {
    /// The block's rows and columns, in order (sheet indices).
    pub rows: Vec<u32>,
    pub cols: Vec<u32>,
    pub areas: Vec<RangeRef>,
}

impl ChartBlock {
    pub fn of(r: RangeRef) -> Self {
        ChartBlock { rows: (r.start.row..=r.end.row).collect(), cols: (r.start.col..=r.end.col).collect(), areas: vec![r] }
    }

    pub fn from_areas(cmd: &str, areas: Vec<RangeRef>) -> Result<Self> {
        let Some(&first) = areas.first() else { return Err(bad(cmd, "no range for the chart")) };
        if areas.iter().map(RangeRef::count).sum::<u64>() > MAX_CHART_CELLS {
            return Err(bad(cmd, "range too large for a chart"));
        }
        if areas.len() == 1 {
            return Ok(Self::of(first));
        }
        let list = || areas.iter().map(RangeRef::a1).collect::<Vec<_>>().join(",");
        let (rows, cols): (Vec<u32>, Vec<u32>) = if areas.iter().all(|a| a.start.row == first.start.row && a.end.row == first.end.row) {
            ((first.start.row..=first.end.row).collect(), areas.iter().flat_map(|a| a.start.col..=a.end.col).collect())
        } else if areas.iter().all(|a| a.start.col == first.start.col && a.end.col == first.end.col) {
            (areas.iter().flat_map(|a| a.start.row..=a.end.row).collect(), (first.start.col..=first.end.col).collect())
        } else {
            return Err(bad(
                cmd,
                format!(
                    "the areas {} do not line up: give areas over the same rows (columns side by side) or the same columns (rows one under another) — Excel charts a selection of several areas only when they form a rectangle",
                    list()
                ),
            ));
        };
        let mut seen = std::collections::HashSet::new();
        if !rows.iter().all(|r| seen.insert((*r, 0))) || !cols.iter().all(|c| seen.insert((*c, 1))) {
            return Err(bad(cmd, format!("the areas {} overlap: give each row or column of the chart's data once", list())));
        }
        Ok(ChartBlock { rows, cols, areas })
    }

    /// The block's source reference on `sheet` ("Sheet1!A1:A9,Sheet1!D1:D9").
    pub fn source(&self, sheet: &str) -> String {
        let q = gridcraft_formula::quote_sheet(sheet);
        self.areas.iter().map(|a| format!("{q}!{}", a.a1())).collect::<Vec<_>>().join(",")
    }
}

/// WHIQ (item 29.8.3): the areas of `range` and their sheet: the first area's, else `default`; an area naming another sheet is
/// refused (a chart's data is on one sheet).
pub(crate) fn parse_areas(cmd: &str, range: &str, default: &str) -> Result<(String, Vec<RangeRef>)> {
    let mut sheet: Option<String> = None;
    let mut out = Vec::new();
    for part in super::split_areas(range.trim().trim_start_matches('=')) {
        let (sh, body) = split_sheet(part.trim());
        let first = sheet.get_or_insert_with(|| sh.clone().unwrap_or_else(|| default.to_string()));
        if sh.is_some_and(|sh| !sh.eq_ignore_ascii_case(first)) {
            return Err(bad(cmd, format!("the areas of `{range}` are on different sheets; a chart's data is on one sheet")));
        }
        out.push(RangeRef::parse(body.trim()).ok_or_else(|| bad(cmd, format!("not a range: `{part}`")))?);
    }
    Ok((sheet.unwrap_or_else(|| default.to_string()), out))
}

/// The data a chart is inserted on: `range` (one block or several areas), else the selection (its areas), else the block
/// around the active cell.
/// WHIQ (item 63 review): with the sheet the data is on — the one `range` names, which may differ from the sheet the chart goes
/// on (`sheet`), as Excel's Select Data takes a range of another sheet (the data was read from the chart's sheet at the same
/// addresses).
fn chart_block(s: &Session, p: &Json) -> Result<(usize, ChartBlock)> {
    if let Some(r) = str_param(p, "range") {
        // the areas on the sheet the range names (the first area's), else the call's sheet
        let (name, areas) = parse_areas("insert.chart", r, &super::sheet_name_of(s, p)?)?;
        let data = s.doc()?.wb.sheet_index(&name).ok_or_else(|| bad("insert.chart", format!("no sheet named `{name}` (in `range`)")))?;
        return Ok((data, ChartBlock::from_areas("insert.chart", areas)?));
    }
    let active = s.doc()?.wb.active_sheet;
    let ranges = &s.doc()?.selection.ranges;
    if ranges.len() > 1 {
        return Ok((active, ChartBlock::from_areas("insert.chart", ranges.clone())?));
    }
    Ok((active, ChartBlock::from_areas("insert.chart", vec![block(s, p)?])?))
}

/// Builds series from a block: first row/column as names/categories when they're text.
pub fn series_from_range(sh: &Sheet, r: RangeRef, by_rows: bool) -> Vec<Series> {
    series_from_block(sh, &ChartBlock::of(r), by_rows)
}

/// [`series_from_range`] on a [`ChartBlock`]: a series over areas apart refers to each of its runs of cells, as Excel's union
/// reference does ("(Sheet1!$B$2,Sheet1!$D$2)").
pub fn series_from_block(sh: &Sheet, b: &ChartBlock, by_rows: bool) -> Vec<Series> {
    let q = gridcraft_formula::quote_sheet(&sh.name);
    let abs = |r: RangeRef| {
        format!(
            "{q}!${}${}:${}${}",
            gridcraft_core::col_to_letters(r.start.col),
            r.start.row + 1,
            gridcraft_core::col_to_letters(r.end.col),
            r.end.row + 1
        )
    };
    let abs1 = |c: CellRef| format!("{q}!${}${}", gridcraft_core::col_to_letters(c.col), c.row + 1);
    // the cells of `rows` × `cols` (one row or one column of the block), runs of neighbours as ranges
    let refer = |rows: &[u32], cols: &[u32]| -> String {
        let (along, fixed, vertical) = if cols.len() == 1 { (rows, cols[0], true) } else { (cols, rows[0], false) };
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for &i in along {
            match runs.last_mut() {
                Some(r) if i == r.1 + 1 => r.1 = i,
                _ => runs.push((i, i)),
            }
        }
        let parts: Vec<String> = runs
            .iter()
            .map(|&(a, z)| {
                if vertical {
                    abs(RangeRef::new(CellRef::new(a, fixed), CellRef::new(z, fixed)))
                } else {
                    abs(RangeRef::new(CellRef::new(fixed, a), CellRef::new(fixed, z)))
                }
            })
            .collect();
        if parts.len() == 1 { parts.concat() } else { format!("({})", parts.join(",")) }
    };
    let (Some(&r0), Some(&c0)) = (b.rows.first(), b.cols.first()) else { return Vec::new() };
    let is_text = |c: CellRef| sh.value(c).is_text() || sh.value(c).is_empty();
    let (h, w) = (b.rows.len(), b.cols.len());
    let header_row =
        h > 1 && b.cols.iter().any(|&c| sh.value(CellRef::new(r0, c)).is_text()) && b.cols.iter().skip(1).all(|&c| is_text(CellRef::new(r0, c)));
    // A blank top-left cell above a header row marks the first column as the category labels even
    // when it holds numbers (years, X values), the usual spreadsheet convention, so it isn't
    // plotted as a series of its own (#287).
    let blank_corner = header_row && sh.value(CellRef::new(r0, c0)).is_empty();
    let label_col = w > 1 && (blank_corner || b.rows.iter().skip(header_row as usize).all(|&row| is_text(CellRef::new(row, c0))));
    let drows = &b.rows[header_row as usize..];
    let dcols = &b.cols[label_col as usize..];
    if drows.is_empty() || dcols.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if !by_rows {
        for &c in dcols {
            out.push(Series {
                name: header_row.then(|| abs1(CellRef::new(r0, c))),
                categories: label_col.then(|| refer(drows, &[c0])),
                values: refer(drows, &[c]),
                bubble_sizes: None,
                color: None,
                secondary: false,
                kind: None,
                smooth: false,
                trendlines: Vec::new(),
                line: None,
                markers: None,
                line_width: None,
            });
        }
    } else {
        for &row in drows {
            out.push(Series {
                name: label_col.then(|| abs1(CellRef::new(row, c0))),
                categories: header_row.then(|| refer(&[r0], dcols)),
                values: refer(&[row], dcols),
                bubble_sizes: None,
                color: None,
                secondary: false,
                kind: None,
                smooth: false,
                trendlines: Vec::new(),
                line: None,
                markers: None,
                line_width: None,
            });
        }
    }
    out
}

/// A scatter plot of a block without category labels takes its first column (or row) as the X
/// values of the others, as Excel does: two plain columns make one series of points, not two (#428).
pub fn scatter_x_from_first(kind: ChartKind, series: &mut Vec<Series>) {
    if matches!(kind, ChartKind::Scatter | ChartKind::ScatterLines) && series.len() > 1 && series[0].categories.is_none() {
        let x = series.remove(0).values;
        for se in series.iter_mut() {
            se.categories = Some(x.clone());
        }
    }
}

/// Most cells a chart's source block may span (bounds the series it builds).
// AGREED LIMIT (owner, 2026-11-28): 1,000,000 cells — a chart source larger is refused ("range too large for a chart"); a table over 50,000,000 cells likewise — why: item 26 rule 5, "Timers, memory, and safety - agreed" — arbitrary by agreement.
const MAX_CHART_CELLS: u64 = 1_000_000;

/// Chart types that suit the shape of the data, best first, as `(type, subtype, label)` for
/// `insert.chart`. Our own heuristic from the shape of the block (series count, points per
/// series, text categories, negative values), not a copy of Excel's ranking: two numeric columns
/// without labels → scatter; one short series → column, pie, bar; long series → line; several
/// series → clustered and stacked columns and bars, line.
pub fn recommend_charts(s: &Session, p: &Json) -> Result<Vec<(&'static str, &'static str, &'static str)>> {
    let (data, b) = chart_block(s, p)?;
    let d = s.doc()?;
    let sh = d.wb.sheet(data).ok_or(EngineError::NoDocument)?;
    let by_rows = b.cols.len() > b.rows.len() + 1;
    let series = series_from_block(sh, &b, by_rows);
    // (item 29.8.3) a series over areas apart is a union of references
    let refs = |f: &str| -> Vec<RangeRef> {
        let mut v = Vec::new();
        if let Ok(e) = gridcraft_formula::parse(f) {
            e.walk(&mut |n| {
                if let gridcraft_formula::Expr::Ref(rf) = n {
                    v.push(rf.range());
                }
            });
        }
        v
    };
    let per: Vec<Vec<RangeRef>> = series.iter().map(|x| refs(&x.values)).collect();
    let points: u64 = per.first().map_or(0, |v| v.iter().map(RangeRef::count).sum());
    let ranges: Vec<RangeRef> = per.into_iter().flatten().collect();
    let (mut any_number, mut non_negative) = (false, true);
    for n in ranges.iter().flat_map(|rr| rr.iter()).filter_map(|c| sh.value(c).as_f64()) {
        any_number = true;
        non_negative &= n >= 0.0;
    }
    if series.is_empty() || !any_number {
        return Err(EngineError::Other("Select data for the chart first.".into()));
    }
    let labelled = series.first().is_some_and(|x| x.categories.is_some());
    const COLUMN: (&str, &str, &str) = ("column", "", "Clustered Column");
    const BAR: (&str, &str, &str) = ("bar", "", "Clustered Bar");
    const LINE: (&str, &str, &str) = ("line", "", "Line");
    const LINE_MARKERS: (&str, &str, &str) = ("line", "markers", "Line with Markers");
    const PIE: (&str, &str, &str) = ("pie", "", "Pie");
    const DOUGHNUT: (&str, &str, &str) = ("doughnut", "", "Doughnut");
    const AREA: (&str, &str, &str) = ("area", "", "Area");
    const SCATTER: (&str, &str, &str) = ("scatter", "", "Scatter");
    const STACKED_COLUMN: (&str, &str, &str) = ("column", "stacked", "Stacked Column");
    const STACKED_BAR: (&str, &str, &str) = ("bar", "stacked", "Stacked Bar");
    let mut out = Vec::new();
    if series.len() == 2 && !labelled && !by_rows {
        out.extend([SCATTER, LINE_MARKERS, COLUMN]);
    } else if series.len() == 1 {
        if points > 12 {
            out.extend([LINE, COLUMN, AREA]);
        } else {
            out.extend([COLUMN, BAR]);
            if non_negative && points >= 2 {
                out.extend([PIE, DOUGHNUT]);
            }
            out.push(LINE_MARKERS);
        }
    } else if points > 12 {
        out.extend([LINE, COLUMN, AREA, STACKED_COLUMN]);
    } else {
        out.extend([COLUMN, BAR, STACKED_COLUMN, LINE_MARKERS, STACKED_BAR]);
    }
    Ok(out)
}

/// The chart `insert.chart` would insert for these params, without inserting it: the sheet it
/// goes on and the chart (previews in the Recommended Charts dialog).
pub fn build_chart(s: &Session, p: &Json) -> Result<(usize, Chart)> {
    // (item 29.8.3) one block or several areas, as Excel
    let (data, b) = chart_block(s, p)?;
    let mut t = str_param(p, "type").unwrap_or("column").to_string();
    let mut sub = str_param(p, "subtype").unwrap_or("").to_string();
    if t == "auto" {
        let first = recommend_charts(s, p)?.into_iter().next().unwrap_or(("column", "", ""));
        t = first.0.into();
        sub = first.1.into();
    }
    let sheet = target_sheet(s, p)?;
    let d = s.doc()?;
    let sh = d.wb.sheet(data).ok_or(EngineError::NoDocument)?;
    // Excel plots series by the longer dimension (more rows → series in columns).
    let data_h = b.rows.len();
    let data_w = b.cols.len();
    let by_rows = data_w > data_h + 1;
    let kind = chart_kind(&t, &sub)?;
    let mut series = series_from_block(sh, &b, by_rows);
    if series.is_empty() {
        return Err(EngineError::Other("Select data for the chart first.".into()));
    }
    scatter_x_from_first(kind, &mut series);
    let id = d.wb.next_object_id();
    // to the right of the rightmost area
    let (top, right) = (b.areas.iter().map(|a| a.start.row).min().unwrap_or(0), b.areas.iter().map(|a| a.end.col).max().unwrap_or(0));
    let at = cell_param_on(s, p, "at", sheet)?.unwrap_or_else(|| CellRef::new(top, right + 2));
    let title = str_param(p, "title").map(str::to_string).or_else(|| {
        if series.len() == 1 {
            series[0].name.as_ref().map(|n| gridcraft_calc::evaluate(&d.wb, sheet, at, n).display())
        } else {
            Some("Chart Title".into())
        }
    });
    let chart = Chart {
        id,
        kind,
        anchor: Anchor {
            cell: at,
            dx: 0.0,
            dy: 0.0,
            // WHIQ (item 76): the agreed 20–10,000 points, checked here too (insert.chart took any size)
            width: chart_size("insert.chart", "width", f64_param(p, "width").unwrap_or(480.0))?,
            height: chart_size("insert.chart", "height", f64_param(p, "height").unwrap_or(288.0))?,
            mode: anchor_mode_param(p).unwrap_or_default(),
        },
        title,
        series,
        legend: if matches!(kind, ChartKind::Pie | ChartKind::Doughnut) { LegendPos::Right } else { LegendPos::Bottom },
        data_labels: false,
        gridlines: !matches!(kind, ChartKind::Pie | ChartKind::Doughnut | ChartKind::Treemap | ChartKind::Sunburst | ChartKind::Funnel),
        style: 1,
        x_title: None,
        y_title: None,
        y2_title: None,
        source: Some(b.source(&sh.name)),
        by_rows,
        pivot: None,
    };
    Ok((sheet, chart))
}

/// WHIQ: the scatter line options of a chart spec, `line`, `markers`, `line_width` (points,
/// also `lineWidth`) and `color` ("#RRGGBB"), on the chart and on each of `per_series` (which
/// win); markers default to on, except on a `ScatterLines` chart. Every styled series gets its colour (the renderer's palette
/// colour of its index when none is given), so the file and the rendered chart agree. Other
/// chart kinds and specs without any of the options are left as they are.
pub fn apply_scatter_lines(chart: &mut Chart, c: &Json, per_series: &[Json], theme: &Theme) -> Result<()> {
    if !matches!(chart.kind, ChartKind::Scatter | ChartKind::ScatterLines) {
        return Ok(());
    }
    let width = |p: &Json| -> Result<Option<f32>> {
        match f64_param(p, "line_width").or_else(|| f64_param(p, "lineWidth")) {
            None => Ok(None),
            // (item 26, B11: 0.25 to 20 points, Excel's line widths; outside them refused, they were clamped)
            Some(w) if w.is_finite() && (0.25..=20.0).contains(&w) => Ok(Some(w as f32)),
            Some(w) => Err(bad("chart", format!("`line_width` is a width in points from 0.25 to 20 (got {w}), e.g. 2.25"))),
        }
    };
    let color = |p: &Json| -> Result<Option<Color>> {
        match str_param(p, "color") {
            None => Ok(None),
            Some(h) => Color::from_hex(h).map(Some).ok_or_else(|| bad("chart", format!("`color` is \"#RRGGBB\" (got `{h}`)"))),
        }
    };
    let any = |p: &Json| ["line", "markers", "line_width", "lineWidth"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()));
    if !any(c) && !per_series.iter().any(any) {
        return Ok(());
    }
    let none = Json::Null;
    let (c_line, c_markers, c_width, c_color) = (bool_param(c, "line"), bool_param(c, "markers"), width(c)?, color(c)?);
    let lines_kind = chart.kind == ChartKind::ScatterLines;
    for (i, se) in chart.series.iter_mut().enumerate() {
        let sp = per_series.get(i).unwrap_or(&none);
        let line = bool_param(sp, "line").or(c_line).unwrap_or(lines_kind);
        let markers = bool_param(sp, "markers").or(c_markers).unwrap_or(!lines_kind);
        se.line = Some(line);
        se.markers = Some(markers);
        se.line_width = width(sp)?.or(c_width);
        if se.color.is_none() {
            let [r, g, b, _] = gridcraft_chart::series_color(theme, i);
            se.color = Some(c_color.unwrap_or(Color::rgb(r, g, b)));
        }
    }
    chart.kind = if chart.series.iter().any(|x| x.line == Some(true)) { ChartKind::ScatterLines } else { ChartKind::Scatter };
    Ok(())
}

fn insert_chart(s: &mut Session, p: &Json) -> Result<Json> {
    let (sheet, mut chart) = build_chart(s, p)?;
    let theme = s.doc()?.wb.theme.clone();
    // WHIQ: titles, and each series' own type and axis (a dual-axis combo in one call).
    for (k, slot) in [("xTitle", &mut chart.x_title), ("yTitle", &mut chart.y_title), ("y2Title", &mut chart.y2_title)] {
        let snake = match k {
            "xTitle" => "x_title",
            "yTitle" => "y_title",
            _ => "y2_title",
        };
        if let Some(t) = str_param(p, k).or_else(|| str_param(p, snake)) {
            *slot = Some(t.to_string());
        }
    }
    let specs: Vec<Json> = any_param(p, "series").and_then(Json::as_array).cloned().unwrap_or_default();
    for (i, sp) in specs.iter().enumerate() {
        let Some(se) = chart.series.get_mut(i) else {
            return Err(bad("insert.chart", format!("`series` has {} entries but the range makes {} series", specs.len(), chart.series.len())));
        };
        apply_series_spec(se, sp, "insert.chart")?;
    }
    if chart.series.iter().any(|x| x.secondary || x.kind.is_some()) && chart.kind != ChartKind::Combo {
        // A series of its own type or on the secondary axis makes the chart a combo: the others
        // keep the chart's type.
        let base = chart.kind;
        for se in chart.series.iter_mut().filter(|x| x.kind.is_none()) {
            se.kind = Some(base);
        }
        chart.kind = ChartKind::Combo;
    }
    if chart.kind == ChartKind::Combo {
        for (i, se) in chart.series.iter_mut().enumerate() {
            if se.kind.is_none() {
                se.kind = Some(if i == 0 { ChartKind::ColumnClustered } else { ChartKind::Line });
            }
        }
    }
    apply_scatter_lines(&mut chart, p, &[], &theme)?;
    let id = chart.id;
    // WHIQ (item 26, B10): the answer says where the chart went and its size (two columns right of the data and 480 x 288 points
    // when `at` and a size are not given: Excel's defaults)
    let placed = json!({"chart": id, "at": chart.anchor.cell.a1(), "width": chart.anchor.width, "height": chart.anchor.height, "title": chart.title});
    edit(s, |cx| {
        cx.sheet_mut(sheet)?.charts.push(chart);
        Ok(placed)
    })
}

/// WHIQ (item 63 review): a series' `values` / `categories` as Select Data takes them, a leading "=" dropped; refused in words
/// when it is not a range, areas of ranges, a defined name or an array.
fn series_source(cmd: &str, key: &str, v: &str) -> Result<String> {
    use gridcraft_formula::{BinOp, Expr};
    fn ok(e: &Expr) -> bool {
        match e {
            Expr::Ref(_) | Expr::Name(_) | Expr::Array(_) => true,
            Expr::Paren(x) => ok(x),
            Expr::Binary(BinOp::Union, a, b) => ok(a) && ok(b),
            _ => false,
        }
    }
    let f = v.trim().trim_start_matches('=').trim();
    match gridcraft_formula::parse(f) {
        Ok(e) if ok(&e) => Ok(f.to_string()),
        _ => Err(bad(
            cmd,
            format!("a series' `{key}` is a range like \"Sheet1!$B$2:$B$9\" (or a defined name, or an array like {{1,2,3}}); got `{v}`"),
        )),
    }
}

/// WHIQ: `{type?, subtype?, secondary?, name?, values?, categories?, color?}` applied to a series.
fn apply_series_spec(se: &mut Series, sp: &Json, cmd: &str) -> Result<()> {
    if !sp.is_object() {
        return Err(bad(cmd, "each `series` entry is an object, e.g. {\"type\": \"line\", \"secondary\": true}"));
    }
    if let Some(t) = str_param(sp, "type") {
        const TYPES: &[&str] = &["column", "bar", "line", "area", "scatter", "pie", "doughnut", "radar", "bubble"];
        if !TYPES.contains(&t) {
            return Err(bad(cmd, format!("a series `type` is one of {} (got `{t}`)", TYPES.join(", "))));
        }
        se.kind = Some(chart_kind(t, str_param(sp, "subtype").unwrap_or(""))?);
    }
    if let Some(v) = bool_param(sp, "secondary") {
        se.secondary = v;
    }
    // WHIQ (item 63 review): `values` and `categories` are what Select Data takes — a range ("Sheet1!$B$2:$B$9", areas apart in
    // brackets), a defined name or an array ({1,2,3}); anything else is refused (it was stored as written and saved as a broken
    // reference).
    if let Some(v) = str_param(sp, "values") {
        se.values = series_source(cmd, "values", v)?;
    }
    if let Some(v) = str_param(sp, "categories") {
        se.categories = Some(series_source(cmd, "categories", v)?);
    }
    // WHIQ (item 63 review): `name` as Select Data's Series name box takes it — text as written ("FY24", "P80"), or "=" and a cell
    // ("=Sheet1!$B$1"); a name that looked like a cell address was saved as a reference to that cell.
    if let Some(v) = str_param(sp, "name") {
        se.name = Some(match v.trim().strip_prefix('=') {
            Some(f) => match gridcraft_formula::parse(f.trim()) {
                Ok(gridcraft_formula::Expr::Ref(_)) => f.trim().to_string(),
                _ => {
                    return Err(bad(
                        cmd,
                        format!(
                            "a series `name` starting with \"=\" is a cell, like \"=Sheet1!$B$1\" (got `{v}`); for text send it without the \"=\""
                        ),
                    ));
                }
            },
            None => format!("\"{}\"", v.replace('"', "\"\"")),
        });
    }
    if let Some(h) = str_param(sp, "color") {
        se.color = Some(Color::from_hex(h).ok_or_else(|| bad(cmd, format!("`color` is \"#RRGGBB\" (got `{h}`)")))?);
    }
    Ok(())
}

/// WHIQ (item 63.3): Format Data Series › Line and Marker for one series of a scatter chart — `line`, `markers`, `lineWidth`
/// (points) — as `insert.chart` takes them for the chart; a series added to a scatter takes the first series' line and markers, as
/// Excel gives a new series its chart's format. On any other chart they are refused (only a scatter's series carry them).
fn scatter_series_format(c: &mut Chart, i: usize, adding: bool, p: &Json, theme: &Theme) -> Result<()> {
    const CMD: &str = "chart.setSeries";
    let asked = ["line", "markers", "lineWidth", "line_width"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()));
    if !matches!(c.kind, ChartKind::Scatter | ChartKind::ScatterLines) {
        return if asked {
            Err(bad(CMD, "`line`, `markers` and `lineWidth` are a scatter series' format: this chart is not a scatter"))
        } else {
            Ok(())
        };
    }
    let (line0, markers0) = c.series.first().map_or((None, None), |f| (f.line, f.markers));
    let Some(se) = c.series.get_mut(i) else { return Ok(()) };
    if adding {
        se.line = se.line.or(line0);
        se.markers = se.markers.or(markers0);
    }
    if let Some(v) = bool_param(p, "line") {
        se.line = Some(v);
    }
    if let Some(v) = bool_param(p, "markers") {
        se.markers = Some(v);
    }
    if let Some(w) = f64_param(p, "lineWidth").or_else(|| f64_param(p, "line_width")) {
        // (item 26, B11: 0.25 to 20 points, Excel's line widths, as insert.chart's `lineWidth`)
        if !(w.is_finite() && (0.25..=20.0).contains(&w)) {
            return Err(bad(CMD, format!("`lineWidth` is a width in points from 0.25 to 20 (got {w}), e.g. 2.25")));
        }
        se.line_width = Some(w as f32);
    }
    // a styled series without a colour gets the palette colour of its place, so the file and the picture agree (apply_scatter_lines)
    if (se.line.is_some() || se.markers.is_some()) && se.color.is_none() {
        let [r, g, b, _] = gridcraft_chart::series_color(theme, i);
        se.color = Some(Color::rgb(r, g, b));
    }
    c.kind = if c.series.iter().any(|x| x.line == Some(true)) { ChartKind::ScatterLines } else { ChartKind::Scatter };
    Ok(())
}

/// WHIQ `chart.setSeries`: one series of an existing chart: its type, axis, data or colour. A
/// series on the secondary axis or of a type of its own makes the chart a combo.
fn chart_set_series(s: &mut Session, p: &Json) -> Result<Json> {
    const CMD: &str = "chart.setSeries";
    let (si, ci) = find_chart(s, p)?;
    let n = s.doc()?.wb.sheet(si).and_then(|sh| sh.charts.get(ci)).map_or(0, |c| c.series.len());
    let k = u32_param(p, "series").map(|v| v as usize).ok_or_else(|| bad(CMD, format!("missing `series`: the series' number, 1 to {n}")))?;
    // WHIQ (item 63.3, 2026-12-09): the number after the last adds a series, as Excel's Select Data ▸ Add; it needs its values.
    if k == 0 || k > n + 1 {
        return Err(bad(CMD, format!("`series` is a number from 1 to {n}, or {} to add one (got {k})", n + 1)));
    }
    let adding = k == n + 1;
    if adding && str_param(p, "values").is_none_or(|v| v.trim().is_empty()) {
        return Err(bad(CMD, format!("series {k} is a new one: give its `values` (a range, e.g. \"Sheet1!C2:C9\")")));
    }
    edit(s, |cx| {
        let theme = cx.wb.theme.clone();
        let sh = cx.sheet_mut(si)?;
        let Some(c) = sh.charts.get_mut(ci) else { return Ok(Json::Null) };
        if matches!(c.kind, ChartKind::Pie | ChartKind::Doughnut) && bool_param(p, "secondary") == Some(true) {
            return Err(bad(CMD, "a pie or doughnut chart has no secondary axis"));
        }
        let base = c.kind;
        let first = c.series.first().and_then(|x| x.kind);
        if adding {
            c.series.push(Series::default());
        }
        if let Some(se) = c.series.get_mut(k - 1) {
            apply_series_spec(se, p, CMD)?;
        }
        scatter_series_format(c, k - 1, adding, p, &theme)?;
        if c.kind != ChartKind::Combo && c.series.iter().any(|x| x.secondary || x.kind.is_some_and(|kk| kk != base)) {
            for se in c.series.iter_mut().filter(|x| x.kind.is_none()) {
                se.kind = Some(base);
            }
            c.kind = ChartKind::Combo;
        } else if c.kind == ChartKind::Combo
            && first.is_none()
            && let Some(se) = c.series.first_mut()
            && se.kind.is_none()
        {
            se.kind = Some(ChartKind::ColumnClustered);
        }
        let se = c.series.get(k - 1).cloned().unwrap_or_default();
        Ok(json!({"chart": c.id, "series": k, "type": format!("{:?}", c.kind), "secondary": se.secondary}))
    })
}

fn find_chart(s: &Session, p: &Json) -> Result<(usize, usize)> {
    let d = s.doc()?;
    // WHIQ: `sheet` names the chart's sheet (default the active one).
    let sheet = if any_param(p, "sheet").is_some() { target_sheet(s, p)? } else { d.wb.active_sheet };
    let sh = d.wb.sheet(sheet).ok_or(EngineError::NoDocument)?;
    let idx = match u32_param(p, "chart") {
        Some(id) => sh.charts.iter().position(|c| c.id == id),
        None => sh.charts.len().checked_sub(1),
    };
    idx.map(|i| (sheet, i)).ok_or_else(|| bad("chart", "no such chart"))
}

fn chart_set(s: &mut Session, p: &Json) -> Result<Json> {
    let (si, ci) = find_chart(s, p)?;
    let at = cell_param_on(s, p, "at", si)?;
    edit(s, |cx| {
        let sh = cx.sheet_mut(si)?;
        let Some(c) = sh.charts.get_mut(ci) else { return Ok(Json::Null) };
        if let Some(t) = str_param(p, "type") {
            c.kind = chart_kind(t, str_param(p, "subtype").unwrap_or(""))?;
        }
        if let Some(t) = any_param(p, "title") {
            c.title = t.as_str().map(str::to_string);
        }
        if let Some(l) = str_param(p, "legend") {
            c.legend = match l {
                "none" => LegendPos::None,
                "top" => LegendPos::Top,
                "left" => LegendPos::Left,
                "right" => LegendPos::Right,
                "bottom" => LegendPos::Bottom,
                // (item 26: an unknown position was the bottom)
                other => return Err(bad("chart.set", format!("`legend` is none, top, left, right or bottom (got `{other}`)"))),
            };
        }
        if let Some(v) = bool_param(p, "dataLabels") {
            c.data_labels = v;
        }
        if let Some(v) = bool_param(p, "gridlines") {
            c.gridlines = v;
        }
        // (item 26, B12: outside Excel's styles 1-16 and sizes of 20 to 10,000 points refused, they were clamped)
        if let Some(v) = u32_param(p, "style") {
            if !(1..=16).contains(&v) {
                return Err(bad("chart.set", format!("`style` is a chart style from 1 to 16 (got {v})")));
            }
            c.style = v;
        }
        if let Some(t) = any_param(p, "xTitle") {
            c.x_title = t.as_str().map(str::to_string);
        }
        if let Some(t) = any_param(p, "yTitle") {
            c.y_title = t.as_str().map(str::to_string);
        }
        if let Some(t) = any_param(p, "y2Title").or_else(|| any_param(p, "y2_title")) {
            c.y2_title = t.as_str().map(str::to_string);
        }
        if let Some(at) = at {
            c.anchor.cell = at;
        }
        if let Some(w) = f64_param(p, "width") {
            c.anchor.width = chart_size("chart.set", "width", w)?;
        }
        if let Some(h) = f64_param(p, "height") {
            c.anchor.height = chart_size("chart.set", "height", h)?;
        }
        if let Some(v) = f64_param(p, "dx") {
            c.anchor.dx = v as f32;
        }
        if let Some(v) = f64_param(p, "dy") {
            c.anchor.dy = v as f32;
        }
        Ok(Json::Null)
    })
}

fn chart_switch(s: &mut Session, p: &Json) -> Result<Json> {
    let (si, ci) = find_chart(s, p)?;
    edit(s, |cx| {
        let Some(sh) = cx.wb.sheet(si) else { return Ok(Json::Null) };
        let Some(c) = sh.charts.get(ci) else { return Ok(Json::Null) };
        // Charts read from a file have no source range: take the block their series span.
        let Some((src, by_rows)) = c.source.clone().map(|s| (s, c.by_rows)).or_else(|| series_block(&c.series)) else { return Ok(Json::Null) };
        // (item 29.8.3) the source may be several areas
        let here = cx.wb.sheet(si).map(|sh| sh.name.clone()).unwrap_or_default();
        let Ok((sheet_name, mut areas)) = parse_areas("chart.switchRowColumn", &src, &here) else { return Ok(Json::Null) };
        let src_sheet = cx.wb.sheet_index(&sheet_name).unwrap_or(si);
        let Some(ssh) = cx.wb.sheet(src_sheet) else { return Ok(Json::Null) };
        // Whole-column/row references (common in files) span a million cells: clip the block's
        // far edges to the cells in use, then refuse anything still too large to chart.
        if let Some(used) = ssh.used_range() {
            for r in &mut areas {
                r.end.row = r.end.row.min(used.end.row).max(r.start.row);
                r.end.col = r.end.col.min(used.end.col).max(r.start.col);
            }
        }
        let b = ChartBlock::from_areas("chart.switchRowColumn", areas)?;
        let by_rows = !by_rows;
        let series = series_from_block(ssh, &b, by_rows);
        if let Some(c) = cx.sheet_mut(si)?.charts.get_mut(ci) {
            c.source.get_or_insert(src);
            c.by_rows = by_rows;
            c.series = series;
            scatter_x_from_first(c.kind, &mut c.series);
        }
        Ok(Json::Null)
    })
}

/// The block a chart's series come from, and whether each series is a row of it: the bounding
/// range of the series names, categories and values, when they're all references to one sheet.
fn series_block(series: &[Series]) -> Option<(String, bool)> {
    let mut sheet: Option<String> = None;
    let mut bounds: Option<RangeRef> = None;
    let mut rows = 0;
    for s in series {
        for (i, f) in [Some(&s.values), s.categories.as_ref(), s.name.as_ref()].into_iter().flatten().enumerate() {
            let Ok(gridcraft_formula::Expr::Ref(r)) = gridcraft_formula::parse(f) else { return None };
            let gridcraft_formula::SheetSel::Named(n) = &r.sheet else { return None };
            if !sheet.get_or_insert_with(|| n.clone()).eq_ignore_ascii_case(n) {
                return None;
            }
            let range = r.range();
            if i == 0 && range.height() == 1 && range.width() > 1 {
                rows += 1;
            }
            bounds = Some(bounds.map_or(range, |b| b.union(&range)));
        }
    }
    Some((format!("{}!{}", gridcraft_formula::quote_sheet(&sheet?), bounds?.a1()), rows > 0 && rows == series.len()))
}

fn chart_delete(s: &mut Session, p: &Json) -> Result<Json> {
    let (si, ci) = find_chart(s, p)?;
    edit(s, |cx| {
        cx.sheet_mut(si)?.charts.remove(ci);
        Ok(Json::Null)
    })
}

fn insert_sparkline(s: &mut Session, p: &Json) -> Result<Json> {
    let src = str_param(p, "range").ok_or_else(|| bad("insert.sparkline", "missing `range`"))?.to_string();
    let loc = cell_param(s, p, "location")?.ok_or_else(|| bad("insert.sparkline", "missing `location`"))?;
    let kind = match str_param(p, "type") {
        Some("column") => SparklineKind::Column,
        Some("winLoss") => SparklineKind::WinLoss,
        _ => SparklineKind::Line,
    };
    let markers = bool_param(p, "markers").unwrap_or(false);
    let sheet = s.doc()?.wb.active_sheet;
    edit(s, |cx| {
        let sh = cx.sheet_mut(sheet)?;
        sh.sparklines.retain(|x| x.cell != loc);
        sh.sparklines.push(Sparkline { cell: loc, source: src.clone(), kind, color: Color::Theme(4, 0), markers });
        Ok(Json::Null)
    })
}

fn insert_picture(s: &mut Session, p: &Json) -> Result<Json> {
    let placement = str_param(p, "placement").unwrap_or("overCells");
    if !matches!(placement, "cell" | "overCells") {
        return Err(bad("insert.picture", "placement must be cell or overCells"));
    }
    let data = if let Some(b) = str_param(p, "base64") {
        crate::io::base64_decode(b).ok_or_else(|| bad("insert.picture", "invalid base64"))?
    } else if let Some(path) = str_param(p, "path") {
        crate::io::read_file(path)?
    } else {
        s.ui_requests.push(crate::UiRequest::Dialog("insertPicture".into(), json!({"placement": placement})));
        return ok();
    };
    if placement == "cell" {
        let mime = validate_cell_picture(&data)?;
        let d = s.doc()?;
        let sheet = d.wb.active_sheet;
        let sh = d.wb.active().ok_or(EngineError::NoDocument)?;
        let at = match str_param(p, "at") {
            Some(a) => CellRef::parse(a).ok_or_else(|| bad("insert.picture", "invalid cell address"))?,
            None => d.selection.active,
        };
        let at = sh.merge_at(at).map(|r| r.start).unwrap_or(at);
        let style = sh.style_id(at);
        if sh.is_protected() && d.wb.styles.get(style).protection.locked && locked_cell_error(sh, at, &d.unlocked_ranges).is_some() {
            return Err(EngineError::Other(super::protected_msg(&sh.name, Some(at))));
        }
        let picture = CellPicture { data, mime: mime.into(), alt: str_param(p, "alt").unwrap_or("").into() };
        return edit(s, |cx| {
            cx.sheet_mut(sheet)?.set_picture(at, std::sync::Arc::new(picture));
            cx.touch(sheet, at);
            Ok(json!({"cell": at.a1(), "placement": "cell"}))
        });
    }
    // WHIQ (item 76): a picture is held whole in memory, so it is bounded by this process's memory budget, said in words (it was
    // "image larger than 64 MB", a number of no one's)
    if data.len() as u64 > gridcraft_core::memory::budget() {
        return Err(bad(
            "insert.picture",
            format!(
                "the picture is {} and is held whole in memory, past this process's {} memory budget ({}): make it smaller (a lower resolution, or JPEG)",
                crate::pressure::mb(data.len() as u64),
                crate::pressure::mb(gridcraft_core::memory::budget()),
                gridcraft_core::memory::budget_source()
            ),
        ));
    }
    let mime = str_param(p, "mime")
        .map(str::to_string)
        .unwrap_or_else(|| if data.starts_with(&[0x89, b'P', b'N', b'G']) { "image/png".into() } else { "image/jpeg".into() });
    let (w, h) = crate::io::image_size(&data).unwrap_or((320, 240));
    let d = s.doc()?;
    let id = d.wb.next_object_id();
    let at = cell_param(s, p, "at")?.unwrap_or(d.selection.active);
    let scale = (640.0 / w.max(1) as f32).min(1.0);
    // WHIQ (owner, 2026-11-02): a picture keeps its aspect ratio unless `lockAspect: false`, as in Excel and PowerPoint — one
    // side given, the other follows (a width alone used to leave the height at the picture's own, stretching it); both given
    // while locked, the width wins and the answer says the height asked for was not used.
    let ratio = if h > 0 { w as f32 / h as f32 } else { 1.0 };
    let (pw, ph, note) = picture_size(
        f64_param(p, "width").map(|v| v as f32),
        f64_param(p, "height").map(|v| v as f32),
        (w as f32 * scale, h as f32 * scale),
        ratio,
        bool_param(p, "lockAspect").unwrap_or(true),
    );
    let img = Image {
        id,
        anchor: Anchor {
            cell: at,
            dx: 0.0,
            dy: 0.0,
            width: pw,
            height: ph,
            // Excel inserts pictures as "Move but don't size with cells" (`editAs="oneCell"`).
            mode: anchor_mode_param(p).unwrap_or(gridcraft_model::AnchorMode::MoveOnly),
        },
        data,
        mime,
        alt: str_param(p, "alt").unwrap_or("").into(),
    };
    let sheet = d.wb.active_sheet;
    edit(s, |cx| {
        cx.sheet_mut(sheet)?.images.push(img);
        let mut out = json!({"image": id, "width": pw, "height": ph});
        if let Some(n) = &note {
            out["note"] = json!(n);
        }
        Ok(out)
    })
}

/// A picture's size from the width / height asked for: with the ratio locked one side follows the other and, both given, the
/// width wins (the note says so); unlocked, both apply and the note warns of a change of shape. `own` is the size used when
/// neither is given.
fn picture_size(w: Option<f32>, h: Option<f32>, own: (f32, f32), ratio: f32, lock: bool) -> (f32, f32, Option<String>) {
    let ratio = if ratio.is_finite() && ratio > 0.0 { ratio } else { 1.0 };
    match (w, h, lock) {
        (Some(w), Some(h), true) => (
            w,
            w / ratio,
            Some(format!(
                "Aspect ratio locked (a picture's default): the width was applied and the height followed to {:.2} pt; the height you asked ({h} pt) was not used. To set both sides freely pass lockAspect: false — a large change of shape squeezes or stretches the photo.",
                w / ratio
            )),
        ),
        (Some(w), None, true) => (w, w / ratio, None),
        (None, Some(h), true) => (h * ratio, h, None),
        (Some(w), Some(h), false) if h > 0.0 && ((w / h) / ratio - 1.0).abs() > 1e-4 => (
            w,
            h,
            Some(format!(
                "Aspect ratio unlocked: the picture's shape is {:.3}:1 instead of its own {ratio:.3}:1, so the photo is squeezed or stretched — render the range to check it reads right.",
                w / h
            )),
        ),
        (w, h, _) => (w.unwrap_or(own.0), h.unwrap_or(own.1), None),
    }
}

/// Validate before mutating the workbook; header dimensions alone do not prove the pixels decode.
// AGREED LIMIT (owner, 2026-11-28): a picture placed in a cell is at most 16 MiB, 8,192 pixels a side and 16 million pixels, decoded
// within 64 MiB — said in insert.picture's description, refused in words — why: item 26 rule 5, "Timers, memory, and safety - agreed"
// (classified in item 76) — necessary because every cell picture is decoded each time its cell is drawn, and a hostile file must not
// decode into an unbounded allocation.
fn validate_cell_picture(data: &[u8]) -> Result<&'static str> {
    if data.len() > 16 * 1024 * 1024 {
        return Err(bad(
            "insert.picture",
            format!(
                "a picture placed in a cell is at most 16 MiB, and this one is {}: place it over the cells (placement: overCells), or make it smaller",
                crate::pressure::mb(data.len() as u64)
            ),
        ));
    }
    let format = image::guess_format(data).map_err(|_| bad("insert.picture", "choose a valid PNG or JPEG picture"))?;
    let mime = match format {
        image::ImageFormat::Png => "image/png",
        image::ImageFormat::Jpeg => "image/jpeg",
        _ => return Err(bad("insert.picture", "cell pictures support PNG and JPEG")),
    };
    let (width, height) = image::ImageReader::with_format(std::io::Cursor::new(data), format)
        .into_dimensions()
        .map_err(|_| bad("insert.picture", "invalid image dimensions"))?;
    if width == 0 || height == 0 || width > 8192 || height > 8192 || u64::from(width) * u64::from(height) > 16_000_000 {
        return Err(bad(
            "insert.picture",
            format!(
                "a picture placed in a cell is at most 8,192 pixels a side and 16 million pixels, and this one is {width} x {height}: place it over the cells (placement: overCells), or make it smaller"
            ),
        ));
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|_| bad("insert.picture", "picture cannot be decoded within the 64 MiB limit"))?;
    Ok(mime)
}

fn insert_shape(s: &mut Session, p: &Json) -> Result<Json> {
    let kind = match str_param(p, "kind").unwrap_or("rectangle") {
        "roundedRectangle" => ShapeKind::RoundedRectangle,
        "ellipse" | "oval" => ShapeKind::Ellipse,
        "triangle" => ShapeKind::Triangle,
        "line" => ShapeKind::Line,
        "arrow" => ShapeKind::Arrow,
        "textBox" => ShapeKind::TextBox,
        _ => ShapeKind::Rectangle,
    };
    let d = s.doc()?;
    let id = d.wb.next_object_id();
    let at = cell_param(s, p, "at")?.unwrap_or(d.selection.active);
    let fill = super::format::color_param(any_param(p, "fill")).unwrap_or(if kind == ShapeKind::TextBox {
        Color::rgb(255, 255, 255)
    } else {
        Color::Theme(4, 0)
    });
    let line = super::format::color_param(any_param(p, "line")).unwrap_or(if kind == ShapeKind::TextBox {
        Color::rgb(0x80, 0x80, 0x80)
    } else {
        Color::Theme(4, -250)
    });
    let shape = Shape {
        id,
        kind,
        anchor: Anchor {
            cell: at,
            dx: 0.0,
            dy: 0.0,
            // AGREED LIMIT (owner, 2026-11-28): 144 x 96 points when a shape's size is not given (a line: 0 high) — why: item 26 rule 4, "Defaults - agreed" — arbitrary by agreement.
            width: f64_param(p, "width").unwrap_or(144.0) as f32,
            height: f64_param(p, "height").unwrap_or(if kind == ShapeKind::Line { 0.0 } else { 96.0 }) as f32,
            mode: anchor_mode_param(p).unwrap_or_default(),
        },
        fill,
        line,
        text: str_param(p, "text").unwrap_or("").into(),
        format: Default::default(),
    };
    let sheet = d.wb.active_sheet;
    edit(s, |cx| {
        cx.sheet_mut(sheet)?.shapes.push(shape);
        Ok(json!({"shape": id}))
    })
}

/// A text box holds at most as many characters as a cell.
const SHAPE_TEXT_MAX_CHARS: usize = gridcraft_functions::MAX_TEXT;

fn shape_set_text(s: &mut Session, p: &Json) -> Result<Json> {
    let id = any_param(p, "id")
        .and_then(Json::as_u64)
        .and_then(|id| u32::try_from(id).ok())
        .ok_or_else(|| bad("shape.setText", "`id` must be a text box id"))?;
    let text = str_param(p, "text").ok_or_else(|| bad("shape.setText", "`text` must be a string"))?;
    if text.encode_utf16().count() > SHAPE_TEXT_MAX_CHARS {
        return Err(bad("shape.setText", "`text` is longer than 32,767 characters"));
    }
    let d = s.doc()?;
    let sheet = d.wb.active_sheet;
    let sh = d.wb.active().ok_or_else(|| bad("shape.setText", "no such text box"))?;
    let shape = sh.shapes.iter().find(|shape| shape.id == id).ok_or_else(|| bad("shape.setText", "no such text box"))?;
    if shape.kind != ShapeKind::TextBox {
        return Err(bad("shape.setText", "the shape is not a text box"));
    }
    // Sheet protection locks drawing objects unless it allows editing them.
    if sh.protection.as_ref().is_some_and(|pr| !pr.edit_objects) {
        return Err(EngineError::Other(super::protected_msg(&sh.name, None)));
    }
    if shape.text == text {
        return ok();
    }
    edit(s, |cx| {
        let shape = cx.sheet_mut(sheet)?.shapes.iter_mut().find(|shape| shape.id == id).ok_or_else(|| bad("shape.setText", "no such text box"))?;
        shape.text = text.into();
        Ok(Json::Null)
    })
}

fn delete_object(s: &mut Session, p: &Json) -> Result<Json> {
    let id = u32_param(p, "id").ok_or_else(|| bad("object.delete", "missing `id`"))?;
    let kind = str_param(p, "kind").unwrap_or("").to_string();
    let sheet = s.doc()?.wb.active_sheet;
    edit(s, |cx| {
        let sh = cx.sheet_mut(sheet)?;
        match kind.as_str() {
            "chart" => sh.charts.retain(|c| c.id != id),
            "image" => sh.images.retain(|c| c.id != id),
            "slicer" => sh.slicers.retain(|c| c.id != id),
            _ => sh.shapes.retain(|c| c.id != id),
        }
        Ok(Json::Null)
    })
}

fn move_object(s: &mut Session, p: &Json) -> Result<Json> {
    let id = u32_param(p, "id").ok_or_else(|| bad("object.move", "missing `id`"))?;
    let kind = str_param(p, "kind").unwrap_or("").to_string();
    let sheet = s.doc()?.wb.active_sheet;
    let at = cell_param(s, p, "at")?;
    edit(s, |cx| {
        let sh = cx.sheet_mut(sheet)?;
        let anchor = match kind.as_str() {
            "chart" => sh.charts.iter_mut().find(|c| c.id == id).map(|c| &mut c.anchor),
            "image" => sh.images.iter_mut().find(|c| c.id == id).map(|c| &mut c.anchor),
            "slicer" => sh.slicers.iter_mut().find(|c| c.id == id).map(|c| &mut c.anchor),
            "shape" => sh.shapes.iter_mut().find(|c| c.id == id).map(|c| &mut c.anchor),
            _ => None,
        };
        let Some(a) = anchor else { return Err(bad("object.move", "no such object")) };
        if let Some(at) = at {
            a.cell = at;
        }
        if let Some(v) = f64_param(p, "dx") {
            a.dx = v as f32;
        }
        if let Some(v) = f64_param(p, "dy") {
            a.dy = v as f32;
        }
        // AGREED LIMIT (owner, 2026-11-28): a width of 1 to 10,000 points and a height of 0 to 10,000 (a line is 0 high), refused outside
        // them in words, the size a kept ratio makes included — why: item 26 rule 6, "Necessary limits - agreed" (C33; marked in item
        // 76) — necessary because an object must be drawable, as for a chart (20 to 10,000).
        let dim = |k: &str, lo: f64, v: f64| -> Result<f32> {
            if v.is_finite() && (lo..=10000.0).contains(&v) {
                Ok(v as f32)
            } else {
                Err(bad("object", format!("`{k}` is a size in points from {lo} to 10,000 (got {v})")))
            }
        };
        let w = f64_param(p, "width").map(|v| dim("width", 1.0, v)).transpose()?;
        let h = f64_param(p, "height").map(|v| dim("height", 0.0, v)).transpose()?;
        if kind == "image" && (w.is_some() || h.is_some()) {
            // WHIQ (owner, 2026-11-02): a picture keeps its current ratio unless `lockAspect: false` (see picture_size).
            let ratio = if a.height > 0.0 { a.width / a.height } else { 1.0 };
            let (nw, nh, note) = picture_size(w, h, (a.width, a.height), ratio, bool_param(p, "lockAspect").unwrap_or(true));
            if !(1.0..=10000.0).contains(&nw) || !(0.0..=10000.0).contains(&nh) {
                return Err(bad(
                    "object",
                    format!(
                        "keeping the picture's ratio makes it {nw:.0} x {nh:.0} points: a size runs from 1 to 10,000; give both sizes, or lockAspect: false"
                    ),
                ));
            }
            a.width = nw;
            a.height = nh;
            let mut out = json!({"width": a.width, "height": a.height});
            if let Some(n) = note {
                out["note"] = json!(n);
            }
            return Ok(out);
        }
        if let Some(v) = w {
            a.width = v;
        }
        if let Some(v) = h {
            a.height = v;
        }
        Ok(Json::Null)
    })
}

/// Sets an object's anchor mode (Excel's "Move and size with cells" / "Move but don't size with
/// cells" / "Don't move or size with cells"), so it follows — or ignores — its rows and columns
/// when the sheet is sorted or edited structurally.
fn set_anchor_mode(s: &mut Session, p: &Json) -> Result<Json> {
    let id = u32_param(p, "id").ok_or_else(|| bad("object.setAnchorMode", "missing `id`"))?;
    let kind = str_param(p, "kind").unwrap_or("").to_string();
    if !matches!(kind.as_str(), "chart" | "image" | "shape") {
        return Err(bad("object.setAnchorMode", "kind must be chart, image or shape"));
    }
    let mode = anchor_mode_param(p).ok_or_else(|| bad("object.setAnchorMode", "mode must be moveAndSize, moveOnly or absolute"))?;
    let sheet = s.doc()?.wb.active_sheet;
    edit(s, |cx| {
        let sh = cx.sheet_mut(sheet)?;
        let anchor = match kind.as_str() {
            "chart" => sh.charts.iter_mut().find(|c| c.id == id).map(|c| &mut c.anchor),
            "image" => sh.images.iter_mut().find(|c| c.id == id).map(|c| &mut c.anchor),
            _ => sh.shapes.iter_mut().find(|c| c.id == id).map(|c| &mut c.anchor),
        };
        let Some(a) = anchor else { return Err(bad("object.setAnchorMode", "no such object")) };
        a.mode = mode;
        Ok(json!({"mode": anchor_mode_name(mode)}))
    })
}

// ---------------------------------------------------------------- links & comments

fn insert_link(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let at = cell_param_on(s, p, "cell", sheet)?.unwrap_or(s.doc()?.selection.active);
    if bool_param(p, "remove").unwrap_or(false) {
        return edit(s, |cx| {
            cx.sheet_mut(sheet)?.hyperlinks.remove(&at);
            Ok(Json::Null)
        });
    }
    let Some(target) = str_param(p, "target").map(str::to_string) else {
        s.ui_requests.push(crate::UiRequest::Dialog("insertLink".into(), json!({})));
        return ok();
    };
    let text = str_param(p, "text").map(str::to_string);
    let tooltip = str_param(p, "tooltip").map(str::to_string);
    let external = links_outside(&s.doc()?.wb, sheet, &target);
    edit(s, |cx| {
        let link_style = cx.wb.styles.derive(cx.wb.sheet(sheet).map(|sh| sh.style_id(at)).unwrap_or_default(), |st| {
            st.font.color = Color::Theme(10, 0);
            st.font.underline = Underline::Single;
        });
        // (item 26, 26.3.1 — blind review: a link's text went in whole, past Excel's 32,767)
        let written = text.clone().or_else(|| cx.wb.sheet(sheet).is_some_and(|sh| sh.value(at).is_empty()).then(|| target.clone()));
        if let Some(t) = &written {
            super::edit::text_fits_cell(t, &cx.wb, sheet, at)?;
        }
        let sh = cx.sheet_mut(sheet)?;
        if let Some(t) = written {
            sh.set_cell(at, Cell { value: gridcraft_core::Value::text(t.as_str()), formula: None, style: link_style });
        } else {
            sh.set_style(at, link_style);
        }
        sh.hyperlinks.insert(at, Hyperlink { target: target.clone(), tooltip: tooltip.clone(), external });
        cx.touch(sheet, at);
        Ok(Json::Null)
    })
}

/// Follows a link: a reference selects it, an `http`/`https`/`mailto` address is handed to the
/// host (`UiRequest::OpenUrl`); anything else is refused ([`crate::links::classify`]). Opens no
/// dialog; the interactive click asks for confirmation first, in the UI.
fn open_link(s: &mut Session, p: &Json) -> Result<Json> {
    let target = match str_param(p, "url").or_else(|| str_param(p, "target")) {
        Some(t) => t.to_string(),
        None => {
            let sheet = target_sheet(s, p)?;
            let at = cell_param_on(s, p, "cell", sheet)?.unwrap_or(s.doc()?.selection.active);
            let Some(h) = s.doc()?.wb.sheet(sheet).and_then(|sh| sh.hyperlinks.get(&at)) else {
                return Err(EngineError::Other("There's no hyperlink in this cell.".into()));
            };
            h.target.clone()
        }
    };
    match crate::links::classify(&target) {
        crate::links::LinkKind::Internal(r) => super::edit::go_to(s, &json!({"reference": r.trim_start_matches('#')})),
        crate::links::LinkKind::External(u) => {
            s.ui_requests.push(crate::UiRequest::OpenUrl(u.clone()));
            Ok(json!({"opened": u}))
        }
        crate::links::LinkKind::Refused(why) => Err(EngineError::Other(why)),
    }
}

/// Sorts a link target as the two pages of Excel's Insert Hyperlink dialog do: "Place in This
/// Document" is a sheet reference, a defined name or `#…`; anything else ("Existing File or Web
/// Page") is outside the workbook and saved as a relationship.
fn links_outside(wb: &Workbook, sheet: usize, target: &str) -> bool {
    let t = target.trim();
    if t.starts_with('#') || wb.name(t, sheet).is_some() || wb.table(t).is_some() {
        return false;
    }
    let (on, body) = split_sheet(t);
    // Sheet names can't hold `: \ / ? * [ ]`, so `https://…!A1` or `C:\…!A1` is no sheet reference,
    // and `Book.xlsx#Sheet1!A1` is a place in another file unless a sheet has that name.
    let on_sheet = on.is_none_or(|name| {
        wb.sheets.iter().any(|s| s.name.eq_ignore_ascii_case(&name))
            || (!name.is_empty() && !name.contains([':', '\\', '/', '?', '*', '[', ']', '#']))
    });
    !(on_sheet && RangeRef::parse(body).is_some())
}

fn comment(s: &mut Session, p: &Json, threaded: bool) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let at = cell_param_on(s, p, "cell", sheet)?.unwrap_or(s.doc()?.selection.active);
    let text = str_param(p, "text").unwrap_or("").to_string();
    let author = str_param(p, "author").map(str::to_string).unwrap_or_else(|| s.prefs.user_name.clone());
    edit(s, |cx| {
        cx.sheet_mut(sheet)?.comments.insert(
            at,
            Comment { author: author.clone(), text: text.clone(), replies: vec![], threaded, resolved: false, visible: false, dates: vec![] },
        );
        Ok(json!({"cell": at.a1()}))
    })
}

fn reply_comment(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let at = cell_param_on(s, p, "cell", sheet)?.unwrap_or(s.doc()?.selection.active);
    let text = str_param(p, "text").unwrap_or("").to_string();
    let author = str_param(p, "author").map(str::to_string).unwrap_or_else(|| s.prefs.user_name.clone());
    edit(s, |cx| {
        let c = cx.sheet_mut(sheet)?.comments.get_mut(&at).ok_or_else(|| EngineError::Other("There's no comment in this cell.".into()))?;
        c.replies.push((author.clone(), text.clone()));
        Ok(Json::Null)
    })
}

fn resolve_comment(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let at = cell_param_on(s, p, "cell", sheet)?.unwrap_or(s.doc()?.selection.active);
    let v = bool_param(p, "resolved").unwrap_or(true);
    edit(s, |cx| {
        if let Some(c) = cx.sheet_mut(sheet)?.comments.get_mut(&at) {
            c.resolved = v;
        }
        Ok(Json::Null)
    })
}

fn delete_comment(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let ranges = target_ranges(s, p)?;
    edit(s, |cx| {
        cx.sheet_mut(sheet)?.comments.retain(|c, _| !ranges.iter().any(|r| r.contains(*c)));
        Ok(Json::Null)
    })
}

fn show_note(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let at = cell_param_on(s, p, "cell", sheet)?.unwrap_or(s.doc()?.selection.active);
    edit(s, |cx| {
        if let Some(c) = cx.sheet_mut(sheet)?.comments.get_mut(&at) {
            c.visible = !c.visible;
        }
        Ok(Json::Null)
    })
}

fn insert_symbol(s: &mut Session, p: &Json) -> Result<Json> {
    let ch = str_param(p, "char").unwrap_or("").to_string();
    let d = s.doc()?;
    let at = d.selection.active;
    let cur = d.wb.active().and_then(|sh| sh.cell(at)).map(|c| c.input_text()).unwrap_or_default();
    s.execute("cell.set", json!({"cell": at.a1(), "input": format!("{cur}{ch}")}))
}

// ---------------------------------------------------------------- conditional formatting

fn preset_style(name: &str) -> Style {
    let mut s = Style::default();
    match name {
        "redText" => s.font.color = Color::rgb(0x9C, 0x00, 0x06),
        "yellowFill" | "yellowFillDarkYellowText" => {
            s.fill = Fill::solid(Color::rgb(0xFF, 0xEB, 0x9C));
            s.font.color = Color::rgb(0x9C, 0x57, 0x00);
        }
        "greenFill" | "greenFillDarkGreenText" => {
            s.fill = Fill::solid(Color::rgb(0xC6, 0xEF, 0xCE));
            s.font.color = Color::rgb(0x00, 0x61, 0x00);
        }
        "lightRedFill" => s.fill = Fill::solid(Color::rgb(0xFF, 0xC7, 0xCE)),
        "redBorder" => {
            let l = BorderLine { style: BorderStyle::Thin, color: Color::rgb(0xC0, 0x00, 0x00) };
            s.borders = Borders { left: l, right: l, top: l, bottom: l, ..Default::default() };
        }
        _ => {
            s.fill = Fill::solid(Color::rgb(0xFF, 0xC7, 0xCE));
            s.font.color = Color::rgb(0x9C, 0x00, 0x06);
        }
    }
    s
}

fn add_cf(s: &mut Session, p: &Json) -> Result<Json> {
    let ranges = target_ranges(s, p)?;
    let sheet = target_sheet(s, p)?;
    let Some(rule) = any_param(p, "rule") else {
        s.ui_requests.push(crate::UiRequest::Dialog("newFormattingRule".into(), json!({})));
        return ok();
    };
    let g = |k: &str| rule.get(k).and_then(Json::as_str).map(str::to_string);
    let style = Box::new(match rule.get("style") {
        Some(st) if st.is_object() => {
            let base = serde_json::to_value(Style::default()).map_err(|e| EngineError::Other(e.to_string()))?;
            serde_json::from_value(super::format::merge_json(base, st)).map_err(|e| bad("home.conditionalFormat", e.to_string()))?
        }
        _ => preset_style(g("preset").as_deref().unwrap_or("lightRedFillDarkRedText")),
    });
    let kind = g("type").unwrap_or_else(|| "cellIs".into());
    let value_kind = |v: Option<&Json>, default: CfValueKind| -> CfValueKind {
        match v {
            Some(Json::Object(o)) => {
                let t = o.get("type").and_then(Json::as_str).unwrap_or("num");
                let val = o.get("value").and_then(Json::as_f64).unwrap_or(0.0);
                match t {
                    "min" => CfValueKind::Min,
                    "max" => CfValueKind::Max,
                    "percent" => CfValueKind::Percent(val),
                    "percentile" => CfValueKind::Percentile(val),
                    "formula" => CfValueKind::Formula(o.get("value").and_then(Json::as_str).unwrap_or("").into()),
                    _ => CfValueKind::Number(val),
                }
            }
            _ => default,
        }
    };
    let rule = match kind.as_str() {
        "cellIs" => {
            // Excel's file and VBA names (`lessThan`, …) are accepted too.
            let op = match g("operator").as_deref().unwrap_or("greater") {
                "between" => CfOperator::Between,
                "notBetween" => CfOperator::NotBetween,
                "equal" => CfOperator::Equal,
                "notEqual" => CfOperator::NotEqual,
                "less" | "lessThan" => CfOperator::Less,
                "greaterOrEqual" | "greaterThanOrEqual" => CfOperator::GreaterOrEqual,
                "lessOrEqual" | "lessThanOrEqual" => CfOperator::LessOrEqual,
                "greater" | "greaterThan" => CfOperator::Greater,
                other => return Err(bad("home.conditionalFormat", format!("unknown operator `{other}`"))),
            };
            let a = rule.get("value").map(super::edit::json_to_input).unwrap_or_default();
            let b = rule.get("value2").map(super::edit::json_to_input);
            let quote = |v: String| {
                if gridcraft_core::parse::parse_number_text(&v).is_some() || v.starts_with('=') {
                    v.trim_start_matches('=').to_string()
                } else {
                    format!("\"{}\"", v.replace('"', "\"\""))
                }
            };
            CfRule::CellIs { op, a: quote(a), b: b.map(quote), style }
        }
        "expression" => CfRule::Expression { formula: g("formula").unwrap_or_default().trim_start_matches('=').to_string(), style },
        "containsText" => CfRule::ContainsText { text: g("text").unwrap_or_default(), style },
        "notContainsText" => CfRule::NotContainsText { text: g("text").unwrap_or_default(), style },
        "beginsWith" => CfRule::BeginsWith { text: g("text").unwrap_or_default(), style },
        "endsWith" => CfRule::EndsWith { text: g("text").unwrap_or_default(), style },
        "blanks" => CfRule::Blanks { style },
        "noBlanks" => CfRule::NoBlanks { style },
        "errors" => CfRule::Errors { style },
        "noErrors" => CfRule::NoErrors { style },
        "duplicate" => CfRule::Duplicate { style },
        "unique" => CfRule::Unique { style },
        "top10" => CfRule::Top10 {
            bottom: rule.get("bottom").and_then(Json::as_bool).unwrap_or(false),
            percent: rule.get("percent").and_then(Json::as_bool).unwrap_or(false),
            rank: rule.get("rank").and_then(Json::as_u64).unwrap_or(10) as u32,
            style,
        },
        "aboveAverage" => CfRule::AboveAverage { below: rule.get("below").and_then(Json::as_bool).unwrap_or(false), equal: false, std_dev: 0, style },
        "timePeriod" => CfRule::TimePeriod { period: g("period").unwrap_or_else(|| "today".into()), style },
        "colorScale" => {
            let cols: Vec<Color> = rule
                .get("colors")
                .and_then(Json::as_array)
                .map(|a| a.iter().filter_map(|c| super::format::color_param(Some(c))).collect())
                .unwrap_or_else(|| vec![Color::rgb(0xF8, 0x69, 0x6B), Color::rgb(0xFF, 0xEB, 0x84), Color::rgb(0x63, 0xBE, 0x7B)]);
            let stops = match cols.len() {
                2 => vec![(CfValueKind::Min, cols[0]), (CfValueKind::Max, cols[1])],
                _ => vec![
                    (CfValueKind::Min, cols.first().copied().unwrap_or_default()),
                    (CfValueKind::Percentile(50.0), cols.get(1).copied().unwrap_or_default()),
                    (CfValueKind::Max, cols.get(2).copied().unwrap_or_default()),
                ],
            };
            CfRule::ColorScale { stops }
        }
        "dataBar" => CfRule::DataBar {
            min: value_kind(rule.get("min"), CfValueKind::Min),
            max: value_kind(rule.get("max"), CfValueKind::Max),
            color: super::format::color_param(rule.get("color")).unwrap_or(Color::rgb(0x63, 0x8E, 0xC6)),
            gradient: rule.get("gradient").and_then(Json::as_bool).unwrap_or(true),
            show_value: true,
        },
        "iconSet" => CfRule::IconSet {
            set: g("set").unwrap_or_else(|| "3TrafficLights1".into()),
            thresholds: vec![],
            reverse: rule.get("reverse").and_then(Json::as_bool).unwrap_or(false),
            show_value: true,
        },
        other => return Err(bad("home.conditionalFormat", format!("unknown rule type `{other}`"))),
    };
    edit(s, |cx| {
        let sh = cx.sheet_mut(sheet)?;
        let priority = sh.cond_formats.iter().map(|c| c.priority).max().unwrap_or(0) + 1;
        // New rules take precedence over older ones.
        for cf in sh.cond_formats.iter_mut() {
            cf.priority += 1;
        }
        sh.cond_formats.insert(0, CondFormat { ranges: ranges.clone(), rule, priority: 1, stop_if_true: false });
        let _ = priority;
        Ok(json!({"rules": sh.cond_formats.len()}))
    })
}

fn clear_cf(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    let whole = bool_param(p, "sheet").unwrap_or(false);
    let ranges = target_ranges(s, p)?;
    edit(s, |cx| {
        let sh = cx.sheet_mut(sheet)?;
        if whole {
            sh.cond_formats.clear();
        } else {
            for cf in sh.cond_formats.iter_mut() {
                cf.ranges.retain(|r| !ranges.iter().any(|x| x.intersects(r)));
            }
            sh.cond_formats.retain(|c| !c.ranges.is_empty());
        }
        Ok(Json::Null)
    })
}

fn manage_cf(s: &mut Session, p: &Json) -> Result<Json> {
    let sheet = target_sheet(s, p)?;
    if any_param(p, "delete").is_none() && any_param(p, "moveUp").is_none() && any_param(p, "moveDown").is_none() {
        let list: Vec<Json> = s
            .doc()?
            .wb
            .sheet(sheet)
            .map(|sh| {
                sh.cond_formats.iter().map(|c| json!({"ranges": c.ranges.iter().map(|r| r.a1()).collect::<Vec<_>>(), "rule": c.rule})).collect()
            })
            .unwrap_or_default();
        return Ok(json!({"rules": list}));
    }
    edit(s, |cx| {
        let sh = cx.sheet_mut(sheet)?;
        // The count is taken again after each step: a delete shortens the list.
        if let Some(i) = u32_param(p, "delete").map(|v| v as usize)
            && i < sh.cond_formats.len()
        {
            sh.cond_formats.remove(i);
        }
        if let Some(i) = u32_param(p, "moveUp").map(|v| v as usize)
            && i > 0
            && i < sh.cond_formats.len()
        {
            sh.cond_formats.swap(i, i - 1);
        }
        if let Some(i) = u32_param(p, "moveDown").map(|v| v as usize)
            && i + 1 < sh.cond_formats.len()
        {
            sh.cond_formats.swap(i, i + 1);
        }
        for (k, cf) in sh.cond_formats.iter_mut().enumerate() {
            cf.priority = k as u32 + 1;
        }
        Ok(Json::Null)
    })
}

fn insert_icon(s: &mut Session, p: &Json) -> Result<Json> {
    // WHIQ (item 26, C33): the icon is named (a missing name was a check mark) and its size is 8 to 1,000 points (it was clamped).
    // AGREED LIMIT (owner, 2026-11-28): 48 points when `size` is not given; 8 to 1,000 — why: item 26 rules 4 and 6 — arbitrary by agreement.
    let name = str_param(p, "name").ok_or_else(|| bad("insert.icon", "`name` names the icon to insert"))?.to_string();
    let size = match f64_param(p, "size") {
        None => 48.0,
        Some(v) if v.is_finite() && (8.0..=1000.0).contains(&v) => v as f32,
        Some(v) => return Err(bad("insert.icon", format!("`size` is a size in points from 8 to 1,000 (got {v})"))),
    };
    let d = s.doc()?;
    let id = d.wb.next_object_id();
    let at = cell_param(s, p, "at")?.unwrap_or(d.selection.active);
    let color = super::format::color_param(any_param(p, "color")).unwrap_or(Color::Theme(1, 0));
    let shape = Shape {
        id,
        kind: ShapeKind::Icon,
        anchor: Anchor { cell: at, dx: 4.0, dy: 4.0, width: size, height: size, mode: anchor_mode_param(p).unwrap_or_default() },
        fill: color,
        line: Color::Auto,
        text: name,
        format: Default::default(),
    };
    let sheet = d.wb.active_sheet;
    edit(s, |cx| {
        cx.sheet_mut(sheet)?.shapes.push(shape);
        Ok(json!({"shape": id}))
    })
}

/// WHIQ (item 26, B16): a table style is one of Excel's built-in ones (TableStyleLight1-21, TableStyleMedium1-28, TableStyleDark1-11;
/// GridCraft keeps no custom table styles); another name is refused (it was stored as given, and the table drawn unstyled).
// AGREED LIMIT (owner, 2026-11-28): TableStyleMedium2 when `style` is not given — Excel's default — why: item 26 rule 4, "Defaults -
// agreed" — arbitrary by agreement.
fn table_style_named(p: &Json) -> Result<String> {
    let Some(name) = str_param(p, "style") else { return Ok("TableStyleMedium2".into()) };
    let builtin = [("TableStyleLight", 21u32), ("TableStyleMedium", 28), ("TableStyleDark", 11)]
        .iter()
        .any(|(stem, n)| name.strip_prefix(stem).and_then(|k| k.parse::<u32>().ok()).is_some_and(|k| (1..=*n).contains(&k)));
    if builtin || name.eq_ignore_ascii_case("none") {
        return Ok(name.to_string());
    }
    Err(bad("insert.table", format!("unknown table style `{name}`: Excel's are TableStyleLight1-21, TableStyleMedium1-28, TableStyleDark1-11")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manage_rules_delete_then_move() {
        let mut s = Session::new();
        s.new_workbook();
        for v in ["1", "2"] {
            let rule = json!({"type": "cellIs", "operator": "greaterThan", "value": v, "preset": "lightRedFill"});
            s.execute("home.conditionalFormat", json!({"range": "A1:A3", "rule": rule})).unwrap();
        }
        // Deleting first left two rules' worth of indices for the move: it panicked.
        s.execute("home.manageRules", json!({"delete": 0, "moveUp": 1})).unwrap();
        s.execute("home.manageRules", json!({"delete": 0, "moveDown": 0})).unwrap();
        let rules = s.execute("home.manageRules", json!({})).unwrap();
        assert_eq!(rules["rules"].as_array().map(Vec::len), Some(0));
    }
}
