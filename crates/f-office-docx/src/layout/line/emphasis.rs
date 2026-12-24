//! The emphasis marks at the characters of a line (`w:em`) and the room that the line makes for
//! them.

use f_office_paint::{Glyph as PaintGlyph, GlyphRun, Item, Rgb};
use f_office_units::Length;
use f_office_units::scale::LINE;

use super::draw::upright_east_asian;
use super::height::{GridPlace, LineBox, WholeDots};
use crate::grid::Device;
use crate::layout::{Layout, Within};
use crate::lines::{Line, LineEnd, Piece};
use crate::params::{EMPHASIS_BARE, EMPHASIS_ROOM};
use crate::props::LineSpacing;
use crate::text::{EmphasisGlyph, Face, FaceIndex};

/// The room that a line makes for its marks above and below its text.
#[derive(Clone, Copy, Default)]
struct Room {
    above: Length,
    below: Length,
}

impl Room {
    /// On how many sides of the text it lies.
    fn sides(self) -> i64 {
        i64::from(self.above > Length::ZERO) + i64::from(self.below > Length::ZERO)
    }
}

impl LineBox {
    /// The box with `room` for emphasis marks, on a line whose single line is `single` high,
    /// objects included. `multiple` is its spacing in 240ths of single spacing where that alone
    /// sets its height, on no line grid and beside no taller object.
    ///
    /// A line that is higher than its single line by the room or more holds it already: its
    /// height stays, and its baseline goes down as far as the room above the text lacks, or up as
    /// far as the space above the text can give to the room below. Any other line grows by the
    /// room.
    fn with_room(
        mut self,
        room: Room,
        (single, drop_added): (Length, Length),
        multiple: Option<i64>,
        dot: &Device,
    ) -> Self {
        let (grown, down) = self.room_moves(room, (single, drop_added), multiple);
        // The baseline of a line in the steps of a grid lies whole dots below their top.
        let down = self.grid_place.map_or(down, |_| dot.snap(down));
        self.grid_place = self.grid_place.map(|grid| GridPlace {
            parts: None,
            ..grid
        });
        self.dots_baseline = self.dots_baseline.map(|dots| match dots {
            WholeDots::Offset(offset) => WholeDots::Offset(offset + dot.snap(down)),
            WholeDots::Held(ascent) => WholeDots::Held(ascent + dot.snap(down)),
        });
        self.single = self
            .single
            .map(|(ascent, descent)| (ascent + room.above, descent + room.below));
        self.centered = None;
        if grown != Length::ZERO {
            self.rest = 0;
        }
        self.twips = self.twips.filter(|_| grown == Length::ZERO);
        self.ascent += room.above;
        self.descent += room.below;
        self.height += grown;
        self.text_height += grown;
        self.baseline += down;
        self.text_bottom += down + room.below;
        self
    }

    /// How much higher `room` makes the line, and how far down it moves the baseline
    /// ([`Self::with_room`]).
    fn room_moves(
        &self,
        room: Room,
        (single, drop_added): (Length, Length),
        multiple: Option<i64>,
    ) -> (Length, Length) {
        let both = room.above + room.below;
        // Rounded lengths would not tell the spacing that gives exactly the room.
        let holds = multiple.map_or(self.height >= single + both, |n| {
            let (part, whole) = EMPHASIS_ROOM;
            (n - LINE) * whole >= room.sides() * part * LINE
        });
        if !holds {
            return (both, room.above);
        }
        let over = if multiple.is_some() {
            Length::ZERO
        } else {
            (self.baseline + self.descent + drop_added - single).max(Length::ZERO)
        };
        (Length::ZERO, (room.above - over).max(-room.below))
    }
}

