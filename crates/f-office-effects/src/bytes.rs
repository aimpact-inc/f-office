//! The bytes of a picture: a mark, the picture's size, the kind of its scene and the scene's
//! values, every number little-endian. A pie's values are its thickness and margin, its tilt
//! and angle of view, and each slice. A shadow's values are its blur, its color and its
//! opacity, and each outline: its rule and its pieces, each a kind and its places. A column
//! chart's values are its view, its lengths, each gridline and each column, a column's last its
//! shape: a box, a cylinder, or a cone or a pyramid with its apex' height. A stencil's values
//! are its color and one bit for each pixel, row by row from the top left, eight to a byte from
//! the highest bit, the last byte filled with clear bits. A picture of given pixels' values are
//! four bytes for each pixel, its red, green, blue and alpha, row by row from the top left.

use crate::{
    Angle, ColoredLayer, Column, ColumnChart, ColumnShape, FillRule, Gradient, GradientKind,
    GradientStop, InnerShadow, MaskFormat, MaskSource, Outline, Picture, PictureMask, Pie,
    PixelLength, Pixels, Place, Reflection, ReflectionContent, Scene, SceneKind, Segment, Shadow,
    Share, Slice, SliceGradient, SoftEdge, SoftEdgeBorder, Stencil, SurfaceReflection, WallLine,
};

/// The first bytes of a picture.
const MARK: &[u8; 5] = b"FEFP2";

/// The kind of a pie's scene.
const PIE: u8 = 1;

/// The kind of a shadow's scene.
const SHADOW: u8 = 2;

/// The kind of a soft-edge picture's scene.
const SOFT_EDGE: u8 = 3;

/// The kind of a gradient fill's scene.
const GRADIENT: u8 = 4;

/// The kind of a reflection's scene.
const REFLECTION: u8 = 5;
/// The kind of a surface reflection's scene.
const SURFACE_REFLECTION: u8 = 6;
/// The kind of a column chart's scene.
const COLUMNS: u8 = 7;
/// The shapes of a column chart's columns.
const SHAPE_BOX: u8 = 0;
const SHAPE_CYLINDER: u8 = 1;
const SHAPE_CONE: u8 = 2;
const SHAPE_PYRAMID: u8 = 3;
/// The kind of a stencil's scene.
const STENCIL: u8 = 8;
/// The kind of an inner shadow's scene.
const INNER_SHADOW: u8 = 9;
/// The kind of the scene of a picture of given pixels.
const PIXELS: u8 = 10;
/// Maximum serialized outlines in an inner shadow scene.
const MAX_INNER_SHADOW_OUTLINES: u32 = 4_096;
/// The kind of a picture content inside a surface reflection.
const CONTENT_PICTURE: u8 = 0;
/// The kind of colored vector layers inside a surface reflection.
const CONTENT_LAYERS: u8 = 1;

/// Gradient kind tags.
const GRADIENT_LINEAR: u8 = 1;
const GRADIENT_RADIAL: u8 = 2;
const GRADIENT_RECT: u8 = 3;
const GRADIENT_SHAPE: u8 = 4;

/// Maximum serialized stops in a gradient scene.
const MAX_GRADIENT_STOPS: u32 = 4_096;

/// The kinds of a shadow outline's rules.
const RULES: [(u8, FillRule); 2] = [(0, FillRule::NonZero), (1, FillRule::EvenOdd)];

/// The kinds of a shadow's optional picture mask.
const MASK_NONE: u8 = 0;
const MASK_OPAQUE: u8 = 1;
const MASK_IMAGE: u8 = 2;

/// The kinds of a picture mask's raster file format.
const MASK_FORMATS: [(u8, MaskFormat); 5] = [
    (1, MaskFormat::Png),
    (2, MaskFormat::Jpeg),
    (3, MaskFormat::Gif),
    (4, MaskFormat::Bmp),
    (5, MaskFormat::Tiff),
];

/// The kinds of the pieces of an outline.
const MOVE_TO: u8 = 1;
const LINE_TO: u8 = 2;
const CUBIC_TO: u8 = 3;
const CLOSE: u8 = 4;
const QUAD_TO: u8 = 5;

