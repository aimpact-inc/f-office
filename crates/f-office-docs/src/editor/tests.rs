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
fn host_capabilities_gate_actions() {
    let host = NullHost::new("Untitled");
    let null = host.capabilities();
    let web = HostCapabilities::web();
    let kinds = [
        HostActionKind::Share,
        HostActionKind::ConnectAgent,
        HostActionKind::MoveToTrash,
        HostActionKind::ExportMarkdown,
    ];
    let of = |capabilities: HostCapabilities| kinds.map(|kind| capabilities.supports(kind));
    assert_eq!(of(null), [false, true, false, true]);
    assert_eq!(of(web), [true, true, true, true]);
}

#[test]
fn null_host_records_its_actions() {
    let mut host = NullHost::new("Untitled");
    host.send_action(HostAction::RenameDocument {
        title: "Report".to_owned(),
    });
    assert_eq!(host.document_title(), "Report");
    assert_eq!(host.actions.len(), 1);
}

/// Toggles a bulleted list on and off, then a numbered list on, in the paragraph of the
/// selection, and asserts the list kind after each toggle.
fn toggle_lists(session: &mut EditorSession) {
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
}

#[test]
fn list_toggles_and_doc_position_text_place_roundtrip() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("First item".to_owned()))
        .unwrap();
    toggle_lists(&mut session);

    let pos = session.selection().focus;
    let place = session
        .doc_position_to_text_place(pos, &heads(&session))
        .unwrap();
    assert_eq!(place.story, f_office::TextStory::Body);
    assert_eq!(place.at.paragraph, 0);
    // The list label that the layout shows precedes "First item" (10 bytes) in Viewer text.
    let label = label_of(&session, 0);
    assert!(label > 0, "the numbered paragraph shows a label");
    assert_eq!(place.at.offset, label + 10);
    let back = session
        .text_place_to_doc_position(place, &heads(&session))
        .unwrap();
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
        .map(|text| {
            let mut paragraph = StoryParagraph::default();
            paragraph.text = text.to_owned();
            paragraph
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
        command: false,
        time: 10.0,
        hit: HitKind::Page,
    }));
    let _ = viewer.pointer(PointerEvent::Up { at, time: 20.0 });
    let frame = viewer.frame();
    assert!(frame.caret.is_some());
    assert_eq!(frame.selection.len(), 0);
}

/// A viewer of one page whose body lines are `rows`: each a paragraph, the top and left edge of
/// its line in points, and its text, in the layout's order, with glyphs 10 points wide.
fn viewer_of_rows(rows: &[(usize, i64, i64, &str)]) -> crate::Viewer {
    use f_office::{Length, LineTextEnd, StoryParagraph, TextCluster, TextLine, TextStory};

    let pt = |v: i64| Length::from_units(v * Length::UNITS_PER_POINT);
    let lines: Vec<TextLine> = rows
        .iter()
        .map(|&(paragraph, top, left, text)| TextLine {
            story: TextStory::Body,
            paragraph,
            start: 0,
            end: u32::try_from(text.len()).unwrap(),
            left: pt(left),
            top: pt(top),
            height: pt(14),
            baseline: pt(top + 11),
            clusters: text
                .char_indices()
                .map(|(i, ch)| TextCluster {
                    start: u32::try_from(i).unwrap(),
                    end: u32::try_from(i + ch.len_utf8()).unwrap(),
                    left: pt(left + 10 * i64::try_from(i).unwrap()),
                    right: pt(left + 10 * i64::try_from(i + 1).unwrap()),
                })
                .collect(),
            ends: LineTextEnd::Paragraph,
            hyphen: None,
            turn: None,
        })
        .collect();
    let paras = rows
        .iter()
        .map(|&(_, _, _, text)| {
            let mut paragraph = StoryParagraph::default();
            paragraph.text = text.to_owned();
            paragraph
        })
        .collect();
    let mut viewer = crate::Viewer::new(vec![(612.0, 792.0)], Vec::new());
    viewer.resize(800.0, 900.0, 1.0);
    viewer.set_page_text(0, &lines);
    viewer.set_story_text(TextStory::Body, paras);
    viewer.set_caret_mode(true);
    viewer
}

/// Down from the line above a table row goes into the row's first cell, and Down again goes past
/// the line of the next cell beside it, which the goal column does not reach, to the line below
/// the row; Up comes back through the first cell.
#[test]
fn viewer_line_moves_cross_a_table_row() {
    use f_office::TextStory;

    use crate::{CaretMove, StoryOffset, TextRange};

    let mut viewer = viewer_of_rows(&[
        (0, 10, 10, "Above"),
        (1, 30, 10, "Cell one"),
        (2, 30, 200, "Cell two"),
        (3, 50, 10, "Below"),
    ]);
    let at = |paragraph, offset| StoryOffset { paragraph, offset };
    viewer.set_selection(Some(TextRange {
        story: TextStory::Body,
        start: at(0, 2),
        end: at(0, 2),
    }));
    let mut stops = Vec::new();
    for motion in [
        CaretMove::LineDown,
        CaretMove::LineDown,
        CaretMove::LineUp,
        CaretMove::LineUp,
    ] {
        assert!(viewer.move_caret(motion, false));
        stops.push(viewer.selection().unwrap().1.at);
    }
    assert_eq!(stops, [at(1, 2), at(3, 2), at(1, 2), at(0, 2)]);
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

#[test]
fn dialog_apply_commands_spacing_link_and_word_counts() {
    use super::WordCounts;

    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Visit F-Office".to_owned()))
        .unwrap();
    let counts: WordCounts = session.word_count();
    assert_eq!(counts.words, 2);

    session.dispatch(EditorCommand::SelectAll).unwrap();
    session
        .dispatch(EditorCommand::SetParagraphSpacing {
            line_spacing: Some(LineSpacing::Auto { lines_240: 360 }),
            space_before_twips: Some(240),
            space_after_twips: Some(120),
        })
        .unwrap();
    let fmt = session.selection_format();
    assert_eq!(fmt.line_spacing, Some(LineSpacing::Auto { lines_240: 360 }));
    assert!(fmt.has_space_before && fmt.has_space_after);
    assert_eq!(
        (fmt.space_before_twips, fmt.space_after_twips),
        (Some(240), Some(120))
    );
    assert_link_dialog_flow(&mut session);
}

fn assert_link_dialog_flow(session: &mut EditorSession) {
    assert_eq!(session.link_text(), "Visit F-Office");
    let para_id = session.selection().focus.node_id;
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, para_id, 2),
        )))
        .unwrap();
    assert_eq!(session.link_text(), "Visit");
    session.dispatch(EditorCommand::SelectAll).unwrap();
    assert_eq!(
        session.dispatch(EditorCommand::CopyLink).unwrap(),
        CommandOutcome::NoOp
    );
    session
        .dispatch(EditorCommand::ApplyLink {
            url: "https://foffice.dev".to_owned(),
            text: Some("F-Office".to_owned()),
            tooltip: Some("Home".to_owned()),
        })
        .unwrap();
    assert_eq!(
        session.selection_format().link_tooltip.as_deref(),
        Some("Home")
    );
    let copied = session.dispatch(EditorCommand::CopyLink).unwrap();
    assert_eq!(
        copied,
        CommandOutcome::Clipboard {
            payload: ClipboardPayload {
                ooxml_fragment: None,
                html: None,
                plain_text: "https://foffice.dev".to_owned(),
            },
            mutated: false,
        }
    );
    session.dispatch(EditorCommand::RemoveLink).unwrap();
    assert_eq!(
        session.dispatch(EditorCommand::CopyLink).unwrap(),
        CommandOutcome::NoOp
    );
}

#[test]
fn ime_display_docx_bytes_splices_preedit_without_undo_or_revision_bump() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Hello world".to_owned()))
        .unwrap();
    let base_rev = session.revision();
    let base_bytes = session.to_docx_bytes().unwrap();

    let para_id = session.selection().focus.node_id;
    let sel = DocRange::new(
        DocPosition::new(StoryId::Body, para_id, 6),
        DocPosition::new(StoryId::Body, para_id, 11),
    );
    session.dispatch(EditorCommand::SetSelection(sel)).unwrap();
    session
        .dispatch(EditorCommand::ImePreedit {
            text: "日本".to_owned(),
            cursor_utf8: Some("日本".len()),
        })
        .unwrap();

    assert_eq!(session.revision(), base_rev);
    assert_eq!(session.to_docx_bytes().unwrap(), base_bytes);
    assert_ime_display_snapshot(&session);

    session.dispatch(EditorCommand::ImeCancel).unwrap();
    assert_eq!(session.revision(), base_rev);
    assert_eq!(session.ime_display_range(), None);
    assert_eq!(session.display_docx_bytes().unwrap(), base_bytes);
}

fn assert_ime_display_snapshot(session: &EditorSession) {
    let display_bytes = session.display_docx_bytes().unwrap();
    let display_doc = EditableDoc::from_docx_bytes(&display_bytes).unwrap();
    assert_eq!(display_doc.plain_text(StoryId::Body), "Hello 日本");

    let ime_range = session.ime_display_range().unwrap();
    let end_offset = 6 + "日本".len();
    assert_eq!(
        (ime_range.anchor.offset, ime_range.focus.offset),
        (6, end_offset)
    );
    let text_range = session.ime_display_text_range(&heads(session)).unwrap();
    assert_eq!(
        (text_range.start.offset, text_range.end.offset),
        (6, u32::try_from(end_offset).unwrap())
    );
    assert_eq!(
        session.doc_range_to_text_range(ime_range, &heads(session)),
        Some(text_range)
    );
}

