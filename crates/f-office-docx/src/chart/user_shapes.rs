//! The shapes over a chart (`c:userShapes`, ECMA-376 Part 1, 21.3). A chart part can name a
//! drawing part whose anchors place shapes over the chart: shapes with text, connectors,
//! pictures and groups. Each shape lies in the box that its anchor gives by shares of the
//! chart's frame, whatever box its own `a:xfrm` gives, and the shapes lie over the whole chart
//! in the order of the part.

use f_office_drawingml::shape::{ShapeLook, text_rect};
use f_office_drawingml::theme::ShapeTheme;
use f_office_units::scale::TENTHS;
use f_office_units::{Edges, Length};
use f_office_xml::enumeration::{Values, another, own};
use f_office_xml::{Document, NodeId};

use super::Decimal;
use crate::floating::{BoxText, Floating, TextAnchor, body_insets, unbroken};
use crate::ns::{A, C, CDR, R};
use crate::params::{CHART_SHAPE_FONT_SIZE, TEXT_BOX_INSETS};
use crate::picture::Picture;
use crate::reader::PartReader;
use crate::smartart::{Base, Parts, text_blocks};

/// The relationship ID of the drawing part of the shapes over a chart (`r:id` of
/// `c:userShapes`), when the chart part whose root is `space` names one.
pub(crate) fn drawing_id(doc: &Document, space: NodeId) -> Option<&str> {
    let shapes = doc.child(space, C, "userShapes")?;
    doc.attribute(shapes, Some(R), "id")
}

/// The shapes of the drawing part whose root is `root` over a chart whose frame is `frame`
/// wide and high, each with its offset from the frame's top left corner, in the order of the
/// part. An anchor whose box does not read places nothing.
pub(crate) fn read(
    reader: &mut PartReader,
    root: NodeId,
    frame: (Length, Length),
    theme: &ShapeTheme,
) -> Parts {
    let doc = reader.doc;
    let mut parts = Vec::new();
    for anchor in doc.child_elements(root) {
        let Some(place) = anchor_box(reader, anchor, frame) else {
            continue;
        };
        for object in doc.child_elements(anchor) {
            read_object(reader, object, place, theme, &mut parts);
        }
    }
    parts
}

/// The box that an anchor gives its shape in a frame of `width` by `height`: from the corner
/// `cdr:from` to the corner `cdr:to` (`cdr:relSizeAnchor`), or from `cdr:from` with the size of
/// `cdr:ext` (`cdr:absSizeAnchor`). Each corner is a pair of shares of the frame's width and
/// height.
fn anchor_box(
    reader: &mut PartReader,
    anchor: NodeId,
    (width, height): (Length, Length),
) -> Option<Edges<Length>> {
    let doc = reader.doc;
    let corner = |name: &str| {
        let marker = doc.child(anchor, CDR, name)?;
        let share = |axis: &str| {
            let node = doc.child(marker, CDR, axis)?;
            Decimal::parse(&doc.text_content(node))
        };
        Some((
            share_of(share("x")?, width)?,
            share_of(share("y")?, height)?,
        ))
    };
    let (left, top) = corner("from")?;
    if doc.is(anchor, CDR, "relSizeAnchor") {
        let (right, bottom) = corner("to")?;
        Some(Edges {
            left: left.min(right),
            top: top.min(bottom),
            right: left.max(right),
            bottom: top.max(bottom),
        })
    } else if doc.is(anchor, CDR, "absSizeAnchor") {
        let ext = doc.child(anchor, CDR, "ext")?;
        Edges::placed(
            left,
            top,
            reader.emu_length(ext, "cx")?,
            reader.emu_length(ext, "cy")?,
        )
    } else {
        None
    }
}

/// `share` of `whole`, to the nearest unit, or `None` beyond the range of a length.
fn share_of(share: Decimal, whole: Length) -> Option<Length> {
    let power = i128::from(TENTHS).checked_pow(share.exponent.unsigned_abs());
    if share.exponent >= 0 {
        ratio(whole, (i128::from(share.digits).checked_mul(power?)?, 1))
    } else {
        // A power beyond the range of `i128` leaves less than a unit.
        power.map_or(Some(Length::ZERO), |power| {
            ratio(whole, (i128::from(share.digits), power))
        })
    }
}

