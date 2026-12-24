//! Adjacent tables that Word for Windows lays out as one table (`AdjacentTables::Joined`).

use f_office_paint::{DisplayList, Item, Rgb};

use crate::grid::DOT;
use crate::layout::testing::{NORMAL, filler, find_all, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::AdjacentTables;

const GRAY_BORDERS: &str = concat!(
    "<w:tblBorders>",
    r#"<w:top w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
    r#"<w:left w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
    r#"<w:bottom w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
    r#"<w:right w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
    r#"<w:insideH w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
    r#"<w:insideV w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
    "</w:tblBorders>",
);

const RED_THICK_BORDERS: &str = concat!(
    "<w:tblBorders>",
    r#"<w:top w:val="single" w:sz="16" w:space="0" w:color="FF0000"/>"#,
    r#"<w:left w:val="single" w:sz="16" w:space="0" w:color="FF0000"/>"#,
    r#"<w:bottom w:val="single" w:sz="16" w:space="0" w:color="FF0000"/>"#,
    r#"<w:right w:val="single" w:sz="16" w:space="0" w:color="FF0000"/>"#,
    r#"<w:insideH w:val="single" w:sz="16" w:space="0" w:color="FF0000"/>"#,
    r#"<w:insideV w:val="single" w:sz="16" w:space="0" w:color="FF0000"/>"#,
    "</w:tblBorders>",
);

const FIXED_LOOK: &str = concat!(
    r#"<w:tblLayout w:type="fixed"/>"#,
    r#"<w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/>"#,
);

fn plain_table(extra_props: &str, borders: &str, grid: &[i64], row_count: usize) -> String {
    let total: i64 = grid.iter().sum();
    let props =
        format!(r#"<w:tblW w:w="{total}" w:type="dxa"/>{borders}{extra_props}{FIXED_LOOK}"#);
    let cells: Vec<String> = (0..grid.len()).map(|col| p(&format!("c{col}"))).collect();
    let cell_refs: Vec<&str> = cells.iter().map(String::as_str).collect();
    let rows: Vec<(&str, &[&str])> =
        vec![(r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, &cell_refs); row_count];
    table(&props, grid, &rows)
}

fn horizontal_rows(list: &DisplayList, page: usize) -> Vec<i64> {
    let mut ys: Vec<i64> = list.pages()[page]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(rect)
                if rect.height.units() < 25 * DOT && rect.width.units() > 200 * DOT =>
            {
                Some(rect.y.units() / DOT)
            }
            _ => None,
        })
        .collect();
    ys.sort_unstable();
    ys.dedup();
    ys
}

fn horizontal_rects(list: &DisplayList, page: usize) -> Vec<(i64, i64, i64, i64, Rgb)> {
    list.pages()[page]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(rect)
                if rect.height.units() < 40 * DOT && rect.width.units() > 200 * DOT =>
            {
                Some((
                    rect.x.units() / DOT,
                    rect.y.units() / DOT,
                    (rect.x.units() + rect.width.units()) / DOT,
                    rect.height.units() / DOT,
                    rect.color,
                ))
            }
            _ => None,
        })
        .collect()
}

fn layout_with_quirk(body: &str, styles: &str, quirk: AdjacentTables) -> DisplayList {
    let target = on_base_with(|profile| profile.with_variant(quirk));
    pass_with(body, (styles, Some(15)), None, Numbering::default(), target).list
}

fn layout_joined(body: &str, styles: &str) -> DisplayList {
    layout_with_quirk(body, styles, AdjacentTables::Joined)
}

