//! Floating drawings, laid out at their anchored place without moving the text flow.

use std::collections::HashSet;

use f_office_drawingml::custom::OutOfRange;
use f_office_drawingml::shape::{CompoundLine, ShapeLook};
use f_office_drawingml::{Feature as DrawingMlFeature, Warning as DrawingMlWarning};
use f_office_paint::{Group, GroupClip, GroupPlaces, Item, Turn};
use f_office_units::scale::DRAWING_WHOLE;
use f_office_units::{Edges, Length};
use f_office_warnings::Name;

use crate::body::{Block, Content, Paragraph, ParagraphId, Section};
use crate::floating::{
    DrawingMarkup, Floating, InsetEdge, PageArea, Position, Relative, Room, TextAnchor, TextPath,
    TextTurn, Wrap, WrapSides,
};
use crate::grid::Rounding;
use crate::lines::Line;
use crate::params::{COMPOUND_LINE_THICK_PARTS, NARROWEST_WRAP};
use crate::props::Align;
use crate::quirks::Quirks;

use super::decisions::SolidPaint;
use super::output::BodyArea;
use super::table::{DOWN, Places, TurnedImages, UP, turn_item, turn_lines};
use super::{Layout, PlacedLine, TurnedGlyphs, decisions, text_path};

impl Layout<'_> {
    /// In compatibility modes below 15, the horizontal shift of `positionH relativeFrom="column"`
    /// when the anchor line lies beside a left-side wrapped object in the body or a table cell
    /// (including a table cell inside a header/footer story): the object's wrap edge from the
    /// column's left edge, or zero when no matching left-side wrap meets the anchor band, in
    /// mode 15+, or in a non-cell header/footer/textbox story.
    pub(super) fn legacy_column_wrap_edge(
        &self,
        line: Option<&Line>,
        last: bool,
        props: &crate::props::ParaProps,
        mark: Option<crate::text::FaceIndex>,
        before_order: usize,
    ) -> Length {
        if self.uses_modern_floating_layout()
            || (self.story.is_some() && self.column.cell.is_none())
            || self.squares.is_empty()
        {
            return Length::ZERO;
        }
        let Some(line) = line else {
            return Length::ZERO;
        };
        let size = self.line_box_of(line, (mark, last), props);
        let span = LineWrap {
            top: self.y,
            band: self.wrap_band(&size),
            step: size.step(),
            before: self.own_space_before,
            after: Length::ZERO,
        };
        match self.beside_matching(
            span,
            (Length::ZERO, self.column.width),
            Length::ZERO,
            Some(before_order),
        ) {
            Some(Beside::Line(piece, ..)) => piece.edge.unwrap_or(Length::ZERO),
            _ => Length::ZERO,
        }
    }

    /// Indices of floating drawings in `paragraph` that wait for the line holding their anchor
    /// mark on one of `lines` after the first: those recorded in `later`, those placed from their
    /// line, and wrapped drawings whose placement from `top` would overflow the current page.
    fn waiting_drawings(
        &mut self,
        paragraph: &Paragraph,
        (top, lines): (Length, &[Line]),
        later: &[usize],
    ) -> Vec<usize> {
        let can_defer = !self.page_has_no_line();
        let marks: Vec<usize> = lines.iter().skip(1).flat_map(anchor_marks).collect();
        marks
            .into_iter()
            .filter(|&index| {
                later.contains(&index)
                    || floatings(paragraph).nth(index).is_some_and(|drawing| {
                        self.waits_for_line(drawing)
                            || (can_defer && self.single_drawing_overflows_page(drawing, top))
                    })
            })
            .collect()
    }

    /// Forecasts the wrap bands and boxes that `paragraph`'s non-waiting wrapped floating drawings
    /// would add on the current page when placed from `top`, without mutating page items, wrap
    /// state, or floating ordinals.
    pub(super) fn forecast_paragraph_wraps(
        &mut self,
        paragraph: &Paragraph,
        (top, lines, props, mark): (
            Length,
            &[Line],
            &crate::props::ParaProps,
            Option<crate::text::FaceIndex>,
        ),
        later: &[usize],
    ) -> (Vec<super::Band>, Vec<Square>) {
        if floatings(paragraph).all(|drawing| drawing.wrap.is_none()) {
            return (Vec::new(), Vec::new());
        }
        let waiting = self.waiting_drawings(paragraph, (top, lines), later);
        let para_order = self.output.found.legacy_para_seq + 1;
        let column_shift =
            self.legacy_column_wrap_edge(lines.first(), lines.len() == 1, props, mark, para_order);
        let saved_notes = self.output.margin_notes.len();
        let mut upward_offset = 0usize;
        let (mut bands, mut squares) = (Vec::new(), Vec::new());
        for (index, drawing) in floatings(paragraph).enumerate() {
            if waiting.contains(&index) || drawing.wrap.is_none() {
                continue;
            }
            if let Some(shape) =
                self.forecast_one_wrap(drawing, (top, column_shift), &mut upward_offset)
            {
                match shape {
                    super::UpwardShape::Band(band) => bands.push(band),
                    super::UpwardShape::Square(square) => squares.push(square),
                }
            }
        }
        self.output.margin_notes.truncate(saved_notes);
        (bands, squares)
    }

    /// Forecasts the wrap shape of one wrapped body drawing at `paragraph` without mutating layout
    /// wrap state or `body_floatings`.
    fn forecast_one_wrap(
        &mut self,
        drawing: &Floating,
        (paragraph, column_shift): (Length, Length),
        upward_offset: &mut usize,
    ) -> Option<super::UpwardShape> {
        let pinned = if drawing.v.from.follows_text() {
            let ordinal = self.body_floatings + *upward_offset;
            *upward_offset += 1;
            let page = self.output.pages.len();
            let earlier = self
                .story_earlier_wraps
                .as_deref()
                .unwrap_or(&self.context.earlier.wraps);
            earlier
                .upward
                .iter()
                .find(|u| u.ordinal == ordinal && u.page == page)
                .cloned()
        } else {
            None
        };
        if let Some(pinned) = pinned {
            return Some(pinned.wrap);
        }
        let (size, x, y, _, _) = self.floating_geometry(drawing, paragraph, column_shift);
        let height = self.drawn_height(drawing, size, (x, y));
        self.floating_wrap_shape(drawing, (x, y, size, height), None)
            .map(|(_, shape)| shape)
    }

    /// Legacy horizontal shift for unwrapped (`wrapNone`) column-relative drawings anchored in
    /// `paragraph`: in compatibility modes below 15, unwrapped drawings also see same-paragraph
    /// left-side wrapped squares regardless of XML order, while wrapped drawings only see wraps
    /// from earlier paragraphs.
    fn unwrapped_column_shift(
        &mut self,
        paragraph: &Paragraph,
        (top, lines, props, mark): (
            Length,
            &[Line],
            &crate::props::ParaProps,
            Option<crate::text::FaceIndex>,
        ),
        (drawings, para_order, column_shift): (&[usize], usize, Length),
    ) -> Length {
        if self.uses_modern_floating_layout()
            || (self.story.is_some() && self.column.cell.is_none())
        {
            return Length::ZERO;
        }
        let has_unwrapped_col = floatings(paragraph).enumerate().any(|(index, d)| {
            !drawings.contains(&index) && d.wrap.is_none() && d.h.from == Relative::Column
        });
        if !has_unwrapped_col {
            return column_shift;
        }
        let saved_squares = self.squares.len();
        let saved_notes = self.output.margin_notes.len();
        let mut upward_offset = 0usize;
        for (index, drawing) in floatings(paragraph).enumerate() {
            if drawings.contains(&index) || drawing.wrap.is_none() {
                continue;
            }
            if let Some(super::UpwardShape::Square(mut square)) =
                self.forecast_one_wrap(drawing, (top, column_shift), &mut upward_offset)
            {
                square.anchor_order = Some(para_order);
                self.squares.push(square);
            }
        }
        self.output.margin_notes.truncate(saved_notes);
        let shift = self.legacy_column_wrap_edge(
            lines.first(),
            lines.len() == 1,
            props,
            mark,
            para_order + 1,
        );
        self.squares.truncate(saved_squares);
        shift
    }

    /// Lays out the floating drawings that a paragraph anchors, with the paragraph's top at
    /// `top`, but those that wait for the line of their anchor mark on one of its `lines` after
    /// the first: each drawing placed down from its line on a target that counts from the line's
    /// top, and each of `later`, drawings placed down from the paragraph whose anchor an earlier
    /// layout of the paragraph found on a later page than its first line. The line that holds
    /// the mark places each of them ([`Self::floating_on_line`]).
    pub(super) fn floating(
        &mut self,
        paragraph: &Paragraph,
        (top, lines, props, mark): (
            Length,
            &[Line],
            &crate::props::ParaProps,
            Option<crate::text::FaceIndex>,
        ),
        later: &[usize],
    ) -> Waiting {
        let para_order = self.output.found.next_legacy_para();
        let column_shift =
            self.legacy_column_wrap_edge(lines.first(), lines.len() == 1, props, mark, para_order);
        let drawings = self.waiting_drawings(paragraph, (top, lines), later);
        let unwrapped_shift = self.unwrapped_column_shift(
            paragraph,
            (top, lines, props, mark),
            (&drawings, para_order, column_shift),
        );
        let mut placed_any = false;
        for (index, drawing) in floatings(paragraph).enumerate() {
            if !drawings.contains(&index) {
                let shift = if drawing.wrap.is_none() {
                    unwrapped_shift
                } else {
                    column_shift
                };
                self.place_floating(drawing, top, para_order, shift);
                placed_any = true;
            }
        }
        Waiting {
            top,
            drawings,
            placed_any,
            part: ((self.output.pages.len(), self.column_index), top),
            para_order,
        }
    }

    /// Lays out the drawings of `waiting` whose anchor mark the line of `lines` with the index
    /// `index` holds, and takes them out of `waiting`. When any such drawing overflows the current
    /// page from its origin on a non-empty page, breaks to the next column or page first so the
    /// anchor line and its drawing stay together, returning whether it broke.
    pub(super) fn floating_on_line(
        &mut self,
        paragraph: &Paragraph,
        (lines, index, props, mark): (
            &[Line],
            usize,
            &crate::props::ParaProps,
            Option<crate::text::FaceIndex>,
        ),
        waiting: &mut Waiting,
    ) -> bool {
        let Some(line) = lines.get(index).filter(|_| !waiting.drawings.is_empty()) else {
            return false;
        };
        let here = (self.output.pages.len(), self.column_index);
        if waiting.part.0 != here {
            waiting.part = (here, self.y);
        }
        let broke = self.waiting_line_overflows(paragraph, (line, index), waiting);
        if broke {
            self.own_space_before = self.leave_column(self.own_space_before);
            waiting.part = ((self.output.pages.len(), self.column_index), self.y);
        }
        let column_shift = self.legacy_column_wrap_edge(
            Some(line),
            index + 1 == lines.len(),
            props,
            mark,
            waiting.para_order,
        );
        let unwrapped_shift = self.legacy_column_wrap_edge(
            Some(line),
            index + 1 == lines.len(),
            props,
            mark,
            waiting.para_order + 1,
        );
        let top = if index == 0 { waiting.top } else { self.y };
        for mark in anchor_marks(line) {
            let Some(at) = waiting.drawings.iter().position(|&wait| wait == mark) else {
                continue;
            };
            waiting.drawings.swap_remove(at);
            if let Some(drawing) = floatings(paragraph).nth(mark) {
                let from = if drawing.v.from == Relative::Paragraph {
                    waiting.part.1
                } else {
                    top
                };
                let shift = if drawing.wrap.is_none() {
                    unwrapped_shift
                } else {
                    column_shift
                };
                self.place_floating(drawing, from, waiting.para_order, shift);
            }
        }
        broke
    }

    /// Whether any waiting drawing anchored on `line` at `index` overflows the current page from
    /// its vertical origin on a non-empty page.
    fn waiting_line_overflows(
        &mut self,
        paragraph: &Paragraph,
        (line, index): (&Line, usize),
        waiting: &Waiting,
    ) -> bool {
        if self.page_has_no_line() {
            return false;
        }
        let top = if index == 0 { waiting.top } else { self.y };
        anchor_marks(line).any(|mark| {
            waiting.drawings.contains(&mark)
                && floatings(paragraph).nth(mark).is_some_and(|drawing| {
                    let from = if drawing.v.from == Relative::Paragraph {
                        waiting.part.1
                    } else {
                        top
                    };
                    self.single_drawing_overflows_page(drawing, from)
                })
        })
    }

    /// Whether a drawing waits for the line that holds its anchor: it is placed down from its
    /// line on a target that counts from the line's top.
    pub(super) fn waits_for_line(&self, drawing: &Floating) -> bool {
        decisions::line_top_drawing(&self.context.quirks, || drawing.v.from == Relative::Line)
            .unwrap_or(false)
    }

    /// Whether a drawing leaves a mark where it is anchored: it waits for the line that holds
    /// its anchor, or it is placed down from its paragraph, whose layout finds the page of its
    /// anchor by the mark.
    pub(super) fn marks_anchor(&self, drawing: &Floating) -> bool {
        self.waits_for_line(drawing) || drawing.v.from == Relative::Paragraph
    }

    /// Whether the anchor of a drawing placed down from a paragraph of the body can stand on a
    /// later page than the paragraph's first line: one of its `lines` after the first holds
    /// the anchor mark of such a drawing.
    pub(super) fn may_anchor_later(&self, paragraph: &Paragraph, lines: &[Line]) -> bool {
        self.story.is_none()
            && self.column.cell.is_none()
            && lines
                .iter()
                .skip(1)
                .flat_map(anchor_marks)
                .any(|index| from_paragraph(paragraph, index))
    }

    /// Whether an earlier pass found that the wrap of one of the paragraph's drawings moved the
    /// paragraph to a page after the one being filled. Then the paragraph starts the next
    /// page: it does not go back to the page that has room for it again without the wrap.
    pub(super) fn held_for_wrap(&self, paragraph: &Paragraph) -> bool {
        let earlier = &self.context.earlier.wraps.held;
        let (mut next_band, mut next_square) = (
            self.output.found.bands.len(),
            self.output.found.squares.len(),
        );
        let mut held = false;
        for drawing in floatings(paragraph).filter(|drawing| early_wrap(drawing)) {
            let (at, pages) = match drawing.wrap {
                Some(Wrap::TopAndBottom { .. }) => (&mut next_band, &earlier.bands),
                Some(Wrap::Beside { .. }) => (&mut next_square, &earlier.squares),
                None => continue,
            };
            held |= pages
                .get(*at)
                .is_some_and(|page| *page > self.output.pages.len());
            *at += 1;
        }
        held
    }

    /// Whether a drawing anchored in a table cell is laid out inside its cell: always in
    /// compatibility mode 15+ (`uses_modern_floating_layout`), and in earlier modes only when
    /// `layoutInCell` is set.
    fn lays_out_in_cell(&self, drawing: &Floating) -> bool {
        self.column.cell.is_some()
            && (drawing.cell_layout == crate::floating::CellLayout::InCell
                || self.uses_modern_floating_layout())
    }

    /// The place down of a drawing whose position down is `drawing.v`, and the cell's text top
    /// that it counts from, or none. In a table cell laid out inside the cell, a drawing placed
    /// from the margins by an offset (or from any page/margin area on a target with
    /// `CellDrawingBounds::InsideCell`) counts from the cell's text top, and one aligned down
    /// from a page or margin area lies at the cell's text top on that target.
    fn cell_down(&self, drawing: &Floating) -> (Position, Option<Length>) {
        let position = drawing.v;
        if !self.lays_out_in_cell(drawing) {
            return (position, None);
        }
        let inside_cell = decisions::aligns_at_cell_top(&self.context.quirks);
        let area = match position.from {
            Relative::Area(PageArea::Margin) => true,
            Relative::Area(_) => inside_cell,
            _ => false,
        };
        let by_offset = area && position.align.is_none() && position.share.is_none();
        let at_cell_top = self.on_cells_first_page()
            && inside_cell
            && matches!(position.from, Relative::Area(_))
            && position.align.is_some();
        let cell_top = self.cell_top.filter(|_| by_offset || at_cell_top);
        let position = if at_cell_top {
            Position {
                from: Relative::Area(PageArea::Margin),
                align: Some(Align::Start),
                ..position
            }
        } else if cell_top.is_some() {
            Position {
                from: Relative::Area(PageArea::Margin),
                ..position
            }
        } else {
            position
        };
        (position, cell_top)
    }

    /// Where a drawing of `size` that its place puts at `(x, y)` lies: in a table cell laid out
    /// inside the cell, inside the cell where the target keeps a drawing that wraps text there,
    /// using its turned visual box and `wp:effectExtent` (`left`, `right`, `top`).
    fn in_cell(
        &self,
        drawing: &Floating,
        (x, y): (Length, Length),
        size: Size,
    ) -> (Length, Length) {
        if !self.lays_out_in_cell(drawing) {
            return (x, y);
        }
        let (quirks, wraps) = (&self.context.quirks, drawing.wrap.is_some());
        let eff = drawing.effect;
        let (vis_width, vis_height) =
            visual_size(drawing, size).unwrap_or((size.width, size.height));
        let x_off = (size.width - vis_width).div_toward_zero(2);
        let y_off = (size.height - vis_height).div_toward_zero(2);
        let x = self.cell_sides.map_or(x, |sides| {
            let vis_left = decisions::cell_drawing_left(
                quirks,
                (x + x_off, vis_width),
                ((sides.0 + eff.left, sides.1 - eff.right), wraps),
            );
            vis_left - x_off
        });
        let top = self.cell_top.filter(|_| self.on_cells_first_page());
        let y = top.map_or(y, |top| {
            let vis_top = decisions::cell_drawing_top(quirks, y + y_off, (top + eff.top, wraps));
            vis_top - y_off
        });
        (x, y)
    }

    /// Whether the layout is in a table cell, in its part on the row's first page: where the
    /// row splits, the cell's text top bounds no drawing on a later page.
    fn on_cells_first_page(&self) -> bool {
        self.cell_top.is_some() && self.filled_part().is_none_or(|part| part == 0)
    }

    /// Resolves a floating drawing's fitted size, clamped `(x, y)` corner, page height, and
    /// whether it was positioned from a table cell's text top.
    fn floating_geometry(
        &mut self,
        drawing: &Floating,
        paragraph: Length,
        column_shift: Length,
    ) -> (Size, Length, Length, Length, bool) {
        let s = self.section;
        // A drawing in a story, such as a header, counts from the page that the story is on;
        // there a drawing without wrapping also ends the margins above the page's footnotes,
        // and one that wraps the text does not.
        let (p, notes, section_bottom) = match self.page {
            Some(page) if drawing.wrap.is_none() => (page, self.story_notes, self.story_margins.1),
            Some(page) => (page, Length::ZERO, self.story_margins.1),
            None => {
                let (frame, notes) = self.body_margins(drawing);
                (frame, notes, s.bottom)
            }
        };
        let horizontal = areas(s.width, s.left, s.right);
        let vertical = areas(p.height, p.top, p.bottom + notes);
        let size_vertical = Areas {
            end_margin: (p.height - section_bottom, p.height),
            ..vertical
        };
        let quirks = &self.context.quirks;
        let (size, inset) = sized(quirks, drawing, &horizontal, &size_vertical);
        let size = self.fitted(drawing, size);
        let Edges {
            left,
            top,
            right,
            bottom,
        } = self.aligned_effect(drawing, size);
        let (position, across) = self.across(drawing, horizontal, column_shift);
        let x = place(
            quirks,
            position,
            (size.width, left, right),
            inset.0,
            &across,
            self.column.left,
            drawing.written_in == crate::floating::DrawingMarkup::Vml,
        );
        let (place_down, cell_top) = self.cell_down(drawing);
        let down = match cell_top {
            Some(top) => Areas {
                text: (top, vertical.text.1),
                ..vertical
            },
            None => vertical,
        };
        let place_height = if place_down.align.is_some() {
            self.drawn_height(drawing, size, (x, Length::ZERO))
        } else {
            size.height
        };
        let y = place(
            quirks,
            place_down,
            (place_height, top, bottom),
            inset.1,
            &down,
            paragraph,
            drawing.written_in == crate::floating::DrawingMarkup::Vml,
        );
        // In compatibility modes below 15, a drawing aligned across and placed down by an offset
        // lies the top of its effect extent below the offset's place.
        let y = if !self.uses_modern_floating_layout()
            && decisions::aligned_effect_top(quirks, drawing.vml_shadow.is_some())
            && drawing.h.align.is_some()
            && place_down.align.is_none()
        {
            y + top
        } else {
            y
        };
        let (x, y) = self.in_cell(drawing, (x, y), size);
        let x = self.within_page_width(drawing, x, size, s.width);
        let y = self.below_top_margin(drawing, y, size, paragraph);
        (size, x, y, p.height, cell_top.is_some())
    }

    fn place_floating(
        &mut self,
        drawing: &Floating,
        paragraph: Length,
        para_order: usize,
        column_shift: Length,
    ) {
        let (size, x, y, page_height, from_cell) =
            self.floating_geometry(drawing, paragraph, column_shift);
        let (upward, pinned) = self.upward_wrap_slot(drawing);
        let y = pinned.as_ref().map_or(y, |p| p.y);
        // A text box that fits its text keeps the text out of its side and extends its cell down
        // to the bottom of the fitted box.
        let height = self.drawn_height(drawing, size, (x, y));
        self.lower_cell_floor(drawing, y + height, from_cell);
        self.record_floating_wrap(
            drawing,
            (x, y, size, height, paragraph),
            (upward, pinned),
            para_order,
        );
        let (x, y) = sideways_fitted_place(drawing, (x, y), size.height, height);
        self.show_floating((drawing, size), (x, y), (self.section.width, page_height));
    }

    /// Whether this layout is filling a header or footer story.
    pub(super) fn is_header_or_footer_story(&self) -> bool {
        matches!(
            self.story.as_ref().map(|story| &story.kind),
            Some(super::StoryKind::Header { .. } | super::StoryKind::Footer { .. })
        )
    }

    /// Allocates the upward-wrap slot (body, mode-15+ header/footer, or table cell) for a wrapped
    /// paragraph- or line-anchored drawing and returns any pinned pass-1 placement on the current
    /// page, story, or cell.
    fn upward_wrap_slot(
        &mut self,
        drawing: &Floating,
    ) -> (Option<(bool, usize)>, Option<super::UpwardWrap>) {
        if !drawing.v.from.follows_text() || drawing.wrap.is_none() {
            return (None, None);
        }
        let in_body = self.column.cell.is_none() && self.story.is_none() && self.page.is_none();
        let in_modern_hf = self.column.cell.is_none()
            && self.is_header_or_footer_story()
            && self.uses_modern_floating_layout();
        if in_body || in_modern_hf {
            let ordinal = self.body_floatings;
            self.body_floatings += 1;
            let page = self.output.pages.len();
            let earlier = self
                .story_earlier_wraps
                .as_deref()
                .unwrap_or(&self.context.earlier.wraps);
            let pinned = earlier
                .upward
                .iter()
                .find(|u| u.ordinal == ordinal && u.page == page)
                .cloned();
            return (Some((false, ordinal)), pinned);
        }
        if self.column.cell.is_some() {
            let ordinal = self.cell_floatings;
            self.cell_floatings += 1;
            let pinned = self
                .cell_upward_earlier
                .iter()
                .find(|u| u.ordinal == ordinal)
                .cloned();
            return (Some((true, ordinal)), pinned);
        }
        (None, None)
    }

    /// Builds the wrap band or box for a wrapped `drawing` placed at `(x, y)` with `size` and
    /// drawn `height`, returning its wrap top and shape when the drawing produces a wrap.
    fn floating_wrap_shape(
        &self,
        drawing: &Floating,
        (x, y, size, height): (Length, Length, Size, Length),
        anchor_order: Option<usize>,
    ) -> Option<(Length, super::UpwardShape)> {
        let band_height = decisions::band_height(&self.context.quirks, height);
        match drawing.wrap {
            Some(Wrap::TopAndBottom { above, below }) => {
                let band = self.top_and_bottom_band(
                    drawing,
                    (x, y, size.width, band_height),
                    (above, below),
                )?;
                Some((band.top, super::UpwardShape::Band(band)))
            }
            Some(Wrap::Beside {
                distances,
                sides,
                polygon,
            }) => {
                // Lines flow beside the bounds of a wrap polygon, but a line without room
                // beside the drawing goes below its box, or beside a tight or through wrap
                // where the target puts it.
                let has_polygon = polygon.is_some();
                let line_steps = polygon
                    .and_then(|polygon| decisions::stepped_lines(&self.context.quirks, polygon))
                    .is_some();
                let polygon = polygon.unwrap_or_default();
                // Beside the outline a line takes the sides that the wrap names, as beside a
                // square wrap; beside the bounds of a polygon that is not its bounds, the
                // widest free piece.
                let follows_outline = drawing.outline.is_empty()
                    || decisions::wrap_outline(&self.context.quirks, ()).is_some();
                let sides = sides.filter(|_| follows_outline);
                let below = y + band_height + distances.bottom;
                // A polygon that is not a rectangle keeps the lines out of its outline on each
                // line's band where the target follows the outline.
                let grid = decisions::polygon_grid(&self.context.quirks);
                let outline = Some(&drawing.outline)
                    .filter(|points| !points.is_empty())
                    .and_then(|points| decisions::wrap_outline(&self.context.quirks, points))
                    .map(|points| {
                        Outline::on_page(points, (x, y), (size.width, size.height), grid)
                            .with_distances(distances)
                    });
                let (top, bottom, left, right) = match (drawing.polygon_bounds, grid) {
                    (Some(bounds), Some(_)) => (
                        y - distances.top + scale_polygon_coord(bounds.top, band_height, grid),
                        y + scale_polygon_coord(bounds.bottom, band_height, grid)
                            + distances.bottom,
                        x - distances.left + scale_polygon_coord(bounds.left, size.width, grid),
                        x + scale_polygon_coord(bounds.right, size.width, grid) + distances.right,
                    ),
                    _ => (
                        y - distances.top + polygon.top,
                        below - polygon.bottom,
                        x - distances.left + polygon.left,
                        x + size.width + distances.right - polygon.right,
                    ),
                };
                let square = Square {
                    top,
                    bottom,
                    left,
                    right,
                    below: below.max(bottom),
                    sides,
                    line_steps,
                    band_only: has_polygon,
                    outline,
                    narrowest: NARROWEST_WRAP,
                    start_past: StartPastWrap::FirstLineIndent,
                    table: false,
                    anchor_order,
                };
                Some((square.top, super::UpwardShape::Square(square)))
            }
            None => None,
        }
    }

    /// Records the wrap band or box of `drawing`, reusing an upward-wrap already loaded at the
    /// start of the page/cell when `pinned` is present, and noting any paragraph- or line-anchored
    /// wrap whose top reaches above its anchor (`paragraph`) for the next pass.
    fn record_floating_wrap(
        &mut self,
        drawing: &Floating,
        (x, y, size, height, paragraph): (Length, Length, Size, Length, Length),
        (upward, pinned): (Option<(bool, usize)>, Option<super::UpwardWrap>),
        para_order: usize,
    ) {
        if let Some(pinned) = pinned {
            if matches!(upward, Some((false, _))) {
                self.output.found.upward.push(pinned);
            }
            return;
        }
        // A drawing placed from the page or its margins lies where it lies whatever the text
        // before its anchor does, so a later pass keeps that text out of its wrap too.
        let body = self.column.cell.is_none() && self.story.is_none() && self.page.is_none();
        let early = early_wrap(drawing) && self.column.cell.is_none();
        let page = (self.output.pages.len(), early);
        let earlier = self
            .story_earlier_wraps
            .as_deref()
            .unwrap_or(&self.context.earlier.wraps);
        let shape = self.floating_wrap_shape(
            drawing,
            (x, y, size, height),
            (body || self.column.cell.is_some()).then_some(para_order),
        );
        let new_early = match &shape {
            Some((_, super::UpwardShape::Band(band))) => keep_wrap(
                page,
                *band,
                &mut self.bands,
                &mut self.output.found.bands,
                &earlier.bands,
            ),
            Some((_, super::UpwardShape::Square(square))) => keep_wrap(
                page,
                square.clone(),
                &mut self.squares,
                &mut self.output.found.squares,
                &earlier.squares,
            ),
            None => false,
        };
        let legacy_body = body && !self.uses_modern_floating_layout();
        if new_early && legacy_body {
            self.output.found.note_legacy_reflow(page.0, para_order);
        }
        if let (Some((in_cell, ordinal)), Some((wrap_top, wrap))) = (upward, shape) {
            self.note_upward_wrap(
                in_cell,
                ordinal,
                (y, wrap_top, paragraph),
                wrap,
                (legacy_body, para_order),
            );
        }
    }

    /// Notes a paragraph- or line-anchored wrap that reaches above its anchor (`wrap_top <
    /// paragraph`) when earlier content exists in the same column or table cell, and in
    /// compatibility modes below 15 also tracks non-upward body wraps for pinning when a later
    /// or same-paragraph reflow occurs on the same page.
    fn note_upward_wrap(
        &mut self,
        in_cell: bool,
        ordinal: usize,
        (y, wrap_top, paragraph): (Length, Length, Length),
        wrap: super::UpwardShape,
        (legacy_body, para_order): (bool, usize),
    ) {
        if wrap_top >= paragraph {
            if !in_cell && legacy_body {
                let entry = super::UpwardWrap {
                    page: self.output.pages.len(),
                    ordinal,
                    y,
                    wrap,
                };
                self.output.found.note_legacy_candidate(para_order, entry);
            }
            return;
        }
        if in_cell {
            if self.cell_top.is_some_and(|ct| paragraph > ct) {
                self.cell_upward_found.push(super::UpwardWrap {
                    page: 0,
                    ordinal,
                    y,
                    wrap,
                });
            }
        } else if paragraph > self.column_top {
            let page = self.output.pages.len();
            self.output.found.upward.push(super::UpwardWrap {
                page,
                ordinal,
                y,
                wrap,
            });
            if legacy_body {
                self.output.found.note_legacy_reflow(page, para_order);
            }
        }
    }

    /// The size of a text box whose body does not wrap: as wide as its widest line with its
    /// insets and the margins of its preset's text rectangle in a box of `size`, rounded up to
    /// a whole twip; its left edge and height stay. Another drawing keeps `size`.
    fn fitted(&mut self, drawing: &Floating, size: Size) -> Size {
        let body_turned = body_turn(drawing.text_turn).is_some();
        if !drawing.fits_width || drawing.blocks.is_empty() || body_turned {
            return size;
        }
        // The lines are measured in the text box's own story, as the box lays them out. In a
        // header or footer, Word fits the box width once on the first page of the section slot
        // and reuses that width on later pages of the section.
        let section = decisions::text_box_section(&self.context.quirks, self.section);
        let mut story = self.text_box_story(drawing, None, None, false);
        if let Some(fit_page) = story.numbers.fit_page {
            story.numbers.page = fit_page;
        }
        let widest = self.layout_without_warnings(|layout| {
            let mut inner = layout.story_layout(&section, &[], Length::ZERO, story);
            drawing
                .blocks
                .iter()
                .filter_map(|block| match block {
                    Block::Paragraph(paragraph) => {
                        let resolved = inner.resolve(paragraph);
                        Some(inner.unbroken_width(paragraph, &resolved))
                    }
                    Block::Table(_) => None,
                })
                .max()
                .unwrap_or(Length::ZERO)
        });
        let insets = self.text_insets(drawing, size);
        Size {
            width: (widest + insets.left + insets.right).up_to_whole(Length::UNITS_PER_TWIP),
            ..size
        }
    }

    /// The story of the text box `drawing` in this layout, whose automatic text takes the
    /// drawing's text color, whose lines take the SmartArt rule where it is a SmartArt shape,
    /// whose frame `turn` turns onto the page where its body turns its text, and whose text
    /// area on the page is `inside` where it is known: the page numbers of a story inside it
    /// ([`Self::inner_numbers`]) and no footnote number. It copies the behavior from before the
    /// story kinds: a footnote mark in a text box of a footnote shows 1, an open case.
    fn text_box_story(
        &self,
        drawing: &Floating,
        turn: Option<(Turn, TurnedGlyphs)>,
        inside: Option<Edges<Length>>,
        in_group: bool,
    ) -> super::Story {
        super::Story {
            kind: super::StoryKind::TextBox {
                text_color: drawing.text_color,
                turn,
                box_text: drawing.box_text,
                inside,
                in_group,
                fits_width: drawing.fits_width,
                last_box: None,
            },
            numbers: self.inner_numbers(),
        }
    }

    /// The story `story` of the text box `drawing`, held as `holder` says, whose last block is a
    /// paragraph whose box reaches down to `area_bottom`, the bottom of the text area moved down
    /// with the text by the text anchor, on a target that draws it so
    /// ([`decisions::text_box_last_box_bottom`]). The text of a SmartArt shape keeps its boxes.
    fn with_last_box(
        &self,
        mut story: super::Story,
        drawing: &Floating,
        (area_bottom, holder): (Length, super::LastBoxHolder),
    ) -> super::Story {
        if drawing.box_text == crate::floating::BoxText::Paragraphs
            && let super::StoryKind::TextBox { last_box, .. } = &mut story.kind
            && let Some(crate::body::Block::Paragraph(last)) = drawing.blocks.last()
        {
            *last_box = decisions::text_box_last_box_bottom(
                &self.context.quirks,
                self.settings.mode_rules,
                (drawing.fits_text, area_bottom),
            )
            .map(|reach| super::LastBox {
                paragraph: last.id,
                reach,
                holder,
            });
        }
        story
    }

    /// Draws a floating drawing with its box of `size`, whose top left corner is at `x` and `y`
    /// on a page of `page` width and height, behind the text, in front of it, or in its table
    /// cell.
    fn show_floating(
        &mut self,
        (drawing, size): (&Floating, Size),
        (x, y): (Length, Length),
        page: (Length, Length),
    ) {
        // A box whose edges lie beyond the range of a length is left out with a warning. No file
        // gives one today: every length that a reader takes lies within `Length::FILE_LIMIT`,
        // and the edges are sums of a few of them.
        let Some(bounds) = Edges::placed(x, y, size.width, size.height) else {
            self.skip_out_of_range(kind_of(drawing), drawing);
            return;
        };
        // A target may leave out a drawing that lies wholly outside the page; one that reaches
        // into the page is drawn.
        if !self.device.draws_object(bounds, page) {
            return;
        }
        // The parts of a drawing group lie at their offsets from the group's corner.
        let items = self.draw_sized((drawing, size), x, y);
        // A floating drawing lies behind the text or in front of it on its page. Only one
        // without a wrap lies behind the text, under the paragraph fills; one that wraps the
        // text lies in front of it, whatever `behindDoc` says. In a table cell it stays among
        // the cell's items, which the cell's row can move or split; one in front of the text
        // still lies above all the page's items.
        let behind = drawing.behind && drawing.wrap.is_none();
        if self.column.cell.is_some() {
            self.cell_drawing(items, !behind);
        } else if behind {
            self.behind
                .extend(items.into_iter().map(|item| (drawing.stack, item)));
        } else {
            self.front
                .extend(items.into_iter().map(|item| (drawing.stack, item)));
        }
    }

    /// Lowers the bottoms that a table cell's content reaches down to, while a cell is laid
    /// out, to the bottom `bottom` of a drawing that is placed from its paragraph, or from the
    /// cell's top (`from_cell`): the bottom of the drawings that wrap text (extending row height;
    /// including bottom wrap/effect distance in modern layout), and that of all of them (for
    /// center/bottom vertical alignment, always including bottom wrap/effect distance).
    fn lower_cell_floor(&mut self, drawing: &Floating, bottom: Length, from_cell: bool) {
        if !drawing.v.from.follows_text() && !from_cell {
            return;
        }
        let wrap_below = match drawing.wrap {
            Some(Wrap::TopAndBottom { below, .. }) => below + drawing.vml_wrap_pad.1,
            Some(Wrap::Beside { distances, .. }) => distances.bottom,
            None => drawing.effect.bottom,
        };
        let align_bottom = bottom + wrap_below;
        let row_bottom = match drawing.wrap {
            Some(_) if self.uses_modern_floating_layout() => Some(align_bottom),
            Some(_) => Some(bottom),
            None => None,
        };
        self.cell_floor = self
            .cell_floor
            .map(|floor| floor.lowered_by(row_bottom, align_bottom));
    }

    /// The margins from which a floating drawing of the body places itself down the page, and
    /// the height of the footnotes that it keeps above their end. A drawing outside a table cell
    /// that counts from the margins or their areas takes, where the target counts from the
    /// body's area, the area of the page being filled, below a header and above a footer that
    /// reach past the margins and above the page's footnotes, whether it wraps the text or not;
    /// every other drawing takes the section's margins. The footnotes are those that the pass
    /// before found on the page, or in a first pass those placed so far, which the pass records
    /// so that a pass that took other footnotes than its page holds asks for one more.
    fn body_margins(&mut self, drawing: &Floating) -> (Section, Length) {
        let s = self.section;
        let from_margins = matches!(
            drawing.v.from,
            Relative::Area(PageArea::Margin | PageArea::StartMargin | PageArea::EndMargin)
        );
        if self.story.is_some() || self.column.cell.is_some() || !from_margins {
            return (s, Length::ZERO);
        }
        let index = self.output.pages.len();
        let notes = if self.uses_modern_floating_layout() {
            self.context
                .earlier
                .note_heights
                .of(index)
                .unwrap_or_else(|| self.notes_height())
        } else {
            Length::ZERO
        };
        let margins = BodyArea {
            top: s.top,
            end: s.height - s.bottom,
            notes: Length::ZERO,
        };
        let body = BodyArea {
            top: self.page_top(index),
            end: self.body_bottom_of(index),
            notes,
        };
        let area = decisions::story_margin_area(&self.context.quirks, margins, body);
        if area == body {
            self.output.margin_notes.push((index, notes));
        }
        let frame = Section {
            top: area.top,
            bottom: s.height - area.end,
            ..s
        };
        (frame, area.notes)
    }

    /// The left edge of a drawing at `x` with `size`, clamped inside `page_width` (including its
    /// `wp:effectExtent`) when the drawing lies in the body and text wraps around it. A shape
    /// turned by a quarter turn clamps its turned visual width rather than its unrotated extent.
    fn within_page_width(
        &self,
        drawing: &Floating,
        x: Length,
        size: Size,
        page_width: Length,
    ) -> Length {
        let wraps = drawing.wrap.is_some();
        let body = self.page.is_none() && self.column.cell.is_none();
        if !wraps || !body {
            return x;
        }
        let Some((vis_width, _)) = visual_size(drawing, size) else {
            return x;
        };
        let eff = drawing.effect;
        let offset = (size.width - vis_width).div_toward_zero(2);
        let vis_left = x + offset;
        let clamped = vis_left
            .min(page_width - vis_width - eff.right)
            .max(eff.left);
        clamped - offset
    }

    /// Whether this document uses the Word 2013+ (compatibility mode 15) floating-drawing layout
    /// rules (`keeps_drawings_below_top_margin`).
    pub(super) fn uses_modern_floating_layout(&self) -> bool {
        self.settings.mode_rules.keeps_drawings_below_top_margin()
    }

    /// Whether this document emulates Word 97 floating shape wrapping (`w:shapeLayoutLikeWW8`
    /// in compatibility modes below 15).
    fn uses_ww8_shape_layout(&self) -> bool {
        self.settings.shape_layout_like_ww8 == crate::styles::ShapeLayoutLikeWw8::On
            && !self.uses_modern_floating_layout()
    }

    /// Computes the wrap band of a `Wrap::TopAndBottom` floating drawing, adding stroked VML
    /// pixel-grid padding unless Word 97 shape layout (`w:shapeLayoutLikeWW8` before mode 15) is
    /// active, and returning `None` for an empty band under Word 97 shape layout.
    fn top_and_bottom_band(
        &self,
        drawing: &Floating,
        (x, y, width, band_height): (Length, Length, Length, Length),
        (above, below): (Length, Length),
    ) -> Option<super::Band> {
        let ww8 = self.uses_ww8_shape_layout();
        let (pad_top, pad_bottom) = if ww8 {
            (Length::ZERO, Length::ZERO)
        } else {
            drawing.vml_wrap_pad
        };
        let band = super::Band {
            top: y - above - pad_top,
            bottom: y + band_height + below + pad_bottom,
            left: x,
            right: x + width,
        };
        (!ww8 || band.bottom > band.top).then_some(band)
    }

    /// Whether one wrapped paragraph-following `drawing` overflows the current page from `origin`.
    fn single_drawing_overflows_page(&mut self, drawing: &Floating, origin: Length) -> bool {
        if self.page.is_some()
            || self.column.cell.is_some()
            || self.story.is_some()
            || drawing.wrap.is_none()
            || !drawing.v.from.follows_text()
        {
            return false;
        }
        let page = self.output.pages.len();
        let modern = self.uses_modern_floating_layout();
        let bottom_limit = if modern {
            self.body_bottom_of(page)
        } else {
            self.section.height
        };
        let horizontal = areas(self.section.width, self.section.left, self.section.right);
        let saved_notes = self.output.margin_notes.len();
        let over = self.drawing_overflows_page(drawing, origin, bottom_limit, modern, &horizontal);
        self.output.margin_notes.truncate(saved_notes);
        over
    }

    /// Whether any wrapped floating drawing anchored on the first line of `paragraph` (placed from
    /// its paragraph or line, excluding `later` anchors and drawings anchored on lines after the
    /// first) would overflow the vertical bottom limit at `paragraph_top` and require clamping
    /// above `paragraph_top`, pushing the anchor paragraph and its drawing to the next page.
    pub(super) fn floating_overflows_page(
        &mut self,
        paragraph: &Paragraph,
        resolved: &super::Resolved,
        lines: Option<&[Line]>,
        paragraph_top: Length,
    ) -> bool {
        if self.page.is_some() || self.column.cell.is_some() || self.story.is_some() {
            return false;
        }
        let later = self.context.earlier.later_anchors.of(paragraph.id);
        let overflowing: Vec<usize> = floatings(paragraph)
            .enumerate()
            .filter_map(|(index, drawing)| {
                (!later.contains(&index)
                    && self.single_drawing_overflows_page(drawing, paragraph_top))
                .then_some(index)
            })
            .collect();
        if overflowing.is_empty() {
            return false;
        }
        let prepared;
        let lines = if let Some(lines) = lines {
            lines
        } else {
            prepared = self
                .prepare_with(paragraph, resolved, self.drops_leading_break_space())
                .0;
            &prepared
        };
        let on_later_line: Vec<usize> = lines.iter().skip(1).flat_map(anchor_marks).collect();
        overflowing.iter().any(|idx| !on_later_line.contains(idx))
    }

    /// Whether one wrapped paragraph-following `drawing` overflows `bottom_limit` and forces its
    /// anchor paragraph onto the next page.
    fn drawing_overflows_page(
        &mut self,
        drawing: &Floating,
        paragraph_top: Length,
        bottom_limit: Length,
        modern: bool,
        horizontal: &Areas,
    ) -> bool {
        if drawing.wrap.is_none() || !drawing.v.from.follows_text() {
            return false;
        }
        let (p, notes) = self.body_margins(drawing);
        let vertical = areas(p.height, p.top, p.bottom + notes);
        let quirks = &self.context.quirks;
        let (size, inset) = sized(quirks, drawing, horizontal, &vertical);
        let size = self.fitted(drawing, size);
        let Edges {
            left,
            top,
            right,
            bottom,
        } = self.aligned_effect(drawing, size);
        let y = place(
            quirks,
            drawing.v,
            (size.height, top, bottom),
            inset.1,
            &vertical,
            paragraph_top,
            drawing.written_in == crate::floating::DrawingMarkup::Vml,
        );
        let Some((vis_width, vis_height)) = visual_size(drawing, size) else {
            return false;
        };
        let offset = (size.height - vis_height).div_toward_zero(2);
        let ceiling = bottom_limit - vis_height - drawing.effect.bottom;
        if y + offset <= ceiling || ceiling >= paragraph_top {
            return false;
        }
        if modern {
            return true;
        }
        let x = place(
            quirks,
            drawing.h,
            (size.width, left, right),
            inset.0,
            horizontal,
            self.column.left,
            drawing.written_in == crate::floating::DrawingMarkup::Vml,
        );
        let x = self.within_page_width(drawing, x, size, self.section.width);
        self.wrap_blocks_column(drawing, x, size.width, vis_width)
    }

    /// Whether `drawing`'s wrap leaves no horizontal room in the current column for text beside it.
    fn wrap_blocks_column(
        &self,
        drawing: &Floating,
        x: Length,
        width: Length,
        vis_width: Length,
    ) -> bool {
        let Some(wrap) = drawing.wrap else {
            return false;
        };
        match wrap {
            Wrap::TopAndBottom { .. } => true,
            Wrap::Beside {
                distances, sides, ..
            } => {
                // A polygon that is not its bounds counts both sides.
                let sides = sides.filter(|_| drawing.outline.is_empty());
                let offset = (width - vis_width).div_toward_zero(2);
                let wrap_left = x + offset - distances.left;
                let wrap_right = x + offset + vis_width + distances.right;
                let left_room = wrap_left - self.column.left;
                let right_room = self.column.left + self.column.width - wrap_right;
                match sides {
                    Some(WrapSides::Left) => left_room <= Length::ZERO,
                    Some(WrapSides::Right) => right_room <= Length::ZERO,
                    Some(WrapSides::Both | WrapSides::Largest) | None => {
                        left_room <= Length::ZERO && right_room <= Length::ZERO
                    }
                }
            }
        }
    }

    /// Vertical bounds for a wrapped paragraph- or line-anchored body drawing: in compatibility
    /// mode 15 and later, it stays between the effective body top and body bottom (clamping the
    /// bottom only when the clamped top remains at or below `paragraph`, otherwise the anchor
    /// moves to the next page); in compatibility mode 14 and earlier, it stays within the physical
    /// page edges `[eff.top, page_height - vis_height - eff.bottom]`.
    fn below_top_margin(
        &self,
        drawing: &Floating,
        y: Length,
        size: Size,
        paragraph: Length,
    ) -> Length {
        let body = self.page.is_none() && self.column.cell.is_none() && self.story.is_none();
        if drawing.wrap.is_none() || !body || !drawing.v.from.follows_text() {
            return y;
        }
        let modern = self.uses_modern_floating_layout();
        let page = self.output.pages.len();
        let eff = drawing.effect;
        let (floor, bottom_limit) = if modern {
            (self.page_top(page) + eff.top, self.body_bottom_of(page))
        } else {
            (eff.top, self.section.height)
        };
        let Some((_, vis_height)) = visual_size(drawing, size) else {
            return y.max(floor);
        };
        let offset = (size.height - vis_height).div_toward_zero(2);
        let vis_top = y + offset;
        let ceiling = bottom_limit - vis_height - eff.bottom;
        let bottom_clamped = if !modern || ceiling >= paragraph {
            vis_top.min(ceiling)
        } else {
            vis_top
        };
        bottom_clamped.max(floor) - offset
    }

    /// The horizontal position of a drawing and the areas that it counts from. A drawing
    /// placed from the column counts from the text column that holds its anchor, which in a
    /// table cell laid out inside the cell is the cell's: it takes the place of the margins. In
    /// compatibility modes below 15, a body drawing placed from the column whose anchor line lies
    /// beside an earlier left-side wrapped object shifts its column origin right by `column_shift`
    /// while keeping the full column width. In a table cell laid out inside the cell, a drawing
    /// placed from the margins counts from the cell's text column too, and one placed from the
    /// page by offset counts from the cell's left edge on targets with
    /// `CellDrawingBounds::InsideCell`.
    fn across(&self, drawing: &Floating, areas: Areas, column_shift: Length) -> (Position, Areas) {
        let h = Position {
            align: drawing
                .h
                .align
                .map(|align| align.on_page(self.current_page_is_even())),
            ..drawing.h
        };
        let in_cell_layout = self.lays_out_in_cell(drawing);
        if self.column.cell.is_some() && !in_cell_layout {
            return (h, areas);
        }
        if in_cell_layout
            && h.from == Relative::Area(PageArea::Page)
            && h.share.is_none()
            && decisions::aligns_at_cell_top(&self.context.quirks)
            && let Some(sides) = self.cell_sides
        {
            return (
                h,
                Areas {
                    page: sides,
                    ..areas
                },
            );
        }
        if h.from != Relative::Column
            && !(in_cell_layout && h.from == Relative::Area(PageArea::Margin))
        {
            return (h, areas);
        }
        let left = if h.from == Relative::Column {
            self.column.left + column_shift
        } else {
            self.column.left
        };
        let column = (left, left + self.column.width);
        let position = Position {
            from: Relative::Area(PageArea::Margin),
            ..h
        };
        (
            position,
            Areas {
                text: column,
                ..areas
            },
        )
    }

    /// The items of a floating drawing with its box of `size`, whose top left corner is at `x`
    /// and `y`: its shape, then its picture or the text of its text box. The parts of a group
    /// keep their own sizes, the sizes of their extents.
    pub(super) fn draw_sized(
        &mut self,
        (drawing, size): (&Floating, Size),
        x: Length,
        y: Length,
    ) -> Vec<Item> {
        self.draw_placed((drawing, size), (x, y), false)
    }

    /// The box that the items of `drawing`, of `size` with its top left corner at `x` and `y`,
    /// lie in when it is a chart that F-Office draws, outside a drawing group: its frame, grown
    /// on each side by the width of its area's line or by its effect extent, the larger. `None`
    /// for another drawing.
    pub(super) fn chart_drawn_bounds(
        &self,
        (drawing, size): (&Floating, Size),
        x: Length,
        y: Length,
    ) -> Option<Edges<Length>> {
        drawing
            .chart
            .as_ref()
            .and_then(|chart| chart.columns.as_deref())
            .filter(|_| drawing.parts.is_empty())?;
        let frame = Edges::placed(x, y, size.width, size.height)?;
        let theme = &self.shaper.theme().shapes;
        let line = drawing
            .look
            .as_ref()
            .and_then(|look| shape_paints(look, theme, &self.context.quirks).1)
            .map_or(Length::ZERO, |(_, width)| width);
        let effect = drawing.effect;
        Some(Edges {
            left: frame.left - line.max(effect.left),
            top: frame.top - line.max(effect.top),
            right: frame.right + line.max(effect.right),
            bottom: frame.bottom + line.max(effect.bottom),
        })
    }

    /// [`Self::draw_sized`] for a drawing that is a part of a drawing group when `in_group`. The
    /// shapes over a chart lie over the whole chart, at their offsets from the frame's corner,
    /// in their order, and the box of a text over a chart that does not wrap is as wide as its
    /// line.
    fn draw_placed(
        &mut self,
        (drawing, size): (&Floating, Size),
        (x, y): (Length, Length),
        in_group: bool,
    ) -> Vec<Item> {
        let mut items = self.draw_own((drawing, size), (x, y), in_group);
        for &(left, top, ref shape) in drawing.chart.iter().flat_map(|chart| &chart.shapes) {
            let size = self.fitted(shape, Size::of(shape));
            items.extend(self.draw_placed((shape, size), (x + left, y + top), true));
        }
        items
    }

    /// The items of [`Self::draw_placed`] without the shapes over a chart.
    fn draw_own(
        &mut self,
        (drawing, size): (&Floating, Size),
        (x, y): (Length, Length),
        in_group: bool,
    ) -> Vec<Item> {
        let mut items = Vec::new();
        // The parts of a drawing group lie at their offsets from the group's corner.
        for &(left, top, ref part) in &drawing.parts {
            items.extend(self.draw_placed((part, Size::of(part)), (x + left, y + top), true));
        }
        if let Some(chart) = drawing.chart.as_ref().and_then(|c| c.columns.as_deref()) {
            items.extend(self.chart_items((drawing, size), chart, (x, y)));
            return items;
        }
        if let Some(path) = &drawing.text_path {
            items.extend(self.text_path_items(drawing, path, (x, y), size));
            return items;
        }
        // quirk: TextBoxContent::LaidOutAsText (src/quirks.rs)
        if drawing.blocks.is_empty() {
            items.extend(self.shape_and_picture_items(drawing, (x, y), size));
            return items;
        }
        items.extend(self.text_box((drawing, size), (x, y), in_group));
        items
    }

    /// The items of the chart `chart` of `drawing` with its box of `size` at `x` and `y`: its
    /// area, then the chart in it. Where the target paints the area's line after the rest of
    /// the chart ([`decisions::chart_area_line_last`]), the line comes last; else it follows the
    /// area's fill. The picture counts in half-EMUs.
    fn chart_items(
        &mut self,
        (drawing, size): (&Floating, Size),
        chart: &crate::chart::Columns,
        (x, y): (Length, Length),
    ) -> Vec<Item> {
        let parts = self.shape_parts(drawing, (x, y), size);
        let (mut items, line) = if decisions::chart_area_line_last(&self.context.quirks) {
            let mut line = parts.line;
            line.extend(parts.over);
            (parts.under, line)
        } else {
            (parts.into_items(), Vec::new())
        };
        // A frame beyond the range of a length leaves the columns out with a warning, as
        // `show_floating` leaves out a box, and so do columns that their layout gives no place.
        let Some(frame) = Edges::placed(x, y, size.width, size.height) else {
            self.skip_out_of_range(crate::Drawing::Chart, drawing);
            items.extend(line);
            return items;
        };
        match self.columns(chart, frame) {
            Some((columns, drawn)) => {
                items.extend(columns);
                for feature in drawn.left_out() {
                    self.warn_of_feature(feature, drawing.part.as_str());
                }
            }
            None => self.skip(crate::Drawing::Chart, drawing, crate::Reason::NotPlaced),
        }
        items.extend(line);
        items
    }

    /// The shape and the text of a text box with its box of `size`, whose top left corner is at
    /// `x` and `y`. A text box that fits its text (`a:spAutoFit`) is as tall as its text and its
    /// insets. The text of a turned shape is laid out in the box before the turn and turned with
    /// the shape about the box's centre, and so are the records of its lines.
    /// A body that turns its text lays it out as [`Self::turned_text_box`] says. A text box
    /// that is a part of a drawing group (`in_group`) keeps its last line where its spacing
    /// puts it.
    fn text_box(
        &mut self,
        (drawing, size): (&Floating, Size),
        (x, y): (Length, Length),
        in_group: bool,
    ) -> Vec<Item> {
        if let Some(turn) = body_turn(drawing.text_turn) {
            return self.turned_text_box((drawing, size), (x, y), turn, in_group);
        }
        let s = self.section;
        let ((tx, ty), tsize, insets) = self.text_box_frame(drawing, (x, y), size);
        let Edges { top, bottom, .. } = insets;
        let (section, mut text_top) = self.text_section(drawing, (tsize, insets), (tx, ty));
        let paragraphs = crate::body::all_paragraphs(&drawing.blocks);
        self.warn_of_box_note_marks(paragraphs.iter().copied(), false, drawing.part.as_str());
        let (height, shape_height, anchor_shift) =
            self.text_box_vertical(drawing, (&section, text_top), (ty, size, tsize), insets);
        text_top += anchor_shift;
        let mut items =
            self.shape_and_picture_items(drawing, (x, y), size.with_height(shape_height));
        let area = self.text_area_with_insets(drawing, (tx, ty), tsize, height, insets);
        let story = self.text_box_story(drawing, None, area, in_group);
        let text_bottom = ty + height - bottom;
        let story = self.with_last_box(
            story,
            drawing,
            (text_bottom + anchor_shift, super::LastBoxHolder::TextBox),
        );
        let drops = drops_last_line(drawing, in_group);
        let device = self.device;
        let quirks = &self.context.quirks;
        let drop = |lines: &[PlacedLine]| {
            if drops {
                decisions::box_last_line_drop(quirks, &device, lines, (ty, height, bottom))
            } else {
                Length::ZERO
            }
        };
        let (text, _, lines) =
            self.placed_story_dropping_last(&section, &drawing.blocks, text_top, story, drop);
        let page_height = self.page.unwrap_or(s).height;
        let band = |line: &PlacedLine| (line.top, line.top + line.height);
        // A clipped box (`vertOverflow="clip"`) always keeps its first line, and stops before
        // the first following line whose bottom reaches past its text area's bottom.
        let clipped = drawing.vertical_overflow == crate::floating::VerticalOverflow::Clipped;
        let clipped_from = if clipped {
            lines
                .iter()
                .enumerate()
                .position(|(i, line)| i > 0 && line.top + line.height > text_bottom)
                .unwrap_or(lines.len())
        } else {
            lines.len()
        };
        let hidden: Vec<(Length, Length)> = lines
            .iter()
            .enumerate()
            .filter(|&(i, line)| {
                !self
                    .device
                    .draws_box_line((line.top, text_bottom), page_height)
                    || i >= clipped_from
            })
            .map(|(_, line)| band(line))
            .collect();
        let on_hidden = |at: Length| {
            hidden
                .iter()
                .any(|&(top, bottom)| (top..bottom).contains(&at))
        };
        let shown = without_hidden(text, &on_hidden);
        let (mut text, empty_clip) =
            self.cut_text(drawing, shown, (tx, tsize.width), (ty + top, text_bottom));
        if clipped
            && lines
                .iter()
                .take(clipped_from)
                .any(|line| line.top < ty || line.top + line.height > ty + height)
        {
            let page_width = self.page.unwrap_or(s).width;
            text = wrap_box_clipped(text, GroupClip::rect(Length::ZERO, ty, page_width, height));
        }
        let turn = apply_shape_turn(drawing, (x, y), size.with_height(shape_height), &mut text);
        items.extend(text);
        let mut lines: Vec<PlacedLine> = lines
            .into_iter()
            .filter(|line| !empty_clip && !hidden.contains(&band(line)))
            .collect();
        if let Some((places, turn)) = turn {
            turn_lines(&mut lines, places, turn);
        }
        self.output.placed.extend(lines);
        items
    }

    /// Resolves the text-layout origin, size, and insets for a horizontal text box, swapping
    /// dimensions and rotating insets about the box center when `TextTurn::UprightSwapped`.
    fn text_box_frame(
        &self,
        drawing: &Floating,
        (x, y): (Length, Length),
        size: Size,
    ) -> ((Length, Length), Size, Edges<Length>) {
        let raw_insets = self.text_insets(drawing, size);
        let TextTurn::UprightSwapped(quarters) = drawing.text_turn else {
            return ((x, y), size, raw_insets);
        };
        let cx = x + size.width.div_toward_zero(2);
        let cy = y + size.height.div_toward_zero(2);
        let swapped = Size::new(size.height, size.width);
        (
            (
                cx - swapped.width.div_toward_zero(2),
                cy - swapped.height.div_toward_zero(2),
            ),
            swapped,
            rotated_edges(raw_insets, quarters),
        )
    }

    /// Resolves `(text_height, shape_height, anchor_shift)` for a horizontal text box.
    fn text_box_vertical(
        &mut self,
        drawing: &Floating,
        (section, text_top): (&Section, Length),
        (ty, size, tsize): (Length, Size, Size),
        insets: Edges<Length>,
    ) -> (Length, Length, Length) {
        let mut height = tsize.height;
        let mut shape_height = size.height;
        if drawing.anchor == TextAnchor::Top && !drawing.fits_text {
            return (height, shape_height, Length::ZERO);
        }
        let end = self.box_text_end(drawing, section, text_top, ty + height - insets.bottom);
        if drawing.fits_text {
            height = fitted_box_height(end, ty, insets, tsize.height);
            if !matches!(drawing.text_turn, TextTurn::UprightSwapped(_)) {
                shape_height = height;
            }
        }
        let room = box_vertical_room(drawing, ty + height - insets.bottom - end);
        let shift = match drawing.anchor {
            TextAnchor::Top => Length::ZERO,
            TextAnchor::Center => room.div_toward_zero(2),
            TextAnchor::Bottom => room,
        };
        (height, shape_height, shift)
    }

    /// Where the text of `drawing` ends for vertical anchoring: only the kept prefix when
    /// `vertOverflow="clip"` is set, or the full story end otherwise.
    fn box_text_end(
        &mut self,
        drawing: &Floating,
        section: &Section,
        text_top: Length,
        limit_bottom: Length,
    ) -> Length {
        if drawing.vertical_overflow == crate::floating::VerticalOverflow::Clipped {
            self.clipped_text_end(drawing, section, text_top, limit_bottom)
        } else {
            self.text_end(drawing, section, text_top)
        }
    }

    /// The section that the text of the text box `drawing` lies in, between the insets
    /// `insets` at the sides of its box of `size` whose top left corner is at `x` and `y`, and
    /// the top of its text, below its top inset.
    fn text_section(
        &self,
        drawing: &Floating,
        (size, insets): (Size, Edges<Length>),
        (x, y): (Length, Length),
    ) -> (Section, Length) {
        let s = self.section;
        // A target that lays out a box's text in one column leaves the section's columns out.
        let mut section = decisions::text_box_section(&self.context.quirks, s);
        section.left = x + insets.left;
        section.right = s.width - (x + size.width - insets.right);
        (section, self.text_origin(drawing, y) + insets.top)
    }

    /// Where the kept lines of a clipped box (`VerticalOverflow::Clipped`) end when laid out from
    /// `text_top` in `section`: the first line is always kept, followed by every subsequent line
    /// whose bottom lies at or above `limit_bottom`.
    fn clipped_text_end(
        &mut self,
        drawing: &Floating,
        section: &Section,
        text_top: Length,
        limit_bottom: Length,
    ) -> Length {
        let story = self.text_box_story(drawing, None, None, false);
        self.layout_without_warnings(|layout| {
            layout.smartart_clipped_text_end(
                section,
                &drawing.blocks,
                text_top,
                limit_bottom,
                story,
            )
        })
    }

    /// Where the text of the text box `drawing` that starts at `text_top` in `section` ends:
    /// below the space after its last paragraph in a text box, and at its last line in a
    /// SmartArt box.
    fn text_end(&mut self, drawing: &Floating, section: &Section, text_top: Length) -> Length {
        let story = self.text_box_story(drawing, None, None, false);
        self.layout_without_warnings(|layout| {
            if drawing.room == Room::TextBox {
                layout.story_end(section, &drawing.blocks, text_top, story)
            } else if drawing.box_text == crate::floating::BoxText::SmartArt {
                layout.smartart_text_end(section, &drawing.blocks, text_top, story)
            } else {
                layout.story_in(section, &drawing.blocks, text_top, story).1
            }
        })
    }

    /// The height of the floating drawing `drawing` with its box of `size` whose top left
    /// corner is at `x` and `y`, as [`Self::draw_sized`] draws it: for a text box that fits its
    /// text (`a:spAutoFit`) and whose body does not turn its text, from its top to the end of
    /// its text and its bottom inset; for another drawing, the height of `size`.
    fn drawn_height(&mut self, drawing: &Floating, size: Size, (x, y): (Length, Length)) -> Length {
        let chart = drawing
            .chart
            .as_ref()
            .is_some_and(|chart| chart.columns.is_some());
        let text_box = !chart && drawing.text_path.is_none() && !drawing.blocks.is_empty();
        if !drawing.fits_text || !text_box || body_turn(drawing.text_turn).is_some() {
            return size.height;
        }
        let insets = self.text_insets(drawing, size);
        let (section, text_top) = self.text_section(drawing, (size, insets), (x, y));
        fitted_box_height(
            self.text_end(drawing, &section, text_top),
            y,
            insets,
            size.height,
        )
    }

    /// The shape and the text of a text box whose body turns its text by `turn` ([`DOWN`] or
    /// [`UP`]), its glyphs as `glyphs` says, with its box of `size` whose top left corner is at `x` and `y`. The text is laid
    /// out upright in a turned frame ([`super::Within::TurnedFrame`]) as long as the box is high
    /// less the insets before and after its lines, placed across the box from the side of its
    /// first line by its text anchor, and turned onto the box. The insets keep to the box's
    /// sides: for text that runs down, the top inset lies before its lines, the bottom inset
    /// after them and the right inset beside its first line; for text that runs up, the other
    /// way round. The box keeps its size. The records of the lines keep the places of the frame,
    /// with the turn of the body, and that of the shape after it, onto the page.
    fn turned_text_box(
        &mut self,
        (drawing, size): (&Floating, Size),
        (x, y): (Length, Length),
        (turn, glyphs): (Turn, TurnedGlyphs),
        in_group: bool,
    ) -> Vec<Item> {
        let insets = self.text_insets(drawing, size);
        let (start, end, first, last) = if turn == DOWN {
            (insets.top, insets.bottom, insets.right, insets.left)
        } else {
            (insets.bottom, insets.top, insets.left, insets.right)
        };
        // The frame starts where its lines start down the page, and reaches past the page's
        // width when the box is taller than the page is wide.
        let mut section = decisions::text_box_section(&self.context.quirks, self.section);
        section.left = y + start;
        section.width = section.left + (size.height - start - end).max(Length::ZERO);
        section.right = Length::ZERO;
        let story = self.text_box_story(drawing, Some((turn, glyphs)), None, in_group);
        let paragraphs = crate::body::all_paragraphs(&drawing.blocks);
        self.warn_of_box_note_marks(paragraphs.iter().copied(), false, drawing.part.as_str());
        let mut text_top = y;
        if drawing.anchor != TextAnchor::Top {
            let end = self.layout_without_warnings(|layout| {
                layout.story_end(&section, &drawing.blocks, y, story.clone())
            });
            // Text wider than the box across stays at the side of its first line.
            let room = (y + size.width - first - last - end).max(Length::ZERO);
            text_top += match drawing.anchor {
                TextAnchor::Top => Length::ZERO,
                TextAnchor::Center => room.div_toward_zero(2),
                TextAnchor::Bottom => room,
            };
        }
        let mut items = self.shape_and_picture_items(drawing, (x, y), size);
        let down = size.width - first - last;
        let holder = super::LastBoxHolder::TurnedTextBox {
            top: y,
            bottom: y + down,
        };
        let story = self.with_last_box(story, drawing, (text_top + down, holder));
        let (mut text, _, mut lines) =
            self.placed_story(&section, &drawing.blocks, text_top, story);
        // The frame's top side turns to the side of the first line, and its start to the start
        // of the lines.
        let origin = if turn == DOWN {
            (x + size.width - first, y + start)
        } else {
            (x + first, y + size.height - start)
        };
        let places = ((section.left, y), origin);
        for item in &mut text {
            turn_item(item, places, turn, TurnedImages::MoveUpright);
        }
        turn_lines(&mut lines, places, turn);
        let along = (y + insets.top, y + size.height - insets.bottom);
        let (mut cut, empty_clip) = self.cut_text(drawing, text, (x, size.width), along);
        if let Some((places, turn)) = apply_shape_turn(drawing, (x, y), size, &mut cut) {
            turn_lines(&mut lines, places, turn);
        }
        items.extend(cut);
        if !empty_clip {
            self.output.placed.extend(lines);
        }
        items
    }

    /// The text area of a text box with its box of `size`, whose top left corner is at `x` and
    /// `y`, and which is `height` high once its height is known, using precomputed `insets`:
    /// inside `insets` on every side, from where its text starts down to where it ends. `None`
    /// for the text of a SmartArt graphic's shape.
    fn text_area_with_insets(
        &self,
        drawing: &Floating,
        (x, y): (Length, Length),
        size: Size,
        height: Length,
        insets: Edges<Length>,
    ) -> Option<Edges<Length>> {
        (drawing.box_text == crate::floating::BoxText::Paragraphs).then(|| Edges {
            left: x + insets.left,
            top: self.text_origin(drawing, y) + insets.top,
            right: x + size.width - insets.right,
            bottom: y + height - insets.bottom,
        })
    }

    /// The insets of a text box's text from the edges of its box: from the outline's middle,
    /// from its inner edge in a DrawingML text box, inside the text rectangle of its preset,
    /// and in a VML one as the target says, with the text rectangle of the shape's type inside
    /// them, in a box of `size`.
    fn text_insets(&self, drawing: &Floating, size: Size) -> Edges<Length> {
        let outline = drawing
            .look
            .as_ref()
            .and_then(|look| look.inset_line_width(&self.shaper.theme().shapes))
            .unwrap_or(Length::ZERO);
        match drawing.inset_edge {
            InsetEdge::Middle => drawing.insets,
            InsetEdge::Vml => {
                let insets =
                    decisions::vml_box_insets(&self.context.quirks, drawing.insets, outline);
                // The type's text rectangle lies on the box less its insets.
                let inner = drawing.text_rect.and_then(|rect| {
                    rect.insets_in(
                        drawing.width - insets.left - insets.right,
                        drawing.height - insets.top - insets.bottom,
                    )
                });
                inner.map_or(insets, |inner| insets.with(inner, |a, b| a + b))
            }
            InsetEdge::Inside => {
                let half_line = outline.div_toward_zero(2);
                let horizontal = decisions::box_outline_left(&self.context.quirks, half_line);
                let insets = Edges {
                    left: drawing.insets.left + horizontal,
                    right: drawing.insets.right + horizontal,
                    top: drawing.insets.top
                        + decisions::box_outline_top(&self.context.quirks, half_line),
                    bottom: drawing.insets.bottom + half_line,
                };
                // The preset's text rectangle lies on the whole box, mirrored with the shape,
                // and the insets inside it.
                let flips = drawing.look.as_ref().map_or([false; 2], ShapeLook::flips);
                let rect = drawing
                    .preset_rect
                    .as_ref()
                    .and_then(|rect| rect.insets_in(size.width, size.height))
                    .map(|rect| mirrored(rect, flips));
                rect.map_or(insets, |rect| insets.with(rect, |a, b| a + b))
            }
        }
    }

    /// The top from which the text of `drawing`, a box whose exact top is at `y`, counts its top
    /// inset: a DrawingML text box's top rounded as the target says, or the exact top of another
    /// box.
    fn text_origin(&self, drawing: &Floating, y: Length) -> Length {
        match drawing.inset_edge {
            InsetEdge::Inside => decisions::box_text_top(&self.context.quirks, y),
            InsetEdge::Middle | InsetEdge::Vml => y,
        }
    }

    /// The clip rectangle of a text box's text inside its outline and vertical insets, or `None`
    /// when the rectangle is empty on the device's dot grid.
    fn text_box_clip_rect(
        &self,
        drawing: &Floating,
        (left, width): (Length, Length),
        (top, bottom): (Length, Length),
    ) -> Option<GroupClip> {
        let half_outline = drawing
            .look
            .as_ref()
            .and_then(|look| look.inset_line_width(&self.shaper.theme().shapes))
            .map_or(Length::ZERO, |width| width.div_toward_zero(2));
        let clip_left = left + half_outline;
        let clip_right = left + width - half_outline;
        let non_empty = self.device.count(clip_right, Rounding::HalfDown)
            > self.device.count(clip_left, Rounding::HalfDown)
            && self.device.count(bottom, Rounding::HalfDown)
                > self.device.count(top, Rounding::HalfDown);
        non_empty.then(|| GroupClip::rect(clip_left, top, clip_right - clip_left, bottom - top))
    }

    /// The items of a text box's `text`, on a target that cuts them at the box's clip: inside
    /// the inner edges of the box's outline, from `left` across `width`, and inside its text
    /// area's `top` and `bottom`. Each run of items that the clip cuts ([`is_box_clipped`]) goes
    /// into a group of the page's items under the clip, which the writer places as it places
    /// the page's other text; paths, pictures and other groups stay uncut in their original paint
    /// order (so a text shadow stays under its text). When the clip rectangle is empty on the
    /// device's dot grid, the clipped items are omitted and the returned flag is `true`. On
    /// another target, or for the text of a SmartArt box, the text stays as it is.
    fn cut_text(
        &self,
        drawing: &Floating,
        text: Vec<Item>,
        (left, width): (Length, Length),
        (top, bottom): (Length, Length),
    ) -> (Vec<Item>, bool) {
        if drawing.room != Room::TextBox {
            return (text, false);
        }
        decisions::outline_clip(&self.context.quirks, (text, false), |(text, _)| {
            let Some(clip) = self.text_box_clip_rect(drawing, (left, width), (top, bottom)) else {
                let kept = text
                    .into_iter()
                    .filter(|item| !is_box_clipped(item))
                    .collect();
                return (kept, true);
            };
            (wrap_box_clipped(text, clip), false)
        })
    }

    /// Draws a shape's DrawingML or VML outer shadow into `drawn`, warning on unsupported
    /// DrawingML shadows when omitted.
    fn cast_shape_shadow(
        &mut self,
        drawing: &Floating,
        look: &ShapeLook,
        (items, drawn): (&[Item], &mut Vec<Item>),
        glow_radius: Length,
    ) {
        let theme = &self.shaper.theme().shapes;
        let shadow = look
            .shadow_in(theme)
            .map(|s| (s.blur, s.offset(), s.color(theme), false))
            .or_else(|| {
                drawing
                    .vml_shadow
                    .map(|s| (Length::ZERO, s.offset, Some(s.color), true))
            });
        let Some((blur, offset, color, is_vml)) = shadow else {
            return;
        };
        let cast = decisions::shape_shadow(&self.context.quirks, || {
            super::shadow::items_with_glow(blur, offset, color?, glow_radius, items)
        })
        .flatten();
        if let Some(shadow_items) = cast {
            drawn.extend(shadow_items);
        } else if !is_vml {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: drawing.part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported {
                    feature: DrawingMlFeature::Shadow,
                },
            });
        }
    }

    /// The fill and the line of a drawing's shape, in a box of `size` at `x` and `y`. A white
    /// fill or line is drawn as any other color, so that it covers what lies under it, and a
    /// color with an opacity takes the target's paint of it ([`decisions::translucent_paint`]):
    /// each of its solid items lies over what is under it at that opacity, or is mixed with
    /// white. A shape whose custom path gives a place out of range is left out with
    /// a warning. A shape that takes a style of the theme, or a part of one, that F-Office does
    /// not draw warns of it here, where the theme is known. The shape's own outer shadow goes
    /// before it where the target draws shadows ([`decisions::shape_shadow`]); where it does
    /// not, or the shape casts nothing, the shadow warns.
    fn shape_items(
        &mut self,
        drawing: &Floating,
        (x, y): (Length, Length),
        size: Size,
    ) -> Vec<Item> {
        self.shape_parts(drawing, (x, y), size).into_items()
    }

    /// Draws a shape's fill and outer effects, its optional picture fill over its solid fill,
    /// and its outline and inner shadow over the picture fill.
    fn shape_and_picture_items(
        &mut self,
        drawing: &Floating,
        (x, y): (Length, Length),
        size: Size,
    ) -> Vec<Item> {
        let Some(picture) = &drawing.picture else {
            return self.shape_items(drawing, (x, y), size);
        };
        let parts = self.shape_parts(drawing, (x, y), size);
        let mut items = parts.under;
        items.extend(self.picture_items(picture, x, y));
        items.extend(parts.line);
        items.extend(parts.over);
        items
    }

    /// The items of [`Self::shape_items`] in three parts: those under the shape's line, the
    /// line's own and an inner shadow over the line.
    fn shape_parts(
        &mut self,
        drawing: &Floating,
        (x, y): (Length, Length),
        size: Size,
    ) -> ShapeParts {
        let Some(look) = &drawing.look else {
            return ShapeParts::default();
        };
        let theme = &self.shaper.theme().shapes;
        let (fill_paint, line_drawn) = shape_paints(look, theme, &self.context.quirks);
        let line_paint = line_drawn.map(|(paint, _)| paint);
        let fill = fill_paint.map(|paint| paint.color);
        let line = line_drawn.map(|(paint, width)| (paint.color, width));
        let compound = line
            .is_some()
            .then_some(DrawingMlFeature::CompoundOutline)
            .filter(|_| look.compound_left_out());
        for feature in look.theme_features(theme).into_iter().chain(compound) {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: drawing.part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported { feature },
            });
        }
        // A box whose right or bottom edge lies beyond the range of a length is left out with
        // the warning of a place out of range, as a point of a custom path beyond it is.
        let Some(frame) = Edges::placed(x, y, size.width, size.height) else {
            self.skip_out_of_range(crate::Drawing::Shape, drawing);
            return ShapeParts::default();
        };
        let parts = compound_parts(look.compound);
        let effect_gradient = look.resolve_effect_gradient(theme, frame).ok().flatten();
        let pictures = decisions::pattern_fills(&self.context.quirks, || {
            [look.pattern(), look.line_pattern()].map(|pattern| {
                pattern.and_then(|p| super::pattern_fills::picture(p, &theme.colors))
            })
        });
        // Without the pictures, the area of a pattern fill is left out and a pattern line is
        // drawn in its foreground color, each with the warning of what it leaves out.
        let left_out = [
            (look.pattern(), DrawingMlFeature::PatternFill),
            (look.line_pattern(), DrawingMlFeature::LineFill),
        ];
        for (_, feature) in left_out
            .into_iter()
            .filter(|(pattern, _)| pictures.is_none() && pattern.is_some())
        {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: drawing.part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported { feature },
            });
        }
        let pictures = pictures.unwrap_or_default();
        let fill = fill
            .or_else(|| effect_gradient.as_ref().map(|_| f_office_paint::Rgb::BLACK))
            .or_else(|| pictures[0].as_ref().map(|_| f_office_paint::Rgb::BLACK));
        let (mut items, fill_items) = look
            .drawn_with_theme(theme, frame, fill, line, parts)
            .map_or_else(
                |OutOfRange| {
                    self.skip_out_of_range(crate::Drawing::Shape, drawing);
                    (Vec::new(), 0)
                },
                |drawn| {
                    let fill_items = usize::from(drawn.fill.is_some());
                    (super::pattern_fills::patterned(drawn, pictures), fill_items)
                },
            );
        let has_fill = fill.is_some() || matches!(items.first(), Some(Item::Gradient(_)));
        let mut drawn = Vec::new();
        let glow_radius = look.glow().map_or(Length::ZERO, |glow| glow.radius);
        self.cast_shape_shadow(drawing, look, (&items, &mut drawn), glow_radius);
        self.cast_shape_glow(drawing, look, (&items, &mut drawn));
        if let Some(reflection) = look.reflection() {
            // The reflection is a picture of its own, which takes the colors that the shape
            // shows over white.
            let shown = shown_over_white(&items, fill_items, (fill_paint, line_paint));
            drawn.extend(self.shape_reflection(*reflection, &shown, &drawing.part));
        }
        let inner_target = if has_fill {
            items.get(..1).unwrap_or(&[])
        } else {
            &items
        };
        let inner_shadow = self.shape_inner_shadow(drawing, look, inner_target);
        if let (Some(gradient), Some(first)) = (effect_gradient.as_ref(), items.first_mut())
            && let Item::Path(fill_path) = first
            && let Some(picture) = super::shadow::effect_gradient_item(gradient, fill_path)
        {
            *first = picture;
        }
        let items = layered_solids(items, fill_items, (fill_paint, line_paint));
        ShapeParts::of(drawn, (items, fill_items), (has_fill, inner_shadow))
    }

    /// Draws a shape's own `a:glow` into `drawn`, or warns with [`DrawingMlFeature::Glow`].
    fn cast_shape_glow(
        &mut self,
        drawing: &Floating,
        look: &ShapeLook,
        (items, drawn): (&[Item], &mut Vec<Item>),
    ) {
        let Some(glow) = look.glow() else {
            return;
        };
        let theme = &self.shaper.theme().shapes;
        let cast = decisions::shape_shadow(&self.context.quirks, || {
            let color = glow.color(theme)?;
            super::shadow::glow_items(glow.radius, color, items)
        })
        .flatten();
        if let Some(glow_items) = cast {
            drawn.extend(glow_items);
        } else {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: drawing.part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported {
                    feature: DrawingMlFeature::Glow,
                },
            });
        }
    }

    /// Renders a shape's own `a:innerShdw` over `target`, or warns with
    /// [`DrawingMlFeature::Shadow`].
    fn shape_inner_shadow(
        &mut self,
        drawing: &Floating,
        look: &ShapeLook,
        target: &[Item],
    ) -> Option<Item> {
        let inner = look.inner_shadow()?;
        let theme = &self.shaper.theme().shapes;
        let cast = decisions::shape_shadow(&self.context.quirks, || {
            let (offset, color) = inner.resolve(theme)?;
            super::shadow::inner_shadow_item(inner.blur, offset, color, target)
        })
        .flatten();
        if cast.is_none() {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: drawing.part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported {
                    feature: DrawingMlFeature::Shadow,
                },
            });
        }
        cast
    }

    /// Renders a shape's own `a:reflection`, or warns with [`DrawingMlFeature::Reflection`].
    fn shape_reflection(
        &mut self,
        reflection: f_office_drawingml::effect::Reflection,
        items: &[Item],
        part: &f_office_warnings::Name,
    ) -> Option<Item> {
        let cast = decisions::shape_shadow(&self.context.quirks, || {
            super::shadow::shape_reflection_item(reflection, items)
        })
        .flatten();
        if cast.is_none() {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported {
                    feature: DrawingMlFeature::Reflection,
                },
            });
        }
        cast
    }

    /// The extents around the box of `drawing`, of `size`, that an alignment of it takes: its
    /// effect extent, grown to the pixel box of a VML drawing where the target aligns that box,
    /// or for a line of text that fills its box, the extents of the box that holds its turned
    /// letters' box on whole pixels and its box turned by the nearest quarter turn
    /// ([`text_path::aligned_extents`]). A line without letters keeps the effect extent.
    fn aligned_effect(&self, drawing: &Floating, size: Size) -> Edges<Length> {
        // quirk: VmlTextPath::InkAligned (src/quirks.rs)
        let Some(path) = &drawing.text_path else {
            return self.own_aligned_effect(drawing);
        };
        let Ok((letters, em)) = self.text_path_letters(path) else {
            return drawing.effect;
        };
        Edges::placed(Length::ZERO, Length::ZERO, size.width, size.height)
            .and_then(|frame| {
                let items =
                    text_path::letter_items(&letters, em, frame, (path.rotation, path.color))?;
                Some(text_path::aligned_extents(&items, frame, path.rotation))
            })
            .unwrap_or(drawing.effect)
    }

    /// The extents around `drawing` that an alignment of a drawing without a line of text that
    /// fills its box takes: its effect extent, grown to the pixel box of a VML drawing's written
    /// size where the target aligns that box ([`decisions::vml_aligned_extents`]). A size that
    /// the layout gives the drawing, such as a text box's fit to its text, keeps the room of
    /// the written size.
    fn own_aligned_effect(&self, drawing: &Floating) -> Edges<Length> {
        match drawing.written_in {
            DrawingMarkup::DrawingMl => drawing.effect,
            DrawingMarkup::Vml => decisions::vml_aligned_extents(
                &self.context.quirks,
                drawing.effect,
                (drawing.width, drawing.height),
            ),
        }
    }

    /// The letters of the line of text `path` and the measures of their face, the face of the
    /// path's family or the face that Word draws in its place.
    fn text_path_letters(
        &self,
        path: &TextPath,
    ) -> Result<(Vec<text_path::Letter>, text_path::Em), NoLetters> {
        let fonts = self.shaper.fonts();
        let face = fonts
            .face(&path.face, false, false)
            .or_else(|| fonts.family_substitute(&path.face, false, false))
            .ok_or(NoLetters::NoFace)?;
        let letters = path
            .string
            .chars()
            .map(|ch| {
                let glyph = fonts.glyph(face.font, ch).unwrap_or(0);
                Some(text_path::Letter {
                    advance: fonts.advance(face.font, glyph).unwrap_or(0),
                    outline: fonts.outline(face.font, glyph).ok()?,
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(NoLetters::NoOutline)?;
        let em = text_path::Em {
            units_per_em: face.metrics.units_per_em,
            descent: face.metrics.descent,
        };
        Ok((letters, em))
    }

    /// The letters of the line of text `path` of `drawing`, which fills its box of `size` at
    /// `x` and `y` ([`text_path::letter_items`]), in the face of the path's family or the face
    /// that Word draws in its place. With no face the line is left out with the warning of text
    /// not drawn, and with a glyph whose outline the caller cannot give, with the warning of a
    /// shape left out.
    fn text_path_items(
        &mut self,
        drawing: &Floating,
        path: &TextPath,
        (x, y): (Length, Length),
        size: Size,
    ) -> Vec<Item> {
        let (letters, em) = match self.text_path_letters(path) {
            Ok(found) => found,
            Err(NoLetters::NoFace) => {
                // A text path takes the regular face of its family.
                self.output.warnings.push(crate::Warning::TextNotDrawn {
                    asked: Some(Name::new(path.face.as_str())),
                    tried: vec![Name::new(path.face.as_str())],
                    faces: vec![f_office_fonts::FaceStyle::Regular],
                });
                return Vec::new();
            }
            Err(NoLetters::NoOutline) => {
                self.skip(crate::Drawing::Shape, drawing, crate::Reason::Unsupported);
                return Vec::new();
            }
        };
        // The letters' fill is a translucent paint of its own ([`decisions::translucent_paint`]).
        let paint = decisions::translucent_paint(&self.context.quirks, (path.color, path.opacity));
        let items = Edges::placed(x, y, size.width, size.height).and_then(|frame| {
            text_path::letter_items(&letters, em, frame, (path.rotation, paint.color))
        });
        items.map_or_else(
            || {
                self.skip_out_of_range(crate::Drawing::Shape, drawing);
                Vec::new()
            },
            |items| paint.layered(items),
        )
    }

    /// Keeps the warning that the layout leaves out `kind`, the whole of `drawing` or a part of
    /// it, since a place of it lies beyond the range of a length.
    fn skip_out_of_range(&mut self, kind: crate::Drawing, drawing: &Floating) {
        self.skip(kind, drawing, crate::Reason::OutOfRange);
    }

    /// Keeps the warning that the layout leaves out `kind`, the whole of `drawing` or a part of
    /// it, for `reason`.
    fn skip(&mut self, kind: crate::Drawing, drawing: &Floating, reason: crate::Reason) {
        self.output.warnings.push(crate::Warning::DrawingSkipped {
            drawing: kind,
            part: drawing.part.clone(),
            reason,
        });
    }
}

/// Keeps the lines of the page out of `wrap`, the band of a top and bottom wrap or the box of a
/// wrap that the text flows beside, on the page with the index `page`: the wrap goes into
/// `own`, the wraps of the page. The wrap of an `early` drawing, placed from the page or its
/// margins, also goes into `found`, what this pass found, and a wrap that started this page with
/// the wraps of the earlier pass, `earlier`, at the same place is on it already.
pub(super) fn keep_wrap<T: Clone + PartialEq>(
    (page, early): (usize, bool),
    wrap: T,
    own: &mut Vec<T>,
    found: &mut Vec<(usize, T)>,
    earlier: &[(usize, T)],
) -> bool {
    let at = (page, wrap);
    let is_new = early && earlier.get(found.len()) != Some(&at);
    if !early || is_new {
        own.push(at.1.clone());
    }
    if early {
        found.push(at);
    }
    is_new
}

/// Whether the last line of `drawing`'s text may sit lower than its spacing puts it, by the room
/// below it: in a DrawingML text box outside drawing groups (`in_group` false) whose text starts
/// at its top and that does not fit its text.
fn drops_last_line(drawing: &Floating, in_group: bool) -> bool {
    drawing.anchor == TextAnchor::Top
        && !in_group
        && !drawing.fits_text
        && drawing.room == Room::TextBox
        && drawing.inset_edge == InsetEdge::Inside
}

/// What a floating drawing is, for a warning, as [`Layout::draw_sized`] draws it: a chart
/// with columns, a picture without text, or else a shape, which a text box and a drawing group
/// are too.
fn kind_of(drawing: &Floating) -> crate::Drawing {
    if drawing
        .chart
        .as_ref()
        .is_some_and(|chart| chart.columns.is_some())
    {
        crate::Drawing::Chart
    } else if drawing.picture.is_some() && drawing.blocks.is_empty() {
        crate::Drawing::Picture
    } else {
        crate::Drawing::Shape
    }
}

/// The floating drawings that a paragraph anchors.
fn floatings(paragraph: &Paragraph) -> impl Iterator<Item = &Floating> {
    let content = paragraph.runs.iter().flat_map(|run| &run.content);
    content.filter_map(|content| match content {
        Content::Floating(floating) => Some(&**floating),
        _ => None,
    })
}

/// The floating drawings of a paragraph that wait for the lines that hold their anchor marks.
pub(super) struct Waiting {
    /// The paragraph's top, which a drawing whose mark the first line holds counts from.
    top: Length,
    /// The indexes of the drawings, in the order of the paragraph's content.
    drawings: Vec<usize>,
    /// Whether at least one drawing of the paragraph was placed before its line loop started.
    placed_any: bool,
    /// The `(page, column)` that the paragraph's part being laid out stands on, and its top there.
    part: ((usize, usize), Length),
    /// The paragraph order allocated for legacy reflow pinning.
    para_order: usize,
}

impl Waiting {
    /// Whether the paragraph has already placed at least one drawing on the current page.
    pub(super) const fn has_placed(&self) -> bool {
        self.placed_any
    }

    /// Whether `line` holds the anchor mark of any drawing still waiting in `self`.
    pub(super) fn holds_waiting(&self, line: &Line) -> bool {
        !self.drawings.is_empty() && anchor_marks(line).any(|mark| self.drawings.contains(&mark))
    }
}

/// The height of the footnotes of each page of a layout pass (**Note heights**), which the
/// next pass gives the floating drawings of the body that count down the page from the
/// margins of the body's area, before it knows the footnotes of their page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteHeights(Vec<Length>);

impl NoteHeights {
    /// The note heights of the pages of `areas`, in the order of the pages.
    pub(super) fn of_areas(areas: &[BodyArea]) -> Self {
        Self(areas.iter().map(|area| area.notes).collect())
    }

    /// The height of the footnotes of the page `page`, or `None` for a page that the pass did
    /// not fill.
    pub(super) fn of(&self, page: usize) -> Option<Length> {
        self.0.get(page).copied()
    }

    /// The note heights of the pages from page `first` on, the first of them as page 0.
    pub(super) fn seen_from_page(&self, first: usize) -> Self {
        Self(self.0.get(first..).unwrap_or_default().to_vec())
    }
}

/// The drawings placed down from their paragraph whose anchor a pass found on a later page
/// than the paragraph's first line (**Later anchors**), each by its paragraph and its index
/// among the paragraph's drawings, in the order of its content. The next pass places them from
/// the top of the paragraph's part on the page of their anchor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaterAnchors(HashSet<(ParagraphId, usize)>);

impl LaterAnchors {
    /// The later anchors that a pass found, in the order of finding.
    pub(super) fn found(found: &[(ParagraphId, usize)]) -> Self {
        Self(found.iter().copied().collect())
    }

    /// The indexes of the drawings of the paragraph `paragraph` among them, in order.
    pub(super) fn of(&self, paragraph: ParagraphId) -> Vec<usize> {
        let mut drawings: Vec<usize> = self
            .0
            .iter()
            .filter(|(id, _)| *id == paragraph)
            .map(|&(_, drawing)| drawing)
            .collect();
        drawings.sort_unstable();
        drawings
    }

    /// Whether a pass found none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds the later anchors of `other`, and says whether it added any. The passes keep each
    /// drawing that one of them found, so that a drawing that waits for its page and lets its
    /// anchor back onto the paragraph's first page does not go back and forth.
    pub fn join(&mut self, other: &Self) -> bool {
        let before = self.0.len();
        self.0.extend(other.0.iter().copied());
        self.0.len() != before
    }
}

/// The pages of the lines of a paragraph's layout that hold the anchor marks of drawings placed
/// down from the paragraph, beside the page of its first line.
#[derive(Default)]
pub(super) struct AnchorPages {
    /// The page of the paragraph's first line.
    first: Option<usize>,
    /// The index of each such drawing, in the order of the paragraph's content, with the page
    /// of the line that holds its mark.
    marks: Vec<(usize, usize)>,
}

impl AnchorPages {
    /// Notes that `line` of `paragraph` stands on `page`.
    pub(super) fn note(&mut self, paragraph: &Paragraph, line: &Line, page: usize) {
        self.first.get_or_insert(page);
        for mark in anchor_marks(line).filter(|&mark| from_paragraph(paragraph, mark)) {
            self.marks.push((mark, page));
        }
    }

    /// The drawings whose anchor stands on a later page than the paragraph's first line.
    pub(super) fn later(&self) -> Vec<usize> {
        let first = self.first.unwrap_or(0);
        let later = self.marks.iter().filter(|&&(_, page)| page > first);
        later.map(|&(drawing, _)| drawing).collect()
    }
}

/// The indexes of the drawings whose anchor marks a line holds.
fn anchor_marks(line: &Line) -> impl Iterator<Item = usize> + '_ {
    line.anchors.iter().map(|mark| mark.drawing)
}

/// Whether the drawing with the index `index` of a paragraph's content is placed down from the
/// paragraph.
fn from_paragraph(paragraph: &Paragraph, index: usize) -> bool {
    floatings(paragraph)
        .nth(index)
        .is_some_and(|drawing| drawing.v.from == Relative::Paragraph)
}

/// Whether a line holds the anchor mark of one of the drawings `later`.
pub(super) fn holds_later(line: &Line, later: &[usize]) -> bool {
    anchor_marks(line).any(|mark| later.contains(&mark))
}

/// Whether a drawing is placed from the page or its margins, so that its wrap starts with its
/// page in a later pass.
fn early_wrap(drawing: &Floating) -> bool {
    !drawing.v.from.follows_text()
}

/// The box of a drawing that text flows beside, with its distances, on the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Square {
    pub(super) top: Length,
    pub(super) bottom: Length,
    pub(super) left: Length,
    pub(super) right: Length,
    /// Where a line that has no room beside the drawing goes below it.
    pub(super) below: Length,
    /// The sides that the text flows on, or `None` beside the bounds of a wrap polygon that is
    /// not its bounds (`PolygonWrap::Bounds`) or a VML tight or through wrap, where a line takes
    /// the widest free piece.
    pub(super) sides: Option<WrapSides>,
    /// Where a line that has no room beside the drawing goes: to [`Self::below`], or with
    /// `line_steps` down in steps of its height past [`Self::bottom`].
    pub(super) line_steps: bool,
    /// Whether this wrap tests only the line's own band without surrounding paragraph
    /// `spaceBefore` or `spaceAfter` (true for tight/through wrap polygons and `w:framePr`
    /// frames).
    pub(super) band_only: bool,
    /// The outline of a tight or through wrap's polygon that is not a rectangle, which a line
    /// meets on its band; `None` where the line meets the bounds above.
    pub(super) outline: Option<Outline>,
    /// The narrowest piece of a line on either side of it that takes text.
    pub(super) narrowest: Length,
    /// What a line on its right keeps of its own start past its wrap edge.
    pub(super) start_past: StartPastWrap,
    /// Whether this wrap box belongs to a floating table (rather than a drawing or frame).
    pub(super) table: bool,
    /// The body paragraph order that anchored this drawing wrap, or `None` for non-body wraps,
    /// floating tables, and frames.
    pub(super) anchor_order: Option<usize>,
}

/// What a line keeps of its own start past the wrap edge of a wrap on its left, which moves
/// the line's start there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartPastWrap {
    /// Beside a drawing: the part that the line's paragraph gives, on a left-to-right line
    /// the paragraph's first line's first-line indent and nothing on a later line.
    FirstLineIndent,
    /// Beside a frame or a floating table: the line's whole start past its column's edge.
    Whole,
}

