//! Which dot a line exactly on half a dot takes in a header and in the body below a header that
//! reaches past the top margin (quirk `HeaderTwips`).

use crate::layout::testing::{find, on_base_with, pass_with};
use crate::numbering::Numbering;
use crate::quirks::{HeaderTwips, TwipLengthUnit};

/// The letters of the header's lines, one paragraph each.
const HEADER: [char; 4] = ['a', 'b', 'c', 'd'];

/// The letters of the body's lines, one paragraph each.
const BODY: [char; 8] = ['e', 'f', 'g', 'h', 'i', 'j', 'k', 'l'];

/// One paragraph of 1.5 lines in the fake font at 12.5 pt, whose line is 375 twips, without
/// space before or after.
fn paragraph(letter: char) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="25"/></w:rPr><w:t>{letter}</w:t></w:r></w:p>"#
    )
}

/// The baselines in dots of the header's lines and of the body's lines, on a page whose top
/// margin is 360 twips and whose header lies `distance` twips down, on a device that adds
/// lengths of whole twips in whole 1/4,096 pt and whose headers take `rule`.
fn baselines(distance: i64, rule: HeaderTwips) -> Vec<i64> {
    let header: String = HEADER.iter().map(|&letter| paragraph(letter)).collect();
    let section = format!(
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="360" w:right="1440" w:bottom="1440" w:left="1440" w:header="{distance}" w:footer="720"/></w:sectPr>"#
    );
    let body: String = BODY.iter().map(|&letter| paragraph(letter)).collect();
    let target = on_base_with(|profile| {
        profile
            .with_variant(TwipLengthUnit::Nearest4096ths)
            .with_variant(rule)
    });
    let list = pass_with(
        &(body + &section),
        ("", Some(15)),
        Some(&header),
        Numbering::default(),
        target,
    )
    .list;
    HEADER
        .iter()
        .chain(&BODY)
        .map(|&letter| find(&list, letter).2)
        .collect()
}

/// How many dots each line, the header's first, moves under `HeaderTwips::FromDistance` against
/// `HeaderTwips::Unstarted`, for a header `distance` twips down the page.
fn moves(distance: i64) -> Vec<i64> {
    baselines(distance, HeaderTwips::FromDistance)
        .into_iter()
        .zip(baselines(distance, HeaderTwips::Unstarted))
        .map(|(from_distance, unstarted)| from_distance - unstarted)
        .collect()
}

#[test]
fn moves_body_lines_on_half_a_dot_up_below_a_header_distance_held_above_its_place() {
    // A header distance of 723 twips is 148,070.4 of 1/4,096 pt, which the device holds as
    // 148,070, 0.4 above its place. Lines of 375 twips, 76,800 of 1/4,096 pt, add no rest, and
    // every fourth line lies on half a dot (723 + 375 is 1,098 twips, 457.5 dots), in the header
    // and in the body that starts below it at 2,223 twips. A line on half a dot takes the dot up
    // the page; in the body, that is not the dot that a place without a rest takes.
    let moved = moves(723);
    assert!(
        moved.iter().all(|&dots| dots == 0 || dots == -1),
        "{moved:?}"
    );
    assert!(moved[HEADER.len()..].contains(&-1), "{moved:?}");
}

#[test]
fn moves_header_lines_on_half_a_dot_down_below_a_header_distance_held_below_its_place() {
    // 726 twips is 148,684.8 of 1/4,096 pt, held 0.2 below its place: a line on half a dot
    // takes the dot down the page; in the header, that is not the dot that a place without a
    // rest takes.
    let moved = moves(726);
    assert!(
        moved.iter().all(|&dots| dots == 0 || dots == 1),
        "{moved:?}"
    );
    assert!(moved[..HEADER.len()].contains(&1), "{moved:?}");
}

#[test]
fn keeps_every_line_below_a_header_distance_of_whole_4096ths() {
    // 720 twips is 147,456 of 1/4,096 pt, which leaves no rest: every line takes the dot that a
    // place without a rest takes.
    assert_eq!(moves(720), vec![0; HEADER.len() + BODY.len()]);
}