#[test]
fn joins_matching_adjacent_tables_and_respects_separators_and_quirk() {
    let first = plain_table("", GRAY_BORDERS, &[1500, 1500], 2);
    let second = plain_table("", GRAY_BORDERS, &[1500, 1500], 2);
    let joined = format!("{first}{second}");
    assert_eq!(horizontal_rows(&layout_joined(&joined, NORMAL), 0).len(), 5);

    let bookmarked = format!(
        r#"{first}<w:bookmarkStart w:id="0" w:name="b"/><w:bookmarkEnd w:id="0"/>{second}"#
    );
    assert_eq!(
        horizontal_rows(&layout_joined(&bookmarked, NORMAL), 0).len(),
        5
    );

    let separated = layout_with_quirk(&joined, NORMAL, AdjacentTables::Separate);
    assert_eq!(horizontal_rows(&separated, 0).len(), 6);

    let with_para = format!("{first}<w:p/>{second}");
    assert_eq!(
        horizontal_rows(&layout_joined(&with_para, NORMAL), 0).len(),
        6
    );

    let with_hidden_para =
        format!("{first}<w:p><w:pPr><w:rPr><w:vanish/></w:rPr></w:pPr></w:p>{second}");
    assert_eq!(
        horizontal_rows(&layout_joined(&with_hidden_para, NORMAL), 0).len(),
        6
    );

    let rtl_second = plain_table("<w:bidiVisual/>", GRAY_BORDERS, &[1500, 1500], 2);
    assert_eq!(
        horizontal_rows(&layout_joined(&format!("{first}{rtl_second}"), NORMAL), 0).len(),
        6
    );

    let auto_second = table(
        &format!("{GRAY_BORDERS}<w:tblLayout w:type=\"autofit\"/>"),
        &[1500, 1500],
        &[(
            r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
            &[&p("autofit one"), &p("autofit two")],
        )],
    );
    assert_eq!(
        horizontal_rows(&layout_joined(&format!("{first}{auto_second}"), NORMAL), 0).len(),
        5
    );
}

#[test]
fn collapses_seam_borders_and_draws_overhanging_bottom_border() {
    let top_table = plain_table("", GRAY_BORDERS, &[1500, 1500, 1500, 1500], 2);
    let bottom_red = plain_table("", RED_THICK_BORDERS, &[1500, 1500, 1500, 1500], 2);
    let list = layout_joined(&format!("{top_table}{bottom_red}"), NORMAL);
    let lines = horizontal_rects(&list, 0);
    let ys = horizontal_rows(&list, 0);
    assert_eq!(ys.len(), 5, "seam must collapse: {ys:?}");
    let seam_y = ys[2];
    let red = Rgb::from_hex("FF0000").unwrap();
    let has_red_seam = lines.iter().any(|line| line.1 == seam_y && line.4 == red);
    assert!(has_red_seam, "heavier red border wins at seam: {lines:?}");

    let shorter = plain_table("", GRAY_BORDERS, &[1500, 1500, 1500], 2);
    let overhang_list = layout_joined(&format!("{top_table}{shorter}"), NORMAL);
    let overhang_lines = horizontal_rects(&overhang_list, 0);
    let seam_ys = horizontal_rows(&overhang_list, 0);
    assert_eq!(seam_ys.len(), 5, "{seam_ys:?}");
    let max_x_at_seam = overhang_lines
        .iter()
        .filter(|line| line.1 == seam_ys[2])
        .map(|line| line.2)
        .max()
        .unwrap_or(0);
    let max_x_at_top = overhang_lines
        .iter()
        .filter(|line| line.1 == seam_ys[0])
        .map(|line| line.2)
        .max()
        .unwrap_or(0);
    assert!(
        max_x_at_seam >= max_x_at_top && max_x_at_seam - max_x_at_top <= 4,
        "overhanging 4th column bottom must draw: {overhang_lines:?}"
    );
}

