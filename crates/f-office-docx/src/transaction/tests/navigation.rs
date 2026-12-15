//! Tests of the moves of an editor through the source: the order of places, the paragraph
//! before and after one in its container, the cells of a table in the order of the Tab key with
//! the text and the place of each, what a paragraph's own properties say of its list and its
//! indents, and the queries of a place or a range, which agree with the list of every paragraph
//! of the body.

use std::cmp::Ordering;

use f_office_xml::NodeKey;

use super::super::{EditPosition, EditRange, FirstLine, ListPlace, Refusal, SourceDocument};
use super::{at, merge, source, split};
use crate::ns::W;
use crate::text_source::Affinity;

/// A body of a paragraph, a table of two rows of two cells, the first cell with two
/// paragraphs, and a paragraph after the table.
const BODY: &str = concat!(
    "<w:p><w:r><w:t>before</w:t></w:r></w:p>",
    "<w:tbl><w:tr>",
    "<w:tc><w:p><w:r><w:t>a1</w:t></w:r></w:p><w:p><w:r><w:t>a2</w:t></w:r></w:p></w:tc>",
    "<w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc>",
    "</w:tr><w:tr>",
    "<w:tc><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc>",
    "<w:tc><w:p><w:r><w:t>d</w:t></w:r></w:p></w:tc>",
    "</w:tr></w:tbl>",
    "<w:p><w:r><w:t>after</w:t></w:r></w:p>",
);

#[test]
fn places_take_the_order_of_their_paragraphs_then_their_bytes_then_their_sides() {
    let source = source(BODY);
    let paragraphs = source.paragraphs();
    assert_eq!(paragraphs.len(), 7);
    let first = at(paragraphs[0], 4, Affinity::After);
    let later = at(paragraphs[1], 0, Affinity::Before);
    assert_eq!(source.order(first, later), Ordering::Less);
    assert_eq!(source.order(later, first), Ordering::Greater);
    let before = at(paragraphs[0], 2, Affinity::Before);
    let after = at(paragraphs[0], 2, Affinity::After);
    assert_eq!(source.order(before, after), Ordering::Less);
    assert_eq!(source.order(after, after), Ordering::Equal);
    assert_eq!(
        source.range_between(later, first),
        EditRange::new(first, later)
    );
}

#[test]
fn the_paragraph_before_and_after_stay_in_their_container() {
    let source = source(BODY);
    let p = source.paragraphs();
    assert_eq!(source.paragraph_before(p[0]), None);
    // The table's first paragraph follows in reading order, in another container.
    assert_eq!(source.paragraph_after(p[0]), None);
    assert_eq!(source.paragraph_before(p[2]), Some(p[1]));
    assert_eq!(source.paragraph_after(p[1]), Some(p[2]));
    assert_eq!(source.paragraph_after(p[2]), None);
    assert_eq!(source.paragraph_before(p[3]), None);
    assert_eq!(source.paragraph_before(p[6]), None);
}

#[test]
fn the_cells_follow_the_rows() {
    let source = source(BODY);
    let paragraphs = source.paragraphs();
    let cells: Vec<_> = paragraphs[1..6]
        .iter()
        .filter_map(|own| source.cell_of(*own))
        .collect();
    assert_eq!(cells[1], cells[0]);
    let (first, second, third, last) = (cells[0], cells[2], cells[3], cells[4]);
    assert_eq!(source.next_cell(first), Some(second));
    assert_eq!(source.next_cell(second), Some(third));
    assert_eq!(source.next_cell(last), None);
    assert_eq!(source.previous_cell(third), Some(second));
    assert_eq!(source.previous_cell(first), None);
    assert_eq!(source.cell_of(paragraphs[0]), None);
}

