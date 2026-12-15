//! MS-EMFPLUS metafile playback inside `EMR_COMMENT("EMF+")` streams.
//!
//! When an EMF file carries an `EmfPlusHeader` and at least one EMF+ vector drawing record or
//! `EmfPlusGetDC` record, and every EMF+ object and record in the stream is supported here,
//! [`try_play`] plays the EMF+ stream onto the inclusive `+1` reference-device-pixel canvas that
//! Word for Windows uses for EMF+. An image that holds an EMF file plays its EMF+ stream in the
//! same way, as a picture of its own, whose page keeps the pixel as its unit. The GDI records that
//! follow an `EmfPlusGetDC` record, up to the next EMF+ record, play in the order of the file,
//! inside the EMF+ clip in force; every other GDI record of the file is the dual copy of the EMF+
//! records and plays nothing. If any unsupported EMF+ record or object appears (`DrawImage`, a WMF
//! image, an EMF image without EMF+ records, text other than a string at a point in a plain
//! format, or non-solid brushes), or if the file contains no EMF+ drawing
//! record and no `EmfPlusGetDC` record (such as state-only dual files), [`try_play`] returns
//! `None` so `emf::play_with_span` falls back cleanly to GDI.

mod draw;
mod image;
mod nested;
mod objects;
mod read;
mod string;

use std::collections::HashMap;

use f_office_paint::{FillRule, GroupClip, PathCommand};
use f_office_units::Length;

use crate::codes;
use crate::geometry::Point;
use crate::map::{Affine, Header, Mapping, device_place, units, units_f64};
use crate::player::{MAX_SAVED_STATES, Player, Strokes};
use crate::read::records;
use crate::{Clipped, Drawing, Frame, Warned};

use draw::{
    EpFigure, UNIT_PIXEL, closed_commands, ellipse_figure, fill_figures, hairline_units,
    path_to_figures, rect_figure, stroke_figures, unit_to_device,
};
use objects::{EpBrush, EpObject, EpRegion, EpStringFormat, parse_object};
use read::{Argb, ContinuationBuf, Cursor, EpRecord, EpRect, parse_comment_records};

/// Maximum number of stacked clip outlines kept in EMF+ graphics state.
const MAX_CLIP_OUTLINES: usize = 64;

/// Maximum count of rects/points in a single EMF+ draw record.
const MAX_DRAW_COUNT: usize = 65_536;

/// Maximum total EMF and EMF+ records processed across a play and all of its nested metafiles.
pub(super) const MAX_TOTAL_RECORDS: usize = 200_000;

/// Maximum total drawings produced across a play and all of its nested metafiles.
pub(super) const MAX_TOTAL_DRAWINGS: usize = 100_000;

/// Maximum total path/polygon/polyline vertices processed across a play and all nested metafiles.
pub(super) const MAX_TOTAL_POINTS: usize = 1_000_000;

/// Maximum total nested metafile plays across one top-level EMF+ playback.
pub(super) const MAX_TOTAL_NESTED_PLAYS: usize = 1_024;

/// Shared work budget across an EMF+ playback and all of its nested metafile plays.
#[derive(Clone, Copy, Debug)]
pub(super) struct EpBudget {
    records: usize,
    drawings: usize,
    points: usize,
    nested_plays: usize,
}

impl EpBudget {
    pub(super) const fn new() -> Self {
        Self {
            records: MAX_TOTAL_RECORDS,
            drawings: MAX_TOTAL_DRAWINGS,
            points: MAX_TOTAL_POINTS,
            nested_plays: MAX_TOTAL_NESTED_PLAYS,
        }
    }

    /// Consumes `count` records from the shared budget; `None` once exhausted.
    fn take_records(&mut self, count: usize) -> Option<()> {
        self.records = self.records.checked_sub(count)?;
        Some(())
    }

    /// Consumes `count` drawings from the shared budget; `None` once exhausted.
    fn take_drawings(&mut self, count: usize) -> Option<()> {
        self.drawings = self.drawings.checked_sub(count)?;
        Some(())
    }

    /// Consumes `count` vertices from the shared budget; `None` once exhausted.
    fn take_points(&mut self, count: usize) -> Option<()> {
        self.points = self.points.checked_sub(count)?;
        Some(())
    }

    /// Consumes one nested metafile play from the shared budget; `None` once exhausted.
    pub(super) fn take_nested_play(&mut self) -> Option<()> {
        self.nested_plays = self.nested_plays.checked_sub(1)?;
        Some(())
    }
}

