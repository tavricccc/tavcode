//! Colours for source code: comments, strings, numbers and keywords, which is enough to read by.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Comment,
    String,
    Number,
    Keyword,
    Added,
    Removed,
}

/// Anything larger is machine-made, and would be read again on every frame.
const MAX_BYTES: usize = 200 * 1024;

struct Syntax {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    keywords: &'static [&'static str],
}

const C_BLOCK: Option<(&str, &str)> = Some(("/*", "*/"));

const RUST: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self",
    "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
];
const SCRIPT: &[&str] = &[
    "abstract", "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "declare", "default",
    "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for", "from", "function", "if",
    "implements", "import", "in", "instanceof", "interface", "let", "new", "null", "of", "private", "protected",
    "public", "readonly", "return", "satisfies", "static", "super", "switch", "this", "throw", "true", "try", "type",
    "typeof", "undefined", "var", "void", "while", "yield",
];
const PYTHON: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except",
    "False", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "None", "nonlocal", "not",
    "or", "pass", "raise", "return", "self", "True", "try", "while", "with", "yield",
];
/// C, C++, C#, Java, Kotlin, Swift, Go, PHP and Dart share most of their words.
const C_LIKE: &[&str] = &[
    "abstract", "auto", "bool", "boolean", "break", "byte", "case", "catch", "chan", "char", "class", "const",
    "constexpr", "continue", "default", "defer", "delete", "do", "double", "echo", "else", "enum", "extends",
    "extension", "extern", "false", "final", "finally", "float", "for", "foreach", "fun", "func", "function", "go",
    "guard", "if", "implements", "import", "in", "include", "init", "inline", "int", "interface", "internal", "is",
    "let", "long", "map", "namespace", "new", "nil", "null", "nullptr", "object", "operator", "override", "package",
    "private", "protected", "protocol", "public", "range", "return", "sealed", "select", "self", "short", "sizeof",
    "static", "string", "struct", "super", "switch", "template", "this", "throw", "throws", "true", "try", "type",
    "typedef", "typename", "union", "unsigned", "using", "val", "var", "virtual", "void", "volatile", "when", "where",
    "while", "yield",
];
const SHELL: &[&str] = &[
    "begin", "break", "case", "catch", "continue", "do", "done", "elif", "else", "elseif", "end", "esac", "exit",
    "export", "false", "fi", "finally", "for", "foreach", "function", "if", "in", "local", "param", "process",
    "return", "set", "switch", "then", "throw", "true", "try", "until", "while",
];
const RUBY_LUA: &[&str] = &[
    "and", "begin", "break", "class", "def", "do", "else", "elseif", "elsif", "end", "ensure", "false", "for",
    "function", "if", "in", "local", "module", "nil", "not", "or", "require", "rescue", "return", "self", "then",
    "true", "unless", "until", "when", "while", "yield",
];
const SQL: &[&str] = &[
    "add", "all", "alter", "and", "as", "asc", "begin", "between", "by", "case", "commit", "create", "default",
    "delete", "desc", "distinct", "drop", "else", "end", "exists", "foreign", "from", "group", "having", "if", "in",
    "index", "inner", "insert", "into", "is", "join", "key", "left", "like", "limit", "not", "null", "offset", "on",
    "or", "order", "outer", "primary", "references", "right", "select", "set", "table", "then", "union", "unique",
    "update", "values", "view", "when", "where", "with",
];
const VALUES: &[&str] = &["true", "false", "null", "yes", "no", "on", "off"];

/// `lang` is the name after a code fence or the extension of a file.
fn syntax(lang: &str) -> Option<Syntax> {
    let of = |line_comments, block_comment, quotes, keywords| Syntax { line_comments, block_comment, quotes, keywords };
    Some(match lang {
        "rs" | "rust" => of(&["//"], C_BLOCK, "\"", RUST),
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "javascript" | "typescript" | "vue" | "svelte" => {
            of(&["//"], C_BLOCK, "\"'`", SCRIPT)
        }
        "py" | "python" | "pyi" => of(&["#"], None, "\"'", PYTHON),
        "c" | "h" | "cc" | "cpp" | "hpp" | "c++" | "cs" | "csharp" | "java" | "kt" | "kotlin" | "swift" | "go"
        | "php" | "dart" | "m" | "mm" => of(&["//"], C_BLOCK, "\"'`", C_LIKE),
        "sh" | "bash" | "zsh" | "shell" | "console" => of(&["#"], None, "\"'", SHELL),
        "ps1" | "powershell" | "pwsh" | "psm1" => of(&["#"], Some(("<#", "#>")), "\"'", SHELL),
        "rb" | "ruby" => of(&["#"], None, "\"'", RUBY_LUA),
        "lua" => of(&["--"], Some(("--[[", "]]")), "\"'", RUBY_LUA),
        "sql" => of(&["--"], C_BLOCK, "'\"", SQL),
        "json" | "jsonc" | "json5" | "jsonl" => of(&["//"], C_BLOCK, "\"", VALUES),
        "toml" | "yaml" | "yml" | "lock" | "env" | "conf" | "cfg" | "dockerfile" | "makefile" => {
            of(&["#"], None, "\"'", VALUES)
        }
        "ini" => of(&[";", "#"], None, "\"", VALUES),
        "css" | "scss" | "less" => of(&[], C_BLOCK, "\"'", &[]),
        "html" | "htm" | "xml" | "svg" | "xaml" => of(&[], Some(("<!--", "-->")), "\"", &[]),
        _ => return None,
    })
}

/// The language of a file, as [`highlight`] takes it.
pub fn language_of(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(_, ext)| ext)
}

/// Coloured parts in order, without overlaps. Unknown languages have none.
pub fn highlight(source: &str, lang: &str) -> Vec<(Range<usize>, Token)> {
    if source.len() > MAX_BYTES { Vec::new() } else { highlight_file(source, lang) }
}

