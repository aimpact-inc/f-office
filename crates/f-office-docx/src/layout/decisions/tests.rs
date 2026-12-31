//! The layout's target decisions on the variants of their quirks.

use super::{
    ChartUnits, GridTies, SliceStroke, SolidPaint, TableRules, area_share, chart_unit_label,
    chart_units, end_space_fit, grid_single_parts, inline_picture_cut, kept_end_spaces,
    lowered_picture_ascent, own_size_share, play_emf, play_wmf, property_date, screen_form_share,
    share_size, shrinks_marks_of_every_line, single_underline, slice_stroke, top_band_rows,
    translucent_paint, vinculum_rounding, vml_metafile_shift,
};
use crate::chart::{
    BarStacking, ChartGroup, Columns, Decimal, DisplayUnits, LineJoin, Series, SeriesFill,
    SeriesLabels, SliceOutline,
};
use crate::dates::DateTime;
use crate::grid::{Device, LineRounding};
use crate::lines::{EndSpaceFit, VinculumOf};
use crate::mode::{CompatibilityMode, ModeRules};
use crate::profile::Profile;
use crate::quirks::{
    AreaShare, CellTopBand, ChartDisplayUnits, ChartSliceOutline, ChartUnitLabel,
    EastAsianUnderline, EmfFrameSpan, GridSingleLine, GridStepsTop, InlinePictureClip,
    LoweredPictureAscent, MarkShrinkBefore15, MathBarDots, PercentCellRounding, PropertyDateZone,
    RightToLeftEndSpace, ShareSize, TranslucentPaint, VmlPictureRoom, WmfForm,
};
use f_office_drawingml::shape::{CompoundLine, Geometry, ShapeLook};
use f_office_drawingml::theme::ShapeTheme;
use f_office_paint::{Group, GroupPlaces, Item, Opacity, Rgb};
use f_office_units::Length;

/// A red outline of one point's width with the join `join`, dashed or not.
fn red_outline(join: LineJoin, dashed: bool) -> SliceOutline {
    let red = Rgb { r: 255, g: 0, b: 0 };
    SliceOutline {
        look: ShapeLook::plain(
            Geometry::Line,
            None,
            Some((red, Length::from_units(Length::UNITS_PER_POINT))),
        ),
        join,
        dashed,
        solid_fill: true,
    }
}

#[test]
fn strokes_a_solid_slice_outline_with_a_round_join_or_none_where_the_target_does() {
    let round = Profile::base()
        .with_variant(ChartSliceOutline::RoundJoins)
        .quirks();
    let theme = ShapeTheme::default();
    let stroked = SliceStroke::Round {
        paint: SolidPaint::opaque(Rgb { r: 255, g: 0, b: 0 }),
        width: Length::from_units(Length::UNITS_PER_POINT),
    };
    for join in [LineJoin::Unwritten, LineJoin::Round] {
        let found = slice_stroke(&round, Some(&red_outline(join, false)), &theme);
        assert_eq!(found, stroked);
    }
    assert_eq!(slice_stroke(&round, None, &theme), SliceStroke::None);
}

#[test]
fn leaves_out_the_other_slice_outlines_and_every_one_where_the_target_does_not_know_them() {
    let base = Profile::base();
    let round = base.with_variant(ChartSliceOutline::RoundJoins).quirks();
    let theme = ShapeTheme::default();
    let mut double = red_outline(LineJoin::Round, false);
    double.look.compound = CompoundLine::Double;
    let mut gradient = red_outline(LineJoin::Round, false);
    gradient.solid_fill = false;
    let mut unresolved = red_outline(LineJoin::Round, false);
    unresolved.look = ShapeLook::plain(Geometry::Line, None, None);
    let others = [
        red_outline(LineJoin::Miter, false),
        red_outline(LineJoin::Bevel, false),
        red_outline(LineJoin::Round, true),
        double,
        gradient,
        unresolved,
    ];
    for outline in &others {
        let found = slice_stroke(&round, Some(outline), &theme);
        assert_eq!(found, SliceStroke::LeftOut, "{outline:?}");
    }
    let unknown = base.with_variant(ChartSliceOutline::Unknown).quirks();
    let plain = red_outline(LineJoin::Round, false);
    let found = slice_stroke(&unknown, Some(&plain), &theme);
    assert_eq!(found, SliceStroke::LeftOut);
}

