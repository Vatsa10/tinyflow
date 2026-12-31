//! Lottie animations for the overlay and the menu bar icon, rendered on the CPU by tlottie.

use tlottie::{CPURenderer, ChannelOrder, Composition, Limits, ParseOptions, RenderOptions};

/// The overlay's voice bars. The timeline is the microphone level, not time: frame 0 is silence, the last frame
/// full volume (see `scripts/gen_lottie.py`).
pub const LEVEL_JSON: &[u8] = include_bytes!("../../../assets/level.json");
/// The loop shown while the last words are being recognized.
pub const BUSY_JSON: &[u8] = include_bytes!("../../../assets/busy.json");
/// The menu bar glyph (frame 0: idle, last frame: recording).
pub const GLYPH_JSON: &[u8] = include_bytes!("../../../assets/glyph.json");

pub struct Anim {
    renderer: CPURenderer,
    pixels: Vec<u32>,
    alpha: Vec<u8>,
}

impl Anim {
    /// Pixels come out as premultiplied `[R, G, B, A]` bytes (what Core Graphics calls premultiplied-last).
    pub fn new(json: &[u8]) -> Result<Anim, String> {
        let options = ParseOptions { channel_order: ChannelOrder::Rgba, ..ParseOptions::default() };
        let comp = Composition::parse_with_options(json, &Limits::default(), &options).map_err(|e| format!("lottie: {e:?}"))?;
        Ok(Anim { renderer: CPURenderer::new(comp), pixels: Vec::new(), alpha: Vec::new() })
    }

    pub fn frame_count(&self) -> u32 {
        self.renderer.composition().frame_count()
    }

    pub fn frame_rate(&self) -> f32 {
        self.renderer.composition().frame_rate
    }

    /// Composition size (its own units: points at 1x).
    pub fn size(&self) -> (u32, u32) {
        (self.renderer.composition().width, self.renderer.composition().height)
    }

    /// The frame for a position in [0, 1] of the timeline.
    pub fn frame_at(&self, t: f32) -> f32 {
        t.clamp(0.0, 1.0) * self.frame_count().saturating_sub(1) as f32
    }

    /// The frame of a loop after `secs` of playing.
    pub fn frame_looped(&self, secs: f64) -> f32 {
        let n = self.frame_count().max(1) as f64;
        ((secs * self.frame_rate() as f64) % n) as f32
    }

    /// `width * height * 4` bytes, premultiplied RGBA, rows top to bottom.
    pub fn render(&mut self, frame: f32, width: u32, height: u32) -> Result<&[u8], String> {
        let n = width as usize * height as usize;
        self.pixels.resize(n, 0);
        self.renderer.render(frame, &mut self.pixels, width, height, RenderOptions::default()).map_err(|e| format!("lottie: {e:?}"))?;
        Ok(words_as_bytes(&self.pixels))
    }

    /// `width * height` coverage bytes: the shape without its colours (a template image tints it).
    pub fn render_alpha(&mut self, frame: f32, width: u32, height: u32) -> Result<&[u8], String> {
        self.alpha.resize(width as usize * height as usize, 0);
        self.renderer.render_alpha8(frame, &mut self.alpha, width, height, RenderOptions::default()).map_err(|e| format!("lottie: {e:?}"))?;
        Ok(&self.alpha)
    }
}

/// The pixel words as the bytes they are in memory (little-endian targets: R, G, B, A).
fn words_as_bytes(px: &[u32]) -> &[u8] {
    // SAFETY: u8 has no alignment or validity requirements, and the length covers exactly the same memory.
    unsafe { std::slice::from_raw_parts(px.as_ptr().cast::<u8>(), px.len() * 4) }
}

