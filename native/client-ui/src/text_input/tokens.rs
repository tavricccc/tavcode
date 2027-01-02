use super::*;

/// The name of a file is smaller than the text around it, and cut when it is long.
const TOKEN_FONT_SCALE: f32 = 0.84;
const TOKEN_NAME_CHARS: usize = 20;

fn attachment_markers(text: &str) -> impl Iterator<Item = (Range<usize>, u64)> + '_ {
    text.match_indices("【附件 ").filter_map(move |(start, prefix)| {
        let digits = text[start + prefix.len()..].split_once('】')?.0;
        let id = digits.parse().ok()?;
        Some((start..start + prefix.len() + digits.len() + '】'.len_utf8(), id))
    })
}

/// A picture or file shown as an icon and a name in place of its text.
pub(crate) struct InlineToken {
    pub(super) range: Range<usize>,
    pub(super) label: String,
    pub(super) icon: SharedString,
    pub(super) attachment: Option<u64>,
}

impl InlineToken {
    /// The brackets leave room for the marks painted over them, and `room` for the name.
    fn shown(&self, room: &str) -> String {
        format!("【{room}{}", if self.attachment.is_some() { "】" } else { "" })
    }

    /// The name, in its own smaller size.
    pub(super) fn name_line(&self, color: Hsla, window: &Window) -> ShapedLine {
        let style = window.text_style();
        let mut font = style.font();
        font.weight = gpui::FontWeight::MEDIUM;
        let run = TextRun { len: self.label.len(), font, color, background_color: None, underline: None, strikethrough: None };
        let font_size = style.font_size.to_pixels(window.rem_size()) * TOKEN_FONT_SCALE;
        window.text_system().shape_line(self.label.clone().into(), font_size, &[run], None)
    }
}

/// Cuts a long file name but keeps its extension.
fn short_name(name: &str) -> String {
    let count = name.chars().count();
    if count <= TOKEN_NAME_CHARS {
        return name.to_string();
    }
    let ext = name.rfind('.').filter(|at| *at > 0).map_or("", |at| &name[at..]);
    let ext = if ext.chars().count() <= 6 { ext } else { "" };
    let keep = TOKEN_NAME_CHARS - ext.chars().count() - 1;
    name.chars().take(keep).chain(['…']).chain(ext.chars()).collect()
}

/// Finds the same files and folders a sent message shows, plus the attachments.
pub(super) fn inline_tokens(text: &str, attachment_names: &HashMap<u64, String>) -> Vec<InlineToken> {
    let mut tokens: Vec<_> = attachment_markers(text)
        .map(|(range, id)| {
            let label = attachment_names.get(&id).cloned().unwrap_or_else(|| format!("附件 {id}"));
            let icon = format!("icons/{}.svg", crate::file_icons::file_icon(&label)).into();
            InlineToken { range, label: short_name(&label), icon, attachment: Some(id) }
        })
        .collect();
    let mut files = Vec::new();
    let mut from = 0;
    while let Some((before, file, after)) = next_file_link(&text[from..]) {
        let end = text.len() - after.len();
        files.push((from + before.len()..end, file));
        from = end;
    }
    files.extend(find_bare_paths(text));
    for (range, file) in files {
        if tokens.iter().all(|t| range.end <= t.range.start || range.start >= t.range.end) {
            let icon = format!("icons/{}.svg", ref_icon(&file)).into();
            tokens.push(InlineToken { range, label: short_name(&file_label(&file)), icon, attachment: None });
        }
    }
    tokens.sort_by_key(|t| t.range.start);
    tokens
}

/// A token is one unit: no cursor position inside it, only before and after it.
pub(super) fn token_around(tokens: &[InlineToken], offset: usize) -> Option<Range<usize>> {
    tokens.iter().map(|t| &t.range).find(|r| r.start < offset && offset < r.end).cloned()
}

/// Where each token sits in the text and in what is painted.
#[derive(Default)]
pub(crate) struct TokenMap(pub(super) Vec<(Range<usize>, Range<usize>)>);

impl TokenMap {
    pub(super) fn new(text: &str, tokens: &[InlineToken], room: impl Fn(&InlineToken) -> String) -> (String, Self) {
        let mut shown = String::with_capacity(text.len());
        let mut map = Vec::with_capacity(tokens.len());
        let mut from = 0;
        for token in tokens {
            shown.push_str(&text[from..token.range.start]);
            let start = shown.len();
            shown.push_str(&token.shown(&room(token)));
            map.push((token.range.clone(), start..shown.len()));
            from = token.range.end;
        }
        shown.push_str(&text[from..]);
        (shown, Self(map))
    }

    pub(super) fn to_shown(&self, index: usize) -> usize {
        match self.0.iter().rev().find(|(text, _)| text.start < index) {
            Some((text, shown)) if index >= text.end => shown.end + (index - text.end),
            Some((_, shown)) => shown.start,
            None => index,
        }
    }

    pub(super) fn to_text(&self, index: usize) -> usize {
        match self.0.iter().rev().find(|(_, shown)| shown.start < index) {
            Some((text, shown)) if index >= shown.end => text.end + (index - shown.end),
            Some((text, shown)) if index - shown.start < shown.end - index => text.start,
            Some((text, _)) => text.end,
            None => index,
        }
    }
}

/// The text without the attachments that `keep` turns down.
pub fn retain_attachments(text: &str, keep: impl Fn(u64) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (range, _) in attachment_markers(text).filter(|(_, id)| !keep(*id)) {
        out.push_str(&text[from..range.start]);
        from = range.end;
    }
    out + &text[from..]
}

#[test]
fn attachments_are_one_unit() {
    let text = "前【附件 1】後";
    let marker = text.find('【').unwrap()..text.find('後').unwrap();
    let tokens = inline_tokens(text, &HashMap::new());
    assert_eq!(token_around(&tokens, marker.start + 3), Some(marker.clone()));
    assert_eq!(token_around(&tokens, marker.start), None);
    assert_eq!(token_around(&tokens, marker.end), None);
    assert_eq!(retain_attachments(text, |_| false), "前後");
    assert_eq!(retain_attachments("【附件 1】【附件 2】", |id| id == 2), "【附件 2】");
    assert_eq!(retain_attachments("【附件 1", |_| false), "【附件 1");
}

#[test]
fn files_show_their_name_and_keep_text_positions() {
    let text = "看【附件 1】和 C:/a/projects裡面";
    let tokens = inline_tokens(text, &HashMap::from([(1, "a.png".to_string())]));
    let (shown, map) = TokenMap::new(text, &tokens, |token| token.label.clone());
    assert_eq!(shown, "看【a.png】和 【projects裡面");
    for at in [0, text.find('【').unwrap(), text.find('和').unwrap(), text.find('裡').unwrap(), text.len()] {
        assert_eq!(map.to_text(map.to_shown(at)), at);
    }
}

#[test]
fn image_positions_survive_unicode_and_typing() {
    let text = "前面【附件 1】中間🙂【附件 23】後面";
    let found: Vec<_> = attachment_markers(text).map(|(r, id)| (&text[r], id)).collect();
    assert_eq!(found, [("【附件 1】", 1), ("【附件 23】", 23)]);
}

#[test]
fn long_file_names_are_cut_before_their_extension() {
    assert_eq!(short_name("notes.md"), "notes.md");
    assert_eq!(short_name("a-very-long-file-name-here.tsx"), "a-very-long-fil….tsx");
    assert_eq!(short_name(&"字".repeat(30)).chars().count(), TOKEN_NAME_CHARS);
}
