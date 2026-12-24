//! The emphasis marks of a run's text (`w:em`): the glyph of its mark, and where the mark lies
//! from the middle of each character and from the text's baseline.

use f_office_units::Length;
use f_office_units::scale::PERCENT;

use super::look::full_size;
use super::{FaceIndex, Measure, ScannedNeed, Shaper};
use crate::OutlineCommand;
use crate::params::EMPHASIS_PLACE_PARTS;
use crate::props::{EastAsianScript, EmphasisMark, FontRef, RunProps};

/// The emphasis mark of a face's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct DrawnEmphasis {
    /// Whether the line makes its room for the mark below its text and not above it.
    pub(crate) room_below: bool,
    /// The mark's glyph; `None` when no font of the layout has one, which leaves the room alone.
    pub(crate) glyph: Option<EmphasisGlyph>,
}

/// The glyph of an emphasis mark and its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct EmphasisGlyph {
    /// The mark's face, which gives its font, its size and its scale.
    pub(crate) face: FaceIndex,
    /// The mark's character.
    pub(crate) ch: char,
    /// The glyph in that font.
    pub(crate) id: u32,
    /// How far right of the middle of its character the glyph starts, below 0 when left of it.
    pub(crate) across: Length,
    /// How far above the text's baseline the glyph's own lies, below 0 when below it.
    pub(crate) up: Length,
    /// The middle of the glyph's ink, right of the glyph's origin and above its baseline.
    pub(crate) middle: (Length, Length),
}

/// The mark of a kind in a language.
struct Mark {
    /// The font that Word draws it in.
    family: &'static str,
    /// Its character.
    ch: char,
    /// The middle of its ink, right of the middle of its character and above the text's
    /// baseline, in 1/[`EMPHASIS_PLACE_PARTS`] of the mark's size.
    middle: (i64, i64),
}

/// The mark of the kind `kind` in the East Asian language of the script `script`, or in any
/// other language, as Word 16 for Windows draws it.
///
/// The middles are those of the glyphs of the named fonts where Word's PDFs put them, from 6 to
/// 48 pt, so that a glyph of a font that stands in for one of them lies at the same place.
fn mark_of(kind: EmphasisMark, script: Option<EastAsianScript>) -> Option<Mark> {
    use EastAsianScript::{Korean, Simplified, Traditional};
    let mark = |family, ch, middle| Some(Mark { family, ch, middle });
    match (kind, script) {
        (EmphasisMark::None, _) => None,
        (EmphasisMark::UnderDot, _) | (EmphasisMark::Dot, Some(Simplified)) => {
            mark("SimSun", '\u{FF0E}', (0, -3_068))
        }
        (EmphasisMark::Dot, Some(Traditional)) => mark("MingLiU", '\u{2027}', (-24, 9_002)),
        (EmphasisMark::Dot, Some(Korean)) => mark("Batang", '\u{02D9}', (0, 9_115)),
        (EmphasisMark::Dot, _) => mark("MS Mincho", '\u{FF0E}', (-73, 10_695)),
        (EmphasisMark::Comma, _) => mark("MS Mincho", '\u{3001}', (278, 10_246)),
        (EmphasisMark::Circle, Some(Traditional)) => mark("MingLiU", '\u{3002}', (-107, 8_831)),
        (EmphasisMark::Circle, _) => mark("Batang", '\u{02DA}', (0, 9_438)),
    }
}

/// The properties of the text of `mark` for a run with `props`: in the mark's font at `size`
/// (with any vertical alignment and small-caps scaling already applied when `vertical` is
/// `None`), with the run's scale.
fn mark_props(
    props: &RunProps,
    mark: &Mark,
    size: Length,
    vertical: Option<crate::props::VerticalAlign>,
) -> RunProps {
    let name = || FontRef::Name(mark.family.to_owned());
    RunProps {
        font_ascii: Some(name()),
        font_hansi: Some(name()),
        font_east_asia: Some(Box::new(name())),
        east_asian_hint: Some(true),
        east_asian_language: props.east_asian_language,
        exact_size: Some(size),
        vertical,
        scale: props.scale,
        ..RunProps::default()
    }
}