#[test]
fn inherits_indent_across_three_table_chain() {
    let first = plain_table(
        r#"<w:tblInd w:w="400" w:type="dxa"/>"#,
        GRAY_BORDERS,
        &[1500, 1500],
        1,
    );
    let second = plain_table("", GRAY_BORDERS, &[1500, 1500], 1);
    let third = plain_table("", GRAY_BORDERS, &[1500, 1500], 1);
    let list = layout_joined(&format!("{first}{second}{third}"), NORMAL);
    let lines = horizontal_rects(&list, 0);
    let ys = horizontal_rows(&list, 0);
    assert_eq!(ys.len(), 4);
    let row_left = |row_y: i64| {
        lines
            .iter()
            .filter(|l| l.1 == row_y)
            .map(|l| l.0)
            .min()
            .unwrap()
    };
    let first_x = row_left(ys[0]);
    assert!(
        ys.iter()
            .all(|&row_y| (row_left(row_y) - first_x).abs() <= 2),
        "all three tables must inherit the first table's indent: {lines:?}"
    );
}

#[test]
fn continues_style_row_bands_and_moves_last_row_region() {
    let style = concat!(
        r#"<w:style w:type="table" w:styleId="Banded">"#,
        r#"<w:name w:val="Banded"/>"#,
        r#"<w:tblPr><w:tblStyleRowBandSize w:val="1"/>"#,
        r#"<w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="777777"/>"#,
        r#"<w:left w:val="single" w:sz="4" w:space="0" w:color="777777"/>"#,
        r#"<w:bottom w:val="single" w:sz="4" w:space="0" w:color="777777"/>"#,
        r#"<w:right w:val="single" w:sz="4" w:space="0" w:color="777777"/>"#,
        r#"<w:insideH w:val="single" w:sz="4" w:space="0" w:color="777777"/>"#,
        r#"<w:insideV w:val="single" w:sz="4" w:space="0" w:color="777777"/></w:tblBorders></w:tblPr>"#,
        r#"<w:tblStylePr w:type="lastRow"><w:tcPr><w:tcBorders>"#,
        r#"<w:bottom w:val="single" w:sz="12" w:space="0" w:color="0000FF"/>"#,
        r#"</w:tcBorders></w:tcPr></w:tblStylePr>"#,
        r#"<w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="DDEEFF"/></w:tcPr></w:tblStylePr>"#,
        "</w:style>",
    );
    let props = concat!(
        r#"<w:tblStyle w:val="Banded"/>"#,
        r#"<w:tblLayout w:type="fixed"/>"#,
        r#"<w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="1" w:firstColumn="0" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/>"#,
    );
    let cell = p("a");
    let row_cells = [cell.as_str(), cell.as_str()];
    let rows: Vec<(&str, &[&str])> =
        vec![(r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, &row_cells); 2];
    let one = table(props, &[1500, 1500], &rows);
    let list = layout_joined(&format!("{one}{one}"), &format!("{NORMAL}{style}"));
    let lines = horizontal_rects(&list, 0);
    let ys = horizontal_rows(&list, 0);
    assert_eq!(ys.len(), 5, "{ys:?}");
    let blue = Rgb::from_hex("0000FF").unwrap();
    let blue_ys: Vec<i64> = lines
        .iter()
        .filter(|line| line.4 == blue)
        .map(|line| line.1)
        .collect();
    assert!(
        !blue_ys.is_empty(),
        "last row must have blue border: {lines:?}"
    );
    assert!(
        blue_ys.iter().all(|&line_y| line_y == *ys.last().unwrap()),
        "only second table's last row gets lastRow blue border: {blue_ys:?} vs {ys:?}"
    );
}

