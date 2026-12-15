//! The JSON form of an edit list (the feature `json`): a list of patch operations, each an
//! object with its verb in `op`, such as
//! `[{"op": "replace", "at": "p12", "text": "30 days", "value": "45 days"}, {"op": "replace", "part": "word/styles.xml", "at": "w:styles/w:style[@w:styleId='Heading1']/w:name/@w:val", "value": "Title 1"}]`.
//! An `at` in the form of an address, such as `t2/r4`, is the address of a block of the body;
//! any other `at` is a path in its part. The caller gives what the list does not hold
//! ([`ListContext`]): the author of the comments that name none, and the bytes of the files that
//! `file` fields name.
//!
//! One table holds the fields of an operation (`FIELDS`): [`parse`] takes from it the fields
//! that an entry may have, and [`list_schema`] writes the list's JSON Schema from it, so that
//! the two cannot disagree.

use std::fmt;

use f_office_units::Length;
use f_office_units::measure::universal_measure;
use f_office_units::scale::EMUS_PER_INCH;
use serde_json::{Map, Value};

use super::image::{ImageError, image_file};
use super::{
    At, Comment, EditLimits, Inline, NewRelationship, Operation, Path, PathError, Payload,
    Position, TrackChanges, Verb,
};
use crate::{Address, AddressError};

/// The JSON type of a field's value.
#[derive(Clone, Copy, Debug)]
pub(super) enum FieldType {
    /// A text: a JSON string.
    Text,
    /// A JSON boolean.
    Bool,
    /// One of these words: a JSON string.
    Word(&'static [&'static str]),
    /// An object of these fields.
    Object(&'static [Field]),
}

/// One field of an operation, or of an object in it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Field {
    /// The field's name.
    pub(super) name: &'static str,
    /// The JSON type of its value.
    pub(super) value: FieldType,
    /// Whether every entry has it.
    pub(super) required: bool,
    /// What it means, in one line.
    pub(super) meaning: &'static str,
}

/// The verbs, in the order in which a message names them.
const VERBS: [Verb; 5] = [
    Verb::Add,
    Verb::Replace,
    Verb::Remove,
    Verb::Accept,
    Verb::Reject,
];

/// The names of the verbs.
const VERB_NAMES: &[&str] = &[
    Verb::Add.name(),
    Verb::Replace.name(),
    Verb::Remove.name(),
    Verb::Accept.name(),
    Verb::Reject.name(),
];

/// The positions of an `add`.
const POSITIONS: [Position; 4] = [
    Position::Before,
    Position::After,
    Position::Prepend,
    Position::Append,
];

/// The names of the positions.
const POSITION_NAMES: &[&str] = &[
    Position::Before.name(),
    Position::After.name(),
    Position::Prepend.name(),
    Position::Append.name(),
];

