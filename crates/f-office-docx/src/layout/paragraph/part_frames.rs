//! The side lines and the shading of a paragraph that runs from one page or column onto the
//! next, where the target draws them on each part of the paragraph
//! ([`super::super::decisions::part_frame`]): the end of a page or a column draws them for the
//! part there, from its top down to the bottom of its last line, and the next part starts them
//! at the top of its column. So does the end of a cell's part, in a row that splits.

use crate::props::ParaProps;

use super::super::Layout;
use super::{FillFrom, SidesFrom, paragraph_fill};

/// The side lines and the shading of the paragraph being laid out, while its lines are laid
/// out, where the target draws them on each part of it.
#[derive(Clone, Debug)]
pub(in crate::layout) struct PartFrame {
    /// The paragraph's properties, which give its border and its shading.
    props: ParaProps,
    /// Where the side lines of the paragraph's first part start.
    sides: SidesFrom,
    /// Where the shading of the paragraph's first part starts.
    fill: FillFrom,
    /// The count of the placed lines of the layout when the part being filled started: a part
    /// that holds no line draws nothing.
    placed: usize,
    /// Whether a part of the paragraph was drawn before: the part being filled then starts at
    /// the top of its column.
    continued: bool,
}

impl Layout<'_> {
    /// Opens the part frame of the paragraph with `props` whose side lines and shading start
    /// at `sides` and `fill`, when the target draws them on each part of it and the paragraph
    /// lies in the body or in a cell of a row that splits and has a side line or shading. Says
    /// whether it opened one.
    pub(super) fn open_part_frame(
        &mut self,
        props: &ParaProps,
        (sides, fill): (SidesFrom, FillFrom),
    ) -> bool {
        let side_lines = props
            .borders()
            .is_some_and(|borders| borders.left.is_some() || borders.right.is_some());
        let framed = side_lines || paragraph_fill(props).is_some();
        let whole = self.column.cell.is_some() && self.filled_part().is_none();
        if !framed || whole || self.story.is_some() {
            return false;
        }
        let placed = self.output.placed.len();
        let frame = super::super::decisions::part_frame(&self.context.quirks, || PartFrame {
            props: props.clone(),
            sides,
            fill,
            placed,
            continued: false,
        });
        let opened = frame.is_some();
        self.open_frame = frame;
        opened
    }

    /// Draws the side lines and the shading of the part of the paragraph being laid out that
    /// the page or the column being filled holds, down to the cursor, the bottom of its last
    /// line there, when the paragraph has a part frame and the part holds a line. The next part
    /// starts them at the top of its column. The end of a page, of a column and of a part of a
    /// cell call it.
    pub(in crate::layout) fn close_frame_part(&mut self) {
        let Some(mut frame) = self.open_frame.take() else {
            return;
        };
        if self.output.placed.len() > frame.placed {
            let (sides, fill) = if frame.continued {
                self.continued_start()
            } else {
                (frame.sides, frame.fill)
            };
            let first = self.items.len();
            self.side_lines(sides, &frame.props, None);
            self.free_cell_borders(first);
            self.fill_paragraph(fill, (None, None), &frame.props);
            frame.continued = true;
            frame.placed = self.output.placed.len();
        } else if self.filled_part().is_some() {
            // The first line moves to the cell's next part, which lies on the same page of the
            // layout, so the page does not show that the start is no longer valid.
            frame.continued = true;
        }
        self.open_frame = Some(frame);
    }

    /// Where the side lines and the shading of the last part of a paragraph start: at `sides`
    /// and `fill`, where the paragraph started them, or at the top of the column when its part
    /// frame, which `framed` says it opened, drew a part before. Closes the part frame.
    pub(super) fn last_part_start(
        &mut self,
        (sides, fill): (SidesFrom, FillFrom),
        framed: bool,
    ) -> (SidesFrom, FillFrom) {
        let continued = framed && self.open_frame.take().is_some_and(|frame| frame.continued);
        if continued {
            self.continued_start()
        } else {
            (sides, fill)
        }
    }

    /// Where the side lines and the shading of a part after a paragraph's first start: at the
    /// top of the column or of the cell's part being filled, with no top line drawn there and the
    /// page's own fills.
    fn continued_start(&self) -> (SidesFrom, FillFrom) {
        let page = self.output.pages.len();
        let top = self.part_top().unwrap_or(self.column_top);
        ((page, top, None), (None, page, top))
    }
}
