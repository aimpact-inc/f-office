//! The byte form of the messages between a viewer and a raster worker that shares no memory with
//! it, such as a Web Worker. A request goes as one run of bytes. A response goes as one run of
//! bytes and the pixels of its drawing apart, so that the pixels go to the viewer as they are:
//! a Web Worker hands their buffer over without a copy.
//!
//! The viewer and the worker are one build, so the byte form has no versions. Numbers are little
//! endian; a list, a text or a file starts with its length as a 32-bit number; a value that can
//! be absent starts with a byte 0 when it is absent and 1 when it follows; and a value of one of
//! several kinds starts with the byte of its kind. A request carries no bytes of its page's
//! images, which it names apart ([`RasterRequest::images`]), so each image of its page reads
//! with no bytes, as the client made it.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use f_office_fonts::{FontError, FontId, OutlineError};
use f_office_paint::{
    Clip, ColorEffect, FillRule, Glyph, GlyphRun, GradientItem, GradientShape, GradientStop, Group,
    GroupClip, GroupPlaces, Image, ImageColor, ImageData, ImageFault, ImageFormat, ImageItem,
    InkConversion, Item, Join, Opacity, Orientation, Outline, Page, PathCommand, PathItem, Point,
    Rect, Rgb, TilingItem, Turn,
};
use f_office_units::Length;

use crate::{
    FontKey, FontUse, ImageUse, PixelOrder, PixelRegion, Pixmap, RasterError, RasterFailure,
    RasterRequest, RasterResponse, RasterTiming, RequestIdentity, Resource, ResourceDigest, Warned,
    Warning, Warnings,
};

/// The first byte of a request.
const REQUEST: u8 = 1;
/// The first byte of a response.
const RESPONSE: u8 = 2;

/// The most groups inside one another that a page in bytes holds, so that reading bytes that
/// are not a page made by a client cannot use up the reader's stack.
pub const MAX_GROUP_DEPTH: usize = 256;

/// The tables of a font file whose fault a font database names ([`FontError::BadTable`]), by
/// their place in this list in the byte form.
const TABLE_TAGS: [&str; 12] = [
    "head", "hhea", "hmtx", "maxp", "cmap", "name", "OS/2", "post", "glyf", "loca", "CFF ", "CFF2",
];

/// Why bytes do not read as a message of a raster worker, or a message has no byte form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WireError {
    /// The bytes end inside a value.
    Truncated,
    /// A value of `what` starts with a byte of a kind that it does not have.
    Kind {
        /// The kind of value.
        what: &'static str,
        /// The byte.
        kind: u8,
    },
    /// A value of `what` lies outside the values that it can take.
    Value(&'static str),
    /// Groups lie inside one another deeper than [`MAX_GROUP_DEPTH`].
    Depth,
    /// Bytes follow the end of the message.
    Trailing,
    /// A value of `what` has no byte form: a kind that its crate added after the byte form, or
    /// a list or a file longer than a 32-bit number counts.
    Unwritable(&'static str),
    /// The pixels do not hold four bytes for each pixel of the drawing, or a response with no
    /// drawing comes with pixels.
    Pixels,
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the bytes end inside a value"),
            Self::Kind { what, kind } => write!(f, "a {what} has no kind {kind}"),
            Self::Value(what) => write!(f, "a {what} lies outside its values"),
            Self::Depth => write!(f, "groups lie deeper than {MAX_GROUP_DEPTH} in one another"),
            Self::Trailing => f.write_str("bytes follow the end of the message"),
            Self::Unwritable(what) => write!(f, "a {what} has no byte form"),
            Self::Pixels => f.write_str("the pixels do not fill the drawing"),
        }
    }
}

impl std::error::Error for WireError {}

impl RasterRequest {
    /// The request in bytes, for a worker that shares no memory with the viewer
    /// ([`RasterRequest::from_bytes`]).
    ///
    /// # Errors
    ///
    /// [`WireError::Unwritable`] when a value of the request has no byte form.
    pub fn to_bytes(&self) -> Result<Vec<u8>, WireError> {
        let mut out = Writer(vec![REQUEST]);
        self.identity.put(&mut out)?;
        self.region.put(&mut out)?;
        self.order.put(&mut out)?;
        self.page.put(&mut out)?;
        self.fonts.put(&mut out)?;
        self.images.put(&mut out)?;
        self.font_files.put(&mut out)?;
        self.image_files.put(&mut out)?;
        Ok(out.0)
    }

