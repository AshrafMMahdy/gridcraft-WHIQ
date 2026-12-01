//! MCP tool definitions (names, descriptions, JSON Schemas) and their implementations on top of a
//! [`Backend`].

use serde_json::{Map, Value, json};

use crate::backend::Backend;
use crate::headless::NO_UI;

/// The result of `tools/call`: MCP content blocks, the `isError` flag and (WHIQ) the
/// `structuredContent` object every result carries.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub content: Vec<Value>,
    pub is_error: bool,
    pub structured: Option<Value>,
}

impl ToolResult {
    pub fn text(t: impl Into<String>) -> Self {
        Self { content: vec![json!({"type": "text", "text": t.into()})], is_error: false, structured: None }
    }
    /// A successful result: `v` as compact JSON text and as `structuredContent` (an object:
    /// anything else is wrapped as `{"result": v}`). (Item 26: the text is the size the answer rule measures; pretty-printed it
    /// was about twice that, for a client that reads the text.)
    pub fn json(v: &Value) -> Self {
        let structured = if v.is_object() { v.clone() } else { json!({"result": v}) };
        Self { structured: Some(structured), ..Self::text(serde_json::to_string(v).unwrap_or_default()) }
    }
    pub fn error(t: impl Into<String>) -> Self {
        let t = t.into();
        let e = crate::contract::ToolError::new("failed", t.clone(), "check the arguments against the tool's input schema");
        Self { content: vec![json!({"type": "text", "text": t})], is_error: true, structured: Some(json!({"error": e.to_value()})) }
    }
    /// WHIQ: a failure with its code, reason and next step.
    pub fn failure(e: &crate::contract::ToolError) -> Self {
        // (item 26, from DeckCraft's blind review: an error is held to the answer rule too — a message can echo what was sent)
        // (item 29.3: the whole copy of a cut error goes in the write root, where the platform and the agent can read it — it went to the
        // system's temp folder)
        let root = gridcraft_engine::file_access::current().and_then(|r| r.write_root().map(std::path::Path::to_path_buf));
        let sc = crate::answer_cap::cap(json!({"error": e.to_value()}), "error", root.as_deref(), "");
        let text = if sc.get("result_truncated").is_some() { serde_json::to_string(&sc).unwrap_or_default() } else { e.text() };
        Self { content: vec![json!({"type": "text", "text": text})], is_error: true, structured: Some(sc) }
    }
    pub fn to_value(&self) -> Value {
        let mut v = json!({"content": self.content, "isError": self.is_error});
        if let Some(s) = &self.structured {
            v["structuredContent"] = s.clone();
        }
        v
    }
}

// ---------- schemas ----------

fn string(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}
fn boolean(desc: &str) -> Value {
    json!({"type": "boolean", "description": desc})
}
fn enumeration(desc: &str, values: &[&str]) -> Value {
    json!({"type": "string", "enum": values, "description": desc})
}
fn params_schema() -> Value {
    json!({"type": "object", "description": "Command parameters (see the `params` field of list_commands); omit or {} for defaults"})
}
fn obj(props: Value, required: &[&str]) -> Value {
    let mut o = json!({"type": "object", "properties": props, "additionalProperties": false});
    if !required.is_empty() {
        o["required"] = json!(required);
    }
    o
}
/// WHIQ: what a tool does to its environment, for the MCP annotations. `readOnlyHint` only on
/// reads, `destructiveHint` on tools that delete or overwrite (cells, files), `idempotentHint`
/// where calling twice with the same arguments changes nothing more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hints {
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
}

/// Reads the workbook or the catalogue; changes nothing.
pub(crate) const READ: Hints = Hints { read_only: true, destructive: false, idempotent: true };
/// Adds to the workbook (a chart, a table, a sheet) without destroying anything.
pub(crate) const ADD: Hints = Hints { read_only: false, destructive: false, idempotent: false };
/// Changes state in a way that repeating changes nothing more (formats, selection, filters).
pub(crate) const SET: Hints = Hints { read_only: false, destructive: false, idempotent: true };
/// Overwrites or deletes (cell contents, rows, files), the same result when repeated.
pub(crate) const OVERWRITE: Hints = Hints { read_only: false, destructive: true, idempotent: true };
/// May delete or overwrite anything (`execute_command`).
pub(crate) const ANY: Hints = Hints { read_only: false, destructive: true, idempotent: false };

