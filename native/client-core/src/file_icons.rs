//! Which icon stands for a file.

/// The Lucide icon for a file name. `fileIconName` in archived/apps/web/src/lib/fileIcons.ts is the same list.
pub fn file_icon(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "avif" | "heic" => "file-image",
        "md" | "mdx" | "markdown" | "txt" | "log" | "pdf" | "doc" | "docx" | "rtf" | "ppt" | "pptx" => "file-text",
        "json" | "jsonc" | "json5" | "jsonl" => "file-json",
        "csv" | "tsv" | "xls" | "xlsx" | "ods" => "file-spreadsheet",
        "zip" | "7z" | "rar" | "gz" | "tgz" | "tar" | "xz" | "zst" => "file-archive",
        "mp3" | "wav" | "m4a" | "ogg" | "flac" | "opus" | "aac" => "file-audio",
        "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" => "file-video",
        "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd" => "file-terminal",
        "toml" | "yaml" | "yml" | "ini" | "env" | "conf" | "cfg" | "lock" => "file-cog",
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "rs" | "py" | "go" | "c" | "h" | "cc" | "cpp" | "hpp"
        | "cs" | "java" | "kt" | "swift" | "rb" | "php" | "lua" | "vue" | "svelte" | "html" | "htm" | "css"
        | "scss" | "sql" | "xml" => "file-code-2",
        _ => "file",
    }
}
