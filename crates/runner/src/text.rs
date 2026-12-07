//! The size limits on what the runner reads from an agent and sends on, and the cutting that keeps to them.

/// The longest line of the agent's output that is parsed, in bytes; a longer one is skipped.
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

/// The longest text of a `message` or `progress` event, in bytes.
pub const MAX_TEXT_BYTES: usize = 8 * 1024;

/// The longest summary or failure message of a job, in bytes.
pub const MAX_SUMMARY_BYTES: usize = 4 * 1024;

/// The longest `detail` of a `tool` event, in bytes.
pub const MAX_DETAIL_BYTES: usize = 512;

/// How much of the end of the agent's stderr is kept for an error message, in bytes.
pub const MAX_STDERR_TAIL_BYTES: usize = 8 * 1024;

const ELLIPSIS: &str = "…";

/// `text` cut to at most `limit` bytes at a character boundary, with `…` in place of what was cut.
pub fn cut(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }

    let mut end = limit.saturating_sub(ELLIPSIS.len());

    while !text.is_char_boundary(end) {
        end -= 1;
    }

    format!("{}{ELLIPSIS}", &text[..end])
}

/// The last `limit` bytes of `bytes` as text, starting at a character boundary.
pub fn tail(bytes: &[u8], limit: usize) -> String {
    let start = bytes.len().saturating_sub(limit);
    let text = String::from_utf8_lossy(&bytes[start..]);

    // A cut in the middle of a character shows up as a leading replacement character.
    text.strip_prefix('\u{FFFD}').unwrap_or(&text).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_kept() {
        assert_eq!(cut("hello", 10), "hello");
    }

    #[test]
    fn long_text_is_cut_within_the_limit_at_a_character_boundary() {
        let cut = cut(&"é".repeat(100), 11);

        assert!(cut.len() <= 11);
        assert!(cut.ends_with('…'));
        assert!(cut.starts_with("éé"));
    }

    #[test]
    fn the_tail_keeps_the_end() {
        assert_eq!(tail(b"abcdef", 3), "def");
        assert_eq!(tail(b"ab", 3), "ab");
    }

    #[test]
    fn the_tail_does_not_start_in_the_middle_of_a_character() {
        let bytes = "aéb".as_bytes();

        assert_eq!(tail(bytes, 2), "b");
    }
}
