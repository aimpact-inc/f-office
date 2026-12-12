//! The delimiters of equations (`m:d`) that grow around content that is not line high: on a
//! target whose quirk variant is `GrownDelimiters::Variant`, once a delimiter's content is
//! measured, each of its characters draws the vertical variant of its glyph that reaches the
//! need of the content's ink about the math axis, or the parts of the glyph's assembly when no
//! variant reaches it, and the thin spaces beside it keep their width only when that content
//! counts as a subformula.

use f_office_units::Length;

use super::gap_minimums;
use crate::body::GrownMark;
use crate::grid::Device;
use crate::lines::Piece;
use crate::params;
use crate::props::RunProps;
use crate::text::Shaper;

/// The grown delimiters of a paragraph so far: those whose end is still to come, the index of
/// the thin space before the next one's start, and whether the content of the last one that
/// ended counts as a subformula.
#[derive(Default)]
pub(in crate::layout) struct Grown {
    open: Vec<OpenGrown>,
    space: Option<usize>,
    sub_formula: bool,
}

/// A grown delimiter whose end is still to come: the index of its first piece among a
/// paragraph's pieces, its characters so far, the index of the thin space before it, the index
/// of the first piece of the nested delimiter that has started and not ended, and the ink of each
/// nested delimiter so far, from its lowest to its highest point.
struct OpenGrown {
    start: usize,
    characters: Vec<Character>,
    space: Option<usize>,
    nested_from: Option<usize>,
    nested: Vec<(Length, Length)>,
}

/// A character of a grown delimiter: the index of its glyph among a paragraph's pieces, the
/// character, and the `MathLeading` of its math font at the size of its equation.
struct Character {
    at: usize,
    ch: char,
    leading: Length,
}

/// Places a mark of a grown delimiter in a paragraph's `pieces`, with the properties `props`
/// of its run. At the delimiter's end, each of its characters draws its grown glyph
/// ([`Shaper::grow`]) for the ink of the delimiter's other pieces, its content, and the thin
/// spaces before and after it lose their width unless that content counts as a subformula.
pub(in crate::layout) fn mark(
    (shaper, device): (&mut Shaper, Device),
    (grown, pieces): (&mut Grown, &mut Vec<Piece>),
    mark: GrownMark,
    props: &RunProps,
) {
    match mark {
        GrownMark::SpaceBefore => grown.space = pieces.len().checked_sub(1),
        GrownMark::Start => grown.open.push(OpenGrown {
            start: pieces.len(),
            characters: Vec::new(),
            space: grown.space.take(),
            nested_from: None,
            nested: Vec::new(),
        }),
        GrownMark::NestedStart | GrownMark::NestedEnd => {
            if let Some(open) = grown.open.last_mut() {
                nest((shaper, device), (open, pieces), mark);
            }
        }
        GrownMark::Character(ch) => {
            let leading = shaper.equation_leading(props);
            if let (Some(grown), Some(leading)) = (grown.open.last_mut(), leading) {
                grown.characters.push(Character {
                    at: pieces.len(),
                    ch,
                    leading,
                });
            }
        }
        GrownMark::End => {
            if let Some(open) = grown.open.pop() {
                grown.sub_formula = grow((shaper, device), pieces, &open);
                if !grown.sub_formula {
                    hide(pieces, open.space);
                }
            }
        }
        GrownMark::SpaceAfter => {
            if !grown.sub_formula {
                let last = pieces.len().checked_sub(1);
                hide(pieces, last);
            }
        }
    }
}

/// Places the start or the end (`mark`) of a delimiter nested in the grown delimiter `open`: at
/// its end, the nested delimiter's pieces since its start, its glyphs as drawn, give their box
/// on the line of `open`'s first character ([`gap_minimums::boxed_on_line`]).
fn nest(
    (shaper, device): (&Shaper, Device),
    (open, pieces): (&mut OpenGrown, &[Piece]),
    mark: GrownMark,
) {
    if mark == GrownMark::NestedStart {
        open.nested_from = Some(pieces.len());
        return;
    }
    let in_fraction = open
        .characters
        .first()
        .and_then(|c| match pieces.get(c.at) {
            Some(Piece::Glyph(glyph)) => shaper.faces().get(glyph.face),
            _ => None,
        })
        .is_some_and(|face| face.math.in_fraction);
    let nested = pieces.get(open.nested_from.take().unwrap_or(pieces.len())..);
    if let Some(extent) =
        gap_minimums::boxed_on_line(shaper, &device, nested.unwrap_or(&[]), in_fraction)
    {
        open.nested.push(extent);
    }
}

