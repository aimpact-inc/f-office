//! Fields (`w:fldChar`, `w:instrText`, `w:fldSimple`): the stored results that layout shows,
//! and the fields that layout computes itself, such as page numbers and dates.

use std::collections::{BTreeMap, BTreeSet};

use super::contents::{any_content, visit_contents_mut};
use super::field_code::{
    self, ADVANCE_LEFT, ADVANCE_RIGHT, CHAR_FORMAT, FORM_DROP_DOWN, FORM_TEXT, FORMAT,
    MERGE_FORMAT, PAGE_POSITION, PICTURE, REF_FULL, REF_LINK, REF_PATTERN, REF_RELATIVE,
    STYLE_LAST, STYLE_NUMBER,
};
use super::links::{Hyperlink, LinkMark};
use super::{
    Block, CodePart, CodeRun, Content, DateField, DocProperty, DropDownMark, FileNameField,
    IfField, NumberRef, PageRef, Run, StyleRef, TextCase, paragraphs_mut,
};
use crate::params::{MAX_FIELD_DEPTH, TEXT_BUFFER_MARK_LENGTH};
use crate::props::{CodeFormat, RunProps};
use crate::reader::PartReader;
use crate::warnings::Limit;
use f_office_units::Length;

#[cfg(test)]
mod tests;

/// The kind of a field that layout computes itself. `saved` is the date and time picture of a
/// `SAVEDATE` or `PRINTDATE` field without its own, or none where such a field keeps its stored
/// result.
fn computed_field(code: &str, saved: Option<&str>) -> Option<Content> {
    let date = |default: &str| {
        Content::Date(Box::new(DateField {
            picture: picture_switch(code).unwrap_or_else(|| default.to_owned()),
            stored: String::new(),
        }))
    };
    match field_code::kind(code)?.to_ascii_uppercase().as_str() {
        "PAGE" => Some(Content::PageNumber),
        "NUMPAGES" => Some(Content::PageCount),
        "DATE" => Some(date(crate::dates::DATE_PICTURE)),
        "TIME" => Some(date(crate::dates::TIME_PICTURE)),
        // Word saves and prints the document when it makes the PDF, so these show that time
        // too. Without a picture, they take `saved`.
        "SAVEDATE" | "PRINTDATE" => match picture_switch(code) {
            Some(_) => Some(date(crate::dates::DATE_PICTURE)),
            None => saved.map(date),
        },
        "DOCPROPERTY" => property_name(code).map(|name| {
            Content::DocProperty(Box::new(DocProperty {
                name,
                picture: picture_switch(code),
                stored: String::new(),
            }))
        }),
        "FILENAME" => file_name_case(code).map(|case| {
            Content::FileName(Box::new(FileNameField {
                case,
                stored: String::new(),
            }))
        }),
        "STYLEREF" => style_ref(code).map(|s| Content::StyleRef(Box::new(s))),
        "PAGEREF" => page_ref(code).map(|p| Content::PageRef(Box::new(p))),
        "REF" => number_ref(code).map(|field| Content::NumberRef(Box::new(field))),
        "IF" => Some(Content::If(Box::new(IfField {
            parts: Vec::new(),
            stored: String::new(),
        }))),
        "ADVANCE" => advance(code).map(Content::Advance),
        _ => None,
    }
}

/// The move of an `ADVANCE` field whose switches are `\r` and `\l`, in any case, each with a
/// number of points: the sum of the moves to the right less those to the left. A field with
/// another switch, such as `\x`, `\y`, `\d` or `\u`, or with a switch without a number, moves
/// nothing.
fn advance(code: &str) -> Option<Length> {
    let mut words = field_code::words_after_kind(code);
    let mut by = Length::ZERO;
    let mut any = false;
    while let Some(word) = words.next() {
        let sign = if ADVANCE_RIGHT.is(word) {
            1
        } else if ADVANCE_LEFT.is(word) {
            -1
        } else {
            return None;
        };
        let thousandths = f_office_units::measure::decimal_thousandths(words.next()?)?;
        let units = f_office_units::checked_div_round(
            thousandths.checked_mul(sign * Length::UNITS_PER_POINT)?,
            f_office_units::scale::THOUSANDTHS,
        )?;
        by = by.checked_add(Length::from_units(units))?;
        any = true;
    }
    any.then_some(by)
}

