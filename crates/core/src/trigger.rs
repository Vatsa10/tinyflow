//! What the hotkey does, as a state machine without any platform code: key events and the time go in, the action to
//! take comes out.
//!
//! Hold mode: hold the key to record, release to insert. A short tap followed at once by a second press locks
//! recording on (hands-free) until the key is pressed again; a single short tap alone is discarded. Toggle mode:
//! press to start, press again to insert. In both, Esc cancels, and so does pressing another key right after the
//! hotkey went down (the key was being used as an ordinary modifier, as in ⌥E).

use crate::config::Mode;

/// A hold shorter than this is a tap (s).
pub const TAP_MAX: f64 = 0.30;
/// The second press of a double tap must come within this after the first release (s).
pub const DOUBLE_TAP_GAP: f64 = 0.40;
/// Another key this soon after the hotkey went down means the hotkey is a modifier this time (s).
pub const CHORD_WINDOW: f64 = 0.60;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Idle,
    /// The key is down and recording runs.
    Holding { since: f64 },
    /// Released after a short tap; recording still runs while a second press may come.
    TapWait { released: f64 },
    /// Recording until the next press.
    Locked { since: f64, key_down: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    /// Begin recording.
    Start,
    /// Stop recording and insert the text.
    Finish,
    /// Stop recording and throw it away.
    Cancel,
}

#[derive(Debug, Clone)]
pub struct Trigger {
    mode: Mode,
    phase: Phase,
}

