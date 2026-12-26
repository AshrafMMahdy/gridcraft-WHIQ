//! WHIQ (point 157): the XML way out. No set of commands covers the whole file format; these two read an element
//! or a part of the workbook as GridCraft saves it (.xlsx) and write it back, all or nothing, checked as Excel reads
//! it (the shared ooxml-check: well-formed, the schemas, Markup Compatibility, nothing that loads or runs by
//! itself — macros, external links, data connections, web functions in formulas — and references), then read back
//! by GridCraft, which must keep everything written. One undo step, through the same commit as every edit (sheet
//! protection and the structure lock hold, and the workbook is recalculated).

use gridcraft_core::{CellRef, RangeRef};
use ooxml_check::{Kind, Package, Write};
use serde_json::{Value as Json, json};

use super::*;
use crate::{Result, Session};

const X: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "xml.read",
            "Read XML",
            [],
            None,
            "{targets?: [target]} — no targets: the file's parts. A target is {part, path?} (a part, or one element by its path from the part's root, e.g. /x:worksheet/x:sheetData/x:row[2]) or {sheet?} (the sheet's part; the active sheet when not named) | {cell: \"B2\", sheet?} | {row: n (from 1, as Excel numbers them), sheet?} | {range: \"A1:C3\", sheet?} (each cell the file holds) | {table: name} | {chart: n (from 0), sheet?} | {part: \"styles\"|\"workbook\"|\"sharedStrings\"|\"theme\"} | {selection: true}. Answers each target's part, path, revision and XML as GridCraft saves it; xml.write takes them back",
            has_doc,
            read
        ),
        cmd!(
            "xml.write",
            "Write XML",
            [],
            None,
            "{targets: [{…a target as for xml.read, revision (from xml.read), xml (the new element or part; \"\" deletes an element)}]} — for what no command does; a command first. All or nothing: refused with every reason, nothing changed, when the XML is not well-formed, breaks Excel's schema (element order, attributes, values), adds what loads or runs by itself (macros, controls, embedded objects, external links and data connections, formulas that fetch from the web or another workbook; a click hyperlink is allowed), names a relationship or part that is not there, or is not kept by GridCraft's own save. Sheet protection and the workbook's structure lock hold. One undo step",
            has_doc,
            write
        ),
    ]
}

pub(crate) fn instead(k: Kind) -> Option<String> {
    Some(
        match k {
            Kind::LinkedMedia => "a picture goes into the sheet with insert.picture",
            Kind::ExternalData => {
                "a link to a web page or file is a click hyperlink (insert.link); data from outside is brought in as values (data.fromTextCsv, or paste the values)"
            }
            Kind::Object | Kind::Control | Kind::Code | Kind::ExternalTemplate | Kind::AddIn => {
                "GridCraft has no command for it either: macros, controls, embedded objects and add-ins are not made by GridCraft"
            }
            Kind::Protection => {
                "review.unprotectSheet {password} or review.protectWorkbook {on: false, password} lifts the protection; protect again after the write"
            }
        }
        .to_string(),
    )
}

fn package(s: &Session, cmd: &str) -> Result<Package> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let bytes = crate::io::save_bytes_as(&d.wb, "Book.xlsx", crate::io::FileKind::Xlsx)
        .map_err(|e| EngineError::Other(format!("{cmd}: the workbook could not be saved to read its XML ({e}); nothing was changed")))?;
    Package::from_zip(&bytes).map_err(|e| EngineError::Other(format!("{cmd}: {e} (platform_fault)")))
}

fn workbook_part(pkg: &Package) -> String {
    pkg.targets("", "/officeDocument").first().map(|x| x.1.clone()).unwrap_or_else(|| "xl/workbook.xml".into())
}

