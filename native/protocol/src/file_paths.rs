//! Reads a file reference as an agent or a person writes it. Clients use this to show links and the
//! daemon to decide which files a conversation may open, so both must agree on the path.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    File,
    Image,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFileRef {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub kind: RefKind,
    pub line: Option<u32>,
    pub end_line: Option<u32>,
}

impl ParsedFileRef {
    /// A plain path from a tool or the file tree, without the prose heuristics.
    pub fn from_path(path: &str) -> Self {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
        let ext = match name.rfind('.') {
            Some(dot) if dot > 0 => name[dot + 1..].to_ascii_lowercase(),
            _ => String::new(),
        };
        let kind = if IMAGE_EXTS.contains(&ext.as_str()) { RefKind::Image } else { RefKind::File };
        Self { path: path.to_string(), name, ext, kind, line: None, end_line: None }
    }

    pub fn line_badge(&self) -> String {
        match (self.line, self.end_line) {
            (Some(s), Some(e)) => format!(" · L{s}–{e}"),
            (Some(s), _) => format!(" · L{s}"),
            _ => String::new(),
        }
    }
}

const KNOWN_EXTENSIONLESS_FILES: &[&str] = &[
    "makefile",
    "dockerfile",
    "containerfile",
    "vagrantfile",
    "gemfile",
    "rakefile",
    "procfile",
    "justfile",
    "brewfile",
    "license",
    "licence",
    "readme",
    "changelog",
    "authors",
    "contributors",
    "notice",
    "copying",
    "cmakelists",
    "hosts",
    ".gitignore",
    ".gitattributes",
    ".gitmodules",
    ".env",
    ".editorconfig",
    ".dockerignore",
    ".npmrc",
];

const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "svg", "ico", "avif",
];

/// `Makefile` and the like: a name that means a file although it has no extension.
pub fn is_known_extensionless(name: &str) -> bool {
    KNOWN_EXTENSIONLESS_FILES.contains(&name.to_ascii_lowercase().as_str())
}

/// Percent-decode UTF-8 sequences safely (handling spaces, CJK, etc.) while preserving literal `%`.
fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(a), Some(b)) = (h1, h2) {
                out.push(((a << 4) | b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Splits a trailing `:42`, `:42:10`, `:42-50`, `#42`, `#L42` or `#L42-L55`, like the web's LINE_SUFFIX.
pub fn split_line_suffix(input: &str) -> (&str, Option<u32>, Option<u32>) {
    let digits_start = |text: &str| text.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    // Returns the start of `#L12`, `#12` or `:12` ending at the end of `text`, plus the number.
    let anchor = |text: &str| -> Option<(usize, u32)> {
        let at = digits_start(text);
        let number = text[at..].parse::<u32>().ok()?;
        let head = &text[..at];
        if head.ends_with(':') || head.ends_with('#') {
            return Some((at - 1, number));
        }
        let head = head.strip_suffix(['L', 'l'])?;
        head.ends_with('#').then(|| (head.len() - 1, number))
    };

    let at = digits_start(input);
    if at < input.len() {
        let end = input[at..].parse::<u32>().ok();
        let head = &input[..at];
        let head = head.strip_suffix(['L', 'l']).unwrap_or(head);
        if let Some(head) = head.strip_suffix(['-', '–']) {
            if let Some((start, line)) = anchor(head) {
                return (&input[..start], Some(line), end);
            }
        }
        // `:line:column`
        if let Some(head) = input[..at].strip_suffix(':') {
            if let Some((start, line)) = anchor(head) {
                return (&input[..start], Some(line), None);
            }
        }
    }
    match anchor(input) {
        Some((start, line)) => (&input[..start], Some(line), None),
        None => (input, None, None),
    }
}

pub fn is_drive(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// `scheme:` with at least two characters, so that `C:` stays a drive letter.
fn has_scheme(value: &str) -> bool {
    value.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() >= 2
            && scheme.as_bytes()[0].is_ascii_alphabetic()
            && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'.' | b'-'))
    })
}

/// Parse a path, folder, file, image, or `file://` URI into a `ParsedFileRef`.
/// Web URLs, UNC paths, other URI schemes, control characters and plain words give `None`.
pub fn parse_file_ref(raw: &str, label: &str) -> Option<ParsedFileRef> {
    let mut value = raw.trim().replace('\\', "/");
    if value.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://")) {
        value.drain(..7);
        if value.get(..10).is_some_and(|s| s.eq_ignore_ascii_case("localhost/")) {
            value.drain(..9);
        } else if !value.starts_with('/') {
            return None;
        }
    }
    // `/C:/...` -> `C:/...`
    if value.starts_with('/') && is_drive(&value[1..]) && matches!(value.as_bytes().get(3), None | Some(b'/')) {
        value.remove(0);
    }
    // `file:///~/...` means the home folder.
    if value.starts_with("/~/") {
        value.remove(0);
    }
    if value.is_empty()
        || value.starts_with("//")
        || value.starts_with('#')
        || has_scheme(&value)
        || (is_drive(&value) && !matches!(value.as_bytes().get(2), None | Some(b'/')))
    {
        return None;
    }

    let (base, own_line, own_end) = split_line_suffix(&value);
    let (line, end_line) = match own_line {
        Some(_) => (own_line, own_end),
        None => {
            let (_, line, end) = split_line_suffix(label);
            (line, end)
        }
    };
    let (line, end_line) = (line.filter(|n| *n > 0), end_line.filter(|n| *n > 0));

    let mut path = percent_decode_utf8(base)?.replace('\\', "/");
    if path.is_empty() || path.starts_with("//") || path.contains(['\0', '\r', '\n'])
        || crate::project_paths::is_abbreviated_path(&path)
    {
        return None;
    }
    let is_drive_root = is_drive(&path) && matches!(&path[2..], "" | "/");
    let is_root = is_drive_root || path == "/";
    let trailing_slash = !is_root && path.ends_with('/');
    if is_drive_root {
        path.truncate(2);
        path.push('/');
    } else if !is_root {
        path.truncate(path.trim_end_matches('/').len());
    }
    if path.is_empty() || path == "." || path == ".." {
        return None;
    }
    let name = if is_root { path.clone() } else { path.rsplit('/').next()?.to_string() };

    let known = is_known_extensionless(&name);
    let ext = match name.rfind('.') {
        Some(dot) if dot > 0 && !trailing_slash && !is_root => name[dot + 1..].to_ascii_lowercase(),
        _ => String::new(),
    };
    let ext = if (1..=12).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        ext
    } else {
        String::new()
    };
    if !path.contains('/') && !trailing_slash && ext.is_empty() && !known {
        return None;
    }

    let image = IMAGE_EXTS.contains(&ext.as_str());
    let kind = if image && (line.is_some() || !trailing_slash) {
        RefKind::Image
    } else if line.is_some() {
        RefKind::File
    } else if trailing_slash || is_root || (ext.is_empty() && !known) {
        RefKind::Folder
    } else {
        RefKind::File
    };

    Some(ParsedFileRef { path, name, ext, kind, line, end_line })
}