    /// The request that [`RasterRequest::to_bytes`] wrote as `bytes`.
    ///
    /// # Errors
    ///
    /// A [`WireError`] says why `bytes` do not read as a request.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, WireError> {
        let mut input = Reader::message(bytes, REQUEST)?;
        let request = Self {
            identity: Wire::take(&mut input)?,
            region: Wire::take(&mut input)?,
            order: Wire::take(&mut input)?,
            page: Wire::take(&mut input)?,
            fonts: Wire::take(&mut input)?,
            images: Wire::take(&mut input)?,
            font_files: Wire::take(&mut input)?,
            image_files: Wire::take(&mut input)?,
        };
        input.end()?;
        Ok(request)
    }
}

impl RasterResponse {
    /// The response in bytes, without the pixels of its drawing, which go apart as they are
    /// ([`Pixmap::data`]).
    ///
    /// # Errors
    ///
    /// [`WireError::Unwritable`] when a value of the response has no byte form.
    pub fn to_bytes(&self) -> Result<Vec<u8>, WireError> {
        let mut out = Writer(vec![RESPONSE]);
        self.identity.put(&mut out)?;
        self.region.put(&mut out)?;
        put_drawing(&self.drawing, &mut out)?;
        self.timing.put(&mut out)?;
        self.evicted.put(&mut out)?;
        Ok(out.0)
    }

    /// The response that [`RasterResponse::to_bytes`] wrote as `bytes`, with `pixels`, the
    /// pixels of its drawing, which are empty for a response with no drawing.
    ///
    /// # Errors
    ///
    /// A [`WireError`] says why `bytes` do not read as a response, or why `pixels` are not the
    /// drawing's pixels.
    pub fn from_bytes(bytes: &[u8], pixels: Vec<u8>) -> Result<Self, WireError> {
        let mut input = Reader::message(bytes, RESPONSE)?;
        let identity = Wire::take(&mut input)?;
        let region = Wire::take(&mut input)?;
        let drawing = take_drawing(&mut input, pixels)?;
        let response = Self {
            identity,
            region,
            drawing,
            timing: Wire::take(&mut input)?,
            evicted: Wire::take(&mut input)?,
        };
        input.end()?;
        Ok(response)
    }
}

/// Writes the drawing of a response without its pixels: its order, size and warnings, or its
/// failure.
fn put_drawing(
    drawing: &Result<Warned<Pixmap>, RasterFailure>,
    out: &mut Writer,
) -> Result<(), WireError> {
    match drawing {
        Ok(drawn) => {
            out.byte(0);
            drawn.value.order().put(out)?;
            drawn.value.width().put(out)?;
            drawn.value.height().put(out)?;
            drawn.warnings.put(out)
        }
        Err(failure) => {
            out.byte(1);
            failure.put(out)
        }
    }
}

/// Reads the drawing of a response, whose pixels are `pixels`.
fn take_drawing(
    input: &mut Reader<'_>,
    pixels: Vec<u8>,
) -> Result<Result<Warned<Pixmap>, RasterFailure>, WireError> {
    match input.byte()? {
        0 => {
            let order = Wire::take(input)?;
            let width = Wire::take(input)?;
            let height = Wire::take(input)?;
            let pixmap =
                Pixmap::of_order(width, height, order, pixels).map_err(|_| WireError::Pixels)?;
            Ok(Ok(Warned::new(pixmap, Wire::take(input)?)))
        }
        1 if pixels.is_empty() => Ok(Err(Wire::take(input)?)),
        1 => Err(WireError::Pixels),
        kind => kind_error("drawing", kind),
    }
}

/// The bytes of a message being written.
struct Writer(Vec<u8>);

impl Writer {
    fn byte(&mut self, byte: u8) {
        self.0.push(byte);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    /// Writes the length of a list, a text or a file.
    fn length(&mut self, length: usize, what: &'static str) -> Result<(), WireError> {
        let length = u32::try_from(length).map_err(|_| WireError::Unwritable(what))?;
        self.bytes(&length.to_le_bytes());
        Ok(())
    }
}

/// The bytes of a message that are not read yet, and how deep in groups the reading is.
struct Reader<'a> {
    rest: &'a [u8],
    depth: usize,
}

