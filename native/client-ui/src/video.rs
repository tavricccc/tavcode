//! An open video and the picture of it on screen.

use crate::platform::{MediaPlayer, VideoPlayer};
use gpui::{RenderImage, Window};
use std::sync::{Arc, Mutex};

/// A video on another device is fetched whole, up to the same size as on the web.
pub const MAX_REMOTE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug)]
pub struct Video {
    player: Box<dyn VideoPlayer>,
    shown: Mutex<Option<Arc<RenderImage>>>,
}

impl Video {
    pub fn new(player: Box<dyn VideoPlayer>) -> Self {
        Self { player, shown: Mutex::new(None) }
    }

    pub fn player(&self) -> &dyn MediaPlayer {
        &*self.player
    }

    /// The picture to draw now. The one it replaces gives its graphics memory back.
    pub fn picture(&self, window: &mut Window) -> Option<Arc<RenderImage>> {
        let newest = self.player.newest_picture();
        let mut shown = self.shown.lock().unwrap();
        if *shown != newest
            && let Some(old) = std::mem::replace(&mut *shown, newest.clone())
        {
            let _ = window.drop_image(old);
        }
        newest
    }
}
