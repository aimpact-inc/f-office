//! Tests of the viewer: the frames that its events give.

use f_office::{LineTextEnd, TextStory};

use super::{DrawRequest, Frame, GAP, OutlineEntry, PIXELS_PER_POINT, Unit, Viewer, Zoom};
use crate::text::tests::{chars, line, paragraph};

/// A US Letter page, 816 by 1,056 CSS pixels at 100%.
const LETTER: (f64, f64) = (612.0, 792.0);

/// A viewer of `count` Letter pages in a viewport of 800 by 600 CSS pixels on a screen of
/// twice the CSS pixels.
fn viewer(count: usize) -> Viewer {
    let mut viewer = Viewer::new(vec![LETTER; count], Vec::new());
    viewer.resize(800.0, 600.0, 2.0);
    viewer
}

/// The point in points of the page under the point `at` of the viewport, in `frame`.
fn page_point(frame: &Frame, at: (f64, f64)) -> (usize, f64, f64) {
    let (x, y) = (frame.scroll.0 + at.0, frame.scroll.1 + at.1);
    let page = frame
        .pages
        .iter()
        .find(|page| page.place.top <= y && y < page.place.bottom())
        .unwrap();
    let scale = frame.zoom * PIXELS_PER_POINT;
    (
        page.index,
        (x - page.place.left) / scale,
        (y - page.place.top) / scale,
    )
}

#[test]
fn asks_for_the_near_pages_at_screen_sharpness_once_and_shows_their_drawings() {
    let mut viewer = viewer(3);
    let frame = viewer.frame();
    // The area is wider than the viewport by a gap on each side of the 816-pixel page.
    assert_eq!(frame.area, (816.0 + 2.0 * GAP, 3.0 * 1056.0 + 4.0 * GAP));
    assert_eq!(
        (frame.current_page, frame.page_count, frame.zoom),
        (0, 3, 1.0)
    );
    // Page 1 starts within one viewport below the viewport; page 2 does not.
    let shown: Vec<usize> = frame.pages.iter().map(|page| page.index).collect();
    assert_eq!(shown, [0, 1]);
    let request = |page| DrawRequest { page, dpi: 192 };
    assert_eq!(frame.draw, [request(0), request(1)]);
    assert_eq!(viewer.frame().draw, []);
    viewer.drawn(0, 192);
    let drawn: Vec<Option<u32>> = viewer.frame().pages.iter().map(|page| page.drawn).collect();
    assert_eq!(drawn, [Some(192), None]);
    viewer.forget_requests();
    assert_eq!(viewer.frame().draw, [request(1)]);
}

#[test]
fn shows_the_place_of_another_viewer_again_at_another_size() {
    let mut first = viewer(5);
    first.set_zoom(Zoom::Fixed(2.0), None);
    first.scroll_to(300.0, 4321.0);
    let place = first.place().unwrap();
    assert_eq!(first.frame().place, Some(place));
    assert_eq!(place.page, 2);
    let mut second = Viewer::new(vec![LETTER; 5], Vec::new());
    second.resize(1000.0, 700.0, 1.0);
    second.set_zoom(Zoom::Fixed(2.0), None);
    second.show_place(place);
    let again = second.place().unwrap();
    assert_eq!(again.page, place.page);
    assert!((again.x - place.x).abs() < 1e-9 && (again.y - place.y).abs() < 1e-9);
    let before = second.frame().scroll;
    second.show_place(super::PagePoint { page: 9, ..place });
    assert_eq!(second.frame().scroll, before);
}

#[test]
fn scrolls_within_the_area_and_to_the_top_of_a_page() {
    let mut viewer = viewer(3);
    viewer.scroll_to(-50.0, 1e9);
    let frame = viewer.frame();
    assert_eq!(frame.scroll, (0.0, frame.area.1 - 600.0));
    assert_eq!(frame.current_page, 2);
    viewer.go_to_page(1);
    let frame = viewer.frame();
    let page = frame.pages.iter().find(|page| page.index == 1).unwrap();
    assert_eq!(frame.scroll.1, page.place.top - GAP);
    assert_eq!(frame.current_page, 1);
}

