use crate::types::ThemeJsonV1;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeRecord {
    pub id: String,
    pub source: String, // "user" | "external" | "imported"
    pub file_path: String,
    pub theme: ThemeJsonV1,
}

pub fn is_valid_theme_json_v1(val: &Value) -> Option<ThemeJsonV1> {
    let obj = val.as_object()?;
    if obj.get("version").and_then(|v| v.as_u64()) != Some(1) {
        return None;
    }
    let name = obj.get("name").and_then(|v| v.as_str())?;
    if name.trim().is_empty() {
        return None;
    }
    let appearance = obj.get("appearance").and_then(|v| v.as_str())?;
    if appearance != "light" && appearance != "dark" {
        return None;
    }
    if !obj.get("colors").map(|v| v.is_object()).unwrap_or(false) {
        return None;
    }
    serde_json::from_value(val.clone()).ok()
}

pub fn slugify_theme_id(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut prev_dash = false;
    for ch in lower.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "custom-theme".to_string()
    } else {
        trimmed.to_string()
    }
}

pub struct ThemeManager {
    themes_dir: PathBuf,
    extra_dirs: Vec<PathBuf>,
}

impl ThemeManager {
    pub fn new(themes_dir: PathBuf, extra_dirs: Vec<PathBuf>) -> Self {
        Self {
            themes_dir,
            extra_dirs,
        }
    }

    pub fn list(&self) -> Vec<ThemeRecord> {
        let mut by_id: HashMap<String, ThemeRecord> = HashMap::new();
        for dir in &self.extra_dirs {
            self.scan_dir(dir, "external", &mut by_id);
        }
        self.scan_dir(&self.themes_dir, "user", &mut by_id);
        let mut list: Vec<ThemeRecord> = by_id.into_values().collect();
        list.sort_by(|a, b| a.theme.name.to_lowercase().cmp(&b.theme.name.to_lowercase()));
        list
    }

    pub fn get(&self, id: &str) -> Option<ThemeRecord> {
        self.list().into_iter().find(|t| t.id == id)
    }

    /// Removes an imported theme. One that is already gone counts as removed.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let file = self.themes_dir.join(format!("{}.json", slugify_theme_id(id)));
        match fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }

    pub fn import_theme(
        &self,
        input: &Value,
        id_override: Option<&str>,
    ) -> Result<ThemeRecord, String> {
        let theme = is_valid_theme_json_v1(input).ok_or_else(|| {
            "Invalid Theme JSON v1: requires version=1, name, appearance ('light'|'dark'), and colors object"
                .to_string()
        })?;
        let id = slugify_theme_id(id_override.unwrap_or(&theme.name));
        fs::create_dir_all(&self.themes_dir).map_err(|e| e.to_string())?;
        let file_path = self.themes_dir.join(format!("{id}.json"));
        let content = serde_json::to_string_pretty(&theme).map_err(|e| e.to_string())?;
        fs::write(&file_path, content).map_err(|e| e.to_string())?;
        Ok(ThemeRecord {
            id,
            source: "imported".to_string(),
            file_path: file_path.to_string_lossy().into_owned(),
            theme,
        })
    }

    fn scan_dir(&self, dir: &Path, source: &str, target: &mut HashMap<String, ThemeRecord>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("json"))
                .unwrap_or(false)
            {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let Some(theme) = is_valid_theme_json_v1(&val) else {
                continue;
            };
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("theme")
                .to_lowercase();
            target.insert(
                id.clone(),
                ThemeRecord {
                    id,
                    source: source.to_string(),
                    file_path: path.to_string_lossy().into_owned(),
                    theme,
                },
            );
        }
    }
}