impl<'a> Reader<'a> {
    /// A reader of `bytes`, after the first byte, which must be `first`.
    fn message(bytes: &'a [u8], first: u8) -> Result<Self, WireError> {
        let (&kind, rest) = bytes.split_first().ok_or(WireError::Truncated)?;
        if kind != first {
            return kind_error("message", kind);
        }
        Ok(Self { rest, depth: 0 })
    }

    /// Fails when bytes follow the message's end.
    fn end(&self) -> Result<(), WireError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(WireError::Trailing)
        }
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let (head, rest) = self
            .rest
            .split_first_chunk::<N>()
            .ok_or(WireError::Truncated)?;
        self.rest = rest;
        Ok(*head)
    }

    fn byte(&mut self) -> Result<u8, WireError> {
        let [byte] = self.array()?;
        Ok(byte)
    }

    /// The length of a list, a text or a file. Each value of a list takes a byte at least, so a
    /// length beyond the bytes left ends inside the list.
    fn length(&mut self) -> Result<usize, WireError> {
        let length =
            usize::try_from(u32::from_le_bytes(self.array()?)).map_err(|_| WireError::Truncated)?;
        if length > self.rest.len() {
            return Err(WireError::Truncated);
        }
        Ok(length)
    }

    /// The bytes of a text or a file.
    fn slice(&mut self) -> Result<&'a [u8], WireError> {
        let length = self.length()?;
        let (head, rest) = self
            .rest
            .split_at_checked(length)
            .ok_or(WireError::Truncated)?;
        self.rest = rest;
        Ok(head)
    }
}

/// The error of a value of `what` that starts with the byte `kind` of no kind of it.
const fn kind_error<T>(what: &'static str, kind: u8) -> Result<T, WireError> {
    Err(WireError::Kind { what, kind })
}

/// A value with a byte form.
trait Wire: Sized {
    fn put(&self, out: &mut Writer) -> Result<(), WireError>;
    fn take(input: &mut Reader<'_>) -> Result<Self, WireError>;
}

/// The byte form of numbers: their bytes, little endian.
macro_rules! numbers {
    ($($number:ty),*) => {$(
        impl Wire for $number {
            fn put(&self, out: &mut Writer) -> Result<(), WireError> {
                out.bytes(&self.to_le_bytes());
                Ok(())
            }

            fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
                Ok(Self::from_le_bytes(input.array()?))
            }
        }
    )*};
}

numbers!(u8, u32, u64, i32, i64);

impl Wire for bool {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        out.byte(u8::from(*self));
        Ok(())
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        match input.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            kind => kind_error("truth value", kind),
        }
    }
}

impl Wire for usize {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        u64::try_from(*self)
            .map_err(|_| WireError::Unwritable("count"))?
            .put(out)
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Self::try_from(u64::take(input)?).map_err(|_| WireError::Value("count"))
    }
}

impl Wire for Duration {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        u64::try_from(self.as_nanos())
            .map_err(|_| WireError::Unwritable("time"))?
            .put(out)
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self::from_nanos(u64::take(input)?))
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        out.length(self.len(), "list")?;
        self.iter().try_for_each(|value| value.put(out))
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let length = input.length()?;
        (0..length).map(|_| T::take(input)).collect()
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match self {
            None => {
                out.byte(0);
                Ok(())
            }
            Some(value) => {
                out.byte(1);
                value.put(out)
            }
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        match input.byte()? {
            0 => Ok(None),
            1 => T::take(input).map(Some),
            kind => kind_error("value that can be absent", kind),
        }
    }
}

impl Wire for String {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        out.length(self.len(), "text")?;
        out.bytes(self.as_bytes());
        Ok(())
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let bytes = input.slice()?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| WireError::Value("text"))
    }
}