/// A piece of a line that the wraps of the page narrow: its start and width from the column's
/// left edge, and the wrap edge from that edge where a wrap on its left moved its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NarrowedPiece {
    pub(super) start: Length,
    pub(super) width: Length,
    pub(super) edge: Option<Length>,
}

/// The outline of a wrap polygon on the page, with the wrap distances around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Outline {
    /// The polygon's points on the page, in order.
    points: Vec<(Length, Length)>,
    /// The wrap distances (`distL`, `distT`, `distR`, `distB`).
    distances: Edges<Length>,
}

/// Scales a wrap-polygon coordinate `value` (in 21,600ths of `side`) to a layout length.
/// With a positive `grid` in half-EMUs (`PolygonPlace::TwipCorners`), `side` is first cut
/// toward zero to whole multiples of `grid` and the scaled coordinate is cut toward zero to a
/// whole multiple of `grid`; without `grid`, the exact share of `side` is taken toward zero.
fn scale_polygon_coord(value: i64, side: Length, grid: Option<i64>) -> Length {
    let whole = i128::from(crate::params::WRAP_POLYGON_WHOLE);
    let share = match grid.filter(|&g| g > 0) {
        Some(g) => {
            let steps = i128::from(side.units() / g);
            i128::from(value) * steps / whole * i128::from(g)
        }
        None => i128::from(value) * i128::from(side.units()) / whole,
    };
    Length::from_units(i64::try_from(share).unwrap_or_default())
}

