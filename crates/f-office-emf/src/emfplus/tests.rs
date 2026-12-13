//! Unit tests for MS-EMFPLUS metafile playback (`emfplus`).

use f_office_paint::{FillRule, Item, PathCommand, Rgb};
use f_office_units::Length;

use crate::{Drawing, Frame, FrameSpan, codes, emf};

const EP_VERSION: u32 = 0xDBC0_1002;
const GREEN_ARGB: u32 = 0xFF1E_AA3C;
const BLUE_ARGB: u32 = 0xFF1E_5AD2;
const HALF_BLUE_ARGB: u32 = 0x801E_5AD2;
const CLEAR_ARGB: u32 = 0x001E_5AD2;
const RED_GDI: u32 = 0x0028_28D2;

fn test_frame() -> Frame {
    Frame {
        x: Length::from_units(0),
        y: Length::from_units(0),
        width: Length::from_units(100 * 25_400),
        height: Length::from_units(80 * 25_400),
    }
}

/// Minimal EMF builder for EMF+ unit tests.
struct EmfBuf(Vec<u8>);

impl EmfBuf {
    fn new() -> Self {
        let mut buf = vec![0u8; 88];
        buf[0..4].copy_from_slice(&codes::EMR_HEADER.to_le_bytes());
        buf[4..8].copy_from_slice(&88u32.to_le_bytes());
        // rclBounds = [0, 0, 100, 80]
        for (i, v) in [0i32, 0, 100, 80].into_iter().enumerate() {
            buf[8 + i * 4..12 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        // rclFrame = [0, 0, 2650, 2120] -> 100.0 x 80.0 px @ 1000px/265mm
        for (i, v) in [0i32, 0, 2650, 2120].into_iter().enumerate() {
            buf[24 + i * 4..28 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        buf[40..44].copy_from_slice(&codes::ENHMETA_SIGNATURE.to_le_bytes());
        buf[44..48].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        // szlDevice = (1000, 1000), szlMillimeters = (265, 265)
        buf[72..76].copy_from_slice(&1000i32.to_le_bytes());
        buf[76..80].copy_from_slice(&1000i32.to_le_bytes());
        buf[80..84].copy_from_slice(&265i32.to_le_bytes());
        buf[84..88].copy_from_slice(&265i32.to_le_bytes());
        Self(buf)
    }

    fn record(&mut self, kind: u32, body: &[u8]) {
        let pad = (4 - (body.len() % 4)) % 4;
        let size = u32::try_from(8 + body.len() + pad).expect("record fits");
        self.0.extend_from_slice(&kind.to_le_bytes());
        self.0.extend_from_slice(&size.to_le_bytes());
        self.0.extend_from_slice(body);
        self.0.resize(self.0.len() + pad, 0);
    }

    fn emf_plus(&mut self, ep: &[u8]) {
        let data_size = u32::try_from(4 + ep.len()).expect("ep fits");
        let mut body = Vec::with_capacity(8 + ep.len());
        body.extend_from_slice(&data_size.to_le_bytes());
        body.extend_from_slice(b"EMF+");
        body.extend_from_slice(ep);
        self.record(codes::EMR_COMMENT, &body);
    }

    fn gdi_solid_rect(&mut self, colorref: u32, handle: u32, rect: [i32; 4]) {
        // EMR_CREATEBRUSHINDIRECT
        let mut brush = Vec::with_capacity(16);
        brush.extend_from_slice(&handle.to_le_bytes());
        brush.extend_from_slice(&codes::BS_SOLID.to_le_bytes());
        brush.extend_from_slice(&colorref.to_le_bytes());
        brush.extend_from_slice(&0u32.to_le_bytes());
        self.record(codes::EMR_CREATEBRUSHINDIRECT, &brush);
        self.record(codes::EMR_SELECTOBJECT, &handle.to_le_bytes());
        self.record(codes::EMR_SELECTOBJECT, &codes::NULL_PEN.to_le_bytes());
        let mut r = Vec::with_capacity(16);
        for v in rect {
            r.extend_from_slice(&v.to_le_bytes());
        }
        self.record(codes::EMR_RECTANGLE, &r);
    }

    fn finish(mut self) -> Vec<u8> {
        self.record(codes::EMR_EOF, &[0; 12]);
        let bytes = u32::try_from(self.0.len()).expect("file fits");
        self.0[48..52].copy_from_slice(&bytes.to_le_bytes());
        self.0
    }
}

#[derive(Default)]
struct EpBuf(Vec<u8>);

impl EpBuf {
    fn rec(&mut self, kind: u16, flags: u16, data: &[u8]) {
        let pad = (4 - (data.len() % 4)) % 4;
        let data_size = u32::try_from(data.len()).expect("data fits");
        let size = 12 + data_size + u32::try_from(pad).expect("pad fits");
        self.0.extend_from_slice(&kind.to_le_bytes());
        self.0.extend_from_slice(&flags.to_le_bytes());
        self.0.extend_from_slice(&size.to_le_bytes());
        self.0.extend_from_slice(&data_size.to_le_bytes());
        self.0.extend_from_slice(data);
        self.0.resize(self.0.len() + pad, 0);
    }

    fn header(&mut self) {
        let mut d = Vec::new();
        for w in [EP_VERSION, 1, 96, 96] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        self.rec(0x4001, 1, &d);
    }

    fn eof(&mut self) {
        self.rec(0x4002, 0, &[]);
    }

    fn solid_brush(&mut self, id: u8, argb: u32) {
        let mut d = Vec::new();
        for w in [EP_VERSION, 0, argb] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        self.rec(0x4008, (1 << 8) | u16::from(id), &d);
    }

    fn solid_pen(&mut self, id: u8, width: f32, argb: u32) {
        let mut d = Vec::new();
        for w in [EP_VERSION, 0, 0, 0] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        d.extend_from_slice(&width.to_le_bytes());
        for w in [EP_VERSION, 0, argb] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        self.rec(0x4008, (2 << 8) | u16::from(id), &d);
    }

    fn fill_rect_inline(&mut self, argb: u32, r: [f32; 4]) {
        let mut d = Vec::new();
        d.extend_from_slice(&argb.to_le_bytes());
        d.extend_from_slice(&1u32.to_le_bytes());
        for v in r {
            d.extend_from_slice(&v.to_le_bytes());
        }
        self.rec(0x400A, 0x8000, &d);
    }

    fn fill_rect_brush_i16(&mut self, brush_id: u32, r: [i16; 4]) {
        let mut d = Vec::new();
        d.extend_from_slice(&brush_id.to_le_bytes());
        d.extend_from_slice(&1u32.to_le_bytes());
        for v in r {
            d.extend_from_slice(&v.to_le_bytes());
        }
        self.rec(0x400A, 0x4000, &d);
    }

    /// An image object of a bitmap of `width` by `height` opaque white pixels of 32 bits.
    fn bitmap_image(&mut self, id: u8, width: u32, height: u32) {
        let mut d = Vec::new();
        for w in [EP_VERSION, 1, width, height, width * 4, 0x0026_200A, 0] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        let bytes = usize::try_from(width * height * 4).expect("pixels fit");
        d.resize(d.len() + bytes, 0xFF);
        self.rec(0x4008, (5 << 8) | u16::from(id), &d);
    }

    /// An image object of an EMF file of the metafile type `kind` (MS-EMFPLUS 2.1.1.21).
    fn metafile_image(&mut self, id: u8, kind: u32, file: &[u8]) {
        let mut d = Vec::new();
        let size = u32::try_from(file.len()).expect("the file fits");
        for w in [EP_VERSION, 2, kind, size] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        d.extend_from_slice(file);
        self.rec(0x4008, (5 << 8) | u16::from(id), &d);
    }

    /// `DrawImagePoints` of image `id` from `source` in pixels, with no image attributes.
    fn draw_image_points(&mut self, id: u8, source: [f32; 4], points: [(f32, f32); 3]) {
        let mut d = Vec::new();
        d.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        d.extend_from_slice(&2u32.to_le_bytes());
        for v in source {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&3u32.to_le_bytes());
        for (x, y) in points {
            d.extend_from_slice(&x.to_le_bytes());
            d.extend_from_slice(&y.to_le_bytes());
        }
        self.rec(0x401B, u16::from(id), &d);
    }

    /// A font object of an em of `em` in `unit`, with the style flags `style`.
    fn font(&mut self, id: u8, (em, unit): (f32, u32), style: u32, family: &str) {
        let units: Vec<u16> = family.encode_utf16().collect();
        let mut d = Vec::new();
        d.extend_from_slice(&EP_VERSION.to_le_bytes());
        d.extend_from_slice(&em.to_le_bytes());
        let length = u32::try_from(units.len()).expect("the name fits");
        for w in [unit, style, 0, length] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        for unit in units {
            d.extend_from_slice(&unit.to_le_bytes());
        }
        self.rec(0x4008, (6 << 8) | u16::from(id), &d);
    }

    /// A string format object of the flags `flags` and the alignment `alignment`, otherwise
    /// as the generic typographic format: near line alignment, no margins, a tracking of 1.
    fn string_format(&mut self, id: u8, flags: u32, alignment: u32) {
        let mut d = Vec::new();
        for w in [EP_VERSION, flags, 0, alignment, 0, 0, 0] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        d.extend_from_slice(&0.0f32.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        for v in [0.0f32, 0.0, 1.0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        for w in [0u32, 0, 0] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        self.rec(0x4008, (7 << 8) | u16::from(id), &d);
    }

    /// `DrawString` of `text` in font `font` and color `argb` with format `format`, laid out in
    /// the rectangle `layout`.
    fn draw_string(&mut self, (font, format): (u8, u32), argb: u32, layout: [f32; 4], text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut d = Vec::new();
        let length = u32::try_from(units.len()).expect("the text fits");
        for w in [argb, format, length] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        for v in layout {
            d.extend_from_slice(&v.to_le_bytes());
        }
        for unit in units {
            d.extend_from_slice(&unit.to_le_bytes());
        }
        self.rec(0x401C, 0x8000 | u16::from(font), &d);
    }

    /// `DrawDriverString` in font `font` and color `argb` with the options `options`: each
    /// character or glyph index with its position, and the matrix or none.
    fn draw_driver_string(
        &mut self,
        (font, argb, options): (u8, u32, u32),
        glyphs: &[(u16, [f32; 2])],
        matrix: Option<[f32; 6]>,
    ) {
        let count = u32::try_from(glyphs.len()).expect("the glyphs fit");
        let mut d = Vec::new();
        for w in [argb, options, u32::from(matrix.is_some()), count] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        for (unit, _) in glyphs {
            d.extend_from_slice(&unit.to_le_bytes());
        }
        for v in glyphs.iter().flat_map(|(_, at)| at) {
            d.extend_from_slice(&v.to_le_bytes());
        }
        for v in matrix.iter().flatten() {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.resize(d.len().next_multiple_of(4), 0);
        self.rec(0x4036, 0x8000 | u16::from(font), &d);
    }

    fn draw_rect(&mut self, pen_id: u8, r: [f32; 4]) {
        let mut d = Vec::new();
        d.extend_from_slice(&1u32.to_le_bytes());
        for v in r {
            d.extend_from_slice(&v.to_le_bytes());
        }
        self.rec(0x400B, u16::from(pen_id), &d);
    }
}

fn wrap_dual(ep: &EpBuf) -> Vec<u8> {
    let mut file = EmfBuf::new();
    let mut hdr = EpBuf::default();
    hdr.header();
    file.emf_plus(&hdr.0);
    file.emf_plus(&ep.0);
    file.gdi_solid_rect(RED_GDI, 1, [0, 0, 100, 80]);
    let mut eof = EpBuf::default();
    eof.eof();
    file.emf_plus(&eof.0);
    file.finish()
}

fn path_color(drawing: &Drawing) -> Option<Rgb> {
    match drawing {
        Drawing::Item(Item::Path(p)) => Some(p.color),
        _ => None,
    }
}

#[test]
fn plays_fill_and_draw_rects_and_ignores_dual_gdi_fallback() {
    let mut ep = EpBuf::default();
    ep.solid_brush(0, BLUE_ARGB);
    ep.solid_pen(1, 2.0, GREEN_ARGB);
    ep.fill_rect_inline(GREEN_ARGB, [10.0, 10.0, 40.0, 30.0]);
    ep.fill_rect_brush_i16(0, [20, 20, 30, 20]);
    ep.draw_rect(1, [10.0, 10.0, 40.0, 30.0]);
    let file = wrap_dual(&ep);

    let drawings = emf::play_with_span(&file, test_frame(), FrameSpan::InclusivePlain)
        .expect("emf+ plays")
        .value;
    let green = Some(Rgb {
        r: 30,
        g: 170,
        b: 60,
    });
    let blue = Some(Rgb {
        r: 30,
        g: 90,
        b: 210,
    });
    let colors: Vec<_> = drawings.iter().map(path_color).collect();
    assert_eq!(colors, vec![green, blue, green]);
}

#[test]
fn plays_path_with_bezier_winding_and_rle_types() {
    let mut ep = EpBuf::default();
    ep.solid_pen(1, 2.0, BLUE_ARGB);
    // Compressed i16 + Winding (0x2000) + RLE (0x1000) = 0x7000
    let mut pdata = Vec::new();
    for w in [EP_VERSION, 5u32, 0x7000u32] {
        pdata.extend_from_slice(&w.to_le_bytes());
    }
    for (x, y) in [(10i16, 10i16), (20, 0), (40, 0), (50, 10), (50, 40)] {
        pdata.extend_from_slice(&x.to_le_bytes());
        pdata.extend_from_slice(&y.to_le_bytes());
    }
    // RLE: 1x Start(0x00), 3x Bezier(0x03), 1x CloseLine(0x81)
    pdata.extend_from_slice(&[1, 0x00, 3, 0x03, 1, 0x81]);
    ep.rec(0x4008, 3 << 8, &pdata);
    ep.rec(0x4014, 0x8000, &GREEN_ARGB.to_le_bytes());
    ep.rec(0x4015, 0, &1u32.to_le_bytes());

    let file = wrap_dual(&ep);
    let drawings = emf::play(&file, test_frame()).expect("path plays").value;
    assert_eq!(drawings.len(), 2);
    assert!(matches!(
        &drawings[0],
        Drawing::Item(Item::Path(p)) if p.fill_rule == FillRule::NonZero
    ));
}

#[test]
fn clear_argb_emits_nothing_and_semi_transparent_argb_fails_closed() {
    let mut clear_ep = EpBuf::default();
    clear_ep.fill_rect_inline(CLEAR_ARGB, [0.0, 0.0, 20.0, 20.0]);
    clear_ep.fill_rect_inline(GREEN_ARGB, [10.0, 10.0, 40.0, 30.0]);
    let clear_file = wrap_dual(&clear_ep);
    let drawings = emf::play(&clear_file, test_frame())
        .expect("clear plays")
        .value;
    assert_eq!(drawings.len(), 1);

    let mut semi_ep = EpBuf::default();
    semi_ep.fill_rect_inline(HALF_BLUE_ARGB, [10.0, 10.0, 40.0, 30.0]);
    let semi_file = wrap_dual(&semi_ep);
    assert!(super::try_play(&semi_file, test_frame()).is_none());
}

#[test]
fn transforms_save_restore_and_clips_apply_in_order() {
    let mut ep = EpBuf::default();
    // SetPageTransform UnitPoint (3), scale 1.0
    ep.rec(0x4030, 3, &1.0f32.to_le_bytes());
    // SetWorldTransform translate(10, 5)
    let mut m = Vec::new();
    for v in [1.0f32, 0.0, 0.0, 1.0, 10.0, 5.0] {
        m.extend_from_slice(&v.to_le_bytes());
    }
    ep.rec(0x402A, 0, &m);
    // Save(1)
    ep.rec(0x4025, 0, &1u32.to_le_bytes());
    // SetClipRect Replace (0)
    let mut r = Vec::new();
    for v in [0.0f32, 0.0, 30.0, 20.0] {
        r.extend_from_slice(&v.to_le_bytes());
    }
    ep.rec(0x4032, 0, &r);
    // TranslateWorldTransform PostMultiply (0x2000)
    let mut t = Vec::new();
    t.extend_from_slice(&5.0f32.to_le_bytes());
    t.extend_from_slice(&5.0f32.to_le_bytes());
    ep.rec(0x402D, 0x2000, &t);
    ep.fill_rect_inline(GREEN_ARGB, [0.0, 0.0, 40.0, 40.0]);
    // Restore(1) restores unclipped state
    ep.rec(0x4026, 0, &1u32.to_le_bytes());
    ep.fill_rect_inline(BLUE_ARGB, [0.0, 0.0, 10.0, 10.0]);

    let file = wrap_dual(&ep);
    let drawings = emf::play(&file, test_frame())
        .expect("transforms play")
        .value;
    assert_eq!(drawings.len(), 2);
    assert!(matches!(&drawings[0], Drawing::Clipped(_)));
    assert!(matches!(&drawings[1], Drawing::Item(Item::Path(_))));
}

#[test]
fn continued_path_object_reassembles_across_chunks() {
    let mut obj = Vec::new();
    obj.extend_from_slice(&EP_VERSION.to_le_bytes());
    obj.extend_from_slice(&3u32.to_le_bytes()); // 3 points
    obj.extend_from_slice(&0u32.to_le_bytes()); // float points, plain types
    for (x, y) in [(10.0f32, 10.0f32), (80.0, 10.0), (45.0, 60.0)] {
        obj.extend_from_slice(&x.to_le_bytes());
        obj.extend_from_slice(&y.to_le_bytes());
    }
    obj.extend_from_slice(&[0x00, 0x01, 0x81]);
    let total = u32::try_from(obj.len()).expect("fits");

    let mut ep = EpBuf::default();
    let mut c1 = total.to_le_bytes().to_vec();
    c1.extend_from_slice(&obj[..20]);
    let mut c2 = total.to_le_bytes().to_vec();
    c2.extend_from_slice(&obj[20..]);
    // Both chunks carry continuation bit 0x8000, matching Microsoft GDI+ streams.
    ep.rec(0x4008, 0x8000 | (3 << 8), &c1);
    ep.rec(0x4008, 0x8000 | (3 << 8), &c2);
    ep.rec(0x4014, 0x8000, &GREEN_ARGB.to_le_bytes());

    let file = wrap_dual(&ep);
    let drawings = super::try_play(&file, test_frame())
        .expect("continued path plays")
        .value;
    assert_eq!(drawings.len(), 1);
    assert_eq!(
        path_color(&drawings[0]),
        Some(Rgb {
            r: 30,
            g: 170,
            b: 60
        })
    );
}

#[test]
fn fails_closed_to_gdi_for_get_dc_draw_image_and_unsupported_records() {
    let state_only = wrap_dual(&EpBuf::default());
    assert!(super::try_play(&state_only, test_frame()).is_none());
    let gdi = emf::play(&state_only, test_frame())
        .expect("gdi fallback")
        .value;
    assert_eq!(
        gdi.first().and_then(path_color),
        Some(Rgb {
            r: 210,
            g: 40,
            b: 40
        })
    );

    let mut with_text = EpBuf::default();
    with_text.fill_rect_inline(GREEN_ARGB, [10.0, 10.0, 20.0, 20.0]);
    with_text.rec(0x401C, 0, &[0; 24]);
    assert!(super::try_play(&wrap_dual(&with_text), test_frame()).is_none());

    let mut with_get_dc = EpBuf::default();
    with_get_dc.fill_rect_inline(GREEN_ARGB, [10.0, 10.0, 20.0, 20.0]);
    with_get_dc.rec(0x4004, 0, &[]);
    assert!(super::try_play(&wrap_dual(&with_get_dc), test_frame()).is_none());

    let mut with_image = EpBuf::default();
    with_image.fill_rect_inline(GREEN_ARGB, [10.0, 10.0, 20.0, 20.0]);
    with_image.rec(0x4008, 5 << 8, &[0; 28]);
    assert!(super::try_play(&wrap_dual(&with_image), test_frame()).is_none());
}

#[test]
fn gdi_records_stand_in_only_beside_emf_plus_records_that_draw_outside_get_dc_sections() {
    // EMF+ records that draw, and a GDI rectangle after them: the rectangle stands in.
    let mut drawing = EpBuf::default();
    drawing.fill_rect_inline(GREEN_ARGB, [10.0, 10.0, 20.0, 20.0]);
    assert!(super::gdi_stands_in(&wrap_dual(&drawing)));
    // The same rectangle in the section that a GetDC record opens: Word draws it.
    let mut section = EpBuf::default();
    section.fill_rect_inline(GREEN_ARGB, [10.0, 10.0, 20.0, 20.0]);
    section.rec(0x4004, 0, &[]);
    assert!(!super::gdi_stands_in(&wrap_dual(&section)));
    // EMF+ records that draw nothing: Word draws the GDI records.
    assert!(!super::gdi_stands_in(&wrap_dual(&EpBuf::default())));
    // A drawing record that this player does not play counts too.
    let mut unplayed = EpBuf::default();
    unplayed.rec(0x4019, 0, &[0; 8]);
    assert!(super::gdi_stands_in(&wrap_dual(&unplayed)));
}

#[test]
fn empty_region_clip_suppresses_drawings_without_empty_group_clip() {
    let mut ep = EpBuf::default();
    let mut reg = Vec::new();
    reg.extend_from_slice(&EP_VERSION.to_le_bytes());
    reg.extend_from_slice(&0u32.to_le_bytes()); // node_count = 0
    reg.extend_from_slice(&0x1000_0002u32.to_le_bytes()); // RegionNodeDataTypeEmpty
    ep.rec(0x4008, 4 << 8, &reg);
    ep.rec(0x4034, 0, &[]); // SetClipRegion id=0, mode=Replace
    ep.fill_rect_inline(GREEN_ARGB, [10.0, 10.0, 50.0, 40.0]);
    ep.rec(0x4031, 0, &[]); // ResetClip
    ep.fill_rect_inline(GREEN_ARGB, [20.0, 20.0, 30.0, 20.0]);

    let file = wrap_dual(&ep);
    let drawings = super::try_play(&file, test_frame())
        .expect("empty region plays")
        .value;
    // Only the post-ResetClip rect survives, unclipped.
    assert_eq!(drawings.len(), 1);
    assert!(matches!(drawings[0], Drawing::Item(_)));
}

/// The box of the one image that a bitmap of 4 by 3 pixels from `source` draws on the
/// destination (10, 10), (90, 10), (10, 70), and the box of its clip, in units.
fn image_boxes(source: [f32; 4]) -> ([i64; 4], Option<[i64; 4]>) {
    let mut ep = EpBuf::default();
    ep.bitmap_image(0, 4, 3);
    ep.draw_image_points(0, source, [(10.0, 10.0), (90.0, 10.0), (10.0, 70.0)]);
    let drawings = super::try_play(&wrap_dual(&ep), test_frame())
        .expect("the image plays")
        .value;
    let [Drawing::Item(Item::Image(image))] = drawings.as_slice() else {
        panic!("one image item, not {drawings:?}");
    };
    let place = [image.x, image.y, image.width, image.height].map(Length::units);
    let clip = image
        .clip
        .map(|clip| [clip.x, clip.y, clip.width, clip.height].map(Length::units));
    (place, clip)
}

/// A box in units as numbers, for the arithmetic of shares of it.
fn as_numbers(units: [i64; 4]) -> [f64; 4] {
    units.map(|value| f64::from(i32::try_from(value).expect("a box of the tests fits")))
}

/// Whether two boxes in units, as numbers, agree within a few units of rounding.
fn near_numbers(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 4.0)
}

/// Whether two boxes in units agree within a few units of rounding.
fn near(a: [i64; 4], b: [i64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 4)
}

/// The box of the destination, which the whole bitmap takes with no clip, in units.
fn destination() -> [i64; 4] {
    let (destination, clip) = image_boxes([0.0, 0.0, 4.0, 3.0]);
    assert_eq!(clip, None);
    destination
}

#[test]
fn draw_image_points_takes_a_source_of_the_whole_bitmap_whole() {
    let destination = destination();
    // A source half a pixel before the bitmap, or less than 1.5 pixels before it or half a
    // pixel past it with a length of less than a pixel more than the bitmap's, takes the whole
    // bitmap, on the destination and with no clip, and so does a source inside the bitmap whose
    // whole pixels pass the bitmap's end and move back.
    for source in [
        [-0.5, -0.5, 4.0, 3.0],
        [-0.25, -0.75, 4.0, 3.0],
        [-1.05, 0.0, 4.0, 3.0],
        [0.4, 0.0, 4.0, 3.0],
        [0.5, 0.0, 3.5, 3.0],
        [-1.45, 0.0, 4.9, 3.0],
        [0.2, 0.0, 4.4, 3.0],
    ] {
        let (place, clip) = image_boxes(source);
        assert!(near(place, destination), "{source:?}: {place:?}");
        assert_eq!(clip, None, "{source:?}");
    }
}

#[test]
fn draw_image_points_takes_whole_pixels_of_a_source_inside_the_bitmap() {
    let destination = destination();
    let [left, top, width, height] = destination;
    // The start rounds to the nearest pixel, a half up, and so does the length: columns 0 and
    // 1 of (0.3, 2.4), rows 1 and 2 of (0.6, 1.8), and columns 1 and 2 of (0.5, 2).
    for (source, [column, row, columns, rows]) in [
        ([0.3, 0.6, 2.4, 1.8], [0, 1, 2, 2]),
        ([0.5, 0.5, 2.0, 1.0], [1, 1, 2, 1]),
    ] {
        let (place, clip) = image_boxes(source);
        let expected = [
            left - width * column / columns,
            top - height * row / rows,
            width * 4 / columns,
            height * 3 / rows,
        ];
        assert!(
            near(place, expected),
            "{source:?}: {place:?} against {expected:?}"
        );
        assert!(
            clip.is_some_and(|clip| near(clip, destination)),
            "{source:?}"
        );
    }
}

#[test]
fn draw_image_points_cuts_any_other_source_at_the_bitmap() {
    let destination = destination();
    // A source past the bitmap that is not of the whole bitmap is cut at the bitmap's edges on
    // both sides, and the destination's by the same shares: (-1.6, -1.2, 4, 3) takes columns 0
    // and 1 and rows 0 and 1 on the destination from 0.4 of its width and height, (2.2, 1.3, 4, 3)
    // columns 2 and 3 and rows 1 and 2 on 0.45 of its width and 1.7 of 3 parts of its height,
    // (0.95, 0, 4, 3) columns 1 to 3 on 3.05 of 4 parts of its width, (-1.5, -0.6, 4, 3)
    // columns 0 to 2 and rows 0 and 1 from 1.5 of 4 parts of its width and 0.2 of its height,
    // (0.7, 0, 3.6, 3), whose pixels 1 to 5 pass the bitmap, columns 1 to 3 on 3.3 of 3.6
    // parts of its width, (1.2, 0, 3.4, 3), whose pixels 1 to 4 do not, columns 1 to 3 on 2.8 of
    // 3.4 parts, and (0, -1.3, 4, 4), a pixel longer than the bitmap, all rows from 1.3 of 4
    // parts of its height.
    let [left, top, width, height] = as_numbers(destination);
    for (source, [from_x, from_y, to_x, to_y], [column, row, columns, rows]) in [
        (
            [-1.6, -1.2, 4.0, 3.0],
            [0.4, 0.4, 1.0, 1.0],
            [0.0, 0.0, 2.0, 2.0],
        ),
        (
            [2.2, 1.3, 4.0, 3.0],
            [0.0, 0.0, 0.45, 1.7 / 3.0],
            [2.0, 1.0, 2.0, 2.0],
        ),
        (
            [0.95, 0.0, 4.0, 3.0],
            [0.0, 0.0, 3.05 / 4.0, 1.0],
            [1.0, 0.0, 3.0, 3.0],
        ),
        (
            [-1.5, -0.6, 4.0, 3.0],
            [1.5 / 4.0, 0.2, 1.0, 1.0],
            [0.0, 0.0, 3.0, 2.0],
        ),
        (
            [0.7, 0.0, 3.6, 3.0],
            [0.0, 0.0, 3.3 / 3.6, 1.0],
            [1.0, 0.0, 3.0, 3.0],
        ),
        (
            [1.2, 0.0, 3.4, 3.0],
            [0.0, 0.0, 2.8 / 3.4, 1.0],
            [1.0, 0.0, 3.0, 3.0],
        ),
        (
            [0.0, -1.3, 4.0, 4.0],
            [0.0, 1.3 / 4.0, 1.0, 1.0],
            [0.0, 0.0, 4.0, 3.0],
        ),
    ] {
        let (place, clip) = image_boxes(source);
        let shown = [
            left + from_x * width,
            top + from_y * height,
            (to_x - from_x) * width,
            (to_y - from_y) * height,
        ];
        let (pixel_x, pixel_y) = (shown[2] / columns, shown[3] / rows);
        let expected = [
            shown[0] - column * pixel_x,
            shown[1] - row * pixel_y,
            4.0 * pixel_x,
            3.0 * pixel_y,
        ];
        assert!(
            near_numbers(as_numbers(place), expected),
            "{source:?}: {place:?} against {expected:?}"
        );
        // The whole bitmap lies on what is left of the destination and needs no clip.
        let clip = clip.map(as_numbers);
        assert_eq!(clip.is_none(), columns >= 4.0 && rows >= 3.0, "{source:?}");
        assert!(
            clip.is_none_or(|clip| near_numbers(clip, shown)),
            "{source:?}: {clip:?}"
        );
    }
}

/// The generic typographic format's flags: no fit to the black box, the line limit, no clip.
const TYPOGRAPHIC_FLAGS: u32 = 0x6004;

/// The line of text and the first corner and height of the rectangle of a stream that fills
/// a 20 by 20 rectangle at (10.5, 30.25) and draws a string at that corner, in units.
fn line_beside_rectangle(ep: &mut EpBuf) -> (crate::Text, (i64, i64), i64) {
    ep.fill_rect_inline(GREEN_ARGB, [10.5, 30.25, 20.0, 20.0]);
    ep.draw_string((1, 2), BLUE_ARGB, [10.5, 30.25, 0.0, 0.0], "Ab");
    let drawings = super::try_play(&wrap_dual(ep), test_frame())
        .expect("the string plays")
        .value;
    let [Drawing::Item(Item::Path(rectangle)), Drawing::Text(line)] = drawings.as_slice() else {
        panic!("a rectangle and a line, not {drawings:?}");
    };
    let corners: Vec<(i64, i64)> = rectangle
        .commands
        .iter()
        .flat_map(f_office_paint::PathCommand::points)
        .map(|point| (point.x.units(), point.y.units()))
        .collect();
    let corner = corners
        .iter()
        .copied()
        .min()
        .expect("the rectangle has corners");
    let bottom = corners
        .iter()
        .map(|&(_, y)| y)
        .max()
        .expect("the rectangle has corners");
    (line.clone(), corner, bottom - corner.1)
}

/// Whether a line steps its glyphs at an em within a unit of rounding of `units`, and draws
/// them at that em over 1.03.
fn em_near(line: &crate::Text, units: i64) -> bool {
    let drawn = (units * 100 + 51) / 103;
    matches!(line.spacing, crate::Spacing::Shaped { step_em } if (step_em - units).abs() <= 1)
        && matches!(line.height, crate::FontHeight::Em(em) if (em - drawn).abs() <= 1)
}

#[test]
fn draw_string_lays_a_plain_line_out_at_its_point() {
    let mut ep = EpBuf::default();
    ep.font(1, (20.0, 2), 0x1, "Arial");
    ep.string_format(2, TYPOGRAPHIC_FLAGS, 0);
    let (line, corner, height) = line_beside_rectangle(&mut ep);
    assert_eq!(
        (
            line.text.as_str(),
            line.face.as_str(),
            line.weight,
            line.italic
        ),
        ("Ab", "Arial", 700, false)
    );
    let blue = Rgb {
        r: 30,
        g: 90,
        b: 210,
    };
    assert_eq!((line.color, (line.x, line.y)), (blue, corner));
    // The em takes the scale across the baseline, and the turn stretches along it alone. The
    // glyphs step at the em and are drawn at the em over 1.03.
    assert!(em_near(&line, height), "{line:?} against {height}");
    let turn = line.turn.expect("the canvas stretches the line");
    assert_eq!((turn.xy, turn.yx, turn.yy), (0, 0, crate::Turn::SCALE));
    assert_eq!(
        (
            line.align.vertical,
            line.align.horizontal,
            line.logical_height
        ),
        (crate::Vertical::WinTop, crate::Horizontal::Left, None)
    );
}

#[test]
fn draw_string_takes_the_page_scale_on_a_font_of_another_unit() {
    let mut ep = EpBuf::default();
    // Page unit pixel at half scale; a font of 15 points is 20 pixels at 96 dpi.
    ep.rec(0x4030, 2, &0.5f32.to_le_bytes());
    ep.font(1, (15.0, 3), 0, "Arial");
    ep.string_format(2, TYPOGRAPHIC_FLAGS, 0);
    let (line, corner, height) = line_beside_rectangle(&mut ep);
    assert_eq!((line.x, line.y), corner);
    assert!(em_near(&line, height), "{line:?} against {height}");
}

#[test]
fn draw_string_turns_with_the_world() {
    let mut ep = EpBuf::default();
    let mut m = Vec::new();
    for v in [0.0f32, 1.0, -1.0, 0.0, 60.0, 0.0] {
        m.extend_from_slice(&v.to_le_bytes());
    }
    ep.rec(0x402A, 0, &m);
    ep.font(1, (20.0, 0), 0, "Arial");
    ep.string_format(2, TYPOGRAPHIC_FLAGS, 0);
    let (line, corner, _) = line_beside_rectangle(&mut ep);
    // A quarter turn: the line runs down the page and its glyphs' tops face right.
    let turn = line.turn.expect("the world turns the line");
    assert_eq!((turn.xx, turn.yy), (0, 0));
    assert!(turn.yx > 0 && turn.xy < 0);
    // The rectangle's corner of least x and y is its corner at the layout point's x axis.
    assert!((line.y - corner.1).abs() <= 1);
}

#[test]
fn draw_string_fails_closed_for_layouts_and_fonts_that_it_does_not_lay_out() {
    let plays = |style: u32, alignment: u32, layout: [f32; 4], argb: u32| {
        let mut ep = EpBuf::default();
        ep.font(1, (20.0, 2), style, "Arial");
        ep.string_format(2, TYPOGRAPHIC_FLAGS, alignment);
        ep.draw_string((1, 2), argb, layout, "Ab");
        super::try_play(&wrap_dual(&ep), test_frame()).is_some()
    };
    let point = [10.0, 10.0, 0.0, 0.0];
    assert!(plays(0, 0, point, BLUE_ARGB));
    assert!(!plays(0, 1, point, BLUE_ARGB), "a centered format");
    assert!(
        !plays(0, 0, [10.0, 10.0, 50.0, 20.0], BLUE_ARGB),
        "a layout box"
    );
    assert!(!plays(0x4, 0, point, BLUE_ARGB), "an underlined font");
    assert!(
        !plays(0, 0, point, HALF_BLUE_ARGB),
        "a color between opaque and clear"
    );
}

/// The lines of text and the first corner and height of the rectangle of a stream that fills a
/// 20 by 20 rectangle at (10.5, 30.25) and draws an Arial font of 20 pixels by the
/// `DrawDriverString` records of `glyphs`, each with the matrix `matrix`, in units.
fn driver_lines(
    glyphs: &[&[(u16, [f32; 2])]],
    matrix: Option<[f32; 6]>,
) -> (Vec<crate::Text>, (i64, i64), i64) {
    let mut ep = EpBuf::default();
    ep.font(1, (20.0, 2), 0, "Arial");
    ep.fill_rect_inline(GREEN_ARGB, [10.5, 30.25, 20.0, 20.0]);
    for record in glyphs {
        ep.draw_driver_string((1, BLUE_ARGB, 1), record, matrix);
    }
    let drawings = super::try_play(&wrap_dual(&ep), test_frame())
        .expect("the glyphs play")
        .value;
    let Some((Drawing::Item(Item::Path(rectangle)), texts)) = drawings.split_first() else {
        panic!("a rectangle first, not {drawings:?}");
    };
    let lines = texts
        .iter()
        .map(|drawing| match drawing {
            Drawing::Text(line) => line.clone(),
            other => panic!("a line, not {other:?}"),
        })
        .collect();
    let points: Vec<(i64, i64)> = rectangle
        .commands
        .iter()
        .flat_map(f_office_paint::PathCommand::points)
        .map(|point| (point.x.units(), point.y.units()))
        .collect();
    let corner = points
        .iter()
        .copied()
        .min()
        .expect("the rectangle has corners");
    let bottom = points
        .iter()
        .map(|&(_, y)| y)
        .max()
        .expect("the rectangle has corners");
    (lines, corner, bottom - corner.1)
}

/// The characters "A", "b" and "c", the first at the rectangle's corner.
const A_B_C: [(u16, [f32; 2]); 3] = [
    (0x41, [10.5, 30.25]),
    (0x62, [22.5, 30.25]),
    (0x63, [30.5, 30.25]),
];

#[test]
fn draw_driver_string_puts_each_glyph_at_its_position_at_the_em() {
    let (lines, corner, height) = driver_lines(&[&A_B_C], Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
    let [line] = lines.as_slice() else {
        panic!("one line, not {lines:?}");
    };
    assert_eq!((line.text.as_str(), line.face.as_str()), ("Abc", "Arial"));
    // The first glyph's origin on the baseline lies at its position; the glyphs are drawn at
    // the em of 20 world units, as tall as the rectangle, and step to the next positions,
    // 12 and 8 world units on.
    assert_eq!((line.x, line.y), corner);
    assert_eq!(
        (line.align.vertical, line.align.horizontal),
        (crate::Vertical::Baseline, crate::Horizontal::Left)
    );
    assert!(matches!(line.height, crate::FontHeight::Em(em) if (em - height).abs() <= 1));
    assert!(
        steps_near(line, height, [12, 8]),
        "{line:?} against {height}"
    );
}

/// Whether a line of an em `height` steps its glyphs by `world` units of a world of 20 units to
/// that em, within a unit of rounding each.
fn steps_near(line: &crate::Text, height: i64, world: [i64; 2]) -> bool {
    let crate::Spacing::Given(advances) = &line.spacing else {
        return false;
    };
    advances.len() == world.len()
        && advances
            .iter()
            .zip(world)
            .all(|(advance, units)| (advance * 20 - height * units).abs() <= 20)
}

#[test]
fn draw_driver_string_draws_the_same_without_a_matrix_and_glyph_by_glyph() {
    let (lines, ..) = driver_lines(&[&A_B_C], Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
    let (bare, ..) = driver_lines(&[&A_B_C], None);
    assert_eq!(bare, lines);
    let singles: Vec<&[(u16, [f32; 2])]> = A_B_C.chunks(1).collect();
    let (each, ..) = driver_lines(&singles, None);
    assert_eq!(each.len(), 3);
    assert!(
        each.iter()
            .zip(&A_B_C)
            .all(|(line, (unit, _))| line.text.chars().eq(char::from_u32(u32::from(*unit))))
    );
}

#[test]
fn draw_driver_string_starts_a_line_on_each_baseline() {
    let steps = [
        (0x41, [10.5, 30.25]),
        (0x62, [22.5, 30.25]),
        (0x63, [30.5, 33.0]),
    ];
    let (lines, corner, _) = driver_lines(&[&steps], None);
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, ["Ab", "c"]);
    assert_eq!(lines.first().map(|line| (line.x, line.y)), Some(corner));
    assert!(lines.last().is_some_and(|line| line.y > corner.1));
}

#[test]
fn draw_driver_string_lays_the_glyphs_on_the_baseline_that_the_matrix_turns() {
    // A turn whose cosine is 0.8: one line from the first position, whose glyphs lie at the
    // page x of their positions on the turned baseline, so that they step along it by the steps
    // across over the cosine, 15 and 10 world units.
    let (lines, corner, _) = driver_lines(&[&A_B_C], Some([0.8, 0.6, -0.6, 0.8, 0.0, 0.0]));
    let [line] = lines.as_slice() else {
        panic!("one line, not {lines:?}");
    };
    assert_eq!((line.x, line.y), corner);
    let turn = line.turn.expect("the matrix turns the glyphs");
    assert!(turn.xx > 0 && turn.yx > 0, "{turn:?}");
    let crate::FontHeight::Em(em) = line.height else {
        panic!("an em, not {:?}", line.height);
    };
    assert!(steps_near(line, em, [15, 10]), "{line:?}");
}

#[test]
fn draw_driver_string_takes_a_step_down_across_the_turned_baseline() {
    // Under a turn whose cosine is 0.8, the "b" steps 12 world units across and 3 down from the
    // "A": 15 along the matrix's baseline and 3 across it, which the turn carries to 10.2
    // across and 11.4 down.
    let steps = [(0x41, [10.5, 30.25]), (0x62, [22.5, 33.25])];
    let (lines, corner, height) = driver_lines(&[&steps], Some([0.8, 0.6, -0.6, 0.8, 0.0, 0.0]));
    let [first, second] = lines.as_slice() else {
        panic!("two lines, not {lines:?}");
    };
    assert_eq!((first.x, first.y), corner);
    assert!(
        ((second.y - corner.1) * 20 * 10 - height * 114).abs() <= 200,
        "{second:?}"
    );
    assert!(second.x > corner.0);
}

#[test]
fn draw_driver_string_steps_by_the_advances_under_a_matrix_of_no_step_across() {
    let quarter = [0.0, 1.0, -1.0, 0.0, 0.0, 0.0];
    let (lines, corner, _) = driver_lines(&[&A_B_C], Some(quarter));
    let [line] = lines.as_slice() else {
        panic!("one line, not {lines:?}");
    };
    assert_eq!((line.x, line.y), corner);
    assert_eq!(line.spacing, crate::Spacing::Own);
    let turn = line.turn.expect("the matrix turns the glyphs");
    assert_eq!((turn.xx, turn.yy), (0, 0));
}

#[test]
fn draw_driver_string_fails_closed_for_forms_that_it_does_not_draw() {
    let plays = |options: u32, unit: u16, argb: u32| {
        let mut ep = EpBuf::default();
        ep.font(1, (20.0, 2), 0, "Arial");
        ep.draw_driver_string((1, argb, options), &[(unit, [10.0, 30.0])], None);
        super::try_play(&wrap_dual(&ep), test_frame()).is_some()
    };
    assert!(plays(1, 0x41, BLUE_ARGB));
    assert!(!plays(0, 0x41, BLUE_ARGB), "a glyph index");
    assert!(
        !plays(1 | 4, 0x41, BLUE_ARGB),
        "positions from the advances"
    );
    assert!(
        !plays(1, 0xD83D, BLUE_ARGB),
        "half of a character of two code units"
    );
    assert!(
        !plays(1, 0x41, HALF_BLUE_ARGB),
        "a color between opaque and clear"
    );
}

/// The EMF+ only file of the records of `ep`, with the header of [`EmfBuf::new`]: a frame of 100
/// by 80 pixels, so a canvas of 101 by 81 pixels.
fn nested_file(ep: &EpBuf) -> Vec<u8> {
    let mut file = EmfBuf::new();
    let mut hdr = EpBuf::default();
    hdr.header();
    file.emf_plus(&hdr.0);
    file.emf_plus(&ep.0);
    let mut eof = EpBuf::default();
    eof.eof();
    file.emf_plus(&eof.0);
    file.finish()
}

/// The EMF+ only metafile type.
const METAFILE_EMF_PLUS_ONLY: u32 = 4;

/// The drawings of a picture whose EMF+ records draw the EMF+ only file `nested` from `source`
/// onto the outer pixels (10, 10) to (90, 74), or `None` when the picture falls back.
fn nested_drawings(nested: &[u8], source: [f32; 4]) -> Option<Vec<Drawing>> {
    let mut ep = EpBuf::default();
    ep.metafile_image(0, METAFILE_EMF_PLUS_ONLY, nested);
    ep.draw_image_points(0, source, [(10.0, 10.0), (90.0, 10.0), (10.0, 74.0)]);
    super::try_play(&wrap_dual(&ep), test_frame()).map(|played| played.value)
}

/// The box (left, top, right, bottom) of the points of an outline, in units as numbers.
fn outline_box(commands: &[PathCommand]) -> [f64; 4] {
    let number =
        |length: Length| f64::from(i32::try_from(length.units()).expect("a box of the tests fits"));
    commands
        .iter()
        .filter_map(|command| match command {
            PathCommand::MoveTo(point) | PathCommand::LineTo(point) => {
                Some((number(point.x), number(point.y)))
            }
            _ => None,
        })
        .fold(
            [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
            |[left, top, right, bottom], (x, y)| {
                [left.min(x), top.min(y), right.max(x), bottom.max(y)]
            },
        )
}

/// The box of the one path that a picture draws from a nested file, and the box of its clip.
fn nested_boxes(nested: &[u8], source: [f32; 4]) -> ([f64; 4], [f64; 4]) {
    let drawings = nested_drawings(nested, source).expect("the nested file plays");
    let [Drawing::Clipped(clipped)] = drawings.as_slice() else {
        panic!("one clipped group, not {drawings:?}");
    };
    let [Drawing::Item(Item::Path(path))] = clipped.drawings.as_slice() else {
        panic!("one path, not {:?}", clipped.drawings);
    };
    (
        outline_box(&path.commands),
        outline_box(&clipped.clip.commands),
    )
}

/// The box in units of the outer pixels from (`left`, `top`) to (`right`, `bottom`): the outer
/// canvas of 101 by 81 pixels fills the frame of 100 by 80 points.
fn outer_box([left, top, right, bottom]: [f64; 4]) -> [f64; 4] {
    let (across, down) = (100.0 * 25_400.0 / 101.0, 80.0 * 25_400.0 / 81.0);
    [left * across, top * down, right * across, bottom * down]
}

/// A nested file that fills the rectangle `rect` in green in the page `page` (unit and scale).
fn nested_fill(page: Option<(u16, f32)>, rect: [f32; 4]) -> Vec<u8> {
    let mut ep = EpBuf::default();
    if let Some((unit, scale)) = page {
        ep.rec(0x4030, unit, &scale.to_le_bytes());
    }
    ep.fill_rect_inline(GREEN_ARGB, rect);
    nested_file(&ep)
}

#[test]
fn draw_image_points_plays_a_nested_emf_plus_file_on_the_landing_of_its_canvas() {
    // The source of the whole canvas, 101 by 81 pixels, lands on 80 by 64 outer pixels from
    // (10, 10): nested pixel p lies at outer pixel 10 + p * 80 / 101 across and 10 + p * 64 / 81
    // down, and the drawing is cut at the destination.
    let (fill, clip) = nested_boxes(
        &nested_fill(None, [10.0, 20.0, 30.0, 40.0]),
        [0.0, 0.0, 101.0, 81.0],
    );
    let across = |p: f64| 10.0 + p * 80.0 / 101.0;
    let down = |p: f64| 10.0 + p * 64.0 / 81.0;
    let expected = outer_box([across(10.0), down(20.0), across(40.0), down(60.0)]);
    assert!(
        near_numbers(fill, expected),
        "{fill:?} against {expected:?}"
    );
    let destination = outer_box([10.0, 10.0, 90.0, 74.0]);
    assert!(
        near_numbers(clip, destination),
        "{clip:?} against {destination:?}"
    );
}

#[test]
fn draw_image_points_lands_a_part_of_a_nested_canvas_on_the_destination() {
    // The source (4, 3, 12, 9) lands on the destination: nested pixel p lies at outer pixel
    // 10 + (p - 4) * 80 / 12 across and 10 + (p - 3) * 64 / 9 down, past the destination where
    // the clip cuts it.
    let (fill, clip) = nested_boxes(
        &nested_fill(None, [6.0, 5.0, 2.0, 3.0]),
        [4.0, 3.0, 12.0, 9.0],
    );
    let across = |p: f64| 10.0 + (p - 4.0) * 80.0 / 12.0;
    let down = |p: f64| 10.0 + (p - 3.0) * 64.0 / 9.0;
    let expected = outer_box([across(6.0), down(5.0), across(8.0), down(8.0)]);
    assert!(
        near_numbers(fill, expected),
        "{fill:?} against {expected:?}"
    );
    let destination = outer_box([10.0, 10.0, 90.0, 74.0]);
    assert!(
        near_numbers(clip, destination),
        "{clip:?} against {destination:?}"
    );
}

#[test]
fn a_nested_page_keeps_the_pixel_and_takes_the_scale_of_its_record() {
    // A page of points at a scale of 0.5 draws (20, 40, 20, 20) where a page of pixels at a
    // scale of 1 draws (10, 20, 10, 10), whatever the dpi of the nested EMF+ header.
    let source = [0.0, 0.0, 101.0, 81.0];
    let (pixels, _) = nested_boxes(&nested_fill(None, [10.0, 20.0, 10.0, 10.0]), source);
    for (unit, scale, rect) in [
        (3, 0.5, [20.0, 40.0, 20.0, 20.0]),
        (2, 2.0, [5.0, 10.0, 5.0, 5.0]),
        (4, 1.0, [10.0, 20.0, 10.0, 10.0]),
    ] {
        let (scaled, _) = nested_boxes(&nested_fill(Some((unit, scale)), rect), source);
        assert!(
            near_numbers(scaled, pixels),
            "unit {unit} scale {scale}: {scaled:?}"
        );
    }
}

#[test]
fn a_nested_file_that_the_player_does_not_play_whole_fails_closed() {
    let source = [0.0, 0.0, 101.0, 81.0];
    // A nested file with a GetDC record.
    let mut get_dc = EpBuf::default();
    get_dc.fill_rect_inline(GREEN_ARGB, [10.0, 10.0, 20.0, 20.0]);
    get_dc.rec(0x4004, 0, &[]);
    assert!(nested_drawings(&nested_file(&get_dc), source).is_none());
    // A nested EMF file of GDI records only.
    let mut gdi = EmfBuf::new();
    gdi.gdi_solid_rect(RED_GDI, 1, [0, 0, 20, 15]);
    assert!(nested_drawings(&gdi.finish(), source).is_none());
    // Four files inside one another play, five do not.
    let nest = |files: usize| {
        let mut file = nested_fill(None, [10.0, 20.0, 30.0, 40.0]);
        for _ in 2..files {
            let mut ep = EpBuf::default();
            ep.metafile_image(0, METAFILE_EMF_PLUS_ONLY, &file);
            ep.draw_image_points(0, source, [(0.0, 0.0), (101.0, 0.0), (0.0, 81.0)]);
            file = nested_file(&ep);
        }
        nested_drawings(&file, source)
    };
    assert!(nest(4).is_some());
    assert!(nest(5).is_none());
}

#[test]
fn nested_metafile_amplification_fails_closed_at_shared_budget() {
    let source = [0.0, 0.0, 101.0, 81.0];
    let corners = [(0.0, 0.0), (101.0, 0.0), (0.0, 81.0)];
    let amplify = |draws_per_level: usize| {
        let mut file = nested_fill(None, [10.0, 20.0, 30.0, 40.0]);
        for _ in 0..3 {
            let mut ep = EpBuf::default();
            ep.metafile_image(0, METAFILE_EMF_PLUS_ONLY, &file);
            for _ in 0..draws_per_level {
                ep.draw_image_points(0, source, corners);
            }
            file = nested_file(&ep);
        }
        super::try_play(&file, test_frame())
    };
    // Small fan-out (3^3 = 27 inner plays) fits comfortably within the shared budget.
    assert!(amplify(3).is_some());
    // Exponential fan-out (40^3 = 64,000 inner plays) exceeds the shared budget and fails closed.
    assert!(amplify(40).is_none());
}