fn tool(name: &str, title: &str, desc: &str, schema: Value, hints: Hints) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": desc,
        "inputSchema": schema,
        "annotations": {
            "title": title,
            "readOnlyHint": hints.read_only,
            "destructiveHint": hints.destructive,
            "idempotentHint": hints.idempotent,
            "openWorldHint": false,
        },
    })
}

const RANGE: &str = "A1-style range, e.g. \"A1:D10\", \"B:B\", \"Sheet2!A1:C3\"";

const BORDER_PRESETS: &[&str] = &[
    "bottom",
    "top",
    "left",
    "right",
    "none",
    "all",
    "outside",
    "thickOutside",
    "thickBottom",
    "doubleBottom",
    "topBottom",
    "topThickBottom",
    "topDoubleBottom",
    "insideHorizontal",
    "insideVertical",
    "inside",
    "diagonalDown",
    "diagonalUp",
];

/// The parameters of the command format.range (item 29.8, the tool format_range's arguments): the MCP's own command, so its
/// parameters are checked here (the engine checks those of its commands).
pub(crate) fn format_range_schema() -> Value {
    let color = |d: &str| json!({"type": "string", "description": d});
    obj(
        json!({
            "range": string(RANGE),
            "bold": boolean("Bold on/off"),
            "italic": boolean("Italic on/off"),
            "underline": boolean("Single underline on/off"),
            "fontName": string("Font family, e.g. \"Calibri\""),
            "fontSize": {"type": "number", "minimum": 1, "maximum": 409, "description": "Font size in points"},
            "fontColor": color("Text color \"#RRGGBB\" or \"auto\""),
            "fillColor": color("Background color \"#RRGGBB\" or \"none\""),
            "numberFormat": string("Number format name or code"),
            "horizontalAlign": enumeration("Horizontal alignment", &["left", "center", "right", "justify"]),
            "wrapText": boolean("Wrap text on/off"),
            "direction": enumeration("Text direction (reading order): rtl for Arabic, ltr, or context (from the text)", &["context", "ltr", "rtl"]),
            "borders": {
                "description": "A border preset name, or {preset, style?, color?}",
                "oneOf": [
                    enumeration("Border preset", BORDER_PRESETS),
                    obj(json!({
                        "preset": enumeration("Border preset", BORDER_PRESETS),
                        "style": string("thin|medium|thick|dashed|dotted|double|hair…"),
                        "color": color("Border color \"#RRGGBB\""),
                    }), &["preset"]),
                ],
            },
        }),
        &["range"],
    )
}

/// All tools, in `tools/list` order: upstream's, then the WHIQ ones, each with the global
/// arguments (`caller`, `async`, and `overwrite` on tools that write files).
pub fn tool_definitions() -> Vec<Value> {
    crate::whiq::with_globals(base_definitions().into_iter().chain(crate::whiq::definitions()).collect())
}