fn make_table_mapping_docx() -> Vec<u8> {
    let blank = EditableDoc::blank().unwrap().to_docx_bytes().unwrap();
    let body_xml = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
        r#"<w:p><w:r><w:t>Before table</w:t></w:r></w:p>"#,
        r#"<w:tbl>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>R1C1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>R1C2</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>R2C1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>R2C2</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"</w:tbl>"#,
        r#"<w:p><w:r><w:t>After table</w:t></w:r></w:p>"#,
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#,
        r#"</w:body></w:document>"#,
    );
    let mut op = f_office::edit::Operation::new(f_office::edit::Verb::Replace);
    op.part = Some("word/document.xml".to_owned());
    op.payload = Some(f_office::edit::Payload::Value(body_xml.to_owned()));
    f_office::edit::apply(
        &blank,
        &[],
        &[op],
        f_office::Target::default(),
        &f_office::edit::EditOptions::default(),
    )
    .unwrap()
    .value
    .docx
}

#[test]
fn doc_position_text_place_mapping_counts_table_cell_paragraphs() {
    use f_office::{Document, FontDatabase, Options, TextStory};

    use crate::{StoryOffset, TextPlace};

    let docx = make_table_mapping_docx();
    let laid = Document::open(&docx, &FontDatabase::new(), &Options::default())
        .unwrap()
        .value;
    let story = laid.story_text(TextStory::Body);
    assert_eq!(story.len(), 6, "expected 1 + 4 table cells + 1 paragraphs");
    assert_eq!(
        (
            story[0]
                .address
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            story[5]
                .address
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
        ),
        (Some("p1"), Some("p2"))
    );

    let session = EditorSession::from_docx_bytes(&docx).unwrap();
    let blocks = &session.doc().story(StoryId::Body).unwrap().blocks;
    assert_eq!(blocks.len(), 3);
    assert_roundtrip_story_index(&session, blocks[0].id(), 6, 0);
    assert_roundtrip_story_index(&session, blocks[2].id(), 5, 5);

    // A table cell paragraph index (e.g. 2) maps to None (opaque block).
    let cell_place = TextPlace {
        story: TextStory::Body,
        at: StoryOffset {
            paragraph: 2,
            offset: 0,
        },
        line_end: false,
    };
    assert_eq!(
        session.text_place_to_doc_position(cell_place, &heads(&session)),
        None
    );
}

fn assert_roundtrip_story_index(
    session: &EditorSession,
    node_id: f_office::editable::NodeId,
    offset: usize,
    expected_story_idx: usize,
) {
    let pos = DocPosition::new(StoryId::Body, node_id, offset);
    let place = session
        .doc_position_to_text_place(pos, &heads(session))
        .unwrap();
    assert_eq!(place.at.paragraph, expected_story_idx);
    assert_eq!(
        session.text_place_to_doc_position(place, &heads(session)),
        Some(pos)
    );
}

#[test]
fn viewer_range_boxes_returns_scroll_area_rects() {
    use f_office::TextStory;

    use crate::{StoryOffset, TextRange};

    let viewer = three_line_viewer();
    let range = TextRange {
        story: TextStory::Body,
        start: StoryOffset {
            paragraph: 0,
            offset: 0,
        },
        end: StoryOffset {
            paragraph: 0,
            offset: 5,
        },
    };
    let boxes = viewer.range_boxes(range);
    assert_eq!(boxes.len(), 1);
    assert!(boxes[0].width > 0.0);
    assert!(boxes[0].height > 0.0);
}

fn bold_texts_in_body(session: &EditorSession) -> Vec<String> {
    use f_office::editable::{BlockNode, InlineNode};

    let mut out = Vec::new();
    let body = session.doc().story(StoryId::Body).unwrap();
    for block in &body.blocks {
        let BlockNode::Paragraph(para) = block else {
            continue;
        };
        for child in &para.children {
            if let InlineNode::Run(run) = child
                && run.props.bold == Some(true)
            {
                out.push(run.text.clone());
            }
        }
    }
    out
}

#[test]
fn split_paragraph_preserves_bold_caret_formatting_for_next_line() {
    let mut session = EditorSession::blank().unwrap();
    session.dispatch(EditorCommand::ToggleBold).unwrap();
    session
        .dispatch(EditorCommand::InsertText("First".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::SplitParagraph).unwrap();
    assert_eq!(session.selection_format().bold, TriState::On);
    session
        .dispatch(EditorCommand::InsertText("Second".to_owned()))
        .unwrap();
    assert_eq!(bold_texts_in_body(&session), ["First", "Second"]);
}

#[test]
fn split_paragraph_preserves_pending_bold_before_typing() {
    let mut session = EditorSession::blank().unwrap();
    session.dispatch(EditorCommand::ToggleBold).unwrap();
    session.dispatch(EditorCommand::SplitParagraph).unwrap();
    assert_eq!(session.selection_format().bold, TriState::On);
    session
        .dispatch(EditorCommand::InsertText("AfterEnter".to_owned()))
        .unwrap();
    assert_eq!(bold_texts_in_body(&session), ["AfterEnter"]);
}

#[test]
fn paste_multiline_plain_at_bold_caret_keeps_bold_on_all_lines() {
    let mut session = EditorSession::blank().unwrap();
    session.dispatch(EditorCommand::ToggleBold).unwrap();
    session
        .dispatch(EditorCommand::InsertText("Head ".to_owned()))
        .unwrap();
    let payload = ClipboardPayload {
        ooxml_fragment: None,
        html: None,
        plain_text: "line1\nline2\r\nline3".to_owned(),
    };
    session
        .dispatch(EditorCommand::PasteTextOnly(payload))
        .unwrap();
    assert_eq!(
        bold_texts_in_body(&session),
        ["Head line1", "line2", "line3"]
    );
}

#[test]
fn backspace_after_empty_paragraph_keeps_heading() {
    let mut session = EditorSession::blank().unwrap();
    session.dispatch(EditorCommand::SplitParagraph).unwrap();
    session
        .dispatch(EditorCommand::ApplyStyle(BuiltInStyle::Heading1))
        .unwrap();
    session
        .dispatch(EditorCommand::InsertText("Head".to_owned()))
        .unwrap();
    let head_id = session.selection().focus.node_id;
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, head_id, 0),
        )))
        .unwrap();
    session.dispatch(EditorCommand::DeleteBackward).unwrap();

    assert_eq!(session.doc().body_block_count(), 1);
    assert_eq!(session.doc().plain_text(StoryId::Body), "Head");
    assert_eq!(
        session.selection_format().style,
        Some(BuiltInStyle::Heading1)
    );
}

#[test]
fn backspace_at_list_item_removes_marker_keeps_indent_then_outdents_then_joins() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Before".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::SplitParagraph).unwrap();
    session.dispatch(EditorCommand::ToggleBulletedList).unwrap();
    session
        .dispatch(EditorCommand::InsertText("Item".to_owned()))
        .unwrap();
    let item_id = session.selection().focus.node_id;
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, item_id, 0),
        )))
        .unwrap();

    // E05: first Backspace removes bullet marker while preserving list left indent.
    session.dispatch(EditorCommand::DeleteBackward).unwrap();
    assert_eq!(session.doc().body_block_count(), 2);
    assert_eq!(session.selection_format().list_kind, None);
    assert_eq!(session.selection_format().indent_left_twips, Some(720));

    // E06: second Backspace clears left indent without joining yet.
    session.dispatch(EditorCommand::DeleteBackward).unwrap();
    assert_eq!(session.doc().body_block_count(), 2);
    assert_eq!(session.selection_format().indent_left_twips, Some(0));

    // E06: third Backspace joins into the preceding paragraph.
    session.dispatch(EditorCommand::DeleteBackward).unwrap();
    assert_eq!(session.doc().body_block_count(), 1);
    assert_eq!(session.doc().plain_text(StoryId::Body), "BeforeItem");
}

#[test]
fn typing_over_selection_takes_first_selected_character_format() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("abcd".to_owned()))
        .unwrap();
    let para_id = session.selection().focus.node_id;
    // Make only 'b' bold (offset 1..2), leaving 'a' and 'c' plain.
    session
        .dispatch(EditorCommand::SetSelection(DocRange::new(
            DocPosition::new(StoryId::Body, para_id, 1),
            DocPosition::new(StoryId::Body, para_id, 2),
        )))
        .unwrap();
    session.dispatch(EditorCommand::ToggleBold).unwrap();

    // Forward selection "bc" (1..3): typing "x" must take 'b' (bold), not 'a' (plain).
    session
        .dispatch(EditorCommand::SetSelection(DocRange::new(
            DocPosition::new(StoryId::Body, para_id, 1),
            DocPosition::new(StoryId::Body, para_id, 3),
        )))
        .unwrap();
    session
        .dispatch(EditorCommand::InsertText("x".to_owned()))
        .unwrap();
    assert_eq!(session.doc().plain_text(StoryId::Body), "axd");
    assert_eq!(bold_texts_in_body(&session), ["x"]);

    // Backward selection (3..1) over "xd" after undo also takes first selected char 'b' (bold).
    session.dispatch(EditorCommand::Undo).unwrap();
    session
        .dispatch(EditorCommand::SetSelection(DocRange::new(
            DocPosition::new(StoryId::Body, para_id, 3),
            DocPosition::new(StoryId::Body, para_id, 1),
        )))
        .unwrap();
    session
        .dispatch(EditorCommand::InsertText("y".to_owned()))
        .unwrap();
    assert_eq!(session.doc().plain_text(StoryId::Body), "ayd");
    assert_eq!(bold_texts_in_body(&session), ["y"]);
}

