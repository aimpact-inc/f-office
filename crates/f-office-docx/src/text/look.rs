//! The look of a run's glyphs from its properties: size, rise, scale, spacing and colors.

use f_office_paint::{Join, Outline, Rgb};
use f_office_units::Length;
use f_office_units::scale::PERCENT;

use super::{Glyph, OPERATOR_BREAK_SPACE, ShaperSettings, SpaceKind};
use crate::FaceMetrics;
use crate::grid::{Dot, Rounding};
use crate::props::{
    Color, Highlight, MathScript, MathStep, MathStyle, OutlineColor, RunProps, TextOutline,
    VerticalAlign,
};
use crate::styles::FullWidthSpacing;

/// How a superscript or subscript moves: the variant of the quirk `ScriptPlacement`
/// (`src/quirks.rs`) that the target's profile names, with what it needs.
#[derive(Clone, Copy)]
pub(super) enum ScriptMove<'a> {
    /// By the size that it loses, a superscript no higher than the cap, if any
    /// (`ScriptPlacement::LostSize`).
    LostSize(Option<Length>),
    /// To the edges of its line (`ScriptPlacement::AlignsLineEdges`).
    LineEdges(Edges<'a>),
}

/// How large a superscript or subscript is: the variant of the quirk `ScriptSize`
/// (`src/quirks.rs`), with the share of the run's size that the font gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScriptScale {
    /// Two thirds of the run's size, rounded down to whole half-points
    /// (`ScriptSize::TwoThirds`).
    TwoThirds,
    /// [`crate::params::SCRIPT_FALLBACK_SIZE`] of the run's size, to the nearest half-point:
    /// the font's own script values are not used (`ScriptSize::FaceValues`).
    Fallback,
    /// The font's own share, `part` over `whole` of the run's size to the nearest half-point,
    /// unless that comes to at most [`crate::params::SCRIPT_FALLBACK_LINE_SHARE`] of the run's
    /// size or the font's superscript y offset (`offset` over `whole` to the nearest half-point)
    /// lies below [`crate::params::SCRIPT_FALLBACK_OFFSET_MIN`] of the run's size (cut toward
    /// zero to whole half-points); then [`Self::Fallback`] (`ScriptSize::FaceValues`).
    OwnShare { part: i64, offset: i64, whole: i64 },
}

impl ScriptScale {
    /// The share of `ScriptSize::FaceValues` for a run of the vertical alignment `vertical` in
    /// a font of the metrics `metrics`: the font's own `OS/2` y size of that kind of script over
    /// its units per em, or [`crate::params::SCRIPT_FALLBACK_SIZE`] when the font's superscript
    /// size or offset lies outside the values that kept their sizes, or when the size of the
    /// kind of script is not positive.
    pub(super) fn of_face(metrics: &FaceMetrics, vertical: Option<VerticalAlign>) -> Self {
        let em = i64::from(metrics.units_per_em.max(1));
        let size = i64::from(metrics.superscript_size);
        let offset = i64::from(metrics.superscript_offset);
        // `value` font units against the share `part` over `whole` of the em.
        let at_most = |value: i64, (part, whole): (i64, i64)| value * whole <= part * em;
        let own = match vertical {
            Some(VerticalAlign::Subscript) => i64::from(metrics.subscript_size),
            Some(VerticalAlign::Superscript | VerticalAlign::Baseline) | None => size,
        };
        let kept = at_most(size, crate::params::SCRIPT_KEPT_SIZE_MAX)
            && offset > 0
            && at_most(offset, crate::params::SCRIPT_KEPT_OFFSET_MAX)
            && own > 0;
        if kept {
            Self::OwnShare {
                part: own,
                offset,
                whole: em,
            }
        } else {
            Self::Fallback
        }
    }

