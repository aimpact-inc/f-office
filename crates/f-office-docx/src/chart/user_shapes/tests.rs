use super::{drawing_id, read};
use crate::body::Block;
use crate::floating::{Floating, TextAnchor};
use crate::ns::{A, C, CDR, R};
use crate::props::{Color, FontRef};
use crate::reader::PartReader;
use f_office_drawingml::theme::ShapeTheme;
use f_office_units::Length;
use f_office_warnings::Warnings;
use f_office_xml::{Document, Limits};

fn parse(xml: &str) -> Document {
    Document::parse(xml.as_bytes(), &Limits::default()).unwrap()
}

fn theme() -> ShapeTheme {
    let doc = parse(&format!(
        r#"<a:theme xmlns:a="{A}"><a:themeElements><a:clrScheme><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:accent1><a:srgbClr val="4472C4"/></a:accent1></a:clrScheme></a:themeElements></a:theme>"#
    ));
    ShapeTheme::read(&doc, doc.root().unwrap(), &mut Warnings::new())
}

/// A frame of 432 by 252 pt, as wide as Word's default chart.
fn frame() -> (Length, Length) {
    (points_of(4320), points_of(2520))
}

/// `tenths` tenths of a point.
fn points_of(tenths: i64) -> Length {
    Length::from_units(tenths * Length::UNITS_PER_POINT / 10)
}

/// The shapes of a drawing part whose anchors are `anchors`, in the frame of [`frame`].
fn shapes(anchors: &str) -> Vec<(Length, Length, Floating)> {
    let doc = parse(&format!(
        r#"<c:userShapes xmlns:c="{C}" xmlns:a="{A}" xmlns:r="{R}" xmlns:cdr="{CDR}">{anchors}</c:userShapes>"#
    ));
    read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        frame(),
        &theme(),
    )
}

/// An anchor from the shares `from` to the shares `to` that holds `shape`.
fn relative(from: (&str, &str), to: (&str, &str), shape: &str) -> String {
    format!(
        "<cdr:relSizeAnchor><cdr:from><cdr:x>{}</cdr:x><cdr:y>{}</cdr:y></cdr:from><cdr:to><cdr:x>{}</cdr:x><cdr:y>{}</cdr:y></cdr:to>{shape}</cdr:relSizeAnchor>",
        from.0, from.1, to.0, to.1
    )
}

/// A red rectangle whose own box is `xfrm`, with the text body `text`.
fn rectangle(xfrm: &str, text: &str) -> String {
    format!(
        r#"<cdr:sp><cdr:nvSpPr><cdr:cNvPr id="2" name="Shape"/><cdr:cNvSpPr/></cdr:nvSpPr><cdr:spPr>{xfrm}<a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></cdr:spPr>{text}</cdr:sp>"#
    )
}

/// The box of a shape: its corner and its size.
fn place(shape: &(Length, Length, Floating)) -> [Length; 4] {
    [shape.0, shape.1, shape.2.width, shape.2.height]
}

#[test]
fn reads_the_drawing_part_that_a_chart_part_names() {
    let doc = parse(&format!(
        r#"<c:chartSpace xmlns:c="{C}" xmlns:r="{R}"><c:chart/><c:userShapes r:id="rId3"/></c:chartSpace>"#
    ));
    assert_eq!(drawing_id(&doc, doc.root().unwrap()), Some("rId3"));
    let doc = parse(&format!(
        r#"<c:chartSpace xmlns:c="{C}"><c:chart/></c:chartSpace>"#
    ));
    assert_eq!(drawing_id(&doc, doc.root().unwrap()), None);
}

