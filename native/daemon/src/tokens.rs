//! Token statistics read from the logs the agent CLIs already keep.
//!
//! Counting rules, the Antigravity field numbers and its model names follow
//! tokscale-core (MIT, see `licenses/tokscale-core-MIT.txt`).

use crate::db::{DaemonStore, TokenFile};
use crate::instances::InstanceManager;
use crate::prices::PriceList;
use crate::types::{DriverKind, TokenUsageReport};
use chrono::DateTime;
use parking_lot::Mutex;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// One model response. `input` excludes cached tokens and `output` includes reasoning.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenRecord {
    /// Stable identity, so copied or replayed history counts once.
    pub key: String,
    pub at: i64,
    pub model: String,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    /// The part of `cache_write` kept for an hour, which costs more.
    pub cache_write_1h: i64,
}

impl TokenRecord {
    fn is_empty(&self) -> bool {
        self.input == 0 && self.output == 0 && self.cache_read == 0 && self.cache_write == 0
    }
}

/// A folder that holds one sign-in's logs, shared by every account that uses it.
#[derive(Debug, Clone)]
pub struct TokenSource {
    pub id: String,
    pub driver: DriverKind,
    pub root: PathBuf,
    pub label: String,
}

pub struct TokenUsageService {
    store: Arc<DaemonStore>,
    instances: Arc<InstanceManager>,
    prices: PriceList,
    scanning: Mutex<()>,
}

impl TokenUsageService {
    pub fn new(
        store: Arc<DaemonStore>,
        instances: Arc<InstanceManager>,
        price_file: PathBuf,
    ) -> Self {
        Self { store, instances, prices: PriceList::new(price_file), scanning: Mutex::new(()) }
    }

    /// Every account's log folder, plus the CLIs' own folders on this computer and T3 Code's.
    fn sources(&self) -> Vec<TokenSource> {
        let mut found: Vec<(DriverKind, PathBuf, String)> = Vec::new();
        for inst in self.instances.list() {
            if !inst.driver.supports_usage() {
                continue;
            }
            // Conversations live beside the sign-in, which `storage` lists last.
            if let Some(location) = self.instances.storage(&inst).pop() {
                found.push((inst.driver, location.path.into(), inst.display_name.clone()));
            }
        }
        let home = self.instances.host_home();
        for (driver, dir) in [
            (DriverKind::Claude, ".claude"),
            (DriverKind::Codex, ".codex"),
            (DriverKind::Antigravity, ".gemini"),
        ] {
            found.push((driver, home.join(dir), String::new()));
        }
        found.extend(t3_code_accounts(&home.join(".t3/userdata")));
        merge_sources(found)
    }

    /// Reads what changed since the last scan. Blocking: call it off the async threads.
    pub fn scan(&self) {
        let _one_at_a_time = self.scanning.lock();
        for source in self.sources() {
            scan_source(&self.store, &source);
        }
    }

    pub async fn update_prices(&self) {
        self.prices.update().await;
    }

    pub fn report(&self, days: u32) -> TokenUsageReport {
        self.store.token_usage_report(days.clamp(1, 36_500), |record| self.prices.cost(record))
    }
}

/// T3 Code gives each Antigravity account a folder named after the SHA-256 of its id. Its
/// Claude and Codex accounts use the CLIs' own folders.
fn t3_code_accounts(userdata: &Path) -> Vec<(DriverKind, PathBuf, String)> {
    let settings = fs::read(userdata.join("settings.json")).ok();
    let settings: Value =
        settings.and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default();
    let names: HashMap<String, &str> = settings["providerInstances"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, account)| {
            (format!("{:x}", Sha256::digest(id)), account["displayName"].as_str().unwrap_or(id))
        })
        .collect();
    let folders = fs::read_dir(userdata.join("providers/antigravity"));
    folders
        .into_iter()
        .flatten()
        .flatten()
        .filter(|folder| folder.path().is_dir())
        .map(|folder| {
            let name = names.get(folder.file_name().to_string_lossy().as_ref());
            let label = format!("T3 Code {}", name.unwrap_or(&"已移除的帳號"));
            (DriverKind::Antigravity, folder.path(), label)
        })
        .collect()
}