fn assert_resolved_spacing(
    fmt: &SelectionFormat,
    expected_line: Option<LineSpacing>,
    expected_before: Option<u32>,
    expected_after: Option<u32>,
    expected_flags: (bool, bool),
) {
    assert_eq!(fmt.line_spacing, expected_line);
    assert_eq!(
        (fmt.space_before_twips, fmt.space_after_twips),
        (expected_before, expected_after)
    );
    assert_eq!((fmt.has_space_before, fmt.has_space_after), expected_flags);
}

#[test]
fn selection_format_resolves_style_inherited_spacing() {
    let mut session = EditorSession::blank().unwrap();
    // BlankDocument Normal inherits docDefaults: line=259 (auto), before=0, after=160.
    assert_resolved_spacing(
        &session.selection_format(),
        Some(LineSpacing::Auto { lines_240: 259 }),
        Some(0),
        Some(160),
        (false, true),
    );

    // Heading1 defines before=240, after=80 and inherits line=259 from Normal -> docDefaults.
    session
        .dispatch(EditorCommand::ApplyStyle(BuiltInStyle::Heading1))
        .unwrap();
    assert_resolved_spacing(
        &session.selection_format(),
        Some(LineSpacing::Auto { lines_240: 259 }),
        Some(240),
        Some(80),
        (true, true),
    );

    // Title overrides line=240 (single) and after=0.
    session
        .dispatch(EditorCommand::ApplyStyle(BuiltInStyle::Title))
        .unwrap();
    assert_resolved_spacing(
        &session.selection_format(),
        Some(LineSpacing::Auto { lines_240: 240 }),
        Some(0),
        Some(0),
        (false, false),
    );

    // Mixed spacing across two paragraphs returns None for differing fields.
    session
        .dispatch(EditorCommand::InsertText("Heading".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::SplitParagraph).unwrap();
    session
        .dispatch(EditorCommand::InsertText("Body".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::SelectAll).unwrap();
    assert_resolved_spacing(
        &session.selection_format(),
        None,
        Some(0),
        None,
        (false, false),
    );
}

#[test]
fn doc_position_text_place_mapping_accounts_for_list_label_prefix() {
    use crate::{StoryOffset, TextPlace};
    use f_office::TextStory;

    let mut session = EditorSession::blank().unwrap();
    session.dispatch(EditorCommand::ToggleBulletedList).unwrap();
    session
        .dispatch(EditorCommand::InsertText("Milk".to_owned()))
        .unwrap();
    let bullet_id = session.selection().focus.node_id;

    // The bullet's label that the layout shows comes first: "Mi|lk" (doc 2) -> viewer label + 2.
    let bullet_label = label_of(&session, 0);
    assert!(bullet_label > 0, "the bulleted paragraph shows a label");
    let milk_mid = DocPosition::new(StoryId::Body, bullet_id, 2);
    let place = session
        .doc_position_to_text_place(milk_mid, &heads(&session))
        .unwrap();
    assert_eq!(place.at.offset, bullet_label + 2);
    assert_eq!(
        session.text_place_to_doc_position(place, &heads(&session)),
        Some(milk_mid)
    );

    // Clicking inside the bullet label prefix clamps to doc offset 0.
    let inside_bullet = TextPlace {
        story: TextStory::Body,
        at: StoryOffset {
            paragraph: 0,
            offset: bullet_label - 1,
        },
        line_end: false,
    };
    assert_eq!(
        session.text_place_to_doc_position(inside_bullet, &heads(&session)),
        Some(DocPosition::new(StoryId::Body, bullet_id, 0))
    );

    // The first numbered list entry shows its label first: "Fi|rst" (doc 2) -> viewer label + 2.
    session.dispatch(EditorCommand::SplitParagraph).unwrap();
    session.dispatch(EditorCommand::ToggleNumberedList).unwrap();
    session
        .dispatch(EditorCommand::InsertText("First".to_owned()))
        .unwrap();
    let num_id = session.selection().focus.node_id;
    let numbered_pos = DocPosition::new(StoryId::Body, num_id, 2);
    let num_place = session
        .doc_position_to_text_place(numbered_pos, &heads(&session))
        .unwrap();
    let num_label = label_of(&session, 1);
    assert!(num_label > 0, "the numbered paragraph shows a label");
    assert_eq!(num_place.at.offset, num_label + 2);
    assert_eq!(
        session.text_place_to_doc_position(num_place, &heads(&session)),
        Some(numbered_pos)
    );
}

fn make_docx_with_body_xml(body_inner: &str) -> Vec<u8> {
    let blank = EditableDoc::blank().unwrap().to_docx_bytes().unwrap();
    let body_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><w:body>{body_inner}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let mut op = f_office::edit::Operation::new(f_office::edit::Verb::Replace);
    op.part = Some("word/document.xml".to_owned());
    op.payload = Some(f_office::edit::Payload::Value(body_xml));
    f_office::edit::apply(
        &blank,
        &[],
        &[op],
        f_office::Target::default(),
        &f_office::edit::EditOptions::default(),
    )
    .unwrap()
    .value
    .docx
}

#[test]
fn opaque_inline_locked_sdt_text_place_mapping_and_e52_refusal() {
    use crate::{StoryOffset, TextPlace};
    use f_office::TextStory;

    // "a " (2) + LockedSdt("Locked", 6 rendered bytes) + " b" (2) => viewer len 10, doc len 7.
    let docx = make_docx_with_body_xml(
        r#"<w:p><w:r><w:t xml:space="preserve">a </w:t></w:r><w:sdt><w:sdtPr><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent><w:r><w:t>Locked</w:t></w:r></w:sdtContent></w:sdt><w:r><w:t xml:space="preserve"> b</w:t></w:r></w:p>"#,
    );
    let mut session = EditorSession::from_docx_bytes(&docx).unwrap();
    let para_id = session.doc().story(StoryId::Body).unwrap().blocks[0].id();

    // Viewer offset 9 ("a Locked |b") maps to doc offset 6 ("a \u{FFFC} |b"), not clamped!
    let after_sdt = TextPlace {
        story: TextStory::Body,
        at: StoryOffset {
            paragraph: 0,
            offset: 9,
        },
        line_end: false,
    };
    let doc_after = session
        .text_place_to_doc_position(after_sdt, &heads(&session))
        .unwrap();
    assert_eq!(doc_after, DocPosition::new(StoryId::Body, para_id, 6));
    assert_eq!(
        session.doc_position_to_text_place(doc_after, &heads(&session)),
        Some(after_sdt)
    );

    // Clicking inside "Locked" (viewer offset 5: "a Loc|ked b") maps inside the SDT so typing,
    // deleting, and pasting emit EditRefusal::LockedSdt with zero mutation and zero undo step.
    let inside = TextPlace {
        story: TextStory::Body,
        at: StoryOffset {
            paragraph: 0,
            offset: 5,
        },
        line_end: false,
    };
    let inside_pos = session
        .text_place_to_doc_position(inside, &heads(&session))
        .unwrap();
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(inside_pos)))
        .unwrap();
    assert_eq!(
        session.dispatch(EditorCommand::InsertText("x".to_owned())),
        Err(EditRefusal::LockedSdt)
    );
    assert_eq!(
        session.dispatch(EditorCommand::DeleteBackward),
        Err(EditRefusal::LockedSdt)
    );
    assert!(!session.can_undo());
}

#[test]
fn opaque_inline_equation_and_drawing_mapping_e53_e54_e55() {
    use crate::{StoryOffset, TextPlace};
    use f_office::TextStory;

    // Paragraph 0: "a" + inline equation (0 rendered bytes) + "b" -> viewer "ab" (len 2).
    // Paragraph 1: "a" + inline drawing (3 rendered bytes U+FFFC) + "b" -> viewer "a\u{FFFC}b" (len 5).
    let docx = make_docx_with_body_xml(concat!(
        r#"<w:p><w:r><w:t>a</w:t></w:r><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath><w:r><w:t>b</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/></wp:inline></w:drawing></w:r><w:r><w:t>b</w:t></w:r></w:p>"#,
    ));
    let mut session = EditorSession::from_docx_bytes(&docx).unwrap();
    let eq_para = session.doc().story(StoryId::Body).unwrap().blocks[0].id();
    let draw_para = session.doc().story(StoryId::Body).unwrap().blocks[1].id();

    // After 0-byte equation, viewer offset 2 ("ab|") maps to doc offset 5 (end of "b").
    let eq_end = TextPlace {
        story: TextStory::Body,
        at: StoryOffset {
            paragraph: 0,
            offset: 2,
        },
        line_end: false,
    };
    assert_eq!(
        session.text_place_to_doc_position(eq_end, &heads(&session)),
        Some(DocPosition::new(StoryId::Body, eq_para, 5))
    );

    // E53: selection covering the equation refuses with EditRefusal::OpaqueNode(Equation).
    session
        .dispatch(EditorCommand::SetSelection(DocRange::new(
            DocPosition::new(StoryId::Body, eq_para, 1),
            DocPosition::new(StoryId::Body, eq_para, 4),
        )))
        .unwrap();
    assert_eq!(
        session.dispatch(EditorCommand::InsertText("z".to_owned())),
        Err(EditRefusal::OpaqueNode(
            f_office::editable::OpaqueKind::Equation
        ))
    );

    // E55: caret before drawing (viewer 1) vs after drawing (viewer 4 = one U+FFFC step).
    let after_draw_place = session
        .doc_position_to_text_place(
            DocPosition::new(StoryId::Body, draw_para, 4),
            &heads(&session),
        )
        .unwrap();
    assert_eq!(after_draw_place.at.offset, 4);

    // E54: Backspace right after the inline drawing deletes the whole drawing in one undo step.
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, draw_para, 4),
        )))
        .unwrap();
    session.dispatch(EditorCommand::DeleteBackward).unwrap();
    assert_eq!(
        session
            .doc()
            .paragraph(StoryId::Body, draw_para)
            .unwrap()
            .plain_text(),
        "ab"
    );
    assert!(session.can_undo());
    session.dispatch(EditorCommand::Undo).unwrap();
    assert_eq!(
        session
            .doc()
            .paragraph(StoryId::Body, draw_para)
            .unwrap()
            .plain_text(),
        "a\u{FFFC}b"
    );
}

