//! The effects of DrawingML (ECMA-376 Part 1, 20.1.8 and 20.1.5): the effects of a shape or a
//! picture (`a:effectLst`, `a:effectDag`), its 3-D look (`a:scene3d`, `a:sp3d`), and the color
//! effects of a picture (the children of `a:blip`). The readers give an outer shadow that a
//! layout can draw ([`OuterShadow`]), and warn of each other effect with a [`Feature`] and draw
//! the shape or the picture without it.

use f_office_paint::{ColorEffect, Opacity, Rgb};
use f_office_units::scale::{FULL_TURN, QUARTER_TURN};
use f_office_units::{Length, fixed};
use f_office_warnings::Warnings;
use f_office_xml::{Document, NodeId};

use crate::color::{DrawColor, PlaceholderModifiers, SchemeColors, percentage};
use crate::theme::ShapeTheme;
use crate::{A, Feature, Warning, attribute_of, emus_of, integer_of};

/// The units of a whole in a shadow's scale (`sx`, `sy`, `ST_Percentage`): 100,000.
const WHOLE_SCALE: i64 = 100_000;

/// An outer shadow of a shape (`a:outerShdw`, ECMA-376 Part 1, 20.1.8.49) that is not skewed
/// (`kx` and `ky` of 0). It casts the shape scaled by its scale ([`ShadowScale`]) and moved by
/// its distance in its direction, blurred by its radius, in its color. The readers of shapes,
/// pictures and themes give only a shadow of the shape's own size ([`ShadowScale::is_whole`]),
/// and warn of another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OuterShadow {
    /// The radius of its blur (`blurRad`), 0 for a sharp shadow.
    pub blur: Length,
    /// How far it lies from the shape (`dist`).
    pub distance: Length,
    /// The direction in which it lies, in 60,000ths of a degree clockwise from the right
    /// (`dir`).
    pub direction: i64,
    /// Its size against the shape's, and the point of the shape's box that stays where it is.
    pub scale: ShadowScale,
    /// Whether it turns and flips with its shape (`rotWithShape`, true by default).
    turns_with_shape: bool,
    /// Its color, with its alpha.
    color: DrawColor,
}

/// The size of an outer shadow against its shape's (`sx` and `sy`, ECMA-376 Part 1, 20.1.8.49),
/// and the point of the shape's box about which it scales (`algn`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShadowScale {
    /// The scale across (`sx`), in 100,000ths: 100,000 keeps the shape's width.
    pub across: i64,
    /// The scale down (`sy`), in 100,000ths.
    pub down: i64,
    /// The point of the shape's box that the scale keeps in place (`algn`, the bottom by
    /// default).
    pub align: RectAlignment,
}

impl ShadowScale {
    /// The shape's own size, about the bottom: `sx` and `sy` of 100%.
    pub const WHOLE: Self = Self {
        across: WHOLE_SCALE,
        down: WHOLE_SCALE,
        align: RectAlignment::Bottom,
    };

    /// The units of a whole in [`Self::across`] and [`Self::down`]: 100,000.
    pub const UNITS: i64 = WHOLE_SCALE;

    /// The scale of `across` and `down` 100,000ths about the point `align`.
    #[must_use]
    pub const fn new(across: i64, down: i64, align: RectAlignment) -> Self {
        Self {
            across,
            down,
            align,
        }
    }

    /// Whether the shadow keeps the shape's size, so that its alignment moves nothing.
    #[must_use]
    pub const fn is_whole(&self) -> bool {
        self.across == WHOLE_SCALE && self.down == WHOLE_SCALE
    }
}

/// A point of a rectangle (`ST_RectAlignment`, ECMA-376 Part 1, 20.1.10.53): one of its corners,
/// the middle of one of its edges, or its center.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RectAlignment {
    /// The top left corner (`tl`).
    TopLeft,
    /// The middle of the top edge (`t`).
    Top,
    /// The top right corner (`tr`).
    TopRight,
    /// The middle of the left edge (`l`).
    Left,
    /// The center (`ctr`).
    Center,
    /// The middle of the right edge (`r`).
    Right,
    /// The bottom left corner (`bl`).
    BottomLeft,
    /// The middle of the bottom edge (`b`).
    Bottom,
    /// The bottom right corner (`br`).
    BottomRight,
}

impl RectAlignment {
    /// The alignment that the value `value` of `ST_RectAlignment` names, or `None` for another
    /// value.
    #[must_use]
    pub fn of(value: &str) -> Option<Self> {
        Some(match value {
            "tl" => Self::TopLeft,
            "t" => Self::Top,
            "tr" => Self::TopRight,
            "l" => Self::Left,
            "ctr" => Self::Center,
            "r" => Self::Right,
            "bl" => Self::BottomLeft,
            "b" => Self::Bottom,
            "br" => Self::BottomRight,
            _ => return None,
        })
    }