/// EMF+ record type codes (MS-EMFPLUS 2.1.1.1 `RecordType`).
const REC_HEADER: u16 = 0x4001;
const REC_EOF: u16 = 0x4002;
const REC_COMMENT: u16 = 0x4003;
const REC_GET_DC: u16 = 0x4004;
const REC_OBJECT: u16 = 0x4008;
const REC_CLEAR: u16 = 0x4009;
const REC_FILL_RECTS: u16 = 0x400A;
const REC_DRAW_RECTS: u16 = 0x400B;
const REC_FILL_POLYGON: u16 = 0x400C;
const REC_DRAW_LINES: u16 = 0x400D;
const REC_FILL_ELLIPSE: u16 = 0x400E;
const REC_DRAW_ELLIPSE: u16 = 0x400F;
const REC_FILL_PATH: u16 = 0x4014;
const REC_DRAW_PATH: u16 = 0x4015;
const REC_DRAW_IMAGE_POINTS: u16 = 0x401B;
const REC_DRAW_STRING: u16 = 0x401C;
const REC_DRAW_DRIVER_STRING: u16 = 0x4036;
const REC_STROKE_FILL_PATH: u16 = 0x4037;
/// `DrawDriverString`'s option of the character map lookup (MS-EMFPLUS 2.1.2.3): the record
/// holds characters, which the font's character map turns into glyphs, and not glyph indices.
const DRIVER_CMAP_LOOKUP: u32 = 0x0000_0001;
const REC_SET_TEXT_RENDERING_HINT: u16 = 0x401D;
const REC_SET_ANTI_ALIAS_MODE: u16 = 0x401E;
const REC_SET_TEXT_CONTRAST: u16 = 0x401F;
const REC_SET_INTERPOLATION_MODE: u16 = 0x4020;
const REC_SET_PIXEL_OFFSET_MODE: u16 = 0x4021;
const REC_SET_COMPOSITING_MODE: u16 = 0x4022;
const REC_SET_COMPOSITING_QUALITY: u16 = 0x4023;
const REC_SET_RENDERING_ORIGIN: u16 = 0x4024;
const REC_SAVE: u16 = 0x4025;
const REC_RESTORE: u16 = 0x4026;
const REC_SET_WORLD_TRANSFORM: u16 = 0x402A;
const REC_RESET_WORLD_TRANSFORM: u16 = 0x402B;
const REC_MULTIPLY_WORLD_TRANSFORM: u16 = 0x402C;
const REC_TRANSLATE_WORLD_TRANSFORM: u16 = 0x402D;
const REC_SCALE_WORLD_TRANSFORM: u16 = 0x402E;
const REC_ROTATE_WORLD_TRANSFORM: u16 = 0x402F;
const REC_SET_PAGE_TRANSFORM: u16 = 0x4030;
const REC_RESET_CLIP: u16 = 0x4031;
const REC_SET_CLIP_RECT: u16 = 0x4032;
const REC_SET_CLIP_PATH: u16 = 0x4033;
const REC_SET_CLIP_REGION: u16 = 0x4034;
const REC_OFFSET_CLIP: u16 = 0x4035;

/// The flag of a drawing record that applies an effect object to the image (MS-EMFPLUS 2.3.4.9).
const FLAG_EFFECT: u16 = 0x2000;

/// EMF+ clip combine modes (MS-EMFPLUS 2.1.1.4 `CombineMode`).
const COMBINE_REPLACE: u16 = 0;
const COMBINE_INTERSECT: u16 = 1;
const COMBINE_UNION: u16 = 2;

/// Whether an EMF+ record of type `kind` draws (MS-EMFPLUS 2.3.4): the records from `Clear` to
/// `DrawString`, `DrawDriverString` and `StrokeFillPath`, whether or not this player plays them.
fn draws(kind: u16) -> bool {
    (REC_CLEAR..=REC_DRAW_STRING).contains(&kind)
        || matches!(kind, REC_DRAW_DRIVER_STRING | REC_STROKE_FILL_PATH)
}

/// Whether the GDI records of the EMF file `file` stand in for EMF+ records that draw: an EMF+
/// record of the file draws, and a GDI record lies outside the sections that EMF+ `GetDC` records
/// open (each from the EMF+ comment that holds the `GetDC` record to the next EMF+ comment). Word
/// draws such a file's EMF+ records and the GDI records of its `GetDC` sections, and leaves out
/// the GDI records that stand in for the EMF+ records; the GDI player plays them only when
/// [`try_play`] does not take the file.
pub(crate) fn gdi_stands_in(file: &[u8]) -> bool {
    let (mut drawing, mut outside, mut section) = (false, false, false);
    let mut remaining = MAX_TOTAL_RECORDS;
    for record in records(file).skip(1) {
        let Some(next) = remaining.checked_sub(1) else {
            return false;
        };
        remaining = next;
        let kind = record.kind();
        if kind == codes::EMR_EOF {
            break;
        }
        if kind == codes::EMR_COMMENT && record.bytes.get(12..16) == Some(b"EMF+") {
            let plus = record
                .bytes
                .get(16..)
                .and_then(|payload| parse_comment_records(payload, remaining))
                .unwrap_or_default();
            let Some(next) = remaining.checked_sub(plus.len()) else {
                return false;
            };
            remaining = next;
            section = plus.iter().any(|ep| ep.kind == REC_GET_DC);
            drawing |= plus.iter().any(|ep| draws(ep.kind));
        } else if kind != codes::EMR_COMMENT && !section {
            outside = true;
        }
    }
    drawing && outside
}

/// Attempts to play an EMF file's EMF+ stream into `frame`.
///
/// Returns `None` if the file has no EMF+ header, no EMF+ drawing records, any unsupported
/// EMF+ record or object, or if playback exceeds the shared record/drawing budget across nested
/// metafiles, allowing the caller to fall back to plain GDI playback.
pub(crate) fn try_play(file: &[u8], frame: Frame) -> Option<Warned<Vec<Drawing>>> {
    let mut budget = EpBudget::new();
    play_canvas(file, frame, 0, &mut budget)
}

