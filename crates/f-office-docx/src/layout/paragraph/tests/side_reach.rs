//! How far the side lines of a paragraph's box reach (quirk `BoxSideReach`), and that no cell
//! clips the border lines of its paragraphs (quirk `CellParagraphBorders`), as Word 16 for
//! Windows draws them.

use f_office_paint::{Item, Rect};
use f_office_units::Length;

use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::{
    BoxCorners, BoxSideReach, CellClip, CellParagraphBorders, LeftBorderFill, PageBreakEnd,
    ParagraphPartFrames,
};

/// The space before and the space after of the paragraphs, in twips.
const SPACES: (i64, i64) = (240, 160);

/// The items of the first page of `body`.
fn items(body: &str, reach: BoxSideReach, cell: CellParagraphBorders) -> Vec<Item> {
    let target = on_base_with(|profile| {
        profile
            .with_variant(reach)
            .with_variant(cell)
            .with_variant(CellClip::InsideLines)
            .with_variant(BoxCorners::Nested)
    });
    let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
    list.pages()[0].items().to_vec()
}

/// The top and the height of each line down among `items`, those outside every group.
fn down(items: &[Item]) -> Vec<(i64, i64)> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Rect(rect) if is_down(rect) => Some((rect.y.units(), rect.height.units())),
            _ => None,
        })
        .collect()
}

fn is_down(rect: &Rect) -> bool {
    rect.width < Length::from_points(2).unwrap() && rect.height > Length::from_points(5).unwrap()
}

