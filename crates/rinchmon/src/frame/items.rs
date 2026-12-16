//! A collector's items (disks, interfaces, GPUs, sensor chips) kept in a
//! [`Frame`](super::Frame) and filled in place from each sample.
//!
//! An item's names are copied only when they change, into the strings it
//! already has, so a steady sample copies nothing and allocates nothing. A
//! [`generation`](Items::generation) counts the changes to the list itself:
//! an item that comes or goes, or a name that changes. The window remakes
//! what it shows of a list only when that number moves.

use rinchmon_probe::Unavailable;

/// One value, or why it is missing: `Err(None)` when it is simply not
/// reported.
pub type Reading = Result<f64, Option<Unavailable>>;

/// What an item is called: everything about it that does not change from
/// one sample to the next.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Head {
    /// What tells it apart from the others of its kind: the kernel's name
    /// for it (`nvme0n1`, `eno1`, `card1`, `hwmon3`, `/dev/zram0`).
    pub key: String,
    /// What the hardware or driver calls it, when it says: a disk's model,
    /// a GPU's driver, a sensor chip's name. Empty when there is none.
    pub label: String,
    /// More about it, when there is more: a GPU's PCI id. Empty otherwise.
    pub extra: String,
    /// Where it is, when that is not its key and a stable name for its
    /// sensors needs it: a GPU's PCI slot (`0000:03:00.0`), which
    /// [`Present::gpu`](rinchmon_probe::names::Present::gpu) names it by.
    /// Empty otherwise, and for a GPU not on PCI or whose slot could not be
    /// read.
    pub slot: String,
    /// What people call it, when that is known: a GPU's marketing name,
    /// a drive sensor chip's disks (`nvme0n1`). Empty otherwise.
    pub name: String,
    /// Why its type could not be read, for a disk or an interface whose
    /// type is unknown; `None` when it is known.
    pub unknown: Option<Unavailable>,
}

impl Clone for Head {
    fn clone(&self) -> Self {
        let mut head = Self::default();
        head.clone_from(self);
        head
    }

    /// Copies into the strings `self` already has.
    fn clone_from(&mut self, source: &Self) {
        self.key.clone_from(&source.key);
        self.label.clone_from(&source.label);
        self.extra.clone_from(&source.extra);
        self.slot.clone_from(&source.slot);
        self.name.clone_from(&source.name);
        self.unknown = source.unknown;
    }
}

/// One item and its values at this sample.
#[derive(Debug, Default, PartialEq)]
pub struct Item<T> {
    /// What it is.
    pub head: Head,
    /// Its values.
    pub values: T,
}

impl<T: Clone> Clone for Item<T> {
    fn clone(&self) -> Self {
        Self {
            head: self.head.clone(),
            values: self.values.clone(),
        }
    }

    /// Copies into the buffers `self` already has.
    fn clone_from(&mut self, source: &Self) {
        self.head.clone_from(&source.head);
        self.values.clone_from(&source.values);
    }
}

/// A collector's items, in its order.
#[derive(Debug, PartialEq)]
pub struct Items<T> {
    /// The items. Kept through a failure of their collector, so what shows
    /// them stays, and shows the gap; their values are then "not read".
    pub list: Vec<Item<T>>,
    /// Why the collector failed at this sample; `None` when it did not.
    pub why: Option<Unavailable>,
    /// Moves when an item comes or goes or one's head changes.
    pub generation: u64,
}

impl<T: Clone> Clone for Items<T> {
    fn clone(&self) -> Self {
        Self {
            list: self.list.clone(),
            why: self.why,
            generation: self.generation,
        }
    }

    /// Copies into the items `self` already has: a steady copy allocates
    /// nothing.
    fn clone_from(&mut self, source: &Self) {
        self.list.clone_from(&source.list);
        self.why = source.why;
        self.generation = source.generation;
    }
}

impl<T> Default for Items<T> {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            why: None,
            generation: 0,
        }
    }
}

