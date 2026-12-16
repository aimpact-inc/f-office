//! Real-gesture x command matrix covering the half-open trailing `(next_paragraph, 0)` boundary:
//! selections produced by real [`Viewer`] gestures (`Unit::Word`, `Unit::Sentence`,
//! `Unit::Paragraph`, `Shift+Down`, `Shift+End`, drag across paragraph boundary, and `Select All`)
//! crossed against every formatting, inspection, and text-editing command family.

use f_office::transaction::{
    Affinity, BuiltInStyle, EditPosition, EditRange, ListKind, SelectionFormat, TriState,
};
use f_office::{Alignment, LineTextEnd, TextStory};

use super::{EditorCommand, EditorSession, Selection, package, paragraph, run, text};
use crate::editor::commands::{LineSpacingPreset, PaginationFlag};
use crate::text::tests::{chars, line, paragraph as story_paragraph};
use crate::{CaretMove, PIXELS_PER_POINT, StoryOffset, TextPlace, TextRange, Unit, Viewer};

/// US Letter in points.
const LETTER: (f64, f64) = (612.0, 792.0);

/// Paragraph 0 text: two sentences so `Unit::Sentence` on the second sentence ends at `(p1, 0)`.
const P0: &str = "First sentence. Second sentence.";
/// Paragraph 1 text: distinct style and formatting that must never bleed or be mutated when a
/// selection ends at `(p1, 0)`.
const P1: &str = "Second paragraph stays intact.";
/// Paragraph 2 text.
const P2: &str = "Third paragraph.";

/// Three-paragraph document where:
/// - `p0`: Normal, left-aligned, 720 twip start indent, plain text.
/// - `p1`: Heading2, right-aligned, 1440 twip start indent, bold text.
/// - `p2`: Normal, left-aligned, plain text.
fn three_paragraph_session() -> EditorSession {
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:jc w:val="left"/><w:ind w:left="720"/></w:pPr>"#,
            r#"<w:r><w:t>{p0}</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Heading2"/><w:jc w:val="right"/><w:ind w:left="1440"/></w:pPr>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t>{p1}</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr>"#,
            r#"<w:r><w:t>{p2}</w:t></w:r></w:p>"#,
        ),
        p0 = P0,
        p1 = P1,
        p2 = P2,
    );
    EditorSession::from_docx_bytes(&package(&body, &[])).unwrap()
}

/// Builds a real [`Viewer`] whose single page holds the paragraphs of `session`, one line each at
/// `y = 100 + idx * 20` points, 5 points per character.
fn viewer_for(session: &EditorSession) -> Viewer {
    let mut viewer = Viewer::new(vec![LETTER], Vec::new());
    viewer.resize(1000.0, 800.0, 1.0);
    viewer.set_caret_mode(true);
    let source = session.source();
    let paras = source.paragraphs();
    let mut lines = Vec::with_capacity(paras.len());
    let mut story = Vec::with_capacity(paras.len());
    for (idx, &node) in paras.iter().enumerate() {
        let content = source.text(node).unwrap().text().to_owned();
        let top = 100 + i64::try_from(idx).unwrap() * 20;
        lines.push(line(
            (TextStory::Body, idx),
            &chars(&content, 0, content.len()),
            (72, top),
            LineTextEnd::Paragraph,
        ));
        story.push(story_paragraph(&content));
    }
    viewer.set_page_text(0, &lines);
    viewer.set_story_text(TextStory::Body, story);
    viewer
}

/// Viewport CSS point over `(x_pt, y_pt)` on page 0.
fn over_page0(viewer: &mut Viewer, (x_pt, y_pt): (f64, f64)) -> (f64, f64) {
    let frame = viewer.frame();
    let page = frame.pages[0].place;
    let scale = frame.zoom * PIXELS_PER_POINT;
    (
        page.left + x_pt * scale - frame.scroll.0,
        page.top + y_pt * scale - frame.scroll.1,
    )
}

/// Viewport point over byte `offset` of paragraph `para_idx` (5 pt per ASCII char from x=72).
fn char_pt(viewer: &mut Viewer, para_idx: usize, offset: usize) -> (f64, f64) {
    let x_pt = 72.0 + (offset as f64) * 5.0 + 2.5;
    let y_pt = 105.0 + (para_idx as f64) * 20.0;
    over_page0(viewer, (x_pt, y_pt))
}

