use std::sync::Arc;

use f_office_xml::{Limits, NodeKey, XmlPart};

use super::{AttributeName, Place, Rewrite, Side, apply};
use crate::ns::W;

const BODY: &str = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>A</w:t></w:r></w:p> <w:p/><w:tbl/></w:body></w:document>"#;

fn part(xml: &str) -> XmlPart {
    XmlPart::parse(Arc::from(xml.as_bytes()), &Limits::default(), &[]).unwrap()
}

/// The element children of `node`.
fn elements(part: &XmlPart, node: NodeKey) -> Vec<NodeKey> {
    part.children(node)
        .filter(|child| part.name(*child).is_some())
        .collect()
}

/// The body and its first paragraph, second paragraph and table.
fn body(part: &XmlPart) -> (NodeKey, [NodeKey; 3]) {
    let root = part.root_element().unwrap();
    let body = elements(part, root)[0];
    let blocks = elements(part, body);
    (body, [blocks[0], blocks[1], blocks[2]])
}

fn written(part: &XmlPart) -> String {
    String::from_utf8(part.to_bytes()).unwrap()
}

#[test]
fn writes_each_place_with_every_other_byte_as_read() {
    let mut xml = part(BODY);
    let (body, [first, second, table]) = body(&xml);
    let run = elements(&xml, first)[0];
    let rewrites = vec![
        Rewrite::node(0, run, "<w:r><w:t>B</w:t></w:r>".to_owned()),
        Rewrite::new(1, Place::Last(second), "<w:r/>".to_owned()),
        Rewrite::new(
            2,
            Place::Before(table),
            "<w:p><w:t>C</w:t></w:p>".to_owned(),
        ),
        Rewrite::new(3, Place::First(body), "<w:bookmarkStart/>".to_owned()),
        Rewrite::new(4, Place::After(table), "<w:sectPr/>".to_owned()),
    ];
    apply(&mut xml, rewrites).unwrap();
    assert_eq!(
        written(&xml),
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:bookmarkStart/><w:p><w:r><w:t>B</w:t></w:r></w:p> <w:p><w:r/></w:p><w:p><w:t>C</w:t></w:p><w:tbl/><w:sectPr/></w:body></w:document>"#
    );
}

#[test]
fn keeps_the_order_of_side_and_operation_among_additions_at_one_place() {
    let mut xml = part(BODY);
    let (_, [first, second, _]) = body(&xml);
    let rewrites = vec![
        Rewrite::new(3, Place::Before(second), "<w:d/>".to_owned()).on(Side::Before),
        Rewrite::new(1, Place::After(first), "<w:b/>".to_owned()).on(Side::After),
        Rewrite::new(0, Place::After(first), "<w:a/>".to_owned()).on(Side::After),
        Rewrite::new(2, Place::Before(second), "<w:c/>".to_owned()).on(Side::Before),
        Rewrite::node(4, second, String::new()),
    ];
    apply(&mut xml, rewrites).unwrap();
    assert_eq!(
        written(&xml),
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>A</w:t></w:r></w:p><w:a/><w:b/> <w:c/><w:d/><w:tbl/></w:body></w:document>"#
    );
}

#[test]
fn replaces_a_run_of_siblings_and_the_content_of_an_element() {
    let mut xml = part(BODY);
    let (body, [first, second, _]) = body(&xml);
    let rewrites = vec![
        Rewrite::new(0, Place::Nodes(first, second), "<w:p/>".to_owned()),
        Rewrite::new(1, Place::First(body), "<w:x/>".to_owned()),
    ];
    apply(&mut xml, rewrites).unwrap();
    assert_eq!(
        written(&xml),
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:x/><w:p/><w:tbl/></w:body></w:document>"#
    );
    let mut xml = part(BODY);
    let (body, _) = self::body(&xml);
    let rewrites = vec![
        Rewrite::new(0, Place::Last(body), "<w:z/>".to_owned()),
        Rewrite::new(1, Place::Content(body), "<w:p/>".to_owned()),
    ];
    apply(&mut xml, rewrites).unwrap();
    assert_eq!(
        written(&xml),
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p/><w:z/></w:body></w:document>"#
    );
}

