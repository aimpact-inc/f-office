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
/// the thin space before the next one's start, whether the content of the last one that ended
/// counts as a subformula, and the index of the piece right after that one's end.
#[derive(Default)]
pub(in crate::layout) struct Grown {
    open: Vec<OpenGrown>,
    space: Option<usize>,
    sub_formula: bool,
    ended: Option<usize>,
}

/// A grown delimiter whose end is still to come: the index of its first piece among a
/// paragraph's pieces, its characters so far, the index of the thin space before it, whether
/// that space follows a delimiter whose content counts as a subformula and so keeps its width,
/// the index of the first piece of the nested delimiter that has started and not ended, and the
/// ink of each nested delimiter so far, from its lowest to its highest point.
struct OpenGrown {
    start: usize,
    characters: Vec<Character>,
    space: Option<usize>,
    kept: bool,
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
/// spaces before and after it lose their width unless that content counts as a subformula. A
/// thin space between two delimiters is after the first and before the second, and keeps its
/// width when either content counts as one. A thin space beside normal text whose font has no
/// `MATH` table loses its width, as at the edge of the equation.
pub(in crate::layout) fn mark(
    (shaper, device): (&mut Shaper, Device),
    (grown, pieces): (&mut Grown, &mut Vec<Piece>),
    mark: GrownMark,
    props: &RunProps,
) {
    match mark {
        GrownMark::SpaceBefore => grown.space = pieces.len().checked_sub(1),
        GrownMark::Start => {
            let space = grown.space.take();
            grown.open.push(OpenGrown {
                start: pieces.len(),
                characters: Vec::new(),
                space,
                kept: grown.sub_formula && space.is_some() && space == grown.ended,
                nested_from: None,
                nested: Vec::new(),
            });
        }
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
                grown.ended = Some(pieces.len());
                if !grown.sub_formula && !open.kept {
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
        GrownMark::BesideText => {
            if !shaper.has_math_table(props) {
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
        glyph.fit_rounding = 0;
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
        let after = character.at + 1;
        pieces.splice(after..after, placed);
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

    /// The family of [`FakeTextFont`] whose font has no `MATH` table.
    const TEXT_FONT: &str = "Calibri";

    /// [`FakeMath`] fonts where the family [`TEXT_FONT`] has a font of its own without a `MATH`
    /// table.
    struct FakeTextFont;

    impl FakeTextFont {
        const FONT: f_office_fonts::FontId = f_office_fonts::FontId::from_index(8);
    }

    impl crate::Fonts for FakeTextFont {
        fn face(
            &self,
            family: &f_office_fonts::FamilyName,
            bold: bool,
            italic: bool,
        ) -> Option<crate::ChosenFace> {
            let mut face = FakeMath.face(family, bold, italic)?;
            if family.is(TEXT_FONT) {
                face.font = Self::FONT;
            }
            Some(face)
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
            (font != Self::FONT)
                .then(|| FakeMath.math_limits(font))
                .flatten()
        }

        fn vertical_variant(
            &self,
            font: f_office_fonts::FontId,
            glyph: u32,
            least: i32,
        ) -> Option<(u32, bool)> {
            FakeMath.vertical_variant(font, glyph, least)
        }
    }

    /// The widths of the thin spaces of the equation `math`, alone in a paragraph, with the
    /// fonts [`FakeTextFont`], in hundredths of a point.
    fn thin_spaces(math: &str) -> Vec<i64> {
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath>{math}</m:oMath></w:p></w:hdr>"#
        );
        super::super::tests::measured(
            &xml,
            &FakeTextFont,
            |p| p.with_variant(GrownDelimiters::Variant),
            |_, pieces| {
                pieces
                    .iter()
                    .filter_map(|piece| match piece {
                        Piece::Glyph(g) if g.ch == '\u{2009}' => Some(g.advance.units()),
                        _ => None,
                    })
                    .collect()
            },
        )
    }

    #[test]
    fn takes_the_width_from_a_thin_space_beside_normal_text_in_a_font_without_a_math_table() {
        // Brackets around a matrix of two fractions, which counts as a subformula, with normal
        // text that holds a space on each side: in the math font each thin space keeps its
        // width, and in a font without a `MATH` table it has none.
        let fraction = "<m:f><m:num><m:r><m:t>x</m:t></m:r></m:num><m:den><m:r><m:t>y</m:t></m:r></m:den></m:f>";
        let grown = format!(
            "<m:d><m:e><m:m><m:mr><m:e>{fraction}</m:e></m:mr><m:mr><m:e>{fraction}</m:e></m:mr></m:m></m:e></m:d>"
        );
        let normal = |font: &str| {
            format!(
                r#"<m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/></w:rPr><m:t xml:space="preserve"> </m:t></m:r>"#
            )
        };
        let math = |font: &str| format!("{}{grown}{}", normal(font), normal(font));
        let kept = thin_spaces(&math("Cambria Math"));
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert!(kept.iter().all(|width| *width > 0), "{kept:?}");
        assert_eq!(thin_spaces(&math(TEXT_FONT)), [0, 0]);
    }

    /// [`FakeMath`] fonts whose parentheses also have the glyph assembly of
    /// [`crate::text::fake_parentheses`].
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
            (matches!(glyph, 0x28 | 0x29)
                && direction == f_office_fonts::StretchDirection::Vertical)
                .then(crate::text::fake_parentheses)
        }
    }

    /// A piece from an opening parenthesis on: the ID, the character and the rise of a glyph,
    /// or none for a move, and the width that it takes, in hundredths of a point.
    #[derive(Debug)]
    struct Drawn {
        glyph: Option<(u32, char, i64)>,
        width: i64,
    }

    /// The pieces of the equation `math`, alone in a paragraph, from its opening parenthesis to
    /// the last move after the parts of its assembly, with the fonts [`FakeAssembly`].
    fn drawn_after_opening(math: &str) -> Vec<Drawn> {
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath>{math}</m:oMath></w:p></w:hdr>"#
        );
        super::super::tests::measured(
            &xml,
            &FakeAssembly,
            |p| p.with_variant(GrownDelimiters::Variant),
            |layout, pieces| {
                let opening = pieces
                    .iter()
                    .position(|piece| matches!(piece, Piece::Glyph(g) if g.ch == '('));
                pieces
                    .get(opening.unwrap_or(pieces.len())..)
                    .unwrap_or(&[])
                    .iter()
                    .map_while(|piece| match piece {
                        Piece::Glyph(g) if matches!(g.ch, '(' | ' ') => {
                            let face = layout.shaper.faces().get(g.face);
                            Some(Drawn {
                                glyph: Some((g.id, g.ch, face.map_or(0, |f| f.rise.units()))),
                                width: g.advance.units(),
                            })
                        }
                        Piece::Shift(by) => Some(Drawn {
                            glyph: None,
                            width: by.units(),
                        }),
                        _ => None,
                    })
                    .collect()
            },
        )
    }

    #[test]
    fn stacks_the_parts_of_an_assembly_at_the_place_of_its_character() {
        // Parentheses around an equation array of 6 rows of x, whose need is beyond the
        // tallest variant's 2400 units.
        let row = "<m:e><m:r><m:t>x</m:t></m:r></m:e>";
        let pieces = drawn_after_opening(&format!(
            "<m:d><m:e><m:eqArr>{}</m:eqArr></m:e></m:d>",
            row.repeat(6)
        ));
        // The parenthesis draws the bottom, and each other part follows it from the bottom up,
        // moved back to its place, with a space's text: at least one extender, then the top.
        let glyphs: Vec<(u32, char, i64)> = pieces.iter().filter_map(|p| p.glyph).collect();
        let extenders = glyphs.len().saturating_sub(2).max(1);
        let mut expected = vec![(8100, '(')];
        expected.extend(std::iter::repeat_n((8101, ' '), extenders));
        expected.push((8102, ' '));
        let drawn: Vec<(u32, char)> = glyphs.iter().map(|g| (g.0, g.1)).collect();
        assert_eq!(drawn, expected);
        assert!(
            glyphs.windows(2).all(|pair| pair[0].2 < pair[1].2),
            "{glyphs:?}"
        );
        // A last move goes to the end of the widest part, so that the pieces take the width of
        // the first one.
        assert!(
            pieces.last().is_some_and(|p| p.glyph.is_none()),
            "{pieces:?}"
        );
        let width = pieces.first().map_or(0, |p| p.width);
        assert_eq!(pieces.iter().map(|p| p.width).sum::<i64>(), width);
    }
}
