//! The files of a bundle, before anything is decoded.

use crate::error::{Diagnostic, UiError, closest};
use crate::json;
use crate::tokens::model;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

pub const SCHEMA_VERSION: u32 = 1;
pub(crate) const META_FILE: &str = "bundle.json";
pub(crate) const LOCALE_FILE: &str = "locales/zh-TW.json";

const MAX_FILES: usize = 2000;
pub(crate) const MAX_TOTAL: u64 = 64 << 20;
const MAX_PIXELS: usize = 4096;

model! {
    #[derive(serde::Serialize)]
    pub struct RuntimeRange {
        /// First runtime version that can show this bundle.
        #[schemars(with = "String", extend("format" = "semver"))]
        pub min: semver::Version,
        /// First one that cannot.
        #[schemars(with = "String", extend("format" = "semver"))]
        pub max_exclusive: semver::Version,
    }

    /// `bundle.json`.
    pub struct BundleMeta {
        pub schema_version: u32 [1, 1000],
        #[schemars(with = "String", extend("format" = "semver"))]
        pub bundle_version: semver::Version,
        /// Must go up with every published change; devices refuse to go back.
        pub revision: u64 [1, 2147483647],
        pub runtime: RuntimeRange,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    /// A JSON file with a fixed name and its own type.
    Known,
    Page,
    Icon,
    Image,
    Font,
}

impl FileKind {
    pub fn max_size(self) -> u64 {
        match self {
            Self::Known | Self::Page => 1 << 20,
            Self::Icon => 256 << 10,
            Self::Image => 4 << 20,
            Self::Font => 16 << 20,
        }
    }
}

pub(crate) const KNOWN_FILES: &[&str] = &[
    "tokens/colors.json",
    "tokens/typography.json",
    "tokens/spacing.json",
    "tokens/radius.json",
    "tokens/shadows.json",
    "tokens/motion.json",
    "tokens/breakpoints.json",
    "components/composer.json",
    "components/header.json",
    "components/sidebar.json",
    "components/menu.json",
    "components/model-picker.json",
    "components/controls.json",
    "components/settings.json",
    "components/workspace.json",
    "components/bottom-nav.json",
    "layouts/composer.json",
    "layouts/header.json",
    "layouts/sidebar.json",
    "layouts/menus.json",
    "layouts/bottom-nav.json",
    LOCALE_FILE,
];

/// What a path is, or why it may not be in a bundle. Only names that mean the same on every
/// system get through, so no path can leave the bundle.
pub(crate) fn classify(path: &str) -> Result<FileKind, Diagnostic> {
    let refuse = |message: &str| Diagnostic::new(path, None, message);
    let parts: Vec<&str> = path.split('/').collect();
    let plain = |part: &&str| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with('.')
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    };
    if path.len() > 200 || !parts.iter().all(plain) || parts.iter().any(|p| is_reserved(p)) {
        return Err(refuse("路徑不安全，只能用英文字母、數字、句點、連字號與底線"));
    }
    if KNOWN_FILES.contains(&path) {
        return Ok(FileKind::Known);
    }
    let [folder, name] = parts[..] else {
        return Err(refuse("不認得的檔案").suggest(closest(path, KNOWN_FILES.iter().copied())));
    };
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    match (folder, extension) {
        ("pages", "json") if json::is_identifier(name.trim_end_matches(".json")) => Ok(FileKind::Page),
        ("icons", "svg") => Ok(FileKind::Icon),
        ("images", "svg" | "png" | "jpg" | "webp") => Ok(FileKind::Image),
        ("fonts", "ttf" | "otf") => Ok(FileKind::Font),
        ("pages" | "icons" | "images" | "fonts", _) => Err(refuse("這個資料夾不能放這種檔案")),
        _ => Err(refuse("不認得的檔案").suggest(closest(path, KNOWN_FILES.iter().copied()))),
    }
}

/// Device names Windows opens instead of a file.
fn is_reserved(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit()))
}

