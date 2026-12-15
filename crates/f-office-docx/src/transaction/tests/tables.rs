//! Tests of the edits of tables, on the table elements of a loaded document: a new table at a
//! place in a paragraph, rows inserted within a vertical merge, columns inserted beside a cell
//! that spans columns, rows and columns removed with their merges kept whole, a table removed,
//! and the properties of cells.

use std::fmt::Write as _;

use super::super::{
    BlockChange, CellAlignment, CellProperty, Edit, EditPosition, EditRange, NewTable,
};
use super::package::{all_paragraphs, apply_checked, body, read_texts, word_package};
use crate::text_source::Affinity;

/// A cell 4,675 twips wide that holds the paragraph of `text`, with the properties `more`
/// after its width.
fn cell(text: &str, more: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="4675" w:type="dxa"/>{more}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
    )
}

/// A table of the grid of `columns` columns of 4,675 twips whose rows hold `rows`.
fn table(columns: usize, rows: &[String]) -> String {
    let grid = r#"<w:gridCol w:w="4675"/>"#.repeat(columns);
    let rows = rows.iter().fold(String::new(), |mut all, row| {
        let _ = write!(all, "<w:tr>{row}</w:tr>");
        all
    });
    format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>"#
    )
}

/// The paragraph of `text` after a table, which a body must end with.
const AFTER: &str = "<w:p><w:r><w:t>after</w:t></w:r></w:p>";

#[test]
fn a_new_table_splits_its_paragraph_and_takes_word_s_look() {
    let original = word_package("<w:p><w:r><w:t>beforeafter</w:t></w:r></w:p>", |builder| {
        builder
    });
    let applied = apply_checked(&original, |source| {
        let paragraph = all_paragraphs(source)[0];
        vec![Edit::InsertTable {
            at: EditPosition::new(paragraph, 6, Affinity::Before),
            table: NewTable::new(2, 3, 9000).with_style("TableGrid"),
        }]
    });
    let new_cell =
        r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p/></w:tc>"#.repeat(3);
    assert_eq!(
        body(&applied.source),
        format!(
            concat!(
                "<w:p><w:r><w:t>before</w:t></w:r></w:p>",
                r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/>"#,
                r#"<w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/>"#,
                r#"</w:tblPr><w:tblGrid>{grid}</w:tblGrid><w:tr>{cells}</w:tr><w:tr>{cells}</w:tr></w:tbl>"#,
                "{after}",
            ),
            grid = r#"<w:gridCol w:w="3000"/>"#.repeat(3),
            cells = new_cell,
            after = AFTER,
        )
    );
    let first_cell = all_paragraphs(&applied.source)[1];
    assert_eq!(
        applied.commit.selection,
        Some(EditRange::caret(EditPosition::new(
            first_cell,
            0,
            Affinity::After
        )))
    );
    assert_eq!(
        read_texts(&applied.bytes),
        ["before", "", "", "", "", "", "", "after"]
    );
}

