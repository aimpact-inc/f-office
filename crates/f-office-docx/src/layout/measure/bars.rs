//! The bar structures of equations (`m:bar`): once a bar structure's base is measured, its bar
//! runs over or under the base's width, a gap away from the base's ink and from the boxes of the
//! bar structures in it.

use f_office_units::Length;

use super::gap_minimums;
use super::structures::last_italic_correction;
use crate::body::{BarMark, BarSide};
use crate::grid::Device;
use crate::lines::{Piece, VinculumOf, advance};
use crate::props::RunProps;
use crate::text::{BarLengths, Shaper};

/// A bar structure whose end is still to come: the side of its bar, its lengths, and the index
/// of its bar among a paragraph's pieces, before the base's pieces.
pub(in crate::layout) struct OpenBar {
    side: BarSide,
    lengths: Option<BarLengths>,
    bar: Option<usize>,
}

/// Places a mark of a bar structure in a paragraph's `pieces`, with the properties `props` of
/// its run. The bar takes its place before the base, and at the structure's end it runs from
/// there over the base's width and the italic correction of its last glyph, where what comes
/// after the structure starts: an overbar with its bottom `gap` above the top of the base's
/// ink, an underbar with its top `gap` below the bottom of the base's ink, on a dot, `rule`
/// thick, with the room `room` beyond it. A bar structure in the base counts with the white
/// space of its box, above an overbar and below an underbar. A bar
/// structure in a font without the bars' constants of a `MATH` table draws no bar. At the
/// structure's end, gives the index of the shift that ends it and the side of its bar.
pub(in crate::layout) fn mark(
    (shaper, device): (&mut Shaper, Device),
    (open, pieces): (&mut Vec<OpenBar>, &mut Vec<Piece>),
    mark: BarMark,
    props: &RunProps,
) -> Option<(usize, BarSide)> {
    match mark {
        BarMark::Start(side) => {
            let lengths = shaper.bar_lengths(props, side);
            let face = shaper.face(props, true);
            let bar = match (face, lengths) {
                (Some(face), Some(_)) => {
                    pieces.push(Piece::Vinculum {
                        face,
                        width: Length::ZERO,
                        top: Length::ZERO,
                        thickness: Length::ZERO,
                        beyond: (Length::ZERO, Length::ZERO),
                        clear: Length::ZERO,
                        of: VinculumOf::Bar,
                    });
                    Some(pieces.len() - 1)
                }
                _ => None,
            };
            open.push(OpenBar { side, lengths, bar });
            None
        }
        BarMark::End => {
            let bar = open.pop()?;
            end((&*shaper, device), pieces, &bar).map(|at| (at, bar.side))
        }
    }
}

