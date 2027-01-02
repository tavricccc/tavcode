//! Native PDF viewer feature crate (`opencode-feature-pdf`).
//!
//! Renders PDF files inline in the Files pane using Windows' built-in `windows::Data::Pdf` reader
//! on a background thread, rendering pages lazily as they scroll into view at the current scale
//! with a bounded page/byte cache, fit-to-width, zoom shortcuts, page number display, and clear
//! locked/corrupt file states.

#![forbid(unsafe_code)]

pub mod backend;
pub mod cache;
pub mod layout;
pub mod view;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use opencode_ui::keymap::{Bind, is_bare_escape};
use rune::{KeyEvent, Tx};
use rustc_hash::FxHashMap;

use backend::{PdfError, RenderRequest, WorkerReply};
use cache::{PageCache, estimated_rgba_bytes};
use layout::{PageSize, current_page, display_size, render_target_px, visible_window, zoom_fit, zoom_in, zoom_out};

pub use view::view;

static NEXT_DOC_ID: AtomicU64 = AtomicU64::new(1);

/// The session and path of an open document.
type DocKey = (String, String);
/// How far a document is scrolled, the height it is shown in, and the device scale.
type ScrollState = (f32, f32, f32);

thread_local! {
    /// Scroll updates recorded by `on_scroll_offset` (which takes no `&mut H`) and drained on the
    /// next `poll` tick so visible pages enqueue immediately on scroll.
    static PENDING_SCROLLS: RefCell<HashMap<DocKey, ScrollState>> =
        RefCell::new(HashMap::new());
}

/// Records a scroll event from Rune's stateless `on_scroll_offset` callback.
pub(crate) fn note_scroll_pending(sid: &str, path: &str, offset_y: f32, viewport_h: f32, device_scale: f32) {
    PENDING_SCROLLS.with_borrow_mut(|map| {
        map.insert((sid.to_owned(), path.to_owned()), (offset_y, viewport_h, device_scale));
    });
}

/// Object-safe host boundary for `opencode-feature-pdf`.
pub trait PdfHost: opencode_kernel::AppEnv + opencode_kernel::AppFeedback {
    fn pdfs(&self) -> &PdfPreviews;
    fn pdfs_untracked(&self) -> &PdfPreviews {
        self.pdfs()
    }
    fn pdfs_mut(&mut self) -> &mut PdfPreviews;

    /// Effective device pixel scale for rasterizing PDF pages sharply.
    fn pdf_view_scale(&self) -> f32 {
        1.0
    }
    /// Whether the Files side panel currently holds focus (for zoom keyboard shortcuts).
    fn is_side_focused(&self) -> bool {
        false
    }
    /// Whether the session composer currently holds keyboard focus.
    fn is_composer_focused(&self) -> bool {
        false
    }
    /// Active `(session_id, file_path)` if a file tab is currently visible and active.
    fn active_pdf_tab(&self) -> Option<(String, String)> {
        None
    }
    /// Notifies the plugin host that panel-scoped file surfaces changed.
    fn notify_panels_changed(&self) {}

    fn can_open_in(&self) -> bool {
        false
    }
    fn can_reveal_outside(&self) -> bool {
        false
    }
    fn open_in_current_label(&self) -> Option<&'static str> {
        None
    }
    fn open_in_finder_label(&self) -> &'static str {
        ""
    }
    fn open_in_launch_current(&mut self, _rel: &str) {}
    fn open_in_reveal(&mut self, _rel: &str) {}
    fn open_in_reveal_outside(&mut self, _abs_path: &str) {}
}

/// Cached bitmap pair for a page: `current` matches the latest requested scale once decoded,
/// while `previous` stays visible during zoom/resize re-renders so pages never flash blank.
pub(crate) struct PageBitmap {
    pub(crate) image: rune::Image,
    pub(crate) previous: Option<rune::Image>,
    notified_ready: bool,
}

impl PageBitmap {
    fn new(image: rune::Image, previous: Option<rune::Image>) -> Self {
        let ready = image.is_ready();
        let keep_prev = if ready { None } else { previous };
        Self { image, previous: keep_prev, notified_ready: ready }
    }

