//! The gap minimums of fractions: a part of a fraction whose ink comes closer to the bar than
//! the `MATH` table's gap minimum moves away from the bar, with all that it holds.

use std::collections::HashMap;
use std::ops::Range;

use f_office_units::Length;

use crate::body::GapMinimum;
use crate::grid::Device;
use crate::lines::{Piece, VinculumOf};
use crate::params;
use crate::text::{FaceIndex, Shaper};

/// The top and the bottom edge of the bar of a fraction of this size, above the fraction's own
/// baseline: its middle lies at the math axis and it is the fraction rule thickness thick, and
/// each edge lies on the nearest dot.
pub(in crate::layout) fn bar_edges(device: &Device, size: Length) -> (Length, Length) {
    let (top, bottom) = exact_bar_edges(size);
    (device.snap(top), device.snap(bottom))
}

/// The top and the bottom edge of the bar of a fraction of this size, above the fraction's own
/// baseline, before the rounding to dots.
fn exact_bar_edges(size: Length) -> (Length, Length) {
    let at = |(units, em): (i64, i64)| (size * units).div_round(em);
    let (axis, thickness) = (
        at(params::MATH_AXIS_HEIGHT),
        at(params::MATH_FRACTION_RULE_THICKNESS),
    );
    let half = thickness.div_toward_zero(2);
    (axis + half, axis - half)
}

/// A fraction whose parts are measured: the index of its bar among a paragraph's pieces, the
/// gap minimum that its parts keep from the bar, and the ranges of the pieces of its numerator
/// and of its denominator.
pub(in crate::layout) struct Stacked {
    pub(in crate::layout) bar: usize,
    pub(in crate::layout) minimum: GapMinimum,
    pub(in crate::layout) numerator: Range<usize>,
    pub(in crate::layout) denominator: Range<usize>,
}

/// Moves each part of the fraction `stacked` that comes closer to the bar's edge than the
/// fraction's gap minimum away from the bar, until it keeps the gap, at the fraction's size.
/// The numerator keeps the gap with the bottom of its ink, and the denominator with the top of
/// its box: its ink with the white space that a radical or a bar over its base holds above its
/// own bar. The ink is that of the glyphs that the part draws, each at its drawn baseline. The
/// glyphs and the bars of the fractions inside the part move with it, to the nearest dot. The
/// part's shift rest takes the move that its exact place needs: from the exact edge of the bar
/// to the ink or the box of its glyphs at their exact shifts.
pub(in crate::layout) fn keep(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    stacked: &Stacked,
) {
    let Some(&Piece::Bar { face, .. }) = pieces.get(stacked.bar) else {
        return;
    };
    let Some(bar) = shaper.faces().get(face) else {
        return;
    };
    let base = device.shift_dots(bar.rise);
    let exact_base = bar.rise + bar.math.shift_rest;
    let (top, bottom) = bar_edges(&device, bar.size);
    let (exact_top, exact_bottom) = exact_bar_edges(bar.size);
    let (units, em) = match stacked.minimum {
        GapMinimum::Display => params::MATH_FRACTION_DISPLAY_GAP_MIN,
        GapMinimum::Line => params::MATH_FRACTION_GAP_MIN,
    };
    let minimum = (bar.size * units).div_round(em);
    let numerator = stacked.numerator.clone();
    let part = pieces.get(numerator.clone()).unwrap_or(&[]);
    if let (Some((low, _)), Some((exact_low, _))) = (
        ink(shaper, &device, part),
        extent(shaper, Place::Exact, part, Clear::Never),
    ) {
        let short = (minimum - (low - base - top)).max(Length::ZERO);
        let exact = (minimum - (exact_low - exact_base - exact_top)).max(Length::ZERO);
        if let Some(part) = pieces.get_mut(numerator) {
            move_part_exactly((shaper, device), part, (short, exact));
        }
    }
    let denominator = stacked.denominator.clone();
    let part = pieces.get(denominator.clone()).unwrap_or(&[]);
    if let (Some((_, high)), Some((_, exact_high))) = (
        boxed(shaper, &device, part),
        extent(shaper, Place::Exact, part, Clear::Every),
    ) {
        let short = (minimum - (base + bottom - high)).max(Length::ZERO);
        let exact = (minimum - (exact_base + exact_bottom - exact_high)).max(Length::ZERO);
        if let Some(part) = pieces.get_mut(denominator) {
            move_part_exactly((shaper, device), part, (-short, -exact));
        }
    }
}

/// Where [`extent`] takes each piece: at its drawn baseline in whole dots of the device, or at
/// its exact shift, the drawn baseline with its shift rest.
#[derive(Clone, Copy)]
enum Place<'a> {
    Drawn(&'a Device),
    Exact,
}

