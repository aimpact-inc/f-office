//! The formatting commands take the cascade of the layout: the document defaults, the table
//! style and its regions, the paragraph style, the list level, the character style, the theme
//! fonts of each script and the direct formatting. A character format writes only direct
//! formatting, an explicit `false` where the text inherits the property; clearing the direct
//! formatting gives the inherited value back; Format Painter copies the own style and direct
//! formatting of the source, never the values that they resolve to.

use f_office::transaction::{BuiltInStyle, ListKind, TabStopKind};
use f_office::{Alignment, LineSpacing};

use super::*;

const THEME: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office">"#,
    r#"<a:themeElements><a:clrScheme name="Office">"#,
    r#"<a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>"#,
    r#"<a:dk2><a:srgbClr val="1F497D"/></a:dk2><a:lt2><a:srgbClr val="EEECE1"/></a:lt2>"#,
    r#"<a:accent1><a:srgbClr val="4F81BD"/></a:accent1><a:accent2><a:srgbClr val="C0504D"/></a:accent2>"#,
    r#"<a:accent3><a:srgbClr val="9BBB59"/></a:accent3><a:accent4><a:srgbClr val="8064A2"/></a:accent4>"#,
    r#"<a:accent5><a:srgbClr val="4BACC6"/></a:accent5><a:accent6><a:srgbClr val="F79646"/></a:accent6>"#,
    r#"<a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink>"#,
    r#"</a:clrScheme><a:fontScheme name="Office">"#,
    r#"<a:majorFont><a:latin typeface="Cambria"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont>"#,
    r#"<a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/>"#,
    r#"<a:font script="Jpan" typeface="Yu Mincho"/><a:font script="Arab" typeface="Times New Roman"/>"#,
    r#"<a:font script="Viet" typeface="Arial"/></a:minorFont>"#,
    r#"</a:fontScheme><a:fmtScheme name="Office"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme>"#,
    r#"</a:themeElements></a:theme>"#,
);

/// Theme fonts for every script slot, a bold heading, a character style with italic, and a
/// default table style whose regions of odd rows are bold and whose paragraphs have no space
/// after, where `Normal` has some.
const STYLES: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi" w:eastAsiaTheme="minorEastAsia" w:cstheme="minorBidi"/><w:sz w:val="22"/></w:rPr></w:rPrDefault>"#,
    r#"<w:pPrDefault><w:pPr><w:spacing w:after="160"/></w:pPr></w:pPrDefault></w:docDefaults>"#,
    r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/></w:pPr><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/><w:b/><w:sz w:val="32"/></w:rPr></w:style>"#,
    r#"<w:style w:type="character" w:styleId="Emphasis"><w:name w:val="Emphasis"/><w:rPr><w:i/></w:rPr></w:style>"#,
    r#"<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/>"#,
    r#"<w:pPr><w:spacing w:after="0"/></w:pPr>"#,
    r#"<w:tblStylePr w:type="band1Horz"><w:rPr><w:b/></w:rPr></w:tblStylePr></w:style>"#,
    r#"</w:styles>"#,
);

/// The theme font languages: Vietnamese for Latin text, whose theme font is the theme's font
/// for its script; Japanese and Arabic for the East Asian and complex script slots.
const SETTINGS: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#,
    r#"<w:themeFontLang w:val="vi-VN" w:eastAsia="ja-JP" w:bidi="ar-SA"/>"#,
    r#"</w:settings>"#,
);

const NUMBERING: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>"#,
    r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
    r#"</w:numbering>"#,
);

const RELS: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
    r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>"#,
    r#"<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable" Target="fontTable.xml"/>"#,
    r#"<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>"#,
    r#"<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>"#,
    r#"</Relationships>"#,
);

