use super::color::{Highlight, HighlightColor, parse_color};
use super::{
    Alignment, Borders, Color, FontRef, HtmlAutoSpacing, LineSpacing, ListLevel, ListRef,
    OutlineColor, ParaProps, RunProps, TabKind, TabStop, TextOutline, TextShadow, VerticalAlign,
};
use crate::enumerations::assert_names;
use crate::ns::{W, W14};
use crate::quirks::ListLevelReading;
use crate::reader::PartReader;
use f_office_units::Length;
use f_office_xml::{Document, Limits};

fn parse(xml: &str) -> Document {
    Document::parse(
        format!(r#"<w:x xmlns:w="{W}">{xml}</w:x>"#).as_bytes(),
        &Limits::default(),
    )
    .unwrap()
}

#[test]
fn reads_the_character_scale_from_one_to_six_hundred_percent() {
    let scale = |value: &str| {
        let doc = parse(&format!(r#"<w:w w:val="{value}"/>"#));
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).scale
    };
    assert_eq!(scale("105"), Some(105));
    assert_eq!(scale("66%"), Some(66));
    assert_eq!((scale("0"), scale("601")), (None, None));
}

#[test]
fn draws_a_run_without_a_size_or_with_one_of_zero_or_below_at_the_default_size() {
    let drawn = |size| {
        RunProps {
            size,
            ..RunProps::default()
        }
        .drawn_half_points()
    };
    let default = crate::params::DEFAULT_FONT_SIZE;
    assert_eq!(drawn(Some(24)), 24);
    assert_eq!(drawn(Some(1)), 1);
    assert_eq!(
        [drawn(None), drawn(Some(0)), drawn(Some(-24))],
        [default; 3]
    );
}

#[test]
fn reads_run_properties() {
    let doc = parse(
        r#"<w:rFonts w:asciiTheme="minorHAnsi" w:hAnsi="Arial"/><w:b/><w:i w:val="0"/><w:sz w:val="23"/><w:color w:val="FF0080"/><w:u w:val="single"/><w:caps/><w:strike/>"#,
    );
    let props = RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(props.font_ascii, Some(FontRef::MinorLatin));
    assert_eq!(props.font_hansi, Some(FontRef::Name("Arial".into())));
    assert_eq!(
        (props.bold, props.italic, props.size),
        (Some(true), Some(false), Some(23))
    );
    assert_eq!(props.color, Some(Color::Rgb([255, 0, 128])));
    assert_eq!(
        (props.underline, props.caps),
        (Some(super::Underline::Single), Some(true))
    );
    assert_eq!(props.strike, Some(super::Strike::Single));
}

/// A theme's colors whose dark 2 is `44546A` and whose accent 1 is `4472C4`, and no others.
fn test_scheme() -> f_office_drawingml::color::SchemeColors {
    let theme = Document::parse(
        format!(
            r#"<a:clrScheme xmlns:a="{}"><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:accent1><a:srgbClr val="4472C4"/></a:accent1></a:clrScheme>"#,
            crate::ns::A
        )
        .as_bytes(),
        &Limits::default(),
    )
    .unwrap();
    f_office_drawingml::color::SchemeColors::read(
        &theme,
        theme.root().unwrap(),
        &mut f_office_warnings::Warnings::new(),
    )
}

/// The colors of `w:color` elements with the attributes `attributes`, read with the theme
/// colors of [`test_scheme`].
fn theme_colors(attributes: &[&str]) -> Vec<Option<Color>> {
    let scheme = test_scheme();
    attributes
        .iter()
        .map(|attributes| {
            let doc = parse(&format!("<w:color {attributes}/>"));
            let mut reader = PartReader::new(&doc).with_scheme(scheme);
            RunProps::read(&mut reader, doc.root().unwrap()).color
        })
        .collect()
}

#[test]
fn reads_a_theme_color_stepped_by_its_tint_or_shade_over_the_value() {
    let rgb = |hex| Some(parse_color(hex));
    assert_eq!(
        theme_colors(&[
            r#"w:val="FF0000" w:themeColor="accent1""#,
            r#"w:val="auto" w:themeColor="accent1""#,
            r#"w:themeColor="text2""#,
            r#"w:val="000000" w:themeColor="accent1" w:themeTint="99""#,
            r#"w:val="000000" w:themeColor="accent1" w:themeShade="BF""#,
        ]),
        [
            rgb("4472C4"),
            rgb("4472C4"),
            rgb("44546A"),
            rgb("8EAADB"),
            rgb("2F5496")
        ]
    );
    // A slot that the theme lacks, and no theme color, keep the value.
    assert_eq!(
        theme_colors(&[
            r#"w:val="FF0000" w:themeColor="accent2""#,
            r#"w:val="FF0000" w:themeColor="none""#,
            r#"w:themeColor="accent2""#,
        ]),
        [rgb("FF0000"), rgb("FF0000"), None]
    );
}

#[test]
fn keeps_the_saved_value_one_step_from_the_theme_color_and_reads_long_steps() {
    let rgb = |hex| Some(parse_color(hex));
    assert_eq!(
        theme_colors(&[
            r#"w:val="000000" w:themeColor="accent1" w:themeShade="0000BF""#,
            r#"w:val="8EABDB" w:themeColor="accent1" w:themeTint="99""#,
            r#"w:val="8EACDB" w:themeColor="accent1" w:themeTint="99""#,
            r#"w:val="4472C5" w:themeColor="accent1""#,
        ]),
        [rgb("2F5496"), rgb("8EABDB"), rgb("8EAADB"), rgb("4472C5")]
    );
}

#[test]
fn names_each_theme_color() {
    assert_names(
        super::color::THEME_COLOR,
        "dark1 light1 dark2 light2 accent1 accent2 accent3 accent4 accent5 accent6 hyperlink \
         followedHyperlink none background1 text1 background2 text2",
    );
}

#[test]
fn reads_complex_script_properties() {
    let doc = parse(
        r#"<w:rFonts w:ascii="Calibri" w:asciiTheme="minorBidi" w:cs="Arial"/><w:b/><w:sz w:val="22"/><w:iCs/><w:szCs w:val="28"/><w:rtl/>"#,
    );
    let props = RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(props.font_ascii, Some(FontRef::MinorBidi));
    assert_eq!(
        props.font_cs.as_deref(),
        Some(&FontRef::Name("Arial".into()))
    );
    assert_eq!((props.size_cs, props.italic_cs), (Some(28), Some(true)));
    assert_eq!(
        (props.bold_cs, props.complex, props.rtl),
        (None, None, Some(true))
    );
    // Complex script text takes its own font, size, bold and italic.
    let complex = props.complex_script();
    assert_eq!(complex.font_ascii, Some(FontRef::Name("Arial".into())));
    assert_eq!(
        (complex.size, complex.bold, complex.italic),
        (Some(28), None, Some(true))
    );
    let doc = parse(r#"<w:rFonts w:cstheme="majorBidi"/>"#);
    assert_eq!(
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
            .font_cs
            .as_deref(),
        Some(&FontRef::MajorBidi)
    );
}

#[test]
fn draws_a_marked_run_without_a_complex_script_size_at_the_default_size() {
    let complex = |xml: &str| {
        let doc = parse(xml);
        let props = RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
        (
            props.complex_script().drawn_half_points(),
            props.complex_digits().drawn_half_points(),
        )
    };
    // A run whose text all takes complex script formatting has no size from `w:sz`.
    assert_eq!(complex(r#"<w:sz w:val="28"/><w:rtl/>"#), (20, 20));
    assert_eq!(complex(r#"<w:sz w:val="28"/><w:cs/>"#), (20, 20));
    assert_eq!(
        complex(r#"<w:sz w:val="28"/><w:szCs w:val="24"/><w:rtl/>"#),
        (24, 24)
    );
    // The complex script characters of an unmarked run take `w:sz` alone, ignoring `w:szCs`.
    assert_eq!(complex(r#"<w:sz w:val="28"/>"#), (28, 28));
    assert_eq!(complex(r#"<w:sz w:val="28"/><w:rtl w:val="0"/>"#), (28, 28));
    assert_eq!(
        complex(r#"<w:sz w:val="20"/><w:szCs w:val="28"/>"#),
        (20, 20)
    );
    assert_eq!(complex(r#"<w:szCs w:val="28"/>"#), (20, 20));
}

#[test]
fn inherits_run_direction_separately_from_complex_formatting() {
    let doc = parse(r#"<w:cs/><w:rtl w:val="0"/>"#);
    let direct = RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    let mut inherited = RunProps {
        rtl: Some(true),
        ..RunProps::default()
    };
    inherited.apply(&direct);
    assert_eq!(
        (inherited.complex, inherited.rtl),
        (Some(true), Some(false))
    );
    let doc = parse(r#"<w:cs w:val="0"/>"#);
    inherited.apply(&RunProps::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
    ));
    assert_eq!(
        (inherited.complex, inherited.rtl),
        (Some(false), Some(false))
    );
}

#[test]
fn reads_east_asian_fonts_and_language() {
    let doc = parse(
        r#"<w:rFonts w:ascii="Century" w:eastAsiaTheme="minorEastAsia"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>"#,
    );
    let props = RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(
        props.font_east_asia.as_deref(),
        Some(&FontRef::MinorEastAsia)
    );
    assert_eq!(
        props.east_asian_script(),
        Some(super::EastAsianScript::Japanese)
    );
    let en = parse(r#"<w:lang w:val="en-US" w:eastAsia="en-US"/>"#);
    let mut overridden = props.clone();
    overridden.apply(&RunProps::read(
        &mut PartReader::new(&en),
        en.root().unwrap(),
    ));
    assert_eq!(overridden.east_asian_script(), None);
    assert_eq!(
        overridden.east_asian_language,
        Some(super::EastAsianLanguage::NonEastAsian)
    );
    assert_eq!(props.east_asian().font_ascii, Some(FontRef::MinorEastAsia));
    let doc = parse(r#"<w:rFonts w:ascii="Century" w:eastAsia="MS Mincho"/>"#);
    let props = RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(
        props.east_asian().font_hansi,
        Some(FontRef::Name("MS Mincho".into()))
    );
}

#[test]
fn reads_text_outside_the_theme_fonts_as_missing_so_the_named_font_holds() {
    let doc = parse(
        r#"<w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="major" w:hAnsi="Cambria" w:cstheme="MinorBidi" w:eastAsiaTheme="minorEastAsia"/>"#,
    );
    let mut reader = PartReader::new(&doc);
    let props = RunProps::read(&mut reader, doc.root().unwrap());
    assert_eq!(props.font_ascii, Some(FontRef::MajorLatin));
    assert_eq!(props.font_hansi, Some(FontRef::Name("Cambria".into())));
    assert_eq!(props.font_cs, None);
    assert_eq!(props.font_east_asia, Some(Box::new(FontRef::MinorEastAsia)));
    assert_eq!(reader.invalid_values().len(), 2);
}

#[test]
fn reads_the_east_asian_hint_and_lets_the_run_override_its_style() {
    let doc = parse(r#"<w:rFonts w:ascii="Century" w:eastAsia="MS Mincho"/>"#);
    assert_eq!(
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).east_asian_hint,
        None
    );
    let hint = |value: &str| {
        let doc = parse(&format!(r#"<w:rFonts w:hint="{value}"/>"#));
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).east_asian_hint
    };
    assert_eq!(hint("eastAsia"), Some(true));
    assert_eq!(hint("default"), Some(false));
    assert_eq!(hint("cs"), Some(false));
    assert_eq!([hint("EastAsia"), hint(""), hint("latin")], [None; 3]);
    // A run's own hint wins over its style's.
    let mut style = RunProps {
        east_asian_hint: Some(true),
        ..RunProps::default()
    };
    style.apply(&RunProps {
        east_asian_hint: Some(false),
        ..RunProps::default()
    });
    assert_eq!(style.east_asian_hint, Some(false));
}

#[test]
fn reads_raised_and_lowered_text() {
    let position = |xml: &str| {
        let doc = parse(xml);
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).position
    };
    assert_eq!(
        position(r#"<w:position w:val="6"/>"#),
        Length::from_points(3)
    );
    assert_eq!(
        position(r#"<w:position w:val="-1"/>"#),
        Length::from_half_points(-1)
    );
    // Word reads a fraction without it, a universal measure in whole half points, and text
    // as 0.
    assert_eq!(
        position(r#"<w:position w:val="-6.8"/>"#),
        Length::from_points(-3)
    );
    assert_eq!(
        position(r#"<w:position w:val="3.4pt"/>"#),
        Length::from_points(3)
    );
    assert_eq!(position(r#"<w:position w:val="up"/>"#), Some(Length::ZERO));
    assert_eq!(position("<w:rFonts/>"), None);
}

#[test]
fn reads_shading_with_its_pattern() {
    let shading = |attributes: &str| {
        let doc = parse(&format!("<w:shd {attributes}/>"));
        let shd = doc.child_elements(doc.root().unwrap()).next().unwrap();
        super::read_shading(&mut PartReader::new(&doc), shd)
    };
    let fill = |r, g, b| Some(Color::Rgb([r, g, b]));
    assert_eq!(
        shading(r#"w:val="clear" w:color="auto" w:fill="D9D9D9""#),
        fill(217, 217, 217)
    );
    assert_eq!(shading(r#"w:val="clear" w:fill="auto""#), None);
    assert_eq!(shading(r#"w:val="nil" w:fill="FF0000""#), None);
    assert_eq!(
        shading(r#"w:val="solid" w:color="003366" w:fill="FFFFFF""#),
        fill(0, 51, 102)
    );
    // A 20% pattern of black on white is a light gray, and on no fill it is on white.
    assert_eq!(
        shading(r#"w:val="pct20" w:color="auto" w:fill="FFFFFF""#),
        fill(204, 204, 204)
    );
    assert_eq!(
        shading(r#"w:val="pct50" w:color="FF0000""#),
        fill(255, 128, 128)
    );
    assert_eq!(
        shading(r#"w:val="horzStripe" w:fill="00FF00""#),
        fill(0, 255, 0)
    );
}

#[test]
fn reads_highlights_and_paragraph_shading() {
    let doc = parse(r#"<w:highlight w:val="yellow"/><w:shd w:val="clear" w:fill="FF0000"/>"#);
    let run = RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(
        run.highlight,
        Some(Highlight::Color(HighlightColor::Yellow))
    );
    assert_eq!(run.shading, Some(Color::Rgb([255, 0, 0])));
    for (name, color) in [
        ("darkBlue", HighlightColor::DarkBlue),
        ("lightGray", HighlightColor::LightGray),
    ] {
        let doc = parse(&format!(r#"<w:highlight w:val="{name}"/>"#));
        assert_eq!(
            RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).highlight,
            Some(Highlight::Color(color))
        );
    }
    let highlight = |value: &str| {
        let doc = parse(&format!(r#"<w:highlight w:val="{value}"/>"#));
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).highlight
    };
    let read = ["none", "Yellow", "", "pink"].map(highlight);
    assert_eq!(read, [Some(Highlight::None), None, None, None]);
    let doc = parse(r#"<w:shd w:val="clear" w:fill="00FF00"/>"#);
    let para = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(para.shading, Some(Color::Rgb([0, 255, 0])));
}

/// Reads the outline of a `w14:textOutline` with these attributes and children, with the theme
/// colors of [`test_scheme`].
fn outline(inner: &str, width: &str) -> Option<TextOutline> {
    let doc = parse(&format!(
        r#"<w14:textOutline xmlns:w14="{W14}" {width}>{inner}</w14:textOutline>"#
    ));
    let mut reader = PartReader::new(&doc).with_scheme(test_scheme());
    RunProps::read(&mut reader, doc.root().unwrap()).outline
}

/// Reads the shadow of a `w14:shadow` with these attributes and this color.
fn shadow(attributes: &str, color: &str) -> Option<TextShadow> {
    let doc = parse(&format!(
        r#"<w14:shadow xmlns:w14="{W14}" {attributes}>{color}</w14:shadow>"#
    ));
    RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).shadow
}

#[test]
fn reads_text_shadows_that_show() {
    let black = r#"<w14:srgbClr w14:val="000000"><w14:alpha w14:val="60000"/></w14:srgbClr>"#;
    let preset = r#"w14:blurRad="50800" w14:dist="38100" w14:dir="2700000" w14:sx="100000" w14:sy="100000" w14:kx="0" w14:ky="0" w14:algn="tl""#;
    assert_eq!(
        shadow(preset, black),
        Some(TextShadow {
            blur: Length::from_emus(50_800).unwrap(),
            distance: Length::from_emus(38_100).unwrap(),
            direction: 2_700_000,
            color: Some([0, 0, 0]),
            transparency: 60_000,
        })
    );
    // An opaque color keeps transparency 0, and a scaled or skewed shadow drops its color.
    let blue = r#"<w14:srgbClr w14:val="4472C4"/>"#;
    assert_eq!(
        shadow(preset, blue).map(|shadow| (shadow.color, shadow.transparency)),
        Some((Some([0x44, 0x72, 0xC4]), 0))
    );
    assert_eq!(
        shadow(r#"w14:sx="100000" w14:sy="23000" w14:kx="800000""#, blue)
            .and_then(|shadow| shadow.color),
        None
    );
    // Missing lengths and direction are 0, and a direction out of its range is missing.
    let sharp = r#"<w14:schemeClr w14:val="accent1"/>"#;
    assert_eq!(
        shadow(
            r#"w14:sx="100000" w14:sy="100000" w14:dir="21600000""#,
            sharp
        ),
        Some(TextShadow::default())
    );
    // A shadow scaled to nothing, or of a color that is wholly transparent, does not show; a
    // transparency of 0 is opaque.
    assert_eq!(shadow(r#"w14:sx="0" w14:sy="100000""#, sharp), None);
    let clear = r#"<w14:srgbClr w14:val="000000"><w14:alpha w14:val="100000"/></w14:srgbClr>"#;
    assert_eq!(shadow(preset, clear), None);
    let opaque = r#"<w14:srgbClr w14:val="4472C4"><w14:alpha w14:val="0"/></w14:srgbClr>"#;
    assert_eq!(
        shadow(preset, opaque).and_then(|shadow| shadow.color),
        Some([0x44, 0x72, 0xC4])
    );
}

/// A solid outline of 11,112 EMUs.
fn solid(color: OutlineColor) -> TextOutline {
    TextOutline::Solid {
        width: Length::from_emus(11_112).unwrap(),
        color,
    }
}

#[test]
fn reads_text_outlines() {
    let width = r#"w14:w="11112""#;
    // A color of the theme keeps its color in the theme, with its modifiers, or none where the
    // theme does not give it.
    assert_eq!(
        outline(
            r#"<w14:solidFill><w14:schemeClr w14:val="accent1"/></w14:solidFill>"#,
            width
        ),
        Some(solid(OutlineColor::Scheme(Some([0x44, 0x72, 0xC4]))))
    );
    assert_eq!(
        outline(
            r#"<w14:solidFill><w14:schemeClr w14:val="accent1"><w14:lumMod w14:val="50000"/></w14:schemeClr></w14:solidFill>"#,
            width
        ),
        Some(solid(OutlineColor::Scheme(Some([0x20, 0x38, 0x64]))))
    );
    assert_eq!(
        outline(
            r#"<w14:solidFill><w14:schemeClr w14:val="accent2"/></w14:solidFill>"#,
            width
        ),
        Some(solid(OutlineColor::Scheme(None)))
    );
    assert_eq!(
        outline(
            r#"<w14:solidFill><w14:srgbClr w14:val="FF0080"/></w14:solidFill>"#,
            width
        ),
        Some(solid(OutlineColor::Rgb([255, 0, 128])))
    );
    assert_eq!(
        outline(r"<w14:noFill/>", r#"w14:w="0""#),
        Some(TextOutline::None)
    );
    // A solid line without a width has none.
    assert_eq!(
        outline(
            r#"<w14:solidFill><w14:schemeClr w14:val="tx1"/></w14:solidFill>"#,
            ""
        ),
        Some(TextOutline::Solid {
            width: Length::ZERO,
            color: OutlineColor::Scheme(None)
        })
    );
    // A later outline replaces an inherited one.
    let mut props = RunProps {
        outline: Some(solid(OutlineColor::Scheme(None))),
        ..RunProps::default()
    };
    props.apply(&RunProps {
        outline: Some(TextOutline::None),
        ..RunProps::default()
    });
    assert_eq!(props.outline, Some(TextOutline::None));
}

#[test]
fn reads_reflections_and_3d_formats_whatever_their_values() {
    let effect = |name: &str, attributes: &str| {
        let doc = parse(&format!(r#"<w14:{name} xmlns:w14="{W14}" {attributes}/>"#));
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).effect
    };
    // The values of an effect do not matter: an effect of zero size counts too.
    let zero = r#"w14:blurRad="0" w14:dist="0" w14:sx="0" w14:sy="0""#;
    assert_eq!(effect("reflection", zero), Some(true));
    assert_eq!(effect("props3d", r#"w14:extrusionH="57150""#), Some(true));
    // A shadow or a glow sets no effect.
    assert_eq!(effect("shadow", r#"w14:dist="38100""#), None);
    assert_eq!(effect("glow", r#"w14:rad="0""#), None);
    // An effect in another namespace is not Word's.
    let doc = parse(r"<w:reflection/>");
    assert_eq!(
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).effect,
        None
    );
}

/// The kinds of the warnings of reading run properties whose children are `xml`, where the
/// prefix `w14` names Word 2010's namespace.
/// The kinds of the warnings that the reader of the run properties `xml` gives, and then of the
/// features that their unsupported properties show, each once, as the layout warns of them for a
/// paragraph whose runs of these properties draw text.
fn run_warnings(xml: &str) -> Vec<&'static str> {
    let doc = Document::parse(
        format!(r#"<w:x xmlns:w="{W}" xmlns:w14="{W14}">{xml}</w:x>"#).as_bytes(),
        &Limits::default(),
    )
    .unwrap();
    let mut reader = PartReader::new(&doc);
    let props = RunProps::read(&mut reader, doc.root().unwrap());
    let mut warnings = crate::Warnings::new();
    reader.finish(&mut warnings);
    let mut kinds: Vec<&'static str> = warnings.iter().map(|(warning, _)| warning.kind()).collect();
    for (feature, _) in props.unsupported.shown() {
        if !kinds.contains(&feature.kind()) {
            kinds.push(feature.kind());
        }
    }
    kinds
}

#[test]
fn warns_of_the_fills_and_effects_of_text_that_draw_something_it_does_not_draw() {
    let effect = "text-effect-not-supported";
    let fill = "text-fill-not-supported";
    let black = r#"<w14:srgbClr w14:val="000000"/>"#;
    let clear = r#"<w14:srgbClr w14:val="000000"><w14:alpha w14:val="100000"/></w14:srgbClr>"#;
    let half = r#"<w14:srgbClr w14:val="000000"><w14:alpha w14:val="50000"/></w14:srgbClr>"#;
    let seen_shadow = r#"w14:blurRad="38100" w14:dist="19050" w14:dir="5400000" w14:sx="100000" w14:sy="100000" w14:kx="0" w14:ky="0" w14:algn="tl""#;
    let cases = [
        // A glow with a radius and a color that is seen: with no transparency or half of
        // one, not wholly transparent.
        (format!(r#"<w14:glow w14:rad="63500">{black}</w14:glow>"#), vec![effect]),
        (format!(r#"<w14:glow w14:rad="63500">{half}</w14:glow>"#), vec![effect]),
        (format!(r#"<w14:glow w14:rad="0">{black}</w14:glow>"#), vec![]),
        (format!("<w14:glow>{black}</w14:glow>"), vec![]),
        (format!(r#"<w14:glow w14:rad="63500">{clear}</w14:glow>"#), vec![]),
        // A shadow that is offset and scaled; a missing scale is 0, which shrinks it away.
        (format!("<w14:shadow {seen_shadow}>{black}</w14:shadow>"), vec![effect]),
        (format!(r#"<w14:shadow w14:dist="19050">{black}</w14:shadow>"#), vec![]),
        (format!("<w14:shadow {seen_shadow}>{clear}</w14:shadow>"), vec![]),
        // A reflection with an opacity, also one flipped by a negative scale.
        (
            r#"<w14:reflection w14:blurRad="6350" w14:stA="55000" w14:endA="300" w14:endPos="45500" w14:sx="100000" w14:sy="-100000"/>"#.into(),
            vec![effect],
        ),
        (
            r#"<w14:reflection w14:stA="0" w14:endA="0" w14:sx="100000" w14:sy="100000"/>"#.into(),
            vec![],
        ),
        (
            r#"<w14:reflection w14:blurRad="0" w14:stA="0" w14:stPos="0" w14:endA="0" w14:endPos="0" w14:dist="0" w14:dir="0" w14:fadeDir="0" w14:sx="0" w14:sy="0" w14:kx="0" w14:ky="0" w14:algn="none"/>"#.into(),
            vec![],
        ),
        // A turned camera, and the flat view from the front.
        (
            r#"<w14:scene3d><w14:camera w14:prst="isometricTopUp"/><w14:lightRig w14:rig="threePt" w14:dir="t"/></w14:scene3d>"#.into(),
            vec![effect],
        ),
        (
            r#"<w14:scene3d><w14:camera w14:prst="orthographicFront"/><w14:lightRig w14:rig="threePt" w14:dir="t"><w14:rot w14:lat="0" w14:lon="0" w14:rev="0"/></w14:lightRig></w14:scene3d>"#.into(),
            vec![],
        ),
        // A bevel of some size, an extrusion and a contour; a bevel without a size is none.
        (
            r#"<w14:props3d w14:extrusionH="0" w14:contourW="0" w14:prstMaterial="warmMatte"><w14:bevelT w14:w="38100" w14:h="38100" w14:prst="circle"/></w14:props3d>"#.into(),
            vec![effect],
        ),
        (r#"<w14:props3d w14:extrusionH="57150"/>"#.into(), vec![effect]),
        (r#"<w14:props3d w14:contourW="12700"/>"#.into(), vec![effect]),
        (
            r#"<w14:props3d w14:extrusionH="0" w14:contourW="0" w14:prstMaterial="none"><w14:bevelT w14:prst="circle"/><w14:bevelB w14:w="38100" w14:h="0"/></w14:props3d>"#.into(),
            vec![],
        ),
        // Supported text fills (noFill, opaque linear gradFill, solidFill with/without alpha) draw
        // without warning; unsupported fills (path/radial gradFill, translucent gradient stops)
        // still warn `text-fill-not-supported`.
        ("<w14:textFill><w14:noFill/></w14:textFill>".into(), vec![]),
        (
            r#"<w14:textFill><w14:gradFill><w14:gsLst><w14:gs w14:pos="0"><w14:schemeClr w14:val="accent1"/></w14:gs><w14:gs w14:pos="100000"><w14:schemeClr w14:val="accent2"/></w14:gs></w14:gsLst><w14:lin w14:ang="5400000" w14:scaled="0"/></w14:gradFill></w14:textFill>"#.into(),
            vec![],
        ),
        (
            r#"<w14:textFill><w14:gradFill><w14:gsLst><w14:gs w14:pos="0"><w14:srgbClr w14:val="FF0000"/></w14:gs><w14:gs w14:pos="100000"><w14:srgbClr w14:val="0000FF"/></w14:gs></w14:gsLst><w14:path w14:path="circle"/></w14:gradFill></w14:textFill>"#.into(),
            vec![fill],
        ),
        (
            format!(
                r#"<w14:textFill><w14:gradFill><w14:gsLst><w14:gs w14:pos="0">{half}</w14:gs><w14:gs w14:pos="100000">{black}</w14:gs></w14:gsLst><w14:lin w14:ang="0" w14:scaled="0"/></w14:gradFill></w14:textFill>"#
            ),
            vec![fill],
        ),
        (format!("<w14:textFill><w14:solidFill>{half}</w14:solidFill></w14:textFill>"), vec![]),
        (format!("<w14:textFill><w14:solidFill>{black}</w14:solidFill></w14:textFill>"), vec![]),
        (
            r#"<w14:textFill><w14:solidFill><w14:schemeClr w14:val="accent1"><w14:lumMod w14:val="75000"/></w14:schemeClr></w14:solidFill></w14:textFill>"#.into(),
            vec![],
        ),
        ("<w14:textFill/>".into(), vec![]),
        // A gradient outline and a transparent one; a solid opaque one is drawn.
        (
            format!(r#"<w14:textOutline w14:w="9525"><w14:solidFill>{half}</w14:solidFill></w14:textOutline>"#),
            vec!["text-outline-fill-not-supported"],
        ),
        (
            r#"<w14:textOutline w14:w="9525"><w14:gradFill><w14:gsLst><w14:gs w14:pos="0"><w14:schemeClr w14:val="accent1"/></w14:gs><w14:gs w14:pos="100000"><w14:schemeClr w14:val="accent2"/></w14:gs></w14:gsLst></w14:gradFill></w14:textOutline>"#.into(),
            vec!["text-outline-fill-not-supported"],
        ),
        (format!(r#"<w14:textOutline w14:w="9525"><w14:solidFill>{black}</w14:solidFill></w14:textOutline>"#), vec![]),
        // A size that does not read counts as missing, 0, with its own warning.
        (
            format!(r#"<w14:glow w14:rad="wide">{black}</w14:glow>"#),
            vec!["invalid-value"],
        ),
        // The shadow of WordprocessingML is another element, which is off here.
        (r#"<w:shadow w:val="0"/>"#.into(), vec![]),
    ];
    for (xml, want) in cases {
        assert_eq!(run_warnings(&xml), want, "{xml}");
    }
}

#[test]
fn warns_of_the_run_properties_that_show_what_it_does_not_draw() {
    let effect = "text-effect-not-supported";
    let east_asian = "east-asian-layout-not-supported";
    let cases = [
        // An outline, shadow, emboss or imprint that is on, and each of them off.
        ("<w:outline/>", vec![effect]),
        (r#"<w:shadow w:val="1"/>"#, vec![effect]),
        (r#"<w:emboss w:val="true"/>"#, vec![effect]),
        ("<w:imprint/>", vec![effect]),
        (
            r#"<w:outline w:val="0"/><w:shadow w:val="false"/><w:emboss w:val="off"/><w:imprint w:val="none"/>"#,
            vec![],
        ),
        // A double strike that is on; one that is off, and a single strike, are drawn.
        ("<w:dstrike/>", vec!["double-strike-not-supported"]),
        (r#"<w:dstrike w:val="0"/><w:strike/>"#, vec![]),
        // Inline character borders are drawn (no unsupported warning).
        (
            r#"<w:bdr w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#,
            vec![],
        ),
        (r#"<w:bdr w:val="dashDotStroked" w:sz="24"/>"#, vec![]),
        (
            r#"<w:bdr w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
            vec![],
        ),
        (r#"<w:bdr w:val="nil"/>"#, vec![]),
        // Run fit-to-width is supported (no unsupported warning).
        (r#"<w:fitText w:val="1440" w:id="1"/>"#, vec![]),
        (r#"<w:fitText w:val="2.5cm" w:id="1"/>"#, vec![]),
        (r#"<w:fitText w:val="0" w:id="1"/>"#, vec![]),
        // An emphasis mark, and none.
        (r#"<w:em w:val="dot"/>"#, vec![east_asian]),
        (r#"<w:em w:val="underDot"/>"#, vec![east_asian]),
        (r#"<w:em w:val="none"/>"#, vec![]),
        // Two lines in one, text turned in its line, and neither.
        (
            r#"<w:eastAsianLayout w:id="1" w:combine="1" w:combineBrackets="round"/>"#,
            vec![east_asian],
        ),
        (
            r#"<w:eastAsianLayout w:id="2" w:vert="on"/>"#,
            vec![east_asian],
        ),
        (
            r#"<w:eastAsianLayout w:id="3" w:combine="0" w:vert="false" w:vertCompress="1"/>"#,
            vec![],
        ),
        // Each feature warns once for the part.
        ("<w:outline/><w:shadow/><w:imprint/>", vec![effect]),
    ];
    for (xml, want) in cases {
        assert_eq!(run_warnings(xml), want, "{xml}");
    }
}

#[test]
fn sets_no_outline_for_fills_and_elements_that_it_does_not_read() {
    let width = r#"w14:w="11112""#;
    assert_eq!(outline(r"<w14:gradFill/>", width), None);
    assert_eq!(
        outline(
            r#"<w14:solidFill><w14:srgbClr w14:val="auto"/></w14:solidFill>"#,
            width
        ),
        None
    );
    assert_eq!(outline(r"<w14:solidFill/>", width), None);
    // An outline in another namespace is not Word's.
    let doc = parse(r"<w:textOutline><w:noFill/></w:textOutline>");
    assert_eq!(
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).outline,
        None
    );
}

#[test]
fn turns_on_standard_ligatures_for_every_value_that_names_them() {
    let ligatures = |value: &str| {
        let doc = parse(&format!(
            r#"<w14:ligatures xmlns:w14="{W14}" w14:val="{value}"/>"#
        ));
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).ligatures
    };
    for on in [
        "standard",
        "standardContextual",
        "standardHistorical",
        "all",
    ] {
        assert_eq!(ligatures(on), Some(true), "{on}");
    }
    for off in ["none", "contextual", "historicalDiscretional"] {
        assert_eq!(ligatures(off), Some(false), "{off}");
    }
    let doc = parse(&format!(r#"<w14:ligatures xmlns:w14="{W14}"/>"#));
    assert_eq!(
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).ligatures,
        None
    );
    let mut props = RunProps {
        ligatures: Some(true),
        ..RunProps::default()
    };
    props.apply(&RunProps {
        ligatures: Some(false),
        ..RunProps::default()
    });
    assert_eq!(props.ligatures, Some(false));
}

#[test]
fn reads_number_spacing_and_form_and_default_resets_inherited_value() {
    use f_office_fonts::{NumberForm, NumberSpacing};

    let read_pair = |xml: &str| {
        let doc = parse(xml);
        let p = RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
        (p.num_spacing, p.num_form)
    };
    assert_eq!(
        read_pair(&format!(
            r#"<w14:numSpacing xmlns:w14="{W14}" w14:val="proportional"/><w14:numForm xmlns:w14="{W14}" w14:val="oldStyle"/>"#
        )),
        (
            Some(NumberSpacing::Proportional),
            Some(NumberForm::OldStyle)
        )
    );
    assert_eq!(
        read_pair(&format!(
            r#"<w14:numSpacing xmlns:w14="{W14}" w14:val="tabular"/><w14:numForm xmlns:w14="{W14}" w14:val="lining"/>"#
        )),
        (Some(NumberSpacing::Tabular), Some(NumberForm::Lining))
    );
    let mut inherited = RunProps {
        num_spacing: Some(NumberSpacing::Proportional),
        num_form: Some(NumberForm::OldStyle),
        ..RunProps::default()
    };
    let reset_spacing = RunProps::read(
        &mut PartReader::new(&parse(&format!(
            r#"<w14:numSpacing xmlns:w14="{W14}" w14:val="default"/>"#
        ))),
        parse(&format!(
            r#"<w14:numSpacing xmlns:w14="{W14}" w14:val="default"/>"#
        ))
        .root()
        .unwrap(),
    );
    inherited.apply(&reset_spacing);
    assert_eq!(inherited.num_spacing, Some(NumberSpacing::Default));
    assert_eq!(inherited.num_form, Some(NumberForm::OldStyle));
}

#[test]
fn reads_contextual_alternates_stylistic_sets_and_non_standard_ligatures() {
    let read = |xml: &str| {
        let doc = parse(xml);
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
    };
    let cntxt_cases = [
        (format!(r#"<w14:cntxtAlts xmlns:w14="{W14}"/>"#), Some(true)),
        (
            format!(r#"<w14:cntxtAlts xmlns:w14="{W14}" w14:val="1"/>"#),
            Some(true),
        ),
        (
            format!(r#"<w14:cntxtAlts xmlns:w14="{W14}" w14:val="0"/>"#),
            Some(false),
        ),
    ];
    for (xml, expected) in cntxt_cases {
        assert_eq!(read(&xml).open_type_flags.contextual_alternates(), expected);
    }
    let sset_cases = [
        (
            format!(r#"<w14:stylisticSets xmlns:w14="{W14}"/>"#),
            Some(false),
        ),
        (
            format!(
                r#"<w14:stylisticSets xmlns:w14="{W14}"><w14:styleSet w14:id="1" w14:val="off"/></w14:stylisticSets>"#
            ),
            Some(false),
        ),
        (
            format!(
                r#"<w14:stylisticSets xmlns:w14="{W14}"><w14:styleSet w14:id="1" w14:val="on"/></w14:stylisticSets>"#
            ),
            Some(true),
        ),
    ];
    for (xml, expected) in sset_cases {
        assert_eq!(read(&xml).open_type_flags.stylistic_sets(), expected);
    }
    let ctx_lig = read(&format!(
        r#"<w14:ligatures xmlns:w14="{W14}" w14:val="contextual"/>"#
    ));
    assert_eq!(
        (
            ctx_lig.ligatures,
            ctx_lig.open_type_flags.open_type_ligatures()
        ),
        (Some(false), Some(true))
    );
    let none_lig = read(&format!(
        r#"<w14:ligatures xmlns:w14="{W14}" w14:val="none"/>"#
    ));
    assert_eq!(
        (
            none_lig.ligatures,
            none_lig.open_type_flags.open_type_ligatures()
        ),
        (Some(false), Some(false))
    );
}

#[test]
fn reads_vertical_alignment_and_hidden_text() {
    let doc = parse(
        r#"<w:vertAlign w:val="superscript"/><w:vanish/><w:kern w:val="28"/><w:smallCaps/><w:spacing w:val="-8"/>"#,
    );
    let mut props = RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(props.vertical, Some(VerticalAlign::Superscript));
    assert_eq!((props.hidden, props.kern), (Some(true), Some(28)));
    assert_eq!(props.small_caps, Some(true));
    assert_eq!(props.spacing, Length::from_twips(-8));
    props.apply(&RunProps {
        kern: Some(0),
        ..RunProps::default()
    });
    assert_eq!(props.kern, Some(0));
}

/// The counts of the warnings `value-not-supported` and `double-strike-not-supported` that the
/// run properties `xml` give on a target whose underline forms are `forms`, and which draws
/// emphasis marks where it draws the underlines by their kind.
fn underline_warnings(xml: &str, forms: crate::quirks::UnderlineForms) -> (usize, usize) {
    let doc = parse(xml);
    let emphasis = match forms {
        crate::quirks::UnderlineForms::AllSingle => crate::quirks::EmphasisMarks::Undrawn,
        crate::quirks::UnderlineForms::ByKind => crate::quirks::EmphasisMarks::ByLanguage,
    };
    let kinds = crate::reader::settings::LineKinds::with_forms(forms, emphasis);
    let mut reader = PartReader::new(&doc).with_line_kinds(kinds);
    let run = RunProps::read(&mut reader, doc.root().unwrap());
    (
        reader.unsupported_values().len(),
        run.unsupported.shown().count(),
    )
}

#[test]
fn warns_of_a_line_or_an_emphasis_mark_only_where_the_target_draws_another_form_or_none() {
    use crate::quirks::UnderlineForms::{AllSingle, ByKind};
    let double = r#"<w:u w:val="double"/>"#;
    let cases = [
        // A target that draws each kind in its own form draws a double underline and a double
        // strike as they are, and a wave too.
        (double, ByKind, (0, 0)),
        (r#"<w:u w:val="dotDash"/>"#, ByKind, (0, 0)),
        (r#"<w:u w:val="wave"/>"#, ByKind, (0, 0)),
        ("<w:dstrike/>", ByKind, (0, 0)),
        (r#"<w:em w:val="dot"/>"#, ByKind, (0, 0)),
        // A target that draws every line as a single one warns of each other kind and of the
        // double strike, and of neither a single underline nor none.
        (double, AllSingle, (1, 0)),
        (r#"<w:u w:val="single"/>"#, AllSingle, (0, 0)),
        (r#"<w:u w:val="none"/>"#, AllSingle, (0, 0)),
        ("<w:dstrike/>", AllSingle, (0, 1)),
        (r#"<w:em w:val="dot"/>"#, AllSingle, (0, 1)),
    ];
    let warned = cases.map(|(xml, forms, _)| underline_warnings(xml, forms));
    assert_eq!(warned, cases.map(|(_, _, expected)| expected));
}

#[test]
fn reads_each_kind_of_underline_and_text_as_missing() {
    use super::Underline;
    let doc = parse(r#"<w:u w:val="double"/>"#);
    let mut reader = PartReader::new(&doc);
    let run = RunProps::read(&mut reader, doc.root().unwrap());
    assert_eq!(run.underline, Some(Underline::Double));
    // A reader without a target draws every kind as a single underline, so a double one reads
    // as drawn as another value.
    assert_eq!(reader.unsupported_values().len(), 1);
    let underline = |value: &str| {
        let doc = parse(&format!(r#"<w:u w:val="{value}"/>"#));
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).underline
    };
    let read = ["single", "none", "dotDotDash", "Single", "", "wavy"].map(underline);
    assert_eq!(
        read,
        [
            Some(Underline::Single),
            Some(Underline::None),
            Some(Underline::DotDotDash),
            None,
            None,
            None
        ]
    );
}

#[test]
fn reads_underline_color_and_theme_tints() {
    use super::Underline;
    let theme = Document::parse(
        format!(
            r#"<a:clrScheme xmlns:a="{}"><a:accent1><a:srgbClr val="4472C4"/></a:accent1></a:clrScheme>"#,
            crate::ns::A
        )
        .as_bytes(),
        &Limits::default(),
    )
    .unwrap();
    let scheme = f_office_drawingml::color::SchemeColors::read(
        &theme,
        theme.root().unwrap(),
        &mut f_office_warnings::Warnings::new(),
    );
    let read_u = |attrs: &str| {
        let doc = parse(&format!("<w:u {attrs}/>"));
        let mut reader = PartReader::new(&doc).with_scheme(scheme);
        let props = RunProps::read(&mut reader, doc.root().unwrap());
        (props.underline, props.underline_color)
    };
    let actual = [
        r#"w:val="single" w:color="FF0000""#,
        r#"w:val="single" w:color="auto""#,
        r#"w:val="single" w:themeColor="accent1" w:themeTint="99""#,
        r#"w:val="single" w:themeColor="accent1" w:themeShade="BF""#,
    ]
    .map(read_u);
    assert_eq!(
        actual,
        [
            (Some(Underline::Single), Some(parse_color("FF0000"))),
            (Some(Underline::Single), Some(Color::Auto)),
            (Some(Underline::Single), Some(parse_color("8EAADB"))),
            (Some(Underline::Single), Some(parse_color("2F5496"))),
        ]
    );
}

#[test]
fn cascades_underline_color_independently_of_kind() {
    use super::Underline;
    let read = |xml: &str| {
        let doc = parse(xml);
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
    };
    let mut style = read(r#"<w:u w:val="single"/>"#);
    // Color-only <w:u w:color="FF0000"/> keeps the inherited underline kind.
    style.apply(&read(r#"<w:u w:color="FF0000"/>"#));
    assert_eq!(
        (style.underline, style.underline_color),
        (Some(Underline::Single), Some(parse_color("FF0000")))
    );
    // Style-only <w:u w:val="double"/> keeps the inherited underline color.
    style.apply(&read(r#"<w:u w:val="double"/>"#));
    assert_eq!(
        (style.underline, style.underline_color),
        (Some(Underline::Double), Some(parse_color("FF0000")))
    );
    // Color-only <w:u w:color="auto"/> resets color to Auto while keeping the inherited kind.
    style.apply(&read(r#"<w:u w:color="auto"/>"#));
    assert_eq!(
        (style.underline, style.underline_color),
        (Some(Underline::Double), Some(Color::Auto))
    );
}

#[test]
fn reads_a_double_strike_as_two_lines_and_the_later_strike_property_wins() {
    use super::Strike;
    let strike = |xml: &str| {
        let doc = parse(xml);
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).strike
    };
    assert_eq!(strike("<w:dstrike/>"), Some(Strike::Double));
    assert_eq!(strike("<w:strike/>"), Some(Strike::Single));
    // A double strike that is off takes back a double strike, and leaves a single one.
    assert_eq!(
        strike(r#"<w:dstrike/><w:dstrike w:val="0"/>"#),
        Some(Strike::None)
    );
    assert_eq!(
        strike(r#"<w:strike/><w:dstrike w:val="0"/>"#),
        Some(Strike::Single)
    );
    assert_eq!(strike(r#"<w:dstrike w:val="0"/>"#), None);
}

#[test]
fn reads_the_vertical_alignment_of_a_run_and_text_outside_its_type_as_missing() {
    let vertical = |value: &str| {
        let doc = parse(&format!(r#"<w:vertAlign w:val="{value}"/>"#));
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).vertical
    };
    let read = [
        "subscript",
        "baseline",
        "superscript",
        "Superscript",
        "",
        "raised",
    ]
    .map(vertical);
    let (sub, base) = (VerticalAlign::Subscript, VerticalAlign::Baseline);
    let sup = VerticalAlign::Superscript;
    assert_eq!(read, [Some(sub), Some(base), Some(sup), None, None, None]);
}

#[test]
fn reads_paragraph_properties() {
    let doc = parse(
        r#"<w:pStyle w:val="Heading1"/><w:jc w:val="both"/><w:spacing w:before="120" w:after="160" w:line="259" w:lineRule="auto"/><w:ind w:left="720" w:right="360" w:hanging="360"/><w:contextualSpacing/><w:rPr><w:sz w:val="36"/></w:rPr>"#,
    );
    let props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(props.style.as_deref(), Some("Heading1"));
    assert_eq!(props.alignment, Some(Alignment::Both));
    assert_eq!(props.before, Length::from_twips(120));
    assert_eq!(props.after, Length::from_twips(160));
    assert_eq!(props.line, Some(LineSpacing::Auto(259)));
    assert_eq!(props.mark.size, Some(36));
}

#[test]
fn reads_the_kashida_alignments_as_justified_and_thai_distribution_as_its_own() {
    let read = |value: &str| {
        let doc = parse(&format!(r#"<w:jc w:val="{value}"/>"#));
        ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).alignment
    };
    let both = Some(Alignment::Both);
    let read = [
        "lowKashida",
        "mediumKashida",
        "highKashida",
        "distribute",
        "thaiDistribute",
    ]
    .map(read);
    assert_eq!(
        read,
        [both, both, both, both, Some(Alignment::ThaiDistribute)]
    );
}

#[test]
fn keeps_the_kashidas_of_the_alignment() {
    use super::paragraph::Kashidas;
    let read = |value: &str| {
        let doc = parse(&format!(r#"<w:jc w:val="{value}"/>"#));
        ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).kashidas
    };
    assert_eq!(
        [
            "lowKashida",
            "mediumKashida",
            "highKashida",
            "both",
            "numTab"
        ]
        .map(read),
        [
            Some(Kashidas::Low),
            Some(Kashidas::Medium),
            Some(Kashidas::High),
            Some(Kashidas::None),
            None
        ]
    );
    // A paragraph's own `both` takes the kashidas of its style's `lowKashida` away.
    let mut props = ParaProps {
        kashidas: Some(Kashidas::Low),
        ..ParaProps::default()
    };
    props.apply(&ParaProps {
        alignment: Some(Alignment::Both),
        kashidas: Some(Kashidas::None),
        ..ParaProps::default()
    });
    assert_eq!(props.kashidas, Some(Kashidas::None));
}

#[test]
fn keeps_distribute_of_the_alignment() {
    let read = |value: &str| {
        let doc = parse(&format!(r#"<w:jc w:val="{value}"/>"#));
        let mut reader = PartReader::new(&doc);
        let props = ParaProps::read(&mut reader, doc.root().unwrap());
        (
            props.is_distributed(),
            reader.unsupported_values().is_empty(),
        )
    };
    assert_eq!(
        ["distribute", "both", "left", "numTab"].map(read),
        [(true, true), (false, true), (false, true), (false, false)]
    );
    // A paragraph's own `both` clears a style's `distribute`, while an unset alignment keeps it.
    let mut kept = ParaProps {
        alignment: Some(Alignment::Both),
        distribute: Some(true),
        ..ParaProps::default()
    };
    kept.apply(&ParaProps::default());
    assert!(kept.is_distributed());
    kept.apply(&ParaProps {
        alignment: Some(Alignment::Both),
        distribute: Some(false),
        ..ParaProps::default()
    });
    assert!(!kept.is_distributed());
}

#[test]
fn reads_the_text_alignment_with_the_part_that_sets_it() {
    use super::SetIn;
    use super::paragraph::TextAlignment;
    use f_office_warnings::Name;
    let read = |part: &str, value: &str| {
        let doc = parse(&format!(r#"<w:textAlignment w:val="{value}"/>"#));
        ParaProps::read(
            &mut PartReader::of_part(&doc, part, &crate::body::TEST_PARAGRAPH_IDS),
            doc.root().unwrap(),
        )
        .text_alignment
    };
    let set = |part: &str, value| {
        Some(SetIn {
            value,
            part: std::rc::Rc::new(Name::new(part)),
        })
    };
    let main = crate::testing::DOCUMENT;
    let styles = "word/styles.xml";
    let cases = [
        ("auto", TextAlignment::Auto),
        ("baseline", TextAlignment::Baseline),
        ("top", TextAlignment::Top),
        ("center", TextAlignment::Center),
        ("bottom", TextAlignment::Bottom),
    ];
    for (value, alignment) in cases {
        assert_eq!(read(main, value), set(main, alignment), "{value}");
        let off = matches!(value, "top" | "center" | "bottom");
        assert_eq!(alignment.off_baseline(), off, "{value}");
    }
    assert_eq!(read(main, "middle"), None);
    // The paragraph's own value stands over its style's, and no value of its own keeps the
    // style's, with the style's part.
    let mut cascade = ParaProps {
        text_alignment: read(styles, "center"),
        ..ParaProps::default()
    };
    cascade.apply(&ParaProps::default());
    assert_eq!(cascade.text_alignment, set(styles, TextAlignment::Center));
    cascade.apply(&ParaProps {
        text_alignment: read(main, "baseline"),
        ..ParaProps::default()
    });
    assert_eq!(cascade.text_alignment, set(main, TextAlignment::Baseline));
}

#[test]
fn reads_overflow_punct_on_by_default_and_off_where_a_layer_turns_it_off() {
    let read = |xml: &str| {
        let doc = parse(xml);
        ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
    };
    assert!(ParaProps::default().flags().overflow_punct);
    let value = |props: &ParaProps| props.overflow_punct.as_ref().map(|set| set.value);
    let off = read(r#"<w:overflowPunct w:val="0"/>"#);
    assert_eq!(value(&off), Some(false));
    assert!(!off.flags().overflow_punct);
    assert_eq!(value(&read("<w:overflowPunct/>")), Some(true));
    // A style that turns it off holds for a paragraph that sets nothing, and the paragraph's
    // own value stands over the style's.
    let mut cascade = off.clone();
    cascade.apply(&ParaProps::default());
    assert!(!cascade.flags().overflow_punct);
    cascade.apply(&read(r#"<w:overflowPunct w:val="true"/>"#));
    assert!(cascade.flags().overflow_punct);
}

#[test]
fn reads_indents() {
    let doc = parse(
        r#"<w:ind w:left="720" w:right="360" w:hanging="360"/><w:contextualSpacing/><w:widowControl w:val="0"/><w:keepNext/><w:keepLines w:val="false"/>"#,
    );
    let props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(
        (props.keep_next, props.keep_lines),
        (Some(true), Some(false))
    );
    assert_eq!(props.indent_left, Length::from_twips(720));
    assert_eq!(props.indent_right, Length::from_twips(360));
    assert_eq!(props.indent_first, Length::from_twips(-360));
    assert_eq!(props.contextual_spacing, Some(true));
    assert_eq!(props.widow_control, Some(false));
}

#[test]
fn reads_the_tracked_change_of_the_paragraph_mark() {
    use super::MarkChange;
    let change = |rpr: &str| {
        let doc = parse(&format!("<w:rPr>{rpr}</w:rPr>"));
        ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap()).mark_change
    };
    assert_eq!(change(r#"<w:del w:id="1"/>"#), Some(MarkChange::Deleted));
    assert_eq!(
        change(r#"<w:moveFrom w:id="1"/>"#),
        Some(MarkChange::Deleted)
    );
    assert_eq!(change(r#"<w:ins w:id="1"/>"#), Some(MarkChange::Inserted));
    assert_eq!(change("<w:b/>"), None);
    // The properties before a tracked change of them.
    let doc = parse(
        r#"<w:pPrChange w:id="2"><w:pPr><w:pStyle w:val="ListParagraph"/><w:numPr><w:numId w:val="2"/></w:numPr></w:pPr></w:pPrChange>"#,
    );
    let original = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
        .original
        .unwrap();
    assert_eq!(
        (original.style.as_deref(), original.numbering),
        (Some("ListParagraph"), Some(ListRef::of(2)))
    );
}

#[test]
fn reads_the_list_and_level() {
    let doc = parse(r#"<w:numPr><w:ilvl w:val="2"/><w:numId w:val="7"/></w:numPr>"#);
    let props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(
        (props.numbering, props.numbering_level),
        (Some(ListRef::of(7)), Some(ListLevel::At(2)))
    );
    let list = |xml: &str| {
        let doc = parse(xml);
        let props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
        (props.numbering, props.numbering_level)
    };
    assert_eq!(
        list(r#"<w:numPr><w:numId w:val="3"/></w:numPr>"#),
        (Some(ListRef::of(3)), None)
    );
    assert_eq!(
        list(r#"<w:numPr><w:ilvl w:val="1"/></w:numPr>"#),
        (None, Some(ListLevel::At(1)))
    );
}

#[test]
fn reads_a_list_level_as_written_or_by_its_octet() {
    let level = |value: &str, reading| {
        let doc = parse(&format!(
            r#"<w:numPr><w:ilvl w:val="{value}"/><w:numId w:val="1"/></w:numPr>"#
        ));
        let mut reader = PartReader::new(&doc)
            .with_list_levels(crate::reader::settings::ListLevels::with_reading(reading));
        ParaProps::read(&mut reader, doc.root().unwrap()).numbering_level
    };
    let (at, none) = (
        |index| Some(ListLevel::At(index)),
        Some(ListLevel::Unnumbered),
    );
    // As written, a value is its level, and a negative value is missing.
    for (value, read) in [("3", at(3)), ("+2", at(2)), ("12", at(12)), ("-1", None)] {
        assert_eq!(level(value, ListLevelReading::AsWritten), read, "{value}");
    }
    // By its octet, the value modulo 256 reads through Word's table.
    let octets = [
        ("0", at(0)),
        ("8", at(8)),
        ("9", none),
        ("12", none),
        ("13", at(8)),
        ("14", at(8)),
        ("15", at(0)),
        ("16", at(8)),
        ("255", at(8)),
        ("256", at(0)),
        ("265", none),
        ("271", at(0)),
        ("-1", at(8)),
        ("-245", none),
        ("-256", at(0)),
        ("+2", at(2)),
        ("2.7", at(2)),
        ("two", None),
    ];
    for (value, read) in octets {
        assert_eq!(level(value, ListLevelReading::ByOctet), read, "{value}");
    }
}

#[test]
fn takes_the_list_and_the_level_from_different_layers() {
    let doc = parse(r#"<w:numPr><w:numId w:val="4"/></w:numPr>"#);
    let mut props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    let doc = parse(r#"<w:numPr><w:ilvl w:val="1"/></w:numPr>"#);
    props.apply(&ParaProps::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
    ));
    assert_eq!(
        (props.numbering, props.numbering_level),
        (Some(ListRef::of(4)), Some(ListLevel::At(1)))
    );
}

/// A list ID reads once as a number: 0 removes the list of the
/// paragraph's styles (ECMA-376 17.9.18), another number is the ID of a list instance, and text
/// that does not read as a number counts as missing, with a warning.
#[test]
fn reads_a_list_id_as_a_number_whose_zero_removes_the_list() {
    let list = |value: &str| {
        let doc = parse(&format!(r#"<w:numPr><w:numId w:val="{value}"/></w:numPr>"#));
        let mut reader = PartReader::new(&doc);
        let props = ParaProps::read(&mut reader, doc.root().unwrap());
        (props.numbering, reader.invalid_values().len())
    };
    assert_eq!(list("0"), (Some(ListRef::Removed), 0));
    assert_eq!(ListRef::Removed.id(), None);
    let twelve = ListRef::of(12);
    assert_eq!(list("12"), (Some(twelve), 0));
    assert_eq!(twelve.id().map(u32::from), Some(12));
    assert_eq!(list("one"), (None, 1));
}

#[test]
fn reads_paragraph_borders() {
    let doc = parse(
        r#"<w:pBdr><w:top w:val="nil"/><w:bottom w:val="single" w:sz="12" w:space="1" w:color="FF0000"/></w:pBdr>"#,
    );
    let borders = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
        .borders
        .unwrap();
    assert_eq!(borders.top, None);
    let bottom = borders.bottom.unwrap();
    assert_eq!(Some(bottom.width), Length::from_eighth_points(12));
    assert_eq!(Some(bottom.space), Length::from_points(1));
    assert_eq!(bottom.color, Color::Rgb([255, 0, 0]));
}

#[test]
fn reads_a_border_between_paragraphs_and_warns_of_a_bar_border_with_a_line() {
    let read = |sides: &str| {
        let doc = parse(&format!("<w:pBdr>{sides}</w:pBdr>"));
        let mut reader = PartReader::new(&doc);
        let borders = ParaProps::read(&mut reader, doc.root().unwrap())
            .borders
            .unwrap();
        let mut warnings = crate::Warnings::default();
        reader.finish(&mut warnings);
        let kinds: Vec<(String, u32)> = warnings
            .iter()
            .map(|(warning, count)| (warning.kind().to_string(), count))
            .collect();
        (*borders, kinds)
    };
    let top = r#"<w:top w:val="single" w:sz="4" w:space="1"/>"#;
    let (alone, kinds) = read(top);
    assert_eq!(kinds, []);
    // An art border has a line, which F-Office would draw as one line.
    let (borders, kinds) = read(&format!(
        r#"{top}<w:between w:val="single" w:sz="4" w:space="1"/><w:bar w:val="apples" w:sz="12"/>"#
    ));
    assert_eq!(
        Borders {
            between: None,
            bar: false,
            ..borders
        },
        alone,
        "the other sides stay"
    );
    let between = borders
        .between
        .expect("the side between the paragraphs is read");
    assert_eq!(between.width, Length::from_eighth_points(4).unwrap());
    assert_eq!(between.space, Length::from_points(1).unwrap());
    assert_eq!(kinds, [("bar-border-not-supported".to_string(), 1)]);
    // A side of none or nil, without a style or of text outside the type has no line.
    for side in [
        r#"<w:between w:val="none" w:sz="4"/>"#,
        r#"<w:bar w:val="nil"/>"#,
        r#"<w:between w:sz="4"/>"#,
        r#"<w:bar w:val="nothing" w:sz="4"/>"#,
    ] {
        assert_eq!(read(side).1, [], "{side}");
    }
}

#[test]
fn reads_a_top_or_bottom_border_of_none_with_a_space_as_a_none_border() {
    let read = |sides: &str| {
        let doc = parse(&format!("<w:pBdr>{sides}</w:pBdr>"));
        ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
            .borders
            .unwrap()
    };
    let borders = read(
        r#"<w:top w:val="none" w:sz="0" w:space="4"/><w:bottom w:val="none" w:sz="0" w:space="10"/><w:left w:val="none" w:space="4"/>"#,
    );
    let (top, bottom) = (borders.top.unwrap(), borders.bottom.unwrap());
    assert!(top.is_none() && bottom.is_none());
    assert_eq!(
        (Some(top.space), Some(bottom.space)),
        (Length::from_points(4), Length::from_points(10))
    );
    assert_eq!((bottom.width, bottom.lines().len()), (Length::ZERO, 0));
    assert_eq!(borders.left, None);
    assert_eq!(borders.without_none(), Borders::default());
    // A border of nil, or of none without a space, is no border.
    let borders = read(r#"<w:top w:val="nil" w:space="4"/><w:bottom w:val="none" w:space="0"/>"#);
    assert_eq!((borders.top, borders.bottom), (None, None));
}

#[test]
fn drops_the_fraction_of_a_border_side_and_reads_one_that_does_not_read_as_0() {
    let side = |attributes: &str| {
        let doc = parse(&format!(
            r#"<w:pBdr><w:top w:val="single" {attributes}/></w:pBdr>"#
        ));
        let mut reader = PartReader::new(&doc);
        let top = ParaProps::read(&mut reader, doc.root().unwrap())
            .borders
            .and_then(|borders| borders.top)
            .map(|top| (top.width, top.space));
        (top, reader.invalid_values().len())
    };
    let eighths = |n| Length::from_eighth_points(n).unwrap();
    let points = |n| Length::from_points(n).unwrap();
    assert_eq!(
        side(r#"w:sz="15.6" w:space="4.6""#),
        (Some((eighths(15), points(4))), 0)
    );
    assert_eq!(
        side(r#"w:sz="2pt" w:space="wide""#),
        (Some((Length::ZERO, Length::ZERO)), 2)
    );
    assert_eq!(side(""), (Some((Length::ZERO, Length::ZERO)), 0));
}

#[test]
fn reads_each_value_of_half_points_as_word_does() {
    let doc = parse(
        r#"<w:sz w:val="thin"/><w:szCs w:val="21pt"/><w:kern w:val="40.8"/><w:spacing w:val="1pt"/>"#,
    );
    let mut reader = PartReader::new(&doc);
    let props = RunProps::read(&mut reader, doc.root().unwrap());
    assert_eq!(
        (props.size, props.size_cs, props.kern),
        (Some(0), Some(42), Some(40))
    );
    assert_eq!(props.spacing, Length::from_points(1));
    assert_eq!(reader.invalid_values().len(), 1);
}

#[test]
fn draws_a_border_style_of_other_lines_as_one_line_and_text_as_no_line() {
    let side = |style: &str| {
        let doc = parse(&format!(
            r#"<w:pBdr><w:top w:val="{style}" w:sz="8"/></w:pBdr>"#
        ));
        let mut reader = PartReader::new(&doc);
        let props = ParaProps::read(&mut reader, doc.root().unwrap());
        let lines = props
            .borders
            .and_then(|b| b.top)
            .map(|top| top.lines().len());
        (
            lines,
            reader.unsupported_values().len(),
            reader.invalid_values().len(),
        )
    };
    assert_eq!(side("dotted"), (Some(1), 1, 0));
    assert_eq!(side("twistedLines1"), (Some(1), 1, 0));
    assert_eq!(side("double"), (Some(2), 0, 0));
    assert_eq!(side("Single"), (None, 0, 1));
    assert_eq!(side("solid"), (None, 0, 1));
}

#[test]
fn reads_the_lines_of_compound_borders() {
    let eighth = Length::from_eighth_points(1).unwrap().units();
    let in_eighths = |lines: Vec<(Length, Length)>| -> Vec<(i64, i64)> {
        lines
            .iter()
            .map(|(o, t)| (o.units() / eighth, t.units() / eighth))
            .collect()
    };
    let top = |style: &str, sz: i64| {
        let doc = parse(&format!(
            r#"<w:pBdr><w:top w:val="{style}" w:sz="{sz}"/></w:pBdr>"#
        ));
        let props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
        props.borders.unwrap().top.unwrap()
    };
    let lines = |style: &str, sz: i64| {
        let border = top(style, sz);
        (border.width.units() / eighth, in_eighths(border.lines()))
    };
    // From the top, the lines are in the reverse order of the name.
    let cases = [
        (("thinThickSmallGap", 24), (36, vec![(0, 24), (30, 6)])),
        (("thickThinSmallGap", 12), (24, vec![(0, 6), (12, 12)])),
        (
            ("thinThickThinMediumGap", 24),
            (72, vec![(0, 12), (24, 24), (60, 12)]),
        ),
        (("thinThickMediumGap", 8), (16, vec![(0, 8), (12, 4)])),
        (("triple", 4), (20, vec![(0, 4), (8, 4), (16, 4)])),
        (("double", 6), (18, vec![(0, 6), (12, 6)])),
        (("thinThickLargeGap", 24), (24, vec![(0, 24)])),
    ];
    for ((style, sz), expected) in cases {
        assert_eq!(lines(style, sz), expected, "{style} {sz}");
    }
    let from_end = in_eighths(top("thinThickSmallGap", 24).lines_from_end());
    assert_eq!(from_end, vec![(12, 24), (0, 6)]);
}

#[test]
fn reads_the_lines_of_large_gap_borders_on_a_target_that_draws_them() {
    use crate::quirks::LargeGapBorders;
    use crate::reader::settings::BorderStyles;
    let eighth = Length::from_eighth_points(1).unwrap().units();
    let read = |style: &str, sz: i64, large_gaps: LargeGapBorders| {
        let doc = parse(&format!(
            r#"<w:pBdr><w:top w:val="{style}" w:sz="{sz}"/></w:pBdr>"#
        ));
        let mut reader =
            PartReader::new(&doc).with_border_styles(BorderStyles::with_large_gaps(large_gaps));
        let props = ParaProps::read(&mut reader, doc.root().unwrap());
        let border = props.borders.unwrap().top.unwrap();
        let lines: Vec<(i64, i64)> = border
            .lines()
            .iter()
            .map(|(o, t)| (o.units() / eighth, t.units() / eighth))
            .collect();
        (
            border.width.units() / eighth,
            lines,
            reader.unsupported_values().len(),
        )
    };
    // From the top, a 1.5 pt and a 0.75 pt line in the reverse order of the name, with gaps of
    // the side's width, without a warning.
    let cases = [
        (("thinThickLargeGap", 4), (22, vec![(0, 12), (16, 6)])),
        (("thickThinLargeGap", 36), (54, vec![(0, 6), (42, 12)])),
        (
            ("thinThickThinLargeGap", 2),
            (28, vec![(0, 6), (8, 12), (22, 6)]),
        ),
    ];
    for ((style, sz), (width, lines)) in cases {
        assert_eq!(
            read(style, sz, LargeGapBorders::Parts),
            (width, lines, 0),
            "{style} {sz}"
        );
    }
    // A target that draws them as one line of the width warns that it does.
    assert_eq!(
        read("thinThickLargeGap", 24, LargeGapBorders::OneLine),
        (24, vec![(0, 24)], 1)
    );
}

#[test]
fn reads_and_merges_tab_stops() {
    let doc = parse(
        r#"<w:tabs><w:tab w:val="right" w:leader="dot" w:pos="4306"/><w:tab w:val="left" w:pos="720"/><w:tab w:val="center" w:leader="hyphen" w:pos="1000"/><w:tab w:val="decimal" w:leader="underscore" w:pos="2000"/></w:tabs>"#,
    );
    let mut base = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    let stops: Vec<TabStop> = base.tab_stops().collect();
    let kinds: Vec<TabKind> = stops.iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TabKind::Left,
            TabKind::Center,
            TabKind::Decimal,
            TabKind::Right
        ]
    );
    assert_eq!(stops[3].leader, Some('.'));
    assert_eq!(stops[1].leader, Some('-'));
    let doc = parse(
        r#"<w:tabs><w:tab w:val="clear" w:pos="720"/><w:tab w:val="left" w:leader="middleDot" w:pos="3000"/></w:tabs>"#,
    );
    let level = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    // A tab clear is no stop of its own level.
    assert_eq!(level.tab_stops().count(), 1);
    base.apply(&level);
    let stops: Vec<TabStop> = base.tab_stops().collect();
    let positions: Vec<i64> = stops
        .iter()
        .map(|t| t.position.units() / Length::UNITS_PER_TWIP)
        .collect();
    assert_eq!(positions, vec![1000, 2000, 3000, 4306]);
    assert_eq!(base.tabs.len(), 4);
    assert_eq!(stops[2].leader, Some('\u{b7}'));
}

#[test]
fn reads_a_tab_stop_without_a_kind_or_with_text_as_a_left_tab() {
    let doc = parse(
        r#"<w:tabs><w:tab w:pos="720"/><w:tab w:val="far" w:pos="1440"/><w:tab w:val="num" w:pos="2160"/><w:tab w:val="end" w:pos="2880"/></w:tabs>"#,
    );
    let mut reader = PartReader::new(&doc);
    let props = ParaProps::read(&mut reader, doc.root().unwrap());
    let kinds: Vec<TabKind> = props.tab_stops().map(|t| t.kind).collect();
    let left = TabKind::Left;
    assert_eq!(kinds, [left, left, left, TabKind::Right]);
    assert_eq!(reader.invalid_values().len(), 1);
    assert_eq!(reader.unsupported_values().len(), 0);
}

#[test]
fn makes_no_stop_and_no_clear_of_a_bar_tab_and_warns_that_its_line_is_not_drawn() {
    let doc = parse(
        r#"<w:tabs><w:tab w:val="bar" w:pos="1134"/><w:tab w:val="left" w:pos="2835"/></w:tabs>"#,
    );
    let mut reader = PartReader::new(&doc);
    let mut props = ParaProps::read(&mut reader, doc.root().unwrap());
    let twips = |props: &ParaProps| -> Vec<i64> {
        props
            .tab_stops()
            .map(|t| t.position.units() / Length::UNITS_PER_TWIP)
            .collect()
    };
    assert_eq!(twips(&props), [2835]);
    assert_eq!(reader.unsupported_values().len(), 1);
    // A bar at the place of an inherited stop leaves that stop.
    let doc = parse(r#"<w:tabs><w:tab w:val="bar" w:pos="2835"/></w:tabs>"#);
    props.apply(&ParaProps::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
    ));
    assert_eq!(twips(&props), [2835]);
}

#[test]
fn detects_a_sole_decimal_tab_mark_counting_bars_and_ignoring_clears() {
    let read = |xml: &str| {
        let doc = parse(xml);
        ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
    };
    assert!(
        read(r#"<w:tabs><w:tab w:val="decimal" w:pos="1440"/></w:tabs>"#).has_sole_decimal_tab()
    );
    assert!(
        read(r#"<w:tabs><w:tab w:val="clear" w:pos="4320"/><w:tab w:val="decimal" w:pos="1440"/></w:tabs>"#)
            .has_sole_decimal_tab()
    );
    assert!(!read(r#"<w:tabs><w:tab w:val="left" w:pos="1440"/></w:tabs>"#).has_sole_decimal_tab());
    assert!(
        !read(r#"<w:tabs><w:tab w:val="bar" w:pos="720"/><w:tab w:val="decimal" w:pos="1440"/></w:tabs>"#)
            .has_sole_decimal_tab()
    );
    assert!(
        !read(r#"<w:tabs><w:tab w:val="decimal" w:pos="1080"/><w:tab w:val="decimal" w:pos="2160"/></w:tabs>"#)
            .has_sole_decimal_tab()
    );
    // Clearing inherited stops so only one decimal stop remains enables the sole-decimal check.
    let mut inherited = read(
        r#"<w:tabs><w:tab w:val="center" w:pos="4320"/><w:tab w:val="right" w:pos="8640"/></w:tabs>"#,
    );
    inherited.apply(&read(
        r#"<w:tabs><w:tab w:val="clear" w:pos="4320"/><w:tab w:val="clear" w:pos="8640"/><w:tab w:val="decimal" w:pos="720"/></w:tabs>"#,
    ));
    assert!(inherited.has_sole_decimal_tab());
}

#[test]
fn automatic_spacing_is_fourteen_points() {
    let doc = parse(
        r#"<w:spacing w:before="100" w:beforeAutospacing="1" w:after="100" w:afterAutospacing="0"/>"#,
    );
    let props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(Some(props.space_before()), Length::from_twips(280));
    assert_eq!(Some(props.space_after()), Length::from_twips(100));
    assert_eq!(ParaProps::default().space_before(), Length::ZERO);
}

#[test]
fn fixed_automatic_spacing_is_five_points_on_both_sides() {
    let doc = parse(
        r#"<w:spacing w:before="100" w:beforeAutospacing="1" w:after="100" w:afterAutospacing="1"/>"#,
    );
    let mut props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    props.html_auto_spacing = Some(HtmlAutoSpacing::Fixed);
    assert_eq!(Some(props.space_before()), Length::from_twips(100));
    assert_eq!(Some(props.space_after()), Length::from_twips(100));
    // A paragraph without automatic spacing keeps its own values.
    let doc = parse(r#"<w:spacing w:before="60" w:after="80"/>"#);
    let mut own = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    own.html_auto_spacing = Some(HtmlAutoSpacing::Fixed);
    assert_eq!(Some(own.space_before()), Length::from_twips(60));
    assert_eq!(Some(own.space_after()), Length::from_twips(80));
    // The reading survives the cascade, as the layout sets it on the resolved properties.
    let mut cascade = ParaProps::default();
    cascade.apply(&props);
    assert_eq!(cascade.html_auto_spacing, Some(HtmlAutoSpacing::Fixed));
}

#[test]
fn the_fixed_reading_adds_two_spaces_and_keeps_every_automatic_space() {
    let pt = |n: i64| Length::from_units(n * 25_400);
    assert_eq!(HtmlAutoSpacing::Fixed.space_between(pt(5), pt(12)), pt(17));
    assert_eq!(HtmlAutoSpacing::Html.space_between(pt(5), pt(12)), pt(12));
    assert!(!HtmlAutoSpacing::Fixed.drops_automatic_spacing());
    assert!(HtmlAutoSpacing::Html.drops_automatic_spacing());
}

#[test]
fn reads_exact_and_at_least_spacing() {
    let doc = parse(r#"<w:spacing w:line="300" w:lineRule="exact"/>"#);
    let exact = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(exact.line, Length::from_twips(300).map(LineSpacing::Exact));
    let doc = parse(
        r#"<w:spacing w:line="300" w:lineRule="atLeast"/><w:ind w:start="10" w:end="20" w:firstLine="30"/>"#,
    );
    let at_least = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(
        at_least.line,
        Length::from_twips(300).map(LineSpacing::AtLeast)
    );
    assert_eq!(at_least.indent_left, Length::from_twips(10));
    assert_eq!(at_least.indent_right, Length::from_twips(20));
    assert_eq!(at_least.indent_first, Length::from_twips(30));
}

#[test]
fn reads_a_multiple_of_automatic_spacing_beyond_the_limit_as_the_limit() {
    use crate::params::MAX_LINE_MULTIPLE;
    use crate::warnings::Limit;
    let read = |line: &str| {
        let doc = parse(&format!(
            r#"<w:spacing w:line="{line}" w:lineRule="auto"/>"#
        ));
        let mut reader = PartReader::new(&doc);
        let props = ParaProps::read(&mut reader, doc.root().unwrap());
        (props.line, reader.limits_reached())
    };
    let limit = |n| (Some(LineSpacing::Auto(n)), vec![(Limit::LineMultiple, 1)]);
    assert_eq!(read("9223372036854775807"), limit(MAX_LINE_MULTIPLE));
    assert_eq!(read("-9223372036854775808"), limit(-MAX_LINE_MULTIPLE));
    // The limit itself, and a negative multiple within it, read as they are.
    let within = |n| (Some(LineSpacing::Auto(n)), vec![]);
    assert_eq!(
        read(&MAX_LINE_MULTIPLE.to_string()),
        within(MAX_LINE_MULTIPLE)
    );
    assert_eq!(read("-240"), within(-240));
}

#[test]
fn reads_spacing_and_indents_written_with_decimals() {
    let doc = parse(r#"<w:spacing w:line="331.2" w:before="240.0"/><w:ind w:left="720.6"/>"#);
    let props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(props.line, Some(LineSpacing::Auto(331)));
    assert_eq!(Some(props.space_before()), Length::from_twips(240));
    assert_eq!(props.indent_left, Length::from_twips(720));
}

#[test]
fn reads_line_spacing_written_as_a_universal_measure() {
    // A Strict document writes 259 twips as 12.95 pt: 259 parts of 240 of a line.
    let doc = parse(r#"<w:spacing w:after="8pt" w:line="12.95pt" w:lineRule="auto"/>"#);
    let props = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(props.line, Some(LineSpacing::Auto(259)));
    assert_eq!(Some(props.space_after()), Length::from_twips(160));
    let doc = parse(r#"<w:spacing w:line="14pt" w:lineRule="exact"/>"#);
    let exact = ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap());
    assert_eq!(exact.line, Length::from_twips(280).map(LineSpacing::Exact));
}

#[test]
fn resolves_before_lines_and_after_lines_through_cascade() {
    let read = |xml: &str| {
        let doc = parse(xml);
        ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
    };
    let pitch = Length::from_twips(360).unwrap();
    let style = read(r#"<w:spacing w:beforeLines="100" w:afterLines="50"/>"#);

    // Style `beforeLines` overrides direct `before` twips; direct `beforeLines="0"` clears it.
    let mut keep_style = style.clone();
    keep_style.apply(&read(r#"<w:spacing w:before="480"/>"#));
    keep_style.resolve_line_spacing(pitch);

    let mut clear_zero = style.clone();
    clear_zero.apply(&read(r#"<w:spacing w:before="480" w:beforeLines="0"/>"#));
    clear_zero.resolve_line_spacing(pitch);

    // Autospacing takes precedence over `beforeLines`.
    let mut auto = read(r#"<w:spacing w:beforeAutospacing="1" w:beforeLines="100"/>"#);
    auto.resolve_line_spacing(pitch);

    // Fractional hundredths truncate toward zero to whole twips (`35 * 313 / 100 = 109`).
    let mut trunc = read(r#"<w:spacing w:beforeLines="35"/>"#);
    trunc.resolve_line_spacing(Length::from_twips(313).unwrap());

    assert_eq!(
        (
            keep_style.space_before(),
            keep_style.space_after(),
            clear_zero.space_before(),
            auto.space_before(),
            trunc.space_before(),
        ),
        (
            Length::from_twips(360).unwrap(),
            Length::from_twips(180).unwrap(),
            Length::from_twips(480).unwrap(),
            Length::from_twips(280).unwrap(),
            Length::from_twips(109).unwrap(),
        )
    );
}

#[test]
fn resolves_char_indents_through_cascade_and_hanging_rules() {
    let read = |xml: &str| {
        let doc = parse(xml);
        ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
    };
    let normal_unit = Length::from_twips(210).unwrap(); // 10.5 pt
    let run_unit = Length::from_twips(400).unwrap(); // 20 pt

    // Style `*Chars` overrides direct twips; direct `*Chars="0"` clears it so twips apply.
    let style = read(r#"<w:ind w:leftChars="200" w:rightChars="100" w:firstLineChars="200"/>"#);
    let mut keep_style = style.clone();
    keep_style.apply(&read(
        r#"<w:ind w:left="500" w:right="500" w:firstLine="500"/>"#,
    ));
    keep_style.resolve_char_indents(normal_unit, run_unit);
    assert_eq!(
        (
            keep_style.indent_left,
            keep_style.indent_right,
            keep_style.indent_first,
        ),
        (
            Length::from_twips(420),
            Length::from_twips(210),
            Length::from_twips(800),
        )
    );

    let mut clear_zero = style.clone();
    clear_zero.apply(&read(
        r#"<w:ind w:left="500" w:leftChars="0" w:right="300" w:rightChars="0" w:firstLine="250" w:firstLineChars="0"/>"#,
    ));
    clear_zero.resolve_char_indents(normal_unit, run_unit);
    assert_eq!(
        (
            clear_zero.indent_left,
            clear_zero.indent_right,
            clear_zero.indent_first,
        ),
        (
            Length::from_twips(500),
            Length::from_twips(300),
            Length::from_twips(250),
        )
    );

    // `hangingChars` puts line 1 at `leftChars` (0 when absent, ignoring `w:left` twips) and
    // continuation lines at `leftChars + hangingChars`.
    let mut hang_only = read(r#"<w:ind w:left="1440" w:hangingChars="200"/>"#);
    hang_only.resolve_char_indents(normal_unit, run_unit);
    assert_eq!(
        (hang_only.indent_left, hang_only.indent_first),
        (Length::from_twips(800), Length::from_twips(-800))
    );

    let mut hang_with_left_chars =
        read(r#"<w:ind w:left="1440" w:leftChars="200" w:hangingChars="200"/>"#);
    hang_with_left_chars.resolve_char_indents(normal_unit, run_unit);
    assert_eq!(
        (
            hang_with_left_chars.indent_left,
            hang_with_left_chars.indent_first,
        ),
        (Length::from_twips(1220), Length::from_twips(-800))
    );

    // Non-zero `leftChars` with twip `w:hanging` also puts line 1 at `leftChars` and line 2+ at
    // `leftChars + hanging`.
    let mut left_chars_twip_hang =
        read(r#"<w:ind w:leftChars="-225" w:left="1161" w:hanging="1701"/>"#);
    left_chars_twip_hang.resolve_char_indents(Length::from_twips(240).unwrap(), run_unit);
    assert_eq!(
        (
            left_chars_twip_hang.indent_left,
            left_chars_twip_hang.indent_first,
        ),
        (Length::from_twips(1161), Length::from_twips(-1701))
    );
}

#[test]
fn resolves_char_indents_aliases_signed_values_and_fixed_point_rounding() {
    let read = |xml: &str| {
        let doc = parse(xml);
        ParaProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
    };
    let normal_unit = Length::from_twips(210).unwrap();
    let run_unit = Length::from_twips(400).unwrap();

    // `startChars`/`endChars` aliases and signed values (with `startChars`/`endChars` overriding
    // `leftChars`/`rightChars` when both appear), plus `numId="0"` resetting left/first.
    let mut aliases = read(
        r#"<w:ind w:leftChars="100" w:startChars="-100" w:rightChars="50" w:endChars="200"/>"#,
    );
    aliases.resolve_char_indents(normal_unit, run_unit);
    assert_eq!(
        (aliases.indent_left, aliases.indent_right),
        (Length::from_twips(-210), Length::from_twips(420))
    );

    let mut cleared_list =
        read(r#"<w:ind w:leftChars="200" w:rightChars="100" w:firstLineChars="200"/>"#);
    cleared_list.apply(&read(r#"<w:numPr><w:numId w:val="0"/></w:numPr>"#));
    cleared_list.resolve_char_indents(normal_unit, run_unit);
    assert_eq!(
        (
            cleared_list.indent_left,
            cleared_list.indent_right,
            cleared_list.indent_first,
        ),
        (None, Length::from_twips(210), None)
    );

    // Negative `firstLineChars` acts as `hangingChars` (line 1 at `leftChars` or 0), and negative
    // `hangingChars` acts as `firstLineChars`.
    let mut neg_first = read(r#"<w:ind w:left="1440" w:firstLineChars="-200"/>"#);
    neg_first.resolve_char_indents(normal_unit, run_unit);
    assert_eq!(
        (neg_first.indent_left, neg_first.indent_first),
        (Length::from_twips(800), Length::from_twips(-800))
    );

    let mut neg_hang = read(r#"<w:ind w:left="1440" w:hangingChars="-200"/>"#);
    neg_hang.resolve_char_indents(normal_unit, run_unit);
    assert_eq!(
        (neg_hang.indent_left, neg_hang.indent_first),
        (Length::from_twips(1440), Length::from_twips(800))
    );

    // Truncated 1/4096 fixed-point rounding matches Word at 10.5 pt (210 twips).
    for (chars, expected_twips) in [
        (115, 241),
        (125, 263),
        (155, 325),
        (165, 346),
        (195, 409),
        (205, 430),
        (315, 661),
        (405, 850),
    ] {
        let mut p = read(&format!(r#"<w:ind w:leftChars="{chars}"/>"#));
        p.resolve_char_indents(normal_unit, normal_unit);
        assert_eq!(
            p.indent_left,
            Length::from_twips(expected_twips),
            "leftChars={chars}"
        );
    }
}

#[test]
fn later_layers_win() {
    let mut base = ParaProps {
        alignment: Some(Alignment::Start),
        before: Length::from_twips(100),
        ..ParaProps::default()
    };
    let over = ParaProps {
        alignment: Some(Alignment::Center),
        ..ParaProps::default()
    };
    base.apply(&over);
    assert_eq!(base.alignment, Some(Alignment::Center));
    assert_eq!(base.before, Length::from_twips(100));
}

#[test]
fn parses_colors() {
    assert_eq!(parse_color("auto"), Color::Auto);
    assert_eq!(parse_color("12"), Color::Auto);
    assert_eq!(parse_color("GGGGGG"), Color::Auto);
    assert_eq!(parse_color("00FF10"), Color::Rgb([0, 255, 16]));
}

#[test]
fn reads_six_hexadecimal_digits_and_refuses_a_sign() {
    // `ST_HexColorRGB` is `xsd:hexBinary` of 3 bytes: six digits of either case, no sign.
    assert_eq!(parse_color("ff0080"), Color::Rgb([255, 0, 128]));
    assert_eq!(parse_color("+F+F+F"), Color::Auto);
    assert_eq!(parse_color("+FFFFF"), Color::Auto);
}

#[test]
fn puts_a_bidi_language_into_its_class_for_the_order_of_numbers() {
    use super::BidiLanguageClass as Class;
    for tag in ["ar-SA", "ar-EG", "ar-DZ", "ar", "AR-sa"] {
        assert_eq!(Class::of(tag), Class::Arabic, "{tag}");
    }
    for tag in [
        "ar-MA",
        "fa-IR",
        "prs-AF",
        "ur-PK",
        "sd-Arab-PK",
        "syr-SY",
        "dv-MV",
    ] {
        assert_eq!(Class::of(tag), Class::OtherRightToLeft, "{tag}");
    }
    for tag in ["he-IL", "yi-001", "en-US", "ja-JP"] {
        assert_eq!(Class::of(tag), Class::Unicode, "{tag}");
    }
}

#[test]
fn gives_each_class_of_bidi_languages_its_rules() {
    use super::BidiLanguageClass as Class;
    assert!(Class::default().starts_with_arabic_number());
    assert!(Class::OtherRightToLeft.has_neutral_slash());
    assert!(!Class::OtherRightToLeft.starts_with_arabic_number());
    assert!(!Class::Unicode.has_neutral_slash());
}

#[test]
fn joins_the_text_of_runs_whose_bidi_languages_have_different_classes() {
    use super::BidiLanguageClass as Class;
    let plain = RunProps {
        rtl: Some(true),
        ..RunProps::default()
    };
    let persian = RunProps {
        bidi_class: Some(Class::OtherRightToLeft),
        ..plain.clone()
    };
    assert!(plain.joins(&persian) && persian.joins(&plain));
    assert!(plain.joins(&plain.clone()));
    // Another property keeps the runs apart.
    let bold = RunProps {
        bold: Some(true),
        ..persian.clone()
    };
    assert!(!plain.joins(&bold) && !persian.joins(&bold));
}

#[test]
fn joins_the_text_of_runs_that_differ_only_in_what_it_does_not_draw() {
    // A run with an undrawn emphasis mark and one without draw the same glyphs: their texts
    // join, whatever the class of their bidi languages.
    let read = |xml: &str| {
        let doc = parse(xml);
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
    };
    let plain = read("<w:b/>");
    let marked = read(r#"<w:b/><w:em w:val="dot"/>"#);
    let persian = RunProps {
        bidi_class: Some(super::BidiLanguageClass::OtherRightToLeft),
        ..marked.clone()
    };
    assert_ne!(plain, marked);
    assert!(plain.joins(&marked) && marked.joins(&plain));
    assert!(plain.joins(&persian) && persian.joins(&plain));
    assert!(!read(r#"<w:em w:val="dot"/>"#).joins(&marked));
    // Legacy text effects that are drawn do not join with plain runs.
    for effect in ["<w:outline/>", "<w:shadow/>", "<w:emboss/>", "<w:imprint/>"] {
        let with_effect = read(&format!("<w:b/>{effect}"));
        assert!(!plain.joins(&with_effect));
    }
}

#[test]
fn joins_the_text_of_a_run_with_the_complex_script_hint_and_a_run_without_a_hint() {
    let read = |xml: &str| {
        let doc = parse(xml);
        RunProps::read(&mut PartReader::new(&doc), doc.root().unwrap())
    };
    let plain = read("<w:rtl/>");
    let complex = read(r#"<w:rFonts w:hint="cs"/><w:rtl/>"#);
    let east_asian = read(r#"<w:rFonts w:hint="eastAsia"/><w:rtl/>"#);
    assert_ne!(plain, complex);
    assert!(plain.joins(&complex) && complex.joins(&plain));
    assert!(!plain.joins(&east_asian) && !complex.joins(&east_asian));
}

#[test]
fn reads_a_frame_s_auto_height_as_its_content_s() {
    use super::FramePr;
    let height = |rule: &str| {
        let doc = parse(&format!(r#"<w:framePr w:h="720" {rule}/>"#));
        let node = doc.child_elements(doc.root().unwrap()).next().unwrap();
        FramePr::read(&mut PartReader::new(&doc), node).height
    };
    let h = Length::from_twips(720).unwrap();
    let read = [
        r#"w:hRule="exact""#,
        r#"w:hRule="atLeast""#,
        "",
        r#"w:hRule="auto""#,
        r#"w:hRule="Auto""#,
    ]
    .map(height);
    assert_eq!(
        read,
        [
            Some((h, true)),
            Some((h, false)),
            Some((h, false)),
            None,
            Some((h, false))
        ]
    );
}

#[test]
fn makes_a_frame_by_the_values_of_its_place_and_wrap_and_none_by_text() {
    use super::{FrameMark, FramePr};
    let frame = |attributes: &str| {
        let doc = parse(&format!("<w:framePr {attributes}/>"));
        let root = doc.root().unwrap();
        let node = doc.child_elements(root).next().unwrap();
        FramePr::read(&mut PartReader::new(&doc), node)
    };
    let mark = |attributes: &str| frame(attributes).mark;
    let made = [
        r#"w:wrap="none""#,
        r#"w:hAnchor="page""#,
        r#"w:vAnchor="text""#,
        r#"w:xAlign="inside""#,
        r#"w:yAlign="top""#,
    ]
    .map(mark);
    assert_eq!(made, [FrameMark::Frame; 5]);
    let plain = [
        r#"w:wrap="auto""#,
        r#"w:vAnchor="page""#,
        r#"w:xAlign="left""#,
        r#"w:wrap="far""#,
        r#"w:vAnchor="Text""#,
        r#"w:xAlign="""#,
    ]
    .map(mark);
    assert_eq!(plain, [FrameMark::Plain; 6]);
    let named = [r#"w:vAnchor="page""#, r#"w:vAnchor="Page""#].map(|a| frame(a).v_anchor_named);
    assert_eq!(named, [true, false]);
}

#[test]
fn takes_each_frame_attribute_that_the_paragraph_does_not_set_from_its_style() {
    use super::place::{Align, Anchor};
    use super::{FrameMark, FramePr, FrameWrap};
    let frame = |attributes: &str| {
        let doc = parse(&format!("<w:framePr {attributes}/>"));
        let node = doc.child_elements(doc.root().unwrap()).next().unwrap();
        FramePr::read(&mut PartReader::new(&doc), node)
    };
    let over = |style: &str, own: &str| {
        let mut merged = Some(Box::new(frame(style)));
        FramePr::overlay(&mut merged, Some(&frame(own)));
        *merged.unwrap()
    };
    let centered = r#"w:w="4320" w:vSpace="187" w:wrap="notBeside" w:vAnchor="text" w:hAnchor="page" w:xAlign="center" w:y="1""#;
    let twips = |t| Length::from_twips(t).unwrap();
    // A paragraph that sets only the wrap keeps the style's width, anchors and alignment.
    let wrapped = over(centered, r#"w:wrap="around""#);
    assert_eq!(wrapped.width, Some(twips(4320)));
    assert_eq!(
        (wrapped.h_anchor, wrapped.x_align),
        (Anchor::Page, Some(Align::Center))
    );
    assert_eq!(
        (wrapped.wrap, wrapped.spacing.1),
        (FrameWrap::Around, twips(187))
    );
    // Values that make no frame by themselves still leave a frame with the style's width,
    // while `w:yAlign` clears the style's inherited `w:y`.
    let flowing =
        r#"w:wrap="auto" w:hAnchor="text" w:vAnchor="margin" w:xAlign="left" w:yAlign="inline""#;
    let kept = over(centered, flowing);
    assert_eq!(
        (kept.mark, kept.width, kept.y),
        (FrameMark::Frame, Some(twips(4320)), None)
    );
    assert_eq!(over(centered, "").mark, FrameMark::Frame);
    // Without a frame under it, such a `w:framePr` makes none.
    let mut alone = None;
    FramePr::overlay(&mut alone, Some(&frame(flowing)));
    assert_eq!(alone.unwrap().mark, FrameMark::Plain);
}

#[test]
fn keeps_a_frame_in_place_by_its_left_alignment_over_the_style_s_x() {
    use super::FramePr;
    let frame = |attributes: &str| {
        let doc = parse(&format!("<w:framePr {attributes}/>"));
        let node = doc.child_elements(doc.root().unwrap()).next().unwrap();
        FramePr::read(&mut PartReader::new(&doc), node)
    };
    let over = |style: &str, own: &str| {
        let mut merged = Some(Box::new(frame(style)));
        FramePr::overlay(&mut merged, Some(&frame(own)));
        merged.unwrap().in_place()
    };
    let placed = r#"w:x="9016" w:y="3176" w:hAnchor="page" w:vAnchor="page" w:wrap="around""#;
    let flowing = r#"w:w="0" w:wrap="auto" w:hAnchor="text" w:vAnchor="margin" w:xAlign="left" w:yAlign="inline""#;
    assert!(over(placed, flowing));
    assert!(!over(placed, r#"w:yAlign="inline" w:hAnchor="text""#));
    assert!(!over(
        placed,
        r#"w:yAlign="inline" w:hAnchor="text" w:xAlign="center""#
    ));
}

#[test]
fn merges_adjacent_frames_by_effective_resolved_properties() {
    use super::{Anchor, FramePr};
    let frame = |attributes: &str| {
        let doc = parse(&format!("<w:framePr {attributes}/>"));
        let node = doc.child_elements(doc.root().unwrap()).next().unwrap();
        FramePr::read(&mut PartReader::new(&doc), node)
    };
    let over = |style: &str, own: &str| {
        let mut merged = Some(Box::new(frame(style)));
        FramePr::overlay(&mut merged, Some(&frame(own)));
        *merged.unwrap()
    };
    let base = frame(r#"w:w="2659" w:wrap="around" w:hAnchor="page" w:x="8971" w:yAlign="bottom""#);
    // Direct yAlign clears style-inherited y, and explicit defaults (hSpace=0, vAnchor=margin)
    // match omitted defaults when comparing adjacent frames.
    let style = r#"w:w="2279" w:hSpace="181" w:wrap="around" w:vAnchor="page" w:hAnchor="page" w:x="9016" w:y="3176""#;
    let own = r#"w:w="2659" w:hSpace="0" w:wrap="around" w:vAnchor="margin" w:x="8971" w:yAlign="bottom""#;
    let resolved = over(style, own);
    assert_eq!(resolved.y, None);
    assert!(base.same_frame(&resolved, Anchor::Margin, Anchor::Margin));
    assert!(base.same_frame(
        &frame(
            r#"w:w="2659" w:hSpace="0" w:wrap="around" w:hAnchor="page" w:x="8971" w:yAlign="bottom""#
        ),
        Anchor::Margin,
        Anchor::Margin,
    ));
    // Direct y alongside yAlign stays distinct from yAlign alone.
    let direct_y = frame(
        r#"w:w="2659" w:wrap="around" w:hAnchor="page" w:x="8971" w:y="3176" w:yAlign="bottom""#,
    );
    assert!(!base.same_frame(&direct_y, Anchor::Margin, Anchor::Margin));
    // Omitted wrap matches wrap="auto", while wrap="around" stays distinct from wrap="auto".
    let auto_wrap =
        frame(r#"w:w="2659" w:wrap="auto" w:hAnchor="page" w:x="8971" w:yAlign="bottom""#);
    let no_wrap = frame(r#"w:w="2659" w:hAnchor="page" w:x="8971" w:yAlign="bottom""#);
    assert!(auto_wrap.same_frame(&no_wrap, Anchor::Margin, Anchor::Margin));
    assert!(!base.same_frame(&auto_wrap, Anchor::Margin, Anchor::Margin));
    // Different resolved vertical anchors stay distinct.
    assert!(!base.same_frame(&base, Anchor::Margin, Anchor::Page));
}

#[test]
fn reads_the_anchors_and_the_alignments_of_a_frame() {
    use super::{ANCHOR, Align, Anchor, X_ALIGN, XAlign, Y_ALIGN, YAlign};
    let doc = Document::parse(
        format!(
            r#"<w:framePr xmlns:w="{W}" w:a="page" w:b="margin" w:c="text" w:d="Page" w:x="inside" w:y="inline" w:z="outside"/>"#
        )
        .as_bytes(),
        &Limits::default(),
    )
    .unwrap();
    let mut reader = PartReader::new(&doc);
    let node = doc.root().unwrap();
    let anchors = ["a", "b", "c", "d", "e"].map(|name| reader.enumeration(node, name, ANCHOR));
    let anchor = |anchor| Some(anchor);
    assert_eq!(
        anchors,
        [
            anchor(Anchor::Page),
            anchor(Anchor::Margin),
            anchor(Anchor::Text),
            None,
            None
        ]
    );
    let inside = reader.enumeration(node, "x", X_ALIGN);
    assert_eq!(inside, Some(XAlign::Inside));
    assert_eq!(inside.map(XAlign::align), Some(Align::Inside));
    assert_eq!(reader.enumeration(node, "y", Y_ALIGN), Some(YAlign::Inline));
    assert_eq!(
        reader.enumeration(node, "z", Y_ALIGN),
        Some(YAlign::Align(Align::End))
    );
    let unsupported: Vec<&str> = reader
        .unsupported_values()
        .iter()
        .map(|(_, _, value, _)| *value)
        .collect();
    assert_eq!(unsupported, ["outside"]);
    assert_eq!(reader.invalid_values().len(), 1);
}

#[test]
fn each_enumeration_table_holds_each_name_of_its_type() {
    // The names of each simple type in ISO/IEC 29500-4:2016 (Transitional), wml.xsd.
    // ST_Jc
    assert_names(
        super::paragraph::JC,
        concat!(
            "start center end both mediumKashida distribute numTab highKashida lowKashida ",
            "thaiDistribute left right",
        ),
    );
    // ST_Border: the 27 line styles and the 164 art borders
    let names = super::border::BORDER_LINE.names();
    let lines = concat!(
        "nil none single thick double dotted dashed dotDash dotDotDash triple ",
        "thinThickSmallGap thickThinSmallGap thinThickThinSmallGap thinThickMediumGap ",
        "thickThinMediumGap thinThickThinMediumGap thinThickLargeGap thickThinLargeGap ",
        "thinThickThinLargeGap wave doubleWave dashSmallGap dashDotStroked threeDEmboss ",
        "threeDEngrave outset inset",
    );
    let distinct: std::collections::HashSet<&str> = names.iter().map(|(name, _)| *name).collect();
    assert_eq!((names.len(), distinct.len()), (191, 191));
    assert!(lines.split_whitespace().all(|line| distinct.contains(line)));
    // ST_Hint
    assert_names(super::run::HINT, "default eastAsia cs");
    // ST_Theme
    assert_names(
        &super::run::THEME_FONT,
        concat!(
            "majorEastAsia majorBidi majorAscii majorHAnsi minorEastAsia minorBidi minorAscii ",
            "minorHAnsi",
        ),
    );
    // ST_Underline
    assert_names(
        super::UNDERLINE,
        concat!(
            "single words double thick dotted dottedHeavy dash dashedHeavy dashLong ",
            "dashLongHeavy dotDash dashDotHeavy dotDotDash dashDotDotHeavy wave wavyHeavy ",
            "wavyDouble none",
        ),
    );
    // ST_VerticalAlignRun
    assert_names(super::run::RUN_V_ALIGN, "baseline superscript subscript");
    // ST_HighlightColor
    assert_names(
        super::color::HIGHLIGHT,
        concat!(
            "black blue cyan green magenta red yellow white darkBlue darkCyan darkGreen ",
            "darkMagenta darkRed darkYellow darkGray lightGray none",
        ),
    );
    // ST_TabJc
    assert_names(
        super::paragraph::TAB_KIND,
        "clear start center end decimal bar num left right",
    );
    // ST_TabTlc
    assert_names(
        super::paragraph::TAB_LEADER,
        "none dot hyphen underscore heavy middleDot",
    );
    // ST_LineSpacingRule
    assert_names(super::paragraph::LINE_RULE, "auto exact atLeast");
    // ST_TextAlignment
    assert_names(
        super::paragraph::TEXT_ALIGNMENT,
        "top center baseline bottom auto",
    );
    // ST_HAnchor and ST_VAnchor
    assert_names(super::ANCHOR, "text margin page");
    // ST_XAlign
    assert_names(super::X_ALIGN, "left center right inside outside");
    // ST_YAlign
    assert_names(super::Y_ALIGN, "inline top center bottom inside outside");
    // ST_Wrap
    assert_names(
        super::frame::WRAP,
        "auto notBeside around tight through none",
    );
    // ST_DropCap
    assert_names(super::frame::DROP_CAP, "none drop margin");
    // ST_Shd
    assert_names(
        super::color::SHADING,
        concat!(
            "nil clear solid horzStripe vertStripe reverseDiagStripe diagStripe horzCross ",
            "diagCross thinHorzStripe thinVertStripe thinReverseDiagStripe thinDiagStripe ",
            "thinHorzCross thinDiagCross pct5 pct10 pct12 pct15 pct20 pct25 pct30 pct35 ",
            "pct37 pct40 pct45 pct50 pct55 pct60 pct62 pct65 pct70 pct75 pct80 pct85 pct87 ",
            "pct90 pct95",
        ),
    );
}

#[test]
fn equation_runs_join_only_within_equations_and_unless_one_asks_for_italic() {
    let math = RunProps {
        math: Some(true),
        ..RunProps::default()
    };
    let normal_math = RunProps {
        math: Some(false),
        ..RunProps::default()
    };
    let plain = RunProps::default();
    assert!(math.joins(&normal_math) && normal_math.joins(&math));
    assert!(!math.joins(&plain) && !plain.joins(&math));
    assert!(!normal_math.joins(&plain) && !plain.joins(&normal_math));
    let italic = |props: &RunProps| RunProps {
        italic: Some(true),
        ..props.clone()
    };
    assert!(!italic(&math).joins(&italic(&normal_math)));
    assert!(!italic(&normal_math).joins(&italic(&math)));
    assert!(italic(&math).joins(&italic(&math)));
    assert!(italic(&normal_math).joins(&italic(&normal_math)));
}

#[test]
fn run_border_marks_active_for_visible_or_framed_bdr() {
    let read = |xml: &str| {
        let doc = Document::parse(
            format!(r#"<w:rPr xmlns:w="{W}">{xml}</w:rPr>"#).as_bytes(),
            &Limits::default(),
        )
        .unwrap();
        let mut reader = PartReader::new(&doc);
        let props = RunProps::read(&mut reader, doc.root().unwrap());
        (props.is_bordered(), props.border_room_length())
    };
    let eighths = |n| Some(Length::from_eighth_points(n).unwrap());
    assert_eq!(
        [
            read(""),
            read(r#"<w:bdr w:val="none"/>"#),
            read(r#"<w:bdr w:val="nil"/>"#),
            read(r#"<w:bdr w:val="none" w:frame="1"/>"#),
            read(r#"<w:bdr w:val="single" w:sz="4"/>"#),
            read(r#"<w:bdr w:val="single" w:sz="4" w:space="1"/>"#),
            read(r#"<w:bdr w:val="double" w:sz="4" w:shadow="1"/>"#),
            read(r#"<w:bdr w:val="triple" w:sz="4"/>"#),
            read(r#"<w:bdr w:val="none" w:sz="24" w:space="4"/>"#),
            read(r#"<w:bdr w:val="nil" w:sz="24" w:space="4"/>"#),
        ],
        [
            (None, None),
            (Some(false), eighths(0)),
            (Some(false), eighths(0)),
            (Some(true), eighths(0)),
            (Some(true), eighths(4)),
            (Some(true), eighths(12)),
            (Some(true), eighths(24)),
            (Some(true), eighths(20)),
            (Some(false), eighths(32)),
            (Some(false), eighths(0)),
        ]
    );
}

#[test]
fn tells_the_hebrew_and_the_arabic_script_of_a_bidi_language_apart() {
    use super::BidiScript::{Arabic, Hebrew, Other};
    for (language, script) in [
        ("he-IL", Hebrew),
        ("ar-SA", Arabic),
        ("fa-IR", Arabic),
        ("ur-PK", Arabic),
        ("ar-MA", Arabic),
        ("tzm-Arab-MA", Arabic),
        ("sd-Deva-IN", Other),
        ("tzm-Latn-DZ", Other),
        ("th-TH", Other),
        ("en-US", Other),
    ] {
        assert_eq!(super::BidiScript::of(language), script, "{language}");
    }
    assert_eq!(Hebrew.code_page_bit(), Some(5));
    assert_eq!(Arabic.code_page_bit(), Some(6));
    assert_eq!(Other.code_page_bit(), None);
}