/// Reads `(width, height, kind)` from the 14-byte `FEFP2` header without decoding the scene body.
pub(crate) fn read_header(data: &[u8]) -> Option<(u32, u32, SceneKind)> {
    if data.get(..5)? != MARK {
        return None;
    }
    let width = u32::from_le_bytes(data.get(5..9)?.try_into().ok()?);
    let height = u32::from_le_bytes(data.get(9..13)?.try_into().ok()?);
    let kind = match *data.get(13)? {
        PIE => SceneKind::Pie,
        SHADOW => SceneKind::Shadow,
        SOFT_EDGE => SceneKind::SoftEdge,
        GRADIENT => SceneKind::Gradient,
        REFLECTION => SceneKind::Reflection,
        SURFACE_REFLECTION => SceneKind::SurfaceReflection,
        COLUMNS => SceneKind::Columns,
        STENCIL => SceneKind::Stencil,
        INNER_SHADOW => SceneKind::InnerShadow,
        PIXELS => SceneKind::Pixels,
        _ => return None,
    };
    Some((width, height, kind))
}

/// The bytes of `picture`.
pub(crate) fn write(picture: &Picture) -> Vec<u8> {
    let mut out = MARK.to_vec();
    for value in [picture.width, picture.height] {
        out.extend(value.to_le_bytes());
    }
    match &picture.scene {
        Scene::Pie(pie) => write_pie(pie, &mut out),
        Scene::Shadow(shadow) => write_shadow(shadow, &mut out),
        Scene::InnerShadow(inner) => write_inner_shadow(inner, &mut out),
        Scene::SoftEdge(soft_edge) => write_soft_edge(soft_edge, &mut out),
        Scene::Gradient(gradient) => write_gradient(gradient, &mut out),
        Scene::Reflection(reflection) => write_reflection(reflection, &mut out),
        Scene::SurfaceReflection(sr) => write_surface_reflection(sr, &mut out),
        Scene::Columns(chart) => write_columns(chart, &mut out),
        Scene::Stencil(stencil) => write_stencil(stencil, &mut out),
        Scene::Pixels(given) => {
            out.push(PIXELS);
            out.extend(given.rgba.iter().flatten());
        }
    }
    out
}

/// The kind and the values of the stencil `stencil`, added to `out`.
fn write_stencil(stencil: &Stencil, out: &mut Vec<u8>) {
    out.push(STENCIL);
    out.extend(stencil.color);
    for byte in stencil.inked.chunks(8) {
        out.push(
            byte.iter()
                .enumerate()
                .fold(0, |bits, (at, &inked)| bits | (u8::from(inked) << (7 - at))),
        );
    }
}

/// Appends one wall surface (`fill` and optional `(width, color)` `border`) to `out`.
fn write_wall(wall: crate::WallSurface, out: &mut Vec<u8>) {
    let flags = u8::from(wall.fill.is_some()) | (u8::from(wall.border.is_some()) << 1);
    out.push(flags);
    if let Some(fill) = wall.fill {
        out.extend(fill);
    }
    if let Some((width, color)) = wall.border {
        out.extend(width.0.to_le_bytes());
        out.extend(color);
    }
}

/// The kind and the values of the column chart `chart`, added to `out`.
fn write_columns(chart: &ColumnChart, out: &mut Vec<u8>) {
    out.push(COLUMNS);
    for value in [chart.tilt.0, chart.turn.0] {
        out.extend(value.to_le_bytes());
    }
    for length in [
        chart.front_width,
        chart.front_height,
        chart.floor_depth,
        chart.margin,
        chart.room,
    ] {
        out.extend(length.0.to_le_bytes());
    }
    for wall in chart.walls {
        write_wall(wall, out);
    }
    write_wall_lines(&chart.gridlines, out);
    write_wall_lines(&chart.vertical_gridlines, out);
    out.extend(count(chart.columns.len()));
    for column in &chart.columns {
        for length in [
            column.left,
            column.right,
            column.bottom,
            column.height,
            column.front,
            column.back,
        ] {
            out.extend(length.0.to_le_bytes());
        }
        out.extend(column.fill);
        write_column_shape(column.shape, out);
    }
}

/// The shape `shape` of a column, added to `out`.
fn write_column_shape(shape: ColumnShape, out: &mut Vec<u8>) {
    match shape {
        ColumnShape::Box => out.push(SHAPE_BOX),
        ColumnShape::Cylinder => out.push(SHAPE_CYLINDER),
        ColumnShape::Cone { apex } => {
            out.push(SHAPE_CONE);
            out.extend(apex.0.to_le_bytes());
        }
        ColumnShape::Pyramid { apex } => {
            out.push(SHAPE_PYRAMID);
            out.extend(apex.0.to_le_bytes());
        }
    }
}

/// Appends a length-prefixed sequence of 3-D wall gridlines to `out`.
fn write_wall_lines(lines: &[WallLine], out: &mut Vec<u8>) {
    out.extend(count(lines.len()));
    for line in lines {
        out.extend(line.height.0.to_le_bytes());
        out.extend(line.width.0.to_le_bytes());
        out.extend(line.color);
    }
}

