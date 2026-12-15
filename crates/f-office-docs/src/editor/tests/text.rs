//! Typing, deleting, Enter, Tab and the composition of an input method: typed text joins one
//! step of the history, a composition ends as one step or leaves none, and the keys at the start
//! of a paragraph do what Word does there.

use f_office::transaction::{FirstLine, ListKind};

use super::*;

#[test]
fn typed_text_is_one_step_of_the_history() {
    let mut session = EditorSession::blank().unwrap();
    for character in ["h", "e", "l", "l", "o"] {
        type_text(&mut session, character);
    }
    assert_eq!(text(&session), "hello");
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "");
    assert!(!session.can_undo());
    assert!(session.can_redo());
    run(&mut session, EditorCommand::Redo);
    assert_eq!(text(&session), "hello");
    assert_eq!(
        session.selection().focus.offset,
        5,
        "the redo puts the caret after the text"
    );
}

#[test]
fn a_move_of_the_caret_starts_a_new_step() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "ab");
    select(&mut session, 0, 1, 1);
    type_text(&mut session, "X");
    assert_eq!(text(&session), "aXb");
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "ab");
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "");
}

#[test]
fn nothing_to_undo_is_refused_without_a_notice() {
    let mut session = EditorSession::blank().unwrap();
    assert_eq!(
        session.dispatch(EditorCommand::Undo),
        Err(EditRefusal::NothingToUndo)
    );
    assert_eq!(session.last_refusal(), None);
}

#[test]
fn a_cancelled_composition_leaves_no_change_and_no_redo() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "Hi ");
    run(
        &mut session,
        EditorCommand::ImePreedit {
            text: "にほん".to_owned(),
            cursor_utf8: Some(9),
        },
    );
    assert!(session.ime_composition().is_some());
    assert_eq!(text(&session), "Hi にほん");
    run(&mut session, EditorCommand::ImeCancel);
    assert!(session.ime_composition().is_none());
    assert_eq!(text(&session), "Hi ");
    assert!(!session.can_redo());
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "");
}

#[test]
fn a_composition_ends_as_one_step_of_the_history() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "Hi ");
    for preedit in ["に", "にほ", "日本語"] {
        run(
            &mut session,
            EditorCommand::ImePreedit {
                text: preedit.to_owned(),
                cursor_utf8: None,
            },
        );
    }
    run(&mut session, EditorCommand::ImeCommit("日本語".to_owned()));
    assert!(session.ime_composition().is_none());
    assert_eq!(text(&session), "Hi 日本語");
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "Hi ");
}

/// Runs the input method's composition of `text`, with its cursor at the end.
fn preedit(session: &mut EditorSession, text: &str) {
    run(
        session,
        EditorCommand::ImePreedit {
            text: text.to_owned(),
            cursor_utf8: None,
        },
    );
}

#[test]
fn a_composition_is_no_version_and_a_save_writes_the_committed_text() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "Hi ");
    let saved = session.to_docx_bytes().unwrap();
    let (version, entries) = (
        session.source().version(),
        session.source().history_entry_count(),
    );
    for composed in ["に", "にほ", "にほん"] {
        preedit(&mut session, composed);
        assert_eq!(text(&session), format!("Hi {composed}"));
        assert_eq!(session.selection().focus.offset, 3 + composed.len());
    }
    assert_eq!(
        (
            session.source().version(),
            session.source().history_entry_count()
        ),
        (version, entries),
        "a composition makes no version and no step of the history"
    );
    assert_eq!(session.to_docx_bytes().unwrap(), saved);
    run(&mut session, EditorCommand::ImeCommit("日本".to_owned()));
    assert_ne!(session.source().version(), version);
    let reopened = EditorSession::from_docx_bytes(&session.to_docx_bytes().unwrap()).unwrap();
    assert_eq!(text(&reopened), "Hi 日本");
}

#[test]
fn a_cancelled_composition_gives_the_selection_back() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "Hi there");
    select(&mut session, 0, 3, 8);
    preedit(&mut session, "か");
    assert_eq!(text(&session), "Hi か");
    run(&mut session, EditorCommand::ImeCancel);
    assert_eq!(text(&session), "Hi there");
    assert_eq!(
        (
            session.selection().anchor.offset,
            session.selection().focus.offset
        ),
        (3, 8)
    );
}