/// A bundle in memory: its description and every file by path.
#[derive(Debug, Clone)]
pub struct BundleFiles {
    pub meta: BundleMeta,
    pub(crate) files: BTreeMap<String, Arc<[u8]>>,
}

impl BundleFiles {
    /// The fallback compiled into the program.
    pub fn embedded() -> Self {
        let mut files: BTreeMap<String, Arc<[u8]>> =
            EMBEDDED.iter().map(|(name, bytes)| ((*name).to_owned(), Arc::from(*bytes))).collect();
        let meta = files.remove(META_FILE).expect("bundle/bundle.json is embedded");
        Self { meta: parse_meta(&meta).expect("the embedded bundle.json is valid"), files }
    }

    /// Reads a bundle being worked on.
    pub fn read_dir(root: &Path) -> Result<Self, UiError> {
        let mut found = Vec::new();
        list(root, "", &mut found)?;
        let mut files = BTreeMap::new();
        let mut problems = Vec::new();
        let mut total = 0;
        for path in found {
            // Check before reading, so a stray huge file never gets into memory.
            let limit = if path == META_FILE {
                Ok(FileKind::Known.max_size())
            } else {
                classify(&path).map(FileKind::max_size)
            };
            match (limit, root.join(&path).metadata()) {
                (Err(problem), _) => problems.push(problem),
                (Ok(limit), Ok(info)) if info.len() > limit => problems.push(too_large(&path, limit)),
                (Ok(_), Ok(info)) => {
                    total += info.len();
                    if total > MAX_TOTAL {
                        return Err(UiError::TooLarge(format!("整個 bundle 上限 {} MB", MAX_TOTAL >> 20)));
                    }
                    files.insert(path.clone(), Arc::from(std::fs::read(root.join(&path))?));
                }
                // An editor replaced it a moment ago; the next change event reads it again.
                (Ok(_), Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
                (Ok(_), Err(e)) => return Err(e.into()),
            }
        }
        let meta = match files.remove(META_FILE) {
            Some(bytes) => parse_meta(&bytes).map_err(|p| problems.extend(p)).ok(),
            None => {
                problems.push(Diagnostic::new(META_FILE, None, "找不到這個檔案"));
                None
            }
        };
        match meta {
            Some(meta) if problems.is_empty() => Ok(Self { meta, files }),
            _ => Err(UiError::Invalid(problems)),
        }
    }

    /// Rules that need no decoding: names, sizes and the content of images.
    pub(crate) fn problems(&self) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        if self.files.len() > MAX_FILES {
            out.push(Diagnostic::new(META_FILE, None, format!("最多 {MAX_FILES} 個檔案")));
        }
        let mut seen = BTreeSet::new();
        for (path, bytes) in &self.files {
            if !seen.insert(path.to_ascii_lowercase()) {
                out.push(Diagnostic::new(path, None, "有另一個檔案只差在大小寫"));
            }
            match classify(path) {
                Err(problem) => out.push(problem),
                Ok(kind) if bytes.len() as u64 > kind.max_size() => out.push(too_large(path, kind.max_size())),
                Ok(FileKind::Icon | FileKind::Image) => out.extend(check_picture(path, bytes)),
                Ok(FileKind::Font) if !is_font(bytes) => out.push(Diagnostic::new(path, None, "不是有效的字型")),
                Ok(_) => {}
            }
        }
        out
    }
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn too_large(path: &str, limit: u64) -> Diagnostic {
    Diagnostic::new(path, None, format!("檔案太大，上限 {} KB", limit >> 10))
}

fn parse_meta(bytes: &[u8]) -> Result<BundleMeta, Vec<Diagnostic>> {
    let text = text_of(META_FILE, bytes)?;
    let checked = json::check(META_FILE, text, &json::schema_of::<BundleMeta>(), false)?;
    let meta: BundleMeta = json::decode(META_FILE, checked.value)?;
    let at = |path: &str, message: String| vec![Diagnostic::new(META_FILE, json::line_at(text, path), message)];
    if meta.schema_version != SCHEMA_VERSION {
        return Err(at("/schemaVersion", format!("目前只支援 schemaVersion {SCHEMA_VERSION}")));
    }
    if meta.runtime.min >= meta.runtime.max_exclusive {
        return Err(at("/runtime/min", "min 必須低於 maxExclusive".into()));
    }
    Ok(meta)
}

pub(crate) fn text_of<'a>(path: &str, bytes: &'a [u8]) -> Result<&'a str, Vec<Diagnostic>> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    std::str::from_utf8(bytes).map_err(|_| vec![Diagnostic::new(path, None, "不是 UTF-8 文字")])
}