/// The lowest and the highest point of the ink of the glyphs and the drawn bars over or under
/// an expression among `pieces` above the line's baseline, each at its drawn baseline; none
/// when nothing among them has ink.
pub(super) fn ink(shaper: &Shaper, device: &Device, pieces: &[Piece]) -> Option<(Length, Length)> {
    extent(shaper, Place::Drawn(device), pieces, Clear::Never)
}

/// As [`ink`], with each glyph and bar at its exact shift: its drawn baseline with its shift
/// rest.
pub(super) fn exact_ink(shaper: &Shaper, pieces: &[Piece]) -> Option<(Length, Length)> {
    extent(shaper, Place::Exact, pieces, Clear::Never)
}

/// The lowest and the highest point of `pieces` above the line's baseline as the growth of a
/// delimiter around them and the place of a bar over or under them measure it: their ink
/// ([`ink`]), with the white space that the box of each bar structure among them holds above an
/// overbar and below an underbar, a radical's bar by its ink; none when nothing among them has
/// ink.
pub(super) fn with_bar_boxes(
    shaper: &Shaper,
    device: &Device,
    pieces: &[Piece],
) -> Option<(Length, Length)> {
    extent(shaper, Place::Drawn(device), pieces, Clear::BarBoxes)
}

/// The lowest and the highest point of the box of `pieces` above the line's baseline: their ink
/// ([`ink`]), with the white space above a bar that the box of its structure holds, as a
/// radical's does; none when nothing among them has ink.
pub(super) fn boxed(
    shaper: &Shaper,
    device: &Device,
    pieces: &[Piece],
) -> Option<(Length, Length)> {
    extent(shaper, Place::Drawn(device), pieces, Clear::Every)
}

/// The box of `pieces` as [`boxed`] measures it, where only the bars whose runs lie in a part
/// of a fraction when `in_fraction` is set, and outside one when it is not, hold the white
/// space above them: the box of the pieces on the line of a structure that `in_fraction` says.
pub(super) fn boxed_on_line(
    shaper: &Shaper,
    device: &Device,
    pieces: &[Piece],
    in_fraction: bool,
) -> Option<(Length, Length)> {
    extent(
        shaper,
        Place::Drawn(device),
        pieces,
        Clear::InFraction(in_fraction),
    )
}

/// Which bars of an extent hold the white space that the box of their structure holds: none,
/// as the ink has it; the white space above every bar; the white space above those whose runs
/// lie in a part of a fraction or outside one, as the value says; or the white space above and
/// below the bars of bar structures alone.
#[derive(Clone, Copy)]
enum Clear {
    Never,
    Every,
    InFraction(bool),
    BarBoxes,
}

impl Clear {
    /// The white space below and above a bar that the extent holds, of `below` and `above`,
    /// the white space that the box of its structure holds below and above it: the bar draws
    /// the line of `of`, and its run has the face `face`.
    fn held(
        self,
        shaper: &Shaper,
        (face, of): (FaceIndex, VinculumOf),
        (below, above): (Length, Length),
    ) -> (Length, Length) {
        let none = Length::ZERO;
        match self {
            Self::Every => (none, above),
            Self::InFraction(inside) => {
                let on_side = shaper
                    .faces()
                    .get(face)
                    .is_some_and(|f| f.math.in_fraction == inside);
                (none, if on_side { above } else { none })
            }
            Self::BarBoxes if of == VinculumOf::Bar => (below, above),
            Self::Never | Self::BarBoxes => (none, none),
        }
    }
}

/// The ink of `pieces`, with the white space of the boxes of the bars that `clear` names, each
/// piece at its `place`.
fn extent(
    shaper: &Shaper,
    place: Place,
    pieces: &[Piece],
    clear: Clear,
) -> Option<(Length, Length)> {
    pieces
        .iter()
        .filter_map(|piece| {
            let (face, (low, high)) = match piece {
                Piece::Glyph(glyph) => (glyph.face, shaper.ink(glyph)?),
                Piece::Vinculum {
                    face,
                    top,
                    thickness,
                    beyond: (_, below),
                    clear: above,
                    of,
                    ..
                } if *thickness > Length::ZERO => {
                    let (below, above) = clear.held(shaper, (*face, *of), (*below, *above));
                    (*face, (*top - *thickness - below, *top + above))
                }
                _ => return None,
            };
            let face = shaper.faces().get(face)?;
            let base = match place {
                Place::Drawn(device) => device.shift_dots(face.rise),
                Place::Exact => face.rise + face.math.shift_rest,
            };
            Some((base + low, base + high))
        })
        .reduce(|(low, high), (l, h)| (low.min(l), high.max(h)))
}

