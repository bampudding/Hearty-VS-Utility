use std::collections::HashSet;

use super::hangul::{contains_hangul, hangul_to_qwerty, is_hangul_char, strip_hangul};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkedTagMatch {
    pub open: ByteSpan,
    pub close: ByteSpan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagKind {
    Open,
    Close,
    SelfClosing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedTag {
    pub kind: TagKind,
    pub name: String,
    pub name_start: usize,
    pub name_end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HangulTagIssue {
    pub name: String,
    pub span: ByteSpan,
    pub counterpart: Option<ByteSpan>,
    pub qwerty_suggestion: Option<String>,
    pub stripped_suggestion: Option<String>,
}

const JSX_PREFIX_KEYWORDS: &[&str] = &[
    "return", "yield", "await", "case", "default", "else", "throw", "in", "of",
];

fn is_tag_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || ch == '$' || is_hangul_char(ch)
}

fn is_tag_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || matches!(ch, '_' | '$' | '.' | ':' | '-')
        || is_hangul_char(ch)
}

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$' || is_hangul_char(ch)
}

/// Find the matching opening and closing tag name byte spans around `offset`.
pub fn find_linked_tag_ranges(text: &str, offset: usize) -> Option<LinkedTagMatch> {
    if !text.contains('<') || !text.contains('>') {
        return None;
    }

    let tags = scan_jsx_tags(text);
    let index = tags
        .iter()
        .position(|t| offset >= t.name_start && offset <= t.name_end)?;

    let current = &tags[index];
    if current.kind == TagKind::SelfClosing {
        return None;
    }

    match current.kind {
        TagKind::Open => {
            let mut depth = 1usize;
            for candidate in &tags[index + 1..] {
                if candidate.name != current.name {
                    continue;
                }
                match candidate.kind {
                    TagKind::Open => depth += 1,
                    TagKind::Close => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(LinkedTagMatch {
                                open: ByteSpan {
                                    start: current.name_start,
                                    end: current.name_end,
                                },
                                close: ByteSpan {
                                    start: candidate.name_start,
                                    end: candidate.name_end,
                                },
                            });
                        }
                    }
                    TagKind::SelfClosing => {}
                }
            }
            None
        }
        TagKind::Close => {
            let mut depth = 1usize;
            for candidate in tags[..index].iter().rev() {
                if candidate.name != current.name {
                    continue;
                }
                match candidate.kind {
                    TagKind::Close => depth += 1,
                    TagKind::Open => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(LinkedTagMatch {
                                open: ByteSpan {
                                    start: candidate.name_start,
                                    end: candidate.name_end,
                                },
                                close: ByteSpan {
                                    start: current.name_start,
                                    end: current.name_end,
                                },
                            });
                        }
                    }
                    TagKind::SelfClosing => {}
                }
            }
            None
        }
        TagKind::SelfClosing => None,
    }
}

