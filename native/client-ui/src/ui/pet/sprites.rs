//! The pictures of the pet. `assets/pet/draw.py` draws them and says when each is shown.

use gpui::{Bounds, Pixels, Point, Rgba, Window, fill, point, px, rgba, size};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

/// Something the pet does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Clip {
    Idle,
    Work,
    Think,
    Alert,
    Happy,
    Error,
    /// Lies down. Played once, before [`Clip::Doze`].
    Sleep,
    Doze,
    Walk,
    Held,
}

/// Pixels of one color, measured in pixels of the picture.
struct Block {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    color: Rgba,
}

#[derive(Deserialize)]
struct Timing {
    width: u32,
    height: u32,
    /// Pictures by number, each with its time in milliseconds.
    clips: HashMap<Clip, Vec<(usize, u64)>>,
}

pub struct Sprites {
    timing: Timing,
    pictures: Vec<Vec<Block>>,
}

/// One picture of a clip, and how long it stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    picture: usize,
    pub left: Duration,
}

/// Joins equal pixels to as few rectangles as a simple search finds.
fn blocks(width: u32, height: u32, pixel: impl Fn(u32, u32) -> u32) -> Vec<Block> {
    let mut done = vec![false; (width * height) as usize];
    let mut out = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let color = pixel(x, y);
            if color & 0xFF == 0 || done[(y * width + x) as usize] {
                continue;
            }
            let free = |done: &[bool], x: u32, y: u32| !done[(y * width + x) as usize] && pixel(x, y) == color;
            let end = (x..width).find(|&i| !free(&done, i, y)).unwrap_or(width);
            let bottom = (y..height).find(|&j| !(x..end).all(|i| free(&done, i, j))).unwrap_or(height);
            for j in y..bottom {
                done[(j * width + x) as usize..(j * width + end) as usize].fill(true);
            }
            out.push(Block { x, y, width: end - x, height: bottom - y, color: rgba(color) });
        }
    }
    out
}

impl Sprites {
    pub fn get() -> &'static Self {
        static SPRITES: OnceLock<Sprites> = OnceLock::new();
        SPRITES.get_or_init(|| {
            let timing: Timing =
                serde_json::from_str(include_str!("../../../assets/pet/pet.json")).expect("pet.json is valid");
            let sheet = image::load_from_memory(include_bytes!("../../../assets/pet/pet.png"))
                .expect("pet.png is valid")
                .into_rgba8();
            let (width, height) = (timing.width, timing.height);
            let columns = sheet.width() / width;
            let pictures = (0..sheet.height() / height * columns)
                .map(|i| {
                    let (left, top) = (i % columns * width, i / columns * height);
                    blocks(width, height, |x, y| u32::from_be_bytes(sheet.get_pixel(left + x, top + y).0))
                })
                .collect();
            Self { timing, pictures }
        })
    }

    /// Width and height of every picture.
    pub fn size(&self) -> (f32, f32) {
        (self.timing.width as f32, self.timing.height as f32)
    }

    pub fn length(&self, clip: Clip) -> Duration {
        Duration::from_millis(self.timing.clips[&clip].iter().map(|(_, time)| time).sum())
    }

    /// What `clip` shows after `elapsed`. It starts over at its end.
    pub fn frame(&self, clip: Clip, elapsed: Duration) -> Frame {
        let mut at = Duration::from_nanos((elapsed.as_nanos() % self.length(clip).as_nanos()) as u64);
        for &(picture, time) in &self.timing.clips[&clip] {
            let time = Duration::from_millis(time);
            if at < time {
                return Frame { picture, left: time - at };
            }
            at -= time;
        }
        unreachable!("the time is within the clip")
    }

    /// Paints with the middle of the lowest row at `feet`. `cell` is the size of a pixel of the picture
    /// and should be a whole number of device pixels, so that no gaps show.
    pub fn paint(&self, frame: Frame, feet: Point<Pixels>, cell: Pixels, mirrored: bool, window: &mut Window) {
        let (width, height) = self.size();
        let origin = window.pixel_snap_point(point(feet.x - cell * (width / 2.0), feet.y - cell * height));
        for block in &self.pictures[frame.picture] {
            let x = if mirrored { self.timing.width - block.x - block.width } else { block.x };
            let at = origin + point(cell * x as f32, cell * block.y as f32);
            let bounds = Bounds::new(at, size(cell * block.width as f32, cell * block.height as f32));
            window.paint_quad(fill(bounds, block.color));
        }
    }
}

/// The size near `wanted` that is a whole number of device pixels.
pub fn cell(wanted: f32, scale: f32) -> Pixels {
    px((wanted * scale).round().max(1.0) / scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Clip; 10] = [
        Clip::Idle, Clip::Work, Clip::Think, Clip::Alert, Clip::Happy, Clip::Error, Clip::Sleep, Clip::Doze, Clip::Walk,
        Clip::Held,
    ];

    #[test]
    fn every_clip_shows_pictures_that_exist() {
        let sprites = Sprites::get();
        for clip in ALL {
            let mut at = Duration::ZERO;
            while at < sprites.length(clip) {
                let frame = sprites.frame(clip, at);
                assert!(!sprites.pictures[frame.picture].is_empty(), "{clip:?} is empty at {at:?}");
                assert!(frame.left >= Duration::from_millis(40), "{clip:?} is too fast");
                at += frame.left;
            }
            assert_eq!(sprites.frame(clip, at), sprites.frame(clip, Duration::ZERO), "{clip:?} starts over");
        }
    }

    #[test]
    fn blocks_cover_each_pixel_once() {
        let picture = [[1, 1, 0], [1, 1, 2], [3, 1, 2]];
        let color = |x: u32, y: u32| picture[y as usize][x as usize] << 8 | if picture[y as usize][x as usize] > 0 { 0xFF } else { 0 };
        let found = blocks(3, 3, color);
        assert_eq!(found.iter().map(|b| b.width * b.height).sum::<u32>(), 8);
        assert_eq!(found.len(), 4);
    }

    #[test]
    fn a_cell_fills_whole_device_pixels() {
        assert_eq!(cell(2.0, 1.0), px(2.0));
        assert_eq!(cell(2.0, 1.25) * 1.25, px(3.0));
        assert_eq!(cell(0.1, 1.0), px(1.0));
    }
}
