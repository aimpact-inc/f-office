//! The pages of a body: their headers and footers.

use f_office_paint::DisplayList;

use crate::layout::testing::{Fake, filler, find, find_all, p};
use crate::quirks::PageBorderShadows;
use crate::testing::{WordParts, docx};
use crate::tests::{HEADER_REFERENCE, package};

#[test]
fn gives_the_page_after_a_continuous_section_break_the_default_header() {
    // The second section starts with a continuous break on page 1. It has `w:titlePg` and no
    // first-page header, and takes the default header from the section before. Its lines run
    // onto page 2, which is not its first page, so page 2 shows the default header.
    let end = format!("<w:p><w:pPr><w:sectPr>{HEADER_REFERENCE}</w:sectPr></w:pPr></w:p>");
    let body = p("a") + &end + &filler(70);
    let continuous = r#"<w:type w:val="continuous"/><w:titlePg/>"#;
    let bytes = package(&body, &p("h"), continuous);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&Fake, &crate::ArtPictures::new()),
        &crate::Options::base(),
    )
    .unwrap()
    .value;
    let pages: Vec<usize> = find_all(&list, 'h').iter().map(|g| g.0).collect();
    assert_eq!(pages, [0, 1]);
}

/// The x in half-EMUs of the header's character `h` and of the body's character `b`, each
/// the first of a line indented `indent` twips, on a page `width` by `height` twips with
/// margins of one inch, for each target.
fn header_and_body_starts(width: i64, height: i64, indent: i64) -> Vec<(crate::Target, i64, i64)> {
    let line = |ch: char| {
        format!(r#"<w:p><w:pPr><w:ind w:left="{indent}"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#)
    };
    let page = format!(
        r#"{HEADER_REFERENCE}<w:pgSz w:w="{width}" w:h="{height}"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#
    );
    let bytes = package(&line('b'), &line('h'), &page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    crate::Target::all()
        .map(|target| {
            let options = crate::Options {
                configuration: crate::Configuration::of(target),
                ..crate::Options::base()
            };
            let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
                .unwrap()
                .value;
            (target, find(&list, 'h').1, find(&list, 'b').1)
        })
        .collect()
}

#[test]
fn a_header_line_takes_the_writer_offset_of_its_page_as_a_body_line_does() {
    // A header is laid out on a story page with no end in height, but its text is written on
    // its page, so a header line and a body line with the same indent start at the same place
    // on every target. The indents move the start over the dots 1,541 across a page of 11,906
    // by 16,838 twips and 1,585 across a Letter page, where the PDF writer
    // of a target with the page form gives the factor of the page another count of steps than
    // its factor for other pages.
    let cases = [
        (11_906, 16_838, 2_250..2_270),
        (12_240, 15_840, 2_355..2_375),
    ]
    .into_iter()
    .flat_map(|(width, height, indents)| indents.map(move |indent| (width, height, indent)));
    for (width, height, indent) in cases {
        for (target, header, body) in header_and_body_starts(width, height, indent) {
            assert_eq!(header, body, "{target} {width} {indent}");
        }
    }
}

#[test]
fn starts_a_footer_at_its_exact_top_so_that_it_ends_without_a_height_rest() {
    // A first pass from 0 that ends 1,000 half-EMUs and a quarter of one down starts the footer
    // at the bottom less that, its rest the opposite quarter; one that ends half a half-EMU
    // short of 1,000 starts half a half-EMU past the bottom less 1,000, carried as the cursor
    // carries it. Without a rest the footer starts at the bottom less its height.
    use super::{REST_PARTS, footer_start};
    use f_office_units::Length;
    let units = Length::from_units;
    let ends = [
        (1_000, REST_PARTS / 4),
        (1_000, -REST_PARTS / 2),
        (1_000, 0),
    ];
    assert_eq!(
        ends.map(|(height, rest)| footer_start(units(9_000), (units(height), rest))),
        [
            (units(8_000), -REST_PARTS / 4),
            (units(8_001), -REST_PARTS / 2),
            (units(8_000), 0),
        ]
    );
}

/// The pages of a body whose 61st line holds the reference of a footnote of ten lines, `b` to
/// `k`, in one paragraph with the properties `props`, so that the footnote goes on to the next
/// page.
fn footnote_over_two_pages(props: &str) -> DisplayList {
    let lines: Vec<String> = ('b'..='k').map(|ch| format!("<w:t>{ch}</w:t>")).collect();
    let note = format!(
        r#"<w:footnote w:id="1"><w:p><w:pPr>{props}</w:pPr><w:r>{}</w:r></w:p></w:footnote>"#,
        lines.join("<w:br/>")
    );
    let reference =
        r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let body = filler(60) + reference + &filler(10);
    let bytes = docx(&body)
        .plain_styles()
        .word_part("t0", "footnotes", "footnotes.xml", "footnotes", &note)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    crate::layout(
        &package,
        (&Fake, &crate::ArtPictures::new()),
        &crate::Options::base(),
    )
    .unwrap()
    .value
}

/// On `target`, with a style `Normal` of the paragraph properties `normal` and settings that
/// list no separators: the gap from the top of the rule of Word's own footnote separator to the
/// baseline of the footnote's character `n`, in device dots, and the rule's left edge less the
/// left edge of the body's character `a`, which takes `Normal`'s indent, in units, at the
/// device's places.
fn own_separator_gap(target: crate::Target, normal: &str) -> (i64, i64) {
    let note = r#"<w:footnote w:id="1"><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:ind w:left="0"/></w:pPr><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#;
    let reference =
        r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let styles = format!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr>{normal}</w:pPr></w:style>"#
    );
    let bytes = docx(reference)
        .word_part("t0", "footnotes", "footnotes.xml", "footnotes", note)
        .word_part("t1", "styles", "styles.xml", "styles", &styles)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        configuration: crate::Configuration::of(target),
        device_places: true,
        ..crate::Options::base()
    };
    let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
        .unwrap()
        .value;
    let rule = list.pages()[0]
        .items()
        .iter()
        .find_map(|item| match item {
            f_office_paint::Item::Rect(r) => Some(r),
            _ => None,
        })
        .unwrap();
    let (_, _, baseline) = find(&list, 'n');
    let (_, start, _) = find(&list, 'a');
    (
        baseline - rule.y.units() / crate::grid::DOT,
        rule.x.units() - start,
    )
}

#[test]
fn lays_out_words_own_separator_without_the_spacing_of_normal_where_the_target_drops_it() {
    use crate::quirks::OwnSeparatorSpacing;
    // `Normal` with 12 pt before, 10 pt after and 1.5 lines, and with no spacing; both indent
    // their paragraphs by one inch.
    let spaced = r#"<w:spacing w:before="240" w:after="200" w:line="360" w:lineRule="auto"/><w:ind w:left="1440"/>"#;
    let unspaced = r#"<w:ind w:left="1440"/>"#;
    for variant in [OwnSeparatorSpacing::Inherited, OwnSeparatorSpacing::Plain] {
        let target = target_where(|quirks| quirks.own_separator_spacing == variant);
        let (spaced_gap, spaced_left) = own_separator_gap(target, spaced);
        let (unspaced_gap, unspaced_left) = own_separator_gap(target, unspaced);
        // The separator takes `Normal`'s indent under both variants: its rule starts within a
        // twip of the indented text, at one place with and without the spacing.
        assert_eq!(spaced_left, unspaced_left, "{variant:?}");
        assert!(
            spaced_left.abs() < f_office_units::Length::UNITS_PER_TWIP,
            "{variant:?}"
        );
        match variant {
            // It also takes the 1.5 lines, which make its line taller.
            OwnSeparatorSpacing::Inherited => assert!(spaced_gap > unspaced_gap, "{variant:?}"),
            // It keeps single lines with nothing before or after.
            OwnSeparatorSpacing::Plain => assert_eq!(spaced_gap, unspaced_gap),
        }
    }
}

