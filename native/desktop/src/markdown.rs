//! Fast native Markdown parser for GPUI using `pulldown-cmark`.
//! Extracts structured blocks (headings, paragraphs, lists, fenced code blocks,
//! blockquotes, horizontal rules) and inline tokens including:
//! - File/folder/image references (from Markdown links, inline code, or bare paths)
//! - Clickable `thr_...` thread reference chips
//! - Normal `http://` / `https://` web links (kept distinct from file refs!)

use crate::file_ref::{ParsedFileRef, is_web_url, parse_file_ref};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Italic(String),
    Code(String),
    WebLink { label: String, url: String },
    FileRef { label: String, file_ref: ParsedFileRef },
    ThreadRef(String),
}

#[derive(Debug, Clone)]
pub enum MdBlock {
    Heading { level: u8, spans: Vec<InlineSpan> },
    Paragraph(Vec<InlineSpan>),
    BulletItem(Vec<InlineSpan>),
    CodeBlock { lang: String, code: String },
    Blockquote(Vec<InlineSpan>),
    Table {
        headers: Vec<Vec<InlineSpan>>,
        rows: Vec<Vec<Vec<InlineSpan>>>,
    },
    Rule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeTokenKind {
    Plain,
    Keyword,
    StringLit,
    Comment,
    Number,
    TypeName,
}

pub fn parse_markdown_blocks(src: &str) -> Vec<MdBlock> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);

    let parser = Parser::new_ext(src, opts);
    let mut blocks: Vec<MdBlock> = Vec::new();
    let mut cur_spans: Vec<InlineSpan> = Vec::new();

    let mut in_heading: Option<u8> = None;
    let mut in_item = false;
    let mut in_blockquote = false;
    let mut in_bold = false;
    let mut in_italic = false;
    let mut in_code_block: Option<(String, String)> = None;
    let mut in_link: Option<(String, String)> = None; // (url, accumulated_label)
    let mut in_table = false;
    let mut in_table_head = false;
    let mut table_headers: Vec<Vec<InlineSpan>> = Vec::new();
    let mut table_rows: Vec<Vec<Vec<InlineSpan>>> = Vec::new();
    let mut cur_row: Vec<Vec<InlineSpan>> = Vec::new();

    let flush_spans = |blocks: &mut Vec<MdBlock>,
                       spans: &mut Vec<InlineSpan>,
                       in_heading: Option<u8>,
                       in_item: bool,
                       in_blockquote: bool| {
        if spans.is_empty() {
            return;
        }
        let taken = std::mem::take(spans);
        if let Some(level) = in_heading {
            blocks.push(MdBlock::Heading { level, spans: taken });
        } else if in_item {
            blocks.push(MdBlock::BulletItem(taken));
        } else if in_blockquote {
            blocks.push(MdBlock::Blockquote(taken));
        } else {
            blocks.push(MdBlock::Paragraph(taken));
        }
    };

    for ev in parser {
        match ev {
            Event::Start(Tag::Heading { level, .. }) => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                in_heading = Some(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    _ => 4,
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                in_heading = None;
            }
            Event::Start(Tag::Paragraph) => {
                if !in_item && !in_blockquote {
                    flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                }
            }
            Event::End(TagEnd::Paragraph) => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
            }
            Event::Start(Tag::Item) => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                in_item = true;
            }
            Event::End(TagEnd::Item) => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                in_item = false;
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                in_blockquote = true;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                in_blockquote = false;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or("").to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                in_code_block = Some((lang, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((lang, code)) = in_code_block.take() {
                    blocks.push(MdBlock::CodeBlock {
                        lang,
                        code: code.trim_end_matches('\n').to_string(),
                    });
                }
            }
            Event::Start(Tag::Strong) => in_bold = true,
            Event::End(TagEnd::Strong) => in_bold = false,
            Event::Start(Tag::Emphasis) => in_italic = true,
            Event::End(TagEnd::Emphasis) => in_italic = false,
            Event::Start(Tag::Link { dest_url, .. }) => {
                in_link = Some((dest_url.to_string(), String::new()));
            }
            Event::End(TagEnd::Link) => {
                if let Some((url, label)) = in_link.take() {
                    let display = if label.is_empty() { url.clone() } else { label };
                    if is_web_url(&url) {
                        cur_spans.push(InlineSpan::WebLink { label: display, url });
                    } else if let Some(fr) = parse_file_ref(&url, &display) {
                        cur_spans.push(InlineSpan::FileRef {
                            label: display,
                            file_ref: fr,
                        });
                    } else {
                        cur_spans.push(InlineSpan::Text(display));
                    }
                }
            }
            Event::Code(code) => {
                if let Some((_, ref mut lbl)) = in_link {
                    lbl.push_str(&code);
                } else if is_thread_id(&code) {
                    cur_spans.push(InlineSpan::ThreadRef(code.to_string()));
                } else if let Some(fr) = parse_file_ref(&code, "") {
                    cur_spans.push(InlineSpan::FileRef {
                        label: fr.name.clone(),
                        file_ref: fr,
                    });
                } else {
                    cur_spans.push(InlineSpan::Code(code.to_string()));
                }
            }
            Event::Text(text) => {
                if let Some((_, ref mut buf)) = in_code_block {
                    buf.push_str(&text);
                } else if let Some((_, ref mut lbl)) = in_link {
                    lbl.push_str(&text);
                } else if in_bold {
                    cur_spans.push(InlineSpan::Bold(text.to_string()));
                } else if in_italic {
                    cur_spans.push(InlineSpan::Italic(text.to_string()));
                } else {
                    push_text_with_refs(&text, &mut cur_spans);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, ref mut buf)) = in_code_block {
                    buf.push('\n');
                } else {
                    cur_spans.push(InlineSpan::Text(" ".to_string()));
                }
            }
            Event::Rule => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                blocks.push(MdBlock::Rule);
            }
            Event::Start(Tag::Table(_)) => {
                flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
                in_table = true;
                table_headers.clear();
                table_rows.clear();
                cur_row.clear();
            }
            Event::End(TagEnd::Table) => {
                if in_table {
                    blocks.push(MdBlock::Table {
                        headers: std::mem::take(&mut table_headers),
                        rows: std::mem::take(&mut table_rows),
                    });
                    in_table = false;
                    in_table_head = false;
                }
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                cur_row.clear();
            }
            Event::End(TagEnd::TableHead) => {
                table_headers = std::mem::take(&mut cur_row);
                in_table_head = false;
            }
            Event::Start(Tag::TableRow) => {
                cur_row.clear();
            }
            Event::End(TagEnd::TableRow) => {
                if !in_table_head {
                    table_rows.push(std::mem::take(&mut cur_row));
                }
            }
            Event::Start(Tag::TableCell) => {
                cur_spans.clear();
            }
            Event::End(TagEnd::TableCell) => {
                cur_row.push(std::mem::take(&mut cur_spans));
            }
            _ => {}
        }
    }

    flush_spans(&mut blocks, &mut cur_spans, in_heading, in_item, in_blockquote);
    blocks
}

