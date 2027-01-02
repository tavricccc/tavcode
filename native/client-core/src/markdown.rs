//! Markdown for conversation text, producing the same structure as the web's
//! `archived/apps/web/src/lib/markdown.ts`: GitHub flavour, single line breaks kept, file and
//! thread references as chips, and raw HTML shown as text.

use crate::file_ref::{ParsedFileRef, find_bare_paths, parse_codespan_file_ref, parse_file_ref, parse_link_file_ref};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::hash::{Hash, Hasher};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq)]
pub enum SpanKind {
    /// May contain `\n`, which always breaks the line.
    Text,
    Code,
    File(Box<ParsedFileRef>),
    Thread,
    /// A task list checkbox.
    Task(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    pub kind: SpanKind,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub link: Option<String>,
}

impl Span {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: SpanKind::Text,
            bold: false,
            italic: false,
            strike: false,
            link: None,
        }
    }

    fn like(&self, text: String, kind: SpanKind) -> Self {
        Self { text, kind, ..self.clone() }
    }

    fn same_style(&self, other: &Self) -> bool {
        self.kind == SpanKind::Text
            && other.kind == SpanKind::Text
            && (self.bold, self.italic, self.strike) == (other.bold, other.italic, other.strike)
            && self.link == other.link
    }
}

impl Hash for Span {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text.hash(state);
        (self.bold, self.italic, self.strike, &self.link).hash(state);
        match &self.kind {
            SpanKind::Text => 0u8.hash(state),
            SpanKind::Code => 1u8.hash(state),
            SpanKind::Thread => 2u8.hash(state),
            SpanKind::Task(done) => (3u8, done).hash(state),
            SpanKind::File(file) => (4u8, &file.path, file.line, file.end_line).hash(state),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Hash)]
pub enum Block {
    /// Inline content without its own margins, as in a tight list item.
    Tight(Vec<Span>),
    Paragraph(Vec<Span>),
    Heading(u8, Vec<Span>),
    Code { lang: String, text: String },
    Quote(Vec<Block>),
    List { start: Option<u64>, items: Vec<Vec<Block>> },
    Table { head: Vec<Vec<Span>>, rows: Vec<Vec<Vec<Span>>> },
    Rule,
}

/// Stands in for a literal `*` so that `\*\*` is never mistaken for bold.
const ESCAPED_STAR: char = '\u{E000}';

struct Frame {
    tag: FrameTag,
    blocks: Vec<Block>,
}

enum FrameTag {
    Root,
    Quote,
    List(Option<u64>, Vec<Vec<Block>>),
    Item,
}

#[derive(Default)]
struct Builder {
    stack: Vec<Frame>,
    spans: Vec<Span>,
    bold: usize,
    italic: usize,
    strike: usize,
    link: Option<(String, Vec<Span>)>,
    image: Option<(String, String)>,
    code: Option<(String, String)>,
    table: Option<(Vec<Vec<Span>>, Vec<Vec<Vec<Span>>>)>,
    row: Vec<Vec<Span>>,
}

pub fn parse_markdown(source: &str) -> Vec<Block> {
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut b = Builder {
        stack: vec![Frame { tag: FrameTag::Root, blocks: Vec::new() }],
        ..Builder::default()
    };
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        b.event(event, range, source);
    }
    b.close_inline();
    while b.stack.len() > 1 {
        b.close_container();
    }
    b.stack.pop().map(|root| root.blocks).unwrap_or_default()
}

/// Text typed by the user: only file links, bare paths and thread ids are special.
pub fn parse_user_text(source: &str) -> Vec<Block> {
    let mut spans = Vec::new();
    let mut rest = source;
    while let Some((before, file, after)) = next_file_link(rest) {
        push_references(&Span::text(before), &mut spans, false);
        spans.push(file_span(&Span::text(""), file));
        rest = after;
    }
    push_references(&Span::text(rest), &mut spans, false);
    vec![Block::Tight(spans)]
}

