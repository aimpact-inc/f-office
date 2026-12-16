//! Border minima tested through parsing, line breaking and placement with fixed fake widths.

use crate::layout::testing::{du, find_all, on_base_with, p, pass_with, table, x_du};
use crate::numbering::Numbering;
use crate::quirks::CellTextRoom;
use std::collections::BTreeSet;

#[test]
fn cell_room_uses_the_larger_sum_instead_of_clamping_each_side() {
    for (margin, border_left, border_right, grid, expected) in
        [(0, 24, 24, 1420, [1, 2]), (20, 8, 24, 1442, [1, 1])]
    {
        let props = format!(
            r#"<w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="{margin}" w:type="dxa"/><w:right w:w="{margin}" w:type="dxa"/></w:tblCellMar><w:tblBorders><w:left w:val="single" w:sz="{border_left}"/><w:right w:val="single" w:sz="{border_right}"/></w:tblBorders>"#
        );
        // The fake text is 70 pt wide. In the asymmetric case the combined minimum leaves
        // 70.1 pt, while separate minima would leave only 69.6 pt and wrap the last word.
        let text = p("nnnn nnnn nnnn");
        let body = table(&props, &[grid], &[("", &[&text])]);
        for (room, lines) in [CellTextRoom::Margins, CellTextRoom::CombinedBorderMinimum]
            .into_iter()
            .zip(expected)
        {
            let target = on_base_with(|p| p.with_variant(room));
            let pass = pass_with(&body, ("", Some(15)), None, Numbering::default(), target);
            let glyphs = find_all(&pass.list, 'n');
            assert_eq!(glyphs.len(), 12);
            let baselines: BTreeSet<_> = glyphs.iter().map(|g| (g.0, g.2)).collect();
            assert_eq!(baselines.len(), lines);
        }
    }
}

#[test]
fn legacy_explicit_indent_fixes_the_text_start_after_its_border_minimum() {
    use crate::quirks::TableIndent;
    for (margin, unindented, modern, old) in [(0, 1470, 1500, 1470), (80, 1520, 1550, 1440)] {
        for (indent, old_text, new_text) in [
            (None, old, unindented),
            (Some(0), old, 1440),
            (Some(120), old + 120, 1560),
        ] {
            let ind = indent.map_or_else(String::new, |value| {
                format!(r#"<w:tblInd w:w="{value}" w:type="dxa"/>"#)
            });
            let props = format!(
                r#"{ind}<w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="{margin}" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar><w:tblBorders><w:left w:val="single" w:sz="24"/></w:tblBorders>"#
            );
            let text = p("n");
            let body = table(&props, &[4000], &[("", &[&text])]);
            for (rule, expected) in [
                (TableIndent::FirstMargin, old_text),
                (TableIndent::ExplicitTextStart, new_text),
            ] {
                let target = on_base_with(|p| {
                    p.with_variant(CellTextRoom::CombinedBorderMinimum)
                        .with_variant(rule)
                });
                for (mode, twips) in [(14, expected), (15, modern + indent.unwrap_or(0))] {
                    let pass =
                        pass_with(&body, ("", Some(mode)), None, Numbering::default(), target);
                    let x = find_all(&pass.list, 'n')[0].1;
                    assert_eq!(x_du(x), du(twips));
                }
            }
        }
    }
}

#[test]
fn an_indent_with_a_wide_line_puts_the_first_grid_line_on_a_whole_twip_where_the_target_does() {
    use crate::layout::testing::target_at;
    use crate::quirks::{IndentLineRoom, TableIndent};
    use f_office_paint::Item;
    use f_office_units::Length;
    // Mode 14 at 600 dots an inch, an indent of 2 twips, no cell margins and a left line of
    // 0.75 pt (15 twips), so that the first cell's text starts at 1,442 twips and half the line
    // is 7.5 twips, wider than the margin. Exactly half the line puts the first grid line at
    // 1,434.5 twips and the line's left edge at 1,427, which rounds to dot 595; half the line
    // rounded up to 8 twips puts the grid line at 1,434 and the edge at 1,426.5, dot 594. The
    // text stays at the indent under both.
    let props = concat!(
        r#"<w:tblInd w:w="2" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
        r#"<w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#,
        r#"<w:tblBorders><w:left w:val="single" w:sz="6"/></w:tblBorders>"#
    );
    let body = table(props, &[4000], &[("", &[&p("n")])]);
    let place = |room: IndentLineRoom| {
        let target = target_at(600, |p| {
            p.with_variant(CellTextRoom::CombinedBorderMinimum)
                .with_variant(TableIndent::ExplicitTextStart)
                .with_variant(room)
        });
        let pass = pass_with(&body, ("", Some(14)), None, Numbering::default(), target);
        let line = pass.list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) if r.height.units() > 4 * r.width.units() => Some(r.x.units()),
                _ => None,
            })
            .min()
            .unwrap();
        (find_all(&pass.list, 'n')[0].1, line)
    };
    let (exact_text, exact_line) = place(IndentLineRoom::Exact);
    let (whole_text, whole_line) = place(IndentLineRoom::UpToTwip);
    assert_eq!(whole_text, exact_text);
    let dot = Length::UNITS_PER_TWIP * 1440 / 600;
    assert_eq!(exact_line, 595 * dot);
    assert_eq!(whole_line, 594 * dot);
}

