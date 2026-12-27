//! Vector SVG lowering into [`f_office_paint::Item`] display-list primitives and [`SvgText`] runs.
//!
//! Uses pure-Rust `usvg` with external resource resolution disabled (only bounded inline PNG/JPEG
//! `data:` URIs are accepted) and explicit limits on input size, node count, and tree depth.
//! Each file is parsed once, under one set of limits: the crate decompresses an SVGZ file itself
//! up to [`MAX_SVG_BYTES`], refuses a document type definition, and builds both the drawing and
//! the text runs from one XML document. Coordinates are evaluated in SVG user space and rounded
//! once when emitted into display-list integer units ([`Length`]).

mod lower;
mod text;

pub use crate::text::{bold_weight, italic_style};

use std::borrow::Cow;
use std::fmt;
use std::io::Read;
use std::sync::Arc;

use f_office_paint::{GroupClip, ImageColor, Item, Opacity, Rgb, Turn};
use f_office_units::Length;
use usvg::roxmltree::{self, Document, ParsingOptions};
use usvg::{ImageHrefResolver, ImageKind, Options, Tree};

/// Maximum byte length of an SVG or SVGZ input accepted by [`inspect`] and [`play`], and of the
/// SVG text that an SVGZ input decompresses to.
pub const MAX_SVG_BYTES: usize = 8 * 1024 * 1024;

/// Maximum number of XML nodes (elements, texts, comments and processing instructions) of the
/// SVG text: the number of elements that `usvg` itself takes into its tree.
const MAX_XML_NODES: u32 = 1_000_000;

/// The first two bytes of a gzip stream, which start an SVGZ file.
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

/// Maximum number of SVG tree nodes visited during one [`play`] call.
pub const MAX_SVG_NODES: usize = 50_000;

/// Maximum nesting depth of groups, clips, and XML elements traversed during parsing and lowering.
pub const MAX_SVG_DEPTH: u32 = 64;

/// Maximum byte length of one inline `data:image/...;base64,...` image embedded inside an SVG.
pub const MAX_EMBEDDED_IMAGE_BYTES: usize = 8 * 1024 * 1024;

/// Target rectangle on the page into which an SVG viewport is mapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Left edge of the uncropped SVG viewport on the page.
    pub x: Length,
    /// Top edge of the uncropped SVG viewport on the page.
    pub y: Length,
    /// Width of the uncropped SVG viewport on the page.
    pub width: Length,
    /// Height of the uncropped SVG viewport on the page.
    pub height: Length,
}

/// Optional picture-level modifiers applied while lowering an SVG into a [`Frame`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlayOptions {
    /// Alpha multiplier applied to all painted fills, strokes, and text.
    pub opacity: Opacity,
    /// Color effect (such as grayscale or brightness/contrast) applied to painted colors.
    pub color: ImageColor,
    /// Optional 2x2 rotation/flip matrix applied around `pivot` (or the frame center when `None`).
    pub turn: Option<Turn>,
    /// Pivot point for `turn` in page coordinates; defaults to the center of `Frame`.
    pub pivot: Option<(Length, Length)>,
    /// Whether internal SVG transparency (`opacity`, `fill-opacity`, `stroke-opacity`,
    /// `stop-opacity` below `1.0`) may be blended against white. Callers with a paired raster
    /// fallback can set this to `false` so SVGs needing real alpha compositing fall back cleanly.
    pub allow_opaque_blend: bool,
    /// Whether `<linearGradient>` paints are lowered to axial [`f_office_paint::Item::Gradient`]
    /// items. Callers with a paired raster fallback can set this to `false` to match rasterized
    /// gradient exports.
    pub allow_gradients: bool,
}

impl Default for PlayOptions {
    fn default() -> Self {
        Self {
            opacity: Opacity::FULL,
            color: ImageColor::Original,
            turn: None,
            pivot: None,
            allow_opaque_blend: true,
            allow_gradients: true,
        }
    }
}

impl PlayOptions {
    /// Creates default playback options (opaque, original colors, upright).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the picture opacity multiplier.
    #[must_use]
    pub fn with_opacity(mut self, opacity: Opacity) -> Self {
        self.opacity = opacity;
        self
    }

    /// Sets the picture color effect.
    #[must_use]
    pub fn with_color(mut self, color: ImageColor) -> Self {
        self.color = color;
        self
    }