impl Outline {
    /// The outline of the polygon `points`, in 21,600ths of a drawing of `size` whose top left
    /// corner lies at `corner` on the page, without wrap distances. With a `grid` in half-EMUs,
    /// the drawing's width and height are cut toward zero to whole numbers of it, and each
    /// corner lies on the whole number of it toward zero from its share of them
    /// (`decisions::polygon_grid`); without one, each corner lies at its exact share.
    fn on_page(
        points: &[(i64, i64)],
        corner: (Length, Length),
        size: (Length, Length),
        grid: Option<i64>,
    ) -> Self {
        let points = points
            .iter()
            .map(|&(x, y)| {
                (
                    corner.0 + scale_polygon_coord(x, size.0, grid),
                    corner.1 + scale_polygon_coord(y, size.1, grid),
                )
            })
            .collect();
        Self {
            points,
            distances: Edges::default(),
        }
    }

    /// This outline with the wrap distances `distances`.
    fn with_distances(self, distances: Edges<Length>) -> Self {
        Self { distances, ..self }
    }

    /// The leftmost and the rightmost points of the outline on the band of a line from `top`
    /// to `bottom`, with the wrap distances: the outline's parts that lie strictly inside the
    /// band, widened by the distance below the polygon above the band and the distance above it
    /// below the band. `None` where no part of the outline lies in the band.
    fn across(&self, (top, bottom): (Length, Length)) -> Option<(Length, Length)> {
        let (low, high) = (top - self.distances.bottom, bottom + self.distances.top);
        let closing = self.points.last().zip(self.points.first());
        let edges = self
            .points
            .windows(2)
            .filter_map(|pair| pair.first().zip(pair.get(1)))
            .chain(closing);
        let mut xs = edges
            .filter_map(|(&a, &b)| inside_band(a, b, (low, high)))
            .flatten();
        let first = xs.next()?;
        let (left, right) = xs.fold((first, first), |(l, r), x| (l.min(x), r.max(x)));
        Some((left - self.distances.left, right + self.distances.right))
    }
}

