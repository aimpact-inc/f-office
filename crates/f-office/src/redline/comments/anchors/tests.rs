use super::*;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn taken(body: &str) -> (String, Vec<Anchor>) {
    let xml = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let part = XmlPart::parse(
        std::sync::Arc::from(xml.into_bytes()),
        &f_office_xml::Limits::default(),
        &[],
    )
    .unwrap();
    let (without, anchors) = take_out(&part).unwrap().unwrap();
    let without = String::from_utf8(without.to_bytes()).unwrap();
    let start = without.find("<w:body>").unwrap() + "<w:body>".len();
    let end = without.find("</w:body>").unwrap();
    (without[start..end].to_owned(), anchors)
}

#[test]
fn a_reference_run_with_nothing_else_goes_with_the_reference_and_keeps_its_properties() {
    let style = r#"<w:rPr><w:rStyle w:val="CommentReference"/></w:rPr>"#;
    let (without, anchors) = taken(&format!(
        r#"<w:p><w:r><w:t>ab</w:t></w:r><w:commentRangeStart w:id="3"/><w:r><w:t>cd</w:t></w:r><w:commentRangeEnd w:id="3"/><w:r>{style}<w:commentReference w:id="3"/></w:r></w:p>"#
    ));
    assert_eq!(
        without,
        "<w:p><w:r><w:t>ab</w:t></w:r><w:r><w:t>cd</w:t></w:r></w:p>"
    );
    let places: Vec<(Kind, usize)> = anchors
        .iter()
        .map(|one| (one.kind, one.place.offset))
        .collect();
    assert_eq!(
        places,
        [(Kind::Start, 2), (Kind::End, 4), (Kind::Reference, 4)]
    );
    assert_eq!(anchors[2].properties.as_deref(), Some(style));
    assert!(
        anchors
            .iter()
            .all(|one| one.id == "3" && one.place.paragraph == 0)
    );
}

#[test]
fn an_anchor_between_paragraphs_goes_to_the_next_start_or_the_previous_end() {
    let (_, anchors) = taken(concat!(
        r#"<w:p><w:r><w:t>one</w:t></w:r></w:p><w:commentRangeStart w:id="1"/>"#,
        r#"<w:p><w:r><w:t>two</w:t></w:r></w:p><w:commentRangeEnd w:id="1"/>"#,
    ));
    let places: Vec<Place> = anchors.iter().map(|one| one.place).collect();
    assert_eq!(
        places,
        [
            Place {
                paragraph: 1,
                offset: 0
            },
            Place {
                paragraph: 1,
                offset: 3
            },
        ]
    );
}

#[test]
fn the_anchors_of_an_empty_paragraph_go_inside_it_in_their_order() {
    let markups = [
        r#"<w:commentRangeStart w:id="1"/>"#,
        r#"<w:commentRangeEnd w:id="1"/>"#,
        r#"<w:r><w:commentReference w:id="1"/></w:r>"#,
    ];
    for paragraph in ["<w:p/>", "<w:p></w:p>"] {
        let xml = format!(r#"<w:document xmlns:w="{W}"><w:body>{paragraph}</w:body></w:document>"#);
        let part = XmlPart::parse(
            std::sync::Arc::from(xml.into_bytes()),
            &f_office_xml::Limits::default(),
            &[],
        )
        .unwrap();
        let layout = Layout::of(part.original(), View::Accepted).unwrap();
        let place = Place {
            paragraph: 0,
            offset: 0,
        };
        let placed: Vec<(Point, String)> = [Kind::Start, Kind::End, Kind::Reference]
            .into_iter()
            .zip(markups)
            .map(|(kind, markup)| {
                let point = layout.point(place, kind).unwrap();
                assert!(matches!(point, Point::InEmpty(_)));
                (point, markup.to_owned())
            })
            .collect();
        let out = String::from_utf8(written(&part, &placed).unwrap().to_bytes()).unwrap();
        let start = out.find("<w:body>").unwrap() + "<w:body>".len();
        let end = out.find("</w:body>").unwrap();
        assert_eq!(&out[start..end], format!("<w:p>{}</w:p>", markups.concat()));
    }
}
