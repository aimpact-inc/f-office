//! Unit tests for [`super::EditorSession`], commands, host contracts, and edge cases.

use super::*;

#[test]
fn typing_coalesces_word_and_undo_redo_restores_exact_state() {
    let mut session = EditorSession::blank().unwrap();
    for ch in ["h", "e", "l", "l", "o"] {
        session
            .dispatch(EditorCommand::InsertText(ch.to_owned()))
            .unwrap();
    }
    assert_eq!(session.doc().plain_text(StoryId::Body), "hello");
    assert!(session.can_undo());

    // Single undo removes the entire coalesced typing run "hello".
    session.dispatch(EditorCommand::Undo).unwrap();
    assert_eq!(session.doc().plain_text(StoryId::Body), "");
    assert!(!session.can_undo());
    assert!(session.can_redo());

    session.dispatch(EditorCommand::Redo).unwrap();
    assert_eq!(session.doc().plain_text(StoryId::Body), "hello");
}

#[test]
fn ime_cancel_leaves_no_change() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Hi ".to_owned()))
        .unwrap();
    let rev_before = session.revision();
    session
        .dispatch(EditorCommand::ImePreedit {
            text: "にほん".to_owned(),
            cursor_utf8: Some(9),
        })
        .unwrap();
    assert!(session.ime_composition().is_some());
    assert_eq!(session.revision(), rev_before);

    session.dispatch(EditorCommand::ImeCancel).unwrap();
    assert!(session.ime_composition().is_none());
    assert_eq!(session.doc().plain_text(StoryId::Body), "Hi ");
    assert_eq!(session.revision(), rev_before);
}

#[test]
fn ime_commit_is_single_undo_step() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Hi ".to_owned()))
        .unwrap();
    session
        .dispatch(EditorCommand::ImePreedit {
            text: "日本語".to_owned(),
            cursor_utf8: Some(9),
        })
        .unwrap();
    session
        .dispatch(EditorCommand::ImeCommit("日本語".to_owned()))
        .unwrap();
    assert!(session.ime_composition().is_none());
    assert_eq!(session.doc().plain_text(StoryId::Body), "Hi 日本語");

    session.dispatch(EditorCommand::Undo).unwrap();
    assert_eq!(session.doc().plain_text(StoryId::Body), "Hi ");
}

#[test]
fn bold_without_selection_formats_whole_word_and_pending_at_boundary() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("hello ".to_owned()))
        .unwrap();
    let para_id = session.selection().focus.node_id;

    // Caret inside "hello" (offset 2): Ctrl+B bolds the entire word.
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, para_id, 2),
        )))
        .unwrap();
    session.dispatch(EditorCommand::ToggleBold).unwrap();
    let fmt_mid = session.selection_format();
    assert_eq!(fmt_mid.bold, TriState::On);

    // Caret after space (offset 6): Ctrl+B sets pending format for next typed text only.
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, para_id, 6),
        )))
        .unwrap();
    session.dispatch(EditorCommand::ToggleItalic).unwrap();
    assert_eq!(session.selection_format().italic, TriState::On);
    session
        .dispatch(EditorCommand::InsertText("world".to_owned()))
        .unwrap();
    assert_eq!(session.doc().plain_text(StoryId::Body), "hello world");
    let fmt_world = session
        .doc()
        .selection_format(DocRange::new(
            DocPosition::new(StoryId::Body, para_id, 6),
            DocPosition::new(StoryId::Body, para_id, 11),
        ))
        .unwrap();
    assert_eq!(fmt_world.italic, TriState::On);
}

#[test]
fn find_replace_all_is_single_undo_step_and_word_count_accurate() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("cat dog cat bird cat".to_owned()))
        .unwrap();
    assert_eq!(session.document_word_count().words, 5);

    session
        .dispatch(EditorCommand::SetFindQuery(FindQuery {
            needle: "cat".to_owned(),
            match_case: false,
            whole_word: true,
        }))
        .unwrap();
    assert_eq!(session.find_matches().len(), 3);

    let outcome = session
        .dispatch(EditorCommand::ReplaceAll("fox".to_owned()))
        .unwrap();
    assert_eq!(outcome, CommandOutcome::Replaced { count: 3 });
    assert_eq!(
        session.doc().plain_text(StoryId::Body),
        "fox dog fox bird fox"
    );

    session.dispatch(EditorCommand::Undo).unwrap();
    assert_eq!(
        session.doc().plain_text(StoryId::Body),
        "cat dog cat bird cat"
    );
}