/// The horizontal places of the ends of the part of the edge from `a` to `b` that lies
/// strictly between `low` and `high` down the page, none where no part does.
fn inside_band(
    (ax, ay): (Length, Length),
    (bx, by): (Length, Length),
    (low, high): (Length, Length),
) -> Option<[Length; 2]> {
    if ay == by {
        return (low < ay && ay < high).then_some([ax, bx]);
    }
    let (top, bottom) = (ay.min(by), ay.max(by));
    if bottom <= low || top >= high {
        return None;
    }
    let at = |y: Length| {
        let part = i128::from((y - ay).units()) * i128::from((bx - ax).units())
            / i128::from((by - ay).units());
        ax + Length::from_units(i64::try_from(part).unwrap_or_default())
    };
    Some([at(low.max(top)), at(high.min(bottom))])
}

impl Square {
    /// The left and right edges that a line from `top` to `bottom` keeps out of: the bounds
    /// with the wrap distances, or the outline's on the line's band. `None` where the line
    /// does not meet the outline.
    pub(super) fn across(&self, band: (Length, Length)) -> Option<(Length, Length)> {
        match &self.outline {
            Some(outline) => outline.across(band),
            None => Some((self.left, self.right)),
        }
    }

    /// Where a line of `height` with its top at `top` (with `before` of its paragraph's own
    /// space before held above it), which meets this drawing's wrap and has no room beside it in
    /// the piece from `left` to `right`, goes: to [`Self::below`], or with [`Self::line_steps`]
    /// down from the line box's top (`top - before`), one `step + before` at a time, until it no
    /// longer meets the wrap, where the target's steps end (`decisions::step_end`), or beside an
    /// outline until the outline leaves it a piece at least [`NARROWEST_WRAP`] wide. The step
    /// is the line's single line under multiple spacing, and its height otherwise
    /// (`LineBox::step`).
    fn line_end(
        &self,
        (top, height, step, before): (Length, Length, Length, Length),
        (left, right): (Length, Length),
        quirks: &crate::quirks::Quirks,
    ) -> Length {
        if !self.line_steps || step <= Length::ZERO {
            return self.below;
        }
        let box_top = top - before;
        let box_step = step + before;
        let end = box_top + decisions::step_end(quirks, self.bottom - box_top, box_step);
        if self.outline.is_none() {
            return end;
        }
        // A step at the wrap's bottom or below it ends where the target's steps end.
        let mut at = box_top + box_step;
        while at < end.min(self.bottom) {
            let free = self
                .across((at + before, at + before + height))
                .is_none_or(|(a, b)| {
                    right.min(a) - left >= NARROWEST_WRAP || right - left.max(b) >= NARROWEST_WRAP
                });
            if free {
                return at;
            }
            at += box_step;
        }
        end
    }
}

