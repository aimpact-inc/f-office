//! Tests of the editor session on the source of a document: each command is one transaction of
//! the source, whose history gives undo and redo, and the session keeps its selection, the
//! formatting held for typed text, the composition, Format Painter and Find in step with it.
//! Also the host contracts and the view settings, which change no document.

use f_office::edit::{EditOptions, Operation, Payload, Verb};
use f_office::transaction::{Affinity, EditPosition, NodeKey, TriState};
use f_office::{BlankDocument, ParagraphFormat, blank_document};

use super::*;

mod clipboard_and_find;
mod format;
mod insert;
mod selection_boundaries;
mod text;

/// A DOCX file of the blank document with the body `body`, one section of US Letter, and each
/// part of `parts` added or put in place of the blank document's part of its name.
fn package(body: &str, parts: &[(Verb, &str, &str)]) -> Vec<u8> {
    let blank = blank_document(&BlankDocument::default()).unwrap();
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let operation = |verb, name: &str, xml: &str| {
        let mut operation = Operation::new(verb);
        operation.part = Some(name.to_owned());
        operation.payload = Some(Payload::Value(xml.to_owned()));
        operation
    };
    let mut operations = vec![operation(Verb::Replace, "word/document.xml", &document)];
    operations.extend(
        parts
            .iter()
            .map(|(verb, name, xml)| operation(*verb, name, xml)),
    );
    f_office::edit::apply(
        &blank,
        &[],
        &operations,
        f_office::Target::default(),
        &EditOptions::default(),
    )
    .unwrap()
    .value
    .docx
}

/// A session on the blank document with the body `body`.
fn session_of(body: &str) -> EditorSession {
    EditorSession::from_docx_bytes(&package(body, &[])).unwrap()
}

/// Runs `command` and asserts that the session took it.
fn run(session: &mut EditorSession, command: EditorCommand) -> CommandOutcome {
    let shown = format!("{command:?}");
    session
        .dispatch(command)
        .unwrap_or_else(|refusal| panic!("{shown} was refused: {refusal}"))
}

/// Types `text` at the selection.
fn type_text(session: &mut EditorSession, text: &str) {
    run(session, EditorCommand::InsertText(text.to_owned()));
}

/// The text of the body, each paragraph after a line feed from the one before.
fn text(session: &EditorSession) -> String {
    session.source().plain_text(None)
}

/// The body's paragraph `index`, in reading order.
fn paragraph(session: &EditorSession, index: usize) -> NodeKey {
    session.source().paragraphs()[index]
}

/// The place `offset` of the body's paragraph `index`, on the side that typed text there joins.
fn place(session: &EditorSession, index: usize, offset: usize) -> EditPosition {
    let affinity = if offset == 0 {
        Affinity::After
    } else {
        Affinity::Before
    };
    EditPosition::new(paragraph(session, index), offset, affinity)
}

/// Selects `from..to` of the body's paragraph `index`, or puts the caret there when they are
/// one place.
fn select(session: &mut EditorSession, index: usize, from: usize, to: usize) {
    let selection = if from == to {
        Selection::caret(place(session, index, from))
    } else {
        Selection::new(
            EditPosition::new(paragraph(session, index), from, Affinity::After),
            EditPosition::new(paragraph(session, index), to, Affinity::Before),
        )
    };
    run(session, EditorCommand::SetSelection(selection));
}

/// The markup of the main part of the current version.
fn main_xml(session: &EditorSession) -> String {
    String::from_utf8(session.source().main().to_bytes()).unwrap()
}

/// The text of the part `name` of the current version, as the last transaction that changed
/// it left it.
fn part_xml(session: &EditorSession, name: &str) -> Option<String> {
    session
        .source()
        .changed_parts()
        .into_iter()
        .find(|part| part.name == name)
        .map(|part| String::from_utf8(part.bytes.to_vec()).unwrap())
}

/// The formats of the paragraphs that the reader reads from the saved file, in the order of
/// the document.
fn formats(session: &EditorSession) -> Vec<ParagraphFormat> {
    let docx = session.to_docx_bytes().unwrap();
    f_office::block_formats(&docx, &f_office::Options::default())
        .unwrap()
        .blocks
        .into_iter()
        .filter_map(|block| match block.format {
            f_office::BlockFormat::Paragraph(format) => Some(*format),
            _ => None,
        })
        .collect()
}

