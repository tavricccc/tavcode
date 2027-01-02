//! Tools that show a page in the conversation.
use super::*;

impl McpServer {
    pub(super) async fn html_preview(&self, args: &Value) -> Result<Value, String> {
        let result = preview_html(
            args.get("path").and_then(|v| v.as_str()),
            args.get("html").and_then(|v| v.as_str()),
            args.get("width").and_then(|v| v.as_u64()),
            args.get("appearance").and_then(|v| v.as_str()),
        )
        .await?;
        let mut meta = json!({
            "ok": true,
            "contentHeight": result.content_height,
            "width": result.width,
            "console": result.console,
        });
        if let Some(note) = result.note {
            meta.as_object_mut()
                .unwrap()
                .insert("note".to_string(), Value::String(note));
        }
        let mut content = vec![json!({
            "type": "text",
            "text": serde_json::to_string(&meta).unwrap_or_else(|_| meta.to_string()),
        })];
        if let Some(png) = result.png_base64 {
            content.push(json!({
                "type": "image",
                "data": png,
                "mimeType": "image/png",
            }));
        }
        Ok(json!({ "content": content }))
    }

    pub(super) fn html_render(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let caller_thread_id = caller.thread_id.as_deref();
        let title = args
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "title is required".to_string())?;
        let height = args
            .get("height")
            .and_then(|v| v.as_f64())
            .unwrap_or(420.0)
            .round()
            .clamp(80.0, 2000.0) as u64;
        let html = load_and_prepare_html(
            args.get("path").and_then(|v| v.as_str()),
            args.get("html").and_then(|v| v.as_str()),
        )?;
        let tid = caller_thread_id.ok_or_else(|| {
            "html_render must be called from an active thread session".to_string()
        })?;
        let ev = self.sessions.emit_custom_event(
            tid,
            "html_render",
            json!({ "title": title, "height": height, "html": html }),
        );
        Ok(tool_result(
            json!({
                "ok": true,
                "eventId": ev.id,
                "threadId": tid,
                "title": title,
                "height": height,
            }),
            false,
        ))
    }
}