/// Vertical wrap span of one line tested against the page's [`Square`] wraps.
#[derive(Clone, Copy, Debug)]
pub(super) struct LineWrap {
    pub(super) top: Length,
    pub(super) band: Length,
    pub(super) step: Length,
    /// Own `spaceBefore` above a paragraph's first line (tested for non-polygon wraps in all
    /// compatibility modes).
    pub(super) before: Length,
    /// Kept `spaceAfter` below a paragraph's last line (tested for non-polygon wraps in
    /// compatibility modes below 15).
    pub(super) after: Length,
}

impl Layout<'_> {
    /// Where a line whose wrap span is `span`, which starts at `start` from the column edge with
    /// `width`, may go beside the drawings of the page, as narrowed pieces, when a drawing is in
    /// its way. A drawing on the line's left moves its start to the wrap edge plus `kept`, the
    /// part of its start that it keeps beside a drawing; a frame or a floating table moves it to
    /// the wrap edge plus its whole start ([`StartPastWrap`]). `None` means that no drawing is in
    /// the way. A start of `None` means that the line does not fit beside the drawing and must go
    /// below it, to the returned top, which a tight or through wrap can give in steps of
    /// `span.step` (`Square::line_end`).
    pub(super) fn beside(
        &self,
        span: LineWrap,
        (start, width): (Length, Length),
        kept: Length,
    ) -> Option<Beside> {
        self.beside_matching(span, (start, width), kept, None)
    }

    fn beside_matching(
        &self,
        span: LineWrap,
        (start, width): (Length, Length),
        kept: Length,
        before_order: Option<usize>,
    ) -> Option<Beside> {
        let column_left = self.column.left;
        let column_right = column_left + self.column.width;
        let (meeting, across): (Vec<&Square>, Vec<(Length, Length)>) = self
            .squares
            .iter()
            .filter(|s| {
                before_order.is_none_or(|limit| s.anchor_order.is_some_and(|order| order < limit))
            })
            .filter_map(|s| {
                let (span_top, span_bottom) = if s.band_only {
                    (span.top, span.top + span.band)
                } else {
                    (span.top - span.before, span.top + span.band + span.after)
                };
                (span_top < s.bottom && span_bottom > s.top)
                    .then(|| {
                        s.across((span_top, span_bottom))
                            .filter(|&(edge_left, edge_right)| {
                                edge_left < column_right && edge_right > column_left
                            })
                            .map(|edges| (s, edges))
                    })
                    .flatten()
            })
            .unzip();
        let left = column_left + start;
        let right = left + width;
        let quirks = &self.context.quirks;
        let first_end = meeting
            .iter()
            .map(|s| {
                s.line_end(
                    (span.top, span.band, span.step, span.before),
                    (left, right),
                    quirks,
                )
            })
            .min()?;
        // Subtract wraps from the unindented column span so negative indents cannot create free
        // strips outside the column margins when wraps cover the column.
        let mut pieces = vec![(column_left, column_right)];
        for &(square_left, square_right) in &across {
            pieces = pieces
                .into_iter()
                .flat_map(|(a, b)| [(a, b.min(square_left)), (a.max(square_right), b)])
                .filter(|(a, b)| b > a)
                .collect();
        }
        let chosen = chosen_pieces(&meeting, &across, pieces);
        // Beside a wrap on its left, the line starts at the wrap edge and keeps part of its
        // start past it. Under `StartPastWrap::Whole` (frames and floating tables below mode 15),
        // a line whose kept indent past the wrap edge exceeds its normal start (such as a hanging-
        // indent first line) shifts even when the wrap itself is narrower than the line's indent.
        let is_whole = |edge: Length| {
            meeting.iter().zip(&across).any(|(square, &(_, right))| {
                right == edge && square.start_past == StartPastWrap::Whole
            })
        };
        let modern = self.uses_modern_floating_layout();
        let place = |(a, b): (Length, Length)| -> Option<NarrowedPiece> {
            let whole = is_whole(a);
            let wrap_edge = (a > column_left).then(|| a - column_left);
            let edge = if a > left.max(column_left)
                || (whole && wrap_edge.is_some_and(|edge| edge + kept > start))
            {
                wrap_edge
            } else {
                None
            };
            let from = edge.map_or(start, |edge| edge + if whole { start } else { kept });
            let piece_right = if b == column_right {
                right
            } else {
                b.min(right)
            };
            let raw_width = piece_right - (column_left + from);
            if modern && raw_width <= Length::ZERO {
                return None;
            }
            Some(NarrowedPiece {
                start: from,
                width: raw_width.max(Length::ZERO).min(width),
                edge,
            })
        };
        let mut placed = chosen.into_iter().filter_map(place);
        let Some(first) = placed.next() else {
            // Beside an outline, the line meets the wraps again where its steps end.
            if meeting.iter().any(|s| s.outline.is_some()) {
                return Some(Beside::Step(first_end));
            }
            return Some(Beside::Below(first_end));
        };
        let line_steps = meeting.iter().any(|s| s.line_steps);
        Some(Beside::Line(first, first_end, line_steps, placed.collect()))
    }

    /// The height of the band down from a line's top over which the line `size` meets the wraps
    /// of the page: its height, or its single line where the target tests that
    /// (`decisions::line_wrap_band`).
    pub(super) fn wrap_band(&self, size: &super::line::height::LineBox) -> Length {
        // From compatibility mode 15, a line that a line grid makes taller than its text meets
        // the wraps over its text, down to its baseline and descent, without the rest of the
        // grid's steps below.
        let single = if !size.multiple
            && self.uses_modern_floating_layout()
            && self.grid_pitch.is_some()
            && size.from_bottom == super::line::height::FromBottom::No
        {
            (size.baseline + size.descent).min(size.height)
        } else {
            size.step()
        };
        decisions::line_wrap_band(&self.context.quirks, (size.height, single))
    }

    /// In compatibility modes below 15, returns the vertical position to which a body paragraph
    /// with `w:keepLines` moves when one of its lines starts above a wrapped drawing's `top` yet
    /// overlaps that wrap's band: `(sq.top, true)` when the first line overlaps a wrap top (so the
    /// paragraph keeps its own space before below `sq.top`), or `(line_y, false)` when a later
    /// line at `line_y` is the first to overlap a wrap top.
    pub(super) fn keep_lines_wrap_target(
        &self,
        line_bands: &[(Length, Length)],
    ) -> Option<(Length, bool)> {
        if self.uses_modern_floating_layout()
            || self.column.cell.is_some()
            || self.story.is_some()
            || self.squares.is_empty()
        {
            return None;
        }
        let col_left = self.column.left;
        let col_right = col_left + self.column.width;
        let mut y = self.y;
        for (idx, &(height, band)) in line_bands.iter().enumerate() {
            let bottom = y + band;
            let hit = self
                .squares
                .iter()
                .filter(|sq| {
                    sq.start_past == StartPastWrap::FirstLineIndent
                        && sq.right > col_left
                        && sq.left < col_right
                        && y < sq.top
                        && sq.top < bottom
                })
                .map(|sq| sq.top)
                .min();
            if let Some(sq_top) = hit {
                return Some(if idx == 0 { (sq_top, true) } else { (y, false) });
            }
            y += height;
        }
        None
    }

    /// Moves the current position below every drawing that starts above it and reaches
    /// below it, after a clearing line break.
    pub(super) fn clear_floats(&mut self) {
        while let Some(below) = self
            .squares
            .iter()
            .filter(|s| s.top <= self.y && self.y < s.below)
            .map(|s| s.below)
            .max()
        {
            self.move_to(below);
        }
    }
}

