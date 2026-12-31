//! English numbers in one written form, however the recognizer happened to write them: it puts "7,458.7" once and
//! "seven thousand four hundred fifty eight.7" the next time, and "25.50 $" for dollars.
//!
//! - numbers from ten up in digits ("forty-two" -> 42); one to nine stay words, as in ordinary prose
//! - digits read out ("seven four five eight") and decimals ("three point one four") as said
//! - lakh and crore, with Indian grouping (₹2,50,000)
//! - $25.50, 12%, -5 degrees, 3:30 PM, 21st

use crate::text::split_token;

const UNITS: [&str; 10] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];
const TEENS: [&str; 10] = ["ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
const TENS: [&str; 8] = ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
const ORDINALS: [&str; 20] = [
    "", "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth", "eleventh", "twelfth", "thirteenth", "fourteenth",
    "fifteenth", "sixteenth", "seventeenth", "eighteenth", "nineteenth",
];
const SCALES: [(&str, u64); 7] =
    [("thousand", 1_000), ("lakh", 100_000), ("lakhs", 100_000), ("million", 1_000_000), ("crore", 10_000_000), ("crores", 10_000_000), ("billion", 1_000_000_000)];
const MONTHS: [&str; 12] =
    ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

pub(crate) fn is_month(w: &str) -> bool {
    MONTHS.contains(&w)
}

#[derive(Debug, Clone, PartialEq)]
enum Atom {
    Digit(u64), // 0..=9, said as a word
    Teen(u64),  // 10..=19
    Tens(u64),  // 20, 30 ... 90
    Oh,
    Hundred,
    Scale(u64),
    And,
    Point,
    Lit(String), // digits already
    Ordinal(u64),
}

fn index(list: &[&str], w: &str) -> Option<u64> {
    list.iter().position(|x| *x == w).map(|i| i as u64)
}

fn is_literal(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_digit()) && s.ends_with(|c: char| c.is_ascii_digit()) && s.chars().all(|c| c.is_ascii_digit() || c == ',') // no '.': split off before
}

/// The atoms of one written word ("forty-two", "eight.7", "7,400"); None if any part of it is not a number.
fn atoms(core: &str) -> Option<Vec<Atom>> {
    let mut out = Vec::new();
    for part in core.to_lowercase().split('-') {
        for (i, p) in part.split('.').enumerate() {
            if i > 0 {
                out.push(Atom::Point);
            }
            out.push(if is_literal(p) {
                Atom::Lit(p.to_string())
            } else if let Some(n) = index(&UNITS, p) {
                Atom::Digit(n)
            } else if let Some(n) = index(&TEENS, p) {
                Atom::Teen(n + 10)
            } else if let Some(n) = index(&TENS, p) {
                Atom::Tens(n * 10 + 20)
            } else if let Some(n) = index(&ORDINALS[1..], p) {
                Atom::Ordinal(n + 1)
            } else if let Some((_, s)) = SCALES.iter().find(|(w, _)| *w == p) {
                Atom::Scale(*s)
            } else {
                match p {
                    "hundred" => Atom::Hundred,
                    "and" => Atom::And,
                    "point" => Atom::Point,
                    "oh" => Atom::Oh,
                    "thirtieth" => Atom::Ordinal(30),
                    "twentieth" => Atom::Ordinal(20),
                    _ => return None,
                }
            });
        }
    }
    Some(out)
}

/// 1234567 -> 1,234,567, or 12,34,567 the Indian way.
fn group(n: u64, indian: bool) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        let left = s.len() - i;
        if i > 0 && (left == 3 || left > 3 && if indian { left % 2 == 1 } else { left % 3 == 0 }) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn ordinal(n: u64) -> String {
    let end = match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{}{end}", group(n, false))
}

/// The digits after a "point" at `i`: (as text, atoms used), "." included; repeated for versions (3.14.2).
fn fraction(a: &[Atom], mut i: usize) -> (String, usize) {
    let (mut out, start) = (String::new(), i);
    while a.get(i) == Some(&Atom::Point) {
        let mut digits = String::new();
        let mut j = i + 1;
        loop {
            match a.get(j) {
                Some(Atom::Digit(n)) => digits.push_str(&n.to_string()),
                Some(Atom::Oh) => digits.push('0'),
                Some(Atom::Lit(s)) if digits.is_empty() && !s.contains(',') => digits.push_str(s),
                _ => break,
            }
            j += 1;
        }
        if digits.is_empty() {
            break;
        }
        out.push('.');
        out.push_str(&digits);
        i = j;
    }
    (out, i - start)
}