#[test]
fn counts_kept_rtl_end_spaces_in_the_fit_in_a_left_to_right_paragraph() {
    let base = Profile::base();
    let kept = base
        .with_variant(RightToLeftEndSpace::RunLevelBesideLeftToRight)
        .quirks();
    let paragraph = base
        .with_variant(RightToLeftEndSpace::ParagraphLevel)
        .quirks();
    let fit = |quirks, bidi| end_space_fit(quirks, bidi) == EndSpaceFit::WithRightToLeftSpaces;
    assert!(fit(&kept, false));
    assert!(!fit(&kept, true));
    assert!(!fit(&paragraph, false));
    // The spaces of runs with `w:rtl` keep their level beside left-to-right text only.
    assert_eq!(kept_end_spaces(&kept, || true, [true, true, false]), 2);
    assert_eq!(kept_end_spaces(&kept, || false, [true]), 0);
    assert_eq!(kept_end_spaces(&paragraph, || true, [true]), 0);
}

#[test]
fn writes_a_date_property_in_utc_or_as_its_local_date() {
    // 23:30 UTC on January 15, which is the next day 8 hours east of UTC.
    let late = DateTime {
        year: 2026,
        month: 1,
        day: 15,
        hour: 23,
        minute: 30,
        second: 0,
    };
    let base = Profile::base();
    let utc = base.with_variant(PropertyDateZone::Utc).quirks();
    let local = base.with_variant(PropertyDateZone::LocalDate).quirks();
    let picture = Some("yyyy-MM-dd HH:mm");
    assert_eq!(
        property_date(&utc, 480, late, picture).as_deref(),
        Some("2026-01-15 23:30")
    );
    assert_eq!(property_date(&utc, 480, late, None), None);
    assert_eq!(
        property_date(&local, 480, late, picture).as_deref(),
        Some("2026-01-16 00:00")
    );
    assert_eq!(
        property_date(&local, 480, late, None).as_deref(),
        Some("16/1/2026")
    );
    assert_eq!(
        property_date(&local, -300, late, None).as_deref(),
        Some("15/1/2026")
    );
}

#[test]
fn paints_a_top_band_from_the_line_also_for_a_merged_cell_that_starts_a_page() {
    // A band from the line, (12, 13), and one below the margin, (13, 37), in layout units.
    let pt = Length::from_units;
    let from_line = || Some((pt(12), pt(13)));
    let below_margin = || Some((pt(13), pt(37)));
    let base = Profile::base();
    let margin = base.with_variant(CellTopBand::BelowMargin).quirks();
    let line = base.with_variant(CellTopBand::FromLineEdge).quirks();
    let band = |quirks, merged| top_band_rows(quirks, merged, below_margin, from_line);
    // A cell that continues no merged region.
    assert_eq!(band(&margin, (false, false)), below_margin());
    assert_eq!(band(&line, (false, false)), from_line());
    // A cell that continues one at the top of a page takes its own line, and its band there.
    assert_eq!(band(&margin, (true, false)), None);
    assert_eq!(band(&line, (true, false)), from_line());
    // A cell that continues one on the same page has neither.
    assert_eq!(band(&margin, (true, true)), None);
    assert_eq!(band(&line, (true, true)), None);
}

#[test]
fn paints_no_top_band_of_no_height_and_one_below_the_margin_without_a_top_line() {
    let pt = Length::from_units;
    let below_margin = || Some((pt(13), pt(37)));
    let line = Profile::base()
        .with_variant(CellTopBand::FromLineEdge)
        .quirks();
    // A line whose band has no height, and a cell without a top line.
    let flat = || Some((pt(12), pt(12)));
    assert_eq!(
        top_band_rows(&line, (false, false), below_margin, flat),
        None
    );
    assert_eq!(
        top_band_rows(&line, (false, false), below_margin, || None),
        below_margin()
    );
}

#[test]
fn cuts_an_inline_picture_only_on_a_target_that_clips_it() {
    let base = Profile::base();
    let band = (Length::from_units(254_000), Length::from_units(762_000));
    let clips = base.with_variant(InlinePictureClip::LineBox).quirks();
    assert_eq!(inline_picture_cut(&clips, || Some(band)), Some(band));
    assert_eq!(
        inline_picture_cut(&clips, || None::<(Length, Length)>),
        None
    );
    let whole = base.with_variant(InlinePictureClip::Unknown).quirks();
    assert_eq!(inline_picture_cut(&whole, || Some(band)), None);
}

