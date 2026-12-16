//! The hyperlinks of a redline that a change touches, written as HYPERLINK fields.
//!
//! A comparison of two documents writes each hyperlink that a change touches as a HYPERLINK
//! field: a hyperlink with a change inside its text, or one that a change inserts or deletes
//! whole. The field's result holds the hyperlink's content with its change marks, so that each
//! mark stands at the level of the paragraph; a hyperlink inserted or deleted whole is one mark
//! around the whole field. A hyperlink that no change touches stays as it is.
//!
//! The field's instruction is `HYPERLINK`, then the target in quotes when the hyperlink has
//! one, `\l` and the bookmark in quotes when it has one, `\t` and the target frame in quotes
//! when it has one, `\o` and the tooltip in quotes when it has one, and `\h` when its
//! `w:history` is off or absent.
//! The runs of the field's characters and instruction carry no properties.

use f_office_opc::Package;
use f_office_xml::{Document as XmlDoc, Error as XmlError, NodeId, XmlPart, escaped};

use super::import::RELATIONSHIP_ATTRIBUTES;
use super::markup::{Names, place, replace_node, start_tag};
use super::stage::Stage;
use super::{W_NS, editable, package_error, part_error};
use crate::Warned;
use crate::edit::{EditError, EditLimits, Edited};

/// The redline `edited` with each hyperlink of its main part that a change touches written as
/// a HYPERLINK field. Its expected text blocks are none when a hyperlink changed, as for any
/// change of the main part's XML whose effect on the blocks F-Office does not know.
///
/// # Errors
///
/// Returns [`EditError`] when the redline's package or main part does not read, or when the
/// package cannot be written with the new main part.
pub(super) fn with_touched_hyperlinks_as_fields(
    edited: Warned<Edited>,
    limits: &EditLimits,
) -> Result<Warned<Edited>, EditError> {
    let docx = &edited.value.docx;
    let package = Package::open(docx, &limits.package).map_err(package_error)?;
    let main = package.main_document().map_err(package_error)?;
    let Some(mut part) = editable(package.part(&main), &limits.package.xml)? else {
        return Ok(edited);
    };
    let relationships = &package
        .relationships(&main)
        .map_err(package_error)?
        .relationships;
    let target = |id: &str| {
        relationships
            .iter()
            .find(|relationship| relationship.id == id && relationship.external)
            .map(|relationship| relationship.target.clone())
    };
    if !touched_hyperlinks_as_fields(&mut part, &target).map_err(part_error)? {
        return Ok(edited);
    }
    let mut stage = Stage::new(docx, &package);
    stage.edited(&main, part);
    let Some(docx) = stage.written()? else {
        return Ok(edited);
    };
    Ok(Warned::new(
        Edited {
            docx,
            expected: None,
        },
        edited.warnings,
    ))
}

#[cfg(test)]
mod tests;

/// Elements that may stand between the marks of a hyperlink's content without making it
/// content that no mark covers: range markers and proofing marks.
const MARKERS: [&str; 8] = [
    "bookmarkStart",
    "bookmarkEnd",
    "commentRangeStart",
    "commentRangeEnd",
    "permStart",
    "permEnd",
    "proofErr",
    "lastRenderedPageBreak",
];

/// A change mark that holds content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Inserted,
    Deleted,
}

impl Mark {
    fn of(doc: &XmlDoc, node: NodeId) -> Option<Self> {
        if doc.is(node, W_NS, "ins") {
            Some(Self::Inserted)
        } else if doc.is(node, W_NS, "del") {
            Some(Self::Deleted)
        } else {
            None
        }
    }
}

/// How a change touches a hyperlink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Touch {
    /// A mark around the hyperlink holds it whole: the field goes inside that mark.
    Within(Mark),
    /// Each piece of the hyperlink's content is inside a mark of one kind: one mark of that
    /// kind, with the attributes of the first, goes around the whole field.
    Whole(Mark),
    /// Marks inside the hyperlink's content, and content outside them: the field's characters
    /// stand outside every mark.
    Inside,
}