/// The number at the start of `a`: (as written, atoms used). None to leave the words as they are.
fn number(a: &[Atom]) -> Option<(String, usize)> {
    // digits read out one by one: three or more, or any before a "point"
    let run = a.iter().take_while(|x| matches!(x, Atom::Digit(_) | Atom::Oh)).count();
    let (frac, used) = fraction(a, run);
    if a.first() != Some(&Atom::Oh) && (run >= 3 || run >= 1 && used > 0) && !matches!(a.get(run), Some(Atom::Hundred | Atom::Scale(_))) {
        let digits: String = a[..run].iter().map(|x| if let Atom::Digit(n) = x { (b'0' + *n as u8) as char } else { '0' }).collect();
        return Some(with_scale(digits + &frac, a, run + used));
    }
    // a year said in two halves: nineteen ninety nine, twenty twenty six, twenty eleven
    if let (Some(Atom::Teen(h @ 11..=19) | Atom::Tens(h @ 20)), Some(Atom::Teen(l) | Atom::Tens(l))) = (a.first(), a.get(1)) {
        let last = match (a.get(1), a.get(2)) {
            (Some(Atom::Tens(_)), Some(Atom::Digit(d @ 1..=9))) => Some(*d),
            _ => None,
        };
        return Some((format!("{h}{}", l + last.unwrap_or(0)), 2 + last.is_some() as usize));
    }

    let (mut total, mut cur, mut scale) = (0u64, None::<u64>, u64::MAX);
    let (mut i, mut good, mut scales) = (0, 0, 0);
    let mut indian = false;
    let mut ord = false;
    while let Some(x) = a.get(i) {
        let room = match cur {
            None => 100,
            Some(c) if c % 100 == 0 => 100,
            Some(c) if c % 10 == 0 && c % 100 >= 20 => 10,
            Some(_) => 0,
        };
        let add = match x {
            Atom::Digit(n) if *n > 0 => Some(*n),
            Atom::Teen(n) | Atom::Tens(n) => Some(*n),
            Atom::Ordinal(n) => Some(*n),
            _ => None,
        };
        match x {
            _ if add.is_some_and(|n| n < room) => {
                cur = Some(cur.unwrap_or(0) + add.unwrap_or(0));
                ord = matches!(x, Atom::Ordinal(_));
            }
            Atom::Lit(s) if cur.is_none() => {
                let n: u64 = s.replace(',', "").parse().ok()?;
                if n >= scale {
                    break;
                }
                cur = Some(n);
            }
            Atom::Hundred if cur.is_some_and(|c| (1..100).contains(&c)) => cur = cur.map(|c| c * 100),
            Atom::Scale(s) if *s < scale && cur.is_some() => {
                total = total.checked_add(cur?.checked_mul(*s)?)?;
                cur = None;
                scale = *s;
                scales += 1;
                indian |= matches!(*s, 100_000 | 10_000_000);
            }
            // ("one hundred and two hundred" is two numbers)
            Atom::And if i > 0 && a.get(i + 2) != Some(&Atom::Hundred) && matches!(a[i - 1], Atom::Hundred | Atom::Scale(_)) && matches!(a.get(i + 1), Some(Atom::Digit(1..) | Atom::Teen(_) | Atom::Tens(_) | Atom::Ordinal(_))) => {
                i += 1;
                continue;
            }
            _ => break,
        }
        i += 1;
        good = i;
        if ord {
            break;
        }
    }
    if good == 0 {
        return None;
    }
    let n = total.checked_add(cur.unwrap_or(0))?;
    if ord {
        return (good > 1).then(|| (ordinal(n), good));
    }
    let (frac, used) = fraction(a, good);
    if !frac.is_empty() && cur.is_some() {
        let int = if let (1, Atom::Lit(s)) = (good, &a[0]) { s.clone() } else { group(n, indian) };
        return Some(with_scale(int + &frac, a, good + used));
    }
    // "5 million", "2 lakh": the word reads better than the zeros
    if scales == 1 && cur.is_none() && scale > 1_000 {
        return Some((format!("{} {}", group(total / scale, false), scale_word(scale)), good));
    }
    match (&a[0], good) {
        (Atom::Lit(_), 1) => None,
        (Atom::Digit(_), 1) => None,
        _ => Some((group(n, indian), good)),
    }
}

