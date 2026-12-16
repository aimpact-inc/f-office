use std::sync::Arc;

use f_office_xml::{Limits, NodeId, NodeKey, XmlPart};

use super::text::{TrackedUnit, tracked_text};
use super::{RevisionStamp, TrackFault, mark_deleted_paragraph, mark_tracked_row};
use crate::ns::W;
use crate::source_tree::{MarkupTree, SourceTree, Written};
use crate::text_source::{Changes, PlacedCut, Walk};

const DOCUMENT: &str = concat!(
    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>One two</w:t></w:r>"#,
    r#"<w:ins w:id="7" w:author="Ada" w:date="2026-01-01T00:00:00Z"><w:r><w:t xml:space="preserve"> three four</w:t></w:r></w:ins>"#,
    r#"<w:br/><w:hyperlink r:id="rId1" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:r><w:t>five</w:t></w:r></w:hyperlink></w:p>"#,
    r#"<w:tbl><w:tblGrid/><w:tr><w:tc><w:p><w:r><w:t>six</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    r#"</w:body></w:document>"#,
);

const STAMP: RevisionStamp<'static> = RevisionStamp {
    author: "Bea",
    date: None,
};

fn part() -> XmlPart {
    XmlPart::parse(Arc::from(DOCUMENT.as_bytes()), &Limits::default(), &[]).unwrap()
}

/// The child element `w:local` of `node` that comes `nth`, from 0.
fn nth<T: SourceTree>(tree: &T, node: T::Node, local: &str, nth: usize) -> T::Node {
    tree.element_children(node)
        .filter(|&child| tree.is(child, W, local))
        .nth(nth)
        .unwrap()
}

/// The body of `tree`, whose root is `root`.
fn body<T: SourceTree>(tree: &T, root: T::Node) -> T::Node {
    nth(tree, root, "body", 0)
}

/// IDs from 100 up.
fn ids() -> impl FnMut() -> Result<i64, TrackFault> {
    let mut next = 100;
    move || {
        next += 1;
        Ok(next)
    }
}

#[test]
fn marks_a_paragraph_deleted_alike_on_the_editable_part_and_on_its_bytes() {
    let part = part();
    let root = part.root_element().unwrap();
    let paragraph = nth(&part, body(&part, root), "p", 0);
    let from_part = mark_deleted_paragraph(&part, paragraph, STAMP, &mut ids(), 0).unwrap();
    let written = Written {
        doc: part.original(),
        bytes: DOCUMENT.as_bytes(),
    };
    let doc_root = part.original().root().unwrap();
    let doc_paragraph = nth(&written, body(&written, doc_root), "p", 0);
    let from_bytes = mark_deleted_paragraph(&written, doc_paragraph, STAMP, &mut ids(), 0).unwrap();
    assert_eq!(from_part, from_bytes);
    assert_eq!(
        from_part,
        concat!(
            r#"<w:p><w:pPr><w:jc w:val="center"/><w:rPr><w:del w:id="101" w:author="Bea"/></w:rPr></w:pPr>"#,
            r#"<w:del w:id="102" w:author="Bea"><w:r><w:rPr><w:b/></w:rPr><w:delText>One two</w:delText></w:r></w:del>"#,
            r#"<w:ins w:id="7" w:author="Ada" w:date="2026-01-01T00:00:00Z"><w:del w:id="103" w:author="Bea"><w:r><w:delText xml:space="preserve"> three four</w:delText></w:r></w:del></w:ins>"#,
            r#"<w:del w:id="104" w:author="Bea"><w:r><w:br/></w:r></w:del>"#,
            r#"<w:hyperlink r:id="rId1" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:del w:id="105" w:author="Bea"><w:r><w:delText>five</w:delText></w:r></w:del></w:hyperlink></w:p>"#,
        )
    );
}