/// Each sheet's name and part, in the workbook's order.
fn sheets(pkg: &Package) -> Vec<(String, String)> {
    let wbp = workbook_part(pkg);
    let rels = pkg.rels(&wbp);
    let Some(t) = pkg.text(&wbp) else { return vec![] };
    let Ok(root) = ooxml_check::dom::parse(&t, &[]) else { return vec![] };
    root.elems()
        .filter(|e| e.uri == X && e.local == "sheets")
        .flat_map(|l| l.elems().filter(|e| e.uri == X && e.local == "sheet"))
        .filter_map(|e| {
            let id = e.attr(R, "id")?;
            let r = rels.iter().find(|r| r.id == id && !r.external)?;
            Some((e.attr("", "name").unwrap_or_default().to_string(), Package::resolve(&wbp, &r.target)))
        })
        .collect()
}

fn sheet_part(s: &Session, pkg: &Package, t: &Json, cmd: &str) -> Result<(String, String)> {
    let list = sheets(pkg);
    let name = match t.get("sheet") {
        Some(Json::String(n)) => n.clone(),
        Some(Json::Null) | None => s.active().and_then(|d| d.wb.active()).map(|sh| sh.name.clone()).unwrap_or_default(),
        Some(v) => return Err(bad(cmd, format!("`sheet` is a sheet's name, not {v}"))),
    };
    list.into_iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(&name))
        .ok_or_else(|| bad(cmd, format!("the workbook has no sheet named {name:?}")))
}

fn cell_paths(pkg: &Package, part: &str, range: RangeRef) -> Result<Vec<String>> {
    ooxml_check::find_paths(pkg, part, &|n| {
        n.uri == X && n.local == "c" && n.attr("", "r").and_then(CellRef::parse).is_some_and(|c| range.contains(c))
    })
    .map_err(|e| EngineError::Other(format!("xml: {e} (platform_fault)")))
}