/// The fields of an operation.
pub(super) const FIELDS: &[Field] = &[
    Field {
        name: "op",
        value: FieldType::Word(VERB_NAMES),
        required: true,
        meaning: "The verb, after XML Patch (RFC 5261): add puts new content next to or inside an element, an attribute, text next to a range of text, a typed payload or a part; replace replaces a node, a range of text or a part; remove removes one; accept and reject resolve tracked revisions.",
    },
    Field {
        name: "part",
        value: FieldType::Text,
        required: false,
        meaning: "The part's name, such as word/styles.xml; without it, the main document part. With no at, the operation adds, replaces or removes the whole part.",
    },
    Field {
        name: "at",
        value: FieldType::Text,
        required: false,
        meaning: "The node or review target: the address of a block of the body, such as p12, t2/r4 or t2/r4/c1/p1, a path in the part from its root element, such as w:document/w:body/w:p[3]/w:pPr/w:jc/@w:val, revision:<id> / revisions for accept and reject, or comment:<id> for comment reply, resolve and delete.",
    },
    Field {
        name: "text",
        value: FieldType::Text,
        required: false,
        meaning: "Narrows at, a paragraph, to the one range of its text that equals this text, also across runs, but not across a tab, a break, a field code, an equation or the edge of a hyperlink, a content control or a field.",
    },
    Field {
        name: "pos",
        value: FieldType::Word(POSITION_NAMES),
        required: false,
        meaning: "Where add puts its content: before or after the element or the range of text, or first (prepend) or last (append) in the element's content.",
    },
    Field {
        name: "value",
        value: FieldType::Text,
        required: false,
        meaning: "The new content: XML for an element or a whole part, which may use the prefixes declared at its place; plain text for an attribute, an element's text or a range of text, which takes the formatting of the run that it joins.",
    },
    Field {
        name: "file",
        value: FieldType::Text,
        required: false,
        meaning: "The file whose bytes are the new content of a whole binary part, such as a picture, which the caller reads.",
    },
    Field {
        name: "comment",
        value: FieldType::Object(COMMENT_FIELDS),
        required: false,
        meaning: "A typed payload in place of value: a comment (w:comment) on the paragraph at at, on its range of text, or a reply when at is comment:<id>; add only.",
    },
    Field {
        name: "resolved",
        value: FieldType::Bool,
        required: false,
        meaning: "A typed payload in place of value: sets whether the comment thread at comment:<id> is resolved (w15:done); replace only.",
    },
    Field {
        name: "inline",
        value: FieldType::Object(INLINE_FIELDS),
        required: false,
        meaning: "A typed payload in place of value: one picture in line with the text (wp:inline) of a PNG, a JPEG, a GIF, a WebP or an SVG file; add only. With pos before or after a paragraph or a table, the picture gets a paragraph of its own; with prepend or append, it goes into the paragraph at its start or its end.",
    },
    Field {
        name: "expect",
        value: FieldType::Text,
        required: false,
        meaning: "What must be at at now: the element, which must equal it by namespace (the same names by their namespace URI, the same attributes in any order and the same text), or the value of an attribute or the text of an element, exactly. Required for a replace or a remove of an element; copy it from read with part and at.",
    },
    Field {
        name: "rel",
        value: FieldType::Object(REL_FIELDS),
        required: false,
        meaning: "The relationship that names a new part, of an add of a whole part; with it, the new part also gets its content type.",
    },
];

/// The fields of `comment`.
const COMMENT_FIELDS: &[Field] = &[
    Field {
        name: "author",
        value: FieldType::Text,
        required: false,
        meaning: "The author, not empty; without it, the author that the caller gives for the list, and a comment without either is refused.",
    },
    Field {
        name: "initials",
        value: FieldType::Text,
        required: false,
        meaning: "The author's initials.",
    },
    Field {
        name: "date",
        value: FieldType::Text,
        required: false,
        meaning: "The date, such as 2026-12-04T10:00:00Z; without it, the date that the caller gives for the list, such as the time of the call.",
    },
    Field {
        name: "value",
        value: FieldType::Text,
        required: true,
        meaning: "The comment's text, in which a tab (\\t) becomes a tab; no other control character may stand in it.",
    },
];

/// The fields of `inline`.
const INLINE_FIELDS: &[Field] = &[
    Field {
        name: "file",
        value: FieldType::Text,
        required: true,
        meaning: "The image file that the caller reads, a PNG, a JPEG, a GIF, a WebP or an SVG file by its first bytes, such as chart.png.",
    },
    Field {
        name: "descr",
        value: FieldType::Text,
        required: true,
        meaning: "The text that describes the image, not empty.",
    },
    Field {
        name: "cx",
        value: FieldType::Text,
        required: false,
        meaning: "The drawing's width: a whole number of EMUs, or a decimal number followed by one of the units mm, cm, in, pt, pc and pi, such as 8cm; with one of cx and cy, the other follows the image's aspect, and with neither, the image has its own size, made no wider than its column.",
    },
    Field {
        name: "cy",
        value: FieldType::Text,
        required: false,
        meaning: "The drawing's height, as cx, such as 3in.",
    },
];

/// The fields of `rel`.
const REL_FIELDS: &[Field] = &[
    Field {
        name: "from",
        value: FieldType::Text,
        required: true,
        meaning: "The part that the relationship comes from, such as word/document.xml; empty for the package.",
    },
    Field {
        name: "id",
        value: FieldType::Text,
        required: true,
        meaning: "The relationship's ID, such as rIdH1, which no relationship of that part has; the part names the new part by it.",
    },
];

