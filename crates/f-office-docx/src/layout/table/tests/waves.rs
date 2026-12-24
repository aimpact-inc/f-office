//! The lines of `wave`, `doubleWave` and `dashDotStroked` of tables and paragraphs (quirk
//! `WaveBorders`). Word 16 for Windows lays such a line out as a `single` line of a fixed width,
//! so the tests compare each table with the same table of `single` lines of that width.

use f_office_paint::{GroupPlaces, Item, PathCommand};
use f_office_units::Length;

use crate::layout::dashes::drawn_line;
use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::{BoxCorners, TableJoints, WaveBorders};

/// The three styles, a `w:sz` of each and the `w:sz` of the `single` line as wide.
const STYLES: [(&str, u32, u32); 5] = [
    ("wave", 6, 24),
    ("wave", 12, 30),
    ("wave", 48, 24),
    ("doubleWave", 6, 42),
    ("dashDotStroked", 24, 24),
];

/// The items of the first page of `body` where the target draws waves as `waves` says.
fn items(body: &str, waves: WaveBorders) -> Vec<Item> {
    let target = on_base_with(|profile| {
        profile
            .with_variant(waves)
            .with_variant(TableJoints::Nested)
            .with_variant(BoxCorners::Nested)
    });
    let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
    list.pages()[0].items().to_vec()
}

/// The boxes of the lines among `items`, in order: left, top, width and height.
fn boxes(items: &[Item]) -> Vec<[i64; 4]> {
    let mut out: Vec<_> = items
        .iter()
        .filter_map(drawn_line)
        .map(|line| [line.x, line.y, line.width, line.height].map(Length::units))
        .collect();
    out.sort_unstable();
    out
}

/// Whether `item` is the waves of a line.
fn waves(item: &Item) -> bool {
    matches!(item, Item::Group(group) if group.places == GroupPlaces::Points)
}

/// The six lines of a table, or the four of a paragraph with `names`, each `style` at `size`.
fn sides(names: &[&str], style: &str, size: u32) -> String {
    let line = |name| format!(r#"<w:{name} w:val="{style}" w:sz="{size}" w:space="4"/>"#);
    names.iter().map(line).collect::<Vec<_>>().concat()
}

/// A table of two rows of two cells, with `props`, and lines of `style` at `size`.
fn grid(props: &str, style: &str, size: u32) -> String {
    let names = ["top", "left", "bottom", "right", "insideH", "insideV"];
    let borders = format!(
        "{props}<w:tblBorders>{}</w:tblBorders>",
        sides(&names, style, size)
    );
    let (a, b) = (p("a"), p("b"));
    table(&borders, &[2880, 2880], &[("", &[&a, &b]), ("", &[&a, &b])]) + &p("c")
}

/// A paragraph in a box of lines of `style` at `size`.
fn boxed(style: &str, size: u32) -> String {
    let borders = sides(&["top", "left", "bottom", "right"], style, size);
    format!("<w:p><w:pPr><w:pBdr>{borders}</w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>")
}

/// Checks that the lines of `body` of each style lie as the `single` lines of its width, and
/// that every one of them shows waves.
#[track_caller]
fn lies_as_a_single_line(body: impl Fn(&str, u32) -> String) {
    for (style, size, wide) in STYLES {
        let drawn = items(&body(style, size), WaveBorders::Waves);
        let single = items(&body("single", wide), WaveBorders::Waves);
        let lines = boxes(&drawn);
        assert_eq!(lines, boxes(&single), "{style} {size}");
        assert!(lines.len() >= 4);
        assert!(!single.iter().any(waves));
        let whole = drawn.iter().any(|item| matches!(item, Item::Rect(_)));
        assert!(!whole, "{style} {size} has a line without waves");
    }
}

#[test]
fn lays_a_tables_waves_out_as_a_single_line_of_a_fixed_width() {
    lies_as_a_single_line(|style, size| grid("", style, size));
}

#[test]
fn draws_the_waves_of_a_table_with_cell_spacing() {
    let props = r#"<w:tblCellSpacing w:w="40" w:type="dxa"/>"#;
    lies_as_a_single_line(|style, size| grid(props, style, size));
}

#[test]
fn lays_a_paragraphs_waves_out_as_a_single_line_of_a_fixed_width() {
    lies_as_a_single_line(boxed);
}

#[test]
fn draws_waves_as_one_line_where_the_target_does() {
    for body in [grid, |_: &str, style: &str, size: u32| boxed(style, size)] {
        let drawn = items(&body("", "wave", 6), WaveBorders::OneLine);
        let single = items(&body("", "single", 6), WaveBorders::OneLine);
        assert_eq!(boxes(&drawn), boxes(&single));
        assert!(!drawn.iter().any(waves));
    }
}

#[test]
fn shows_the_waves_of_the_line_down_where_two_lines_meet_unless_it_ends_there() {
    // The boxes where two lines meet are shorter than three widths of a line.
    // The outline of a wave down starts at the left of its band, that of one across at the
    // bottom, which tells the two apart.
    let drawn = items(&grid("", "wave", 6), WaveBorders::Waves);
    let mut squares: Vec<([i64; 2], bool)> = drawn
        .iter()
        .filter_map(|item| {
            let line = drawn_line(item)
                .filter(|line| line.width.max(line.height) < line.width.min(line.height) * 3)?;
            let Item::Group(group) = item else {
                return None;
            };
            let [Item::Path(path)] = &group.items[..] else {
                return None;
            };
            let Some(PathCommand::MoveTo(start)) = path.commands.first() else {
                return None;
            };
            Some(([line.y.units(), line.x.units()], start.x == line.x))
        })
        .collect();
    squares.sort_unstable();
    squares.dedup();
    let down: Vec<bool> = squares.iter().map(|&(_, down)| down).collect();
    // Three crossings in each of the three lines across: the middle line down ends at the
    // table's top and bottom lines, which run on there.
    let expected = [true, false, true, true, true, true, true, false, true];
    assert_eq!(down, expected);
}
