use crate::git::{get_image_mime_type, normalize_local_file_path};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use tokio::process::Command;
use uuid::Uuid;

const MAX_HTML_BYTES: usize = 512_000;
const MAX_INLINE_IMAGE_BYTES: u64 = 15 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HtmlPreviewResult {
    pub content_height: u64,
    pub width: u64,
    pub console: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn try_inline_local_image(raw_url: &str) -> Option<String> {
    let local = normalize_local_file_path(raw_url)?;
    let mime = get_image_mime_type(&local)?;
    let meta = fs::metadata(&local).ok()?;
    if !meta.is_file() || meta.len() > MAX_INLINE_IMAGE_BYTES {
        return None;
    }
    let bytes = fs::read(&local).ok()?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

pub fn inline_local_images_in_html(html: &str) -> String {
    static ATTR_RE: OnceLock<Regex> = OnceLock::new();
    let attr_re = ATTR_RE.get_or_init(|| {
        Regex::new(r#"(?i)(\b(?:src|href|xlink:href)\s*=\s*)(["'])([^"']+)["']"#).unwrap()
    });
    let step1 = attr_re.replace_all(html, |caps: &regex::Captures| {
        let prefix = &caps[1];
        let quote = &caps[2];
        let value = &caps[3];
        if let Some(inlined) = try_inline_local_image(value) {
            format!("{prefix}{quote}{inlined}{quote}")
        } else {
            caps[0].to_string()
        }
    });

    static URL_RE: OnceLock<Regex> = OnceLock::new();
    let url_re = URL_RE
        .get_or_init(|| Regex::new(r#"(?i)url\(\s*(["']?)([^)"']+)["']?\s*\)"#).unwrap());
    url_re
        .replace_all(&step1, |caps: &regex::Captures| {
            let quote = &caps[1];
            let value = &caps[2];
            if let Some(inlined) = try_inline_local_image(value) {
                format!("url({quote}{inlined}{quote})")
            } else {
                caps[0].to_string()
            }
        })
        .into_owned()
}

pub fn validate_html_layout(html: &str) -> Result<(), String> {
    static STYLE_TAG: OnceLock<Regex> = OnceLock::new();
    static INLINE_STYLE: OnceLock<Regex> = OnceLock::new();
    static BAD_UNIT: OnceLock<Regex> = OnceLock::new();

    let style_tag = STYLE_TAG.get_or_init(|| Regex::new(r"(?is)<style\b[^>]*>(.*?)</style>").unwrap());
    let inline_style =
        INLINE_STYLE.get_or_init(|| Regex::new(r#"(?is)\bstyle\s*=\s*["']([^"']*)["']"#).unwrap());
    let bad_unit = BAD_UNIT
        .get_or_init(|| Regex::new(r"(?i)\b\d+(?:\.\d+)?(?:[sdl]?vh|[sdl]?vb|[sdl]?vmax)\b").unwrap());

    let mut css = String::new();
    for cap in style_tag.captures_iter(html) {
        if let Some(m) = cap.get(1) {
            css.push_str(m.as_str());
            css.push('\n');
        }
    }
    for cap in inline_style.captures_iter(html) {
        if let Some(m) = cap.get(1) {
            css.push_str(m.as_str());
            css.push('\n');
        }
    }
    if bad_unit.is_match(&css) {
        return Err(
            "Viewport-height units (vh/vb/vmax) are disallowed in html_preview/html_render; let content determine height."
                .to_string(),
        );
    }
    Ok(())
}

pub fn load_and_prepare_html(path: Option<&str>, html: Option<&str>) -> Result<String, String> {
    let raw = if let Some(p) = path.map(str::trim).filter(|s| !s.is_empty()) {
        let abs = Path::new(p);
        if !abs.exists() {
            return Err(format!("HTML file not found: {p}"));
        }
        fs::read_to_string(abs).map_err(|e| format!("Failed to read HTML file \"{p}\": {e}"))?
    } else if let Some(h) = html.filter(|s| !s.trim().is_empty()) {
        h.to_string()
    } else {
        return Err("Either 'path' or 'html' is required".to_string());
    };

    if raw.len() > MAX_HTML_BYTES {
        return Err(format!("HTML exceeds maximum size of {MAX_HTML_BYTES} bytes"));
    }
    validate_html_layout(&raw)?;
    Ok(inline_local_images_in_html(&raw))
}

fn build_theme_base_css(appearance: &str) -> String {
    let vars = if appearance == "dark" {
        "
  --background: #212123;
  --foreground: #ECECEF;
  --muted: #2A2A2D;
  --muted-foreground: #B0AFB6;
  --card: #262629;
  --card-foreground: #ECECEF;
  --border: #37373B;
  --primary: #B49AEF;
  --accent: #B49AEF;
  --chart-1: #B49AEF;
  --chart-2: #60A5FA;
  --chart-3: #4ADE80;
  --chart-4: #FBBF24;
  --chart-5: #F472B6;
  --chart-6: #34D399;"
    } else {
        "
  --background: #FFFFFF;
  --foreground: #222126;
  --muted: #F5F4F8;
  --muted-foreground: #605C68;
  --card: #FFFFFF;
  --card-foreground: #222126;
  --border: #E8E6EE;
  --primary: #6750A4;
  --accent: #6750A4;
  --chart-1: #6750A4;
  --chart-2: #2563EB;
  --chart-3: #16A34A;
  --chart-4: #D97706;
  --chart-5: #DB2777;
  --chart-6: #0D9488;"
    };
    format!(
        r#"<style data-tavcode-base>
:root {{{vars}
  --radius: 12px;
  --font-sans: "SweiInter", "Noto Sans TC", "PingFang TC", "Microsoft JhengHei", system-ui, sans-serif;
  --font-mono: "JetBrains Mono", "Cascadia Code", Consolas, ui-monospace, monospace;
  color-scheme: {appearance};
}}
html {{ padding: 8px; box-sizing: border-box; background: var(--background); color: var(--foreground); font-family: var(--font-sans); }}
body {{ margin: 0; background: transparent; color: var(--foreground); font-family: var(--font-sans); }}
*, *::before, *::after {{ box-sizing: border-box; }}
</style>"#
    )
}

fn inject_into_html_head(html: &str, snippet: &str) -> String {
    static HEAD_RE: OnceLock<Regex> = OnceLock::new();
    static HTML_RE: OnceLock<Regex> = OnceLock::new();
    let head_re = HEAD_RE.get_or_init(|| Regex::new(r"(?i)<head\b[^>]*>").unwrap());
    if let Some(m) = head_re.find(html) {
        let mut out = String::with_capacity(html.len() + snippet.len() + 2);
        out.push_str(&html[..m.end()]);
        out.push('\n');
        out.push_str(snippet);
        out.push_str(&html[m.end()..]);
        return out;
    }
    let html_re = HTML_RE.get_or_init(|| Regex::new(r"(?i)<html\b[^>]*>").unwrap());
    if let Some(m) = html_re.find(html) {
        let mut out = String::with_capacity(html.len() + snippet.len() + 16);
        out.push_str(&html[..m.end()]);
        out.push_str("\n<head>");
        out.push_str(snippet);
        out.push_str("</head>");
        out.push_str(&html[m.end()..]);
        return out;
    }
    format!("<!doctype html><html><head><meta charset=\"utf-8\">{snippet}</head><body>{html}</body></html>")
}

fn find_headless_browser() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("TAVCODE_PREVIEW_BROWSER") {
        let p = PathBuf::from(explicit.trim());
        if p.exists() {
            return Some(p);
        }
    }
    #[cfg(windows)]
    {
        let mut candidates: Vec<PathBuf> = vec![
            PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
            PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
            PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            PathBuf::from(r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"),
        ];
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join(r"AppData\Local\Google\Chrome\Application\chrome.exe"));
        }
        for c in candidates {
            if c.exists() {
                return Some(c);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for c in [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ] {
            let p = PathBuf::from(c);
            if p.exists() {
                return Some(p);
            }
        }
    }
    for name in ["msedge", "chrome", "google-chrome", "chromium", "chromium-browser"] {
        if let Ok(found) = which::which(name) {
            return Some(found);
        }
    }
    None
}

struct BrowserOutput {
    stdout: String,
    stderr: String,
}

/// Arguments both launches share. Each gets its own profile, so the second never waits for the first
/// to let go of it.
fn browser_args(profile_dir: &Path) -> Vec<String> {
    vec![
        "--headless=new".to_string(),
        format!("--user-data-dir={}", profile_dir.to_string_lossy()),
        // With administrator rights, Edge and Chrome start again without them and the process we wait
        // for ends at once, with no output.
        "--do-not-de-elevate".to_string(),
        "--no-first-run".to_string(),
        "--disable-gpu".to_string(),
        "--proxy-server=http://127.0.0.1:0".to_string(),
        "--disable-background-networking".to_string(),
        "--hide-scrollbars".to_string(),
        "--virtual-time-budget=2000".to_string(),
    ]
}

/// The screenshot, once it is complete. The browser can end a moment before the file is written.
async fn read_screenshot(path: &Path) -> Option<Vec<u8>> {
    const PNG_END: &[u8] = b"IEND\xaeB`\x82";
    for _ in 0..30 {
        if let Ok(bytes) = fs::read(path) {
            if bytes.ends_with(PNG_END) {
                return Some(bytes);
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    None
}

async fn run_browser_cmd(browser: &Path, args: &[String]) -> Result<BrowserOutput, String> {
    #[cfg(windows)]
    let mut cmd = {
        let s = browser.to_string_lossy().to_ascii_lowercase();
        if s.ends_with(".cmd") || s.ends_with(".bat") {
            let mut c = Command::new("cmd.exe");
            c.arg("/d").arg("/s").arg("/c").arg(browser);
            c.args(args);
            c
        } else {
            let mut c = Command::new(browser);
            c.args(args);
            c
        }
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new(browser);
        c.args(args);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = tokio::time::timeout(std::time::Duration::from_secs(15), cmd.output())
        .await
        .map_err(|_| "Headless browser preview timed out after 15s".to_string())?
        .map_err(|e| format!("Failed to spawn headless browser: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = stderr.trim().chars().take(240).collect::<String>();
        return Err(format!(
            "Headless browser exited with status {:?}{}",
            out.status.code(),
            if msg.is_empty() {
                String::new()
            } else {
                format!(": {msg}")
            }
        ));
    }
    Ok(BrowserOutput {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

pub async fn preview_html(
    path: Option<&str>,
    html: Option<&str>,
    width_opt: Option<u64>,
    appearance_opt: Option<&str>,
) -> Result<HtmlPreviewResult, String> {
    let prepared = load_and_prepare_html(path, html)?;
    let page = PageOptions {
        width: width_opt.unwrap_or(728),
        dark: appearance_opt == Some("dark"),
        scale: 1.0,
        max_height: 2000,
        plain: false,
    };
    render_page(&prepared, page).await
}

#[derive(Debug, Clone, Copy)]
pub struct PageOptions {
    pub width: u64,
    pub dark: bool,
    /// Pixels per CSS pixel, so the picture stays sharp on dense screens.
    pub scale: f64,
    pub max_height: u64,
    /// A user's own file: shown as written, without the tavcode theme or its scripts.
    pub plain: bool,
}

const CARD_CSP: &str = r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:; font-src data:;">"#;

/// The page an agent rendered, themed and cut off from the network, for a real browser.
pub fn themed_document(html: &str, dark: bool) -> String {
    let theme = build_theme_base_css(if dark { "dark" } else { "light" });
    inject_into_html_head(html, &format!("{CARD_CSP}\n{theme}"))
}

pub async fn render_page(prepared: &str, page: PageOptions) -> Result<HtmlPreviewResult, String> {
    // Every picture starts a browser. A long conversation must not start them all at once.
    static BROWSERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let _permit = BROWSERS.acquire().await.map_err(|e| e.to_string())?;
    let width = page.width.clamp(240, 1600);
    let scale = page.scale.clamp(1.0, 3.0);

    let Some(browser) = find_headless_browser() else {
        return Ok(HtmlPreviewResult {
            content_height: 420,
            width,
            console: vec![],
            png_base64: None,
            note: Some("Headless browser not found; static validation passed.".to_string()),
        });
    };

    let tmp_dir = std::env::temp_dir().join(format!("tavcode-html-preview-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let html_path = tmp_dir.join("preview.html");
    let png_path = tmp_dir.join("preview.png");

    let probe_script = r#"<script data-tavcode-probe nonce="tavcode-probe">
(function(){
  var plain=PLAIN;
  var logs=[];
  ["log","warn","error"].forEach(function(k){
    var orig=console[k];
    console[k]=function(){
      try{logs.push(k+": "+Array.prototype.map.call(arguments,function(a){return typeof a==="string"?a:JSON.stringify(a)}).join(" "));}catch(e){}
      if(orig)orig.apply(console,arguments);
    };
  });
  window.addEventListener("error",function(ev){logs.push("error: "+(ev.message||String(ev.error)));});
  function writeMeta(){
    var b=document.body;
    var h=Math.ceil(plain?document.documentElement.getBoundingClientRect().height:b?b.getBoundingClientRect().height+16:document.documentElement.scrollHeight);
    var m=document.getElementById("tavcode-preview-meta");
    if(!m){m=document.createElement("meta");m.id="tavcode-preview-meta";document.head.appendChild(m);}
    m.setAttribute("content",JSON.stringify({height:h,console:logs.slice(0,50)}));
  }
  window.addEventListener("load",function(){writeMeta();setTimeout(writeMeta,120);});
})();
</script>"#
        .replace("PLAIN", if page.plain { "true" } else { "false" });

    let full_doc = if page.plain {
        // A fresh nonce, so a script in the file cannot carry it.
        let nonce = Uuid::new_v4().simple().to_string();
        let probe = probe_script.replace("tavcode-probe\"", &format!("{nonce}\""));
        let csp = format!(
            r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-{nonce}'; img-src data:; font-src data:;">"#
        );
        inject_into_html_head(prepared, &format!("{csp}\n{probe}"))
    } else {
        inject_into_html_head(&themed_document(prepared, page.dark), &probe_script)
    };
    fs::write(&html_path, full_doc).map_err(|e| e.to_string())?;
    let file_url = format!("file:///{}", html_path.to_string_lossy().replace('\\', "/"));

    let mut content_height: u64 = 420;
    let mut console_logs: Vec<String> = Vec::new();

    // Keep browser default sandbox enabled; block outbound network via unreachable proxy + strict CSP.
    let mut dom_args = browser_args(&tmp_dir.join("profile-dom"));
    dom_args.extend([format!("--window-size={width},900"), "--dump-dom".to_string(), file_url.clone()]);
    let dom_res = run_browser_cmd(&browser, &dom_args).await;
    let dom_stdout = match dom_res {
        Ok(out) => out.stdout,
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp_dir);
            return Err(format!("html_preview DOM probe failed: {e}"));
        }
    };

    static META_RE: OnceLock<Regex> = OnceLock::new();
    let meta_re = META_RE
        .get_or_init(|| Regex::new(r#"(?i)id="tavcode-preview-meta"[^>]*content="([^"]+)""#).unwrap());
    if let Some(cap) = meta_re.captures(&dom_stdout) {
        if let Some(raw_meta) = cap.get(1) {
            let decoded = raw_meta
                .as_str()
                .replace("&quot;", "\"")
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">");
            if let Ok(parsed) = serde_json::from_str::<Value>(&decoded) {
                if let Some(h) = parsed.get("height").and_then(|v| v.as_f64()) {
                    if h.is_finite() && h > 0.0 {
                        content_height = (h.ceil() as u64).clamp(80, page.max_height);
                    }
                }
                if let Some(arr) = parsed.get("console").and_then(|v| v.as_array()) {
                    console_logs = arr
                        .iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect();
                }
            }
        }
    }

    let mut shot_args = browser_args(&tmp_dir.join("profile-shot"));
    shot_args.extend([
        format!("--window-size={width},{content_height}"),
        format!("--force-device-scale-factor={scale}"),
        format!("--screenshot={}", png_path.to_string_lossy()),
        file_url,
    ]);
    let shot = match run_browser_cmd(&browser, &shot_args).await {
        Ok(out) => read_screenshot(&png_path).await.ok_or_else(|| {
            let said = out.stderr.trim();
            let tail = said.char_indices().rev().nth(239).map_or(said, |(at, _)| &said[at..]);
            format!("html_preview failed: {} did not produce a screenshot file. {tail}", browser.display())
        }),
        Err(e) => Err(format!("html_preview screenshot failed: {e}")),
    };
    let _ = fs::remove_dir_all(&tmp_dir);
    let png_bytes = shot?;

    Ok(HtmlPreviewResult {
        content_height,
        width,
        console: console_logs,
        png_base64: Some(STANDARD.encode(png_bytes)),
        note: None,
    })
}
