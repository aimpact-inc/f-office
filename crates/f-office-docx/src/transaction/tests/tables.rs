//! Tests of the edits of tables, on the table elements of a loaded document: a new table at a
//! place in a paragraph, rows inserted within a vertical merge, columns inserted beside a cell
//! that spans columns, rows and columns removed with their merges kept whole, a table removed,
//! the properties of cells, the lines of the grid moved, the heights of rows, the cell size and
//! the borders of a block of cells.

use std::fmt::Write as _;

use f_office_units::Length;

use super::super::{
    BlockChange, CellAlignment, CellBorderSides, CellProperty, Edit, EditPosition, EditRange,
    HistoryMode, NewTable, Refusal,
};
use super::package::{all_paragraphs, apply_checked, body, open, read_texts, word_package};
use crate::params::MIN_EDIT_TABLE_COLUMN_WIDTH;
use crate::text_source::Affinity;
use crate::{BorderLine, BorderStyle, LineStyle};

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

/// The cells of the rows of `rows`, each a row of cells of 4,675 twips with one letter.
fn letter_rows(rows: &[&str]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            row.chars()
                .map(|letter| cell(&letter.to_string(), ""))
                .collect()
        })
        .collect()
}

#[test]
fn a_moved_inner_line_shares_its_move_between_the_columns_beside_it() {
    let rows = letter_rows(&["ABC", "DEF"]);
    let original = word_package(&(table(3, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let a = all_paragraphs(source)[0];
        vec![Edit::ResizeTableColumn {
            cell: a,
            change: 500,
        }]
    });
    let widths = |text: &str, width: &str| cell(text, "").replace("4675", width);
    let row = |left: &str, middle: &str, right: &str| {
        widths(left, "5175") + &widths(middle, "4175") + &cell(right, "")
    };
    let expected = table(3, &[row("A", "B", "C"), row("D", "E", "F")]).replacen(
        &r#"<w:gridCol w:w="4675"/>"#.repeat(2),
        r#"<w:gridCol w:w="5175"/><w:gridCol w:w="4175"/>"#,
        1,
    );
    assert_eq!(body(&applied.source), expected + AFTER);
    assert_eq!(applied.commit.selection, None);
}

#[test]
fn the_moved_right_edge_changes_the_last_column_and_the_table_s_width() {
    let rows = letter_rows(&["AB"]);
    let fixed = |table: String, width: &str| {
        table.replace(
            r#"<w:tblW w:w="0" w:type="auto"/>"#,
            &format!(r#"<w:tblW w:w="{width}" w:type="dxa"/>"#),
        )
    };
    let original = word_package(&(fixed(table(2, &rows), "9350") + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let b = all_paragraphs(source)[1];
        vec![Edit::ResizeTableColumn {
            cell: b,
            change: -675,
        }]
    });
    let narrower = [cell("A", "") + &cell("B", "").replace("4675", "4000")];
    let expected = fixed(table(2, &narrower), "8675").replacen(
        r#"<w:gridCol w:w="4675"/><w:gridCol w:w="4675"/>"#,
        r#"<w:gridCol w:w="4675"/><w:gridCol w:w="4000"/>"#,
        1,
    );
    assert_eq!(body(&applied.source), expected + AFTER);
}

#[test]
fn a_cell_that_spans_the_moved_line_keeps_its_width() {
    let wide = cell("AB", r#"<w:gridSpan w:val="2"/>"#).replace("4675", "9350");
    let rows = [
        wide.clone() + &cell("C", ""),
        letter_rows(&["DEF"]).concat(),
    ];
    let original = word_package(&(table(3, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let d = all_paragraphs(source)[2];
        vec![Edit::ResizeTableColumn {
            cell: d,
            change: 300,
        }]
    });
    let moved = cell("D", "").replace("4675", "4975")
        + &cell("E", "").replace("4675", "4375")
        + &cell("F", "");
    let expected = table(3, &[wide + &cell("C", ""), moved]).replacen(
        &r#"<w:gridCol w:w="4675"/>"#.repeat(2),
        r#"<w:gridCol w:w="4975"/><w:gridCol w:w="4375"/>"#,
        1,
    );
    assert_eq!(body(&applied.source), expected + AFTER);
}

#[test]
fn a_move_that_leaves_a_column_narrower_than_its_least_width_is_refused() {
    let rows = letter_rows(&["AB"]);
    let mut source = open(&word_package(&(table(2, &rows) + AFTER), |builder| builder));
    let a = all_paragraphs(&source)[0];
    let resize = |change| Edit::ResizeTableColumn { cell: a, change };
    let least = i32::try_from(MIN_EDIT_TABLE_COLUMN_WIDTH).unwrap();
    for change in [0, least - 4675 - 1, 4675 - least + 1] {
        assert_eq!(
            source
                .apply(&[resize(change)], None, HistoryMode::New)
                .map(|_| ()),
            Err(Refusal::InvalidValue)
        );
    }
    assert!(
        source
            .apply(&[resize(least - 4675)], None, HistoryMode::New)
            .is_ok()
    );
}

#[test]
fn a_row_takes_a_least_height_or_keeps_its_exact_one() {
    let exact = r#"<w:trPr><w:trHeight w:val="400" w:hRule="exact"/></w:trPr>"#;
    let rows = [
        letter_rows(&["AB"]).concat(),
        format!("{exact}{}", letter_rows(&["CD"]).concat()),
    ];
    let original = word_package(&(table(2, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let paragraphs = all_paragraphs(source);
        let (a, c) = (paragraphs[0], paragraphs[2]);
        vec![
            Edit::ResizeTableRow {
                cell: a,
                height: Some(720),
            },
            Edit::ResizeTableRow {
                cell: c,
                height: Some(900),
            },
        ]
    });
    let expected = table(
        2,
        &[
            format!(r#"<w:trPr><w:trHeight w:val="720"/></w:trPr>{}"#, rows[0]),
            rows[1].replace(r#"w:val="400""#, r#"w:val="900""#),
        ],
    );
    assert_eq!(body(&applied.source), expected + AFTER);
    let removed = apply_checked(&applied.bytes, |source| {
        let paragraphs = all_paragraphs(source);
        let (a, c) = (paragraphs[0], paragraphs[2]);
        [a, c]
            .map(|cell| Edit::ResizeTableRow { cell, height: None })
            .to_vec()
    });
    assert_eq!(
        body(&removed.source),
        table(2, &letter_rows(&["AB", "CD"])) + AFTER
    );
}

#[test]
fn a_cell_size_sets_the_row_s_height_and_widens_the_table_by_the_cell_s_change() {
    let rows = letter_rows(&["AB", "CD"]);
    let fixed = |table: String, width: &str| {
        table.replace(
            r#"<w:tblW w:w="0" w:type="auto"/>"#,
            &format!(r#"<w:tblW w:w="{width}" w:type="dxa"/>"#),
        )
    };
    let original = word_package(&(fixed(table(2, &rows), "9350") + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let a = all_paragraphs(source)[0];
        vec![Edit::SetCellSize {
            first: a,
            last: a,
            height: Some(500),
            width: Some(3000),
        }]
    });
    let narrow = |text: &str| cell(text, "").replace("4675", "3000");
    let expected = fixed(
        table(
            2,
            &[
                format!(
                    r#"<w:trPr><w:trHeight w:val="500"/></w:trPr>{}{}"#,
                    narrow("A"),
                    cell("B", "")
                ),
                narrow("C") + &cell("D", ""),
            ],
        ),
        "7675",
    )
    .replacen(
        r#"<w:gridCol w:w="4675"/>"#,
        r#"<w:gridCol w:w="3000"/>"#,
        1,
    );
    assert_eq!(body(&applied.source), expected + AFTER);
    assert_eq!(applied.commit.selection, None);
}

#[test]
fn a_cell_size_of_a_block_sets_each_of_its_rows_and_each_cell_of_its_first_row() {
    let wide = cell("AB", r#"<w:gridSpan w:val="2"/>"#).replace("4675", "9350");
    let rows = [wide + &cell("C", ""), letter_rows(&["DEF"]).concat()];
    let original = word_package(&(table(3, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let paragraphs = all_paragraphs(source);
        let (ab, f) = (paragraphs[0], paragraphs[4]);
        vec![Edit::SetCellSize {
            first: ab,
            last: f,
            height: Some(600),
            width: Some(6000),
        }]
    });
    let height = r#"<w:trPr><w:trHeight w:val="600"/></w:trPr>"#;
    let sized = |text: &str, width: &str| cell(text, "").replace("4675", width);
    let first = cell("AB", r#"<w:gridSpan w:val="2"/>"#).replace("4675", "6000");
    let expected = table(
        3,
        &[
            format!("{height}{first}{}", sized("C", "6000")),
            format!(
                "{height}{}{}{}",
                cell("D", ""),
                sized("E", "1325"),
                sized("F", "6000")
            ),
        ],
    )
    .replacen(
        &r#"<w:gridCol w:w="4675"/>"#.repeat(3),
        r#"<w:gridCol w:w="4675"/><w:gridCol w:w="1325"/><w:gridCol w:w="6000"/>"#,
        1,
    );
    assert_eq!(body(&applied.source), expected + AFTER);
}

#[test]
fn a_cell_size_without_a_size_or_out_of_its_bounds_is_refused() {
    let rows = letter_rows(&["AB"]);
    let mut source = open(&word_package(&(table(2, &rows) + AFTER), |builder| builder));
    let a = all_paragraphs(&source)[0];
    let size = |height, width| Edit::SetCellSize {
        first: a,
        last: a,
        height,
        width,
    };
    let least = u32::try_from(MIN_EDIT_TABLE_COLUMN_WIDTH).unwrap();
    for refused in [
        size(None, None),
        size(Some(0), None),
        size(None, Some(least - 1)),
    ] {
        assert_eq!(
            source.apply(&[refused], None, HistoryMode::New).map(|_| ()),
            Err(Refusal::InvalidValue)
        );
    }
    assert!(
        source
            .apply(&[size(None, Some(least))], None, HistoryMode::New)
            .is_ok()
    );
}

/// A single red line of a point, as a cell's border writes it.
const RED: &str = r#"w:val="single" w:sz="8" w:space="0" w:color="FF0000""#;

/// The single red line of a point.
fn red_line() -> BorderLine {
    BorderLine::new(
        BorderStyle::Lines(LineStyle::Single),
        Length::from_points(1).unwrap(),
        Length::ZERO,
        Some([0xFF, 0, 0]),
    )
}

/// The cell of `text` with the borders `sides`, each a side's local name and its attributes.
fn bordered(text: &str, sides: &[(&str, &str)]) -> String {
    let borders = sides.iter().fold(String::new(), |mut all, (side, line)| {
        let _ = write!(all, "<w:{side} {line}/>");
        all
    });
    cell(text, &format!("<w:tcBorders>{borders}</w:tcBorders>"))
}

#[test]
fn outside_borders_of_a_cell_reach_the_facing_sides_of_its_neighbors() {
    let strict_end = r#"<w:tcBorders><w:end w:val="double" w:sz="4"/></w:tcBorders>"#;
    let mut rows = letter_rows(&["ABC", "DEF", "GHI"]);
    rows[1] = rows[1].replacen("</w:tcPr>", &format!("{strict_end}</w:tcPr>"), 1);
    let original = word_package(&(table(3, &rows) + AFTER), |builder| builder);
    let applied = apply_checked(&original, |source| {
        let e = all_paragraphs(source)[4];
        vec![Edit::SetCellBorders {
            first: e,
            last: e,
            sides: CellBorderSides::Outside,
            line: Some(red_line()),
        }]
    });
    let expected = [
        cell("A", "") + &bordered("B", &[("bottom", RED)]) + &cell("C", ""),
        bordered("D", &[("right", RED)])
            + &bordered(
                "E",
                &[("top", RED), ("left", RED), ("bottom", RED), ("right", RED)],
            )
            + &bordered("F", &[("left", RED)]),
        cell("G", "") + &bordered("H", &[("top", RED)]) + &cell("I", ""),
    ];
    assert_eq!(body(&applied.source), table(3, &expected) + AFTER);
    assert_eq!(applied.commit.selection, None);
}

#[test]
fn no_inner_horizontal_borders_leave_the_outer_edge_alone() {
    let original = word_package(
        &(table(2, &letter_rows(&["AB", "CD", "EF"])) + AFTER),
        |builder| builder,
    );
    let applied = apply_checked(&original, |source| {
        let paragraphs = all_paragraphs(source);
        vec![Edit::SetCellBorders {
            first: paragraphs[5],
            last: paragraphs[0],
            sides: CellBorderSides::InsideHorizontal,
            line: None,
        }]
    });
    let nil = r#"w:val="nil""#;
    let expected = [
        bordered("A", &[("bottom", nil)]) + &bordered("B", &[("bottom", nil)]),
        bordered("C", &[("top", nil), ("bottom", nil)])
            + &bordered("D", &[("top", nil), ("bottom", nil)]),
        bordered("E", &[("top", nil)]) + &bordered("F", &[("top", nil)]),
    ];
    assert_eq!(body(&applied.source), table(2, &expected) + AFTER);
}
