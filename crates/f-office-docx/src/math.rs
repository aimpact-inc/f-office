//! Office Math (`m:oMath` and `m:oMathPara`) reader: a two-phase pipeline that first parses
//! OMML elements into typed [`atoms::ParsedEquation`] / [`atoms::MathPart`] trees with no spacing
//! decisions (Phase 1, this module), and then runs one linear spacing-and-emission pass over those
//! atoms ([`spacing`], Phase 2) to produce [`Run`]s.

use f_office_xml::enumeration::{Values, another, own};
use f_office_xml::{Document, NodeId};

use f_office_units::Length;

use crate::body::{
    BarSide, BaseBox, BorderBoxFlags, CellJustification, Content, DEFAULT_ACCENT,
    DEFAULT_GROUP_CHR, GridKind, GroupChrPlacement, LimitSide, MatrixBase, MatrixSettings,
    RowSpacing, Run, RunWrapper, ScriptMark, read_break, read_symbol_char,
};
use crate::ns::{M, W};
use crate::on_off;
use crate::props::{Alignment, FontRef, Limit, MathScript, MathStep, MathStyle, RunProps};
use crate::reader::PartReader;
use crate::warnings::Feature;

mod atoms;
mod classes;
mod spacing;

pub(crate) use atoms::ParsedEquation;
pub(crate) use classes::ordinary;
pub(crate) use spacing::{EquationChain, emit_equation};

use atoms::{
    AccentAtom, BarAtom, BorderBoxAtom, ChangeSpan, ControlStyle, DelimiterAtom, EquationKind,
    FractionAtom, FractionKind, FunctionAtom, GridAtom, GroupChrAtom, LetterStyle, LimitAtom,
    MathBoxAtom, MathItem, MathPart, MathRunAtom, NaryAtom, NaryLayout, PhantomAtom, PhantomHide,
    PreScriptAtom, RadicalAtom, ScriptAtom, ScriptChild, ScriptParts, ScriptedPart, StructureAtom,
    StructureKind, SubSupParts, math_props, run_with_props,
};
use classes::operator_class;

/// The font that Word draws equations in.
pub(crate) const MATH_FONT: &str = "Cambria Math";

/// The space on each side of a binary operator: 4/18 em, the width of the no-break space
/// (`U+00A0`) in Cambria Math (454 of 2048 font units, where 4/18 em is 455.11).
pub(crate) const OPERATOR_SPACE: char = '\u{00A0}';

/// The extra space on each side of a relation, over [`OPERATOR_SPACE`]: 1/18 em, the hair space
/// (`U+200A`, 114 units of Cambria Math where 1/18 em is 113.78), making 5/18 em in all.
pub(crate) const HAIR_SPACE: char = '\u{200A}';

/// The thin space (`U+2009`, 341 units of Cambria Math, 3/18 em) that Word puts around an n-ary
/// operator, between a function's name and its argument, around fractions, and after punctuation.
const THIN_SPACE: char = '\u{2009}';

/// The half-em en quad (`U+2000`, EN QUAD, 1/2 em) inserted in text style when a comma in a math
/// run is followed by exactly two ASCII spaces before more content.
pub(crate) const EN_QUAD: char = '\u{2000}';

/// The one-em quad (`U+2001`, EM QUAD, 1 em); two quads form the 2 em clause space inserted in
/// display style when a comma in a math run is followed by exactly two ASCII spaces before more
/// content.
pub(crate) const EM_QUAD: char = '\u{2001}';

/// The prime, which Word draws for an apostrophe of a math run that is not normal text, with
/// the glyph of its script level.
const PRIME: char = '\u{2032}';

/// The fraction slash (`U+2044`) drawn between the numerator and the denominator of a linear or
/// skewed fraction.
const FRACTION_SLASH: &str = "\u{2044}";

/// Default grouping character when `m:chr` is omitted and `m:pos="top"`: top curly bracket (`⏞`).
const DEFAULT_TOP_GROUP_CHR: char = '\u{23DE}';

/// Parses an equation (`m:oMath`) or display container (`m:oMathPara`) into a [`ParsedEquation`]
/// ready for Phase 2 spacing and emission ([`emit_equation`]).
pub(crate) fn parse(reader: &mut PartReader, node: NodeId, script: MathScript) -> ParsedEquation {
    let script = script.with_small_frac(reader.small_frac());
    let kind = if reader.doc.is(node, M, "oMath") {
        EquationKind::Inline
    } else {
        EquationKind::Container
    };
    let mut part = parse_part(reader, node, script, None, false);
    place_border_edges(&mut part);
    ParsedEquation { kind, script, part }
}

/// Reads a standalone equation (`m:oMath`) or display (`m:oMathPara`) into `runs`.
pub(crate) fn read(
    reader: &mut PartReader,
    node: NodeId,
    (script, _, _): (MathScript, bool, Option<NodeId>),
    runs: &mut Vec<Run>,
) {
    let parsed = parse(reader, node, script);
    let mut chain = EquationChain::default();
    emit_equation(&parsed, &mut chain, None, runs);
}

/// The justification of a single `m:oMathPara` (or default `centerGroup` for a bare `m:oMath`
/// or when `m:jc` is omitted).
pub(crate) fn math_para_justification(reader: &mut PartReader, node: NodeId) -> (Alignment, bool) {
    let doc = reader.doc;
    if !doc.is(node, M, "oMathPara") {
        return (Alignment::Center, true);
    }
    doc.child(node, M, "oMathParaPr")
        .and_then(|props| doc.child(props, M, "jc"))
        .and_then(|jc| reader.enumeration_in(jc, (Some(M), "val"), DISPLAY_JUSTIFICATION))
        .unwrap_or((Alignment::Center, true))
}

/// The alignment of a paragraph that holds a display of equations, whatever the paragraph's
/// own alignment: the justification of its `m:oMathPara` (`m:oMathParaPr/m:jc`) puts the
/// display at the left indent for `left` and at the right indent for `right`, and `center`,
/// `centerGroup` or no justification center it. The second element is `true` for `centerGroup`
/// (including the default when `m:jc` is omitted).
pub(crate) fn display_alignment(reader: &mut PartReader, paragraph: NodeId) -> (Alignment, bool) {
    reader
        .doc
        .child(paragraph, M, "oMathPara")
        .map_or((Alignment::Center, true), |display| {
            math_para_justification(reader, display)
        })
}

/// `ST_Jc` of OMML, the justification of a display (`m:oMathParaPr/m:jc`): left and right at
/// the indents, center centered per line, and centerGroup (the default), which centers the
/// display's widest line as a block and left-aligns all lines of the group to it.
const DISPLAY_JUSTIFICATION: &Values<(Alignment, bool)> = &Values::new(&[
    own("left", (Alignment::Start, false)),
    own("right", (Alignment::End, false)),
    own("center", (Alignment::Center, false)),
    another("centerGroup", (Alignment::Center, true)),
]);

/// Whether a paragraph's content is one or more equations (`m:oMath` or `m:oMathPara`) and
/// nothing else but non-content children ([`no_content`]).
pub fn holds_only_equations(doc: &Document, paragraph: NodeId) -> bool {
    let mut equations = 0;
    for child in doc.child_elements(paragraph) {
        if doc.is(child, M, "oMath") || doc.is(child, M, "oMathPara") {
            equations += 1;
        } else if !no_content(doc, child) {
            return false;
        }
    }
    equations > 0
}

#[derive(Clone, Copy)]
enum BreakChildKind {
    Equation {
        lead_br: bool,
        trail_br: bool,
    },
    Other {
        br_back: bool,
        br_fwd: bool,
        empty: bool,
    },
}

