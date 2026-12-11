//! The rows' text: every row's label and tag, and its card's folder,
//! command line and cgroup, one after another in a buffer of their
//! table's, each piece of a card at most [`CARD_TEXT`] bytes.
//!
//! One buffer for all of them holds what the rows show and no more. A
//! buffer per row would not: rows are reused by whichever row comes at
//! that place on the next sample, so each would grow to the longest text
//! that ever passed through it, in every copy of the table. A row without
//! buffers is also copied whole, as plain values.

/// The most bytes of each text a name card shows that a row keeps. The
/// card shows each value on one line of a 420-pixel card, cut with an
/// ellipsis, so about sixty characters of it are ever seen; the filter
/// matches a command line on as much as is kept. A command line can run to
/// kilobytes (a browser's does).
pub const CARD_TEXT: usize = 256;

/// What ends a text that was cut.
const MARK: &str = "…";

/// Where one piece of a row's text is in its table's text: empty by
/// default.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Text {
    start: u32,
    end: u32,
}

impl Text {
    /// The piece in `text`, the table's text it was written into.
    pub(super) fn of(self, text: &str) -> &str {
        text.get(self.start as usize..self.end as usize)
            .unwrap_or("")
    }

    /// Copies the piece from `from`, the text it was written into, to the
    /// end of `into`, and says where it is there.
    pub(super) fn copy(self, from: &str, into: &mut String) -> Self {
        Self::written(into, |into| into.push_str(self.of(from)))
    }

    /// The piece `write` adds at the end of `text`, whole: a row's label
    /// or tag, which is not cut.
    pub(super) fn written(text: &mut String, write: impl FnOnce(&mut String)) -> Self {
        let start = text.len();
        write(text);
        Self {
            start: offset(start),
            end: offset(text.len()),
        }
    }
}

/// A place in a table's text, which a sample's rows keep far below 4 GiB.
fn offset(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

/// Writes one piece of card text at the end of a table's text, keeping it
/// within [`CARD_TEXT`] bytes: what does not fit is cut, between
/// characters, and an ellipsis marks the cut.
pub(super) struct Shown<'a> {
    text: &'a mut String,
    start: usize,
    cut: bool,
}

impl<'a> Shown<'a> {
    /// A piece starting at the end of `text`.
    pub(super) fn new(text: &'a mut String) -> Self {
        let start = text.len();
        Self {
            text,
            start,
            cut: false,
        }
    }

    /// Adds `part` to the piece, as much of it as fits; once a part has
    /// been cut, the rest are left out.
    pub(super) fn push(&mut self, part: &str) {
        if self.cut {
            return;
        }
        let room = CARD_TEXT - (self.text.len() - self.start);
        if part.len() <= room {
            self.text.push_str(part);
        } else {
            let fits = room.saturating_sub(MARK.len());
            self.text.push_str(&part[..part.floor_char_boundary(fits)]);
            self.mark();
        }
    }

    /// Marks the piece as cut: the text it was taken from went on past
    /// what was given. An ellipsis ends it, in place of as much of its end
    /// as it takes to stay within [`CARD_TEXT`].
    pub(super) fn mark(&mut self) {
        if self.cut {
            return;
        }
        let keep = CARD_TEXT - MARK.len();
        let written = &self.text[self.start..];
        if written.len() > keep {
            let end = self.start + written.floor_char_boundary(keep);
            self.text.truncate(end);
        }
        self.text.push_str(MARK);
        self.cut = true;
    }

    /// Where the piece is.
    pub(super) fn end(self) -> Text {
        Text {
            start: offset(self.start),
            end: offset(self.text.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CARD_TEXT, Shown, Text};

    fn written(parts: &[&str], cut: bool) -> String {
        let mut text = "before".to_owned();
        let mut shown = Shown::new(&mut text);
        for part in parts {
            shown.push(part);
        }
        if cut {
            shown.mark();
        }
        let piece = shown.end();
        piece.of(&text).to_owned()
    }

    #[test]
    fn text_that_fits_is_kept_whole() {
        assert_eq!(
            written(&["firefox", " ", "--flag"], false),
            "firefox --flag"
        );
        assert_eq!(written(&[], false), "");
    }

    #[test]
    fn text_past_the_most_is_cut_between_characters_and_marked() {
        let long = "é".repeat(CARD_TEXT);
        let piece = written(&["/opt/app ", &long, " never"], false);
        assert!(piece.len() <= CARD_TEXT, "{} bytes", piece.len());
        assert!(piece.len() > CARD_TEXT - 3);
        assert!(piece.starts_with("/opt/app éé"));
        assert!(piece.ends_with("é…"));
    }

    #[test]
    fn a_cut_source_is_marked_even_when_what_was_kept_fits() {
        assert_eq!(written(&["app --x"], true), "app --x…");
        let full = "a".repeat(CARD_TEXT);
        let piece = written(&[&full], true);
        assert_eq!(piece.len(), CARD_TEXT);
        assert!(piece.ends_with("a…"));
    }

    #[test]
    fn a_piece_copied_reads_the_same() {
        let mut from = String::new();
        let mut shown = Shown::new(&mut from);
        shown.push("user.slice");
        let piece = shown.end();
        let mut into = "other".to_owned();
        let copied = piece.copy(&from, &mut into);
        assert_eq!(copied.of(&into), "user.slice");
        assert_eq!(Text::default().of(&into), "");
    }

    #[test]
    fn a_written_piece_is_kept_whole() {
        let long = "x".repeat(CARD_TEXT * 2);
        let mut text = "before".to_owned();
        let piece = Text::written(&mut text, |text| text.push_str(&long));
        assert_eq!(piece.of(&text), long);
        let copied = piece.copy(&text.clone(), &mut text);
        assert_eq!(copied.of(&text), long, "a copy is not cut either");
    }
}
