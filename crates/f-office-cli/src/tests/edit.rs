//! Tests of `foffice edit` and of `foffice read --part`, on the generated document of two pages.

use std::path::Path;

use serde_json::json;

use f_office_docx::testing::{self, WordParts as _};

use super::{ErrorKind, foffice, has, paragraph, text, two_pages, write_docx};

/// The content types of a test document, which a comment and an image change.
const CONTENT_TYPES: &str = concat!(
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/xml"/>"#,
    r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    "</Types>",
);

/// The second page's paragraph of [`two_pages`], the third paragraph of the body.
fn second_page() -> String {
    paragraph("<w:pageBreakBefore/>", "Second page")
}

/// Writes into `folder` the edit list of one operation on the element at the path `at` of the
/// main document, which must be `expect`: a replace with `value`, or a remove when it is empty.
fn write_list(folder: &Path, at: &str, expect: &str, value: &str) -> std::path::PathBuf {
    let list = if value.is_empty() {
        json!([{"op": "remove", "at": at, "expect": expect}])
    } else {
        json!([{"op": "replace", "at": at, "expect": expect, "value": value}])
    };
    let path = folder.join("edits.json");
    std::fs::write(&path, list.to_string()).unwrap();
    path
}

#[test]
fn edits_a_paragraph_and_prints_the_page_that_changed() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let new = paragraph("<w:pageBreakBefore/>", "Changed page");
    let list = write_list(dir.path(), "w:document/w:body/w:p[3]", &second_page(), &new);
    let edited = dir.path().join("edited.docx");
    let ran = foffice(&["edit", text(&file), text(&list), "--out", text(&edited)]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    has(&ran.stdout, "wrote ");
    has(&ran.stdout, "pages: 2 before, 2 after");
    has(&ran.stdout, "changed pages: 2");
    has(
        &ran.stderr,
        &format!(
            "next: foffice diff {} {} --pages 2",
            text(&file),
            text(&edited)
        ),
    );
    let read = foffice(&[
        "read",
        text(&edited),
        "--part",
        "word/document.xml",
        "--at",
        "w:document/w:body/w:p[3]",
    ]);
    assert_eq!(read.stdout.trim_end(), new);
}

#[test]
fn names_the_root_element_when_a_path_does_not_start_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let part = ["--part", "word/document.xml", "--at"];
    let read = |at: &str| foffice(&[&["read", text(&file)][..], &part, &[at]].concat());
    let below = read("w:body/w:p[3]");
    assert_eq!(below.code, ErrorKind::AddressNotFound.code());
    has(
        &below.stderr,
        "step 1 of the path does not match the root element of the part, w:document: start the path with w:document/",
    );
    let rooted = read("w:document/w:body/w:p[3]");
    assert_eq!(rooted.stdout.trim_end(), second_page());
}

#[test]
fn makes_the_folder_of_the_file_that_edit_and_new_write() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let new = paragraph("<w:pageBreakBefore/>", "Changed page");
    let list = write_list(dir.path(), "w:document/w:body/w:p[3]", &second_page(), &new);
    let edited = dir.path().join("out").join("deeper").join("edited.docx");
    let ran = foffice(&["edit", text(&file), text(&list), "--out", text(&edited)]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(edited.is_file());
    let blank = dir.path().join("new").join("blank.docx");
    let made = foffice(&["new", text(&blank)]);
    assert_eq!(made.code, 0, "{}", made.stderr);
    assert!(blank.is_file());
}

#[test]
fn points_to_the_page_images_when_the_edited_file_replaces_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let new = paragraph("<w:pageBreakBefore/>", "Changed page");
    let list = write_list(dir.path(), "w:document/w:body/w:p[3]", &second_page(), &new);
    let ran = foffice(&[
        "edit",
        text(&file),
        text(&list),
        "--out",
        text(&file),
        "--overwrite",
    ]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    has(&ran.stdout, "changed pages: 2");
    has(
        &ran.stderr,
        &format!("next: foffice convert {} --to png --pages 2", text(&file)),
    );
}