#[test]
fn places_a_shape_in_the_box_of_its_anchor_whatever_box_its_own_xfrm_gives() {
    let xfrm =
        r#"<a:xfrm><a:off x="3291840" y="1920240"/><a:ext cx="1097280" cy="640080"/></a:xfrm>"#;
    let found = shapes(&format!(
        "{}{}",
        relative(("0.1", "0.1"), ("0.4", "0.3"), &rectangle("", "")),
        relative(("0.1", "0.1"), ("0.4", "0.3"), &rectangle(xfrm, "")),
    ));
    let expected = [
        points_of(432),
        points_of(252),
        points_of(1296),
        points_of(504),
    ];
    assert_eq!(found.len(), 2);
    assert_eq!(place(&found[0]), expected);
    assert_eq!(place(&found[1]), expected);
    assert!(found[0].2.look.is_some());
}

#[test]
fn places_a_shape_of_an_absolute_size_at_its_corner() {
    let anchor = format!(
        "<cdr:absSizeAnchor><cdr:from><cdr:x>0.2</cdr:x><cdr:y>0.5</cdr:y></cdr:from><cdr:ext cx=\"914400\" cy=\"457200\"/>{}</cdr:absSizeAnchor>",
        rectangle("", "")
    );
    let found = shapes(&anchor);
    assert_eq!(
        place(&found[0]),
        [
            points_of(864),
            points_of(1260),
            points_of(720),
            points_of(360)
        ]
    );
}

#[test]
fn skips_an_anchor_whose_box_does_not_read() {
    let found = shapes(&format!(
        "{}{}",
        relative(("x", "0.1"), ("0.4", "0.3"), &rectangle("", "")),
        relative(("0.1", "0.1"), ("0.4", "0.3"), &rectangle("", "")),
    ));
    assert_eq!(found.len(), 1);
}

#[test]
fn maps_the_child_box_of_a_group_onto_its_box() {
    // The group's box is 1 inch by 0.5 inch and its child box twice as large, so each child
    // lies at half its own place and size.
    let child = |x: i64, y: i64, color: &str| {
        format!(
            r#"<cdr:sp><cdr:nvSpPr><cdr:cNvPr id="3" name="Child"/><cdr:cNvSpPr/></cdr:nvSpPr><cdr:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></cdr:spPr></cdr:sp>"#
        )
    };
    let group = format!(
        r#"<cdr:grpSp><cdr:nvGrpSpPr><cdr:cNvPr id="2" name="Group"/><cdr:cNvGrpSpPr/></cdr:nvGrpSpPr><cdr:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/><a:chOff x="914400" y="914400"/><a:chExt cx="1828800" cy="914400"/></a:xfrm></cdr:grpSpPr>{}{}</cdr:grpSp>"#,
        child(914_400, 914_400, "FF0000"),
        child(1_828_800, 1_371_600, "0000FF"),
    );
    let found = shapes(&relative(("0.1", "0.5"), ("0.3", "0.7"), &group));
    assert_eq!(found.len(), 2);
    // The anchor's box is 43.2, 126, 129.6 and 176.4 pt, 86.4 by 50.4 pt.
    assert_eq!(
        place(&found[0]),
        [
            points_of(432),
            points_of(1260),
            points_of(432),
            points_of(252)
        ]
    );
    assert_eq!(
        place(&found[1]),
        [
            points_of(864),
            points_of(1512),
            points_of(432),
            points_of(252)
        ]
    );
}

/// The first paragraph's first run of the text of the first shape of `found`, which lies in
/// the box after the shape's own.
fn first_run(found: &[(Length, Length, Floating)]) -> crate::props::RunProps {
    let Some(Block::Paragraph(paragraph)) = found[1].2.blocks.first() else {
        panic!("no paragraph");
    };
    paragraph.runs[0].props.clone()
}

/// A text body whose list style is `list`, whose body is `body` and whose run sets `rpr`.
fn text(body: &str, list: &str, rpr: &str) -> String {
    format!(
        r#"<cdr:txBody><a:bodyPr {body}/><a:lstStyle>{list}</a:lstStyle><a:p><a:r><a:rPr lang="en-US" {rpr}/><a:t>Note</a:t></a:r></a:p></cdr:txBody>"#
    )
}

