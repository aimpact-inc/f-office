//! Tests of Word's print with markup through the facade.

use f_office_docx::testing::{self, WordParts as _};
use f_office_paint::{Item, Page};

use super::{Document, Options};
use crate::test_fonts::{CARLITO_FONTS, CARLITO_RUN, carlito};

const POINT: i64 = super::Length::UNITS_PER_POINT;
const DOT: i64 = super::Length::UNITS_PER_DOT;
/// US Letter with margins of 1 inch.
const SECTION: &str = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr>"#;

/// A package whose body is `body` and whose comments part holds `comments`.
fn docx(body: &str, comments: Option<&str>) -> Vec<u8> {
    package(body, comments).zip().unwrap()
}

/// The parts of [`docx`], before they are packed.
fn package(body: &str, comments: Option<&str>) -> testing::Builder {
    let package = testing::docx(&format!("{body}{SECTION}"));
    match comments {
        // The labels are drawn in the "Balloon Text" style's font, the only test font.
        Some(comments) => package
            .word_part("rId1", "comments", "comments.xml", "comments", comments)
            .word_part(
                "rId2",
                "styles",
                "styles.xml",
                "styles",
                &format!(
                    r#"<w:style w:type="paragraph" w:styleId="BalloonText"><w:rPr>{CARLITO_FONTS}<w:sz w:val="16"/></w:rPr></w:style>"#
                ),
            ),
        None => package,
    }
}

/// The text of each glyph run of a page with the position of its first glyph.
fn runs(page: &Page) -> Vec<(String, i64, i64)> {
    page.items()
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => run
                .glyphs
                .first()
                .map(|g| (run.text.clone(), g.x.units(), g.y.units())),
            Item::Rect(_)
            | Item::Path(_)
            | Item::Gradient(_)
            | Item::Tiling(_)
            | Item::Image(_)
            | Item::Group(_) => None,
        })
        .collect()
}