impl Shaper<'_> {
    /// The emphasis mark of a run with `props` whose drawn size is `size`, on a target that draws
    /// it (`props` holds no mark on another one).
    pub(super) fn emphasis(&mut self, props: &RunProps, size: Length) -> Option<DrawnEmphasis> {
        let kind = props.emphasis?;
        let script = props
            .east_asian_script()
            .or(self.settings.east_asian_script);
        let mark = mark_of(kind, script)?;
        Some(DrawnEmphasis {
            room_below: kind == EmphasisMark::UnderDot
                || script == Some(EastAsianScript::Simplified),
            glyph: self.emphasis_glyph(props, &mark, size),
        })
    }

    /// Adds to `out` the font of the emphasis mark of a run with `props`, where the caller lacks
    /// it.
    pub(super) fn push_emphasis_needs(&self, props: &RunProps, out: &mut Vec<ScannedNeed>) {
        let script = props
            .east_asian_script()
            .or(self.settings.east_asian_script);
        let mark = props.emphasis.and_then(|kind| mark_of(kind, script));
        if let Some(mark) = mark {
            let text = mark.ch.encode_utf8(&mut [0; 4]).to_owned();
            self.collect_run_needs(
                &mark_props(props, &mark, full_size(props), props.vertical),
                &text,
                out,
            );
        }
    }

    /// The glyph of `mark` for a run with `props`, in the mark's own font or the one that the
    /// layout takes for it, at the already scaled `size` with the run's horizontal scale.
    fn emphasis_glyph(
        &mut self,
        props: &RunProps,
        mark: &Mark,
        size: Length,
    ) -> Option<EmphasisGlyph> {
        let own = mark_props(props, mark, size, None);
        // The mark stands apart from the text, whose characters keep the font that they follow.
        let sticky = self.sticky_ea_fallback.take();
        let mut glyphs = Vec::new();
        let text = mark.ch.encode_utf8(&mut [0; 4]).to_owned();
        self.measure_as(&own, &text, &mut glyphs, Measure::Glyphs, None);
        self.sticky_ea_fallback = sticky;
        let glyph = glyphs.first()?;
        let face = self.faces().get(glyph.face).copied()?;
        if glyph.id == 0 {
            let block = crate::UnicodeBlock::of(mark.ch);
            let missing = &mut self.notes.get_mut().missing_glyphs;
            *missing.entry((Some(face.font), block)).or_default() += 1;
            return None;
        }
        let (right, above) = self.ink_middle(face.font, glyph.id)?;
        let em = 2 * i64::from(face.metrics.units_per_em.max(1));
        let wide = |length: Length| (length * face.scale.unwrap_or(PERCENT)).div_round(PERCENT);
        let ink = (
            wide((face.size * right).div_round(em)),
            (face.size * above).div_round(em),
        );
        let place = |parts: i64| (face.size * parts).div_round(EMPHASIS_PLACE_PARTS);
        let (x, y) = mark.middle;
        Some(EmphasisGlyph {
            face: glyph.face,
            ch: mark.ch,
            id: glyph.id,
            across: wide(place(x)) - ink.0,
            up: place(y) - ink.1,
            middle: ink,
        })
    }

    /// Twice the middle of the box of the points of a glyph's outline, in font units, right of
    /// its origin and above its baseline; `None` for a glyph without an outline, whose cause
    /// the shaper notes as [`Self::font_ink`] does.
    fn ink_middle(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<(i64, i64)> {
        let outline = match self.fonts.outline(font, glyph) {
            Ok(outline) => outline,
            Err(cause) => {
                let mut notes = self.notes.borrow_mut();
                notes.ink_not_measured.insert((font, cause));
                return None;
            }
        };
        let points: Vec<[i32; 2]> = outline
            .iter()
            .flat_map(|command| match *command {
                OutlineCommand::MoveTo(end) | OutlineCommand::LineTo(end) => vec![end],
                OutlineCommand::QuadTo(control, end) => vec![control, end],
                OutlineCommand::CubicTo(first, second, end) => vec![first, second, end],
                OutlineCommand::Close => Vec::new(),
            })
            .collect();
        let ends = |axis: fn(&[i32; 2]) -> i32| {
            let values = points.iter().map(|point| i64::from(axis(point)));
            values.clone().min().zip(values.max())
        };
        let ((left, right), (low, high)) = (ends(|[x, _]| *x)?, ends(|[_, y]| *y)?);
        Some((left + right, low + high))
    }
}