#[test]
fn draws_text_without_a_size_at_the_size_of_text_over_a_chart() {
    let anchor = |list: &str, rpr: &str| {
        shapes(&relative(
            ("0.15", "0.12"),
            ("0.6", "0.42"),
            &rectangle("", &text(r#"wrap="square""#, list, rpr)),
        ))
    };
    let run = first_run(&anchor("", ""));
    assert_eq!(run.size, Some(22));
    assert_eq!(run.font_ascii, Some(FontRef::MinorLatin));
    // A level of the list style sizes the run, and the run's own size comes first.
    let level = r#"<a:lvl1pPr><a:defRPr sz="1400"/></a:lvl1pPr>"#;
    assert_eq!(first_run(&anchor(level, "")).size, Some(28));
    assert_eq!(first_run(&anchor(level, r#"sz="1200""#)).size, Some(24));
}

#[test]
fn reads_the_body_of_a_shape_with_text() {
    let found = shapes(&relative(
        ("0.15", "0.12"),
        ("0.6", "0.42"),
        &rectangle(
            "",
            &text(r#"wrap="none" lIns="0" tIns="0" anchor="ctr""#, "", ""),
        ),
    ));
    // The shape keeps its box, and its text lies in a box of its own at the same place.
    assert_eq!(found.len(), 2);
    assert_eq!(place(&found[0]), place(&found[1]));
    let (shape, text) = (&found[0].2, &found[1].2);
    assert!(shape.look.is_some() && shape.blocks.is_empty() && !shape.fits_width);
    assert!(text.look.is_none() && text.fits_width);
    assert_eq!(text.anchor, TextAnchor::Center);
    assert_eq!(
        (text.insets.left, text.insets.top, text.insets.right),
        (Length::ZERO, Length::ZERO, points_of(72))
    );
}

#[test]
fn takes_the_font_and_color_of_the_style_of_a_shape() {
    let style = r#"<cdr:style><a:lnRef idx="2"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="major"><a:schemeClr val="lt1"/></a:fontRef></cdr:style>"#;
    let shape = rectangle("", &format!("{style}{}", text("", "", "")));
    let found = shapes(&relative(("0.1", "0.1"), ("0.4", "0.3"), &shape));
    let run = first_run(&found);
    assert_eq!(run.font_ascii, Some(FontRef::MajorLatin));
    assert_eq!(run.color, Some(Color::Rgb([0xFF, 0xFF, 0xFF])));
}

#[test]
fn reads_a_connector_and_a_picture_in_their_boxes() {
    let connector = r#"<cdr:cxnSp><cdr:nvCxnSpPr><cdr:cNvPr id="2" name="Connector"/><cdr:cNvCxnSpPr/></cdr:nvCxnSpPr><cdr:spPr><a:prstGeom prst="straightConnector1"/><a:ln w="19050"><a:solidFill><a:srgbClr val="00B050"/></a:solidFill><a:tailEnd type="triangle"/></a:ln></cdr:spPr></cdr:cxnSp>"#;
    let picture = r#"<cdr:pic><cdr:nvPicPr><cdr:cNvPr id="3" name="Picture"/><cdr:cNvPicPr/></cdr:nvPicPr><cdr:blipFill><a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></cdr:blipFill><cdr:spPr><a:prstGeom prst="rect"/></cdr:spPr></cdr:pic>"#;
    let found = shapes(&format!(
        "{}{}",
        relative(("0.1", "0.1"), ("0.4", "0.3"), connector),
        relative(("0.6", "0.1"), ("0.9", "0.4"), picture),
    ));
    assert_eq!(found.len(), 2);
    assert!(found[0].2.look.is_some() && found[0].2.picture.is_none());
    assert_eq!(
        place(&found[1]),
        [
            points_of(2592),
            points_of(252),
            points_of(1296),
            points_of(756)
        ]
    );
    let picture = found[1].2.picture.as_ref().expect("a picture");
    assert_eq!(picture.embed, "rId1");
}