#[test]
fn selection_format_resolves_blank_doc_default_font_and_size() {
    let mut session = EditorSession::blank().unwrap();
    let normal = session.selection_format();
    assert!(normal.font_family.is_some());
    assert_eq!(normal.font_size_half_pt, Some(22));

    session
        .dispatch(EditorCommand::ApplyStyle(BuiltInStyle::Heading1))
        .unwrap();
    let h1 = session.selection_format();
    assert_eq!(h1.font_family, normal.font_family);
    assert_eq!(h1.font_size_half_pt, Some(32));

    session
        .dispatch(EditorCommand::ApplyStyle(BuiltInStyle::Title))
        .unwrap();
    assert_eq!(session.selection_format().font_size_half_pt, Some(56));
}

fn build_themed_styles_docx() -> Vec<u8> {
    let blank = EditableDoc::blank().unwrap().to_docx_bytes().unwrap();
    let doc_rels = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
        r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>"#,
        r#"<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable" Target="fontTable.xml"/>"#,
        r#"<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>"#,
        r#"<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>"#,
        r#"</Relationships>"#,
    );
    let theme_xml = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office">"#,
        r#"<a:themeElements>"#,
        r#"<a:clrScheme name="Office">"#,
        r#"<a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>"#,
        r#"<a:dk2><a:srgbClr val="1F497D"/></a:dk2><a:lt2><a:srgbClr val="EEECE1"/></a:lt2>"#,
        r#"<a:accent1><a:srgbClr val="4F81BD"/></a:accent1><a:accent2><a:srgbClr val="C0504D"/></a:accent2>"#,
        r#"<a:accent3><a:srgbClr val="9BBB59"/></a:accent3><a:accent4><a:srgbClr val="8064A2"/></a:accent4>"#,
        r#"<a:accent5><a:srgbClr val="4BACC6"/></a:accent5><a:accent6><a:srgbClr val="F79646"/></a:accent6>"#,
        r#"<a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink>"#,
        r#"</a:clrScheme>"#,
        r#"<a:fontScheme name="Office">"#,
        r#"<a:majorFont><a:latin typeface="Cambria"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont>"#,
        r#"<a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont>"#,
        r#"</a:fontScheme>"#,
        r#"<a:fmtScheme name="Office"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme>"#,
        r#"</a:themeElements>"#,
        r#"</a:theme>"#,
    );
    let styles_xml = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi"/><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>"#,
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:jc w:val="center"/><w:ind w:left="720"/></w:pPr><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/><w:b/><w:sz w:val="32"/></w:rPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="CustomNote"><w:name w:val="Custom Note"/><w:basedOn w:val="Normal"/><w:pPr><w:jc w:val="right"/></w:pPr></w:style>"#,
        r#"<w:style w:type="character" w:styleId="Emphasis"><w:name w:val="Emphasis"/><w:rPr><w:i/><w:u w:val="single"/><w:strike/></w:rPr></w:style>"#,
        r#"</w:styles>"#,
    );
    let doc_xml = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="Emphasis"/></w:rPr><w:t>Italicized</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="CustomNote"/></w:pPr><w:r><w:t>Note</w:t></w:r></w:p>"#,
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr>"#,
        r#"</w:body></w:document>"#,
    );
    let part_op = |verb, path: &str, xml: &str| {
        let mut op = f_office::edit::Operation::new(verb);
        op.part = Some(path.to_owned());
        op.payload = Some(f_office::edit::Payload::Value(xml.to_owned()));
        op
    };
    let ops = [
        part_op(
            f_office::edit::Verb::Add,
            "word/theme/theme1.xml",
            theme_xml,
        ),
        part_op(
            f_office::edit::Verb::Replace,
            "word/_rels/document.xml.rels",
            doc_rels,
        ),
        part_op(f_office::edit::Verb::Replace, "word/styles.xml", styles_xml),
        part_op(f_office::edit::Verb::Replace, "word/document.xml", doc_xml),
    ];
    f_office::edit::apply(
        &blank,
        &[],
        &ops,
        f_office::Target::default(),
        &f_office::edit::EditOptions::default(),
    )
    .unwrap()
    .value
    .docx
}

#[test]
fn selection_format_resolves_heading_style_and_toggle_bold_turns_off() {
    let bytes = build_themed_styles_docx();
    let mut session = EditorSession::from_docx_bytes(&bytes).unwrap();
    let h1_id = session.doc().story(StoryId::Body).unwrap().blocks[0].id();

    session
        .dispatch(EditorCommand::SetSelection(DocRange::new(
            DocPosition::new(StoryId::Body, h1_id, 0),
            DocPosition::new(StoryId::Body, h1_id, 7),
        )))
        .unwrap();
    let h1_fmt = session.selection_format();
    assert_eq!(
        (
            h1_fmt.style,
            h1_fmt.bold,
            h1_fmt.font_family.as_deref(),
            h1_fmt.font_size_half_pt,
            h1_fmt.alignment,
            h1_fmt.indent_left_twips,
            h1_fmt.keep_with_next,
        ),
        (
            Some(BuiltInStyle::Heading1),
            TriState::On,
            Some("Cambria"),
            Some(32),
            Some(Alignment::Center),
            Some(720),
            true,
        )
    );

    // Ctrl+B on style-bold Heading 1 toggles bold OFF with explicit <w:b w:val="0"/>.
    session.dispatch(EditorCommand::ToggleBold).unwrap();
    assert_eq!(session.selection_format().bold, TriState::Off);
    let p0_xml = session
        .doc()
        .serialize_paragraph_xml(StoryId::Body, h1_id)
        .unwrap();
    assert!(p0_xml.contains(r#"<w:b w:val="0"/>"#), "{p0_xml}");

    // Second Ctrl+B toggles bold back ON.
    session.dispatch(EditorCommand::ToggleBold).unwrap();
    assert_eq!(session.selection_format().bold, TriState::On);
}

#[test]
fn selection_format_resolves_character_style_theme_font_and_custom_style() {
    let bytes = build_themed_styles_docx();
    let mut session = EditorSession::from_docx_bytes(&bytes).unwrap();
    let blocks: Vec<_> = session
        .doc()
        .story(StoryId::Body)
        .unwrap()
        .blocks
        .iter()
        .map(f_office::editable::BlockNode::id)
        .collect();

    // Character style Emphasis: italic, underline, strike all On; minor theme font -> Calibri.
    session
        .dispatch(EditorCommand::SetSelection(DocRange::new(
            DocPosition::new(StoryId::Body, blocks[1], 0),
            DocPosition::new(StoryId::Body, blocks[1], 10),
        )))
        .unwrap();
    let em_fmt = session.selection_format();
    assert_eq!(
        (
            em_fmt.italic,
            em_fmt.underline,
            em_fmt.strike,
            em_fmt.font_family.as_deref(),
        ),
        (TriState::On, TriState::On, TriState::On, Some("Calibri"))
    );

    // Ctrl+I on style-italic run toggles italic OFF with <w:i w:val="0"/>.
    session.dispatch(EditorCommand::ToggleItalic).unwrap();
    assert_eq!(session.selection_format().italic, TriState::Off);
    let p1_xml = session
        .doc()
        .serialize_paragraph_xml(StoryId::Body, blocks[1])
        .unwrap();
    assert!(p1_xml.contains(r#"<w:i w:val="0"/>"#), "{p1_xml}");

    // Custom non-built-in style reports style == None (not falsely Normal) and Right alignment.
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, blocks[2], 0),
        )))
        .unwrap();
    let custom_fmt = session.selection_format();
    assert_eq!(
        (custom_fmt.style, custom_fmt.alignment),
        (None, Some(Alignment::Right))
    );
}

#[test]
fn document_word_count_caches_by_revision_and_tracks_edits_and_undo() {
    let mut session = EditorSession::blank().unwrap();
    let empty = session.document_word_count();
    assert_eq!(
        (
            empty.words,
            session.document_word_count(),
            session.word_count()
        ),
        (0, empty, empty)
    );

    session
        .dispatch(EditorCommand::InsertText("alpha beta gamma".to_owned()))
        .unwrap();
    let three = session.document_word_count();
    assert_eq!(
        (
            three.words,
            three.chars_no_spaces,
            session.document_word_count()
        ),
        (3, 14, three)
    );

    // Non-empty selection reports selection count while document_word_count keeps full doc count.
    let p0 = session.selection().focus.node_id;
    session
        .dispatch(EditorCommand::SetSelection(DocRange::new(
            DocPosition::new(StoryId::Body, p0, 0),
            DocPosition::new(StoryId::Body, p0, 5),
        )))
        .unwrap();
    let sel_pair = (
        session.word_count().words,
        session.document_word_count().words,
    );

    session.dispatch(EditorCommand::Undo).unwrap();
    let after_undo = session.document_word_count().words;
    session.dispatch(EditorCommand::Redo).unwrap();
    assert_eq!(
        (sel_pair, after_undo, session.document_word_count().words),
        ((1, 3), 0, 3)
    );
}