#[test]
fn zooms_by_steps_and_keeps_the_point_under_the_anchor() {
    let mut viewer = viewer(3);
    viewer.scroll_to(0.0, 900.0);
    let anchor = (300.0, 200.0);
    let before = page_point(&viewer.frame(), anchor);
    viewer.zoom_in(Some(anchor));
    let frame = viewer.frame();
    assert_eq!(frame.zoom, 1.1);
    let after = page_point(&frame, anchor);
    assert_eq!(after.0, before.0);
    assert!((after.1 - before.1).abs() < 1e-9 && (after.2 - before.2).abs() < 1e-9);
    // Each request draws at the new zoom's resolution.
    assert!(frame.draw.iter().all(|request| request.dpi == 211));
    viewer.zoom_out(None);
    viewer.zoom_out(None);
    assert_eq!(viewer.zoom_factor(), 0.9);
}

/// Where the point `point` of a page, in points, stands in the viewport in `frame`.
fn in_viewport(frame: &Frame, point: (usize, f64, f64)) -> (f64, f64) {
    let (index, x, y) = point;
    let page = frame.pages.iter().find(|page| page.index == index).unwrap();
    let scale = frame.zoom * PIXELS_PER_POINT;
    (
        page.place.left + x * scale - frame.scroll.0,
        page.place.top + y * scale - frame.scroll.1,
    )
}

/// The zoom factors of a pinch from 100% to about 200% and back, in steps of the size that a
/// touchpad's events give.
fn pinch() -> Vec<f64> {
    let mut factor: f64 = 1.0;
    let mut factors = Vec::new();
    for step in 0..70 {
        let delta: f64 = if step < 35 { -2.0 } else { 2.0 };
        factor *= (-delta * 0.01).exp();
        factors.push(factor);
    }
    factors
}

#[test]
fn keeps_the_point_under_the_pointer_within_a_css_pixel_through_a_pinch() {
    let mut viewer = viewer(5);
    viewer.scroll_to(10.0, 2.0 * 1056.0);
    let pointer = (520.0, 330.0);
    let point = page_point(&viewer.frame(), pointer);
    for factor in pinch() {
        viewer.gesture_zoom(factor, Some(pointer));
        let (x, y) = in_viewport(&viewer.frame(), point);
        assert!(
            (x - pointer.0).abs() < 1.0 && (y - pointer.1).abs() < 1.0,
            "at {factor}: {x}, {y}"
        );
    }
    viewer.end_gesture();
    let (x, y) = in_viewport(&viewer.frame(), point);
    assert!((x - pointer.0).abs() < 1.0 && (y - pointer.1).abs() < 1.0);
}

#[test]
fn keeps_the_page_point_of_a_pinch_through_the_shells_rounding_of_each_scroll() {
    let mut viewer = viewer(5);
    viewer.scroll_to(10.0, 2.0 * 1056.0);
    let pointer = (520.0, 330.0);
    let point = page_point(&viewer.frame(), pointer);
    for factor in pinch() {
        viewer.gesture_zoom(factor, Some(pointer));
        let (left, top) = viewer.frame().scroll;
        viewer.scroll_to(left.floor(), top.floor());
    }
    let (x, y) = in_viewport(&viewer.frame(), point);
    assert!((x - pointer.0).abs() < 1.0 && (y - pointer.1).abs() < 1.0);
    // A scroll of the user's, or a move of the pointer, takes the point there instead.
    viewer.scroll_to(10.0, 2.0 * 1056.0);
    let point = page_point(&viewer.frame(), pointer);
    viewer.gesture_zoom(1.5, Some(pointer));
    let (x, y) = in_viewport(&viewer.frame(), point);
    assert!((x - pointer.0).abs() < 1e-9 && (y - pointer.1).abs() < 1e-9);
    let moved = (500.0, 300.0);
    let point = page_point(&viewer.frame(), moved);
    viewer.gesture_zoom(1.6, Some(moved));
    let (x, y) = in_viewport(&viewer.frame(), point);
    assert!((x - moved.0).abs() < 1e-9 && (y - moved.1).abs() < 1e-9);
}

