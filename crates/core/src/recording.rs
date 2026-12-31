//! Two small pieces of timing around a recording, kept free of platform code so they can be tested:
//! the audio from just before the key went down (when the microphone is kept open), and how long to keep
//! listening after the key came up.

use std::collections::VecDeque;

/// Samples per second of everything here.
const SR: usize = 16_000;

/// How much audio from before the key press goes into a dictation when the microphone was already open (s).
/// People start speaking as they press; this is what keeps the first syllable.
pub const PRE_ROLL_SECS: f64 = 0.45;

/// The newest audio heard while nothing is being dictated.
#[derive(Debug)]
pub struct PreRoll {
    buf: VecDeque<f32>,
    cap: usize,
}

impl Default for PreRoll {
    fn default() -> PreRoll {
        PreRoll::new(PRE_ROLL_SECS)
    }
}

impl PreRoll {
    pub fn new(secs: f64) -> PreRoll {
        let cap = (secs * SR as f64) as usize;
        PreRoll { buf: VecDeque::with_capacity(cap), cap }
    }

    pub fn push(&mut self, pcm: &[f32]) {
        let pcm = &pcm[pcm.len().saturating_sub(self.cap)..];
        let over = (self.buf.len() + pcm.len()).saturating_sub(self.cap);
        self.buf.drain(..over);
        self.buf.extend(pcm);
    }

    /// The audio kept, oldest first; the buffer is empty afterwards.
    pub fn take(&mut self) -> Vec<f32> {
        self.buf.drain(..).collect()
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

/// Recording goes on at least this long after the key came up (s).
pub const TAIL_MIN: f64 = 0.08;
/// ...ends once it has been quiet this long (s)...
pub const TAIL_QUIET: f64 = 0.12;
/// ...and at the latest after this (s), however much is still being said.
pub const TAIL_MAX: f64 = 0.6;

/// The noise floor is the quietest level of the last this-many seconds (between one and two of them).
const FLOOR_WINDOW: f64 = 5.0;

/// Decides when a recording really ends after the key is released. People let go a little before they finish the
/// last word, so the microphone stays on until the voice has stopped: briefly when it already has, up to
/// [`TAIL_MAX`] while it has not. "Quiet" is judged against the room's own noise floor, measured during the
/// recording, so it works for a silent room and a noisy one alike.
#[derive(Debug, Clone, Copy)]
pub struct ReleaseTail {
    /// The quietest level (RMS) in the current stretch of [`FLOOR_WINDOW`] and in the one before it.
    quietest: [f32; 2],
    stretch: f64,
    released: Option<f64>,
    quiet_since: Option<f64>,
}

impl Default for ReleaseTail {
    fn default() -> ReleaseTail {
        ReleaseTail { quietest: [f32::MAX; 2], stretch: 0.0, released: None, quiet_since: None }
    }
}

impl ReleaseTail {
    pub fn new() -> ReleaseTail {
        ReleaseTail::default()
    }

    /// Call regularly while recording with the newest level and the time since the last call. The floor is the
    /// quietest level of the last 5 to 10 s: speech always has gaps in that time, and a floor that old readings
    /// drop out of follows the room when it changes.
    pub fn observe(&mut self, rms: f32, dt: f64) {
        // nothing real is below -80 dBFS: digital silence (a dropout) must not become the floor
        let rms = rms.max(1e-4);
        self.stretch += dt.clamp(0.0, 1.0);
        if self.stretch >= FLOOR_WINDOW {
            self.stretch = 0.0;
            self.quietest = [f32::MAX, self.quietest[0]];
        }
        self.quietest[0] = self.quietest[0].min(rms);
    }

    /// The level of the room when nobody speaks; None before anything was heard.
    pub fn floor(&self) -> Option<f32> {
        let f = self.quietest[0].min(self.quietest[1]);
        (f != f32::MAX).then_some(f)
    }

    /// Whether nobody is speaking at this level.
    pub fn is_quiet(&self, rms: f32) -> bool {
        // within 12 dB of the room's floor, or below -48 dBFS outright
        rms < (self.floor().unwrap_or(0.0) * 4.0).max(0.004)
    }

    /// The key came up.
    pub fn release(&mut self, now: f64) {
        self.released = Some(now);
        self.quiet_since = None;
    }

    pub fn is_released(&self) -> bool {
        self.released.is_some()
    }

    /// Whether to stop recording now. False until the key has been released.
    pub fn done(&mut self, now: f64, rms: f32) -> bool {
        let Some(released) = self.released else { return false };
        let waited = now - released;
        if waited >= TAIL_MAX {
            return true;
        }
        if !self.is_quiet(rms) {
            self.quiet_since = None;
            return false;
        }
        let since = *self.quiet_since.get_or_insert(now);
        waited >= TAIL_MIN && now - since >= TAIL_QUIET
    }
}

/// After the keyboard events were interrupted during a hold, this much silence ends the recording (s).
pub const GAP_QUIET: f64 = 3.0;

/// Notices a key release that no event reported: from polls of whether the key is physically down, or, where those
/// are blind, from silence after an interruption of the keyboard events (the only time a release can be missed).
///
/// The system's answer cannot be taken at face value: for some keys and keyboards it is "up" even while the key is
/// held. So "up" counts only once the same press has also been seen as down; otherwise the poll is blind and
/// says nothing, and the recording waits for the release event.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReleaseWatch {
    seen_down: bool,
    up_polls: u8,
    /// Once the keyboard events were interrupted: how long it has been quiet since (s).
    quiet_since_gap: Option<f64>,
}

impl ReleaseWatch {
    /// One poll while the key should be held. True when the release was missed (up on two polls in a row).
    pub fn poll(&mut self, is_down: bool) -> bool {
        self.seen_down |= is_down;
        self.up_polls = if is_down { 0 } else { self.up_polls.saturating_add(1) };
        self.seen_down && self.up_polls >= 2
    }