    pub(crate) fn shown(&self) -> &rune::Image {
        if self.image.is_ready() {
            &self.image
        } else {
            self.previous.as_ref().unwrap_or(&self.image)
        }
    }

    fn is_decoding(&self) -> bool {
        !self.notified_ready
    }

    fn settle_decode(&mut self) -> bool {
        if !self.notified_ready && self.image.is_ready() {
            self.notified_ready = true;
            if let Some(old) = self.previous.take() {
                opencode_ui::drop_off_ui(old);
            }
            return true;
        }
        false
    }

    fn drop_off_ui(self) {
        opencode_ui::drop_off_ui((self.image, self.previous));
    }
}

/// State of an opened PDF document whose page count and page dimensions are known.
pub(crate) struct ReadyDoc {
    pub(crate) pages: Vec<PageSize>,
    pub(crate) zoom: f32,
    pub(crate) pane_width: f32,
    pub(crate) viewport_h: f32,
    pub(crate) offset_y: f32,
    pub(crate) device_scale: f32,
    pub(crate) current_page: usize,
    pub(crate) cache: PageCache<PageBitmap>,
    /// In-flight render requests: `page -> (requested_size_px, ticket)`.
    pub(crate) in_flight: FxHashMap<usize, ([u32; 2], u64)>,
    pub(crate) failed_pages: HashSet<usize>,
    pub(crate) next_ticket: u64,
    pub(crate) visible: Option<(usize, usize)>,
}

impl ReadyDoc {
    fn new(pages: Vec<PageSize>, pane_width: f32, viewport_h: f32, device_scale: f32) -> Self {
        Self {
            pages,
            zoom: 1.0,
            pane_width,
            viewport_h,
            offset_y: 0.0,
            device_scale,
            current_page: 0,
            cache: PageCache::default(),
            in_flight: FxHashMap::default(),
            failed_pages: HashSet::new(),
            next_ticket: 0,
            visible: None,
        }
    }

    pub(crate) fn shown_image(&self, page: usize) -> Option<&rune::Image> {
        self.cache.get(page).map(|e| e.payload.shown())
    }

    fn has_decoding(&self) -> bool {
        self.cache.values().any(|e| e.payload.is_decoding())
    }

    fn sync_visible_requests(&mut self, doc_id: u64) -> bool {
        let Some((from, to)) = visible_window(
            &self.pages,
            self.pane_width,
            self.zoom,
            self.offset_y,
            self.viewport_h,
        ) else {
            return false;
        };
        let next_cur = current_page(
            &self.pages,
            self.pane_width,
            self.zoom,
            self.offset_y,
            self.viewport_h,
        );
        let cur_changed = next_cur != self.current_page;
        self.current_page = next_cur;
        self.visible = Some((from, to));
        backend::prune_renders_outside(doc_id, from, to);
        self.in_flight.retain(|&page, _| page >= from && page < to);

        let mut queued = false;
        // Request pages in reverse order so the worker's LIFO pop renders top-of-viewport first.
        for page in (from..to).rev() {
            let css = display_size(self.pane_width, self.zoom, self.pages[page]);
            let want = render_target_px(css, self.device_scale);
            let cached_match = self.cache.get(page).is_some_and(|e| e.size_px == want);
            if cached_match {
                self.cache.touch(page);
                continue;
            }
            if self.in_flight.get(&page).is_some_and(|&(sz, _)| sz == want) {
                continue;
            }
            self.next_ticket = self.next_ticket.wrapping_add(1);
            let ticket = self.next_ticket;
            self.in_flight.insert(page, (want, ticket));
            self.failed_pages.remove(&page);
            backend::enqueue_render(RenderRequest {
                doc_id,
                page,
                size_px: want,
                ticket,
            });
            queued = true;
        }
        cur_changed || queued
    }
}

/// Explicit lifecycle phase of one inline PDF preview.
pub(crate) enum DocPhase {
    Loading,
    Ready(Box<ReadyDoc>),
    Failed(PdfError),
}