/// Converts a [`Viewer`] selection `(anchor, focus)` into an [`EditorSession`] [`Selection`].
fn viewer_selection_to_session(session: &EditorSession, viewer: &Viewer) -> Selection {
    let (anchor, focus) = viewer.selection().expect("viewer produced a selection");
    let paras = session.source().paragraphs();
    let to_pos = |place: TextPlace, affinity: Affinity| {
        EditPosition::new(
            paras[place.at.paragraph],
            place.at.offset as usize,
            affinity,
        )
    };
    Selection::new(
        to_pos(anchor, Affinity::After),
        to_pos(focus, Affinity::Before),
    )
}

/// Real [`Viewer`] selection gestures tested in the matrix.
#[derive(Clone, Copy, Debug)]
enum Gesture {
    /// Double-click on `"First"` in `p0`: `(p0, 0)..(p0, 6)`.
    Word,
    /// Cmd/Ctrl-click on `"Second"` (last sentence of `p0`): `(p0, 16)..(p1, 0)`.
    Sentence,
    /// Triple-click on `p0`: `(p0, 0)..(p1, 0)`.
    Paragraph,
    /// `Shift+Down` from `(p0, 0)`: `(p0, 0)..(p1, 0)`.
    ShiftDown,
    /// `Shift+End` from `(p0, 0)`: `(p0, 0)..(p0, 32)`.
    ShiftEnd,
    /// Pointer drag from middle of `p0` to middle of `p1`: `(p0, >0)..(p1, >0)`.
    DragAcross,
    /// `Select All`: `(p0, 0)..(p2, 16)`.
    SelectAll,
}

impl Gesture {
    const ALL: [Self; 7] = [
        Self::Word,
        Self::Sentence,
        Self::Paragraph,
        Self::ShiftDown,
        Self::ShiftEnd,
        Self::DragAcross,
        Self::SelectAll,
    ];

    /// Whether this gesture genuinely selects content inside paragraph 1 (`offset > 0`).
    const fn includes_p1_for_formatting(self) -> bool {
        matches!(self, Self::DragAcross | Self::SelectAll)
    }

    /// Whether this gesture crosses the paragraph break between `p0` and `p1`.
    const fn crosses_p0_break(self) -> bool {
        matches!(
            self,
            Self::Sentence | Self::Paragraph | Self::ShiftDown | Self::DragAcross | Self::SelectAll
        )
    }

    /// Drives the real [`Viewer`] to produce the gesture's selection and returns it as a
    /// [`Selection`] for `session`.
    fn apply(self, session: &EditorSession, viewer: &mut Viewer) -> Selection {
        match self {
            Self::Word => {
                let pt = char_pt(viewer, 0, 2);
                viewer.pointer_down(pt, Unit::Word, false);
                viewer.pointer_up();
            }
            Self::Sentence => {
                let pt = char_pt(viewer, 0, 20);
                viewer.pointer_down(pt, Unit::Sentence, false);
                viewer.pointer_up();
            }
            Self::Paragraph => {
                let pt = char_pt(viewer, 0, 5);
                viewer.pointer_down(pt, Unit::Paragraph, false);
                viewer.pointer_up();
            }
            Self::ShiftDown => {
                viewer.set_selection(Some(TextRange {
                    story: TextStory::Body,
                    start: StoryOffset {
                        paragraph: 0,
                        offset: 0,
                    },
                    end: StoryOffset {
                        paragraph: 0,
                        offset: 0,
                    },
                }));
                assert!(viewer.move_caret(CaretMove::LineDown, true));
            }
            Self::ShiftEnd => {
                viewer.set_selection(Some(TextRange {
                    story: TextStory::Body,
                    start: StoryOffset {
                        paragraph: 0,
                        offset: 0,
                    },
                    end: StoryOffset {
                        paragraph: 0,
                        offset: 0,
                    },
                }));
                assert!(viewer.move_caret(CaretMove::LineEnd, true));
            }
            Self::DragAcross => {
                let start = char_pt(viewer, 0, 6);
                let end = char_pt(viewer, 1, 8);
                viewer.pointer_down(start, Unit::Grapheme, false);
                viewer.pointer_move(end.0, end.1);
                viewer.pointer_up();
            }
            Self::SelectAll => {
                viewer.select_all();
            }
        }
        viewer_selection_to_session(session, viewer)
    }
}

