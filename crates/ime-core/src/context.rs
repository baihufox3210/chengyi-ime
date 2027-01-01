#[derive(Debug, Default, Clone)]
pub struct ContextBuffer {
    left: String,
    right: String,
    max_chars: usize,
    from_editor: bool,
}

impl ContextBuffer {
    pub fn new(max_chars: usize) -> Self {
        ContextBuffer {
            max_chars,
            ..Default::default()
        }
    }

    pub fn push_committed(&mut self, s: &str) {
        let added = &s[tail_start(s, self.max_chars)..];
        self.left.push_str(added);
        keep_tail(&mut self.left, self.max_chars);
    }

    pub fn set_surrounding(&mut self, text: &str, cursor_chars: usize) -> bool {
        let cursor = text
            .char_indices()
            .nth(cursor_chars)
            .map_or(text.len(), |(i, _)| i);
        self.set_surrounding_bytes(text, cursor)
    }

    pub(crate) fn set_surrounding_bytes(&mut self, text: &str, cursor: usize) -> bool {
        let cursor = text.floor_char_boundary(cursor);
        self.from_editor = true;
        let before = &text[..cursor];
        let start = tail_start(before, self.max_chars);
        let effective = &before[start..];
        let suffix = &text[cursor..];
        let end = suffix
            .char_indices()
            .nth(ime_protocol::RIGHT_CONTEXT_CHARS)
            .map_or(suffix.len(), |(i, _)| i);
        let right = &suffix[..end];
        let left_changed = self.left != effective;
        let right_changed = self.right != right;
        if right_changed {
            right.clone_into(&mut self.right);
        }
        if left_changed {
            effective.clone_into(&mut self.left);
        }
        left_changed || right_changed
    }

    pub fn right(&self) -> &str {
        &self.right
    }

    pub fn text(&self) -> &str {
        &self.left
    }

    pub fn clear(&mut self) {
        self.left.clear();
        self.right.clear();
        self.from_editor = false;
    }

    /// Whether the editor reports its text, so the end of it is the cursor.
    pub fn from_editor(&self) -> bool {
        self.from_editor
    }
}

fn tail_start(s: &str, max: usize) -> usize {
    if max == 0 {
        return s.len();
    }
    s.char_indices().rev().nth(max - 1).map_or(0, |(i, _)| i)
}

fn keep_tail(s: &mut String, max: usize) {
    let cut = tail_start(s, max);
    if cut > 0 {
        s.drain(..cut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_last_n_chars_for_multibyte_text() {
        let mut c = ContextBuffer::new(3);
        c.push_committed("你好世界");
        assert_eq!(c.text(), "好世界");
    }

    #[test]
    fn trims_across_multiple_pushes() {
        let mut c = ContextBuffer::new(4);
        c.push_committed("ab");
        c.push_committed("你好");
        assert_eq!(c.text(), "ab你好");
        c.push_committed("x");
        assert_eq!(c.text(), "b你好x");
    }

    #[test]
    fn single_long_push_keeps_only_tail() {
        let mut c = ContextBuffer::new(2);
        c.push_committed("abcdef");
        assert_eq!(c.text(), "ef");
    }

    #[test]
    fn length_never_exceeds_max() {
        let mut c = ContextBuffer::new(5);
        for _ in 0..1000 {
            c.push_committed("x");
        }
        assert_eq!(c.text().chars().count(), 5);
    }

    #[test]
    fn empty_push_is_noop() {
        let mut c = ContextBuffer::new(5);
        c.push_committed("ab");
        c.push_committed("");
        assert_eq!(c.text(), "ab");
    }

    #[test]
    fn zero_capacity_keeps_nothing() {
        let mut c = ContextBuffer::new(0);
        c.push_committed("abc");
        assert_eq!(c.text(), "");
        c.set_surrounding("abc", 3);
        assert_eq!(c.text(), "");
    }

    #[test]
    fn default_keeps_nothing() {
        let mut c = ContextBuffer::default();
        c.push_committed("abc");
        assert_eq!(c.text(), "");
    }

    #[test]
    fn surrounding_uses_text_before_cursor() {
        let mut c = ContextBuffer::new(10);
        c.set_surrounding("你好世界", 2);
        assert_eq!(c.text(), "你好");
    }

    #[test]
    fn surrounding_is_trimmed_to_max() {
        let mut c = ContextBuffer::new(2);
        c.set_surrounding("你好世界", 4);
        assert_eq!(c.text(), "世界");
    }

    #[test]
    fn cursor_beyond_length_means_end_of_text() {
        let mut c = ContextBuffer::new(10);
        c.set_surrounding("abc", 99);
        assert_eq!(c.text(), "abc");
    }

    #[test]
    fn cursor_at_zero_gives_empty_context() {
        let mut c = ContextBuffer::new(10);
        c.push_committed("甲");
        c.set_surrounding("abc", 0);
        assert_eq!(c.text(), "");
    }

    #[test]
    fn surrounding_overrides_committed_until_cleared() {
        let mut c = ContextBuffer::new(10);
        c.push_committed("甲");
        c.set_surrounding("乙", 1);
        assert_eq!(c.text(), "乙");
        c.clear();
        assert_eq!(c.text(), "");
    }

    #[test]
    fn commit_after_surrounding_is_visible_until_the_next_update() {
        let mut c = ContextBuffer::new(5);
        c.set_surrounding("前文", 2);
        c.push_committed("你好");
        assert_eq!(c.text(), "前文你好");
        c.push_committed("世界");
        assert_eq!(c.text(), "文你好世界");
        c.set_surrounding("新的", 2);
        assert_eq!(c.text(), "新的");
    }

    #[test]
    fn byte_cursor_rounds_down_and_clamps_to_the_text() {
        let mut c = ContextBuffer::new(2);
        assert!(c.set_surrounding_bytes("甲乙丙", 4));
        assert_eq!((c.text(), c.right()), ("甲", "乙丙"));
        assert!(!c.set_surrounding("甲乙丙", 1));
        assert!(c.set_surrounding_bytes("甲乙丙", usize::MAX));
        assert_eq!((c.text(), c.right()), ("乙丙", ""));
    }
}
