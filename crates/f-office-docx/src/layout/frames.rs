//! Paragraphs in frames (`w:framePr`), which stand outside the text flow.

use f_office_units::{Edges, Length};

use crate::body::{Block, Paragraph, Section};
use crate::floating::WrapSides;
use crate::lines::Line;
use crate::params::{FRAME_NARROWEST_PIECE, NARROWEST_WRAP};
use crate::props::{Align, Anchor, FramePr, FrameWrap};

use super::floating::{Square, StartPastWrap};
use super::{Layout, PlacedLine, Previous, Resolved, decisions};

/// A frame's content and its place across: the section of one column whose margins are the
/// frame's sides, the frame's paragraphs as a story, the frame's left edge and width, and how
/// far left of the frame's box at its offset across its left edge lies
/// ([`decisions::frame_shift_left`]).
type Framed = (Section, Vec<Block>, (Length, Length), Length);

/// The box of a frame of the body on the page being filled, which the layout keeps to warn of
/// an overlap that Word would move apart.
#[derive(Clone, Debug)]
pub(super) struct FrameBox {
    /// The frame's edges on the page.
    edges: Edges<Length>,
    /// When the frame must not overlap other frames (`w:suppressOverlap`), the name of the part
    /// that sets it for its first paragraph that does.
    keeps_apart: Option<std::rc::Rc<f_office_warnings::Name>>,
    /// Whether the frame is a drop cap in the text.
    drop_cap: bool,
}

impl FrameBox {
    /// Whether the frame is a drop cap in the text that reaches down past `top`, the top of a
    /// line beside it.
    pub(super) fn drop_cap_beside(&self, top: Length) -> bool {
        self.drop_cap && self.edges.top <= top && top < self.edges.bottom
    }
}

/// The bottom of a frame whose content runs from `top` to `end`: the frame is as tall as `w:h`
/// when the height is exact, at least `w:h` otherwise, and else as its content.
fn frame_bottom(frame: FramePr, top: Length, end: Length) -> Length {
    match frame.height {
        Some((h, true)) => top + h,
        Some((h, false)) => end.max(top + h),
        None => end,
    }
}

/// The space between the lines of the paragraph before a frame at the text and the frame: the
/// whole space after that paragraph.
pub(super) fn frame_lead(previous: Option<&Previous>) -> Length {
    previous.map_or(Length::ZERO, |previous| previous.after)
}

/// Top edge of an upward frame wrap shape.
const fn upward_wrap_top(wrap: &super::UpwardShape) -> Length {
    match wrap {
        super::UpwardShape::Band(band) => band.top,
        super::UpwardShape::Square(square) => square.top,
    }
}