fn classify_break_child(doc: &Document, child: NodeId) -> BreakChildKind {
    if doc.is(child, M, "oMath") || doc.is(child, M, "oMathPara") {
        BreakChildKind::Equation {
            lead_br: equation_edge_break(doc, child, false),
            trail_br: equation_edge_break(doc, child, true),
        }
    } else {
        BreakChildKind::Other {
            br_back: has_edge_break(doc, child, true),
            br_fwd: has_edge_break(doc, child, false),
            empty: no_content(doc, child),
        }
    }
}

fn mark_clear_before(kinds: &[BreakChildKind], alone: &mut [bool], has_list: bool) {
    let mut state_before = !has_list;
    for (&kind, slot) in kinds.iter().zip(alone) {
        match kind {
            BreakChildKind::Equation { lead_br, trail_br } => {
                *slot = lead_br || state_before;
                if trail_br {
                    state_before = true;
                }
            }
            BreakChildKind::Other { br_back, empty, .. } => {
                if br_back {
                    state_before = true;
                } else if !empty {
                    state_before = false;
                }
            }
        }
    }
}

fn mark_clear_after(kinds: &[BreakChildKind], alone: &mut [bool]) {
    let mut state_after = true;
    for (&kind, slot) in kinds.iter().zip(alone).rev() {
        match kind {
            BreakChildKind::Equation { lead_br, trail_br } => {
                *slot = *slot && (trail_br || state_after);
                if lead_br {
                    state_after = true;
                }
            }
            BreakChildKind::Other { br_fwd, empty, .. } => {
                if br_fwd {
                    state_after = true;
                } else if !empty {
                    state_after = false;
                }
            }
        }
    }
}

/// Computes, in O(N) time for every direct child element of `paragraph`, whether that child is
/// an equation (`m:oMathPara` or `m:oMath`) with no non-equation content sibling in its own
/// `w:br`-delimited line segment of `paragraph` (including when the equation itself begins or
/// ends with an internal `m:r/w:br`). When `has_list` is true, an explicit `w:br` is required
/// before the equation so a list label on the paragraph's first line keeps an equation beside it
/// inline.
///
/// The returned `Vec<bool>` is indexed by direct child element position in
/// `doc.child_elements(paragraph)` (`false` for non-equation children).
pub(crate) fn alone_on_break_segments(
    doc: &Document,
    paragraph: NodeId,
    has_list: bool,
) -> Vec<bool> {
    let kinds: Vec<BreakChildKind> = doc
        .child_elements(paragraph)
        .map(|child| classify_break_child(doc, child))
        .collect();
    let mut alone = vec![false; kinds.len()];
    mark_clear_before(&kinds, &mut alone, has_list);
    mark_clear_after(&kinds, &mut alone);
    alone
}

fn has_edge_break(doc: &Document, child: NodeId, backward: bool) -> bool {
    if doc.is(child, W, "br") {
        return true;
    }
    if !doc.is(child, W, "r") {
        return false;
    }
    let mut parts = doc.child_elements(child).filter(|&c| {
        !(doc.is(c, W, "rPr")
            || doc.is(c, W, "lastRenderedPageBreak")
            || (doc.is(c, W, "t") && doc.text_content(c).is_empty()))
    });
    let edge = if backward { parts.last() } else { parts.next() };
    edge.is_some_and(|c| doc.is(c, W, "br"))
}

/// Whether `eq` (`m:oMath` or `m:oMathPara`) ends (when `trailing`) or begins (when `!trailing`)
/// with a `w:br` inside an `m:r`.
fn equation_edge_break(doc: &Document, eq: NodeId, trailing: bool) -> bool {
    let omath = if doc.is(eq, M, "oMathPara") {
        let mut children = doc.child_elements(eq).filter(|&c| doc.is(c, M, "oMath"));
        if trailing {
            children.last()
        } else {
            children.next()
        }
    } else if doc.is(eq, M, "oMath") {
        Some(eq)
    } else {
        None
    };
    let Some(omath) = omath else {
        return false;
    };
    let mut parts = doc
        .child_elements(omath)
        .filter(|&c| !doc.is(c, M, "oMathPr") && !no_content(doc, c));
    let Some(edge) = (if trailing { parts.last() } else { parts.next() }) else {
        return false;
    };
    if !doc.is(edge, M, "r") {
        return false;
    }
    let mut run_parts = doc.child_elements(edge).filter(|&c| {
        !(doc.is(c, M, "rPr")
            || doc.is(c, W, "rPr")
            || doc.is(c, W, "lastRenderedPageBreak")
            || (doc.is(c, M, "t") && doc.text_content(c).is_empty()))
    });
    let part = if trailing {
        run_parts.last()
    } else {
        run_parts.next()
    };
    part.is_some_and(|c| doc.is(c, W, "br"))
}

fn no_content(doc: &Document, child: NodeId) -> bool {
    if doc
        .attribute(child, Some(crate::ns::NOTE), "indent_del")
        .is_some()
        || doc
            .attribute(child, Some(crate::ns::NOTE), "autofit_del")
            .is_some()
    {
        return true;
    }
    let marker = doc.element(child).is_some_and(|e| {
        doc.is(child, W, e.name.local)
            && matches!(
                e.name.local,
                "pPr"
                    | "bookmarkStart"
                    | "bookmarkEnd"
                    | "commentRangeStart"
                    | "commentRangeEnd"
                    | "proofErr"
                    | "permStart"
                    | "permEnd"
                    | "moveFromRangeStart"
                    | "moveFromRangeEnd"
                    | "moveToRangeStart"
                    | "moveToRangeEnd"
                    | "customXmlMoveFromRangeStart"
                    | "customXmlMoveFromRangeEnd"
                    | "customXmlMoveToRangeStart"
                    | "customXmlMoveToRangeEnd"
            )
    });
    marker
        || (doc.is(child, W, "r")
            && doc.child_elements(child).all(|c| {
                doc.is(c, W, "rPr")
                    || doc.is(c, W, "lastRenderedPageBreak")
                    || doc.is(c, W, "br")
                    || (doc.is(c, W, "t") && doc.text_content(c).is_empty())
            }))
}

/// The structures of an equation (ECMA-376 Part 1, 22.1.2).
const STRUCTURES: [&str; 19] = [
    "acc",
    "bar",
    "borderBox",
    "box",
    "d",
    "eqArr",
    "f",
    "func",
    "groupChr",
    "limLow",
    "limUpp",
    "m",
    "nary",
    "phant",
    "rad",
    "sPre",
    "sSub",
    "sSubSup",
    "sSup",
];

/// The equation-level control size carried from the first drawing child of `m:oMath`.
#[derive(Clone, Copy)]
enum EquationSize {
    None,
    Inherited(Option<i64>),
}

fn entered(
    reader: &mut PartReader,
    (child, name, eq_size): (NodeId, &str, EquationSize),
    outer: MathScript,
) -> MathScript {
    let doc = reader.doc;
    if !STRUCTURES.contains(&name) {
        return outer;
    }
    let size = if outer.in_no_structure()
        && let EquationSize::Inherited(size) = eq_size
    {
        size
    } else {
        let settings = doc.child(child, M, &format!("{name}Pr"));
        control_size(reader, settings)
    };
    outer.in_structure(size)
}

