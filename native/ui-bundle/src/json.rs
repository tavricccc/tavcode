//! Checks a JSON file against the schema generated from the Rust types, so the editor schema, the
//! error messages and the decoded values can never disagree. Values are visited as slices of the
//! source text, which is what lets every problem name its line.

use crate::error::{Diagnostic, closest};
use schemars::JsonSchema;
use serde::de::{DeserializeOwned, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::BTreeSet;
use std::fmt;

const MAX_DEPTH: usize = 64;
const MAX_STRING: usize = 2000;

/// A name one file uses and another part of the bundle has to define.
#[derive(Debug)]
pub(crate) struct Reference {
    /// The schema `format`: `icon`, `image`, `page` or `sheet`.
    pub kind: String,
    pub name: String,
    pub line: usize,
}

pub(crate) struct Checked {
    pub value: Value,
    pub references: Vec<Reference>,
    /// Native features the file relies on, such as `node.Slider`.
    pub capabilities: BTreeSet<String>,
}

pub(crate) fn schema_of<T: JsonSchema>() -> Value {
    schemars::schema_for!(T).to_value()
}

/// The editor's view of a file that may leave out values. List entries still have to be complete.
pub(crate) fn make_partial(schema: &mut Value) {
    fn listed(schema: &Value, out: &mut BTreeSet<String>) {
        if let Some(name) = schema["items"]["$ref"].as_str() {
            out.insert(name.trim_start_matches("#/$defs/").to_owned());
        }
        match schema {
            Value::Object(map) => map.values().for_each(|v| listed(v, out)),
            Value::Array(list) => list.iter().for_each(|v| listed(v, out)),
            _ => {}
        }
    }
    let mut complete = BTreeSet::new();
    listed(schema, &mut complete);
    let Some(root) = schema.as_object_mut() else { return };
    root.remove("required");
    for (name, def) in root.get_mut("$defs").and_then(Value::as_object_mut).into_iter().flatten() {
        if let Some(def) = def.as_object_mut().filter(|_| !complete.contains(name)) {
            def.remove("required");
        }
    }
}

/// With `partial`, objects may leave out fields, except inside lists.
pub(crate) fn check(file: &str, text: &str, schema: &Value, partial: bool) -> Result<Checked, Vec<Diagnostic>> {
    let root: &RawValue = serde_json::from_str(text).map_err(|e| vec![syntax_error(file, &e)])?;
    let mut walk = Walk {
        file,
        text,
        defs: &schema["$defs"],
        partial,
        problems: Vec::new(),
        references: Vec::new(),
        capabilities: BTreeSet::new(),
    };
    walk.visit(root.get(), schema, 0);
    if !walk.problems.is_empty() {
        return Err(walk.problems);
    }
    let mut value: Value = serde_json::from_str(text).map_err(|e| vec![syntax_error(file, &e)])?;
    if let Value::Object(map) = &mut value {
        map.remove("$schema");
    }
    Ok(Checked { value, references: walk.references, capabilities: walk.capabilities })
}

pub(crate) fn decode<T: DeserializeOwned>(file: &str, value: Value) -> Result<T, Vec<Diagnostic>> {
    serde_json::from_value(value).map_err(|e| vec![Diagnostic::new(file, None, e.to_string())])
}

/// Objects are combined key by key; anything else in `over` replaces the value in `base`.
pub(crate) fn merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(base), Value::Object(over)) => {
            for (key, value) in over {
                merge(base.entry(key).or_insert(Value::Null), value);
            }
        }
        (base, over) => *base = over,
    }
}

/// The line of the value at `path` (`/regular/trailing/2`), or of its nearest parent.
pub(crate) fn line_at(text: &str, path: &str) -> Option<usize> {
    let mut raw = serde_json::from_str::<&RawValue>(text).ok()?.get();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        let next = if raw.starts_with('[') {
            part.parse::<usize>().ok().and_then(|i| elements(raw).get(i).copied())
        } else {
            members(raw).into_iter().find(|m| m.key == part).map(|m| m.value)
        };
        match next {
            Some(value) => raw = value,
            None => break,
        }
    }
    Some(line_of(text, raw))
}

fn syntax_error(file: &str, e: &serde_json::Error) -> Diagnostic {
    let detail = e.to_string();
    let detail = detail.split(" at line ").next().unwrap_or_default();
    Diagnostic::new(file, e.line().max(1), format!("JSON 格式錯誤（{detail}）"))
}

