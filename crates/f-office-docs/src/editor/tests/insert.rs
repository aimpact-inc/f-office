//! The commands that insert blocks and change sections: a horizontal line, a table and its rows
//! and columns, a picture, hyperlinks and the page setup, each one step of the history, and a
//! saved file that the package check finds nothing in.

use f_office::transaction::{CellBorderSides, PageOrientation, PageSetup};
use f_office::{BorderLine, BorderStyle, DashStyle, Length, LineStyle};

use super::*;

/// What the package check finds in the saved file of `session`.
fn findings(session: &EditorSession) -> usize {
    let saved = session.to_docx_bytes().unwrap();
    f_office::package_check::check(
        &saved,
        f_office::Target::default(),
        &f_office::Limits::default(),
    )
    .unwrap()
    .len()
}

/// The page setup of the section of the caret.
fn page_setup(session: &EditorSession) -> PageSetup {
    session.source().page_setup(session.selection().focus)
}

/// A PNG file of `width` by `height` pixels, of a header and no image data, without a
/// resolution.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut png = Vec::with_capacity(57);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    png.extend_from_slice(&13_u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    png.extend_from_slice(b"IEND\x00\x00\x00\x00");
    png
}

#[test]
fn a_horizontal_line_is_a_paragraph_with_a_line_under_it_in_one_step() {
    let mut session = session_of("<w:p><w:r><w:t>beforeafter</w:t></w:r></w:p>");
    select(&mut session, 0, 6, 6);
    run(&mut session, EditorCommand::InsertHorizontalLine);
    assert_eq!(text(&session), "before\n\nafter");
    let caret = session.selection().focus;
    assert_eq!(
        (caret.paragraph, caret.offset),
        (paragraph(&session, 2), 0),
        "the caret goes to the text after the line"
    );
    let xml = main_xml(&session);
    assert!(
        xml.contains(
            r#"<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr>"#
        ),
        "{xml}"
    );
    assert_eq!(findings(&session), 0);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "beforeafter");
    assert!(!main_xml(&session).contains("<w:pBdr"));
}

#[test]
fn a_horizontal_line_at_the_start_of_a_paragraph_goes_before_it() {
    let mut session = session_of(
        r#"<w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Text</w:t></w:r></w:p>"#,
    );
    select(&mut session, 0, 0, 0);
    run(&mut session, EditorCommand::InsertHorizontalLine);
    assert_eq!(text(&session), "\nText");
    select(&mut session, 0, 0, 0);
    assert_eq!(
        session.selection_format().style,
        Some(f_office::transaction::BuiltInStyle::Normal),
        "the line's paragraph has no style"
    );
    select(&mut session, 1, 0, 0);
    assert_eq!(
        session.selection_format().style_id.as_deref(),
        Some("Title")
    );
}

