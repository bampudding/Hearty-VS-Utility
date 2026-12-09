use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssModuleAccess {
    pub local_name: String,
    pub class_name: String,
    pub name_start: usize,
    pub name_end: usize,
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn is_css_module_specifier(spec: &str) -> bool {
    spec.ends_with(".module.scss") || spec.ends_with(".module.sass") || spec.ends_with(".module.css")
}

/// Extract `import styles from './foo.module.scss'` and
/// `import * as styles from './foo.module.scss'` bindings.
pub fn find_css_module_imports(text: &str) -> HashMap<String, String> {
    let mut imports = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("import ") {
            continue;
        }
        let Some(from_idx) = trimmed.find(" from ") else {
            continue;
        };
        let clause = trimmed["import ".len()..from_idx].trim();
        let rest = trimmed[from_idx + " from ".len()..].trim();
        let Some(spec) = extract_leading_string(rest) else {
            continue;
        };
        if !is_css_module_specifier(spec) {
            continue;
        }

        // `import * as styles from '...'`
        if let Some(after_star) = clause.strip_prefix('*') {
            let after_star = after_star.trim();
            if let Some(local) = after_star.strip_prefix("as ") {
                let local = local.trim();
                if is_valid_ident(local) {
                    imports.insert(local.to_string(), spec.to_string());
                }
            }
            continue;
        }

        // `import styles from '...'` or `import styles, { ... } from '...'`
        let default_part = clause.split(',').next().unwrap_or("").trim();
        if is_valid_ident(default_part) {
            imports.insert(default_part.to_string(), spec.to_string());
        }
    }
    imports
}

fn extract_leading_string(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    let quote = *bytes.first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let end = s[1..].find(quote as char)?;
    Some(&s[1..1 + end])
}

fn is_valid_ident(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && is_ident_start(bytes[0])
        && bytes[1..].iter().all(|&b| is_ident_char(b))
}

/// Resolve a relative CSS Module import path against `source_path`.
pub fn resolve_css_module(source_path: &Path, import_path: &str) -> Option<PathBuf> {
    if !import_path.starts_with('.') {
        return None;
    }
    let parent = source_path.parent()?;
    let joined = parent.join(import_path);
    let normalized = normalize_path(&joined);
    if normalized.is_file() {
        Some(normalized)
    } else {
        None
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Find all static `alias.Class`, `alias["Class"]`, and `alias['Class']`
/// accesses where `alias` is a known CSS Module import binding.
pub fn find_all_css_module_accesses(
    text: &str,
    imports: &HashMap<String, String>,
) -> Vec<CssModuleAccess> {
    if imports.is_empty() {
        return Vec::new();
    }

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
        if b == b'"' || b == b'\'' || b == b'`' {
            in_string = Some(b);
            i += 1;
            continue;
        }

        if is_ident_start(b) {
            let prev = if i > 0 { bytes[i - 1] } else { 0 };
            if prev == b'.' || is_ident_char(prev) {
                i += 1;
                continue;
            }
            let ident_start = i;
            let mut j = i + 1;
            while j < len && is_ident_char(bytes[j]) {
                j += 1;
            }
            let ident = &text[ident_start..j];

            if imports.contains_key(ident) {
                // `alias.Class`
                if j < len && bytes[j] == b'.' && j + 1 < len && is_ident_start(bytes[j + 1]) {
                    let name_start = j + 1;
                    let mut k = name_start + 1;
                    while k < len && is_ident_char(bytes[k]) {
                        k += 1;
                    }
                    result.push(CssModuleAccess {
                        local_name: ident.to_string(),
                        class_name: text[name_start..k].to_string(),
                        name_start,
                        name_end: k,
                    });
                    i = k;
                    continue;
                }
                // `alias["Class"]` or `alias['Class']`
                if j < len && bytes[j] == b'[' {
                    let mut k = j + 1;
                    while k < len && matches!(bytes[k], b' ' | b'\t') {
                        k += 1;
                    }
                    if k < len && (bytes[k] == b'"' || bytes[k] == b'\'') {
                        let q = bytes[k];
                        let str_start = k;
                        let mut m = k + 1;
                        while m < len && bytes[m] != q && bytes[m] != b'\n' {
                            if bytes[m] == b'\\' {
                                m += 2;
                                continue;
                            }
                            m += 1;
                        }
                        if m < len && bytes[m] == q {
                            let str_end = m + 1;
                            let mut close = str_end;
                            while close < len && matches!(bytes[close], b' ' | b'\t') {
                                close += 1;
                            }
                            if close < len && bytes[close] == b']' {
                                result.push(CssModuleAccess {
                                    local_name: ident.to_string(),
                                    class_name: text[k + 1..m].to_string(),
                                    name_start: str_start,
                                    name_end: str_end,
                                });
                                i = close + 1;
                                continue;
                            }
                        }
                    }
                }
            }

            i = j;
            continue;
        }

        i += 1;
    }

    result
}

pub fn find_css_module_access_at(
    text: &str,
    imports: &HashMap<String, String>,
    offset: usize,
) -> Option<CssModuleAccess> {
    find_all_css_module_accesses(text, imports)
        .into_iter()
        .find(|a| offset >= a.name_start && offset <= a.name_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_imports_and_static_accesses() {
        let code = r#"
            import styles from './Button.module.scss';
            import * as layout from "../Layout.module.css";
            // styles.Ignored
            export const A = () => (
                <div className={clsx(styles.Root, layout["Grid-Item"], styles[dynamicKey])}>
                    {"styles.InString"}
                </div>
            );
        "#;
        let imports = find_css_module_imports(code);
        assert_eq!(imports.get("styles").map(String::as_str), Some("./Button.module.scss"));
        assert_eq!(imports.get("layout").map(String::as_str), Some("../Layout.module.css"));

        let accesses = find_all_css_module_accesses(code, &imports);
        let pairs: Vec<_> = accesses
            .iter()
            .map(|a| (a.local_name.as_str(), a.class_name.as_str()))
            .collect();
        assert_eq!(pairs, vec![("styles", "Root"), ("layout", "Grid-Item")]);
    }
}
