//! The lines of paragraphs: strike lines, underlines, revision bars, line heights, the line
//! grid and the spaces and room of East Asian text.

use f_office_paint::Item;
use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{
    EAST_ASIAN_FAKE, NORMAL, at, base, du, find, lay_out, on_base_with, p, pass_with, rects, table,
};
use crate::numbering::Numbering;
use crate::quirks::{
    DistributedGaps, GridMultipleLine, GridPitchUnit, GridSingleLine, GridStepsTop,
    NoBreakSpaceShare, TwipLengthUnit,
};

#[test]
fn draws_a_line_through_struck_text_at_the_strikeout_position() {
    let list = lay_out(
        "<w:p><w:r><w:rPr><w:strike/></w:rPr><w:t>a</w:t></w:r></w:p>",
        NORMAL,
        None,
    );
    let baseline = find(&list, 'a').2 * DOT;
    let lines: Vec<(i64, i64)> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) => Some((r.y.units(), r.height.units())),
            _ => None,
        })
        .collect();
    // At 10 pt, the strikeout's top is 250 units of the 1000 unit em above the baseline, 2.5 pt
    // or 10.42 device dots, and the line is 50 units thick, 0.5 pt or 2.08 device dots. Both
    // round to whole device dots.
    assert_eq!(lines, vec![(baseline - 10 * DOT, 2 * DOT)]);
}

#[test]
fn underlines_an_underlined_tab_across_its_space() {
    let list = lay_out(
        r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="2880"/></w:tabs></w:pPr><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>a</w:t><w:tab/></w:r></w:p>"#,
        NORMAL,
        None,
    );
    let (_, x, _) = find(&list, 'a');
    let mut spans: Vec<(i64, i64)> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) => Some((r.x.units(), r.x.units() + r.width.units())),
            _ => None,
        })
        .collect();
    spans.sort_unstable();
    // The glyph and its following underlined tab merge into one continuous underline running
    // from the glyph's start to the tab stop at 2 inches from the margin, each end on its
    // nearest device dot.
    let stop = 1440 * Length::UNITS_PER_TWIP + 2880 * Length::UNITS_PER_TWIP;
    assert_eq!(spans, vec![(x, stop)]);
}

#[test]
fn marks_a_line_with_a_tracked_change_in_the_margin() {
    let changed = lay_out(
        r#"<w:p><w:r><w:t>a</w:t></w:r><w:ins w:author="A"><w:r><w:t>b</w:t></w:r></w:ins></w:p><w:p><w:r><w:t>c</w:t></w:r></w:p>"#,
        NORMAL,
        None,
    );
    // The 72 pt margin puts the bar at 36 pt, three device dots wide, from the top of the
    // changed line. The line after it has no change and no bar.
    let bars: Vec<_> = rects(&changed, 0)
        .into_iter()
        .filter(|r| r.0 == 150 && r.2 == 3)
        .collect();
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].1, 300);
    let plain = lay_out(&p("a"), NORMAL, None);
    assert!(rects(&plain, 0).iter().all(|r| r.0 != 150));
}

