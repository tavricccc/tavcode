//! The window's frame: Rune's own, with what the app paints into effect slots at their places in
//! it. The new-session Easter egg (`egg::gpu`) owns its marks. A frame without it on screen is
//! exactly Rune's default frame.

use rune::compose::Frame;

use crate::App;

#[derive(Default)]
pub struct AppCompositor {
    #[cfg(not(target_arch = "wasm32"))]
    egg: crate::egg::gpu::EggGpu,
    #[cfg(not(target_arch = "wasm32"))]
    had_egg: bool,
}

impl rune::Compositor<App> for AppCompositor {
    fn draws_own(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.egg.draws_own() {
            return true;
        }
        false
    }

    fn partial_frames(&self) -> bool {
        true
    }

    fn release_gpu(&mut self) {
        *self = Self::default();
    }

    fn render(&mut self, f: &mut Frame<'_, App>) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use crate::egg::EggHost as _;
            let egg = self.egg.prepare(f);
            let live_active = egg || f.rt.state.egg().live.is_some();
            self.had_egg = live_active;

            if !egg {
                return f.draw_ui();
            }
            let clear = f.rt.clear_color();
            let caches_before = f.rt.text.atlas.resident_caches.len();
            f.prepare_ui();
            if f.rt.text.atlas.resident_caches.len() < caches_before {
                f.rt.invalidate();
            }
            let (queue, device) = (f.queue, f.device);
            let egg = &mut self.egg;
            f.ui.draw_with(f.encoder, f.target, clear, &mut |pass, site| {
                if crate::egg::gpu::is_mark(site.mark) {
                    egg.draw(pass, site, queue, device);
                }
            });
        }
        #[cfg(target_arch = "wasm32")]
        f.draw_ui();
    }

    fn animating(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.egg.animating() {
            return true;
        }
        false
    }
}