/// The page of the character `a` of a paragraph of double spacing after `lead` plain lines,
/// which brings a footnote of one line, in the compatibility mode `mode`.
fn page_of_a_line_with_its_footnote(lead: usize, mode: u32) -> usize {
    let note = r#"<w:footnote w:id="1"><w:p><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#;
    let reference = r#"<w:p><w:pPr><w:spacing w:line="480" w:lineRule="auto"/></w:pPr><w:r><w:t>a</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let settings = format!(
        r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#
    );
    let bytes = docx(&(filler(lead) + reference))
        .plain_styles()
        .word_part("t0", "footnotes", "footnotes.xml", "footnotes", note)
        .word_part("t1", "settings", "settings.xml", "settings", &settings)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&Fake, &crate::ArtPictures::new()),
        &crate::Options::base(),
    )
    .unwrap()
    .value;
    find(&list, 'a').0
}

#[test]
fn needs_the_whole_height_of_a_line_above_its_own_footnote_in_every_mode() {
    // Below mode 15 a line above the footnotes of earlier lines needs only the room of its
    // text, but a line that brings a footnote goes to the next page at the same room as in
    // mode 15: where its footnote has no room below its whole height.
    let pages: Vec<(usize, usize, usize)> = (56..64)
        .map(|lead| {
            let at = |mode| page_of_a_line_with_its_footnote(lead, mode);
            (at(15), at(14), at(12))
        })
        .collect();
    assert!(pages.first().is_some_and(|p| p.0 == 0), "{pages:?}");
    assert!(pages.last().is_some_and(|p| p.0 == 1), "{pages:?}");
    assert!(pages.iter().all(|&(a, b, c)| a == b && b == c), "{pages:?}");
}

#[test]
fn gives_a_footnote_with_a_custom_mark_no_number() {
    let notes = concat!(
        r#"<w:footnote w:id="1"><w:p><w:r><w:t>*x</w:t></w:r></w:p></w:footnote>"#,
        r#"<w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>y</w:t></w:r></w:p></w:footnote>"#,
    );
    let body = concat!(
        r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:footnoteReference w:customMarkFollows="1" w:id="1"/><w:t>*</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>b</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#,
    );
    let bytes = docx(body)
        .plain_styles()
        .word_part("t0", "footnotes", "footnotes.xml", "footnotes", notes)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &package,
        (&Fake, &crate::ArtPictures::new()),
        &crate::Options::base(),
    )
    .unwrap()
    .value;
    // The custom mark shows alone, and the next footnote is the first that takes a number: its
    // reference and the mark in its text show 1.
    assert_eq!(find_all(&list, '*').len(), 2);
    assert_eq!(find_all(&list, '1').len(), 2);
    assert_eq!(find_all(&list, '2'), []);
}

#[test]
fn cuts_a_shaded_footnote_over_two_pages_at_the_items_of_its_lines() {
    // Each part of the footnote holds the glyphs of its own lines, with a fill or without.
    let plain = footnote_over_two_pages("");
    let shaded =
        footnote_over_two_pages(r#"<w:shd w:val="clear" w:color="auto" w:fill="FF0000"/>"#);
    let glyphs = |list: &DisplayList| -> Vec<Vec<(usize, i64, i64)>> {
        ('b'..='k').map(|ch| find_all(list, ch)).collect()
    };
    let pages: Vec<usize> = glyphs(&plain)
        .iter()
        .flatten()
        .map(|glyph| glyph.0)
        .collect();
    assert!(pages.contains(&0) && pages.contains(&1), "{pages:?}");
    assert_eq!(glyphs(&shaded), glyphs(&plain));
}

/// The rectangles of the first page of a Letter document whose page borders are `borders`,
/// 24 pt from the page, laid out for the target `target`: x, y, width and height in hundredths
/// of a point, and the gray of the color.
fn page_border_rects(borders: &str, target: crate::Target) -> Vec<([i64; 4], u8)> {
    border_rects_in(([1440; 4], "page"), borders, target)
}

/// The rectangles of the first page of a Letter document whose margins are `margins` (top,
/// right, bottom and left, in twips) and whose page borders `borders` count from `offset_from`,
/// laid out for the target `target`, as [`page_border_rects`] gives them.
fn border_rects_in(
    (margins, offset_from): ([u32; 4], &str),
    borders: &str,
    target: crate::Target,
) -> Vec<([i64; 4], u8)> {
    let [top, right, bottom, left] = margins;
    let section = format!(
        r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="{top}" w:right="{right}" w:bottom="{bottom}" w:left="{left}" w:header="720" w:footer="720" w:gutter="0"/><w:pgBorders w:offsetFrom="{offset_from}">{borders}</w:pgBorders>"#
    );
    let bytes = package(&p("a"), &p("h"), &section);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        configuration: crate::Configuration::of(target),
        ..crate::Options::base()
    };
    let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
        .unwrap()
        .value;
    let hundredths = |length: f_office_units::Length| {
        length.units() * 100 / f_office_units::Length::UNITS_PER_POINT
    };
    crate::layout::testing::drawn_items(&list.pages()[0])
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Rect(r) => {
                Some(([r.x, r.y, r.width, r.height].map(hundredths), r.color.r))
            }
            _ => None,
        })
        .collect()
}

/// A target whose quirks pass `test`.
fn target_where(test: impl Fn(&crate::quirks::Quirks) -> bool) -> crate::Target {
    crate::Target::all()
        .find(|&target| test(&crate::profile::Profile::of(target).unwrap().quirks()))
        .unwrap()
}