#[test]
fn repeats_only_first_tables_headers_across_page_break() {
    let header_one = p("H");
    let header_two = p("K");
    let body_cell = p("b");
    let h1_cells = [header_one.as_str()];
    let h2_cells = [header_two.as_str()];
    let body_cells = [body_cell.as_str()];
    let first_rows: Vec<(&str, &[&str])> = vec![
        (
            r#"<w:tblHeader/><w:trHeight w:val="400" w:hRule="exact"/>"#,
            &h1_cells,
        ),
        (r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, &body_cells),
    ];
    let mut second_rows: Vec<(&str, &[&str])> = vec![(
        r#"<w:tblHeader/><w:trHeight w:val="400" w:hRule="exact"/>"#,
        &h2_cells,
    )];
    second_rows.extend(std::iter::repeat_n(
        (
            r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
            &body_cells[..],
        ),
        35,
    ));
    let props = format!("{GRAY_BORDERS}{FIXED_LOOK}");
    let body = format!(
        "{}{}",
        table(&props, &[3000], &first_rows),
        table(&props, &[3000], &second_rows)
    );
    let list = layout_joined(&body, NORMAL);
    let first_headers = find_all(&list, 'H');
    let second_headers = find_all(&list, 'K');
    assert!(
        first_headers.iter().any(|glyph| glyph.0 == 1),
        "first table header must repeat on page 2: {first_headers:?}"
    );
    assert!(
        second_headers.iter().all(|glyph| glyph.0 == 0),
        "second table header must not repeat on page 2: {second_headers:?}"
    );
}

#[test]
fn closes_first_table_and_opens_second_table_when_page_breaks_at_seam() {
    let first = plain_table("", GRAY_BORDERS, &[2000], 1);
    let second = plain_table("", RED_THICK_BORDERS, &[2000], 1);
    // 62 lines leave room for the 400-twip first table on page 0, pushing table 2 to page 1.
    let list = layout_joined(&format!("{}{first}{second}", filler(62)), NORMAL);
    assert_eq!(list.pages().len(), 2);
    let page0_ys = horizontal_rows(&list, 0);
    let page1_ys = horizontal_rows(&list, 1);
    assert_eq!(
        page0_ys.len(),
        2,
        "table 1 needs top and foot lines: {page0_ys:?}"
    );
    assert_eq!(
        page1_ys.len(),
        2,
        "table 2 needs top and bottom lines: {page1_ys:?}"
    );
}

#[test]
fn draws_unspaced_seam_bottom_before_spaced_second_table() {
    let first = plain_table("", GRAY_BORDERS, &[1500, 1500], 1);
    let second = plain_table(
        r#"<w:tblCellSpacing w:w="60" w:type="dxa"/>"#,
        GRAY_BORDERS,
        &[1500, 1500],
        1,
    );
    let list = layout_joined(&format!("{first}{second}"), NORMAL);
    let ys = horizontal_rows(&list, 0);
    assert!(
        ys.len() >= 4,
        "expected unspaced top, seam bottom, and spaced row box lines: {ys:?}"
    );
}

#[test]
fn joins_nested_adjacent_tables_without_leaking_outer_chain() {
    let inner = plain_table("", GRAY_BORDERS, &[1200], 1);
    let nested_pair = format!("{inner}{inner}<w:p/>");
    let cell_plain = p("z");
    let outer_props = format!("{GRAY_BORDERS}{FIXED_LOOK}");
    let outer_one = table(
        &outer_props,
        &[2000],
        &[(
            r#"<w:trHeight w:val="1200" w:hRule="exact"/>"#,
            &[&nested_pair],
        )],
    );
    let outer_two = table(
        &outer_props,
        &[2000],
        &[(
            r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
            &[&cell_plain],
        )],
    );
    let list = layout_joined(&format!("{outer_one}{outer_two}"), NORMAL);
    let lines = horizontal_rects(&list, 0);
    let mut inner_ys: Vec<i64> = lines
        .iter()
        .filter(|line| (line.2 - line.0) < 350)
        .map(|line| line.1)
        .collect();
    inner_ys.sort_unstable();
    inner_ys.dedup();
    assert_eq!(
        inner_ys.len(),
        3,
        "inner pair should join into 3 lines: {lines:?}"
    );
    let mut outer_ys: Vec<i64> = lines
        .iter()
        .filter(|line| (line.2 - line.0) >= 350)
        .map(|line| line.1)
        .collect();
    outer_ys.sort_unstable();
    outer_ys.dedup();
    assert_eq!(
        outer_ys.len(),
        3,
        "outer pair should join into 3 lines: {lines:?}"
    );
}

