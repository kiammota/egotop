//! UTF-8 and grapheme-aware Gap Buffer for single-line text and command editing.
//!
//! Structural invariants maintained at all times:
//! - `gap_start <= gap_end <= buf.len()`
//! - `buf[..gap_start]` is valid UTF-8 (text before cursor)
//! - `buf[gap_end..]` is valid UTF-8 (text after cursor)
//! - Logical byte length is `buf.len() - (gap_end - gap_start)`
//! - `gap_start` and `gap_end` never split a multi-byte UTF-8 character.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const MIN_GAP_CAPACITY: usize = 16;

fn is_combining_or_extend(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0x1F3FB..=0x1F3FF
            | 0xE0100..=0xE01EF
    ) || (ch != '\u{200D}' && !ch.is_control() && UnicodeWidthChar::width(ch) == Some(0))
}

fn is_regional_indicator(ch: char) -> bool {
    matches!(ch as u32, 0x1F1E6..=0x1F1FF)
}

/// Splits a UTF-8 string into extended grapheme clusters (handling combining accents,
/// variation selectors, emoji skin tones, ZWJ sequences, and regional flag pairs).
pub fn split_graphemes(s: &str) -> Vec<String> {
    let mut clusters: Vec<String> = Vec::new();
    let mut chars = s.chars().peekable();

    while let Some(ch) = chars.next() {
        let mut cluster = String::new();
        cluster.push(ch);

        // Pair two regional indicator symbols into one flag grapheme.
        if is_regional_indicator(ch)
            && chars.peek().copied().is_some_and(is_regional_indicator)
            && let Some(next_ri) = chars.next()
        {
            cluster.push(next_ri);
        }

        // Attach following combining marks, variation selectors, skin tones, and ZWJ chains.
        loop {
            match chars.peek().copied() {
                Some('\u{200D}') => {
                    cluster.push(chars.next().unwrap());
                    if let Some(joined) = chars.next() {
                        cluster.push(joined);
                    }
                }
                Some(next_ch) if is_combining_or_extend(next_ch) => {
                    cluster.push(chars.next().unwrap());
                }
                _ => break,
            }
        }

        clusters.push(cluster);
    }

    clusters
}

fn first_grapheme_byte_len(s: &str) -> usize {
    let mut chars = s.chars().peekable();
    let Some(ch) = chars.next() else {
        return 0;
    };
    let mut len = ch.len_utf8();

    if is_regional_indicator(ch)
        && chars.peek().copied().is_some_and(is_regional_indicator)
        && let Some(next_ri) = chars.next()
    {
        len += next_ri.len_utf8();
    }

    loop {
        match chars.peek().copied() {
            Some('\u{200D}') => {
                len += chars.next().unwrap().len_utf8();
                if let Some(joined) = chars.next() {
                    len += joined.len_utf8();
                }
            }
            Some(next_ch) if is_combining_or_extend(next_ch) => {
                len += chars.next().unwrap().len_utf8();
            }
            _ => break,
        }
    }

    len
}

fn last_grapheme_byte_len(s: &str) -> usize {
    if s.is_empty() {
        return 0;
    }
    split_graphemes(s).last().map_or(0, String::len)
}

#[derive(Debug, Clone)]
pub struct GapBuffer {
    buf: Vec<u8>,
    gap_start: usize,
    gap_end: usize,
}

impl Default for GapBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl GapBuffer {
    pub fn new() -> Self {
        Self::with_capacity(MIN_GAP_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: vec![0u8; capacity],
            gap_start: 0,
            gap_end: capacity,
        }
    }

    pub fn from_text(s: &str) -> Self {
        let cap = s.len().saturating_add(MIN_GAP_CAPACITY);
        let mut gb = Self::with_capacity(cap);
        gb.insert_str(s);
        gb
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.buf.len()
    }

    #[inline]
    pub fn gap_start(&self) -> usize {
        self.gap_start
    }

    #[inline]
    pub fn gap_end(&self) -> usize {
        self.gap_end
    }

    #[inline]
    pub fn gap_len(&self) -> usize {
        self.gap_end - self.gap_start
    }