fn scale_word(s: u64) -> &'static str {
    SCALES.iter().find(|(_, v)| *v == s).map_or("", |(w, _)| w)
}

/// A decimal keeps the scale after it as a word: 2.5 million.
fn with_scale(text: String, a: &[Atom], used: usize) -> (String, usize) {
    match a.get(used) {
        Some(Atom::Scale(s)) => (format!("{text} {}", scale_word(*s)), used + 1),
        _ => (text, used),
    }
}

/// Numbers in words -> digits.
fn spoken(toks: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        // the longest run of number words with no punctuation inside, and the word each atom came from
        let (mut run, mut from) = (Vec::new(), Vec::new());
        for (j, t) in toks.iter().enumerate().skip(i) {
            let (lead, core, trail) = split_token(t);
            let Some(a) = atoms(core).filter(|_| j == i || lead.is_empty()) else { break };
            from.extend(a.iter().map(|_| j));
            run.extend(a);
            if !trail.is_empty() {
                break;
            }
        }
        let (lead, core, _) = split_token(&toks[i]);
        let prev = out.last().map(|p| split_token(p)).filter(|p| p.2.is_empty()).map(|p| p.1).unwrap_or_default();
        // a month has its capital: "you may second that"
        let month = prev.starts_with(char::is_uppercase) && is_month(&prev.to_lowercase());
        let done = number(&run).filter(|(_, used)| *used == run.len() || from[*used] != from[used - 1]);
        // "twenty second timer" is not 22nd
        let done = done.filter(|(s, used)| !s.ends_with("nd") || core.contains('-') || prev.eq_ignore_ascii_case("the") || month || *used > 2);
        // the day after a month
        let done = done.or_else(|| match run.first() {
            Some(Atom::Ordinal(n)) if month => Some((ordinal(*n), 1)),
            _ => None,
        });
        match done {
            Some((s, used)) => {
                let last = from[used - 1];
                out.extend(format!("{lead}{s}{}", split_token(&toks[last]).2).split(' ').map(String::from));
                i = last + 1;
            }
            None => {
                out.push(toks[i].clone());
                i += 1;
            }
        }
    }
    out
}

/// "lakh" is not in the English recognizer's vocabulary: it writes "to lack fifty thousand rupees". Mended only where
/// rupees follow and the words around it are numbers.
fn lakhs(toks: &mut [String]) {
    let core = |t: &String| split_token(t).1.to_lowercase();
    for i in 1..toks.len() {
        if !matches!(core(&toks[i]).as_str(), "lack" | "lock" | "lac" | "lakh") || !toks[i + 1..].iter().take(6).any(|t| core(t).starts_with("rupee")) {
            continue;
        }
        let next = toks.get(i + 1).map(core).unwrap_or_default();
        let thousands = next.contains(',') || toks[i + 1..].iter().take(4).any(|t| core(t) == "thousand");
        let before = core(&toks[i - 1]);
        let number = atoms(&before).is_some_and(|a| matches!(a.last(), Some(Atom::Digit(_) | Atom::Teen(_) | Atom::Tens(_) | Atom::Lit(_))));
        if number && (atoms(&next).is_some() || next.starts_with("rupee")) {
            toks[i] = "lakh".into();
        } else if matches!(before.as_str(), "to" | "too") && thousands && atoms(&next).is_some() {
            toks[i - 1] = "two".into();
            toks[i] = "lakh".into();
        }
    }
}

/// A plain number in digits, or one of the words left by [`spoken`]: as digits.
fn value(core: &str) -> Option<String> {
    let digits = core.starts_with(|c: char| c.is_ascii_digit()) && core.ends_with(|c: char| c.is_ascii_digit()) && core.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.'));
    if digits { Some(core.to_string()) } else { index(&UNITS, &core.to_lowercase()).map(|n| n.to_string()) }
}