fn merge_sources(found: Vec<(DriverKind, PathBuf, String)>) -> Vec<TokenSource> {
    let mut sources: Vec<TokenSource> = Vec::new();
    for (driver, root, label) in found {
        let Ok(real) = fs::canonicalize(&root) else { continue };
        let mut id = real.to_string_lossy().into_owned();
        if cfg!(windows) {
            id = id.to_lowercase();
        }
        match sources.iter_mut().find(|s| s.driver == driver && s.id == id) {
            Some(known) if label.is_empty() || known.label.split('、').any(|l| l == label) => {}
            Some(known) => known.label = format!("{}、{label}", known.label),
            None => {
                let label = if label.is_empty() { "本機".to_owned() } else { label };
                sources.push(TokenSource { id, driver, root: real, label });
            }
        }
    }
    sources
}

fn scan_source(store: &DaemonStore, source: &TokenSource) {
    let (folders, extension): (&[&str], _) = match source.driver {
        DriverKind::Claude => (&["projects"], "jsonl"),
        DriverKind::Codex => (&["sessions", "archived_sessions"], "jsonl"),
        DriverKind::Antigravity => (
            &[
                "antigravity-cli/conversations",
                "antigravity/conversations",
                "antigravity-acp/conversations",
            ],
            "db",
        ),
        DriverKind::Opencode | DriverKind::Pi | DriverKind::Grok => return,
    };
    store.save_token_source(&source.id, source.driver, &source.label);
    let known = store.token_files(&source.id);
    let mut files = Vec::new();
    for folder in folders {
        collect_files(&source.root.join(folder), extension, &mut files);
    }
    for path in files {
        let name = path.to_string_lossy().into_owned();
        let Some(stamp) = file_stamp(&path) else { continue };
        let last = known.get(&name);
        if last.is_some_and(|f| f.stamp == stamp) {
            continue;
        }
        let parsed = match source.driver {
            DriverKind::Claude => {
                read_claude(&path, last.map_or(0, |f| f.offset)).map_err(|e| e.to_string())
            }
            DriverKind::Codex => {
                read_codex(&path).map(|records| (records, 0)).map_err(|e| e.to_string())
            }
            DriverKind::Antigravity => {
                read_antigravity(&path).map(|records| (records, 0)).map_err(|e| e.to_string())
            }
            DriverKind::Opencode | DriverKind::Pi | DriverKind::Grok => continue,
        };
        // An unreadable file stays unmarked, so the next scan tries it again.
        match parsed {
            Ok((records, offset)) => {
                store.save_token_records(source, &name, &TokenFile { stamp, offset }, &records)
            }
            Err(e) => eprintln!("[tavcode-daemon] could not read token usage from {name}: {e}"),
        }
    }
}

fn collect_files(dir: &Path, extension: &str, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() {
            collect_files(&path, extension, files);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == extension) {
            files.push(path);
        }
    }
}

/// Size and time of a log, including the side file SQLite writes to first.
fn file_stamp(path: &Path) -> Option<String> {
    let part = |path: &Path| {
        let meta = fs::metadata(path).ok()?;
        let time = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis();
        Some(format!("{}:{time}", meta.len()))
    };
    let own = part(path)?;
    let wal = part(&PathBuf::from(format!("{}-wal", path.to_string_lossy())));
    Some(format!("{own}|{}", wal.unwrap_or_default()))
}

fn timestamp(value: &Value) -> Option<i64> {
    DateTime::parse_from_rfc3339(value.as_str()?).ok().map(|t| t.timestamp_millis())
}

fn count(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0).max(0)
}

/// Drops the release date, so one model is one row: `claude-haiku-4-5-20251001`.
fn model_name(raw: &str) -> String {
    match raw.rsplit_once('-') {
        Some((name, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => name.into(),
        _ => raw.into(),
    }
}

/// Claude appends to its logs, so reading resumes after the last complete line.
fn read_claude(path: &Path, offset: u64) -> std::io::Result<(Vec<TokenRecord>, u64)> {
    let mut file = File::open(path)?;
    let mut offset = if file.metadata()?.len() < offset { 0 } else { offset };
    file.seek(SeekFrom::Start(offset))?;
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let mut records = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        reader.read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Ok((records, offset));
        }
        records.extend(claude_record(&line, path, offset));
        offset += line.len() as u64;
    }
}

fn contains(line: &[u8], needle: &[u8]) -> bool {
    line.windows(needle.len()).any(|w| w == needle)
}

