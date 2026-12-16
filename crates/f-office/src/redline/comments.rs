//! The comments of a redline.
//!
//! A comparison of two documents holds every comment of the original, on its text as the
//! original has it, and every comment of the revised document, on its text as the revised
//! document has it, each as a comment of its own, also when two are equal and also when the
//! texts are equal. The redline takes the comment anchors (range starts, range ends and
//! reference runs) out of both main parts before it compares them, so that no anchor stands in
//! the way of a change, and places them in the redline afterwards: the original's where
//! rejecting every change gives the original's text, the revised document's where accepting
//! every change gives the revised document's text. The revised document's comments come into
//! the redline's comments part under new IDs, and the part lists the comments in the order of
//! their references.
//!
//! A range start stands before the first character of its range, outside an insertion or
//! deletion that begins with that character; a range end and its reference run stand after the
//! last character, inside the insertion or deletion that holds it. Anchors that meet nest:
//! where range ends meet, the range that started later ends first, each end followed by its
//! reference run; where range starts meet, the range that ends later starts first; and two
//! ranges that start and end at the same places put the original's inside the revised
//! document's.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::HashMap;

use f_office_opc::Package;
use f_office_xml::{Document as XmlDoc, XmlPart};

use self::anchors::{Anchor, Key, Kind, Layout, Point, View};
use super::import::{Import, Packages};
use super::markup::Names;
use super::stage::Stage;
use super::{editable, package_error, part_error};
use crate::Warned;
use crate::edit::{EditError, EditLimits, Edited};

mod anchors;
mod parts;

#[cfg(test)]
mod tests;

/// A document with the comment anchors of its main part taken out.
pub(super) struct Taken<'a> {
    /// The document without the anchors.
    pub(super) docx: Cow<'a, [u8]>,
    /// The anchors, in document order.
    anchors: Vec<Anchor>,
}

impl Taken<'_> {
    /// Whether the main part held a comment anchor.
    pub(super) fn has_anchors(&self) -> bool {
        !self.anchors.is_empty()
    }
}

/// `docx` with the comment anchors of its main part taken out.
///
/// # Errors
///
/// Returns [`EditError`] when the package or its main part does not read, or when the package
/// cannot be written without the anchors.
pub(super) fn take<'a>(docx: &'a [u8], limits: &EditLimits) -> Result<Taken<'a>, EditError> {
    let unchanged = || Taken {
        docx: Cow::Borrowed(docx),
        anchors: Vec::new(),
    };
    let package = Package::open(docx, &limits.package).map_err(package_error)?;
    let main = package.main_document().map_err(package_error)?;
    let Some(part) = editable(package.part(&main), &limits.package.xml)? else {
        return Ok(unchanged());
    };
    let Some((without, anchors)) = anchors::take_out(&part).map_err(part_error)? else {
        return Ok(unchanged());
    };
    let mut stage = Stage::new(docx, &package);
    stage.edited(&main, without);
    Ok(Taken {
        docx: stage.written()?.map_or(Cow::Borrowed(docx), Cow::Owned),
        anchors,
    })
}

/// Which document an anchor or a comment comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Source {
    Original,
    Revised,
}

/// A comment of the redline: its source and its ID there.
type Comment = (Source, String);

/// An anchor to write: its comment, its new ID, the anchor and its point in the redline.
struct Pending<'a> {
    comment: Comment,
    id: String,
    anchor: &'a Anchor,
    point: Point,
    /// The anchor's place among its source's anchors.
    order: usize,
}

/// The order of the anchors at one point: range ends and references first, the range that
/// started later first, the original's first when two started at the same point; then range
/// starts, the range that ends later first, the revised document's first when two end at the
/// same point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Order {
    opens: bool,
    partner: Reverse<Key>,
    source: u8,
    comment: usize,
    reference: bool,
}