/// Raises `pieces` by `by`, or lowers them when it is negative, to the nearest dot: each glyph,
/// bar of a fraction or a radical and strut among them takes its face moved by as much.
pub(super) fn move_part((shaper, device): (&mut Shaper, Device), pieces: &mut [Piece], by: Length) {
    move_faces((shaper, device), pieces, by, Shaper::moved);
}

/// Raises `pieces` by `by`, or lowers them when it is negative, as [`move_part`] does, and moves
/// the room that their line needs with them ([`Shaper::lifted`]).
pub(super) fn lift_part((shaper, device): (&mut Shaper, Device), pieces: &mut [Piece], by: Length) {
    move_faces((shaper, device), pieces, by, Shaper::lifted);
}

/// As [`lift_part`], with `leading` as the room above the lifted ink.
pub(super) fn lift_part_with_leading(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    by: Length,
    leading: Length,
) {
    let by = device.snap(by);
    if by == Length::ZERO {
        return;
    }
    let mut faces = HashMap::new();
    for piece in pieces {
        let face = match piece {
            Piece::Glyph(glyph) => &mut glyph.face,
            Piece::Bar { face, .. }
            | Piece::Vinculum { face, .. }
            | Piece::Diagonal { face, .. }
            | Piece::Strut(face) => face,
            _ => continue,
        };
        *face = *faces
            .entry(*face)
            .or_insert_with(|| shaper.lifted_with_leading(*face, by, leading));
    }
}

/// Raises `pieces` by `by`, or lowers them when it is negative, to the nearest dot, where their
/// exact places move by `exact`: each glyph, bar of a fraction or a radical and strut among them
/// takes its face moved by the dots, and its shift rest grows by `exact` less them.
fn move_part_exactly(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    (by, exact): (Length, Length),
) {
    let by = device.snap(by);
    let rest = exact - by;
    if by == Length::ZERO && rest == Length::ZERO {
        return;
    }
    let mut faces = HashMap::new();
    for piece in pieces {
        let face = match piece {
            Piece::Glyph(glyph) => &mut glyph.face,
            Piece::Bar { face, .. }
            | Piece::Vinculum { face, .. }
            | Piece::Diagonal { face, .. }
            | Piece::Strut(face) => face,
            _ => continue,
        };
        *face = *faces
            .entry(*face)
            .or_insert_with(|| shaper.moved_exactly(*face, (by, rest)));
    }
}

/// Raises the script `pieces` by `by`, or lowers it when it is negative, to the nearest dot, as
/// a gap rule of scripts moves it, where the rule moves its exact place by `exact`: each glyph,
/// bar of a fraction or a radical and strut among them takes its face moved by the dots, with
/// the shift rest that the device gives a moved script ([`Device::script_move_rest`]).
pub(super) fn move_script(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    (by, exact): (Length, Length),
) {
    let by = device.snap(by);
    if by == Length::ZERO && exact == Length::ZERO {
        return;
    }
    let mut faces = HashMap::new();
    for piece in pieces {
        let face = match piece {
            Piece::Glyph(glyph) => &mut glyph.face,
            Piece::Bar { face, .. }
            | Piece::Vinculum { face, .. }
            | Piece::Diagonal { face, .. }
            | Piece::Strut(face) => face,
            _ => continue,
        };
        *face = *faces.entry(*face).or_insert_with(|| {
            let rest = shaper
                .faces()
                .get(*face)
                .map_or(Length::ZERO, |moved| moved.math.shift_rest);
            let kept = device.script_move_rest(rest, (by, exact));
            shaper.moved_exactly(*face, (by, kept - rest))
        });
    }
}

/// Gives each glyph, bar of a fraction or a radical and strut among `pieces` its face that
/// `mover` moves by `by`, to the nearest dot.
fn move_faces<'a>(
    (shaper, device): (&mut Shaper<'a>, Device),
    pieces: &mut [Piece],
    by: Length,
    mover: fn(&mut Shaper<'a>, FaceIndex, Length) -> FaceIndex,
) {
    let by = device.snap(by);
    if by == Length::ZERO {
        return;
    }
    let mut faces = HashMap::new();
    for piece in pieces {
        let face = match piece {
            Piece::Glyph(glyph) => &mut glyph.face,
            Piece::Bar { face, .. }
            | Piece::Vinculum { face, .. }
            | Piece::Diagonal { face, .. }
            | Piece::Strut(face) => face,
            _ => continue,
        };
        *face = *faces
            .entry(*face)
            .or_insert_with(|| mover(shaper, *face, by));
    }
}