#[test]
fn keeps_a_column_narrower_than_the_viewport_centered_and_the_pointer_at_its_height() {
    let mut viewer = Viewer::new(vec![LETTER; 5], Vec::new());
    viewer.resize(1600.0, 900.0, 1.0);
    viewer.scroll_to(0.0, 2.0 * 1056.0);
    let pointer = (1100.0, 400.0);
    let point = page_point(&viewer.frame(), pointer);
    for factor in pinch() {
        viewer.gesture_zoom(factor.min(1.5), Some(pointer));
        let frame = viewer.frame();
        let (_, y) = in_viewport(&frame, point);
        assert!((y - pointer.1).abs() < 1.0, "at {factor}: {y}");
        let page = frame.pages.first().unwrap().place;
        assert!((page.left - (1600.0 - page.width) / 2.0).abs() < 1e-9);
    }
}

#[test]
fn keeps_the_middle_of_the_view_for_the_zoom_steps() {
    let mut viewer = viewer(5);
    viewer.scroll_to(10.0, 2.0 * 1056.0);
    let middle = (400.0, 300.0);
    let point = page_point(&viewer.frame(), middle);
    for _ in 0..4 {
        viewer.zoom_in(None);
        let (x, y) = in_viewport(&viewer.frame(), point);
        assert!((x - middle.0).abs() < 1.0 && (y - middle.1).abs() < 1.0);
    }
    viewer.zoom_out(None);
    let (x, y) = in_viewport(&viewer.frame(), point);
    assert!((x - middle.0).abs() < 1.0 && (y - middle.1).abs() < 1.0);
}

#[test]
fn asks_for_no_drawing_during_a_zoom_gesture_and_for_each_near_page_once_after_it() {
    let mut viewer = viewer(3);
    let asked = viewer.frame().draw;
    assert_eq!(asked.len(), 2);
    viewer.drawn(0, 192);
    viewer.gesture_zoom(1.3, Some((100.0, 100.0)));
    let frame = viewer.frame();
    assert_eq!((frame.draw.len(), frame.drop.len()), (0, 0));
    // The drawing before the gesture stays, for the shell to stretch.
    assert_eq!(frame.pages.first().map(|page| page.drawn), Some(Some(192)));
    viewer.gesture_zoom(1.4, Some((100.0, 100.0)));
    assert_eq!(viewer.frame().draw, []);
    viewer.end_gesture();
    let frame = viewer.frame();
    // 1.4 times 96 dots an inch times a device pixel ratio of 2 is 268.8.
    let dpi = 269;
    let near: Vec<DrawRequest> = frame
        .pages
        .iter()
        .map(|page| DrawRequest {
            page: page.index,
            dpi,
        })
        .collect();
    assert_eq!(frame.draw, near);
    assert_eq!(viewer.frame().draw, []);
}

#[test]
fn fits_the_widest_page_to_the_viewport() {
    let mut viewer = viewer(2);
    viewer.set_zoom(Zoom::FitWidth, None);
    let factor = (800.0 - 2.0 * GAP) / 816.0;
    assert!((viewer.zoom_factor() - factor).abs() < 1e-12);
    let frame = viewer.frame();
    assert_eq!(frame.area.0, 800.0);
    assert!(
        frame
            .pages
            .iter()
            .all(|page| (page.place.left - GAP).abs() < 1e-9)
    );
}

/// The point of the viewport over the point `x`, `y` in points of page `page`, which must be
/// near the viewport.
fn over(viewer: &mut Viewer, page: usize, (x, y): (f64, f64)) -> (f64, f64) {
    let frame = viewer.frame();
    let shown = frame
        .pages
        .iter()
        .find(|shown| shown.index == page)
        .unwrap();
    let scale = frame.zoom * PIXELS_PER_POINT;
    (
        shown.place.left + x * scale - frame.scroll.0,
        shown.place.top + y * scale - frame.scroll.1,
    )
}

/// A viewer of `count` pages with the body paragraph `text` on each, in one line from 72
/// points at 100 points down, and "Head" in the header of page 0 at 40 points down.
fn with_text(count: usize, text: &str) -> Viewer {
    let mut viewer = viewer(count);
    let header = TextStory::Header { page: 0 };
    let end = text.len();
    for page in 0..count {
        let mut lines = vec![line(
            (TextStory::Body, page),
            &chars(text, 0, end),
            (72, 100),
            LineTextEnd::Paragraph,
        )];
        if page == 0 {
            lines.insert(
                0,
                line(
                    (header, 0),
                    &chars("Head", 0, 4),
                    (72, 40),
                    LineTextEnd::Paragraph,
                ),
            );
        }
        viewer.set_page_text(page, &lines);
    }
    viewer.set_story_text(
        TextStory::Body,
        (0..count).map(|_| paragraph(text)).collect(),
    );
    viewer.set_story_text(header, vec![paragraph("Head")]);
    viewer
}