#[test]
fn selection_format_exposes_tab_stops_and_highlight_rgb_matches_table() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Tab line".to_owned()))
        .unwrap();
    let initial = session.selection_format().tab_stops;

    let stop = TabStop {
        kind: TabKind::Center,
        position_twips: 1440,
    };
    session
        .dispatch(EditorCommand::AddTabStop(stop.kind, stop.position_twips))
        .unwrap();
    let added = session.selection_format().tab_stops;

    session
        .dispatch(EditorCommand::MoveTabStop {
            from_twips: 1440,
            to_twips: 2880,
        })
        .unwrap();
    let moved = session.selection_format().tab_stops;

    session
        .dispatch(EditorCommand::RemoveTabStop(2880))
        .unwrap();
    assert_eq!(
        (initial, added, moved, session.selection_format().tab_stops),
        (
            Vec::new(),
            vec![stop],
            vec![TabStop {
                kind: TabKind::Center,
                position_twips: 2880,
            }],
            Vec::new(),
        )
    );
    assert_eq!(
        [
            HighlightColor::Yellow.rgb(),
            HighlightColor::Cyan.rgb(),
            HighlightColor::DarkBlue.rgb(),
            HighlightColor::Black.rgb(),
            HighlightColor::LightGray.rgb(),
        ],
        [
            [0xFF, 0xFF, 0x00],
            [0x00, 0xFF, 0xFF],
            [0x00, 0x00, 0x80],
            [0x00, 0x00, 0x00],
            [0xC0, 0xC0, 0xC0],
        ]
    );
}

#[test]
fn editable_doc_exposes_theme_fonts_and_theme_colors() {
    let bytes = build_themed_styles_docx();
    let session = EditorSession::from_docx_bytes(&bytes).unwrap();
    let base_fonts = session.doc().theme_fonts();
    // Replace theme1.xml with distinct fontScheme and clrScheme values.
    let custom_theme_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Custom">
  <a:themeElements>
    <a:clrScheme name="Custom">
      <a:dk1><a:srgbClr val="111111"/></a:dk1>
      <a:lt1><a:srgbClr val="FEFEFE"/></a:lt1>
      <a:dk2><a:srgbClr val="223344"/></a:dk2>
      <a:lt2><a:srgbClr val="DDEEFF"/></a:lt2>
      <a:accent1><a:srgbClr val="123456"/></a:accent1>
      <a:accent2><a:srgbClr val="654321"/></a:accent2>
      <a:accent3><a:srgbClr val="AA00BB"/></a:accent3>
      <a:accent4><a:srgbClr val="00CCDD"/></a:accent4>
      <a:accent5><a:srgbClr val="EEFF00"/></a:accent5>
      <a:accent6><a:srgbClr val="998877"/></a:accent6>
    </a:clrScheme>
    <a:fontScheme name="Custom">
      <a:majorFont><a:latin typeface="Georgia"/></a:majorFont>
      <a:minorFont><a:latin typeface="Verdana"/></a:minorFont>
    </a:fontScheme>
  </a:themeElements>
</a:theme>"#;
    let mut op = f_office::edit::Operation::new(f_office::edit::Verb::Replace);
    op.part = Some("word/theme/theme1.xml".to_owned());
    op.payload = Some(f_office::edit::Payload::Value(custom_theme_xml.to_owned()));
    let themed = f_office::edit::apply(
        &bytes,
        &[],
        &[op],
        f_office::Target::default(),
        &f_office::edit::EditOptions::default(),
    )
    .unwrap()
    .value
    .docx;
    let custom = EditorSession::from_docx_bytes(&themed).unwrap();
    let colors = custom.doc().theme_colors();
    assert_eq!(
        (
            base_fonts,
            custom.doc().theme_fonts(),
            [
                colors[0], colors[1], colors[2], colors[3], colors[4], colors[9]
            ],
        ),
        (
            (Some("Cambria"), Some("Calibri")),
            (Some("Georgia"), Some("Verdana")),
            [
                Some([0xFE, 0xFE, 0xFE]),
                Some([0x11, 0x11, 0x11]),
                Some([0xDD, 0xEE, 0xFF]),
                Some([0x22, 0x33, 0x44]),
                Some([0x12, 0x34, 0x56]),
                Some([0x99, 0x88, 0x77]),
            ],
        )
    );
}

fn edit_part_op(
    verb: f_office::edit::Verb,
    path: &str,
    xml: Option<&str>,
) -> f_office::edit::Operation {
    let mut op = f_office::edit::Operation::new(verb);
    op.part = Some(path.to_owned());
    op.payload = xml.map(|s| f_office::edit::Payload::Value(s.to_owned()));
    op
}

/// The ID of the block of the body that holds the paragraph `index` of the body's laid-out text.
fn body_block_id(session: &EditorSession, index: usize) -> f_office::editable::NodeId {
    let paragraphs = laid_out_text(session, f_office::TextStory::Body);
    let address = paragraphs[index].address.as_ref().unwrap();
    session
        .doc()
        .block_at_address(StoryId::Body, address)
        .unwrap()
        .id()
}

/// The Carlito font file of the test fonts.
const CARLITO: &[u8] = include_bytes!(concat!(
    env!(
        "F_OFFICE_UNIT_TEST_FONTS",
        "set F_OFFICE_UNIT_TEST_FONTS to the folder of the test fonts, which holds Carlito-Regular.ttf"
    ),
    "/Carlito-Regular.ttf"
));

/// A font database that holds Carlito only, so that a layout draws the glyphs of list labels.
fn test_fonts() -> f_office::FontDatabase {
    let mut fonts = f_office::FontDatabase::new();
    fonts.add_font(CARLITO.to_vec()).unwrap();
    fonts
}

/// The text of `story` of the layout of `session`'s display document, with Carlito.
fn laid_out_text(
    session: &EditorSession,
    story: f_office::TextStory,
) -> Vec<f_office::StoryParagraph> {
    let docx = session.display_docx_bytes().unwrap();
    f_office::Document::open(&docx, &test_fonts(), &f_office::Options::default())
        .unwrap()
        .value
        .story_text(story)
}

/// The heads of the paragraphs of the text of the stories that run over the pages, of the
/// layout of `session`'s display document, by which the session maps places of the pages' text.
fn heads(session: &EditorSession) -> super::StoryHeads {
    f_office::TextStory::RUNNING
        .into_iter()
        .map(|story| {
            let paragraphs = laid_out_text(session, story);
            let heads = paragraphs
                .iter()
                .map(f_office::StoryParagraph::head)
                .collect();
            (story, heads)
        })
        .collect()
}

/// The bytes of the list label that the layout of `session`'s display document shows at the
/// start of the body paragraph `index`.
fn label_of(session: &EditorSession, index: usize) -> u32 {
    laid_out_text(session, f_office::TextStory::Body)
        .get(index)
        .map_or(0, |paragraph| paragraph.label_len)
}

/// The bytes of the list label that the layout `laid` shows at the start of the body
/// paragraph `index`.
fn label_len(laid: &f_office::Document, index: usize) -> usize {
    laid.story_text(f_office::TextStory::Body)
        .get(index)
        .map_or(0, |paragraph| paragraph.label_len as usize)
}

fn select_body_para(session: &mut EditorSession, index: usize) {
    let id = body_block_id(session, index);
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, id, 0),
        )))
        .unwrap();
}

fn assert_reopened_minimal_session(out: &[u8]) {
    use f_office::{Document, Limits, Options, Target};

    let findings =
        f_office::package_check::check(out, Target::default(), &Limits::default()).unwrap();
    let laid = Document::open(out, &test_fonts(), &Options::default())
        .unwrap()
        .value;
    let outline = laid.outline();
    let heading_texts: Vec<&str> = outline.iter().map(|h| h.text.as_str()).collect();
    let md = laid.to_markdown();
    let expected_md = [
        "My Title",
        "# Section One",
        "## Subsection",
        "### Sub-sub",
        "Bullet item",
        "Numbered item",
    ];
    let md_ok = expected_md.iter().all(|s| md.contains(s));

    let mut reopened = EditorSession::from_docx_bytes(out).unwrap();
    select_body_para(&mut reopened, 0);
    let title_sz = reopened.selection_format().font_size_half_pt;
    select_body_para(&mut reopened, 4);
    let bullet_kind = reopened.selection_format().list_kind;
    let bullet_prefix = label_len(&laid, 4);
    select_body_para(&mut reopened, 5);
    let num_kind = reopened.selection_format().list_kind;
    let num_prefix = label_len(&laid, 5);

    assert_eq!(
        (
            findings,
            laid.page_count() >= 1,
            heading_texts,
            md_ok,
            title_sz,
            bullet_kind,
            bullet_prefix,
            num_kind,
            num_prefix,
        ),
        (
            Vec::new(),
            true,
            vec!["Section One", "Subsection", "Sub-sub"],
            true,
            Some(56),
            Some(ListKind::Bulleted),
            "\u{2022}\t".len(),
            Some(ListKind::Numbered),
            "1.\t".len(),
        ),
        "markdown:\n{md}"
    );
}

#[test]
fn editor_session_synthesizes_missing_styles_and_lists_and_lays_out_cleanly() {
    let base = make_docx_with_body_xml(concat!(
        "<w:p><w:r><w:t>My Title</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Section One</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Subsection</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Sub-sub</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Bullet item</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Numbered item</w:t></w:r></w:p>",
    ));
    let ops = [
        edit_part_op(f_office::edit::Verb::Remove, "word/styles.xml", None),
        edit_part_op(f_office::edit::Verb::Remove, "word/numbering.xml", None),
        edit_part_op(f_office::edit::Verb::Remove, "word/settings.xml", None),
        edit_part_op(f_office::edit::Verb::Remove, "word/fontTable.xml", None),
    ];
    let minimal = f_office::edit::apply(
        &base,
        &[],
        &ops,
        f_office::Target::default(),
        &f_office::edit::EditOptions::default(),
    )
    .unwrap()
    .value
    .docx;

    let mut session = EditorSession::from_docx_bytes(&minimal).unwrap();
    let cmds = [
        EditorCommand::ApplyStyle(BuiltInStyle::Title),
        EditorCommand::ApplyStyle(BuiltInStyle::Heading1),
        EditorCommand::ApplyStyle(BuiltInStyle::Heading2),
        EditorCommand::ApplyStyle(BuiltInStyle::Heading3),
        EditorCommand::ApplyBullets(BulletChoice::Disc),
        EditorCommand::ApplyNumbering(NumberingChoice::Decimal),
    ];
    for (idx, cmd) in cmds.into_iter().enumerate() {
        select_body_para(&mut session, idx);
        session.dispatch(cmd).unwrap();
    }

    let out = session.to_docx_bytes().unwrap();
    assert_reopened_minimal_session(&out);

    // Undoing all 6 commands restores the original minimal archive byte-for-byte.
    for _ in 0..6 {
        session.dispatch(EditorCommand::Undo).unwrap();
    }
    assert_eq!(session.to_docx_bytes().unwrap(), minimal);
}