/// Effective formatting of paragraph `idx` at offset 0.
fn paragraph_format(session: &EditorSession, idx: usize) -> SelectionFormat {
    let node = paragraph(session, idx);
    session
        .source()
        .selection_format(EditRange::caret(EditPosition::new(
            node,
            0,
            Affinity::After,
        )))
        .unwrap()
}

/// Checks that the real [`Viewer`] produces the expected `(p1, 0)` half-open end for `Sentence`,
/// `Paragraph`, and `ShiftDown`.
#[test]
fn viewer_gestures_produce_expected_boundary_shapes() {
    let session = three_paragraph_session();
    let paras = session.source().paragraphs();
    for (gesture, expected_end_para, expected_end_zero) in [
        (Gesture::Word, 0, false),
        (Gesture::Sentence, 1, true),
        (Gesture::Paragraph, 1, true),
        (Gesture::ShiftDown, 1, true),
        (Gesture::ShiftEnd, 0, false),
        (Gesture::DragAcross, 1, false),
        (Gesture::SelectAll, 2, false),
    ] {
        let mut viewer = viewer_for(&session);
        let sel = gesture.apply(&session, &mut viewer);
        assert_eq!(sel.focus.paragraph, paras[expected_end_para], "{gesture:?}");
        assert_eq!(sel.focus.offset == 0, expected_end_zero, "{gesture:?}");
    }
}

/// Runs a formatting command on every real [`Viewer`] gesture and asserts `p1` is untouched when
/// the gesture ends at `(p1, 0)` (or inside `p0`), and IS formatted when the gesture genuinely
/// enters `p1` (`DragAcross`, `SelectAll`).
fn assert_paragraph_command_matrix(
    name: &str,
    command: impl Fn() -> EditorCommand,
    check_p0_changed: impl Fn(&SelectionFormat, &SelectionFormat),
    check_p1_changed: impl Fn(&SelectionFormat, &SelectionFormat),
) {
    for gesture in Gesture::ALL {
        let mut session = three_paragraph_session();
        let mut viewer = viewer_for(&session);
        let p0_before = paragraph_format(&session, 0);
        let p1_before = paragraph_format(&session, 1);
        let selection = gesture.apply(&session, &mut viewer);
        run(&mut session, EditorCommand::SetSelection(selection));
        run(&mut session, command());

        let p0_after = paragraph_format(&session, 0);
        let p1_after = paragraph_format(&session, 1);
        check_p0_changed(&p0_before, &p0_after);
        if gesture.includes_p1_for_formatting() {
            check_p1_changed(&p1_before, &p1_after);
        } else {
            assert_eq!(
                p1_after, p1_before,
                "{name} on {gesture:?} must NOT modify paragraph 2 when selection ends at (p2, 0)"
            );
        }
    }
}

