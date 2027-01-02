use super::*;

// Keep parsed replies across repaints. Streaming events reuse their id, so a hit
// must match both the text and the Markdown stabilization mode.
pub(in crate::ui) struct ParsedReply {
    pub(super) text: String,
    pub(super) streaming: bool,
    pub(super) blocks: Vec<Block>,
    /// What each block adds to the text index. Kept, as every redraw needs it for all replies.
    pub(super) texts: Vec<Vec<SharedString>>,
    pub(super) changed_at: Instant,
    pub(super) reveal: Reveal,
}

/// How much of a reply is on screen. Agents send text in lumps; this types it out evenly, and
/// faster the further it is behind.
#[derive(Clone, Copy)]
pub(in crate::ui) struct Reveal {
    /// Bytes of the text shown so far.
    pub(super) shown: usize,
    /// Characters earned but not yet shown, below one.
    owed: f32,
    pub(super) at: Instant,
}

impl Reveal {
    const MIN_SPEED: f32 = 45.0;
    /// Seconds to catch up with whatever is waiting.
    const CATCH_UP: f32 = 0.4;

    fn advance(self, text: &str, now: Instant) -> Self {
        let rest = &text[self.shown..];
        let waiting = rest.chars().count() as f32;
        let seconds = now.saturating_duration_since(self.at).as_secs_f32();
        let earned = self.owed + seconds * (waiting / Self::CATCH_UP).max(Self::MIN_SPEED);
        if earned >= waiting {
            return Self { shown: text.len(), owed: 0.0, at: now };
        }
        let step: usize = rest.graphemes(true).take(earned as usize).map(str::len).sum();
        Self { shown: self.shown + step, owed: earned.fract(), at: now }
    }
}

impl ParsedReply {
    pub(super) fn is_typing(&self) -> bool {
        self.reveal.shown < self.text.len()
    }
}

/// Whether an event is so new that its text should be typed out from the start.
pub(super) fn is_fresh(created_at: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(created_at).is_ok_and(|at| {
        (chrono::Utc::now().signed_duration_since(at)).num_milliseconds().abs() < 1500
    })
}

/// The dot after the last word of a reply being written. It leaves once the text has been
/// still for a while, so a long tool call does not look like typing.
#[derive(Clone, Copy)]
pub(in crate::ui) struct TypingDot {
    pub(super) changed_at: Instant,
    pub(super) color: Hsla,
}

impl TypingDot {
    /// Long enough to bridge the gaps between the chunks agents send.
    const HOLD: Duration = Duration::from_millis(1200);
    const FADE: Duration = Duration::from_millis(280);
    pub(super) fn last_glyph(text: &str) -> Option<Range<usize>> {
        let visible = text.trim_end();
        let (start, _) = visible.grapheme_indices(true).next_back()?;
        Some(start..visible.len())
    }

    pub(super) fn opacity(still_for: Duration) -> f32 {
        let gone = still_for.saturating_sub(Self::HOLD).as_secs_f32() / Self::FADE.as_secs_f32();
        (1.0 - gone).max(0.0)
    }

    /// Center the pulse on the latest glyph, keeping its full diameter inside the line.
    pub(super) fn paint(self, at: Point<Pixels>, line_height: Pixels, window: &mut Window) {
        let still_for = self.changed_at.elapsed();
        let opacity = Self::opacity(still_for);
        if opacity <= 0.0 {
            return;
        }
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let pulse = REPLY_DOT_PULSE.as_secs_f32();
        let phase = START.get_or_init(Instant::now).elapsed().as_secs_f32() % pulse / pulse;
        let size = px(reply_dot_size(phase));
        let center = point(at.x, at.y + line_height * 0.5);
        let origin = point(center.x - size * 0.5, center.y - size * 0.5);
        window.paint_quad(
            fill(Bounds::new(origin, gpui::size(size, size)), self.color.opacity(opacity))
                .corner_radii(size * 0.5),
        );
    }
}