/// One registered inline PDF preview entry scoped by `(session_id, file_path)`.
pub(crate) struct PdfEntry {
    pub(crate) doc_id: u64,
    bytes: Arc<[u8]>,
    pub(crate) bytes_rev: u64,
    pub(crate) pane_width: f32,
    pub(crate) viewport_h: f32,
    pub(crate) device_scale: f32,
    pub(crate) phase: DocPhase,
}

impl PdfEntry {
    fn clear_cache(&mut self) {
        if let DocPhase::Ready(ready) = &mut self.phase {
            for evicted in ready.cache.clear() {
                evicted.drop_off_ui();
            }
            ready.in_flight.clear();
        }
    }
}

/// Per-window PDF preview registry stored in `opencode_kernel::StateSlots`.
#[derive(Default)]
pub struct PdfPreviews {
    entries: FxHashMap<String, HashMap<String, PdfEntry>>,
    by_doc_id: FxHashMap<u64, (String, String)>,
    rev: u64,
    waker_configured: bool,
}

impl PdfPreviews {
    pub(crate) fn get(&self, sid: &str, path: &str) -> Option<&PdfEntry> {
        self.entries.get(sid).and_then(|m| m.get(path))
    }

    pub(crate) fn get_mut(&mut self, sid: &str, path: &str) -> Option<&mut PdfEntry> {
        self.entries.get_mut(sid).and_then(|m| m.get_mut(path))
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Approximate heap bytes retained by rendered PDF page caches (excluding raw PDF bytes
    /// already accounted under `FilesPane::pdfs`).
    pub fn estimated_bytes(&self) -> usize {
        let mut total = 0usize;
        for by_path in self.entries.values() {
            for entry in by_path.values() {
                if let DocPhase::Ready(ready) = &entry.phase {
                    total = total.saturating_add(ready.cache.total_bytes());
                }
            }
        }
        total
    }

    fn remove(&mut self, sid: &str, path: &str) -> Option<PdfEntry> {
        let by_path = self.entries.get_mut(sid)?;
        let entry = by_path.remove(path)?;
        if by_path.is_empty() {
            self.entries.remove(sid);
        }
        self.by_doc_id.remove(&entry.doc_id);
        Some(entry)
    }
}

fn ensure_waker(host: &mut dyn PdfHost) {
    if !host.pdfs_untracked().waker_configured
        && let Some(waker) = host.waker()
    {
        backend::configure_waker(waker);
        host.pdfs_mut().waker_configured = true;
    }
}

/// Registers or refreshes bounded PDF bytes for `(sid, path)`.
pub fn sync_preview(host: &mut dyn PdfHost, sid: &str, path: &str, bytes: Arc<[u8]>) {
    ensure_waker(host);
    let unchanged = host.pdfs_untracked().get(sid, path).is_some_and(|e| {
        Arc::ptr_eq(&e.bytes, &bytes)
            || (e.bytes.len() == bytes.len() && e.bytes.as_ref() == bytes.as_ref())
    });
    if unchanged {
        return;
    }
    let dev_scale = host.pdf_view_scale();
    let doc_id = NEXT_DOC_ID.fetch_add(1, Ordering::Relaxed);
    let pdfs = host.pdfs_mut();
    let (prev_w, prev_h, old_doc_id) = if let Some(mut old) = pdfs.remove(sid, path) {
        old.clear_cache();
        (old.pane_width, old.viewport_h, Some(old.doc_id))
    } else {
        (0.0, 0.0, None)
    };
    if let Some(old_id) = old_doc_id {
        backend::enqueue_close(old_id);
    }
    let entry = PdfEntry {
        doc_id,
        bytes: Arc::clone(&bytes),
        bytes_rev: pdfs.rev.wrapping_add(1),
        pane_width: prev_w,
        viewport_h: prev_h,
        device_scale: dev_scale,
        phase: DocPhase::Loading,
    };
    pdfs.entries
        .entry(sid.to_owned())
        .or_default()
        .insert(path.to_owned(), entry);
    pdfs.by_doc_id.insert(doc_id, (sid.to_owned(), path.to_owned()));
    pdfs.rev = pdfs.rev.wrapping_add(1);
    backend::enqueue_open(doc_id, bytes);
    host.notify_panels_changed();
}

/// Closes the inline PDF preview for `(sid, path)` and releases its worker document & cache.
pub fn close_preview(host: &mut dyn PdfHost, sid: &str, path: &str) {
    if host.pdfs_untracked().get(sid, path).is_none() {
        return;
    }
    let old = {
        let pdfs = host.pdfs_mut();
        pdfs.rev = pdfs.rev.wrapping_add(1);
        pdfs.remove(sid, path)
    };
    if let Some(mut entry) = old {
        entry.clear_cache();
        backend::enqueue_close(entry.doc_id);
    }
    PENDING_SCROLLS.with_borrow_mut(|m| {
        m.remove(&(sid.to_owned(), path.to_owned()));
    });
    host.notify_panels_changed();
}

/// Closes all inline PDF previews owned by session `sid`.
pub fn forget_session(host: &mut dyn PdfHost, sid: &str) {
    if !host.pdfs_untracked().entries.contains_key(sid) {
        return;
    }
    let removed = {
        let pdfs = host.pdfs_mut();
        let Some(by_path) = pdfs.entries.remove(sid) else { return };
        for entry in by_path.values() {
            pdfs.by_doc_id.remove(&entry.doc_id);
        }
        pdfs.rev = pdfs.rev.wrapping_add(1);
        by_path
    };
    for (_, mut entry) in removed {
        entry.clear_cache();
        backend::enqueue_close(entry.doc_id);
    }
    PENDING_SCROLLS.with_borrow_mut(|m| m.retain(|(s, _), _| s != sid));
    host.notify_panels_changed();
}

/// Closes every inline PDF preview (window close / quit).
pub fn close_all(host: &mut dyn PdfHost) {
    if host.pdfs_untracked().is_empty() {
        return;
    }
    let all = {
        let pdfs = host.pdfs_mut();
        pdfs.by_doc_id.clear();
        pdfs.rev = pdfs.rev.wrapping_add(1);
        std::mem::take(&mut pdfs.entries)
    };
    for mut entry in all.into_values().flat_map(|m| m.into_values()) {
        entry.clear_cache();
        backend::enqueue_close(entry.doc_id);
    }
    PENDING_SCROLLS.with_borrow_mut(HashMap::clear);
}

/// Evicts off-screen cached pages across all open PDFs when the window rests.
pub fn on_rest(host: &mut dyn PdfHost) -> usize {
    if host.pdfs_untracked().is_empty() {
        return 0;
    }
    let mut freed = 0usize;
    let pdfs = host.pdfs_mut();
    for by_path in pdfs.entries.values_mut() {
        for entry in by_path.values_mut() {
            if let DocPhase::Ready(ready) = &mut entry.phase {
                let keep_from = ready.current_page;
                let keep_to = (keep_from + 1).min(ready.pages.len());
                let before = ready.cache.total_bytes();
                for evicted in ready.cache.evict_outside(keep_from, keep_to) {
                    evicted.drop_off_ui();
                }
                freed = freed.saturating_add(before.saturating_sub(ready.cache.total_bytes()));
            }
        }
    }
    freed
}

/// Updates pane dimensions on layout and enqueues visible pages if size changed.
pub(crate) fn measure(
    host: &mut dyn PdfHost,
    sid: &str,
    path: &str,
    width: f32,
    viewport_h: f32,
    device_scale: f32,
) -> bool {
    let changed = host.pdfs_untracked().get(sid, path).is_some_and(|e| {
        (e.pane_width - width).abs() > 0.5
            || (e.viewport_h - viewport_h).abs() > 0.5
            || (e.device_scale - device_scale).abs() > 0.01
    });
    if !changed {
        return false;
    }
    let pdfs = host.pdfs_mut();
    let Some(entry) = pdfs.get_mut(sid, path) else { return false };
    entry.pane_width = width;
    entry.viewport_h = viewport_h;
    entry.device_scale = device_scale;
    if let DocPhase::Ready(ready) = &mut entry.phase {
        ready.pane_width = width;
        ready.viewport_h = viewport_h;
        ready.device_scale = device_scale;
        ready.sync_visible_requests(entry.doc_id);
    }
    pdfs.rev = pdfs.rev.wrapping_add(1);
    host.notify_panels_changed();
    true
}

/// Applies a zoom transformation (`zoom_in`, `zoom_out`, `zoom_fit`) to `(sid, path)`.
pub(crate) fn set_zoom(
    host: &mut dyn PdfHost,
    sid: &str,
    path: &str,
    transform: fn(f32) -> f32,
) -> bool {
    let changed = {
        let pdfs = host.pdfs_mut();
        let Some(entry) = pdfs.get_mut(sid, path) else { return false };
        let DocPhase::Ready(ready) = &mut entry.phase else { return false };
        let next = transform(ready.zoom);
        if (next - ready.zoom).abs() < 1e-4 {
            return false;
        }
        ready.zoom = next;
        ready.sync_visible_requests(entry.doc_id);
        pdfs.rev = pdfs.rev.wrapping_add(1);
        true
    };
    if changed {
        host.notify_panels_changed();
    }
    changed
}

/// Handles zoom keyboard shortcuts (`Bind::ZoomIn`, `Bind::ZoomOut`, `Bind::ZoomReset`) when a
/// PDF tab is active and the side panel has focus.
pub fn key(host: &mut dyn PdfHost, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if host.is_composer_focused() || !host.is_side_focused() || is_bare_escape(ev, tx) {
        return false;
    }
    let Some((sid, path)) = host.active_pdf_tab() else {
        return false;
    };
    let is_ready = host
        .pdfs_untracked()
        .get(&sid, &path)
        .is_some_and(|e| matches!(e.phase, DocPhase::Ready(_)));
    if !is_ready {
        return false;
    }
    let action: Option<fn(f32) -> f32> = if Bind::ZoomIn.matches_tx(ev, tx) {
        Some(zoom_in)
    } else if Bind::ZoomOut.matches_tx(ev, tx) {
        Some(zoom_out)
    } else if Bind::ZoomReset.matches_tx(ev, tx) {
        Some(|_| zoom_fit())
    } else {
        None
    };
    let Some(transform) = action else {
        return false;
    };
    tx.instant();
    set_zoom(host, &sid, &path, transform);
    true
}

/// Whether any PDF preview has background opens, renders, decodes, or scroll updates in flight.
pub fn has_pending_work(host: &dyn PdfHost) -> bool {
    let has_scrolls = PENDING_SCROLLS.with_borrow(|m| !m.is_empty());
    if has_scrolls {
        return true;
    }
    let pdfs = host.pdfs_untracked();
    pdfs.entries.values().flat_map(|m| m.values()).any(|e| match &e.phase {
        DocPhase::Loading => true,
        DocPhase::Failed(_) => false,
        DocPhase::Ready(r) => !r.in_flight.is_empty() || r.has_decoding(),
    })
}

/// Per-frame poll: drains worker replies, applies pending scroll offsets, settles finished PNG
/// decodes, and requests newly visible pages.
pub fn poll(host: &mut dyn PdfHost, tx: &mut Tx) -> bool {
    let scrolls: Vec<(DocKey, ScrollState)> =
        PENDING_SCROLLS.with_borrow_mut(|m| m.drain().collect());
    let replies = backend::drain_replies();
    let any_decoding = host
        .pdfs_untracked()
        .entries
        .values()
        .flat_map(|m| m.values())
        .any(|e| matches!(&e.phase, DocPhase::Ready(r) if r.has_decoding()));

    if scrolls.is_empty() && replies.is_empty() && !any_decoding {
        return false;
    }

    let mut changed = false;
    {
        let pdfs = host.pdfs_mut();
        for ((sid, path), (offset_y, viewport_h, device_scale)) in scrolls {
            if let Some(entry) = pdfs.get_mut(&sid, &path) {
                entry.viewport_h = viewport_h;
                entry.device_scale = device_scale;
                if let DocPhase::Ready(ready) = &mut entry.phase {
                    let moved = (ready.offset_y - offset_y).abs() > 0.5
                        || (ready.viewport_h - viewport_h).abs() > 0.5;
                    ready.offset_y = offset_y;
                    ready.viewport_h = viewport_h;
                    ready.device_scale = device_scale;
                    if moved && ready.sync_visible_requests(entry.doc_id) {
                        changed = true;
                    }
                }
            }
        }

        for reply in replies {
            match reply {
                WorkerReply::Opened { doc_id, result } => {
                    let Some((sid, path)) = pdfs.by_doc_id.get(&doc_id).cloned() else {
                        continue;
                    };
                    if let Some(entry) = pdfs.get_mut(&sid, &path)
                        && entry.doc_id == doc_id
                    {
                        match result {
                            Ok(pages) => {
                                let mut ready = ReadyDoc::new(
                                    pages,
                                    entry.pane_width,
                                    entry.viewport_h,
                                    entry.device_scale,
                                );
                                ready.sync_visible_requests(doc_id);
                                entry.phase = DocPhase::Ready(Box::new(ready));
                            }
                            Err(err) => {
                                entry.phase = DocPhase::Failed(err);
                            }
                        }
                        changed = true;
                    }
                }
                WorkerReply::Rendered { doc_id, page, size_px, ticket, result } => {
                    let Some((sid, path)) = pdfs.by_doc_id.get(&doc_id).cloned() else {
                        continue;
                    };
                    let Some(entry) = pdfs.get_mut(&sid, &path) else { continue };
                    if entry.doc_id != doc_id {
                        continue;
                    }
                    let DocPhase::Ready(ready) = &mut entry.phase else { continue };
                    let expected = ready.in_flight.get(&page).is_some_and(|&(_, t)| t == ticket);
                    if !expected {
                        if let Ok(img) = result {
                            opencode_ui::drop_off_ui(img);
                        }
                        continue;
                    }
                    ready.in_flight.remove(&page);
                    match result {
                        Ok(image) => {
                            let prev = ready.cache.get(page).map(|e| e.payload.shown().clone());
                            let bytes = image
                                .decoded_bytes()
                                .max(estimated_rgba_bytes(size_px));
                            let evicted = ready.cache.insert(
                                page,
                                PageBitmap::new(image, prev),
                                size_px,
                                bytes,
                                ready.visible,
                            );
                            for old in evicted {
                                old.drop_off_ui();
                            }
                            ready.failed_pages.remove(&page);
                        }
                        Err(_) => {
                            ready.failed_pages.insert(page);
                        }
                    }
                    changed = true;
                }
            }
        }

        if any_decoding {
            for by_path in pdfs.entries.values_mut() {
                for entry in by_path.values_mut() {
                    if let DocPhase::Ready(ready) = &mut entry.phase {
                        for (_, slot) in ready.cache.iter_mut() {
                            if slot.payload.settle_decode() {
                                changed = true;
                            }
                        }
                    }
                }
            }
        }

        if changed {
            pdfs.rev = pdfs.rev.wrapping_add(1);
        }
    }

    if changed {
        host.notify_panels_changed();
        tx.instant();
    }
    changed
}

/// Version stamp mixed into `Dep::FilesDoc` so plugin-rendered `ui.codeView` rebuilds whenever
/// a PDF opens, zooms, scrolls to a new page, or finishes rendering a page.
pub fn doc_version_stamp(host: &dyn PdfHost, sid: &str, path: &str) -> u64 {
    let Some(entry) = host.pdfs_untracked().get(sid, path) else {
        return 0;
    };
    let mut h = DefaultHasher::new();
    (entry.doc_id, entry.bytes_rev, entry.pane_width.to_bits(), entry.viewport_h.to_bits()).hash(&mut h);
    match &entry.phase {
        DocPhase::Loading => 0u8.hash(&mut h),
        DocPhase::Failed(err) => {
            1u8.hash(&mut h);
            std::mem::discriminant(err).hash(&mut h);
        }
        DocPhase::Ready(ready) => {
            2u8.hash(&mut h);
            (
                ready.pages.len(),
                ready.zoom.to_bits(),
                ready.current_page,
                ready.cache.len(),
                ready.in_flight.len(),
                ready.failed_pages.len(),
                host.pdfs_untracked().rev,
            )
                .hash(&mut h);
        }
    }
    h.finish()
}