fn claude_record(line: &[u8], path: &Path, offset: u64) -> Option<TokenRecord> {
    if !contains(line, b"\"usage\"") {
        return None;
    }
    let entry: Value = serde_json::from_slice(line).ok()?;
    let message = &entry["message"];
    let usage = message["usage"].as_object()?;
    let model = message["model"].as_str()?;
    if entry["type"] != "assistant" || model == "<synthetic>" {
        return None;
    }
    let tokens = |name: &str| usage.get(name).map_or(0, count);
    // One response is written several times while it streams.
    let key = match (message["id"].as_str(), entry["requestId"].as_str()) {
        (Some(id), Some(request)) => format!("{id}:{request}"),
        (Some(id), None) => id.to_owned(),
        _ => format!("{}:{offset}", path.to_string_lossy()),
    };
    Some(TokenRecord {
        key,
        at: timestamp(&entry["timestamp"])?,
        model: model_name(model),
        input: tokens("input_tokens"),
        output: tokens("output_tokens"),
        cache_read: tokens("cache_read_input_tokens"),
        cache_write: tokens("cache_creation_input_tokens"),
        cache_write_1h: usage
            .get("cache_creation")
            .map_or(0, |parts| count(&parts["ephemeral_1h_input_tokens"])),
    })
    .filter(|r| !r.is_empty())
}

#[derive(Clone, Copy, PartialEq)]
struct CodexTotals {
    input: i64,
    output: i64,
    cached: i64,
    written: i64,
}

impl CodexTotals {
    fn read(usage: &Value) -> Option<Self> {
        usage.is_object().then(|| Self {
            input: count(&usage["input_tokens"]),
            output: count(&usage["output_tokens"]),
            cached: count(&usage["cached_input_tokens"]),
            written: count(&usage["cache_write_input_tokens"]),
        })
    }

    fn sum(&self) -> i64 {
        self.input.saturating_add(self.output)
    }
}

/// The creation time inside a version 7 UUID, which sorts as text.
fn uuid_time(id: &str) -> Option<String> {
    let hex: String = id.chars().filter(|c| *c != '-').collect();
    (hex.len() == 32 && hex.as_bytes()[12] == b'7').then(|| hex[..12].to_owned())
}

/// Codex reports each response together with a running total. The total identifies
/// the response; the response's own numbers are what gets counted.
fn read_codex(path: &Path) -> std::io::Result<Vec<TokenRecord>> {
    let mut reader = BufReader::with_capacity(1 << 16, File::open(path)?);
    let mut records = Vec::new();
    let mut session = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    // A forked session starts by repeating its parent's history.
    let mut replaying: Option<String> = None;
    let mut model = String::new();
    let mut previous: Option<CodexTotals> = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let relevant: [&[u8]; 4] =
            [b"\"token_count\"", b"\"turn_context\"", b"\"session_meta\"", b"\"task_started\""];
        // The type is at the start of the line; conversations can be very long.
        let head = &line[..line.len().min(400)];
        if !relevant.iter().any(|name| contains(head, name)) {
            continue;
        }
        let Ok(entry) = serde_json::from_slice::<Value>(&line) else { continue };
        let payload = &entry["payload"];
        match (entry["type"].as_str(), payload["type"].as_str()) {
            (Some("session_meta"), _) => {
                let Some(id) = payload["id"].as_str() else { continue };
                let parent = payload["forked_from_id"].as_str().filter(|p| !p.is_empty()).or_else(|| {
                    payload.pointer("/source/subagent/thread_spawn/parent_thread_id").and_then(Value::as_str)
                });
                // The parent's own header can follow inside the repeated history.
                if replaying.is_none() && records.is_empty() {
                    session = parent.unwrap_or(id).to_owned();
                    replaying = parent.map(|_| id.to_owned());
                }
            }
            (Some("turn_context"), _) | (_, Some("task_started")) => {
                if let Some(name) = payload["model"].as_str() {
                    model = name.to_owned();
                }
                if let Some(child) = &replaying {
                    let turn = payload["turn_id"].as_str().and_then(uuid_time);
                    let own = match (turn, uuid_time(child)) {
                        (Some(turn), Some(child)) => turn >= child,
                        _ => entry["type"] == "turn_context",
                    };
                    if own {
                        replaying = None;
                    }
                }
            }
            (_, Some("token_count")) => {
                let info = &payload["info"];
                let total = CodexTotals::read(&info["total_token_usage"]);
                let last = CodexTotals::read(&info["last_token_usage"]);
                if replaying.is_some() {
                    previous = total.or(previous);
                    continue;
                }
                let (Some(used), Some(at)) = (last.or(total), timestamp(&entry["timestamp"])) else {
                    continue;
                };
                if let (Some(total), Some(before)) = (total, previous) {
                    // Repeated, or slightly out of order: this response was counted already.
                    let late = total.sum() < before.sum() && total.sum() * 100 >= before.sum() * 98;
                    if total == before || late {
                        continue;
                    }
                }
                let cached = used.cached.min(used.input);
                let written = used.written.min(used.input - cached);
                let id = total.map_or_else(
                    || format!("{at}:{}:{}", used.input, used.output),
                    |t| format!("{}:{}:{}", t.input, t.output, t.cached),
                );
                let record = TokenRecord {
                    key: format!("{session}:{id}"),
                    at,
                    model: if model.is_empty() { "unknown".into() } else { model.clone() },
                    input: used.input - cached - written,
                    output: used.output,
                    cache_read: cached,
                    cache_write: written,
                    cache_write_1h: 0,
                };
                if !record.is_empty() {
                    previous = total.or(previous);
                    records.push(record);
                }
            }
            _ => {}
        }
    }
    Ok(records)
}