/// A paragraph with the border lines `sides` and `more` properties, below a plain one.
fn boxed(sides: &[&str], more: &str) -> String {
    let line = |side: &&str| format!(r#"<w:{side} w:val="single" w:sz="8" w:space="1"/>"#);
    let lines = sides.iter().map(line).collect::<Vec<_>>().concat();
    let (before, after) = SPACES;
    format!(
        r#"<w:p><w:pPr><w:pBdr>{lines}</w:pBdr>{more}<w:spacing w:before="{before}" w:after="{after}"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#
    )
}

/// The one side line of the box `sides` under each reach: how much higher it starts and how much
/// lower it ends under `Spacing` than under `Lines`.
fn longer(sides: &[&str], more: &str) -> (i64, i64) {
    let body = format!("{}{}{}", p("A"), boxed(sides, more), p("C"));
    let line = |reach| {
        let found = down(&items(&body, reach, CellParagraphBorders::Clipped));
        let [(top, height)] = found[..] else {
            panic!("one side line: {found:?}");
        };
        (top, top + height)
    };
    let (lines, spacing) = (line(BoxSideReach::Lines), line(BoxSideReach::Spacing));
    (lines.0 - spacing.0, spacing.1 - lines.1)
}

/// Whether `length` is `twips` to within the rounding of both ends to device dots.
fn near(length: i64, twips: i64) -> bool {
    (length - twips * Length::UNITS_PER_TWIP).abs() <= 5 * Length::UNITS_PER_TWIP
}

#[test]
fn runs_a_side_line_through_the_space_on_the_sides_without_a_line_across() {
    let (before, after) = SPACES;
    let (up, low) = longer(&["left"], "");
    assert!(near(up, before) && near(low, after), "{up} {low}");
    let (up, low) = longer(&["top", "left"], "");
    assert!(up == 0 && near(low, after), "{up} {low}");
    let (up, low) = longer(&["left", "bottom"], "");
    assert!(near(up, before) && low == 0, "{up} {low}");
    assert_eq!(longer(&["top", "left", "bottom"], ""), (0, 0));
}

#[test]
fn keeps_the_side_line_of_a_shaded_paragraph_beside_its_lines() {
    let shading = r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/>"#;
    assert_eq!(longer(&["left"], shading), (0, 0));
}

#[test]
fn runs_the_side_line_of_a_shaded_box_through_the_space_between_its_paragraphs() {
    let shading = r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/>"#;
    let body = [p("A"), boxed(&["left"], shading), boxed(&["left"], shading)].concat();
    let found = down(&items(
        &body,
        BoxSideReach::Spacing,
        CellParagraphBorders::Clipped,
    ));
    let [(top, height), (next, _)] = found[..] else {
        panic!("two side lines: {found:?}");
    };
    assert_eq!(top + height, next);
}

#[test]
fn draws_the_border_lines_of_a_cells_paragraph_outside_the_cells_clip() {
    let cell = boxed(&["top", "left", "bottom", "right"], "");
    let body = table("", &[3000], &[("", &[cell.as_str()])]);
    let clipped = items(&body, BoxSideReach::Spacing, CellParagraphBorders::Clipped);
    assert_eq!(down(&clipped), []);
    let whole = items(&body, BoxSideReach::Spacing, CellParagraphBorders::Whole);
    assert_eq!(down(&whole).len(), 2);
    // The text stays in the cell's group.
    assert!(whole.iter().any(|item| matches!(item, Item::Group(_))));
    assert!(!whole.iter().any(|item| matches!(item, Item::Glyphs(_))));
}

#[test]
fn starts_the_side_line_of_a_paragraph_that_moved_to_a_later_part_of_its_cell_at_that_part() {
    // A cell of paragraphs of one line each that runs over the page's end: every line down on
    // the second page has a height above 0, and the first starts where the page's row does.
    let cell = boxed(&["left"], "").repeat(40);
    let body = table("", &[3000], &[("", &[cell.as_str()])]);
    let target = on_base_with(|profile| {
        profile
            .with_variant(BoxSideReach::Spacing)
            .with_variant(CellParagraphBorders::Whole)
            .with_variant(CellClip::InsideLines)
            .with_variant(BoxCorners::Nested)
    });
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let page = list.pages()[1].items();
    let lines: Vec<&Rect> = page
        .iter()
        .filter_map(|item| match item {
            Item::Rect(rect) if rect.width < Length::from_points(2).unwrap() => Some(rect),
            _ => None,
        })
        .collect();
    assert_ne!(lines.len(), 0);
    assert!(lines.iter().all(|line| line.height > Length::ZERO));
    for pair in lines.windows(2) {
        assert_eq!(pair[0].y + pair[0].height, pair[1].y);
    }
}

#[test]
fn runs_a_side_line_through_the_space_after_before_a_page_break_at_the_end() {
    let end = |body: &str| {
        let target = on_base_with(|profile| {
            profile
                .with_variant(BoxSideReach::Spacing)
                .with_variant(PageBreakEnd::BreakPage)
        });
        let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
        let [(top, height)] = down(list.pages()[0].items())[..] else {
            panic!("one side line");
        };
        top + height
    };
    let plain = boxed(&["left"], "");
    let broken = plain.replace("</w:t>", r#"</w:t><w:br w:type="page"/>"#);
    assert_eq!(
        end(&[plain, p("C")].concat()),
        end(&[broken, p("C")].concat())
    );
}

#[test]
fn starts_the_side_line_on_a_page_that_the_paragraph_starts_above_the_larger_part_of_its_space() {
    // From mode 15 on, the page drops the space, but the line still starts above it by the part
    // of the space before that is larger than the space after of the paragraph before.
    let above = |after: i64| {
        let first = format!(
            r#"<w:p><w:pPr><w:spacing w:after="{after}"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#
        );
        let body = [first, boxed(&["left"], "<w:pageBreakBefore/>")].concat();
        let target = on_base_with(|profile| profile.with_variant(BoxSideReach::Spacing));
        let list = pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            target,
        )
        .list;
        down(list.pages()[1].items())[0].0
    };
    assert!(near(above(160) - above(0), 160));
}

#[test]
fn keeps_the_shading_beside_a_left_border_alone_where_it_lies_without_side_borders() {
    let shading = r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/>"#;
    let left = |sides: &[&str], fill| {
        let target = on_base_with(|profile| profile.with_variant(fill));
        let body = boxed(sides, shading);
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        let rect = list.pages()[0].items().iter().find_map(|item| match item {
            Item::Rect(rect) if !is_down(rect) && rect.height > Length::from_points(5).unwrap() => {
                Some(rect.x)
            }
            _ => None,
        });
        rect.unwrap()
    };
    let plain = left(&[], LeftBorderFill::PastIndent);
    assert_eq!(left(&["left"], LeftBorderFill::PastIndent), plain);
    assert_eq!(left(&["right"], LeftBorderFill::PastIndent), plain);
    assert!(left(&["left"], LeftBorderFill::ToBorder) < plain);
    assert!(left(&["left", "right"], LeftBorderFill::PastIndent) < plain);
}

#[test]
fn draws_the_side_line_on_each_part_of_a_paragraph_that_runs_through_a_split_row() {
    let words = "word ".repeat(1500);
    let cell = boxed(&["left"], "").replace(">B<", &format!(">{words}<"));
    let body = table("", &[3000], &[("", &[cell.as_str()])]);
    let target = on_base_with(|profile| {
        profile
            .with_variant(BoxSideReach::Spacing)
            .with_variant(CellParagraphBorders::Whole)
            .with_variant(CellClip::InsideLines)
            .with_variant(ParagraphPartFrames::EachPart)
    });
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    assert!(list.pages().len() > 2);
    for page in list.pages() {
        assert_eq!(down(page.items()).len(), 1);
    }
}

#[test]
fn starts_the_side_line_at_the_top_of_the_part_that_the_first_line_moves_to() {
    // Whatever room the lines above leave on the row's first page, a paragraph over four pages
    // fills the second and the third page, with a side line from the top of the part on both.
    let words = "word ".repeat(1500);
    let long = boxed(&["left"], "").replace(">B<", &format!(">{words}<"));
    let target = || {
        on_base_with(|profile| {
            profile
                .with_variant(BoxSideReach::Spacing)
                .with_variant(CellParagraphBorders::Whole)
                .with_variant(CellClip::InsideLines)
                .with_variant(ParagraphPartFrames::EachPart)
        })
    };
    // One more line above each time, up to the first count that leaves no room for a line.
    for above in 40..80 {
        let cell = [p("A").repeat(above), long.clone()].concat();
        let body = table("", &[3000], &[("", &[cell.as_str()])]);
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target()).list;
        let lines: Vec<_> = list.pages().iter().map(|page| down(page.items())).collect();
        assert_eq!((lines[1].len(), lines[2].len()), (1, 1), "{above}");
        assert_eq!(lines[1][0].0, lines[2][0].0, "{above}");
        if lines[0].is_empty() {
            return;
        }
    }
    panic!("the first line never moved");
}