/// How a line goes past a drawing in its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Beside {
    /// On the first free piece that the wraps let the text flow on, where the first of the
    /// drawings in the way ends, for a line that does not fit there after all, whether any of
    /// those drawings steps lines down by line height, and each further piece that the line goes
    /// on in, on the same baseline.
    Line(NarrowedPiece, Length, bool, Vec<NarrowedPiece>),
    /// Below the drawing, which ends here.
    Below(Length),
    /// Down to this top, where the steps of a line beside the outline of a wrap polygon end,
    /// and there beside the wraps that the line meets again.
    Step(Length),
}

/// The areas that a position counts from on one axis, each as its start and end.
#[derive(Clone, Copy, Debug)]
struct Areas {
    /// The page.
    page: (Length, Length),
    /// The space between the margins, or the text column that takes its place.
    text: (Length, Length),
    /// The start margin.
    start_margin: (Length, Length),
    /// The end margin.
    end_margin: (Length, Length),
}

impl Areas {
    /// The start and the end of the area `area` on this axis, which a position and a relative
    /// size count from alike.
    const fn of(&self, area: PageArea) -> (Length, Length) {
        match area {
            PageArea::Page => self.page,
            PageArea::Margin => self.text,
            PageArea::StartMargin => self.start_margin,
            PageArea::EndMargin => self.end_margin,
        }
    }
}