    /// Where the point lies across and down a rectangle, each in halves of its side from its left
    /// or its top: 0, 1 or 2.
    #[must_use]
    pub const fn halves(self) -> (i64, i64) {
        match self {
            Self::TopLeft => (0, 0),
            Self::Top => (1, 0),
            Self::TopRight => (2, 0),
            Self::Left => (0, 1),
            Self::Center => (1, 1),
            Self::Right => (2, 1),
            Self::BottomLeft => (0, 2),
            Self::Bottom => (1, 2),
            Self::BottomRight => (2, 2),
        }
    }
}

/// How far an outer shadow lies right of and below its shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowOffset {
    /// How far right of the shape it lies, below 0 when it lies left of it.
    pub across: Length,
    /// How far below the shape it lies, below 0 when it lies above it.
    pub down: Length,
}

impl ShadowOffset {
    /// The offset of a shadow that lies `distance` away in the direction `direction`, in
    /// 60,000ths of a degree clockwise from the right (`ST_PositiveFixedAngle`): the distance
    /// times the direction's cosine across and its sine down, each rounded to the nearest unit,
    /// a half away from 0.
    #[must_use]
    pub fn of(distance: Length, direction: i64) -> Self {
        let [sin, cos] = fixed::sin_cos(i128::from(direction) * fixed::ONE);
        let along = |share: i128| {
            let units = fixed::rounded(i128::from(distance.units()) * share, fixed::UNIT);
            Length::from_units(i64::try_from(units).unwrap_or(0))
        };
        Self {
            across: along(cos),
            down: along(sin),
        }
    }
}

/// The color of an outer shadow and how opaque it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowColor {
    /// Its color.
    pub rgb: Rgb,
    /// How opaque it is, from its alpha.
    pub opacity: Opacity,
}

impl OuterShadow {
    /// The shadow's color and opacity in `theme`'s colors, or `None` when they do not give
    /// it.
    #[must_use]
    pub fn color(&self, theme: &ShapeTheme) -> Option<ShadowColor> {
        let (rgb, opacity) = self.color.resolve(&theme.colors)?;
        Some(ShadowColor { rgb, opacity })
    }

    /// How far the shadow lies right of and below its shape: its distance in its direction
    /// ([`ShadowOffset::of`]).
    #[must_use]
    pub fn offset(&self) -> ShadowOffset {
        ShadowOffset::of(self.distance, self.direction)
    }

    /// Whether the shadow turns and flips with its shape (`rotWithShape`).
    pub(crate) const fn turns_with_shape(&self) -> bool {
        self.turns_with_shape
    }

    /// Returns this shadow with its offset direction rotated clockwise by `rotation` (in
    /// 60,000ths of a degree) when `rotWithShape` is enabled.
    pub(crate) fn rotated_by(mut self, rotation: i64) -> Self {
        if self.turns_with_shape && rotation != 0 {
            self.direction = (self.direction + rotation).rem_euclid(FULL_TURN);
        }
        self
    }
}

/// An inner shadow of a shape or picture (`a:innerShdw`, ECMA-376 Part 1, 20.1.8.40) that a
/// layout can draw: casts the shape's exterior moved inward by its distance in its direction,
/// blurred by its radius, clipped to the shape's interior, and painted in its color.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct InnerShadow {
    /// The radius of its blur (`blurRad`), 0 for a sharp inner shadow.
    pub blur: Length,
    /// How far the shadow shifts inward (`dist`).
    pub distance: Length,
    /// The direction of the shadow, in 60,000ths of a degree clockwise from the right (`dir`).
    pub direction: i64,
    /// Its color, with its alpha.
    color: DrawColor,
}

impl InnerShadow {
    /// Resolves the inner shadow's inward offset and its color and opacity in `theme`'s colors,
    /// or `None` when `theme` does not give its color.
    #[must_use]
    pub fn resolve(&self, theme: &ShapeTheme) -> Option<(ShadowOffset, ShadowColor)> {
        let (rgb, opacity) = self.color.resolve(&theme.colors)?;
        Some((
            ShadowOffset::of(self.distance, self.direction),
            ShadowColor { rgb, opacity },
        ))
    }

    /// Returns this inner shadow with its offset direction rotated clockwise by `rotation` (in
    /// 60,000ths of a degree) so it turns with its shape.
    pub(crate) fn rotated_by(mut self, rotation: i64) -> Self {
        if rotation != 0 {
            self.direction = (self.direction + rotation).rem_euclid(FULL_TURN);
        }
        self
    }
}

/// A glow around a shape or picture (`a:glow`, ECMA-376 Part 1, 20.1.8.32) that a layout can
/// draw: its positive radius and its color with alpha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glow {
    /// The radius of the glow (`rad`).
    pub radius: Length,
    /// Its color, with its alpha.
    color: DrawColor,
}