#[test]
fn a_cell_without_a_margin_starts_its_text_half_its_line_down_to_a_twip_before_mode_15() {
    use crate::layout::testing::target_at;
    use crate::quirks::{HalfLineText, IndentLineRoom, TableIndent};
    use f_office_units::Length;
    // Mode 14 at 600 dots an inch, an indent of 2 twips, no cell margins and left lines of
    // 0.75 pt (15 twips) on both cells: half the line is 7.5 twips, wider than the margin, and
    // the first grid line lies 8 twips left of the indent, at 1,434 twips, the second 2,004
    // twips further right. Exactly half the line starts the texts at 1,441.5 and 3,445.5 twips,
    // dots 601 and 1,436; half the line rounded down to 7 twips starts them at 1,441 and 3,445,
    // dots 600 and 1,435. From mode 15 the rule does not hold.
    let props = concat!(
        r#"<w:tblInd w:w="2" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
        r#"<w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#,
        r#"<w:tblBorders><w:left w:val="single" w:sz="6"/>"#,
        r#"<w:insideV w:val="single" w:sz="6"/></w:tblBorders>"#
    );
    let body = table(props, &[2004, 2000], &[("", &[&p("n"), &p("m")])]);
    let starts = |text: HalfLineText, mode: u32| {
        let target = target_at(600, |p| {
            p.with_variant(CellTextRoom::CombinedBorderMinimum)
                .with_variant(TableIndent::ExplicitTextStart)
                .with_variant(IndentLineRoom::UpToTwip)
                .with_variant(text)
        });
        let pass = pass_with(&body, ("", Some(mode)), None, Numbering::default(), target);
        (
            find_all(&pass.list, 'n')[0].1,
            find_all(&pass.list, 'm')[0].1,
        )
    };
    let dot = Length::UNITS_PER_TWIP * 1440 / 600;
    let dots = |(first, second): (i64, i64)| (first / dot, second / dot);
    assert_eq!(dots(starts(HalfLineText::Exact, 14)), (601, 1436));
    assert_eq!(dots(starts(HalfLineText::DownToTwip, 14)), (600, 1435));
    assert_eq!(
        starts(HalfLineText::DownToTwip, 15),
        starts(HalfLineText::Exact, 15)
    );
}

#[test]
fn a_side_margin_that_nothing_sets_takes_the_default_where_the_target_gives_one() {
    use crate::quirks::{TableIndent, UnsetCellMargins};
    // A cell of 4,000 twips whose table sets side lines of `size` eighths of a point and no
    // margin, in mode 14 and without an indent, so that its grid lines lie at 1,440 and 5,440
    // twips. Without a margin, the text starts after the whole left line and ends at the right
    // grid line. With the default of 10 twips on each side, the text starts at the larger of the
    // margin and half the left line, and the lines leave the larger of the two margins and half
    // the two lines: (start, end) of the lines in twips after 1,440, before the device grid.
    for (size, after_line, default_sides) in
        [(2, (5, 4000), (10, 3990)), (16, (40, 4000), (20, 3980))]
    {
        let props = format!(
            r#"<w:tblLayout w:type="fixed"/><w:tblBorders><w:left w:val="single" w:sz="{size}"/><w:right w:val="single" w:sz="{size}"/></w:tblBorders>"#
        );
        let right = r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>m</w:t></w:r></w:p>"#;
        let cell = p("n") + right;
        let body = table(&props, &[4000], &[("", &[&cell])]);
        for (rule, (start, end)) in [
            (UnsetCellMargins::AfterLeftLine, after_line),
            (UnsetCellMargins::DefaultSides, default_sides),
        ] {
            let target = on_base_with(|p| {
                p.with_variant(CellTextRoom::CombinedBorderMinimum)
                    .with_variant(TableIndent::ExplicitTextStart)
                    .with_variant(rule)
            });
            let pass = pass_with(&body, ("", Some(14)), None, Numbering::default(), target);
            let left = find_all(&pass.list, 'n')[0].1;
            let right = find_all(&pass.list, 'm')[0].1;
            assert_eq!(x_du(left), du(1440 + start), "{rule:?} at {size}");
            // The start lies on the device grid and the lines keep their width from there, so the
            // right-aligned glyph of 100 twips lies the lines' width less its own right of it.
            let lines = (end - start - 100) * f_office_units::Length::UNITS_PER_TWIP;
            assert_eq!(right - left, lines, "{rule:?} at {size}");
        }
    }
}