/// Number switches of a `REF` field (`\n`, `\r`, `\w`), or none for a field that shows its
/// bookmark's text. Other switches keep the stored result. The bookmark is a word argument, and
/// the switches read only in their own case.
fn number_ref(code: &str) -> Option<NumberRef> {
    use crate::numbering::ReferenceKind;
    let kinds = [
        (REF_PATTERN, ReferenceKind::Pattern),
        (REF_RELATIVE, ReferenceKind::Relative),
        (REF_FULL, ReferenceKind::Full),
    ];
    let mut words = field_code::words_after_kind(code);
    let bookmark = field_code::word_argument(words.next()?);
    if bookmark.is_empty() || bookmark.starts_with('\\') {
        return None;
    }
    let mut kind = None;
    while let Some(word) = words.next() {
        if let Some((_, of)) = kinds.iter().find(|(switch, _)| switch.is(word)) {
            kind = Some(*of);
            continue;
        }
        // The link of `\h` and the format of `\* MERGEFORMAT` leave the number as it is.
        let keeps_number = REF_LINK.is(word)
            || (FORMAT.is(word)
                && words
                    .next()
                    .is_some_and(|format| field_code::is_format(format, &[MERGE_FORMAT])));
        if !keeps_number {
            return None;
        }
    }
    Some(NumberRef {
        bookmark: bookmark.to_owned(),
        kind,
        stored: String::new(),
        code: None,
    })
}

/// The case of the name that a `FILENAME` field shows: that of its format switch `\* Upper`,
/// `Lower`, `FirstCap` or `Caps`, or the name as it is without one or with `\* MERGEFORMAT` or
/// `\* CHARFORMAT`. None for a field with the path switch `\p`, whose folder F-Office does not
/// know, or with another switch, which keeps its stored result.
fn file_name_case(code: &str) -> Option<TextCase> {
    let mut case = TextCase::AsIs;
    let mut words = field_code::words_after_kind(code);
    while let Some(word) = words.next() {
        if !FORMAT.is(word) {
            return None;
        }
        let format = words.next().unwrap_or_default();
        if let Some(named) = TextCase::of(format) {
            case = named;
        } else if !field_code::is_format(format, &[CHAR_FORMAT, MERGE_FORMAT]) {
            return None;
        }
    }
    Some(case)
}

/// The name of the property that a `DOCPROPERTY` field shows: its first argument, a quoted
/// argument, also when the code does not close its quote.
fn property_name(code: &str) -> Option<String> {
    let name = field_code::quoted_argument(field_code::after_kind(code)).text;
    (!name.is_empty() && !name.starts_with('\\')).then(|| name.to_owned())
}

/// A `PAGEREF` field with its bookmark. A field with the `\p` switch, which shows "above" or
/// "below" instead of a number, keeps its stored result.
fn page_ref(code: &str) -> Option<PageRef> {
    let mut words = field_code::words_after_kind(code);
    let bookmark = field_code::word_argument(words.next()?);
    if bookmark.is_empty() || bookmark.starts_with('\\') {
        return None;
    }
    if words.any(|word| PAGE_POSITION.is(word)) {
        return None;
    }
    Some(PageRef {
        bookmark: bookmark.to_owned(),
        stored: String::new(),
        code: None,
    })
}

/// A `STYLEREF` field with its style, a quoted argument that the code closes, and its `\l`
/// and `\n` switches. `\* CHARFORMAT` and `\* MERGEFORMAT` only format the result. A field
/// with any other switch, such as `\r` for the number in its context, keeps its stored result.
/// Whether the paragraph number of `\n` updates is the target's ([`Updates::updates`]).
fn style_ref(code: &str) -> Option<StyleRef> {
    let argument = field_code::quoted_argument(field_code::after_kind(code));
    let (style, switches) = (argument.text, argument.rest);
    if argument.unclosed || style.is_empty() {
        return None;
    }
    let (mut last, mut number) = (false, false);
    let mut switches = switches.split_whitespace();
    while let Some(switch) = switches.next() {
        if STYLE_LAST.is(switch) {
            last = true;
        } else if STYLE_NUMBER.is(switch) {
            number = true;
        } else if FORMAT.is(switch) {
            let format = switches.next().unwrap_or_default();
            if !field_code::is_format(format, &[CHAR_FORMAT, MERGE_FORMAT]) {
                return None;
            }
        } else {
            return None;
        }
    }
    Some(StyleRef {
        style: style.to_owned(),
        last,
        number,
        stored: String::new(),
    })
}

/// The argument of a field code's date and time picture switch (`\@`), an escaped argument after
/// the first `\@` anywhere in the code.
pub(super) fn picture_switch(code: &str) -> Option<String> {
    PICTURE.after_first(code).map(field_code::escaped_argument)
}

/// Whether `blocks` hold a `NUMPAGES`, `PAGEREF` or paragraph-number `REF` field, which need
/// the pages of an earlier pass: in a table cell, in the text box of a floating or inline
/// drawing or of a part of its group, and in the code of an `IF` field too.
#[must_use]
pub fn refers_to_pages(blocks: &[Block]) -> bool {
    any_content(blocks, &mut |content| {
        matches!(
            content,
            Content::PageCount | Content::PageRef(_) | Content::NumberRef(_)
        )
    })
}

/// Whether `blocks` hold both a `PAGEREF` field and a paragraph-number `REF` field, in the same
/// places as [`refers_to_pages`].
#[must_use]
pub fn refers_to_pages_and_numbers(blocks: &[Block]) -> bool {
    let (mut pages, mut numbers) = (false, false);
    any_content(blocks, &mut |content| {
        pages |= matches!(content, Content::PageRef(_));
        numbers |= matches!(content, Content::NumberRef(_));
        pages && numbers
    })
}