/// The byte form of a closed set of values without fields: the place of each in `$values`.
macro_rules! kinds {
    ($kind:ty, $what:literal, [$($value:path),*]) => {
        impl Wire for $kind {
            fn put(&self, out: &mut Writer) -> Result<(), WireError> {
                let place = [$($value),*].iter().position(|value| value == self);
                let place = place.and_then(|place| u8::try_from(place).ok());
                out.byte(place.ok_or(WireError::Unwritable($what))?);
                Ok(())
            }

            fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
                let kind = input.byte()?;
                match [$($value),*].get(usize::from(kind)) {
                    Some(value) => Ok(*value),
                    None => kind_error($what, kind),
                }
            }
        }
    };
}

kinds!(Join, "line join", [Join::Round, Join::Miter]);
kinds!(
    FillRule,
    "fill rule",
    [FillRule::NonZero, FillRule::EvenOdd]
);
kinds!(
    Orientation,
    "orientation",
    [Orientation::Portrait, Orientation::Landscape]
);
kinds!(
    InkConversion,
    "ink conversion",
    [InkConversion::EmbeddedProfile, InkConversion::InkTable]
);
kinds!(
    PixelOrder,
    "pixel order",
    [PixelOrder::Rgba, PixelOrder::Bgra]
);
kinds!(
    ImageFormat,
    "image format",
    [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Gif,
        ImageFormat::Bmp,
        ImageFormat::Tiff,
        ImageFormat::Emf,
        ImageFormat::Wmf,
        ImageFormat::Svg,
        ImageFormat::EffectPicture,
        ImageFormat::Unknown
    ]
);
kinds!(
    ImageFault,
    "image fault",
    [ImageFault::Format, ImageFault::Data, ImageFault::Limit]
);
kinds!(
    OutlineError,
    "outline error",
    [
        OutlineError::UnknownFont,
        OutlineError::UnknownGlyph,
        OutlineError::NoOutlines,
        OutlineError::Unreadable
    ]
);

/// The byte form of a struct: its fields in order.
macro_rules! fields {
    ($struct:ident { $($field:ident),* }) => {
        impl Wire for $struct {
            fn put(&self, out: &mut Writer) -> Result<(), WireError> {
                let $struct { $($field),* } = self;
                $($field.put(out)?;)*
                Ok(())
            }

            fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
                Ok($struct { $($field: Wire::take(input)?),* })
            }
        }
    };
}

fields!(Rgb { r, g, b });
fields!(Point { x, y });
fields!(Turn { xx, yx, xy, yy });
fields!(Clip {
    x,
    y,
    width,
    height
});
fields!(Outline { width, color, join });
fields!(Glyph {
    id,
    x,
    y,
    text_start,
    text_end
});
fields!(GlyphRun {
    font,
    size,
    color,
    text,
    glyphs,
    outline,
    filled,
    effect,
    turn
});
fields!(Rect {
    x,
    y,
    width,
    height,
    color
});
fields!(PathItem {
    commands,
    color,
    fill_rule
});
fields!(ImageItem {
    x,
    y,
    width,
    height,
    clip,
    turn,
    image
});
fields!(GroupClip {
    commands,
    fill_rule
});
fields!(PixelRegion {
    x,
    y,
    width,
    height
});
fields!(RequestIdentity {
    doc_gen,
    request_id,
    page_index,
    page_version,
    dpi
});
fields!(FontKey { file, index });
fields!(FontUse { font, face });
fields!(ImageUse { bytes, format });
fields!(RasterTiming { resources, drawing });

impl Wire for Length {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        self.units().put(out)
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self::from_units(i64::take(input)?))
    }
}

impl Wire for FontId {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        self.index().put(out)
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self::from_index(u32::take(input)?))
    }
}

impl Wire for Opacity {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        self.share().put(out)
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let share = i64::take(input)?;
        let opacity = Self::clamped(share);
        if opacity.share() == share {
            Ok(opacity)
        } else {
            Err(WireError::Value("opacity"))
        }
    }
}

/// Writes the byte of a kind and the values that follow it.
fn put_kind<T: Wire>(out: &mut Writer, kind: u8, values: &[T]) -> Result<(), WireError> {
    out.byte(kind);
    values.iter().try_for_each(|value| value.put(out))
}