/// Why the layout has no letters of a line of text that fills its box.
enum NoLetters {
    /// The caller has no face of the line's family, nor the face that Word draws in its place.
    NoFace,
    /// The caller cannot give the outline of one of the letters.
    NoOutline,
}

/// The start of a drawing on one axis, from its `areas`; `paragraph` is where the anchor
/// paragraph starts. A position by offset or by share places the drawing's box, and the drawing
/// starts `inset` inside it; a share takes the part of its area that the target's `quirks` say.
/// When `center_in_twips` is true (legacy VML shapes), centered alignment floors the half-span
/// offset to whole twips.
fn place(
    quirks: &Quirks,
    position: Position,
    (size, lead, trail): (Length, Length, Length),
    inset: Length,
    areas: &Areas,
    paragraph: Length,
    center_in_twips: bool,
) -> Length {
    let (start, end) = match position.from {
        Relative::Area(area) => areas.of(area),
        Relative::Column => areas.text,
        // A drawing placed from its line counts from the top that its caller gives: the line's,
        // or the paragraph's where the target counts from it.
        Relative::Paragraph | Relative::Line => (paragraph, paragraph + size),
    };
    // An aligned drawing aligns its box together with the effect extent around it, such as a
    // shadow.
    match (position.align, position.share) {
        (Some(Align::Start | Align::Inside), _) => start + lead,
        (Some(Align::Center), _) => {
            let room = end - start - size - lead - trail;
            let half = if center_in_twips {
                let twip = Length::UNITS_PER_TWIP;
                Length::from_units(room.units().div_euclid(2 * twip) * twip)
            } else {
                room.div_toward_zero(2)
            };
            start + lead + half
        }
        (Some(Align::End | Align::Outside), _) => end - size - trail,
        // The file gives the share without a bound: a share whose part of the area does not
        // fit in a length places the drawing by its offset.
        (None, Some(share)) => {
            (end - start)
                .checked_mul(decisions::area_share(quirks, share))
                // The place keeps its part of a twip: it rounds to the nearest half-EMU, a half
                // up.
                .and_then(|part| part.checked_div_round(DRAWING_WHOLE))
                .map_or(start + position.offset, |part| start + part)
                + inset
        }
        (None, None) => start + position.offset + inset,
    }
}

/// The width and the height of a drawing's box where the layout places it, which a size
/// relative to an area of the page changes, so that a placed drawing needs no copy with
/// another size.
#[derive(Clone, Copy, Debug)]
pub(super) struct Size {
    /// The width.
    width: Length,
    /// The height.
    height: Length,
}

impl Size {
    /// A size `width` across and `height` down.
    pub(super) const fn new(width: Length, height: Length) -> Self {
        Self { width, height }
    }

    /// The size of the drawing's own extent.
    pub(super) const fn of(drawing: &Floating) -> Self {
        Self {
            width: drawing.width,
            height: drawing.height,
        }
    }

    /// This size with the height `height`.
    pub(super) const fn with_height(self, height: Length) -> Self {
        Self { height, ..self }
    }
}

/// The size of a drawing on the page: that of its extent, or for a shape or text box with a
/// size relative to an area of the page, that size less the drawing's effect extent at both
/// ends, since the relative size is that of the box with the effect extent around the drawing.
/// A picture keeps the size of its frame. The second value is how far the drawing starts inside
/// its box across and down: the effect extent at the left and at the top where the size on that
/// axis is relative, and zero where it is not. The target's `quirks` say what part of its area a
/// share takes and how that part becomes a size.
fn sized(
    quirks: &Quirks,
    drawing: &Floating,
    horizontal: &Areas,
    vertical: &Areas,
) -> (Size, (Length, Length)) {
    let mut size = Size::of(drawing);
    let mut inset = (Length::ZERO, Length::ZERO);
    if drawing.picture.is_some() {
        return (size, inset);
    }
    let effect = drawing.effect;
    // The file gives the share without a bound: a share whose part of the area does not fit
    // in a length keeps the size of the drawing's extent.
    let span = |(from, share): (PageArea, i64), areas: &Areas| {
        let (start, end) = areas.of(from);
        (end - start)
            .checked_mul(decisions::area_share(quirks, share))
            .map(|part| decisions::share_size(quirks, part.div_toward_zero(DRAWING_WHOLE)))
    };
    if let Some(width) = drawing.relative_width.and_then(|w| span(w, horizontal)) {
        size.width = width - effect.left - effect.right;
        inset.0 = effect.left;
    }
    if let Some(height) = drawing.relative_height.and_then(|h| span(h, vertical)) {
        if !drawing.fits_text {
            size.height = height - effect.top - effect.bottom;
        }
        inset.1 = effect.top;
    }
    (size, inset)
}

