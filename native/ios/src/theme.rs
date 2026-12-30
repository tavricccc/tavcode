use gpui::{Rgba, Window, WindowAppearance, rgb, rgba};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub background: Rgba,
    pub surface: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub selection: Rgba,
    pub danger: Rgba,
}

impl Theme {
    pub fn of(window: &Window) -> Self {
        match window.appearance() {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self {
                dark: true,
                background: rgb(0x181616),
                surface: rgb(0x262323),
                text: rgb(0xf5f4f0),
                muted: rgb(0x9d9893),
                accent: rgb(0xf25555),
                selection: rgba(0xf2555555),
                danger: rgb(0xff7b72),
            },
            _ => Self {
                dark: false,
                background: rgb(0xfaf9f7),
                surface: rgb(0xeeebe7),
                text: rgb(0x1f1c1b),
                muted: rgb(0x736d68),
                accent: rgb(0xd93f3f),
                selection: rgba(0xd93f3f40),
                danger: rgb(0xb3261e),
            },
        }
    }
}
