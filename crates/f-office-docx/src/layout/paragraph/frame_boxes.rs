//! The box of the last paragraph of a frame with a height, which the target draws down to the
//! frame's bottom when the frame's paragraphs end above it
//! ([`super::super::decisions::frame_last_box_bottom`]): the paragraph leaves its box open when
//! it ends, and the frame closes it at its bottom once its last line has its place
//! ([`Layout::close_frame_last_box`]), so that a move of that line leaves the box where it is.

use f_office_units::Length;

use crate::body::ParagraphId;
use crate::props::{Border, ParaProps};

use super::super::{Layout, StoryKind};
use super::{DrawnLine, FillFrom, SidesFrom, drawn_edge, paragraph_fill};

/// The box of a frame's last paragraph that the paragraph left open.
#[derive(Clone, Debug)]
pub(in crate::layout) struct OpenLastBox {
    /// The paragraph's properties, which give its border and its shading.
    props: ParaProps,
    /// The bottom line of the paragraph's box, if it has one.
    bottom: Option<Border>,
    /// Where the side lines of the box start.
    sides: SidesFrom,
    /// Where the fill of the box starts.
    fill: FillFrom,
    /// The frame's bottom, on which the box's bottom line lies and down to which its side lines
    /// and fill reach.
    reach: Length,
}

impl Layout<'_> {
    /// Leaves the box of the paragraph `paragraph` with `props` and the bottom line `bottom`
    /// open, its side lines and fill starting at `sides` and `fill`, when the paragraph is the
    /// last of a frame whose box reaches down to the frame's bottom, the paragraph has a box (a
    /// bottom line, a side line or a fill), and the box would end above that bottom. Says
    /// whether it left the box open.
    pub(super) fn leave_frame_last_box_open(
        &mut self,
        (paragraph, props, bottom): (ParagraphId, &ParaProps, Option<Border>),
        (sides, fill): (SidesFrom, FillFrom),
    ) -> bool {
        let Some(StoryKind::Frame {
            last_box: Some((last, reach)),
            ..
        }) = self.story.as_ref().map(|story| &story.kind)
        else {
            return false;
        };
        let (last, reach) = (*last, *reach);
        let bottom = bottom.filter(|border| !border.is_none());
        let side_lines = props
            .borders()
            .is_some_and(|borders| borders.left.is_some() || borders.right.is_some());
        let boxed = bottom.is_some() || side_lines || paragraph_fill(props).is_some();
        let end =
            self.y + bottom.map_or(Length::ZERO, |border| border.space + border.total_width());
        if last != paragraph || !boxed || end >= reach {
            return false;
        }
        self.open_last_box = Some(OpenLastBox {
            props: props.clone(),
            bottom,
            sides,
            fill,
            reach,
        });
        true
    }

    /// Closes the box of a frame's last paragraph that the paragraph left open, at the frame's
    /// bottom: the bottom line's lines and gaps, each rounded down to whole dots, a line or a
    /// gap at least one dot, stack up from that bottom rounded to the nearest dot, and the side
    /// lines and the fill reach down to it.
    pub(in crate::layout) fn close_frame_last_box(&mut self) {
        let Some(open) = self.open_last_box.take() else {
            return;
        };
        let end = self.y;
        let bottom_line = open.bottom.and_then(|border| {
            let entry = self.open_box_line();
            let parts = self.drawn_parts(border);
            let width: Length = parts.iter().copied().sum();
            let inner = self.device.snap(open.reach) - width;
            let edges = self.border_edges(&open.props);
            self.stacked_lines(&parts, edges, inner, border);
            let drawn = entry.map(|(entry, first)| DrawnLine {
                entry,
                places: (first, self.items.len()),
            });
            drawn_edge(border, inner, drawn)
        });
        let fill_to = bottom_line.and_then(|line| self.device.fill_edge(line.inner));
        self.y = open.reach;
        self.side_lines(open.sides, &open.props, bottom_line);
        self.fill_paragraph(open.fill, (fill_to, None), &open.props);
        self.y = end;
    }
}