/// Whether `blocks` hold a `STYLEREF` field, whose text depends on the page: in the same places
/// as [`refers_to_pages`].
#[must_use]
pub fn refers_to_styles(blocks: &[Block]) -> bool {
    any_content(blocks, &mut |content| {
        matches!(content, Content::StyleRef(_))
    })
}

/// The styles that the `STYLEREF` fields of `blocks` name, by the name or the ID that each field
/// gives, in the same places as [`refers_to_styles`].
pub(crate) fn named_styles(blocks: &[Block]) -> Vec<String> {
    let mut names = Vec::new();
    any_content(blocks, &mut |content| {
        if let Content::StyleRef(field) = content {
            names.push(field.style.clone());
        }
        false
    });
    names
}

/// Gives the `DOCPROPERTY` fields of the main document their stored results, also in table
/// cells and in the text boxes of floating and inline drawings and of the parts of their
/// groups. Word updates these fields in headers and footers when it prints, but not in the
/// body.
pub(super) fn keep_stored_properties(blocks: &mut [Block]) {
    // The stored result becomes the run's text, so it leaves the run's buffer-only characters.
    for run in paragraphs_mut(blocks)
        .into_iter()
        .flat_map(|paragraph| paragraph.runs.iter_mut())
    {
        let stored: usize = run
            .content
            .iter()
            .map(|content| match content {
                Content::DocProperty(property) => property.stored.encode_utf16().count(),
                _ => 0,
            })
            .sum();
        run.buffer_only.characters = run.buffer_only.characters.saturating_sub(stored);
    }
    visit_contents_mut(blocks, &mut |content| {
        if let Content::DocProperty(property) = content {
            let stored = std::mem::take(&mut property.stored);
            *content = Content::Text(stored);
        }
    });
}

/// Which fields of a story Word updates when it prints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Updates {
    /// The fields that layout computes, except an `IF` field with a stored result, which keeps
    /// it, as in the body and in notes.
    #[default]
    Computed,
    /// The computed body fields, including unlocked REF paragraph numbers.
    References,
    /// The fields that layout computes, also an `IF` field with a stored result, as in a header
    /// or footer.
    Live,
    /// As `Live`, and also the paragraph number of a `STYLEREF` field (`\n`).
    LiveNumbers,
    /// Only the fields without a stored result: a field with one shows it.
    WithoutResult,
    /// The fields whose value comes from the pages, `IF` fields, and the other fields without a
    /// stored result: any other field with one shows it.
    PageFields,
}

impl Updates {
    /// The direction of a page number or page count that Word computes, as `w:rtl` of a run
    /// says it; none for another value, which keeps the direction of its own run. In a header
    /// or footer the number keeps the UAX 9 class of its digits, as in a run with `w:rtl`,
    /// whatever the runs of the field say. Elsewhere it has the direction of the run of the
    /// field's code, `code_rtl`. A stored result that Word shows is no value of this function.
    fn result_direction(self, value: &Content, code_rtl: Option<bool>) -> Option<bool> {
        if !matches!(value, Content::PageNumber | Content::PageCount) {
            return None;
        }
        match self {
            Self::Live | Self::LiveNumbers | Self::PageFields => Some(true),
            Self::Computed | Self::References | Self::WithoutResult => code_rtl,
        }
    }

    /// Whether Word updates a `FILENAME` field in the story: in a header or footer, and never
    /// in the body, also where the field has no stored result.
    const fn updates_file_name(self) -> bool {
        matches!(self, Self::Live | Self::LiveNumbers)
    }

    /// Whether Word updates a field whose value is `value`, and which has a stored result when
    /// `stored` holds.
    fn updates(self, value: &Content, stored: bool) -> bool {
        if matches!(value, Content::NumberRef(_)) {
            return self == Self::References;
        }
        if matches!(value, Content::StyleRef(field) if field.number) {
            return self == Self::LiveNumbers;
        }
        let field_if = matches!(value, Content::If(_));
        match self {
            Self::Live | Self::LiveNumbers => true,
            Self::Computed | Self::References => !field_if,
            Self::WithoutResult => !stored && !field_if,
            Self::PageFields => {
                let on_page = matches!(
                    value,
                    Content::PageNumber
                        | Content::PageCount
                        | Content::PageRef(_)
                        | Content::StyleRef(_)
                );
                on_page || field_if || !stored
            }
        }
    }
}

/// Replaces each `PAGE` and `NUMPAGES` field with the number that layout computes, and drops
/// the field's stored result. Other fields keep their stored result. Fields may nest, and a
/// field may span paragraphs. `updates` says which fields Word updates in the story. A field
/// that begins while [`MAX_FIELD_DEPTH`] fields are open is read as content of the field around
/// it, with a warning of `reader`.
pub(super) fn resolve_fields(reader: &mut PartReader, blocks: &mut [Block], updates: Updates) {
    resolve_fields_asking(reader, blocks, updates);
}