/// The header of an EMF file with the frame of its EMF+ canvas: Word maps EMF+ onto an
/// inclusive +1 reference-device-pixel canvas.
fn canvas_header(file: &[u8]) -> Option<Header> {
    let first = records(file).next()?;
    Some(canvas_of(crate::emf::header(&first)?))
}

/// The header `header` of an EMF file with the frame of its EMF+ canvas, one pixel larger on
/// each axis.
fn canvas_of(mut header: Header) -> Header {
    header.frame.right += 1.0;
    header.frame.bottom += 1.0;
    header
}

/// Plays an EMF file's EMF+ stream with its canvas in `frame`, inside `depth` files that draw it
/// as an image, sharing `budget` across all nested plays. The GDI records of the `GetDC` sections
/// map onto the canvas's span rounded to whole pixels.
fn play_canvas(
    file: &[u8],
    frame: Frame,
    depth: usize,
    budget: &mut EpBudget,
) -> Option<Warned<Vec<Drawing>>> {
    let first = records(file).next()?;
    let gdi_header = crate::emf::header(&first)?;
    let mut ep = EpPlayer::new(canvas_of(gdi_header), gdi_header, frame, depth, budget);
    let mut ended = false;
    for record in records(file).skip(1) {
        if !ep.step_outer(&record)? {
            ended = true;
            break;
        }
    }
    ep.finish(ended)
}

/// The player of the GDI records of the `GetDC` sections of a file of `header` in `frame`. The
/// EMF+ canvas spans the frame's span `s` plus one pixel on each axis and fills `frame`; the
/// records of a section map the frame's span onto `s + 1` rounded to whole pixels of that
/// canvas, from its top left corner, and strokes as [`Strokes::Section`] says.
fn section_player(header: Header, frame: Frame) -> Player {
    let span = (
        header.frame.right - header.frame.left,
        header.frame.bottom - header.frame.top,
    );
    // The share of `frame` that a section fills on one axis, and the size of a canvas pixel.
    let share = |span: f64| {
        if span > 0.0 {
            ((span + 1.0).round() / (span + 1.0), 1.0 / (span + 1.0))
        } else {
            (1.0, 0.0)
        }
    };
    let ((across, pixel_x), (down, pixel_y)) = (share(span.0), share(span.1));
    let scaled = |length: Length, by: f64| units(units_f64(length) * by).map(Length::from_units);
    let section = match (scaled(frame.width, across), scaled(frame.height, down)) {
        (Some(width), Some(height)) => Frame {
            width,
            height,
            ..frame
        },
        _ => frame,
    };
    let strokes = Strokes::Section {
        across: units_f64(frame.width) * pixel_x,
        down: units_f64(frame.height) * pixel_y,
    };
    Player::with_strokes(header, section, Mapping::default(), strokes)
}

/// Saved EMF+ graphics state for `EmfPlusSave` / `EmfPlusRestore`.
#[derive(Clone, Debug)]
struct EpState {
    world: Affine,
    page_unit: u32,
    page_scale: f64,
    clip: Vec<GroupClip>,
    clip_empty: bool,
}

impl Default for EpState {
    fn default() -> Self {
        Self {
            world: Affine::IDENTITY,
            page_unit: UNIT_PIXEL,
            page_scale: 1.0,
            clip: Vec::new(),
            clip_empty: false,
        }
    }
}

/// Stateful EMF+ player, with the GDI player of the records that follow `EmfPlusGetDC`.
struct EpPlayer<'a> {
    header: Header,
    frame: Frame,
    /// The files around this one that draw it as an image.
    depth: usize,
    /// Shared record and drawing budget across this play and all nested metafile plays.
    budget: &'a mut EpBudget,
    dpi: (f64, f64),
    state: EpState,
    saved: Vec<(u32, EpState)>,
    objects: HashMap<u8, EpObject>,
    continuation: ContinuationBuf,
    /// The player of the GDI records of the `GetDC` sections, whose state lasts from one section
    /// to the next.
    gdi: Player,
    /// Whether the GDI records that come now follow an `EmfPlusGetDC` record and play.
    in_get_dc: bool,
    has_ep_header: bool,
    has_ep_draw: bool,
    out: Vec<Drawing>,
    run: Vec<Drawing>,
    run_clip: Vec<GroupClip>,
}

impl<'a> EpPlayer<'a> {
    fn new(
        header: Header,
        gdi_header: Header,
        frame: Frame,
        depth: usize,
        budget: &'a mut EpBudget,
    ) -> Self {
        let dpi = (header.pixels_per_mm.0 * 25.4, header.pixels_per_mm.1 * 25.4);
        Self {
            header,
            frame,
            depth,
            budget,
            dpi,
            state: EpState::default(),
            saved: Vec::new(),
            objects: HashMap::new(),
            continuation: ContinuationBuf::default(),
            gdi: section_player(gdi_header, frame),
            in_get_dc: false,
            has_ep_header: false,
            has_ep_draw: false,
            out: Vec::new(),
            run: Vec::new(),
            run_clip: Vec::new(),
        }
    }