impl Wire for PathCommand {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match *self {
            Self::MoveTo(a) => put_kind(out, 0, &[a]),
            Self::LineTo(a) => put_kind(out, 1, &[a]),
            Self::QuadTo(a, b) => put_kind(out, 2, &[a, b]),
            Self::CubicTo(a, b, c) => put_kind(out, 3, &[a, b, c]),
            Self::Close => put_kind::<Point>(out, 4, &[]),
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let kind = input.byte()?;
        let mut point = || Point::take(input);
        Ok(match kind {
            0 => Self::MoveTo(point()?),
            1 => Self::LineTo(point()?),
            2 => Self::QuadTo(point()?, point()?),
            3 => Self::CubicTo(point()?, point()?, point()?),
            4 => Self::Close,
            kind => return kind_error("path command", kind),
        })
    }
}

impl Wire for GradientShape {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match *self {
            Self::Axial => put_kind::<Length>(out, 0, &[]),
            Self::Radial {
                start_radius,
                end_radius,
            } => put_kind(out, 1, &[start_radius, end_radius]),
            _ => Err(WireError::Unwritable("gradient shape")),
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        match input.byte()? {
            0 => Ok(Self::Axial),
            1 => Ok(Self::Radial {
                start_radius: Wire::take(input)?,
                end_radius: Wire::take(input)?,
            }),
            kind => kind_error("gradient shape", kind),
        }
    }
}

impl Wire for GradientStop {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        self.place.put(out)?;
        self.color.put(out)
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self::new(Wire::take(input)?, Wire::take(input)?))
    }
}

impl Wire for GradientItem {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        self.commands.put(out)?;
        self.fill_rule.put(out)?;
        self.start.put(out)?;
        self.end.put(out)?;
        self.shape.put(out)?;
        self.stops.put(out)
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let commands = Wire::take(input)?;
        let fill_rule = Wire::take(input)?;
        let start = Wire::take(input)?;
        let end = Wire::take(input)?;
        let shape = Wire::take(input)?;
        let stops = Wire::take(input)?;
        Ok(match shape {
            GradientShape::Radial {
                start_radius,
                end_radius,
            } => Self::radial(
                commands,
                fill_rule,
                (start, start_radius),
                (end, end_radius),
                stops,
            ),
            _ => Self::new(commands, fill_rule, (start, end), stops),
        })
    }
}

impl Wire for ColorEffect {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match *self {
            Self::Gray709 => put_kind::<u8>(out, 0, &[]),
            Self::Luminance { bright, contrast } => put_kind(out, 1, &[bright, contrast]),
            Self::BiLevel { threshold } => put_kind(out, 2, &[threshold]),
            Self::Duotone { dark, light } => put_kind(out, 3, &[dark, light]),
            Self::ColorChange {
                from,
                to,
                to_alpha,
                use_alpha,
            } => {
                put_kind(out, 4, &[from, to])?;
                to_alpha.put(out)?;
                use_alpha.put(out)
            }
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match input.byte()? {
            0 => Self::Gray709,
            1 => Self::Luminance {
                bright: Wire::take(input)?,
                contrast: Wire::take(input)?,
            },
            2 => Self::BiLevel {
                threshold: Wire::take(input)?,
            },
            3 => Self::Duotone {
                dark: Wire::take(input)?,
                light: Wire::take(input)?,
            },
            4 => Self::ColorChange {
                from: Wire::take(input)?,
                to: Wire::take(input)?,
                to_alpha: Wire::take(input)?,
                use_alpha: Wire::take(input)?,
            },
            kind => return kind_error("color effect", kind),
        })
    }
}

impl Wire for ImageColor {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match self {
            Self::Original => put_kind::<ColorEffect>(out, 0, &[]),
            Self::Gray709 => put_kind::<ColorEffect>(out, 1, &[]),
            Self::Effects(effects) => {
                out.byte(2);
                out.length(effects.len(), "list")?;
                effects.iter().try_for_each(|effect| effect.put(out))
            }
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        match input.byte()? {
            0 => Ok(Self::Original),
            1 => Ok(Self::Gray709),
            2 => Ok(Self::Effects(Vec::<ColorEffect>::take(input)?.into())),
            kind => kind_error("image color", kind),
        }
    }
}

/// An image without its bytes, which a request names apart.
impl Wire for Image {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        let Self {
            format,
            data: _,
            opacity,
            color,
            inks,
        } = self;
        format.put(out)?;
        opacity.put(out)?;
        color.put(out)?;
        inks.put(out)
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self {
            format: Wire::take(input)?,
            data: ImageData::Inline(Arc::from(Vec::new())),
            opacity: Wire::take(input)?,
            color: Wire::take(input)?,
            inks: Wire::take(input)?,
        })
    }
}

