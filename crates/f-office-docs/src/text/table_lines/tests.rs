//! The table lines near a point of a page, from the frames of a table's cells.

use f_office::{CellFrame, CellPlace, LineTextEnd, TextLine, TextStory};

use super::super::Texts;
use super::super::tests::{line, paragraph, pt};
use super::{TableLine, TableLineKind};

/// A line of the empty paragraph `paragraph` of the body in the cell at `row` and `column` of
/// table 1, whose frame lies between the grid lines `sides` and from `top` down to `bottom`, in
/// a row whose height rule leaves 2 points out of its height.
fn framed(
    paragraph: usize,
    (row, column): (usize, usize),
    sides: (i64, i64),
    (top, bottom): (i64, i64),
) -> TextLine {
    TextLine {
        column: (pt(sides.0 + 5), pt(sides.1 - 5)),
        cell: Some(CellPlace {
            table: 1,
            row,
            column,
        }),
        cell_frame: Some(CellFrame::new(
            (pt(sides.0), pt(sides.1)),
            (pt(top), pt(bottom)),
            1,
            pt(2),
        )),
        ..line(
            (TextStory::Body, paragraph),
            &[],
            (sides.0 + 5, top + 2),
            LineTextEnd::Paragraph,
        )
    }
}

/// A table of two rows from 100 to 130 and to 160 points, and of two columns from 72 to 172
/// and to 300 points, one empty paragraph in each cell.
fn table() -> Texts {
    let mut texts = Texts::new(1);
    texts.set_story(TextStory::Body, (0..4).map(|_| paragraph("")).collect());
    texts.set_page(
        0,
        &[
            framed(0, (1, 1), (72, 172), (100, 130)),
            framed(1, (1, 2), (172, 300), (100, 130)),
            framed(2, (2, 1), (72, 172), (130, 160)),
            framed(3, (2, 2), (172, 300), (130, 160)),
        ],
    );
    texts
}

/// The kind, the place, the run, the limits and the paragraph of the cell of a table line.
fn parts(line: TableLine) -> (TableLineKind, f64, (f64, f64), f64, Option<f64>, usize) {
    (
        line.kind,
        line.at,
        line.span,
        line.before,
        line.after,
        line.cell.at.paragraph,
    )
}

#[test]
fn takes_the_line_between_two_columns_in_the_row_of_the_point() {
    let texts = table();
    let found = texts.table_line_at(0, (173.0, 115.0), 3.0).map(parts);
    assert_eq!(
        found,
        Some((
            TableLineKind::Column,
            172.0,
            (100.0, 130.0),
            72.0,
            Some(300.0),
            0
        ))
    );
    let below = texts.table_line_at(0, (171.0, 150.0), 3.0).map(parts);
    assert_eq!(
        below,
        Some((
            TableLineKind::Column,
            172.0,
            (130.0, 160.0),
            72.0,
            Some(300.0),
            2
        ))
    );
}

#[test]
fn takes_the_right_edge_with_no_cell_after_it() {
    let texts = table();
    let found = texts.table_line_at(0, (299.0, 150.0), 3.0).map(parts);
    assert_eq!(
        found,
        Some((TableLineKind::Column, 300.0, (130.0, 160.0), 172.0, None, 3))
    );
}

#[test]
fn takes_the_line_below_a_row_across_its_cells() {
    let texts = table();
    let found = texts.table_line_at(0, (120.0, 131.0), 3.0).map(parts);
    assert_eq!(
        found,
        Some((TableLineKind::Row, 130.0, (72.0, 300.0), 102.0, None, 0)),
        "a row line starts where it lies for a height of zero by the row's rule"
    );
    let last = texts.table_line_at(0, (250.0, 158.0), 3.0).map(parts);
    assert_eq!(
        last,
        Some((TableLineKind::Row, 160.0, (72.0, 300.0), 132.0, None, 3))
    );
}

#[test]
fn takes_no_line_inside_a_cell_at_the_left_edge_or_away_from_the_table() {
    let texts = table();
    for point in [
        (120.0, 115.0),
        (73.0, 115.0),
        (120.0, 100.5),
        (400.0, 115.0),
    ] {
        assert_eq!(texts.table_line_at(0, point, 3.0), None, "{point:?}");
    }
}

#[test]
fn takes_the_nearer_line_at_a_corner() {
    let texts = table();
    let column = texts.table_line_at(0, (172.5, 128.0), 3.0);
    assert_eq!(column.map(|line| line.kind), Some(TableLineKind::Column));
    let row = texts.table_line_at(0, (170.0, 130.5), 3.0);
    assert_eq!(row.map(|line| line.kind), Some(TableLineKind::Row));
}

#[test]
fn gives_the_width_of_a_cell_and_the_height_of_its_row_by_its_rule() {
    let texts = table();
    let place = |paragraph| {
        let line = texts
            .lines(0)
            .iter()
            .find(|line| line.paragraph == paragraph);
        line.map(|line| line.place(line.start))
    };
    let second = place(3).and_then(|place| texts.cell_size(place));
    assert_eq!(
        second,
        Some((128.0, Some(28.0))),
        "30 points less the 2 of the rule"
    );
    let first = place(0).and_then(|place| texts.cell_size(place));
    assert_eq!(first, Some((100.0, Some(28.0))));
    let mut outside = place(0).unwrap();
    outside.story = TextStory::Footnotes;
    assert_eq!(texts.cell_size(outside), None, "a place of another story");
}