/// [`resolve_fields`], and whether the value of a field depended on which bookmarks the story
/// has, which `blocks` alone give: a reader that resolves part of a story's blocks alone knows
/// from it whether the other blocks matter.
pub(super) fn resolve_fields_asking(
    reader: &mut PartReader,
    blocks: &mut [Block],
    updates: Updates,
) -> bool {
    let mut bookmarks = BookmarkNames::default();
    any_content(blocks, &mut |content| {
        if let Content::Bookmark(name) = content {
            bookmarks.names.insert(name.clone());
        }
        false
    });
    let mut paragraphs = paragraphs_mut(blocks);
    let mut fields = Fields {
        stored: stored_results(paragraphs.iter().flat_map(|p| &p.runs)),
        bookmarks,
        updates,
        saved_date: reader.saved_date_picture(),
        ..Fields::default()
    };
    let mut index = 0usize;
    for paragraph in &mut paragraphs {
        for run in &mut paragraph.runs {
            resolve_run(&mut fields, index, run);
            index += 1;
        }
        // A paragraph mark that falls inside an open field's code (between `begin` and `separate`
        // or `end`) is hidden with the field code.
        if fields.in_code() {
            let props = std::rc::Rc::make_mut(&mut paragraph.props);
            props.mark.hidden = Some(true);
            props.internal.set_field_code_mark();
        }
    }
    // The run that shows a check box keeps the format of the field's code run too, which is
    // known only after that run: layout gives it to the box where the target says so.
    let formats: BTreeMap<usize, &CodeFormat> = fields
        .check_boxes
        .iter()
        .filter_map(|(run, field)| fields.check_box_formats.get(field).map(|f| (*run, f)))
        .collect();
    if !formats.is_empty() {
        for (index, run) in paragraphs
            .iter_mut()
            .flat_map(|p| p.runs.iter_mut())
            .enumerate()
        {
            if let Some(format) = formats.get(&index)
                && run.code_format.is_none()
            {
                run.code_format = Some(Box::new((*format).clone()));
            }
        }
    }
    reader.limit_reached_times(Limit::FieldDepth, fields.too_deep);
    fields.bookmarks.asked.get()
}

/// The names of the bookmarks of a story, with whether the value of a field asked for one.
#[derive(Default)]
struct BookmarkNames {
    names: BTreeSet<String>,
    asked: std::cell::Cell<bool>,
}

impl BookmarkNames {
    /// Whether the story has a bookmark named `name`; notes that a value asked.
    fn contains(&self, name: &str) -> bool {
        self.asked.set(true);
        self.names.contains(name)
    }
}

/// Resolves all field markers and content inside a single run, updating `fields`.
fn resolve_run(fields: &mut Fields, index: usize, run: &mut Run) {
    fields.run = index;
    let content = std::mem::take(&mut run.content);
    // A simple field (`w:fldSimple`) has no run of its code: its marker holds the code
    // and the separator together. Outside a header or footer its result keeps the
    // direction of its own run.
    let simple = simple_field_start(run, &content);
    fields.run_rtl = (!simple).then(|| run.props.rtl.unwrap_or(false));
    fields.result_rtl = None;
    let codes = content
        .iter()
        .any(|item| matches!(item, Content::FieldCode(_)));
    fields.run_code = (!simple && codes).then(|| CodeRun {
        style: run.style.clone(),
        props: run.props.clone(),
    });
    fields.result_format = None;
    // The marks and the code of the fields leave the run's content but stay in Word's text,
    // and so does the stored result that a computed value replaces.
    run.buffer_only.characters += crate::buffers::field_characters(&content);
    let before = fields.open_marks();
    for item in content {
        fields.push(item, &mut run.content);
    }
    run.links.append(&mut fields.links);
    let after = fields.open_marks();
    run.buffer_only.open += after;
    run.buffer_only.held += before.min(after);
    run.buffer_only.characters += std::mem::take(&mut fields.stored_characters);
    // A run that shows a page number or page count that Word computes has the direction
    // of `Updates::result_direction`.
    if fields.result_rtl.is_some() {
        run.props.field_rtl = fields.result_rtl;
    }
    if std::mem::take(&mut fields.form_text) {
        run.props.form_text = Some(true);
    }
    // A run that shows a page number or page count keeps the format of the field's code run,
    // which layout gives it where the target says so.
    run.code_format = fields
        .result_format
        .take()
        .map(Box::new)
        .or(run.code_format.take());
}

/// Whether `run`, with its `content`, is the marker that the reader of runs writes for the start
/// of a simple field (`w:fldSimple`): a run without a style or direct properties that holds the
/// field's start, its lock, if any, its code and its separator. A complex field whose code and
/// separator share one run of the file, with its end or without it, has that run as its code
/// run.
fn simple_field_start(run: &Run, content: &[Content]) -> bool {
    run.style.is_none()
        && run.props == RunProps::default()
        && matches!(
            content,
            [
                Content::FieldBegin,
                Content::FieldCode(_),
                Content::FieldSeparate
            ] | [
                Content::FieldBegin,
                Content::FieldLock,
                Content::FieldCode(_),
                Content::FieldSeparate
            ]
        )
}