impl Glow {
    /// The glow's color and opacity in `theme`'s colors, or `None` when they do not give it.
    #[must_use]
    pub fn color(&self, theme: &ShapeTheme) -> Option<ShadowColor> {
        self.color
            .resolve(&theme.colors)
            .map(|(rgb, opacity)| ShadowColor { rgb, opacity })
    }
}

/// A downward vertical reflection of a shape or picture (`a:reflection`, ECMA-376 Part 1,
/// 20.1.8.50) that a layout can draw: unscaled horizontally, mirrored vertically (`sy = -100%`),
/// unskewed, bottom-aligned, fading downward, and placed `distance` below the outer bottom edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reflection {
    /// The radius of its blur (`blurRad`), 0 for a sharp reflection.
    pub blur: Length,
    /// Opacity at and above `start_pos`, in thousandths of a percent (`stA`, `0..=100_000`).
    pub start_alpha: i64,
    /// Start position of the vertical fade along the reflected height (`stPos`, `0..=100_000`).
    pub start_pos: i64,
    /// Opacity at and below `end_pos`, in thousandths of a percent (`endA`, `0..=100_000`).
    pub end_alpha: i64,
    /// End position of the vertical fade along the reflected height (`endPos`, `0..=100_000`).
    pub end_pos: i64,
    /// Gap below the shape or picture's outer bottom edge (`dist`).
    pub distance: Length,
    /// Whether it turns with its shape (`rotWithShape`, true by default).
    turns_with_shape: bool,
}

impl Reflection {
    /// Whether the reflection turns with its shape (`rotWithShape`).
    pub(crate) const fn turns_with_shape(&self) -> bool {
        self.turns_with_shape
    }
}

/// The effects of an effect list (`a:effectLst`, ECMA-376 Part 1, 20.1.8.26), by their element
/// names, with the feature of each.
const EFFECTS: [(&str, Feature); 8] = [
    ("blur", Feature::OtherEffect),
    ("fillOverlay", Feature::OtherEffect),
    ("glow", Feature::Glow),
    ("innerShdw", Feature::Shadow),
    ("outerShdw", Feature::Shadow),
    ("prstShdw", Feature::Shadow),
    ("reflection", Feature::Reflection),
    ("softEdge", Feature::SoftEdge),
];

/// The outer shadow of the effect list of the properties `props` of a shape or a picture
/// (`spPr`) that is not skewed ([`OuterShadow`]), scaled or not, the first in the list, of which
/// it does not warn; and warns in `warnings` of each other feature of the effects and the 3-D
/// look, once for each feature: another effect of its effect list, a graph of effects with an
/// effect in it, and a 3-D look (`three_d`). An empty effect list gives no warning. A caller that does
/// not draw the outer shadow warns of [`Feature::Shadow`] itself.
pub fn effects(
    doc: &Document,
    props: NodeId,
    warnings: &mut Warnings<Warning>,
) -> Option<OuterShadow> {
    let shadow = doc
        .child(props, A, "effectLst")
        .and_then(|list| doc.child(list, A, "outerShdw"))
        .and_then(|node| outer_shadow(doc, node, warnings).map(|shadow| (node, shadow)));
    let drawn = shadow
        .as_ref()
        .map_or(&[][..], |(node, _)| std::slice::from_ref(node));
    for feature in features(doc, props, drawn, warnings) {
        warnings.push(Warning::FeatureNotSupported { feature });
    }
    shadow.map(|(_, shadow)| shadow)
}

/// Outcome of reading `a:glow` when it is handled without an unsupported-feature warning.
enum ReadGlow {
    /// Zero radius: draws nothing.
    Empty,
    /// Positive radius with a resolved color.
    Drawn(Glow),
}

/// Reads `a:glow` (`node`): `Some(ReadGlow::Drawn(glow))` for a positive radius with a readable
/// color, `Some(ReadGlow::Empty)` for a zero radius (draws nothing and clears the warning), or
/// `None` when it cannot be drawn.
fn glow_of(doc: &Document, node: NodeId, warnings: &mut Warnings<Warning>) -> Option<ReadGlow> {
    let radius = emus_of(doc, node, "rad", warnings).unwrap_or(Length::ZERO);
    if radius < Length::ZERO {
        return None;
    }
    if radius == Length::ZERO {
        return Some(ReadGlow::Empty);
    }
    let color = DrawColor::read(doc, node, warnings)?;
    Some(ReadGlow::Drawn(Glow { radius, color }))
}

impl ReadGlow {
    fn into_option(self) -> Option<Glow> {
        match self {
            Self::Empty => None,
            Self::Drawn(glow) => Some(glow),
        }
    }
}

/// Outcome of reading `a:reflection` when it is handled without an unsupported-feature warning.
enum ReadReflection {
    /// Zero opacity throughout: draws nothing.
    Empty,
    /// Drawable downward reflection.
    Drawn(Reflection),
}

