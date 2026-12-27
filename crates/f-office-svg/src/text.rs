//! Lightweight `<text>` / `<tspan>` extractor for SVGs parsed without `fontdb`.
//!
//! Walks the XML document from which `usvg` built the tree, so that the text and the drawing
//! of a picture follow one parse and one set of limits (enforcing [`MAX_SVG_DEPTH`] and
//! [`MAX_SVG_NODES`] on the walk), resolves inherited SVG text styling and transforms relative
//! to the root `viewBox`, and emits [`Drawing::Text`] items for the format crate to shape with
//! its own font database. A text that cannot be placed on the page gives a [`Warning`].

use f_office_paint::{FillRule, GroupClip, PathCommand};
use usvg::roxmltree::{Document, Node};
use usvg::{Color, Tree};

use crate::lower::Affine;
use crate::{
    Clipped, Drawing, Frame, MAX_SVG_DEPTH, MAX_SVG_NODES, PlayOptions, SvgError, SvgSpan, SvgText,
    TextAnchor, Warning, Warnings, resolve_rgb, units_to_length,
};

/// The family of a text without `font-family`.
const DEFAULT_FAMILY: &str = "Times New Roman";

#[derive(Clone, Debug)]
struct TextStyle {
    families: Vec<String>,
    font_size: f64,
    bold: bool,
    italic: bool,
    fill: Option<Color>,
    opacity: f32,
    anchor: TextAnchor,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            families: vec![DEFAULT_FAMILY.to_owned()],
            font_size: 16.0,
            bold: false,
            italic: false,
            fill: Some(Color::black()),
            opacity: 1.0,
            anchor: TextAnchor::Start,
        }
    }
}

/// The text runs read so far, with the warnings of the texts that are not drawn.
struct Texts<'w> {
    drawings: Vec<Drawing>,
    warnings: &'w mut Warnings,
}

/// The text runs of the SVG document `xml`, from which `usvg` built `tree` (whose root element
/// is therefore `svg`), mapped into `frame`, with a warning in `warnings` for each text that is
/// not drawn.
pub(crate) fn extract_texts(
    xml: &Document<'_>,
    tree: &Tree,
    frame: Frame,
    options: &PlayOptions,
    warnings: &mut Warnings,
) -> Result<Vec<Drawing>, SvgError> {
    let has_element = |name: &str| {
        xml.descendants()
            .any(|node| node.is_element() && node.tag_name().name() == name)
    };
    if !has_element("text") {
        return Ok(Vec::new());
    }
    if !options.allow_opaque_blend && (has_element("style") || has_element("textPath")) {
        return Err(SvgError::Unsupported("styled svg text"));
    }
    let root = xml.root_element();
    let page_ts = Affine::svg_to_page(tree.size(), frame, options);
    let size = tree.size();
    let vb_ts = viewbox_transform(root, (f64::from(size.width()), f64::from(size.height())));
    let base_ts = page_ts.concat(vb_ts);
    let mut base_style = TextStyle {
        opacity: crate::opacity_f32(options.opacity),
        ..TextStyle::default()
    };
    apply_style_attrs(root, &mut base_style);
    let mut out = Texts {
        drawings: Vec::new(),
        warnings,
    };
    let mut visited = 0_usize;
    walk_element(
        root,
        base_ts,
        &base_style,
        options,
        0,
        &mut visited,
        &mut out,
    )?;
    Ok(out.drawings)
}