    /// Processes one outer EMF record; returns `Some(false)` on `EMR_EOF`, `Some(true)` to
    /// continue, or `None` to fail closed to GDI. A GDI record plays only inside a `GetDC`
    /// section.
    fn step_outer(&mut self, record: &crate::read::Record<'_>) -> Option<bool> {
        self.budget.take_records(1)?;
        let kind = record.kind();
        if kind == codes::EMR_COMMENT && record.bytes.get(12..16) == Some(b"EMF+") {
            self.end_get_dc()?;
            let ep_records = parse_comment_records(record.bytes.get(16..)?, self.budget.records)?;
            for ep_rec in ep_records {
                self.budget.take_records(1)?;
                self.play_record(ep_rec)?;
            }
        } else if kind == codes::EMR_EOF {
            self.end_get_dc()?;
            return Some(false);
        } else if self.in_get_dc {
            let decoded = crate::emf::decode(record, self.gdi.warnings());
            self.gdi.play(record.record_type, decoded);
        }
        Some(true)
    }

    /// Ends the open `GetDC` section: what its GDI records drew goes out, inside the EMF+ clip.
    fn end_get_dc(&mut self) -> Option<()> {
        if std::mem::take(&mut self.in_get_dc) {
            let drawings = self.gdi.take_drawings();
            self.push_clipped(drawings)?;
        }
        Some(())
    }

    fn finish(mut self, ended: bool) -> Option<Warned<Vec<Drawing>>> {
        if !self.has_ep_header || !self.has_ep_draw || self.continuation.is_pending() {
            return None;
        }
        self.end_get_dc()?;
        self.end_run();
        let gdi = self.gdi.finish(ended);
        Some(Warned::new(self.out, gdi.warnings))
    }

    /// Transform from reference-device pixels to page display-list units.
    fn device_to_page(&self) -> Affine {
        device_place(&self.header, self.frame)
    }

    /// Transform from EMF+ world coordinates to page display-list units.
    fn world_to_page(&self) -> Option<Affine> {
        let (ux, uy) = unit_to_device(self.state.page_unit, self.dpi)?;
        let sx = ux * self.state.page_scale;
        let sy = uy * self.state.page_scale;
        let page = Affine([sx, 0.0, 0.0, sy, 0.0, 0.0]);
        Some(self.state.world.then(page).then(self.device_to_page()))
    }

    /// Dispatches one decoded EMF+ record; returns `None` on any unsupported record or error.
    fn play_record(&mut self, rec: EpRecord<'_>) -> Option<()> {
        match rec.kind {
            REC_HEADER => self.rec_header(rec.data),
            REC_EOF
            | REC_COMMENT
            | REC_SET_TEXT_RENDERING_HINT
            | REC_SET_ANTI_ALIAS_MODE
            | REC_SET_TEXT_CONTRAST
            | REC_SET_INTERPOLATION_MODE
            | REC_SET_PIXEL_OFFSET_MODE
            | REC_SET_COMPOSITING_MODE
            | REC_SET_COMPOSITING_QUALITY
            | REC_SET_RENDERING_ORIGIN => Some(()),
            REC_GET_DC => {
                self.in_get_dc = true;
                self.has_ep_draw = true;
                Some(())
            }
            REC_OBJECT => self.rec_object(rec.flags, rec.data),
            REC_SAVE | REC_RESTORE => self.play_state(rec),
            REC_SET_WORLD_TRANSFORM
            | REC_RESET_WORLD_TRANSFORM
            | REC_MULTIPLY_WORLD_TRANSFORM
            | REC_TRANSLATE_WORLD_TRANSFORM
            | REC_SCALE_WORLD_TRANSFORM
            | REC_ROTATE_WORLD_TRANSFORM
            | REC_SET_PAGE_TRANSFORM => self.play_transform(rec),
            REC_RESET_CLIP | REC_SET_CLIP_RECT | REC_SET_CLIP_PATH | REC_SET_CLIP_REGION
            | REC_OFFSET_CLIP => self.play_clip(rec),
            REC_CLEAR
            | REC_FILL_RECTS
            | REC_DRAW_RECTS
            | REC_FILL_POLYGON
            | REC_DRAW_LINES
            | REC_FILL_ELLIPSE
            | REC_DRAW_ELLIPSE
            | REC_FILL_PATH
            | REC_DRAW_PATH
            | REC_DRAW_IMAGE_POINTS
            | REC_DRAW_STRING
            | REC_DRAW_DRIVER_STRING => self.play_draw(rec),
            _ => None,
        }
    }

    fn rec_header(&mut self, data: &[u8]) -> Option<()> {
        let mut cursor = Cursor::new(data);
        let _version = cursor.u32()?;
        let _flags = cursor.u32()?;
        let dpi_x = cursor.u32()?;
        let dpi_y = cursor.u32()?;
        if dpi_x > 0 && dpi_y > 0 {
            self.dpi = (f64::from(dpi_x), f64::from(dpi_y));
        }
        self.has_ep_header = true;
        Some(())
    }

    fn rec_object(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let id = u8::try_from(flags & 0x00FF).ok()?;
        let object_type = u8::try_from((flags >> 8) & 0x007F).ok()?;
        if flags & 0x8000 != 0 {
            let completed = self.continuation.push(id, object_type, data).ok()?;
            if let Some(done) = completed {
                let obj = parse_object(done.object_type, &done.data)?;
                self.objects.insert(done.id, obj);
            }
            return Some(());
        }
        if self.continuation.is_pending() {
            return None;
        }
        let obj = parse_object(object_type, data)?;
        self.objects.insert(id, obj);
        Some(())
    }