    /// The keyboard events were interrupted while the key was held: its release may have been among those lost.
    pub fn interrupted(&mut self) {
        self.quiet_since_gap.get_or_insert(0.0);
    }

    /// Call regularly during the hold. True when the release was probably missed: an interruption, then silence.
    pub fn listen(&mut self, quiet: bool, dt: f64) -> bool {
        let Some(t) = &mut self.quiet_since_gap else { return false };
        *t = if quiet { *t + dt } else { 0.0 };
        *t >= GAP_QUIET
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blind_key_poll_never_ends_a_recording() {
        let mut w = ReleaseWatch::default();
        for _ in 0..300 {
            assert!(!w.poll(false), "the key was never seen down, so \"up\" means nothing");
        }
    }

    #[test]
    fn silence_ends_a_hold_only_after_an_interruption() {
        let mut w = ReleaseWatch::default();
        assert!((0..100).all(|_| !w.listen(true, 1.0)), "a long pause while holding the key is fine");
        w.interrupted();
        assert!(!w.listen(true, 2.0));
        assert!(!w.listen(false, 1.0), "still speaking: start counting again");
        assert!(!w.listen(true, 2.0));
        w.interrupted();
        assert!(w.listen(true, 1.5), "a second interruption does not restart the count");
    }

    #[test]
    fn a_missed_release_is_noticed_on_the_second_poll() {
        let mut w = ReleaseWatch::default();
        assert!(!w.poll(true));
        assert!(!w.poll(false));
        assert!(!w.poll(true), "one odd reading is forgiven");
        assert!(!w.poll(false));
        assert!(w.poll(false));
    }

    #[test]
    fn pre_roll_keeps_the_newest() {
        let mut p = PreRoll::new(0.001); // 16 samples
        assert!(p.is_empty());
        p.push(&[1.0; 10]);
        p.push(&[2.0; 10]);
        assert_eq!(p.len(), 16);
        let got = p.take();
        assert_eq!(got, [vec![1.0; 6], vec![2.0; 10]].concat());
        assert!(p.is_empty());
        // one push larger than the whole buffer
        p.push(&(0..100).map(|i| i as f32).collect::<Vec<_>>());
        assert_eq!(p.take(), (84..100).map(|i| i as f32).collect::<Vec<_>>());
        p.push(&[1.0]);
        p.clear();
        assert!(p.take().is_empty());
        assert_eq!(PreRoll::default().cap, 7200);
    }

    /// Feeds levels at 60 Hz from the release on; returns when the tail ended (s after release).
    fn tail_end(mut t: ReleaseTail, level_at: impl Fn(f64) -> f32) -> f64 {
        t.release(100.0);
        for i in 0..=120 {
            let after = i as f64 / 60.0;
            if t.done(100.0 + after, level_at(after)) {
                return after;
            }
        }
        panic!("the tail never ended");
    }

    fn after_speech(floor: f32) -> ReleaseTail {
        let mut t = ReleaseTail::new();
        for i in 0..300 {
            // a second of room noise, then speech
            t.observe(if i < 60 { floor } else { 0.08 }, 1.0 / 60.0);
        }
        t
    }

    #[test]
    fn already_quiet_ends_quickly() {
        let end = tail_end(after_speech(0.001), |_| 0.001);
        assert!((TAIL_QUIET..TAIL_QUIET + 0.04).contains(&end), "{end}");
    }

    #[test]
    fn waits_for_the_word_to_finish() {
        // still speaking for 0.3 s after the key came up
        let end = tail_end(after_speech(0.001), |t| if t < 0.3 { 0.08 } else { 0.001 });
        assert!((0.3 + TAIL_QUIET - 0.02..0.3 + TAIL_QUIET + 0.04).contains(&end), "{end}");
    }

    #[test]
    fn never_longer_than_the_maximum() {
        let end = tail_end(after_speech(0.001), |_| 0.08);
        assert!((TAIL_MAX - 0.02..TAIL_MAX + 0.02).contains(&end), "{end}");
    }

    #[test]
    fn quiet_is_relative_to_the_room() {
        // a noisy room (floor 0.02): 0.03 between words is quiet there, though it would be speech in a silent one
        let end = tail_end(after_speech(0.02), |_| 0.03);
        assert!(end < 0.2, "{end}");
        let end = tail_end(after_speech(0.001), |_| 0.03);
        assert!(end > 0.5, "{end}");
    }

    #[test]
    fn not_done_before_release_and_floor_recovers() {
        let mut t = ReleaseTail::new();
        assert!(!t.done(5.0, 0.0));
        assert!(!t.is_released());
        assert_eq!(t.floor(), None);
        // a dropout pulls the floor down (never to zero), then steady noise replaces it once it is old
        t.observe(0.0, 0.1);
        assert_eq!(t.floor(), Some(1e-4));
        for _ in 0..660 {
            t.observe(0.01, 1.0 / 60.0);
        }
        assert_eq!(t.floor(), Some(0.01));
        // and long speech without a gap does not raise it within the window
        let mut t = after_speech(0.001);
        for _ in 0..200 {
            t.observe(0.08, 1.0 / 60.0);
        }
        assert_eq!(t.floor(), Some(0.001));
    }
}