/// The currency a word or a sign alone stands for, and what follows it in the same token.
fn currency(t: &str) -> Option<(char, &str)> {
    let (lead, core, trail) = split_token(t);
    if core.is_empty() {
        return t.chars().next().filter(|c| "$€£₹".contains(*c)).map(|c| (c, &t[c.len_utf8()..]));
    }
    let sign = match core.to_lowercase().as_str() {
        "dollars" => '$',
        "euros" => '€',
        "rupees" => '₹',
        _ => return None,
    };
    lead.is_empty().then_some((sign, trail))
}

/// "am" / "pm" in any spelling.
fn half_day(core: &str) -> Option<&'static str> {
    match core.to_lowercase().as_str() {
        "am" | "a.m" => Some("AM"),
        "pm" | "p.m" => Some("PM"),
        _ => None,
    }
}

/// 3, 3.30 or 3:30 as a time of day.
fn clock(s: &str) -> Option<String> {
    let (h, m) = s.split_once(['.', ':']).map_or((s, None), |(h, m)| (h, Some(m)));
    let hour = h.parse::<u32>().ok().filter(|h| (1..=12).contains(h))?;
    match m {
        None => Some(hour.to_string()),
        Some(m) if m.len() == 2 && m.parse::<u32>().is_ok_and(|m| m < 60) => Some(format!("{hour}:{m}")),
        Some(_) => None,
    }
}

/// Units, signs and times around numbers in digits.
fn units(toks: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(toks.len());
    let mut i = 0;
    'next: while i < toks.len() {
        let (lead, core, trail) = split_token(&toks[i]);
        let word = |k: usize| toks.get(k).map(|t| split_token(t)).unwrap_or_default();

        // 3.30pm, 9am
        let glued = core.char_indices().find(|(_, c)| c.is_ascii_alphabetic()).and_then(|(k, _)| Some((clock(&core[..k])?, half_day(&core[k..])?, core[k..].contains('.'), trail, 1)));
        let apart = || Some((clock(&value(core)?)?, half_day(word(i + 1).1)?, word(i + 1).1.contains('.'), word(i + 1).2, 2)).filter(|_| trail.is_empty() && word(i + 1).0.is_empty());
        if let Some((time, half, dots, mut end, used)) = glued.or_else(apart) {
            // the last dot of "p.m." is not the end of the sentence when the sentence goes on
            if dots && end == "." && word(i + used).1.starts_with(|c: char| c.is_lowercase()) {
                end = "";
            }
            out.push(format!("{lead}{time}"));
            out.push(format!("{half}{end}"));
            i += used;
            continue 'next;
        }

        let Some(n) = value(core).filter(|_| !lead.contains(['$', '€', '£', '₹'])) else {
            out.push(toks[i].clone());
            i += 1;
            continue 'next;
        };
        if trail.is_empty() {
            let scale = SCALES.iter().map(|(w, _)| *w).find(|w| *w == word(i + 1).1 && word(i + 1).2.is_empty());
            let at = i + 1 + scale.is_some() as usize;
            let scale = scale.map(|s| format!(" {s}")).unwrap_or_default();
            if let Some((sign, end)) = toks.get(at).and_then(|t| currency(t)) {
                // "... and 50 cents"
                let and = (word(at + 1).1 == "and") as usize;
                let cents = value(word(at + 1 + and).1).and_then(|c| c.parse::<u32>().ok()).filter(|c| *c < 100);
                let small = matches!((sign, word(at + 2 + and).1), ('$' | '€', "cents") | ('₹', "paise"));
                let (n, end, used) = match cents {
                    Some(c) if small && end.is_empty() && scale.is_empty() && !n.contains('.') => (format!("{n}.{c:02}"), word(at + 2 + and).2, at + 3 + and),
                    _ => (n, end, at + 1),
                };
                out.extend(format!("{lead}{sign}{n}{scale}{end}").split(' ').map(String::from));
                i = used;
                continue 'next;
            }
            let (_, unit, end) = word(i + 1);
            // "twenty five dollars and fifty cents" sometimes arrives as "25.50 cents"
            if unit == "cents" && n.split_once('.').is_some_and(|(_, c)| c.len() == 2) {
                out.push(format!("{lead}${n}{end}"));
                i += 2;
                continue 'next;
            }
            if unit == "percent" {
                out.push(format!("{lead}{n}%{end}"));
                i += 2;
                continue 'next;
            }
            if unit == "degrees" && lead.is_empty() && out.last().is_some_and(|p| matches!(p.to_lowercase().as_str(), "minus" | "negative")) {
                out.pop();
                out.push(format!("-{n}"));
                i += 1;
                continue 'next;
            }
        }
        out.push(toks[i].clone());
        i += 1;
    }
    out
}