#[test]
fn places_an_east_asian_underline_from_the_pixel_depth_where_the_target_does() {
    let base = Profile::base();
    let pixels = base.with_variant(EastAsianUnderline::PixelDescent).quirks();
    let post = base.with_variant(EastAsianUnderline::PostTable).quirks();
    let device = Device::per_inch(600).unwrap();
    let dot = device.dots(1);
    let size = Length::from_half_points(21).unwrap();
    let from_post = || (-(dot * 6), dot * 2);
    // 10.5 pt is 87.5 pixels at 600 dpi, 88 rounded; a depth of 36 units of 256 there is 12.375
    // pixels, 12 rounded.
    let depth = |pels: u16| (pels == 88).then_some(12);
    // 0.7 of 12 pixels is 8.4, 8 rounded, and 4 more: 12 dots below the baseline. A twentieth of
    // 10.5 pt is 10.5 twips, 11 rounded, which is 0.55 pt or 4.58 dots: 5 dots.
    assert_eq!(
        single_underline(&pixels, &device, (size, true), from_post, depth),
        (-(dot * 12), dot * 5)
    );
    assert_eq!(
        single_underline(&pixels, &device, (size, false), from_post, depth),
        from_post()
    );
    assert_eq!(
        single_underline(&post, &device, (size, true), from_post, depth),
        from_post()
    );
    // A size whose depth the face does not give keeps the post line.
    assert_eq!(
        single_underline(&pixels, &device, (size, true), from_post, |_| None),
        from_post()
    );
}

#[test]
fn shrinks_the_marks_of_every_line_before_mode_15_only_under_every_line() {
    let base = Profile::base();
    let every = base.with_variant(MarkShrinkBefore15::EveryLine).quirks();
    let justified = base
        .with_variant(MarkShrinkBefore15::JustifiedLines)
        .quirks();
    let rules = |mode| ModeRules::of(mode);
    assert!(shrinks_marks_of_every_line(
        &every,
        rules(CompatibilityMode::Mode14)
    ));
    assert!(shrinks_marks_of_every_line(
        &every,
        rules(CompatibilityMode::Below14)
    ));
    // From mode 15 only a justified line shrinks its marks, on every target.
    assert!(!shrinks_marks_of_every_line(
        &every,
        rules(CompatibilityMode::Mode15)
    ));
    assert!(!shrinks_marks_of_every_line(
        &justified,
        rules(CompatibilityMode::Mode14)
    ));
}

/// A clustered column chart of one series of the value 2,000,000, whose value axis writes the
/// display units `units`.
fn chart_with_units(units: Option<DisplayUnits>) -> Columns {
    let series = Series {
        fill: SeriesFill::Color(f_office_drawingml::color::DrawColor::rgb(Rgb::BLACK)),
        values: vec![Decimal::parse("2000000")],
        name: None,
        labels: SeriesLabels::Hidden,
    };
    let group = ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    };
    let mut chart = Columns::plain(vec![series], 1, group, None);
    chart.display_units = units;
    chart
}

#[test]
fn shows_a_chart_in_its_display_units_only_where_the_target_divides_them() {
    let base = Profile::base();
    let divided = base.with_variant(ChartDisplayUnits::Divided).quirks();
    let unknown = base.with_variant(ChartDisplayUnits::Unknown).quirks();
    let millions = Some(DisplayUnits {
        unit: Decimal::parse("1E6").unwrap(),
        label: false,
    });
    let chart = chart_with_units(millions);
    let ChartUnits::Divided(shown) = chart_units(&divided, &chart) else {
        panic!("the chart is not divided");
    };
    assert_eq!(shown.series[0].values, [Decimal::parse("2")]);
    assert_eq!(chart_units(&unknown, &chart), ChartUnits::LeftOut);
    let plain = chart_with_units(None);
    assert_eq!(chart_units(&divided, &plain), ChartUnits::Whole);
    assert_eq!(chart_units(&unknown, &plain), ChartUnits::Whole);
}

/// A unit label in the theme's minor face at 10 pt, bold, that stands at the top of the axis.
fn unit_label() -> Box<crate::chart::AxisTitle> {
    Box::new(crate::chart::AxisTitle {
        size: 20,
        text: crate::chart::TitleText {
            kern: 0,
            lines: vec!["Millions".to_owned()],
            font: crate::props::FontRef::MinorLatin,
            complex: crate::chart::ComplexText::default(),
            bold: true,
            italic: false,
            fill: None,
            styled_lines: None,
            box_look: None,
        },
        corner: None,
        along: crate::chart::TitleAlong::BelowTop,
        overlay: false,
    })
}