    /// Sets a rotation/flip transform around `pivot` in page coordinates.
    #[must_use]
    pub fn with_turn(mut self, turn: Turn, pivot: (Length, Length)) -> Self {
        self.turn = Some(turn);
        self.pivot = Some(pivot);
        self
    }

    /// Sets whether internal SVG transparency may be approximated by blending against white.
    #[must_use]
    pub fn with_allow_opaque_blend(mut self, allow: bool) -> Self {
        self.allow_opaque_blend = allow;
        self
    }

    /// Sets whether `<linearGradient>` paints are lowered to axial gradients or rejected.
    #[must_use]
    pub fn with_allow_gradients(mut self, allow: bool) -> Self {
        self.allow_gradients = allow;
        self
    }
}

/// Horizontal text anchor for an [`SvgText`] run (`text-anchor` attribute).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextAnchor {
    /// Baseline origin sits at the start (left edge for LTR) of the text.
    #[default]
    Start,
    /// Baseline origin sits at the horizontal center of the text.
    Middle,
    /// Baseline origin sits at the end (right edge for LTR) of the text.
    End,
}

/// A text chunk of an SVG `<text>` element for the format crate to shape with its fonts: the
/// spans that follow one another from one anchor point.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SvgText {
    /// The spans of the chunk in reading order, each drawn where the one before it ends.
    pub spans: Vec<SvgSpan>,
    /// Baseline anchor x coordinate in display-list units.
    pub x: Length,
    /// Baseline anchor y coordinate in display-list units.
    pub y: Length,
    /// Horizontal alignment of the whole chunk relative to `(x, y)`.
    pub anchor: TextAnchor,
    /// Optional rotation/flip applied to the glyph runs.
    pub turn: Option<Turn>,
}

/// A piece of an [`SvgText`] in one style.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SvgSpan {
    /// UTF-8 text content.
    pub text: String,
    /// The families of `font-family` in the order of preference, never empty.
    pub families: Vec<String>,
    /// Font size in display-list units.
    pub size: Length,
    /// Whether the span requests bold weight (`>= 600` or `bold`).
    pub bold: bool,
    /// Whether the span requests italic or oblique style.
    pub italic: bool,
    /// Fill color after opacity and color effects.
    pub color: Rgb,
    /// How far the span moves from the end of the one before it (`dx`), in display-list units.
    pub dx: Length,
    /// How far the span and the ones after it move down (`dy`), in display-list units.
    pub dy: Length,
}

/// One lowered drawing produced from an SVG tree.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Drawing {
    /// A display-list item (`Path`, `Gradient`, or `Image`).
    Item(Item),
    /// A text chunk to be shaped by the format crate.
    Text(SvgText),
    /// Child drawings clipped to `clip`.
    Clipped(Clipped),
}

/// Lowered drawings visible only inside `clip`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Clipped {
    /// Clip path in page display-list coordinates.
    pub clip: GroupClip,
    /// Clipped child drawings in painting order.
    pub drawings: Vec<Drawing>,
}

/// Natural viewport dimensions of an SVG document in CSS pixels (96 DPI).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SvgInfo {
    /// Viewport width in CSS pixels (`> 0`).
    pub width_px: f32,
    /// Viewport height in CSS pixels (`> 0`).
    pub height_px: f32,
}

impl SvgInfo {
    /// Rounded pixel dimensions `(width, height)` clamped to at least `1` pixel per side.
    #[must_use]
    pub fn pixels_rounded(self) -> (u32, u32) {
        let round = |value: f32| -> u32 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped to 1.0..=u32::MAX"
            )]
            let px = value.round().clamp(1.0, 16_777_215.0) as u32;
            px
        };
        (round(self.width_px), round(self.height_px))
    }
}

/// What [`play`] draws in another way than the file asks, while it draws the rest. A warning
/// names what is left out, never content of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Warning {
    /// A text (`text` or `tspan`) whose place or font size on the page is not a finite number,
    /// such as after a transform whose scale overflows: the text is not drawn.
    TextNotPlaced,
}

impl Warning {
    /// The stable kebab-case name of the warning.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::TextNotPlaced => "svg-text-not-placed",
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TextNotPlaced => f.write_str(
                "a text of the SVG picture whose place or font size on the page is not a finite \
                 number is not drawn",
            ),
        }
    }
}