/// Antigravity keeps each conversation in a database of undocumented protobuf
/// messages: `gen_metadata` has one row per response, `steps` has the times.
fn read_antigravity(path: &Path) -> rusqlite::Result<Vec<TokenRecord>> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(std::time::Duration::from_secs(2))?;
    let has_table = |name: &str| {
        db.query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1", [name], |_| Ok(()))
            .map(|_| true)
            .or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(false) } else { Err(e) })
    };
    if !has_table("gen_metadata")? {
        return Ok(Vec::new());
    }

    let mut started = None;
    if has_table("trajectory_metadata_blob")? {
        let mut rows = db.prepare("SELECT data FROM trajectory_metadata_blob LIMIT 1")?;
        let mut rows = rows.query([])?;
        if let Some(row) = rows.next()? {
            started = row.get::<_, Vec<u8>>(0).ok().and_then(|b| proto_time(proto_bytes(&b, 2)?));
        }
    }
    let started = started.or_else(|| {
        let modified = fs::metadata(path).ok()?.modified().ok()?;
        i64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
    });

    let mut by_response: HashMap<Vec<u8>, i64> = HashMap::new();
    let mut by_index: HashMap<i64, i64> = HashMap::new();
    if has_table("steps")? {
        let mut steps =
            db.prepare("SELECT metadata FROM steps WHERE step_type = 15 AND metadata IS NOT NULL")?;
        let mut rows = steps.query([])?;
        while let Some(row) = rows.next()? {
            let Ok(meta) = row.get::<_, Vec<u8>>(0) else { continue };
            let Some(at) = proto_bytes(&meta, 1).and_then(proto_time) else { continue };
            if let Some(id) = proto_bytes(&meta, 9).and_then(|m| proto_bytes(m, 11)) {
                by_response.insert(id.to_vec(), at);
            }
            if let Some(index) = proto_bytes(&meta, 20).and_then(|m| proto_int(m, 3)) {
                by_index.insert(index, at);
            }
        }
    }

    let conversation = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut records = Vec::new();
    let mut seen = HashSet::new();
    let mut query = db.prepare("SELECT idx, data FROM gen_metadata ORDER BY idx")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let index = row.get::<_, Option<i64>>(0)?.unwrap_or(-1);
        let Ok(data) = row.get::<_, Vec<u8>>(1) else { continue };
        let Some(chat) = proto_bytes(&data, 1) else { continue };
        let Some(usage) = proto_bytes(chat, 4) else { continue };
        let tokens = |field| proto_int(usage, field).unwrap_or(0);
        let response = proto_bytes(usage, 11).filter(|id| !id.is_empty());
        let at = proto_bytes(chat, 9)
            .and_then(|m| proto_time(proto_bytes(m, 4)?))
            .or_else(|| by_response.get(response?).copied())
            .or_else(|| by_index.get(&index).copied())
            .or(started);
        let Some(at) = at else { continue };
        let key = match response {
            Some(id) => String::from_utf8_lossy(id).into_owned(),
            None => format!("{conversation}:{index}"),
        };
        let record = TokenRecord {
            at,
            model: antigravity_model(chat),
            input: tokens(2),
            output: tokens(3).max(tokens(9).saturating_add(tokens(10))),
            cache_read: tokens(5),
            cache_write: tokens(4),
            cache_write_1h: 0,
            key: key.clone(),
        };
        if !record.is_empty() && seen.insert(key) {
            records.push(record);
        }
    }
    Ok(records)
}