impl Wire for TilingItem {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        self.commands.put(out)?;
        self.fill_rule.put(out)?;
        [self.x, self.y, self.width, self.height]
            .iter()
            .try_for_each(|length| length.put(out))?;
        self.turn.put(out)?;
        self.image.put(out)
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let commands = Wire::take(input)?;
        let fill_rule = Wire::take(input)?;
        let corner = Point::take(input)?;
        let size = (Length::take(input)?, Length::take(input)?);
        let turn = Wire::take(input)?;
        Ok(Self::new(
            commands,
            fill_rule,
            corner,
            size,
            turn,
            Wire::take(input)?,
        ))
    }
}

impl Wire for GroupPlaces {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match *self {
            Self::Own => put_kind::<u8>(out, 0, &[]),
            Self::Page => put_kind::<u8>(out, 1, &[]),
            Self::Cell => put_kind::<u8>(out, 2, &[]),
            Self::Points => put_kind::<u8>(out, 3, &[]),
            Self::Stroked { width } => put_kind(out, 4, &[width]),
            Self::Dashes { across } => put_kind(out, 5, &[across]),
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match input.byte()? {
            0 => Self::Own,
            1 => Self::Page,
            2 => Self::Cell,
            3 => Self::Points,
            4 => Self::Stroked {
                width: Wire::take(input)?,
            },
            5 => Self::Dashes {
                across: Wire::take(input)?,
            },
            kind => return kind_error("group's places", kind),
        })
    }
}

impl Wire for Group {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        let Self {
            items,
            clip,
            places,
            opacity,
        } = self;
        items.put(out)?;
        clip.put(out)?;
        places.put(out)?;
        opacity.put(out)
    }

    /// Reads a group, inside at most [`MAX_GROUP_DEPTH`] groups with the groups that it holds.
    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        if input.depth >= MAX_GROUP_DEPTH {
            return Err(WireError::Depth);
        }
        input.depth += 1;
        let items = Wire::take(input);
        input.depth -= 1;
        Ok(Self {
            items: items?,
            clip: Wire::take(input)?,
            places: Wire::take(input)?,
            opacity: Wire::take(input)?,
        })
    }
}

impl Wire for Item {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match self {
            Self::Glyphs(run) => put_kind(out, 0, std::slice::from_ref(run)),
            Self::Rect(rect) => put_kind(out, 1, std::slice::from_ref(rect)),
            Self::Path(path) => put_kind(out, 2, std::slice::from_ref(path)),
            Self::Gradient(gradient) => put_kind(out, 3, std::slice::from_ref(gradient)),
            Self::Tiling(tiling) => put_kind(out, 4, std::slice::from_ref(tiling)),
            Self::Image(image) => put_kind(out, 5, std::slice::from_ref(image)),
            Self::Group(group) => put_kind(out, 6, std::slice::from_ref(group)),
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match input.byte()? {
            0 => Self::Glyphs(Wire::take(input)?),
            1 => Self::Rect(Wire::take(input)?),
            2 => Self::Path(Wire::take(input)?),
            3 => Self::Gradient(Wire::take(input)?),
            4 => Self::Tiling(Wire::take(input)?),
            5 => Self::Image(Wire::take(input)?),
            6 => Self::Group(Wire::take(input)?),
            kind => return kind_error("item", kind),
        })
    }
}

impl Wire for Page {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        self.width().put(out)?;
        self.height().put(out)?;
        self.orientation().put(out)?;
        out.length(self.items().len(), "list")?;
        self.items().iter().try_for_each(|item| item.put(out))
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self::new(
            Wire::take(input)?,
            Wire::take(input)?,
            Wire::take(input)?,
            Wire::take(input)?,
        ))
    }
}

impl Wire for ResourceDigest {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        out.bytes(self.bytes());
        Ok(())
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self::from_array(input.array()?))
    }
}