/// Layout and motion of the recording overlay, in one place. The motion follows a few fixed rules: the overlay is
/// summoned by a key many times a day, so it appears at once with no entrance animation; its width follows the text
/// on a critically damped spring (it starts from wherever it is, so a change mid-flight never jumps); it leaves with
/// a short ease-out fade; and with Reduce Motion on nothing moves, values are set directly.
pub mod hud {
    /// Pill height and the width that holds only the voice bars (pt).
    pub const HEIGHT: f64 = 40.0;
    pub const MIN_WIDTH: f64 = 76.0;
    pub const MAX_WIDTH: f64 = 560.0;
    /// Space left and right of the content, and between the bars and the text (pt).
    pub const PAD: f64 = 14.0;
    pub const GAP: f64 = 10.0;
    /// Distance of the pill from the bottom of the screen's usable area (pt).
    pub const BOTTOM: f64 = 72.0;
    pub const FONT_SIZE: f64 = 13.0;
    /// Spring response of the width (s): Apple's value for moving things, with no overshoot.
    pub const WIDTH_RESPONSE: f64 = 0.30;
    /// The fade out (s): well under the 300 ms ceiling for interface motion.
    pub const EXIT_FADE: f64 = 0.14;
    /// How long a notice (an error, "No speech heard") stays (s).
    pub const NOTICE_SECS: f64 = 2.2;
}

/// A critically damped spring (damping ratio 1: no overshoot from rest), stepped in closed form so any frame time
/// is stable. Retargeting keeps the current value and velocity, which is what makes it interruptible.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f64,
    pub velocity: f64,
    pub target: f64,
    omega: f64,
}

impl Spring {
    /// `response`: roughly how long it takes to get there (s).
    pub fn new(value: f64, response: f64) -> Spring {
        Spring { value, velocity: 0.0, target: value, omega: std::f64::consts::TAU / response.max(1e-3) }
    }

    /// Jump there, at rest (Reduce Motion, or a value nobody is looking at yet).
    pub fn snap(&mut self, value: f64) {
        (self.value, self.velocity, self.target) = (value, 0.0, value);
    }

    pub fn step(&mut self, dt: f64) -> f64 {
        let (w, t) = (self.omega, dt.max(0.0));
        let y0 = self.value - self.target;
        let c = self.velocity + w * y0;
        let e = (-w * t).exp();
        self.value = self.target + (y0 + c * t) * e;
        self.velocity = (self.velocity - w * c * t) * e;
        if self.settled() {
            self.snap(self.target);
        }
        self.value
    }

    pub fn settled(&self) -> bool {
        (self.value - self.target).abs() < 0.25 && self.velocity.abs() < 0.5
    }
}

/// `cubic-bezier(0.23, 1, 0.32, 1)`: the strong ease-out for things entering or leaving. `t` and the result are in
/// [0, 1].
pub fn ease_out(t: f64) -> f64 {
    cubic_bezier(0.23, 1.0, 0.32, 1.0, t)
}

/// A CSS `cubic-bezier(x1, y1, x2, y2)` timing function at progress `x`.
pub fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    let at = |p1: f64, p2: f64, s: f64| 3.0 * (1.0 - s) * (1.0 - s) * s * p1 + 3.0 * (1.0 - s) * s * s * p2 + s * s * s;
    // the curve's x is monotonic in its parameter for control points in [0, 1]: bisect for the parameter
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if at(x1, x2, mid) < x { lo = mid } else { hi = mid }
    }
    at(y1, y2, (lo + hi) / 2.0)
}

/// Smooths the microphone level for display: fast attack, slow release, on a perceptual (dB) scale.
#[derive(Debug, Clone, Copy, Default)]
pub struct LevelMeter {
    shown: f32,
}

impl LevelMeter {
    /// `rms` of the newest audio in [0, 1]; `dt` seconds since the last call. Returns the bar level in [0, 1].
    pub fn update(&mut self, rms: f32, dt: f32) -> f32 {
        // -50 dBFS (a quiet room) .. -12 dBFS (loud speech close to the microphone)
        let db = 20.0 * rms.max(1e-6).log10();
        let target = ((db + 50.0) / 38.0).clamp(0.0, 1.0);
        let rate = if target > self.shown { 18.0 } else { 6.0 };
        self.shown += (target - self.shown) * (1.0 - (-rate * dt.max(0.0)).exp());
        self.shown
    }

    pub fn reset(&mut self) {
        self.shown = 0.0;
    }
}

pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coverage(a: &mut Anim, t: f32) -> usize {
        let (w, h) = a.size();
        let frame = a.frame_at(t);
        a.render(frame, w * 2, h * 2).unwrap().as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count()
    }

    #[test]
    fn level_bars_grow_with_the_level() {
        let mut a = Anim::new(LEVEL_JSON).unwrap();
        assert!(a.frame_count() > 10);
        let quiet = coverage(&mut a, 0.0);
        let mid = coverage(&mut a, 0.5);
        let loud = coverage(&mut a, 1.0);
        assert!(quiet > 0, "bars are visible in silence");
        assert!(quiet < mid && mid < loud, "{quiet} < {mid} < {loud}");
    }

    #[test]
    fn pixels_are_premultiplied_rgba() {
        let mut a = Anim::new(LEVEL_JSON).unwrap();
        let (w, h) = a.size();
        let full = a.frame_at(1.0);
        let px = a.render(full, w, h).unwrap();
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert!(px.as_chunks::<4>().0.iter().all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
        assert!(px.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
    }

    #[test]
    fn busy_loop_and_glyph_render() {
        let mut b = Anim::new(BUSY_JSON).unwrap();
        let n = b.frame_count();
        assert!(n >= 30);
        assert!(coverage(&mut b, 0.0) > 0);
        assert!((b.frame_looped(n as f64 / b.frame_rate() as f64 + 0.1) - b.frame_looped(0.1)).abs() < 0.01);
        let mut g = Anim::new(GLYPH_JSON).unwrap();
        let alpha = g.render_alpha(0.0, 36, 36).unwrap();
        assert_eq!(alpha.len(), 36 * 36);
        assert!(alpha.contains(&255) && alpha.contains(&0));
    }

    #[test]
    fn spring_settles_without_overshoot_and_retargets_smoothly() {
        let mut s = Spring::new(76.0, hud::WIDTH_RESPONSE);
        s.target = 400.0;
        let mut prev = s.value;
        for _ in 0..120 {
            let v = s.step(1.0 / 60.0);
            assert!(v >= prev - 1e-9 && v <= 400.0 + 1e-9, "monotonic, no overshoot: {prev} -> {v}");
            prev = v;
        }
        assert!(s.settled() && s.value == 400.0);
        // most of the way within the response time
        let mut s = Spring::new(0.0, 0.3);
        s.target = 100.0;
        for _ in 0..18 {
            s.step(1.0 / 60.0);
        }
        assert!(s.value > 90.0, "{}", s.value);
        // a new target mid-flight starts from the live value and velocity: no jump
        let mut s = Spring::new(0.0, 0.3);
        s.target = 100.0;
        for _ in 0..5 {
            s.step(1.0 / 60.0);
        }
        let (before, vel) = (s.value, s.velocity);
        s.target = 20.0;
        let after = s.step(1.0 / 600.0);
        assert!(vel > 0.0 && (after - before - vel / 600.0).abs() < 0.2, "it keeps moving at its speed: {before} -> {after} at {vel}/s");
        // one long frame is as stable as many short ones
        let mut s = Spring::new(0.0, 0.3);
        s.target = 50.0;
        assert!((s.step(10.0) - 50.0).abs() < 1e-6);
        s.snap(7.0);
        assert_eq!((s.value, s.velocity, s.target), (7.0, 0.0, 7.0));
    }

    #[test]
    fn ease_out_is_fast_first() {
        assert!(ease_out(0.0).abs() < 1e-6 && (ease_out(1.0) - 1.0).abs() < 1e-6);
        assert!(ease_out(0.25) > 0.7, "most of the change happens early: {}", ease_out(0.25));
        assert!((0..=100).map(|i| ease_out(i as f64 / 100.0)).collect::<Vec<_>>().windows(2).all(|w| w[1] >= w[0] - 1e-9));
        assert!((cubic_bezier(0.0, 0.0, 1.0, 1.0, 0.37) - 0.37).abs() < 1e-6, "the linear curve is the identity");
    }

    #[test]
    fn rejects_bad_json() {
        assert!(Anim::new(b"{ nope").is_err());
    }

    #[test]
    fn meter_attacks_fast_and_releases_slowly() {
        let mut m = LevelMeter::default();
        assert_eq!(m.update(0.0, 0.033), 0.0);
        let mut up = 0.0;
        for _ in 0..6 {
            up = m.update(0.2, 0.033);
        }
        assert!(up > 0.9, "{up}");
        let down = m.update(0.0, 0.033);
        assert!(down > 0.6 && down < up, "{down}");
        for _ in 0..60 {
            m.update(0.0, 0.033);
        }
        assert!(m.update(0.0, 0.033) < 0.01);
        assert!((rms(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-6);
        assert_eq!(rms(&[]), 0.0);
    }
}