impl ReadReflection {
    fn into_option(self) -> Option<Reflection> {
        match self {
            Self::Empty => None,
            Self::Drawn(reflection) => Some(reflection),
        }
    }
}

/// Reads `a:reflection` (`node`): `Some(ReadReflection::Drawn(..))` for a downward vertical
/// reflection, `Some(ReadReflection::Empty)` when fully transparent, or `None` when unsupported.
fn reflection_of(
    doc: &Document,
    node: NodeId,
    warnings: &mut Warnings<Warning>,
) -> Option<ReadReflection> {
    let pct = |name: &str, default: i64, warnings: &mut Warnings<Warning>| {
        attribute_of(doc, node, name, percentage, warnings).unwrap_or(default)
    };
    let sx = pct("sx", WHOLE_SCALE, warnings);
    let sy = pct("sy", WHOLE_SCALE, warnings);
    let kx = integer_of(doc, node, "kx", warnings).unwrap_or(0);
    let ky = integer_of(doc, node, "ky", warnings).unwrap_or(0);
    let fade_dir = integer_of(doc, node, "fadeDir", warnings).unwrap_or(QUARTER_TURN);
    let dir = integer_of(doc, node, "dir", warnings).unwrap_or(0);
    let algn_ok = doc
        .attribute(node, None, "algn")
        .is_none_or(|a| matches!(a, "b" | "bl" | "br"));
    let blur = emus_of(doc, node, "blurRad", warnings).unwrap_or(Length::ZERO);
    let distance = emus_of(doc, node, "dist", warnings).unwrap_or(Length::ZERO);
    let plain = sx == WHOLE_SCALE
        && sy == -WHOLE_SCALE
        && kx == 0
        && ky == 0
        && fade_dir == QUARTER_TURN
        && (distance == Length::ZERO || dir == QUARTER_TURN)
        && algn_ok;
    if !plain || blur < Length::ZERO || distance < Length::ZERO {
        return None;
    }
    let start_alpha = pct("stA", WHOLE_SCALE, warnings).clamp(0, WHOLE_SCALE);
    let start_pos = pct("stPos", 0, warnings).clamp(0, WHOLE_SCALE);
    let end_alpha = pct("endA", 0, warnings).clamp(0, WHOLE_SCALE);
    let end_pos = pct("endPos", WHOLE_SCALE, warnings).clamp(0, WHOLE_SCALE);
    if start_alpha == 0 && end_alpha == 0 {
        return Some(ReadReflection::Empty);
    }
    let turns_with_shape = doc
        .attribute(node, None, "rotWithShape")
        .is_none_or(crate::boolean);
    Some(ReadReflection::Drawn(Reflection {
        blur,
        start_alpha,
        start_pos,
        end_alpha,
        end_pos,
        distance,
        turns_with_shape,
    }))
}

/// The drawable effects read from a shape's properties (`spPr`).
#[derive(Default)]
pub(crate) struct ShapeEffects {
    pub(crate) outer_shadow: Option<OuterShadow>,
    pub(crate) inner_shadow: Option<InnerShadow>,
    pub(crate) glow: Option<Glow>,
    pub(crate) reflection: Option<Reflection>,
}

/// The drawable effects read from a picture's properties (`pic:spPr`).
#[derive(Default)]
pub(crate) struct PictureEffects {
    pub(crate) outer_shadow: Option<OuterShadow>,
    pub(crate) inner_shadow: Option<InnerShadow>,
    pub(crate) soft_edge: Option<Length>,
    pub(crate) glow: Option<Glow>,
    pub(crate) reflection: Option<Reflection>,
}

/// Reads the drawable effects of `props`, optionally including `a:softEdge` (for pictures),
/// and warns in `warnings` of every other unsupported effect or 3-D look.
fn read_effects(
    doc: &Document,
    props: NodeId,
    with_soft_edge: bool,
    warnings: &mut Warnings<Warning>,
) -> PictureEffects {
    let list = doc.child(props, A, "effectLst");
    let shadow = list
        .and_then(|list| doc.child(list, A, "outerShdw"))
        .and_then(|node| outer_shadow(doc, node, warnings).map(|shadow| (node, shadow)))
        .filter(|(_, shadow)| shadow.scale.is_whole());
    let inner = list
        .and_then(|list| doc.child(list, A, "innerShdw"))
        .and_then(|node| inner_shadow(doc, node, warnings).map(|shadow| (node, shadow)));
    let soft_edge = with_soft_edge
        .then_some(list)
        .flatten()
        .and_then(|list| doc.child(list, A, "softEdge"))
        .and_then(|node| {
            let rad = emus_of(doc, node, "rad", warnings).unwrap_or(Length::ZERO);
            (rad >= Length::ZERO).then_some((node, rad))
        });
    let glow = list
        .and_then(|list| doc.child(list, A, "glow"))
        .and_then(|node| glow_of(doc, node, warnings).map(|glow| (node, glow)));
    let reflection = list
        .and_then(|list| doc.child(list, A, "reflection"))
        .and_then(|node| reflection_of(doc, node, warnings).map(|refl| (node, refl)));
    let drawn: Vec<NodeId> = [
        shadow.as_ref().map(|(n, _)| *n),
        inner.as_ref().map(|(n, _)| *n),
        soft_edge.as_ref().map(|(n, _)| *n),
        glow.as_ref().map(|(n, _)| *n),
        reflection.as_ref().map(|(n, _)| *n),
    ]
    .into_iter()
    .flatten()
    .collect();
    for feature in features(doc, props, &drawn, warnings) {
        warnings.push(Warning::FeatureNotSupported { feature });
    }
    PictureEffects {
        outer_shadow: shadow.map(|(_, shadow)| shadow),
        inner_shadow: inner.map(|(_, shadow)| shadow),
        soft_edge: soft_edge.and_then(|(_, rad)| (rad > Length::ZERO).then_some(rad)),
        glow: glow.and_then(|(_, glow)| glow.into_option()),
        reflection: reflection.and_then(|(_, refl)| refl.into_option()),
    }
}