fn line_of(text: &str, part: &str) -> usize {
    let at = (part.as_ptr() as usize).saturating_sub(text.as_ptr() as usize).min(text.len());
    text.as_bytes()[..at].iter().filter(|b| **b == b'\n').count() + 1
}

struct Walk<'a> {
    file: &'a str,
    text: &'a str,
    defs: &'a Value,
    partial: bool,
    problems: Vec<Diagnostic>,
    references: Vec<Reference>,
    capabilities: BTreeSet<String>,
}

impl<'a> Walk<'a> {
    fn problem(&mut self, at: &str, message: String, suggestion: Option<&str>) {
        let line = line_of(self.text, at);
        self.problems.push(Diagnostic::new(self.file, line, message).suggest(suggestion));
    }

    fn visit(&mut self, raw: &'a str, schema: &'a Value, depth: usize) {
        if depth > MAX_DEPTH {
            return self.problem(raw, format!("巢狀超過 {MAX_DEPTH} 層"), None);
        }
        let schema = self.resolve(schema);
        if let Some(options) = alternatives(schema) {
            return self.visit_choice(raw, schema, options, depth);
        }
        if let Some(names) = enum_names(schema) {
            return self.visit_name(raw, schema, &names);
        }
        let kind = kind_of(raw);
        let expected = types(schema);
        let fits = expected.is_empty()
            || expected.contains(&kind)
            || (kind == "number" && expected.contains(&"integer") && raw.parse::<i64>().is_ok());
        if !fits {
            let expected: Vec<_> = expected.iter().map(|t| type_label(t)).collect();
            return self.problem(raw, format!("應該是{}，不是{}", expected.join("或"), type_label(kind)), None);
        }
        match kind {
            "object" => self.visit_object(raw, schema, depth),
            "array" => self.visit_array(raw, schema, depth),
            "string" => self.visit_string(raw, schema),
            "number" => self.visit_number(raw, schema),
            _ => {}
        }
    }