impl Layout<'_> {
    /// Lays out neighbor paragraphs with equal frame properties in one frame at its own
    /// place, without moving the flow. The paragraphs stack in the frame, which is as wide
    /// as `w:w` or as its widest paragraph.
    pub(super) fn frame_paragraphs(
        &mut self,
        (paragraphs, resolved): (&[&Paragraph], &[Resolved]),
        frame: FramePr,
        place: Option<Length>,
    ) {
        let (section, story, (left, width), shift) = self.framed(paragraphs, resolved, frame);
        let inner = self.frame_story(None, None);
        let part = std::rc::Rc::clone(&self.context.endnotes.part);
        self.warn_of_box_note_marks(paragraphs.iter().copied(), true, part.as_str());
        let height = |layout: &mut Self| {
            layout.layout_without_warnings(|layout| {
                layout
                    .story_in(&section, &story, Length::ZERO, inner.clone())
                    .1
            })
        };
        let top = self.frame_top(frame, place, height);
        // The frame's box, for the target that cuts its inline pictures there: at its offset
        // across, and from its top to its exact height, or else as low as its content.
        let quirks = self.context.quirks;
        let inside = decisions::inline_picture_cut(&quirks, || {
            let bottom = match frame.height {
                Some((h, true)) => top + h,
                _ => frame_bottom(frame, top, top + height(self)),
            };
            Some(Edges {
                left: left + shift,
                top,
                right: left + shift + width,
                bottom,
            })
        });
        // The box of the frame's last paragraph reaches down to the frame's top plus its
        // height, exact or at least, where the target draws it so.
        let height_bottom = frame.height.map(|(h, _)| top + h);
        let last_box = decisions::frame_last_box_bottom(&quirks, height_bottom)
            .zip(paragraphs.last())
            .map(|(reach, last)| super::LastBox {
                paragraph: last.id,
                reach,
                holder: super::LastBoxHolder::Frame,
            });
        let inner = self.frame_story(inside, last_box);
        // The last line of a frame with a height, exact or at least, sits by the room between
        // it and the frame's top plus that height.
        let device = self.device;
        let drop = |lines: &[PlacedLine]| {
            decisions::frame_last_line_drop(&quirks, &device, lines, height_bottom)
        };
        let (items, end, lines) =
            self.placed_story_dropping_last(&section, &story, top, inner, drop);
        self.items.extend(items);
        // The records of the frame's lines join the records of the story that holds the frame.
        self.output.placed.extend(lines);
        self.wrap_frame(frame, (left, width), (top, end));
        let frame_box = FrameBox {
            edges: Edges {
                left,
                top,
                right: left + width,
                bottom: frame_bottom(frame, top, end),
            },
            keeps_apart: resolved.iter().find_map(|resolved| {
                resolved
                    .props
                    .suppress_overlap
                    .as_ref()
                    .filter(|set| set.value)
                    .map(|set| set.part.clone())
            }),
            drop_cap: frame.drop_cap,
        };
        self.keep_frame_box(frame_box);
    }

    /// Keeps the box of a frame of the body's page, and warns once for the frame when it
    /// overlaps an earlier frame of the page and one of the two must not overlap other frames
    /// (`w:suppressOverlap`, ECMA-376 Part 1, 17.3.1.36): Word moves such a frame, and F-Office
    /// leaves it at its own place. The
    /// warning names the part that sets the setting for the frame, or else for the earlier
    /// frame. The frames of a story and of a table cell are not kept, as their wraps are not.
    fn keep_frame_box(&mut self, frame_box: FrameBox) {
        if self.column.cell.is_some() || self.story.is_some() {
            return;
        }
        let edges = frame_box.edges;
        let overlaps = |earlier: &Edges<Length>| {
            earlier.left < edges.right
                && edges.left < earlier.right
                && earlier.top < edges.bottom
                && edges.top < earlier.bottom
        };
        let part = self.frame_boxes.iter().find_map(|earlier| {
            overlaps(&earlier.edges)
                .then(|| {
                    frame_box
                        .keeps_apart
                        .as_ref()
                        .or(earlier.keeps_apart.as_ref())
                })
                .flatten()
                .cloned()
        });
        if let Some(part) = part {
            self.warn_of_feature(crate::Feature::FrameOverlap, part.as_str());
        }
        self.frame_boxes.push(frame_box);
    }

    /// How far below the flow the frame of `paragraphs` reaches when it stands at its place in
    /// the text: its height. `None` for a frame that hangs on the page or the margins, and for
    /// one with a distance down from its place (`w:y`), which stays on its page in Word.
    pub(super) fn frame_reach(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        frame: FramePr,
    ) -> Option<Length> {
        let moved = frame.y.is_some_and(|y| y != Length::ZERO);
        if moved || self.v_anchor(frame) != Anchor::Text {
            return None;
        }
        let (section, story, ..) = self.framed(paragraphs, resolved, frame);
        let inner = self.frame_story(None, None);
        let end = self.layout_without_warnings(|layout| {
            layout.story_in(&section, &story, Length::ZERO, inner).1
        });
        Some(frame_bottom(frame, Length::ZERO, end))
    }

    /// The story of a frame in this layout, whose box on the page is `inside` where it is
    /// known, and whose last paragraph's box reaches down to the frame's bottom as `last_box`
    /// says ([`super::StoryKind::Frame`]): the page numbers of a story inside it
    /// ([`Self::inner_numbers`]), with the number of the footnote that holds the frame. It
    /// copies the behavior from before the story kinds: the endnote number does not pass on, so
    /// an endnote mark in a frame of an endnote shows 1, an open case.
    fn frame_story(
        &self,
        inside: Option<Edges<Length>>,
        last_box: Option<super::LastBox>,
    ) -> super::Story {
        super::Story {
            kind: super::StoryKind::Frame { inside, last_box },
            numbers: super::StoryNumbers {
                note: self.footnote_label(),
                ..self.inner_numbers()
            },
        }
    }

    /// The content of the frame of `paragraphs` and its place across.
    fn framed(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        frame: FramePr,
    ) -> Framed {
        let (content, lines) = self.frame_content(paragraphs, resolved);
        let page = self.section.width;
        // A frame at the text lies across in the text column of its paragraph, in a section
        // of more than one column.
        let column = self
            .columns
            .get(self.column_index)
            .filter(|_| self.columns.len() > 1);
        let (area_left, area_right) = match (frame.h_anchor, column) {
            (Anchor::Page, _) => (Length::ZERO, page),
            (Anchor::Text, Some(&(left, width))) => (left, left + width),
            (Anchor::Margin | Anchor::Text, _) => (self.section.left, page - self.section.right),
        };
        // A frame without a width that holds more than one line is as wide as the text column
        // that it lies in in a section of more than one column, and else as its area.
        let fitted = if lines > 1 {
            match self.columns.get(self.column_index) {
                Some(&(_, column)) if self.columns.len() > 1 => column,
                _ => area_right - area_left,
            }
        } else {
            content + decisions::frame_fitted_room(&self.context.quirks)
        };
        let width = frame.width.unwrap_or(fitted);
        let x_align = frame
            .x_align
            .map(|align| align.on_page(self.current_page_is_even()));
        let (left, shift) = match (x_align, frame.x) {
            (Some(Align::Center), _) => (
                area_left + (area_right - area_left - width).div_toward_zero(2),
                Length::ZERO,
            ),
            (Some(Align::End | Align::Outside), _) => (area_right - width, Length::ZERO),
            (Some(Align::Start | Align::Inside), _) | (None, None) => (area_left, Length::ZERO),
            (None, Some(x)) => {
                let shift = decisions::frame_shift_left(&self.context.quirks);
                (area_left + x - shift, shift)
            }
        };
        // A frame's text lies in one column as wide as the frame, whatever columns the
        // section has.
        let mut section = self.section;
        section.left = left;
        section.right = page - left - width;
        section.columns = crate::body::Columns::default();
        let story: Vec<Block> = paragraphs
            .iter()
            .map(|paragraph| Block::Paragraph((*paragraph).clone()))
            .collect();
        (section, story, (left, width), shift)
    }

    /// The width that the content of a frame's paragraphs needs, and the number of their lines.
    /// The frame holds each line at the line's own place, so the indent of the first line,
    /// which is negative for a hanging indent, counts for the first line.
    fn frame_content(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
    ) -> (Length, usize) {
        let mut widest_paragraph = Length::ZERO;
        let mut count = 0;
        for (paragraph, resolved) in paragraphs.iter().zip(resolved) {
            let (lines, ..) = self.prepare(paragraph, resolved);
            let first = resolved.props.indent_first.unwrap_or(Length::ZERO);
            let starts = std::iter::once(first).chain(std::iter::repeat(Length::ZERO));
            let widest = lines
                .iter()
                .zip(starts)
                .map(|(line, start)| {
                    let width = if line.placed.is_empty() {
                        self.empty_mark_width(resolved)
                    } else {
                        line.width()
                    };
                    start + width
                })
                .max()
                .unwrap_or(Length::ZERO);
            let indents = resolved.props.indent_left.unwrap_or(Length::ZERO)
                + resolved.props.indent_right.unwrap_or(Length::ZERO);
            widest_paragraph = widest_paragraph.max(widest + indents);
            count += lines.len();
        }
        (widest_paragraph, count)
    }

    /// Builds a `Square` wrap for a `FrameWrap::Around` frame spanning `[left, right]` across and
    /// `[top, bottom]` down.
    fn frame_square(
        &self,
        (left, right): (Length, Length),
        (top, bottom): (Length, Length),
    ) -> Square {
        let narrowest = if self.settings.mode_rules.frames_take_narrow_pieces() {
            NARROWEST_WRAP
        } else {
            FRAME_NARROWEST_PIECE
        };
        Square {
            top,
            bottom,
            left,
            right,
            below: bottom,
            sides: Some(WrapSides::Both),
            line_steps: false,
            band_only: true,
            outline: None,
            narrowest,
            start_past: if self.uses_modern_floating_layout() {
                StartPastWrap::FirstLineIndent
            } else {
                StartPastWrap::Whole
            },
            table: false,
            anchor_order: None,
        }
    }

    /// Keeps the text of the page out of a frame that it flows around, by the frame's
    /// distances: beside it for `around`, and below it for `notBeside`. The frame is as tall as
    /// `w:h` when the height is exact, at least `w:h` otherwise, and else as its content.
    fn wrap_frame(
        &mut self,
        frame: FramePr,
        (left, width): (Length, Length),
        (top, end): (Length, Length),
    ) {
        if self.column.cell.is_some() {
            return;
        }
        // Body frames wrap the body. Margin-anchored header/footer frames wrap body text without
        // wrapping later paragraphs of the header/footer itself; text- and page-anchored
        // header/footer frames do not wrap body text. Nested stories (frames, text boxes,
        // footnotes) keep their frames to themselves.
        let body_only = match self.story.as_ref().map(|story| &story.kind) {
            None => false,
            Some(super::StoryKind::Header { .. } | super::StoryKind::Footer { .. }) => {
                if self.v_anchor(frame) != Anchor::Margin {
                    return;
                }
                true
            }
            Some(_) => return,
        };
        let bottom = frame_bottom(frame, top, end);
        let (h_space, v_space) = frame.spacing;
        let span = (left - h_space, left + width + h_space);
        let vertical = (top - v_space, bottom + v_space);
        let shape = match frame.wrap {
            // The text flows on both sides of a frame where there is room.
            FrameWrap::Around => super::UpwardShape::Square(self.frame_square(span, vertical)),
            FrameWrap::NotBeside => super::UpwardShape::Band(super::Band {
                top: vertical.0,
                bottom: vertical.1,
                left: span.0,
                right: span.1,
            }),
            FrameWrap::None => return,
        };
        if body_only {
            self.output.story_frame_wraps.push(shape);
        } else {
            match shape {
                super::UpwardShape::Square(square) => self.squares.push(square),
                super::UpwardShape::Band(band) => self.bands.push(band),
            }
        }
    }

    /// Whether `line`, which a wrap has `narrowed` or not, stands beside a drop cap in the text.
    /// Word counts the pieces of the paragraph's text again within the current 512-character
    /// chunk from the first glyph of the first line under a drop cap, where the line before
    /// stood `beside` it and `line` is not narrowed.
    pub(super) fn lines_under_drop_cap(
        &mut self,
        line: &Line,
        narrowed: bool,
        beside: bool,
    ) -> bool {
        if beside && !narrowed {
            let page = self.output.pages.len();
            let area = (page, self.column_index);
            let from = super::line::first_text_place(line);
            let page_from = if self.text_part.0.0 == page {
                self.text_part.1.0
            } else {
                from
            };
            self.text_part = (area, (page_from, from));
        }
        narrowed && self.frame_boxes.iter().any(|f| f.drop_cap_beside(self.y))
    }

    /// The top of a frame: `w:yAlign` puts it at the top, in the middle or at the bottom of
    /// its anchor area, the page or the margins, and otherwise `w:y` gives its distance from
    /// the anchor's top, for a frame at the text from `place` when the paragraph before it
    /// held one; a frame from the page or the margin lies [`decisions::frame_rise`] above it.
    fn frame_top(
        &mut self,
        frame: FramePr,
        place: Option<Length>,
        height: impl FnOnce(&mut Self) -> Length,
    ) -> Length {
        let (page, margin_top, margin_bottom) = self.vertical_page_margins();
        let v_anchor = self.v_anchor(frame);
        let area = match v_anchor {
            Anchor::Page => Some((Length::ZERO, page)),
            Anchor::Margin => Some((margin_top, page - margin_bottom)),
            Anchor::Text => None,
        };
        if let (Some(align), Some((top, bottom))) = (frame.y_align, area) {
            return match align {
                Align::Start | Align::Inside => top,
                Align::Center => top + (bottom - top - height(self)).div_toward_zero(2),
                Align::End | Align::Outside => bottom - height(self),
            };
        }
        let offset = frame.y.unwrap_or(Length::ZERO);
        let rise = decisions::frame_rise(&self.context.quirks, v_anchor);
        match v_anchor {
            Anchor::Page => offset - rise,
            Anchor::Margin => margin_top + offset - rise,
            // A frame at the text starts below the space after the paragraph before it, or at
            // the place that it held before that paragraph went below its band.
            Anchor::Text => place.unwrap_or_else(|| self.frame_text_place()) + offset,
        }
    }

    /// The place in the text of a frame after the paragraph laid out last: below its whole
    /// space after.
    pub(super) fn frame_text_place(&self) -> Length {
        self.y + frame_lead(self.previous.as_ref())
    }

    /// Lays out the paragraph at `index` of `paragraphs` with `lay`, and the paragraph again
    /// when the frames at the text right after it move its lines. Each such frame that wraps text
    /// (`notBeside` or `around`/`auto`) and reaches above its anchor (via `w:vSpace > 0` or
    /// `w:y < 0`) has a wrap (`Band` or `Square`) from its top less `w:vSpace`; when that wrap
    /// reaches above the paragraph's last line on the same page and column, the paragraph is laid
    /// out again with the wraps so far. Each frame whose wrap moves the lines keeps the place that
    /// the paragraph gave it before that wrap, and a later frame counts from the paragraph's lines
    /// after the wraps before it. A frame whose wrap moves none keeps its place too, and its wrap
    /// takes the lines that a later wrap moves into it; or, from the compatibility mode that
    /// `ModeRules::frame_without_band_follows_the_lines` names, it counts from the lines as all
    /// the wraps leave them. Before the compatibility mode that
    /// `ModeRules::frame_band_reaches_from_frame_top` names, the paragraph's last line reaches
    /// into a `notBeside` band with its space after.
    pub(super) fn before_frame_band(
        &mut self,
        (paragraphs, resolved): (&[&Paragraph], &[Resolved]),
        index: usize,
        mut lay: impl FnMut(&mut Self),
    ) {
        self.frame_places.clear();
        let in_body = self.column.cell.is_none() && self.story.is_none();
        if !in_body || self.frame_run(resolved, index + 1).is_none() {
            lay(self);
            return;
        }
        let mark = self.mark();
        let area = (self.output.pages.len(), self.column_index);
        lay(self);
        let mut wraps = Vec::new();
        let mut waiting = Vec::new();
        let mut places = Vec::new();
        let follows = self
            .settings
            .mode_rules
            .frame_without_band_follows_the_lines();
        let mut start = index + 1;
        while let Some((frame, end)) = self.frame_run(resolved, start) {
            if (self.output.pages.len(), self.column_index) != area {
                return;
            }
            let place = self.frame_text_place();
            let run = (
                paragraphs.get(start..end).unwrap_or_default(),
                resolved.get(start..end).unwrap_or_default(),
            );
            let wrap = self.wrap_before(run, frame, place);
            let reaches = wrap.as_ref().is_some_and(|w| upward_wrap_top(w) < self.y);
            if reaches || !follows {
                places.push((start, place));
            }
            if reaches {
                wraps.extend(wrap);
                self.relayout_with_frame_wraps(&mark, &mut wraps, &mut waiting, &mut lay);
            } else if !follows {
                waiting.extend(wrap);
            }
            start = end;
        }
        if !wraps.is_empty() {
            self.frame_places = places;
        }
    }

    /// Rewinds to `mark`, applies `wraps`, re-runs `lay`, and promotes any `waiting` wraps whose
    /// top the re-laid lines now cross.
    fn relayout_with_frame_wraps(
        &mut self,
        mark: &super::columns::Mark,
        wraps: &mut Vec<super::UpwardShape>,
        waiting: &mut Vec<super::UpwardShape>,
        lay: &mut impl FnMut(&mut Self),
    ) {
        loop {
            self.rewind(mark);
            for wrap in wraps.iter() {
                match wrap {
                    super::UpwardShape::Band(band) => self.bands.push(*band),
                    super::UpwardShape::Square(square) => self.squares.push(square.clone()),
                }
            }
            lay(self);
            let Some(at) = waiting.iter().position(|w| upward_wrap_top(w) < self.y) else {
                break;
            };
            wraps.push(waiting.swap_remove(at));
        }
    }

    /// The upward wrap (`Band` for `notBeside`, `Square` for `around`/`auto`) of the frame of the
    /// paragraphs `run`, at `place` in the text, when its wrap top reaches above `place`
    /// (`w:vSpace > 0` or `w:y < 0`).
    fn wrap_before(
        &mut self,
        (paragraphs, resolved): (&[&Paragraph], &[Resolved]),
        frame: FramePr,
        place: Length,
    ) -> Option<super::UpwardShape> {
        let offset = frame.y.unwrap_or(Length::ZERO);
        let (h_space, v_space) = frame.spacing;
        let reaches_up = frame.wrap != FrameWrap::None
            && (v_space > Length::ZERO || offset < Length::ZERO)
            && frame.y_align.is_none()
            && self.v_anchor(frame) == Anchor::Text;
        if !reaches_up {
            return None;
        }
        let (section, story, (left, width), _) = self.framed(paragraphs, resolved, frame);
        let inner = self.frame_story(None, None);
        let height = self.layout_without_warnings(|layout| {
            layout.story_in(&section, &story, Length::ZERO, inner).1
        });
        let top = place + offset;
        let reach = top - v_space;
        let bottom = frame_bottom(frame, top, top + height) + v_space;
        let span = (left - h_space, left + width + h_space);
        match frame.wrap {
            FrameWrap::NotBeside => {
                // Before the mode, the last line counts with the space after below it, which the
                // frame starts below: a band from the middle of that line takes that line alone.
                let last_line_middle = self
                    .output
                    .placed
                    .last()
                    .filter(|_| !self.settings.mode_rules.frame_band_reaches_from_frame_top())
                    .filter(|_| place > reach)
                    .map(|line| line.top + line.height.div_toward_zero(2));
                let band_top = last_line_middle.map_or(reach, |middle| reach.min(middle));
                Some(super::UpwardShape::Band(super::Band {
                    top: band_top,
                    bottom,
                    left: span.0,
                    right: span.1,
                }))
            }
            FrameWrap::Around => Some(super::UpwardShape::Square(
                self.frame_square(span, (reach, bottom)),
            )),
            FrameWrap::None => None,
        }
    }

    /// What a frame's place down is measured from. Omitted `w:vAnchor` defaults to `Anchor::Margin`
    /// (ECMA-376 Part 1, 17.3.1.11). In compatibility modes below 15, `Anchor::Margin` with no
    /// `w:yAlign` and zero (or omitted) `w:y` resolves to `Anchor::Text` (the paragraph's flow
    /// position), while explicit non-zero `w:y`, `w:yAlign`, or mode 15+ keep `Anchor::Margin`.
    pub(super) fn v_anchor(&self, frame: FramePr) -> Anchor {
        if frame.inline {
            return Anchor::Text;
        }
        let anchor = if frame.v_anchor_named {
            frame.v_anchor
        } else {
            Anchor::Margin
        };
        if anchor == Anchor::Margin
            && !self.uses_modern_floating_layout()
            && frame.y_align.is_none()
            && frame.y.unwrap_or(Length::ZERO) == Length::ZERO
        {
            Anchor::Text
        } else {
            anchor
        }
    }
}

#[cfg(test)]
mod tests {
    use f_office_units::{Edges, Length};

    use super::FrameBox;

    #[test]
    fn a_drop_cap_stands_beside_the_lines_whose_tops_it_reaches() {
        let pt = |points: i64| Length::from_points(points).expect("a length");
        let frame = |drop_cap| FrameBox {
            edges: Edges {
                left: pt(72),
                top: pt(100),
                right: pt(110),
                bottom: pt(140),
            },
            keeps_apart: None,
            drop_cap,
        };
        assert!(frame(true).drop_cap_beside(pt(100)));
        assert!(frame(true).drop_cap_beside(pt(127)));
        assert!(!frame(true).drop_cap_beside(pt(140)));
        assert!(!frame(true).drop_cap_beside(pt(90)));
        assert!(!frame(false).drop_cap_beside(pt(127)));
    }
}