#[test]
fn marks_the_line_of_a_changed_or_inserted_paragraph_mark() {
    let bars = |mark: &str| {
        let body = format!("{}<w:p><w:pPr><w:rPr>{mark}</w:rPr></w:pPr></w:p>", p("a"));
        let list = lay_out(&body, NORMAL, None);
        rects(&list, 0)
            .into_iter()
            .filter(|r| r.0 == 150 && r.2 == 3)
            .map(|r| r.1)
            .collect::<Vec<_>>()
    };
    // The empty second paragraph's line starts at 1640 twips, 341.67 device dots, which the
    // rectangles of the test round down.
    let second = 1640 * Length::UNITS_PER_TWIP / DOT;
    // A formatting change of the mark and an inserted mark mark its line.
    assert_eq!(
        bars(r#"<w:rPrChange w:author="A"><w:rPr><w:b/></w:rPr></w:rPrChange>"#),
        [second]
    );
    assert_eq!(bars(r#"<w:ins w:author="A"/>"#), [second]);
    // A deleted mark, and a mark without a change, do not.
    assert_eq!(bars(r#"<w:del w:author="A"/>"#), [] as [i64; 0]);
    assert_eq!(bars("<w:b/>"), [] as [i64; 0]);
}

#[test]
fn puts_the_underline_on_whole_device_dots() {
    let list = lay_out(
        r#"<w:p><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>a</w:t></w:r></w:p>"#,
        NORMAL,
        None,
    );
    let line = list.pages()[0].items().iter().find_map(|item| match item {
        Item::Rect(rect) => Some((rect.y.units(), rect.height.units())),
        _ => None,
    });
    // The fake font puts the underline 1 pt (4.17 device dots) below the baseline and makes
    // it 0.5 pt (2.08 device dots) thick at 10 pt. Both round to whole device dots.
    let baseline = base(1440) * DOT;
    assert_eq!(line, Some((baseline + 4 * DOT, 2 * DOT)));
}

/// Styles whose run defaults have the run properties `fonts`.
fn run_defaults(fonts: &str) -> String {
    format!(
        r"<w:docDefaults><w:rPrDefault><w:rPr>{fonts}</w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults>{NORMAL}"
    )
}

/// The places of `中1a文` between its four characters, in units, laid out with `styles`.
fn east_asian_gaps(body: &str, styles: &str) -> [i64; 3] {
    let list = lay_out(body, styles, None);
    let x = |ch: char| find(&list, ch).1;
    [x('1') - x('中'), x('a') - x('1'), x('文') - x('a')]
}

#[test]
fn spaces_east_asian_letters_from_digits_and_latin_letters() {
    // Glyphs of the fake font are 5 pt wide at 10 pt. A quarter em, 2.5 pt, goes between an
    // ideograph and a digit or a Latin letter, on either side, and not between a digit and a
    // letter, when the run defaults name a font made for East Asian text in their East Asian
    // slot.
    let pt = |v: i64| v * 25_400 / 2;
    let styles = run_defaults(&format!(r#"<w:rFonts w:eastAsia="{EAST_ASIAN_FAKE}"/>"#));
    assert_eq!(
        east_asian_gaps(&p("中1a文"), &styles),
        [pt(15), pt(10), pt(15)]
    );
    // A paragraph can turn either space off.
    let off = r#"<w:p><w:pPr><w:autoSpaceDN w:val="0"/></w:pPr><w:r><w:t>中1a文</w:t></w:r></w:p>"#;
    assert_eq!(east_asian_gaps(off, &styles), [pt(10), pt(10), pt(15)]);
    // A theme font counts even where the theme has no face for it.
    let themed = run_defaults(r#"<w:rFonts w:eastAsiaTheme="minorEastAsia"/>"#);
    assert_eq!(
        east_asian_gaps(&p("中1a文"), &themed),
        [pt(15), pt(10), pt(15)]
    );
}

#[test]
fn gives_no_east_asian_space_without_an_east_asian_default_font() {
    // Without an East Asian font in the run defaults, or with a Latin one, there is no space,
    // even for text whose style names an East Asian face and language.
    let pt = |v: i64| v * 25_400 / 2;
    let language = format!(
        r#"{NORMAL}<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:rFonts w:eastAsia="{EAST_ASIAN_FAKE}"/><w:lang w:eastAsia="zh-CN"/></w:rPr></w:style>"#
    );
    let latin = run_defaults(r#"<w:rFonts w:eastAsia="Fake Sans"/>"#);
    for styles in [language.as_str(), NORMAL, &latin] {
        assert_eq!(east_asian_gaps(&p("中1a文"), styles), [pt(10); 3]);
    }
}

#[test]
fn skips_east_asian_auto_space_around_header_and_footer_page_fields() {
    use crate::layout::testing::Fake;
    use crate::testing::{WordParts, docx};

    // Glyphs of the fake font are 5 pt wide at 10 pt, and autoSpaceDN adds 2.5 pt (5 half-pt)
    // between an East Asian character and a digit. In headers and footers, dynamic PAGE and
    // NUMPAGES fields skip automatic spacing on both sides, while literal digits, SECTIONPAGES,
    // and body PAGE fields keep it.
    let half_pt = |v: i64| v * 25_400 / 2;
    let styles = run_defaults(&format!(r#"<w:rFonts w:eastAsia="{EAST_ASIAN_FAKE}"/>"#));
    let fld = |instr: &str, cached: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{cached}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let sect = r#"<w:sectPr><w:footerReference w:type="default" r:id="fDef"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    let body = format!(
        r"<w:p><w:r><w:t>第</w:t></w:r>{}<w:r><w:t>頁</w:t></w:r></w:p>{sect}",
        fld("PAGE", "1")
    );
    let footer = format!(
        concat!(
            r#"<w:p><w:r><w:t>第</w:t></w:r>{}<w:r><w:t>頁</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>共</w:t></w:r><w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>1</w:t></w:r></w:fldSimple><w:r><w:t>頁</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>附6頁</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>節</w:t></w:r>{}<w:r><w:t>頁</w:t></w:r></w:p>"#,
        ),
        fld("PAGE", "1"),
        fld("SECTIONPAGES", "1"),
    );
    let bytes = docx(&body)
        .word_part("rStyles", "styles", "styles.xml", "styles", &styles)
        .word_part("fDef", "footer", "footer1.xml", "ftr", &footer)
        .zip()
        .unwrap();
    let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &pkg,
        (&Fake, &crate::ArtPictures::new()),
        &crate::Options::base(),
    )
    .unwrap()
    .value;
    let mut by_line: std::collections::BTreeMap<i64, Vec<i64>> = std::collections::BTreeMap::new();
    for item in list.pages()[0].items() {
        if let Item::Glyphs(run) = item {
            for glyph in &run.glyphs {
                by_line
                    .entry(glyph.y.units())
                    .or_default()
                    .push(glyph.x.units());
            }
        }
    }
    let gaps: Vec<Vec<i64>> = by_line
        .into_values()
        .map(|xs| xs.windows(2).map(|w| w[1] - w[0]).collect())
        .collect();
    assert_eq!(
        gaps,
        vec![
            vec![half_pt(15), half_pt(15)], // body PAGE: keeps autoSpaceDN
            vec![half_pt(10), half_pt(10)], // footer PAGE: skips autoSpaceDN
            vec![half_pt(10), half_pt(10)], // footer fldSimple NUMPAGES: skips autoSpaceDN
            vec![half_pt(15), half_pt(15)], // footer literal digit: keeps autoSpaceDN
            vec![half_pt(15), half_pt(15)], // footer SECTIONPAGES: keeps autoSpaceDN
        ]
    );
}

/// How far `b` lies from `a` in a filled justified line that starts with `a`, a no-break space
/// and `b`, laid out with `styles` in compatibility `mode` on the base target with the variant
/// `share`.
fn no_break_gap(styles: &str, mode: u32, share: NoBreakSpaceShare) -> i64 {
    no_break_gap_after(r#"<w:r><w:t xml:space="preserve">a"#, styles, mode, share)
}

/// [`no_break_gap`] where `start` opens the run of the no-break space, after the runs before it.
fn no_break_gap_after(start: &str, styles: &str, mode: u32, share: NoBreakSpaceShare) -> i64 {
    let text = format!("\u{a0}b {}", "c ".repeat(80));
    let body =
        format!(r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr>{start}{text}</w:t></w:r></w:p>"#);
    let target = on_base_with(|profile| profile.with_variant(share));
    let list = pass_with(
        &body,
        (styles, Some(mode)),
        None,
        Numbering::default(),
        target,
    )
    .list;
    find(&list, 'b').1 - find(&list, 'a').1
}

#[test]
fn stretches_a_no_break_space_below_mode_15_with_east_asian_run_defaults() {
    use NoBreakSpaceShare::{EastAsianDefaults, None as Kept};
    let east_asian = run_defaults(&format!(r#"<w:rFonts w:eastAsia="{EAST_ASIAN_FAKE}"/>"#));
    let latin = run_defaults(r#"<w:rFonts w:eastAsia="Fake Sans"/>"#);
    let template = format!("<w:docDefaults><w:pPrDefault/></w:docDefaults>{NORMAL}");
    for styles in [east_asian.as_str(), &template] {
        let kept = no_break_gap(styles, 12, Kept);
        assert!(no_break_gap(styles, 12, EastAsianDefaults) > kept);
        assert!(no_break_gap(styles, 14, EastAsianDefaults) > kept);
        // From mode 15 the no-break space keeps its width.
        assert_eq!(
            no_break_gap(styles, 15, EastAsianDefaults),
            no_break_gap(styles, 15, Kept)
        );
    }
    // A Latin face in the East Asian slot, and run defaults without one, keep its width too.
    for styles in [latin.as_str(), NORMAL] {
        assert_eq!(
            no_break_gap(styles, 12, EastAsianDefaults),
            no_break_gap(styles, 12, Kept)
        );
    }
}

#[test]
fn keeps_the_width_of_a_no_break_space_that_starts_a_text_object() {
    use NoBreakSpaceShare::{EastAsianDefaults, None as Kept};
    let template = format!("<w:docDefaults><w:pPrDefault/></w:docDefaults>{NORMAL}");
    let gap = |start: &str, share| no_break_gap_after(start, &template, 12, share);
    let kept = gap(r#"<w:r><w:t xml:space="preserve">a"#, Kept);
    // A run with another revision ID starts a text object at the no-break space.
    let apart = r#"<w:r><w:t>a</w:t></w:r><w:r w:rsidR="00100001"><w:t xml:space="preserve">"#;
    assert_eq!(gap(apart, EastAsianDefaults), kept);
    // A run written as the one before continues its text object.
    let alike = r#"<w:r><w:t>a</w:t></w:r><w:r><w:t xml:space="preserve">"#;
    assert!(gap(alike, EastAsianDefaults) > kept);
}

#[test]
fn keeps_own_no_break_space_width_at_run_start_under_east_asian_defaults() {
    use crate::body::Body;
    use crate::layout::testing::{base_context, parse, sections_of};
    use crate::layout::{Layout, Stories};
    use crate::ns::W;
    use crate::quirks::FixedSpaceWidths;
    use crate::reader::PartReader;
    use crate::styles::{FontTable, Settings, Styles, Theme};
    use crate::text::{Shaper, ShaperSettings};
    use f_office_fonts::{FamilyName, FontId};

    /// A font whose plain space (400) and no-break space (700) have distinct advances.
    struct WideNbsp;
    impl crate::Fonts for WideNbsp {
        fn face(&self, _: &FamilyName, _: bool, _: bool) -> Option<crate::ChosenFace> {
            Some(crate::ChosenFace {
                font: FontId::from_index(0),
                metrics: crate::FaceMetrics {
                    units_per_em: 1000,
                    hhea_ascender: 800,
                    hhea_descender: -200,
                    ..crate::FaceMetrics::default()
                },
                stands_in: false,
                synthetic_bold: false,
                synthetic_italic: false,
            })
        }
        fn glyph(&self, _: FontId, ch: char) -> Option<u32> {
            Some(ch as u32)
        }
        fn advance(&self, _: FontId, glyph: u32) -> Option<u16> {
            Some(match char::from_u32(glyph) {
                Some(' ') => 400,
                Some('\u{00A0}') => 700,
                _ => 500,
            })
        }
    }

    let gap = |runs: &str, styles_xml: &str| {
        let bdoc = parse(&format!(
            r#"<w:body xmlns:w="{W}"><w:p>{runs}</w:p></w:body>"#
        ));
        let body = Body::read(
            &mut PartReader::new(&bdoc),
            bdoc.root().unwrap(),
            (
                crate::reader::settings::ReaderSettings::base(),
                crate::mode::ModeRules::default(),
            ),
        );
        let sdoc = parse(&format!(
            r#"<w:styles xmlns:w="{W}">{styles_xml}</w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&sdoc), sdoc.root().unwrap());
        let settings = Settings::default();
        let profile = crate::profile::Profile::base().with_variant(FixedSpaceWidths::DashWidths);
        let quirks = profile.quirks();
        let mut context = base_context(&styles, &settings);
        context.quirks = quirks;
        let stories = context.for_stories();
        let shaper = ShaperSettings::of(&settings, &quirks, context.device.dot_size());
        let sections = sections_of(&body, &Stories::default());
        let pass = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&WideNbsp, &Theme::default(), &FontTable::default(), &shaper),
        )
        .run_with_wraps(&body);
        find(&pass.list, 'b').1 - find(&pass.list, 'a').1
    };

    let ea_defaults = run_defaults(r#"<w:rFonts w:eastAsiaTheme="minorEastAsia"/>"#);
    let latin_defaults = run_defaults(r#"<w:rFonts w:eastAsia="Fake Sans"/>"#);
    let mid_run = r#"<w:r><w:t xml:space="preserve">a&#xA0;b</w:t></w:r>"#;
    let new_run = r#"<w:r><w:t>a</w:t></w:r><w:r w:rsidR="00100001"><w:t xml:space="preserve">&#xA0;b</w:t></w:r>"#;

    // Without East Asian run defaults, both mid-run and run-start U+00A0 use U+0020 width.
    assert_eq!(gap(new_run, &latin_defaults), gap(mid_run, &latin_defaults));
    // With East Asian run defaults, mid-run U+00A0 after ASCII uses U+0020 width while run-start
    // U+00A0 runs and U+00A0 runs after an East Asian glyph keep their own wider glyph advance.
    assert_eq!(gap(mid_run, &ea_defaults), gap(mid_run, &latin_defaults));
    assert!(gap(new_run, &ea_defaults) > gap(mid_run, &ea_defaults));
    let two_new = r#"<w:r><w:t>a</w:t></w:r><w:r w:rsidR="00100001"><w:t xml:space="preserve">&#xA0;&#xA0;b</w:t></w:r>"#;
    let two_mid = r#"<w:r><w:t xml:space="preserve">a&#xA0;&#xA0;b</w:t></w:r>"#;
    let after_cjk = r#"<w:r><w:t xml:space="preserve">a甲&#xA0;&#xA0;b</w:t></w:r>"#;
    let after_cjk_sp = r#"<w:r><w:t xml:space="preserve">a甲 &#xA0;b</w:t></w:r>"#;
    assert!(gap(two_new, &ea_defaults) > gap(two_mid, &ea_defaults) + 1);
    assert!(gap(after_cjk, &ea_defaults) > gap(after_cjk_sp, &ea_defaults));
}

#[test]
fn puts_a_multiple_of_single_spacing_in_that_many_steps_of_a_line_grid() {
    // Double spacing on a grid of 18 pt fills two steps, 36 pt, where the fake font's single
    // line of 10 pt needs one. The single line lies in its middle: 13 pt below the top, and
    // the ascent of 8 pt (33.33 device dots, rounded to 33) below that.
    let grid = r#"<w:sectPr><w:docGrid w:type="lines" w:linePitch="360"/></w:sectPr>"#;
    let double = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="480" w:lineRule="auto"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let list = lay_out(&(double("a") + &double("b") + grid), NORMAL, None);
    let (_, ya) = at(&list, 'a');
    let (_, yb) = at(&list, 'b');
    assert_eq!(yb - ya, du(720));
    assert_eq!(ya, du(1440 + 260) + 33);
    // A multiple of 1.5 fills one and a half steps, 27 pt.
    let half = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let list = lay_out(&(half("a") + &half("b") + grid), NORMAL, None);
    assert_eq!(at(&list, 'b').1 - at(&list, 'a').1, du(540));
    // In table cells, without `w:adjustLineHeightInTable`, the lines keep their own height:
    // the doubled line of 20 pt.
    let cells = table(
        "",
        &[4000],
        &[("", &[double("a").as_str()]), ("", &[double("b").as_str()])],
    );
    let list = lay_out(&(cells + "<w:p/>" + grid), NORMAL, None);
    assert_eq!(at(&list, 'b').1 - at(&list, 'a').1, du(400));
}

#[test]
fn places_a_single_line_in_its_grid_steps_from_the_parts_that_the_target_rounds() {
    // Single lines of the fake font on a grid, the first line's top at 300 device dots. In the
    // middle of the steps, the baseline lies the single line less its rounded descent plus
    // half of what the steps add; with the parts and the steps' height each rounded, the
    // rounded ascent plus half of what the rounded height adds, a half down the page, below
    // the top's dot.
    // - 11 pt on 18 pt (75 dots), the ascent 36.67 dots and the descent 9.17: in the middle,
    //   45.83 - 9 + (75 - 45.83) / 2 = 51.42, 351; rounded, 37 + (75 - 46) / 2 = 51.5, 352.
    // - 10 pt on 305 twips (63.54 dots), the ascent 33.33 and the descent 8.33: in the
    //   middle, 41.67 - 8 + (63.54 - 41.67) / 2 = 44.6, 345, and from the second top at
    //   363.54, 408; rounded, 33 + (64 - 41) / 2 = 44.5, 45: 345, and 364 + 45 = 409.
    // - 10 pt on 300 twips (62.5 dots), 15 pt, which binary points hold: in the middle, 44.08
    //   below the tops, 344 and 407; rounded, the steps' height of 62.5 goes down the page to
    //   63, 33 + (63 - 41) / 2 = 44 below the tops, and the second top at 362.5 goes down the
    //   page to 363: 344 and 407.
    // - 10 pt on 276 twips (57.5 dots), 13.8 pt, which binary points do not hold: in the
    //   middle, 41.67 - 8 + (57.5 - 41.67) / 2 = 41.58, 342 and 399; rounded, the height goes up
    //   the page to 57, 33 + (57 - 41) / 2 = 41, and the second top at 357.5 up the page to
    //   357: 341 and 398.
    let line = |text: &str, size: u32| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="auto" w:after="0"/></w:pPr><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    for (pitch, size, middle, rounded) in [
        (360, 22, (351, 426), (352, 427)),
        (305, 20, (345, 408), (345, 409)),
        (300, 20, (344, 407), (344, 407)),
        (276, 20, (342, 399), (341, 398)),
        // 11 pt on 220 twips (45.83 dots): the exact single line fits one step, though its
        // rounded parts (37 + 9 = 46 dots) pass it; rounded, 37 below the tops, 337 and 383.
        (220, 22, (337, 383), (337, 383)),
    ] {
        let grid =
            format!(r#"<w:sectPr><w:docGrid w:type="lines" w:linePitch="{pitch}"/></w:sectPr>"#);
        let body = line("a", size) + &line("b", size) + &grid;
        for (variant, (first, second)) in [
            (GridSingleLine::Middle, middle),
            (GridSingleLine::PartsRounded, rounded),
        ] {
            let target = on_base_with(|profile| profile.with_variant(variant));
            let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
            assert_eq!(at(&list, 'a').1, first, "{pitch} {variant:?}");
            assert_eq!(at(&list, 'b').1, second, "{pitch} {variant:?}");
        }
    }
}

#[test]
fn places_a_line_of_one_and_a_half_lines_in_its_grid_steps_as_a_single_line() {
    // Lines of 1.5 lines of the fake font at 20 pt on a grid of 361 twips (75.42 device dots),
    // the first line's top at 300 dots: the text, 66.67 dots above the baseline and 16.67
    // below, needs two steps (150.42 dots), more than the 1.5 of its spacing. In the middle of
    // the steps, the baseline lies the rounded ascent, 67, plus half of what the steps add to
    // the exact text, (150.42 - 83.33) / 2 = 33.54, below the exact top: 400.54, 401, and from
    // the second top at 450.42, 550.96, 551. As a single line, the steps' height rounds to 150
    // and the parts to 67 and 17, so the baseline lies 67 + (150 - 84) / 2 = 100 below the
    // top's dot: 400, and 450 + 100 = 550.
    let line = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto" w:after="0"/></w:pPr><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let grid = r#"<w:sectPr><w:docGrid w:type="lines" w:linePitch="361"/></w:sectPr>"#;
    let body = line("a") + &line("b") + grid;
    for (variant, (first, second)) in [
        (GridMultipleLine::Middle, (401, 551)),
        (GridMultipleLine::PartsRounded, (400, 550)),
    ] {
        let target = on_base_with(|profile| profile.with_variant(variant));
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        assert_eq!(at(&list, 'a').1, first, "{variant:?}");
        assert_eq!(at(&list, 'b').1, second, "{variant:?}");
    }
}

#[test]
fn keeps_a_grid_line_of_one_and_a_half_lines_with_space_after_in_the_middle_of_its_steps() {
    // The lines of the test above, with 5 twips (2.08 dots) after each paragraph: the space
    // after follows each line, so the rule of a line in its steps as a single line leaves it,
    // and its baseline lies where F-Office's earlier layout puts it, 400.54 below the page's
    // top, 401.
    let line = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto" w:after="5"/></w:pPr><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let grid = r#"<w:sectPr><w:docGrid w:type="lines" w:linePitch="361"/></w:sectPr>"#;
    let body = line("a") + &line("b") + grid;
    let places = [GridMultipleLine::Middle, GridMultipleLine::PartsRounded].map(|variant| {
        let target = on_base_with(|profile| profile.with_variant(variant));
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        (at(&list, 'a').1, at(&list, 'b').1)
    });
    assert_eq!(places[0], places[1]);
    assert_eq!(places[0].0, 401);
}

#[test]
fn puts_a_grid_steps_top_on_half_a_dot_on_the_side_of_its_fixed_point_sum() {
    // Single lines of the fake font at 12 pt (40 dots above the baseline and 10 below) on a
    // grid of 360 twips (75 dots), below a top margin of 1,404 twips: 292.5 dots, exactly half
    // a dot, as is the top of each step below it. The parts round to 40 and 10, so the baseline
    // lies 40 + 13 (half of 75 - 50, a half away from zero) below the top's dot. From the
    // pitch, which binary fixed-point points hold exactly, a half goes down the page: 293 + 53
    // = 346, and 368 + 53 = 421 below. In 1/4096 pt the margin is 287,539.2, which a device
    // that adds lengths of whole twips in them holds as 287,539, below the half, and the steps
    // add no rest: the tops go up, to 292 and 367, and the baselines to 345 and 420.
    for (variant, places) in [
        (GridStepsTop::PitchTies, [346, 421]),
        (GridStepsTop::FixedPointSum, [345, 420]),
    ] {
        let found = grid_baselines(&[('a', 0), ('b', 0)], 24, (1404, 360), variant);
        assert_eq!(found, places, "{variant:?}");
    }
}

#[test]
fn starts_the_steps_of_a_grid_line_below_a_space_before_at_the_dot_of_its_box_top() {
    // The single lines of the test above on the same grid, below a top margin of 1,440 twips,
    // 300 dots: `a` without a space before at the margin, its baseline at 353, and `b` below a
    // space before of 36 twips, 7.5 dots. The top of `b`'s box lies a pitch below the margin,
    // 1,800 twips, 375 dots, which the sum there holds exactly, and the top of its steps lies
    // exactly half a dot past a whole dot, 382.5. In 1/4096 pt the space is 7,372.8, which the
    // device holds as 7,373, past the half, so from the sum at that top, as from the pitch, the
    // top goes down the page, to 383, and the baseline lies at 436. From the box top's dot, the
    // steps start the space below it in whole dots, a half up the page, 7: at 382, and the
    // baseline lies at 435.
    for (variant, second) in [
        (GridStepsTop::PitchTies, 436),
        (GridStepsTop::FixedPointSum, 435),
    ] {
        let found = grid_baselines(&[('a', 0), ('b', 36)], 24, (1440, 360), variant);
        assert_eq!(found, [353, second], "{variant:?}");
    }
}

#[test]
fn rounds_the_space_before_a_grid_line_with_its_steps_part() {
    // Single lines of the fake font on a grid below a top margin of 1,440 twips, 300 dots:
    // `a` without a space before, `b` below a space before. Each pitch is whole 1/4096 pt, so
    // the top of `b`'s box lies one pitch below the margin. The baseline of `b` lies at the dot
    // of that top plus the nearest dot of the space and the line's steps part, a half down the
    // page, plus the first line's place in its steps.
    // - 12 pt (40 dots above the baseline and 10 below) on 270 twips, 56.25 dots: the line's
    //   centered top lies 3.125 dots down, its whole dots end on 53 and its centered bottom
    //   lies at 53.125, a dot past them, an odd number, so the part is the pitch's past its
    //   56 whole dots, 0.25. The box top lies at 356.25, on 356; the space of 21 twips is
    //   4.375 dots, and 4.625 rounds to 5: 356 + 5 + 43 = 404, where the space alone, a half
    //   up the page, gives 403.
    // - 12 pt on 360 twips, 75 dots: the centered top lies at 12.5, on 13, whose whole dots
    //   end on 63, the dot at or below the centered bottom at 62.5, so the part is that of the
    //   centered place, 52.5, past its nearest dot 53, -0.5. The space of 22 twips, 4.583
    //   dots, rounds with it to 4: 375 + 4 + 53 = 432, where the space alone gives 433.
    // - 10 pt (33 dots above and 8 below, of 41.667) on 290 twips, 60.417 dots: the centered
    //   top lies at 9.375, on 9, whose whole dots end on 50, two dots above 52, the dot at or
    //   below the centered bottom at 51.042, so the part is again that of the centered place,
    //   42.375 past 42, 0.375. The space of 20 twips, 4.167 dots, rounds with it to 5:
    //   360 + 5 + 43 = 408, where the space alone gives 407.
    for (size, pitch, before, places) in [
        (24, 270, 21, [343, 404]),
        (24, 360, 22, [353, 432]),
        (20, 290, 20, [343, 408]),
    ] {
        let lines = [('a', 0), ('b', before)];
        let found = grid_baselines(&lines, size, (1440, pitch), GridStepsTop::FixedPointSum);
        assert_eq!(found, places, "{pitch}");
    }
}

#[test]
fn puts_a_grid_line_that_nearly_fills_its_steps_no_lower_than_from_their_bottom() {
    // Single lines of the fake font at 12 pt (40 dots above the baseline and 10 below, 50 in
    // all) on a grid of 243 twips, 49,766 parts of 1/4096 pt, 50.625 dots, below a top margin
    // of 1,440 twips, 300 dots, each in its own paragraph without a space before. The steps
    // round to 51 dots, one more than the line's 50, so from the top of its steps the baseline
    // lies 40 + 1 (half of that dot, away from zero) = 41 dots down, and the line's 10 dots
    // below it end at 51, past the steps' exact bottom. From that bottom, the baseline lies
    // 50.625 - 10 = 40.625 dots below the top: the bottom part is -0.375. Each line takes the
    // higher of the dot of its top and the nearest dot of its top and that part. `a` at 300:
    // 300 + 41 = 341. `b` at 350.625: from the top 351, from the bottom 350.249, on 350: 391,
    // where the pitch alone gives 392. `c` at 401.249: 401 both ways, 442. `d` at 451.874: 452
    // and 451.498, on 451: 492, where the pitch alone gives 493.
    let lines = [('a', 0), ('b', 0), ('c', 0), ('d', 0)];
    for (variant, places) in [
        (GridStepsTop::PitchTies, [341, 392, 442, 493]),
        (GridStepsTop::FixedPointSum, [341, 391, 442, 492]),
    ] {
        let found = grid_baselines(&lines, 24, (1440, 243), variant);
        assert_eq!(found, places, "{variant:?}");
    }
}

/// The baselines in device dots of single lines of the fake font at `size` half points, each
/// `(text, space before in twips)` in a paragraph of its own, on a line grid of `pitch` twips
/// below a top margin of `margin` twips, with lengths of whole twips at their nearest 1/4096 pt,
/// the line's parts rounded and the grid steps' top `variant`.
fn grid_baselines(
    lines: &[(char, u32)],
    size: u32,
    (margin, pitch): (u32, u32),
    variant: GridStepsTop,
) -> Vec<i64> {
    use std::fmt::Write as _;
    let mut body = String::new();
    for (text, before) in lines {
        write!(
            body,
            r#"<w:p><w:pPr><w:spacing w:before="{before}" w:line="240" w:lineRule="auto" w:after="0"/></w:pPr><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
        .unwrap();
    }
    write!(
        body,
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="{margin}" w:right="1440" w:bottom="1440" w:left="1440"/><w:docGrid w:type="lines" w:linePitch="{pitch}"/></w:sectPr>"#
    )
    .unwrap();
    let target = on_base_with(|profile| {
        profile
            .with_variant(TwipLengthUnit::Nearest4096ths)
            .with_variant(GridSingleLine::PartsRounded)
            .with_variant(variant)
    });
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    lines.iter().map(|(text, _)| at(&list, *text).1).collect()
}

/// A paragraph of the text `text` of the fake font at 12 pt, of automatic spacing of `line`
/// 240ths of a single line, below a space before of `before` twips and without a space after.
fn multiple_line(text: &str, line: u32, before: u32) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="{before}" w:line="{line}" w:lineRule="auto" w:after="0"/></w:pPr><w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
    )
}

/// The section of a Letter page with margins of an inch and a line grid of `pitch` twips.
fn grid_section(pitch: u32) -> String {
    format!(
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:docGrid w:type="lines" w:linePitch="{pitch}"/></w:sectPr>"#
    )
}

/// The base target with the quirks that place grid lines of multiple spacing below a space
/// before: lengths of whole twips at the nearest 1/4096 pt, single lines and lines of multiple
/// spacing in rounded parts, the tops of steps by the cursor's sum, and the pitch entered as
/// `unit`.
fn grid_multiple_target(unit: GridPitchUnit) -> (crate::grid::Device, crate::quirks::Quirks) {
    on_base_with(|profile| {
        profile
            .with_variant(TwipLengthUnit::Nearest4096ths)
            .with_variant(GridSingleLine::PartsRounded)
            .with_variant(GridMultipleLine::PartsRounded)
            .with_variant(GridStepsTop::FixedPointSum)
            .with_variant(unit)
    })
}

#[test]
fn rounds_the_space_before_a_grid_line_of_multiple_spacing_with_its_steps_part() {
    // Lines of the fake font at 12 pt (40 dots above the baseline and 10 below, a text of 50)
    // on a grid below a top margin of 1,440 twips, 300 dots: `a` without a space before, `b`
    // below a space before. Each line lies in its height as a single line lies in its steps,
    // its baseline 40 dots plus half of what the height's whole dots add to the 50, a half
    // away from zero, below the top's dot, and takes the steps part of a single line whose
    // single height is its text.
    // - Double lines on 275 twips, 57.292 dots: two steps, 114.583 dots, whose whole dots are
    //   115, so the baseline lies 40 + 33 below the top: `a` at 373. The text centered in the
    //   steps has its top at 32.292 and its bottom at 82.292; its whole dots from 32 end on
    //   82, a dot above 83, an odd number, so the part is the steps' past their 115 whole
    //   dots, -0.417. The box top of `b` lies at 414.583, on 415; the space of 22 twips is
    //   4.583 dots, and 4.167 rounds to 4: 415 + 4 + 73 = 492, where the space alone, a half
    //   up the page, gives 493.
    // - Lines of 1.5 lines on 270 twips, 56.25 dots: 1.5 steps, 405 twips, 84.375 dots, whose
    //   whole dots are 84, so the baseline lies 40 + 17 below the top: `a` at 357. The text's
    //   centered top lies at 17.188 and its bottom at 67.188; its whole dots from 17 end on 67,
    //   a dot above 68, so the part is the height's past its 84 whole dots, 0.375. The box top
    //   of `b` lies at 384.375, on 384; the space of 20 twips is 4.167 dots, and 4.542 rounds
    //   to 5: 384 + 5 + 57 = 446, where the space alone gives 445.
    for (spacing, pitch, before, (first, second)) in
        [(480, 275, 22, (373, 492)), (360, 270, 20, (357, 446))]
    {
        let target = grid_multiple_target(GridPitchUnit::RoundedDown4096ths);
        let body = multiple_line("a", spacing, 0)
            + &multiple_line("b", spacing, before)
            + &grid_section(pitch);
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        assert_eq!(at(&list, 'a').1, first, "{spacing} on {pitch}");
        assert_eq!(at(&list, 'b').1, second, "{spacing} on {pitch}");
    }
}

#[test]
fn enters_a_grid_line_of_multiple_spacing_as_the_pitch_rounded_down_times_its_spacing() {
    // A pitch of 312 twips is 63,897.6 parts of 1/4096 pt. A target that enters the pitch
    // rounded down enters a line of 1.25 lines, 390 twips, as 63,897 times 1.25, 79,871.25,
    // rounded down to 79,871 parts, one part short of its 79,872; one that enters the pitch as
    // any length of whole twips enters those 79,872. A line of 1.15 lines on 305 twips, 350.75
    // twips, enters as 62,464 times 1.15, 71,833.6, rounded down to 71,833 parts, and is no
    // length of whole twips.
    // On the base device of 300 dots, the pitch is 65 dots and the line 81.25: lines of 1.25
    // lines of the fake font at 12 pt (40 dots above the baseline and 10 below) below a top
    // margin of 1,440 twips, 300 dots, without spaces, each with its baseline 40 dots plus half
    // of the 31 that its 81 whole dots add to the 50, a half away from zero, 56 dots below its
    // top's dot. `a` lies at 356 and `b`, its top on 381.25, at 437. The top of `c` lies at
    // 462.5, exactly half a dot past a dot: entered rounded down, the sum of the margin and the
    // two lines lies two parts above that place, so the top takes the dot above and `c` lies at
    // 518; entered as whole twips, the sum lies on it, so the top takes the dot below and `c`
    // lies at 519.
    let body = multiple_line("a", 300, 0)
        + &multiple_line("b", 300, 0)
        + &multiple_line("c", 300, 0)
        + &grid_section(312);
    for (unit, parts, (first, second, third)) in [
        (
            GridPitchUnit::RoundedDown4096ths,
            (Some(79_871), Some(71_833)),
            (356, 437, 518),
        ),
        (
            GridPitchUnit::AsTwips,
            (Some(79_872), None),
            (356, 437, 519),
        ),
    ] {
        let target = grid_multiple_target(unit);
        let device = target.0;
        assert_eq!(
            (
                device.grid_line_parts(312, 300),
                device.grid_line_parts(305, 276)
            ),
            parts,
            "{unit:?}"
        );
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        assert_eq!(at(&list, 'a').1, first, "{unit:?}");
        assert_eq!(at(&list, 'b').1, second, "{unit:?}");
        assert_eq!(at(&list, 'c').1, third, "{unit:?}");
    }
}

#[test]
fn puts_the_baseline_of_an_at_least_line_up_from_its_rounded_bottom() {
    // Lines of the fake font at 10 pt with a minimum of 14.1 pt (282 twips), above their
    // single line of 10 pt. The first line's bottom at 1,722 twips (358.75 device dots)
    // rounds to 359, and the descent of 2 pt (8.33 units) to 8, so the baseline lies at 351
    // units, where the exact baseline at 1,682 twips would round to 350. The second line's
    // bottom at 2,004 twips (417.5 units) rounds to 418, so its baseline lies at 410.
    let line = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="282" w:lineRule="atLeast" w:after="0"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let list = lay_out(&(line("a") + &line("b")), NORMAL, None);
    assert_eq!(at(&list, 'a').1, 351);
    assert_eq!(at(&list, 'b').1, 410);
}

#[test]
fn gives_lines_of_east_asian_fonts_room_above_and_below() {
    // The fake font's line is 1 em, 0.8 above the baseline. A font made for East Asian text
    // gets 0.15 of it more above and below, so 10 pt lines are 13 pt apart. The line of 54.17
    // device dots rounds down to 54, and the descent of 3.5 pt (70 twips, 14.58 units)
    // rounds to 15, so the first baseline is 39 units below the top, at 1,629 twips.
    let run = |text: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="{EAST_ASIAN_FAKE}" w:hAnsi="{EAST_ASIAN_FAKE}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let list = lay_out(&(run("a") + &run("b")), NORMAL, None);
    let (_, ya) = at(&list, 'a');
    let (_, yb) = at(&list, 'b');
    assert_eq!(yb - ya, du(260));
    assert_eq!(ya, du(1440) + 39);
}

#[test]
fn gives_no_east_asian_room_to_complex_script_text() {
    // A right-to-left run takes its complex script font, here the East Asian fake font, whose
    // line gets no room above and below for that text: its 10 pt lines lie as far apart as
    // those of the plain fake font.
    let pitch = |props: &str| {
        let run =
            |text: &str| format!(r"<w:p><w:r><w:rPr>{props}</w:rPr><w:t>{text}</w:t></w:r></w:p>");
        let list = lay_out(&(run("a") + &run("b")), NORMAL, None);
        at(&list, 'b').1 - at(&list, 'a').1
    };
    let complex = pitch(&format!(r#"<w:rFonts w:cs="{EAST_ASIAN_FAKE}"/><w:rtl/>"#));
    assert_eq!(complex, pitch(""));
    assert!(complex < du(260), "{complex}");
}

/// The fake fonts with an em of 2,048 units, a line of 2,500 and a descent of 550 on every
/// target, as a face of the size of em that a writer of whole 1/4096 pt holds.
struct Em2048;

impl crate::Fonts for Em2048 {
    fn face(
        &self,
        family: &f_office_fonts::FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        let mut face = crate::layout::testing::Fake.face(family, bold, italic)?;
        face.metrics.units_per_em = 2048;
        face.metrics.hhea_ascender = 1950;
        face.metrics.hhea_descender = -550;
        face.metrics.line_top = 1950;
        face.metrics.script_top = 1950;
        face.metrics.descent = 550;
        Some(face)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        crate::layout::testing::Fake.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        crate::layout::testing::Fake.advance(font, glyph)
    }
}

#[test]
fn adds_the_heights_of_lines_of_faces_of_2048_units_per_em_in_the_targets_unit() {
    use crate::quirks::LineHeightUnit;
    // Forty one-line paragraphs at 10.5 pt with the spacing 276 240ths, from the top margin of
    // 1 inch, which lies on a whole dot of each target. The single line is 2,500 × 21 = 52,500
    // parts of 1/4096 pt, and the line 60,375 parts: 374,395.75 half-EMUs. F-Office's own
    // height takes 1.15 times its single line of 325,562, rounded: 374,396. On a dot of
    // 0.12 pt, 7 of the 40 lines lie on another dot.
    let paragraph = r#"<w:p><w:pPr><w:spacing w:after="0" w:line="276" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="21"/></w:rPr><w:t>q</w:t></w:r></w:p>"#;
    let body = paragraph.repeat(40);
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let top = 1440 * Length::UNITS_PER_TWIP;
    let mut seen = Vec::new();
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).unwrap();
        let unit = profile.quirks().line_height_unit;
        let dot = profile.device_dot().units();
        let options = crate::Options {
            configuration: crate::Configuration::of(target),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Em2048, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        let baselines: Vec<i64> = list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs(run) => run.glyphs.first().map(|g| g.y.units()),
                _ => None,
            })
            .collect();
        assert_eq!(baselines.len(), 40, "{target}");
        // Each line's top rounds to its dot, a half up, and the baseline lies the same whole
        // dots below it. The exact tops are in 1/512 half-EMU.
        let step = match unit {
            LineHeightUnit::Whole4096ths => 60_375 * 3_175,
            LineHeightUnit::HalfEmus => 374_396 * 512,
        };
        let dots = |k: i64| f_office_units::div_round(top * 512 + k * step, dot * 512);
        let expected: Vec<i64> = (0..40)
            .map(|k| baselines[0] + (dots(k) - dots(0)) * dot)
            .collect();
        assert_eq!(baselines, expected, "{target}");
        seen.push(unit);
    }
    assert!(seen.contains(&LineHeightUnit::Whole4096ths));
    assert!(seen.contains(&LineHeightUnit::HalfEmus));
}

#[test]
fn adds_a_list_labels_rise_in_whole_4096ths_where_the_target_holds_heights_in_them() {
    use crate::quirks::LineHeightUnit;
    use crate::testing::WordParts;
    // Forty list items of 11 pt text with the spacing 243 240ths, whose labels of 13 pt rise
    // above the text, from the top margin of 1 inch, which lies on a whole dot of each target.
    // The text's single line is 2,500 × 22 = 55,000 parts of 1/4096 pt, 55,687.5 at 243
    // 240ths, and the label rises (1,950 × 26) − (1,950 × 22) = 7,800 parts above the text. In
    // whole parts the line is 55,688 + 7,800 = 63,488 parts high: half a part more than its
    // exact height, which a height in half-EMUs keeps within 2 half-EMUs. The line's top lies
    // close to half a dot of 0.12 pt every other line, so the half part puts some lines on
    // another dot.
    let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="q"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr><w:rPr><w:sz w:val="26"/></w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
    let paragraph = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:spacing w:after="0" w:line="243" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>q</w:t></w:r></w:p>"#;
    let page = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr>"#;
    let bytes = crate::testing::docx(&format!("{}{page}", paragraph.repeat(40)))
        .word_part("n1", "numbering", "numbering.xml", "numbering", numbering)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let top = 1440 * Length::UNITS_PER_TWIP;
    // The exact tops are in 1/512 half-EMU: 3,175 of them make a part of 1/4096 pt.
    let whole = 63_488 * 3_175;
    let exact = 126_975 * 3_175 / 2;
    let mut seen = Vec::new();
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).unwrap();
        let unit = profile.quirks().line_height_unit;
        seen.push(unit);
        if unit != LineHeightUnit::Whole4096ths {
            continue;
        }
        let dot = profile.device_dot().units();
        let dots = |k: i64, step: i64| f_office_units::div_round(top * 512 + k * step, dot * 512);
        let mut baselines = first_page_baselines(&package, target);
        // The label and the text of a line stand on one baseline.
        baselines.dedup();
        assert_eq!(baselines.len(), 40, "{target}");
        let expected: Vec<i64> = (0..40)
            .map(|k| baselines[0] + (dots(k, whole) - dots(0, whole)) * dot)
            .collect();
        assert_eq!(baselines, expected, "{target}");
        // A height within 2 half-EMUs of the exact one puts some line on another dot.
        let off = (0..40).filter(|&k| {
            let near = [exact - 1024, exact + 1024].map(|step| dots(k, step));
            near.iter().all(|&d| d != dots(k, whole))
        });
        assert!(off.count() > 0, "{target}");
    }
    assert!(seen.contains(&LineHeightUnit::Whole4096ths));
}

/// The baseline of the first glyph of each glyph run on the first page of `package`, laid out
/// for `target` with the faces of 2,048 units per em.
fn first_page_baselines(package: &f_office_opc::Package, target: crate::Target) -> Vec<i64> {
    page_baselines(package, target, 0)
}

/// The baseline of the first glyph of each glyph run on the page `page` of `package`, laid out
/// for `target` with the faces of 2,048 units per em.
fn page_baselines(package: &f_office_opc::Package, target: crate::Target, page: usize) -> Vec<i64> {
    let options = crate::Options {
        configuration: crate::Configuration::of(target),
        ..crate::Options::default()
    };
    let list = crate::layout(package, (&Em2048, &crate::ArtPictures::new()), &options)
        .unwrap()
        .value;
    list.pages()[page]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => run.glyphs.first().map(|g| g.y.units()),
            _ => None,
        })
        .collect()
}

#[test]
fn adds_lengths_of_whole_twips_down_the_page_in_the_targets_unit() {
    use crate::quirks::{ExactSpacedBottom, TwipLengthUnit};
    // Forty one-line paragraphs at 1 pt from the top margin of 1 inch, which lies on a whole
    // dot of each target, in three cases: exact lines of 43 twips; exact lines of 40 twips with
    // 43 twips of space after; and at-least lines whose minimum of 43 twips sets their height.
    // 43 twips are 8,806.4 parts of 1/4096 pt, so in whole parts each enters 0.4 part short,
    // and 40 twips are 8,192 parts exactly. Each line's baseline rounds from its exact bottom,
    // or from its exact top where a spaced exact line rounds its top and height on their own,
    // which lies exactly half a dot past a whole dot every 12 paragraphs: in half-EMUs it takes
    // the lower dot, and with the parts that each length lost it takes the higher one.
    let cases = [("exact", 43, 0), ("exact", 40, 43), ("atLeast", 43, 0)];
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let top = 1440 * Length::UNITS_PER_TWIP;
    let rest_parts = 512;
    let rest_per_part = 3_175;
    let parts = |twips: i64| f_office_units::div_round(twips * 4_096, 20);
    let mut seen = Vec::new();
    for (rule, line, after) in cases {
        let paragraph = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="{after}" w:line="{line}" w:lineRule="{rule}"/></w:pPr><w:r><w:rPr><w:sz w:val="2"/></w:rPr><w:t>q</w:t></w:r></w:p>"#
        );
        let body = paragraph.repeat(40);
        let bytes = crate::tests::package(&body, "", page);
        let package =
            f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        // The steps of the exact bottoms in 1/512 half-EMU, of the line and of the space after.
        let steps = |unit: TwipLengthUnit| match unit {
            TwipLengthUnit::Nearest4096ths => {
                (parts(line) * rest_per_part, parts(after) * rest_per_part)
            }
            TwipLengthUnit::HalfEmus => {
                let twip = Length::UNITS_PER_TWIP * rest_parts;
                (line * twip, after * twip)
            }
        };
        for target in crate::Target::all() {
            let profile = crate::profile::Profile::of(target).unwrap();
            let unit = profile.quirks().twip_length_unit;
            let dot = profile.device_dot().units();
            // A spaced exact line rounds its top and its height on their own where the target
            // rounds them so, and its height adds the same dots to each line.
            let parts_rounded = rule == "exact"
                && after > 0
                && profile.quirks().exact_spaced_bottom == ExactSpacedBottom::PartsRounded;
            // The dot of the exact bottom of the line of paragraph k, or of its exact top, a
            // half down the page.
            let dots = |unit: TwipLengthUnit, k: i64| {
                let (line, after) = steps(unit);
                let bottom = top * rest_parts + k * (line + after);
                let bottom = if parts_rounded { bottom } else { bottom + line };
                f_office_units::div_round(bottom, dot * rest_parts)
            };
            let moves = |unit: TwipLengthUnit| -> Vec<i64> {
                (0..40).map(|k| dots(unit, k) - dots(unit, 0)).collect()
            };
            // On the dot of a target that adds in whole parts, the two units put some of the
            // lines on other dots, so the case tells them apart there.
            let apart = moves(TwipLengthUnit::Nearest4096ths) != moves(TwipLengthUnit::HalfEmus);
            assert!(
                apart || unit == TwipLengthUnit::HalfEmus,
                "{rule} {line} {after} {target}"
            );
            let baselines = first_page_baselines(&package, target);
            assert_eq!(baselines.len(), 40, "{rule} {line} {after} {target}");
            let expected: Vec<i64> = moves(unit)
                .iter()
                .map(|moved| baselines[0] + moved * dot)
                .collect();
            assert_eq!(baselines, expected, "{rule} {line} {after} {target}");
            seen.push(unit);
        }
    }
    assert!(seen.contains(&TwipLengthUnit::Nearest4096ths));
    assert!(seen.contains(&TwipLengthUnit::HalfEmus));
}

/// The moves of the dots of `count` places, from the first: `first` lengths of `line` and then
/// one more for each place below `top`, in 1/512 half-EMU, on the dot `dot` of the same unit,
/// each to its nearest dot, a half down the page.
fn stack_moves(top: i64, (first, line): (i64, i64), dot: i64, count: i64) -> Vec<i64> {
    let dots = |k: i64| f_office_units::div_round(top + (k + first) * line, dot);
    (0..count).map(|k| dots(k) - dots(0)).collect()
}

/// Checks the baselines of a page of `count` exact lines of `twips` twips from the top margin
/// of 720 twips, laid out for `target`, against the dots of their deciding places in the
/// target's unit, in which a line is `parts` parts of 1/4096 pt, and returns the unit.
fn check_long_stack(
    package: &f_office_opc::Package,
    target: crate::Target,
    (twips, parts, count): (i64, i64, i64),
) -> crate::quirks::TwipLengthUnit {
    use crate::quirks::{ExactBaseline, TwipLengthUnit};
    let profile = crate::profile::Profile::of(target).unwrap();
    let quirks = profile.quirks();
    let dot = profile.device_dot().units();
    let height = twips * Length::UNITS_PER_TWIP;
    // The top gives the dot of a line whose box rounds down on a device that forms the box of
    // an exact line, and the bottom gives it otherwise.
    let tops = quirks.exact_baseline == ExactBaseline::BoxForms && (height % dot) * 2 < dot;
    let first = i64::from(!tops);
    let top = 720 * Length::UNITS_PER_TWIP * 512;
    let whole_parts = stack_moves(top, (first, parts * 3_175), dot * 512, count);
    let exactly = stack_moves(top, (first, height * 512), dot * 512, count);
    // The half-EMUs put each place on half a dot on the side of the rest too, so the two units
    // differ only where the long sum crosses half a dot.
    let unit = quirks.twip_length_unit;
    assert!(
        whole_parts != exactly || unit == TwipLengthUnit::HalfEmus,
        "{twips} {target}"
    );
    let baselines = first_page_baselines(package, target);
    assert_eq!(
        baselines.len(),
        usize::try_from(count).unwrap(),
        "{twips} {target}"
    );
    let expected = match unit {
        TwipLengthUnit::Nearest4096ths => whole_parts,
        TwipLengthUnit::HalfEmus => exactly,
    };
    let expected: Vec<i64> = expected
        .iter()
        .map(|moved| baselines[0] + moved * dot)
        .collect();
    assert_eq!(baselines, expected, "{twips} {target}");
    unit
}

#[test]
fn carries_a_long_sum_of_lengths_of_whole_twips_across_half_a_dot() {
    use crate::quirks::TwipLengthUnit;
    // A page of exact lines at 1 pt from the top margin of 720 twips, which lies on a whole dot
    // of each target, in two cases: 288 lines of 47 twips, which enter 0.4 part of 1/4096 pt
    // high each (9,625.6 parts), and whose boxes round up; and 330 lines of 41 twips, which
    // enter 0.2 part high (8,396.8 parts), and whose boxes round down. The exact places lie on
    // twelfths of a dot, and after about 103 and 205 lines the parts carry those a twelfth
    // short of half a dot past it, onto the dot below.
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="720" w:right="1440" w:bottom="1440" w:left="1440" w:header="360" w:footer="720"/>"#;
    let mut seen = Vec::new();
    for case in [(47, 9_626, 288), (41, 8_397, 330)] {
        let (twips, _, count) = case;
        let exact = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{twips}" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:sz w:val="2"/></w:rPr><w:t>q</w:t></w:r></w:p>"#
        );
        let body = exact.repeat(usize::try_from(count).unwrap());
        let bytes = crate::tests::package(&body, "", page);
        let package =
            f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        for target in crate::Target::all() {
            seen.push(check_long_stack(&package, target, case));
        }
    }
    assert!(seen.contains(&TwipLengthUnit::Nearest4096ths));
}

#[test]
fn starts_the_twips_rest_again_on_the_page_of_a_new_section() {
    use crate::quirks::TwipLengthUnit;
    // Three exact lines of 43 twips, a section that starts a new page with the same margins,
    // and forty exact lines of 43 twips on its page, from the top margin of 1 inch. On the new
    // page the exact bottoms lie exactly half a dot past a whole dot every 12 lines, as on the
    // first page of `adds_lengths_of_whole_twips_down_the_page_in_the_targets_unit`.
    let spacing = r#"<w:spacing w:before="0" w:after="0" w:line="43" w:lineRule="exact"/>"#;
    let run = r#"<w:r><w:rPr><w:sz w:val="2"/></w:rPr><w:t>q</w:t></w:r>"#;
    let margins = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let exact = format!("<w:p><w:pPr>{spacing}</w:pPr>{run}</w:p>");
    let end = format!(
        r#"<w:p><w:pPr>{spacing}<w:sectPr><w:type w:val="nextPage"/>{margins}</w:sectPr></w:pPr>{run}</w:p>"#
    );
    let body = format!("{}{end}{}", exact.repeat(2), exact.repeat(40));
    let bytes = crate::tests::package(&body, "", margins);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let top = 1440 * Length::UNITS_PER_TWIP * 512;
    let mut seen = Vec::new();
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).unwrap();
        let unit = profile.quirks().twip_length_unit;
        let dot = profile.device_dot().units();
        let line = match unit {
            TwipLengthUnit::Nearest4096ths => 8_806 * 3_175,
            TwipLengthUnit::HalfEmus => 43 * Length::UNITS_PER_TWIP * 512,
        };
        let moves = stack_moves(top, (1, line), dot * 512, 40);
        let baselines = page_baselines(&package, target, 1);
        assert_eq!(baselines.len(), 40, "{target}");
        let expected: Vec<i64> = moves
            .iter()
            .map(|moved| baselines[0] + moved * dot)
            .collect();
        assert_eq!(baselines, expected, "{target}");
        seen.push(unit);
    }
    assert!(seen.contains(&TwipLengthUnit::Nearest4096ths));
}

#[test]
fn carries_the_twips_rest_past_a_line_of_whole_4096ths() {
    use crate::quirks::{LineHeightUnit, TwipLengthUnit};
    // One line of single spacing at 1 pt, whose height is no length of whole twips, and below
    // it forty exact lines of 43 twips, from the top margin of 1 inch. On a target that holds
    // the single line in whole 1/4096 pt, it is 2,500 × 2 = 5,000 parts high and adds no error,
    // so the twips rest goes on below it. Added exactly, the exact bottoms would lie 0.006 dot
    // past half a dot after 8, 20 and 32 exact lines and take the dot below; with 0.4 part
    // lost for each exact line, they lie below the half and take the dot above.
    let single = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="2"/></w:rPr><w:t>q</w:t></w:r></w:p>"#;
    let exact = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="43" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:sz w:val="2"/></w:rPr><w:t>q</w:t></w:r></w:p>"#;
    let body = format!("{single}{}", exact.repeat(40));
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let top = 1440 * Length::UNITS_PER_TWIP * 512 + 5_000 * 3_175;
    let mut tested = 0;
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).unwrap();
        let quirks = profile.quirks();
        if quirks.twip_length_unit != TwipLengthUnit::Nearest4096ths
            || quirks.line_height_unit != LineHeightUnit::Whole4096ths
        {
            continue;
        }
        let dot = profile.device_dot().units() * 512;
        let moves = |line: i64| -> Vec<i64> {
            let dots = |k: i64| f_office_units::div_round(top + (k + 1) * line, dot);
            (0..40).map(|k| dots(k) - dots(0)).collect()
        };
        let entered = moves(8_806 * 3_175);
        assert_ne!(
            entered,
            moves(43 * Length::UNITS_PER_TWIP * 512),
            "{target}"
        );
        let baselines: Vec<i64> = first_page_baselines(&package, target)
            .into_iter()
            .skip(1)
            .collect();
        assert_eq!(baselines.len(), 40, "{target}");
        let expected: Vec<i64> = entered
            .iter()
            .map(|moved| baselines[0] + moved * (dot / 512))
            .collect();
        assert_eq!(baselines, expected, "{target}");
        tested += 1;
    }
    assert!(tested > 0);
}

#[test]
fn carries_the_height_rest_from_row_to_row_of_a_table() {
    use crate::quirks::{LineHeightUnit, TwipLengthUnit};
    // The baselines of the glyph runs of `items`, also of the cells' lines in the groups that
    // clip them.
    fn baselines_in(items: &[Item], found: &mut Vec<i64>) {
        for item in items {
            match item {
                Item::Glyphs(run) => found.extend(run.glyphs.first().map(|g| g.y.units())),
                Item::Group(group) => baselines_in(&group.items, found),
                _ => {}
            }
        }
    }
    // A table of forty-eight rows at the top margin of 1 inch, each with one line of single
    // spacing at 11 pt and no borders or margins above or below. On a target that holds the
    // line in whole 1/4096 pt, each row is 2,500 × 22 = 55,000 parts high, 341,064.45
    // half-EMUs, and the line's box, whose height rounds up, places it by its bottom. The rows
    // carry that sum: the bottom of the 44th row's line lies past half a dot and takes the
    // dot below. Rows whose ends dropped the 0.45 half-EMU past their whole half-EMUs would
    // put that bottom below the half and take the dot above.
    let line = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>q</w:t></w:r></w:p>"#;
    let row = format!(
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{line}</w:tc></w:tr>"#
    );
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid>{}</w:tbl><w:p/>"#,
        row.repeat(48)
    );
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let bytes = crate::tests::package(&table, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let top = 1440 * Length::UNITS_PER_TWIP * 512;
    let mut tested = 0;
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).unwrap();
        let quirks = profile.quirks();
        if quirks.twip_length_unit != TwipLengthUnit::Nearest4096ths
            || quirks.line_height_unit != LineHeightUnit::Whole4096ths
        {
            continue;
        }
        let dot = profile.device_dot().units() * 512;
        let moves = |row: i64| -> Vec<i64> {
            let dots = |k: i64| f_office_units::div_round(top + (k + 1) * row, dot);
            (0..48).map(|k| dots(k) - dots(0)).collect()
        };
        let carried = moves(55_000 * 3_175);
        assert_ne!(carried, moves(341_064 * 512), "{target}");
        let options = crate::Options {
            configuration: crate::Configuration::of(target),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Em2048, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        let mut baselines = Vec::new();
        baselines_in(list.pages()[0].items(), &mut baselines);
        baselines.truncate(48);
        assert_eq!(baselines.len(), 48, "{target}");
        let expected: Vec<i64> = carried
            .iter()
            .map(|moved| baselines[0] + moved * (dot / 512))
            .collect();
        assert_eq!(baselines, expected, "{target}");
        tested += 1;
    }
    assert!(tested > 0);
}

#[test]
fn adds_the_heights_of_lines_of_a_minimum_below_their_single_line_as_lines_of_single_spacing() {
    // Forty-eight one-line paragraphs at 11 pt, of single spacing, and the same of at-least
    // spacing with a minimum of 1 pt. The single line is 2,500 × 22 = 55,000 parts of
    // 1/4096 pt, 341,064.45 half-EMUs, and F-Office's own height 341,064. The two sums lie on
    // other dots at the bottom of the 44th line, so the at-least lines lie as the lines of
    // single spacing only when they add their heights in the same unit.
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let baselines = |spacing: &str, target| {
        let paragraph = format!(
            r#"<w:p><w:pPr><w:spacing w:after="0" {spacing}/></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>q</w:t></w:r></w:p>"#
        );
        let bytes = crate::tests::package(&paragraph.repeat(48), "", page);
        let package =
            f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let options = crate::Options {
            configuration: crate::Configuration::of(target),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Em2048, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs(run) => run.glyphs.first().map(|g| g.y.units()),
                _ => None,
            })
            .collect::<Vec<i64>>()
    };
    for target in crate::Target::all() {
        let single = baselines(r#"w:line="240" w:lineRule="auto""#, target);
        assert_eq!(single.len(), 48, "{target}");
        assert_eq!(
            baselines(r#"w:line="20" w:lineRule="atLeast""#, target),
            single,
            "{target}"
        );
    }
}

#[test]
fn rounds_a_line_in_a_table_cell_with_its_space_after_where_the_target_holds_it() {
    use std::collections::BTreeSet;

    use crate::layout::testing::Fake;
    use crate::quirks::CellSpaceAfter;
    // A table cell 1 inch below the page's top, which lies on a whole dot of each target, holds
    // two one-line paragraphs of the fake font at 11 pt. The first has (160 + k) twips after,
    // k from 0 to 11, so that only its space after changes, through the twelve twips of 5 dots
    // of 0.12 pt. At 11 pt the ascent (73.33 dots) and the descent (18.33 dots) both round
    // down, so a box that holds the space after puts the line a dot lower where the space's
    // part of a dot gives the longer rounded height.
    let paragraph = |letter: char, after: i64| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="{after}" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>{letter}</w:t></w:r></w:p>"#
        )
    };
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let packages: Vec<Vec<u8>> = (0..12)
        .map(|k| {
            let cell = paragraph('a', 160 + k) + &paragraph('b', 0);
            let body = table("", &[4000], &[("", &[cell.as_str()])]) + "<w:p/>";
            crate::tests::package(&body, "", page)
        })
        .collect();
    let mut seen = Vec::new();
    for target in crate::Target::all() {
        let held = crate::profile::Profile::of(target)
            .unwrap()
            .quirks()
            .cell_space_after;
        let options = crate::Options {
            configuration: crate::Configuration::of(target),
            ..crate::Options::default()
        };
        let baselines: BTreeSet<i64> = packages
            .iter()
            .map(|bytes| {
                let limits = f_office_opc::Limits::default();
                let package = f_office_opc::Package::open(bytes, &limits).unwrap();
                let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
                    .unwrap()
                    .value;
                find(&list, 'a').2
            })
            .collect();
        match held {
            CellSpaceAfter::Outside => assert_eq!(baselines.len(), 1, "{target}"),
            CellSpaceAfter::Held => {
                assert_eq!(baselines.len(), 2, "{target}");
                assert_eq!(
                    baselines.last().unwrap() - baselines.first().unwrap(),
                    1,
                    "{target}"
                );
            }
        }
        seen.push(held);
    }
    assert!(seen.contains(&CellSpaceAfter::Outside));
    assert!(seen.contains(&CellSpaceAfter::Held));
}

#[test]
fn rounds_an_at_least_line_with_its_space_after_where_the_target_holds_it() {
    use crate::layout::testing::Fake;
    use crate::quirks::AtLeastSpaceAfter;
    // At the body's top, 1 inch below the page's top, which lies on a whole dot of each
    // target, a line of the fake font at 8.5 pt below an at-least minimum of 181 twips, above
    // a second paragraph. On a device of 0.12 pt, the ascent is 56.67 dots, the descent 14.17
    // and the minimum 75.42: the box rounds down, and 75 less the rounded descent, 14, puts
    // the baseline 61 dots below the top. With 6 pt (50 dots) of space after in the box, the
    // ascent part rounds the extra above the text, 4.58 dots, and the ascent each on its own,
    // 5 + 57 = 62, and the descent part is 125 - 50 - 14 = 61, so the baseline lies a dot
    // lower. The exact baseline, 61.25 dots, as one length would round to 61. The top lies
    // on 600 dots, so the move from 661 to 662 also crosses a whole `DOT` of the test.
    let baseline = |after: i64, target| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="{after}" w:line="181" w:lineRule="atLeast"/></w:pPr><w:r><w:rPr><w:sz w:val="17"/></w:rPr><w:t>a</w:t></w:r></w:p><w:p><w:r><w:t>b</w:t></w:r></w:p>"#
        );
        let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
        let bytes = crate::tests::package(&body, "", page);
        let options = crate::Options {
            configuration: crate::Configuration::of(target),
            ..crate::Options::default()
        };
        let limits = f_office_opc::Limits::default();
        let package = f_office_opc::Package::open(&bytes, &limits).unwrap();
        let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        find(&list, 'a').2
    };
    let mut seen = Vec::new();
    for target in crate::Target::all() {
        let held = crate::profile::Profile::of(target)
            .unwrap()
            .quirks()
            .at_least_space_after;
        let lower = baseline(120, target) - baseline(0, target);
        match held {
            AtLeastSpaceAfter::Outside => assert_eq!(lower, 0, "{target}"),
            AtLeastSpaceAfter::Held => assert_eq!(lower, 1, "{target}"),
        }
        seen.push(held);
    }
    assert!(seen.contains(&AtLeastSpaceAfter::Outside));
    assert!(seen.contains(&AtLeastSpaceAfter::Held));
}

#[test]
fn holds_the_space_after_of_an_at_least_line_of_single_spacing_where_the_device_holds_it() {
    use crate::layout::testing::{on_base_with, pass_with};
    use crate::numbering::Numbering;
    use crate::quirks::{AtLeastSpaceAfter, MultipleBaseline};
    // A line of the fake font at 10 pt above 6 pt of space after, below a minimum of 1 pt,
    // which is less than its single line, or of single automatic spacing. On the base device,
    // the ascent is 33.33 dots, the descent 8.33 and the single line 41.67. A box that holds
    // the space after, 25 dots, puts the baseline the descent part below its top: 67 - 25 - 8
    // = 34 dots, a dot below the rounded ascent, 33, which places the line where its box holds
    // no space.
    let baseline = |rule: &str, held: AtLeastSpaceAfter| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="120" {rule}/></w:pPr><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>a</w:t></w:r></w:p><w:p><w:r><w:t>b</w:t></w:r></w:p>"#
        );
        let target = on_base_with(|p| {
            p.with_variant(MultipleBaseline::DescentAboveExtra)
                .with_variant(held)
        });
        let dot = target.0.dots(1);
        let pass = pass_with(&body, ("", None), None, Numbering::default(), target);
        (pass.lines[0].baseline, dot)
    };
    let at_least = r#"w:line="20" w:lineRule="atLeast""#;
    let single = r#"w:line="240" w:lineRule="auto""#;
    let (held, dot) = baseline(at_least, AtLeastSpaceAfter::Held);
    assert_eq!(held, baseline(single, AtLeastSpaceAfter::Held).0);
    let (outside, _) = baseline(at_least, AtLeastSpaceAfter::Outside);
    assert_eq!(held - outside, dot);
}

