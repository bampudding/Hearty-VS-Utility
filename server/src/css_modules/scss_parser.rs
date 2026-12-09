#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassToken {
    pub name: String,
    pub start: usize,
    pub end: usize,
}

fn is_name_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || ch == '-' || (ch as u32) >= 0x00A0
}

fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || (ch as u32) >= 0x00A0
}

/// Lexically extract `.ClassName` tokens from CSS/SCSS while skipping comments,
/// quoted strings, unquoted `url(...)` arguments, and SCSS module function calls
/// such as `math.div(...)`.
pub fn extract_class_tokens(text: &str) -> Vec<ClassToken> {
    let mut result = Vec::new();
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
        if b == b'"' || b == b'\'' {
            in_string = Some(b);
            i += 1;
            continue;
        }

        // Skip unquoted `url(...)` so `url(assets/icon.png)` does not index `.png`.
        if (b == b'u' || b == b'U')
            && i + 4 <= len
            && text[i..i + 4].eq_ignore_ascii_case("url(")
        {
            let prev_is_name = text[..i]
                .chars()
                .next_back()
                .map(is_name_char)
                .unwrap_or(false);
            if !prev_is_name {
                let mut j = i + 4;
                while j < len && matches!(bytes[j], b' ' | b'\t') {
                    j += 1;
                }
                if j < len && bytes[j] != b'"' && bytes[j] != b'\'' {
                    if let Some(rel_close) = text[j..].find(')') {
                        i = j + rel_close + 1;
                    } else {
                        i = len;
                    }
                    continue;
                }
            }
        }

        if b == b'.' && i + 1 < len {
            let prev = if i > 0 { bytes[i - 1] } else { 0 };
            if prev == b'.' {
                i += 1;
                continue;
            }

            if let Some(first_ch) = text[i + 1..].chars().next() {
                if is_name_start(first_ch) {
                    let mut j = i + 1;
                    // Reject bare `.-`
                    if first_ch == '-' {
                        let after_dash = text[j + 1..].chars().next();
                        if !after_dash.map(is_name_start).unwrap_or(false) {
                            i += 1;
                            continue;
                        }
                    }
                    while let Some(ch) = text[j..].chars().next() {
                        if is_name_char(ch) {
                            j += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    let name = &text[i + 1..j];
                    if name.as_bytes().first().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                        i += 1;
                        continue;
                    }
                    // Skip SCSS namespace calls like `math.div(...)`.
                    if j < len && bytes[j] == b'(' {
                        i = j + 1;
                        continue;
                    }
                    result.push(ClassToken {
                        name: name.to_string(),
                        start: i + 1,
                        end: j,
                    });
                    i = j;
                    continue;
                }
            }
        }

        i += 1;
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_classes_and_skips_false_positives() {
        let scss = r#"
            @use 'sass:math';
            // .Commented
            /* .BlockComment */
            .Root {
                width: math.div(100%, 2);
                background: url(assets/icon.png);
                content: ".NotAClass";
                &.FullWidth { color: red; }
                &:has(.Pending) { opacity: 0.5; }
            }
        "#;
        let names: Vec<_> = extract_class_tokens(scss).into_iter().map(|t| t.name).collect();
        assert_eq!(names, vec!["Root", "FullWidth", "Pending"]);
    }
}