fn vertical_centers(list: &DisplayList, page: usize, y_min: i64, y_max: i64) -> Vec<i64> {
    let mut xs: Vec<i64> = list.pages()[page]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(rect) if rect.width.units() < 40 * DOT && rect.height.units() > 40 * DOT => {
                let top = rect.y.units() / DOT;
                let bottom = (rect.y.units() + rect.height.units()) / DOT;
                (top >= y_min && bottom <= y_max)
                    .then_some((rect.x.units() + rect.width.units() / 2) / DOT)
            }
            _ => None,
        })
        .collect();
    xs.sort_unstable();
    xs.dedup();
    xs
}

#[test]
fn shares_edge_shift_on_thinner_following_table() {
    let thin_borders = concat!(
        "<w:tblBorders>",
        r#"<w:top w:val="single" w:sz="4" w:space="0" w:color="0000FF"/>"#,
        r#"<w:left w:val="single" w:sz="4" w:space="0" w:color="0000FF"/>"#,
        r#"<w:bottom w:val="single" w:sz="4" w:space="0" w:color="0000FF"/>"#,
        r#"<w:right w:val="single" w:sz="4" w:space="0" w:color="0000FF"/>"#,
        r#"<w:insideH w:val="single" w:sz="4" w:space="0" w:color="0000FF"/>"#,
        r#"<w:insideV w:val="single" w:sz="4" w:space="0" w:color="0000FF"/>"#,
        "</w:tblBorders>",
    );
    let first = plain_table("", GRAY_BORDERS, &[1500, 1500, 1500, 1500], 1);
    let second = plain_table("", thin_borders, &[1500, 1500, 1500, 1500], 1);
    let list = layout_joined(&format!("{first}{second}"), NORMAL);
    let ys = horizontal_rows(&list, 0);
    assert_eq!(ys.len(), 3, "{ys:?}");
    let top_xs = vertical_centers(&list, 0, ys[0] - 2, ys[1] + 2);
    let bot_xs = vertical_centers(&list, 0, ys[1] - 2, ys[2] + 2);
    assert_eq!(top_xs.len(), 5, "{top_xs:?}");
    assert_eq!(bot_xs.len(), 5, "{bot_xs:?}");
    for (top_x, bot_x) in top_xs.iter().zip(&bot_xs) {
        assert!(
            (top_x - bot_x).abs() <= 1,
            "thin table vertical lines must center on first table origin: {top_xs:?} vs {bot_xs:?}"
        );
    }
}

#[test]
fn rescales_columns_when_following_table_adds_columns() {
    let first = plain_table("", GRAY_BORDERS, &[1500, 1500, 1500], 1);
    let second = plain_table("", GRAY_BORDERS, &[1500, 1500, 1500, 1500], 1);
    let list = layout_joined(&format!("{first}{second}"), NORMAL);
    let ys = horizontal_rows(&list, 0);
    assert_eq!(ys.len(), 3, "{ys:?}");
    let top_xs = vertical_centers(&list, 0, ys[0] - 2, ys[1] + 2);
    let bot_xs = vertical_centers(&list, 0, ys[1] - 2, ys[2] + 2);
    assert_eq!(top_xs.len(), 4, "{top_xs:?}");
    assert_eq!(bot_xs.len(), 5, "{bot_xs:?}");
    for (top_x, bot_x) in top_xs.iter().zip(&bot_xs[..4]) {
        assert!(
            (top_x - bot_x).abs() <= 1,
            "three-column first table must align to rescaled four-column grid: {top_xs:?} vs {bot_xs:?}"
        );
    }
}