/// The text of each field's stored result, by the order in which the fields begin. The text of
/// a nested field counts for the innermost field.
fn stored_results<'r>(runs: impl Iterator<Item = &'r Run>) -> Vec<String> {
    let mut stored = Vec::new();
    // The index of each open field, and whether its result has begun.
    let mut open: Vec<(usize, bool)> = Vec::new();
    for item in runs.flat_map(|run| &run.content) {
        match item {
            Content::FieldBegin => {
                open.push((stored.len(), false));
                stored.push(String::new());
            }
            Content::FieldSeparate => {
                if let Some(field) = open.last_mut() {
                    field.1 = true;
                }
            }
            Content::FieldEnd => {
                open.pop();
            }
            Content::Text(text) => {
                let result = open
                    .last()
                    .filter(|field| field.1)
                    .and_then(|field| stored.get_mut(field.0));
                if let Some(result) = result {
                    result.push_str(text);
                }
            }
            _ => {}
        }
    }
    stored
}

/// The fields that are open at a point of a story.
#[derive(Default)]
struct Fields {
    /// The fields that are open, the innermost last: at most [`MAX_FIELD_DEPTH`].
    open: Vec<Field>,
    /// How many fields are open inside the innermost field of `open` when `open` holds
    /// [`MAX_FIELD_DEPTH`] fields. The reader does not read them as fields
    /// ([`Fields::push_too_deep`]).
    too_deep_open: usize,
    /// How many fields of the story began while [`MAX_FIELD_DEPTH`] fields were open, for the
    /// warning.
    too_deep: u32,
    /// The stored result of each field of the story, by the order in which they begin.
    stored: Vec<String>,
    /// The names of the bookmarks of the story.
    bookmarks: BookmarkNames,
    /// The characters of the stored results that computed values replaced in the current run.
    stored_characters: usize,
    /// How many fields have begun so far.
    begun: usize,
    /// Which fields Word updates in the story when it prints.
    updates: Updates,
    /// The date and time picture of a `SAVEDATE` or `PRINTDATE` field without its own, or
    /// none where such a field keeps its stored result.
    saved_date: Option<&'static str>,
    /// Whether the run that is being read has `w:rtl`; none for the marker of a simple
    /// field, which is no run of the file.
    run_rtl: Option<bool>,
    /// For the run that is being read, when it shows a page number or page count that Word
    /// computes: the direction of that number, as `w:rtl` of a run says it.
    result_rtl: Option<bool>,
    /// The run that is being read, when it holds a field's code; none for the marker of a
    /// simple field.
    run_code: Option<CodeRun>,
    /// For the run that is being read, when it shows a page number or page count: the format of the
    /// field's code run, from [`Field::value_format`].
    result_format: Option<CodeFormat>,
    /// Whether the run that is being read shows text of the result of a text form field.
    form_text: bool,
    /// The index of the run that is being read, in the order of the story's runs.
    run: usize,
    /// For each check box that shows, the index of the run that holds it and of its field.
    check_boxes: Vec<(usize, usize)>,
    /// The format of the first run of the code of each check box field that has ended, by
    /// the field's index.
    check_box_formats: BTreeMap<usize, CodeFormat>,
    /// The marks of the hyperlinks that start or end in the run that is being read: the result
    /// of a field that links starts at its separator and ends at its end.
    links: Vec<LinkMark>,
}

/// Whether the code `code` holds the format `\* MERGEFORMAT`.
fn merges_format(code: &str) -> bool {
    let mut words = field_code::words_after_kind(code);
    while let Some(word) = words.next() {
        if FORMAT.is(word)
            && words
                .next()
                .is_some_and(|format| field_code::is_format(format, &[MERGE_FORMAT]))
        {
            return true;
        }
    }
    false
}

/// Whether content shows as it is inside the open fields `open`: it lies in no field's code
/// and in no stored result that a computed value replaces.
fn shows(open: &[Field]) -> bool {
    !open.iter().any(|field| {
        matches!(
            field.state,
            FieldState::Code | FieldState::Pending(_) | FieldState::Replaced
        )
    })
}

/// An open field.
struct Field {
    code: String,
    /// The code in order, with the values of the fields nested in it.
    parts: Vec<CodePart>,
    /// The order in which the field begins in its story.
    index: usize,
    state: FieldState,
    /// Whether the field is a check box form field, which shows its box and no result.
    check_box: bool,
    /// The entry that the field shows when it is a drop-down form field.
    drop_down: Option<String>,
    /// The lock flag of this field's start.
    locked: bool,
    /// Whether the first run of the field's code has `w:rtl`; none before the code.
    code_rtl: Option<bool>,
    /// The first run of the field's code; none before the code.
    code_run: Option<CodeRun>,
    /// Whether the field links and its shown result has started, so that its end ends a
    /// hyperlink's text.
    linked: bool,
}