    /// Logical UTF-8 byte length (excluding the gap).
    #[inline]
    pub fn len(&self) -> usize {
        self.buf.len() - self.gap_len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Logical byte offset of the cursor (always equals `gap_start` and sits on a UTF-8 boundary).
    #[inline]
    pub fn cursor_byte(&self) -> usize {
        self.gap_start
    }

    /// Text strictly before the cursor.
    #[inline]
    pub fn before_cursor(&self) -> &str {
        // SAFETY: structural invariant guarantees `buf[..gap_start]` is valid UTF-8.
        std::str::from_utf8(&self.buf[..self.gap_start])
            .expect("GapBuffer prefix invariant violated: invalid UTF-8")
    }

    /// Text strictly after the cursor.
    #[inline]
    pub fn after_cursor(&self) -> &str {
        // SAFETY: structural invariant guarantees `buf[gap_end..]` is valid UTF-8.
        std::str::from_utf8(&self.buf[self.gap_end..])
            .expect("GapBuffer suffix invariant violated: invalid UTF-8")
    }

    /// Full logical string content.
    pub fn text(&self) -> String {
        let mut out = String::with_capacity(self.len());
        out.push_str(self.before_cursor());
        out.push_str(self.after_cursor());
        out
    }

    /// Number of extended grapheme clusters in the buffer.
    pub fn grapheme_len(&self) -> usize {
        split_graphemes(self.before_cursor()).len() + split_graphemes(self.after_cursor()).len()
    }

    /// Logical cursor position in extended grapheme clusters.
    pub fn cursor_grapheme(&self) -> usize {
        split_graphemes(self.before_cursor()).len()
    }

    /// Visual display column of the cursor (sum of terminal widths before cursor).
    pub fn cursor_display_col(&self) -> usize {
        UnicodeWidthStr::width(self.before_cursor())
    }

    /// Verifies all structural invariants (used in tests and debug assertions).
    pub fn assert_invariants(&self) {
        assert!(
            self.gap_start <= self.gap_end,
            "gap_start ({}) > gap_end ({})",
            self.gap_start,
            self.gap_end
        );
        assert!(
            self.gap_end <= self.buf.len(),
            "gap_end ({}) > capacity ({})",
            self.gap_end,
            self.buf.len()
        );
        assert!(
            std::str::from_utf8(&self.buf[..self.gap_start]).is_ok(),
            "prefix is not valid UTF-8"
        );
        assert!(
            std::str::from_utf8(&self.buf[self.gap_end..]).is_ok(),
            "suffix is not valid UTF-8"
        );
    }

    fn ensure_gap(&mut self, needed: usize) {
        if self.gap_len() >= needed {
            return;
        }
        let logical_len = self.len();
        let suffix_len = self.buf.len() - self.gap_end;
        let min_cap = logical_len
            .checked_add(needed)
            .expect("GapBuffer capacity overflow");
        let new_cap = min_cap
            .max(self.buf.len().saturating_mul(2))
            .max(MIN_GAP_CAPACITY);

        let mut new_buf = vec![0u8; new_cap];
        new_buf[..self.gap_start].copy_from_slice(&self.buf[..self.gap_start]);
        let new_gap_end = new_cap - suffix_len;
        new_buf[new_gap_end..].copy_from_slice(&self.buf[self.gap_end..]);
        self.buf = new_buf;
        self.gap_end = new_gap_end;
        debug_assert!(self.gap_len() >= needed);
    }

    /// Moves the gap (and cursor) to `target_byte`, clamping to `0..=len()` and snapping
    /// down to the nearest valid UTF-8 character boundary so multibyte characters are never split.
    pub fn move_gap_to(&mut self, target_byte: usize) {
        let clamped = target_byte.min(self.len());
        if clamped == self.gap_start {
            return;
        }

        if clamped < self.gap_start {
            let prefix = self.before_cursor();
            let mut target = clamped;
            while target > 0 && !prefix.is_char_boundary(target) {
                target -= 1;
            }
            let count = self.gap_start - target;
            if count == 0 {
                return;
            }
            self.buf
                .copy_within(target..self.gap_start, self.gap_end - count);
            self.gap_start = target;
            self.gap_end -= count;
        } else {
            let suffix = self.after_cursor();
            let mut rel = (clamped - self.gap_start).min(suffix.len());
            while rel > 0 && !suffix.is_char_boundary(rel) {
                rel -= 1;
            }
            if rel == 0 {
                return;
            }
            self.buf
                .copy_within(self.gap_end..self.gap_end + rel, self.gap_start);
            self.gap_start += rel;
            self.gap_end += rel;
        }
    }

    /// Moves the cursor to the given grapheme index (clamped to `0..=grapheme_len()`).
    pub fn move_to_grapheme(&mut self, grapheme_idx: usize) {
        let total = self.grapheme_len();
        let target_g = grapheme_idx.min(total);
        let cur_g = self.cursor_grapheme();
        if target_g == cur_g {
            return;
        }
        if target_g < cur_g {
            let byte_pos: usize = split_graphemes(self.before_cursor())
                .into_iter()
                .take(target_g)
                .map(|g| g.len())
                .sum();
            self.move_gap_to(byte_pos);
        } else {
            let skip_after = target_g - cur_g;
            let extra_bytes: usize = split_graphemes(self.after_cursor())
                .into_iter()
                .take(skip_after)
                .map(|g| g.len())
                .sum();
            self.move_gap_to(self.gap_start + extra_bytes);
        }
    }

    pub fn insert_char(&mut self, ch: char) {
        let mut enc = [0u8; 4];
        let s = ch.encode_utf8(&mut enc);
        self.insert_str(s);
    }

    pub fn insert_str(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let bytes = s.as_bytes();
        self.ensure_gap(bytes.len());
        self.buf[self.gap_start..self.gap_start + bytes.len()].copy_from_slice(bytes);
        self.gap_start += bytes.len();
    }

    /// Removes the grapheme cluster immediately before the cursor (Backspace).
    pub fn backspace(&mut self) -> bool {
        let del_bytes = last_grapheme_byte_len(self.before_cursor());
        if del_bytes == 0 {
            return false;
        }
        self.gap_start -= del_bytes;
        true
    }

    /// Removes the grapheme cluster immediately after the cursor (Delete).
    pub fn delete(&mut self) -> bool {
        let del_bytes = first_grapheme_byte_len(self.after_cursor());
        if del_bytes == 0 {
            return false;
        }
        self.gap_end += del_bytes;
        true
    }

    /// Moves the cursor one grapheme cluster to the left.
    pub fn move_left(&mut self) -> bool {
        let step = last_grapheme_byte_len(self.before_cursor());
        if step == 0 {
            return false;
        }
        let target = self.gap_start - step;
        self.move_gap_to(target);
        true
    }

    /// Moves the cursor one grapheme cluster to the right.
    pub fn move_right(&mut self) -> bool {
        let step = first_grapheme_byte_len(self.after_cursor());
        if step == 0 {
            return false;
        }
        let target = self.gap_start + step;
        self.move_gap_to(target);
        true
    }

    /// Moves the cursor to the start of the buffer (Home).
    pub fn move_home(&mut self) -> bool {
        if self.gap_start == 0 {
            return false;
        }
        self.move_gap_to(0);
        true
    }

    /// Moves the cursor to the end of the buffer (End).
    pub fn move_end(&mut self) -> bool {
        let end = self.len();
        if self.gap_start == end {
            return false;
        }
        self.move_gap_to(end);
        true
    }

    /// Deletes the word immediately before the cursor (`Ctrl+W`).
    pub fn delete_word_backward(&mut self) -> bool {
        let clusters = split_graphemes(self.before_cursor());
        if clusters.is_empty() {
            return false;
        }
        let mut idx = clusters.len();
        while idx > 0 && clusters[idx - 1].chars().all(char::is_whitespace) {
            idx -= 1;
        }
        while idx > 0 && !clusters[idx - 1].chars().all(char::is_whitespace) {
            idx -= 1;
        }
        let keep_bytes: usize = clusters[..idx].iter().map(String::len).sum();
        self.gap_start = keep_bytes;
        true
    }

    /// Clears everything from the start of the buffer up to the cursor (`Ctrl+U`).
    pub fn clear_to_start(&mut self) -> bool {
        if self.gap_start == 0 {
            return false;
        }
        self.gap_start = 0;
        true
    }

    pub fn clear(&mut self) {
        self.gap_start = 0;
        self.gap_end = self.buf.len();
    }

    pub fn set_text(&mut self, s: &str) {
        self.clear();
        self.insert_str(s);
    }

    /// Replaces logical byte range `start_byte..end_byte` with `replacement` and places
    /// the cursor at the end of the inserted replacement.
    pub fn replace_range(&mut self, start_byte: usize, end_byte: usize, replacement: &str) {
        let len = self.len();
        let s = start_byte.min(len);
        let e = end_byte.min(len).max(s);
        self.move_gap_to(e);
        let snap_e = self.gap_start;
        self.move_gap_to(s);
        let snap_s = self.gap_start;
        let remove_bytes = snap_e.saturating_sub(snap_s);
        self.gap_end += remove_bytes;
        self.insert_str(replacement);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simple reference model using `Vec<String>` of grapheme clusters + `cursor: usize`.
    #[derive(Clone)]
    struct ReferenceEditor {
        graphemes: Vec<String>,
        cursor: usize,
    }

    impl ReferenceEditor {
        fn new() -> Self {
            Self {
                graphemes: Vec::new(),
                cursor: 0,
            }
        }

        fn insert_str(&mut self, s: &str) {
            let incoming = split_graphemes(s);
            let n = incoming.len();
            self.graphemes.splice(self.cursor..self.cursor, incoming);
            self.cursor += n;
        }

        fn backspace(&mut self) -> bool {
            if self.cursor == 0 {
                return false;
            }
            self.graphemes.remove(self.cursor - 1);
            self.cursor -= 1;
            true
        }

        fn delete(&mut self) -> bool {
            if self.cursor >= self.graphemes.len() {
                return false;
            }
            self.graphemes.remove(self.cursor);
            true
        }

        fn move_left(&mut self) -> bool {
            if self.cursor == 0 {
                return false;
            }
            self.cursor -= 1;
            true
        }

        fn move_right(&mut self) -> bool {
            if self.cursor >= self.graphemes.len() {
                return false;
            }
            self.cursor += 1;
            true
        }

        fn move_home(&mut self) -> bool {
            if self.cursor == 0 {
                return false;
            }
            self.cursor = 0;
            true
        }

        fn move_end(&mut self) -> bool {
            if self.cursor == self.graphemes.len() {
                return false;
            }
            self.cursor = self.graphemes.len();
            true
        }

        fn text(&self) -> String {
            self.graphemes.concat()
        }

        fn before(&self) -> String {
            self.graphemes[..self.cursor].concat()
        }

        fn after(&self) -> String {
            self.graphemes[self.cursor..].concat()
        }
    }

    fn assert_matches_ref(gb: &GapBuffer, ref_ed: &ReferenceEditor) {
        gb.assert_invariants();
        assert_eq!(gb.text(), ref_ed.text());
        assert_eq!(gb.before_cursor(), ref_ed.before());
        assert_eq!(gb.after_cursor(), ref_ed.after());
        assert_eq!(gb.cursor_grapheme(), ref_ed.cursor);
        assert_eq!(gb.grapheme_len(), ref_ed.graphemes.len());
        assert_eq!(
            gb.cursor_display_col(),
            UnicodeWidthStr::width(ref_ed.before().as_str())
        );
    }

    #[test]
    fn insert_start_middle_end_and_no_overwrite() {
        let mut gb = GapBuffer::new();
        gb.insert_str("mundo");
        gb.assert_invariants();
        assert_eq!(gb.text(), "mundo");

        // Insert at start
        assert!(gb.move_home());
        gb.insert_str("olá ");
        gb.assert_invariants();
        assert_eq!(gb.text(), "olá mundo");
        assert_eq!(gb.before_cursor(), "olá ");
        assert_eq!(gb.after_cursor(), "mundo");

        // Insert in the middle of a word
        assert!(gb.move_right());
        assert!(gb.move_right());
        gb.insert_str("XX");
        gb.assert_invariants();
        assert_eq!(gb.text(), "olá muXXndo");
        assert_eq!(gb.before_cursor(), "olá muXX");
        assert_eq!(gb.after_cursor(), "ndo");

        // Insert at end
        assert!(gb.move_end());
        gb.insert_char('!');
        gb.assert_invariants();
        assert_eq!(gb.text(), "olá muXXndo!");
    }

    #[test]
    fn backspace_and_delete_across_positions() {
        let mut gb = GapBuffer::from_text("abcdef");
        assert!(!gb.delete()); // nothing after end
        assert!(gb.backspace());
        assert_eq!(gb.text(), "abcde");

        assert!(gb.move_home());
        assert!(!gb.backspace()); // nothing before start
        assert!(gb.delete());
        assert_eq!(gb.text(), "bcde");

        assert!(gb.move_right());
        assert!(gb.move_right());
        assert_eq!(gb.before_cursor(), "bc");
        assert_eq!(gb.after_cursor(), "de");
        assert!(gb.backspace());
        assert_eq!(gb.text(), "bde");
        assert!(gb.delete());
        assert_eq!(gb.text(), "be");
        assert!(gb.backspace());
        assert_eq!(gb.text(), "e");
        assert!(gb.delete());
        assert!(gb.is_empty());
        assert!(!gb.backspace());
        assert!(!gb.delete());
        gb.assert_invariants();
    }

    #[test]
    fn capacity_expansion_from_zero_and_full_buffer() {
        let mut gb = GapBuffer::with_capacity(0);
        gb.assert_invariants();
        assert_eq!(gb.capacity(), 0);
        assert!(gb.is_empty());
        gb.insert_str("abc");
        gb.assert_invariants();
        assert_eq!(gb.text(), "abc");
        assert!(gb.capacity() >= 3);

        // Fill exact small capacity then force expansion across gap in the middle
        let mut gb2 = GapBuffer::with_capacity(4);
        gb2.insert_str("abcd");
        gb2.assert_invariants();
        assert_eq!(gb2.gap_len(), 0);
        assert_eq!(gb2.len(), gb2.capacity());

        assert!(gb2.move_left());
        assert!(gb2.move_left());
        gb2.insert_str("123456");
        gb2.assert_invariants();
        assert_eq!(gb2.text(), "ab123456cd");
        assert_eq!(gb2.before_cursor(), "ab123456");
        assert_eq!(gb2.after_cursor(), "cd");
        assert!(gb2.capacity() >= 10);
    }

    #[test]
    fn utf8_multibyte_combining_and_emoji_never_split() {
        let mut gb = GapBuffer::from_text("a\u{0301}ç🚀🇧🇷z");
        gb.assert_invariants();
        assert_eq!(gb.grapheme_len(), 5);

        // Move through every grapheme backwards and forwards
        assert!(gb.move_left()); // before 'z'
        assert_eq!(gb.after_cursor(), "z");
        assert!(gb.move_left()); // before '🇧🇷'
        assert_eq!(gb.after_cursor(), "🇧🇷z");
        assert!(gb.move_left()); // before '🚀'
        assert_eq!(gb.after_cursor(), "🚀🇧🇷z");
        assert!(gb.move_left()); // before 'ç'
        assert_eq!(gb.after_cursor(), "ç🚀🇧🇷z");
        assert!(gb.move_left()); // before 'á'
        assert_eq!(gb.before_cursor(), "");
        assert!(!gb.move_left());

        // Invalid mid-codepoint byte offsets must snap cleanly to char boundary
        gb.move_gap_to(4);
        gb.assert_invariants();
        gb.move_gap_to(usize::MAX);
        gb.assert_invariants();
        assert_eq!(gb.cursor_byte(), gb.len());

        // Backspace removes entire flag emoji cluster at once
        assert!(gb.move_left()); // before 'z'
        assert!(gb.backspace()); // removes '🇧🇷'
        gb.assert_invariants();
        assert_eq!(gb.text(), "a\u{0301}ç🚀z");
    }

    #[test]
    fn randomized_property_equivalence_with_reference_model() {
        let mut seed: u64 = 0xDEAD_BEEF_CAFE_BABE;
        let mut next_u64 = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };

        let samples = ["a", "b", " ", "é", "ç", "ã", "🚀", "✿", "x\u{0301}", "🇧🇷"];

        for cap in [0usize, 1, 4, 16] {
            let mut gb = GapBuffer::with_capacity(cap);
            let mut ref_ed = ReferenceEditor::new();
            assert_matches_ref(&gb, &ref_ed);

            for _ in 0..1000 {
                match next_u64() % 11 {
                    0..=3 => {
                        let s = samples[(next_u64() as usize) % samples.len()];
                        gb.insert_str(s);
                        ref_ed.insert_str(s);
                    }
                    4 => {
                        assert_eq!(gb.move_left(), ref_ed.move_left());
                    }
                    5 => {
                        assert_eq!(gb.move_right(), ref_ed.move_right());
                    }
                    6 => {
                        assert_eq!(gb.backspace(), ref_ed.backspace());
                    }
                    7 => {
                        assert_eq!(gb.delete(), ref_ed.delete());
                    }
                    8 => {
                        assert_eq!(gb.move_home(), ref_ed.move_home());
                    }
                    9 => {
                        assert_eq!(gb.move_end(), ref_ed.move_end());
                    }
                    _ => {
                        let target = if ref_ed.graphemes.is_empty() {
                            0
                        } else {
                            (next_u64() as usize) % (ref_ed.graphemes.len() + 1)
                        };
                        gb.move_to_grapheme(target);
                        ref_ed.cursor = target;
                    }
                }
                assert_matches_ref(&gb, &ref_ed);
            }
        }
    }
}
