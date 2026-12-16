//! The frames of a table's cells that their lines carry (**Cell frame**): the grid lines on each
//! cell's sides, and the top and bottom of its row or of its merged region.

use f_office_units::Length;

use crate::layout::testing::{NORMAL, p, pass_with_header, table};
use crate::layout::{CellFrame, PlacedLine};

/// A cell's table, row and first grid column, each counted from 1.
type Cell = (usize, usize, usize);

/// The frame of each line in a cell, by its cell, from the lines `lines` of a pass.
fn frames(lines: &[PlacedLine]) -> Vec<(Cell, Option<CellFrame>)> {
    lines
        .iter()
        .filter_map(|line| {
            let cell = line.cell?;
            Some((
                (cell.table, cell.row, cell.column),
                line.cell_frame.as_deref().copied(),
            ))
        })
        .collect()
}

/// The frame that the lines of the cell `cell` share, which every line of it carries.
fn frame_of(found: &[(Cell, Option<CellFrame>)], cell: Cell) -> CellFrame {
    let own: Vec<CellFrame> = found
        .iter()
        .filter(|(place, _)| *place == cell)
        .map(|(_, frame)| frame.expect("a line of an upright cell has a frame"))
        .collect();
    assert!(!own.is_empty(), "cell {cell:?} has lines");
    assert!(own.iter().all(|frame| *frame == own[0]), "{own:?}");
    own[0]
}

fn twips(value: i64) -> Length {
    Length::from_twips(value).unwrap()
}

/// The frames of the four cells of a table of two columns, 2000 and 3000 twips wide, and two
/// rows, the second at least 1200 twips high: the first row's cells, then the second's.
fn two_by_two() -> [CellFrame; 4] {
    let body = table(
        "",
        &[2000, 3000],
        &[
            ("", &[&(p("a") + &p("b")), &p("c")]),
            (r#"<w:trHeight w:val="1200"/>"#, &[&p("d"), &p("e")]),
        ],
    );
    let pass = pass_with_header(&body, NORMAL, None, None);
    let found = frames(&pass.lines);
    [(1, 1, 1), (1, 1, 2), (1, 2, 1), (1, 2, 2)].map(|cell| frame_of(&found, cell))
}

#[test]
fn the_cells_of_a_table_meet_at_its_grid_lines() {
    let [a, c, d, e] = two_by_two();
    assert_eq!(a.right - a.left, twips(2000));
    assert_eq!(c.right - c.left, twips(3000));
    assert_eq!(c.left, a.right, "the cells of a row meet at a grid line");
    assert_eq!(
        (d.left, d.right, e.left, e.right),
        (a.left, a.right, c.left, c.right)
    );
}

#[test]
fn the_rows_of_a_table_meet_and_each_cell_takes_its_row() {
    let [a, c, d, e] = two_by_two();
    assert_eq!(
        (a.top, a.bottom),
        (c.top, c.bottom),
        "the cells of a row share it"
    );
    assert_eq!(d.top, a.bottom, "the next row starts where the row ends");
    assert_eq!(
        d.bottom - d.top,
        twips(1200),
        "the row takes its least height"
    );
    assert_eq!((d.top, d.bottom), (e.top, e.bottom));
    assert!([a, c, d, e].iter().all(|frame| frame.rows == 1));
}

#[test]
fn a_row_s_frame_holds_the_part_of_its_height_that_its_rule_leaves_out() {
    let props = concat!(
        r#"<w:tblBorders><w:top w:val="single" w:sz="12"/>"#,
        r#"<w:insideH w:val="single" w:sz="12"/></w:tblBorders>"#,
        r#"<w:tblCellMar><w:top w:w="100" w:type="dxa"/>"#,
        r#"<w:bottom w:w="60" w:type="dxa"/></w:tblCellMar>"#,
    );
    let body = table(
        props,
        &[3000],
        &[
            (r#"<w:trHeight w:val="1200"/>"#, &[&p("a")]),
            (r#"<w:trHeight w:val="900" w:hRule="exact"/>"#, &[&p("b")]),
        ],
    );
    let pass = pass_with_header(&body, NORMAL, None, None);
    let found = frames(&pass.lines);
    let [least, exact] = [(1, 1, 1), (1, 2, 1)].map(|cell| frame_of(&found, cell));
    assert!(
        least.outside_rule > twips(160),
        "the top border and the cell margins: {least:?}"
    );
    assert_eq!(
        least.bottom - least.top - least.outside_rule,
        twips(1200),
        "a least height"
    );
    assert_eq!(
        exact.bottom - exact.top - exact.outside_rule,
        twips(900),
        "an exact height"
    );
}

#[test]
fn a_merged_region_gives_its_lines_the_frame_of_its_rows() {
    let restart = format!(r#"<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>{}"#, p("m"));
    let go_on = "<w:tcPr><w:vMerge/></w:tcPr><w:p/>";
    let body = table(
        "",
        &[2000, 2000],
        &[
            ("", &[&restart, &p("a")]),
            ("", &[go_on, &p("b")]),
            ("", &[&p("c"), &p("d")]),
        ],
    );
    let pass = pass_with_header(&body, NORMAL, None, None);
    let found = frames(&pass.lines);
    let merged = frame_of(&found, (1, 1, 1));
    let [a, b, d] = [(1, 1, 2), (1, 2, 2), (1, 3, 2)].map(|cell| frame_of(&found, cell));
    assert_eq!(merged.rows, 2);
    assert_eq!((merged.top, merged.bottom), (a.top, b.bottom));
    assert_eq!(merged.right, a.left);
    assert_eq!(b.top, a.bottom);
    assert_eq!(d.top, b.bottom);
}

#[test]
fn a_nested_table_keeps_its_own_frames_inside_its_cell() {
    let nested = table("", &[1000], &[("", &[&p("n")])]);
    let cell = format!("{}{nested}<w:p/>", p("o"));
    let body = table("", &[3000], &[("", &[&cell])]);
    let pass = pass_with_header(&body, NORMAL, None, None);
    let found = frames(&pass.lines);
    let outer = frame_of(&found, (1, 1, 1));
    let inner = frame_of(&found, (2, 1, 1));
    assert_eq!(inner.right - inner.left, twips(1000));
    assert!(outer.left < inner.left && inner.right < outer.right);
    assert!(outer.top < inner.top && inner.bottom <= outer.bottom);
}