/// The warnings of one [`play`].
pub type Warnings = f_office_warnings::Warnings<Warning>;

/// A value of [`play`] with its warnings.
pub type Warned<T> = f_office_warnings::Warned<T, Warning>;

/// Failure returned by [`inspect`] or [`play`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SvgError {
    /// Input, or the SVG text that an SVGZ input decompresses to, exceeds [`MAX_SVG_BYTES`].
    TooLarge,
    /// Input is not valid SVG/SVGZ XML or has zero viewport dimensions.
    Parse,
    /// SVG uses a feature not supported by the vector lowerer (such as filters, masks, or
    /// patterns, or a document type definition, which the parser refuses) so callers with a
    /// paired raster fallback should use that fallback.
    Unsupported(&'static str),
    /// SVG exceeds [`MAX_SVG_NODES`] or [`MAX_SVG_DEPTH`].
    Limit,
}

impl fmt::Display for SvgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "SVG exceeds {MAX_SVG_BYTES} byte limit"),
            Self::Parse => f.write_str("invalid SVG document"),
            Self::Unsupported(feature) => write!(f, "unsupported SVG feature: {feature}"),
            Self::Limit => f.write_str("SVG exceeds node or nesting depth limits"),
        }
    }
}

impl std::error::Error for SvgError {}

/// Parses an SVG (or gzipped SVGZ) document and returns its natural viewport dimensions in CSS
/// pixels (96 DPI).
///
/// # Errors
///
/// Returns [`SvgError::TooLarge`] when `bytes` or its decompressed text exceeds
/// [`MAX_SVG_BYTES`], [`SvgError::Unsupported`] for a document type definition, or
/// [`SvgError::Parse`] when the input cannot be parsed as SVG.
pub fn inspect(bytes: &[u8]) -> Result<SvgInfo, SvgError> {
    let text = svg_text(bytes)?;
    let xml = parse_xml(&text)?;
    let tree = parse_tree(&xml)?;
    let size = tree.size();
    let (width_px, height_px) = (size.width(), size.height());
    if !width_px.is_finite() || !height_px.is_finite() || width_px <= 0.0 || height_px <= 0.0 {
        return Err(SvgError::Parse);
    }
    Ok(SvgInfo {
        width_px,
        height_px,
    })
}

/// Lowers an SVG (or SVGZ) document into display-list [`Drawing`] items mapped into `frame`,
/// with a [`Warning`] for each text that is not drawn.
///
/// External network and filesystem references are disabled; only bounded inline PNG/JPEG data
/// URIs are accepted. Filters, masks, radial gradients, and patterns return
/// [`SvgError::Unsupported`] so callers with a paired PNG fallback can fall back cleanly.
///
/// # Errors
///
/// Returns [`SvgError`] on oversized, malformed, resource-limit-exceeding, or unsupported SVGs.
pub fn play(
    bytes: &[u8],
    frame: Frame,
    options: &PlayOptions,
) -> Result<Warned<Vec<Drawing>>, SvgError> {
    if frame.width <= Length::ZERO || frame.height <= Length::ZERO {
        return Ok(Warned::new(Vec::new(), Warnings::new()));
    }
    let text = svg_text(bytes)?;
    let xml = parse_xml(&text)?;
    let tree = parse_tree(&xml)?;
    let mut drawings = lower::lower_tree(&tree, frame, options)?;
    let mut warnings = Warnings::new();
    drawings.extend(text::extract_texts(
        &xml,
        &tree,
        frame,
        options,
        &mut warnings,
    )?);
    Ok(Warned::new(drawings, warnings))
}

/// Builds strict `usvg::Options` that disable all filesystem and network loads.
fn strict_options() -> Options<'static> {
    Options {
        max_depth: MAX_SVG_DEPTH,
        resources_dir: None,
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(|mime, data, _| {
                if data.len() > MAX_EMBEDDED_IMAGE_BYTES {
                    return None;
                }
                match mime {
                    "image/png" => Some(ImageKind::PNG(data)),
                    "image/jpg" | "image/jpeg" => Some(ImageKind::JPEG(data)),
                    _ => None,
                }
            }),
            resolve_string: Box::new(|_, _| None),
        },
        ..Options::default()
    }
}