/// The fields of `track_changes` in the object form of an edit list.
const TRACK_CHANGES_FIELDS: &[Field] = &[
    Field {
        name: "author",
        value: FieldType::Text,
        required: false,
        meaning: "The author recorded on tracked changes; without it, the default author supplied by the caller.",
    },
    Field {
        name: "date",
        value: FieldType::Text,
        required: false,
        meaning: "Optional ISO-8601 UTC timestamp recorded on tracked changes, such as 2026-12-07T09:00:00Z.",
    },
    Field {
        name: "enable_in_settings",
        value: FieldType::Bool,
        required: false,
        meaning: "When true, ensures <w:trackRevisions/> is present in word/settings.xml.",
    },
];

/// The title of an edit list's JSON Schema.
const LIST_TITLE: &str = "Edit list";

/// The description of an edit list's JSON Schema.
const LIST_MEANING: &str = "The patch of a DOCX file after XML Patch (RFC 5261): a list of operations, made all or none, each an object with its verb in op, its target in part, at, text and pos, and its content in value, file, comment or inline. Every target names the file as it was before the list. An operation that changes a node conflicts with every other operation on that node or inside it; several adds at one place keep the order of the list.";

/// The JSON Schema of an edit list, in JSON Schema 2020-12: a list of objects with the fields
/// that [`parse`] reads, their JSON types, which of them every operation has and what each
/// means. Which fields fit together, and a field's value, may still be refused by [`parse`]
/// and by the plan of the list, such as an `at` that names no node.
#[must_use]
pub fn list_schema() -> Value {
    let array_schema = object([
        ("type", Value::from("array")),
        ("items", object_schema(FIELDS, None)),
    ]);
    let mut envelope_props = Map::new();
    envelope_props.insert(
        "track_changes".to_owned(),
        object_schema(
            TRACK_CHANGES_FIELDS,
            Some("Optional tracked-change authoring settings applied to all content edits in the list."),
        ),
    );
    envelope_props.insert("edits".to_owned(), array_schema.clone());
    let mut envelope_schema = Map::new();
    envelope_schema.insert("type".to_owned(), Value::from("object"));
    envelope_schema.insert("properties".to_owned(), Value::Object(envelope_props));
    envelope_schema.insert(
        "required".to_owned(),
        Value::Array(vec![Value::from("edits")]),
    );
    envelope_schema.insert("additionalProperties".to_owned(), Value::Bool(false));
    object([
        (
            "$schema",
            Value::from("https://json-schema.org/draft/2020-12/schema"),
        ),
        ("title", Value::from(LIST_TITLE)),
        ("description", Value::from(LIST_MEANING)),
        (
            "oneOf",
            Value::Array(vec![array_schema, Value::Object(envelope_schema)]),
        ),
    ])
}

/// The JSON Schema of an object of `fields`, described by `meaning`.
fn object_schema(fields: &[Field], meaning: Option<&str>) -> Value {
    let properties = fields
        .iter()
        .map(|field| (field.name.to_owned(), field.schema()))
        .collect();
    let required = fields
        .iter()
        .filter(|field| field.required)
        .map(|field| Value::from(field.name))
        .collect();
    let mut schema = Map::new();
    if let Some(meaning) = meaning {
        schema.insert("description".to_owned(), Value::from(meaning));
    }
    schema.insert("type".to_owned(), Value::from("object"));
    schema.insert("properties".to_owned(), Value::Object(properties));
    schema.insert("required".to_owned(), Value::Array(required));
    schema.insert("additionalProperties".to_owned(), Value::Bool(false));
    Value::Object(schema)
}

impl Field {
    /// The JSON Schema of the field's value.
    fn schema(&self) -> Value {
        match self.value {
            FieldType::Text => object([
                ("type", Value::from("string")),
                ("description", Value::from(self.meaning)),
            ]),
            FieldType::Bool => object([
                ("type", Value::from("boolean")),
                ("description", Value::from(self.meaning)),
            ]),
            FieldType::Word(words) => object([
                ("enum", words.iter().copied().map(Value::from).collect()),
                ("description", Value::from(self.meaning)),
            ]),
            FieldType::Object(fields) => object_schema(fields, Some(self.meaning)),
        }
    }
}

