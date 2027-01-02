//! Background worker rendering PDF pages via Windows' built-in `windows::Data::Pdf` reader.
//!
//! Spawns a single lazy background thread on first PDF open, keeping open `PdfDocument` instances
//! strictly on that thread so pages render on demand without re-parsing the PDF stream.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::layout::PageSize;

/// Win32 HRESULT for `ERROR_WRONG_PASSWORD` returned by `PdfDocument::LoadFromStreamAsync`.
#[cfg_attr(not(windows), allow(dead_code))]
const ERROR_WRONG_PASSWORD: u32 = 0x8007_052B;

/// Why a PDF document could not be opened for inline preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PdfError {
    /// The file requires a password to open.
    PasswordProtected,
    /// The file is not a valid PDF or failed to parse.
    Corrupt(String),
    /// The PDF opened but contains zero pages.
    Empty,
    /// The file exceeded the inline preview byte budget.
    TooLarge,
    /// Inline native PDF rendering is not available on this platform.
    Unsupported,
}

/// Request to render one page of an open PDF document at exact device pixel dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderRequest {
    pub doc_id: u64,
    pub page: usize,
    pub size_px: [u32; 2],
    pub ticket: u64,
}

/// Outcome delivered from the PDF background worker back to the UI thread.
pub enum WorkerReply {
    Opened {
        doc_id: u64,
        result: Result<Vec<PageSize>, PdfError>,
    },
    Rendered {
        doc_id: u64,
        page: usize,
        size_px: [u32; 2],
        ticket: u64,
        result: Result<rune::Image, String>,
    },
}

struct QueueState {
    opens: VecDeque<(u64, Arc<[u8]>)>,
    closes: VecDeque<u64>,
    renders: Vec<RenderRequest>,
    image_cache: Option<Arc<rune::ImageCache>>,
    waker: Option<rune::Waker>,
}

impl QueueState {
    fn new() -> Self {
        Self {
            opens: VecDeque::new(),
            closes: VecDeque::new(),
            renders: Vec::new(),
            image_cache: None,
            waker: None,
        }
    }
}

struct WorkerHandle {
    queue: Arc<(Mutex<QueueState>, Condvar)>,
    replies: Mutex<Receiver<WorkerReply>>,
}

static WORKER: OnceLock<WorkerHandle> = OnceLock::new();

fn worker() -> &'static WorkerHandle {
    WORKER.get_or_init(|| {
        let queue = Arc::new((Mutex::new(QueueState::new()), Condvar::new()));
        let (tx, rx) = mpsc::channel();
        let bg_queue = Arc::clone(&queue);
        std::thread::Builder::new()
            .name("pdf-renderer".into())
            .spawn(move || worker_loop(bg_queue, tx))
            .ok();
        WorkerHandle { queue, replies: Mutex::new(rx) }
    })
}

/// Registers the UI waker and lazily creates the shared `rune::ImageCache` used by the worker to
/// decode rendered PNG pages off the UI thread.
pub fn configure_waker(waker: rune::Waker) {
    let (lock, _) = &*worker().queue;
    let mut q = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    q.waker = Some(waker.clone());
    if q.image_cache.is_none() {
        q.image_cache = Some(Arc::new(rune::ImageCache::new(waker)));
    }
}

/// Queues background inspection of PDF `bytes` under `doc_id`.
pub fn enqueue_open(doc_id: u64, bytes: Arc<[u8]>) {
    let (lock, cv) = &*worker().queue;
    let mut q = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    q.closes.retain(|&id| id != doc_id);
    q.opens.retain(|(id, _)| *id != doc_id);
    q.renders.retain(|r| r.doc_id != doc_id);
    q.opens.push_back((doc_id, bytes));
    drop(q);
    cv.notify_one();
}

/// Queues closing `doc_id` on the worker thread and cancels any pending renders for it.
pub fn enqueue_close(doc_id: u64) {
    let Some(handle) = WORKER.get() else { return };
    let (lock, cv) = &*handle.queue;
    let mut q = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    q.opens.retain(|(id, _)| *id != doc_id);
    q.renders.retain(|r| r.doc_id != doc_id);
    if !q.closes.contains(&doc_id) {
        q.closes.push_back(doc_id);
    }
    drop(q);
    cv.notify_one();
}