#[test]
fn lists_an_added_page_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let added = format!(
        "{}{}",
        second_page(),
        paragraph("<w:pageBreakBefore/>", "Third page")
    );
    let list = write_list(
        dir.path(),
        "w:document/w:body/w:p[3]",
        &second_page(),
        &added,
    );
    let edited = dir.path().join("edited.docx");
    let ran = foffice(&[
        "edit",
        text(&file),
        text(&list),
        "--out",
        text(&edited),
        "--format",
        "json",
    ]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let report: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(
        (
            &report["pages_before"],
            &report["pages_after"],
            &report["added"],
            &report["removed"]
        ),
        (&json!(2), &json!(3), &json!([3]), &json!([]))
    );
    assert_eq!(report["written"], json!(true));
}

#[test]
fn writes_nothing_on_a_dry_run_or_over_a_file_without_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let list = write_list(dir.path(), "w:document/w:body/w:p[3]", &second_page(), "");
    let edited = dir.path().join("edited.docx");
    let dry = foffice(&["edit", text(&file), text(&list), "--dry-run"]);
    assert_eq!(dry.code, 0, "{}", dry.stderr);
    has(&dry.stdout, "dry run: 1 edits made, nothing written");
    has(&dry.stdout, "removed pages: 2");
    has(&dry.stderr, "next: foffice edit ");
    assert!(!edited.exists());
    std::fs::write(&edited, b"kept").unwrap();
    let refused = foffice(&["edit", text(&file), text(&list), "--out", text(&edited)]);
    assert_eq!(refused.code, ErrorKind::OutputExists.code());
    has(&refused.stderr, "pass --overwrite");
    assert_eq!(std::fs::read(&edited).unwrap(), b"kept");
    let overwritten = foffice(&[
        "edit",
        text(&file),
        text(&list),
        "--out",
        text(&edited),
        "--overwrite",
    ]);
    assert_eq!(overwritten.code, 0, "{}", overwritten.stderr);
    assert_ne!(std::fs::read(&edited).unwrap(), b"kept");
    let left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 3, "{left:?}");
}

#[test]
fn names_the_fault_of_an_edit_and_of_a_list_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let edited = dir.path().join("edited.docx");
    let list = write_list(
        dir.path(),
        "w:document/w:body/w:p[3]",
        &paragraph("", "Other"),
        "",
    );
    let differs = foffice(&["edit", text(&file), text(&list), "--out", text(&edited)]);
    assert_eq!(differs.code, ErrorKind::EditNotMade.code());
    has(&differs.stderr, "error[edit-not-made]: ");
    has(
        &differs.stderr,
        "edit 0 of the list (from 0): the node differs from the expect value",
    );
    let list = write_list(dir.path(), "w:document/w:body/w:p", &second_page(), "");
    let ambiguous = foffice(&["edit", text(&file), text(&list), "--out", text(&edited)]);
    assert_eq!(ambiguous.code, ErrorKind::AddressNotFound.code());
    has(&ambiguous.stderr, "step 3 of the path matches 3 elements");
    std::fs::write(&list, r#"[{"op": "xml"}]"#).unwrap();
    let bad = foffice(&["edit", text(&file), text(&list), "--out", text(&edited)]);
    assert_eq!(bad.code, ErrorKind::EditList.code());
    has(
        &bad.stderr,
        "xml is not a verb: give one of add, replace, remove",
    );
    assert!(!edited.exists());
}

#[test]
fn writes_nothing_when_the_edits_add_an_error_of_the_package_check() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let at = "Relationships/Relationship[@Id='main']";
    let read = foffice(&["read", text(&file), "--part", "_rels/.rels", "--at", at]);
    assert_eq!(read.code, 0, "{}", read.stderr);
    let expect = read.stdout.trim_end();
    let moved = expect.replace("word/document.xml", "word/missing.xml");
    let list = json!([{"op": "replace", "part": "_rels/.rels", "at": at, "expect": expect, "value": moved}]);
    let path = dir.path().join("edits.json");
    std::fs::write(&path, list.to_string()).unwrap();
    let edited = dir.path().join("edited.docx");
    let ran = foffice(&["edit", text(&file), text(&path), "--out", text(&edited)]);
    assert_eq!(ran.code, ErrorKind::EditNotMade.code(), "{}", ran.stderr);
    has(
        &ran.stderr,
        "the edits add errors that the package check finds: error[target-missing] _rels/.rels Relationships/Relationship: relationship main names the part word/missing.xml",
    );
    assert!(!edited.exists());
}

