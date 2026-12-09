use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use tower_lsp::lsp_types::{Location, Range, Url};
use walkdir::WalkDir;

use crate::line_index::LineIndex;

use super::var_parser::extract_var_definitions;

const MAX_STYLE_FILES: usize = 1000;
const MAX_SIBLING_FILES: usize = 50;

#[derive(Debug, Clone)]
pub struct VarDefinition {
    pub name: String,
    pub value: String,
    pub location: Location,
}

#[derive(Debug, Clone)]
struct FileEntry {
    key: String,
    vars: HashMap<String, (String, Range)>,
}

#[derive(Default)]
pub struct VarIndex {
    roots: Vec<PathBuf>,
    file_list: Option<Vec<PathBuf>>,
    files: HashMap<PathBuf, FileEntry>,
}

impl VarIndex {
    pub fn set_roots(&mut self, roots: Vec<PathBuf>) {
        self.roots = roots;
        self.file_list = None;
    }

    pub fn invalidate_list(&mut self) {
        self.file_list = None;
    }

    pub fn invalidate_file(&mut self, path: &Path) {
        self.files.remove(path);
        self.file_list = None;
    }

    pub fn find(
        &mut self,
        name: &str,
        prefer_path: Option<&Path>,
        open_docs: &HashMap<PathBuf, (i32, String)>,
    ) -> Vec<Location> {
        let paths = self.list_files();
        let mut locations = Vec::new();

        for path in paths {
            let open_text = open_docs.get(&path).map(|(v, t)| (*v, t.as_str()));
            if let Some(entry) = self.scan_file(&path, open_text) {
                if let Some((_, range)) = entry.vars.get(name) {
                    if let Ok(uri) = Url::from_file_path(&path) {
                        locations.push(Location::new(uri, *range));
                    }
                }
            }
        }

        if let Some(prefer) = prefer_path {
            locations.sort_by(|a, b| {
                let a_pref = a.uri.to_file_path().ok().as_deref() == Some(prefer);
                let b_pref = b.uri.to_file_path().ok().as_deref() == Some(prefer);
                b_pref.cmp(&a_pref).then_with(|| a.uri.as_str().cmp(b.uri.as_str()))
            });
        }

        locations
    }

    /// Fallback for runtime-set variables (`style={{ "--x": value }}` in TSX/TS)
    /// within the same directory.
    pub fn find_setters(
        &self,
        name: &str,
        dir: &Path,
        open_docs: &HashMap<PathBuf, (i32, String)>,
    ) -> Vec<Location> {
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };

        let mut locations = Vec::new();
        let mut checked = 0usize;
        let needles = [
            format!("\"--{name}\""),
            format!("'--{name}'"),
            format!("`--{name}`"),
        ];

        for entry in entries.flatten() {
            if checked >= MAX_SIBLING_FILES {
                break;
            }
            let path = entry.path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext != "tsx" && ext != "ts" {
                continue;
            }
            checked += 1;

            let text_owned;
            let text: &str = if let Some((_, open)) = open_docs.get(&path) {
                open.as_str()
            } else if let Ok(content) = fs::read_to_string(&path) {
                text_owned = content;
                &text_owned
            } else {
                continue;
            };

            let line_index = LineIndex::new(text);
            let Ok(uri) = Url::from_file_path(&path) else {
                continue;
            };

            for needle in &needles {
                let mut search_from = 0;
                while let Some(rel) = text[search_from..].find(needle.as_str()) {
                    let match_start = search_from + rel;
                    let after_needle = match_start + needle.len();
                    search_from = after_needle;

                    let rest = text[after_needle..].trim_start();
                    if !rest.starts_with(':') {
                        continue;
                    }
                    let line_start = text[..match_start].rfind('\n').map(|i| i + 1).unwrap_or(0);
                    let line_prefix = text[line_start..match_start].trim_start();
                    if line_prefix.starts_with("//") || line_prefix.starts_with('*') {
                        continue;
                    }
                    let var_start = match_start + 1;
                    let var_end = var_start + 2 + name.len();
                    locations.push(Location::new(
                        uri.clone(),
                        line_index.span_to_range(text, var_start, var_end),
                    ));
                }
            }
        }

        locations
    }

    pub fn all_definitions(
        &mut self,
        open_docs: &HashMap<PathBuf, (i32, String)>,
    ) -> Vec<VarDefinition> {
        let paths = self.list_files();
        let mut result = Vec::new();

        for path in paths {
            let open_text = open_docs.get(&path).map(|(v, t)| (*v, t.as_str()));
            let Ok(uri) = Url::from_file_path(&path) else {
                continue;
            };
            if let Some(entry) = self.scan_file(&path, open_text) {
                for (name, (value, range)) in &entry.vars {
                    result.push(VarDefinition {
                        name: name.clone(),
                        value: value.clone(),
                        location: Location::new(uri.clone(), *range),
                    });
                }
            }
        }

        result
    }

    fn list_files(&mut self) -> Vec<PathBuf> {
        if let Some(list) = &self.file_list {
            return list.clone();
        }

        let mut found = Vec::new();
        for root in &self.roots {
            for entry in WalkDir::new(root)
                .into_iter()
                .filter_entry(|e| !is_ignored_dir(e.file_name().to_str().unwrap_or("")))
                .flatten()
            {
                if found.len() >= MAX_STYLE_FILES {
                    break;
                }
                if !entry.file_type().is_file() {
                    continue;
                }
                let ext = entry.path().extension().and_then(|e| e.to_str()).unwrap_or("");
                if ext.eq_ignore_ascii_case("scss") || ext.eq_ignore_ascii_case("css") {
                    found.push(entry.into_path());
                }
            }
        }
        found.sort();
        self.file_list = Some(found.clone());
        found
    }

    fn scan_file(&mut self, path: &Path, open_text: Option<(i32, &str)>) -> Option<&FileEntry> {
        if let Some((version, text)) = open_text {
            let key = format!("open:{version}");
            let hit = self.files.get(path).map(|e| e.key == key).unwrap_or(false);
            if !hit {
                let vars = index_var_text(text);
                self.files.insert(path.to_path_buf(), FileEntry { key, vars });
            }
            return self.files.get(path);
        }

        let meta = fs::metadata(path).ok()?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let key = format!("fs:{}:{}", mtime, meta.len());
        let hit = self.files.get(path).map(|e| e.key == key).unwrap_or(false);
        if !hit {
            let text = fs::read_to_string(path).ok()?;
            let vars = index_var_text(&text);
            self.files.insert(path.to_path_buf(), FileEntry { key, vars });
        }
        self.files.get(path)
    }
}

fn index_var_text(text: &str) -> HashMap<String, (String, Range)> {
    let line_index = LineIndex::new(text);
    extract_var_definitions(text)
        .into_iter()
        .map(|(name, token)| {
            let range = line_index.span_to_range(text, token.start, token.end);
            (name, (token.value, range))
        })
        .collect()
}

fn is_ignored_dir(name: &str) -> bool {
    matches!(
        name,
        "node_modules" | ".git" | "dist" | "build" | ".next" | "target" | ".turbo"
    )
}
