//! Independent expected-value tests for [`super::text_runs`].

#![expect(
    clippy::float_arithmetic,
    reason = "expected-value tests compare extracted f64 point coordinates"
)]

use f_office_fonts::{FontDb, FontId};
use f_office_units::Length;

use super::{RunGlyph, TextRun, text_runs};
use crate::{
    Glyph, GlyphRun, Group, GroupPlaces, Item, Opacity, Orientation, Page, Rect, Rgb, Turn,
};

/// Length in exact whole points.
fn pt(points: i64) -> Length {
    Length::from_units(points * Length::UNITS_PER_POINT)
}

/// Builds a minimal valid TrueType font with exact metrics:
/// `units_per_em = 1000`, `hhea.ascender = 800`, `hhea.descender = -200`,
/// and exact per-glyph advance widths from `advances` (in font units).
fn synthetic_font(advances: &[u16]) -> (FontDb, FontId) {
    let num_glyphs = u16::try_from(advances.len()).expect("glyph count fits u16");
    let mut head = vec![0_u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5_u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000_u16.to_be_bytes()); // unitsPerEm

    let mut hhea = vec![0_u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800_i16.to_be_bytes()); // ascender
    hhea[6..8].copy_from_slice(&(-200_i16).to_be_bytes()); // descender
    hhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes()); // numberOfHMetrics

    let mut maxp = vec![0_u8; 6];
    maxp[0..4].copy_from_slice(&0x0000_5000_u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut hmtx = Vec::with_capacity(advances.len() * 4);
    for &advance in advances {
        hmtx.extend_from_slice(&advance.to_be_bytes());
        hmtx.extend_from_slice(&0_i16.to_be_bytes()); // lsb
    }

    // Minimal `name` table naming family "TestFace" (platform 3, encoding 1, lang 0x0409, id 1).
    let family_utf16: Vec<u8> = "TestFace"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let mut name = Vec::new();
    name.extend_from_slice(&0_u16.to_be_bytes()); // format
    name.extend_from_slice(&1_u16.to_be_bytes()); // count
    name.extend_from_slice(&18_u16.to_be_bytes()); // stringOffset (6 + 12)
    name.extend_from_slice(&3_u16.to_be_bytes()); // platformID: Windows
    name.extend_from_slice(&1_u16.to_be_bytes()); // encodingID: Unicode BMP
    name.extend_from_slice(&0x0409_u16.to_be_bytes()); // languageID: en-US
    name.extend_from_slice(&1_u16.to_be_bytes()); // nameID: Family
    name.extend_from_slice(&(u16::try_from(family_utf16.len()).unwrap()).to_be_bytes());
    name.extend_from_slice(&0_u16.to_be_bytes()); // offset
    name.extend_from_slice(&family_utf16);

    // Minimal `cmap` format 4 mapping U+0041 ('A') -> glyph 1 (plus required 0xFFFF sentinel).
    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0_u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1_u16.to_be_bytes()); // numTables
    cmap.extend_from_slice(&3_u16.to_be_bytes()); // platformID
    cmap.extend_from_slice(&1_u16.to_be_bytes()); // encodingID
    cmap.extend_from_slice(&12_u32.to_be_bytes()); // offset
    // Subtable format 4 (segCount = 2 -> segCountX2 = 4).
    cmap.extend_from_slice(&4_u16.to_be_bytes()); // format
    cmap.extend_from_slice(&32_u16.to_be_bytes()); // length
    cmap.extend_from_slice(&0_u16.to_be_bytes()); // language
    cmap.extend_from_slice(&4_u16.to_be_bytes()); // segCountX2
    cmap.extend_from_slice(&4_u16.to_be_bytes()); // searchRange
    cmap.extend_from_slice(&1_u16.to_be_bytes()); // entrySelector
    cmap.extend_from_slice(&0_u16.to_be_bytes()); // rangeShift
    cmap.extend_from_slice(&0x0041_u16.to_be_bytes()); // endCode[0]
    cmap.extend_from_slice(&0xFFFF_u16.to_be_bytes()); // endCode[1]
    cmap.extend_from_slice(&0_u16.to_be_bytes()); // reservedPad
    cmap.extend_from_slice(&0x0041_u16.to_be_bytes()); // startCode[0]
    cmap.extend_from_slice(&0xFFFF_u16.to_be_bytes()); // startCode[1]
    cmap.extend_from_slice(&(-64_i16).to_be_bytes()); // idDelta[0]: 0x41 - 64 = 1
    cmap.extend_from_slice(&1_i16.to_be_bytes()); // idDelta[1]
    cmap.extend_from_slice(&0_u16.to_be_bytes()); // idRangeOffset[0]
    cmap.extend_from_slice(&0_u16.to_be_bytes()); // idRangeOffset[1]

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"cmap", cmap),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"maxp", maxp),
        (*b"name", name),
    ];
    tables.sort_by_key(|(tag, _)| *tag);

    let num_tables = u16::try_from(tables.len()).unwrap();
    let mut sfnt = Vec::new();
    sfnt.extend_from_slice(&0x0001_0000_u32.to_be_bytes());
    sfnt.extend_from_slice(&num_tables.to_be_bytes());
    sfnt.extend_from_slice(&64_u16.to_be_bytes());
    sfnt.extend_from_slice(&2_u16.to_be_bytes());
    sfnt.extend_from_slice(&32_u16.to_be_bytes());

    let mut offset = 12 + tables.len() * 16;
    let mut records = Vec::new();
    let mut body = Vec::new();
    for (tag, data) in tables {
        let len = data.len();
        records.extend_from_slice(&tag);
        records.extend_from_slice(&0_u32.to_be_bytes());
        records.extend_from_slice(&u32::try_from(offset).unwrap().to_be_bytes());
        records.extend_from_slice(&u32::try_from(len).unwrap().to_be_bytes());
        body.extend_from_slice(&data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset = 12 + num_tables as usize * 16 + body.len();
    }
    sfnt.extend_from_slice(&records);
    sfnt.extend_from_slice(&body);

    let mut db = FontDb::new();
    let font = *db
        .add_font(sfnt)
        .expect("synthetic TTF loads")
        .first()
        .unwrap();
    (db, font)
}