    /// Whether a script of a run of the size `full` takes [`Self::Fallback`]'s size rather than
    /// a share that its font gives: always under [`Self::Fallback`], and under
    /// [`Self::OwnShare`] on a line where the font's share comes to at most
    /// [`crate::params::SCRIPT_FALLBACK_LINE_SHARE`] of the run's size or its superscript y
    /// offset lies below [`crate::params::SCRIPT_FALLBACK_OFFSET_MIN`] of the run's size.
    pub(super) fn falls_back(self, full: Length) -> bool {
        match self {
            Self::TwoThirds => false,
            Self::Fallback => true,
            Self::OwnShare {
                part,
                offset,
                whole,
            } => {
                let (most, of) = crate::params::SCRIPT_FALLBACK_LINE_SHARE;
                let (least, of_offset) = crate::params::SCRIPT_FALLBACK_OFFSET_MIN;
                nearest_half_points(full, part, whole) * of <= full * most
                    || nearest_half_points(full, offset, whole)
                        < whole_half_points((full * least).div_toward_zero(of_offset))
            }
        }
    }

    /// The size of a script of a run of the size `full`.
    fn size(self, full: Length) -> Length {
        match self {
            Self::TwoThirds => {
                let (part, whole) = crate::params::SCRIPT_SIZE;
                whole_half_points((full * part).div_toward_zero(whole))
            }
            Self::Fallback => {
                let (part, whole) = crate::params::SCRIPT_FALLBACK_SIZE;
                nearest_half_points(full, part, whole)
            }
            Self::OwnShare { .. } if self.falls_back(full) => Self::Fallback.size(full),
            Self::OwnShare { part, whole, .. } => nearest_half_points(full, part, whole),
        }
    }
}

/// What a script that moves to the edges of its line needs: the font's metrics, one dot of
/// the layout device, and the heights that the font's `VDMX` table gives by pixels per em
/// (`Fonts::device_heights`).
#[derive(Clone, Copy)]
pub(super) struct Edges<'a> {
    pub(super) metrics: &'a FaceMetrics,
    pub(super) dot: Dot,
    pub(super) heights: &'a dyn Fn(u16) -> Option<(i16, i16)>,
    /// The room that the line of a font made for East Asian text gets above and below its text, in
    /// font units; 0 for another font.
    pub(super) room: i64,
}

impl Edges<'_> {
    /// The top of the font at the font size `size` with `gap` font units above it, rounded
    /// as [`half_points`] says. The top is the `VDMX` height at the size's pixels per em on
    /// the layout device when the font gives one, else the font's `script_top`.
    fn top(&self, size: Length, gap: i64) -> Length {
        let dots = self.pixels(size).map_or_else(
            || self.dots(i64::from(self.metrics.script_top) + gap, size),
            |(y_max, _)| i64::from(y_max) + self.dots(gap, size),
        );
        half_points(dots, self.dot)
    }

    /// The bottom of the font at the font size `size`, rounded as [`half_points`] says: the
    /// `VDMX` depth at the size's pixels per em when the font gives one, else its `descent`,
    /// and below it the room of a font made for East Asian text, in whole dots.
    fn bottom(&self, size: Length) -> Length {
        let dots = self.pixels(size).map_or_else(
            || self.dots(i64::from(self.metrics.descent) + self.room, size),
            |(_, y_min)| -i64::from(y_min) + self.dots(self.room, size),
        );
        half_points(dots, self.dot)
    }

    /// `font_units` at the font size `size`, in whole dots, halves up.
    fn dots(&self, font_units: i64, size: Length) -> i64 {
        let em = i64::from(self.metrics.units_per_em.max(1));
        let units = i128::from(font_units) * i128::from(size.units());
        self.dot.count_exact(units, i128::from(em)).unwrap_or(0)
    }

    /// The font's `VDMX` heights at the pixels per em of the font size `size`, one pixel to a
    /// dot of the layout device.
    fn pixels(&self, size: Length) -> Option<(i16, i16)> {
        let pels = u16::try_from(self.dot.count(size, Rounding::HalfUp)).ok()?;
        (self.heights)(pels)
    }
}