fn walk_element(
    node: Node<'_, '_>,
    parent_ts: Affine,
    parent_style: &TextStyle,
    options: &PlayOptions,
    depth: u32,
    visited: &mut usize,
    out: &mut Texts<'_>,
) -> Result<(), SvgError> {
    if depth > MAX_SVG_DEPTH {
        return Err(SvgError::Limit);
    }
    *visited = visited.saturating_add(1);
    if *visited > MAX_SVG_NODES {
        return Err(SvgError::Limit);
    }
    for child in node.children().filter(Node::is_element) {
        let tag = child.tag_name().name();
        if matches!(
            tag,
            "defs" | "clipPath" | "mask" | "filter" | "pattern" | "symbol" | "style" | "metadata"
        ) {
            continue;
        }
        if child.attribute("display") == Some("none")
            || child.attribute("visibility") == Some("hidden")
        {
            continue;
        }
        let mut style = parent_style.clone();
        apply_style_attrs(child, &mut style);
        let ts = match child.attribute("transform").and_then(parse_transform) {
            Some(local) => parent_ts.concat(local),
            None => parent_ts,
        };
        if tag == "svg" {
            walk_nested_svg(child, ts, &style, options, depth, visited, out)?;
        } else if tag == "text" {
            if !options.allow_opaque_blend && has_unsupported_text_features(child) {
                return Err(SvgError::Unsupported("styled svg text"));
            }
            emit_text_element(child, ts, &style, options, out);
        } else {
            walk_element(child, ts, &style, options, depth + 1, visited, out)?;
        }
    }
    Ok(())
}

/// Walks a nested `svg` element, whose viewport starts at its own `x` and `y`, scales its
/// `viewBox` and clips what it holds unless its `overflow` shows it.
fn walk_nested_svg(
    node: Node<'_, '_>,
    ts: Affine,
    style: &TextStyle,
    options: &PlayOptions,
    depth: u32,
    visited: &mut usize,
    out: &mut Texts<'_>,
) -> Result<(), SvgError> {
    let place = Affine {
        dx: parse_coord(node.attribute("x")).unwrap_or(0.0),
        dy: parse_coord(node.attribute("y")).unwrap_or(0.0),
        ..IDENTITY
    };
    let viewport_ts = ts.concat(place);
    // A percentage or a missing side takes the parent's viewport, which this walk does not
    // follow: such a viewport neither scales nor clips.
    let size = parse_coord(node.attribute("width"))
        .zip(parse_coord(node.attribute("height")))
        .filter(|(width, height)| *width > 0.0 && *height > 0.0);
    let inner_ts = match size {
        Some(size) => viewport_ts.concat(viewbox_transform(node, size)),
        None => viewport_ts,
    };
    let mut inner = Texts {
        drawings: Vec::new(),
        warnings: &mut *out.warnings,
    };
    walk_element(
        node,
        inner_ts,
        style,
        options,
        depth + 1,
        visited,
        &mut inner,
    )?;
    let drawings = inner.drawings;
    if drawings.is_empty() {
        return Ok(());
    }
    let shown = matches!(node.attribute("overflow"), Some("visible" | "auto"));
    let clip = size
        .filter(|_| !shown)
        .and_then(|size| viewport_clip(viewport_ts, size));
    match clip {
        Some(clip) => out
            .drawings
            .push(Drawing::Clipped(Clipped { clip, drawings })),
        None => out.drawings.extend(drawings),
    }
    Ok(())
}

/// The clip of a viewport of `size` whose corner is the origin of `ts`.
fn viewport_clip(ts: Affine, (width, height): (f64, f64)) -> Option<GroupClip> {
    Some(GroupClip {
        commands: vec![
            PathCommand::MoveTo(ts.apply_point(0.0, 0.0)?),
            PathCommand::LineTo(ts.apply_point(width, 0.0)?),
            PathCommand::LineTo(ts.apply_point(width, height)?),
            PathCommand::LineTo(ts.apply_point(0.0, height)?),
            PathCommand::Close,
        ],
        fill_rule: FillRule::NonZero,
    })
}

fn has_unsupported_text_features(elem: Node<'_, '_>) -> bool {
    const UNSUPPORTED_ATTRS: &[&str] = &[
        "class",
        "rotate",
        "textLength",
        "letter-spacing",
        "clip-path",
        "stroke",
    ];
    let has_bad = |node: Node<'_, '_>| {
        UNSUPPORTED_ATTRS
            .iter()
            .any(|attr| node.attribute(*attr).is_some())
            || node
                .attribute("opacity")
                .or_else(|| node.attribute("fill-opacity"))
                .and_then(|v| v.trim().parse::<f32>().ok())
                .is_some_and(|v| v < 1.0)
    };
    has_bad(elem) || elem.descendants().filter(Node::is_element).any(has_bad)
}