/// A file with its digest, which the client computed of its bytes.
impl Wire for Resource {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        self.digest().put(out)?;
        out.length(self.bytes().len(), "file")?;
        out.bytes(self.bytes());
        Ok(())
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let digest = Wire::take(input)?;
        Ok(Self::digested(digest, Arc::from(input.slice()?)))
    }
}

impl Wire for Warning {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match self {
            Self::ImageSkipped { format, fault } => {
                put_kind(out, 0, &[*format])?;
                fault.put(out)
            }
            Self::GlyphSkipped { font, glyph, cause } => {
                put_kind(out, 1, &[*font])?;
                glyph.put(out)?;
                cause.put(out)
            }
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match input.byte()? {
            0 => Self::ImageSkipped {
                format: Wire::take(input)?,
                fault: Wire::take(input)?,
            },
            1 => Self::GlyphSkipped {
                font: Wire::take(input)?,
                glyph: Wire::take(input)?,
                cause: Wire::take(input)?,
            },
            kind => return kind_error("warning", kind),
        })
    }
}

/// Each distinct warning with its count, which a list of warnings holds once and above zero.
impl Wire for Warnings {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        out.length(self.len(), "list")?;
        self.iter().try_for_each(|(warning, count)| {
            warning.put(out)?;
            count.put(out)
        })
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let mut warnings = Self::new();
        for _ in 0..input.length()? {
            let warning = Warning::take(input)?;
            let distinct = warnings.len();
            warnings.add(warning, Wire::take(input)?);
            if warnings.len() == distinct {
                return Err(WireError::Value("list of warnings"));
            }
        }
        Ok(warnings)
    }
}

impl Wire for RasterError {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match *self {
            Self::PageSize => put_kind::<u32>(out, 0, &[]),
            Self::TooManyPixels { width, height } => put_kind(out, 1, &[width, height]),
            Self::UnknownFont(font) => put_kind(out, 2, &[font]),
            Self::UnknownGlyph { font, glyph } => {
                put_kind(out, 3, &[font])?;
                glyph.put(out)
            }
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match input.byte()? {
            0 => Self::PageSize,
            1 => Self::TooManyPixels {
                width: Wire::take(input)?,
                height: Wire::take(input)?,
            },
            2 => Self::UnknownFont(Wire::take(input)?),
            3 => Self::UnknownGlyph {
                font: Wire::take(input)?,
                glyph: Wire::take(input)?,
            },
            kind => return kind_error("raster error", kind),
        })
    }
}

/// A font error, whose table is its place in [`TABLE_TAGS`].
impl Wire for FontError {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match *self {
            Self::NotAFont => put_kind::<u8>(out, 0, &[]),
            Self::BadTable(tag) => {
                let place = TABLE_TAGS.iter().position(|known| *known == tag);
                let place = place.and_then(|place| u8::try_from(place).ok());
                put_kind(out, 1, &[place.ok_or(WireError::Unwritable("font table"))?])
            }
            Self::TooManyFaces => put_kind::<u8>(out, 2, &[]),
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        match input.byte()? {
            0 => Ok(Self::NotAFont),
            1 => {
                let place = input.byte()?;
                let tag = TABLE_TAGS.get(usize::from(place));
                tag.map(|tag| Self::BadTable(tag)).ok_or(WireError::Kind {
                    what: "font table",
                    kind: place,
                })
            }
            2 => Ok(Self::TooManyFaces),
            kind => kind_error("font error", kind),
        }
    }
}

impl Wire for RasterFailure {
    fn put(&self, out: &mut Writer) -> Result<(), WireError> {
        match self {
            Self::Missing(files) => put_kind(out, 0, std::slice::from_ref(files)),
            Self::Font { file, error } => {
                put_kind(out, 1, &[*file])?;
                error.put(out)
            }
            Self::Images { named, held } => put_kind(out, 2, &[*named, *held]),
            Self::Raster(error) => put_kind(out, 3, &[*error]),
        }
    }

    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match input.byte()? {
            0 => Self::Missing(Wire::take(input)?),
            1 => Self::Font {
                file: Wire::take(input)?,
                error: Wire::take(input)?,
            },
            2 => Self::Images {
                named: Wire::take(input)?,
                held: Wire::take(input)?,
            },
            3 => Self::Raster(Wire::take(input)?),
            kind => return kind_error("raster failure", kind),
        })
    }
}
