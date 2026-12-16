//! The shown map of the body's paragraphs of documents that the editing engine lays out: plain
//! and formatted runs, hidden text, list labels, capitals, soft hyphens, tabs, computed fields
//! and joined paragraphs, before and after an edit of the source.

use std::sync::Arc;

use f_office_fonts::FontDb;
use f_office_opc::{Limits, write_new_package};
use f_office_xml::{NodeKey, XmlPart};

use super::ShownMap;
use crate::blank::BlankDocument;
use crate::ns::W;
use crate::source_span::ParagraphSpans;
use crate::testing::word_2013_document;
use crate::text_blocks::{Address, AddressStep};
use crate::text_map::{ParagraphHead, TextStory};
use crate::text_source::Affinity;
use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};
use crate::{ArtPictures, EditableLayoutEngine, Options};

const CARLITO: &[u8] = include_bytes!(concat!(
    env!(
        "F_OFFICE_UNIT_TEST_FONTS",
        "set F_OFFICE_UNIT_TEST_FONTS to the folder of the test fonts, which holds Carlito-Regular.ttf"
    ),
    "/Carlito-Regular.ttf"
));

/// The engine of the document of the blank document's parts whose body is `body`, with its
/// fonts: the test font stands in for the default font.
fn open(body: &str) -> (EditableLayoutEngine, FontDb, ArtPictures) {
    let mut fonts = FontDb::new();
    fonts.add_font(CARLITO).unwrap();
    let art = ArtPictures::default();
    let mut parts = BlankDocument::default().parts().unwrap();
    for (name, part) in &mut parts {
        match *name {
            "word/document.xml" => *part = word_2013_document(body),
            "word/styles.xml" => *part = part.replace("\"Arial\"", "\"Calibri\""),
            _ => {}
        }
    }
    let slices: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, xml)| (*name, xml.as_bytes()))
        .collect();
    let bytes = write_new_package(&slices, &Limits::default()).unwrap();
    let engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    (engine, fonts, art)
}

/// The paragraphs of the body of `part`, in order.
fn paragraphs(part: &XmlPart) -> Vec<NodeKey> {
    let mut found = Vec::new();
    let mut stack = vec![part.root_element().unwrap()];
    while let Some(at) = stack.pop() {
        if part.is(at, W, "p") {
            found.push(at);
            continue;
        }
        let mut children: Vec<NodeKey> = part.children(at).collect();
        children.reverse();
        stack.extend(children);
    }
    found
}

/// The head and the shown text of the paragraph `index` of the body's text.
fn shown(engine: &EditableLayoutEngine, index: usize) -> (ParagraphHead, String) {
    let paragraph = engine
        .text_map()
        .story(TextStory::Body)
        .into_iter()
        .nth(index)
        .unwrap();
    let head = engine
        .text_map()
        .story_heads()
        .into_iter()
        .find_map(|(story, heads)| (story == TextStory::Body).then_some(heads))
        .unwrap()
        .into_iter()
        .nth(index)
        .unwrap();
    assert_eq!(head, paragraph.head, "the story text's head is the head");
    (head, paragraph.text)
}

/// The shown map of the paragraph `index` of the body's text, with its shown text and the
/// paragraphs of the source's body.
fn map_of(engine: &mut EditableLayoutEngine, index: usize) -> (ShownMap, String, Vec<NodeKey>) {
    let (head, text) = shown(engine, index);
    let source = engine.source();
    let map = source.shown_map(&head, &text).unwrap();
    assert_eq!(source.source_paragraph(&head), Some(map.paragraph()));
    (map, text, paragraphs(source.main()))
}

/// The position at the byte `offset` of `paragraph`'s text, on the side `affinity`.
const fn at(paragraph: NodeKey, offset: usize, affinity: Affinity) -> EditPosition {
    EditPosition::new(paragraph, offset, affinity)
}

/// Checks that each byte of `text` past `label` that starts a character maps to a position of
/// the source that maps back to it, on both sides, and that the positions follow the text.
fn round_trips(map: &ShownMap, text: &str, label: u32) {
    let mut last = 0;
    for (byte, _) in text.char_indices().chain([(text.len(), ' ')]) {
        let shown = u32::try_from(byte).unwrap();
        if shown < label {
            continue;
        }
        for affinity in [Affinity::Before, Affinity::After] {
            let position = map.edit_position(shown, affinity);
            assert_eq!(
                map.shown_offset(position),
                Some(shown),
                "byte {shown} of {text:?} on the side {affinity:?} maps back through {position:?}"
            );
        }
        let after = map.edit_position(shown, Affinity::After).offset;
        assert!(after >= last, "positions follow the text at byte {shown}");
        last = after;
    }
}