#[test]
fn draws_the_unit_label_as_the_value_axis_title_only_where_the_target_draws_it() {
    use crate::chart::AxisTitles;
    let base = Profile::base();
    let top = base.with_variant(ChartUnitLabel::TopOfAxis).quirks();
    let unknown = base.with_variant(ChartUnitLabel::Unknown).quirks();
    let mut chart = chart_with_units(Some(DisplayUnits {
        unit: Decimal::parse("1E6").unwrap(),
        label: true,
    }));
    chart.unit_label = Some(unit_label());
    let mut left_out = chart.clone();
    let mut drawn = chart.clone();
    let mut titled = chart.clone();
    titled.axis_titles = AxisTitles::Drawn {
        value: Some(unit_label()),
        category: None,
    };
    let mut other = chart.clone();
    other.unit_label = None;
    let mut plain = chart_with_units(None);
    assert_eq!(
        (
            chart_unit_label(&unknown, &mut left_out),
            left_out.draw_unit_labels,
            chart_unit_label(&top, &mut drawn),
            drawn.draw_unit_labels,
            chart_unit_label(&top, &mut titled),
            titled.draw_unit_labels,
            chart_unit_label(&top, &mut other),
            other.draw_unit_labels,
            chart_unit_label(&unknown, &mut plain),
            plain.draw_unit_labels,
        ),
        (
            false, false, true, true, true, true, false, false, true, false
        )
    );
    assert_eq!(drawn.unit_label, Some(unit_label()));
}

#[test]
fn shifts_vml_metafiles_by_half_a_dot_only_under_natural_scale() {
    let base = Profile::base();
    let natural = base.with_variant(VmlPictureRoom::NaturalScale).quirks();
    let as_written = base.with_variant(VmlPictureRoom::AsWritten).quirks();
    let half_dot = Device::per_inch(600).unwrap().dots(1).div_toward_zero(2);
    assert_eq!(half_dot, Length::from_units(1_524));
    assert_eq!(vml_metafile_shift(&natural, half_dot), half_dot);
    assert_eq!(vml_metafile_shift(&as_written, half_dot), Length::ZERO);
}

#[test]
fn plays_plain_drawingml_emf_with_inclusive_span_and_others_on_whole_pixels_only_under_rule() {
    let record = |kind: u32, words: &[i32]| {
        let size = u32::try_from(8 + words.len() * 4).unwrap();
        let mut out = Vec::with_capacity(size as usize);
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        for w in words {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out
    };
    let mut emf = record(
        1,
        &[
            0,
            0,
            99,
            99,
            0,
            0,
            1000,
            1000,
            0x464D_4520,
            0x10000,
            0,
            0,
            0,
            0,
            0,
            0,
            100,
            100,
            10,
            10,
        ],
    );
    emf.extend(record(39, &[1, 0, 0, 0])); // EMR_CREATEBRUSHINDIRECT
    emf.extend(record(37, &[1])); // EMR_SELECTOBJECT
    emf.extend(record(37, &[0x8000_0008u32.cast_signed()])); // NULL_PEN
    emf.extend(record(43, &[50, 50, 100, 100])); // EMR_RECTANGLE
    emf.extend(record(14, &[0, 0, 0])); // EMR_EOF

    let frame = f_office_emf::Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_points(100).unwrap(),
        height: Length::from_points(100).unwrap(),
    };
    let base = Profile::base();
    let span_frame = base.with_variant(EmfFrameSpan::Frame).quirks();
    let span_inc = base
        .with_variant(EmfFrameSpan::InclusivePlainDrawingMl)
        .quirks();

    let drawn_frame = play_emf(&span_frame, false, &emf, frame).unwrap().value;
    let drawn_drawingml = play_emf(&span_inc, false, &emf, frame).unwrap().value;
    let drawn_vml = play_emf(&span_inc, true, &emf, frame).unwrap().value;
    // A frame of whole pixels: a VML picture keeps the span alone.
    assert_eq!(drawn_vml, drawn_frame);
    assert_ne!(drawn_drawingml, drawn_frame);
    // The frame's right side (bytes 32 to 36 of the header) at 1,005 hundredths of a
    // millimeter: a span of 100.5 pixels, which a VML picture puts on 101 pixels of a box of
    // 101.5 under the rule.
    let mut fraction = emf;
    fraction[32..36].copy_from_slice(&1005_i32.to_le_bytes());
    let fraction_frame = play_emf(&span_frame, true, &fraction, frame).unwrap().value;
    let fraction_vml = play_emf(&span_inc, true, &fraction, frame).unwrap().value;
    assert_ne!(fraction_vml, fraction_frame);
}

#[test]
fn cuts_a_share_of_an_area_toward_zero_to_whole_tenths_only_where_the_target_does() {
    let base = Profile::base();
    let tenths = base.with_variant(AreaShare::WholeTenths).quirks();
    assert_eq!(area_share(&tenths, 12_628), 12_600);
    assert_eq!(area_share(&tenths, -10_257), -10_200);
    assert_eq!(area_share(&tenths, 45_500), 45_500);
    let written = base.with_variant(AreaShare::AsWritten).quirks();
    assert_eq!(area_share(&written, 12_628), 12_628);
    assert_eq!(area_share(&written, -10_257), -10_257);
}