#[test]
fn holds_the_space_after_of_a_line_below_single_spacing_where_the_device_holds_it() {
    use crate::layout::testing::{on_base_with, pass_with};
    use crate::numbering::Numbering;
    use crate::quirks::{LowMultipleBaseline, LowSpaceAfter};
    // A line of the fake font at 10 pt at 220/240 of single spacing above 6 pt of space after,
    // at the body's top, on a whole dot. On the base device, its height is 38.19 dots, 0.19
    // past a whole dot, so its top rounds, and its baseline's offset is 30.56 dots. Without the
    // space after in its box, the baseline lies the offset less half that part, 30.46, rounded
    // to 30, below the top. A box that holds the space after, 25 dots, puts the baseline the
    // larger of the rounded offset, 31, and the rounded box less the space and the rounded part
    // below the baseline, 63 - 25 - 8 = 30, below the top: a dot lower.
    let baseline = |held: LowSpaceAfter| {
        let body = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="120" w:line="220" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>a</w:t></w:r></w:p><w:p><w:r><w:t>b</w:t></w:r></w:p>"#;
        let target = on_base_with(|p| {
            p.with_variant(LowMultipleBaseline::HeightFraction)
                .with_variant(held)
        });
        let dot = target.0.dots(1);
        let pass = pass_with(body, ("", None), None, Numbering::default(), target);
        (pass.lines[0].baseline, dot)
    };
    let (held, dot) = baseline(LowSpaceAfter::Held);
    let (outside, _) = baseline(LowSpaceAfter::Outside);
    assert_eq!(held - outside, dot);
}