fn equation_size(reader: &mut PartReader, node: NodeId, children: &[NodeId]) -> EquationSize {
    let doc = reader.doc;
    if !doc.is(node, M, "oMath") {
        return EquationSize::None;
    }
    let Some(first) = children.iter().copied().find(|&child| {
        let name = doc.element(child).map_or("", |e| e.name.local);
        if !doc.is(child, M, name) {
            return false;
        }
        if name == "r" {
            doc.child_elements(child)
                .any(|t| doc.is(t, M, "t") && !doc.text_content(t).is_empty())
        } else {
            STRUCTURES.contains(&name)
        }
    }) else {
        return EquationSize::None;
    };
    let name = doc.element(first).map_or("", |e| e.name.local);
    let size = if name == "r" {
        doc.child(first, W, "rPr")
            .and_then(|rpr| RunProps::read(reader, rpr).size)
    } else {
        let settings = doc.child(first, M, &format!("{name}Pr"));
        control_size(reader, settings)
    };
    EquationSize::Inherited(size)
}

// ---------------------------------------------------------------------------
// Phase 1: Pure OMML -> MathPart parser (no spacing decisions, no lookahead)
// ---------------------------------------------------------------------------

fn parse_part(
    reader: &mut PartReader,
    node: NodeId,
    outer: MathScript,
    enclosing: Option<Fences<'_>>,
    script_base: bool,
) -> MathPart {
    let outer = apply_arg_size(reader.doc, node, outer);
    let mut part = MathPart::default();
    parse_part_into(reader, node, (outer, enclosing, script_base), &mut part);
    part
}

/// Puts the edges of the run borders ([`MathItem::Edge`]) into the equation `part` and the parts
/// inside it, after the border of the equation's first item. An isolated equation inside it
/// (`m:oMath`) takes the border of its own first item.
fn place_border_edges(part: &mut MathPart) {
    let bordered = part.items.first().is_some_and(has_active_border);
    place_edges_in(part, bordered);
}

/// Puts an edge of the equation ([`MathItem::Edge`]) between two items of `part` and of each part
/// inside it where a run border that shows or frames the run starts or stops, unless the
/// equation's first item carries such a border (`bordered`). Then the run borders leave the
/// spacing as it is.
fn place_edges_in(part: &mut MathPart, bordered: bool) {
    for item in &mut part.items {
        match item {
            MathItem::Equation(equation, _) => place_border_edges(equation),
            MathItem::FallbackRow(row, _) => place_edges_in(row, bordered),
            MathItem::Structure(structure) => {
                for inner in structure.kind.parts_mut() {
                    place_edges_in(inner, bordered);
                }
            }
            _ => {}
        }
    }
    if bordered {
        return;
    }
    let mut before: Option<bool> = None;
    for item in std::mem::take(&mut part.items) {
        let border = has_active_border(&item);
        if before.is_some_and(|before| before != border) {
            part.items.push(MathItem::Edge);
        }
        before = Some(border);
        part.items.push(item);
    }
}

/// Whether `item` carries an active run border: a run's own or a structure's control properties'
/// (`m:ctrlPr`).
fn has_active_border(item: &MathItem) -> bool {
    let props = match item {
        MathItem::MathRun(run) => &run.props,
        MathItem::NormalRun(run) => &run.props,
        MathItem::Structure(structure) => &structure.control.props,
        _ => return false,
    };
    props.is_bordered() == Some(true)
}

/// Applies negative `<m:argPr><m:argSz m:val="..."/>` script-level reductions on an OMML argument.
fn apply_arg_size(doc: &Document, node: NodeId, script: MathScript) -> MathScript {
    let drop = doc
        .child(node, M, "argPr")
        .and_then(|props| doc.child(props, M, "argSz"))
        .and_then(|sz| doc.attribute(sz, Some(M), "val"))
        .and_then(|val| val.parse::<i32>().ok())
        .filter(|&val| val < 0)
        .and_then(|val| u8::try_from(-val).ok())
        .map_or(0, |drop| drop.min(2));
    if drop > 0 {
        script.with_arg_sz_drop(drop)
    } else {
        script
    }
}