/// The next `[label](file:///...)` in the text.
pub fn next_file_link(text: &str) -> Option<(&str, ParsedFileRef, &str)> {
    let mut from = 0;
    while let Some(found) = text[from..].find("](") {
        let middle = from + found;
        from = middle + 2;
        let target = &text[middle + 2..];
        let end = link_end(target);
        let open = text[..middle].rfind('[').filter(|at| {
            let label = &text[at + 1..middle];
            !label.is_empty() && !label.contains([']', '\n'])
        });
        let (Some(end), Some(open)) = (end, open) else { continue };
        let href = &target[..end];
        if !href.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:///")) {
            continue;
        }
        if let Some(file) = parse_file_ref(href, &text[open + 1..middle]) {
            return Some((&text[..open], file, &target[end + 1..]));
        }
    }
    None
}

/// Where the `)` of a link is. The address may hold pairs of its own, as in `Program%20Files%20(x86)`.
fn link_end(target: &str) -> Option<usize> {
    let mut open = 0;
    for (at, c) in target.char_indices() {
        match c {
            '(' => open += 1,
            ')' if open == 0 => return Some(at),
            ')' => open -= 1,
            c if c.is_whitespace() => return None,
            _ => {}
        }
    }
    None
}

impl Builder {
    fn event(&mut self, event: Event, range: Range<usize>, source: &str) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if let Some((_, code)) = &mut self.code {
                    code.push_str(&text);
                    return;
                }
                let escaped = text.starts_with('*') && source[..range.start].ends_with('\\');
                if escaped {
                    self.text(&text.replacen('*', &ESCAPED_STAR.to_string(), 1));
                } else {
                    self.text(&text);
                }
            }
            Event::Code(code) => self.inline(code.to_string(), SpanKind::Code),
            Event::Html(html) | Event::InlineHtml(html) => self.text(&html),
            Event::SoftBreak | Event::HardBreak => self.text("\n"),
            Event::Rule => {
                self.close_inline();
                self.push(Block::Rule);
            }
            Event::TaskListMarker(done) => self.inline(String::new(), SpanKind::Task(done)),
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph | Tag::Heading { .. } | Tag::HtmlBlock => self.close_inline(),
            Tag::BlockQuote(_) => self.open(FrameTag::Quote),
            Tag::List(start) => self.open(FrameTag::List(start, Vec::new())),
            Tag::Item => self.open(FrameTag::Item),
            Tag::CodeBlock(kind) => {
                self.close_inline();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("text").to_string(),
                    CodeBlockKind::Indented => "text".to_string(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::Table(_) => {
                self.close_inline();
                self.table = Some((Vec::new(), Vec::new()));
            }
            Tag::TableHead | Tag::TableRow => self.row.clear(),
            Tag::TableCell => self.spans.clear(),
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => {
                let outer = std::mem::take(&mut self.spans);
                self.link = Some((dest_url.to_string(), outer));
            }
            Tag::Image { dest_url, .. } => self.image = Some((dest_url.to_string(), String::new())),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => {
                let spans = self.take_spans();
                if !spans.is_empty() {
                    self.push(Block::Paragraph(spans));
                }
            }
            TagEnd::Heading(level) => {
                let spans = self.take_spans();
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    _ => 4,
                };
                self.push(Block::Heading(level, spans));
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item => {
                self.close_inline();
                self.close_container();
            }
            TagEnd::CodeBlock => {
                if let Some((lang, mut text)) = self.code.take() {
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    self.push(Block::Code { lang, text });
                }
            }
            TagEnd::TableCell => {
                let cell = self.take_spans();
                self.row.push(cell);
            }
            TagEnd::TableHead => {
                let row = std::mem::take(&mut self.row);
                if let Some((head, _)) = &mut self.table {
                    *head = row;
                }
            }
            TagEnd::TableRow => {
                let row = std::mem::take(&mut self.row);
                if let Some((_, rows)) = &mut self.table {
                    rows.push(row);
                }
            }
            TagEnd::Table => {
                if let Some((head, rows)) = self.table.take() {
                    self.push(Block::Table { head, rows });
                }
            }
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link => {
                if let Some((href, outer)) = self.link.take() {
                    let content = std::mem::replace(&mut self.spans, outer);
                    self.finish_link(href.trim(), content);
                }
            }
            TagEnd::Image => {
                if let Some((href, alt)) = self.image.take() {
                    match parse_file_ref(&href, "") {
                        Some(file) if file.kind == crate::file_ref::RefKind::Image => {
                            self.spans.push(file_span(&self.styled(String::new()), file));
                        }
                        _ => self.text(if alt.is_empty() { &href } else { &alt }),
                    }
                }
            }
            _ => {}
        }
    }

    fn finish_link(&mut self, href: &str, content: Vec<Span>) {
        let label: String = content.iter().map(|span| span.text.as_str()).collect();
        if let Some(file) = parse_link_file_ref(href, &label) {
            self.spans.push(file_span(&self.styled(String::new()), file));
        } else if is_external_link(href) {
            self.spans.extend(content.into_iter().map(|span| Span { link: Some(href.to_string()), ..span }));
        } else {
            self.spans.extend(content);
        }
    }

    fn styled(&self, text: String) -> Span {
        Span {
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            ..Span::text(text)
        }
    }

    fn text(&mut self, text: &str) {
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(text);
            return;
        }
        let span = self.styled(text.to_string());
        match self.spans.last_mut() {
            Some(last) if last.same_style(&span) => last.text.push_str(text),
            _ => self.spans.push(span),
        }
    }

    fn inline(&mut self, text: String, kind: SpanKind) {
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(&text);
            return;
        }
        let span = self.styled(text);
        let text = span.text.clone();
        self.spans.push(span.like(text, kind));
    }

    fn take_spans(&mut self) -> Vec<Span> {
        finish_spans(std::mem::take(&mut self.spans))
    }

    /// Loose inline content belongs to a tight list item.
    fn close_inline(&mut self) {
        let spans = self.take_spans();
        if !spans.is_empty() {
            self.push(Block::Tight(spans));
        }
    }

    fn push(&mut self, block: Block) {
        if let Some(frame) = self.stack.last_mut() {
            frame.blocks.push(block);
        }
    }

    fn open(&mut self, tag: FrameTag) {
        self.close_inline();
        self.stack.push(Frame { tag, blocks: Vec::new() });
    }

    fn close_container(&mut self) {
        let Some(Frame { tag, blocks }) = self.stack.pop() else { return };
        match tag {
            FrameTag::Root => self.stack.push(Frame { tag, blocks }),
            FrameTag::Quote => self.push(Block::Quote(blocks)),
            FrameTag::List(start, items) => self.push(Block::List { start, items }),
            FrameTag::Item => {
                if let Some(Frame { tag: FrameTag::List(_, items), .. }) = self.stack.last_mut() {
                    items.push(blocks);
                }
            }
        }
    }
}