#[test]
fn a_defined_table_style_leaves_unset_side_margins_at_zero_under_default_sides() {
    use crate::quirks::{TableIndent, UnsetCellMargins};
    // With a defined table style (even bare, with no properties), unset left and right cell
    // margins stay at 0 rather than taking the 10-twip unstyled default.
    let styles = r#"<w:style w:type="table" w:styleId="Bare"><w:name w:val="Bare"/></w:style>"#;
    let props = r#"<w:tblStyle w:val="Bare"/><w:tblLayout w:type="fixed"/>"#;
    let right = r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>m</w:t></w:r></w:p>"#;
    let cell = p("n") + right;
    let body = table(props, &[4000], &[("", &[&cell])]);
    let target = on_base_with(|p| {
        p.with_variant(CellTextRoom::CombinedBorderMinimum)
            .with_variant(TableIndent::ExplicitTextStart)
            .with_variant(UnsetCellMargins::DefaultSides)
    });
    let pass = pass_with(
        &body,
        (styles, Some(15)),
        None,
        Numbering::default(),
        target,
    );
    let left = find_all(&pass.list, 'n')[0].1;
    let right = find_all(&pass.list, 'm')[0].1;
    assert_eq!(x_du(left), du(1440));
    assert_eq!(
        right - left,
        (4000 - 100) * f_office_units::Length::UNITS_PER_TWIP
    );
}

#[test]
fn nested_table_clamps_negative_indent_to_zero_while_honoring_positive_and_top_level() {
    let target = on_base_with(Clone::clone);
    let inner_table = |ind: i32| {
        let props = format!(
            r#"<w:tblInd w:w="{ind}" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="100" w:type="dxa"/><w:right w:w="100" w:type="dxa"/></w:tblCellMar>"#
        );
        table(&props, &[3000], &[("", &[&p("n")])])
    };
    let outer_props = r#"<w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="100" w:type="dxa"/><w:right w:w="100" w:type="dxa"/></w:tblCellMar>"#;
    let first_x = |body: &str, mode: u32| {
        let pass = pass_with(body, ("", Some(mode)), None, Numbering::default(), target);
        x_du(find_all(&pass.list, 'n')[0].1)
    };
    for mode in [14, 15] {
        // Top-level tables honor negative indents.
        let top_zero = first_x(&inner_table(0), mode);
        let top_neg = first_x(&inner_table(-120), mode);
        assert_eq!(top_zero - top_neg, du(120), "top-level mode {mode}");

        // Nested tables clamp negative indents to 0, while keeping positive indents.
        let nest = |ind: i32| {
            let cell = inner_table(ind) + "<w:p/>";
            table(outer_props, &[5000], &[("", &[&cell])])
        };
        let nest_zero = first_x(&nest(0), mode);
        let nest_neg = first_x(&nest(-120), mode);
        let nest_pos = first_x(&nest(144), mode);
        assert_eq!(nest_neg, nest_zero, "nested negative mode {mode}");
        assert_eq!(nest_pos - nest_zero, du(144), "nested positive mode {mode}");
    }
}