fn parse_part_into(
    reader: &mut PartReader,
    node: NodeId,
    (outer, enclosing, script_base): (MathScript, Option<Fences<'_>>, bool),
    part: &mut MathPart,
) {
    let doc = reader.doc;
    let children: Vec<NodeId> = doc.child_elements(node).collect();
    let eq_size = if outer.in_no_structure() {
        equation_size(reader, node, &children)
    } else {
        EquationSize::None
    };
    for (index, &child) in children.iter().enumerate() {
        let local = doc.element(child).map_or("", |e| e.name.local);
        if !doc.is(child, M, local) {
            parse_outside_math(reader, child, outer, part);
            continue;
        }
        let script = entered(reader, (child, local, eq_size), outer);
        parse_math_child(
            reader,
            (&children, index, child, local),
            (script, enclosing, script_base),
            part,
        );
    }
}

fn parse_math_child(
    reader: &mut PartReader,
    (children, index, child, name): (&[NodeId], usize, NodeId, &str),
    (script, enclosing, script_base): (MathScript, Option<Fences<'_>>, bool),
    part: &mut MathPart,
) {
    match name {
        "r" => parse_run(reader, child, script, script_base && index == 0, part),
        // Multiple `m:oMath` children of `m:oMathPara` flow inline unless an explicit `<w:br/>`
        // inside an `<m:r>` breaks the line.
        "oMath" => {
            let eq = parse_part(reader, child, script, None, false);
            part.items.push(MathItem::Equation(Box::new(eq), script));
        }
        name if name.ends_with("Pr") => {}
        _ => {
            if let Some(structure) =
                parse_structure(reader, (children, index, child, name), (script, enclosing))
            {
                part.items.push(MathItem::Structure(Box::new(structure)));
            } else {
                warn_of_a_row(reader, name);
                let row = parse_part(reader, child, script, None, false);
                part.items
                    .push(MathItem::FallbackRow(Box::new(row), script));
            }
        }
    }
}

fn parse_structure(
    reader: &mut PartReader,
    (children, index, child, name): (&[NodeId], usize, NodeId, &str),
    (script, enclosing): (MathScript, Option<Fences<'_>>),
) -> Option<StructureAtom> {
    let doc = reader.doc;
    match name {
        "sSup" | "sSub" => Some(parse_script_structure(reader, child, name, script)),
        "sSubSup" => Some(parse_sub_superscript(reader, child, script)),
        "sPre" => Some(parse_pre_scripts(reader, child, script)),
        "f" => Some(parse_fraction(reader, child, script)),
        "m" => Some(parse_matrix(reader, child, script)),
        "eqArr" => Some(parse_equation_array(reader, child, script)),
        "d" => {
            let nested = enclosing.is_some_and(|outer| beside_same(doc, (children, index), outer));
            Some(parse_delimiter(reader, child, nested, script))
        }
        "nary" => Some(parse_nary(reader, child, script)),
        "func" => Some(parse_function(reader, child, script)),
        "phant" => Some(parse_phantom(reader, child, script)),
        "rad" => Some(parse_radical(reader, child, script)),
        "acc" => Some(parse_accent(reader, child, script)),
        "bar" => Some(parse_bar(reader, child, script)),
        "borderBox" => Some(parse_border_box(reader, child, script)),
        "groupChr" => Some(parse_group_chr(reader, child, script)),
        "limLow" => Some(parse_limit(reader, child, LimitSide::Lower, script)),
        "limUpp" => Some(parse_limit(reader, child, LimitSide::Upper, script)),
        "box" => Some(parse_math_box(reader, child, script)),
        _ => None,
    }
}

fn parse_outside_math(
    reader: &mut PartReader,
    node: NodeId,
    script: MathScript,
    part: &mut MathPart,
) {
    let doc = reader.doc;
    let local = doc.element(node).map_or("", |e| e.name.local);
    let in_w = doc.is(node, W, local);
    match RunWrapper::of(local) {
        Some(wrapper) if in_w => {
            let start = part.items.len();
            parse_part_into(reader, node, (script, None, false), part);
            let end = part.items.len();
            if let RunWrapper::Change(change) = wrapper
                && end > start
            {
                let author = doc.attribute(node, Some(W), "author").unwrap_or("");
                part.changes.push(ChangeSpan {
                    start,
                    end,
                    mark: reader.change_mark(change, author),
                });
            }
        }
        _ if (in_w && draws_nothing(local)) || doc.children(node).is_empty() => {}
        _ => reader.feature_not_supported(Feature::MathElement),
    }
}

fn draws_nothing(local: &str) -> bool {
    matches!(
        local,
        "sdtPr" | "sdtEndPr" | "customXmlPr" | "smartTagPr" | "proofErr" | "permStart" | "permEnd"
    ) || ["Start", "End"].iter().any(|end| {
        local
            .strip_suffix(end)
            .is_some_and(|start| start == "bookmark" || start.ends_with("Range"))
    })
}

fn warn_of_a_row(reader: &mut PartReader, name: &str) {
    if STRUCTURES.contains(&name) {
        reader.feature_not_supported(Feature::MathStructure);
    }
}

enum MathRunPart {
    Text(String),
    Break(Content),
    Symbol(char, Option<String>),
}

fn read_math_run_parts(reader: &mut PartReader, node: NodeId) -> Vec<MathRunPart> {
    let doc = reader.doc;
    let mut parts: Vec<MathRunPart> = Vec::new();
    for child in doc.child_elements(node) {
        if doc.is(child, M, "t") {
            let chunk = doc.text_content(child);
            if chunk.is_empty() {
                continue;
            }
            if let Some(MathRunPart::Text(prev)) = parts.last_mut() {
                prev.push_str(&chunk);
            } else {
                parts.push(MathRunPart::Text(chunk));
            }
        } else if doc.is(child, W, "br") {
            parts.push(MathRunPart::Break(read_break(reader, child)));
        } else if doc.is(child, W, "cr") {
            parts.push(MathRunPart::Break(Content::LineBreak));
        } else if doc.is(child, W, "sym")
            && let Some((ch, font)) = read_symbol_char(reader, child)
        {
            parts.push(MathRunPart::Symbol(ch, font));
        }
    }
    parts
}

fn parse_run(
    reader: &mut PartReader,
    node: NodeId,
    script: MathScript,
    unary_leading_sign: bool,
    part: &mut MathPart,
) {
    let parts = read_math_run_parts(reader, node);
    if parts.is_empty() {
        return;
    }
    let doc = reader.doc;
    let math = doc.child(node, M, "rPr");
    let normal = math.and_then(|p| doc.child(p, M, "nor")).is_some();
    let style = math
        .and_then(|p| doc.child(p, M, "sty"))
        .and_then(|s| reader.enumeration_or(s, (Some(M), "val"), LETTER_STYLE, "p"))
        .unwrap_or(LetterStyle::Italic);
    let mut props = doc
        .child(node, W, "rPr")
        .map_or_default(|rpr| RunProps::read(reader, rpr));
    if normal {
        props.math = Some(false);
    } else {
        apply_math_run_font(&mut props, style);
    }
    if script.is_scaled() {
        props.math_script = Some(script.without_outermost());
    }
    for (idx, piece) in parts.into_iter().enumerate() {
        match piece {
            MathRunPart::Break(br) => {
                part.items
                    .push(MathItem::Break(Box::new(run_with_props(props.clone(), br))));
            }
            MathRunPart::Symbol(ch, font) => {
                let mut sym_props = props.clone();
                sym_props.math = Some(true);
                sym_props.italic = None;
                if let Some(font) = font {
                    let font = Some(FontRef::Name(font));
                    sym_props.font_ascii.clone_from(&font);
                    sym_props.font_hansi = font;
                }
                part.items.push(MathItem::NormalRun(Box::new(run_with_props(
                    sym_props,
                    Content::Text(ch.to_string()),
                ))));
            }
            MathRunPart::Text(text) if normal => {
                part.items.push(MathItem::NormalRun(Box::new(run_with_props(
                    props.clone(),
                    Content::Text(text),
                ))));
            }
            MathRunPart::Text(text) => {
                part.items.push(MathItem::MathRun(Box::new(MathRunAtom {
                    text,
                    style,
                    props: props.clone(),
                    script,
                    unary_leading_sign: unary_leading_sign && idx == 0,
                })));
            }
        }
    }
}

fn make_control(
    reader: &mut PartReader,
    settings: Option<NodeId>,
    script: MathScript,
) -> ControlStyle {
    ControlStyle {
        props: control_props(reader, settings, script),
        script,
    }
}

fn flag(doc: &Document, props: Option<NodeId>, name: &str) -> Option<bool> {
    let setting = props.and_then(|p| doc.child(p, M, name))?;
    Some(on_off::element(doc, setting, M))
}

fn parse_math_box(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let props = doc.child(node, M, "boxPr");
    let op_emu = flag(doc, props, "opEmu").unwrap_or(false);
    let diff = flag(doc, props, "diff").unwrap_or(false);
    if props.and_then(|p| doc.child(p, M, "brk")).is_some() {
        reader.feature_not_supported(Feature::MathStructure);
    }
    let control = make_control(reader, props, script);
    let content = parse_part(reader, node, script, None, false);
    StructureAtom {
        control,
        kind: StructureKind::MathBox(MathBoxAtom {
            op_emu,
            diff,
            content,
        }),
    }
}

fn parse_border_box(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "borderBoxPr");
    let flags = border_box_flags(doc, settings);
    let control = make_control(reader, settings, script);
    let content = doc
        .child(node, M, "e")
        .map(|c| parse_part(reader, c, script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::BorderBox(BorderBoxAtom { flags, content }),
    }
}

fn border_box_flags(doc: &Document, settings: Option<NodeId>) -> BorderBoxFlags {
    let on = |name: &str| flag(doc, settings, name).unwrap_or(false);
    let mut flags = BorderBoxFlags::EMPTY;
    for (name, bit) in [
        ("hideTop", BorderBoxFlags::TOP),
        ("hideBot", BorderBoxFlags::BOTTOM),
        ("hideLeft", BorderBoxFlags::LEFT),
        ("hideRight", BorderBoxFlags::RIGHT),
    ] {
        if !on(name) {
            flags = flags.with(bit);
        }
    }
    for (name, bit) in [
        ("strikeH", BorderBoxFlags::STRIKE_H),
        ("strikeV", BorderBoxFlags::STRIKE_V),
        ("strikeBLTR", BorderBoxFlags::STRIKE_BLTR),
        ("strikeTLBR", BorderBoxFlags::STRIKE_TLBR),
    ] {
        if on(name) {
            flags = flags.with(bit);
        }
    }
    flags
}

fn parse_function(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "funcPr");
    let control = make_control(reader, settings, script);
    let name = doc
        .child(node, M, "fName")
        .map(|n| parse_part(reader, n, script, None, false));
    let argument = doc
        .child(node, M, "e")
        .map(|a| parse_part(reader, a, script, None, true));
    StructureAtom {
        control,
        kind: StructureKind::Function(FunctionAtom { name, argument }),
    }
}

fn parse_phantom(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let content = doc
        .child(node, M, "e")
        .map(|c| parse_part(reader, c, script, None, false));
    let props = doc.child(node, M, "phantPr");
    let hide = if flag(doc, props, "show").unwrap_or(true) {
        PhantomHide::Shown
    } else if flag(doc, props, "zeroWid").unwrap_or(false) {
        PhantomHide::ZeroWidth
    } else {
        PhantomHide::Phantom
    };
    StructureAtom {
        control: ControlStyle {
            props: math_props(script),
            script,
        },
        kind: StructureKind::Phantom(PhantomAtom { content, hide }),
    }
}

fn parse_radical(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "radPr");
    let has_degree = !flag(doc, settings, "degHide").unwrap_or(false);
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let degree_script = step(MathStep::Degree);
    let degree = if has_degree {
        doc.child(node, M, "deg")
            .map(|d| parse_part(reader, d, degree_script, None, false))
    } else {
        None
    };
    let element_script = script.cramped();
    let element = doc
        .child(node, M, "e")
        .map(|e| parse_part(reader, e, element_script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::Radical(RadicalAtom {
            has_degree,
            degree,
            degree_script,
            element,
            element_script,
        }),
    }
}

fn parse_accent(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "accPr");
    let character = settings
        .and_then(|props| doc.child(props, M, "chr"))
        .map_or_else(
            || DEFAULT_ACCENT.to_string(),
            |chr| doc.attribute(chr, Some(M), "val").unwrap_or("").to_owned(),
        );
    let control = make_control(reader, settings, script);
    let base_script = if character.is_empty() {
        script
    } else {
        script.cramped()
    };
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, base_script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::Accent(AccentAtom {
            character,
            base,
            base_script,
        }),
    }
}

