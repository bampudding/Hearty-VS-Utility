/// Word pattern returned in LSP `LinkedEditingRanges` so VS Code keeps linked
/// tag editing active across `.` (`Foo.Bar`), `-`, `:`, and Hangul jamo/syllables.
pub const JSX_TAG_WORD_PATTERN: &str = r"[\w$.:\-\u1100-\u11FF\u3130-\u318F\uAC00-\uD7AF]+";

const CHOSEONG_TO_QWERTY: [&str; 19] = [
    "r", "R", "s", "e", "E", "f", "a", "q", "Q", "t", "T", "d", "w", "W", "c", "z", "x", "v", "g",
];

const JUNGSEONG_TO_QWERTY: [&str; 21] = [
    "k", "o", "i", "O", "j", "p", "u", "P", "h", "hk", "ho", "hl", "y", "n", "nj", "np", "nl",
    "b", "m", "ml", "l",
];

const JONGSEONG_TO_QWERTY: [&str; 28] = [
    "", "r", "R", "rt", "s", "sw", "sg", "e", "f", "fr", "fa", "fq", "ft", "fx", "fv", "fg", "a",
    "q", "qt", "t", "T", "d", "w", "c", "z", "x", "v", "g",
];

pub fn is_hangul_char(ch: char) -> bool {
    matches!(ch as u32, 0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF)
}

pub fn contains_hangul(text: &str) -> bool {
    text.chars().any(is_hangul_char)
}

fn compat_jamo_to_qwerty(ch: char) -> Option<&'static str> {
    let key = match ch {
        'ㄱ' => "r",
        'ㄲ' => "R",
        'ㄳ' => "rt",
        'ㄴ' => "s",
        'ㄵ' => "sw",
        'ㄶ' => "sg",
        'ㄷ' => "e",
        'ㄸ' => "E",
        'ㄹ' => "f",
        'ㄺ' => "fr",
        'ㄻ' => "fa",
        'ㄼ' => "fq",
        'ㄽ' => "ft",
        'ㄾ' => "fx",
        'ㄿ' => "fv",
        'ㅀ' => "fg",
        'ㅁ' => "a",
        'ㅂ' => "q",
        'ㅃ' => "Q",
        'ㅄ' => "qt",
        'ㅅ' => "t",
        'ㅆ' => "T",
        'ㅇ' => "d",
        'ㅈ' => "w",
        'ㅉ' => "W",
        'ㅊ' => "c",
        'ㅋ' => "z",
        'ㅌ' => "x",
        'ㅍ' => "v",
        'ㅎ' => "g",
        'ㅏ' => "k",
        'ㅐ' => "o",
        'ㅑ' => "i",
        'ㅒ' => "O",
        'ㅓ' => "j",
        'ㅔ' => "p",
        'ㅕ' => "u",
        'ㅖ' => "P",
        'ㅗ' => "h",
        'ㅘ' => "hk",
        'ㅙ' => "ho",
        'ㅚ' => "hl",
        'ㅛ' => "y",
        'ㅜ' => "n",
        'ㅝ' => "nj",
        'ㅞ' => "np",
        'ㅟ' => "nl",
        'ㅠ' => "b",
        'ㅡ' => "m",
        'ㅢ' => "ml",
        'ㅣ' => "l",
        _ => return None,
    };
    Some(key)
}

/// Convert Korean 2-beolsik Hangul syllables and jamo into the corresponding
/// QWERTY key sequence (e.g. `얖` -> `div`, `넴ㅜ` -> `span`, `ㅠㅕㅅ새ㅜ` -> `button`).
pub fn hangul_to_qwerty(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let code = ch as u32;
        if (0xAC00..=0xD7A3).contains(&code) {
            let idx = (code - 0xAC00) as usize;
            let cho = idx / 588;
            let jung = (idx % 588) / 28;
            let jong = idx % 28;
            out.push_str(CHOSEONG_TO_QWERTY[cho]);
            out.push_str(JUNGSEONG_TO_QWERTY[jung]);
            out.push_str(JONGSEONG_TO_QWERTY[jong]);
        } else if let Some(key) = compat_jamo_to_qwerty(ch) {
            out.push_str(key);
        } else if (0x1100..=0x1112).contains(&code) {
            out.push_str(CHOSEONG_TO_QWERTY[(code - 0x1100) as usize]);
        } else if (0x1161..=0x1175).contains(&code) {
            out.push_str(JUNGSEONG_TO_QWERTY[(code - 0x1161) as usize]);
        } else if (0x11A8..=0x11C2).contains(&code) {
            out.push_str(JONGSEONG_TO_QWERTY[(code - 0x11A7) as usize]);
        } else {
            out.push(ch);
        }
    }
    out
}

/// Strip all Hangul characters (e.g. `divㄱ` -> `div`).
pub fn strip_hangul(text: &str) -> String {
    text.chars().filter(|&ch| !is_hangul_char(ch)).collect()
}

/// Validate an ASCII JSX tag name (including dotted member expressions like `Foo.Bar`).
pub fn is_valid_ascii_jsx_tag_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    for segment in name.split('.') {
        let mut chars = segment.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
            return false;
        }
        if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '-') {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_two_beolsik_to_qwerty() {
        assert_eq!(hangul_to_qwerty("얖"), "div");
        assert_eq!(hangul_to_qwerty("넴ㅜ"), "span");
        assert_eq!(hangul_to_qwerty("ㅠㅕㅅ새ㅜ"), "button");
        assert_eq!(hangul_to_qwerty("랙ㅡ"), "form");
        assert_eq!(hangul_to_qwerty("divㄱ"), "divr");
        assert_eq!(hangul_to_qwerty("ㅇㅑㅍ"), "div");
        assert_eq!(hangul_to_qwerty("ㅗ1"), "h1");
    }

    #[test]
    fn strips_and_validates() {
        assert_eq!(strip_hangul("divㄱ"), "div");
        assert_eq!(strip_hangul("ㄱdivㄴ"), "div");
        assert_eq!(strip_hangul("얖"), "");
        assert!(is_valid_ascii_jsx_tag_name("div"));
        assert!(is_valid_ascii_jsx_tag_name("Foo.Bar"));
        assert!(!is_valid_ascii_jsx_tag_name("123"));
        assert!(!is_valid_ascii_jsx_tag_name("Foo."));
    }
}