/// Draws the bar of the bar structure `bar`, whose base's pieces run from its bar to the end of
/// `pieces`, and ends the structure at the bar's end, by a shift whose index it gives.
fn end(
    (shaper, device): (&Shaper, Device),
    pieces: &mut Vec<Piece>,
    bar: &OpenBar,
) -> Option<usize> {
    let (Some(lengths), Some(at)) = (bar.lengths, bar.bar) else {
        return None;
    };
    let base = pieces.get(at + 1..).unwrap_or(&[]);
    let correction = last_italic_correction(shaper, base);
    let width = base.iter().map(advance).sum::<Length>() + correction;
    let (low, high) = gap_minimums::with_bar_boxes(shaper, &device, base).unwrap_or_default();
    let Some(Piece::Vinculum { face, .. }) = pieces.get(at).copied() else {
        return None;
    };
    let rise = shaper
        .faces()
        .get(face)
        .map_or(Length::ZERO, |f| device.shift_dots(f.rise));
    let (top, beyond) = match bar.side {
        BarSide::Top => (
            high - rise + lengths.gap + lengths.rule,
            (lengths.room, Length::ZERO),
        ),
        BarSide::Bottom => (low - rise - lengths.gap, (Length::ZERO, lengths.room)),
    };
    if let Some(piece) = pieces.get_mut(at) {
        *piece = Piece::Vinculum {
            face,
            width,
            top: device.snap(top),
            thickness: lengths.rule,
            beyond,
            clear: lengths.clear,
            of: VinculumOf::Bar,
        };
    }
    pieces.push(Piece::Shift(correction));
    Some(pieces.len() - 1)
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use crate::layout::testing::{FakeScripts, MATH_X};
    use crate::lines::Piece;
    use crate::ns::{M, W};

    /// The bar of a bar structure as it is drawn: its top, its thickness, the room below it and
    /// the white space above it.
    struct Drawn {
        top: Length,
        thickness: Length,
        below: Length,
        above: Length,
    }

    /// The bars of the equation `math`, alone in a paragraph, in the order of their pieces, and
    /// the lowest and the highest point of the ink of its x, with the fonts [`FakeScripts`].
    fn bars(math: &str) -> (Vec<Drawn>, (Length, Length)) {
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath>{math}</m:oMath></w:p></w:hdr>"#
        );
        super::super::tests::measured(&xml, &FakeScripts, Clone::clone, |layout, pieces| {
            let drawn = pieces
                .iter()
                .filter_map(|piece| match *piece {
                    Piece::Vinculum {
                        top,
                        thickness,
                        beyond: (_, below),
                        clear,
                        ..
                    } => Some(Drawn {
                        top,
                        thickness,
                        below,
                        above: clear,
                    }),
                    _ => None,
                })
                .collect();
            let ink = pieces
                .iter()
                .find_map(|piece| match piece {
                    Piece::Glyph(glyph) if glyph.ch == MATH_X => layout.shaper.ink(glyph),
                    _ => None,
                })
                .unwrap_or_default();
            (drawn, ink)
        })
    }

    /// A bar structure with its bar on `side` (`top` or `bot`) over or under `base`.
    fn bar(side: &str, base: &str) -> String {
        format!(r#"<m:bar><m:barPr><m:pos m:val="{side}"/></m:barPr><m:e>{base}</m:e></m:bar>"#)
    }

    const X: &str = "<m:r><m:t>x</m:t></m:r>";

    #[test]
    fn keeps_a_bar_its_gap_from_the_box_of_a_bar_structure_in_its_base() {
        let dot = Length::UNITS_PER_DOT;
        let (over, (low, high)) = bars(&bar("top", X));
        let (under, _) = bars(&bar("bot", X));
        let (Some(over), Some(under)) = (over.first(), under.first()) else {
            panic!("no bar");
        };
        // Over x, the step from the ink's top to the bar's top is the gap and the rule, and
        // under x the step from the bar's top to the ink's bottom is the gap.
        let (over_gap, under_gap) = (over.top - high, low - under.top);
        // An overbar over an overbar stands the gap above the top of the inner bar's box: its
        // top and the white space above it.
        let (nested, _) = bars(&bar("top", &bar("top", X)));
        let [outer, inner] = &nested[..] else {
            panic!("{} bars", nested.len());
        };
        assert!(inner.above.units() > 2 * dot);
        let error = outer.top - (inner.top + inner.above + over_gap);
        assert!(error.units().abs() <= dot, "{error:?}");
        // An underbar under an underbar stands the gap below the bottom of the inner bar's
        // box: its bottom and the room below it.
        let (nested, _) = bars(&bar("bot", &bar("bot", X)));
        let [outer, inner] = &nested[..] else {
            panic!("{} bars", nested.len());
        };
        assert!(inner.below.units() > 2 * dot);
        let error = outer.top - (inner.top - inner.thickness - inner.below - under_gap);
        assert!(error.units().abs() <= dot, "{error:?}");
        // The box of an underbar holds no white space above it, nor that of an overbar below
        // it, so an overbar over an underbar and an underbar under an overbar keep the places
        // that they take at x alone.
        let (mixed, _) = bars(&bar("top", &bar("bot", X)));
        assert_eq!(mixed.first().map(|b| b.top), Some(over.top));
        let (mixed, _) = bars(&bar("bot", &bar("top", X)));
        assert_eq!(mixed.first().map(|b| b.top), Some(under.top));
    }
}