/// Upstream's tools.
fn base_definitions() -> Vec<Value> {
    let empty = || obj(json!({}), &[]);
    vec![
        // ----- generic -----
        tool(
            "execute_command",
            "Execute command",
            "Run ANY GridCraft command by id with JSON params — every ribbon/menu action is a command. Find ids and parameter \
             docs with list_commands. Examples: {\"command\":\"cell.set\",\"params\":{\"cell\":\"B2\",\"input\":\"=SUM(A1:A9)\"}}; \
             {\"command\":\"home.bold\",\"params\":{\"range\":\"A1:C1\"}}; {\"command\":\"sheet.insert\"}; \
             {\"command\":\"data.removeDuplicates\",\"params\":{\"range\":\"A1:C20\"}}. Most commands act on the current selection \
             when `range` is omitted. Programmatic calls never open dialogs: missing required params give an error.",
            obj(
                json!({"command": string("Command id, e.g. \"cell.set\", \"home.fillColor\", \"insert.chart\""), "params": params_schema()}),
                &["command"],
            ),
            ANY,
        ),
        tool(
            "list_commands",
            "List commands",
            "List GridCraft commands: id, label, ribbon path, shortcut, a parameter description (`params`) and whether it can run \
             right now. Use it to discover what execute can do (e.g. search \"sort\", \"border\", \"chart\", \"sheet\").",
            obj(json!({"search": string("Case-insensitive substring matched against id, label and ribbon path")}), &[]),
            READ,
        ),
        // ----- workbook -----
        tool(
            "inspect_workbook",
            "Inspect workbook",
            "Summary of the active workbook: title, path, dirty flag, sheets (name, used range, cell count, tables, charts, merges, \
             filters, freeze panes), defined names, current selection and active cell, calculation mode and undo/redo history.",
            empty(),
            READ,
        ),
        tool(
            "read_range",
            "Read range",
            "Read cell values from a range as rows (2-D array). Numbers/booleans/strings are returned as JSON values, empty cells as \
             null, errors as {\"error\":\"#DIV/0!\"}. Without `range`, reads the sheet's used range. formulas:true returns formula \
             text (\"=SUM(B2:B4)\") for formula cells; formatted:true returns the displayed text (\"$1,234.00\", \"12%\").",
            obj(
                json!({
                    "range": string(RANGE),
                    "sheet": string("Sheet name (default: the active sheet)"),
                    "formulas": boolean("Return formulas instead of computed values for formula cells"),
                    "formatted": boolean("Return display text with number formats applied"),
                }),
                &[],
            ),
            READ,
        ),
        tool(
            "write_range",
            "Write range",
            "Write a 2-D array of values starting at the top-left cell of `range` (rows of cells). Numbers, booleans, null (clears) \
             and strings are accepted; strings starting with = are formulas (\"=SUM(B2:B4)\"), other strings are parsed like typed \
             input (\"12%\", \"1/2/2024\", \"$5\"). One undo step. Example: {\"range\":\"A1\",\"values\":[[\"Item\",\"Cost\"],[\"Rent\",1200]]}.",
            obj(
                json!({
                    "range": string("Top-left cell or range, e.g. \"A1\" or \"Sheet2!B3\""),
                    "values": {"type": "array", "description": "Rows of cell values", "items": {"type": "array", "items": {"type": ["string", "number", "boolean", "null"]}}},
                }),
                &["range", "values"],
            ),
            OVERWRITE,
        ),
        // ----- files -----
        tool(
            "open_workbook",
            "Open workbook",
            "Open a workbook file (.xlsx, .xlsm, .xltx, .xltm, .xls, .xlsb, .ods, .csv, .tsv, .txt, .json) and make it active. Excel 97-2003 .xls imports values, formulas and number formats; XLSB and ODS import worksheet data and cached formula values only; check the returned warnings.",
            obj(
                json!({"path": string("File path"), "password": string("The password of a password-protected workbook (xlsx, xlsm, xls)")}),
                &["path"],
            ),
            SET,
        ),
        tool(
            "save_workbook",
            "Save workbook",
            "Save the active workbook. The format follows the extension (.xlsx default; .csv/.tsv save the active sheet; .json; .html). \
             Without `path` saves to the workbook's current file.",
            obj(json!({"path": string("Destination path")}), &[]),
            OVERWRITE,
        ),
        tool(
            "new_workbook",
            "New workbook",
            "Create a new workbook and make it active: blank, or a built-in sample (\"budget\", \"sales\", \"grades\").",
            obj(json!({"sample": enumeration("Sample workbook", &["budget", "sales", "grades"])}), &[]),
            ADD,
        ),
        tool(
            "screenshot",
            "Screenshot",
            "Save a PNG screenshot of the GridCraft window to `path`. Desktop app only (`gridcraft-cli mcp --connect 7979`).",
            obj(json!({"path": string("Output PNG path")}), &["path"]),
            OVERWRITE,
        ),
    ]
}