/// The count `count` as 4 bytes, the largest count where it does not fit.
fn count(count: usize) -> [u8; 4] {
    u32::try_from(count).unwrap_or(u32::MAX).to_le_bytes()
}

/// The kind and the values of `shadow`, added to `out`.
fn write_shadow(shadow: &Shadow, out: &mut Vec<u8>) {
    out.push(SHADOW);
    out.extend(shadow.blur.0.to_le_bytes());
    out.extend(shadow.dilate.0.to_le_bytes());
    out.extend(shadow.color);
    out.extend(shadow.opacity.0.to_le_bytes());
    out.extend(count(shadow.outlines.len()));
    for outline in &shadow.outlines {
        write_outline(outline, out);
    }
    write_mask(shadow.mask.as_ref(), out);
}

/// The kind and the values of `inner`, added to `out`.
fn write_inner_shadow(inner: &InnerShadow, out: &mut Vec<u8>) {
    out.push(INNER_SHADOW);
    out.extend(inner.blur.0.to_le_bytes());
    out.extend(inner.offset.x.0.to_le_bytes());
    out.extend(inner.offset.y.0.to_le_bytes());
    out.extend(inner.color);
    out.extend(inner.opacity.0.to_le_bytes());
    out.extend(count(inner.outlines.len()));
    for outline in &inner.outlines {
        write_outline(outline, out);
    }
}

/// One outline's rule, stroke width, and segments, added to `out`.
fn write_outline(outline: &Outline, out: &mut Vec<u8>) {
    let rule = RULES.iter().find(|(_, rule)| *rule == outline.rule);
    out.push(rule.map_or(0, |(kind, _)| *kind));
    out.extend(outline.stroke.0.to_le_bytes());
    out.extend(count(outline.segments.len()));
    for segment in &outline.segments {
        let (kind, places): (u8, &[Place]) = match segment {
            Segment::MoveTo(to) => (MOVE_TO, std::slice::from_ref(to)),
            Segment::LineTo(to) => (LINE_TO, std::slice::from_ref(to)),
            Segment::QuadTo(control, end) => (QUAD_TO, &[*control, *end]),
            Segment::CubicTo(first, second, end) => (CUBIC_TO, &[*first, *second, *end]),
            Segment::Close => (CLOSE, &[]),
        };
        out.push(kind);
        for place in places {
            out.extend(place.x.0.to_le_bytes());
            out.extend(place.y.0.to_le_bytes());
        }
    }
}

/// The optional picture mask of a shadow, added to `out`.
fn write_mask(mask: Option<&PictureMask>, out: &mut Vec<u8>) {
    let Some(mask) = mask else {
        out.push(MASK_NONE);
        return;
    };
    let tag = match &mask.source {
        MaskSource::Opaque => MASK_OPAQUE,
        MaskSource::Image { .. } => MASK_IMAGE,
    };
    out.push(tag);
    out.extend(mask.opacity.0.to_le_bytes());
    for place in [mask.origin, mask.across, mask.down] {
        out.extend(place.x.0.to_le_bytes());
        out.extend(place.y.0.to_le_bytes());
    }
    for share in mask.clip {
        out.extend(share.0.to_le_bytes());
    }
    if let MaskSource::Image { format, data } = &mask.source {
        let code = MASK_FORMATS
            .iter()
            .find(|(_, kind)| kind == format)
            .map_or(1, |(code, _)| *code);
        out.push(code);
        out.extend(count(data.len()));
        out.extend(data);
    }
}

