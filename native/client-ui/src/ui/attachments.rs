//! Files added to a message: uploading them, their place in the text, and keeping them with drafts.

use super::{TavcodeApp, UiSignal, composer_key, drawer};
use crate::protocol::{AttachmentInput, WithdrawnMessage};
use crate::ui_state::{DraftAttachments, DraftFile};
use crate::text_input::retain_attachments;
use crate::voice::encode_base64;
use gpui::Context;
use std::path::PathBuf;

enum Upload { File(PathBuf, u64), Image(gpui::Image) }

const MAX_BYTES: u64 = 100 * 1024 * 1024;

/// Stands for an uploaded file in the text. The input shows its name instead.
pub fn attachment_marker(id: u64) -> String {
    format!("【附件 {id}】")
}

/// A path as the message shows it (`formatInlineFileToken`).
pub fn file_token(path: &str, name: &str) -> String {
    let odd = |c: char| c.is_whitespace() || "%()，。；（）'`".contains(c);
    let has_ext = std::path::Path::new(path).extension().is_some();
    if has_ext && !path.contains(odd) {
        return path.to_owned();
    }
    let path = path.replace('\\', "/");
    let encoded: Vec<_> = path
        .trim_start_matches('/')
        .split('/')
        .enumerate()
        .map(|(i, part)| {
            let drive = i == 0 && part.len() == 2 && part.ends_with(':');
            if drive { part.to_owned() } else { crate::api::encode_segment(part).replace('+', "%20") }
        })
        .collect();
    format!("[{}](file:///{})", name.replace(['[', ']'], ""), encoded.join("/"))
}

pub(super) fn restore_draft(
    draft: WithdrawnMessage, existing: &str, files: &mut Vec<(u64, AttachmentInput)>, next_id: &mut u64,
) -> String {
    let mut text = draft.content;
    for file in draft.attachments.unwrap_or_default() {
        if file.path.is_none() && file.data_url.is_none() { continue; }
        let id = *next_id;
        *next_id += 1;
        let marker = attachment_marker(id);
        if let Some(path) = file.path.as_deref().filter(|p| !p.is_empty() && text.contains(p)) {
            text = text.replacen(path, &marker, 1);
        } else {
            text.push_str(&marker);
        }
        files.push((id, file));
    }
    if !text.is_empty() && !existing.is_empty() { text.push_str("\n\n"); }
    text.push_str(existing);
    text
}