// ---------- argument validation ----------

pub(crate) fn type_matches(t: &str, v: &Value) -> bool {
    match t {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.is_u64() || v.is_i64(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

/// Checks a value against a (sub)schema: `type`, `enum`, `oneOf`, array `items`, and for objects the required and known properties.
fn schema_matches(schema: &Value, v: &Value) -> bool {
    if let Some(t) = schema["type"].as_str()
        && !type_matches(t, v)
    {
        return false;
    }
    if let Some(allowed) = schema["enum"].as_array()
        && !allowed.contains(v)
    {
        return false;
    }
    if let Some(alts) = schema["oneOf"].as_array()
        && !alts.iter().any(|alt| schema_matches(alt, v))
    {
        return false;
    }
    if let Some(xs) = v.as_array()
        && !xs.iter().all(|x| schema_matches(&schema["items"], x))
    {
        return false;
    }
    if let Some(o) = v.as_object() {
        if schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|r| o.get(r).is_none_or(Value::is_null)) {
            return false;
        }
        if let Some(props) = schema["properties"].as_object() {
            return o.iter().all(|(k, x)| props.get(k).is_some_and(|ps| x.is_null() || schema_matches(ps, x)));
        }
    }
    true
}

/// Validates `args` against the tool's schema: unknown tool, missing required properties,
/// top-level type mismatches and values matching none of a `oneOf` are JSON-RPC "invalid params" errors.
pub(crate) fn check_arguments(name: &str, args: &Value) -> Result<(), String> {
    let defs = crate::whiq::all_definitions();
    let def = defs.iter().find(|d| d["name"] == name).ok_or_else(|| format!("unknown tool `{name}`"))?;
    check_against(name, &def["inputSchema"], args)
}

/// `args` against a JSON schema: required, unknown, types, enums, oneOf shapes and bounds (`name` names it in the message).
pub(crate) fn check_against(name: &str, schema: &Value, args: &Value) -> Result<(), String> {
    let Some(a) = args.as_object() else { return Err("tool arguments must be an object".into()) };
    for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if a.get(r).is_none_or(Value::is_null) {
            return Err(format!("{name}: missing required argument `{r}`"));
        }
    }
    let props = schema["properties"].as_object();
    for (k, v) in a {
        let Some(p) = props.and_then(|p| p.get(k)) else {
            return Err(format!("{name}: unknown argument `{k}`"));
        };
        let ok = match &p["type"] {
            Value::String(t) => type_matches(t, v),
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).any(|t| type_matches(t, v)),
            _ => true,
        };
        if !ok {
            // (item 26, A27: what was sent is said, and a number or true / false sent as text is told to drop the quotes)
            let want = match &p["type"] {
                Value::String(t) => t.clone(),
                Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" or "),
                other => other.to_string(),
            };
            let got = match v {
                Value::String(t) => format!(
                    "the text {v}{}",
                    if t.trim().parse::<f64>().is_ok() || matches!(t.trim(), "true" | "false") { ": send it without quotes" } else { "" }
                ),
                Value::Number(_) => format!("the number {v}"),
                Value::Bool(_) => format!("{v}"),
                Value::Array(_) => "a list".to_string(),
                Value::Object(_) => "an object".to_string(),
                Value::Null => "null".to_string(),
            };
            return Err(format!("{name}: argument `{k}` must be of type {want} (got {got})"));
        }
        if let Some(allowed) = p["enum"].as_array()
            && !allowed.contains(v)
        {
            return Err(format!("{name}: `{k}` must be one of {}", Value::Array(allowed.clone())));
        }
        if (p["oneOf"].is_array() || p["items"]["oneOf"].is_array()) && !schema_matches(p, v) {
            return Err(format!("{name}: argument `{k}` does not match the schema: {}", p["description"]));
        }
        bounds(name, k, p, v)?;
    }
    Ok(())
}

