//! The dictation shortcut: a modifier key by itself (Right Option, Fn, ...) or any key with modifiers (⌃⌥Space,
//! F5, ...), how it is written in the settings, how a new one is recorded from the keyboard, and which key to
//! press for ⌘V on the keyboard layout in use.
//!
//! Key codes are macOS virtual key codes, which name positions on the keyboard, not letters: "v" below is the key
//! where V sits on a US keyboard.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A modifier key that can be the shortcut on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModKey {
    RightOption,
    RightCommand,
    RightControl,
    RightShift,
    LeftOption,
    LeftCommand,
    LeftControl,
    LeftShift,
    Fn,
}

impl ModKey {
    pub const ALL: [ModKey; 9] = [
        ModKey::RightOption,
        ModKey::RightCommand,
        ModKey::RightControl,
        ModKey::RightShift,
        ModKey::LeftOption,
        ModKey::LeftCommand,
        ModKey::LeftControl,
        ModKey::LeftShift,
        ModKey::Fn,
    ];

    fn name(self) -> &'static str {
        match self {
            ModKey::RightOption => "right_option",
            ModKey::RightCommand => "right_command",
            ModKey::RightControl => "right_control",
            ModKey::RightShift => "right_shift",
            ModKey::LeftOption => "left_option",
            ModKey::LeftCommand => "left_command",
            ModKey::LeftControl => "left_control",
            ModKey::LeftShift => "left_shift",
            ModKey::Fn => "fn",
        }
    }

    /// The key code reported with this key's flags-changed event.
    pub fn keycode(self) -> u16 {
        match self {
            ModKey::RightOption => 61,
            ModKey::RightCommand => 54,
            ModKey::RightControl => 62,
            ModKey::RightShift => 60,
            ModKey::LeftOption => 58,
            ModKey::LeftCommand => 55,
            ModKey::LeftControl => 59,
            ModKey::LeftShift => 56,
            ModKey::Fn => 63,
        }
    }

    /// The bit of the event flags that is set while this very key is down: the device-dependent bits tell left from
    /// right (`NX_DEVICE*KEYMASK`), Fn has its own (`NX_SECONDARYFNMASK`).
    pub fn flag_mask(self) -> u64 {
        match self {
            ModKey::RightOption => 0x40,
            ModKey::RightCommand => 0x10,
            ModKey::RightControl => 0x2000,
            ModKey::RightShift => 0x04,
            ModKey::LeftOption => 0x20,
            ModKey::LeftCommand => 0x08,
            ModKey::LeftControl => 0x01,
            ModKey::LeftShift => 0x02,
            ModKey::Fn => 0x80_0000,
        }
    }

    /// Whether an event with these flags allows for this key being held: false only when neither it nor its twin on
    /// the other side is down.
    pub fn may_be_held(self, flags: u64) -> bool {
        let either_side = match self {
            ModKey::RightOption | ModKey::LeftOption => FLAG_OPTION,
            ModKey::RightCommand | ModKey::LeftCommand => FLAG_COMMAND,
            ModKey::RightControl | ModKey::LeftControl => FLAG_CONTROL,
            ModKey::RightShift | ModKey::LeftShift => FLAG_SHIFT,
            ModKey::Fn => 0,
        };
        flags & (self.flag_mask() | either_side) != 0
    }

    fn label(self) -> &'static str {
        match self {
            ModKey::RightOption => "Right Option (⌥)",
            ModKey::RightCommand => "Right Command (⌘)",
            ModKey::RightControl => "Right Control (⌃)",
            ModKey::RightShift => "Right Shift (⇧)",
            ModKey::LeftOption => "Left Option (⌥)",
            ModKey::LeftCommand => "Left Command (⌘)",
            ModKey::LeftControl => "Left Control (⌃)",
            ModKey::LeftShift => "Left Shift (⇧)",
            ModKey::Fn => "Fn / Globe (🌐)",
        }
    }

    fn short(self) -> &'static str {
        match self {
            ModKey::RightOption => "Right ⌥",
            ModKey::RightCommand => "Right ⌘",
            ModKey::RightControl => "Right ⌃",
            ModKey::RightShift => "Right ⇧",
            ModKey::LeftOption => "Left ⌥",
            ModKey::LeftCommand => "Left ⌘",
            ModKey::LeftControl => "Left ⌃",
            ModKey::LeftShift => "Left ⇧",
            ModKey::Fn => "Fn",
        }
    }
}