#[test]
fn a_command_of_the_view_keeps_the_composition_and_a_click_commits_it() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "Hi ");
    preedit(&mut session, "にほん");
    run(
        &mut session,
        EditorCommand::SetZoom(ZoomLevel::Percent(150)),
    );
    assert!(
        session.ime_composition().is_some(),
        "a zoom keeps the composition"
    );
    select(&mut session, 0, 1, 1);
    assert_eq!(
        (
            session.ime_composition(),
            text(&session),
            session.selection().focus.offset
        ),
        (None, "Hi にほん".to_owned(), 1),
        "the click commits the composition and puts the caret where it clicked"
    );
}

#[test]
fn a_command_commits_the_composition_as_a_step_of_its_own() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "Hi");
    preedit(&mut session, "か");
    type_text(&mut session, "!");
    assert_eq!(text(&session), "Hiか!");
    for left in ["Hiか", "Hi"] {
        run(&mut session, EditorCommand::Undo);
        assert_eq!(text(&session), left, "each commit is a step of its own");
    }
}

#[test]
fn backspace_and_delete_take_one_character_and_join_paragraphs_at_their_ends() {
    let mut session = session_of(concat!(
        "<w:p><w:r><w:t>one</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>twö</w:t></w:r></w:p>",
    ));
    select(&mut session, 1, 4, 4);
    run(&mut session, EditorCommand::DeleteForward);
    assert_eq!(text(&session), "one\ntwö", "delete at the body's end");
    select(&mut session, 1, 4, 4);
    run(&mut session, EditorCommand::DeleteBackward);
    assert_eq!(text(&session), "one\ntw");
    select(&mut session, 1, 0, 0);
    run(&mut session, EditorCommand::DeleteBackward);
    assert_eq!(text(&session), "onetw");
    assert_eq!(session.selection().focus.offset, 3);
    select(&mut session, 0, 3, 3);
    run(&mut session, EditorCommand::SplitParagraph);
    select(&mut session, 0, 3, 3);
    run(&mut session, EditorCommand::DeleteForward);
    assert_eq!(text(&session), "onetw");
}

#[test]
fn a_word_goes_with_ctrl_backspace_and_ctrl_delete() {
    let mut session = session_of("<w:p><w:r><w:t>alpha beta gamma</w:t></w:r></w:p>");
    select(&mut session, 0, 10, 10);
    run(&mut session, EditorCommand::DeleteWordBackward);
    assert_eq!(text(&session), "alpha  gamma");
    run(&mut session, EditorCommand::DeleteWordForward);
    assert_eq!(text(&session), "alpha gamma");
}

#[test]
fn backspace_in_a_list_leaves_the_list_then_the_indent_then_joins() {
    let mut session = session_of(concat!(
        "<w:p><w:r><w:t>Intro</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Item</w:t></w:r></w:p>",
    ));
    select(&mut session, 1, 0, 0);
    run(&mut session, EditorCommand::ToggleBulletedList);
    assert_eq!(
        session.selection_format().list_kind,
        Some(ListKind::Bulleted)
    );
    run(&mut session, EditorCommand::DeleteBackward);
    let format = session.selection_format();
    assert_eq!(format.list_kind, None, "the list goes first");
    assert_eq!(
        format.indent_start_twips,
        Some(720),
        "the text keeps its place"
    );
    run(&mut session, EditorCommand::DeleteBackward);
    assert_eq!(
        session.selection_format().indent_start_twips.unwrap_or(0),
        0
    );
    assert_eq!(text(&session), "Intro\nItem");
    run(&mut session, EditorCommand::DeleteBackward);
    assert_eq!(text(&session), "IntroItem");
}

#[test]
fn backspace_takes_a_first_line_indent_before_the_paragraph_joins() {
    let mut session = session_of(concat!(
        "<w:p><w:r><w:t>Intro</w:t></w:r></w:p>",
        r#"<w:p><w:pPr><w:ind w:firstLine="720"/></w:pPr><w:r><w:t>Body</w:t></w:r></w:p>"#,
    ));
    select(&mut session, 1, 0, 0);
    run(&mut session, EditorCommand::DeleteBackward);
    assert_eq!(
        session.selection_format().first_line,
        Some(FirstLine::Indent(0))
    );
    assert_eq!(text(&session), "Intro\nBody");
}