/// WHIQ (item 26, fault A28): the bounds a schema states are checked (they were promised and nobody checked them, so a negative row
/// was read as absent, a font size past 409 clamped): a number's minimum / maximum (exclusive too), an array's minItems / maxItems,
/// inside objects and array items as well.
fn bounds(name: &str, at: &str, p: &Value, v: &Value) -> Result<(), String> {
    if let Some(n) = v.as_f64() {
        let shown = v.to_string();
        if let Some(m) = p["minimum"].as_f64()
            && n < m
        {
            return Err(format!("{name}: `{at}` must be {m} or more (got {shown})"));
        }
        if let Some(m) = p["exclusiveMinimum"].as_f64()
            && n <= m
        {
            return Err(format!("{name}: `{at}` must be more than {m} (got {shown})"));
        }
        if let Some(m) = p["maximum"].as_f64()
            && n > m
        {
            return Err(format!("{name}: `{at}` must be {m} or less (got {shown})"));
        }
        if let Some(m) = p["exclusiveMaximum"].as_f64()
            && n >= m
        {
            return Err(format!("{name}: `{at}` must be less than {m} (got {shown})"));
        }
    }
    if let Some(items) = v.as_array() {
        if let Some(m) = p["minItems"].as_u64()
            && (items.len() as u64) < m
        {
            return Err(format!("{name}: `{at}` must list at least {m} item{} (got {})", if m == 1 { "" } else { "s" }, items.len()));
        }
        if let Some(m) = p["maxItems"].as_u64()
            && items.len() as u64 > m
        {
            return Err(format!("{name}: `{at}` must list at most {m} items (got {})", items.len()));
        }
        if p["items"].is_object() && !p["items"]["oneOf"].is_array() {
            for (i, x) in items.iter().enumerate() {
                bounds(name, &format!("{at}[{i}]"), &p["items"], x)?;
            }
        }
    }
    if let (Some(o), Some(props)) = (v.as_object(), p["properties"].as_object()) {
        for (k, x) in o {
            if let Some(q) = props.get(k) {
                bounds(name, &format!("{at}.{k}"), q, x)?;
            }
        }
    }
    Ok(())
}

// ---------- implementations ----------

pub(crate) type Args = Map<String, Value>;

pub(crate) fn req_str<'a>(a: &'a Args, k: &str) -> Result<&'a str, String> {
    a.get(k).and_then(Value::as_str).ok_or_else(|| format!("missing string argument `{k}`"))
}

pub(crate) fn exec(b: &mut dyn Backend, cmd: &str, params: Value) -> Result<Value, String> {
    b.call("engine.execute", json!({"command": cmd, "params": params}))
}

/// Copies the listed keys (when present and non-null) into a params object.
pub(crate) fn pick(a: &Args, keys: &[&str]) -> Value {
    Value::Object(keys.iter().filter_map(|k| a.get(*k).filter(|v| !v.is_null()).map(|v| (k.to_string(), v.clone()))).collect())
}

