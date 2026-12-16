//! WHIQ parity pass: the round-trip check WordCraft has (`roundtrip_check`), for any Open
//! Packaging Conventions file (.xlsx, .pptx…). It compares a package with the package the app
//! saves from it: the part list (a part saved under another name with identical bytes counts as
//! renamed), every part's relationships (by type and target), the content types, binary parts
//! byte for byte, and every XML part as an inventory of its elements by namespace and local name
//! (anything fewer after the save is a loss). The report has the keys WordCraft's has, so an
//! agent reads one shape in every craft app.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use serde_json::{Value, json};

/// One part of a package: its unpacked size and CRC-32 from the zip's directory (binary parts are
/// compared by these, never inflated), and the bytes of an XML part.
#[derive(PartialEq)]
struct PartInfo {
    size: u64,
    crc: u32,
    xml: Option<Vec<u8>>,
}

/// WHIQ: parts by name (as stored). Binary parts (media, embeddings) are not inflated: the zip
/// directory's size and CRC-32 identify their bytes, so a 600 MB video costs nothing to compare.
/// XML parts are inflated, each within a share of the memory budget (a larger one is an error
/// that says so, never a silent pass).
fn parts<R: Read + std::io::Seek>(r: R) -> Result<BTreeMap<String, PartInfo>, String> {
    let mut z = zip::ZipArchive::new(r).map_err(|e| format!("not a package: {e}"))?;
    // AGREED LIMIT (owner, 2026-11-28): one XML part is inflated within a quarter of the memory budget, at least 96 MB — a larger one is
    // an error that says so — why: item 26 rule 5, "Timers, memory, and safety - agreed" (classified in item 76) — necessary because the
    // part is held whole while it is compared.
    let per_part = (gridcraft_engine::core::memory::budget() / 4).max(96 << 20);
    let mut out = BTreeMap::new();
    for i in 0..z.len() {
        let (name, size, crc) = {
            let f = z.by_index_raw(i).map_err(|e| format!("unreadable part: {e}"))?;
            if f.is_dir() {
                continue;
            }
            (f.name().trim_start_matches('/').to_string(), f.size(), f.crc32())
        };
        let xml = if is_xml(&name) {
            if size > per_part {
                return Err(format!("XML part {name} ({} MB) is larger than this process compares in memory ({} MB)", size >> 20, per_part >> 20));
            }
            let mut f = z.by_index(i).map_err(|e| format!("unreadable part: {e}"))?;
            // (its size as the package states it, at most the share above: read without growing the buffer past it)
            let mut b = Vec::with_capacity(size as usize);
            f.by_ref().take(per_part.saturating_add(1)).read_to_end(&mut b).map_err(|e| format!("{name}: {e}"))?;
            Some(b)
        } else {
            None
        };
        out.insert(name, PartInfo { size, crc, xml });
    }
    Ok(out)
}

fn is_xml(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".xml") || n.ends_with(".rels") || n.ends_with(".vml")
}

/// The part a `_rels/x.rels` part belongs to (`""` for the package's own `_rels/.rels`).
fn rels_source(rels: &str) -> String {
    let (dir, file) = rels.rsplit_once('/').unwrap_or(("", rels));
    let dir = dir.strip_suffix("_rels").unwrap_or(dir).trim_end_matches('/');
    let file = file.strip_suffix(".rels").unwrap_or(file);
    if dir.is_empty() { file.to_string() } else { format!("{dir}/{file}") }
}

/// `target` of a relationship from `source`, as a part name (external targets as they are).
fn resolve(source: &str, target: &str, external: bool) -> String {
    if external {
        return target.to_string();
    }
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut segs: Vec<&str> = source.rsplit_once('/').map(|(d, _)| d.split('/').collect()).unwrap_or_default();
    for s in target.split('/') {
        match s {
            "." | "" => {}
            ".." => {
                segs.pop();
            }
            other => segs.push(other),
        }
    }
    segs.join("/")
}