#[test]
fn align_tables_row_by_row_aligns_centered_and_right_rows_by_own_cells() {
    use crate::layout::testing::Fake;
    use crate::testing::{WordParts, docx};

    let layout_x = |body: &str, align_rows: bool, ch: char| {
        let compat = if align_rows {
            "<w:compat><w:alignTablesRowByRow/></w:compat>"
        } else {
            "<w:compat/>"
        };
        let bytes = docx(body)
            .plain_styles()
            .word_part("s", "settings", "settings.xml", "settings", compat)
            .zip()
            .unwrap();
        let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let out = crate::layout_with_fonts(
            &pkg,
            (&Fake, &crate::ArtPictures::new()),
            &crate::Options::base(),
        )
        .unwrap()
        .value;
        x_du(find_all(&out.list, ch)[0].1)
    };

    let make_table = |jc: &str, bidi: bool| {
        let bidi_xml = if bidi { "<w:bidiVisual/>" } else { "" };
        format!(
            r#"<w:tbl><w:tblPr>{bidi_xml}<w:jc w:val="{jc}"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="960"/><w:gridCol w:w="960"/><w:gridCol w:w="960"/><w:gridCol w:w="960"/></w:tblGrid><w:tr><w:trPr><w:gridBefore w:val="1"/><w:wBefore w:w="960" w:type="dxa"/></w:trPr><w:tc><w:tcPr><w:gridSpan w:val="3"/><w:tcW w:w="2880" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr><w:tr><w:trPr><w:gridAfter w:val="1"/><w:wAfter w:w="960" w:type="dxa"/></w:trPr><w:tc><w:tcPr><w:gridSpan w:val="3"/><w:tcW w:w="2880" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
            p("a"),
            p("b"),
        )
    };

    for (jc, bidi, shift_a, shift_b) in [
        ("center", false, -480_i64, 480_i64),
        ("right", false, 0_i64, 960_i64),
        ("center", true, 480_i64, -480_i64),
        ("left", false, 0_i64, 0_i64),
    ] {
        let body = make_table(jc, bidi);
        assert_eq!(
            layout_x(&body, true, 'a') - layout_x(&body, false, 'a'),
            du(shift_a),
            "row a jc={jc} bidi={bidi}"
        );
        assert_eq!(
            layout_x(&body, true, 'b') - layout_x(&body, false, 'b'),
            du(shift_b),
            "row b jc={jc} bidi={bidi}"
        );
    }
}

