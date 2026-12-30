use crate::clipboard::mime_type_for_path;
use crate::git::{
    get_image_mime_type, is_sensitive_relative_path, relative_slash, resolve_safe_path,
    strip_win_verbatim,
};
use crate::project_paths::expand_shell_path;
use crate::shared::{mentions_file, normalize_requested_ref};
use crate::types::{Thread, ThreadEntryItem, ThreadEntryResponse, ThreadEvent};
use axum::http::StatusCode;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_DIR_ENTRIES: usize = 500;

#[derive(Debug, Clone)]
pub struct ResolvedThreadTarget {
    pub target: PathBuf,
    pub root_path: PathBuf,
    pub subpath: String,
}

fn is_windows_device_segment(seg: &str) -> bool {
    let base = seg.split('.').next().unwrap_or(seg).to_ascii_lowercase();
    matches!(
        base.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

pub fn is_network_or_device_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return true;
    }
    trimmed
        .replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty())
        .any(is_windows_device_segment)
}

fn is_root_directory(p: &Path) -> bool {
    p.parent().is_none()
}

fn is_absolute_input_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    Path::new(trimmed).is_absolute()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || (trimmed.len() >= 3
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
            && matches!(trimmed.as_bytes()[2], b'/' | b'\\'))
}

fn is_absolute_subpath(subpath: &str) -> bool {
    let p = Path::new(subpath);
    p.is_absolute()
        || subpath.starts_with('/')
        || subpath.starts_with('\\')
        || (subpath.len() >= 2
            && subpath.as_bytes()[0].is_ascii_alphabetic()
            && subpath.as_bytes()[1] == b':')
}

