//! Floating tables, which lie at their own place while the text flows around them.

use f_office_units::{Edges, Length};

use super::{Paging, Shape, TableGrid};
use crate::floating::WrapSides;
use crate::layout::floating::{Square, StartPastWrap, keep_wrap};
use crate::layout::{Column, Layout, decisions};
use crate::params::NARROWEST_WRAP;
use crate::props::{Align, Anchor};
use crate::styles::TableStyle;
use crate::table::{Table, TablePlacement};

impl Layout<'_> {
    /// Lays out a floating table at its place without moving the text, and keeps the text
    /// away from the table's box and the distances around it.
    pub(super) fn floating_table(
        &mut self,
        table: &Table,
        style: TableStyle,
        place: TablePlacement,
    ) {
        let early = place.vertical != Anchor::Text
            && self.column.cell.is_none()
            && self.story.is_none()
            && self.page.is_none();
        self.advance_held_table(early);
        let rules = self.settings.mode_rules;
        let outer = self.column.clone();
        let least = self.least_widths_for(table, &style);
        let probe = TableGrid::new_with_join(
            table,
            style.clone(),
            &outer,
            self.shape_context(),
            &least,
            super::join::TableJoin::default(),
        );
        // The grid of a right-to-left table runs the other way, so its edges are the smallest
        // and the largest grid line.
        let (outer_left, outer_width) = (outer.left, outer.width);
        let start = probe.lines.iter().copied().min().unwrap_or(outer_left);
        let total = probe.lines.iter().copied().max().unwrap_or(start) - start;
        let (left, width) = self.floating_table_frame(place.horizontal, &outer);
        // A nested table takes the edge rule of mode 15 in every mode, also when it floats.
        let edge_rules = rules.for_table(outer.cell.is_some());
        let x = self.floating_table_x(&probe, place, (left, width, total), edge_rules);
        let column = Column {
            left: outer_left + x - start,
            ..outer.clone()
        };
        let mut shape = Shape::new(table, style, &column, &self.shape_context(), &least);
        let Edges {
            left: before,
            top: above,
            right: after,
            bottom: below,
        } = place.distance;
        let room = (x - before - outer_left).max(outer_left + outer_width - x - total - after);
        let no_side_room = place.vertical == Anchor::Text && room < NARROWEST_WRAP;
        // On targets whose floating tables break across pages, a full-width body/cell table
        // hanging on the text with vertical room above it (`tblpY > topFromText`) still floats so
        // following paragraphs can fit into that room above the table.
        let floats_above = place.y > above
            && self.story.is_none()
            && self.fragment.is_none()
            && decisions::floating_breaks(&self.context.quirks, || ()).is_some();
        let in_body = outer.cell.is_none() && self.story.is_none() && self.page.is_none();
        let upward_table = (outer.cell.is_some() || in_body)
            && place.vertical == Anchor::Text
            && place.y < Length::ZERO
            && self.fragment.is_none();
        if no_side_room && !floats_above && !upward_table {
            self.table_in_flow(&mut shape, (column, outer), (place.y, below));
            return;
        }
        let (upward_slot, pinned) = self.table_upward_slot(upward_table, outer.cell.is_some());
        // A floating table in a cell of a row that splits stays in one part of the row: its
        // cells start side by side, so their lines do not tell where a page is full.
        let held = self.hold_parts();
        // Any floating table consumes the space after the paragraph before it into the flow
        // (unless contextual spacing removes it before the first cell paragraph) so the following
        // paragraph keeps its own space before and does not collapse spacing across the table.
        let table_prev = self.advance_before_table(table);
        if no_side_room {
            self.after_break = false;
            self.place_column_top();
        }
        let flow = self.y;
        self.column = column;
        let top = self.resolve_floating_table_top(
            &mut shape,
            place,
            (flow, outer.cell.is_some()),
            (outer_left, x, start),
            (x - before, x + total + after),
            (no_side_room, pinned.as_ref().map(|u| u.y)),
        );
        let top = self.kept_on_page(&mut shape, (top, flow), place, outer.cell.is_some());
        let outer_table_prev = std::mem::replace(&mut self.table_prev_style, table_prev);
        let (start_page, end_top, bottom, broke, start_part_bottom) =
            self.placed_rows(&mut shape, (top, flow), outer, place);
        let start_bottom = start_part_bottom.unwrap_or_else(|| self.body_bottom_of(start_page));
        self.table_prev_style = outer_table_prev;
        self.previous = None;
        self.cell_start = crate::layout::CellStart::after_table(self.column.cell.is_some());
        // In a table cell, the cell's content reaches down to the table's bottom.
        self.cell_floor = self.cell_floor.map(|floor| floor.lowered(bottom, true));
        self.finish_floating_table_wrap(
            (start_page, early, broke, no_side_room),
            (flow, top, bottom),
            (x - before, x + total + after),
            (above, below, start_bottom, end_top),
            (upward_slot, pinned),
        );
        self.release_parts(held);
    }

    /// Consumes the preceding paragraph's space-after before `table` (unless contextual spacing
    /// removes it against the first paragraph of the first cell) and returns the preceding style
    /// for `table_prev_style`.
    pub(super) fn advance_before_table(&mut self, table: &Table) -> Option<String> {
        let prev = self.previous.take();
        if let Some(previous) = &prev {
            let first = table
                .rows
                .first()
                .and_then(|r| r.cells.first())
                .and_then(|c| c.blocks.first());
            let drops = match first {
                Some(crate::body::Block::Paragraph(p)) => {
                    let props = self.styles.paragraph_properties_without_list_level(
                        &p.props,
                        self.column.cell.as_deref(),
                    );
                    previous.drops_after_before(props.style.as_deref())
                }
                _ => false,
            };
            if !drops {
                self.advance_space(previous.after);
            }
        }
        prev.map_or_else(|| self.cell_prev_style.clone(), |p| p.style)
    }

    /// Computes the vertical top of a floating table, reusing `pinned_top` during pass 2 of a
    /// cell's upward-wrap layout and otherwise clamping cell text-anchored tables to `cell_top`.
    fn resolve_floating_table_top(
        &mut self,
        shape: &mut Shape,
        place: TablePlacement,
        (flow, in_cell): (Length, bool),
        (outer_left, x, start): (Length, Length, Length),
        span: (Length, Length),
        (no_side_room, pinned_top): (bool, Option<Length>),
    ) -> Length {
        if let Some(y) = pinned_top {
            return y;
        }
        let (page_h, margin_top, margin_bottom) = self.vertical_page_margins();
        let (anchor, room) = match place.vertical {
            Anchor::Page => (Length::ZERO, page_h),
            Anchor::Margin => (margin_top, page_h - margin_top - margin_bottom),
            // The text anchor lies below the space after the paragraph before the table, which
            // has already been advanced into `flow`.
            Anchor::Text => (flow, Length::ZERO),
        };
        let mut raw = self.floating_table_top(shape, place, (anchor, room), (outer_left, x, start));
        if in_cell
            && place.vertical == Anchor::Text
            && let Some(ct) = self.cell_top
        {
            raw = raw.max(ct);
        }
        self.clear_overlapping_table_wraps(raw, span, no_side_room)
    }

    /// The top of a floating table of the body placed from the page or the margin at an offset
    /// down, which puts it at `top`, where its rows break across pages: on a target that keeps
    /// on the page the part of the table that its page holds when its rows are laid out from
    /// `flow`, its place in the flow and the current place, no lower than where that part ends
    /// at the page's bottom edge. Other tables keep `top`.
    fn kept_on_page(
        &mut self,
        shape: &mut Shape,
        (top, flow): (Length, Length),
        place: TablePlacement,
        in_cell: bool,
    ) -> Length {
        let placed =
            matches!(place.vertical, Anchor::Page | Anchor::Margin) && place.y_align.is_none();
        let in_body = !in_cell && self.story.is_none() && self.fragment.is_none();
        let quirks = self.context.quirks;
        if !placed || !in_body || decisions::floating_breaks(&quirks, || ()).is_none() {
            return top;
        }
        decisions::floating_break_top(&quirks, top, || {
            let (page_height, _, _) = self.vertical_page_margins();
            page_height - (self.first_part_bottom(shape) - flow)
        })
    }

    /// Records the wrap box of a floating table (or advances below a broken full-width table),
    /// and queues an upward-wrap pass when a negative-`tblpY` text-anchored floating table in the
    /// body or a table cell rises above `flow`.
    fn finish_floating_table_wrap(
        &mut self,
        (start_page, early, broke, no_side_room): (usize, bool, bool, bool),
        (flow, top, bottom): (Length, Length, Length),
        span: (Length, Length),
        (above, below, start_bottom, end_top): (Length, Length, Length, Length),
        (upward_slot, pinned): (Option<(bool, usize)>, Option<crate::layout::UpwardWrap>),
    ) {
        if no_side_room && broke {
            // A broken full-width table starts at the top of its final column/page, leaving no
            // room above or beside it; continue directly below its bottom distance.
            self.move_to(bottom + below);
            return;
        }
        if let Some(pinned) = pinned {
            if matches!(upward_slot, Some((false, _))) {
                self.output.found.upward.push(pinned);
            }
            return;
        }
        // The text flows on both sides of a floating table where there is room, and above it
        // where vertical room precedes `top - above`.
        let end_square = self.record_floating_table_wrap(
            (start_page, early, broke),
            span,
            (top - above, start_bottom + below),
            (end_top - above, bottom + below),
        );
        if let Some((in_cell, ordinal)) = upward_slot
            && end_square.top < flow
        {
            let entry = crate::layout::UpwardWrap {
                page: start_page,
                ordinal,
                y: top,
                wrap: crate::layout::UpwardShape::Square(end_square),
            };
            if in_cell {
                self.cell_upward_found.push(entry);
            } else if !broke && flow > self.column_top {
                self.output.found.upward.push(entry);
            }
        }
    }

    /// Returns the horizontal anchor frame `(left, width)` for a floating table.
    ///
    /// Inside an upright table cell, `horzAnchor="page"` anchors to the cell's inner box inside
    /// its borders (ignoring side cell margins), while `margin` and `text` anchor to the cell's
    /// text area.
    fn floating_table_frame(&self, horizontal: Anchor, outer: &Column) -> (Length, Length) {
        if let Some(cell_box) = outer.cell_box {
            return match horizontal {
                Anchor::Page => cell_box,
                Anchor::Margin | Anchor::Text => (outer.left, outer.width),
            };
        }
        if outer.cell.is_some() {
            return (outer.left, outer.width);
        }
        let section = self.section;
        match horizontal {
            Anchor::Page => (Length::ZERO, section.width),
            Anchor::Margin => (section.left, section.width - section.left - section.right),
            Anchor::Text => (outer.left, outer.width),
        }
    }

    /// Allocates an upward-wrap slot for a negative-`tblpY` text-anchored floating table in the
    /// body or inside a cell and returns its pinned pass-1 placement when replaying pass 2.
    fn table_upward_slot(
        &mut self,
        active: bool,
        in_cell: bool,
    ) -> (Option<(bool, usize)>, Option<crate::layout::UpwardWrap>) {
        if !active {
            return (None, None);
        }
        if in_cell {
            let ordinal = self.cell_floatings;
            self.cell_floatings += 1;
            let pinned = self
                .cell_upward_earlier
                .iter()
                .find(|u| u.ordinal == ordinal)
                .cloned();
            return (Some((true, ordinal)), pinned);
        }
        let ordinal = self.body_floatings;
        self.body_floatings += 1;
        let page = self.output.pages.len();
        let pinned = self
            .context
            .earlier
            .wraps
            .upward
            .iter()
            .find(|u| u.ordinal == ordinal && u.page == page)
            .cloned();
        (Some((false, ordinal)), pinned)
    }

    /// Advances to a new page when an earlier pass found that a page- or margin-anchored floating
    /// table's wrap pushed preceding text onto a later page so the table itself starts there.
    fn advance_held_table(&mut self, early: bool) {
        let held = early
            && self
                .context
                .earlier
                .wraps
                .held
                .squares
                .get(self.output.found.squares.len())
                .is_some_and(|&page| page > self.output.pages.len())
            && !self.page_has_no_line();
        if held {
            self.new_page();
            self.previous = None;
        }
    }

    /// Records the wrap box of a floating table, participating in early-pass page wraps when
    /// `early` is set (page- or margin-anchored body table) so preceding text on the page wraps
    /// around it and moves the table to the next page when its wrap overflows the page.
    fn record_floating_table_wrap(
        &mut self,
        (start_page, early, broke): (usize, bool, bool),
        (left, right): (Length, Length),
        (start_top, start_bottom): (Length, Length),
        (end_top, end_bottom): (Length, Length),
    ) -> Square {
        let start_past = if self.uses_modern_floating_layout() {
            StartPastWrap::FirstLineIndent
        } else {
            StartPastWrap::Whole
        };
        let make_square = |top: Length, bottom: Length| Square {
            top,
            bottom,
            left,
            right,
            below: bottom,
            sides: Some(WrapSides::Both),
            line_steps: false,
            band_only: false,
            outline: None,
            narrowest: NARROWEST_WRAP,
            start_past,
            table: true,
            anchor_order: None,
        };
        let end_square = make_square(end_top, end_bottom);
        if broke {
            self.squares.push(end_square.clone());
            if early {
                self.output
                    .found
                    .squares
                    .push((start_page, make_square(start_top, start_bottom)));
            }
        } else {
            keep_wrap(
                (start_page, early),
                end_square.clone(),
                &mut self.squares,
                &mut self.output.found.squares,
                &self.context.earlier.wraps.squares,
            );
        }
        end_square
    }

    /// Pushes `top` below any earlier floating-table wrap on the page that overlaps `top` across
    /// `[left, right]` when `no_side_room` is set, so back-to-back full-width floating tables
    /// stack instead of overlapping.
    fn clear_overlapping_table_wraps(
        &self,
        mut top: Length,
        (left, right): (Length, Length),
        no_side_room: bool,
    ) -> Length {
        if !no_side_room {
            return top;
        }
        while let Some(next) = self
            .squares
            .iter()
            .filter(|sq| sq.table && sq.right > left && sq.left < right)
            .filter(|sq| sq.top <= top && top < sq.bottom)
            .map(|sq| sq.below)
            .max()
        {
            top = next;
        }
        top
    }

    /// Vertical top of a floating table from its anchor, offset, and alignment. An alignment
    /// down has nothing to align in when the table hangs on the text: the table stands at its
    /// anchor. An alignment wins over the offset down.
    fn floating_table_top(
        &mut self,
        shape: &mut Shape,
        place: TablePlacement,
        (anchor, room): (Length, Length),
        (outer_left, x, start): (Length, Length, Length),
    ) -> Length {
        let offset = place.y_align.map_or(place.y, |_| Length::ZERO);
        let aligned = place.y_align.filter(|_| place.vertical != Anchor::Text);
        match aligned {
            None => {
                anchor + offset
                    - decisions::floating_table_rise(&self.context.quirks, place.vertical)
            }
            Some(Align::Start | Align::Inside) => anchor + offset,
            Some(align) => {
                let mark = self.mark();
                self.move_to(Length::ZERO);
                self.rows(shape, (Paging::Whole, None));
                let height = self.y;
                self.rewind(&mark);
                self.column = Column {
                    left: outer_left + x - start,
                    ..self.column.clone()
                };
                if align == Align::Center {
                    anchor + (room - height).div_toward_zero(2)
                } else {
                    anchor + room - height
                }
            }
        }
    }

    /// Lays out a table that hangs on the text and leaves no room beside it in the flow, `y`
    /// below the space after the paragraph before it, in `column`, and goes back to `outer`
    /// `below` under the table's bottom. It breaks as a table in the flow does: across pages in
    /// the body, and between the parts of a row that splits in a cell.
    fn table_in_flow(
        &mut self,
        shape: &mut Shape,
        (column, outer): (Column, Column),
        (y, below): (Length, Length),
    ) {
        self.after_break = false;
        let table_prev = self.advance_before_table(shape.grid.table);
        self.place_column_top();
        let outer_table_prev = std::mem::replace(&mut self.table_prev_style, table_prev);
        self.y += y;
        let paging = if outer.cell.is_none() {
            Paging::ByBottom
        } else {
            Paging::Whole
        };
        self.column = column;
        self.rows(shape, (paging, None));
        self.table_prev_style = outer_table_prev;
        self.y += below;
        self.column = outer;
        self.previous = None;
        self.cell_start = crate::layout::CellStart::after_table(self.column.cell.is_some());
    }

    /// Lays out the rows of a floating table from `top` down, and goes back to `flow`, the
    /// place of the text, in the column `outer`. Returns the starting page, the top and bottom of
    /// the table's part in the column where it ends, and whether the table split across columns or
    /// pages. On a target where a floating table breaks across pages, one of the body breaks at
    /// the body's end, and its rest starts at the top of the next column or page; when row 0 of a
    /// text-anchored table with a positive `tblpY` moves whole onto the next column or page, it
    /// keeps that offset below the new column top and following text resumes at the new column top
    /// so it can flow into the room above the table.
    fn placed_rows(
        &mut self,
        shape: &mut Shape,
        (top, flow): (Length, Length),
        outer: Column,
        place: TablePlacement,
    ) -> (usize, Length, Length, bool, Option<Length>) {
        let breaks = decisions::floating_breaks(&self.context.quirks, || {
            self.story.is_none() && outer.cell.is_none()
        })
        .unwrap_or(false);
        let by_bottom = place.vertical == Anchor::Text
            || self.settings.mode_rules.fits_floating_rows_by_bottom();
        let paging = match (breaks, by_bottom) {
            (false, _) => Paging::Whole,
            (true, true) => Paging::ByBottom,
            (true, false) => Paging::ByTop,
        };
        let overflow_offset = (place.vertical == Anchor::Text && place.y_align.is_none())
            .then_some(place.y)
            .filter(|&y| y > Length::ZERO)
            .unwrap_or(Length::ZERO);
        let start_flow_shift = if breaks && !by_bottom && place.vertical != Anchor::Text {
            (flow - top).max(Length::ZERO)
        } else {
            Length::ZERO
        };
        let area = (self.output.pages.len(), self.column_index);
        self.move_to(top);
        let outcome = self.rows_with_overflow_offset(
            shape,
            (paging, None),
            overflow_offset,
            start_flow_shift,
        );
        let bottom = self.y;
        self.column = outer;
        let (start_area, start_top, start_flow) = match outcome.moved_whole {
            Some((new_area, new_top)) => (new_area, new_top, self.column_top),
            None => (area, top, flow),
        };
        let current = (self.output.pages.len(), self.column_index);
        if current != area
            && let Some(&(left, width)) = self.columns.get(self.column_index)
        {
            self.column.left = left;
            self.column.origin = left;
            self.column.width = width;
        }
        if current == start_area {
            self.move_to(start_flow);
            return (
                start_area.0,
                start_top,
                bottom,
                false,
                outcome.start_part_bottom,
            );
        }
        self.move_to(self.column_top);
        (
            start_area.0,
            self.column_top,
            bottom,
            true,
            outcome.start_part_bottom,
        )
    }

    /// Horizontal visual left grid edge of a floating table placed by `place` in `(left, width)`.
    fn floating_table_x(
        &self,
        probe: &TableGrid,
        place: TablePlacement,
        (left, width, total): (Length, Length, Length),
        edge_rules: crate::mode::ModeRules,
    ) -> Length {
        if let Some(align) = place
            .x_align
            .map(|align| align.on_page(self.current_page_is_even()))
        {
            let base = match align {
                Align::Start | Align::Inside => left,
                Align::Center => left + (width - total).div_toward_zero(2),
                Align::End | Align::Outside => left + width - total,
            };
            base + probe.align_shift(align, true, edge_rules)
        } else {
            let offset = place.x.map_or(Length::ZERO, |x| {
                x - decisions::floating_table_shift_left(&self.context.quirks)
            });
            left + offset + probe.offset_shift(edge_rules)
        }
    }
}