#[test]
fn a_ligature_of_right_to_left_text_writes_the_letters_of_its_group_in_their_order() {
    use crate::quirks::ShapedGlyphText;
    // A beh and then a lam with an alef, in a right-to-left paragraph. The line draws the
    // ligature left of the beh, and the alef, a part of the ligature, before it; the ligature's
    // text is the lam and then the alef, and the beh keeps its own letter.
    let body = "<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>\u{0628}\u{0644}\u{0627}</w:t></w:r></w:p>";
    let texts = |value: ShapedGlyphText| {
        let (device, quirks) = on_base_with(|p| p.with_variant(value));
        let settings = crate::text::ShaperSettings::base_with(|p| p.with_variant(value));
        let pass = crate::layout::testing::pass_on(
            body,
            (NORMAL, None),
            None,
            Numbering::default(),
            (device, quirks, crate::layout::EarlierPass::default()),
            &(
                &crate::layout::testing::LamAlef as &dyn crate::Fonts,
                settings,
            ),
        );
        let mut texts = Vec::new();
        for item in pass.list.pages()[0].items() {
            if let Item::Glyphs(run) = item {
                for glyph in &run.glyphs {
                    let range = glyph.text_start as usize..glyph.text_end as usize;
                    texts.push((glyph.id, run.text.get(range).unwrap_or("").to_owned()));
                }
            }
        }
        texts
    };
    for value in [
        ShapedGlyphText::ClusterLetters,
        ShapedGlyphText::LowestMappedCharacter,
    ] {
        assert_eq!(
            texts(value),
            [
                (900, "\u{0644}\u{0627}".to_owned()),
                (0x0628, "\u{0628}".to_owned())
            ]
        );
    }
}