/// Queues rendering one page, coalescing any older queued render for the same `(doc_id, page)`.
pub fn enqueue_render(req: RenderRequest) {
    let (lock, cv) = &*worker().queue;
    let mut q = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(pos) = q.renders.iter().position(|r| r.doc_id == req.doc_id && r.page == req.page) {
        q.renders.remove(pos);
    }
    q.renders.push(req);
    drop(q);
    cv.notify_one();
}

/// Removes queued render jobs for `doc_id` outside `[from, to)` so fast scrolling skips stale pages.
pub fn prune_renders_outside(doc_id: u64, from: usize, to: usize) {
    let Some(handle) = WORKER.get() else { return };
    let (lock, _) = &*handle.queue;
    let mut q = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    q.renders
        .retain(|r| r.doc_id != doc_id || (r.page >= from && r.page < to));
}

/// Drains all completed worker replies without blocking.
pub fn drain_replies() -> Vec<WorkerReply> {
    let Some(handle) = WORKER.get() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Ok(rx) = handle.replies.lock() {
        while let Ok(reply) = rx.try_recv() {
            out.push(reply);
        }
    }
    out
}

enum NextWork {
    Close(u64),
    Open(u64, Arc<[u8]>),
    Render(RenderRequest),
}

fn worker_loop(queue: Arc<(Mutex<QueueState>, Condvar)>, tx: Sender<WorkerReply>) {
    let mut docs = PlatformDocs::default();
    let (lock, cv) = &*queue;
    loop {
        let (work, cache, waker) = {
            let mut q = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                if let Some(id) = q.closes.pop_front() {
                    break (NextWork::Close(id), q.image_cache.clone(), q.waker.clone());
                }
                if let Some((id, bytes)) = q.opens.pop_front() {
                    break (NextWork::Open(id, bytes), q.image_cache.clone(), q.waker.clone());
                }
                if let Some(req) = q.renders.pop() {
                    break (NextWork::Render(req), q.image_cache.clone(), q.waker.clone());
                }
                q = cv.wait(q).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };

        match work {
            NextWork::Close(doc_id) => {
                docs.close(doc_id);
            }
            NextWork::Open(doc_id, bytes) => {
                let result = docs.open(doc_id, &bytes);
                tx.send(WorkerReply::Opened { doc_id, result }).ok();
                if let Some(w) = waker {
                    w();
                }
            }
            NextWork::Render(req) => {
                let png_res = docs.render_page(req.doc_id, req.page, req.size_px);
                let result = match png_res {
                    Ok(png) => {
                        let image_cache = cache.unwrap_or_else(|| {
                            Arc::new(rune::ImageCache::new(
                                waker.clone().unwrap_or_else(|| Arc::new(|| {})),
                            ))
                        });
                        Ok(image_cache.load(png))
                    }
                    Err(e) => Err(e),
                };
                tx.send(WorkerReply::Rendered {
                    doc_id: req.doc_id,
                    page: req.page,
                    size_px: req.size_px,
                    ticket: req.ticket,
                    result,
                })
                .ok();
                if let Some(w) = waker {
                    w();
                }
            }
        }
    }
}

/// Maps a WinRT `HRESULT` error code and message to a structured [`PdfError`].
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn classify_win_error(code: u32, message: &str) -> PdfError {
    if code == ERROR_WRONG_PASSWORD {
        PdfError::PasswordProtected
    } else {
        PdfError::Corrupt(message.trim().to_owned())
    }
}

#[cfg(windows)]
#[derive(Default)]
struct PlatformDocs {
    docs: rustc_hash::FxHashMap<u64, windows::Data::Pdf::PdfDocument>,
}

#[cfg(windows)]
impl PlatformDocs {
    fn close(&mut self, doc_id: u64) {
        self.docs.remove(&doc_id);
    }

    fn open(&mut self, doc_id: u64, bytes: &[u8]) -> Result<Vec<PageSize>, PdfError> {
        self.docs.remove(&doc_id);
        let (doc, pages) = load_windows_pdf(bytes)?;
        self.docs.insert(doc_id, doc);
        Ok(pages)
    }

    fn render_page(
        &mut self,
        doc_id: u64,
        page_idx: usize,
        size_px: [u32; 2],
    ) -> Result<Vec<u8>, String> {
        let Some(doc) = self.docs.get(&doc_id) else {
            return Err("PDF document is no longer open".to_owned());
        };
        render_windows_page(doc, page_idx as u32, size_px)
    }
}