enum FieldState {
    /// Before the separator.
    Code,
    /// In the stored result, which is shown.
    Kept,
    /// In the stored result of a computed field, before its first content, which takes the
    /// computed value with that content's run properties.
    Pending(Box<Content>),
    /// In the stored result of a computed field, after the value.
    Replaced,
}

impl Field {
    /// Whether the field is a text form field.
    fn is_form_text(&self) -> bool {
        field_code::kind(&self.code).is_some_and(|kind| kind.eq_ignore_ascii_case(FORM_TEXT))
    }

    /// Whether the field is a drop-down form field (`FORMDROPDOWN`).
    fn is_form_drop_down(&self) -> bool {
        field_code::kind(&self.code).is_some_and(|kind| kind.eq_ignore_ascii_case(FORM_DROP_DOWN))
    }

    /// The format that the computed `value` of the field takes from its code run: for a page
    /// number, page count, `STYLEREF` or `FILENAME` field, when the code has no
    /// `\* MERGEFORMAT`. Word for Windows lays out and draws the value with the size, face,
    /// weight, slant, color and character style of the code run, and with `\* MERGEFORMAT`
    /// with those of the run of the stored result. A simple field has no code run: its value
    /// takes none of these, as from a code run without properties.
    fn value_format(&self, value: &Content) -> Option<CodeFormat> {
        let formatted = matches!(
            value,
            Content::PageNumber | Content::PageCount | Content::StyleRef(_) | Content::FileName(_)
        );
        if !formatted || merges_format(&self.code) {
            return None;
        }
        let code = self.code_run.clone().unwrap_or_default();
        Some(CodeFormat::of(&code.props).with_style(code.style))
    }

    /// The state of the field after its separator: a check box shows no result, a computed
    /// field waits for its value's place, and any other field keeps its stored result.
    fn result_state(&self, value: Option<Content>) -> FieldState {
        if self.check_box {
            FieldState::Replaced
        } else {
            value.map_or(FieldState::Kept, |value| {
                FieldState::Pending(Box::new(value))
            })
        }
    }

    /// The value of the field when layout computes it, with the field's stored result of
    /// `stored` where the value keeps it, such as a date's. `updates` says which fields Word
    /// updates in the story, `saved` is the picture of a save or print date without its own
    /// ([`computed_field`]), and `bookmarks` holds the names of the story's bookmarks. Call it
    /// once, when the field's code ends: the value of an `IF` field takes the parts of the
    /// code, which nothing reads after the code.
    fn take_value(
        &mut self,
        stored: &[String],
        (updates, saved): (Updates, Option<&str>),
        bookmarks: &BookmarkNames,
    ) -> Option<Content> {
        if let Some(entry) = self.drop_down.take()
            && self.is_form_drop_down()
        {
            return Some(Content::Text(entry));
        }
        let mut value = computed_field(&self.code, saved)?;
        if let Content::NumberRef(field) = &value {
            // A field of text keeps its stored result unless its bookmark is missing, where
            // Word shows its error text instead.
            let text_shown = field.kind.is_none() && bookmarks.contains(&field.bookmark);
            if text_shown || self.locked || updates != Updates::References {
                return None;
            }
        }
        if self.locked && matches!(value, Content::StyleRef(_)) {
            return None;
        }
        // A locked `FILENAME` field, or one that the story does not update, shows its stored
        // result, or nothing where it has none.
        if matches!(value, Content::FileName(_)) && (self.locked || !updates.updates_file_name()) {
            return None;
        }
        let stored = || stored.get(self.index).cloned().unwrap_or_default();
        match &mut value {
            Content::Date(date) => date.stored = stored(),
            Content::DocProperty(property) => property.stored = stored(),
            Content::FileName(file_name) => file_name.stored = stored(),
            Content::StyleRef(style_ref) => style_ref.stored = stored(),
            Content::PageRef(page_ref) => {
                page_ref.stored = stored();
                page_ref.code.clone_from(&self.code_run);
            }
            Content::NumberRef(reference) => {
                reference.stored = stored();
                reference.code.clone_from(&self.code_run);
            }
            Content::If(field_if) => {
                field_if.parts = std::mem::take(&mut self.parts);
                field_if.stored = stored();
            }
            _ => {}
        }
        Some(value)
    }
}

impl Fields {
    /// The marks of the open fields in Word's text: the start of each, and the separator of
    /// each that is in its result.
    fn open_marks(&self) -> usize {
        self.open
            .iter()
            .map(|field| match field.state {
                FieldState::Code => TEXT_BUFFER_MARK_LENGTH,
                FieldState::Kept | FieldState::Pending(_) | FieldState::Replaced => {
                    2 * TEXT_BUFFER_MARK_LENGTH
                }
            })
            .sum()
    }

    /// The innermost open field that is still in its code.
    fn coding(&mut self) -> Option<&mut Field> {
        self.open
            .iter_mut()
            .rev()
            .find(|field| matches!(field.state, FieldState::Code))
    }

