//! The work counters of the layout (**Work counter**): the layouts and the readings of the whole
//! body, the paragraphs, blocks and pages that the layout laid out, the page checkpoints that the
//! editable layout looked at and the text map lines that it read or moved, on the current
//! thread. They count only in the crate's tests and in a build with the feature `work-counters`,
//! which the tests that bound the work of an edit turn on; in every other build each count is a
//! no-op.

/// The work of the layout on the current thread since it started.
#[cfg(any(test, feature = "work-counters"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LayoutWork {
    /// The layouts of the body that started at its first block: each pass of a whole layout.
    pub whole_layouts: u64,
    /// The readings of the whole body of the source's current version by the editable layout.
    pub whole_reads: u64,
    /// The paragraphs that the layout laid out, of every story and at every depth.
    pub paragraphs_visited: u64,
    /// The blocks that the layout's walk stepped through, of every story and at every depth,
    /// and the blocks whose cached places the editable layout read or moved.
    pub blocks_visited: u64,
    /// The pages that the layout finished.
    pub pages_laid_out: u64,
    /// The page checkpoints that the editable layout looked at or moved.
    pub checkpoints_inspected: u64,
    /// The lines of a text map that were read, written or moved.
    pub text_map_entries_visited: u64,
}

#[cfg(any(test, feature = "work-counters"))]
thread_local! {
    static LAYOUT_WORK: std::cell::Cell<LayoutWork> = const {
        std::cell::Cell::new(LayoutWork {
            whole_layouts: 0,
            whole_reads: 0,
            paragraphs_visited: 0,
            blocks_visited: 0,
            pages_laid_out: 0,
            checkpoints_inspected: 0,
            text_map_entries_visited: 0,
        })
    };
}

/// The work of the layout on the current thread so far.
#[cfg(any(test, feature = "work-counters"))]
#[must_use]
pub fn layout_work() -> LayoutWork {
    LAYOUT_WORK.with(std::cell::Cell::get)
}

/// What one count adds to: one counter of the layout's work, a field of `LayoutWork` in a build
/// that counts.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Counter {
    WholeLayouts,
    WholeReads,
    ParagraphsVisited,
    BlocksVisited,
    PagesLaidOut,
    CheckpointsInspected,
    TextMapEntriesVisited,
}

/// Adds `amount` to `counter`.
#[inline]
pub(crate) fn count(counter: Counter, amount: usize) {
    #[cfg(any(test, feature = "work-counters"))]
    LAYOUT_WORK.with(|cell| {
        let mut work = cell.get();
        let total = match counter {
            Counter::WholeLayouts => &mut work.whole_layouts,
            Counter::WholeReads => &mut work.whole_reads,
            Counter::ParagraphsVisited => &mut work.paragraphs_visited,
            Counter::BlocksVisited => &mut work.blocks_visited,
            Counter::PagesLaidOut => &mut work.pages_laid_out,
            Counter::CheckpointsInspected => &mut work.checkpoints_inspected,
            Counter::TextMapEntriesVisited => &mut work.text_map_entries_visited,
        };
        *total = total.saturating_add(u64::try_from(amount).unwrap_or(u64::MAX));
        cell.set(work);
    });
    #[cfg(not(any(test, feature = "work-counters")))]
    let _ = (counter, amount);
}