#[test]
fn east_asian_auto_space_uses_average_width_half_for_non_east_asian_faces() {
    use crate::layout::decisions::east_asian_auto_space;
    use crate::quirks::EastAsianAutoSpace;
    let size = Length::from_points(12).unwrap();
    let mut metrics = crate::FaceMetrics {
        units_per_em: 2048,
        average_width: 821,
        east_asian: false,
        ..crate::FaceMetrics::default()
    };
    let quarter = size.div_toward_zero(4);
    let expected_latin =
        Length::from_units(f_office_units::div_round(821 * size.units(), 2048)).div_toward_zero(2);

    let base = crate::profile::Profile::base();
    let default_quirks = base.with_variant(EastAsianAutoSpace::QuarterEm).quirks();
    let q = east_asian_auto_space(&default_quirks, size, Length::ZERO, &metrics, false);
    assert_eq!((q.advance, q.extra), (quarter, Length::ZERO));

    let win_quirks = base
        .with_variant(EastAsianAutoSpace::AverageWidthHalf)
        .quirks();
    let latin = east_asian_auto_space(&win_quirks, size, Length::ZERO, &metrics, false);
    assert_eq!(
        (latin.advance, latin.extra),
        (expected_latin, expected_latin)
    );

    // With w:balanceSingleByteDoubleByteWidth set, non-East-Asian faces also take 1/4 em.
    let balanced = east_asian_auto_space(&win_quirks, size, Length::ZERO, &metrics, true);
    assert_eq!((balanced.advance, balanced.extra), (quarter, quarter));

    // With an active character-grid pitch, auto-space includes a quarter of the grid pitch.
    let pitch = Length::from_units(39_371);
    let gridded = east_asian_auto_space(&win_quirks, size, pitch, &metrics, true);
    let expected_gridded = (size + pitch).div_toward_zero(4);
    assert_eq!(
        (gridded.advance, gridded.extra),
        (expected_gridded, expected_gridded)
    );

    // East Asian faces (e.g. Microsoft YaHei with average_width=987) still take 1/4 em, stepped
    // in whole dots on its own.
    metrics.east_asian = true;
    metrics.average_width = 987;
    let ea = east_asian_auto_space(&win_quirks, size, Length::ZERO, &metrics, false);
    assert_eq!((ea.advance, ea.extra), (quarter, quarter));

    // Non-East-Asian face with missing average_width falls back to 1/4 em.
    metrics.east_asian = false;
    metrics.average_width = 0;
    let fallback = east_asian_auto_space(&win_quirks, size, Length::ZERO, &metrics, false);
    assert_eq!((fallback.advance, fallback.extra), (quarter, quarter));
}

#[test]
fn east_asian_auto_space_applies_negative_extra_pitch_and_clamps_at_zero() {
    use crate::layout::decisions::east_asian_auto_space;
    use crate::quirks::EastAsianAutoSpace;
    let size = Length::from_points(12).unwrap();
    let metrics = crate::FaceMetrics {
        units_per_em: 2048,
        average_width: 821,
        east_asian: false,
        ..crate::FaceMetrics::default()
    };
    let win_quirks = crate::profile::Profile::base()
        .with_variant(EastAsianAutoSpace::AverageWidthHalf)
        .quirks();
    let neg_pitch = -Length::from_points(2).unwrap();
    let condensed = east_asian_auto_space(&win_quirks, size, neg_pitch, &metrics, true);
    let expected_condensed = (size + neg_pitch).div_toward_zero(4);
    assert_eq!(
        (condensed.advance, condensed.extra),
        (expected_condensed, expected_condensed)
    );
    let clamped = east_asian_auto_space(
        &win_quirks,
        size,
        -Length::from_points(20).unwrap(),
        &metrics,
        true,
    );
    assert_eq!(
        (clamped.advance, clamped.extra),
        (Length::ZERO, Length::ZERO)
    );
}

