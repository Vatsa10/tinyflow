//! The model packs published in the tinyasr repository and the languages each one recognizes.
//!
//! The table mirrors `models/` of tinyasr at [`TINYASR_REV`]; the codes are exactly what each `.tzf` file reports
//! through `tinyasr::Models::langs()` (verified by `tinyflow-cli packs --verify`).

/// The tinyasr commit the vendored library and the downloadable model files belong to. Model files are versioned
/// with the library, so downloads are pinned to it.
pub const TINYASR_REV: &str = "c2e03f26442ab2e4b9e14c3919a85eede2f86d84";

/// A downloadable recognizer file and its languages (model codes, in the model's own order).
#[derive(Debug, Clone, Copy)]
pub struct Pack {
    /// File stem: `<name>.tzf` on disk, `<name>.tzf.gz` in the repository.
    pub name: &'static str,
    pub langs: &'static [&'static str],
    /// Approximate download size (MiB, gzipped).
    pub mib: u32,
}

/// Ordered by preference: when several installed packs recognize a language, the earlier one is used unless another
/// is already loaded or covers more of the languages in use.
pub const PACKS: &[Pack] = &[
    Pack { name: "en-es-it-pt", langs: &["en", "es", "it", "pt"], mib: 31 },
    Pack { name: "en-ru-uk", langs: &["en", "ru", "uk"], mib: 32 },
    Pack { name: "fr-de", langs: &["fr", "de"], mib: 31 },
    Pack { name: "hi-mr-ur", langs: &["hi", "hi-Deva", "mr", "mr-Deva", "ur"], mib: 31 },
    Pack { name: "zh", langs: &["zh-Hans", "zh-Hant"], mib: 36 },
    Pack { name: "ja", langs: &["ja", "ja-Hira", "ja-Kana"], mib: 37 },
    Pack { name: "ko", langs: &["ko"], mib: 36 },
    Pack { name: "ar", langs: &["ar", "ar-EG", "ar-Levantine", "ar-Gulf", "ar-IQ", "ar-MA", "ar-DZ", "ar-TN", "ar-LY", "ar-SD", "ar-YE", "ar-MR"], mib: 30 },
    Pack { name: "id-ms", langs: &["id", "ms"], mib: 30 },
    Pack { name: "tr-az", langs: &["tr", "az"], mib: 30 },
    Pack { name: "pl-cs-sk", langs: &["pl", "cs", "sk"], mib: 31 },
    Pack { name: "nl-sv-no-da-is-af", langs: &["nl", "sv", "no-Bokmål", "no-Nynorsk", "da", "is", "af"], mib: 37 },
    Pack { name: "vi", langs: &["vi"], mib: 36 },
    Pack { name: "th-lo", langs: &["th", "lo"], mib: 36 },
    Pack { name: "fa", langs: &["fa"], mib: 35 },
    Pack { name: "bn", langs: &["bn"], mib: 35 },
    Pack { name: "gu-bn-pa-si-or-as", langs: &["gu", "bn", "pa", "si", "or", "as"], mib: 37 },
    Pack { name: "ta-te-kn-ml", langs: &["ta", "te", "kn", "ml"], mib: 37 },
    Pack { name: "yue", langs: &["yue"], mib: 38 },
    Pack { name: "he", langs: &["he"], mib: 37 },
    Pack { name: "el", langs: &["el"], mib: 35 },
    Pack { name: "ro-sq", langs: &["ro", "sq"], mib: 36 },
    Pack { name: "hu-fi-et", langs: &["hu", "fi", "et"], mib: 37 },
    Pack { name: "bg-sr-hr-bs-sl-mk", langs: &["bg", "sr", "sr_latn", "hr", "bs", "sl", "mk"], mib: 36 },
    Pack { name: "lt-lv", langs: &["lt", "lv"], mib: 36 },
    Pack { name: "be", langs: &["be"], mib: 36 },
    Pack { name: "uz", langs: &["en", "uz-Latn", "uz-Latin-Russian", "uz-Cyrl"], mib: 33 },
    Pack { name: "kk-ky", langs: &["kk", "ky"], mib: 37 },
    Pack { name: "tg", langs: &["tg"], mib: 36 },
    Pack { name: "tk", langs: &["tk"], mib: 36 },
    Pack { name: "tt-ba", langs: &["tt", "ba"], mib: 37 },
    Pack { name: "mn", langs: &["mn"], mib: 36 },
    Pack { name: "ka-hy", langs: &["ka", "hy"], mib: 36 },
    Pack { name: "ku", langs: &["ku-Kurmanji", "ku-Sorani"], mib: 36 },
    Pack { name: "am", langs: &["am"], mib: 36 },
    Pack { name: "my", langs: &["my"], mib: 35 },
    Pack { name: "en-km", langs: &["en", "km"], mib: 29 },
    Pack { name: "en-fa", langs: &["en", "fa"], mib: 29 },
];

/// Files every install needs besides a recognizer: voice activity detection, language identification, paragraphs.
pub const AUX_FILES: &[&str] = &["silero_vad.onnx", "tinylid.bin", "tinypar.tpar"];

pub fn pack(name: &str) -> Option<&'static Pack> {
    PACKS.iter().find(|p| p.name == name)
}