/// The four sides of a page border of the style `style`, `w:sz` `eighths`, in black.
fn page_sides(style: &str, eighths: u32) -> String {
    ["top", "left", "bottom", "right"]
        .map(|side| {
            format!(r#"<w:{side} w:val="{style}" w:sz="{eighths}" w:space="24" w:color="000000"/>"#)
        })
        .concat()
}

/// The rectangles of a page border of `style` at 2.25 pt on a target that draws 3-D bands and
/// rounds page border lines down.
fn band_rects(style: &str) -> Vec<([i64; 4], u8)> {
    let bands = target_where(|quirks| {
        quirks.three_d_borders == crate::quirks::ThreeDBorders::Bands
            && quirks.page_border_lines == crate::quirks::PageBorderLines::Down
    });
    page_border_rects(&page_sides(style, 18), bands)
}

#[test]
fn draws_a_three_d_page_border_as_bands_across_the_top() {
    let rects = band_rects("threeDEmboss");
    // From the top: the light band 0.72 pt, the line 2.16 pt and the dark band 0.72 pt, each
    // running to the outer edge of the side's band of the same depth.
    assert!(rects.contains(&([2400, 2400, 56400, 72], 192)));
    assert!(rects.contains(&([2472, 2472, 56256, 216], 96)));
    assert!(rects.contains(&([2688, 2688, 55824, 72], 0)));
}

#[test]
fn nests_the_side_bands_of_a_three_d_page_border_below_the_top_bands() {
    let rects = band_rects("threeDEmboss");
    // The left side's bands start below the top's band of the same depth, in the same order
    // from the left.
    assert!(rects.contains(&([2400, 2472, 72, 74256], 192)));
    assert!(rects.contains(&([2472, 2688, 216, 73824], 96)));
    assert!(rects.contains(&([2688, 2760, 72, 73680], 0)));
}

/// The least left edge of the rectangles `rects`, in hundredths of a point.
fn least_left(rects: &[([i64; 4], u8)]) -> i64 {
    rects.iter().map(|([x, ..], _)| *x).min().unwrap()
}

/// The four sides of a single page border 0.5 pt wide, `space` points from the page or the text.
fn single_sides(space: u32) -> String {
    ["top", "left", "bottom", "right"]
        .map(|side| {
            format!(r#"<w:{side} w:val="single" w:sz="4" w:space="{space}" w:color="000000"/>"#)
        })
        .concat()
}

/// A target that puts a page border's outer edges on its dots of 0.12 pt with the space from
/// the page rounded down and the margins in fixed-point points.
fn floor_edges_target() -> crate::Target {
    target_where(|quirks| {
        quirks.page_border_edges == crate::quirks::PageBorderEdges::FloorAndFixedPoint
    })
}

#[test]
fn rounds_a_page_borders_space_from_the_page_down_to_whole_dots() {
    let rects = border_rects_in(([1440; 4], "page"), &single_sides(2), floor_edges_target());
    // A space of 2 pt is 16.67 dots of 0.12 pt: dot 16 rounded down, where the nearest is 17.
    assert_eq!(least_left(&rects), 192);
}

#[test]
fn takes_a_margin_on_a_half_dot_to_the_dot_of_its_fixed_point_points() {
    let rects = border_rects_in(
        ([1440, 1440, 1440, 1638], "text"),
        &single_sides(3),
        floor_edges_target(),
    );
    // A left margin of 1,638 twips is 682.5 dots, which fixed-point points take to dot 682;
    // less the space of 25 dots and the line of 4, the outer edge lies on dot 653, where the
    // nearest dot of the exact place, 653.5, is 654.
    assert_eq!(least_left(&rects), 7836);
}

/// The rectangles of a page border of `dotDash` at 4.5 pt, 24 pt from the page, on a target
/// whose page border dashes are `dashes` and which rounds page border lines down.
fn dashed_page_rects(dashes: crate::quirks::PageBorderDashes) -> Vec<([i64; 4], u8)> {
    let target = target_where(|quirks| {
        quirks.page_border_dashes == dashes
            && quirks.page_border_lines == crate::quirks::PageBorderLines::Down
    });
    page_border_rects(&page_sides("dotDash", 36), target)
}

#[test]
fn draws_a_dashed_page_border_as_corner_squares_and_dashes_between_them() {
    let rects = dashed_page_rects(crate::quirks::PageBorderDashes::CornerPieces);
    // The line is 4.44 pt wide. The top draws the square of each corner, where the sides of one
    // style and width meet, and its dashes start after the square: a dash of three widths, a
    // gap, a dot of one width, a gap. The left side runs below the top's band, from a dash.
    let count = |rect: [i64; 4]| rects.iter().filter(|r| r.0 == rect).count();
    assert_eq!(count([2400, 2400, 444, 444]), 1, "{rects:?}");
    assert_eq!(count([58356, 2400, 444, 444]), 1, "{rects:?}");
    assert_eq!(count([2844, 2400, 1332, 444]), 1, "{rects:?}");
    assert_eq!(count([4620, 2400, 444, 444]), 1, "{rects:?}");
    assert_eq!(count([2400, 2844, 444, 1332]), 1, "{rects:?}");
    // A target that draws the sides solid draws one rectangle for each side.
    let solid_target = target_where(|quirks| {
        quirks.page_border_dashes == crate::quirks::PageBorderDashes::DrawsSolid
    });
    let solid = page_border_rects(&page_sides("dotDash", 36), solid_target);
    assert!(
        solid.iter().any(|r| r.0[..3] == [2400, 2400, 56400]),
        "{solid:?}"
    );
    assert_eq!(solid.len(), 4, "{solid:?}");
}

#[test]
fn keeps_the_period_of_a_dashed_page_borders_dots_along_the_whole_side() {
    let target = target_where(|quirks| {
        quirks.page_border_dashes == crate::quirks::PageBorderDashes::CornerPieces
            && quirks.page_border_lines == crate::quirks::PageBorderLines::Down
    });
    let rects = page_border_rects(&page_sides("dotted", 10), target);
    // The line is 1.2 pt wide: dots of 1.2 pt every 2.4 pt from the end of the left corner
    // square at 25.2 pt.
    let mut tops: Vec<i64> = rects
        .iter()
        .filter(|([_, y, w, h], _)| *y == 2400 && *w == 120 && *h == 120)
        .map(|([x, ..], _)| *x)
        .filter(|x| (2520..58692).contains(x))
        .collect();
    // The square of the corner, drawn by both sides, counts once.
    tops.sort_unstable();
    tops.dedup();
    let steps: Vec<i64> = tops.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(steps.len() > 200, "{tops:?}");
    assert!(steps.iter().all(|step| *step == 240), "{tops:?}");
}

#[test]
fn fixes_the_dashes_of_a_small_gap_page_border_to_the_page() {
    // Lines of 6 pt: dashes of 24 pt and gaps of 6 pt, from the page's left and top edges. The
    // left side lies 24 pt from the page, where the lines across have a gap, and the others 30 pt.
    let target = target_where(|quirks| {
        quirks.page_border_dashes == crate::quirks::PageBorderDashes::CornerPieces
            && quirks.small_gap_borders == crate::quirks::SmallGapBorders::PageDashes
    });
    let rects = |left: &str| {
        let side = |name: &str, space: u32, color: &str| {
            format!(
                r#"<w:{name} w:val="dashSmallGap" w:sz="48" w:space="{space}" w:color="{color}"/>"#
            )
        };
        let sides = [
            side("top", 30, "C00000"),
            side("left", 24, left),
            side("bottom", 30, "C00000"),
            side("right", 30, "C00000"),
        ]
        .concat();
        page_border_rects(&sides, target)
    };
    let red = 0xC0;
    let alike = rects("C00000");
    for dash in [
        [3000, 3000, 2400, 600],
        [6000, 3000, 2400, 600],
        [2400, 3600, 600, 1800],
        [2400, 6000, 600, 2400],
        [3000, 75600, 2400, 600],
    ] {
        assert!(alike.contains(&(dash, red)), "{dash:?} in {alike:?}");
    }
    // Word 16 for Windows: the corner at the top has the left side's dashes, here a dash, and
    // the corner at the bottom has the bottom's, here a gap. Where the left side has another
    // color, both are whole in the color of the lines across.
    let (top, bottom) = ([2400, 3000, 600, 600], [2400, 75600, 600, 600]);
    assert!(alike.contains(&(top, red)), "{alike:?}");
    assert!(alike.iter().all(|(rect, _)| *rect != bottom), "{alike:?}");
    let two_colors = rects("0000FF");
    for corner in [top, bottom] {
        assert!(two_colors.contains(&(corner, red)), "{two_colors:?}");
    }
}

#[test]
fn starts_the_dashes_of_a_top_beside_single_sides_at_the_box_edge() {
    let target = target_where(|quirks| {
        quirks.page_border_dashes == crate::quirks::PageBorderDashes::CornerPieces
            && quirks.page_border_lines == crate::quirks::PageBorderLines::Down
    });
    let side = |name: &str, style: &str| {
        format!(r#"<w:{name} w:val="{style}" w:sz="12" w:space="24" w:color="000000"/>"#)
    };
    let sides = [
        side("top", "dashed"),
        side("left", "single"),
        side("bottom", "dashed"),
        side("right", "single"),
    ]
    .concat();
    let rects = page_border_rects(&sides, target);
    // The line is 1.44 pt wide. The top's first dash, three widths long, starts at the box's
    // left edge over the left side's band, and the left side runs below the top's band.
    assert!(
        rects.iter().any(|r| r.0 == [2400, 2400, 432, 144]),
        "{rects:?}"
    );
    let left = rects
        .iter()
        .find(|([x, _, w, h], _)| *x == 2400 && *w == 144 && *h > 1000)
        .unwrap();
    assert_eq!(left.0[1], 2544, "{rects:?}");
    // The top keeps the part in the right side's band as a piece of its own, a dash from its
    // own start that covers it.
    let right = rects
        .iter()
        .find(|([x, _, w, h], _)| *x > 50000 && *w == 144 && *h > 1000)
        .unwrap();
    assert!(
        rects.iter().any(|r| r.0 == [right.0[0], 2400, 144, 144]),
        "{rects:?}"
    );
}

#[test]
fn cuts_a_page_borders_width_to_whole_twips() {
    let target = target_where(|quirks| {
        quirks.border_width_unit == crate::quirks::BorderWidthUnit::WholeTwips
            && quirks.page_border_lines == crate::quirks::PageBorderLines::Down
    });
    let rects = page_border_rects(&page_sides("single", 3), target);
    // 3 eighths are 7.5 twips, cut to 7: 2.92 dots, down to 2 dots, 0.24 pt.
    assert!(
        rects
            .iter()
            .any(|r| r.0[..2] == [2400, 2400] && r.0[3] == 24),
        "{rects:?}"
    );
}

/// A target that joins the corners of a page border by the kind of its sides and rounds page
/// border lines down.
fn nesting_target() -> crate::Target {
    target_where(|quirks| {
        quirks.page_border_corners == crate::quirks::PageBorderCorners::Nested
            && quirks.page_border_lines == crate::quirks::PageBorderLines::Down
    })
}

#[test]
fn nests_the_lines_of_two_sides_of_the_same_lines_at_a_corner() {
    let rects = page_border_rects(&page_sides("thinThickSmallGap", 24), nesting_target());
    // From the outer edge, a line of 3 pt, a gap of 0.72 pt and a line of 0.72 pt on each side.
    // The top's lines run to the outer edge of the left's line of the same number, and the
    // left's lines start at the inner edge of the top's line of their number.
    for rect in [
        [2400, 2400, 56400, 300],
        [2772, 2772, 55884, 72],
        [2400, 2700, 300, 74028],
        [2772, 2844, 72, 73512],
    ] {
        assert!(rects.contains(&(rect, 0)), "{rect:?} in {rects:?}");
    }
}

#[test]
fn runs_the_top_and_the_bottom_over_a_side_of_other_lines() {
    let sides = ["top", "left", "bottom", "right"]
        .map(|side| {
            let style = if side == "top" || side == "bottom" {
                "double"
            } else {
                "triple"
            };
            format!(r#"<w:{side} w:val="{style}" w:sz="24" w:space="24" w:color="000000"/>"#)
        })
        .concat();
    let rects = page_border_rects(&sides, nesting_target());
    // The top's two lines of 3 pt run across the whole box, and the left's three lines start
    // at the top's inner edge, 33 pt, and end at the bottom's, 759 pt.
    for rect in [
        [2400, 2400, 56400, 300],
        [2400, 3000, 56400, 300],
        [2400, 3300, 300, 72600],
        [3000, 3300, 300, 72600],
        [3600, 3300, 300, 72600],
    ] {
        assert!(rects.contains(&(rect, 0)), "{rect:?} in {rects:?}");
    }
    // A target that crosses the corners runs the left's outer line from the box's top.
    let crossing = target_where(|quirks| {
        quirks.page_border_corners == crate::quirks::PageBorderCorners::Crossed
    });
    let crossed = page_border_rects(&sides, crossing);
    assert!(
        crossed
            .iter()
            .any(|([x, y, _, h], _)| *x == 2400 && *y == 2400 && *h > 70000),
        "{crossed:?}"
    );
}

/// The rectangles of a page border whose top and bottom are of the style `across` and whose
/// left and right are of the style `down`, each at 3 pt, on a target that draws sides of pieces.
fn mixed_side_rects(across: &str, down: &str) -> Vec<([i64; 4], u8)> {
    let pieces = target_where(|quirks| {
        quirks.picture_page_borders == crate::quirks::PicturePageBorders::Pieces
    });
    let sides = ["top", "left", "bottom", "right"]
        .map(|side| {
            let style = if side == "top" || side == "bottom" {
                across
            } else {
                down
            };
            format!(r#"<w:{side} w:val="{style}" w:sz="24" w:space="24" w:color="000000"/>"#)
        })
        .concat();
    page_border_rects(&sides, pieces)
}

#[test]
fn stops_a_line_side_down_at_the_inner_edge_of_a_side_of_pieces_across() {
    // The band of doubleWave is 43 dots, 5.16 pt: the left and the right line start at the
    // top band's inner edge, 29.16 pt, and end at the bottom band's, 762.84 pt.
    let rects = mixed_side_rects("doubleWave", "single");
    for rect in [[2400, 2916, 300, 73368], [58500, 2916, 300, 73368]] {
        assert!(rects.contains(&(rect, 0)), "{rect:?} in {rects:?}");
    }
    // A line side across runs over the sides of pieces down to their outer edges.
    let rects = mixed_side_rects("single", "doubleWave");
    for rect in [[2400, 2400, 56400, 300], [2400, 76500, 56400, 300]] {
        assert!(rects.contains(&(rect, 0)), "{rect:?} in {rects:?}");
    }
}

#[test]
fn turns_the_bands_of_an_engraved_page_border_and_draws_one_line_where_3d_is_one_line() {
    // `threeDEngrave` turns the order: dark at the top and the left.
    assert!(band_rects("threeDEngrave").contains(&([2400, 2400, 56400, 72], 0)));
    // A target that draws 3-D borders as one line draws each side as one black line of its width.
    let one_line = target_where(|quirks| {
        quirks.three_d_borders == crate::quirks::ThreeDBorders::OneLine
            && quirks.page_border_lines == crate::quirks::PageBorderLines::Nearest
    });
    let base = page_border_rects(&page_sides("threeDEmboss", 18), one_line);
    assert!(base.contains(&([2400, 2400, 56400, 216], 0)));
    assert_eq!(base.len(), 4);
}

#[test]
fn rounds_a_page_border_line_down_to_whole_dots() {
    // A line of 1.5 pt is 12.5 dots of 0.12 pt: 12 dots where page border lines round down.
    let down =
        target_where(|quirks| quirks.page_border_lines == crate::quirks::PageBorderLines::Down);
    let rects = page_border_rects(&page_sides("single", 12), down);
    assert!(rects.contains(&([2400, 2400, 56400, 144], 0)));
    // `inset` and `outset` draw one line of their width.
    let inset = page_border_rects(&page_sides("inset", 12), down);
    assert_eq!(inset, rects);
}

#[test]
fn stacks_the_parts_of_a_page_border_in_whole_dots_from_its_outer_edges() {
    // `thinThickThinMediumGap` at 3 pt: thin lines and gaps of 1.5 pt, 12.5 dots of 0.12 pt,
    // and the line of 3 pt, 25 dots. Where page border lines round down, every part takes whole
    // dots, 12, 12, 25, 12 and 12, one after the other from each side's outer edge.
    let down =
        target_where(|quirks| quirks.page_border_lines == crate::quirks::PageBorderLines::Down);
    let rects = page_border_rects(&page_sides("thinThickThinMediumGap", 24), down);
    // The top's and the bottom's lines, as their tops and thicknesses: the black rectangles that
    // run across more than half the box, whichever corners they nest at.
    let across: Vec<[i64; 2]> = rects
        .iter()
        .filter(|(rect, red)| rect[2] > 28200 && *red == 0)
        .map(|(rect, _)| [rect[1], rect[3]])
        .collect();
    assert_eq!(across.len(), 6);
    assert!(across.contains(&[2400, 144]));
    assert!(across.contains(&[2688, 300]));
    assert!(across.contains(&[3132, 144]));
    // The bottom side keeps the order of the parts from the top, and ends at its outer edge.
    let bottom = across.iter().map(|rect| rect[0] + rect[1]).max().unwrap();
    assert!(across.contains(&[bottom - 144, 144]));
    assert!(across.contains(&[bottom - 588, 300]));
    assert!(across.contains(&[bottom - 876, 144]));
}

#[test]
fn paints_the_gaps_of_a_page_border_white_from_the_outer_edge_in() {
    // `thinThickThinMediumGap` at 3 pt in whole dots: lines and gaps of 1.44 pt and the middle
    // line of 3 pt. Where the gaps are white, each side is drawn part by part from its outer
    // edge, the gaps white between the black lines; else the gaps stay empty.
    let gaps = |test: &dyn Fn(&crate::quirks::Quirks) -> bool| {
        // The tops, thicknesses and red of the rectangles across more than half the box.
        page_border_rects(
            &page_sides("thinThickThinMediumGap", 24),
            target_where(test),
        )
        .into_iter()
        .filter(|(rect, _)| rect[2] > 28200)
        .map(|(rect, red)| [rect[1], rect[3], i64::from(red)])
        .collect::<Vec<_>>()
    };
    let white = gaps(&|quirks| {
        quirks.page_border_gaps == crate::quirks::PageBorderGaps::White
            && quirks.page_border_lines == crate::quirks::PageBorderLines::Down
    });
    let top = [
        [2400, 144, 0],
        [2544, 144, 255],
        [2688, 300, 0],
        [2988, 144, 255],
        [3132, 144, 0],
    ];
    assert_eq!(white[..5], top, "{white:?}");
    let bottom = white[5][0] + white[5][1];
    let outer_in = [
        [bottom - 144, 144, 0],
        [bottom - 288, 144, 255],
        [bottom - 588, 300, 0],
        [bottom - 732, 144, 255],
        [bottom - 876, 144, 0],
    ];
    assert_eq!(white[5..], outer_in, "{white:?}");
    let empty = gaps(&|quirks| quirks.page_border_gaps == crate::quirks::PageBorderGaps::Empty);
    assert_eq!(empty.len(), 6, "{empty:?}");
    assert!(empty.iter().all(|rect| rect[2] == 0), "{empty:?}");
}

/// The black rectangles and the other ones of a page border of single lines of 1.5 pt, 24 pt
/// from the page, whose sides named in `shadowed` have a shadow, each list sorted.
fn shadowed_page_rects(shadowed: &[&str], shadows: PageBorderShadows) -> [Vec<[i64; 4]>; 2] {
    let sides = ["top", "left", "bottom", "right"]
        .map(|side| {
            let shadow = shadowed.contains(&side);
            format!(
                r#"<w:{side} w:val="single" w:sz="12" w:space="24" w:color="C00000" w:shadow="{}"/>"#,
                u8::from(shadow)
            )
        })
        .concat();
    let target = target_where(|quirks| {
        quirks.page_border_shadows == shadows
            && (shadows == PageBorderShadows::Unknown
                || quirks.page_border_lines == crate::quirks::PageBorderLines::Down)
    });
    let (mut bars, mut lines): (Vec<_>, Vec<_>) = page_border_rects(&sides, target)
        .into_iter()
        .partition(|(_, red)| *red == 0);
    bars.sort_unstable();
    lines.sort_unstable();
    [bars, lines].map(|rects| rects.into_iter().map(|(rect, _)| rect).collect())
}

#[test]
fn draws_black_bars_beside_the_bottom_and_the_right_of_a_page_border_with_shadows() {
    // Word 16 for Windows on a Letter page: each line is 1.44 pt wide and lies its width further
    // in than without the shadow, and the bars fill that room at the bottom and the right. Its
    // PDF has the right and the bottom side a dot further, by its writer's page offsets.
    let all = ["top", "left", "bottom", "right"];
    let [bars, lines] = shadowed_page_rects(&all, PageBorderShadows::Bars);
    assert_eq!(
        bars,
        [
            [2688, 76656, 55824, 144],
            [58512, 76656, 288, 144],
            [58656, 2688, 144, 73824],
            [58656, 76512, 144, 288],
        ]
    );
    assert_eq!(
        lines,
        [
            [2544, 2544, 144, 74112],
            [2544, 2544, 56112, 144],
            [2544, 76512, 56112, 144],
            [58512, 2544, 144, 74112],
        ]
    );
    let [bars, lines] = shadowed_page_rects(&all, PageBorderShadows::Unknown);
    assert_eq!(bars, [[0; 4]; 0]);
    assert!(
        lines.iter().any(|line| line[..2] == [2400, 2400]),
        "{lines:?}"
    );
}

#[test]
fn runs_the_shadowed_sides_of_a_page_border_over_the_sides_without_a_shadow() {
    // Word 16 for Windows: the top with a shadow runs from the left side's outer edge to the
    // right side's, with a black bar above it over the right side.
    let [bars, lines] = shadowed_page_rects(&["top"], PageBorderShadows::Bars);
    assert_eq!(bars, [[58656, 2400, 144, 144]]);
    assert!(lines.contains(&[2400, 2544, 56400, 144]), "{lines:?}");
    // The bottom's bar starts at the left side's outer edge; over the right side, the bar lies
    // above the line.
    let [bars, lines] = shadowed_page_rects(&["bottom"], PageBorderShadows::Bars);
    assert_eq!(bars, [[2400, 76656, 56256, 144], [58656, 76512, 144, 144]]);
    assert!(lines.contains(&[2400, 76512, 56256, 144]), "{lines:?}");
    assert!(lines.contains(&[58656, 76656, 144, 144]), "{lines:?}");
    // The sides down with a shadow keep the bottom across the room of both.
    let [bars, lines] = shadowed_page_rects(&["left", "right"], PageBorderShadows::Bars);
    assert_eq!(bars, [[58656, 2544, 144, 74112]]);
    assert!(lines.contains(&[2400, 76656, 56400, 144]), "{lines:?}");
}

/// The top in half-EMUs of a shape centered on the margins with `wrap`, in the header or in
/// the body, before a paragraph that does or does not refer to a footnote of eight lines,
/// where the margins of a drawing count from `area` in compatibility mode `mode`.
fn centered_shape_top(
    in_header: bool,
    wrap: &str,
    with_note: bool,
    area: &str,
    mode: u32,
    extra_header_lines: usize,
) -> i64 {
    use crate::layout::testing::{AnchoredShape, shape_top};
    use crate::testing::Replaced as _;
    let shape = AnchoredShape {
        across: ("margin", 0),
        down: ("margin", 0),
        size: (914_400, 254_000),
        wrap,
        outline: Some(12_700),
        text: None,
    };
    let drawing = shape.drawing().replaced(
        "<wp:posOffset>0</wp:posOffset></wp:positionV>",
        "<wp:align>center</wp:align></wp:positionV>",
    );
    let drawing = format!("<w:p><w:r>{drawing}</w:r></w:p>");
    let extra: String = (0..extra_header_lines)
        .map(|_| "<w:p><w:r><w:t>h</w:t></w:r></w:p>")
        .collect();
    let reference = if with_note {
        r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#
    } else {
        ""
    };
    let text = format!("<w:p><w:r><w:t>a</w:t></w:r>{reference}</w:p>");
    let settings = format!(
        r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#
    );
    let mut parts = if in_header {
        docx(&format!("{text}<w:sectPr>{HEADER_REFERENCE}</w:sectPr>")).word_part(
            "h1",
            "header",
            "h1.xml",
            "hdr",
            &format!("{drawing}{extra}"),
        )
    } else if extra_header_lines > 0 {
        docx(&format!(
            "{drawing}{text}<w:sectPr>{HEADER_REFERENCE}</w:sectPr>"
        ))
        .word_part("h1", "header", "h1.xml", "hdr", &extra)
    } else {
        docx(&format!("{drawing}{text}"))
    }
    .plain_styles()
    .word_part("s0", "settings", "settings.xml", "settings", &settings);
    if with_note {
        let lines: Vec<String> = ('b'..='i').map(|ch| format!("<w:t>{ch}</w:t>")).collect();
        let note = format!(
            r#"<w:footnote w:id="1"><w:p><w:r>{}</w:r></w:p></w:footnote>"#,
            lines.join("<w:br/>")
        );
        parts = parts.word_part("t0", "footnotes", "footnotes.xml", "footnotes", &note);
    }
    let bytes = parts.zip().unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        overrides: crate::profile::Overrides::default().with_quirk("StoryMarginArea", area),
        ..crate::Options::base()
    };
    shape_top(
        &crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value,
    )
}

#[test]
fn keeps_a_header_drawing_without_wrapping_above_the_footnotes_where_the_body_area_counts() {
    use crate::layout::testing::SQUARE_WRAP;
    // A shape of the header on a page whose footnote takes the body's end up. Where the area of
    // the body counts in mode 15+, a shape without wrapping centers above the footnotes and lies
    // higher than on a page without them; a shape that wraps the text keeps its place, as both do
    // where the section's margins count, in mode 14, or when a tall header pushes past the top
    // margin.
    let top = |wrap: &str, with_note: bool, area: &str| {
        centered_shape_top(true, wrap, with_note, area, 15, 0)
    };
    let unwrapped = "<wp:wrapNone/>";
    for area in ["SectionMargins", "BodyArea"] {
        assert_eq!(top(SQUARE_WRAP, true, area), top(SQUARE_WRAP, false, area));
    }
    assert_eq!(
        top(unwrapped, true, "SectionMargins"),
        top(unwrapped, false, "SectionMargins")
    );
    assert!(top(unwrapped, true, "BodyArea") < top(unwrapped, false, "BodyArea"));
    // Below compatibility mode 15, footnotes do not shrink the margin area.
    assert_eq!(
        centered_shape_top(true, unwrapped, true, "BodyArea", 14, 0),
        centered_shape_top(true, unwrapped, false, "BodyArea", 14, 0)
    );
    // In mode 15, a tall header pushing past the top margin suppresses footnote push for header
    // and footer drawings.
    assert_eq!(
        centered_shape_top(true, unwrapped, true, "BodyArea", 15, 8),
        centered_shape_top(true, unwrapped, false, "BodyArea", 15, 8)
    );
}

#[test]
fn keeps_a_body_drawing_above_the_footnotes_found_on_its_page_where_the_body_area_counts() {
    use crate::layout::testing::SQUARE_WRAP;
    // A shape of the body, anchored before the reference of a footnote on the same page. Where
    // the area of the body counts in mode 15+, it centers above the footnotes, which only the
    // pass after the first knows when the shape is placed, with or without wrapping, even under
    // a tall header; below mode 15 or where the section's margins count, it keeps its place.
    let top = |wrap: &str, with_note: bool, area: &str| {
        centered_shape_top(false, wrap, with_note, area, 15, 0)
    };
    let unwrapped = "<wp:wrapNone/>";
    for wrap in [unwrapped, SQUARE_WRAP] {
        assert_eq!(
            top(wrap, true, "SectionMargins"),
            top(wrap, false, "SectionMargins")
        );
        assert!(top(wrap, true, "BodyArea") < top(wrap, false, "BodyArea"));
    }
    assert_eq!(
        top(unwrapped, true, "BodyArea"),
        top(SQUARE_WRAP, true, "BodyArea")
    );
    assert_eq!(
        centered_shape_top(false, unwrapped, true, "BodyArea", 14, 0),
        centered_shape_top(false, unwrapped, false, "BodyArea", 14, 0)
    );
    assert!(
        centered_shape_top(false, unwrapped, true, "BodyArea", 15, 8)
            < centered_shape_top(false, unwrapped, false, "BodyArea", 15, 8)
    );
}

/// The baseline of the body's character `a`, the one line of a section whose `w:vAlign` is
/// `align`, with a footnote referenced from that line when `note` holds, under the variant
/// `variant` of `AlignmentWithNotes`.
fn aligned_line(align: &str, note: bool, variant: &str) -> i64 {
    let footnote = r#"<w:footnote w:id="1"><w:p><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#;
    let reference = if note {
        r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#
    } else {
        ""
    };
    let body = format!(
        r#"<w:p><w:r><w:t>a</w:t></w:r>{reference}</w:p><w:sectPr><w:vAlign w:val="{align}"/></w:sectPr>"#
    );
    let bytes = docx(&body)
        .plain_styles()
        .word_part("t0", "footnotes", "footnotes.xml", "footnotes", footnote)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        overrides: crate::profile::Overrides::default().with_quirk("AlignmentWithNotes", variant),
        ..crate::Options::base()
    };
    let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
        .unwrap()
        .value;
    find(&list, 'a').2
}

#[test]
fn keeps_a_centered_page_with_a_footnote_at_the_top_where_the_target_does() {
    // Without a footnote, both variants center the line: it lies below the line of a page
    // whose section is top-aligned.
    let top = aligned_line("top", false, "AlignsPage");
    for variant in ["AlignsPage", "TopWithNotes"] {
        assert!(aligned_line("center", false, variant) > top, "{variant}");
        assert!(aligned_line("bottom", false, variant) > top, "{variant}");
    }
    // With a footnote, the plain reading centers the line in the room above the footnote, and
    // Word's variant keeps it at the top margin.
    let top_with_note = aligned_line("top", true, "AlignsPage");
    assert_eq!(top_with_note, top);
    for align in ["center", "bottom"] {
        assert!(aligned_line(align, true, "AlignsPage") > top, "{align}");
        assert_eq!(aligned_line(align, true, "TopWithNotes"), top, "{align}");
    }
}

#[test]
fn centers_a_page_that_breaks_at_a_table_row() {
    let layout = |align: &str, mid: &str| {
        let lead = "<w:p><w:r><w:t>a</w:t></w:r></w:p>".repeat(3);
        let sect = format!(
            r#"<w:sectPr><w:pgSz w:w="11906" w:h="2120"/><w:pgMar w:top="400" w:right="720" w:bottom="400" w:left="720"/><w:vAlign w:val="{align}"/></w:sectPr>"#
        );
        let body = format!("{lead}{mid}<w:p><w:r><w:t>z</w:t></w:r></w:p>{sect}");
        let bytes = docx(&body).plain_styles().zip().unwrap();
        let package =
            f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let list = crate::layout(
            &package,
            (&Fake, &crate::ArtPictures::new()),
            &crate::Options::base(),
        )
        .unwrap()
        .value;
        assert_eq!(list.pages().len(), 2);
        find(&list, 'a').2
    };
    let table_split = concat!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
        r#"<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>"#,
        r#"<w:p/><w:p/><w:p/><w:p/></w:tc></w:tr></w:tbl>"#
    );
    let table_whole = concat!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
        r#"<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:trPr><w:cantSplit/></w:trPr>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p/><w:p/><w:p/><w:p/></w:tc></w:tr></w:tbl>"#
    );
    assert!(layout("center", table_split) > layout("top", table_split));
    assert!(layout("center", table_whole) > layout("top", table_whole));
}

/// The box of a path in hundredths of a point, with its fill color.
type PathBox = ([i64; 4], f_office_paint::Rgb);

/// The box of a group's clip in hundredths of a point, with the paths that the group holds.
type GroupBox = ([i64; 4], Vec<PathBox>);

/// The outline width of a group of stroked rectangles in half-EMUs, with the box of each of its
/// rectangles in hundredths of a point and its fill color.
type StrokedBox = (i64, Vec<PathBox>);

/// What the first page of a document with an art page border shows.
struct ArtPage {
    /// The box of each path in hundredths of a point, with its fill color.
    paths: Vec<PathBox>,
    /// The box of each group's clip, with the paths that the group holds.
    groups: Vec<GroupBox>,
    /// Each group of stroked rectangles, with its rectangles.
    stroked: Vec<StrokedBox>,
    /// Each warning's kind with its count.
    warnings: Vec<(&'static str, u32)>,
}

/// The box of the points of `commands` in hundredths of a point, or `None` when they have none.
fn hundredths_box(commands: &[f_office_paint::PathCommand]) -> Option<[i64; 4]> {
    let hundredths = |length: f_office_units::Length| {
        length.units() * 100 / f_office_units::Length::UNITS_PER_POINT
    };
    let mut points = commands
        .iter()
        .copied()
        .flat_map(|mut command| command.points_mut().map(|point| *point).collect::<Vec<_>>());
    let first = points.next()?;
    let mut bounds = [first.x, first.y, first.x, first.y];
    for point in points {
        bounds = [
            bounds[0].min(point.x),
            bounds[1].min(point.y),
            bounds[2].max(point.x),
            bounds[3].max(point.y),
        ];
    }
    Some(bounds.map(hundredths))
}

/// The box and color of each path of `items`.
fn path_boxes(items: &[f_office_paint::Item]) -> Vec<PathBox> {
    items
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Path(path) => Some((hundredths_box(&path.commands)?, path.color)),
            _ => None,
        })
        .collect()
}

