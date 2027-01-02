//! The box of the last paragraph of a frame with a height or of a text box, which the target
//! draws down to the bottom of the frame or of the text area when the paragraphs end above it
//! ([`super::super::decisions::frame_last_box_bottom`],
//! [`super::super::decisions::text_box_last_box_bottom`]): the paragraph leaves its box open when
//! it ends, and its story closes it at that bottom once its last line has its place
//! ([`Layout::close_last_box`]), so that a move of that line leaves the box where it is.

use f_office_paint::GroupClip;
use f_office_units::Length;

use crate::body::ParagraphId;
use crate::params::TURNED_BOX_CLIP_PAST;
use crate::props::{Border, ParaProps};

use super::super::{LastBox, LastBoxHolder, Layout};
use super::{DrawnLine, FillFrom, FillMeet, SidesFrom, drawn_edge, paragraph_fill};

/// The box of the last paragraph of a frame or a text box that the paragraph left open.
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
    /// How the fill meets the fill of the shaded paragraph right before.
    above: Option<FillMeet>,
    /// The bottom on which the box's bottom line lies and down to which its side lines and fill
    /// reach, and where a turned frame cuts the story.
    last: LastBox,
}

impl Layout<'_> {
    /// Leaves the box of the paragraph `paragraph` with `props` and the bottom line `bottom`
    /// open, its side lines and fill starting at `sides` and `fill` and the fill meeting the one
    /// above as `above` says, when the paragraph is the last of a story whose last box reaches
    /// down to a bottom ([`super::super::StoryKind::last_box`]), the paragraph has a box (a bottom
    /// line, a side line or a fill), and the box would end above that bottom, in a text box with
    /// the space after the paragraph as well. Says whether it left the box open.
    pub(super) fn leave_last_box_open(
        &mut self,
        (paragraph, props, bottom): (ParagraphId, &ParaProps, Option<Border>),
        (sides, fill, above): (SidesFrom, FillFrom, Option<&FillMeet>),
    ) -> bool {
        let Some(last) = self.story.as_ref().and_then(|story| story.kind.last_box()) else {
            return false;
        };
        let bottom = bottom.filter(|border| !border.is_none());
        let side_lines = props
            .borders()
            .is_some_and(|borders| borders.left.is_some() || borders.right.is_some());
        let boxed = bottom.is_some() || side_lines || paragraph_fill(props).is_some();
        let room = bottom.map_or(Length::ZERO, |border| border.space + border.total_width());
        let end = self.y + room;
        let in_text_box = last.holder != LastBoxHolder::Frame;
        let past = in_text_box && end + self.kept_after(props, true) > last.reach;
        if last.paragraph != paragraph || !boxed || end >= last.reach || past {
            return false;
        }
        if in_text_box {
            self.lengthen_last_bar(room);
        }
        self.open_last_box = Some(OpenLastBox {
            props: props.clone(),
            bottom,
            sides,
            fill,
            above: above.filter(|_| in_text_box).cloned(),
            last,
        });
        true
    }

    /// Closes the box of a last paragraph that the paragraph left open, at the bottom that it
    /// reaches down to: the bottom line's lines and gaps, each rounded down to whole dots, a line
    /// or a gap at least one dot, stack up from that bottom rounded to the nearest dot, in a text
    /// box above the line's shadow, and the side lines and the fill reach down to it. Gives the clip that cuts the story in a turned frame:
    /// down, the text area; across, [`TURNED_BOX_CLIP_PAST`] past the box's side lines.
    pub(in crate::layout) fn close_last_box(&mut self) -> Option<GroupClip> {
        let open = self.open_last_box.take()?;
        let reach = open.last.reach;
        let end = self.y;
        let bottom_line = open.bottom.and_then(|border| {
            let entry = self.open_box_line();
            let parts = self.drawn_parts(border);
            let width: Length = parts.iter().copied().sum();
            let shadow = if border.shadow && open.last.holder != LastBoxHolder::Frame {
                width
            } else {
                Length::ZERO
            };
            let inner = self.device.snap(reach) - shadow - width;
            let edges = self.border_edges(&open.props);
            self.stacked_lines(&parts, edges, inner, border);
            let drawn = entry.map(|(entry, first)| DrawnLine {
                entry,
                places: (first, self.items.len()),
            });
            drawn_edge(border, inner, drawn)
        });
        let fill_to = bottom_line.and_then(|line| self.device.fill_edge(line.inner));
        self.y = reach;
        self.side_lines(open.sides, &open.props, bottom_line);
        self.fill_paragraph(open.fill, (fill_to, open.above), &open.props);
        self.y = end;
        let LastBoxHolder::TurnedTextBox { top, bottom } = open.last.holder else {
            return None;
        };
        let borders = open.props.borders().unwrap_or_default();
        let past = |side: Option<Border>| {
            side.map_or(Length::ZERO, Border::total_width) + TURNED_BOX_CLIP_PAST
        };
        let (left, right) = self.border_edges(&open.props);
        let (left, right) = (left - past(borders.left), right + past(borders.right));
        Some(GroupClip::rect(left, top, right - left, bottom - top))
    }
}
