use tower_lsp::lsp_types::{Position, Range};

/// Fast UTF-8 byte offset <-> LSP UTF-16 Position converter.
#[derive(Debug, Clone)]
pub struct LineIndex {
    line_starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\n' {
                line_starts.push(i + 1);
                i += 1;
            } else if bytes[i] == b'\r' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    i += 2;
                } else {
                    i += 1;
                }
                line_starts.push(i);
            } else {
                i += 1;
            }
        }
        Self { line_starts }
    }

    /// Convert a UTF-8 byte offset in `text` into an LSP UTF-16 `Position`.
    pub fn offset_to_position(&self, text: &str, offset: usize) -> Position {
        let clamped = offset.min(text.len());
        let line = match self.line_starts.binary_search(&clamped) {
            Ok(idx) => idx,
            Err(idx) => idx.saturating_sub(1),
        };
        let line_start = self.line_starts[line];
        let slice = &text[line_start..clamped];
        let utf16_col: u32 = slice.chars().map(|c| c.len_utf16() as u32).sum();
        Position::new(line as u32, utf16_col)
    }

    /// Convert an LSP UTF-16 `Position` into a UTF-8 byte offset in `text`.
    pub fn position_to_offset(&self, text: &str, position: Position) -> usize {
        let line = position.line as usize;
        if line >= self.line_starts.len() {
            return text.len();
        }
        let line_start = self.line_starts[line];
        let line_end = self.line_end(text, line);
        let mut utf16_seen: u32 = 0;
        for (rel_byte, ch) in text[line_start..line_end].char_indices() {
            if utf16_seen >= position.character {
                return line_start + rel_byte;
            }
            utf16_seen += ch.len_utf16() as u32;
        }
        line_end
    }

    pub fn span_to_range(&self, text: &str, start: usize, end: usize) -> Range {
        Range::new(
            self.offset_to_position(text, start),
            self.offset_to_position(text, end),
        )
    }

    pub fn line_text<'a>(&self, text: &'a str, line: usize) -> &'a str {
        if line >= self.line_starts.len() {
            return "";
        }
        let start = self.line_starts[line];
        let end = self.line_end(text, line);
        &text[start..end]
    }

    fn line_end(&self, text: &str, line: usize) -> usize {
        let raw_end = if line + 1 < self.line_starts.len() {
            self.line_starts[line + 1]
        } else {
            text.len()
        };
        let bytes = text.as_bytes();
        let mut end = raw_end;
        while end > self.line_starts[line] && (bytes[end - 1] == b'\n' || bytes[end - 1] == b'\r') {
            end -= 1;
        }
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_ascii_and_hangul_utf16_positions() {
        let text = "const a = <divㄱ>한글</divㄱ>;\nsecond";
        let idx = LineIndex::new(text);

        let tag_start = text.find("divㄱ").unwrap();
        let tag_end = tag_start + "divㄱ".len();

        let start_pos = idx.offset_to_position(text, tag_start);
        let end_pos = idx.offset_to_position(text, tag_end);
        // `divㄱ` is 6 UTF-8 bytes but 4 UTF-16 code units.
        assert_eq!(start_pos, Position::new(0, 11));
        assert_eq!(end_pos, Position::new(0, 15));
        assert_eq!(idx.position_to_offset(text, start_pos), tag_start);
        assert_eq!(idx.position_to_offset(text, end_pos), tag_end);

        let second_start = text.find("second").unwrap();
        assert_eq!(idx.offset_to_position(text, second_start), Position::new(1, 0));
        assert_eq!(idx.line_text(text, 1), "second");
    }
}