    fn push(&mut self, item: Content, out: &mut Vec<Content>) {
        let begins_too_deep =
            matches!(item, Content::FieldBegin) && self.open.len() >= MAX_FIELD_DEPTH;
        if begins_too_deep || self.too_deep_open > 0 {
            self.push_too_deep(item, out);
            return;
        }
        match item {
            Content::FieldBegin => {
                self.open.push(Field {
                    code: String::new(),
                    parts: Vec::new(),
                    index: self.begun,
                    state: FieldState::Code,
                    check_box: false,
                    drop_down: None,
                    locked: false,
                    code_rtl: None,
                    code_run: None,
                    linked: false,
                });
                self.begun += 1;
            }
            Content::FieldLock => {
                self.lock();
            }
            Content::FieldCode(code) => self.code(code),
            Content::CheckBox(_) => self.check_box(item, out),
            Content::DropDown(entry) => {
                if let Some(field) = self.open.last_mut() {
                    field.drop_down = Some(entry);
                }
            }
            Content::FieldSeparate => self.separate(out),
            Content::FieldEnd => self.end(out),
            other => self.result(other, out),
        }
    }

    /// Takes an item of a field that begins while [`MAX_FIELD_DEPTH`] fields are open, or of a
    /// field inside one. The reader does not read such a field as a field: it leaves out its
    /// marks and the text of its code, and reads its other content, such as its stored result,
    /// as content of the field around it.
    fn push_too_deep(&mut self, item: Content, out: &mut Vec<Content>) {
        match item {
            Content::FieldBegin => {
                self.too_deep_open += 1;
                self.too_deep = self.too_deep.saturating_add(1);
                // The field keeps its place in the order of the story's fields, by which the
                // later fields find their stored results.
                self.begun += 1;
            }
            Content::FieldEnd => self.too_deep_open = self.too_deep_open.saturating_sub(1),
            Content::FieldLock
            | Content::DropDown(_)
            | Content::FieldCode(_)
            | Content::FieldSeparate => {}
            other => self.result(other, out),
        }
    }

    /// Adds the text of a field code to the innermost open field when that field is in its
    /// code, or to the code of an outer field.
    fn code(&mut self, code: String) {
        let in_own_code = self
            .open
            .last()
            .is_some_and(|field| matches!(field.state, FieldState::Code));
        if in_own_code {
            let run_rtl = self.run_rtl;
            if let Some(field) = self.open.last_mut() {
                field.code_rtl = field.code_rtl.or(run_rtl);
                if field.code_run.is_none()
                    || (field.code.trim().is_empty() && !code.trim().is_empty())
                {
                    field.code_run.clone_from(&self.run_code);
                }
                field.code.push_str(&code);
                field.parts.push(CodePart::Text(code));
            }
        } else if self.in_code() {
            // Some files write the stored result of a field nested in a code as
            // instruction text. It is the nested field's value there.
            self.code_content(Content::Text(code));
        }
    }

    /// Ends the code of the innermost field: it keeps its stored result or waits for its
    /// computed value's place.
    fn separate(&mut self, out: &mut Vec<Content>) {
        // An `IF` field with a stored result shows that result, except in a header or
        // footer. Where Word updates only the fields without a stored result, every
        // field with one shows it.
        let updates = self.updates;
        if let Some(field) = self.open.last_mut() {
            let stored = self
                .stored
                .get(field.index)
                .is_some_and(|text| !text.is_empty());
            let value = field
                .take_value(&self.stored, (updates, self.saved_date), &self.bookmarks)
                .filter(|value| updates.updates(value, stored));
            field.state = field.result_state(value);
        }
        // A field result that the story shows, stored or computed, starts a text
        // object.
        // The shown result of a field that links is a hyperlink's text.
        if let Some((field, outer)) = self.open.split_last_mut()
            && matches!(field.state, FieldState::Kept | FieldState::Pending(_))
            && shows(outer)
        {
            out.push(Content::FieldMark);
            if let Some(link) = Hyperlink::of_code(&field.code) {
                field.linked = true;
                self.links.push(LinkMark::Start(Box::new(link)));
            }
        }
    }

    /// Ends the innermost field and shows a computed value that has not taken its place yet.
    fn end(&mut self, out: &mut Vec<Content>) {
        let ended = self.open.pop();
        if let Some(field) = ended.as_ref().filter(|field| field.check_box)
            && let Some(code) = &field.code_run
        {
            self.check_box_formats
                .insert(field.index, CodeFormat::of(&code.props).with_own_color());
        }
        let shown = shows(&self.open);
        let mut linked = false;
        if let Some(field) = ended {
            linked = field.linked;
            linked |= self.show_value(field, shown, out);
        }
        if linked {
            self.links.push(LinkMark::End);
        }
        // The text after a field's end starts a text object.
        if shown {
            out.push(Content::FieldMark);
        }
    }