/// The SVG text of `bytes`: the bytes themselves, or the text that an SVGZ file (a gzip stream,
/// of one or more members) decompresses to, each within [`MAX_SVG_BYTES`].
fn svg_text(bytes: &[u8]) -> Result<Cow<'_, str>, SvgError> {
    if bytes.len() > MAX_SVG_BYTES {
        return Err(SvgError::TooLarge);
    }
    if !bytes.starts_with(&GZIP_MAGIC) {
        return std::str::from_utf8(bytes)
            .map(Cow::Borrowed)
            .map_err(|_| SvgError::Parse);
    }
    // One byte past the limit tells a text at the limit from a longer one, without reading more.
    let past_limit = u64::try_from(MAX_SVG_BYTES).map_or(u64::MAX, |limit| limit.saturating_add(1));
    let mut text = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes)
        .take(past_limit)
        .read_to_end(&mut text)
        .map_err(|_| SvgError::Parse)?;
    if text.len() > MAX_SVG_BYTES {
        return Err(SvgError::TooLarge);
    }
    String::from_utf8(text)
        .map(Cow::Owned)
        .map_err(|_| SvgError::Parse)
}

/// The XML document of an SVG text, which holds at most [`MAX_XML_NODES`] nodes.
///
/// A document type declaration with an internal subset is refused: the subset can declare
/// entities, and the parser bounds the nesting of their references but not the length of the
/// text that they expand to. A declaration without one, such as the `<!DOCTYPE svg PUBLIC ...>`
/// line that many editors write, declares nothing and is taken; nothing is fetched for it.
fn parse_xml(text: &str) -> Result<Document<'_>, SvgError> {
    let parse = |allow_dtd| {
        let options = ParsingOptions {
            allow_dtd,
            nodes_limit: MAX_XML_NODES,
            ..ParsingOptions::default()
        };
        Document::parse_with_options(text, options)
    };
    let parsed = match parse(false) {
        Err(roxmltree::Error::DtdDetected) if !has_internal_subset(text) => parse(true),
        parsed => parsed,
    };
    parsed.map_err(|err| match err {
        roxmltree::Error::DtdDetected => SvgError::Unsupported("document type definition"),
        roxmltree::Error::NodesLimitReached => SvgError::Limit,
        _ => SvgError::Parse,
    })
}

/// Whether the document type declaration of an XML text has an internal subset (`[` ... `]`),
/// or cannot be told apart from one. The declaration follows the XML declaration, comments,
/// processing instructions and white space; its literals (the public and the system ID) may
/// hold `[` and `>`.
fn has_internal_subset(text: &str) -> bool {
    let mut rest = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        let skipped = if let Some(after) = rest.strip_prefix("<?") {
            after.split_once("?>")
        } else if let Some(after) = rest.strip_prefix("<!--") {
            after.split_once("-->")
        } else {
            break;
        };
        let Some((_, after)) = skipped else {
            return true;
        };
        rest = after;
    }
    let Some(mut rest) = rest.strip_prefix("<!DOCTYPE") else {
        return true;
    };
    loop {
        let Some(at) = rest.find(['"', '\'', '[', '>']) else {
            return true;
        };
        let (_, from) = rest.split_at(at);
        let mut chars = from.chars();
        match chars.next() {
            Some('>') => return false,
            Some(quote @ ('"' | '\'')) => {
                let Some((_, after)) = chars.as_str().split_once(quote) else {
                    return true;
                };
                rest = after;
            }
            _ => return true,
        }
    }
}

/// The tree that `usvg` builds from the XML document of an SVG file, under [`strict_options`].
fn parse_tree(xml: &Document<'_>) -> Result<Tree, SvgError> {
    Tree::from_xmltree(xml, &strict_options()).map_err(|err| match err {
        usvg::Error::ElementsLimitReached => SvgError::Limit,
        _ => SvgError::Parse,
    })
}

/// Converts an [`Opacity`] (`0..=100_000`) to `0.0..=1.0`.
pub(crate) fn opacity_f32(opacity: Opacity) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "share is in 0..=100_000")]
    let num = opacity.share() as f32;
    #[expect(clippy::cast_precision_loss, reason = "FULL.share() is 100_000")]
    let den = Opacity::FULL.share() as f32;
    (num / den).clamp(0.0, 1.0)
}