/// The modifiers held with a key (either side).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub control: bool,
    pub option: bool,
    pub shift: bool,
    pub command: bool,
}

const FLAG_SHIFT: u64 = 0x0002_0000;
const FLAG_CONTROL: u64 = 0x0004_0000;
const FLAG_OPTION: u64 = 0x0008_0000;
const FLAG_COMMAND: u64 = 0x0010_0000;

impl Mods {
    /// From an event's flags; Caps Lock, Fn and the keypad bit do not count.
    pub fn from_flags(flags: u64) -> Mods {
        Mods { control: flags & FLAG_CONTROL != 0, option: flags & FLAG_OPTION != 0, shift: flags & FLAG_SHIFT != 0, command: flags & FLAG_COMMAND != 0 }
    }

    pub fn is_empty(self) -> bool {
        self == Mods::default()
    }

    fn symbols(self) -> String {
        let mut s = String::new();
        for (on, c) in [(self.control, '⌃'), (self.option, '⌥'), (self.shift, '⇧'), (self.command, '⌘')] {
            if on {
                s.push(c);
            }
        }
        s
    }
}

/// Key names as written in the settings, with their key codes and how the menu shows them.
const KEYS: &[(&str, u16, &str)] = &[
    ("a", 0, "A"), ("s", 1, "S"), ("d", 2, "D"), ("f", 3, "F"), ("h", 4, "H"), ("g", 5, "G"), ("z", 6, "Z"), ("x", 7, "X"), ("c", 8, "C"), ("v", 9, "V"),
    ("b", 11, "B"), ("q", 12, "Q"), ("w", 13, "W"), ("e", 14, "E"), ("r", 15, "R"), ("y", 16, "Y"), ("t", 17, "T"),
    ("1", 18, "1"), ("2", 19, "2"), ("3", 20, "3"), ("4", 21, "4"), ("6", 22, "6"), ("5", 23, "5"), ("=", 24, "="), ("9", 25, "9"), ("7", 26, "7"), ("-", 27, "-"),
    ("8", 28, "8"), ("0", 29, "0"), ("]", 30, "]"), ("o", 31, "O"), ("u", 32, "U"), ("[", 33, "["), ("i", 34, "I"), ("p", 35, "P"), ("return", 36, "Return"),
    ("l", 37, "L"), ("j", 38, "J"), ("'", 39, "'"), ("k", 40, "K"), (";", 41, ";"), ("\\", 42, "\\"), (",", 43, ","), ("/", 44, "/"), ("n", 45, "N"), ("m", 46, "M"),
    (".", 47, "."), ("tab", 48, "Tab"), ("space", 49, "Space"), ("`", 50, "`"), ("delete", 51, "Delete"), ("escape", 53, "Esc"),
    ("f1", 122, "F1"), ("f2", 120, "F2"), ("f3", 99, "F3"), ("f4", 118, "F4"), ("f5", 96, "F5"), ("f6", 97, "F6"), ("f7", 98, "F7"), ("f8", 100, "F8"),
    ("f9", 101, "F9"), ("f10", 109, "F10"), ("f11", 103, "F11"), ("f12", 111, "F12"), ("f13", 105, "F13"), ("f14", 107, "F14"), ("f15", 113, "F15"),
    ("f16", 106, "F16"), ("f17", 64, "F17"), ("f18", 79, "F18"), ("f19", 80, "F19"), ("f20", 90, "F20"),
    ("home", 115, "Home"), ("end", 119, "End"), ("pageup", 116, "Page Up"), ("pagedown", 121, "Page Down"), ("forwarddelete", 117, "Forward Delete"),
    ("left", 123, "←"), ("right", 124, "→"), ("down", 125, "↓"), ("up", 126, "↑"),
];

pub const KEY_ESCAPE: u16 = 53;
/// Where V is on a US keyboard.
pub const KEY_V_QWERTY: u16 = 9;

