//! Tests of the markup helpers: attributes set on a copy of an element and declarations at the
//! end of its start tag, the attributes of a payload set by their elements, the namespaces that
//! an element lacks, the start tag, the range of a root's child elements and new last children
//! of a part's root.

use std::sync::Arc;

use f_office_xml::{Document as XmlDoc, Limits, NodeId, XmlPart};

use super::{
    PayloadXml, attributes, element_range, slice, start_tag, undeclared, with_declarations,
    with_last_children,
};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A body that declares `w`, `r` and `a`, with the content `content`.
fn body(content: &str) -> String {
    format!(r#"<w:body xmlns:w="{W}" xmlns:r="{R}" xmlns:a="urn:a">{content}</w:body>"#)
}

fn editable(xml: &str) -> XmlPart {
    XmlPart::parse(Arc::from(xml.as_bytes()), &Limits::default(), &[]).unwrap()
}

/// The first child element of the root of `doc`.
fn first(doc: &XmlDoc) -> NodeId {
    doc.child_elements(doc.root().unwrap()).next().unwrap()
}

#[test]
fn sets_the_values_of_a_copy_and_declares_namespaces_at_the_end_of_its_start_tag() {
    let part = editable(&body(r#"<w:p w:id="1" a:x='q'><w:r w:id = "2"/></w:p>"#));
    let doc = part.original();
    let p = first(doc);
    let ids: Vec<_> = (attributes(doc, p).into_iter())
        .filter(|attribute| attribute.local == "id")
        .collect();
    let [one, two] = ids.as_slice() else {
        panic!("{}", ids.len());
    };
    assert_eq!((one.value.as_str(), two.value.as_str()), ("1", "2"));
    let mut copy = part.clone();
    one.set(&mut copy, "7&8").unwrap();
    two.set(&mut copy, "9").unwrap();
    let limits = Limits::default();
    let declarations = [("a".to_owned(), "urn:a".to_owned())];
    let scope = doc.namespaces_in_scope(p);
    assert_eq!(
        with_declarations(slice(&copy, p).unwrap(), &scope, &declarations, &limits).as_deref(),
        Some(r#"<w:p w:id="7&amp;8" a:x='q' xmlns:a="urn:a"><w:r w:id = "9"/></w:p>"#)
    );
    // The part itself keeps its values.
    assert_eq!(
        slice(&part, p).as_deref(),
        Some(r#"<w:p w:id="1" a:x='q'><w:r w:id = "2"/></w:p>"#)
    );
    // A declaration of an empty-element tag stands before its `/>`.
    let r = doc.child_elements(p).next().unwrap();
    assert_eq!(
        with_declarations(slice(&part, r).unwrap(), &scope, &declarations, &limits).as_deref(),
        Some(r#"<w:r w:id = "2" xmlns:a="urn:a"/>"#)
    );
    // Markup that is not one element has no start tag for them; none to add leaves it as it is.
    let two_elements = "<w:p/><w:p/>".to_owned();
    assert_eq!(
        with_declarations(two_elements.clone(), &scope, &declarations, &limits),
        None
    );
    assert_eq!(
        with_declarations(two_elements, &scope, &[], &limits).as_deref(),
        Some("<w:p/><w:p/>")
    );
}

#[test]
fn sets_the_values_of_a_payload_by_their_elements() {
    let namespaces = [
        ("w".to_owned(), W.to_owned()),
        ("r".to_owned(), R.to_owned()),
    ];
    let limits = Limits::default();
    let fragment = r#"<w:r><w:pict r:id="rId4"/></w:r><w:r r:id='rId4'/>"#;
    let payload = PayloadXml::read(fragment, &namespaces, &limits).unwrap();
    let attributes = payload.attributes();
    let values: Vec<_> = (attributes.iter())
        .filter(|attribute| attribute.namespace.as_deref() == Some(R))
        .map(|attribute| (attribute, format!("{}0", attribute.value)))
        .collect();
    assert_eq!(
        payload.with_values(&values).unwrap(),
        r#"<w:r><w:pict r:id="rId40"/></w:r><w:r r:id='rId40'/>"#
    );
    // A payload that does not read with the namespaces in scope is none.
    assert!(PayloadXml::read(r#"<x:r x:id="1"/>"#, &namespaces, &limits).is_none());
}

#[test]
fn lists_the_namespaces_in_scope_that_an_element_does_not_declare_and_the_scope_lacks() {
    let part = editable(&body(r#"<w:p xmlns:a="urn:b"/>"#));
    let doc = part.original();
    let scope = [("r".to_owned(), R.to_owned())];
    assert_eq!(
        undeclared(doc, first(doc), &scope),
        [("w".to_owned(), W.to_owned())]
    );
}

#[test]
fn gives_the_start_tag_of_an_element_with_an_end_tag_only() {
    let part = editable(&body(r#"<w:p w:id="1" ><w:r/>text</w:p>"#));
    let doc = part.original();
    let p = first(doc);
    assert_eq!(start_tag(&part, p).as_deref(), Some(r#"<w:p w:id="1" >"#));
    let r = doc.child_elements(p).next().unwrap();
    assert_eq!(start_tag(&part, r), None);
}

#[test]
fn gives_the_range_of_the_child_elements_of_an_element() {
    let part = editable(r"<T> a <b/> c <d/> e </T>");
    let root = part.root_element().unwrap();
    assert_eq!(element_range(&part, root), 1..4);
    let part = editable(r"<T> text </T>");
    assert_eq!(element_range(&part, part.root_element().unwrap()), 0..0);
}

#[test]
fn writes_new_last_children_with_the_prefix_of_the_root() {
    let added = |xml: &str| {
        let mut part = editable(xml);
        with_last_children(&mut part, |prefix| {
            format!(
                "<{}e/>",
                prefix.map_or_else(String::new, |p| format!("{p}:"))
            )
        })
        .unwrap();
        String::from_utf8(part.to_bytes()).unwrap()
    };
    // After the last child element, before what follows it in the root.
    assert_eq!(
        added(r#"<T xmlns="urn:t"><d/> </T >"#),
        r#"<T xmlns="urn:t"><d/><e/> </T >"#
    );
    // After the start tag of a root without children, and in an empty-element root, which
    // keeps its start tag as written.
    assert_eq!(
        added(r#"<?xml version="1.0"?><t:T xmlns:t="urn:t"></t:T>"#),
        r#"<?xml version="1.0"?><t:T xmlns:t="urn:t"><t:e/></t:T>"#
    );
    assert_eq!(
        added(r#"<t:T xmlns:t="urn:t" />"#),
        r#"<t:T xmlns:t="urn:t" ><t:e/></t:T>"#
    );
}