#[test]
fn gesture_matrix_paragraph_formatting_never_touches_trailing_zero_paragraph() {
    assert_paragraph_command_matrix(
        "Align(Center)",
        || EditorCommand::Align(Alignment::Center),
        |_, after| assert_eq!(after.alignment, Some(Alignment::Center)),
        |_, after| assert_eq!(after.alignment, Some(Alignment::Center)),
    );
    assert_paragraph_command_matrix(
        "ApplyStyle(Heading(1))",
        || EditorCommand::ApplyStyle(BuiltInStyle::Heading(1)),
        |_, after| assert_eq!(after.style, Some(BuiltInStyle::Heading(1))),
        |_, after| assert_eq!(after.style, Some(BuiltInStyle::Heading(1))),
    );
    assert_paragraph_command_matrix(
        "IncreaseIndent",
        || EditorCommand::IncreaseIndent,
        |before, after| {
            assert_eq!(
                after.indent_start_twips,
                Some(before.indent_start_twips.unwrap() + 720)
            );
        },
        |before, after| {
            assert_eq!(
                after.indent_start_twips,
                Some(before.indent_start_twips.unwrap() + 720)
            );
        },
    );
    assert_paragraph_command_matrix(
        "DecreaseIndent",
        || EditorCommand::DecreaseIndent,
        |before, after| {
            assert_eq!(
                after.indent_start_twips,
                Some(before.indent_start_twips.unwrap() - 720)
            );
        },
        |before, after| {
            assert_eq!(
                after.indent_start_twips,
                Some(before.indent_start_twips.unwrap() - 720)
            );
        },
    );
    assert_paragraph_command_matrix(
        "SetIndents",
        || EditorCommand::SetIndents {
            left_twips: Some(2160),
            right_twips: None,
            first_line_twips: None,
        },
        |_, after| assert_eq!(after.indent_start_twips, Some(2160)),
        |_, after| assert_eq!(after.indent_start_twips, Some(2160)),
    );
    assert_paragraph_command_matrix(
        "SetLineSpacing(Double)",
        || EditorCommand::SetLineSpacing(LineSpacingPreset::Double),
        |before, after| assert_ne!(after.line_spacing, before.line_spacing),
        |before, after| assert_ne!(after.line_spacing, before.line_spacing),
    );
    assert_paragraph_command_matrix(
        "ToggleBulletedList",
        || EditorCommand::ToggleBulletedList,
        |_, after| assert_eq!(after.list_kind, Some(ListKind::Bulleted)),
        |_, after| assert_eq!(after.list_kind, Some(ListKind::Bulleted)),
    );
    assert_paragraph_command_matrix(
        "ToggleNumberedList",
        || EditorCommand::ToggleNumberedList,
        |_, after| assert_eq!(after.list_kind, Some(ListKind::Numbered)),
        |_, after| assert_eq!(after.list_kind, Some(ListKind::Numbered)),
    );
    assert_paragraph_command_matrix(
        "TogglePagination(KeepWithNext)",
        || EditorCommand::TogglePagination(PaginationFlag::KeepWithNext),
        |_, after| assert!(after.keep_with_next),
        |_, after| assert!(after.keep_with_next),
    );
    assert_paragraph_command_matrix(
        "ClearFormatting",
        || EditorCommand::ClearFormatting,
        |_, after| assert_eq!(after.indent_start_twips, Some(0)),
        |_, after| {
            assert_eq!(after.style, Some(BuiltInStyle::Normal));
            assert_eq!(after.indent_start_twips, Some(0));
        },
    );
}

#[test]
fn gesture_matrix_selection_format_readout_excludes_trailing_zero_paragraph() {
    for gesture in Gesture::ALL {
        let mut session = three_paragraph_session();
        let mut viewer = viewer_for(&session);
        let selection = gesture.apply(&session, &mut viewer);
        run(&mut session, EditorCommand::SetSelection(selection));
        let format = session.selection_format();

        if gesture.includes_p1_for_formatting() {
            // Spans Normal/left/plain p0 AND Heading2/right/bold p1 -> mixed.
            assert_eq!(
                format.alignment, None,
                "{gesture:?} must report mixed alignment"
            );
            assert_eq!(format.style, None, "{gesture:?} must report mixed style");
            assert_eq!(
                format.bold,
                TriState::Mixed,
                "{gesture:?} must report mixed bold"
            );
        } else {
            // Ends inside p0 or at (p1, 0): must report p0's exact formatting with zero bleed from p1.
            assert_eq!(
                format.alignment,
                Some(Alignment::Start),
                "{gesture:?} must report p0 alignment"
            );
            assert_eq!(
                format.style,
                Some(BuiltInStyle::Normal),
                "{gesture:?} must report p0 style"
            );
            assert_eq!(
                format.indent_start_twips,
                Some(720),
                "{gesture:?} must report p0 indent"
            );
            assert_eq!(
                format.bold,
                TriState::Off,
                "{gesture:?} must report p0 bold state"
            );
        }
    }
}