/// The drawable outer shadow, inner shadow (`a:innerShdw`), glow (`a:glow`), and reflection
/// (`a:reflection`) of a shape's properties `props`, warning in `warnings` of every other
/// unsupported effect or 3-D look.
pub(crate) fn shape_effects_of(
    doc: &Document,
    props: NodeId,
    warnings: &mut Warnings<Warning>,
) -> ShapeEffects {
    let effects = read_effects(doc, props, false, warnings);
    ShapeEffects {
        outer_shadow: effects.outer_shadow,
        inner_shadow: effects.inner_shadow,
        glow: effects.glow,
        reflection: effects.reflection,
    }
}

/// The drawable outer shadow, inner shadow (`a:innerShdw`), soft-edge radius (`a:softEdge`),
/// glow (`a:glow`), and reflection (`a:reflection`) of a picture's properties `props`
/// (`pic:spPr`), warning in `warnings` of every other unsupported effect or 3-D look. A soft
/// edge or glow with `rad="0"`, or a reflection with zero opacity, clears the warning and
/// returns `None`.
pub(crate) fn picture_effects_of(
    doc: &Document,
    props: NodeId,
    warnings: &mut Warnings<Warning>,
) -> PictureEffects {
    read_effects(doc, props, true, warnings)
}

/// An outer shadow defined in a theme's effect style (`a:effectStyle/a:effectLst/a:outerShdw`),
/// whose color is either a concrete [`DrawColor`] or the placeholder color (`phClr`) with its
/// [`PlaceholderModifiers`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThemeShadow {
    blur: Length,
    distance: Length,
    direction: i64,
    turns_with_shape: bool,
    color: ThemeShadowColor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ThemeShadowColor {
    Fixed(DrawColor),
    Placeholder(PlaceholderModifiers),
}

impl ThemeShadow {
    /// Resolves this theme shadow for a shape whose `a:effectRef` holds `reference_color`.
    pub(crate) fn resolve(&self, reference_color: Option<&DrawColor>) -> Option<OuterShadow> {
        let color = match &self.color {
            ThemeShadowColor::Fixed(color) => color.clone(),
            ThemeShadowColor::Placeholder(modifiers) => {
                reference_color?.clone().in_place_of(*modifiers)
            }
        };
        Some(OuterShadow {
            blur: self.blur,
            distance: self.distance,
            scale: ShadowScale::WHOLE,
            direction: self.direction,
            turns_with_shape: self.turns_with_shape,
            color,
        })
    }
}

/// The geometry of an outer shadow when it is not skewed and its direction, blur and distance
/// are not negative.
struct ShadowGeometry {
    blur: Length,
    distance: Length,
    direction: i64,
    scale: ShadowScale,
    turns_with_shape: bool,
}

/// The geometry of the outer shadow `node` ([`ShadowGeometry`]), or `None` when it is skewed or
/// a direction, blur or distance is negative. A scale that does not read counts as missing, with
/// a warning in `warnings`, and a missing one as 100%; an alignment that does not read, or is
/// missing, is the bottom.
fn outer_shadow_geometry(
    doc: &Document,
    node: NodeId,
    warnings: &mut Warnings<Warning>,
) -> Option<ShadowGeometry> {
    let skewed = integer_of(doc, node, "kx", warnings).unwrap_or(0) != 0
        || integer_of(doc, node, "ky", warnings).unwrap_or(0) != 0;
    let direction = integer_of(doc, node, "dir", warnings).unwrap_or(0);
    if skewed || direction < 0 {
        return None;
    }
    let blur = emus_of(doc, node, "blurRad", warnings).unwrap_or(Length::ZERO);
    let distance = emus_of(doc, node, "dist", warnings).unwrap_or(Length::ZERO);
    if blur < Length::ZERO || distance < Length::ZERO {
        return None;
    }
    let mut part = |name: &str| integer_of(doc, node, name, warnings).unwrap_or(WHOLE_SCALE);
    let (across, down) = (part("sx"), part("sy"));
    let align = doc
        .attribute(node, None, "algn")
        .and_then(RectAlignment::of)
        .unwrap_or(RectAlignment::Bottom);
    let turns_with_shape = doc
        .attribute(node, None, "rotWithShape")
        .is_none_or(crate::boolean);
    Some(ShadowGeometry {
        blur,
        distance,
        direction,
        scale: ShadowScale {
            across,
            down,
            align,
        },
        turns_with_shape,
    })
}