impl TavcodeApp {
    pub(crate) fn upload_local_paths_for_target(
        &mut self,
        target_thread_id: Option<String>,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let mut oversized = Vec::new();
        for path in paths {
            let Some(size) = std::fs::metadata(&path).ok().filter(|m| m.is_file()).map(|m| m.len()) else {
                continue;
            };
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "file".to_string());
            if size > MAX_BYTES {
                oversized.push(name);
                continue;
            }
            let ext = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            let mime = match ext.as_str() {
                "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "webp" => "image/webp",
                "gif" => "image/gif", "svg" => "image/svg+xml", "bmp" => "image/bmp",
                "pdf" => "application/pdf", "json" => "application/json",
                "md" | "txt" | "rs" | "ts" | "tsx" | "js" => "text/plain",
                _ => "application/octet-stream",
            };
            self.start_upload(target_thread_id.as_deref(), name, mime, Upload::File(path, size), cx);
        }
        if !oversized.is_empty() {
            self.toast(format!("檔案超過 100 MB 上限：{}", oversized.join("、")), true);
            cx.notify();
        }
    }

    pub(crate) fn upload_pasted_image_for_target(
        &mut self, target: Option<String>, image: gpui::Image, cx: &mut Context<Self>,
    ) {
        if image.bytes().is_empty() {
            return;
        }
        let (ext, mime) = match image.format() {
            gpui::ImageFormat::Jpeg => ("jpg", "image/jpeg"),
            gpui::ImageFormat::Webp => ("webp", "image/webp"),
            gpui::ImageFormat::Gif => ("gif", "image/gif"),
            gpui::ImageFormat::Bmp => ("bmp", "image/bmp"),
            _ => ("png", "image/png"),
        };
        let name = format!("pasted-image-{}.{ext}", self.next_attachment_id);
        self.start_upload(target.as_deref(), name, mime, Upload::Image(image), cx);
    }

    fn start_upload(
        &mut self, target: Option<&str>, name: String, mime: &'static str,
        source: Upload, cx: &mut Context<Self>,
    ) {
        let target_key = composer_key(target);
        let base = match self.attachment_device(&target_key).map(|id| self.base_url_for_env(&id)) {
            Some(Ok(base)) => base,
            Some(Err(error)) => { self.toast(error, true); cx.notify(); return; }
            None => None,
        };
        let id = self.next_attachment_id;
        self.next_attachment_id += 1;
        let input = self.composer_input_for(target, cx);
        input.update(cx, |i, cx| {
            i.set_attachment_name(id, name.clone());
            i.set_upload_percent(id, Some(0), cx);
            i.insert_at_selection(&attachment_marker(id), cx);
        });
        self.pending_attachments_by_key.entry(target_key.clone()).or_default().push((id, AttachmentInput {
            name: name.clone(), mime_type: mime.into(), path: None, data_url: None,
        }));
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            let upload = async {
                let preview = |bytes: &[u8]| format!("data:{mime};base64,{}", encode_base64(bytes));
                const MAX_PREVIEW: u64 = 4 << 20;
                let (progress, key) = (tx.clone(), target_key.clone());
                let on_progress = move |percent| {
                    let _ = progress.send(UiSignal::UploadProgress { target_key: key.clone(), id, percent });
                };
                let (response, preview) = match source {
                    Upload::File(path, size) => {
                        let thumb = if mime.starts_with("image/") && size <= MAX_PREVIEW {
                            tokio::fs::read(&path).await.ok().filter(|b| b.len() as u64 <= MAX_PREVIEW).map(|b| preview(&b))
                        } else { None };
                        (api.upload_temp_file_from_path(&path, &name, mime, base.as_deref(), on_progress).await?, thumb)
                    }
                    Upload::Image(image) => {
                        let bytes = image.bytes();
                        let thumb = (bytes.len() as u64 <= MAX_PREVIEW).then(|| preview(bytes));
                        (api.upload_temp_file(&name, mime, bytes.to_vec(), base.as_deref(), on_progress).await?, thumb)
                    }
                };
                let file = response.files.into_iter().next().ok_or_else(|| anyhow::anyhow!("未收到檔案路徑"))?;
                Ok::<_, anyhow::Error>((file.path, preview))
            }.await;
            let result = upload.map_err(|e| format!("上傳 {name} 失敗：{e}"));
            let _ = tx.send(UiSignal::AttachmentUploaded { target_key, id, result });
        });
        cx.notify();
    }

    pub(super) fn remove_attachment(&mut self, key: &str, id: u64, cx: &mut Context<Self>) {
        if let Some(list) = self.pending_attachments_by_key.get_mut(key) {
            list.retain(|(aid, _)| *aid != id);
        }
        if let Some(input) = self.composer_input_existing((key != "new").then_some(key)) {
            input.update(cx, |i, cx| i.remove_marker(&attachment_marker(id), cx));
        }
        cx.notify();
    }

    pub(super) fn preview_attachment(&mut self, key: &str, id: u64, cx: &mut Context<Self>) {
        let Some((_, file)) = self.attachments_for(key).iter().find(|(aid, _)| *aid == id) else { return };
        let path = file.path.clone().unwrap_or_default();
        // A picture kept over a restart is read again from this computer.
        let url = file.data_url.clone().or_else(|| {
            let readable = file.mime_type.starts_with("image/") && self.is_local(&self.attachment_device(key)?);
            let bytes = readable.then(|| std::fs::read(&path).ok())??;
            Some(format!("data:{};base64,{}", file.mime_type, encode_base64(&bytes)))
        });
        if let Some(url) = url {
            self.open_preview_gallery(vec![drawer::PreviewTarget {
                thread_id: key.to_owned(), event_id: None, path, name: file.name.clone(),
                data_url: Some(url), line: None, end_line: None,
            }], 0, cx);
        }
    }

    fn is_local(&self, env_id: &str) -> bool {
        self.local_environment.as_ref().is_some_and(|env| !env.id.is_empty() && env.id == env_id)
    }

    /// The device that holds the files of one composer.
    fn attachment_device(&self, key: &str) -> Option<String> {
        match self.threads.iter().find(|t| t.id == key) {
            Some(thread) => Some(thread.environment_id.clone()),
            None => self.draft_env().map(str::to_owned),
        }
    }

    /// Unsent text and its uploaded files for the next start. Unfinished uploads are left out.
    pub(super) fn draft_to_save(&self, key: &str, text: &str) -> (String, Option<DraftAttachments>) {
        let waiting = self.unopened_attachments.get(if key == "new" { "" } else { key });
        let files: Vec<_> = self
            .attachments_for(key)
            .iter()
            .filter(|(id, _)| text.contains(&attachment_marker(*id)))
            .filter_map(|(id, file)| Some(DraftFile {
                id: *id,
                name: file.name.clone(),
                mime_type: file.mime_type.clone(),
                path: file.path.clone()?,
            }))
            .collect();
        let known = |id| files.iter().chain(waiting.iter().flat_map(|d| &d.files)).any(|f| f.id == id);
        let text = retain_attachments(text, known);
        let device = self.attachment_device(key).unwrap_or_default();
        (text, (!files.is_empty()).then_some(DraftAttachments { device, files }))
    }

    /// Brings back the files of a draft from the last start, once its device is known.
    pub(super) fn restore_attachments(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(saved) = self.unopened_attachments.remove(if key == "new" { "" } else { key }) else { return };
        let Some(input) = self.composer_input_existing((key != "new").then_some(key)).cloned() else { return };
        let same_device = self.attachment_device(key).as_deref() == Some(&saved.device);
        let local = self.is_local(&saved.device);
        let mut lost = false;
        for file in saved.files {
            // Uploads are cleared after a while.
            if !same_device || (local && !std::path::Path::new(&file.path).is_file()) {
                input.update(cx, |i, cx| i.remove_marker(&attachment_marker(file.id), cx));
                lost = true;
                continue;
            }
            input.update(cx, |i, _| i.set_attachment_name(file.id, file.name.clone()));
            self.pending_attachments_by_key.entry(key.to_owned()).or_default().push((file.id, AttachmentInput {
                name: file.name, mime_type: file.mime_type, path: Some(file.path), data_url: None,
            }));
        }
        if lost {
            self.toast("草稿的附件已不在，請重新加入", false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn withdrawn_attachments_keep_their_position_and_current_draft() {
        let mut files = Vec::new();
        let mut id = 3;
        let draft: WithdrawnMessage = serde_json::from_value(json!({
            "content": "前 photo.png 後",
            "attachments": [{ "name": "photo.png", "path": "photo.png", "mimeType": "image/png" }],
        }))
        .unwrap();
        let restored = restore_draft(draft, "新草稿", &mut files, &mut id);
        assert_eq!(restored, "前 【附件 3】 後\n\n新草稿");
        assert_eq!(files[0].0, 3);
        assert_eq!(id, 4);
    }

    #[test]
    fn uploaded_files_are_written_like_in_the_web_app() {
        assert_eq!(file_token("C:\\t\\a.pdf", "a.pdf"), "C:\\t\\a.pdf");
        assert_eq!(file_token("C:\\t\\my report.pdf", "my report.pdf"), "[my report.pdf](file:///C:/t/my%20report.pdf)");
        assert_eq!(file_token("/tmp/Makefile", "Makefile"), "[Makefile](file:///tmp/Makefile)");
    }
}
