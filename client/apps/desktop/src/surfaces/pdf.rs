//! Desktop host adapter for `opencode-feature-pdf` (`features/pdf`).

use std::sync::Arc;

use opencode_kernel::{Feature, KernelBuilder, Slot};
use rune::{El, KeyEvent, Tx};
use session_view::palette::Pal;

pub use opencode_feature_pdf::{PdfHost, PdfPreviews};

use crate::App;

pub(crate) static PDF_PREVIEWS: Slot<PdfPreviews> = Slot::new();

impl PdfHost for App {
    crate::kernel::impl_app_slot_methods!(
        PDF_PREVIEWS => get: pdfs, untracked: pdfs_untracked, mut: pdfs_mut -> PdfPreviews
    );
    crate::kernel::delegate_app_host_methods!(is_composer_focused, is_side_focused);
    crate::kernel::forward_app_methods! {
        fn can_open_in(&self) -> bool;
        fn can_reveal_outside(&self) -> bool;
    }

    fn pdf_view_scale(&self) -> f32 {
        crate::windows::view_scale(self) * self.effective_zoom()
    }

    fn active_pdf_tab(&self) -> Option<(String, String)> {
        self.active_file_tab()
            .and_then(|(sid, path)| Some((sid, path?)))
    }

    fn notify_panels_changed(&self) {
        crate::plugin_host::bump_scope(crate::plugin_host::SurfaceScope::Panels);
    }

    fn open_in_current_label(&self) -> Option<&'static str> {
        crate::open_in::current_info(self).map(|(label, _, _)| label)
    }

    fn open_in_finder_label(&self) -> &'static str {
        crate::open_in::finder_label(self)
    }

    fn open_in_launch_current(&mut self, rel: &str) {
        crate::open_in::open_current(self, rel, false, false);
    }

    fn open_in_reveal(&mut self, rel: &str) {
        self.open_in_app_as(crate::open_in::FINDER, rel, false, true);
    }

    fn open_in_reveal_outside(&mut self, abs_path: &str) {
        crate::files::links::reveal_outside_file(self, abs_path);
    }
}

pub fn view(
    app: &App,
    p: &Pal,
    sid: &str,
    path: &str,
    bytes: Option<&Arc<[u8]>>,
    size: usize,
) -> El {
    opencode_feature_pdf::view(app, p, sid, path, bytes, size)
}

pub fn sync_preview(app: &mut App, sid: &str, path: &str, bytes: Arc<[u8]>) {
    opencode_feature_pdf::sync_preview(app, sid, path, bytes);
}

pub fn close_preview(app: &mut App, sid: &str, path: &str) {
    opencode_feature_pdf::close_preview(app, sid, path);
}

pub fn forget_session(app: &mut App, sid: &str) {
    opencode_feature_pdf::forget_session(app, sid);
}

pub fn close_all(app: &mut App) {
    opencode_feature_pdf::close_all(app);
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    opencode_feature_pdf::poll(app, tx)
}

pub fn has_pending_work(app: &App) -> bool {
    opencode_feature_pdf::has_pending_work(app)
}

pub fn key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    opencode_feature_pdf::key(app, ev, tx)
}

pub fn doc_version_stamp(app: &App, sid: &str, path: &str) -> u64 {
    if !opencode_feature_files::pdf::is_pdf(path) {
        return 0;
    }
    opencode_feature_pdf::doc_version_stamp(app, sid, path)
}

/// Kernel feature registration for native PDF document previews.
pub struct PdfFeature;

impl Feature<App> for PdfFeature {
    fn id(&self) -> &'static str {
        "feature.pdf"
    }

    fn register(&self, builder: &mut KernelBuilder<App>) {
        builder.register_slot(&PDF_PREVIEWS);
        builder.add_rest("pdf.rest", |s, _| {
            let _ = opencode_feature_pdf::on_rest(s);
        });
        builder.add_close("pdf.close", close_all);
    }
}