#[test]
fn rescales_columns_on_differing_indent_and_border_width() {
    let first = plain_table("", GRAY_BORDERS, &[1500, 1500, 1500, 1500], 1);
    let indented = plain_table(
        r#"<w:tblInd w:w="400" w:type="dxa"/>"#,
        GRAY_BORDERS,
        &[1500, 1500, 1500, 1500],
        1,
    );
    let ind_list = layout_joined(&format!("{first}{indented}"), NORMAL);
    let ind_ys = horizontal_rows(&ind_list, 0);
    let ind_top = vertical_centers(&ind_list, 0, ind_ys[0] - 2, ind_ys[1] + 2);
    let ind_bot = vertical_centers(&ind_list, 0, ind_ys[1] - 2, ind_ys[2] + 2);
    assert_eq!(ind_top.len(), 5, "{ind_top:?}");
    assert_eq!(ind_bot.len(), 5, "{ind_bot:?}");
    assert!(
        ind_top[1..4]
            .iter()
            .zip(&ind_bot[1..4])
            .all(|(a, b)| (a - b).abs() <= 1),
        "interior dividers must match across indent change: {ind_top:?} vs {ind_bot:?}"
    );
    assert!(
        ind_bot[4] > ind_top[4],
        "indented second table extends further right: {ind_top:?} vs {ind_bot:?}"
    );

    let thick_borders = concat!(
        "<w:tblBorders>",
        r#"<w:top w:val="single" w:sz="18" w:space="0" w:color="FF0000"/>"#,
        r#"<w:left w:val="single" w:sz="18" w:space="0" w:color="FF0000"/>"#,
        r#"<w:bottom w:val="single" w:sz="18" w:space="0" w:color="FF0000"/>"#,
        r#"<w:right w:val="single" w:sz="18" w:space="0" w:color="FF0000"/>"#,
        r#"<w:insideH w:val="single" w:sz="18" w:space="0" w:color="FF0000"/>"#,
        r#"<w:insideV w:val="single" w:sz="18" w:space="0" w:color="FF0000"/>"#,
        "</w:tblBorders>",
    );
    let thick_second = plain_table("", thick_borders, &[1500, 1500, 1500, 1500], 1);
    let thick_list = layout_joined(&format!("{first}{thick_second}"), NORMAL);
    let thick_ys = horizontal_rows(&thick_list, 0);
    let thick_top = vertical_centers(&thick_list, 0, thick_ys[0] - 2, thick_ys[1] + 2);
    let thick_bot = vertical_centers(&thick_list, 0, thick_ys[1] - 2, thick_ys[2] + 2);
    assert_eq!(thick_top.len(), 5, "{thick_top:?}");
    assert_eq!(thick_bot.len(), 5, "{thick_bot:?}");
    assert!(
        thick_top[1..4]
            .iter()
            .zip(&thick_bot[1..4])
            .all(|(a, b)| (a - b).abs() <= 1),
        "interior dividers must match across border-width change: {thick_top:?} vs {thick_bot:?}"
    );
}

#[test]
fn preserves_unspaced_grid_lines_for_spaced_following_table() {
    let first = plain_table("", GRAY_BORDERS, &[1500, 1500, 1500, 1500], 1);
    let second = plain_table(
        r#"<w:tblCellSpacing w:w="60" w:type="dxa"/>"#,
        GRAY_BORDERS,
        &[1500, 1500, 1500, 1500],
        1,
    );
    let list = layout_joined(&format!("{first}{second}"), NORMAL);
    let ys = horizontal_rows(&list, 0);
    assert!(ys.len() >= 4, "{ys:?}");
    let top_xs = vertical_centers(&list, 0, ys[0] - 2, ys[1] + 2);
    let bot_xs = vertical_centers(&list, 0, ys[1] - 2, *ys.last().unwrap() + 2);
    assert_eq!(top_xs.len(), 5, "{top_xs:?}");
    let left_gap = bot_xs.first().unwrap() - top_xs.first().unwrap();
    let right_gap = top_xs.last().unwrap() - bot_xs.last().unwrap();
    assert!(
        left_gap > 0 && right_gap > 0 && (left_gap - right_gap).abs() <= 2,
        "spaced follower cell boxes must sit symmetrically inside unspaced first table: {top_xs:?} vs {bot_xs:?}"
    );
}