fn is_function_key(keycode: u16) -> bool {
    KEYS.iter().any(|(n, k, _)| *k == keycode && n.starts_with('f') && n.len() > 1 && n[1..].chars().all(|c| c.is_ascii_digit()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hotkey {
    /// A modifier key pressed by itself.
    Modifier(ModKey),
    /// A key, with exactly these modifiers held.
    Key { keycode: u16, mods: Mods },
}

impl Default for Hotkey {
    fn default() -> Hotkey {
        Hotkey::Modifier(ModKey::RightOption)
    }
}

impl Hotkey {
    /// The choices the menu offers directly; anything else is recorded from the keyboard.
    pub const PRESETS: [Hotkey; 5] =
        [Hotkey::Modifier(ModKey::RightOption), Hotkey::Modifier(ModKey::RightCommand), Hotkey::Modifier(ModKey::RightControl), Hotkey::Modifier(ModKey::RightShift), Hotkey::Modifier(ModKey::Fn)];

    /// For the menu: "Right Option (⌥)", "⌃⌥Space".
    pub fn label(self) -> String {
        match self {
            Hotkey::Modifier(m) => m.label().to_string(),
            Hotkey::Key { .. } => self.short(),
        }
    }

    /// For a sentence: "Right ⌥", "⌃⌥Space".
    pub fn short(self) -> String {
        match self {
            Hotkey::Modifier(m) => m.short().to_string(),
            Hotkey::Key { keycode, mods } => {
                let key = KEYS.iter().find(|(_, k, _)| *k == keycode).map_or_else(|| format!("Key {keycode}"), |(_, _, shown)| shown.to_string());
                format!("{}{key}", mods.symbols())
            }
        }
    }

    /// Whether this can be the dictation shortcut, and if not, why (in words for the user).
    pub fn validate(self) -> Result<Hotkey, String> {
        match self {
            Hotkey::Modifier(_) => Ok(self),
            Hotkey::Key { keycode: KEY_ESCAPE, .. } => Err("Esc cancels a dictation, so it cannot start one".into()),
            // a key that types something needs ⌃, ⌥ or ⌘ with it, or it could no longer be typed
            Hotkey::Key { keycode, mods } if !(mods.control || mods.option || mods.command) && !is_function_key(keycode) => Err("Add ⌃, ⌥ or ⌘ to that key, or use a function key".into()),
            Hotkey::Key { .. } => Ok(self),
        }
    }

    /// As written in config.json: `right_option`, `fn`, `ctrl+option+space`, `f5`, `cmd+shift+key10`.
    pub fn to_config(self) -> String {
        match self {
            Hotkey::Modifier(m) => m.name().to_string(),
            Hotkey::Key { keycode, mods } => {
                let mut parts: Vec<String> = Vec::new();
                for (on, n) in [(mods.control, "ctrl"), (mods.option, "option"), (mods.shift, "shift"), (mods.command, "cmd")] {
                    if on {
                        parts.push(n.into());
                    }
                }
                parts.push(KEYS.iter().find(|(_, k, _)| *k == keycode).map_or_else(|| format!("key{keycode}"), |(n, _, _)| n.to_string()));
                parts.join("+")
            }
        }
    }

    pub fn parse(s: &str) -> Result<Hotkey, String> {
        let s = s.trim().to_lowercase();
        if let Some(m) = ModKey::ALL.iter().find(|m| m.name() == s) {
            return Ok(Hotkey::Modifier(*m));
        }
        // "+" separates the parts; a trailing "+" is the plus key itself, which shares a key with "="
        let mut parts: Vec<&str> = s.split('+').map(str::trim).collect();
        if parts.len() >= 2 && parts[parts.len() - 1].is_empty() && parts[parts.len() - 2].is_empty() {
            parts.truncate(parts.len() - 2);
            parts.push("=");
        }
        let Some((key, modifiers)) = parts.split_last() else { return Err("empty shortcut".into()) };
        let mut mods = Mods::default();
        for m in modifiers {
            match *m {
                "ctrl" | "control" => mods.control = true,
                "option" | "opt" | "alt" => mods.option = true,
                "shift" => mods.shift = true,
                "cmd" | "command" => mods.command = true,
                other => return Err(format!("unknown modifier \"{other}\" in shortcut \"{s}\"")),
            }
        }
        let keycode = match KEYS.iter().find(|(n, _, _)| n == key) {
            Some((_, k, _)) => *k,
            None => key.strip_prefix("key").and_then(|n| n.parse::<u16>().ok()).filter(|k| *k < 128).ok_or_else(|| format!("unknown key \"{key}\" in shortcut \"{s}\""))?,
        };
        Hotkey::Key { keycode, mods }.validate()
    }
}

impl Serialize for Hotkey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_config())
    }
}