    fn play_state(&mut self, rec: EpRecord<'_>) -> Option<()> {
        let mut cursor = Cursor::new(rec.data);
        let id = cursor.u32()?;
        match rec.kind {
            REC_SAVE => {
                if self.saved.len() >= MAX_SAVED_STATES {
                    return None;
                }
                self.saved.push((id, self.state.clone()));
                Some(())
            }
            REC_RESTORE => {
                let pos = self
                    .saved
                    .iter()
                    .rposition(|(saved_id, _)| *saved_id == id)?;
                let (_, restored) = self.saved.get(pos)?.clone();
                self.saved.truncate(pos);
                self.state = restored;
                Some(())
            }
            _ => None,
        }
    }

    fn play_transform(&mut self, rec: EpRecord<'_>) -> Option<()> {
        let mut cursor = Cursor::new(rec.data);
        let post = rec.flags & 0x2000 != 0;
        match rec.kind {
            REC_SET_WORLD_TRANSFORM => self.state.world = cursor.matrix()?,
            REC_RESET_WORLD_TRANSFORM => self.state.world = Affine::IDENTITY,
            REC_MULTIPLY_WORLD_TRANSFORM => {
                let m = cursor.matrix()?;
                self.apply_world_matrix(m, post);
            }
            REC_TRANSLATE_WORLD_TRANSFORM => {
                let (dx, dy) = (cursor.f32()?, cursor.f32()?);
                self.apply_world_matrix(Affine([1.0, 0.0, 0.0, 1.0, dx, dy]), post);
            }
            REC_SCALE_WORLD_TRANSFORM => {
                let (sx, sy) = (cursor.f32()?, cursor.f32()?);
                self.apply_world_matrix(Affine([sx, 0.0, 0.0, sy, 0.0, 0.0]), post);
            }
            REC_ROTATE_WORLD_TRANSFORM => {
                let rad = cursor.f32()?.to_radians();
                let (sin, cos) = rad.sin_cos();
                self.apply_world_matrix(Affine([cos, sin, -sin, cos, 0.0, 0.0]), post);
            }
            REC_SET_PAGE_TRANSFORM => {
                let unit = u32::from(rec.flags & 0x00FF);
                let scale = cursor.f32()?;
                if scale <= 0.0 || unit_to_device(unit, self.dpi).is_none() {
                    return None;
                }
                // A file that an image holds keeps the pixel as its page's unit, at the scale
                // that the record gives.
                if self.depth == 0 {
                    self.state.page_unit = unit;
                }
                self.state.page_scale = scale;
            }
            _ => return None,
        }
        Some(())
    }

    fn apply_world_matrix(&mut self, m: Affine, post: bool) {
        self.state.world = if post {
            self.state.world.then(m)
        } else {
            m.then(self.state.world)
        };
    }

    fn play_clip(&mut self, rec: EpRecord<'_>) -> Option<()> {
        let mode = (rec.flags >> 8) & 0x0F;
        match rec.kind {
            REC_RESET_CLIP => {
                self.state.clip.clear();
                self.state.clip_empty = false;
                Some(())
            }
            REC_SET_CLIP_RECT => {
                let mut cursor = Cursor::new(rec.data);
                let rect = cursor.rect_f()?;
                let operand = if rect.w == 0.0 || rect.h == 0.0 {
                    ClipOperand::Empty
                } else {
                    let fig = rect_figure(rect, self.world_to_page()?);
                    clip_operand(closed_commands(&[fig])?, FillRule::NonZero)
                };
                self.combine_clip(mode, operand)
            }
            REC_SET_CLIP_PATH => {
                let path_id = u8::try_from(rec.flags & 0x00FF).ok()?;
                let EpObject::Path(path) = self.objects.get(&path_id)?.clone() else {
                    return None;
                };
                self.budget.take_points(path.points.len())?;
                let figs = path_to_figures(&path, self.world_to_page()?)?;
                let operand = clip_operand(closed_commands(&figs)?, path_fill_rule(path.winding));
                self.combine_clip(mode, operand)
            }
            REC_SET_CLIP_REGION => self.rec_clip_region(rec.flags, mode),
            REC_OFFSET_CLIP => self.rec_offset_clip(rec.data),
            _ => None,
        }
    }

    fn rec_clip_region(&mut self, flags: u16, mode: u16) -> Option<()> {
        let region_id = u8::try_from(flags & 0x00FF).ok()?;
        let EpObject::Region(region) = self.objects.get(&region_id)?.clone() else {
            return None;
        };
        let operand = match region {
            EpRegion::Infinite => ClipOperand::Infinite,
            EpRegion::Empty => ClipOperand::Empty,
            EpRegion::Rect(rect) if rect.w == 0.0 || rect.h == 0.0 => ClipOperand::Empty,
            EpRegion::Rect(rect) => {
                let fig = rect_figure(rect, self.world_to_page()?);
                clip_operand(closed_commands(&[fig])?, FillRule::NonZero)
            }
            EpRegion::Path(path) => {
                self.budget.take_points(path.points.len())?;
                let figs = path_to_figures(&path, self.world_to_page()?)?;
                clip_operand(closed_commands(&figs)?, path_fill_rule(path.winding))
            }
        };
        self.combine_clip(mode, operand)
    }

