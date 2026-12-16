//! Tier 1 & 2 tests for `MarkupMode::{NoMarkup, SimpleMarkup, AllMarkup, Original}` rendering
//! and deterministic `f_office::redline(v1, v2)` algebraic duality & OOXML invariants.

mod writes;

use f_office_docx::package_check::{PackageCheck, Severity};
use f_office_docx::testing::{self, WordParts as _};
use f_office_opc::{Error as PackageError, Limits, Package};
use f_office_paint::{Item, Rgb};

use super::{redline, trim_common_edges};
use crate::edit::{At, EditFault, EditLimits, EditOptions, Operation, TrackChanges, Verb, apply};
use crate::test_fonts::carlito;
use crate::{Document, MarkupMode, Options, RevisionKind, Target, TextBlockKind};

const BALLOON_STYLE: &str = concat!(
    r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/></w:rPr></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="BalloonText"><w:name w:val="Balloon Text"/><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="16"/></w:rPr></w:style>"#,
);

fn make_docx(body: &str) -> Vec<u8> {
    make_docx_with_comments(body, None)
}

fn make_docx_with_comments(body: &str, comments: Option<&str>) -> Vec<u8> {
    let mut b =
        testing::docx(body).word_part("styles", "styles", "styles.xml", "styles", BALLOON_STYLE);
    if let Some(c) = comments {
        b = b.word_part("comments", "comments", "comments.xml", "comments", c);
    }
    b.part("[Content_Types].xml", content_types(false))
        .zip()
        .unwrap()
}