impl<'de> Deserialize<'de> for Hotkey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Hotkey, D::Error> {
        let s = String::deserialize(d)?;
        Hotkey::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// What recording a new shortcut from the keyboard came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Captured {
    /// Keep listening.
    Pending,
    Done(Hotkey),
    /// The key cannot be a shortcut; say why and keep listening.
    Rejected(String),
    /// Esc: leave the shortcut as it was.
    Cancelled,
}

/// Records a new shortcut: the next key pressed (with whatever modifiers are held), or a modifier key pressed and
/// released by itself.
#[derive(Debug, Clone, Default)]
pub struct Capture {
    /// The modifier that went down with nothing else since.
    lone: Option<ModKey>,
}

impl Capture {
    pub fn new() -> Capture {
        Capture::default()
    }

    /// A key went down.
    pub fn key_down(&mut self, keycode: u16, flags: u64) -> Captured {
        self.lone = None;
        let mods = Mods::from_flags(flags);
        if keycode == KEY_ESCAPE && mods.is_empty() {
            return Captured::Cancelled;
        }
        match (Hotkey::Key { keycode, mods }).validate() {
            Ok(h) => Captured::Done(h),
            Err(e) => Captured::Rejected(e),
        }
    }

    /// The modifier flags changed; `keycode` is the modifier key that moved.
    pub fn flags_changed(&mut self, keycode: u16, flags: u64) -> Captured {
        let Some(m) = ModKey::ALL.iter().copied().find(|m| m.keycode() == keycode) else {
            self.lone = None;
            return Captured::Pending;
        };
        let down = flags & m.flag_mask() != 0;
        // only when it is the one modifier held: ⌃ then ⌥ is on its way to a combination
        let others = ModKey::ALL.iter().any(|o| *o != m && flags & o.flag_mask() != 0);
        match (down, self.lone) {
            (true, _) => {
                self.lone = (!others).then_some(m);
                Captured::Pending
            }
            (false, Some(l)) if l == m && !others => {
                self.lone = None;
                Captured::Done(Hotkey::Modifier(m))
            }
            _ => {
                self.lone = None;
                Captured::Pending
            }
        }
    }
}