fn antigravity_model(chat: &[u8]) -> String {
    let name = proto_text(chat, 19).or_else(|| {
        proto_fields(chat).find_map(|(field, value)| match value {
            Wire::Bytes(entry) if field == 20 && proto_text(entry, 1) == Some("model_enum") => {
                proto_text(entry, 2)
            }
            _ => None,
        })
    });
    let Some(name) = name else { return "unknown".into() };
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "model_placeholder_m26" => "claude-opus-4-6",
        "model_placeholder_m35" => "claude-sonnet-4-6",
        "model_placeholder_m16" | "model_placeholder_m36" | "model_placeholder_m37"
        | "gemini-pro-default" | "gemini-pro-agent" | "gemini-3.1-pro-high" | "gemini-3.1-pro-low" => {
            "gemini-3.1-pro"
        }
        "model_placeholder_m18" | "model_placeholder_m47" | "model_placeholder_m84"
        | "gemini-3-flash" | "gemini-3-flash-c" => "gemini-3-flash-preview",
        "model_placeholder_m132" | "model_placeholder_m133" | "gemini-3-flash-agent"
        | "gemini-3-flash-a" | "gemini-3-flash-b" => "gemini-3.5-flash-high",
        "model_placeholder_m20" | "gemini-3.5-flash-low" => "gemini-3.5-flash-medium",
        "model_placeholder_m187" => "gemini-3.5-flash-extra-low",
        "model_placeholder_m318" | "model_placeholder_m322" | "gemini-3.8-flash-control"
        | "gemini-3.8-flash-high" | "gemini-3.8-flash-low" | "gemini-3.8-flash-tiered"
        | "gemini-3.8-flash-n" => "gemini-3.8-flash",
        "gemini-3-pro-high" | "gemini-3-pro-low" => "gemini-3-pro",
        "gemini-flash-worker-agy" => "gemini-4-hydrogen",
        "gemini-pro-orchestrator-neon" => "gemini-4-neon",
        // An internal number says nothing to the reader, and guessing would be wrong.
        other if other.starts_with("model_placeholder_") => "unknown",
        _ => {
            return match without_level(&model_name(name)) {
                "gemini-helium" => "gemini-4-helium".into(),
                model => model.into(),
            };
        }
    }
    .into()
}

/// Newer names carry the thinking level or a rollout group: `gemini-4-neon-tiered-high`.
fn without_level(name: &str) -> &str {
    if !["gemini-4-", "gemini-helium", "claude-"].iter().any(|family| name.starts_with(family)) {
        return name;
    }
    let mut model = name;
    for endings in [&["-extra-low", "-low", "-medium", "-xhigh", "-high"][..], &["-tiered", "-control"]] {
        model = endings.iter().find_map(|end| model.strip_suffix(end)).unwrap_or(model);
    }
    model
}

#[test]
fn thinking_levels_are_one_model() {
    for (name, model) in [
        ("gemini-4-hydrogen-tiered-high", "gemini-4-hydrogen"),
        ("gemini-4-neon-control", "gemini-4-neon"),
        ("gemini-helium-tiered-xhigh", "gemini-helium"),
        ("claude-opus-5-5-high", "claude-opus-5-5"),
        ("gemini-4-carbon", "gemini-4-carbon"),
        ("gemini-3.5-flash-high", "gemini-3.5-flash-high"),
    ] {
        assert_eq!(without_level(name), model);
    }
}

enum Wire<'a> {
    Int(u64),
    Bytes(&'a [u8]),
    Fixed,
}

fn proto_varint(buf: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = buf.split_first()?;
        *buf = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// The fields of one protobuf message. Stops at the first malformed byte.
fn proto_take<'a>(buf: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (head, rest) = buf.split_at_checked(len)?;
    *buf = rest;
    Some(head)
}

