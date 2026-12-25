//! The scene shown while connecting: when it shows and leaves, what it says,
//! each cluster's colours, and the geometry [`crate::connect_scene`] draws.

use std::f64::consts::{PI, TAU};

/// Where the scene is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Idle,
    Connecting,
    /// Connected: the scene opens like an iris onto the page behind it.
    Arriving,
    /// Failed, or connected too soon for an entrance: a quick fade.
    Fading,
}

/// How long the iris takes to open, and the quick fade (as in app.css).
pub(crate) const ARRIVE_MS: f64 = 950.0;
pub(crate) const FADE_MS: f64 = 220.0;

/// From connecting to the last of the sidebar's sections landing (as in app.css).
pub(crate) const LANDING_MS: f64 = 1700.0;

/// A connect quicker than this gets the fade: an iris on a scene that has
/// barely appeared is only a flash.
const MIN_SHOWN_MS: f64 = 450.0;

/// The stage once connecting starts or ends. `animates` is false with reduced
/// motion or when the window isn't in front.
pub(crate) fn next_stage(was: Stage, connecting: bool, connected: bool, shown_ms: f64, animates: bool) -> Stage {
    if connecting {
        Stage::Connecting
    } else if was == Stage::Idle || !animates {
        Stage::Idle
    } else if connected && shown_ms >= MIN_SHOWN_MS {
        Stage::Arriving
    } else {
        Stage::Fading
    }
}

/// How long a leaving stage lasts.
pub(crate) fn leaves_after(stage: Stage) -> Option<f64> {
    match stage {
        Stage::Arriving => Some(ARRIVE_MS),
        Stage::Fading => Some(FADE_MS),
        Stage::Idle | Stage::Connecting => None,
    }
}

/// The line under the cluster's name, by how long it has been.
pub(crate) fn waiting_text(secs: u64) -> String {
    match secs {
        0..=3 => String::new(),
        4..=11 => format!("Waiting for the cluster to answer · {secs}s"),
        _ => format!("Taking longer than usual · {secs}s. Check your network or VPN, or pick another context above."),
    }
}

pub(crate) type Rgb = [f64; 3];

/// A scene's colours: three neon lights over a near-black backdrop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Palette {
    pub(crate) lights: [Rgb; 3],
    pub(crate) deep: Rgb,
}

const fn rgb(hex: u32) -> Rgb {
    [((hex >> 16) & 0xff) as f64, ((hex >> 8) & 0xff) as f64, (hex & 0xff) as f64]
}

const fn palette(a: u32, b: u32, c: u32, deep: u32) -> Palette {
    Palette { lights: [rgb(a), rgb(b), rgb(c)], deep: rgb(deep) }
}

/// Production's own colours; no other cluster gets red and amber.
pub(crate) const EMBER: Palette = palette(0xff3b3b, 0xff9f1c, 0xff3d9a, 0x140406);

pub(crate) const PALETTES: [Palette; 6] = [
    palette(0x22d3ee, 0x8b5cf6, 0x34d399, 0x04081a),
    palette(0xff4fd8, 0x7c5cff, 0x28e0ff, 0x0c0420),
    palette(0x2dd4bf, 0x3b82f6, 0xa3e635, 0x03101a),
    palette(0xa855f7, 0x38bdf8, 0xf472b6, 0x0a0520),
    palette(0x60a5fa, 0x34d399, 0xfde047, 0x040c1c),
    palette(0x818cf8, 0x2dd4bf, 0xe879f9, 0x070620),
];

/// A cluster's colours: always the same for the same name.
pub(crate) fn palette_for(context: &str, prod_like: bool) -> Palette {
    if prod_like {
        return EMBER;
    }
    // FNV-1a, which (unlike std's hasher) is promised never to change.
    let hash = context.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    PALETTES[((hash >> 32) % PALETTES.len() as u64) as usize]
}

pub(crate) fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

impl Palette {
    pub(crate) fn toward(self, to: Palette, t: f64) -> Palette {
        Palette { lights: std::array::from_fn(|i| mix(self.lights[i], to.lights[i], t)), deep: mix(self.deep, to.deep, t) }
    }

    /// Close enough that nobody could tell.
    pub(crate) fn near(&self, other: &Palette) -> bool {
        let close = |a: &Rgb, b: &Rgb| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0);
        close(&self.deep, &other.deep) && self.lights.iter().zip(&other.lights).all(|(a, b)| close(a, b))
    }

    /// The lights as a loop: 0, 1 and 2 are the same colour.
    pub(crate) fn at(&self, turn: f64) -> Rgb {
        let x = turn.rem_euclid(1.0) * 3.0;
        let i = (x as usize).min(2);
        mix(self.lights[i], self.lights[(i + 1) % 3], x - i as f64)
    }
}

