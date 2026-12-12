//! The text a section of a process's detail holds, one piece after
//! another in one string, so a read writes paths, names and values into a
//! buffer it keeps rather than allocating a string for each.

use std::fmt;

/// Where a piece of text is in its [`Texts`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Span {
    start: u32,
    len: u32,
}

/// Pieces of text, each named by the [`Span`] that pushing it gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Texts(String);

impl Texts {
    /// Forgets every piece, keeping the buffer.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// Adds `text`.
    pub(crate) fn push(&mut self, text: &str) -> Span {
        let start = self.0.len();
        self.0.push_str(text);
        self.span_from(start)
    }

    /// Adds `bytes`, any that are not UTF-8 written as U+FFFD.
    pub(crate) fn push_lossy(&mut self, bytes: &[u8]) -> Span {
        let start = self.0.len();
        for chunk in bytes.utf8_chunks() {
            self.0.push_str(chunk.valid());
            if !chunk.invalid().is_empty() {
                self.0.push(char::REPLACEMENT_CHARACTER);
            }
        }
        self.span_from(start)
    }

    /// Adds what `args` writes.
    pub(crate) fn push_fmt(&mut self, args: fmt::Arguments<'_>) -> Span {
        let start = self.0.len();
        // Writing into a `String` cannot fail.
        let _written = fmt::Write::write_fmt(&mut self.0, args);
        self.span_from(start)
    }

    /// The piece at `span`; empty when `span` is not one of these pieces.
    #[must_use]
    pub fn get(&self, span: Span) -> &str {
        let start = span.start as usize;
        self.0
            .get(start..start + span.len as usize)
            .unwrap_or_default()
    }

    /// The span from `start` to the end.
    fn span_from(&self, start: usize) -> Span {
        // A detail's text is capped far below 4 GiB by what it keeps.
        let to_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Span {
            start: to_u32(start),
            len: to_u32(self.0.len() - start),
        }
    }
}

/// Cuts `text` to at most `most` bytes, at a character boundary; whether
/// it was cut.
pub(crate) fn cut_at(text: &[u8], most: usize) -> (&[u8], bool) {
    if text.len() <= most {
        return (text, false);
    }
    // Back off continuation bytes so a character is never split.
    let mut end = most;
    while end > 0 && (text[end] & 0b1100_0000) == 0b1000_0000 {
        end -= 1;
    }
    (&text[..end], true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_come_back_as_pushed() {
        let mut texts = Texts::default();
        let a = texts.push("alpha");
        let b = texts.push_lossy(b"be\xfft");
        let c = texts.push_fmt(format_args!("{}:{}", 1, 2));
        assert_eq!(texts.get(a), "alpha");
        assert_eq!(texts.get(b), "be\u{fffd}t");
        assert_eq!(texts.get(c), "1:2");
        texts.clear();
        assert_eq!(texts.get(a), "");
    }

    #[test]
    fn a_cut_never_splits_a_character() {
        assert_eq!(cut_at(b"abc", 5), (&b"abc"[..], false));
        assert_eq!(cut_at(b"abcdef", 3), (&b"abc"[..], true));
        let text = "aé".as_bytes();
        assert_eq!(cut_at(text, 2), (&b"a"[..], true));
    }
}