impl Trigger {
    pub fn new(mode: Mode) -> Trigger {
        Trigger { mode, phase: Phase::Idle }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn is_recording(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// Recording stays on without the key held.
    /// The key is held down right now (as far as the events seen say).
    pub fn is_holding(&self) -> bool {
        matches!(self.phase, Phase::Holding { .. })
    }

    pub fn is_locked(&self) -> bool {
        matches!(self.phase, Phase::Locked { .. })
    }

    /// The hotkey went down. `now` is a monotonic time in seconds.
    pub fn key_down(&mut self, now: f64) -> Action {
        match (self.phase, self.mode) {
            (Phase::Idle, Mode::Hold) => {
                self.phase = Phase::Holding { since: now };
                Action::Start
            }
            (Phase::Idle, Mode::Toggle) => {
                self.phase = Phase::Locked { since: now, key_down: true };
                Action::Start
            }
            (Phase::TapWait { released }, _) => {
                if now - released <= DOUBLE_TAP_GAP {
                    self.phase = Phase::Locked { since: now, key_down: true };
                    Action::None
                } else {
                    // the tap had expired without a tick noticing: this press starts over
                    self.phase = Phase::Holding { since: now };
                    Action::None
                }
            }
            (Phase::Locked { key_down: false, .. }, _) => {
                self.phase = Phase::Idle;
                Action::Finish
            }
            // a repeated down without an up in between (events can be lost while a tap is disabled)
            (Phase::Holding { .. } | Phase::Locked { key_down: true, .. }, _) => Action::None,
        }
    }

    pub fn key_up(&mut self, now: f64) -> Action {
        match self.phase {
            Phase::Holding { since } => {
                if now - since < TAP_MAX {
                    self.phase = Phase::TapWait { released: now };
                    Action::None
                } else {
                    self.phase = Phase::Idle;
                    Action::Finish
                }
            }
            Phase::Locked { since, key_down: true } => {
                self.phase = Phase::Locked { since, key_down: false };
                Action::None
            }
            _ => Action::None,
        }
    }

    /// Another key went down.
    pub fn other_key(&mut self, now: f64) -> Action {
        let chord = match self.phase {
            Phase::Holding { since } => now - since < CHORD_WINDOW,
            Phase::Locked { since, key_down: true } => now - since < CHORD_WINDOW,
            _ => false,
        };
        if chord {
            self.phase = Phase::Idle;
            Action::Cancel
        } else {
            Action::None
        }
    }

    /// Esc went down. Returns `Cancel` when a recording was running (the caller then swallows the key).
    pub fn escape(&mut self) -> Action {
        if self.phase == Phase::Idle {
            return Action::None;
        }
        self.phase = Phase::Idle;
        Action::Cancel
    }

    /// Call regularly while recording: a single short tap that no second press followed is discarded.
    pub fn tick(&mut self, now: f64) -> Action {
        match self.phase {
            Phase::TapWait { released } if now - released > DOUBLE_TAP_GAP => {
                self.phase = Phase::Idle;
                Action::Cancel
            }
            _ => Action::None,
        }
    }

    /// The recording ended some other way (an error, the length limit).
    pub fn reset(&mut self) {
        self.phase = Phase::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::*;

    #[test]
    fn hold_to_talk() {
        let mut t = Trigger::new(Mode::Hold);
        assert_eq!(t.key_down(10.0), Start);
        assert!(t.is_recording() && !t.is_locked());
        assert_eq!(t.tick(10.5), None);
        assert_eq!(t.other_key(11.0), None, "typing during a long hold does not cancel");
        assert_eq!(t.key_up(12.0), Finish);
        assert!(!t.is_recording());
        assert_eq!(t.key_up(12.1), None);
    }

    #[test]
    fn single_tap_is_discarded() {
        let mut t = Trigger::new(Mode::Hold);
        assert_eq!(t.key_down(1.0), Start);
        assert_eq!(t.key_up(1.1), None);
        assert!(t.is_recording());
        assert_eq!(t.tick(1.3), None);
        assert_eq!(t.tick(1.1 + DOUBLE_TAP_GAP + 0.01), Cancel);
        assert!(!t.is_recording());
        assert_eq!(t.tick(3.0), None);
    }

    #[test]
    fn double_tap_locks_until_next_press() {
        let mut t = Trigger::new(Mode::Hold);
        assert_eq!(t.key_down(1.0), Start);
        assert_eq!(t.key_up(1.1), None);
        assert_eq!(t.key_down(1.3), None);
        assert!(t.is_locked());
        assert_eq!(t.key_up(1.4), None);
        assert_eq!(t.tick(5.0), None, "stays on hands-free");
        assert_eq!(t.other_key(6.0), None);
        assert_eq!(t.key_down(30.0), Finish);
        assert_eq!(t.key_up(30.1), None);
        assert!(!t.is_recording());
    }

    #[test]
    fn modifier_use_cancels_quietly() {
        let mut t = Trigger::new(Mode::Hold);
        assert_eq!(t.key_down(1.0), Start);
        assert_eq!(t.other_key(1.15), Cancel, "the key was a modifier for another key");
        assert_eq!(t.key_up(1.3), None);
        assert!(!t.is_recording());
        let mut t = Trigger::new(Mode::Toggle);
        assert_eq!(t.key_down(1.0), Start);
        assert_eq!(t.other_key(1.2), Cancel);
        assert_eq!(t.key_up(1.3), None);
    }

    #[test]
    fn toggle() {
        let mut t = Trigger::new(Mode::Toggle);
        assert_eq!(t.key_down(1.0), Start);
        assert_eq!(t.key_down(1.05), None, "a repeated down is ignored");
        assert_eq!(t.key_up(1.1), None);
        assert!(t.is_locked());
        assert_eq!(t.other_key(1.2), None, "the key is up: typing is just typing");
        assert_eq!(t.tick(100.0), None);
        assert_eq!(t.key_down(9.0), Finish);
        assert_eq!(t.key_up(9.1), None);
        assert_eq!(t.key_down(10.0), Start);
    }

    #[test]
    fn escape_cancels_only_while_recording() {
        let mut t = Trigger::new(Mode::Hold);
        assert_eq!(t.escape(), None);
        t.key_down(1.0);
        assert_eq!(t.escape(), Cancel);
        assert_eq!(t.key_up(2.0), None);
        t.key_down(3.0);
        t.key_up(3.1);
        t.key_down(3.2);
        assert_eq!(t.escape(), Cancel);
    }

    #[test]
    fn reset_and_expired_tap() {
        let mut t = Trigger::new(Mode::Hold);
        t.key_down(1.0);
        t.reset();
        assert_eq!(t.key_up(5.0), None);
        // a second press long after a tap, with no tick in between, is a fresh hold of the same recording
        t.key_down(10.0);
        t.key_up(10.1);
        assert_eq!(t.key_down(12.0), None);
        assert_eq!(t.key_up(13.0), Finish);
    }
}