impl Layout<'_> {
    /// The box `size` of a line with the spacing `rule`, with the room for its emphasis marks: a
    /// share of its single line above the text, below it or on both sides
    /// ([`crate::quirks::EmphasisMarks::ByLanguage`]). A line without marks, and one of exact
    /// height, keeps its box. `mark` is the paragraph mark's face on the line that holds it, and
    /// `drop_added` is any extra height added below the text by [`super::height::below_text`].
    pub(super) fn with_emphasis_room(
        &self,
        mut size: LineBox,
        line: &Line,
        rule: LineSpacing,
        mark: Option<FaceIndex>,
        drop_added: Length,
    ) -> LineBox {
        let (above, below) = self.emphasis_sides(line, mark);
        if matches!(rule, LineSpacing::Exact(_)) || !(above || below) {
            return size;
        }
        let excess = self.object_excess(line, rule, size.ascent, size.descent);
        // An object taller than the text stands on the baseline, with the text's descent below
        // it unless it stands alone.
        let below_object = if excess > Length::ZERO {
            size.text_bottom - size.baseline
        } else {
            Length::ZERO
        };
        let single = size.ascent + size.descent + excess + below_object + drop_added;
        // At least spacing below the object's height leaves out the descent below the object, but
        // not on a line with marks.
        if matches!(rule, LineSpacing::AtLeast(_)) {
            let lacking = (single - size.height).max(Length::ZERO);
            size.height += lacking;
            size.text_height += lacking;
        }
        // Spacing below single spacing lowers the room as it does the line.
        let (part, whole) = EMPHASIS_ROOM;
        let share = (single.min(size.height) * part).div_round(whole);
        let room_if = |marked: bool| if marked { share } else { Length::ZERO };
        let room = Room {
            above: room_if(above),
            below: room_if(below),
        };
        let free = self.grid_pitch.is_none() && excess <= Length::ZERO;
        size.with_room(
            room,
            (single, drop_added),
            multiple_of(rule).filter(|_| free),
            &self.device,
        )
    }

    /// Whether the line holds text whose marks need room above it, and below it: a character,
    /// also a space, a tab, the line break that ends the line, or the paragraph's `mark`.
    fn emphasis_sides(&self, line: &Line, mark: Option<FaceIndex>) -> (bool, bool) {
        let end = match line.end {
            LineEnd::Break(face) => face,
            _ => None,
        };
        let text = line.placed.iter().filter_map(|placed| match placed.piece {
            Piece::Glyph(glyph) => Some(glyph.face),
            Piece::Tab(face) | Piece::LabelTab(face) | Piece::PositionTab(face, _) => face,
            _ => None,
        });
        text.chain(end)
            .chain(mark)
            .filter_map(|face| self.shaper.faces().get(face)?.emphasis)
            .fold((false, false), |(above, below), emphasis| {
                (above || !emphasis.room_below, below || emphasis.room_below)
            })
    }

    /// Draws the emphasis marks of `line`, whose pieces lie between `edges` on the page and in
    /// right-to-left text where `rtl` says so, from the line's `baseline`. The marks carry no
    /// text.
    pub(super) fn draw_emphasis(
        &mut self,
        (line, rtl): (&Line, &[bool]),
        edges: &[(Length, Length)],
        baseline: Length,
    ) {
        let mut marks: Vec<GlyphRun> = Vec::new();
        for (index, (placed, &(left, right))) in line.placed.iter().zip(edges).enumerate() {
            let middle = left + (right - left).div_toward_zero(2);
            let reversed = rtl.get(index) == Some(&true);
            for run in self.mark_runs(placed.piece, (middle, baseline), reversed) {
                join_mark(&mut marks, run);
            }
        }
        self.items.extend(marks.into_iter().map(Item::Glyphs));
    }

    /// The runs of the mark at `piece`, whose middle lies at `middle` on the line's `baseline`,
    /// in right-to-left text when `reversed`; none for a piece without a mark.
    fn mark_runs(
        &self,
        piece: Piece,
        (middle, baseline): (Length, Length),
        reversed: bool,
    ) -> Vec<GlyphRun> {
        let Some((mark, text)) = self.mark_at(piece) else {
            return Vec::new();
        };
        let Some(face) = self.shaper.faces().get(mark.face) else {
            return Vec::new();
        };
        let across = if reversed { -mark.across } else { mark.across };
        // On a line that aligns its pieces, the mark lies as a piece of its own font does.
        let drop = self.centered_middle.map_or(Length::ZERO, |shared| {
            self.centered_shift(shared, mark.face, face)
        });
        let lift = self.device.shift_dots(text.rise) + self.device.snap(mark.up);
        let at = (self.device.snap(middle + across), baseline + drop - lift);
        self.stood_up(self.mark_run((mark, face), text.color, at), mark.middle)
    }

    /// The run of a mark in a cell that keeps East Asian text upright: a mark that is an East
    /// Asian character stands up about the middle of its ink, which lies at `middle` right of
    /// its origin and above its baseline. Elsewhere, the run itself.
    fn stood_up(&self, run: GlyphRun, (right, above): (Length, Length)) -> Vec<GlyphRun> {
        match (self.east_asian_axis, self.column.within) {
            (Some(_), Within::TurnedFrame(_, turn, _)) => {
                let axis = run.size.div_toward_zero(2) + above - right;
                upright_east_asian(run, axis, turn, |_| right + above)
            }
            _ => vec![run],
        }
    }

    /// The mark at `piece` and the piece's face. A character has one unless it is white space,
    /// has no width of its own, as a mark on the character before it, or is one of
    /// [`EMPHASIS_BARE`].
    fn mark_at(&self, piece: Piece) -> Option<(EmphasisGlyph, &Face)> {
        let Piece::Glyph(glyph) = piece else {
            return None;
        };
        let bare = glyph.advance == Length::ZERO
            || glyph.ch.is_whitespace()
            || EMPHASIS_BARE.contains(&glyph.ch);
        let face = self.shaper.faces().get(glyph.face).filter(|_| !bare)?;
        Some((face.emphasis?.glyph?, face))
    }

    /// The run of one mark of the face `face` in `color`, whose glyph starts at `at`. It holds
    /// the mark's character, by which an upright cell stands it up or turns it.
    fn mark_run(
        &self,
        (mark, face): (EmphasisGlyph, &Face),
        color: Rgb,
        (x, y): (Length, Length),
    ) -> GlyphRun {
        let size = self.device.snap(face.size);
        let text = mark.ch.to_string();
        GlyphRun {
            font: face.font,
            size,
            color,
            glyphs: vec![PaintGlyph {
                id: mark.id,
                x,
                y,
                text_start: 0,
                text_end: u32::try_from(text.len()).unwrap_or(0),
            }],
            text,
            outline: None,
            filled: true,
            effect: false,
            turn: self
                .device
                .glyph_turn(size, &face.metrics, face.scale, false),
        }
    }
}

/// Adds the mark that `run` draws to `marks` without its text, in the last run where that draws
/// alike.
fn join_mark(marks: &mut Vec<GlyphRun>, mut run: GlyphRun) {
    run.text.clear();
    for glyph in &mut run.glyphs {
        (glyph.text_start, glyph.text_end) = (0, 0);
    }
    let look = |run: &GlyphRun| (run.font, run.size, run.color, run.turn);
    match marks.last_mut() {
        Some(last) if look(last) == look(&run) => last.glyphs.append(&mut run.glyphs),
        _ => marks.push(run),
    }
}

/// The multiple of single spacing of `rule`, in 240ths.
fn multiple_of(rule: LineSpacing) -> Option<i64> {
    match rule {
        LineSpacing::Auto(n) => Some(n),
        _ => None,
    }
}