/// A hyperlink that a change touches, and the HYPERLINK field that takes its place.
struct Field {
    link: NodeId,
    /// The start and end tags of the mark around the whole field, when one goes around it.
    mark: Option<(String, String)>,
    /// The runs of the field's begin character, its instruction and its separator.
    before: String,
    /// The run of the field's end character.
    end: String,
    /// The nodes of the hyperlink's content that make the field's result, in order.
    result: Vec<NodeId>,
}

impl Field {
    /// Puts the field in place of its hyperlink in `part`: its runs, with the nodes of its
    /// result moved between the separator and the end character, inside the mark around the
    /// whole field when one goes around it.
    fn write(&self, part: &mut XmlPart) -> Result<(), XmlError> {
        let link = part.key(self.link);
        let (parent, index) = place(part, link)?;
        let runs = format!("{}{}", self.before, self.end);
        let frame = match &self.mark {
            Some((open, close)) => format!("{open}{runs}{close}"),
            None => runs,
        };
        let added = part.replace_children(parent, index..index, &frame)?;
        let (holder, mut at) = match (&self.mark, added.first()) {
            (Some(_), Some(&mark)) => (mark, part.child_count(mark).saturating_sub(1)),
            (Some(_), None) => return Err(XmlError::NoSuchNode),
            (None, _) => (parent, (index + added.len()).saturating_sub(1)),
        };
        for &node in &self.result {
            part.move_node(part.key(node), holder, at)?;
            at += 1;
        }
        replace_node(part, link, "")
    }
}

/// Writes each hyperlink of `part`, the main part of a redline, that a change touches as a
/// HYPERLINK field; whether a change touched one. `target` gives the target of a relationship
/// of the part by its ID.
///
/// # Errors
///
/// Returns [`XmlError`] when a field cannot be put in place of its hyperlink.
fn touched_hyperlinks_as_fields(
    part: &mut XmlPart,
    target: &dyn Fn(&str) -> Option<String>,
) -> Result<bool, XmlError> {
    let Ok(root) = part.original().root() else {
        return Ok(false);
    };
    let mut fields = Vec::new();
    visit(part, root, None, target, &mut fields);
    for field in &fields {
        field.write(part)?;
    }
    Ok(!fields.is_empty())
}

fn visit(
    part: &XmlPart,
    node: NodeId,
    outer: Option<Mark>,
    target: &dyn Fn(&str) -> Option<String>,
    fields: &mut Vec<Field>,
) {
    let doc = part.original();
    for child in doc.child_elements(node) {
        if doc.is(child, W_NS, "hyperlink") {
            if let Some(field) = field_of(part, child, outer, target) {
                fields.push(field);
            }
            continue;
        }
        visit(part, child, Mark::of(doc, child).or(outer), target, fields);
    }
}

/// How a change touches the hyperlink `link` inside the mark `outer`, if one does.
fn touch(doc: &XmlDoc, link: NodeId, outer: Option<Mark>) -> Option<Touch> {
    if let Some(mark) = outer {
        return Some(Touch::Within(mark));
    }
    let mut kinds = doc.child_elements(link).filter_map(|child| {
        Mark::of(doc, child).map(Some).or_else(|| {
            let marker = MARKERS.iter().any(|name| doc.is(child, W_NS, name));
            (!marker).then_some(None)
        })
    });
    let first = kinds.next()?;
    if let Some(mark) = first
        && kinds.all(|kind| kind == Some(mark))
    {
        return Some(Touch::Whole(mark));
    }
    has_mark(doc, link).then_some(Touch::Inside)
}

fn has_mark(doc: &XmlDoc, node: NodeId) -> bool {
    doc.child_elements(node)
        .any(|child| Mark::of(doc, child).is_some() || has_mark(doc, child))
}

