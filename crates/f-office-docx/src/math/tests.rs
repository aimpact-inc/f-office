use super::{
    BAR_SIDE, DISPLAY_JUSTIFICATION, FRACTION_KIND, LETTER_STYLE, LIMIT_LOCATION,
    display_alignment, holds_only_equations, read,
};
use crate::body::{
    BarMark, BarSide, BaseBox, CellJustification, Content, GapMinimum, GridKind, GrownMark,
    MathBoxMark, MatrixBase, MatrixMark, MatrixSettings, NaryMark, RadicalMark, RowSpacing, Run,
    ScriptMark, ScriptSide, StackMark,
};
use crate::enumerations::assert_names;
use crate::ns::{M, W};
use crate::props::{Alignment, FontRef, Limit, MathDelimiter, MathScript, MathStep, MathStyle};
use crate::reader::PartReader;
use crate::warnings::ReadAs;
use f_office_units::Length;
use f_office_xml::{Document, Limits};

/// The runs of an equation without the marks of [`ScriptMark`] or [`MathBoxMark::BoxEdge`], which
/// only place scripts or close structure-box italic correction.
fn runs(math: &str) -> Vec<Run> {
    let mut runs = marked_runs(math);
    runs.retain(|r| {
        !matches!(
            r.content.first(),
            Some(Content::Scripts(_) | Content::MathBox(MathBoxMark::BoxEdge))
        )
    });
    runs
}

fn marked_runs(math: &str) -> Vec<Run> {
    let xml = format!(r#"<m:oMath xmlns:m="{M}" xmlns:w="{W}">{math}</m:oMath>"#);
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let mut runs = Vec::new();
    read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        (MathScript::default(), false, None),
        &mut runs,
    );
    runs
}

fn text(runs: &[Run]) -> String {
    runs.iter()
        .flat_map(|r| r.content.iter())
        .map(|c| match c {
            Content::Text(t) => t.clone(),
            Content::LineBreak => "/".into(),
            // The marks of a grown delimiter or structure-box italic edge draw nothing themselves.
            Content::Grown(_) | Content::MathBox(MathBoxMark::BoxEdge) => String::new(),
            _ => "?".into(),
        })
        .collect()
}

#[test]
fn puts_a_thin_space_between_a_function_and_its_argument() {
    let plain = r#"<m:rPr><m:sty m:val="p"/></m:rPr>"#;
    let function = |argument: &str| {
        format!(
            "<m:func><m:fName><m:r>{plain}<m:t>sin</m:t></m:r></m:fName><m:e>{argument}</m:e></m:func>"
        )
    };
    let letter = runs(&function("<m:r><m:t>x</m:t></m:r>"));
    assert_eq!(text(&letter), "sin\u{2009}\u{1D465}");
    // A run that starts with an opening fence omits the thin space too, like a delimiter.
    let parenthesis = runs(&function("<m:r><m:t>(x)</m:t></m:r>"));
    assert_eq!(text(&parenthesis), "sin(\u{1D465})");
    let delimited = runs(&function("<m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d>"));
    assert_eq!(text(&delimited), "sin(\u{1D465})");
}

