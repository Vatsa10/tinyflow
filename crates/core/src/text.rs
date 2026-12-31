//! From recognized words to the text that gets typed: joining, filler removal, spoken line breaks, the user's
//! replacements, and how the text ends.

use serde::{Deserialize, Serialize};
use tinyasr::Word;

/// What to do when the recognizer ends the text with "..." (it does when the audio stops mid-thought, which a
/// released push-to-talk key often looks like).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Ellipsis {
    Keep,
    /// Drop it: the next dictation continues the sentence.
    #[default]
    Strip,
    Period,
}

#[derive(Debug, Clone, Default)]
pub struct TextOptions {
    pub remove_fillers: bool,
    pub voice_commands: bool,
    /// English numbers, money and times in one written form ([`crate::numbers`]).
    pub format_numbers: bool,
    /// (spoken phrase, replacement); matched case-insensitively on word boundaries.
    pub replacements: Vec<(String, String)>,
    pub trailing_space: bool,
    pub ellipsis: Ellipsis,
}

/// Words to plain text: a space before each word unless it joins the one before (Chinese characters, Khmer
/// syllables) or is a line / paragraph break (tinypar writes those as "\n" / "\n\n" words).
pub fn assemble(words: &[Word]) -> String {
    let mut out = String::new();
    for w in words {
        if !w.text.is_empty() && w.text.chars().all(|c| c == '\n') {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push_str(&w.text);
            continue;
        }
        if !w.join && !out.is_empty() && !out.ends_with('\n') {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out
}

/// The whole clean-up, in order. `lang` is the model code the text was recognized in.
pub fn postprocess(raw: &str, lang: &str, o: &TextOptions) -> String {
    let english = crate::catalog::base(lang).eq_ignore_ascii_case("en");
    let mut t = raw.trim().to_string();
    if english && (o.remove_fillers || o.voice_commands) {
        t = rewrite_tokens(&t, o.remove_fillers, o.voice_commands);
    }
    let each_line = |t: &str, f: fn(&str) -> String| t.split('\n').map(f).collect::<Vec<_>>().join("\n");
    if english && o.remove_fillers {
        t = each_line(&t, drop_repeats);
    }
    if english && o.format_numbers {
        t = each_line(&t, crate::numbers::format_line);
    }
    if english && o.remove_fillers {
        t = each_line(&t, drop_corrected);
    }
    if !o.replacements.is_empty() {
        t = replace_phrases(&t, &o.replacements);
    }
    t = end_text(&t, o.ellipsis);
    if o.trailing_space && !t.is_empty() && !t.ends_with('\n') {
        t.push(' ');
    }
    t
}

const FILLERS: &[&str] = &["um", "umm", "uh", "uhh", "uhm", "erm", "mhm"];

fn is_end(c: char) -> bool {
    matches!(c, '.' | '?' | '!')
}

/// Leading punctuation, the word itself, trailing punctuation.
pub(crate) fn split_token(t: &str) -> (&str, &str, &str) {
    let core_start = t.char_indices().find(|(_, c)| c.is_alphanumeric()).map_or(t.len(), |(i, _)| i);
    let core_end = t.char_indices().rev().find(|(_, c)| c.is_alphanumeric()).map_or(core_start, |(i, c)| i + c.len_utf8());
    (&t[..core_start], &t[core_start..core_end.max(core_start)], &t[core_end.max(core_start)..])
}

fn capitalize(t: &str) -> String {
    let Some((i, c)) = t.char_indices().find(|(_, c)| c.is_alphanumeric()) else { return t.to_string() };
    let mut s = String::with_capacity(t.len());
    s.push_str(&t[..i]);
    s.extend(c.to_uppercase());
    s.push_str(&t[i + c.len_utf8()..]);
    s
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Break(usize), // 1: line, 2: paragraph
}

/// English only: drops hesitation sounds and turns a spoken "new line" / "new paragraph" into a break. A command
/// counts only when it stands alone between sentence or clause marks ("...done. New paragraph. Next..."), so
/// "start a new line of products" stays text.
fn rewrite_tokens(text: &str, fillers: bool, commands: bool) -> String {
    let mut toks: Vec<Tok> = Vec::new();
    for (li, line) in text.split('\n').enumerate() {
        if li > 0 {
            match toks.last_mut() {
                Some(Tok::Break(n)) => *n += 1,
                _ => toks.push(Tok::Break(1)),
            }
        }
        toks.extend(line.split(' ').filter(|t| !t.is_empty()).map(|t| Tok::Word(t.to_string())));
    }

    let mut out: Vec<Tok> = Vec::new();
    let mut cap_next = false; // the next word starts a sentence because what was before it is gone
    let mut i = 0;
    while i < toks.len() {
        let Tok::Word(w) = &toks[i] else {
            out.push(toks[i].clone());
            cap_next = false;
            i += 1;
            continue;
        };
        let (_, core, trail) = split_token(w);
        let lower = core.to_lowercase();
        let starts_sentence = match out.last() {
            None | Some(Tok::Break(_)) => true,
            Some(Tok::Word(p)) => p.chars().last().is_some_and(is_end),
        };
        let after_mark = match out.last() {
            None | Some(Tok::Break(_)) => true,
            Some(Tok::Word(p)) => p.chars().last().is_some_and(|c| is_end(c) || matches!(c, ',' | ';' | ':')),
        };

        if commands && after_mark {
            // "new line" / "new paragraph" / "newline", ending the clause or the text
            let two = match (lower.as_str(), toks.get(i + 1)) {
                ("new", Some(Tok::Word(n))) if trail.is_empty() => {
                    let (lead2, core2, trail2) = split_token(n);
                    let kind = match core2.to_lowercase().as_str() {
                        "line" => 1,
                        "paragraph" => 2,
                        _ => 0,
                    };
                    (kind > 0 && lead2.is_empty()).then(|| (kind, trail2.to_string(), 2))
                }
                ("newline", _) => Some((1, trail.to_string(), 1)),
                _ => None,
            };
            if let Some((kind, trail2, used)) = two {
                let ends_clause = trail2.chars().all(|c| is_end(c) || c == ',') && (!trail2.is_empty() || i + used >= toks.len());
                if ends_clause {
                    if let Some(Tok::Word(p)) = out.last_mut() {
                        if p.ends_with([',', ';', ':']) {
                            p.pop();
                        }
                    }
                    match out.last_mut() {
                        Some(Tok::Break(n)) => *n = (*n).max(kind),
                        _ => out.push(Tok::Break(kind)),
                    }
                    cap_next = true;
                    i += used;
                    continue;
                }
            }
        }

        if fillers && FILLERS.contains(&lower.as_str()) {
            let ends = trail.chars().find(|c| is_end(*c));
            let dots = trail.contains("..") || trail.contains('…');
            match (ends, dots, out.last_mut()) {
                // "..., um." -> the sentence still ends
                (Some(e), false, Some(Tok::Word(p))) => {
                    while p.ends_with([',', ';', ':']) {
                        p.pop();
                    }
                    if !p.chars().last().is_some_and(is_end) {
                        p.push(e);
                    }
                }
                // "should, uh, go" -> "should go"
                (None, false, Some(Tok::Word(p))) if trail.starts_with(',') && p.ends_with(',') => {
                    p.pop();
                }
                _ => {}
            }
            cap_next = cap_next || starts_sentence;
            i += 1;
            continue;
        }

        out.push(Tok::Word(if cap_next { capitalize(w) } else { w.clone() }));
        cap_next = false;
        i += 1;
    }

    let mut s = String::new();
    for t in &out {
        match t {
            Tok::Break(n) => s.push_str(if *n >= 2 { "\n\n" } else { "\n" }),
            Tok::Word(w) => {
                if !s.is_empty() && !s.ends_with('\n') {
                    s.push(' ');
                }
                s.push_str(w);
            }
        }
    }
    s
}

/// Words that are said twice only by a slip. Not here: "had had", "that that", "is is", "very very".
const STUTTER: &[&str] = &["i", "the", "a", "an", "to", "and", "we", "you", "he", "she", "it", "they", "of", "for", "with", "my", "our", "but", "if", "this", "at"];

/// "I I want to go to the the store", "We should, we should probably leave" -> said once.
fn drop_repeats(line: &str) -> String {
    let toks: Vec<&str> = line.split(' ').filter(|t| !t.is_empty()).collect();
    let core = |t: &str| split_token(t).1.to_lowercase();
    let mut out: Vec<String> = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        let again = STUTTER.contains(&core(toks[i]).as_str()).then(|| (1..=4).rev().find(|&n| {
            // the second time the sentence goes on; "I know, I know." is meant
            i + 2 * n < toks.len()
                && (0..n).all(|k| core(toks[i + k]) == core(toks[i + n + k]) && split_token(toks[i + n + k]).2.is_empty())
                && (0..n - 1).all(|k| split_token(toks[i + k]).2.is_empty())
                && matches!(split_token(toks[i + n - 1]).2, "" | ",")
        })).flatten();
        match again {
            Some(n) => {
                // the first one's capital
                out.push(toks[i].trim_end_matches(',').to_string());
                out.extend(toks[i + n + 1..i + 2 * n].iter().map(|t| t.to_string()));
                i += 2 * n;
                // said three times
                while i + n < toks.len() && (0..n).all(|k| toks[i + k].to_lowercase() == toks[i + k - n].to_lowercase()) {
                    i += n;
                }
            }
            None => {
                out.push(toks[i].to_string());
                i += 1;
            }
        }
    }
    out.join(" ")
}

/// What a speaker says between a slip and the right word; true: also after a full stop.
const CORRECTIONS: &[(&[&str], bool)] = &[
    (&["no", "sorry"], true),
    (&["sorry"], true),
    (&["no", "wait"], true),
    (&["make", "that"], true),
    (&["no", "i", "mean"], false),
    (&["i", "mean"], false),
    (&["no", "actually"], false),
    (&["actually"], false),
    (&["no"], false),
];

/// The kind of thing a word names, for the few kinds where one can replace another with no doubt about how much of the
/// sentence is taken back.
fn kind(t: &str) -> Option<u8> {
    const DAYS: [&str; 9] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "today", "tomorrow"];
    let (_, core, _) = split_token(t);
    let w = core.to_lowercase();
    if core.starts_with(|c: char| c.is_ascii_digit()) || matches!(w.as_str(), "two" | "three" | "four" | "five" | "six" | "seven" | "eight" | "nine") {
        return Some(0);
    }
    if DAYS.contains(&w.as_str()) {
        return Some(1);
    }
    (crate::numbers::is_month(&w) && core.starts_with(char::is_uppercase)).then_some(2)
}

