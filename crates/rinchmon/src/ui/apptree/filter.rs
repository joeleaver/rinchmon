//! A tree's filter field, in its panel's header in Advanced mode: what is
//! typed into it, how many processes match, and the keys the panel hands
//! it. Typing anywhere in the panel goes into the field; Esc clears it.

use std::fmt;

use rinch::prelude::*;
use rinch::reactive::{Effect, untracked};

use super::TreeKind;
use crate::apptable::RowId;
use crate::apptree::Matches;
use crate::settings::Detail;
use crate::ui::Choices;

/// A tree's filter, shared by its panel's header and the tree: one each
/// for Load and Memory. With it, the row whose ⋯ menu is open: while one
/// is, the panel's keys are the menu's (Esc closes it), not the filter's.
#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct TreeFilter {
    /// The text in the field.
    pub(super) text: Signal<String>,
    /// How many running apps and processes match; `None` while no filter
    /// is on.
    pub(super) matching: Signal<Option<Matches>>,
    /// The row whose ⋯ menu is open, over the tree.
    pub(super) menu: Signal<Option<RowId>>,
    /// Whether the tree is in Simple mode, which has no filter.
    simple: Memo<bool>,
}

impl TreeFilter {
    /// The filter of the tree of `kind`: emptied whenever the tree is in
    /// Simple mode.
    pub(in crate::ui) fn new(kind: TreeKind) -> Self {
        let choices = use_context::<Choices>();
        let simple = Memo::new(move || {
            choices.settings.with(|settings| kind.detail(settings)) == Detail::Simple
        });
        let filter = Self {
            text: Signal::new(String::new()),
            matching: Signal::new(None),
            menu: Signal::new(None),
            simple,
        };
        Effect::new(move || {
            if simple.get() && !untracked(|| filter.text.with(String::is_empty)) {
                filter.text.set(String::new());
            }
        });
        filter
    }

    /// Whether a filter is on: there is text other than spaces.
    pub(super) fn is_on(self) -> bool {
        self.text.with(|text| !text.trim().is_empty())
    }
}

/// How many apps and processes match, as the header says it: each count
/// that isn't zero, apps first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Matching(Option<Matches>);

impl fmt::Display for Matching {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(Matches { apps, processes }) = self.0 else {
            return Ok(());
        };
        let counts = [(apps, "app", "apps"), (processes, "process", "processes")];
        let mut first = true;
        for (count, one, many) in counts {
            if count == 0 {
                continue;
            }
            if !first {
                f.write_str(" · ")?;
            }
            first = false;
            let noun = if count == 1 { one } else { many };
            write!(f, "{count} {noun}")?;
        }
        if first {
            f.write_str("no match")?;
        }
        Ok(())
    }
}

/// The filter field of a panel, for its header, and what the panel does
/// with a key: hands typing to the field, and clears it on Esc.
pub(in crate::ui) fn filter_field(
    filter: TreeFilter,
    scope: &mut RenderScope,
) -> (NodeHandle, impl Fn(&KeyEventData) -> bool + 'static) {
    let __scope = scope;
    let simple = filter.simple;
    let text = filter.text;
    let field = rsx! {
        input {
            class: "rinchmon-filter-field",
            placeholder: "Filter",
            "aria-label": "Filter apps and processes",
            spellcheck: "false",
            value: {move || text.get()},
            oninput: move |typed: String| text.set(typed),
        }
    };
    let keys = {
        let field = field.clone();
        move |key: &KeyEventData| on_key(filter, &field, key)
    };
    let header = rsx! {
        div {
            class: "rinchmon-filter",
            "data-shown": {move || if simple.get() { "false" } else { "true" }},
            {field}
            span { class: "rinchmon-filter-count", {move || Matching(filter.matching.get())} }
        }
    };
    (header, keys)
}

/// What the panel does with `key`, given to it or to anything in it;
/// whether it took the key. Esc clears the filter; a character typed
/// anywhere else in the panel goes on the end of the filter, Backspace
/// takes the last one off, and the field takes the keys after it.
fn on_key(filter: TreeFilter, field: &NodeHandle, key: &KeyEventData) -> bool {
    // A menu open over the tree hears the keys first: an element's handler
    // comes before the app-wide listener that closes the menu on Esc.
    if !key.is_down() || filter.simple.get() || filter.menu.with(Option::is_some) {
        return false;
    }
    if key.key == "Escape" {
        if filter.text.with(String::is_empty) {
            return false;
        }
        filter.text.set(String::new());
        return true;
    }
    if key.ctrl || key.alt || key.meta || key.target == Some(field.node_id()) {
        return false;
    }
    if key.key == "Backspace" {
        if filter.text.with(String::is_empty) {
            return false;
        }
        filter.text.update(|text| {
            text.pop();
        });
    } else {
        let Some(typed) = typed(&key.key) else {
            return false;
        };
        filter.text.update(|text| text.push(typed));
    }
    // Focused, the field puts its caret at the end of its text.
    field.focus();
    true
}

/// The character a key types, when it types one that can start a filter:
/// not a named key (`Enter`, `ArrowDown`), nor a space, which activates
/// what has the focus.
fn typed(key: &str) -> Option<char> {
    let mut chars = key.chars();
    let typed = chars.next()?;
    let one = chars.next().is_none();
    (one && !typed.is_control() && !typed.is_whitespace()).then_some(typed)
}

#[cfg(test)]
mod tests {
    use super::{Matches, Matching, typed};

    #[test]
    fn the_count_says_how_many_apps_and_processes_match() {
        let said = |apps, processes| Matching(Some(Matches { apps, processes })).to_string();
        assert_eq!(Matching(None).to_string(), "");
        assert_eq!(said(0, 0), "no match");
        assert_eq!(said(0, 1), "1 process");
        assert_eq!(said(0, 12), "12 processes");
        assert_eq!(said(1, 0), "1 app");
        assert_eq!(said(2, 5), "2 apps · 5 processes");
        assert_eq!(said(1, 1), "1 app · 1 process");
    }

    #[test]
    fn only_a_typed_character_starts_a_filter() {
        assert_eq!(typed("a"), Some('a'));
        assert_eq!(typed("É"), Some('É'));
        assert_eq!(typed("7"), Some('7'));
        assert_eq!(typed(" "), None);
        assert_eq!(typed("Enter"), None);
        assert_eq!(typed("ArrowDown"), None);
        assert_eq!(typed("\u{8}"), None);
        assert_eq!(typed(""), None);
    }
}