/// A JSON object of `entries`.
fn object<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// The words `words`, separated by commas, for a message.
struct Words(&'static [&'static str]);

impl fmt::Display for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, word) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            f.write_str(word)?;
        }
        Ok(())
    }
}

/// What an edit list takes from its caller besides its JSON.
#[derive(Clone, Copy)]
pub struct ListContext<'c> {
    /// The author of each comment without an `author` field, such as the value of
    /// `foffice edit --author`; with none, such a comment is refused.
    pub author: Option<&'c str>,
    /// The date of each comment without a `date` field, such as the value of
    /// `foffice edit --date` or the time of the call, as Word writes a date on every comment;
    /// with none, such a comment has no date.
    pub date: Option<&'c str>,
    /// Reads the file that a `file` field names, or gives why it does not read.
    pub read_file: &'c dyn Fn(&str) -> Result<Vec<u8>, String>,
}

impl Default for ListContext<'_> {
    /// No author, no date and no files.
    fn default() -> Self {
        Self {
            author: None,
            date: None,
            read_file: &no_files,
        }
    }
}

/// The reader of files of a caller that gives none.
fn no_files(_: &str) -> Result<Vec<u8>, String> {
    Err("the caller reads no files".to_owned())
}

impl fmt::Debug for ListContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListContext")
            .field("author", &self.author)
            .field("date", &self.date)
            .finish_non_exhaustive()
    }
}

/// Why bytes are not an edit list.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ListError {
    /// The list is larger than [`EditLimits::max_list_bytes`].
    TooLarge {
        /// The limit.
        limit: usize,
    },
    /// The list holds more operations than [`EditLimits::max_edits`].
    TooManyEdits {
        /// The limit.
        limit: usize,
    },
    /// The bytes are not JSON: the JSON reader's message, with the line and the column.
    Json(String),
    /// The JSON is not a list.
    NotAList,
    /// One entry of the list, by its index from 0, is not an operation.
    Entry {
        /// The entry's index.
        index: usize,
        /// What is wrong with it.
        fault: EntryFault,
    },
}

/// What is wrong with one entry of an edit list.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EntryFault {
    /// The entry, or the value of a field that takes an object, is not an object.
    NotAnObject {
        /// The field, or none for the entry.
        field: Option<&'static str>,
    },
    /// The entry has no `op` text.
    NoOperation,
    /// The entry's `op` is not a verb.
    UnknownOperation(String),
    /// The entry lacks a field that it needs, or one has a value of another JSON type.
    Field {
        /// The object that holds the field, such as `comment`, or none for the entry.
        object: Option<&'static str>,
        /// The field.
        field: &'static str,
    },
    /// The entry has a field that it does not take.
    UnknownField {
        /// The object that holds the field, such as `comment`, or none for the entry.
        object: Option<&'static str>,
        /// The field.
        field: String,
    },
    /// The `at` in the form of an address is not an address.
    Address(AddressError),
    /// The `at` is not a path.
    Path(PathError),
    /// The `pos` is not a position.
    Position(String),
    /// The entry has more than one of `value`, `file`, `comment` and `inline`.
    TwoPayloads,
    /// A comment has no `author` field, and the caller gives no author.
    NoAuthor,
    /// A `cx` or a `cy` is not a length.
    Length(&'static str),
    /// A file does not read: the field that names it and why, from the caller's reader.
    File {
        /// The field.
        field: &'static str,
        /// Why it does not read.
        why: String,
    },
    /// A file is larger than [`EditLimits::max_file_bytes`].
    FileTooLarge {
        /// The limit.
        limit: usize,
    },
    /// The file of `inline` is not an image that it inserts.
    Image(ImageError),
}

impl fmt::Display for ListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { limit } => write!(
                f,
                "the edit list is larger than {limit} bytes: split it into several lists"
            ),
            Self::TooManyEdits { limit } => write!(
                f,
                "the edit list holds more than {limit} edits: split it into several lists"
            ),
            Self::Json(message) => write!(f, "the edit list is not JSON: {message}"),
            Self::NotAList => {
                f.write_str("the edit list must be a JSON list of operations: [{\"op\": ...}, ...]")
            }
            Self::Entry { index, fault } => write!(f, "edit {index} of the list (from 0): {fault}"),
        }
    }
}