#[test]
fn tells_the_near_pages_and_whether_a_point_lies_on_a_line() {
    let mut viewer = with_text(3, "Hello World");
    assert_eq!(viewer.near(), [0, 1]);
    // "Hello World" runs from 72 to 127 points, in the line box from 100 points down.
    let on = over(&mut viewer, 0, (100.0, 105.0));
    let right = over(&mut viewer, 0, (130.0, 105.0));
    let under = over(&mut viewer, 0, (100.0, 125.0));
    assert!(viewer.over_text(on));
    assert!(!viewer.over_text(right));
    assert!(!viewer.over_text(under));
}

#[test]
fn selects_text_from_a_press_to_a_drag_and_copies_it() {
    let mut viewer = with_text(1, "Hello World");
    assert!(viewer.has_page_text(0));
    // From just after the middle of "H" to just after the middle of "o", 5 points each.
    let press = over(&mut viewer, 0, (75.0, 105.0));
    viewer.pointer_down(press, Unit::Grapheme, false);
    let drag = over(&mut viewer, 0, (95.0, 105.0));
    viewer.pointer_move(drag.0, drag.1);
    viewer.pointer_up();
    assert_eq!(viewer.selected_text(), "ello");
    assert_eq!(viewer.frame().selection.len(), 1);
    // A move after the release changes nothing.
    viewer.pointer_move(0.0, 0.0);
    assert_eq!(viewer.selected_text(), "ello");
    // A press without a drag selects nothing.
    viewer.pointer_down(drag, Unit::Grapheme, false);
    assert_eq!(viewer.selected_text(), "");
    assert_eq!(viewer.frame().selection, []);
}

#[test]
fn selects_a_word_on_a_double_click_and_extends_by_words() {
    let mut viewer = with_text(1, "Hello big World");
    let press = over(&mut viewer, 0, (79.0, 105.0));
    viewer.pointer_down(press, Unit::Word, false);
    assert_eq!(viewer.selected_text(), "Hello ");
    // A drag into "big" takes the whole word and its space.
    let drag = over(&mut viewer, 0, (113.0, 105.0));
    viewer.pointer_move(drag.0, drag.1);
    assert_eq!(viewer.selected_text(), "Hello big ");
    viewer.pointer_up();
    // A triple click takes the paragraph.
    viewer.pointer_down(press, Unit::Paragraph, false);
    assert_eq!(viewer.selected_text(), "Hello big World");
}

#[test]
fn gives_the_carets_of_the_selections_ends() {
    let mut viewer = with_text(1, "Hello big World");
    assert_eq!(viewer.frame().selection_ends, [None, None]);
    // "big " runs from 102 to 122 points.
    let word = over(&mut viewer, 0, (110.0, 105.0));
    viewer.pointer_down(word, Unit::Word, false);
    viewer.pointer_up();
    let frame = viewer.frame();
    let page = frame.pages[0].place;
    let scale = frame.zoom * PIXELS_PER_POINT;
    let ends: Vec<(f64, f64, f64)> = frame
        .selection_ends
        .iter()
        .map(|end| end.map(|end| (end.left, end.top, end.width)).unwrap())
        .collect();
    let top = page.top + 100.0 * scale;
    assert_eq!(
        ends,
        [
            (page.left + 102.0 * scale, top, 0.0),
            (page.left + 122.0 * scale, top, 0.0)
        ]
    );
}

#[test]
fn extends_the_selection_with_shift_and_clears_it_off_the_text() {
    let mut viewer = with_text(2, "Hello World");
    let press = over(&mut viewer, 0, (75.0, 105.0));
    viewer.pointer_down(press, Unit::Grapheme, false);
    viewer.pointer_up();
    let shifted = over(&mut viewer, 0, (100.0, 105.0));
    viewer.pointer_down(shifted, Unit::Grapheme, true);
    viewer.pointer_up();
    assert_eq!(viewer.selected_text(), "ello ");
    let (anchor, focus) = viewer.selection().unwrap();
    assert_eq!((anchor.at.offset, focus.at.offset), (1, 6));
    viewer.clear_selection();
    assert_eq!(viewer.selection(), None);
    // A press on a page whose text the viewer lacks selects nothing.
    let mut bare = self::viewer(1);
    let anywhere = over(&mut bare, 0, (100.0, 100.0));
    bare.pointer_down(anywhere, Unit::Grapheme, false);
    assert_eq!(bare.selection(), None);
}