    fn resolve(&self, mut schema: &'a Value) -> &'a Value {
        while let Some(name) = schema["$ref"].as_str().and_then(|r| r.strip_prefix("#/$defs/")) {
            schema = &self.defs[name];
        }
        schema
    }

    /// Enums with data: nodes are picked by `type`, actions by their only key.
    fn visit_choice(&mut self, raw: &'a str, schema: &'a Value, options: &'a [Value], depth: usize) {
        let options: Vec<&Value> = options.iter().map(|o| self.resolve(o)).collect();
        let kind = kind_of(raw);
        // `Option<T>`.
        if let [value, null] = options[..]
            && types(null) == ["null"]
        {
            if kind != "null" {
                self.visit(raw, value, depth);
            }
            return;
        }
        let tag = |o: &&Value| o["properties"]["type"]["const"].as_str().map(str::to_owned);
        if kind == "object" {
            let found = members(raw);
            if options.iter().any(|o| tag(o).is_some()) {
                let Some(name) = found.iter().find(|m| m.key == "type") else {
                    return self.problem(raw, "缺少欄位「type」".into(), None);
                };
                let Ok(picked) = serde_json::from_str::<String>(name.value) else {
                    return self.problem(name.value, "「type」應該是文字".into(), None);
                };
                return match options.iter().find(|o| tag(o).as_ref() == Some(&picked)) {
                    Some(option) => {
                        self.use_capability(schema, &picked);
                        self.visit_object(raw, option, depth)
                    }
                    None => {
                        let known: Vec<_> = options.iter().filter_map(tag).collect();
                        self.unknown(name.value, schema, &picked, known.iter().map(String::as_str))
                    }
                };
            }
            let keyed = |o: &&&Value| o["properties"].is_object();
            if let [only] = &found[..] {
                let option = options.iter().filter(keyed).find(|o| o["properties"].get(&only.key).is_some());
                return match option {
                    Some(option) => {
                        self.use_capability(schema, &only.key);
                        self.visit_object(raw, option, depth)
                    }
                    None => self.unknown(only.at, schema, &only.key, variant_names(&options)),
                };
            }
            return self.problem(raw, format!("{}只能有一個名稱", noun(schema)), None);
        }
        if kind == "string" {
            let picked = serde_json::from_str::<String>(raw).unwrap_or_default();
            if options.iter().filter_map(|o| enum_names(o)).any(|names| names.contains(&picked.as_str())) {
                return self.use_capability(schema, &picked);
            }
            let known: Vec<_> = variant_names(&options).collect();
            if known.contains(&picked.as_str()) {
                return self.problem(raw, format!("{}「{picked}」需要帶參數", noun(schema)), None);
            }
            return self.unknown(raw, schema, &picked, known.into_iter());
        }
        self.problem(raw, format!("應該是{}，不是{}", noun(schema), type_label(kind)), None);
    }

    fn visit_name(&mut self, raw: &'a str, schema: &'a Value, names: &[&'a str]) {
        match serde_json::from_str::<String>(raw) {
            Ok(name) if names.contains(&name.as_str()) => self.use_capability(schema, &name),
            Ok(name) => self.unknown(raw, schema, &name, names.iter().copied()),
            Err(_) => {
                let message = format!("應該是{}名稱，不是{}", noun(schema), type_label(kind_of(raw)));
                self.problem(raw, message, None);
            }
        }
    }

    fn unknown<'b>(&mut self, at: &str, schema: &Value, name: &str, known: impl Iterator<Item = &'b str>) {
        self.problem(at, format!("未知{}「{name}」", noun(schema)), closest(name, known));
    }

    fn use_capability(&mut self, schema: &Value, name: &str) {
        if let Some(group) = schema["x-capability"].as_str() {
            self.capabilities.insert(format!("{group}.{name}"));
        }
    }

    fn visit_object(&mut self, raw: &'a str, schema: &'a Value, depth: usize) {
        let mut seen = BTreeSet::new();
        for member in members(raw) {
            if !seen.insert(member.key.clone()) {
                self.problem(member.at, format!("欄位「{}」重複", member.key), None);
            } else if let Some(field) = schema["properties"].get(&member.key) {
                self.visit(member.value, field, depth + 1);
            } else if !(depth == 0 && member.key == "$schema") {
                let known = schema["properties"].as_object().into_iter().flatten().map(|(k, _)| k.as_str());
                self.problem(member.at, format!("未知欄位「{}」", member.key), closest(&member.key, known));
            }
        }
        let required = if self.partial { &Value::Null } else { &schema["required"] };
        for name in required.as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !seen.contains(name) {
                self.problem(raw, format!("缺少欄位「{name}」"), None);
            }
        }
    }

    fn visit_array(&mut self, raw: &'a str, schema: &'a Value, depth: usize) {
        let items = elements(raw);
        if schema["maxItems"].as_u64().is_some_and(|max| items.len() as u64 > max) {
            self.problem(raw, format!("最多 {} 項，目前有 {} 項", schema["maxItems"], items.len()), None);
        }
        if schema["minItems"].as_u64().is_some_and(|min| (items.len() as u64) < min) {
            self.problem(raw, format!("至少要有 {} 項，目前有 {} 項", schema["minItems"], items.len()), None);
        }
        let partial = std::mem::replace(&mut self.partial, false);
        for item in items {
            self.visit(item, &schema["items"], depth + 1);
        }
        self.partial = partial;
    }

    fn visit_string(&mut self, raw: &'a str, schema: &'a Value) {
        let Ok(text) = serde_json::from_str::<String>(raw) else {
            return self.problem(raw, "文字含有無效的跳脫字元".into(), None);
        };
        if text.chars().count() > MAX_STRING {
            return self.problem(raw, format!("文字超過 {MAX_STRING} 字"), None);
        }
        match schema["format"].as_str() {
            Some("color") if crate::tokens::Color::parse(&text).is_none() => {
                self.problem(raw, format!("顏色「{text}」要寫成 #RRGGBB 或 #RRGGBBAA"), None);
            }
            Some("semver") if semver::Version::parse(&text).is_err() => {
                self.problem(raw, format!("版本「{text}」要寫成 1.2.3"), None);
            }
            Some("identifier") if !is_identifier(&text) => {
                self.problem(raw, format!("ID「{text}」只能用英文字母、數字、句點、連字號與底線"), None);
            }
            Some(kind @ ("icon" | "image" | "page" | "sheet")) => {
                self.references.push(Reference {
                    kind: kind.to_owned(),
                    name: text,
                    line: line_of(self.text, raw),
                });
            }
            _ => {}
        }
    }

