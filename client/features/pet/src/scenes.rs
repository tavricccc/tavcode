//! The animations of the pet (`assets/pet.json`, imported from clawd-pet).

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use rune::{Color, Shape as RuneShape};
use serde::Deserialize;

/// How long one scene of an act plays before the next.
const TURN: Duration = Duration::from_secs(9);
/// Where the middle of the body and the ground are in every scene.
const FEET: (f32, f32) = (7.5, 16.0);

/// Something the pet does. Each has one or more scenes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Act {
    Idle,
    /// Now and then while nothing happens.
    Pastime,
    Think,
    Subagents,
    Read,
    Edit,
    Run,
    Browse,
    Reply,
    Work,
    Ask,
    Done,
    Fail,
    /// The quota is used up.
    Tired,
    Stopped,
    Greet,
    Yawn,
    Sleep,
    Walk,
    Held,
    Offline,
    NewYear,
    Valentine,
    Halloween,
    Christmas,
}

/// A rectangle as x, y, width and height, or the corners of another shape.
#[derive(Deserialize)]
struct Shape {
    at: Vec<f32>,
    color: u32,
    #[serde(default = "opaque")]
    opacity: f32,
    /// What carries it, from the outside in.
    motions: Vec<usize>,
}

fn opaque() -> f32 {
    1.0
}

/// An animation of CSS. Each key has a time from 0 to 1 and then its values.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Motion {
    time: f32,
    delay: f32,
    /// 1 goes back and forth, 2 the same from the end, 3 always backwards.
    turn: u8,
    /// None for a steady pace, one number of steps, or the four of a Bézier curve.
    ease: Vec<f32>,
    origin: [f32; 2],
    /// What the values of `move` are: `t`ranslate, `r`otate, `s`cale and s`k`ew.
    order: String,
    #[serde(rename = "move")]
    shift: Vec<Vec<f32>>,
    fade: Vec<Vec<f32>>,
    tint: Vec<(f32, u32)>,
}

#[derive(Deserialize)]
pub struct Scene {
    motions: Vec<Motion>,
    shapes: Vec<Shape>,
}

#[derive(Deserialize)]
pub struct Scenes {
    acts: HashMap<Act, Vec<String>>,
    scenes: HashMap<String, Scene>,
}

/// The matrix of CSS, which maps (x, y) to (ax + cy + e, bx + dy + f).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Matrix([f32; 6]);

impl Matrix {
    const NONE: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn then(self, Self([a, b, c, d, e, f]): Self) -> Self {
        let m = self.0;
        Self([
            m[0] * a + m[2] * b,
            m[1] * a + m[3] * b,
            m[0] * c + m[2] * d,
            m[1] * c + m[3] * d,
            m[0] * e + m[2] * f + m[4],
            m[1] * e + m[3] * f + m[5],
        ])
    }

    fn apply(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let m = self.0;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }
}