/// "at five, no sorry, six" -> "at six"; "on Monday, I mean, Tuesday" -> "on Tuesday". Anything less certain stays.
fn drop_corrected(line: &str) -> String {
    let mut toks: Vec<&str> = line.split(' ').filter(|t| !t.is_empty()).collect();
    let mut i = 0;
    while i < toks.len() {
        let Some(what) = kind(toks[i]) else {
            i += 1;
            continue;
        };
        let end = i + 1 + (split_token(toks[i]).2.is_empty() && toks.get(i + 1).is_some_and(|t| matches!(split_token(t).1, "AM" | "PM"))) as usize;
        let stop = split_token(toks[end - 1]).2;
        let right = CORRECTIONS.iter().find_map(|(said, after_stop)| {
            let at = end + said.len();
            let fits = said.iter().enumerate().all(|(k, w)| toks.get(end + k).is_some_and(|t| split_token(t).1.to_lowercase() == *w && matches!(split_token(t).2, "" | ",")));
            (fits && (matches!(stop, "" | ",") || stop == "." && *after_stop) && toks.get(at).and_then(|t| kind(t)) == Some(what)).then_some(at)
        });
        match right {
            Some(at) => drop(toks.drain(i..at)), // and look again: it may be corrected twice
            None => i += 1,
        }
    }
    toks.join(" ")
}