fn parse_delimiter(
    reader: &mut PartReader,
    node: NodeId,
    nested: bool,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let props = doc.child(node, M, "dPr");
    let character = |name: &str, default: &str| -> String {
        props
            .and_then(|p| doc.child(p, M, name))
            .and_then(|c| doc.attribute(c, Some(M), "val"))
            .unwrap_or(default)
            .to_owned()
    };
    let (open, separator, close) = (
        character("begChr", "("),
        character("sepChr", "|"),
        character("endChr", ")"),
    );
    let element_nodes: Vec<NodeId> = doc
        .child_elements(node)
        .filter(|n| doc.is(*n, M, "e"))
        .collect();
    let elem_script = if element_nodes.len() > 1 {
        script.in_text_style()
    } else {
        script
    };
    // Elements in a larger style than the delimiter's characters, such as elements in text
    // style around characters in script style, are taller than a line at the characters' size,
    // so the delimiter grows around them.
    let larger = elem_script.style().script_level() != script.style().script_level();
    let base = !flag(doc, props, "grow").unwrap_or(true)
        || (!larger && element_nodes.iter().all(|&e| line_high(doc, e)) && !nests(doc, node));
    let enclosing = (!base).then(|| fences(doc, node));
    let control = make_control(reader, props, script);
    let elements = element_nodes
        .into_iter()
        .map(|e| parse_part(reader, e, elem_script, enclosing, false))
        .collect();
    StructureAtom {
        control,
        kind: StructureKind::Delimiter(DelimiterAtom {
            open,
            separator,
            close,
            base,
            nested,
            elem_script,
            elements,
        }),
    }
}

type Fences<'a> = (&'a str, &'a str);

fn fences(doc: &Document, node: NodeId) -> Fences<'_> {
    let character = |name: &str, default: &'static str| {
        doc.child(node, M, "dPr")
            .and_then(|props| doc.child(props, M, name))
            .and_then(|c| doc.attribute(c, Some(M), "val"))
            .unwrap_or(default)
    };
    (character("begChr", "("), character("endChr", ")"))
}

fn nests(doc: &Document, node: NodeId) -> bool {
    let outer = fences(doc, node);
    doc.child_elements(node)
        .filter(|n| doc.is(*n, M, "e"))
        .any(|e| {
            let children: Vec<NodeId> = doc.child_elements(e).collect();
            children.iter().enumerate().any(|(index, &child)| {
                doc.is(child, M, "d") && beside_same(doc, (&children, index), outer)
            })
        })
}

fn beside_same(doc: &Document, (children, index): (&[NodeId], usize), outer: Fences) -> bool {
    let Some(&node) = children.get(index) else {
        return false;
    };
    let inner = fences(doc, node);
    let properties = |nodes: &[NodeId]| {
        nodes
            .iter()
            .all(|&n| doc.element(n).is_some_and(|e| e.name.local.ends_with("Pr")))
    };
    (!outer.0.is_empty() && inner.0 == outer.0 && properties(children.get(..index).unwrap_or(&[])))
        || (!outer.1.is_empty()
            && inner.1 == outer.1
            && properties(children.get(index + 1..).unwrap_or(&[])))
}

fn line_high(doc: &Document, node: NodeId) -> bool {
    doc.child_elements(node).all(|child| {
        let name = doc.element(child).map_or("", |e| e.name.local);
        if !doc.is(child, M, name) || name == "r" || name.ends_with("Pr") {
            return true;
        }
        matches!(name, "d" | "func" | "e" | "fName")
            && line_high(doc, child)
            && !(name == "d" && nests(doc, child))
    })
}

fn parse_nary(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let props = doc.child(node, M, "naryPr");
    let operator = props
        .and_then(|p| doc.child(p, M, "chr"))
        .and_then(|c| doc.attribute(c, Some(M), "val"))
        .unwrap_or("\u{222B}")
        .to_owned();
    let limit = |hide: &str, name: &str| {
        doc.child(node, M, name)
            .filter(|_| !flag(doc, props, hide).unwrap_or(false))
    };
    let (lower_node, upper_node) = (limit("subHide", "sub"), limit("supHide", "sup"));
    let element_node = doc.child(node, M, "e");
    let grows = element_node.is_some() && flag(doc, props, "grow").unwrap_or(false);
    let outermost = script.style() == MathStyle::Display;
    let bare = lower_node.is_none() && upper_node.is_none();
    let und_ovr = outermost && !bare && over_and_under(reader, props, &operator);
    let layout = if outermost && bare {
        NaryLayout::DisplayBare
    } else if und_ovr {
        NaryLayout::DisplayOverUnder
    } else if outermost {
        NaryLayout::DisplayBeside
    } else {
        NaryLayout::Inline {
            drops: integral(&operator),
        }
    };
    let control = make_control(reader, props, script);
    let step = steps_in(reader, props, script);
    let (lower_script, upper_script) = nary_limit_scripts(
        &step,
        &operator,
        (
            outermost,
            und_ovr,
            lower_node.is_some() && upper_node.is_some(),
        ),
    );
    let sub = lower_node.map(|n| ScriptedPart {
        part: parse_part(reader, n, lower_script, None, false),
        script: lower_script,
    });
    let sup = upper_node.map(|n| ScriptedPart {
        part: parse_part(reader, n, upper_script, None, false),
        script: upper_script,
    });
    let element = element_node.map(|e| parse_part(reader, e, script, None, true));
    StructureAtom {
        control,
        kind: StructureKind::Nary(NaryAtom {
            operator,
            sub,
            sup,
            element,
            grows,
            layout,
        }),
    }
}

fn nary_limit_scripts(
    step: &impl Fn(MathStep) -> MathScript,
    operator: &str,
    (outermost, und_ovr, stacked): (bool, bool, bool),
) -> (MathScript, MathScript) {
    if und_ovr {
        let limit = Limit {
            operator: operator.chars().next().unwrap_or('\u{2211}'),
            beside: false,
        };
        (
            step(MathStep::LowerLimit(limit)),
            step(MathStep::UpperLimit(limit)),
        )
    } else if outermost {
        let limit = Limit {
            operator: operator.chars().next().unwrap_or('\u{222B}'),
            beside: true,
        };
        (
            step(MathStep::LowerLimit(limit)),
            step(MathStep::UpperLimit(limit)),
        )
    } else {
        let upper = if stacked {
            MathStep::SuperscriptBesideSubscript
        } else {
            MathStep::Superscript
        };
        (step(MathStep::Subscript), step(upper))
    }
}