#[test]
fn a_row_inserted_inside_a_vertical_merge_continues_it() {
    let rows = [
        cell("A", r#"<w:vMerge w:val="restart"/>"#) + &cell("B", ""),
        cell("", "<w:vMerge/>") + &cell("D", ""),
    ];
    let original = word_package(&(table(2, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let b = all_paragraphs(source)[1];
        vec![Edit::InsertRows {
            cell: b,
            below: true,
            count: 1,
        }]
    });
    let new_row = concat!(
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4675" w:type="dxa"/><w:vMerge/></w:tcPr><w:p/></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4675" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr>"#,
    );
    let expected = table(2, &rows).replacen("</w:tr><w:tr>", &format!("</w:tr>{new_row}<w:tr>"), 1);
    assert_eq!(body(&applied.source), expected + AFTER);
}

#[test]
fn a_column_inserted_beside_a_spanning_cell_widens_it_and_the_grid() {
    let rows = [
        cell("wide", r#"<w:gridSpan w:val="2"/>"#).replace(r#"w:w="4675""#, r#"w:w="9350""#),
        cell("C", "") + &cell("D", ""),
    ];
    let original = word_package(&(table(2, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let c = all_paragraphs(source)[1];
        vec![Edit::InsertColumns {
            cell: c,
            right: true,
            count: 1,
        }]
    });
    let expected = format!(
        concat!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/></w:tblPr>"#,
            r#"<w:tblGrid>{grid}</w:tblGrid>"#,
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="14025" w:type="dxa"/><w:gridSpan w:val="3"/></w:tcPr><w:p><w:r><w:t>wide</w:t></w:r></w:p></w:tc></w:tr>"#,
            r#"<w:tr>{c}<w:tc><w:tcPr><w:tcW w:w="4675" w:type="dxa"/></w:tcPr><w:p/></w:tc>{d}</w:tr></w:tbl>"#,
        ),
        grid = r#"<w:gridCol w:w="4675"/>"#.repeat(3),
        c = cell("C", ""),
        d = cell("D", ""),
    );
    assert_eq!(body(&applied.source), expected + AFTER);
}

#[test]
fn removing_the_first_row_of_a_merge_starts_it_in_the_next() {
    let rows = [
        cell("A", r#"<w:vMerge w:val="restart"/>"#) + &cell("B", ""),
        cell("", "<w:vMerge/>") + &cell("D", ""),
        cell("", "<w:vMerge/>") + &cell("F", ""),
    ];
    let original = word_package(&(table(2, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let a = all_paragraphs(source)[0];
        vec![Edit::DeleteRows { first: a, last: a }]
    });
    let kept = [
        cell("", r#"<w:vMerge w:val="restart"/>"#) + &cell("D", ""),
        cell("", "<w:vMerge/>") + &cell("F", ""),
    ];
    assert_eq!(body(&applied.source), table(2, &kept) + AFTER);
}

#[test]
fn removing_a_column_narrows_the_cell_that_spans_it() {
    let rows = [
        cell("AB", r#"<w:gridSpan w:val="2"/>"#).replace(r#"w:w="4675""#, r#"w:w="9350""#)
            + &cell("C", ""),
        cell("D", "") + &cell("E", "") + &cell("F", ""),
    ];
    let original = word_package(&(table(3, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let e = all_paragraphs(source)[3];
        vec![Edit::DeleteColumns { first: e, last: e }]
    });
    let kept = [
        cell("AB", "") + &cell("C", ""),
        cell("D", "") + &cell("F", ""),
    ];
    assert_eq!(body(&applied.source), table(2, &kept) + AFTER);
    assert_eq!(read_texts(&applied.bytes), ["AB", "C", "D", "F", "after"]);
}

#[test]
fn a_removed_table_leaves_the_caret_in_the_paragraph_after_it() {
    let rows = [cell("A", "") + &cell("B", "")];
    let original = word_package(
        &format!(
            "<w:p><w:r><w:t>before</w:t></w:r></w:p>{}{AFTER}",
            table(2, &rows)
        ),
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let a = all_paragraphs(source)[1];
        vec![Edit::DeleteTable { table: a }]
    });
    assert_eq!(
        body(&applied.source),
        format!("<w:p><w:r><w:t>before</w:t></w:r></w:p>{AFTER}")
    );
    let after = all_paragraphs(&applied.source)[1];
    assert_eq!(
        applied.commit.selection,
        Some(EditRange::caret(EditPosition::new(
            after,
            0,
            Affinity::After
        )))
    );
    assert!(matches!(
        applied.commit.changes.blocks.as_slice(),
        [BlockChange::Removed { .. }]
    ));
}

#[test]
fn cell_properties_take_the_order_of_the_schema() {
    let rows = [cell("A", r#"<w:vAlign w:val="bottom"/>"#) + &cell("B", "")];
    let original = word_package(&(table(2, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let a = all_paragraphs(source)[0];
        vec![Edit::SetCellProperties {
            cells: vec![a],
            properties: vec![
                CellProperty::VerticalAlignment(Some(CellAlignment::Center)),
                CellProperty::Shading(Some("FFFF00".to_owned())),
            ],
        }]
    });
    let shaded = [cell(
        "A",
        r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/><w:vAlign w:val="center"/>"#,
    ) + &cell("B", "")];
    assert_eq!(body(&applied.source), table(2, &shaded) + AFTER);
}
