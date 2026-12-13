//! Rows and lines that move to the next page or split between pages.

use f_office_paint::DisplayList;

use crate::layout::testing::{
    NORMAL, SINGLE, at, base, du, filler, find, find_all, lay_out, lay_out_with_header, marked,
    on_base_with, p, pass_with, rects, table,
};
use crate::numbering::Numbering;
use crate::quirks::{
    CompoundTableLines, PagePartJunctions, RowBelowHeaders, SplitPartBelowHeaders, TableLines,
};

#[test]
fn moves_a_row_that_does_not_fit_with_its_bottom_border() {
    let rows: &[(&str, &[&str])] = &[
        (r#"<w:trHeight w:val="150" w:hRule="exact"/>"#, &[&p("a")]),
        ("", &[&p("b")]),
    ];
    // 64 lines end at 14240 twips, and a 150 twip row fits above 14400.
    let plain = filler(64) + &table("", &[2000], rows);
    assert_eq!(find(&lay_out(&plain, NORMAL, None), 'a').0, 0);
    // With the table's 20 twip bottom line below the row, the line of its outer edge at the
    // page's foot, it no longer fits.
    let border = r#"<w:tblBorders><w:bottom w:val="single" w:sz="8"/><w:insideH w:val="single" w:sz="8"/></w:tblBorders>"#;
    let bordered = filler(64) + &table(border, &[2000], rows);
    let list = lay_out(&bordered, NORMAL, None);
    assert_eq!(find(&list, 'a'), (1, 1440 * 1270, base(1440)));
    // The second row comes below the 20 twip line between the rows.
    assert_eq!(find(&list, 'b').2, base(1590 + 20));
}

#[test]
fn starts_a_page_at_a_page_break_before_the_table_s_first_paragraph() {
    let first = r"<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>";
    let flat = table("", &[2000], &[("", &[first])]);
    let nested = table("", &[3000], &[("", &[&(flat.clone() + &p("x"))])]);
    for (body, mode) in [(&flat, None), (&flat, Some(15)), (&nested, Some(15))] {
        let list = lay_out(&(p("z") + body + &p("b")), NORMAL, mode);
        let (page, _, baseline) = find(&list, 'a');
        assert_eq!((page, baseline), (1, base(1440)));
        assert_eq!(find(&list, 'z').0, 0);
    }
    // At the top of a page, the table stays there.
    assert_eq!(find(&lay_out(&flat, NORMAL, None), 'a').0, 0);
    // A break before a later paragraph of the cell starts no page.
    let later = table("", &[2000], &[("", &[&(p("c") + first)])]);
    assert_eq!(find(&lay_out(&(p("z") + &later), NORMAL, None), 'a').0, 0);
}

#[test]
fn needs_no_room_at_the_foot_for_a_line_between_rows() {
    let rows: &[(&str, &[&str])] = &[
        (r#"<w:trHeight w:val="150" w:hRule="exact"/>"#, &[&p("a")]),
        ("", &[&p("b")]),
    ];
    // The table's `w:insideH` goes with the next row, and the table has no bottom line, so the
    // first row fits. The second row starts the next page without a top line.
    let border = r#"<w:tblBorders><w:insideH w:val="single" w:sz="8"/></w:tblBorders>"#;
    let list = lay_out(&(filler(64) + &table(border, &[2000], rows)), NORMAL, None);
    assert_eq!(find(&list, 'a').0, 0);
    assert_eq!(find(&list, 'b'), (1, 1440 * 1270, base(1440)));
    assert!(rects(&list, 0).is_empty(), "{:?}", rects(&list, 0));
    assert!(rects(&list, 1).is_empty(), "{:?}", rects(&list, 1));
}

#[test]
fn ends_a_page_with_the_bottom_border_of_the_row_above_a_moved_row() {
    let rows: &[(&str, &[&str])] = &[
        (r#"<w:trHeight w:val="160" w:hRule="exact"/>"#, &[&p("a")]),
        ("", &[&p("b")]),
    ];
    // The first row starts at 14040 twips with the table's 10 twip top line and ends at 14200,
    // with room for the table's 10 twip bottom line below. The second row needs the line
    // between the rows and a line of 200 twips, and goes to the next page.
    let border = format!(
        "<w:tblBorders><w:top {SINGLE}/><w:bottom {SINGLE}/><w:insideH {SINGLE}/></w:tblBorders>"
    );
    let list = lay_out(&(filler(63) + &table(&border, &[2000], rows)), NORMAL, None);
    assert_eq!(find(&list, 'a').0, 0);
    assert_eq!(find(&list, 'b').0, 1);
    // The first row, now the last on its page, draws the table's bottom line below it.
    let foot = rects(&list, 0);
    assert!(
        foot.contains(&(du(1332), du(14200), du(2000), 2)),
        "{foot:?}"
    );
    // The second row starts the next page with the table's top line as its top border.
    assert!(rects(&list, 1).contains(&(du(1332), du(1440), du(2000), 2)));
}

#[test]
fn starts_a_page_with_the_top_line_of_a_cell_that_goes_on_with_a_merge() {
    // The second row goes on with the merge of the first column and sets no top line in its
    // second cell. It goes to the next page, where the merged cell draws its own top line and
    // the row takes the line's room.
    let line = format!("<w:tcBorders><w:top {SINGLE}/></w:tcBorders>");
    let start = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/>{line}</w:tcPr>{}"#,
        p("a")
    );
    let on = format!("<w:tcPr><w:vMerge/>{line}</w:tcPr><w:p/>");
    let none = format!(
        r#"<w:tcPr><w:tcBorders><w:top w:val="nil"/></w:tcBorders></w:tcPr>{}"#,
        p("d")
    );
    let rows: &[(&str, &[&str])] = &[("", &[&start, &p("b")]), ("", &[&on, &none])];
    // The first row runs from 14040 to 14250 twips, and the second does not fit below it.
    let list = lay_out(
        &(filler(63) + &table("", &[2000, 2000], rows)),
        NORMAL,
        None,
    );
    assert_eq!(find(&list, 'b').0, 0);
    let (page, _, y) = find(&list, 'd');
    assert_eq!((page, y), (1, base(1440 + 10)));
    let top = rects(&list, 1);
    assert!(
        top.iter().any(|&(_, y, _, h)| y == du(1440) && h == 2),
        "{top:?}"
    );
    // With an exact height of 160 twips, the first row ends at the page's foot and holds only
    // part of the merged cell's line, so the region carries its content onto the next page.
    // The carried line and the second row's line take the same top border there.
    let exact = r#"<w:trHeight w:val="160" w:hRule="exact"/>"#;
    let rows: &[(&str, &[&str])] = &[(exact, &[&start, &p("b")]), ("", &[&on, &none])];
    let list = lay_out(
        &(filler(64) + &table("", &[2000, 2000], rows)),
        NORMAL,
        None,
    );
    assert_eq!(find(&list, 'b').0, 0);
    assert_eq!((find(&list, 'a').0, find(&list, 'd').0), (1, 1));
    assert_eq!(find(&list, 'a').2, find(&list, 'd').2);
    assert_eq!(find(&list, 'd').2, base(1440 + 10));
}

#[test]
fn takes_the_lines_between_rows_in_a_table_above_the_top_margin() {
    // A floating table starts 630 twips above the top margin. Its rows below the first stand
    // above the margin too, but below a row of the table, so they take the 10 twip line between
    // rows and not the table's 60 twip top line.
    let props = format!(
        r#"<w:tblpPr w:tblpY="-630"/><w:tblBorders><w:top w:val="single" w:sz="24"/><w:insideH {SINGLE}/></w:tblBorders>"#
    );
    let rows: &[(&str, &[&str])] = &[("", &[&p("a")]), ("", &[&p("b")]), ("", &[&p("c")])];
    let list = lay_out(&table(&props, &[2000], rows), NORMAL, None);
    let (a, b, c) = (at(&list, 'a').1, at(&list, 'b').1, at(&list, 'c').1);
    assert!(b < base(1440), "{b}");
    // A row of 200 twips and a line of 10, within one step of the device grid.
    let row = base(1640 + 10) - base(1440);
    assert!((b - a - row).abs() <= 1, "{a} {b} {row}");
    assert!((c - b - row).abs() <= 1, "{b} {c} {row}");
}

#[test]
fn keeps_a_row_that_cannot_split_whole() {
    let tall = filler(3);
    let rows: &[(&str, &[&str])] = &[("<w:cantSplit/>", &[&format!("{tall}{}", p("z"))])];
    let list = lay_out(&(filler(62) + &table("", &[2000], rows)), NORMAL, None);
    assert_eq!(find(&list, 'z'), (1, 1440 * 1270, base(1440 + 600)));
    // A row at the top of a page that is taller than the page splits there.
    let tall = filler(70);
    let rows: &[(&str, &[&str])] = &[("<w:cantSplit/>", &[&format!("{tall}{}", p("z"))])];
    let list = lay_out(&table("", &[2000], rows), NORMAL, None);
    assert_eq!(find(&list, 'z'), (1, 1440 * 1270, base(1440 + 6 * 200)));
    // Below other lines, such a row moves to the next page and splits there.
    let list = lay_out(&(filler(62) + &table("", &[2000], rows)), NORMAL, None);
    assert_eq!(find(&list, 'z'), (2, 1440 * 1270, base(1440 + 6 * 200)));
}

#[test]
fn goes_on_with_a_row_over_three_pages() {
    // A page holds 64 lines of 200 twips. Of a cell of 150 lines and "z", 64 lines stand on
    // each of the first two pages, and "z" is the 23rd line of the third page.
    let cell = filler(150) + &p("z");
    let rows: &[(&str, &[&str])] = &[("", &[&cell, &p("a")])];
    let list = lay_out(&(table("", &[2000, 2000], rows) + &p("y")), NORMAL, None);
    assert_eq!(list.pages().len(), 3);
    assert_eq!(find(&list, 'a').0, 0);
    assert_eq!(find(&list, 'z'), (2, 1440 * 1270, base(1440 + 22 * 200)));
    // The paragraph after the table follows the row's last part.
    assert_eq!(find(&list, 'y').0, 2);
    assert_eq!(find(&list, 'y').2, base(1440 + 23 * 200));
}

#[test]
fn splits_a_row_of_a_table_in_a_long_row() {
    // The cell's 127 lines fill page 1 and all but one line of page 2. The table in the
    // cell comes next, with two lines in each of its two cells. Its row splits as a row of
    // the body does: the first line of each cell stays on page 2, and the second starts
    // the row's part on page 3.
    let pages_of = |row: &str| {
        let inner_rows: &[(&str, &[&str])] = &[(row, &[&(p("b") + &p("c")), &(p("d") + &p("e"))])];
        let cell = filler(127) + &table("", &[1000, 1000], inner_rows) + &p("z");
        let rows: &[(&str, &[&str])] = &[("", &[&cell, &p("a")])];
        let list = lay_out(&table("", &[2000, 2000], rows), NORMAL, None);
        assert_eq!(list.pages().len(), 3);
        ['b', 'c', 'd', 'e', 'z'].map(|label| find(&list, label).0)
    };
    assert_eq!(pages_of(""), [1, 2, 1, 2, 2]);
    // With `w:cantSplit` the row of the inner table goes to page 3 whole.
    assert_eq!(pages_of("<w:cantSplit/>"), [2, 2, 2, 2, 2]);
}

#[test]
fn breaks_a_table_in_a_cell_between_its_rows_on_each_page() {
    // A page holds 64 lines. The table in the cell has 150 rows of one line: 64 stand on
    // each of the pages 1 and 2, and 22 on page 3, with the line after the table.
    let row = |label: &str| ("", vec![p(label)]);
    let mut inner: Vec<(&str, Vec<String>)> = vec![row("b")];
    inner.extend((0..148).map(|_| row("x")));
    inner.push(row("c"));
    let cells: Vec<Vec<&str>> = inner
        .iter()
        .map(|(_, cells)| cells.iter().map(String::as_str).collect())
        .collect();
    let inner_rows: Vec<(&str, &[&str])> = cells.iter().map(|c| ("", c.as_slice())).collect();
    let cell = table("", &[2000], &inner_rows) + &p("z");
    let rows: &[(&str, &[&str])] = &[("", &[&cell])];
    let list = lay_out(&table("", &[2000], rows), NORMAL, None);
    assert_eq!(list.pages().len(), 3);
    assert_eq!(find(&list, 'b').0, 0);
    assert_eq!(find(&list, 'c').0, 2);
    assert_eq!(find(&list, 'z').0, 2);
    assert_eq!(find(&list, 'c').2, base(1440 + 21 * 200));
}

#[test]
fn moves_a_top_border_to_the_next_page_with_its_first_line() {
    // 64 lines leave less than a line on page 1, where the 0.5 pt line and its 1 pt space
    // alone have room. The border goes to page 2 with the text: page 1 has no line, and
    // the text of page 2 stands below the line, lower than a plain first line.
    let bordered = format!(
        r#"<w:p><w:pPr><w:pBdr><w:top {SINGLE} w:space="1"/></w:pBdr></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#
    );
    let list = lay_out(&(filler(64) + &bordered), NORMAL, None);
    let plain = lay_out(&(filler(64) + &p("b")), NORMAL, None);
    assert_eq!(find(&list, 'b').0, 1);
    assert_eq!(rects(&list, 0).len(), 0);
    assert_eq!(rects(&list, 1)[0].1, 300);
    assert!(find(&list, 'b').2 > find(&plain, 'b').2);
    // With one line less before it, the paragraph stays on page 1 with its border.
    let fits = lay_out(&(filler(63) + &bordered), NORMAL, None);
    assert_eq!(find(&fits, 'b').0, 0);
    assert_eq!(rects(&fits, 0).len(), 1);
}

#[test]
fn splits_a_row_that_cannot_split_in_a_table_with_a_placement() {
    // The table hangs on the text and is as wide as it, so it stays in the flow. From mode
    // 15 its row with `w:cantSplit` splits: "a" stays below 62 lines, and "z", four lines
    // lower, goes to the next page. In mode 14 the row moves whole.
    let cell = p("a") + &filler(3) + &p("z");
    let rows: &[(&str, &[&str])] = &[("<w:cantSplit/>", &[&cell])];
    let placed = table(
        r#"<w:tblpPr w:vertAnchor="text" w:tblpY="1"/><w:tblW w:w="9360" w:type="dxa"/>"#,
        &[9360],
        rows,
    );
    let body = filler(62) + &placed;
    let list = lay_out(&body, NORMAL, Some(15));
    assert_eq!(find(&list, 'a').0, 0);
    assert_eq!(find(&list, 'z').0, 1);
    let list = lay_out(&body, NORMAL, Some(14));
    assert_eq!(find(&list, 'a').0, 1);
}

#[test]
fn draws_the_bottom_line_of_a_cell_with_no_cell_below_once_above_a_moved_row() {
    // The first row starts at 14040 twips with the table's 10 twip top line and ends at 14200.
    // The second row leaves out the second grid column, so the first row draws the bottom line
    // of its second cell itself, and goes to the next page; the first row, now the last on its
    // page, draws the line of the table's outer edge below both cells again.
    let rows: &[(&str, &[&str])] = &[
        (
            r#"<w:trHeight w:val="160" w:hRule="exact"/>"#,
            &[&p("a"), &p("b")],
        ),
        (r#"<w:gridAfter w:val="1"/>"#, &[&p("c")]),
    ];
    let border = format!(
        "<w:tblBorders><w:top {SINGLE}/><w:bottom {SINGLE}/><w:insideH {SINGLE}/></w:tblBorders>"
    );
    let body = filler(63) + &table(&border, &[2000, 2000], rows);
    let list = lay_out(&body, NORMAL, None);
    assert_eq!(find(&list, 'a').0, 0);
    assert_eq!(find(&list, 'c').0, 1);
    let foot = rects(&list, 0);
    for x in [1332, 3332] {
        let line = (du(x), du(14200), du(2000), 2);
        assert_eq!(foot.iter().filter(|r| **r == line).count(), 1, "{foot:?}");
    }
    assert_eq!(super::doubled_lines(&list, 0), []);
}

#[test]
fn draws_only_the_outer_bottom_line_at_a_page_foot_over_a_column_that_the_next_row_leaves_out() {
    // As above, with a red inside line between the rows: the first row draws the red line
    // below its second cell, which the second row leaves out, before the second row moves to
    // the next page. The first row, now the last on its page, then draws the table's black
    // outer bottom line there, and the red line gives way to it.
    let rows: &[(&str, &[&str])] = &[
        (
            r#"<w:trHeight w:val="160" w:hRule="exact"/>"#,
            &[&p("a"), &p("b")],
        ),
        (r#"<w:gridAfter w:val="1"/>"#, &[&p("c")]),
    ];
    let border = format!(
        r#"<w:tblBorders><w:top {SINGLE}/><w:bottom {SINGLE}/><w:insideH {SINGLE} w:color="FF0000"/></w:tblBorders>"#
    );
    let body = filler(63) + &table(&border, &[2000, 2000], rows);
    let list = lay_out(&body, NORMAL, None);
    assert_eq!(find(&list, 'c').0, 1);
    let foot: Vec<(u8, i64)> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Rect(r) if r.y.units() / crate::grid::DOT == du(14200) => {
                Some((r.color.r, r.x.units() / crate::grid::DOT))
            }
            _ => None,
        })
        .collect();
    for x in [1332, 3332] {
        let at: Vec<u8> = foot.iter().filter(|r| r.1 == du(x)).map(|r| r.0).collect();
        assert_eq!(at, [0], "{foot:?}");
    }
}

#[test]
fn draws_the_line_below_a_repeated_header_once_where_its_next_row_leaves_a_column_out() {
    // The header row's next row leaves out the second grid column, so the header row draws
    // the bottom line of its second cell itself. The third row cannot split and goes to the
    // next page, below the repeated header, where its top line lies at the same place.
    let tall = r#"<w:cantSplit/><w:trHeight w:val="3000" w:hRule="exact"/>"#;
    let rows: &[(&str, &[&str])] = &[
        ("<w:tblHeader/>", &[&p("h"), &p("i")]),
        (r#"<w:gridAfter w:val="1"/>"#, &[&p("c")]),
        (tall, &[&p("d"), &p("e")]),
    ];
    let border = format!(
        "<w:tblBorders><w:top {SINGLE}/><w:bottom {SINGLE}/><w:insideH {SINGLE}/></w:tblBorders>"
    );
    let list = lay_out(
        &(filler(55) + &table(&border, &[2000, 2000], rows)),
        NORMAL,
        None,
    );
    assert_eq!(find(&list, 'c').0, 0);
    assert_eq!(find(&list, 'd').0, 1);
    assert_eq!(find_all(&list, 'h').len(), 2);
    // On the next page the header row takes 10 + 200 twips below the top margin, and the line
    // below it runs under both cells once.
    let next = rects(&list, 1);
    for x in [1332, 3332] {
        let line = (du(x), du(1440 + 210), du(2000), 2);
        assert_eq!(next.iter().filter(|r| **r == line).count(), 1, "{next:?}");
    }
    assert_eq!(super::doubled_lines(&list, 1), []);
}

#[test]
fn centers_a_cell_merged_over_two_header_rows_on_the_next_page_as_on_the_first() {
    // The first cell is merged over both header rows and centered, so its text lies below the
    // first row's top by half a row on every page where the header stands.
    let first = r#"<w:tcPr><w:vMerge w:val="restart"/><w:vAlign w:val="center"/></w:tcPr><w:p><w:r><w:t>m</w:t></w:r></w:p>"#;
    let cells = [p("h"), p("i"), p("c"), p("d")];
    let (top, below, body): (&[&str], &[&str], &[&str]) = (
        &[first, &cells[0]],
        &[MERGE_ON, &cells[1]],
        &[&cells[2], &cells[3]],
    );
    let mut rows = vec![("<w:tblHeader/>", top), ("<w:tblHeader/>", below)];
    rows.extend(std::iter::repeat_n(("", body), 90));
    let list = lay_out(&table("", &[2000, 2000], &rows), NORMAL, None);
    let (merged, header) = (find_all(&list, 'm'), find_all(&list, 'h'));
    assert_eq!((merged.len(), header.len(), merged[1].0), (2, 2, 1));
    assert_eq!(merged[0].2 - header[0].2, merged[1].2 - header[1].2);
    assert!(merged[0].2 > header[0].2);
}

#[test]
fn does_not_repeat_header_rows_above_a_remaining_header_row_when_header_block_splits() {
    // 64 lines of 10 pt fit on a page. Place 63 filler lines so only the first of two 10 pt
    // header rows fits on page 1 in mode 14, and the second header row starts page 2.
    let (h0, h1, body) = (p("H"), p("K"), p("b"));
    let (r0, r1, rb): (&[&str], &[&str], &[&str]) = (&[&h0], &[&h1], &[&body]);
    let mut rows = vec![("<w:tblHeader/>", r0), ("<w:tblHeader/>", r1)];
    rows.extend(std::iter::repeat_n(("", rb), 70));
    let doc = format!("{}{}", filler(63), table("", &[4000], &rows));
    let list = lay_out(&doc, NORMAL, Some(14));
    let h_pages: Vec<usize> = find_all(&list, 'H').into_iter().map(|p| p.0).collect();
    let k_pages: Vec<usize> = find_all(&list, 'K').into_iter().map(|p| p.0).collect();
    // H stands on page 0 only (NOT repeated on page 1 above K), then both H and K repeat on page 2
    // above the body rows that spill onto page 2.
    assert_eq!(h_pages, vec![0, 2]);
    assert_eq!(k_pages, vec![1, 2]);
}

/// A header cell whose own bottom line is 3 pt wide (60 twips), above rows that the table's
/// 0.5 pt `w:insideH` (10 twips) separates.
fn wide_header_cell(text: &str) -> String {
    format!(
        r#"<w:tcPr><w:tcBorders><w:bottom w:val="single" w:sz="24"/></w:tcBorders></w:tcPr>{}"#,
        p(text)
    )
}

/// Lays out a body in the compatibility mode `mode` on the base target with the variant
/// `below` of the row below repeated header rows.
fn lay_out_below_headers(body: &str, mode: Option<u32>, below: RowBelowHeaders) -> DisplayList {
    let target = on_base_with(|p| p.with_variant(below));
    pass_with(body, (NORMAL, mode), None, Numbering::default(), target).list
}

/// The variants and modes of the row below repeated header rows, with the room in twips that
/// the row gets there: the header's 60 twip line below mode 15 where the row meets the last
/// header row, else the 10 twip line between it and the row before it.
const BELOW_HEADERS: [(RowBelowHeaders, Option<u32>, i64); 4] = [
    (RowBelowHeaders::LastHeader, Some(14), 60),
    (RowBelowHeaders::LastHeader, None, 60),
    (RowBelowHeaders::LastHeader, Some(15), 10),
    (RowBelowHeaders::RowBefore, Some(14), 10),
];

/// The width of the widest line that starts at `y` twips on `page`: the table's place across
/// the page depends on the mode, by other rules.
fn widest_line(list: &DisplayList, page: usize, y: i64) -> Option<i64> {
    rects(list, page)
        .into_iter()
        .filter(|r| r.1 == du(y))
        .map(|r| r.3)
        .max()
}

/// The places of the rows of the table of
/// `meets_the_bottom_line_of_the_repeated_header_with_a_row_that_moves` in one variant and
/// mode, with `room` twips above the moved row's text below the repeated header.
fn check_the_row_that_moves(list: &DisplayList, room: i64, label: &str) {
    assert_eq!(find(list, 'c').0, 0);
    assert_eq!(find(list, 'd').0, 1);
    // On the first page the header's line takes 60 twips above the second row's text.
    assert_eq!(find(list, 'h').2, base(MOVES_HEADER_TOP));
    assert_eq!(find(list, 'c').2, base(MOVES_SECOND_TOP));
    // On the next page the header row takes 10 + 200 twips below the top margin.
    assert_eq!(find_all(list, 'h')[2].2, base(1440 + 10));
    assert_eq!(find(list, 'd').2, base(1440 + 210 + room), "{label}");
}

/// The tops in twips of the header row's text and of the second row's text on the first page
/// of the table of `meets_the_bottom_line_of_the_repeated_header_with_a_row_that_moves`.
const MOVES_HEADER_TOP: i64 = 11_000 + 1440 + 10;
const MOVES_SECOND_TOP: i64 = MOVES_HEADER_TOP + 200 + 60;

#[test]
fn meets_the_bottom_line_of_the_repeated_header_with_a_row_that_moves() {
    // The third row cannot split and goes to the next page, below the repeated header. Where
    // it meets the last header row, the line drawn above it there is the header's 3 pt
    // bottom line, as above the second row on the first page, and not the 0.5 pt line below
    // the second row on the page before; below mode 15 its text starts below that line.
    let header = wide_header_cell("h");
    let tall = filler(10);
    let rows: &[(&str, &[&str])] = &[
        ("<w:tblHeader/>", &[&header, &header]),
        ("", &[&p("c"), &p("c")]),
        ("<w:cantSplit/>", &[&(p("d") + &tall), &p("d")]),
    ];
    let border = format!(
        "<w:tblBorders><w:top {SINGLE}/><w:bottom {SINGLE}/><w:insideH {SINGLE}/></w:tblBorders>"
    );
    let body = filler(55) + &table(&border, &[2000, 2000], rows);
    for (below, mode, room) in BELOW_HEADERS {
        let list = lay_out_below_headers(&body, mode, below);
        check_the_row_that_moves(&list, room, &format!("{below:?} {mode:?}"));
        let below_header = widest_line(&list, 1, 1440 + 210);
        // Where the row meets the last header row, the line below the repeated header is the
        // header's own, in every mode; else it is the line below the row before.
        let expected = match below {
            RowBelowHeaders::LastHeader => widest_line(&list, 0, MOVES_HEADER_TOP + 200),
            RowBelowHeaders::RowBefore => widest_line(&list, 0, MOVES_SECOND_TOP + 200),
        };
        assert_eq!(below_header, expected, "{below:?} {mode:?}");
    }
    // The header's line is the wider one.
    let list = lay_out_below_headers(&body, Some(14), RowBelowHeaders::LastHeader);
    let (header_line, second_line) = (
        widest_line(&list, 0, MOVES_HEADER_TOP + 200),
        widest_line(&list, 0, MOVES_SECOND_TOP + 200),
    );
    assert!(header_line > second_line, "{header_line:?} {second_line:?}");
}

#[test]
fn meets_the_bottom_line_of_the_repeated_header_with_the_part_of_a_split_row() {
    let header = wide_header_cell("h");
    let lines = filler(69) + &p("z");
    let rows: &[(&str, &[&str])] = &[
        ("<w:tblHeader/>", &[&header, &header]),
        ("", &[&p("b"), &p("b")]),
        ("", &[&lines, &p("y")]),
    ];
    let border = format!("<w:tblBorders><w:insideH {SINGLE}/><w:bottom {SINGLE}/></w:tblBorders>");
    let body = table(&border, &[2000, 2000], rows) + &p("e");
    for (below, mode, room) in BELOW_HEADERS {
        let list = lay_out_below_headers(&body, mode, below);
        // The header takes 200 twips, its line 60 twips above the second row, and the 0.5 pt
        // line 10 twips above the third. Lines of 200 twips fit while they end above 14400
        // twips less the 10 twip border below the row.
        let pages: Vec<usize> = find_all(&list, 'q').iter().map(|g| g.0).collect();
        assert_eq!(pages, [vec![0; 62], vec![1; 7]].concat());
        let (page, _, y) = find(&list, 'b');
        assert_eq!((page, y), (0, base(1440 + 260)));
        // On the next page the part of the row starts below the room of its variant and mode.
        let (page, _, y) = find(&list, 'z');
        assert_eq!(
            (page, y),
            (1, base(1440 + 200 + room + 7 * 200)),
            "{below:?} {mode:?}"
        );
    }
}

/// Lays out a body in the compatibility mode `mode` on the base target, where the row below
/// repeated header rows meets the last of them and the part of a split row there keeps the
/// room of the variant `part`.
fn lay_out_split_part(body: &str, mode: Option<u32>, part: SplitPartBelowHeaders) -> DisplayList {
    let target = on_base_with(|p| {
        p.with_variant(RowBelowHeaders::LastHeader)
            .with_variant(part)
    });
    pass_with(body, (NORMAL, mode), None, Numbering::default(), target).list
}

#[test]
fn keeps_the_room_of_a_page_top_line_in_the_part_of_a_split_row_below_the_repeated_header() {
    // From mode 15, where the target says so, the part of the split row on the next page keeps
    // the room of the line that a row that starts a page takes: the table's 1 pt top line (20
    // twips), and no room without it, not that of the 0.5 pt line between rows (10 twips). The
    // other variant keeps that line's room, and below mode 15 the part keeps the room of the
    // header's 3 pt line (60 twips) in both.
    let header = wide_header_cell("h");
    let lines = filler(69) + &p("z");
    let rows: &[(&str, &[&str])] = &[
        ("<w:tblHeader/>", &[&header, &header]),
        ("", &[&p("b"), &p("b")]),
        ("", &[&lines, &p("y")]),
    ];
    let table_top = r#"<w:top w:val="single" w:sz="8"/>"#;
    let cases = [
        ("", Some(15), SplitPartBelowHeaders::PageTop, 0),
        (table_top, Some(15), SplitPartBelowHeaders::PageTop, 20),
        ("", Some(15), SplitPartBelowHeaders::RowBefore, 10),
        (table_top, Some(15), SplitPartBelowHeaders::RowBefore, 10),
        ("", Some(14), SplitPartBelowHeaders::PageTop, 60),
    ];
    for (top, mode, part, room) in cases {
        let border =
            format!("<w:tblBorders>{top}<w:insideH {SINGLE}/><w:bottom {SINGLE}/></w:tblBorders>");
        let body = table(&border, &[2000, 2000], rows) + &p("e");
        let list = lay_out_split_part(&body, mode, part);
        // On the next page the header row takes 200 twips below the table's top line; the
        // table's place across the page depends on the mode, by other rules.
        let top_line = if top.is_empty() { 0 } else { 20 };
        let header_top = 1440 + top_line;
        let header = find_all(&list, 'h')[2];
        assert_eq!((header.0, header.2), (1, base(header_top)));
        let next: Vec<_> = find_all(&list, 'q')
            .into_iter()
            .filter(|g| g.0 == 1)
            .collect();
        let lines_before = i64::try_from(next.len()).unwrap();
        let (page, _, y) = find(&list, 'z');
        assert_eq!(
            (page, y),
            (1, base(header_top + 200 + room + lines_before * 200)),
            "{top:?} {mode:?} {part:?}"
        );
    }
}

#[test]
fn splits_a_row_between_pages_below_the_repeated_header() {
    let lines = filler(69) + &p("z");
    let rows: &[(&str, &[&str])] = &[
        ("<w:tblHeader/>", &[&p("h"), &p("i")]),
        ("", &[&lines, &p("y")]),
    ];
    let border = format!("<w:tblBorders><w:insideH {SINGLE}/><w:bottom {SINGLE}/></w:tblBorders>");
    let list = lay_out(
        &(table(&border, &[2000, 2000], rows) + &p("e")),
        NORMAL,
        None,
    );
    // The header takes 200 twips and the second row starts with a 10 twip border. Lines of
    // 200 twips fit while they end above 14400 twips less the 10 twip border below the row.
    let pages: Vec<usize> = find_all(&list, 'q').iter().map(|g| g.0).collect();
    assert_eq!(pages, [vec![0; 63], vec![1; 6]].concat());
    assert_eq!(find(&list, 'y').0, 0);
    let headers = find_all(&list, 'h');
    assert_eq!(
        headers,
        vec![(0, 1440 * 1270, base(1440)), (1, 1440 * 1270, base(1440))]
    );
    assert_eq!(find(&list, 'z'), (1, 1440 * 1270, base(1650 + 6 * 200)));
    assert_eq!(
        find(&list, 'e'),
        (1, 1440 * 1270, base(1650 + 7 * 200 + 10))
    );
    // On the first page, the part of the row ends with the border below it.
    assert!(rects(&list, 0).contains(&(du(1332), du(1650 + 63 * 200), du(2000), 2)));
    assert!(rects(&list, 1).contains(&(du(1332), du(1650 + 7 * 200), du(2000), 2)));
}

#[test]
fn keeps_the_space_before_of_the_paragraph_that_starts_the_part_of_a_split_row() {
    let lines = filler(63) + &marked(r#"<w:spacing w:before="100"/>"#, "z") + &filler(5);
    let rows: &[(&str, &[&str])] = &[
        ("<w:tblHeader/>", &[&p("h"), &p("i")]),
        ("", &[&lines, &p("y")]),
    ];
    let border = format!("<w:tblBorders><w:insideH {SINGLE}/><w:bottom {SINGLE}/></w:tblBorders>");
    let list = lay_out(
        &(table(&border, &[2000, 2000], rows) + &p("e")),
        NORMAL,
        None,
    );
    // The first page holds 63 lines, as in the table without the space. The part on the next
    // page starts 1650 twips down, below the header, and "z" keeps its space before there.
    let pages: Vec<usize> = find_all(&list, 'q').iter().map(|g| g.0).collect();
    assert_eq!(pages, [vec![0; 63], vec![1; 5]].concat());
    assert_eq!(find(&list, 'z'), (1, 1440 * 1270, base(1650 + 100)));
}

#[test]
fn aligns_a_whole_cell_in_the_part_of_a_split_row_on_the_first_page() {
    let aligned = format!(r#"<w:tcPr><w:vAlign w:val="bottom"/></w:tcPr>{}"#, p("a"));
    let long = p("y").repeat(10);
    let rows: &[(&str, &[&str])] = &[("", &[&aligned, &long])];
    let list = lay_out(
        &(filler(60) + &table("", &[2000, 2000], rows)),
        NORMAL,
        None,
    );
    // The row starts at 13440 twips, and four lines of 200 twips stay on the first page, so
    // its part there ends at 14240. The one line of the aligned cell sits at its bottom.
    let pages: Vec<usize> = find_all(&list, 'y').iter().map(|g| g.0).collect();
    assert_eq!(pages, [vec![0; 4], vec![1; 6]].concat());
    let a = find(&list, 'a');
    assert_eq!((a.0, a.2), (0, base(14040)));
}

#[test]
fn aligns_a_split_cell_in_the_part_of_a_split_row_on_the_first_page_only() {
    // Column 1 has four 200-twip lines on page 0 (800 twips, ending at 14240; 960 twips fit
    // before the 14400 foot) and six on page 1 (1200 twips). Column 0 has a 200-twip line ('a')
    // on page 0 and an 800-twip line ('b') that does not fit in the remaining 760 twips, so
    // column 0 also splits across the page break with 600 twips free on page 0 and 400 twips
    // free on page 1.
    let tall_line = r#"<w:p><w:pPr><w:spacing w:line="800" w:lineRule="exact"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#;
    let aligned = format!(
        r#"<w:tcPr><w:vAlign w:val="bottom"/></w:tcPr>{}{tall_line}"#,
        p("a")
    );
    let long = p("y").repeat(10);
    let rows: &[(&str, &[&str])] = &[("", &[&aligned, &long])];
    let list = lay_out(
        &(filler(60) + &table("", &[2000, 2000], rows)),
        NORMAL,
        None,
    );
    // Page 0 part of the split cell aligns to the bottom of page 0's row part (14040 twips).
    let a = find(&list, 'a');
    assert_eq!((a.0, a.2), (0, base(14040)));
    // Page 1 continuation stays top-aligned at the top of page 1 (not shifted to the bottom of
    // page 1's 1200-twip row part).
    let b = find(&list, 'b');
    let top_aligned = {
        let top = format!(
            r#"<w:tcPr><w:vAlign w:val="top"/></w:tcPr>{}{tall_line}"#,
            p("a")
        );
        let top_rows: &[(&str, &[&str])] = &[("", &[&top, &long])];
        let top_list = lay_out(
            &(filler(60) + &table("", &[2000, 2000], top_rows)),
            NORMAL,
            None,
        );
        find(&top_list, 'b')
    };
    assert_eq!(b, top_aligned);
}

#[test]
fn moves_a_row_whose_lines_all_fit_but_whose_height_does_not() {
    let rows: &[(&str, &[&str])] = &[(r#"<w:trHeight w:val="600"/>"#, &[&p("a")])];
    let list = lay_out(&(filler(62) + &table("", &[2000], rows)), NORMAL, None);
    assert_eq!(find(&list, 'a').0, 1);
}

#[test]
fn moves_a_row_whole_when_widow_control_keeps_a_cell_off_the_page() {
    // Glyphs are 100 twips wide, so each word of 15 letters fills a line of the cell.
    let words = "bbbbbbbbbbbbbbb bbbbbbbbbbbbbbb bbbbbbbbbbbbbbb";
    let rows: &[(&str, &[&str])] = &[("", &[&p("a"), &p(words)])];
    let body = filler(62) + &table("", &[2000, 2000], rows);
    // 62 lines end at 13840 twips, so two lines of the row fit above 14400. Before Word 2013,
    // the row splits there and leaves the third line of the paragraph alone. From Word 2013
    // on, widow control keeps the paragraph whole, its cell keeps nothing on the first page,
    // and the whole row moves.
    assert_eq!(find(&lay_out(&body, NORMAL, Some(14)), 'a').0, 0);
    assert_eq!(find(&lay_out(&body, NORMAL, Some(15)), 'a').0, 1);
}

#[test]
fn keeps_widow_control_in_the_later_parts_of_a_split_cell_on_a_target_that_asks() {
    use crate::quirks::LaterPartWidows;
    // Glyphs are 100 twips wide, so each word of 15 letters fills a line of the cell.
    let words = "bbbbbbbbbbbbbbb bbbbbbbbbbbbbbb bbbbbbbbbbbbbbb";
    // 64 lines of 200 twips fit on a page. After 127 single lines, the first line of the
    // paragraph is the last line of the row's second part; after 126, its last line is the
    // first of the third part. Applied, widow control moves the paragraph whole to the third
    // part in both; ignored, the line stays alone.
    for (before, ignored) in [(127, [1, 2, 2]), (126, [1, 1, 2])] {
        let cell = p("q").repeat(before) + &p(words) + &p("z");
        let rows: &[(&str, &[&str])] = &[("", &[&cell])];
        let body = table("", &[2000], rows);
        for (widows, pages) in [
            (LaterPartWidows::Ignored, ignored),
            (LaterPartWidows::Applied, [2, 2, 2]),
        ] {
            let target = on_base_with(|p| p.with_variant(widows));
            let pass = pass_with(
                &body,
                (NORMAL, Some(15)),
                None,
                Numbering::default(),
                target,
            );
            let lines: Vec<usize> = find_all(&pass.list, 'b')
                .iter()
                .step_by(15)
                .map(|glyph| glyph.0)
                .collect();
            assert_eq!(lines, pages, "{widows:?} after {before} lines");
        }
    }
}

#[test]
fn fills_each_part_of_a_split_row_on_a_target_that_asks() {
    use crate::quirks::SplitRowFills;
    // A gray cell of one line beside a cell of 100 lines, of which 64 fit on the first page:
    // the row splits there, and the gray cell's content ends on the first page.
    let gray = r#"<w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/></w:tcPr>"#;
    let first = format!("{gray}{}", p("a"));
    let second = p("q").repeat(100);
    let rows: &[(&str, &[&str])] = &[("", &[&first, &second])];
    let body = table("", &[2000, 2000], rows);
    let gray_fills = |list: &DisplayList, page: usize| -> Vec<(i64, i64)> {
        list.pages()[page]
            .items()
            .iter()
            .filter_map(|item| match item {
                f_office_paint::Item::Rect(r) if r.color.r == 0xD9 => {
                    Some((r.y.units(), r.y.units() + r.height.units()))
                }
                _ => None,
            })
            .collect()
    };
    for fills in [SplitRowFills::Unfilled, SplitRowFills::EachPart] {
        let target = on_base_with(|p| p.with_variant(fills));
        let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        let lines: Vec<usize> = find_all(&pass.list, 'q').iter().map(|q| q.0).collect();
        assert_eq!(lines.iter().filter(|page| **page == 1).count(), 36);
        let (first, second) = (gray_fills(&pass.list, 0), gray_fills(&pass.list, 1));
        if fills == SplitRowFills::Unfilled {
            assert_eq!((first.len(), second.len()), (0, 0));
            continue;
        }
        // Each part is filled from the body's top, where the row starts, down to its last line.
        let twips = |twips: i64| twips * f_office_units::Length::UNITS_PER_TWIP;
        assert_eq!(first, [(twips(1440), twips(1440 + 64 * 200))]);
        assert_eq!(second, [(twips(1440), twips(1440 + 36 * 200))]);
    }
}

#[test]
fn paints_a_later_cells_fill_after_the_earlier_cells_part_in_each_part_of_a_split_row() {
    use crate::quirks::{CellPaintOrder, SplitRowFills};
    // A cell of 100 lines beside a gray cell of one line: the row splits after 64 lines, and
    // each part fills the gray cell. Where each cell paints its fill and then its content in
    // turn, the gray fill of each part comes after the first cell's lines of that part.
    let gray = r#"<w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/></w:tcPr>"#;
    let first = p("q").repeat(100);
    let second = format!("{gray}{}", p("a"));
    let rows: &[(&str, &[&str])] = &[("", &[&first, &second])];
    let body = table("", &[2000, 2000], rows);
    for order in [
        CellPaintOrder::RowFillsFirst,
        CellPaintOrder::EachCellInTurn,
    ] {
        let target = on_base_with(|p| p.with_variant(SplitRowFills::EachPart).with_variant(order));
        let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        for page in [0, 1] {
            let items = pass.list.pages()[page].items();
            let fill = items.iter().position(
                |item| matches!(item, f_office_paint::Item::Rect(r) if r.color.r == 0xD9),
            );
            let text = items.iter().position(
                |item| matches!(item, f_office_paint::Item::Glyphs(run) if run.text.contains('q')),
            );
            let (Some(fill), Some(text)) = (fill, text) else {
                panic!("page {page}: fill {fill:?}, text {text:?}");
            };
            let in_turn = order == CellPaintOrder::EachCellInTurn;
            assert_eq!(
                text < fill,
                in_turn,
                "{order:?}, page {page}: {text} {fill}"
            );
        }
    }
}

#[test]
fn keeps_the_later_part_whole_when_a_widow_break_of_the_part_before_comes_too_late() {
    use crate::layout::testing::AnchoredShape;
    use crate::quirks::LaterPartWidows;
    let words = "bbbbbbbbbbbbbbb ".repeat(6);
    // After a line of the body and 58 single lines of the cell, the forecast of widow control
    // sees room beside a narrow square wrap box, so it keeps five lines of the paragraph on the
    // first page and breaks before its fifth (index 4). When the second line's long word
    // overflows the narrowed piece beside that box, wrap placement drops it below the box past
    // the foot onto page 2 before index 4: the part-0 break no longer applies there, and all
    // five carried lines stay on page 2.
    let box_shape = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", 21 * 12_700),
        size: (40 * 12_700, 60 * 12_700),
        wrap: r#"<wp:wrapSquare wrapText="bothSides"/>"#,
        outline: None,
        text: None,
    }
    .drawing();
    let cell = p("q").repeat(57)
        + &format!("<w:p><w:r>{box_shape}<w:t>q</w:t></w:r></w:p>")
        + &p(&words)
        + &p("z");
    let rows: &[(&str, &[&str])] = &[("", &[&cell])];
    let body = p("a") + &table("", &[2000], rows);
    for widows in [LaterPartWidows::Ignored, LaterPartWidows::Applied] {
        let target = on_base_with(|p| p.with_variant(widows));
        let pass = pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            target,
        );
        let lines: Vec<usize> = find_all(&pass.list, 'b')
            .iter()
            .step_by(15)
            .map(|glyph| glyph.0)
            .collect();
        assert_eq!(lines, [0, 1, 1, 1, 1, 1], "{widows:?}");
    }
}

#[test]
fn moves_a_row_whole_when_the_space_after_of_kept_lines_does_not_fit() {
    // Three lines of 200 twips start at 13640 twips and end at 14240, above 14400. With
    // 200 twips after, the last line has no room, `w:keepLines` keeps the paragraph whole,
    // and the row moves. With 100 twips after, the row stays.
    let words = "bbbbbbbbbbbbbbb bbbbbbbbbbbbbbb bbbbbbbbbbbbbbb";
    let kept = |after: u32| {
        let cell = format!(
            r#"<w:p><w:pPr><w:keepLines/><w:spacing w:after="{after}"/></w:pPr><w:r><w:t>{words}</w:t></w:r></w:p>"#
        );
        let rows: &[(&str, &[&str])] = &[("", &[&p("a"), &cell])];
        lay_out(
            &(filler(61) + &table("", &[2000, 2000], rows)),
            NORMAL,
            Some(15),
        )
    };
    assert_eq!(find(&kept(200), 'a').0, 1);
    assert_eq!(find(&kept(100), 'a').0, 0);
}

#[test]
fn splits_a_row_whose_overflow_is_only_empty_paragraphs() {
    // Below 60 lines, the cell's "a" and three empty paragraphs fit above 14400 twips, and
    // three more empty paragraphs go to the next page, above the "z" after the table.
    let cell = p("a") + &"<w:p/>".repeat(6);
    let rows: &[(&str, &[&str])] = &[("", &[&cell])];
    let body = filler(60) + &table("", &[2000], rows) + &p("z");
    let list = lay_out(&body, NORMAL, None);
    assert_eq!(find(&list, 'a').0, 0);
    assert_eq!(find(&list, 'z'), (1, 1440 * 1270, base(1440 + 3 * 200)));
}

#[test]
fn splits_a_row_whose_overflow_is_only_its_last_empty_line() {
    // Below 63 lines, the cell's "a" fits, and only its empty last paragraph does not: it
    // starts the next page, above the "z" after the table.
    let cell = p("a") + "<w:p/>";
    let rows: &[(&str, &[&str])] = &[("", &[&cell])];
    let body = filler(63) + &table("", &[2000], rows) + &p("z");
    let list = lay_out(&body, NORMAL, None);
    assert_eq!(find(&list, 'a').0, 0);
    assert_eq!(find(&list, 'z'), (1, 1440 * 1270, base(1440 + 200)));
}

#[test]
fn splits_a_row_after_an_empty_first_paragraph() {
    // Below 63 lines, only the cell's empty first paragraph fits, and "a" starts the next page.
    let cell = "<w:p/>".to_owned() + &p("a") + "<w:p/>";
    let rows: &[(&str, &[&str])] = &[("", &[&cell])];
    let list = lay_out(&(filler(63) + &table("", &[2000], rows)), NORMAL, None);
    assert_eq!(find(&list, 'a'), (1, 1440 * 1270, base(1440)));
}

#[test]
fn moves_a_row_whose_minimum_height_does_not_fit() {
    // Below 63 lines, one line of the cell fits. A minimum height of 150 twips fits too, and
    // the row splits; one of 600 twips does not, and the row moves whole.
    let cell = p("a") + &p("b");
    let low: &[(&str, &[&str])] = &[(r#"<w:trHeight w:val="150"/>"#, &[&cell])];
    let list = lay_out(&(filler(63) + &table("", &[2000], low)), NORMAL, None);
    assert_eq!((find(&list, 'a').0, find(&list, 'b').0), (0, 1));
    // The part on the next page has the minimum height again: 300 twips, where the one
    // line of 200 twips needs less.
    let three = p("c") + &cell;
    let mid: &[(&str, &[&str])] = &[(r#"<w:trHeight w:val="300"/>"#, &[&three])];
    let body = filler(62) + &table("", &[2000], mid) + &p("z");
    let list = lay_out(&body, NORMAL, None);
    assert_eq!((find(&list, 'a').0, find(&list, 'b').0), (0, 1));
    assert_eq!(find(&list, 'z'), (1, 1440 * 1270, base(1440 + 300)));
    let tall: &[(&str, &[&str])] = &[(r#"<w:trHeight w:val="600"/>"#, &[&cell])];
    let list = lay_out(&(filler(63) + &table("", &[2000], tall)), NORMAL, None);
    assert_eq!(find(&list, 'a'), (1, 1440 * 1270, base(1440)));
}

#[test]
fn moves_a_row_of_which_no_line_fits() {
    let rows: &[(&str, &[&str])] = &[("", &[&(p("a") + &p("b"))])];
    let list = lay_out(&(filler(64) + &table("", &[2000], rows)), NORMAL, None);
    assert_eq!(find(&list, 'a'), (1, 1440 * 1270, base(1440)));
}

/// Lays out 60 lines and a row of one cell with the paragraphs "a", "z" and "y", which each
/// have `after` twips after. The row starts at 13440 twips.
fn spaced_row(after: u32) -> DisplayList {
    let spaced = |ch: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:after="{after}"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#
        )
    };
    let cell = spaced("a") + &spaced("z") + &spaced("y");
    let rows: &[(&str, &[&str])] = &[("", &[&cell])];
    lay_out(&(filler(60) + &table("", &[2000], rows)), NORMAL, None)
}

#[test]
fn keeps_a_last_line_in_a_split_row_only_with_its_space_after() {
    // With 300 twips after, the line "z" ends at 14140 twips and its space after at 14440,
    // below the bottom margin at 14400.
    let list = spaced_row(300);
    assert_eq!(find(&list, 'a').0, 0);
    assert_eq!(find(&list, 'z').0, 1);
    // With 250 twips after, the space after ends at 14340, and "z" stays.
    let list = spaced_row(250);
    assert_eq!(find(&list, 'z').0, 0);
    assert_eq!(find(&list, 'y').0, 1);
}

/// A cell that starts a merged cell, with one paragraph for each character of `lines`.
fn merge_start(lines: &str) -> String {
    let content: String = lines.chars().map(|ch| p(&ch.to_string())).collect();
    format!(r#"<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>{content}"#)
}

/// A cell that goes on with the merged cell above it.
const MERGE_ON: &str = "<w:tcPr><w:vMerge/></w:tcPr><w:p/>";

/// The page and the baseline of the first glyph of a character.
fn place(list: &DisplayList, ch: char) -> (usize, i64) {
    let (page, _, baseline) = find(list, ch);
    (page, baseline)
}

#[test]
fn carries_the_lines_of_a_merged_cell_on_to_the_next_page() {
    let merged = merge_start("abcd");
    let rows: &[(&str, &[&str])] = &[
        ("", &[&p("e"), &merged]),
        ("", &[&p("g"), MERGE_ON]),
        ("", &[&p("h"), &p("i")]),
    ];
    let list = lay_out(
        &(filler(62) + &table("", &[2000, 2000], rows)),
        NORMAL,
        None,
    );
    // The table starts at 13840 twips, and two lines of 200 twips fit above 14400. The
    // merged cell's other two lines start the next page.
    assert_eq!(place(&list, 'b'), (0, base(14040)));
    assert_eq!(place(&list, 'g'), (0, base(14040)));
    assert_eq!(place(&list, 'c'), (1, base(1440)));
    assert_eq!(place(&list, 'd'), (1, base(1640)));
    // The merged cell's last row splits to hold them, although its own cell fits, and the
    // next row stands below them.
    assert_eq!(place(&list, 'h'), (1, base(1840)));
}

/// The page and the exact baseline of each glyph of a character.
fn baselines(list: &DisplayList, ch: char) -> Vec<(usize, f_office_units::Length)> {
    let mut out = Vec::new();
    let pages = list.pages().iter().map(f_office_paint::Page::painted);
    for (page, painted) in pages.enumerate() {
        for item in painted {
            let f_office_paint::Painted::Glyphs(run) = item else {
                continue;
            };
            for glyph in &run.glyphs {
                if run
                    .glyph_text(glyph)
                    .is_some_and(|text| text.starts_with(ch))
                {
                    out.push((page, glyph.y));
                }
            }
        }
    }
    out
}

#[test]
fn moves_the_lines_that_a_merged_cell_carries_to_a_dot_on_a_target_that_does() {
    use crate::quirks::CarriedMergeMove;
    // The table starts at 13840 twips; the merged cell's first two rows fit above 14400 with
    // its lines `a` and `b`, and its last row moves to the next page, where the merged cell
    // carries its lines `c` and `d`. The table's borders, of a few eighths of a point, are no
    // whole number of dots, and the row that starts the next page stands below its top border
    // there.
    let merged = merge_start("abcd");
    let rows: &[(&str, &[&str])] = &[
        ("", &[&p("e"), &merged]),
        ("", &[&p("g"), MERGE_ON]),
        ("", &[&p("h"), MERGE_ON]),
        ("", &[&p("i"), &p("j")]),
    ];
    let mut checked = 0;
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).expect("the profile reads");
        let device = profile.device();
        let quirks = profile.quirks();
        if quirks.carried_merge_move != CarriedMergeMove::ToDot {
            continue;
        }
        checked += 1;
        let carried = |eighths: u32, rule| {
            let line = format!(r#"w:val="single" w:sz="{eighths}""#);
            let borders = format!(
                "<w:tblBorders><w:top {line}/><w:bottom {line}/><w:insideH {line}/></w:tblBorders>"
            );
            let body = filler(62) + &table(&borders, &[2000, 2000], rows);
            let carried = profile.with_variant(rule);
            let target = (carried.device(), carried.quirks());
            let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
            [baselines(&list, 'c')[0], baselines(&list, 'd')[0]]
        };
        let mut off = 0;
        for eighths in [2, 3, 4, 6] {
            for (page, baseline) in carried(eighths, CarriedMergeMove::ToDot) {
                assert_eq!((page, device.snap(baseline)), (1, baseline), "{eighths}");
            }
            let exact = carried(eighths, CarriedMergeMove::Exact);
            off += exact.iter().filter(|(_, y)| device.snap(*y) != *y).count();
        }
        // Moved by the exact distance, the carried lines lie off the dots with some borders.
        assert!(off > 0);
    }
    assert!(checked > 0);
}

#[test]
fn turns_the_text_of_a_merged_cell_over_its_part_before_a_page_break() {
    let merged = merge_start("ab").replace(
        r#"<w:vMerge w:val="restart"/>"#,
        r#"<w:vMerge w:val="restart"/><w:textDirection w:val="btLr"/>"#,
    );
    let rows: &[(&str, &[&str])] = &[
        ("", &[&p("e"), &merged]),
        ("", &[&p("g"), MERGE_ON]),
        ("", &[&p("h"), MERGE_ON]),
    ];
    let list = lay_out(
        &(filler(63) + &table("", &[2000, 2000], rows)),
        NORMAL,
        None,
    );
    // The table starts at 14040 twips, and its second row moves to the next page.
    assert_eq!(place(&list, 'e'), (0, base(14040)));
    assert_eq!(place(&list, 'g'), (1, base(1440)));
    // The region's text turns over its part on the first page: two lines side by side, the
    // first one left of the second, each reading up from the part's bottom.
    let ((a_page, ax, ay), (b_page, bx, by)) = (find(&list, 'a'), find(&list, 'b'));
    assert_eq!((a_page, b_page), (0, 0));
    assert!(ax < bx);
    assert_eq!(ay, by);
    assert!(ay > base(14040));
    assert!(super::run_of(&list, 'a').turn.is_some());
}

#[test]
fn grows_only_the_last_row_of_a_merged_cell_that_a_page_ends_in() {
    let merged = merge_start("abcd");
    let rows: &[(&str, &[&str])] = &[
        ("", &[&p("e"), &merged]),
        ("", &[&p("g"), MERGE_ON]),
        ("", &[&p("h"), MERGE_ON]),
        ("", &[&p("i"), &p("j")]),
    ];
    let list = lay_out(
        &(filler(63) + &table("", &[2000, 2000], rows)),
        NORMAL,
        None,
    );
    // The table starts at 14040 twips, where one line fits. The second row moves to the next
    // page, and the merged cell's other three lines go on at its top.
    assert_eq!(place(&list, 'a'), (0, base(14040)));
    assert_eq!(place(&list, 'b'), (1, base(1440)));
    assert_eq!(place(&list, 'd'), (1, base(1840)));
    // The rows beside them keep the heights of their own cells, and only the merged cell's
    // last row grows.
    assert_eq!(place(&list, 'g'), (1, base(1440)));
    assert_eq!(place(&list, 'h'), (1, base(1640)));
    assert_eq!(place(&list, 'i'), (1, base(2040)));
}

#[test]
fn leaves_a_merged_cell_out_of_the_height_of_a_split_row_on_the_next_page() {
    let merged = merge_start("abcde");
    let split: String = ["k", "l", "m"].map(p).concat();
    let rows: &[(&str, &[&str])] = &[
        ("", &[&merged, &split]),
        ("", &[MERGE_ON, &p("g")]),
        ("", &[MERGE_ON, &p("h")]),
        ("", &[&p("i"), &p("j")]),
    ];
    let list = lay_out(
        &(filler(62) + &table("", &[2000, 2000], rows)),
        NORMAL,
        None,
    );
    // The first row splits with two lines of each cell on the first page.
    assert_eq!(place(&list, 'l'), (0, base(14040)));
    assert_eq!(place(&list, 'm'), (1, base(1440)));
    assert_eq!(place(&list, 'c'), (1, base(1440)));
    assert_eq!(place(&list, 'e'), (1, base(1840)));
    // Its part on the next page is as tall as the cell that ends in it, and the next rows
    // stand beside the merged cell's lines.
    assert_eq!(place(&list, 'g'), (1, base(1640)));
    assert_eq!(place(&list, 'h'), (1, base(1840)));
    assert_eq!(place(&list, 'i'), (1, base(2040)));
}

/// The pages of the filler lines in a laid out document.
fn filler_pages(list: &DisplayList) -> Vec<usize> {
    find_all(list, 'q').iter().map(|g| g.0).collect()
}

#[test]
fn keeps_room_for_the_border_below_a_split_row() {
    let border = r#"<w:tblBorders><w:insideH w:val="single" w:sz="40"/><w:bottom w:val="single" w:sz="40"/></w:tblBorders>"#;
    let rows: &[(&str, &[&str])] = &[("", &[&p("h")]), ("", &[&filler(70)])];
    let list = lay_out(&table(border, &[2000], rows), NORMAL, None);
    // The lines start at 1640 + 100 twips and must end above 14400 - 100 twips.
    assert_eq!(filler_pages(&list), [vec![0; 62], vec![1; 8]].concat());
}

#[test]
fn keeps_room_for_the_bottom_margin_of_a_split_cell() {
    let margins = r#"<w:tblCellMar><w:bottom w:w="150" w:type="dxa"/></w:tblCellMar>"#;
    let rows: &[(&str, &[&str])] = &[("", &[&p("h")]), ("", &[&filler(70)])];
    let list = lay_out(&table(margins, &[2000], rows), NORMAL, None);
    // The lines start at 1440 + 350 twips and must end above 14400 - 150 twips.
    assert_eq!(filler_pages(&list), [vec![0; 62], vec![1; 8]].concat());
}

#[test]
fn gives_a_cell_without_lines_on_the_next_page_its_margins_there() {
    let wide = r#"<w:tcPr><w:tcMar><w:top w:w="300" w:type="dxa"/><w:bottom w:w="300" w:type="dxa"/></w:tcMar></w:tcPr><w:p/>"#;
    let rows: &[(&str, &[&str])] = &[("", &[&p("h"), &p("i")]), ("", &[&filler(64), wide])];
    let list = lay_out(&(table("", &[2000, 2000], rows) + &p("e")), NORMAL, None);
    // Both cells have the row's largest margins, 300 twips above and below. Four lines go to
    // the next page, where the other cell still has its 600 twips of margins.
    assert_eq!(filler_pages(&list), [vec![0; 60], vec![1; 4]].concat());
    assert_eq!(find(&list, 'e'), (1, 1440 * 1270, base(1440 + 600 + 800)));
}

#[test]
fn splits_rows_with_cell_margins() {
    let margins = r#"<w:tblCellMar><w:top w:w="20" w:type="dxa"/><w:bottom w:w="40" w:type="dxa"/></w:tblCellMar><w:tblBorders><w:insideH w:val="single" w:sz="8"/><w:bottom w:val="single" w:sz="8"/></w:tblBorders>"#;
    let left = filler(69) + &p("y");
    let right = filler(68) + &p("z");
    let rows: &[(&str, &[&str])] = &[("", &[&p("h"), &p("i")]), ("", &[&left, &right])];
    let list = lay_out(&table(margins, &[2000, 2000], rows), NORMAL, None);
    // The second row starts at 1440 + 260 twips with a 20 twip border and a 20 twip margin.
    // Lines fit while they end above 14400 less the 20 twip border and the 40 twip margin.
    let pages: Vec<usize> = find_all(&list, 'q').iter().map(|g| g.0).collect();
    assert_eq!(pages, [vec![0; 126], vec![1; 11]].concat());
    // On page 1, the border below the row comes after the bottom margin of the cells.
    let end = 1740 + 63 * 200 + 40;
    assert!(rects(&list, 0).contains(&(du(1332), du(end), du(2000), 4)));
    // On page 2, the row starts as a row that starts a page: without a line, since the table
    // has no top line, and the cells with their top margin.
    assert_eq!(at(&list, 'y').1, base(1440 + 20 + 6 * 200));
    assert_eq!(at(&list, 'z').1, base(1440 + 20 + 5 * 200));
    let bottom = 1460 + 7 * 200 + 40;
    assert!(rects(&list, 1).contains(&(du(1332), du(bottom), du(2000), 4)));
}

#[test]
fn lays_out_tables_in_headers_and_splits_rows_below_them() {
    // A header table of five lines from the 720 twip header distance ends at 1720 twips, so
    // the body starts there on every page.
    let lines: String = ["h", "i", "j", "k", "l"].map(p).concat();
    let header = table("", &[2000], &[("", &[&lines])]);
    let rows: &[(&str, &[&str])] = &[("", &[&filler(70)])];
    let list = lay_out_with_header(&table("", &[2000], rows), NORMAL, None, Some(&header));
    assert_eq!(find_all(&list, 'h').len(), 2);
    assert_eq!(at(&list, 'i').1, base(720 + 200));
    // Lines from 1720 twips fit while they end above 14400 twips: 63 on the first page.
    assert_eq!(filler_pages(&list), [vec![0; 63], vec![1; 7]].concat());
    let second: Vec<i64> = find_all(&list, 'q')
        .iter()
        .filter(|g| g.0 == 1)
        .map(|g| g.2)
        .collect();
    assert_eq!(second[0], base(1720));
}

#[test]
fn keeps_the_body_at_a_fixed_top_margin_below_a_deeper_header() {
    // The header table of five lines ends at 1720 twips. A top margin of 1440 twips pushes
    // the body below it, and the same margin written as a negative number keeps it at 1440.
    let lines: String = ["h", "i", "j", "k", "l"].map(p).concat();
    let header = table("", &[2000], &[("", &[&lines])]);
    let first = |top: i64| {
        let body = p("b") + &format!(r#"<w:sectPr><w:pgMar w:top="{top}"/></w:sectPr>"#);
        let list = lay_out_with_header(&body, NORMAL, None, Some(&header));
        at(&list, 'b').1
    };
    assert_eq!((first(1440), first(-1440)), (base(1720), base(1440)));
}

#[test]
fn continues_a_split_row_at_the_top_of_the_next_page() {
    // The first page has no header, and the header of the other pages pushes their body down
    // to 1720 twips.
    let lines: String = ["h", "i", "j", "k", "l"].map(p).concat();
    let header = table("", &[2000], &[("", &[&lines])]);
    let rows: &[(&str, &[&str])] = &[("", &[&filler(70)])];
    let body = table("", &[2000], rows) + "<w:sectPr><w:titlePg/></w:sectPr>";
    let list = lay_out_with_header(&body, NORMAL, None, Some(&header));
    assert_eq!(find_all(&list, 'h').len(), 1);
    assert_eq!(filler_pages(&list), [vec![0; 64], vec![1; 6]].concat());
    let second = find_all(&list, 'q')[64];
    assert_eq!((second.0, second.2), (1, base(1720)));
}

#[test]
fn lays_out_a_header_off_the_line_grid_of_its_section() {
    // On a grid of 18 pt, the body's line of 10 pt fills one step with its text in the middle,
    // 4 pt below the top margin, and the ascent of 8 pt (33 device dots) below that. The
    // header's line keeps its own height from the header distance.
    let grid = r#"<w:sectPr><w:docGrid w:type="lines" w:linePitch="360"/></w:sectPr>"#;
    let list = lay_out_with_header(&(p("b") + grid), NORMAL, None, Some(&p("h")));
    assert_eq!(at(&list, 'h').1, base(720));
    assert_eq!(at(&list, 'b').1, du(1440 + 80) + 33);
}

#[test]
fn shows_a_continued_merge_cell_without_a_merged_cell_above() {
    let cell = |merge: &str, text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/>{merge}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let table = |above: &str| {
        format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}</w:tr><w:tr>{}</w:tr></w:tbl>"#,
            cell(above, "A"),
            cell("<w:vMerge/>", "X")
        )
    };
    let shows_x = |above: &str| !find_all(&lay_out(&table(above), NORMAL, None), 'X').is_empty();
    // Below a cell that starts a merge, the continued cell shows nothing of its own.
    assert!(!shows_x(r#"<w:vMerge w:val="restart"/>"#));
    // Below a cell that merges nothing, it stands on its own.
    assert!(shows_x(""));
}

#[test]
fn lays_out_a_continued_merge_cell_below_a_plain_cell_in_its_own_row() {
    // A cell of two lines that merges nothing, above a cell that goes on with a merge: the
    // second cell stands on its own, so the first cell's row takes both of its lines and the
    // second cell's line lies a line or more below them, on the device's grid, not over the
    // first cell's second line.
    let cell = |merge: &str, paragraphs: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/>{merge}</w:tcPr>{paragraphs}</w:tc>"#
        )
    };
    let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let table = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}</w:tr><w:tr>{}</w:tr></w:tbl>"#,
        cell("", &(paragraph("A") + &paragraph("B"))),
        cell("<w:vMerge/>", &paragraph("X"))
    );
    let list = lay_out(&table, NORMAL, None);
    let (a, b, x) = (find(&list, 'A'), find(&list, 'B'), find(&list, 'X'));
    assert!(b.2 > a.2);
    assert!(x.2 - b.2 >= b.2 - a.2, "{a:?} {b:?} {x:?}");
}

#[test]
fn keeps_page_breaks_of_paragraphs_out_of_cells() {
    // Paragraphs kept with the next one, and a paragraph whose last line would stand alone,
    // split with their row where the lines stop fitting. The first paragraph of the cell is
    // not kept, so the row is not kept either.
    let kept = p("q") + &"<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>q</w:t></w:r></w:p>".repeat(2);
    let list = lay_out(
        &(filler(62) + &table("", &[2000], &[("", &[&kept])])),
        NORMAL,
        None,
    );
    assert_eq!(filler_pages(&list), [vec![0; 64], vec![1; 1]].concat());
    let lines = "<w:p><w:r><w:t>q</w:t><w:br/><w:t>q</w:t><w:br/><w:t>q</w:t></w:r></w:p>";
    let list = lay_out(
        &(filler(62) + &table("", &[2000], &[("", &[lines])])),
        NORMAL,
        None,
    );
    assert_eq!(filler_pages(&list), [vec![0; 64], vec![1; 1]].concat());
}

#[test]
fn aligns_a_merged_cell_that_a_page_break_splits_in_its_part_on_the_page() {
    use crate::quirks::SplitMergeAlign;
    let centered = r#"<w:vAlign w:val="center"/>"#;
    let start = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/>{centered}</w:tcPr>{}"#,
        p("a")
    );
    let on = format!("<w:tcPr><w:vMerge/>{centered}</w:tcPr><w:p/>");
    let rows: &[(&str, &[&str])] = &[
        ("", &[&p("e"), &start]),
        ("", &[&p("g"), &on]),
        ("", &[&p("h"), &on]),
        ("", &[&p("i"), &p("j")]),
    ];
    let body = filler(62) + &table("", &[2000, 2000], rows);
    // The table starts at 13840 twips, and two rows of 200 twips fit above 14400; the merged
    // cell's third row moves to the next page. Centered in its two rows on the page, its line
    // moves down by 100 twips; centered in its three rows, the third one laid out below the
    // page's end, by 200.
    for (align, down) in [
        (SplitMergeAlign::WholeCell, 200),
        (SplitMergeAlign::PagePart, 100),
    ] {
        let target = on_base_with(|p| p.with_variant(align));
        let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        assert_eq!(place(&pass.list, 'a'), (0, base(13840 + down)), "{align:?}");
        assert_eq!(place(&pass.list, 'h'), (1, base(1440)), "{align:?}");
    }
}

#[test]
fn moves_a_nested_row_whole_when_its_minimum_does_not_fit_on_a_target_that_asks() {
    use crate::quirks::NestedRowMinimum;
    // 61 lines end at 13640 twips, and the nested row of `a` ends at 13840: 560 twips are left,
    // room for two of the three lines of the next row and not for a minimum of 700 twips.
    for (height, rule, page) in [
        (700, NestedRowMinimum::Splits, 0),
        (700, NestedRowMinimum::MovesWhole, 1),
        (500, NestedRowMinimum::MovesWhole, 0),
    ] {
        let minimum = format!(r#"<w:trHeight w:val="{height}"/>"#);
        let lines = p("b") + &p("c") + &p("d");
        let rows: &[(&str, &[&str])] = &[("", &[&p("a")]), (&minimum, &[&lines])];
        let cell = table("", &[1800], rows) + "<w:p/>";
        let body = filler(61) + &table("", &[2000], &[("", &[&cell])]);
        let target = on_base_with(|p| p.with_variant(rule));
        let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        assert_eq!(
            place(&pass.list, 'a'),
            (0, base(13640)),
            "{height} {rule:?}"
        );
        let b = place(&pass.list, 'b');
        assert_eq!(b.0, page, "{height} {rule:?}");
        if page == 1 {
            assert_eq!(b.1, base(1440), "{height} {rule:?}");
            assert_eq!(place(&pass.list, 'c'), (1, base(1640)), "{height} {rule:?}");
        }
    }
}

#[test]
fn breaks_a_floating_table_of_the_body_at_the_foot_on_a_target_that_asks() {
    use crate::quirks::FloatingTableBreaks;
    let placement = r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="1440"/><w:tblW w:w="3000" w:type="dxa"/>"#;
    let (q, a, b) = (p("q"), p("a"), p("b"));
    let cells = [[q.as_str()], [a.as_str()], [b.as_str()]];
    let mut rows: Vec<(&str, &[&str])> = vec![("", &cells[0][..]); 64];
    rows.push(("", &cells[1][..]));
    rows.push(("", &cells[2][..]));
    let body = table(placement, &[3000], &rows) + &p("z");
    // 64 rows end at 14240 twips: the row of `a` starts above the body's end at 14400 and
    // ends below it. Whole, the table runs on past the foot and `z` stands beside its top.
    // Breaking from mode 15, `a` starts the next page; in mode 14 it stays, and `b` starts the
    // next page. Either way `z` goes on on the table's last page, beside its part there.
    for (breaks, mode, a_place, b_place, z_page) in [
        (
            FloatingTableBreaks::Whole,
            15,
            (0, base(14240)),
            (0, base(14440)),
            0,
        ),
        (
            FloatingTableBreaks::AcrossPages,
            15,
            (1, base(1440)),
            (1, base(1640)),
            1,
        ),
        (
            FloatingTableBreaks::AcrossPages,
            14,
            (0, base(14240)),
            (1, base(1440)),
            1,
        ),
    ] {
        let target = on_base_with(|p| p.with_variant(breaks));
        let pass = pass_with(
            &body,
            (NORMAL, Some(mode)),
            None,
            Numbering::default(),
            target,
        );
        let case = format!("{breaks:?} in mode {mode}");
        assert_eq!(place(&pass.list, 'a'), a_place, "{case}");
        assert_eq!(place(&pass.list, 'b'), b_place, "{case}");
        assert_eq!(place(&pass.list, 'z'), (z_page, base(1440)), "{case}");
    }
}

#[test]
fn keeps_a_framed_cell_paragraph_in_the_cell_on_a_target_whose_cells_hold_no_frames() {
    use crate::quirks::CellFrames;
    let framed = r#"<w:p><w:pPr><w:framePr w:wrap="around" w:hAnchor="page" w:vAnchor="page" w:x="6000" w:y="8000"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let body = table("", &[2000], &[("", &[&(framed.to_owned() + &p("b"))])]);
    // In a frame, `a` leaves the cell, and `b` takes its first line; in the cell's flow, `a`
    // takes the cell's first line and `b` the next one, 200 twips below.
    for (frames, b) in [(CellFrames::Framed, 1440), (CellFrames::InFlow, 1640)] {
        let target = on_base_with(|p| p.with_variant(frames));
        let pass = pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        assert_eq!(place(&pass.list, 'b'), (0, base(b)), "{frames:?}");
        let in_cell = place(&pass.list, 'a') == (0, base(1440));
        assert_eq!(in_cell, frames == CellFrames::InFlow, "{frames:?}");
    }
}

/// The rectangles of `color` that page `page` of `list` paints, also inside groups, each as
/// its top and bottom in twips.
fn filled(list: &DisplayList, page: usize, color: f_office_paint::Rgb) -> Vec<(i64, i64)> {
    fn walk(items: &[f_office_paint::Item], color: f_office_paint::Rgb, out: &mut Vec<(i64, i64)>) {
        for item in items {
            match item {
                f_office_paint::Item::Rect(r) if r.color == color => {
                    let twips = |length: f_office_units::Length| {
                        length.units() / f_office_units::Length::UNITS_PER_TWIP
                    };
                    out.push((twips(r.y), twips(r.y + r.height)));
                }
                f_office_paint::Item::Group(group) => walk(&group.items, color, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(list.pages()[page].items(), color, &mut out);
    out
}

#[test]
fn fills_the_merged_column_of_a_table_in_a_cell_on_each_part_of_the_cell() {
    // A table in a cell whose first column is one shaded merged region of ten rows. The row
    // of the outer table starts four lines above the page's end and splits, and the rows of
    // the inner table that do not fit go on in the cell's part on the next page, where the
    // region's cells keep their fill.
    let shade = r#"<w:shd w:val="clear" w:color="auto" w:fill="4472C4"/>"#;
    let start = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/>{shade}</w:tcPr>{}"#,
        p("a")
    );
    let on = format!(r"<w:tcPr><w:vMerge/>{shade}</w:tcPr><w:p/>");
    let (b, c) = (p("b"), p("c"));
    let mut rows: Vec<(&str, &[&str])> = Vec::new();
    let first = [start.as_str(), b.as_str()];
    let later = [on.as_str(), c.as_str()];
    rows.push(("", &first));
    rows.extend(std::iter::repeat_n(("", &later[..]), 9));
    let inner = table("", &[1000, 1000], &rows) + "<w:p/>";
    let body = filler(60) + &table("", &[2500], &[("", &[&inner])]);
    let list = lay_out(&body, NORMAL, None);
    let pages: Vec<usize> = find_all(&list, 'c').iter().map(|glyph| glyph.0).collect();
    assert!(pages.contains(&0) && pages.contains(&1), "{pages:?}");
    let blue = f_office_paint::Rgb {
        r: 0x44,
        g: 0x72,
        b: 0xC4,
    };
    let shaded: Vec<bool> = (0..2)
        .map(|page| !filled(&list, page, blue).is_empty())
        .collect();
    assert_eq!(shaded, [true, true]);
}

#[test]
fn fills_a_shaded_paragraph_that_a_split_row_moves_to_the_next_page_around_its_line() {
    // A cell of four lines and a shaded paragraph after them. The row starts four lines above
    // the page's end, so the shaded paragraph's line does not fit, and it goes on in the row's
    // part on the next page. Its fill lies there, around its line, and nothing of its color
    // stays on the first page.
    let shaded = r#"<w:p><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/></w:pPr><w:r><w:t>s</w:t></w:r></w:p>"#;
    let cell = p("a") + &p("b") + &p("c") + &p("d") + shaded;
    let body = filler(60) + &table("", &[2000], &[("", &[&cell])]);
    let list = lay_out(&body, NORMAL, None);
    assert_eq!(find(&list, 'd').0, 0);
    let (page, _, baseline) = find(&list, 's');
    assert_eq!(page, 1);
    let yellow = f_office_paint::Rgb {
        r: 0xFF,
        g: 0xFF,
        b: 0,
    };
    assert_eq!(filled(&list, 0, yellow), []);
    let fills = filled(&list, 1, yellow);
    assert_eq!(fills.len(), 1, "{fills:?}");
    let (top, bottom) = fills[0];
    assert!(
        du(top) < baseline && baseline < du(bottom),
        "{fills:?} {baseline}"
    );
}

#[test]
fn split_row_uses_each_page_footer_bottom_under_title_pg() {
    use crate::layout::testing::Fake;
    use crate::testing::{WordParts, docx};

    // Page 1 has no footer (`w:titlePg`); pages 2+ have an 8-line default footer that reaches
    // well above the 1-inch bottom margin. A single-row table spanning 3 pages must keep page 1's
    // full capacity and break higher on page 2 above the default footer.
    let footer: String = (0..8).map(|_| p("f")).collect();
    let rows: &[(&str, &[&str])] = &[("", &[&filler(135)])];
    let sect = r#"<w:sectPr><w:footerReference w:type="default" r:id="fDef"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:titlePg/></w:sectPr>"#;
    let body = table("", &[2000], rows) + sect;
    let bytes = docx(&body)
        .plain_styles()
        .word_part("fDef", "footer", "footer1.xml", "ftr", &footer)
        .zip()
        .unwrap();
    let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &pkg,
        (&Fake, &crate::ArtPictures::new()),
        &crate::Options::base(),
    )
    .unwrap()
    .value;
    let pages = filler_pages(&list);
    let p0 = pages.iter().filter(|&&p| p == 0).count();
    let p1 = pages.iter().filter(|&&p| p == 1).count();
    let p2 = pages.iter().filter(|&&p| p == 2).count();
    assert_eq!(p0 + p1 + p2, 135, "{p0} {p1} {p2}");
    assert!(
        p1 < p0,
        "page 2 should break higher above default footer: p0={p0} p1={p1}"
    );
    assert!(p2 > 0, "remaining lines should spill onto page 3");
}

#[test]
fn split_row_uses_even_and_odd_headers_and_footers_on_later_pages() {
    use crate::layout::testing::Fake;
    use crate::testing::{WordParts, docx};

    // With `w:evenAndOddHeaders`, page 2 (even) has both a tall header and a tall footer while
    // pages 1 and 3 (odd) have neither. Page 2 must start lower and hold fewer lines than page 1,
    // and page 3 must return to the normal top margin rather than reusing page 2's header top.
    let tall_h: String = (0..8).map(|_| p("h")).collect();
    let tall_f: String = (0..8).map(|_| p("f")).collect();
    let rows: &[(&str, &[&str])] = &[("", &[&filler(140)])];
    let sect = r#"<w:sectPr><w:headerReference w:type="even" r:id="hEven"/><w:footerReference w:type="even" r:id="fEven"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    let body = table("", &[2000], rows) + sect;
    let bytes = docx(&body)
        .plain_styles()
        .word_part(
            "settings",
            "settings",
            "settings.xml",
            "settings",
            "<w:evenAndOddHeaders/>",
        )
        .word_part("hEven", "header", "header1.xml", "hdr", &tall_h)
        .word_part("fEven", "footer", "footer1.xml", "ftr", &tall_f)
        .zip()
        .unwrap();
    let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let list = crate::layout(
        &pkg,
        (&Fake, &crate::ArtPictures::new()),
        &crate::Options::base(),
    )
    .unwrap()
    .value;
    let glyphs = find_all(&list, 'q');
    let first_on = |page: usize| glyphs.iter().find(|g| g.0 == page).map(|g| g.2).unwrap();
    let count_on = |page: usize| glyphs.iter().filter(|g| g.0 == page).count();
    let (p0, p1, p2) = (count_on(0), count_on(1), count_on(2));
    assert_eq!(p0 + p1 + p2, 140, "{p0} {p1} {p2}");
    assert!(
        p1 < p0,
        "even page 2 should fit fewer lines: p0={p0} p1={p1}"
    );
    assert!(
        first_on(1) > first_on(0),
        "even page 2 should start below its tall header: p0={} p1={}",
        first_on(0),
        first_on(1)
    );
    assert_eq!(
        first_on(2),
        first_on(0),
        "odd page 3 must return to normal top margin"
    );
}

#[test]
fn resets_open_vmerge_bounds_and_aligns_page_part_when_nested_table_breaks_across_pages() {
    use crate::quirks::SplitMergeAlign;

    // A nested 2-column table inside a splitting outer row whose 4-row `w:vMerge` region breaks
    // 2/2 across pages 1 and 2. Page 1 centers the merged cell ("m") within its page-1 rows,
    // and page 2 resets the region's bottom so the closing row takes its own height rather than
    // stretching down to page 1's bottom coordinate.
    let tr = |c1_pr: &str, c1_body: &str, c2: &str| {
        format!(
            r#"<w:tr><w:trPr><w:trHeight w:val="600"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="1000" w:type="dxa"/>{c1_pr}</w:tcPr>{c1_body}</w:tc><w:tc><w:tcPr><w:tcW w:w="1000" w:type="dxa"/></w:tcPr>{c2}</w:tc></w:tr>"#
        )
    };
    let rows = tr(
        r#"<w:vMerge w:val="restart"/><w:vAlign w:val="center"/>"#,
        &p("m"),
        &p("a"),
    ) + &tr("<w:vMerge/>", "<w:p/>", &p("b"))
        + &tr("<w:vMerge/>", "<w:p/>", &p("c"))
        + &tr("<w:vMerge/>", "<w:p/>", &p("d"))
        + &tr("", "<w:p/>", &p("e"));
    let inner = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/></w:tblGrid>{rows}</w:tbl>"#
    );
    // 57 filler lines (11400 twips) + 1440 top = 12840 -> leaves 1560 twips (2.6 rows of 600 twips)
    // on page 1, so rows a,b stay on page 1 and c,d,e continue on page 2.
    let outer = table("", &[2500], &[("", &[&(filler(57) + &inner + &p("z"))])]);
    let target = on_base_with(|p| p.with_variant(SplitMergeAlign::PagePart));
    let list = pass_with(
        &outer,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    )
    .list;
    let (merged, r1, r2, r3, r4, r5, after) = (
        find(&list, 'm'),
        find(&list, 'a'),
        find(&list, 'b'),
        find(&list, 'c'),
        find(&list, 'd'),
        find(&list, 'e'),
        find(&list, 'z'),
    );
    assert_eq!((merged.0, r1.0, r2.0), (0, 0, 0));
    assert_eq!((r3.0, r4.0, r5.0, after.0), (1, 1, 1, 1));
    // Page-1 merged cell "m" is vertically centered below "a".
    assert!(
        merged.2 > r1.2 && merged.2 < r2.2,
        "merged={merged:?} r1={r1:?} r2={r2:?}"
    );
    // Closing row "d" is 600 twips tall (same step as c->d), not stretched to page 1's bottom.
    assert_eq!(r5.2 - r4.2, r4.2 - r3.2, "r3={r3:?} r4={r4:?} r5={r5:?}");
}

/// Every border of a table: its outer lines and its inside lines, single and 0.5 pt wide.
fn every_border() -> String {
    format!(
        "<w:tblBorders><w:top {SINGLE}/><w:left {SINGLE}/><w:bottom {SINGLE}/><w:right {SINGLE}/><w:insideH {SINGLE}/><w:insideV {SINGLE}/></w:tblBorders>"
    )
}

/// A filled rectangle's left edge, top, width and height in device dots.
type Dots = (i64, i64, i64, i64);

/// The pairs of filled rectangles of page `page` of `list` that lie on each other and are not
/// the same rectangle drawn again, as a junction square drawn twice is.
fn lying_on_each_other(list: &DisplayList, page: usize) -> Vec<(Dots, Dots)> {
    let all = rects(list, page);
    let mut pairs = Vec::new();
    for (i, a) in all.iter().enumerate() {
        for b in all.iter().skip(i + 1) {
            let meet = a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3;
            if meet && a != b {
                pairs.push((*a, *b));
            }
        }
    }
    pairs
}

/// The rectangles of the first page of `list` whose top is `top` dots, and how many squares
/// stand at each place among them, from left to right.
fn line_at(list: &DisplayList, top: i64) -> (Vec<Dots>, Vec<usize>) {
    let line: Vec<_> = (rects(list, 0).into_iter())
        .filter(|r| r.1 == top)
        .collect();
    let mut places: Vec<i64> = line.iter().filter(|r| r.2 == r.3).map(|r| r.0).collect();
    places.sort_unstable();
    let mut counts: Vec<(i64, usize)> = Vec::new();
    for x in places {
        match counts.last_mut() {
            Some((at, count)) if *at == x => *count += 1,
            _ => counts.push((x, 1)),
        }
    }
    (line, counts.into_iter().map(|(_, count)| count).collect())
}

#[test]
fn cuts_the_line_at_a_page_s_foot_at_its_junctions_on_a_target_that_does() {
    // Two rows of two cells of 160 and 400 twips exactly, which cannot split: after 63 lines
    // the first row ends at 14200 twips and the second goes to the next page, so the first
    // row, now the last on its page, draws the table's bottom line below it. Drawn whole, it
    // is one line for each cell, from the outer edge of its left line to the outer edge of its
    // right line, and the two lie on each other at the middle line. Cut, it is two pieces
    // between three junction squares: each corner twice, where the side line and the bottom
    // line end, and the middle once, where only the middle line ends.
    let row =
        |twips: u32| format!(r#"<w:cantSplit/><w:trHeight w:val="{twips}" w:hRule="exact"/>"#);
    let (short, tall) = (row(160), row(400));
    let rows: &[(&str, &[&str])] = &[(&short, &[&p("a"), &p("b")]), (&tall, &[&p("c"), &p("d")])];
    let body = filler(63) + &table(&every_border(), &[2000, 2000], rows);
    let cases = [
        (PagePartJunctions::Whole, 2, vec![], true),
        (PagePartJunctions::Cut, 7, vec![2, 1, 2], false),
    ];
    for (junctions, pieces, squares, lying) in cases {
        let target = on_base_with(|p| p.with_variant(junctions));
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        assert_eq!((find(&list, 'a').0, find(&list, 'c').0), (0, 1));
        let (foot, counts) = line_at(&list, du(14200));
        assert_eq!((foot.len(), counts), (pieces, squares), "{foot:?}");
        assert_eq!(!lying_on_each_other(&list, 0).is_empty(), lying);
    }
}

#[test]
fn cuts_the_lines_of_each_part_of_a_split_row_at_their_junctions_on_a_target_that_does() {
    // A first row of 160 twips exactly and a second row whose first cell holds 100 lines,
    // which splits between the pages, with every border.
    let first = r#"<w:trHeight w:val="160" w:hRule="exact"/>"#;
    let lines = p("q").repeat(100);
    let rows: &[(&str, &[&str])] = &[
        (first, &[&p("a"), &p("b")]),
        ("", &[&lines, &p("d")]),
        ("", &[&p("e"), &p("f")]),
    ];
    let body = table(&every_border(), &[2000, 2000], rows);
    for junctions in [PagePartJunctions::Whole, PagePartJunctions::Cut] {
        let target = on_base_with(|p| p.with_variant(junctions));
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        assert_eq!((find(&list, 'a').0, find(&list, 'e').0), (0, 1));
        let pages = [lying_on_each_other(&list, 0), lying_on_each_other(&list, 1)];
        if junctions == PagePartJunctions::Whole {
            // The parts' vertical lines run through their top and bottom lines.
            assert!(pages.iter().all(|pairs| !pairs.is_empty()));
        } else {
            assert_eq!(pages, [vec![], vec![]]);
        }
    }
}

/// The rectangles of page `page` of `list` that end within 24 dots above the bottom of its
/// lowest rectangle across, cut at 24 dots above it and placed from that bottom, in order: the
/// line there, its squares and the ends of the vertical lines that meet it.
fn lowest_line(list: &DisplayList, page: usize) -> Vec<(i64, i64, i64, i64)> {
    let all = rects(list, page);
    let bottom = all.iter().filter(|r| r.2 > r.3).map(|r| r.1 + r.3).max();
    let bottom = bottom.unwrap_or_default();
    let mut line: Vec<_> = (all.into_iter())
        .filter(|r| (bottom - 24 + 1..=bottom).contains(&(r.1 + r.3)))
        .map(|r| (r.0, r.1.max(bottom - 24) - bottom, r.2, r.1 + r.3 - bottom))
        .collect();
    line.sort_unstable();
    line
}

#[test]
fn draws_a_thick_or_double_line_at_a_page_s_foot_as_at_the_table_s_end_on_a_target_that_cuts() {
    // Every border, with a bottom line of 1.5 pt or a double line, which start below the end
    // of the row above them, on a target that rounds the centers of a table's lines and places
    // a compound line as a whole. The first row ends the first page and the second row, which
    // cannot split, ends the table on the next page.
    let row =
        |twips: u32| format!(r#"<w:cantSplit/><w:trHeight w:val="{twips}" w:hRule="exact"/>"#);
    let (short, tall) = (row(160), row(400));
    let rows: &[(&str, &[&str])] = &[(&short, &[&p("a"), &p("b")]), (&tall, &[&p("c"), &p("d")])];
    for bottom in [r#"w:val="single" w:sz="12""#, r#"w:val="double" w:sz="4""#] {
        let borders = format!(
            "<w:tblBorders><w:top {SINGLE}/><w:left {SINGLE}/><w:bottom {bottom}/><w:right {SINGLE}/><w:insideH {SINGLE}/><w:insideV {SINGLE}/></w:tblBorders>"
        );
        let body = filler(62) + &table(&borders, &[2000, 2000], rows);
        let target = on_base_with(|p| {
            (p.with_variant(PagePartJunctions::Cut))
                .with_variant(TableLines::RoundsCenters)
                .with_variant(CompoundTableLines::WholeBorder)
        });
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        assert_eq!((find(&list, 'a').0, find(&list, 'c').0), (0, 1));
        // The vertical lines run on to the line's top in one piece, and the line and its
        // squares are those of the table's end.
        assert_eq!(lowest_line(&list, 0), lowest_line(&list, 1), "{bottom}");
    }
}

#[test]
fn recuts_vmerge_content_at_the_last_fitted_row_on_the_page() {
    // Page body is 12,960 twips (64 lines of 200 twips = 12,800 twips). After 61 lines
    // (12,200 twips), 760 twips remain: R0 (480 twips) fits while R1 (cantSplit, 600 twips)
    // moves whole to page 1. The vMerge cell has three 200-twip lines (600 twips <= 760 twips),
    // so only the two lines fitting inside R0 stay on page 0 and the third carries to page 1.
    let line = |ch: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#
        )
    };
    let merged = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/><w:vAlign w:val="center"/></w:tcPr>{}{}{}"#,
        line("a"),
        line("b"),
        line("c"),
    );
    let cont = "<w:tcPr><w:vMerge/></w:tcPr><w:p/>";
    let r0 = r#"<w:trHeight w:val="480" w:hRule="atLeast"/>"#;
    let r1 = r#"<w:cantSplit/><w:trHeight w:val="600" w:hRule="atLeast"/>"#;
    let rows: &[(&str, &[&str])] = &[(r0, &[&merged, &line("x")]), (r1, &[cont, &line("y")])];
    let body = filler(61) + &table("", &[2000, 2000], rows);
    let list = lay_out(&body, NORMAL, None);
    assert_eq!(
        (
            find(&list, 'a').0,
            find(&list, 'b').0,
            find(&list, 'c').0,
            find(&list, 'x').0,
            find(&list, 'y').0,
        ),
        (0, 0, 1, 0, 1)
    );
}

#[test]
fn widow_control_in_mode_15_moves_recut_vmerge_paragraph_to_next_page() {
    // Same geometry as above in compatibility mode 15 with a single 3-line paragraph
    // (widowControl on by default): re-cutting at R0's 480-twip bottom leaves line 3 as a
    // widow, so widow/orphan control moves all three lines onto page 1.
    let para = r#"<w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t><w:br/><w:t>b</w:t><w:br/><w:t>c</w:t></w:r></w:p>"#;
    let cont = "<w:tcPr><w:vMerge/></w:tcPr><w:p/>";
    let r0 = r#"<w:trHeight w:val="480" w:hRule="atLeast"/>"#;
    let r1 = r#"<w:cantSplit/><w:trHeight w:val="600" w:hRule="atLeast"/>"#;
    let rows: &[(&str, &[&str])] = &[(r0, &[para, &p("x")]), (r1, &[cont, &p("y")])];
    let body = filler(61) + &table("", &[2000, 2000], rows);
    let list = lay_out(&body, NORMAL, Some(15));
    assert_eq!(
        (
            find(&list, 'x').0,
            find(&list, 'a').0,
            find(&list, 'b').0,
            find(&list, 'c').0,
            find(&list, 'y').0,
        ),
        (0, 1, 1, 1, 1)
    );
}

#[test]
fn recut_vmerge_keeps_first_line_when_row_is_shorter_than_line() {
    // When R0 (160 twips) is shorter than the first 200-twip line of a mode 14 vMerge cell,
    // line 0 still stays on page 0 and only the following line carries to page 1.
    let line = |ch: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#
        )
    };
    let short_line = |ch: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="120" w:lineRule="exact"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#
        )
    };
    let merged = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>{}{}"#,
        line("a"),
        line("b"),
    );
    let cont = "<w:tcPr><w:vMerge/></w:tcPr><w:p/>";
    let r0 = r#"<w:trHeight w:val="160" w:hRule="atLeast"/>"#;
    let r1 = r#"<w:cantSplit/><w:trHeight w:val="800" w:hRule="atLeast"/>"#;
    let rows: &[(&str, &[&str])] = &[
        (r0, &[&merged, &short_line("x")]),
        (r1, &[cont, &line("y")]),
    ];
    let body = filler(61) + &table("", &[2000, 2000], rows);
    let list = lay_out(&body, NORMAL, None);
    assert_eq!(
        (
            find(&list, 'a').0,
            find(&list, 'b').0,
            find(&list, 'x').0,
            find(&list, 'y').0,
        ),
        (0, 1, 0, 1)
    );
}