#[test]
fn writes_nothing_when_the_edited_file_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let read = foffice(&[
        "read",
        text(&file),
        "--part",
        "word/document.xml",
        "--at",
        "w:document/w:body",
    ]);
    assert_eq!(read.code, 0, "{}", read.stderr);
    let list =
        json!([{"op": "remove", "at": "w:document/w:body", "expect": read.stdout.trim_end()}]);
    let path = dir.path().join("edits.json");
    std::fs::write(&path, list.to_string()).unwrap();
    let edited = dir.path().join("edited.docx");
    let ran = foffice(&["edit", text(&file), text(&path), "--out", text(&edited)]);
    assert_eq!(ran.code, ErrorKind::EditNotMade.code(), "{}", ran.stderr);
    has(&ran.stderr, "the edited file does not open in F-Office");
    assert!(!edited.exists());
}

#[test]
fn refuses_a_path_that_does_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let ran = foffice(&[
        "read",
        text(&file),
        "--part",
        "word/document.xml",
        "--at",
        "/w:body",
    ]);
    assert_eq!(ran.code, ErrorKind::Usage.code());
    has(&ran.stderr, "--at /w:body: the path starts with '/'");
}

#[test]
fn changes_text_and_blocks_by_address_and_names_the_fault_of_one_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let list = dir.path().join("named.json");
    let edits = json!([
        {"op": "replace", "at": "p3", "text": "Second", "value": "Next"},
        {"op": "add", "at": "p1", "pos": "after", "value": "<w:p><w:r><w:t>Intro</w:t></w:r></w:p>"},
        {"op": "replace", "at": "t1/r1/c1/p1", "text": "cell", "value": "box"}
    ]);
    std::fs::write(&list, edits.to_string()).unwrap();
    let edited = dir.path().join("edited.docx");
    let ran = foffice(&["edit", text(&file), text(&list), "--out", text(&edited)]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    has(&ran.stdout, "pages: 2 before, 2 after");
    let read = foffice(&["read", text(&edited)]);
    assert_eq!(read.code, 0, "{}", read.stderr);
    for new in ["Intro", "Next page", "In a box"] {
        has(&read.stdout, new);
    }
    let missing = dir.path().join("missing.json");
    let edits = json!([{"op": "replace", "at": "p3", "text": "Third", "value": "x"}]);
    std::fs::write(&missing, edits.to_string()).unwrap();
    let out = dir.path().join("not-written.docx");
    let refused = foffice(&["edit", text(&file), text(&missing), "--out", text(&out)]);
    assert_eq!(
        refused.code,
        ErrorKind::EditNotMade.code(),
        "{}",
        refused.stderr
    );
    has(&refused.stderr, "nothing was written");
    assert!(!out.exists());
    let nowhere = json!([{"op": "remove", "at": "p9", "expect": "<w:p/>"}]);
    std::fs::write(&missing, nowhere.to_string()).unwrap();
    let unknown = foffice(&["edit", text(&file), text(&missing), "--dry-run"]);
    assert_eq!(
        unknown.code,
        ErrorKind::AddressNotFound.code(),
        "{}",
        unknown.stderr
    );
}