/// The first page of a Letter document whose page border is `apples` at 16 pt on every side in
/// `color`, 24 pt from the page, laid out with the art pictures `pictures` for a target whose
/// quirk `ArtPageBorders` is `art`.
fn art_border_paths(
    pictures: &crate::ArtPictures,
    art: crate::quirks::ArtPageBorders,
    color: &str,
) -> ArtPage {
    let sides = ["top", "left", "bottom", "right"]
        .map(|side| {
            format!(r#"<w:{side} w:val="apples" w:sz="16" w:space="24" w:color="{color}"/>"#)
        })
        .concat();
    let section = format!(
        r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:pgBorders w:offsetFrom="page">{sides}</w:pgBorders>"#
    );
    let bytes = package(&p("a"), &p("h"), &section);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        configuration: crate::Configuration::of(target_where(|quirks| {
            quirks.art_page_borders == art
        })),
        ..crate::Options::base()
    };
    let laid_out = crate::layout(&package, (&Fake, pictures), &options).unwrap();
    // The border is one group of the page's items, without a clip, whose every point the
    // writer places.
    let border: Vec<&[f_office_paint::Item]> = laid_out.value.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Group(group)
                if group.places == f_office_paint::GroupPlaces::Points && group.clip.is_none() =>
            {
                Some(group.items.as_slice())
            }
            _ => None,
        })
        .collect();
    assert!(border.len() <= 1, "one group for the border");
    let items = border.first().copied().unwrap_or_default();
    let paths = path_boxes(items);
    let groups = items
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Group(group) => Some((
                hundredths_box(&group.clip.as_ref()?.commands)?,
                path_boxes(&group.items),
            )),
            _ => None,
        })
        .collect();
    let hundredths = |length: f_office_units::Length| {
        length.units() * 100 / f_office_units::Length::UNITS_PER_POINT
    };
    let stroked = items
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Group(group) => match group.places {
                f_office_paint::GroupPlaces::Stroked { width } => Some((
                    width.units(),
                    group
                        .items
                        .iter()
                        .filter_map(|item| match item {
                            f_office_paint::Item::Rect(rect) => Some((
                                [
                                    hundredths(rect.x),
                                    hundredths(rect.y),
                                    hundredths(rect.x + rect.width),
                                    hundredths(rect.y + rect.height),
                                ],
                                rect.color,
                            )),
                            _ => None,
                        })
                        .collect(),
                )),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let mut warnings: Vec<(&'static str, u32)> = laid_out
        .warnings
        .iter()
        .map(|(warning, count)| (warning.kind(), count))
        .collect();
    warnings.sort_unstable();
    ArtPage {
        paths,
        groups,
        stroked,
        warnings,
    }
}

/// Art pictures of `apples` at 16 pt: the whole square of each picture of the top side in
/// black, a run from corner to corner along the left side in black, and the top left corner's
/// square in red.
fn apples_pictures() -> crate::ArtPictures {
    let text = "f-office art pictures 3\n\
                style apples 16\n\
                part top repeat\n\
                shape 0 0 0 evenodd\n\
                ring 0 0 L 1000000 0 L 1000000 1000000 L 0 1000000\n\
                part left span\n\
                shape 0 0 0 nonzero\n\
                ring 0 0 L 1000000 0 L 1000000 1000000\n\
                part top-left corner\n\
                shape 255 0 0 nonzero\n\
                ring 0 0 Q 500000 0 1000000 1000000 C 0 1000000 0 500000 0 250000\n";
    let mut pictures = crate::ArtPictures::new();
    pictures.add(text.as_bytes()).unwrap();
    pictures
}

/// The blue of the sides of the art page border of the tests.
const ART_BLUE: f_office_paint::Rgb = f_office_paint::Rgb { r: 0, g: 0, b: 255 };

/// The boxes of the blue paths of `page` along the top side, from 24 pt to 39.96 pt down.
fn top_boxes(page: &ArtPage) -> Vec<[i64; 4]> {
    page.paths
        .iter()
        .filter(|(bounds, color)| *color == ART_BLUE && bounds[1] == 2400 && bounds[3] == 3996)
        .map(|(bounds, _)| *bounds)
        .collect()
}

#[test]
fn lays_the_pictures_of_an_art_side_between_corner_squares_of_whole_dots() {
    let page = art_border_paths(
        &apples_pictures(),
        crate::quirks::ArtPageBorders::Pictures,
        "0000FF",
    );
    assert_eq!(page.warnings, []);
    // The corner square is round(16 × 600 / 72) = 133 dots, 15.96 pt, from 24 pt. The top side
    // between the corners is 4434 dots: floor(4434 / 134) = 33 pictures of 134 dots, the last
    // 12 of them 135 dots, from 39.96 pt to 572.04 pt.
    let tops = top_boxes(&page);
    assert_eq!(tops.len(), 33);
    assert_eq!(
        [tops.first(), tops.get(20), tops.get(21), tops.last()],
        [
            Some(&[3996, 2400, 5604, 3996]),
            Some(&[36156, 2400, 37764, 3996]),
            Some(&[37764, 2400, 39384, 3996]),
            Some(&[55584, 2400, 57204, 3996]),
        ]
    );
}

#[test]
fn spans_an_art_side_from_corner_to_corner_and_keeps_the_colors_of_its_corner() {
    let page = art_border_paths(
        &apples_pictures(),
        crate::quirks::ArtPageBorders::Pictures,
        "0000FF",
    );
    let red = f_office_paint::Rgb { r: 255, g: 0, b: 0 };
    assert!(page.paths.contains(&([2400, 3996, 3996, 75204], ART_BLUE)));
    assert!(page.paths.contains(&([2400, 2400, 3996, 3996], red)));
    assert_eq!(page.paths.len(), 35);
}

#[test]
fn draws_the_shapes_of_a_clip_as_a_group_whose_clip_is_stretched_to_the_square() {
    let text = "f-office art pictures 3\n\
                style apples 16\n\
                part top-left corner\n\
                clip evenodd\n\
                ring 0 0 L 500000 0 L 500000 500000 L 0 500000\n\
                shape 0 0 0 nonzero\n\
                ring 0 0 L 1000000 0 L 1000000 1000000\n\
                end\n\
                shape 255 0 0 nonzero\n\
                ring 0 0 L 1000000 1000000 L 0 1000000\n";
    let mut pictures = crate::ArtPictures::new();
    pictures.add(text.as_bytes()).unwrap();
    let page = art_border_paths(&pictures, crate::quirks::ArtPageBorders::Pictures, "0000FF");
    // The square is 133 dots, 15.96 pt, from 24 pt: the clip covers its top left quarter, to
    // 24 pt + 7.98 pt.
    assert_eq!(
        page.groups,
        [(
            [2400, 2400, 3198, 3198],
            vec![([2400, 2400, 3996, 3996], ART_BLUE)]
        )]
    );
    let red = f_office_paint::Rgb { r: 255, g: 0, b: 0 };
    assert_eq!(page.paths, [([2400, 2400, 3996, 3996], red)]);
}

#[test]
fn draws_the_rectangles_of_a_picture_as_stroked_rectangles_of_their_width() {
    let text = "f-office art pictures 3\n\
                style apples 16\n\
                part top repeat\n\
                rect 0 0 0 250000 250000 750000 750000 140\n\
                part top-left corner\n\
                rect 255 0 0 0 0 500000 500000 280\n";
    let mut pictures = crate::ArtPictures::new();
    pictures.add(text.as_bytes()).unwrap();
    let page = art_border_paths(&pictures, crate::quirks::ArtPageBorders::Pictures, "0000FF");
    assert_eq!(page.paths, []);
    // The rectangles of the top side's 33 squares, black in the picture and so blue, join one
    // group of their width, 0.14 pt; the first square runs from 39.96 pt to 56.04 pt across and
    // from 24 pt to 39.96 pt down. The corner's red rectangle, of another width, has its own.
    let widths: Vec<_> = page
        .stroked
        .iter()
        .map(|(width, rects)| (*width, rects.len()))
        .collect();
    assert_eq!(widths, [(3_556, 33), (7_112, 1)]);
    assert_eq!(
        page.stroked[0].1.first(),
        Some(&([4398, 2799, 5202, 3597], ART_BLUE))
    );
    let red = f_office_paint::Rgb { r: 255, g: 0, b: 0 };
    assert_eq!(page.stroked[1].1, [([2400, 2400, 3198, 3198], red)]);
}

#[test]
fn draws_no_art_side_without_its_picture_or_on_a_target_that_does_not_draw_art() {
    use crate::quirks::ArtPageBorders;
    let page = art_border_paths(&crate::ArtPictures::new(), ArtPageBorders::Pictures, "auto");
    assert_eq!(
        (page.paths, page.warnings),
        (vec![], vec![("art-border-not-drawn", 1)])
    );
    let page = art_border_paths(&apples_pictures(), ArtPageBorders::NotDrawn, "auto");
    assert_eq!(page.paths, []);
    assert!(
        page.warnings
            .iter()
            .any(|(kind, _)| *kind == "value-not-supported"),
        "{:?}",
        page.warnings
    );
}

fn pushed_header_wrap_list(top_mar: i32, body: &str, area: &str) -> DisplayList {
    let shape = crate::layout::testing::AnchoredShape {
        across: ("margin", 0),
        down: ("margin", -24 * 12_700),
        size: (468 * 12_700, 60 * 12_700),
        wrap: "<wp:wrapTopAndBottom/>",
        outline: None,
        text: None,
    };
    let header = format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing());
    let sect = format!(
        r#"<w:sectPr>{HEADER_REFERENCE}<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="{top_mar}" w:right="1440" w:bottom="1440" w:left="1440" w:header="1440" w:footer="720"/></w:sectPr>"#
    );
    let settings = r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#;
    let bytes = docx(&format!("{body}{sect}"))
        .word_part("h1", "header", "h1.xml", "hdr", &header)
        .plain_styles()
        .word_part("s0", "settings", "settings.xml", "settings", settings)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        overrides: crate::profile::Overrides::default().with_quirk("StoryMarginArea", area),
        ..crate::Options::base()
    };
    crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
        .unwrap()
        .value
}