#[test]
fn covers_the_span_of_its_nodes_or_the_place_beside_a_node() {
    let xml = part(BODY);
    let (_, [first, second, table]) = body(&xml);
    let span = |node| xml.source_span(node).unwrap();
    let at = |place| Rewrite::new(0, place, String::new()).footprint(&xml);
    assert_eq!(at(Place::Node(first)), Some(span(first)));
    assert_eq!(
        at(Place::Nodes(first, second)),
        Some(span(first).start..span(second).end)
    );
    let start = span(table).start;
    assert_eq!(at(Place::Before(table)), Some(start..start));
    let end = span(first).end;
    assert_eq!(at(Place::After(first)), Some(end..end));
}

#[test]
fn covers_the_content_of_an_element_or_the_whole_of_an_empty_one() {
    let xml = part(BODY);
    let (body, [_, second, table]) = body(&xml);
    let span = |node| xml.source_span(node).unwrap();
    let at = |place| Rewrite::new(0, place, String::new()).footprint(&xml);
    assert_eq!(at(Place::Last(second)), Some(span(second)));
    assert_eq!(at(Place::First(table)), Some(span(table)));
    let open = BODY.find("<w:body>").unwrap() + "<w:body>".len();
    let close = BODY.find("</w:body>").unwrap();
    assert_eq!(at(Place::First(body)), Some(open..open));
    assert_eq!(at(Place::Last(body)), Some(close..close));
    assert_eq!(at(Place::Content(body)), Some(open..close));
}

const ATTRIBUTES: &str = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p w:rsidR="00A1"/><w:p w:rsidR="00A2"></w:p></w:body></w:document>"#;

fn attribute(local: &str) -> AttributeName {
    AttributeName {
        namespace: Some(W.to_owned()),
        local: local.to_owned(),
        written: format!("w:{local}"),
    }
}

/// The two paragraphs of `ATTRIBUTES`.
fn paragraphs(part: &XmlPart) -> [NodeKey; 2] {
    let root = part.root_element().unwrap();
    let body = elements(part, root)[0];
    let paragraphs = elements(part, body);
    [paragraphs[0], paragraphs[1]]
}

#[test]
fn covers_the_value_of_an_attribute_or_the_place_of_a_new_one() {
    let xml = part(ATTRIBUTES);
    let [empty, open] = paragraphs(&xml);
    let at = |place| Rewrite::new(0, place, String::new()).footprint(&xml);
    let value = ATTRIBUTES.find("00A1").unwrap();
    assert_eq!(
        at(Place::Attribute(empty, attribute("rsidR"))),
        Some(value..value + "00A1".len())
    );
    let whole = ATTRIBUTES.find(r#" w:rsidR="00A1""#).unwrap();
    assert_eq!(
        at(Place::NoAttribute(empty, attribute("rsidR"))),
        Some(whole..whole + r#" w:rsidR="00A1""#.len())
    );
    // A new attribute goes before the `/>` of an empty-element tag and before the `>` of a
    // start tag.
    let slash = ATTRIBUTES.find("/>").unwrap();
    assert_eq!(
        at(Place::Attribute(empty, attribute("rsidP"))),
        Some(slash..slash)
    );
    let close = ATTRIBUTES.find(r#""00A2">"#).unwrap() + r#""00A2""#.len();
    assert_eq!(
        at(Place::Attribute(open, attribute("rsidP"))),
        Some(close..close)
    );
    assert_eq!(at(Place::NoAttribute(open, attribute("rsidP"))), None);
}

#[test]
fn sets_and_removes_attributes_with_the_children_of_one_element() {
    let mut xml = part(ATTRIBUTES);
    let [empty, open] = paragraphs(&xml);
    let rewrites = vec![
        Rewrite::new(
            0,
            Place::Attribute(empty, attribute("rsidR")),
            "00B1".to_owned(),
        ),
        Rewrite::new(
            1,
            Place::NoAttribute(open, attribute("rsidR")),
            String::new(),
        ),
        Rewrite::new(2, Place::Last(open), "<w:r/>".to_owned()),
    ];
    apply(&mut xml, rewrites).unwrap();
    assert_eq!(
        written(&xml),
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p w:rsidR="00B1"/><w:p><w:r/></w:p></w:body></w:document>"#
    );
}
