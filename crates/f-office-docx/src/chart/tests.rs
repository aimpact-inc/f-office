use super::{
    ChartGroup, Decimal, LayoutBox, LegendBox, LineDash, LineForm, LineLook, Marker, MarkerSymbol,
    Part, PieLabelPlace, PlotRule, SeriesFill, SeriesLabels, StyleWidth, reference, style_color,
};
use crate::ns::{A, C, R, STRICT_ALIASES};
use crate::quirks::{ChartAutomaticTitle, ChartPlotArea};
use crate::reader::PartReader;
use crate::testing::Replaced as _;
use crate::warnings::ChartReason;
use f_office_drawingml::shape::CompoundLine;
use f_office_xml::{Document, Limits};

/// The part that the base target, whose quirk is `ChartPlotArea::DefaultChart`, draws of a
/// chart, or why it does not draw it.
fn read(reader: &mut PartReader, space: f_office_xml::NodeId) -> Result<Part, ChartReason> {
    read_on(ChartPlotArea::DefaultChart, reader, space)
}

/// The part that a target whose quirk is `area` draws of a chart, or why it does not draw it.
fn read_on(
    area: ChartPlotArea,
    reader: &mut PartReader,
    space: f_office_xml::NodeId,
) -> Result<Part, ChartReason> {
    super::read(
        reader,
        space,
        crate::reader::settings::PlotRules::with_area(area),
    )
}

fn parse(xml: &str) -> Document {
    Document::parse_with_aliases(xml.as_bytes(), &Limits::default(), STRICT_ALIASES).unwrap()
}

fn decimal(text: &str) -> (i64, i32) {
    let d = Decimal::parse(text).unwrap();
    (d.digits, d.exponent)
}

#[test]
fn reads_the_numbers_of_a_cache() {
    assert_eq!(decimal("4.3"), (43, -1));
    assert_eq!(decimal("5"), (5, 0));
    assert_eq!(decimal("40000"), (4, 4));
    assert_eq!(decimal("-0.25"), (-25, -2));
    assert_eq!(decimal("1.5E-3"), (15, -4));
    assert_eq!(decimal("0"), (0, 0));
}

#[test]
fn reads_no_number_beyond_the_exponent_limit() {
    // The largest double and the smallest one above zero, each with its 17 digits.
    assert_eq!(
        decimal("1.7976931348623157E308"),
        (17_976_931_348_623_157, 292)
    );
    assert_eq!(
        decimal("4.9406564584124654E-324"),
        (49_406_564_584_124_654, -340)
    );
    assert_eq!(decimal("1E350"), (1, 350));
    assert!(Decimal::parse("1E351").is_none());
    assert!(Decimal::parse("1E-351").is_none());
    assert!(Decimal::parse("1E2000000000").is_none());
}

#[test]
fn compares_numbers_and_leaves_out_text() {
    assert!(Decimal::parse("x").is_none());
    assert!(Decimal::parse(".").is_none());
    assert!(Decimal::parse("4.3") > Decimal::parse("4.25"));
    assert!(Decimal::parse("40000") > Decimal::parse("9999.5"));
}

#[test]
fn reads_the_chart_of_a_drawing() {
    let doc = parse(&format!(
        r#"<a:graphicData xmlns:a="{A}" xmlns:c="{C}" xmlns:r="{R}"><c:chart r:id="rId8"/></a:graphicData>"#
    ));
    let chart = reference(&doc, doc.root().unwrap()).unwrap();
    assert_eq!(chart.id, "rId8");
    assert!(chart.columns.is_none());
}

/// A chart part in the Strict namespaces with `body` in its `c:chart`.
fn part(body: &str) -> String {
    format!(
        r#"<c:chartSpace xmlns:c="http://purl.oclc.org/ooxml/drawingml/chart" xmlns:a="http://purl.oclc.org/ooxml/drawingml/main"><c:chart>{body}</c:chart><c:spPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill></c:spPr></c:chartSpace>"#
    )
}

fn text(size: u32) -> String {
    format!(
        r#"<c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="{size}"><a:latin typeface="+mn-lt"/></a:defRPr></a:pPr></a:p></c:txPr>"#
    )
}

fn series(fill: &str, values: &[&str]) -> String {
    let points = values
        .iter()
        .enumerate()
        .map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#))
        .collect::<Vec<_>>()
        .concat();
    format!(
        r#"<c:ser><c:spPr><a:solidFill><a:schemeClr val="{fill}"/></a:solidFill></c:spPr><c:val><c:numRef><c:numCache><c:ptCount val="{}"/>{points}</c:numCache></c:numRef></c:val></c:ser>"#,
        values.len()
    )
}

fn default_chart(legend: &str, title: &str) -> String {
    let axes = format!(
        r#"<c:catAx><c:delete val="0"/>{LINE}{}</c:catAx><c:valAx><c:delete val="0"/><c:majorGridlines>{LINE}</c:majorGridlines>{}</c:valAx>"#,
        text(900),
        text(900)
    );
    part(&format!(
        r#"{title}<c:autoTitleDeleted val="0"/><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{}{}<c:gapWidth val="219"/><c:overlap val="-27"/></c:barChart>{axes}</c:plotArea><c:legend><c:legendPos val="{legend}"/>{}</c:legend>"#,
        series("accent1", &["4.3", "2.5"]),
        series("accent2", &["2.4", "4.4"]),
        text(900)
    ))
}

/// A line of 0.75 pt in light gray, as Word's default chart gives its gridlines and axis.
const LINE: &str = r#"<c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="D9D9D9"/></a:solidFill></a:ln></c:spPr>"#;

/// The fill of the first series of [`default_chart`], which names that series, before its
/// values.
const FIRST_FILL: &str =
    r#"<c:spPr><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></c:spPr>"#;

/// The start of the category axis of [`default_chart`], its first axis.
const CATEGORY_AXIS: &str = r#"<c:catAx><c:delete val="0"/>"#;

const TITLE: &str = r#"<c:title><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1400"/></a:pPr></a:p></c:txPr></c:title>"#;

/// [`default_chart`] as Word's line chart without markers: a standard group whose series each
/// draw a line of 2.25 pt with round caps and round joins.
fn line_chart() -> String {
    let line = |color: &str| {
        format!(
            r#"<c:spPr><a:ln w="28575" cap="rnd"><a:solidFill><a:schemeClr val="{color}"/></a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:symbol val="none"/></c:marker>"#
        )
    };
    let chart = default_chart("b", TITLE);
    // Without its legend: F-Office draws no line chart with a legend yet.
    let without_legend = match (chart.find("<c:legend>"), chart.find("</c:legend>")) {
        (Some(start), Some(end)) => format!("{}{}", &chart[..start], &chart[end + 11..]),
        _ => chart,
    };
    without_legend
        .replaced_all(
            r#"<c:barDir val="col"/><c:grouping val="clustered"/>"#,
            r#"<c:grouping val="standard"/>"#,
        )
        .replaced_all(r#"<c:gapWidth val="219"/><c:overlap val="-27"/>"#, "")
        .replaced_all("c:barChart>", "c:lineChart>")
        .replaced_all(FIRST_FILL, &line("accent1"))
        .replaced_all(
            r#"<c:spPr><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></c:spPr>"#,
            &line("accent2"),
        )
}

#[test]
fn reads_a_line_chart_with_its_lines_width_and_the_colors_of_its_lines() {
    let doc = parse(&line_chart());
    let found = read_on(
        ChartPlotArea::FontLines,
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
    )
    .unwrap();
    let columns = found.columns;
    let plain = LineLook {
        width: Some(StyleWidth::Set(
            f_office_units::Length::from_emus(28_575).unwrap(),
        )),
        marker: None,
        form: LineForm::Straight,
        dash: None,
        compound: CompoundLine::Single,
    };
    assert_eq!(
        columns.group,
        ChartGroup::Lines {
            looks: vec![plain.clone(), plain],
            stacking: super::BarStacking::Clustered,
            extras: None,
            secondary: None,
        }
    );
    assert_eq!(columns.series.len(), 2);
    assert_eq!(columns.categories, 2);
}

/// The look of each series of a line chart read with the plot area rule `FontLines`, or why it
/// is left out.
fn line_looks(xml: &str) -> Result<Vec<LineLook>, ChartReason> {
    let doc = parse(xml);
    let found = read_on(
        ChartPlotArea::FontLines,
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
    )?;
    match found.columns.group {
        ChartGroup::Lines { looks, .. } => Ok(looks),
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Areas { .. }
        | ChartGroup::Scatter { .. }
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Combo { .. } => Err(ChartReason::OtherGroup),
    }
}

#[test]
fn reads_the_markers_that_a_series_sets() {
    let with_circles = line_chart().replaced_all(
        r#"<c:symbol val="none"/>"#,
        r#"<c:symbol val="circle"/><c:size val="5"/><c:spPr><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></a:ln><a:effectLst/></c:spPr>"#,
    );
    let looks = line_looks(&with_circles).unwrap();
    let marker = looks[0].marker.clone().unwrap();
    assert_eq!(marker.symbol, MarkerSymbol::Circle);
    assert_eq!(marker.size, f_office_units::Length::from_points(5));
    let outline = marker.outline.unwrap();
    assert!(marker.fill.is_some() && outline.color.is_some());
    assert_eq!(
        outline.width,
        StyleWidth::Set(f_office_units::Length::from_emus(9_525).unwrap())
    );
    // A marker from the chart's style on a series that sets its own line is not supported.
    let styled_marker =
        line_chart().replaced_all(r#"<c:marker><c:symbol val="none"/></c:marker>"#, "");
    let styled_marker =
        styled_marker.replaced_all("</c:lineChart>", r#"<c:marker val="1"/></c:lineChart>"#);
    assert_eq!(line_looks(&styled_marker), Err(ChartReason::LineMarkers));
}

#[test]
fn gives_the_series_without_properties_the_look_and_the_colors_of_the_style() {
    // Both series without `c:spPr` or `c:marker`, in a group that shows markers.
    let styled = line_chart()
        .replaced_all(
            r#"<c:spPr><a:ln w="28575" cap="rnd"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:symbol val="none"/></c:marker>"#,
            "",
        )
        .replaced_all(
            r#"<c:spPr><a:ln w="28575" cap="rnd"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:symbol val="none"/></c:marker>"#,
            "",
        )
        .replaced_all("</c:lineChart>", r#"<c:marker val="1"/></c:lineChart>"#);
    let looks = line_looks(&styled).unwrap();
    let symbols: Vec<_> = looks
        .iter()
        .map(|look| look.marker.as_ref().map(|m: &Marker| m.symbol))
        .collect();
    assert_eq!(
        symbols,
        [Some(MarkerSymbol::Diamond), Some(MarkerSymbol::Square)]
    );
    assert!(
        looks
            .iter()
            .all(|look| look.width == Some(StyleWidth::Automatic))
    );
    // Style 2, alone or as the alternate content of the Office 2010 extension names it, has
    // the look of a chart that names no style; another style has a look that F-Office has not
    // measured.
    let styled_in = |style: &str| styled.replacen("<c:chart>", &format!("{style}<c:chart>"), 1);
    let alternate = |choice: u32, fallback: u32| {
        format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="c14" xmlns:c14="http://schemas.microsoft.com/office/drawing/2007/8/2/chart"><c14:style val="{choice}"/></mc:Choice><mc:Fallback><c:style val="{fallback}"/></mc:Fallback></mc:AlternateContent>"#
        )
    };
    for style in [alternate(102, 2), r#"<c:style val="2"/>"#.to_owned()] {
        assert_eq!(line_looks(&styled_in(&style)), Ok(looks.clone()), "{style}");
    }
    for style in [
        alternate(101, 1),
        alternate(102, 18),
        r#"<c:style val="18"/>"#.to_owned(),
    ] {
        assert_eq!(
            line_looks(&styled_in(&style)),
            Err(ChartReason::ChartStyle),
            "{style}"
        );
    }
}

#[test]
fn shades_the_style_colors_of_six_series_and_gives_none_past_six() {
    use f_office_drawingml::color::SchemeColors;
    use f_office_paint::Rgb;
    let scheme = parse(
        r#"<a:clrScheme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4><a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6></a:clrScheme>"#,
    );
    let colors = SchemeColors::read(
        &scheme,
        scheme.root().unwrap(),
        &mut f_office_warnings::Warnings::new(),
    );
    let rgb = |index, count| {
        style_color(index, count)
            .and_then(|color| color.resolve(&colors))
            .map(|(rgb, _)| rgb)
    };
    let hex = |v: &str| {
        let channel = |at: usize| u8::from_str_radix(&v[at..at + 2], 16).unwrap();
        Rgb {
            r: channel(0),
            g: channel(2),
            b: channel(4),
        }
    };
    assert_eq!(rgb(0, 5), Some(hex("4472C4")));
    // The six darker accents that Word gives a group of six series of the chart's style, and the
    // lighter second cycle at seven series.
    for (index, want) in ["3B64AD", "D26E2A", "929292", "E2AA00", "5089BC", "62993E"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(rgb(index, 6), Some(hex(want)), "{index}");
    }
    assert_eq!(rgb(6, 7), Some(hex("8FA2D4")));
}

#[test]
fn leaves_out_the_line_charts_that_it_has_not_measured() {
    let reason = |xml: String| {
        let doc = parse(&xml);
        read_on(
            ChartPlotArea::FontLines,
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
        )
        .err()
    };
    let lines = line_chart();
    assert_eq!(reason(lines.clone()), None);
    for (from, to, why) in [
        (
            r#"<c:symbol val="none"/>"#,
            r#"<c:symbol val="circle"/>"#,
            ChartReason::LineMarkers,
        ),
        (
            r#"<c:symbol val="none"/>"#,
            r#"<c:symbol val="dash"/>"#,
            ChartReason::LineMarkers,
        ),
        (
            r#"val="standard""#,
            r#"val="stacked""#,
            ChartReason::StackedLines,
        ),
        (r#" cap="rnd""#, "", ChartReason::LineLook),
        (r#"w="28575""#, "", ChartReason::LineLook),
        (
            "</c:lineChart>",
            "<c:dropLines/></c:lineChart>",
            ChartReason::LineExtras,
        ),
        (
            "</c:marker>",
            r#"</c:marker><c:smooth val="1"/>"#,
            ChartReason::SmoothLines,
        ),
    ] {
        assert_eq!(reason(lines.replaced_all(from, to)), Some(why), "{from}");
    }
    let legend = format!(
        r#"</c:plotArea><c:legend><c:legendPos val="b"/>{}</c:legend>"#,
        text(900)
    );
    assert_eq!(reason(lines.replaced_all("</c:plotArea>", &legend)), None);
}

#[test]
fn reads_a_clustered_column_chart() {
    let doc = parse(&default_chart("b", TITLE));
    let found = read(&mut PartReader::new(&doc), doc.root().unwrap()).unwrap();
    let columns = found.columns;
    assert_eq!(columns.series.len(), 2);
    assert_eq!(columns.categories, 2);
    assert_eq!(
        columns.group,
        ChartGroup::Columns {
            gap: 219,
            overlap: -27,
            stacking: super::BarStacking::Clustered,
        }
    );
    assert_eq!(
        columns.title.as_ref().map(|t| (t.lines, t.size)),
        Some((1, 28))
    );
    assert_eq!(columns.label_size, 18);
    assert_eq!(
        columns.series[1].values[1],
        Some(Decimal::parse("4.4").unwrap())
    );
}

#[test]
fn reads_the_font_and_the_fill_of_a_legend() {
    use crate::props::FontRef;
    use f_office_drawingml::color::DrawColor;
    use f_office_paint::Rgb;
    let read_legend = |xml: &str| {
        let doc = parse(xml);
        let columns = read(&mut PartReader::new(&doc), doc.root().unwrap())
            .unwrap()
            .columns;
        (columns.legend_font, columns.legend_fill)
    };
    // The legend of the default chart names the theme's body font and no fill.
    let default = default_chart("b", TITLE);
    assert_eq!(read_legend(&default), (FontRef::MinorLatin, None));
    // A legend's own font and solid fill.
    let own = default.replaced(
        r#"<c:legendPos val="b"/><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="900"><a:latin typeface="+mn-lt"/>"#,
        r#"<c:legendPos val="b"/><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="900"><a:solidFill><a:srgbClr val="595959"/></a:solidFill><a:latin typeface="Corbel"/>"#,
    );
    let gray = Rgb {
        r: 0x59,
        g: 0x59,
        b: 0x59,
    };
    assert_eq!(
        read_legend(&own),
        (
            FontRef::Name("Corbel".to_owned()),
            Some(DrawColor::rgb(gray))
        )
    );
}

#[test]
fn reads_whether_a_legend_is_bold_italic_or_has_entries_of_its_own() {
    use crate::chart::LegendText;
    let read_text = |xml: &str| {
        let doc = parse(xml);
        read(&mut PartReader::new(&doc), doc.root().unwrap())
            .unwrap()
            .columns
            .legend_text
    };
    let default = default_chart("b", TITLE);
    assert_eq!(read_text(&default), LegendText::default());
    let props = r#"<c:legendPos val="b"/><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="900">"#;
    let bold = default.replaced(
        props,
        r#"<c:legendPos val="b"/><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="900" b="1" i="true">"#,
    );
    assert_eq!(
        read_text(&bold),
        LegendText {
            bold: true,
            italic: true,
            entries: Vec::new(),
            unsupported_entries: false,
        }
    );
    let entries = default.replaced(
        r#"<c:legendPos val="b"/>"#,
        r#"<c:legendPos val="b"/><c:legendEntry><c:idx val="0"/><c:delete val="1"/></c:legendEntry>"#,
    );
    let parsed = read_text(&entries);
    assert!(!parsed.unsupported_entries);
    assert_eq!(
        parsed.entries,
        vec![super::LegendEntry {
            index: 0,
            deleted: true,
            style: None,
        }]
    );
    let unknown_child = default.replaced(
        r#"<c:legendPos val="b"/>"#,
        r#"<c:legendPos val="b"/><c:legendEntry><c:idx val="0"/><c:bogus/></c:legendEntry>"#,
    );
    assert!(read_text(&unknown_child).unsupported_entries);
}

#[test]
fn reads_legend_entry_txpr_and_delete_overrides() {
    let default = default_chart("b", TITLE);
    let styled = default.replaced(
        r#"<c:legendPos val="b"/>"#,
        concat!(
            r#"<c:legendPos val="b"/>"#,
            r#"<c:legendEntry><c:idx val="1"/><c:delete val="0"/></c:legendEntry>"#,
            r#"<c:legendEntry><c:idx val="0"/><c:txPr><a:bodyPr/><a:lstStyle/>"#,
            r#"<a:p><a:pPr><a:defRPr sz="1200" b="1" i="0"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill>"#,
            r#"<a:latin typeface="Arial"/></a:defRPr></a:pPr><a:endParaRPr/></a:p></c:txPr></c:legendEntry>"#,
        ),
    );
    let doc = parse(&styled);
    let parsed_styled = read(&mut PartReader::new(&doc), doc.root().unwrap())
        .unwrap()
        .columns
        .legend_text;
    assert!(!parsed_styled.unsupported_entries);
    assert_eq!(
        parsed_styled.entries,
        vec![
            super::LegendEntry {
                index: 1,
                deleted: false,
                style: None,
            },
            super::LegendEntry {
                index: 0,
                deleted: false,
                style: Some(super::LegendEntryStyle {
                    size: Some(24),
                    bold: Some(true),
                    italic: Some(false),
                    fill: Some(f_office_drawingml::color::DrawColor::rgb(
                        f_office_paint::Rgb { r: 192, g: 0, b: 0 }
                    )),
                    font: Some(crate::props::FontRef::of_typeface("Arial")),
                }),
            },
        ]
    );
}

#[test]
fn reads_the_lines_of_the_gridlines_and_the_axis() {
    let doc = parse(&default_chart("b", TITLE));
    let columns = read(&mut PartReader::new(&doc), doc.root().unwrap())
        .unwrap()
        .columns;
    let theme = f_office_drawingml::theme::ShapeTheme::default();
    let gray = f_office_paint::Rgb {
        r: 0xD9,
        g: 0xD9,
        b: 0xD9,
    };
    let line = |look: &f_office_drawingml::shape::ShapeLook| {
        look.line(&theme)
            .map(|(rgb, _, width)| (rgb, width.units()))
    };
    let three_quarters = f_office_units::Length::UNITS_PER_POINT * 3 / 4;
    assert_eq!(
        columns.gridlines.as_ref().and_then(line),
        Some((gray, three_quarters))
    );
    assert_eq!(line(&columns.axis), Some((gray, three_quarters)));
}

/// [`default_chart`] as a chart of style 2 writes it without properties: no fill for its
/// series, no line for its gridlines and its axes and no properties for its chart area, with
/// points of one color and tick marks outside both axes.
fn bare_chart() -> String {
    default_chart("b", TITLE)
        .replaced_all(LINE, "")
        .replaced(FIRST_FILL, "")
        .replaced(
            r#"<c:spPr><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></c:spPr>"#,
            "",
        )
        .replaced(
            r#"<c:spPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill></c:spPr>"#,
            "",
        )
        .replaced(
            r#"<c:grouping val="clustered"/>"#,
            r#"<c:grouping val="clustered"/><c:varyColors val="0"/>"#,
        )
        .replaced_all(
            r#"<c:delete val="0"/>"#,
            r#"<c:delete val="0"/><c:majorTickMark val="out"/>"#,
        )
}

#[test]
fn fills_a_bar_series_with_its_gradient_and_leaves_out_one_that_f_office_does_not_paint() {
    let stops = |count: usize| {
        (0..count)
            .map(|at| {
                let place = at * 100_000 / count.saturating_sub(1).max(1);
                format!(r#"<a:gs pos="{place}"><a:schemeClr val="accent1"/></a:gs>"#)
            })
            .collect::<Vec<_>>()
            .concat()
    };
    let gradient = |count| {
        format!(
            r#"<c:spPr><a:gradFill rotWithShape="1"><a:gsLst>{}</a:gsLst><a:lin ang="16200000" scaled="0"/></a:gradFill></c:spPr>"#,
            stops(count)
        )
    };
    let read = |fill: &str| {
        let doc = parse(&default_chart("b", TITLE).replaced(FIRST_FILL, fill));
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
    };
    let part = read(&gradient(3)).unwrap();
    assert!(matches!(
        part.columns.series[0].fill,
        SeriesFill::Gradient(_)
    ));
    assert!(matches!(part.columns.series[1].fill, SeriesFill::Color(_)));
    // Two stops, which Word paints along a curve of its own, and one, which it does not.
    assert!(matches!(
        read(&gradient(2)).unwrap().columns.series[0].fill,
        SeriesFill::Gradient(_)
    ));
    assert_eq!(read(&gradient(1)).err(), Some(ChartReason::SeriesFill));
}

#[test]
fn draws_the_elements_without_properties_in_the_style_look_where_the_target_does() {
    use crate::quirks::ChartStyleLook;
    use crate::reader::settings::PlotRules;
    use f_office_drawingml::color::{DrawColor, SchemeSlot};
    use f_office_drawingml::theme::ShapeTheme;
    let doc = parse(&bare_chart());
    let rules = |look| PlotRules::with_area(ChartPlotArea::FontLines).with_style_look(look);
    let read = |look| super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules(look));
    assert_eq!(
        read(ChartStyleLook::Unknown).err(),
        Some(ChartReason::SeriesFill)
    );
    let part = read(ChartStyleLook::StyleTwo).unwrap();
    let columns = &part.columns;
    let fills: Vec<_> = columns.series.iter().map(|s| s.fill.clone()).collect();
    assert_eq!(
        fills,
        [SchemeSlot::Accent1, SchemeSlot::Accent2]
            .map(|slot| SeriesFill::Color(DrawColor::scheme(slot)))
    );
    assert!(columns.ticks.category && columns.ticks.value);
    let theme_xml = format!(
        r#"<a:theme xmlns:a="{A}"><a:themeElements><a:clrScheme><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1></a:clrScheme><a:fmtScheme><a:lnStyleLst><a:ln w="12700"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    );
    let theme_doc = parse(&theme_xml);
    let theme = ShapeTheme::read(
        &theme_doc,
        theme_doc.root().unwrap(),
        &mut f_office_warnings::Warnings::new(),
    );
    let gray = f_office_paint::Rgb {
        r: 0x89,
        g: 0x89,
        b: 0x89,
    };
    let line = |look: &f_office_drawingml::shape::ShapeLook| {
        look.line(&theme)
            .map(|(rgb, _, width)| (rgb, width.units()))
    };
    let one_point = f_office_units::Length::UNITS_PER_POINT;
    for look in [
        columns.gridlines.as_ref().unwrap(),
        &columns.axis,
        &columns.value_axis,
        &part.area,
    ] {
        assert_eq!(line(look), Some((gray, one_point)));
    }
    let white = f_office_paint::Rgb {
        r: 0xFF,
        g: 0xFF,
        b: 0xFF,
    };
    let mut area = part.area.clone();
    area.geometry = f_office_drawingml::shape::Geometry::Rect;
    assert_eq!(area.fill(&theme).map(|(rgb, _)| rgb), Some(white));
}

#[test]
fn leaves_out_a_chart_with_a_data_table_after_its_other_reasons() {
    let table = r#"<c:dTable><c:showHorzBorder val="1"/><c:showVertBorder val="1"/><c:showOutline val="1"/><c:showKeys val="1"/></c:dTable></c:plotArea>"#;
    let reason = |xml: String| {
        let doc = parse(&xml);
        read(&mut PartReader::new(&doc), doc.root().unwrap()).err()
    };
    let tabled = default_chart("b", TITLE).replaced("</c:plotArea>", table);
    assert_eq!(reason(default_chart("b", TITLE)), None);
    assert_eq!(reason(tabled.clone()), Some(ChartReason::DataTable));
    let horizontal = tabled.replaced(r#"<c:barDir val="col"/>"#, r#"<c:barDir val="bar"/>"#);
    assert_eq!(reason(horizontal), Some(ChartReason::HorizontalBars));
}

/// A title of its own whose rich text has `paragraphs`, each with one run that writes `run`
/// in its run properties and `default` in its paragraph's default run properties, after
/// `before` in the title.
fn rich_title(before: &str, default: &str, run: &str, paragraphs: &[&str]) -> String {
    use std::fmt::Write as _;
    let paragraphs = paragraphs.iter().fold(String::new(), |mut out, text| {
        let _ = write!(
            out,
            r#"<a:p><a:pPr><a:defRPr{default}/></a:pPr><a:r><a:rPr lang="en-US"{run}/><a:t>{text}</a:t></a:r></a:p>"#
        );
        out
    });
    format!("<c:title>{before}<c:tx><c:rich><a:bodyPr/>{paragraphs}</c:rich></c:tx></c:title>")
}

/// The title of the default chart with the title `xml`, read where the target's quirk
/// `ChartTitleText` is `drawn`.
fn read_title(
    xml: &str,
    drawn: crate::quirks::ChartTitleText,
) -> Result<Option<super::Title>, ChartReason> {
    let doc = parse(&default_chart("b", xml));
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_title_text(drawn);
    super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).map(|p| p.columns.title)
}

/// The text of a title with `lines` in the minor font, regular or `bold`.
fn shown(lines: &[&str], bold: bool) -> super::TitleText {
    super::TitleText {
        lines: lines.iter().map(|&line| line.to_owned()).collect(),
        font: crate::props::FontRef::MinorLatin,
        complex: super::ComplexText::default(),
        bold,
        italic: false,
        fill: None,
        kern: crate::params::CHART_TITLE_KERN,
        styled_lines: None,
        box_look: None,
    }
}

/// The text of a title of rich text that [`rich_title`] writes, with `lines` in the minor font,
/// regular or `bold`, and the language of its runs.
fn shown_rich(lines: &[&str], bold: bool) -> super::TitleText {
    super::TitleText {
        complex: super::ComplexText {
            font: None,
            lang: Some("en-US".to_owned()),
        },
        ..shown(lines, bold)
    }
}

#[test]
fn reads_the_kern_of_a_title_from_its_places() {
    use crate::params::CHART_TITLE_KERN;
    use crate::quirks::ChartTitleText;
    let kern = |xml: &str| {
        read_title(xml, ChartTitleText::Drawn)
            .ok()
            .flatten()
            .and_then(|title| title.text)
            .map(|text| text.kern)
    };
    // The run's `kern` comes before the paragraph's default, in whole half points rounded up.
    let run = rich_title("", r#" kern="1200""#, r#" kern="1250""#, &["A"]);
    assert_eq!(kern(&run), Some(25));
    let rounded = rich_title("", r#" kern="1140""#, "", &["A"]);
    assert_eq!(kern(&rounded), Some(23));
    // 0 kerns no size.
    let zero = rich_title("", r#" kern="0""#, "", &["A"]);
    assert_eq!(kern(&zero), Some(0));
    // A title that writes none is kerned from 12 pt.
    let none = rich_title("", "", "", &["A"]);
    assert_eq!(kern(&none), Some(CHART_TITLE_KERN));
}

#[test]
fn reads_the_text_of_a_title_where_the_target_draws_it() {
    use super::Title;
    use crate::quirks::ChartTitleText;
    let title = read_title;
    // A size only in the paragraph's default: not known before, drawn with the rule.
    let default = rich_title("", r#" sz="2000" b="0""#, "", &["A", "B c"]);
    assert_eq!(
        title(&default, ChartTitleText::Unknown),
        Err(ChartReason::UnknownTitle)
    );
    assert_eq!(
        title(&default, ChartTitleText::Drawn),
        Ok(Some(Title {
            lines: 2,
            size: 40,
            exact_size: None,
            font: crate::props::FontRef::MinorLatin,
            text: Some(shown_rich(&["A", "B c"], false)),
            corner: None,
            overlay: false,
        }))
    );
    // A run's size and bold come before the default's; the earlier reading keeps no text.
    let run = rich_title("", r#" sz="2000" b="0""#, r#" sz="1400" b="1""#, &["A"]);
    assert_eq!(
        title(&run, ChartTitleText::Unknown).map(|t| t.map(|t| (t.size, t.text))),
        Ok(Some((28, None)))
    );
    assert_eq!(
        title(&run, ChartTitleText::Drawn).map(|t| t.and_then(|t| t.text)),
        Ok(Some(shown_rich(&["A"], true)))
    );
    // No size and no bold anywhere: bold, at the chart text's size.
    let plain = rich_title("", "", "", &["A"]);
    assert_eq!(
        title(&plain, ChartTitleText::Drawn).map(|t| t.map(|t| (t.size, t.text))),
        Ok(Some((20, Some(shown_rich(&["A"], true)))))
    );
    // The cached text of a reference, with the title's own text properties.
    let reference = r#"<c:title><c:tx><c:strRef><c:f>Sheet1!$F$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>R</c:v></c:pt></c:strCache></c:strRef></c:tx><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1400" b="0"/></a:pPr></a:p></c:txPr></c:title>"#;
    assert_eq!(
        title(reference, ChartTitleText::Drawn).map(|t| t.and_then(|t| t.text)),
        Ok(Some(shown(&["R"], false)))
    );
}

#[test]
fn shows_the_placeholder_in_a_title_without_text_where_the_target_knows_it() {
    use crate::quirks::{ChartTitlePlaceholder, ChartTitleText};
    let text = |xml: &str, placeholder| {
        let doc = parse(xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_title_text(ChartTitleText::Drawn)
            .with_title_placeholder(placeholder);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .map(|p| p.columns.title.and_then(|t| t.text))
    };
    let two = default_chart("b", TITLE);
    assert_eq!(text(&two, ChartTitlePlaceholder::Unknown), Ok(None));
    assert_eq!(
        text(&two, ChartTitlePlaceholder::English),
        Ok(Some(shown(&["Chart Title"], true)))
    );
    // One series: its cached name, no text when its name caches none, and the placeholder
    // without a name.
    let one = two.replaced(&series("accent2", &["2.4", "4.4"]), "");
    let named = one.replaced(
        FIRST_FILL,
        &format!("<c:tx><c:v>N</c:v></c:tx>{FIRST_FILL}"),
    );
    assert_eq!(
        text(&named, ChartTitlePlaceholder::English),
        Ok(Some(shown(&["N"], true)))
    );
    assert_eq!(
        text(&one, ChartTitlePlaceholder::English),
        Ok(Some(shown(&["Chart Title"], true)))
    );
    let uncached = one.replaced(
        FIRST_FILL,
        &format!("<c:tx><c:strRef><c:f>S!$A$1</c:f><c:strCache><c:ptCount val=\"1\"/></c:strCache></c:strRef></c:tx>{FIRST_FILL}"),
    );
    assert_eq!(text(&uncached, ChartTitlePlaceholder::English), Ok(None));
}

#[test]
fn takes_18_pt_for_a_title_without_a_size_only_under_c14_style() {
    use crate::quirks::ChartTitleText;
    let plain = rich_title("", "", "", &["A"]);
    let styled = |style: &str| {
        let doc =
            parse(&default_chart("b", &plain).replace("<c:chart>", &format!("{style}<c:chart>")));
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_title_text(ChartTitleText::Drawn);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .map(|p| p.columns.title.map(|t| t.size))
    };
    assert_eq!(styled(r#"<c:style val="2"/>"#), Ok(Some(20)));
    assert_eq!(
        styled(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="c14" xmlns:c14="http://schemas.microsoft.com/office/drawing/2007/8/2/chart"><c14:style val="130"/></mc:Choice><mc:Fallback><c:style val="30"/></mc:Fallback></mc:AlternateContent>"#
        ),
        Ok(Some(36))
    );
}

#[test]
fn reads_the_corner_of_a_titles_manual_layout_in_the_edge_mode() {
    use crate::quirks::ChartTitleText;
    let layout = |values: &str| {
        rich_title("", r#" sz="1400""#, "", &["A"]).replaced(
            "</c:title>",
            &format!(
                r#"<c:layout><c:manualLayout><c:xMode val="edge"/><c:yMode val="edge"/>{values}</c:manualLayout></c:layout></c:title>"#
            ),
        )
    };
    let corner = super::LayoutCorner {
        x: super::Decimal {
            digits: 25,
            exponent: -2,
        },
        y: super::Decimal {
            digits: 5,
            exponent: -2,
        },
    };
    let read = |xml: &str| {
        read_title(xml, ChartTitleText::Drawn).map(|t| t.map(|t| (t.corner, t.text.is_some())))
    };
    assert_eq!(
        read(&layout(r#"<c:x val="0.25"/><c:y val="0.05"/>"#)),
        Ok(Some((Some(corner), true)))
    );
    // A layout that also sets a size, or lacks a corner, keeps the room and draws no text.
    for values in [
        r#"<c:x val="0.25"/><c:y val="0.05"/><c:w val="0.5"/><c:h val="0.1"/>"#,
        r#"<c:x val="0.25"/>"#,
    ] {
        assert_eq!(read(&layout(values)), Ok(Some((None, false))), "{values}");
    }
}

#[test]
fn keeps_no_text_of_a_title_that_it_does_not_draw() {
    use crate::quirks::ChartTitleText;
    let title = read_title;
    // A manual layout in the factor mode and a field keep their room and draw no text.
    let manual = rich_title("", r#" sz="1400""#, "", &["A"]).replaced(
        "<c:tx>",
        r#"<c:layout><c:manualLayout><c:x val="0.1"/><c:y val="0"/></c:manualLayout></c:layout><c:tx>"#,
    );
    let field = rich_title("", r#" sz="1400""#, "", &["A"]).replaced(
        "</a:r>",
        r#"</a:r><a:fld id="{1}" type="slidenum"><a:t>1</a:t></a:fld>"#,
    );
    for xml in [manual, field] {
        assert_eq!(
            title(&xml, ChartTitleText::Drawn).map(|t| t.map(|t| (t.size, t.text))),
            Ok(Some((28, None))),
            "{xml}"
        );
    }
    // `<a:br/>` splits a rich paragraph into separate title lines (including trailing/empty lines).
    let broken = rich_title("", r#" sz="1400""#, "", &["First "]).replaced(
        "</a:r>",
        r#"</a:r><a:br/><a:br/><a:r><a:rPr sz="1400"/><a:t>Third</a:t></a:r><a:br/>"#,
    );
    let parsed_br = title(&broken, ChartTitleText::Drawn).unwrap().unwrap();
    assert_eq!(parsed_br.lines, 4);
    assert_eq!(parsed_br.text.unwrap().lines, ["First ", "", "Third", ""]);
    // Runs of two sizes keep their styled per-run properties.
    let sizes = rich_title("", "", r#" sz="1400""#, &["A"]).replaced(
        "</a:r>",
        r#"</a:r><a:r><a:rPr sz="1600"/><a:t>B</a:t></a:r>"#,
    );
    let mixed = title(&sizes, ChartTitleText::Drawn)
        .unwrap()
        .unwrap()
        .text
        .unwrap();
    assert_eq!(mixed.lines, ["AB"]);
    let styled = mixed.styled_lines.unwrap();
    assert_eq!(styled.len(), 1);
    assert_eq!(
        styled[0]
            .runs
            .iter()
            .map(|r| (r.text.as_str(), r.size))
            .collect::<Vec<_>>(),
        [("A", 28), ("B", 32)]
    );
}

#[test]
fn scales_unsized_title_to_one_point_two_times_chart_space_size() {
    use crate::quirks::ChartTitleText;
    use crate::reader::settings::PlotRules;
    // A chart whose text writes a size `S`, and a title that writes none: `1.2 * S` under
    // `ChartTitleText::Drawn` (including fractional hundredths of a point like `sz="825"` -> 9.90 pt),
    // and `UnknownTitle` under `ChartTitleText::Unknown`.
    let plain = rich_title("", "", "", &["A"]);
    for (sz, expected_units) in [(1200, 1440 * 254), (825, 990 * 254), (800, 960 * 254)] {
        let xml = default_chart("b", &plain).replaced(
            "<c:spPr><a:solidFill><a:schemeClr val=\"bg1\"/>",
            &format!(
                "{}<c:spPr><a:solidFill><a:schemeClr val=\"bg1\"/>",
                text(sz)
            ),
        );
        let doc = parse(&xml);
        let drawn =
            PlotRules::with_area(ChartPlotArea::FontLines).with_title_text(ChartTitleText::Drawn);
        let got = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), drawn)
            .unwrap()
            .columns
            .title
            .unwrap();
        assert_eq!(got.size_length().units(), expected_units, "sz={sz}");
        let unknown = PlotRules::with_area(ChartPlotArea::FontLines);
        assert_eq!(
            super::read(&mut PartReader::new(&doc), doc.root().unwrap(), unknown).err(),
            Some(ChartReason::UnknownTitle),
            "sz={sz} under Unknown"
        );
    }
}

#[test]
fn warns_of_the_fills_of_a_chart_that_it_does_not_draw() {
    let kinds = |area: &str, line: &str| {
        let xml = default_chart("b", TITLE)
            .replaced(
                r#"<c:spPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill></c:spPr>"#,
                &format!("<c:spPr>{area}</c:spPr>"),
            )
            .replaced(
                &format!("{CATEGORY_AXIS}{LINE}"),
                &format!("{CATEGORY_AXIS}<c:spPr>{line}</c:spPr>"),
            );
        let doc = parse(&xml);
        let mut reader = PartReader::new(&doc);
        assert!(read(&mut reader, doc.root().unwrap()).is_ok());
        let mut kinds: Vec<(&str, u32)> = reader
            .drawing_warnings()
            .iter()
            .map(|(warning, count)| (warning.kind(), count))
            .collect();
        kinds.sort_unstable();
        kinds
    };
    let solid = r#"<a:solidFill><a:srgbClr val="D9D9D9"/></a:solidFill>"#;
    let gradient = r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="D9D9D9"/></a:gs></a:gsLst></a:gradFill>"#;
    let picture = "<a:blipFill><a:blip/></a:blipFill>";
    let ln = |fill: &str| format!(r#"<a:ln w="9525">{fill}</a:ln>"#);
    assert_eq!(kinds(solid, &ln(solid)), []);
    // The chart area draws no picture fill.
    assert_eq!(
        kinds(picture, &ln(solid)),
        [("drawingml-picture-fill-not-supported", 1)]
    );
    assert_eq!(
        kinds(gradient, &ln(solid)),
        [("drawingml-gradient-fill-not-supported", 1)]
    );
    // An axis draws only its line, so a fill of its properties is no feature that F-Office
    // leaves out; a gradient of its line is.
    assert_eq!(kinds(solid, &format!("{gradient}{}", ln(solid))), []);
    assert_eq!(
        kinds(solid, &ln(gradient)),
        [("drawingml-gradient-fill-not-supported", 1)]
    );
}

#[test]
fn leaves_out_the_charts_that_it_does_not_draw() {
    let reason = |xml: &str| {
        let doc = parse(xml);
        read(&mut PartReader::new(&doc), doc.root().unwrap()).err()
    };
    // Without a title of its own, a chart whose automatic title is not deleted has a title
    // that F-Office does not know, and one whose automatic title is deleted has none, which
    // the rule of DefaultChart does not draw.
    let untitled = default_chart("b", "");
    assert_eq!(reason(&untitled), Some(ChartReason::UnknownTitle));
    let deleted = untitled.replaced(
        r#"<c:autoTitleDeleted val="0"/>"#,
        r#"<c:autoTitleDeleted val="1"/>"#,
    );
    assert_eq!(reason(&deleted), Some(ChartReason::Untitled));
    assert_eq!(
        reason(&default_chart("t", TITLE)),
        Some(ChartReason::LegendNotAtBottom)
    );
    let negative = default_chart("b", TITLE).replaced_all("<c:v>2.5</c:v>", "<c:v>-2.5</c:v>");
    assert_eq!(reason(&negative), Some(ChartReason::NegativeValue));
    let rows = default_chart("b", TITLE).replaced_all(r#"barDir val="col""#, r#"barDir val="bar""#);
    assert_eq!(reason(&rows), Some(ChartReason::HorizontalBars));
}

#[test]
fn hides_the_automatic_title_where_the_target_shows_none() {
    let reason = |xml: &str, automatic: ChartAutomaticTitle| {
        let doc = parse(xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_automatic_title(automatic);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).err()
    };
    let mark = r#"<c:autoTitleDeleted val="0"/>"#;
    // Two series without names, with and without the mark, and one series without a name.
    let untitled = default_chart("b", "");
    let unmarked = untitled.replaced(mark, "");
    let one = untitled.replaced(&series("accent2", &["2.4", "4.4"]), "");
    for xml in [&untitled, &unmarked, &one] {
        assert_eq!(
            reason(xml, ChartAutomaticTitle::Unknown),
            Some(ChartReason::UnknownTitle)
        );
        assert_eq!(reason(xml, ChartAutomaticTitle::OnlySeriesName), None);
    }
    // One named series shows its name where the chart writes the mark, which F-Office does
    // not draw, and no title without the mark.
    let named = one.replaced(
        &format!("<c:ser>{FIRST_FILL}"),
        &format!(
            r#"<c:ser><c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>North</c:v></c:pt></c:strCache></c:strRef></c:tx>{FIRST_FILL}"#
        ),
    );
    assert_eq!(
        reason(&named, ChartAutomaticTitle::OnlySeriesName),
        Some(ChartReason::UnknownTitle)
    );
    assert_eq!(
        reason(
            &named.replaced(mark, ""),
            ChartAutomaticTitle::OnlySeriesName
        ),
        None
    );
    // A title of its own stays as it was.
    assert_eq!(
        reason(
            &default_chart("b", TITLE),
            ChartAutomaticTitle::OnlySeriesName
        ),
        None
    );
}

#[test]
fn reads_no_series_whose_count_is_above_its_points() {
    let count = |val: &str| {
        let xml = default_chart("b", TITLE).replaced(
            &format!(r#"{FIRST_FILL}<c:val><c:numRef><c:numCache><c:ptCount val="2"/>"#),
            &format!(r#"{FIRST_FILL}<c:val><c:numRef><c:numCache><c:ptCount val="{val}"/>"#),
        );
        let doc = parse(&xml);
        read(&mut PartReader::new(&doc), doc.root().unwrap()).is_ok()
    };
    assert!(count("2"));
    assert!(!count("3"));
    // The largest count of 64 bits is refused before a vector of that size is made.
    assert!(!count("18446744073709551615"));
}

#[test]
fn gives_a_chart_in_a_text_box_its_part() {
    use std::rc::Rc;

    use crate::body::{Block, Content, InlineDrawing, Paragraph, Run};
    use crate::floating::Floating;

    let doc = parse(&default_chart("b", TITLE));
    let found = read(&mut PartReader::new(&doc), doc.root().unwrap()).unwrap();
    let paragraph = |content| {
        Block::Paragraph(Paragraph {
            runs: vec![Run {
                content: vec![content],
                ..Run::default()
            }],
            ..Paragraph::empty()
        })
    };
    // An inline chart in the text box of a floating shape.
    let chart = Floating {
        chart: Some(super::Chart {
            id: "rId8".to_owned(),
            columns: None,
            shapes: Vec::new(),
        }),
        ..Floating::default()
    };
    let text_box = Floating {
        blocks: vec![paragraph(Content::Drawing(Rc::new(
            InlineDrawing::of_shape(chart),
        )))],
        ..Floating::default()
    };
    let mut blocks = vec![paragraph(Content::Floating(Box::new(text_box)))];
    super::attach_charts(&mut blocks, &mut |id, _| super::Found {
        part: (id == "rId8").then(|| found.clone()),
        shapes: Vec::new(),
    });
    let Block::Paragraph(outer) = &blocks[0] else {
        panic!("no paragraph");
    };
    let Content::Floating(text_box) = &outer.runs[0].content[0] else {
        panic!("no text box");
    };
    let Block::Paragraph(inner) = &text_box.blocks[0] else {
        panic!("no paragraph in the text box");
    };
    let Content::Drawing(drawing) = &inner.runs[0].content[0] else {
        panic!("no inline drawing");
    };
    let columns = drawing.shape.chart.as_ref().unwrap().columns.as_deref();
    assert_eq!(columns, Some(&found.columns));
}

/// A paragraph of an inline chart whose part the relationship `id` of its story's part names.
fn chart_paragraph(id: &str) -> String {
    let wp = crate::ns::WP;
    format!(
        r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="{wp}" xmlns:a="{A}" xmlns:c="{C}"><wp:extent cx="914400" cy="457200"/><a:graphic><a:graphicData><c:chart r:id="{id}"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}

/// The chart of the inline drawing of the first run of `block`, a paragraph.
fn chart_of(block: &crate::body::Block) -> &super::Chart {
    let crate::body::Block::Paragraph(paragraph) = block else {
        panic!("no paragraph");
    };
    let crate::body::Content::Drawing(drawing) = &paragraph.runs[0].content[0] else {
        panic!("no inline drawing");
    };
    drawing.shape.chart.as_ref().unwrap()
}

/// A package whose main document names the part `word/{target}` of the relationship type
/// `kind` by the ID `p1`; that part, with the root `w:{root}` around `content`, names a chart
/// part that F-Office draws by the relationship `c1`.
fn package_with_chart(
    kind: &str,
    target: &str,
    root: &str,
    content: &str,
) -> f_office_opc::Package {
    use crate::testing::{self, WordParts as _};

    let bytes = testing::docx("<w:sectPr/>")
        .word_part("p1", kind, target, root, content)
        .relationship(
            &format!("word/{target}"),
            "c1",
            "chart",
            "charts/chart1.xml",
        )
        .part("word/charts/chart1.xml", default_chart("b", TITLE))
        .plain_styles()
        .zip()
        .unwrap();
    f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap()
}

#[test]
fn gives_a_chart_in_a_header_its_part() {
    let package = package_with_chart("header", "h1.xml", "hdr", &chart_paragraph("c1"));
    let relationships = &package
        .relationships(&package.main_document().unwrap())
        .unwrap()
        .relationships;
    let (_, _, reader, _) =
        crate::quirks_and_device(&crate::Options::default().profile().unwrap()).unwrap();
    let (styles, theme) = (
        crate::styles::Styles::default(),
        crate::styles::Theme::default(),
    );
    let image_loader = crate::image_loader::PackageImageLoader::new(&package);
    let mut stories = crate::StoryParts::new(
        &package,
        &image_loader,
        relationships,
        (reader, &styles, &theme, crate::props::SmallFractions::Off),
        &crate::body::TEST_PARAGRAPH_IDS,
    );
    let refs = crate::body::References {
        default: Some("p1".to_owned()),
        ..crate::body::References::default()
    };
    let header = stories
        .stories(&refs, &mut crate::Warnings::new())
        .unwrap()
        .default
        .unwrap();
    assert!(chart_of(&header.blocks[0]).columns.is_some());
}

#[test]
fn gives_a_chart_in_a_footnote_its_part() {
    let footnote = format!(
        r#"<w:footnote w:id="1">{}</w:footnote>"#,
        chart_paragraph("c1")
    );
    let package = package_with_chart("footnotes", "footnotes.xml", "footnotes", &footnote);
    let (_, _, reader, _) =
        crate::quirks_and_device(&crate::Options::default().profile().unwrap()).unwrap();
    let (styles, theme) = (
        crate::styles::Styles::default(),
        crate::styles::Theme::default(),
    );
    let image_loader = crate::image_loader::PackageImageLoader::new(&package);
    let notes = crate::read_notes(
        &package,
        &image_loader,
        Some("word/footnotes.xml".to_owned()),
        (&styles, &theme),
        &mut crate::parts::Reading::new(
            &mut crate::Warnings::new(),
            &crate::body::TEST_PARAGRAPH_IDS,
            reader,
        ),
    )
    .unwrap();
    assert!(
        chart_of(&notes.by_id[&crate::body::NoteId::of(1)][0])
            .columns
            .is_some()
    );
}

#[test]
fn reads_the_names_of_the_chart_types() {
    use crate::enumerations::assert_names;
    assert_names(super::BAR_DIRECTION, "bar col");
    assert_names(
        super::BAR_GROUPING,
        "percentStacked clustered standard stacked",
    );
    assert_names(super::ORIENTATION, "maxMin minMax");
    assert_names(super::LABEL_POSITION, "high low nextTo none");
    assert_names(super::LEGEND_POSITION, "b tr l r t");
}

#[test]
fn has_a_model_of_the_bar_line_and_pie_charts_only() {
    let model = |xml: &str| {
        let doc = parse(xml);
        super::ChartModel::read(&mut PartReader::new(&doc), doc.root().unwrap())
            .map(|_| ())
            .err()
    };
    let columns = default_chart("b", TITLE);
    assert_eq!(model(&columns), None);
    // A line chart has a model, which the rule of `DefaultChart` does not draw.
    let lines = columns.replaced_all("c:barChart>", "c:lineChart>");
    assert_eq!(model(&lines), None);
    let doc = parse(&line_chart());
    assert_eq!(
        read(&mut PartReader::new(&doc), doc.root().unwrap()).err(),
        Some(ChartReason::Lines)
    );
    // A pie chart has a model, which a target that draws no pie leaves out.
    let pie = columns.replaced_all("c:barChart>", "c:pieChart>");
    assert_eq!(model(&pie), None);
    let doc = parse(&pie);
    assert_eq!(
        read(&mut PartReader::new(&doc), doc.root().unwrap()).err(),
        Some(ChartReason::OtherGroup)
    );
    // A radar chart has none, and nor has a bar chart without its direction.
    assert_eq!(
        model(&columns.replaced_all("c:barChart>", "c:radarChart>")),
        Some(ChartReason::OtherGroup)
    );
    assert_eq!(
        model(&columns.replaced_all(r#"<c:barDir val="col"/>"#, "")),
        Some(ChartReason::NoBarDirection)
    );
}

#[test]
fn warns_of_the_looks_of_a_chart_only_when_it_draws_it() {
    // A gradient fill of the chart area warns in a chart that F-Office draws. A chart that it
    // leaves out, here for its legend at the top, has only the warning `chart-skipped`, which
    // the reader of the document gives.
    let gradient = r#"<c:spPr><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="D9D9D9"/></a:gs></a:gsLst></a:gradFill></c:spPr>"#;
    for (legend, drawn, warnings) in [("b", true, 1), ("t", false, 0)] {
        let xml = default_chart(legend, TITLE).replaced(
            r#"<c:spPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill></c:spPr>"#,
            gradient,
        );
        let doc = parse(&xml);
        let mut reader = PartReader::new(&doc);
        assert_eq!(read(&mut reader, doc.root().unwrap()).is_ok(), drawn);
        assert_eq!(reader.drawing_warnings().len(), warnings);
    }
}

#[test]
fn warns_of_a_value_that_does_not_read_in_every_chart_with_a_model() {
    let invalid = |xml: &str| {
        let doc = parse(xml);
        let mut reader = PartReader::new(&doc);
        assert!(read(&mut reader, doc.root().unwrap()).is_err());
        reader.invalid_values().len()
    };
    let wide = default_chart("t", TITLE)
        .replaced_all(r#"<c:gapWidth val="219"/>"#, r#"<c:gapWidth val="wide"/>"#);
    assert_eq!(invalid(&wide), 1);
    // A pie chart has no model, so that its values are not read.
    assert_eq!(invalid(&wide.replaced_all("c:barChart>", "c:pieChart>")), 0);
}

#[test]
fn reads_an_axis_delete_without_a_value_as_on_and_false_as_off() {
    // An axis' `c:delete` without a value, or with `1` or `true`, deletes the axis, so that
    // F-Office does not draw the chart; with `0` or `false`, the axis shows.
    let shown = default_chart("b", TITLE);
    for (delete, drawn) in [
        ("<c:delete/>", false),
        (r#"<c:delete val="1"/>"#, false),
        (r#"<c:delete val="true"/>"#, false),
        (r#"<c:delete val="0"/>"#, true),
        (r#"<c:delete val="false"/>"#, true),
    ] {
        let xml = shown.replaced(CATEGORY_AXIS, &format!("<c:catAx>{delete}"));
        let doc = parse(&xml);
        assert_eq!(
            read(&mut PartReader::new(&doc), doc.root().unwrap()).is_ok(),
            drawn,
            "{delete}"
        );
    }
}

#[test]
fn reads_each_form_of_a_boolean_element() {
    use super::Flag;
    let read = |child: &str| {
        let doc = parse(&format!(r#"<c:legend xmlns:c="{C}">{child}</c:legend>"#));
        Flag::of(&doc, doc.root().unwrap(), "overlay")
    };
    for on in [
        "<c:overlay/>",
        r#"<c:overlay val="1"/>"#,
        r#"<c:overlay val="true"/>"#,
    ] {
        assert_eq!(read(on), Flag::On, "{on}");
    }
    for off in [r#"<c:overlay val="0"/>"#, r#"<c:overlay val="false"/>"#] {
        assert_eq!(read(off), Flag::Off, "{off}");
    }
    assert_eq!(read(r#"<c:legendPos val="b"/>"#), Flag::Missing);
    assert!(!Flag::Missing.is_on());
}

/// The rule of `DefaultChart`, of `FontLines`, and no drawing, as [`rules`] gives them.
const DEFAULT_RULE: Option<PlotRule> = Some(PlotRule::DefaultChart);
const LINE_RULE: Option<PlotRule> = Some(PlotRule::FontLines);
const NOT_DRAWN: Option<PlotRule> = None;

/// The rules that place the plot area of a chart part on the targets whose quirks are
/// `DefaultChart` and `FontLines`, `None` where the target does not draw it.
fn rules(xml: &str) -> [Option<PlotRule>; 2] {
    let doc = parse(xml);
    [ChartPlotArea::DefaultChart, ChartPlotArea::FontLines].map(|area| {
        read_on(area, &mut PartReader::new(&doc), doc.root().unwrap())
            .ok()
            .and_then(|part| {
                crate::reader::settings::PlotRules::with_area(area)
                    .rule(&part.columns)
                    .ok()
            })
    })
}

/// `xml` with `inner` after the first `start` tag.
fn with(xml: &str, start: &str, inner: &str) -> String {
    xml.replaced(start, &format!("{start}{inner}"))
}

/// A manual layout of the plot area in the modes `x_mode` and `y_mode`, or the default mode
/// for an empty name.
fn manual_layout(target: &str, x_mode: &str, y_mode: &str) -> String {
    let mode = |name: &str, value: &str| {
        if value.is_empty() {
            String::new()
        } else {
            format!(r#"<c:{name} val="{value}"/>"#)
        }
    };
    format!(
        r#"<c:layout><c:manualLayout><c:layoutTarget val="{target}"/>{}{}<c:x val="0.1"/><c:y val="0.15"/><c:w val="0.8"/><c:h val="0.6"/></c:manualLayout></c:layout>"#,
        mode("xMode", x_mode),
        mode("yMode", y_mode)
    )
}

/// Checks for each case, by its name, the rules that place its chart part's plot area on the
/// targets whose quirks are `DefaultChart` and `FontLines`.
fn assert_rules(cases: Vec<(&str, String, [Option<PlotRule>; 2])>) {
    for (name, xml, expected) in cases {
        assert_eq!(rules(&xml), expected, "{name}");
    }
}

#[test]
fn draws_each_legend_place_on_font_lines() {
    let default = default_chart("b", TITLE);
    let start = default.find("<c:legend>").unwrap();
    let end = default.find("</c:legend>").unwrap() + "</c:legend>".len();
    let named =
        default_chart("l", TITLE).replaced_all("<c:ser>", "<c:ser><c:tx><c:v>S</c:v></c:tx>");
    assert_rules(vec![
        ("bottom", default.clone(), [DEFAULT_RULE, LINE_RULE]),
        ("top", default_chart("t", TITLE), [NOT_DRAWN, LINE_RULE]),
        // A legend at a side needs the series' names, which the default series lack.
        (
            "right without names",
            default_chart("r", TITLE),
            [NOT_DRAWN, NOT_DRAWN],
        ),
        ("left with names", named, [NOT_DRAWN, LINE_RULE]),
        // A legend at the top right corner is drawn by neither.
        (
            "top right",
            default_chart("tr", TITLE),
            [NOT_DRAWN, NOT_DRAWN],
        ),
        (
            "none",
            format!("{}{}", &default[..start], &default[end..]),
            [NOT_DRAWN, LINE_RULE],
        ),
    ]);
}

#[test]
fn draws_the_titles_values_and_scales_on_font_lines() {
    let default = default_chart("b", TITLE);
    let deleted = r#"<c:autoTitleDeleted val="1"/>"#;
    let scaling = r#"<c:scaling><c:orientation val="minMax"/><c:max val="8"/></c:scaling>"#;
    let empty =
        r#"<c:scaling><c:orientation val="minMax"/><c:max val="1"/><c:min val="1"/></c:scaling>"#;
    assert_rules(vec![
        // A deleted automatic title hides an omitted title, while an explicit `<c:title>`
        // still renders regardless of `<c:autoTitleDeleted val="1"/>`.
        (
            "untitled",
            default_chart("b", "").replaced_all(r#"<c:autoTitleDeleted val="0"/>"#, deleted),
            [NOT_DRAWN, LINE_RULE],
        ),
        (
            "title and deleted title",
            default.replaced_all(r#"<c:autoTitleDeleted val="0"/>"#, deleted),
            [DEFAULT_RULE, LINE_RULE],
        ),
        (
            "negative",
            default.replaced_all("<c:v>2.5</c:v>", "<c:v>-2.5</c:v>"),
            [NOT_DRAWN, LINE_RULE],
        ),
        (
            "set maximum",
            with(&default, "<c:valAx>", scaling),
            [NOT_DRAWN, LINE_RULE],
        ),
        (
            "no range",
            with(&default, "<c:valAx>", empty),
            [NOT_DRAWN, NOT_DRAWN],
        ),
    ]);
}

#[test]
fn places_an_axis_title_or_value_format_with_the_default_rule_on_font_lines() {
    let default = default_chart("b", TITLE);
    let axis_title = "<c:title><c:tx><c:rich><a:bodyPr/><a:p/></c:rich></c:tx></c:title>";
    let own = |code: &str, linked: &str| {
        format!(r#"<c:numFmt formatCode="{code}" sourceLinked="{linked}"/>"#)
    };
    let cached = |code: &str| {
        default.replaced(
            &format!("{FIRST_FILL}<c:val><c:numRef><c:numCache>"),
            &format!(
                "{FIRST_FILL}<c:val><c:numRef><c:numCache><c:formatCode>{code}</c:formatCode>"
            ),
        )
    };
    // Both draw them all; FontLines places a chart with an axis title, or with value labels in
    // another format than General, whether the axis sets it or takes its source's, with the
    // rule of DefaultChart.
    assert_rules(vec![
        (
            "value axis title",
            with(&default, "<c:valAx>", axis_title),
            [DEFAULT_RULE, DEFAULT_RULE],
        ),
        (
            "category axis title",
            with(&default, "<c:catAx>", axis_title),
            [DEFAULT_RULE, DEFAULT_RULE],
        ),
        (
            "own percent",
            with(&default, "<c:valAx>", &own("0%", "0")),
            [DEFAULT_RULE, DEFAULT_RULE],
        ),
        (
            "own general",
            with(&default, "<c:valAx>", &own("general", "0")),
            [DEFAULT_RULE, LINE_RULE],
        ),
        (
            "cache general",
            cached("General"),
            [DEFAULT_RULE, LINE_RULE],
        ),
        (
            "cache with decimals",
            cached("0.0"),
            [DEFAULT_RULE, DEFAULT_RULE],
        ),
        (
            "linked to the cache",
            with(&cached("#,##0"), "<c:valAx>", &own("General", "1")),
            [DEFAULT_RULE, DEFAULT_RULE],
        ),
        (
            "own general over the cache",
            with(&cached("#,##0"), "<c:valAx>", &own("General", "0")),
            [DEFAULT_RULE, LINE_RULE],
        ),
    ]);
}

#[test]
fn gives_the_reason_of_the_targets_own_rule_when_its_fallback_does_not_draw_either() {
    // FontLines places a chart outside its scope with the rule of DefaultChart; when that rule
    // does not draw the chart either, the reason is the first condition of FontLines' scope
    // that the chart does not meet.
    let axis_title = "<c:title><c:tx><c:rich><a:bodyPr/><a:p/></c:rich></c:tx></c:title>";
    let doc = parse(&with(&default_chart("t", TITLE), "<c:valAx>", axis_title));
    let reasons = [ChartPlotArea::DefaultChart, ChartPlotArea::FontLines]
        .map(|area| read_on(area, &mut PartReader::new(&doc), doc.root().unwrap()).err());
    assert_eq!(
        reasons,
        [
            Some(ChartReason::LegendNotAtBottom),
            Some(ChartReason::AxisTitle)
        ]
    );
}

#[test]
fn draws_the_manual_layouts_and_crossings_that_font_lines_reads() {
    let default = default_chart("b", TITLE);
    // A manual layout in the edge mode is drawn with each target's rule; one in another mode,
    // and axes that cross elsewhere than at the automatic zero, with the rule of DefaultChart,
    // which reads neither.
    assert_rules(vec![
        (
            "edge",
            with(
                &default,
                "<c:plotArea>",
                &manual_layout("inner", "edge", "edge"),
            ),
            [DEFAULT_RULE, LINE_RULE],
        ),
        (
            "factor",
            with(
                &default,
                "<c:plotArea>",
                &manual_layout("inner", "", "edge"),
            ),
            [DEFAULT_RULE, DEFAULT_RULE],
        ),
        (
            "crosses at the maximum",
            with(&default, "<c:catAx>", r#"<c:crosses val="max"/>"#),
            [DEFAULT_RULE, DEFAULT_RULE],
        ),
    ]);
}

#[test]
fn reads_the_names_layout_and_scale_of_a_drawn_chart() {
    let cached = r#"<c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>North</c:v></c:pt></c:strCache></c:strRef></c:tx>"#;
    let xml = default_chart("b", TITLE)
        .replaced(FIRST_FILL, &format!("{cached}{FIRST_FILL}"))
        .replaced(
            "<c:ser><c:spPr>",
            "<c:ser><c:tx><c:v>South</c:v></c:tx><c:spPr>",
        );
    let xml = with(
        &xml,
        "<c:plotArea>",
        &manual_layout("outer", "edge", "edge"),
    );
    let scaling = r#"<c:scaling><c:orientation val="minMax"/><c:min val="-2"/></c:scaling>"#;
    let xml = with(&xml, "<c:valAx>", scaling);
    let xml = xml.replaced("</c:valAx>", r#"<c:majorUnit val="0.5"/></c:valAx>"#);
    let doc = parse(&xml);
    let found = read_on(
        ChartPlotArea::FontLines,
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
    )
    .unwrap();
    let columns = found.columns;
    let names: Vec<_> = columns.series.iter().map(|s| s.name.as_deref()).collect();
    assert_eq!(names, [Some("North"), Some("South")]);
    let [x, y, w, h] = ["0.1", "0.15", "0.8", "0.6"].map(|v| Decimal::parse(v).unwrap());
    let layout = super::PlotLayout {
        inner: false,
        edges: super::LayoutBox { x, y, w, h },
    };
    let scale = super::SetScale {
        min: Decimal::parse("-2"),
        max: None,
        major_unit: Decimal::parse("0.5"),
        minor_unit: None,
    };
    assert_eq!(
        (columns.plot_place, columns.scale),
        (super::PlotPlace::Manual(layout), scale)
    );
    assert_eq!(
        (columns.category_crossing, columns.legend),
        (
            Some(super::CategoryCrossing::AutoZero),
            Some(super::LegendPlace::Bottom)
        )
    );
}

#[test]
fn reads_the_texts_of_the_categories_and_the_fills_of_the_labels() {
    let categories = r#"<c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="1"><c:v>Two</c:v></c:pt><c:pt idx="0"><c:v>One</c:v></c:pt></c:strCache></c:strRef></c:cat>"#;
    let filled = r#"<a:defRPr sz="900"><a:solidFill><a:srgbClr val="595959"/></a:solidFill>"#;
    let chart = default_chart("b", TITLE);
    let with = chart.replaced(FIRST_FILL, &format!("{FIRST_FILL}{categories}"));
    // The text of the category axis, the only one after an axis line.
    let labels = "<c:txPr><a:bodyPr/><a:p><a:pPr>";
    let with = with.replaced(
        &format!(r#"{LINE}{labels}<a:defRPr sz="900">"#),
        &format!("{LINE}{labels}{filled}"),
    );
    let doc = parse(&with);
    let columns = read(&mut PartReader::new(&doc), doc.root().unwrap())
        .unwrap()
        .columns;
    assert_eq!(
        columns.category_names,
        Some(vec!["One".to_owned(), "Two".to_owned()])
    );
    // The first axis' labels, the category axis', name their fill; the value axis' do not.
    let gray = f_office_paint::Rgb {
        r: 0x59,
        g: 0x59,
        b: 0x59,
    };
    assert_eq!(
        columns.category_label_fill,
        Some(f_office_drawingml::color::DrawColor::rgb(gray))
    );
    assert_eq!(columns.value_label_fill, None);
    // Categories with a point missing, or numbers, give no names.
    let missing = chart.replaced(
        FIRST_FILL,
        &format!(
            "{FIRST_FILL}{}",
            categories.replaced(r#"<c:pt idx="1"><c:v>Two</c:v></c:pt>"#, "")
        ),
    );
    let numbers = chart.replaced(FIRST_FILL, &format!(r#"{FIRST_FILL}<c:cat><c:numRef><c:numCache><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt></c:numCache></c:numRef></c:cat>"#));
    for xml in [missing, numbers, chart] {
        let doc = parse(&xml);
        let columns = read(&mut PartReader::new(&doc), doc.root().unwrap())
            .unwrap()
            .columns;
        assert_eq!(columns.category_names, None);
    }
}

#[test]
fn reads_numeric_and_omitted_categories_under_label_codes() {
    use crate::quirks::{ChartBlankPoints, ChartLabelFormats};
    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_label_formats(ChartLabelFormats::Codes, Some(separators))
        .with_blank_points(ChartBlankPoints::AsDisplayed);
    let read_names = |xml: &str| {
        let doc = parse(xml);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .unwrap()
            .columns
            .category_names
    };
    let base = default_chart("b", TITLE);
    // Omitted <c:cat> falls back to 1-based category numbers.
    assert_eq!(read_names(&base), Some(vec!["1".into(), "2".into()]));
    // <c:cat><c:numRef><c:numCache> formats with cache formatCode (or catAx own numFmt).
    let with_cat =
        |cat: &str| base.replaced(FIRST_FILL, &format!("{FIRST_FILL}<c:cat>{cat}</c:cat>"));
    let linked = with_cat(
        r#"<c:numRef><c:numCache><c:formatCode>0.0</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2.25</c:v></c:pt></c:numCache></c:numRef>"#,
    );
    assert_eq!(read_names(&linked), Some(vec!["1.0".into(), "2.3".into()]));
    let axis_override = linked.replaced(
        "<c:catAx>",
        r#"<c:catAx><c:numFmt formatCode="0.0%" sourceLinked="0"/>"#,
    );
    assert_eq!(
        read_names(&axis_override),
        Some(vec!["100.0%".into(), "225.0%".into()])
    );
    // <c:numLit> uses the 11-character General cap (0.333333333) and keeps blank points empty.
    let num_lit = with_cat(
        r#"<c:numLit><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>0.3333333333333333</c:v></c:pt></c:numLit>"#,
    );
    assert_eq!(
        read_names(&num_lit),
        Some(vec!["0.333333333".into(), String::new()])
    );
    // Date format codes in <c:numCache> stay unsupported (None).
    let dates = with_cat(
        r#"<c:numRef><c:numCache><c:formatCode>m/d/yyyy</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>44927</c:v></c:pt><c:pt idx="1"><c:v>44958</c:v></c:pt></c:numCache></c:numRef>"#,
    );
    assert_eq!(read_names(&dates), None);
}

/// The size and font of a drawn chart's labels, or why F-Office does not draw it.
fn label_text(xml: &str) -> Result<(i64, crate::props::FontRef), ChartReason> {
    let doc = parse(xml);
    read(&mut PartReader::new(&doc), doc.root().unwrap())
        .map(|found| (found.columns.label_size, found.columns.font))
}

/// The text of a chart space: `size` hundredths of a point in `face`.
fn space_text(size: u32, face: &str) -> String {
    format!(
        r#"<c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="{size}"><a:latin typeface="{face}"/></a:defRPr></a:pPr></a:p></c:txPr></c:chartSpace>"#
    )
}

#[test]
fn takes_the_size_and_font_of_the_chart_text_where_an_element_sets_none() {
    use crate::props::FontRef;
    // Without a size on the axes and the legend or in the chart space, the labels are 10 pt in
    // the theme's body font.
    let bare = default_chart("b", TITLE).replaced_all(&text(900), "");
    assert_eq!(label_text(&bare), Ok((20, FontRef::MinorLatin)));
    // The chart space's text gives its size and font to each element that sets none.
    let inherited = bare.replaced("</c:chartSpace>", &space_text(1100, "Georgia"));
    assert_eq!(
        label_text(&inherited),
        Ok((22, FontRef::of_typeface("Georgia")))
    );
    // An element's own size and font win over the chart space's.
    let own = default_chart("b", TITLE).replaced("</c:chartSpace>", &space_text(1100, "Georgia"));
    assert_eq!(label_text(&own), Ok((18, FontRef::MinorLatin)));
    // A legend without a size takes the chart space's, or 10 pt, beside axis labels of 9 pt.
    let legend = default_chart("b", TITLE).replaced(
        &format!(r#"<c:legendPos val="b"/>{}"#, text(900)),
        r#"<c:legendPos val="b"/>"#,
    );
    assert_eq!(label_text(&legend), Ok((18, FontRef::MinorLatin)));
    assert_eq!(legend_size(&legend), Ok(20));
    let spaced = legend.replaced("</c:chartSpace>", &space_text(1200, "+mn-lt"));
    assert_eq!(legend_size(&spaced), Ok(24));
    // A legend's own size wins, whatever the axis labels write.
    let own = default_chart("b", TITLE).replaced(
        &format!(r#"<c:legendPos val="b"/>{}"#, text(900)),
        &format!(r#"<c:legendPos val="b"/>{}"#, text(1400)),
    );
    assert_eq!(legend_size(&own), Ok(28));
}

/// The size of a drawn chart's legend entries, in half-points, or why F-Office does not draw it.
fn legend_size(xml: &str) -> Result<i64, ChartReason> {
    let doc = parse(xml);
    read(&mut PartReader::new(&doc), doc.root().unwrap()).map(|found| found.columns.legend_size)
}

/// The form of each series' data labels in the chart part `xml`, and whether any is another
/// form.
fn label_forms(xml: &str) -> (Vec<&'static str>, bool) {
    let doc = parse(xml);
    let columns = read(&mut PartReader::new(&doc), doc.root().unwrap())
        .unwrap()
        .columns;
    let forms = columns
        .series
        .iter()
        .map(|series| match &series.labels {
            SeriesLabels::Hidden => "hidden",
            SeriesLabels::Values(_) => "values",
            SeriesLabels::Other => "other",
        })
        .collect();
    (forms, columns.other_labels)
}

/// A chart part whose group's labels show the values on every series.
fn group_value_labels() -> String {
    default_chart("b", TITLE).replaced(
        "<c:gapWidth",
        r#"<c:dLbls><c:showVal val="1"/></c:dLbls><c:gapWidth"#,
    )
}

#[test]
fn reads_the_data_labels_of_each_series() {
    assert_eq!(
        label_forms(&default_chart("b", TITLE)),
        (vec!["hidden"; 2], false)
    );
    let group = group_value_labels();
    assert_eq!(label_forms(&group), (vec!["values"; 2], false));
    // A property without a value is on, and the outer end is the values' place.
    assert_eq!(
        label_forms(&group.replaced(
            r#"<c:showVal val="1"/>"#,
            r#"<c:dLblPos val="outEnd"/><c:showVal/>"#
        )),
        (vec!["values"; 2], false)
    );
    // Deleted labels show nothing.
    assert_eq!(
        label_forms(&group.replaced(
            r#"<c:showVal val="1"/>"#,
            r#"<c:delete val="1"/><c:showVal val="1"/>"#
        )),
        (vec!["hidden"; 2], false)
    );
    // A format linked to the source takes the cache's General.
    assert_eq!(
        label_forms(&group.replaced(
            r#"<c:showVal val="1"/>"#,
            r#"<c:numFmt formatCode="0%" sourceLinked="1"/><c:showVal val="1"/>"#
        )),
        (vec!["values"; 2], false)
    );
}

#[test]
fn reads_other_forms_of_data_labels_and_each_series_own() {
    let group = group_value_labels();
    // Another place, an unsupported part (bubble size / percent on bars), and a number format of
    // their own are other forms.
    for other in [
        r#"<c:dLblPos val="t"/><c:showVal val="1"/>"#,
        r#"<c:showVal val="1"/><c:showBubbleSize val="1"/>"#,
        r#"<c:showVal val="1"/><c:showPercent val="1"/>"#,
        r#"<c:numFmt formatCode="0%" sourceLinked="0"/><c:showVal val="1"/>"#,
    ] {
        let found = label_forms(&group.replaced(r#"<c:showVal val="1"/>"#, other));
        assert_eq!(found, (vec!["other"; 2], true), "{other}");
    }
    // Category and series names alongside values are drawn as values.
    assert_eq!(
        label_forms(&group.replaced(
            r#"<c:showVal val="1"/>"#,
            r#"<c:showVal val="1"/><c:showCatName val="1"/>"#
        )),
        (vec!["values"; 2], false)
    );
    // Clustered column inside positions (ctr, inEnd, inBase) are drawn as values.
    for pos in ["ctr", "inEnd", "inBase"] {
        let drawn = format!(r#"<c:dLblPos val="{pos}"/><c:showVal val="1"/>"#);
        let found = label_forms(&group.replaced(r#"<c:showVal val="1"/>"#, &drawn));
        assert_eq!(found, (vec!["values"; 2], false), "{pos}");
    }
    // Each series' own labels win over the group's, and a label of one point is another form.
    let series_off = group.replaced_all(
        "</c:spPr><c:val>",
        r#"</c:spPr><c:dLbls><c:showVal val="0"/></c:dLbls><c:val>"#,
    );
    assert_eq!(label_forms(&series_off), (vec!["hidden"; 2], false));
    let one_point = default_chart("b", TITLE).replaced(
        &format!("{FIRST_FILL}<c:val>"),
        &format!(
            r#"{FIRST_FILL}<c:dLbls><c:dLbl><c:idx val="0"/><c:showPercent val="true"/></c:dLbl><c:showVal val="0"/></c:dLbls><c:val>"#
        ),
    );
    assert_eq!(label_forms(&one_point), (vec!["other", "hidden"], true));
}

#[test]
fn gives_data_labels_their_size_font_and_insets() {
    use crate::props::FontRef;
    let labels = |xml: &str| {
        let doc = parse(xml);
        let columns = read(&mut PartReader::new(&doc), doc.root().unwrap())
            .unwrap()
            .columns;
        match columns.series.first().map(|series| series.labels.clone()) {
            Some(SeriesLabels::Values(labels)) => Some(labels),
            _ => None,
        }
    };
    let chart = default_chart("b", TITLE);
    // Without a text of their own: the chart text's size, else 10 pt, and the body font.
    let plain = chart.replaced(
        "<c:gapWidth",
        r#"<c:dLbls><c:showVal val="1"/></c:dLbls><c:gapWidth"#,
    );
    let found = labels(&plain).unwrap();
    assert_eq!((found.size, found.font), (20, FontRef::MinorLatin));
    // Word's text box: its own size and font.
    let word = chart.replaced(
        "<c:gapWidth",
        r#"<c:dLbls><c:txPr><a:bodyPr lIns="38100" tIns="19050" rIns="38100" bIns="19050"/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="900"><a:latin typeface="Georgia"/></a:defRPr></a:pPr></a:p></c:txPr><c:showVal val="1"/></c:dLbls><c:gapWidth"#,
    );
    let found = labels(&word).unwrap();
    assert_eq!(found.size, 18);
    assert_eq!(found.font, FontRef::of_typeface("Georgia"));
    // Each inset that the text box misses is Word's own for data labels, not the text box's.
    let (side, top) = crate::params::CHART_DATA_LABEL_INSETS;
    assert_eq!(labels(&plain).unwrap().insets.top, top);
    let left = word.replaced(
        r#"<a:bodyPr lIns="38100" tIns="19050" rIns="38100" bIns="19050"/>"#,
        r#"<a:bodyPr lIns="228600"/>"#,
    );
    let insets = labels(&left).unwrap().insets;
    assert_eq!(
        (insets.left, insets.top, insets.right, insets.bottom),
        (
            f_office_units::Length::from_emus(228_600).unwrap(),
            top,
            side,
            top
        )
    );
}

/// What a target whose quirk `ChartLabelFormats` is `formats`, with the separators `.,` of an
/// en-US machine, reads of the chart `xml`: the label format of its value labels, and the label
/// format of its first series' data labels, or `None` when it does not draw them.
fn label_formats(
    xml: &str,
    formats: crate::quirks::ChartLabelFormats,
) -> (Option<super::LabelFormat>, Option<super::LabelFormat>) {
    let doc = parse(xml);
    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_label_formats(formats, Some(separators));
    let columns = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
        .unwrap()
        .columns;
    let labels = match columns.series.first().map(|series| series.labels.clone()) {
        Some(SeriesLabels::Values(labels)) => Some(labels.format),
        _ => None,
    };
    (columns.value_format, labels)
}

#[test]
fn writes_labels_in_their_number_formats_where_the_target_writes_them() {
    use crate::quirks::ChartLabelFormats::{Codes, Unknown};
    let chart = default_chart("b", TITLE);
    let own = |code: &str| {
        chart.replaced(
            "<c:gapWidth",
            &format!(
                r#"<c:dLbls><c:numFmt formatCode="{code}" sourceLinked="0"/><c:showVal val="1"/></c:dLbls><c:gapWidth"#
            ),
        )
    };
    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let percent = super::LabelFormat::code("0.0%", separators);
    // Data labels in a format other than General: drawn in it under Codes only.
    assert_eq!(label_formats(&own("0.0%"), Unknown).1, None);
    assert_eq!(label_formats(&own("0.0%"), Codes).1, percent);
    // A format that F-Office does not write leaves them out on every target.
    assert_eq!(label_formats(&own("m/d/yyyy"), Codes).1, None);
    // Value labels linked to the cache take series 0's cache format under Codes (even when later
    // series' caches differ), and keep trailing literal spaces from c:formatCode intact.
    let cached = |code: &str| {
        chart.replaced(
            &format!("{FIRST_FILL}<c:val><c:numRef><c:numCache>"),
            &format!(
                "{FIRST_FILL}<c:val><c:numRef><c:numCache><c:formatCode>{code}</c:formatCode>"
            ),
        )
    };
    assert_eq!(label_formats(&cached("0.0%"), Unknown).0, None);
    assert_eq!(label_formats(&cached("0.0%"), Codes).0, percent);
    let spaced = super::LabelFormat::code(r"0.0\ \ ", separators);
    assert_eq!(label_formats(&cached(r"0.0\ \ "), Codes).0, spaced);
    let both = cached("0.0%").replaced_all(
        "<c:val><c:numRef><c:numCache><c:ptCount",
        "<c:val><c:numRef><c:numCache><c:formatCode>0.0%</c:formatCode><c:ptCount",
    );
    assert_eq!(label_formats(&both, Codes).0, percent);
}

#[test]
fn writes_general_in_the_few_characters_of_the_labels_place() {
    use crate::quirks::ChartLabelFormats::{Codes, Unknown};
    let own = default_chart("b", TITLE).replaced(
        "<c:gapWidth",
        r#"<c:dLbls><c:numFmt formatCode="General" sourceLinked="0"/><c:showVal val="1"/></c:dLbls><c:gapWidth"#,
    );
    // Every digit under Unknown; under Codes, the data labels' few characters and the value
    // axis' own.
    let all = Some(super::LabelFormat::all_digits());
    assert_eq!(label_formats(&own, Unknown), (all.clone(), all));
    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let general = |place| Some(super::LabelFormat::general(separators, place));
    assert_eq!(
        label_formats(&own, Codes),
        (
            general(super::LabelPlace::ValueAxis),
            general(super::LabelPlace::Data)
        )
    );
}

/// [`line_chart`] as Word's scatter chart of straight lines and markers: each series' values its
/// y values, over the x values 1 and 3, with the category axis turned into a value axis below
/// the plot area and the value axis at its left.
fn scatter_chart() -> String {
    let x_values = r#"<c:xVal><c:numRef><c:numCache><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>3</c:v></c:pt></c:numCache></c:numRef></c:xVal>"#;
    line_chart()
        .replaced_all(r#"<c:grouping val="standard"/>"#, "")
        .replaced_all(
            "<c:lineChart>",
            r#"<c:scatterChart><c:scatterStyle val="lineMarker"/><c:varyColors val="0"/>"#,
        )
        .replaced_all("</c:lineChart>", "</c:scatterChart>")
        .replaced_all("<c:val>", &format!("{x_values}<c:yVal>"))
        .replaced_all("</c:val>", "</c:yVal>")
        .replaced_all(
            r#"<c:valAx><c:delete val="0"/>"#,
            r#"<c:valAx><c:delete val="0"/><c:axPos val="l"/>"#,
        )
        .replaced_all(
            CATEGORY_AXIS,
            r#"<c:valAx><c:delete val="0"/><c:axPos val="b"/>"#,
        )
        .replaced_all("</c:catAx>", "</c:valAx>")
}

/// The part that a target whose quirks are `ChartPlotArea::FontLines` and `ChartScatter`
/// `scatter` draws of the chart `xml`, or why it does not draw it.
fn read_scatter(xml: &str, scatter: crate::quirks::ChartScatter) -> Result<Part, ChartReason> {
    let doc = parse(xml);
    super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_scatter(scatter),
    )
}

#[test]
fn reads_a_scatter_chart_with_its_x_values_where_the_target_draws_it() {
    use crate::quirks::ChartScatter;
    let found = read_scatter(&scatter_chart(), ChartScatter::Drawn).unwrap();
    let ChartGroup::Scatter {
        looks,
        x_values,
        x_scale,
        ..
    } = found.columns.group
    else {
        panic!("not a scatter group");
    };
    assert_eq!(x_scale, super::SetScale::default());
    let one_three = vec![
        Decimal {
            digits: 1,
            exponent: 0,
        },
        Decimal {
            digits: 3,
            exponent: 0,
        },
    ];
    assert_eq!(x_values, vec![one_three.clone(), one_three]);
    let plain = LineLook {
        width: Some(StyleWidth::Set(
            f_office_units::Length::from_emus(28_575).unwrap(),
        )),
        marker: None,
        form: LineForm::Straight,
        dash: None,
        compound: CompoundLine::Single,
    };
    assert_eq!(looks, vec![plain.clone(), plain]);
    assert_eq!(found.columns.categories, 2);
    assert_eq!(found.columns.category_names, None);
    // A target that does not draw scatter charts leaves it out with its own reason.
    assert_eq!(
        read_scatter(&scatter_chart(), ChartScatter::Unknown).map(|_| ()),
        Err(ChartReason::Scatter)
    );
    // Explicit non-negative x-axis min, max, and majorUnit are kept in `x_scale`.
    let scaled_xml = scatter_chart().replacen(
        r#"<c:axPos val="b"/>"#,
        r#"<c:axPos val="b"/><c:scaling><c:min val="2"/><c:max val="12"/></c:scaling><c:majorUnit val="2.5"/>"#,
        1,
    );
    let ChartGroup::Scatter { x_scale, .. } = read_scatter(&scaled_xml, ChartScatter::Drawn)
        .unwrap()
        .columns
        .group
    else {
        panic!("not a scatter group");
    };
    assert_eq!(
        x_scale,
        super::SetScale {
            min: Some(Decimal::parse("2").unwrap()),
            max: Some(Decimal::parse("12").unwrap()),
            major_unit: Some(Decimal::parse("2.5").unwrap()),
            minor_unit: None,
        }
    );
}

#[test]
fn leaves_out_a_scatter_chart_of_a_form_that_its_rules_do_not_draw() {
    use crate::quirks::ChartScatter;
    let x_axis = r#"<c:axPos val="b"/>"#;
    let two_points =
        r#"<c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>3</c:v></c:pt>"#;
    let legend = format!(
        r#"</c:plotArea><c:legend><c:legendPos val="b"/>{}</c:legend>"#,
        text(900)
    );
    // A scatter chart with a legend is drawn under `ChartScatter::Drawn`.
    let with_legend = scatter_chart().replacen("</c:plotArea>", &legend, 1);
    assert_eq!(
        read_scatter(&with_legend, ChartScatter::Drawn)
            .unwrap()
            .columns
            .legend,
        Some(crate::chart::LegendPlace::Bottom)
    );
    // Each change of the scatter chart, and the reason that leaves it out.
    let cases: [(&str, String, ChartReason); 8] = [
        (
            r#"<c:scatterStyle val="lineMarker"/>"#,
            r#"<c:scatterStyle val="smoothMarker"/>"#.to_owned(),
            ChartReason::ScatterStyle,
        ),
        (
            r#"<c:varyColors val="0"/>"#,
            r#"<c:varyColors val="1"/>"#.to_owned(),
            ChartReason::VariedColors,
        ),
        (
            "</c:yVal>",
            r#"</c:yVal><c:trendline><c:trendlineType val="linear"/></c:trendline>"#.to_owned(),
            ChartReason::SeriesExtras,
        ),
        (
            x_axis,
            r#"<c:axPos val="l"/>"#.to_owned(),
            ChartReason::ScatterAxes,
        ),
        (
            x_axis,
            format!("{x_axis}<c:minorGridlines/>"),
            ChartReason::XGridlines,
        ),
        (
            x_axis,
            format!(r#"{x_axis}<c:scaling><c:min val="-1"/></c:scaling>"#),
            ChartReason::ValueScale,
        ),
        (
            "<c:v>1</c:v>",
            "<c:v>-1</c:v>".to_owned(),
            ChartReason::NegativeValue,
        ),
        (
            two_points,
            r#"<c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt>"#.to_owned(),
            ChartReason::SeriesLengths,
        ),
    ];
    for (from, to, reason) in cases {
        let chart = scatter_chart().replacen(from, &to, 1);
        assert_eq!(
            read_scatter(&chart, ChartScatter::Drawn).map(|_| ()),
            Err(reason),
            "{from}"
        );
    }
}

#[test]
fn draws_the_markers_alone_of_a_scatter_series_without_a_line() {
    use crate::quirks::ChartScatter;
    // The first series' line has no fill, and its circles a fill and an outline of their own.
    let first = r#"<a:ln w="28575" cap="rnd"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:symbol val="none"/></c:marker>"#;
    let hidden = r#"<a:ln w="28575" cap="rnd"><a:noFill/><a:round/></a:ln></c:spPr><c:marker><c:symbol val="circle"/><c:size val="5"/><c:spPr><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln></c:spPr></c:marker>"#;
    let markers = scatter_chart().replacen(first, hidden, 1);
    let found = read_scatter(&markers, ChartScatter::Drawn).unwrap();
    let ChartGroup::Scatter { looks, .. } = &found.columns.group else {
        panic!("not a scatter group");
    };
    assert_eq!(looks[0].width, None);
    assert_eq!(
        looks[0].marker.as_ref().map(|marker| marker.symbol),
        Some(MarkerSymbol::Circle)
    );
    // The series takes its markers' fill as its color.
    assert_eq!(
        found.columns.series[0].fill.color(),
        looks[0]
            .marker
            .as_ref()
            .and_then(|marker| marker.fill.as_ref())
    );
    // A line chart's series without a line keeps no color.
    let line = line_chart().replacen(first, hidden, 1);
    assert_eq!(line_looks(&line), Err(ChartReason::SeriesFill));
}

/// The forms of the series' lines of the chart `xml` under the quirk `ChartSmoothLines` at
/// `smooth`, on a target that draws scatter charts, or why it is left out.
fn line_forms(
    xml: &str,
    smooth: crate::quirks::ChartSmoothLines,
) -> Result<Vec<LineForm>, ChartReason> {
    let doc = parse(xml);
    let part = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_scatter(crate::quirks::ChartScatter::Drawn)
            .with_smooth_lines(smooth),
    )?;
    match part.columns.group {
        ChartGroup::Lines { looks, .. } | ChartGroup::Scatter { looks, .. } => {
            Ok(looks.iter().map(|look| look.form).collect())
        }
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Areas { .. }
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Combo { .. } => {
            panic!("not a group of lines")
        }
    }
}

/// The width and the dash of a series' line.
type Stroke = (Option<StyleWidth>, Option<LineDash>);

/// The width and the dash of each series' line of the chart `xml` under the quirk
/// `ChartLineStrokes` at `strokes`, or why it is left out.
fn line_strokes(
    xml: &str,
    strokes: crate::quirks::ChartLineStrokes,
) -> Result<Vec<Stroke>, ChartReason> {
    let doc = parse(xml);
    let part = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_line_strokes(strokes),
    )?;
    match part.columns.group {
        ChartGroup::Lines { looks, .. } => {
            Ok(looks.iter().map(|look| (look.width, look.dash)).collect())
        }
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Areas { .. }
        | ChartGroup::Scatter { .. }
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Combo { .. } => {
            panic!("not a line chart")
        }
    }
}

#[test]
fn takes_the_style_for_the_cap_join_and_width_that_a_series_line_leaves_out() {
    use crate::quirks::ChartLineStrokes::{StyleRound, Unknown};
    let set = Some(StyleWidth::Set(
        f_office_units::Length::from_emus(28_575).unwrap(),
    ));
    let lines = line_chart();
    assert_eq!(line_strokes(&lines, StyleRound), Ok(vec![(set, None); 2]));
    // Without the cap and the join: round, as the style's.
    let unwritten = lines.replace(r#" cap="rnd""#, "").replace("<a:round/>", "");
    assert_eq!(
        line_strokes(&unwritten, StyleRound),
        Ok(vec![(set, None); 2])
    );
    assert_eq!(
        line_strokes(&unwritten, Unknown),
        Err(ChartReason::LineLook)
    );
    // Without the width: the style's.
    let automatic = lines.replace(r#" w="28575""#, "");
    assert_eq!(
        line_strokes(&automatic, StyleRound),
        Ok(vec![(Some(StyleWidth::Automatic), None); 2])
    );
    assert_eq!(
        line_strokes(&automatic, Unknown),
        Err(ChartReason::LineLook)
    );
    // A cap or a join that is written and not round is not drawn yet.
    for other in [
        lines.replace(r#"cap="rnd""#, r#"cap="flat""#),
        lines.replace(r#"cap="rnd""#, r#"cap="sq""#),
        lines.replace("<a:round/>", "<a:miter/>"),
        lines.replace("<a:round/>", "<a:bevel/>"),
        unwritten.replace("</a:ln>", "<a:bevel/></a:ln>"),
    ] {
        assert_eq!(line_strokes(&other, StyleRound), Err(ChartReason::LineLook));
    }
}

/// The compound type with which each series' line of the chart `xml` is drawn under the quirk
/// `ChartCompoundLines` at `compound_lines`.
fn line_compounds(
    xml: &str,
    compound_lines: crate::quirks::ChartCompoundLines,
) -> Vec<CompoundLine> {
    let doc = parse(xml);
    let part = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_compound_lines(compound_lines),
    )
    .unwrap();
    match part.columns.group {
        ChartGroup::Lines { looks, .. } => looks.iter().map(|look| look.compound).collect(),
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Areas { .. }
        | ChartGroup::Scatter { .. }
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Combo { .. } => {
            panic!("not a line chart")
        }
    }
}

#[test]
fn draws_a_compound_series_line_as_its_bands_where_the_target_does() {
    use crate::quirks::ChartCompoundLines::{Bands, Unknown};
    let lines = line_chart();
    assert_eq!(line_compounds(&lines, Bands), vec![CompoundLine::Single; 2]);
    let compound = lines.replace(r#" cap="rnd""#, r#" cap="rnd" cmpd="thickThin""#);
    assert_eq!(
        line_compounds(&compound, Bands),
        vec![CompoundLine::ThickThin; 2]
    );
    assert_eq!(
        line_compounds(&compound, Unknown),
        vec![CompoundLine::Single; 2]
    );
}

/// A marker as the tests compare it: its symbol, whether it has a fill of its own, and its
/// outline, if any, as whether it has a color of its own and its width.
type MarkerSummary = (MarkerSymbol, bool, Option<(bool, StyleWidth)>);

/// The marker of each series of the chart `xml` under the quirk `ChartMarkerLooks` at
/// `looks`, or why the chart is left out.
fn line_markers(
    xml: &str,
    looks: crate::quirks::ChartMarkerLooks,
) -> Result<Vec<Option<MarkerSummary>>, ChartReason> {
    let doc = parse(xml);
    let part = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_marker_looks(looks),
    )?;
    match part.columns.group {
        ChartGroup::Lines { looks, .. } => Ok(looks
            .iter()
            .map(|look| {
                look.marker.as_ref().map(|marker: &Marker| {
                    let outline = marker
                        .outline
                        .as_ref()
                        .map(|outline| (outline.color.is_some(), outline.width));
                    (marker.symbol, marker.fill.is_some(), outline)
                })
            })
            .collect()),
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Areas { .. }
        | ChartGroup::Scatter { .. }
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Combo { .. } => {
            panic!("not a line chart")
        }
    }
}

#[test]
fn takes_the_style_for_the_parts_that_a_marker_leaves_out() {
    use crate::quirks::ChartMarkerLooks::{StyleParts, Unknown};
    use MarkerSymbol::{Circle, Diamond, Square};
    let marked = |marker: &str| line_chart().replaced_all(r#"<c:symbol val="none"/>"#, marker);
    let fill = r#"<a:solidFill><a:srgbClr val="00B0F0"/></a:solidFill>"#;
    let color = r#"<a:solidFill><a:srgbClr val="C00000"/></a:solidFill>"#;
    let set = StyleWidth::Set(f_office_units::Length::from_emus(9_525).unwrap());
    let style = Some((false, StyleWidth::Automatic));
    let circles = |fill: bool, outline| Ok(vec![Some((Circle, fill, outline)); 2]);
    // The whole look, drawn on every target.
    let whole = marked(&format!(
        r#"<c:symbol val="circle"/><c:spPr>{fill}<a:ln w="9525">{color}</a:ln></c:spPr>"#
    ));
    for looks in [Unknown, StyleParts] {
        assert_eq!(
            line_markers(&whole, looks),
            circles(true, Some((true, set)))
        );
    }
    // Each part that the marker leaves out is the style's, and an outline of no fill is none.
    let parts = [
        (
            format!(r#"<c:size val="9"/><c:spPr>{fill}<a:ln w="9525">{color}</a:ln></c:spPr>"#),
            Ok(vec![
                Some((Diamond, true, Some((true, set)))),
                Some((Square, true, Some((true, set)))),
            ]),
        ),
        (
            r#"<c:size val="9"/>"#.to_owned(),
            Ok(vec![
                Some((Diamond, false, style)),
                Some((Square, false, style)),
            ]),
        ),
        (
            format!(r#"<c:symbol val="circle"/><c:spPr>{fill}<a:ln>{color}</a:ln></c:spPr>"#),
            circles(true, Some((true, StyleWidth::Automatic))),
        ),
        (
            format!(
                r#"<c:symbol val="circle"/><c:spPr>{fill}<a:ln>{color}<a:prstDash val="solid"/></a:ln></c:spPr>"#
            ),
            circles(true, Some((true, StyleWidth::Automatic))),
        ),
        (
            format!(r#"<c:symbol val="circle"/><c:spPr>{fill}</c:spPr>"#),
            circles(true, style),
        ),
        (
            format!(
                r#"<c:symbol val="circle"/><c:spPr>{fill}<a:ln w="9525"><a:noFill/></a:ln></c:spPr>"#
            ),
            circles(true, None),
        ),
        (
            format!(r#"<c:symbol val="circle"/><c:spPr><a:ln w="9525">{color}</a:ln></c:spPr>"#),
            circles(false, Some((true, set))),
        ),
    ];
    for (marker, drawn) in parts {
        let xml = marked(&marker);
        assert_eq!(line_markers(&xml, StyleParts), drawn, "{marker}");
        assert_eq!(
            line_markers(&xml, Unknown),
            Err(ChartReason::LineMarkers),
            "{marker}"
        );
    }
    // Other fills, effects and symbols are not drawn yet.
    for marker in [
        r#"<c:symbol val="circle"/><c:spPr><a:gradFill/></c:spPr>"#.to_owned(),
        format!(
            r#"<c:symbol val="circle"/><c:spPr>{fill}<a:ln w="9525"><a:gradFill/></a:ln></c:spPr>"#
        ),
        format!(
            r#"<c:symbol val="circle"/><c:spPr>{fill}<a:effectLst><a:outerShdw/></a:effectLst></c:spPr>"#
        ),
        r#"<c:symbol val="auto"/>"#.to_owned(),
    ] {
        assert_eq!(
            line_markers(&marked(&marker), StyleParts),
            Err(ChartReason::LineMarkers),
            "{marker}"
        );
    }
}

#[test]
fn reads_the_preset_dash_of_a_series_line_where_the_target_draws_it() {
    use crate::quirks::ChartLineStrokes::{StyleRound, Unknown};
    let set = Some(StyleWidth::Set(
        f_office_units::Length::from_emus(28_575).unwrap(),
    ));
    let dashed = |val: &str| {
        line_chart().replace(
            "<a:round/>",
            &format!(r#"<a:prstDash val="{val}"/><a:round/>"#),
        )
    };
    for (val, dash) in [
        ("dot", LineDash::Dot),
        ("lgDashDotDot", LineDash::LongDashDotDot),
        ("sysDot", LineDash::SystemDot),
    ] {
        assert_eq!(
            line_strokes(&dashed(val), StyleRound),
            Ok(vec![(set, Some(dash)); 2]),
            "{val}"
        );
        assert_eq!(
            line_strokes(&dashed(val), Unknown),
            Err(ChartReason::LineLook)
        );
    }
    assert_eq!(
        line_strokes(&dashed("solid"), Unknown),
        Ok(vec![(set, None); 2])
    );
    assert_eq!(
        line_strokes(&dashed("other"), StyleRound),
        Err(ChartReason::LineLook)
    );
    let own = line_chart().replace(
        "<a:round/>",
        r#"<a:custDash><a:ds d="100000" sp="100000"/></a:custDash><a:round/>"#,
    );
    assert_eq!(line_strokes(&own, StyleRound), Err(ChartReason::LineLook));
}

#[test]
fn gives_each_preset_dash_its_dashes_and_gaps_in_line_widths() {
    let patterns = [
        (LineDash::Dot, &[1, 3][..]),
        (LineDash::Dash, &[4, 3]),
        (LineDash::LongDash, &[8, 3]),
        (LineDash::DashDot, &[4, 3, 1, 3]),
        (LineDash::LongDashDot, &[8, 3, 1, 3]),
        (LineDash::LongDashDotDot, &[8, 3, 1, 3, 1, 3]),
        (LineDash::SystemDash, &[3, 1]),
        (LineDash::SystemDot, &[1, 1]),
        (LineDash::SystemDashDot, &[3, 1, 1, 1]),
        (LineDash::SystemDashDotDot, &[3, 1, 1, 1, 1, 1]),
    ];
    assert!(
        patterns
            .iter()
            .all(|(dash, pattern)| dash.pattern() == *pattern)
    );
}

#[test]
fn reads_smooth_lines_where_the_target_draws_them() {
    use crate::quirks::ChartSmoothLines::{Curves, Unknown};
    let smooth = r#"</c:marker><c:smooth val="1"/>"#;
    // The first series of a line chart smoothed: its own form, the second series straight.
    let lines = line_chart().replacen("</c:marker>", smooth, 1);
    assert_eq!(
        line_forms(&lines, Curves),
        Ok(vec![LineForm::Smooth, LineForm::Straight])
    );
    assert_eq!(line_forms(&lines, Unknown), Err(ChartReason::SmoothLines));
    // A scatter chart: the series' own flag decides, and the style of smooth lines and markers
    // is drawn as straight lines and markers where the target draws smooth lines.
    let scatter = scatter_chart().replacen("</c:marker>", smooth, 1);
    assert_eq!(
        line_forms(&scatter, Curves),
        Ok(vec![LineForm::Smooth, LineForm::Straight])
    );
    assert_eq!(line_forms(&scatter, Unknown), Err(ChartReason::SmoothLines));
    let style = scatter_chart().replaced_all(
        r#"<c:scatterStyle val="lineMarker"/>"#,
        r#"<c:scatterStyle val="smoothMarker"/>"#,
    );
    assert_eq!(
        line_forms(&style, Curves),
        Ok(vec![LineForm::Straight, LineForm::Straight])
    );
    assert_eq!(line_forms(&style, Unknown), Err(ChartReason::ScatterStyle));
}

#[test]
fn reads_horizontal_bars_as_bars_where_the_target_turns_them() {
    use crate::quirks::ChartHorizontalBars::{Turned, Unknown};
    let rows = default_chart("b", TITLE).replaced_all(r#"barDir val="col""#, r#"barDir val="bar""#);
    let read_rows = |bars| {
        let doc = parse(&rows);
        super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
                .with_horizontal_bars(bars),
        )
    };
    let found = read_rows(Turned).unwrap();
    assert_eq!(
        found.columns.group,
        ChartGroup::Bars {
            gap: 219,
            overlap: -27,
            stacking: super::BarStacking::Clustered,
        }
    );
    // The rule of Word's default chart does not place them; the rule of the font's lines does.
    assert_eq!(
        found.columns.default_chart_rule(),
        Err(ChartReason::HorizontalBars)
    );
    assert_eq!(found.columns.font_lines_rule(), Ok(PlotRule::FontLines));
    assert_eq!(read_rows(Unknown).err(), Some(ChartReason::HorizontalBars));
}

/// What the chart `xml` reads of its axes under the quirks `ChartDeletedAxis` at `deleted` and
/// `ChartLowLabels` at `low`, in the style look: the forms of its axes, whether it has
/// gridlines, whether its value axis draws a line, and whether it draws the value axis' tick
/// marks; or why the chart is left out.
fn axes_under(
    xml: &str,
    rules: (
        crate::quirks::ChartDeletedAxis,
        crate::quirks::ChartLowLabels,
    ),
) -> Result<(super::AxisForms, bool, bool, bool), ChartReason> {
    use f_office_drawingml::shape::{Geometry, ShapeLook};
    let columns = columns_under(xml, rules)?;
    let no_line = ShapeLook::plain(Geometry::Line, None, None);
    Ok((
        columns.axis_forms,
        columns.gridlines.is_some(),
        columns.value_axis != no_line,
        columns.ticks.value,
    ))
}

/// The drawn chart of the part `xml` under the plot rules of the font's lines, with the deleted
/// axis' rule `deleted` and the low labels' rule `low`.
fn columns_under(
    xml: &str,
    (deleted, low): (
        crate::quirks::ChartDeletedAxis,
        crate::quirks::ChartLowLabels,
    ),
) -> Result<super::Columns, ChartReason> {
    use crate::quirks::{ChartHorizontalBars, ChartStyleLook};
    let doc = parse(xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_horizontal_bars(ChartHorizontalBars::Turned)
        .with_deleted_axis(deleted)
        .with_low_labels(low);
    Ok(super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)?.columns)
}

/// The variants of `ChartDeletedAxis` and `ChartLowLabels` under which F-Office draws a
/// deleted value axis and low category labels.
const DRAWN_AXES: (
    crate::quirks::ChartDeletedAxis,
    crate::quirks::ChartLowLabels,
) = (
    crate::quirks::ChartDeletedAxis::PlotRoom,
    crate::quirks::ChartLowLabels::BelowPlot,
);

/// The start of the shown value axis of [`bare_chart`] and [`default_chart`].
const SHOWN_VALUE_AXIS: &str = r#"<c:valAx><c:delete val="0"/>"#;

/// The start of a deleted value axis.
const DELETED_VALUE_AXIS: &str = r#"<c:valAx><c:delete val="1"/>"#;

/// The start of the shown category axis of [`bare_chart`].
const SHOWN_CATEGORY_AXIS: &str = r#"<c:catAx><c:delete val="0"/>"#;

/// The forms of the axes of a chart whose value axis is deleted.
fn deleted_value_form() -> super::AxisForms {
    super::AxisForms {
        value_labels: super::ValueLabels::Deleted,
        ..super::AxisForms::default()
    }
}

/// [`bare_chart`] with its value axis deleted.
fn deleted_value_chart() -> String {
    bare_chart().replaced(SHOWN_VALUE_AXIS, DELETED_VALUE_AXIS)
}

/// [`bare_chart`] with its category labels low.
fn low_labels_chart() -> String {
    bare_chart().replaced(
        SHOWN_CATEGORY_AXIS,
        r#"<c:catAx><c:delete val="0"/><c:tickLblPos val="low"/>"#,
    )
}

#[test]
fn draws_a_deleted_value_axis_without_its_line_and_tick_marks_where_the_target_does() {
    use crate::quirks::ChartDeletedAxis::Unknown;
    use crate::quirks::ChartLowLabels::BelowPlot;
    // Both axes shown with their labels next to them: the value axis draws its line and its
    // tick marks in the style look.
    assert_eq!(
        axes_under(&bare_chart(), DRAWN_AXES),
        Ok((super::AxisForms::default(), true, true, true))
    );
    // A deleted value axis keeps its written gridlines, and draws no line and no tick marks.
    let deleted = deleted_value_chart();
    assert_eq!(
        axes_under(&deleted, DRAWN_AXES),
        Ok((deleted_value_form(), true, false, false))
    );
    assert_eq!(
        axes_under(&deleted, (Unknown, BelowPlot)),
        Err(ChartReason::AxisNotShown)
    );
    let ungridded = deleted.replaced("<c:majorGridlines></c:majorGridlines>", "");
    assert_eq!(
        axes_under(&ungridded, DRAWN_AXES),
        Ok((deleted_value_form(), false, false, false))
    );
}

#[test]
fn takes_each_axis_label_size_and_the_category_one_beside_a_deleted_value_axis() {
    // The labels of a deleted value axis set no size: the category labels' size holds.
    let value_end = |size| format!("{}</c:valAx>", text(size));
    let shown_sizes = default_chart("b", TITLE).replaced(&value_end(900), &value_end(1200));
    let other_size = shown_sizes.replaced(SHOWN_VALUE_AXIS, DELETED_VALUE_AXIS);
    let sizes = |xml: &str| {
        columns_under(xml, DRAWN_AXES).map(|columns| (columns.label_size, columns.value_label_size))
    };
    assert_eq!(sizes(&shown_sizes), Ok((18, 24)));
    assert_eq!(sizes(&other_size), Ok((18, 18)));
    // Horizontal bars with a deleted value axis.
    let rows = deleted_value_chart().replaced_all(r#"barDir val="col""#, r#"barDir val="bar""#);
    assert_eq!(
        axes_under(&rows, DRAWN_AXES).map(|axes| axes.0),
        Ok(deleted_value_form())
    );
}

#[test]
fn draws_low_category_labels_of_columns_where_the_target_does() {
    use crate::quirks::ChartDeletedAxis::PlotRoom;
    use crate::quirks::ChartLowLabels::Unknown;
    let low = low_labels_chart();
    let low_form = super::AxisForms {
        low_labels: true,
        ..super::AxisForms::default()
    };
    assert_eq!(
        axes_under(&low, DRAWN_AXES).map(|axes| axes.0),
        Ok(low_form)
    );
    assert_eq!(
        axes_under(&low, (PlotRoom, Unknown)),
        Err(ChartReason::AxisNotShown)
    );
    // Also on horizontal bars under BelowPlot, and left out under Unknown.
    let low_rows = low.replaced_all(r#"barDir val="col""#, r#"barDir val="bar""#);
    assert_eq!(
        axes_under(&low_rows, DRAWN_AXES).map(|axes| axes.0),
        Ok(low_form)
    );
    assert_eq!(
        axes_under(&low_rows, (PlotRoom, Unknown)),
        Err(ChartReason::AxisNotShown)
    );
}

#[test]
fn leaves_out_high_category_labels_and_draws_hidden_axes_under_plot_room() {
    use crate::quirks::ChartDeletedAxis::Unknown;
    use crate::quirks::ChartLowLabels::BelowPlot;
    let high = bare_chart().replaced(
        SHOWN_CATEGORY_AXIS,
        r#"<c:catAx><c:delete val="0"/><c:tickLblPos val="high"/>"#,
    );
    assert_eq!(
        axes_under(&high, DRAWN_AXES),
        Err(ChartReason::AxisNotShown)
    );
    let no_categories =
        bare_chart().replaced(SHOWN_CATEGORY_AXIS, r#"<c:catAx><c:delete val="1"/>"#);
    let cat_hidden = super::AxisForms {
        category_hidden: true,
        ..super::AxisForms::default()
    };
    assert_eq!(
        axes_under(&no_categories, DRAWN_AXES).map(|axes| axes.0),
        Ok(cat_hidden)
    );
    assert_eq!(
        axes_under(&no_categories, (Unknown, BelowPlot)),
        Err(ChartReason::AxisNotShown)
    );
    // tickLblPos="none" hides labels while keeping the value axis line and tick marks, and
    // the axis itself is not deleted.
    let val_none = bare_chart().replaced(
        SHOWN_VALUE_AXIS,
        r#"<c:valAx><c:delete val="0"/><c:tickLblPos val="none"/>"#,
    );
    let unlabeled = super::AxisForms {
        value_labels: super::ValueLabels::Hidden,
        ..deleted_value_form()
    };
    assert_eq!(
        axes_under(&val_none, DRAWN_AXES),
        Ok((unlabeled, true, true, true))
    );
    // Labels set to none keep their own size, whose line counts the units; a deleted axis
    // takes the category labels' size, since its text sets nothing.
    let large_values = |xml: &str| {
        xml.replaced(
            &format!("{}</c:valAx>", text(900)),
            &format!("{}</c:valAx>", text(2000)),
        )
    };
    let none_large = large_values(&val_none);
    let deleted_large = large_values(&bare_chart().replaced(SHOWN_VALUE_AXIS, DELETED_VALUE_AXIS));
    assert_eq!(
        columns_under(&none_large, DRAWN_AXES).map(|chart| chart.value_label_size),
        Ok(40)
    );
    assert_eq!(
        columns_under(&deleted_large, DRAWN_AXES).map(|chart| chart.value_label_size),
        Ok(18)
    );
    let cat_none = bare_chart().replaced(
        SHOWN_CATEGORY_AXIS,
        r#"<c:catAx><c:delete val="0"/><c:tickLblPos val="none"/>"#,
    );
    assert_eq!(
        axes_under(&cat_none, DRAWN_AXES).map(|axes| axes.0),
        Ok(cat_hidden)
    );
}

/// A pie of the points 1, 2 and 3 that starts 90 degrees clockwise from the top, with its
/// legend at the bottom: its first point in its own fill, the others in the series' fill;
/// `point` adds markup to the first point.
fn pie_chart(point: &str) -> String {
    let own = format!(
        r#"<c:dPt><c:idx val="0"/>{point}<c:spPr><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></c:spPr></c:dPt><c:val>"#
    );
    part(&format!(
        r#"<c:autoTitleDeleted val="1"/><c:plotArea><c:pieChart><c:varyColors val="1"/>{}<c:firstSliceAng val="90"/></c:pieChart></c:plotArea><c:legend><c:legendPos val="b"/>{}</c:legend>"#,
        series("accent1", &["1", "2", "3"]).replacen("<c:val>", &own, 1),
        text(900)
    ))
}

/// A 3-D pie of [`pie_chart`]'s points, with the chart's view `view` before its plot area.
fn pie_3d_chart(view: &str) -> String {
    pie_chart("")
        .replace("<c:plotArea>", &format!("{view}<c:plotArea>"))
        .replace("c:pieChart>", "c:pie3DChart>")
        .replace(r#"<c:firstSliceAng val="90"/>"#, "")
}

#[test]
fn reads_the_leader_lines_that_a_pies_labels_show() {
    use super::{LeaderLines, LineDash, MissingFlags};
    use crate::quirks::ChartPies;
    let labels = |inner: &str| {
        pie_chart("").replacen(
            "<c:val>",
            &format!(
                r#"<c:dLbls><c:dLblPos val="bestFit"/><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/>{inner}</c:dLbls><c:val>"#
            ),
            1,
        )
    };
    let leaders = |xml: &str, missing: MissingFlags| {
        let doc = parse(xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_pies(ChartPies::Inscribed);
        let mut reader = PartReader::new(&doc).with_missing_chart_flags(missing);
        let found = super::read(&mut reader, doc.root().unwrap(), rules).unwrap();
        let ChartGroup::Pie { leaders, .. } = found.columns.group else {
            panic!("not a pie");
        };
        leaders
    };
    let look = r#"<c:leaderLines><c:spPr><a:ln w="25400"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill><a:prstDash val="dash"/></a:ln></c:spPr></c:leaderLines>"#;
    let written = leaders(
        &labels(&format!(r#"<c:showLeaderLines val="1"/>{look}"#)),
        MissingFlags::Unknown,
    )
    .expect("shown");
    assert!(written.look.is_some());
    assert_eq!(written.dash, Some(LineDash::Dash));
    assert_eq!(
        leaders(
            &labels(r#"<c:showLeaderLines val="1"/>"#),
            MissingFlags::Unknown
        ),
        Some(Box::new(LeaderLines {
            look: None,
            dash: None
        }))
    );
    assert_eq!(
        leaders(
            &labels(&format!(r#"<c:showLeaderLines val="0"/>{look}"#)),
            MissingFlags::On
        ),
        None
    );
    // A flag that the part does not write reads as the target reads a missing chart flag.
    assert!(leaders(&labels(""), MissingFlags::On).is_some());
    assert_eq!(leaders(&labels(""), MissingFlags::Off), None);
}

#[test]
fn reads_a_3d_pie_with_its_view() {
    use crate::quirks::{ChartPies, ChartPies3D};
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_pies(ChartPies::Inscribed);
    let read = |xml: &str, pies_3d| {
        let doc = parse(xml);
        super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            rules.with_pies_3d(pies_3d),
        )
    };
    let xml = pie_3d_chart(
        r#"<c:view3D><c:rotX val="50"/><c:rotY val="45"/><c:perspective val="40"/></c:view3D>"#,
    );
    let found = read(&xml, ChartPies3D::Picture).unwrap();
    let ChartGroup::Pie {
        first_angle, view, ..
    } = found.columns.group
    else {
        panic!("not a pie");
    };
    assert_eq!(first_angle, 45);
    assert_eq!(
        view,
        Some(super::PieView {
            tilt: 50,
            field_of_view: 20
        })
    );
    // The default perspective, 30, is a field of view of 15 degrees.
    let found = read(
        &pie_3d_chart(r#"<c:view3D><c:rotX val="30"/></c:view3D>"#),
        ChartPies3D::Picture,
    );
    let ChartGroup::Pie { view, .. } = found.unwrap().columns.group else {
        panic!("not a pie");
    };
    assert_eq!(view.map(|view| view.field_of_view), Some(15));
    // Not on a target that draws no 3-D pie, nor from the side (present view3D without rotX).
    assert_eq!(
        read(&xml, ChartPies3D::Unknown).err(),
        Some(ChartReason::OtherGroup)
    );
    assert_eq!(
        read(&pie_3d_chart("<c:view3D/>"), ChartPies3D::Picture).err(),
        Some(ChartReason::OtherGroup)
    );
}

/// [`default_chart`] as clustered columns in 3-D without overlap, seen in `view`, with the
/// gap depth and the shape `group`, after the gap width, and `walls` before the plot area.
fn columns_3d_chart(view: &str, group: &str, walls: &str) -> String {
    default_chart("b", TITLE)
        .replace("<c:plotArea>", &format!("{view}{walls}<c:plotArea>"))
        .replace("c:barChart>", "c:bar3DChart>")
        .replace(r#"<c:overlap val="-27"/>"#, group)
}

#[test]
fn reads_a_missing_tilt_and_turn_of_3d_columns_as_the_saving_application_says() {
    use crate::properties::SavingApplication::{EarlyWord, Other};
    use crate::quirks::{ChartColumns3D, ChartMissingFlags, ChartViewAngles};
    let right = r#"<c:depthPercent val="100"/><c:rAngAx val="1"/>"#;
    let tilt_30 = format!(r#"<c:rotX val="30"/>{right}"#);
    let turn_40 = format!(r#"<c:rotY val="40"/>{right}"#);
    let without_values = format!("<c:rotX/><c:rotY/>{right}");
    // Turned 15 and 20, without c:rAngAx.
    let turned = r#"<c:rotX val="15"/><c:rotY val="20"/><c:depthPercent val="100"/>"#;
    let measured = (
        ChartViewAngles::BySavingApplication,
        ChartMissingFlags::BySavingApplication,
    );
    let unknown = (ChartViewAngles::Unknown, ChartMissingFlags::Unknown);
    // Word 2007 and earlier take the tilt 15 and the turn 20 for a missing value or one
    // without a value, and every other document 0. A missing c:rAngAx reads as a missing chart
    // flag: on in a later document, and off, in perspective, in an early one. The earlier
    // reading takes 0, and a missing c:rAngAx off, whatever saved the document.
    let cases = [
        (right, EarlyWord, measured, Some((15, 20))),
        (&tilt_30, EarlyWord, measured, Some((30, 20))),
        (&turn_40, EarlyWord, measured, Some((15, 40))),
        (&without_values, EarlyWord, measured, Some((15, 20))),
        (right, Other, measured, Some((0, 0))),
        (&tilt_30, Other, measured, Some((30, 0))),
        (&without_values, Other, measured, Some((0, 0))),
        (turned, Other, measured, Some((15, 20))),
        (turned, EarlyWord, measured, None),
        (right, EarlyWord, unknown, Some((0, 0))),
        (turned, Other, unknown, None),
    ];
    for (inside, saving, (angles, flags), expected) in cases {
        let xml = columns_3d_chart(&format!("<c:view3D>{inside}</c:view3D>"), "", "");
        let doc = parse(&xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_columns_3d(ChartColumns3D::Picture)
            .with_view_angles(angles)
            .with_missing_flags(flags)
            .with_saving_application(saving);
        let mut reader = PartReader::new(&doc).with_missing_chart_flags(rules.missing_flags());
        let group =
            super::read(&mut reader, doc.root().unwrap(), rules).map(|part| part.columns.group);
        let view = match group {
            Ok(ChartGroup::Columns3D { view, .. }) => Some((view.tilt, view.turn)),
            _ => None,
        };
        assert_eq!(view, expected, "{inside} in {saving:?}, {angles:?}");
    }
}

/// A view of right-angle axes, tilted 15 and turned 20 degrees, with columns as deep as wide.
const RIGHT_ANGLE_VIEW: &str = r#"<c:view3D><c:rotX val="15"/><c:rotY val="20"/><c:depthPercent val="100"/><c:rAngAx val="1"/></c:view3D>"#;

#[test]
fn reads_clustered_3d_columns_of_box_shape_seen_with_right_angle_axes() {
    use crate::quirks::ChartColumns3D;
    let read = |xml: &str, columns_3d| {
        let doc = parse(xml);
        super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
                .with_columns_3d(columns_3d),
        )
        .map(|part| part.columns.group)
    };
    let picture = |xml: &str| read(xml, ChartColumns3D::Picture);
    let boxes = r#"<c:gapDepth val="80"/><c:shape val="box"/>"#;
    let plain = r#"<c:floor><c:thickness val="0"/><c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr></c:floor><c:sideWall><c:thickness val="0"/></c:sideWall>"#;
    let xml = columns_3d_chart(RIGHT_ANGLE_VIEW, boxes, plain);
    let view = super::ColumnView {
        tilt: 15,
        turn: 20,
        depth: 100,
        height_percent: None,
    };
    let plain_walls = Box::new([
        super::WallLook::default(),
        super::WallLook::default(),
        super::WallLook::default(),
    ]);
    assert_eq!(
        picture(&xml),
        Ok(ChartGroup::Columns3D {
            horizontal: false,
            gap: 219,
            gap_depth: 80,
            stacking: super::BarStacking::Clustered,
            view,
            walls: plain_walls.clone(),
            shapes: vec![super::BarShape::Box; 2],
        })
    );
    // Without a gap depth, a shape or a depth, the defaults: 150, a box and 100.
    let defaults =
        r#"<c:view3D><c:rotX val="15"/><c:rotY val="20"/><c:rAngAx val="1"/></c:view3D>"#;
    assert_eq!(
        picture(&columns_3d_chart(defaults, "", "")),
        Ok(ChartGroup::Columns3D {
            horizontal: false,
            gap: 219,
            gap_depth: 150,
            stacking: super::BarStacking::Clustered,
            view,
            walls: plain_walls,
            shapes: vec![super::BarShape::Box; 2],
        })
    );
    // Not on a target that draws no 3-D columns, and not in the forms that it has not measured.
    let other = Err(ChartReason::OtherGroup);
    assert_eq!(read(&xml, ChartColumns3D::Unknown), other);
    for (old, new) in [
        (r#"<c:rAngAx val="1"/>"#, r#"<c:rAngAx val="0"/>"#),
        (r#"<c:rotX val="15"/>"#, r#"<c:rotX val="-15"/>"#),
        (r#"<c:rotY val="20"/>"#, r#"<c:rotY val="200"/>"#),
        (
            r#"<c:rAngAx val="1"/>"#,
            r#"<c:rAngAx val="1"/><c:hPercent val="600"/>"#,
        ),
        (
            r#"<c:grouping val="clustered"/>"#,
            r#"<c:grouping val="standard"/>"#,
        ),
        (r#"<c:barDir val="col"/>"#, r#"<c:barDir val="bar"/>"#),
        (
            "<c:sideWall><c:thickness val=\"0\"/></c:sideWall>",
            r"<c:sideWall><c:spPr><a:gradFill><a:gsLst/></a:gradFill></c:spPr></c:sideWall>",
        ),
        (
            r"<a:ln><a:noFill/></a:ln>",
            r#"<a:ln><a:solidFill><a:srgbClr val="000000"/></a:solidFill><a:prstDash val="dash"/></a:ln>"#,
        ),
        (r"<a:ln><a:noFill/></a:ln>", r#"<a:ln w="9525"/>"#),
    ] {
        assert_eq!(picture(&xml.replaced(old, new)), other, "{new}");
    }
    assert_eq!(
        picture(&columns_3d_chart(
            RIGHT_ANGLE_VIEW,
            r#"<c:overlap val="-27"/>"#,
            plain
        )),
        other
    );
}

#[test]
fn reads_the_shape_of_each_series_of_3d_columns_and_draws_shapes_in_clustered_columns() {
    use crate::quirks::ChartColumns3D;
    use crate::reader::settings::PlotRules;
    let group = |xml: &str, rules: PlotRules| {
        let doc = parse(xml);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .map(|part| part.columns.group)
    };
    let picture =
        PlotRules::with_area(ChartPlotArea::FontLines).with_columns_3d(ChartColumns3D::Picture);
    let shapes_of = |xml: &str| match group(xml, picture) {
        Ok(ChartGroup::Columns3D { shapes, .. }) => Some(shapes),
        _ => None,
    };
    let xml = columns_3d_chart(
        RIGHT_ANGLE_VIEW,
        r#"<c:gapDepth val="80"/><c:shape val="box"/>"#,
        "",
    );
    let cylinders = xml.replaced(r#"<c:shape val="box"/>"#, r#"<c:shape val="cylinder"/>"#);
    // The group's shape for each series, and a series' own shape before it.
    assert_eq!(
        shapes_of(&cylinders),
        Some(vec![super::BarShape::Cylinder; 2])
    );
    assert_eq!(
        shapes_of(&cylinders.replaced(
            FIRST_FILL,
            &format!("{FIRST_FILL}<c:shape val=\"pyramidToMax\"/>")
        )),
        Some(vec![
            super::BarShape::PyramidToMax,
            super::BarShape::Cylinder
        ])
    );
    assert_eq!(
        shapes_of(&xml.replaced(FIRST_FILL, &format!("{FIRST_FILL}<c:shape val=\"cone\"/>"))),
        Some(vec![super::BarShape::Cone, super::BarShape::Box])
    );
    // Not on a target that draws no 3-D columns.
    let other = Err(ChartReason::OtherGroup);
    let unknown =
        PlotRules::with_area(ChartPlotArea::FontLines).with_columns_3d(ChartColumns3D::Unknown);
    assert_eq!(group(&cylinders, unknown), other);
    // Box columns are drawn as horizontal bars and stacked on a target that draws those, and
    // shapes other than boxes in clustered upright columns only.
    let all = picture
        .with_horizontal_bars(crate::quirks::ChartHorizontalBars::Turned)
        .with_stacked_bars(crate::quirks::ChartStackedBars::Stacked);
    for (old, new) in [
        (r#"<c:barDir val="col"/>"#, r#"<c:barDir val="bar"/>"#),
        (
            r#"<c:grouping val="clustered"/>"#,
            r#"<c:grouping val="stacked"/>"#,
        ),
    ] {
        assert!(group(&xml.replaced(old, new), all).is_ok(), "{new}");
        assert_eq!(group(&cylinders.replaced(old, new), all), other, "{new}");
    }
}

#[test]
fn reads_orthographic_and_omitted_view3d_on_3d_pies() {
    use crate::quirks::ChartPies3D;

    let read_view = |view_xml: &str| {
        let xml = pie_chart("")
            .replace("c:pieChart>", "c:pie3DChart>")
            .replace("<c:plotArea>", &format!("{view_xml}<c:plotArea>"));
        let doc = parse(&xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_pies_3d(ChartPies3D::Picture);
        let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
        match part.columns.group {
            ChartGroup::Pie { view, .. } => view,
            _ => None,
        }
    };
    assert_eq!(
        (
            read_view(""),
            read_view(
                r#"<c:view3D><c:rotX val="30"/><c:rAngAx val="0"/><c:perspective val="0"/></c:view3D>"#,
            ),
            read_view(
                r#"<c:view3D><c:rotX val="30"/><c:rAngAx val="1"/><c:perspective val="0"/></c:view3D>"#,
            ),
        ),
        (
            Some(super::PieView {
                tilt: 15,
                field_of_view: 15,
            }),
            Some(super::PieView {
                tilt: 30,
                field_of_view: 0,
            }),
            Some(super::PieView {
                tilt: 30,
                field_of_view: 15,
            }),
        )
    );
}

/// The part that a target whose quirk `ChartPies` is `pies` draws of the chart `xml`, with the
/// plot area of the font's lines.
fn pie_part(xml: &str, pies: crate::quirks::ChartPies) -> Result<Part, ChartReason> {
    let doc = parse(xml);
    super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines).with_pies(pies),
    )
}

#[test]
fn reads_a_pie_with_the_fill_of_each_point() {
    use crate::quirks::ChartPies;
    let found = pie_part(&pie_chart(""), ChartPies::Inscribed).unwrap();
    let ChartGroup::Pie {
        first_angle,
        view,
        fills,
        outlines,
        labels,
        explosion,
        leaders: _,
    } = &found.columns.group
    else {
        panic!("not a pie");
    };
    assert_eq!(
        (*labels, *first_angle, *view),
        (PieLabelPlace::Center, 90, None)
    );
    assert_eq!(outlines.len(), 3);
    assert_eq!(
        (explosion.series, explosion.slices.as_slice()),
        (0, [0, 0, 0].as_slice())
    );
    assert_eq!(fills.len(), 3);
    assert_ne!(fills[0], fills[1]);
    assert_eq!(fills[1], fills[2]);
    assert_eq!(
        Some(&fills[0]),
        found.columns.series[0]
            .fill
            .color()
            .cloned()
            .map(super::SliceFill::Color)
            .as_ref()
    );
}

#[test]
fn leaves_out_a_pie_that_the_target_does_not_draw_or_that_pulls_out_or_labels() {
    use crate::quirks::ChartPies;
    assert_eq!(
        pie_part(&pie_chart(""), ChartPies::Unknown).err(),
        Some(ChartReason::OtherGroup)
    );
    assert_eq!(
        pie_part(
            &pie_chart(r#"<c:explosion val="12"/>"#),
            ChartPies::Inscribed
        )
        .err(),
        Some(ChartReason::PieExplosion)
    );
    assert_eq!(
        pie_part(
            &labeled_pie(r#"<c:dLblPos val="l"/>"#, "showVal"),
            ChartPies::Inscribed
        )
        .err(),
        Some(ChartReason::PieLabels)
    );
}

#[test]
fn resolves_mixed_per_point_pie_label_positions() {
    use crate::quirks::ChartPies;
    let place_of = |extra: &str| {
        pie_part(&labeled_pie(extra, "showVal"), ChartPies::Inscribed).map(|found| {
            let ChartGroup::Pie { labels, .. } = found.columns.group else {
                panic!("not a pie");
            };
            labels
        })
    };
    let pt_bf =
        r#"<c:dLbl><c:idx val="0"/><c:dLblPos val="bestFit"/><c:showVal val="1"/></c:dLbl>"#;
    let pt_ctr = r#"<c:dLbl><c:idx val="1"/><c:dLblPos val="ctr"/><c:showVal val="1"/></c:dLbl>"#;
    let pt_bad = r#"<c:dLbl><c:idx val="0"/><c:dLblPos val="l"/><c:showVal val="1"/></c:dLbl>"#;
    let pt_del = r#"<c:dLbl><c:idx val="0"/><c:delete val="1"/><c:dLblPos val="ctr"/></c:dLbl>"#;
    assert_eq!(
        [
            place_of(&format!(r#"{pt_bf}<c:dLblPos val="outEnd"/>"#)),
            place_of(pt_bf),
            place_of(&format!(r#"{pt_bf}<c:dLblPos val="ctr"/>"#)),
            place_of(&format!(r#"{pt_ctr}<c:dLblPos val="outEnd"/>"#)),
            place_of(&format!(r#"{pt_del}<c:dLblPos val="outEnd"/>"#)),
            place_of(&format!(r#"{pt_bad}<c:dLblPos val="outEnd"/>"#)),
        ],
        [
            Ok(PieLabelPlace::BestFit),
            Ok(PieLabelPlace::BestFit),
            Ok(PieLabelPlace::Center),
            Ok(PieLabelPlace::Center),
            Ok(PieLabelPlace::OuterEnd),
            Err(ChartReason::PieLabels),
        ]
    );
}

#[test]
fn colors_bare_bars_with_omitted_or_on_vary_colors_under_varied_rule() {
    use crate::quirks::{ChartBarVaryColors, ChartStyleLook};
    use crate::reader::settings::PlotRules;
    use f_office_drawingml::color::{DrawColor, SchemeSlot};
    let read = |xml: &str, mode| {
        let doc = parse(xml);
        let rules = PlotRules::with_area(ChartPlotArea::FontLines)
            .with_style_look(ChartStyleLook::StyleTwo)
            .with_bar_vary_colors(mode);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
    };
    let multi = bare_chart().replaced(r#"<c:varyColors val="0"/>"#, "");
    assert_eq!(
        read(&multi, ChartBarVaryColors::Unknown).err(),
        Some(ChartReason::SeriesFill)
    );
    let multi_part = read(&multi, ChartBarVaryColors::Varied).unwrap();
    let multi_fills: Vec<_> = multi_part
        .columns
        .series
        .iter()
        .map(|s| s.fill.clone())
        .collect();
    assert_eq!(
        multi_fills,
        [SchemeSlot::Accent1, SchemeSlot::Accent2]
            .map(|slot| SeriesFill::Color(DrawColor::scheme(slot)))
    );
    let single = part(
        r#"<c:autoTitleDeleted val="1"/><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:order val="0"/><c:dPt><c:idx val="1"/><c:spPr><a:solidFill><a:schemeClr val="accent6"/></a:solidFill></c:spPr></c:dPt><c:val><c:numRef><c:numCache><c:ptCount val="3"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt><c:pt idx="2"><c:v>3</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:barChart><c:catAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:crossAx val="1"/></c:valAx></c:plotArea>"#,
    );
    let single_part = read(&single, ChartBarVaryColors::Varied).unwrap();
    assert_eq!(
        single_part.columns.series[0].fill,
        SeriesFill::Points(vec![
            DrawColor::scheme(SchemeSlot::Accent1),
            DrawColor::scheme(SchemeSlot::Accent6),
            DrawColor::scheme(SchemeSlot::Accent3),
        ])
    );
}

#[test]
fn a_point_label_takes_its_labels_separator_and_format_where_the_target_says_so() {
    use crate::chart::{PercentMode, PointLabelOverride};
    use crate::quirks::{ChartLabelFormats, ChartPies, ChartPointLabels};
    let point = r#"<c:dLbl><c:idx val="0"/><c:dLblPos val="ctr"/><c:showLegendKey val="0"/><c:showVal val="0"/><c:showCatName val="1"/><c:showSerName val="0"/><c:showPercent val="1"/><c:showBubbleSize val="0"/></c:dLbl>"#;
    let labels = format!(
        r#"{point}<c:numFmt formatCode="0.00%" sourceLinked="0"/><c:dLblPos val="ctr"/><c:showCatName val="1"/>"#
    );
    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let text_of = |mode| {
        let doc = parse(&labeled_pie(&labels, "showPercent"));
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_pies(ChartPies::Inscribed)
            .with_label_formats(ChartLabelFormats::Codes, Some(separators))
            .with_point_labels(mode);
        let found = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
        let SeriesLabels::Values(text) = &found.columns.series[0].labels else {
            panic!("labels not drawn");
        };
        let Some((0, PointLabelOverride::Custom(spec))) = text.point_overrides.first() else {
            panic!("no point label");
        };
        (
            spec.label.parts.effective_separator().to_owned(),
            matches!(spec.label.parts.percent, PercentMode::Format(_)),
        )
    };
    assert_eq!(text_of(ChartPointLabels::Unknown), (", ".to_owned(), false));
    assert_eq!(
        text_of(ChartPointLabels::FromLabels),
        ("\n".to_owned(), true)
    );
}

#[test]
fn data_labels_take_the_bold_and_italic_of_their_text() {
    use crate::chart::PointLabelOverride;
    use crate::quirks::ChartPies;
    let run = |b: &str, i: &str| {
        format!(
            r#"<c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr b="{b}" i="{i}"/></a:pPr><a:endParaRPr lang="en-US"/></a:p></c:txPr>"#
        )
    };
    let shown = r#"<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/>"#;
    let labels = format!(
        r#"<c:dLbl><c:idx val="1"/>{}<c:dLblPos val="ctr"/>{shown}</c:dLbl><c:dLbl><c:idx val="2"/><c:dLblPos val="ctr"/>{shown}</c:dLbl>{}<c:dLblPos val="ctr"/>"#,
        run("0", "1"),
        run("1", "0")
    );
    let found = pie_part(&labeled_pie(&labels, "showVal"), ChartPies::Inscribed).unwrap();
    let SeriesLabels::Values(text) = &found.columns.series[0].labels else {
        panic!("labels not drawn");
    };
    let styles: Vec<(bool, bool)> = text
        .point_overrides
        .iter()
        .filter_map(|(_, item)| match item {
            PointLabelOverride::Custom(spec) => Some((spec.label.bold, spec.label.italic)),
            PointLabelOverride::Deleted => None,
        })
        .collect();
    assert_eq!((text.bold, text.italic), (true, false));
    assert_eq!(styles, [(false, true), (true, false)]);
}

#[test]
fn reads_pulled_out_pie_slices_when_target_draws_pie_explosion() {
    use crate::quirks::{ChartPieExplosion, ChartPies};
    let read = |extra: &str, mode| {
        let xml = pie_chart("").replacen("<c:val>", &format!("{extra}<c:val>"), 1);
        let doc = parse(&xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_pies(ChartPies::Inscribed)
            .with_pie_explosion(mode);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
    };
    let mixed = r#"<c:explosion val="15"/><c:dPt><c:idx val="0"/><c:explosion val="40"/></c:dPt><c:dPt><c:idx val="2"/><c:explosion val="0"/></c:dPt>"#;
    assert_eq!(
        read(mixed, ChartPieExplosion::Unknown).err(),
        Some(ChartReason::PieExplosion)
    );
    let found = read(mixed, ChartPieExplosion::PulledOut).unwrap();
    let ChartGroup::Pie { explosion, .. } = found.columns.group else {
        panic!("not a pie");
    };
    assert_eq!(explosion.series, 15);
    assert_eq!(explosion.slices, vec![40, 15, 0]);
}

#[test]
fn takes_each_slice_outline_from_its_point_or_else_from_its_series() {
    use crate::chart::LineJoin;
    use crate::quirks::{ChartPies, ChartStyleLook};
    use crate::reader::settings::PlotRules;
    let read = |xml: &str| {
        let doc = parse(xml);
        let rules = PlotRules::with_area(ChartPlotArea::FontLines)
            .with_pies(ChartPies::Inscribed)
            .with_style_look(ChartStyleLook::StyleTwo);
        let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
        let ChartGroup::Pie { outlines, .. } = part.columns.group else {
            panic!("not a pie");
        };
        outlines
            .into_iter()
            .map(|outline| {
                outline.map(|outline| (outline.join, outline.dashed, outline.solid_fill))
            })
            .collect::<Vec<_>>()
    };
    let line = |inner: &str| {
        format!(
            r#"<c:spPr><a:ln w="25400"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill>{inner}</a:ln></c:spPr>"#
        )
    };
    let point =
        |index: usize, props: &str| format!(r#"<c:dPt><c:idx val="{index}"/>{props}</c:dPt>"#);
    // The series writes a mitered line; the first point a round one of its own, the second
    // only a fill, the third a dashed line, the fourth a line of no fill, the fifth a line
    // without a fill element, and the sixth nothing, so that it takes the series'.
    let points = [
        line(r#"<a:miter lim="800000"/>"#),
        point(0, &line("<a:round/>")),
        point(
            1,
            r#"<c:spPr><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></c:spPr>"#,
        ),
        point(2, &line(r#"<a:prstDash val="dash"/>"#)),
        point(3, r#"<c:spPr><a:ln w="25400"><a:noFill/></a:ln></c:spPr>"#),
        point(4, r#"<c:spPr><a:ln w="25400"/></c:spPr>"#),
    ]
    .concat();
    assert_eq!(
        read(&bare_pie(6, "", &points)),
        vec![
            Some((LineJoin::Round, false, true)),
            None,
            Some((LineJoin::Unwritten, true, true)),
            None,
            Some((LineJoin::Unwritten, false, false)),
            Some((LineJoin::Miter, false, true)),
        ]
    );
    // Without a line of the series, a point without its own has none.
    assert_eq!(
        read(&bare_pie(2, "", &point(1, &line("")))),
        vec![None, Some((LineJoin::Unwritten, false, true))]
    );
}

/// A pie of `count` points whose series and points name no fill, with `vary` before its
/// series, such as `<c:varyColors val="0"/>`, and `point` as a point of its series.
fn bare_pie(count: usize, vary: &str, point: &str) -> String {
    let values: Vec<String> = (1..=count).map(|v| v.to_string()).collect();
    let values: Vec<&str> = values.iter().map(String::as_str).collect();
    let series = series("accent1", &values).replaced(
        r#"<c:spPr><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></c:spPr>"#,
        point,
    );
    part(&format!(
        r#"<c:autoTitleDeleted val="1"/><c:plotArea><c:pieChart>{vary}{series}<c:firstSliceAng val="0"/></c:pieChart></c:plotArea>"#
    ))
}

#[test]
fn gives_the_slices_without_fills_the_style_colors_where_the_target_draws_the_style_look() {
    use crate::quirks::{ChartPies, ChartStyleLook};
    use crate::reader::settings::PlotRules;
    use f_office_drawingml::color::{DrawColor, SchemeSlot};
    let read = |xml: &str, look| {
        let doc = parse(xml);
        let rules = PlotRules::with_area(ChartPlotArea::FontLines)
            .with_pies(ChartPies::Inscribed)
            .with_style_look(look);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).map(|part| {
            let ChartGroup::Pie { fills, .. } = part.columns.group else {
                panic!("not a pie");
            };
            fills
        })
    };
    let accents = [
        SchemeSlot::Accent1,
        SchemeSlot::Accent2,
        SchemeSlot::Accent3,
    ];
    let varied = read(
        &bare_pie(3, r#"<c:varyColors val="1"/>"#, ""),
        ChartStyleLook::StyleTwo,
    );
    assert_eq!(
        varied,
        Ok(accents
            .map(|slot| super::SliceFill::Color(DrawColor::scheme(slot)))
            .to_vec())
    );
    // Varied colors when the group does not write them, the series' color when it writes off.
    assert_eq!(read(&bare_pie(3, "", ""), ChartStyleLook::StyleTwo), varied);
    assert_eq!(
        read(
            &bare_pie(3, r#"<c:varyColors val="0"/>"#, ""),
            ChartStyleLook::StyleTwo
        ),
        Ok(vec![
            super::SliceFill::Color(DrawColor::scheme(
                SchemeSlot::Accent1
            ));
            3
        ])
    );
    // Six points use the first tier of the 2-cycle ramp (shade 76%).
    let six = read(&bare_pie(6, "", ""), ChartStyleLook::StyleTwo).unwrap();
    assert_eq!(
        six[5],
        super::SliceFill::Color(DrawColor::scheme(SchemeSlot::Accent6).shaded(76_000))
    );
    // Not without the style look, nor for a point that names another fill.
    assert_eq!(
        read(&bare_pie(3, "", ""), ChartStyleLook::Unknown).err(),
        Some(ChartReason::SeriesFill)
    );
    let gradient = r#"<c:dPt><c:idx val="1"/><c:spPr><a:gradFill/></c:spPr></c:dPt>"#;
    assert_eq!(
        read(&bare_pie(3, "", gradient), ChartStyleLook::StyleTwo).err(),
        Some(ChartReason::SeriesFill)
    );
}

#[test]
fn draws_a_pie_chart_area_without_properties_in_the_style_look() {
    use crate::quirks::{ChartPies, ChartStyleLook};
    use crate::reader::settings::PlotRules;
    use f_office_drawingml::color::{DrawColor, SchemeSlot};
    let bare_area = bare_pie(3, "", "").replaced(
        r#"<c:spPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill></c:spPr></c:chartSpace>"#,
        "</c:chartSpace>",
    );
    let doc = parse(&bare_area);
    let rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_pies(ChartPies::Inscribed)
        .with_style_look(ChartStyleLook::StyleTwo);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
    let color = DrawColor::scheme(SchemeSlot::Dark1).tinted(crate::params::CHART_STYLE_LINE_TINT);
    assert_eq!(
        part.area,
        f_office_drawingml::shape::ShapeLook::in_line_style(
            f_office_drawingml::shape::Geometry::Rect,
            Some(DrawColor::scheme(SchemeSlot::Light1)),
            (color, 1)
        )
    );
}

/// [`pie_chart`] with data labels of the group that show `shown` at the position that
/// `position` writes.
fn labeled_pie(position: &str, shown: &str) -> String {
    pie_chart("").replaced_all(
        "<c:firstSliceAng",
        &format!(r#"<c:dLbls>{position}<c:{shown} val="1"/></c:dLbls><c:firstSliceAng"#),
    )
}

#[test]
fn reads_where_the_data_labels_of_a_pie_stand() {
    use crate::quirks::ChartPies;
    let read = |position: &str, shown: &str| {
        let found = pie_part(&labeled_pie(position, shown), ChartPies::Inscribed).unwrap();
        let ChartGroup::Pie { labels: place, .. } = found.columns.group else {
            panic!("not a pie");
        };
        let labels = &found.columns.series[0].labels;
        (
            place,
            matches!(labels, SeriesLabels::Values(_)),
            matches!(labels, SeriesLabels::Other),
        )
    };
    // Values at the center, the inner end and the outer end are drawn; only those at the
    // outer end make the circle smaller.
    for (position, place) in [
        ("ctr", PieLabelPlace::Center),
        ("inEnd", PieLabelPlace::InnerEnd),
        ("outEnd", PieLabelPlace::OuterEnd),
    ] {
        let written = format!(r#"<c:dLblPos val="{position}"/>"#);
        assert_eq!(read(&written, "showVal"), (place, true, false));
    }
    // At the default position and the best fit the circle is smaller; the reader passes them
    // through so moved points can draw in layout while unmoved points fail closed in layout.
    for position in ["", r#"<c:dLblPos val="bestFit"/>"#] {
        assert_eq!(
            read(position, "showVal"),
            (PieLabelPlace::BestFit, true, false)
        );
    }
    // Percentages at the center keep the largest circle and are drawn.
    assert_eq!(
        read(r#"<c:dLblPos val="ctr"/>"#, "showPercent"),
        (PieLabelPlace::Center, true, false)
    );
    // Bubble size at the center keeps the largest circle and is not drawn.
    assert_eq!(
        read(r#"<c:dLblPos val="ctr"/>"#, "showBubbleSize"),
        (PieLabelPlace::Center, false, true)
    );
}

#[test]
fn reads_the_box_of_a_legends_manual_layout_in_the_edge_mode() {
    let read = |layout: &str| {
        let chart = default_chart("b", TITLE).replaced_all(
            r#"<c:legendPos val="b"/>"#,
            &format!(r#"<c:legendPos val="b"/><c:layout>{layout}</c:layout>"#),
        );
        let doc = parse(&chart);
        read_on(
            ChartPlotArea::FontLines,
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
        )
        .unwrap()
        .columns
        .legend_box
    };
    let part = |digits| Decimal {
        digits,
        exponent: -2,
    };
    assert_eq!(
        read(
            r#"<c:manualLayout><c:xMode val="edge"/><c:yMode val="edge"/><c:x val="0.7"/><c:y val="0.1"/><c:w val="0.25"/><c:h val="0.8"/></c:manualLayout>"#
        ),
        LegendBox::Manual(LayoutBox {
            x: Decimal {
                digits: 7,
                exponent: -1
            },
            y: Decimal {
                digits: 1,
                exponent: -1
            },
            w: part(25),
            h: Decimal {
                digits: 8,
                exponent: -1
            },
        })
    );
    // A layout that moves the legend from its automatic place, and one without its size.
    assert_eq!(
        read(r#"<c:manualLayout><c:x val="0.1"/><c:y val="0.1"/></c:manualLayout>"#),
        LegendBox::Other
    );
    assert_eq!(read(""), LegendBox::Automatic);
}

/// An axis title as Word writes it: the text body `body`, the run properties `run` in the
/// paragraph's default run and in its one run, the text `text`, and no overlay.
fn axis_title(body: &str, run: &str, text: &str) -> String {
    format!(
        r#"<c:title><c:tx><c:rich>{body}<a:lstStyle/><a:p><a:pPr><a:defRPr {run}/></a:pPr><a:r><a:rPr lang="en-US" {run}/><a:t>{text}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title>"#
    )
}

/// The text body of an axis title that reads upward, as Word writes it.
const UPWARD_BODY: &str = r#"<a:bodyPr rot="-5400000" vert="horz"/>"#;

/// The text body of an upright axis title, as Word writes it.
const UPRIGHT_BODY: &str = r#"<a:bodyPr rot="0" vert="horz"/>"#;

/// An axis title's size, line and bold, as [`axis_titles_under`] gives them.
type TitleSummary = Option<(i64, String, bool)>;

/// The axis titles of the chart `xml` under the plot rules of the font's lines in the style look
/// with the quirk `ChartAxisTitles` at `titles`: the value axis' title and the category axis' title, or `None`
/// for titles that F-Office does not draw; or why the chart is left out.
fn axis_titles_under(
    xml: &str,
    titles: crate::quirks::ChartAxisTitles,
) -> Result<Option<[TitleSummary; 2]>, ChartReason> {
    use crate::quirks::{ChartDeletedAxis, ChartHorizontalBars, ChartStyleLook};
    let doc = parse(xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_horizontal_bars(ChartHorizontalBars::Turned)
        .with_deleted_axis(ChartDeletedAxis::PlotRoom)
        .with_axis_titles(titles);
    let columns = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)?.columns;
    let summary = |title: Option<Box<super::AxisTitle>>| {
        title.map(|title| (title.size, title.text.lines.concat(), title.text.bold))
    };
    Ok(match columns.axis_titles {
        super::AxisTitles::Drawn { value, category } => Some([summary(value), summary(category)]),
        super::AxisTitles::Other => None,
    })
}

#[test]
fn draws_axis_titles_of_one_line_at_the_automatic_place_where_the_target_does() {
    use crate::quirks::ChartAxisTitles::{BesidePlot, Unknown};
    let default = default_chart("b", TITLE);
    let run = r#"sz="1000" b="0""#;
    let value_title = axis_title(UPWARD_BODY, run, "Amount");
    let value = with(&default, "<c:valAx>", &value_title);
    let both = with(
        &value,
        CATEGORY_AXIS,
        &axis_title(UPRIGHT_BODY, r#"sz="1200" b="1""#, "Quarter"),
    );
    let drawn = |size, text: &str, bold| Some((size, text.to_owned(), bold));
    assert_eq!(
        axis_titles_under(&value, BesidePlot),
        Ok(Some([drawn(20, "Amount", false), None]))
    );
    assert_eq!(
        axis_titles_under(&both, BesidePlot),
        Ok(Some([
            drawn(20, "Amount", false),
            drawn(24, "Quarter", true)
        ]))
    );
    assert_eq!(
        axis_titles_under(&with(&line_chart(), "<c:valAx>", &value_title), BesidePlot),
        Ok(Some([drawn(20, "Amount", false), None]))
    );
    // The earlier rule: the plot area of Word's default chart, without the title.
    assert_eq!(axis_titles_under(&value, Unknown), Ok(None));
    // A body that writes no turn, and a title that writes no size and no bold: the chart
    // text's size, and bold.
    let unturned = with(
        &default,
        "<c:valAx>",
        &axis_title("<a:bodyPr/>", "", "Amount"),
    );
    assert_eq!(
        axis_titles_under(&unturned, BesidePlot),
        Ok(Some([drawn(20, "Amount", true), None]))
    );
    for (name, title) in [
        ("upright", axis_title(UPRIGHT_BODY, run, "Amount")),
        (
            "vertical",
            axis_title(r#"<a:bodyPr vert="vert"/>"#, run, "Amount"),
        ),
        ("empty", axis_title(UPWARD_BODY, run, "")),
        (
            "no text",
            r#"<c:title><c:overlay val="0"/></c:title>"#.to_owned(),
        ),
    ] {
        let xml = with(&default, "<c:valAx>", &title);
        assert_eq!(axis_titles_under(&xml, BesidePlot), Ok(None), "{name}");
    }
}

#[test]
fn reads_overlay_axis_title_with_flag_and_text() {
    use crate::quirks::ChartAxisTitles::BesidePlot;
    let default = default_chart("b", TITLE);
    let value_title = axis_title(UPWARD_BODY, r#"sz="1000" b="0""#, "Amount");
    let overlay_xml = with(
        &default,
        "<c:valAx>",
        &value_title.replaced(r#"<c:overlay val="0"/>"#, r#"<c:overlay val="1"/>"#),
    );
    let doc = parse(&overlay_xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_axis_titles(BesidePlot);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
    let crate::chart::AxisTitles::Drawn { value, .. } = part.columns.axis_titles else {
        panic!("expected drawn overlay axis title");
    };
    let value = value.unwrap();
    assert!(value.overlay);
    assert_eq!(value.text.lines, ["Amount"]);
}

#[test]
fn reads_manual_layout_axis_titles() {
    use crate::quirks::ChartAxisTitles::BesidePlot;
    let default = default_chart("b", TITLE);
    let value_title = axis_title(UPWARD_BODY, r#"sz="1000" b="0""#, "Amount");
    let manual = r#"</c:tx><c:layout><c:manualLayout><c:xMode val="edge"/><c:yMode val="edge"/><c:x val="0.01"/><c:y val="0.3"/></c:manualLayout></c:layout>"#;
    let xml = with(
        &default,
        "<c:valAx>",
        &value_title.replaced("</c:tx>", manual),
    );
    assert_eq!(
        axis_titles_under(&xml, BesidePlot),
        Ok(Some([Some((20, "Amount".to_owned(), false)), None]))
    );
}

#[test]
fn leaves_out_the_axis_titles_of_charts_whose_form_takes_none() {
    use crate::quirks::ChartAxisTitles::BesidePlot;
    let value_title = axis_title(UPWARD_BODY, r#"sz="1000" b="0""#, "Amount");
    // A deleted value axis, which the default chart's rule places without the title.
    let deleted = with(&deleted_value_chart(), DELETED_VALUE_AXIS, &value_title);
    assert_eq!(axis_titles_under(&deleted, BesidePlot), Ok(None));
    // A legend at the left draws its axis titles; horizontal bars reject an upward valAx title.
    let named =
        default_chart("l", TITLE).replaced_all("<c:ser>", "<c:ser><c:tx><c:v>S</c:v></c:tx>");
    let left = with(&named, "<c:valAx>", &value_title);
    assert!(matches!(
        axis_titles_under(&left, BesidePlot),
        Ok(Some([Some(_), None]))
    ));
    let rows = with(&default_chart("b", TITLE), "<c:valAx>", &value_title)
        .replaced(r#"barDir val="col""#, r#"barDir val="bar""#);
    assert_eq!(
        axis_titles_under(&rows, BesidePlot),
        Err(ChartReason::AxisTitle)
    );
    // Horizontal bars take an upright title on valAx (bottom) and upward on catAx (left).
    let upright = axis_title(UPRIGHT_BODY, r#"sz="1000" b="0""#, "Amount");
    let hbar_ok = with(&default_chart("b", TITLE), "<c:valAx>", &upright)
        .replaced(r#"barDir val="col""#, r#"barDir val="bar""#);
    assert!(matches!(
        axis_titles_under(&hbar_ok, BesidePlot),
        Ok(Some([Some(_), None]))
    ));
}

#[test]
fn reads_blank_points_and_categories_as_displayed() {
    use crate::quirks::ChartBlankPoints::{AsDisplayed, Unknown};
    use crate::reader::settings::PlotRules;
    let read_blanks = |xml: &str, blank_points| {
        let doc = parse(xml);
        let rules = PlotRules::with_area(ChartPlotArea::FontLines).with_blank_points(blank_points);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .map(|found| found.columns)
    };
    let gap_series = r#"<c:ser><c:spPr><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></c:spPr><c:cat><c:strRef><c:strCache><c:ptCount val="3"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="2"><c:v>C</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache><c:ptCount val="3"/><c:pt idx="0"><c:v>4.3</c:v></c:pt><c:pt idx="2"><c:v>2.5</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>"#;
    let second = series("accent2", &["2.4", "1.8", "4.4"]);
    let uncached = r#"<c:ser><c:spPr><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></c:spPr><c:val><c:numRef><c:f>Sheet1!$C$2:$C$4</c:f></c:numRef></c:val></c:ser>"#;
    let orig = format!(
        "{}{}",
        series("accent1", &["4.3", "2.5"]),
        series("accent2", &["2.4", "4.4"])
    );
    let base = default_chart("b", TITLE).replaced(&orig, &format!("{gap_series}{second}"));
    let as_gap = base.replaced("<c:plotArea>", r#"<c:dispBlanksAs val="gap"/><c:plotArea>"#);
    let as_zero = base.replaced(
        "<c:plotArea>",
        r#"<c:dispBlanksAs val="zero"/><c:plotArea>"#,
    );
    let as_span = base.replaced(
        "<c:plotArea>",
        r#"<c:dispBlanksAs val="span"/><c:plotArea>"#,
    );
    let with_uncached = default_chart("b", TITLE)
        .replaced(&orig, &format!("{gap_series}{uncached}"))
        .replaced("<c:plotArea>", r#"<c:dispBlanksAs val="gap"/><c:plotArea>"#);
    assert_eq!(
        read_blanks(&as_gap, Unknown),
        Err(ChartReason::SeriesValues)
    );
    let columns = read_blanks(&as_gap, AsDisplayed).unwrap();
    assert_eq!(
        columns.series[0].values,
        vec![
            Some(Decimal::parse("4.3").unwrap()),
            None,
            Some(Decimal::parse("2.5").unwrap()),
        ]
    );
    assert_eq!(
        columns.category_names,
        Some(vec!["A".to_owned(), String::new(), "C".to_owned()])
    );
    // `zero` and an omitted `c:dispBlanksAs` turn every blank point into zero.
    for xml in [&as_zero, &base] {
        let zeroed = read_blanks(xml, AsDisplayed).unwrap();
        assert_eq!(
            zeroed.series[0].values,
            vec![
                Some(Decimal::parse("4.3").unwrap()),
                Some(Decimal::ZERO),
                Some(Decimal::parse("2.5").unwrap()),
            ]
        );
    }
    // `span` is not drawn yet, while a series without a cache is omitted.
    assert_eq!(
        read_blanks(&as_span, AsDisplayed),
        Err(ChartReason::SeriesValues)
    );
    let omitted = read_blanks(&with_uncached, AsDisplayed).unwrap();
    assert_eq!(omitted.series.len(), 1);
}

#[test]
fn counts_the_categories_by_the_values_whatever_the_names_count() {
    use crate::quirks::ChartBlankPoints::{AsDisplayed, Unknown};
    use crate::reader::settings::PlotRules;
    use std::fmt::Write as _;
    let names_of = |xml: &str, blank_points| {
        let doc = parse(xml);
        let rules = PlotRules::with_area(ChartPlotArea::FontLines).with_blank_points(blank_points);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .map(|found| found.columns.category_names)
    };
    // Each series with three values and `names` category names.
    let chart = |names: &[&str]| {
        let points = names
            .iter()
            .enumerate()
            .fold(String::new(), |mut points, (i, name)| {
                let _ = write!(points, r#"<c:pt idx="{i}"><c:v>{name}</c:v></c:pt>"#);
                points
            });
        let cat = format!(
            r#"<c:cat><c:strRef><c:strCache><c:ptCount val="{}"/>{points}</c:strCache></c:strRef></c:cat><c:val>"#,
            names.len()
        );
        let orig = format!(
            "{}{}",
            series("accent1", &["4.3", "2.5"]),
            series("accent2", &["2.4", "4.4"])
        );
        let three = format!(
            "{}{}",
            series("accent1", &["4.3", "2.5", "3.5"]),
            series("accent2", &["2.4", "4.4", "1.8"])
        );
        default_chart("b", TITLE)
            .replaced(&orig, &three)
            .replaced_all("<c:val>", &cat)
    };
    let fewer = chart(&["A", "B"]);
    let more = chart(&["A", "B", "C", "D"]);
    let names = |list: &[&str]| Some(list.iter().map(|&name| name.to_owned()).collect());
    // The names beyond their count are empty, and the names beyond the values are left out.
    assert_eq!(names_of(&fewer, AsDisplayed), Ok(names(&["A", "B", ""])));
    assert_eq!(names_of(&more, AsDisplayed), Ok(names(&["A", "B", "C"])));
    // A target that does not draw blank points draws neither chart's labels.
    assert_eq!(names_of(&fewer, Unknown), Ok(None));
    assert_eq!(names_of(&more, Unknown), Ok(None));
}

#[test]
fn reads_stacked_and_percent_stacked_bars_where_the_target_draws_them() {
    use crate::quirks::ChartHorizontalBars::Turned;
    use crate::quirks::ChartStackedBars::{Stacked, Unknown};

    let read_bar = |xml: &str, stacked: crate::quirks::ChartStackedBars| {
        let doc = parse(xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_horizontal_bars(Turned)
            .with_stacked_bars(stacked);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .map(|found| found.columns)
    };
    let stacked_col = default_chart("b", TITLE)
        .replaced(
            r#"<c:grouping val="clustered"/>"#,
            r#"<c:grouping val="stacked"/>"#,
        )
        .replaced(r#"<c:overlap val="-27"/>"#, r#"<c:overlap val="100"/>"#);
    let percent_bar = stacked_col
        .replaced(r#"<c:barDir val="col"/>"#, r#"<c:barDir val="bar"/>"#)
        .replaced(
            r#"<c:grouping val="stacked"/>"#,
            r#"<c:grouping val="percentStacked"/>"#,
        );
    let standard_col = stacked_col.replaced(
        r#"<c:grouping val="stacked"/>"#,
        r#"<c:grouping val="standard"/>"#,
    );
    assert_eq!(
        read_bar(&stacked_col, Unknown),
        Err(ChartReason::NotClustered)
    );
    let col = read_bar(&stacked_col, Stacked).unwrap();
    assert_eq!(
        col.group,
        ChartGroup::Columns {
            gap: 219,
            overlap: 100,
            stacking: super::BarStacking::Stacked,
        }
    );
    assert_eq!(col.default_chart_rule(), Err(ChartReason::NotClustered));
    assert_eq!(col.font_lines_rule(), Ok(PlotRule::FontLines));
    let bar = read_bar(&percent_bar, Stacked).unwrap();
    assert_eq!(
        bar.group,
        ChartGroup::Bars {
            gap: 219,
            overlap: 100,
            stacking: super::BarStacking::PercentStacked,
        }
    );
    assert_eq!(
        read_bar(&standard_col, Stacked),
        Err(ChartReason::NotClustered)
    );
}

#[test]
fn reads_centered_and_default_data_labels_of_stacked_bars() {
    use crate::quirks::ChartStackedBars::Stacked;

    let read_labels = |pos: &str| {
        let dlbls = format!(r#"<c:dLbls>{pos}<c:showVal val="1"/></c:dLbls>"#);
        let xml = default_chart("b", TITLE)
            .replaced(
                r#"<c:grouping val="clustered"/>"#,
                r#"<c:grouping val="stacked"/>"#,
            )
            .replaced("<c:gapWidth", &format!("{dlbls}<c:gapWidth"));
        let doc = parse(&xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_stacked_bars(Stacked);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .unwrap()
            .columns
    };
    let ctr = read_labels(r#"<c:dLblPos val="ctr"/>"#);
    assert!(matches!(ctr.series[0].labels, SeriesLabels::Values(_)));
    let default = read_labels("");
    assert!(matches!(default.series[0].labels, SeriesLabels::Values(_)));
    // Clustered outer-end labels are not drawn on stacked bars.
    let out_end = read_labels(r#"<c:dLblPos val="outEnd"/>"#);
    assert!(matches!(out_end.series[0].labels, SeriesLabels::Other));
}

fn read_doughnut(
    extra: &str,
    ser: &str,
    quirk: crate::quirks::ChartDoughnuts,
) -> Result<super::Columns, ChartReason> {
    let xml = format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:doughnutChart><c:varyColors val="1"/>{ser}{extra}</c:doughnutChart></c:plotArea></c:chart></c:chartSpace>"#
    );
    let doc = parse(&xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_style_look(crate::quirks::ChartStyleLook::StyleTwo)
        .with_doughnuts(quirk);
    super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).map(|p| p.columns)
}

fn doughnut_series_xml(idx: usize, extra: &str) -> String {
    format!(
        r#"<c:ser><c:idx val="{idx}"/><c:order val="{idx}"/>{extra}<c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>3</c:v></c:pt><c:pt idx="1"><c:v>1</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>"#
    )
}

#[test]
fn reads_single_series_doughnuts_under_the_doughnuts_quirk() {
    use crate::quirks::ChartDoughnuts::{Annulus, Unknown};
    let s0 = doughnut_series_xml(0, "");
    let extra = r#"<c:firstSliceAng val="90"/><c:holeSize val="75%"/>"#;
    assert_eq!(
        read_doughnut(extra, &s0, Unknown),
        Err(ChartReason::OtherGroup)
    );
    let drawn = read_doughnut(extra, &s0, Annulus).unwrap();
    assert_eq!(
        drawn.group,
        ChartGroup::Doughnut {
            first_angle: 90,
            hole_size: 75,
        }
    );
    assert!(matches!(drawn.series[0].fill, SeriesFill::Points(ref f) if f.len() == 2));
    // Omitted holeSize defaults to 0 (solid circle on Word).
    let omitted = read_doughnut("", &s0, Annulus).unwrap();
    assert_eq!(
        omitted.group,
        ChartGroup::Doughnut {
            first_angle: 0,
            hole_size: 0,
        }
    );
}

#[test]
fn reads_multi_series_doughnuts_and_leaves_out_exploded_ones() {
    use crate::quirks::ChartDoughnuts::Annulus;
    let two = format!(
        "{}{}",
        doughnut_series_xml(0, r#"<c:dLbls><c:showVal val="1"/></c:dLbls>"#),
        doughnut_series_xml(1, "")
    );
    let multi = read_doughnut(r#"<c:holeSize val="50"/>"#, &two, Annulus).unwrap();
    assert_eq!(multi.series.len(), 2);
    assert!(matches!(multi.series[0].labels, SeriesLabels::Values(_)));
    let exploded = doughnut_series_xml(0, r#"<c:explosion val="25"/>"#);
    assert_eq!(
        read_doughnut(r#"<c:holeSize val="50"/>"#, &exploded, Annulus),
        Err(ChartReason::PieExplosion)
    );
}

#[test]
fn cycles_style_colors_across_lightness_tiers_past_six_items() {
    use f_office_drawingml::color::{DrawColor, SchemeSlot};
    let a1 = DrawColor::scheme(SchemeSlot::Accent1);
    let cases = [
        (0, 5, a1.clone()),
        (0, 6, a1.clone().shaded(76_000)),
        (6, 7, a1.clone().tinted(77_000)),
        (0, 12, a1.clone().shaded(65_000)),
        (6, 12, a1.clone()),
        (12, 13, a1.clone().tinted(65_000)),
        (0, 18, a1.clone().shaded(58_000)),
        (6, 18, a1.clone().shaded(86_000)),
        (12, 18, a1.clone().tinted(86_000)),
        (0, 24, a1.clone().shaded(53_000)),
        (18, 24, a1.tinted(77_000)),
    ];
    for (index, count, expected) in cases {
        assert_eq!(super::style_color(index, count), Some(expected));
    }
}

/// Minimal shared-axis combination chart XML with `bar_dir`, `grouping`, `bar_idx`, and `line_idx`.
fn combo_chart_xml(bar_dir: &str, grouping: &str, bar_idx: usize, line_idx: usize) -> String {
    let cats = r#"<c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strCache></c:strRef></c:cat>"#;
    let vals = r#"<c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>4</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt></c:numCache></c:numRef></c:val>"#;
    format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:style val="2"/><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/><c:barChart><c:barDir val="{bar_dir}"/><c:grouping val="{grouping}"/><c:varyColors val="0"/><c:ser><c:idx val="{bar_idx}"/><c:order val="{bar_idx}"/><c:tx><c:strRef><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>Bars</c:v></c:pt></c:strCache></c:strRef></c:tx>{cats}{vals}</c:ser><c:gapWidth val="150"/><c:axId val="1"/><c:axId val="2"/></c:barChart><c:lineChart><c:grouping val="standard"/><c:varyColors val="0"/><c:ser><c:idx val="{line_idx}"/><c:order val="{line_idx}"/><c:tx><c:strRef><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>Line</c:v></c:pt></c:strCache></c:strRef></c:tx><c:marker><c:symbol val="none"/></c:marker>{cats}{vals}<c:smooth val="0"/></c:ser><c:marker val="1"/><c:smooth val="0"/><c:axId val="1"/><c:axId val="2"/></c:lineChart><c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:tickLblPos val="nextTo"/><c:crossAx val="2"/><c:crosses val="autoZero"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:majorGridlines/><c:tickLblPos val="nextTo"/><c:crossAx val="1"/><c:crosses val="autoZero"/></c:valAx></c:plotArea><c:legend><c:legendPos val="b"/><c:overlay val="0"/></c:legend><c:plotVisOnly val="1"/><c:dispBlanksAs val="gap"/></c:chart></c:chartSpace>"#
    )
}

/// Reads a combination chart XML under `combo`.
fn read_combo_chart(
    xml: &str,
    combo: crate::quirks::ChartComboCharts,
) -> Result<super::Columns, ChartReason> {
    let doc = parse(xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_style_look(crate::quirks::ChartStyleLook::StyleTwo)
        .with_line_strokes(crate::quirks::ChartLineStrokes::StyleRound)
        .with_stacked_bars(crate::quirks::ChartStackedBars::Stacked)
        .with_combo_charts(combo);
    super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).map(|p| p.columns)
}

#[test]
fn reads_shared_axis_combo_charts_and_indexes_style_colors_by_idx() {
    use crate::quirks::ChartComboCharts::{SharedAxes, Unknown};
    use f_office_drawingml::color::{DrawColor, SchemeSlot};
    let reversed = combo_chart_xml("col", "clustered", 1, 0);
    assert_eq!(
        read_combo_chart(&reversed, Unknown),
        Err(ChartReason::NotOneGroup)
    );
    let drawn = read_combo_chart(&reversed, SharedAxes).unwrap();
    let fills: Vec<_> = drawn.series.iter().map(|s| &s.fill).collect();
    assert_eq!(
        (drawn.bar_series().len(), drawn.line_series().len(), fills),
        (
            1,
            1,
            vec![
                &SeriesFill::Color(DrawColor::scheme(SchemeSlot::Accent2)),
                &SeriesFill::Color(DrawColor::scheme(SchemeSlot::Accent1)),
            ]
        )
    );
    assert!(read_combo_chart(&combo_chart_xml("col", "stacked", 0, 1), SharedAxes).is_ok());
    for bad in [
        combo_chart_xml("bar", "clustered", 0, 1),
        combo_chart_xml("col", "percentStacked", 0, 1),
    ] {
        assert_eq!(
            read_combo_chart(&bad, SharedAxes),
            Err(ChartReason::NotOneGroup)
        );
    }
}

#[test]
fn reads_explicit_axis_crossings_under_set_rule() {
    use super::CategoryCrossing::{At, AutoZero, Min};
    use crate::quirks::ChartAxisCrossings::{Set, Unknown};
    use crate::reader::settings::PlotRules;
    let read = |cat: &str, val: &str, quirk| {
        let xml = default_chart("b", TITLE)
            .replaced("<c:catAx>", &format!("<c:catAx>{cat}"))
            .replaced("<c:valAx>", &format!("<c:valAx>{val}"));
        let doc = parse(&xml);
        let rules = PlotRules::with_area(ChartPlotArea::FontLines).with_axis_crossings(quirk);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .unwrap()
            .columns
            .category_crossing
    };
    let cat0 = r#"<c:crossesAt val="0"/>"#;
    let cat2 = r#"<c:crossesAt val="2"/>"#;
    let val1 = r#"<c:crossesAt val="1"/>"#;
    let val2 = r#"<c:crossesAt val="2"/>"#;
    assert_eq!(read(cat0, val1, Unknown), None);
    assert_eq!(
        read(cat0, val1, Set),
        Some(At(Decimal::parse("0").unwrap()))
    );
    assert_eq!(read(cat2, "", Set), Some(At(Decimal::parse("2").unwrap())));
    assert_eq!(
        read(
            r#"<c:crosses val="min"/>"#,
            r#"<c:crosses val="min"/>"#,
            Set
        ),
        Some(Min)
    );
    assert_eq!(read("", r#"<c:crossesAt val="-2"/>"#, Set), Some(AutoZero));
    assert_eq!(read("", val2, Set), None);
    assert_eq!(read(r#"<c:crosses val="max"/>"#, "", Set), None);
}

#[test]
fn reads_stacked_and_percent_stacked_lines_under_stacked_bars_quirk() {
    use super::BarStacking;
    use crate::quirks::ChartStackedBars::{Stacked, Unknown};

    let xml = |grouping: &str| {
        format!(
            r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea>
            <c:lineChart><c:grouping val="{grouping}"/><c:varyColors val="0"/>
              <c:ser><c:idx val="0"/><c:order val="0"/>
                <c:spPr><a:ln w="28575" cap="rnd"><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill><a:round/></a:ln></c:spPr>
                <c:marker><c:symbol val="none"/></c:marker>
                <c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:strCache></c:strRef></c:cat>
                <c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>2</c:v></c:pt><c:pt idx="1"><c:v>4</c:v></c:pt></c:numCache></c:numRef></c:val>
              </c:ser>
              <c:axId val="1"/><c:axId val="2"/>
            </c:lineChart>
            <c:catAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx>
            <c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:numFmt formatCode="General" sourceLinked="1"/><c:crossAx val="1"/></c:valAx>
            </c:plotArea></c:chart></c:chartSpace>"#
        )
    };
    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let read_line = |grouping: &str, quirk: crate::quirks::ChartStackedBars| {
        let doc = parse(&xml(grouping));
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_stacked_bars(quirk)
            .with_label_formats(crate::quirks::ChartLabelFormats::Codes, Some(separators));
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
    };

    assert_eq!(
        read_line("stacked", Unknown).map(|_| ()),
        Err(ChartReason::StackedLines)
    );
    assert_eq!(
        read_line("percentStacked", Unknown).map(|_| ()),
        Err(ChartReason::StackedLines)
    );

    let stacked = read_line("stacked", Stacked).unwrap();
    assert_eq!(
        stacked.columns.group.line_stacking(),
        Some(BarStacking::Stacked)
    );

    // A 100%-stacked line chart with General sourceLinked axis defaults to `0%` value formatting.
    let percent = read_line("percentStacked", Stacked).unwrap();
    assert_eq!(
        percent.columns.group.line_stacking(),
        Some(BarStacking::PercentStacked)
    );
    let fmt = percent.columns.value_format.as_ref().unwrap();
    let written = fmt.write(Decimal::parse("0.5").unwrap()).unwrap();
    let text: String = written
        .pieces
        .iter()
        .filter_map(|p| match p {
            super::LabelPiece::Text(t) => Some(t.as_str()),
            super::LabelPiece::Blank(_) => None,
        })
        .collect();
    assert_eq!(text, "50%");
}

fn combo_secondary_xml(
    line_val_id: &str,
    sec_cat_del: &str,
    sec_val_del: &str,
    sec_val_extra: &str,
) -> String {
    format!(
        r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea>
        <c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>
          <c:ser><c:idx val="0"/><c:order val="0"/>
            <c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr>
            <c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strCache></c:strRef></c:cat>
            <c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>40</c:v></c:pt><c:pt idx="1"><c:v>25</c:v></c:pt></c:numCache></c:numRef></c:val>
          </c:ser>
          <c:axId val="1"/><c:axId val="2"/>
        </c:barChart>
        <c:lineChart><c:grouping val="standard"/><c:varyColors val="0"/>
          <c:ser><c:idx val="1"/><c:order val="1"/>
            <c:spPr><a:ln w="28575" cap="rnd"><a:solidFill><a:srgbClr val="ED7D31"/></a:solidFill><a:round/></a:ln></c:spPr>
            <c:marker><c:symbol val="none"/></c:marker>
            <c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strCache></c:strRef></c:cat>
            <c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>0.2</c:v></c:pt><c:pt idx="1"><c:v>0.8</c:v></c:pt></c:numCache></c:numRef></c:val>
          </c:ser>
          <c:axId val="3"/><c:axId val="{line_val_id}"/>
        </c:lineChart>
        <c:catAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx>
        <c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:numFmt formatCode="General" sourceLinked="1"/><c:crossAx val="1"/></c:valAx>
        <c:valAx><c:axId val="4"/><c:scaling><c:min val="0"/><c:max val="1"/></c:scaling><c:delete val="{sec_val_del}"/><c:axPos val="r"/>{sec_val_extra}<c:crossAx val="3"/><c:crosses val="max"/></c:valAx>
        <c:catAx><c:axId val="3"/><c:scaling/><c:delete val="{sec_cat_del}"/><c:axPos val="t"/><c:crossAx val="4"/></c:catAx>
        </c:plotArea></c:chart></c:chartSpace>"#
    )
}

#[test]
fn reads_combo_chart_with_secondary_right_value_axis() {
    use crate::quirks::{ChartComboCharts, ChartLabelFormats, ChartStyleLook};

    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_combo_charts(ChartComboCharts::SharedAxes)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_label_formats(ChartLabelFormats::Codes, Some(separators));

    let make = |line_val_id: &str, sec_cat_del: &str| {
        combo_secondary_xml(
            line_val_id,
            sec_cat_del,
            "0",
            r#"<c:numFmt formatCode="0%" sourceLinked="0"/><c:majorTickMark val="out"/>"#,
        )
    };

    let ok_xml = make("4", "1");
    let doc = parse(&ok_xml);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
    let sec = part.columns.secondary_axis.as_deref().unwrap();
    assert_eq!(sec.scale.min, Some(Decimal::parse("0").unwrap()));
    assert_eq!(sec.scale.max, Some(Decimal::parse("1").unwrap()));
    assert!(sec.ticks);
    assert!(!sec.labels_hidden);

    // Line group not referencing the secondary value axis, or non-deleted secondary category axis,
    // is rejected with `ChartReason::Axes`.
    for (val_id, del) in [("2", "1"), ("4", "0")] {
        let bad = parse(&make(val_id, del));
        assert_eq!(
            super::read(&mut PartReader::new(&bad), bad.root().unwrap(), rules).map(|_| ()),
            Err(ChartReason::Axes)
        );
    }
}

#[test]
fn reads_data_label_parts_percent_cat_ser_and_separator() {
    use crate::chart::PercentMode;
    use crate::quirks::{ChartLabelFormats, ChartPies, ChartStyleLook};

    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_pies(ChartPies::Inscribed)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_label_formats(ChartLabelFormats::Codes, Some(separators));
    let pie_xml = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
      xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
      <c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:pieChart><c:varyColors val="1"/>
        <c:ser><c:idx val="0"/><c:order val="0"/>
          <c:dLbls>
            <c:numFmt formatCode="0.0%" sourceLinked="0"/>
            <c:dLblPos val="outEnd"/>
            <c:showLegendKey val="0"/><c:showVal val="0"/>
            <c:showCatName val="1"/><c:showSerName val="0"/><c:showPercent val="1"/>
            <c:separator> - </c:separator>
          </c:dLbls>
          <c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:strCache></c:strRef></c:cat>
          <c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>3</c:v></c:pt></c:numCache></c:numRef></c:val>
        </c:ser>
      </c:pieChart></c:plotArea></c:chart></c:chartSpace>"#;
    let doc = parse(pie_xml);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
    let SeriesLabels::Values(labels) = &part.columns.series[0].labels else {
        panic!("expected SeriesLabels::Values");
    };
    assert!(labels.parts.show_cat_name);
    assert!(!labels.parts.show_val);
    assert_eq!(labels.parts.separator.as_deref(), Some(" - "));
    assert!(matches!(labels.parts.percent, PercentMode::Format(_)));

    // Plain integer `0%` gives whole percents moved toward a sum of 100 (`PercentMode::Integer`).
    let int_xml = pie_xml.replace("0.0%", "0%");
    let int_doc = parse(&int_xml);
    let int_part = super::read(
        &mut PartReader::new(&int_doc),
        int_doc.root().unwrap(),
        rules,
    )
    .unwrap();
    let SeriesLabels::Values(int_labels) = &int_part.columns.series[0].labels else {
        panic!("expected SeriesLabels::Values");
    };
    assert_eq!(int_labels.parts.percent, PercentMode::Integer);
}

fn pie_with_point_labels(dlbls: &str) -> super::Part {
    pie_with_point_labels_and_keys(dlbls, crate::quirks::ChartLabelKeys::Unknown)
}

/// [`pie_with_point_labels`] under the quirk `ChartLabelKeys` at `keys`.
fn pie_with_point_labels_and_keys(dlbls: &str, keys: crate::quirks::ChartLabelKeys) -> super::Part {
    use crate::quirks::{ChartLabelFormats, ChartPies, ChartStyleLook};

    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_pies(ChartPies::Inscribed)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_label_formats(ChartLabelFormats::Codes, Some(separators))
        .with_label_keys(keys);
    let flags = r#"<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/>"#;
    let xml = format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
          xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
          <c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:pieChart><c:varyColors val="1"/>
            <c:ser><c:idx val="0"/><c:order val="0"/>
              <c:dLbls><c:dLblPos val="outEnd"/>{flags}{dlbls}</c:dLbls>
              <c:cat><c:strRef><c:strCache><c:ptCount val="4"/>
                <c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt>
                <c:pt idx="2"><c:v>C</c:v></c:pt><c:pt idx="3"><c:v>D</c:v></c:pt>
              </c:strCache></c:strRef></c:cat>
              <c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="4"/>
                <c:pt idx="0"><c:v>25</c:v></c:pt><c:pt idx="1"><c:v>35</c:v></c:pt>
                <c:pt idx="2"><c:v>15</c:v></c:pt><c:pt idx="3"><c:v>25</c:v></c:pt>
              </c:numCache></c:numRef></c:val>
            </c:ser>
          </c:pieChart></c:plotArea></c:chart></c:chartSpace>"#
    );
    let doc = parse(&xml);
    super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap()
}

#[test]
fn reads_per_point_data_label_overrides() {
    use crate::chart::{DataLabelPosition, PointLabelLayout, PointLabelOverride};

    let flags = r#"<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/>"#;
    let dlbls = format!(
        concat!(
            r#"<c:dLbl><c:idx val="0"/><c:layout><c:manualLayout><c:x val="0.06"/><c:y val="-0.05"/></c:manualLayout></c:layout>{flags}</c:dLbl>"#,
            r#"<c:dLbl><c:idx val="1"/><c:dLblPos val="ctr"/>{flags}</c:dLbl>"#,
            r#"<c:dLbl><c:idx val="2"/><c:delete val="1"/></c:dLbl>"#,
            r#"<c:dLbl><c:idx val="3"/><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Top</a:t></a:r></a:p></c:rich></c:tx>{flags}</c:dLbl>"#,
        ),
        flags = flags,
    );
    let part = pie_with_point_labels(&dlbls);
    assert!(matches!(
        part.columns.group,
        ChartGroup::Pie {
            labels: PieLabelPlace::OuterEnd,
            ..
        }
    ));
    let SeriesLabels::Values(labels) = &part.columns.series[0].labels else {
        panic!("expected SeriesLabels::Values");
    };
    let summary: Vec<(usize, &'static str)> = labels
        .point_overrides
        .iter()
        .map(|(idx, ov)| {
            let kind = match ov {
                PointLabelOverride::Deleted => "deleted",
                PointLabelOverride::Custom(spec)
                    if matches!(spec.layout, PointLabelLayout::Offset { .. }) =>
                {
                    "offset"
                }
                PointLabelOverride::Custom(spec)
                    if spec.label.position == DataLabelPosition::Center =>
                {
                    "center"
                }
                PointLabelOverride::Custom(spec)
                    if spec.rich_lines.as_deref()
                        == Some(&[super::RichLabelParagraph::literal("Top")]) =>
                {
                    "rich"
                }
                PointLabelOverride::Custom(_) => "other",
            };
            (*idx, kind)
        })
        .collect();
    assert_eq!(
        summary,
        vec![(0, "offset"), (1, "center"), (2, "deleted"), (3, "rich")]
    );
}

#[test]
fn applies_pie_delete_shrink_rule_and_rejects_omitted_flags() {
    let flags = r#"<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/>"#;
    // Without any deleted `c:dLbl`, mixing `outEnd` with `ctr` keeps the unshrunk pie (`Center`).
    let no_del = format!(r#"<c:dLbl><c:idx val="1"/><c:dLblPos val="ctr"/>{flags}</c:dLbl>"#);
    assert!(matches!(
        pie_with_point_labels(&no_del).columns.group,
        ChartGroup::Pie {
            labels: PieLabelPlace::Center,
            ..
        }
    ));
    // Omitting `showLegendKey` inside `<c:dLbl>` defaults to on in Word and bails to `Other`.
    let omitted = r#"<c:dLbl><c:idx val="0"/><c:showVal val="1"/></c:dLbl>"#;
    assert!(matches!(
        pie_with_point_labels(omitted).columns.series[0].labels,
        SeriesLabels::Other
    ));
}

#[test]
fn reads_the_legend_key_of_a_point_label_where_the_target_draws_square_keys() {
    use crate::chart::PointLabelOverride;
    use crate::quirks::ChartLabelKeys;

    // A point's own label that writes the key and the value on and no bubble size.
    let keyed = r#"<c:dLbl><c:idx val="0"/><c:showLegendKey val="1"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/></c:dLbl>"#;
    let part = pie_with_point_labels_and_keys(keyed, ChartLabelKeys::Squares);
    let SeriesLabels::Values(labels) = &part.columns.series[0].labels else {
        panic!("the labels are drawn");
    };
    assert!(!labels.parts.legend_key.is_shown());
    let [(0, PointLabelOverride::Custom(spec))] = labels.point_overrides.as_slice() else {
        panic!("the first point has its own label");
    };
    let parts = &spec.label.parts;
    assert!(parts.legend_key.is_shown() && parts.show_val);
    assert!(!parts.show_ser_name && !parts.show_cat_name);
    // Where the target's keys are not known, the series' labels are left out.
    let left_out = |dlbls: &str, keys| {
        matches!(
            pie_with_point_labels_and_keys(dlbls, keys).columns.series[0].labels,
            SeriesLabels::Other
        )
    };
    assert!(left_out(keyed, ChartLabelKeys::Unknown));
    // A point's own label that does not write the key flag is left out on every target.
    let omitted = r#"<c:dLbl><c:idx val="0"/><c:showVal val="1"/></c:dLbl>"#;
    assert!(left_out(omitted, ChartLabelKeys::Squares));
    // A key beside the point's own text is left out on every target.
    let rich = r#"<c:dLbl><c:idx val="0"/><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:t>x</a:t></a:r></a:p></c:rich></c:tx><c:showLegendKey val="1"/><c:showVal val="1"/></c:dLbl>"#;
    assert!(left_out(rich, ChartLabelKeys::Squares));
}

#[test]
fn reads_a_columns_point_label_without_its_bubble_size_and_percent() {
    use crate::chart::{PercentMode, PointLabelOverride};
    use crate::quirks::ChartLabelKeys;

    let labels_of = |point: &str, keys| {
        let xml = default_chart("b", TITLE).replaced_all(
            "</c:spPr><c:val>",
            &format!(r#"</c:spPr><c:dLbls>{point}<c:showVal val="1"/></c:dLbls><c:val>"#),
        );
        let doc = parse(&xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::DefaultChart)
            .with_label_keys(keys);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .unwrap()
            .columns
            .series[0]
            .labels
            .clone()
    };
    // The key off, the category name and the value on, and neither the percent nor the bubble
    // size written, which read as on.
    let point = r#"<c:dLbl><c:idx val="1"/><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="1"/><c:showSerName val="0"/></c:dLbl>"#;
    assert_eq!(
        labels_of(point, ChartLabelKeys::Unknown),
        SeriesLabels::Other
    );
    let SeriesLabels::Values(labels) = labels_of(point, ChartLabelKeys::Squares) else {
        panic!("the labels are drawn");
    };
    let [(1, PointLabelOverride::Custom(spec))] = labels.point_overrides.as_slice() else {
        panic!("the second point has its own label");
    };
    let parts = &spec.label.parts;
    // The category name and the value, joined by a comma: no percent and no bubble size, which
    // a chart of columns does not have.
    assert!(parts.show_cat_name && parts.show_val);
    assert!(!parts.legend_key.is_shown() && !parts.show_ser_name);
    assert_eq!(parts.percent, PercentMode::Hidden);
    assert_eq!(parts.effective_separator(), ", ");
    // A point's own label that writes the value alone does not write the key flag.
    let bare = r#"<c:dLbl><c:idx val="1"/><c:showVal val="1"/></c:dLbl>"#;
    assert_eq!(
        labels_of(bare, ChartLabelKeys::Squares),
        SeriesLabels::Other
    );
}

#[test]
fn reads_a_columns_series_labels_without_their_bubble_size_and_percent() {
    use crate::chart::PercentMode;
    use crate::quirks::ChartLabelKeys;

    let labels_of = |flags: &str, keys| {
        let xml = default_chart("b", TITLE).replaced_all(
            "</c:spPr><c:val>",
            &format!("</c:spPr><c:dLbls>{flags}</c:dLbls><c:val>"),
        );
        let doc = parse(&xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::DefaultChart)
            .with_label_keys(keys);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .unwrap()
            .columns
            .series[0]
            .labels
            .clone()
    };
    // The value, the percent and the bubble size on: a chart of columns has neither of the
    // last two.
    let flags = r#"<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="1"/><c:showBubbleSize val="1"/>"#;
    assert_eq!(
        labels_of(flags, ChartLabelKeys::Unknown),
        SeriesLabels::Other
    );
    let SeriesLabels::Values(labels) = labels_of(flags, ChartLabelKeys::Squares) else {
        panic!("the labels are drawn");
    };
    assert!(labels.parts.show_val && !labels.parts.show_cat_name && !labels.parts.show_ser_name);
    assert_eq!(labels.parts.percent, PercentMode::Hidden);
    // The percent alone leaves no part to draw.
    let percent = r#"<c:showLegendKey val="0"/><c:showVal val="0"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="1"/><c:showBubbleSize val="0"/>"#;
    assert_eq!(
        labels_of(percent, ChartLabelKeys::Squares),
        SeriesLabels::Other
    );
}

#[test]
fn reads_no_overlay_of_a_display_unit_label() {
    use crate::chart::MissingFlags;
    use crate::properties::SavingApplication;
    use crate::quirks::ChartMissingFlags;
    use crate::reader::settings::PlotRules;

    let xml = default_chart("b", TITLE)
        .replaced(
            r#"<c:valAx><c:delete val="0"/>"#,
            r#"<c:valAx><c:delete val="0"/><c:axPos val="l"/>"#,
        )
        .replaced(
            "</c:valAx>",
            r#"<c:dispUnits><c:builtInUnit val="millions"/><c:dispUnitsLbl><c:layout/></c:dispUnitsLbl></c:dispUnits></c:valAx>"#,
        );
    let doc = parse(&xml);
    // A chart flag that the part does not write reads as on, but a display unit label has no
    // overlay to read.
    let rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_axis_titles(crate::quirks::ChartAxisTitles::BesidePlot)
        .with_missing_flags(ChartMissingFlags::BySavingApplication)
        .with_saving_application(SavingApplication::Other);
    assert_eq!(rules.missing_flags(), MissingFlags::On);
    let mut reader = PartReader::new(&doc).with_missing_chart_flags(rules.missing_flags());
    let columns = super::read(&mut reader, doc.root().unwrap(), rules)
        .unwrap()
        .columns;
    let label = columns.unit_label.expect("the unit label is drawn");
    assert_eq!(label.text.lines, ["Millions"]);
}

#[test]
fn reads_missing_flags_as_the_saving_application_says() {
    use crate::chart::MissingFlags;
    use crate::properties::SavingApplication;
    use crate::quirks::ChartMissingFlags;
    use crate::reader::settings::PlotRules;

    let by_application = ChartMissingFlags::BySavingApplication;
    for (quirk, saving, expected) in [
        (
            by_application,
            SavingApplication::EarlyWord,
            MissingFlags::Off,
        ),
        (by_application, SavingApplication::Other, MissingFlags::On),
        (
            ChartMissingFlags::Unknown,
            SavingApplication::EarlyWord,
            MissingFlags::Unknown,
        ),
    ] {
        let rules = PlotRules::with_area(ChartPlotArea::FontLines)
            .with_missing_flags(quirk)
            .with_saving_application(saving);
        assert_eq!(rules.missing_flags(), expected, "{quirk:?} {saving:?}");
    }
    // A written flag reads as it is written; a missing one as the reading says, and as the
    // flag's own earlier reading where it is not known.
    for (flag, missing, unknown, expected) in [
        (super::Flag::On, MissingFlags::Off, false, true),
        (super::Flag::Off, MissingFlags::On, true, false),
        (super::Flag::Missing, MissingFlags::On, false, true),
        (super::Flag::Missing, MissingFlags::Off, true, false),
        (super::Flag::Missing, MissingFlags::Unknown, true, true),
        (super::Flag::Missing, MissingFlags::Unknown, false, false),
    ] {
        assert_eq!(
            flag.reads_on(missing, unknown),
            expected,
            "{flag:?} {missing:?}"
        );
    }
}

/// The data labels of a chart of columns whose series' labels write the value, the key, the
/// percent and the bubble size and leave out the category and series names, and whose second
/// point's own label writes the value alone, with missing flags read as `missing` says.
fn missing_flag_labels(missing: crate::chart::MissingFlags) -> SeriesLabels {
    let series = r#"<c:dLbls><c:dLbl><c:idx val="1"/><c:showVal val="1"/></c:dLbl><c:showLegendKey val="0"/><c:showVal val="1"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls><c:val>"#;
    let xml =
        default_chart("b", TITLE).replaced_all("</c:spPr><c:val>", &format!("</c:spPr>{series}"));
    let doc = parse(&xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::DefaultChart)
        .with_label_keys(crate::quirks::ChartLabelKeys::Squares);
    let mut reader = PartReader::new(&doc).with_missing_chart_flags(missing);
    super::read(&mut reader, doc.root().unwrap(), rules)
        .unwrap()
        .columns
        .series[0]
        .labels
        .clone()
}

/// The parts of the series' labels `labels` and of the second point's own label.
fn series_and_point_parts(labels: &SeriesLabels) -> (super::DataLabelParts, super::DataLabelParts) {
    let SeriesLabels::Values(labels) = labels else {
        panic!("the labels are drawn");
    };
    let [(1, crate::chart::PointLabelOverride::Custom(spec))] = labels.point_overrides.as_slice()
    else {
        panic!("the second point has its own label");
    };
    (labels.parts.clone(), spec.label.parts.clone())
}

#[test]
fn reads_the_labels_missing_flags_off_for_early_word() {
    use crate::chart::MissingFlags;

    // F-Office's earlier reading leaves the series' labels out for the point's label.
    assert_eq!(
        missing_flag_labels(MissingFlags::Unknown),
        SeriesLabels::Other
    );
    // Off: the value alone, on the series' labels and the point's own.
    let (series, point) = series_and_point_parts(&missing_flag_labels(MissingFlags::Off));
    for parts in [&series, &point] {
        assert!(parts.show_val && !parts.show_cat_name && !parts.show_ser_name);
        assert!(!parts.legend_key.is_shown());
    }
}

#[test]
fn reads_the_labels_missing_flags_on_for_other_applications() {
    // On: the names that the series' labels leave out, and every part of the point's own label
    // that a chart of columns has, with its key.
    let (series, point) =
        series_and_point_parts(&missing_flag_labels(crate::chart::MissingFlags::On));
    assert!(series.show_val && series.show_cat_name && series.show_ser_name);
    assert!(!series.legend_key.is_shown());
    assert!(point.show_val && point.show_cat_name && point.show_ser_name);
    assert!(point.legend_key.is_shown());
}

#[test]
fn draws_label_keys_of_series_kinds_with_square_keys_only() {
    use crate::quirks::ChartLabelKeys;
    use crate::reader::settings::PlotRules;

    let rules = |keys| PlotRules::with_area(ChartPlotArea::FontLines).with_label_keys(keys);
    assert!(rules(ChartLabelKeys::Squares).draws_label_keys(true));
    assert!(!rules(ChartLabelKeys::Squares).draws_label_keys(false));
    assert!(!rules(ChartLabelKeys::Unknown).draws_label_keys(true));
    assert!(rules(ChartLabelKeys::Squares).draws_without_absent_parts());
    assert!(!rules(ChartLabelKeys::Unknown).draws_without_absent_parts());
}

#[test]
fn resolves_flat_office_chart_style_palettes() {
    use super::{StylePalette, style_color_for};
    use f_office_drawingml::color::{DrawColor, SchemeSlot};

    // Rows 0, 2, and 3 map to their column palettes; rows 1, 4, and 5 stay unsupported.
    let expected_rows: Vec<_> = [1_u32, 17, 25]
        .into_iter()
        .map(|base| {
            (
                StylePalette::of(Some(base), true),
                StylePalette::of(Some(base + 1), true),
                StylePalette::of(Some(base + 2), true),
                StylePalette::of(Some(base + 7), true),
            )
        })
        .collect();
    assert_eq!(
        expected_rows,
        vec![
            (
                Some(StylePalette::DarkMono),
                Some(StylePalette::Colorful),
                Some(StylePalette::AccentMono(SchemeSlot::Accent1)),
                Some(StylePalette::AccentMono(SchemeSlot::Accent6)),
            );
            3
        ]
    );
    assert!(
        [9, 10, 16, 33, 34, 41, 42, 48]
            .into_iter()
            .all(|n| StylePalette::of(Some(n), true).is_none())
    );
    assert_eq!(
        (
            StylePalette::of(Some(2), false),
            StylePalette::of(Some(1), false),
            StylePalette::of(Some(26), false),
        ),
        (Some(StylePalette::Colorful), None, None)
    );

    // Monochrome Accent1 and Dark1 ramps match Word's measured steps.
    assert_eq!(
        (
            style_color_for(StylePalette::AccentMono(SchemeSlot::Accent1), 0, 1),
            style_color_for(StylePalette::AccentMono(SchemeSlot::Accent1), 0, 2),
            style_color_for(StylePalette::AccentMono(SchemeSlot::Accent1), 1, 2),
        ),
        (
            Some(DrawColor::scheme(SchemeSlot::Accent1)),
            Some(DrawColor::scheme(SchemeSlot::Accent1).shaded(76_000)),
            Some(DrawColor::scheme(SchemeSlot::Accent1).tinted(77_000)),
        )
    );
    assert_eq!(
        (
            style_color_for(StylePalette::DarkMono, 0, 5),
            style_color_for(StylePalette::DarkMono, 5, 6),
            style_color_for(StylePalette::DarkMono, 7, 8),
        ),
        (
            Some(DrawColor::scheme(SchemeSlot::Dark1).tinted(88_000)),
            Some(
                DrawColor::scheme(SchemeSlot::Dark1)
                    .tinted(30_000)
                    .shaded(76_000)
            ),
            Some(
                DrawColor::scheme(SchemeSlot::Dark1)
                    .tinted(55_000)
                    .tinted(77_000)
            ),
        )
    );
}

#[test]
fn reads_chart_style_number_and_legacy_line_flag() {
    use super::{ChartStyleInfo, StyleLineMode, read_style_info};

    let read = |xml: &str| {
        let doc = parse(xml);
        read_style_info(&doc, doc.root().unwrap())
    };
    assert_eq!(
        read(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
              <c:style val="25"/>
            </c:chartSpace>"#,
        ),
        Some(ChartStyleInfo {
            number: 25,
            legacy_lines: true,
        })
    );
    assert_eq!(
        read(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
              xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
              xmlns:c14="http://schemas.microsoft.com/office/drawing/2007/8/2/chart">
              <mc:AlternateContent>
                <mc:Choice Requires="c14"><c14:style val="125"/></mc:Choice>
                <mc:Fallback><c:style val="25"/></mc:Fallback>
              </mc:AlternateContent>
            </c:chartSpace>"#,
        ),
        Some(ChartStyleInfo {
            number: 25,
            legacy_lines: false,
        })
    );
    assert_eq!(
        read(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
              <c:style val="2"/>
            </c:chartSpace>"#,
        ),
        Some(ChartStyleInfo {
            number: 2,
            legacy_lines: false,
        })
    );
    assert_ne!(StyleLineMode::Tinted, StyleLineMode::LegacyDarkAxes);
}

#[test]
fn reads_chart_data_table_on_style_look_and_rejects_unsupported_groups() {
    use crate::quirks::ChartStyleLook;
    use crate::reader::settings::PlotRules;

    let style_rules =
        PlotRules::with_area(ChartPlotArea::FontLines).with_style_look(ChartStyleLook::StyleTwo);
    let table_xml = r#"<c:dTable>
      <c:showHorzBorder val="1"/>
      <c:showVertBorder val="0"/>
      <c:showOutline val="1"/>
      <c:showKeys val="1"/>
      <c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="1100" b="1" i="1"><a:latin typeface="Georgia"/></a:defRPr></a:pPr></a:p></c:txPr>
    </c:dTable></c:plotArea>"#;
    let xml = default_chart("b", TITLE).replaced("</c:plotArea>", table_xml);
    let doc = parse(&xml);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), style_rules).unwrap();
    let table = part
        .columns
        .data_table
        .as_deref()
        .expect("data table parsed");
    assert_eq!(
        (
            table.borders,
            table.keys,
            table.text_size,
            &table.text_font,
            table.bold,
            table.italic,
        ),
        (
            super::DataTableBorders {
                horz: true,
                vert: false,
                outline: true,
            },
            true,
            22,
            &crate::props::FontRef::Name("Georgia".into()),
            true,
            true,
        )
    );
    assert_eq!(
        (
            part.columns.default_chart_rule(),
            part.columns.font_lines_rule(),
        ),
        (Err(ChartReason::DataTable), Ok(PlotRule::FontLines))
    );

    // Horizontal bars with a data table still report `ChartReason::DataTable`.
    let horiz_xml = xml.replaced(r#"<c:barDir val="col"/>"#, r#"<c:barDir val="bar"/>"#);
    let horiz_doc = parse(&horiz_xml);
    let horiz_rules = style_rules.with_horizontal_bars(crate::quirks::ChartHorizontalBars::Turned);
    assert_eq!(
        super::read(
            &mut PartReader::new(&horiz_doc),
            horiz_doc.root().unwrap(),
            horiz_rules
        )
        .err(),
        Some(ChartReason::DataTable)
    );
}

#[test]
fn reads_bar_point_fills_nofill_bars_and_hidden_line_series_in_style_look() {
    use crate::quirks::ChartStyleLook;
    use crate::reader::settings::PlotRules;
    use f_office_drawingml::color::DrawColor;
    use f_office_paint::Rgb;
    let rules =
        PlotRules::with_area(ChartPlotArea::FontLines).with_style_look(ChartStyleLook::StyleTwo);
    let read = |xml: &str| {
        let doc = parse(xml);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
    };

    // Multi-series bar chart with per-point dPt solid fill override on series 0 and noFill on series 1.
    let dpt = r#"<c:dPt><c:idx val="1"/><c:spPr><a:solidFill><a:srgbClr val="ED7D31"/></a:solidFill></c:spPr></c:dPt>"#;
    let bars = default_chart("b", "")
        .replaced(
            r#"<c:autoTitleDeleted val="0"/>"#,
            r#"<c:autoTitleDeleted val="1"/>"#,
        )
        .replaced(
            &format!(
                r#"<c:legend><c:legendPos val="b"/>{}</c:legend>"#,
                text(900)
            ),
            "",
        )
        .replacen(FIRST_FILL, &format!("{FIRST_FILL}{dpt}"), 1)
        .replacen(
            r#"<a:solidFill><a:schemeClr val="accent2"/></a:solidFill>"#,
            "<a:noFill/>",
            1,
        );
    let part = read(&bars).unwrap();
    let expected = super::BarPointFill::Color(DrawColor::rgb(Rgb {
        r: 0xED,
        g: 0x7D,
        b: 0x31,
    }));
    assert!(matches!(
        &part.columns.series[0].fill,
        SeriesFill::BarPoints {
            base,
            points,
            ..
        } if matches!(base.as_ref(), super::BarPointFill::Color(_))
            && points.len() == 2
            && points[1] == expected
    ));
    assert_eq!(part.columns.series[1].fill, SeriesFill::None);

    // Line chart with a:ln/a:noFill and no markers reads as SeriesFill::None with width = None.
    let first_ln = r#"<a:ln w="28575" cap="rnd"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:round/></a:ln>"#;
    let hidden_ln = r#"<a:ln w="28575" cap="rnd"><a:noFill/><a:round/></a:ln>"#;
    let line = read(&line_chart().replacen(first_ln, hidden_ln, 1)).unwrap();
    assert_eq!(line.columns.series[0].fill, SeriesFill::None);
    let ChartGroup::Lines { looks, .. } = &line.columns.group else {
        panic!("expected line group");
    };
    assert_eq!(looks[0].width, None);
}

#[test]
fn preserves_bar_color_and_gradient_with_non_fill_dpt() {
    use crate::quirks::ChartStyleLook;
    use crate::reader::settings::PlotRules;
    let rules =
        PlotRules::with_area(ChartPlotArea::FontLines).with_style_look(ChartStyleLook::StyleTwo);
    let read = |xml: &str| {
        let doc = parse(xml);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
    };
    let empty_dpt = r#"<c:dPt><c:idx val="0"/><c:invertIfNegative val="0"/></c:dPt>"#;
    let solid_with_empty_dpt = default_chart("b", "")
        .replaced(
            r#"<c:autoTitleDeleted val="0"/>"#,
            r#"<c:autoTitleDeleted val="1"/>"#,
        )
        .replacen(FIRST_FILL, &format!("{FIRST_FILL}{empty_dpt}"), 1);
    let solid_part = read(&solid_with_empty_dpt).unwrap();
    assert!(matches!(
        solid_part.columns.series[0].fill,
        SeriesFill::Color(_)
    ));

    let grad = concat!(
        r#"<c:spPr><a:gradFill><a:gsLst>"#,
        r#"<a:gs pos="0"><a:srgbClr val="4472C4"/></a:gs>"#,
        r#"<a:gs pos="100000"><a:srgbClr val="ED7D31"/></a:gs>"#,
        r#"</a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill></c:spPr>"#,
    );
    let grad_with_empty_dpt = solid_with_empty_dpt.replacen(FIRST_FILL, grad, 1);
    let grad_part = read(&grad_with_empty_dpt).unwrap();
    assert!(matches!(
        grad_part.columns.series[0].fill,
        SeriesFill::Gradient(_)
    ));
}

/// The display units that `units`, the children of a `c:dispUnits` of the value axis, give the
/// default chart.
fn display_units_of(units: &str) -> Option<super::DisplayUnits> {
    let xml = default_chart("b", TITLE).replaced(
        "</c:valAx>",
        &format!("<c:dispUnits>{units}</c:dispUnits></c:valAx>"),
    );
    let doc = parse(&xml);
    let found = read_on(
        ChartPlotArea::FontLines,
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
    )
    .unwrap();
    found.columns.display_units
}

#[test]
fn reads_the_unit_and_the_label_of_the_display_units_of_a_value_axis() {
    let unit = |text: &str| super::DisplayUnits {
        unit: Decimal::parse(text).unwrap(),
        label: false,
    };
    let millions = display_units_of(r#"<c:builtInUnit val="millions"/>"#);
    assert_eq!(millions, Some(unit("1000000")));
    assert_eq!(display_units_of("<c:builtInUnit/>"), Some(unit("1000")));
    let trillions = display_units_of(r#"<c:builtInUnit val="trillions"/>"#);
    assert_eq!(trillions, Some(unit("1E12")));
    assert_eq!(
        display_units_of(r#"<c:custUnit val="250"/>"#),
        Some(unit("250"))
    );
    let labeled = display_units_of(
        r#"<c:builtInUnit val="billions"/><c:dispUnitsLbl><c:layout/></c:dispUnitsLbl>"#,
    );
    let billions = super::DisplayUnits {
        label: true,
        ..unit("1E9")
    };
    assert_eq!(labeled, Some(billions));
}

/// The unit label that the default chart's value axis, at the plot area's left, draws with the
/// display units `units`, the children of its `c:dispUnits`.
fn unit_label_of(units: &str) -> Option<Box<super::AxisTitle>> {
    let xml = default_chart("b", TITLE)
        .replaced(
            r#"<c:valAx><c:delete val="0"/>"#,
            r#"<c:valAx><c:delete val="0"/><c:axPos val="l"/>"#,
        )
        .replaced(
            "</c:valAx>",
            &format!("<c:dispUnits>{units}</c:dispUnits></c:valAx>"),
        );
    unit_label_in(&xml).0
}

/// The unit label that F-Office draws in the chart `xml` under the plot rules of the font's
/// lines with the quirk `ChartAxisTitles` at `BesidePlot`, and whether the chart shows a label.
fn unit_label_in(xml: &str) -> (Option<Box<super::AxisTitle>>, bool) {
    let doc = parse(xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_axis_titles(crate::quirks::ChartAxisTitles::BesidePlot);
    let columns = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
        .unwrap()
        .columns;
    let shows = columns.shows_unit_label();
    (columns.unit_label, shows)
}

#[test]
fn reads_a_unit_label_with_the_automatic_name_of_its_unit_or_its_own_text() {
    let automatic = "<c:dispUnitsLbl><c:layout/></c:dispUnitsLbl>";
    let text = |unit: &str| {
        unit_label_of(&format!("{unit}{automatic}")).map(|label| label.text.lines.join(""))
    };
    for (unit, name) in [
        (r#"<c:builtInUnit val="hundreds"/>"#, "Hundreds"),
        ("<c:builtInUnit/>", "Thousands"),
        (r#"<c:builtInUnit val="tenThousands"/>"#, "x 10000"),
        (r#"<c:builtInUnit val="millions"/>"#, "Millions"),
        (r#"<c:builtInUnit val="hundredMillions"/>"#, "x 100000000"),
        (r#"<c:builtInUnit val="trillions"/>"#, "Trillions"),
        (r#"<c:custUnit val="250"/>"#, "x 250"),
        (r#"<c:custUnit val="2.5E3"/>"#, "x 2500"),
    ] {
        assert_eq!(text(unit).as_deref(), Some(name), "{unit}");
    }
    // A custom unit that is not whole has no automatic name that F-Office draws.
    assert_eq!(text(r#"<c:custUnit val="2.5"/>"#), None);
    let millions = r#"<c:builtInUnit val="millions"/>"#;
    let label = unit_label_of(&format!("{millions}{automatic}")).unwrap();
    assert_eq!(label.along, super::TitleAlong::BelowTop);
    assert!(label.text.bold);
    let own = format!(
        r#"{millions}<c:dispUnitsLbl><c:layout/><c:tx><c:rich><a:bodyPr rot="-5400000" vert="horz"/><a:p><a:r><a:t>Mio</a:t></a:r></a:p></c:rich></c:tx></c:dispUnitsLbl>"#
    );
    let own = unit_label_of(&own).map(|label| label.text.lines);
    assert_eq!(own, Some(vec!["Mio".to_owned()]));
}

#[test]
fn reads_a_unit_label_placed_by_hand_with_the_corner_of_its_manual_layout() {
    let placed = r#"<c:builtInUnit val="millions"/><c:dispUnitsLbl><c:layout><c:manualLayout><c:xMode val="edge"/><c:yMode val="edge"/><c:x val="0.02"/><c:y val="0.42"/></c:manualLayout></c:layout><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:t>Mio</a:t></a:r></a:p></c:rich></c:tx></c:dispUnitsLbl>"#;
    let label = unit_label_of(placed).unwrap();
    assert_eq!(
        label.corner,
        Some(super::LayoutCorner {
            x: Decimal::parse("0.02").unwrap(),
            y: Decimal::parse("0.42").unwrap(),
        })
    );
    assert_eq!(label.text.lines, vec!["Mio".to_owned()]);
}

#[test]
fn leaves_out_a_unit_label_that_is_upright_placed_by_factors_or_not_at_the_left() {
    let millions = r#"<c:builtInUnit val="millions"/>"#;
    let upright = format!(
        r#"{millions}<c:dispUnitsLbl><c:layout/><c:txPr><a:bodyPr rot="0" vert="horz"/><a:p><a:pPr><a:defRPr/></a:pPr></a:p></c:txPr></c:dispUnitsLbl>"#
    );
    assert_eq!(unit_label_of(&upright), None);
    let by_factors = format!(
        r#"{millions}<c:dispUnitsLbl><c:layout><c:manualLayout><c:xMode val="factor"/><c:yMode val="factor"/><c:x val="0"/><c:y val="0.2"/></c:manualLayout></c:layout></c:dispUnitsLbl>"#
    );
    assert_eq!(unit_label_of(&by_factors), None);
    // Without a place of the value axis, the label is not drawn.
    let xml = default_chart("b", TITLE).replaced(
        "</c:valAx>",
        &format!("<c:dispUnits>{millions}<c:dispUnitsLbl/></c:dispUnits></c:valAx>"),
    );
    assert_eq!(unit_label_in(&xml), (None, true));
}

#[test]
fn leaves_out_display_units_whose_unit_does_not_read_or_is_not_above_zero() {
    for units in [
        r#"<c:custUnit val="0"/>"#,
        r#"<c:custUnit val="-5"/>"#,
        r#"<c:builtInUnit val="dozens"/>"#,
        "",
    ] {
        assert_eq!(display_units_of(units), None, "{units}");
    }
}

#[test]
fn divides_a_value_by_a_display_unit_exactly_or_to_seventeen_digits() {
    let quotient = |value: &str, unit: &str| {
        Decimal::parse(value)
            .unwrap()
            .divided_by(Decimal::parse(unit).unwrap())
            .map(|found| (found.digits, found.exponent))
    };
    assert_eq!(quotient("612400000", "1E6"), Some(decimal("612.4")));
    assert_eq!(quotient("13750", "250"), Some(decimal("55")));
    assert_eq!(quotient("2", "3"), Some(decimal("0.66666666666666667")));
    assert_eq!(quotient("-1", "3"), Some(decimal("-0.33333333333333333")));
    assert_eq!(quotient("5", "0"), None);
    assert_eq!(quotient("1E340", "1E-20"), None);
}

#[test]
fn parses_dynamic_fields_and_empty_paragraphs_in_point_rich_text_and_rejects_unknown_fields() {
    use super::{PointLabelOverride, RichLabelParagraph, RichLabelPart};

    let rich = concat!(
        r#"<c:dLbl><c:idx val="0"/><c:tx><c:rich><a:bodyPr/><a:lstStyle/>"#,
        r#"<a:p><a:fld id="{1}" type="VALUE"><a:t>[VALUE]</a:t></a:fld>"#,
        r#"<a:r><a:t>%</a:t></a:r><a:br/><a:fld id="{2}" type="CATEGORYNAME"><a:t>[CAT]</a:t></a:fld></a:p>"#,
        r#"<a:p><a:endParaRPr/></a:p>"#,
        r#"</c:rich></c:tx><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbl>"#,
    );
    let SeriesLabels::Values(labels) = &pie_with_point_labels(rich).columns.series[0].labels else {
        panic!("expected dynamic rich-text label to parse");
    };
    let Some((_, PointLabelOverride::Custom(spec))) = labels.point_overrides.first() else {
        panic!("expected point override");
    };
    assert_eq!(
        spec.rich_lines.as_deref(),
        Some(
            &[
                RichLabelParagraph {
                    parts: vec![
                        RichLabelPart::Value,
                        RichLabelPart::Text("%\n".to_owned()),
                        RichLabelPart::CategoryName,
                    ],
                },
                RichLabelParagraph { parts: Vec::new() },
            ][..]
        )
    );

    let unknown_fld = concat!(
        r#"<c:dLbl><c:idx val="0"/><c:tx><c:rich><a:bodyPr/><a:lstStyle/>"#,
        r#"<a:p><a:fld id="{1}" type="CELLRANGE"><a:t>[CELLRANGE]</a:t></a:fld></a:p>"#,
        r#"</c:rich></c:tx><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbl>"#,
    );
    assert!(matches!(
        pie_with_point_labels(unknown_fld).columns.series[0].labels,
        SeriesLabels::Other
    ));
}

#[test]
fn reads_3d_column_default_data_labels_and_rejects_explicit_dlblpos() {
    use crate::quirks::ChartColumns3D;
    let read_labels = |pos_xml: &str| {
        let dlbls = format!(
            r#"<c:dLbls>{pos_xml}<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls>"#
        );
        let xml = columns_3d_chart(RIGHT_ANGLE_VIEW, "", "").replacen(
            "<c:val>",
            &format!("{dlbls}<c:val>"),
            1,
        );
        let doc = parse(&xml);
        super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
                .with_columns_3d(ChartColumns3D::Picture),
        )
        .unwrap()
        .columns
        .series[0]
            .labels
            .clone()
    };
    assert!(matches!(read_labels(""), SeriesLabels::Values(_)));
    assert!(matches!(
        read_labels(r#"<c:dLblPos val="outEnd"/>"#),
        SeriesLabels::Other
    ));
    assert!(matches!(
        read_labels(r#"<c:dLblPos val="ctr"/>"#),
        SeriesLabels::Other
    ));
}

fn uncached_test_series(idx: usize, name: &str, cached: bool, cats: &[&str]) -> String {
    use std::fmt::Write as _;
    let mut cat_pts = String::new();
    for (i, c) in cats.iter().enumerate() {
        let _ = write!(cat_pts, r#"<c:pt idx="{i}"><c:v>{c}</c:v></c:pt>"#);
    }
    let val = if cached {
        r#"<c:val><c:numRef><c:f>Sheet1!$B$2:$B$3</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>3</c:v></c:pt><c:pt idx="1"><c:v>5</c:v></c:pt></c:numCache></c:numRef></c:val>"#
    } else {
        "<c:val><c:numRef><c:f>Sheet1!$C$2:$C$3</c:f></c:numRef></c:val>"
    };
    format!(
        r#"<c:ser><c:idx val="{idx}"/><c:order val="{idx}"/><c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>{name}</c:v></c:pt></c:strCache></c:strRef></c:tx><c:cat><c:strRef><c:f>Sheet1!$A$2:$A$3</c:f><c:strCache><c:ptCount val="{n}"/>{cat_pts}</c:strCache></c:strRef></c:cat>{val}</c:ser>"#,
        n = cats.len(),
    )
}

fn uncached_test_chart(body: &str) -> String {
    format!(
        r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:style val="2"/><c:chart><c:autoTitleDeleted val="1"/><c:plotArea>{body}<c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:tickLblPos val="nextTo"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:tickLblPos val="nextTo"/><c:crossAx val="1"/></c:valAx></c:plotArea><c:legend><c:legendPos val="b"/><c:overlay val="0"/></c:legend><c:dispBlanksAs val="gap"/></c:chart></c:chartSpace>"#
    )
}

#[test]
fn omits_uncached_series_and_keeps_original_style_palette_slots() {
    use crate::quirks::{ChartBlankPoints, ChartStyleLook};
    use crate::reader::settings::PlotRules;
    use f_office_drawingml::color::{DrawColor, SchemeSlot};

    let rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_blank_points(ChartBlankPoints::AsDisplayed);

    // Middle series uncached: omitted while preserving Accent1 & Accent3 (skipping Accent2).
    let mid = uncached_test_chart(&format!(
        r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>{}{}{}<c:axId val="1"/><c:axId val="2"/></c:barChart>"#,
        uncached_test_series(0, "S1", true, &["A", "B"]),
        uncached_test_series(1, "S2", false, &["A", "B"]),
        uncached_test_series(2, "S3", true, &["A", "B"]),
    ));
    let doc = parse(&mid);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
    let names: Vec<_> = part
        .columns
        .series
        .iter()
        .map(|s| s.name.as_deref())
        .collect();
    assert_eq!(names, vec![Some("S1"), Some("S3")]);
    assert_eq!(
        part.columns.series[0].fill,
        SeriesFill::Color(DrawColor::scheme(SchemeSlot::Accent1))
    );
    assert_eq!(
        part.columns.series[1].fill,
        SeriesFill::Color(DrawColor::scheme(SchemeSlot::Accent3))
    );

    // Leading series uncached: categories are read from the first surviving series.
    let lead = uncached_test_chart(&format!(
        r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>{}{}<c:axId val="1"/><c:axId val="2"/></c:barChart>"#,
        uncached_test_series(0, "Empty", false, &["X", "Y"]),
        uncached_test_series(1, "Live", true, &["C1", "C2"]),
    ));
    let doc = parse(&lead);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
    assert_eq!(part.columns.series.len(), 1);
    assert_eq!(part.columns.series[0].name.as_deref(), Some("Live"));
    assert_eq!(
        part.columns.category_names,
        Some(vec!["C1".to_owned(), "C2".to_owned()])
    );
}

#[test]
fn omits_uncached_line_series_and_fails_closed_without_surviving_series() {
    use crate::quirks::{ChartBlankPoints, ChartStyleLook};
    use crate::reader::settings::PlotRules;

    let rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_blank_points(ChartBlankPoints::AsDisplayed);

    // Line chart: keeps `looks` aligned with surviving series.
    let line_ser = |idx: usize, name: &str, cached: bool| {
        uncached_test_series(idx, name, cached, &["A", "B"]).replacen(
            "<c:cat>",
            r#"<c:marker><c:symbol val="none"/></c:marker><c:cat>"#,
            1,
        )
    };
    let line = uncached_test_chart(&format!(
        r#"<c:lineChart><c:grouping val="standard"/><c:varyColors val="0"/>{}{}{}<c:marker val="0"/><c:axId val="1"/><c:axId val="2"/></c:lineChart>"#,
        line_ser(0, "L1", true),
        line_ser(1, "L2", false),
        line_ser(2, "L3", true),
    ));
    let doc = parse(&line);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
    assert_eq!(part.columns.series.len(), 2);
    let super::ChartGroup::Lines { looks, .. } = &part.columns.group else {
        panic!("expected line group");
    };
    assert_eq!(looks.len(), 2);

    // Fails closed when every series is uncached or when blank points are Unknown.
    let all_uncached = uncached_test_chart(&format!(
        r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>{}<c:axId val="1"/><c:axId val="2"/></c:barChart>"#,
        uncached_test_series(0, "S1", false, &["A", "B"]),
    ));
    let doc = parse(&all_uncached);
    assert_eq!(
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap_err(),
        ChartReason::SeriesValues
    );
    let doc = parse(&line);
    let unknown_rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_blank_points(ChartBlankPoints::Unknown);
    assert_eq!(
        super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            unknown_rules
        )
        .unwrap_err(),
        ChartReason::SeriesValues
    );
}

#[test]
fn reads_multiline_and_trailing_empty_axis_titles() {
    use crate::quirks::ChartAxisTitles;
    use crate::reader::settings::PlotRules;

    let rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_axis_titles(ChartAxisTitles::BesidePlot);
    let read_val_title = |paragraphs: &str| {
        let title = format!(
            r#"<c:title><c:tx><c:rich><a:bodyPr rot="-5400000" vert="horz"/><a:lstStyle/>{paragraphs}</c:rich></c:tx><c:overlay val="0"/></c:title>"#
        );
        let xml = default_chart("b", TITLE)
            .replaced(
                r#"<c:valAx><c:delete val="0"/>"#,
                r#"<c:valAx><c:delete val="0"/><c:axPos val="l"/>"#,
            )
            .replaced("</c:valAx>", &format!("{title}</c:valAx>"));
        let doc = parse(&xml);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .map(|part| part.columns.axis_titles)
    };

    let two_lines = read_val_title(
        "<a:p><a:r><a:t>Amount</a:t></a:r></a:p><a:p><a:r><a:t>(USD)</a:t></a:r></a:p>",
    )
    .unwrap();
    let super::AxisTitles::Drawn {
        value: Some(title), ..
    } = two_lines
    else {
        panic!("expected drawn multi-line value axis title");
    };
    assert_eq!(title.text.lines, vec!["Amount", "(USD)"]);

    let trailing_empty =
        read_val_title("<a:p><a:r><a:t>No.</a:t></a:r></a:p><a:p><a:endParaRPr/></a:p>").unwrap();
    let super::AxisTitles::Drawn {
        value: Some(title), ..
    } = trailing_empty
    else {
        panic!("expected drawn trailing-empty value axis title");
    };
    assert_eq!(title.text.lines, vec!["No.", ""]);

    // All-empty axis titles fail closed as AxisTitles::Other.
    assert_eq!(
        read_val_title("<a:p><a:endParaRPr/></a:p><a:p><a:endParaRPr/></a:p>"),
        Ok(super::AxisTitles::Other)
    );
}

#[test]
fn reads_top_right_legend_and_legend_overlay() {
    use crate::quirks::ChartPlotArea::{DefaultChart, FontLines};
    use crate::reader::settings::PlotRules;

    let named_tr = |overlay: &str| {
        default_chart("tr", TITLE)
            .replaced(
                r#"<c:legendPos val="tr"/>"#,
                &format!(r#"<c:legendPos val="tr"/><c:overlay val="{overlay}"/>"#),
            )
            .replace(
                "<c:val>",
                r#"<c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>S1</c:v></c:pt></c:strCache></c:strRef></c:tx><c:val>"#,
            )
    };
    let tr_xml = named_tr("1");
    let doc = parse(&tr_xml);
    let part = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        PlotRules::with_area(FontLines),
    )
    .unwrap();
    assert_eq!(part.columns.legend, Some(super::LegendPlace::TopRight));
    assert!(part.columns.legend_overlay);
    assert_eq!(
        part.columns.font_lines_rule(),
        Ok(super::PlotRule::FontLines)
    );
    assert_eq!(
        part.columns.default_chart_rule(),
        Err(ChartReason::LegendTopRight)
    );
    assert_eq!(
        PlotRules::with_area(DefaultChart).rule(&part.columns),
        Err(ChartReason::LegendTopRight)
    );

    let ov0_xml = named_tr("0");
    let doc0 = parse(&ov0_xml);
    let part0 = super::read(
        &mut PartReader::new(&doc0),
        doc0.root().unwrap(),
        PlotRules::with_area(FontLines),
    )
    .unwrap();
    assert_eq!(part0.columns.legend, Some(super::LegendPlace::TopRight));
    assert!(!part0.columns.legend_overlay);
}

#[test]
fn reads_title_resolved_runs_and_embedded_newlines() {
    use crate::quirks::ChartTitleText;
    use crate::reader::settings::PlotRules;

    let rules =
        PlotRules::with_area(ChartPlotArea::FontLines).with_title_text(ChartTitleText::Drawn);

    // Paragraph defRPr inherited by p[0] r[0] matches p[1] r[0]'s explicit props.
    let inherited = concat!(
        "<c:title><c:tx><c:rich><a:bodyPr/>",
        r#"<a:p><a:pPr><a:defRPr sz="1400" b="0"><a:solidFill><a:srgbClr val="112233"/></a:solidFill><a:latin typeface="Calibri"/></a:defRPr></a:pPr><a:r><a:rPr lang="en-US"/><a:t>First</a:t></a:r></a:p>"#,
        r#"<a:p><a:r><a:rPr lang="en-US" sz="1400" b="0"><a:solidFill><a:srgbClr val="112233"/></a:solidFill><a:latin typeface="Calibri"/></a:rPr><a:t>Second</a:t></a:r></a:p>"#,
        "</c:rich></c:tx></c:title>",
    );
    let doc = parse(&default_chart("b", inherited));
    let title = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
        .unwrap()
        .columns
        .title
        .unwrap();
    assert_eq!(title.lines, 2);
    let text = title.text.unwrap();
    assert_eq!(text.lines, ["First", "Second"]);
    assert!(!text.bold);

    // Literal newline inside <a:t> splits into separate lines and updates title.lines.
    let newline = rich_title("", r#" sz="1400" b="0""#, "", &["One&#10;Two"]);
    let doc = parse(&default_chart("b", &newline));
    let title = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
        .unwrap()
        .columns
        .title
        .unwrap();
    assert_eq!(title.lines, 2);
    assert_eq!(title.text.unwrap().lines, ["One", "Two"]);
}

#[test]
fn inherits_chart_space_bold_on_titles_and_axis_titles() {
    use crate::quirks::{ChartAxisTitles, ChartTitleText};
    use crate::reader::settings::PlotRules;

    let rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_title_text(ChartTitleText::Drawn)
        .with_axis_titles(ChartAxisTitles::BesidePlot);
    let no_bold_title = rich_title("", r#" sz="1400""#, "", &["Title"]);
    let no_bold_axis = axis_title(UPWARD_BODY, r#"sz="1000""#, "Amount");
    for (space_b, expected_bold) in [("0", false), ("1", true)] {
        let space_txpr = format!(
            r#"<c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr b="{space_b}"/></a:pPr><a:endParaRPr/></a:p></c:txPr>"#
        );
        let xml = with(
            &default_chart("b", &no_bold_title),
            "<c:valAx>",
            &no_bold_axis,
        )
        .replaced(
            "<c:spPr><a:solidFill><a:schemeClr val=\"bg1\"/>",
            &format!("{space_txpr}<c:spPr><a:solidFill><a:schemeClr val=\"bg1\"/>"),
        );
        let doc = parse(&xml);
        let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
        assert_eq!(
            part.columns.title.unwrap().text.unwrap().bold,
            expected_bold,
            "chart title bold for chartSpace b={space_b}"
        );
        let super::AxisTitles::Drawn {
            value: Some(val_title),
            ..
        } = part.columns.axis_titles
        else {
            panic!("expected drawn value axis title for chartSpace b={space_b}");
        };
        assert_eq!(
            val_title.text.bold, expected_bold,
            "axis title bold for chartSpace b={space_b}"
        );
    }
}

#[test]
fn reads_mixed_format_chart_and_axis_title_runs() {
    use crate::quirks::{ChartAxisTitles, ChartTitleText};
    use crate::reader::settings::PlotRules;

    let rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_title_text(ChartTitleText::Drawn)
        .with_axis_titles(ChartAxisTitles::BesidePlot);

    let mixed_chart = concat!(
        "<c:title><c:tx><c:rich><a:bodyPr/>",
        r#"<a:p><a:r><a:rPr sz="1400" b="1"/><a:t>Head</a:t></a:r><a:r><a:rPr sz="1800" b="1"/><a:t> </a:t></a:r><a:r><a:rPr sz="1400" b="0"/><a:t>tail</a:t></a:r></a:p>"#,
        r#"<a:p><a:r><a:rPr sz="1000" b="0" i="1"/><a:t>Sub</a:t></a:r></a:p>"#,
        "</c:rich></c:tx></c:title>",
    );
    let mixed_axis = concat!(
        r#"<c:title><c:tx><c:rich><a:bodyPr rot="-5400000"/>"#,
        r#"<a:p><a:pPr><a:defRPr sz="1000" b="0"/></a:pPr><a:r><a:rPr b="1"/><a:t>Sales</a:t></a:r><a:r><a:rPr/><a:t> (US$)</a:t></a:r></a:p>"#,
        "</c:rich></c:tx></c:title>",
    );
    let xml = with(&default_chart("b", mixed_chart), "<c:valAx>", mixed_axis);
    let doc = parse(&xml);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();

    let ctitle = part.columns.title.unwrap();
    assert_eq!(ctitle.lines, 2);
    let ctext = ctitle.text.unwrap();
    assert_eq!(ctext.lines, ["Head tail", "Sub"]);
    let paras = ctext.styled_lines.unwrap();
    assert_eq!(paras.len(), 2);
    assert_eq!(
        paras[0]
            .runs
            .iter()
            .map(|r| (r.text.as_str(), r.size, r.bold))
            .collect::<Vec<_>>(),
        [("Head", 28, true), (" ", 36, true), ("tail", 28, false)]
    );
    assert_eq!(
        (
            paras[1].runs[0].text.as_str(),
            paras[1].runs[0].size,
            paras[1].runs[0].italic
        ),
        ("Sub", 20, true)
    );

    let super::AxisTitles::Drawn {
        value: Some(val_title),
        ..
    } = part.columns.axis_titles
    else {
        panic!("expected drawn mixed-run value axis title");
    };
    assert_eq!(val_title.text.lines, ["Sales (US$)"]);
    let ax_runs = &val_title.text.styled_lines.unwrap()[0].runs;
    assert_eq!(
        ax_runs
            .iter()
            .map(|r| (r.text.as_str(), r.size, r.bold))
            .collect::<Vec<_>>(),
        [("Sales", 20, true), (" (US$)", 20, false)]
    );
}

#[test]
fn reads_secondary_value_axis_title_upward_downward_and_default() {
    use crate::quirks::{ChartAxisTitles, ChartComboCharts};
    use crate::reader::settings::PlotRules;

    let combo_xml =
        |sec_del: &str, title_xml: &str| combo_secondary_xml("4", "1", sec_del, title_xml);
    let rich = |body_pr: &str| {
        format!(
            r#"<c:title><c:tx><c:rich>{body_pr}<a:p><a:r><a:rPr sz="1000" b="0"/><a:t>Employees</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title>"#
        )
    };
    let base = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_combo_charts(ChartComboCharts::SharedAxes);
    let beside = base.with_axis_titles(ChartAxisTitles::BesidePlot);
    let read_sec = |xml: &str, rules: PlotRules| {
        let doc = parse(xml);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
    };

    for (body_pr, expected_upward) in [
        (r#"<a:bodyPr rot="-5400000"/>"#, true),
        ("<a:bodyPr/>", true),
        (r#"<a:bodyPr rot="5400000"/>"#, false),
    ] {
        let part = read_sec(&combo_xml("0", &rich(body_pr)), beside).unwrap();
        let sec = part
            .columns
            .secondary_axis
            .unwrap()
            .title
            .expect("secondary axis title");
        assert_eq!(sec.upward, expected_upward, "body_pr={body_pr}");
        assert_eq!(sec.title.text.lines, ["Employees"]);
    }

    // Fail closed when target quirk is Unknown, secondary axis is deleted, or rotation is upright.
    let upward_xml = combo_xml("0", &rich(r#"<a:bodyPr rot="-5400000"/>"#));
    assert_eq!(
        read_sec(&upward_xml, base).err(),
        Some(ChartReason::AxisTitle)
    );
    assert_eq!(
        read_sec(
            &combo_xml("1", &rich(r#"<a:bodyPr rot="-5400000"/>"#)),
            beside
        )
        .err(),
        Some(ChartReason::AxisTitle)
    );
    assert_eq!(
        read_sec(&combo_xml("0", &rich(r#"<a:bodyPr rot="0"/>"#)), beside).err(),
        Some(ChartReason::AxisTitle)
    );
}

#[test]
fn reads_multilevel_categories_and_resolves_spans_boundaries_and_flattened_rows() {
    use crate::quirks::ChartBlankPoints;
    use crate::reader::settings::PlotRules;

    let read_ml = |lvls: &str, no_ml: &str, rules: PlotRules| {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <c:chart><c:autoTitleDeleted val="1"/><c:plotArea>
                <c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>
                  <c:ser><c:idx val="0"/><c:order val="0"/>
                    <c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr>
                    <c:cat><c:multiLvlStrRef><c:multiLvlStrCache><c:ptCount val="6"/>{lvls}</c:multiLvlStrCache></c:multiLvlStrRef></c:cat>
                    <c:val><c:numRef><c:numCache><c:ptCount val="6"/>
                      <c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>20</c:v></c:pt>
                      <c:pt idx="2"><c:v>30</c:v></c:pt><c:pt idx="3"><c:v>40</c:v></c:pt>
                      <c:pt idx="4"><c:v>50</c:v></c:pt><c:pt idx="5"><c:v>60</c:v></c:pt>
                    </c:numCache></c:numRef></c:val>
                  </c:ser>
                  <c:axId val="1"/><c:axId val="2"/>
                </c:barChart>
                <c:catAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/>{no_ml}</c:catAx>
                <c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:crossAx val="1"/></c:valAx>
              </c:plotArea></c:chart>
            </c:chartSpace>"#
        );
        let doc = parse(&xml);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .unwrap()
            .columns
    };
    let two_lvls = concat!(
        r#"<c:lvl><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt><c:pt idx="2"><c:v>C</c:v></c:pt><c:pt idx="3"><c:v>D</c:v></c:pt><c:pt idx="4"><c:v>E</c:v></c:pt><c:pt idx="5"><c:v>F</c:v></c:pt></c:lvl>"#,
        r#"<c:lvl><c:pt idx="0"><c:v>West</c:v></c:pt><c:pt idx="1"><c:v>North</c:v></c:pt><c:pt idx="3"><c:v>South</c:v></c:pt></c:lvl>"#,
    );
    let win = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_blank_points(ChartBlankPoints::AsDisplayed);
    let cols = read_ml(two_lvls, r#"<c:noMultiLvlLbl val="0"/>"#, win);
    let levels = cols.category_levels.expect("two-level hierarchy");
    let flat = read_ml(two_lvls, r#"<c:noMultiLvlLbl val="1"/>"#, win)
        .category_levels
        .expect("flattened levels");
    let one_lvl =
        r#"<c:lvl><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:lvl>"#;
    let plain = read_ml(one_lvl, "", win);
    let other = read_ml(two_lvls, "", PlotRules::with_area(ChartPlotArea::FontLines));

    assert_eq!(
        (
            cols.category_names.as_deref(),
            levels.flattened,
            flat.flattened,
            plain.category_levels.is_none(),
            other.category_levels.is_none(),
        ),
        (
            Some(
                &[
                    "A".into(),
                    "B".into(),
                    "C".into(),
                    "D".into(),
                    "E".into(),
                    "F".into()
                ][..]
            ),
            false,
            true,
            true,
            true,
        )
    );
    assert_eq!(
        levels.spans(1, 6),
        vec![(0, 1, "West"), (1, 3, "North"), (3, 6, "South")]
    );
    assert_eq!(
        (0..=6)
            .map(|e| levels.boundary_depth(e, 6))
            .collect::<Vec<_>>(),
        vec![Some(1), Some(1), None, Some(1), None, None, Some(1)]
    );
    assert_eq!(
        levels.flattened_rows(6),
        vec![
            vec!["A", "West"],
            vec!["B", "North"],
            vec!["C "],
            vec!["D", "South"],
            vec!["E "],
            vec!["F "],
        ]
    );
}

/// A clustered column chart of one series of two points, whose series holds `sp_pr` and `dpt`,
/// read under `rules`.
fn read_pattern_columns(
    sp_pr: &str,
    dpt: &str,
    rules: crate::reader::settings::PlotRules,
) -> Result<Part, ChartReason> {
    let doc = parse(&format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
          <c:chart><c:autoTitleDeleted val="1"/><c:plotArea>
            <c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>
              <c:ser><c:idx val="0"/><c:order val="0"/>{sp_pr}{dpt}
                <c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:strCache></c:strRef></c:cat>
                <c:val><c:numRef><c:numCache><c:ptCount val="2"/><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>20</c:v></c:pt></c:numCache></c:numRef></c:val>
              </c:ser>
              <c:axId val="1"/><c:axId val="2"/>
            </c:barChart>
            <c:catAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx>
            <c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:crossAx val="1"/></c:valAx>
          </c:plotArea></c:chart>
        </c:chartSpace>"#
    ));
    super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
}

/// The plot rules under which a chart's pattern fills read.
fn pattern_rules() -> crate::reader::settings::PlotRules {
    use crate::quirks::{ChartBlankPoints, ChartStyleLook};
    crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_blank_points(ChartBlankPoints::AsDisplayed)
        .with_style_look(ChartStyleLook::StyleTwo)
}

/// A series pattern of the preset `dkUpDiag` with a foreground color and no background color.
const PATTERN_NO_BACKGROUND: &str = r#"<c:spPr><a:pattFill prst="dkUpDiag"><a:fgClr><a:srgbClr val="C00000"/></a:fgClr></a:pattFill></c:spPr>"#;

#[test]
fn reads_bar_pattern_fills_with_a_white_default_background_and_point_overrides() {
    use super::BarPointFill;
    use f_office_drawingml::color::DrawColor;
    use f_office_drawingml::pattern::PatternPreset;

    let read_pf = read_pattern_columns;
    let win = pattern_rules();
    // Series-level pattern with omitted bgClr defaults bg to white.
    let patt_no_bg = PATTERN_NO_BACKGROUND;
    let SeriesFill::Pattern(patt) = read_pf(patt_no_bg, "", win).unwrap().columns.series[0]
        .fill
        .clone()
    else {
        panic!("expected SeriesFill::Pattern");
    };
    assert_eq!(
        (patt.preset, patt.bg),
        (
            PatternPreset::DkUpDiag,
            DrawColor::rgb(f_office_paint::Rgb::WHITE)
        )
    );

    // Mixed series pattern + solid dPt override resolves into BarPoints with vary_legend on single series.
    let dpt = r#"<c:dPt><c:idx val="1"/><c:spPr><a:solidFill><a:srgbClr val="0070C0"/></a:solidFill></c:spPr></c:dPt>"#;
    let SeriesFill::BarPoints {
        base,
        points,
        vary_legend,
    } = read_pf(patt_no_bg, dpt, win).unwrap().columns.series[0]
        .fill
        .clone()
    else {
        panic!("expected SeriesFill::BarPoints");
    };
    assert!(
        vary_legend
            && matches!(*base, BarPointFill::Pattern(_))
            && matches!(points[0], BarPointFill::Pattern(_))
            && matches!(points[1], BarPointFill::Color(_))
    );
}

#[test]
fn reads_every_preset_of_the_schema_and_refuses_unknown_presets_and_other_targets() {
    let read_pf = read_pattern_columns;
    let win = pattern_rules();
    // Every preset of the schema reads; a name that is no preset and a non-blank-points
    // target fail closed.
    let zig_zag = r#"<c:spPr><a:pattFill prst="zigZag"><a:fgClr><a:srgbClr val="000000"/></a:fgClr></a:pattFill></c:spPr>"#;
    assert!(matches!(
        read_pf(zig_zag, "", win).unwrap().columns.series[0].fill,
        SeriesFill::Pattern(_)
    ));
    let unknown = r#"<c:spPr><a:pattFill prst="stripes"><a:fgClr><a:srgbClr val="000000"/></a:fgClr></a:pattFill></c:spPr>"#;
    assert_eq!(
        read_pf(unknown, "", win).err(),
        Some(ChartReason::SeriesFill)
    );
    assert_eq!(
        read_pf(
            PATTERN_NO_BACKGROUND,
            "",
            crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        )
        .err(),
        Some(ChartReason::SeriesFill)
    );
}

#[test]
fn reads_stacked_and_percent_stacked_3d_columns_with_percent_format_and_low_labels() {
    use crate::quirks::{ChartColumns3D, ChartLabelFormats, ChartLowLabels, ChartStackedBars};
    use crate::reader::settings::PlotRules;
    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_columns_3d(ChartColumns3D::Picture)
        .with_stacked_bars(ChartStackedBars::Stacked)
        .with_low_labels(ChartLowLabels::BelowPlot)
        .with_label_formats(ChartLabelFormats::Codes, Some(separators));
    let make = |grouping: &str, cat_extra: &str| {
        columns_3d_chart(RIGHT_ANGLE_VIEW, "", "")
            .replaced(
                r#"<c:grouping val="clustered"/>"#,
                &format!(r#"<c:grouping val="{grouping}"/>"#),
            )
            .replaced("</c:catAx>", &format!("{cat_extra}</c:catAx>"))
    };

    // Stacked 3-D columns require ChartStackedBars::Stacked.
    let stacked_xml = make("stacked", r#"<c:tickLblPos val="low"/>"#);
    let doc = parse(&stacked_xml);
    let stacked = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
    assert!(matches!(
        stacked.columns.group,
        ChartGroup::Columns3D {
            stacking: super::BarStacking::Stacked,
            ..
        }
    ));
    assert!(stacked.columns.axis_forms.low_labels);
    let without_stacked = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_columns_3d(ChartColumns3D::Picture)
        .with_low_labels(ChartLowLabels::BelowPlot);
    assert_eq!(
        super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            without_stacked
        ),
        Err(ChartReason::OtherGroup)
    );

    // Percent-stacked 3-D columns default omitted/General value axis format to "0%".
    let pct_xml = make("percentStacked", "");
    let pct_doc = parse(&pct_xml);
    let pct = super::read(
        &mut PartReader::new(&pct_doc),
        pct_doc.root().unwrap(),
        rules,
    )
    .unwrap();
    assert!(matches!(
        pct.columns.group,
        ChartGroup::Columns3D {
            stacking: super::BarStacking::PercentStacked,
            ..
        }
    ));
    let written = pct
        .columns
        .value_format
        .as_ref()
        .unwrap()
        .write(super::Decimal {
            digits: 1,
            exponent: 0,
        })
        .unwrap();
    let text: String = written
        .pieces
        .iter()
        .filter_map(|p| match p {
            super::LabelPiece::Text(t) => Some(t.as_str()),
            super::LabelPiece::Blank(_) => None,
        })
        .collect();
    assert_eq!(text, "100%");
}

#[test]
fn reads_3d_column_solid_walls_and_h_percent() {
    use crate::quirks::ChartColumns3D;
    use crate::reader::settings::PlotRules;
    let rules =
        PlotRules::with_area(ChartPlotArea::FontLines).with_columns_3d(ChartColumns3D::Picture);
    let view = RIGHT_ANGLE_VIEW.replaced(
        r#"<c:rAngAx val="1"/>"#,
        r#"<c:rAngAx val="1"/><c:hPercent val="48"/>"#,
    );
    let walls = r#"<c:sideWall><c:spPr><a:solidFill><a:srgbClr val="C0C0C0"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="808080"/></a:solidFill></a:ln></c:spPr></c:sideWall>"#;
    let xml = columns_3d_chart(&view, "", walls);
    let doc = parse(&xml);
    let ChartGroup::Columns3D {
        view,
        walls: parsed_walls,
        ..
    } = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
        .unwrap()
        .columns
        .group
    else {
        panic!("expected Columns3D with solid wall and hPercent");
    };
    assert_eq!(view.height_percent, Some(48));
    assert!(parsed_walls[1].fill.is_some() && parsed_walls[1].line.is_some());
}

#[test]
fn reads_line_drop_and_hi_low_lines_under_style_look() {
    use crate::quirks::ChartStyleLook;
    use crate::reader::settings::PlotRules;
    use f_office_drawingml::color::{DrawColor, SchemeSlot};
    use f_office_drawingml::shape::{Geometry, ShapeLook};
    use f_office_drawingml::theme::ShapeTheme;
    use f_office_paint::Rgb;
    use f_office_units::Length;

    let style_rules =
        PlotRules::with_area(ChartPlotArea::FontLines).with_style_look(ChartStyleLook::StyleTwo);
    let read_extras = |extra: &str| {
        let xml = line_chart().replaced("</c:lineChart>", &format!("{extra}</c:lineChart>"));
        let doc = parse(&xml);
        let part =
            super::read(&mut PartReader::new(&doc), doc.root().unwrap(), style_rules).unwrap();
        let ChartGroup::Lines { extras, .. } = part.columns.group else {
            panic!("expected line group");
        };
        extras.expect("expected line extras")
    };

    // Bare <c:dropLines/> and <c:hiLowLines/> resolve to the theme's first line style in Dark1.
    let bare = read_extras("<c:dropLines/><c:hiLowLines/>");
    let expected_bare = ShapeLook::in_line_style(
        Geometry::Line,
        None,
        (DrawColor::scheme(SchemeSlot::Dark1), 1),
    );
    assert_eq!(bare.drop_lines, Some(expected_bare.clone()));
    assert_eq!(bare.hi_low_lines, Some(expected_bare));

    // Custom solid stroke and explicit noFill both read cleanly.
    let custom = read_extras(
        r#"<c:dropLines><c:spPr><a:ln w="19050"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill></a:ln></c:spPr></c:dropLines><c:hiLowLines><c:spPr><a:ln><a:noFill/></a:ln></c:spPr></c:hiLowLines>"#,
    );
    let theme = ShapeTheme::default();
    let (rgb, _, width) = custom
        .drop_lines
        .as_ref()
        .and_then(|l| l.line(&theme))
        .expect("custom drop line stroke");
    assert_eq!(
        rgb,
        Rgb {
            r: 0xC0,
            g: 0,
            b: 0
        }
    );
    assert_eq!(width, Length::from_emus(19_050).unwrap());
    assert_eq!(
        custom.hi_low_lines.as_ref().and_then(|l| l.line(&theme)),
        None
    );
}

#[test]
fn rejects_unsupported_line_extras() {
    use crate::quirks::ChartStyleLook;
    use crate::reader::settings::PlotRules;

    let style_rules =
        PlotRules::with_area(ChartPlotArea::FontLines).with_style_look(ChartStyleLook::StyleTwo);
    let read_err = |extra: &str, rules: PlotRules| {
        let xml = line_chart().replaced("</c:lineChart>", &format!("{extra}</c:lineChart>"));
        let doc = parse(&xml);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).err()
    };

    for extra in [
        "<c:upDownBars/>",
        r#"<c:dropLines><c:spPr><a:ln w="12700"><a:solidFill><a:srgbClr val="000000"/></a:solidFill><a:prstDash val="dash"/></a:ln></c:spPr></c:dropLines>"#,
        r#"<c:hiLowLines><c:spPr><a:ln w="12700" cmpd="dbl"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></c:spPr></c:hiLowLines>"#,
        r#"<c:dropLines><c:spPr><a:ln w="12700"><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="000000"/></a:gs><a:gs pos="100000"><a:srgbClr val="FFFFFF"/></a:gs></a:gsLst></a:gradFill></a:ln></c:spPr></c:dropLines>"#,
    ] {
        assert_eq!(read_err(extra, style_rules), Some(ChartReason::LineExtras));
    }
    assert_eq!(
        read_err(
            "<c:hiLowLines/>",
            PlotRules::with_area(ChartPlotArea::FontLines)
        ),
        Some(ChartReason::LineExtras)
    );
}

#[test]
fn reads_unequal_series_lengths_under_blank_points_and_rejects_without() {
    use crate::quirks::ChartBlankPoints;
    use crate::reader::settings::PlotRules;

    let xml = line_chart().replaced(
        r#"<c:ptCount val="2"/><c:pt idx="0"><c:v>4.3</c:v></c:pt><c:pt idx="1"><c:v>2.5</c:v></c:pt>"#,
        r#"<c:ptCount val="1"/><c:pt idx="0"><c:v>4.3</c:v></c:pt>"#,
    );
    let doc = parse(&xml);

    let without_blanks = PlotRules::with_area(ChartPlotArea::FontLines);
    assert_eq!(
        super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            without_blanks
        )
        .err(),
        Some(ChartReason::SeriesLengths)
    );

    let with_blanks = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_blank_points(ChartBlankPoints::AsDisplayed);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), with_blanks).unwrap();
    assert_eq!(part.columns.categories, 2);
    assert_eq!(part.columns.series[0].values.len(), 1);
    assert_eq!(part.columns.series[1].values.len(), 2);

    // Even under dispBlanksAs="zero", trailing missing points past a series' ptCount stay absent.
    let zero_xml = xml.replaced("</c:chart>", r#"<c:dispBlanksAs val="zero"/></c:chart>"#);
    let zero_doc = parse(&zero_xml);
    let zero_part = super::read(
        &mut PartReader::new(&zero_doc),
        zero_doc.root().unwrap(),
        with_blanks,
    )
    .unwrap();
    assert_eq!(zero_part.columns.categories, 2);
    assert_eq!(zero_part.columns.series[0].values.len(), 1);
}

fn area_test_xml(grouping: &str, cross_between: Option<&str>, extras: &str, low: bool) -> String {
    let mut xml = line_chart()
        .replaced("<c:lineChart>", "<c:areaChart>")
        .replaced("</c:lineChart>", &format!("{extras}</c:areaChart>"))
        .replaced(
            r#"<c:grouping val="standard"/>"#,
            &format!(r#"<c:grouping val="{grouping}"/>"#),
        );
    if let Some(cb) = cross_between {
        xml = xml.replaced(
            "</c:valAx>",
            &format!(r#"<c:crossBetween val="{cb}"/></c:valAx>"#),
        );
    }
    if low {
        xml = xml.replaced("</c:catAx>", r#"<c:tickLblPos val="low"/></c:catAx>"#);
    }
    xml
}

fn area_style_rules() -> crate::reader::settings::PlotRules {
    use crate::quirks::{ChartLowLabels, ChartStackedBars, ChartStyleLook};
    crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_low_labels(ChartLowLabels::BelowPlot)
        .with_stacked_bars(ChartStackedBars::Stacked)
}

#[test]
fn reads_area_chart_standard_drop_lines_and_low_labels() {
    use super::BarStacking;
    use f_office_drawingml::theme::ShapeTheme;
    use f_office_paint::Rgb;
    use f_office_units::Length;

    let drop_xml = r#"<c:dropLines><c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="595959"/></a:solidFill></a:ln></c:spPr></c:dropLines>"#;
    let doc = parse(&area_test_xml("standard", None, drop_xml, true));
    let part = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        area_style_rules(),
    )
    .unwrap();
    let ChartGroup::Areas {
        stacking,
        mid_cat,
        outlines,
        drop_lines,
    } = &part.columns.group
    else {
        panic!("expected ChartGroup::Areas");
    };
    assert_eq!(*stacking, BarStacking::Clustered);
    assert!(*mid_cat);
    assert_eq!(outlines.len(), 2);
    assert!(part.columns.axis_forms.low_labels);
    let theme = ShapeTheme::default();
    let (rgb, _, width) = drop_lines
        .as_deref()
        .and_then(|l| l.line(&theme))
        .expect("dropLines stroke");
    assert_eq!(
        rgb,
        Rgb {
            r: 0x59,
            g: 0x59,
            b: 0x59
        }
    );
    assert_eq!(width, Length::from_emus(9_525).unwrap());
}

#[test]
fn reads_area_chart_stackings_cross_between_and_fails_closed() {
    use super::BarStacking;
    use crate::reader::settings::PlotRules;

    for (grouping, expected) in [
        ("stacked", BarStacking::Stacked),
        ("percentStacked", BarStacking::PercentStacked),
    ] {
        let doc = parse(&area_test_xml(grouping, Some("between"), "", false));
        let part = super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            area_style_rules(),
        )
        .unwrap();
        let ChartGroup::Areas {
            stacking, mid_cat, ..
        } = &part.columns.group
        else {
            panic!("expected ChartGroup::Areas");
        };
        assert_eq!(*stacking, expected);
        assert!(!*mid_cat);
    }

    let doc = parse(&area_test_xml("standard", None, "", false));
    let plain_rules = PlotRules::with_area(ChartPlotArea::FontLines);
    assert_eq!(
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), plain_rules).err(),
        Some(ChartReason::OtherGroup)
    );
}

#[test]
fn reads_plot_area_legend_box_and_bar_series_outlines_under_style_look() {
    use crate::quirks::ChartStyleLook;
    use crate::reader::settings::PlotRules;
    use f_office_drawingml::theme::ShapeTheme;
    use f_office_paint::{Opacity, Rgb};
    use f_office_units::Length;

    let plot_sppr = r#"<c:spPr><a:solidFill><a:srgbClr val="F2F2F2"/></a:solidFill><a:ln w="12700"><a:solidFill><a:srgbClr val="224466"/></a:solidFill></a:ln></c:spPr></c:plotArea>"#;
    let legend_sppr = r#"<c:spPr><a:solidFill><a:srgbClr val="FFF2CC"/></a:solidFill><a:ln w="3175"><a:solidFill><a:srgbClr val="BF9000"/></a:solidFill></a:ln></c:spPr></c:legend>"#;
    let outlined_first = r#"<c:spPr><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:ln><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></c:spPr>"#;
    let xml = default_chart("b", TITLE)
        .replaced("</c:plotArea>", plot_sppr)
        .replaced("</c:legend>", legend_sppr)
        .replacen(FIRST_FILL, outlined_first, 1);

    let style_rules =
        PlotRules::with_area(ChartPlotArea::FontLines).with_style_look(ChartStyleLook::StyleTwo);
    let doc = parse(&xml);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), style_rules).unwrap();
    let theme = ShapeTheme::default();
    let rgb = |r, g, b| Rgb { r, g, b };
    let emu = |n| Length::from_emus(n).unwrap();

    let plot_look = part.columns.plot_area_look.as_deref().unwrap();
    let legend_look = part.columns.legend_box_look.as_deref().unwrap();
    assert_eq!(
        (
            plot_look.fill(&theme),
            plot_look.line(&theme),
            legend_look.fill(&theme),
            legend_look.line(&theme),
        ),
        (
            Some((rgb(0xF2, 0xF2, 0xF2), Opacity::FULL)),
            Some((rgb(0x22, 0x44, 0x66), Opacity::FULL, emu(12_700))),
            Some((rgb(0xFF, 0xF2, 0xCC), Opacity::FULL)),
            Some((rgb(0xBF, 0x90, 0x00), Opacity::FULL, emu(3_175))),
        )
    );

    // Series 0 has an explicit outline with omitted `w` (defaulting to 0.75 pt = 9525 EMU);
    // series 1 has none.
    let outlines: Vec<_> = part
        .columns
        .series_outlines
        .iter()
        .map(|o| o.as_ref().and_then(|l| l.line(&theme)))
        .collect();
    assert_eq!(
        outlines,
        vec![Some((Rgb::BLACK, Opacity::FULL, emu(9_525))), None]
    );

    // Fails closed when `ChartStyleLook::StyleTwo` is off.
    let plain_rules = PlotRules::with_area(ChartPlotArea::FontLines);
    let plain = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), plain_rules).unwrap();
    assert_eq!(
        (
            plain.columns.plot_area_look.is_none(),
            plain.columns.legend_box_look.is_none(),
            plain.columns.series_outlines.len(),
        ),
        (true, true, 0)
    );
}

#[test]
fn reads_per_point_num_cache_format_code_for_linked_labels_and_value_axis() {
    use crate::quirks::ChartLabelFormats;
    use crate::reader::settings::PlotRules;

    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let rules = PlotRules::with_area(ChartPlotArea::FontLines)
        .with_label_formats(ChartLabelFormats::Codes, Some(separators));
    let make = |dlbls_fmt: &str, pt0_fmt: &str| {
        let dlbls = format!(
            r#"<c:dLbls>{dlbls_fmt}<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls>"#
        );
        let xml = default_chart("b", TITLE)
            .replacen("<c:val>", &format!("{dlbls}<c:val>"), 1)
            .replacen(
                r#"<c:pt idx="0"><c:v>4.3</c:v></c:pt><c:pt idx="1"><c:v>2.5</c:v></c:pt>"#,
                &format!(
                    r#"<c:pt idx="0"{pt0_fmt}><c:v>4.3</c:v></c:pt><c:pt idx="1" formatCode="0"><c:v>2.5</c:v></c:pt>"#
                ),
                1,
            );
        let doc = parse(&xml);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .unwrap()
            .columns
    };
    let fmt_str = |f: &super::LabelFormat, v: &str| {
        f.write(Decimal::parse(v).unwrap()).map(|w| {
            w.pieces
                .into_iter()
                .filter_map(|p| match p {
                    super::LabelPiece::Text(t) => Some(t),
                    super::LabelPiece::Blank(_) => None,
                })
                .collect::<String>()
        })
    };

    // Linked dLbls (omitted numFmt) picks up pt[0] ("0.00") on both point 0 and the value axis,
    // and pt[1] ("0") on point 1.
    let linked = make("", r#" formatCode="0.00""#);
    let SeriesLabels::Values(labels) = &linked.series[0].labels else {
        panic!("expected value labels");
    };
    assert_eq!(
        (
            fmt_str(linked.value_format.as_ref().unwrap(), "5"),
            fmt_str(labels.format_for(0), "4.3"),
            fmt_str(labels.format_for(1), "2.5"),
        ),
        (Some("5.00".into()), Some("4.30".into()), Some("3".into()),)
    );

    // Unlinked dLbls (`sourceLinked="0"`) ignores per-point formatCode overrides.
    let unlinked = make(r#"<c:numFmt formatCode="0.0" sourceLinked="0"/>"#, "");
    let SeriesLabels::Values(labels) = &unlinked.series[0].labels else {
        panic!("expected value labels");
    };
    assert_eq!(
        (
            labels.point_formats.len(),
            fmt_str(labels.format_for(1), "2.5"),
        ),
        (0, Some("2.5".into()))
    );
}

#[test]
fn reads_text_category_date_axis_and_rejects_numeric_or_scaled_date_axis() {
    let base_date = default_chart("b", TITLE)
        .replaced("<c:catAx>", "<c:dateAx>")
        .replaced("</c:catAx>", "<c:baseTimeUnit val=\"days\"/></c:dateAx>");
    let str_cat = r#"<c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strCache></c:strRef></c:cat>"#;
    let num_cat = r#"<c:cat><c:numRef><c:numCache><c:formatCode>yyyy-mm-dd</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>44927</c:v></c:pt><c:pt idx="1"><c:v>44986</c:v></c:pt></c:numCache></c:numRef></c:cat>"#;

    let read = |xml: &str| {
        let doc = parse(xml);
        read_on(
            ChartPlotArea::FontLines,
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
        )
    };

    // Unscaled minMax <c:dateAx> with string categories reads as a normal category axis.
    let ok_xml = base_date.replaced_all("<c:val>", &format!("{str_cat}<c:val>"));
    let part = read(&ok_xml).expect("string-category dateAx should read");
    assert_eq!(
        part.columns.category_names.as_deref(),
        Some(&["Q1".to_owned(), "Q2".to_owned()][..])
    );

    // Numeric categories, omitted categories, and explicit scaling on <c:dateAx> fail closed.
    let num_xml = base_date.replaced_all("<c:val>", &format!("{num_cat}<c:val>"));
    let scaled_xml = ok_xml.replaced(
        "<c:dateAx>",
        "<c:dateAx><c:scaling><c:orientation val=\"minMax\"/><c:min val=\"1\"/></c:scaling>",
    );
    let reversed_xml = ok_xml.replaced(
        "<c:dateAx>",
        "<c:dateAx><c:scaling><c:orientation val=\"maxMin\"/></c:scaling>",
    );
    for bad in [&base_date, &num_xml, &scaled_xml, &reversed_xml] {
        assert_eq!(read(bad).err(), Some(ChartReason::Axes));
    }
}

#[test]
fn reads_3d_column_data_table_and_rejects_outer_manual_layout() {
    use crate::quirks::{ChartColumns3D, ChartStyleLook};

    let base_3d = columns_3d_chart(RIGHT_ANGLE_VIEW, "", "").replaced(
        "</c:plotArea>",
        r#"<c:dTable><c:showHorzBorder val="1"/><c:showVertBorder val="1"/><c:showOutline val="1"/><c:showKeys val="1"/></c:dTable></c:plotArea>"#,
    );
    let read = |xml: &str| {
        let doc = parse(xml);
        super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
                .with_columns_3d(ChartColumns3D::Picture)
                .with_style_look(ChartStyleLook::StyleTwo),
        )
    };

    // Automatic plot area reads <c:dTable> on a 3-D column chart.
    let auto = read(&base_3d).expect("automatic 3-D column data table should read");
    assert!(auto.columns.data_table.is_some());

    // Manual inner plot area also reads <c:dTable> on a 3-D column chart.
    let inner_xml = base_3d.replaced(
        "<c:plotArea>",
        r#"<c:plotArea><c:layout><c:manualLayout><c:layoutTarget val="inner"/><c:xMode val="edge"/><c:yMode val="edge"/><c:x val="0.18"/><c:y val="0.08"/><c:w val="0.76"/><c:h val="0.60"/></c:manualLayout></c:layout>"#,
    );
    let inner = read(&inner_xml).expect("manual inner 3-D column data table should read");
    assert!(inner.columns.data_table.is_some());

    // Manual outer plot area keeps failing closed with ChartReason::DataTable.
    let outer_xml = inner_xml.replaced(r#"val="inner""#, r#"val="outer""#);
    assert_eq!(read(&outer_xml).err(), Some(ChartReason::DataTable));
}

#[test]
fn reads_rotated_data_label_turns_and_point_inheritance() {
    use super::{DataLabelTurn, PointLabelOverride, SeriesLabels};

    let base = default_chart("b", TITLE);
    let read_turn = |series_body: &str, point_body: &str| {
        let dlbl = if point_body.is_empty() {
            String::new()
        } else {
            format!(
                r#"<c:dLbl><c:idx val="0"/><c:txPr>{point_body}<a:p><a:pPr><a:defRPr/></a:pPr></a:p></c:txPr><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbl>"#
            )
        };
        let xml = base.replaced(
            "<c:gapWidth",
            &format!(
                r#"<c:dLbls>{dlbl}<c:txPr>{series_body}<a:p><a:pPr><a:defRPr/></a:pPr></a:p></c:txPr><c:showVal val="1"/></c:dLbls><c:gapWidth"#
            ),
        );
        let doc = parse(&xml);
        let part = read(&mut PartReader::new(&doc), doc.root().unwrap()).unwrap();
        let SeriesLabels::Values(labels) = &part.columns.series[0].labels else {
            panic!("expected SeriesLabels::Values");
        };
        let pt_turn = labels.point_overrides.first().map(|(_, ov)| match ov {
            PointLabelOverride::Custom(spec) => spec.label.turn,
            PointLabelOverride::Deleted => panic!("unexpected Deleted"),
        });
        (labels.turn, pt_turn)
    };

    let cases = [
        (
            r#"<a:bodyPr rot="-5400000"/>"#,
            "",
            (DataLabelTurn::Upward, None),
        ),
        (
            r#"<a:bodyPr rot="5400000"/>"#,
            "",
            (DataLabelTurn::Downward, None),
        ),
        (
            r#"<a:bodyPr vert="vert270"/>"#,
            "",
            (DataLabelTurn::Upward, None),
        ),
        (
            r#"<a:bodyPr vert="vert"/>"#,
            "",
            (DataLabelTurn::Downward, None),
        ),
        (
            r#"<a:bodyPr rot="0" vert="horz"/>"#,
            "",
            (DataLabelTurn::None, None),
        ),
        (
            r#"<a:bodyPr rot="-5400000"/>"#,
            r#"<a:bodyPr lIns="0"/>"#,
            (DataLabelTurn::Upward, Some(DataLabelTurn::Upward)),
        ),
        (
            r#"<a:bodyPr rot="-5400000"/>"#,
            r#"<a:bodyPr rot="0"/>"#,
            (DataLabelTurn::Upward, Some(DataLabelTurn::None)),
        ),
        (
            r#"<a:bodyPr rot="-5400000"/>"#,
            r#"<a:bodyPr rot="5400000"/>"#,
            (DataLabelTurn::Upward, Some(DataLabelTurn::Downward)),
        ),
    ];
    for (series_body, point_body, expected) in cases {
        assert_eq!(read_turn(series_body, point_body), expected);
    }
}

#[test]
fn reads_num_lit_values_and_format_codes_for_columns_and_scatter() {
    use crate::quirks::{ChartLabelFormats, ChartScatter};

    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let col_xml = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Rev</c:v></c:tx><c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr><c:dLbls><c:dLblPos val="outEnd"/><c:showVal val="1"/></c:dLbls><c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:formatCode>0.0</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>12.5</c:v></c:pt><c:pt idx="1" formatCode="0.00"><c:v>24</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:numFmt formatCode="0.0" sourceLinked="1"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#;
    let col_doc = parse(col_xml);
    let col_part = super::read(
        &mut PartReader::new(&col_doc),
        col_doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_label_formats(ChartLabelFormats::Codes, Some(separators)),
    )
    .expect("column chart with c:numLit should read");
    assert_eq!(col_part.columns.series[0].values.len(), 2);
    assert!(col_part.columns.value_format.is_some());
    let SeriesLabels::Values(lbl) = &col_part.columns.series[0].labels else {
        panic!("expected series value labels");
    };
    assert_eq!(lbl.point_formats.len(), 1);
    assert_eq!(lbl.point_formats[0].0, 1);

    let scatter_xml = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:scatterChart><c:scatterStyle val="lineMarker"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Pt</c:v></c:tx><c:spPr><a:ln w="28575" cap="rnd"><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:symbol val="none"/></c:marker><c:xVal><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>1.5</c:v></c:pt><c:pt idx="1"><c:v>3.5</c:v></c:pt></c:numLit></c:xVal><c:yVal><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>-0.2</c:v></c:pt><c:pt idx="1"><c:v>0.4</c:v></c:pt></c:numLit></c:yVal></c:ser><c:axId val="1"/><c:axId val="2"/></c:scatterChart><c:valAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:valAx><c:valAx><c:axId val="2"/><c:scaling/><c:delete val="0"/><c:axPos val="l"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#;
    let sc_doc = parse(scatter_xml);
    let sc_part = super::read(
        &mut PartReader::new(&sc_doc),
        sc_doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_scatter(ChartScatter::Drawn),
    )
    .expect("scatter chart with c:numLit should read");
    assert_eq!(sc_part.columns.series[0].values.len(), 2);
}

#[test]
fn reads_scatter_x_major_gridlines_explicit_and_bare() {
    use crate::quirks::{ChartScatter, ChartStyleLook};

    let x_axis = r#"<c:axPos val="b"/>"#;
    let explicit = scatter_chart().replacen(
        x_axis,
        &format!(
            r#"{x_axis}<c:majorGridlines><c:spPr><a:ln w="19050"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill></a:ln></c:spPr></c:majorGridlines>"#
        ),
        1,
    );
    let doc = parse(&explicit);
    let part = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_scatter(ChartScatter::Drawn)
            .with_style_look(ChartStyleLook::StyleTwo),
    )
    .expect("explicit scatter x-axis major gridlines should read");
    assert!(part.columns.x_gridlines.is_some());

    let bare = scatter_chart()
        .replacen("<c:chart>", r#"<c:style val="2"/><c:chart>"#, 1)
        .replacen(x_axis, &format!("{x_axis}<c:majorGridlines/>"), 1);
    let bare_doc = parse(&bare);
    let bare_part = super::read(
        &mut PartReader::new(&bare_doc),
        bare_doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_scatter(ChartScatter::Drawn)
            .with_style_look(ChartStyleLook::StyleTwo),
    )
    .expect("bare scatter x-axis major gridlines under style 2 should read");
    let expected_bare = f_office_drawingml::shape::ShapeLook::in_line_style(
        f_office_drawingml::shape::Geometry::Line,
        None,
        (
            f_office_drawingml::color::DrawColor::scheme(
                f_office_drawingml::color::SchemeSlot::Dark1,
            )
            .tinted(crate::params::CHART_STYLE_LINE_TINT),
            1,
        ),
    );
    assert_eq!(bare_part.columns.x_gridlines, Some(expected_bare));
}

fn read_axis_text_columns(
    space_rpr: &str,
    cat_rpr: &str,
    val_rpr: &str,
    val_del: &str,
) -> super::Columns {
    let xml = format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>S1</c:v></c:tx><c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr><c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>20</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:scaling/><c:delete val="0"/><c:axPos val="b"/><c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr>{cat_rpr}</a:pPr><a:endParaRPr/></a:p></c:txPr><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling/><c:delete val="{val_del}"/><c:axPos val="l"/><c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr>{val_rpr}</a:pPr><a:endParaRPr/></a:p></c:txPr><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart><c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr{space_rpr}/></a:pPr><a:endParaRPr/></a:p></c:txPr></c:chartSpace>"#
    );
    let doc = parse(&xml);
    super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_deleted_axis(crate::quirks::ChartDeletedAxis::PlotRoom),
    )
    .expect("chart with axis text properties should read")
    .columns
}

#[test]
fn reads_independent_category_and_value_axis_fonts() {
    use crate::props::FontRef;

    let read_fonts = |cat_font: &str, val_font: &str, val_del: &str| {
        let cols = read_axis_text_columns(
            "",
            &format!(r#"<a:defRPr sz="900"><a:latin typeface="{cat_font}"/></a:defRPr>"#),
            &format!(r#"<a:defRPr sz="900"><a:latin typeface="{val_font}"/></a:defRPr>"#),
            val_del,
        );
        (cols.font, cols.category_font)
    };
    assert_eq!(
        read_fonts("Arial", "Calibri", "0"),
        (
            FontRef::Name("Calibri".into()),
            Some(FontRef::Name("Arial".into())),
        )
    );
    assert_eq!(
        read_fonts("Calibri", "Calibri", "0"),
        (FontRef::Name("Calibri".into()), None)
    );
    assert_eq!(
        read_fonts("Arial", "Calibri", "1"),
        (FontRef::Name("Arial".into()), None)
    );
}

#[test]
fn reads_axis_bold_italic_and_chart_space_inheritance() {
    use super::{AxisStyles, AxisTextStyle};

    let read_styles = |space_rpr: &str, cat_attr: &str, val_attr: &str| {
        read_axis_text_columns(
            space_rpr,
            &format!(r#"<a:defRPr sz="900"{cat_attr}/>"#),
            &format!(r#"<a:defRPr sz="900"{val_attr}/>"#),
            "0",
        )
        .axis_styles
    };
    assert_eq!(
        read_styles("", r#" b="1""#, r#" i="1""#),
        AxisStyles {
            category: AxisTextStyle {
                bold: true,
                italic: false,
            },
            value: AxisTextStyle {
                bold: false,
                italic: true,
            },
        }
    );
    assert_eq!(
        read_styles(r#" b="1""#, "", r#" b="0""#),
        AxisStyles {
            category: AxisTextStyle {
                bold: true,
                italic: false,
            },
            value: AxisTextStyle {
                bold: false,
                italic: false,
            },
        }
    );
}

#[test]
fn reads_markers_only_scatter_and_line_with_bare_or_omitted_marker() {
    use crate::quirks::{ChartMarkerLooks, ChartScatter, ChartStyleLook};
    use f_office_drawingml::color::{DrawColor, SchemeSlot};

    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_scatter(ChartScatter::Drawn)
        .with_style_look(ChartStyleLook::StyleTwo)
        .with_marker_looks(ChartMarkerLooks::StyleParts);
    let expected = SeriesFill::Color(DrawColor::scheme(SchemeSlot::Accent1));
    let old = r#"<c:spPr><a:ln w="28575" cap="rnd"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:symbol val="none"/></c:marker>"#;
    let base = scatter_chart()
        .replacen("<c:chart>", r#"<c:style val="2"/><c:chart>"#, 1)
        .replacen(
            old,
            r#"<c:spPr><a:ln w="19050" cap="rnd"><a:noFill/></a:ln></c:spPr>{MARKER}"#,
            1,
        );

    for marker in [
        r#"<c:marker><c:symbol val="circle"/><c:size val="5"/></c:marker>"#,
        "",
    ] {
        let xml = base.replace("{MARKER}", marker);
        let doc = parse(&xml);
        let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
            .expect("markers-only scatter with bare/omitted marker should read");
        assert_eq!(part.columns.series[0].fill, expected);
    }
}

#[test]
fn reads_cat_ax_major_gridlines_for_2d_charts() {
    use crate::quirks::ChartStyleLook;

    let xml = default_chart("b", TITLE)
        .replacen("<c:chart>", r#"<c:style val="2"/><c:chart>"#, 1)
        .replacen("<c:catAx>", "<c:catAx><c:majorGridlines/>", 1);
    let doc = parse(&xml);
    let styled = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_style_look(ChartStyleLook::StyleTwo),
    )
    .expect("column chart with catAx majorGridlines should read under StyleTwo");
    assert!(styled.columns.x_gridlines.is_some());

    let default_rules = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::DefaultChart),
    )
    .expect("column chart with catAx majorGridlines should still read on DefaultChart");
    assert!(default_rules.columns.x_gridlines.is_none());
}

#[test]
fn reads_cat_ax_max_min_reversed_under_style_two() {
    use crate::quirks::ChartStyleLook;

    let xml = default_chart("b", TITLE).replacen(
        "<c:catAx>",
        r#"<c:catAx><c:scaling><c:orientation val="maxMin"/></c:scaling>"#,
        1,
    );
    let doc = parse(&xml);
    let styled = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_style_look(ChartStyleLook::StyleTwo),
    )
    .expect("column chart with catAx maxMin should read under StyleTwo");
    assert!(styled.columns.axis_forms.is_reversed());

    let default_rules = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::DefaultChart),
    )
    .expect("column chart with catAx maxMin should still read on DefaultChart");
    assert!(!default_rules.columns.axis_forms.is_reversed());
}

#[test]
fn reads_val_and_scatter_minor_gridlines_with_minor_unit() {
    use crate::quirks::{ChartScatter, ChartStyleLook};

    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_scatter(ChartScatter::Drawn)
        .with_style_look(ChartStyleLook::StyleTwo);
    let col_xml = default_chart("b", TITLE)
        .replacen("<c:chart>", r#"<c:style val="2"/><c:chart>"#, 1)
        .replacen(
            "<c:valAx>",
            r#"<c:valAx><c:minorGridlines/><c:minorUnit val="0.25"/>"#,
            1,
        );
    let col_doc = parse(&col_xml);
    let col = super::read(
        &mut PartReader::new(&col_doc),
        col_doc.root().unwrap(),
        rules,
    )
    .expect("column chart with valAx minorGridlines and minorUnit should read");
    assert!(col.columns.minor_gridlines.is_some());
    assert_eq!(col.columns.scale.minor_unit, Decimal::parse("0.25"));

    let scat_xml = scatter_chart()
        .replacen("<c:chart>", r#"<c:style val="2"/><c:chart>"#, 1)
        .replacen(
            r#"<c:axPos val="b"/>"#,
            r#"<c:axPos val="b"/><c:minorGridlines/><c:minorUnit val="0.5"/>"#,
            1,
        );
    let scat_doc = parse(&scat_xml);
    let scat = super::read(
        &mut PartReader::new(&scat_doc),
        scat_doc.root().unwrap(),
        rules,
    )
    .expect("scatter chart with x-axis minorGridlines should read under StyleTwo");
    assert!(scat.columns.x_minor_gridlines.is_some());
    assert!(matches!(
        scat.columns.group,
        ChartGroup::Scatter { x_scale, .. } if x_scale.minor_unit == Decimal::parse("0.5")
    ));
}

#[test]
fn reads_series_error_bars_under_style_two() {
    use crate::chart::{ErrorBarType, ErrorBarValue};
    use crate::quirks::ChartStyleLook;

    let err_xml = concat!(
        r#"<c:errBars><c:errBarType val="plus"/><c:errValType val="fixedVal"/>"#,
        r#"<c:noEndCap val="1"/><c:val val="5"/></c:errBars>"#,
    );
    let xml = default_chart("b", TITLE)
        .replacen("<c:chart>", r#"<c:style val="2"/><c:chart>"#, 1)
        .replacen("<c:val>", &format!("{err_xml}<c:val>"), 1);
    let doc = parse(&xml);
    let styled = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_style_look(ChartStyleLook::StyleTwo),
    )
    .expect("column chart with error bars should read under StyleTwo");
    let eb = styled.columns.series_error_bars[0]
        .as_ref()
        .expect("series 0 should carry resolved error bars");
    assert_eq!(eb.bar_type, ErrorBarType::Plus);
    assert_eq!(eb.value, ErrorBarValue::Fixed(Decimal::parse("5").unwrap()));
    assert!(!eb.end_cap);

    let unstyled = super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::DefaultChart),
    )
    .expect("column chart with error bars should still read on DefaultChart");
    assert_eq!(unstyled.columns.series_error_bars, Vec::new());
}

#[test]
fn reads_dual_axis_line_charts_primary_before_secondary() {
    use crate::quirks::ChartStyleLook;

    let ser = |idx: usize, name: &str, v0: &str, v1: &str| {
        format!(
            r#"<c:ser><c:idx val="{idx}"/><c:order val="{idx}"/><c:tx><c:v>{name}</c:v></c:tx><c:marker><c:symbol val="none"/></c:marker><c:val><c:numRef><c:f>S!B2:B3</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>{v0}</c:v></c:pt><c:pt idx="1"><c:v>{v1}</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>"#
        )
    };
    let ax = |tag: &str, id: u8, del: u8, pos: &str, cross: u8, mode: &str| {
        format!(
            r#"<c:{tag}><c:axId val="{id}"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="{del}"/><c:axPos val="{pos}"/><c:tickLblPos val="nextTo"/><c:crossAx val="{cross}"/><c:crosses val="{mode}"/></c:{tag}>"#
        )
    };
    let pri_ser = ser(0, "Pri", "10", "20");
    let sec_ser = ser(1, "Sec", "100", "200");
    let axes = [
        ax("catAx", 1, 0, "b", 2, "autoZero"),
        ax("valAx", 2, 0, "l", 1, "autoZero"),
        ax("catAx", 3, 1, "b", 4, "autoZero"),
        ax("valAx", 4, 0, "r", 3, "max"),
    ]
    .concat();
    let xml = format!(
        r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:style val="2"/><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:lineChart><c:grouping val="standard"/><c:varyColors val="0"/>{sec_ser}<c:axId val="3"/><c:axId val="4"/></c:lineChart><c:lineChart><c:grouping val="standard"/><c:varyColors val="0"/>{pri_ser}<c:axId val="1"/><c:axId val="2"/></c:lineChart>{axes}</c:plotArea><c:legend><c:legendPos val="b"/></c:legend></c:chart></c:chartSpace>"#
    );
    let doc = parse(&xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_style_look(ChartStyleLook::StyleTwo);
    let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
        .expect("dual-axis line chart should read under StyleTwo");
    assert!(matches!(
        part.columns.group,
        ChartGroup::Lines {
            secondary: Some((1, super::BarStacking::Clustered)),
            ..
        }
    ));
    assert!(part.columns.secondary_axis.is_some());
    assert_eq!(part.columns.series[0].name.as_deref(), Some("Pri"));
    assert_eq!(part.columns.series[1].name.as_deref(), Some("Sec"));
}

#[test]
fn reads_pie_slice_and_line_marker_linear_gradients_under_word_rules() {
    use crate::quirks::{ChartMarkerLooks, ChartPies, ChartStyleLook};
    use crate::reader::settings::PlotRules;

    let read = |xml: &str, style, markers| {
        let doc = parse(xml);
        let rules = PlotRules::with_area(ChartPlotArea::FontLines)
            .with_pies(ChartPies::Inscribed)
            .with_style_look(style)
            .with_marker_looks(markers);
        super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
    };
    let lin_grad = r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="1F4E79"/></a:gs><a:gs pos="100000"><a:srgbClr val="D9E1F2"/></a:gs></a:gsLst><a:lin ang="5400000" scaled="1"/></a:gradFill>"#;
    let pie_xml = bare_pie(
        3,
        "",
        &format!(r#"<c:dPt><c:idx val="0"/><c:spPr>{lin_grad}</c:spPr></c:dPt>"#),
    );
    let pie_part = read(
        &pie_xml,
        ChartStyleLook::StyleTwo,
        ChartMarkerLooks::Unknown,
    )
    .unwrap();
    let ChartGroup::Pie { fills, .. } = &pie_part.columns.group else {
        panic!("expected Pie");
    };
    assert!(matches!(fills[0], super::SliceFill::Gradient(_)));
    assert!(matches!(fills[1], super::SliceFill::Color(_)));
    assert_eq!(
        read(&pie_xml, ChartStyleLook::Unknown, ChartMarkerLooks::Unknown).err(),
        Some(ChartReason::SeriesFill)
    );

    let grad_marker = format!(
        r#"<c:marker><c:symbol val="circle"/><c:size val="10"/><c:spPr>{lin_grad}<a:ln w="9525"><a:noFill/></a:ln></c:spPr></c:marker>"#
    );
    let line_xml = line_chart().replacen(
        r#"<c:marker><c:symbol val="none"/></c:marker>"#,
        &grad_marker,
        1,
    );
    let line_part = read(
        &line_xml,
        ChartStyleLook::StyleTwo,
        ChartMarkerLooks::StyleParts,
    )
    .unwrap();
    let ChartGroup::Lines { looks, .. } = &line_part.columns.group else {
        panic!("expected Lines");
    };
    let marker = looks[0].marker.as_ref().unwrap();
    assert!(marker.gradient.is_some() && marker.outline.is_none());
    assert_eq!(
        read(
            &line_xml,
            ChartStyleLook::StyleTwo,
            ChartMarkerLooks::Unknown
        )
        .err(),
        Some(ChartReason::LineMarkers)
    );
}

#[test]
fn parses_and_formats_excel_date_axis_codes() {
    use super::date_axis::DateFormat;

    // 45292 = 2024-01-01 (Monday), 45351 = 2024-02-29 (Thursday), 45627 = 2024-12-01.
    let cases = [
        ("mmm-yy", 45292, "Jan-24"),
        (r"mmm\-yy", 45292, "Jan-24"),
        ("[$-409]mmm-yy;@", 45351, "Feb-24"),
        ("mmm yyyy", 45627, "Dec 2024"),
        ("yyyy-mm", 45351, "2024-02"),
        ("m/d/yyyy", 45292, "1/1/2024"),
        ("d-mmm-yy", 45351, "29-Feb-24"),
        ("mm/dd/yyyy", 45292, "01/01/2024"),
        ("dddd, mmmm d, yyyy", 45292, "Monday, January 1, 2024"),
        ("mmmmm", 45351, "F"),
    ];
    for (code, serial, expected) in cases {
        let fmt = DateFormat::parse(code).unwrap_or_else(|| panic!("expected {code} to parse"));
        assert_eq!(
            fmt.format_serial(serial, false).as_deref(),
            Some(expected),
            "code={code}"
        );
    }
    for unsupported in ["", "General", "0.00", "hh:mm", "[$-407]mmm-yy", "mmm-yy;0"] {
        assert!(
            DateFormat::parse(unsupported).is_none(),
            "expected {unsupported} to be rejected"
        );
    }
}

fn date_axis_test_xml(date_1904: &str, axis_body: &str, pts: &str) -> String {
    format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
            {date_1904}
            <c:chart><c:autoTitleDeleted val="1"/><c:plotArea>
                <c:lineChart>
                    <c:grouping val="standard"/>
                    <c:ser>
                        <c:idx val="0"/><c:order val="0"/>
                        <c:marker><c:symbol val="none"/></c:marker>
                        <c:cat><c:numRef><c:numCache><c:ptCount val="2"/>{pts}</c:numCache></c:numRef></c:cat>
                        <c:val><c:numRef><c:numCache>
                            <c:ptCount val="2"/>
                            <c:pt idx="0"><c:v>10</c:v></c:pt>
                            <c:pt idx="1"><c:v>20</c:v></c:pt>
                        </c:numCache></c:numRef></c:val>
                    </c:ser>
                    <c:axId val="1"/><c:axId val="2"/>
                </c:lineChart>
                <c:dateAx><c:axId val="1"/>{axis_body}<c:axPos val="b"/><c:crossAx val="2"/></c:dateAx>
                <c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="l"/><c:crossAx val="1"/></c:valAx>
            </c:plotArea></c:chart>
        </c:chartSpace>"#
    )
}

fn read_date_axis_test(
    xml: &str,
    style_look: crate::quirks::ChartStyleLook,
) -> Result<super::Part, ChartReason> {
    let doc = parse(xml);
    super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_style_look(style_look),
    )
}

#[test]
fn reads_numeric_date_axis_monthly_gaps_and_gating() {
    use crate::quirks::ChartStyleLook;

    let xml = date_axis_test_xml(
        "",
        r#"<c:scaling><c:orientation val="minMax"/></c:scaling><c:baseTimeUnit val="months"/>"#,
        r#"<c:formatCode>mmm-yy</c:formatCode><c:pt idx="0"><c:v>45292</c:v></c:pt><c:pt idx="1"><c:v>45383</c:v></c:pt>"#,
    );
    let part = read_date_axis_test(&xml, ChartStyleLook::StyleTwo).expect("monthly dateAx");
    assert_eq!(part.columns.categories, 4);
    assert_eq!(
        part.columns.category_names.as_deref(),
        Some(
            &[
                "Jan-24".into(),
                "Feb-24".into(),
                "Mar-24".into(),
                "Apr-24".into()
            ][..]
        )
    );
    assert_eq!(
        part.columns.empty_date_slots,
        vec![vec![false, true, true, false]]
    );
    assert_eq!(
        read_date_axis_test(&xml, ChartStyleLook::Unknown).err(),
        Some(ChartReason::Axes)
    );
}

#[test]
fn reads_numeric_date_axis_scaling_and_1904_epoch() {
    use crate::quirks::ChartStyleLook;

    let scaled_xml = date_axis_test_xml(
        "",
        r#"<c:scaling><c:orientation val="minMax"/><c:min val="45292"/><c:max val="45627"/></c:scaling>
           <c:numFmt formatCode="d-mmm-yy" sourceLinked="0"/>
           <c:baseTimeUnit val="months"/><c:majorUnit val="3"/><c:majorTimeUnit val="months"/>"#,
        r#"<c:pt idx="0"><c:v>45323</c:v></c:pt><c:pt idx="1"><c:v>45413</c:v></c:pt>"#,
    );
    let scaled = read_date_axis_test(&scaled_xml, ChartStyleLook::StyleTwo).expect("scaled dateAx");
    assert_eq!(scaled.columns.categories, 12);
    assert_eq!(scaled.columns.axis_forms.category_label_skip, Some(3));
    assert_eq!(
        scaled.columns.category_names.as_ref().unwrap()[0],
        "1-Jan-24"
    );
    assert_eq!(
        scaled.columns.category_names.as_ref().unwrap()[3],
        "1-Apr-24"
    );

    let d1904_xml = date_axis_test_xml(
        r#"<c:date1904 val="1"/>"#,
        r#"<c:scaling><c:orientation val="minMax"/></c:scaling>
           <c:numFmt formatCode="yyyy-mm-dd" sourceLinked="0"/>
           <c:baseTimeUnit val="days"/>"#,
        r#"<c:pt idx="0"><c:v>43830</c:v></c:pt><c:pt idx="1"><c:v>43832</c:v></c:pt>"#,
    );
    let d1904 = read_date_axis_test(&d1904_xml, ChartStyleLook::StyleTwo).expect("1904 dateAx");
    assert_eq!(
        d1904.columns.category_names.as_deref(),
        Some(
            &[
                "2024-01-01".into(),
                "2024-01-02".into(),
                "2024-01-03".into()
            ][..]
        )
    );
    assert_eq!(
        d1904.columns.empty_date_slots,
        vec![vec![false, true, false]]
    );
}

#[test]
fn reads_horizontal_3d_bar_charts_and_gates_on_quirks() {
    use crate::quirks::{ChartColumns3D, ChartHorizontalBars, ChartStackedBars, ChartStyleLook};

    let read = |xml: &str, horiz: ChartHorizontalBars| {
        let doc = parse(xml);
        super::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
                .with_columns_3d(ChartColumns3D::Picture)
                .with_horizontal_bars(horiz)
                .with_stacked_bars(ChartStackedBars::Stacked)
                .with_style_look(ChartStyleLook::StyleTwo),
        )
    };
    let horiz_xml = columns_3d_chart(RIGHT_ANGLE_VIEW, "", "")
        .replaced(r#"<c:barDir val="col"/>"#, r#"<c:barDir val="bar"/>"#)
        .replacen(r#"<c:axPos val="b"/>"#, r#"<c:axPos val="L_TMP"/>"#, 1)
        .replacen(r#"<c:axPos val="l"/>"#, r#"<c:axPos val="b"/>"#, 1)
        .replacen(r#"<c:axPos val="L_TMP"/>"#, r#"<c:axPos val="l"/>"#, 1);

    let part = read(&horiz_xml, ChartHorizontalBars::Turned).expect("horizontal 3-D bars");
    assert!(matches!(
        part.columns.group,
        ChartGroup::Columns3D {
            horizontal: true,
            stacking: super::BarStacking::Clustered,
            ..
        }
    ));
    assert_eq!(
        read(&horiz_xml, ChartHorizontalBars::Unknown).err(),
        Some(ChartReason::OtherGroup)
    );

    let stacked_xml = horiz_xml.replaced(
        r#"<c:grouping val="clustered"/>"#,
        r#"<c:grouping val="stacked"/>"#,
    );
    let stacked = read(&stacked_xml, ChartHorizontalBars::Turned).expect("stacked 3-D bars");
    assert!(matches!(
        stacked.columns.group,
        ChartGroup::Columns3D {
            horizontal: true,
            stacking: super::BarStacking::Stacked,
            ..
        }
    ));

    // Horizontal 3-D bars reject data tables cleanly.
    let dtable_xml = horiz_xml.replaced(
        "</c:plotArea>",
        r#"<c:dTable><c:showHorzBorder val="1"/></c:dTable></c:plotArea>"#,
    );
    assert_eq!(
        read(&dtable_xml, ChartHorizontalBars::Turned).err(),
        Some(ChartReason::DataTable)
    );
}

/// The effect list of a shape's properties with the outer shadow `shadow`.
fn with_shadow(fill: &str, shadow: &str) -> String {
    fill.replace(
        "</c:spPr>",
        &format!("<a:effectLst>{shadow}</a:effectLst></c:spPr>"),
    )
}

#[test]
fn reads_the_outer_shadows_of_bar_series_and_of_pie_points() {
    use f_office_drawingml::effect::{RectAlignment, ShadowScale};
    use f_office_units::Length;
    let scaled = r#"<a:outerShdw blurRad="40000" dist="23000" dir="5400000" sx="120000" sy="110000" algn="ctr"><a:srgbClr val="000000"><a:alpha val="35000"/></a:srgbClr></a:outerShdw>"#;
    let xml = default_chart("b", TITLE).replacen(FIRST_FILL, &with_shadow(FIRST_FILL, scaled), 1);
    let doc = parse(&xml);
    let shadows = read(&mut PartReader::new(&doc), doc.root().unwrap())
        .unwrap()
        .columns
        .series_shadows;
    let first = shadows[0].series.as_ref().unwrap();
    assert_eq!(
        (first.blur, first.scale),
        (
            Length::from_emus(40_000).unwrap(),
            ShadowScale::new(120_000, 110_000, RectAlignment::Center)
        )
    );
    assert_eq!(shadows[1], super::SeriesShadows::default());
    // A chart whose series cast no shadow keeps no list.
    let plain = parse(&default_chart("b", TITLE));
    let none = read(&mut PartReader::new(&plain), plain.root().unwrap()).unwrap();
    assert_eq!(none.columns.series_shadows, Vec::new());

    // A pie's first point writes its own shadow over the series' shadow, and its second point
    // an effect list without one.
    let sharp = r#"<a:outerShdw dist="76200"><a:srgbClr val="FF0000"/></a:outerShdw>"#;
    let point = |index: usize, effects: &str| {
        format!(
            r#"<c:dPt><c:idx val="{index}"/><c:spPr><a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:effectLst>{effects}</a:effectLst></c:spPr></c:dPt>"#
        )
    };
    let series_props = with_shadow(FIRST_FILL, scaled);
    let points = format!("{series_props}{}{}", point(0, sharp), point(1, ""));
    let pie = bare_pie(3, r#"<c:varyColors val="1"/>"#, &points);
    let found = pie_part(&pie, crate::quirks::ChartPies::Inscribed).unwrap();
    let [shadows] = found.columns.series_shadows.as_slice() else {
        panic!("not one series");
    };
    let blur = |index| shadows.of_point(index).map(|shadow| shadow.blur);
    assert_eq!(
        (blur(0), blur(1), blur(2)),
        (
            Some(Length::ZERO),
            None,
            Some(Length::from_emus(40_000).unwrap())
        )
    );
}

#[test]
fn reads_c15_leader_lines_for_bar_column_and_line_data_labels() {
    use super::LineDash;
    use f_office_paint::Rgb;
    use f_office_units::Length;

    let read_labels = |labels_xml: &str| {
        let xml = default_chart("b", TITLE).replacen(
            "</c:ser>",
            &format!("<c:dLbls><c:showVal val=\"1\"/>{labels_xml}</c:dLbls></c:ser>"),
            1,
        );
        let doc = parse(&xml);
        let part = read(&mut PartReader::new(&doc), doc.root().unwrap()).unwrap();
        let SeriesLabels::Values(labels) = &part.columns.series[0].labels else {
            panic!("expected value data labels");
        };
        labels.leader_lines.clone()
    };

    // 2007 flag alone draws no leader lines on bar/column charts.
    assert_eq!(read_labels(r#"<c:showLeaderLines val="1"/>"#), None);

    // c15 extension off draws none.
    let ext_off = r#"<c:extLst><c:ext xmlns:c15="http://schemas.microsoft.com/office/drawing/2012/chart" uri="{CE6537A1-D6FC-4f65-9D91-7224C49458BB}"><c15:showLeaderLines val="0"/></c:ext></c:extLst>"#;
    assert_eq!(read_labels(ext_off), None);

    // c15 extension on without c15:leaderLines keeps default look (`None`) and no dash.
    let ext_plain = r#"<c:extLst><c:ext xmlns:c15="http://schemas.microsoft.com/office/drawing/2012/chart" uri="{CE6537A1-D6FC-4f65-9D91-7224C49458BB}"><c15:showLeaderLines val="1"/></c:ext></c:extLst>"#;
    assert_eq!(
        read_labels(ext_plain),
        Some(super::LeaderLines {
            look: None,
            dash: None,
        })
    );

    // c15 extension on with c15:leaderLines/c:spPr/a:ln reads color, width and preset dash.
    let ext_styled = concat!(
        r#"<c:extLst><c:ext xmlns:c15="http://schemas.microsoft.com/office/drawing/2012/chart" uri="{CE6537A1-D6FC-4f65-9D91-7224C49458BB}">"#,
        r#"<c15:showLeaderLines val="1"/>"#,
        r#"<c15:leaderLines><c:spPr><a:ln w="25400"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill><a:prstDash val="dash"/></a:ln></c:spPr></c15:leaderLines>"#,
        r#"</c:ext></c:extLst>"#,
    );
    let styled = read_labels(ext_styled).unwrap();
    assert_eq!(styled.dash, Some(LineDash::Dash));
    let look = styled.look.unwrap();
    let (rgb, _, width) = look
        .line(&f_office_drawingml::theme::ShapeTheme::default())
        .unwrap();
    assert_eq!(
        (rgb, width),
        (
            Rgb::from_hex("C00000").unwrap(),
            Length::from_emus(25_400).unwrap(),
        )
    );
}

/// Sample `<c:spPr>` with solid fill, 1 pt border, and Word 2013 outer shadow for label box tests.
const SAMPLE_LABEL_BOX_SPPR: &str = concat!(
    "<c:spPr>",
    r#"<a:solidFill><a:srgbClr val="D9E1F2"/></a:solidFill>"#,
    r#"<a:ln w="12700"><a:solidFill><a:srgbClr val="2F5597"/></a:solidFill></a:ln>"#,
    r#"<a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000" algn="tl" rotWithShape="0">"#,
    r#"<a:prstClr val="black"><a:alpha val="40000"/></a:prstClr></a:outerShdw></a:effectLst>"#,
    "</c:spPr>",
);

/// Parses a default column chart with `labels_xml` inside `<c:dLbls>` under `style_look` and
/// returns the first series' resolved [`super::DataLabelText`].
fn read_series_label_box(
    labels_xml: &str,
    style_look: crate::quirks::ChartStyleLook,
) -> super::DataLabelText {
    let xml = default_chart("b", TITLE).replacen(
        "</c:ser>",
        &format!(
            r#"<c:dLbls>{labels_xml}<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls></c:ser>"#,
        ),
        1,
    );
    let doc = parse(&xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::DefaultChart)
        .with_style_look(style_look);
    let mut reader = PartReader::new(&doc);
    let part = super::read(&mut reader, doc.root().unwrap(), rules).unwrap();
    let SeriesLabels::Values(labels) = part.columns.series[0].labels.clone() else {
        panic!("expected value data labels");
    };
    *labels
}

#[test]
fn reads_data_label_box_fill_border_and_shadow_under_style_two() {
    use crate::quirks::ChartStyleLook;
    use f_office_paint::Rgb;
    use f_office_units::Length;

    let empty_sppr = "<c:spPr><a:noFill/><a:ln><a:noFill/></a:ln><a:effectLst/></c:spPr>";
    assert_eq!(
        read_series_label_box(empty_sppr, ChartStyleLook::StyleTwo).box_look,
        None
    );
    assert_eq!(
        read_series_label_box(SAMPLE_LABEL_BOX_SPPR, ChartStyleLook::Unknown).box_look,
        None
    );
    let styled = read_series_label_box(SAMPLE_LABEL_BOX_SPPR, ChartStyleLook::StyleTwo);
    let theme = f_office_drawingml::theme::ShapeTheme::default();
    let series_box = styled.box_look.as_deref().unwrap();
    assert_eq!(
        series_box.look.fill(&theme).map(|(rgb, _)| rgb),
        Some(Rgb::from_hex("D9E1F2").unwrap())
    );
    assert_eq!(
        series_box.look.line(&theme).map(|(rgb, _, w)| (rgb, w)),
        Some((
            Rgb::from_hex("2F5597").unwrap(),
            Length::from_emus(12_700).unwrap(),
        ))
    );
    assert!(series_box.shadow.is_some());
}

#[test]
fn point_label_sppr_replaces_series_box_wholesale() {
    use crate::quirks::ChartStyleLook;

    let with_overrides = format!(
        "{}{SAMPLE_LABEL_BOX_SPPR}",
        concat!(
            r#"<c:dLbl><c:idx val="0"/><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbl>"#,
            r#"<c:dLbl><c:idx val="1"/><c:spPr><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FFF2CC"/></a:gs><a:gs pos="100000"><a:srgbClr val="F4B183"/></a:gs></a:gsLst><a:lin ang="5400000" scaled="1"/></a:gradFill></c:spPr><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbl>"#,
            r#"<c:dLbl><c:idx val="2"/><c:spPr><a:noFill/></c:spPr><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbl>"#,
        ),
    );
    let labels = read_series_label_box(&with_overrides, ChartStyleLook::StyleTwo);
    let theme = f_office_drawingml::theme::ShapeTheme::default();
    let point_box = |idx: usize| {
        labels.point_overrides.iter().find_map(|(i, ov)| match ov {
            super::PointLabelOverride::Custom(spec) if *i == idx => spec.label.box_look.clone(),
            _ => None,
        })
    };
    assert_eq!(point_box(0), labels.box_look);
    let grad_box = point_box(1).unwrap();
    assert!(grad_box.gradient.is_some());
    assert_eq!(grad_box.look.line(&theme), None);
    assert_eq!(grad_box.shadow, None);
    assert_eq!(point_box(2), None);
}

/// The chart of `xml` on a target that draws trendlines and error bars, or that draws neither.
fn read_extras(xml: &str, drawn: bool) -> Result<Part, ChartReason> {
    use crate::quirks::{ChartScatter, ChartStyleLook, ChartTrendlines};
    let doc = parse(xml);
    let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
        .with_scatter(ChartScatter::Drawn)
        .with_stacked_bars(crate::quirks::ChartStackedBars::Stacked);
    let rules = if drawn {
        rules
            .with_style_look(ChartStyleLook::StyleTwo)
            .with_trendlines(ChartTrendlines::LeastSquares)
    } else {
        rules
    };
    super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules)
}

#[test]
fn reads_the_trendlines_of_a_series_where_the_target_draws_them() {
    use super::{LeftOutExtras, TrendlineKind};
    // A linear trendline that shows R², and a moving average.
    let lines = concat!(
        r#"<c:trendline><c:name>Fit</c:name><c:spPr><a:ln w="19050"/></c:spPr>"#,
        r#"<c:trendlineType val="linear"/><c:forward val="1"/><c:intercept val="2.5"/>"#,
        r#"<c:dispRSqr val="1"/><c:dispEq val="0"/></c:trendline>"#,
        r#"<c:trendline><c:trendlineType val="movingAvg"/><c:period val="3"/></c:trendline>"#,
    );
    let xml = default_chart("b", TITLE)
        .replacen("<c:chart>", r#"<c:style val="2"/><c:chart>"#, 1)
        .replacen("<c:val>", &format!("{lines}<c:val>"), 1);
    let columns = read_extras(&xml, true).unwrap().columns;
    let read: Vec<_> = (columns.trendlines.iter())
        .map(|line| (line.kind, line.intercept, line.label.as_deref()))
        .map(|(kind, intercept, label)| (kind, intercept, label.map(|label| label.text.clone())))
        .collect();
    let shown = super::TrendlineText::Computed {
        equation: false,
        r_squared: true,
    };
    let expected = [
        (TrendlineKind::Linear, Decimal::parse("2.5"), Some(shown)),
        (TrendlineKind::MovingAverage(3), None, None),
    ];
    assert_eq!(read, expected);
    // The one names itself, the other after its series, which has no name here.
    let names: Vec<&str> = (columns.trendlines.iter())
        .map(|line| line.name.as_str())
        .collect();
    assert_eq!(names, ["Fit", "3 per. Mov. Avg. ()"]);
    // The line runs a category beyond the two of the series.
    assert_eq!(columns.categories, 3);
    assert_eq!(columns.left_out, LeftOutExtras::default());

    // Another target draws the chart without them, and says so.
    let other = read_extras(&xml, false).unwrap().columns;
    assert_eq!((other.trendlines.len(), other.categories), (0, 2));
    assert!(other.left_out.trendlines);
}

#[test]
fn adds_the_categories_over_which_a_trendline_runs_as_word_does() {
    // The periods that a line runs forward and back, and the first and the last of the two
    // categories of the series among those of Word's axis.
    for (forward, backward, first, count) in [
        ("0.5", "0.5", 0, 2),
        ("0.7", "0.7", 0, 3),
        ("1.5", "1", 1, 4),
        ("1.7", "1.5", 1, 5),
    ] {
        let line = format!(
            r#"<c:trendline><c:trendlineType val="linear"/><c:forward val="{forward}"/><c:backward val="{backward}"/></c:trendline>"#
        );
        let xml = default_chart("b", TITLE).replacen("<c:val>", &format!("{line}<c:val>"), 1);
        let columns = read_extras(&xml, true).unwrap().columns;
        assert_eq!(columns.categories, count, "{forward} {backward}");
        let place = columns.series[0].values.iter().position(Option::is_some);
        assert_eq!(place, Some(first), "{forward} {backward}");
        assert_eq!(columns.trendlines.len(), 1);
    }
    // Two categories back would stand the value axis inside the plot area, which F-Office does
    // not draw.
    let line = r#"<c:trendline><c:trendlineType val="linear"/><c:backward val="2"/></c:trendline>"#;
    let xml = default_chart("b", TITLE).replacen("<c:val>", &format!("{line}<c:val>"), 1);
    let columns = read_extras(&xml, true).unwrap().columns;
    assert_eq!((columns.categories, columns.trendlines.len()), (2, 0));
    assert!(columns.left_out.trendlines);
}

#[test]
fn reads_the_error_bars_of_a_scatter_series_along_the_axis_that_they_name() {
    use super::ErrorBarValue;
    let bars = |direction: &str, value: u8| {
        format!(
            r#"<c:errBars>{direction}<c:errBarType val="both"/><c:errValType val="fixedVal"/><c:val val="{value}"/></c:errBars>"#
        )
    };
    // Bars that name no direction stand along the y axis, as in Word.
    for (direction, across) in [
        (r#"<c:errDir val="x"/>"#, true),
        (r#"<c:errDir val="y"/>"#, false),
        ("", false),
    ] {
        let xml =
            scatter_chart().replacen("</c:yVal>", &format!("</c:yVal>{}", bars(direction, 2)), 1);
        let columns = read_extras(&xml, true).unwrap().columns;
        let (found, other) = if across {
            (&columns.x_error_bars, &columns.series_error_bars)
        } else {
            (&columns.series_error_bars, &columns.x_error_bars)
        };
        let value = found[0].as_ref().map(|bars| bars.value.clone());
        assert_eq!(value, Decimal::parse("2").map(ErrorBarValue::Fixed));
        assert!(other.iter().all(Option::is_none), "{direction}");
    }
}

#[test]
fn names_the_error_bars_of_a_percent_stacked_series_that_it_leaves_out() {
    let bars = r#"<c:errBars><c:errBarType val="both"/><c:errValType val="fixedVal"/><c:val val="1"/></c:errBars>"#;
    let xml = default_chart("b", TITLE).replacen("<c:val>", &format!("{bars}<c:val>"), 1);
    for (grouping, left_out) in [("stacked", false), ("percentStacked", true)] {
        let grouped = xml.replacen(
            r#"<c:grouping val="clustered"/>"#,
            &format!(r#"<c:grouping val="{grouping}"/>"#),
            1,
        );
        let grouped = grouped.replacen(r#"<c:overlap val="-27"/>"#, r#"<c:overlap val="100"/>"#, 1);
        let columns = read_extras(&grouped, true).unwrap().columns;
        assert_eq!(columns.left_out.error_bars, left_out, "{grouping}");
        assert_eq!(
            columns.series_error_bars.iter().flatten().count(),
            usize::from(!left_out)
        );
    }
}

#[test]
fn reads_the_fill_and_the_outline_of_a_title() {
    let red = r#"<a:solidFill><a:srgbClr val="FF0000"/></a:solidFill>"#;
    let gradient = r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs></a:gsLst><a:lin ang="0" scaled="0"/></a:gradFill>"#;
    let dashed = format!(r#"<a:noFill/><a:ln w="12700">{red}<a:prstDash val="dash"/></a:ln>"#);
    let none = "<a:noFill/><a:ln><a:noFill/></a:ln>";
    // A gradient along a path, which charts do not draw, gives its first color with a warning.
    let round = gradient.replacen(
        r#"<a:lin ang="0" scaled="0"/>"#,
        r#"<a:path path="circle"/>"#,
        1,
    );
    // Whether the box is drawn, with a gradient, and in a dash.
    for (props, expected) in [
        (red, Some((false, false))),
        (gradient, Some((true, false))),
        (&round, Some((false, false))),
        (&dashed, Some((false, true))),
        (none, None),
        (r#"<a:ln w="12700"/>"#, None),
    ] {
        let title = format!(
            r#"<c:title><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:rPr sz="1400"/><a:t>Sales</a:t></a:r></a:p></c:rich></c:tx><c:spPr>{props}</c:spPr></c:title>"#
        );
        let doc = parse(&default_chart("b", &title));
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_title_text(crate::quirks::ChartTitleText::Drawn);
        let part = super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
        let text = part.columns.title.unwrap().text.unwrap();
        let found = text
            .box_look
            .map(|look| (look.gradient.is_some(), look.look.has_dash()));
        assert_eq!(found, expected, "{props}");
    }
}

#[test]
fn reads_the_x_values_of_the_labels_of_a_scatter_chart_in_their_formats() {
    use crate::quirks::{ChartScatter, ChartScatterLabels};
    let flags = r#"<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="1"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/>"#;
    let three = r#"<c:numFmt formatCode="0.000" sourceLinked="0"/>"#;
    let none = |labels: &SeriesLabels| *labels == SeriesLabels::Other;
    let read =
        |labels: &str, formats: (&str, &str), quirk| {
            let xml = scatter_chart()
            .replacen("<c:xVal>", &format!("<c:dLbls>{labels}</c:dLbls><c:xVal>"), 1)
            .replacen(
                r#"<c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1">"#,
                &format!(
                    r#"{}<c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"{}>"#,
                    formats.0, formats.1
                ),
                1,
            );
            let doc = parse(&xml);
            let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
                .with_scatter(ChartScatter::Drawn)
                .with_scatter_labels(quirk)
                .with_label_formats(
                    crate::quirks::ChartLabelFormats::Codes,
                    crate::NumberSeparators::new('.', ',').ok(),
                );
            let found =
                super::read(&mut PartReader::new(&doc), doc.root().unwrap(), rules).unwrap();
            let ChartGroup::Scatter { x_texts, .. } = &found.columns.group else {
                panic!("not a scatter group");
            };
            (
                x_texts.first().cloned(),
                none(&found.columns.series[0].labels),
            )
        };
    let beside = ChartScatterLabels::BesidePoints;
    let texts = |first: &str, second: &str| Some(vec![first.to_owned(), second.to_owned()]);
    let point = r#" formatCode="0.00""#;
    // Word writes an x value in the format of its cache or of its point there, ...
    assert_eq!(read(flags, ("", ""), beside), (texts("1", "3"), false));
    assert_eq!(
        read(flags, ("", point), beside),
        (texts("1", "3.00"), false)
    );
    // ... or in the labels' own, which a point's own label takes too.
    let own = format!("{three}{flags}");
    assert_eq!(
        read(&own, ("", point), beside),
        (texts("1.000", "3.000"), false)
    );
    let one = format!(r#"<c:dLbl><c:idx val="0"/>{flags}</c:dLbl>{own}"#);
    assert_eq!(
        read(&one, ("", ""), beside),
        (texts("1.000", "3.000"), false)
    );
    // A label of custom text shows the x value in its field.
    let field = r#"<c:tx><c:rich><a:bodyPr/><a:p><a:fld id="{1}" type="XVALUE"><a:t>[X]</a:t></a:fld></a:p></c:rich></c:tx>"#;
    let hidden = r#"<c:showLegendKey val="0"/><c:showVal val="0"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/>"#;
    let rich = format!(r#"<c:dLbl><c:idx val="1"/>{field}{flags}</c:dLbl>{hidden}"#);
    assert_eq!(read(&rich, ("", ""), beside), (texts("", "3"), false));
    // A target that is not known to draw the labels leaves them out.
    assert_eq!(
        read(flags, ("", ""), ChartScatterLabels::Unknown),
        (None, true)
    );
}

#[test]
fn reads_the_curves_of_trendlines_and_leaves_out_those_without_a_known_line() {
    use super::TrendlineKind::{Exponential, Logarithmic, Polynomial, Power};
    let read = |scatter: bool, written: &str, rest: &str| {
        let line =
            format!(r#"<c:trendline><c:trendlineType val="{written}"/>{rest}</c:trendline>"#);
        let xml = if scatter {
            scatter_chart().replacen("<c:xVal>", &format!("{line}<c:xVal>"), 1)
        } else {
            default_chart("b", TITLE).replacen("<c:val>", &format!("{line}<c:val>"), 1)
        };
        let columns = read_extras(&xml, true).unwrap().columns;
        let kind = columns.trendlines.first().map(|line| line.kind);
        assert_eq!(columns.left_out.trendlines, kind.is_none());
        kind
    };
    for (written, rest, expected) in [
        ("exp", "", Some(Exponential)),
        ("log", "", Some(Logarithmic)),
        ("power", "", Some(Power)),
        ("poly", r#"<c:order val="6"/>"#, Some(Polynomial(6))),
        // A power and a factor that the format does not hold.
        ("poly", r#"<c:order val="7"/>"#, None),
        ("exp", r#"<c:intercept val="0"/>"#, None),
    ] {
        assert_eq!(read(false, written, rest), expected, "{written} {rest}");
    }
    // The first point stands at x = 1, and a logarithm has no value at 0.
    for (backward, expected) in [("0.5", Some(Logarithmic)), ("1", None)] {
        let rest = format!(r#"<c:backward val="{backward}"/>"#);
        assert_eq!(read(false, "log", &rest), expected);
        assert_eq!(read(true, "log", &rest), expected);
    }
}

#[test]
fn takes_the_look_of_a_trendline_labels_own_text_from_its_runs() {
    let read = |runs: &str| {
        let line = format!(
            r#"<c:trendline><c:trendlineType val="linear"/><c:dispRSqr val="0"/><c:dispEq val="1"/><c:trendlineLbl><c:tx><c:rich><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1200" b="1"/></a:pPr>{runs}</a:p></c:rich></c:tx></c:trendlineLbl></c:trendline>"#
        );
        let xml = default_chart("b", TITLE).replacen("<c:val>", &format!("{line}<c:val>"), 1);
        let columns = read_extras(&xml, true).unwrap().columns;
        let label = columns.trendlines[0].label.clone();
        assert_eq!(columns.left_out.trendline_labels, label.is_none());
        label.map(|label| (label.text, label.size, label.bold))
    };
    let run = |props: &str, text: &str| format!("<a:r><a:rPr {props}/><a:t>{text}</a:t></a:r>");
    let own = |text: &str| super::TrendlineText::Own(vec![text.to_owned()]);
    // A run without a size takes its paragraph's.
    assert_eq!(read(&run("", "Fit")), Some((own("Fit"), 24, true)));
    let two = run(r#"sz="900" b="0""#, "Fit ") + &run(r#"sz="900" b="0""#, "line");
    assert_eq!(read(&two), Some((own("Fit line"), 18, false)));
    // Text in several looks is left out, and named.
    let mixed = run("", "Fit ") + &run(r#"sz="900""#, "line");
    assert_eq!(read(&mixed), None);
}

#[test]
fn names_the_arrowheads_of_a_trendline_that_it_leaves_out() {
    for (end, warned) in [("triangle", true), ("none", false)] {
        let line = format!(
            r#"<c:trendline><c:spPr><a:ln w="19050"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:tailEnd type="{end}"/></a:ln></c:spPr><c:trendlineType val="linear"/></c:trendline>"#
        );
        let xml = default_chart("b", TITLE).replacen("<c:val>", &format!("{line}<c:val>"), 1);
        let doc = parse(&xml);
        let rules = crate::reader::settings::PlotRules::with_area(ChartPlotArea::FontLines)
            .with_trendlines(crate::quirks::ChartTrendlines::LeastSquares);
        let mut reader = PartReader::new(&doc);
        let part = super::read(&mut reader, doc.root().unwrap(), rules).unwrap();
        assert_eq!(part.columns.trendlines.len(), 1);
        // The chart gives no other warning.
        assert_eq!(
            reader.drawing_warnings().len(),
            usize::from(warned),
            "{end}"
        );
    }
}