fn resolve(s: &Session, pkg: &Package, t: &Json, cmd: &str) -> Result<Vec<(String, Option<String>)>> {
    let wbp = workbook_part(pkg);
    if let Some(part) = t.get("part").and_then(Json::as_str) {
        let named = match part {
            "styles" => pkg.targets(&wbp, "/styles").first().map(|x| x.1.clone()),
            "workbook" => Some(wbp.clone()),
            "sharedStrings" => pkg.targets(&wbp, "/sharedStrings").first().map(|x| x.1.clone()),
            "theme" => pkg.targets(&wbp, "/theme").first().map(|x| x.1.clone()),
            _ => None,
        };
        if matches!(part, "styles" | "sharedStrings" | "theme") && named.is_none() {
            return Err(bad(cmd, format!("the saved workbook has no {part} part (nothing uses it yet)")));
        }
        let part = named.unwrap_or_else(|| part.trim_start_matches('/').to_string());
        return Ok(vec![(part, t.get("path").and_then(Json::as_str).map(str::to_string))]);
    }
    if t.get("path").is_some() {
        return Err(bad(cmd, "`path` goes with `part` (the part it is a path in)"));
    }
    if let Some(name) = t.get("table").and_then(Json::as_str) {
        for p in &pkg.names {
            if pkg.content_type(p).as_deref() != Some("application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml") {
                continue;
            }
            let Some(x) = pkg.text(p) else { continue };
            let Ok(root) = ooxml_check::dom::parse(&x, &[]) else { continue };
            if root.attr("", "name").is_some_and(|n| n.eq_ignore_ascii_case(name)) || root.attr("", "displayName").is_some_and(|n| n.eq_ignore_ascii_case(name)) {
                return Ok(vec![(p.clone(), None)]);
            }
        }
        return Err(bad(cmd, format!("the workbook has no table named {name:?}")));
    }
    if let Some(cell) = t.get("cell").and_then(Json::as_str) {
        let (_, part) = sheet_part(s, pkg, t, cmd)?;
        let c = CellRef::parse(cell).ok_or_else(|| bad(cmd, format!("`cell` is one cell as A1, not {cell:?}")))?;
        let paths = cell_paths(pkg, &part, RangeRef::new(c, c))?;
        return paths.first().map(|p| vec![(part.clone(), Some(p.clone()))]).ok_or_else(|| {
            bad(cmd, format!("{cell} has no element in the file (it is empty): write its row ({{row: {}}}) to add one, or set it with a command", c.row + 1))
        });
    }
    if let Some(row) = t.get("row") {
        let n = row.as_u64().filter(|n| *n >= 1).ok_or_else(|| bad(cmd, format!("`row` is a row number from 1, not {row}")))?;
        let (_, part) = sheet_part(s, pkg, t, cmd)?;
        let want = n.to_string();
        let paths = ooxml_check::find_paths(pkg, &part, &|e| e.uri == X && e.local == "row" && e.attr("", "r") == Some(want.as_str()))
            .map_err(|e| EngineError::Other(format!("{cmd}: {e} (platform_fault)")))?;
        return paths
            .first()
            .map(|p| vec![(part.clone(), Some(p.clone()))])
            .ok_or_else(|| bad(cmd, format!("row {n} has no element in the file (nothing in it is set): set a cell in it with a command first")));
    }
    if let Some(range) = t.get("range").and_then(Json::as_str) {
        let (_, part) = sheet_part(s, pkg, t, cmd)?;
        let r = RangeRef::parse(range).ok_or_else(|| bad(cmd, format!("`range` is a range as A1:C3, not {range:?}")))?;
        let paths = cell_paths(pkg, &part, r)?;
        if paths.is_empty() {
            return Err(bad(cmd, format!("no cell of {range} has an element in the file (they are empty)")));
        }
        return Ok(paths.into_iter().map(|p| (part.clone(), Some(p))).collect());
    }
    if let Some(i) = t.get("chart") {
        let i = i.as_u64().ok_or_else(|| bad(cmd, format!("`chart` is an index from 0 among the sheet's charts, not {i}")))? as usize;
        let (name, part) = sheet_part(s, pkg, t, cmd)?;
        let charts: Vec<String> = pkg.targets(&part, "/drawing").iter().flat_map(|(_, d)| pkg.targets(d, "/chart")).map(|x| x.1).collect();
        return charts
            .get(i)
            .map(|p| vec![(p.clone(), None)])
            .ok_or_else(|| bad(cmd, format!("there is no chart {i} on {name}: it has {} (from 0)", charts.len())));
    }
    if t.get("selection").and_then(Json::as_bool) == Some(true) {
        let (_, part) = sheet_part(s, pkg, &json!({}), cmd)?;
        let d = s.active().ok_or(EngineError::NoDocument)?;
        let mut out = vec![];
        for r in &d.selection.ranges {
            out.extend(cell_paths(pkg, &part, *r)?.into_iter().map(|p| (part.clone(), Some(p))));
        }
        if out.is_empty() {
            return Err(bad(cmd, "no selected cell has an element in the file (they are empty)"));
        }
        return Ok(out);
    }
    if t.get("sheet").is_some() || t.as_object().is_some_and(|o| o.is_empty()) {
        let (_, part) = sheet_part(s, pkg, t, cmd)?;
        return Ok(vec![(part, None)]);
    }
    Err(bad(cmd, format!("a target is {{part, path?}}, {{sheet}}, {{cell}}, {{row}}, {{range}}, {{table}}, {{chart}} or {{selection: true}}, not {t}")))
}

fn targets_of<'a>(p: &'a Json, cmd: &str) -> Result<&'a [Json]> {
    match p.get("targets") {
        None | Some(Json::Null) => Ok(&[]),
        Some(Json::Array(a)) => Ok(a.as_slice()),
        Some(v) => Err(bad(cmd, format!("`targets` is a list of targets, not {v}"))),
    }
}

fn read(s: &mut Session, p: &Json) -> Result<Json> {
    let pkg = package(s, "xml.read")?;
    let ts = targets_of(p, "xml.read")?;
    if ts.is_empty() {
        let parts: Vec<Json> = ooxml_check::parts(&pkg).into_iter().map(|(n, ct)| json!({"part": n, "contentType": ct})).collect();
        return Ok(json!({"parts": parts}));
    }
    let mut out = vec![];
    for t in ts {
        for (part, path) in resolve(s, &pkg, t, "xml.read")? {
            let r = ooxml_check::read(&pkg, &part, path.as_deref()).map_err(|e| bad("xml.read", e))?;
            out.push(json!({"part": r.part, "path": r.path, "contentType": r.content_type, "revision": r.revision, "xml": r.xml}));
        }
    }
    Ok(json!({"targets": out}))
}