/// Attributes of each element named `local` in an XML part (namespaces ignored).
fn elements_with_attrs(xml: &[u8], local: &str) -> Vec<BTreeMap<String, String>> {
    let mut r = quick_xml::Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut out = Vec::new();
    loop {
        match r.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e) | quick_xml::events::Event::Empty(e)) if e.local_name().as_ref() == local.as_bytes() => {
                let mut m = BTreeMap::new();
                for a in e.attributes().flatten() {
                    let k = String::from_utf8_lossy(a.key.local_name().as_ref()).into_owned();
                    let raw = String::from_utf8_lossy(&a.value).into_owned();
                    let v = quick_xml::escape::unescape(&raw).map(|v| v.into_owned()).unwrap_or(raw);
                    m.insert(k, v);
                }
                out.push(m);
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// `{namespace}local` → count, for every element of an XML part.
fn inventory(xml: &[u8]) -> BTreeMap<String, usize> {
    let mut r = quick_xml::NsReader::from_reader(xml);
    let mut buf = Vec::new();
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    loop {
        match r.read_resolved_event_into(&mut buf) {
            Ok((ns, ev @ (quick_xml::events::Event::Start(_) | quick_xml::events::Event::Empty(_)))) => {
                let e = match &ev {
                    quick_xml::events::Event::Start(e) | quick_xml::events::Event::Empty(e) => e,
                    _ => continue,
                };
                let uri = match ns {
                    quick_xml::name::ResolveResult::Bound(n) => String::from_utf8_lossy(n.as_ref()).into_owned(),
                    _ => String::new(),
                };
                let key = format!("{{{uri}}}{}", String::from_utf8_lossy(e.local_name().as_ref()));
                *out.entry(key).or_default() += 1;
            }
            Ok((_, quick_xml::events::Event::Eof)) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// [`inventory`] of the elements that are, or are inside, an element named one of `within` (by local name).
fn inventory_within(xml: &[u8], within: &[&str]) -> BTreeMap<String, usize> {
    let mut r = quick_xml::NsReader::from_reader(xml);
    let mut buf = Vec::new();
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    // how deep inside one of `within` (0: outside)
    let mut depth = 0usize;
    loop {
        let ev = r.read_resolved_event_into(&mut buf);
        match ev {
            Ok((ref ns, quick_xml::events::Event::Start(ref e) | quick_xml::events::Event::Empty(ref e))) => {
                let start = matches!(ev, Ok((_, quick_xml::events::Event::Start(_))));
                let opens = depth == 0 && within.iter().any(|w| w.as_bytes() == e.local_name().as_ref());
                if depth > 0 || opens {
                    let uri = match ns {
                        quick_xml::name::ResolveResult::Bound(n) => String::from_utf8_lossy(n.as_ref()).into_owned(),
                        _ => String::new(),
                    };
                    *out.entry(format!("{{{uri}}}{}", String::from_utf8_lossy(e.local_name().as_ref()))).or_default() += 1;
                    if start {
                        depth += 1;
                    }
                }
            }
            Ok((_, quick_xml::events::Event::End(_))) => depth = depth.saturating_sub(1),
            Ok((_, quick_xml::events::Event::Eof)) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// Elements a reader can't see the loss of are left out of the comparison: the package's
/// bookkeeping (relationships and content types are compared on their own).
fn compared_xml(name: &str) -> bool {
    is_xml(name) && !name.ends_with(".rels") && name != "[Content_Types].xml"
}

/// (item 29.8) The containers with nothing in them, by name: empty, with no attribute but a `count` (`<pageSetUpPr/>`,
/// `<numFmts count="0"/>`). An app that leaves those out loses nothing. Only containers whose meaning is in their attributes or
/// children (EMPTY_CONTAINERS): an empty `<b/>` is bold, an empty `<w:br/>` a line break.
fn bare(xml: &[u8], any: bool) -> BTreeMap<String, usize> {
    let key = |ns: &quick_xml::name::ResolveResult, e: &quick_xml::events::BytesStart| {
        let uri = match ns {
            quick_xml::name::ResolveResult::Bound(n) => String::from_utf8_lossy(n.as_ref()).into_owned(),
            _ => String::new(),
        };
        format!("{{{uri}}}{}", String::from_utf8_lossy(e.local_name().as_ref()))
    };
    // empty as written: a container with no attribute but `count`, or a cell with no value and no style (only its address and type)
    let empty_as_written = |e: &quick_xml::events::BytesStart| {
        let l = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
        if let Some((_, defaults)) = AT_DEFAULTS.iter().find(|(el, _)| *el == l) {
            return e.attributes().flatten().all(|a| {
                let v = match a.value.as_ref() {
                    b"true" => "1".to_string(),
                    b"false" => "0".to_string(),
                    v => String::from_utf8_lossy(v).into_owned(),
                };
                defaults.iter().any(|(k, d)| k.as_bytes() == a.key.local_name().as_ref() && *d == v)
            });
        }
        let allowed: &[&[u8]] = if l == "c" {
            &[b"r", b"t"]
        } else if l == "row" {
            // a row with no cells and no height, format or grouping of its own
            &[b"r", b"spans"]
        } else if any || EMPTY_CONTAINERS.contains(&l.as_str()) {
            &[b"count"]
        } else {
            return false;
        };
        e.attributes().flatten().all(|a| allowed.contains(&a.key.local_name().as_ref()))
    };
    let mut r = quick_xml::NsReader::from_reader(xml);
    let mut buf = Vec::new();
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    // open elements: (key, may be empty, holds something)
    let mut stack: Vec<(String, bool, bool)> = Vec::new();
    loop {
        match r.read_resolved_event_into(&mut buf) {
            Ok((ns, quick_xml::events::Event::Start(e))) => {
                let k = key(&ns, &e);
                let may = empty_as_written(&e) && !k.ends_with("}c");
                stack.push((k, may, false));
            }
            Ok((ns, quick_xml::events::Event::Empty(e))) => {
                if empty_as_written(&e) {
                    *out.entry(key(&ns, &e)).or_default() += 1;
                } else if let Some(p) = stack.last_mut() {
                    p.2 = true;
                }
            }
            Ok((_, quick_xml::events::Event::Text(t))) => {
                if !t.iter().all(u8::is_ascii_whitespace)
                    && let Some(p) = stack.last_mut()
                {
                    p.2 = true;
                }
            }
            Ok((_, quick_xml::events::Event::End(_))) => {
                if let Some((k, may, holds)) = stack.pop() {
                    if may && !holds {
                        *out.entry(k).or_default() += 1;
                    } else if let Some(p) = stack.last_mut() {
                        p.2 = true;
                    }
                }
            }
            Ok((_, quick_xml::events::Event::Eof)) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

const EMPTY_CONTAINERS: &[&str] = &["sheetPr", "pageSetUpPr", "numFmts", "dxfs", "tableStyles", "extLst", "cellWatches", "colors", "v"];

/// A worksheet's settings written with only their defaults (ECMA-376 Part 1, 18.3.1: the sheet's properties, its page setup,
/// print options and header and footer, booleans as "0" / "1"): the same as not written. An app that leaves out a `<printOptions
/// gridLines="false" …/>` or an empty `<oddHeader/>` loses nothing.
const AT_DEFAULTS: &[(&str, &[(&str, &str)])] = &[
    (
        "sheetPr",
        &[
            ("filterMode", "0"),
            ("published", "1"),
            ("syncHorizontal", "0"),
            ("syncVertical", "0"),
            ("transitionEvaluation", "0"),
            ("transitionEntry", "0"),
            ("enableFormatConditionsCalculation", "1"),
        ],
    ),
    ("pageSetUpPr", &[("fitToPage", "0"), ("autoPageBreaks", "1")]),
    ("outlinePr", &[("summaryBelow", "1"), ("summaryRight", "1"), ("applyStyles", "0"), ("showOutlineSymbols", "1")]),
    ("printOptions", &[("headings", "0"), ("gridLines", "0"), ("gridLinesSet", "1"), ("horizontalCentered", "0"), ("verticalCentered", "0")]),
    ("headerFooter", &[("differentFirst", "0"), ("differentOddEven", "0"), ("scaleWithDoc", "1"), ("alignWithMargins", "1")]),
    ("oddHeader", &[]),
    ("oddFooter", &[]),
    ("evenHeader", &[]),
    ("evenFooter", &[]),
    ("firstHeader", &[]),
    ("firstFooter", &[]),
];

/// The elements a font, fill or border is made of (merged identical ones lose these too).
const LOOK_PARTS: &[&str] = &[
    "font",
    "name",
    "sz",
    "color",
    "family",
    "scheme",
    "charset",
    "b",
    "i",
    "u",
    "strike",
    "vertAlign",
    "outline",
    "shadow",
    "condense",
    "extend",
    "fill",
    "patternFill",
    "fgColor",
    "bgColor",
    "gradientFill",
    "stop",
    "border",
    "left",
    "right",
    "top",
    "bottom",
    "diagonal",
    "start",
    "end",
    "fonts",
    "fills",
    "borders",
];

/// The distinct fonts (fills, borders, conditional formats) of a styles part, each as its canonical text ([`looks_in_order`]).
fn looks(xml: &[u8], el: &str) -> BTreeSet<String> {
    looks_in_order(xml, el).into_iter().collect()
}

/// Each `el` of a styles part in the part's order (fonts, fills and borders are referred to by their place), as what it shows: its
/// elements by path ("b", "color", "patternFill/fgColor", "bottom/color") with their attributes sorted, Excel's defaults resolved —
/// a font's name, family, scheme, size and colour as the workbook's default font (the first) when it leaves them out or repeats
/// them, a font's charset left out (a hint for old font matching), `val` 1 / true the same as none (`<b val="1"/>` is `<b/>`), a
/// fill with no pattern as none, a border side with nothing in it as none.
fn looks_in_order(xml: &[u8], el: &str) -> Vec<String> {
    type Items = Vec<(String, String)>;
    let mut r = quick_xml::Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut all: Vec<Items> = Vec::new();
    // the element being read: its items and the open path below it
    let mut cur: Option<(Items, Vec<String>)> = None;
    let attrs = |e: &quick_xml::events::BytesStart| {
        let mut v: Vec<String> = e
            .attributes()
            .flatten()
            .filter(|a| !(a.key.local_name().as_ref() == b"val" && matches!(a.value.as_ref(), b"1" | b"true")))
            .map(|a| {
                let k = String::from_utf8_lossy(a.key.local_name().as_ref()).into_owned();
                let mut v = String::from_utf8_lossy(&a.value).into_owned();
                // a colour by its red, green and blue (the alpha byte of an ARGB value is not drawn: "001F4E79" is "FF1F4E79")
                if k == "rgb" && v.len() == 8 {
                    v = v[2..].to_ascii_uppercase();
                }
                format!("{k}={v}")
            })
            .collect();
        v.sort();
        v.join(",")
    };
    loop {
        let ev = r.read_event_into(&mut buf);
        match ev {
            Ok(quick_xml::events::Event::Start(ref e) | quick_xml::events::Event::Empty(ref e)) => {
                let empty = matches!(ev, Ok(quick_xml::events::Event::Empty(_)));
                let l = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match &mut cur {
                    Some((items, path)) => {
                        let full = if path.is_empty() { l.clone() } else { format!("{}/{l}", path.join("/")) };
                        items.push((full, attrs(e)));
                        if !empty {
                            path.push(l);
                        }
                    }
                    None if l == el => {
                        let items = vec![(String::new(), attrs(e))];
                        if empty {
                            all.push(items);
                        } else {
                            cur = Some((items, vec![]));
                        }
                    }
                    None => {}
                }
            }
            Ok(quick_xml::events::Event::End(_)) => {
                if let Some((items, path)) = &mut cur
                    && path.pop().is_none()
                {
                    all.push(std::mem::take(items));
                    cur = None;
                }
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    let first = all.first().cloned().unwrap_or_default();
    let default_of = |p: &str| first.iter().find(|(k, _)| k == p).map(|(_, v)| v.clone());
    all.into_iter()
        .map(|items| {
            let has_child = |p: &str| items.iter().any(|(k, _)| k.starts_with(&format!("{p}/")));
            let mut kept: Vec<String> = items
                .iter()
                .filter(|(k, v)| match el {
                    // a font's charset and family are hints for picking a substitute when the font is missing, not what is drawn
                    "font" => {
                        k != "charset"
                            && k != "family"
                            && !(["name", "family", "scheme", "sz", "color"].contains(&k.as_str()) && default_of(k).as_deref() == Some(v.as_str()))
                    }
                    "fill" => {
                        !(k == "patternFill" && (v.is_empty() || v == "patternType=none") && !has_child(k))
                            && !(k == "patternFill/bgColor" && v == "indexed=64")
                    }
                    "border" => {
                        let side = ["left", "right", "top", "bottom", "diagonal", "start", "end", "vertical", "horizontal"].contains(&k.as_str());
                        // a side's colour "indexed 64" or "auto" is the automatic colour, what a side without a colour draws
                        let automatic = k.ends_with("/color") && (v == "indexed=64" || v == "auto=1" || v == "auto=true");
                        !(side && v.is_empty() && !has_child(k))
                            && !(k.is_empty() && v.split(',').all(|a| a.is_empty() || a.ends_with("=0") || a.ends_with("=false")))
                            && !automatic
                    }
                    _ => true,
                })
                .map(|(k, v)| format!("{k}[{v}]"))
                .collect();
            // a font that left out what the default font has: the default's
            if el == "font" {
                kept.retain(|x| !x.starts_with("["));
            }
            kept.sort();
            kept.join(";")
        })
        .collect()
}

/// Every cell format of a styles part, each resolved to what it shows: its number format's code, its font, fill and border (as
/// [`looks`] writes them), its alignment and protection with Excel's defaults left out. Two styles parts that number and merge
/// them differently but hold the same formats give the same set ([`cell_formats`]); in the part's order here, a cell's `s` the index.
fn cell_format_list(xml: &[u8]) -> Vec<String> {
    let codes: BTreeMap<String, String> =
        elements_with_attrs(xml, "numFmt").into_iter().filter_map(|n| Some((n.get("numFmtId")?.clone(), n.get("formatCode")?.clone()))).collect();
    let (fonts, fills, borders) = (looks_in_order(xml, "font"), looks_in_order(xml, "fill"), looks_in_order(xml, "border"));
    let at = |l: &[String], i: Option<&String>| i.and_then(|i| i.parse::<usize>().ok()).and_then(|i| l.get(i).cloned()).unwrap_or_default();
    let defaults: &[(&str, &str)] = &[
        ("horizontal", "general"),
        ("vertical", "bottom"),
        ("wrapText", "0"),
        ("indent", "0"),
        ("textRotation", "0"),
        ("shrinkToFit", "0"),
        ("readingOrder", "0"),
        ("justifyLastLine", "0"),
        ("relativeIndent", "0"),
        ("locked", "1"),
        ("hidden", "0"),
    ];
    let mut out = Vec::new();
    let mut r = quick_xml::Reader::from_reader(xml);
    let mut buf = Vec::new();
    let (mut in_xfs, mut cur): (bool, Option<String>) = (false, None);
    let attr_map = |e: &quick_xml::events::BytesStart| -> BTreeMap<String, String> {
        e.attributes()
            .flatten()
            .map(|a| (String::from_utf8_lossy(a.key.local_name().as_ref()).into_owned(), String::from_utf8_lossy(&a.value).into_owned()))
            .collect()
    };
    let rest = |m: &BTreeMap<String, String>| -> String {
        // a boolean written "true" or "1" alike
        let b = |v: &str| match v {
            "true" => "1".to_string(),
            "false" => "0".to_string(),
            v => v.to_string(),
        };
        m.iter()
            .map(|(k, v)| (k, b(v)))
            .filter(|(k, v)| !defaults.contains(&(k.as_str(), v.as_str())))
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let xf = |m: &BTreeMap<String, String>| -> String {
        // a number format by its code: a built-in one written by its id ("4") is the custom one with the same code ("#,##0.00")
        let id = m.get("numFmtId").map_or("0", String::as_str);
        let num = codes.get(id).cloned().unwrap_or_else(|| {
            id.parse().ok().and_then(gridcraft_engine::xlsx::builtin_format).map_or_else(|| format!("builtin:{id}"), str::to_string)
        });
        let quote = m.get("quotePrefix").filter(|v| *v == "1" || *v == "true").is_some();
        format!(
            "num={num}|font={}|fill={}|border={}|quote={quote}",
            at(&fonts, m.get("fontId").or(Some(&"0".to_string()))),
            at(&fills, m.get("fillId").or(Some(&"0".to_string()))),
            at(&borders, m.get("borderId").or(Some(&"0".to_string())))
        )
    };
    loop {
        match r.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e)) => match e.local_name().as_ref() {
                b"cellXfs" => in_xfs = true,
                b"xf" if in_xfs => cur = Some(xf(&attr_map(&e))),
                _ => {}
            },
            Ok(quick_xml::events::Event::Empty(e)) => match e.local_name().as_ref() {
                b"xf" if in_xfs => {
                    out.push(xf(&attr_map(&e)));
                }
                l @ (b"alignment" | b"protection") => {
                    if let Some(c) = cur.as_mut() {
                        let extra = rest(&attr_map(&e));
                        if !extra.is_empty() {
                            c.push_str(&format!("|{}={extra}", String::from_utf8_lossy(l)));
                        }
                    }
                }
                _ => {}
            },
            Ok(quick_xml::events::Event::End(e)) => match e.local_name().as_ref() {
                b"cellXfs" => in_xfs = false,
                b"xf" => {
                    if let Some(c) = cur.take() {
                        out.push(c);
                    }
                }
                _ => {}
            },
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn cell_formats(xml: &[u8]) -> BTreeSet<String> {
    cell_format_list(xml).into_iter().collect()
}

/// A worksheet's cells that show nothing: no value, formula or inline text, and a cell format that looks like the default one
/// (index 0, as [`cell_format_list`] resolves them). Leaving one out of the file changes nothing on screen or in print.
fn blank_plain_cells(xml: &[u8], formats: &[String]) -> usize {
    let plain = |s: Option<usize>| formats.get(s.unwrap_or(0)) == formats.first();
    let style = |e: &quick_xml::events::BytesStart| {
        e.attributes().flatten().find(|a| a.key.local_name().as_ref() == b"s").and_then(|a| String::from_utf8_lossy(&a.value).parse().ok())
    };
    let (mut r, mut buf, mut n) = (quick_xml::Reader::from_reader(xml), Vec::new(), 0);
    // the open cell: its format and whether it holds anything
    let mut cur: Option<(Option<usize>, bool)> = None;
    loop {
        match r.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e)) => match e.local_name().as_ref() {
                b"c" => cur = Some((style(&e), false)),
                b"v" | b"f" | b"is" => {
                    if let Some(c) = cur.as_mut() {
                        c.1 = true;
                    }
                }
                _ => {}
            },
            Ok(quick_xml::events::Event::Empty(e)) => match e.local_name().as_ref() {
                b"c" => n += usize::from(plain(style(&e))),
                b"v" | b"f" | b"is" => {
                    if let Some(c) = cur.as_mut() {
                        c.1 = true;
                    }
                }
                _ => {}
            },
            Ok(quick_xml::events::Event::End(e)) if e.local_name().as_ref() == b"c" => {
                if let Some((s, false)) = cur.take() {
                    n += usize::from(plain(s));
                }
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    n
}

/// What a styles part's cell formats are made of (a part that keeps every format but merges or renumbers them loses these too).
const FORMAT_PARTS: &[&str] = &["xf", "cellXfs", "alignment", "protection", "numFmt", "numFmts", "charset"];

/// Bookkeeping of the app that saved the file, in the workbook part: Excel's folder the file was last saved in (`x15ac:absPath`,
/// and the markup-compatibility wrapper Excel puts around it), Excel's pointer to the file's revision in OneDrive or SharePoint
/// (`xr:revisionPtr`), LibreOffice's own calculation settings.
/// (item 29.8, blind review M1) The elements of docProps/app.xml the saving app writes for itself, anew on every save (its name and
/// version, the list of sheet titles and their headings, counts and flags). The others are the user's (Manager, Company,
/// HyperlinkBase…) and are compared: a save that drops them says so.
const APP_PROPS_OWN: &[&str] = &[
    "Application", "AppVersion", "DocSecurity", "ScaleCrop", "HeadingPairs", "TitlesOfParts", "LinksUpToDate", "SharedDoc",
    "HyperlinksChanged", "HLinks", "TotalTime", "Template", "vector", "variant", "lpstr", "lpwstr", "i4",
];

const APP_BOOKKEEPING: &[&str] = &[
    "http://schemas.microsoft.com/office/spreadsheetml/2010/11/ac",
    "http://schemas.openxmlformats.org/markup-compatibility/2006",
    "http://schemas.microsoft.com/office/spreadsheetml/2014/revision",
    "http://schemas.libreoffice.org/",
];

/// The spreadsheet's main namespace.
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// The `ext` elements of a part whose every element inside is in an [`APP_BOOKKEEPING`] namespace.
fn bookkeeping_exts(xml: &[u8]) -> usize {
    let mut r = quick_xml::NsReader::from_reader(xml);
    let (mut buf, mut n) = (Vec::new(), 0);
    // inside an ext: (depth below it, only bookkeeping so far)
    let mut cur: Option<(usize, bool)> = None;
    loop {
        let ev = r.read_resolved_event_into(&mut buf);
        match ev {
            Ok((ref ns, quick_xml::events::Event::Start(ref e) | quick_xml::events::Event::Empty(ref e))) => {
                let start = matches!(ev, Ok((_, quick_xml::events::Event::Start(_))));
                let uri = match ns {
                    quick_xml::name::ResolveResult::Bound(u) => String::from_utf8_lossy(u.as_ref()).into_owned(),
                    _ => String::new(),
                };
                match &mut cur {
                    Some((d, only)) => {
                        *only &= APP_BOOKKEEPING.iter().any(|b| uri.starts_with(b));
                        if start {
                            *d += 1;
                        }
                    }
                    None if e.local_name().as_ref() == b"ext" && uri == MAIN && start => cur = Some((0, true)),
                    None => {}
                }
            }
            Ok((_, quick_xml::events::Event::End(_))) => {
                if let Some((d, only)) = &mut cur {
                    if *d == 0 {
                        n += usize::from(*only);
                        cur = None;
                    } else {
                        *d -= 1;
                    }
                }
            }
            Ok((_, quick_xml::events::Event::Eof)) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    n
}

/// A worksheet's strings: (inline ones — an `<is>` each; a cell marked inline with no text is blank —, cells from the shared-strings
/// table).
fn string_cells(xml: &[u8]) -> (usize, usize) {
    (count_elements(xml, "is", None), count_elements(xml, "c", Some(("t", "s"))))
}

/// How many elements named `local` (namespaces ignored) an XML part holds — those with attribute `attr` equal to the value, when
/// given — counted as read (item 29.8, blind review H2: a list of every cell's attributes, to count the string cells of a
/// 200,000-row sheet, took about 600 MB).
fn count_elements(xml: &[u8], local: &str, attr: Option<(&str, &str)>) -> usize {
    let (mut r, mut buf, mut n) = (quick_xml::Reader::from_reader(xml), Vec::new(), 0);
    loop {
        match r.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e) | quick_xml::events::Event::Empty(e)) if e.local_name().as_ref() == local.as_bytes() => {
                let hit = attr.is_none_or(|(k, v)| {
                    e.attributes().flatten().any(|a| a.key.local_name().as_ref() == k.as_bytes() && a.value.as_ref() == v.as_bytes())
                });
                n += usize::from(hit);
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    n
}

/// Elements of an inline string (`<c t="inlineStr"><is>…`) in a worksheet: moved to the shared-strings table, not lost, when the
/// table gained at least as many strings as the sheets lost.
const INLINE_STRING: &[&str] = &[
    "is",
    "t",
    "r",
    "rPr",
    "rFont",
    "b",
    "i",
    "strike",
    "u",
    "vertAlign",
    "sz",
    "family",
    "charset",
    "scheme",
    "outline",
    "shadow",
    "condense",
    "extend",
];

fn local(key: &str) -> &str {
    key.rsplit_once('}').map_or(key, |(_, l)| l)
}

/// A worksheet's columns, one by one: (width in pixels, the other attributes), as they show. Ranges merged or split on save are the
/// same columns; a width by the pixels Excel draws it at (a stored 38.6328125 and 38.57421875 are both 270 pixels: Excel and
/// GridCraft store a width as the pixels it snaps to); a column's format by its look (`formats`, [`cell_format_list`]), one that
/// looks like the default one the same as none; `customWidth` left out (it records that someone set the width, the width is
/// compared). A column with nothing of its own — the sheet's default width (or none written), not hidden, not grouped, the
/// default look — is left out.
fn columns(xml: &[u8], formats: &[String]) -> BTreeMap<u32, (i64, Vec<(String, String)>)> {
    let mut out = BTreeMap::new();
    // the sheet's default width in pixels: its `defaultColWidth`, else its `baseColWidth` (8 characters when not written) with the
    // padding and gridline, rounded up to a multiple of 8 pixels (ECMA-376 Part 1, 18.3.1.81)
    let pr = elements_with_attrs(xml, "sheetFormatPr").into_iter().next().unwrap_or_default();
    let default_px = match (pr.get("defaultColWidth").and_then(|w| w.parse::<f64>().ok()), pr.get("baseColWidth").and_then(|w| w.parse::<f64>().ok()))
    {
        (Some(w), _) => gridcraft_engine::xlsx::col_width_to_px(w) as i64,
        (None, b) => (((b.unwrap_or(8.0) * 7.0 + 5.0) / 8.0).ceil() * 8.0) as i64,
    };
    for c in elements_with_attrs(xml, "col") {
        let (Some(lo), Some(hi)) = (c.get("min").and_then(|v| v.parse::<u32>().ok()), c.get("max").and_then(|v| v.parse::<u32>().ok())) else {
            continue;
        };
        let width = c.get("width").and_then(|w| w.parse::<f64>().ok()).map_or(-1, |w| gridcraft_engine::xlsx::col_width_to_px(w) as i64);
        let on = |k: &str| c.get(k).is_some_and(|v| v == "1" || v == "true");
        let mut rest: Vec<(String, String)> = Vec::new();
        if on("hidden") {
            rest.push(("hidden".into(), "1".into()));
        }
        if on("collapsed") {
            rest.push(("collapsed".into(), "1".into()));
        }
        if let Some(o) = c.get("outlineLevel").filter(|o| *o != "0") {
            rest.push(("outlineLevel".into(), o.clone()));
        }
        if let Some(look) = c.get("style").and_then(|s| s.parse::<usize>().ok()).and_then(|s| formats.get(s)).filter(|f| Some(*f) != formats.first())
        {
            rest.push(("style".into(), look.clone()));
        }
        if rest.is_empty() && (width == default_px || width < 0) {
            continue;
        }
        // (16,384 columns at most in a sheet)
        for i in lo..=hi.min(16_384) {
            out.insert(i, (width, rest.clone()));
        }
    }
    out
}

/// The defined names a reader sees: Excel's hidden `_xlnm._FilterDatabase` (it rebuilds them from the sheet's AutoFilter) left out.
fn named(xml: &[u8]) -> usize {
    elements_with_attrs(xml, "definedName").iter().filter(|d| !d.get("name").is_some_and(|n| n.starts_with("_xlnm._FilterDatabase"))).count()
}

/// Compare a package with the one saved from it. `Err` when either is not a package.
#[cfg(test)]
pub fn compare(before: &[u8], after: &[u8]) -> Result<Value, String> {
    compare_readers(std::io::Cursor::new(before), std::io::Cursor::new(after))
}

/// WHIQ: [`compare`] on open files (neither package is read whole into memory).
pub fn compare_readers<A: Read + std::io::Seek, B: Read + std::io::Seek>(before: A, after: B) -> Result<Value, String> {
    let a = parts(before)?;
    let b = parts(after)?;
    let lower = |m: &BTreeMap<String, PartInfo>| -> BTreeMap<String, String> { m.keys().map(|k| (k.to_ascii_lowercase(), k.clone())).collect() };
    let (la, lb) = (lower(&a), lower(&b));
    let mut missing: Vec<String> = la.iter().filter(|(k, _)| !lb.contains_key(*k)).map(|(_, v)| v.clone()).collect();
    let mut added: Vec<String> = lb.iter().filter(|(k, _)| !la.contains_key(*k)).map(|(_, v)| v.clone()).collect();
    // A part saved under another name with the same bytes (media renumbered) is renamed, not lost.
    let mut renamed: Vec<(String, String)> = Vec::new();
    missing.retain(|m| {
        let Some(bytes) = a.get(m) else { return true };
        match added.iter().position(|n| b.get(n) == Some(bytes)) {
            Some(i) => {
                renamed.push((m.clone(), added.remove(i)));
                false
            }
            None => true,
        }
    });
    // (item 29.8) a part saved under another name with other bytes (an app's own naming, `xl/comments/comment1.xml` written as
    // `xl/comments1.xml`) is the part the same source points to with the same kind of relationship: renamed, and compared as one
    {
        let plain = |m: &BTreeMap<String, PartInfo>| -> Vec<(String, String, String)> {
            let mut out = vec![];
            for (name, info) in m {
                let Some(bytes) = info.xml.as_deref() else { continue };
                if !name.to_ascii_lowercase().ends_with(".rels") {
                    continue;
                }
                let source = rels_source(name).to_ascii_lowercase();
                for r in elements_with_attrs(bytes, "Relationship") {
                    if r.get("TargetMode").is_some_and(|t| t.eq_ignore_ascii_case("External")) {
                        continue;
                    }
                    let target = resolve(&source, r.get("Target").map(String::as_str).unwrap_or(""), false).to_ascii_lowercase();
                    let kind = r.get("Type").map(|t| t.rsplit('/').next().unwrap_or(t).to_string()).unwrap_or_default();
                    out.push((source.clone(), kind, target));
                }
            }
            out
        };
        let (ra, rb) = (plain(&a), plain(&b));
        let renamed_from: BTreeMap<String, String> = renamed.iter().map(|(x, y)| (x.to_ascii_lowercase(), y.to_ascii_lowercase())).collect();
        for (src, kind, target) in &ra {
            let Some(mi) = missing.iter().position(|m| m.eq_ignore_ascii_case(target)) else { continue };
            let src_after = renamed_from.get(src).cloned().unwrap_or_else(|| src.clone());
            if let Some(ai) = added.iter().position(|ad| rb.iter().any(|(s2, k2, t2)| *s2 == src_after && k2 == kind && t2.eq_ignore_ascii_case(ad)))
            {
                renamed.push((missing.remove(mi), added.remove(ai)));
            }
        }
    }
    let rename: BTreeMap<String, String> = renamed.iter().map(|(x, y)| (x.to_ascii_lowercase(), y.to_ascii_lowercase())).collect();
    let after_name = |n: &str| -> String {
        let l = n.to_ascii_lowercase();
        rename.get(&l).cloned().unwrap_or(l)
    };
    // Binary parts byte for byte.
    let mut changed_binary = Vec::new();
    for (k, name) in &la {
        if is_xml(name) {
            continue;
        }
        if let Some(other) = lb.get(k)
            && a.get(name) != b.get(other)
        {
            changed_binary.push(name.clone());
        }
    }
    // Relationships: (source, type, target) before that are not there after.
    let rels_of = |m: &BTreeMap<String, PartInfo>, map: &dyn Fn(&str) -> String| -> BTreeSet<(String, String, String)> {
        let mut out = BTreeSet::new();
        for (name, info) in m {
            let Some(bytes) = info.xml.as_deref() else { continue };
            if !name.to_ascii_lowercase().ends_with(".rels") {
                continue;
            }
            let source = rels_source(name);
            for r in elements_with_attrs(bytes, "Relationship") {
                let external = r.get("TargetMode").is_some_and(|t| t.eq_ignore_ascii_case("External"));
                let target = resolve(&source, r.get("Target").map(String::as_str).unwrap_or(""), external);
                let target = if external { target } else { map(&target) };
                let kind = r.get("Type").map(|t| t.rsplit('/').next().unwrap_or(t).to_string()).unwrap_or_default();
                out.insert((map(&source), kind, target));
            }
        }
        out
    };
    let ra = rels_of(&a, &after_name);
    let rb = rels_of(&b, &|n: &str| n.to_ascii_lowercase());
    let missing_rels: Vec<String> = ra.difference(&rb).map(|(s, t, x)| format!("{s} -> {x} ({t})")).collect();
    // Content types of parts kept.
    let types = |m: &BTreeMap<String, PartInfo>| -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let ct = m.get("[Content_Types].xml").and_then(|p| p.xml.as_deref()).unwrap_or(&[]);
        let defaults = elements_with_attrs(ct, "Default")
            .into_iter()
            .filter_map(|d| Some((d.get("Extension")?.to_ascii_lowercase(), d.get("ContentType")?.clone())))
            .collect();
        let overrides = elements_with_attrs(ct, "Override")
            .into_iter()
            .filter_map(|d| Some((d.get("PartName")?.trim_start_matches('/').to_ascii_lowercase(), d.get("ContentType")?.clone())))
            .collect();
        (defaults, overrides)
    };
    let (da, oa) = types(&a);
    let (db, ob) = types(&b);
    let type_of = |d: &BTreeMap<String, String>, o: &BTreeMap<String, String>, n: &str| -> Option<String> {
        o.get(n).cloned().or_else(|| n.rsplit_once('.').and_then(|(_, e)| d.get(e).cloned()))
    };
    let mut changed_types = Vec::new();
    for k in la.keys() {
        let k2 = after_name(k);
        if !lb.contains_key(&k2) || k.ends_with(".rels") || k == "[content_types].xml" {
            continue;
        }
        if let (Some(x), Some(y)) = (type_of(&da, &oa, k), type_of(&db, &ob, &k2))
            && x != y
        {
            changed_types.push(format!("{} ({x} -> {y})", la.get(k).cloned().unwrap_or_default()));
        }
    }
    let mut benign: Vec<String> = Vec::new();
    let formats_of = |l: &BTreeMap<String, String>, m: &BTreeMap<String, PartInfo>| {
        cell_format_list(l.get("xl/styles.xml").and_then(|n| m.get(n)).and_then(|p| p.xml.as_deref()).unwrap_or(&[]))
    };
    let (formats_before, formats_after) = (formats_of(&la, &a), formats_of(&lb, &b));
    // every pivot cache of the saved file is refreshed when Excel opens it (`refreshOnLoad`): Excel lays each PivotTable out again
    let caches: Vec<&PartInfo> =
        b.iter().filter(|(n, _)| n.to_ascii_lowercase().contains("pivotcachedefinition") && compared_xml(n)).map(|(_, p)| p).collect();
    let relaid_on_open = !caches.is_empty()
        && caches.iter().all(|p| {
            elements_with_attrs(p.xml.as_deref().unwrap_or(&[]), "pivotCacheDefinition")
                .first()
                .and_then(|d| d.get("refreshOnLoad"))
                .is_some_and(|v| v == "1" || v == "true")
        });
    // XML parts: an element inventory each.
    let mut stories = Vec::new();
    for (k, name) in &la {
        if !compared_xml(name) {
            continue;
        }
        let Some(other) = lb.get(&after_name(k)) else { continue };
        let (Some(x), Some(y)) = (a.get(name).and_then(|p| p.xml.as_deref()), b.get(other).and_then(|p| p.xml.as_deref())) else { continue };
        let (ix, iy) = (inventory(x), inventory(y));
        let sheet = k.starts_with("xl/worksheets/");
        let same_columns = sheet && columns(x, &formats_before) == columns(y, &formats_after);
        // inline strings written as shared ones: the sheet's string cells kept, only stored in the shared-strings table
        let ((in_x, sh_x), (in_y, sh_y)) = if sheet { (string_cells(x), string_cells(y)) } else { ((0, 0), (0, 0)) };
        let strings_moved = sheet && in_x > in_y && sh_y.saturating_sub(sh_x) >= in_x - in_y;
        if strings_moved {
            benign.push(format!("{name}: {} inline strings stored in the shared-strings table", in_x - in_y));
        }
        let empty = bare(x, k.starts_with("docprops/"));
        // a PivotTable's laid-out rows and columns (its rowItems and colItems), which Excel lays out again on open
        let laid_out =
            if relaid_on_open && k.starts_with("xl/pivottables/") { inventory_within(x, &["rowItems", "colItems"]) } else { BTreeMap::new() };
        let styles = k == "xl/styles.xml";
        // identical fonts, fills and borders merged into one: every look before is still there
        let same_looks = styles && ["font", "fill", "border"].iter().all(|el| looks(x, el).is_subset(&looks(y, el)));
        // every cell format there before is there after, however numbered or merged
        // (and the conditional formats' own looks, which no cell format refers to)
        let same_formats = styles && cell_formats(x).is_subset(&cell_formats(y)) && looks(x, "dxf").is_subset(&looks(y, "dxf"));
        let no_slicers = !la.keys().chain(lb.keys()).any(|n| n.contains("slicer") || n.contains("timeline"));
        let same_names = k == "xl/workbook.xml" && named(y) >= named(x);
        let losses: Vec<String> = ix
            .iter()
            .filter_map(|(el, n)| {
                let m = iy.get(el).copied().unwrap_or(0);
                if m >= *n {
                    return None;
                }
                let l = local(el);
                if strings_moved && INLINE_STRING.contains(&l) {
                    return None;
                }
                if (same_looks || same_formats) && LOOK_PARTS.contains(&l) {
                    benign.push(format!("{name}: {} identical {l} merged", n - m));
                    return None;
                }
                if same_formats && FORMAT_PARTS.contains(&l) {
                    benign.push(format!("{name}: {} {l} rewritten, every cell format kept", n - m));
                    return None;
                }
                if k == "docprops/app.xml" && APP_PROPS_OWN.contains(&l) {
                    benign.push(format!("{name}: the saving app's own record ({l}) written anew"));
                    return None;
                }
                if k == "xl/workbook.xml" && APP_BOOKKEEPING.iter().any(|ns| el.starts_with(&format!("{{{ns}"))) {
                    benign.push(format!("{name}: the saving app's own bookkeeping ({l}) left out"));
                    return None;
                }
                // the default slicer and timeline styles of a workbook with no slicer or timeline
                if styles && no_slicers && matches!(l, "slicerStyles" | "timelineStyles" | "ext" | "extLst") {
                    benign.push(format!("{name}: the default {l} of a workbook with no slicers or timelines left out"));
                    return None;
                }
                // only elements with nothing in them gone (their number before less the empty ones is still there)
                if m >= n - empty.get(el).copied().unwrap_or(0).min(*n) {
                    benign.push(format!("{name}: {} empty {l} left out", n - m));
                    return None;
                }
                // cells that showed nothing (no value, the default look)
                if sheet && l == "c" && *n - m <= blank_plain_cells(x, &formats_before) {
                    benign.push(format!("{name}: {} empty cells with the default look left out", n - m));
                    return None;
                }
                if laid_out.get(el).is_some_and(|l| *n - m <= *l) {
                    benign.push(format!(
                        "{name}: the PivotTable's laid-out rows and columns ({l}) left out: Excel lays the report out again when it opens the file"
                    ));
                    return None;
                }
                // which cells were selected when the file was last closed, in each pane of a frozen or split sheet (the active cell
                // of the active pane is kept)
                if sheet && l == "selection" {
                    benign.push(format!("{name}: the selection of {} pane(s) left out (the active cell is kept)", n - m));
                    return None;
                }
                // an extension holding only the saving app's bookkeeping (LibreOffice's calculation settings)
                if k == "xl/workbook.xml"
                    && matches!(l, "ext" | "extLst")
                    && (if l == "ext" {
                        *n - m <= bookkeeping_exts(x)
                    } else {
                        bookkeeping_exts(x) == ix.get(&format!("{{{MAIN}}}ext")).copied().unwrap_or(0)
                    })
                {
                    benign.push(format!("{name}: an extension with only the saving app's bookkeeping ({l}) left out"));
                    return None;
                }
                if same_columns && l == "col" {
                    benign.push(format!("{name}: column ranges merged or split ({n} -> {m}), the same widths"));
                    return None;
                }
                if same_names && matches!(l, "definedName" | "definedNames") {
                    benign.push(format!("{name}: Excel's hidden _xlnm._FilterDatabase names left out (Excel rebuilds them from the AutoFilter)"));
                    return None;
                }
                Some(format!("{el} {n}->{m}"))
            })
            .collect();
        stories.push(json!({"part": name, "identical": x == y, "losses": losses, "textChanges": 0, "firstDifference": null}));
    }
    // (item 29.8) Excel's calculation chain is its own cache of the order it last calculated in: it rebuilds it, and apps leave it out
    let calc = |n: &str| n.to_ascii_lowercase().ends_with("calcchain.xml");
    if missing.iter().any(|m| calc(m)) {
        benign.push("Excel's calculation chain (xl/calcChain.xml) left out: Excel rebuilds it".into());
    }
    missing.retain(|m| !calc(m));
    let missing_rels: Vec<String> = missing_rels.into_iter().filter(|r| !r.to_ascii_lowercase().contains("calcchain")).collect();
    let mut problems: Vec<String> = Vec::new();
    problems.extend(missing.iter().map(|p| format!("missing part {p}")));
    problems.extend(changed_binary.iter().map(|p| format!("binary part changed {p}")));
    problems.extend(missing_rels.iter().map(|r| format!("missing relationship {r}")));
    problems.extend(changed_types.iter().map(|t| format!("content type changed {t}")));
    for s in &stories {
        for l in s["losses"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            problems.push(format!("{}: lost {l}", s["part"].as_str().unwrap_or("")));
        }
    }
    Ok(json!({
        "lossless": problems.is_empty(),
        "missingParts": missing,
        "addedParts": added,
        "changedBinaryParts": changed_binary,
        "missingRelationships": missing_rels,
        "changedContentTypes": changed_types,
        "renamed_parts": renamed.iter().map(|(x, y)| json!([x, y])).collect::<Vec<_>>(),
        "stories": stories,
        "problems": problems,
        "benign": benign,
    }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn package(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, b) in parts {
            w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut w, b).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn the_diff_reports_parts_relationships_and_elements() {
        let ct: &[u8] = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#;
        let rels: &[u8] = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://x/officeDocument" Target="doc/main.xml"/><Relationship Id="rId2" Type="http://x/thumb" Target="doc/pic.png"/></Relationships>"#;
        let main: &[u8] = br#"<m:root xmlns:m="urn:m"><m:a/><m:a/><m:b/></m:root>"#;
        let before =
            package(&[("[Content_Types].xml", ct), ("_rels/.rels", rels), ("doc/main.xml", main), ("doc/pic.png", b"PNG1"), ("doc/extra.bin", b"x")]);
        // Same content, other prefix and a renamed picture: lossless.
        let main2: &[u8] = br#"<root xmlns="urn:m"><a/><a/><b/></root>"#;
        let rels2: &[u8] = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://x/officeDocument" Target="/doc/main.xml"/><Relationship Id="rId9" Type="http://x/thumb" Target="doc/image1.png"/></Relationships>"#;
        let same = package(&[
            ("[Content_Types].xml", ct),
            ("_rels/.rels", rels2),
            ("doc/main.xml", main2),
            ("doc/image1.png", b"PNG1"),
            ("doc/extra.bin", b"x"),
        ]);
        let r = compare(&before, &same).unwrap();
        assert_eq!(r["lossless"], true, "{r}");
        assert_eq!(r["renamed_parts"][0][0], "doc/pic.png");
        // A lost element, a lost part and a changed binary part.
        let main3: &[u8] = br#"<root xmlns="urn:m"><a/><b/></root>"#;
        let lossy = package(&[("[Content_Types].xml", ct), ("_rels/.rels", rels), ("doc/main.xml", main3), ("doc/pic.png", b"PNG2")]);
        let r = compare(&before, &lossy).unwrap();
        assert_eq!(r["lossless"], false);
        assert_eq!(r["missingParts"], json!(["doc/extra.bin"]));
        assert_eq!(r["changedBinaryParts"], json!(["doc/pic.png"]));
        assert!(r["problems"].to_string().contains("{urn:m}a 2->1"), "{r}");
        assert!(compare(b"not a zip", &lossy).is_err());
    }

    const SHEET_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

    fn book(sheet: &str, styles: &str, workbook: &str, shared: Option<&str>) -> Vec<u8> {
        let ct: &[u8] = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#;
        let wrap = |root: &str, body: &str| format!(r#"<{root} xmlns="{SHEET_NS}">{body}</{root}>"#);
        let (s, st, wb) = (wrap("worksheet", sheet), wrap("styleSheet", styles), wrap("workbook", workbook));
        let ss = shared.map(|x| wrap("sst", x));
        let mut parts: Vec<(&str, &[u8])> = vec![
            ("[Content_Types].xml", ct),
            ("xl/worksheets/sheet1.xml", s.as_bytes()),
            ("xl/styles.xml", st.as_bytes()),
            ("xl/workbook.xml", wb.as_bytes()),
        ];
        if let Some(x) = &ss {
            parts.push(("xl/sharedStrings.xml", x.as_bytes()));
        }
        package(&parts)
    }

    /// (item 29.8, blind review H2) the string cells of a sheet are counted as the part is read, not from a list of every cell
    #[test]
    fn string_cells_are_counted_as_read() {
        let xml = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="inlineStr"><is><t>x</t></is></c><c r="C1"><v>2</v></c><c r="D1" t="s"/></row></sheetData></worksheet>"#;
        assert_eq!(string_cells(xml), (1, 2));
        assert_eq!(count_elements(xml, "c", None), 4);
        assert_eq!(count_elements(xml, "c", None), elements_with_attrs(xml, "c").len());
    }

    // item 29.8: what a save rewrites without losing anything is not a loss; what it loses still is
    /// (item 29.8, blind review M1) docProps/app.xml is compared: the user's properties a save drops (Manager, HyperlinkBase) are
    /// losses; what the saving app writes for itself (its name, version, the sheet titles) is not.
    #[test]
    fn the_app_properties_a_save_drops_are_said() {
        let ct: &[u8] = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#;
        let app = |inner: &str| format!(r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">{inner}</Properties>"#);
        let before = app("<Application>Microsoft Excel</Application><AppVersion>16.0300</AppVersion><TitlesOfParts><vt:vector size=\"2\" baseType=\"lpstr\"><vt:lpstr>A</vt:lpstr><vt:lpstr>B</vt:lpstr></vt:vector></TitlesOfParts><Manager>Ann</Manager><HyperlinkBase>https://x</HyperlinkBase>");
        let own_only = app("<Application>GridCraft</Application>");
        let kept = app("<Application>GridCraft</Application><Manager>Ann</Manager><HyperlinkBase>https://x</HyperlinkBase>");
        let pkg = |a: &str| package(&[("[Content_Types].xml", ct), ("docProps/app.xml", a.as_bytes())]);
        let r = compare(&pkg(&before), &pkg(&own_only)).unwrap();
        let p = r["problems"].to_string();
        assert!(p.contains("Manager") && p.contains("HyperlinkBase") && !p.contains("TitlesOfParts") && !p.contains("AppVersion"), "{r}");
        let r = compare(&pkg(&before), &pkg(&kept)).unwrap();
        assert_eq!(r["lossless"], true, "the app's own record written anew is no loss: {r}");
    }

    #[test]
    fn rewrites_that_lose_nothing_are_not_losses() {
        let sheet = r#"<sheetPr><pageSetUpPr/></sheetPr><cols><col min="1" max="1" width="10.5"/><col min="2" max="2" width="10.5"/></cols><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>a</t></is></c><c r="B1" t="inlineStr"><is><t>a</t></is></c><c r="C1" t="inlineStr"/></row></sheetData>"#;
        let styles = r#"<numFmts count="0"/><fonts count="1"><font><b val="1"/></font></fonts><cellXfs count="1"><xf fontId="0"/></cellXfs>"#;
        let workbook = r#"<definedNames><definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">Sheet1!$A$1:$B$1</definedName><definedName name="Kept">Sheet1!$A$1</definedName></definedNames>"#;
        let before = book(sheet, styles, workbook, None);
        // the strings in the shared table (one entry for both cells), the empty inline cell left out, the columns as one range,
        // the empty containers left out, <b val="1"/> written <b/>, the hidden filter name left out
        let sheet2 = r#"<cols><col min="1" max="2" width="10.50"/></cols><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>0</v></c></row></sheetData>"#;
        let styles2 = r#"<fonts count="1"><font><b/></font></fonts><cellXfs count="1"><xf fontId="0"/></cellXfs>"#;
        let workbook2 = r#"<definedNames><definedName name="Kept">Sheet1!$A$1</definedName></definedNames>"#;
        let after = book(sheet2, styles2, workbook2, Some("<si><t>a</t></si>"));
        let r = compare(&before, &after).unwrap();
        assert_eq!(r["lossless"], true, "{r}");
        assert!(r["benign"].to_string().contains("2 inline strings stored in the shared-strings table"), "{r}");
        // the same file losing things: a string cell gone, a column's width changed, bold gone, a name gone
        let sheet3 = r#"<cols><col min="1" max="2" width="12"/></cols><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData>"#;
        let styles3 = r#"<fonts count="1"><font/></fonts><cellXfs count="1"><xf fontId="0"/></cellXfs>"#;
        let workbook3 = r#"<definedNames/>"#;
        let lossy = book(sheet3, styles3, workbook3, Some("<si><t>a</t></si>"));
        let r = compare(&before, &lossy).unwrap();
        let p = r["problems"].to_string();
        assert_eq!(r["lossless"], false);
        for lost in ["}is 2->0", "}col 2->1", "}b 1->0", "}definedName 2->0"] {
            assert!(p.contains(lost), "{lost} in {p}");
        }
    }

    // item 29.8, from 40 real workbooks: what Excel or LibreOffice writes and GridCraft writes otherwise, the same on screen and in print
    #[test]
    fn what_a_save_writes_otherwise_is_not_a_loss() {
        let styles = r##"<numFmts count="1"><numFmt numFmtId="164" formatCode="#,##0.00"/></numFmts><fonts count="2"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font><font><color rgb="001F4E79"/><name val="Arial"/><family val="0"/><charset val="1"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/></patternFill></fill></fills><borders count="2"><border><left/><right/><top/><bottom/><diagonal/></border><border diagonalUp="false" diagonalDown="false"><left style="thin"><color auto="1"/></left></border></borders><cellXfs count="4"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/><xf numFmtId="164" fontId="1" fillId="0" borderId="1" applyAlignment="1"><alignment wrapText="true"/></xf><xf numFmtId="0" fontId="0" fillId="0" borderId="0" applyAlignment="1"/><xf numFmtId="0" fontId="0" fillId="1" borderId="0"/></cellXfs>"##;
        let sheet = r#"<sheetPr filterMode="false"><pageSetUpPr fitToPage="false"/></sheetPr><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/><selection pane="topLeft" activeCell="A1" sqref="A1"/><selection pane="bottomLeft" activeCell="A2" sqref="A2"/></sheetView></sheetViews><sheetFormatPr defaultRowHeight="15"/><cols><col min="1" max="1" width="38.6328125" customWidth="1" style="2"/><col min="2" max="2" width="9.140625" customWidth="1"/><col min="3" max="16384" width="9.140625" style="2"/></cols><sheetData><row r="1"><c r="A1" s="1"><v>1</v></c><c r="B1" s="2"/><c r="C1" s="2"/></row><row r="2"></row><row r="3"><c r="A3" s="3"/></row></sheetData><printOptions headings="false" gridLines="false" gridLinesSet="true"/><headerFooter differentFirst="false"><oddHeader></oddHeader><oddFooter></oddFooter></headerFooter>"#;
        let workbook = r#"<extLst><ext uri="{7626C862-2A13-11E5-B345-FEFF819CDC9F}" xmlns:loext="http://schemas.libreoffice.org/"><loext:extCalcPr stringRefSyntax="ExcelA1"/></ext></extLst>"#;
        let before = book(sheet, styles, workbook, None);
        // the colour's alpha byte, the automatic colour by index, the built-in id for "#,##0.00", "1" for "true", the font's family
        // and charset hints and the diagonal flags left out, the formats renumbered; the blank cells with the default look, the
        // empty row, the default print settings and empty header left out; one selection; the width as the same pixels; the
        // columns at the default width with the default look left out; LibreOffice's extension left out
        let styles2 = r#"<fonts count="2"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font><font><color rgb="FF1F4E79"/><name val="Arial"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/></patternFill></fill></fills><borders count="2"><border><left/><right/><top/><bottom/><diagonal/></border><border><left style="thin"><color indexed="64"/></left></border></borders><cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/><xf numFmtId="4" fontId="1" fillId="0" borderId="1"><alignment wrapText="1"/></xf><xf numFmtId="0" fontId="0" fillId="1" borderId="0"/></cellXfs>"#;
        let sheet2 = r#"<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/><selection pane="bottomLeft" activeCell="A2" sqref="A2"/></sheetView></sheetViews><sheetFormatPr defaultRowHeight="15"/><cols><col min="1" max="1" width="38.57421875" customWidth="1"/></cols><sheetData><row r="1"><c r="A1" s="1"><v>1</v></c></row><row r="3"><c r="A3" s="2"/></row></sheetData>"#;
        let after = book(sheet2, styles2, "", None);
        let r = compare(&before, &after).unwrap();
        assert_eq!(r["lossless"], true, "{r}");
        let b = r["benign"].to_string();
        for said in ["2 empty cells with the default look", "the selection of 1 pane(s)", "only the saving app's bookkeeping (extLst)"] {
            assert!(b.contains(said), "{said} in {b}");
        }

        // next to each rule, what is lost still is: gridlines printed, a column's fill, a blank cell's fill, an extension of
        // Excel's, a row's own height, a column's width by a pixel
        let sheet3 = r#"<cols><col min="1" max="1" width="38.6328125" customWidth="1"/><col min="2" max="2" width="9.140625" style="3"/></cols><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1" s="3"/></row><row r="2" ht="30" customHeight="1"></row></sheetData><printOptions gridLines="1"/>"#;
        let workbook3 = r#"<extLst><ext uri="{x}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:workbookPr defaultImageDpi="96"/></ext></extLst>"#;
        let before = book(sheet3, styles, workbook3, None);
        let sheet4 =
            r#"<cols><col min="1" max="1" width="38.7109375" customWidth="1"/></cols><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#;
        let r = compare(&before, &book(sheet4, styles, "", None)).unwrap();
        let p = r["problems"].to_string();
        for lost in ["}printOptions 1->0", "}col 2->1", "}c 2->1", "}row 2->1", "}ext 1->0", "}extLst 1->0"] {
            assert!(p.contains(lost), "{lost} in {p}");
        }
        // the column whose width is one pixel more is a column changed, though the count of columns is kept
        let sheet5 = r#"<cols><col min="1" max="1" width="38.7109375" customWidth="1"/><col min="2" max="2" width="9.140625" style="3"/></cols><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1" s="3"/></row><row r="2" ht="30" customHeight="1"></row></sheetData><printOptions gridLines="1"/>"#;
        let r = compare(&book(sheet3, styles, "", None), &book(sheet5, styles, "", None)).unwrap();
        assert_eq!(r["lossless"], true, "the element inventory sees no loss when only a width changes: {r}");
    }
}