fn paragraph(text: &str, reference: Option<&str>) -> String {
    let reference = reference.map_or(String::new(), |id| {
        format!(r#"<w:r><w:commentReference w:id="{id}"/></w:r>"#)
    });
    format!("<w:p><w:r>{CARLITO_RUN}<w:t>{text}</w:t></w:r>{reference}</w:p>")
}

fn comment(id: &str, text: &str) -> String {
    format!(
        r#"<w:comment w:id="{id}" w:initials="AB"><w:p><w:r><w:annotationRef/></w:r><w:r>{CARLITO_RUN}<w:t>{text}</w:t></w:r></w:p></w:comment>"#
    )
}

#[test]
fn prints_a_page_without_comment_references_at_full_size() {
    let body = paragraph("plain", None);
    let document = Document::open(
        &docx(&body, Some(&comment("0", "unused"))),
        &carlito(),
        &Options::base(),
    )
    .unwrap()
    .value;
    let (_, x, _) = runs(&document.pages()[0])[0].clone();
    assert_eq!(x, 72 * POINT);
}

/// The page of two paragraphs with a comment each.
fn two_comments() -> Page {
    let body = paragraph("text", Some("0")) + &paragraph("more", Some("1"));
    let comments = comment("0", "first") + &comment("1", "second");
    let document = Document::open(&docx(&body, Some(&comments)), &carlito(), &Options::base())
        .unwrap()
        .value;
    document.pages()[0].clone()
}

#[test]
fn prints_a_page_with_comments_smaller_beside_the_markup_area() {
    let page = two_comments();
    // The page is drawn at 224/300 from 4 device dots right of the paper's edge: the left
    // margin at 0.96 + 72 * 224 / 300 pt.
    let body_x = runs(&page).iter().find(|r| r.0 == "text").unwrap().1;
    assert_eq!(body_x, 4 * DOT + 72 * POINT * 224 / 300);
    // The gray markup area lies behind everything else.
    assert!(matches!(&page.items()[0], Item::Rect(r) if r.color.r == 242));
}

#[test]
fn puts_each_comment_in_a_balloon_with_its_label() {
    let page = two_comments();
    let runs = runs(&page);
    // Each comment has a balloon with its label in the markup area, 36 pt right of the text
    // column, one below the other.
    let labels: Vec<&(String, i64, i64)> = runs
        .iter()
        .filter(|r| r.0.starts_with("Commented"))
        .collect();
    assert_eq!(labels.len(), 2, "{runs:?}");
    assert_eq!(labels[0].0, "Commented [AB1]: ");
    assert_eq!(labels[1].0, "Commented [AB2]: ");
    assert_eq!(labels[0].1, 4 * DOT + (540 + 36) * POINT * 224 / 300);
    assert!(labels[1].2 > labels[0].2);
    // The balloon text has the 8 pt of the "Balloon Text" style, 33 device dots on the grid,
    // drawn at 224/300.
    let size = page.items().iter().find_map(|item| match item {
        Item::Glyphs(run) if run.text == "first" => Some(run.size.units()),
        _ => None,
    });
    assert_eq!(size, Some(33 * DOT * 224 / 300));
}

#[test]
fn shades_a_commented_range_where_the_page_prints_it() {
    let text = format!("<w:r>{CARLITO_RUN}<w:t>marked</w:t></w:r>");
    let plain = Document::open(
        &docx(&format!("<w:p>{text}</w:p>"), Some(&comment("0", "unused"))),
        &carlito(),
        &Options::base(),
    )
    .unwrap()
    .value;
    let full_height = crate::suite::placed_lines(&plain)[0].height.units();
    let body = format!(
        r#"<w:p><w:commentRangeStart w:id="0"/>{text}<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>"#
    );
    let document = Document::open(
        &docx(&body, Some(&comment("0", "note"))),
        &carlito(),
        &Options::base(),
    )
    .unwrap()
    .value;
    let page = &document.pages()[0];
    let body_x = runs(page).iter().find(|r| r.0 == "marked").unwrap().1;
    // The shade lies behind the text, in the author's pale color, from the left edge of the
    // text as the paper shows it, and as high as the line on the paper, at 224/300; the
    // balloons lie right of the text column, which ends at 540 pt on the page.
    let column_end = 4 * DOT + 540 * POINT * 224 / 300;
    let shade = page
        .items()
        .iter()
        .find_map(|item| match item {
            Item::Rect(rect) if rect.width.units() > DOT && rect.x.units() < column_end => {
                Some((rect.x.units(), rect.height.units()))
            }
            _ => None,
        })
        .unwrap();
    let (shade_x, shade_height) = shade;
    assert_eq!(shade_x, body_x);
    assert!(
        (shade_height - full_height * 224 / 300).abs() <= 1,
        "{shade_height} {}",
        full_height * 224 / 300
    );
}

#[test]
fn hides_a_comment_whose_range_ends_outside_a_paragraph() {
    let body = format!(
        r#"{}<w:commentRangeEnd w:id="0"/>{}"#,
        paragraph("text", None),
        paragraph("more", Some("0")) + &paragraph("last", Some("1"))
    );
    let comments = comment("0", "hidden") + &comment("1", "shown");
    let document = Document::open(&docx(&body, Some(&comments)), &carlito(), &Options::base())
        .unwrap()
        .value;
    let labels: Vec<String> = runs(&document.pages()[0])
        .into_iter()
        .map(|r| r.0)
        .filter(|t| t.starts_with("Commented"))
        .collect();
    // The hidden comment keeps its number.
    assert_eq!(labels, ["Commented [AB2]: "]);
}

#[test]
fn draws_the_picture_of_a_comment_from_the_comments_part_relationships() {
    use super::docx::{Drawing, Reason, Warning as DocxWarning};
    let body = paragraph("text", Some("0"));
    let comment = format!(
        r#"<w:comment w:id="0" w:initials="AB">{}</w:comment>"#,
        super::picture_tests::picture_paragraph("rId1", "")
    );
    // The images of the page and the pictures left out of the comments part, with the image
    // linked from the comments part or not.
    let open = |linked: bool| {
        let mut package = package(&body, Some(&comment));
        if linked {
            package = package
                .relationship("word/comments.xml", "rId1", "image", "media/comment.png")
                .part("word/media/comment.png", super::picture_tests::black_png());
        }
        let open = Document::open(&package.zip().unwrap(), &carlito(), &Options::base()).unwrap();
        let page = &open.value.pages()[0];
        let images = page
            .items()
            .iter()
            .filter(|item| matches!(item, Item::Image(_)))
            .count();
        let skipped: Vec<_> = open
            .warnings
            .iter()
            .filter_map(|(warning, _)| match warning {
                super::Warning::Docx(DocxWarning::DrawingSkipped {
                    drawing: Drawing::Picture,
                    part,
                    reason,
                }) => Some((part.to_string(), *reason)),
                _ => None,
            })
            .collect();
        (images, skipped)
    };
    assert_eq!(open(true), (1, Vec::new()));
    assert_eq!(
        open(false),
        (0, vec![("word/comments.xml".to_owned(), Reason::Unlinked)])
    );
}