/// A session on a document with the theme, the styles, the settings and the list above, and
/// the body `body`.
fn styled(body: &str) -> EditorSession {
    let docx = package(
        body,
        &[
            (Verb::Add, "word/theme/theme1.xml", THEME),
            (Verb::Replace, "word/_rels/document.xml.rels", RELS),
            (Verb::Replace, "word/styles.xml", STYLES),
            (Verb::Replace, "word/settings.xml", SETTINGS),
            (Verb::Replace, "word/numbering.xml", NUMBERING),
        ],
    );
    EditorSession::from_docx_bytes(&docx).unwrap()
}

/// The markup of the body's top-level paragraph `index`, in a body of paragraphs alone.
fn paragraph_xml(session: &EditorSession, index: usize) -> String {
    let xml = main_xml(session);
    let body = xml.split_once("<w:body>").unwrap().1;
    body.split("</w:p>").nth(index).unwrap().to_owned()
}

#[test]
fn inherited_bold_toggles_off_as_explicit_false_and_clearing_gives_it_back() {
    let mut session = styled(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter</w:t></w:r></w:p>"#,
    );
    select(&mut session, 0, 0, 7);
    let heading = session.selection_format();
    assert_eq!(
        (
            heading.style,
            heading.bold,
            heading.font_family.as_deref(),
            heading.font_size_half_pt,
            heading.keep_with_next
        ),
        (
            Some(BuiltInStyle::Heading(1)),
            TriState::On,
            Some("Cambria"),
            Some(32),
            true
        )
    );
    run(&mut session, EditorCommand::ToggleBold);
    assert_eq!(session.selection_format().bold, TriState::Off);
    let xml = paragraph_xml(&session, 0);
    assert!(xml.contains(r#"<w:b w:val="0"/>"#), "{xml}");
    run(&mut session, EditorCommand::ResetCharacterFormatting);
    assert_eq!(session.selection_format().bold, TriState::On);
    let xml = paragraph_xml(&session, 0);
    assert!(!xml.contains("<w:b"), "{xml}");
    assert!(xml.contains(r#"<w:pStyle w:val="Heading1"/>"#), "{xml}");
}

#[test]
fn a_character_style_gives_italic_and_an_explicit_false_overrides_inherited_values() {
    let mut session = styled(concat!(
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="Emphasis"/></w:rPr><w:t>Styled</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="Emphasis"/><w:i w:val="0"/></w:rPr><w:t>Upright</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b w:val="0"/></w:rPr><w:t>Light</w:t></w:r></w:p>"#,
    ));
    select(&mut session, 0, 0, 6);
    assert_eq!(session.selection_format().italic, TriState::On);
    run(&mut session, EditorCommand::ToggleItalic);
    assert_eq!(session.selection_format().italic, TriState::Off);
    let xml = paragraph_xml(&session, 0);
    assert!(xml.contains(r#"<w:rStyle w:val="Emphasis"/>"#), "{xml}");
    assert!(xml.contains(r#"<w:i w:val="0"/>"#), "{xml}");
    select(&mut session, 1, 0, 7);
    assert_eq!(session.selection_format().italic, TriState::Off);
    select(&mut session, 2, 0, 5);
    let light = session.selection_format();
    assert_eq!(
        (light.bold, light.font_size_half_pt),
        (TriState::Off, Some(32))
    );
}

#[test]
fn the_table_style_and_its_regions_format_the_cells_as_the_reader_reads_them() {
    let cell = |text: &str| format!("<w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>");
    let mut session = styled(&format!(
        concat!(
            "<w:p><w:r><w:t>Before</w:t></w:r></w:p>",
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblLook w:firstRow="0" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="4680"/><w:gridCol w:w="4680"/></w:tblGrid>"#,
            "<w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>",
            "<w:p/>",
        ),
        cell("a"),
        cell("b"),
        cell("c"),
        cell("d")
    ));
    let format_of = |session: &mut EditorSession, index: usize| {
        select(session, index, 0, 0);
        session.selection_format()
    };
    // The odd rows take the bold of their region, the even rows do not.
    let rows: Vec<TriState> = [1, 3]
        .into_iter()
        .map(|index| format_of(&mut session, index).bold)
        .collect();
    assert_eq!(rows, [TriState::On, TriState::Off]);
    // The reader of the saved file gives the cells the same formatting.
    let read = formats(&session);
    for (index, read) in read.iter().enumerate().skip(1).take(4) {
        let in_editor = format_of(&mut session, index);
        let after = match read.look.after {
            f_office::Spacing::Length(length) => {
                Some(u32::try_from(length.units() / f_office::Length::UNITS_PER_TWIP).unwrap())
            }
            _ => None,
        };
        assert_eq!(
            (in_editor.bold == TriState::On, in_editor.space_after_twips),
            (read.font.bold, after),
            "cell {index}"
        );
    }
}

#[test]
fn theme_fonts_resolve_by_the_language_of_each_script_slot() {
    let mut session = styled(concat!(
        r#"<w:p><w:r><w:t>Plain</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Lost Font" w:hAnsi="Lost Font"/></w:rPr><w:t>Named</w:t></w:r></w:p>"#,
    ));
    select(&mut session, 0, 0, 5);
    let plain = session.selection_format();
    assert_eq!(
        (
            plain.font_family.as_deref(),
            plain.east_asian_font_family.as_deref(),
            plain.complex_font_family.as_deref(),
        ),
        (Some("Arial"), Some("Yu Mincho"), Some("Times New Roman"))
    );
    // The font that the document asks for, also where the host lacks it.
    select(&mut session, 1, 0, 5);
    assert_eq!(
        session.selection_format().font_family.as_deref(),
        Some("Lost Font")
    );
    assert_eq!(
        formats(&session)
            .iter()
            .map(|format| format.spans.first().and_then(|span| span.font.name.clone()))
            .collect::<Vec<_>>(),
        [Some("Arial".to_owned()), Some("Lost Font".to_owned())]
    );
}

#[test]
fn a_mixed_selection_shows_mixed_toggles_and_no_font() {
    let mut session = styled(concat!(
        r#"<w:p><w:r><w:rPr><w:b/><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/></w:rPr><w:t>One</w:t></w:r>"#,
        r#"<w:r><w:t xml:space="preserve"> two</w:t></w:r></w:p>"#,
    ));
    select(&mut session, 0, 0, 7);
    let mixed = session.selection_format();
    assert_eq!((mixed.bold, mixed.font_family), (TriState::Mixed, None));
    select(&mut session, 0, 0, 3);
    let one = session.selection_format();
    assert_eq!(
        (one.bold, one.font_family.as_deref()),
        (TriState::On, Some("Georgia"))
    );
}

#[test]
fn format_painter_copies_the_own_style_theme_fonts_and_list_of_the_source() {
    let mut session = styled(concat!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#,
        r#"<w:r><w:rPr><w:rStyle w:val="Emphasis"/><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/></w:rPr><w:t>Source</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Target</w:t></w:r></w:p>"#,
    ));
    select(&mut session, 0, 0, 6);
    let source = session.selection_format();
    run(&mut session, EditorCommand::CopyFormatting);
    select(&mut session, 1, 0, 6);
    run(&mut session, EditorCommand::PasteFormatting);
    let target = session.selection_format();
    assert_eq!(
        (
            target.italic,
            target.font_family.as_deref(),
            target.list_kind,
            target.indent_start_twips,
        ),
        (
            source.italic,
            source.font_family.as_deref(),
            source.list_kind,
            source.indent_start_twips,
        )
    );
    let xml = paragraph_xml(&session, 1);
    for kept in [
        r#"<w:rStyle w:val="Emphasis"/>"#,
        r#"w:asciiTheme="majorHAnsi""#,
        r#"<w:numId w:val="1"/>"#,
    ] {
        assert!(xml.contains(kept), "{kept} in {xml}");
    }
    // Inherited values stay inherited: no explicit false, no italic of the style written as
    // direct formatting, and no theme font written as the name that it stands for.
    for absent in [
        "<w:b",
        "<w:i/>",
        "<w:i ",
        "<w:u ",
        "<w:strike",
        "<w:vertAlign",
        "<w:sz",
        "Cambria",
    ] {
        assert!(!xml.contains(absent), "{absent} in {xml}");
    }
}

#[test]
fn a_format_given_at_the_caret_keeps_the_formatting_of_the_text_before_it() {
    let mut session = styled(
        r#"<w:p><w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">Lean </w:t></w:r></w:p>"#,
    );
    select(&mut session, 0, 5, 5);
    run(&mut session, EditorCommand::ToggleBold);
    let caret = session.selection_format();
    assert_eq!((caret.bold, caret.italic), (TriState::On, TriState::On));
    assert!(!session.can_undo(), "the caret holds the format, no edit");
    type_text(&mut session, "x");
    select(&mut session, 0, 5, 6);
    let typed = session.selection_format();
    assert_eq!((typed.bold, typed.italic), (TriState::On, TriState::On));
}

#[test]
fn a_format_at_a_caret_inside_a_word_formats_the_word() {
    let mut session =
        session_of(r#"<w:p><w:r><w:t xml:space="preserve">hello world</w:t></w:r></w:p>"#);
    select(&mut session, 0, 2, 2);
    run(&mut session, EditorCommand::ToggleBold);
    assert_eq!(bold(&mut session, 0, 0, 5), TriState::On);
    assert_eq!(bold(&mut session, 0, 5, 11), TriState::Off);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(bold(&mut session, 0, 0, 5), TriState::Off);
}

#[test]
fn bold_italic_and_size_also_set_their_complex_script_values() {
    let mut session = session_of("<w:p><w:r><w:t>Text</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 4);
    run(&mut session, EditorCommand::ToggleBold);
    run(&mut session, EditorCommand::ToggleItalic);
    run(&mut session, EditorCommand::SetFontSize(28));
    let xml = main_xml(&session);
    for written in [
        "<w:b/>",
        "<w:bCs/>",
        "<w:i/>",
        "<w:iCs/>",
        r#"<w:sz w:val="28"/>"#,
        r#"<w:szCs w:val="28"/>"#,
    ] {
        assert!(xml.contains(written), "{written} in {xml}");
    }
}

#[test]
fn the_font_size_steps_along_the_ladder_and_by_one_point() {
    let mut session = session_of("<w:p><w:r><w:t>Text</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 4);
    let size = |session: &EditorSession| session.selection_format().font_size_half_pt;
    assert_eq!(size(&session), Some(22));
    run(&mut session, EditorCommand::GrowFont);
    assert_eq!(size(&session), Some(24));
    run(&mut session, EditorCommand::GrowFontOnePoint);
    assert_eq!(size(&session), Some(26));
    run(&mut session, EditorCommand::ShrinkFont);
    assert_eq!(size(&session), Some(24));
    run(&mut session, EditorCommand::SetFontSize(3_276));
    run(&mut session, EditorCommand::GrowFont);
    assert_eq!(size(&session), Some(3_276), "no size beyond Word's largest");
    assert!(matches!(
        session.dispatch(EditorCommand::SetFontSize(1)),
        Err(EditRefusal::InvalidArgument(_))
    ));
}

#[test]
fn color_and_highlight_set_and_clear() {
    let mut session = session_of("<w:p><w:r><w:t>Text</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 4);
    run(
        &mut session,
        EditorCommand::SetTextColor(Some("#cc0000".to_owned())),
    );
    assert_eq!(
        session.selection_format().text_color_hex.as_deref(),
        Some("CC0000")
    );
    run(&mut session, EditorCommand::SetTextColor(None));
    assert_eq!(session.selection_format().text_color_hex, None);
    run(
        &mut session,
        EditorCommand::SetHighlight(Some(f_office::HighlightColor::Yellow)),
    );
    assert_eq!(
        session.selection_format().highlight,
        Some(f_office::HighlightColor::Yellow)
    );
}

#[test]
fn clear_formatting_takes_the_direct_formatting_and_the_style_away() {
    let mut session = styled(concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:jc w:val="center"/></w:pPr>"#,
        r#"<w:r><w:rPr><w:i/><w:color w:val="FF0000"/></w:rPr><w:t>Loud</w:t></w:r></w:p>"#,
    ));
    select(&mut session, 0, 0, 4);
    run(&mut session, EditorCommand::ClearFormatting);
    let format = session.selection_format();
    assert_eq!(
        (
            format.style,
            format.italic,
            format.text_color_hex,
            format.alignment
        ),
        (
            Some(BuiltInStyle::Normal),
            TriState::Off,
            None,
            Some(Alignment::Start)
        )
    );
    run(&mut session, EditorCommand::Undo);
    assert_eq!(session.selection_format().italic, TriState::On);
}

/// A session on a centered paragraph of bold, italic, red text and a plain one after it.
fn painter_session() -> EditorSession {
    session_of(concat!(
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/><w:i/><w:color w:val="CC0000"/></w:rPr><w:t>Styled heading</w:t></w:r></w:p>"#,
        "<w:p><w:r><w:t>Plain target</w:t></w:r></w:p>",
    ))
}

#[test]
fn format_painter_arms_and_cancels_without_an_edit() {
    let mut session = painter_session();
    assert_eq!(
        session.dispatch(EditorCommand::PasteFormatting),
        Ok(CommandOutcome::NoOp)
    );
    select(&mut session, 0, 2, 2);
    run(&mut session, EditorCommand::TogglePaintFormat);
    assert!(session.has_copied_formatting() && session.is_paint_format_active());
    let revision = session.revision();
    run(&mut session, EditorCommand::CancelPaintFormat);
    assert!(!session.is_paint_format_active());
    assert_eq!(session.revision(), revision);
}

#[test]
fn format_painter_paints_the_word_and_the_paragraph_in_one_step() {
    let mut session = painter_session();
    select(&mut session, 0, 2, 2);
    run(&mut session, EditorCommand::TogglePaintFormat);
    select(&mut session, 1, 8, 8);
    run(&mut session, EditorCommand::PasteFormatting);
    assert!(!session.is_paint_format_active());
    select(&mut session, 1, 6, 12);
    let painted = session.selection_format();
    assert_eq!(
        (
            painted.bold,
            painted.italic,
            painted.text_color_hex.as_deref(),
            painted.alignment
        ),
        (
            TriState::On,
            TriState::On,
            Some("CC0000"),
            Some(Alignment::Center)
        )
    );
    assert_eq!(bold(&mut session, 1, 0, 5), TriState::Off, "the word alone");
    run(&mut session, EditorCommand::Undo);
    select(&mut session, 1, 6, 12);
    let undone = session.selection_format();
    assert_eq!(
        (undone.bold, undone.alignment),
        (TriState::Off, Some(Alignment::Start))
    );
}

#[test]
fn paragraph_commands_set_alignment_spacing_and_pagination() {
    let mut session = session_of("<w:p><w:r><w:t>Text</w:t></w:r></w:p>");
    select(&mut session, 0, 1, 1);
    run(&mut session, EditorCommand::Align(Alignment::End));
    run(
        &mut session,
        EditorCommand::SetLineSpacing(LineSpacingPreset::Double),
    );
    run(&mut session, EditorCommand::ToggleSpaceBefore);
    run(
        &mut session,
        EditorCommand::TogglePagination(PaginationFlag::KeepWithNext),
    );
    let format = session.selection_format();
    assert_eq!(
        (
            format.alignment,
            format.line_spacing,
            format.space_before_twips,
            format.keep_with_next
        ),
        (
            Some(Alignment::End),
            Some(LineSpacing::Auto(480)),
            Some(240),
            true
        )
    );
    run(&mut session, EditorCommand::ToggleSpaceBefore);
    assert!(!session.selection_format().has_space_before);
}

#[test]
fn indent_steps_by_half_an_inch_and_not_below_zero() {
    let mut session = session_of("<w:p><w:r><w:t>Text</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 0);
    run(&mut session, EditorCommand::IncreaseIndent);
    run(&mut session, EditorCommand::IncreaseIndent);
    assert_eq!(session.selection_format().indent_start_twips, Some(1_440));
    for _ in 0..3 {
        run(&mut session, EditorCommand::DecreaseIndent);
    }
    assert_eq!(
        session.selection_format().indent_start_twips.unwrap_or(0),
        0
    );
}

#[test]
fn lists_toggle_on_and_off_and_take_the_library_lists() {
    let mut session = session_of("<w:p><w:r><w:t>Item</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 0);
    run(&mut session, EditorCommand::ToggleBulletedList);
    assert_eq!(
        session.selection_format().list_kind,
        Some(ListKind::Bulleted)
    );
    run(&mut session, EditorCommand::ToggleBulletedList);
    assert_eq!(session.selection_format().list_kind, None);
    run(&mut session, EditorCommand::ToggleNumberedList);
    assert_eq!(
        session.selection_format().list_kind,
        Some(ListKind::Numbered)
    );
    run(
        &mut session,
        EditorCommand::ApplyNumbering(NumberingChoice::None),
    );
    assert_eq!(session.selection_format().list_kind, None);
}

#[test]
fn a_style_that_the_document_lacks_is_added_with_its_use() {
    let mut session = session_of("<w:p><w:r><w:t>Title</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 0);
    run(
        &mut session,
        EditorCommand::ApplyStyle(BuiltInStyle::Heading(4)),
    );
    assert_eq!(
        session.selection_format().style,
        Some(BuiltInStyle::Heading(4))
    );
    let styles = part_xml(&session, "word/styles.xml").unwrap();
    assert!(styles.contains(r#"w:styleId="Heading4""#), "{styles}");
    run(&mut session, EditorCommand::Undo);
    assert_eq!(session.selection_format().style, Some(BuiltInStyle::Normal));
}

#[test]
fn tab_stops_are_added_moved_and_removed() {
    let mut session = session_of("<w:p><w:r><w:t>Text</w:t></w:r></w:p>");
    select(&mut session, 0, 0, 0);
    run(
        &mut session,
        EditorCommand::AddTabStop(TabStopKind::Center, 2_880),
    );
    let stops = |session: &EditorSession| {
        session
            .selection_format()
            .tab_stops
            .iter()
            .map(|stop| stop.position_twips)
            .collect::<Vec<_>>()
    };
    assert_eq!(stops(&session), [2_880]);
    run(
        &mut session,
        EditorCommand::MoveTabStop {
            from_twips: 2_880,
            to_twips: 3_600,
        },
    );
    assert_eq!(stops(&session), [3_600]);
    run(&mut session, EditorCommand::RemoveTabStop(3_600));
    assert_eq!(stops(&session), Vec::<i32>::new());
}

#[test]
fn the_word_count_of_the_body_is_counted_once_per_revision() {
    let mut session = EditorSession::blank().unwrap();
    let empty = session.document_word_count();
    assert_eq!((empty.words, session.word_count()), (0, empty));
    type_text(&mut session, "alpha beta gamma");
    let three = session.document_word_count();
    assert_eq!((three.words, three.chars_no_spaces), (3, 14));
    select(&mut session, 0, 0, 5);
    assert_eq!(
        (
            session.word_count().words,
            session.document_word_count().words
        ),
        (1, 3)
    );
    run(&mut session, EditorCommand::Undo);
    assert_eq!(session.document_word_count().words, 0);
    run(&mut session, EditorCommand::Redo);
    assert_eq!(session.document_word_count().words, 3);
}