/// The name of the field `field` of `object`, for a message.
struct FieldName<'n> {
    object: Option<&'static str>,
    field: &'n str,
}

impl fmt::Display for FieldName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.object {
            Some(object) => write!(f, "\"{object}.{}\"", self.field),
            None => write!(f, "\"{}\"", self.field),
        }
    }
}

impl fmt::Display for EntryFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnObject { field: None } => {
                f.write_str("an edit must be a JSON object such as {\"op\": \"replace\", ...}")
            }
            Self::NotAnObject { field: Some(field) } => {
                write!(f, "the field \"{field}\" must be a JSON object")
            }
            Self::NoOperation => write!(
                f,
                "the edit has no \"op\" text: give one of {}",
                Words(VERB_NAMES)
            ),
            Self::UnknownOperation(operation) => write!(
                f,
                "{operation} is not a verb: give one of {}",
                Words(VERB_NAMES)
            ),
            Self::Field { object, field } => write!(
                f,
                "the edit needs the field {} as {}",
                FieldName {
                    object: *object,
                    field
                },
                field_type(*object, field)
            ),
            Self::UnknownField { object, field } => write!(
                f,
                "the edit has the field {}, which it does not take",
                FieldName {
                    object: *object,
                    field
                }
            ),
            Self::Address(error) => error.fmt(f),
            Self::Path(error) => error.fmt(f),
            Self::Position(position) => write!(
                f,
                "{position} is not a position: give one of {}",
                Words(POSITION_NAMES)
            ),
            Self::TwoPayloads => f.write_str(
                "the edit has more than one of value, file, comment, inline and resolved: give one",
            ),
            Self::NoAuthor => f.write_str(
                "a comment needs an author: supply a default author or an \"author\" field in the comment",
            ),
            Self::Length(field) => write!(
                f,
                "the field \"inline.{field}\" must be a length: a whole number of EMUs, or a number with its unit, such as 8cm, 3in or 144pt"
            ),
            Self::File { field, why } => write!(f, "the file of \"{field}\" does not read: {why}"),
            Self::FileTooLarge { limit } => {
                write!(f, "the file is larger than {limit} bytes: save it smaller")
            }
            Self::Image(error) => error.fmt(f),
        }
    }
}

/// A parsed JSON edit list: optional tracked-change authoring settings and the operations.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParsedList {
    /// Tracked-change settings from the top-level `"track_changes"` object, when present.
    pub track_changes: Option<TrackChanges>,
    /// The parsed operations in order.
    pub operations: Vec<Operation>,
}

/// The JSON type of the field `field` of `object`, for a message.
fn field_type(object: Option<&str>, field: &str) -> &'static str {
    let fields = match object {
        None => FIELDS,
        Some("track_changes") => TRACK_CHANGES_FIELDS,
        Some(object) => FIELDS
            .iter()
            .find_map(|known| match known.value {
                FieldType::Object(fields) if known.name == object => Some(fields),
                _ => None,
            })
            .unwrap_or(FIELDS),
    };
    match fields
        .iter()
        .find(|known| known.name == field)
        .map(|known| known.value)
    {
        Some(FieldType::Object(_)) => "an object",
        Some(FieldType::Bool) => "a boolean",
        Some(FieldType::Text | FieldType::Word(_)) | None => "a text",
    }
}

impl std::error::Error for ListError {}

