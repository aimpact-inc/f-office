//! Tests of the staged package: a read leaves a part clean, a removal takes every internal
//! relationship to the part out of every relationships part of the package, the package's own
//! among them, with the part's override and its own relationships part, a new relationship of
//! each source part takes the number after the largest of its IDs, and the changes write a
//! package that a fresh reader opens.

use f_office_opc::{Limits, Package};

use super::super::Refusal;
use super::super::staged::{StagedPackage, StagedPartChange};
use crate::testing::{self, CONTENT_TYPES_PART};

/// The picture that the tests remove.
const PICTURE: &str = "word/media/image1.png";

/// The header that the tests remove.
const HEADER: &str = "word/header1.xml";

/// The content types of the test package: the defaults of relationships, XML and PNG, and the
/// overrides of the main document, the header and the picture.
const TYPES: &str = concat!(
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/xml"/>"#,
    r#"<Default Extension="png" ContentType="image/png"/>"#,
    r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>"#,
    r#"<Override PartName="/word/media/image1.png" ContentType="image/png"/>"#,
    "</Types>",
);

/// A package whose picture the main document, its header and the package itself name by
/// internal relationships, and whose main document names an outside address that ends like the
/// picture's name.
fn package() -> (Vec<u8>, Package) {
    let bytes = testing::docx("<w:p/>")
        .part(CONTENT_TYPES_PART, TYPES)
        .part(HEADER, testing::word("hdr", "<w:p/>"))
        .part(PICTURE, b"\x89PNG\r\n\x1a\n".to_vec())
        .relationship("", "rId9", "metadata/thumbnail", PICTURE)
        .relationship(testing::DOCUMENT, "rId1", "image", "media/image1.png")
        .relationship(testing::DOCUMENT, "rId7", "header", "header1.xml")
        .external_relationship(
            testing::DOCUMENT,
            "rId3",
            "hyperlink",
            "https://example.com/media/image1.png",
        )
        .relationship(HEADER, "rId2", "image", "media/image1.png")
        .zip()
        .unwrap();
    let package = Package::open(&bytes, &Limits::default()).unwrap();
    (bytes, package)
}

/// The stage of `package`, which holds none of its parts yet.
fn stage(package: &Package) -> StagedPackage {
    StagedPackage::new(f_office_xml::Limits::default()).with_names(package.part_names())
}

/// Each change as its kind and the part's name.
fn kinds(changes: &[StagedPartChange]) -> Vec<(&'static str, &str)> {
    changes
        .iter()
        .map(|change| {
            let kind = match change {
                StagedPartChange::Add { .. } => "add",
                StagedPartChange::Replace { .. } => "replace",
                StagedPartChange::Remove { .. } => "remove",
            };
            (kind, change.name())
        })
        .collect()
}

