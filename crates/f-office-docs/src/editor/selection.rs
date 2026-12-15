//! The selection of an editor session: two places of the text of the document's source, the
//! anchor where the selection started and the focus where it ends, in either order.

use f_office::transaction::{EditPosition, EditRange, SourceDocument};

/// The caret or the selection of an editor session (**Selection**): the place where it started
/// (its anchor) and the place that moves when it grows (its focus), in either order. The caret
/// is a selection whose anchor and focus are one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Selection {
    /// Where the selection started.
    pub anchor: EditPosition,
    /// Where it ends, the place that moves when it grows.
    pub focus: EditPosition,
}

impl Selection {
    /// The selection from `anchor` to `focus`.
    #[must_use]
    pub const fn new(anchor: EditPosition, focus: EditPosition) -> Self {
        Self { anchor, focus }
    }

    /// The caret at `at`.
    #[must_use]
    pub const fn caret(at: EditPosition) -> Self {
        Self {
            anchor: at,
            focus: at,
        }
    }

    /// The selection of `range`, from its start to its end.
    #[must_use]
    pub const fn of(range: EditRange) -> Self {
        Self {
            anchor: range.start,
            focus: range.end,
        }
    }

    /// Whether the selection selects no text: its anchor and focus are one place of the text,
    /// on either side.
    #[must_use]
    pub fn is_collapsed(&self) -> bool {
        self.anchor.paragraph == self.focus.paragraph && self.anchor.offset == self.focus.offset
    }

    /// The text between the anchor and the focus of `source`, in the order of the text.
    #[must_use]
    pub fn range(&self, source: &SourceDocument) -> EditRange {
        source.range_between(self.anchor, self.focus)
    }
}