#[test]
fn keeps_a_drag_from_the_body_out_of_the_header() {
    let mut viewer = with_text(1, "Hello World");
    let press = over(&mut viewer, 0, (100.0, 105.0));
    viewer.pointer_down(press, Unit::Grapheme, false);
    let head = over(&mut viewer, 0, (73.0, 45.0));
    viewer.pointer_move(head.0, head.1);
    let (anchor, focus) = viewer.selection().unwrap();
    assert_eq!(
        (anchor.story, focus.story),
        (TextStory::Body, TextStory::Body)
    );
    // The press lies past the middle of the space, 97 to 102 points.
    assert_eq!(viewer.selected_text(), "Hello ");
    viewer.pointer_up();
    // Ctrl+A selects the story of the last press.
    viewer.select_all();
    assert_eq!(viewer.selected_text(), "Hello World");
}

#[test]
fn keeps_a_single_press_in_the_part_of_the_last_press_and_a_double_press_changes_it() {
    let mut viewer = with_text(1, "Hello World");
    let head = over(&mut viewer, 0, (73.0, 45.0));
    // A single press over the header stays in the body, on its nearest line.
    viewer.pointer_down(head, Unit::Grapheme, false);
    let (anchor, _) = viewer.selection().unwrap();
    assert_eq!(anchor.story, TextStory::Body);
    viewer.pointer_up();
    // A double press opens the header; Ctrl+A then selects it.
    viewer.pointer_down(head, Unit::Word, false);
    viewer.pointer_up();
    viewer.select_all();
    assert_eq!(viewer.selected_text(), "Head");
    // A single press over the body stays in the header, and a double press goes back.
    let body = over(&mut viewer, 0, (100.0, 105.0));
    viewer.pointer_down(body, Unit::Grapheme, false);
    let (anchor, _) = viewer.selection().unwrap();
    assert_eq!(anchor.story, TextStory::Header { page: 0 });
    viewer.pointer_up();
    viewer.pointer_down(body, Unit::Word, false);
    viewer.pointer_up();
    viewer.select_all();
    assert_eq!(viewer.selected_text(), "Hello World");
}

#[test]
fn puts_a_click_below_the_last_body_line_on_that_line_and_not_on_the_footer() {
    let mut viewer = with_text(1, "Hello World");
    let footer = TextStory::Footer { page: 0 };
    let lines = [
        line(
            (TextStory::Body, 0),
            &chars("Hello World", 0, 11),
            (72, 100),
            LineTextEnd::Paragraph,
        ),
        line(
            (footer, 0),
            &chars("Foot", 0, 4),
            (72, 740),
            LineTextEnd::Paragraph,
        ),
    ];
    viewer.set_page_text(0, &lines);
    viewer.set_story_text(footer, vec![paragraph("Foot")]);
    viewer.set_caret_mode(true);
    // Far below the body's line and just over the footer's: the body's line, at its end.
    let low = over(&mut viewer, 0, (200.0, 735.0));
    assert_eq!(
        viewer.text_place_at(0, (200.0, 735.0)).unwrap().story,
        TextStory::Body
    );
    viewer.pointer_down(low, Unit::Grapheme, false);
    let (anchor, focus) = viewer.selection().unwrap();
    assert_eq!((anchor, anchor.story), (focus, TextStory::Body));
    assert_eq!(anchor.at.offset, 11);
}

#[test]
fn scrolls_while_a_drag_stays_near_the_bottom_edge() {
    let mut viewer = with_text(3, "Hello World");
    let press = over(&mut viewer, 0, (75.0, 105.0));
    viewer.pointer_down(press, Unit::Grapheme, false);
    assert!(!viewer.drag_scroll(16.0));
    viewer.pointer_move(400.0, 590.0);
    let top = viewer.frame().scroll.1;
    assert!(viewer.drag_scroll(16.0));
    let moved = viewer.frame().scroll.1 - top;
    // 30 pixels into the 40-pixel edge: three quarters of the speed of the edge's depth.
    assert!((moved - 0.75 * 0.5 * 16.0).abs() < 1e-9, "{moved}");
    viewer.pointer_up();
    assert!(!viewer.drag_scroll(16.0));
}