/// The size of the glyphs and the rise of their baseline, a script's size as `scale` gives it.
pub(super) fn size_and_rise(
    props: &RunProps,
    how: ScriptMove<'_>,
    scale: ScriptScale,
) -> (Length, Length) {
    let full = full_size(props);
    let small = scale.size(full);
    // Word ignores `w:vertAlign` on math runs (`props.math == Some(true)`), keeping it only on
    // normal text (`m:nor`, `Some(false)`) and non-math runs (`None`).
    let vertical = if props.math == Some(true) {
        None
    } else {
        props.vertical
    };
    // A superscript rises by the size that it loses, but no higher than its font raises
    // superscripts, and a subscript drops by a quarter of that size.
    let lost = full - small;
    let rise = match (vertical, how) {
        (Some(VerticalAlign::Superscript), ScriptMove::LostSize(cap)) => {
            cap.map_or(lost, |cap| lost.min(cap))
        }
        (Some(VerticalAlign::Subscript), ScriptMove::LostSize(_)) => {
            -lost.div_round(crate::params::SUBSCRIPT_DROP_PARTS)
        }
        // A superscript in a font whose own script values are not used meets the top of its
        // line with no cap by the font's offset, the top of the font no higher than its em; the
        // top of a font made for East Asian text is its em, so its superscript rises by the size
        // that it loses.
        (Some(VerticalAlign::Superscript), ScriptMove::LineEdges(edges))
            if scale.falls_back(full) =>
        {
            if edges.metrics.east_asian {
                lost
            } else {
                let m = edges.metrics;
                let gap = i64::from(m.line_top) - i64::from(m.script_top);
                edges.top(full, gap).min(full) - edges.top(small, 0).min(small)
            }
        }
        // quirk: ScriptPlacement::AlignsLineEdges (src/quirks.rs)
        (Some(VerticalAlign::Superscript), ScriptMove::LineEdges(edges)) => {
            let m = edges.metrics;
            let gap = if m.east_asian {
                edges.room
            } else {
                i64::from(m.line_top) - i64::from(m.script_top)
            };
            let rise = edges.top(full, gap) - edges.top(small, 0);
            capped(rise, m.superscript_offset, m, full)
        }
        (Some(VerticalAlign::Subscript), ScriptMove::LineEdges(edges)) => {
            -edge_drop(edges, scale, full, small)
        }
        (Some(VerticalAlign::Baseline) | None, _) => Length::ZERO,
    };
    let size = match vertical {
        Some(VerticalAlign::Superscript | VerticalAlign::Subscript) => small,
        Some(VerticalAlign::Baseline) | None => full,
    };
    // Raised or lowered text (`w:position`) moves by its own distance as well.
    (size, rise + props.position.unwrap_or(Length::ZERO))
}

/// How far a subscript of the size `small` on a line of the size `full` drops to meet the bottom
/// of its line, from the bottoms of its font. Where the font's values size scripts, a subscript
/// in a font whose own script values are not used has no cap by the font's offset, but drops no
/// farther than a share of the run's size, to the nearest half-point; a font whose own values
/// size its subscript and whose subscript offset is 0 does not lower it, and the bottom of a
/// font made for East Asian text lies below its descent by the room that its line gets there.
fn edge_drop(edges: Edges<'_>, scale: ScriptScale, full: Length, small: Length) -> Length {
    let m = edges.metrics;
    let edges = match scale {
        ScriptScale::TwoThirds => Edges { room: 0, ..edges },
        ScriptScale::Fallback | ScriptScale::OwnShare { .. } => edges,
    };
    let drop = edges.bottom(full) - edges.bottom(small);
    if scale.falls_back(full) {
        let (part, whole) = crate::params::SCRIPT_FALLBACK_DROP_MAX;
        drop.min(nearest_half_points(full, part, whole))
    } else if matches!(scale, ScriptScale::OwnShare { .. }) && m.subscript_offset <= 0 {
        Length::ZERO
    } else {
        capped(drop, m.subscript_offset, m, full)
    }
}

/// `part` over `whole` of `length`, to the nearest half-point, halves up.
fn nearest_half_points(length: Length, part: i64, whole: i64) -> Length {
    let half_point = Length::UNITS_PER_HALF_POINT;
    (length * part).div_round(whole * half_point) * half_point
}

/// `length` cut toward zero to whole half-points, down for a font size.
fn whole_half_points(length: Length) -> Length {
    let half_point = Length::UNITS_PER_HALF_POINT;
    length.div_toward_zero(half_point) * half_point
}