#[test]
fn cell_left_start_uses_own_left_border_while_width_keeps_collapsed_borders() {
    use crate::layout::testing::target_at;
    // Three 2,000-twip cells with zero horizontal margins under `CombinedBorderMinimum` (600 dpi,
    // mode 15, page margin 1,440 twips). Cell 0 always has own left=right=6pt (120 twips, half=60),
    // so the table's grid starts at 1,440 + 60 = 1,500 twips and cell 1 spans [3,500, 5,500].
    // The middle cell's left text start uses half its OWN left border (not the collapsed neighbor
    // border), while its line width still subtracts half the sum of its collapsed side borders.
    let cell_with = |borders: &str, jc: &str, ch: char| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/>{borders}</w:tcPr><w:p><w:pPr><w:jc w:val="{jc}"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let b_lr = |l: &str, r: &str| format!("<w:tcBorders>{l}{r}</w:tcBorders>");
    let side = |tag: &str, sz: u32| format!(r#"<w:{tag} w:val="single" w:sz="{sz}"/>"#);
    let own48 = b_lr(&side("left", 48), &side("right", 48));
    let target = target_at(600, |p| p.with_variant(CellTextRoom::CombinedBorderMinimum));

    // Each case gives (tbl_borders, c1_borders, c2_borders, expected_left_twips, expected_width_twips).
    // The fake glyph 'm' is 100 twips wide, so right-aligned 'r' sits at left + width - 100.
    let cases = [
        // Own left=48, right=48 -> left_start=60, width=2000-120=1880
        ("", own48.clone(), own48.clone(), 60_i64, 1880_i64),
        // Neighbor-only left (omitted), own right=48 -> left_start=0, width=2000-120=1880
        ("", b_lr("", &side("right", 48)), own48.clone(), 0, 1880),
        // Explicit nil left overriding tblBorders insideV=48 -> left_start=0, width=2000-120=1880
        (
            r#"<w:tblBorders><w:left w:val="single" w:sz="48"/><w:insideV w:val="single" w:sz="48"/><w:right w:val="single" w:sz="48"/></w:tblBorders>"#,
            b_lr(r#"<w:left w:val="nil"/>"#, &side("right", 48)),
            own48.clone(),
            0,
            1880,
        ),
        // Thicker neighbor (c0 right=48 vs c1 own left=16=40 twips, half=20), c1 own right=16, c2 left=48
        // -> left_start=20, collapsed sides=(120,120) so width=2000-120=1880
        (
            "",
            b_lr(&side("left", 16), &side("right", 16)),
            own48.clone(),
            20,
            1880,
        ),
        // Neighbor-only right (c1 own left=48, right omitted; c2 left=48) -> left_start=60, width=1880
        ("", b_lr(&side("left", 48), ""), own48.clone(), 60, 1880),
    ];

    for (tbl_borders, c1_borders, c2_borders, left_twips, width_twips) in cases {
        let mut rows = String::new();
        for (jc, ch) in [("left", 'a'), ("right", 'r')] {
            rows.push_str("<w:tr>");
            rows.push_str(&cell_with(&own48, jc, 'x'));
            rows.push_str(&cell_with(&c1_borders, jc, ch));
            rows.push_str(&cell_with(&c2_borders, jc, 'z'));
            rows.push_str("</w:tr>");
        }
        let body = format!(
            concat!(
                r#"<w:tbl><w:tblPr><w:tblLayout w:type="fixed"/>{tbl_borders}"#,
                r#"<w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>"#,
                r#"<w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#,
            ),
            tbl_borders = tbl_borders,
            rows = rows,
        );
        let pass = pass_with(&body, ("", Some(15)), None, Numbering::default(), target);
        let left_x = find_all(&pass.list, 'a')[0].1;
        let right_x = find_all(&pass.list, 'r')[0].1;
        // 1,500 + 2,000 = 3,500 twips is the left grid line of cell 1.
        let unit = f_office_units::Length::UNITS_PER_TWIP;
        // At 600 dpi (2.4 twips/dot), check within 1 dot of exact start and exact width.
        let expected_left = (3500 + left_twips) * unit;
        assert!((left_x - expected_left).abs() <= 1524);
        assert_eq!(right_x - left_x, (width_twips - 100) * unit);
    }
}

#[test]
fn rtl_table_cell_left_start_uses_unmirrored_own_left_border() {
    use crate::layout::testing::target_at;
    // In a <w:bidiVisual/> table, cell 1 sits in the middle column visually. When its OOXML
    // <w:left> border is nil and <w:right> is 36 eighths (90 twips, half = 45 twips), Word uses
    // the unmirrored OOXML <w:left> (0) for the left-start minimum, whereas when <w:left> is 36
    // and <w:right> is nil, Word uses 45 twips — shifting cell 1 by +45 twips relative to the
    // <w:left val="nil"/> case across left, center, and right alignments.
    let b36 = r#"w:val="single" w:sz="36""#;
    let target = target_at(600, |p| p.with_variant(CellTextRoom::CombinedBorderMinimum));
    let cell1_x = |c1_borders: &str, jc: &str| {
        let body = format!(
            concat!(
                r#"<w:tbl><w:tblPr><w:bidiVisual/><w:tblLayout w:type="fixed"/>"#,
                r#"<w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>"#,
                r#"<w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>"#,
                r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:tcBorders><w:left {b36}/><w:right {b36}/></w:tcBorders></w:tcPr><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc>"#,
                r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:tcBorders>{c1_borders}</w:tcBorders></w:tcPr><w:p><w:pPr><w:jc w:val="{jc}"/></w:pPr><w:r><w:t>m</w:t></w:r></w:p></w:tc>"#,
                r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:tcBorders><w:left {b36}/><w:right {b36}/></w:tcBorders></w:tcPr><w:p><w:r><w:t>z</w:t></w:r></w:p></w:tc>"#,
                r#"</w:tr></w:tbl>"#,
            ),
            b36 = b36,
            c1_borders = c1_borders,
            jc = jc,
        );
        let pass = pass_with(&body, ("", Some(15)), None, Numbering::default(), target);
        find_all(&pass.list, 'm')[0].1
    };
    let left_nil = format!(r#"<w:left w:val="nil"/><w:right {b36}/>"#);
    let right_nil = format!(r#"<w:left {b36}/><w:right w:val="nil"/>"#);
    let expected = 45 * f_office_units::Length::UNITS_PER_TWIP;
    for jc in ["left", "center", "right"] {
        let diff = cell1_x(&right_nil, jc) - cell1_x(&left_nil, jc);
        assert!((diff - expected).abs() <= 3048, "jc={jc}: diff={diff}");
    }
}