fn p(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

fn open_mode(bytes: &[u8], mode: MarkupMode) -> Document {
    let opts = Options {
        markup_mode: mode,
        ..Options::default()
    };
    Document::open(bytes, &carlito(), &opts).unwrap().value
}

fn block_texts(doc: &Document) -> Vec<String> {
    doc.text_blocks()
        .iter()
        .filter_map(|b| match &b.kind {
            TextBlockKind::Paragraph { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn page_glyph_text(doc: &Document) -> String {
    doc.pages()
        .iter()
        .flat_map(f_office_paint::Page::items)
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some(run.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

fn has_black_change_bar(doc: &Document) -> bool {
    doc.pages().iter().any(|page| {
        page.items().iter().any(|item| {
            matches!(
                item,
                Item::Rect(r) if r.color == Rgb::BLACK && r.width.units() > 0 && r.height > r.width
            )
        })
    })
}

fn has_pale_blue_highlight(doc: &Document) -> bool {
    doc.pages().iter().any(|page| {
        page.items().iter().any(|item| {
            matches!(
                item,
                Item::Rect(r) if r.color == Rgb { r: 213, g: 237, b: 255 }
            )
        })
    })
}

pub(super) fn apply_review(bytes: &[u8], verb: Verb) -> Vec<u8> {
    let doc = open_mode(bytes, MarkupMode::NoMarkup);
    let mut op = Operation::new(verb);
    op.at = Some(At::AllRevisions);
    apply(
        bytes,
        doc.text_blocks(),
        &[op],
        Target::default(),
        &EditOptions::default(),
    )
    .unwrap()
    .value
    .docx
}

pub(super) fn assert_package_valid(bytes: &[u8]) {
    let findings = PackageCheck::of(Target::default())
        .unwrap()
        .check(bytes, &Limits::default())
        .unwrap();
    let errors: Vec<_> = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert_eq!(errors.len(), 0, "PackageCheck errors: {errors:#?}");
}

fn assert_no_and_simple_markup(bytes: &[u8]) {
    let no_markup = open_mode(bytes, MarkupMode::NoMarkup);
    assert_eq!(
        block_texts(&no_markup),
        [
            "Payment due in 45 days.",
            "Inserted clause.",
            "Unchanged footer."
        ]
    );
    assert!(!has_black_change_bar(&no_markup) && !has_pale_blue_highlight(&no_markup));

    let simple = open_mode(bytes, MarkupMode::SimpleMarkup);
    assert_eq!(block_texts(&simple), block_texts(&no_markup));
    assert!(has_black_change_bar(&simple) && !has_pale_blue_highlight(&simple));
}

fn assert_all_and_original_markup(bytes: &[u8]) {
    let all = open_mode(bytes, MarkupMode::AllMarkup);
    let all_text = page_glyph_text(&all);
    assert!(
        all_text.contains("30") && all_text.contains("45") && all_text.contains("Commented [BC1]")
    );
    assert!(has_black_change_bar(&all) && has_pale_blue_highlight(&all));
    let del_rev = all
        .revisions()
        .iter()
        .find(|r| r.kind == RevisionKind::Delete)
        .unwrap();
    assert_ne!(del_rev.boxes.len(), 0);

    let original = open_mode(bytes, MarkupMode::Original);
    assert_eq!(
        block_texts(&original),
        ["Payment due in 30 days.", "Unchanged footer."]
    );
    assert!(!has_black_change_bar(&original));
    let rejected_bytes = apply_review(bytes, Verb::Reject);
    let rejected = open_mode(&rejected_bytes, MarkupMode::NoMarkup);
    assert_eq!(block_texts(&original), block_texts(&rejected));
}

#[test]
fn markup_modes_render_distinct_display_lists_and_original_matches_reject_all() {
    let body = concat!(
        r#"<w:p><w:r><w:t xml:space="preserve">Payment due in </w:t></w:r>"#,
        r#"<w:del w:id="1" w:author="Alice"><w:r><w:delText>30</w:delText></w:r></w:del>"#,
        r#"<w:ins w:id="2" w:author="Alice"><w:commentRangeStart w:id="10"/><w:r><w:t>45</w:t></w:r><w:commentRangeEnd w:id="10"/><w:r><w:commentReference w:id="10"/></w:r></w:ins>"#,
        r#"<w:r><w:t xml:space="preserve"> days.</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:rPr><w:ins w:id="3" w:author="Alice"/></w:rPr></w:pPr><w:ins w:id="4" w:author="Alice"><w:r><w:t>Inserted clause.</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:r><w:t>Unchanged footer.</w:t></w:r></w:p>"#,
    );
    let comments = r#"<w:comment w:id="10" w:author="Bob" w:initials="BC"><w:p><w:r><w:t>Confirm net 45.</w:t></w:r></w:p></w:comment>"#;
    let bytes = make_docx_with_comments(body, Some(comments));
    assert_no_and_simple_markup(&bytes);
    assert_all_and_original_markup(&bytes);
}

#[test]
fn redline_identical_documents_returns_original_bytes_unchanged() {
    let v1 = make_docx(&format!(
        "{}{}",
        p("Clause 1: Net 30."),
        p("Clause 2: Delaware.")
    ));
    let track = TrackChanges::new("Reviewer".to_owned());
    let out = redline(&v1, &v1, &track, EditLimits::default())
        .unwrap()
        .value;
    assert_eq!(out.docx, v1);
    assert_eq!(open_mode(&out.docx, MarkupMode::NoMarkup).revisions(), []);
}

fn assert_redline_duality(v1: &[u8], v2: &[u8], track: &TrackChanges) -> Vec<u8> {
    let edited = redline(v1, v2, track, EditLimits::default()).unwrap().value;
    assert_package_valid(&edited.docx);

    let orig_styles = Package::open(v1, &Limits::default())
        .unwrap()
        .part("word/styles.xml")
        .unwrap()
        .to_vec();
    let redlined_styles = Package::open(&edited.docx, &Limits::default())
        .unwrap()
        .part("word/styles.xml")
        .unwrap()
        .to_vec();
    assert_eq!(redlined_styles, orig_styles);

    let accepted = apply_review(&edited.docx, Verb::Accept);
    let rejected = apply_review(&edited.docx, Verb::Reject);
    assert_package_valid(&accepted);
    assert_package_valid(&rejected);

    let expected_v1 = block_texts(&open_mode(v1, MarkupMode::NoMarkup));
    let expected_v2 = block_texts(&open_mode(v2, MarkupMode::NoMarkup));
    assert_eq!(
        block_texts(&open_mode(&accepted, MarkupMode::NoMarkup)),
        expected_v2
    );
    assert_eq!(
        block_texts(&open_mode(&rejected, MarkupMode::NoMarkup)),
        expected_v1
    );
    assert_eq!(
        block_texts(&open_mode(&edited.docx, MarkupMode::Original)),
        expected_v1
    );
    edited.docx
}

#[test]
fn redline_word_level_granularity_and_duality_on_legal_clauses() {
    let v1 = make_docx(&format!(
        "{}{}{}{}",
        p("MASTER SERVICES AGREEMENT"),
        p("Payment is due within 30 days of invoice receipt."),
        p("Repeat term: 30 days here and 30 days there."),
        p("Governing law is Delaware.")
    ));
    let v2 = make_docx(&format!(
        "{}{}{}{}{}",
        p("MASTER SERVICES AGREEMENT"),
        p("Payment is due within 45 business days of invoice receipt."),
        p("Repeat term: 60 days here and 30 days there."),
        p("New Confidentiality &amp; IP clause &lt;strict&gt;."),
        p("Governing law is New York.")
    ));
    let mut track = TrackChanges::new("Counsel".to_owned());
    track.date = Some("2026-12-07T12:00:00Z".to_owned());
    track.enable_in_settings = true;

    let redlined = assert_redline_duality(&v1, &v2, &track);
    let doc = open_mode(&redlined, MarkupMode::NoMarkup);
    // Word-level granularity: "30" -> "45 business", NOT rewriting the entire sentence.
    assert!(
        doc.revisions()
            .iter()
            .any(|r| r.kind == RevisionKind::Delete && r.text == "30")
    );
    assert!(
        doc.revisions()
            .iter()
            .any(|r| r.kind == RevisionKind::Insert && r.text == "45 business")
    );
}

#[test]
fn redline_handles_tables_deletions_start_inserts_and_full_replacement() {
    let tbl_v1 = concat!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Fee</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>$10,000</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Term</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>12 months</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let tbl_v2 = concat!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Fee</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>$12,500</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Term</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>24 months</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Cap</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>$500,000</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let v1 = make_docx(&format!("{}{tbl_v1}{}", p("Removed intro."), p("Keep me.")));
    let v2 = make_docx(&format!(
        "{}{tbl_v2}{}",
        p("Brand new preamble."),
        p("Keep me.")
    ));
    let track = TrackChanges::new("Alice".to_owned());
    assert_redline_duality(&v1, &v2, &track);

    // Completely unrelated single-paragraph document replacement (no overlap on anchor).
    let single_v1 = make_docx(&p("Alpha beta gamma."));
    let single_v2 = make_docx(&p("Zeta omega sigma."));
    assert_redline_duality(&single_v1, &single_v2, &track);
}

#[test]
#[ignore = "writes fixture DOCX files when F_OFFICE_REDLINE_OUT is set"]
fn export_redline_fixture() {
    let dir = std::path::PathBuf::from(std::env::var("F_OFFICE_REDLINE_OUT").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let tbl_v1 = concat!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Monthly Retainer</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>10000 USD</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let tbl_v2 = concat!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Monthly Retainer</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>12500 USD</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Liability Cap</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>250000 USD</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let v1 = make_docx(&format!(
        "{}{}{tbl_v1}{}",
        p("MASTER SERVICES AGREEMENT"),
        p("Payment is due within 30 days of invoice receipt."),
        p("Governing law shall be the State of Delaware."),
    ));
    let v2 = make_docx(&format!(
        "{}{}{}{tbl_v2}{}",
        p("MASTER SERVICES AGREEMENT"),
        p("Payment is due within 45 business days of invoice receipt."),
        p("Late amounts accrue interest at 1.0% monthly."),
        p("Governing law shall be the State of New York."),
    ));
    let mut track = TrackChanges::new("Alice Counsel".to_owned());
    track.date = Some("2026-12-07T09:00:00Z".to_owned());
    track.enable_in_settings = true;
    let redlined = assert_redline_duality(&v1, &v2, &track);
    let accepted = apply_review(&redlined, Verb::Accept);
    let rejected = apply_review(&redlined, Verb::Reject);
    for (name, data) in [
        ("v1.docx", &v1),
        ("v2.docx", &v2),
        ("redlined.docx", &redlined),
        ("accepted.docx", &accepted),
        ("rejected.docx", &rejected),
    ] {
        std::fs::write(dir.join(name), data).unwrap();
    }
}

#[test]
fn redline_preserves_styles_tabs_breaks_fields_and_table_grid() {
    let styled_p = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#,
        r#"<w:r><w:rPr><w:b/></w:rPr><w:t>Section</w:t><w:tab/><w:t>One</w:t><w:br/><w:t>Page </w:t></w:r>"#,
        r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#,
    );
    let new_tbl = concat!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Item</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:r><w:t>Amount</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let v1 = make_docx(&format!("{}{}", p("Intro clause."), p("Closing clause.")));
    let v2 = make_docx(&format!(
        "{}{styled_p}{new_tbl}{}",
        p("Intro clause."),
        p("Closing clause.")
    ));

    let track = TrackChanges::new("Counsel".to_owned());
    let redlined = assert_redline_duality(&v1, &v2, &track);
    let accepted = apply_review(&redlined, Verb::Accept);
    let rejected = apply_review(&redlined, Verb::Reject);

    let acc_pkg = Package::open(&accepted, &Limits::default()).unwrap();
    let acc_xml = std::str::from_utf8(acc_pkg.part("word/document.xml").unwrap()).unwrap();
    for expected in [
        r#"<w:pStyle w:val="Heading1"/>"#,
        "<w:b/>",
        "<w:tab/>",
        "<w:br/>",
        r#"<w:fldSimple w:instr=" PAGE ">"#,
        r#"<w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>"#,
    ] {
        assert!(acc_xml.contains(expected), "missing {expected}");
    }
    assert!(!acc_xml.contains("{PAGE}") && !acc_xml.contains("{PICTURE}"));

    let rej_pkg = Package::open(&rejected, &Limits::default()).unwrap();
    let rej_xml = std::str::from_utf8(rej_pkg.part("word/document.xml").unwrap()).unwrap();
    assert!(!rej_xml.contains("<w:tbl>") && !rej_xml.contains("Heading1"));
}

#[test]
fn redline_empty_paragraph_and_non_standard_prefix_boundaries() {
    // Empty old paragraph diffed against a new styled paragraph with tab & break.
    let v1 = make_docx("<w:p/>");
    let v2 = make_docx(concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#,
        r#"<w:r><w:rPr><w:b/></w:rPr><w:t>Line A</w:t><w:tab/><w:t>Col B</w:t><w:br/><w:t>Line 2</w:t></w:r></w:p>"#,
    ));
    let track = TrackChanges::new("Counsel".to_owned());
    let redlined = assert_redline_duality(&v1, &v2, &track);
    let accepted = apply_review(&redlined, Verb::Accept);
    let acc_pkg = Package::open(&accepted, &Limits::default()).unwrap();
    let acc_xml = std::str::from_utf8(acc_pkg.part("word/document.xml").unwrap()).unwrap();
    assert!(acc_xml.contains("<w:tab/>") && acc_xml.contains("<w:br/>"));
    assert!(acc_xml.contains(r#"<w:pStyle w:val="Heading1"/>"#));

    // Non-standard WordprocessingML prefix (`word:` instead of `w:`) with a field boundary.
    let w_ns = super::W_NS;
    let doc_v1 = format!(
        r#"<word:document xmlns:word="{w_ns}"><word:body><word:p><word:r><word:t>See </word:t></word:r><word:fldSimple word:instr=" PAGE "><word:r><word:t>1</word:t></word:r></word:fldSimple></word:p></word:body></word:document>"#
    );
    let doc_v2 = format!(
        r#"<word:document xmlns:word="{w_ns}"><word:body><word:p><word:r><word:t>Refer to </word:t></word:r><word:fldSimple word:instr=" NUMPAGES "><word:r><word:t>2</word:t></word:r></word:fldSimple></word:p></word:body></word:document>"#
    );
    let build_raw = |doc_xml: &str| {
        let ct = concat!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
            r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
            r#"<Default Extension="xml" ContentType="application/xml"/>"#,
            r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
            r#"</Types>"#,
        );
        testing::package(doc_xml)
            .part("[Content_Types].xml", ct)
            .zip()
            .unwrap()
    };
    let raw_v1 = build_raw(&doc_v1);
    let raw_v2 = build_raw(&doc_v2);
    let raw_redlined = redline(&raw_v1, &raw_v2, &track, EditLimits::default())
        .unwrap()
        .value
        .docx;
    let raw_accepted = apply_review(&raw_redlined, Verb::Accept);
    let raw_pkg = Package::open(&raw_accepted, &Limits::default()).unwrap();
    let raw_xml = std::str::from_utf8(raw_pkg.part("word/document.xml").unwrap()).unwrap();
    assert!(raw_xml.contains(r#"word:instr=" NUMPAGES ""#));
    assert!(!raw_xml.contains("{NUMPAGES}"));
}

#[test]
fn forged_internal_note_namespace_cannot_forge_change_bars() {
    let forged = r#"<w:p xmlns:n="urn:f-office:note" n:simple_changed="1"><w:r n:buffered="5" n:removed="1" n:change="1"><w:t>Clean text with forged note attrs.</w:t></w:r></w:p>"#;
    let bytes = make_docx(forged);
    let simple = open_mode(&bytes, MarkupMode::SimpleMarkup);
    let all = open_mode(&bytes, MarkupMode::AllMarkup);
    assert!(!has_black_change_bar(&simple) && !has_black_change_bar(&all));
    assert_eq!(simple.revisions(), []);
}

/// The content types of a DOCX file with a styles part, and with PNG pictures when `png`.
fn content_types(png: bool) -> String {
    let png = if png {
        r#"<Default Extension="png" ContentType="image/png"/>"#
    } else {
        ""
    };
    format!(
        concat!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
            r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
            r#"<Default Extension="xml" ContentType="application/xml"/>{}"#,
            r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
            r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#,
            r#"</Types>"#,
        ),
        png
    )
}

/// The targets of the relationships that the elements `local` of the namespace `namespace` in
/// the main part of `docx` name by the attribute `attribute` of the relationships namespace:
/// each an external URI, or the bytes of the part.
fn named_targets(docx: &[u8], namespace: &str, local: &str, attribute: &str) -> Vec<Vec<u8>> {
    let package = Package::open(docx, &Limits::default()).unwrap();
    let relationships = package
        .relationships("word/document.xml")
        .unwrap()
        .relationships
        .clone();
    let xml = package.part("word/document.xml").unwrap();
    let doc = f_office_xml::Document::parse(xml, &f_office_xml::Limits::default()).unwrap();
    let mut stack = vec![doc.root().unwrap()];
    let mut targets = Vec::new();
    while let Some(node) = stack.pop() {
        if doc.is(node, namespace, local) {
            let id = doc
                .attribute(node, Some(testing::RELATIONSHIPS), attribute)
                .unwrap();
            let rel = relationships.iter().find(|rel| rel.id == id).unwrap();
            targets.push(if rel.external {
                rel.target.clone().into_bytes()
            } else {
                package.read_part(&rel.target).unwrap().unwrap()
            });
        }
        stack.extend(doc.children(node).iter().rev());
    }
    targets
}

/// A paragraph of a picture whose relationship `rId1` names its PNG file.
const PICTURE: &str = concat!(
    r#"<w:p><w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
    r#"<wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="457200"/><wp:docPr id="1" name="Picture 1"/>"#,
    r#"<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic>"#,
    r#"<pic:nvPicPr><pic:cNvPr id="0" name="Picture 1"/><pic:cNvPicPr/></pic:nvPicPr>"#,
    r#"<pic:blipFill><a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
    r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>"#,
    r#"</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
);

/// The redline, within `limits`, of a document with one clause and of the same document with
/// a picture after the clause, whose package has the content types `types`.
fn redline_of_a_new_picture(
    types: &str,
    limits: EditLimits,
) -> Result<Vec<u8>, crate::edit::EditError> {
    let v1 = make_docx(&p("Clause 1."));
    let v2 = testing::docx(&format!("{}{PICTURE}", p("Clause 1.")))
        .relationship("word/document.xml", "rId1", "image", "media/image1.png")
        .word_part("rId3", "styles", "styles.xml", "styles", BALLOON_STYLE)
        .part("word/media/image1.png", crate::picture_tests::black_png())
        .part("[Content_Types].xml", types)
        .zip()
        .unwrap();
    let track = TrackChanges::new("Reviewer".to_owned());
    redline(&v1, &v2, &track, limits).map(|edited| edited.value.docx)
}

#[test]
fn redline_gives_a_copied_picture_the_first_of_two_types_of_its_extension() {
    let types = content_types(true).replace(
        r#"<Default Extension="png" ContentType="image/png"/>"#,
        r#"<Default Extension="png" ContentType="image/png"/><Default Extension="png" ContentType="image/other"/>"#,
    );
    let edited = redline_of_a_new_picture(&types, EditLimits::default()).unwrap();
    let package = Package::open(&edited, &Limits::default()).unwrap();
    let read = package.content_types().unwrap().unwrap();
    assert_eq!(read.of("word/media/image1.png"), Some("image/png"));
}

#[test]
fn redline_fails_when_the_revised_content_types_break_the_xml_limits() {
    let overrides: Vec<String> = (0..300)
        .map(|number| format!(r#"<Override PartName="/x{number}.xml" ContentType="a/b"/>"#))
        .collect();
    let overrides = overrides.concat();
    let types = content_types(true).replace("</Types>", &format!("{overrides}</Types>"));
    let mut limits = EditLimits::default();
    limits.package.xml.max_nodes = 200;
    let error = redline_of_a_new_picture(&types, limits).unwrap_err();
    assert!(
        matches!(
            error.fault,
            EditFault::Package(PackageError::ContentTypes(
                f_office_xml::Error::TooManyNodes
            ))
        ),
        "{error:?}"
    );
}

/// A document with one clause and a hyperlink relationship `rId2`, and the same document with
/// a paragraph of two hyperlinks and a picture after the clause, whose relationships take other
/// IDs and targets.
fn inserted_relationships() -> (Vec<u8>, Vec<u8>) {
    let v1 = testing::docx(&p("Clause 1."))
        .word_part("rId1", "styles", "styles.xml", "styles", BALLOON_STYLE)
        .external_relationship(
            "word/document.xml",
            "rId2",
            "hyperlink",
            "https://example.org/old",
        )
        .part("[Content_Types].xml", content_types(false))
        .zip()
        .unwrap();
    let inserted = concat!(
        r#"<w:p><w:hyperlink r:id="rId4"><w:r><w:t>Old site</w:t></w:r></w:hyperlink>"#,
        r#"<w:r><w:t xml:space="preserve"> and </w:t></w:r>"#,
        r#"<w:hyperlink r:id="rId2"><w:r><w:t>new site</w:t></w:r></w:hyperlink></w:p>"#,
    );
    let v2 = testing::docx(&format!("{}{inserted}{PICTURE}", p("Clause 1.")))
        .relationship("word/document.xml", "rId1", "image", "media/image1.png")
        .external_relationship(
            "word/document.xml",
            "rId2",
            "hyperlink",
            "https://example.org/new",
        )
        .word_part("rId3", "styles", "styles.xml", "styles", BALLOON_STYLE)
        .external_relationship(
            "word/document.xml",
            "rId4",
            "hyperlink",
            "https://example.org/old",
        )
        .part("word/media/image1.png", crate::picture_tests::black_png())
        .part("[Content_Types].xml", content_types(true))
        .zip()
        .unwrap();
    (v1, v2)
}

#[test]
fn redline_brings_the_relationships_of_inserted_content_under_ids_of_the_original() {
    let (v1, v2) = inserted_relationships();
    let track = TrackChanges::new("Reviewer".to_owned());
    let edited = assert_redline_duality(&v1, &v2, &track);
    assert_eq!(
        field_instructions(&edited),
        [
            r#"HYPERLINK "https://example.org/old" \h"#,
            r#"HYPERLINK "https://example.org/new" \h"#
        ]
    );
    let drawing = "http://schemas.openxmlformats.org/drawingml/2006/main";
    assert_eq!(
        named_targets(&edited, drawing, "blip", "embed"),
        [crate::picture_tests::black_png()]
    );
}

/// The elements of the main namespace named `locals` in the main part of `docx`, in document
/// order: the text of each, and its author when it has one.
fn main_elements(docx: &[u8], locals: &[&str]) -> Vec<(String, Option<String>)> {
    let package = Package::open(docx, &Limits::default()).unwrap();
    let xml = package.part("word/document.xml").unwrap();
    let doc = f_office_xml::Document::parse(xml, &f_office_xml::Limits::default()).unwrap();
    let mut stack = vec![doc.root().unwrap()];
    let mut found = Vec::new();
    while let Some(node) = stack.pop() {
        if locals
            .iter()
            .any(|local| doc.is(node, testing::MAIN, local))
        {
            let author = doc.attribute(node, Some(testing::MAIN), "author");
            found.push((doc.text_content(node), author.map(str::to_owned)));
        }
        stack.extend(
            doc.child_elements(node)
                .collect::<Vec<_>>()
                .into_iter()
                .rev(),
        );
    }
    found
}

/// The instructions of the fields of the main part of `docx`, inserted or deleted, in order.
fn field_instructions(docx: &[u8]) -> Vec<String> {
    main_elements(docx, &["instrText", "delInstrText"])
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// The authors of the tracked changes of `docx`'s main part.
fn authors(docx: &[u8]) -> Vec<String> {
    let mut authors: Vec<String> = main_elements(docx, &["ins", "del"])
        .into_iter()
        .filter_map(|(_, author)| author)
        .collect();
    authors.sort();
    authors.dedup();
    authors
}

/// A document of a paragraph "Read the " and a hyperlink `text` with an anchor, a frame and a
/// tooltip, and of a paragraph of an unchanged hyperlink "Notes", both to one address.
fn linked_document(text: &str) -> Vec<u8> {
    let link = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">Read the </w:t></w:r><w:hyperlink r:id="rId2" w:anchor="part" w:tgtFrame="_blank" w:tooltip="Open the guide"><w:r><w:t>{text}</w:t></w:r></w:hyperlink></w:p>"#
    );
    let unchanged =
        r#"<w:p><w:hyperlink r:id="rId2"><w:r><w:t>Notes</w:t></w:r></w:hyperlink></w:p>"#;
    testing::docx(&format!("{link}{unchanged}"))
        .word_part("rId1", "styles", "styles.xml", "styles", BALLOON_STYLE)
        .external_relationship(
            "word/document.xml",
            "rId2",
            "hyperlink",
            "https://example.org/guide",
        )
        .part("[Content_Types].xml", content_types(false))
        .zip()
        .unwrap()
}

#[test]
fn redline_writes_each_hyperlink_that_a_change_touches_as_a_hyperlink_field() {
    let track = TrackChanges::new("Reviewer".to_owned());
    let edited = assert_redline_duality(
        &linked_document("guide"),
        &linked_document("short guide"),
        &track,
    );
    let instruction =
        r#"HYPERLINK "https://example.org/guide" \l "part" \t "_blank" \o "Open the guide" \h"#;
    assert_eq!(field_instructions(&edited), [instruction, instruction]);
    assert_eq!(main_elements(&edited, &["hyperlink"]).len(), 1);
    assert_eq!(main_elements(&edited, &["delInstrText"]).len(), 1);
}

#[test]
fn redline_reads_both_documents_with_their_own_tracked_changes_accepted() {
    let pending = |author: &str| {
        format!(
            concat!(
                r#"<w:p><w:r><w:t xml:space="preserve">The </w:t></w:r>"#,
                r#"<w:ins w:id="1" w:author="{0}" w:date="2026-12-01T00:00:00Z"><w:r><w:t xml:space="preserve">new </w:t></w:r></w:ins>"#,
                r#"<w:del w:id="2" w:author="{0}" w:date="2026-12-01T00:00:00Z"><w:r><w:delText xml:space="preserve">old </w:delText></w:r></w:del>"#,
                r#"<w:r><w:t>plan is ready.</w:t></w:r></w:p>"#,
            ),
            author
        )
    };
    let original = make_docx(&format!("{}{}", pending("Alpha"), p("We meet on Monday.")));
    let accepted = make_docx(&format!(
        "{}{}",
        p("The new plan is ready."),
        p("We meet on Monday.")
    ));
    let revised = make_docx(&format!("{}{}", pending("Beta"), p("We meet on Tuesday.")));
    let track = TrackChanges::new("Reviewer".to_owned());

    let same = redline(&original, &accepted, &track, EditLimits::default())
        .unwrap()
        .value;
    assert_eq!(open_mode(&same.docx, MarkupMode::NoMarkup).revisions(), []);
    assert_eq!(
        block_texts(&open_mode(&same.docx, MarkupMode::Original)),
        ["The new plan is ready.", "We meet on Monday."]
    );

    let edited = assert_redline_duality(&original, &revised, &track);
    assert_eq!(authors(&edited), ["Reviewer"]);
    assert_eq!(
        block_texts(&open_mode(
            &apply_review(&edited, Verb::Reject),
            MarkupMode::NoMarkup
        )),
        ["The new plan is ready.", "We meet on Monday."]
    );
}

#[test]
fn redline_accepts_the_tracked_changes_of_the_original_header() {
    let types = content_types(false).replace(
        "</Types>",
        r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>"#,
    );
    let document = |day: &str, header: &str| {
        let body = format!(
            r#"{}<w:sectPr><w:headerReference w:type="default" r:id="rId3"/></w:sectPr>"#,
            p(&format!("We meet on {day}."))
        );
        testing::docx(&body)
            .word_part("rId1", "styles", "styles.xml", "styles", BALLOON_STYLE)
            .word_part("rId3", "header", "header1.xml", "hdr", header)
            .part("[Content_Types].xml", types.clone())
            .zip()
            .unwrap()
    };
    let pending = concat!(
        r#"<w:p><w:r><w:t xml:space="preserve">Draft </w:t></w:r>"#,
        r#"<w:ins w:id="1" w:author="Alpha" w:date="2026-12-01T00:00:00Z"><w:r><w:t xml:space="preserve">two </w:t></w:r></w:ins>"#,
        r#"<w:r><w:t>of the plan</w:t></w:r></w:p>"#,
    );
    let track = TrackChanges::new("Reviewer".to_owned());
    let edited = assert_redline_duality(
        &document("Monday", pending),
        &document("Tuesday", &p("Draft two of the plan")),
        &track,
    );
    let header = Package::open(&edited, &Limits::default())
        .unwrap()
        .part("word/header1.xml")
        .unwrap()
        .to_vec();
    let header = String::from_utf8(header).unwrap();
    assert!(!header.contains("w:ins"), "{header}");
    assert!(header.contains("two "), "{header}");
    assert_eq!(authors(&edited), ["Reviewer"]);
}

/// A break that stands in its paragraph without a run, as some writers make, comes into the
/// redline in a run of its own inside its insertion or deletion, as in Word's comparison, both
/// where the paragraph is new and where it goes. (A paragraph follows it, since a deleted last
/// paragraph is a case of its own.)
#[test]
fn redline_puts_a_break_without_a_run_into_a_run_of_its_own() {
    let monday = "<w:p><w:r><w:t>We meet on Monday.</w:t></w:r></w:p>";
    let lines = "<w:p><w:r><w:t>Line one</w:t></w:r><w:br/><w:r><w:t>line two.</w:t></w:r></w:p>";
    let end = "<w:p><w:r><w:t>See you there.</w:t></w:r></w:p>";
    let v1 = make_docx(&format!("{monday}{end}"));
    let v2 = make_docx(&format!("{monday}{lines}{end}"));
    let track = TrackChanges::new("Reviewer".to_owned());
    for (from, to) in [(&v1, &v2), (&v2, &v1)] {
        let docx = assert_redline_duality(from, to, &track);
        let main = Package::open(&docx, &Limits::default())
            .unwrap()
            .part(testing::DOCUMENT)
            .map(|bytes| String::from_utf8(bytes.to_vec()).unwrap())
            .unwrap();
        assert!(main.contains("<w:r><w:br/></w:r>"), "{main}");
    }
}

/// A paragraph whose run declares the Strict namespace of WordprocessingML.
const STRICT_PARAGRAPH: &str = r#"<w:p><s:r xmlns:s="http://purl.oclc.org/ooxml/wordprocessingml/main"><s:t>See the plan.</s:t></s:r></w:p>"#;

/// Word reads each Strict namespace as its Transitional twin, also where the two forms mix: a
/// paragraph that declares a Strict namespace comes into the redline, and goes, as it stands.
#[test]
fn redline_adds_and_removes_a_paragraph_that_declares_a_strict_namespace() {
    let monday = p("We meet on Monday.");
    let end = p("See you there.");
    let without = format!("{monday}{end}");
    let with = format!("{monday}{STRICT_PARAGRAPH}{end}");
    let added = redline_main(&without, &with);
    assert!(
        added.contains("purl.oclc.org") && added.contains("<w:ins "),
        "{added}"
    );
    let removed = redline_main(&with, &without);
    assert!(removed.contains("<w:del "), "{removed}");
}

/// A paragraph "The party is <name><rest>", with `name` in a content control when `controlled`.
fn party(name: &str, rest: &str, controlled: bool) -> String {
    let named = if controlled {
        format!(
            r#"<w:sdt><w:sdtPr><w:alias w:val="Party"/><w:tag w:val="party"/><w:id w:val="1"/></w:sdtPr><w:sdtContent><w:r><w:t xml:space="preserve">{name}</w:t></w:r></w:sdtContent></w:sdt>"#
        )
    } else {
        format!(r#"<w:r><w:t xml:space="preserve">{name}</w:t></w:r>"#)
    };
    format!(
        r#"<w:p><w:r><w:t xml:space="preserve">The party is </w:t></w:r>{named}<w:r><w:t xml:space="preserve">{rest}</w:t></w:r></w:p>"#
    )
}

/// The main part of the redline of `original` and `revised`, each a body, after the checks of
/// [`assert_redline_duality`].
fn redline_main(original: &str, revised: &str) -> String {
    let docx = assert_redline_duality(
        &make_docx(original),
        &make_docx(revised),
        &TrackChanges::new("Reviewer".to_owned()),
    );
    Package::open(&docx, &Limits::default())
        .unwrap()
        .part(testing::DOCUMENT)
        .map(|bytes| String::from_utf8(bytes.to_vec()).unwrap())
        .unwrap()
}

/// The markup between the first `<w:sdtContent>` of `main` and its end, and the markup after it.
fn split_at_control(main: &str) -> (&str, &str) {
    let inside = main.split_once("<w:sdtContent>").unwrap().1;
    inside.split_once("</w:sdtContent>").unwrap()
}

/// Word's comparison holds none of the original's content controls that the revised document
/// lacks, and no change mark stands for one: a change across the edge of such a content
/// control is one change of the text without it.
#[test]
fn redline_holds_no_content_control_that_only_the_original_holds() {
    let end = p("See you there.");
    let removed = redline_main(
        &format!("{}{end}", party("Acme", " Ltd.", true)),
        &format!("{}{end}", party("Acme", " Ltd.", false)),
    );
    assert!(!removed.contains("w:sdt"), "{removed}");
    assert!(
        !removed.contains("w:ins") && !removed.contains("w:del"),
        "{removed}"
    );
    let across = redline_main(
        &format!("{}{end}", party("Acme Ltd", ".", true)),
        &format!("{}{end}", party("Beta Inc", ".", false)),
    );
    assert!(!across.contains("w:sdt"), "{across}");
    assert!(
        across.contains("Acme") && across.contains("Beta"),
        "{across}"
    );
}

/// A change inside a content control that both documents hold stands inside it, and a change
/// across its edge splits at the edge, each part on its side, as in Word's comparison.
#[test]
fn redline_splits_a_change_at_the_edge_of_a_content_control_that_both_documents_hold() {
    let end = p("See you there.");
    let deleted = redline_main(
        &format!("{}{end}", party("Acme Corp", " Ltd.", true)),
        &format!("{}{end}", party("Acme", " Ltd.", true)),
    );
    let (inside, after) = split_at_control(&deleted);
    assert!(
        inside.contains("<w:del ") && inside.contains(" Corp"),
        "{deleted}"
    );
    assert!(!after.contains("<w:del "), "{deleted}");
    let across = redline_main(
        &format!("{}{end}", party("Acme Corp", " Ltd.", true)),
        &format!("{}{end}", party("Beta", " Inc.", true)),
    );
    let (inside, after) = split_at_control(&across);
    assert!(
        inside.contains("Acme Corp") && inside.contains("Beta"),
        "{across}"
    );
    assert!(
        !inside.contains("Ltd") && !inside.contains("Inc"),
        "{across}"
    );
    assert!(after.contains("Ltd") && after.contains("Inc"), "{across}");
}

/// The places of the original text map onto the revised text: a place before a hunk stays, a
/// place after it moves by the hunk's change of length, and a place inside it comes to its
/// start, or to its end when it ends a range.
#[test]
fn maps_a_place_of_the_original_text_onto_the_revised_text() {
    let hunks = super::word_diff_hunks("one two three", "one 2 three");
    assert_eq!(super::mapped(&hunks, 2, false), 2);
    assert_eq!(super::mapped(&hunks, 5, false), 4);
    assert_eq!(super::mapped(&hunks, 5, true), 5);
    assert_eq!(super::mapped(&hunks, 7, false), 5);
    assert_eq!(super::mapped(&hunks, 10, true), 8);
}

/// Word compares by whole words: a changed word is deleted and inserted whole, also when the
/// old and new words share their first or last letters.
#[test]
fn trim_common_edges_keeps_whole_words() {
    let monday = "We meet on Monday.";
    assert_eq!(
        trim_common_edges(monday, monday, "We meet on Tuesday."),
        ("Monday", "Tuesday")
    );
    assert_eq!(
        trim_common_edges("Read the plan.", "the plan.", "the planet."),
        ("plan", "planet")
    );
    assert_eq!(
        trim_common_edges("A red car.", "A red car.", "A red cart."),
        ("car", "cart")
    );
}

/// When redlining falls back to paragraph-level deletion + insertion on a paragraph carrying a
/// bookmark, the inserted paragraph's `w:bookmarkStart`/`w:bookmarkEnd` `w:id` values must be
/// reassigned so the redlined document never contains duplicate bookmark IDs.
/// A document of one paragraph in the bookmark `bm_1`, numbered 1, of the word `word` and a
/// column break.
fn bookmarked(word: &str) -> Vec<u8> {
    make_docx(&format!(
        r#"<w:p><w:bookmarkStart w:id="1" w:name="bm_1"/><w:r><w:t>{word}</w:t><w:br w:type="column"/></w:r><w:bookmarkEnd w:id="1"/></w:p>"#
    ))
}

#[test]
fn rekeys_colliding_bookmark_ids_on_paragraph_replacement() {
    let original = bookmarked("anchor");
    let revised = bookmarked("column");
    let track = TrackChanges::new("Reviewer".to_owned());
    let out = redline(&original, &revised, &track, EditLimits::default())
        .expect("redline must succeed")
        .value
        .docx;
    let findings = PackageCheck::of(Target::default())
        .unwrap()
        .check(&out, &Limits::default())
        .unwrap();
    let dup_bookmarks: Vec<_> = findings
        .iter()
        .filter(|f| f.kind.name() == "duplicate-bookmark-id")
        .collect();
    assert!(
        dup_bookmarks.is_empty(),
        "redline emitted duplicate bookmark IDs: {dup_bookmarks:#?}"
    );
}