/// Applies `opacity` (0.0..=1.0) blended over white and `color` effect to an sRGB color.
pub(crate) fn resolve_rgb(color: usvg::Color, opacity: f32, effect: &ImageColor) -> Rgb {
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0.0..=255.0"
    )]
    let a = alpha.clamp(0.0, 255.0) as u8;
    let mut rgba = [color.red, color.green, color.blue, a];
    effect.apply(&mut rgba);
    let mix = |ch: u8, al: u8| -> u8 {
        if al == u8::MAX {
            return ch;
        }
        let full = u16::from(u8::MAX);
        let blended = (u16::from(ch) * u16::from(al) + full * (full - u16::from(al)) + 127) / full;
        u8::try_from(blended.min(full)).unwrap_or(u8::MAX)
    };
    Rgb {
        r: mix(rgba[0], rgba[3]),
        g: mix(rgba[1], rgba[3]),
        b: mix(rgba[2], rgba[3]),
    }
}

/// Converts a `f64` coordinate in display-list half-EMUs to [`Length`], saturating on overflow.
pub(crate) fn units_to_length(value: f64) -> Option<Length> {
    if !value.is_finite() {
        return None;
    }
    let rounded = value.round();
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "clamped within safe i64 bounds"
    )]
    let clamped = rounded.clamp(-(1_i64 << 50) as f64, (1_i64 << 50) as f64) as i64;
    Some(Length::from_units(clamped))
}

/// Shared PNG/JPEG data arc helper.
pub(crate) fn shared_bytes(data: &Arc<Vec<u8>>) -> Vec<u8> {
    data.as_ref().clone()
}

#[cfg(test)]
mod tests {
    use f_office_paint::{ImageColor, Item, Opacity, Rgb};
    use f_office_units::Length;

    use std::io::Write;

    use super::{
        Drawing, Frame, MAX_SVG_BYTES, PlayOptions, SvgError, TextAnchor, Warning, inspect, play,
    };

    /// `text` as one gzip member, as an SVGZ file holds it.
    fn gzip(text: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(text).unwrap();
        encoder.finish().unwrap()
    }

    /// The texts of `drawings`, in their order.
    fn texts(drawings: &[Drawing]) -> Vec<&str> {
        drawings
            .iter()
            .filter_map(|drawing| match drawing {
                Drawing::Text(text) => Some(text.spans[0].text.as_str()),
                _ => None,
            })
            .collect()
    }

    const SHAPE_AND_TEXT: &[u8] =
        br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50" width="100" height="50">
            <rect x="0" y="0" width="100" height="50" fill="#1A73E8"/>
            <text x="10" y="30" font-size="20" fill="#000000">Hi</text>
        </svg>"##;

    fn one_inch_frame() -> Frame {
        let inch = Length::from_units(914_400 * 2);
        Frame {
            x: Length::ZERO,
            y: Length::ZERO,
            width: inch,
            height: inch,
        }
    }

