//! The clipboard and Find and Replace: copy changes nothing, cut and paste are one step each,
//! plain text takes the formatting that the caret holds, and Replace All is one step.

use f_office::transaction::{FindQuery, Fragment};

use super::*;

/// The fragment of a `Copy` or a `Cut`.
fn copied(outcome: CommandOutcome) -> (Fragment, bool) {
    match outcome {
        CommandOutcome::Clipboard { payload, mutated } => (payload, mutated),
        other => panic!("{other:?}"),
    }
}

#[test]
fn copy_changes_nothing_and_cut_is_one_step() {
    let mut session =
        session_of(r#"<w:p><w:r><w:t xml:space="preserve">cut this</w:t></w:r></w:p>"#);
    select(&mut session, 0, 4, 4);
    assert_eq!(
        run(&mut session, EditorCommand::Copy),
        CommandOutcome::NoOp,
        "nothing to copy at a caret"
    );
    select(&mut session, 0, 0, 3);
    let (fragment, mutated) = copied(run(&mut session, EditorCommand::Copy));
    assert_eq!((fragment.plain_text.as_str(), mutated), ("cut", false));
    assert!(!session.can_undo());
    let (fragment, mutated) = copied(run(&mut session, EditorCommand::Cut));
    assert_eq!((fragment.plain_text.as_str(), mutated), ("cut", true));
    assert_eq!(text(&session), " this");
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "cut this");
}

#[test]
fn a_copied_fragment_pastes_with_its_formatting() {
    let mut session = session_of(concat!(
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>end</w:t></w:r></w:p>",
    ));
    select(&mut session, 0, 0, 4);
    let (fragment, _) = copied(run(&mut session, EditorCommand::Copy));
    select(&mut session, 1, 3, 3);
    run(&mut session, EditorCommand::Paste(fragment.clone()));
    assert_eq!(text(&session), "Bold\nendBold");
    assert_eq!(bold(&mut session, 1, 3, 7), TriState::On);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "Bold\nend");
    select(&mut session, 1, 3, 3);
    run(&mut session, EditorCommand::PasteTextOnly(fragment));
    assert_eq!(text(&session), "Bold\nendBold");
    assert_eq!(bold(&mut session, 1, 3, 7), TriState::Off, "text only");
}

#[test]
fn plain_text_pasted_at_a_caret_that_holds_bold_is_bold_on_every_line() {
    let mut session = EditorSession::blank().unwrap();
    run(&mut session, EditorCommand::ToggleBold);
    type_text(&mut session, "Head ");
    run(&mut session, EditorCommand::ToggleItalic);
    run(
        &mut session,
        EditorCommand::PasteTextOnly(Fragment::plain("line1\nline2\r\nline3")),
    );
    assert_eq!(text(&session), "Head line1\nline2\nline3");
    for (index, end) in [(0, 10), (1, 5), (2, 5)] {
        assert_eq!(
            bold(&mut session, index, 0, end),
            TriState::On,
            "line {index}"
        );
    }
    select(&mut session, 2, 0, 5);
    assert_eq!(session.selection_format().italic, TriState::On);
}

#[test]
fn find_selects_the_first_match_after_the_caret_and_steps_around() {
    let mut session = session_of(concat!(
        "<w:p><w:r><w:t>one cat</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>two cat three cat</w:t></w:r></w:p>",
    ));
    select(&mut session, 1, 5, 5);
    run(
        &mut session,
        EditorCommand::SetFindQuery(FindQuery::new("cat".to_owned())),
    );
    assert_eq!(session.find_matches().len(), 3);
    assert_eq!(session.current_match_index(), Some(2), "after the caret");
    run(&mut session, EditorCommand::FindNext);
    assert_eq!(session.current_match_index(), Some(0), "wraps around");
    run(&mut session, EditorCommand::FindPrevious);
    assert_eq!(session.current_match_index(), Some(2));
    assert_eq!(
        session.source().plain_text(Some(session.selection_range())),
        "cat"
    );
    run(&mut session, EditorCommand::OpenReplace);
    run(&mut session, EditorCommand::CloseFind);
    assert_eq!(session.find_matches(), []);
    assert_eq!(session.view_state().active_dialog, None);
}

#[test]
fn replace_takes_the_current_match_and_selects_the_next() {
    let mut session = session_of("<w:p><w:r><w:t>a cat and a cat</w:t></w:r></w:p>");
    run(
        &mut session,
        EditorCommand::SetFindQuery(FindQuery::new("cat".to_owned())),
    );
    run(
        &mut session,
        EditorCommand::ReplaceCurrent("dog".to_owned()),
    );
    assert_eq!(text(&session), "a dog and a cat");
    assert_eq!(
        (session.find_matches().len(), session.current_match_index()),
        (1, Some(0))
    );
    assert_eq!(
        session.source().plain_text(Some(session.selection_range())),
        "cat"
    );
}

#[test]
fn replace_keeps_the_matches_that_a_new_find_gives() {
    let mut session = session_of(concat!(
        "<w:p><w:r><w:t>a cat</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>cat and cat</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>no cat</w:t></w:r></w:p>",
    ));
    let query = FindQuery::new("cat".to_owned());
    run(&mut session, EditorCommand::SetFindQuery(query.clone()));
    run(&mut session, EditorCommand::FindNext);
    run(
        &mut session,
        EditorCommand::ReplaceCurrent("cat cat".to_owned()),
    );
    assert_eq!(text(&session), "a cat\ncat cat and cat\nno cat");
    assert_eq!(
        session.find_matches(),
        session.source().find(&query, None).as_slice(),
        "the matches of the changed paragraph come back in the order of the body"
    );
    assert_eq!(session.find_matches().len(), 5);
}

#[test]
fn replace_all_is_one_step_and_counts_the_matches() {
    let mut session = session_of(concat!(
        "<w:p><w:r><w:t>one cat</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>cat cat</w:t></w:r></w:p>",
    ));
    let p1 = paragraph(&session, 1);
    let caret_p1 = place(&session, 1, 3);
    run(
        &mut session,
        EditorCommand::SetSelection(Selection::caret(caret_p1)),
    );
    run(
        &mut session,
        EditorCommand::SetFindQuery(FindQuery::new("cat".to_owned())),
    );
    assert_eq!(
        run(&mut session, EditorCommand::ReplaceAll("lion".to_owned())),
        CommandOutcome::Replaced { count: 3 }
    );
    assert_eq!(text(&session), "one lion\nlion lion");
    assert_eq!(session.source().word_count(None).words, 4);
    assert_eq!(
        session.selection().focus.paragraph,
        p1,
        "ReplaceAll keeps the caret in its current paragraph instead of jumping to doc start"
    );
    run(&mut session, EditorCommand::Undo);
    assert_eq!(text(&session), "one cat\ncat cat");
    assert_eq!(
        run(&mut session, EditorCommand::ReplaceAll("lion".to_owned())),
        CommandOutcome::Replaced { count: 3 }
    );
    run(
        &mut session,
        EditorCommand::SetFindQuery(FindQuery::new("tiger".to_owned())),
    );
    assert_eq!(
        run(&mut session, EditorCommand::ReplaceAll("x".to_owned())),
        CommandOutcome::Replaced { count: 0 }
    );
}