    fn combine_clip(&mut self, mode: u16, operand: ClipOperand) -> Option<()> {
        match (mode, operand) {
            (COMBINE_REPLACE, ClipOperand::Infinite) => {
                self.state.clip.clear();
                self.state.clip_empty = false;
            }
            (COMBINE_REPLACE, ClipOperand::Empty) => {
                self.state.clip.clear();
                self.state.clip_empty = true;
            }
            (COMBINE_REPLACE, ClipOperand::Outline(clip)) => {
                self.state.clip = vec![clip];
                self.state.clip_empty = false;
            }
            (COMBINE_INTERSECT, ClipOperand::Infinite) => {}
            (COMBINE_INTERSECT, ClipOperand::Empty) => {
                self.state.clip_empty = true;
            }
            (COMBINE_INTERSECT, ClipOperand::Outline(clip)) => {
                if !self.state.clip_empty {
                    if self.state.clip.len() >= MAX_CLIP_OUTLINES {
                        return None;
                    }
                    self.state.clip.push(clip);
                }
            }
            (COMBINE_UNION, _) if !self.state.clip_empty && self.state.clip.is_empty() => {}
            _ => return None,
        }
        Some(())
    }

    fn rec_offset_clip(&mut self, data: &[u8]) -> Option<()> {
        let mut cursor = Cursor::new(data);
        let (dx, dy) = (cursor.f32()?, cursor.f32()?);
        let (ux, uy) = self.world_to_page()?.vector((dx, dy));
        let (ox, oy) = (units(ux)?, units(uy)?);
        for clip in &mut self.state.clip {
            for pt in clip.commands.iter_mut().flat_map(PathCommand::points_mut) {
                pt.x = f_office_units::Length::from_units(pt.x.units().checked_add(ox)?);
                pt.y = f_office_units::Length::from_units(pt.y.units().checked_add(oy)?);
            }
        }
        Some(())
    }

    fn play_draw(&mut self, rec: EpRecord<'_>) -> Option<()> {
        self.has_ep_draw = true;
        match rec.kind {
            REC_CLEAR => self.rec_clear(rec.data),
            REC_FILL_RECTS => self.rec_fill_rects(rec.flags, rec.data),
            REC_DRAW_RECTS => self.rec_draw_rects(rec.flags, rec.data),
            REC_FILL_POLYGON => self.rec_fill_polygon(rec.flags, rec.data),
            REC_DRAW_LINES => self.rec_draw_lines(rec.flags, rec.data),
            REC_FILL_ELLIPSE => self.rec_fill_ellipse(rec.flags, rec.data),
            REC_DRAW_ELLIPSE => self.rec_draw_ellipse(rec.flags, rec.data),
            REC_FILL_PATH => self.rec_fill_path(rec.flags, rec.data),
            REC_DRAW_PATH => self.rec_draw_path(rec.flags, rec.data),
            REC_DRAW_IMAGE_POINTS => self.rec_draw_image_points(rec.flags, rec.data),
            REC_DRAW_STRING => self.rec_draw_string(rec.flags, rec.data),
            REC_DRAW_DRIVER_STRING => self.rec_draw_driver_string(rec.flags, rec.data),
            _ => None,
        }
    }

    fn resolve_brush(&self, flags: u16, brush_word: u32) -> Option<Argb> {
        if flags & 0x8000 != 0 {
            return Some(Argb::from_u32(brush_word));
        }
        let id = u8::try_from(brush_word & 0xFF).ok()?;
        let EpObject::Brush(EpBrush::Solid(color)) = self.objects.get(&id)? else {
            return None;
        };
        Some(*color)
    }

    fn resolve_pen(&self, pen_word: u32) -> Option<objects::EpPen> {
        let id = u8::try_from(pen_word & 0xFF).ok()?;
        let EpObject::Pen(pen) = self.objects.get(&id)? else {
            return None;
        };
        Some(pen.clone())
    }

    fn rec_clear(&mut self, data: &[u8]) -> Option<()> {
        let mut cursor = Cursor::new(data);
        let color = cursor.argb()?;
        let r = self.header.frame;
        let rect = EpRect {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        };
        let fig = rect_figure(rect, self.device_to_page());
        let drawings = fill_figures(&[fig], color, FillRule::NonZero)?;
        self.push_clipped(drawings)
    }