#[test]
fn marks_a_row_deleted_alike_on_the_editable_part_and_on_its_bytes() {
    let part = part();
    let root = part.root_element().unwrap();
    let table = nth(&part, body(&part, root), "tbl", 0);
    let row = nth(&part, table, "tr", 0);
    let from_part = mark_tracked_row(&part, row, "del", STAMP, &mut ids(), 0).unwrap();
    let written = Written {
        doc: part.original(),
        bytes: DOCUMENT.as_bytes(),
    };
    let doc_table = nth(
        &written,
        body(&written, part.original().root().unwrap()),
        "tbl",
        0,
    );
    let doc_row = nth(&written, doc_table, "tr", 0);
    let from_bytes = mark_tracked_row(&written, doc_row, "del", STAMP, &mut ids(), 0).unwrap();
    assert_eq!(from_part, from_bytes);
    assert_eq!(
        from_part,
        concat!(
            r#"<w:tr><w:trPr><w:del w:id="101" w:author="Bea"/></w:trPr><w:tc><w:p>"#,
            r#"<w:del w:id="102" w:author="Bea"><w:r><w:delText>six</w:delText></w:r></w:del></w:p></w:tc></w:tr>"#,
        )
    );
}

/// The tracked replace of `find` with `with` in the first paragraph of `tree`.
fn replaced<T: MarkupTree>(
    tree: &T,
    paragraph: T::Node,
    (find, with): (&str, &str),
) -> Vec<TrackedUnit<T::Node>> {
    let walk = Walk::of(tree, paragraph, false, Changes::Accepted);
    let start = walk.text.find(find).unwrap();
    let range = start..start + find.len();
    let touched: Vec<usize> = (walk.pieces.iter().enumerate())
        .filter(|(_, piece)| piece.start < range.end && range.start < piece.end())
        .map(|(index, _)| index)
        .collect();
    let placed = [PlacedCut {
        range,
        piece: touched[0],
        last_piece: touched[touched.len() - 1],
        order: 2,
        edit: 0,
        with,
    }];
    let mut check = |_, _: &str| Ok::<(), TrackFault>(());
    tracked_text(tree, "w", (&walk, &placed), STAMP, &mut ids(), &mut check)
        .map_err(|fault| fault.fault)
        .unwrap()
}

#[test]
fn tracks_a_replace_inside_an_insertion_of_another_author_alike_on_both() {
    let part = part();
    let root = part.root_element().unwrap();
    let paragraph = nth(&part, body(&part, root), "p", 0);
    let from_part = replaced(&part, paragraph, ("three", "3"));
    let written = Written {
        doc: part.original(),
        bytes: DOCUMENT.as_bytes(),
    };
    let doc_paragraph = nth(
        &written,
        body(&written, part.original().root().unwrap()),
        "p",
        0,
    );
    let from_bytes = replaced(&written, doc_paragraph, ("three", "3"));
    let markup = |units: &[TrackedUnit<NodeKey>]| {
        units
            .iter()
            .map(|unit| unit.xml.clone())
            .collect::<Vec<_>>()
    };
    let written_markup = |units: &[TrackedUnit<NodeId>]| {
        units
            .iter()
            .map(|unit| unit.xml.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(markup(&from_part), written_markup(&from_bytes));
    assert_eq!(
        markup(&from_part),
        [concat!(
            r#"<w:ins w:id="7" w:author="Ada" w:date="2026-01-01T00:00:00Z"><w:r><w:t xml:space="preserve"> </w:t></w:r>"#,
            r#"<w:del w:id="101" w:author="Bea"><w:r><w:delText>three</w:delText></w:r></w:del></w:ins>"#,
            r#"<w:ins w:id="102" w:author="Bea"><w:r><w:t>3</w:t></w:r></w:ins>"#,
            r#"<w:ins w:id="103" w:author="Ada" w:date="2026-01-01T00:00:00Z"><w:r><w:t xml:space="preserve"> four</w:t></w:r></w:ins>"#,
        )]
    );
}
