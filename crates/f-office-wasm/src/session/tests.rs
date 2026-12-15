use serde_json::Value;

use f_office_docs::{Down, Handled, HitKind, PointerEvent, PointerKind};

use super::{Error, Session, down, handled_json};

const CARLITO: &[u8] = include_bytes!(concat!(
    env!(
        "F_OFFICE_UNIT_TEST_FONTS",
        "set F_OFFICE_UNIT_TEST_FONTS to the folder of the test fonts, which holds Carlito-Regular.ttf"
    ),
    "/Carlito-Regular.ttf"
));

/// Two pages of 200 by 300 points: a heading on the first and a word on the second, in
/// 24-point Calibri (drawn by Carlito on the default target).
const TWO_PAGES: &str = r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="48"/></w:rPr><w:t>One</w:t></w:r></w:p><w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="48"/></w:rPr><w:br w:type="page"/><w:t>Two</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="4000" w:h="6000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr>"#;

fn docx() -> Vec<u8> {
    f_office_docx::testing::docx(TWO_PAGES).zip().unwrap()
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

/// A session with Carlito and the two pages open in a viewport of 800 by 600 pixels.
fn opened() -> Session {
    let mut session = Session::new();
    assert_eq!(session.add_font(CARLITO).unwrap(), 1);
    session.open(&docx(), None).unwrap();
    session.resize(800.0, 600.0, 2.0).unwrap();
    session
}

#[test]
fn names_the_fonts_that_a_document_needs_as_json() {
    let target = f_office::Target::all().next().unwrap().to_string();
    let opts = format!(r#"{{"target":"{target}"}}"#);
    let needs = json(&Session::fonts_needed(&docx(), Some(&opts)).unwrap());
    assert_eq!(needs[0]["family"], "Calibri");
    assert!(needs[0]["tried"].is_array());
    assert!(matches!(
        Session::fonts_needed(&docx(), Some(r#"{"target":"no-such-target"}"#)),
        Err(Error::Engine(_))
    ));
    // Bare target strings (non-JSON) are rejected under the OpenOptions contract.
    assert!(matches!(
        Session::fonts_needed(&docx(), Some(&target)),
        Err(Error::Engine(crate::Error::Options(_)))
    ));
}

#[test]
fn opens_a_document_with_its_page_count_and_outline() {
    let mut session = Session::new();
    session.add_font(CARLITO).unwrap();
    let facts = json(&session.open(&docx(), None).unwrap());
    assert_eq!(facts["pageCount"], 2);
    assert_eq!(facts["outline"][0]["text"], "One");
    assert_eq!(facts["outline"][0]["level"], 0);
    assert_eq!(facts["outline"][0]["page"], 0);
    assert_eq!(facts["zoomSteps"][4], 1.0);
    assert_eq!(facts["smallestZoom"], 0.25);
    assert!(session.open(b"no docx", None).is_err());
}

#[test]
fn says_whether_the_open_document_draws_nothing() {
    let mut session = Session::new();
    session.add_font(CARLITO).unwrap();
    assert_eq!(json(&session.open(&docx(), None).unwrap())["empty"], false);
    let blank = f_office_docx::testing::docx("<w:p/><w:p/>").zip().unwrap();
    let empty = json(&session.open(&blank, None).unwrap());
    assert_eq!(
        (empty["empty"].clone(), empty["pageCount"].clone()),
        (true.into(), 1.into())
    );
    assert_eq!(json(&session.finish_layout().unwrap())["empty"], true);
    let bordered = f_office_docx::testing::docx(
        r#"<w:p><w:pPr><w:pBdr><w:top w:val="single" w:sz="8" w:space="1" w:color="000000"/></w:pBdr></w:pPr></w:p>"#,
    )
    .zip()
    .unwrap();
    assert_eq!(
        json(&session.open(&bordered, None).unwrap())["empty"],
        false
    );
}

/// Whether the layout of the session's open document lacks a face of Calibri.
fn lacks_calibri(session: &Session) -> bool {
    let needs = json(&session.font_needs().unwrap());
    let needs = needs.as_array().cloned().unwrap_or_default();
    needs.iter().any(|need| need["family"] == "Calibri")
}

#[test]
fn names_the_fonts_that_a_staged_document_lacks_with_the_fonts_that_it_has() {
    let mut session = Session::new();
    assert!(matches!(session.staged_font_needs(), Err(Error::NotOpen)));
    let staged = json(&session.stage_docx(&docx(), None).unwrap());
    let calibri = |needs: &Value| {
        let needs = needs.as_array().cloned().unwrap_or_default();
        needs.iter().any(|need| need["family"] == "Calibri")
    };
    assert!(calibri(&staged));
    assert!(calibri(&json(&session.staged_font_needs().unwrap())));
    session.add_font(CARLITO).unwrap();
    assert!(!calibri(&json(&session.staged_font_needs().unwrap())));
    session.begin_open_staged().unwrap();
    assert_eq!(json(&session.finish_layout().unwrap())["pageCount"], 2);
}

#[test]
fn needs_an_open_document_for_its_font_needs_and_a_new_layout() {
    let mut session = Session::new();
    assert!(matches!(session.font_needs(), Err(Error::NotOpen)));
    assert!(matches!(session.relayout(), Err(Error::NotOpen)));
}

#[test]
fn lays_the_open_document_out_again_once_with_the_faces_added_after_it_opened() {
    let mut session = Session::new();
    session.open(&docx(), None).unwrap();
    assert!(lacks_calibri(&session));
    // A face added to an open document waits for the new layout, and the same file again adds
    // nothing.
    assert_eq!(session.add_font(CARLITO).unwrap(), 1);
    assert_eq!(session.add_font(CARLITO).unwrap(), 0);
    assert!(lacks_calibri(&session));
    let facts = json(&session.relayout().unwrap());
    assert_eq!(
        (&facts["complete"], &facts["pageCount"]),
        (&true.into(), &2.into())
    );
    assert_eq!(facts["invalidatedPages"], serde_json::json!([0, 1]));
    assert!(!lacks_calibri(&session));
}

#[test]
fn needs_an_open_document_for_the_viewer_calls() {
    let mut session = Session::new();
    assert!(matches!(session.frame(), Err(Error::NotOpen)));
    assert!(matches!(session.draw(0, 96), Err(Error::NotOpen)));
    assert!(matches!(session.resize(1.0, 1.0, 1.0), Err(Error::NotOpen)));
    assert_eq!(Error::NotOpen.to_string(), "no document is open");
}

#[test]
fn goes_to_a_headings_line_with_the_text_map_of_its_page_and_names_it_in_the_frame() {
    let mut session = opened();
    session.go_to_page(1).unwrap();
    let frame = json(&session.frame().unwrap());
    assert_eq!(frame["currentHeading"], 0);
    session.go_to_heading(0).unwrap();
    let frame = json(&session.frame().unwrap());
    assert_eq!(frame["currentHeading"], 0);
    // The heading's line stands at the top margin of its page, a gap below the viewport's top.
    let top = frame["scroll"][1].as_f64().unwrap();
    assert!(top > 0.0 && top < 300.0, "{top}");
    session.go_to_heading(5).unwrap();
    assert_eq!(json(&session.frame().unwrap())["scroll"][1], top);
    assert!(matches!(
        Session::new().go_to_heading(0),
        Err(Error::NotOpen)
    ));
}

/// Two pages of 200 by 300 points in 24-point Carlito: on the first, a link to the bookmark
/// `There` and a link to a web page; then a paragraph whose page break puts the bookmark, after a
/// word, on the second page.
fn linked() -> Vec<u8> {
    let run = |content: &str| {
        format!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="48"/></w:rPr>{content}</w:r>"#
        )
    };
    let body = format!(
        r#"<w:p><w:hyperlink w:anchor="There">{}</w:hyperlink></w:p><w:p><w:hyperlink xmlns:r="{}" r:id="rIdWeb" w:tooltip="The web">{}</w:hyperlink></w:p><w:p>{}<w:bookmarkStart w:id="1" w:name="There"/>{}<w:bookmarkEnd w:id="1"/></w:p><w:sectPr><w:pgSz w:w="4000" w:h="6000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr>"#,
        run("<w:t>Go</w:t>"),
        f_office_docx::testing::RELATIONSHIPS,
        run("<w:t>Web</w:t>"),
        run(r#"<w:br w:type="page"/><w:t xml:space="preserve">Here </w:t>"#),
        run("<w:t>now</w:t>"),
    );
    f_office_docx::testing::docx(&body)
        .external_relationship(
            "word/document.xml",
            "rIdWeb",
            "hyperlink",
            "https://example.com/",
        )
        .zip()
        .unwrap()
}

/// A session with Carlito and the pages of [`linked`] open in a viewport of 800 by 300 pixels.
fn linked_session() -> Session {
    let mut session = Session::new();
    session.add_font(CARLITO).unwrap();
    session.open(&linked(), None).unwrap();
    session.resize(800.0, 300.0, 1.0).unwrap();
    session
}

#[test]
fn gives_the_link_under_a_point_as_json() {
    let mut session = linked_session();
    let frame = json(&session.frame().unwrap());
    let mut link_at = |point| json(&session.link_at(at(&frame, 0, point)).unwrap());
    assert_eq!(
        link_at((40.0, 50.0)),
        serde_json::json!({"target": {"kind": "bookmark", "name": "There"}, "tooltip": null})
    );
    assert_eq!(
        link_at((40.0, 80.0)),
        serde_json::json!({
            "target": {"kind": "external", "address": "https://example.com/"},
            "tooltip": "The web"
        })
    );
    assert_eq!(link_at((180.0, 50.0)), Value::Null);
    assert!(matches!(
        Session::new().link_at((0.0, 0.0)),
        Err(Error::NotOpen)
    ));
}

#[test]
fn lists_the_links_of_a_page_with_their_boxes_as_shares_of_the_page() {
    let mut session = linked_session();
    let links = json(&session.page_links(0).unwrap());
    let links = links.as_array().unwrap();
    let texts: Vec<&str> = links
        .iter()
        .map(|link| link["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["Go", "Web"]);
    assert_eq!(links[1]["target"]["address"], "https://example.com/");
    assert_eq!(links[1]["tooltip"], "The web");
    let first = &links[0]["boxes"][0];
    let hundredths: Vec<f64> = ["left", "top", "width", "height"]
        .iter()
        .map(|key| (first[*key].as_f64().unwrap() * 100.0).round())
        .collect();
    // At the margins of 36 points of a page of 200 by 300 points, a line of 24-point text.
    assert_eq!(hundredths, [18.0, 12.0, 14.0, 11.0]);
}

#[test]
fn lists_no_links_for_a_page_without_one_or_that_does_not_exist() {
    let mut session = linked_session();
    assert_eq!(json(&session.page_links(1).unwrap()), serde_json::json!([]));
    assert_eq!(json(&session.page_links(9).unwrap()), serde_json::json!([]));
    assert!(matches!(Session::new().page_links(0), Err(Error::NotOpen)));
}

#[test]
fn goes_to_a_bookmark_across_a_page_break() {
    let mut session = linked_session();
    assert!(!session.go_to_bookmark("Nowhere").unwrap());
    assert!(session.go_to_bookmark("There").unwrap());
    let frame = json(&session.frame().unwrap());
    assert_eq!(frame["currentPage"], 1);
    // The line of the bookmark stands at the top margin of the second page, a gap below the
    // viewport's top.
    let second = (frame["pages"].as_array().unwrap().iter())
        .find(|page| page["index"] == 1)
        .unwrap();
    let line_top = second["top"].as_f64().unwrap() + 36.0 * 96.0 / 72.0;
    let scroll = frame["scroll"][1].as_f64().unwrap();
    assert!(
        (line_top - scroll - f_office_docs::GAP).abs() < 1e-9,
        "{scroll}"
    );
    assert!(matches!(
        Session::new().go_to_bookmark("There"),
        Err(Error::NotOpen)
    ));
}

#[test]
fn gives_the_frame_as_json() {
    let frame = json(&opened().frame().unwrap());
    assert_eq!(frame["pageCount"], 2);
    assert_eq!(frame["zoom"], 1.0);
    assert_eq!(frame["pages"][0]["index"], 0);
    assert_eq!(frame["pages"][0]["drawn"], Value::Null);
    assert_eq!(frame["draw"][0]["dpi"], 192);
}

#[test]
fn shows_the_place_that_a_frame_gave() {
    let mut session = opened();
    session.scroll_to(0.0, 100.0).unwrap();
    let place = json(&session.frame().unwrap())["place"].clone();
    session.scroll_to(0.0, 0.0).unwrap();
    let (page, x, y) = (&place["page"], &place["x"], &place["y"]);
    let page = usize::try_from(page.as_u64().unwrap()).unwrap();
    session
        .show_place(page, x.as_f64().unwrap(), y.as_f64().unwrap())
        .unwrap();
    let frame = json(&session.frame().unwrap());
    assert_eq!(frame["place"], place);
    assert_eq!(frame["scroll"][1], 100.0);
    assert!(matches!(
        Session::new().show_place(0, 0.0, 0.0),
        Err(Error::NotOpen)
    ));
}

#[test]
fn draws_what_the_frame_asks_for() {
    let mut session = opened();
    let frame = json(&session.frame().unwrap());
    let page = u32::try_from(frame["draw"][0]["page"].as_u64().unwrap()).unwrap();
    let drawing = session.draw(page, 192).unwrap();
    assert_eq!((drawing.width, drawing.height), (533, 800));
    assert_eq!(drawing.pixels.len(), 533 * 800 * 4);
    let frame = json(&session.frame().unwrap());
    let drawn = frame["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|shown| shown["index"] == page);
    assert_eq!(drawn.map(|shown| shown["drawn"].clone()), Some(192.into()));
}

#[test]
fn draws_a_print_copy_without_counting_it_as_a_drawing_of_the_shell() {
    let mut session = opened();
    let frame = json(&session.frame().unwrap());
    let page = frame["draw"][0]["page"].clone();
    let index = u32::try_from(page.as_u64().unwrap()).unwrap();
    let copy = session.print_page(index, 192).unwrap();
    assert_eq!((copy.width, copy.height), (533, 800));
    let frame = json(&session.frame().unwrap());
    let shown = (frame["pages"].as_array().unwrap().iter()).find(|shown| shown["index"] == page);
    assert_eq!(shown.map(|shown| shown["drawn"].clone()), Some(Value::Null));
    assert!(matches!(
        Session::new().print_page(0, 96),
        Err(Error::NotOpen)
    ));
}

#[test]
fn writes_the_open_document_as_a_pdf() {
    let pdf = opened().pdf().unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.len() > 1_000);
    assert!(matches!(Session::new().pdf(), Err(Error::NotOpen)));
}

#[test]
fn asks_again_for_the_drawings_that_it_forgot() {
    let mut session = opened();
    let asked = json(&session.frame().unwrap())["draw"].clone();
    assert_eq!(
        json(&session.frame().unwrap())["draw"],
        serde_json::json!([])
    );
    session.forget_requests().unwrap();
    assert_eq!(json(&session.frame().unwrap())["draw"], asked);
}

#[test]
fn asks_for_no_drawing_until_a_zoom_gesture_ends() {
    let mut session = opened();
    session.gesture_zoom(1.5, Some((10.0, 10.0))).unwrap();
    let frame = json(&session.frame().unwrap());
    assert_eq!(
        (
            frame["zoom"].as_f64(),
            frame["draw"].as_array().map(Vec::len)
        ),
        (Some(1.5), Some(0))
    );
    session.end_gesture().unwrap();
    assert_eq!(json(&session.frame().unwrap())["draw"][0]["dpi"], 288);
    assert!(matches!(Session::new().end_gesture(), Err(Error::NotOpen)));
}

/// The viewport's point at `x`, `y` points of page `page` in `frame`.
fn at(frame: &Value, page: usize, (x, y): (f64, f64)) -> (f64, f64) {
    let shown = &frame["pages"][page];
    let scale = frame["zoom"].as_f64().unwrap() * 96.0 / 72.0;
    (
        shown["left"].as_f64().unwrap() + x * scale - frame["scroll"][0].as_f64().unwrap(),
        shown["top"].as_f64().unwrap() + y * scale - frame["scroll"][1].as_f64().unwrap(),
    )
}

/// The number of boxes in `frame` at `key`, such as the selection's.
fn boxes(frame: &Value, key: &str) -> Option<usize> {
    frame[key].as_array().map(Vec::len)
}

#[test]
fn selects_the_text_of_the_pages_that_it_shows_with_a_drag() {
    let mut session = opened();
    let frame = json(&session.frame().unwrap());
    // The line of "One" lies in the margins of 36 points, in its line box from the top margin.
    let on = at(&frame, 0, (40.0, 50.0));
    assert!(session.over_text(on).unwrap());
    assert!(!session.over_text(at(&frame, 0, (180.0, 50.0))).unwrap());
    let press = |at| down(at, true, "mouse", false, false, 0.0, "page").unwrap();
    session.pointer(press(at(&frame, 0, (20.0, 50.0)))).unwrap();
    let to = |at, time| PointerEvent::Move { at, time };
    let handled = session.pointer(to(at(&frame, 0, (190.0, 50.0)), 16.0));
    assert_eq!(
        handled.unwrap(),
        Handled {
            changed: true,
            ended: false
        }
    );
    let handled = session.pointer(to(at(&frame, 0, (195.0, 50.0)), 32.0));
    assert_eq!(handled.unwrap(), Handled::default());
    let up = PointerEvent::Up {
        at: at(&frame, 0, (195.0, 50.0)),
        time: 48.0,
    };
    let handled = session.pointer(up).unwrap();
    assert_eq!(handled_json(handled), r#"{"changed":false,"ended":true}"#);
    assert_eq!(session.selected_text().unwrap(), "One");
    assert_eq!(
        boxes(&json(&session.frame().unwrap()), "selection"),
        Some(1)
    );
}

#[test]
fn gives_the_carets_of_the_selection_and_moves_an_end_by_its_handle() {
    let mut session = opened();
    let frame = json(&session.frame().unwrap());
    let on = at(&frame, 0, (40.0, 50.0));
    for time in [0.0, 100.0] {
        session
            .pointer(down(on, true, "pen", false, false, time, "page").unwrap())
            .unwrap();
        session
            .pointer(PointerEvent::Up {
                at: on,
                time: time + 20.0,
            })
            .unwrap();
    }
    assert_eq!(session.selected_text().unwrap(), "One");
    let to = |at, time| PointerEvent::Move { at, time };
    let frame = json(&session.frame().unwrap());
    assert_eq!(boxes(&frame, "selection"), Some(1));
    let ends = &frame["selectionEnds"];
    assert!(
        ends[0]["left"].as_f64() < ends[1]["left"].as_f64(),
        "{ends}"
    );
    assert_eq!(ends[0]["width"], 0.0);
    // The handle of the end, dragged back before the line, leaves nothing selected.
    let grab = down(
        at(&frame, 0, (60.0, 80.0)),
        true,
        "touch",
        false,
        false,
        100.0,
        "end-handle",
    );
    session.pointer(grab.unwrap()).unwrap();
    session
        .pointer(to(at(&frame, 0, (0.0, 80.0)), 116.0))
        .unwrap();
    let up = PointerEvent::Up {
        at: at(&frame, 0, (0.0, 80.0)),
        time: 132.0,
    };
    session.pointer(up).unwrap();
    assert_eq!(session.selected_text().unwrap(), "");
    assert_eq!(
        json(&session.frame().unwrap())["selectionEnds"],
        json("[null, null]")
    );
}

#[test]
fn selects_a_word_on_another_page_and_the_whole_body() {
    let mut session = opened();
    let frame = json(&session.frame().unwrap());
    let on = at(&frame, 1, (40.0, 50.0));
    for time in [0.0, 100.0] {
        let press = down(on, true, "pen", false, false, time, "page").unwrap();
        session.pointer(press).unwrap();
        session
            .pointer(PointerEvent::Up {
                at: on,
                time: time + 50.0,
            })
            .unwrap();
    }
    assert_eq!(session.selected_text().unwrap(), "Two");
    session.select_all().unwrap();
    let all = session.selected_text().unwrap();
    assert!(all.starts_with("One\n") && all.ends_with("Two"), "{all:?}");
    session.clear_selection().unwrap();
    assert_eq!(session.selected_text().unwrap(), "");
}

#[test]
fn finds_text_on_every_page_with_case_folding() {
    let mut session = opened();
    assert_eq!(session.find("TWO").unwrap(), 1);
    let frame = json(&session.frame().unwrap());
    assert_eq!(boxes(&frame, "matches"), Some(1));
    assert_eq!(frame["currentMatch"], 0);
    assert_eq!(frame["matches"][0].as_array().map(Vec::len), Some(1));
    session.find_step(true).unwrap();
    session.find_step(false).unwrap();
    assert_eq!(json(&session.frame().unwrap())["currentMatch"], 0);
    assert_eq!(session.find("none").unwrap(), 0);
}

#[test]
fn reads_each_page_with_the_levels_of_its_headings() {
    let mut session = opened();
    let read = |session: &mut Session, page| json(&session.reading_text(page).unwrap());
    assert_eq!(
        read(&mut session, 0),
        json(r#"[{"text": "One", "level": 0}]"#)
    );
    assert_eq!(
        read(&mut session, 1),
        json(r#"[{"text": "Two", "level": null}]"#)
    );
    assert_eq!(read(&mut session, 2), json("[]"));
    assert!(matches!(
        Session::new().reading_text(0),
        Err(Error::NotOpen)
    ));
}

#[test]
fn needs_an_open_document_for_the_text_calls() {
    let mut session = Session::new();
    assert!(matches!(session.find("a"), Err(Error::NotOpen)));
    assert!(matches!(session.select_all(), Err(Error::NotOpen)));
    assert!(matches!(session.over_text((0.0, 0.0)), Err(Error::NotOpen)));
}

#[test]
fn needs_no_dictionaries_for_latin_text_and_refuses_a_wrong_blob() {
    let mut session = opened();
    assert_eq!(json(&session.frame().unwrap())["needsDictionaries"], false);
    let error = session.add_dictionaries(b"no data".to_vec()).unwrap_err();
    assert!(matches!(error, Error::Dictionaries(_)));
    assert!(error.to_string().starts_with("the word dictionaries"));
}

#[test]
fn zooms_scrolls_and_goes_to_a_page() {
    let mut session = opened();
    session.zoom_step(true, None).unwrap();
    assert_eq!(json(&session.frame().unwrap())["zoom"], 1.1);
    session.zoom_step(false, None).unwrap();
    session.set_zoom("fixed", 2.0, Some((0.0, 0.0))).unwrap();
    assert_eq!(json(&session.frame().unwrap())["zoom"], 2.0);
    session.set_zoom("fit-width", 0.0, None).unwrap();
    session.set_zoom("fit-page", 0.0, None).unwrap();
    let error = session.set_zoom("wide", 1.0, None).unwrap_err();
    assert!(error.to_string().contains("\"wide\""));
    session.set_zoom("fixed", 1.0, None).unwrap();
    session.go_to_page(1).unwrap();
    assert_eq!(json(&session.frame().unwrap())["currentPage"], 1);
    session.scroll_to(0.0, 0.0).unwrap();
    assert_eq!(json(&session.frame().unwrap())["scroll"][1], 0.0);
}

#[test]
fn names_the_kinds_of_a_press() {
    let touch = Down {
        at: (1.0, 2.0),
        primary: false,
        pointer: PointerKind::Touch,
        shift: true,
        command: true,
        time: 3.0,
        hit: HitKind::ScrollBar,
    };
    assert_eq!(
        down((1.0, 2.0), false, "touch", true, true, 3.0, "scroll-bar").unwrap(),
        PointerEvent::Down(touch)
    );
    for hit in ["gap", "start-handle", "end-handle"] {
        assert!(
            down((0.0, 0.0), true, "pen", false, false, 0.0, hit).is_ok(),
            "{hit}"
        );
    }
    let error = down((0.0, 0.0), true, "finger", false, false, 0.0, "page").unwrap_err();
    assert_eq!(
        error.to_string(),
        r#""finger" is no pointer kind or hit kind: use mouse, pen or touch and page, gap, scroll-bar, start-handle or end-handle"#
    );
    assert!(matches!(
        down((0.0, 0.0), true, "mouse", false, false, 0.0, "margin"),
        Err(Error::Input(name)) if name == "margin"
    ));
}

#[test]
fn needs_an_open_document_for_the_pointer() {
    assert!(matches!(
        Session::new().pointer(PointerEvent::Blur),
        Err(Error::NotOpen)
    ));
}

struct VecSource(Vec<u8>);

impl crate::RandomAccessRead for VecSource {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let start = usize::try_from(offset).unwrap_or(self.0.len());
        let tail = self.0.get(start..).unwrap_or(&[]);
        let n = tail.len().min(buf.len());
        if let (Some(dst), Some(src)) = (buf.get_mut(..n), tail.get(..n)) {
            dst.copy_from_slice(src);
        }
        Ok(n)
    }
}

#[test]
fn opens_from_random_access_source_streams_pdf_and_uses_progressive_draft() {
    let source: std::sync::Arc<dyn crate::RandomAccessRead> =
        std::sync::Arc::new(VecSource(docx()));
    let needs = json(&Session::fonts_needed_source(source.clone(), None).unwrap());
    assert_ne!(needs.as_array().unwrap().len(), 0);

    let mut session = Session::new();
    session.set_progressive_draft(true);
    assert_eq!(session.add_font(CARLITO).unwrap(), 1);
    let facts = json(&session.open_source(source, None).unwrap());
    assert_eq!(facts["pageCount"], 2);
    session.resize(800.0, 600.0, 2.0).unwrap();

    // First HiDPI frame asks for 96 DPI draft before crisp 192 DPI.
    let draft_frame = json(&session.frame().unwrap());
    assert_eq!(draft_frame["draw"][0]["dpi"], 96);
    let _ = session.draw(0, 96).unwrap();
    let sharp_frame = json(&session.frame().unwrap());
    assert_eq!(sharp_frame["draw"][0]["dpi"], 192);

    // Streaming PDF output matches buffered PDF bytes.
    let mut streamed = Vec::new();
    session.write_pdf_to(&mut streamed).unwrap();
    assert!(streamed.starts_with(b"%PDF-"));
    assert_eq!(streamed, session.pdf().unwrap());
}

fn five_page_docx() -> Vec<u8> {
    use std::fmt::Write as _;
    let mut body = String::new();
    let rpr = r#"<w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr>"#;
    for page in 1..=5 {
        let br = if page > 1 {
            r#"<w:br w:type="page"/>"#
        } else {
            ""
        };
        let _ = write!(
            body,
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r>{rpr}{br}<w:t>Chapter {page}</w:t></w:r></w:p>"#
        );
        for line in 1..=6 {
            let _ = write!(
                body,
                "<w:p><w:r>{rpr}<w:t>Paragraph {line} on page {page} of the document.</w:t></w:r></w:p>"
            );
        }
    }
    f_office_docx::testing::docx(&body).zip().unwrap()
}

fn step_until_complete(session: &mut Session, max_blocks: usize) -> (usize, u64, Vec<u64>) {
    let mut steps = 0;
    let mut last_count = 1u64;
    let mut invalidated = Vec::new();
    loop {
        let step = json(&session.step_layout(max_blocks).unwrap());
        let count = step["pageCount"].as_u64().unwrap();
        assert!(count >= last_count);
        last_count = count;
        for page in step["invalidatedPages"].as_array().unwrap() {
            if let Some(idx) = page.as_u64() {
                invalidated.push(idx);
            }
        }
        steps += 1;
        assert!(steps < 100, "incremental layout did not converge");
        if step["complete"].as_bool().unwrap() {
            return (steps, last_count, invalidated);
        }
    }
}

fn open_sync_session(bytes: &[u8]) -> (Session, Value) {
    let mut session = Session::new();
    let _ = session.add_font(CARLITO).unwrap();
    let facts = json(&session.open(bytes, None).unwrap());
    (session, facts)
}

#[test]
fn stages_and_opens_incrementally_from_page_one_matching_sync_open() {
    let bytes = five_page_docx();
    let source: std::sync::Arc<dyn crate::RandomAccessRead> =
        std::sync::Arc::new(VecSource(bytes.clone()));
    let (sync_session, sync_facts) = open_sync_session(&bytes);
    assert_eq!(sync_facts["pageCount"], 5);

    let mut inc = Session::new();
    let needs = json(&inc.stage_source(source, None).unwrap());
    assert_ne!(needs.as_array().unwrap().len(), 0);
    let _ = inc.add_font(CARLITO).unwrap();
    let first = json(&inc.begin_open_staged().unwrap());
    assert_eq!(
        (&first["pageCount"], &first["complete"]),
        (&json("1"), &json("false"))
    );
    inc.resize(800.0, 600.0, 1.0).unwrap();

    // Page 0 is already drawable and matches synchronous open pixel-for-pixel before Pages 2..5 lay out!
    assert_eq!(
        inc.draw(0, 96).unwrap(),
        sync_session.print_page(0, 96).unwrap()
    );

    let (steps, final_count, _) = step_until_complete(&mut inc, 4);
    assert!(
        steps > 1 && final_count == 5,
        "steps={steps}, pages={final_count}"
    );
    assert_eq!(
        inc.print_page(4, 96).unwrap(),
        sync_session.print_page(4, 96).unwrap()
    );
    assert_eq!(inc.pdf().unwrap(), sync_session.pdf().unwrap());
}

#[test]
fn mid_stream_find_fast_forwards_incremental_layout() {
    let bytes = five_page_docx();
    let mut inc_find = Session::new();
    let _ = inc_find.stage_docx(&bytes, None).unwrap();
    let _ = inc_find.add_font(CARLITO).unwrap();
    assert_eq!(
        json(&inc_find.begin_open_staged().unwrap())["complete"],
        false
    );
    assert_eq!(inc_find.find("Chapter 5").unwrap(), 1);
}

#[test]
fn incremental_open_handles_two_pass_numpages_and_invalidates_changed_page() {
    let rpr = r#"<w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr>"#;
    let body = format!(
        concat!(
            r#"<w:p><w:r>{rpr}<w:t>Total: </w:t></w:r>"#,
            r#"<w:r>{rpr}<w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r>{rpr}<w:instrText> NUMPAGES </w:instrText></w:r>"#,
            r#"<w:r>{rpr}<w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r>{rpr}<w:t>1</w:t></w:r>"#,
            r#"<w:r>{rpr}<w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
            r#"<w:p><w:r>{rpr}<w:br w:type="page"/><w:t>Second page body</w:t></w:r></w:p>"#,
            r#"<w:p><w:r>{rpr}<w:br w:type="page"/><w:t>Third page body</w:t></w:r></w:p>"#,
        ),
        rpr = rpr,
    );
    let bytes = f_office_docx::testing::docx(&body).zip().unwrap();

    let mut sync_session = Session::new();
    let _ = sync_session.add_font(CARLITO).unwrap();
    assert_eq!(
        json(&sync_session.open(&bytes, None).unwrap())["pageCount"],
        3
    );
    let expected_page0 = sync_session.print_page(0, 96).unwrap();

    let mut inc = Session::new();
    let _ = inc.stage_docx(&bytes, None).unwrap();
    let _ = inc.add_font(CARLITO).unwrap();
    let first = json(&inc.begin_open_staged().unwrap());
    assert_eq!(
        (&first["pageCount"], &first["complete"]),
        (&json_u32(1), &serde_json::Value::Bool(false))
    );

    let (_, final_count, invalidated) = step_until_complete(&mut inc, 1);
    assert_eq!(final_count, 3);
    assert!(invalidated.contains(&0));
    assert_eq!(inc.print_page(0, 96).unwrap(), expected_page0);

    // Idempotent calls after completion preserve block units and final pass number (2 for NUMPAGES).
    let after_step = json(&inc.step_layout(4).unwrap());
    assert_eq!(
        (
            &after_step["complete"],
            &after_step["blocksDone"],
            &after_step["blocksTotal"],
            &after_step["pass"],
        ),
        (
            &serde_json::Value::Bool(true),
            &json_u32(3),
            &json_u32(3),
            &json_u32(2),
        )
    );
    assert_eq!(json(&inc.finish_layout().unwrap()), after_step);
}

fn json_u32(value: u32) -> serde_json::Value {
    serde_json::Value::from(value)
}

#[test]
fn fidelity_updates_on_open_and_on_a_new_layout_with_an_added_font() {
    use f_office_docx::testing::{self, WordParts as _};

    let rpr = r#"<w:rPr><w:rFonts w:ascii="MyBrandFont" w:hAnsi="MyBrandFont"/></w:rPr>"#;
    let body = format!("<w:p><w:pPr>{rpr}</w:pPr><w:r>{rpr}<w:t>Hello world</w:t></w:r></w:p>");
    let themed = testing::docx(&body)
        .plain_styles()
        .word_part(
            "ft",
            "fontTable",
            "fontTable.xml",
            "fonts",
            r#"<w:font w:name="MyBrandFont"><w:family w:val="swiss"/></w:font>"#,
        )
        .relationship(testing::DOCUMENT, "th", "theme", "theme/theme1.xml")
        .part(
            "word/theme/theme1.xml",
            r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme name="Test"><a:majorFont><a:latin typeface="Calibri"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#,
        )
        .zip()
        .unwrap();

    let mut session = Session::new();
    assert!(matches!(session.fidelity(), Err(Error::NotOpen)));

    let open_facts = json(&session.open(&themed, None).unwrap());
    let before = json(&session.fidelity().unwrap());
    assert_eq!(open_facts["fidelity"], before);
    assert_eq!(
        (&before["level"], &before["fonts"][0]["matchKind"]),
        (
            &serde_json::json!("degraded"),
            &serde_json::json!("missing")
        )
    );

    assert_eq!(session.add_font(CARLITO).unwrap(), 1);
    let facts = json(&session.relayout().unwrap());
    let after = json(&session.fidelity().unwrap());
    assert_eq!(facts["fidelity"], after);
    assert_eq!(
        (
            &after["level"],
            &after["fonts"][0]["asked"],
            &after["fonts"][0]["used"],
            &after["fonts"][0]["matchKind"],
        ),
        (
            &serde_json::json!("approximate"),
            &serde_json::json!("MyBrandFont"),
            &serde_json::json!("Carlito"),
            &serde_json::json!("fallback"),
        )
    );
}

#[test]
fn fidelity_updates_on_incremental_finish() {
    let multi = five_page_docx();
    let mut inc = Session::new();
    let _ = inc.stage_docx(&multi, None).unwrap();
    let _ = inc.add_font(CARLITO).unwrap();
    let first = json(&inc.begin_open_staged().unwrap());
    assert_eq!(
        (&first["complete"], &first["fidelity"]),
        (&serde_json::json!(false), &serde_json::Value::Null)
    );

    let finished = json(&inc.finish_layout().unwrap());
    assert_eq!(
        (&finished["complete"], &finished["fidelity"]),
        (&serde_json::json!(true), &json(&inc.fidelity().unwrap()))
    );
    assert!(
        finished["fidelity"]["fonts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|font| font["asked"] == "Calibri" && font["used"] == "Carlito")
    );
}

fn assert_search_and_selection_cleared(session: &mut Session, hidden_term: &str) {
    let frame = json(&session.frame().unwrap());
    assert_eq!(frame["matches"], serde_json::json!([]));
    assert_eq!(frame["currentMatch"], serde_json::Value::Null);
    assert_eq!(boxes(&frame, "selection"), Some(0));
    assert_eq!(session.selected_text().unwrap(), "");
    assert_eq!(session.find(hidden_term).unwrap(), 0);
}

#[test]
fn markup_mode_switch_clears_stale_search_and_selection() {
    let docx = f_office_docx::testing::docx(concat!(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:t>Keep </w:t></w:r>"#,
        r#"<w:ins w:id="1" w:author="A" w:date="2026-12-01T00:00:00Z"><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:t>InsertedTerm</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:del w:id="2" w:author="A" w:date="2026-12-01T00:00:00Z"><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:delText>DeletedTerm</w:delText></w:r></w:del></w:p>"#,
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#,
    ))
    .zip()
    .unwrap();

    let mut session = Session::new();
    let _ = session.add_font(CARLITO).unwrap();
    let _ = session.open(&docx, None).unwrap();
    session.resize(800.0, 600.0, 2.0).unwrap();

    // In Original mode, deleted text is visible in the body and inserted text is hidden.
    session.set_markup_mode("original").unwrap();
    assert_eq!(session.find("DeletedTerm").unwrap(), 1);
    session.select_all().unwrap();
    assert!(session.selected_text().unwrap().contains("DeletedTerm"));

    // Switching to NoMarkup hides the deletion; stale matches and selection must clear.
    session.set_markup_mode("none").unwrap();
    assert_search_and_selection_cleared(&mut session, "DeletedTerm");

    // Likewise switching from NoMarkup to Original hides the insertion and clears search/selection.
    assert_eq!(session.find("InsertedTerm").unwrap(), 1);
    session.select_all().unwrap();
    assert!(session.selected_text().unwrap().contains("InsertedTerm"));
    session.set_markup_mode("original").unwrap();
    assert_search_and_selection_cleared(&mut session, "InsertedTerm");
}