/// Takes the width from the thin space at `at` among `pieces`, which then draws nothing.
pub(in crate::layout) fn hide(pieces: &mut [Piece], at: Option<usize>) {
    if let Some(Piece::Glyph(glyph)) = at.and_then(|at| pieces.get_mut(at)) {
        glyph.advance = Length::ZERO;
    }
}

/// Draws the grown glyph of each character of the delimiter `grown`, whose pieces end at the
/// end of `pieces`. The need of each character is twice the larger of the content's ink above
/// and below the math axis at the character's size and drawn baseline, the content being the
/// delimiter's pieces other than its characters, each glyph at its drawn baseline; the largest
/// such need of a delimiter nested in it, by its box, goes with it ([`Shaper::grow`]). A
/// character that draws a glyph assembly gets the other parts after its glyph, each moved back
/// to the glyph's place, and then a move to the end of the widest part. A delimiter whose
/// content has no ink keeps its glyphs. Returns whether the content counts as a subformula for
/// a character of the delimiter.
fn grow(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut Vec<Piece>,
    grown: &OpenGrown,
) -> bool {
    // A character whose glyph is not the next piece, such as one in a hidden run, is none.
    let characters: Vec<&Character> = grown
        .characters
        .iter()
        .filter(|c| matches!(pieces.get(c.at), Some(Piece::Glyph(g)) if g.ch == c.ch))
        .collect();
    let mut ink: Option<(Length, Length)> = None;
    let mut from = grown.start;
    let ends = characters.iter().map(|c| c.at).chain([pieces.len()]);
    for end in ends {
        let part = gap_minimums::ink(shaper, &device, pieces.get(from..end).unwrap_or(&[]));
        ink = match (ink, part) {
            (Some((low, high)), Some((l, h))) => Some((low.min(l), high.max(h))),
            (found, None) | (None, found) => found,
        };
        from = end + 1;
    }
    let Some((low, high)) = ink else {
        return false;
    };
    let (axis, axis_em) = params::MATH_AXIS_HEIGHT;
    let mut sub_formula = false;
    // From the last character, so that the parts that one adds leave the earlier places as
    // they are.
    for character in characters.into_iter().rev() {
        let Some(Piece::Glyph(glyph)) = pieces.get_mut(character.at) else {
            continue;
        };
        let Some(face) = shaper.faces().get(glyph.face) else {
            continue;
        };
        let axis = device.shift_dots(face.rise) + (face.size * axis).div_round(axis_em);
        let need = (high - axis).max(axis - low) * 2;
        let nested = grown
            .nested
            .iter()
            .map(|&(low, high)| (high - axis).max(axis - low) * 2)
            .fold(Length::ZERO, Length::max);
        let drawn = shaper.grow(glyph, (need, nested), character.leading);
        sub_formula |= drawn.sub_formula;
        if drawn.parts.is_empty() {
            continue;
        }
        let first = glyph.advance;
        let widest = drawn
            .parts
            .iter()
            .map(|part| part.advance)
            .fold(first, Length::max);
        let mut placed = Vec::with_capacity(2 * drawn.parts.len() + 1);
        let mut pen = first;
        for part in drawn.parts {
            placed.push(Piece::Shift(-pen));
            pen = part.advance;
            placed.push(Piece::Glyph(part));
        }
        placed.push(Piece::Shift(widest - pen));
        pieces.splice(character.at + 1..character.at + 1, placed);
    }
    sub_formula
}

#[cfg(test)]
mod tests {
    use crate::layout::testing::FakeMath;
    use crate::lines::Piece;
    use crate::ns::{M, W};
    use crate::quirks::GrownDelimiters;
    use crate::text::MathRoom;