/// The text of plain and formatted runs maps byte for byte, and its paragraph is the head's.
#[test]
fn maps_the_runs_of_a_paragraph_byte_for_byte() {
    let (mut engine, _, _) = open(concat!(
        "<w:p><w:r><w:t>Plain</w:t></w:r></w:p>",
        r#"<w:p><w:r><w:t xml:space="preserve">ab </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>cd</w:t></w:r></w:p>"#,
    ));
    let (map, text, body) = map_of(&mut engine, 1);
    assert_eq!(text, "ab cd");
    assert_eq!(map.paragraph(), body[1]);
    for offset in 0..=5 {
        let position = map.edit_position(offset, Affinity::After);
        assert_eq!(position, at(body[1], offset as usize, Affinity::After));
    }
    round_trips(&map, &text, 0);
    assert_eq!(map.shown_offset(at(body[0], 0, Affinity::After)), None);
}

/// A hidden run shows no text: the shown place where it stands takes the place before it on
/// the side before and the place after it on the side after, and a place inside it shows where
/// the shown text goes on.
#[test]
fn passes_over_the_text_of_a_hidden_run() {
    let (mut engine, _, _) = open(concat!(
        r#"<w:p><w:r><w:t>ab</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>XYZ</w:t></w:r>"#,
        r#"<w:r><w:t>cd</w:t></w:r></w:p>"#,
    ));
    let (map, text, body) = map_of(&mut engine, 0);
    assert_eq!(text, "abcd");
    let p = body[0];
    assert_eq!(
        map.edit_position(2, Affinity::Before),
        at(p, 2, Affinity::Before)
    );
    assert_eq!(
        map.edit_position(2, Affinity::After),
        at(p, 5, Affinity::After)
    );
    assert_eq!(
        map.edit_position(3, Affinity::After),
        at(p, 6, Affinity::After)
    );
    for affinity in [Affinity::Before, Affinity::After] {
        assert_eq!(map.shown_offset(at(p, 3, affinity)), Some(2));
    }
    round_trips(&map, &text, 0);
}

/// A list label takes no text of the source: each place in it is the start of the paragraph's
/// text, and that start shows after the label.
#[test]
fn puts_the_list_label_before_the_start_of_the_text() {
    let (mut engine, _, _) = open(concat!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr>"#,
        r#"<w:r><w:t>Item</w:t></w:r></w:p>"#,
    ));
    let (head, _) = shown(&engine, 0);
    let label = head.label_len;
    assert!(label > 0, "the paragraph shows its label");
    let (map, text, body) = map_of(&mut engine, 0);
    assert_eq!(text.get(label as usize..), Some("Item"));
    for shown in 0..=label {
        assert_eq!(map.edit_position(shown, Affinity::After).offset, 0);
    }
    assert_eq!(
        map.shown_offset(at(body[0], 0, Affinity::Before)),
        Some(label)
    );
    assert_eq!(
        map.shown_offset(at(body[0], 2, Affinity::After)),
        Some(label + 2)
    );
    round_trips(&map, &text, label);
}

/// A run that shows capitals shows each letter as its capital, which may take more letters
/// than the source's: a place between two of them is the place after the source's letter.
#[test]
fn meets_the_capitals_of_a_run_with_its_letters() {
    let (mut engine, _, _) = open(concat!(
        r#"<w:p><w:r><w:rPr><w:caps/></w:rPr><w:t>straße</w:t></w:r>"#,
        r#"<w:r><w:t xml:space="preserve"> ok</w:t></w:r></w:p>"#,
    ));
    let (map, text, body) = map_of(&mut engine, 0);
    let p = body[0];
    assert_eq!(text, "STRASSE ok");
    for (shown, source) in [(4, 4), (5, 6), (6, 6), (8, 8)] {
        let position = map.edit_position(shown, Affinity::After);
        assert_eq!(
            position,
            at(p, source, Affinity::After),
            "shown byte {shown}"
        );
    }
    for (source, shown) in [(4, 4), (6, 6), (9, 9)] {
        let offset = map.shown_offset(at(p, source, Affinity::After));
        assert_eq!(offset, Some(shown), "source byte {source}");
    }
    for (source, shown) in [(1, 1), (2, 2), (6, 6), (7, 7)] {
        let offset = map.shown_offset(at(p, source, Affinity::Before));
        assert_eq!(
            offset,
            Some(shown),
            "source byte {source} on the side before"
        );
    }
    round_trips_past(&map, &text, (5, 6));
}

