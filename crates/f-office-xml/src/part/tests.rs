//! Tests of the part: bytes as read without edits, edits that change only their own bytes,
//! text as written, namespaces at each place, versions and limits, and the comments, processing
//! instructions, preserved space, strict namespaces and outer declarations that edits keep.

use std::sync::Arc;

use super::{NodeKey, XmlPart};
use crate::{Document, Equality, Error, Limits, NodeId, NodeKind};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// A main document part as Word writes one: a declaration, many namespaces, markup
/// compatibility, a drawing in alternate content, preserved space and a section.
const MAIN: &str = concat!(
    "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n",
    "<w:document xmlns:wpc=\"http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas\" ",
    "xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" ",
    "xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" ",
    "xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" ",
    "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" ",
    "xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\" ",
    "xmlns:wps=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\" ",
    "mc:Ignorable=\"w14 wp14\"><w:body>",
    "<w:p w14:paraId=\"1A2B3C4D\" w:rsidR=\"00AB12CD\"><w:pPr><w:jc w:val='center'/></w:pPr>",
    "<w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">Fish &amp; chips </w:t></w:r>",
    "<w:r><w:t>caf\u{e9} e\u{301} &#x1F600; \u{1F600}</w:t></w:r></w:p>\r\n",
    "<w:p><w:r><mc:AlternateContent><mc:Choice Requires=\"wps\"><w:drawing>",
    "<wp:inline distT=\"0\"><wp:extent cx=\"10\" cy=\"20\"/></wp:inline></w:drawing></mc:Choice>",
    "<mc:Fallback><w:pict/></mc:Fallback></mc:AlternateContent></w:r>",
    "<w:r><w:t><![CDATA[a<b]]> &lt;c&gt;\r\nd</w:t></w:r></w:p>",
    "<!-- a comment --><?pi data?>",
    "<w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/></w:sectPr></w:body></w:document>\r\n",
);

/// A styles part with a default namespace and nested redeclarations.
const STYLES: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
    "<styles xmlns=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
    "<docDefaults><rPrDefault><rPr><rFonts ascii=\"Calibri\"/></rPr></rPrDefault></docDefaults>",
    "<style type=\"paragraph\" xmlns:x=\"urn:x\"><name val=\"Normal\"/><x:extra x:a=\"1\"/></style>",
    "<style type=\"character\"><name val=\"Strong\"/><rPr><b/></rPr></style>",
    "</styles>",
);

/// A relationships part.
const RELATIONSHIPS: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
    "<Relationship Id=\"rId2\" Type=\"x\" Target=\"a&amp;b.xml\" TargetMode=\"External\"/>",
    "</Relationships>",
);

/// A Strict main document part with an unusual prefix for its namespace.
const STRICT: &str = concat!(
    "<s:document xmlns:s=\"http://purl.oclc.org/ooxml/wordprocessingml/main\">",
    "<s:body><s:p><s:r><s:t>one</s:t></s:r></s:p><s:p/></s:body></s:document>",
);

fn read(xml: &str) -> XmlPart {
    XmlPart::parse(Arc::from(xml.as_bytes()), &Limits::default(), &[]).unwrap()
}

fn written(part: &XmlPart) -> String {
    String::from_utf8(part.to_bytes()).unwrap()
}

fn nth(part: &XmlPart, local: &str, index: usize) -> NodeKey {
    let mut found = Vec::new();
    collect(part, part.root_element().unwrap(), local, &mut found);
    found[index]
}

fn collect(part: &XmlPart, key: NodeKey, local: &str, found: &mut Vec<NodeKey>) {
    if part.name(key).is_some_and(|name| name.local == local) {
        found.push(key);
    }
    for child in part.children(key) {
        collect(part, child, local, found);
    }
}

/// Checks that `out` holds `needle`.
fn holds(out: &str, needle: &str) {
    assert!(out.contains(needle), "{needle:?} is not in {out:?}");
}

/// The text of the part that `out` holds, read again.
fn reread_text(out: &str) -> String {
    let document = Document::parse(out.as_bytes(), &Limits::default()).unwrap();
    document.text_content(document.root().unwrap())
}

fn first_text(part: &XmlPart, key: NodeKey) -> NodeKey {
    part.children(key)
        .find(|child| part.text(*child).is_some())
        .unwrap()
}

/// The bytes of `original` with `range` replaced by `new`.
fn spliced(original: &str, range: std::ops::Range<usize>, new: &str) -> String {
    format!(
        "{}{new}{}",
        &original[..range.start],
        &original[range.end..]
    )
}

#[test]
fn writes_each_real_part_as_read_without_edits() {
    for xml in [MAIN, STYLES, RELATIONSHIPS, STRICT] {
        let part = read(xml);
        assert!(!part.is_edited());
        assert_eq!(written(&part), xml);
    }
}

#[test]
fn writes_each_real_part_as_read_after_edits_undone() {
    for xml in [MAIN, STYLES, RELATIONSHIPS, STRICT] {
        let mut part = read(xml);
        let before = part.root().clone();
        let root = part.root_element().unwrap();
        let first = part.child(root, 0).unwrap();
        part.replace_children(root, 0..0, "<!--new-->").unwrap();
        part.set_attribute(root, None, "added", "1").unwrap();
        if part.child_count(first) > 0 {
            part.replace_children(first, 0..1, "").unwrap();
        }
        assert_ne!(written(&part), xml);
        part.restore(before).unwrap();
        assert_eq!(written(&part), xml);
    }
}