#[test]
fn a_cell_has_its_table_and_its_place_in_it() {
    let source = source(BODY);
    let paragraphs = source.paragraphs();
    let cell = |at: usize| source.cell_of(paragraphs[at]).unwrap();
    let table = source.table_of(cell(1)).unwrap();
    assert!(source.main().is(table, crate::ns::W, "tbl"));
    assert_eq!(source.table_of(cell(5)), Some(table));
    assert_eq!(source.table_of(paragraphs[0]), None);
    let places: Vec<_> = [1, 3, 4, 5]
        .into_iter()
        .map(|at| source.cell_index(cell(at)))
        .collect();
    assert_eq!(
        places,
        [Some((0, 0)), Some((0, 1)), Some((1, 0)), Some((1, 1))]
    );
    assert_eq!(source.cell_index(table), None);
}

#[test]
fn a_cell_and_the_body_give_their_whole_text() {
    let source = source(BODY);
    let paragraphs = source.paragraphs();
    let cell = source.cell_of(paragraphs[1]).unwrap();
    assert_eq!(
        source.cell_contents(cell),
        Some(EditRange::new(
            EditPosition::new(paragraphs[1], 0, Affinity::After),
            EditPosition::new(paragraphs[2], 2, Affinity::Before),
        ))
    );
    assert_eq!(source.start(), Some(at(paragraphs[0], 0, Affinity::After)));
    assert_eq!(
        source.whole(),
        Some(EditRange::new(
            at(paragraphs[0], 0, Affinity::After),
            at(paragraphs[6], 5, Affinity::Before)
        ))
    );
}

#[test]
fn a_paragraph_s_own_list_and_indents_are_read_from_its_properties() {
    let source = source(concat!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="2"/><w:numId w:val="5"/></w:numPr>"#,
        r#"<w:ind w:left="1440" w:hanging="360"/></w:pPr></w:p>"#,
        r#"<w:p><w:pPr><w:numPr><w:numId w:val="0"/></w:numPr><w:ind w:start="720" w:firstLine="240"/></w:pPr></w:p>"#,
        "<w:p/>",
    ));
    let p = source.paragraphs();
    assert_eq!(source.own_list(p[0]), Some(ListPlace::new(5, 2)));
    assert_eq!(
        source.own_indents(p[0]),
        (Some(1440), Some(FirstLine::Hanging(360)))
    );
    assert_eq!(source.own_list(p[1]), None);
    assert_eq!(
        source.own_indents(p[1]),
        (Some(720), Some(FirstLine::Indent(240)))
    );
    assert_eq!(source.own_list(p[2]), None);
    assert_eq!(source.own_indents(p[2]), (None, None));
}

/// A body with each kind of element that holds paragraphs and each paragraph that the list of
/// the body's paragraphs leaves out: white space between blocks, a content control with a
/// paragraph whose deleted mark joins it to the next, a table with a table in a cell, a
/// paragraph that holds a text box, and the body's section properties.
const HOLDERS: &str = concat!(
    "<w:p><w:r><w:t>one</w:t></w:r></w:p> ",
    "<w:sdt><w:sdtContent>",
    "<w:p><w:r><w:t>two</w:t></w:r></w:p>",
    r#"<w:p><w:pPr><w:rPr><w:del w:id="1" w:author="a"/></w:rPr></w:pPr>"#,
    "<w:r><w:t>three</w:t></w:r></w:p>",
    "<w:p><w:r><w:t>four</w:t></w:r></w:p>",
    "</w:sdtContent></w:sdt> ",
    "<w:tbl><w:tr><w:tc>",
    "<w:p><w:r><w:t>five</w:t></w:r></w:p>",
    "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>six</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
    "<w:p/>",
    "</w:tc><w:tc><w:p><w:r><w:t>seven</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
    "<w:p><w:r><w:pict><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:pict>",
    "<w:t>eight</w:t></w:r></w:p>",
    "<w:p><w:r><w:t>nine</w:t></w:r></w:p>",
    "<w:sectPr/>",
);

/// Every paragraph element of the main part of `source` in document order, those of other
/// stories and those whose deleted marks join them to the next among them.
fn every_paragraph_element(source: &SourceDocument) -> Vec<NodeKey> {
    let part = source.main();
    let mut found = Vec::new();
    let mut stack = vec![part.root_element().unwrap()];
    while let Some(node) = stack.pop() {
        if part.is(node, W, "p") {
            found.push(node);
        }
        let mut children: Vec<NodeKey> = part.children(node).collect();
        children.reverse();
        stack.extend(children);
    }
    found
}