fn list(dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<(), UiError> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Leftovers of editors that save through a temporary file.
        if name.starts_with('.') || name.ends_with('~') || name.contains(".tmp") || name.ends_with(".swp") {
            continue;
        }
        let path = format!("{prefix}{name}");
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(UiError::Invalid(vec![Diagnostic::new(&path, None, "不能使用連結")]));
        } else if kind.is_dir() {
            list(&entry.path(), &format!("{path}/"), out)?;
        } else {
            out.push(path);
        }
        if out.len() > MAX_FILES {
            return Err(UiError::TooLarge(format!("最多 {MAX_FILES} 個檔案")));
        }
    }
    Ok(())
}

fn is_font(bytes: &[u8]) -> bool {
    [&b"\0\x01\0\0"[..], b"OTTO", b"true"].iter().any(|magic| bytes.starts_with(magic))
}

fn check_picture(path: &str, bytes: &[u8]) -> Option<Diagnostic> {
    if path.ends_with(".svg") {
        return check_svg(path, bytes);
    }
    let expected = match path.rsplit_once('.').map_or("", |(_, e)| e) {
        "png" => imagesize::ImageType::Png,
        "webp" => imagesize::ImageType::Webp,
        _ => imagesize::ImageType::Jpeg,
    };
    if !imagesize::image_type(bytes).is_ok_and(|t| t == expected) {
        return Some(Diagnostic::new(path, None, "內容和副檔名不符，或不是有效的圖片"));
    }
    match imagesize::blob_size(bytes) {
        Ok(size) if size.width.max(size.height) <= MAX_PIXELS => None,
        Ok(size) => {
            let message = format!("圖片 {}×{} 太大，單邊上限 {MAX_PIXELS}", size.width, size.height);
            Some(Diagnostic::new(path, None, message))
        }
        Err(_) => Some(Diagnostic::new(path, None, "讀不到圖片尺寸")),
    }
}

/// Drawings only: nothing that runs, loads another file, or grows without limit when drawn.
fn check_svg(path: &str, bytes: &[u8]) -> Option<Diagnostic> {
    const REFUSED: &[&str] = &["script", "image", "foreignObject", "use", "style", "feImage", "a", "animate"];
    let text = match text_of(path, bytes) {
        Ok(text) => text,
        Err(problems) => return problems.into_iter().next(),
    };
    let options = roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 20_000, ..Default::default() };
    let doc = match roxmltree::Document::parse_with_options(text, options) {
        Ok(doc) => doc,
        Err(e) => return Some(Diagnostic::new(path, e.pos().row as usize, format!("SVG 格式錯誤（{e}）"))),
    };
    let line = |node: roxmltree::Node| doc.text_pos_at(node.range().start).row as usize;
    if doc.root_element().tag_name().name() != "svg" {
        return Some(Diagnostic::new(path, 1, "最外層必須是 <svg>"));
    }
    for node in doc.descendants().filter(|n| n.is_element()) {
        let name = node.tag_name().name();
        if REFUSED.contains(&name) {
            return Some(Diagnostic::new(path, line(node), format!("SVG 不能使用 <{name}>")));
        }
        for attribute in node.attributes() {
            let value = attribute.value();
            let external = |target: &str| !target.trim_start_matches(['"', '\'', ' ']).starts_with('#');
            if attribute.name() == "href" && external(value) || value.split("url(").skip(1).any(external) {
                return Some(Diagnostic::new(path, line(node), "SVG 不能引用外部資源"));
            }
        }
    }
    None
}
