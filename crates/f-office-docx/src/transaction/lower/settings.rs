//! The switch of tracked changes in a document's settings part (`w:trackRevisions`, ECMA-376
//! Part 1, 17.15.1.89): whether Word records the edits of the document as tracked changes, and
//! the switch turned on and off.

use f_office_xml::{NodeKey, XmlPart, escaped};

use super::super::{Refusal, SourceParts};
use super::Work;
use crate::kinds;
use crate::ns::{REL_SETTINGS, W};
use crate::on_off::on_unless_0_or_false;

/// The elements of the settings (`CT_Settings`) that come before `w:trackRevisions` in the
/// order of the schema of the transitional conformance.
const BEFORE_TRACK_REVISIONS: [&str; 31] = [
    "writeProtection",
    "view",
    "zoom",
    "removePersonalInformation",
    "removeDateAndTime",
    "doNotDisplayPageBoundaries",
    "displayBackgroundShape",
    "printPostScriptOverText",
    "printFractionalCharacterWidth",
    "printFormsData",
    "embedTrueTypeFonts",
    "embedSystemFonts",
    "saveSubsetFonts",
    "saveFormsData",
    "mirrorMargins",
    "alignBordersAndEdges",
    "bordersDoNotSurroundHeader",
    "bordersDoNotSurroundFooter",
    "gutterAtTop",
    "hideSpellingErrors",
    "hideGrammaticalErrors",
    "activeWritingStyle",
    "proofState",
    "formsDesign",
    "attachedTemplate",
    "linkStyles",
    "stylePaneFormatFilter",
    "stylePaneSortMethod",
    "documentType",
    "mailMerge",
    "revisionView",
];

/// The switch element of the settings part `part` and its index among the settings, if the
/// part holds one.
fn switch(part: &XmlPart) -> Option<(usize, NodeKey)> {
    let root = part.root_element().ok()?;
    part.children(root)
        .enumerate()
        .find(|(_, child)| part.is(*child, W, "trackRevisions"))
}

/// Whether the settings part `part` turns tracked changes on: it holds the switch, and the
/// switch's value does not turn it off, which only `0` and `false` do, as for the other
/// settings.
pub(crate) fn tracks_revisions(part: &XmlPart) -> bool {
    switch(part).is_some_and(|(_, node)| on_unless_0_or_false(part.attribute(node, Some(W), "val")))
}

/// Turns tracked changes on in the settings part `part`, as the element `<w:trackRevisions/>`
/// in its place among the settings, or off, without the element. A part that is already so
/// stays as it is. The element takes the prefix that binds the WordprocessingML namespace in
/// the part, or declares `namespace`, the URI of that namespace in the package's conformance.
///
/// # Errors
///
/// Returns the refusal of the XML part when the part has no root element or refuses the
/// change.
pub(crate) fn set_track_revisions(
    part: &mut XmlPart,
    on: bool,
    namespace: &str,
) -> Result<(), Refusal> {
    let root = part.root_element()?;
    let found = switch(part);
    match (found, on) {
        (None, false) => Ok(()),
        (Some((index, _)), false) => {
            part.replace_children(root, index..index + 1, "")?;
            Ok(())
        }
        (Some(_), true) if tracks_revisions(part) => Ok(()),
        (Some((index, _)), true) => {
            let element = switch_markup(part, root, namespace);
            part.replace_children(root, index..index + 1, &element)?;
            Ok(())
        }
        (None, true) => {
            let index = part
                .children(root)
                .enumerate()
                .filter(|(_, child)| {
                    BEFORE_TRACK_REVISIONS
                        .iter()
                        .any(|local| part.is(*child, W, local))
                })
                .last()
                .map_or(0, |(index, _)| index + 1);
            let element = switch_markup(part, root, namespace);
            part.replace_children(root, index..index, &element)?;
            Ok(())
        }
    }
}

/// The markup of the switch that turns tracked changes on, written among the children of
/// `root`: with the prefix that binds the WordprocessingML namespace there, or with a
/// declaration of `namespace`, the URI of that namespace in the package's conformance.
fn switch_markup(part: &XmlPart, root: NodeKey, namespace: &str) -> String {
    part.qualified_name(root, W, "trackRevisions").map_or_else(
        || format!(r#"<w:trackRevisions xmlns:w="{}"/>"#, escaped(namespace)),
        |name| format!("<{name}/>"),
    )
}

/// Whether the settings part of the source whose other parts are `parts` turns tracked changes
/// on.
pub(crate) fn parts_track_revisions(parts: &SourceParts) -> bool {
    parts
        .part_by_type(REL_SETTINGS)
        .and_then(|name| parts.xml(&name))
        .is_some_and(tracks_revisions)
}

impl Work<'_> {
    /// Turns tracked changes on or off in the source's settings part, for the edits after it
    /// too; makes the settings part, with its relationship and its content type, to turn them
    /// on when the source has none.
    pub(super) fn set_track_revisions(&mut self, on: bool) -> Result<(), Refusal> {
        if self.tracking == on {
            return Ok(());
        }
        let name = match self.parts.part_by_type(REL_SETTINGS) {
            Some(name) => name,
            None => self.add_word_part(kinds::SETTINGS)?,
        };
        let namespace = self.parts.namespace(W);
        let part = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        set_track_revisions(part, on, namespace)?;
        self.tracking = on;
        Ok(())
    }
}