/// One line of English text with its numbers in one form.
pub fn format_line(line: &str) -> String {
    let mut toks: Vec<String> = line.split(' ').filter(|t| !t.is_empty()).map(String::from).collect();
    lakhs(&mut toks);
    units(spoken(toks)).join(" ")
}

#[cfg(test)]
mod tests {
    use super::format_line as f;

    #[test]
    fn words_to_digits() {
        assert_eq!(f("Seven thousand four hundred fifty eight point seven."), "7,458.7.");
        assert_eq!(f("I can see, seven thousand four hundred fifty eight.7 right."), "I can see, 7,458.7 right.");
        assert_eq!(f("Seven four five eight point seven."), "7458.7.");
        assert_eq!(f("There were forty-two people, not fifteen."), "There were 42 people, not 15.");
        assert_eq!(f("Fifteen hundred people and one hundred and twenty three dogs"), "1,500 people and 123 dogs");
        assert_eq!(f("one million two hundred thirty four thousand five hundred sixty seven"), "1,234,567");
        assert_eq!(f("version three point one four point two"), "version 3.14.2");
        assert_eq!(f("two point five million users, 2 million views"), "2.5 million users, 2 million views");
        assert_eq!(f("room four oh five"), "room 405");
        assert_eq!(f("in nineteen ninety nine and twenty twenty six"), "in 1999 and 2026");
        assert_eq!(f("one hundred and two hundred"), "100 and 200");
    }

    #[test]
    fn ordinary_words_stay() {
        for s in [
            "I have two dogs and one cat.",
            "One of them said no one knows.",
            "Give me a second, I will be there in one minute.",
            "The point is, one or two of us can go.",
            "a hundred reasons and thousands more",
            "First, the second one.",
            "You may second that.",
            "a twenty second timer",
            "one, two, three",
            "a few dollars, 50 cents",
            "10 minus 5 is 5",
            "I am 9, am I?",
            "well-known. 7,458.7 and 9876543210",
        ] {
            assert_eq!(f(s), s);
        }
    }

    #[test]
    fn money() {
        assert_eq!(f("I paid 25.50 $."), "I paid $25.50.");
        assert_eq!(f("I paid 25.50 cents."), "I paid $25.50.");
        assert_eq!(f("I paid twenty five dollars and fifty cents."), "I paid $25.50.");
        assert_eq!(f("It costs 300 $, or five euros."), "It costs $300, or €5.");
        assert_eq!(f("The budget is 5 million $."), "The budget is $5 million.");
        assert_eq!(f("2 lakh 50,000 rupees"), "₹2,50,000");
        assert_eq!(f("It costs to lack fifty thousand rupees."), "It costs ₹2,50,000.");
        assert_eq!(f("one crore twenty lock rupees"), "₹1,20,00,000");
        assert_eq!(f("two lakh rupees"), "₹2 lakh");
        assert_eq!(f("They seem to lack fifty good people."), "They seem to lack 50 good people.");
    }

    #[test]
    fn times_dates_and_signs() {
        assert_eq!(f("Meet at 3.30pm. Then 9am."), "Meet at 3:30 PM. Then 9 AM.");
        assert_eq!(f("Meet at 3.30 p.m. tomorrow"), "Meet at 3:30 PM tomorrow");
        assert_eq!(f("Meet at 3.30 p.m."), "Meet at 3:30 PM.");
        assert_eq!(f("at nine am tomorrow"), "at 9 AM tomorrow");
        assert_eq!(f("March fifth, the twenty second of May"), "March 5th, the 22nd of May");
        assert_eq!(f("He came in twenty first place."), "He came in 21st place.");
        assert_eq!(f("minus five degrees, twelve percent"), "-5 degrees, 12%");
    }

    #[test]
    fn huge_or_odd_input_is_left_alone() {
        assert_eq!(f(""), "");
        f("99999999999999999999999 million billion");
        f("point point and hundred oh - . -- $ €");
        f("nine hundred billion billion crore lakh thousand hundred");
    }
}
