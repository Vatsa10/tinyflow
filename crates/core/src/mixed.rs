//! Speech that changes language on the way: which recognizer to use for which stretch of a recording.
//!
//! The recording is cut into phrases. Each one gets two opinions on every language in question: how much it sounds
//! like it (tinylid), and how sure that language's recognizer is of what it wrote. The best way through all phrases is
//! then found with a price on every change (Viterbi), so the language carries on until the evidence says otherwise.
//!
//! Certainty alone misleads: some recognizers write any speech, surely, in their own script, English included. What they
//! never do by chance is write the very words another recognizer writes. So when two agree, that is evidence for the
//! language of those words.
//!
//! No language is special here. Some recognizers also write a second language (the Hindi one writes English): that
//! shows in the audio itself, when a recognizer writes the same words as the one of the language heard. It then gets
//! the credit for that language too, and a sentence with a few foreign words is not torn apart.

/// Phrases are cut to about this long (samples): shorter ones are often misheard, longer ones may hold two languages.
const PHRASE: usize = 3 * 16_000;
/// How much a recognizer's own certainty counts beside what tinylid hears.
const SURE_WEIGHT: f32 = 6.0;
/// How much it counts for a language when another recognizer writes the same words as its own (at full agreement).
const AGREE_WEIGHT: f32 = 6.0;
/// The price of changing language between two phrases.
const CHANGE: f32 = 2.0;
/// The price of beginning in another language than the last dictation ended in: people start anew.
const START: f32 = 0.5;
/// The price of leaving a phrase to a recognizer that merely covers its language.
const COVER: f32 = 0.3;
/// Two recognizers wrote the same when this share of their words agree.
const SAME_WORDS: f32 = 0.5;
/// Log probabilities below this say no more than "no".
const FLOOR: f32 = -4.0;

/// A stretch of the recording (samples), what each language's recognizer wrote for it and how sure it was, and how
/// much it sounds like each language (log probabilities, in the order of the languages in question).
#[derive(Debug, Clone)]
pub struct Phrase {
    pub start: usize,
    pub end: usize,
    pub heard: Vec<f32>,
    pub sure: Vec<Option<f32>>,
    pub text: Vec<String>,
}

/// Cuts stretches of speech longer than a phrase and a half at their quietest moments.
pub fn cut(speech: &[(usize, usize)], audio: &[f32]) -> Vec<(usize, usize)> {
    const STEP: usize = 640;
    let mut out = Vec::new();
    for &(mut a, b) in speech {
        while b - a > PHRASE * 3 / 2 {
            let (lo, hi) = (a + PHRASE / 2, (a + PHRASE * 3 / 2).min(b - PHRASE / 2));
            let quietest = (lo..hi).step_by(STEP).min_by(|&x, &y| {
                let level = |i: usize| crate::anim::rms(&audio[i..(i + STEP).min(b)]);
                level(x).total_cmp(&level(y))
            });
            let at = quietest.unwrap_or(lo) + STEP / 2;
            out.push((a, at));
            a = at;
        }
        out.push((a, b));
    }
    out
}

/// The share of words two texts have in common; 0 when it is less than [`SAME_WORDS`], which chance can explain.
fn agreement(a: &str, b: &str) -> f32 {
    let words = |s: &str| s.split_whitespace().map(|w| w.trim_matches(|c: char| c.is_ascii_punctuation()).to_lowercase()).filter(|w| !w.is_empty()).collect::<Vec<_>>();
    let (a, mut b) = (words(a), words(b));
    let all = a.len() + b.len();
    let mut same = 0;
    for w in a {
        if let Some(i) = b.iter().position(|x| *x == w) {
            b.swap_remove(i);
            same += 2;
        }
    }
    let share = same as f32 / all.max(1) as f32;
    if share >= SAME_WORDS { share } else { 0.0 }
}