/// The chunks of one `text` element as they are read. White space collapses across the spans, as
/// `xml:space="default"` asks, and the last chunk loses the blank at its end.
struct ChunkReader<'o> {
    ts: Affine,
    options: &'o PlayOptions,
    chunks: Vec<SvgText>,
    /// Whether the text so far ends in a blank, or has not begun.
    after_blank: bool,
    /// Whether a span could not be placed on the page.
    lost: bool,
}

impl ChunkReader<'_> {
    /// Starts a chunk at `(x, y)`.
    fn start(&mut self, (x, y): (f64, f64), anchor: TextAnchor) {
        let Some(origin) = self.ts.apply_point(x, y) else {
            self.lost = true;
            return;
        };
        self.chunks.push(SvgText {
            spans: Vec::new(),
            x: origin.x,
            y: origin.y,
            anchor,
            turn: self.options.turn,
        });
    }

    /// Adds `raw` to the last chunk in `style`, moved by `(dx, dy)`.
    fn push(&mut self, raw: &str, style: &TextStyle, (dx, dy): (f64, f64)) {
        let mut text = String::with_capacity(raw.len());
        for ch in raw.chars() {
            if !ch.is_ascii_whitespace() {
                text.push(ch);
            } else if !self.after_blank {
                text.push(' ');
            }
            self.after_blank = ch.is_ascii_whitespace();
        }
        let Some(fill) = style.fill.filter(|_| style.opacity > 0.0) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let Some(chunk) = self.chunks.last_mut() else {
            return;
        };
        let scale = self.ts.vertical_scale();
        let placed = units_to_length(style.font_size * scale)
            .zip(units_to_length(dx * self.ts.horizontal_scale()))
            .zip(units_to_length(dy * scale));
        let Some(((size, dx), dy)) = placed else {
            self.lost = true;
            return;
        };
        if size <= f_office_units::Length::ZERO {
            return;
        }
        chunk.spans.push(SvgSpan {
            text,
            families: style.families.clone(),
            size,
            bold: style.bold,
            italic: style.italic,
            color: resolve_rgb(fill, style.opacity, &self.options.color),
            dx,
            dy,
        });
    }

    /// Draws the chunks that hold text.
    fn finish(self, out: &mut Texts<'_>) {
        if self.lost {
            out.warnings.push(Warning::TextNotPlaced);
        }
        for mut chunk in self.chunks {
            if let Some(last) = chunk.spans.last_mut() {
                last.text.truncate(last.text.trim_end_matches(' ').len());
            }
            chunk.spans.retain(|span| !span.text.is_empty());
            if !chunk.spans.is_empty() {
                out.drawings.push(Drawing::Text(chunk));
            }
        }
    }
}

fn emit_text_element(
    elem: Node<'_, '_>,
    ts: Affine,
    style: &TextStyle,
    options: &PlayOptions,
    out: &mut Texts<'_>,
) {
    let mut chunks = ChunkReader {
        ts,
        options,
        chunks: Vec::new(),
        after_blank: true,
        lost: false,
    };
    let base = (
        parse_coord(elem.attribute("x")).unwrap_or(0.0),
        parse_coord(elem.attribute("y")).unwrap_or(0.0),
    );
    chunks.start(base, style.anchor);
    let mut moved = shift(elem);
    for child in elem.children() {
        if child.is_text() {
            chunks.push(child.text().unwrap_or(""), style, moved);
            moved = (0.0, 0.0);
        } else if child.is_element() && child.tag_name().name() == "tspan" {
            let mut span_style = style.clone();
            apply_style_attrs(child, &mut span_style);
            let (x, y) = (
                parse_coord(child.attribute("x")),
                parse_coord(child.attribute("y")),
            );
            if x.is_some() || y.is_some() {
                // A side that the span does not give stays the element's: where the text before
                // it ends is known only after shaping.
                chunks.start(
                    (x.unwrap_or(base.0), y.unwrap_or(base.1)),
                    span_style.anchor,
                );
                chunks.after_blank = true;
            }
            let own = shift(child);
            chunks.push(
                &collect_text(child),
                &span_style,
                (moved.0 + own.0, moved.1 + own.1),
            );
            moved = (0.0, 0.0);
        }
    }
    chunks.finish(out);
}