/// The key to press with ⌘ to paste on the keyboard layout in use. `translate(keycode, command)` says which
/// character a key produces, with or without ⌘ held; None when the layout cannot be read.
///
/// ⌘V is defined by the character, not the position. Layouts answer for the ⌘ layer themselves: "Dvorak - QWERTY ⌘"
/// keeps V in its US place there, plain Dvorak has it where "." is on a US keyboard, and layouts without Latin
/// letters (Russian, Greek) answer with Latin ones while ⌘ is held. So the ⌘ layer is asked first, then the plain
/// one; if neither has a "v" the US position is used.
pub fn paste_key(translate: impl Fn(u16, bool) -> Option<char>) -> u16 {
    for command in [true, false] {
        let is_v = |k: u16| translate(k, command).is_some_and(|c| c.eq_ignore_ascii_case(&'v'));
        if is_v(KEY_V_QWERTY) {
            return KEY_V_QWERTY;
        }
        if let Some(k) = (0..128u16).find(|k| is_v(*k)) {
            return k;
        }
    }
    KEY_V_QWERTY
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_tell_when_a_modifier_cannot_be_held() {
        let k = ModKey::RightOption;
        assert!(k.may_be_held(FLAG_OPTION | 0x40));
        assert!(k.may_be_held(FLAG_OPTION), "no side given: it may be this one");
        assert!(!k.may_be_held(0x100));
        assert!(!k.may_be_held(FLAG_SHIFT | 0x02));
        assert!(ModKey::Fn.may_be_held(0x80_0000) && !ModKey::Fn.may_be_held(FLAG_OPTION));
    }

    const CMD: u64 = FLAG_COMMAND;
    const CTRL: u64 = FLAG_CONTROL;
    const OPT: u64 = FLAG_OPTION;

    #[test]
    fn config_round_trip() {
        for h in [
            Hotkey::default(),
            Hotkey::Modifier(ModKey::Fn),
            Hotkey::Modifier(ModKey::LeftControl),
            Hotkey::Key { keycode: 49, mods: Mods { control: true, option: true, ..Mods::default() } },
            Hotkey::Key { keycode: 96, mods: Mods::default() },
            Hotkey::Key { keycode: 10, mods: Mods { command: true, shift: true, ..Mods::default() } },
            Hotkey::Key { keycode: 24, mods: Mods { command: true, ..Mods::default() } },
        ] {
            assert_eq!(Hotkey::parse(&h.to_config()), Ok(h), "{}", h.to_config());
        }
        assert_eq!(Hotkey::default().to_config(), "right_option");
        assert_eq!(Hotkey::parse(" Ctrl + Alt + Space ").unwrap().to_config(), "ctrl+option+space");
        assert_eq!(Hotkey::parse("f5").unwrap().short(), "F5");
        assert_eq!(Hotkey::parse("cmd+shift+d").unwrap().short(), "⇧⌘D");
        assert_eq!(Hotkey::parse("cmd++").unwrap().to_config(), "cmd+=");
        assert_eq!(Hotkey::parse("control+option+command+key10").unwrap().short(), "⌃⌥⌘Key 10");
        assert_eq!(Hotkey::parse("RIGHT_COMMAND").unwrap().label(), "Right Command (⌘)");
    }

    #[test]
    fn rejects_what_cannot_be_a_shortcut() {
        assert!(Hotkey::parse("d").unwrap_err().contains("function key"), "a bare letter could no longer be typed");
        assert!(Hotkey::parse("shift+d").is_err(), "nor a capital");
        assert!(Hotkey::parse("space").is_err());
        assert!(Hotkey::parse("escape").unwrap_err().contains("cancels"));
        assert!(Hotkey::parse("ctrl+escape").is_err());
        assert!(Hotkey::parse("hyper+d").unwrap_err().contains("hyper"));
        assert!(Hotkey::parse("ctrl+nokey").unwrap_err().contains("nokey"));
        assert!(Hotkey::parse("ctrl+key999").is_err());
        assert!(Hotkey::parse("").is_err());
    }

    #[test]
    fn serde_uses_the_same_strings() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct C {
            hotkey: Hotkey,
        }
        let c: C = serde_json::from_str(r#"{"hotkey":"ctrl+option+space"}"#).unwrap();
        assert_eq!(c.hotkey, Hotkey::Key { keycode: 49, mods: Mods { control: true, option: true, ..Mods::default() } });
        assert_eq!(serde_json::to_string(&c).unwrap(), r#"{"hotkey":"ctrl+option+space"}"#);
        assert!(serde_json::from_str::<C>(r#"{"hotkey":"d"}"#).is_err());
    }

    #[test]
    fn keys_and_modifiers_are_distinct() {
        for (i, a) in ModKey::ALL.iter().enumerate() {
            for b in &ModKey::ALL[..i] {
                assert_ne!(a.keycode(), b.keycode());
                assert_ne!(a.flag_mask(), b.flag_mask());
                assert_ne!(a.name(), b.name());
            }
        }
        for (i, a) in KEYS.iter().enumerate() {
            for b in &KEYS[..i] {
                assert_ne!(a.0, b.0);
                assert_ne!(a.1, b.1, "{} and {}", a.0, b.0);
            }
            assert!(ModKey::ALL.iter().all(|m| m.keycode() != a.1));
        }
    }

    #[test]
    fn mods_from_flags_ignore_caps_lock_and_fn() {
        let caps_fn_keypad = 0x0001_0000 | 0x0080_0000 | 0x0020_0000;
        assert!(Mods::from_flags(caps_fn_keypad | 0x100).is_empty());
        assert_eq!(Mods::from_flags(CTRL | OPT | caps_fn_keypad), Mods { control: true, option: true, ..Mods::default() });
    }

    #[test]
    fn capture_a_combination() {
        let mut c = Capture::new();
        // ⌃ down, ⌥ down, Space
        assert_eq!(c.flags_changed(59, CTRL | 0x01), Captured::Pending);
        assert_eq!(c.flags_changed(58, CTRL | OPT | 0x21), Captured::Pending);
        assert_eq!(c.key_down(49, CTRL | OPT | 0x21), Captured::Done(Hotkey::parse("ctrl+option+space").unwrap()));
        // releasing the modifiers afterwards records nothing more
        assert_eq!(c.flags_changed(58, CTRL | 0x01), Captured::Pending);
        assert_eq!(c.flags_changed(59, 0), Captured::Pending);
    }

    #[test]
    fn capture_a_lone_modifier() {
        let mut c = Capture::new();
        assert_eq!(c.flags_changed(61, OPT | 0x40), Captured::Pending);
        assert_eq!(c.flags_changed(61, 0), Captured::Done(Hotkey::Modifier(ModKey::RightOption)));
        // left and right are told apart
        assert_eq!(c.flags_changed(55, CMD | 0x08), Captured::Pending);
        assert_eq!(c.flags_changed(55, 0), Captured::Done(Hotkey::Modifier(ModKey::LeftCommand)));
        // two modifiers pressed together are not a lone one
        assert_eq!(c.flags_changed(59, CTRL | 0x01), Captured::Pending);
        assert_eq!(c.flags_changed(58, CTRL | OPT | 0x21), Captured::Pending);
        assert_eq!(c.flags_changed(58, CTRL | 0x01), Captured::Pending);
        assert_eq!(c.flags_changed(59, 0), Captured::Pending);
        // Caps Lock (key 57) is not a shortcut
        assert_eq!(c.flags_changed(57, 0x0001_0000), Captured::Pending);
    }

    #[test]
    fn capture_rejects_and_cancels() {
        let mut c = Capture::new();
        assert!(matches!(c.key_down(2, 0), Captured::Rejected(_)), "a bare D");
        assert_eq!(c.key_down(96, 0), Captured::Done(Hotkey::parse("f5").unwrap()));
        assert_eq!(c.key_down(KEY_ESCAPE, 0), Captured::Cancelled);
        assert!(matches!(c.key_down(KEY_ESCAPE, CMD), Captured::Rejected(_)));
    }

    /// A layout as (key code, plain character, character with ⌘).
    fn layout(keys: &[(u16, char, char)]) -> impl Fn(u16, bool) -> Option<char> + '_ {
        move |k, cmd| keys.iter().find(|(c, _, _)| *c == k).map(|(_, plain, with_cmd)| if cmd { *with_cmd } else { *plain })
    }

    #[test]
    fn paste_key_follows_the_layout() {
        // US: V where it always is
        assert_eq!(paste_key(layout(&[(9, 'v', 'v'), (47, '.', '.')])), 9);
        // Dvorak: the key at the US "." position types v, also with ⌘; the US V position types k
        assert_eq!(paste_key(layout(&[(9, 'k', 'k'), (47, 'v', 'v')])), 47);
        // Dvorak - QWERTY ⌘: Dvorak when typing, US while ⌘ is held
        assert_eq!(paste_key(layout(&[(9, 'k', 'v'), (47, 'v', '.')])), 9);
        // Russian: no v when typing, Latin letters while ⌘ is held
        assert_eq!(paste_key(layout(&[(9, 'м', 'v'), (47, 'ю', '.')])), 9);
        // AZERTY keeps V in place; upper case counts too
        assert_eq!(paste_key(layout(&[(9, 'V', 'V')])), 9);
        // a layout with a v only in its plain layer
        assert_eq!(paste_key(layout(&[(9, 'x', 'x'), (30, 'v', 'x')])), 30);
        // nothing readable: the US position
        assert_eq!(paste_key(|_, _| None), 9);
        assert_eq!(paste_key(layout(&[(9, 'x', 'y')])), 9);
    }
}