#[test]
fn a_table_goes_in_with_the_caret_in_its_first_cell_and_the_table_grid_style() {
    let mut session = session_of("<w:p><w:r><w:t>Before</w:t></w:r></w:p>");
    select(&mut session, 0, 6, 6);
    run(
        &mut session,
        EditorCommand::InsertTable { rows: 2, cols: 3 },
    );
    let source = session.source();
    let cell = source.cell_of(session.selection().focus.paragraph).unwrap();
    assert_eq!(source.cell_index(cell), Some((0, 0)));
    type_text(&mut session, "A1");
    let xml = main_xml(&session);
    assert_eq!(xml.matches("<w:tc>").count(), 6, "{xml}");
    assert!(xml.contains(r#"<w:tblStyle w:val="TableGrid"/>"#), "{xml}");
    assert_eq!(
        part_xml(&session, "word/styles.xml"),
        None,
        "the blank document has the style already"
    );
    assert_eq!(findings(&session), 0);
    run(&mut session, EditorCommand::Undo);
    run(&mut session, EditorCommand::Undo);
    assert!(!main_xml(&session).contains("<w:tbl>"));
    run(&mut session, EditorCommand::Redo);
    assert!(main_xml(&session).contains("<w:tbl>"));
}

#[test]
fn a_table_takes_its_style_into_a_document_that_lacks_it() {
    let styles = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
        r#"</w:styles>"#,
    );
    let docx = package("<w:p/>", &[(Verb::Replace, "word/styles.xml", styles)]);
    let mut session = EditorSession::from_docx_bytes(&docx).unwrap();
    run(
        &mut session,
        EditorCommand::InsertTable { rows: 1, cols: 1 },
    );
    let styles = part_xml(&session, "word/styles.xml").unwrap();
    for id in ["TableNormal", "TableGrid"] {
        assert!(
            styles.contains(&format!(r#"w:styleId="{id}""#)),
            "{id} in {styles}"
        );
    }
    run(&mut session, EditorCommand::Undo);
    assert_eq!(part_xml(&session, "word/styles.xml"), None);
}

#[test]
fn a_table_of_a_size_beyond_the_grid_or_in_a_cell_is_refused() {
    let mut session = EditorSession::blank().unwrap();
    for (rows, cols) in [(0, 2), (2, 21)] {
        assert!(matches!(
            session.dispatch(EditorCommand::InsertTable { rows, cols }),
            Err(EditRefusal::InvalidArgument(_))
        ));
    }
    run(
        &mut session,
        EditorCommand::InsertTable { rows: 1, cols: 1 },
    );
    assert!(matches!(
        session.dispatch(EditorCommand::InsertTable { rows: 1, cols: 1 }),
        Err(EditRefusal::InvalidArgument(_))
    ));
    assert_eq!(main_xml(&session).matches("<w:tbl>").count(), 1);
}

#[test]
fn tab_moves_between_cells_and_adds_a_row_after_the_last_cell() {
    let mut session = EditorSession::blank().unwrap();
    run(
        &mut session,
        EditorCommand::InsertTable { rows: 1, cols: 2 },
    );
    type_text(&mut session, "a");
    assert_eq!(
        run(&mut session, EditorCommand::InsertTab),
        CommandOutcome::SelectionChanged
    );
    type_text(&mut session, "b");
    run(&mut session, EditorCommand::InsertTab);
    let source = session.source();
    let cell = source.cell_of(session.selection().focus.paragraph).unwrap();
    assert_eq!(source.cell_index(cell), Some((1, 0)), "a new row");
    run(&mut session, EditorCommand::OutdentTab);
    let source = session.source();
    assert_eq!(
        source.plain_text(Some(session.selection_range())),
        "b",
        "Shift+Tab selects the previous cell's text"
    );
    run(&mut session, EditorCommand::InsertTabCharacter);
    assert!(text(&session).contains('\t'));
}

#[test]
fn table_commands_change_as_many_rows_and_columns_as_the_selection_spans() {
    let mut session = EditorSession::blank().unwrap();
    run(
        &mut session,
        EditorCommand::InsertTable { rows: 2, cols: 2 },
    );
    let first = place(&session, 0, 0);
    let last = place(&session, 3, 0);
    run(
        &mut session,
        EditorCommand::SetSelection(Selection::new(first, last)),
    );
    run(
        &mut session,
        EditorCommand::EditTable(TableEdit::InsertRowBelow),
    );
    assert_eq!(main_xml(&session).matches("<w:tr>").count(), 4);
    run(&mut session, EditorCommand::Undo);
    let spanned = Selection::new(place(&session, 0, 0), place(&session, 3, 0));
    run(&mut session, EditorCommand::SetSelection(spanned));
    run(
        &mut session,
        EditorCommand::EditTable(TableEdit::InsertColumnRight),
    );
    assert_eq!(main_xml(&session).matches("<w:tc>").count(), 8);
    run(&mut session, EditorCommand::Undo);
    select(&mut session, 0, 0, 0);
    run(&mut session, EditorCommand::EditTable(TableEdit::DeleteRow));
    assert_eq!(main_xml(&session).matches("<w:tr>").count(), 1);
    run(
        &mut session,
        EditorCommand::EditTable(TableEdit::DeleteTable),
    );
    assert!(!main_xml(&session).contains("<w:tbl>"));
    assert_eq!(findings(&session), 0);
}

/// The width in twips of the first column of the grid of the first table of `xml`.
fn first_column(xml: &str) -> i32 {
    let after = xml.split(r#"<w:gridCol w:w=""#).nth(1).unwrap();
    after[..after.find('"').unwrap()].parse().unwrap()
}

/// A session of a blank document with a table of two rows and two columns.
fn table_session() -> EditorSession {
    let mut session = EditorSession::blank().unwrap();
    run(
        &mut session,
        EditorCommand::InsertTable { rows: 2, cols: 2 },
    );
    session
}

#[test]
fn a_table_s_column_and_row_resize_in_one_step_each_and_keep_the_selection() {
    let mut session = table_session();
    let before = main_xml(&session);
    let caret = session.selection();
    let first = place(&session, 0, 0);
    run(
        &mut session,
        EditorCommand::ResizeTableColumn {
            at: first,
            change_twips: 720,
        },
    );
    assert_eq!(session.selection(), caret, "a resize keeps the selection");
    let resized = main_xml(&session);
    assert_eq!(first_column(&resized), first_column(&before) + 720);
    run(
        &mut session,
        EditorCommand::ResizeTableRow {
            at: first,
            height_twips: 1_080,
        },
    );
    assert!(main_xml(&session).contains(r#"<w:trHeight w:val="1080"/>"#));
    assert_eq!(findings(&session), 0);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(main_xml(&session), resized, "each command is one undo step");
    run(&mut session, EditorCommand::Undo);
    assert_eq!(main_xml(&session), before);
}

/// The cell size of Word's boxes and Table Properties: a row 900 twips high and a cell an inch
/// and a half wide.
const CELL_SIZE: EditorCommand = EditorCommand::SetCellSize {
    height_twips: Some(900),
    width_twips: Some(2_160),
};

/// A session of [`table_session`] with the caret in its first cell.
fn first_cell_session() -> EditorSession {
    let mut session = table_session();
    let first = place(&session, 0, 0);
    run(
        &mut session,
        EditorCommand::SetSelection(Selection::new(first, first)),
    );
    session
}

#[test]
fn a_cell_size_sets_the_caret_s_row_and_column_in_one_step() {
    let mut session = first_cell_session();
    let before = main_xml(&session);
    let caret = session.selection();
    run(&mut session, CELL_SIZE);
    assert_eq!(
        session.selection(),
        caret,
        "a cell size keeps the selection"
    );
    let sized = main_xml(&session);
    assert_eq!(
        (
            first_column(&sized),
            sized.contains(r#"<w:trHeight w:val="900"/>"#)
        ),
        (2_160, true)
    );
    assert_eq!(findings(&session), 0);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(main_xml(&session), before, "one undo step");
}

#[test]
fn a_cell_size_opens_again_and_is_refused_outside_a_table() {
    let mut session = first_cell_session();
    run(&mut session, CELL_SIZE);
    let reopened = EditorSession::from_docx_bytes(&session.to_docx_bytes().unwrap()).unwrap();
    assert_eq!(first_column(&main_xml(&reopened)), 2_160);
    let mut outside = EditorSession::blank().unwrap();
    assert_eq!(
        outside.dispatch(CELL_SIZE),
        Err(EditRefusal::InvalidPosition)
    );
}

#[test]
fn the_borders_of_the_selected_cells_change_in_one_step_and_reopen() {
    let mut session = table_session();
    let before = main_xml(&session);
    let spanned = Selection::new(place(&session, 0, 0), place(&session, 3, 0));
    run(&mut session, EditorCommand::SetSelection(spanned));
    let line = BorderLine::new(
        BorderStyle::Dashes(DashStyle::Dotted),
        Length::from_eighth_points(18).unwrap(),
        Length::ZERO,
        Some([0x00, 0x80, 0x00]),
    );
    run(
        &mut session,
        EditorCommand::SetCellBorders {
            sides: CellBorderSides::All,
            line: Some(line),
        },
    );
    assert_eq!(
        session.selection(),
        spanned,
        "a change of borders keeps the selection"
    );
    let dotted = r#"w:val="dotted" w:sz="18" w:space="0" w:color="008000""#;
    let count = |session: &EditorSession| main_xml(session).matches(dotted).count();
    assert_eq!(count(&session), 16, "four sides of four cells");
    assert_eq!(findings(&session), 0);
    let reopened = EditorSession::from_docx_bytes(&session.to_docx_bytes().unwrap()).unwrap();
    assert_eq!(count(&reopened), 16);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(main_xml(&session), before);
}

#[test]
fn the_pen_updates_without_edit_outside_table_and_applies_immediately_inside_table() {
    let mut session = table_session();
    let pen = session.view_state().border_pen;
    assert_eq!(
        pen.line(),
        Some(BorderLine::new(
            BorderStyle::Lines(LineStyle::Single),
            Length::from_eighth_points(4).unwrap(),
            Length::ZERO,
            None,
        )),
        "a single line, half a point wide, of the automatic color"
    );
    // Outside the table, setting pen style/width/color updates view state without editing.
    let outside = session.source().paragraphs().len() - 1;
    let outside_pos = place(&session, outside, 0);
    run(
        &mut session,
        EditorCommand::SetSelection(Selection::caret(outside_pos)),
    );
    let revision = session.revision();
    for command in [
        EditorCommand::SetBorderPenStyle(Some(BorderStyle::Dashes(DashStyle::Dashed))),
        EditorCommand::SetBorderPenWidth(12),
        EditorCommand::SetBorderPenColor(Some([0xC0, 0x00, 0x00])),
    ] {
        assert_eq!(run(&mut session, command), CommandOutcome::ViewUpdated);
    }
    assert_eq!(session.revision(), revision, "no edit outside a table");
    let pen = session.view_state().border_pen;
    assert_eq!(
        (pen.style, pen.width_eighth_points, pen.color),
        (
            Some(BorderStyle::Dashes(DashStyle::Dashed)),
            12,
            Some([0xC0, 0x00, 0x00])
        )
    );
    // Inside the table, changing border style/width/color immediately applies to the cell(s).
    let inside_pos = place(&session, 0, 0);
    run(
        &mut session,
        EditorCommand::SetSelection(Selection::caret(inside_pos)),
    );
    assert!(matches!(
        run(
            &mut session,
            EditorCommand::SetBorderPenColor(Some([0x00, 0x80, 0x00])),
        ),
        CommandOutcome::DocumentChanged { .. }
    ));
    assert!(main_xml(&session).contains(r#"w:color="008000""#));
    run(&mut session, EditorCommand::Undo);
    assert!(!main_xml(&session).contains(r#"w:color="008000""#));
}

#[test]
fn the_pen_takes_no_weight_outside_word_s_line_weights() {
    let mut session = table_session();
    let pen = session.view_state().border_pen;
    for width in [0, 1, 97, u8::MAX] {
        assert_eq!(
            run(&mut session, EditorCommand::SetBorderPenWidth(width)),
            CommandOutcome::NoOp,
            "{width} eighths of a point"
        );
    }
    assert_eq!(session.view_state().border_pen, pen);
}

#[test]
fn the_pen_draws_the_chosen_sides_of_the_selected_cells_in_one_step() {
    let mut session = table_session();
    // Configure the pen outside the table so ApplyBorderPen(Inside) is tested in isolation.
    let outside = session.source().paragraphs().len() - 1;
    let outside_pos = place(&session, outside, 0);
    run(
        &mut session,
        EditorCommand::SetSelection(Selection::caret(outside_pos)),
    );
    run(
        &mut session,
        EditorCommand::SetBorderPenStyle(Some(BorderStyle::Dashes(DashStyle::Dashed))),
    );
    run(&mut session, EditorCommand::SetBorderPenWidth(12));
    run(
        &mut session,
        EditorCommand::SetBorderPenColor(Some([0xC0, 0x00, 0x00])),
    );
    let before = main_xml(&session);
    let spanned = Selection::new(place(&session, 0, 0), place(&session, 3, 0));
    run(&mut session, EditorCommand::SetSelection(spanned));
    run(
        &mut session,
        EditorCommand::ApplyBorderPen(CellBorderSides::Inside),
    );
    assert_eq!(session.selection(), spanned);
    let dashed = r#"w:val="dashed" w:sz="12" w:space="0" w:color="C00000""#;
    let count = |session: &EditorSession| main_xml(session).matches(dashed).count();
    assert_eq!(
        count(&session),
        8,
        "both sides of each line between two cells"
    );
    assert_eq!(findings(&session), 0);
    let reopened = EditorSession::from_docx_bytes(&session.to_docx_bytes().unwrap()).unwrap();
    assert_eq!(count(&reopened), 8);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(main_xml(&session), before, "one undo step");
    // Picking None style inside a table immediately clears All borders in one step.
    run(&mut session, EditorCommand::SetBorderPenStyle(None));
    let removed = main_xml(&session);
    assert_eq!(
        removed.matches(r#"w:val="nil""#).count(),
        16,
        "a pen of no line immediately takes the borders away"
    );
}

#[test]
fn bare_domain_links_prepend_https_while_preserving_explicit_schemes_and_bookmarks() {
    let mut session = session_of("<w:p><w:r><w:t>one two three four</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 3);
    run(
        &mut session,
        EditorCommand::InsertOrEditLink {
            url: "example.com/docs".to_owned(),
            text: None,
            tooltip: None,
        },
    );
    assert_eq!(
        session.selection_format().active_link_url.as_deref(),
        Some("https://example.com/docs")
    );
    select(&mut session, 0, 4, 7);
    run(
        &mut session,
        EditorCommand::InsertOrEditLink {
            url: "http://plain.example".to_owned(),
            text: None,
            tooltip: None,
        },
    );
    assert_eq!(
        session.selection_format().active_link_url.as_deref(),
        Some("http://plain.example")
    );
    select(&mut session, 0, 8, 13);
    run(
        &mut session,
        EditorCommand::InsertOrEditLink {
            url: "mailto:hi@example.com".to_owned(),
            text: None,
            tooltip: None,
        },
    );
    assert_eq!(
        session.selection_format().active_link_url.as_deref(),
        Some("mailto:hi@example.com")
    );
    select(&mut session, 0, 14, 18);
    run(
        &mut session,
        EditorCommand::InsertOrEditLink {
            url: "#intro".to_owned(),
            text: None,
            tooltip: None,
        },
    );
    assert_eq!(
        session.selection_format().active_link_url.as_deref(),
        Some("#intro")
    );
}

#[test]
fn table_commands_outside_a_table_are_refused() {
    let mut session = EditorSession::blank().unwrap();
    assert_eq!(
        session.dispatch(EditorCommand::EditTable(TableEdit::DeleteRow)),
        Err(EditRefusal::InvalidPosition)
    );
    let outside = session.selection().focus;
    assert_eq!(
        session.dispatch(EditorCommand::ResizeTableColumn {
            at: outside,
            change_twips: 100,
        }),
        Err(EditRefusal::InvalidPosition)
    );
    assert_eq!(
        session.dispatch(EditorCommand::SetCellBorders {
            sides: CellBorderSides::Outside,
            line: None,
        }),
        Err(EditRefusal::InvalidPosition)
    );
    assert_eq!(
        session.dispatch(EditorCommand::ApplyBorderPen(CellBorderSides::All)),
        Err(EditRefusal::InvalidPosition)
    );
}

#[test]
fn a_picture_takes_the_place_of_the_selection_in_one_step() {
    let mut session =
        session_of(r#"<w:p><w:r><w:t xml:space="preserve">hello world</w:t></w:r></w:p>"#);
    select(&mut session, 0, 6, 11);
    session
        .insert_image(png(80, 60), Some("C:\\images\\diagram.png".to_owned()))
        .unwrap();
    // The picture stands in its text line as one object replacement character.
    assert_eq!(text(&session), "hello \u{FFFC}");
    let xml = main_xml(&session);
    // 80 by 60 pixels at 96 pixels per inch.
    assert!(xml.contains(r#"cx="762000" cy="571500""#), "{xml}");
    assert!(xml.contains(r#"descr="diagram.png""#), "{xml}");
    assert_eq!(findings(&session), 0);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "hello world");
    assert!(!main_xml(&session).contains("<w:drawing>"));
}

#[test]
fn a_file_that_is_no_image_is_refused() {
    let mut session = session_of("<w:p><w:r><w:t>hello</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 5);
    let refused = session
        .insert_image(b"not an image".to_vec(), Some("bad.txt".to_owned()))
        .unwrap_err();
    assert!(matches!(refused, EditRefusal::InvalidArgument(_)));
    assert_eq!(
        (text(&session).as_str(), session.can_undo()),
        ("hello", false)
    );
}

#[test]
fn a_picture_wider_than_the_column_is_made_as_wide_as_the_column() {
    let mut session = EditorSession::blank().unwrap();
    // A US Letter page with margins of 1 inch: 6.5 inches of text at 96 pixels per inch is 624
    // pixels, and the picture goes to half its size.
    let mut letter = session.source().page_setup(session.selection().focus);
    (letter.width_twips, letter.height_twips) = (12_240, 15_840);
    (letter.margin_left_twips, letter.margin_right_twips) = (1_440, 1_440);
    run(&mut session, EditorCommand::SetPageSetup(letter));
    session.insert_image(png(1_248, 200), None).unwrap();
    let xml = main_xml(&session);
    assert!(xml.contains(r#"cx="5943600" cy="952500""#), "{xml}");
    assert!(xml.contains(r#"descr="Picture""#), "{xml}");
}

#[test]
fn a_picture_taller_than_the_text_of_the_page_keeps_its_size() {
    let mut session = EditorSession::blank().unwrap();
    let mut letter = session.source().page_setup(session.selection().focus);
    (letter.width_twips, letter.height_twips) = (12_240, 15_840);
    (letter.margin_left_twips, letter.margin_right_twips) = (1_440, 1_440);
    run(&mut session, EditorCommand::SetPageSetup(letter));
    // 100 by 2,000 pixels at 96 pixels per inch: narrower than the column, and taller than the
    // nine inches of text of the page.
    session.insert_image(png(100, 2_000), None).unwrap();
    let xml = main_xml(&session);
    assert!(xml.contains(r#"cx="952500" cy="19050000""#), "{xml}");
}

#[test]
fn a_link_at_a_caret_outside_words_inserts_its_address() {
    let mut session = session_of(r#"<w:p><w:r><w:t xml:space="preserve">See </w:t></w:r></w:p>"#);
    select(&mut session, 0, 4, 4);
    run(
        &mut session,
        EditorCommand::InsertOrEditLink {
            url: "https://example.com".to_owned(),
            text: None,
            tooltip: None,
        },
    );
    assert_eq!(text(&session), "See https://example.com");
    assert_eq!(
        session.selection_format().active_link_url.as_deref(),
        Some("https://example.com")
    );
    let xml = main_xml(&session);
    assert!(xml.contains(r#"<w:rStyle w:val="Hyperlink"/>"#), "{xml}");
    let styles = part_xml(&session, "word/styles.xml").unwrap();
    assert!(styles.contains(r#"w:styleId="Hyperlink""#), "{styles}");
    assert_eq!(findings(&session), 0);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "See ");
}

#[test]
fn a_link_shows_the_tip_that_the_popover_gives_and_keeps_it_for_a_new_address() {
    let mut session =
        session_of(r#"<w:p><w:r><w:t xml:space="preserve">see the plan</w:t></w:r></w:p>"#);
    select(&mut session, 0, 10, 10);
    let link = |url: &str, tooltip: Option<&str>| EditorCommand::ApplyLink {
        url: url.to_owned(),
        text: None,
        tooltip: tooltip.map(str::to_owned),
    };
    run(
        &mut session,
        link("https://example.com/plan", Some("The plan")),
    );
    select(&mut session, 0, 10, 10);
    assert_eq!(
        session.selection_format().link_tooltip.as_deref(),
        Some("The plan")
    );
    let tip = session.selection_format().link_tooltip;
    run(
        &mut session,
        link("https://example.com/goal", tip.as_deref()),
    );
    select(&mut session, 0, 10, 10);
    let format = session.selection_format();
    assert_eq!(
        (
            format.active_link_url.as_deref(),
            format.link_tooltip.as_deref()
        ),
        (Some("https://example.com/goal"), Some("The plan"))
    );
    run(&mut session, link("https://example.com/goal", Some("")));
    select(&mut session, 0, 10, 10);
    assert_eq!(session.selection_format().link_tooltip, None);
}

#[test]
fn a_link_at_a_caret_in_a_word_links_the_word_and_its_text_can_change() {
    let mut session =
        session_of(r#"<w:p><w:r><w:t xml:space="preserve">visit site now</w:t></w:r></w:p>"#);
    select(&mut session, 0, 8, 8);
    assert_eq!(session.link_text(), "site");
    run(
        &mut session,
        EditorCommand::ApplyLink {
            url: "#Intro".to_owned(),
            text: Some("page".to_owned()),
            tooltip: None,
        },
    );
    assert_eq!(text(&session), "visit page now");
    assert!(main_xml(&session).contains(r#"w:anchor="Intro""#));
    select(&mut session, 0, 7, 7);
    run(&mut session, EditorCommand::RemoveLink);
    assert_eq!(session.selection_format().active_link_url, None);
    assert!(!main_xml(&session).contains("w:hyperlink"));
    assert_eq!(text(&session), "visit page now");
}

#[test]
fn copy_link_gives_the_address_of_the_link_at_the_caret() {
    let mut session = session_of("<w:p><w:r><w:t>site</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 4);
    run(
        &mut session,
        EditorCommand::ApplyLink {
            url: "https://example.com".to_owned(),
            text: None,
            tooltip: None,
        },
    );
    select(&mut session, 0, 2, 2);
    match run(&mut session, EditorCommand::CopyLink) {
        CommandOutcome::Clipboard { payload, mutated } => {
            assert_eq!(
                (payload.plain_text.as_str(), mutated),
                ("https://example.com", false)
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_link_without_an_address_is_refused() {
    let mut session = EditorSession::blank().unwrap();
    assert!(matches!(
        session.dispatch(EditorCommand::ApplyLink {
            url: "  ".to_owned(),
            text: None,
            tooltip: None,
        }),
        Err(EditRefusal::InvalidArgument(_))
    ));
    assert!(!session.can_undo());
}

#[test]
fn the_page_setup_changes_the_section_in_one_step() {
    let mut session = EditorSession::blank().unwrap();
    let mut setup = page_setup(&session);
    setup.width_twips = 15_840;
    setup.height_twips = 12_240;
    setup.orientation = PageOrientation::Landscape;
    setup.margin_left_twips = 720;
    run(&mut session, EditorCommand::SetPageSetup(setup));
    assert_eq!(page_setup(&session), setup);
    assert_eq!(findings(&session), 0);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(page_setup(&session).orientation, PageOrientation::Portrait);
    setup.margin_left_twips = 15_000;
    assert!(matches!(
        session.dispatch(EditorCommand::SetPageSetup(setup)),
        Err(EditRefusal::InvalidArgument(_))
    ));
}

#[test]
fn margins_from_the_ruler_keep_the_gutter_and_a_top_margin_below_zero() {
    let mut session = session_of("<w:p/>");
    let mut setup = page_setup(&session);
    setup.gutter_twips = 360;
    setup.margin_top_twips = -1_440;
    run(&mut session, EditorCommand::SetPageSetup(setup));
    run(
        &mut session,
        EditorCommand::SetMargins {
            top_twips: None,
            bottom_twips: None,
            left_twips: Some(1_080),
            right_twips: None,
        },
    );
    let after = page_setup(&session);
    assert_eq!(
        (
            after.margin_left_twips,
            after.gutter_twips,
            after.margin_top_twips
        ),
        (1_080, 360, -1_440)
    );
}

#[test]
fn columns_are_one_step_and_refused_beyond_word_s_count() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "Col one");
    run(&mut session, EditorCommand::InsertColumnBreak);
    type_text(&mut session, "Col two");
    run(&mut session, EditorCommand::SetColumns(2));
    let setup = page_setup(&session);
    assert_eq!((setup.columns, setup.column_space_twips), (2, 720));
    assert_eq!(findings(&session), 0);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(page_setup(&session).columns, 1);
    run(&mut session, EditorCommand::Redo);
    assert_eq!(page_setup(&session).columns, 2);
    assert!(matches!(
        session.dispatch(EditorCommand::SetColumns(46)),
        Err(EditRefusal::InvalidArgument(_))
    ));
}