/// The inner shadow of `node` (`a:innerShdw`), or `None` when a layout cannot draw it: when
/// its blur, distance, or direction is negative, or it gives no color.
fn inner_shadow(
    doc: &Document,
    node: NodeId,
    warnings: &mut Warnings<Warning>,
) -> Option<InnerShadow> {
    let direction = integer_of(doc, node, "dir", warnings).unwrap_or(0);
    let blur = emus_of(doc, node, "blurRad", warnings).unwrap_or(Length::ZERO);
    let distance = emus_of(doc, node, "dist", warnings).unwrap_or(Length::ZERO);
    if direction < 0 || blur < Length::ZERO || distance < Length::ZERO {
        return None;
    }
    Some(InnerShadow {
        blur,
        distance,
        direction,
        color: DrawColor::read(doc, node, warnings)?,
    })
}

/// The outer shadow of `node` (`a:outerShdw`), or `None` when it is skewed or gives no color. A
/// length or an angle that does not read counts as missing, with a warning in `warnings`, and a
/// missing one as the schema's default: no blur, no distance, the direction 0 and no scale or
/// skew.
fn outer_shadow(
    doc: &Document,
    node: NodeId,
    warnings: &mut Warnings<Warning>,
) -> Option<OuterShadow> {
    let geometry = outer_shadow_geometry(doc, node, warnings)?;
    Some(OuterShadow {
        blur: geometry.blur,
        distance: geometry.distance,
        direction: geometry.direction,
        scale: geometry.scale,
        turns_with_shape: geometry.turns_with_shape,
        color: DrawColor::read(doc, node, warnings)?,
    })
}

/// Reads an effect style (`a:effectStyle`) of a theme: its drawable outer shadow (supporting
/// both concrete colors and `phClr` with placeholder modifiers), and whether the style holds
/// any other effect or 3-D look that F-Office does not draw.
pub(crate) fn effect_style(
    doc: &Document,
    style: NodeId,
    warnings: &mut Warnings<Warning>,
) -> (Option<ThemeShadow>, bool) {
    let drawn = doc
        .child(style, A, "effectLst")
        .and_then(|list| doc.child(list, A, "outerShdw"))
        .and_then(|node| {
            let ShadowGeometry {
                blur,
                distance,
                direction,
                scale,
                turns_with_shape,
            } = outer_shadow_geometry(doc, node, warnings)?;
            if !scale.is_whole() {
                return None;
            }
            let color = PlaceholderModifiers::read_child(doc, node, warnings)
                .map(ThemeShadowColor::Placeholder)
                .or_else(|| DrawColor::read(doc, node, warnings).map(ThemeShadowColor::Fixed))?;
            Some((
                node,
                ThemeShadow {
                    blur,
                    distance,
                    direction,
                    turns_with_shape,
                    color,
                },
            ))
        });
    let drawn_slice = drawn
        .as_ref()
        .map_or(&[][..], |(node, _)| std::slice::from_ref(node));
    let left_out = !features(doc, style, drawn_slice, warnings).is_empty();
    (drawn.map(|(_, shadow)| shadow), left_out)
}

/// The features of the effects and the 3-D look of the properties `props`, each once, as
/// [`effects`] warns of them, without the effects `drawn` that a layout draws, with the
/// warnings of the values of the 3-D look in `warnings`.
fn features(
    doc: &Document,
    props: NodeId,
    drawn: &[NodeId],
    warnings: &mut Warnings<Warning>,
) -> Vec<Feature> {
    let mut features = Vec::new();
    let listed = doc
        .child(props, A, "effectLst")
        .into_iter()
        .flat_map(|list| doc.child_elements(list))
        .filter(|effect| !drawn.contains(effect))
        .filter_map(|effect| {
            EFFECTS
                .iter()
                .find(|(name, _)| doc.is(effect, A, name))
                .map(|&(_, feature)| feature)
        });
    let graph = doc
        .child(props, A, "effectDag")
        .filter(|graph| doc.child_elements(*graph).next().is_some())
        .map(|_| Feature::OtherEffect);
    let look = three_d(doc, props, warnings).then_some(Feature::ThreeD);
    for feature in listed.chain(graph).chain(look) {
        if !features.contains(&feature) {
            features.push(feature);
        }
    }
    features
}