/// Reads the edit list `json` in either its array form (`[ ... ]`) or object form
/// (`{ "track_changes": { ... }, "edits": [ ... ] }`), with the author and the files of `context`.
///
/// # Errors
///
/// Returns [`ListError`] for a list beyond `limits`, for bytes that are not a valid JSON edit
/// list, or for an invalid operation entry with its index.
pub fn parse(
    json: &[u8],
    limits: &EditLimits,
    context: &ListContext<'_>,
) -> Result<ParsedList, ListError> {
    if json.len() > limits.max_list_bytes {
        return Err(ListError::TooLarge {
            limit: limits.max_list_bytes,
        });
    }
    let value: Value =
        serde_json::from_slice(json).map_err(|error| ListError::Json(error.to_string()))?;
    let (track_changes, entries) = list_parts(&value)?;
    let track_changes = match track_changes {
        None => None,
        Some(Value::Object(tc)) => Some(
            parse_track_changes(tc, context)
                .map_err(|fault| ListError::Entry { index: 0, fault })?,
        ),
        Some(_) => {
            return Err(ListError::Entry {
                index: 0,
                fault: EntryFault::NotAnObject {
                    field: Some("track_changes"),
                },
            });
        }
    };
    let entries = entries.ok_or(ListError::NotAList)?;
    if entries.len() > limits.max_edits {
        return Err(ListError::TooManyEdits {
            limit: limits.max_edits,
        });
    }
    let operations = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            operation(entry, limits, context).map_err(|fault| ListError::Entry { index, fault })
        })
        .collect::<Result<Vec<Operation>, ListError>>()?;
    Ok(ParsedList {
        track_changes,
        operations,
    })
}

/// The parts of the edit list `value` in either of its forms, an array of entries or an object
/// with `edits` and, if it has one, `track_changes`: the value of `track_changes`, and the
/// entries, none for an object without an array of `edits` and for a value of another kind.
///
/// # Errors
///
/// [`ListError::Entry`] for an object with another field.
fn list_parts(value: &Value) -> Result<(Option<&Value>, Option<&Vec<Value>>), ListError> {
    match value {
        Value::Array(entries) => Ok((None, Some(entries))),
        Value::Object(obj) => {
            if let Some(unknown) = obj
                .keys()
                .find(|k| !matches!(k.as_str(), "track_changes" | "edits"))
            {
                return Err(ListError::Entry {
                    index: 0,
                    fault: EntryFault::UnknownField {
                        object: None,
                        field: unknown.clone(),
                    },
                });
            }
            let entries = match obj.get("edits") {
                Some(Value::Array(entries)) => Some(entries),
                _ => None,
            };
            Ok((obj.get("track_changes"), entries))
        }
        _ => Ok((None, None)),
    }
}

/// The files that the edit list `list` names, which its caller reads, each once, in the order of
/// the list: the `file` of an entry, whose bytes are a whole part, and the `file` of an `inline`
/// picture. A list that does not read names none, and [`parse`] refuses it.
#[must_use]
pub fn list_files(list: &Value) -> Vec<String> {
    let Ok((_, Some(entries))) = list_parts(list) else {
        return Vec::new();
    };
    let mut files: Vec<String> = Vec::new();
    for entry in entries {
        let inline = entry.get("inline").and_then(|inline| inline.get("file"));
        for file in [entry.get("file"), inline].into_iter().flatten() {
            if let Some(file) = file.as_str()
                && !files.iter().any(|known| known == file)
            {
                files.push(file.to_owned());
            }
        }
    }
    files
}

/// Parses a `"track_changes"` object from the envelope form of an edit list.
fn parse_track_changes(
    fields: &Map<String, Value>,
    context: &ListContext<'_>,
) -> Result<TrackChanges, EntryFault> {
    let object = Some("track_changes");
    known_fields(fields, TRACK_CHANGES_FIELDS, object)?;
    let author = optional_text(fields, "author", object)?
        .or(context.author)
        .filter(|value| !value.trim().is_empty())
        .ok_or(EntryFault::NoAuthor)?;
    let mut tc = TrackChanges::new(author.to_owned());
    tc.date = optional_text(fields, "date", object)?.map(str::to_owned);
    tc.enable_in_settings = optional_bool(fields, "enable_in_settings", object)?.unwrap_or(false);
    Ok(tc)
}