/// The text of the part `name` among `changes`.
fn text_of(changes: &[StagedPartChange], name: &str) -> String {
    let bytes = changes
        .iter()
        .find_map(|change| match change {
            StagedPartChange::Add { name: held, bytes }
            | StagedPartChange::Replace { name: held, bytes }
                if held == name =>
            {
                Some(bytes.clone())
            }
            _ => None,
        })
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// The package `original` written again with `changes`, read.
fn written(original: &[u8], changes: &[StagedPartChange]) -> Package {
    let changes: Vec<_> = changes.iter().map(StagedPartChange::part_change).collect();
    let bytes = f_office_opc::write_package(original, &changes, &Limits::default()).unwrap();
    Package::open(&bytes, &Limits::default()).unwrap()
}

/// The names of the parts of the package written again with `changes` whose relationships
/// name the part `part` by an internal relationship.
fn sources_naming(read: &Package, part: &str) -> Vec<String> {
    read.part_names()
        .filter_map(crate::part_names::source_of_relationships)
        .filter(|source| {
            read.relationships(source).is_ok_and(|relationships| {
                relationships
                    .relationships
                    .iter()
                    .any(|relationship| !relationship.external && relationship.target == part)
            })
        })
        .collect()
}

/// The stage of [`package`] after it read the content types, the main part's relationships,
/// the header and the picture.
fn read_stage(package: &Package) -> StagedPackage {
    let mut stage = stage(package);
    for name in [
        CONTENT_TYPES_PART,
        "word/_rels/document.xml.rels",
        HEADER,
        PICTURE,
    ] {
        assert!(stage.read_from(package, name), "{name}");
    }
    stage
}

#[test]
fn reads_leave_every_part_clean() {
    let (_, package) = package();
    let mut stage = read_stage(&package);
    assert!(!stage.read_from(&package, "word/missing.xml"));
    assert!(stage.xml(HEADER).is_some());
    assert_eq!(
        stage.bytes(PICTURE).as_deref(),
        Some(&b"\x89PNG\r\n\x1a\n"[..])
    );
    assert_eq!(stage.changes(), []);
    assert_eq!(stage.take_touched(), Vec::<String>::new());
}

#[test]
fn reads_the_relationships_of_a_source_part() {
    let (_, package) = package();
    let stage = read_stage(&package);
    assert_eq!(
        stage.part_by_type(testing::DOCUMENT, "/header").as_deref(),
        Some(HEADER)
    );
    assert_eq!(
        stage.relationship(testing::DOCUMENT, "rId1"),
        Some((
            format!("{}/image", testing::RELATIONSHIPS),
            PICTURE.to_owned(),
            false
        ))
    );
    assert_eq!(stage.changes(), []);
}

#[test]
fn removes_a_part_with_every_internal_relationship_to_it_and_its_override() {
    let (_, package) = package();
    let mut stage = stage(&package);
    stage.remove(&package, PICTURE).unwrap();
    let changes = stage.changes();
    assert_eq!(
        kinds(&changes),
        [
            ("replace", CONTENT_TYPES_PART),
            ("replace", "_rels/.rels"),
            ("replace", "word/_rels/document.xml.rels"),
            ("replace", "word/_rels/header1.xml.rels"),
            ("remove", PICTURE),
        ]
    );
    assert!(!text_of(&changes, CONTENT_TYPES_PART).contains("image1.png"));
    assert!(!text_of(&changes, "_rels/.rels").contains("rId9"));
    assert!(!text_of(&changes, "word/_rels/header1.xml.rels").contains("rId2"));
    assert!(!stage.holds(PICTURE));
}

#[test]
fn keeps_the_external_and_other_relationships_of_a_source_when_it_removes_a_part() {
    let (_, package) = package();
    let mut stage = stage(&package);
    stage.remove(&package, PICTURE).unwrap();
    let document = text_of(&stage.changes(), "word/_rels/document.xml.rels");
    let ids: Vec<&str> = document
        .split(r#"Id=""#)
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert_eq!(ids, ["rId7", "rId3"], "{document}");
}

#[test]
fn writes_a_package_without_the_removed_part_and_any_relationship_to_it() {
    let (original, package) = package();
    assert_eq!(sources_naming(&package, PICTURE).len(), 3);
    let mut stage = stage(&package);
    stage.remove(&package, PICTURE).unwrap();
    let read = written(&original, &stage.changes());
    assert_eq!(read.read_part(PICTURE).unwrap(), None);
    assert_eq!(read.main_document().unwrap(), testing::DOCUMENT);
    assert_eq!(sources_naming(&read, PICTURE), Vec::<String>::new());
}

#[test]
fn removes_a_part_with_its_own_relationships_part() {
    let (original, package) = package();
    let mut stage = stage(&package);
    stage.remove(&package, HEADER).unwrap();
    let changes = stage.changes();
    assert_eq!(
        kinds(&changes),
        [
            ("replace", CONTENT_TYPES_PART),
            ("replace", "word/_rels/document.xml.rels"),
            ("remove", "word/_rels/header1.xml.rels"),
            ("remove", HEADER),
        ]
    );
    assert!(!text_of(&changes, "word/_rels/document.xml.rels").contains("rId7"));
    let read = written(&original, &changes);
    assert_eq!(read.read_part(HEADER).unwrap(), None);
    assert_eq!(read.read_part("word/_rels/header1.xml.rels").unwrap(), None);
    assert!(read.read_part(PICTURE).unwrap().is_some());
}

#[test]
fn refuses_to_remove_a_part_that_the_package_lacks_or_its_content_types() {
    let (_, package) = package();
    let mut stage = stage(&package);
    assert_eq!(
        stage.remove(&package, "word/missing.xml"),
        Err(Refusal::NoSuchPart)
    );
    assert_eq!(
        stage.remove(&package, CONTENT_TYPES_PART),
        Err(Refusal::NoSuchPart)
    );
    stage.remove(&package, PICTURE).unwrap();
    assert_eq!(stage.remove(&package, PICTURE), Err(Refusal::NoSuchPart));
}

#[test]
fn adds_a_removed_part_again_as_a_replacement() {
    let (_, package) = package();
    let mut stage = stage(&package);
    stage.remove(&package, PICTURE).unwrap();
    stage.add_bytes(PICTURE, std::sync::Arc::from(&b"\x89PNG\r\n\x1a\n!"[..]));
    assert!(stage.holds(PICTURE));
    assert!(
        kinds(&stage.changes()).contains(&("replace", PICTURE)),
        "{:?}",
        kinds(&stage.changes())
    );
    assert_eq!(
        stage.free_name("word/media", "image", "png"),
        "word/media/image2.png"
    );
}

#[test]
fn numbers_a_new_relationship_after_the_largest_id_of_its_source() {
    let (_, package) = package();
    let mut stage = stage(&package);
    for name in [
        CONTENT_TYPES_PART,
        "word/_rels/document.xml.rels",
        "word/_rels/header1.xml.rels",
    ] {
        stage.read_from(&package, name);
    }
    let hyperlink = ("hyperlink", "https://example.com/");
    assert_eq!(
        stage
            .add_relationship(testing::DOCUMENT, hyperlink, true)
            .unwrap(),
        "rId8"
    );
    assert_eq!(
        stage.add_relationship(HEADER, hyperlink, true).unwrap(),
        "rId3"
    );
    assert_eq!(
        stage
            .add_relationship("word/footer1.xml", ("image", PICTURE), false)
            .unwrap(),
        "rId1"
    );
    assert_eq!(
        kinds(&stage.changes()),
        [
            ("replace", "word/_rels/document.xml.rels"),
            ("add", "word/_rels/footer1.xml.rels"),
            ("replace", "word/_rels/header1.xml.rels"),
        ]
    );
    assert!(
        text_of(&stage.changes(), "word/_rels/footer1.xml.rels")
            .contains(r#"Target="media/image1.png""#)
    );
}