    /// The glyph ID, the rise and the room of each parenthesis of the equation `math`, alone in
    /// a paragraph, on the base target with the quirk variant `grown`.
    fn parentheses(math: &str, grown: GrownDelimiters) -> Vec<(u32, i64, MathRoom)> {
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath>{math}</m:oMath></w:p></w:hdr>"#
        );
        super::super::tests::measured(
            &xml,
            &FakeMath,
            |p| p.with_variant(grown),
            |layout, pieces| {
                pieces
                    .iter()
                    .filter_map(|piece| match piece {
                        Piece::Glyph(glyph) if matches!(glyph.ch, '(' | ')') => {
                            let face = layout.shaper.faces().get(glyph.face)?;
                            Some((glyph.id, face.rise.units(), face.math.room))
                        }
                        _ => None,
                    })
                    .collect()
            },
        )
    }

    /// Parentheses around x over y.
    const AROUND_A_FRACTION: &str = "<m:d><m:e><m:f><m:num><m:r><m:t>x</m:t></m:r></m:num><m:den><m:r><m:t>y</m:t></m:r></m:den></m:f></m:e></m:d>";

    #[test]
    fn grows_the_parentheses_around_a_fraction_on_a_target_that_grows_them() {
        // The base glyphs stay on the content's baseline in the room of their lines.
        let base = parentheses(AROUND_A_FRACTION, GrownDelimiters::BaseGlyph);
        assert_eq!(
            base,
            [(0x28, 0, MathRoom::Lines), (0x29, 0, MathRoom::Lines)]
        );
        // Grown, both draw one variant taller than the base glyph, stand at one height, and
        // take the room of their ink.
        let grown = parentheses(AROUND_A_FRACTION, GrownDelimiters::Variant);
        let ids: Vec<u32> = grown.iter().map(|p| p.0).collect();
        assert!(ids == [8000, 8000] || ids == [8001, 8001], "{grown:?}");
        assert_eq!(grown[0].1, grown[1].1);
        assert!(grown.iter().all(|p| matches!(p.2, MathRoom::Ink { .. })));
    }

    #[test]
    fn keeps_the_base_glyphs_around_line_high_content() {
        // Around line-high content the delimiter is no grown one, and keeps its base glyphs.
        let letter = "<m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d>";
        let plain = parentheses(letter, GrownDelimiters::Variant);
        assert_eq!(plain, parentheses(letter, GrownDelimiters::BaseGlyph));
        assert_eq!(plain.iter().map(|p| p.0).collect::<Vec<_>>(), [0x28, 0x29]);
    }

    #[test]
    fn grows_parentheses_around_parentheses_of_line_high_content() {
        // The inner parentheses keep their base glyphs around the letter, and the outer ones,
        // which count the inner ones with more than their ink, draw a variant.
        let nested = "<m:d><m:e><m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d></m:e></m:d>";
        let ids: Vec<u32> = parentheses(nested, GrownDelimiters::Variant)
            .iter()
            .map(|p| p.0)
            .collect();
        assert_eq!(ids.get(1..3), Some(&[0x28, 0x29][..]), "{ids:?}");
        assert!(matches!(ids.first(), Some(8000 | 8001)), "{ids:?}");
        assert_eq!(ids.first(), ids.last());
    }

    /// [`FakeMath`] fonts whose parentheses also have a glyph assembly: a bottom 8100 and a top
    /// 8102, each 1200 units long with connectors of 400, around the extender 8101, 1000 long
    /// with connectors of 900, which overlap by at least 100.
    struct FakeAssembly;

    impl crate::Fonts for FakeAssembly {
        fn face(
            &self,
            family: &f_office_fonts::FamilyName,
            bold: bool,
            italic: bool,
        ) -> Option<crate::ChosenFace> {
            FakeMath.face(family, bold, italic)
        }

        fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            FakeMath.glyph(font, ch)
        }

        fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
            FakeMath.advance(font, glyph)
        }

        fn ink(
            &self,
            font: f_office_fonts::FontId,
            glyph: u32,
        ) -> Result<Option<(i32, i32)>, f_office_fonts::OutlineError> {
            FakeMath.ink(font, glyph)
        }

        fn math_limits(&self, font: f_office_fonts::FontId) -> Option<f_office_fonts::MathLimits> {
            FakeMath.math_limits(font)
        }

        fn vertical_variant(
            &self,
            font: f_office_fonts::FontId,
            glyph: u32,
            least: i32,
        ) -> Option<(u32, bool)> {
            FakeMath.vertical_variant(font, glyph, least)
        }

        fn glyph_construction(
            &self,
            _font: f_office_fonts::FontId,
            glyph: u32,
            direction: f_office_fonts::StretchDirection,
        ) -> Option<f_office_fonts::GlyphConstruction> {
            let part = |glyph, full_advance, (start, end), extender| f_office_fonts::AssemblyPart {
                glyph,
                start_connector_length: start,
                end_connector_length: end,
                full_advance,
                extender,
            };
            let mut construction = f_office_fonts::GlyphConstruction::default();
            construction.assembly = vec![
                part(8100, 1200, (0, 400), false),
                part(8101, 1000, (900, 900), true),
                part(8102, 1200, (400, 0), false),
            ];
            construction.min_connector_overlap = 100;
            (matches!(glyph, 0x28 | 0x29)
                && direction == f_office_fonts::StretchDirection::Vertical)
                .then_some(construction)
        }
    }

    #[test]
    fn stacks_the_parts_of_an_assembly_at_the_place_of_its_character() {
        // Parentheses around an equation array of 6 rows of x, whose need is beyond the
        // tallest variant's 2400 units.
        let row = "<m:e><m:r><m:t>x</m:t></m:r></m:e>";
        let math = format!("<m:d><m:e><m:eqArr>{}</m:eqArr></m:e></m:d>", row.repeat(6));
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath>{math}</m:oMath></w:p></w:hdr>"#
        );
        let pieces = super::super::tests::measured(
            &xml,
            &FakeAssembly,
            |p| p.with_variant(GrownDelimiters::Variant),
            |layout, pieces| {
                let opening = pieces
                    .iter()
                    .position(|piece| matches!(piece, Piece::Glyph(g) if g.ch == '('));
                let after: Vec<(Option<(u32, char, i64)>, i64)> = pieces
                    .get(opening.unwrap_or(pieces.len())..)
                    .unwrap_or(&[])
                    .iter()
                    .take_while(|piece| match piece {
                        Piece::Glyph(g) => g.ch == '(' || g.ch == ' ',
                        Piece::Shift(_) => true,
                        _ => false,
                    })
                    .map(|piece| match piece {
                        Piece::Glyph(g) => {
                            let rise = layout
                                .shaper
                                .faces()
                                .get(g.face)
                                .map_or(0, |f| f.rise.units());
                            (Some((g.id, g.ch, rise)), g.advance.units())
                        }
                        Piece::Shift(by) => (None, by.units()),
                        _ => (None, 0),
                    })
                    .collect();
                after
            },
        );
        // The parenthesis draws the bottom, and each other part follows it, moved back to its
        // place, with a space's text; a last move goes to the end of the widest part.
        let glyphs: Vec<(u32, char, i64)> = pieces.iter().filter_map(|p| p.0).collect();
        assert!(glyphs.len() >= 3, "{pieces:?}");
        assert_eq!(glyphs.first().map(|g| (g.0, g.1)), Some((8100, '(')));
        assert_eq!(glyphs.last().map(|g| (g.0, g.1)), Some((8102, ' ')));
        assert!(
            glyphs
                .get(1..glyphs.len() - 1)
                .unwrap_or(&[])
                .iter()
                .all(|g| g.0 == 8101 && g.1 == ' ')
        );
        assert!(
            glyphs.windows(2).all(|pair| pair[0].2 < pair[1].2),
            "{glyphs:?}"
        );
        assert!(matches!(pieces.last(), Some((None, _))), "{pieces:?}");
        let width = pieces.first().map_or(0, |p| p.1);
        assert_eq!(pieces.iter().map(|p| p.1).sum::<i64>(), width);
    }
}