fn over_and_under(reader: &mut PartReader, props: Option<NodeId>, operator: &str) -> bool {
    let doc = reader.doc;
    let location = props
        .and_then(|p| doc.child(p, M, "limLoc"))
        .and_then(|l| reader.enumeration_or(l, (Some(M), "val"), LIMIT_LOCATION, "subSup"));
    match location {
        Some(over) => over,
        None => !integral(operator),
    }
}

fn integral(operator: &str) -> bool {
    operator
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '\u{222B}'..='\u{2233}' | '\u{2A0B}'..='\u{2A1C}'))
}

const LIMIT_LOCATION: &Values<bool> = &Values::new(&[own("undOvr", true), own("subSup", false)]);

const FRACTION_KIND: &Values<FractionKind> = &Values::new(&[
    own("bar", FractionKind::Bar),
    own("skw", FractionKind::Skewed),
    own("lin", FractionKind::Linear),
    own("noBar", FractionKind::NoBar),
]);

fn parse_fraction(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "fPr");
    let kind = settings
        .and_then(|p| doc.child(p, M, "type"))
        .and_then(|t| reader.enumeration_or(t, (Some(M), "val"), FRACTION_KIND, "lin"))
        .unwrap_or(FractionKind::Bar);
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let (num_script, den_script) = match kind {
        FractionKind::Bar => (step(MathStep::Numerator), step(MathStep::Denominator)),
        FractionKind::NoBar => (step(MathStep::StackTop), step(MathStep::StackBottom)),
        FractionKind::Linear => (script, script),
        FractionKind::Skewed => (script, script.cramped()),
    };
    let num = doc
        .child(node, M, "num")
        .map(|n| parse_part(reader, n, num_script, None, false));
    let den = doc
        .child(node, M, "den")
        .map(|d| parse_part(reader, d, den_script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::Fraction(FractionAtom {
            kind,
            num,
            den,
            num_script,
            den_script,
        }),
    }
}

const BAR_SIDE: &Values<BarSide> =
    &Values::new(&[own("top", BarSide::Top), own("bot", BarSide::Bottom)]);

fn parse_bar(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "barPr");
    let side = settings
        .and_then(|props| doc.child(props, M, "pos"))
        .and_then(|pos| reader.enumeration_in(pos, (Some(M), "val"), BAR_SIDE))
        .unwrap_or_default();
    let control = make_control(reader, settings, script);
    let base_script = match side {
        BarSide::Top => script.cramped(),
        BarSide::Bottom => script,
    };
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, base_script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::Bar(BarAtom {
            side,
            base,
            base_script,
        }),
    }
}

fn group_chr_placement(reader: &mut PartReader, settings: Option<NodeId>) -> GroupChrPlacement {
    let doc = reader.doc;
    let position = settings
        .and_then(|props| doc.child(props, M, "pos"))
        .and_then(|pos| reader.enumeration_in(pos, (Some(M), "val"), BAR_SIDE))
        .unwrap_or(BarSide::Bottom);
    let vertical_align = settings
        .and_then(|props| doc.child(props, M, "vertJc"))
        .and_then(|jc| reader.enumeration_in(jc, (Some(M), "val"), BAR_SIDE))
        .unwrap_or(BarSide::Top);
    GroupChrPlacement {
        position,
        vertical_align,
    }
}

const fn default_group_chr(position: BarSide) -> char {
    match position {
        BarSide::Bottom => DEFAULT_GROUP_CHR,
        BarSide::Top => DEFAULT_TOP_GROUP_CHR,
    }
}

fn parse_group_chr(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "groupChrPr");
    let placement = group_chr_placement(reader, settings);
    let mut character = settings
        .and_then(|props| doc.child(props, M, "chr"))
        .map_or_else(
            || default_group_chr(placement.position).to_string(),
            |chr| doc.attribute(chr, Some(M), "val").unwrap_or("").to_owned(),
        );
    if placement.position == BarSide::Top && character == "\u{23DF}" {
        character = DEFAULT_TOP_GROUP_CHR.to_string();
    }
    let chr_on_baseline = placement.position == placement.vertical_align;
    let single_op = if chr_on_baseline {
        single_operator_char(&character)
    } else {
        None
    };
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let base_script = if chr_on_baseline && !character.is_empty() {
        step(MathStep::Limit {
            lower: placement.position == BarSide::Top,
        })
    } else {
        script
    };
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, base_script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::GroupChr(GroupChrAtom {
            placement,
            character,
            single_op,
            base,
            base_script,
        }),
    }
}

fn single_operator_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let ch = shown(chars.next()?);
    if chars.next().is_some() {
        return None;
    }
    operator_class(ch).map(|_| ch)
}

fn parse_limit(
    reader: &mut PartReader,
    node: NodeId,
    side: LimitSide,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let props_name = match side {
        LimitSide::Lower => "limLowPr",
        LimitSide::Upper => "limUppPr",
    };
    let settings = doc.child(node, M, props_name);
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, script, None, false));
    let lim = doc.child(node, M, "lim").map(|l| {
        let lim_script = step(MathStep::Limit {
            lower: side == LimitSide::Lower,
        });
        (parse_part(reader, l, lim_script, None, false), lim_script)
    });
    StructureAtom {
        control,
        kind: StructureKind::Limit(LimitAtom { side, base, lim }),
    }
}

const MATRIX_BASE: &Values<MatrixBase> = &Values::new(&[
    own("top", MatrixBase::Top),
    own("center", MatrixBase::Center),
    own("bot", MatrixBase::Bottom),
]);

const CELL_JUSTIFICATION: &Values<CellJustification> = &Values::new(&[
    own("left", CellJustification::Left),
    own("center", CellJustification::Center),
    own("right", CellJustification::Right),
    another("inside", CellJustification::Center),
    another("outside", CellJustification::Center),
]);

fn parse_matrix(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings_node = doc.child(node, M, "mPr");
    let columns = column_justifications(reader, settings_node);
    let control = make_control(reader, settings_node, script);
    let settings = matrix_settings(reader, settings_node);
    let row_nodes: Vec<Vec<(CellJustification, NodeId)>> = doc
        .child_elements(node)
        .filter(|n| doc.is(*n, M, "mr"))
        .map(|row| {
            doc.child_elements(row)
                .filter(|n| doc.is(*n, M, "e"))
                .enumerate()
                .map(|(column, cell)| (columns.get(column).copied().unwrap_or_default(), cell))
                .collect()
        })
        .collect();
    let rows = row_nodes
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|(jc, cell)| (jc, parse_part(reader, cell, script, None, false)))
                .collect()
        })
        .collect();
    StructureAtom {
        control,
        kind: StructureKind::Grid(GridAtom {
            settings,
            placeholder_empty: true,
            aligned: false,
            rows,
        }),
    }
}

