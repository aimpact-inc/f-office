//! Characterization tests of the review of tracked changes: the body that accepting and
//! rejecting every revision leaves, for each of the 24 kinds of revision element that the
//! review knows, frozen as the planner writes it now, so that a planner that takes its place
//! writes the same. They freeze the planner's output, which no rendering of Word checked: the
//! cell markers, the numbering change and the custom XML ranges are records that both reviews
//! drop and that leave their content.

use std::fmt::Write as _;

use f_office_opc::{Limits, write_package};

use super::{At, File, Operation, Verb, body_xml};
use crate::transaction::lower::review::REVISION_LOCALS;

/// A table of one row of one cell, with the table, row and cell properties `table`, `row` and
/// `cell`, the grid `grid`, and the row exceptions `exceptions`.
fn table((table, grid): (&str, &str), (exceptions, row): (&str, &str), cell: &str) -> String {
    format!(
        "<w:tbl><w:tblPr>{table}</w:tblPr><w:tblGrid>{grid}</w:tblGrid><w:tr>{exceptions}<w:trPr>{row}</w:trPr><w:tc><w:tcPr>{cell}</w:tcPr><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"
    )
}

/// Each fixture: what it holds, the kinds of revision element that it holds, and its body.
fn fixtures() -> Vec<(&'static str, Vec<&'static str>, String)> {
    vec![
        (
            "runs inserted and deleted",
            vec!["ins", "del"],
            r#"<w:p><w:ins w:id="1" w:author="A"><w:r><w:t>new</w:t></w:r></w:ins><w:del w:id="2" w:author="A"><w:r><w:delText>old</w:delText></w:r></w:del><w:r><w:t>kept</w:t></w:r></w:p>"#.to_owned(),
        ),
        (
            "paragraph marks inserted and deleted",
            vec!["ins", "del"],
            r#"<w:p><w:pPr><w:rPr><w:ins w:id="1" w:author="A"/></w:rPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p><w:p><w:pPr><w:rPr><w:del w:id="2" w:author="A"/></w:rPr></w:pPr><w:r><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>three</w:t></w:r></w:p>"#.to_owned(),
        ),
        (
            "a move with its ranges",
            vec![
                "moveFrom",
                "moveTo",
                "moveFromRangeStart",
                "moveFromRangeEnd",
                "moveToRangeStart",
                "moveToRangeEnd",
            ],
            r#"<w:p><w:moveFromRangeStart w:id="1" w:author="A" w:name="move1"/><w:moveFrom w:id="2" w:author="A"><w:r><w:t>moved</w:t></w:r></w:moveFrom><w:moveFromRangeEnd w:id="1"/><w:r><w:t>stay</w:t></w:r></w:p><w:p><w:moveToRangeStart w:id="3" w:author="A" w:name="move1"/><w:moveTo w:id="4" w:author="A"><w:r><w:t>moved</w:t></w:r></w:moveTo><w:moveToRangeEnd w:id="3"/></w:p>"#.to_owned(),
        ),
        (
            "paragraph and run properties",
            vec!["pPrChange", "rPrChange"],
            r#"<w:p><w:pPr><w:jc w:val="center"/><w:pPrChange w:id="1" w:author="A"><w:pPr><w:jc w:val="left"/></w:pPr></w:pPrChange></w:pPr><w:r><w:rPr><w:b/><w:rPrChange w:id="2" w:author="A"><w:rPr><w:i/></w:rPr></w:rPrChange></w:rPr><w:t>x</w:t></w:r></w:p>"#.to_owned(),
        ),
        (
            "section properties",
            vec!["sectPrChange"],
            r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:sectPrChange w:id="1" w:author="A"><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:sectPrChange></w:sectPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#.to_owned(),
        ),
        (
            "table, grid, row, exception and cell properties",
            vec![
                "tblPrChange",
                "tblGridChange",
                "tblPrExChange",
                "trPrChange",
                "tcPrChange",
            ],
            table(
                (
                    r#"<w:tblW w:w="0" w:type="auto"/><w:tblPrChange w:id="1" w:author="A"><w:tblPr><w:tblW w:w="5000" w:type="pct"/></w:tblPr></w:tblPrChange>"#,
                    r#"<w:gridCol w:w="2000"/><w:tblGridChange w:id="2"><w:tblGrid><w:gridCol w:w="1000"/></w:tblGrid></w:tblGridChange>"#,
                ),
                (
                    r#"<w:tblPrEx><w:jc w:val="center"/><w:tblPrExChange w:id="3" w:author="A"><w:tblPrEx/></w:tblPrExChange></w:tblPrEx>"#,
                    r#"<w:cantSplit/><w:trPrChange w:id="4" w:author="A"><w:trPr/></w:trPrChange>"#,
                ),
                r#"<w:tcW w:w="2000" w:type="dxa"/><w:tcPrChange w:id="5" w:author="A"><w:tcPr><w:tcW w:w="1000" w:type="dxa"/></w:tcPr></w:tcPrChange>"#,
            ),
        ),
        (
            "cells inserted, deleted and merged",
            vec!["cellIns", "cellDel", "cellMerge"],
            [
                r#"<w:cellIns w:id="1" w:author="A"/>"#,
                r#"<w:cellDel w:id="2" w:author="A"/>"#,
                r#"<w:cellMerge w:id="3" w:author="A" w:vMerge="cont"/>"#,
            ]
            .map(|cell| table((r#"<w:tblW w:w="0" w:type="auto"/>"#, r#"<w:gridCol w:w="2000"/>"#), ("", ""), cell))
            .concat(),
        ),
        (
            "table rows inserted and deleted",
            vec!["ins", "del"],
            [
                r#"<w:ins w:id="1" w:author="A"/>"#,
                r#"<w:del w:id="2" w:author="A"/>"#,
            ]
            .map(|row| table((r#"<w:tblW w:w="0" w:type="auto"/>"#, r#"<w:gridCol w:w="2000"/>"#), ("", row), ""))
            .concat(),
        ),
        (
            "numbering",
            vec!["numberingChange"],
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/><w:numberingChange w:id="1" w:author="A" w:original="%1."/></w:numPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#.to_owned(),
        ),
        (
            "custom XML inserted and deleted",
            vec![
                "customXmlInsRangeStart",
                "customXmlInsRangeEnd",
                "customXmlDelRangeStart",
                "customXmlDelRangeEnd",
            ],
            r#"<w:p><w:customXmlInsRangeStart w:id="1" w:author="A"/><w:customXml w:element="a"><w:r><w:t>in</w:t></w:r></w:customXml><w:customXmlInsRangeEnd w:id="1"/><w:customXmlDelRangeStart w:id="2" w:author="A"/><w:customXml w:element="b"><w:r><w:t>out</w:t></w:r></w:customXml><w:customXmlDelRangeEnd w:id="2"/></w:p>"#.to_owned(),
        ),
    ]
}

/// The body of `body` after the review `verb` of every revision, as the planner writes it, or
/// its fault.
fn reviewed(body: &str, verb: Verb) -> String {
    let file = File::new(body);
    let mut operation = Operation::new(verb);
    operation.at = Some(At::AllRevisions);
    let planned = match file.plan(&[operation]) {
        Ok(planned) => planned,
        Err(error) => return format!("fault: {:?}", error.fault),
    };
    body_xml(&write_package(&file.bytes, &planned.part_changes(), &Limits::default()).unwrap())
}

/// The bodies after accepting and after rejecting every revision of each fixture.
fn outcomes() -> Vec<(&'static str, String, String)> {
    fixtures()
        .into_iter()
        .map(|(name, _, body)| {
            (
                name,
                reviewed(&body, Verb::Accept),
                reviewed(&body, Verb::Reject),
            )
        })
        .collect()
}

#[test]
fn the_fixtures_hold_every_kind_of_revision_element_that_the_review_knows() {
    let held: Vec<&str> = fixtures()
        .into_iter()
        .flat_map(|(name, kinds, body)| {
            for kind in &kinds {
                assert!(body.contains(&format!("<w:{kind} ")), "{name}: {kind}");
            }
            kinds
        })
        .collect();
    for kind in REVISION_LOCALS {
        assert!(held.contains(&kind), "{kind}");
    }
    assert_eq!(REVISION_LOCALS.len(), 24);
}

#[test]
fn accepting_and_rejecting_every_revision_of_each_kind_writes_the_frozen_bodies() {
    let plain = table(
        (
            r#"<w:tblW w:w="0" w:type="auto"/>"#,
            r#"<w:gridCol w:w="2000"/>"#,
        ),
        ("", ""),
        "",
    );
    let cells = [plain.as_str(); 3].concat();
    let rows_accepted = format!("{plain}<w:p/>");
    let rows_rejected = format!("<w:p/>{plain}");
    let expected: Vec<(&str, &str, &str)> = vec![
        (
            "runs inserted and deleted",
            "<w:p><w:r><w:t>new</w:t></w:r><w:r><w:t>kept</w:t></w:r></w:p>",
            "<w:p><w:r><w:t>old</w:t></w:r><w:r><w:t>kept</w:t></w:r></w:p>",
        ),
        (
            "paragraph marks inserted and deleted",
            "<w:p><w:pPr><w:rPr></w:rPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r><w:r><w:t>three</w:t></w:r></w:p>",
            "<w:p><w:pPr><w:rPr></w:rPr></w:pPr><w:r><w:t>one</w:t></w:r><w:r><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>three</w:t></w:r></w:p>",
        ),
        (
            "a move with its ranges",
            "<w:p><w:r><w:t>stay</w:t></w:r></w:p><w:p><w:r><w:t>moved</w:t></w:r></w:p>",
            "<w:p><w:r><w:t>moved</w:t></w:r><w:r><w:t>stay</w:t></w:r></w:p><w:p></w:p>",
        ),
        (
            "paragraph and run properties",
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
        ),
        (
            "section properties",
            r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#,
        ),
        (
            "table, grid, row, exception and cell properties",
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tblPrEx><w:jc w:val="center"/></w:tblPrEx><w:trPr><w:cantSplit/></w:trPr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
            r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tblPrEx></w:tblPrEx><w:trPr></w:trPr><w:tc><w:tcPr><w:tcW w:w="1000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
        ),
        ("cells inserted, deleted and merged", &cells, &cells),
        (
            "table rows inserted and deleted",
            &rows_accepted,
            &rows_rejected,
        ),
        (
            "numbering",
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#,
        ),
        (
            "custom XML inserted and deleted",
            r#"<w:p><w:customXml w:element="a"><w:r><w:t>in</w:t></w:r></w:customXml><w:customXml w:element="b"><w:r><w:t>out</w:t></w:r></w:customXml></w:p>"#,
            r#"<w:p><w:customXml w:element="a"><w:r><w:t>in</w:t></w:r></w:customXml><w:customXml w:element="b"><w:r><w:t>out</w:t></w:r></w:customXml></w:p>"#,
        ),
    ];
    let outcomes = outcomes();
    let listing = outcomes
        .iter()
        .fold(String::new(), |mut listing, (name, accepted, rejected)| {
            write!(
                listing,
                "\n{name}\n  accept: {accepted}\n  reject: {rejected}"
            )
            .unwrap();
            listing
        });
    let found: Vec<(&str, &str, &str)> = outcomes
        .iter()
        .map(|(name, accepted, rejected)| (*name, accepted.as_str(), rejected.as_str()))
        .collect();
    assert_eq!(found, expected, "{listing}");
}