impl MathStyle {
    /// The size of a part in this style, for an equation of the size `full`: a script takes
    /// [`crate::params::MATH_SCRIPT_PERCENT`] of it and a script inside a script
    /// [`crate::params::MATH_SCRIPT_SCRIPT_PERCENT`], each rounded down to whole half-points.
    fn size(self, full: Length) -> Length {
        let percent = match self {
            Self::Display | Self::Text => return full,
            Self::Script => crate::params::MATH_SCRIPT_PERCENT,
            Self::ScriptScript => crate::params::MATH_SCRIPT_SCRIPT_PERCENT,
        };
        whole_half_points((full * percent).div_toward_zero(PERCENT))
    }
}

/// The size and rise of a run of an equation in the parts `script`, with the layout device's dot
/// `dot`, and whether the run lies in a part of a fraction. Each part has the size of its style.
/// Each superscript and numerator rises, and each subscript and denominator drops, by its shift at
/// the size of its base, which is the part one step out; a fraction's parts shift further in a
/// display. A limit over or under an n-ary operator moves by the shift that `limit` gives for it at
/// the size of its base, from the operator's glyph and the math font, or else as a superscript or a
/// subscript. The size of a step's base comes from the size of its structure's control properties
/// when they give one, and else from the run's own size. A superscript in a fraction's denominator,
/// at any depth (including one beside a subscript), rises by the cramped shift, and so does a
/// superscript in the element of a radical. A delimiter of
/// `m:d` and an n-ary operator inside a line move further by the shift that `axis` gives for its character at its size, which puts the
/// middle of its glyph's ink on the math axis. The sum rounds to the nearest dot. Raised text
/// (`w:position`) moves by its own distance as well. The limits over and under an operator take
/// their line raised and lowered, as the parts of a fraction do, so the flag that the function
/// returns holds for them too. The last value is the shift rest: the sum less its nearest dot.
pub(super) fn math_size_and_rise(
    props: &RunProps,
    script: MathScript,
    dot: Dot,
    limit: &dyn Fn(MathStep, Length) -> Option<Length>,
    axis: &dyn Fn(char, Length) -> Option<Length>,
) -> (Length, Length, bool, Length) {
    let full = full_size(props);
    let mut style = script.outermost_style();
    let mut rise = Length::ZERO;
    let mut in_fraction = false;
    // A fraction's denominator, and every part inside it, is cramped, and so is the element
    // of a radical.
    let mut cramped = script.is_cramped();
    for (index, (step, control_size)) in script.steps_with_control_sizes().enumerate() {
        style = script.text_step(index, style);
        in_fraction |= matches!(
            step,
            MathStep::Numerator
                | MathStep::Denominator
                | MathStep::StackTop
                | MathStep::StackBottom
                | MathStep::UpperLimit(_)
                | MathStep::LowerLimit(_)
        );
        // A structure shifts its parts by the size of its control properties, whatever the
        // size of the parts' runs.
        let structure = control_size
            .filter(|half_points| *half_points > 0)
            .and_then(Length::from_half_points)
            .unwrap_or(full);
        let base = style.size(structure);
        let ((units, em), sign) = step_shift(step, style == MathStyle::Display, cramped);
        rise += limit(step, base).unwrap_or_else(|| (base * units).div_round(em) * sign);
        cramped |= matches!(
            step,
            MathStep::Denominator | MathStep::StackBottom | MathStep::Limit { lower: true }
        );
        style = script.step_style(style, step);
    }
    let size = script.text_step(script.depth(), style).size(full);
    // A delimiter of `m:d` and an n-ary operator inside a line stand with the middle of their
    // glyph's ink on the math axis.
    rise += script
        .axis_character()
        .and_then(|ch| axis(ch, size))
        .unwrap_or(Length::ZERO);
    let position = props.position.unwrap_or(Length::ZERO);
    let drawn = dot.snap(rise);
    (size, drawn + position, in_fraction, rise - drawn)
}