#[test]
fn changes_only_the_bytes_of_an_edited_text_node() {
    let mut part = read(MAIN);
    let t = nth(&part, "t", 0);
    let text = first_text(&part, t);
    let span = part.source_span(text).unwrap();
    assert_eq!(&MAIN[span.clone()], "Fish &amp; chips ");
    assert_eq!(part.text(text).unwrap(), "Fish & chips ");
    part.replace_text(text, 0..4, "Cod").unwrap();
    assert_eq!(part.text(text).unwrap(), "Cod & chips ");
    assert_eq!(written(&part), spliced(MAIN, span, "Cod &amp; chips "));
}

#[test]
fn edits_one_original_range_again_and_again() {
    let mut part = read(MAIN);
    let text = first_text(&part, nth(&part, "t", 0));
    let span = part.source_span(text).unwrap();
    let later = nth(&part, "t", 1);
    let later_span = part.source_span(later).unwrap();
    let steps = [
        (5..6, "and", "Fish and chips "),
        (5..8, "&", "Fish & chips "),
        (5..6, "", "Fish  chips "),
        (5..5, "<&>", "Fish <&> chips "),
        (0..15, "", ""),
        (0..0, "x", "x"),
    ];
    let written_steps = [
        "Fish and chips ",
        "Fish &amp; chips ",
        "Fish  chips ",
        "Fish &lt;&amp;&gt; chips ",
        "",
        "x",
    ];
    for ((range, new, text_after), bytes) in steps.into_iter().zip(written_steps) {
        part.replace_text(text, range, new).unwrap();
        assert_eq!(part.text(text).unwrap(), text_after);
        assert_eq!(written(&part), spliced(MAIN, span.clone(), bytes));
        assert_eq!(part.source_span(later), Some(later_span.clone()));
        assert!(written(&part).contains(&MAIN[later_span.clone()]));
    }
}

#[test]
fn keeps_the_spans_of_later_nodes_after_earlier_insertions() {
    let mut part = read(MAIN);
    let body = nth(&part, "body", 0);
    let section = nth(&part, "sectPr", 0);
    let span = part.source_span(section).unwrap();
    for _ in 0..3 {
        part.replace_children(body, 0..0, "<w:p><w:r><w:t>new</w:t></w:r></w:p>")
            .unwrap();
    }
    let text = first_text(&part, nth(&part, "t", 4));
    part.replace_text(text, 0..0, "+").unwrap();
    assert_eq!(part.source_span(section), Some(span.clone()));
    let out = written(&part);
    assert!(out.contains(&MAIN[span]));
    assert_eq!(
        out.matches("<w:p><w:r><w:t>new</w:t></w:r></w:p>").count(),
        3
    );
    assert!(out.starts_with("\u{feff}<?xml"));
}

#[test]
fn keeps_references_and_characters_as_written() {
    let mut part = read(MAIN);
    let unicode = first_text(&part, nth(&part, "t", 1));
    let text = part.text(unicode).unwrap().into_owned();
    assert_eq!(text, "caf\u{e9} e\u{301} \u{1F600} \u{1F600}");
    let at = text.find(' ').unwrap();
    assert_eq!(part.replace_text(unicode, 4..5, ""), Err(Error::OutOfRange));
    assert_eq!(
        part.replace_text(unicode, 99..99, ""),
        Err(Error::OutOfRange)
    );
    part.replace_text(unicode, at..at + 1, "_").unwrap();
    holds(
        &written(&part),
        "<w:t>caf\u{e9}_e\u{301} &#x1F600; \u{1F600}</w:t>",
    );
    part.replace_text(unicode, 0..0, "\r\t\"").unwrap();
    holds(&written(&part), "<w:t>&#13;\t&quot;caf");
    assert_eq!(
        part.replace_text(unicode, 0..0, "\u{1}"),
        Err(Error::NotXmlCharacter('\u{1}'))
    );
}

#[test]
fn keeps_cdata_and_line_ends_as_written() {
    let mut part = read(MAIN);
    let cdata = first_text(&part, nth(&part, "t", 2));
    assert_eq!(part.text(cdata).unwrap(), "a<b <c>\nd");
    part.replace_text(cdata, 1..2, "+").unwrap();
    let out = written(&part);
    holds(
        &out,
        "<w:t><![CDATA[a]]>+<![CDATA[b]]> &lt;c&gt;\r\nd</w:t>",
    );
    holds(&reread_text(&out), "a+b <c>\nd");
}

#[test]
fn keeps_a_lone_carriage_return_a_line_end_before_new_text() {
    let xml = "<a><b>x\r</b><c/></a>";
    let mut part = read(xml);
    let b = nth(&part, "b", 0);
    let text = first_text(&part, b);
    assert_eq!(part.text(text).unwrap(), "x\n");
    part.replace_text(text, 2..2, "\ny").unwrap();
    let out = written(&part);
    let reread = Document::parse(out.as_bytes(), &Limits::default()).unwrap();
    assert_eq!(reread.text_content(reread.root().unwrap()), "x\n\ny");
    let mut part = read("<a>x\r<c/></a>");
    let a = part.root_element().unwrap();
    part.replace_children(a, 1..1, "\nq").unwrap();
    assert_eq!(written(&part), "<a>x&#10;\nq<c/></a>");
    let out = written(&part);
    let reread = Document::parse(out.as_bytes(), &Limits::default()).unwrap();
    assert_eq!(reread.text_content(reread.root().unwrap()), "x\n\nq");
}