fn assert_reopened_preserved_num_id_1(out: &[u8]) {
    use f_office::{Document, Limits, Options, Target};

    let findings =
        f_office::package_check::check(out, Target::default(), &Limits::default()).unwrap();
    let laid = Document::open(out, &test_fonts(), &Options::default())
        .unwrap()
        .value;
    let md = laid.to_markdown();

    let mut reopened = EditorSession::from_docx_bytes(out).unwrap();
    let first_id = body_block_id(&reopened, 0);
    let second_id = body_block_id(&reopened, 1);
    let first_num = reopened
        .doc()
        .paragraph(StoryId::Body, first_id)
        .unwrap()
        .props
        .num_id;
    let second_num = reopened
        .doc()
        .paragraph(StoryId::Body, second_id)
        .unwrap()
        .props
        .num_id;
    select_body_para(&mut reopened, 0);
    let first_kind = reopened.selection_format().list_kind;
    select_body_para(&mut reopened, 1);
    let second_kind = reopened.selection_format().list_kind;
    let first_prefix = label_len(&laid, 0);
    let second_prefix = label_len(&laid, 1);

    assert_eq!(
        (
            findings,
            laid.page_count() >= 1,
            md.contains("Step one") && md.contains("Note"),
            first_num,
            second_num,
            first_kind,
            second_kind,
            first_prefix,
            second_prefix,
        ),
        (
            Vec::new(),
            true,
            true,
            Some(1),
            Some(2),
            Some(ListKind::Numbered),
            Some(ListKind::Bulleted),
            "1.\t".len(),
            "\u{2022}\t".len(),
        ),
        "markdown:\n{md}"
    );
}

#[test]
fn editor_session_bullets_preserve_existing_num_id_1_numbered_list() {
    let base = make_docx_with_body_xml(concat!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Step one</w:t></w:r></w:p>"#,
        "<w:p><w:r><w:t>Note</w:t></w:r></w:p>",
    ));
    let decimal_on_id_1 = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:abstractNum w:abstractNumId="5"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>"#,
        r#"<w:num w:numId="1"><w:abstractNumId w:val="5"/></w:num>"#,
        r#"</w:numbering>"#,
    );
    let ops = [
        edit_part_op(f_office::edit::Verb::Remove, "word/styles.xml", None),
        edit_part_op(f_office::edit::Verb::Remove, "word/settings.xml", None),
        edit_part_op(f_office::edit::Verb::Remove, "word/fontTable.xml", None),
        edit_part_op(
            f_office::edit::Verb::Replace,
            "word/numbering.xml",
            Some(decimal_on_id_1),
        ),
    ];
    let docx = f_office::edit::apply(
        &base,
        &[],
        &ops,
        f_office::Target::default(),
        &f_office::edit::EditOptions::default(),
    )
    .unwrap()
    .value
    .docx;

    let mut session = EditorSession::from_docx_bytes(&docx).unwrap();
    select_body_para(&mut session, 1);
    session.dispatch(EditorCommand::ToggleBulletedList).unwrap();
    assert_eq!(
        session.selection_format().list_kind,
        Some(ListKind::Bulleted)
    );

    let out = session.to_docx_bytes().unwrap();
    assert_reopened_preserved_num_id_1(&out);
}

#[test]
fn coalesced_typing_and_link_refusal_rollback() {
    let mut session = EditorSession::blank().unwrap();
    let initial_bytes = session.to_docx_bytes().unwrap();

    for ch in ["H", "e", "l", "l", "o"] {
        session
            .dispatch(EditorCommand::InsertText(ch.to_owned()))
            .unwrap();
    }
    session.dispatch(EditorCommand::Undo).unwrap();
    let undone_bytes = session.to_docx_bytes().unwrap();
    session.dispatch(EditorCommand::Redo).unwrap();

    let err = session
        .dispatch(EditorCommand::InsertOrEditLink {
            url: String::new(),
            text: Some("ShouldNotPersist".to_owned()),
            tooltip: None,
        })
        .unwrap_err();
    assert_eq!(
        (
            undone_bytes == initial_bytes,
            matches!(err, EditRefusal::InvalidArgument(_)),
            session.doc().plain_text(StoryId::Body),
        ),
        (true, true, "Hello".to_owned()),
    );
}

#[test]
fn repeated_split_bounded_undo_redo() {
    let mut session = EditorSession::blank().unwrap();
    for _ in 0..300 {
        session.dispatch(EditorCommand::SplitParagraph).unwrap();
    }
    let after_splits = session.doc().body_block_count();

    let mut undone = 0usize;
    while session.can_undo() {
        session.dispatch(EditorCommand::Undo).unwrap();
        undone += 1;
    }
    let after_undo = session.doc().body_block_count();

    let mut redone = 0usize;
    while session.can_redo() {
        session.dispatch(EditorCommand::Redo).unwrap();
        redone += 1;
    }
    assert_eq!(
        (
            after_splits,
            undone,
            after_undo,
            redone,
            session.doc().body_block_count(),
        ),
        (301, 256, 45, 256, 301),
    );
}

/// The character format commands of the font box, the size box, bold, italic and the text color,
/// one after another on the session's selection.
fn format_selection(session: &mut EditorSession) {
    for command in [
        EditorCommand::SetFontFamily("Georgia".to_owned()),
        EditorCommand::SetFontSize(36),
        EditorCommand::ToggleBold,
        EditorCommand::ToggleItalic,
        EditorCommand::SetTextColor(Some("#c00000".to_owned())),
    ] {
        session.dispatch(command).unwrap();
    }
}

/// A document of three paragraphs, "One two", an empty one and "Three four", as saved.
fn three_paragraphs_docx() -> Vec<u8> {
    let mut built = EditorSession::blank().unwrap();
    built
        .dispatch(EditorCommand::InsertText("One two".to_owned()))
        .unwrap();
    built.dispatch(EditorCommand::SplitParagraph).unwrap();
    built.dispatch(EditorCommand::SplitParagraph).unwrap();
    built
        .dispatch(EditorCommand::InsertText("Three four".to_owned()))
        .unwrap();
    built.to_docx_bytes().unwrap()
}

/// A session on `docx` whose selection goes from offset `from` of body paragraph `a` to offset
/// `to` of body paragraph `b`.
fn session_with_selection(
    docx: &[u8],
    (a, from): (usize, usize),
    (b, to): (usize, usize),
) -> (EditorSession, DocRange) {
    let mut session = EditorSession::from_docx_bytes(docx).unwrap();
    let ids: Vec<NodeId> = (session.doc().story(StoryId::Body).unwrap().blocks.iter())
        .map(BlockNode::id)
        .collect();
    let range = DocRange::new(
        DocPosition::new(StoryId::Body, ids[a], from),
        DocPosition::new(StoryId::Body, ids[b], to),
    );
    session
        .dispatch(EditorCommand::SetSelection(range))
        .unwrap();
    (session, range)
}

/// The selection still covers `range` and shows each format of [`format_selection`].
fn assert_shows_the_format(session: &EditorSession, range: DocRange) {
    let fmt = session.selection_format();
    assert_eq!(
        (
            session.selection(),
            fmt.font_family.as_deref(),
            fmt.font_size_half_pt,
            fmt.bold,
            fmt.italic,
            fmt.text_color_hex.as_deref(),
        ),
        (
            range,
            Some("Georgia"),
            Some(36),
            TriState::On,
            TriState::On,
            Some("C00000"),
        ),
    );
}

/// Formats the selection from `start` to `end` of the three paragraphs, checks that it shows
/// the format, that Reset paragraph formatting keeps it, that bold toggles off, and that Undo
/// brings back the former formatting.
fn check_a_format_over_paragraph_ends(docx: &[u8], start: (usize, usize), end: (usize, usize)) {
    let (mut session, range) = session_with_selection(docx, start, end);
    let before = session.selection_format();
    format_selection(&mut session);
    assert_shows_the_format(&session, range);
    let formatted = session.selection_format();
    session
        .dispatch(EditorCommand::ResetParagraphFormatting)
        .unwrap();
    assert_eq!(session.selection_format(), formatted, "{range:?}");
    session.dispatch(EditorCommand::ToggleBold).unwrap();
    assert_eq!(session.selection_format().bold, TriState::Off, "{range:?}");
    for _ in 0..7 {
        session.dispatch(EditorCommand::Undo).unwrap();
    }
    assert_eq!(session.selection_format(), before, "{range:?}");
}