#[test]
fn header_floating_wraps_use_pushed_body_area_when_body_area_counts() {
    let body = "<w:p><w:r><w:t>a</w:t></w:r></w:p>";
    let section_y = find(&pushed_header_wrap_list(720, body, "SectionMargins"), 'a').2;
    let body_y = find(&pushed_header_wrap_list(720, body, "BodyArea"), 'a').2;
    let fixed_y = find(&pushed_header_wrap_list(-720, body, "BodyArea"), 'a').2;
    // With top=36 pt and header=72 pt, the single-line header pushes body_top to 82 pt.
    // Under BodyArea, the margin-relative wrap (-24 pt, 60 pt tall) reaches 36 pt (150 dots)
    // below body_top and pushes 'a' down by 150 dots.
    assert_eq!(body_y - section_y, 150);
    // Fixed top margin (-720 twips) is not pushed, so the wrap stays above body_top.
    assert!(fixed_y < section_y);
}

#[test]
fn continuation_table_row_below_header_wrap_keeps_page_top_border() {
    // 25 rows of 600 twips span two pages; thick outer top border (sz=48 = 6 pt) vs thin
    // insideH (sz=4 = 0.5 pt). Page 2's first row clears the pushed header wrap and must still
    // start a new page part with the 6 pt outer top border, matching page 1's first row.
    let row = |ch: char| {
        format!(
            r#"<w:tr><w:trPr><w:trHeight w:val="600" w:hRule="atLeast"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="9360" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{ch}</w:t></w:r></w:p></w:tc></w:tr>"#
        )
    };
    let rows: String = (0..25)
        .map(|i| row(if i == 0 { 'a' } else { 'b' }))
        .collect();
    let tbl = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="48" w:space="0" w:color="000000"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="000000"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="000000"/></w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="9360"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let list = pushed_header_wrap_list(720, &tbl, "BodyArea");
    let p1_first = find(&list, 'a');
    let p2_first = find_all(&list, 'b')
        .into_iter()
        .find(|g| g.0 == 1)
        .expect("table continues onto page 2");
    assert_eq!(p1_first.0, 0);
    assert_eq!(p2_first.2, p1_first.2);
}
