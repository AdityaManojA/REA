//! Variables as JSON design tokens (W3C Design Tokens Community Group format): one file per
//! collection with the modes as top-level keys, each holding the same token tree.
//!
//! ```json
//! { "$extensions": { "rf": { "collection": "Theme", "modes": ["Light", "Dark"] } },
//!   "Light": { "brand": { "primary": { "$type": "color", "$value": "#0066FF" } } },
//!   "Dark":  { "brand": { "primary": { "$type": "color", "$value": "{brand.base}" } } } }
//! ```
//!
//! A `/` in a variable name nests groups (`brand/primary`); an alias is `{brand.base}`, or
//! `{Collection.brand.base}` for another collection. `$extensions.rf` keeps the collection
//! name, the order of the modes (the first is the default; JSON objects have none) and a
//! token's scopes. Colours are `#RRGGBB[AA]` (8 bits per channel: the one lossy step);
//! `dimension` and `number` read as numbers; booleans and strings are `boolean` and `string`.
//! Reading also takes the object form of colours (`srgb` components and alpha), a `$type`
//! set on a group, and a token with no `$type` (guessed from its value).

use rf_model::{Color, DocData, ImportValue, ImportVariable, VarKind, VarScope, VarValue, VariableCollection};
use serde_json::{json, Map, Value};

use crate::IoError;

fn bad<T>(m: impl Into<String>) -> Result<T, IoError> {
    Err(IoError::Invalid(m.into()))
}

fn hex(c: Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if b(c.a) == 255 {
        format!("#{:02X}{:02X}{:02X}", b(c.r), b(c.g), b(c.b))
    } else {
        format!("#{:02X}{:02X}{:02X}{:02X}", b(c.r), b(c.g), b(c.b), b(c.a))
    }
}

fn parse_hex(s: &str) -> Option<Color> {
    let h = s.strip_prefix('#').filter(|h| matches!(h.len(), 3 | 6 | 8) && h.bytes().all(|c| c.is_ascii_hexdigit()))?;
    let h: String = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
    let ch = |i: usize| f32::from(u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0)) / 255.0;
    Some(Color { r: ch(0), g: ch(2), b: ch(4), a: if h.len() == 8 { ch(6) } else { 1.0 } })
}

fn type_name(k: VarKind) -> &'static str {
    match k {
        VarKind::Color => "color",
        VarKind::Number => "number",
        VarKind::String => "string",
        VarKind::Boolean => "boolean",
    }
}

fn path_ok(name: &str) -> bool {
    name.split('/').all(|s| !s.is_empty() && !s.starts_with('$') && !s.contains(['.', '{', '}']))
}

/// The collection as a token file (see the module docs). Refuses names that cannot be token
/// paths (`.`, `{`, `}`, empty or `$` groups, a name that is also another's group).
pub fn export_tokens(c: &VariableCollection, data: &DocData) -> Result<String, IoError> {
    if !path_ok(&c.name) {
        return bad(format!("collection name {:?} cannot be a token path", c.name));
    }
    let mut root = Map::new();
    root.insert("$extensions".into(), json!({"rf": {"collection": c.name, "modes": c.modes.iter().map(|m| &m.name).collect::<Vec<_>>()}}));
    for m in &c.modes {
        let mut tree = Map::new();
        for v in &c.variables {
            if !path_ok(&v.name) {
                return bad(format!("variable name {:?} cannot be a token path", v.name));
            }
            let value = match v.aliases.get(&m.id).and_then(|t| data.variable(*t)) {
                Some((tc, tv)) => {
                    let p = tv.name.replace('/', ".");
                    Value::String(if tc.id == c.id { format!("{{{p}}}") } else { format!("{{{}.{p}}}", tc.name) })
                }
                None => match v.values.get(&m.id) {
                    Some(VarValue::Color(c)) => Value::String(hex(*c)),
                    Some(VarValue::Number(n)) => json!(n),
                    Some(VarValue::String(s)) => Value::String(s.clone()),
                    Some(VarValue::Boolean(b)) => Value::Bool(*b),
                    None => continue,
                },
            };
            let mut token = Map::new();
            token.insert("$type".into(), type_name(v.kind).into());
            token.insert("$value".into(), value);
            if !v.scopes.is_empty() {
                token.insert("$extensions".into(), json!({"rf": {"scopes": v.scopes.iter().map(|s| s.name()).collect::<Vec<_>>()}}));
            }
            let mut node = &mut tree;
            let parts: Vec<&str> = v.name.split('/').collect();
            for g in &parts[..parts.len() - 1] {
                node = match node.entry(g.to_string()).or_insert_with(|| Value::Object(Map::new())) {
                    Value::Object(o) if !o.contains_key("$value") => o,
                    _ => return bad(format!("{:?} is both a variable and a group", v.name)),
                };
            }
            if node.insert(parts[parts.len() - 1].to_string(), Value::Object(token)).is_some() {
                return bad(format!("{:?} is both a variable and a group", v.name));
            }
        }
        root.insert(m.name.clone(), Value::Object(tree));
    }
    serde_json::to_string_pretty(&Value::Object(root)).map_err(|e| IoError::Encode(e.to_string()))
}

/// What a token file holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Tokens {
    /// The collection name the file names, if any.
    pub collection: Option<String>,
    /// The modes in order (the first is the default).
    pub modes: Vec<String>,
    pub variables: Vec<ImportVariable>,
}

/// A variable being collected from the modes' trees: a value per mode, once seen.
struct Draft {
    name: String,
    kind: VarKind,
    scopes: Vec<VarScope>,
    values: Vec<Option<ImportValue>>,
}