/// The redline `edited` with the comments of both documents: the anchors of `original` placed
/// where rejecting every change gives the original's text, and those of `revised` where
/// accepting every change gives the revised document's text, with the revised document's
/// comments copied into the redline's comments part. Its expected text blocks are none when
/// a comment changed.
///
/// # Errors
///
/// Returns [`EditError`] when a package or part does not read, or when the redline cannot be
/// written with the comments.
pub(super) fn with_comments(
    edited: Warned<Edited>,
    original: &Taken<'_>,
    revised: &Taken<'_>,
    limits: &EditLimits,
) -> Result<Warned<Edited>, EditError> {
    if !original.has_anchors() && !revised.has_anchors() {
        return Ok(edited);
    }
    let docx = &edited.value.docx;
    let package = Package::open(docx, &limits.package).map_err(package_error)?;
    let main = package.main_document().map_err(package_error)?;
    let Some(part) = editable(package.part(&main), &limits.package.xml)? else {
        return Ok(edited);
    };
    let revised_package = Package::open(&revised.docx, &limits.package).map_err(package_error)?;
    let revised_main = revised_package.main_document().map_err(package_error)?;
    let packages = Packages {
        original_docx: docx,
        original: &package,
        original_main: &main,
        revised: &revised_package,
        revised_main: &revised_main,
    };
    let Some(docx) = commented(&packages, &part, original, revised, limits)? else {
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

/// The redline of `packages`, whose main part is `main`, with the comments of `original` and
/// `revised`; `None` when its main part has no paragraph or nothing changes.
fn commented(
    packages: &Packages<'_>,
    main: &XmlPart,
    original: &Taken<'_>,
    revised: &Taken<'_>,
    limits: &EditLimits,
) -> Result<Option<Vec<u8>>, EditError> {
    let doc = main.original();
    let anchored: Vec<&str> = revised.anchors.iter().map(|one| one.id.as_str()).collect();
    let merge = parts::Merge::plan(packages, &anchored, doc, limits)?;
    let Some(placed) = placed(doc, original, revised, &merge) else {
        return Ok(None);
    };
    let written = anchors::written(main, &placed.anchors).map_err(part_error)?;
    let mut stage = Stage::new(packages.original_docx, packages.original);
    let mut import = Import::new(packages)?;
    merge.stage(
        packages,
        &mut import,
        &mut stage,
        &placed.references,
        limits,
    )?;
    import.stage(&mut stage)?;
    stage.edited(packages.original_main, written);
    stage.written()
}

/// The anchors of both documents placed in a redline: the markup of each at its point, in the
/// order of the part, and the comments in the order of their references.
struct Placed {
    anchors: Vec<(Point, String)>,
    references: Vec<Comment>,
}

/// The anchors of `original` and `revised` placed in the redline read as `doc`, the revised
/// document's under their new IDs of `merge`; `None` when the redline has no paragraph.
fn placed(
    doc: &XmlDoc,
    original: &Taken<'_>,
    revised: &Taken<'_>,
    merge: &parts::Merge,
) -> Option<Placed> {
    let rejected = Layout::of(doc, View::Rejected)?;
    let accepted = Layout::of(doc, View::Accepted)?;
    let mut pending = pending(Source::Original, original, &rejected, merge);
    pending.extend(self::pending(Source::Revised, revised, &accepted, merge));
    let key = |point| accepted.key(point);
    let partners = partners(&pending, key);
    let mut ordered: Vec<(Key, Order, &Pending<'_>)> = (pending.iter())
        .map(|one| (key(one.point), order(one, key(one.point), &partners), one))
        .collect();
    ordered.sort_by_key(|&(at, order, _)| (at, order));
    let names = Names::of(doc, doc.root().ok()?);
    let anchors = (ordered.iter())
        .map(|(_, _, one)| (one.point, one.anchor.markup(&names, &one.id)))
        .collect();
    let mut references: Vec<Comment> = Vec::with_capacity(partners.len());
    for kinds in [
        [Kind::Reference; 3],
        [Kind::Start, Kind::End, Kind::Reference],
    ] {
        for (_, _, one) in &ordered {
            if kinds.contains(&one.anchor.kind) && !references.contains(&one.comment) {
                references.push(one.comment.clone());
            }
        }
    }
    Some(Placed {
        anchors,
        references,
    })
}

/// The anchors of `taken`, from `source`, at their points of `layout`; the revised document's
/// under their new IDs of `merge`, and none of a comment that the redline does not hold.
fn pending<'a>(
    source: Source,
    taken: &'a Taken<'_>,
    layout: &Layout<'_>,
    merge: &parts::Merge,
) -> Vec<Pending<'a>> {
    (taken.anchors.iter().enumerate())
        .filter_map(|(order, anchor)| {
            let id = match source {
                Source::Original => anchor.id.clone(),
                Source::Revised => merge.new_id(&anchor.id)?.to_owned(),
            };
            Some(Pending {
                comment: (source, anchor.id.clone()),
                id,
                anchor,
                point: layout.point(anchor.place, anchor.kind)?,
                order,
            })
        })
        .collect()
}

/// The first point of each kind of anchor of each comment: its range start, its range end and
/// its reference.
type Partners<'p> = HashMap<&'p Comment, [Option<Key>; 3]>;

fn partners<'p>(pending: &'p [Pending<'_>], key: impl Fn(Point) -> Key) -> Partners<'p> {
    let mut partners: Partners<'p> = HashMap::new();
    for one in pending {
        let [start, end, reference] = partners.entry(&one.comment).or_default();
        let slot = match one.anchor.kind {
            Kind::Start => start,
            Kind::End => end,
            Kind::Reference => reference,
        };
        slot.get_or_insert(key(one.point));
    }
    partners
}

/// The order of the anchor `one`, at the point of the key `at`, among the anchors of its
/// point.
fn order(one: &Pending<'_>, at: Key, partners: &Partners<'_>) -> Order {
    let [start, end, reference] = partners.get(&one.comment).copied().unwrap_or_default();
    let opens = one.anchor.kind == Kind::Start;
    let partner = if opens {
        end.or(reference).unwrap_or(at)
    } else {
        start.unwrap_or(at)
    };
    let source = match (opens, one.comment.0) {
        (false, Source::Original) | (true, Source::Revised) => 0,
        _ => 1,
    };
    Order {
        opens,
        partner: Reverse(partner),
        source,
        comment: one.order,
        reference: one.anchor.kind == Kind::Reference,
    }
}