#[test]
fn revision_mismatch_refuses_without_mutating() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("A".to_owned()))
        .unwrap();
    let rev = session.revision();
    let err = session
        .dispatch_with_revision(rev + 5, EditorCommand::InsertText("B".to_owned()))
        .unwrap_err();
    assert_eq!(
        err,
        EditRefusal::RevisionMismatch {
            expected: rev + 5,
            actual: rev,
        }
    );
    assert_eq!(session.doc().plain_text(StoryId::Body), "A");
}

#[test]
fn cut_copy_paste_and_paste_text_only_follow_priority() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Hello".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::SelectAll).unwrap();
    session.dispatch(EditorCommand::ToggleBold).unwrap();

    let CommandOutcome::Clipboard { payload, mutated } =
        session.dispatch(EditorCommand::Cut).unwrap()
    else {
        panic!("expected clipboard outcome");
    };
    assert!(mutated);
    assert_eq!(session.doc().plain_text(StoryId::Body), "");
    assert!(payload.ooxml_fragment.is_some());
    assert!(payload.html.is_some());

    // Paste rich fragment restores bold.
    session
        .dispatch(EditorCommand::Paste(payload.clone()))
        .unwrap();
    session.dispatch(EditorCommand::SelectAll).unwrap();
    assert_eq!(session.selection_format().bold, TriState::On);

    // PasteTextOnly drops formatting when pasted at clean end after reset.
    session
        .dispatch(EditorCommand::ResetCharacterFormatting)
        .unwrap();
    session
        .dispatch(EditorCommand::PasteTextOnly(payload))
        .unwrap();
    session.dispatch(EditorCommand::SelectAll).unwrap();
    assert_eq!(session.selection_format().bold, TriState::Off);
}

#[test]
fn host_capabilities_gate_actions_and_null_host_records() {
    let mut host = NullHost::new("Untitled");
    assert!(!host.capabilities().supports(HostActionKind::Share));
    assert!(host.capabilities().supports(HostActionKind::ConnectAgent));
    assert!(HostCapabilities::web().supports(HostActionKind::Share));

    host.send_action(HostAction::RenameDocument {
        title: "Report".to_owned(),
    });
    assert_eq!(host.document_title(), "Report");
    assert_eq!(host.actions.len(), 1);
}

#[test]
fn list_toggles_and_doc_position_text_place_roundtrip() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("First item".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::ToggleBulletedList).unwrap();
    assert_eq!(
        session.selection_format().list_kind,
        Some(ListKind::Bulleted)
    );
    session.dispatch(EditorCommand::ToggleBulletedList).unwrap();
    assert_eq!(session.selection_format().list_kind, None);
    session.dispatch(EditorCommand::ToggleNumberedList).unwrap();
    assert_eq!(
        session.selection_format().list_kind,
        Some(ListKind::Numbered)
    );

    let pos = session.selection().focus;
    let place = session.doc_position_to_text_place(pos).unwrap();
    assert_eq!(place.story, f_office::TextStory::Body);
    assert_eq!(place.at.paragraph, 0);
    assert_eq!(place.at.offset, 10);
    let back = session.text_place_to_doc_position(place).unwrap();
    assert_eq!(back, pos);
}