/// The shift fraction and direction (`+1` up, `-1` down) of one `MathStep`.
const fn step_shift(step: MathStep, display: bool, cramped: bool) -> ((i64, i64), i64) {
    match step {
        MathStep::Superscript | MathStep::SuperscriptBesideSubscript if cramped => {
            (crate::params::MATH_SUPERSCRIPT_SHIFT_UP_CRAMPED, 1)
        }
        MathStep::Superscript | MathStep::SuperscriptBesideSubscript | MathStep::UpperLimit(_) => {
            (crate::params::MATH_SUPERSCRIPT_SHIFT_UP, 1)
        }
        MathStep::Subscript | MathStep::LowerLimit(_) => {
            (crate::params::MATH_SUBSCRIPT_SHIFT_DOWN, -1)
        }
        MathStep::Numerator | MathStep::StackTop if display => {
            (crate::params::MATH_NUMERATOR_DISPLAY_SHIFT_UP, 1)
        }
        MathStep::Numerator => (crate::params::MATH_NUMERATOR_SHIFT_UP, 1),
        MathStep::StackTop => (crate::params::MATH_STACK_TOP_SHIFT_UP, 1),
        MathStep::Denominator | MathStep::StackBottom if display => {
            (crate::params::MATH_DENOMINATOR_DISPLAY_SHIFT_DOWN, -1)
        }
        MathStep::Denominator => (crate::params::MATH_DENOMINATOR_SHIFT_DOWN, -1),
        MathStep::StackBottom => (crate::params::MATH_STACK_BOTTOM_SHIFT_DOWN, -1),
        // The layout raises a radical's degree or a limit structure's limit once measured.
        MathStep::Degree | MathStep::Limit { .. } => ((0, 1), 1),
    }
}

/// A height of `dots` whole dots of `dot`, rounded to the nearest half-point, halves up. With
/// the rounding to whole dots before it, a height rounds twice.
fn half_points(dots: i64, dot: Dot) -> Length {
    let half_point = Length::UNITS_PER_HALF_POINT;
    dot.dots(dots).div_round(half_point) * half_point
}

/// `distance`, but no more than the font's `offset` at the full size `full`, to the nearest
/// half-point, when the font gives an offset.
fn capped(distance: Length, offset: i16, metrics: &FaceMetrics, full: Length) -> Length {
    let em = i64::from(metrics.units_per_em.max(1));
    let half_point = Length::UNITS_PER_HALF_POINT;
    if offset > 0 {
        let cap = (full * i64::from(offset)).div_round(em * half_point) * half_point;
        distance.min(cap)
    } else {
        distance
    }
}

/// How high the font of a run raises a superscript at the run's full size (`OS/2`
/// `ySuperscriptYOffset`), or `None` when the font does not say.
pub(super) fn superscript_cap(props: &RunProps, metrics: &FaceMetrics) -> Option<Length> {
    let offset = i64::from(metrics.superscript_offset);
    let em = i64::from(metrics.units_per_em);
    // quirk: SuperscriptRise::RoundsToNearest (src/quirks.rs)
    (offset > 0 && em > 0).then(|| (full_size(props) * offset).div_round(em))
}

/// Makes the characters of a run wider or narrower by a percentage of their width (`w:w`).
/// Character spacing comes after it and keeps its size.
pub(super) fn scale(glyphs: &mut [Glyph], percent: Option<i64>) {
    let Some(percent) = percent.filter(|p| *p != PERCENT) else {
        return;
    };
    for glyph in glyphs {
        glyph.advance = (glyph.advance * percent).div_toward_zero(PERCENT);
    }
}

/// Adds a run's character spacing to the advance of each of its glyphs, records the raw run
/// spacing on each glyph, and, where the shaper's `settings` keep it apart from the glyph's own
/// width ([`ShaperSettings::spacing_on_its_own`]), adds it to the spacing that the glyph carries
/// for the device's steps. Condensed spacing never reduces a glyph's advance below zero. A later
/// part of a ligature takes none: the ligature's glyph takes the spacing once for all its
/// characters. With [`FullWidthSpacing::Twice`], the document's setting, the spacing goes to each
/// half cell, so a full-width cell (as determined by `is_full_width`) takes it twice. The line
/// fit counts the spacing of each cell as the target's fit does
/// ([`ShaperSettings::spacing_fit_rounding`]), which adds to what the glyph's own advance counts
/// ([`Glyph::fit_rounding`]); a glyph that condensed spacing would take below zero counts the
/// part of it that its advance takes as F-Office keeps it.
pub(super) fn spread(
    glyphs: &mut [Glyph],
    spacing: Option<Length>,
    settings: &ShaperSettings,
    is_full_width: impl Fn(&Glyph) -> bool,
) {
    let Some(spacing) = spacing.filter(|s| *s != Length::ZERO) else {
        return;
    };
    let twice = settings.full_width_spacing == FullWidthSpacing::Twice;
    for glyph in glyphs.iter_mut().filter(|g| !g.part) {
        glyph.run_spacing = spacing;
        let cells = if twice && is_full_width(glyph) { 2 } else { 1 };
        let delta = (spacing * cells).max(-glyph.advance);
        glyph.advance += delta;
        if delta == spacing * cells {
            glyph.fit_rounding += settings.spacing_fit_rounding(spacing, cells);
        }
        if let Some(own) = settings.spacing_on_its_own(delta) {
            glyph.spacing += own;
        }
    }
}

