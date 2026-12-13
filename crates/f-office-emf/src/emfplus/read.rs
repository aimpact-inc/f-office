//! Safe little-endian binary reader, packed EMF+ record decoder, and continued-object
//! reassembler for MS-EMFPLUS streams.

use f_office_paint::Rgb;

use crate::geometry::Point;
use crate::map::Affine;

/// Maximum byte size of a reassembled continued `EmfPlusObject` (64 MiB).
const MAX_CONTINUED_OBJECT: usize = 64 * 1024 * 1024;

/// Maximum byte size of a single packed EMF+ record payload (64 MiB).
const MAX_RECORD_SIZE: usize = 64 * 1024 * 1024;

/// A 32-bit ARGB color (`0xAARRGGBB`, MS-EMFPLUS 2.2.2.1 `EmfPlusARGB`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Argb {
    pub(super) a: u8,
    pub(super) r: u8,
    pub(super) g: u8,
    pub(super) b: u8,
}

impl Argb {
    /// Decodes a little-endian `0xAARRGGBB` word.
    pub(super) const fn from_u32(value: u32) -> Self {
        let [b, g, r, a] = value.to_le_bytes();
        Self { a, r, g, b }
    }

    /// The opaque RGB channels.
    pub(super) const fn rgb(self) -> Rgb {
        Rgb {
            r: self.r,
            g: self.g,
            b: self.b,
        }
    }

    /// Whether the color is fully transparent (`a == 0`).
    pub(super) const fn is_clear(self) -> bool {
        self.a == 0
    }

    /// Whether the color is fully opaque (`a == 255`).
    pub(super) const fn is_opaque(self) -> bool {
        self.a == u8::MAX
    }
}

/// An EMF+ rectangle (`x, y, width, height`), in logical/world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct EpRect {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) w: f64,
    pub(super) h: f64,
}

impl EpRect {
    /// The four corners in clockwise order.
    pub(super) const fn corners(self) -> [Point; 4] {
        [
            Point::new(self.x, self.y),
            Point::new(self.x + self.w, self.y),
            Point::new(self.x + self.w, self.y + self.h),
            Point::new(self.x, self.y + self.h),
        ]
    }
}

/// One packed EMF+ record decoded from an `EMR_COMMENT("EMF+")` payload (MS-EMFPLUS 2.3).
#[derive(Clone, Copy, Debug)]
pub(super) struct EpRecord<'a> {
    pub(super) kind: u16,
    pub(super) flags: u16,
    pub(super) data: &'a [u8],
}

/// Decodes packed EMF+ records from an `EMR_COMMENT("EMF+")` payload (after the 4-byte `"EMF+"`
/// signature), up to `max_records`. Returns `None` if any record header or size is malformed or
/// if the payload holds more than `max_records` records.
pub(super) fn parse_comment_records(
    payload: &[u8],
    max_records: usize,
) -> Option<Vec<EpRecord<'_>>> {
    let mut records = Vec::new();
    let mut cursor = Cursor::new(payload);
    while !cursor.rest().is_empty() {
        if records.len() >= max_records {
            return None;
        }
        records.push(parse_one_record(&mut cursor)?);
    }
    Some(records)
}

fn parse_one_record<'a>(cursor: &mut Cursor<'a>) -> Option<EpRecord<'a>> {
    let kind = cursor.u16()?;
    let flags = cursor.u16()?;
    let size = usize::try_from(cursor.u32()?).ok()?;
    let data_size = usize::try_from(cursor.u32()?).ok()?;
    if !(12..=MAX_RECORD_SIZE).contains(&size) || data_size > size - 12 {
        return None;
    }
    let body = cursor.take(size - 12)?;
    let data = body.get(..data_size)?;
    Some(EpRecord { kind, flags, data })
}