/// Whether the text of `from..to` of the body's paragraph `index` is bold.
fn bold(session: &mut EditorSession, index: usize, from: usize, to: usize) -> TriState {
    select(session, index, from, to);
    session.selection_format().bold
}

#[test]
fn a_saved_session_opens_again_with_its_text() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "one");
    run(&mut session, EditorCommand::SplitParagraph);
    type_text(&mut session, "two");
    let reopened = EditorSession::from_docx_bytes(&session.to_docx_bytes().unwrap()).unwrap();
    assert_eq!(text(&reopened), "one\ntwo");
}

#[test]
fn a_command_of_another_revision_is_refused_and_changes_nothing() {
    let mut session = EditorSession::blank().unwrap();
    type_text(&mut session, "draft");
    let revision = session.revision();
    let refusal = session
        .dispatch_with_revision(revision + 1, EditorCommand::InsertText("x".to_owned()))
        .unwrap_err();
    assert_eq!(
        refusal,
        EditRefusal::RevisionMismatch {
            expected: revision + 1,
            actual: revision
        }
    );
    assert_eq!(session.last_refusal(), Some(&refusal));
    assert_eq!(text(&session), "draft");
    assert_eq!(session.revision(), revision);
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
    let outcome = run(
        &mut session,
        EditorCommand::SetMeasurementUnit(MeasurementUnit::Millimeters),
    );
    assert_eq!(outcome, CommandOutcome::ViewUpdated);
    assert_eq!(session.view_state().unit, MeasurementUnit::Millimeters);
    assert_eq!(session.revision(), revision, "no edit of the document");
    assert!(!session.can_undo(), "no undo step");
}

/// Runs each command of `steps` in turn and asserts whether the view scrolls to the selection's
/// focus after it.
fn assert_scrolls(session: &mut EditorSession, steps: Vec<(EditorCommand, bool, &str)>) {
    for (command, scrolls, what) in steps {
        run(session, command);
        assert_eq!(session.focus_scroll(), scrolls, "{what}");
    }
}

/// A session of two paragraphs.
fn two_paragraphs() -> EditorSession {
    session_of(concat!(
        "<w:p><w:r><w:t>one</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>two</w:t></w:r></w:p>",
    ))
}

/// The command that puts the caret at `offset` of the body's paragraph `index`.
fn caret_at(session: &EditorSession, index: usize, offset: usize) -> EditorCommand {
    EditorCommand::SetSelection(Selection::caret(place(session, index, offset)))
}

#[test]
fn the_view_scrolls_to_the_focus_after_a_move_or_an_edit_of_the_content() {
    let mut session = two_paragraphs();
    let steps = vec![
        (caret_at(&session, 0, 1), true, "a move of the caret"),
        (
            EditorCommand::InsertText("x".to_owned()),
            true,
            "typed text",
        ),
        (
            EditorCommand::DeleteForward,
            true,
            "Delete, which leaves the caret",
        ),
        (
            caret_at(&session, 0, 3),
            true,
            "a move to the paragraph's end",
        ),
        (
            EditorCommand::DeleteForward,
            true,
            "a join of two paragraphs",
        ),
        // A user who scrolled away sees what the undo and the redo of an edit at the caret
        // changed, although the caret stays.
        (EditorCommand::Undo, true, "the undo of the join"),
        (EditorCommand::Redo, true, "the redo of the join"),
    ];
    assert_scrolls(&mut session, steps);
    assert_eq!(text(&session), "oxetwo");
}

#[test]
fn select_all_and_a_change_of_the_look_keep_the_view() {
    let mut session = two_paragraphs();
    let steps = vec![
        (EditorCommand::SelectAll, false, "Select All"),
        (
            EditorCommand::ToggleBold,
            false,
            "a bold of the whole document",
        ),
        (EditorCommand::Undo, false, "the undo of the bold"),
        (EditorCommand::Redo, false, "the redo of the bold"),
        (caret_at(&session, 0, 2), true, "a move of the caret"),
        // A bold at a caret inside a word changes the look of the word only.
        (
            EditorCommand::ToggleBold,
            false,
            "a bold at a caret in a word",
        ),
    ];
    assert_scrolls(&mut session, steps);
    assert!(session.dispatch(EditorCommand::Redo).is_err());
    assert!(!session.focus_scroll(), "a refused command");
    assert_eq!(
        bold(&mut session, 0, 0, 3),
        TriState::Off,
        "the word is bold no more"
    );
}