fn make_page(items: Vec<Item>) -> Page {
    Page {
        width: pt(612),
        height: pt(792),
        orientation: Orientation::Portrait,
        items,
    }
}

fn glyph(id: u32, x_pt: i64, y_pt: i64, text: std::ops::Range<usize>) -> Glyph {
    Glyph {
        id,
        x: pt(x_pt),
        y: pt(y_pt),
        text_start: u32::try_from(text.start).unwrap(),
        text_end: u32::try_from(text.end).unwrap(),
    }
}

fn make_run(
    font: FontId,
    size_pt: i64,
    text: &str,
    glyphs: Vec<Glyph>,
    turn: Option<Turn>,
) -> Item {
    Item::Glyphs(GlyphRun {
        font,
        size: pt(size_pt),
        color: Rgb::BLACK,
        glyphs,
        text: text.to_owned(),
        outline: None,
        filled: true,
        effect: false,
        turn,
    })
}

fn assert_close(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{label}: actual={actual}, expected={expected}"
    );
}

#[test]
fn extracts_exact_bounding_box_baseline_and_advances() {
    // glyph 1 = 600, glyph 2 = 400 (units_per_em = 1000, ascender = 800, descender = -200).
    let (fonts, font) = synthetic_font(&[500, 600, 400]);
    let page = make_page(vec![make_run(
        font,
        10,
        "AB",
        vec![glyph(1, 72, 100, 0..1), glyph(2, 78, 100, 1..2)],
        None,
    )]);

    let runs = text_runs(&page, &fonts);
    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    assert_eq!(run.text, "AB");
    assert_close(run.size, 10.0, "size");
    assert_close(run.baseline, 100.0, "baseline");
    // top = 100 - 800 * 0.01 = 92.0; bottom = 100 - (-200) * 0.01 = 102.0 -> height = 10.0.
    assert_close(run.top, 92.0, "top");
    assert_close(run.height, 10.0, "height");
    // left = 72.0; right = max(72+6, 78+4) = 82.0 -> width = 10.0.
    assert_close(run.left, 72.0, "left");
    assert_close(run.width, 10.0, "width");
    assert_eq!(
        run.glyphs,
        vec![
            RunGlyph {
                left: 72.0,
                width: 6.0,
                text: 0..1,
            },
            RunGlyph {
                left: 78.0,
                width: 4.0,
                text: 1..2,
            },
        ]
    );
    assert_eq!(run.utf16_ends(), [1, 2]);
}

