//! Tests of the text source map on paragraphs of an editable part: the text as the layout reads
//! it, and each place of it as a place of the source and back, also after an edit.

use std::sync::Arc;

use f_office_xml::{Limits, NodeKey, XmlPart};

use super::{Affinity, SourcePosition, TextSourceMap};
use crate::MarkupMode;
use crate::ns::W;

/// The markup mode whose text is the text with its tracked changes accepted.
const ACCEPTED: MarkupMode = MarkupMode::NoMarkup;

/// An editable part whose body holds `body`.
fn part(body: &str) -> XmlPart {
    let xml = crate::testing::word("document", &format!("<w:body>{body}</w:body>"));
    XmlPart::parse(Arc::from(xml.into_bytes()), &Limits::default(), &[]).unwrap()
}

/// The paragraphs of the body of `part`.
fn paragraphs(part: &XmlPart) -> Vec<NodeKey> {
    let root = part.root_element().unwrap();
    let body = part
        .children(root)
        .find(|child| part.is(*child, W, "body"))
        .unwrap();
    part.children(body)
        .filter(|child| part.is(*child, W, "p"))
        .collect()
}

/// The map of the first paragraph of `body`, with its part.
fn first(body: &str) -> (XmlPart, TextSourceMap) {
    let part = part(body);
    let paragraph = paragraphs(&part)[0];
    let map = TextSourceMap::of(&part, paragraph, ACCEPTED);
    (part, map)
}

/// Checks that every boundary of the characters of `map`'s text, from both sides, gives a place
/// of the source that gives it back.
fn check_round_trip(map: &TextSourceMap) {
    let text = map.text();
    let boundaries = text.char_indices().map(|(at, _)| at).chain([text.len()]);
    for at in boundaries {
        for affinity in [Affinity::Before, Affinity::After] {
            let position = map.position(at, affinity).unwrap();
            assert_eq!(map.offset(position), Some(at), "{text:?} {at} {affinity:?}");
        }
    }
}

/// The text node and its offset of a place in text.
fn in_text(position: SourcePosition) -> (NodeKey, usize) {
    match position {
        SourcePosition::Text { node, offset } => (node, offset),
        other => panic!("{other:?}"),
    }
}

#[test]
fn maps_trimmed_text_to_the_bytes_of_its_text_node() {
    let (part, map) = first("<w:p><w:r><w:t>  a&amp;b \n</w:t></w:r></w:p>");
    assert_eq!(map.text(), "a&b");
    check_round_trip(&map);
    let (node, offset) = in_text(map.position(0, Affinity::After).unwrap());
    assert_eq!(part.text(node).as_deref(), Some("  a&b \n"));
    assert_eq!(offset, 2);
    let (_, offset) = in_text(map.position(3, Affinity::Before).unwrap());
    assert_eq!(offset, 5);
}