/// How well recognizer `r` does on a phrase, and the language it was most likely spoken in, if `r` is right for it.
fn fit(p: &Phrase, r: usize) -> (f32, usize) {
    let n = p.heard.len();
    let support = |l: usize| (0..n).filter(|&k| k != l).map(|k| agreement(&p.text[l], &p.text[k])).fold(0.0, f32::max);
    let credit = |l: usize| {
        let right = l == r || agreement(&p.text[r], &p.text[l]) > 0.0;
        right.then(|| p.heard[l].max(FLOOR) + AGREE_WEIGHT * support(l) - if l == r { 0.0 } else { COVER })
    };
    let (l, heard) = (0..n).filter_map(|l| Some((l, credit(l)?))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((r, FLOOR));
    let weight = ((p.end - p.start) as f32 / PHRASE as f32).min(1.0);
    (weight * (heard + SURE_WEIGHT * p.sure[r].unwrap_or(FLOOR).max(FLOOR)), l)
}

/// For each phrase, the recognizer to use and the language spoken. `current` is the language in use before.
pub fn follow(phrases: &[Phrase], current: usize) -> Vec<(usize, usize)> {
    let Some(first) = phrases.first() else { return Vec::new() };
    let n = first.heard.len();
    let mut score: Vec<f32> = (0..n).map(|r| if r == current { 0.0 } else { -START }).collect();
    let mut from: Vec<Vec<usize>> = Vec::new();
    for p in phrases {
        let best = (0..n).fold(0, |b, r| if score[r] > score[b] { r } else { b });
        let step: Vec<usize> = (0..n).map(|r| if score[best] - CHANGE > score[r] { best } else { r }).collect();
        score = (0..n).map(|r| score[step[r]] - if step[r] == r { 0.0 } else { CHANGE } + fit(p, r).0).collect();
        from.push(step);
    }
    let mut r = (0..n).fold(0, |b, r| if score[r] > score[b] { r } else { b });
    let mut out = Vec::with_capacity(phrases.len());
    for (p, step) in phrases.iter().zip(&from).rev() {
        out.push((r, fit(p, r).1));
        r = step[r];
    }
    out.reverse();
    out
}

/// Stretches to recognize on their own: (start, end, language). Each is given to the recognizer of the language spoken,
/// even where the one in use covers it: that one may go blank on the change, or spell the words in its own script.
pub fn stretches(phrases: &[Phrase], path: &[(usize, usize)]) -> Vec<(usize, usize, usize)> {
    let mut out: Vec<(usize, usize, usize)> = Vec::new();
    for (p, &(_, spoken)) in phrases.iter().zip(path) {
        match out.last_mut() {
            Some(last) if last.2 == spoken => last.1 = p.end,
            _ => out.push((p.start, p.end, spoken)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 s phrase: per language, how much it sounds like it (probability), how sure its recognizer is, its text.
    fn phrase(k: usize, langs: &[(f32, f32, &str)]) -> Phrase {
        Phrase {
            start: k * PHRASE,
            end: (k + 1) * PHRASE,
            heard: langs.iter().map(|l| l.0.ln()).collect(),
            sure: langs.iter().map(|l| (!l.2.is_empty()).then_some(l.1)).collect(),
            text: langs.iter().map(|l| l.2.to_string()).collect(),
        }
    }

    fn recognizers(p: &[Phrase], current: usize) -> Vec<usize> {
        follow(p, current).into_iter().map(|(r, _)| r).collect()
    }

    #[test]
    fn changes_language_on_evidence_wherever_it_started() {
        let a = |k| phrase(k, &[(0.8, -0.2, "good morning all"), (0.2, -2.0, "gudu moru nig")]);
        let b = |k| phrase(k, &[(0.2, -2.5, "nomo skara"), (0.8, -0.2, "namo namaskar")]);
        let p = [a(0), a(1), b(2), b(3), a(4)];
        for current in [0, 1] {
            assert_eq!(recognizers(&p, current), [0, 0, 1, 1, 0]);
        }
        let s = stretches(&p, &follow(&p, 0));
        assert_eq!(s, [(0, 2 * PHRASE, 0), (2 * PHRASE, 4 * PHRASE, 1), (4 * PHRASE, 5 * PHRASE, 0)]);
    }

    #[test]
    fn one_doubtful_phrase_changes_nothing() {
        let clear = |k| phrase(k, &[(0.8, -0.2, "one two"), (0.2, -1.0, "van tu")]);
        let doubtful = phrase(1, &[(0.4, -0.4, "three"), (0.6, -0.4, "tri")]);
        assert_eq!(recognizers(&[clear(0), doubtful, clear(2)], 0), [0, 0, 0]);
    }

    #[test]
    fn a_recognizer_that_writes_the_other_language_too_keeps_going_but_apart() {
        let own = |k| phrase(k, &[(0.1, -3.0, "x"), (0.9, -0.2, "namo namaskar")]);
        let other = phrase(1, &[(0.9, -0.2, "Call me at noon."), (0.1, -0.2, "call me at noon")]);
        let p = [own(0), other, own(2)];
        let path = follow(&p, 1);
        assert_eq!(path, [(1, 1), (1, 0), (1, 1)], "no change of recognizer, but the language spoken is known");
        assert_eq!(stretches(&p, &path).iter().map(|s| s.2).collect::<Vec<_>>(), [1, 0, 1]);
    }

    #[test]
    fn two_recognizers_writing_the_same_words_outweigh_one_spelling_them_in_its_script() {
        // accented speech in language 0: it sounds more like 1, whose recognizer is the surest but only spells it out
        let p = phrase(0, &[(0.3, -0.2, "can you schedule a meeting"), (0.5, -0.1, "kenyu shedyuli miting"), (0.2, -0.1, "Can you schedule a meeting?")]);
        assert_eq!(follow(&[p], 1)[0].1, 0, "spoken in 0, whatever was in use before");
    }

    #[test]
    fn long_speech_is_cut_at_its_quietest_moments() {
        let mut audio = vec![0.1f32; 10 * 16_000];
        audio[3 * 16_000..3 * 16_000 + 1600].fill(0.0);
        let cuts = cut(&[(0, audio.len())], &audio);
        assert!((3 * 16_000..3 * 16_000 + 1600).contains(&cuts[0].1), "{cuts:?}");
        assert!(cuts.windows(2).all(|w| w[0].1 == w[1].0) && cuts.last().unwrap().1 == audio.len());
        assert!(cuts.iter().all(|(a, b)| b - a <= PHRASE * 3 / 2 && b - a >= PHRASE / 2));
        assert_eq!(cut(&[(5, 100)], &audio), [(5, 100)]);
        assert!(follow(&[], 0).is_empty());
    }
}