#[test]
fn reads_new_xml_with_the_declarations_in_scope_at_its_place() {
    let mut part = read(STYLES);
    let style = nth(&part, "style", 0);
    let keys = part
        .replace_children(
            style,
            0..0,
            "<basedOn val=\"x\"/><x:more/><y:z xmlns:y=\"urn:y\"/>",
        )
        .unwrap();
    assert_eq!(part.name(keys[0]).unwrap().namespace, Some(W));
    assert_eq!(part.name(keys[1]).unwrap().namespace, Some("urn:x"));
    assert_eq!(part.name(keys[2]).unwrap().namespace, Some("urn:y"));
    let other = nth(&part, "style", 1);
    assert_eq!(
        part.replace_children(other, 0..0, "<x:more/>"),
        Err(Error::UndeclaredPrefix("x".to_owned()))
    );
    let out = written(&part);
    holds(
        &out,
        "<style type=\"paragraph\" xmlns:x=\"urn:x\"><basedOn val=\"x\"/><x:more/><y:z xmlns:y=\"urn:y\"/><name",
    );
    let reread = Document::parse(out.as_bytes(), &Limits::default()).unwrap();
    assert_eq!(reread.undeclared_prefixes(), Vec::<String>::new());
}

#[test]
fn reads_producer_prefixes_shadowing_and_the_default_namespace() {
    let xml = concat!(
        "<p:a xmlns:p=\"urn:one\" xmlns=\"urn:default\">",
        "<b xmlns:p=\"urn:two\"><c/></b><d xmlns=\"\"><e/></d></p:a>"
    );
    let mut part = read(xml);
    let c = nth(&part, "c", 0);
    let e = nth(&part, "e", 0);
    let [in_c] = part.replace_children(c, 0..0, "<p:x/>").unwrap()[..] else {
        panic!()
    };
    let [in_e] = part.replace_children(e, 0..0, "<y/>").unwrap()[..] else {
        panic!()
    };
    assert_eq!(part.name(in_c).unwrap().namespace, Some("urn:two"));
    assert_eq!(part.name(in_e).unwrap().namespace, None);
    let root = part.root_element().unwrap();
    let [top] = part.replace_children(root, 0..0, "<p:x/>").unwrap()[..] else {
        panic!()
    };
    assert_eq!(part.name(top).unwrap().namespace, Some("urn:one"));
    let out = written(&part);
    let reread = Document::parse(out.as_bytes(), &Limits::default()).unwrap();
    let new_top = reread.children(reread.root().unwrap())[0];
    assert!(reread.is(new_top, "urn:one", "x"));
}

#[test]
fn reads_a_strict_part_through_its_aliases() {
    let aliases = [(W_STRICT, W)];
    let mut part =
        XmlPart::parse(Arc::from(STRICT.as_bytes()), &Limits::default(), &aliases).unwrap();
    let body = nth(&part, "body", 0);
    assert!(part.is(body, W, "body"));
    let [p] = part
        .replace_children(body, 2..2, "<s:p><s:r><s:t>two</s:t></s:r></s:p>")
        .unwrap()[..]
    else {
        panic!()
    };
    assert!(part.is(p, W, "p"));
    let r = nth(&part, "r", 0);
    part.set_attribute(r, Some(W), "rsidR", "00112233").unwrap();
    let out = written(&part);
    assert!(out.contains("<s:r s:rsidR=\"00112233\">"), "{out}");
    assert!(out.ends_with("<s:p/><s:p><s:r><s:t>two</s:t></s:r></s:p></s:body></s:document>"));
}