fn write(s: &mut Session, p: &Json) -> Result<Json> {
    const CMD: &str = "xml.write";
    let pkg = package(s, CMD)?;
    let ts = targets_of(p, CMD)?;
    if ts.is_empty() {
        return Err(bad(CMD, "give `targets`: [{…target, revision, xml}] (xml.read gives each target's revision and XML)"));
    }
    let mut writes = vec![];
    for t in ts {
        let xml = t.get("xml").and_then(Json::as_str).ok_or_else(|| bad(CMD, "each target needs `xml`: the new element or part (\"\" deletes an element)"))?;
        let found = resolve(s, &pkg, t, CMD)?;
        let [(part, path)] = <[_; 1]>::try_from(found).map_err(|_| bad(CMD, "a written target names one element or part: write each cell as its own target"))?;
        writes.push(Write { part, path, revision: t.get("revision").and_then(Json::as_str).map(str::to_string), xml: xml.to_string() });
    }
    let opts = ooxml_check::Options { max_depth: gridcraft_xlsx::XML_MAX_DEPTH, instead: &instead };
    let applied = ooxml_check::apply(&pkg, &writes, &opts).map_err(|e| bad(CMD, format!("nothing was changed: {}", e.join("; "))))?;
    let bytes = applied.package.to_zip().map_err(|e| EngineError::Other(format!("{CMD}: {e} (platform_fault)")))?;
    let (mut wb, _) = crate::io::open_bytes("Book.xlsx", &bytes).map_err(|e| {
        EngineError::Other(format!(
            "{CMD}: GridCraft could not read the written workbook back ({e}); nothing was changed — the XML passed Excel's schema, so this is GridCraft's reader (platform_fault)"
        ))
    })?;
    let saved = crate::io::save_bytes_as(&wb, "Book.xlsx", crate::io::FileKind::Xlsx)
        .map_err(|e| EngineError::Other(format!("{CMD}: the written workbook could not be saved again ({e}); nothing was changed (platform_fault)")))?;
    let saved = Package::from_zip(&saved).map_err(|e| EngineError::Other(format!("{CMD}: {e} (platform_fault)")))?;
    if let Err(lost) = ooxml_check::kept(&applied, &saved) {
        return Err(bad(
            CMD,
            format!(
                "nothing was changed: GridCraft would not keep what was written on its next save — {}. GridCraft writes these from its own model: look for a command that sets them (list_commands), or write them where GridCraft keeps XML as written",
                lost.join("; ")
            ),
        ));
    }
    let broken = ooxml_check::resaved(&pkg, &applied, &saved);
    if !broken.is_empty() {
        return Err(EngineError::Other(format!(
            "{CMD}: GridCraft's own save of what was written breaks Excel's schema ({}): a fault of GridCraft's writer (platform_fault); nothing was changed",
            broken.join("; ")
        )));
    }
    let collateral = ooxml_check::differing(&pkg, &saved, &applied.changed);
    if !collateral.is_empty() {
        return Err(EngineError::Other(format!(
            "{CMD}: reading the written workbook back would also change {} (GridCraft's own save and read differ there, platform_fault); nothing was changed",
            collateral.join(", ")
        )));
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    wb.source_dir.clone_from(&d.wb.source_dir);
    let mut notes = applied.notes.clone();
    notes.extend(later_chart_commands(&applied, &wb, CMD)?);
    let written: Vec<Json> = writes.iter().map(|w| json!({"part": w.part, "path": w.path})).collect();
    // through the commit every edit takes: protection and the structure lock are checked, the workbook recalculated
    edit(s, move |cx| {
        cx.wb = wb;
        cx.structural = true;
        Ok(())
    })?;
    // the revisions the parts have now, after the recalculation (a formula's result is part of its cell)
    let now = package(s, CMD)?;
    let revisions: serde_json::Map<String, Json> =
        applied.changed.iter().filter_map(|part| now.data.get(part).map(|b| (part.clone(), Json::String(ooxml_check::revision(b))))).collect();
    let mut out = json!({"written": written, "revisions": revisions});
    if !notes.is_empty() {
        out["notes"] = json!(notes);
    }
    Ok(out)
}

/// The part in `b` that stands where `part` stands in `a`: the same chain of relationships from the package's root
/// (each step by its type and its place among the owner's relationships of that type). A part written from the
/// model takes a new name; its place is the same.
fn counterpart(a: &Package, b: &Package, part: &str) -> Option<String> {
    // each part is walked once: relationships can point back at a part already on the way
    fn chain(a: &Package, owner: &str, part: &str, seen: &mut std::collections::HashSet<String>) -> Option<Vec<(String, usize)>> {
        if !seen.insert(owner.to_string()) {
            return None;
        }
        let rels: Vec<_> = a.rels(owner).into_iter().filter(|r| !r.external).collect();
        for r in &rels {
            let t = Package::resolve(owner, &r.target);
            let nth = rels.iter().filter(|x| x.ty == r.ty).position(|x| x.id == r.id)?;
            if t == part {
                return Some(vec![(r.ty.clone(), nth)]);
            }
            if let Some(mut rest) = chain(a, &t, part, seen) {
                rest.insert(0, (r.ty.clone(), nth));
                return Some(rest);
            }
        }
        None
    }
    let steps = chain(a, "", part, &mut std::collections::HashSet::new())?;
    let mut at = String::new();
    for (ty, nth) in steps {
        let r = b.rels(&at).into_iter().filter(|r| !r.external && r.ty == ty).nth(nth)?;
        at = Package::resolve(&at, &r.target);
    }
    Some(at)
}

/// A chart part written: GridCraft keeps its XML as written while no command changes the chart; a chart command
/// writes the chart again from GridCraft's model. What that model does not hold of the write is said now.
fn later_chart_commands(applied: &ooxml_check::Applied, wb: &gridcraft_model::Workbook, cmd: &str) -> Result<Vec<String>> {
    let charts: Vec<String> = applied.changed.iter().filter(|p| applied.package.content_type(p).is_some_and(|c| c.contains("drawingml.chart"))).cloned().collect();
    if charts.is_empty() {
        return Ok(vec![]);
    }
    // the workbook as a chart command leaves it: every chart written from the model
    let mut regen = wb.clone();
    for sh in regen.sheets.iter_mut() {
        let sh = std::sync::Arc::make_mut(sh);
        if let Some(p) = sh.preserved.as_mut() {
            std::sync::Arc::make_mut(p).charts.clear();
        }
    }
    let bytes = crate::io::save_bytes_as(&regen, "Book.xlsx", crate::io::FileKind::Xlsx)
        .map_err(|e| EngineError::Other(format!("{cmd}: the written workbook could not be saved again ({e}); nothing was changed (platform_fault)")))?;
    let regen = Package::from_zip(&bytes).map_err(|e| EngineError::Other(format!("{cmd}: {e} (platform_fault)")))?;
    let mut view = Package::default();
    let mut landed = vec![];
    for p in &charts {
        let Some(text) = counterpart(&applied.package, &regen, p).and_then(|q| regen.text(&q)) else { continue };
        view.set_text(p, &text);
        landed.extend(
            applied
                .landed
                .iter()
                .filter(|l| matches!(l, ooxml_check::Landed::Part(x) | ooxml_check::Landed::Element { part: x, .. } | ooxml_check::Landed::Deleted { part: x, .. } if x == p))
                .cloned(),
        );
    }
    let only = ooxml_check::Applied { package: applied.package.clone(), landed, changed: charts, notes: vec![] };
    Ok(match ooxml_check::kept(&only, &view) {
        Ok(()) => vec![],
        Err(lost) => vec![format!(
            "the chart keeps this XML while no command changes it; a command that changes the chart (chart.*) writes it again from GridCraft's own model and drops what that model does not hold — {}. Run such commands first, or write this XML again after them",
            lost.join("; ")
        )],
    })
}