#[test]
fn handles_mixed_direction_nonmonotonic_glyph_positions() {
    // RTL/mixed order: first logical glyph is to the right of the second, third jumps past both.
    // glyph 1 = 500 (10 pt @ 20 pt size), glyph 2 = 300 (6 pt @ 20 pt size), glyph 3 = 200 (4 pt).
    let (fonts, font) = synthetic_font(&[500, 500, 300, 200]);
    let text = "אבc";
    let g0 = glyph(1, 120, 80, 0..2); // [120, 130]
    let g1 = glyph(2, 100, 80, 2..4); // [100, 106]
    let g2 = glyph(3, 140, 80, 4..5); // [140, 144]
    let page = make_page(vec![make_run(font, 20, text, vec![g0, g1, g2], None)]);

    let runs = text_runs(&page, &fonts);
    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    // Bounding box spans min(120, 100, 140) = 100 to max(130, 106, 144) = 144 -> width = 44.
    assert_close(run.left, 100.0, "left");
    assert_close(run.width, 44.0, "width");
    assert_close(run.top, 64.0, "top"); // 80 - 800 * 0.02
    assert_close(run.height, 20.0, "height"); // (800 - (-200)) * 0.02
    assert_eq!(run.utf16_ends(), [1, 2, 3]);
}

#[test]
fn handles_ligatures_and_combining_marks() {
    // glyph 1 = 900 (ligature), glyph 2 = 500 (base), glyph 3 = 0 (combining mark).
    let (fonts, font) = synthetic_font(&[500, 900, 500, 0]);
    let text = "fie\u{0301}";
    let glyphs = vec![
        glyph(1, 10, 50, 0..2), // ligature "fi": width 9.0
        glyph(2, 19, 50, 2..3), // base 'e': width 5.0
        glyph(3, 21, 50, 3..5), // combining mark: zero advance
    ];
    let page = make_page(vec![make_run(font, 10, text, glyphs, None)]);

    let [run] = text_runs(&page, &fonts).try_into().unwrap();
    assert_close(run.left, 10.0, "left");
    assert_close(run.width, 14.0, "width");
    assert_eq!(run.glyphs[0].text, 0..2);
    assert_close(run.glyphs[2].width, 0.0, "combining mark zero advance");
    assert_eq!(run.utf16_ends(), [2, 3, 4]);
}

#[test]
fn handles_supplementary_unicode_and_shared_text_ranges() {
    // glyph 1 = 1000 (emoji), glyph 2 = 300 (cluster part 1), glyph 3 = 400 (cluster part 2).
    let (fonts, font) = synthetic_font(&[500, 1000, 300, 400]);
    // "\u{1F600}" = 0..4 (2 UTF-16 units); "क\u{094D}ष" = 4..13 (3 UTF-16 units, total 5).
    let text = "\u{1F600}क\u{094D}ष";
    let glyphs = vec![
        glyph(1, 24, 50, 0..4),  // supplementary emoji: width 10.0
        glyph(2, 34, 50, 4..13), // shared cluster glyph 1: width 3.0
        glyph(3, 37, 50, 4..13), // shared cluster glyph 2: width 4.0
    ];
    let page = make_page(vec![make_run(font, 10, text, glyphs, None)]);

    let [run] = text_runs(&page, &fonts).try_into().unwrap();
    assert_close(run.left, 24.0, "left");
    assert_close(run.width, 17.0, "width");
    assert_eq!(run.glyphs[1].text, 4..13);
    assert_eq!(run.glyphs[2].text, 4..13);
    assert_eq!(run.utf16_ends(), [2, 5, 5]);
}