fn proto_fields(mut buf: &[u8]) -> impl Iterator<Item = (u64, Wire<'_>)> {
    std::iter::from_fn(move || {
        let tag = proto_varint(&mut buf)?;
        let value = match tag & 7 {
            0 => Wire::Int(proto_varint(&mut buf)?),
            1 => proto_take(&mut buf, 8).map(|_| Wire::Fixed)?,
            2 => {
                let len = usize::try_from(proto_varint(&mut buf)?).ok()?;
                Wire::Bytes(proto_take(&mut buf, len)?)
            }
            5 => proto_take(&mut buf, 4).map(|_| Wire::Fixed)?,
            _ => return None,
        };
        Some((tag >> 3, value))
    })
}

fn proto_bytes(buf: &[u8], field: u64) -> Option<&[u8]> {
    proto_fields(buf).find_map(|(found, value)| match value {
        Wire::Bytes(bytes) if found == field => Some(bytes),
        _ => None,
    })
}

fn proto_int(buf: &[u8], field: u64) -> Option<i64> {
    proto_fields(buf).find_map(|(found, value)| match value {
        Wire::Int(n) if found == field => Some(i64::try_from(n).unwrap_or(0)),
        _ => None,
    })
}

fn proto_text(buf: &[u8], field: u64) -> Option<&str> {
    let text = std::str::from_utf8(proto_bytes(buf, field)?).ok()?.trim();
    (!text.is_empty()).then_some(text)
}