    #[test]
    fn inspects_and_plays_basic_vector_shapes() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="50">
            <rect x="0" y="0" width="100" height="100" fill="#1A73E8" stroke="#188038" stroke-width="4"/>
            <circle cx="50" cy="50" r="20" fill="#D93025"/>
        </svg>"##;
        let info = inspect(svg).unwrap();
        assert!((info.width_px - 100.0).abs() < 0.01);
        assert!((info.height_px - 50.0).abs() < 0.01);
        let drawings = play(svg, one_inch_frame(), &PlayOptions::new())
            .unwrap()
            .value;
        assert_eq!(drawings.len(), 3);
        assert!(matches!(drawings[0], Drawing::Item(Item::Path(_))));
    }

    #[test]
    fn rejects_filters_and_external_hrefs_safely() {
        let filtered = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <defs><filter id="b"><feGaussianBlur stdDeviation="3"/></filter></defs>
            <circle cx="50" cy="50" r="30" fill="#1A73E8" filter="url(#b)"/>
        </svg>"##;
        assert_eq!(
            play(filtered, one_inch_frame(), &PlayOptions::new()),
            Err(SvgError::Unsupported("filter"))
        );

        let external = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <image href="https://example.invalid/secret.png" width="50" height="50"/>
        </svg>"#;
        let drawings = play(external, one_inch_frame(), &PlayOptions::new())
            .unwrap()
            .value;
        assert_eq!(drawings, Vec::new());

        let too_big = vec![b' '; MAX_SVG_BYTES + 1];
        assert_eq!(inspect(&too_big), Err(SvgError::TooLarge));
    }

    #[test]
    fn lowers_linear_gradient_clip_and_text_with_grayscale_and_opacity() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" width="200" height="100">
            <defs>
                <linearGradient id="g" x1="0%" y1="0%" x2="100%" y2="0%">
                    <stop offset="0%" stop-color="#1A73E8"/>
                    <stop offset="100%" stop-color="#F9AB00"/>
                </linearGradient>
                <clipPath id="c"><circle cx="100" cy="50" r="40"/></clipPath>
            </defs>
            <rect x="0" y="0" width="200" height="100" fill="url(#g)" clip-path="url(#c)"/>
            <text x="20" y="60" font-family="Calibri" font-size="24" font-weight="bold" text-anchor="middle" fill="#1A73E8">Hi</text>
        </svg>"##;
        let opts = PlayOptions::new()
            .with_opacity(Opacity::clamped(50_000))
            .with_color(ImageColor::Gray709);
        let drawings = play(svg, one_inch_frame(), &opts).unwrap().value;
        let has_clip = drawings.iter().any(|d| matches!(d, Drawing::Clipped(_)));
        let text = drawings
            .iter()
            .find_map(|d| match d {
                Drawing::Text(t) => Some(t),
                _ => None,
            })
            .unwrap();
        let [span] = text.spans.as_slice() else {
            panic!("one span, got {:?}", text.spans);
        };
        assert_eq!(
            (
                has_clip,
                span.text.as_str(),
                span.families.as_slice(),
                span.bold,
                text.anchor,
                span.color.r == span.color.g && span.color.g == span.color.b,
                span.color != Rgb::BLACK,
            ),
            (
                true,
                "Hi",
                ["Calibri".to_owned()].as_slice(),
                true,
                TextAnchor::Middle,
                true,
                true
            )
        );
    }

    #[test]
    fn dashes_strokes_into_multiple_subpaths() {
        let dashed = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 20">
            <path d="M0,10 H100" fill="none" stroke="#D93025" stroke-width="4" stroke-dasharray="10,10"/>
        </svg>"##;
        let drawings = play(dashed, one_inch_frame(), &PlayOptions::new())
            .unwrap()
            .value;
        let move_count = match &drawings[0] {
            Drawing::Item(Item::Path(path)) => path
                .commands
                .iter()
                .filter(|c| matches!(c, f_office_paint::PathCommand::MoveTo(_)))
                .count(),
            _ => 0,
        };
        assert!(
            move_count >= 4,
            "expected multiple dashed subpaths, got {move_count}"
        );
    }

    #[test]
    fn rejects_unsupported_malformed_and_deeply_nested_svgs() {
        let radial = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <defs><radialGradient id="r"><stop offset="0%" stop-color="#fff"/><stop offset="100%" stop-color="#000"/></radialGradient></defs>
            <circle cx="50" cy="50" r="40" fill="url(#r)"/>
        </svg>"##;
        let masked = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <defs><mask id="m"><rect width="100" height="100" fill="#fff"/></mask></defs>
            <rect width="100" height="100" fill="#1A73E8" mask="url(#m)"/>
        </svg>"##;
        assert_eq!(
            (
                play(radial, one_inch_frame(), &PlayOptions::new()),
                play(masked, one_inch_frame(), &PlayOptions::new()),
                inspect(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><circle cx=\"50\""),
                inspect(b""),
            ),
            (
                Err(SvgError::Unsupported("radial gradient")),
                Err(SvgError::Unsupported("mask")),
                Err(SvgError::Parse),
                Err(SvgError::Parse),
            )
        );

        let deep = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">{0}<rect width="10" height="10" fill="#000"/>{1}</svg>"##,
            "<g>".repeat(80),
            "</g>".repeat(80)
        );
        assert!(matches!(
            play(deep.as_bytes(), one_inch_frame(), &PlayOptions::new()),
            Err(SvgError::Limit | SvgError::Parse)
        ));
    }

    #[test]
    fn lowers_embedded_png_data_uri() {
        // 1x1 opaque red PNG.
        let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADUlEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" width="10" height="10">
                <image href="data:image/png;base64,{png_b64}" width="10" height="10"/>
            </svg>"#
        );
        let drawings = play(svg.as_bytes(), one_inch_frame(), &PlayOptions::new())
            .unwrap()
            .value;
        assert_eq!(drawings.len(), 1);
        assert!(matches!(drawings[0], Drawing::Item(Item::Image(_))));
    }

    #[test]
    fn maps_diagonal_object_bounding_box_gradient_under_non_uniform_scale() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 50" width="200" height="50">
            <defs>
                <linearGradient id="g" x1="0%" y1="0%" x2="100%" y2="100%">
                    <stop offset="0%" stop-color="#000000"/>
                    <stop offset="100%" stop-color="#ffffff"/>
                </linearGradient>
            </defs>
            <rect x="0" y="0" width="200" height="50" fill="url(#g)"/>
        </svg>"##;
        let frame = Frame {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(200 * 10_000),
            height: Length::from_units(50 * 10_000),
        };
        let drawings = play(svg, frame, &PlayOptions::new()).unwrap().value;
        let Drawing::Item(Item::Gradient(grad)) = &drawings[0] else {
            panic!("expected gradient item");
        };
        // Under diag(200, 50), exact inverse-transpose axis satisfies end.y == 4 * end.x.
        assert_eq!(grad.start.x, Length::ZERO);
        assert_eq!(grad.start.y, Length::ZERO);
        assert!(grad.end.x.units() > 0);
        assert!(
            (grad.end.y.units() - 4 * grad.end.x.units()).abs() < 100,
            "expected end.y ~= 4 * end.x, got ({}, {})",
            grad.end.x.units(),
            grad.end.y.units()
        );

        // Internal alpha rejects when allow_opaque_blend is false.
        let translucent = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <rect width="100" height="100" fill="#1A73E8" fill-opacity="0.5"/>
        </svg>"##;
        assert_eq!(
            play(
                translucent,
                one_inch_frame(),
                &PlayOptions::new().with_allow_opaque_blend(false),
            ),
            Err(SvgError::Unsupported("alpha compositing"))
        );
    }

    #[test]
    fn an_svgz_file_draws_its_text_and_one_that_expands_past_the_limit_is_too_large() {
        let plain = play(SHAPE_AND_TEXT, one_inch_frame(), &PlayOptions::new()).unwrap();
        let svgz = play(&gzip(SHAPE_AND_TEXT), one_inch_frame(), &PlayOptions::new()).unwrap();
        assert_eq!(texts(&svgz.value), ["Hi"]);
        assert_eq!(svgz, plain);
        // A gzip file of two members holds the text of both.
        let (first, second) = SHAPE_AND_TEXT.split_at(40);
        let two_members = [gzip(first), gzip(second)].concat();
        assert_eq!(
            play(&two_members, one_inch_frame(), &PlayOptions::new()),
            Ok(plain)
        );

        let mut cut = gzip(SHAPE_AND_TEXT);
        cut.truncate(cut.len() / 2);
        let at_limit = gzip(&vec![b' '; MAX_SVG_BYTES]);
        let past_limit = gzip(&vec![b' '; MAX_SVG_BYTES + 1]);
        assert!(past_limit.len() < MAX_SVG_BYTES / 100);
        assert_eq!(
            (
                inspect(&at_limit),
                inspect(&past_limit),
                play(&past_limit, one_inch_frame(), &PlayOptions::new()),
                inspect(&gzip(b"\xff<svg/>")),
                inspect(&cut),
            ),
            (
                Err(SvgError::Parse),
                Err(SvgError::TooLarge),
                Err(SvgError::TooLarge),
                Err(SvgError::Parse),
                Err(SvgError::Parse),
            )
        );
    }

    #[test]
    fn a_doctype_without_an_internal_subset_is_taken_and_one_with_one_is_refused_in_both_parts() {
        let plain = play(SHAPE_AND_TEXT, one_inch_frame(), &PlayOptions::new()).unwrap();
        let body = String::from_utf8(SHAPE_AND_TEXT.to_vec()).unwrap();
        for prolog in [
            r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">"#,
            "<?xml version=\"1.0\"?>\n<!-- a comment -->\n<!DOCTYPE svg SYSTEM 'odd[name].dtd'>",
            "<!DOCTYPE svg>",
        ] {
            let svg = format!("{prolog}\n{body}");
            assert_eq!(
                play(svg.as_bytes(), one_inch_frame(), &PlayOptions::new()).as_ref(),
                Ok(&plain),
                "{prolog}"
            );
        }
        // An entity of the internal subset would name the text; the file is refused, its
        // drawing and its text alike.
        let with_entity = br##"<!DOCTYPE svg [ <!ENTITY word "Hi"> ]>
            <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50" width="100" height="50">
            <rect x="0" y="0" width="100" height="50" fill="#1A73E8"/>
            <text x="10" y="30" font-size="20">&word;</text>
        </svg>"##;
        let refused = SvgError::Unsupported("document type definition");
        assert_eq!(
            (
                inspect(with_entity),
                play(with_entity, one_inch_frame(), &PlayOptions::new()),
                play(&gzip(with_entity), one_inch_frame(), &PlayOptions::new()),
            ),
            (Err(refused), Err(refused), Err(refused))
        );
    }

    #[test]
    fn a_text_whose_place_is_not_a_finite_number_is_left_out_with_a_warning() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50" width="100" height="50">
            <rect x="0" y="0" width="100" height="50" fill="#1A73E8"/>
            <text x="10" y="30" font-size="20" transform="scale(1e400)">Far</text>
            <text x="10" y="30" font-size="20">Near</text>
        </svg>"##;
        let played = play(svg, one_inch_frame(), &PlayOptions::new()).unwrap();
        assert_eq!(texts(&played.value), ["Near"]);
        assert_eq!(played.warnings.count(&Warning::TextNotPlaced), 1);
        assert_eq!(played.warnings.len(), 1);
    }

    /// The chunks of `drawings`, also those in a clip, as (span texts, x, y) in units of a
    /// `viewBox` of 100 by 100 that fills [`one_inch_frame`].
    fn chunks(drawings: &[Drawing]) -> Vec<(Vec<&str>, i64, i64)> {
        let unit = one_inch_frame().width.units() / 100;
        drawings
            .iter()
            .flat_map(|drawing| match drawing {
                Drawing::Text(text) => vec![(
                    text.spans.iter().map(|span| span.text.as_str()).collect(),
                    text.x.units() / unit,
                    text.y.units() / unit,
                )],
                Drawing::Clipped(clipped) => chunks(&clipped.drawings),
                Drawing::Item(_) => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn a_nested_svg_places_scales_and_clips_its_text() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100">
            <svg x="10" y="40" width="50" height="20"><text x="2" y="12">Moved</text></svg>
            <svg x="0" y="60" width="50" height="20" viewBox="0 0 100 40"><text x="20" y="20">Scaled</text></svg>
            <svg y="80" overflow="visible" width="50" height="20"><text y="10">Shown</text></svg>
        </svg>"#;
        let drawings = play(svg, one_inch_frame(), &PlayOptions::new())
            .unwrap()
            .value;
        assert_eq!(
            chunks(&drawings),
            [
                (vec!["Moved"], 12, 52),
                (vec!["Scaled"], 10, 70),
                (vec!["Shown"], 0, 90),
            ]
        );
        let clipped = drawings
            .iter()
            .map(|drawing| matches!(drawing, Drawing::Clipped(_)))
            .collect::<Vec<_>>();
        assert_eq!(clipped, [true, true, false]);
    }

    #[test]
    fn a_span_without_a_place_follows_the_text_before_it() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100" font-family="A, 'B C'">
            <text x="10" y="20" font-family="inherit">Up <tspan dx="4" fill="#008932">9%</tspan><tspan x="50" y="30">Far </tspan></text>
        </svg>"##;
        let drawings = play(svg, one_inch_frame(), &PlayOptions::new())
            .unwrap()
            .value;
        assert_eq!(
            chunks(&drawings),
            [(vec!["Up ", "9%"], 10, 20), (vec!["Far"], 50, 30)]
        );
        let Drawing::Text(first) = &drawings[0] else {
            panic!("a text, got {:?}", drawings[0]);
        };
        let unit = one_inch_frame().width.units() / 100;
        assert_eq!(first.spans[1].dx.units() / unit, 4);
        assert_eq!(first.spans[1].families, ["A", "B C"]);
    }
}