/// Checks that the paragraphs of each range between two of `list`, the paragraphs of `source`,
/// are those of `list` between them, and that a backward range is refused.
fn check_ranges(source: &SourceDocument, list: &[NodeKey]) {
    for (first, &start) in list.iter().enumerate() {
        for (last, &end) in list.iter().enumerate() {
            let range = EditRange::new(at(start, 0, Affinity::After), at(end, 0, Affinity::Before));
            let expected = if first <= last {
                Ok(list[first..=last].to_vec())
            } else {
                Err(Refusal::Backward)
            };
            assert_eq!(source.paragraphs_of(range), expected, "{first} to {last}");
        }
    }
}

/// Checks that each of `list`, the paragraphs of `source`, is one of them, with the one before
/// and after it in the list as its neighbors when they share its cell.
fn check_neighbors(source: &SourceDocument, list: &[NodeKey]) {
    for (index, &paragraph) in list.iter().enumerate() {
        let beside = |other: &NodeKey| source.cell_of(*other) == source.cell_of(paragraph);
        let before = index.checked_sub(1).and_then(|at| list.get(at));
        assert!(source.is_paragraph(paragraph), "{index}");
        assert_eq!(
            source.paragraph_before(paragraph),
            before.filter(|other| beside(other)).copied(),
            "before {index}"
        );
        assert_eq!(
            source.paragraph_after(paragraph),
            list.get(index + 1).filter(|other| beside(other)).copied(),
            "after {index}"
        );
    }
}

/// Checks that the paragraph elements of `source` outside `list`, its paragraphs, are none of
/// them: they have no neighbors and end no range.
fn check_outside(source: &SourceDocument, list: &[NodeKey]) {
    let outside: Vec<NodeKey> = every_paragraph_element(source)
        .into_iter()
        .filter(|node| !list.contains(node))
        .collect();
    assert_eq!(outside.len(), 2);
    for node in outside {
        assert!(!source.is_paragraph(node));
        assert_eq!(source.paragraph_before(node), None);
        assert_eq!(source.paragraph_after(node), None);
        let range = EditRange::new(
            at(node, 0, Affinity::After),
            at(list[0], 0, Affinity::Before),
        );
        assert_eq!(source.paragraphs_of(range), Err(Refusal::NoSuchParagraph));
        assert_eq!(
            source.paragraphs_of(EditRange::new(range.end, range.start)),
            Err(Refusal::NoSuchParagraph)
        );
    }
}

/// Checks that the queries of a place or a range of `source` agree with the list of every
/// paragraph of its body.
fn check_against_the_list(source: &SourceDocument) {
    let every = source.paragraphs();
    let (first, last) = (every[0], every[every.len() - 1]);
    assert_eq!(source.start(), Some(at(first, 0, Affinity::After)));
    let end = source.text(last).unwrap().text().len();
    assert_eq!(
        source.whole(),
        Some(EditRange::new(
            at(first, 0, Affinity::After),
            at(last, end, Affinity::Before)
        ))
    );
    check_ranges(source, &every);
    check_neighbors(source, &every);
    check_outside(source, &every);
}

#[test]
fn the_queries_of_a_place_agree_with_the_list_of_every_paragraph() {
    let source = source(HOLDERS);
    assert_eq!(source.paragraphs().len(), 9);
    check_against_the_list(&source);
}

#[test]
fn the_queries_of_a_place_agree_with_the_list_after_edits() {
    let mut source = source(HOLDERS);
    let list = source.paragraphs();
    split(&mut source, at(list[3], 2, Affinity::After));
    split(&mut source, at(list[0], 1, Affinity::After));
    let list = source.paragraphs();
    merge(&mut source, list[0], list[1]);
    split(&mut source, at(list[8], 1, Affinity::After));
    assert_eq!(source.paragraphs().len(), 11);
    check_against_the_list(&source);
}