pub(crate) fn css(c: Rgb, alpha: f64) -> String {
    format!("rgba({:.0},{:.0},{:.0},{alpha:.3})", c[0], c[1], c[2])
}

/// Canvas pixels per CSS pixel: sharp on Retina, but never so many pixels
/// that a full-screen window on a large display drops frames.
pub(crate) fn canvas_scale(w: f64, h: f64, dpr: f64) -> f64 {
    const MAX_PIXELS: f64 = 4_500_000.0;
    let wanted = dpr.clamp(1.0, 2.0);
    wanted.min((MAX_PIXELS / (w * h).max(1.0)).sqrt())
}

/// Slow, fast, slow, over 0..1.
pub(crate) fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The iris' radius when `p` (0..1) of the way open: from nothing to past
/// the farthest corner (`reach`).
pub(crate) fn iris(p: f64, reach: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    // A held breath, then it bursts open.
    reach * 1.25 * ease(((p - 0.12) / 0.88).max(0.0)).powf(1.35)
}

/// Where the sidebar's rows-to-be go: the middle of each, from below its fixed
/// entries down, spaced like the closed sections that replace them. None when the sidebar is too narrow to show them.
pub(crate) fn ghost_rows(side: f64, from: f64, height: f64) -> Vec<f64> {
    const STEP: f64 = 40.0;
    if side < 110.0 {
        return vec![];
    }
    (0..12).map(|i| from + 28.0 + STEP * f64::from(i)).take_while(|y| y + 14.0 < height).collect()
}

/// A point `t` (0..1) of the way along a cubic curve.
pub(crate) fn bezier(p: [(f64, f64); 4], t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    (0..4).fold((0.0, 0.0), |(x, y), i| (x + k[i] * p[i].0, y + k[i] * p[i].1))
}

/// Small, fast and seeded: the scene needs scatter, not secrets.
pub(crate) struct Rng(u32);

impl Rng {
    pub(crate) fn new(seed: u32) -> Self {
        Rng(seed.max(1))
    }

    /// 0..1
    pub(crate) fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        f64::from(self.0) / (f64::from(u32::MAX) + 1.0)
    }
}

/// A star in the warp: a direction from the centre, and how far away it is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Star {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) z: f64,
    pub(crate) hue: f64,
}

pub(crate) const NEAR: f64 = 0.06;

impl Star {
    pub(crate) fn new(rng: &mut Rng) -> Self {
        let angle = rng.next() * TAU;
        // Not dead ahead: that's where the helm is.
        let r = 0.12 + 0.9 * rng.next().sqrt();
        Star { x: angle.cos() * r, y: angle.sin() * r, z: NEAR + (1.0 - NEAR) * rng.next(), hue: rng.next() }
    }

    /// Comes `by` closer; one that has passed starts again far away.
    pub(crate) fn fly(&mut self, by: f64, rng: &mut Rng) {
        self.z -= by;
        if self.z <= NEAR {
            *self = Star { z: 1.0, ..Star::new(rng) };
        }
    }
}

/// A point on the globe, and pairs of neighbours joined by a line.
pub(crate) type Point = [f64; 3];

/// `n` points spread evenly over a unit sphere (a Fibonacci lattice).
pub(crate) fn globe(n: usize) -> Vec<Point> {
    let golden = PI * (3.0 - 5.0_f64.sqrt());
    (0..n)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
            let r = (1.0 - y * y).sqrt();
            let a = golden * i as f64;
            [a.cos() * r, y, a.sin() * r]
        })
        .collect()
}

/// Each point joined to its nearest three, every pair once.
pub(crate) fn links(points: &[Point]) -> Vec<(usize, usize)> {
    let dist = |a: Point, b: Point| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>();
    let mut out: Vec<(usize, usize)> = points
        .iter()
        .enumerate()
        .flat_map(|(i, &p)| {
            let mut others: Vec<usize> = (0..points.len()).filter(|&j| j != i).collect();
            others.sort_by(|&a, &b| dist(p, points[a]).total_cmp(&dist(p, points[b])));
            others.into_iter().take(3).map(move |j| (i.min(j), i.max(j)))
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Turns a point about the upright axis, then tips it toward the viewer.
pub(crate) fn turn(p: Point, spin: f64, tilt: f64) -> Point {
    let (s, c) = spin.sin_cos();
    let (x, z) = (p[0] * c + p[2] * s, p[2] * c - p[0] * s);
    let (s, c) = tilt.sin_cos();
    [x, p[1] * c - z * s, p[1] * s + z * c]
}

#[cfg(test)]
#[path = "connect_scene_tests.rs"]
mod tests;
