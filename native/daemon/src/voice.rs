use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::{json, Value};

pub fn normalize_audio_mime_type(mime_type: &str) -> String {
    let base = mime_type
        .split(';')
        .next()
        .unwrap_or("audio/webm")
        .trim()
        .to_ascii_lowercase();
    if base.is_empty() || !base.starts_with("audio/") {
        "audio/webm".to_string()
    } else {
        base
    }
}

pub fn build_gemini_generate_content_url(base_url: &str, model: &str) -> String {
    let clean_base = if base_url.trim().is_empty() {
        "https://generativelanguage.googleapis.com/v1beta"
    } else {
        base_url.trim().trim_end_matches('/')
    };
    if clean_base.contains(":generateContent") {
        return clean_base.to_string();
    }
    let raw_model = if model.trim().is_empty() {
        "gemini-2.5-flash"
    } else {
        model.trim()
    };
    let clean_model = raw_model.strip_prefix("models/").unwrap_or(raw_model);
    let encoded: String = clean_model
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
                c.to_string()
            } else {
                utf8_percent_encode(&c.to_string(), NON_ALPHANUMERIC).to_string()
            }
        })
        .collect();
    format!("{clean_base}/models/{encoded}:generateContent")
}

pub fn build_gemini_thinking_config(model: &str, level: &str) -> Option<Value> {
    let normalized = model.to_ascii_lowercase();
    if normalized.contains("gemini-3") {
        let lvl = match level {
            "off" | "minimal" => "MINIMAL",
            "low" => "LOW",
            "medium" => "MEDIUM",
            "high" => "HIGH",
            _ => return None,
        };
        return Some(json!({ "thinkingLevel": lvl }));
    }

    let budget = match level {
        "off" => 0,
        "minimal" => 512,
        "low" => 1024,
        "medium" => 4096,
        "high" => 8192,
        _ => return None,
    };
    Some(json!({ "thinkingBudget": budget }))
}

pub fn extract_gemini_transcript_text(payload: &Value) -> String {
    let parts = payload
        .get("candidates")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array());
    let Some(parts) = parts else {
        return String::new();
    };
    let mut out = String::new();
    for p in parts {
        if p.get("thought").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
            out.push_str(t);
        }
    }
    out.trim().to_string()
}

pub async fn transcribe_audio_with_gemini(
    base_url: &str,
    api_key: &str,
    model: &str,
    thinking_level: &str,
    prompt: &str,
    audio_base64: &str,
    mime_type: &str,
    allow_empty: bool,
) -> Result<String, String> {
    let key = api_key.trim();
    let url = build_gemini_generate_content_url(base_url, model);
    if key.is_empty() && !url.contains("?key=") && !url.contains("&key=") {
        return Err("尚未設定語音輸入 Gemini API Key，請先到「設定 → 語音輸入」設定".to_string());
    }

    let prompt_text = if prompt.trim().is_empty() {
        "請將這段語音精準轉錄為文字，保留專有名詞與技術術語，直接輸出純文字。"
    } else {
        prompt.trim()
    };

    let mut body = json!({
        "contents": [{
            "role": "user",
            "parts": [
                { "text": prompt_text },
                {
                    "inlineData": {
                        "mimeType": normalize_audio_mime_type(mime_type),
                        "data": audio_base64,
                    }
                }
            ]
        }]
    });
    if let Some(tc) = build_gemini_thinking_config(model, thinking_level) {
        body.as_object_mut()
            .unwrap()
            .insert("generationConfig".to_string(), json!({ "thinkingConfig": tc }));
    }

    let client = reqwest::Client::new();
    let mut req = client.post(&url).json(&body);
    if !key.is_empty() {
        req = req.header("x-goog-api-key", key);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let parsed: Option<Value> = serde_json::from_str(&text).ok();

    if !status.is_success() {
        let api_err = parsed
            .as_ref()
            .and_then(|v| v.get("error"))
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .map(String::from);
        let preview: String = text.chars().take(180).collect();
        return Err(api_err.unwrap_or_else(|| format!("Gemini API 錯誤 ({}): {}", status.as_u16(), preview)));
    }

    let transcript = parsed
        .as_ref()
        .map(extract_gemini_transcript_text)
        .unwrap_or_default();
    if transcript.is_empty() && !allow_empty {
        return Err("未辨識到語音內容".to_string());
    }
    Ok(transcript)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_mime_and_builds_gemini_url() {
        assert_eq!(normalize_audio_mime_type("audio/webm;codecs=opus"), "audio/webm");
        assert_eq!(normalize_audio_mime_type("audio/wav"), "audio/wav");
        assert_eq!(normalize_audio_mime_type(""), "audio/webm");
        assert_eq!(
            build_gemini_generate_content_url("", "gemini-2.5-flash"),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent"
        );
    }

    #[test]
    fn extracts_non_thought_transcript() {
        let payload = json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "text": "thinking...", "thought": true },
                        { "text": "第一段文字" }
                    ]
                }
            }]
        });
        assert_eq!(extract_gemini_transcript_text(&payload), "第一段文字");
    }
}