#[cfg(windows)]
fn load_windows_pdf(
    bytes: &[u8],
) -> Result<(windows::Data::Pdf::PdfDocument, Vec<PageSize>), PdfError> {
    use windows::Data::Pdf::PdfDocument;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
    use windows::core::Result as WinResult;

    let load = || -> WinResult<(PdfDocument, Vec<PageSize>)> {
        let source = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&source)?;
        writer.WriteBytes(bytes)?;
        writer.StoreAsync()?.join()?;
        writer.FlushAsync()?.join()?;
        writer.DetachStream()?;
        source.Seek(0)?;

        let document = PdfDocument::LoadFromStreamAsync(&source)?.join()?;
        let count = document.PageCount()?;
        let mut sizes = Vec::with_capacity(count as usize);
        for i in 0..count {
            let page = document.GetPage(i)?;
            let sz = page.Size()?;
            sizes.push(PageSize::new(sz.Width, sz.Height));
        }
        Ok((document, sizes))
    };

    match load() {
        Ok((_, sizes)) if sizes.is_empty() => Err(PdfError::Empty),
        Ok(pair) => Ok(pair),
        Err(e) => Err(classify_win_error(e.code().0 as u32, &e.message())),
    }
}

#[cfg(windows)]
fn render_windows_page(
    document: &windows::Data::Pdf::PdfDocument,
    page_idx: u32,
    size_px: [u32; 2],
) -> Result<Vec<u8>, String> {
    use windows::Data::Pdf::PdfPageRenderOptions;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    use windows::core::Result as WinResult;

    let render = || -> WinResult<Vec<u8>> {
        let count = document.PageCount()?;
        if page_idx >= count {
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x8007_0057u32 as i32,
            )));
        }
        let page = document.GetPage(page_idx)?;
        let options = PdfPageRenderOptions::new()?;
        options.SetDestinationWidth(size_px[0].max(1))?;
        options.SetDestinationHeight(size_px[1].max(1))?;
        let target = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&target, &options)?.join()?;
        let len = target.Size()? as u32;
        let reader = DataReader::CreateDataReader(&target.GetInputStreamAt(0)?)?;
        reader.LoadAsync(len)?.join()?;
        let mut png = vec![0u8; len as usize];
        reader.ReadBytes(&mut png)?;
        Ok(png)
    };

    render().map_err(|e| e.message())
}

#[cfg(not(windows))]
#[derive(Default)]
struct PlatformDocs;

#[cfg(not(windows))]
impl PlatformDocs {
    fn close(&mut self, _doc_id: u64) {}

    fn open(&mut self, _doc_id: u64, _bytes: &[u8]) -> Result<Vec<PageSize>, PdfError> {
        Err(PdfError::Unsupported)
    }

    fn render_page(
        &mut self,
        _doc_id: u64,
        _page_idx: usize,
        _size_px: [u32; 2],
    ) -> Result<Vec<u8>, String> {
        Err("PDF rendering is only supported on Windows".to_owned())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn classifies_wrong_password_hresult() {
        assert_eq!(
            classify_win_error(ERROR_WRONG_PASSWORD, "wrong password"),
            PdfError::PasswordProtected
        );
        assert_eq!(
            classify_win_error(0x8000_4005, "invalid stream"),
            PdfError::Corrupt("invalid stream".to_owned())
        );
    }

    #[cfg(windows)]
    #[test]
    fn loads_and_renders_minimal_pdf_and_rejects_corrupt_bytes() {
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for body in [
            "<</Type/Catalog/Pages 2 0 R>>",
            "<</Type/Pages/Kids[3 0 R]/Count 1>>",
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>",
        ] {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj{body}endobj\n", offsets.len()));
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 4\n0000000000 65535 f \n");
        for at in &offsets {
            pdf.push_str(&format!("{at:010} 00000 n \n"));
        }
        pdf.push_str(&format!("trailer<</Size 4/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF"));

        let (doc, pages) = load_windows_pdf(pdf.as_bytes()).expect("minimal PDF must load");
        assert_eq!(pages.len(), 1);
        assert!(pages[0].width > pages[0].height);

        let png = render_windows_page(&doc, 0, [400, 200]).expect("page 0 must render");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "rendered bytes must be PNG");

        assert!(matches!(load_windows_pdf(b"not a pdf"), Err(PdfError::Corrupt(_))));
    }
}