/// The `dx` and `dy` of a text element.
fn shift(node: Node<'_, '_>) -> (f64, f64) {
    let side = |name| parse_coord(node.attribute(name)).unwrap_or(0.0);
    (side("dx"), side("dy"))
}

fn collect_text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|text| text.text())
        .collect()
}

const IDENTITY: Affine = Affine {
    xx: 1.0,
    yx: 0.0,
    xy: 0.0,
    yy: 1.0,
    dx: 0.0,
    dy: 0.0,
};

/// The transform of the `viewBox` of `root` into its viewport of `(sw, sh)`.
fn viewbox_transform(root: Node<'_, '_>, (sw, sh): (f64, f64)) -> Affine {
    let Some(vb) = root.attribute("viewBox") else {
        return IDENTITY;
    };
    let nums: Vec<f64> = vb
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f64>().ok())
        .collect();
    let [vx, vy, vw, vh] = nums.as_slice() else {
        return IDENTITY;
    };
    if *vw <= 0.0 || *vh <= 0.0 {
        return IDENTITY;
    }
    let par = root.attribute("preserveAspectRatio").unwrap_or("xMidYMid");
    if par.trim().starts_with("none") {
        let sx = sw / *vw;
        let sy = sh / *vh;
        return Affine {
            xx: sx,
            yx: 0.0,
            xy: 0.0,
            yy: sy,
            dx: -*vx * sx,
            dy: -*vy * sy,
        };
    }
    let scale = (sw / *vw).min(sh / *vh);
    let dx = (sw - *vw * scale) * 0.5 - *vx * scale;
    let dy = (sh - *vh * scale) * 0.5 - *vy * scale;
    Affine {
        xx: scale,
        yx: 0.0,
        xy: 0.0,
        yy: scale,
        dx,
        dy,
    }
}

fn apply_style_attrs(node: Node<'_, '_>, style: &mut TextStyle) {
    if let Some(inline) = node.attribute("style") {
        for decl in inline.split(';') {
            if let Some((k, v)) = decl.split_once(':') {
                apply_one_attr(k.trim(), v.trim(), style);
            }
        }
    }
    for key in [
        "font-family",
        "font-size",
        "font-weight",
        "font-style",
        "fill",
        "fill-opacity",
        "opacity",
        "text-anchor",
    ] {
        if let Some(val) = node.attribute(key) {
            apply_one_attr(key, val.trim(), style);
        }
    }
}

/// Whether the CSS `font-weight` `value` asks for a bold face: `bold`, `bolder`, or a weight of
/// 600 or more.
#[must_use]
pub fn bold_weight(value: &str) -> bool {
    matches!(value, "bold" | "bolder") || value.parse::<u32>().is_ok_and(|weight| weight >= 600)
}

/// Whether the CSS `font-style` `value` asks for an italic face: `italic` or `oblique`.
#[must_use]
pub fn italic_style(value: &str) -> bool {
    matches!(value, "italic" | "oblique")
}

fn apply_one_attr(key: &str, val: &str, style: &mut TextStyle) {
    match key {
        "font-family" => set_font_families(val, &mut style.families),
        "font-size" => {
            if let Some(px) = parse_font_size(val) {
                style.font_size = px;
            }
        }
        "font-weight" => style.bold = bold_weight(val),
        "font-style" => style.italic = italic_style(val),
        "fill" => {
            style.fill = if val == "none" {
                None
            } else {
                parse_color(val).or(style.fill)
            }
        }
        "opacity" | "fill-opacity" => {
            if let Ok(op) = val.parse::<f32>() {
                style.opacity *= op.clamp(0.0, 1.0);
            }
        }
        "text-anchor" => style.anchor = parse_anchor(val),
        _ => {}
    }
}

/// Takes the families of the CSS list `val`. A list that is a keyword of every CSS property
/// names no family: `inherit` and `unset` keep the parent's families.
fn set_font_families(val: &str, families: &mut Vec<String>) {
    match val {
        "inherit" | "unset" => return,
        "initial" => {
            *families = vec![DEFAULT_FAMILY.to_owned()];
            return;
        }
        _ => {}
    }
    let named: Vec<String> = val
        .split(',')
        .map(|family| family.trim().trim_matches(['\'', '"']))
        .filter(|family| !family.is_empty())
        .map(str::to_owned)
        .collect();
    if !named.is_empty() {
        *families = named;
    }
}