/// Whether the dot can follow the last word of this block. Code and tables get it underneath.
pub(super) fn ends_in_text(block: &Block) -> bool {
    match block {
        Block::Tight(_) | Block::Paragraph(_) | Block::Heading(..) => true,
        Block::Quote(inner) => inner.last().is_some_and(ends_in_text),
        Block::List { items, .. } => {
            items.last().and_then(|item| item.last()).is_some_and(ends_in_text)
        }
        Block::Code { .. } | Block::Table { .. } | Block::Rule => false,
    }
}

/// Enough for every conversation but the very longest, which parses its oldest replies again.
const CACHED_REPLIES: usize = 2048;
const CACHED_REPLY_BYTES: usize = 16 * 1024 * 1024;

/// A user message as the index and the turn list need it.
pub(in crate::ui) struct UserText {
    pub(super) source: String,
    pub(super) line: String,
    pub(super) text: Option<SharedString>,
}

impl UserText {
    pub(super) fn new(source: &str) -> Self {
        let spans = match parse_user_text(source).into_iter().next() {
            Some(Block::Tight(spans)) | Some(Block::Paragraph(spans)) => spans,
            _ => Vec::new(),
        };
        Self {
            source: source.to_owned(),
            line: clean_single_line(source),
            text: (!source.is_empty()).then(|| spans_to_raw_text(&spans).into()),
        }
    }
}

#[derive(Default)]
pub(in crate::ui) struct ReplyCache {
    pub(super) reduce_motion: bool,
    pub(super) entries: HashMap<String, Rc<ParsedReply>>,
    pub(super) source_bytes: usize,
    user_texts: HashMap<String, Rc<UserText>>,
}

impl ReplyCache {
    pub(super) fn user_text(&mut self, id: &str, source: &str) -> Rc<UserText> {
        match self.user_texts.get(id) {
            Some(known) if known.source == source => known.clone(),
            _ => {
                let text = Rc::new(UserText::new(source));
                self.user_texts.insert(id.to_owned(), text.clone());
                text
            }
        }
    }

    /// `fresh` types a reply out that was not seen before, instead of showing it at once.
    pub(super) fn get(&mut self, id: &str, text: &str, streaming: bool, fresh: bool, now: Instant) -> Rc<ParsedReply> {
        let all = Reveal { shown: text.len(), owed: 0.0, at: now };
        let can_cache = self.entries.len() < CACHED_REPLIES && self.source_bytes + text.len() <= CACHED_REPLY_BYTES;
        let reveal = match self.entries.get(id) {
            _ if self.reduce_motion || (!can_cache && !self.entries.contains_key(id)) => all,
            Some(entry) if entry.text == text => {
                if entry.streaming == streaming && !entry.is_typing() {
                    return entry.clone();
                }
                entry.reveal.advance(text, now)
            }
            // More text. What is on screen stays, unless the agent rewrote it.
            Some(entry) if text.starts_with(&entry.text[..entry.reveal.shown]) => {
                let from = if entry.is_typing() { entry.reveal } else { Reveal { at: now, ..entry.reveal } };
                from.advance(text, now)
            }
            None if fresh => Reveal { shown: 0, ..all },
            _ => all,
        };
        if let Some(entry) = self.entries.get(id) {
            if entry.text == text && entry.streaming == streaming && entry.reveal.shown == reveal.shown {
                // Not a whole character yet. Keep the parsed text, and the time already earned.
                return entry.clone();
            }
        }
        let shown = &text[..reveal.shown];
        let blocks = if streaming || reveal.shown < text.len() {
            parse_markdown(&stabilize_markdown(shown))
        } else {
            parse_markdown(shown)
        };
        let reply = Rc::new(ParsedReply {
            text: text.to_owned(),
            streaming,
            texts: blocks.iter().map(block_texts).collect(),
            blocks,
            changed_at: now,
            reveal,
        });
        if let Some(old) = self.entries.remove(id) {
            self.source_bytes -= old.text.len();
        }
        // Bound both long transcripts and very large single replies.
        if self.entries.len() < CACHED_REPLIES && self.source_bytes + text.len() <= CACHED_REPLY_BYTES {
            self.entries.insert(id.to_owned(), reply.clone());
            self.source_bytes += text.len();
        }
        reply
    }
}