/// A viewer of three pages with "find me here" on each, at page 1.
fn searchable() -> Viewer {
    let mut viewer = with_text(3, "find me here");
    viewer.go_to_page(1);
    viewer
}

/// Whether the first box of match `at` lies in the viewport of 600 pixels of `frame`.
fn in_view(frame: &Frame, at: usize) -> bool {
    let found = frame
        .matches
        .get(at)
        .and_then(|boxes| boxes.first())
        .unwrap();
    found.top >= frame.scroll.1 && found.bottom() <= frame.scroll.1 + 600.0
}

#[test]
fn finds_from_the_current_page_and_scrolls_each_match_into_view() {
    let mut viewer = searchable();
    assert_eq!(viewer.find("ME"), 3);
    let frame = viewer.frame();
    assert_eq!((frame.current_match, frame.matches.len()), (Some(1), 3));
    assert!(in_view(&frame, 1));
    viewer.find_next();
    viewer.find_next();
    let frame = viewer.frame();
    assert_eq!(frame.current_match, Some(0));
    assert!(in_view(&frame, 0));
}

#[test]
fn steps_back_around_the_matches_and_has_none_for_an_absent_text() {
    let mut viewer = searchable();
    viewer.find("me");
    viewer.find_previous();
    assert_eq!(viewer.frame().current_match, Some(0));
    viewer.find_previous();
    assert_eq!(viewer.frame().current_match, Some(2));
    assert_eq!(viewer.find("absent"), 0);
    viewer.find_next();
    assert_eq!(viewer.frame().current_match, None);
}
#[test]
fn keeps_the_outline_that_it_was_given() {
    let entry = OutlineEntry::new(0, "Title".to_owned(), 0, "p1".parse().unwrap());
    let viewer = Viewer::new(vec![LETTER], vec![entry.clone()]);
    assert_eq!(viewer.outline(), [entry]);
}

fn sample_highlights() -> Vec<crate::Highlight> {
    vec![
        crate::Highlight {
            id: Some("h0".to_owned()),
            page: 0,
            rects: vec![crate::Rect {
                left: 72.0,
                top: 72.0,
                width: 100.0,
                height: 14.0,
            }],
            kind: "note".to_owned(),
            color: Some("rgba(59,130,246,0.3)".to_owned()),
        },
        crate::Highlight {
            id: Some("h5".to_owned()),
            page: 5,
            rects: vec![crate::Rect {
                left: 72.0,
                top: 200.0,
                width: 120.0,
                height: 16.0,
            }],
            kind: "search".to_owned(),
            color: None,
        },
    ]
}

#[test]
fn shows_custom_highlights_lazily_on_near_pages() {
    let mut viewer = Viewer::new(vec![LETTER; 6], Vec::new());
    viewer.resize(1000.0, 600.0, 1.0);
    viewer.set_highlights(sample_highlights());
    let at_top = viewer.frame();
    assert_eq!(at_top.highlights.len(), 1);
    assert_eq!(at_top.highlights[0].id.as_deref(), Some("h0"));

    viewer.clear_highlights(Some("search"));
    assert_eq!(viewer.frame().highlights.len(), 1);
    viewer.clear_highlights(None);
    assert_eq!(viewer.frame().highlights, []);
}

#[test]
fn scrolls_to_page_rect_and_clears_highlights_by_kind() {
    let mut viewer = Viewer::new(vec![LETTER; 6], Vec::new());
    viewer.resize(1000.0, 600.0, 1.0);
    viewer.set_highlights(sample_highlights());

    viewer.scroll_to_rect(
        5,
        Some(crate::Rect {
            left: 72.0,
            top: 200.0,
            width: 120.0,
            height: 16.0,
        }),
        crate::ScrollBlock::Center,
    );
    let at_five = viewer.frame();
    assert_eq!(at_five.current_page, 5);
    assert_eq!(at_five.highlights.len(), 1);
    assert_eq!(at_five.highlights[0].id.as_deref(), Some("h5"));

    viewer.clear_highlights(Some("search"));
    assert_eq!(viewer.frame().highlights, []);
}

mod input;