/// The kinds of the warnings of reading the equation `math`, and its text.
fn math_warnings(math: &str) -> (Vec<&'static str>, String) {
    let xml = format!(r#"<m:oMath xmlns:m="{M}" xmlns:w="{W}">{math}</m:oMath>"#);
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let mut reader = PartReader::new(&doc);
    let mut runs = Vec::new();
    read(
        &mut reader,
        doc.root().unwrap(),
        (MathScript::default(), false, None),
        &mut runs,
    );
    let mut warnings = crate::Warnings::new();
    reader.finish(&mut warnings);
    let kinds = warnings.iter().map(|(warning, _)| warning.kind()).collect();
    (kinds, text(&runs))
}

#[test]
fn warns_of_each_structure_that_it_lays_out_as_a_row_unless_it_draws_nothing_of_its_own() {
    let x = "<m:e><m:r><m:t>x</m:t></m:r></m:e>";
    let n = "<m:lim><m:r><m:t>n</m:t></m:r></m:lim>";
    let hidden = r#"<m:hideTop/><m:hideBot m:val="on"/><m:hideLeft m:val="1"/><m:hideRight/>"#;
    let structure = vec!["math-structure-not-supported"];
    let cases = [
        // A box that holds a break warns once for the part.
        (
            format!("<m:box><m:boxPr><m:brk/></m:boxPr>{x}</m:box>"),
            structure.clone(),
        ),
        (
            format!(
                "<m:box><m:e><m:box><m:boxPr><m:brk/></m:boxPr>{x}</m:box></m:e></m:box><m:box><m:boxPr><m:brk/></m:boxPr>{x}</m:box>"
            ),
            structure,
        ),
        // No warning: border boxes, plain/operator-emulator boxes, and all other structures that the walk lays out.
        (
            format!(r#"<m:box><m:boxPr><m:opEmu m:val="on"/></m:boxPr>{x}</m:box>"#),
            vec![],
        ),
        (format!("<m:borderBox>{x}</m:borderBox>"), vec![]),
        (
            format!(
                "<m:borderBox><m:borderBoxPr><m:hideTop/><m:hideBot/><m:hideLeft/></m:borderBoxPr>{x}</m:borderBox>"
            ),
            vec![],
        ),
        (
            format!(
                "<m:borderBox><m:borderBoxPr>{hidden}<m:strikeH/></m:borderBoxPr>{x}</m:borderBox>"
            ),
            vec![],
        ),
        (
            format!(
                r#"<m:borderBox><m:borderBoxPr>{hidden}<m:strikeV m:val="off"/></m:borderBoxPr>{x}</m:borderBox>"#
            ),
            vec![],
        ),
        (format!("<m:box>{x}</m:box>"), vec![]),
        (format!("<m:acc>{x}</m:acc>"), vec![]),
        (format!("<m:groupChr>{x}</m:groupChr>"), vec![]),
        (format!("<m:limLow>{x}{n}</m:limLow>"), vec![]),
        (format!("<m:limUpp>{x}{n}</m:limUpp>"), vec![]),
        (format!("<m:m><m:mr>{x}{x}</m:mr></m:m>"), vec![]),
        (format!(r#"<m:bar><m:barPr><m:pos m:val="top"/></m:barPr>{x}</m:bar>"#), vec![]),
        (
            format!(r#"<m:rad><m:radPr><m:degHide m:val="on"/></m:radPr><m:deg/>{x}</m:rad>"#),
            vec![],
        ),
        (
            format!(r#"<m:box><m:boxPr><m:opEmu m:val="off"/><m:noBreak/></m:boxPr>{x}</m:box>"#),
            vec![],
        ),
        (
            "<m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f>"
                .into(),
            vec![],
        ),
        (
            format!("<m:sSup>{x}<m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup><m:d>{x}</m:d>"),
            vec![],
        ),
    ];
    for (math, want) in cases {
        let (kinds, text) = math_warnings(&math);
        assert_eq!(kinds, want, "{math}");
        assert!(
            text.contains('\u{1D465}') || text.contains('1'),
            "{math}: {text}"
        );
    }
}

#[test]
fn marks_the_text_of_a_phantom_that_is_not_shown() {
    let phantom = |settings: &str| {
        let read = runs(&format!(
            "<m:phant><m:phantPr>{settings}</m:phantPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:phant>"
        ));
        (read[0].props.phantom, read[0].props.hidden)
    };
    assert_eq!(phantom(""), (None, None));
    assert_eq!(phantom(r#"<m:show m:val="on"/>"#), (None, None));
    assert_eq!(phantom(r#"<m:show m:val="0"/>"#), (Some(true), None));
    // Not shown and with zero width, the text is hidden: it takes no room either.
    assert_eq!(
        phantom(r#"<m:show m:val="off"/><m:zeroWid/>"#),
        (None, Some(true))
    );
}

#[test]
fn writes_letters_in_math_italic_and_spaces_operators() {
    // A relation takes a no-break space and a hair space on each side, a binary operator a
    // no-break space.
    let read = runs("<m:r><m:t>r=a*h-2</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{1D45F}\u{a0}\u{200A}=\u{200A}\u{E0A0}\u{1D44E}\u{a0}\u{2217}\u{E0A0}\u{210E}\u{a0}\u{2212}\u{E0A0}2"
    );
    assert_eq!(
        read[0].props.font_ascii,
        Some(FontRef::Name("Cambria Math".into()))
    );
}

#[test]
fn writes_greek_letters_in_the_style_of_their_run() {
    let styled = |sty: &str| {
        let props = if sty.is_empty() {
            String::new()
        } else {
            format!(r#"<m:rPr><m:sty m:val="{sty}"/></m:rPr>"#)
        };
        text(&runs(&format!("<m:r>{props}<m:t>ΑΩ∇αως∂ϵϖ</m:t></m:r>")))
    };
    let at = |start: u32| -> String {
        [0, 24, 25, 26, 50, 43, 51, 52, 57]
            .map(|place| char::from_u32(start + place).unwrap())
            .iter()
            .collect()
    };
    assert_eq!(styled(""), at(0x1D6E2));
    assert_eq!(styled("i"), at(0x1D6E2));
    assert_eq!(styled("b"), at(0x1D6A8));
    assert_eq!(styled("bi"), at(0x1D71C));
    assert_eq!(styled("p"), "ΑΩ∇αως∂ϵϖ");
}

#[test]
fn shows_an_apostrophe_of_a_math_run_as_a_prime() {
    // Each apostrophe is one prime, also in a row and in a script; the right single quotation
    // mark stays, and so does the apostrophe of normal text.
    let read = runs("<m:r><m:t>f''\u{2019}</m:t></m:r>");
    assert_eq!(text(&read), "\u{1D453}\u{2032}\u{2032}\u{2019}");
    let read = runs(
        "<m:sSup><m:e><m:r><m:t>f</m:t></m:r></m:e><m:sup><m:r><m:t>'</m:t></m:r></m:sup></m:sSup>",
    );
    assert!(text(&read).ends_with('\u{2032}'));
    let read = runs("<m:r><m:rPr><m:nor/></m:rPr><m:t>f'</m:t></m:r>");
    assert_eq!(text(&read), "f'");
}

#[test]
fn spaces_an_operator_at_a_run_start_after_an_operand() {
    // The second "+" starts its run, after the operand "b" of the run before: it stands
    // between two operands. A "-" at the start of the equation is unary.
    let read = runs("<m:r><m:t>-a+</m:t></m:r><m:r><m:t>b</m:t></m:r><m:r><m:t>+c</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{2212}\u{1D44E}\u{a0}+\u{E0A0}\u{1D44F}\u{a0}+\u{E0A0}\u{1D450}"
    );
    // After an opening delimiter, an operator is unary too.
    let read = runs("<m:d><m:e><m:r><m:t>-x</m:t></m:r></m:e></m:d>");
    assert_eq!(text(&read), "(\u{2212}\u{1D465})");
    // After a relation and its space, at the end of the run before, an operator is unary.
    let read = runs("<m:r><m:t>a=</m:t></m:r><m:r><m:t>-b</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{1D44E}\u{a0}\u{200A}=\u{200A}\u{E0A0}\u{2212}\u{1D44F}"
    );
}

#[test]
fn keeps_an_operator_unary_after_an_operator_or_an_opening_delimiter_of_its_run() {
    // A sign right after a relation in the same run, and a minus right after an opening
    // parenthesis of the run, get no space; the relation and the minus after "c" do.
    let read = runs("<m:r><m:t>x=\u{00B1}7</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{1D465}\u{a0}\u{200A}=\u{200A}\u{E0A0}\u{00B1}7"
    );
    let read = runs("<m:r><m:t>f(-x)-c</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{1D453}(\u{2212}\u{1D465})\u{a0}\u{2212}\u{E0A0}\u{1D450}"
    );
}

#[test]
fn spaces_an_operator_by_its_math_class() {
    // A binary operator and a relation outside ASCII get their spaces between two operands; a
    // tilde, which is no operator, gets none.
    let read = runs("<m:r><m:t>a\u{2297}b\u{2208}c~d</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{1D44E}\u{a0}\u{2297}\u{E0A0}\u{1D44F}\u{a0}\u{200A}\u{2208}\u{200A}\u{E0A0}\u{1D450}~\u{1D451}"
    );
    // A slash and an invisible operator get no operator's space, and a math ellipsis between
    // two operands a thin space on each side.
    let read = runs("<m:r><m:t>a/b\u{22EF}c\u{2062}d</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{1D44E}/\u{1D44F}\u{2009}\u{22EF}\u{2009}\u{1D450}\u{2062}\u{1D451}"
    );
}

#[test]
fn keeps_the_space_after_a_leading_operator_and_none_inside_a_pair() {
    // At the start, a binary operator and a relation keep their space after them, where the
    // line may break after a relation but not after a binary operator; a sign keeps none.
    let read = runs("<m:r><m:t>\u{2265}b</m:t></m:r>");
    assert_eq!(text(&read), "\u{2265}\u{200A}\u{E0A0}\u{1D44F}");
    let read = runs("<m:r><m:t>+b</m:t></m:r>");
    assert_eq!(text(&read), "+\u{1D44F}");
    // With nothing after it in its part, it keeps none; a later run of the part counts.
    let read = runs("<m:r><m:t>\u{2265}</m:t></m:r>");
    assert_eq!(text(&read), "\u{2265}");
    let read = runs("<m:r><m:t>\u{00D7}</m:t></m:r><m:r><m:t>b</m:t></m:r>");
    assert_eq!(text(&read), "\u{00D7}\u{a0}\u{1D44F}");
    // In a pair, the first keeps its space before and the second its space after; a sign before
    // a relation gets none.
    let read = runs("<m:r><m:t>a=\u{00D7}b</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{1D44E}\u{a0}\u{200A}=\u{00D7}\u{a0}\u{1D44F}"
    );
    let read = runs("<m:r><m:t>a+=b</m:t></m:r>");
    assert_eq!(text(&read), "\u{1D44E}+=\u{200A}\u{E0A0}\u{1D44F}");
    // A sign before a binary operator keeps its space before it.
    let read = runs("<m:r><m:t>a+\u{00D7}b</m:t></m:r>");
    assert_eq!(text(&read), "\u{1D44E}\u{a0}+\u{00D7}\u{a0}\u{1D44F}");
}

#[test]
fn breaks_after_a_leading_operator_but_the_multiplication_sign() {
    let read = runs("<m:r><m:t>\u{22C5}b</m:t></m:r>");
    assert_eq!(text(&read), "\u{22C5}\u{E0A0}\u{1D44F}");
    let read = runs("<m:r><m:t>\u{00F7}b</m:t></m:r>");
    assert_eq!(text(&read), "\u{00F7}\u{E0A0}\u{1D44F}");
    let read = runs("<m:r><m:t>\u{00D7}b</m:t></m:r>");
    assert_eq!(text(&read), "\u{00D7}\u{a0}\u{1D44F}");
}

#[test]
fn spaces_the_vertical_ellipses_as_relations_and_the_others_with_thin_spaces() {
    let read = runs("<m:r><m:t>a\u{22EE}b</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{1D44E}\u{a0}\u{200A}\u{22EE}\u{200A}\u{E0A0}\u{1D44F}"
    );
    // At the start the ellipsis keeps its thin space after it, after a comma only the comma's,
    // and next to a relation none.
    let read = runs("<m:r><m:t>\u{2026}b</m:t></m:r>");
    assert_eq!(text(&read), "\u{2026}\u{2009}\u{1D44F}");
    let read = runs("<m:r><m:t>a,\u{2026},b</m:t></m:r>");
    assert_eq!(
        text(&read),
        "\u{1D44E},\u{2009}\u{2026}\u{2009},\u{2009}\u{1D44F}"
    );
    let read = runs("<m:r><m:t>a=\u{22EF}=b</m:t></m:r>");
    let relation = "\u{a0}\u{200A}=\u{200A}\u{E0A0}";
    assert_eq!(
        text(&read),
        format!("\u{1D44E}{relation}\u{22EF}{relation}\u{1D44F}")
    );
}

#[test]
fn lets_what_stands_before_a_bar_decide_the_operator_after_it() {
    // The bar after "y" closes an operand, so the relation after it is binary, in its run and
    // at the start of the next run; the bar after the relation opens one, so the minus after it
    // is unary.
    let relation = "\u{a0}\u{200A}\u{2264}\u{200A}\u{E0A0}";
    let read = runs("<m:r><m:t>|y|\u{2264}1</m:t></m:r>");
    assert_eq!(text(&read), format!("|\u{1D466}|{relation}1"));
    let read = runs("<m:r><m:t>|y|</m:t></m:r><m:r><m:t>\u{2264}1</m:t></m:r>");
    assert_eq!(text(&read), format!("|\u{1D466}|{relation}1"));
    let read = runs("<m:r><m:t>a\u{2264}|-b|</m:t></m:r>");
    assert_eq!(
        text(&read),
        format!("\u{1D44E}{relation}|\u{2212}\u{1D44F}|")
    );
}

/// The text of each run of `runs` that holds text.
fn texts(runs: &[Run]) -> Vec<String> {
    runs.iter()
        .filter(|r| matches!(r.content.first(), Some(Content::Text(_))))
        .map(|r| text(std::slice::from_ref(r)))
        .collect()
}

#[test]
fn puts_no_space_around_the_operators_of_scripts_limits_and_fractions_in_a_line() {
    // x with the subscript i=1, plus the fraction a+b over c, plus a sum from k=0.
    let read = runs(
        r#"<m:sSub><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub><m:r><m:t>i=1</m:t></m:r></m:sub></m:sSub><m:r><m:t>+</m:t></m:r><m:f><m:num><m:r><m:t>a+b</m:t></m:r></m:num><m:den><m:r><m:t>c</m:t></m:r></m:den></m:f><m:r><m:t>+</m:t></m:r><m:nary><m:naryPr><m:chr m:val="&#8721;"/><m:supHide m:val="1"/></m:naryPr><m:sub><m:r><m:t>k=0</m:t></m:r></m:sub><m:sup/><m:e><m:r><m:t>k</m:t></m:r></m:e></m:nary>"#,
    );
    let shown = texts(&read);
    for script in ["\u{1D456}=1", "\u{1D44E}+\u{1D44F}", "\u{1D458}=0"] {
        assert!(shown.iter().any(|t| t == script), "{script} in {shown:?}");
    }
    // The operators between the structures stand at the outermost level, where a line may
    // break after them.
    assert_eq!(shown.iter().filter(|t| *t == "\u{a0}+\u{E0A0}").count(), 2);
}

#[test]
fn lets_a_line_break_only_after_an_operator_of_the_top_level_of_an_equation_in_a_line() {
    let sum = "\u{1D44E}\u{a0}+{after}\u{1D44F}";
    let top = text(&runs("<m:r><m:t>a+b</m:t></m:r>"));
    assert_eq!(top, sum.replace("{after}", "\u{E0A0}"));
    let delimited = text(&runs("<m:d><m:e><m:r><m:t>a+b</m:t></m:r></m:e></m:d>"));
    assert!(
        delimited.contains(&sum.replace("{after}", "\u{a0}")),
        "{delimited:?}"
    );
    let xml = format!(
        r#"<m:oMathPara xmlns:m="{M}" xmlns:w="{W}"><m:oMath><m:r><m:t>a+b</m:t></m:r></m:oMath></m:oMathPara>"#
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let mut display = Vec::new();
    read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        (MathScript::display(), false, None),
        &mut display,
    );
    assert_eq!(text(&display), sum.replace("{after}", "\u{a0}"));
}

#[test]
fn spaces_the_operators_of_a_display_and_its_fractions_only() {
    // In a display, a=b over c, with the superscript i-1 on the c.
    let xml = format!(
        r#"<m:oMathPara xmlns:m="{M}" xmlns:w="{W}"><m:oMath><m:f><m:num><m:r><m:t>a=b</m:t></m:r></m:num><m:den><m:sSup><m:e><m:r><m:t>c</m:t></m:r></m:e><m:sup><m:r><m:t>i-1</m:t></m:r></m:sup></m:sSup></m:den></m:f></m:oMath></m:oMathPara>"#
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let mut read = Vec::new();
    super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        (MathScript::display(), false, None),
        &mut read,
    );
    let shown = texts(&read);
    assert!(
        shown
            .iter()
            .any(|t| t == "\u{1D44E}\u{a0}\u{200A}=\u{a0}\u{200A}\u{1D44F}")
    );
    // A script of a display's fraction takes script style.
    assert!(shown.iter().any(|t| t == "\u{1D456}\u{2212}1"));
}

#[test]
fn puts_a_thin_space_after_a_punctuation_mark_outside_scripts() {
    let cases = [
        ("a,b", "\u{1D44E},\u{2009}\u{1D44F}"),
        ("a;1:b", "\u{1D44E};\u{2009}1:\u{2009}\u{1D44F}"),
        ("1,a", "1,\u{2009}\u{1D44E}"),
        (
            "a.b?1!b",
            "\u{1D44E}.\u{2009}\u{1D44F}?\u{2009}1!\u{2009}\u{1D44F}",
        ),
        // A comma or a period between two digits is a decimal mark.
        ("1,5+2.5", "1,5\u{a0}+\u{E0A0}2.5"),
        // The interrobang takes none.
        ("a\u{203D}b", "\u{1D44E}\u{203D}\u{1D44F}"),
        // Nothing at the end of a run; a single space after a comma is swallowed into its thin space.
        ("a,", "\u{1D44E},"),
        ("a, b", "\u{1D44E},\u{2009}\u{1D44F}"),
        ("a. b", "\u{1D44E}.\u{2009}\u{1D44F}"),
        ("1, 2", "1,\u{2009}2"),
        ("a; b", "\u{1D44E};\u{2009} \u{1D44F}"),
        ("a: b", "\u{1D44E}: \u{1D44F}"),
    ];
    for (typed, shown) in cases {
        assert_eq!(
            text(&runs(&format!("<m:r><m:t>{typed}</m:t></m:r>"))),
            shown
        );
    }
    // A superscript takes script style: no thin space, and a single space after `,` or `.` is
    // swallowed there too.
    let script = runs(
        "<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>a,b</m:t></m:r></m:sup></m:sSup>",
    );
    assert!(texts(&script).iter().any(|t| t == "\u{1D44E},\u{1D44F}"));
    let script_sp = runs(
        "<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t xml:space=\"preserve\">a, b</m:t></m:r></m:sup></m:sSup>",
    );
    assert!(texts(&script_sp).iter().any(|t| t == "\u{1D44E},\u{1D44F}"));
}

#[test]
fn puts_the_thin_space_after_a_mark_that_ends_a_run_before_an_operand() {
    let r = |t: &str| format!(r#"<m:r><m:t xml:space="preserve">{t}</m:t></m:r>"#);
    let root = "<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e><m:r><m:t>2</m:t></m:r></m:e></m:rad>";
    let cases = [
        // Before a radical and before a run of a letter, as before a letter of its own run.
        (format!("{}{root}", r("3,")), "3,\u{2009}"),
        (format!("{}{}", r("a;"), r("b")), "\u{1D44E};\u{2009}"),
        // After a period, a question mark and an ellipsis too.
        (format!("{}{}", r("a."), r("b")), "\u{1D44E}.\u{2009}"),
        (format!("{}{}", r("a?"), r("b")), "\u{1D44E}?\u{2009}"),
        (
            format!("{}{}", r("a\u{2026}"), r("b")),
            "\u{1D44E}\u{2009}\u{2026}\u{2009}",
        ),
        // A decimal mark across two runs takes none; a comma before a unary sign keeps its thin
        // space, and a leading single space after a comma is swallowed into the next run's thin space.
        (format!("{}{}", r("1,"), r("2")), "1,"),
        (format!("{}{}", r("1."), r("2")), "1."),
        (format!("{}{}", r("a,"), r(" b")), "\u{1D44E},"),
        (format!("{}{}", r("a,"), r("+b")), "\u{1D44E},\u{2009}"),
    ];
    for (xml, first) in cases {
        assert_eq!(texts(&runs(&xml)).first().map(String::as_str), Some(first));
    }
    assert_eq!(
        text(&runs(&format!("{}{}", r("a,"), r(" b")))),
        "\u{1D44E},\u{2009}\u{1D44F}"
    );
    assert_eq!(
        text(&runs(&format!("{}{}", r("a,"), r("+b")))),
        "\u{1D44E},\u{2009}+\u{1D44F}"
    );
}

#[test]
fn raises_horizontal_ellipsis_after_sign_or_relation() {
    // Sign (+, -, ±, ∓) and Relation (=, →) raise U+2026 to U+22EF; Binary (*, ×) does not.
    let raised = [
        "<m:r><m:t>a+\u{2026}+b</m:t></m:r>",
        "<m:r><m:t>a-\u{2026}-b</m:t></m:r>",
        "<m:r><m:t>a\u{2192}\u{2026}\u{2192}b</m:t></m:r>",
        "<m:r><m:t>a+</m:t></m:r><m:r><m:t>\u{2026}</m:t></m:r>",
    ];
    for xml in raised {
        assert!(text(&runs(xml)).contains('\u{22EF}'), "{xml}");
    }
    let baseline = [
        "<m:r><m:t>a*\u{2026}*b</m:t></m:r>",
        "<m:r><m:t>a\u{00D7}\u{2026}\u{00D7}b</m:t></m:r>",
        "<m:r><m:t>a,\u{2026},b</m:t></m:r>",
        "<m:r><m:t xml:space=\"preserve\">a+ </m:t></m:r><m:r><m:t>\u{2026}</m:t></m:r>",
    ];
    for xml in baseline {
        assert!(text(&runs(xml)).contains('\u{2026}'), "{xml}");
    }
}

#[test]
fn spaces_ellipsis_before_binary_operator_and_script_base_signs() {
    // Ellipsis before binary operator/sign takes a thin space (3/18 em), not 4/18 em.
    let bin = "\u{a0}+\u{E0A0}";
    assert_eq!(
        text(&runs("<m:r><m:t>a+\u{2026}+b</m:t></m:r>")),
        format!("\u{1D44E}{bin}\u{22EF}\u{2009}+\u{E0A0}\u{1D44F}")
    );
    // Ellipsis before a scripted base starting with `*` does not double-space.
    let scripted = runs(
        "<m:r><m:t>a*\u{2026}</m:t></m:r><m:sSub><m:e><m:r><m:t>*x</m:t></m:r></m:e><m:sub><m:r><m:t>1</m:t></m:r></m:sub></m:sSub>",
    );
    assert_eq!(
        text(&scripted),
        "\u{1D44E}\u{a0}\u{2217}\u{E0A0}\u{2026}\u{2009}\u{2217}\u{a0}\u{1D465}1"
    );
    // A leading sign on a scripted base is unary even after an operand.
    let unary_base = runs(
        "<m:r><m:t>a</m:t></m:r><m:sSub><m:e><m:r><m:t>+x</m:t></m:r></m:e><m:sub><m:r><m:t>1</m:t></m:r></m:sub></m:sSub>",
    );
    assert_eq!(text(&unary_base), "\u{1D44E}+\u{1D465}1");
}

#[test]
fn grown_delimiter_after_fraction_and_space_does_not_add_second_thin_space() {
    let frac = "<m:f><m:fPr/><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>";
    let inner = "<m:f><m:fPr/><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f>";
    let xml = format!(
        r#"{frac}<m:r><m:t xml:space="preserve"> </m:t></m:r><m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val="]"/></m:dPr><m:e>{inner}</m:e></m:d>"#
    );
    let thin_count = text(&runs(&xml))
        .chars()
        .filter(|&c| c == '\u{2009}')
        .count();
    assert_eq!(thin_count, 1);
}

#[test]
fn control_props_inherits_paragraph_default_size_from_leading_run() {
    // Leading run without explicit w:sz sets equation-level control size to None (paragraph default),
    // which must override a later fraction/radical/nary/bar/groupChr's own m:ctrlPr w:sz.
    let bar_size = |prefix: &str| {
        let xml = format!(
            r#"{prefix}<m:f><m:fPr><m:ctrlPr><w:rPr><w:sz w:val="28"/></w:rPr></m:ctrlPr></m:fPr><m:num><m:r><w:rPr><w:sz w:val="28"/></w:rPr><m:t>a</m:t></m:r></m:num><m:den><m:r><w:rPr><w:sz w:val="28"/></w:rPr><m:t>b</m:t></m:r></m:den></m:f>"#
        );
        runs(&xml)
            .into_iter()
            .find(|r| {
                r.content
                    .iter()
                    .any(|c| matches!(c, Content::Stack(StackMark::Start { .. })))
            })
            .expect("fraction start mark")
            .props
            .size
    };
    assert_eq!(
        bar_size(r#"<m:r><m:t xml:space="preserve"> </m:t></m:r>"#),
        None
    );
    assert_eq!(bar_size(""), Some(28));
}

/// An integral without limits over `x`.
const INTEGRAL: &str = "<m:nary><m:naryPr><m:subHide m:val=\"1\"/><m:supHide m:val=\"1\"/></m:naryPr><m:sub/><m:sup/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>";

/// The text of the equation `before` followed by [`INTEGRAL`].
fn before_integral(before: &str) -> String {
    text(&runs(&format!("{before}{INTEGRAL}")))
}

#[test]
fn puts_a_thin_space_before_an_n_ary_operator_after_an_operand() {
    // After a letter, a digit or the element of another operator, a thin space comes first.
    assert_eq!(
        before_integral("<m:r><m:t>a</m:t></m:r>"),
        "\u{1D44E}\u{2009}\u{222B}\u{2009}\u{1D465}"
    );
    assert_eq!(
        before_integral("<m:r><m:t>2</m:t></m:r>"),
        "2\u{2009}\u{222B}\u{2009}\u{1D465}"
    );
    assert_eq!(
        before_integral(INTEGRAL),
        "\u{222B}\u{2009}\u{1D465}\u{2009}\u{222B}\u{2009}\u{1D465}"
    );
    // At the start, after an operator and inside an opening delimiter, none does.
    assert_eq!(before_integral(""), "\u{222B}\u{2009}\u{1D465}");
    assert_eq!(
        before_integral("<m:r><m:t>a=</m:t></m:r>"),
        "\u{1D44E}\u{a0}\u{200A}=\u{200A}\u{E0A0}\u{222B}\u{2009}\u{1D465}"
    );
}

#[test]
fn puts_no_thin_space_before_an_n_ary_operator_in_a_delimiter_or_an_element() {
    let delimited = runs(&format!("<m:d><m:e>{INTEGRAL}</m:e></m:d>"));
    assert_eq!(text(&delimited), "(\u{222B}\u{2009}\u{1D465})");
    // An operator in the element of another follows that element's thin space only, while one
    // after an operand in a superscript keeps its leading thin space in script style.
    let nested = format!(
        "<m:nary><m:naryPr><m:subHide m:val=\"1\"/><m:supHide m:val=\"1\"/></m:naryPr><m:sub/><m:sup/><m:e>{INTEGRAL}</m:e></m:nary>"
    );
    assert_eq!(
        text(&runs(&nested)),
        "\u{222B}\u{2009}\u{222B}\u{2009}\u{1D465}"
    );
    let script = format!(
        "<m:sSup><m:e><m:r><m:t>y</m:t></m:r></m:e><m:sup><m:r><m:t>a</m:t></m:r>{INTEGRAL}</m:sup></m:sSup>"
    );
    assert_eq!(
        text(&runs(&script)),
        "\u{1D466}\u{1D44E}\u{2009}\u{222B}\u{2009}\u{1D465}"
    );
}

#[test]
fn sizes_an_inline_n_ary_operator_and_its_spaces_by_its_control_properties() {
    let nary = r#"<m:nary><m:naryPr><m:chr m:val="&#8721;"/><m:ctrlPr><w:rPr><w:sz w:val="24"/></w:rPr></m:ctrlPr></m:naryPr><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>"#;
    let read = runs(&format!(
        r#"<m:r><w:rPr><w:sz w:val="24"/></w:rPr><m:t>a</m:t></m:r>{nary}"#
    ));
    let sized: Vec<_> = read
        .iter()
        .filter_map(|r| match r.content.first() {
            Some(Content::Text(t)) if t == "\u{2211}" || t == "\u{2009}" => {
                Some((t.as_str(), r.props.size))
            }
            _ => None,
        })
        .collect();
    let twelve = Some(24);
    assert_eq!(
        sized,
        [
            ("\u{2009}", twelve),
            ("\u{2211}", twelve),
            ("\u{2009}", twelve)
        ]
    );
    // A leading default-size run overrides the n-ary's m:ctrlPr w:sz with None (paragraph default).
    let inherited = runs(&format!("<m:r><m:t>a</m:t></m:r>{nary}"));
    assert!(inherited.iter().all(|r| r.props.size.is_none()));
    // Without control properties they take the size of the paragraph, as before.
    let bare = runs(
        r#"<m:nary><m:naryPr><m:chr m:val="&#8721;"/></m:naryPr><m:sub/><m:sup/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>"#,
    );
    assert_eq!(bare[0].props.size, None);
}

#[test]
fn tells_the_style_of_each_part() {
    let display = MathScript::display();
    let text = MathScript::default();
    assert_eq!(display.style(), MathStyle::Display);
    assert_eq!(text.style(), MathStyle::Text);
    assert_eq!(
        display.inside(MathStep::Numerator, None).style(),
        MathStyle::Text
    );
    assert_eq!(
        text.inside(MathStep::Numerator, None).style(),
        MathStyle::Script
    );
    let limit = MathStep::LowerLimit(Limit {
        operator: '∑',
        beside: false,
    });
    assert_eq!(display.inside(limit, None).style(), MathStyle::Script);
    assert_eq!(
        display
            .inside(MathStep::Numerator, None)
            .inside(MathStep::Superscript, None)
            .inside(MathStep::Subscript, None)
            .style(),
        MathStyle::ScriptScript
    );
}

#[test]
fn keeps_plain_and_normal_text() {
    let plain = runs(r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin</m:t></m:r>"#);
    assert_eq!(text(&plain), "sin");
    let bold = runs(r#"<m:r><m:rPr><m:sty m:val="b"/></m:rPr><m:t>v1</m:t></m:r>"#);
    assert_eq!(text(&bold), "\u{1D42F}\u{1D7CF}");
    let normal = runs("<m:r><m:rPr><m:nor/></m:rPr><m:t>if</m:t></m:r>");
    assert_eq!(text(&normal), "if");
    assert_eq!(normal[0].props.font_ascii, None);
}

#[test]
fn writes_scripts_delimiters_and_operators() {
    let read = runs(
        r#"<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup><m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val="]"/></m:dPr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:d><m:nary><m:naryPr><m:chr m:val="&#8721;"/><m:supHide m:val="1"/></m:naryPr><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>k</m:t></m:r></m:e></m:nary>"#,
    );
    assert_eq!(
        text(&read),
        "\u{1D465}2[\u{1D44E}|\u{1D44F}]\u{2009}\u{2211}\u{1D456}\u{2009}\u{1D458}"
    );
    let superscript = MathScript::default().inside(MathStep::Superscript, None);
    assert_eq!(read[1].props.math_script, Some(superscript));
    assert_eq!(read[1].props.vertical, None);
    let sub = read
        .iter()
        .find(|r| text(std::slice::from_ref(r)) == "\u{1D456}")
        .unwrap();
    assert_eq!(
        sub.props.math_script,
        Some(MathScript::default().inside(MathStep::Subscript, None))
    );
    assert_eq!(read[0].props.math_script, None);
}

#[test]
fn gives_the_fences_inside_fractions_the_control_size_of_the_outermost_fraction() {
    // A fraction at 16 pt whose numerator is a fraction at 14 pt whose numerator is parentheses
    // at 18 pt around x at 12 pt; then a fraction at 16 pt over parentheses without a size.
    let ctrl = |size: u32| format!(r#"<m:ctrlPr><w:rPr><w:sz w:val="{size}"/></w:rPr></m:ctrlPr>"#);
    let x = r#"<m:r><w:rPr><w:sz w:val="24"/></w:rPr><m:t>x</m:t></m:r>"#;
    let fences = |props: &str| format!("<m:d><m:dPr>{props}</m:dPr><m:e>{x}</m:e></m:d>");
    let fraction = |size: u32, num: &str| {
        format!(
            "<m:f><m:fPr>{}</m:fPr><m:num>{num}</m:num><m:den>{x}</m:den></m:f>",
            ctrl(size)
        )
    };
    let nested = runs(&fraction(32, &fraction(28, &fences(&ctrl(36)))));
    let unsized_fences = runs(&fraction(32, &fences("")));
    let size_of = |read: &[Run], ch: char| {
        read.iter()
            .find(|run| run.props.math_script.and_then(MathScript::axis_character) == Some(ch))
            .map(|run| run.props.size)
    };
    for read in [&nested, &unsized_fences] {
        assert_eq!(size_of(read, '('), Some(Some(32)));
        assert_eq!(size_of(read, ')'), Some(Some(32)));
    }
}

#[test]
fn draws_the_characters_of_a_delimiter_at_the_size_of_the_outermost_structure() {
    // Brackets around a and b, whose control properties are 14 pt, in a superscript whose
    // structure's control properties are 12 pt; the runs of a and b are 10 pt.
    let read = runs(
        r#"<m:sSup><m:sSupPr><m:ctrlPr><w:rPr><w:sz w:val="24"/></w:rPr></m:ctrlPr></m:sSupPr><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val="]"/><m:ctrlPr><w:rPr><w:sz w:val="28"/></w:rPr></m:ctrlPr></m:dPr><m:e><m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>a</m:t></m:r></m:e><m:e><m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>b</m:t></m:r></m:e></m:d></m:sup></m:sSup>"#,
    );
    assert_eq!(text(&read), "\u{1D465}[\u{1D44E}|\u{1D44F}]");
    // The elements of a delimiter with more than one element take text style, also inside a
    // superscript; the delimiter's characters keep the superscript's style, and grow around
    // the larger elements, so they take no axis mark.
    let superscript = MathScript::default().inside(MathStep::Superscript, Some(24));
    let elements = superscript.in_text_style();
    let drawn: Vec<_> = read
        .iter()
        .filter(|run| run.content.iter().any(|c| matches!(c, Content::Text(_))))
        .map(|run| (run.props.size, run.props.math_script))
        .collect();
    assert_eq!(
        drawn[1..],
        [
            (Some(24), Some(superscript)),
            (Some(20), Some(elements)),
            (Some(24), Some(superscript)),
            (Some(20), Some(elements)),
            (Some(24), Some(superscript)),
        ]
    );
    // A delimiter that is the outermost structure takes its own control size.
    let own = runs(
        r#"<m:d><m:dPr><m:ctrlPr><w:rPr><w:sz w:val="28"/></w:rPr></m:ctrlPr></m:dPr><m:e><m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>a</m:t></m:r></m:e></m:d>"#,
    );
    let sizes: Vec<_> = own.iter().map(|run| run.props.size).collect();
    assert_eq!(sizes, [Some(28), Some(20), Some(28)]);
    // Without control properties a delimiter keeps the size of the paragraph, and an empty
    // character marks no run.
    let plain =
        runs(r#"<m:d><m:dPr><m:begChr m:val=""/></m:dPr><m:e><m:r><m:t>a</m:t></m:r></m:e></m:d>"#);
    let marks: Vec<_> = plain
        .iter()
        .map(|run| (run.props.size, run.props.math_script))
        .collect();
    assert_eq!(
        marks,
        [
            (None, None),
            (None, None),
            (
                None,
                Some(
                    MathScript::default()
                        .on_axis(')')
                        .with_delimiter(MathDelimiter::Close),
                ),
            ),
        ]
    );
}

#[test]
fn grows_the_delimiters_around_a_fraction_at_their_control_size() {
    // Parentheses around x over y, whose control properties are 14 pt: Word grows them into a
    // glyph variant at their control size, so they get no axis mark, and the marks of a grown
    // delimiter stand around them and before each character, for the layout to choose their
    // glyphs. With `m:grow` off, they take the axis mark too.
    let around = |grow: &str| {
        runs(&format!(
            r#"<m:d><m:dPr>{grow}<m:ctrlPr><w:rPr><w:sz w:val="28"/></w:rPr></m:ctrlPr></m:dPr><m:e><m:f><m:num><m:r><m:t>x</m:t></m:r></m:num><m:den><m:r><m:t>y</m:t></m:r></m:den></m:f></m:e></m:d>"#
        ))
    };
    let grown = around("");
    let marks: Vec<GrownMark> = grown
        .iter()
        .flat_map(|run| run.content.iter())
        .filter_map(|content| match content {
            Content::Grown(mark) => Some(*mark),
            _ => None,
        })
        .collect();
    assert_eq!(
        marks,
        [
            GrownMark::Start,
            GrownMark::Character('('),
            GrownMark::Character(')'),
            GrownMark::End,
        ]
    );
    let fences = [&grown[1], &grown[grown.len() - 2]];
    assert_eq!(
        fences.map(|r| (r.props.size, r.props.math_script)),
        [(Some(28), None); 2]
    );
    let ends = |read: &[Run]| {
        [read.first(), read.last()].map(|run| run.map(|r| (r.props.size, r.props.math_script)))
    };
    let fixed = MathScript::default();
    assert_eq!(
        ends(&around(r#"<m:grow m:val="0"/>"#)),
        [
            Some((
                Some(28),
                Some(fixed.on_axis('(').with_delimiter(MathDelimiter::Open)),
            )),
            Some((
                Some(28),
                Some(fixed.on_axis(')').with_delimiter(MathDelimiter::Close)),
            )),
        ]
    );
    // Parentheses around a superscript grow as well; around a run they keep the axis mark.
    let script = runs(
        r"<m:d><m:e><m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:e></m:d>",
    );
    assert!(matches!(
        script[0].content.first(),
        Some(Content::Grown(GrownMark::Start))
    ));
    let letter = runs(r"<m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d>");
    assert_eq!(
        letter[0].props.math_script,
        Some(fixed.on_axis('(').with_delimiter(MathDelimiter::Open))
    );
}

#[test]
fn grows_delimiters_around_delimiters_that_share_a_character() {
    // Parentheses around parentheses around x: the outer ones grow and mark the inner ones,
    // which keep their base glyphs, as nested. Brackets around them keep their base glyphs, and
    // brackets around a bracket and a parenthesis grow.
    let grown_marks = |math: &str| -> Vec<GrownMark> {
        runs(math)
            .iter()
            .flat_map(|run| run.content.iter())
            .filter_map(|content| match content {
                Content::Grown(mark) => Some(*mark),
                _ => None,
            })
            .collect()
    };
    let inner = "<m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d>";
    assert_eq!(
        grown_marks(&format!("<m:d><m:e>{inner}</m:e></m:d>")),
        [
            GrownMark::Start,
            GrownMark::Character('('),
            GrownMark::NestedStart,
            GrownMark::NestedEnd,
            GrownMark::Character(')'),
            GrownMark::End,
        ]
    );
    let brackets = format!(
        r#"<m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val="]"/></m:dPr><m:e>{inner}</m:e></m:d>"#
    );
    assert_eq!(grown_marks(&brackets), []);
    let mixed = r#"<m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val="]"/></m:dPr><m:e><m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val=")"/></m:dPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d></m:e></m:d>"#;
    assert!(grown_marks(mixed).contains(&GrownMark::NestedStart));
    // Parentheses between two letters inside parentheses stand at no edge of their content.
    let middle =
        format!("<m:d><m:e><m:r><m:t>a</m:t></m:r>{inner}<m:r><m:t>b</m:t></m:r></m:e></m:d>");
    assert_eq!(grown_marks(&middle), []);
    // A bracket and a parenthesis at the start share only the closing character, which stands
    // away from the outer parentheses' closing one.
    let away = r#"<m:d><m:e><m:d><m:dPr><m:begChr m:val="["/></m:dPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d><m:r><m:t>+1</m:t></m:r></m:e></m:d>"#;
    assert_eq!(grown_marks(away), []);
}

#[test]
fn gives_each_script_the_size_of_its_outermost_structures_control_properties() {
    // x with a superscript whose control properties are 14 pt, inside a pre-sub-superscript
    // whose control properties are 8 pt, and a subscript with no control properties. The
    // superscript inside shifts by the outermost structure's 8 pt.
    let control = |half_points| {
        format!(r#"<m:ctrlPr><w:rPr><w:sz w:val="{half_points}"/></w:rPr></m:ctrlPr>"#)
    };
    let read = runs(&format!(
        "<m:sPre><m:sPrePr>{}</m:sPrePr><m:sub><m:r><m:t>a</m:t></m:r></m:sub><m:sup><m:sSup><m:sSupPr>{}</m:sSupPr><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:sup><m:e><m:r><m:t>y</m:t></m:r></m:e></m:sPre><m:sSub><m:e><m:r><m:t>z</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub></m:sSub>",
        control(16),
        control(28)
    ));
    let steps = |n: usize| {
        read[n]
            .props
            .math_script
            .map(|s| s.steps_with_control_sizes().collect::<Vec<_>>())
    };
    assert_eq!(
        text(&read),
        "?\u{1D44E}?\u{1D465}2?\u{1D466}\u{1D467}\u{1D456}"
    );
    // The superscript of the pre-sub-superscript stands beside its subscript.
    let beside = MathStep::SuperscriptBesideSubscript;
    assert_eq!(steps(1), Some(vec![(MathStep::Subscript, Some(16))]));
    assert_eq!(steps(3), Some(vec![(beside, Some(16))]));
    assert_eq!(
        steps(4),
        Some(vec![(beside, Some(16)), (MathStep::Superscript, Some(16))])
    );
    // The bases stay where they are; a following top-level structure in the same equation
    // shares the first drawing child's control size (16).
    assert_eq!(steps(6), None);
    assert_eq!(steps(7), None);
    assert_eq!(steps(8), Some(vec![(MathStep::Subscript, Some(16))]));
}

#[test]
fn leaves_standalone_script_without_control_size_at_paragraph_size() {
    let alone = runs(
        r"<m:sSub><m:e><m:r><m:t>z</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub></m:sSub>",
    );
    assert_eq!(
        alone[1]
            .props
            .math_script
            .map(|s| s.steps_with_control_sizes().collect::<Vec<_>>()),
        Some(vec![(MathStep::Subscript, None)])
    );
}

#[test]
fn shifts_a_fraction_in_an_array_without_control_properties_by_the_paragraphs_size() {
    // x over y, with control properties at 12 pt, in an equation array without them.
    let read = runs(
        r#"<m:eqArr><m:e><m:f><m:fPr><m:ctrlPr><w:rPr><w:sz w:val="24"/></w:rPr></m:ctrlPr></m:fPr><m:num><m:r><m:t>x</m:t></m:r></m:num><m:den><m:r><m:t>y</m:t></m:r></m:den></m:f></m:e></m:eqArr>"#,
    );
    let numerator = read
        .iter()
        .find(|run| text(std::slice::from_ref(*run)) == "\u{1D465}")
        .and_then(|run| run.props.math_script)
        .unwrap();
    assert_eq!(
        numerator.steps_with_control_sizes().collect::<Vec<_>>(),
        [(MathStep::Numerator, None)]
    );
    let at_ten = numerator.at_paragraph_size(20);
    assert_eq!(
        at_ten.steps_with_control_sizes().collect::<Vec<_>>(),
        [(MathStep::Numerator, Some(20))]
    );
    // Runs of 12 pt keep their base glyphs, and runs of 10 pt take their script glyphs.
    assert!(!at_ten.shifted_at(24));
    assert!(at_ten.shifted_at(20));
}

#[test]
fn counts_the_scripts_that_a_run_is_in() {
    // x to the power of e with the subscript i: the i is a subscript inside a superscript.
    let read = runs(
        r"<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:sSub><m:e><m:r><m:t>e</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub></m:sSub></m:sup></m:sSup>",
    );
    let script = read[2].props.math_script.unwrap();
    assert_eq!(script.depth(), 2);
    assert_eq!(
        script.steps().collect::<Vec<_>>(),
        [MathStep::Superscript, MathStep::Subscript]
    );
    // Steps beyond the deepest that F-Office tells apart count as the last one.
    let deep = (0..crate::params::MATH_SCRIPT_DEPTH + 2)
        .fold(MathScript::default(), |script, _| {
            script.inside(MathStep::Denominator, None)
        });
    assert_eq!(deep.depth(), crate::params::MATH_SCRIPT_DEPTH);
    assert!(deep.steps().all(|step| step == MathStep::Denominator));
}

fn matrix_marks(read: &[Run]) -> Vec<MatrixMark> {
    read.iter()
        .flat_map(|r| r.content.iter())
        .filter_map(|c| match c {
            Content::Matrix(mark) => Some(*mark),
            _ => None,
        })
        .collect()
}

#[test]
fn marks_a_bar_around_its_base_on_the_side_that_it_names_and_below_by_default() {
    let x = "<m:e><m:r><m:t>x</m:t></m:r></m:e>";
    let read = runs(&format!(
        r#"<m:bar><m:barPr><m:pos m:val="top"/></m:barPr>{x}</m:bar><m:bar>{x}</m:bar>"#
    ));
    let marks: Vec<BarMark> = read
        .iter()
        .flat_map(|r| r.content.iter())
        .filter_map(|c| match c {
            Content::MathBar(mark) => Some(*mark),
            _ => None,
        })
        .collect();
    assert_eq!(
        marks,
        [
            BarMark::Start(BarSide::Top),
            BarMark::End,
            BarMark::Start(BarSide::Bottom),
            BarMark::End,
        ]
    );
    assert_eq!(text(&read).matches('\u{1D465}').count(), 2);
}

#[test]
fn leaves_the_scripts_that_end_a_bars_base_unfollowed_for_the_bars_end() {
    let sub =
        "<m:sSub><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub></m:sSub>";
    let followed = |math: &str| -> Vec<bool> {
        marked_runs(math)
            .iter()
            .flat_map(|r| r.content.iter())
            .filter_map(|c| match c {
                Content::Scripts(ScriptMark::Base { followed, .. }) => Some(*followed),
                _ => None,
            })
            .collect()
    };
    let plus = "<m:r><m:t>+y</m:t></m:r>";
    // The bar's end gives the italic correction of its base's last glyph, so the scripts that
    // end its base are not followed by the text after the bar.
    assert_eq!(
        followed(&format!("<m:bar><m:e>{sub}</m:e></m:bar>{plus}")),
        [false]
    );
    // Scripts inside the base that more of the base follows keep their reading.
    assert_eq!(
        followed(&format!("<m:bar><m:e>{sub}{plus}</m:e></m:bar>{plus}")),
        [true]
    );
}

#[test]
fn marks_the_cells_and_rows_of_a_matrix_with_its_settings() {
    let x = "<m:e><m:r><m:t>x</m:t></m:r></m:e>";
    // Two rows of three cells: the first column flush left, the next two flush right, the
    // last row on the baseline, rows exactly 360 twips apart and columns at least 720 wide.
    let settings = r#"<m:mPr><m:baseJc m:val="bot"/><m:rSpRule m:val="3"/><m:rSp m:val="360"/><m:cSp m:val="720"/><m:mcs><m:mc><m:mcPr><m:mcJc m:val="left"/></m:mcPr></m:mc><m:mc><m:mcPr><m:count m:val="2"/><m:mcJc m:val="right"/></m:mcPr></m:mc></m:mcs></m:mPr>"#;
    let read = runs(&format!(
        "<m:m>{settings}<m:mr>{x}{x}{x}</m:mr><m:mr>{x}{x}{x}</m:mr></m:m>"
    ));
    let (left, right) = (CellJustification::Left, CellJustification::Right);
    assert_eq!(
        matrix_marks(&read),
        [
            MatrixMark::Start(MatrixSettings {
                kind: GridKind::Matrix,
                base: MatrixBase::Bottom,
                rows: RowSpacing::Exactly(Length::from_twips(360).unwrap()),
                column_width: Length::from_twips(720).unwrap(),
                aligned: false,
            }),
            MatrixMark::Cell(left),
            MatrixMark::Cell(right),
            MatrixMark::Cell(right),
            MatrixMark::Row,
            MatrixMark::Cell(left),
            MatrixMark::Cell(right),
            MatrixMark::Cell(right),
            MatrixMark::End,
        ]
    );
    assert_eq!(text(&read).matches('\u{1D465}').count(), 6);
}

#[test]
fn reads_the_default_settings_and_the_row_spacing_rules_of_a_matrix() {
    let x = "<m:e><m:r><m:t>x</m:t></m:r></m:e>";
    let rows = |rule: &str| {
        let settings = format!(r#"<m:mPr><m:rSpRule m:val="{rule}"/><m:rSp m:val="3"/></m:mPr>"#);
        match matrix_marks(&runs(&format!("<m:m>{settings}<m:mr>{x}</m:mr></m:m>"))).first() {
            Some(MatrixMark::Start(settings)) => settings.rows,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(rows("0"), RowSpacing::Single);
    assert_eq!(rows("1"), RowSpacing::OneAndAHalf);
    assert_eq!(rows("2"), RowSpacing::Double);
    assert_eq!(rows("4"), RowSpacing::HalfLines(3));
    assert_eq!(rows("9"), RowSpacing::Single);
    let plain = matrix_marks(&runs(&format!("<m:m><m:mr>{x}</m:mr></m:m>")));
    assert_eq!(
        plain.first(),
        Some(&MatrixMark::Start(MatrixSettings {
            kind: GridKind::Matrix,
            base: MatrixBase::Center,
            rows: RowSpacing::Single,
            column_width: Length::ZERO,
            aligned: false,
        }))
    );
}

fn radical_marks(read: &[Run]) -> Vec<RadicalMark> {
    read.iter()
        .flat_map(|r| r.content.iter())
        .filter_map(|c| match c {
            Content::Radical(mark) => Some(*mark),
            _ => None,
        })
        .collect()
}

#[test]
fn marks_a_radical_around_its_degree_sign_and_element() {
    // The cube root of x squared, with control properties of 14 pt.
    let x2 = "<m:e><m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:e>";
    let settings = r#"<m:radPr><m:ctrlPr><w:rPr><w:sz w:val="28"/></w:rPr></m:ctrlPr></m:radPr>"#;
    let read = runs(&format!(
        "<m:rad>{settings}<m:deg><m:r><m:t>3</m:t></m:r></m:deg>{x2}</m:rad>"
    ));
    assert_eq!(
        radical_marks(&read),
        [
            RadicalMark::Start {
                degree: true,
                display: false
            },
            RadicalMark::Sign,
            RadicalMark::Element,
            RadicalMark::End,
        ]
    );
    // The degree is in script-script style.
    let degree = read
        .iter()
        .find(|r| text(std::slice::from_ref(r)) == "3")
        .unwrap();
    let style = degree.props.math_script.unwrap();
    assert_eq!(style.steps().collect::<Vec<_>>(), [MathStep::Degree]);
    assert_eq!(style.style(), MathStyle::ScriptScript);
    // The sign follows its mark in one run, at the size of the control properties.
    let sign = read
        .iter()
        .find(|r| r.content.first() == Some(&Content::Radical(RadicalMark::Sign)))
        .unwrap();
    assert_eq!(sign.content.get(1), Some(&Content::Text("\u{221A}".into())));
    assert_eq!(sign.props.size, Some(28));
    // The element is cramped: so is its superscript.
    let two = read
        .iter()
        .rfind(|r| text(std::slice::from_ref(r)) == "2")
        .unwrap();
    assert!(two.props.math_script.unwrap().is_cramped());
    assert!(!style.is_cramped());
}

#[test]
fn marks_a_radical_of_a_display_in_display_style_only_at_the_outermost_level() {
    let root = "<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad>";
    let start = |read: &[Run]| radical_marks(read).first().copied();
    // In a display the radical is in display style; in a line of text it is not.
    assert_eq!(
        start(&display_runs(root)),
        Some(RadicalMark::Start {
            degree: false,
            display: true
        })
    );
    assert_eq!(
        start(&runs(root)),
        Some(RadicalMark::Start {
            degree: false,
            display: false
        })
    );
    // A display fraction's numerator is in text style.
    let fraction =
        format!("<m:f><m:num>{root}</m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f>");
    assert_eq!(
        start(&display_runs(&fraction)),
        Some(RadicalMark::Start {
            degree: false,
            display: false
        })
    );
}

#[test]
fn hides_degree_only_when_deg_hide_is_set_and_reserves_placeholder_when_empty() {
    let x = "<m:e><m:r><m:t>x</m:t></m:r></m:e>";
    let three = "<m:deg><m:r><m:t>3</m:t></m:r></m:deg>";
    let hidden = format!(r#"<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr>{three}{x}</m:rad>"#);
    let read = runs(&hidden);
    assert_eq!(
        radical_marks(&read).first(),
        Some(&RadicalMark::Start {
            degree: false,
            display: false
        }),
        "{hidden}"
    );
    assert!(!text(&read).contains('3'), "{hidden}");
    assert!(!text(&read).contains('\u{2B1A}'), "{hidden}");

    for math in [
        format!("<m:rad><m:deg/>{x}</m:rad>"),
        format!("<m:rad><m:deg><m:ctrlPr/></m:deg>{x}</m:rad>"),
        format!("<m:rad><m:deg><m:r><m:t/></m:r></m:deg>{x}</m:rad>"),
        format!("<m:rad>{x}</m:rad>"),
    ] {
        let read = runs(&math);
        assert_eq!(
            radical_marks(&read).first(),
            Some(&RadicalMark::Start {
                degree: true,
                display: false
            }),
            "{math}"
        );
        let placeholder = read
            .iter()
            .find(|r| text(std::slice::from_ref(r)) == "\u{2B1A}")
            .unwrap_or_else(|| panic!("expected phantom placeholder for {math}"));
        assert_eq!(placeholder.props.phantom, Some(true), "{math}");
    }

    let empty_elem =
        runs(r#"<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e/></m:rad>"#);
    let elem_placeholder = empty_elem
        .iter()
        .find(|r| text(std::slice::from_ref(r)) == "\u{2B1A}")
        .expect("expected phantom placeholder for empty m:e");
    assert_eq!(elem_placeholder.props.phantom, Some(true));
}

#[test]
fn marks_a_stacked_fraction_around_its_parts() {
    // 1 over x + 2 in a display, then a linear fraction a/b.
    let xml = format!(
        r#"<m:oMathPara xmlns:m="{M}" xmlns:w="{W}"><m:oMath><m:f><m:fPr><m:ctrlPr><w:rPr><w:sz w:val="22"/></w:rPr></m:ctrlPr></m:fPr><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>x+2</m:t></m:r></m:den></m:f><m:f><m:fPr><m:type m:val="lin"/></m:fPr><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath></m:oMathPara>"#
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let mut read = Vec::new();
    super::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        (MathScript::display(), false, None),
        &mut read,
    );
    let marks: Vec<_> = read
        .iter()
        .filter_map(|r| match r.content.first() {
            Some(Content::Stack(mark)) => Some((*mark, r.props.size)),
            _ => None,
        })
        .collect();
    // The fraction of a display keeps the display's gap minimum.
    let start = StackMark::Start {
        bar: Some(GapMinimum::Display),
        centered: true,
    };
    assert_eq!(
        marks,
        [
            (start, Some(22)),
            (StackMark::Middle, Some(22)),
            (StackMark::End, Some(22)),
        ]
    );
    // The parts keep the size of the fraction's control properties for their shifts.
    let display = MathScript::display();
    assert_eq!(
        read[1].props.math_script,
        Some(display.inside(MathStep::Numerator, Some(22)))
    );
    assert_eq!(
        read[3].props.math_script,
        Some(display.inside(MathStep::Denominator, Some(22)))
    );
    // The denominator starts an equation of its own, and the linear fraction draws the fraction
    // slash (`U+2044`) between its parts.
    assert_eq!(text(&read[3..4]), "\u{1D465}\u{a0}+\u{a0}2");
    assert_eq!(text(&read[5..]), "\u{2009}?\u{1D44E}?\u{2044}?\u{1D44F}?");
}

#[test]
fn marks_the_base_and_each_script_of_a_structure_of_scripts() {
    // x with the subscript i, then x with the subscript i and the superscript 2: only the
    // second stacks its scripts, and only the first has more of the equation after it.
    let read = marked_runs(
        "<m:sSub><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub></m:sSub><m:sSubSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSubSup>",
    );
    let marks: Vec<_> = read
        .iter()
        .filter_map(|r| match r.content.first() {
            Some(Content::Scripts(mark)) => Some(*mark),
            _ => None,
        })
        .collect();
    let (start, end, after) = (ScriptMark::Start, ScriptMark::End, ScriptMark::After);
    assert_eq!(
        marks,
        [
            ScriptMark::Base {
                stacked: false,
                followed: true,
                boxed: false,
            },
            start(ScriptSide::Sub),
            end,
            after,
            ScriptMark::Base {
                stacked: true,
                followed: false,
                boxed: false,
            },
            start(ScriptSide::Sub),
            end,
            start(ScriptSide::Sup),
            end,
            after,
        ]
    );
}

#[test]
fn marks_a_base_that_holds_a_radical_or_ends_in_delimiters_or_normal_text_as_a_box() {
    // x squared, (x) squared, then the square root of x squared: the letter is no box, the
    // delimiters are one when they grow, and the root is one. A base that ends in a run of normal
    // text is one when the text's font has no `MATH` table, and normal text before a math run
    // makes no box.
    let squared = |base: &str| {
        format!("<m:sSup><m:e>{base}</m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>")
    };
    let read = marked_runs(&format!(
        "{}{}{}{}{}{}{}",
        squared("<m:r><m:t>x</m:t></m:r>"),
        squared("<m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d>"),
        squared(
            "<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad>"
        ),
        squared(
            "<m:bar><m:barPr><m:pos m:val=\"top\"/></m:barPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:bar>"
        ),
        squared("<m:r><m:t>x</m:t></m:r><m:r><m:rPr><m:nor/></m:rPr><m:t>C</m:t></m:r>"),
        squared("<m:r><m:rPr><m:nor/></m:rPr><m:t>C</m:t></m:r><m:r><m:t>x</m:t></m:r>"),
        squared("<m:bar><m:e><m:r><m:t>x</m:t></m:r></m:e></m:bar>"),
    ));
    let marks: Vec<_> = read
        .iter()
        .filter_map(|r| match r.content.first() {
            Some(Content::Scripts(mark @ (ScriptMark::BoxStart(_) | ScriptMark::Base { .. }))) => {
                Some(*mark)
            }
            _ => None,
        })
        .collect();
    let base = |boxed: bool, followed: bool| ScriptMark::Base {
        stacked: false,
        followed,
        boxed,
    };
    let start = ScriptMark::BoxStart;
    assert_eq!(
        marks,
        [
            base(false, true),
            start(BaseBox::Delimited),
            base(true, true),
            start(BaseBox::Structure),
            base(true, true),
            // An overbar is a box, and an underbar, the default, is none.
            start(BaseBox::Structure),
            base(true, true),
            start(BaseBox::NormalText),
            base(true, true),
            base(false, true),
            base(false, false),
        ]
    );
}

#[test]
fn stacks_the_scripts_of_a_sub_superscript() {
    // x with the subscript i and the superscript 2, then + y.
    let read = runs(
        "<m:sSubSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSubSup><m:r><m:t>+y</m:t></m:r>",
    );
    let marks: Vec<_> = read
        .iter()
        .map(|r| match r.content.first() {
            Some(Content::Stack(mark)) => Some(*mark),
            _ => None,
        })
        .collect();
    let start = StackMark::Start {
        bar: None,
        centered: false,
    };
    assert_eq!(
        marks,
        [
            None,
            Some(start),
            None,
            Some(StackMark::Middle),
            None,
            Some(StackMark::End),
            None
        ]
    );
    assert_eq!(
        read[2].props.math_script,
        Some(MathScript::default().inside(MathStep::Subscript, None))
    );
    assert_eq!(
        read[4].props.math_script,
        Some(MathScript::default().inside(MathStep::SuperscriptBesideSubscript, None))
    );
    // The structure is an operand, so the + after it is a binary operator with its spaces.
    assert_eq!(text(&read[6..]), "\u{a0}+\u{E0A0}\u{1D466}");
}

#[test]
fn stacks_the_limits_of_an_n_ary_operator() {
    let marks = |nary: &str| -> Vec<_> {
        runs(nary)
            .iter()
            .map(|r| match r.content.first() {
                Some(Content::Stack(mark)) => Some(*mark),
                _ => None,
            })
            .collect()
    };
    let start = StackMark::Start {
        bar: None,
        centered: false,
    };
    // The sum of k from i to n: the operator, the stacked limits, a thin space and the element.
    let sum = r#"<m:nary><m:naryPr><m:chr m:val="&#8721;"/>{hide}</m:naryPr><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e>{element}</m:e></m:nary>"#
        .replace("{element}", "<m:r><m:t>k</m:t></m:r>");
    assert_eq!(
        marks(&sum.replace("{hide}", "")),
        [
            None,
            Some(start),
            None,
            Some(StackMark::Middle),
            None,
            Some(StackMark::End),
            None,
            None
        ]
    );
    let read = runs(&sum.replace("{hide}", ""));
    assert_eq!(text(&read[6..]), "\u{2009}\u{1D458}");
    // With one limit hidden, the other stays a script after the operator.
    let hidden = runs(&sum.replace("{hide}", r#"<m:supHide m:val="on"/>"#));
    assert_eq!(text(&hidden), "\u{2211}\u{1D456}\u{2009}\u{1D458}");
    assert_eq!(
        marks(&sum.replace("{hide}", r#"<m:supHide m:val="off"/>"#)).len(),
        8
    );
    let empty = "<m:nary><m:sub/><m:sup/><m:e/></m:nary>";
    assert_eq!(
        text(&runs(empty)),
        "\u{222B}?\u{2B1A}?\u{2B1A}?\u{2009}\u{2B1A}"
    );
}

#[test]
fn omits_nary_thin_space_before_delimiters_and_fractions() {
    let bare = |e: &str| {
        format!(
            "<m:nary><m:naryPr><m:subHide/><m:supHide/></m:naryPr><m:sub/><m:sup/><m:e>{e}</m:e></m:nary>"
        )
    };
    let frac =
        "<m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>";
    assert_eq!(
        text(&runs(&bare(
            "<m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d>"
        ))),
        "\u{222B}(\u{1D465})"
    );
    assert_eq!(
        text(&runs(&bare("<m:r><m:t>(x)</m:t></m:r>"))),
        "\u{222B}(\u{1D465})"
    );
    assert_eq!(
        text(&runs(&bare(&format!("<m:d><m:e>{frac}</m:e></m:d>")))),
        "\u{222B}\u{2009}(?\u{1D44E}?\u{1D44F}?)"
    );
    let text_frac = bare(frac);
    assert_eq!(
        text(&runs(&text_frac)),
        "\u{222B}\u{2009}?\u{1D44E}?\u{1D44F}?"
    );
    let in_num = |inner: &str| {
        format!("<m:f><m:num>{inner}</m:num><m:den><m:r><m:t>y</m:t></m:r></m:den></m:f>")
    };
    assert_eq!(
        text(&runs(&in_num(&text_frac))),
        "?\u{222B}?\u{1D44E}?\u{1D44F}??\u{1D466}?"
    );
    assert_eq!(
        text(&runs(&in_num(&bare("<m:r><m:t>x</m:t></m:r>")))),
        "?\u{222B}\u{2009}\u{1D465}?\u{1D466}?"
    );
}

#[test]
fn marks_growing_nary_operators_only_when_grow_is_on() {
    let nary_marks = |read: &[Run]| -> Vec<NaryMark> {
        read.iter()
            .flat_map(|r| r.content.iter())
            .filter_map(|c| match c {
                Content::MathNary(m) => Some(*m),
                _ => None,
            })
            .collect()
    };
    let absent = nary("&#8721;", "");
    assert_eq!(nary_marks(&runs(&absent)), []);
    let off = nary("&#8721;", r#"<m:grow m:val="0"/>"#);
    assert_eq!(nary_marks(&runs(&off)), []);
    let on = nary("&#8721;", r#"<m:grow m:val="1"/>"#);
    assert_eq!(
        nary_marks(&runs(&on)),
        [
            NaryMark::Start {
                display: false,
                over_and_under: false,
            },
            NaryMark::Operator,
            NaryMark::LimitStart { upper: false },
            NaryMark::LimitEnd,
            NaryMark::LimitStart { upper: true },
            NaryMark::LimitEnd,
            NaryMark::Element,
            NaryMark::End,
        ]
    );
    assert_eq!(
        nary_marks(&display_runs(&on)),
        [
            NaryMark::Start {
                display: true,
                over_and_under: true,
            },
            NaryMark::LimitStart { upper: true },
            NaryMark::LimitEnd,
            NaryMark::Operator,
            NaryMark::LimitStart { upper: false },
            NaryMark::LimitEnd,
            NaryMark::Element,
            NaryMark::End,
        ]
    );
}

/// The runs of `math` at the outermost level of a display.
fn display_runs(math: &str) -> Vec<Run> {
    let xml = format!(r#"<m:oMath xmlns:m="{M}" xmlns:w="{W}">{math}</m:oMath>"#);
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let mut runs = Vec::new();
    read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        (MathScript::display(), false, None),
        &mut runs,
    );
    runs
}

/// The stack mark of each run, and nothing for the other runs.
fn stack_marks(runs: &[Run]) -> Vec<Option<StackMark>> {
    runs.iter()
        .map(|r| match r.content.first() {
            Some(Content::Stack(mark)) => Some(*mark),
            _ => None,
        })
        .collect()
}

/// The n-ary operator `chr` from i to n of k, with `settings` beside its 12 pt control
/// properties.
fn nary(chr: &str, settings: &str) -> String {
    format!(
        r#"<m:nary><m:naryPr><m:chr m:val="{chr}"/>{settings}<m:ctrlPr><w:rPr><w:sz w:val="24"/></w:rPr></m:ctrlPr></m:naryPr><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>k</m:t></m:r></m:e></m:nary>"#
    )
}

/// Whether no run is an operator drawn large or lies in a limit over or under one.
fn stacks_nothing(runs: &[Run]) -> bool {
    runs.iter().all(|r| {
        !r.props
            .math_script
            .is_some_and(|s| s.is_large() || s.in_limit())
    })
}

#[test]
fn stacks_the_limits_of_a_display_sum_over_and_under_it() {
    let centered = StackMark::Start {
        bar: None,
        centered: true,
    };
    let stacked = [
        Some(centered),
        Some(centered),
        None,
        Some(StackMark::Middle),
        None,
        Some(StackMark::End),
        Some(StackMark::Middle),
        None,
        Some(StackMark::End),
        None,
        None,
    ];
    let display = MathScript::display();
    // A sum with `undOvr`, and one without `m:limLoc`: the upper limit over the operator, both
    // over the lower limit, the operator large at the size of its control properties.
    for location in [r#"<m:limLoc m:val="undOvr"/>"#, ""] {
        let read = display_runs(&nary("&#8721;", location));
        assert_eq!(stack_marks(&read), stacked);
        assert_eq!(
            text(&read),
            "??\u{1D45B}?\u{2211}??\u{1D456}?\u{2009}\u{1D458}"
        );
        let scripts: Vec<_> = read.iter().map(|r| r.props.math_script).collect();
        let limit = Limit {
            operator: '\u{2211}',
            beside: false,
        };
        let upper = display.inside(MathStep::UpperLimit(limit), Some(24));
        let lower = display.inside(MathStep::LowerLimit(limit), Some(24));
        assert_eq!(
            [scripts[2], scripts[4], scripts[7]],
            [Some(upper), Some(display.large()), Some(lower)]
        );
        assert_eq!(read[4].props.size, Some(24));
    }
}

#[test]
fn puts_the_limits_of_a_display_integral_beside_its_larger_glyph() {
    // An integral without `m:limLoc`, and a sum with `subSup`: the operator large, then its
    // lower and upper limits stacked beside it.
    let display = MathScript::display();
    for (chr, operator, location) in [
        ("&#8747;", '\u{222B}', ""),
        ("&#8721;", '\u{2211}', r#"<m:limLoc m:val="subSup"/>"#),
    ] {
        let read = display_runs(&nary(chr, location));
        let beside = [
            None,
            Some(StackMark::StartBeside(operator)),
            None,
            Some(StackMark::Middle),
            None,
            Some(StackMark::End),
            None,
            None,
        ];
        assert_eq!(stack_marks(&read), beside);
        let limit = Limit {
            operator,
            beside: true,
        };
        let scripts: Vec<_> = read.iter().map(|r| r.props.math_script).collect();
        let lower = display.inside(MathStep::LowerLimit(limit), Some(24));
        let upper = display.inside(MathStep::UpperLimit(limit), Some(24));
        assert_eq!(
            [scripts[0], scripts[2], scripts[4]],
            [Some(display.large()), Some(lower), Some(upper)]
        );
        assert_eq!(read[0].props.size, Some(24));
    }
}

#[test]
fn keeps_the_limits_of_an_inner_operator_beside_its_glyph() {
    // Inside a fraction, a sum is not the display's own, and keeps its limits beside it.
    let fraction = format!(
        "<m:f><m:num>{}</m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f>",
        nary("&#8721;", "")
    );
    assert!(stacks_nothing(&display_runs(&fraction)));
}

#[test]
fn draws_a_display_sum_without_limits_large() {
    let bare = nary("&#8721;", r#"<m:subHide m:val="1"/><m:supHide m:val="1"/>"#);
    let read = display_runs(&bare);
    assert_eq!(text(&read), "\u{2211}\u{2009}\u{1D458}");
    assert_eq!(
        read[0].props.math_script,
        Some(MathScript::display().large())
    );
    assert_eq!(read[0].props.size, Some(24));
}

#[test]
fn stacks_the_rows_of_an_equation_array_as_a_matrix_of_one_centered_column() {
    let read = runs(
        r#"<m:eqArr><m:eqArrPr><m:baseJc m:val="top"/><m:rSpRule m:val="2"/></m:eqArrPr><m:e><m:r><m:t>x</m:t></m:r></m:e><m:e><m:r><m:t>y</m:t></m:r></m:e></m:eqArr>"#,
    );
    let center = CellJustification::Center;
    assert_eq!(
        matrix_marks(&read),
        [
            MatrixMark::Start(MatrixSettings {
                kind: GridKind::EquationArray,
                base: MatrixBase::Top,
                rows: RowSpacing::Double,
                column_width: Length::ZERO,
                aligned: false,
            }),
            MatrixMark::Cell(center),
            MatrixMark::Row,
            MatrixMark::Cell(center),
            MatrixMark::End,
        ]
    );
    assert_eq!(text(&read), "??\u{1D465}??\u{1D466}?");
}

#[test]
fn places_a_display_by_its_justification_whatever_the_paragraph_alignment() {
    let alignment = |props: &str| {
        let xml = format!(
            r#"<w:p xmlns:m="{M}" xmlns:w="{W}"><w:pPr><w:jc w:val="right"/></w:pPr><m:oMathPara>{props}<m:oMath/></m:oMathPara></w:p>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        display_alignment(&mut PartReader::new(&doc), doc.root().unwrap()).0
    };
    let jc = |val: &str| format!(r#"<m:oMathParaPr><m:jc m:val="{val}"/></m:oMathParaPr>"#);
    assert_eq!(alignment(&jc("left")), Alignment::Start);
    assert_eq!(alignment(&jc("right")), Alignment::End);
    for centered in [
        jc("center"),
        jc("centerGroup"),
        "<m:oMathParaPr/>".into(),
        String::new(),
    ] {
        assert_eq!(alignment(&centered), Alignment::Center);
    }
}

#[test]
fn finds_a_paragraph_of_equations_alone() {
    let display = |content: &str| {
        let xml = format!(r#"<w:p xmlns:m="{M}" xmlns:w="{W}">{content}</w:p>"#);
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        holds_only_equations(&doc, doc.root().unwrap())
    };
    let math = "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>";
    let para = format!("<m:oMathPara>{math}</m:oMathPara>");
    let run = |inner: &str| format!("<w:r><w:rPr><w:sz w:val=\"24\"/></w:rPr>{inner}</w:r>");
    let bookmark = r#"<w:bookmarkStart w:id="0" w:name="b"/>"#;
    let empty_sdt = "<w:sdt><w:sdtPr/><w:sdtContent/></w:sdt>";
    let alone = [
        format!("<w:pPr><w:jc w:val=\"right\"/></w:pPr>{math}"),
        format!("{math}{math}"),
        format!("{math}{}", run("")),
        format!("{bookmark}{math}<w:bookmarkEnd w:id=\"0\"/>"),
        para.clone(),
        format!("{para}{}", run("")),
        format!("<w:proofErr w:type=\"spellStart\"/>{para}<w:proofErr w:type=\"spellEnd\"/>"),
        format!("<w:commentRangeStart w:id=\"0\"/>{para}<w:commentRangeEnd w:id=\"0\"/>"),
        format!("{}{para}", run("<w:lastRenderedPageBreak/>")),
        format!("{para}{}", run("<w:br/>")),
    ];
    assert!(alone.iter().all(|content| display(content)));
    let inline = [
        format!("{}{math}", run("<w:t xml:space=\"preserve\"> </w:t>")),
        format!("{}{math}", run("<w:tab/>")),
        format!("{math}{}", run("<w:t>a</w:t>")),
        format!("{math}{empty_sdt}"),
        format!("{para}{empty_sdt}"),
        format!("{para}{}", run("<w:t>a</w:t>")),
        format!("{para}<w:del w:id=\"1\"><w:r><w:delText>x</w:delText></w:r></w:del>"),
        format!("{para}<w:ins w:id=\"2\"><w:r><w:t>x</w:t></w:r></w:ins>"),
        format!("<w:hyperlink>{math}</w:hyperlink>"),
        run(""),
    ];
    assert!(!inline.iter().any(|content| display(content)));
}

#[test]
fn reads_each_omml_enumeration_through_a_table_of_its_schema_names() {
    assert_names(DISPLAY_JUSTIFICATION, "left right center centerGroup");
    assert_names(LIMIT_LOCATION, "undOvr subSup");
    assert_names(FRACTION_KIND, "bar skw lin noBar");
    assert_names(LETTER_STYLE, "p b i bi");
    assert_names(BAR_SIDE, "top bot");
}

/// A warning of a value: the element, the attribute `m:val`, and the reading or the value.
type Warned<T> = (String, Option<String>, T, u32);

/// The runs of `math` in `script`, with the warnings of its values that do not read and of
/// those that F-Office draws as another value.
fn runs_and_warnings(
    math: &str,
    script: MathScript,
) -> (Vec<Run>, Vec<Warned<ReadAs>>, Vec<Warned<&'static str>>) {
    let xml = format!(r#"<m:oMath xmlns:m="{M}" xmlns:w="{W}">{math}</m:oMath>"#);
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let mut reader = PartReader::new(&doc);
    let mut runs = Vec::new();
    read(
        &mut reader,
        doc.root().unwrap(),
        (script, false, None),
        &mut runs,
    );
    (runs, reader.invalid_values(), reader.unsupported_values())
}

fn warned<T>(element: &str, value: T) -> Warned<T> {
    (element.to_owned(), Some("val".to_owned()), value, 1)
}

#[test]
fn warns_of_a_centered_group_and_of_a_justification_outside_the_type_both_centered() {
    let display = |jc: &str| {
        let xml = format!(
            r#"<w:p xmlns:m="{M}" xmlns:w="{W}"><m:oMathPara><m:oMathParaPr><m:jc m:val="{jc}"/></m:oMathParaPr><m:oMath/></m:oMathPara></w:p>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut reader = PartReader::new(&doc);
        let (alignment, _) = display_alignment(&mut reader, doc.root().unwrap());
        (
            alignment,
            reader.invalid_values(),
            reader.unsupported_values(),
        )
    };
    let (alignment, invalid, unsupported) = display("centerGroup");
    assert_eq!(alignment, Alignment::Center);
    assert_eq!(
        (invalid, unsupported),
        (vec![], vec![warned("jc", "centerGroup")])
    );
    let (alignment, invalid, unsupported) = display("middle");
    assert_eq!(alignment, Alignment::Center);
    assert_eq!(
        (invalid, unsupported),
        (vec![warned("jc", ReadAs::Missing)], vec![])
    );
}

#[test]
fn reads_a_limit_place_outside_the_type_as_sub_sup_with_a_warning_that_names_it() {
    // The limits of a display's sum: text reads as subSup, beside the operator.
    let limits = |location: &str| {
        let settings = format!(r#"<m:limLoc m:val="{location}"/>"#);
        runs_and_warnings(&nary("&#8721;", &settings), MathScript::display())
    };
    let ((beside, ..), (read, invalid, _)) = (limits("subSup"), limits("under"));
    assert_eq!(stack_marks(&read), stack_marks(&beside));
    assert_eq!(text(&read), text(&beside));
    assert_eq!(invalid, [warned("limLoc", ReadAs::Value("subSup"))]);
}

#[test]
fn reads_a_fraction_kind_outside_the_type_as_lin_with_a_warning_that_names_it() {
    // Text outside `ST_FType` is read as `lin`, which is supported with no warning of its own.
    let fraction = |kind: &str| {
        let math = format!(
            r#"<m:f><m:fPr><m:type m:val="{kind}"/></m:fPr><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>"#
        );
        runs_and_warnings(&math, MathScript::default())
    };
    let ((linear, _, unsupported), (read, invalid, _)) = (fraction("lin"), fraction("slanted"));
    assert!(unsupported.is_empty(), "{unsupported:?}");
    assert_eq!(stack_marks(&read), stack_marks(&linear));
    assert_eq!(text(&read), text(&linear));
    assert_eq!(invalid, [warned("type", ReadAs::Value("lin"))]);
}

#[test]
fn reads_a_letter_style_outside_the_type_as_plain_with_a_warning_that_names_it() {
    // Text is plain, where a run without a style is italic.
    let run = |style: &str| {
        let math = format!(r#"<m:r><m:rPr><m:sty m:val="{style}"/></m:rPr><m:t>x</m:t></m:r>"#);
        runs_and_warnings(&math, MathScript::default())
    };
    let (read, invalid, _) = run("roman");
    assert_eq!(text(&read), "x");
    assert_eq!(text(&run("p").0), "x");
    assert_eq!(invalid, [warned("sty", ReadAs::Value("p"))]);
}

#[test]
fn reads_the_runs_of_tracked_changes_in_an_equation_and_marks_them_as_the_body_does() {
    let math = r#"<w:ins w:author="A"><m:r><m:t>x</m:t></m:r></w:ins><m:r><m:t>+</m:t></m:r><w:del w:author="B"><m:r><m:t>y</m:t></m:r></w:del><w:moveTo w:author="A"><m:r><m:t>z</m:t></m:r></w:moveTo>"#;
    let runs = runs(math);
    // The plus is a binary operator between two operands, with its spaces.
    assert_eq!(text(&runs), "\u{1D465}\u{a0}+\u{E0A0}\u{1D466}\u{1D467}");
    // Each run's mark: changed, struck through and underlined.
    let marks: Vec<_> = runs
        .iter()
        .map(|run| (run.props.changed, run.props.strike, run.props.underline))
        .collect();
    let added = (Some(true), None, Some(crate::props::Underline::Single));
    let removed = (Some(true), Some(crate::props::Strike::Single), None);
    assert_eq!(marks, [added, (None, None, None), removed, added]);
}

#[test]
fn reads_the_math_of_links_smart_tags_custom_xml_and_content_controls_in_an_equation() {
    let x = "<m:r><m:t>x</m:t></m:r>";
    for math in [
        format!("<w:hyperlink>{x}</w:hyperlink>"),
        format!("<w:smartTag>{x}</w:smartTag>"),
        format!("<w:customXml>{x}</w:customXml>"),
        format!("<w:sdt><w:sdtPr/><w:sdtContent>{x}</w:sdtContent></w:sdt>"),
        format!(
            r#"<w:bookmarkStart w:id="0" w:name="a"/><w:proofErr/>{x}<w:bookmarkEnd w:id="0"/>"#
        ),
    ] {
        assert_eq!(
            math_warnings(&math),
            (Vec::new(), "\u{1D465}".to_owned()),
            "{math}"
        );
    }
    // Another element that holds something is left out with a warning.
    let left_out = format!("<w:r><w:t>a</w:t></w:r>{x}");
    assert_eq!(
        math_warnings(&left_out),
        (vec!["math-element-not-supported"], "\u{1D465}".to_owned())
    );
}

#[test]
fn marks_every_math_run_and_structure_symbol_as_text_of_an_equation() {
    let italic = runs(r"<m:r><w:rPr><w:i/><w:iCs/></w:rPr><m:t>x+2</m:t></m:r>");
    let plain =
        runs(r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><w:rPr><w:i/></w:rPr><m:t>x</m:t></m:r>"#);
    let operator = runs(
        r#"<m:nary><m:naryPr><m:chr m:val="&#8721;"/><m:ctrlPr><w:rPr><w:i/></w:rPr></m:ctrlPr></m:naryPr><m:sub/><m:sup/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>"#,
    );
    for run in italic.iter().chain(&plain).chain(&operator) {
        assert_eq!(run.props.math, Some(true));
    }
    // The italic stays as the run gives it, so that runs join as their properties say.
    assert_eq!(italic[0].props.italic, Some(true));
    assert_eq!(runs(r"<m:r><m:t>x</m:t></m:r>")[0].props.italic, None);
    assert_eq!(text(&italic), "\u{1D465}\u{a0}+\u{E0A0}2");
    // Normal text (`m:nor`) draws as paragraph text while still marking itself as inside an
    // equation (`Some(false)`) so its spaces stay unstretched and unbroken.
    let normal = runs(r"<m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:i/></w:rPr><m:t>x</m:t></m:r>");
    assert_eq!(normal[0].props.math, Some(false));
}

#[test]
fn puts_thin_spaces_for_the_layout_beside_a_grown_delimiter_next_to_operands() {
    // Each thin space comes before its mark, which lets the layout keep its width only when the
    // delimiter's content counts as a subformula; it stands between the delimiter and an
    // operand only.
    let fraction =
        r"<m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>";
    let marks = |before: &str, after: &str, run_sz: Option<i64>| -> Vec<(GrownMark, Option<i64>)> {
        let run = |text: &str| {
            if text.is_empty() {
                String::new()
            } else if let Some(sz) = run_sz {
                format!(r#"<m:r><w:rPr><w:sz w:val="{sz}"/></w:rPr><m:t>{text}</m:t></m:r>"#)
            } else {
                format!("<m:r><m:t>{text}</m:t></m:r>")
            }
        };
        runs(&format!(
            r#"{}<m:d><m:dPr><m:ctrlPr><w:rPr><w:sz w:val="28"/></w:rPr></m:ctrlPr></m:dPr><m:e>{fraction}</m:e></m:d>{}"#,
            run(before),
            run(after)
        ))
        .iter()
        .flat_map(|run| run.content.iter().map(move |c| (c, run.props.size)))
        .filter_map(|(content, size)| match content {
            Content::Grown(mark @ (GrownMark::SpaceBefore | GrownMark::SpaceAfter)) => {
                Some((*mark, size))
            }
            _ => None,
        })
        .collect()
    };
    assert_eq!(
        marks("x", "y", Some(28)),
        [
            (GrownMark::SpaceBefore, Some(28)),
            (GrownMark::SpaceAfter, Some(28))
        ]
    );
    assert_eq!(
        marks("x", "y", None),
        [
            (GrownMark::SpaceBefore, None),
            (GrownMark::SpaceAfter, None)
        ]
    );
    assert_eq!(marks("x+", "+y", Some(28)), []);
    assert_eq!(marks("", "", Some(28)), []);
    assert_eq!(
        marks("2", ")", Some(28)),
        [(GrownMark::SpaceBefore, Some(28))]
    );
}

#[test]
fn puts_the_thin_space_after_a_unary_sign_and_before_a_delimiter_that_does_not_grow() {
    // A sign with no operand before it is unary, and a grown delimiter after it takes the thin
    // space before it. A delimiter that stays at its glyph's height after a grown one takes the
    // grown one's thin space after it.
    let fraction =
        r"<m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>";
    let marks = |xml: &str| -> Vec<GrownMark> {
        runs(xml)
            .iter()
            .flat_map(|run| run.content.iter())
            .filter_map(|content| match content {
                Content::Grown(GrownMark::Character(_)) | Content::Text(_) => None,
                Content::Grown(mark) => Some(*mark),
                _ => None,
            })
            .collect()
    };
    let run = |text: &str| format!("<m:r><m:t>{text}</m:t></m:r>");
    let grown = format!("<m:d><m:e>{fraction}</m:e></m:d>");
    let short = format!("<m:d><m:e>{}</m:e></m:d>", run("w"));
    let (before, start, end, after) = (
        GrownMark::SpaceBefore,
        GrownMark::Start,
        GrownMark::End,
        GrownMark::SpaceAfter,
    );
    assert_eq!(marks(&(run("\u{2212}") + &grown)), [before, start, end]);
    assert_eq!(marks(&(run("x=\u{2212}") + &grown)), [before, start, end]);
    assert_eq!(marks(&(run("x+") + &grown)), [start, end]);
    assert_eq!(marks(&format!("{grown}{short}")), [start, end, after]);
}

/// The marks of grown delimiters among the runs of the equation `xml`, other than their
/// characters.
fn grown_marks(xml: &str) -> Vec<GrownMark> {
    runs(xml)
        .iter()
        .flat_map(|run| run.content.iter())
        .filter_map(|content| match content {
            Content::Grown(GrownMark::Character(_)) => None,
            Content::Grown(mark) => Some(*mark),
            _ => None,
        })
        .collect()
}

/// A math run of the text `text`, its spaces kept, with the run properties `props`.
fn math_run_with(props: &str, text: &str) -> String {
    format!(r#"<m:r><w:rPr>{props}</w:rPr><m:t xml:space="preserve">{text}</m:t></m:r>"#)
}

/// A run of normal text (`m:nor`) of the text `text`, its spaces kept, with the run properties
/// `props`.
fn normal_run_with(props: &str, text: &str) -> String {
    format!(
        r#"<m:r><m:rPr><m:nor/></m:rPr><w:rPr>{props}</w:rPr><m:t xml:space="preserve">{text}</m:t></m:r>"#
    )
}

/// Parentheses around a over b.
const GROWN: &str = "<m:d><m:e><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:e></m:d>";

/// A run border of the kind `none` that frames its run.
const FRAMED: &str = r#"<w:bdr w:val="none" w:sz="0" w:space="0" w:color="auto" w:frame="1"/>"#;

#[test]
fn a_space_of_normal_text_takes_the_thin_space_beside_a_grown_delimiter() {
    // Normal text beside a grown delimiter, its spaces too and in any font, takes the thin space
    // on that side as an operand does. A literal space of a math run is read past.
    let run = |text: &str| math_run_with("", text);
    let normal =
        |text: &str| normal_run_with(r#"<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/>"#, text);
    let (before, start, end, after) = (
        GrownMark::SpaceBefore,
        GrownMark::Start,
        GrownMark::End,
        GrownMark::SpaceAfter,
    );
    let cases = [
        (run("u") + &normal(" ") + GROWN, vec![before, start, end]),
        (run("u=") + &normal(" ") + GROWN, vec![before, start, end]),
        (run("−") + &normal(" ") + GROWN, vec![before, start, end]),
        (normal("and ") + GROWN, vec![before, start, end]),
        (
            GROWN.to_owned() + &normal(" ") + &run("v"),
            vec![start, end, after],
        ),
        (
            GROWN.to_owned() + &normal(" ") + &run("="),
            vec![start, end, after],
        ),
        (
            GROWN.to_owned() + &normal(" ") + GROWN,
            vec![start, end, after, before, start, end],
        ),
        (
            normal("if") + GROWN + &normal("then"),
            vec![before, start, end, after],
        ),
        // Spaces of math runs are read past, and a relation takes no thin space.
        (
            run("u ") + GROWN + &run(" v"),
            vec![before, start, end, after],
        ),
        (run("u=") + GROWN, vec![start, end]),
    ];
    for (xml, expected) in &cases {
        assert_eq!(&grown_marks(xml), expected, "{xml}");
    }
}

#[test]
fn a_run_border_that_starts_or_stops_after_the_first_item_stands_as_the_edge_of_the_equation() {
    // In an equation whose first item has no active border, a run whose border shows or frames
    // it, of a math run or of normal text, has an edge of the equation on each side where the
    // border starts and stops: a grown delimiter there takes no thin space, beside its spaces and
    // its letters alike. In an equation whose first item has such a border, the run borders
    // change nothing, and a border of the kind `none` without a frame changes nothing either.
    let framed = |text: &str| normal_run_with(FRAMED, text);
    let framed_math = |text: &str| math_run_with(FRAMED, text);
    let single = |text: &str| {
        normal_run_with(
            r#"<w:bdr w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#,
            text,
        )
    };
    let unframed = |text: &str| {
        normal_run_with(
            r#"<w:bdr w:val="none" w:sz="0" w:space="0" w:color="auto"/>"#,
            text,
        )
    };
    let run = |text: &str| math_run_with("", text);
    let (before, start, end, after) = (
        GrownMark::SpaceBefore,
        GrownMark::Start,
        GrownMark::End,
        GrownMark::SpaceAfter,
    );
    let cases = [
        (
            GROWN.to_owned() + &framed(" ") + GROWN,
            vec![start, end, start, end],
        ),
        (
            GROWN.to_owned() + &single(" ") + GROWN,
            vec![start, end, start, end],
        ),
        (
            GROWN.to_owned() + &framed_math(" ") + GROWN,
            vec![start, end, start, end],
        ),
        (run("u") + &framed(" ") + GROWN, vec![start, end]),
        (
            GROWN.to_owned() + &framed(" ") + &run("v"),
            vec![start, end],
        ),
        (
            framed("if") + GROWN + &framed("then"),
            vec![before, start, end, after],
        ),
        (
            framed_math("u") + GROWN + &framed_math("v"),
            vec![before, start, end, after],
        ),
        (
            GROWN.to_owned() + &framed("a b") + GROWN,
            vec![start, end, start, end],
        ),
        (
            GROWN.to_owned() + &framed_math("u v") + GROWN,
            vec![start, end, start, end],
        ),
        (
            GROWN.to_owned() + &unframed(" ") + GROWN,
            vec![start, end, after, before, start, end],
        ),
    ];
    for (xml, expected) in &cases {
        assert_eq!(&grown_marks(xml), expected, "{xml}");
    }
    // A relation before such a space has no space after it, as at the end of the equation.
    let relation = text(&runs(&run("u=")));
    let edged = text(&runs(&(run("u=") + &framed(" ") + &run("v"))));
    assert_eq!(edged, format!("{relation} {}", text(&runs(&run("v")))));
}

#[test]
fn an_operator_after_a_bordered_space_takes_the_class_of_one_after_an_operand() {
    // A space whose run border frames it, between other content, counts as an operand for the
    // class of the operator after it: a minus sign there is binary, with no space before it, as
    // at the edge, the space after it, and no thin space before a grown delimiter after it.
    let framed = |text: &str| normal_run_with(FRAMED, text);
    let framed_math = |text: &str| math_run_with(FRAMED, text);
    let run = |text: &str| math_run_with("", text);
    let (before, start, end) = (GrownMark::SpaceBefore, GrownMark::Start, GrownMark::End);
    let cases = [
        (
            run("u") + &framed_math(" ") + &run("\u{2212}") + GROWN,
            vec![start, end],
        ),
        (
            run("u=") + &framed(" ") + &run("\u{2212}") + GROWN,
            vec![start, end],
        ),
        (
            run("u=") + &framed_math(" ") + &run("\u{2212}") + GROWN,
            vec![start, end],
        ),
        // At the start of the equation the space is one of its kind: normal text is an operand
        // and a space of a math run is read past.
        (framed(" ") + &run("\u{2212}") + GROWN, vec![start, end]),
        (
            framed_math(" ") + &run("\u{2212}") + GROWN,
            vec![before, start, end],
        ),
        // A space of normal text without a border is an operand too.
        (
            run("u=") + &normal_run_with("", " ") + &run("\u{2212}") + GROWN,
            vec![start, end],
        ),
    ];
    for (xml, expected) in &cases {
        assert_eq!(&grown_marks(xml), expected, "{xml}");
    }
    let edged = text(&runs(&(run("u") + &framed(" ") + &run("\u{2212}v"))));
    let after_edge = edged.split_once(' ').map(|(_, after)| after.to_owned());
    let space = crate::text::OPERATOR_BREAK_SPACE;
    assert_eq!(after_edge, Some(format!("\u{2212}{space}\u{1D463}")));
}

#[test]
fn a_bordered_space_at_the_end_of_its_part_stands_as_an_edge() {
    // A space of a run whose border frames it, after the last other content of its part, stands
    // as an edge: a grown delimiter before it takes no thin space after it, and a relation before
    // it no space after it, as at the end of the equation. Its width stays. A space of normal
    // text without a border there is normal text, an operand.
    let normal = |text: &str| normal_run_with("", text);
    let framed = |text: &str| normal_run_with(FRAMED, text);
    let run = |text: &str| math_run_with("", text);
    let (start, end, after) = (GrownMark::Start, GrownMark::End, GrownMark::SpaceAfter);
    let cases = [
        (GROWN.to_owned() + &framed(" "), vec![start, end]),
        (GROWN.to_owned() + &normal(" "), vec![start, end, after]),
        (GROWN.to_owned() + &normal("  "), vec![start, end, after]),
        (GROWN.to_owned() + &normal(" v"), vec![start, end, after]),
    ];
    for (xml, expected) in &cases {
        assert_eq!(&grown_marks(xml), expected, "{xml}");
    }
    assert_eq!(
        text(&runs(&(run("u=") + &framed(" ")))),
        "\u{1D462}\u{a0}\u{200a}= "
    );
    assert_eq!(
        text(&runs(&(run("u=") + &normal(" ")))),
        "\u{1D462}\u{a0}\u{200a}=\u{200a}\u{E0A0} "
    );
}

#[test]
fn the_items_between_border_edges_keep_their_spacing() {
    // A space of a run whose border frames it is a space of its kind where no border starts or
    // stops beside it: in an equation whose first item has an active border, its own or its
    // control properties', and between other items with an active border. Normal text there
    // takes the thin space on each side of it, and a math run's space is read past. The edges
    // stand where the border starts or stops after a first item without one, around the items
    // that carry it.
    let framed = |text: &str| normal_run_with(FRAMED, text);
    let framed_math = |text: &str| math_run_with(FRAMED, text);
    let framed_grown = GROWN.replace(
        "<m:d>",
        &format!("<m:d><m:dPr><m:ctrlPr><w:rPr>{FRAMED}</w:rPr></m:ctrlPr></m:dPr>"),
    );
    let (before, start, end, after) = (
        GrownMark::SpaceBefore,
        GrownMark::Start,
        GrownMark::End,
        GrownMark::SpaceAfter,
    );
    let cases = [
        (
            framed_grown.clone() + &framed(" ") + &framed_grown,
            vec![start, end, after, before, start, end],
        ),
        (
            framed_grown.clone() + &framed_math(" ") + &framed_grown,
            vec![start, end, before, start, end],
        ),
        (
            framed_grown.clone() + &framed(" ") + GROWN,
            vec![start, end, after, before, start, end],
        ),
        (framed_grown.clone() + &framed(" "), vec![start, end, after]),
        (
            GROWN.to_owned() + &framed(" ") + &framed_grown,
            vec![start, end, before, start, end],
        ),
        (
            math_run_with("", "u") + &framed_grown + &math_run_with("", "v"),
            vec![start, end],
        ),
    ];
    for (xml, expected) in &cases {
        assert_eq!(&grown_marks(xml), expected, "{xml}");
    }
}

#[test]
fn the_first_item_of_the_equation_decides_where_the_run_borders_of_its_parts_make_edges() {
    // The parts inside a structure, such as a numerator, take the border of the equation's first
    // item, also when their own first item differs. After a first item without a border, a
    // numerator that starts with a framed bracket has an edge where the border stops before a
    // bracket without one, and none before its first item. After a framed first item, its run
    // borders make no edge. The equations are displays, whose numerators keep the thin space.
    let framed = |text: &str| normal_run_with(FRAMED, text);
    let framed_grown = GROWN.replace(
        "<m:d>",
        &format!("<m:d><m:dPr><m:ctrlPr><w:rPr>{FRAMED}</w:rPr></m:ctrlPr></m:dPr>"),
    );
    let fraction = format!(
        "<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>",
        framed_grown.clone() + &framed(" ") + GROWN,
        math_run_with("", "c"),
    );
    let (before, start, end, after) = (
        GrownMark::SpaceBefore,
        GrownMark::Start,
        GrownMark::End,
        GrownMark::SpaceAfter,
    );
    let cases = [
        (
            math_run_with("", "u") + &fraction + &math_run_with("", "v"),
            vec![start, end, after, start, end],
        ),
        (
            math_run_with(FRAMED, "u") + &fraction + &math_run_with("", "v"),
            vec![start, end, after, before, start, end],
        ),
    ];
    for (xml, expected) in &cases {
        let marks: Vec<GrownMark> = display_runs(xml)
            .iter()
            .flat_map(|run| run.content.iter())
            .filter_map(|content| match content {
                Content::Grown(GrownMark::Character(_)) => None,
                Content::Grown(mark) => Some(*mark),
                _ => None,
            })
            .collect();
        assert_eq!(&marks, expected, "{xml}");
    }
}

#[test]
fn a_comma_takes_the_bordered_spaces_that_it_takes_before_other_math() {
    // A comma before one or two spaces of its run whose border frames it, before the edge where
    // that border stops, takes them, as it takes them before other math, and the edge leaves
    // neither a space after the comma nor a thin space beside the grown delimiters. It keeps three
    // spaces, and a period keeps two.
    let framed_math = |text: &str| math_run_with(FRAMED, text);
    let (start, end) = (GrownMark::Start, GrownMark::End);
    let xml = GROWN.to_owned() + &framed_math(", ") + GROWN;
    assert_eq!(grown_marks(&xml), [start, end, start, end]);
    let spaces_after = |mark: &str| {
        let shown = text(&runs(
            &(math_run_with("", "w") + &framed_math(&format!("x{mark}")) + &math_run_with("", "y")),
        ));
        shown.chars().filter(|&c| c == ' ').count()
    };
    assert_eq!(spaces_after(", "), 0);
    assert_eq!(spaces_after(",  "), 0);
    assert_eq!(spaces_after(",   "), 3);
    assert_eq!(spaces_after(". "), 0);
    assert_eq!(spaces_after(".  "), 2);
}

#[test]
fn reads_past_literal_spaces_for_the_thin_spaces_beside_a_grown_delimiter() {
    // The character beyond the literal spaces beside the delimiter decides each thin space,
    // across runs of spaces only.
    let fraction =
        r"<m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>";
    let marks = |before: &[&str], after: &[&str]| -> Vec<GrownMark> {
        let runs_of = |texts: &[&str]| -> String {
            texts
                .iter()
                .flat_map(|text| [r#"<m:r><m:t xml:space="preserve">"#, text, "</m:t></m:r>"])
                .collect()
        };
        runs(&format!(
            "{}<m:d><m:e>{fraction}</m:e></m:d>{}",
            runs_of(before),
            runs_of(after)
        ))
        .iter()
        .flat_map(|run| run.content.iter())
        .filter_map(|content| match content {
            Content::Grown(mark @ (GrownMark::SpaceBefore | GrownMark::SpaceAfter)) => Some(*mark),
            _ => None,
        })
        .collect()
    };
    let both = [GrownMark::SpaceBefore, GrownMark::SpaceAfter];
    assert_eq!(marks(&["x "], &[" y"]), both);
    assert_eq!(marks(&["x", " "], &[" ", "y"]), both);
    assert_eq!(marks(&["x= "], &[" +y"]), []);
    assert_eq!(marks(&["x "], &[" "]), [GrownMark::SpaceBefore]);
}

#[test]
fn ordinary_glyphs_are_no_delimiter_operator_or_space() {
    for ch in ['2', '∞', '%', '$', 'ℝ', 'ℵ', '‽'] {
        assert!(super::ordinary(ch), "{ch}");
    }
    for ch in [
        '(', ']', '|', ',', '?', '!', '‼', '¬', '∀', '+', '=', '/', '\u{2061}', '\u{00A0}',
    ] {
        assert!(!super::ordinary(ch), "{ch}");
    }
}

#[test]
fn maps_bold_italic_digits() {
    let bold_italic = runs(r#"<m:r><m:rPr><m:sty m:val="bi"/></m:rPr><m:t>a9</m:t></m:r>"#);
    assert_eq!(text(&bold_italic), "\u{1D482}\u{1D7D7}");
}

#[test]
fn preserves_own_non_cambria_font() {
    let split = runs(
        r#"<m:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Arial"/></w:rPr><m:t>x1</m:t></m:r>"#,
    );
    assert_eq!(
        split[0].props.font_ascii,
        Some(FontRef::Name("Calibri".into()))
    );
    assert_eq!(
        split[0].props.font_hansi,
        Some(FontRef::Name("Arial".into()))
    );
    assert_eq!(
        (
            split[0].props.math,
            split[0].props.italic,
            split[0].props.bold
        ),
        (Some(true), Some(true), None)
    );
    let plain = runs(
        r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><w:rPr><w:rFonts w:ascii="Calibri"/></w:rPr><m:t>a1</m:t></m:r>"#,
    );
    assert_eq!(
        plain[0].props.font_ascii,
        Some(FontRef::Name("Calibri".into()))
    );
    assert_eq!(plain[0].props.font_hansi, None);
    assert_eq!((plain[0].props.italic, plain[0].props.bold), (None, None));
}

#[test]
fn leaves_omitted_hansi_slot_inheritable_when_ascii_names_math_font() {
    let ascii_math =
        runs(r#"<m:r><w:rPr><w:rFonts w:ascii="Cambria Math"/></w:rPr><m:t>абв</m:t></m:r>"#);
    assert_eq!(
        ascii_math[0].props.font_ascii,
        Some(FontRef::Name("Cambria Math".into()))
    );
    assert_eq!(ascii_math[0].props.font_hansi, None);
    assert_eq!(
        (ascii_math[0].props.math, ascii_math[0].props.italic),
        (Some(true), Some(true))
    );
}

#[test]
fn function_uses_control_size_skips_literal_open_fence_and_keeps_leading_sign_unary() {
    let sized = runs(
        r#"<m:func><m:funcPr><m:ctrlPr><w:rPr><w:sz w:val="48"/></w:rPr></m:ctrlPr></m:funcPr><m:fName><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>-x</m:t></m:r></m:e></m:func>"#,
    );
    assert_eq!(sized[1].props.size, Some(48));
    assert_eq!(text(&sized), "sin\u{2009}\u{2212}\u{1D465}");
    let paren = runs(
        r#"<m:func><m:fName><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>(x)</m:t></m:r></m:e></m:func>"#,
    );
    assert_eq!(text(&paren), "sin(\u{1D465})");
}

#[test]
fn nested_display_fractions_keep_style_unless_small_frac_is_on() {
    let disp = MathScript::display();
    let nested = disp
        .inside(MathStep::Numerator, None)
        .inside(MathStep::Numerator, None);
    assert_eq!(nested.style(), MathStyle::Text);
    let in_sup = disp
        .inside(MathStep::Superscript, None)
        .inside(MathStep::Numerator, None);
    assert_eq!(in_sup.style(), MathStyle::Script);
    let small = disp
        .with_small_frac(crate::props::SmallFractions::On)
        .inside(MathStep::Numerator, None)
        .inside(MathStep::Numerator, None);
    assert_eq!(small.style(), MathStyle::Script);
    let small_sup = disp
        .with_small_frac(crate::props::SmallFractions::On)
        .inside(MathStep::Superscript, None)
        .inside(MathStep::Numerator, None);
    assert_eq!(small_sup.style(), MathStyle::ScriptScript);
}

#[test]
fn multi_element_delimiter_steps_display_elements_to_text_style() {
    let frac =
        r"<m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>";
    let single = display_runs(&format!("<m:d><m:e>{frac}</m:e></m:d>"));
    let multi = display_runs(&format!("<m:d><m:e>{frac}</m:e><m:e>{frac}</m:e></m:d>"));
    let bar_kind = |list: &[Run]| {
        list.iter().find_map(|run| {
            run.content.iter().find_map(|c| match c {
                Content::Stack(StackMark::Start { bar, .. }) => *bar,
                _ => None,
            })
        })
    };
    assert_eq!(bar_kind(&single), Some(GapMinimum::Display));
    assert_eq!(bar_kind(&multi), Some(GapMinimum::Line));
    let multi_sum = display_runs(
        r#"<m:d><m:e><m:nary><m:naryPr><m:chr m:val="∑"/></m:naryPr><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary></m:e><m:e><m:r><m:t>y</m:t></m:r></m:e></m:d>"#,
    );
    assert!(
        !multi_sum
            .iter()
            .any(|run| run.props.math_script.is_some_and(MathScript::is_large))
    );
}

/// A math run of the text `content`.
fn letter(content: &str) -> String {
    format!("<m:r><m:t>{content}</m:t></m:r>")
}

/// The style of the run that shows `ch` among `list`.
fn style_of(list: &[Run], ch: char) -> Option<MathStyle> {
    list.iter()
        .find(|run| text(std::slice::from_ref(run)) == ch.to_string())
        .and_then(|run| run.props.math_script)
        .map(MathScript::style)
}

/// A fraction of `numerator` over x.
fn over_x(numerator: &str) -> String {
    format!(
        "<m:f><m:num>{numerator}</m:num><m:den>{}</m:den></m:f>",
        letter("x")
    )
}

#[test]
fn the_elements_of_a_delimiter_take_text_style_from_script_style() {
    let two = format!(
        "{}<m:d><m:e>{}</m:e><m:e>{}</m:e></m:d>",
        letter("p"),
        letter("a"),
        letter("b")
    );
    let superscript = format!(
        "<m:sSup><m:e>{}</m:e><m:sup>{two}</m:sup></m:sSup>",
        letter("e")
    );
    // Inside a line, a fraction's numerator and a superscript are in script style. The
    // elements of a delimiter of two elements in them take text style, and the `p` and the
    // delimiter's characters keep the script style.
    for math in [over_x(&two), superscript] {
        let list = runs(&math);
        let styles = ['\u{1D45D}', '|', '\u{1D44E}', '\u{1D44F}'].map(|ch| style_of(&list, ch));
        let (script, in_text) = (Some(MathStyle::Script), Some(MathStyle::Text));
        assert_eq!(styles, [script, script, in_text, in_text], "{math}");
    }
}

#[test]
fn a_script_in_an_element_steps_down_from_text_style() {
    // The element of a delimiter of one element keeps the style of the part around it.
    let one = format!("{}<m:d><m:e>{}</m:e></m:d>", letter("p"), letter("a"));
    let list = runs(&over_x(&one));
    assert_eq!(style_of(&list, '\u{1D44E}'), Some(MathStyle::Script));
    // A subscript inside an element of a delimiter of two elements steps down from the
    // element's text style.
    let inner = format!(
        "<m:d><m:e>{}</m:e><m:e><m:sSub><m:e>{}</m:e><m:sub>{}</m:sub></m:sSub></m:e></m:d>",
        letter("a"),
        letter("b"),
        letter("k")
    );
    let list = runs(&over_x(&inner));
    assert_eq!(style_of(&list, '\u{1D44F}'), Some(MathStyle::Text));
    assert_eq!(style_of(&list, '\u{1D458}'), Some(MathStyle::Script));
}

/// The marks of the grown delimiters among `list`, with their characters.
fn all_grown_marks(list: &[Run]) -> Vec<GrownMark> {
    list.iter()
        .flat_map(|run| run.content.iter())
        .filter_map(|content| match content {
            Content::Grown(mark) => Some(*mark),
            _ => None,
        })
        .collect()
}

#[test]
fn grows_a_delimiter_whose_elements_take_a_larger_style_than_its_characters() {
    // In a numerator inside a line, the letters of two elements take text style around the
    // characters in script style, so the delimiter grows around them, though each element is a
    // plain run.
    let two = format!(
        "{}<m:d><m:e>{}</m:e><m:e>{}</m:e></m:d>",
        letter("p"),
        letter("a"),
        letter("b")
    );
    assert_eq!(
        all_grown_marks(&runs(&over_x(&two))),
        [
            GrownMark::Start,
            GrownMark::Character('('),
            GrownMark::Character('|'),
            GrownMark::Character(')'),
            GrownMark::End,
        ]
    );
    // The element of one element keeps the characters' style, and the delimiter its base
    // glyphs; so does a delimiter of two elements in a line's own text style.
    let one = format!("{}<m:d><m:e>{}</m:e></m:d>", letter("p"), letter("a"));
    assert_eq!(all_grown_marks(&runs(&over_x(&one))), []);
    assert_eq!(all_grown_marks(&runs(&two)), []);
    // With `m:grow` off, the delimiter keeps its base glyphs around the larger elements too.
    let fixed = format!(
        r#"{}<m:d><m:dPr><m:grow m:val="0"/></m:dPr><m:e>{}</m:e><m:e>{}</m:e></m:d>"#,
        letter("p"),
        letter("a"),
        letter("b")
    );
    assert_eq!(all_grown_marks(&runs(&over_x(&fixed))), []);
}

#[test]
fn spaces_a_separator_by_the_style_of_its_delimiter() {
    // A comma between two elements takes a thin space after it in a line's own text style, and
    // none in a numerator inside a line, where the delimiter is in script style while its
    // elements take text style.
    let comma = |around: &dyn Fn(&str) -> String| {
        let delimiter = format!(
            r#"<m:d><m:dPr><m:sepChr m:val=","/></m:dPr><m:e>{}</m:e><m:e>{}</m:e></m:d>"#,
            letter("a"),
            letter("b")
        );
        text(&runs(&around(&delimiter))).contains(",\u{2009}")
    };
    assert!(comma(&|d| d.to_owned()));
    assert!(!comma(&|d| over_x(d)));
}

#[test]
fn delimiter_separator_spaces_fractions_and_keeps_punctuation_on_baseline() {
    let frac =
        r"<m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>";
    let with_bar = runs(&format!(
        "<m:d><m:e>{frac}</m:e><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d>"
    ));
    assert_eq!(text(&with_bar), "(?\u{1D44E}?\u{1D44F}?\u{2009}|\u{1D465})");
    let with_close = runs(&format!(
        r#"<m:d><m:dPr><m:sepChr m:val=")"/></m:dPr><m:e>{frac}</m:e><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d>"#
    ));
    assert_eq!(text(&with_close), "(?\u{1D44E}?\u{1D44F}?)\u{1D465})");
    let empty_sep = runs(&format!(
        r#"<m:d><m:dPr><m:sepChr m:val=""/></m:dPr><m:e>{frac}</m:e><m:e>{frac}</m:e></m:d>"#
    ));
    assert_eq!(
        text(&empty_sep),
        "(?\u{1D44E}?\u{1D44F}??\u{1D44E}?\u{1D44F}?)"
    );
    let comma = runs(
        r#"<m:d><m:dPr><m:sepChr m:val=","/></m:dPr><m:e><m:r><m:t>x</m:t></m:r></m:e><m:e><m:r><m:t>y</m:t></m:r></m:e></m:d>"#,
    );
    let comma_run = comma
        .iter()
        .find(|run| text(std::slice::from_ref(*run)).starts_with(','))
        .unwrap();
    assert_eq!(
        comma_run
            .props
            .math_script
            .and_then(MathScript::axis_character),
        None
    );
}

#[test]
fn wrappers_around_fractions_carry_outer_thin_spaces() {
    let frac =
        r"<m:f><m:num><m:r><m:t>b</m:t></m:r></m:num><m:den><m:r><m:t>c</m:t></m:r></m:den></m:f>";
    let bar = runs(&format!(
        r#"<m:r><m:t>a</m:t></m:r><m:bar><m:barPr><m:pos m:val="top"/></m:barPr><m:e>{frac}</m:e></m:bar><m:r><m:t>d</m:t></m:r>"#
    ));
    assert_eq!(
        text(&bar),
        "\u{1D44E}\u{2009}??\u{1D44F}?\u{1D450}??\u{2009}\u{1D451}"
    );
    let bbox = runs(&format!(
        "<m:r><m:t>a</m:t></m:r><m:borderBox><m:e>{frac}</m:e></m:borderBox><m:r><m:t>d</m:t></m:r>"
    ));
    assert_eq!(
        text(&bbox),
        "\u{1D44E}\u{2009}??\u{1D44F}?\u{1D450}??\u{2009}\u{1D451}"
    );
    let gchr = runs(&format!(
        "<m:r><m:t>a</m:t></m:r><m:groupChr><m:e>{frac}</m:e></m:groupChr><m:r><m:t>d</m:t></m:r>"
    ));
    assert_eq!(
        text(&gchr),
        "\u{1D44E}\u{2009}??\u{1D44F}?\u{1D450}??\u{23DF}?\u{2009}\u{1D451}"
    );
    let rad = runs(&format!(
        "<m:r><m:t>a</m:t></m:r><m:rad><m:e>{frac}</m:e></m:rad><m:r><m:t>d</m:t></m:r>"
    ));
    assert_eq!(
        text(&rad),
        "\u{1D44E}?\u{2B1A}?\u{221A}??\u{1D44F}?\u{1D450}??\u{2009}\u{1D451}"
    );
}

#[test]
fn group_chr_defaults_and_baseline_operator_spacing() {
    use crate::body::{BarSide, GroupChrMark, GroupChrPlacement};
    let default_runs = runs("<m:groupChr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:groupChr>");
    assert_eq!(text(&default_runs), "?\u{1D465}?\u{23DF}?");
    assert!(
        default_runs.iter().any(
            |r| r
                .content
                .contains(&Content::GroupChr(GroupChrMark::Start(GroupChrPlacement {
                    position: BarSide::Bottom,
                    vertical_align: BarSide::Top,
                })))
        )
    );

    let arrow = r#"<m:r><m:t>A</m:t></m:r><m:groupChr><m:groupChrPr><m:chr m:val="→"/><m:pos m:val="bot"/><m:vertJc m:val="bot"/></m:groupChrPr><m:e><m:r><m:t>f</m:t></m:r></m:e></m:groupChr><m:r><m:t>B</m:t></m:r>"#;
    let arrow_runs = runs(arrow);
    assert_eq!(
        text(&arrow_runs),
        "\u{1D434}\u{2009}?\u{1D453}?→?\u{2009}\u{1D435}"
    );
    let f_run = arrow_runs
        .iter()
        .find(|r| r.content.contains(&Content::Text("\u{1D453}".into())))
        .unwrap();
    assert_eq!(f_run.props.math_script.unwrap().style(), MathStyle::Script);

    let top_default = runs(
        r#"<m:groupChr><m:groupChrPr><m:pos m:val="top"/></m:groupChrPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:groupChr>"#,
    );
    assert_eq!(text(&top_default), "?\u{1D465}?\u{23DE}?");

    let top_explicit_under = runs(
        r#"<m:groupChr><m:groupChrPr><m:chr m:val="⏟"/><m:pos m:val="top"/><m:vertJc m:val="top"/></m:groupChrPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:groupChr>"#,
    );
    assert_eq!(text(&top_explicit_under), "?\u{1D465}?\u{23DE}?");

    let top_overbrace = runs(
        r#"<m:groupChr><m:groupChrPr><m:pos m:val="top"/><m:vertJc m:val="bot"/></m:groupChrPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:groupChr>"#,
    );
    assert_eq!(text(&top_overbrace), "?\u{1D465}?\u{23DE}?");
}

#[test]
fn border_box_flags_and_operand_context() {
    use crate::body::{BorderBoxFlags, MathBoxMark};
    let border = r#"<m:r><m:t>a+</m:t></m:r><m:borderBox><m:borderBoxPr><m:hideTop m:val="1"/><m:strikeBLTR m:val="1"/></m:borderBoxPr><m:e><m:r><m:t>-x</m:t></m:r></m:e></m:borderBox><m:r><m:t>+b</m:t></m:r>"#;
    let border_runs = runs(border);
    let expected = BorderBoxFlags::EMPTY
        .with(BorderBoxFlags::BOTTOM)
        .with(BorderBoxFlags::LEFT)
        .with(BorderBoxFlags::RIGHT)
        .with(BorderBoxFlags::STRIKE_BLTR);
    assert!(border_runs.iter().any(|r| {
        r.content
            .contains(&Content::MathBox(MathBoxMark::BorderStart(expected)))
    }));
    // Leading minus inside borderBox is unary; plus after borderBox is binary.
    assert_eq!(
        text(&border_runs),
        "\u{1D44E}\u{a0}+\u{e0a0}?\u{2212}\u{1D465}?\u{a0}+\u{e0a0}\u{1D44F}"
    );
}

#[test]
fn puts_thin_spaces_around_fractions_next_to_adjacent_terms() {
    let frac =
        "<m:f><m:num><m:r><m:t>b</m:t></m:r></m:num><m:den><m:r><m:t>c</m:t></m:r></m:den></m:f>";
    let cases = [
        // Adjacent operands (with or without literal spaces) get a thin space on each side.
        (
            format!("<m:r><m:t>a</m:t></m:r>{frac}<m:r><m:t>d</m:t></m:r>"),
            "\u{1D44E}\u{2009}?\u{1D44F}?\u{1D450}?\u{2009}\u{1D451}",
        ),
        (
            format!("<m:r><m:t>a </m:t></m:r>{frac}<m:r><m:t> d</m:t></m:r>"),
            "\u{1D44E} \u{2009}?\u{1D44F}?\u{1D450}?\u{2009} \u{1D451}",
        ),
        // Binary/relation operators suppress the extra thin space; a unary leading sign keeps it.
        (
            format!("<m:r><m:t>a+</m:t></m:r>{frac}<m:r><m:t>+d</m:t></m:r>"),
            "\u{1D44E}\u{a0}+\u{e0a0}?\u{1D44F}?\u{1D450}?\u{a0}+\u{e0a0}\u{1D451}",
        ),
        (
            format!("<m:r><m:t>-</m:t></m:r>{frac}"),
            "\u{2212}\u{2009}?\u{1D44F}?\u{1D450}?",
        ),
        // Delimiters omit thin spaces inside their fences; punctuation keeps one on each side.
        (
            format!("<m:d><m:e>{frac}</m:e></m:d>"),
            "(?\u{1D44F}?\u{1D450}?)",
        ),
        (
            format!("<m:r><m:t>a,</m:t></m:r>{frac}<m:r><m:t>,d</m:t></m:r>"),
            "\u{1D44E},\u{2009}?\u{1D44F}?\u{1D450}?\u{2009},\u{2009}\u{1D451}",
        ),
        // Trailing end-of-part punctuation takes no thin space; literal bars take thin spaces;
        // plain m:box isolates the fraction from surrounding operands.
        (
            format!("{frac}<m:r><m:t>,</m:t></m:r>"),
            "?\u{1D44F}?\u{1D450}?,",
        ),
        (
            format!("<m:r><m:t>|</m:t></m:r>{frac}<m:r><m:t>|</m:t></m:r>"),
            "|\u{2009}?\u{1D44F}?\u{1D450}?\u{2009}|",
        ),
        (
            format!(
                "<m:r><m:t>a</m:t></m:r><m:box><m:e>{frac}</m:e></m:box><m:r><m:t>d</m:t></m:r>"
            ),
            "\u{1D44E}?\u{1D44F}?\u{1D450}?\u{1D451}",
        ),
        // Scripted fractions carry the trailing thin space after the script; Script style has none.
        (
            format!(
                "<m:r><m:t>a</m:t></m:r><m:sSup><m:e>{frac}</m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup><m:r><m:t>d</m:t></m:r>"
            ),
            "\u{1D44E}\u{2009}?\u{1D44F}?\u{1D450}?2\u{2009}\u{1D451}",
        ),
        (
            format!(
                "<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>a</m:t></m:r>{frac}<m:r><m:t>d</m:t></m:r></m:sup></m:sSup>"
            ),
            "\u{1D465}\u{1D44E}?\u{1D44F}?\u{1D450}?\u{1D451}",
        ),
    ];
    for (math, want) in cases {
        assert_eq!(text(&runs(&math)), want, "{math}");
    }
}

#[test]
fn top_level_structures_take_the_equations_first_child_size() {
    let ssup = r"<m:sSup><m:sSupPr><m:ctrlPr><w:rPr><w:i/></w:rPr></m:ctrlPr></m:sSupPr><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>";
    let step_size = |xml: &str| {
        runs(xml)
            .into_iter()
            .find(|run| text(std::slice::from_ref(run)) == "2")
            .and_then(|run| run.props.math_script)
            .and_then(|script| script.steps_with_control_sizes().next())
            .and_then(|(_, size)| size)
    };
    // First child run sets the equation's size, even if a later run or structure sets another size.
    assert_eq!(
        step_size(&format!(
            r#"<m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>A</m:t></m:r><m:r><w:rPr><w:sz w:val="22"/></w:rPr><m:t>B=</m:t></m:r>{ssup}"#
        )),
        Some(20)
    );
    assert_eq!(
        step_size(
            r#"<m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>A=</m:t></m:r><m:sSup><m:sSupPr><m:ctrlPr><w:rPr><w:sz w:val="26"/></w:rPr></m:ctrlPr></m:sSupPr><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>"#
        ),
        Some(20)
    );
    // First child structure sets the equation's size for later structures too.
    assert_eq!(
        step_size(&format!(
            r#"<m:sSub><m:sSubPr><m:ctrlPr><w:rPr><w:sz w:val="20"/></w:rPr></m:ctrlPr></m:sSubPr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sub><m:r><m:t>1</m:t></m:r></m:sub></m:sSub><m:r><w:rPr><w:sz w:val="22"/></w:rPr><m:t>+</m:t></m:r>{ssup}"#
        )),
        Some(20)
    );
    // A following run does not set the size of an earlier first child.
    assert_eq!(
        step_size(&format!(
            r#"{ssup}<m:r><w:rPr><w:sz w:val="22"/></w:rPr><m:t>=C</m:t></m:r>"#
        )),
        None
    );
}

#[test]
fn spaces_operator_emulator_and_differential_math_boxes() {
    let op_box = |inner: &str| {
        format!(
            r#"<m:box><m:boxPr><m:opEmu m:val="1"/></m:boxPr><m:e><m:r><m:t>{inner}</m:t></m:r></m:e></m:box>"#
        )
    };
    let diff_box = |inner: &str| {
        format!(
            r#"<m:box><m:boxPr><m:diff m:val="1"/></m:boxPr><m:e><m:r><m:t>{inner}</m:t></m:r></m:e></m:box>"#
        )
    };
    // Operator emulator between operands gets 4/18 em before and after, no space between `==`.
    assert_eq!(
        text(&runs(&format!(
            "<m:r><m:t>a</m:t></m:r>{}<m:r><m:t>b</m:t></m:r>",
            op_box("==")
        ))),
        "\u{1D44E}\u{a0}==?\u{a0}\u{1D44F}"
    );
    // Operator emulator with letters still gets binary spacing and makes a following `+` unary.
    assert_eq!(
        text(&runs(&format!(
            "<m:r><m:t>a</m:t></m:r>{}<m:r><m:t>+b</m:t></m:r>",
            op_box("op")
        ))),
        "\u{1D44E}\u{a0}\u{1D45C}\u{1D45D}?\u{a0}+\u{1D44F}"
    );
    // Operator emulator after a binary operator drops the space between them.
    assert_eq!(
        text(&runs(&format!(
            "<m:r><m:t>a+</m:t></m:r>{}<m:r><m:t>b</m:t></m:r>",
            op_box("==")
        ))),
        "\u{1D44E}\u{a0}+==?\u{a0}\u{1D44F}"
    );
    // Script style omits outer operator-emulator spaces.
    assert_eq!(
        text(&runs(&format!(
            "<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>a</m:t></m:r>{}<m:r><m:t>b</m:t></m:r></m:sup></m:sSup>",
            op_box("==")
        ))),
        "\u{1D465}\u{1D44E}==?\u{1D44F}"
    );
    // Differential box after an operand takes a leading thin space; standalone takes none.
    assert_eq!(
        text(&runs(&format!("<m:r><m:t>a</m:t></m:r>{}", diff_box("dx")))),
        "\u{1D44E}\u{2009}\u{1D451}\u{1D465}"
    );
    assert_eq!(text(&runs(&diff_box("dx"))), "\u{1D451}\u{1D465}");
    // Plain box with `==` omits internal space between consecutive relations.
    assert_eq!(
        text(&runs(
            "<m:r><m:t>a</m:t></m:r><m:box><m:e><m:r><m:t>==</m:t></m:r></m:e></m:box><m:r><m:t>b</m:t></m:r>"
        )),
        "\u{1D44E}==\u{1D44F}"
    );
}

#[test]
fn trims_operator_emulator_inner_and_boundary_spaces() {
    let op_box = |inner: &str| {
        format!(
            r#"<m:box><m:boxPr><m:opEmu m:val="1"/></m:boxPr><m:e><m:r><m:t>{inner}</m:t></m:r></m:e></m:box>"#
        )
    };
    // Operator emulator drops its trailing space before a relation, punctuation mark, or closing fence.
    assert_eq!(
        text(&runs(&format!(
            "<m:r><m:t>a</m:t></m:r>{}<m:r><m:t>=b</m:t></m:r>",
            op_box("==")
        ))),
        "\u{1D44E}\u{a0}==?=\u{200A}\u{E0A0}\u{1D44F}"
    );
    assert_eq!(
        text(&runs(&format!(
            "<m:r><m:t>a</m:t></m:r>{}<m:r><m:t>,b</m:t></m:r>",
            op_box("==")
        ))),
        "\u{1D44E}\u{a0}==?,\u{2009}\u{1D44F}"
    );
    assert_eq!(
        text(&runs(&format!(
            "<m:r><m:t>(a</m:t></m:r>{}<m:r><m:t>)</m:t></m:r>",
            op_box("==")
        ))),
        "(\u{1D44E}\u{a0}==?)"
    );
    // Trailing operator spacing inside the box is stripped before the box's own outer space.
    assert_eq!(
        text(&runs(&format!(
            "<m:r><m:t>a</m:t></m:r>{}<m:r><m:t>b</m:t></m:r>",
            op_box("a=")
        ))),
        "\u{1D44E}\u{a0}\u{1D44E}\u{a0}\u{200A}=?\u{a0}\u{1D44F}"
    );
}

#[test]
fn stacks_pre_scripts_right_aligned_with_empty_placeholders() {
    let both = marked_runs(
        "<m:sPre><m:sub><m:r><m:t>1</m:t></m:r></m:sub><m:sup><m:r><m:t>23</m:t></m:r></m:sup><m:e><m:r><m:t>X</m:t></m:r></m:e></m:sPre>",
    );
    let marks: Vec<&Content> = both.iter().flat_map(|r| r.content.iter()).collect();
    assert_eq!(
        marks,
        vec![
            &Content::Scripts(ScriptMark::PreStart),
            &Content::Stack(StackMark::StartRight),
            &Content::Scripts(ScriptMark::Start(ScriptSide::Sub)),
            &Content::Text("1".into()),
            &Content::Scripts(ScriptMark::End),
            &Content::Stack(StackMark::Middle),
            &Content::Scripts(ScriptMark::Start(ScriptSide::Sup)),
            &Content::Text("23".into()),
            &Content::Scripts(ScriptMark::End),
            &Content::Stack(StackMark::End),
            &Content::Scripts(ScriptMark::PreBase {
                boxed: false,
                delimited: false,
            }),
            &Content::Text("\u{1D44B}".into()),
            &Content::Scripts(ScriptMark::PreEnd),
        ]
    );
    // An empty pre-subscript reserves an invisible dotted square placeholder.
    let empty_sub = runs(
        "<m:sPre><m:sub/><m:sup><m:r><m:t>2</m:t></m:r></m:sup><m:e><m:r><m:t>X</m:t></m:r></m:e></m:sPre>",
    );
    assert_eq!(text(&empty_sub), "?\u{2B1A}?2?\u{1D44B}");
    assert_eq!(empty_sub[1].props.phantom, Some(true));
    // A fraction as the base of `m:sPre` is at the start of its part and takes no leading thin space.
    let frac_base = runs(
        "<m:sPre><m:sub><m:r><m:t>1</m:t></m:r></m:sub><m:sup><m:r><m:t>2</m:t></m:r></m:sup><m:e><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:e></m:sPre>",
    );
    assert_eq!(text(&frac_base), "?1?2??\u{1D44E}?\u{1D44F}?");
}

#[test]
fn uses_stack_steps_for_nobar_fractions() {
    let nobar = runs(
        r#"<m:f><m:fPr><m:type m:val="noBar"/></m:fPr><m:num><m:r><m:t>n</m:t></m:r></m:num><m:den><m:r><m:t>k</m:t></m:r></m:den></m:f>"#,
    );
    assert_eq!(text(&nobar), "?\u{1D45B}?\u{1D458}?");
    assert_eq!(
        nobar[1]
            .props
            .math_script
            .map(|s| s.steps().collect::<Vec<_>>()),
        Some(vec![MathStep::StackTop])
    );
    assert_eq!(
        nobar[3]
            .props
            .math_script
            .map(|s| s.steps().collect::<Vec<_>>()),
        Some(vec![MathStep::StackBottom])
    );
}

#[test]
fn splits_eqarr_rows_on_ampersand_into_alternating_right_left_columns() {
    let aligned = runs(
        "<m:eqArr><m:e><m:r><m:t>a&amp;=b</m:t></m:r></m:e><m:e><m:r><m:t>x</m:t></m:r><m:r><m:t>&amp;&amp;=z</m:t></m:r></m:e></m:eqArr>",
    );
    let (left, right) = (CellJustification::Left, CellJustification::Right);
    assert_eq!(
        matrix_marks(&aligned),
        [
            MatrixMark::Start(MatrixSettings {
                kind: GridKind::EquationArray,
                base: MatrixBase::Center,
                rows: RowSpacing::Single,
                column_width: Length::ZERO,
                aligned: true,
            }),
            MatrixMark::Cell(right),
            MatrixMark::Cell(left),
            MatrixMark::Row,
            MatrixMark::Cell(right),
            MatrixMark::Cell(left),
            MatrixMark::Cell(right),
            MatrixMark::End,
        ]
    );
    assert!(!text(&aligned).contains('&'));
    // Outside `m:eqArr`, `&` is drawn literally.
    assert!(text(&runs("<m:r><m:t>a&amp;b</m:t></m:r>")).contains('&'));
}

#[test]
fn spaces_grown_delimiter_arguments_of_functions_and_matches_decimal_punctuation() {
    let plain = r#"<m:rPr><m:sty m:val="p"/></m:rPr>"#;
    let grown = runs(&format!(
        "<m:func><m:fName><m:r>{plain}<m:t>max</m:t></m:r></m:fName><m:e><m:d><m:dPr><m:begChr m:val=\"{{\"/><m:endChr m:val=\"}}\"/></m:dPr><m:e><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:e></m:d></m:e></m:func>"
    ));
    assert_eq!(text(&grown), "max\u{2009}{?\u{1D44E}?\u{1D44F}?}");
    // Leading decimal after operator/open fence or split across runs takes no thin space.
    assert_eq!(text(&runs("<m:r><m:t>-.5</m:t></m:r>")), "\u{2212}.5");
    assert_eq!(text(&runs("<m:r><m:t>(.5)</m:t></m:r>")), "(.5)");
    assert_eq!(
        text(&runs("<m:r><m:t>0</m:t></m:r><m:r><m:t>.5</m:t></m:r>")),
        "0.5"
    );
    assert_eq!(
        text(&runs(
            "<m:r><m:t>0</m:t></m:r><m:r><m:t>.</m:t></m:r><m:r><m:t>5</m:t></m:r>"
        )),
        "0.5"
    );
    // Start-of-equation `.5` and letter-preceded `a.5` keep the thin space after `.`.
    assert_eq!(text(&runs("<m:r><m:t>.5</m:t></m:r>")), ".\u{2009}5");
    assert_eq!(
        text(&runs("<m:r><m:t>a.5</m:t></m:r>")),
        "\u{1D44E}.\u{2009}5"
    );
}

#[test]
fn scripts_use_base_operand_status_and_nary_limits_stay_operator() {
    let op = format!("{}", super::OPERATOR_SPACE);
    let rel = format!("{}{}", super::OPERATOR_SPACE, super::HAIR_SPACE);
    // Superscript or subscript ending in an operator (`*`, `+`) still ends an operand, so a
    // following relation (`=`) or binary (`+`) keeps its leading operator space.
    let upper_eq = text(&runs(
        "<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>*</m:t></m:r></m:sup></m:sSup><m:r><m:t>=y</m:t></m:r>",
    ));
    assert!(
        upper_eq.contains(&format!("{rel}=")),
        "expected relation space before '=' after x^*, got {upper_eq:?}"
    );
    let upper_plus = text(&runs(
        "<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>+</m:t></m:r></m:sup></m:sSup><m:r><m:t>+y</m:t></m:r>",
    ));
    assert!(
        upper_plus.contains(&format!("{op}+")),
        "expected binary space before '+' after x^+, got {upper_plus:?}"
    );
    let lower_eq = text(&runs(
        "<m:sSub><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub><m:r><m:t>*</m:t></m:r></m:sub></m:sSub><m:r><m:t>=y</m:t></m:r>",
    ));
    assert!(
        lower_eq.contains(&format!("{rel}=")),
        "expected relation space before '=' after x_*, got {lower_eq:?}"
    );
    // An inline n-ary operator with limits stays an operator, so a following `-x` is unary.
    let nary_neg = text(&runs(
        "<m:nary><m:naryPr><m:chr m:val=\"\u{2211}\"/><m:limLoc m:val=\"subSup\"/></m:naryPr><m:sub><m:r><m:t>i=0</m:t></m:r></m:sub><m:sup><m:r><m:t>*</m:t></m:r></m:sup><m:e><m:r><m:t>-x</m:t></m:r></m:e></m:nary>",
    ));
    assert!(
        !nary_neg.contains(&format!("{op}\u{2212}")),
        "expected unary '-' after inline nary limits, got {nary_neg:?}"
    );
}

#[test]
fn expands_comma_double_space_clause_space_by_math_style() {
    let display = |math: &str| {
        let xml = format!(r#"<m:oMath xmlns:m="{M}" xmlns:w="{W}">{math}</m:oMath>"#);
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut out = Vec::new();
        read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            (MathScript::display(), false, None),
            &mut out,
        );
        out.retain(|r| !matches!(r.content.first(), Some(Content::Scripts(_))));
        text(&out)
    };
    let en = super::EN_QUAD;
    let em = super::EM_QUAD;
    let inline_cases = [
        // Inline (Text style): 0.5 em (`EN_QUAD`) within a run, split across runs, before unary
        // signs, and before fractions (without adding an extra fraction thin space).
        (
            "<m:r><m:t>a,  b</m:t></m:r>",
            format!("\u{1D44E},{en}\u{1D44F}"),
        ),
        (
            "<m:r><m:t>a,</m:t></m:r><m:r><m:t>  b</m:t></m:r>",
            format!("\u{1D44E},{en}\u{1D44F}"),
        ),
        (
            "<m:r><m:t>a, </m:t></m:r><m:r><m:t> b</m:t></m:r>",
            format!("\u{1D44E},{en}\u{1D44F}"),
        ),
        (
            "<m:r><m:t>a,  </m:t></m:r><m:r><m:t>z</m:t></m:r>",
            format!("\u{1D44E},{en}\u{1D467}"),
        ),
        (
            "<m:r><m:t>a,  +b</m:t></m:r>",
            format!("\u{1D44E},{en}+\u{1D44F}"),
        ),
        (
            "<m:r><m:t>a,  </m:t></m:r><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f>",
            format!("\u{1D44E},{en}?1?2?"),
        ),
        // Script style swallows both spaces without emitting a clause space.
        (
            "<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>a,  b</m:t></m:r></m:sup></m:sSup>",
            "\u{1D465}\u{1D44E},\u{1D44F}".into(),
        ),
        // Non-triggers: 3 spaces (same or split run), end of equation, normal text (`m:nor`),
        // and punctuation other than `,`.
        (
            "<m:r><m:t>a,   b</m:t></m:r>",
            "\u{1D44E},   \u{1D44F}".into(),
        ),
        (
            "<m:r><m:t>a, </m:t></m:r><m:r><m:t>  b</m:t></m:r>",
            "\u{1D44E},   \u{1D44F}".into(),
        ),
        (
            "<m:r><m:t>a,  </m:t></m:r><m:r><m:t> b</m:t></m:r>",
            "\u{1D44E},   \u{1D44F}".into(),
        ),
        ("<m:r><m:t>a,  </m:t></m:r>", "\u{1D44E},  ".into()),
        (
            "<m:r><m:t>a, </m:t></m:r><m:r><m:t> </m:t></m:r>",
            "\u{1D44E},  ".into(),
        ),
        (
            "<m:r><m:rPr><m:nor/></m:rPr><m:t>a,  b</m:t></m:r>",
            "a,  b".into(),
        ),
        (
            "<m:r><m:t>a.  b</m:t></m:r>",
            "\u{1D44E}.  \u{1D44F}".into(),
        ),
        (
            "<m:r><m:t>a:  b</m:t></m:r>",
            "\u{1D44E}:  \u{1D44F}".into(),
        ),
        (
            "<m:r><m:t>a;  b</m:t></m:r>",
            "\u{1D44E};\u{2009}  \u{1D44F}".into(),
        ),
    ];
    for (math, want) in inline_cases {
        assert_eq!(text(&runs(math)), want, "inline case {math}");
    }
    // Display style: 2 em (`EM_QUAD` + `EM_QUAD`), while a fraction numerator inside Display drops
    // to Text style (`EN_QUAD`).
    let display_cases = [
        (
            "<m:r><m:t>a,  b</m:t></m:r>",
            format!("\u{1D44E},{em}{em}\u{1D44F}"),
        ),
        (
            "<m:r><m:t>a, </m:t></m:r><m:r><m:t> b</m:t></m:r>",
            format!("\u{1D44E},{em}{em}\u{1D44F}"),
        ),
        (
            "<m:f><m:num><m:r><m:t>a,  b</m:t></m:r></m:num><m:den><m:r><m:t>c</m:t></m:r></m:den></m:f>",
            format!("?\u{1D44E},{en}\u{1D44F}?\u{1D450}?"),
        ),
    ];
    for (math, want) in display_cases {
        assert_eq!(display(math), want, "display case {math}");
    }
}

#[test]
fn keeps_the_spaces_that_start_a_script_base_out_of_a_comma_clause_space() {
    let preserved = |t: &str| format!(r#"<m:r><m:t xml:space="preserve">{t}</m:t></m:r>"#);
    let subscript = |base: &str| {
        format!(
            "{}<m:sSub><m:e>{}</m:e><m:sub>{}</m:sub></m:sSub>",
            preserved("a,"),
            preserved(base),
            preserved("n")
        )
    };
    let after_space = |base: &str| subscript(base).replacen("a,", "a, ", 1);
    let shown = |list: Vec<Run>| {
        let mut list = list;
        list.retain(|r| !matches!(r.content.first(), Some(Content::Scripts(_))));
        text(&list)
    };
    // The comma takes the thin space before the base, and the spaces at the base's start stay
    // plain spaces of the base, in a display and inside a line, after no space or one.
    for (math, want) in [
        (subscript("  b"), ",\u{2009}  \u{1D44F}"),
        (subscript(" b"), ",\u{2009} \u{1D44F}"),
        (after_space(" b"), ",\u{2009} \u{1D44F}"),
        (after_space("  b"), ",\u{2009}  \u{1D44F}"),
    ] {
        for got in [shown(runs(&math)), shown(display_runs(&math))] {
            assert!(got.contains(want), "{math}: {got:?}");
            assert!(
                !got.contains([super::EN_QUAD, super::EM_QUAD]),
                "{math}: {got:?}"
            );
        }
    }
}

#[test]
fn skips_trailing_spaces_in_operand_checks_before_nary_and_boxes() {
    let sum = "<m:nary><m:naryPr><m:chr m:val=\"\u{2211}\"/></m:naryPr><m:sub><m:r><m:t>i=1</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>";
    let op_emu = "<m:box><m:boxPr><m:opEmu m:val=\"1\"/></m:boxPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:box><m:r><m:t>y</m:t></m:r>";
    let diff = "<m:box><m:boxPr><m:diff m:val=\"1\"/></m:boxPr><m:e><m:r><m:t>dx</m:t></m:r></m:e></m:box>";
    let r = |t: &str| format!(r#"<m:r><m:t xml:space="preserve">{t}</m:t></m:r>"#);
    // Trailing literal spaces after operators, open fences, or at start-of-equation do not add a
    // spurious thin space before `m:nary` or `m:diff`.
    for (prefix, tail, forbidden) in [
        ("a= ", sum, " \u{2009}\u{2211}"),
        ("( ", sum, " \u{2009}\u{2211}"),
        (" ", sum, " \u{2009}\u{2211}"),
        ("a+ ", sum, " \u{2009}\u{2211}"),
        ("a= ", diff, " \u{2009}"),
    ] {
        let got = text(&runs(&format!("{}{tail}", r(prefix))));
        assert!(!got.contains(forbidden), "{prefix}: {got:?}");
    }
    // `m:opEmu` after `= ` strips trailing relation space while keeping the literal space.
    assert!(
        text(&runs(&format!("{}{op_emu}", r("a= ")))).starts_with("\u{1D44E}\u{00A0}\u{200A}= ")
    );
    // Trailing literal space after an operand still sees the operand and keeps the thin space;
    // comma + space before `m:nary` keeps its punctuation thin space.
    for (prefix, tail, expected) in [
        ("a ", sum, " \u{2009}\u{2211}"),
        ("a ", diff, " \u{2009}"),
        ("a, ", sum, ",\u{2009}\u{2211}"),
    ] {
        let got = text(&runs(&format!("{}{tail}", r(prefix))));
        assert!(got.contains(expected), "{prefix}: {got:?}");
    }
}

#[test]
fn reserves_phantom_placeholders_for_empty_argument_slots() {
    let cases = [
        // Empty delimiter elements (empty `<m:e/>`, empty `<m:r/>`, multiple empty args).
        ("<m:d><m:e/></m:d>", "(\u{2B1A})"),
        ("<m:d><m:e><m:r/></m:e></m:d>", "(\u{2B1A})"),
        ("<m:d><m:e/><m:e/></m:d>", "(\u{2B1A}|\u{2B1A})"),
        // Script structures (`sSup`, `sSub`, `sSubSup`) with empty base or empty scripts.
        (
            "<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup/></m:sSup>",
            "\u{1D465}\u{2B1A}",
        ),
        (
            "<m:sSup><m:e/><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>",
            "\u{2B1A}2",
        ),
        (
            "<m:sSub><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub/></m:sSub>",
            "\u{1D465}\u{2B1A}",
        ),
        (
            "<m:sSubSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub/><m:sup/></m:sSubSup>",
            "\u{1D465}?\u{2B1A}?\u{2B1A}?",
        ),
        // Unhidden empty n-ary limits reserve placeholders; hidden limits do not.
        (
            "<m:nary><m:naryPr><m:chr m:val=\"\u{2211}\"/><m:subHide m:val=\"1\"/><m:supHide m:val=\"1\"/></m:naryPr><m:sub/><m:sup/><m:e/></m:nary>",
            "\u{2211}\u{2009}\u{2B1A}",
        ),
        // Fraction, accent, bar, function, limit, and matrix empty slots.
        ("<m:f><m:num/><m:den/></m:f>", "?\u{2B1A}?\u{2B1A}?"),
        ("<m:acc><m:e/></m:acc>", "?\u{2B1A}?\u{0302}?"),
        ("<m:bar><m:e/></m:bar>", "?\u{2B1A}?"),
        (
            "<m:func><m:fName><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e/></m:func>",
            "sin\u{2009}\u{2B1A}",
        ),
        (
            "<m:limLow><m:e><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>lim</m:t></m:r></m:e><m:lim/></m:limLow>",
            "?lim?\u{2B1A}?",
        ),
        (
            "<m:m><m:mr><m:e/><m:e><m:r><m:t>1</m:t></m:r></m:e></m:mr></m:m>",
            "??\u{2B1A}?1?",
        ),
    ];
    for (math, want) in cases {
        let out = runs(math);
        assert_eq!(text(&out), want, "empty slot case {math}");
        assert!(
            out.iter()
                .filter(|r| text(std::slice::from_ref(r)) == "\u{2B1A}")
                .all(|r| r.props.phantom == Some(true)),
            "placeholder runs must be phantom for {math}"
        );
    }
}

#[test]
fn keeps_thin_space_after_punctuation_between_bold_math_digits() {
    // Bold/bold-italic math digits (`m:sty="b"|"bi"`) map to U+1D7CE..U+1D7D7 and do not trigger
    // ASCII decimal suppression, keeping the thin space after `.` and `,`.
    let decimal_cases = [
        ("<m:r><m:t>0.55</m:t></m:r>", "0.55"),
        (
            "<m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>0.55</m:t></m:r>",
            "0.55",
        ),
        (
            "<m:r><m:rPr><m:sty m:val=\"b\"/></m:rPr><m:t>0.55</m:t></m:r>",
            "\u{1D7CE}.\u{2009}\u{1D7D3}\u{1D7D3}",
        ),
        (
            "<m:r><m:rPr><m:sty m:val=\"bi\"/></m:rPr><m:t>0,55</m:t></m:r>",
            "\u{1D7CE},\u{2009}\u{1D7D3}\u{1D7D3}",
        ),
        (
            "<m:r><m:t>0</m:t></m:r><m:r><m:rPr><m:sty m:val=\"bi\"/></m:rPr><m:t>.55</m:t></m:r>",
            "0.\u{2009}\u{1D7D3}\u{1D7D3}",
        ),
        (
            "<m:r><m:t>0.</m:t></m:r><m:r><m:rPr><m:sty m:val=\"bi\"/></m:rPr><m:t>55</m:t></m:r>",
            "0.\u{2009}\u{1D7D3}\u{1D7D3}",
        ),
        (
            "<m:r><m:rPr><m:sty m:val=\"bi\"/></m:rPr><m:t>-.55</m:t></m:r>",
            "\u{2212}.\u{2009}\u{1D7D3}\u{1D7D3}",
        ),
        (
            "<m:r><m:rPr><m:nor/><m:sty m:val=\"bi\"/></m:rPr><m:t>0.55</m:t></m:r>",
            "0.55",
        ),
    ];
    for (math, want) in decimal_cases {
        assert_eq!(text(&runs(math)), want, "bold decimal case {math}");
    }
}

#[test]
fn adds_trailing_thin_space_after_nary_before_following_terms() {
    let sum_x = "<m:nary><m:naryPr><m:chr m:val=\"\u{2211}\"/></m:naryPr><m:sub><m:r><m:t>i=1</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>";
    let sum_plus = "<m:nary><m:naryPr><m:chr m:val=\"\u{2211}\"/></m:naryPr><m:sub><m:r><m:t>i=1</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>x+</m:t></m:r></m:e></m:nary>";
    let sum_cos = "<m:nary><m:naryPr><m:chr m:val=\"\u{2211}\"/></m:naryPr><m:sub><m:r><m:t>i=1</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:func><m:fName><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>cos</m:t></m:r></m:fName><m:e><m:r><m:t>(x)</m:t></m:r></m:e></m:func></m:e></m:nary>";
    let diff_dx = "<m:box><m:boxPr><m:diff m:val=\"1\"/></m:boxPr><m:e><m:r><m:t>dx</m:t></m:r></m:e></m:box>";
    let op_emu = "<m:box><m:boxPr><m:opEmu m:val=\"1\"/></m:boxPr><m:e><m:r><m:t>y</m:t></m:r></m:e></m:box>";
    let cases = [
        (format!("{sum_x}<m:r><m:t>y</m:t></m:r>"), true),
        (format!("{sum_cos}<m:r><m:t>y</m:t></m:r>"), true),
        (format!("{sum_x}<m:r><m:t>,y</m:t></m:r>"), true),
        (format!("{sum_x}<m:r><m:t>(y)</m:t></m:r>"), true),
        (format!("{sum_x}<m:r><m:t>+y</m:t></m:r>"), false),
        (format!("{sum_x}<m:r><m:t>=y</m:t></m:r>"), false),
        (
            format!("<m:r><m:t>(</m:t></m:r>{sum_x}<m:r><m:t>)</m:t></m:r>"),
            false,
        ),
        (format!("{sum_x}<m:r><m:t>.</m:t></m:r>"), false),
        (format!("{sum_plus}<m:r><m:t>y</m:t></m:r>"), true),
        (
            format!(
                "<m:sSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sup>{sum_x}<m:r><m:t>y</m:t></m:r></m:sup></m:sSup>"
            ),
            false,
        ),
    ];
    for (math, want_thin_after) in cases {
        let got = text(&runs(&math));
        let has = got.contains("\u{1D465}\u{2009}\u{1D466}")
            || got.contains("\u{1D465}\u{2009},")
            || got.contains("\u{1D465}\u{2009}(")
            || got.contains(")\u{2009}\u{1D466}")
            || got.contains("+\u{2009}\u{1D466}");
        assert_eq!(has, want_thin_after, "nary trailing case {math}: {got:?}");
    }
    // `m:box` with `diff` or `opEmu` supplies its own leading space without doubling.
    assert!(
        !text(&runs(&format!("{sum_x}{diff_dx}"))).contains("\u{2009}\u{2009}"),
        "diff box after nary must not double thin space"
    );
    assert!(
        !text(&runs(&format!("{sum_x}{op_emu}"))).contains("\u{2009}\u{00A0}"),
        "opEmu box after nary must not precede operator space with thin space"
    );
}

#[test]
fn omits_trailing_operator_space_at_end_of_uncontinued_parts() {
    let cases = [
        ("<m:r><m:t>a=</m:t></m:r>", "\u{1D44E}\u{00A0}\u{200A}="),
        ("<m:r><m:t>a+</m:t></m:r>", "\u{1D44E}\u{00A0}+"),
        (
            "<m:r><m:t xml:space=\"preserve\">a= </m:t></m:r>",
            "\u{1D44E}\u{00A0}\u{200A}= ",
        ),
        (
            "<m:d><m:e><m:r><m:t>a+</m:t></m:r></m:e></m:d>",
            "(\u{1D44E}\u{00A0}+)",
        ),
        (
            "<m:d><m:dPr><m:sepChr m:val=\"|\"/></m:dPr><m:e><m:r><m:t>a+</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:d>",
            "(\u{1D44E}\u{00A0}+\u{00A0}|\u{1D44F})",
        ),
        (
            "<m:d><m:dPr><m:sepChr m:val=\",\"/></m:dPr><m:e><m:r><m:t>a+</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:d>",
            "(\u{1D44E}\u{00A0}+,\u{2009}\u{1D44F})",
        ),
        (
            "<m:box><m:e><m:r><m:t>a+</m:t></m:r></m:e></m:box><m:r><m:t>z</m:t></m:r>",
            "\u{1D44E}\u{00A0}+\u{1D467}",
        ),
        (
            "<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e><m:r><m:t>a+</m:t></m:r></m:e></m:rad><m:r><m:t>z</m:t></m:r>",
            "??\u{221A}?\u{1D44E}\u{00A0}+\u{00A0}?\u{1D467}",
        ),
        (
            "<m:bar><m:e><m:r><m:t>a+</m:t></m:r></m:e></m:bar><m:r><m:t>z</m:t></m:r>",
            "?\u{1D44E}\u{00A0}+\u{00A0}?\u{1D467}",
        ),
        (
            "<m:func><m:fName><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>a+</m:t></m:r></m:e></m:func><m:r><m:t>z</m:t></m:r>",
            "sin\u{2009}\u{1D44E}\u{00A0}+\u{2009}\u{1D467}",
        ),
        (
            "<m:func><m:fName><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>(x)</m:t></m:r></m:e></m:func><m:r><m:t>y</m:t></m:r>",
            "sin(\u{1D465})\u{2009}\u{1D466}",
        ),
        (
            "<m:func><m:fName><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func><m:r><m:t>+y</m:t></m:r>",
            "sin\u{2009}\u{1D465}\u{00A0}+\u{E0A0}\u{1D466}",
        ),
        (
            "<m:sSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sup><m:func><m:fName><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func><m:r><m:t>y</m:t></m:r></m:sup></m:sSup>",
            "\u{1D44E}sin\u{2009}\u{1D465}\u{1D466}",
        ),
    ];
    for (math, want) in cases {
        assert_eq!(text(&runs(math)), want, "case {math}");
    }
}

#[test]
fn adjusts_operator_spacing_before_closing_fences_punctuation_and_cross_run_operators() {
    let cases = [
        ("<m:r><m:t>a+)</m:t></m:r>", "\u{1D44E}+)"),
        ("<m:r><m:t>a=)</m:t></m:r>", "\u{1D44E}\u{00A0}\u{200A}=)"),
        ("<m:r><m:t>a+,b</m:t></m:r>", "\u{1D44E}+,\u{2009}\u{1D44F}"),
        (
            "<m:r><m:t>a=,b</m:t></m:r>",
            "\u{1D44E}\u{00A0}\u{200A}=,\u{2009}\u{1D44F}",
        ),
        ("<m:r><m:t>a+.5</m:t></m:r>", "\u{1D44E}\u{00A0}+\u{E0A0}.5"),
        ("<m:r><m:t>a+.</m:t></m:r>", "\u{1D44E}\u{00A0}+."),
        ("<m:r><m:t>a+.b</m:t></m:r>", "\u{1D44E}+.\u{2009}\u{1D44F}"),
        (
            "<m:r><m:t>a+!b</m:t></m:r>",
            "\u{1D44E}\u{00A0}+\u{E0A0}!\u{2009}\u{1D44F}",
        ),
        (
            "<m:r><m:t>a+\u{2016}</m:t></m:r>",
            "\u{1D44E}\u{00A0}+\u{E0A0}\u{2016}",
        ),
        (
            "<m:r><m:t xml:space=\"preserve\">a+ )</m:t></m:r>",
            "\u{1D44E}+ )",
        ),
        ("<m:r><m:t>(=)</m:t></m:r>", "(=)"),
        ("<m:r><m:t>=,b</m:t></m:r>", "=,\u{2009}\u{1D44F}"),
        (
            "<m:r><m:t>a+</m:t></m:r><m:r><m:t>=b</m:t></m:r>",
            "\u{1D44E}+=\u{200A}\u{E0A0}\u{1D44F}",
        ),
        (
            "<m:r><m:t>a=</m:t></m:r><m:r><m:t>=b</m:t></m:r>",
            "\u{1D44E}\u{00A0}\u{200A}==\u{200A}\u{E0A0}\u{1D44F}",
        ),
        (
            "<m:r><m:t>a+</m:t></m:r><m:r><m:t>\u{00D7}b</m:t></m:r>",
            "\u{1D44E}\u{00A0}+\u{00D7}\u{00A0}\u{1D44F}",
        ),
    ];
    for (math, want) in cases {
        assert_eq!(text(&runs(math)), want, "case {math}");
    }
}

#[test]
fn puts_a_thin_space_before_a_function_after_an_operand_outside_script_style() {
    let sin = "<m:func><m:fName><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func>";
    let cos = "<m:func><m:fName><m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>cos</m:t></m:r></m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func>";
    let cases = [
        (
            format!("<m:r><m:t>2</m:t></m:r>{sin}"),
            "2\u{2009}sin\u{2009}\u{1D465}",
        ),
        (
            format!("<m:r><m:t>x</m:t></m:r>{sin}"),
            "\u{1D465}\u{2009}sin\u{2009}\u{1D465}",
        ),
        (
            format!("<m:r><m:t>a+</m:t></m:r>{sin}"),
            "\u{1D44E}\u{00A0}+\u{E0A0}sin\u{2009}\u{1D465}",
        ),
        (
            format!("<m:r><m:t>-</m:t></m:r>{sin}"),
            "\u{2212}\u{2009}sin\u{2009}\u{1D465}",
        ),
        (
            format!("<m:r><m:t>(</m:t></m:r>{sin}"),
            "(sin\u{2009}\u{1D465}",
        ),
        (
            format!("{sin}{cos}"),
            "sin\u{2009}\u{1D465}\u{2009}cos\u{2009}\u{1D465}",
        ),
        (
            format!(
                "<m:sSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r>{sin}</m:sup></m:sSup>"
            ),
            "\u{1D44E}2\u{2009}sin\u{2009}\u{1D465}",
        ),
    ];
    for (math, want) in cases {
        assert_eq!(text(&runs(&math)), want, "case {math}");
    }
    // Grown delimiters omit their trailing thin space before end-of-part '.' and ',', while
    // keeping it before mid-part ',', other punctuation, and operands.
    let grown = "<m:d><m:e><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:e></m:d>";
    assert_eq!(
        text(&runs(&format!("{grown}<m:r><m:t>.</m:t></m:r>"))),
        "(?1?2?)."
    );
    assert_eq!(
        text(&runs(&format!("{grown}<m:r><m:t>,</m:t></m:r>"))),
        "(?1?2?),"
    );
    assert_eq!(
        text(&runs(&format!("{grown}<m:r><m:t>, x</m:t></m:r>"))),
        "(?1?2?)\u{2009},\u{2009}\u{1D465}"
    );
    assert_eq!(
        text(&runs(&format!("{grown}<m:r><m:t>!</m:t></m:r>"))),
        "(?1?2?)\u{2009}!"
    );
    assert_eq!(
        text(&runs(&format!("{grown}<m:r><m:t>x</m:t></m:r>"))),
        "(?1?2?)\u{2009}\u{1D465}"
    );
}

#[test]
fn boxes_nested_script_bases_and_marks_inner_scripts_followed() {
    let inner =
        "<m:sSub><m:e><m:r><m:t>A</m:t></m:r></m:e><m:sub><m:r><m:t>1</m:t></m:r></m:sub></m:sSub>";
    let outer =
        format!("<m:sSup><m:e>{inner}</m:e><m:sup><m:r><m:t>*</m:t></m:r></m:sup></m:sSup>");
    let read = marked_runs(&outer);
    let marks: Vec<_> = read
        .iter()
        .filter_map(|r| match r.content.first() {
            Some(Content::Scripts(mark @ (ScriptMark::BoxStart(_) | ScriptMark::Base { .. }))) => {
                Some(*mark)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        marks,
        [
            ScriptMark::BoxStart(BaseBox::Structure),
            ScriptMark::Base {
                stacked: false,
                followed: true,
                boxed: false,
            },
            ScriptMark::Base {
                stacked: false,
                followed: false,
                boxed: true,
            },
        ]
    );
}

#[test]
fn reads_breaks_inside_math_runs_resets_operator_context_and_keeps_adjacent_omath_inline() {
    let op_space = super::OPERATOR_SPACE;
    // Line break and carriage return emit Content::LineBreak; tab is ignored; operator before
    // break omits trailing space; operator after break is unary.
    assert_eq!(
        text(&runs(
            "<m:r><m:t>a+</m:t></m:r><m:r><w:br/></m:r><m:r><m:t>b</m:t></m:r>"
        )),
        format!("\u{1D44E}{op_space}+/\u{1D44F}")
    );
    assert_eq!(
        text(&runs(
            "<m:r><m:t>a</m:t></m:r><m:r><w:br/></m:r><m:r><m:t>+b</m:t></m:r>"
        )),
        "\u{1D44E}/+\u{1D44F}"
    );
    assert_eq!(
        text(&runs("<m:r><m:t>u</m:t><w:cr/><m:t>v</m:t></m:r>")),
        "\u{1D462}/\u{1D463}"
    );
    assert_eq!(
        text(&runs("<m:r><m:t>m</m:t><w:tab/><m:t>n</m:t></m:r>")),
        "\u{1D45A}\u{1D45B}"
    );
    // Page break inside <m:r> emits Content::PageBreak.
    let pg = marked_runs(
        r#"<m:r><m:t>a</m:t></m:r><m:r><w:br w:type="page"/></m:r><m:r><m:t>b</m:t></m:r>"#,
    );
    assert!(pg.iter().any(|r| r.content == [Content::PageBreak]));
    // Adjacent <m:oMath> inside <m:oMathPara> stay on one line unless an explicit <w:br/> appears.
    let para = format!(
        r#"<m:oMathPara xmlns:m="{M}" xmlns:w="{W}"><m:oMath><m:r><m:t>a</m:t></m:r></m:oMath><m:oMath><m:r><m:t>b</m:t></m:r></m:oMath></m:oMathPara>"#
    );
    let doc = Document::parse(para.as_bytes(), &Limits::default()).unwrap();
    let mut out = Vec::new();
    read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        (MathScript::display(), false, None),
        &mut out,
    );
    assert!(!out.iter().any(|r| r.content == [Content::LineBreak]));
}

#[test]
fn puts_leading_thin_space_before_nary_in_script_style() {
    let sum = r#"<m:nary><m:naryPr><m:chr m:val="&#8721;"/><m:subHide m:val="1"/><m:supHide m:val="1"/></m:naryPr><m:sub/><m:sup/><m:e><m:r><m:t>X</m:t></m:r></m:e></m:nary>"#;
    let in_frac = format!(
        "<m:f><m:num><m:r><m:t>n</m:t></m:r>{sum}</m:num><m:den><m:r><m:t>1</m:t></m:r></m:den></m:f>"
    );
    assert_eq!(
        text(&runs(&in_frac)),
        "?\u{1D45B}\u{2009}\u{2211}\u{2009}\u{1D44B}?1?"
    );
    let in_sup = format!(
        "<m:sSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sup><m:r><m:t>n</m:t></m:r>{sum}</m:sup></m:sSup>"
    );
    assert_eq!(
        text(&runs(&in_sup)),
        "\u{1D44E}\u{1D45B}\u{2009}\u{2211}\u{2009}\u{1D44B}"
    );
}

#[test]
fn reads_symbol_elements_inside_math_runs() {
    let after_rel =
        runs(r#"<m:r><m:t>x=</m:t></m:r><m:r><w:sym w:font="Wingdings" w:char="F0FC"/></m:r>"#);
    let sym = after_rel.last().unwrap();
    assert_eq!(
        (
            text(&after_rel),
            sym.props.math,
            sym.props.italic,
            sym.props.font_ascii.clone(),
            sym.props.font_hansi.clone(),
        ),
        (
            "\u{1D465}\u{a0}\u{200A}=\u{200A}\u{E0A0}\u{F0FC}".to_owned(),
            Some(true),
            None,
            Some(FontRef::Name("Wingdings".into())),
            Some(FontRef::Name("Wingdings".into())),
        )
    );

    let inline = runs(
        r#"<m:r><w:rPr><w:i/></w:rPr><m:t>x</m:t><w:sym w:font="Symbol" w:char="F0B1"/><m:t>y</m:t></m:r>"#,
    );
    assert_eq!(
        (
            text(&inline),
            inline[1].props.math,
            inline[1].props.italic,
            inline[1].props.font_ascii.clone(),
        ),
        (
            "\u{1D465}\u{F0B1}\u{1D466}".to_owned(),
            Some(true),
            None,
            Some(FontRef::Name("Symbol".into())),
        )
    );
}

#[test]
fn emits_trailing_relation_space_after_a_scripted_relation_base() {
    let scripted = |op: &str| {
        format!(
            "<m:r><m:t>a</m:t></m:r><m:sSub><m:e><m:r><m:t>{op}</m:t></m:r></m:e><m:sub><m:r><m:t>n</m:t></m:r></m:sub></m:sSub><m:r><m:t>b</m:t></m:r>"
        )
    };
    assert_eq!(
        text(&runs(&scripted("="))),
        "\u{1D44E}\u{a0}\u{200A}=\u{1D45B}\u{a0}\u{200A}\u{1D44F}"
    );
    assert_eq!(
        text(&runs(&scripted("∈"))),
        "\u{1D44E}\u{a0}\u{200A}\u{2208}\u{1D45B}\u{a0}\u{200A}\u{1D44F}"
    );
    assert_eq!(text(&runs(&scripted("+"))), "\u{1D44E}+\u{1D45B}\u{1D44F}");
}

#[test]
fn spaces_function_application_and_invisible_separator_and_maps_dashes_to_minus() {
    let sin_x = r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin&#x2061;</m:t></m:r><m:r><m:t>x</m:t></m:r>"#;
    let sin_paren = r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin&#x2061;</m:t></m:r><m:r><m:t>(x)</m:t></m:r>"#;
    let sin_end = r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin&#x2061;</m:t></m:r>"#;
    let sin_in_num =
        format!("<m:f><m:num>{sin_x}</m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f>");
    let got = (
        text(&runs("<m:r><m:t>a&#x2061;b</m:t></m:r>")),
        text(&runs(sin_x)),
        text(&runs(sin_paren)),
        text(&runs(sin_end)),
        text(&runs(&sin_in_num)),
        text(&runs("<m:r><m:t>a&#x2063;b</m:t></m:r>")),
    );
    assert_eq!(
        got,
        (
            "\u{1D44E}\u{2061}\u{2009}\u{1D44F}".into(),
            "sin\u{2061}\u{2009}\u{1D465}".into(),
            "sin\u{2061}(\u{1D465})".into(),
            "sin\u{2061}".into(),
            "?sin\u{2061}\u{2009}\u{1D465}?2?".into(),
            "\u{1D44E}\u{2063}\u{2009}\u{1D44F}".into(),
        )
    );
    let dashes = (
        text(&runs("<m:r><m:t>&#x2013;x</m:t></m:r>")),
        text(&runs("<m:r><m:t>a&#x2013;b</m:t></m:r>")),
        text(&runs("<m:r><m:t>a&#x2013;</m:t></m:r>")),
        text(&runs("<m:r><m:t>a&#x2014;b</m:t></m:r>")),
        text(&runs(
            "<m:r><m:rPr><m:nor/></m:rPr><m:t>a&#x2013;b</m:t></m:r>",
        )),
    );
    assert_eq!(
        dashes,
        (
            "\u{2212}\u{1D465}".into(),
            "\u{1D44E}\u{a0}\u{2212}\u{E0A0}\u{1D44F}".into(),
            "\u{1D44E}\u{a0}\u{2212}".into(),
            "\u{1D44E}\u{a0}\u{2212}\u{E0A0}\u{1D44F}".into(),
            "a\u{2013}b".into(),
        )
    );
}

#[test]
fn negative_arg_sz_steps_down_math_style_without_shifting_baseline() {
    let boxed = |val: &str| {
        format!(
            r#"<m:box><m:e><m:argPr><m:argSz m:val="{val}"/></m:argPr><m:r><m:t>a+b</m:t></m:r></m:e></m:box>"#
        )
    };
    let minus_one = runs(&boxed("-1"));
    let minus_two = runs(&boxed("-2"));
    let plus_one = runs(&boxed("1"));
    assert_eq!(
        (
            text(&minus_one),
            minus_one[0].props.math_script.map(MathScript::style),
            minus_two[0].props.math_script.map(MathScript::style),
            text(&plus_one),
            plus_one[0].props.math_script,
        ),
        (
            "\u{1D44E}+\u{1D44F}".into(),
            Some(MathStyle::Script),
            Some(MathStyle::ScriptScript),
            "\u{1D44E}\u{a0}+\u{a0}\u{1D44F}".into(),
            None,
        )
    );
}

#[test]
fn emits_box_edge_at_script_and_box_boundaries_but_not_between_plain_runs() {
    let edge_count = |xml: &str| {
        marked_runs(xml)
            .iter()
            .flat_map(|r| r.content.iter())
            .filter(|c| matches!(c, Content::MathBox(MathBoxMark::BoxEdge)))
            .count()
    };
    assert_eq!(
        (
            edge_count("<m:r><m:t>b</m:t></m:r><m:r><m:t>c</m:t></m:r>"),
            edge_count(
                "<m:r><m:t>b</m:t></m:r><m:sSup><m:e><m:r><m:t>c</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>"
            ),
            edge_count(
                "<m:r><m:t>f</m:t></m:r><m:box><m:e><m:r><m:t>f</m:t></m:r></m:e></m:box><m:r><m:t>y</m:t></m:r>"
            ),
        ),
        (0, 1, 2)
    );
}

#[test]
fn spaces_unary_signs_before_func_and_nary() {
    let sin_x = "<m:func><m:fName><m:r><m:rPr><m:nor/></m:rPr><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func>";
    let sum_x = r#"<m:nary><m:naryPr><m:chr m:val="∑"/><m:limLoc m:val="subSup"/><m:subHide m:val="1"/><m:supHide m:val="1"/></m:naryPr><m:sub/><m:sup/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>"#;
    let sup = |inner: &str| {
        format!("<m:sSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sup>{inner}</m:sup></m:sSup>")
    };
    assert_eq!(
        (
            text(&runs(&format!("<m:r><m:t>-</m:t></m:r>{sin_x}"))),
            text(&runs(&sup(&format!("<m:r><m:t>-</m:t></m:r>{sin_x}")))),
            text(&runs(&format!("<m:r><m:t>-</m:t></m:r>{sum_x}"))).contains("\u{2212}\u{2009}∑"),
            text(&runs(&sup(&format!("<m:r><m:t>-</m:t></m:r>{sum_x}"))))
                .contains("\u{2212}\u{2009}∑"),
            text(&runs(&sup(&format!("<m:r><m:t>x-</m:t></m:r>{sum_x}"))))
                .contains("\u{2212}\u{2009}∑"),
            text(&runs(&sup(&format!("<m:r><m:t>x+</m:t></m:r>{sum_x}")))).contains("+\u{2009}∑"),
        ),
        (
            "\u{2212}\u{2009}sin\u{2009}\u{1D465}".into(),
            "\u{1D44E}\u{2212}sin\u{2009}\u{1D465}".into(),
            true,
            true,
            false,
            false,
        )
    );
}

#[test]
fn spaces_diff_boxes_and_group_chrs() {
    let diff_dx = "<m:box><m:boxPr><m:diff/></m:boxPr><m:e><m:r><m:t>dx</m:t></m:r></m:e></m:box>";
    let under_f = r#"<m:groupChr><m:groupChrPr><m:chr m:val="⏟"/><m:pos m:val="bot"/></m:groupChrPr><m:e><m:r><m:t>f</m:t></m:r></m:e></m:groupChr>"#;
    let sup = |inner: &str| {
        format!("<m:sSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sup>{inner}</m:sup></m:sSup>")
    };
    assert_eq!(
        (
            text(&runs(&format!(
                "<m:r><m:t>f</m:t></m:r>{diff_dx}<m:r><m:t>y</m:t></m:r>"
            ))),
            text(&runs(&sup(&format!(
                "<m:r><m:t>f</m:t></m:r>{diff_dx}<m:r><m:t>y</m:t></m:r>"
            )))),
            text(&runs(&format!(
                "<m:r><m:t>f</m:t></m:r>{diff_dx}<m:r><m:t>,y</m:t></m:r>"
            ))),
            text(&runs(&format!(
                "<m:r><m:t>f</m:t></m:r>{under_f}<m:r><m:t>y</m:t></m:r>"
            ))),
            text(&runs(&sup(&format!(
                "<m:r><m:t>f</m:t></m:r>{under_f}<m:r><m:t>y</m:t></m:r>"
            )))),
        ),
        (
            "\u{1D453}\u{2009}\u{1D451}\u{1D465}\u{2009}\u{1D466}".into(),
            "\u{1D44E}\u{1D453}\u{2009}\u{1D451}\u{1D465}\u{2009}\u{1D466}".into(),
            "\u{1D453}\u{2009}\u{1D451}\u{1D465},\u{2009}\u{1D466}".into(),
            "\u{1D453}\u{2009}?\u{1D453}?⏟?\u{2009}\u{1D466}".into(),
            "\u{1D44E}\u{1D453}?\u{1D453}?⏟?\u{1D466}".into(),
        )
    );
}

#[test]
fn inline_integral_with_lower_limit_uses_beside_stack_for_italic_correction() {
    let has_beside = |xml: &str| {
        marked_runs(xml)
            .iter()
            .flat_map(|r| r.content.iter())
            .any(|c| matches!(c, Content::Stack(StackMark::StartBeside(_))))
    };
    let sub_only = r#"<m:nary><m:naryPr><m:supHide m:val="1"/></m:naryPr><m:sub><m:r><m:t>0</m:t></m:r></m:sub><m:sup/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>"#;
    let both = "<m:nary><m:naryPr/><m:sub><m:r><m:t>0</m:t></m:r></m:sub><m:sup><m:r><m:t>1</m:t></m:r></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>";
    let sum_both = r#"<m:nary><m:naryPr><m:chr m:val="∑"/></m:naryPr><m:sub><m:r><m:t>0</m:t></m:r></m:sub><m:sup><m:r><m:t>1</m:t></m:r></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>"#;
    assert_eq!(
        (has_beside(sub_only), has_beside(both), has_beside(sum_both)),
        (true, true, false)
    );
}

#[test]
fn completed_nary_func_box_and_open_delimiter_end_as_operands() {
    // Structures whose inner `<m:e>` ends in an operator still close as operand atoms for
    // following structures (`m:nary`, `m:func`, `m:groupChr`, grown `m:d`) and binary/relation
    // operators, in both inline and script styles.
    let texts = |math: &str| -> String {
        runs(math)
            .iter()
            .flat_map(|r| r.content.iter())
            .filter_map(|c| match c {
                Content::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    };
    let nary_x_minus = r#"<m:nary><m:naryPr><m:chr m:val="∑"/><m:limLoc m:val="subSup"/><m:supHide m:val="1"/></m:naryPr><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup/><m:e><m:r><m:t>x-</m:t></m:r></m:e></m:nary>"#;
    let nary_y = r#"<m:nary><m:naryPr><m:chr m:val="∑"/><m:limLoc m:val="subSup"/><m:supHide m:val="1"/></m:naryPr><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup/><m:e><m:r><m:t>y</m:t></m:r></m:e></m:nary>"#;
    let func_max_x_minus = "<m:func><m:fName><m:r><m:rPr><m:nor/></m:rPr><m:t>max</m:t></m:r></m:fName><m:e><m:r><m:t>x-</m:t></m:r></m:e></m:func>";
    let func_min_y = "<m:func><m:fName><m:r><m:rPr><m:nor/></m:rPr><m:t>min</m:t></m:r></m:fName><m:e><m:r><m:t>y</m:t></m:r></m:e></m:func>";
    let box_x_plus = "<m:box><m:e><m:r><m:t>x+</m:t></m:r></m:e></m:box>";
    let open_d_x_plus = r#"<m:d><m:dPr><m:begChr m:val="("/><m:endChr m:val=""/></m:dPr><m:e><m:r><m:t>x+</m:t></m:r></m:e></m:d>"#;
    let op_emu = r#"<m:box><m:boxPr><m:opEmu m:val="1"/></m:boxPr><m:e><m:r><m:t>==</m:t></m:r></m:e></m:box>"#;
    let thin = super::THIN_SPACE;
    let op = super::OPERATOR_SPACE;
    let op_after = crate::text::OPERATOR_BREAK_SPACE;
    let script_funcs = format!(
        "<m:sSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sup>{func_max_x_minus}{func_min_y}</m:sup></m:sSup>"
    );

    let cases = [
        (
            format!("{nary_x_minus}{nary_y}"),
            format!("\u{2212}{thin}∑"),
            true,
        ),
        (
            format!("{nary_x_minus}{func_min_y}"),
            format!("\u{2212}{thin}min"),
            true,
        ),
        (
            format!("{func_max_x_minus}{func_min_y}"),
            format!("\u{2212}{thin}min"),
            true,
        ),
        (
            format!("{func_max_x_minus}{nary_y}"),
            format!("\u{2212}{thin}∑"),
            true,
        ),
        (script_funcs, format!("\u{2212}{thin}min"), true),
        (format!("{box_x_plus}{nary_y}"), format!("+{thin}∑"), true),
        (
            format!("{open_d_x_plus}{nary_y}"),
            format!("+{thin}∑"),
            true,
        ),
        (
            format!("{box_x_plus}<m:r><m:t>+y</m:t></m:r>"),
            format!("+{op}+{op_after}"),
            true,
        ),
        (
            format!("{nary_x_minus}<m:r><m:t>+y</m:t></m:r>"),
            format!("\u{2212}{op}+{op_after}"),
            true,
        ),
        (
            format!("{op_emu}<m:r><m:t>+y</m:t></m:r>"),
            format!("=={op}+{op_after}"),
            false,
        ),
    ];
    for (xml, needle, expected) in cases {
        assert_eq!(texts(&xml).contains(&needle), expected, "{xml}");
    }
}

fn equation_alone_flags(para_inner: &str, has_list: bool) -> Vec<bool> {
    let xml = format!(r#"<w:p xmlns:w="{W}" xmlns:m="{M}">{para_inner}</w:p>"#);
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).expect("parse w:p");
    let para = doc.root().expect("w:p root");
    let flags = super::alone_on_break_segments(&doc, para, has_list);
    doc.child_elements(para)
        .zip(flags)
        .filter(|&(child, _)| doc.is(child, M, "oMath") || doc.is(child, M, "oMathPara"))
        .map(|(_, alone)| alone)
        .collect()
}

#[test]
fn alone_on_break_segments_classifies_equations_across_breaks_and_siblings() {
    let eq = "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>";
    let eq_para = format!("<m:oMathPara>{eq}</m:oMathPara>");
    let eq_lead_br = "<m:oMath><m:r><w:br/></m:r><m:r><m:t>x</m:t></m:r></m:oMath>";
    let eq_trail_br = "<m:oMath><m:r><m:t>x</m:t></m:r><m:r><w:br/></m:r></m:oMath>";

    let cases: &[(String, bool, &[bool])] = &[
        (eq.to_owned(), false, &[true]),
        (eq.to_owned(), true, &[false]),
        (format!("<w:r><w:br/></w:r>{eq}"), true, &[true]),
        (format!("{eq}{eq}"), false, &[true, true]),
        (
            format!("<w:r><w:t>a</w:t></w:r>{eq}{eq}"),
            false,
            &[false, false],
        ),
        (
            format!(r#"{eq}<w:r><w:t xml:space="preserve"> </w:t></w:r>{eq}"#),
            false,
            &[false, false],
        ),
        (
            format!(
                r#"<w:bookmarkStart w:id="1" w:name="b"/><w:r><w:t/></w:r>{eq}<w:proofErr w:type="spellStart"/><w:bookmarkEnd w:id="1"/>"#
            ),
            false,
            &[true],
        ),
        (
            format!("<w:r><w:t>pre</w:t><w:br/></w:r>{eq}<w:r><w:br/><w:t>post</w:t></w:r>"),
            false,
            &[true],
        ),
        (
            format!("<w:r><w:br/><w:t>pre</w:t></w:r>{eq}<w:r><w:t>post</w:t><w:br/></w:r>"),
            false,
            &[false],
        ),
        (
            format!(
                "<w:r><w:t>lead</w:t></w:r>{eq_trail_br}{eq}<w:br/>{eq_para}<w:r><w:t>tail</w:t></w:r>"
            ),
            false,
            &[false, true, false],
        ),
        (
            format!("<w:r><w:t>lead</w:t></w:r>{eq_lead_br}<w:br/>{eq}"),
            true,
            &[true, true],
        ),
    ];
    for (para_inner, has_list, expected) in cases {
        assert_eq!(
            equation_alone_flags(para_inner, *has_list).as_slice(),
            *expected,
            "has_list={has_list} xml={para_inner}"
        );
    }
}

#[test]
fn swallows_trailing_comma_and_period_spaces_at_closed_inner_part_ends() {
    let r = |t: &str| format!(r#"<m:r><m:t xml:space="preserve">{t}</m:t></m:r>"#);
    let plain = |t: &str| {
        format!(
            r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t xml:space="preserve">{t}</m:t></m:r>"#
        )
    };
    let nor = |t: &str| {
        format!(r#"<m:r><m:rPr><m:nor/></m:rPr><m:t xml:space="preserve">{t}</m:t></m:r>"#)
    };
    let shown = |list: Vec<Run>| {
        let mut list = list;
        list.retain(|run| {
            !matches!(
                run.content.first(),
                Some(
                    Content::Scripts(_)
                        | Content::Stack(_)
                        | Content::Matrix(_)
                        | Content::MathBox(_)
                )
            )
        });
        text(&list)
    };
    let sub = |s: &str| format!("<m:sSub><m:e>{}</m:e><m:sub>{s}</m:sub></m:sSub>", r("H"));
    let inline_cases = [
        (sub(&plain("3, ")), "\u{1D43B}3,"),
        (sub(&plain("3,  ")), "\u{1D43B}3,"),
        (sub(&plain("3,   ")), "\u{1D43B}3,   "),
        (sub(&plain("3. ")), "\u{1D43B}3."),
        (sub(&plain("3.  ")), "\u{1D43B}3.  "),
        (sub(&nor("3,  ")), "\u{1D43B}3,  "),
        (
            sub(&format!("{}{}", plain("3,"), plain("  "))),
            "\u{1D43B}3,",
        ),
        (
            sub(&format!("{}{}", plain("3, "), plain(" "))),
            "\u{1D43B}3,",
        ),
        (
            format!("<m:box><m:e>{}</m:e></m:box>{}", r("a,  "), r("y")),
            "\u{1D44E},\u{1D466}",
        ),
        (
            format!(
                r#"<m:d><m:dPr><m:begChr m:val="("/><m:endChr m:val=""/></m:dPr><m:e>{}</m:e></m:d>{}"#,
                r("a,  "),
                r("y")
            ),
            "(\u{1D44E},\u{1D466}",
        ),
        (r("a,  "), "\u{1D44E},  "),
    ];
    for (xml, want) in inline_cases {
        assert_eq!(shown(runs(&xml)), want, "inline case {xml}");
    }
    let display_cases = [
        (
            format!(
                "<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>",
                r("a,  "),
                r("b, ")
            ),
            "\u{1D44E},\u{1D44F},",
        ),
        (r("a,  "), "\u{1D44E},  "),
    ];
    for (xml, want) in display_cases {
        assert_eq!(shown(display_runs(&xml)), want, "display case {xml}");
    }
}

#[test]
fn spaces_trailing_punctuation_before_delimiter_tokens_and_after_base_structures() {
    let r = |t: &str| format!(r#"<m:r><m:t xml:space="preserve">{t}</m:t></m:r>"#);
    let thin = super::THIN_SPACE;
    let en = super::EN_QUAD;
    let em = super::EM_QUAD;
    let delim = |inner: &str| format!("<m:d><m:e>{inner}</m:e></m:d>");
    let nor = |t: &str| {
        format!(r#"<m:r><m:rPr><m:nor/></m:rPr><m:t xml:space="preserve">{t}</m:t></m:r>"#)
    };
    let delim_cases = [
        (delim(&r("a,")), format!("(\u{1D44E},{thin})")),
        (delim(&r("a, ")), format!("(\u{1D44E},{thin})")),
        (delim(&r("a,  ")), format!("(\u{1D44E},{en})")),
        (delim(&r("a,   ")), "(\u{1D44E},   )".into()),
        (delim(&r("a;")), format!("(\u{1D44E};{thin})")),
        (delim(&r("a;  ")), "(\u{1D44E};  )".into()),
        (delim(&r("a!")), "(\u{1D44E}!)".into()),
        (delim(&nor("etc.")), "(etc.)".into()),
        (delim(&nor("a,")), "(a,)".into()),
    ];
    for (xml, want) in delim_cases {
        assert_eq!(text(&runs(&xml)), want, "delimiter case {xml}");
    }
    assert_eq!(
        text(&display_runs(&delim(&r("a,  ")))),
        format!("(\u{1D44E},{em}{em})")
    );
    let rad = |inner: &str, tail: &str| {
        format!(
            r#"<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>{inner}</m:e></m:rad>{tail}"#
        )
    };
    let strip_rad = |list: Vec<Run>| {
        let mut list = list;
        list.retain(|run| !matches!(run.content.first(), Some(Content::Radical(_))));
        text(&list)
    };
    let rad_cases = [
        (rad(&r("a,  "), ""), "\u{1D44E},"),
        (
            rad(&r("a, "), &r("\u{00D7}y")),
            "\u{1D44E},\u{00D7}\u{00A0}\u{1D466}",
        ),
    ];
    for (xml, want) in rad_cases {
        assert_eq!(strip_rad(runs(&xml)), want, "radical case {xml}");
    }
    let rad_y = runs(&rad(&r("a,  "), &r("y")));
    let end_pos = rad_y
        .iter()
        .position(|run| {
            matches!(
                run.content.first(),
                Some(Content::Radical(crate::body::RadicalMark::End))
            )
        })
        .expect("RadicalMark::End");
    assert_eq!(texts(&rad_y[..end_pos]).join(""), "\u{1D44E},");
    assert!(texts(&rad_y[end_pos + 1..]).join("").starts_with(en));
}