fn three_line_viewer() -> crate::Viewer {
    use f_office::{Length, LineTextEnd, StoryParagraph, TextCluster, TextLine, TextStory};

    let pt = |v: i64| Length::from_units(v * Length::UNITS_PER_POINT);
    let make_line = |paragraph: usize, top: i64, text: &str| {
        let mut x = 10_i64;
        let clusters: Vec<TextCluster> = text
            .char_indices()
            .map(|(i, ch)| {
                let start = u32::try_from(i).unwrap();
                let end = u32::try_from(i + ch.len_utf8()).unwrap();
                let c = TextCluster {
                    start,
                    end,
                    left: pt(x),
                    right: pt(x + 10),
                };
                x += 10;
                c
            })
            .collect();
        TextLine {
            story: TextStory::Body,
            paragraph,
            start: 0,
            end: u32::try_from(text.len()).unwrap(),
            left: pt(10),
            top: pt(top),
            height: pt(14),
            baseline: pt(top + 11),
            clusters,
            ends: LineTextEnd::Paragraph,
            hyphen: None,
            turn: None,
        }
    };
    let rows = ["hello bold", "hi", "third line"];
    let lines = vec![
        make_line(0, 10, rows[0]),
        make_line(1, 30, rows[1]),
        make_line(2, 50, rows[2]),
    ];
    let paras = rows
        .into_iter()
        .map(|text| StoryParagraph {
            text: text.to_owned(),
            cell: None,
            address: None,
            links: Vec::new(),
            bookmarks: Vec::new(),
        })
        .collect();
    let mut viewer = crate::Viewer::new(vec![(612.0, 792.0)], Vec::new());
    viewer.resize(800.0, 900.0, 1.0);
    viewer.set_page_text(0, &lines);
    viewer.set_story_text(TextStory::Body, paras);
    viewer.set_caret_mode(true);
    viewer
}

#[test]
fn viewer_caret_mode_and_hit_test() {
    use f_office::TextStory;

    use crate::{Down, HitKind, PointerEvent, PointerKind};

    let mut viewer = three_line_viewer();
    assert!(viewer.caret_mode());

    let hit = viewer.text_place_at(0, (82.0, 16.0)).unwrap();
    assert_eq!(hit.story, TextStory::Body);
    assert_eq!(hit.at.paragraph, 0);
    assert!(hit.at.offset >= 6);

    let page0 = viewer.frame().pages[0].place;
    let at = (
        page0.left + 80.0 * crate::PIXELS_PER_POINT,
        page0.top + 16.0 * crate::PIXELS_PER_POINT,
    );
    let _ = viewer.pointer(PointerEvent::Down(Down {
        at,
        primary: true,
        pointer: PointerKind::Mouse,
        shift: false,
        time: 10.0,
        hit: HitKind::Page,
    }));
    let _ = viewer.pointer(PointerEvent::Up { at, time: 20.0 });
    let frame = viewer.frame();
    assert!(frame.caret.is_some());
    assert_eq!(frame.selection.len(), 0);
}

#[test]
fn viewer_keyboard_navigation_preserves_goal_x() {
    use f_office::TextStory;

    use crate::{CaretMove, StoryOffset, TextRange};

    let mut viewer = three_line_viewer();
    viewer.set_selection(Some(TextRange {
        story: TextStory::Body,
        start: StoryOffset {
            paragraph: 0,
            offset: 7,
        },
        end: StoryOffset {
            paragraph: 0,
            offset: 7,
        },
    }));
    assert!(viewer.move_caret(CaretMove::LineDown, false));
    assert_eq!(
        viewer.selection().unwrap().1.at,
        StoryOffset {
            paragraph: 1,
            offset: 2,
        }
    );
    assert!(viewer.move_caret(CaretMove::LineDown, false));
    assert_eq!(
        viewer.selection().unwrap().1.at,
        StoryOffset {
            paragraph: 2,
            offset: 7,
        }
    );
}

#[test]
fn viewer_keyboard_word_and_story_moves() {
    use f_office::TextStory;

    use crate::{CaretMove, StoryOffset, TextRange};

    let mut viewer = three_line_viewer();
    viewer.set_selection(Some(TextRange {
        story: TextStory::Body,
        start: StoryOffset {
            paragraph: 2,
            offset: 7,
        },
        end: StoryOffset {
            paragraph: 2,
            offset: 7,
        },
    }));
    assert!(viewer.move_caret(CaretMove::LineStart, false));
    assert!(viewer.move_caret(CaretMove::WordRight, true));
    assert_eq!(viewer.selected_text(), "third ");
    assert!(viewer.move_caret(CaretMove::StoryStart, false));
    assert_eq!(
        viewer.selection().unwrap().1.at,
        StoryOffset {
            paragraph: 0,
            offset: 0,
        }
    );
    assert!(viewer.move_caret(CaretMove::StoryEnd, false));
    assert_eq!(
        viewer.selection().unwrap().1.at,
        StoryOffset {
            paragraph: 2,
            offset: 10,
        }
    );
}
