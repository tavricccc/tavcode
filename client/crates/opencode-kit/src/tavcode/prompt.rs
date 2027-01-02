//! Converts a composer [`Prompt`] into the daemon's [`SendMessageInput`], uploading any inline
//! bytes through `/api/uploads/temp` and keeping path attachments out of the text body.

use std::collections::HashSet;

use base64::Engine as _;
use tavcode_client_core::api::ApiClient;
use tavcode_client_core::protocol::{AttachmentInput, RuntimeMode, SendMessageInput, ThinkingLevel};

use super::link::map_api_error;
use super::media;
use crate::model::Delivery;
use crate::prompt::{FileInput, PathAttachment, Prompt, format_attachment_reference};
use crate::wire_error::WireError;

/// Strips `Attached file: ...` reference lines generated for `refs` from `text` so path
/// attachments sent in `SendMessageInput.attachments` are not duplicated in the text.
pub(super) fn strip_attachment_lines(text: &str, refs: &[PathAttachment]) -> String {
    if refs.is_empty() {
        return text.to_owned();
    }
    let generated: HashSet<String> = refs.iter().map(format_attachment_reference).collect();
    let kept: Vec<&str> = text.lines().filter(|line| !generated.contains(*line)).collect();
    kept.join("\n").trim_end_matches('\n').to_owned()
}

/// Decodes a `data:<mime>;base64,<payload>` URL into `(mime, bytes)`.
fn decode_data_url(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, b64) = rest.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?.trim();
    let mime = if mime.is_empty() { "application/octet-stream" } else { mime };
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    Some((mime.to_owned(), bytes))
}

fn decode_file_uri(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut raw = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            raw.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        raw.push(bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8(raw).unwrap_or_else(|_| rest.to_owned());
    #[cfg(windows)]
    let decoded = if decoded.starts_with('/') && decoded.as_bytes().get(2) == Some(&b':') {
        decoded[1..].to_owned()
    } else {
        decoded
    };
    Some(decoded)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Builds the prompt text for `SendMessageInput`: slash commands become `/<cmd> <args>`, and
/// `Attached file:` lines for `prompt.attachments` are stripped.
pub(super) fn content_for(prompt: &Prompt) -> String {
    let body = strip_attachment_lines(&prompt.text, &prompt.attachments);
    match prompt.command.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(cmd) => {
            let cmd = cmd.strip_prefix('/').unwrap_or(cmd);
            if body.trim().is_empty() {
                format!("/{cmd}")
            } else {
                format!("/{cmd} {body}")
            }
        }
        None => body,
    }
}

/// Builds a [`SendMessageInput`] from `prompt` and already-resolved `attachments`.
///
/// Account, model, thinking level, and runtime mode are attached only when the prompt is not
/// queued (a queued prompt must not reconfigure the turn it waits behind).
pub(super) fn build_input(
    prompt: &Prompt,
    attachments: Vec<AttachmentInput>,
    include_selection: bool,
) -> SendMessageInput {
    let is_queue = prompt.delivery == Some(Delivery::Queue);
    let apply_choice = include_selection && !is_queue;
    let mode = match prompt.delivery {
        Some(Delivery::Queue) => Some("queue".to_owned()),
        Some(Delivery::Steer) => Some("steer".to_owned()),
        None => None,
    };
    let (provider_instance_id, model, thinking_level) = if apply_choice {
        match &prompt.model {
            Some(m) => (
                (!m.provider.is_empty()).then(|| m.provider.clone()),
                (!m.id.is_empty()).then(|| m.id.clone()),
                ThinkingLevel::from_str_opt(&m.variant),
            ),
            None => (None, None, None),
        }
    } else {
        (None, None, None)
    };
    let runtime_mode = if apply_choice {
        prompt.agent.as_deref().and_then(RuntimeMode::from_str_opt)
    } else {
        None
    };

    SendMessageInput {
        id: prompt.id.clone(),
        content: content_for(prompt),
        expected_selection: None,
        attachments: (!attachments.is_empty()).then_some(attachments),
        model,
        thinking_level,
        runtime_mode,
        provider_instance_id,
        mode,
    }
}

/// Uploads inline attachments via `upload_temp_file` and resolves all file/path attachments to
/// daemon [`AttachmentInput`] entries.
pub(super) async fn resolve_attachments(
    api: &ApiClient,
    prompt: &Prompt,
) -> Result<Vec<AttachmentInput>, WireError> {
    let mut out = Vec::with_capacity(prompt.attachments.len() + prompt.files.len());
    for pa in &prompt.attachments {
        if pa.path.is_empty() {
            continue;
        }
        let mime = if pa.mime.is_empty() { "application/octet-stream" } else { pa.mime.as_str() };
        out.push(AttachmentInput {
            name: pa.name.clone(),
            mime_type: mime.to_owned(),
            data_url: None,
            path: Some(pa.path.clone()),
        });
    }
    for file in &prompt.files {
        if let Some(att) = resolve_file_input(api, file).await? {
            out.push(att);
        }
    }
    Ok(out)
}

async fn resolve_file_input(
    api: &ApiClient,
    file: &FileInput,
) -> Result<Option<AttachmentInput>, WireError> {
    if let Some(inline) = &file.inline {
        let name = if file.name.is_empty() { "attachment" } else { file.name.as_str() };
        let mime = if inline.mime.is_empty() { "application/octet-stream" } else { inline.mime.as_str() };
        let resp = api
            .upload_temp_file(name, mime, inline.bytes.to_vec(), None, |_| {})
            .await
            .map_err(|e| map_api_error("POST", "/api/uploads/temp", e))?;
        let Some(uploaded) = resp.files.into_iter().next() else {
            return Ok(None);
        };
        return Ok(Some(AttachmentInput {
            name: uploaded.name,
            mime_type: uploaded.mime_type,
            data_url: None,
            path: Some(uploaded.path),
        }));
    }
    if let Some((mime, bytes)) = decode_data_url(&file.uri) {
        let name = if file.name.is_empty() { "attachment" } else { file.name.as_str() };
        let resp = api
            .upload_temp_file(name, &mime, bytes, None, |_| {})
            .await
            .map_err(|e| map_api_error("POST", "/api/uploads/temp", e))?;
        let Some(uploaded) = resp.files.into_iter().next() else {
            return Ok(None);
        };
        return Ok(Some(AttachmentInput {
            name: uploaded.name,
            mime_type: uploaded.mime_type,
            data_url: None,
            path: Some(uploaded.path),
        }));
    }
    if let Some(hash) = crate::model::media_hash(&file.uri) {
        if let Some(src) = media::source(hash) {
            return Ok(Some(AttachmentInput {
                name: file.name.clone(),
                mime_type: file.mime.clone().unwrap_or_else(|| "application/octet-stream".into()),
                data_url: None,
                path: Some(src.path),
            }));
        }
        return Ok(None);
    }
    if let Some(path) = decode_file_uri(&file.uri) {
        return Ok(Some(AttachmentInput {
            name: file.name.clone(),
            mime_type: file.mime.clone().unwrap_or_else(|| "application/octet-stream".into()),
            data_url: None,
            path: Some(path),
        }));
    }
    if !file.uri.is_empty() {
        return Ok(Some(AttachmentInput {
            name: file.name.clone(),
            mime_type: file.mime.clone().unwrap_or_else(|| "application/octet-stream".into()),
            data_url: None,
            path: Some(file.uri.clone()),
        }));
    }
    Ok(None)
}
