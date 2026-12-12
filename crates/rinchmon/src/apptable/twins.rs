//! Telling apart the top-level rows of one name: separate launches of one
//! app, two apps whose desktop entries are named the same, or two groups
//! of processes headed by the same program, each a row of its own that
//! would otherwise read the same.

use super::AppTable;

/// What tells a row apart from another app's of the same name, after its
/// tag.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Twin {
    /// Nothing: no other app has its name (or none of them could be told
    /// apart).
    #[default]
    None,
    /// When its first process started, in seconds since the Unix epoch:
    /// `since 13:21`.
    Since(u64),
    /// Its first process's pid, where the start times do not tell it
    /// apart (two started in the same minute, or a start not known).
    Pid(u32),
}

impl AppTable {
    /// Marks each running app's row whose label another's has with what
    /// tells it apart: its start, as a time of day from `boot_time` (when
    /// the system booted, in seconds since the epoch), or its first
    /// process's pid when no other start shares its minute.
    pub(super) fn mark_twins(&mut self, boot_time: Option<u64>) {
        let mut order = std::mem::take(&mut self.scratch.twins);
        let mut marks = std::mem::take(&mut self.scratch.marks);
        order.clear();
        marks.clear();
        let mut next = self.first_app;
        while let Some(at) = next {
            let row = &self.rows[at as usize];
            if row.ended.is_none() {
                order.push(at);
            }
            next = row.next_sibling;
        }
        let (rows, text) = (&self.rows, &self.text);
        let label = |at: u32| rows[at as usize].label.of(text);
        order.sort_unstable_by(|&a, &b| label(a).cmp(label(b)));
        let start = |at: u32| {
            let started = rows[at as usize].card.started?;
            Some(boot_time? + started.as_secs())
        };
        let minute = |at: u32| start(at).map(|start| start / 60);
        for group in order.chunk_by(|&a, &b| label(a) == label(b)) {
            if group.len() < 2 {
                continue;
            }
            for &at in group {
                let shared = minute(at).is_none_or(|own| {
                    group
                        .iter()
                        .any(|&other| other != at && minute(other) == Some(own))
                });
                let twin = match (start(at), rows[at as usize].card.pid) {
                    (Some(since), _) if !shared => Twin::Since(since),
                    (_, Some(pid)) => Twin::Pid(pid),
                    _ => Twin::None,
                };
                marks.push((at, twin));
            }
        }
        for &(at, twin) in &marks {
            self.rows[at as usize].twin = twin;
        }
        self.scratch.twins = order;
        self.scratch.marks = marks;
    }
}

#[cfg(test)]
#[path = "twins_tests.rs"]
mod tests;