/// The operation of one entry.
fn operation(
    entry: &Value,
    limits: &EditLimits,
    context: &ListContext<'_>,
) -> Result<Operation, EntryFault> {
    let Value::Object(fields) = entry else {
        return Err(EntryFault::NotAnObject { field: None });
    };
    let verb = fields
        .get("op")
        .and_then(Value::as_str)
        .ok_or(EntryFault::NoOperation)?;
    let verb = VERBS
        .into_iter()
        .find(|known| known.name() == verb)
        .ok_or_else(|| EntryFault::UnknownOperation(verb.to_owned()))?;
    known_fields(fields, FIELDS, None)?;
    let mut operation = Operation::new(verb);
    operation.part = optional_text(fields, "part", None)?.map(str::to_owned);
    operation.at = optional_text(fields, "at", None)?.map(at).transpose()?;
    operation.text = optional_text(fields, "text", None)?.map(str::to_owned);
    operation.pos = optional_text(fields, "pos", None)?
        .map(|pos| {
            POSITIONS
                .into_iter()
                .find(|known| known.name() == pos)
                .ok_or_else(|| EntryFault::Position(pos.to_owned()))
        })
        .transpose()?;
    operation.expect = optional_text(fields, "expect", None)?.map(str::to_owned);
    operation.rel = optional_object(fields, "rel", REL_FIELDS)?
        .map(|rel| {
            Ok::<_, EntryFault>(NewRelationship::new(
                text(rel, "from", Some("rel"))?.to_owned(),
                text(rel, "id", Some("rel"))?.to_owned(),
            ))
        })
        .transpose()?;
    let payloads = ["value", "file", "comment", "inline", "resolved"]
        .iter()
        .filter(|field| fields.contains_key(**field))
        .count();
    if payloads > 1 {
        return Err(EntryFault::TwoPayloads);
    }
    operation.payload = parse_payload(fields, limits, context)?;
    Ok(operation)
}

fn parse_payload(
    fields: &Map<String, Value>,
    limits: &EditLimits,
    context: &ListContext<'_>,
) -> Result<Option<Payload>, EntryFault> {
    if let Some(value) = optional_text(fields, "value", None)? {
        Ok(Some(Payload::Value(value.to_owned())))
    } else if let Some(file) = optional_text(fields, "file", None)? {
        Ok(Some(Payload::File(read_file(
            file, "file", limits, context,
        )?)))
    } else if let Some(comment_fields) = optional_object(fields, "comment", COMMENT_FIELDS)? {
        Ok(Some(Payload::Comment(comment(comment_fields, context)?)))
    } else if let Some(inline_fields) = optional_object(fields, "inline", INLINE_FIELDS)? {
        Ok(Some(Payload::Inline(inline(
            inline_fields,
            limits,
            context,
        )?)))
    } else if let Some(resolved) = optional_bool(fields, "resolved", None)? {
        Ok(Some(Payload::Resolved(resolved)))
    } else {
        Ok(None)
    }
}

/// The node or review target of an `at`: `revisions`, `revision:<id>`, `comment:<id>`,
/// an address when it has the form of one, else a path.
fn at(value: &str) -> Result<At, EntryFault> {
    if value == "revisions" {
        Ok(At::AllRevisions)
    } else if let Some(id) = value.strip_prefix("revision:")
        && !id.is_empty()
    {
        Ok(At::Revision(id.to_owned()))
    } else if let Some(id) = value.strip_prefix("comment:")
        && !id.is_empty()
    {
        Ok(At::Comment(id.to_owned()))
    } else if looks_like_address(value) {
        value
            .parse::<Address>()
            .map(At::Address)
            .map_err(EntryFault::Address)
    } else {
        value
            .parse::<Path>()
            .map(At::Path)
            .map_err(EntryFault::Path)
    }
}

/// Whether `value` has the form of an address: steps of a letter of a block, a row or a cell
/// followed by digits, joined by `/`, such as `t2/r4/c1/p1`.
fn looks_like_address(value: &str) -> bool {
    value.split('/').all(|step| {
        let mut chars = step.chars();
        matches!(chars.next(), Some('p' | 't' | 'r' | 'c'))
            && !chars.as_str().is_empty()
            && chars.all(|character| character.is_ascii_digit())
    })
}

/// A comment, by its author or else the caller's, with its date or else the caller's.
fn comment(fields: &Map<String, Value>, context: &ListContext<'_>) -> Result<Comment, EntryFault> {
    let object = Some("comment");
    let author = optional_text(fields, "author", object)?
        .or(context.author)
        .filter(|value| !value.trim().is_empty())
        .ok_or(EntryFault::NoAuthor)?;
    let mut comment = Comment::new(author.to_owned(), text(fields, "value", object)?.to_owned());
    comment.initials = optional_text(fields, "initials", object)?.map(str::to_owned);
    comment.date = (optional_text(fields, "date", object)?)
        .or(context.date)
        .map(str::to_owned);
    Ok(comment)
}