#[test]
fn reads_the_namespace_of_a_prefix_as_a_part_as_read_does() {
    let aliases = [(W_STRICT, W)];
    let mut part =
        XmlPart::parse(Arc::from(STRICT.as_bytes()), &Limits::default(), &aliases).unwrap();
    let original = part.original();
    let id = original.root().unwrap();
    let root = part.key(id);
    assert_eq!(part.prefix_namespace(root, "s"), Some(W));
    assert_eq!(
        part.prefix_namespace(root, "s"),
        original.prefix_namespace(id, "s")
    );
    assert_eq!(
        part.prefix_namespace(root, "xml"),
        original.prefix_namespace(id, "xml")
    );
    assert_eq!(part.prefix_namespace(root, "q"), None);
    let body = nth(&part, "body", 0);
    let [p] = part
        .replace_children(body, 0..0, r#"<s:p xmlns:q="urn:q"><s:r/></s:p>"#)
        .unwrap()[..]
    else {
        panic!()
    };
    let r = part.child(p, 0).unwrap();
    assert_eq!(part.prefix_namespace(r, "q"), Some("urn:q"));
    assert_eq!(part.prefix_namespace(r, "s"), Some(W));
    assert_eq!(part.prefix_namespace(root, "q"), None);
}

#[test]
fn moves_a_node_with_the_declarations_that_its_prefixes_need() {
    let xml = concat!(
        "<root xmlns:p=\"urn:one\" xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\">",
        "<from xmlns:q=\"urn:q\" xmlns=\"urn:default\">",
        "<p:item q:a=\"1\" mc:Ignorable=\"q\"><plain/></p:item><kept/></from>",
        "<to xmlns:p=\"urn:two\"><last/></to></root>"
    );
    let mut part = read(xml);
    let item = nth(&part, "item", 0);
    let to = nth(&part, "to", 0);
    let item_bytes = &xml[part.source_span(item).unwrap()];
    part.move_node(item, to, 0).unwrap();
    assert_eq!(part.parent(item), Some(to));
    let out = written(&part);
    let carried = item_bytes.replacen(
        "mc:Ignorable=\"q\"",
        "mc:Ignorable=\"q\" xmlns:p=\"urn:one\" xmlns:q=\"urn:q\" xmlns=\"urn:default\"",
        1,
    );
    assert_eq!(
        out,
        xml.replace(item_bytes, "").replace(
            "<to xmlns:p=\"urn:two\">",
            &format!("<to xmlns:p=\"urn:two\">{carried}")
        )
    );
    let reread = Document::parse(out.as_bytes(), &Limits::default()).unwrap();
    let to_node = reread.children(reread.root().unwrap())[1];
    let moved = reread.children(to_node)[0];
    assert!(reread.is(moved, "urn:one", "item"));
    assert!(reread.is(reread.children(moved)[0], "urn:default", "plain"));
    assert_eq!(reread.attribute(moved, Some("urn:q"), "a"), Some("1"));
}

#[test]
fn moves_an_unprefixed_node_out_of_a_default_namespace() {
    let xml = "<a><b><c/></b><d xmlns=\"urn:d\"/></a>";
    let mut part = read(xml);
    let c = nth(&part, "c", 0);
    let d = nth(&part, "d", 0);
    part.move_node(c, d, 0).unwrap();
    assert_eq!(
        written(&part),
        "<a><b></b><d xmlns=\"urn:d\"><c xmlns=\"\"/></d></a>"
    );
    assert_eq!(part.move_node(d, d, 0), Err(Error::MoveIntoItself));
    let a = part.root_element().unwrap();
    assert_eq!(part.move_node(a, d, 0), Err(Error::NoSuchNode));
    assert_eq!(part.move_node(c, a, 9), Err(Error::OutOfRange));
}

#[test]
fn changes_attributes_in_place_of_their_bytes() {
    let mut part = read(MAIN);
    let jc = nth(&part, "jc", 0);
    part.set_attribute(jc, Some(W), "val", "it's").unwrap();
    let paragraph = nth(&part, "p", 0);
    part.remove_attribute(paragraph, Some(W), "rsidR").unwrap();
    let bold = nth(&part, "b", 0);
    part.set_attribute(bold, Some(W), "val", "0").unwrap();
    part.set_attribute(bold, None, "plain", "a\"b").unwrap();
    assert_eq!(part.attribute(jc, Some(W), "val"), Some("it's"));
    assert_eq!(part.attribute(paragraph, Some(W), "rsidR"), None);
    assert_eq!(part.attributes(bold).len(), 2);
    let out = written(&part);
    holds(&out, "<w:jc w:val='it&apos;s'/>");
    holds(&out, "<w:p w14:paraId=\"1A2B3C4D\"><w:pPr>");
    holds(&out, "<w:b w:val=\"0\" plain=\"a&quot;b\"/>");
}

#[test]
fn refuses_attribute_edits_that_xml_cannot_write() {
    let mut part = read(MAIN);
    let bold = nth(&part, "b", 0);
    assert_eq!(
        part.set_attribute(bold, Some("urn:nowhere"), "x", "1"),
        Err(Error::UnboundNamespace("urn:nowhere".to_owned()))
    );
    assert_eq!(
        part.set_attribute(bold, None, "xmlns", "urn:x"),
        Err(Error::NamespaceDeclaration)
    );
    assert!(matches!(
        part.set_attribute(bold, None, "1x", "1"),
        Err(Error::Syntax(_))
    ));
    assert_eq!(
        part.set_attribute(bold, None, "x", "\u{fffe}"),
        Err(Error::NotXmlCharacter('\u{fffe}'))
    );
    assert!(!part.is_edited());
}

#[test]
fn writes_an_empty_element_with_tags_once_it_holds_children() {
    let mut part = read(MAIN);
    let pict = nth(&part, "pict", 0);
    part.replace_children(pict, 0..0, "<w:r/>").unwrap();
    part.set_attribute(pict, None, "x", "1").unwrap();
    assert!(written(&part).contains("<w:pict x=\"1\"><w:r/></w:pict>"));
    part.replace_children(pict, 0..1, "").unwrap();
    assert!(written(&part).contains("<w:pict x=\"1\"/>"));
}

#[test]
fn keeps_earlier_versions_as_they_were() {
    let mut part = read(MAIN);
    let original = part.clone();
    let text = first_text(&part, nth(&part, "t", 0));
    part.replace_text(text, 0..0, "A ").unwrap();
    let first = part.clone();
    let after_first = written(&part);
    part.replace_text(text, 0..0, "B ").unwrap();
    let body = nth(&part, "body", 0);
    part.replace_children(body, 0..1, "").unwrap();
    assert_eq!(written(&original), MAIN);
    assert_eq!(written(&first), after_first);
    assert_eq!(first.text(text).unwrap(), "A Fish & chips ");
    assert_eq!(part.parent(text), first.parent(text));
    part.restore(first.root().clone()).unwrap();
    assert_eq!(written(&part), after_first);
    let other = XmlPart::parse(Arc::from(MAIN.as_bytes()), &Limits::default(), &[]).unwrap();
    assert_eq!(part.restore(other.root().clone()), Err(Error::OtherPart));
}

#[test]
fn copies_only_the_path_to_an_edited_text_node() {
    let xml = format!(
        "<w:document xmlns:w=\"{W}\"><w:body>{}</w:body></w:document>",
        "<w:p><w:r><w:t>x</w:t></w:r></w:p>".repeat(10_000)
    );
    let mut part = read(&xml);
    let body = nth(&part, "body", 0);
    let text = first_text(&part, nth(&part, "t", 5_000));
    assert!(part.root().entries.is_empty());
    part.replace_text(text, 1..1, "y").unwrap();
    let edit = part.view(body).unwrap();
    assert!(edit.changed);
    assert!(
        edit.element_edit().is_none(),
        "the body keeps its source's children"
    );
    let copy = part.root().clone();
    assert!(copy.entries.shares_top_with(&part.root().entries));
    let p = part.child(body, 7_000).unwrap();
    part.replace_children(body, 7_000..7_000, "<w:p/>").unwrap();
    assert_eq!(part.child(body, 7_001), Some(p));
    assert_eq!(part.child_count(body), 10_001);
    assert!(written(&part).contains("<w:t>xy</w:t>"));
}

#[test]
fn keeps_the_limits_across_edits() {
    let limits = Limits {
        max_depth: 4,
        max_nodes: 8,
    };
    let mut part = XmlPart::parse(Arc::from(&b"<a><b><c/></b></a>"[..]), &limits, &[]).unwrap();
    let root = part.root_element().unwrap();
    let inner = nth(&part, "c", 0);
    assert_eq!(
        part.replace_children(inner, 0..0, "<d><e><f/></e></d>"),
        Err(Error::TooDeep)
    );
    part.replace_children(inner, 0..0, "<d><e/></d>").unwrap();
    let deepest = nth(&part, "e", 0);
    assert_eq!(
        part.replace_children(deepest, 0..0, "x"),
        Err(Error::TooDeep)
    );
    part.replace_children(root, 1..1, "<f/><g/>").unwrap();
    assert_eq!(
        part.replace_children(root, 0..0, "<h/><i/>"),
        Err(Error::TooManyNodes)
    );
    part.replace_children(root, 1..3, "").unwrap();
    part.replace_children(root, 0..0, "<h/><i/>").unwrap();
    let [outer, moved, target] = ["b", "d", "h"].map(|local| nth(&part, local, 0));
    assert_eq!(part.move_node(outer, target, 0), Err(Error::TooDeep));
    part.move_node(moved, target, 0).unwrap();
    let out = part.to_bytes();
    assert_eq!(
        String::from_utf8_lossy(&out),
        "<a><h><d><e/></d></h><i/><b><c/></b></a>"
    );
    assert!(Document::parse(&out, &limits).is_ok());
}

/// Checks that the nodes of `made`, from `id` down, have the keys of the nodes of the part as
/// read, from `original` down.
fn check_keys(part: &XmlPart, made: &Document, id: NodeId, original: NodeId) {
    assert_eq!(made.key(id), Some(part.key(original)));
    let (children, originals) = (made.children(id), part.original().children(original));
    assert_eq!(children.len(), originals.len());
    for (child, original_child) in children.iter().zip(originals) {
        check_keys(part, made, *child, *original_child);
    }
}

/// Checks that the document of the node `id` of the part as read holds it as written, with
/// the declarations in scope at it, its keys and no spans.
fn check_document_of(part: &XmlPart, id: NodeId) {
    let original = part.original();
    let made = part.document_of(part.key(id)).unwrap();
    let [top] = made.top[..] else {
        panic!("{:?}", made.top)
    };
    assert!(
        made.same_tree(top, (original, id), Equality::AsWritten),
        "{id:?}"
    );
    check_keys(part, &made, top, id);
    assert_eq!(
        made.namespaces_in_scope(top),
        original.namespaces_in_scope(id)
    );
    assert_eq!(made.span(top), Err(Error::NoSpans));
    assert_eq!(made.start_tag_span(top), Err(Error::NoSpans));
}

#[test]
fn makes_each_node_of_real_parts_a_document_as_written() {
    let aliases = [(W_STRICT, W)];
    for (xml, aliases) in [
        (MAIN, &[][..]),
        (STYLES, &[]),
        (RELATIONSHIPS, &[]),
        (STRICT, &aliases),
    ] {
        let part = XmlPart::parse(Arc::from(xml.as_bytes()), &Limits::default(), aliases).unwrap();
        let count = part.original().nodes.len();
        for index in 0..count {
            check_document_of(&part, NodeId(u32::try_from(index).unwrap()));
        }
    }
}

#[test]
fn finds_each_element_of_the_part_as_read_by_its_first_byte() {
    let part = read(MAIN);
    let original = part.original();
    let mut elements = 0;
    for index in 0..original.nodes.len() {
        let id = NodeId(u32::try_from(index).unwrap());
        let start = original.span(id).unwrap().start;
        let found = part.key_at(start);
        match original.kind(id) {
            Some(NodeKind::Element(_)) => {
                elements += 1;
                assert_eq!(found, Some(part.key(id)));
            }
            _ => assert_eq!(found, None),
        }
    }
    assert!(elements > 20, "{elements}");
    assert_eq!(part.key_at(MAIN.len()), None);
}

#[test]
fn makes_a_document_of_an_edited_node_as_its_version_holds_it() {
    let mut part = read(MAIN);
    let paragraph = nth(&part, "p", 0);
    let text = first_text(&part, nth(&part, "t", 0));
    part.replace_text(text, 0..4, "Cod").unwrap();
    part.set_attribute(nth(&part, "jc", 0), Some(W), "val", "right")
        .unwrap();
    let [run] = part
        .replace_children(paragraph, 1..1, "<w:r><w:t>new</w:t></w:r>")
        .unwrap()[..]
    else {
        panic!()
    };
    let made = part.document_of(paragraph).unwrap();
    let top = made.root().unwrap();
    let bytes = written(&part);
    let reread = Document::parse(bytes.as_bytes(), &Limits::default()).unwrap();
    let body = reread.children(reread.root().unwrap())[0];
    let p = reread.children(body)[0];
    assert!(made.same_tree(top, (&reread, p), Equality::AsWritten));
    assert_eq!(made.key(top), Some(paragraph));
    let new_run = made.children(top)[1];
    assert_eq!(made.key(new_run), Some(run));
    assert_eq!(
        made.text_content(top),
        "newCod & chips caf\u{e9} e\u{301} \u{1F600} \u{1F600}"
    );
}

#[test]
fn makes_a_document_of_a_moved_node_with_its_carried_declarations_in_scope() {
    let xml = concat!(
        "<root xmlns:p=\"urn:one\">",
        "<from xmlns=\"urn:default\"><p:item><plain/></p:item></from>",
        "<to xmlns:p=\"urn:two\"><last/></to></root>"
    );
    let mut part = read(xml);
    let item = nth(&part, "item", 0);
    part.move_node(item, nth(&part, "to", 0), 0).unwrap();
    let made = part.document_of(item).unwrap();
    let top = made.root().unwrap();
    assert!(made.is(top, "urn:one", "item"));
    assert!(made.is(made.children(top)[0], "urn:default", "plain"));
    let bytes = written(&part);
    let reread = Document::parse(bytes.as_bytes(), &Limits::default()).unwrap();
    let to_node = reread.children(reread.root().unwrap())[1];
    let moved = reread.children(to_node)[0];
    assert!(
        made.same_tree(top, (&reread, moved), Equality::AsWritten),
        "{bytes}"
    );
    check_scope(&part, item, &made);
    let plain = nth(&part, "plain", 0);
    let made_plain = part.document_of(plain).map(|doc| doc.key(NodeId(0)));
    assert_eq!(made_plain, Ok(Some(plain)));
}

/// Checks that the document `made` of the node `item` of `part` has the namespaces in scope at
/// its top that the part has at the node, and no undeclared prefix.
fn check_scope(part: &XmlPart, item: NodeKey, made: &Document) {
    let top = made.root().unwrap();
    assert_eq!(made.prefix_namespace(top, "p"), Some("urn:one"));
    assert_eq!(made.prefix_namespace(top, ""), Some("urn:default"));
    let mut in_scope = made.namespaces_in_scope(top);
    in_scope.sort();
    let mut expected = part.namespaces_in_scope(item);
    expected.sort();
    assert_eq!(in_scope, expected);
    assert_eq!(made.undeclared_prefixes(), Vec::<String>::new());
}

/// Checks that `made` is the element `list` with the children `chosen`, as
/// `makes_a_document_of_chosen_children_with_nodes_from_other_places` made them.
fn check_chosen(made: &Document, list: NodeKey, chosen: &[NodeKey; 3]) {
    let top = made.root().unwrap();
    assert_eq!(made.key(top), Some(list));
    assert_eq!(made.attribute(top, None, "a"), Some("1"));
    let children = made.children(top);
    let keys: Vec<_> = children.iter().map(|child| made.key(*child)).collect();
    assert_eq!(keys, chosen.map(Some));
    assert_eq!(made.text_content(top), "u");
    assert!(made.is(children[1], "urn:one", "x"));
    assert!(made.is(children[2], "urn:q", "kept"));
    assert_eq!(made.undeclared_prefixes(), Vec::<String>::new());
}

#[test]
fn makes_a_document_of_chosen_children_with_nodes_from_other_places() {
    let xml = concat!(
        "<root xmlns:p=\"urn:one\"><list a=\"1\"><p:x/><y>t</y><z/></list>",
        "<far xmlns:q=\"urn:q\"><q:kept/></far></root>"
    );
    let mut part = read(xml);
    let list = nth(&part, "list", 0);
    let text = first_text(&part, nth(&part, "y", 0));
    part.replace_text(text, 0..1, "u").unwrap();
    let chosen = [
        nth(&part, "y", 0),
        nth(&part, "x", 0),
        nth(&part, "kept", 0),
    ];
    let made = part.document_of_children(list, &chosen).unwrap();
    check_chosen(&made, list, &chosen);
    let root = part.root_element().unwrap();
    part.replace_children(root, 1..2, "").unwrap();
    let refused = part.document_of_children(list, &chosen).map(|_| ());
    assert_eq!(refused, Err(Error::NoSuchNode));
}

#[test]
fn refuses_a_document_of_a_removed_node() {
    let mut part = read("<a><b/><c/></a>");
    let b = nth(&part, "b", 0);
    let root = part.root_element().unwrap();
    part.replace_children(root, 0..1, "").unwrap();
    assert_eq!(part.document_of(b).map(|_| ()), Err(Error::NoSuchNode));
    assert!(part.document_of(root).is_ok());
}

#[test]
fn copies_a_node_deep_or_shallow_with_the_declarations_that_it_needs() {
    let xml = concat!(
        "<root xmlns:p=\"urn:one\"><from xmlns=\"urn:default\" xmlns:q=\"urn:q\">",
        "<p:item q:a=\"1\" b='2'><plain>t&amp;u</plain></p:item></from>",
        "<to xmlns:p=\"urn:two\"><last/></to></root>"
    );
    let mut part = read(xml);
    let item = nth(&part, "item", 0);
    let from = nth(&part, "from", 0);
    let to = nth(&part, "to", 0);
    // A deep copy beside the node keeps its bytes as written.
    let beside = part.copy_node(item, true, from, 1).unwrap();
    assert_ne!(beside, item);
    let item_bytes = &xml[part.source_span(item).unwrap()];
    holds(&written(&part), &format!("{item_bytes}{item_bytes}"));
    // A shallow copy at another place carries the declarations of the prefixes that it uses.
    let shallow = part.copy_node(item, false, to, 0).unwrap();
    assert_eq!(part.child_count(shallow), 0);
    let out = written(&part);
    holds(
        &out,
        "<to xmlns:p=\"urn:two\"><p:item xmlns:p=\"urn:one\" xmlns:q=\"urn:q\" xmlns=\"urn:default\" q:a=\"1\" b='2'></p:item><last/>",
    );
    let reread = Document::parse(out.as_bytes(), &Limits::default()).unwrap();
    let to_node = reread.children(reread.root().unwrap())[1];
    let copied = reread.children(to_node)[0];
    assert!(reread.is(copied, "urn:one", "item"));
    assert_eq!(reread.attribute(copied, Some("urn:q"), "a"), Some("1"));
    // Each copy is a node of its own: an edit of the copy leaves the node as it was.
    let text = first_text(&part, part.children(beside).next().unwrap());
    part.replace_text(text, 0..1, "X").unwrap();
    assert_eq!(
        part.text(first_text(&part, part.children(item).next().unwrap()))
            .as_deref(),
        Some("t&u")
    );
    assert_eq!(part.copy_node(item, true, to, 9), Err(Error::OutOfRange));
    let root = part.root_element().unwrap();
    assert_eq!(part.copy_node(root, true, to, 0), Err(Error::NoSuchNode));
}

#[test]
fn copies_an_element_with_edited_attributes_as_its_version_holds_it() {
    let mut part = read("<a><b x=\"1\" y=\"2\"/><c/></a>");
    let b = nth(&part, "b", 0);
    let a = part.root_element().unwrap();
    part.set_attribute(b, None, "x", "9").unwrap();
    part.remove_attribute(b, None, "y").unwrap();
    part.copy_node(b, false, a, 2).unwrap();
    assert_eq!(written(&part), "<a><b x=\"9\"/><c/><b x=\"9\"/></a>");
}

#[test]
fn names_an_element_of_a_namespace_with_the_prefix_that_binds_it() {
    let part = read(concat!(
        "<w:root xmlns:w=\"urn:w\" xmlns=\"urn:d\"><inner xmlns:w=\"urn:other\" xmlns:v=\"urn:w\"/>",
        "</w:root>"
    ));
    let root = part.root_element().unwrap();
    let inner = nth(&part, "inner", 0);
    assert_eq!(
        part.qualified_name(root, "urn:w", "t").as_deref(),
        Some("w:t")
    );
    assert_eq!(
        part.qualified_name(root, "urn:d", "t").as_deref(),
        Some("t")
    );
    // An inner declaration shadows the outer binding of a prefix.
    assert_eq!(
        part.qualified_name(inner, "urn:w", "t").as_deref(),
        Some("v:t")
    );
    assert_eq!(part.qualified_name(inner, "urn:none", "t"), None);
}

#[test]
fn adds_an_attribute_of_the_xml_namespace_with_its_own_prefix() {
    let mut part = read("<a><t>x</t></a>");
    let t = nth(&part, "t", 0);
    part.set_attribute(t, Some(XML), "space", "preserve")
        .unwrap();
    assert_eq!(written(&part), "<a><t xml:space=\"preserve\">x</t></a>");
}

#[test]
fn writes_one_node_as_the_whole_part_writes_it() {
    let mut part = read(MAIN);
    let paragraph = nth(&part, "p", 0);
    let span = part.source_span(paragraph).unwrap();
    let own = |part: &XmlPart| String::from_utf8(part.node_bytes(paragraph)).unwrap();
    assert_eq!(own(&part), &MAIN[span.clone()]);
    let text = first_text(&part, nth(&part, "t", 0));
    part.replace_text(text, 0..4, "Cod").unwrap();
    let edited = own(&part);
    holds(&edited, "Cod &amp; chips ");
    let whole = written(&part);
    assert_eq!(&whole[..span.start], &MAIN[..span.start]);
    assert!(whole[span.start..].starts_with(&edited));
}

#[test]
fn writes_a_strict_part_in_its_own_namespaces_after_edits() {
    let aliases = [(W_STRICT, W)];
    let mut part =
        XmlPart::parse(Arc::from(STRICT.as_bytes()), &Limits::default(), &aliases).unwrap();
    let body = nth(&part, "body", 0);
    let name = part.qualified_name(body, W, "p").unwrap();
    assert_eq!(name, "s:p");
    let [paragraph] = part
        .replace_children(body, 0..0, &format!("<{name}/>"))
        .unwrap()[..]
    else {
        panic!()
    };
    part.set_attribute(paragraph, Some(W), "rsidR", "00AB12CD")
        .unwrap();
    let out = written(&part);
    holds(
        &out,
        &format!("<s:document xmlns:s=\"{W_STRICT}\"><s:body>"),
    );
    holds(&out, "<s:body><s:p s:rsidR=\"00AB12CD\"/><s:p><s:r>");
    assert!(!out.contains(W), "{out}");
    let made = part.document_of(body).unwrap();
    let top = made.root().unwrap();
    assert!(made.is(top, W, "body"));
    assert_eq!(made.prefix_namespace(top, "s"), Some(W));
}

#[test]
fn keeps_comments_and_processing_instructions_beside_edits() {
    let mut part = read(MAIN);
    let body = nth(&part, "body", 0);
    let count = part.child_count(body);
    part.replace_children(body, count - 1..count - 1, "<w:p/>")
        .unwrap();
    let first = nth(&part, "p", 0);
    part.replace_children(first, 0..0, "<!-- new -->").unwrap();
    let out = written(&part);
    holds(&out, "<!-- a comment --><?pi data?><w:p/><w:sectPr>");
    holds(
        &out,
        "<w:p w14:paraId=\"1A2B3C4D\" w:rsidR=\"00AB12CD\"><!-- new --><w:pPr>",
    );
    let made = part.document_of(body).unwrap();
    let others: Vec<&str> = made
        .children(made.root().unwrap())
        .iter()
        .filter_map(|&id| match made.kind(id) {
            Some(NodeKind::Other(text)) => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(others, ["<!-- a comment -->", ""]);
}

#[test]
fn keeps_preserved_space_on_text_edits() {
    let mut part = read(MAIN);
    let preserved = nth(&part, "t", 0);
    let text = first_text(&part, preserved);
    part.replace_text(text, 0..0, "  ").unwrap();
    let out = written(&part);
    holds(
        &out,
        "<w:t xml:space=\"preserve\">  Fish &amp; chips </w:t>",
    );
    assert_eq!(
        part.attribute(preserved, Some(XML), "space"),
        Some("preserve")
    );
    let made = part.document_of(preserved).unwrap();
    let top = made.root().unwrap();
    assert_eq!(made.attribute(top, Some(XML), "space"), Some("preserve"));
    assert_eq!(made.text_content(top), "  Fish & chips ");
}

#[test]
fn writes_markup_in_text_and_values_as_characters_and_keeps_outer_declarations() {
    let mut part = read(MAIN);
    let text = first_text(&part, nth(&part, "t", 0));
    let injected = "</w:t><w:t xmlns:w=\"urn:evil\">x";
    part.replace_text(text, 0..0, injected).unwrap();
    let jc = nth(&part, "jc", 0);
    part.set_attribute(jc, Some(W), "val", "\"/><w:evil xmlns:w=\"urn:evil\"")
        .unwrap();
    let body = nth(&part, "body", 0);
    part.replace_children(body, 0..0, "<w:p xmlns:w=\"urn:other\"><w:r/></w:p><w:p/>")
        .unwrap();
    let out = written(&part);
    let reread = Document::parse(out.as_bytes(), &Limits::default()).unwrap();
    let root = reread.root().unwrap();
    let body = reread.child(root, W, "body").unwrap();
    let blocks = reread.child_elements(body).collect::<Vec<_>>();
    assert!(reread.is(blocks[0], "urn:other", "p"));
    assert!(reread.is(blocks[1], W, "p"));
    assert!(reread.is(blocks[2], W, "p"));
    let t = reread
        .child(reread.child(blocks[2], W, "r").unwrap(), W, "t")
        .unwrap();
    assert_eq!(reread.text_content(t), format!("{injected}Fish & chips "));
    let jc = reread
        .child(reread.child(blocks[2], W, "pPr").unwrap(), W, "jc")
        .unwrap();
    assert_eq!(
        reread.attribute(jc, Some(W), "val"),
        Some("\"/><w:evil xmlns:w=\"urn:evil\"")
    );
    assert_eq!(reread.prefix_namespace(root, "w"), Some(W));
}