/// Scan JSX opening, closing, and self-closing tags while skipping comments and
/// quoted strings. Tolerates Hangul jamo/syllables inside tag names.
pub fn scan_jsx_tags(text: &str) -> Vec<ScannedTag> {
    let mut tags = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut in_string: Option<u8> = None;

    while i < len {
        let b = bytes[i];
        let next = if i + 1 < len { bytes[i + 1] } else { 0 };

        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }

        if in_block_comment {
            if b == b'*' && next == b'/' {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        if let Some(q) = in_string {
            if b == b'\\' {
                i = (i + 2).min(len);
                continue;
            }
            if b == q {
                in_string = None;
            }
            i += 1;
            continue;
        }

        if b == b'/' && next == b'/' {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if b == b'/' && next == b'*' {
            in_block_comment = true;
            i += 2;
            continue;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            in_string = Some(b);
            i += 1;
            continue;
        }

        if b == b'<' {
            // Closing tag: </TagName>
            if next == b'/' {
                let name_start = i + 2;
                if let Some(first_ch) = text[name_start..].chars().next() {
                    if is_tag_start(first_ch) {
                        let mut j = name_start + first_ch.len_utf8();
                        while let Some(ch) = text[j..].chars().next() {
                            if is_tag_char(ch) {
                                j += ch.len_utf8();
                            } else {
                                break;
                            }
                        }
                        let mut k = j;
                        while k < len && matches!(bytes[k], b' ' | b'\t' | b'\n' | b'\r') {
                            k += 1;
                        }
                        if k < len && bytes[k] == b'>' {
                            tags.push(ScannedTag {
                                kind: TagKind::Close,
                                name: text[name_start..j].to_string(),
                                name_start,
                                name_end: j,
                            });
                            i = k + 1;
                            continue;
                        }
                    }
                }
            } else if can_start_jsx_at(text, i) {
                let name_start = i + 1;
                if let Some(first_ch) = text[name_start..].chars().next() {
                    if is_tag_start(first_ch) {
                        let mut j = name_start + first_ch.len_utf8();
                        while let Some(ch) = text[j..].chars().next() {
                            if is_tag_char(ch) {
                                j += ch.len_utf8();
                            } else {
                                break;
                            }
                        }
                        let after = if j < len { bytes[j] } else { 0 };
                        if matches!(after, b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r') {
                            if let Some(close_pos) = find_tag_close_angle(text, j) {
                                let is_self = close_pos > j && bytes[close_pos - 1] == b'/';
                                tags.push(ScannedTag {
                                    kind: if is_self {
                                        TagKind::SelfClosing
                                    } else {
                                        TagKind::Open
                                    },
                                    name: text[name_start..j].to_string(),
                                    name_start,
                                    name_end: j,
                                });
                                i = close_pos + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }

        i += 1;
    }

    tags
}

fn can_start_jsx_at(text: &str, index: usize) -> bool {
    let prefix = text[..index].trim_end();
    let Some(last_ch) = prefix.chars().next_back() else {
        return true;
    };
    if last_ch == ')' || last_ch == ']' {
        return false;
    }
    if is_word_char(last_ch) {
        let word_start = prefix
            .char_indices()
            .rev()
            .take_while(|&(_, c)| is_word_char(c))
            .last()
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        let word = &prefix[word_start..];
        return JSX_PREFIX_KEYWORDS.contains(&word);
    }
    true
}

fn find_tag_close_angle(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let limit = bytes.len().min(from + 4000);
    let mut brace_depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut i = from;

    while i < limit {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == b'{' {
            brace_depth += 1;
            i += 1;
            continue;
        }
        if b == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if brace_depth == 0 {
            if b == b'>' {
                return Some(i);
            }
            if b == b'<' {
                return None;
            }
        }
        i += 1;
    }
    None
}

/// Find JSX tags that accidentally contain Hangul (jamo or syllables), along
/// with their counterpart tag span and English recovery suggestions.
pub fn find_hangul_tag_issues(text: &str) -> Vec<HangulTagIssue> {
    if !contains_hangul(text) || !text.contains('<') {
        return Vec::new();
    }

    let tags = scan_jsx_tags(text);
    let mut issues = Vec::new();

    for (i, tag) in tags.iter().enumerate() {
        if !contains_hangul(&tag.name) {
            continue;
        }

        let qwerty = hangul_to_qwerty(&tag.name);
        let stripped = strip_hangul(&tag.name);
        let counterpart = find_counterpart_for_issue(&tags, i, tag, &qwerty, &stripped);

        issues.push(HangulTagIssue {
            name: tag.name.clone(),
            span: ByteSpan {
                start: tag.name_start,
                end: tag.name_end,
            },
            counterpart,
            qwerty_suggestion: (qwerty != tag.name).then_some(qwerty),
            stripped_suggestion: (!stripped.is_empty() && stripped != hangul_to_qwerty(&tag.name))
                .then_some(stripped),
        });
    }

    issues
}

fn find_counterpart_for_issue(
    tags: &[ScannedTag],
    index: usize,
    tag: &ScannedTag,
    qwerty: &str,
    stripped: &str,
) -> Option<ByteSpan> {
    if tag.kind == TagKind::SelfClosing {
        return None;
    }

    let mut candidates = HashSet::new();
    candidates.insert(tag.name.as_str());
    if !stripped.is_empty() {
        candidates.insert(stripped);
    }
    if !qwerty.is_empty() {
        candidates.insert(qwerty);
    }

    match tag.kind {
        TagKind::Open => {
            let mut depth = 1usize;
            for other in &tags[index + 1..] {
                if !candidates.contains(other.name.as_str()) {
                    continue;
                }
                match other.kind {
                    TagKind::Open => depth += 1,
                    TagKind::Close => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(ByteSpan {
                                start: other.name_start,
                                end: other.name_end,
                            });
                        }
                    }
                    TagKind::SelfClosing => {}
                }
            }
            None
        }
        TagKind::Close => {
            let mut depth = 1usize;
            for other in tags[..index].iter().rev() {
                if !candidates.contains(other.name.as_str()) {
                    continue;
                }
                match other.kind {
                    TagKind::Close => depth += 1,
                    TagKind::Open => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(ByteSpan {
                                start: other.name_start,
                                end: other.name_end,
                            });
                        }
                    }
                    TagKind::SelfClosing => {}
                }
            }
            None
        }
        TagKind::SelfClosing => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_standard_and_dotted_tags() {
        let code = r#"export const A = () => <Foo.Bar className="x"><span>hi</span></Foo.Bar>;"#;
        let offset = code.find("Bar").unwrap();
        let m = find_linked_tag_ranges(code, offset).unwrap();
        assert_eq!(&code[m.open.start..m.open.end], "Foo.Bar");
        assert_eq!(&code[m.close.start..m.close.end], "Foo.Bar");
    }

    #[test]
    fn links_tags_with_hangul_jamo() {
        let code = r#"const el = <divㄱ className="a">hello</divㄱ>;"#;
        let offset = code.find("divㄱ").unwrap() + 2;
        let m = find_linked_tag_ranges(code, offset).unwrap();
        assert_eq!(&code[m.open.start..m.open.end], "divㄱ");
        assert_eq!(&code[m.close.start..m.close.end], "divㄱ");
    }

    #[test]
    fn detects_hangul_tag_issues_and_counterparts() {
        let code = "const el = <divㄱ>hello</div>;";
        let issues = find_hangul_tag_issues(code);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].name, "divㄱ");
        assert_eq!(issues[0].stripped_suggestion.as_deref(), Some("div"));
        assert_eq!(issues[0].qwerty_suggestion.as_deref(), Some("divr"));
        let cp = issues[0].counterpart.unwrap();
        assert_eq!(&code[cp.start..cp.end], "div");
    }

    #[test]
    fn detects_fully_korean_tags_and_ignores_non_jsx() {
        let code = r#"
            // <가></가>
            const s = "<divㄱ></div>";
            type T = Array<가>;
            const cmp = a < 가;
            const ok = <div>한글</div>;
            const bad = <얖>hi</얖>;
        "#;
        let issues = find_hangul_tag_issues(code);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].qwerty_suggestion.as_deref(), Some("div"));
        assert_eq!(issues[0].stripped_suggestion, None);
        assert_eq!(issues[0].counterpart, Some(issues[1].span));
    }
}