/// Reads a token file.
pub fn parse_tokens(text: &str) -> Result<Tokens, IoError> {
    let v: Value = serde_json::from_str(text).map_err(|e| IoError::Parse(e.to_string()))?;
    let Value::Object(root) = v else { return bad("a token file is a JSON object") };
    let rf = root.get("$extensions").and_then(|e| e.get("rf"));
    let collection = rf.and_then(|r| r.get("collection")).and_then(Value::as_str).map(str::to_string);
    let mut modes: Vec<String> = match rf.and_then(|r| r.get("modes")).and_then(Value::as_array) {
        Some(a) => a.iter().filter_map(|m| m.as_str().map(str::to_string)).collect(),
        None => root.iter().filter(|(k, v)| !k.starts_with('$') && v.is_object()).map(|(k, _)| k.clone()).collect(),
    };
    modes.retain(|m| root.get(m).is_some_and(Value::is_object));
    if modes.is_empty() {
        return bad("no modes: the top-level keys are the modes, each an object of tokens");
    }
    let mut vars: Vec<Draft> = Vec::new();
    for (i, m) in modes.iter().enumerate() {
        let mut found = Vec::new();
        walk(&root[m], "", None, &mut found)?;
        for (name, kind, scopes, value) in found {
            let at = match vars.iter().position(|v| v.name == name) {
                Some(at) if vars[at].kind != kind => return bad(format!("{name:?} has different types in different modes")),
                Some(at) => at,
                None => {
                    vars.push(Draft { name, kind, scopes: Vec::new(), values: vec![None; modes.len()] });
                    vars.len() - 1
                }
            };
            if vars[at].scopes.is_empty() {
                vars[at].scopes = scopes;
            }
            vars[at].values[i] = Some(value);
        }
    }
    let variables = vars
        .into_iter()
        .map(|Draft { name, kind, scopes, values }| {
            // A mode without the token takes the first value there is.
            let fallback = values.iter().flatten().next().cloned().expect("a token has a value in some mode");
            let values = values.into_iter().map(|v| v.unwrap_or_else(|| fallback.clone())).collect();
            ImportVariable { name, kind, values, scopes }
        })
        .collect();
    Ok(Tokens { collection, modes, variables })
}

type Found = (String, VarKind, Vec<VarScope>, ImportValue);

fn walk(node: &Value, prefix: &str, inherited: Option<&str>, out: &mut Vec<Found>) -> Result<(), IoError> {
    let Value::Object(o) = node else { return Ok(()) };
    let ty = o.get("$type").and_then(Value::as_str).or(inherited);
    for (k, child) in o {
        if k.starts_with('$') {
            continue;
        }
        let name = if prefix.is_empty() { k.clone() } else { format!("{prefix}/{k}") };
        match child.get("$value") {
            Some(value) => out.push(token(&name, child, value, child.get("$type").and_then(Value::as_str).or(ty))?),
            None => walk(child, &name, ty, out)?,
        }
    }
    Ok(())
}

fn token(name: &str, t: &Value, value: &Value, ty: Option<&str>) -> Result<Found, IoError> {
    let scopes = match t.get("$extensions").and_then(|e| e.get("rf")).and_then(|r| r.get("scopes")).and_then(Value::as_array) {
        Some(a) => a.iter().map(|s| s.as_str().and_then(VarScope::from_name).ok_or_else(|| IoError::Invalid(format!("{name:?}: unknown scope {s}")))).collect::<Result<_, _>>()?,
        None => Vec::new(),
    };
    let kind = match ty {
        Some("color") => VarKind::Color,
        Some("number" | "dimension") => VarKind::Number,
        Some("string") => VarKind::String,
        Some("boolean") => VarKind::Boolean,
        Some(other) => return bad(format!("{name:?}: the type {other:?} is not supported (color, number, dimension, string, boolean are)")),
        None => match value {
            Value::Bool(_) => VarKind::Boolean,
            Value::Number(_) => VarKind::Number,
            Value::String(s) if parse_hex(s).is_some() => VarKind::Color,
            Value::Object(_) => VarKind::Color,
            _ => VarKind::String,
        },
    };
    if let Value::String(s) = value {
        if let Some(path) = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            return Ok((name.to_string(), kind, scopes, ImportValue::Alias(path.replace('.', "/"))));
        }
    }
    let wrong = || IoError::Invalid(format!("{name:?}: the value {value} is not a {}", type_name(kind)));
    let v = match (kind, value) {
        (VarKind::Color, Value::String(s)) => VarValue::Color(parse_hex(s).ok_or_else(wrong)?),
        (VarKind::Color, Value::Object(o)) => {
            let comps: Vec<f64> = o.get("components").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
            if comps.len() != 3 || o.get("colorSpace").and_then(Value::as_str).is_some_and(|s| s != "srgb") {
                return Err(wrong());
            }
            let a = o.get("alpha").and_then(Value::as_f64).unwrap_or(1.0);
            VarValue::Color(Color { r: comps[0] as f32, g: comps[1] as f32, b: comps[2] as f32, a: a as f32 })
        }
        (VarKind::Number, Value::Number(n)) => VarValue::Number(n.as_f64().ok_or_else(wrong)?),
        (VarKind::Number, Value::String(s)) => {
            let end = s.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))).unwrap_or(s.len());
            VarValue::Number(s[..end].parse().map_err(|_| wrong())?)
        }
        (VarKind::Number, Value::Object(o)) => VarValue::Number(o.get("value").and_then(Value::as_f64).ok_or_else(wrong)?),
        (VarKind::String, Value::String(s)) => VarValue::String(s.clone()),
        (VarKind::Boolean, Value::Bool(b)) => VarValue::Boolean(*b),
        _ => return Err(wrong()),
    };
    Ok((name.to_string(), kind, scopes, ImportValue::Value(v)))
}