/// The paints of the fill and of the line of a shape's `look` in `theme`, as the target paints a
/// translucent color ([`decisions::translucent_paint`]), the line's with its width.
fn shape_paints(
    look: &ShapeLook,
    theme: &f_office_drawingml::theme::ShapeTheme,
    quirks: &Quirks,
) -> (Option<SolidPaint>, Option<(SolidPaint, Length)>) {
    let fill = look
        .fill(theme)
        .map(|color| decisions::translucent_paint(quirks, color));
    let line = look
        .line(theme)
        .map(|(rgb, alpha, width)| (decisions::translucent_paint(quirks, (rgb, alpha)), width));
    (fill, line)
}

/// The paint of a shape's item at `index`, of which the first `fill_items` fill its area and
/// the rest draw its line.
fn shape_paint(
    index: usize,
    fill_items: usize,
    (fill, line): (Option<SolidPaint>, Option<SolidPaint>),
) -> Option<SolidPaint> {
    if index < fill_items { fill } else { line }
}

/// The items of a drawing's shape in the order of painting, in three parts: those under its
/// line (its outer shadow, glow and reflection, its fill and an inner shadow over the fill), the
/// line's own, and an inner shadow of a shape without a fill, which lies over the line.
#[derive(Debug, Default)]
struct ShapeParts {
    under: Vec<Item>,
    line: Vec<Item>,
    over: Option<Item>,
}

impl ShapeParts {
    /// The parts of a shape whose effects `under` lie under its `items`, the first
    /// `fill_items` of which fill its area and the rest draw its line. An inner shadow lies over
    /// the shape's fill and under its line where the shape `has_fill`; without a fill, over its
    /// line.
    fn of(
        mut under: Vec<Item>,
        (mut items, fill_items): (Vec<Item>, usize),
        (has_fill, inner_shadow): (bool, Option<Item>),
    ) -> Self {
        let filled = if has_fill && inner_shadow.is_some() {
            1
        } else {
            fill_items
        };
        let line = items.split_off(filled.min(items.len()));
        under.extend(items);
        if has_fill {
            under.extend(inner_shadow);
            return Self {
                under,
                line,
                over: None,
            };
        }
        Self {
            under,
            line,
            over: inner_shadow,
        }
    }

    /// All the items, in the order of painting.
    fn into_items(self) -> Vec<Item> {
        let mut items = self.under;
        items.extend(self.line);
        items.extend(self.over);
        items
    }
}

/// A shape's `items`, whose first `fill_items` fill its area and the rest draw its line, each
/// solid one (a path or a rectangle in its paint's color) laid over what is under it at the
/// opacity of its paint ([`SolidPaint::layered_item`]). Gradients, patterns and pictures keep
/// their own opacity.
fn layered_solids(
    items: Vec<Item>,
    fill_items: usize,
    paints: (Option<SolidPaint>, Option<SolidPaint>),
) -> Vec<Item> {
    items
        .into_iter()
        .enumerate()
        .map(
            |(index, item)| match (shape_paint(index, fill_items, paints), &item) {
                (Some(paint), Item::Path(_) | Item::Rect(_)) => paint.layered_item(item),
                _ => item,
            },
        )
        .collect()
}

/// A shape's `items`, as [`layered_solids`] reads them, each solid one in the color that its
/// paint shows over white ([`SolidPaint::over_white`]), for a picture that mixes its colors
/// itself, such as the shape's reflection.
fn shown_over_white(
    items: &[Item],
    fill_items: usize,
    paints: (Option<SolidPaint>, Option<SolidPaint>),
) -> Vec<Item> {
    let mut shown = items.to_vec();
    for (index, item) in shown.iter_mut().enumerate() {
        let Some(paint) = shape_paint(index, fill_items, paints) else {
            continue;
        };
        match item {
            Item::Path(path) => path.color = paint.over_white(),
            Item::Rect(rect) => rect.color = paint.over_white(),
            Item::Glyphs(_)
            | Item::Gradient(_)
            | Item::Tiling(_)
            | Item::Image(_)
            | Item::Group(_) => {}
        }
    }
    shown
}

/// Whether `item` is cut by a text box's clip rectangle: glyph runs, filled rectangles, the
/// groups of a line's dashes, which are filled rectangles, those of its waves
/// ([`GroupPlaces::Points`]), table-cell clip groups, and layers of a translucent paint
/// ([`SolidPaint::layered`]) that hold only such items.
fn is_box_clipped(item: &Item) -> bool {
    match item {
        Item::Glyphs(_) | Item::Rect(_) => true,
        Item::Group(group) if group.clip.is_none() && group.places == GroupPlaces::Page => {
            group.items.iter().all(is_box_clipped)
        }
        Item::Group(group) => {
            matches!(
                group.places,
                GroupPlaces::Cell | GroupPlaces::Dashes { .. } | GroupPlaces::Points
            )
        }
        Item::Path(_) | Item::Gradient(_) | Item::Tiling(_) | Item::Image(_) => false,
    }
}

/// Groups contiguous clipped items of `text` under `clip`, keeping uncut items in paint order.
pub(super) fn wrap_box_clipped(text: Vec<Item>, clip: GroupClip) -> Vec<Item> {
    let mut out = Vec::new();
    let mut cut = Vec::new();
    for item in text {
        if is_box_clipped(&item) {
            cut.push(item);
        } else {
            if !cut.is_empty() {
                out.push(Item::Group(Group::of_page(
                    std::mem::take(&mut cut),
                    clip.clone(),
                )));
            }
            out.push(item);
        }
    }
    if !cut.is_empty() {
        out.push(Item::Group(Group::of_page(cut, clip)));
    }
    out
}

/// The items of a text box's `text` without the glyph runs and the filled rectangles that
/// start on a line that `on_hidden` leaves out, also inside the group of a table cell's clip,
/// which holds the cell's glyph runs and rectangles, and inside the group of a line's dashes,
/// whose dashes each start where they start. A cell's group or a line's group that keeps no
/// item is left out. The waves of a line ([`GroupPlaces::Points`]) start at the top of their clip.
fn without_hidden(text: Vec<Item>, on_hidden: &dyn Fn(Length) -> bool) -> Vec<Item> {
    text.into_iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) if run.glyphs.first().is_some_and(|g| on_hidden(g.y)) => None,
            Item::Rect(rect) if on_hidden(rect.y) => None,
            Item::Group(mut group)
                if matches!(group.places, GroupPlaces::Cell | GroupPlaces::Dashes { .. }) =>
            {
                group.items = without_hidden(group.items, on_hidden);
                (!group.items.is_empty()).then_some(Item::Group(group))
            }
            Item::Group(group)
                if group.places == GroupPlaces::Points
                    && group
                        .clip
                        .as_ref()
                        .and_then(GroupClip::bounds)
                        .is_some_and(|bounds| on_hidden(bounds.top)) =>
            {
                None
            }
            item => Some(item),
        })
        .collect()
}

/// Clamps negative vertical room to zero for Word text boxes and clipped shapes, while letting
/// unclipped shapes (`Room::Shape`) overflow upward.
fn box_vertical_room(drawing: &Floating, room: Length) -> Length {
    if drawing.room == Room::TextBox
        || drawing.vertical_overflow == crate::floating::VerticalOverflow::Clipped
    {
        room.max(Length::ZERO)
    } else {
        room
    }
}

/// The areas that a position counts from on one axis of a page of `length` with the margins
/// `start` and `end`.
fn areas(length: Length, start: Length, end: Length) -> Areas {
    Areas {
        page: (Length::ZERO, length),
        text: (start, length - end),
        start_margin: (Length::ZERO, start),
        end_margin: (length - end, length),
    }
}

/// The free pieces of a line, as left and right edges on the page in reading order, that the
/// wraps of the drawings in its way let it flow on, each at least [`NARROWEST_WRAP`] wide, or as
/// wide as the drawing beside it asks for ([`Square::narrowest`]). Beside
/// drawings whose text flows on both sides, the line fills every piece from left to right.
/// Beside one drawing whose text flows on one side, it fills that side of the drawing's edges on
/// the line's band, `across`, or the wider one, the left one of equal ones. Beside the bounds of
/// wrap polygons that are not their bounds and mixed wraps, it takes the widest piece, the
/// rightmost of equal ones. Frames and floating tables flow on both sides.
fn chosen_pieces(
    meeting: &[&Square],
    across: &[(Length, Length)],
    pieces: Vec<(Length, Length)>,
) -> Vec<(Length, Length)> {
    let usable: Vec<(Length, Length)> = pieces
        .into_iter()
        .filter(|&piece| piece.1 - piece.0 >= narrowest(meeting, piece))
        .collect();
    let widest = |usable: Vec<(Length, Length)>, rightmost: bool| -> Vec<(Length, Length)> {
        let best = if rightmost {
            usable.iter().copied().max_by_key(|&(a, b)| b - a)
        } else {
            usable.iter().copied().rev().max_by_key(|&(a, b)| b - a)
        };
        best.into_iter().collect()
    };
    if meeting.iter().all(|s| s.sides == Some(WrapSides::Both)) {
        return usable;
    }
    match (meeting, across) {
        ([square], [(left, right)]) => match square.sides {
            Some(WrapSides::Left) => usable.into_iter().filter(|(_, b)| b <= left).collect(),
            Some(WrapSides::Right) => usable.into_iter().filter(|(a, _)| a >= right).collect(),
            Some(WrapSides::Largest) => widest(usable, false),
            _ => widest(usable, true),
        },
        _ => widest(usable, true),
    }
}

/// The narrowest that the piece from `a` to `b` may be to take text: [`NARROWEST_WRAP`], or more
/// where a drawing of `meeting` that it ends at or starts from asks for more.
fn narrowest(meeting: &[&Square], (a, b): (Length, Length)) -> Length {
    meeting
        .iter()
        .filter(|square| b == square.left || a == square.right)
        .fold(NARROWEST_WRAP, |least, square| least.max(square.narrowest))
}

/// The distances `rect` of a preset's text rectangle from the edges of its box, mirrored with a
/// shape mirrored across or down (`flips`): Word lays the text out upright in the rectangle that
/// the mirrored outline shows, before it turns the text of a shape mirrored down.
const fn mirrored(rect: Edges<Length>, [across, down]: [bool; 2]) -> Edges<Length> {
    let (left, right) = if across {
        (rect.right, rect.left)
    } else {
        (rect.left, rect.right)
    };
    let (top, bottom) = if down {
        (rect.bottom, rect.top)
    } else {
        (rect.top, rect.bottom)
    };
    Edges {
        left,
        top,
        right,
        bottom,
    }
}

/// The visual `(width, height)` of `drawing` of `size` after whole quarter turns, or `None` when
/// the drawing is rotated by an arbitrary non-quarter angle.
fn visual_size(drawing: &Floating, size: Size) -> Option<(Length, Length)> {
    if drawing.text_path.as_ref().is_some_and(|t| t.rotation != 0) {
        return None;
    }
    if let Some(turn) = drawing.picture.as_ref().and_then(|p| p.turn) {
        if turn.xx == 0
            && turn.yy == 0
            && turn.yx.abs() == Turn::SCALE
            && turn.xy.abs() == Turn::SCALE
        {
            return Some((size.height, size.width));
        }
        if turn.yx == 0
            && turn.xy == 0
            && turn.xx.abs() == Turn::SCALE
            && turn.yy.abs() == Turn::SCALE
        {
            return Some((size.width, size.height));
        }
        return None;
    }
    let Some(look) = &drawing.look else {
        return Some((size.width, size.height));
    };
    let quarters = look.quarter_turns()?;
    if quarters % 2 != 0 {
        Some((size.height, size.width))
    } else {
        Some((size.width, size.height))
    }
}

/// Rotates `edges` clockwise by `quarters` (`1` for 90 degrees clockwise, `3` for 270 degrees).
const fn rotated_edges(edges: Edges<Length>, quarters: i64) -> Edges<Length> {
    if quarters == 1 {
        Edges {
            left: edges.bottom,
            top: edges.left,
            right: edges.top,
            bottom: edges.right,
        }
    } else {
        Edges {
            left: edges.top,
            top: edges.right,
            right: edges.bottom,
            bottom: edges.left,
        }
    }
}

/// The turn of the frame of a text box whose body turns its text, with how its glyphs lie on the
/// page, or `None` for upright text and for text that turns only with its shape.
const fn body_turn(turn: TextTurn) -> Option<(Turn, TurnedGlyphs)> {
    match turn {
        TextTurn::Down { .. } => Some((DOWN, TurnedGlyphs::WithLine)),
        TextTurn::Up { .. } => Some((UP, TurnedGlyphs::WithLine)),
        TextTurn::EastAsianDown { .. } => Some((DOWN, TurnedGlyphs::EastAsianUpright)),
        TextTurn::Upright | TextTurn::UprightSwapped(_) | TextTurn::WithShape => None,
    }
}

/// Rotates `items` about the center of the box `(x, y, size)` when `drawing` turns its text with
/// its shape, returning the frame places and the turn, if a rotation was applied.
fn apply_shape_turn(
    drawing: &Floating,
    (x, y): (Length, Length),
    size: Size,
    items: &mut [Item],
) -> Option<(Places, Turn)> {
    let turn = shape_text_turn(drawing)?;
    let centre = (
        x + size.width.div_toward_zero(2),
        y + size.height.div_toward_zero(2),
    );
    for item in items {
        turn_item(item, (centre, centre), turn, TurnedImages::TurnWithFrame);
    }
    Some(((centre, centre), turn))
}

/// The turn of a shape's text that turns with the shape about the box's center, or `None` for
/// text that does not turn with it.
fn shape_text_turn(drawing: &Floating) -> Option<Turn> {
    let turns = matches!(
        drawing.text_turn,
        TextTurn::WithShape
            | TextTurn::Down { with_shape: true }
            | TextTurn::Up { with_shape: true }
            | TextTurn::EastAsianDown { with_shape: true }
    );
    if !turns {
        return None;
    }
    let rotation = drawing.look.as_ref()?.text_rotation();
    if rotation == 0 {
        return None;
    }
    if let Some(quarters) = f_office_drawingml::shape::quarter_turns(rotation) {
        crate::picture::turn(quarters, [false, false])
    } else {
        crate::picture::any_turn(rotation, [false, false])
    }
}

/// Where the top left corner of the upright box of `drawing`, a drawing that is placed by offsets
/// at `x` and `y`, lies when the box is drawn `drawn` high in place of its `declared` height. Word
/// turns the declared box about its center; a box on its side then grows or shrinks to the height
/// of its text from the top left corner that it has on the page, not about its center. Another
/// box keeps its place. Only a DrawingML text box that fits its text is known to do so, and not
/// one that keeps its text upright, whose shape keeps the `declared` height.
fn sideways_fitted_place(
    drawing: &Floating,
    (x, y): (Length, Length),
    declared: Length,
    drawn: Length,
) -> (Length, Length) {
    let by_offsets = drawing.h.align.is_none() && drawing.v.align.is_none();
    let sideways = drawing
        .look
        .as_ref()
        .is_some_and(|look| text_path::swaps_sides(look.text_rotation()));
    if !drawing.fits_text
        || matches!(drawing.text_turn, TextTurn::UprightSwapped(_))
        || !by_offsets
        || !sideways
        || drawing.written_in == crate::floating::DrawingMarkup::Vml
    {
        return (x, y);
    }
    let half = (drawn - declared).div_toward_zero(2);
    (x + half, y - half)
}

/// Fitted height of an `a:spAutoFit` text box whose text ends at `text_end` inside a box starting
/// at `y` with `insets` and declared height `declared`: equals `text_end + bottom - y` when the
/// vertical insets fit in `declared`, and caps the inset contribution at `declared` when
/// `top + bottom > declared`.
fn fitted_box_height(
    text_end: Length,
    y: Length,
    insets: Edges<Length>,
    declared: Length,
) -> Length {
    let excess = (insets.top + insets.bottom - declared).max(Length::ZERO);
    text_end + insets.bottom - y - excess
}

/// The parts of a compound line of `compound` across its width, a band and a gap in turn from
/// the side of the normal `(dy, -dx)` of its direction: each band and gap's share of the width.
pub(super) const fn compound_parts(compound: CompoundLine) -> &'static [i64] {
    match compound {
        CompoundLine::Single => &[1],
        CompoundLine::Double => &[1, 1, 1],
        CompoundLine::ThickThin => &[COMPOUND_LINE_THICK_PARTS, 1, 1],
        CompoundLine::ThinThick => &[1, 1, COMPOUND_LINE_THICK_PARTS],
        CompoundLine::Triple => &[1, 1, 2, 1, 1],
    }
}

#[cfg(test)]
mod tests;
