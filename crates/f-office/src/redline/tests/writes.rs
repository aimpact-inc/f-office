//! Characterization tests of the parts that the redline writes itself, beside the edits that it
//! plans: every part of the original that the redline changes, frozen as it writes it now, for
//! each pass that writes a part of its own. The passes are the cut of the content controls that
//! only the original holds, the import of the relationships of inserted content, the new
//! numbers of colliding bookmarks, the hyperlinks that a change touches as hyperlink fields,
//! and the markup of a copied element with the namespaces that it declares; the comment tests
//! freeze the anchors of the comments. They freeze the output, which no rendering of Word
//! checked, so that a writer that takes their place writes the same.

use f_office_docx::testing::{assert_frozen, changed_parts};

use super::super::redline;
use super::{
    STRICT_PARAGRAPH, bookmarked, inserted_relationships, linked_document, make_docx, p, party,
};
use crate::edit::{EditLimits, TrackChanges};

/// The parts of `original` that its redline with `revised` by the author `Reviewer` changes.
fn redlined_parts(original: &[u8], revised: &[u8]) -> String {
    let track = TrackChanges::new("Reviewer".to_owned());
    let edited = redline(original, revised, &track, EditLimits::default())
        .unwrap()
        .value
        .docx;
    changed_parts(original, &edited).unwrap()
}

/// Each redline that runs a pass that writes a part itself: what it holds, the original and
/// the revised document.
fn redlines() -> Vec<(&'static str, Vec<u8>, Vec<u8>)> {
    let end = p("See you there.");
    let monday = p("We meet on Monday.");
    let (imported, importing) = inserted_relationships();
    vec![
        (
            "a content control that only the original holds",
            make_docx(&format!("{}{end}", party("Acme", " Ltd.", true))),
            make_docx(&format!("{}{end}", party("Acme", " Ltd.", false))),
        ),
        (
            "a change across the edge of a content control that only the original holds",
            make_docx(&format!("{}{end}", party("Acme Ltd", ".", true))),
            make_docx(&format!("{}{end}", party("Beta Inc", ".", false))),
        ),
        (
            "inserted content with relationships of other IDs",
            imported,
            importing,
        ),
        (
            "a replaced paragraph in a bookmark",
            bookmarked("anchor"),
            bookmarked("column"),
        ),
        (
            "a change of the text of a hyperlink",
            linked_document("guide"),
            linked_document("short guide"),
        ),
        (
            "an added paragraph that declares a Strict namespace",
            make_docx(&format!("{monday}{end}")),
            make_docx(&format!("{monday}{STRICT_PARAGRAPH}{end}")),
        ),
        (
            "a removed paragraph that declares a Strict namespace",
            make_docx(&format!("{monday}{STRICT_PARAGRAPH}{end}")),
            make_docx(&format!("{monday}{end}")),
        ),
    ]
}