/// Selecting a stretch of text over paragraph ends and choosing a font, a size, bold, italic and
/// a color shows each in the toolbar's formatting afterward, for every selection, forward or
/// backward: one that ends at the start of the next paragraph, one that starts at the end of a
/// paragraph's text, one that holds an empty paragraph, and one that holds only a paragraph
/// mark. Resetting the paragraphs' formatting keeps them, as it keeps character formatting, bold
/// toggles off again over the whole selection, and Undo brings back the former formatting.
/// Before, the font box, the size box and the color showed empty after the change.
#[test]
fn character_formats_over_paragraph_ends_show_in_the_selection_format() {
    let docx = three_paragraphs_docx();
    for (start, end) in [
        ((0, 4), (1, 0)),
        ((0, 7), (2, 5)),
        ((0, 4), (2, 5)),
        ((0, 7), (1, 0)),
        ((2, 5), (0, 4)),
        ((1, 0), (0, 7)),
    ] {
        check_a_format_over_paragraph_ends(&docx, start, end);
    }
}

#[test]
fn editor_session_insert_table_type_in_cell_and_undo_redo() {
    use f_office::{Document, FontDatabase, Options, TextStory};

    let mut session = EditorSession::blank().unwrap();
    let initial_bytes = session.to_docx_bytes().unwrap();

    session.insert_table(2, 3).unwrap();
    let collapsed = session.selection().is_collapsed();
    let cell00 = session.selection().focus;

    session
        .dispatch(EditorCommand::InsertText("First cell".to_owned()))
        .unwrap();
    let after_type = session.selection().focus;

    let bytes = session.to_docx_bytes().unwrap();
    let laid = Document::open(&bytes, &FontDatabase::new(), &Options::default())
        .unwrap()
        .value;
    let story_len = laid.story_text(TextStory::Body).len();
    let has_text = laid.to_plain_text().contains("First cell");
    let place = session
        .doc_position_to_text_place(after_type, &heads(&session))
        .unwrap();
    let roundtrip = session.text_place_to_doc_position(place, &heads(&session));

    session.dispatch(EditorCommand::Undo).unwrap();
    let after_undo_type = session
        .doc()
        .paragraph(StoryId::Body, cell00.node_id)
        .unwrap()
        .plain_text();
    session.dispatch(EditorCommand::Undo).unwrap();
    let restored_initial = session.to_docx_bytes().unwrap() == initial_bytes;

    session.dispatch(EditorCommand::Redo).unwrap();
    let redo_sel = session.selection();
    session.dispatch(EditorCommand::Redo).unwrap();
    let after_redo = session
        .doc()
        .paragraph(StoryId::Body, cell00.node_id)
        .unwrap()
        .plain_text();

    assert_eq!(
        (
            collapsed,
            after_type.node_id == cell00.node_id,
            after_type.offset,
            story_len,
            has_text,
            place.at.paragraph,
            place.at.offset as usize,
            roundtrip,
            after_undo_type,
            restored_initial,
            redo_sel,
            after_redo,
        ),
        (
            true,
            true,
            "First cell".len(),
            7,
            true,
            0,
            "First cell".len(),
            Some(after_type),
            String::new(),
            true,
            DocRange::collapsed(cell00),
            "First cell".to_owned(),
        ),
    );
}

#[test]
fn editor_session_insert_table_over_selection_rolls_back_on_refusal() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Hello".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::SelectAll).unwrap();

    let err = session.insert_table(0, 2).unwrap_err();
    let after_refusal = session.doc().plain_text(StoryId::Body);

    session.insert_table(2, 2).unwrap();
    let collapsed = session.selection().is_collapsed();
    session
        .dispatch(EditorCommand::InsertText("A1".to_owned()))
        .unwrap();
    let cell_id = session.selection().focus.node_id;
    let cell_text = session
        .doc()
        .paragraph(StoryId::Body, cell_id)
        .unwrap()
        .plain_text();
    assert_eq!(
        (
            matches!(err, EditRefusal::InvalidArgument(_)),
            after_refusal,
            collapsed,
            cell_text,
        ),
        (true, "Hello".to_owned(), true, "A1".to_owned()),
    );
}

#[test]
fn a_locale_measures_in_inches_only_in_the_regions_of_inches() {
    let unit = MeasurementUnit::from_locale;
    for locale in [
        "en-US",
        "en-LR",
        "my-MM",
        "en-us",
        "en_US",
        "en_US.UTF-8",
        "es-US",
    ] {
        assert_eq!(unit(locale), MeasurementUnit::Inches, "{locale}");
    }
    for locale in [
        "en-GB",
        "de-DE",
        "tr-TR",
        "en-SG",
        "fr-FR",
        "en-gb",
        "de_DE.UTF-8@euro",
        "zh-Hant-TW",
        "zh-yue-HK",
        "es-419",
        "en-001",
    ] {
        assert_eq!(unit(locale), MeasurementUnit::Centimeters, "{locale}");
    }
    // The three-digit codes of the United States, Liberia and Myanmar.
    for locale in ["en-840", "en-430", "my-104"] {
        assert_eq!(unit(locale), MeasurementUnit::Inches, "{locale}");
    }
}

#[test]
fn a_locale_without_a_region_measures_by_its_language() {
    for (locale, unit) in [
        ("en", MeasurementUnit::Inches),
        ("my", MeasurementUnit::Inches),
        ("de", MeasurementUnit::Centimeters),
        ("tr", MeasurementUnit::Centimeters),
        // A variant and a private use part name no region.
        ("de-1996", MeasurementUnit::Centimeters),
        ("en-x-private", MeasurementUnit::Inches),
    ] {
        assert_eq!(MeasurementUnit::from_locale(locale), unit, "{locale}");
    }
}

#[test]
fn a_locale_that_names_no_language_measures_in_inches() {
    for locale in ["", "  ", "C", "C.UTF-8", "POSIX", "x-private", "1234", "e"] {
        assert_eq!(
            MeasurementUnit::from_locale(locale),
            MeasurementUnit::Inches,
            "{locale:?}"
        );
    }
}

#[test]
fn the_measurement_unit_is_a_view_setting() {
    let mut session = EditorSession::blank().unwrap();
    assert_eq!(session.view_state().unit, MeasurementUnit::Inches);
    let revision = session.revision();
    let outcome = session
        .dispatch(EditorCommand::SetMeasurementUnit(
            MeasurementUnit::Millimeters,
        ))
        .unwrap();
    assert_eq!(outcome, CommandOutcome::ViewUpdated);
    assert_eq!(session.view_state().unit, MeasurementUnit::Millimeters);
    assert_eq!(session.revision(), revision, "no edit of the document");
    assert!(!session.can_undo(), "no undo step");
}

#[test]
fn column_break_horizontal_line_and_columns_support_undo_redo_and_package_check() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Col one".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::InsertColumnBreak).unwrap();
    session
        .dispatch(EditorCommand::InsertText("Col two".to_owned()))
        .unwrap();
    session
        .dispatch(EditorCommand::InsertHorizontalLine)
        .unwrap();
    session
        .dispatch(EditorCommand::InsertText("After rule".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::SetColumns(2)).unwrap();
    assert_eq!(session.doc().page_setup().columns, 2);

    let saved = session.to_docx_bytes().unwrap();
    let findings = f_office::package_check::check(
        &saved,
        f_office::Target::default(),
        &f_office::Limits::default(),
    )
    .unwrap();
    assert!(findings.is_empty(), "PackageCheck findings: {findings:?}");

    // Undo SetColumns(2) -> 1, Redo -> 2.
    session.dispatch(EditorCommand::Undo).unwrap();
    assert_eq!(session.doc().page_setup().columns, 1);
    session.dispatch(EditorCommand::Redo).unwrap();
    assert_eq!(session.doc().page_setup().columns, 2);

    // Undo down through horizontal line and column break.
    session.dispatch(EditorCommand::Undo).unwrap(); // SetColumns(2)
    session.dispatch(EditorCommand::Undo).unwrap(); // "After rule"
    session.dispatch(EditorCommand::Undo).unwrap(); // InsertHorizontalLine
    assert_eq!(session.doc().body_block_count(), 1);
    session.dispatch(EditorCommand::Redo).unwrap(); // InsertHorizontalLine
    assert!(session.doc().body_block_count() >= 2);
}

fn build_two_para_styled_session() -> (
    EditorSession,
    f_office::editable::NodeId,
    f_office::editable::NodeId,
) {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("Styled heading".to_owned()))
        .unwrap();
    let p0 = session.selection().focus.node_id;
    session.dispatch(EditorCommand::SplitParagraph).unwrap();
    let p1 = session.selection().focus.node_id;
    session
        .dispatch(EditorCommand::InsertText("Plain target".to_owned()))
        .unwrap();
    for cmd in [
        EditorCommand::SetSelection(DocRange::new(
            DocPosition::new(StoryId::Body, p0, 0),
            DocPosition::new(StoryId::Body, p0, 14),
        )),
        EditorCommand::ToggleBold,
        EditorCommand::ToggleItalic,
        EditorCommand::SetTextColor(Some("CC0000".to_owned())),
        EditorCommand::Align(Alignment::Center),
        EditorCommand::SetSelection(DocRange::collapsed(DocPosition::new(StoryId::Body, p1, 8))),
    ] {
        session.dispatch(cmd).unwrap();
    }
    (session, p0, p1)
}