fn is_inside_uploads(uploads: &Path, candidate: &Path) -> bool {
    let Ok(rel) = candidate.strip_prefix(uploads) else {
        return false;
    };
    let comps: Vec<_> = rel.components().collect();
    if comps.len() != 2 {
        return false;
    }
    let dir_name = comps[0].as_os_str().to_string_lossy();
    dir_name.len() == 12 && dir_name.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn resolve_thread_target(
    thread: &Thread,
    event: Option<&ThreadEvent>,
    has_event_id: bool,
    requested: &str,
    raw_subpath: &str,
) -> Result<ResolvedThreadTarget, (StatusCode, &'static str)> {
    if requested.is_empty() || requested.contains('\0') || raw_subpath.contains('\0') {
        return Err((StatusCode::BAD_REQUEST, "無效的路徑格式"));
    }
    if is_network_or_device_path(requested) || is_network_or_device_path(raw_subpath) {
        return Err((StatusCode::FORBIDDEN, "基於安全考量，不支援網路或裝置路徑"));
    }

    let normalized_requested = normalize_requested_ref(requested);
    if normalized_requested.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "無效的路徑格式"));
    }
    if has_event_id {
        match event {
            Some(ev) if mentions_file(ev, &normalized_requested) => {}
            _ => return Err((StatusCode::FORBIDDEN, "沒有存取權限，此訊息未引用該路徑")),
        }
    }

    let normalized_requested = expand_shell_path(&normalized_requested);
    let workspace_root = PathBuf::from(thread.worktree_path.as_deref().unwrap_or(&thread.cwd));
    let requested_is_absolute = is_absolute_input_path(&normalized_requested);
    let initial_anchor = if requested_is_absolute {
        PathBuf::from(&normalized_requested)
    } else {
        workspace_root.join(&normalized_requested)
    };

    // Composer uploads live outside the worktree. User text, unanchored requests, or
    // relative paths must stay strictly inside workspaceRoot (or temp uploads for user_message).
    let anchor: PathBuf = if event.is_none()
        || event.map(|e| e.kind.as_str()) == Some("user_message")
        || !requested_is_absolute
    {
        let uploads = std::env::temp_dir().join("tavcode-uploads");
        let uploaded = event.map(|e| e.kind.as_str()) == Some("user_message")
            && is_inside_uploads(&uploads, &initial_anchor);
        let allowed = if uploaded { &uploads } else { &workspace_root };

        let safe_anchor = resolve_safe_path(allowed, &initial_anchor.to_string_lossy())
            .map_err(|_| (StatusCode::FORBIDDEN, "沒有存取權限，不可存取工作區外或敏感路徑"))?;
        if is_sensitive_relative_path(&normalized_requested)
            || is_sensitive_relative_path(&safe_anchor.to_string_lossy())
        {
            return Err((StatusCode::FORBIDDEN, "基於安全考量，無法存取敏感檔案或資料夾"));
        }

        let real_allowed = fs::canonicalize(allowed).map(|p| strip_win_verbatim(&p)).ok();
        let real_anchor = fs::canonicalize(&safe_anchor)
            .map(|p| strip_win_verbatim(&p))
            .ok();
        let (Some(ra), Some(rt)) = (real_allowed, real_anchor) else {
            return if event.map(|e| e.kind.as_str()) == Some("user_message") {
                Err((StatusCode::FORBIDDEN, "沒有存取權限或找不到路徑"))
            } else {
                Err((StatusCode::NOT_FOUND, "找不到檔案或資料夾"))
            };
        };
        if is_network_or_device_path(&rt.to_string_lossy())
            || is_sensitive_relative_path(&rt.to_string_lossy())
        {
            return Err((StatusCode::FORBIDDEN, "基於安全考量，無法存取敏感或受限路徑"));
        }
        resolve_safe_path(&ra, &rt.to_string_lossy())
            .map_err(|_| (StatusCode::FORBIDDEN, "沒有存取權限，禁止透過符號連結離開允許目錄"))?
    } else {
        // Assistant/tool explicitly mentioned an absolute path outside (or inside) workspace.
        if is_root_directory(&initial_anchor) {
            return Err((StatusCode::FORBIDDEN, "基於安全考量，不可直接存取磁碟根目錄"));
        }
        if is_sensitive_relative_path(&normalized_requested)
            || is_sensitive_relative_path(&initial_anchor.to_string_lossy())
        {
            return Err((StatusCode::FORBIDDEN, "基於安全考量，無法存取敏感檔案或資料夾"));
        }
        let real_anchor = fs::canonicalize(&initial_anchor)
            .map(|p| strip_win_verbatim(&p))
            .map_err(|_| (StatusCode::NOT_FOUND, "找不到檔案或資料夾"))?;
        if is_root_directory(&real_anchor) {
            return Err((StatusCode::FORBIDDEN, "基於安全考量，不可直接存取磁碟根目錄"));
        }
        if is_network_or_device_path(&real_anchor.to_string_lossy())
            || is_sensitive_relative_path(&real_anchor.to_string_lossy())
        {
            return Err((StatusCode::FORBIDDEN, "基於安全考量，無法存取敏感或受限路徑"));
        }
        real_anchor
    };

    let trimmed_subpath = raw_subpath.trim();
    if trimmed_subpath.is_empty() {
        return Ok(ResolvedThreadTarget {
            target: anchor.clone(),
            root_path: anchor,
            subpath: String::new(),
        });
    }
    if is_absolute_subpath(trimmed_subpath) {
        return Err((StatusCode::FORBIDDEN, "沒有存取權限，子路徑不可為絕對路徑"));
    }

    let anchor_meta = fs::metadata(&anchor).ok();
    if !anchor_meta.map(|m| m.is_dir()).unwrap_or(false) {
        return Err((StatusCode::BAD_REQUEST, "此路徑不是資料夾"));
    }

    let candidate = resolve_safe_path(&anchor, trimmed_subpath)
        .map_err(|_| (StatusCode::FORBIDDEN, "沒有存取權限，禁止跨目錄存取或敏感路徑"))?;
    if is_sensitive_relative_path(trimmed_subpath)
        || is_sensitive_relative_path(&candidate.to_string_lossy())
    {
        return Err((StatusCode::FORBIDDEN, "基於安全考量，無法存取敏感檔案或資料夾"));
    }
    let real_target = fs::canonicalize(&candidate)
        .map(|p| strip_win_verbatim(&p))
        .map_err(|_| (StatusCode::NOT_FOUND, "找不到檔案或資料夾"))?;
    if is_network_or_device_path(&real_target.to_string_lossy())
        || is_sensitive_relative_path(&real_target.to_string_lossy())
    {
        return Err((StatusCode::FORBIDDEN, "基於安全考量，無法存取敏感或受限路徑"));
    }
    resolve_safe_path(&anchor, &real_target.to_string_lossy())
        .map_err(|_| (StatusCode::FORBIDDEN, "沒有存取權限，禁止透過符號連結離開允許目錄"))?;

    let rel_subpath = relative_slash(&anchor, &candidate);
    let clean_sub = if rel_subpath == "." {
        String::new()
    } else {
        rel_subpath
    };
    Ok(ResolvedThreadTarget {
        target: real_target,
        root_path: anchor,
        subpath: clean_sub,
    })
}