/// How far along a motion is after the share `x` of its time.
fn eased(ease: &[f32], x: f32) -> f32 {
    match *ease {
        [steps] => (x * steps).floor() / steps,
        [x1, y1, x2, y2] => {
            let along = |a: f32, b: f32, t: f32| {
                3.0 * a * t * (1.0 - t).powi(2) + 3.0 * b * t * t * (1.0 - t) + t.powi(3)
            };
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..14 {
                let middle = (low + high) / 2.0;
                if along(x1, x2, middle) < x {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            along(y1, y2, low)
        }
        _ => x,
    }
}

impl Motion {
    /// The share of its time that has passed.
    fn at(&self, elapsed: f32) -> f32 {
        let rounds = ((elapsed - self.delay) / self.time).max(0.0);
        let (round, at) = (rounds.floor() as u64, rounds.fract());
        let back = match self.turn {
            1 => round % 2 == 1,
            2 => round.is_multiple_of(2),
            turn => turn == 3,
        };
        if back { 1.0 - at } else { at }
    }

    /// The values of a track, without the time.
    fn mixed(&self, keys: &[Vec<f32>], at: f32) -> Vec<f32> {
        let next = keys.iter().position(|key| at <= key[0]).unwrap_or(keys.len() - 1);
        let (from, to) = (&keys[next.saturating_sub(1)], &keys[next]);
        let share = if to[0] > from[0] {
            eased(&self.ease, ((at - from[0]) / (to[0] - from[0])).clamp(0.0, 1.0))
        } else {
            1.0
        };
        from[1..].iter().zip(&to[1..]).map(|(a, b)| a + (b - a) * share).collect()
    }

    fn matrix(&self, at: f32) -> Matrix {
        let [x, y] = self.origin;
        let mut matrix = Matrix([1.0, 0.0, 0.0, 1.0, x, y]);
        let values = self.mixed(&self.shift, at);
        let mut values = values.into_iter();
        let mut next = || values.next().unwrap_or_default();
        for step in self.order.chars() {
            matrix = matrix.then(Matrix(match step {
                't' => [1.0, 0.0, 0.0, 1.0, next(), next()],
                's' => [next(), 0.0, 0.0, next(), 0.0, 0.0],
                'r' => {
                    let (sin, cos) = next().to_radians().sin_cos();
                    [cos, sin, -sin, cos, 0.0, 0.0]
                }
                _ => [1.0, 0.0, next().to_radians().tan(), 1.0, 0.0, 0.0],
            }));
        }
        matrix.then(Matrix([1.0, 0.0, 0.0, 1.0, -x, -y]))
    }
}

impl Scenes {
    pub fn get() -> &'static Self {
        static SCENES: OnceLock<Scenes> = OnceLock::new();
        SCENES.get_or_init(|| {
            serde_json::from_str(include_str!("../assets/pet.json")).expect("pet.json is valid")
        })
    }

    /// The scene of `act` after `elapsed`. `turn` tells with which one it began.
    pub fn of(&self, act: Act, turn: usize, elapsed: Duration) -> &Scene {
        let names = &self.acts[&act];
        let played = (elapsed.as_secs() / TURN.as_secs()) as usize;
        &self.scenes[&names[turn.wrapping_add(played) % names.len()]]
    }
}

#[inline]
fn rgb_alpha(hex: u32, alpha: f32) -> Color {
    Color {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: alpha.clamp(0.0, 1.0),
    }
}

#[inline]
fn snap_point(pt: [f32; 2], scale: f32) -> [f32; 2] {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    [(pt[0] * scale).round() / scale, (pt[1] * scale).round() / scale]
}

impl Scene {
    /// Builds a Rune vector [`RuneShape`] with the middle of the ground below the pet at `feet`
    /// inside a canvas of `view_box = [w, h]`. `unit` is the size of one pixel of the scene and
    /// should be a whole number of device pixels so no gaps show.
    pub fn to_shape(
        &self,
        elapsed: Duration,
        feet: [f32; 2],
        view_box: [f32; 2],
        unit: f32,
        scale: f32,
        mirrored: bool,
    ) -> RuneShape {
        let elapsed = elapsed.as_secs_f32();
        let motions: Vec<_> = self
            .motions
            .iter()
            .map(|motion| {
                let at = motion.at(elapsed);
                let matrix =
                    if motion.shift.is_empty() { Matrix::NONE } else { motion.matrix(at) };
                let fade =
                    if motion.fade.is_empty() { 1.0 } else { motion.mixed(&motion.fade, at)[0] };
                let tint = motion
                    .tint
                    .iter()
                    .take_while(|(from, _)| *from <= at)
                    .last()
                    .map(|(_, color)| *color);
                (matrix, fade, tint)
            })
            .collect();
        let origin = snap_point(feet, scale);
        let side = if mirrored { -1.0 } else { 1.0 };
        let mut out = RuneShape::new().view_box(view_box[0], view_box[1]);
        for shape in &self.shapes {
            let (mut matrix, mut opacity, mut color) = (Matrix::NONE, shape.opacity, shape.color);
            for (moved, fade, tint) in shape.motions.iter().map(|&i| motions[i]) {
                matrix = matrix.then(moved);
                opacity *= fade;
                color = tint.unwrap_or(color);
            }
            if opacity < 0.01 {
                continue;
            }
            let color = rgb_alpha(color, opacity);
            let place = |corner: (f32, f32)| -> [f32; 2] {
                let (x, y) = matrix.apply(corner);
                [origin[0] + unit * ((x - FEET.0) * side), origin[1] + unit * (y - FEET.1)]
            };
            let corners: Vec<[f32; 2]> = match shape.at[..] {
                [x, y, w, h] => {
                    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(place).to_vec()
                }
                ref corners => corners.chunks_exact(2).map(|at| place((at[0], at[1]))).collect(),
            };
            if corners.len() >= 3 {
                out = out.fill(corners, color);
            }
        }
        out
    }
}

/// The size near `wanted` that is a whole number of device pixels.
pub fn unit(wanted: f32, scale: f32) -> f32 {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    (wanted * scale).round().max(1.0) / scale
}

/// Like [`unit`], rounding down so the scene never exceeds a fixed window size.
pub fn unit_fit(wanted: f32, scale: f32) -> f32 {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    (wanted * scale).floor().max(1.0) / scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_act_has_scenes_that_can_be_played() {
        let scenes = Scenes::get();
        for act in [
            Act::Idle,
            Act::Pastime,
            Act::Think,
            Act::Subagents,
            Act::Read,
            Act::Edit,
            Act::Run,
            Act::Browse,
            Act::Reply,
            Act::Work,
            Act::Ask,
            Act::Done,
            Act::Fail,
            Act::Tired,
            Act::Stopped,
            Act::Greet,
            Act::Yawn,
            Act::Sleep,
            Act::Walk,
            Act::Held,
            Act::Offline,
            Act::NewYear,
            Act::Valentine,
            Act::Halloween,
            Act::Christmas,
        ] {
            for turn in 0..scenes.acts[&act].len() {
                assert!(!scenes.of(act, turn, Duration::ZERO).shapes.is_empty(), "{act:?} {turn}");
            }
        }
    }

    #[test]
    fn scenes_only_use_what_can_be_drawn() {
        for (name, scene) in &Scenes::get().scenes {
            for shape in &scene.shapes {
                assert!(shape.at.len() >= 4 && shape.at.len().is_multiple_of(2), "{name}");
                assert!(shape.motions.iter().all(|&i| i < scene.motions.len()), "{name}");
            }
            for motion in &scene.motions {
                let values: usize = motion
                    .order
                    .chars()
                    .map(|step| if matches!(step, 't' | 's') { 2 } else { 1 })
                    .sum();
                assert!(
                    motion.time > 0.0 && motion.shift.iter().all(|key| key.len() == values + 1),
                    "{name}"
                );
                assert!(matches!(motion.ease.len(), 0 | 1 | 4), "{name}");
                for at in 0..20 {
                    let at = motion.at(at as f32 * 0.17);
                    assert!((0.0..=1.0).contains(&at), "{name}");
                    assert!(
                        motion.shift.is_empty() || motion.matrix(at).0.iter().all(|n| n.is_finite()),
                        "{name}"
                    );
                }
            }
        }
    }

    #[test]
    fn motions_follow_css() {
        let motion = Motion {
            time: 2.0,
            turn: 1,
            order: "ts".into(),
            origin: [1.0, 0.0],
            ..Default::default()
        };
        assert_eq!((motion.at(0.5), motion.at(2.5)), (0.25, 0.75));
        let motion = Motion {
            shift: vec![vec![0.0, 0.0, 0.0, 1.0, 1.0], vec![1.0, 4.0, 2.0, 3.0, 1.0]],
            ..motion
        };
        // Halfway it is moved by (2, 1) and twice as wide around x = 1.
        assert_eq!(motion.matrix(0.5).apply((2.0, 0.0)), (5.0, 1.0));
        assert!((eased(&[0.42, 0.0, 0.58, 1.0], 0.5) - 0.5).abs() < 0.001);
        assert_eq!(eased(&[4.0], 0.6), 0.5);
    }

    #[test]
    fn the_scenes_of_an_act_take_turns() {
        let scenes = Scenes::get();
        let first = scenes.of(Act::Done, 0, Duration::ZERO) as *const Scene;
        assert_eq!(first, scenes.of(Act::Done, 0, TURN / 2) as *const Scene);
        assert_ne!(first, scenes.of(Act::Done, 0, TURN) as *const Scene);
        assert_ne!(first, scenes.of(Act::Done, 1, Duration::ZERO) as *const Scene);
    }

    #[test]
    fn a_unit_fills_whole_device_pixels() {
        assert_eq!(unit(2.0, 1.0), 2.0);
        assert_eq!(unit(2.0, 1.25) * 1.25, 3.0);
        assert_eq!(unit(0.1, 1.0), 1.0);
        assert_eq!(unit_fit(6.0, 1.25) * 1.25, 7.0);
    }

    #[test]
    fn builds_rune_shape_for_normal_and_mirrored_poses() {
        let scene = Scenes::get().of(Act::Idle, 0, Duration::ZERO);
        let normal = scene.to_shape(Duration::ZERO, [100.0, 140.0], [200.0, 160.0], 5.0, 1.0, false);
        let mirrored = scene.to_shape(Duration::ZERO, [100.0, 140.0], [200.0, 160.0], 5.0, 1.0, true);
        let _ = (normal, mirrored);
    }
}