#[test]
fn keeps_the_space_and_the_tabs_of_text_that_preserves_space() {
    let (_, map) =
        first(r#"<w:p><w:r><w:t xml:space="preserve"> a	b </w:t><w:tab/><w:t>c</w:t></w:r></w:p>"#);
    assert_eq!(map.text(), " a\tb \tc");
    check_round_trip(&map);
}

#[test]
fn finds_the_text_node_of_a_place_in_a_text_element_of_several() {
    let (part, map) = first("<w:p><w:r><w:t>ab<![CDATA[cd]]>e</w:t></w:r></w:p>");
    assert_eq!(map.text(), "abcde");
    check_round_trip(&map);
    let nodes: Vec<String> = (0..=5)
        .map(|at| {
            let (node, offset) = in_text(map.position(at, Affinity::Before).unwrap());
            format!("{}@{offset}", part.text(node).unwrap())
        })
        .collect();
    // However the parser splits the element's text into nodes, each place names the node that
    // holds it and the offset in that node.
    for (at, named) in nodes.iter().enumerate() {
        let (text, offset) = named.split_once('@').unwrap();
        let offset: usize = offset.parse().unwrap();
        let whole = "abcde";
        let start = whole.find(text).unwrap();
        assert_eq!(start + offset, at, "{named}");
    }
}

/// A paragraph of "a", the object `object` in a run of its own, and "b".
fn around(object: &str) -> String {
    use crate::ns::{MC, V, WP, WPS};
    format!(
        r#"<w:p xmlns:wp="{WP}" xmlns:v="{V}" xmlns:mc="{MC}" xmlns:wps="{WPS}" xmlns:q="urn:q"><w:r><w:t>a</w:t></w:r><w:r>{object}</w:r><w:r><w:t>b</w:t></w:r></w:p>"#
    )
}

/// The place and the width of each stop of `map`.
fn stops(map: &TextSourceMap) -> Vec<(usize, usize)> {
    map.walk()
        .stops
        .iter()
        .map(|stop| (stop.at, stop.width))
        .collect()
}

#[test]
fn gives_an_object_in_its_text_line_one_place() {
    let in_line = [
        "<w:drawing><wp:inline/></w:drawing>",
        r#"<w:pict><v:shapetype/><v:rect style="width:24pt;height:12pt"/></w:pict>"#,
        r#"<w:object><v:shape style="position:static;width:24pt"/></w:object>"#,
        r#"<w:pict><v:group style="position:relative"/></w:pict>"#,
        // A choice that F-Office does not take shows the fallback.
        concat!(
            r#"<mc:AlternateContent><mc:Choice Requires="q"><w:drawing><wp:anchor/></w:drawing>"#,
            "</mc:Choice><mc:Fallback><w:pict><v:rect/></w:pict></mc:Fallback></mc:AlternateContent>",
        ),
    ];
    for object in in_line {
        let (_, map) = first(&around(object));
        assert_eq!(map.text(), "a\u{FFFC}b", "{object}");
        assert_eq!(stops(&map), [(1, 3)], "{object}");
        check_round_trip(&map);
        assert_eq!(map.position(2, Affinity::After), None, "{object}");
    }
}

#[test]
fn gives_a_floating_object_and_one_without_a_shape_no_text() {
    let floating = [
        "<w:drawing><wp:anchor/></w:drawing>",
        r#"<w:pict><v:rect style="position:absolute;width:24pt"/></w:pict>"#,
        // A picture without a shape draws nothing.
        "<w:pict><v:shapetype/></w:pict>",
        // F-Office takes a choice of WordprocessingML shapes.
        concat!(
            r#"<mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor/></w:drawing>"#,
            "</mc:Choice><mc:Fallback><w:pict><v:rect/></w:pict></mc:Fallback></mc:AlternateContent>",
        ),
    ];
    for object in floating {
        let (_, map) = first(&around(object));
        assert_eq!(map.text(), "ab", "{object}");
        assert_eq!(stops(&map), [(1, 0)], "{object}");
        check_round_trip(&map);
    }
}

#[test]
fn places_a_paragraph_without_text_beside_its_elements_or_at_its_end() {
    let (part, map) = first("<w:p><w:r><w:br/><w:drawing/></w:r></w:p>");
    assert_eq!(map.text(), "\n");
    check_round_trip(&map);
    let SourcePosition::Beside { element, after } = map.position(0, Affinity::After).unwrap()
    else {
        panic!("not beside an element");
    };
    assert!(part.is(element, W, "br"));
    assert!(!after);
    let SourcePosition::Beside { element, after } = map.position(1, Affinity::After).unwrap()
    else {
        panic!("not beside an element");
    };
    assert!(part.is(element, W, "drawing"));
    assert!(!after);
    let (_, empty) = first("<w:p><w:pPr/></w:p>");
    assert_eq!(empty.text(), "");
    assert_eq!(
        empty.position(0, Affinity::Before),
        Some(SourcePosition::Empty {
            paragraph: empty.paragraph()
        })
    );
    check_round_trip(&empty);
}

#[test]
fn leaves_out_deleted_text_properties_and_field_codes() {
    let (_, map) = first(concat!(
        r#"<w:p><w:pPr><w:rPr><w:b/></w:rPr></w:pPr><w:r><w:t>a</w:t></w:r>"#,
        r#"<w:del w:id="1" w:author="x"><w:r><w:delText>gone</w:delText></w:r></w:del>"#,
        r#"<w:ins w:id="2" w:author="x"><w:r><w:t>b</w:t></w:r></w:ins>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    ));
    assert_eq!(map.text(), "ab1");
    check_round_trip(&map);
}

#[test]
fn follows_an_edit_of_the_part_and_names_no_place_of_another_paragraph() {
    let mut part = part(&format!(
        "{}{}",
        "<w:p><w:r><w:t>one</w:t></w:r></w:p>", "<w:p><w:r><w:t>two</w:t></w:r></w:p>"
    ));
    let [first, second] = paragraphs(&part)[..] else {
        panic!("two paragraphs");
    };
    let (node, _) = in_text(
        TextSourceMap::of(&part, first, ACCEPTED)
            .position(1, Affinity::After)
            .unwrap(),
    );
    part.replace_text(node, 1..2, "NN").unwrap();
    let map = TextSourceMap::of(&part, first, ACCEPTED);
    assert_eq!(map.text(), "oNNe");
    check_round_trip(&map);
    let other = TextSourceMap::of(&part, second, ACCEPTED);
    let place = other.position(1, Affinity::After).unwrap();
    assert_eq!(map.offset(place), None);
    assert_eq!(
        map.offset(SourcePosition::Empty { paragraph: second }),
        None
    );
}

#[test]
fn joins_the_text_of_segments_in_order() {
    let part = part(&format!(
        "{}{}",
        "<w:p><w:r><w:t>ab</w:t></w:r></w:p>", "<w:p><w:r><w:t>cd</w:t></w:r></w:p>"
    ));
    let segments = paragraphs(&part);
    let map = TextSourceMap::of_segments(&part, &segments, ACCEPTED).unwrap();
    assert_eq!(map.text(), "abcd");
    assert_eq!(map.paragraph(), segments[1]);
    check_round_trip(&map);
    assert!(TextSourceMap::of_segments(&part, &[], ACCEPTED).is_none());
}