/// `length` × `times` / `over`, to the nearest unit, or `None` when `over` is 0 or the result
/// lies beyond the range of a length.
fn ratio(length: Length, (times, over): (i128, i128)) -> Option<Length> {
    if over == 0 {
        return None;
    }
    let product = i128::from(length.units()).checked_mul(times)?;
    let rounded = product.abs().checked_add(over.abs() / 2)? / over.abs();
    i64::try_from(rounded * product.signum() * over.signum())
        .ok()
        .map(Length::from_units)
}

/// Reads the shape `object` of a drawing part, a shape (`cdr:sp`), a connector (`cdr:cxnSp`),
/// a picture (`cdr:pic`) or a group (`cdr:grpSp`), in the box `place` of the frame.
fn read_object(
    reader: &mut PartReader,
    object: NodeId,
    place: Edges<Length>,
    theme: &ShapeTheme,
    parts: &mut Parts,
) {
    let doc = reader.doc;
    if doc.is(object, CDR, "sp") {
        shape(reader, object, place, theme, parts);
    } else if doc.is(object, CDR, "cxnSp") {
        let look = ShapeLook::read(
            doc,
            (
                doc.child(object, CDR, "spPr"),
                doc.child(object, CDR, "style"),
            ),
            reader.drawing_warnings(),
        );
        parts.push((
            place.left,
            place.top,
            Floating {
                width: place.width(),
                height: place.height(),
                look: Some(look),
                ..Floating::in_part(reader.part())
            },
        ));
    } else if doc.is(object, CDR, "pic") {
        let size = (place.width(), place.height());
        let picture = doc
            .child(object, CDR, "blipFill")
            .and_then(|fill| Picture::from_fill(reader, fill, size));
        parts.push((
            place.left,
            place.top,
            Floating {
                width: size.0,
                height: size.1,
                picture,
                ..Floating::in_part(reader.part())
            },
        ));
    } else if doc.is(object, CDR, "grpSp") {
        group(reader, object, place, theme, parts);
    }
}

/// Reads a shape (`cdr:sp`) in the box `place`: its look, and then its text, as DrawingML text
/// in a box of its own with the shape's place and size. Text that does not wrap runs on in one
/// line, past the shape's box when it is longer, so its box is as wide as the line and the
/// shape keeps its own.
fn shape(
    reader: &mut PartReader,
    sp: NodeId,
    place: Edges<Length>,
    theme: &ShapeTheme,
    parts: &mut Parts,
) {
    let doc = reader.doc;
    let props = doc.child(sp, CDR, "spPr");
    let style = doc.child(sp, CDR, "style");
    let (width, height) = (place.width(), place.height());
    let picture = props
        .and_then(|p| doc.child(p, A, "blipFill"))
        .and_then(|fill| Picture::from_fill(reader, fill, (width, height)));
    parts.push((
        place.left,
        place.top,
        Floating {
            width,
            height,
            look: Some(ShapeLook::read(
                doc,
                (props, style),
                reader.drawing_warnings(),
            )),
            picture,
            ..Floating::in_part(reader.part())
        },
    ));
    let Some(text) = doc.child(sp, CDR, "txBody") else {
        return;
    };
    // A run that sets no size takes its level's, else the size of text over a chart.
    let base = Base::of_style(reader, (style, text), theme, CHART_SHAPE_FONT_SIZE);
    let body = doc.child(text, A, "bodyPr");
    let blocks = text_blocks(reader, text, &base, theme);
    parts.push((
        place.left,
        place.top,
        Floating {
            width,
            height,
            blocks,
            insets: body_insets(reader, body, TEXT_BOX_INSETS),
            anchor: TextAnchor::of(body.and_then(|b| doc.attribute(b, None, "anchor"))),
            fits_width: unbroken(reader, body),
            lines_inside: body
                .and_then(|b| reader.enumeration_in(b, (None, "vertOverflow"), VERTICAL_OVERFLOW))
                == Some(Overflow::Clipped),
            preset_rect: props.and_then(|p| text_rect(doc, p)),
            box_text: BoxText::SmartArt,
            ..Floating::in_part(reader.part())
        },
    ));
}

