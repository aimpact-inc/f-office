//! The field refresh as rewrites of the editable XML parts: what it writes for each kind of
//! field, and what it leaves alone.

use f_office_opc::{Limits, Package, PartChange};

use super::{FieldRefreshPlan, plan_field_refresh};
use crate::configuration::NumberSeparators;
use crate::testing::{self, Builder, WordParts};

/// A complex field of the code `instr` whose cached result is `cached`.
fn field(instr: &str, cached: &str) -> String {
    format!(
        concat!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:t>{cached}</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        ),
        instr = instr,
        cached = cached,
    )
}

/// The plan of the field refresh of the package that `builder` makes.
fn refresh(builder: Builder) -> FieldRefreshPlan {
    let bytes = builder.plain_styles().zip().unwrap();
    let package = Package::open(&bytes, &Limits::default()).unwrap();
    plan_field_refresh(
        &package,
        NumberSeparators::default(),
        &f_office_xml::Limits::default(),
    )
    .unwrap()
}

/// The names of the parts that `plan` changes, each with its new bytes as text.
fn changed(plan: &FieldRefreshPlan) -> Vec<(String, String)> {
    plan.part_changes()
        .into_iter()
        .map(|change| match change {
            PartChange::Replace { name, data } => {
                (name.to_owned(), String::from_utf8(data.to_vec()).unwrap())
            }
            other => panic!("the refresh only replaces parts: {other:?}"),
        })
        .collect()
}

/// The new main document part of `plan`, which must change only it.
fn main_after(plan: &FieldRefreshPlan) -> String {
    let mut parts = changed(plan);
    assert_eq!(parts.len(), 1, "{parts:?}");
    let (name, xml) = parts.remove(0);
    assert_eq!(name, testing::DOCUMENT);
    xml
}

/// The main document part whose body holds `body`, as the package writes it.
fn main_of(body: &str) -> String {
    testing::word("document", &format!("<w:body>{body}</w:body>"))
}

#[test]
fn writes_the_new_result_between_the_separator_and_the_end_and_keeps_every_other_byte() {
    let plan = refresh(testing::docx(&format!(
        "<w:p>{}</w:p><w:p><w:r><w:t>kept</w:t></w:r></w:p>",
        field("=1+1", "9")
    )));
    assert_eq!(
        main_after(&plan),
        main_of(&format!(
            "<w:p>{}</w:p><w:p><w:r><w:t>kept</w:t></w:r></w:p>",
            field("=1+1", "9").replace(
                "<w:r><w:t>9</w:t></w:r>",
                r#"<w:r><w:t xml:space="preserve">2</w:t></w:r>"#
            )
        ))
    );
    assert_eq!(plan.report.updated_formulas, 1);
}

#[test]
fn leaves_a_field_that_holds_a_field_and_refreshes_the_inner_field() {
    let inner = field("=1+1", "9");
    let outer = format!(
        concat!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> = </w:instrText></w:r>"#,
            "{inner}",
            r#"<w:r><w:instrText xml:space="preserve"> +1 </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:t>OUTER</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        ),
        inner = inner,
    );
    let plan = refresh(testing::docx(&format!("<w:p>{outer}</w:p>")));
    let refreshed_inner = inner.replace(
        "<w:r><w:t>9</w:t></w:r>",
        r#"<w:r><w:t xml:space="preserve">2</w:t></w:r>"#,
    );
    assert_eq!(
        main_after(&plan),
        main_of(&format!(
            "<w:p>{}</w:p>",
            outer.replace(&inner, &refreshed_inner)
        ))
    );
    assert_eq!(plan.report.updated_formulas, 1);
}

#[test]
fn gives_a_field_without_a_separator_a_separator_and_its_result_before_its_end() {
    let code = concat!(
        r#"<w:r><w:rPr><w:i/></w:rPr><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> =2*3 </w:instrText></w:r>"#,
    );
    let end = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let plan = refresh(testing::docx(&format!("<w:p>{code}{end}</w:p>")));
    let result = concat!(
        r#"<w:r><w:rPr><w:i/></w:rPr><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">6</w:t></w:r>"#,
    );
    assert_eq!(
        main_after(&plan),
        main_of(&format!("<w:p>{code}{result}{end}</w:p>"))
    );
}

#[test]
fn writes_the_result_of_a_simple_field_into_its_content_also_of_an_empty_tag() {
    let plan = refresh(testing::docx(concat!(
        r#"<w:p><w:fldSimple w:instr="=1+2"/></w:p>"#,
        r#"<w:p><w:fldSimple w:instr="=2+2"><w:r><w:rPr><w:b/></w:rPr><w:t>0</w:t></w:r></w:fldSimple></w:p>"#,
    )));
    assert_eq!(
        main_after(&plan),
        main_of(concat!(
            r#"<w:p><w:fldSimple w:instr="=1+2"><w:r><w:t xml:space="preserve">3</w:t></w:r></w:fldSimple></w:p>"#,
            r#"<w:p><w:fldSimple w:instr="=2+2"><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">4</w:t></w:r></w:fldSimple></w:p>"#,
        ))
    );
    assert_eq!(plan.report.updated_formulas, 2);
}

#[test]
fn leaves_out_a_field_inside_the_result_of_another_field() {
    let inside = r#"<w:fldSimple w:instr="=2+2"><w:r><w:t>0</w:t></w:r></w:fldSimple>"#;
    let outer = field("=1+1", "9").replace(
        "<w:r><w:t>9</w:t></w:r>",
        &format!("<w:r><w:t>9</w:t></w:r>{inside}"),
    );
    let plan = refresh(testing::docx(&format!("<w:p>{outer}</w:p>")));
    let refreshed = outer.replace(
        &format!("<w:r><w:t>9</w:t></w:r>{inside}"),
        r#"<w:r><w:t xml:space="preserve">2</w:t></w:r>"#,
    );
    assert_eq!(
        main_after(&plan),
        main_of(&format!("<w:p>{refreshed}</w:p>"))
    );
    assert_eq!(plan.report.updated_formulas, 2);
}

#[test]
fn changes_a_header_alone_when_only_its_fields_change() {
    let plan = refresh(
        testing::docx(&format!("<w:p>{}</w:p>", field("=1+1", "2"))).word_part(
            "rIdHeader",
            "header",
            "header1.xml",
            "hdr",
            &format!("<w:p>{}</w:p>", field("=3*3", "0")),
        ),
    );
    let header = format!("<w:p>{}</w:p>", field("=3*3", "0")).replace(
        "<w:r><w:t>0</w:t></w:r>",
        r#"<w:r><w:t xml:space="preserve">9</w:t></w:r>"#,
    );
    assert_eq!(
        changed(&plan),
        [("word/header1.xml".to_owned(), testing::word("hdr", &header))]
    );
}

#[test]
fn plans_no_change_when_every_result_holds_or_its_field_is_locked() {
    let locked = field("=1+1", "STALE").replace(
        r#"w:fldCharType="begin""#,
        r#"w:fldCharType="begin" w:fldLock="true""#,
    );
    let plan = refresh(testing::docx(&format!(
        concat!(
            "<w:p>{current}</w:p>",
            "<w:p>{locked}</w:p>",
            r#"<w:p><w:fldSimple w:instr="=1+1" w:fldLock="1"><w:r><w:t>OLD</w:t></w:r></w:fldSimple></w:p>"#,
        ),
        current = field("=1+1", "2"),
        locked = locked,
    )));
    assert!(plan.is_empty(), "{:?}", changed(&plan));
    assert_eq!(plan.report.total_updated(), 0);
}