/// The same whatever the size. Keep the result.
pub fn highlight_file(source: &str, lang: &str) -> Vec<(Range<usize>, Token)> {
    let lang = lang.to_ascii_lowercase();
    if matches!(lang.as_str(), "diff" | "patch") {
        return changed_lines(source);
    }
    let Some(syntax) = syntax(&lang) else { return Vec::new() };
    let markup = matches!(lang.as_str(), "html" | "htm" | "xml" | "svg" | "xaml");
    let word = |c: char| c.is_alphanumeric() || c == '_' || (markup && c == '-');
    let mut found = Vec::new();
    let mut previous = '\n';
    let mut at = 0;
    while let Some(c) = source[at..].chars().next() {
        let rest = &source[at..];
        let block = syntax.block_comment.filter(|(open, _)| rest.starts_with(open));
        let (len, token) = if let Some((open, close)) = block {
            let len = rest[open.len()..].find(close).map_or(rest.len(), |end| open.len() + end + close.len());
            (len, Some(Token::Comment))
        } else if syntax.line_comments.iter().any(|mark| {
            // `a#b`, `http://` and `i--` hold no comment.
            rest.starts_with(mark) && (previous.is_whitespace() || (*mark == "//" && previous != ':'))
        }) {
            (rest.find('\n').unwrap_or(rest.len()), Some(Token::Comment))
        } else if syntax.quotes.contains(c) && (c != '\'' || !previous.is_alphanumeric() || lang == "py" || lang == "python") {
            string(rest, c, lang.as_str()).map_or((c.len_utf8(), None), |len| (len, Some(Token::String)))
        } else if c.is_ascii_digit() {
            // `1.5e3`, `0xff` and `10_000`, but only the first number of `0..10`.
            let mut end = 0;
            let bytes = rest.as_bytes();
            while let Some(b) = bytes.get(end) {
                let point = *b == b'.' && bytes.get(end + 1).is_some_and(u8::is_ascii_digit);
                if !(b.is_ascii_alphanumeric() || *b == b'_' || point) {
                    break;
                }
                end += 1;
            }
            (end, Some(Token::Number))
        } else if word(c) {
            let len = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
            let text = &rest[..len];
            let keyword = if markup {
                matches!(previous, '<' | '/') && source[..at].trim_end_matches('/').ends_with('<')
            } else if lang == "sql" {
                syntax.keywords.contains(&text.to_ascii_lowercase().as_str())
            } else {
                syntax.keywords.contains(&text)
            };
            (len, keyword.then_some(Token::Keyword))
        } else {
            (c.len_utf8(), None)
        };
        if let Some(token) = token {
            found.push((at..at + len, token));
        }
        previous = source[at..at + len].chars().next_back().unwrap_or(c);
        at += len;
    }
    found
}

/// The length of the string that starts with `quote`, or `None` when it is never closed.
fn string(text: &str, quote: char, lang: &str) -> Option<usize> {
    let triple = match quote {
        '"' => "\"\"\"",
        '\'' => "'''",
        _ => "```",
    };
    if quote != '`' && text.starts_with(triple) {
        return Some(text[3..].find(triple).map_or(text.len(), |end| end + 6));
    }
    let many_lines = quote == '`' || matches!(lang, "rs" | "rust" | "sh" | "bash" | "zsh" | "shell" | "html" | "xml" | "svg");
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '\n' if !many_lines => return None,
            c if c == quote => return Some(at + 1),
            _ => {}
        }
    }
    None
}

fn changed_lines(source: &str) -> Vec<(Range<usize>, Token)> {
    let mut at = 0;
    let mut found = Vec::new();
    for line in source.split_inclusive('\n') {
        let token = match line.as_bytes().first() {
            _ if line.starts_with("+++") || line.starts_with("---") || line.starts_with("@@") => Some(Token::Comment),
            Some(b'+') => Some(Token::Added),
            Some(b'-') => Some(Token::Removed),
            _ => None,
        };
        if let Some(token) = token {
            found.push((at..at + line.trim_end_matches('\n').len(), token));
        }
        at += line.len();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts<'a>(source: &'a str, lang: &str) -> Vec<(&'a str, Token)> {
        highlight(source, lang).into_iter().map(|(range, token)| (&source[range], token)).collect()
    }

    #[test]
    fn colours_code() {
        use Token::*;
        assert_eq!(
            parts("let a = \"x // y\"; // 註解\nfoo<'a>(0..10)", "rs"),
            [("let", Keyword), ("\"x // y\"", String), ("// 註解", Comment), ("0", Number), ("10", Number)]
        );
        assert_eq!(parts("don't # no\nf'x' a#b", "py"), [("# no", Comment), ("'x'", String)]);
        assert_eq!(parts("url: http://a 'b'", "yaml"), [("'b'", String)]);
        assert_eq!(parts("SELECT a -- x", "sql"), [("SELECT", Keyword), ("-- x", Comment)]);
        assert_eq!(parts("<my-tag a=\"1\"></my-tag>", "html"), [("my-tag", Keyword), ("\"1\"", String), ("my-tag", Keyword)]);
        assert_eq!(parts("+++ b\n+a\n-b\n c", "diff"), [("+++ b", Comment), ("+a", Added), ("-b", Removed)]);
        assert!(parts("let a = 1", "text").is_empty());
    }

    #[test]
    fn unfinished_code_still_ends() {
        for source in ["/* a", "\"abc", "'''x", "`a\nb", "1.", "'"] {
            for lang in ["ts", "py", "rs", "css"] {
                assert!(highlight(source, lang).iter().all(|(range, _)| range.end <= source.len()), "{source}");
            }
        }
    }
}