    fn visit_number(&mut self, raw: &'a str, schema: &'a Value) {
        let value: f64 = raw.parse().unwrap_or(f64::NAN);
        let min = schema["minimum"].as_f64().unwrap_or(f64::MIN);
        let max = schema["maximum"].as_f64().unwrap_or(f64::MAX);
        if !(min..=max).contains(&value) {
            self.problem(raw, format!("數值 {raw} 超出範圍，可用 {min} 到 {max}"), None);
        }
    }
}

pub(crate) fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 80
        && text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn noun(schema: &Value) -> &str {
    schema["x-noun"].as_str().unwrap_or("選項")
}

fn alternatives(schema: &Value) -> Option<&[Value]> {
    let options = schema["oneOf"].as_array().or_else(|| schema["anyOf"].as_array())?;
    // Documented unit variants are listed one by one, but are still a plain enum.
    options.iter().any(|o| o["const"].is_null()).then_some(options)
}

/// The names of an enum without data.
pub(crate) fn enum_names(schema: &Value) -> Option<Vec<&str>> {
    if let Some(name) = schema["const"].as_str() {
        return Some(vec![name]);
    }
    if let Some(names) = schema["enum"].as_array() {
        return names.iter().map(Value::as_str).collect();
    }
    schema["oneOf"].as_array()?.iter().map(|o| o["const"].as_str()).collect()
}

/// Every name an enum accepts, whichever way its variants are written.
pub(crate) fn variant_names<'a>(options: &[&'a Value]) -> impl Iterator<Item = &'a str> + use<'a> {
    let mut names = Vec::new();
    for option in options {
        if let Some(tag) = option["properties"]["type"]["const"].as_str() {
            names.push(tag);
        } else if let Some(list) = enum_names(option) {
            names.extend(list);
        } else if let Some(map) = option["properties"].as_object() {
            names.extend(map.keys().map(String::as_str));
        }
    }
    names.into_iter()
}

fn types(schema: &Value) -> Vec<&str> {
    match &schema["type"] {
        Value::String(one) => vec![one],
        Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn kind_of(raw: &str) -> &'static str {
    match raw.as_bytes().first() {
        Some(b'{') => "object",
        Some(b'[') => "array",
        Some(b'"') => "string",
        Some(b't' | b'f') => "boolean",
        Some(b'n') => "null",
        _ => "number",
    }
}

fn type_label(kind: &str) -> &'static str {
    match kind {
        "object" => "物件",
        "array" => "陣列",
        "string" => "文字",
        "boolean" => "true／false",
        "integer" => "整數",
        "number" => "數字",
        _ => "null",
    }
}

struct Member<'a> {
    key: String,
    /// Where to point when the key is the problem.
    at: &'a str,
    value: &'a str,
}

fn members(raw: &str) -> Vec<Member<'_>> {
    struct Members;
    impl<'de> Visitor<'de> for Members {
        type Value = Vec<Member<'de>>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("an object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some((key, value)) = map.next_entry::<Key<'de>, &'de RawValue>()? {
                let value = value.get();
                out.push(match key {
                    Key::Plain(key) => Member { key: key.to_owned(), at: key, value },
                    Key::Escaped(key) => Member { key, at: value, value },
                });
            }
            Ok(out)
        }
    }
    serde_json::Deserializer::from_str(raw).deserialize_map(Members).unwrap_or_default()
}

/// A key with escapes has no text of its own to point at.
enum Key<'a> {
    Plain(&'a str),
    Escaped(String),
}

impl<'de> serde::Deserialize<'de> for Key<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct KeyVisitor;
        impl<'de> Visitor<'de> for KeyVisitor {
            type Value = Key<'de>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a key")
            }
            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(Key::Plain(v))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Key::Escaped(v.to_owned()))
            }
        }
        d.deserialize_str(KeyVisitor)
    }
}

fn elements(raw: &str) -> Vec<&str> {
    struct Elements;
    impl<'de> Visitor<'de> for Elements {
        type Value = Vec<&'de str>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("an array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(value) = seq.next_element::<&'de RawValue>()? {
                out.push(value.get());
            }
            Ok(out)
        }
    }
    serde_json::Deserializer::from_str(raw).deserialize_seq(Elements).unwrap_or_default()
}