#[test]
fn keeps_trailing_spaces_and_balances_all_spaces_under_east_asian_word_wrap_off() {
    use crate::body::Body;
    use crate::layout::testing::{Fake, base_context, parse, sections_of};
    use crate::layout::{Layout, Stories};
    use crate::ns::W;
    use crate::reader::PartReader;
    use crate::styles::{FontTable, FullWidthSpacing, Settings, Styles, Theme};
    use crate::text::{Shaper, ShaperSettings};

    // Bold Fake glyphs are 6 pt wide at 10 pt (600/1000 em), while balance_space sets spaces to
    // 0.5 em (5 pt).
    let pt = |v: i64| v * 25_400;
    let body = r#"<w:p><w:pPr><w:wordWrap w:val="0"/><w:jc w:val="right"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">a b  </w:t></w:r></w:p>"#;
    let normal_wrap = r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">a b  </w:t></w:r></w:p>"#;
    let ea_styles = run_defaults(r#"<w:rFonts w:eastAsiaTheme="minorEastAsia"/>"#);
    let ko_styles =
        run_defaults(r#"<w:rFonts w:eastAsiaTheme="minorEastAsia"/><w:lang w:eastAsia="ko-KR"/>"#);

    let pos = |xml: &str, styles_xml: &str, balanced: bool| {
        let bdoc = parse(&format!(r#"<w:body xmlns:w="{W}">{xml}</w:body>"#));
        let body = Body::read(
            &mut PartReader::new(&bdoc),
            bdoc.root().unwrap(),
            (
                crate::reader::settings::ReaderSettings::base(),
                crate::mode::ModeRules::default(),
            ),
        );
        let sdoc = parse(&format!(
            r#"<w:styles xmlns:w="{W}">{styles_xml}</w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&sdoc), sdoc.root().unwrap());
        let settings = Settings {
            full_width_spacing: if balanced {
                FullWidthSpacing::Twice
            } else {
                FullWidthSpacing::Once
            },
            ..Settings::default()
        };
        let theme = Theme::default();
        let table = FontTable::default();
        let shaper = ShaperSettings::base();
        let sections = sections_of(&body, &Stories::default());
        let context = base_context(&styles, &settings);
        let stories = context.for_stories();
        let pass = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &table, &shaper),
        )
        .run_with_wraps(&body);
        (find(&pass.list, 'a').1, find(&pass.list, 'b').1)
    };
    let trimmed = pos(normal_wrap, &ea_styles, true);
    // Without balanceSingleByteDoubleByteWidth, trailing spaces are kept at their own 6 pt width
    // (2 * 6 pt = 12 pt left shift), and the interior space stays 6 pt.
    let kept_only = pos(body, &ea_styles, false);
    assert_eq!(kept_only.1 - kept_only.0, pt(12));
    assert_eq!(trimmed.1 - kept_only.1, pt(12));
    // With balanceSingleByteDoubleByteWidth (even without useFELayout), every plain space becomes
    // 0.5 em (5 pt): interior 'a' -> 'b' is 6 + 5 = 11 pt, and 2 trailing spaces shift 'b' left
    // by 2 * 5 = 10 pt.
    let balanced = pos(body, &ea_styles, true);
    assert_eq!(balanced.1 - balanced.0, pt(11));
    assert_eq!(trimmed.1 - balanced.1, pt(10));
    // Korean East Asian language and non-East-Asian run defaults activate neither rule.
    assert_eq!(
        pos(body, &ko_styles, true),
        pos(normal_wrap, &ko_styles, true)
    );
    assert_eq!(pos(body, NORMAL, true), pos(normal_wrap, NORMAL, true));
}

#[test]
fn balances_consecutive_and_leading_spaces_by_average_width_under_east_asian_theme() {
    use crate::body::Body;
    use crate::layout::testing::{base_context, parse, sections_of};
    use crate::layout::{Layout, Stories};
    use crate::ns::W;
    use crate::quirks::{EastAsianAutoSpace, ThemeEastAsian};
    use crate::reader::PartReader;
    use crate::styles::{FontTable, FullWidthSpacing, Settings, Styles, Theme};
    use crate::text::{Shaper, ShaperSettings};
    use f_office_fonts::{FamilyName, FontId};

    struct AvgFont;
    impl crate::Fonts for AvgFont {
        fn face(&self, family: &FamilyName, _: bool, _: bool) -> Option<crate::ChosenFace> {
            Some(crate::ChosenFace {
                font: FontId::from_index(0),
                metrics: crate::FaceMetrics {
                    units_per_em: 1000,
                    hhea_ascender: 800,
                    hhea_descender: -200,
                    average_width: 400,
                    east_asian: family.is("MS Mincho"),
                    ..crate::FaceMetrics::default()
                },
                stands_in: false,
                synthetic_bold: false,
                synthetic_italic: false,
            })
        }
        fn glyph(&self, _: FontId, ch: char) -> Option<u32> {
            Some(ch as u32)
        }
        fn advance(&self, _: FontId, glyph: u32) -> Option<u16> {
            Some(if glyph == u32::from(b' ') { 250 } else { 500 })
        }
    }

    let measure = |para_xml: &str| {
        let bdoc = parse(&format!(r#"<w:body xmlns:w="{W}">{para_xml}</w:body>"#));
        let body = Body::read(
            &mut PartReader::new(&bdoc),
            bdoc.root().unwrap(),
            (
                crate::reader::settings::ReaderSettings::base(),
                crate::mode::ModeRules::default(),
            ),
        );
        let sdoc = parse(&format!(
            r#"<w:styles xmlns:w="{W}">{}</w:styles>"#,
            run_defaults(r#"<w:rFonts w:eastAsiaTheme="minorEastAsia"/>"#)
        ));
        let styles = Styles::read(&mut PartReader::new(&sdoc), sdoc.root().unwrap());
        let settings = Settings {
            full_width_spacing: FullWidthSpacing::Twice,
            ..Settings::default()
        };
        let profile = crate::profile::Profile::base()
            .with_variant(EastAsianAutoSpace::AverageWidthHalf)
            .with_variant(ThemeEastAsian::SettingsLanguage);
        let quirks = profile.quirks();
        let mut context = base_context(&styles, &settings);
        context.quirks = quirks;
        let stories = context.for_stories();
        let shaper = ShaperSettings::of(&settings, &quirks, context.device.dot_size());
        let sections = sections_of(&body, &Stories::default());
        let pass = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&AvgFont, &Theme::default(), &FontTable::default(), &shaper),
        )
        .run_with_wraps(&body);
        (find(&pass.list, 'a').1, find(&pass.list, 'b').1)
    };

    let pt = |v: i64| v * 25_400;
    // At 10 pt: letter = 5 pt, own space = 2.5 pt, xAvgCharWidth = 4 pt.
    // Single interior space stays 2.5 pt: 'a' -> 'b' = 5 + 2.5 = 7.5 pt.
    let single = measure(r#"<w:p><w:r><w:t xml:space="preserve">a b</w:t></w:r></w:p>"#);
    assert_eq!(single.1 - single.0, 5 * 25_400 + 25_400 * 5 / 2);
    // Two consecutive spaces each take xAvgCharWidth (4 pt): 'a' -> 'b' = 5 + 8 = 13 pt.
    let double = measure(r#"<w:p><w:r><w:t xml:space="preserve">a  b</w:t></w:r></w:p>"#);
    assert_eq!(double.1 - double.0, pt(13));
    // Single leading space takes xAvgCharWidth (4 pt), shifting 'a' right by 4 pt.
    let leading = measure(r#"<w:p><w:r><w:t xml:space="preserve"> ab</w:t></w:r></w:p>"#);
    assert_eq!(leading.0 - single.0, pt(4));
}

fn page_rect_items(list: &f_office_paint::DisplayList) -> Vec<f_office_paint::Rect> {
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(rect) => Some(rect.clone()),
            _ => None,
        })
        .collect()
}

fn styled_run(rpr: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr>{rpr}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn inline_box_run(rpr: &str, cx: i64, cy: i64) -> String {
    format!(
        r#"<w:r><w:rPr>{rpr}</w:rPr><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="1" name="box"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"/></wps:spPr></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

#[test]
fn unifies_multi_run_underlines_by_width_weighted_average() {
    let u = r#"<w:u w:val="single"/>"#;
    let small = format!(r#"<w:sz w:val="20"/>{u}"#);
    let large = format!(r#"<w:sz w:val="40"/>{u}"#);
    let body = format!(
        "<w:p>{}{}</w:p>",
        styled_run(&small, "aaaa"),
        styled_run(&large, "bbbb"),
    );
    let merged = page_rect_items(&lay_out(&body, NORMAL, None));
    assert_eq!(merged.len(), 1);
    let alone_small = page_rect_items(&lay_out(
        &format!("<w:p>{}</w:p>", styled_run(&small, "aaaa")),
        NORMAL,
        None,
    ))[0]
        .clone();
    let alone_large = page_rect_items(&lay_out(
        &format!("<w:p>{}</w:p>", styled_run(&large, "bbbb")),
        NORMAL,
        None,
    ))[0]
        .clone();
    assert!(merged[0].height > alone_small.height && merged[0].height < alone_large.height);
    assert!(merged[0].width > alone_small.width + alone_large.width - Length::from_units(DOT * 2));

    // Different underline colors share the unified vertical band and split only at the color edge.
    let red_blue = format!(
        "<w:p>{}{}</w:p>",
        styled_run(&format!(r#"<w:color w:val="FF0000"/>{small}"#), "aaaa"),
        styled_run(&format!(r#"<w:color w:val="0000FF"/>{large}"#), "bbbb"),
    );
    let colored = page_rect_items(&lay_out(&red_blue, NORMAL, None));
    assert_eq!(colored.len(), 2);
    assert_eq!(colored[0].y, colored[1].y);
    assert_eq!(colored[0].height, colored[1].height);
    assert_ne!(colored[0].color, colored[1].color);
}

#[test]
fn superscript_does_not_dilute_underline_and_gaps_or_style_changes_split_spans() {
    let u = r#"<w:u w:val="single"/>"#;
    let large = format!(r#"<w:sz w:val="40"/>{u}"#);
    let sup = format!(r#"<w:sz w:val="20"/><w:vertAlign w:val="superscript"/>{u}"#);
    let with_sup = format!(
        "<w:p>{}{}{}</w:p>",
        styled_run(&large, "Base"),
        styled_run(&sup, "sup"),
        styled_run(&large, "Text"),
    );
    let plain_large = format!("<w:p>{}</w:p>", styled_run(&large, "BaseText"));
    let sup_rects = page_rect_items(&lay_out(&with_sup, NORMAL, None));
    let ref_rect = page_rect_items(&lay_out(&plain_large, NORMAL, None))[0].clone();
    assert_eq!(sup_rects.len(), 1);
    assert_eq!(sup_rects[0].height, ref_rect.height);

    // An un-underlined run between underlined runs breaks the span into two distinct heights.
    let gap_body = format!(
        "<w:p>{}{}{}</w:p>",
        styled_run(&format!(r#"<w:sz w:val="20"/>{u}"#), "aa"),
        styled_run(r#"<w:sz w:val="20"/>"#, " "),
        styled_run(&large, "bb"),
    );
    let split = page_rect_items(&lay_out(&gap_body, NORMAL, None));
    assert_eq!(split.len(), 2);
    assert!(split[0].height < split[1].height);

    // A style change (single -> double) breaks the span under UnderlineForms::ByKind.
    let style_body = format!(
        "<w:p>{}{}</w:p>",
        styled_run(&format!(r#"<w:sz w:val="20"/>{u}"#), "aa"),
        styled_run(r#"<w:sz w:val="40"/><w:u w:val="double"/>"#, "bb"),
    );
    let (device, quirks) = crate::layout::testing::target_at(600, |p| {
        p.with_variant(crate::quirks::UnderlineForms::ByKind)
    });
    let shaper = crate::text::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::UnderlineForms::ByKind)
    });
    let fonts = (&crate::layout::testing::Fake as &dyn crate::Fonts, shaper);
    let style_pass = crate::layout::testing::pass_on(
        &style_body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        (device, quirks, crate::EarlierPass::default()),
        &fonts,
    );
    assert_eq!(page_rect_items(&style_pass.list).len(), 3);

    // Under Underline::Words, spaces break words while adjacent runs without a space merge.
    let words_body = format!(
        "<w:p>{}{}</w:p>",
        styled_run(r#"<w:sz w:val="20"/><w:u w:val="words"/>"#, "a b"),
        styled_run(r#"<w:sz w:val="40"/><w:u w:val="words"/>"#, "c"),
    );
    let words_pass = crate::layout::testing::pass_on(
        &words_body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        (device, quirks, crate::EarlierPass::default()),
        &fonts,
    );
    assert_eq!(page_rect_items(&words_pass.list).len(), 2);
}

#[test]
fn underlines_inline_objects_and_breaks_at_ununderlined_objects() {
    let u = r#"<w:u w:val="single"/>"#;
    let underlined_box = inline_box_run(&format!(r#"<w:sz w:val="20"/>{u}"#), 914_400, 228_600);
    let plain_box = inline_box_run(r#"<w:sz w:val="20"/>"#, 914_400, 228_600);

    // Standalone underlined inline drawing emits an underline rect across its width.
    let standalone = page_rect_items(&lay_out(
        &format!("<w:p>{underlined_box}</w:p>"),
        NORMAL,
        None,
    ));
    assert_eq!(standalone.len(), 1);
    assert!(standalone[0].width >= Length::from_points(70).unwrap());

    // Underlined inline drawing merges with adjacent underlined text into one span.
    let merged_body = format!(
        "<w:p>{}{}</w:p>",
        underlined_box,
        styled_run(&format!(r#"<w:sz w:val="40"/>{u}"#), "Hi"),
    );
    let merged = page_rect_items(&lay_out(&merged_body, NORMAL, None));
    assert_eq!(merged.len(), 1);
    assert!(merged[0].width > standalone[0].width);

    // Un-underlined inline drawing breaks two underlined runs into two separate rects.
    let broken_body = format!(
        "<w:p>{}{}{}</w:p>",
        styled_run(&format!(r#"<w:sz w:val="20"/>{u}"#), "a"),
        plain_box,
        styled_run(&format!(r#"<w:sz w:val="20"/>{u}"#), "b"),
    );
    assert_eq!(
        page_rect_items(&lay_out(&broken_body, NORMAL, None)).len(),
        2
    );
}

#[test]
fn unifies_run_highlights_and_shading_to_line_band_while_keeping_strike_per_run() {
    let hl_y = r#"<w:highlight w:val="yellow"/>"#;
    let shd_y = r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/>"#;

    // A 10pt highlighted run beside an un-highlighted 20pt run fills the 20pt line band.
    let small_only = format!(
        "<w:p>{}</w:p>",
        styled_run(&format!(r#"<w:sz w:val="20"/>{hl_y}"#), "a")
    );
    let with_tall = format!(
        "<w:p>{}{}</w:p>",
        styled_run(&format!(r#"<w:sz w:val="20"/>{hl_y}"#), "a"),
        styled_run(r#"<w:sz w:val="40"/>"#, "B"),
    );
    let h_small = page_rect_items(&lay_out(&small_only, NORMAL, None))[0].height;
    let h_tall = page_rect_items(&lay_out(&with_tall, NORMAL, None))[0].height;
    assert!(h_tall > h_small);

    // Contiguous same-color highlighted runs merge into one rect painted before all glyphs.
    let merged_hl = format!(
        "<w:p>{}{}</w:p>",
        styled_run(&format!(r#"<w:sz w:val="20"/>{hl_y}"#), "a"),
        styled_run(&format!(r#"<w:sz w:val="40"/>{hl_y}"#), "B"),
    );
    let hl_list = lay_out(&merged_hl, NORMAL, None);
    let items = hl_list.pages()[0].items();
    let rect_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| matches!(item, Item::Rect(_)).then_some(i))
        .collect();
    let first_glyph = items
        .iter()
        .position(|item| matches!(item, Item::Glyphs(_)))
        .unwrap();
    assert_eq!(rect_indices.len(), 1);
    assert!(rect_indices[0] < first_glyph);

    // Run shading (w:rPr/w:shd) also fills the line band across mixed sizes.
    let shd_tall = format!(
        "<w:p>{}{}</w:p>",
        styled_run(&format!(r#"<w:sz w:val="20"/>{shd_y}"#), "a"),
        styled_run(r#"<w:sz w:val="40"/>"#, "B"),
    );
    assert_eq!(
        page_rect_items(&lay_out(&shd_tall, NORMAL, None))[0].height,
        h_tall
    );

    // Strikethrough stays strictly per-run (two distinct heights and y positions).
    let strike = format!(
        "<w:p>{}{}</w:p>",
        styled_run(r#"<w:sz w:val="20"/><w:strike/>"#, "aa"),
        styled_run(r#"<w:sz w:val="40"/><w:strike/>"#, "BB"),
    );
    let strikes = page_rect_items(&lay_out(&strike, NORMAL, None));
    assert_eq!(strikes.len(), 2);
    assert!(strikes[0].height < strikes[1].height);
    assert_ne!(strikes[0].y, strikes[1].y);
}

#[test]
fn draws_one_wave_under_runs_spaces_and_tabs_and_another_where_its_color_changes() {
    use crate::layout::EarlierPass;
    use crate::layout::testing::{Fake, on_base, pass_on};
    use crate::params::UNDERLINE_WAVE_PEN;
    use crate::quirks::UnderlineForms;
    use crate::text::ShaperSettings;
    use f_office_paint::{GroupClip, GroupPlaces, Rgb};

    let run = |props: &str, text: &str| {
        format!(r#"<w:r><w:rPr><w:u w:val="wave"{props}/></w:rPr>{text}</w:r>"#)
    };
    let body = format!(
        "<w:p>{}{}{}</w:p>",
        run("", r#"<w:t xml:space="preserve">a </w:t><w:tab/>"#),
        run("", "<w:t>b</w:t>"),
        run(r#" w:color="FF0000""#, "<w:t>c</w:t>"),
    );
    let settings = ShaperSettings::base_with(|p| p.with_variant(UnderlineForms::ByKind));
    let (device, quirks) = on_base();
    let list = pass_on(
        &body,
        (NORMAL, None),
        None,
        Numbering::default(),
        (device, quirks, EarlierPass::default()),
        &(&Fake, settings),
    )
    .list;
    let waves: Vec<(Rgb, Length, Length)> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Group(group) if group.places == GroupPlaces::Points => Some(group),
            _ => None,
        })
        .map(|group| {
            let Item::Path(path) = &group.items[0] else {
                panic!("a wave is a path");
            };
            // The clip leaves room for the line's thickness at each end.
            let clip = group.clip.as_ref().and_then(GroupClip::bounds).unwrap();
            let pen = UNDERLINE_WAVE_PEN;
            (path.color, clip.left + pen, clip.right - pen)
        })
        .collect();
    let place = |ch, right| device.snap(Length::from_units(find(&list, ch).1) + right);
    let x = |ch| place(ch, Length::ZERO);
    // The runs of one color share a wave over the space and the tab between their letters. The
    // letter "c" is half its 10 pt wide.
    let end = place('c', Length::from_points(5).unwrap());
    let red = Rgb { r: 255, g: 0, b: 0 };
    assert_eq!(waves, [(Rgb::BLACK, x('a'), x('c')), (red, x('c'), end)]);
}

#[test]
fn paints_explicit_underline_color_and_merges_by_underline_color() {
    let red = f_office_paint::Rgb { r: 255, g: 0, b: 0 };
    let blue = f_office_paint::Rgb { r: 0, g: 0, b: 255 };
    let rects = |body: &str| page_rect_items(&lay_out(body, NORMAL, None));

    // Explicit w:u w:color overrides text color; w:color="auto" follows text color.
    let explicit = rects(&format!(
        "<w:p>{}</w:p>",
        styled_run(
            r#"<w:color w:val="000000"/><w:u w:val="single" w:color="FF0000"/>"#,
            "red"
        )
    ));
    let auto = rects(&format!(
        "<w:p>{}</w:p>",
        styled_run(
            r#"<w:color w:val="0000FF"/><w:u w:val="single" w:color="auto"/>"#,
            "blue"
        )
    ));
    assert_eq!(
        (explicit.len(), explicit[0].color, auto.len(), auto[0].color),
        (1, red, 1, blue)
    );

    // Different text colors with the same explicit underline color merge into one bar.
    let merged = rects(&format!(
        "<w:p>{}{}</w:p>",
        styled_run(
            r#"<w:sz w:val="20"/><w:color w:val="000000"/><w:u w:val="single" w:color="FF0000"/>"#,
            "aa"
        ),
        styled_run(
            r#"<w:sz w:val="40"/><w:color w:val="008000"/><w:u w:val="single" w:color="FF0000"/>"#,
            "BB"
        ),
    ));
    assert_eq!((merged.len(), merged[0].color), (1, red));

    // Same text color with different underline colors splits rects while sharing y and thickness.
    let split = rects(&format!(
        "<w:p>{}{}</w:p>",
        styled_run(
            r#"<w:sz w:val="20"/><w:color w:val="000000"/><w:u w:val="single" w:color="FF0000"/>"#,
            "aa"
        ),
        styled_run(
            r#"<w:sz w:val="40"/><w:color w:val="000000"/><w:u w:val="single" w:color="0000FF"/>"#,
            "BB"
        ),
    ));
    assert_eq!(
        (
            split.len(),
            split[0].color,
            split[1].color,
            split[0].y,
            split[0].height
        ),
        (2, red, blue, split[1].y, split[1].height)
    );
}

#[test]
fn shifts_standalone_underlines_and_strikethroughs_with_vertical_rise() {
    let base_u = r#"<w:sz w:val="24"/><w:u w:val="single"/>"#;
    let base_s = r#"<w:sz w:val="24"/><w:strike/>"#;
    let cases = [
        (
            base_u,
            r#"<w:sz w:val="24"/><w:vertAlign w:val="superscript"/><w:u w:val="single"/>"#,
            true,
        ),
        (
            base_u,
            r#"<w:sz w:val="24"/><w:vertAlign w:val="subscript"/><w:u w:val="single"/>"#,
            false,
        ),
        (
            base_u,
            r#"<w:sz w:val="24"/><w:position w:val="10"/><w:u w:val="single"/>"#,
            true,
        ),
        (
            base_u,
            r#"<w:sz w:val="24"/><w:position w:val="-10"/><w:u w:val="single"/>"#,
            false,
        ),
        (
            base_s,
            r#"<w:sz w:val="24"/><w:position w:val="10"/><w:strike/>"#,
            true,
        ),
        (
            base_s,
            r#"<w:sz w:val="24"/><w:position w:val="-10"/><w:strike/>"#,
            false,
        ),
    ];
    for (reference, shifted, higher) in cases {
        let body = format!(
            "<w:p>{}{}{}</w:p>",
            styled_run(reference, "Ref"),
            styled_run(r#"<w:sz w:val="24"/>"#, " "),
            styled_run(shifted, "x")
        );
        let rects = page_rect_items(&lay_out(&body, NORMAL, None));
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[1].y < rects[0].y, higher);
    }
}

#[test]
fn groups_non_lowered_underlines_by_min_rise_and_splits_lowered_runs() {
    let baseline = r#"<w:sz w:val="24"/><w:u w:val="single"/>"#;
    let superscript =
        r#"<w:sz w:val="24"/><w:vertAlign w:val="superscript"/><w:u w:val="single"/>"#;
    let subscript = r#"<w:sz w:val="24"/><w:vertAlign w:val="subscript"/><w:u w:val="single"/>"#;
    let lowered = r#"<w:sz w:val="24"/><w:position w:val="-10"/><w:u w:val="single"/>"#;
    let rects = |body: &str| page_rect_items(&lay_out(body, NORMAL, None));

    let baseline_y = rects(&format!("<w:p>{}</w:p>", styled_run(baseline, "ab")))[0].y;
    let merged_base = rects(&format!(
        "<w:p>{}{}</w:p>",
        styled_run(baseline, "Base "),
        styled_run(superscript, "1")
    ));
    let merged_raised = rects(&format!(
        "<w:p>{}{}</w:p>",
        styled_run(
            r#"<w:sz w:val="40"/><w:vertAlign w:val="superscript"/><w:u w:val="single"/>"#,
            "BIG"
        ),
        styled_run(
            r#"<w:sz w:val="20"/><w:vertAlign w:val="superscript"/><w:u w:val="single"/>"#,
            "small"
        )
    ));
    assert_eq!(
        (merged_base.len(), merged_base[0].y, merged_raised.len()),
        (1, baseline_y, 1)
    );

    // Lowered runs split from unshifted and from superscript runs.
    let split_sub = rects(&format!(
        "<w:p>{}{}</w:p>",
        styled_run(baseline, "Base "),
        styled_run(subscript, "sub")
    ));
    let split_pair = rects(&format!(
        "<w:p>{}{}</w:p>",
        styled_run(superscript, "sup"),
        styled_run(subscript, "sub")
    ));
    let split_low = rects(&format!(
        "<w:p>{}{}{}</w:p>",
        styled_run(baseline, "Base "),
        styled_run(lowered, "LOW"),
        styled_run(baseline, " End")
    ));
    assert_eq!(
        (split_sub.len(), split_pair.len(), split_low.len()),
        (2, 2, 3)
    );
    assert!(split_pair[0].y < split_pair[1].y);
    assert!(split_low[1].y > split_low[0].y && split_low[0].y == split_low[2].y);
}

fn fit_text_glyph_xs(body: &str) -> Vec<(char, i64, Option<i32>)> {
    use f_office_paint::Item;
    let list = lay_out(body, NORMAL, None);
    let mut out = Vec::new();
    for item in list.pages()[0].items() {
        if let Item::Glyphs(run) = item {
            let sx = run.turn.map(|t| t.xx);
            for g in &run.glyphs {
                let ch = run
                    .glyph_text(g)
                    .and_then(|s| s.chars().next())
                    .unwrap_or('\0');
                out.push((ch, g.x.units(), sx));
            }
        }
    }
    out
}

#[test]
fn fit_text_expands_and_compresses_runs_and_single_chars() {
    let pt = |v: i64| v * 25_400;

    // 1. Expansion: "abc" (15 pt) fitted to 72 pt -> inner gaps expand equally to x0 + 72 pt.
    let exp = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:fitText w:val="1440" w:id="1"/></w:rPr><w:t>abc</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    assert_eq!((exp.len(), exp[3].1 - exp[0].1), (4, pt(72)));
    assert_eq!(exp[1].1 - exp[0].1, exp[2].1 - exp[1].1);
    assert!(exp[0].2.is_none());

    // 2. Single-character expand and compress stay unscaled at left edge with advance == target.
    let one_exp = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:fitText w:val="720" w:id="2"/></w:rPr><w:t>x</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    let one_cmp = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:fitText w:val="40" w:id="3"/></w:rPr><w:t>x</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    assert_eq!(
        (
            one_exp[1].1 - one_exp[0].1,
            one_exp[0].2,
            one_cmp[1].1 - one_cmp[0].1,
            one_cmp[0].2
        ),
        (pt(36), None, pt(2), None)
    );

    // 3. Compression: "abcdefgh" (40 pt) fitted to 20 pt (50%) compresses total width to 20 pt.
    let cmp = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:fitText w:val="400" w:id="4"/></w:rPr><w:t>abcdefgh</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    assert_eq!((cmp.len(), cmp[8].1 - cmp[0].1), (9, pt(20)));
}

#[test]
fn fit_text_groups_by_id_overrides_spacing_and_stays_atomic() {
    use f_office_paint::Item;
    let pt = |v: i64| v * 25_400;

    // Shared w:id merges adjacent runs using first run's width; distinct w:id stays separate.
    let shared = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:fitText w:val="1440" w:id="9"/></w:rPr><w:t>ab</w:t></w:r><w:r><w:rPr><w:b/><w:fitText w:val="2880" w:id="9"/></w:rPr><w:t>cd</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    let distinct = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:fitText w:val="720" w:id="10"/></w:rPr><w:t>ab</w:t></w:r><w:r><w:rPr><w:fitText w:val="720" w:id="11"/></w:rPr><w:t>cd</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    assert_eq!(
        (
            shared[4].1 - shared[0].1,
            distinct[2].1 - distinct[0].1,
            distinct[4].1 - distinct[2].1
        ),
        (pt(72), pt(36), pt(36))
    );

    // w:val="0" disables fitText; active fitText overrides w:spacing.
    let zero = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:fitText w:val="0" w:id="12"/></w:rPr><w:t>abc</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    let override_sp = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:spacing w:val="100"/><w:fitText w:val="1440" w:id="13"/></w:rPr><w:t>abc</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    assert_eq!(
        (zero[3].1 - zero[0].1, override_sp[3].1 - override_sp[0].1),
        (pt(15), pt(72))
    );

    // Overflowing w:fitText with internal spaces stays atomic on one line without splitting.
    let wide = lay_out(
        r#"<w:p><w:r><w:rPr><w:fitText w:val="12000" w:id="14"/></w:rPr><w:t>a b c</w:t></w:r><w:r><w:t> |</w:t></w:r></w:p>"#,
        NORMAL,
        None,
    );
    let ys: Vec<i64> = wide.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some(run.glyphs.iter().map(|g| g.y.units()).collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(ys.len() >= 5 && ys[..5].iter().all(|&y| y == ys[0]));
}

#[test]
fn fit_text_preserves_prefitted_scale_spacing_and_stops_at_tab() {
    let pt = |v: i64| v * 25_400;

    // Pre-fitted Word-saved span: 4 chars * 5 pt = 20 pt; w:w="80" (4 pt/char) + w:spacing="60"
    // (3 pt) on first 3 chars = 4*4 + 3*3 = 25 pt == w:fitText w:val="500" (25 pt) -> preserved.
    let prefitted = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:w w:val="80"/><w:spacing w:val="60"/><w:fitText w:val="500" w:id="20"/></w:rPr><w:t>abc</w:t></w:r><w:r><w:rPr><w:w w:val="80"/><w:fitText w:val="500" w:id="20"/></w:rPr><w:t>d</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    assert_eq!(prefitted[1].1 - prefitted[0].1, pt(7));
    assert_eq!(prefitted[4].1 - prefitted[0].1, pt(25));

    // A <w:tab/> inside a w:fitText run terminates the fitted span and leaves text after the tab
    // unfitted at its natural glyph width.
    let tabbed = fit_text_glyph_xs(
        r#"<w:p><w:r><w:rPr><w:fitText w:val="1440" w:id="21"/></w:rPr><w:t>ab</w:t><w:tab/><w:t>cd</w:t></w:r><w:r><w:t>|</w:t></w:r></w:p>"#,
    );
    assert_eq!(tabbed[1].1 - tabbed[0].1, pt(67));
    assert_eq!(tabbed[3].1 - tabbed[2].1, pt(5));
}

/// The run of an inline rectangle filled black, 1 inch wide and `high` twips high.
fn black_box_run(high: i64) -> String {
    let cy = high * 635;
    format!(
        r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:docPr id="1" name="box"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="000000"/></a:solidFill><a:ln><a:noFill/></a:ln></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

/// The page of a line of an exact height of `above` twips that holds `a`, above a paragraph of
/// single spacing whose line holds `text` and [`black_box_run`] of `high` twips, on the base
/// target with the profile's `change`.
fn box_after_exact_line(
    (above, high): (i64, i64),
    text: &str,
    change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
) -> f_office_paint::DisplayList {
    let shape = black_box_run(high);
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{above}" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr>{text}{shape}</w:p>"#
    );
    pass_with(
        &body,
        (NORMAL, None),
        None,
        Numbering::default(),
        on_base_with(change),
    )
    .list
}

/// The top in units of [`black_box_run`] of 480 twips in the paragraph after a line of an exact
/// height of `above` twips, on a target whose inline shapes stand on `baseline`.
fn inline_shape_top(above: i64, baseline: crate::quirks::InlineShapeBaseline) -> i64 {
    let list = box_after_exact_line((above, 480), "", |profile| profile.with_variant(baseline));
    crate::layout::testing::shape_top(&list)
}

#[test]
fn stands_an_inline_shape_on_the_exact_or_the_rounded_baseline_of_its_line() {
    use crate::quirks::InlineShapeBaseline;
    let twip = Length::from_twips(1).unwrap().units();
    let tops = |baseline| {
        (240..246)
            .map(|above| inline_shape_top(above, baseline))
            .collect::<Vec<_>>()
    };
    // A line above one twip taller moves the shape's line one twip, a fifth of a dot, down: on
    // the exact baseline the shape moves with it.
    let exact = tops(InlineShapeBaseline::Exact);
    assert!(
        exact.windows(2).all(|pair| pair[1] - pair[0] == twip),
        "{exact:?}"
    );
    // On the baseline that the page rounds for the text, it moves by whole dots, at most half a
    // dot from the exact place.
    let rounded = tops(InlineShapeBaseline::Rounded);
    assert!(
        rounded
            .windows(2)
            .all(|pair| (pair[1] - pair[0]) % DOT == 0),
        "{rounded:?}"
    );
    assert!(
        rounded
            .iter()
            .zip(&exact)
            .all(|(r, e)| (r - e).abs() * 2 <= DOT)
    );
    assert!(rounded.iter().zip(&exact).any(|(r, e)| r != e));
}

#[test]
fn places_the_text_beside_a_taller_inline_shape_by_the_box_of_a_single_line() {
    use crate::quirks::{InlineShapeBaseline, TallObjectBaseline};
    let twip = Length::from_twips(1).unwrap().units();
    // The heights of the shape in twips, and the exact lines above it, put the line's exact
    // baseline and bottom at many parts of a dot.
    let lines = (0..20).map(|n| (240 + n % 5, 470 + n));
    // The top of the shape, its height and the baseline of the text before it, in units.
    let places = |tall: TallObjectBaseline| {
        lines
            .clone()
            .map(|(above, high)| {
                let list = box_after_exact_line(
                    (above, high),
                    r#"<w:r><w:t xml:space="preserve">b </w:t></w:r>"#,
                    |profile| {
                        profile
                            .with_variant(InlineShapeBaseline::Exact)
                            .with_variant(tall)
                    },
                );
                (
                    crate::layout::testing::shape_top(&list),
                    high * twip,
                    find(&list, 'b').2 * DOT,
                )
            })
            .collect::<Vec<_>>()
    };
    let rounded = places(TallObjectBaseline::Rounded);
    let single = places(TallObjectBaseline::SingleBox);
    // The shape stands on the line's exact baseline either way.
    assert!(
        rounded.iter().zip(&single).all(|(r, s)| r.0 == s.0),
        "{rounded:?} {single:?}"
    );
    // Rounded: the text lies on the line's exact baseline, the shape's bottom, rounded once.
    assert!(
        rounded
            .iter()
            .all(|(top, high, text)| (text - (top + high)).abs() * 2 <= DOT),
        "{rounded:?}"
    );
    // The box of a single line whose ascent is the shape's height and whose descent is the
    // text's puts the text on a whole dot at most one dot from there, and on another dot on some
    // of the lines.
    assert!(
        rounded
            .iter()
            .zip(&single)
            .all(|(r, s)| (s.2 - r.2) % DOT == 0 && (s.2 - r.2).abs() <= DOT),
        "{rounded:?} {single:?}"
    );
    assert!(
        rounded.iter().zip(&single).any(|(r, s)| r.2 != s.2),
        "{rounded:?} {single:?}"
    );
}

/// The runs `runs` in a paragraph aligned `jc`, laid out for `DistributedGaps::KernedTextJoined`
/// in the compatibility mode `mode`, in a document that names an East Asian default font and that
/// balances its spaces where `balanced` holds.
fn aligned(jc: &str, runs: &str, (mode, balanced): (u32, bool)) -> f_office_paint::DisplayList {
    use crate::body::Body;
    use crate::layout::testing::{Fake, base_context, parse, sections_of};
    use crate::layout::{Layout, Stories};
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::ns::W;
    use crate::reader::PartReader;
    use crate::styles::{FontTable, FullWidthSpacing, Settings, Styles, Theme};
    use crate::text::{Shaper, ShaperSettings};

    let mode_rules = ModeRules::of(CompatibilityMode::read(Some(i64::from(mode))));
    let body = parse(&format!(
        r#"<w:body xmlns:w="{W}" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><w:p><w:pPr><w:jc w:val="{jc}"/></w:pPr>{runs}</w:p></w:body>"#
    ));
    let read = (crate::reader::settings::ReaderSettings::base(), mode_rules);
    let body = Body::read(&mut PartReader::new(&body), body.root().unwrap(), read);
    let styles = parse(&format!(
        r#"<w:styles xmlns:w="{W}">{}</w:styles>"#,
        run_defaults(&format!(r#"<w:rFonts w:eastAsia="{EAST_ASIAN_FAKE}"/>"#))
    ));
    let styles = Styles::read(&mut PartReader::new(&styles), styles.root().unwrap());
    let settings = Settings {
        mode_rules,
        full_width_spacing: if balanced {
            FullWidthSpacing::Twice
        } else {
            FullWidthSpacing::Once
        },
        ..Settings::default()
    };
    let mut context = base_context(&styles, &settings);
    (context.device, context.quirks) =
        on_base_with(|profile| profile.with_variant(DistributedGaps::KernedTextJoined));
    let stories = context.for_stories();
    let sections = sections_of(&body, &Stories::default());
    let (theme, table, shaper) = (
        Theme::default(),
        FontTable::default(),
        ShaperSettings::base(),
    );
    let shaper = Shaper::new(&Fake, &theme, &table, &shaper);
    Layout::new((&context, &stories), &sections, shaper)
        .run_with_wraps(&body)
        .list
}

/// The characters `text` of `runs` in a distributed paragraph ([`aligned`]), with a bar in each
/// gap that the line widens, and whether the line starts at the left edge.
fn widened(runs: &str, text: &str, settings: (u32, bool)) -> (String, bool) {
    let places = |jc: &str| {
        let list = aligned(jc, runs, settings);
        text.chars().map(|ch| find(&list, ch).1).collect::<Vec<_>>()
    };
    let (left, distributed) = (places("left"), places("distribute"));
    let mut out = String::new();
    let mut before = left[0] - distributed[0];
    for ((ch, x), wide) in text.chars().zip(&left).zip(&distributed) {
        // A widened gap takes far more than a dot of the line's free room.
        if (x - wide - before).abs() > 10 * DOT {
            out.push('|');
        }
        before = x - wide;
        out.push(ch);
    }
    (out, distributed[0] == left[0])
}

#[test]
fn keeps_words_of_kerned_text_together_on_a_distributed_line() {
    let kerned = r#"<w:kern w:val="2"/>"#;
    let default = r#"<w:rFonts w:eastAsia="Times New Roman"/><w:kern w:val="2"/>"#;
    // (run properties, text, compatibility mode, where the line widens, starts at the left)
    let cases = [
        // Between East Asian characters, at an automatic space and after a space only.
        (kerned, "中文，字AB12", 15, "中|文|，|字|AB12", true),
        (kerned, "（中）(文)a.b", 15, "（|中|）(文)a.b", true),
        (kerned, "ab cd ef", 15, "ab|cd|ef", true),
        // Nothing widens: the line stands in the middle.
        (kerned, "Word", 15, "Word", false),
        // Without the name of an East Asian font, its characters stay together too.
        (default, "中文，字AB12", 15, "中文，字AB12", false),
        // Every gap of a text without kerning, below its smallest kerned size too, and of an
        // earlier mode.
        ("", "中(文)AB", 15, "中|(|文|)|A|B", true),
        (r#"<w:kern w:val="48"/>"#, "Word", 15, "W|o|r|d", true),
        (kerned, "中(文)AB", 14, "中|(|文|)|A|B", true),
    ];
    for (run, text, mode, bars, starts_left) in cases {
        let expected = (bars.to_owned(), starts_left);
        let seen = widened(
            &styled_run(run, text),
            &text.replace(' ', ""),
            (mode, false),
        );
        assert_eq!(seen, expected, "{run} {text} {mode}");
    }
}

#[test]
fn widens_a_distributed_line_beside_note_marks_equations_and_balanced_spaces() {
    let run = |text: &str| styled_run(r#"<w:kern w:val="2"/>"#, text);
    let mark = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
    let equation = "<m:oMath><m:r><m:t>7=8</m:t></m:r></m:oMath>";
    let around = |middle: &str| format!("{}{middle}{}", run("ab "), run(" cd"));
    // (runs, characters, mode and balanced spaces, where the line widens)
    let cases = [
        // `SpaceKind::InlineEdge`: a gap on each side of a note mark, none for its space.
        (around(mark), "ab1cd", (15, false), "ab|1|cd"),
        // `SpaceKind::BalancedShrink`: so with an equation, which stays together.
        (around(equation), "ab7=8cd", (15, false), "ab|7=8|cd"),
        // `SpaceKind::Balanced` and `SpaceKind::BalancedStretch`: every gap, kerned or not.
        (run("ab  cd 中"), "abcd中", (15, true), "a|b|c|d|中"),
        (run("第 3 条"), "第3条", (15, true), "第|3|条"),
        (around(mark), "ab1cd", (15, true), "a|b|1|c|d"),
        (around(equation), "ab7=8cd", (14, false), "a|b|7=8|c|d"),
    ];
    for (runs, text, settings, bars) in cases {
        let expected = (bars.to_owned(), true);
        assert_eq!(
            widened(&runs, text, settings),
            expected,
            "{runs} {settings:?}"
        );
    }
}

#[test]
fn centers_a_distributed_line_without_a_gap() {
    let tabbed = |rest: &str| format!(r"<w:r><w:t>ab</w:t><w:tab/>{rest}</w:r>");
    let fitted = r#"<w:r><w:rPr><w:fitText w:val="1800" w:id="5"/></w:rPr><w:t>ab</w:t></w:r>"#;
    // (runs, compatibility mode, starts at the left)
    let cases = [
        (tabbed(""), 15, false),
        (tabbed(""), 14, false),
        (tabbed("<w:t>c</w:t>"), 15, false),
        (tabbed("<w:t>cd</w:t>"), 15, true),
        (fitted.to_owned(), 15, false),
        (fitted.to_owned(), 14, true),
    ];
    for (runs, mode, starts_left) in cases {
        let seen = widened(&runs, "ab", (mode, false));
        assert_eq!(seen, ("ab".to_owned(), starts_left), "{runs} {mode}");
    }
}

/// [`Fake`] fonts in which each font of the emphasis marks is a font of its own, whose glyphs
/// have ink from their origin to 200 units right of it and 100 above. `without` has no glyph in
/// any font.
///
/// [`Fake`]: crate::layout::testing::Fake
struct MarkFonts {
    without: Option<char>,
}

impl MarkFonts {
    /// The fonts of the marks, whose place here makes their font index.
    const FAMILIES: [&str; 4] = ["SimSun", "MingLiU", "MS Mincho", "Batang"];

    /// The family of the mark font `font`.
    fn family(font: f_office_fonts::FontId) -> &'static str {
        Self::FAMILIES[usize::try_from(font.index() / 4 - 1).unwrap()]
    }
}

impl crate::Fonts for MarkFonts {
    fn face(
        &self,
        family: &f_office_fonts::FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        let mut face = crate::layout::testing::Fake.face(family, bold, italic)?;
        if let Some(place) = Self::FAMILIES.iter().position(|name| family.is(name)) {
            let index = 4 * (u32::try_from(place).ok()? + 1) + face.font.index();
            face.font = f_office_fonts::FontId::from_index(index);
        }
        Some(face)
    }

    fn glyph(&self, _font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        (self.without != Some(ch)).then_some(u32::from(ch))
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        crate::layout::testing::Fake.advance(font, glyph)
    }

    fn outline(
        &self,
        _font: f_office_fonts::FontId,
        _glyph: u32,
    ) -> Result<Vec<crate::OutlineCommand>, f_office_fonts::OutlineError> {
        use crate::OutlineCommand::{LineTo, MoveTo};
        Ok(vec![MoveTo([0, 0]), LineTo([200, 0]), LineTo([200, 100])])
    }
}

/// `body` laid out for `EmphasisMarks::ByLanguage` with the fonts `fonts` and `settings`.
fn emphasized_with(
    body: &str,
    fonts: &MarkFonts,
    settings: &crate::text::ShaperSettings,
) -> crate::layout::Pass {
    use crate::layout::EarlierPass;
    use crate::layout::testing::pass_on;
    use crate::quirks::EmphasisMarks;

    let (device, quirks) = on_base_with(|p| p.with_variant(EmphasisMarks::ByLanguage));
    pass_on(
        body,
        (NORMAL, None),
        None,
        Numbering::default(),
        (device, quirks, EarlierPass::default()),
        &(fonts, *settings),
    )
}

/// `body` laid out for `EmphasisMarks::ByLanguage` with the fonts `fonts`.
fn emphasized(body: &str, fonts: &MarkFonts) -> crate::layout::Pass {
    emphasized_with(body, fonts, &crate::text::ShaperSettings::base())
}

/// The run properties of the emphasis mark `kind` in the East Asian language `language`.
fn emphasis(kind: &str, language: &str) -> String {
    format!(r#"<w:lang w:eastAsia="{language}"/><w:em w:val="{kind}"/>"#)
}

/// The emphasis marks of a page, which are its glyphs without text: the font, the character
/// and the place of each.
fn marks(list: &f_office_paint::DisplayList) -> Vec<(&'static str, char, Length, Length)> {
    let glyphs = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) if run.text.is_empty() => Some(run),
            _ => None,
        });
    glyphs
        .flat_map(|run| run.glyphs.iter().map(|glyph| (run.font, glyph)))
        .map(|(font, glyph)| {
            let ch = char::from_u32(glyph.id).unwrap();
            (MarkFonts::family(font), ch, glyph.x, glyph.y)
        })
        .collect()
}

#[test]
fn makes_room_for_emphasis_marks_by_their_side_and_the_line_spacing() {
    let run = |marks: &str| styled_run(marks, "x");
    let above = emphasis("dot", "ja-JP");
    let below = emphasis("dot", "zh-CN");
    let both = format!("{}{}", run(&above), styled_run(&below, "y"));
    let paragraph_mark = format!("<w:pPr><w:rPr>{above}</w:rPr></w:pPr>{}", run(""));
    let line_break = format!("{}<w:r><w:rPr>{above}</w:rPr><w:br/></w:r>", run(""));
    let auto = |n: i64| format!(r#"w:line="{n}" w:lineRule="auto""#);
    let other =
        |rule: &str, points: i64| format!(r#"w:line="{}" w:lineRule="{rule}""#, points * 20);
    // (runs, spacing, line grid in points, how far down the text and the line below it go in
    // tenths of a point). The single line is 10 pt high, 2 pt of them below the baseline.
    let cases = [
        (run(&above), auto(240), 0, (25, 25)),
        (run(&below), auto(240), 0, (0, 25)),
        (run(&emphasis("underDot", "ja-JP")), auto(240), 0, (0, 25)),
        (both.clone(), auto(240), 0, (25, 50)),
        // The mark of the paragraph and a line break make the room too, without a mark drawn.
        (paragraph_mark, auto(240), 0, (25, 25)),
        (line_break, auto(240), 0, (25, 25)),
        // Spacing below single spacing scales the room.
        (run(&above), auto(192), 0, (20, 20)),
        // The room of the spacing holds the marks, exactly from 1.25 lines on.
        (run(&above), auto(288), 0, (25, 25)),
        (run(&above), auto(300), 0, (25, 0)),
        (run(&below), auto(300), 0, (0, 0)),
        (both, auto(348), 0, (25, 50)),
        // At least spacing has its room above the text, which goes up for a mark below it.
        (run(&above), other("atLeast", 12), 0, (25, 25)),
        (run(&above), other("atLeast", 14), 0, (0, 0)),
        (run(&below), other("atLeast", 14), 0, (-25, 0)),
        (run(&above), other("exact", 14), 0, (0, 0)),
        // A grid line that is too low grows by the room and not by a line of the grid; in a
        // higher one, whose text lies in its middle, the text goes up as far as it can.
        (run(&above), auto(240), 12, (25, 25)),
        (run(&below), auto(240), 14, (-20, 0)),
    ];
    for (runs, spacing, grid, down) in cases {
        let section = format!(
            r#"<w:sectPr><w:docGrid w:type="lines" w:linePitch="{}"/></w:sectPr>"#,
            grid * 20
        );
        let places = |runs: &str| {
            let (props, runs) = runs
                .strip_prefix("<w:pPr>")
                .and_then(|rest| rest.split_once("</w:pPr>"))
                .unwrap_or(("", runs));
            let body = format!(
                r"<w:p><w:pPr><w:spacing {spacing}/>{props}</w:pPr>{runs}</w:p>{}{section}",
                p("z")
            );
            let list = emphasized(&body, &MarkFonts { without: None }).list;
            ['x', 'z'].map(|ch| find(&list, ch).2 * DOT)
        };
        let plain = [r#"<w:em w:val="dot"/>"#, r#"<w:em w:val="underDot"/>"#]
            .iter()
            .fold(runs.clone(), |runs, mark| runs.replace(mark, ""));
        let (marked, plain) = (places(&runs), places(&plain));
        let near = |at: usize, tenths: i64| {
            let moved = marked[at] - plain[at];
            (moved - tenths * Length::UNITS_PER_POINT / 10).abs() <= DOT
        };
        assert!(
            near(0, down.0) && near(1, down.1),
            "{runs} {spacing} {grid}: {marked:?} {plain:?}"
        );
    }
}

#[test]
fn moves_a_line_whose_emphasis_marks_need_the_room_below_the_page_to_the_next_page() {
    let page = |lines: &str| {
        let body = format!(
            r#"{}<w:p>{}</w:p><w:sectPr><w:pgSz w:w="4000" w:h="{lines}"/><w:pgMar w:top="0" w:bottom="0" w:left="0" w:right="0" w:header="0" w:footer="0"/></w:sectPr>"#,
            p("a"),
            styled_run(&emphasis("dot", "zh-CN"), "x")
        );
        find(&emphasized(&body, &MarkFonts { without: None }).list, 'x').0
    };
    // Two lines of 10 pt, and the room of 2.5 pt below the second.
    assert_eq!([page("420"), page("460")], [1, 0]);
}

#[test]
fn draws_each_kind_of_emphasis_mark_in_the_font_of_its_language() {
    // (kind, language, font, character, the ink's middle right of the letter's middle and above
    // its baseline, in 1/10000 of the size)
    let cases = [
        ("dot", "zh-CN", ("SimSun", '\u{FF0E}'), (0, -3_068)),
        ("dot", "zh-TW", ("MingLiU", '\u{2027}'), (-24, 9_002)),
        ("dot", "ko-KR", ("Batang", '\u{02D9}'), (0, 9_115)),
        ("dot", "ja-JP", ("MS Mincho", '\u{FF0E}'), (-73, 10_695)),
        ("dot", "en-US", ("MS Mincho", '\u{FF0E}'), (-73, 10_695)),
        ("comma", "zh-CN", ("MS Mincho", '\u{3001}'), (278, 10_246)),
        ("circle", "zh-HK", ("MingLiU", '\u{3002}'), (-107, 8_831)),
        ("circle", "zh-CN", ("Batang", '\u{02DA}'), (0, 9_438)),
        ("underDot", "zh-TW", ("SimSun", '\u{FF0E}'), (0, -3_068)),
    ];
    for (kind, language, (font, ch), (right, above)) in cases {
        let body = format!("<w:p>{}</w:p>", styled_run(&emphasis(kind, language), "x"));
        let list = emphasized(&body, &MarkFonts { without: None }).list;
        let (_, x, y) = find(&list, 'x');
        let [(drawn_font, drawn, mark_x, mark_y)] = marks(&list)[..] else {
            panic!("{kind} {language} draws one mark");
        };
        assert_eq!((drawn_font, drawn), (font, ch), "{kind} {language}");
        // The letter is 5 pt wide, and the middle of the mark's ink lies 1 pt right of its
        // origin and 0.5 pt above it.
        let point = Length::UNITS_PER_POINT;
        let want_x = x + 5 * point / 2 - point + right * point / 1000;
        let want_y = y * DOT + point / 2 - above * point / 1000;
        assert!(
            (mark_x.units() - want_x).abs() <= DOT && (mark_y.units() - want_y).abs() <= DOT,
            "{kind} {language}: {mark_x:?} {mark_y:?}, not {want_x} {want_y}"
        );
    }
}

#[test]
fn draws_an_emphasis_mark_at_each_character_with_a_width_and_none_at_spaces() {
    let count = |props: &str, text: &str| {
        let props = format!("{}{props}", emphasis("dot", "ja-JP"));
        let body = format!("<w:p>{}</w:p>", styled_run(&props, text));
        marks(&emphasized(&body, &MarkFonts { without: None }).list).len()
    };
    assert_eq!(count("", "ab, 1\u{3000}中"), 5);
    // The signs that Word shows for formatting marks take none.
    assert_eq!(count("", "a·b°c¶"), 3);
}

#[test]
fn sizes_and_raises_an_emphasis_mark_with_its_superscript() {
    let body = |props: &str| {
        let props = format!("{}{props}", emphasis("dot", "ja-JP"));
        format!("<w:p>{}</w:p>", styled_run(&props, "x"))
    };
    let run_of = |props: &str| {
        let list = emphasized(&body(props), &MarkFonts { without: None }).list;
        let mark = list.pages()[0].items().iter().find_map(|item| match item {
            Item::Glyphs(run) if run.text.is_empty() => {
                Some((run.size, run.color, run.glyphs[0].y))
            }
            _ => None,
        });
        let (size, color, y) = mark.unwrap();
        (size, color, find(&list, 'x').2 * DOT - y.units())
    };
    let (full, black, up) = run_of("");
    let (small, red, small_up) =
        run_of(r#"<w:vertAlign w:val="superscript"/><w:color w:val="FF0000"/>"#);
    assert!(
        small < full && small_up < up,
        "{small:?} {full:?} {small_up} {up}"
    );
    assert_ne!(black, red);
}

#[test]
fn leaves_out_an_emphasis_mark_that_no_font_has_and_keeps_its_room() {
    let body = format!(
        "<w:p>{}</w:p>{}",
        styled_run(&emphasis("comma", "ja-JP"), "x"),
        p("z")
    );
    let with = emphasized(&body, &MarkFonts { without: None });
    let without = emphasized(
        &body,
        &MarkFonts {
            without: Some('\u{3001}'),
        },
    );
    assert_eq!(
        (marks(&with.list).len(), marks(&without.list).len()),
        (1, 0)
    );
    assert_eq!(find(&with.list, 'z'), find(&without.list, 'z'));
    assert!(with.font_notes.missing_glyphs.is_empty());
    assert!(!without.font_notes.missing_glyphs.is_empty());
}

#[test]
fn falls_back_to_document_east_asian_script_for_emphasis_marks() {
    let settings = crate::text::ShaperSettings {
        east_asian_script: Some(crate::props::EastAsianScript::Simplified),
        ..crate::text::ShaperSettings::base()
    };
    let body = format!(
        "<w:p>{}</w:p>{}",
        styled_run(r#"<w:em w:val="dot"/>"#, "x"),
        p("z")
    );
    let plain_body = format!("<w:p>{}</w:p>{}", styled_run("", "x"), p("z"));
    let marked = emphasized_with(&body, &MarkFonts { without: None }, &settings).list;
    let plain = emphasized_with(&plain_body, &MarkFonts { without: None }, &settings).list;
    let [(font, ch, _, _)] = marks(&marked)[..] else {
        panic!("expected one emphasis mark");
    };
    assert_eq!((font, ch), ("SimSun", '\u{FF0E}'));
    assert!((find(&marked, 'x').2 - find(&plain, 'x').2).abs() <= 1);
    assert!(find(&marked, 'z').2 > find(&plain, 'z').2);
}

#[test]
fn grows_at_least_line_with_fraction_drop_and_emphasis_mark() {
    let frac = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:oMath>"#;
    let body = |em: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="320" w:lineRule="atLeast"/></w:pPr>{}{frac}</w:p>{}"#,
            styled_run(em, "x"),
            p("z")
        )
    };
    let plain = emphasized(&body(""), &MarkFonts { without: None }).list;
    let marked = emphasized(
        &body(&emphasis("dot", "ja-JP")),
        &MarkFonts { without: None },
    )
    .list;
    // The fraction's drop below the baseline must not be consumed by the emphasis mark room.
    assert!(find(&marked, 'x').2 > find(&plain, 'x').2);
    assert!(find(&marked, 'z').2 > find(&plain, 'z').2);
}

#[test]
fn does_not_double_scale_emphasis_mark_for_small_caps_superscript() {
    let run_size = |props: &str| {
        let props = format!("{}{props}", emphasis("dot", "ja-JP"));
        let body = format!("<w:p>{}</w:p>", styled_run(&props, "x"));
        let list = emphasized(&body, &MarkFonts { without: None }).list;
        list.pages()[0]
            .items()
            .iter()
            .find_map(|item| match item {
                Item::Glyphs(run) if run.text.is_empty() => Some(run.size),
                _ => None,
            })
            .unwrap()
    };
    let sup = run_size(r#"<w:vertAlign w:val="superscript"/>"#);
    let small_sup = run_size(r#"<w:smallCaps/><w:vertAlign w:val="superscript"/>"#);
    // 4/5 of superscript size, allowing rounding to the nearest half-point.
    assert!(
        small_sup * 10 >= sup * 7 && small_sup * 10 <= sup * 9,
        "small_sup={small_sup:?} sup={sup:?}"
    );
}