/// A picture in line with the text, from the file that the caller reads.
fn inline(
    fields: &Map<String, Value>,
    limits: &EditLimits,
    context: &ListContext<'_>,
) -> Result<Inline, EntryFault> {
    let object = Some("inline");
    let descr = text(fields, "descr", object)?.to_owned();
    let cx = length(fields, "cx")?;
    let cy = length(fields, "cy")?;
    let data = read_file(
        text(fields, "file", object)?,
        "inline.file",
        limits,
        context,
    )?;
    let image = image_file(data, limits).map_err(EntryFault::Image)?;
    let mut inline = Inline::new(image, descr);
    inline.cx = cx;
    inline.cy = cy;
    Ok(inline)
}

/// The bytes of the file `name` of the field `field`, which the caller reads.
fn read_file(
    name: &str,
    field: &'static str,
    limits: &EditLimits,
    context: &ListContext<'_>,
) -> Result<Vec<u8>, EntryFault> {
    let data = (context.read_file)(name).map_err(|why| EntryFault::File { field, why })?;
    if data.len() > limits.max_file_bytes {
        return Err(EntryFault::FileTooLarge {
            limit: limits.max_file_bytes,
        });
    }
    Ok(data)
}

/// The length of the field `name` of `inline`, if it has it: a whole number of EMUs or a
/// universal measure, such as `8cm`.
fn length(fields: &Map<String, Value>, name: &'static str) -> Result<Option<Length>, EntryFault> {
    optional_text(fields, name, Some("inline"))?
        .map(|value| {
            let emus = match value.parse::<i64>() {
                Ok(emus) => Some(emus),
                Err(_) => universal_measure(value, EMUS_PER_INCH),
            };
            emus.and_then(Length::from_emus)
                .ok_or(EntryFault::Length(name))
        })
        .transpose()
}

/// Checks that each field of `fields`, of `object`, is one of `known`.
fn known_fields(
    fields: &Map<String, Value>,
    known: &[Field],
    object: Option<&'static str>,
) -> Result<(), EntryFault> {
    match fields
        .keys()
        .find(|field| !known.iter().any(|known| known.name == *field))
    {
        Some(field) => Err(EntryFault::UnknownField {
            object,
            field: field.clone(),
        }),
        None => Ok(()),
    }
}

/// The object of the field `name`, whose fields are `known`, if the entry has it.
fn optional_object<'v>(
    fields: &'v Map<String, Value>,
    name: &'static str,
    known: &[Field],
) -> Result<Option<&'v Map<String, Value>>, EntryFault> {
    let Some(value) = fields.get(name) else {
        return Ok(None);
    };
    let Value::Object(object) = value else {
        return Err(EntryFault::NotAnObject { field: Some(name) });
    };
    known_fields(object, known, Some(name))?;
    Ok(Some(object))
}

/// The boolean of the field `name` of `object`, if it has it.
fn optional_bool(
    fields: &Map<String, Value>,
    name: &'static str,
    object: Option<&'static str>,
) -> Result<Option<bool>, EntryFault> {
    fields
        .get(name)
        .map(|value| {
            value.as_bool().ok_or(EntryFault::Field {
                object,
                field: name,
            })
        })
        .transpose()
}

/// The text of the field `name` of `object`, if it has it.
fn optional_text<'v>(
    fields: &'v Map<String, Value>,
    name: &'static str,
    object: Option<&'static str>,
) -> Result<Option<&'v str>, EntryFault> {
    fields
        .get(name)
        .map(|value| {
            value.as_str().ok_or(EntryFault::Field {
                object,
                field: name,
            })
        })
        .transpose()
}

/// The text of the field `name` of `object`.
fn text<'v>(
    fields: &'v Map<String, Value>,
    name: &'static str,
    object: Option<&'static str>,
) -> Result<&'v str, EntryFault> {
    fields
        .get(name)
        .and_then(Value::as_str)
        .ok_or(EntryFault::Field {
            object,
            field: name,
        })
}