#[test]
fn handles_missing_metrics_missing_advances_and_invalid_glyph_ranges() {
    let (fonts, font) = synthetic_font(&[500, 600]);
    let unknown_font = FontId::from_index(99);

    let page = make_page(vec![
        // Missing font metrics -> run omitted.
        make_run(unknown_font, 12, "skip", vec![glyph(1, 0, 20, 0..4)], None),
        // Missing glyph advance (id 999 -> 0.0) and out-of-bounds byte range (-> 0..0).
        make_run(
            font,
            10,
            "ok",
            vec![
                glyph(1, 10, 40, 0..1),
                glyph(999, 16, 40, 1..99), // invalid range falls back to 0..0; missing advance -> 0.0
            ],
            None,
        ),
    ]);

    let runs = text_runs(&page, &fonts);
    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    assert_eq!(run.text, "ok");
    assert_close(run.left, 10.0, "left");
    assert_close(run.width, 6.0, "width"); // max(10+6, 16+0) - 10
    assert_close(run.glyphs[1].width, 0.0, "missing advance fallback");
    assert_eq!(run.glyphs[1].text, 0..0);
    assert_eq!(run.utf16_ends(), [1, 0]);
}

#[test]
fn omits_empty_and_turned_runs_and_preserves_painting_order() {
    let (fonts, font) = synthetic_font(&[500, 500]);
    let turned = Some(Turn {
        xx: 0,
        yx: Turn::SCALE,
        xy: -Turn::SCALE,
        yy: 0,
    });
    let page = make_page(vec![
        Item::Rect(Rect {
            x: pt(0),
            y: pt(0),
            width: pt(100),
            height: pt(100),
            color: Rgb::WHITE,
        }),
        make_run(font, 10, "first", vec![glyph(1, 10, 20, 0..5)], None),
        // Empty run -> skipped.
        make_run(font, 10, "empty", Vec::new(), None),
        // Turned run -> skipped.
        make_run(font, 10, "rotated", vec![glyph(1, 10, 40, 0..7)], turned),
        // Nested group -> visited in painting order.
        Item::Group(Group {
            items: vec![
                make_run(font, 10, "second", vec![glyph(1, 10, 60, 0..6)], None),
                make_run(font, 10, "third", vec![glyph(1, 10, 80, 0..5)], None),
            ],
            clip: None,
            places: GroupPlaces::Own,
            opacity: Opacity::FULL,
        }),
        make_run(font, 10, "fourth", vec![glyph(1, 10, 100, 0..6)], None),
    ]);

    let texts: Vec<String> = text_runs(&page, &fonts)
        .into_iter()
        .map(|run| run.text)
        .collect();
    assert_eq!(texts, ["first", "second", "third", "fourth"]);
}

#[test]
fn utf16_ends_counts_surrogate_pairs_and_clamps_out_of_bounds_end() {
    let run = TextRun {
        text: "a\u{1F600}b".to_owned(),
        size: 12.0,
        left: 0.0,
        top: 0.0,
        width: 0.0,
        height: 0.0,
        baseline: 0.0,
        glyphs: vec![
            RunGlyph {
                left: 0.0,
                width: 0.0,
                text: 0..1,
            },
            RunGlyph {
                left: 0.0,
                width: 0.0,
                text: 1..5,
            },
            RunGlyph {
                left: 0.0,
                width: 0.0,
                text: 5..6,
            },
            // Non-UTF-8 boundary or past end falls back to full string UTF-16 length (4).
            RunGlyph {
                left: 0.0,
                width: 0.0,
                text: 0..99,
            },
        ],
    };
    assert_eq!(run.utf16_ends(), [1, 3, 4, 4]);
}