fn lower1(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Case-insensitive whole-phrase replacement; longer phrases win over shorter ones at the same place.
pub fn replace_phrases(text: &str, reps: &[(String, String)]) -> String {
    let mut needles: Vec<(Vec<char>, &str)> = reps
        .iter()
        .map(|(from, to)| (from.trim().chars().map(lower1).collect::<Vec<char>>(), to.as_str()))
        .filter(|(n, _)| !n.is_empty())
        .collect();
    needles.sort_by_key(|n| std::cmp::Reverse(n.0.len()));
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().map(|c| lower1(*c)).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    'scan: while i < chars.len() {
        for (needle, to) in &needles {
            let n = needle.len();
            if i + n > chars.len() || lower[i..i + n] != needle[..] {
                continue;
            }
            let before_ok = !is_word(needle[0]) || i == 0 || !is_word(chars[i - 1]);
            let after_ok = !is_word(needle[n - 1]) || i + n == chars.len() || !is_word(chars[i + n]);
            if before_ok && after_ok {
                out.push_str(to);
                i += n;
                continue 'scan;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn end_text(t: &str, e: Ellipsis) -> String {
    let t = t.trim_end_matches(' ');
    if e == Ellipsis::Keep {
        return t.to_string();
    }
    let stem = t.strip_suffix("...").or_else(|| t.strip_suffix('…'));
    match stem {
        Some(s) if s.chars().last().is_some_and(|c| c.is_alphanumeric()) => {
            if e == Ellipsis::Period { format!("{s}.") } else { s.to_string() }
        }
        _ => t.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(t: &str) -> Word {
        Word { text: t.into(), start: 0.0, end: 0.0, join: false }
    }
    fn j(t: &str) -> Word {
        Word { text: t.into(), start: 0.0, end: 0.0, join: true }
    }
    fn opts() -> TextOptions {
        TextOptions { remove_fillers: true, voice_commands: true, format_numbers: true, replacements: vec![], trailing_space: false, ellipsis: Ellipsis::Strip }
    }

    #[test]
    fn joins_words_and_breaks() {
        assert_eq!(assemble(&[w("Hello,"), w("world.")]), "Hello, world.");
        assert_eq!(assemble(&[w("你"), j("好"), j("。")]), "你好。");
        assert_eq!(assemble(&[w("One."), j("\n\n"), w("Two.")]), "One.\n\nTwo.");
        assert_eq!(assemble(&[w("One."), j("\n"), w("Two.")]), "One.\nTwo.");
        assert_eq!(assemble(&[]), "");
    }

    #[test]
    fn fillers() {
        let o = opts();
        assert_eq!(postprocess("Um, I think we should, uh, go.", "en", &o), "I think we should go.");
        assert_eq!(postprocess("So, um... yeah.", "en", &o), "So, yeah.");
        assert_eq!(postprocess("It works, um.", "en", &o), "It works.");
        assert_eq!(postprocess("That is it. Uh, next one.", "en", &o), "That is it. Next one.");
        assert_eq!(postprocess("Um.", "en", &o), "");
        // not a filler in other languages ("um" is a German word), and not inside words
        assert_eq!(postprocess("Um drei Uhr.", "de", &o), "Um drei Uhr.");
        assert_eq!(postprocess("The umbrella is uhh-mazing.", "en", &o), "The umbrella is uhh-mazing.");
        let off = TextOptions { remove_fillers: false, ..opts() };
        assert_eq!(postprocess("Um, okay.", "en", &off), "Um, okay.");
    }

    #[test]
    fn repeats() {
        let o = opts();
        let f = |t: &str| postprocess(t, "en", &o);
        assert_eq!(f("I I want to go to the the store."), "I want to go to the store.");
        assert_eq!(f("We should, we should probably leave now."), "We should probably leave now.");
        assert_eq!(f("I, uh, I think the the the plan works."), "I think the plan works.");
        for s in ["He had had enough of that that day.", "It was very, very good.", "I know, I know.", "What it is is a bug.", "Bye bye."] {
            assert_eq!(f(s), s);
        }
    }

    #[test]
    fn corrections() {
        let o = opts();
        let f = |t: &str| postprocess(t, "en", &o);
        assert_eq!(f("Let us meet at five, no sorry, six."), "Let us meet at six.");
        assert_eq!(f("Let us meet at five. No, sorry, six"), "Let us meet at six");
        assert_eq!(f("Coffee at 2 actually 3."), "Coffee at 3.");
        assert_eq!(f("Come on Monday, I mean, Tuesday, no, Wednesday."), "Come on Wednesday.");
        assert_eq!(f("at 3.30pm, sorry, 4.30pm"), "at 4:30 PM");
        for s in ["I actually enjoyed the movie.", "Is it five? No, six.", "I have five, sorry.", "Send it to John, I mean, Peter.", "We sold five. Actually, six came back."] {
            assert_eq!(f(s), s);
        }
    }

    #[test]
    fn numbers_only_in_english_and_only_when_asked() {
        assert_eq!(postprocess("It costs 300 $.", "de", &opts()), "It costs 300 $.");
        assert_eq!(postprocess("It costs 300 $.", "en", &TextOptions { format_numbers: false, ..opts() }), "It costs 300 $.");
    }

    #[test]
    fn spoken_breaks() {
        let o = opts();
        assert_eq!(postprocess("First point. New line. Second point.", "en", &o), "First point.\nSecond point.");
        assert_eq!(postprocess("Dear team, new paragraph, thanks for the help.", "en", &o), "Dear team\n\nThanks for the help.");
        // a break said last (or alone) is still a break: the next dictation starts on the new line
        assert_eq!(postprocess("Done. New paragraph.", "en", &o), "Done.\n\n");
        assert_eq!(postprocess("New line.", "en", &o), "\n");
        assert_eq!(postprocess("New paragraph. Hello.", "en", &o), "\n\nHello.");
        assert_eq!(postprocess("Done. Newline. more", "en", &o), "Done.\nMore");
        // part of a sentence: left alone
        assert_eq!(postprocess("We start a new line of products.", "en", &o), "We start a new line of products.");
        assert_eq!(postprocess("A new paragraph of text is here.", "en", &o), "A new paragraph of text is here.");
        let off = TextOptions { voice_commands: false, ..opts() };
        assert_eq!(postprocess("One. New line. Two.", "en", &off), "One. New line. Two.");
    }

    #[test]
    fn keeps_existing_breaks() {
        assert_eq!(postprocess("One.\n\nUm, two.", "en", &opts()), "One.\n\nTwo.");
        assert_eq!(postprocess("One.\nTwo.", "en", &opts()), "One.\nTwo.");
    }

    #[test]
    fn replacements() {
        let reps = vec![("my email".to_string(), "me@example.com".to_string()), ("tiny flow".to_string(), "TinyFlow".to_string()), ("my".to_string(), "MY".to_string())];
        assert_eq!(replace_phrases("Send it to My Email, please.", &reps), "Send it to me@example.com, please.");
        assert_eq!(replace_phrases("tiny flowers and Tiny Flow", &reps), "tiny flowers and TinyFlow");
        assert_eq!(replace_phrases("myself and my dog", &reps), "myself and MY dog");
        assert_eq!(replace_phrases("Привет мир", &[("мир".into(), "world".into())]), "Привет world");
        assert_eq!(replace_phrases("abc", &[("".into(), "x".into())]), "abc");
    }

    #[test]
    fn endings() {
        let mut o = TextOptions { trailing_space: true, ..Default::default() };
        assert_eq!(postprocess("Hello there.", "en", &o), "Hello there. ");
        assert_eq!(postprocess("and then we...", "en", &o), "and then we ");
        o.ellipsis = Ellipsis::Period;
        assert_eq!(postprocess("and then we...", "en", &o), "and then we. ");
        o.ellipsis = Ellipsis::Keep;
        assert_eq!(postprocess("and then we...", "en", &o), "and then we... ");
        assert_eq!(postprocess("  ", "en", &o), "");
        assert_eq!(postprocess("...", "en", &TextOptions::default()), "...");
    }
}