/// Where a pack (or an auxiliary file) is downloaded from: the gzipped file in the tinyasr repository at
/// [`TINYASR_REV`].
pub fn download_url(file_stem: &str, ext: &str) -> String {
    format!("https://raw.githubusercontent.com/dkaraush/tinyasr/{TINYASR_REV}/models/{file_stem}.{ext}.gz")
}

/// Same language, ignoring case and `-` / `_` (the model files spell both: `sr_latn`, `uz-Cyrl`).
pub fn same_code(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).all(|(a, b)| a.eq_ignore_ascii_case(&b) || (matches!(a, b'-' | b'_') && matches!(b, b'-' | b'_')))
}

/// The plain language of a code: `uz-Cyrl` → `uz`.
pub fn base(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
}

const NAMES: &[(&str, &str)] = &[
    ("af", "Afrikaans"), ("am", "Amharic"), ("ar", "Arabic"), ("as", "Assamese"), ("az", "Azerbaijani"), ("ba", "Bashkir"),
    ("be", "Belarusian"), ("bg", "Bulgarian"), ("bn", "Bengali"), ("bs", "Bosnian"), ("cs", "Czech"), ("da", "Danish"),
    ("de", "German"), ("el", "Greek"), ("en", "English"), ("es", "Spanish"), ("et", "Estonian"), ("fa", "Persian"),
    ("fi", "Finnish"), ("fr", "French"), ("gu", "Gujarati"), ("he", "Hebrew"), ("hi", "Hindi"), ("hr", "Croatian"),
    ("hu", "Hungarian"), ("hy", "Armenian"), ("id", "Indonesian"), ("is", "Icelandic"), ("it", "Italian"), ("ja", "Japanese"),
    ("ka", "Georgian"), ("kk", "Kazakh"), ("km", "Khmer"), ("kn", "Kannada"), ("ko", "Korean"), ("ku", "Kurdish"),
    ("ky", "Kyrgyz"), ("lo", "Lao"), ("lt", "Lithuanian"), ("lv", "Latvian"), ("mk", "Macedonian"), ("ml", "Malayalam"),
    ("mn", "Mongolian"), ("mr", "Marathi"), ("ms", "Malay"), ("my", "Burmese"), ("nl", "Dutch"), ("no", "Norwegian"),
    ("or", "Odia"), ("pa", "Punjabi"), ("pl", "Polish"), ("pt", "Portuguese"), ("ro", "Romanian"), ("ru", "Russian"),
    ("si", "Sinhala"), ("sk", "Slovak"), ("sl", "Slovenian"), ("sq", "Albanian"), ("sr", "Serbian"), ("sv", "Swedish"),
    ("ta", "Tamil"), ("te", "Telugu"), ("tg", "Tajik"), ("th", "Thai"), ("tk", "Turkmen"), ("tr", "Turkish"),
    ("tt", "Tatar"), ("uk", "Ukrainian"), ("ur", "Urdu"), ("uz", "Uzbek"), ("vi", "Vietnamese"), ("yue", "Cantonese"),
    ("zh", "Chinese"),
];

const VARIANTS: &[(&str, &str)] = &[
    ("hans", "Simplified"), ("hant", "Traditional"), ("deva", "English words in Devanagari"), ("hira", "Hiragana"), ("kana", "Katakana"),
    ("latn", "Latin"), ("cyrl", "Cyrillic"), ("eg", "Egypt"), ("iq", "Iraq"), ("ma", "Morocco"), ("dz", "Algeria"),
    ("tn", "Tunisia"), ("ly", "Libya"), ("sd", "Sudan"), ("ye", "Yemen"), ("mr", "Mauritania"), ("bokmål", "Bokmål"),
    ("nynorsk", "Nynorsk"), ("latin", "Latin"), ("russian", "Russian words in Cyrillic"),
];

/// A readable name for a model code: `zh-Hant` → "Chinese (Traditional)", `sr_latn` → "Serbian (Latin)".
pub fn display_name(code: &str) -> String {
    let mut parts = code.split(['-', '_']);
    let b = parts.next().unwrap_or(code);
    let name = NAMES.iter().find(|(c, _)| c.eq_ignore_ascii_case(b)).map_or_else(|| b.to_string(), |(_, n)| n.to_string());
    let subs: Vec<String> = parts
        .map(|s| {
            let l = s.to_lowercase();
            VARIANTS.iter().find(|(c, _)| *c == l).map_or_else(|| s.to_string(), |(_, n)| n.to_string())
        })
        .collect();
    if subs.is_empty() { name } else { format!("{name} ({})", subs.join(", ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(display_name("en"), "English");
        assert_eq!(display_name("zh-Hant"), "Chinese (Traditional)");
        assert_eq!(display_name("sr_latn"), "Serbian (Latin)");
        assert_eq!(display_name("uz-Latin-Russian"), "Uzbek (Latin, Russian words in Cyrillic)");
        assert_eq!(display_name("xx"), "xx");
    }

    #[test]
    fn codes() {
        assert!(same_code("sr_latn", "SR-Latn"));
        assert!(!same_code("en", "es"));
        assert_eq!(base("ku-Sorani"), "ku");
        assert_eq!(base("en"), "en");
    }

    #[test]
    fn packs_are_unique_and_named() {
        for (i, p) in PACKS.iter().enumerate() {
            assert!(PACKS[..i].iter().all(|q| q.name != p.name), "{}", p.name);
            for l in p.langs {
                assert!(NAMES.iter().any(|(c, _)| *c == base(l)), "no name for {l}");
            }
        }
    }
}