#[test]
fn puts_a_size_from_a_share_on_the_nearest_whole_twip_only_where_the_target_does() {
    let twips = |hundredths: i64| Length::from_units(hundredths * Length::UNITS_PER_TWIP / 100);
    let base = Profile::base();
    let nearest = base.with_variant(ShareSize::NearestTwip).quirks();
    assert_eq!(share_size(&nearest, twips(130_968)), twips(131_000));
    assert_eq!(share_size(&nearest, twips(128_520)), twips(128_500));
    let exact = base.with_variant(ShareSize::Exact).quirks();
    assert_eq!(share_size(&exact, twips(130_968)), twips(130_968));
}

#[test]
fn spreads_the_rounding_residual_of_percent_cells_from_the_first_column_where_the_target_does() {
    let base = Profile::base();
    let each = TableRules::of(&base.with_variant(PercentCellRounding::EachCell).quirks());
    let spread = TableRules::of(
        &base
            .with_variant(PercentCellRounding::SpreadFromFirst)
            .quirks(),
    );
    // 16 %, 16 % and 7 % of 10,221 twips: 1,635.36, 1,635.36 and 715.47, 3,986.19 in all.
    let sixteens = [800, 800, 350];
    assert_eq!(
        each.percent_twips(10_221, &sixteens, 5000),
        [1635, 1635, 715]
    );
    assert_eq!(
        spread.percent_twips(10_221, &sixteens, 5000),
        [1636, 1635, 715]
    );
    // Four quarters of 9,002 twips, 2,250.5 each: rounded alone they ask for two twips more.
    let quarters = [1250; 4];
    assert_eq!(each.percent_twips(9002, &quarters, 5000), [2251; 4]);
    assert_eq!(
        spread.percent_twips(9002, &quarters, 5000),
        [2250, 2250, 2251, 2251]
    );
    assert_eq!(spread.percent_twips(9004, &quarters, 5000), [2251; 4]);
    assert_eq!(spread.percent_twips(9004, &[], 5000), Vec::<i64>::new());
}

#[test]
fn takes_the_top_of_a_grid_line_from_the_sum_where_the_target_says_so() {
    // On a pitch of 360 twips, which binary fixed-point points hold exactly, a half goes down
    // the page by the pitch; with `FixedPointSum` the sum decides the top.
    let twips = |value| Length::from_twips(value).unwrap();
    let parts = (twips(240), twips(60));
    let ties = |variant| {
        let profile = Profile::base()
            .with_variant(GridSingleLine::PartsRounded)
            .with_variant(variant);
        let device = profile.device();
        grid_single_parts(&profile.quirks(), &device, parts, twips(360)).map(|(_, ties)| ties)
    };
    let down = crate::grid::Rounding::HalfUp;
    assert_eq!(ties(GridStepsTop::PitchTies), Some(GridTies::Pitch(down)));
    assert_eq!(
        ties(GridStepsTop::FixedPointSum),
        Some(GridTies::FixedPointSum(down))
    );
}

/// A WMF file with a placeable header of `size` logical units at `inch` units an inch, holding
/// `records`, each its function and its 16-bit words.
fn placeable_wmf(size: (i16, i16), inch: u16, records: &[(u16, Vec<i16>)]) -> Vec<u8> {
    placeable_wmf_at((0, 0), size, inch, records)
}

/// A WMF file whose placeable header's bounding box starts at `origin` and is `size` logical
/// units at `inch` units an inch, holding `records`, each its function and its 16-bit words.
fn placeable_wmf_at(
    origin: (i16, i16),
    size: (i16, i16),
    inch: u16,
    records: &[(u16, Vec<i16>)],
) -> Vec<u8> {
    let mut body = Vec::new();
    for (function, words) in records {
        body.extend_from_slice(&u32::try_from(3 + words.len()).unwrap().to_le_bytes());
        body.extend_from_slice(&function.to_le_bytes());
        for word in words {
            body.extend_from_slice(&word.to_le_bytes());
        }
    }
    // META_EOF.
    body.extend_from_slice(&3_u32.to_le_bytes());
    body.extend_from_slice(&0_u16.to_le_bytes());
    let mut file = Vec::new();
    file.extend_from_slice(&0x9AC6_CDD7_u32.to_le_bytes());
    file.extend_from_slice(&0_u16.to_le_bytes());
    for side in [origin.0, origin.1, origin.0 + size.0, origin.1 + size.1] {
        file.extend_from_slice(&side.to_le_bytes());
    }
    file.extend_from_slice(&inch.to_le_bytes());
    file.extend_from_slice(&[0; 6]);
    // META_HEADER: a file in memory, 9 words of header, version 0x0300, then its size in words,
    // no objects, no largest record and no parameters.
    for word in [1_u16, 9, 0x0300] {
        file.extend_from_slice(&word.to_le_bytes());
    }
    file.extend_from_slice(&u32::try_from(9 + body.len() / 2).unwrap().to_le_bytes());
    file.extend_from_slice(&[0; 8]);
    file.extend(body);
    file
}

