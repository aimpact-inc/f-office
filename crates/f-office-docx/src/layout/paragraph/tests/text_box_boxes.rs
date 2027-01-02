//! How far down the box of a text box's last paragraph reaches when the text ends above the
//! bottom of its text area (quirk `TextBoxLastBox`).

use f_office_paint::{GroupClip, Item, PathCommand, Rgb};
use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::Pass;
use crate::layout::testing::{AnchoredShape, ShapeText, du, on_base_with, pass_with, rects};
use crate::numbering::Numbering;
use crate::quirks::TextBoxLastBox;

/// A gray fill.
const FILL: &str = r#"<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>"#;

/// The size of the box, 200 pt by 100 pt, and its insets: 7.2 pt at the sides, 3.6 pt above and
/// below, in twips.
const SIZE: (i64, i64) = (4_000, 2_000);
const INSETS: (i64, i64) = (144, 72);

/// A text box of [`SIZE`] at the margins' corner, without an outline.
#[derive(Clone, Copy)]
struct Boxed<'a> {
    /// The properties of the last of its two paragraphs, each with one line of exactly 12 pt.
    last: &'a str,
    /// The space after the last paragraph, in twips.
    after: i64,
    /// The attributes and the content of its body.
    body: (&'a str, &'a str),
    /// The document's compatibility mode.
    mode: u32,
}

impl Boxed<'_> {
    const PLAIN: Self = Boxed {
        last: FILL,
        after: 0,
        body: ("", ""),
        mode: 15,
    };

    fn lay_out(self, rule: TextBoxLastBox) -> Pass {
        let paragraph = |props: &str, after: i64, text: &str| {
            format!(
                r#"<w:p><w:pPr>{props}<w:spacing w:before="0" w:after="{after}" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
            )
        };
        let blocks = paragraph("", 0, "a") + &paragraph(self.last, self.after, "b");
        let (attributes, fit) = self.body;
        let body = format!(
            r#"<wps:bodyPr lIns="91440" tIns="45720" rIns="91440" bIns="45720" {attributes}>{fit}</wps:bodyPr>"#
        );
        let shape = AnchoredShape {
            across: ("margin", 0),
            down: ("margin", 0),
            size: (SIZE.0 * 635, SIZE.1 * 635),
            wrap: "<wp:wrapNone/>",
            outline: None,
            text: Some(ShapeText {
                blocks: &blocks,
                body: &body,
            }),
        };
        let xml = format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing());
        let target = on_base_with(|profile| profile.with_variant(rule));
        pass_with(
            &xml,
            ("", Some(self.mode)),
            None,
            Numbering::default(),
            target,
        )
    }

    /// The one rectangle of the page, in device dots: its top and its height.
    fn drawn(self, rule: TextBoxLastBox) -> (i64, i64) {
        let pass = self.lay_out(rule);
        let [(_, y, _, height)] = rects(&pass.list, 0).try_into().unwrap();
        (y, height)
    }
}

/// Whether `dots` is the length of `twips`, within a dot.
fn is(dots: i64, twips: i64) -> bool {
    (dots - du(twips)).abs() <= 1
}

/// The text area from the top of the second paragraph down: the box without its insets and the
/// first line of 12 pt.
const BELOW_FIRST: i64 = SIZE.1 - 2 * INSETS.1 - 240;

#[test]
fn fills_the_last_paragraph_of_a_text_box_down_to_the_bottom_of_its_text_area() {
    let plain = Boxed::PLAIN;
    let line = plain.drawn(TextBoxLastBox::Unknown);
    let area = plain.drawn(TextBoxLastBox::ToAreaBottom);
    assert!(is(line.1, 240), "{line:?}");
    assert!(is(area.1, BELOW_FIRST), "{area:?}");
    assert_eq!(line.0, area.0);
    // The text anchor moves the whole box down with the text by the room below the two lines,
    // and the lines keep their places.
    let low = Boxed {
        body: (r#"anchor="b""#, ""),
        ..plain
    };
    let moved = low.drawn(TextBoxLastBox::ToAreaBottom);
    assert!(is(moved.0 - area.0, BELOW_FIRST - 240), "{moved:?}");
    assert!(is(moved.1, BELOW_FIRST), "{moved:?}");
    let baselines = |rule| {
        let lines = low.lay_out(rule).lines;
        lines.iter().map(|line| line.baseline).collect::<Vec<_>>()
    };
    assert_eq!(
        baselines(TextBoxLastBox::ToAreaBottom),
        baselines(TextBoxLastBox::Unknown)
    );
}

#[test]
fn covers_the_space_after_the_last_paragraph_of_a_text_box_where_the_target_does() {
    let height = |after: i64, fit: &str, mode: u32| {
        let boxed = Boxed {
            after,
            body: ("", fit),
            mode,
            ..Boxed::PLAIN
        };
        boxed.drawn(TextBoxLastBox::ToAreaBottom).1
    };
    // A text area that holds the space after is filled to its bottom; one that does not leaves
    // the fill at the line of 12 pt.
    assert!(is(height(200, "", 15), BELOW_FIRST));
    assert!(is(height(BELOW_FIRST - 200, "", 15), 240));
    // A box that fits its text ends below the space after, which the fill covers from mode 15.
    let fit = "<a:spAutoFit/>";
    assert!(is(height(200, fit, 15), 240 + 200));
    assert!(is(height(200, fit, 14), 240));
}

#[test]
fn keeps_the_shadow_of_the_bottom_line_inside_the_text_area() {
    let red = Rgb { r: 255, g: 0, b: 0 };
    let bottom = |shadow: &str| {
        let line = format!(
            r#"<w:pBdr><w:bottom w:val="single" w:sz="8" w:space="1" w:color="FF0000"{shadow}/></w:pBdr>"#
        );
        let pass = Boxed {
            last: &line,
            ..Boxed::PLAIN
        }
        .lay_out(TextBoxLastBox::ToAreaBottom);
        let drawn = pass.list.pages()[0]
            .items()
            .iter()
            .find_map(|item| match item {
                Item::Rect(rect) if rect.color == red => Some(rect.y + rect.height),
                _ => None,
            });
        drawn.unwrap()
    };
    // The line of 1 pt lies above its shadow of the same height, each rounded down to 4 dots.
    let dot = Length::from_units(DOT);
    assert_eq!(bottom("") - bottom(r#" w:shadow="1""#), dot * 4);
}

#[test]
fn cuts_turned_text_at_its_text_area_where_its_last_box_reaches_down() {
    let boxed = Boxed {
        body: (r#"vert="vert" anchor="b""#, ""),
        ..Boxed::PLAIN
    };
    let clip_of = |rule| {
        let pass = boxed.lay_out(rule);
        let clips = pass.list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Group(group) => group.clip.clone(),
                _ => None,
            });
        clips.collect::<Vec<GroupClip>>()
    };
    assert_eq!(clip_of(TextBoxLastBox::Unknown), []);
    let [clip] = clip_of(TextBoxLastBox::ToAreaBottom).try_into().unwrap();
    let points: Vec<_> = clip.commands.iter().flat_map(PathCommand::points).collect();
    let extent =
        |values: Vec<Length>| *values.iter().max().unwrap() - *values.iter().min().unwrap();
    let twips = |twips: i64| Length::from_twips(twips).unwrap();
    // Across the lines, the box less its side insets; along them, past the text area.
    assert_eq!(
        extent(points.iter().map(|p| p.x).collect()),
        twips(SIZE.0 - 2 * INSETS.0)
    );
    assert!(extent(points.iter().map(|p| p.y).collect()) > twips(SIZE.1 - 2 * INSETS.1));
}