fn parent_subpath_of(subpath: &str) -> Option<String> {
    if subpath.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = subpath.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 1 {
        return Some(String::new());
    }
    parts.pop();
    Some(parts.join("/"))
}

pub fn inspect_thread_entry(
    resolved: &ResolvedThreadTarget,
) -> Result<ThreadEntryResponse, (StatusCode, &'static str)> {
    let target = &resolved.target;
    let root_path = &resolved.root_path;
    let subpath = &resolved.subpath;

    let meta = fs::metadata(target).map_err(|_| (StatusCode::NOT_FOUND, "找不到檔案或資料夾"))?;
    let target_str = target.to_string_lossy().into_owned();
    let root_str = root_path.to_string_lossy().into_owned();
    let name = target
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| target_str.clone());

    if meta.is_dir() {
        let rd = fs::read_dir(target)
            .map_err(|_| (StatusCode::FORBIDDEN, "沒有讀取此資料夾的權限"))?;
        let mut items: Vec<ThreadEntryItem> = Vec::new();
        for entry in rd.flatten() {
            let dname = entry.file_name().to_string_lossy().into_owned();
            if dname == "." || dname == ".." || is_windows_device_segment(&dname) {
                continue;
            }
            let item_subpath = if subpath.is_empty() {
                dname.clone()
            } else {
                format!("{subpath}/{dname}")
            };
            if is_sensitive_relative_path(&item_subpath) {
                continue;
            }
            let full = target.join(&dname);
            let Ok(ft) = entry.file_type() else { continue };
            let mut is_directory = ft.is_dir();
            let mut size: Option<u64> = None;

            if ft.is_symlink() {
                let Ok(real) = fs::canonicalize(&full).map(|p| strip_win_verbatim(&p)) else {
                    continue;
                };
                if is_network_or_device_path(&real.to_string_lossy())
                    || is_sensitive_relative_path(&real.to_string_lossy())
                {
                    continue;
                }
                if resolve_safe_path(root_path, &real.to_string_lossy()).is_err() {
                    continue;
                }
                let Ok(lmeta) = fs::metadata(&real) else { continue };
                is_directory = lmeta.is_dir();
                if lmeta.is_file() {
                    size = Some(lmeta.len());
                }
            } else if ft.is_file() {
                size = fs::metadata(&full).ok().map(|m| m.len());
            } else if !is_directory {
                continue;
            }

            let image_mime = if is_directory {
                None
            } else {
                get_image_mime_type(&dname)
            };
            items.push(ThreadEntryItem {
                name: dname.clone(),
                subpath: item_subpath,
                path: full.to_string_lossy().into_owned(),
                is_directory,
                size,
                mime_type: if is_directory {
                    None
                } else {
                    Some(
                        image_mime
                            .map(String::from)
                            .unwrap_or_else(|| mime_type_for_path(&dname)),
                    )
                },
                is_image: if is_directory {
                    None
                } else {
                    Some(image_mime.is_some())
                },
            });
            if items.len() >= MAX_DIR_ENTRIES {
                break;
            }
        }

        items.sort_by(|a, b| {
            b.is_directory
                .cmp(&a.is_directory)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        return Ok(ThreadEntryResponse {
            kind: "directory".to_string(),
            name,
            path: target_str,
            root_path: root_str,
            subpath: subpath.clone(),
            parent_subpath: parent_subpath_of(subpath),
            size: None,
            mime_type: None,
            is_image: None,
            entries: Some(items),
        });
    }

    if meta.is_file() {
        let image_mime = get_image_mime_type(&target_str);
        return Ok(ThreadEntryResponse {
            kind: "file".to_string(),
            name,
            path: target_str.clone(),
            root_path: root_str,
            subpath: subpath.clone(),
            parent_subpath: parent_subpath_of(subpath),
            size: Some(meta.len()),
            mime_type: Some(
                image_mime
                    .map(String::from)
                    .unwrap_or_else(|| mime_type_for_path(&target_str)),
            ),
            is_image: Some(image_mime.is_some()),
            entries: None,
        });
    }

    Err((StatusCode::UNSUPPORTED_MEDIA_TYPE, "不支援預覽此檔案類型"))
}