#[test]
fn the_redline_writes_the_frozen_parts_of_each_pass_that_writes_a_part_itself() {
    let expected: Vec<(&str, &str)> = vec![
        (
            "a content control that only the original holds",
            r#"word/document.xml = <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t xml:space="preserve">The party is </w:t></w:r><w:r><w:t xml:space="preserve">Acme</w:t></w:r><w:r><w:t xml:space="preserve"> Ltd.</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">See you there.</w:t></w:r></w:p></w:body></w:document>"#,
        ),
        (
            "a change across the edge of a content control that only the original holds",
            r#"word/document.xml = <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t xml:space="preserve">The party is </w:t></w:r><w:del w:id="0" w:author="Reviewer"><w:r><w:delText>Acme</w:delText></w:r></w:del><w:ins w:id="1" w:author="Reviewer"><w:r><w:t>Beta</w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> </w:t></w:r><w:del w:id="2" w:author="Reviewer"><w:r><w:delText>Ltd</w:delText></w:r></w:del><w:ins w:id="3" w:author="Reviewer"><w:r><w:t>Inc</w:t></w:r></w:ins><w:r><w:t xml:space="preserve">.</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">See you there.</w:t></w:r></w:p></w:body></w:document>"#,
        ),
        (
            "inserted content with relationships of other IDs",
            concat!(
                r#"[Content_Types].xml = <Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Default Extension="png" ContentType="image/png"/></Types>"#,
                "\n  ",
                r#"word/_rels/document.xml.rels = <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/old" TargetMode="External"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/new" TargetMode="External"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#,
                "\n  ",
                r#"word/document.xml = <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t xml:space="preserve">Clause 1.</w:t></w:r></w:p><w:p><w:pPr><w:rPr><w:ins w:id="0" w:author="Reviewer"/></w:rPr></w:pPr><w:ins w:id="1" w:author="Reviewer"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>HYPERLINK &quot;https://example.org/old&quot; \h</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Old site</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:ins><w:ins w:id="2" w:author="Reviewer"><w:r><w:t xml:space="preserve"> and </w:t></w:r></w:ins><w:ins w:id="3" w:author="Reviewer"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>HYPERLINK &quot;https://example.org/new&quot; \h</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>new site</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:ins></w:p><w:p><w:pPr><w:rPr><w:ins w:id="4" w:author="Reviewer"/></w:rPr></w:pPr><w:ins w:id="5" w:author="Reviewer"><w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="457200"/><wp:docPr id="1" name="Picture 1"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="Picture 1"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId4"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:ins></w:p></w:body></w:document>"#,
                "\n  ",
                "word/media/image1.png = 88 bytes",
            ),
        ),
        (
            "a replaced paragraph in a bookmark",
            r#"word/document.xml = <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:pPr><w:rPr><w:del w:id="2" w:author="Reviewer"/></w:rPr></w:pPr><w:bookmarkStart w:id="1" w:name="bm_1"/><w:del w:id="3" w:author="Reviewer"><w:r><w:delText>anchor</w:delText><w:br w:type="column"/></w:r></w:del><w:bookmarkEnd w:id="1"/></w:p><w:p><w:pPr><w:rPr><w:ins w:id="4" w:author="Reviewer"/></w:rPr></w:pPr><w:ins w:id="5" w:author="Reviewer"><w:bookmarkStart w:id="2" w:name="bm_1"/><w:r><w:t>column</w:t><w:br w:type="column"/></w:r><w:bookmarkEnd w:id="2"/></w:ins></w:p></w:body></w:document>"#,
        ),
        (
            "a change of the text of a hyperlink",
            r#"word/document.xml = <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:pPr><w:rPr><w:del w:id="0" w:author="Reviewer"/></w:rPr></w:pPr><w:del w:id="1" w:author="Reviewer"><w:r><w:delText xml:space="preserve">Read the </w:delText></w:r></w:del><w:del w:id="2" w:author="Reviewer"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:delInstrText>HYPERLINK &quot;https://example.org/guide&quot; \l &quot;part&quot; \t &quot;_blank&quot; \o &quot;Open the guide&quot; \h</w:delInstrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:delText>guide</w:delText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:del></w:p><w:p><w:pPr><w:rPr><w:ins w:id="3" w:author="Reviewer"/></w:rPr></w:pPr><w:ins w:id="4" w:author="Reviewer"><w:r><w:t xml:space="preserve">Read the </w:t></w:r></w:ins><w:ins w:id="5" w:author="Reviewer"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>HYPERLINK &quot;https://example.org/guide&quot; \l &quot;part&quot; \t &quot;_blank&quot; \o &quot;Open the guide&quot; \h</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>short guide</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:ins></w:p><w:p><w:hyperlink r:id="rId2"><w:r><w:t>Notes</w:t></w:r></w:hyperlink></w:p></w:body></w:document>"#,
        ),
        (
            "an added paragraph that declares a Strict namespace",
            r#"word/document.xml = <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t xml:space="preserve">We meet on Monday.</w:t></w:r></w:p><w:p><w:pPr><w:rPr><w:ins w:id="0" w:author="Reviewer"/></w:rPr></w:pPr><w:ins w:id="1" w:author="Reviewer"><s:r xmlns:s="http://purl.oclc.org/ooxml/wordprocessingml/main"><s:t>See the plan.</s:t></s:r></w:ins></w:p><w:p><w:r><w:t xml:space="preserve">See you there.</w:t></w:r></w:p></w:body></w:document>"#,
        ),
        (
            "a removed paragraph that declares a Strict namespace",
            r#"word/document.xml = <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t xml:space="preserve">We meet on Monday.</w:t></w:r></w:p><w:p><w:pPr><w:rPr><w:del w:id="0" w:author="Reviewer"/></w:rPr></w:pPr><w:del w:id="1" w:author="Reviewer"><s:r xmlns:s="http://purl.oclc.org/ooxml/wordprocessingml/main"><s:delText>See the plan.</s:delText></s:r></w:del></w:p><w:p><w:r><w:t xml:space="preserve">See you there.</w:t></w:r></w:p></w:body></w:document>"#,
        ),
    ];
    let found: Vec<(&str, String)> = redlines()
        .into_iter()
        .map(|(name, original, revised)| (name, redlined_parts(&original, &revised)))
        .collect();
    assert_frozen(&found, &expected);
}