/// `META_STRETCHDIB` of a bitmap of one blue pixel over `left`, `top`, `width` and `height`.
fn stretch_dib(left: i16, top: i16, width: i16, height: i16) -> (u16, Vec<i16>) {
    let mut dib = Vec::new();
    for value in [40_i32, 1, 1] {
        dib.extend_from_slice(&value.to_le_bytes());
    }
    dib.extend_from_slice(&1_u16.to_le_bytes());
    dib.extend_from_slice(&24_u16.to_le_bytes());
    dib.extend_from_slice(&[0; 24]);
    dib.extend_from_slice(&[200, 90, 30, 0]);
    let mut words = vec![0x0020, 0x00CC, 0, 1, 1, 0, 0, height, width, top, left];
    words.extend(
        dib.as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair)),
    );
    (0x0F43, words)
}

#[test]
fn fills_the_window_over_the_held_size_in_whole_pixels() {
    // A screen of 2,560 by 1,600 pixels over 344 by 215 mm, whose pixel is 0.380906 pt.
    let whole = |values: [u32; 2]| values.map(|value| std::num::NonZeroU32::new(value).unwrap());
    let screen = crate::configuration::ScreenPixels::of(crate::configuration::Screen {
        pixels: Some(whole([2_560, 1_600])),
        millimeters: Some(whole([344, 215])),
    })
    .unwrap();
    // 1,000 by 800 units at 1,440 an inch: 1,763 by 1,411 hundredths of a millimeter, rounded
    // down, which are 131.200 by 105.004 pixels of 0.134375 mm; the window fills 131 by 105 of
    // them, which are 131.80 by 106.00 of the form's 132 by 106 whole pixels.
    let file = placeable_wmf((1_000, 800), 1_440, &[rectangle_of_window()]);
    // The share is 131 over 131.200 (1,763 * 2,560 / 34,400) across and 105 over 105.004
    // (1,411 * 1,600 / 21,500) down.
    assert_eq!(
        screen_form_share(screen, &file),
        f_office_emf::WindowShare::new(
            (131 * 34_400, 1_763 * 2_560),
            (105 * 21_500, 1_411 * 1_600)
        )
    );
    // 100 by 80 units at 96 an inch: 2,645 by 2,116 hundredths of a millimeter, rounded down,
    // which are 196.837 by 157.470 pixels; the window fills the nearest whole pixels, 197 across,
    // rounded up, by 157 down, rounded down.
    let bitmap = placeable_wmf((100, 80), 96, &[stretch_dib(0, 0, 100, 80)]);
    assert_eq!(
        screen_form_share(screen, &bitmap),
        f_office_emf::WindowShare::new(
            (197 * 34_400, 2_645 * 2_560),
            (157 * 21_500, 2_116 * 1_600)
        )
    );
    assert_eq!(screen_form_share(screen, &file[22..]), None);
}

#[test]
fn starts_a_drawingml_picture_window_at_its_origin_on_whole_pixels() {
    // A screen of 2,560 by 1,600 pixels over 344 by 215 mm, whose pixel is 0.380906 pt.
    let whole = |values: [u32; 2]| values.map(|value| std::num::NonZeroU32::new(value).unwrap());
    let screen = crate::configuration::ScreenPixels::of(crate::configuration::Screen {
        pixels: Some(whole([2_560, 1_600])),
        millimeters: Some(whole([344, 215])),
    })
    .unwrap();
    // A bounding box of 47 by 65 units at 72 an inch from 238 and 539: its own size is 123.390
    // (30,561,280 over 247,680) by 170.646 (26,416,000 over 154,800) pixels, whose window fills
    // 123 by 171. Its origin is 624.827 and 1,415.049 pixels, 625 and 1,415 whole, and 8,396
    // and 19,015 hundredths of a millimeter held, 624.819 and 1,415.070 pixels: the window
    // starts 6,240 over 34,400 pixels right of the box's corner and 1,500 over 21,500 above it.
    let file = placeable_wmf_at((238, 539), (47, 65), 72, &[]);
    assert_eq!(
        own_size_share(screen, &file),
        f_office_emf::WindowShare::new((123 * 247_680, 30_561_280), (171 * 154_800, 26_416_000))
            .and_then(|share| share.starting_at(
                (6_240 * 247_680, 34_400 * 30_561_280),
                (-1_500 * 154_800, 21_500 * 26_416_000)
            ))
    );
    // 333 units at 72 an inch are 11,747.5 hundredths of a millimeter, held as 11,747, a half
    // down: 874.195 pixels, from the whole 874 of the exact 874.233. -250 units are -8,819
    // hundredths, -656.298 pixels, from the whole -656 of the exact -656.331.
    let tie = placeable_wmf_at((333, -250), (144, 72), 72, &[]);
    assert_eq!(
        own_size_share(screen, &tie),
        f_office_emf::WindowShare::new((378 * 247_680, 93_634_560), (189 * 154_800, 29_260_800))
            .and_then(|share| share.starting_at(
                (-6_720 * 247_680, 34_400 * 93_634_560),
                (6_400 * 154_800, 21_500 * 29_260_800)
            ))
    );
}