fn parse_equation_array(
    reader: &mut PartReader,
    node: NodeId,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let settings_node = doc.child(node, M, "eqArrPr");
    let row_nodes: Vec<NodeId> = doc
        .child_elements(node)
        .filter(|n| doc.is(*n, M, "e"))
        .collect();
    let aligned = row_nodes.iter().any(|&row| has_alignment_amp(doc, row));
    let control = make_control(reader, settings_node, script);
    let mut settings = matrix_settings(reader, settings_node);
    settings.kind = GridKind::EquationArray;
    settings.aligned = aligned;
    let jc = if aligned {
        CellJustification::Right
    } else {
        CellJustification::Center
    };
    let rows = row_nodes
        .into_iter()
        .map(|row| vec![(jc, parse_part(reader, row, script, None, false))])
        .collect();
    StructureAtom {
        control,
        kind: StructureKind::Grid(GridAtom {
            settings,
            placeholder_empty: false,
            aligned,
            rows,
        }),
    }
}

fn is_normal_run(doc: &Document, run: NodeId) -> bool {
    doc.child(run, M, "rPr")
        .and_then(|p| doc.child(p, M, "nor"))
        .is_some()
}

fn has_alignment_amp(doc: &Document, row: NodeId) -> bool {
    doc.child_elements(row)
        .filter(|&n| doc.is(n, M, "r") && !is_normal_run(doc, n))
        .flat_map(|r| doc.child_elements(r))
        .filter(|&t| doc.is(t, M, "t"))
        .any(|t| doc.text_content(t).contains('&'))
}

#[derive(Clone, Copy)]
enum RowRule {
    Single,
    OneAndAHalf,
    Double,
    Exactly,
    HalfLines,
}

const ROW_RULES: [RowRule; 5] = [
    RowRule::Single,
    RowRule::OneAndAHalf,
    RowRule::Double,
    RowRule::Exactly,
    RowRule::HalfLines,
];

fn matrix_settings(reader: &mut PartReader, settings: Option<NodeId>) -> MatrixSettings {
    let doc = reader.doc;
    let setting = |name: &str| settings.and_then(|p| doc.child(p, M, name));
    let base = setting("baseJc")
        .and_then(|n| reader.enumeration_in(n, (Some(M), "val"), MATRIX_BASE))
        .unwrap_or_default();
    let number = |reader: &mut PartReader, name: &str| {
        setting(name)
            .and_then(|n| reader.or_missing_in(n, (Some(M), "val"), crate::numbers::decimal))
    };
    let distance = number(reader, "rSp").unwrap_or(0).max(0);
    let rule = number(reader, "rSpRule")
        .and_then(|value| usize::try_from(value).ok())
        .and_then(|value| ROW_RULES.get(value));
    let rows = match rule {
        Some(RowRule::OneAndAHalf) => RowSpacing::OneAndAHalf,
        Some(RowRule::Double) => RowSpacing::Double,
        Some(RowRule::Exactly) => {
            Length::from_twips(distance).map_or(RowSpacing::Single, RowSpacing::Exactly)
        }
        Some(RowRule::HalfLines) => RowSpacing::HalfLines(distance),
        Some(RowRule::Single) | None => RowSpacing::Single,
    };
    let column_width = number(reader, "cSp")
        .and_then(|twips| Length::from_twips(twips.max(0)))
        .unwrap_or(Length::ZERO);
    MatrixSettings {
        kind: GridKind::Matrix,
        base,
        rows,
        column_width,
        aligned: false,
    }
}

fn column_justifications(
    reader: &mut PartReader,
    settings: Option<NodeId>,
) -> Vec<CellJustification> {
    let doc = reader.doc;
    let Some(columns) = settings.and_then(|p| doc.child(p, M, "mcs")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for column in doc.child_elements(columns).filter(|n| doc.is(*n, M, "mc")) {
        let props = doc.child(column, M, "mcPr");
        let setting = |name: &str| props.and_then(|p| doc.child(p, M, name));
        let count = setting("count")
            .and_then(|n| reader.or_missing_in(n, (Some(M), "val"), crate::numbers::decimal))
            .unwrap_or(1)
            .clamp(1, crate::params::MATH_MATRIX_COLUMNS);
        let justification = setting("mcJc")
            .and_then(|n| reader.enumeration_in(n, (Some(M), "val"), CELL_JUSTIFICATION))
            .unwrap_or_default();
        let count = usize::try_from(count).unwrap_or(1);
        out.extend(std::iter::repeat_n(justification, count));
    }
    out
}

fn parse_sub_superscript(
    reader: &mut PartReader,
    node: NodeId,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "sSubSupPr");
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let start = box_start(doc, node);
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, script, None, true));
    let lower_node = doc.child(node, M, "sub");
    let upper_node = doc.child(node, M, "sup");
    let stacked = lower_node.is_some() && upper_node.is_some();
    let sub = lower_node.map(|n| {
        let s = step(MathStep::Subscript);
        ScriptedPart {
            part: parse_part(reader, n, s, None, false),
            script: s,
        }
    });
    let upper = if stacked {
        MathStep::SuperscriptBesideSubscript
    } else {
        MathStep::Superscript
    };
    let sup = upper_node.map(|n| {
        let s = step(upper);
        ScriptedPart {
            part: parse_part(reader, n, s, None, false),
            script: s,
        }
    });
    StructureAtom {
        control,
        kind: StructureKind::Script(ScriptAtom {
            box_start: start,
            parts: ScriptParts::SubSup(Box::new(SubSupParts { base, sub, sup })),
        }),
    }
}

fn parse_script_structure(
    reader: &mut PartReader,
    node: NodeId,
    local: &str,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, &format!("{local}Pr"));
    let upper = if doc.child(node, M, "sub").is_some() {
        MathStep::SuperscriptBesideSubscript
    } else {
        MathStep::Superscript
    };
    let size = control_size(reader, settings);
    let start = box_start(doc, node);
    let control = make_control(reader, settings, script);
    let mut children = Vec::new();
    for child in doc.child_elements(node) {
        if doc.is(child, M, "sup") {
            let s = script.inside(upper, size);
            children.push(ScriptChild::Sup(
                parse_part(reader, child, s, None, false),
                s,
            ));
        } else if doc.is(child, M, "sub") {
            let s = script.inside(MathStep::Subscript, size);
            children.push(ScriptChild::Sub(
                parse_part(reader, child, s, None, false),
                s,
            ));
        } else if doc.is(child, M, "e") {
            children.push(ScriptChild::Base(parse_part(
                reader, child, script, None, true,
            )));
        }
    }
    StructureAtom {
        control,
        kind: StructureKind::Script(ScriptAtom {
            box_start: start,
            parts: ScriptParts::Single(children),
        }),
    }
}

fn parse_pre_scripts(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "sPrePr");
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let (boxed, delimited) = match box_start(doc, node) {
        Some(ScriptMark::BoxStart(BaseBox::Structure)) => (true, false),
        Some(ScriptMark::BoxStart(BaseBox::Delimited)) => (true, true),
        _ => (false, false),
    };
    let lower_script = step(MathStep::Subscript);
    let upper_script = step(MathStep::SuperscriptBesideSubscript);
    let sub = doc
        .child(node, M, "sub")
        .map(|n| parse_part(reader, n, lower_script, None, false));
    let sup = doc
        .child(node, M, "sup")
        .map(|n| parse_part(reader, n, upper_script, None, false));
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, script, None, true));
    StructureAtom {
        control,
        kind: StructureKind::PreScript(PreScriptAtom {
            boxed,
            delimited,
            sub,
            sub_script: lower_script,
            sup,
            sup_script: upper_script,
            base,
        }),
    }
}