/// Makes each space typed in an equation's math run an equation space
/// ([`SpaceKind::Equation`]), with its own glyph and width, and each operator break space a
/// no-break space where the line may break ([`SpaceKind::Operator`]), together with the hair
/// space of a relation's space just before it.
pub(super) fn hold_math_spaces(glyphs: &mut [Glyph]) {
    let mut before: Option<&mut Glyph> = None;
    for glyph in glyphs.iter_mut() {
        match glyph.ch {
            ' ' => glyph.space = SpaceKind::Equation,
            OPERATOR_BREAK_SPACE => {
                glyph.ch = '\u{00A0}';
                glyph.space = SpaceKind::Operator;
                if let Some(before) = before
                    && before.ch == crate::math::HAIR_SPACE
                {
                    before.space = SpaceKind::Operator;
                }
            }
            _ => {}
        }
        before = Some(glyph);
    }
}

/// Whether a run is kerned: `w:kern` names the smallest kerned size in half-points, and 0
/// turns kerning off.
pub(super) fn kerned(props: &RunProps) -> bool {
    let size = props.drawn_half_points();
    props
        .kern
        .is_some_and(|threshold| threshold > 0 && size >= threshold)
}

/// Whether a run in a part of a fraction (`in_fraction`) lies in an inline equation, so that
/// its room below the line follows the ink of its glyphs in a font without a `MATH` table. The
/// parts of a fraction of a display take their room from their font's lines, unless the target's
/// quirk variant `DisplayFractionRoom::Ink` gives them the room of their ink in a math font.
pub(super) fn math_ink_below(props: &RunProps, in_fraction: bool) -> bool {
    in_fraction && !props.math_script.is_some_and(MathScript::is_display)
}

/// The run's font size before any superscript or subscript reduction. The reader bounds a
/// run's size by [`crate::params::MAX_FONT_SIZE`], so the size is always a length.
pub(super) fn full_size(props: &RunProps) -> Length {
    props.exact_size.unwrap_or_else(|| {
        Length::from_half_points(props.drawn_half_points()).unwrap_or(Length::ZERO)
    })
}

/// The color of a run's text: automatic, or none, is black.
pub(super) fn color(props: &RunProps) -> Rgb {
    props.color.map_or(Rgb::BLACK, Color::drawn)
}

/// The fill behind a run: its highlight in the target's color of its name
/// ([`ShaperSettings::highlight_color`]), which covers its shading, or else its shading. A
/// white fill is drawn too: it covers the fill of the paragraph or the cell under the run.
pub(super) fn background(props: &RunProps, settings: &ShaperSettings) -> Option<Rgb> {
    props
        .highlight
        .and_then(Highlight::color)
        .map(|color| settings.highlight_color(color))
        .or_else(|| props.shading.and_then(Color::rgb))
}

/// The line along the glyph outlines of a run, with round joins. A line in a color of the
/// theme takes the color that the target's `settings` give it
/// ([`ShaperSettings::theme_outline_color`]).
pub(super) fn outline(props: &RunProps, settings: &ShaperSettings) -> Option<Outline> {
    match props.outline? {
        TextOutline::None => None,
        TextOutline::Solid { width, color } => Some(Outline {
            width,
            color: match color {
                OutlineColor::Rgb([r, g, b]) => Rgb { r, g, b },
                OutlineColor::Scheme(theme) => {
                    settings.theme_outline_color(theme, self::color(props))
                }
            },
            join: Join::Round,
        }),
    }
}