fn is_thread_id(s: &str) -> bool {
    let t = s.trim();
    t.starts_with("thr_") && t.len() >= 8 && t.len() <= 24 && t[4..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Scans plain text for inline `thr_...` IDs, `http(s)://` URLs, and bare file/folder paths.
fn push_text_with_refs(text: &str, out: &mut Vec<InlineSpan>) {
    let mut plain_buf = String::new();
    for token in text.split_inclusive(|c: char| c.is_whitespace()) {
        let trimmed_ws = token.trim_end();
        let trailing_ws = &token[trimmed_ws.len()..];
        let leading_punct_len = trimmed_ws
            .chars()
            .take_while(|c| matches!(c, '(' | '[' | '"' | '\'' | '（'))
            .map(|c| c.len_utf8())
            .sum::<usize>();
        let lead = &trimmed_ws[..leading_punct_len];
        let rest = &trimmed_ws[leading_punct_len..];
        let core = rest.trim_end_matches(|c| matches!(c, ')' | ']' | ',' | '.' | ';' | '，' | '。' | '；' | '）' | '"' | '\''));
        let trail_punct = &rest[core.len()..];

        let special = if is_thread_id(core) {
            Some(InlineSpan::ThreadRef(core.to_string()))
        } else if is_web_url(core) {
            Some(InlineSpan::WebLink {
                label: core.to_string(),
                url: core.to_string(),
            })
        } else if looks_like_bare_path(core) {
            parse_file_ref(core, "").map(|fr| InlineSpan::FileRef {
                label: core.to_string(),
                file_ref: fr,
            })
        } else {
            None
        };

        if let Some(span) = special {
            plain_buf.push_str(lead);
            if !plain_buf.is_empty() {
                out.push(InlineSpan::Text(std::mem::take(&mut plain_buf)));
            }
            out.push(span);
            plain_buf.push_str(trail_punct);
            plain_buf.push_str(trailing_ws);
        } else {
            plain_buf.push_str(token);
        }
    }
    if !plain_buf.is_empty() {
        out.push(InlineSpan::Text(plain_buf));
    }
}

fn looks_like_bare_path(s: &str) -> bool {
    if s.len() < 3 {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("file:///") {
        return true;
    }
    // Windows drive path `C:\...` or `C:/...`
    if s.len() >= 3 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':' && (s.as_bytes()[2] == b'\\' || s.as_bytes()[2] == b'/') {
        return true;
    }
    // POSIX path or relative path with slash
    if s.starts_with('/') || s.starts_with("./") || s.starts_with("../") {
        return true;
    }
    if s.contains('/') && !s.starts_with("http") {
        return true;
    }
    false
}

/// Lightweight native syntax highlighter for fenced code blocks.
pub fn highlight_code_line(lang: &str, line: &str) -> Vec<(CodeTokenKind, String)> {
    let lang_l = lang.to_ascii_lowercase();
    let hash_comment = matches!(lang_l.as_str(), "py" | "python" | "sh" | "bash" | "zsh" | "ps1" | "powershell" | "yaml" | "yml" | "toml");
    let slash_comment = matches!(lang_l.as_str(), "rs" | "rust" | "ts" | "tsx" | "js" | "jsx" | "c" | "cpp" | "go" | "java" | "css" | "json" | "jsonc" | "");

    let keywords: &[&str] = match lang_l.as_str() {
        "rs" | "rust" => &[
            "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "match", "if", "else",
            "for", "while", "loop", "return", "use", "mod", "async", "await", "move", "const",
            "static", "type", "where", "true", "false", "Some", "None", "Ok", "Err", "self", "Self",
        ],
        "ts" | "tsx" | "js" | "jsx" => &[
            "function", "const", "let", "var", "return", "if", "else", "for", "while", "switch",
            "case", "break", "import", "export", "from", "default", "interface", "type", "class",
            "extends", "new", "async", "await", "try", "catch", "throw", "true", "false", "null", "undefined",
        ],
        "py" | "python" => &[
            "def", "class", "return", "if", "elif", "else", "for", "while", "in", "import", "from",
            "as", "with", "try", "except", "finally", "raise", "async", "await", "True", "False", "None", "and", "or", "not",
        ],
        "json" | "jsonc" => &["true", "false", "null"],
        _ => &[
            "if", "else", "for", "while", "return", "fn", "function", "const", "let", "true", "false", "null",
        ],
    };

    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut plain = String::new();

    let flush_plain = |plain: &mut String, out: &mut Vec<(CodeTokenKind, String)>| {
        if !plain.is_empty() {
            out.push((CodeTokenKind::Plain, std::mem::take(plain)));
        }
    };

    while i < chars.len() {
        // Line comments
        if slash_comment && i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '/' {
            flush_plain(&mut plain, &mut out);
            out.push((CodeTokenKind::Comment, chars[i..].iter().collect()));
            break;
        }
        if hash_comment && chars[i] == '#' {
            flush_plain(&mut plain, &mut out);
            out.push((CodeTokenKind::Comment, chars[i..].iter().collect()));
            break;
        }
        // Strings
        if chars[i] == '"' || chars[i] == '\'' || chars[i] == '`' {
            flush_plain(&mut plain, &mut out);
            let quote = chars[i];
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push((CodeTokenKind::StringLit, chars[start..i].iter().collect()));
            continue;
        }
        // Numbers
        if chars[i].is_ascii_digit()
            && (i == 0 || !chars[i - 1].is_ascii_alphanumeric() && chars[i - 1] != '_')
        {
            flush_plain(&mut plain, &mut out);
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_hexdigit()
                    || matches!(chars[i], '.' | '_' | 'x' | 'X' | 'b' | 'o'))
            {
                i += 1;
            }
            out.push((CodeTokenKind::Number, chars[start..i].iter().collect()));
            continue;
        }
        // Identifiers / Keywords / Types
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if keywords.contains(&word.as_str()) {
                flush_plain(&mut plain, &mut out);
                out.push((CodeTokenKind::Keyword, word));
            } else if word.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false)
                && word.len() > 1
            {
                flush_plain(&mut plain, &mut out);
                out.push((CodeTokenKind::TypeName, word));
            } else {
                plain.push_str(&word);
            }
            continue;
        }
        plain.push(chars[i]);
        i += 1;
    }
    flush_plain(&mut plain, &mut out);
    if out.is_empty() {
        out.push((CodeTokenKind::Plain, String::new()));
    }
    out
}