fn parse_anchor(val: &str) -> TextAnchor {
    match val {
        "middle" => TextAnchor::Middle,
        "end" => TextAnchor::End,
        _ => TextAnchor::Start,
    }
}

fn parse_coord(raw: Option<&str>) -> Option<f64> {
    let first = raw?
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .next()?;
    parse_font_size(first)
}

fn parse_font_size(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if let Some(n) = s.strip_suffix("px") {
        n.trim().parse::<f64>().ok()
    } else if let Some(n) = s.strip_suffix("pt") {
        n.trim().parse::<f64>().ok().map(|v| v * (96.0 / 72.0))
    } else {
        s.parse::<f64>().ok()
    }
}

fn parse_color(val: &str) -> Option<Color> {
    const NAMED: &[(&str, [u8; 3])] = &[
        ("black", [0, 0, 0]),
        ("white", [255, 255, 255]),
        ("red", [255, 0, 0]),
        ("green", [0, 128, 0]),
        ("blue", [0, 0, 255]),
        ("gray", [128, 128, 128]),
        ("grey", [128, 128, 128]),
    ];
    let s = val.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    NAMED
        .iter()
        .find(|(name, _)| s.eq_ignore_ascii_case(name))
        .map(|(_, [r, g, b])| Color::new_rgb(*r, *g, *b))
}

fn parse_hex_color(hex: &str) -> Option<Color> {
    let pair = |range: std::ops::Range<usize>| u8::from_str_radix(hex.get(range)?, 16).ok();
    match hex.len() {
        6 => Some(Color::new_rgb(pair(0..2)?, pair(2..4)?, pair(4..6)?)),
        3 => Some(Color::new_rgb(
            pair(0..1)? * 17,
            pair(1..2)? * 17,
            pair(2..3)? * 17,
        )),
        _ => None,
    }
}

fn parse_transform(raw: &str) -> Option<Affine> {
    let mut acc = IDENTITY;
    let mut rest = raw.trim();
    let mut any = false;
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let close = rest.find(')')?;
        if close <= open {
            return None;
        }
        let name = rest.get(..open)?.trim();
        let args: Vec<f64> = rest
            .get(open + 1..close)?
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f64>().ok())
            .collect();
        let step = match (name, args.as_slice()) {
            ("translate", [tx]) => Affine {
                xx: 1.0,
                yx: 0.0,
                xy: 0.0,
                yy: 1.0,
                dx: *tx,
                dy: 0.0,
            },
            ("translate", [tx, ty]) => Affine {
                xx: 1.0,
                yx: 0.0,
                xy: 0.0,
                yy: 1.0,
                dx: *tx,
                dy: *ty,
            },
            ("scale", [s]) => Affine {
                xx: *s,
                yx: 0.0,
                xy: 0.0,
                yy: *s,
                dx: 0.0,
                dy: 0.0,
            },
            ("scale", [sx, sy]) => Affine {
                xx: *sx,
                yx: 0.0,
                xy: 0.0,
                yy: *sy,
                dx: 0.0,
                dy: 0.0,
            },
            ("rotate", [deg]) => {
                let rad = deg.to_radians();
                let (sin, cos) = rad.sin_cos();
                Affine {
                    xx: cos,
                    yx: sin,
                    xy: -sin,
                    yy: cos,
                    dx: 0.0,
                    dy: 0.0,
                }
            }
            ("matrix", [xx, yx, xy, yy, dx, dy]) => Affine {
                xx: *xx,
                yx: *yx,
                xy: *xy,
                yy: *yy,
                dx: *dx,
                dy: *dy,
            },
            _ => return None,
        };
        acc = acc.concat(step);
        any = true;
        rest = rest
            .get(close + 1..)?
            .trim_start_matches([',', ' ', '\t', '\n', '\r']);
    }
    any.then_some(acc)
}