/// Checks that each byte of `text` that starts a character maps to a position of the source that
/// maps back to it, on both sides, except the byte `inside`, between the capitals that one letter
/// of the source gives, which maps back to `after`, the place after them.
fn round_trips_past(map: &ShownMap, text: &str, (inside, after): (u32, u32)) {
    for (byte, _) in text.char_indices().chain([(text.len(), ' ')]) {
        let shown = u32::try_from(byte).unwrap();
        let back = if shown == inside { after } else { shown };
        for affinity in [Affinity::Before, Affinity::After] {
            let position = map.edit_position(shown, affinity);
            assert_eq!(
                map.shown_offset(position),
                Some(back),
                "byte {shown} on the side {affinity:?} maps back through {position:?}"
            );
        }
    }
}

/// A soft hyphen that the text does not show meets no shown character.
#[test]
fn passes_over_a_soft_hyphen_that_the_text_leaves_out() {
    let (mut engine, _, _) = open("<w:p><w:r><w:t>hyphen\u{AD}ation</w:t></w:r></w:p>");
    let (map, text, body) = map_of(&mut engine, 0);
    let shown_a = u32::try_from(text.find("ation").unwrap()).unwrap();
    assert_eq!(
        map.edit_position(shown_a, Affinity::After),
        at(body[0], 8, Affinity::After)
    );
    assert_eq!(
        map.shown_offset(at(body[0], 8, Affinity::After)),
        Some(shown_a)
    );
    round_trips(&map, &text, 0);
}

/// Tabs and breaks of their own elements show as the source holds them.
#[test]
fn maps_tabs_and_breaks_of_their_own() {
    let (mut engine, _, _) = open(
        "<w:p><w:r><w:t>a</w:t><w:tab/></w:r><w:r><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t></w:r></w:p>",
    );
    let (map, text, body) = map_of(&mut engine, 0);
    assert_eq!(text, "a\t\tb\nc");
    for offset in 0..=6 {
        assert_eq!(
            map.edit_position(offset, Affinity::After),
            at(body[0], offset as usize, Affinity::After)
        );
    }
    round_trips(&map, &text, 0);
}

/// A field whose value the layout computes shows that value where the field stands; the text
/// around it maps byte for byte.
#[test]
fn puts_a_computed_field_value_where_the_field_stands() {
    let (mut engine, _, _) = open(concat!(
        r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r>"#,
        r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>9</w:t></w:r></w:fldSimple>"#,
        r#"<w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p>"#,
    ));
    let (map, text, body) = map_of(&mut engine, 0);
    assert_eq!(text, "Page 1 end");
    let p = body[0];
    assert_eq!(
        map.edit_position(5, Affinity::Before),
        at(p, 5, Affinity::Before)
    );
    let end = u32::try_from(text.find(" end").unwrap()).unwrap();
    assert_eq!(
        map.edit_position(end + 1, Affinity::After),
        at(p, 7, Affinity::After)
    );
    assert_eq!(map.shown_offset(at(p, 7, Affinity::After)), Some(end + 1));
    assert_eq!(map.shown_offset(at(p, 2, Affinity::After)), Some(2));
}

/// A paragraph whose deleted mark joins it to the next shows its text first, and the source
/// holds that text in the text of the next paragraph: the map is that paragraph's.
#[test]
fn maps_joined_paragraphs_to_the_paragraph_after_them() {
    let (mut engine, _, _) = open(concat!(
        r#"<w:p><w:pPr><w:rPr><w:del w:id="1" w:author="a"/></w:rPr></w:pPr><w:r><w:t>ab</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>cd</w:t></w:r></w:p>"#,
    ));
    let (map, text, body) = map_of(&mut engine, 0);
    assert_eq!(text, "abcd");
    let (first, second) = (body[0], body[1]);
    assert_eq!(map.paragraph(), second);
    for offset in 0..=4 {
        assert_eq!(
            map.edit_position(offset, Affinity::After),
            at(second, offset as usize, Affinity::After)
        );
    }
    assert_eq!(map.shown_offset(at(first, 1, Affinity::After)), None);
    round_trips(&map, &text, 0);
}