/// Bounds-checked little-endian binary reader.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub(super) const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub(super) fn rest(&self) -> &'a [u8] {
        self.bytes.get(self.pos..).unwrap_or(&[])
    }

    pub(super) fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        let slice = self.bytes.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    pub(super) fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    /// `count` UTF-16LE code units as a string; `None` when they are not valid UTF-16.
    pub(super) fn utf16(&mut self, count: usize) -> Option<String> {
        let bytes = self.take(count.checked_mul(2)?)?;
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair));
        char::decode_utf16(units).collect::<Result<_, _>>().ok()
    }

    pub(super) fn i16(&mut self) -> Option<i16> {
        Some(i16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    pub(super) fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    pub(super) fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    /// Reads a finite IEEE-754 single-precision float as `f64`.
    pub(super) fn f32(&mut self) -> Option<f64> {
        let value = f32::from_le_bytes(self.take(4)?.try_into().ok()?);
        value.is_finite().then(|| f64::from(value))
    }

    pub(super) fn argb(&mut self) -> Option<Argb> {
        self.u32().map(Argb::from_u32)
    }

    /// Reads an `EmfPlusTransformMatrix` (6 floats: `[m11, m12, m21, m22, dx, dy]`).
    pub(super) fn matrix(&mut self) -> Option<Affine> {
        Some(Affine([
            self.f32()?,
            self.f32()?,
            self.f32()?,
            self.f32()?,
            self.f32()?,
            self.f32()?,
        ]))
    }

    /// Reads an `EmfPlusRectF` (4 floats: `x, y, w, h`).
    pub(super) fn rect_f(&mut self) -> Option<EpRect> {
        Some(EpRect {
            x: self.f32()?,
            y: self.f32()?,
            w: self.f32()?,
            h: self.f32()?,
        })
    }

    /// Reads an `EmfPlusRect` (4 signed 16-bit ints: `x, y, w, h`).
    pub(super) fn rect_i16(&mut self) -> Option<EpRect> {
        Some(EpRect {
            x: f64::from(self.i16()?),
            y: f64::from(self.i16()?),
            w: f64::from(self.i16()?),
            h: f64::from(self.i16()?),
        })
    }

    /// Reads an `EmfPlusPointF` (2 floats).
    pub(super) fn point_f(&mut self) -> Option<Point> {
        Some(Point::new(self.f32()?, self.f32()?))
    }

    /// Reads an `EmfPlusPoint` (2 signed 16-bit ints).
    pub(super) fn point_i16(&mut self) -> Option<Point> {
        Some(Point::new(f64::from(self.i16()?), f64::from(self.i16()?)))
    }

    /// Reads one `EmfPlusInteger7` or `EmfPlusInteger15` delta (MS-EMFPLUS 2.2.2.21 / 2.2.2.22).
    pub(super) fn relative_coord(&mut self) -> Option<f64> {
        let first = self.u8()?;
        if first & 0x80 == 0 {
            let signed = if first & 0x40 != 0 {
                (first | 0x80).cast_signed()
            } else {
                first.cast_signed()
            };
            Some(f64::from(signed))
        } else {
            let second = self.u8()?;
            let raw = (u16::from(first & 0x7F) << 8) | u16::from(second);
            let signed = if raw & 0x4000 != 0 {
                (raw | 0x8000).cast_signed()
            } else {
                raw.cast_signed()
            };
            Some(f64::from(signed))
        }
    }

    /// Reads `count` points using EMF+ point-encoding flags (`0x0800` relative, `0x4000` i16,
    /// default float).
    pub(super) fn points(&mut self, count: usize, flags: u16) -> Option<Vec<Point>> {
        let mut pts = Vec::with_capacity(count.min(4_096));
        if flags & 0x0800 != 0 {
            let mut cur = Point::ORIGIN;
            for _ in 0..count {
                cur = Point::new(
                    cur.x + self.relative_coord()?,
                    cur.y + self.relative_coord()?,
                );
                pts.push(cur);
            }
        } else if flags & 0x4000 != 0 {
            for _ in 0..count {
                pts.push(self.point_i16()?);
            }
        } else {
            for _ in 0..count {
                pts.push(self.point_f()?);
            }
        }
        Some(pts)
    }
}

/// Active multi-record continued `EmfPlusObject` reassembly buffer (MS-EMFPLUS 2.3.5.1).
///
/// In Microsoft GDI+ streams, every chunk of a continued object carries `flags & 0x8000 != 0`
/// and starts with the 4-byte `TotalObjectSize` prefix, followed by chunk bytes; the object
/// completes once `buf.len() >= total_size`.
#[derive(Default)]
pub(super) struct ContinuationBuf {
    active: Option<PendingObject>,
}

struct PendingObject {
    id: u8,
    object_type: u8,
    total_size: usize,
    buf: Vec<u8>,
}

/// A completed reassembled continued object payload.
pub(super) struct CompletedObject {
    pub(super) id: u8,
    pub(super) object_type: u8,
    pub(super) data: Vec<u8>,
}

impl ContinuationBuf {
    /// Whether an incomplete continued object is currently buffered.
    pub(super) const fn is_pending(&self) -> bool {
        self.active.is_some()
    }

    /// Feeds one continued `EmfPlusObject` chunk (`flags & 0x8000 != 0`).
    ///
    /// Returns:
    /// - `Ok(Some(obj))` when the object is complete,
    /// - `Ok(None)` when more chunks are still expected,
    /// - `Err(())` when the chunk header or size is inconsistent/oversized.
    pub(super) fn push(
        &mut self,
        id: u8,
        object_type: u8,
        data: &[u8],
    ) -> Result<Option<CompletedObject>, ()> {
        let mut cursor = Cursor::new(data);
        let total_size = cursor
            .u32()
            .and_then(|v| usize::try_from(v).ok())
            .filter(|&n| n > 0 && n <= MAX_CONTINUED_OBJECT)
            .ok_or(())?;
        let chunk = cursor.rest();
        if chunk.is_empty() {
            return Err(());
        }
        let pending = match self.active.as_mut() {
            Some(existing) => {
                if existing.id != id
                    || existing.object_type != object_type
                    || existing.total_size != total_size
                {
                    return Err(());
                }
                existing
            }
            None => self.active.insert(PendingObject {
                id,
                object_type,
                total_size,
                buf: Vec::with_capacity(total_size.min(65_536)),
            }),
        };
        pending.buf.extend_from_slice(chunk);
        if pending.buf.len() >= pending.total_size {
            let mut finished = self.active.take().ok_or(())?;
            finished.buf.truncate(finished.total_size);
            Ok(Some(CompletedObject {
                id: finished.id,
                object_type: finished.object_type,
                data: finished.buf,
            }))
        } else {
            Ok(None)
        }
    }
}