#[test]
fn format_painter_copies_applies_cancels_and_undoes_in_one_step() {
    let (mut session, p0, p1) = build_two_para_styled_session();
    let before = session.selection_format();
    let noop_before = (
        session.has_copied_formatting(),
        session.dispatch(EditorCommand::PasteFormatting).unwrap(),
    );

    // Arm on p0, then Escape cancels without editing.
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, p0, 2),
        )))
        .unwrap();
    session.dispatch(EditorCommand::TogglePaintFormat).unwrap();
    let armed = (
        session.has_copied_formatting(),
        session.is_paint_format_active(),
    );
    let rev_before = session.revision();
    session.dispatch(EditorCommand::CancelPaintFormat).unwrap();
    let cancelled = (
        session.is_paint_format_active(),
        session.revision() == rev_before,
    );

    // Re-arm and apply at caret inside "target" on p1: paints whole word + center alignment.
    session.dispatch(EditorCommand::TogglePaintFormat).unwrap();
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            DocPosition::new(StoryId::Body, p1, 8),
        )))
        .unwrap();
    session.dispatch(EditorCommand::PasteFormatting).unwrap();
    let painted = session.selection_format();
    let disarmed = (
        session.is_paint_format_active(),
        session.has_copied_formatting(),
    );

    // Single Undo reverts both run and paragraph formatting cleanly.
    session.dispatch(EditorCommand::Undo).unwrap();
    let undone = session.selection_format();
    let saved = session.to_docx_bytes().unwrap();
    let findings = f_office::package_check::check(
        &saved,
        f_office::Target::default(),
        &f_office::Limits::default(),
    )
    .unwrap();
    assert_eq!(
        (
            before.bold,
            before.alignment,
            noop_before,
            armed,
            cancelled,
            disarmed,
        ),
        (
            TriState::Off,
            Some(Alignment::Left),
            (false, CommandOutcome::NoOp),
            (true, true),
            (false, true),
            (false, true),
        ),
    );
    assert_eq!(
        (
            painted.bold,
            painted.italic,
            painted.text_color_hex.as_deref(),
            painted.alignment,
            undone.bold,
            undone.alignment,
            findings.len(),
        ),
        (
            TriState::On,
            TriState::On,
            Some("CC0000"),
            Some(Alignment::Center),
            TriState::Off,
            Some(Alignment::Left),
            0,
        ),
    );
}

fn tiny_valid_png_bytes() -> Vec<u8> {
    let mut png = Vec::with_capacity(57);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    png.extend_from_slice(&13_u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&80_u32.to_be_bytes());
    png.extend_from_slice(&60_u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    png.extend_from_slice(b"IEND\x00\x00\x00\x00");
    png
}

fn has_zip_entry(zip: &[u8], name: &[u8]) -> bool {
    zip.windows(name.len()).any(|w| w == name)
}

#[test]
fn insert_image_command_replaces_selection_undoes_and_refuses_invalid() {
    let mut session = EditorSession::blank().unwrap();
    session
        .dispatch(EditorCommand::InsertText("hello world".to_owned()))
        .unwrap();
    let p0 = session.doc().start_position(StoryId::Body).unwrap().node_id;

    let open_outcome = session.dispatch(EditorCommand::OpenInsertImage);

    let sel = DocRange::new(
        DocPosition::new(StoryId::Body, p0, 6),
        DocPosition::new(StoryId::Body, p0, 11),
    );
    session.dispatch(EditorCommand::SetSelection(sel)).unwrap();
    let invalid_err = session
        .insert_image(b"not an image".to_vec(), Some("bad.txt".to_owned()))
        .unwrap_err();
    let after_invalid = (
        session.doc().plain_text(StoryId::Body),
        session.selection() == sel,
    );

    session
        .insert_image(tiny_valid_png_bytes(), Some("diagram.png".to_owned()))
        .unwrap();
    let saved = session.to_docx_bytes().unwrap();
    let findings = f_office::package_check::check(
        &saved,
        f_office::Target::default(),
        &f_office::Limits::default(),
    )
    .unwrap();

    session.dispatch(EditorCommand::Undo).unwrap();
    let undone_text = session.doc().plain_text(StoryId::Body);
    let undone_bytes = session.to_docx_bytes().unwrap();

    session.dispatch(EditorCommand::Redo).unwrap();
    let redone_bytes = session.to_docx_bytes().unwrap();

    assert_eq!(
        (
            open_outcome,
            matches!(invalid_err, EditRefusal::InvalidArgument(_)),
            after_invalid,
            findings.len(),
            has_zip_entry(&saved, b"word/media/image1.png"),
            undone_text,
            has_zip_entry(&undone_bytes, b"word/media/image1.png"),
            has_zip_entry(&redone_bytes, b"word/media/image1.png"),
        ),
        (
            Ok(CommandOutcome::ViewUpdated),
            true,
            ("hello world".to_owned(), true),
            0,
            true,
            "hello world".to_owned(),
            false,
            true,
        ),
    );
}

/// The rows and the columns of the editable table at top-level block 0 of the session's body.
fn first_table_shape(session: &EditorSession) -> Option<(usize, usize)> {
    match session.doc().story(StoryId::Body)?.blocks.first()? {
        f_office::editable::BlockNode::Table(table) => {
            Some((table.rows.len(), table.col_widths_twips.len()))
        }
        _ => None,
    }
}

/// The first paragraph of cell (`row`, `col`) of the editable table at top-level block 0.
fn first_table_cell(session: &EditorSession, row: usize, col: usize) -> DocPosition {
    let Some(f_office::editable::BlockNode::Table(table)) = session
        .doc()
        .story(StoryId::Body)
        .and_then(|story| story.blocks.first())
    else {
        panic!("the body starts with an editable table");
    };
    DocPosition::new(
        StoryId::Body,
        table.rows[row].cells[col].paragraphs[0].id,
        0,
    )
}

#[test]
fn tab_moves_between_cells_and_adds_a_row_after_the_last_cell() {
    let mut session = EditorSession::blank().unwrap();
    session.insert_table(2, 2).unwrap();
    session
        .dispatch(EditorCommand::InsertText("A1".to_owned()))
        .unwrap();
    let a1 = first_table_cell(&session, 0, 0);
    let a1_end = DocPosition::new(StoryId::Body, a1.node_id, 2);

    // Tab and Shift+Tab move the selection and change nothing.
    let revision = session.revision();
    let to_b1 = session.dispatch(EditorCommand::InsertTab).unwrap();
    let selection_in_b1 = session.selection();
    let back = session.dispatch(EditorCommand::OutdentTab).unwrap();
    let selection_back_in_a1 = session.selection();
    let first_cell = session.dispatch(EditorCommand::OutdentTab).unwrap();
    let moves_kept_history = session.revision() == revision;

    // Tab from the last cell adds a row and moves into its first cell, in one undo step.
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(
            first_table_cell(&session, 1, 1),
        )))
        .unwrap();
    let before_row = session.to_docx_bytes().unwrap();
    let last_cell = session.selection();
    let added = session.dispatch(EditorCommand::InsertTab).unwrap();
    let added_revision = session.revision();
    let after_add = (first_table_shape(&session), session.selection());
    let new_row_cell = first_table_cell(&session, 2, 0);
    session.dispatch(EditorCommand::Undo).unwrap();
    let undone = (
        first_table_shape(&session),
        session.selection(),
        session.to_docx_bytes().unwrap() == before_row,
    );
    session.dispatch(EditorCommand::Redo).unwrap();
    let redone = first_table_shape(&session);

    // Outside a table, Tab still types a tab character.
    let body_end = session.doc().end_position(StoryId::Body).unwrap();
    session
        .dispatch(EditorCommand::SetSelection(DocRange::collapsed(body_end)))
        .unwrap();
    session
        .dispatch(EditorCommand::InsertText("x".to_owned()))
        .unwrap();
    session.dispatch(EditorCommand::InsertTab).unwrap();
    let last_text = session
        .doc()
        .paragraph(StoryId::Body, body_end.node_id)
        .unwrap()
        .plain_text();

    assert_eq!(
        (
            (to_b1, selection_in_b1),
            (back, selection_back_in_a1),
            first_cell,
            moves_kept_history,
            added,
            after_add,
            undone,
            redone,
            last_text,
        ),
        (
            (
                CommandOutcome::SelectionChanged,
                DocRange::collapsed(first_table_cell(&session, 0, 1)),
            ),
            (CommandOutcome::SelectionChanged, DocRange::new(a1, a1_end)),
            CommandOutcome::NoOp,
            true,
            CommandOutcome::DocumentChanged {
                revision: added_revision,
            },
            (Some((3, 2)), DocRange::collapsed(new_row_cell)),
            (Some((2, 2)), last_cell, true),
            Some((3, 2)),
            "x\t".to_owned(),
        ),
    );
}

#[test]
fn table_commands_change_the_table_in_one_undo_step_and_refuse_outside_tables() {
    let mut session = EditorSession::blank().unwrap();
    let outside = session.dispatch(EditorCommand::EditTable(TableEdit::InsertRowAbove));
    session.insert_table(2, 2).unwrap();
    let base = session.to_docx_bytes().unwrap();
    let cases = [
        (TableEdit::InsertRowAbove, Some((3, 2))),
        (TableEdit::InsertRowBelow, Some((3, 2))),
        (TableEdit::InsertColumnLeft, Some((2, 3))),
        (TableEdit::InsertColumnRight, Some((2, 3))),
        (TableEdit::DeleteRow, Some((1, 2))),
        (TableEdit::DeleteColumn, Some((2, 1))),
        (TableEdit::DeleteTable, None),
    ];
    for (edit, shape) in cases {
        let changed = session.dispatch(EditorCommand::EditTable(edit));
        let after = (
            first_table_shape(&session),
            session.selection().is_collapsed(),
        );
        let laid_out = f_office::Document::open(
            &session.to_docx_bytes().unwrap(),
            &f_office::FontDatabase::new(),
            &f_office::Options::default(),
        )
        .is_ok();
        session.dispatch(EditorCommand::Undo).unwrap();
        assert_eq!(
            (
                changed.is_ok(),
                after,
                laid_out,
                session.to_docx_bytes().unwrap() == base,
            ),
            (true, (shape, true), true, true),
            "{edit:?}"
        );
    }
    assert_eq!(
        outside,
        Err(EditRefusal::InvalidArgument(
            "Place the cursor in a table first.".to_owned()
        ))
    );
}
