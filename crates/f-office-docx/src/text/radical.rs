//! The root sign of a radical (`m:rad`): the lengths of the radical's parts from the `MATH`
//! table of its math font, and the glyph and place of its sign once its element is measured.

use f_office_units::Length;

use super::{Glyph, MathRoom, Shaper};
use crate::props::RunProps;

/// The lengths of a radical's parts at the size of the run of its marks and root sign, from the
/// `MATH` table of its math font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RadicalLengths {
    /// The gap between the top of the element and the bar: `RadicalDisplayStyleVerticalGap` at
    /// the outermost level of a display, and `RadicalVerticalGap` elsewhere.
    pub gap: Length,
    /// Whether the radical stands at the outermost level of a display, where the bar keeps at
    /// least the gap over the top of the element.
    pub display: bool,
    /// The thickness of the bar (`RadicalRuleThickness`).
    pub rule: Length,
    /// The room of the line above the bar: `RadicalExtraAscender`, and the `MathLeading` at the
    /// size of the equation.
    pub room_above: Length,
    /// The white space above the bar that the radical's box holds (`RadicalExtraAscender`).
    pub extra_ascender: Length,
    /// The space before the degree (`RadicalKernBeforeDegree`).
    pub kern_before_degree: Length,
    /// The space after the degree, before the root sign (`RadicalKernAfterDegree`).
    pub kern_after_degree: Length,
    /// The height of the degree's baseline above the bottom of the root sign's ink, in percent
    /// of the sign's ink height (`RadicalDegreeBottomRaisePercent`).
    pub degree_raise_percent: i64,
    /// The least height of the element's top above the radical's baseline
    /// (`FlattenedAccentBaseHeight`).
    pub least_top: Length,
}

/// A root sign as drawn: the bottom and the top of its ink above the line's baseline, and the
/// height of its bar's top above the sign's own baseline, on a dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootSign {
    /// The bottom of the sign's ink above the line's baseline.
    pub low: Length,
    /// The top of the sign's ink above the line's baseline.
    pub high: Length,
    /// The top of the bar above the sign's baseline, on a dot.
    pub bar_top: Length,
}

impl Shaper<'_> {
    /// The lengths of the parts of a radical whose marks have the properties `props`, at their
    /// size, in display style when `display` says so; none for a font without the radical's
    /// constants of a `MATH` table.
    pub fn radical_lengths(&mut self, props: &RunProps, display: bool) -> Option<RadicalLengths> {
        let face = self.face(props, true)?;
        let f = self.faces().get(face).copied()?;
        let radical = self.fonts.math_radical(f.font)?;
        let em = i64::from(f.metrics.units_per_em.max(1));
        let at = |units: i32| f.scale(i64::from(units));
        let leading = self.math_leading(props, f.font, em)?;
        let gap = if display {
            radical.display_style_vertical_gap
        } else {
            radical.vertical_gap
        };
        Some(RadicalLengths {
            gap: at(gap),
            display,
            rule: at(radical.rule_thickness),
            room_above: at(radical.extra_ascender) + leading,
            extra_ascender: at(radical.extra_ascender),
            kern_before_degree: at(radical.kern_before_degree),
            kern_after_degree: at(radical.kern_after_degree),
            degree_raise_percent: i64::from(radical.degree_bottom_raise_percent),
            least_top: at(radical.flattened_accent_base_height),
        })
    }

    /// Draws `glyph`, the root sign of a radical whose element's ink lies from the first to the
    /// second of `ink` above the line's baseline, or nowhere for an element without ink. The
    /// element's height runs from the bottom of its ink to its top, or to `least_top` above the
    /// radical's baseline when its ink is lower. The sign draws the first vertical variant of
    /// its glyph in the font's `MATH` table whose height reaches that height with the gap and
    /// the bar's thickness, or else the tallest one, with the middle of its ink the bar's
    /// thickness above the middle of the element's height, in whole dots, and the room of its
    /// ink with `room_above` over it. At the outermost level of a display the sign rises
    /// further where that place leaves less than the gap between the top of the element's
    /// height and the bar: the top of its ink lies at least the gap and the bar's thickness
    /// above that top. The element starts at the end of the variant's advance.
    /// Returns the sign's ink and its bar's top; none when the glyph's font has no vertical
    /// variants of it.
    pub fn root_sign(
        &mut self,
        glyph: &mut Glyph,
        ink: Option<(Length, Length)>,
        lengths: &RadicalLengths,
    ) -> Option<RootSign> {
        let f = self.faces().get(glyph.face).copied()?;
        let base = self.fonts.glyph(f.font, glyph.ch)?;
        let em = i64::from(f.metrics.units_per_em.max(1));
        let dot = self.settings.dot;
        let baseline = dot.snap(f.rise);
        let (low, high) = ink.unwrap_or((baseline, baseline));
        let top = high.max(baseline + lengths.least_top);
        let need = top - low + lengths.gap + lengths.rule;
        // The least height in font units, up: the variant's height is at least the need.
        let size = f.size.units().max(1);
        let least = (need.units() * em + size - 1).div_euclid(size);
        let least = i32::try_from(least.max(0)).unwrap_or(i32::MAX);
        let (variant, _) = self.fonts.vertical_variant(f.font, base, least)?;
        let (bottom, summit) = self.font_ink(f.font, variant)?;
        let at = |units: i64| (f.size * units).div_round(em);
        let middle = (low + top).div_round(2) + lengths.rule;
        let own_middle = (f.size * (i64::from(bottom) + i64::from(summit))).div_round(2 * em);
        let centered = middle - own_middle;
        let rise = if lengths.display {
            centered.max(top + lengths.gap + lengths.rule - at(i64::from(summit)))
        } else {
            centered
        };
        let rise = dot.snap(rise);
        let mut drawn = f;
        drawn.rise = rise;
        drawn.raised = rise;
        drawn.math.room = MathRoom::Ink {
            leading: lengths.room_above,
        };
        drawn.math.shift_rest = Length::ZERO;
        self.draw_variant(glyph, (f, drawn), variant);
        Some(RootSign {
            low: rise + at(i64::from(bottom)),
            high: rise + at(i64::from(summit)),
            bar_top: dot.snap(at(i64::from(summit))),
        })
    }
}