/// Whether the text of a body shows past the top and the bottom of its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Overflow {
    /// The lines past the box show.
    Shown,
    /// Only the lines inside the box show.
    Clipped,
}

/// `ST_TextVertOverflowType` (`vertOverflow` of `a:bodyPr`, ECMA-376 Part 1, 21.1.2.1.1): an
/// ellipsis (`ellipsis`) is drawn as `clip` is, without the ellipsis, with a warning.
const VERTICAL_OVERFLOW: &Values<Overflow> = &Values::new(&[
    own("overflow", Overflow::Shown),
    own("clip", Overflow::Clipped),
    another("ellipsis", Overflow::Clipped),
]);

/// Reads a group (`cdr:grpSp`) in the box `place`: each shape of the group in the box that its
/// own `a:xfrm` gives in the group's child box (`a:chOff` and `a:chExt`), mapped onto `place`.
fn group(
    reader: &mut PartReader,
    grp: NodeId,
    place: Edges<Length>,
    theme: &ShapeTheme,
    parts: &mut Parts,
) {
    let doc = reader.doc;
    let Some(xfrm) = doc
        .child(grp, CDR, "grpSpPr")
        .and_then(|props| doc.child(props, A, "xfrm"))
    else {
        return;
    };
    // A group without a child box keeps its own box as one.
    let Some(child) = xfrm_box(reader, xfrm, ("chOff", "chExt"))
        .or_else(|| xfrm_box(reader, xfrm, ("off", "ext")))
    else {
        return;
    };
    for object in doc.child_elements(grp) {
        let own = ["spPr", "grpSpPr"]
            .into_iter()
            .find_map(|name| doc.child(object, CDR, name))
            .and_then(|props| doc.child(props, A, "xfrm"))
            .and_then(|xfrm| xfrm_box(reader, xfrm, ("off", "ext")));
        if let Some(mapped) = own.and_then(|own| mapped(own, child, place)) {
            read_object(reader, object, mapped, theme, parts);
        }
    }
}

/// The box of the corner `off` and the size `ext` of an `a:xfrm`, such as `a:off` and `a:ext`,
/// or `None` when a length is missing or does not read.
fn xfrm_box(
    reader: &mut PartReader,
    xfrm: NodeId,
    (off, ext): (&str, &str),
) -> Option<Edges<Length>> {
    let doc = reader.doc;
    let off = doc.child(xfrm, A, off)?;
    let ext = doc.child(xfrm, A, ext)?;
    Edges::placed(
        reader.emu_length(off, "x")?,
        reader.emu_length(off, "y")?,
        reader.emu_length(ext, "cx")?,
        reader.emu_length(ext, "cy")?,
    )
}

/// The box `own`, in the units of the child box `child`, mapped onto the box `place`: scaled by
/// the ratio of their sizes, each way, from their top left corners. A child box of no width or
/// height maps without scaling that way.
fn mapped(own: Edges<Length>, child: Edges<Length>, place: Edges<Length>) -> Option<Edges<Length>> {
    let scale = |length: Length, of: Length, onto: Length| {
        if of == Length::ZERO {
            Some(length)
        } else {
            ratio(length, (i128::from(onto.units()), i128::from(of.units())))
        }
    };
    let across = (child.width(), place.width());
    let down = (child.height(), place.height());
    Edges::placed(
        place
            .left
            .checked_add(scale(own.left - child.left, across.0, across.1)?)?,
        place
            .top
            .checked_add(scale(own.top - child.top, down.0, down.1)?)?,
        scale(own.width(), across.0, across.1)?,
        scale(own.height(), down.0, down.1)?,
    )
}

#[cfg(test)]
mod tests;