#[test]
fn starts_the_window_of_a_file_with_a_palette_at_the_box_corner() {
    let whole = |values: [u32; 2]| values.map(|value| std::num::NonZeroU32::new(value).unwrap());
    let screen = crate::configuration::ScreenPixels::of(crate::configuration::Screen {
        pixels: Some(whole([2_560, 1_600])),
        millimeters: Some(whole([344, 215])),
    })
    .unwrap();
    // The file of the test above, with a palette of one color (`META_CREATEPALETTE`: version
    // 0x0300, one entry) before its end: the window keeps its span and starts at the corner.
    let palette = (0x00F7, vec![0x0300, 1, 0, 0]);
    let file = placeable_wmf_at((238, 539), (47, 65), 72, &[palette]);
    assert!(f_office_emf::creates_palette(&file));
    assert_eq!(
        own_size_share(screen, &file),
        f_office_emf::WindowShare::new((123 * 247_680, 30_561_280), (171 * 154_800, 26_416_000))
    );
}

/// `META_RECTANGLE` over the window of 1,000 by 800 units.
fn rectangle_of_window() -> (u16, Vec<i16>) {
    (0x041B, vec![800, 1_000, 0, 0])
}

/// For each target whose profile has a screen, what `play_wmf` draws of `file` in a frame of 50
/// by 40 pt under `WmfForm::ScreenForm` and under `WmfForm::WholeBox`, for a VML picture when
/// `from_vml` is set and for a DrawingML picture otherwise.
fn drawn_on_screens(
    from_vml: bool,
    file: &[u8],
) -> Vec<(Vec<f_office_emf::Drawing>, Vec<f_office_emf::Drawing>)> {
    let frame = f_office_emf::Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_points(50).unwrap(),
        height: Length::from_points(40).unwrap(),
    };
    crate::Target::all()
        .filter_map(|target| {
            let profile = Profile::of(target).unwrap();
            let own = profile.screen()?;
            let drawn = |quirks| {
                play_wmf(&quirks, Some(own), from_vml, file, frame)
                    .unwrap()
                    .value
            };
            Some((
                drawn(profile.with_variant(WmfForm::ScreenForm).quirks()),
                drawn(profile.with_variant(WmfForm::WholeBox).quirks()),
            ))
        })
        .collect()
}

#[test]
fn plays_a_vml_picture_window_over_its_share_only_where_the_target_draws_on_a_screen() {
    let file = placeable_wmf((1_000, 800), 1_440, &[rectangle_of_window()]);
    let drawn = drawn_on_screens(true, &file);
    // A target that draws on the screen needs one: each target whose profile has one.
    assert!(!drawn.is_empty(), "no target draws on a screen");
    for (form, whole) in drawn {
        assert_ne!(form, whole);
    }
    // One bitmap over the whole window fills the frame; one that reaches past it does not, nor
    // one after a fill.
    let over = placeable_wmf((1_000, 800), 1_440, &[stretch_dib(0, 0, 1_000, 800)]);
    for (form, whole) in drawn_on_screens(true, &over) {
        assert_eq!(form, whole);
    }
    let past = placeable_wmf((1_000, 800), 1_440, &[stretch_dib(0, 0, 1_013, 800)]);
    let filled = placeable_wmf(
        (1_000, 800),
        1_440,
        &[rectangle_of_window(), stretch_dib(0, 0, 1_000, 800)],
    );
    for (form, whole) in drawn_on_screens(true, &past)
        .into_iter()
        .chain(drawn_on_screens(true, &filled))
    {
        assert_ne!(form, whole);
    }
}