fn is_external_link(href: &str) -> bool {
    let lower = href.to_ascii_lowercase();
    ["http:", "https:", "mailto:", "vscode:", "vscode-insiders:", "cursor:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

fn file_span(style: &Span, file: ParsedFileRef) -> Span {
    style.like(file_label(&file), SpanKind::File(Box::new(file)))
}

/// The name a file or folder is shown by, with its line numbers.
pub fn file_label(file: &ParsedFileRef) -> String {
    format!("{}{}", file.name, file.line_badge())
}

/// Turns collected inline content into final spans: bold next to CJK text, then references.
fn finish_spans(spans: Vec<Span>) -> Vec<Span> {
    let mut out = Vec::with_capacity(spans.len());
    for mut span in bold_beside_cjk(spans) {
        match span.kind {
            SpanKind::Text => {
                span.text = span.text.replace(ESCAPED_STAR, "*");
                let linked = span.link.is_some();
                push_references(&span, &mut out, !linked);
            }
            SpanKind::Code => match parse_codespan_file_ref(&span.text) {
                Some(file) if span.link.is_none() => out.push(file_span(&span, file)),
                _ => out.push(span),
            },
            _ => out.push(span),
        }
    }
    trim_edges(&mut out);
    out
}

fn trim_edges(spans: &mut Vec<Span>) {
    if let Some(first) = spans.first_mut().filter(|span| span.kind == SpanKind::Text) {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = spans.last_mut().filter(|span| span.kind == SpanKind::Text) {
        last.text = last.text.trim_end().to_string();
    }
    spans.retain(|span| span.kind != SpanKind::Text || !span.text.is_empty());
}

/// CommonMark rejects bold that ends in punctuation right before CJK text, e.g. `**「重點」**是`,
/// and leaves the stars in the text. The web accepts it, so pair the leftover stars here.
fn bold_beside_cjk(spans: Vec<Span>) -> Vec<Span> {
    let marks: Vec<(usize, usize)> = spans
        .iter()
        .enumerate()
        .filter(|(_, span)| span.kind == SpanKind::Text && !span.bold)
        .flat_map(|(i, span)| span.text.match_indices("**").map(move |(at, _)| (i, at)))
        .collect();
    if marks.len() < 2 {
        return spans;
    }
    let char_before = |&(i, at): &(usize, usize)| {
        spans[i].text[..at].chars().next_back().or_else(|| i.checked_sub(1).and_then(|p| spans[p].text.chars().next_back()))
    };
    let char_after = |&(i, at): &(usize, usize)| {
        spans[i].text[at + 2..].chars().next().or_else(|| spans.get(i + 1).and_then(|next| next.text.chars().next()))
    };
    let mut pairs = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    for mark in marks {
        match open {
            None if char_after(&mark).is_some_and(|c| !c.is_whitespace() && c != '*') => open = Some(mark),
            Some(start) if char_before(&mark).is_some_and(|c| !c.is_whitespace()) => {
                let same_line = (start.0..=mark.0).all(|i| {
                    let from = if i == start.0 { start.1 } else { 0 };
                    let to = if i == mark.0 { mark.1 } else { spans[i].text.len() };
                    !spans[i].text[from..to].contains('\n')
                });
                if same_line {
                    pairs.push((start, mark));
                    open = None;
                } else {
                    open = Some(mark);
                }
            }
            _ => {}
        }
    }
    if pairs.is_empty() {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len() + pairs.len() * 2);
    let mut bold = false;
    let mut marks = pairs.into_iter().flat_map(|(a, b)| [a, b]).peekable();
    for (i, span) in spans.into_iter().enumerate() {
        let mut cursor = 0;
        let mut push = |text: &str, bold: bool| {
            if !text.is_empty() {
                let mut part = span.like(text.to_string(), span.kind.clone());
                part.bold |= bold;
                out.push(part);
            }
        };
        while let Some((_, at)) = marks.next_if(|(at_span, _)| *at_span == i) {
            push(&span.text[cursor..at], bold);
            cursor = at + 2;
            bold = !bold;
        }
        if cursor == 0 && !matches!(span.kind, SpanKind::Text) {
            let mut whole = span;
            whole.bold |= bold;
            out.push(whole);
        } else {
            push(&span.text[cursor..], bold);
        }
    }
    out
}

/// Splits text into plain runs, file chips, thread chips and (optionally) bare web links.
fn push_references(span: &Span, out: &mut Vec<Span>, autolink: bool) {
    enum Found {
        File(ParsedFileRef),
        Thread,
        Url,
    }
    let text = span.text.as_str();
    let mut found: Vec<(Range<usize>, Found)> = Vec::new();
    if autolink {
        found.extend(find_urls(text).into_iter().map(|range| (range, Found::Url)));
    }
    if span.link.is_none() {
        let free = |range: &Range<usize>, found: &[(Range<usize>, Found)]| {
            found.iter().all(|(taken, _)| range.end <= taken.start || range.start >= taken.end)
        };
        for (range, file) in find_bare_paths(text) {
            if free(&range, &found) {
                found.push((range, Found::File(file)));
            }
        }
        for range in find_thread_ids(text) {
            if free(&range, &found) {
                found.push((range, Found::Thread));
            }
        }
    }
    found.sort_by_key(|(range, _)| range.start);
    let mut cursor = 0;
    for (range, kind) in found {
        if range.start > cursor {
            out.push(span.like(text[cursor..range.start].to_string(), SpanKind::Text));
        }
        cursor = range.end;
        let piece = &text[range];
        out.push(match kind {
            Found::File(file) => file_span(span, file),
            Found::Thread => span.like(piece.to_ascii_lowercase(), SpanKind::Thread),
            Found::Url => {
                let href = if piece.starts_with("www.") { format!("http://{piece}") } else { piece.to_string() };
                Span { link: Some(href), ..span.like(piece.to_string(), SpanKind::Text) }
            }
        });
    }
    if cursor < text.len() {
        out.push(span.like(text[cursor..].to_string(), SpanKind::Text));
    }
}

/// Bare `http(s)://` and `www.` addresses, as in GitHub flavoured Markdown.
fn find_urls(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = ["https://", "http://", "www."].iter().filter_map(|p| text[from..].find(p)).min() {
        let start = from + at;
        let rest = &text[start..];
        let stop = |c: char| c.is_whitespace() || "<，。；：、！？（）「」『』《》【】".contains(c);
        let mut url = &rest[..rest.find(stop).unwrap_or(rest.len())];
        loop {
            let trimmed = url.trim_end_matches(['?', '!', '.', ',', ':', '*', '_', '~', '\'', '"', ';']);
            let unbalanced = trimmed.ends_with(')') && trimmed.matches(')').count() > trimmed.matches('(').count();
            let next = if unbalanced { &trimmed[..trimmed.len() - 1] } else { trimmed };
            if next.len() == url.len() {
                break;
            }
            url = next;
        }
        let boundary = !text[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '/');
        let host = url.split_once("//").map_or(url, |(_, host)| host);
        if boundary && !host.is_empty() && host != "www" {
            found.push(start..start + url.len());
        }
        from = start + url.len().max(4);
    }
    found
}

/// `thr_` plus 4 to 16 letters or digits, on word boundaries.
pub fn find_thread_ids(text: &str) -> Vec<Range<usize>> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let lower = text.to_ascii_lowercase();
    lower
        .match_indices("thr_")
        .filter_map(|(at, _)| {
            let id = &lower[at + 4..];
            let len = id.find(|c: char| !word(c)).unwrap_or(id.len());
            let valid = (4..=16).contains(&len) && !id[..len].contains('_') && !lower[..at].ends_with(word);
            valid.then_some(at..at + 4 + len)
        })
        .collect()
}

/// Hides markup that is still being typed at the end of a growing reply,
/// so half a link or an unclosed `**` never flashes as raw characters.
pub fn stabilize_markdown(text: &str) -> String {
    let fences = text.lines().filter(|line| line.trim_start().starts_with("```")).count();
    if fences % 2 == 1 {
        return text.to_string();
    }
    let start = text.rfind('\n').map_or(0, |at| at + 1);
    let (head, line) = text.split_at(start);
    let mut line = line.to_string();
    if line.matches('`').count() % 2 == 1 {
        let trimmed = line.trim_end_matches('`');
        if trimmed.matches('`').count() % 2 == 1 {
            line.push('`');
        } else {
            line.truncate(trimmed.len());
        }
        return format!("{head}{line}");
    }
    // `[label](half-a-url`
    if let Some(open) = line.rfind('[') {
        let tail = &line[open..];
        let unfinished = match tail.find("](") {
            Some(middle) => !tail[middle..].contains(')'),
            None => !tail.contains(']') || tail.ends_with(']'),
        };
        if unfinished {
            let label = tail[1..].split(']').next().unwrap_or_default().to_string();
            line.truncate(open);
            line.push_str(&label);
        }
    }
    if line.matches("**").count() % 2 == 1 {
        let trimmed = line.trim_end_matches('*').len();
        if trimmed < line.len() && line[..trimmed].matches("**").count() % 2 == 0 {
            line.truncate(trimmed);
        } else {
            line.truncate(line.trim_end().len());
            line.push_str("**");
        }
    }
    format!("{head}{line}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph(source: &str) -> Vec<Span> {
        match parse_markdown(source).into_iter().next() {
            Some(Block::Paragraph(spans)) => spans,
            other => panic!("expected a paragraph, got {other:?}"),
        }
    }

    fn texts(spans: &[Span]) -> Vec<&str> {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn keeps_line_breaks_and_escapes_html() {
        assert_eq!(texts(&paragraph("第一行\n第二行 <b>x</b>")), ["第一行\n第二行 <b>x</b>"]);
    }

    #[test]
    fn nests_lists_and_quotes() {
        let blocks = parse_markdown("3. one\n   - inner\n4. two\n\n> quoted\n> - item");
        let Block::List { start: Some(3), items } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(items.len(), 2);
        assert!(matches!(items[0][0], Block::Tight(_)));
        assert!(matches!(items[0][1], Block::List { start: None, .. }));
        let Block::Quote(inner) = &blocks[1] else { panic!("{blocks:?}") };
        assert!(matches!(inner[..], [Block::Paragraph(_), Block::List { .. }]));
    }

    #[test]
    fn bold_may_end_in_punctuation_before_cjk() {
        let spans = paragraph("這是**「重點」**是真的");
        assert_eq!(texts(&spans), ["這是", "「重點」", "是真的"]);
        assert_eq!(spans.iter().map(|s| s.bold).collect::<Vec<_>>(), [false, true, false]);
        assert_eq!(texts(&paragraph(r"\*\*literal\*\*是")), ["**literal**是"]);
    }

    #[test]
    fn styles_nest() {
        let spans = paragraph("a **b *c* ~~d~~** e");
        assert_eq!(texts(&spans), ["a ", "b ", "c", " ", "d", " e"]);
        assert!(spans[2].bold && spans[2].italic);
        assert!(spans[4].bold && spans[4].strike);
    }

    #[test]
    fn recognises_references() {
        let spans = paragraph("看 `src/a.ts:4`、[設定](docs/x.md#L2)、thr_abc12345 與 https://a.dev/x)。`npm run`");
        let kinds: Vec<_> = spans
            .iter()
            .filter(|s| s.kind != SpanKind::Text || s.link.is_some())
            .map(|s| (s.text.as_str(), s.link.as_deref()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("a.ts · L4", None),
                ("x.md · L2", None),
                ("thr_abc12345", None),
                ("https://a.dev/x", Some("https://a.dev/x")),
                ("npm run", None),
            ]
        );
    }

    #[test]
    fn slashes_in_prose_are_no_folders() {
        for source in ["輸入 `/` 開頭的指令", "呼叫 `/api/health`", "[首頁](/) 與 [文件](/docs/api)", "`設定`/主題/遠端"] {
            assert!(paragraph(source).iter().all(|span| !matches!(span.kind, SpanKind::File(_))), "{source}");
        }
        assert_eq!(texts(&paragraph("[文件](/docs/api)")), ["文件"]);
        let Some(Block::Tight(spans)) = parse_user_text("[a](file:///C:/Program%20Files%20(x86)/a.txt)").into_iter().next()
        else { panic!() };
        assert_eq!(texts(&spans), ["a.txt"]);
    }

    #[test]
    fn user_text_is_not_markdown() {
        let blocks = parse_user_text("**x** `y` [圖](file:///C:/a%20b.png) /src/a/b.rs");
        let [Block::Tight(spans)] = &blocks[..] else { panic!("{blocks:?}") };
        assert_eq!(texts(spans), ["**x** `y` ", "a b.png", " ", "b.rs"]);
    }

    #[test]
    fn tables_and_code() {
        let blocks = parse_markdown("| a | b |\n|---|--:|\n| 1 | `2` |\n\n```rust title\nfn x() {}\n\n```");
        let Block::Table { head, rows } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!((head.len(), rows.len()), (2, 1));
        assert_eq!(blocks[1], Block::Code { lang: "rust".into(), text: "fn x() {}\n".into() });
    }

    #[test]
    fn unfinished_markup_stays_hidden_while_streaming() {
        assert_eq!(stabilize_markdown("a **bo"), "a **bo**");
        assert_eq!(stabilize_markdown("a **"), "a ");
        assert_eq!(stabilize_markdown("see [doc](https://exa"), "see doc");
        assert_eq!(stabilize_markdown("run `npm"), "run `npm`");
        assert_eq!(stabilize_markdown("```js\nlet a = '**"), "```js\nlet a = '**");
    }
}
