use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use tower_lsp::lsp_types::{Location, Range, Url};

use crate::line_index::LineIndex;

use super::scss_parser::extract_class_tokens;

#[derive(Debug, Clone)]
pub struct ClassEntry {
    pub range: Range,
    pub selector_line: String,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    key: String,
    classes: HashMap<String, ClassEntry>,
}

#[derive(Default)]
pub struct ScssIndex {
    cache: HashMap<PathBuf, CacheEntry>,
}

impl ScssIndex {
    pub fn invalidate(&mut self, path: &Path) {
        self.cache.remove(path);
    }

    pub fn find_class(
        &mut self,
        path: &Path,
        class_name: &str,
        open_text: Option<(i32, &str)>,
    ) -> Option<Location> {
        let entry = self.find_class_entry(path, class_name, open_text)?;
        let uri = Url::from_file_path(path).ok()?;
        Some(Location::new(uri, entry.range))
    }

    pub fn find_class_entry(
        &mut self,
        path: &Path,
        class_name: &str,
        open_text: Option<(i32, &str)>,
    ) -> Option<ClassEntry> {
        self.load(path, open_text).get(class_name).cloned()
    }

    pub fn has_class(
        &mut self,
        path: &Path,
        class_name: &str,
        open_text: Option<(i32, &str)>,
    ) -> bool {
        self.load(path, open_text).contains_key(class_name)
    }

    pub fn list_class_names(&mut self, path: &Path, open_text: Option<(i32, &str)>) -> Vec<String> {
        let mut names: Vec<String> = self.load(path, open_text).keys().cloned().collect();
        names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
        names
    }

    fn load(&mut self, path: &Path, open_text: Option<(i32, &str)>) -> &HashMap<String, ClassEntry> {
        if let Some((version, text)) = open_text {
            let key = format!("open:{version}");
            let hit = self.cache.get(path).map(|e| e.key == key).unwrap_or(false);
            if !hit {
                let classes = index_text(text);
                self.cache.insert(path.to_path_buf(), CacheEntry { key, classes });
            }
            return &self.cache.get(path).unwrap().classes;
        }

        if let Ok(meta) = fs::metadata(path) {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let key = format!("fs:{}:{}", mtime, meta.len());
            let hit = self.cache.get(path).map(|e| e.key == key).unwrap_or(false);
            if !hit {
                let classes = fs::read_to_string(path)
                    .map(|text| index_text(&text))
                    .unwrap_or_default();
                self.cache.insert(path.to_path_buf(), CacheEntry { key, classes });
            }
            return &self.cache.get(path).unwrap().classes;
        }

        self.cache
            .entry(path.to_path_buf())
            .or_insert_with(|| CacheEntry {
                key: String::new(),
                classes: HashMap::new(),
            });
        &self.cache.get(path).unwrap().classes
    }
}

fn index_text(text: &str) -> HashMap<String, ClassEntry> {
    let line_index = LineIndex::new(text);
    let mut classes = HashMap::new();

    for token in extract_class_tokens(text) {
        if classes.contains_key(&token.name) {
            continue;
        }
        let range = line_index.span_to_range(text, token.start, token.end);
        let selector_line = line_index
            .line_text(text, range.start.line as usize)
            .trim()
            .to_string();
        classes.insert(
            token.name,
            ClassEntry {
                range,
                selector_line,
            },
        );
    }

    classes
}
