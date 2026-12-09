use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VarToken {
    pub name: String,
    pub value: String,
    pub start: usize,
    pub end: usize,
}

fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || (ch as u32) >= 0x00A0
}

/// Extract `--name: value;` definitions from CSS/SCSS while skipping comments,
/// strings, and BEM modifiers (`foo--bar`).
pub fn extract_var_definitions(text: &str) -> HashMap<String, VarToken> {
    let mut result = HashMap::new();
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

        if b == b'-' && next == b'-' && i + 2 < len {
            let prev_is_name = text[..i]
                .chars()
                .next_back()
                .map(is_name_char)
                .unwrap_or(false);
            if prev_is_name {
                i += 1;
                continue;
            }
            if let Some(first) = text[i + 2..].chars().next() {
                if is_name_char(first) {
                    let mut j = i + 2 + first.len_utf8();
                    while let Some(ch) = text[j..].chars().next() {
                        if is_name_char(ch) {
                            j += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    let mut k = j;
                    while k < len && matches!(bytes[k], b' ' | b'\t') {
                        k += 1;
                    }
                    if k < len && bytes[k] == b':' {
                        let name = &text[i + 2..j];
                        let value = text[k + 1..]
                            .find(';')
                            .map(|rel| {
                                text[k + 1..k + 1 + rel]
                                    .trim()
                                    .chars()
                                    .take(80)
                                    .collect::<String>()
                            })
                            .unwrap_or_default();
                        result.entry(name.to_string()).or_insert(VarToken {
                            name: name.to_string(),
                            value,
                            start: i,
                            end: j,
                        });
                    }
                    i = j;
                    continue;
                }
            }
        }

        i += 1;
    }

    result
}

/// Find the `--name` token on `line` containing byte offset `byte_col`.
pub fn var_token_at(line: &str, byte_col: usize) -> Option<(String, usize, usize)> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i + 2 < len {
        if bytes[i] == b'-' && bytes[i + 1] == b'-' {
            let prev_is_name = line[..i]
                .chars()
                .next_back()
                .map(is_name_char)
                .unwrap_or(false);
            if !prev_is_name {
                if let Some(first) = line[i + 2..].chars().next() {
                    if is_name_char(first) {
                        let start = i + 2;
                        let mut end = start + first.len_utf8();
                        while let Some(ch) = line[end..].chars().next() {
                            if is_name_char(ch) {
                                end += ch.len_utf8();
                            } else {
                                break;
                            }
                        }
                        if byte_col >= start && byte_col <= end {
                            return Some((line[start..end].to_string(), start, end));
                        }
                        i = end;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    None
}

/// Check if `before` ends inside a single-, double-, or backtick-quoted string.
pub fn is_inside_string(before: &str) -> bool {
    let bytes = before.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' || b == b'`' {
            quote = Some(b);
        }
        i += 1;
    }
    quote.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_css_vars_cleanly() {
        let css = r#"
            :root {
                /* --commented: 1; */
                --primary-color: #3366ff;
                --gap: 12px;
                content: "--in-string: 2;";
            }
            .block--modifier {
                color: var(--primary-color);
            }
        "#;
        let vars = extract_var_definitions(css);
        assert_eq!(vars.len(), 2);
        assert_eq!(vars.get("primary-color").unwrap().value, "#3366ff");
        assert_eq!(vars.get("gap").unwrap().value, "12px");
    }

    #[test]
    fn finds_var_token_and_string_context() {
        let line = "const s = { '--accent': 'var(--primary-color)' };";
        let col = line.find("primary-color").unwrap() + 3;
        let (name, start, _end) = var_token_at(line, col).unwrap();
        assert_eq!(name, "primary-color");
        assert!(is_inside_string(&line[..start]));
    }
}