/// Whether the properties `props` give a 3-D look (ECMA-376 Part 1, 20.1.5): a camera
/// (`a:scene3d/a:camera`) other than the flat view from the front (`orthographicFront`) or
/// turned by its `a:rot`, or a shape with a bevel (`a:bevelT`, `a:bevelB`) of some size, an
/// extrusion (`extrusionH`) or a contour (`contourW`) other than zero (`a:sp3d`). A light rig alone
/// changes nothing on a flat shape, and a missing size of a bevel is the schema's default,
/// 76,200 EMU. A size or an angle that is given and does not read counts as zero, with a
/// warning in `warnings`. The 3-D look gives only the warning of [`Feature::ThreeD`], as
/// F-Office draws none.
fn three_d(doc: &Document, props: NodeId, warnings: &mut Warnings<Warning>) -> bool {
    let mut value = |node: NodeId, name: &str| {
        attribute_of(
            doc,
            node,
            name,
            |text| text.trim().parse::<i64>().ok(),
            warnings,
        )
    };
    let turned = doc
        .child(props, A, "scene3d")
        .and_then(|scene| doc.child(scene, A, "camera"))
        .is_some_and(|camera| {
            doc.attribute(camera, None, "prst") != Some("orthographicFront")
                || doc.child(camera, A, "rot").is_some_and(|rot| {
                    ["lat", "lon", "rev"]
                        .iter()
                        .any(|n| value(rot, n).is_some_and(|angle| angle != 0))
                })
        });
    let shaped = doc.child(props, A, "sp3d").is_some_and(|shape| {
        let bevel = ["bevelT", "bevelB"]
            .iter()
            .filter_map(|name| doc.child(shape, A, name))
            .any(|bevel| {
                ["w", "h"].iter().any(|n| {
                    doc.attribute(bevel, None, n).is_none()
                        || value(bevel, n).is_some_and(|size| size != 0)
                })
            });
        bevel
            || ["extrusionH", "contourW"]
                .iter()
                .any(|n| value(shape, n).is_some_and(|size| size != 0))
    });
    turned || shaped
}

/// A color effect of a picture (`a:blip` child, ECMA-376 Part 1, 20.1.8) that F-Office applies
/// to decoded pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PictureColorEffect {
    /// Grayscale (`a:grayscl`).
    Grayscale,
    /// Brightness and contrast (`a:lum`), in thousandths of a percent (`-100_000..=100_000`).
    Luminance {
        /// Brightness shift in thousandths of a percent.
        bright: i32,
        /// Contrast adjustment in thousandths of a percent.
        contrast: i32,
    },
    /// Bi-level black-and-white threshold (`a:biLevel`), in thousandths of a percent
    /// (`0..=100_000`).
    BiLevel {
        /// Threshold in thousandths of a percent.
        threshold: i32,
    },
    /// Duotone linear ramp from `dark` to `light` by luminance (`a:duotone`).
    Duotone {
        /// Color mapped to black.
        dark: DrawColor,
        /// Color mapped to white.
        light: DrawColor,
    },
    /// Color replacement (`a:clrChange`).
    ColorChange {
        /// Source color to match.
        from: DrawColor,
        /// Replacement color (with optional alpha).
        to: DrawColor,
        /// Whether replacement updates alpha and uses the alpha-enabled matching tolerance.
        use_alpha: bool,
    },
}

impl PictureColorEffect {
    /// Resolves this picture color effect against `scheme`, returning `None` when a referenced
    /// theme color is absent from `scheme`.
    #[must_use]
    pub fn resolve(&self, scheme: &SchemeColors) -> Option<ColorEffect> {
        match self {
            Self::Grayscale => Some(ColorEffect::Gray709),
            Self::Luminance { bright, contrast } => Some(ColorEffect::Luminance {
                bright: *bright,
                contrast: *contrast,
            }),
            Self::BiLevel { threshold } => Some(ColorEffect::BiLevel {
                threshold: *threshold,
            }),
            Self::Duotone { dark, light } => Some(ColorEffect::Duotone {
                dark: dark.resolve(scheme)?.0,
                light: light.resolve(scheme)?.0,
            }),
            Self::ColorChange {
                from,
                to,
                use_alpha,
            } => {
                let (from, _) = from.resolve(scheme)?;
                let (to, opacity) = to.resolve(scheme)?;
                let alpha = (opacity.share() * 255 + 50_000) / 100_000;
                let to_alpha = u8::try_from(alpha.clamp(0, 255)).unwrap_or(u8::MAX);
                Some(ColorEffect::ColorChange {
                    from,
                    to,
                    to_alpha,
                    use_alpha: *use_alpha,
                })
            }
        }
    }
}