fn field_of(
    part: &XmlPart,
    link: NodeId,
    outer: Option<Mark>,
    target: &dyn Fn(&str) -> Option<String>,
) -> Option<Field> {
    let doc = part.original();
    let touch = touch(doc, link, outer)?;
    let instruction = instruction(doc, link, target)?;
    let names = Names::of(doc, link);
    let result = match touch {
        Touch::Whole(_) => doc
            .child_elements(link)
            .map(|child| {
                if Mark::of(doc, child).is_some() {
                    inner(doc, child)
                } else {
                    Some(vec![child])
                }
            })
            .collect::<Option<Vec<_>>>()?
            .concat(),
        Touch::Within(_) | Touch::Inside => inner(doc, link)?,
    };
    let deleted = matches!(
        touch,
        Touch::Within(Mark::Deleted) | Touch::Whole(Mark::Deleted)
    );
    let mark = match touch {
        Touch::Whole(mark) => {
            let first = doc
                .child_elements(link)
                .find(|child| Mark::of(doc, *child) == Some(mark))?;
            let close = format!("</{}{}>", names.prefix, local(mark));
            Some((start_tag(part, first)?, close))
        }
        Touch::Within(_) | Touch::Inside => None,
    };
    Some(Field {
        link,
        mark,
        before: names.before_result(&instruction, deleted),
        end: names.character("end"),
        result,
    })
}

/// The children of `node` from its first child element to its last one; none for an element
/// without child elements.
fn inner(doc: &XmlDoc, node: NodeId) -> Option<Vec<NodeId>> {
    let children = doc.children(node);
    let first = (children.iter()).position(|&child| doc.element(child).is_some())?;
    let last = (children.iter()).rposition(|&child| doc.element(child).is_some())?;
    children.get(first..=last).map(<[NodeId]>::to_vec)
}

const fn local(mark: Mark) -> &'static str {
    match mark {
        Mark::Inserted => "ins",
        Mark::Deleted => "del",
    }
}

/// The instruction of the field of `link`; none for a hyperlink that names neither a target
/// nor a bookmark.
fn instruction(
    doc: &XmlDoc,
    link: NodeId,
    target: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let address = RELATIONSHIP_ATTRIBUTES
        .iter()
        .find_map(|namespace| doc.attribute(link, Some(namespace), "id"))
        .and_then(target);
    let bookmark = doc.attribute(link, Some(W_NS), "anchor");
    if address.is_none() && bookmark.is_none() {
        return None;
    }
    let mut out = String::from("HYPERLINK");
    if let Some(address) = &address {
        push_argument(&mut out, None, address);
    }
    if let Some(bookmark) = bookmark {
        push_argument(&mut out, Some("\\l"), bookmark);
    }
    for (switch, attribute) in [("\\t", "tgtFrame"), ("\\o", "tooltip")] {
        if let Some(value) = doc.attribute(link, Some(W_NS), attribute) {
            push_argument(&mut out, Some(switch), value);
        }
    }
    let history = doc
        .attribute(link, Some(W_NS), "history")
        .is_some_and(|value| f_office_docx::on_off::read(value) == Some(true));
    if !history {
        out.push_str(" \\h");
    }
    Some(out)
}

/// Appends ` SWITCH "VALUE"` to a field instruction, with each quote and backslash of the
/// value escaped by a backslash.
fn push_argument(out: &mut String, switch: Option<&str>, value: &str) {
    if let Some(switch) = switch {
        out.push(' ');
        out.push_str(switch);
    }
    out.push_str(" \"");
    for ch in value.chars() {
        if matches!(ch, '"' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
}

impl Names {
    fn character(&self, kind: &str) -> String {
        let Self {
            prefix,
            attribute,
            declaration,
        } = self;
        format!(
            "<{prefix}r><{prefix}fldChar{declaration} {attribute}fldCharType=\"{kind}\"/></{prefix}r>"
        )
    }

    /// The runs of a field before its result: its begin character, its instruction
    /// `instruction`, in a deleted instruction when `deleted`, and its separator.
    fn before_result(&self, instruction: &str, deleted: bool) -> String {
        let prefix = &self.prefix;
        let element = if deleted { "delInstrText" } else { "instrText" };
        format!(
            "{}<{prefix}r><{prefix}{element}>{}</{prefix}{element}></{prefix}r>{}",
            self.character("begin"),
            escaped(instruction),
            self.character("separate"),
        )
    }
}