#[test]
fn comments_by_the_author_of_the_command_and_adds_a_picture_by_its_first_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = testing::docx(&two_pages())
        .plain_styles()
        .part("[Content_Types].xml", CONTENT_TYPES)
        .zip()
        .unwrap();
    let file = dir.path().join("doc.docx");
    std::fs::write(&file, bytes).unwrap();
    // A PNG file's header of 96 by 48 pixels without pixel data, with CRCs of zeros: enough for
    // the edit, which reads the header only.
    let mut png =
        b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x60\0\0\0\x30\x08\x02\0\0\0\0\0\0\0".to_vec();
    png.extend_from_slice(b"\0\0\0\0IEND\0\0\0\0");
    let image = dir.path().join("chart.data");
    std::fs::write(&image, &png).unwrap();
    let list = dir.path().join("edits.json");
    let edits = json!([
        {"op": "add", "at": "p3", "text": "Second", "comment": {"value": "Why?"}},
        {"op": "add", "at": "p1", "pos": "after", "inline": {"file": text(&image), "descr": "A chart"}}
    ]);
    std::fs::write(&list, edits.to_string()).unwrap();
    let anonymous = foffice(&["edit", text(&file), text(&list), "--dry-run"]);
    assert_eq!(
        anonymous.code,
        ErrorKind::EditList.code(),
        "{}",
        anonymous.stderr
    );
    has(
        &anonymous.stderr,
        "a comment needs an author: supply a default author or an \"author\" field in the comment",
    );
    let edited = dir.path().join("edited.docx");
    let ran = foffice(&[
        "edit",
        text(&file),
        text(&list),
        "--author",
        "Ann",
        "--out",
        text(&edited),
    ]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let read = foffice(&["read", text(&edited), "--at", "p2"]);
    has(&read.stdout, "{PICTURE}");
    let comment = foffice(&[
        "read",
        text(&edited),
        "--part",
        "word/comments.xml",
        "--at",
        "w:comments/w:comment",
    ]);
    assert_eq!(comment.code, 0, "{}", comment.stderr);
    has(&comment.stdout, r#"w:author="Ann""#);
    std::fs::write(&image, b"BM........").unwrap();
    let bmp = foffice(&[
        "edit",
        text(&file),
        text(&list),
        "--author",
        "Ann",
        "--dry-run",
    ]);
    assert_eq!(bmp.code, ErrorKind::EditList.code(), "{}", bmp.stderr);
    has(
        &bmp.stderr,
        "the image file is a BMP file by its first bytes",
    );
}

#[test]
fn edit_refresh_fields_updates_table_sum_and_seq_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let body = concat!(
        r#"<w:tbl>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>10</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>20</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> =SUM(ABOVE) </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>30</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        r#"</w:p></w:tc></w:tr>"#,
        r#"</w:tbl>"#,
        r#"<w:p><w:r><w:t xml:space="preserve">Figure </w:t></w:r><w:fldSimple w:instr=" SEQ Fig "><w:r><w:t>9</w:t></w:r></w:fldSimple></w:p>"#,
    );
    let file = super::write_checked_docx(dir.path(), "invoice.docx", body);
    let edits = dir.path().join("edits.json");
    std::fs::write(
        &edits,
        r#"[{"op": "replace", "at": "w:document/w:body/w:tbl[1]/w:tr[2]/w:tc[1]/w:p[1]/w:r[1]/w:t[1]", "expect": "<w:t>20</w:t>", "value": "<w:t>45</w:t>"}]"#,
    )
    .unwrap();
    let out = dir.path().join("updated.docx");
    let ran = foffice(&[
        "edit",
        text(&file),
        text(&edits),
        "--refresh-fields",
        "--format",
        "json",
        "--out",
        text(&out),
    ]);
    assert_eq!(ran.code, 0, "stderr: {}", ran.stderr);
    let reply: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(reply["written"], true);
    assert_eq!(reply["refreshed_fields"], 2);

    let read = foffice(&["read", text(&out)]);
    assert_eq!(read.code, 0, "stderr: {}", read.stderr);
    has(&read.stdout, "55");
    has(&read.stdout, "Figure 1");
}

#[test]
fn edit_refresh_fields_rebuilds_toc_after_adding_heading_on_new_page() {
    let dir = tempfile::tempdir().unwrap();
    let body = concat!(
        r#"<w:p>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h \z \u </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>Stale TOC</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        r#"</w:p>"#,
        r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Chapter 1</w:t></w:r></w:p>"#,
    );
    let file = super::write_checked_docx(dir.path(), "report.docx", body);
    let edits = dir.path().join("add_ch2.json");
    std::fs::write(
        &edits,
        r#"[
            {"op": "add", "at": "w:document/w:body/w:p[2]", "pos": "after", "value": "<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>"},
            {"op": "add", "at": "w:document/w:body/w:p[2]", "pos": "after", "value": "<w:p><w:pPr><w:outlineLvl w:val=\"0\"/></w:pPr><w:r><w:t>Chapter 2</w:t></w:r></w:p>"}
        ]"#,
    )
    .unwrap();
    let out = dir.path().join("report_updated.docx");
    let ran = foffice(&[
        "edit",
        text(&file),
        text(&edits),
        "--refresh-fields",
        "--format",
        "json",
        "--out",
        text(&out),
    ]);
    assert_eq!(ran.code, 0, "stderr: {}", ran.stderr);
    let reply: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(reply["written"], true);
    assert_eq!(reply["refreshed_fields"], 1);

    let read = foffice(&["read", text(&out)]);
    assert_eq!(read.code, 0, "stderr: {}", read.stderr);
    has(&read.stdout, r"Chapter 1\t1");
    has(&read.stdout, r"Chapter 2\t2");
}
