use gpui::{Rgba, Window, WindowAppearance, rgb};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub background: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub danger: Rgba,
}

impl Theme {
    pub fn of(window: &Window) -> Self {
        match window.appearance() {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self {
                dark: true,
                background: rgb(0x181616),
                text: rgb(0xf5f4f0),
                muted: rgb(0x9d9893),
                danger: rgb(0xff7b72),
            },
            _ => Self {
                dark: false,
                background: rgb(0xfaf9f7),
                text: rgb(0x1f1c1b),
                muted: rgb(0x736d68),
                danger: rgb(0xb3261e),
            },
        }
    }
}