#[test]
fn gesture_matrix_toggle_bold_and_delete_selection_respect_boundary() {
    // 1. ToggleBold across all gestures: p1 must keep its formatting untouched when ending at (p1, 0).
    for gesture in Gesture::ALL {
        let mut session = three_paragraph_session();
        let mut viewer = viewer_for(&session);
        let p1_before = paragraph_format(&session, 1);
        let selection = gesture.apply(&session, &mut viewer);
        run(&mut session, EditorCommand::SetSelection(selection));
        run(&mut session, EditorCommand::ToggleBold);

        if !gesture.includes_p1_for_formatting() {
            assert_eq!(
                paragraph_format(&session, 1),
                p1_before,
                "ToggleBold on {gesture:?} must not touch p1"
            );
        }
    }

    // 2. DeleteSelection: gestures ending at (p1, 0) DO cross the paragraph break and remove it.
    for gesture in Gesture::ALL {
        let mut session = three_paragraph_session();
        let mut viewer = viewer_for(&session);
        let selection = gesture.apply(&session, &mut viewer);
        run(&mut session, EditorCommand::SetSelection(selection));
        run(&mut session, EditorCommand::DeleteSelection);

        let count = session.source().paragraphs().len();
        if gesture.crosses_p0_break() {
            assert!(
                count < 3,
                "DeleteSelection on {gesture:?} must cross and remove the paragraph break (count={count})"
            );
        } else {
            assert_eq!(
                count,
                3,
                "DeleteSelection on {gesture:?} stays inside p0 (text={:?})",
                text(&session)
            );
        }
    }
}

#[test]
fn triple_click_copy_remove_link_and_locked_next_paragraph_respect_boundary() {
    // 1. Copy on triple-click (p0, 0)..(p1, 0) must NOT copy p1's Heading2 / right alignment.
    let mut session = three_paragraph_session();
    let mut viewer = viewer_for(&session);
    let sel = Gesture::Paragraph.apply(&session, &mut viewer);
    run(&mut session, EditorCommand::SetSelection(sel));
    let copied = session.source().copy(session.selection_range()).unwrap();
    assert_eq!(copied.plain_text, format!("{P0}\n"));
    assert!(
        !copied.ooxml.contains("Heading2") && !copied.ooxml.contains(r#"w:val="right""#),
        "copying triple-clicked p0 must not carry p1's Heading2/right pPr: {}",
        copied.ooxml
    );

    // 2. RemoveLink on triple-click (p0, 0)..(p1, 0) must NOT strip a hyperlink at the start of p1.
    let link_body = concat!(
        r"<w:p><w:r><w:t>First paragraph.</w:t></w:r></w:p>",
        r#"<w:p><w:hyperlink w:anchor="top"><w:r><w:t>Second link</w:t></w:r></w:hyperlink></w:p>"#,
    );
    let mut link_session = EditorSession::from_docx_bytes(&package(link_body, &[])).unwrap();
    let mut link_viewer = viewer_for(&link_session);
    let sel = Gesture::Paragraph.apply(&link_session, &mut link_viewer);
    run(&mut link_session, EditorCommand::SetSelection(sel));
    run(&mut link_session, EditorCommand::RemoveLink);
    let p1 = paragraph(&link_session, 1);
    let p1_fmt = link_session
        .source()
        .selection_format(EditRange::caret(EditPosition::new(p1, 0, Affinity::After)))
        .unwrap();
    assert!(
        p1_fmt.active_link_url.is_some(),
        "RemoveLink on triple-clicked p0 must preserve hyperlink at start of p1"
    );

    // 3. Formatting triple-clicked p0 when p1 is inside a locked SDT must succeed cleanly.
    let locked_body = concat!(
        r"<w:p><w:r><w:t>Unlocked first.</w:t></w:r></w:p>",
        r#"<w:sdt><w:sdtPr><w:lock w:val="sdtContentLocked"/></w:sdtPr>"#,
        r"<w:sdtContent><w:p><w:r><w:t>Locked second.</w:t></w:r></w:p></w:sdtContent></w:sdt>",
    );
    let mut locked_session = EditorSession::from_docx_bytes(&package(locked_body, &[])).unwrap();
    let mut locked_viewer = viewer_for(&locked_session);
    let sel = Gesture::Paragraph.apply(&locked_session, &mut locked_viewer);
    run(&mut locked_session, EditorCommand::SetSelection(sel));
    run(&mut locked_session, EditorCommand::Align(Alignment::Center));
    run(&mut locked_session, EditorCommand::ToggleBold);
    assert_eq!(
        paragraph_format(&locked_session, 0).alignment,
        Some(Alignment::Center)
    );
    assert_eq!(paragraph_format(&locked_session, 0).bold, TriState::On);
}