    fn rec_fill_rects(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let mut cursor = Cursor::new(data);
        let color = self.resolve_brush(flags, cursor.u32()?)?;
        let count = usize::try_from(cursor.u32()?).ok()?;
        if count > MAX_DRAW_COUNT {
            return None;
        }
        self.budget.take_drawings(count)?;
        let transform = self.world_to_page()?;
        let mut figs = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            let rect = read_rect(&mut cursor, flags)?;
            figs.push(rect_figure(rect, transform));
        }
        let drawings = fill_figures(&figs, color, FillRule::NonZero)?;
        self.push_clipped_uncounted(drawings);
        Some(())
    }

    fn rec_draw_rects(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let pen = self.resolve_pen(u32::from(flags))?;
        let mut cursor = Cursor::new(data);
        let count = usize::try_from(cursor.u32()?).ok()?;
        if count > MAX_DRAW_COUNT {
            return None;
        }
        self.budget.take_drawings(count)?;
        let transform = self.world_to_page()?;
        let mut figs = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            let rect = read_rect(&mut cursor, flags)?;
            figs.push(rect_figure(rect, transform));
        }
        let drawings = self.stroke_with_pen(&figs, &pen, transform)?;
        self.push_clipped_uncounted(drawings);
        Some(())
    }

    fn rec_fill_polygon(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let mut cursor = Cursor::new(data);
        let color = self.resolve_brush(flags, cursor.u32()?)?;
        let count = usize::try_from(cursor.u32()?).ok()?;
        if count > MAX_DRAW_COUNT {
            return None;
        }
        self.budget.take_points(count)?;
        let transform = self.world_to_page()?;
        let points: Vec<Point> = cursor
            .points(count, flags)?
            .into_iter()
            .map(|p| transform.apply(p))
            .collect();
        let fig = EpFigure {
            points,
            closed: true,
        };
        let drawings = fill_figures(&[fig], color, FillRule::EvenOdd)?;
        self.push_clipped(drawings)
    }

    fn rec_draw_lines(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let pen = self.resolve_pen(u32::from(flags))?;
        let mut cursor = Cursor::new(data);
        let count = usize::try_from(cursor.u32()?).ok()?;
        if count > MAX_DRAW_COUNT {
            return None;
        }
        self.budget.take_points(count)?;
        let transform = self.world_to_page()?;
        let points: Vec<Point> = cursor
            .points(count, flags)?
            .into_iter()
            .map(|p| transform.apply(p))
            .collect();
        let fig = EpFigure {
            points,
            closed: flags & 0x2000 != 0,
        };
        let drawings = self.stroke_with_pen(&[fig], &pen, transform)?;
        self.push_clipped(drawings)
    }

    fn rec_fill_ellipse(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let mut cursor = Cursor::new(data);
        let color = self.resolve_brush(flags, cursor.u32()?)?;
        let rect = read_rect(&mut cursor, flags)?;
        let fig = ellipse_figure(rect, self.world_to_page()?)?;
        let drawings = fill_figures(&[fig], color, FillRule::NonZero)?;
        self.push_clipped(drawings)
    }

    fn rec_draw_ellipse(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let pen = self.resolve_pen(u32::from(flags))?;
        let mut cursor = Cursor::new(data);
        let rect = read_rect(&mut cursor, flags)?;
        let transform = self.world_to_page()?;
        let fig = ellipse_figure(rect, transform)?;
        let drawings = self.stroke_with_pen(&[fig], &pen, transform)?;
        self.push_clipped(drawings)
    }

    fn rec_fill_path(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let path_id = u8::try_from(flags & 0x00FF).ok()?;
        let mut cursor = Cursor::new(data);
        let color = self.resolve_brush(flags, cursor.u32()?)?;
        let EpObject::Path(path) = self.objects.get(&path_id)?.clone() else {
            return None;
        };
        self.budget.take_points(path.points.len())?;
        let figs = path_to_figures(&path, self.world_to_page()?)?;
        let drawings = fill_figures(&figs, color, path_fill_rule(path.winding))?;
        self.push_clipped(drawings)
    }

    fn rec_draw_path(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let path_id = u8::try_from(flags & 0x00FF).ok()?;
        let mut cursor = Cursor::new(data);
        let pen = self.resolve_pen(cursor.u32()?)?;
        let EpObject::Path(path) = self.objects.get(&path_id)?.clone() else {
            return None;
        };
        self.budget.take_points(path.points.len())?;
        let transform = self.world_to_page()?;
        let figs = path_to_figures(&path, transform)?;
        let drawings = self.stroke_with_pen(&figs, &pen, transform)?;
        self.push_clipped(drawings)
    }

    /// `DrawImagePoints` (MS-EMFPLUS 2.3.4.9) of a bitmap or an EMF file: its source rectangle in
    /// pixels lands on the parallelogram of three points, the top-left, top-right and
    /// bottom-left corners. Fails closed for another image, a source in other units, another
    /// count of points and an effect, and for an EMF file as [`nested::metafile_drawings`] says.
    fn rec_draw_image_points(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        if flags & FLAG_EFFECT != 0 {
            return None;
        }
        let image_id = u8::try_from(flags & 0x00FF).ok()?;
        let image = self.objects.get(&image_id)?.clone();
        let mut cursor = Cursor::new(data);
        let _attributes = cursor.u32()?;
        if cursor.u32()? != UNIT_PIXEL {
            return None;
        }
        let source = cursor.rect_f()?;
        if cursor.u32()? != 3 {
            return None;
        }
        let transform = self.world_to_page()?;
        let points = cursor.points(3, flags)?;
        let [top_left, top_right, bottom_left] = <[Point; 3]>::try_from(points).ok()?;
        let corners = [top_left, top_right, bottom_left].map(|p| transform.apply(p));
        let drawings = self.image_drawings(&image, source, corners)?;
        self.push_clipped(drawings)
    }

    /// The drawings of a bitmap or an EMF file whose source rectangle lands on the parallelogram
    /// of `corners` on the page; `None` for another object.
    fn image_drawings(
        &mut self,
        image: &EpObject,
        source: EpRect,
        corners: [Point; 3],
    ) -> Option<Vec<Drawing>> {
        match image {
            EpObject::Image(bitmap) => image::image_drawings(bitmap, source, corners),
            EpObject::Metafile(metafile) => {
                nested::metafile_drawings(metafile, source, corners, self.depth, self.budget)
            }
            _ => None,
        }
    }

    /// `DrawString` (MS-EMFPLUS 2.3.4.14) in a plain string format at a point, a layout
    /// rectangle of no size, in an opaque or clear color. Fails closed for a layout box,
    /// another format, a color between opaque and clear and a font that the line cannot take.
    fn rec_draw_string(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let font_id = u8::try_from(flags & 0x00FF).ok()?;
        let EpObject::Font(font) = self.objects.get(&font_id)?.clone() else {
            return None;
        };
        let mut cursor = Cursor::new(data);
        let color = self.resolve_brush(flags, cursor.u32()?)?;
        let format_id = u8::try_from(cursor.u32()?).ok()?;
        let Some(EpObject::StringFormat(EpStringFormat::Plain)) = self.objects.get(&format_id)
        else {
            return None;
        };
        let length = usize::try_from(cursor.u32()?).ok()?;
        let rect = cursor.rect_f()?;
        if rect.w != 0.0 || rect.h != 0.0 || !(color.is_opaque() || color.is_clear()) {
            return None;
        }
        let text = cursor.utf16(length)?;
        if text.is_empty() || color.is_clear() {
            return Some(());
        }
        let at = Point {
            x: rect.x,
            y: rect.y,
        };
        let place = (self.world_to_page()?, self.state.page_unit, self.dpi);
        let line = string::string_line(&font, text, color, at, place)?;
        self.push_clipped(vec![Drawing::Text(line)])
    }

    /// `DrawDriverString` (MS-EMFPLUS 2.3.4.6) of characters that the font's character map
    /// turns into glyphs, each glyph at its own position, in an opaque or clear color. Fails
    /// closed for glyph indices and the record's other options, for a character of two code
    /// units, for a color between opaque and clear and for a font that the glyphs cannot take.
    fn rec_draw_driver_string(&mut self, flags: u16, data: &[u8]) -> Option<()> {
        let font_id = u8::try_from(flags & 0x00FF).ok()?;
        let EpObject::Font(font) = self.objects.get(&font_id)?.clone() else {
            return None;
        };
        let mut cursor = Cursor::new(data);
        let color = self.resolve_brush(flags, cursor.u32()?)?;
        if cursor.u32()? != DRIVER_CMAP_LOOKUP || !(color.is_opaque() || color.is_clear()) {
            return None;
        }
        let (glyphs, matrix) = string::driver_glyphs(&mut cursor)?;
        if color.is_clear() {
            return Some(());
        }
        let place = (self.world_to_page()?, self.state.page_unit, self.dpi);
        let lines = string::driver_lines(&font, &glyphs, (color, matrix), place)?;
        self.push_clipped(lines.into_iter().map(Drawing::Text).collect())
    }

    fn stroke_with_pen(
        &self,
        figs: &[EpFigure],
        pen: &objects::EpPen,
        world_to_page: Affine,
    ) -> Option<Vec<Drawing>> {
        stroke_figures(
            figs,
            pen,
            world_to_page,
            self.device_to_page(),
            self.dpi,
            hairline_units(self.frame, self.header.natural_size),
        )
    }

    fn push_clipped(&mut self, drawings: Vec<Drawing>) -> Option<()> {
        self.budget.take_drawings(drawings.len())?;
        self.push_clipped_uncounted(drawings);
        Some(())
    }

    fn push_clipped_uncounted(&mut self, drawings: Vec<Drawing>) {
        if drawings.is_empty() || self.state.clip_empty {
            return;
        }
        if self.state.clip != self.run_clip {
            self.end_run();
            self.run_clip = self.state.clip.clone();
        }
        self.run.extend(drawings);
    }

    fn end_run(&mut self) {
        let run = std::mem::take(&mut self.run);
        if run.is_empty() {
            return;
        }
        let wrapped = self.run_clip.iter().rev().fold(run, |inner, clip| {
            vec![Drawing::Clipped(Clipped {
                clip: clip.clone(),
                drawings: inner,
            })]
        });
        self.out.extend(wrapped);
    }
}

enum ClipOperand {
    Infinite,
    Empty,
    Outline(GroupClip),
}

fn clip_operand(commands: Vec<PathCommand>, fill_rule: FillRule) -> ClipOperand {
    if f_office_paint::fill_commands(&commands).is_empty() {
        ClipOperand::Empty
    } else {
        ClipOperand::Outline(GroupClip {
            commands,
            fill_rule,
        })
    }
}

fn read_rect(cursor: &mut Cursor<'_>, flags: u16) -> Option<EpRect> {
    if flags & 0x4000 != 0 {
        cursor.rect_i16()
    } else {
        cursor.rect_f()
    }
}

const fn path_fill_rule(winding: bool) -> FillRule {
    if winding {
        FillRule::NonZero
    } else {
        FillRule::EvenOdd
    }
}

#[cfg(test)]
mod tests;