impl<T: Default> Items<T> {
    /// Brings the list up to `from`: each source item fills the item at
    /// its place, through `fill`, which writes its head and values and says
    /// whether the head changed. Items past the source's end go.
    ///
    /// A failed collector keeps the list's heads, so what shows them stays
    /// and shows the gap, but drops their values: nothing read before the
    /// failure is shown as current. `why` says why.
    pub fn fill<S>(
        &mut self,
        from: Result<impl Iterator<Item = S>, Unavailable>,
        fill: impl FnMut(S, &mut Item<T>) -> bool,
    ) {
        match from {
            Ok(sources) => {
                self.why = None;
                if fill_vec(&mut self.list, sources, fill) {
                    self.generation += 1;
                }
            }
            Err(reason) => {
                // Once, as the collector starts failing: each item's
                // default is "not read", and the generation tells whatever
                // is built from the values to look again.
                if self.why.is_none() {
                    for item in &mut self.list {
                        item.values = T::default();
                    }
                    self.generation += 1;
                }
                self.why = Some(reason);
            }
        }
    }
}

impl<T> Items<T> {
    /// The item whose key is `key`.
    #[must_use]
    pub fn find(&self, key: &str) -> Option<&Item<T>> {
        self.list.iter().find(|item| item.head.key == key)
    }
}

/// Writes `new` into `old` if they differ, reusing `old`'s buffer; whether
/// it did.
pub fn set_str(old: &mut String, new: &str) -> bool {
    if old == new {
        return false;
    }
    old.clear();
    old.push_str(new);
    true
}

/// Writes `parts`, joined by `", "`, into `old` if that differs from what
/// it holds, reusing its buffer; whether it did. Nothing is joined to
/// compare, so an unchanged list allocates nothing.
pub fn set_joined<S: AsRef<str>>(old: &mut String, parts: &[S]) -> bool {
    if is_joined(old, parts) {
        return false;
    }
    old.clear();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            old.push_str(", ");
        }
        old.push_str(part.as_ref());
    }
    true
}

/// Whether `text` is `parts` joined by `", "`.
fn is_joined<S: AsRef<str>>(text: &str, parts: &[S]) -> bool {
    let mut rest = text;
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            let Some(after) = rest.strip_prefix(", ") else {
                return false;
            };
            rest = after;
        }
        let Some(after) = rest.strip_prefix(part.as_ref()) else {
            return false;
        };
        rest = after;
    }
    rest.is_empty()
}

/// Writes `new` into `old` if they differ; whether it did.
pub fn set<T: PartialEq>(old: &mut T, new: T) -> bool {
    if *old == new {
        return false;
    }
    *old = new;
    true
}

/// A sensor's name and reading.
#[derive(Debug, PartialEq)]
pub struct Labelled {
    /// What the driver calls it (`Tctl`, `edge`, `Composite`), or `temp`
    /// and its number when it gives no name.
    pub label: String,
    /// Its reading.
    pub value: Reading,
    /// Its own limit: its critical limit, or else its maximum, in the
    /// reading's unit. `Err(None)` when the driver reports none, or none
    /// has been read yet: nothing is guessed in its place.
    pub limit: Reading,
}

impl Labelled {
    /// Its reading as a share of its own limit: `None` when it has no
    /// reading, or no limit above zero.
    #[must_use]
    pub fn share(&self) -> Option<f64> {
        let limit = self.limit.ok().filter(|limit| *limit > 0.0)?;
        Some(self.value.ok()? / limit)
    }
}

impl Clone for Labelled {
    fn clone(&self) -> Self {
        Self {
            label: self.label.clone(),
            value: self.value,
            limit: self.limit,
        }
    }

    /// Copies into the string `self` already has.
    fn clone_from(&mut self, source: &Self) {
        self.label.clone_from(&source.label);
        self.value = source.value;
        self.limit = source.limit;
    }
}

impl Default for Labelled {
    fn default() -> Self {
        Self {
            label: String::new(),
            value: Err(None),
            limit: Err(None),
        }
    }
}

/// Fills `into` from `from`, one entry per source, through `fill`, which
/// writes an entry and says whether its label changed; whether any label
/// changed or an entry came or went.
pub fn fill_vec<S, T: Default>(
    into: &mut Vec<T>,
    from: impl Iterator<Item = S>,
    mut fill: impl FnMut(S, &mut T) -> bool,
) -> bool {
    let mut changed = false;
    let mut count = 0;
    for source in from {
        if count == into.len() {
            into.push(T::default());
            changed = true;
        }
        changed |= fill(source, &mut into[count]);
        count += 1;
    }
    if count < into.len() {
        into.truncate(count);
        changed = true;
    }
    changed
}