    /// Shows the computed value of `field`, which has just ended, when the value has not taken
    /// its place yet: a field without a separator, or with an empty result, still shows its
    /// value. In the code of another field, the value becomes part of that code. `shown` says
    /// whether the content around the field shows. It says whether the value of a field
    /// without a separator starts a hyperlink's text, which the field's end ends.
    fn show_value(&mut self, mut field: Field, shown: bool, out: &mut Vec<Content>) -> bool {
        let without_separator = matches!(field.state, FieldState::Code);
        let value = match std::mem::replace(&mut field.state, FieldState::Replaced) {
            FieldState::Code => field.take_value(
                &self.stored,
                (self.updates, self.saved_date),
                &self.bookmarks,
            ),
            FieldState::Pending(value) => Some(*value),
            FieldState::Kept | FieldState::Replaced => None,
        };
        let Some(value) = value else {
            return false;
        };
        let value_format = field.value_format(&value);
        if let Some(outer) = self.coding() {
            outer.parts.push(CodePart::Field(value));
            return false;
        }
        let direction = self.updates.result_direction(&value, field.code_rtl);
        self.result_rtl = direction.or(self.result_rtl);
        self.result_format = value_format.or(self.result_format.take());
        // The value of a field without a separator is its result, which starts a text object,
        // and a hyperlink's text when the field links.
        let mut linked = false;
        if without_separator && shown {
            out.push(Content::FieldMark);
            if let Some(link) = Hyperlink::of_code(&field.code) {
                self.links.push(LinkMark::Start(Box::new(link)));
                linked = true;
            }
        }
        if field.is_form_drop_down() && matches!(value, Content::Text(_)) {
            out.push(Content::DropDownMark(DropDownMark::Start));
            out.push(value);
            out.push(Content::DropDownMark(DropDownMark::End));
        } else {
            out.push(value);
        }
        linked
    }

    /// Retains the lock of the innermost field.
    fn lock(&mut self) {
        if let Some(field) = self.open.last_mut() {
            field.locked = true;
        }
    }

    /// Shows the box of a check box form field in the run that starts the field, unless the
    /// field lies in the code of another field, and marks the field.
    fn check_box(&mut self, item: Content, out: &mut Vec<Content>) {
        let nested = self
            .open
            .iter()
            .rev()
            .skip(1)
            .any(|field| matches!(field.state, FieldState::Code));
        if let Some(field) = self.open.last_mut() {
            field.check_box = true;
            if !nested {
                self.check_boxes.push((self.run, field.index));
                out.push(item);
            }
        }
    }

    /// Whether content now lies in the code of an open field, before its separator.
    fn in_code(&self) -> bool {
        self.open
            .iter()
            .any(|field| matches!(field.state, FieldState::Code))
    }

    /// Shows content of a stored result, or replaces it with a computed value. Content in the
    /// code of a field shows nothing, and its text, such as a non-breaking hyphen in a switch,
    /// belongs to the code.
    fn result(&mut self, item: Content, out: &mut Vec<Content>) {
        // A bookmark keeps its place, also in a field's code or in a result that a computed
        // value replaces.
        if matches!(item, Content::Bookmark(_)) {
            out.push(item);
            return;
        }
        if self.in_code() {
            self.code_content(item);
            return;
        }
        let updates = self.updates;
        let replacing = self
            .open
            .iter_mut()
            .find(|f| matches!(f.state, FieldState::Pending(_) | FieldState::Replaced));
        let Some(field) = replacing else {
            if matches!(item, Content::Text(_)) && self.open.iter().any(Field::is_form_text) {
                self.form_text = true;
            }
            out.push(item);
            return;
        };
        if let FieldState::Pending(value) =
            std::mem::replace(&mut field.state, FieldState::Replaced)
        {
            self.stored_characters += self
                .stored
                .get(field.index)
                .map_or(0, |text| text.encode_utf16().count());
            let direction = updates.result_direction(&value, field.code_rtl);
            self.result_rtl = direction.or(self.result_rtl);
            self.result_format = field.value_format(&value).or(self.result_format.take());
            if field.is_form_drop_down() && matches!(*value, Content::Text(_)) {
                out.push(Content::DropDownMark(DropDownMark::Start));
                out.push(*value);
                out.push(Content::DropDownMark(DropDownMark::End));
            } else {
                out.push(*value);
            }
        }
    }

    /// Takes content that lies in the code of a field. Text of the code itself joins the
    /// code. Inside the stored result of a field nested in the code, the stored text, or the
    /// computed value in its place, becomes part of the outer code.
    fn code_content(&mut self, item: Content) {
        let Some(last) = self.open.last_mut() else {
            return;
        };
        let part = match &mut last.state {
            FieldState::Code => {
                if let Content::Text(text) = &item {
                    last.code.push_str(text);
                    last.parts.push(CodePart::Text(text.clone()));
                }
                return;
            }
            FieldState::Kept => match item {
                Content::Text(text) => CodePart::Text(text),
                _ => return,
            },
            FieldState::Pending(_) => {
                let FieldState::Pending(value) =
                    std::mem::replace(&mut last.state, FieldState::Replaced)
                else {
                    return;
                };
                CodePart::Field(*value)
            }
            FieldState::Replaced => return,
        };
        if let Some(field) = self.coding() {
            field.parts.push(part);
        }
    }
}