/// An object in its text line shows as one object replacement character, which meets the one
/// of the source byte for byte; a floating object shows nothing and has no text.
#[test]
fn maps_an_object_in_its_line_to_its_place() {
    let (mut engine, _, _) = open(concat!(
        r#"<w:p><w:r><w:t xml:space="preserve">See </w:t></w:r>"#,
        r#"<w:r><w:pict><v:rect style="width:24pt;height:12pt"/></w:pict></w:r>"#,
        r#"<w:r><w:pict><v:rect style="position:absolute;width:24pt;height:12pt"/></w:pict></w:r>"#,
        r#"<w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p>"#,
    ));
    let (map, text, body) = map_of(&mut engine, 0);
    assert_eq!(text, "See \u{FFFC} end");
    assert_eq!(engine.source().text(body[0]).unwrap().text(), text);
    for (offset, _) in text.char_indices().chain([(text.len(), ' ')]) {
        let shown = u32::try_from(offset).unwrap();
        assert_eq!(
            map.edit_position(shown, Affinity::After),
            at(body[0], offset, Affinity::After)
        );
    }
    round_trips(&map, &text, 0);
}

/// After an edit, the paragraph that the engine read again from the new version maps to that
/// version's text.
#[test]
fn maps_a_paragraph_read_again_after_an_edit() {
    let (mut engine, fonts, art) = open(concat!(
        "<w:p><w:r><w:t>First</w:t></w:r></w:p>",
        r#"<w:p><w:r><w:t>ab</w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>cd</w:t></w:r></w:p>"#,
    ));
    let p = paragraphs(engine.source().main())[1];
    let typed = Edit::ReplaceText {
        range: EditRange::caret(at(p, 2, Affinity::After)),
        text: "XY".to_owned(),
    };
    engine
        .edit(&[typed], (None, HistoryMode::New), (&fonts, &art))
        .unwrap();
    let (map, text, body) = map_of(&mut engine, 1);
    assert_eq!(text, "abXYcd");
    assert_eq!(map.paragraph(), body[1]);
    assert_eq!(map.edit_position(4, Affinity::After).offset, 4);
    round_trips(&map, &text, 0);
}

/// The paragraphs of other parts and those that F-Office made have no map in the main part.
#[test]
fn maps_no_paragraph_of_another_part() {
    let (engine, _, _) = open("<w:p><w:r><w:t>Text</w:t></w:r></w:p>");
    let (head, text) = shown(&engine, 0);
    let note = ParagraphHead {
        address: Some(Address::top(AddressStep::Footnote(1.try_into().unwrap()))),
        ..head.clone()
    };
    let made = ParagraphHead {
        source_spans: None,
        ..head.clone()
    };
    let unread = ParagraphHead {
        source_spans: Some(Arc::new(ParagraphSpans::default())),
        ..head
    };
    let source = engine.source();
    for other in [&note, &made, &unread] {
        assert_eq!(source.source_paragraph(other), None);
        assert_eq!(source.shown_map(other, &text), None);
    }
}

/// A picture in its text line meets its own object replacement character in the source's text,
/// and the break after it meets the source's line end: the place after the picture is the start
/// of the break.
#[test]
fn maps_the_break_after_a_picture_to_its_line_end() {
    let (mut engine, _, _) = open(concat!(
        r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="457200"/>"#,
        r#"<a:graphic><a:graphicData/></a:graphic></wp:inline></w:drawing></w:r>"#,
        r#"<w:r><w:br/></w:r></w:p>"#,
    ));
    let (map, text, body) = map_of(&mut engine, 0);
    let p = body[0];
    assert_eq!(text, "\u{FFFC}\n");
    assert_eq!(engine.source().text(p).unwrap().text(), text);
    for shown in [0, 3, 4] {
        let position = map.edit_position(shown, Affinity::After);
        assert_eq!(
            position,
            at(p, shown as usize, Affinity::After),
            "shown byte {shown}"
        );
    }
    round_trips(&map, &text, 0);
}