fn proto_time(buf: &[u8]) -> Option<i64> {
    let millis = proto_int(buf, 1)?.checked_mul(1000)?;
    let millis = millis.checked_add(proto_int(buf, 2).unwrap_or(0) / 1_000_000)?;
    (millis > 0).then_some(millis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn lines(path: &Path, rows: &[Value]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        for row in rows {
            writeln!(file, "{row}").unwrap();
        }
    }

    fn claude(id: &str, output: i64) -> Value {
        json!({"type":"assistant","requestId":"r","timestamp":chrono::Utc::now().to_rfc3339(),"message":{
            "id":id,"model":"claude-haiku-4-5-20251001",
            "usage":{"input_tokens":3,"output_tokens":output,"cache_read_input_tokens":100,"cache_creation_input_tokens":7}}})
    }

    fn source(driver: DriverKind, root: &Path) -> TokenSource {
        merge_sources(vec![(driver, root.into(), "Work".into())]).remove(0)
    }

    #[test]
    fn claude_counts_streamed_and_copied_responses_once_and_keeps_deleted_logs() {
        let dir = tempfile::tempdir().unwrap();
        let store = DaemonStore::open(&dir.path().join("t.db")).unwrap();
        let root = dir.path().join("claude");
        let log = root.join("projects/p/a.jsonl");
        lines(&log, &[claude("m1", 1), claude("m1", 50)]);
        lines(&root.join("projects/p/sub/copy.jsonl"), &[claude("m1", 50)]);
        let src = source(DriverKind::Claude, &root);
        scan_source(&store, &src);
        lines(&log, &[claude("m2", 5)]);
        // A half-written line waits for the next scan.
        write!(fs::OpenOptions::new().append(true).open(&log).unwrap(), "{{\"type\":").unwrap();
        scan_source(&store, &src);
        fs::remove_file(&log).unwrap();
        scan_source(&store, &src);

        let report = store.token_usage_report(7, |_| None);
        assert_eq!(report.rows.len(), 1);
        let row = &report.rows[0];
        assert_eq!((row.input, row.output, row.cache_read, row.cache_write), (6, 55, 200, 14));
        assert_eq!((row.model.as_str(), row.account.as_str()), ("claude-haiku-4-5", "Work"));
        assert_eq!(row.day, report.today);
    }

    #[test]
    fn accounts_sharing_a_folder_are_one_source() {
        let dir = tempfile::tempdir().unwrap();
        let at = |label: &str| (DriverKind::Claude, dir.path().to_path_buf(), label.to_owned());
        let merged = merge_sources(vec![
            at("A"), at("B"), at("A"), at(""),
            (DriverKind::Claude, dir.path().join("missing"), "C".into()),
        ]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].label, "A、B");
    }

    #[test]
    fn t3_code_folders_are_named_after_their_accounts() {
        let dir = tempfile::tempdir().unwrap();
        assert!(t3_code_accounts(dir.path()).is_empty());
        let settings = json!({"providerInstances":{"antigravity_2":{"displayName":"nice"}}});
        fs::write(dir.path().join("settings.json"), settings.to_string()).unwrap();
        for id in ["antigravity_2", "gone"] {
            let folder = format!("{:x}", Sha256::digest(id));
            fs::create_dir_all(dir.path().join("providers/antigravity").join(folder)).unwrap();
        }
        let mut labels: Vec<_> =
            t3_code_accounts(dir.path()).into_iter().map(|(_, _, label)| label).collect();
        labels.sort();
        assert_eq!(labels, ["T3 Code nice", "T3 Code 已移除的帳號"]);
    }

    #[test]
    fn codex_skips_repeats_and_history_copied_into_a_fork() {
        let usage = |input: i64, output: i64, cached: i64| {
            json!({"input_tokens":input,"output_tokens":output,"cached_input_tokens":cached})
        };
        let tokens = |total: Value, last: Value| json!({
            "type":"event_msg","timestamp":"2026-12-30T01:00:00Z",
            "payload":{"type":"token_count","info":{"total_token_usage":total,"last_token_usage":last}}});
        let turn = |id: &str| json!({"type":"turn_context","payload":{"turn_id":id,"model":"gpt-x"}});
        let first = tokens(usage(100, 10, 80), usage(100, 10, 80));
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("parent.jsonl");
        let parent_id = "019b0000-0000-7000-8000-000000000000";
        lines(&parent, &[
            json!({"type":"session_meta","payload":{"id":parent_id}}), turn("t"),
            first.clone(), first.clone(), tokens(usage(250, 30, 180), usage(150, 20, 100)),
        ]);
        let records = read_codex(&parent).unwrap();
        let counts: Vec<_> = records.iter().map(|r| (r.input, r.output, r.cache_read)).collect();
        assert_eq!(counts, [(20, 10, 80), (50, 20, 100)]);

        let child = dir.path().join("child.jsonl");
        lines(&child, &[
            json!({"type":"session_meta","payload":{"id":"019b1111-0000-7000-8000-000000000000","forked_from_id":parent_id}}),
            turn("019b0000-1111-7000-8000-000000000000"), first,
            turn("019b1111-0001-7000-8000-000000000000"), tokens(usage(400, 35, 300), usage(300, 25, 220)),
        ]);
        let records = read_codex(&child).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!((records[0].input, records[0].output), (80, 25));
    }

    fn int(field: u64, mut value: u64) -> Vec<u8> {
        let mut out = vec![(field << 3) as u8];
        if field >= 16 {
            out = vec![(field << 3) as u8 | 0x80, (field >> 4) as u8];
        }
        while value >= 0x80 {
            out.push(value as u8 | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
        out
    }

    fn bytes(field: u64, value: &[u8]) -> Vec<u8> {
        let mut out = int(field, value.len() as u64);
        out[0] |= 2;
        out.extend(value);
        out
    }

    #[test]
    fn antigravity_reads_tokens_model_and_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE gen_metadata(idx INTEGER, data BLOB); CREATE TABLE steps(step_type INTEGER, metadata BLOB);").unwrap();
        let usage = [int(1, 1318), int(2, 900), int(3, 60), int(5, 4000), int(9, 20), int(10, 40), bytes(11, b"resp")].concat();
        let tag = [bytes(1, b"model_enum"), bytes(2, b"MODEL_PLACEHOLDER_M318")].concat();
        let row = bytes(1, &[bytes(4, &usage), bytes(20, &tag)].concat());
        let step = [bytes(1, &int(1, 1_798_000_000)), bytes(9, &bytes(11, b"resp"))].concat();
        for index in 0..2 {
            db.execute("INSERT INTO gen_metadata VALUES (?1, ?2)", rusqlite::params![index, row]).unwrap();
        }
        db.execute("INSERT INTO gen_metadata VALUES (9, x'0AFFFF')", []).unwrap();
        db.execute("INSERT INTO steps VALUES (15, ?1)", [step]).unwrap();
        assert_eq!(read_antigravity(&path).unwrap(), [TokenRecord {
            key: "resp".into(), at: 1_798_000_000_000, model: "gemini-3.8-flash".into(),
            input: 900, output: 60, cache_read: 4000, cache_write: 0, cache_write_1h: 0,
        }]);
    }
}