pub(crate) fn format_range(b: &mut dyn Backend, a: &Args) -> Result<Value, String> {
    let range = req_str(a, "range")?;
    let mut steps: Vec<(&str, Value)> = Vec::new();
    let r = json!(range);
    if let Some(v) = a.get("bold").and_then(Value::as_bool) {
        steps.push(("home.bold", json!({"range": r, "on": v})));
    }
    if let Some(v) = a.get("italic").and_then(Value::as_bool) {
        steps.push(("home.italic", json!({"range": r, "on": v})));
    }
    if let Some(v) = a.get("underline").and_then(Value::as_bool) {
        steps.push(("home.underline", json!({"range": r, "on": v})));
    }
    if let Some(v) = a.get("fontName").and_then(Value::as_str) {
        steps.push(("home.fontName", json!({"range": r, "name": v})));
    }
    if let Some(v) = a.get("fontSize").and_then(Value::as_f64) {
        steps.push(("home.fontSize", json!({"range": r, "size": v})));
    }
    if let Some(v) = a.get("fontColor").and_then(Value::as_str) {
        steps.push(("home.fontColor", json!({"range": r, "color": v})));
    }
    if let Some(v) = a.get("fillColor").and_then(Value::as_str) {
        steps.push(("home.fillColor", json!({"range": r, "color": v})));
    }
    if let Some(v) = a.get("numberFormat").and_then(Value::as_str) {
        steps.push(("home.numberFormat", json!({"range": r, "format": v})));
    }
    if let Some(v) = a.get("horizontalAlign").and_then(Value::as_str) {
        let id = match v {
            "left" => "home.alignLeft",
            "center" => "home.alignCenter",
            "right" => "home.alignRight",
            "justify" => "home.justify",
            other => return Err(format!("horizontalAlign `{other}` must be left, center, right or justify")),
        };
        steps.push((id, json!({"range": r})));
    }
    if let Some(v) = a.get("wrapText").and_then(Value::as_bool) {
        steps.push(("home.wrapText", json!({"range": r, "on": v})));
    }
    if let Some(v) = a.get("direction").and_then(Value::as_str) {
        steps.push(("home.textDirection", json!({"range": r, "direction": v})));
    }
    match a.get("borders") {
        None | Some(Value::Null) => {}
        Some(Value::String(preset)) => steps.push(("home.borders", json!({"range": r, "preset": preset}))),
        Some(Value::Object(o)) => {
            let mut p = Value::Object(o.clone());
            p["range"] = r.clone();
            steps.push(("home.borders", p));
        }
        Some(_) => return Err("`borders` must be a preset name or {preset, style?, color?}".into()),
    }
    if steps.is_empty() {
        return Err("nothing to apply: give at least one of bold, italic, underline, fontName, fontSize, fontColor, fillColor, numberFormat, horizontalAlign, wrapText, direction, borders".into());
    }
    // WHIQ: all or nothing — when a step fails, the call is undone as a whole (`whiq::whole`),
    // the steps before it too.
    let mut applied = Vec::new();
    for (id, p) in steps {
        exec(b, id, p)
            .map_err(|e| if applied.is_empty() { format!("{id}: {e}") } else { format!("{id}: {e} (it came after {})", applied.join(", ")) })?;
        applied.push(id);
    }
    Ok(json!({"range": range, "applied": applied}))
}

/// The sort keys checked and made explicit: a column letter or {column, order}, "B" or "B desc" (item 29.8: shared by the command
/// data.sort, which a removed tool was).
pub(crate) fn sort_keys(keys: &[Value]) -> Result<Vec<Value>, String> {
    if keys.is_empty() {
        return Err("`keys` needs at least one sort level".into());
    }
    // WHIQ (item 26, fault B17): a key whose column is not a column letter, or whose order is not asc / desc, is refused (the engine
    // skipped such a key, and with none left queued a Sort dialog and answered ok, having sorted nothing)
    let column = |c: &str| -> Result<String, String> {
        let t = c.trim();
        match gridcraft_engine::core::letters_to_col(t.trim_start_matches('$')) {
            Some(_) => Ok(t.to_string()),
            None => Err(format!("sort key column \"{c}\" is not a column letter (e.g. \"B\")")),
        }
    };
    let mut norm = Vec::with_capacity(keys.len());
    for k in keys {
        norm.push(match k {
            Value::String(c) => {
                // "B" or "B desc"
                let mut it = c.split_whitespace();
                let col = column(it.next().unwrap_or_default())?;
                let order = match it.next().map(str::to_ascii_lowercase).as_deref() {
                    None | Some("asc" | "ascending") => "asc",
                    Some("desc" | "descending") => "desc",
                    Some(x) => return Err(format!("sort key \"{c}\": the order after the column must be asc or desc (got \"{x}\")")),
                };
                if it.next().is_some() {
                    return Err(format!("sort key \"{c}\": give a column and an order only, e.g. \"B desc\""));
                }
                json!({"column": col, "order": order})
            }
            Value::Object(o) => {
                let mut o = o.clone();
                let col = column(o.get("column").and_then(Value::as_str).ok_or("each sort key object needs `column` (a column letter)")?)?;
                o.insert("column".into(), json!(col));
                // AGREED LIMIT (owner, 2026-11-28): ascending when a key gives no order — the sort order of a key — why: item 26 rule 4, "Defaults - agreed", Excel's own default — arbitrary by agreement.
                let order = match o.get("order") {
                    None | Some(Value::Null) => "asc",
                    Some(Value::String(x)) if matches!(x.to_ascii_lowercase().as_str(), "asc" | "ascending") => "asc",
                    Some(Value::String(x)) if matches!(x.to_ascii_lowercase().as_str(), "desc" | "descending") => "desc",
                    Some(x) => return Err(format!("sort key on column {col}: `order` must be asc or desc (got {x})")),
                };
                o.insert("order".into(), json!(order));
                Value::Object(o)
            }
            _ => return Err("each sort key is a column letter or {column, order}".into()),
        });
    }
    Ok(norm)
}