/// The start of the base (`m:e`) of the script structure `node` when the base is a box, or may
/// be one ([`BaseBox`]): when it holds a structure that is a box, or ends in delimiters or in a
/// run of normal text.
fn box_start(doc: &Document, node: NodeId) -> Option<ScriptMark> {
    let base = doc.child(node, M, "e")?;
    let structures: Vec<(&str, NodeId)> = doc
        .child_elements(base)
        .filter_map(|child| {
            let name = doc.element(child).map_or("", |e| e.name.local);
            (doc.is(child, M, name) && !name.ends_with("Pr")).then_some((name, child))
        })
        .collect();
    let boxes = |&(name, child): &(&str, NodeId)| match name {
        "rad" | "f" | "sSub" | "sSup" | "sSubSup" | "sPre" => true,
        "bar" => overbar(doc, child),
        _ => false,
    };
    let kind = if structures.iter().any(boxes) {
        BaseBox::Structure
    } else {
        match structures.last() {
            Some(&("d", _)) => BaseBox::Delimited,
            Some(&("r", run)) if is_normal_run(doc, run) => BaseBox::NormalText,
            _ => return None,
        }
    };
    Some(ScriptMark::BoxStart(kind))
}

fn overbar(doc: &Document, node: NodeId) -> bool {
    doc.child(node, M, "barPr")
        .and_then(|props| doc.child(props, M, "pos"))
        .and_then(|pos| doc.attribute(pos, Some(M), "val"))
        == Some("top")
}

fn control_size(reader: &mut PartReader, settings: Option<NodeId>) -> Option<i64> {
    let doc = reader.doc;
    settings
        .and_then(|p| doc.child(p, M, "ctrlPr"))
        .and_then(|c| doc.child(c, W, "rPr"))
        .and_then(|rpr| RunProps::read(reader, rpr).size)
}

fn steps_in(
    reader: &mut PartReader,
    settings: Option<NodeId>,
    script: MathScript,
) -> impl Fn(MathStep) -> MathScript + use<> {
    let size = control_size(reader, settings);
    move |step| script.inside(step, size)
}

fn control_props(
    reader: &mut PartReader,
    settings: Option<NodeId>,
    script: MathScript,
) -> RunProps {
    let doc = reader.doc;
    let mut props = settings
        .and_then(|p| doc.child(p, M, "ctrlPr"))
        .and_then(|c| doc.child(c, W, "rPr"))
        .map_or_default(|rpr| RunProps::read(reader, rpr));
    if !script.in_no_structure() {
        props.size = script.outermost_size();
    }
    props.apply(&math_props(script));
    props
}

fn apply_math_run_font(props: &mut RunProps, style: LetterStyle) {
    let default = || FontRef::Name(MATH_FONT.to_owned());
    let own_other = |slot: &Option<FontRef>| {
        slot.as_ref().is_some_and(
            |font| !matches!(font, FontRef::Name(name) if name.eq_ignore_ascii_case(MATH_FONT)),
        )
    };
    let has_slot = props.font_ascii.is_some() || props.font_hansi.is_some();
    if !has_slot {
        props.font_ascii = Some(default());
        props.font_hansi = Some(default());
    }
    let may_use_other = own_other(&props.font_ascii)
        || own_other(&props.font_hansi)
        || (has_slot && (props.font_ascii.is_none() || props.font_hansi.is_none()));
    props.math = Some(true);
    if may_use_other {
        if matches!(style, LetterStyle::Bold | LetterStyle::BoldItalic) {
            props.bold = Some(true);
        }
        if matches!(style, LetterStyle::Italic | LetterStyle::BoldItalic) {
            props.italic = Some(true);
        }
    }
}

/// The character that Word shows for `ch` in an equation: the asterisk operator for an asterisk,
/// the minus sign for a hyphen or en/em dash, and the prime for an apostrophe.
fn shown(ch: char) -> char {
    match ch {
        '*' => '\u{2217}',
        '-' | '\u{2013}' | '\u{2014}' => '\u{2212}',
        '\'' => PRIME,
        other => other,
    }
}

/// A letter in a math run's style (`m:sty`): italic, bold, bold italic or plain, from the
/// Mathematical Alphanumeric Symbols block, Greek letters by [`greek`].
fn letter(ch: char, style: LetterStyle) -> char {
    if let Some(greek) = greek(ch, style) {
        return greek;
    }
    let offset = |base: char, first: char| {
        char::from_u32(u32::from(base) + (u32::from(ch) - u32::from(first))).unwrap_or(ch)
    };
    match (style, ch) {
        (LetterStyle::Bold, 'a'..='z') => offset('\u{1D41A}', 'a'),
        (LetterStyle::Bold, 'A'..='Z') => offset('\u{1D400}', 'A'),
        (LetterStyle::Bold | LetterStyle::BoldItalic, '0'..='9') => offset('\u{1D7CE}', '0'),
        (LetterStyle::BoldItalic, 'a'..='z') => offset('\u{1D482}', 'a'),
        (LetterStyle::BoldItalic, 'A'..='Z') => offset('\u{1D468}', 'A'),
        (LetterStyle::Italic, 'h') => '\u{210E}',
        (LetterStyle::Italic, 'a'..='z') => offset('\u{1D44E}', 'a'),
        (LetterStyle::Italic, 'A'..='Z') => offset('\u{1D434}', 'A'),
        _ => ch,
    }
}

const GREEK_VARIANTS: [char; 6] = [
    '\u{03F5}', '\u{03D1}', '\u{03F0}', '\u{03D5}', '\u{03F1}', '\u{03D6}',
];

struct GreekForms {
    capitals: char,
    nabla: char,
    small: char,
    partial: char,
    variants: char,
}

const BOLD_GREEK: GreekForms = GreekForms {
    capitals: '\u{1D6A8}',
    nabla: '\u{1D6C1}',
    small: '\u{1D6C2}',
    partial: '\u{1D6DB}',
    variants: '\u{1D6DC}',
};

const ITALIC_GREEK: GreekForms = GreekForms {
    capitals: '\u{1D6E2}',
    nabla: '\u{1D6FB}',
    small: '\u{1D6FC}',
    partial: '\u{1D715}',
    variants: '\u{1D716}',
};

const BOLD_ITALIC_GREEK: GreekForms = GreekForms {
    capitals: '\u{1D71C}',
    nabla: '\u{1D735}',
    small: '\u{1D736}',
    partial: '\u{1D74F}',
    variants: '\u{1D750}',
};

fn greek(ch: char, style: LetterStyle) -> Option<char> {
    let forms = match style {
        LetterStyle::Plain => return None,
        LetterStyle::Bold => &BOLD_GREEK,
        LetterStyle::Italic => &ITALIC_GREEK,
        LetterStyle::BoldItalic => &BOLD_ITALIC_GREEK,
    };
    let after = |first: char, steps: u32| char::from_u32(u32::from(first) + steps);
    let from = |first: char, start: char| after(first, u32::from(ch) - u32::from(start));
    match ch {
        '\u{0391}'..='\u{03A1}' | '\u{03A3}'..='\u{03A9}' => from(forms.capitals, '\u{0391}'),
        '\u{2207}' => Some(forms.nabla),
        '\u{03B1}'..='\u{03C9}' => from(forms.small, '\u{03B1}'),
        '\u{2202}' => Some(forms.partial),
        _ => {
            let place = GREEK_VARIANTS.iter().position(|&v| v == ch)?;
            after(forms.variants, u32::try_from(place).ok()?)
        }
    }
}

const LETTER_STYLE: &Values<LetterStyle> = &Values::new(&[
    own("p", LetterStyle::Plain),
    own("b", LetterStyle::Bold),
    own("i", LetterStyle::Italic),
    own("bi", LetterStyle::BoldItalic),
]);

#[cfg(test)]
mod tests;