/// The kind and the values of `pie`, added to `out`.
fn write_pie(pie: &Pie, out: &mut Vec<u8>) {
    out.push(PIE);
    for value in [pie.thickness.0, pie.margin.0] {
        out.extend(value.to_le_bytes());
    }
    for value in [pie.tilt.0, pie.angle_of_view.0] {
        out.extend(value.to_le_bytes());
    }
    out.extend(
        u32::try_from(pie.slices.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    for slice in &pie.slices {
        out.extend(slice.start.0.to_le_bytes());
        out.extend(slice.swing.0.to_le_bytes());
        out.extend(slice.color);
        out.extend(slice.explosion.to_le_bytes());
        match slice.outline {
            Some((width, color)) => {
                out.push(1);
                out.extend(width.0.to_le_bytes());
                out.extend(color);
            }
            None => out.push(0),
        }
        match &slice.gradient {
            Some(grad) => {
                out.push(1);
                for v in [grad.start[0], grad.start[1], grad.end[0], grad.end[1]] {
                    out.extend(v.to_le_bytes());
                }
                write_gradient_stops(&grad.stops, out);
            }
            None => out.push(0),
        }
    }
}

/// Appends a length-prefixed list of [`GradientStop`]s to `out`.
fn write_gradient_stops(stops: &[GradientStop], out: &mut Vec<u8>) {
    out.extend(count(stops.len()));
    for stop in stops {
        out.extend(stop.place.to_le_bytes());
        out.extend(stop.rgba);
    }
}

/// The kind and the values of `soft_edge`, added to `out`.
fn write_soft_edge(soft_edge: &SoftEdge, out: &mut Vec<u8>) {
    out.push(SOFT_EDGE);
    let code = MASK_FORMATS
        .iter()
        .find(|(_, kind)| *kind == soft_edge.format)
        .map_or(1, |(code, _)| *code);
    out.push(code);
    for side in soft_edge.crop {
        out.extend(side.to_le_bytes());
    }
    match soft_edge.border {
        Some(border) => {
            out.push(1);
            out.extend(border.width.0.to_le_bytes());
            out.extend(border.color);
        }
        None => out.push(0),
    }
    match &soft_edge.clip {
        Some(clip) => {
            out.push(1);
            write_outline(clip, out);
        }
        None => out.push(0),
    }
    out.extend(soft_edge.erode.0.to_le_bytes());
    out.extend(soft_edge.blur.0.to_le_bytes());
    out.extend(count(soft_edge.data.len()));
    out.extend(&soft_edge.data);
}

/// The kind and the values of `gradient`, added to `out`.
fn write_gradient(gradient: &Gradient, out: &mut Vec<u8>) {
    out.push(GRADIENT);
    write_outline(&gradient.outline, out);
    match gradient.kind {
        GradientKind::Linear { start, end } => {
            out.push(GRADIENT_LINEAR);
            for place in [start, end] {
                out.extend(place.x.0.to_le_bytes());
                out.extend(place.y.0.to_le_bytes());
            }
        }
        GradientKind::Radial { center, rx, ry } => {
            out.push(GRADIENT_RADIAL);
            out.extend(center.x.0.to_le_bytes());
            out.extend(center.y.0.to_le_bytes());
            out.extend(rx.0.to_le_bytes());
            out.extend(ry.0.to_le_bytes());
        }
        GradientKind::Rect {
            center,
            left,
            top,
            right,
            bottom,
        } => {
            out.push(GRADIENT_RECT);
            out.extend(center.x.0.to_le_bytes());
            out.extend(center.y.0.to_le_bytes());
            for side in [left, top, right, bottom] {
                out.extend(side.0.to_le_bytes());
            }
        }
        GradientKind::Shape { center } => {
            out.push(GRADIENT_SHAPE);
            out.extend(center.x.0.to_le_bytes());
            out.extend(center.y.0.to_le_bytes());
        }
    }
    write_gradient_stops(&gradient.stops, out);
}

/// The kind and the values of `reflection`, added to `out`.
fn write_reflection(reflection: &Reflection, out: &mut Vec<u8>) {
    out.push(REFLECTION);
    out.extend(reflection.blur.0.to_le_bytes());
    out.extend(reflection.clip_y.0.to_le_bytes());
    out.extend(reflection.fade_start_y.0.to_le_bytes());
    out.extend(reflection.fade_end_y.0.to_le_bytes());
    out.extend(reflection.start_opacity.0.to_le_bytes());
    out.extend(reflection.end_opacity.0.to_le_bytes());
    out.extend(reflection.color);
    out.extend(count(reflection.outlines.len()));
    for outline in &reflection.outlines {
        write_outline(outline, out);
    }
}

/// The kind and the values of `sr`, added to `out`.
fn write_surface_reflection(sr: &SurfaceReflection, out: &mut Vec<u8>) {
    out.push(SURFACE_REFLECTION);
    out.extend(sr.blur.0.to_le_bytes());
    out.extend(sr.fade_start_y.0.to_le_bytes());
    out.extend(sr.fade_end_y.0.to_le_bytes());
    out.extend(sr.start_opacity.0.to_le_bytes());
    out.extend(sr.end_opacity.0.to_le_bytes());
    match &sr.content {
        ReflectionContent::Picture {
            format,
            data,
            crop,
            border,
            clip,
            pad_x,
            pad_y,
            content_width,
            content_height,
        } => {
            out.push(CONTENT_PICTURE);
            let code = MASK_FORMATS
                .iter()
                .find(|(_, kind)| *kind == *format)
                .map_or(1, |(code, _)| *code);
            out.push(code);
            for edge in crop {
                out.extend(edge.to_le_bytes());
            }
            out.extend(pad_x.0.to_le_bytes());
            out.extend(pad_y.0.to_le_bytes());
            out.extend(content_width.0.to_le_bytes());
            out.extend(content_height.0.to_le_bytes());
            match border {
                Some(b) => {
                    out.push(1);
                    out.extend(b.width.0.to_le_bytes());
                    out.extend(b.color);
                }
                None => out.push(0),
            }
            match clip {
                Some(outline) => {
                    out.push(1);
                    write_outline(outline, out);
                }
                None => out.push(0),
            }
            out.extend(count(data.len()));
            out.extend(data);
        }
        ReflectionContent::Layers(layers) => {
            out.push(CONTENT_LAYERS);
            out.extend(count(layers.len()));
            for layer in layers {
                out.extend(layer.color);
                out.extend(layer.opacity.0.to_le_bytes());
                write_outline(&layer.outline, out);
            }
        }
    }
}

/// The picture of `data`, or `None` when the bytes are not one.
pub(crate) fn read(data: &[u8]) -> Option<Picture> {
    let mut input = Input(data.strip_prefix(MARK)?);
    let [width, height] = [(); 2].map(|()| input.u32());
    let (width, height) = (width?, height?);
    let scene = read_scene(&mut input, (width, height))?;
    input.0.is_empty().then_some(Picture {
        width,
        height,
        scene,
    })
}

/// The scene of a picture of `width` × `height` pixels from `input`, or `None` when its kind is
/// unknown or its values are not whole.
fn read_scene(input: &mut Input, size: (u32, u32)) -> Option<Scene> {
    let scene = match input.take::<1>()? {
        [PIE] => Scene::Pie(read_pie(input)?),
        [SHADOW] => Scene::Shadow(read_shadow(input)?),
        [INNER_SHADOW] => Scene::InnerShadow(read_inner_shadow(input)?),
        [SOFT_EDGE] => Scene::SoftEdge(read_soft_edge(input)?),
        [GRADIENT] => Scene::Gradient(read_gradient(input)?),
        [REFLECTION] => Scene::Reflection(read_reflection(input)?),
        [SURFACE_REFLECTION] => Scene::SurfaceReflection(read_surface_reflection(input)?),
        [COLUMNS] => Scene::Columns(read_columns(input)?),
        [STENCIL] => Scene::Stencil(read_stencil(input, size)?),
        [PIXELS] => Scene::Pixels(read_pixels(input, size)?),
        _ => return None,
    };
    Some(scene)
}

/// The values of a stencil of `width` × `height` pixels from `input`, or `None` when `input`
/// holds fewer bytes than the pixels need.
fn read_stencil(input: &mut Input, (width, height): (u32, u32)) -> Option<Stencil> {
    let color = input.take::<3>()?;
    let count = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
    let bytes = input.slice(count.div_ceil(8))?;
    let inked = (0..count)
        .map(|at| {
            bytes
                .get(at / 8)
                .is_some_and(|byte| byte & (0x80 >> (at % 8)) != 0)
        })
        .collect();
    Some(Stencil { color, inked })
}

/// The pixels of a picture of `width` × `height` pixels from `input`, four bytes each, or
/// `None` when `input` holds fewer bytes than the pixels need.
fn read_pixels(input: &mut Input, (width, height): (u32, u32)) -> Option<Pixels> {
    let count = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
    let bytes = input.slice(count.checked_mul(4)?)?;
    let rgba = bytes.as_chunks::<4>().0.to_vec();
    Some(Pixels { rgba })
}

/// The values of a pie from `input`.
fn read_pie(input: &mut Input) -> Option<Pie> {
    let [thickness, margin] = [(); 2].map(|()| input.u32());
    let [tilt, angle_of_view] = [(); 2].map(|()| input.i64());
    let count = input.u32()?;
    let mut slices = Vec::new();
    for _ in 0..count {
        slices.push(read_slice(input)?);
    }
    Some(Pie {
        tilt: Angle(tilt?),
        angle_of_view: Angle(angle_of_view?),
        thickness: Share(thickness?),
        margin: Share(margin?),
        slices,
    })
}

/// Reads one 3-D pie [`Slice`] from `input`.
fn read_slice(input: &mut Input) -> Option<Slice> {
    let start = Angle(input.i64()?);
    let swing = Angle(input.i64()?);
    let color = input.take::<3>()?;
    let explosion = input.u32()?;
    let outline = match input.take::<1>()? {
        [0] => None,
        [1] => Some((PixelLength(input.i64()?), input.take::<3>()?)),
        _ => return None,
    };
    let gradient = read_optional_part(input, read_slice_gradient).ok()?;
    Some(Slice {
        start,
        swing,
        color,
        explosion,
        outline,
        gradient,
    })
}

/// Reads a [`SliceGradient`] payload from `input` after its `1` tag.
fn read_slice_gradient(input: &mut Input) -> Option<SliceGradient> {
    let start = [input.i32()?, input.i32()?];
    let end = [input.i32()?, input.i32()?];
    let stops = read_gradient_stops(input)?;
    Some(SliceGradient::new(start, end, stops))
}

/// Reads a bounded list of [`GradientStop`]s from `input`.
fn read_gradient_stops(input: &mut Input) -> Option<Vec<GradientStop>> {
    let stop_count = input.u32()?;
    if stop_count > MAX_GRADIENT_STOPS {
        return None;
    }
    (0..stop_count)
        .map(|_| {
            Some(GradientStop {
                place: input.u32()?,
                rgba: input.take::<4>()?,
            })
        })
        .collect()
}

/// Reads one wall surface from `input`.
fn read_wall(input: &mut Input) -> Option<crate::WallSurface> {
    let flags = input.take::<1>()?[0];
    if flags & !0b11 != 0 {
        return None;
    }
    let fill = if flags & 1 != 0 {
        Some(input.take::<3>()?)
    } else {
        None
    };
    let border = if flags & 2 != 0 {
        Some((PixelLength(input.i64()?), input.take::<3>()?))
    } else {
        None
    };
    Some(crate::WallSurface::new(fill, border))
}

/// The values of a column chart from `input`.
fn read_columns(input: &mut Input) -> Option<ColumnChart> {
    let tilt = Angle(input.i64()?);
    let turn = Angle(input.i64()?);
    let [front_width, front_height, floor_depth, margin, room] =
        [(); 5].map(|()| input.i64().map(PixelLength));
    let mut chart = ColumnChart::new(
        (tilt, turn),
        (front_width?, front_height?),
        floor_depth?,
        (margin?, room?),
    );
    chart.walls = [read_wall(input)?, read_wall(input)?, read_wall(input)?];
    chart.gridlines = read_wall_lines(input)?;
    chart.vertical_gridlines = read_wall_lines(input)?;
    chart.columns = (0..input.u32()?)
        .map(|_| {
            let [left, right, bottom, height, front, back] =
                [(); 6].map(|()| input.i64().map(PixelLength));
            let fill = input.take::<3>()?;
            let shape = read_column_shape(input)?;
            Some(
                Column::new((left?, right?), height?, (front?, back?), fill)
                    .with_bottom(bottom?)
                    .with_shape(shape),
            )
        })
        .collect::<Option<_>>()?;
    Some(chart)
}

/// The shape of a column from `input`.
fn read_column_shape(input: &mut Input) -> Option<ColumnShape> {
    Some(match input.take::<1>()? {
        [SHAPE_BOX] => ColumnShape::Box,
        [SHAPE_CYLINDER] => ColumnShape::Cylinder,
        [SHAPE_CONE] => ColumnShape::Cone {
            apex: PixelLength(input.i64()?),
        },
        [SHAPE_PYRAMID] => ColumnShape::Pyramid {
            apex: PixelLength(input.i64()?),
        },
        _ => return None,
    })
}

/// Reads a length-prefixed sequence of 3-D wall gridlines from `input`.
fn read_wall_lines(input: &mut Input) -> Option<Vec<WallLine>> {
    (0..input.u32()?)
        .map(|_| {
            Some(WallLine::new(
                PixelLength(input.i64()?),
                PixelLength(input.i64()?),
                input.take::<3>()?,
            ))
        })
        .collect()
}

/// The values of a reflection from `input`.
fn read_reflection(input: &mut Input) -> Option<Reflection> {
    let blur = PixelLength(input.i64()?);
    let clip_y = PixelLength(input.i64()?);
    let fade_start_y = PixelLength(input.i64()?);
    let fade_end_y = PixelLength(input.i64()?);
    let start_opacity = Share(input.u32()?);
    let end_opacity = Share(input.u32()?);
    let color = input.take::<3>()?;
    let outlines = (0..input.u32()?)
        .map(|_| read_outline(input))
        .collect::<Option<Vec<_>>>()?;
    Some(Reflection {
        outlines,
        blur,
        clip_y,
        fade_start_y,
        fade_end_y,
        start_opacity,
        end_opacity,
        color,
    })
}

/// The values of a surface reflection from `input`.
fn read_surface_reflection(input: &mut Input) -> Option<SurfaceReflection> {
    let blur = PixelLength(input.i64()?);
    let fade_start_y = PixelLength(input.i64()?);
    let fade_end_y = PixelLength(input.i64()?);
    let start_opacity = Share(input.u32()?);
    let end_opacity = Share(input.u32()?);
    let content = match input.take::<1>()? {
        [CONTENT_PICTURE] => read_reflection_picture(input)?,
        [CONTENT_LAYERS] => {
            let layers = (0..input.u32()?)
                .map(|_| {
                    let color = input.take::<3>()?;
                    let opacity = Share(input.u32()?);
                    let outline = read_outline(input)?;
                    Some(ColoredLayer {
                        outline,
                        color,
                        opacity,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            ReflectionContent::Layers(layers)
        }
        _ => return None,
    };
    Some(SurfaceReflection {
        content,
        blur,
        fade_start_y,
        fade_end_y,
        start_opacity,
        end_opacity,
    })
}

/// Reads a 4-element `i32` crop array and 4 `PixelLength` box values from `input`.
fn read_reflection_box(input: &mut Input) -> Option<([i32; 4], [PixelLength; 4])> {
    let crop = [input.i32()?, input.i32()?, input.i32()?, input.i32()?];
    let box_px = [
        PixelLength(input.i64()?),
        PixelLength(input.i64()?),
        PixelLength(input.i64()?),
        PixelLength(input.i64()?),
    ];
    Some((crop, box_px))
}

/// Reads an optional [`SoftEdgeBorder`] flag + payload from `input`.
fn read_optional_border(input: &mut Input) -> Result<Option<SoftEdgeBorder>, ()> {
    match input.take::<1>().ok_or(())? {
        [0] => Ok(None),
        [1] => Ok(Some(SoftEdgeBorder {
            width: PixelLength(input.i64().ok_or(())?),
            color: input.take::<3>().ok_or(())?,
        })),
        _ => Err(()),
    }
}

/// Reads an optional [`Outline`] flag + payload from `input`.
fn read_optional_outline(input: &mut Input) -> Result<Option<Outline>, ()> {
    match input.take::<1>().ok_or(())? {
        [0] => Ok(None),
        [1] => Ok(Some(read_outline(input).ok_or(())?)),
        _ => Err(()),
    }
}

/// Reads the picture payload of a surface reflection from `input`.
fn read_reflection_picture(input: &mut Input) -> Option<ReflectionContent> {
    let [code] = input.take::<1>()?;
    let format = MASK_FORMATS.iter().find(|(kind, _)| *kind == code)?.1;
    let (crop, [pad_x, pad_y, content_width, content_height]) = read_reflection_box(input)?;
    let border = read_optional_border(input).ok()?;
    let clip = read_optional_outline(input).ok()?;
    let len = usize::try_from(input.u32()?).ok()?;
    let data = input.slice(len)?.to_vec();
    Some(ReflectionContent::Picture {
        format,
        data,
        crop,
        border,
        clip,
        pad_x,
        pad_y,
        content_width,
        content_height,
    })
}

/// The values of a shadow from `input`.
fn read_shadow(input: &mut Input) -> Option<Shadow> {
    let blur = PixelLength(input.i64()?);
    let dilate = PixelLength(input.i64()?);
    let color = input.take::<3>()?;
    let opacity = Share(input.u32()?);
    let outlines = (0..input.u32()?)
        .map(|_| read_outline(input))
        .collect::<Option<Vec<_>>>()?;
    let mask = match input.take::<1>()? {
        [MASK_NONE] => None,
        [tag] => Some(read_mask(input, tag)?),
    };
    Some(Shadow {
        outlines,
        mask,
        blur,
        dilate,
        color,
        opacity,
    })
}

/// The values of an inner shadow from `input`.
fn read_inner_shadow(input: &mut Input) -> Option<InnerShadow> {
    let blur = PixelLength(input.i64()?);
    let offset = read_place(input)?;
    let color = input.take::<3>()?;
    let opacity = Share(input.u32()?);
    let outline_count = input.u32()?;
    if outline_count > MAX_INNER_SHADOW_OUTLINES {
        return None;
    }
    let outlines = (0..outline_count)
        .map(|_| read_outline(input))
        .collect::<Option<Vec<_>>>()?;
    Some(InnerShadow {
        outlines,
        offset,
        blur,
        color,
        opacity,
    })
}

/// A picture mask from `input` whose leading tag `tag` was already read.
fn read_mask(input: &mut Input, tag: u8) -> Option<PictureMask> {
    let opacity = Share(input.u32()?);
    let origin = read_place(input)?;
    let across = read_place(input)?;
    let down = read_place(input)?;
    let clip = [
        Share(input.u32()?),
        Share(input.u32()?),
        Share(input.u32()?),
        Share(input.u32()?),
    ];
    let source = match tag {
        MASK_OPAQUE => MaskSource::Opaque,
        MASK_IMAGE => read_mask_image(input)?,
        _ => return None,
    };
    Some(PictureMask {
        source,
        opacity,
        origin,
        across,
        down,
        clip,
    })
}

/// The format and encoded bytes of a [`MaskSource::Image`] from `input`.
fn read_mask_image(input: &mut Input) -> Option<MaskSource> {
    let [code] = input.take::<1>()?;
    let format = MASK_FORMATS.iter().find(|(kind, _)| *kind == code)?.1;
    let len = usize::try_from(input.u32()?).ok()?;
    let data = input.slice(len)?.to_vec();
    Some(MaskSource::Image { format, data })
}

/// An outline from `input`: its rule, its stroke width, then its pieces.
fn read_outline(input: &mut Input) -> Option<Outline> {
    let [kind] = input.take::<1>()?;
    let rule = RULES.iter().find(|(code, _)| *code == kind)?.1;
    let stroke = PixelLength(input.i64()?);
    let segments = (0..input.u32()?)
        .map(|_| read_segment(input))
        .collect::<Option<Vec<_>>>()?;
    Some(Outline {
        segments,
        rule,
        stroke,
    })
}

/// A piece of a contour from `input`: its kind, then its places.
fn read_segment(input: &mut Input) -> Option<Segment> {
    Some(match input.take::<1>()? {
        [MOVE_TO] => Segment::MoveTo(read_place(input)?),
        [LINE_TO] => Segment::LineTo(read_place(input)?),
        [QUAD_TO] => Segment::QuadTo(read_place(input)?, read_place(input)?),
        [CUBIC_TO] => Segment::CubicTo(read_place(input)?, read_place(input)?, read_place(input)?),
        [CLOSE] => Segment::Close,
        _ => return None,
    })
}

/// A place from `input`.
fn read_place(input: &mut Input) -> Option<Place> {
    Some(Place {
        x: PixelLength(input.i64()?),
        y: PixelLength(input.i64()?),
    })
}

/// The outside border of a soft-edged picture from `input` when its leading tag was `1`.
fn read_soft_edge_border(input: &mut Input) -> Option<SoftEdgeBorder> {
    Some(SoftEdgeBorder {
        width: PixelLength(input.i64()?),
        color: input.take::<3>()?,
    })
}

/// The values of a soft-edged picture from `input`.
fn read_soft_edge(input: &mut Input) -> Option<SoftEdge> {
    let [code] = input.take::<1>()?;
    let format = MASK_FORMATS.iter().find(|(kind, _)| *kind == code)?.1;
    let crop = [input.i32()?, input.i32()?, input.i32()?, input.i32()?];
    let border = read_optional_part(input, read_soft_edge_border).ok()?;
    let clip = read_optional_part(input, read_outline).ok()?;
    let erode = PixelLength(input.i64()?);
    let blur = PixelLength(input.i64()?);
    let len = usize::try_from(input.u32()?).ok()?;
    let data = input.slice(len)?.to_vec();
    Some(SoftEdge {
        format,
        data,
        crop,
        border,
        clip,
        erode,
        blur,
    })
}

/// The values of a gradient fill picture from `input`.
fn read_gradient(input: &mut Input) -> Option<Gradient> {
    let outline = read_outline(input)?;
    let kind = read_gradient_kind(input)?;
    let stops = read_gradient_stops(input)?;
    Some(Gradient {
        outline,
        kind,
        stops,
    })
}

/// The spatial mapping kind of a gradient fill picture from `input`.
fn read_gradient_kind(input: &mut Input) -> Option<GradientKind> {
    Some(match input.take::<1>()? {
        [GRADIENT_LINEAR] => GradientKind::Linear {
            start: read_place(input)?,
            end: read_place(input)?,
        },
        [GRADIENT_RADIAL] => GradientKind::Radial {
            center: read_place(input)?,
            rx: PixelLength(input.i64()?),
            ry: PixelLength(input.i64()?),
        },
        [GRADIENT_RECT] => GradientKind::Rect {
            center: read_place(input)?,
            left: PixelLength(input.i64()?),
            top: PixelLength(input.i64()?),
            right: PixelLength(input.i64()?),
            bottom: PixelLength(input.i64()?),
        },
        [GRADIENT_SHAPE] => GradientKind::Shape {
            center: read_place(input)?,
        },
        _ => return None,
    })
}

/// Reads a 1-byte presence tag (`0` for `None`, `1` followed by `read`) from `input`.
fn read_optional_part<T>(
    input: &mut Input,
    read: fn(&mut Input) -> Option<T>,
) -> Result<Option<T>, ()> {
    match input.take::<1>().ok_or(())? {
        [0] => Ok(None),
        [1] => Ok(Some(read(input).ok_or(())?)),
        _ => Err(()),
    }
}

/// The bytes not read yet.
struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.take().map(i32::from_le_bytes)
    }

    fn i64(&mut self) -> Option<i64> {
        self.take().map(i64::from_le_bytes)
    }

    fn slice(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(head)
    }
}