fn save_workbook(b: &mut dyn Backend, a: &Args) -> Result<Value, String> {
    if a.get("path").and_then(Value::as_str).is_none() {
        let info = b.call("document.inspect", json!({}))?;
        if info.get("path").is_none_or(Value::is_null) {
            return Err("this workbook has never been saved: pass `path` (e.g. \"/tmp/book.xlsx\")".into());
        }
    }
    exec(b, "file.save", pick(a, &["path"]))
}

fn screenshot(b: &mut dyn Backend, a: &Args) -> Result<Value, String> {
    if !b.has_ui() {
        return Err(NO_UI.into());
    }
    b.call("ui.screenshot", json!({"path": req_str(a, "path")?}))
}

/// The command formulas.evaluate as the agent gives it (item 29.8, was the tool `evaluate_formula`): a formula with or without its
/// `=`, worked out without writing it, with the engine's corrections and warnings.
pub(crate) fn evaluate_formula(b: &mut dyn Backend, a: &Args) -> Result<Value, String> {
    let f = req_str(a, "formula")?;
    let formula = if f.starts_with('=') { f.to_string() } else { format!("={f}") };
    let mut p = pick(a, &["cell"]);
    p["formula"] = json!(formula);
    p["report"] = json!(true);
    // WHIQ: the engine reads the formula as a cell write does (errors, corrections, warnings).
    let v = exec(b, "formulas.evaluate", p)?;
    let mut out = json!({"formula": formula, "result": v["result"]});
    for k in ["corrected_to", "warnings"] {
        if let Some(x) = v.get(k) {
            out[k] = x.clone();
        }
    }
    Ok(out)
}

pub(crate) fn dispatch(b: &mut dyn Backend, name: &str, a: &Args) -> Result<Value, String> {
    match name {
        "execute_command" => {
            let cmd = req_str(a, "command")?;
            let p = match a.get("params") {
                None | Some(Value::Null) => json!({}),
                Some(v @ Value::Object(_)) => v.clone(),
                Some(_) => return Err("`params` must be an object".into()),
            };
            exec(b, cmd, p)
        }
        "list_commands" => b.call("engine.commands", pick(a, &["search"])),
        "inspect_workbook" => b.call("document.inspect", json!({})),
        "read_range" => b.call("sheet.read", pick(a, &["range", "sheet", "formulas", "formatted"])),
        "write_range" => exec(b, "range.setValues", pick(a, &["range", "values"])),
        // WHIQ (item 26, fault B15): `header` left out is true, as the tool says (the engine guesses like Excel's dialog, and a first row
        // holding one number was guessed headerless: a Column1… row was inserted and the data pushed down)
        "open_workbook" => exec(b, "file.open", pick(a, &["path", "password"])),
        "save_workbook" => save_workbook(b, a),
        "new_workbook" => exec(b, "file.new", pick(a, &["sample"])),
        "screenshot" => screenshot(b, a),
        other => crate::whiq::dispatch_extra(b, other, a),
    }
}

/// Runs one tool. Failures become `isError` results with a code, reason and next step (WHIQ:
/// the whole contract pipeline, [`crate::whiq::run_tool`], with default settings).
pub fn call_tool(b: &mut dyn Backend, name: &str, args: &Value) -> ToolResult {
    crate::whiq::run_tool(b, &mut crate::whiq::CallState::default(), name, args)
}