#[test]
fn backspace_at_an_empty_paragraph_after_a_heading_keeps_the_heading() {
    let mut session = session_of(concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"#,
        "<w:p/>",
    ));
    select(&mut session, 1, 0, 0);
    run(&mut session, EditorCommand::DeleteBackward);
    assert_eq!(text(&session), "Title");
    assert_eq!(
        session.selection_format().style_id.as_deref(),
        Some("Heading1")
    );
}

#[test]
fn enter_keeps_the_formatting_that_the_caret_holds() {
    let mut session = EditorSession::blank().unwrap();
    run(&mut session, EditorCommand::ToggleBold);
    run(&mut session, EditorCommand::SplitParagraph);
    assert_eq!(session.selection_format().bold, TriState::On);
    type_text(&mut session, "After");
    assert_eq!(bold(&mut session, 1, 0, 5), TriState::On);
}

#[test]
fn enter_after_bold_text_continues_it() {
    let mut session = EditorSession::blank().unwrap();
    run(&mut session, EditorCommand::ToggleBold);
    type_text(&mut session, "First");
    run(&mut session, EditorCommand::SplitParagraph);
    assert_eq!(session.selection_format().bold, TriState::On);
    type_text(&mut session, "Second");
    assert_eq!(bold(&mut session, 0, 0, 5), TriState::On);
    assert_eq!(bold(&mut session, 1, 0, 6), TriState::On);
}

#[test]
fn typing_over_a_selection_takes_the_format_of_its_first_character() {
    let mut session = session_of(concat!(
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r>",
        r#"<w:r><w:t xml:space="preserve"> plain</w:t></w:r></w:p>"#,
    ));
    select(&mut session, 0, 2, 7);
    type_text(&mut session, "XY");
    assert_eq!(text(&session), "BoXYain");
    assert_eq!(bold(&mut session, 0, 2, 4), TriState::On);
}

#[test]
fn tab_moves_the_first_line_at_the_start_and_types_a_tab_elsewhere() {
    let mut session = session_of("<w:p><w:r><w:t>Text</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 0);
    run(&mut session, EditorCommand::InsertTab);
    assert_eq!(
        session.selection_format().first_line,
        Some(FirstLine::Indent(720))
    );
    assert_eq!(text(&session), "Text");
    select(&mut session, 0, 2, 2);
    run(&mut session, EditorCommand::InsertTab);
    assert_eq!(text(&session), "Te\txt");
}

#[test]
fn tab_in_a_list_changes_its_level() {
    let mut session = session_of("<w:p><w:r><w:t>Item</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 0);
    run(&mut session, EditorCommand::ToggleNumberedList);
    run(&mut session, EditorCommand::InsertTab);
    assert_eq!(session.selection_format().list_level, Some(1));
    run(&mut session, EditorCommand::OutdentTab);
    assert_eq!(session.selection_format().list_level, Some(0));
}

#[test]
fn select_all_selects_the_whole_body() {
    let mut session = session_of(concat!(
        "<w:p><w:r><w:t>one</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>two</w:t></w:r></w:p>",
    ));
    run(&mut session, EditorCommand::SelectAll);
    assert_eq!(
        session.source().plain_text(Some(session.selection_range())),
        "one\ntwo"
    );
}

#[test]
fn a_selection_inside_a_character_is_refused() {
    let mut session = session_of("<w:p><w:r><w:t>ö</w:t></w:r></w:p>");
    let inside = EditPosition::new(paragraph(&session, 0), 1, Affinity::Before);
    assert_eq!(
        session.dispatch(EditorCommand::SetSelection(Selection::caret(inside))),
        Err(EditRefusal::InvalidPosition)
    );
}

#[test]
fn breaks_go_in_place_of_the_selection() {
    let mut session = session_of("<w:p><w:r><w:t>onetwo</w:t></w:r></w:p>");
    select(&mut session, 0, 3, 3);
    run(&mut session, EditorCommand::InsertColumnBreak);
    run(&mut session, EditorCommand::InsertPageBreak);
    let xml = main_xml(&session);
    assert!(xml.contains(r#"<w:br w:type="column"/>"#), "{xml}");
    assert!(xml.contains(r#"<w:br w:type="page"/>"#), "{xml}");
    run(&mut session, EditorCommand::Undo);
    run(&mut session, EditorCommand::Undo);
    assert!(!main_xml(&session).contains("<w:br"));
}