#[test]
fn plays_a_drawingml_picture_window_over_its_own_share_where_the_target_draws_on_a_screen() {
    let file = placeable_wmf((1_000, 800), 1_440, &[rectangle_of_window()]);
    let drawingml = drawn_on_screens(false, &file);
    assert!(!drawingml.is_empty(), "no target draws on a screen");
    // A DrawingML picture's file fills its own share, not the share of a VML picture.
    for ((form, whole), (vml_form, _)) in drawingml.iter().zip(drawn_on_screens(true, &file)) {
        assert_ne!(form, whole);
        assert_ne!(*form, vml_form);
    }
    // One bitmap over the whole window of a DrawingML picture keeps its share.
    let over = placeable_wmf((1_000, 800), 1_440, &[stretch_dib(0, 0, 1_000, 800)]);
    for (form, whole) in drawn_on_screens(false, &over) {
        assert_ne!(form, whole);
    }
}

#[test]
fn lowered_picture_ascent_follows_its_variant() {
    for target in crate::Target::all() {
        let profile = Profile::of(target).unwrap();
        let whole = profile
            .with_variant(LoweredPictureAscent::WholeDots)
            .quirks();
        let exact = profile.with_variant(LoweredPictureAscent::Exact).quirks();
        assert_eq!(lowered_picture_ascent(&whole, || 161), Some(161));
        assert_eq!(lowered_picture_ascent(&exact, || 161), None);
    }
}

#[test]
fn rounds_a_math_bar_by_its_variant_and_a_border_box_line_to_the_nearest_dot() {
    for target in crate::Target::all() {
        let profile = Profile::of(target).unwrap();
        let sixty_fourths = profile.with_variant(MathBarDots::SixtyFourths).quirks();
        let nearest = profile.with_variant(MathBarDots::Nearest).quirks();
        for of in [VinculumOf::Radical, VinculumOf::Bar] {
            assert_eq!(
                vinculum_rounding(&sixty_fourths, of),
                LineRounding::SixtyFourths
            );
            assert_eq!(vinculum_rounding(&nearest, of), LineRounding::Nearest);
        }
        for quirks in [&sixty_fourths, &nearest] {
            assert_eq!(
                vinculum_rounding(quirks, VinculumOf::BorderBox),
                LineRounding::Nearest
            );
        }
    }
}

/// Red, and red at half its opacity mixed with white.
const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
const PINK: Rgb = Rgb {
    r: 255,
    g: 128,
    b: 128,
};

#[test]
fn paints_a_translucent_color_mixed_with_white_or_as_itself_at_its_opacity() {
    let half = Opacity::clamped(50_000);
    for target in crate::Target::all() {
        let profile = Profile::of(target).unwrap();
        let on_white = profile.with_variant(TranslucentPaint::OnWhite).quirks();
        let layered = profile.with_variant(TranslucentPaint::Layered).quirks();
        // Mixed with white, the color draws opaque.
        assert_eq!(
            translucent_paint(&on_white, (RED, half)),
            SolidPaint::opaque(PINK)
        );
        // Layered, the color stays with its opacity, and shows the mix over white.
        let laid = translucent_paint(&layered, (RED, half));
        assert_eq!(
            (laid.color, laid.opacity, laid.over_white()),
            (RED, half, PINK)
        );
        // An opaque color is the same under either variant.
        for quirks in [&on_white, &layered] {
            assert_eq!(
                translucent_paint(quirks, (RED, Opacity::FULL)),
                SolidPaint::opaque(RED)
            );
        }
    }
}

#[test]
fn lays_each_item_of_a_translucent_paint_in_a_layer_of_its_opacity_and_an_opaque_one_s_as_they_are()
{
    let half = Opacity::clamped(50_000);
    let square = Item::Rect(f_office_paint::Rect {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_units(Length::UNITS_PER_POINT),
        height: Length::from_units(Length::UNITS_PER_POINT),
        color: RED,
    });
    let laid = SolidPaint {
        color: RED,
        opacity: half,
    };
    // A group of the page's items, clipped by nothing, at the paint's opacity, for each item:
    // each item is one paint, whose parts that overlap another item do not join it.
    let layer = |item: Item| {
        Item::Group(Group {
            items: vec![item],
            clip: None,
            places: GroupPlaces::Page,
            opacity: half,
        })
    };
    let two = vec![square.clone(), square.clone()];
    assert_eq!(
        laid.layered(two.clone()),
        vec![layer(square.clone()), layer(square.clone())]
    );
    assert_eq!(laid.layered_item(square.clone()), layer(square.clone()));
    assert_eq!(laid.layered(Vec::new()), Vec::<Item>::new());
    let opaque = SolidPaint::opaque(RED);
    assert_eq!(opaque.layered(two.clone()), two);
    assert_eq!(opaque.layered_item(square.clone()), square);
}