/// Reads the supported color effects of a picture's image (`a:blip`) in written element order
/// (`a:grayscl`, `a:lum`, `a:biLevel`, `a:duotone`, `a:clrChange`), and warns once in `warnings`
/// of [`Feature::PictureEffect`] when `blip` holds any other DrawingML color effect (or a
/// malformed supported one). Transparency (`a:alphaModFix`), extensions (`a:extLst`), and a zero
/// `a:lum` neither push a color effect nor warn.
pub fn picture_effects(
    doc: &Document,
    blip: NodeId,
    warnings: &mut Warnings<Warning>,
) -> Vec<PictureColorEffect> {
    let mut effects = Vec::new();
    let mut unsupported = false;
    for child in doc.child_elements(blip) {
        let Some(element) = doc.element(child) else {
            continue;
        };
        let name = element.name.local;
        if !doc.is(child, A, name) {
            continue;
        }
        match read_picture_effect(doc, child, name, warnings) {
            ReadPictureEffect::Ignore => {}
            ReadPictureEffect::Supported(effect) => effects.push(effect),
            ReadPictureEffect::Unsupported => unsupported = true,
        }
    }
    if unsupported {
        warnings.push(Warning::FeatureNotSupported {
            feature: Feature::PictureEffect,
        });
    }
    effects
}

enum ReadPictureEffect {
    Ignore,
    Supported(PictureColorEffect),
    Unsupported,
}

/// Reads one DrawingML child element of `a:blip`.
fn read_picture_effect(
    doc: &Document,
    node: NodeId,
    name: &str,
    warnings: &mut Warnings<Warning>,
) -> ReadPictureEffect {
    match name {
        "alphaModFix" | "extLst" => ReadPictureEffect::Ignore,
        "grayscl" => ReadPictureEffect::Supported(PictureColorEffect::Grayscale),
        "lum" => read_lum(doc, node),
        "biLevel" => read_bilevel(doc, node),
        "duotone" => read_duotone(doc, node, warnings),
        "clrChange" => read_clr_change(doc, node, warnings),
        _ => ReadPictureEffect::Unsupported,
    }
}

/// Reads `a:lum` (`bright`, `contrast`).
fn read_lum(doc: &Document, node: NodeId) -> ReadPictureEffect {
    let parse = |attr: &str| match doc.attribute(node, None, attr) {
        None => Some(0_i64),
        Some(value) => percentage(value),
    };
    let (Some(bright), Some(contrast)) = (parse("bright"), parse("contrast")) else {
        return ReadPictureEffect::Unsupported;
    };
    if bright == 0 && contrast == 0 {
        return ReadPictureEffect::Ignore;
    }
    let clamp = |v: i64| i32::try_from(v.clamp(-100_000, 100_000)).unwrap_or(0);
    ReadPictureEffect::Supported(PictureColorEffect::Luminance {
        bright: clamp(bright),
        contrast: clamp(contrast),
    })
}

/// Reads `a:biLevel` (`thresh`).
fn read_bilevel(doc: &Document, node: NodeId) -> ReadPictureEffect {
    let Some(thresh) = doc.attribute(node, None, "thresh").and_then(percentage) else {
        return ReadPictureEffect::Unsupported;
    };
    let threshold = i32::try_from(thresh.clamp(0, 100_000)).unwrap_or(0);
    ReadPictureEffect::Supported(PictureColorEffect::BiLevel { threshold })
}

/// Reads `a:duotone` (two direct color children).
fn read_duotone(
    doc: &Document,
    node: NodeId,
    warnings: &mut Warnings<Warning>,
) -> ReadPictureEffect {
    let mut colors = DrawColor::read_all(doc, node, warnings).into_iter();
    let (Some(dark), Some(light), None) = (colors.next(), colors.next(), colors.next()) else {
        return ReadPictureEffect::Unsupported;
    };
    ReadPictureEffect::Supported(PictureColorEffect::Duotone { dark, light })
}

/// Reads `a:clrChange` (`a:clrFrom`, `a:clrTo`, optional `useA` defaulting to `true`).
fn read_clr_change(
    doc: &Document,
    node: NodeId,
    warnings: &mut Warnings<Warning>,
) -> ReadPictureEffect {
    let from = doc
        .child(node, A, "clrFrom")
        .and_then(|c| DrawColor::read(doc, c, warnings));
    let to = doc
        .child(node, A, "clrTo")
        .and_then(|c| DrawColor::read(doc, c, warnings));
    let (Some(from), Some(to)) = (from, to) else {
        return ReadPictureEffect::Unsupported;
    };
    let use_alpha = doc.attribute(node, None, "useA").is_none_or(crate::boolean);
    ReadPictureEffect::Supported(PictureColorEffect::ColorChange {
        from,
        to,
        use_alpha,
    })
}

#[cfg(test)]
mod tests;
