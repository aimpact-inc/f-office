//! The paragraphs and runs of a story: run content, symbols, tracked changes, inline drawings
//! and breaks.

use std::rc::Rc;

use f_office_units::{Edges, Length};
use f_office_xml::enumeration::{Values, another, own};
use f_office_xml::{Document, NodeId, NodeKind};

use super::links::{Hyperlink, LinkMark};
use super::{
    Block, BufferOnly, Content, ElementBlocks, InlineDrawing, NoteId, Paragraph, RubyAlign,
    RubyMark, Run, shown_branch,
};
use crate::authors::{ChangeLine, ChangeMark, InlineChange};
use crate::ns::{MC, R, W, W14, W16SE, WP, XML};
use crate::numbers;
use crate::on_off;
use crate::params::{
    HYPERLINK_FIELD_EXTRA_LENGTH, HYPERLINK_HISTORY_OFF_LENGTH, TEXT_BUFFER_MARK_LENGTH,
};
use crate::picture::Picture;
use crate::props::{
    Color, DisplayLineAlign, FontRef, ListRef, MathScript, ParaProps, RunProps, Strike, TabKind,
    Underline,
};
use crate::reader::PartReader;
use crate::reader::settings::TextChild;
use crate::source_span::SourceSpan;
use crate::source_tree::SourceTree;
use crate::warnings::{Drawing, Feature, Reason};

/// Reads tracked-deletion runs preserved on paragraphs inside a table cell (`note:autofit_del`)
/// into synthetic paragraphs for autofit column-width measurement (never rendered).
pub(crate) fn read_deleted_paragraphs(reader: &mut PartReader, cell: NodeId) -> Vec<Paragraph> {
    let mut out = Vec::new();
    collect_deleted_paragraphs(reader, cell, &mut out);
    out
}

fn collect_deleted_paragraphs(reader: &mut PartReader, node: NodeId, out: &mut Vec<Paragraph>) {
    let doc = reader.doc;
    for child in doc.child_elements(node) {
        if doc.is(child, W, "tbl") {
            continue;
        }
        if doc.is(child, W, "p") {
            if has_autofit_deleted(doc, child) {
                let mut runs = Vec::new();
                collect_runs_with_autofit_deleted(
                    reader,
                    child,
                    Equations::AsWritten { has_list: false },
                    &mut runs,
                );
                if !runs.is_empty() {
                    let mut props = ParaProps::default();
                    for ppr in doc.child_elements(child).filter(|c| doc.is(*c, W, "pPr")) {
                        props.read_into(reader, ppr);
                    }
                    out.push(Paragraph {
                        id: reader.paragraph_id(),
                        props: reader.shared_paragraph_properties(props),
                        runs,
                        source: SourceSpan::of_paragraph(doc, child),
                    });
                }
            }
        } else {
            collect_deleted_paragraphs(reader, child, out);
        }
    }
}

fn is_autofit_deleted(doc: &Document, node: NodeId) -> bool {
    doc.attribute(node, Some(crate::ns::NOTE), "autofit_del")
        .is_some()
}

fn is_indent_deleted(doc: &Document, node: NodeId) -> bool {
    doc.attribute(node, Some(crate::ns::NOTE), "indent_del")
        .is_some()
}

/// Whether `local` is a WordprocessingML run text element (`w:t` or `w:delText`).
pub(crate) fn is_run_text(local: &str) -> bool {
    matches!(local, "t" | "delText")
}

/// Captures a leading deleted run (`note:indent_del` or `note:autofit_del`), if `child` is one.
fn capture_deleted_indent(
    reader: &mut PartReader,
    child: NodeId,
) -> Option<Box<crate::props::CapturedIndentRun>> {
    let doc = reader.doc;
    if let Some(mode) = doc.attribute(child, Some(crate::ns::NOTE), "indent_del") {
        let del_run = doc.child(child, W, "r")?;
        let (style, props) = read_rpr_of_node(reader, del_run);
        return Some(Box::new(crate::props::CapturedIndentRun {
            style,
            props,
            include_spacing: mode == "text",
        }));
    }
    if !is_autofit_deleted(doc, child) {
        return None;
    }
    let (del_run, include_spacing) = crate::revisions::first_deleted_cp_run(doc, child)?;
    let (style, props) = read_rpr_of_node(reader, del_run);
    Some(Box::new(crate::props::CapturedIndentRun {
        style,
        props,
        include_spacing,
    }))
}

enum LeadingRunSymbol {
    Empty,
    Symbol(Box<crate::props::CapturedIndentRun>),
    Other,
}

/// Checks a `<w:r>` child at CP 0 to distinguish empty runs, leading `<w:sym>` (`fSpec == 1`),
/// and other CP content.
fn inspect_leading_run_symbol(reader: &mut PartReader, run_node: NodeId) -> LeadingRunSymbol {
    let doc = reader.doc;
    for item in doc.child_elements(run_node) {
        if doc.is(item, W, "rPr") || (doc.is(item, W, "t") && doc.text_content(item).is_empty()) {
            continue;
        }
        if doc.is(item, W, "sym") {
            let valid = doc
                .attribute(item, Some(W), "char")
                .and_then(|hex| u32::from_str_radix(hex.trim(), crate::params::HEX_RADIX).ok())
                .and_then(char::from_u32)
                .is_some();
            if valid {
                let (style, props) = read_rpr_of_node(reader, run_node);
                return LeadingRunSymbol::Symbol(Box::new(crate::props::CapturedIndentRun {
                    style,
                    props,
                    include_spacing: false,
                }));
            }
            continue;
        }
        return LeadingRunSymbol::Other;
    }
    LeadingRunSymbol::Empty
}

/// Reads a leading deleted run (`note:indent_del` or `note:autofit_del`) or leading `<w:sym>`
/// (`fSpec == 1`) standing at CP 0 of `paragraph_node`, if any, for resolving `w:firstLineChars`
/// and `w:hangingChars`.
fn leading_deleted_indent(
    reader: &mut PartReader,
    paragraph_node: NodeId,
) -> Option<Box<crate::props::CapturedIndentRun>> {
    let doc = reader.doc;
    for child in doc.child_elements(paragraph_node) {
        if crate::revisions::is_paragraph_meta(doc, child) {
            continue;
        }
        if let Some(captured) = capture_deleted_indent(reader, child) {
            return Some(captured);
        }
        if doc.is(child, W, "r") {
            match inspect_leading_run_symbol(reader, child) {
                LeadingRunSymbol::Empty => continue,
                LeadingRunSymbol::Symbol(captured) => return Some(captured),
                LeadingRunSymbol::Other => return None,
            }
        }
        return None;
    }
    None
}

/// Captures a leading complex-field boundary run (`FieldBegin` / `FieldCode` / `FieldSeparate` /
/// `FieldEnd`) before field resolution removes the `begin` run and replaces `separate`/`end` with
/// [`Content::FieldMark`].
fn leading_field_indent(runs: &[Run]) -> Option<Box<crate::props::CapturedIndentRun>> {
    for run in runs {
        for content in &run.content {
            match content {
                Content::Text(t) if t.is_empty() => {}
                Content::Bookmark(_)
                | Content::RemovedEdge
                | Content::CommentAnchor(_)
                | Content::FieldLock
                | Content::DropDown(_)
                | Content::DropDownMark(_) => {}
                Content::FieldBegin
                | Content::FieldCode(_)
                | Content::FieldSeparate
                | Content::FieldEnd => {
                    return Some(Box::new(crate::props::CapturedIndentRun {
                        style: run.style.clone(),
                        props: run.props.clone(),
                        include_spacing: false,
                    }));
                }
                _ => return None,
            }
        }
    }
    None
}

fn read_rpr_of_node(reader: &mut PartReader, run_node: NodeId) -> (Option<String>, RunProps) {
    let doc = reader.doc;
    let Some(rpr) = doc.child(run_node, W, "rPr") else {
        return (None, RunProps::default());
    };
    let style = doc
        .child(rpr, W, "rStyle")
        .and_then(|s| doc.attribute(s, Some(W), "val"))
        .map(str::to_owned);
    let props = RunProps::read(&mut reader.again(), rpr);
    (style, props)
}

fn has_autofit_deleted(doc: &Document, node: NodeId) -> bool {
    for child in doc.child_elements(node) {
        if is_autofit_deleted(doc, child) {
            return true;
        }
        if !doc.is(child, W, "pPr") && !doc.is(child, W, "r") && has_autofit_deleted(doc, child) {
            return true;
        }
    }
    false
}

fn collect_runs_with_autofit_deleted(
    reader: &mut PartReader,
    node: NodeId,
    equations: Equations,
    runs: &mut Vec<Run>,
) {
    reader.with_xml_space(node, |reader| {
        let doc = reader.doc;
        let mut alone_segments = None;
        for (child_index, child) in doc.child_elements(node).enumerate() {
            if doc
                .attribute(child, Some(crate::ns::NOTE), "autofit_del")
                .is_some()
            {
                collect_runs_with_autofit_deleted(
                    reader,
                    child,
                    Equations::AsWritten { has_list: false },
                    runs,
                );
                continue;
            }
            let local = doc.element(child).map_or("", |e| e.name.local);
            if RunWrapper::of(local).is_some() {
                collect_runs_with_autofit_deleted(
                    reader,
                    child,
                    Equations::AsWritten { has_list: false },
                    runs,
                );
                continue;
            }
            match local {
                "r" => runs.extend(read_run(reader, child)),
                "br" => runs.push(Run {
                    content: vec![read_break(reader, child)],
                    ..Run::default()
                }),
                "AlternateContent" if doc.is(child, MC, "AlternateContent") => {
                    if let Some(branch) = shown_branch(reader, child) {
                        collect_runs_with_autofit_deleted(
                            reader,
                            branch,
                            Equations::AsWritten { has_list: false },
                            runs,
                        );
                    }
                }
                "fldSimple" => {
                    collect_runs_with_autofit_deleted(
                        reader,
                        child,
                        Equations::AsWritten { has_list: false },
                        runs,
                    );
                }
                _ if read_math_child(
                    reader,
                    (node, child, child_index),
                    local,
                    equations,
                    (false, None),
                    &mut alone_segments,
                    runs,
                ) => {}
                _ => {}
            }
        }
    });
}

fn read_math_child(
    reader: &mut PartReader,
    location: (NodeId, NodeId, usize),
    local: &str,
    equations: Equations,
    (after_equation, next_equation): (bool, Option<NodeId>),
    alone_segments: &mut Option<Vec<bool>>,
    runs: &mut Vec<Run>,
) -> bool {
    let Some(eq) = deferred_equation(reader, location, local, equations, alone_segments) else {
        return false;
    };
    crate::math::read(
        reader,
        eq.node,
        (eq.script, after_equation, next_equation),
        runs,
    );
    true
}

/// An `m:oMath` or `m:oMathPara` element deferred until the paragraph's flat sequence of parsed
/// runs and equations is collected, so equation adjacency is decided from one visibility predicate
/// ([`run_draws_content`]) in both directions.
struct DeferredEquation {
    node: NodeId,
    script: MathScript,
    /// Whether this equation is a single `m:oMath` (participates in adjacent-equation continuation)
    /// rather than an `m:oMathPara` or a `w:br`-isolated display equation.
    inline_equation: bool,
    /// Per-line display alignment when this equation stands alone on a `w:br`-delimited line
    /// inside a mixed paragraph.
    display_align: Option<DisplayLineAlign>,
    /// The marks of the enclosing tracked changes, in application order (innermost first).
    changes: Vec<ChangeMark>,
    /// Nesting depth of enclosing `w:sdt` content controls (for `buffer_only.open` / `held`).
    control_depth: usize,
}

/// One item in the flat paragraph stream collected before resolving equations.
enum ParagraphSlot {
    Run(usize),
    Equation(Box<DeferredEquation>),
}

/// Flat paragraph stream storing parsed runs contiguously alongside deferred equations so
/// equation adjacency is computed once from [`run_draws_content`] without per-run heap boxing.
#[derive(Default)]
struct ParagraphSlots {
    runs: Vec<Run>,
    items: Vec<ParagraphSlot>,
}

impl ParagraphSlots {
    fn len(&self) -> usize {
        self.items.len()
    }

    fn push_run(&mut self, run: Run) {
        let index = self.runs.len();
        self.runs.push(run);
        self.items.push(ParagraphSlot::Run(index));
    }

    fn insert_run(&mut self, pos: usize, run: Run) {
        let index = self.runs.len();
        self.runs.push(run);
        self.items.insert(pos, ParagraphSlot::Run(index));
    }

    fn extend_runs(&mut self, runs: impl IntoIterator<Item = Run>) {
        for run in runs {
            self.push_run(run);
        }
    }

    fn push_equation(&mut self, eq: DeferredEquation) {
        self.items.push(ParagraphSlot::Equation(Box::new(eq)));
    }

    fn draws_run(&self, index: usize) -> bool {
        self.runs.get(index).is_some_and(run_draws_content)
    }

    /// Whether the slots are the runs alone, in the order of the list of runs.
    fn runs_in_order(&self) -> bool {
        self.items.len() == self.runs.len()
            && (self.items.iter().enumerate()).all(
                |(position, slot)| matches!(slot, ParagraphSlot::Run(index) if *index == position),
            )
    }
}

/// Builds a [`DeferredEquation`] when `child` is `m:oMath` or `m:oMathPara`.
fn deferred_equation(
    reader: &mut PartReader,
    (parent, child, child_index): (NodeId, NodeId, usize),
    local: &str,
    equations: Equations,
    alone_segments: &mut Option<Vec<bool>>,
) -> Option<DeferredEquation> {
    let doc = reader.doc;
    if !matches!(local, "oMath" | "oMathPara") || !doc.is(child, crate::ns::M, local) {
        return None;
    }
    let alone = if doc.is(parent, W, "p") && matches!(equations, Equations::AsWritten { .. }) {
        let flags = alone_segments.get_or_insert_with(|| {
            crate::math::alone_on_break_segments(doc, parent, equations.has_list())
        });
        flags.get(child_index).copied().unwrap_or(false)
    } else {
        false
    };
    let display_align = alone.then(|| {
        DisplayLineAlign::from_justification(crate::math::math_para_justification(reader, child))
    });
    Some(DeferredEquation {
        node: child,
        script: equations.script(alone),
        inline_equation: local == "oMath" && display_align.is_none(),
        display_align,
        changes: Vec::new(),
        control_depth: 0,
    })
}

/// Whether `run` draws visible content in a paragraph (as opposed to invisible bookmark,
/// hyperlink-edge, field-control, comment-anchor, removed-edge, empty, or vanished runs).
/// Note that [`Content::ControlEdge`] (`w:sdt`) returns `true` so content controls separate
/// adjacent equations just as Word does.
fn run_draws_content(run: &Run) -> bool {
    if run.props.hidden == Some(true) {
        return false;
    }
    run.content.iter().any(|item| match item {
        Content::Text(text) => !text.is_empty(),
        Content::Bookmark(_)
        | Content::HyperlinkEdge
        | Content::RemovedEdge
        | Content::CommentAnchor(_)
        | Content::FieldBegin
        | Content::FieldLock
        | Content::FieldCode(_)
        | Content::FieldSeparate
        | Content::FieldEnd => false,
        _ => true,
    })
}

/// Computes the slot index of the immediately following adjacent inline `m:oMath` for each slot
/// in `slots`, using [`run_draws_content`] as the single visibility predicate.
fn next_inline_equations(slots: &ParagraphSlots) -> Vec<Option<usize>> {
    let mut next_rev = Vec::with_capacity(slots.len());
    let mut next_inline = None;
    for (index, slot) in slots.items.iter().enumerate().rev() {
        match slot {
            ParagraphSlot::Equation(eq) => {
                next_rev.push(eq.inline_equation.then_some(next_inline).flatten());
                next_inline = eq.inline_equation.then_some(index);
            }
            ParagraphSlot::Run(run_index) => {
                next_rev.push(None);
                if slots.draws_run(*run_index) {
                    next_inline = None;
                }
            }
        }
    }
    next_rev.reverse();
    next_rev
}

/// Marks a paragraph and all of its runs for margin change-bar rendering under
/// [`crate::MarkupMode::SimpleMarkup`].
fn apply_simple_changed_flag(
    doc: &Document,
    node: NodeId,
    (props, runs): (&mut ParaProps, &mut [Run]),
) {
    if doc
        .attribute(node, Some(crate::ns::NOTE), "simple_changed")
        .is_some()
    {
        props.mark.changed = Some(true);
        for run in runs {
            run.props.changed = Some(true);
        }
    }
}

/// Reads a `w:p` element: the paragraph, and before it the paragraphs that paragraphs inside its
/// runs' text elements end, as the target reads them ([`split_at_nested_paragraphs`]).
pub(crate) fn read_paragraph(reader: &mut PartReader, node: NodeId) -> ElementBlocks {
    let doc = reader.doc;
    let id = reader.paragraph_id();
    let mut props = ParaProps::default();
    read_paragraph_properties(reader, node, &mut props);
    // A paragraph that holds only equations (`m:oMath` or `m:oMathPara`) is a display, unless
    // a list label, its own or its style's, stands before them: when another sibling (such as
    // text or a `w:sdt` content control) or a list label is present, every direct equation,
    // including `m:oMathPara`, is set inline and keeps the paragraph's own alignment and indents.
    let display = crate::math::holds_only_equations(doc, node);
    let has_list = reader.list_of(&props).and_then(ListRef::id).is_some();
    let labeled = display && has_list;
    let equations = if labeled {
        Equations::Inline
    } else if display {
        Equations::Display
    } else {
        Equations::AsWritten { has_list }
    };
    props.first_cp_indent = leading_deleted_indent(reader, node);
    let mut runs = collect_runs(reader, node, equations);
    let before = split_at_nested_paragraphs(reader, &props, &mut runs);
    if props.first_cp_indent.is_none() {
        props.first_cp_indent = leading_field_indent(&runs);
    }
    apply_simple_changed_flag(doc, node, (&mut props, &mut runs));
    // A display of equations carries its OMML justification (`m:oMathParaPr/m:jc` or
    // `m:mathPr/m:defJc`) separately from `props.alignment` so `m:dispDef="0"` can still read
    // the paragraph's own (direct or style-inherited) `w:jc`. A display always drops any
    // first-line or hanging indent.
    if display && !labeled {
        props.display_align = Some(DisplayLineAlign::from_justification(
            crate::math::display_alignment(reader, node),
        ));
        props.internal.set_display_equation();
        props.indent_first = Some(Length::ZERO);
        props.char_indents.clear_first_line();
    }
    ElementBlocks {
        before,
        own: Block::Paragraph(Paragraph {
            id,
            props: reader.shared_paragraph_properties(props),
            runs,
            source: SourceSpan::of_paragraph(doc, node),
        }),
    }
}

/// Reads the properties of the paragraph `node` (each of its `w:pPr`, the later over the
/// earlier) into `props`.
fn read_paragraph_properties(reader: &mut PartReader, node: NodeId, props: &mut ParaProps) {
    let doc = reader.doc;
    for ppr in doc
        .child_elements(node)
        .filter(|child| doc.is(*child, W, "pPr"))
    {
        props.read_into(reader, ppr);
        // A paragraph's properties belong to its mark, so a tracked change of them marks the
        // paragraph's last line, as a formatting change of the mark does.
        if doc.child(ppr, W, "pPrChange").is_some() {
            props.mark.changed = Some(true);
        }
    }
}

/// Splits the runs `runs` of a paragraph with the properties `outer` at each run that marks a
/// paragraph inside a text element ([`Run::nested_paragraph`]), and gives the paragraphs that
/// they end, in order; `runs` keeps the runs after the last one. Each such paragraph holds the
/// runs before its mark, back to the previous mark, and then its own runs, and its properties
/// are its own over `outer`. A paragraph inside one of its own text elements ends a paragraph
/// in it the same way.
fn split_at_nested_paragraphs(
    reader: &mut PartReader,
    outer: &ParaProps,
    runs: &mut Vec<Run>,
) -> Vec<Block> {
    if runs.iter().all(|run| run.nested_paragraph.is_none()) {
        return Vec::new();
    }
    let doc = reader.doc;
    let mut before = Vec::new();
    let mut current = Vec::new();
    for run in std::mem::take(runs) {
        let Some(node) = run.nested_paragraph else {
            current.push(run);
            continue;
        };
        let mut props = outer.clone();
        read_paragraph_properties(reader, node, &mut props);
        let has_list = reader.list_of(&props).and_then(ListRef::id).is_some();
        current.extend(collect_runs(
            reader,
            node,
            Equations::AsWritten { has_list },
        ));
        before.extend(split_at_nested_paragraphs(reader, &props, &mut current));
        before.push(Block::Paragraph(Paragraph {
            id: reader.paragraph_id(),
            props: reader.shared_paragraph_properties(props),
            runs: std::mem::take(&mut current),
            source: SourceSpan::of_paragraph(doc, node),
        }));
    }
    *runs = current;
    before
}

/// A run that holds the start of a named bookmark (`w:bookmarkStart`).
pub(super) fn bookmark_run(doc: &Document, node: NodeId) -> Option<Run> {
    let name = doc.attribute(node, Some(W), "name")?;
    Some(Run {
        content: vec![Content::Bookmark(name.to_owned())],
        ..Run::default()
    })
}

/// How a paragraph sets the equations directly in it.
#[derive(Clone, Copy)]
enum Equations {
    /// An equation (`m:oMath`) inline and an equation standing alone on a `w:br`-delimited line
    /// as a display, as beside text and inside a hyperlink, a content control or another container.
    AsWritten { has_list: bool },
    /// Every equation as a display: the paragraph holds only equations.
    Display,
    /// Every equation inline, also those of a display: a list label stands before them.
    Inline,
}

impl Equations {
    /// Whether the enclosing paragraph carries a list label on its first line.
    fn has_list(self) -> bool {
        matches!(self, Self::AsWritten { has_list: true })
    }

    /// The script level at which an equation starts, or the equations of a display when
    /// `display`.
    fn script(self, display: bool) -> MathScript {
        match self {
            Self::AsWritten { .. } if display => MathScript::display(),
            Self::Display => MathScript::display(),
            Self::AsWritten { .. } | Self::Inline => MathScript::default(),
        }
    }
}

/// Collects runs, also from inside hyperlinks, smart tags and content controls. The equations
/// directly in `node` start as `equations` says, and those further in as written. An equation
/// right after another one, with nothing drawn between them, goes on from it.
fn collect_runs(reader: &mut PartReader, node: NodeId, equations: Equations) -> Vec<Run> {
    let mut slots = ParagraphSlots::default();
    collect_slots(reader, node, equations, &mut slots);
    resolve_slots(reader, slots)
}

/// The runs of a paragraph from its slots, with the runs of its equations in their places. A
/// paragraph whose slots are its runs in order keeps the list of its runs as it is, so that a
/// paragraph of many runs never holds them twice.
fn resolve_slots(reader: &mut PartReader, slots: ParagraphSlots) -> Vec<Run> {
    if slots.runs_in_order() {
        return slots.runs;
    }
    let next_inline = next_inline_equations(&slots);
    let parsed: Vec<Option<Box<crate::math::ParsedEquation>>> = (slots.items.iter())
        .map(|slot| match slot {
            ParagraphSlot::Equation(eq) => {
                Some(Box::new(crate::math::parse(reader, eq.node, eq.script)))
            }
            ParagraphSlot::Run(_) => None,
        })
        .collect();
    let mut runs = Vec::with_capacity(slots.runs.len());
    let mut slot_runs: Vec<Option<Run>> = slots.runs.into_iter().map(Some).collect();
    let mut chain = crate::math::EquationChain::default();
    for (slot_index, (slot, next_slot)) in slots.items.into_iter().zip(next_inline).enumerate() {
        match slot {
            ParagraphSlot::Run(index) => {
                if let Some(run) = slot_runs.get_mut(index).and_then(Option::take) {
                    if run_draws_content(&run) {
                        chain.reset();
                    }
                    runs.push(run);
                }
            }
            ParagraphSlot::Equation(eq) => {
                if let Some(parsed_eq) = parsed.get(slot_index).and_then(Option::as_deref) {
                    let next_eq = next_slot.and_then(|n| parsed.get(n).and_then(Option::as_deref));
                    let start = runs.len();
                    crate::math::emit_equation(parsed_eq, &mut chain, next_eq, &mut runs);
                    apply_equation_wrappers(&eq, runs.get_mut(start..).unwrap_or_default());
                }
                if !eq.inline_equation {
                    chain.reset();
                }
            }
        }
    }
    runs
}

fn apply_equation_wrappers(eq: &DeferredEquation, runs: &mut [Run]) {
    for run in runs {
        for mark in &eq.changes {
            mark_change(&mut run.props, *mark);
        }
        run.buffer_only.open += eq.control_depth;
        run.buffer_only.held += eq.control_depth;
        if let Some(align) = eq.display_align {
            run.display_align = Some(align);
        }
    }
}

fn collect_slots(
    reader: &mut PartReader,
    node: NodeId,
    equations: Equations,
    slots: &mut ParagraphSlots,
) {
    reader.with_xml_space(node, |reader| {
        let doc = reader.doc;
        let mut alone_segments = None;
        for (child_index, child) in doc.child_elements(node).enumerate() {
            if !is_autofit_deleted(doc, child) && !is_indent_deleted(doc, child) {
                collect_slot_child(
                    reader,
                    (node, child, child_index),
                    equations,
                    &mut alone_segments,
                    slots,
                );
            }
        }
    });
}

fn collect_slot_child(
    reader: &mut PartReader,
    (parent, child, child_index): (NodeId, NodeId, usize),
    equations: Equations,
    alone_segments: &mut Option<Vec<bool>>,
    slots: &mut ParagraphSlots,
) {
    let doc = reader.doc;
    let local = doc.element(child).map_or("", |e| e.name.local);
    if let Some(wrapper) = RunWrapper::of(local) {
        collect_wrapped(reader, (child, local), wrapper, slots);
        return;
    }
    if let Some(eq) = deferred_equation(
        reader,
        (parent, child, child_index),
        local,
        equations,
        alone_segments,
    ) {
        slots.push_equation(eq);
        return;
    }
    match local {
        "r" => {
            let runs = read_run(reader, child);
            let comments = reader.open_comments();
            slots.extend_runs(runs.into_iter().map(|mut run| {
                run.comments = comments.to_vec();
                run
            }));
        }
        _ if super::is_comment_range_mark(doc, child) => reader.comment_range_mark(child),
        // A break outside a run still breaks the line.
        "br" => slots.push_run(Run {
            content: vec![read_break(reader, child)],
            ..Run::default()
        }),
        "AlternateContent" if doc.is(child, MC, "AlternateContent") => {
            if let Some(branch) = shown_branch(reader, child) {
                collect_slots(
                    reader,
                    branch,
                    Equations::AsWritten { has_list: false },
                    slots,
                );
            }
        }
        "bookmarkStart" => slots.extend_runs(bookmark_run(doc, child)),
        "fldSimple" => collect_simple_field(reader, child, slots),
        // The elements that draw nothing are left out: the properties of a paragraph and of
        // the containers above (`w:pPr`, `w:sdtPr`, `w:sdtEndPr`, `w:customXmlPr`,
        // `w:smartTagPr`, `w:fldData`), the marks of proofing (`w:proofErr`) and of
        // permissions (`w:permStart`, `w:permEnd`), and the starts and ends of the other
        // ranges (`w:bookmarkEnd` and the ranges of moves and of custom XML). Any other
        // element, such as one of another namespace, is left out without a warning too.
        _ => {}
    }
}

fn collect_simple_field(reader: &mut PartReader, child: NodeId, slots: &mut ParagraphSlots) {
    let doc = reader.doc;
    let code = doc.attribute(child, Some(W), "instr").unwrap_or("");
    let marker = |content: Vec<Content>| Run {
        content,
        ..Run::default()
    };
    let mut begin = vec![Content::FieldBegin];
    begin.extend(field_locked(doc, child).then_some(Content::FieldLock));
    begin.extend([Content::FieldCode(code.to_owned()), Content::FieldSeparate]);
    slots.push_run(marker(begin));
    collect_slots(
        reader,
        child,
        Equations::AsWritten { has_list: false },
        slots,
    );
    slots.push_run(marker(vec![Content::FieldEnd]));
}

/// Collects the slots of the run wrapper `node`, of the local name `local`, which is a `wrapper`:
/// a hyperlink's edges stand around them, and a content control's start and end marks, which
/// stay open through its runs.
fn collect_wrapped(
    reader: &mut PartReader,
    (node, local): (NodeId, &str),
    wrapper: RunWrapper,
    slots: &mut ParagraphSlots,
) {
    let doc = reader.doc;
    // The text goes by its own directions, not by that of the embedding or override.
    if matches!(local, "dir" | "bdo") {
        reader.feature_not_supported(Feature::BidirectionalEmbedding);
    }
    let control = local == "sdt";
    if control {
        let mut edge = Run {
            content: vec![Content::ControlEdge],
            ..mark_run(TEXT_BUFFER_MARK_LENGTH, 1)
        };
        if let Some(rpr) = doc
            .child(node, W, "sdtPr")
            .and_then(|sdt_pr| doc.child(sdt_pr, W, "rPr"))
        {
            edge.style = doc
                .child(rpr, W, "rStyle")
                .and_then(|s| doc.attribute(s, Some(W), "val"))
                .map(str::to_owned);
            edge.props = RunProps::read(&mut reader.again(), rpr);
        }
        slots.push_run(edge);
    }
    let start = slots.len();
    collect_slots(
        reader,
        node,
        Equations::AsWritten { has_list: false },
        slots,
    );
    if let RunWrapper::Change(change) = wrapper {
        let author = doc.attribute(node, Some(W), "author").unwrap_or("");
        mark_slots_change(slots, start, reader.change_mark(change, author));
    }
    mark_hyperlink_edges(doc, (node, local), start, slots);
    if control {
        mark_slots_control(slots, start);
        slots.push_run(Run {
            content: vec![Content::ControlEdge],
            ..mark_run(TEXT_BUFFER_MARK_LENGTH, 0)
        });
    }
}

fn mark_slots_change(slots: &mut ParagraphSlots, start: usize, mark: ChangeMark) {
    for slot in slots.items.get_mut(start..).unwrap_or_default() {
        match slot {
            ParagraphSlot::Run(index) => {
                if let Some(run) = slots.runs.get_mut(*index) {
                    mark_change(&mut run.props, mark);
                    // Word shows no balloon for a change of the formatting of removed text.
                    if mark.line.removes() {
                        run.format_change = None;
                    }
                }
            }
            ParagraphSlot::Equation(eq) => eq.changes.push(mark),
        }
    }
}

fn mark_slots_control(slots: &mut ParagraphSlots, start: usize) {
    for slot in slots.items.get_mut(start..).unwrap_or_default() {
        match slot {
            ParagraphSlot::Run(index) => {
                if let Some(run) = slots.runs.get_mut(*index) {
                    run.buffer_only.open += 1;
                    run.buffer_only.held += 1;
                }
            }
            ParagraphSlot::Equation(eq) => eq.control_depth += 1,
        }
    }
}

/// The characters that a target's acceptance of tracked changes left on the run `node` for
/// Word's text buffers (`revisions::accept`).
fn buffered(doc: &Document, node: NodeId) -> Option<usize> {
    doc.attribute(node, Some(crate::ns::NOTE), "buffered")
        .and_then(|value| value.parse().ok())
}

/// A run with no content that holds `characters` of Word's text buffers, after which `open`
/// marks of a container stay open.
fn mark_run(characters: usize, open: usize) -> Run {
    Run {
        buffer_only: BufferOnly {
            characters,
            open,
            ..BufferOnly::default()
        },
        ..Run::default()
    }
}

/// Leaves a hyperlink edge before the runs from `start` on and one after them, when the element
/// `node` that held them, of the local name `local`, is a hyperlink: its content's start and
/// end stay as marks, at which a target's writer can start text objects. The edges hold the
/// characters of the field that Word makes of the hyperlink, before and after its result, for
/// the text buffers ([`hyperlink_field_start`]). The run of the field's start marks where the
/// hyperlink's text starts, and the edge after the runs where it ends ([`LinkMark`]).
fn mark_hyperlink_edges(
    doc: &Document,
    (node, local): (NodeId, &str),
    start: usize,
    slots: &mut ParagraphSlots,
) {
    if local != "hyperlink" {
        return;
    }
    let edge = |buffer_only| Run {
        content: vec![Content::HyperlinkEdge],
        buffer_only,
        ..Run::default()
    };
    // The field's start and its one character more stand apart from its code: a buffer can
    // start between them.
    let start = start.min(slots.len());
    slots.insert_run(
        start,
        Run {
            buffer_only: hyperlink_field_start(doc, node),
            links: vec![LinkMark::Start(Box::new(Hyperlink::of_element(doc, node)))],
            ..Run::default()
        },
    );
    slots.insert_run(
        start,
        edge(BufferOnly {
            characters: TEXT_BUFFER_MARK_LENGTH + HYPERLINK_FIELD_EXTRA_LENGTH,
            ..BufferOnly::default()
        }),
    );
    slots.push_run(Run {
        links: vec![LinkMark::End],
        ..edge(BufferOnly {
            characters: TEXT_BUFFER_MARK_LENGTH,
            ..BufferOnly::default()
        })
    });
}

/// The characters of Word's text before the content of the hyperlink `node`, which Word holds as
/// a `HYPERLINK` field, after the field's start and its one character more: its code and the
/// mark before its result. The code is `HYPERLINK`, then ` "address"` for an external
/// address (`r:id`), whose characters the relationship adds, and ` \l "anchor"` for an anchor
/// (`w:anchor`), then ` \o "tooltip"` and ` \t "frame"` when the hyperlink has them, as many
/// characters as a switch with its value for a location in the target (`w:docLocation`), and a
/// switch when it does not record history (`w:history` not on).
fn hyperlink_field_start(doc: &Document, node: NodeId) -> BufferOnly {
    let utf16 = crate::buffers::characters;
    let value = |name: &str| doc.attribute(node, Some(W), name);
    let relationship = doc.attribute(node, Some(R), "id").map(str::to_owned);
    let mut code = utf16("HYPERLINK");
    if relationship.is_some() {
        code += utf16(" \"\"");
    }
    for (switch, name) in [
        ("l", "anchor"),
        ("o", "tooltip"),
        ("t", "tgtFrame"),
        ("l", "docLocation"),
    ] {
        if let Some(text) = value(name) {
            code += utf16(&format!(" \\{switch} \"{text}\""));
        }
    }
    if value("history").is_none_or(|history| on_off::read(history) != Some(true)) {
        code += HYPERLINK_HISTORY_OFF_LENGTH;
    }
    BufferOnly {
        characters: code + TEXT_BUFFER_MARK_LENGTH,
        relationship,
        ..BufferOnly::default()
    }
}

/// An element around runs that a reader enters (a run wrapper).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunWrapper {
    /// A tracked change: an insertion, a deletion, or content moved away or here (`w:ins`,
    /// `w:del`, `w:moveFrom`, `w:moveTo`). Word prints tracked changes inline and marks them,
    /// so deleted and moved text is laid out too.
    Change(InlineChange),
    /// A hyperlink, a smart tag, custom XML, a content control or the content of one, or a
    /// bidirectional embedding or override (`w:dir`, `w:bdo`), which only holds its runs.
    Container,
}

impl RunWrapper {
    /// The run wrapper that an element of the local name `local` is, if it is one.
    pub(crate) fn of(local: &str) -> Option<Self> {
        if let Some(change) = InlineChange::of(local) {
            return Some(Self::Change(change));
        }
        match local {
            "hyperlink" | "smartTag" | "customXml" | "sdt" | "sdtContent" | "dir" | "bdo" => {
                Some(Self::Container)
            }
            _ => None,
        }
    }
}

/// Marks a run of a tracked change with `mark`: its color, and its line under or through the
/// text.
pub(crate) fn mark_change(props: &mut RunProps, mark: ChangeMark) {
    props.color = Some(Color::Rgb(mark.color));
    props.underline_color = Some(Color::Auto);
    props.changed = Some(true);
    match mark.line {
        ChangeLine::Under => props.underline = Some(Underline::Single),
        ChangeLine::DoubleUnder => props.underline = Some(Underline::Double),
        ChangeLine::Through => props.strike = Some(Strike::Single),
        ChangeLine::DoubleThrough => props.strike = Some(Strike::Double),
    }
}

/// Reads a run. A symbol (`w:sym`) becomes a run of its own with the symbol's font, between
/// the parts of the run before and after it.
fn read_run(reader: &mut PartReader, node: NodeId) -> Vec<Run> {
    reader.with_xml_space(node, |reader| read_run_inner(reader, node))
}

fn read_run_inner(reader: &mut PartReader, node: NodeId) -> Vec<Run> {
    let doc = reader.doc;
    let mut runs = Vec::new();
    let mut revision = |name: &str| reader.hex(node, name, numbers::LONG_HEX);
    // The insertion that held the run, which a target that prints without markup accepts and
    // notes on the run (`revisions::accept`).
    let change = doc
        .attribute(node, Some(crate::ns::NOTE), "change")
        .and_then(|value| value.parse().ok());
    let mut run = Run {
        revisions: [
            revision("rsidR"),
            revision("rsidRPr"),
            revision("rsidDel"),
            change,
        ],
        starts_buffer: false,
        source: SourceSpan::of(doc, node),
        ..Run::default()
    };
    // Deleted or moved-away runs that the target accepted stood before the run.
    if doc
        .attribute(node, Some(crate::ns::NOTE), "removed")
        .is_some()
    {
        run.content.push(Content::RemovedEdge);
    }
    run.buffer_only.characters = buffered(doc, node).unwrap_or(0);
    for child in doc.child_elements(node) {
        read_run_content(reader, child, &mut runs, &mut run);
    }
    if !run.content.is_empty() || runs.is_empty() {
        runs.push(run);
    }
    runs
}

/// Reads the run child `child` into `run`, or, for a symbol character (`w:sym`), into a run of
/// its own after the runs of `run`'s content so far, which go to `runs`.
fn read_run_content(reader: &mut PartReader, child: NodeId, runs: &mut Vec<Run>, run: &mut Run) {
    if !reader.doc.is(child, W, "sym") {
        read_run_child(reader, child, runs, run);
        return;
    }
    if let Some(symbol) = read_symbol(reader, child, run) {
        push_symbol(symbol, runs, run);
    }
}

/// Adds the run `symbol` of one symbol character after the runs of `run`'s content so far, which
/// go to `runs`.
fn push_symbol(symbol: Run, runs: &mut Vec<Run>, run: &mut Run) {
    let rest = run.part(run.props.clone(), Vec::new());
    let before = std::mem::replace(run, rest);
    if !before.content.is_empty() {
        runs.push(before);
    }
    runs.push(symbol);
}

/// Reads the character and optional font family of a `w:sym` element.
pub(crate) fn read_symbol_char(
    reader: &mut PartReader,
    node: NodeId,
) -> Option<(char, Option<String>)> {
    let doc = reader.doc;
    let ch = reader
        .hex(node, "char", numbers::SHORT_HEX)
        .and_then(char::from_u32)?;
    let font = doc.attribute(node, Some(W), "font").map(str::to_owned);
    Some((ch, font))
}

/// A run of one symbol character (`w:sym`): the character `w:char`, in hexadecimal, in the
/// font `w:font`, with the other properties of the run that holds it.
fn read_symbol(reader: &mut PartReader, node: NodeId, run: &Run) -> Option<Run> {
    let (ch, font) = read_symbol_char(reader, node)?;
    Some(symbol_run(run, ch, font))
}

/// Reads one character of Word's symbol extension (`w16se:symEx`), such as an emoji, as a
/// `w:sym`, but `w16se:char` also takes the characters above U+FFFF. Without a valid one nothing
/// is drawn, with a warning.
fn read_symbol_extension(
    reader: &mut PartReader,
    node: NodeId,
    runs: &mut Vec<Run>,
    run: &mut Run,
) {
    let doc = reader.doc;
    let ch = reader
        .or_missing_in(node, (Some(W16SE), "char"), |value| {
            u32::try_from(numbers::hex(value)?).ok()
        })
        .and_then(char::from_u32);
    let Some(ch) = ch else {
        reader.feature_not_supported(Feature::SymbolExtension);
        return;
    };
    let font = doc.attribute(node, Some(W16SE), "font").map(str::to_owned);
    push_symbol(symbol_run(run, ch, font), runs, run);
}

/// A run of the symbol character `ch` in the font `font`, with the other properties of `run`.
fn symbol_run(run: &Run, ch: char, font: Option<String>) -> Run {
    let mut props = run.props.clone();
    if let Some(font) = font {
        let is_symbol = f_office_fonts::SymbolFont::of(&font).is_some();
        let font = FontRef::Name(font);
        props.font_ascii = Some(font.clone());
        props.font_hansi = Some(font.clone());
        if !is_symbol && ch > '\u{FF}' {
            props.font_east_asia = Some(Box::new(font.clone()));
            props.font_cs = Some(Box::new(font));
        }
    }
    run.part(props, vec![Content::Text(ch.to_string())])
}

/// Merges a `w:rPr` element onto `run` in document order, flushing any earlier content of the
/// run first so a later `w:rPr` applies only to content that follows it.
fn read_run_props(reader: &mut PartReader, child: NodeId, runs: &mut Vec<Run>, run: &mut Run) {
    let doc = reader.doc;
    if run
        .content
        .iter()
        .any(|content| !matches!(content, Content::RemovedEdge))
    {
        let rest = run.part(run.props.clone(), Vec::new());
        runs.push(std::mem::replace(run, rest));
    }
    run.props.read_into(reader, child);
    run.record.read_into(doc, child);
    run.format_change = super::RunChange::read(reader, child, &run.props);
    if let Some(style) = doc
        .child(child, W, "rStyle")
        .and_then(|s| doc.attribute(s, Some(W), "val"))
    {
        run.style = Some(style.to_owned());
    }
}

fn read_run_child(reader: &mut PartReader, child: NodeId, runs: &mut Vec<Run>, run: &mut Run) {
    let doc = reader.doc;
    {
        let Some(element) = doc.element(child) else {
            return;
        };
        let local = element.name.local;
        match local {
            // Alternate content offers choices, such as DrawingML shapes, and a fallback for
            // older readers (ECMA-376 Part 3).
            "AlternateContent" if doc.is(child, MC, "AlternateContent") => {
                reader.with_xml_space(child, |reader| {
                    if let Some(branch) = shown_branch(reader, child) {
                        reader.with_xml_space(branch, |reader| {
                            for inner in doc.child_elements(branch) {
                                read_run_child(reader, inner, runs, run);
                            }
                        });
                    }
                });
            }
            "rPr" => read_run_props(reader, child, runs, run),
            local if is_run_text(local) => read_text(reader, child, runs, run),
            "noBreakHyphen" => push_text(run, &crate::text::NON_BREAKING_HYPHEN.to_string()),
            "softHyphen" => push_text(run, &crate::text::SOFT_HYPHEN.to_string()),
            "tab" => run.content.push(Content::Tab),
            "ptab" => run.content.push(Content::PositionTab {
                kind: reader
                    .enumeration(child, "alignment", PTAB_ALIGNMENT)
                    .unwrap_or(TabKind::Left),
                leader: reader.enumeration(child, "leader", PTAB_LEADER).flatten(),
            }),
            "cr" => run.content.push(Content::LineBreak),
            "br" => run.content.push(read_break(reader, child)),
            "instrText" | "delInstrText" => run
                .content
                .push(Content::FieldCode(doc.text_content(child))),
            "pict" | "object" => run.content.extend(crate::vml::read(reader, child)),
            // Ink is left out with a warning.
            "contentPart" if doc.is(child, W14, "contentPart") => {
                reader.drawing_skipped(Drawing::Shape, Reason::Unsupported);
            }
            "symEx" if doc.is(child, W16SE, "symEx") => {
                read_symbol_extension(reader, child, runs, run);
            }
            "drawing" => {
                run.content.extend(read_inline(reader, child));
                run.content.extend(
                    crate::floating::read_anchor(reader, child)
                        .map(|floating| Content::Floating(Box::new(floating))),
                );
            }
            "footnoteReference" => run.content.extend(NoteId::read(reader, child).map(|id| {
                reader.note_reference(crate::NoteKind::Footnote, id);
                Content::FootnoteReference(id, super::NoteMark::read(doc, child))
            })),
            "footnoteRef" => run.content.push(Content::FootnoteMark),
            "commentReference" => run.content.extend(
                doc.attribute(child, Some(W), "id")
                    .map(|id| Content::CommentAnchor(id.to_owned())),
            ),
            "endnoteReference" => run.content.extend(NoteId::read(reader, child).map(|id| {
                reader.note_reference(crate::NoteKind::Endnote, id);
                Content::EndnoteReference(id, super::NoteMark::read(doc, child))
            })),
            "endnoteRef" => run.content.push(Content::EndnoteMark),
            "annotationRef" => run.content.push(Content::CommentMark),
            "separator" => run.content.push(Content::Separator),
            "continuationSeparator" => run.content.push(Content::ContinuationSeparator),
            "fldChar" => match reader.enumeration(child, "fldCharType", FIELD_CHAR) {
                Some(FieldChar::Begin) => {
                    run.content.push(Content::FieldBegin);
                    if field_locked(doc, child) {
                        run.content.push(Content::FieldLock);
                    }
                    run.content
                        .extend(read_check_box(reader, child).map(Content::CheckBox));
                    run.content
                        .extend(read_drop_down(reader, child).map(Content::DropDown));
                }
                Some(FieldChar::Separate) => run.content.push(Content::FieldSeparate),
                Some(FieldChar::End) => run.content.push(Content::FieldEnd),
                None => {}
            },
            "ruby" => read_ruby(reader, child, runs, run),
            // The children of [`WARNED_RUN_CHILDREN`] are left out with a warning. Word's mark
            // of a page break of its last layout (`w:lastRenderedPageBreak`) draws nothing, as
            // F-Office lays the pages out again. Any other element, such as one of another
            // namespace, is left out without a warning too.
            _ => warn_of_left_out_run_child(reader, child, local),
        }
    }
}

/// Reads a phonetic guide (`w:ruby`) in `run` into runs of its own after the runs of `run`'s
/// content so far, which go to `runs`: a mark of its start, the runs of its base text
/// (`w:rubyBase`), a mark of its guide text, the runs of its guide text (`w:rt`), each raised by
/// the guide's `w:hpsRaise` over its own raise and sized by its `w:hps` in place of their own
/// sizes, and a mark of its end. The marks draw nothing;
/// the layout places the guide text over the base text. Word sizes the line of a guide as it
/// sizes the line of its guide text raised so, beside its base text.
fn read_ruby(reader: &mut PartReader, node: NodeId, runs: &mut Vec<Run>, run: &mut Run) {
    let doc = reader.doc;
    let rest = run.part(run.props.clone(), Vec::new());
    let before = std::mem::replace(run, rest);
    if !before.content.is_empty() {
        runs.push(before);
    }
    let guide_props = doc.child(node, W, "rubyPr");
    let align = guide_props
        .and_then(|props| doc.child(props, W, "rubyAlign"))
        .and_then(|align| reader.enumeration(align, "val", RUBY_ALIGN))
        .unwrap_or_default();
    let raise = guide_props
        .and_then(|props| doc.child(props, W, "hpsRaise"))
        .and_then(|raise| reader.half_points(raise, "val"))
        .and_then(Length::from_half_points)
        .unwrap_or(Length::ZERO);
    let size = guide_props
        .and_then(|props| doc.child(props, W, "hps"))
        .and_then(|size| reader.font_size(size, "val"));
    let mark = |mark| run.part(run.props.clone(), vec![Content::Ruby(mark)]);
    runs.push(mark(RubyMark::Start(align)));
    runs.extend(ruby_text_runs(reader, doc.child(node, W, "rubyBase")));
    runs.push(mark(RubyMark::Guide));
    for mut guide in ruby_text_runs(reader, doc.child(node, W, "rt")) {
        guide.props.position = Some(guide.props.position.unwrap_or(Length::ZERO) + raise);
        if size.is_some() {
            guide.props.size = size;
            guide.props.size_cs = size;
        }
        runs.push(guide);
    }
    runs.push(mark(RubyMark::End));
}

/// The runs of the base text or the guide text `part` of a phonetic guide: the runs (`w:r`)
/// that it holds, in order.
fn ruby_text_runs(reader: &mut PartReader, part: Option<NodeId>) -> Vec<Run> {
    let doc = reader.doc;
    let mut runs = Vec::new();
    for child in part.into_iter().flat_map(|part| doc.child_elements(part)) {
        if doc.is(child, W, "r") {
            runs.extend(read_run(reader, child));
        }
    }
    runs
}

/// The alignments of a phonetic guide's text over its base text (`w:rubyAlign`, ECMA-376 Part
/// 1, 17.18.75). Horizontal text takes `rightVertical` as `right`.
const RUBY_ALIGN: &Values<RubyAlign> = &Values::new(&[
    own("center", RubyAlign::Center),
    own("distributeLetter", RubyAlign::DistributeLetter),
    own("distributeSpace", RubyAlign::DistributeSpace),
    own("left", RubyAlign::Left),
    own("right", RubyAlign::Right),
    another("rightVertical", RubyAlign::Right),
]);

/// The children of a run that F-Office leaves out with a warning of their feature: a page
/// number or a part of the date as an element, not as a field.
const WARNED_RUN_CHILDREN: [(&str, Feature); 7] = [
    ("pgNum", Feature::PageNumberElement),
    ("dayShort", Feature::DateBlock),
    ("dayLong", Feature::DateBlock),
    ("monthShort", Feature::DateBlock),
    ("monthLong", Feature::DateBlock),
    ("yearShort", Feature::DateBlock),
    ("yearLong", Feature::DateBlock),
];

/// Keeps the warning of the run child `child` of the local name `local` when it is one of
/// [`WARNED_RUN_CHILDREN`].
fn warn_of_left_out_run_child(reader: &mut PartReader, child: NodeId, local: &str) {
    let feature = WARNED_RUN_CHILDREN
        .iter()
        .find(|(name, _)| *name == local)
        .map(|&(_, feature)| feature);
    if let Some(feature) = feature.filter(|_| reader.doc.is(child, W, local)) {
        reader.feature_not_supported(feature);
    }
}

/// ECMA-376 Part 1, 17.16: the lock is an on/off attribute of the field start.
fn field_locked(doc: &Document, node: NodeId) -> bool {
    doc.attribute(node, Some(W), "fldLock")
        .is_some_and(|value| on_off::read(value) == Some(true))
}

/// Reads the check box of a form field from its start (`w:fldChar` with `w:ffData`). ECMA-376
/// Part 1, 17.16.7 and 17.16.11: `w:checked` gives the state, else `w:default`, and both are
/// on/off values whose `w:val` defaults to on.
fn read_check_box(reader: &mut PartReader, begin: NodeId) -> Option<super::CheckBox> {
    let doc = reader.doc;
    let check_box = doc.child(doc.child(begin, W, "ffData")?, W, "checkBox")?;
    let on = |name: &str| {
        doc.child(check_box, W, name)
            .map(|node| on_off::element(doc, node, W))
    };
    // A size in half points (`ST_HpsMeasure`), read as the run sizes are.
    let size = doc
        .child(check_box, W, "size")
        .and_then(|node| reader.half_points(node, "val"));
    Some(super::CheckBox {
        size,
        checked: on("checked").or_else(|| on("default")).unwrap_or(false),
    })
}

/// Reads the entry that a drop-down form field shows from its start (`w:fldChar` with
/// `w:ffData`). ECMA-376 Part 1, 17.16: `w:ddList` lists the entries (`w:listEntry`), and the
/// index from 0 of `w:result`, else of `w:default`, else 0 selects one. An index past the list
/// counts as missing.
fn read_drop_down(reader: &mut PartReader, begin: NodeId) -> Option<String> {
    let doc = reader.doc;
    let list = doc.child(doc.child(begin, W, "ffData")?, W, "ddList")?;
    let entries: Vec<&str> = doc
        .children(list)
        .iter()
        .filter(|&&node| doc.is(node, W, "listEntry"))
        .filter_map(|&node| crate::reader::val(doc, node))
        .collect();
    let range = numbers::indices(entries.len());
    let mut index = |name: &str| {
        let node = doc.child(list, W, name)?;
        reader.number::<usize>(node, "val", range.clone())
    };
    let selected = index("result").or_else(|| index("default")).unwrap_or(0);
    entries.get(selected).map(|entry| (*entry).to_owned())
}

/// Reads the size of an inline drawing (`wp:inline`): its box plus the effect extent on each
/// side. The box is the extent, or for a rotated picture the box that the target gives it
/// (`TurnedPictures::turned_box`), with the picture's frame at its centre. A floating drawing
/// (`wp:anchor`) takes no room on the line.
fn read_inline(reader: &mut PartReader, drawing: NodeId) -> Option<Content> {
    let doc = reader.doc;
    let inline = doc.child(drawing, WP, "inline")?;
    let (
        [raw_width, raw_height],
        Edges {
            left,
            top,
            right,
            bottom,
        },
    ) = crate::floating::extents(reader, inline);
    // Word truncates `wp:extent` toward zero to whole twips for layout room and drawn shapes,
    // while keeping the raw EMU aspect ratio when fitting a picture inside whole twips.
    let twip = Length::UNITS_PER_TWIP;
    let (cx, cy) = (
        raw_width.toward_zero_whole(twip),
        raw_height.toward_zero_whole(twip),
    );
    let rotation = crate::picture::rotation(doc, inline);
    let (box_width, box_height) = reader.turned_pictures().turned_box((cx, cy), rotation);
    // Each value reads within `f_office_drawingml::COORDINATE_LIMIT`; the sums are taken as
    // lengths, which hold them also beyond that range.
    let width = (box_width + left + right).max(Length::ZERO);
    let height = (box_height + top + bottom).max(Length::ZERO);
    // The picture lies inside the effect extent, its frame centred in the box. Word truncates
    // `left` and `top` toward zero to whole twips when placing the picture, while keeping raw
    // EMU values in the drawing's layout room (`width` and `height`).
    let frame_left = left.toward_zero_whole(twip) + (box_width - cx).div_round(2);
    let frame_top = top.toward_zero_whole(twip) + (box_height - cy).div_round(2);
    let picture = Edges::placed(frame_left, frame_top, raw_width, raw_height)
        .and_then(|frame| Picture::read(reader, inline, frame));
    // A shape takes the same room, and shows its look and its text box in its box.
    let shape = picture
        .is_none()
        .then(|| crate::floating::read_inline_shape(reader, inline, cx, cy))
        .flatten()
        .map(|shape| InlineDrawing {
            width,
            height,
            left,
            top,
            shape,
            drops: false,
            rule: None,
            anchor_locked: false,
            extent: Some(cy),
        });
    Some(match shape {
        Some(drawing) => Content::Drawing(Rc::new(drawing)),
        None => Content::Object {
            width,
            height,
            picture: picture.map(Box::new),
            extent: Some(box_height),
        },
    })
}

/// The text of a `w:t` or `w:delText` element as layout reads it, with the byte offset in
/// `trimmed` corresponding to each character boundary of `text`.
pub(crate) struct ElementText {
    /// Whether `xml:space="preserve"` is in effect on this element.
    pub(crate) preserve: bool,
    /// The bytes of XML whitespace that the trimming took from the start of the element's text.
    pub(crate) lead: usize,
    /// Raw XML text with leading and trailing XML whitespace (`' '`, `'\t'`, `'\n'`, `'\r'`)
    /// trimmed when `!preserve`.
    pub(crate) trimmed: String,
    /// Displayed text after line-end/non-preserved-tab normalization and canonical mark
    /// composition (joining each character and following combining marks with canonical combining
    /// class above 0 where Unicode's composition table has a precomposed character). Literal
    /// `'\t'` characters stay in `text` when `preserve` holds.
    pub(crate) text: String,
    /// `(text_byte, trimmed_byte)` at every character boundary of `text`, ending with
    /// `(text.len(), trimmed.len())`.
    boundaries: Vec<(usize, usize)>,
}

impl ElementText {
    /// The UTF-8 character boundary of `self.text` at the byte `trimmed_byte` of `self.trimmed`:
    /// the last boundary whose bytes in `self.trimmed` start at or before it.
    pub(crate) fn text_offset(&self, trimmed_byte: usize) -> usize {
        let index = self
            .boundaries
            .partition_point(|&(_, trimmed)| trimmed <= trimmed_byte);
        index
            .checked_sub(1)
            .and_then(|at| self.boundaries.get(at))
            .map_or(0, |&(text, _)| text)
    }

    /// Byte offset in `self.trimmed` corresponding to UTF-8 character boundary `text_byte` in
    /// `self.text`.
    pub(crate) fn raw_offset(&self, text_byte: usize) -> usize {
        let index = self
            .boundaries
            .binary_search_by_key(&text_byte, |&(t, _)| t)
            .unwrap_or_else(|i| i);
        self.boundaries
            .get(index)
            .map_or(self.trimmed.len(), |&(_, r)| r)
    }
}

/// Normalizes line ends (and tabs when `!preserve`) to ASCII spaces and joins each character with
/// following combining marks (canonical combining class above 0) into the precomposed character of
/// Unicode's composition table where one exists, returning the resulting text and the
/// `(text_byte, trimmed_byte)` boundary pairs ending at `(text.len(), trimmed.len())`.
fn compose_marks(trimmed: &str, preserve: bool) -> (String, Vec<(usize, usize)>) {
    let mut text = String::with_capacity(trimmed.len());
    let mut boundaries = Vec::with_capacity(trimmed.len() + 1);
    let mut last: Option<(char, usize)> = None;
    for (start, ch) in trimmed.char_indices() {
        let ch = match ch {
            '\n' | '\r' => ' ',
            '\t' if !preserve => ' ',
            _ => ch,
        };
        if let Some((previous, prev_start)) = last {
            let mark = unicode_normalization::char::canonical_combining_class(ch) > 0;
            if let Some(composed) =
                unicode_normalization::char::compose(previous, ch).filter(|_| mark)
            {
                last = Some((composed, prev_start));
                continue;
            }
            boundaries.push((text.len(), prev_start));
            text.push(previous);
        }
        last = Some((ch, start));
    }
    if let Some((previous, prev_start)) = last {
        boundaries.push((text.len(), prev_start));
        text.push(previous);
    }
    boundaries.push((text.len(), trimmed.len()));
    (text, boundaries)
}

/// Reads a `w:t` or `w:delText` element's text with the layout's `xml:space` trimming,
/// whitespace normalization, and canonical mark composition rules, tracking raw byte boundaries.
pub(crate) fn read_text_element<T: SourceTree>(
    tree: &T,
    node: T::Node,
    inherited_preserve: bool,
) -> ElementText {
    let raw = tree.text_content(node);
    let preserve = match tree.attribute(node, Some(XML), "space") {
        Some(space) => space == "preserve",
        None => inherited_preserve,
    };
    let (lead, trimmed) = if preserve {
        (0, raw)
    } else {
        let after_lead = raw.trim_start_matches(XML_WHITESPACE);
        (
            raw.len() - after_lead.len(),
            after_lead.trim_end_matches(XML_WHITESPACE).to_owned(),
        )
    };
    let (text, boundaries) = compose_marks(&trimmed, preserve);
    ElementText {
        preserve,
        lead,
        trimmed,
        text,
        boundaries,
    }
}

/// Reads a `w:t` or `w:delText` element into `run`.
///
/// With `xml:space="preserve"`, leading and trailing whitespace stay intact, line ends become
/// ASCII spaces, and each literal `U+0009` tab character becomes a tab item (`Content::Tab`).
/// Without `xml:space="preserve"`, leading and trailing XML whitespace (`' '`, `'\t'`, `'\n'`,
/// `'\r'`) are trimmed and remaining tabs and line ends become ASCII spaces without collapsing
/// runs of whitespace.
///
/// An element that the text element holds gives the run what the part's reading of such
/// elements says ([`crate::reader::settings::TextChildren`]): its text, the run content that it
/// names in its place, or nothing. Run content splits the text into pieces, and without
/// `xml:space="preserve"` only the start of the first piece and the end of the last are trimmed.
fn read_text(reader: &mut PartReader, child: NodeId, runs: &mut Vec<Run>, run: &mut Run) {
    let doc = reader.doc;
    if doc.child_elements(child).next().is_none() {
        let elem = read_text_element(doc, child, reader.preserve_space());
        push_text_with_tabs(run, elem.preserve, &elem.text);
        return;
    }
    let preserve = doc
        .attribute(child, Some(XML), "space")
        .map_or(reader.preserve_space(), |space| space == "preserve");
    let children = reader.text_children();
    let mut piece = TextPiece::new(preserve);
    for &node in doc.children(child) {
        match doc.kind(node) {
            Some(NodeKind::Text(text)) => piece.raw.push_str(text),
            Some(NodeKind::Element(element)) => {
                let local = element.name.local;
                match children.child(local, doc.is(node, W, local)) {
                    TextChild::Text => piece.raw.push_str(&doc.text_content(node)),
                    TextChild::RunContent => {
                        piece.push(run, false);
                        read_run_content(reader, node, runs, run);
                    }
                    TextChild::Paragraph => {
                        piece.push(run, false);
                        mark_nested_paragraph(node, runs, run);
                    }
                    TextChild::LeftOut => {}
                }
            }
            Some(NodeKind::Other(_)) | None => {}
        }
    }
    piece.push(run, true);
}

/// Ends `run`'s content so far at the paragraph `node` inside one of its text elements: the
/// content goes to `runs`, then a run that marks the paragraph ([`Run::nested_paragraph`]), and
/// `run` goes on after it with the same properties.
fn mark_nested_paragraph(node: NodeId, runs: &mut Vec<Run>, run: &mut Run) {
    let rest = run.part(run.props.clone(), Vec::new());
    let before = std::mem::replace(run, rest);
    if !before.content.is_empty() {
        runs.push(before);
    }
    runs.push(Run {
        nested_paragraph: Some(node),
        ..Run::default()
    });
}

/// The text of a text element between two pieces of run content that the element holds, or
/// between one and an end of the element.
struct TextPiece {
    /// Whether `xml:space="preserve"` is in effect on the element.
    preserve: bool,
    /// Whether the piece starts the element, before any run content.
    first: bool,
    /// The piece's text as the XML holds it.
    raw: String,
}

impl TextPiece {
    /// The first piece of an element with `xml:space="preserve"` in effect when `preserve`.
    const fn new(preserve: bool) -> Self {
        Self {
            preserve,
            first: true,
            raw: String::new(),
        }
    }

    /// Adds the piece's text to `run`, the last piece of the element when `last`, and starts
    /// the next piece. Without `xml:space="preserve"`, the first piece loses the whitespace at
    /// its start and the last at its end. A piece that is the whole element adds its text
    /// even when it is empty, as the element without pieces does.
    fn push(&mut self, run: &mut Run, last: bool) {
        let raw = std::mem::take(&mut self.raw);
        let whole = self.first && last;
        let mut text = raw.as_str();
        if !self.preserve {
            if self.first {
                text = text.trim_start_matches(XML_WHITESPACE);
            }
            if last {
                text = text.trim_end_matches(XML_WHITESPACE);
            }
        }
        self.first = false;
        if text.is_empty() && !whole {
            return;
        }
        let (text, _) = compose_marks(text, self.preserve);
        push_text_with_tabs(run, self.preserve, &text);
    }
}

/// The characters that XML counts as whitespace, which a text element without
/// `xml:space="preserve"` loses at its ends.
const XML_WHITESPACE: [char; 4] = [' ', '\t', '\n', '\r'];

/// Adds the displayed text `text` of a text element to `run`: with `xml:space="preserve"`
/// (`preserve`), each tab character becomes a tab item.
fn push_text_with_tabs(run: &mut Run, preserve: bool, text: &str) {
    if preserve && text.contains('\t') {
        for (index, part) in text.split('\t').enumerate() {
            if index > 0 {
                run.content.push(Content::Tab);
            }
            if !part.is_empty() {
                push_text(run, part);
            }
        }
    } else {
        push_text(run, text);
    }
}

fn push_text(run: &mut Run, text: &str) {
    if let Some(Content::Text(existing)) = run.content.last_mut() {
        existing.push_str(text);
    } else {
        run.content.push(Content::Text(text.to_owned()));
    }
}

/// The kind of a break (`ST_BrType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BreakKind {
    Page,
    Column,
    TextWrapping,
}

/// `ST_BrType`; a break without a kind breaks the line.
pub(super) const BREAK_KIND: &Values<BreakKind> = &Values::new(&[
    own("page", BreakKind::Page),
    own("column", BreakKind::Column),
    own("textWrapping", BreakKind::TextWrapping),
]);

/// `ST_BrClear`, as whether a line break clears both sides: a break that clears one side is
/// drawn as a plain line break.
pub(super) const BREAK_CLEAR: &Values<bool> = &Values::new(&[
    own("none", false),
    another("left", false),
    another("right", false),
    own("all", true),
]);

pub(crate) fn read_break(reader: &mut PartReader, node: NodeId) -> Content {
    match reader.enumeration(node, "type", BREAK_KIND) {
        Some(BreakKind::Page) => Content::PageBreak,
        Some(BreakKind::Column) => Content::ColumnBreak,
        _ if reader.enumeration(node, "clear", BREAK_CLEAR) == Some(true) => Content::ClearingBreak,
        _ => Content::LineBreak,
    }
}

/// The kind of a field character (`ST_FldCharType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldChar {
    /// The start of a field.
    Begin,
    /// The end of its instruction and the start of its result.
    Separate,
    /// The end of the field.
    End,
}

/// `ST_FldCharType`; a field character without a kind is left out.
pub(crate) const FIELD_CHAR: &Values<FieldChar> = &Values::new(&[
    own("begin", FieldChar::Begin),
    own("separate", FieldChar::Separate),
    own("end", FieldChar::End),
]);

/// `ST_PTabLeader` of a positional tab: the character that its leader repeats, if any. A
/// heavy leader, which a tab stop takes, is text outside this type and counts as missing, no
/// leader, where F-Office drew it as an underscore before.
pub(super) const PTAB_LEADER: &Values<Option<char>> = &Values::new(&[
    own("none", None),
    own("dot", Some('.')),
    own("hyphen", Some('-')),
    own("underscore", Some('_')),
    own("middleDot", Some('\u{b7}')),
]);

/// `ST_PTabAlignment` of a positional tab; a missing alignment is the left.
pub(super) const PTAB_ALIGNMENT: &Values<TabKind> = &Values::new(&[
    own("left", TabKind::Left),
    own("center", TabKind::Center),
    own("right", TabKind::Right),
]);

#[cfg(test)]
mod tests {
    use f_office_units::Length;
    use f_office_xml::{Document, Limits};

    use super::{ParagraphSlots, read_inline, read_paragraph, resolve_slots};
    use crate::body::{Content, Run};
    use crate::ns::{W, WP};
    use crate::props::{Alignment, ListLevel, ListRef};
    use crate::reader::PartReader;

    /// The paragraph that the `w:p` element at the root of `doc` gives as its own block.
    fn paragraph_of(doc: &Document) -> crate::body::Paragraph {
        let read = read_paragraph(&mut PartReader::new(doc), doc.root().unwrap());
        let crate::body::Block::Paragraph(paragraph) = read.own else {
            panic!("a paragraph gives a paragraph");
        };
        paragraph
    }

    #[test]
    fn merges_multiple_ppr_siblings_with_later_overriding_earlier() {
        let xml = format!(
            concat!(
                r#"<w:p xmlns:w="{w}">"#,
                r#"<w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:ind w:left="720"/></w:pPr>"#,
                r#"<w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="2"/></w:numPr><w:jc w:val="right"/><w:spacing w:after="240"/></w:pPr>"#,
                r#"<w:r><w:t>text</w:t></w:r></w:p>"#,
            ),
            w = W
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let paragraph = paragraph_of(&doc);
        assert_eq!(
            paragraph.props.numbering,
            Some(ListRef::Id(std::num::NonZeroU32::new(2).unwrap()))
        );
        assert_eq!(paragraph.props.numbering_level, Some(ListLevel::At(1)));
        assert_eq!(paragraph.props.indent_left, Length::from_twips(720));
        assert_eq!(paragraph.props.alignment, Some(Alignment::End));
        assert_eq!(
            paragraph.props.space_after(),
            Length::from_twips(240).unwrap()
        );
    }

    #[test]
    fn merges_leading_rpr_siblings_and_splits_run_on_later_rpr() {
        let xml = format!(
            concat!(
                r#"<w:p xmlns:w="{w}">"#,
                r#"<w:r><w:t>P2</w:t><w:rPr><w:sz w:val="48"/></w:rPr></w:r>"#,
                r#"<w:r><w:rPr><w:rStyle w:val="PlainBlue"/><w:sz w:val="36"/></w:rPr>"#,
                r#"<w:rPr><w:sz w:val="48"/></w:rPr><w:t>P5</w:t></w:r>"#,
                r#"<w:r><w:lastRenderedPageBreak/><w:rPr><w:sz w:val="48"/></w:rPr><w:t>P8</w:t></w:r>"#,
                r#"<w:r><w:t>A</w:t><w:rPr><w:sz w:val="48"/></w:rPr><w:t>B</w:t></w:r>"#,
                r#"</w:p>"#,
            ),
            w = W
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let paragraph = paragraph_of(&doc);
        let got: Vec<_> = paragraph
            .runs
            .iter()
            .map(|r| (&r.content[..], r.style.as_deref(), r.props.size))
            .collect();
        let text = |s: &str| [Content::Text(s.to_owned())];
        let expected = [
            (text("P2"), None, None),
            (text("P5"), Some("PlainBlue"), Some(48)),
            (text("P8"), None, Some(48)),
            (text("A"), None, None),
            (text("B"), None, Some(48)),
        ];
        let expected: Vec<_> = expected
            .iter()
            .map(|(c, style, size)| (&c[..], *style, *size))
            .collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn honors_xml_space_preserve_and_literal_tabs_in_text_runs() {
        let xml = format!(
            concat!(
                r#"<w:p xmlns:w="{w}">"#,
                r#"<w:r><w:t xml:space="preserve">&#x9;A&#x9;&#x9;B&#xA;C </w:t></w:r>"#,
                r#"<w:r><w:t> &#x9;D&#x9;&#x9;E&#xA;&#xD;F&#x9; </w:t></w:r>"#,
                r#"<w:r><w:t>   &#x9; </w:t></w:r>"#,
                r#"</w:p>"#,
            ),
            w = W
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let paragraph = paragraph_of(&doc);
        assert_eq!(
            paragraph.runs[0].content,
            vec![
                Content::Tab,
                Content::Text("A".into()),
                Content::Tab,
                Content::Tab,
                Content::Text("B C ".into()),
            ]
        );
        assert_eq!(
            paragraph.runs[1].content,
            vec![Content::Text("D  E  F".into())]
        );
        assert_eq!(
            paragraph.runs[2].content,
            vec![Content::Text(String::new())]
        );
    }

    #[test]
    fn inherits_xml_space_preserve_from_ancestors_and_honors_default_override() {
        let xml = format!(
            concat!(
                r#"<w:p xmlns:w="{w}" xml:space="preserve">"#,
                r#"<w:r><w:t> A&#x9;B </w:t></w:r>"#,
                r#"<w:r><w:t xml:space="default"> C&#x9;D </w:t></w:r>"#,
                r#"</w:p>"#,
            ),
            w = W
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let paragraph = paragraph_of(&doc);
        assert_eq!(
            paragraph.runs[0].content,
            vec![
                Content::Text(" A".into()),
                Content::Tab,
                Content::Text("B ".into()),
            ]
        );
        assert_eq!(paragraph.runs[1].content, vec![Content::Text("C D".into())]);
    }

    #[test]
    fn sizes_an_inline_drawing_whose_extents_add_up_beyond_the_range_of_a_length() {
        // The extent and the effect extents at each side are each the largest coordinate,
        // which is a length; their sum is three times as much, beyond the range of a length.
        let most = f_office_drawingml::COORDINATE_LIMIT;
        let xml = format!(
            r#"<w:drawing xmlns:w="{W}" xmlns:wp="{WP}"><wp:inline><wp:extent cx="{most}" cy="914400"/><wp:effectExtent l="{most}" t="0" r="{most}" b="0"/></wp:inline></w:drawing>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let drawing = read_inline(&mut PartReader::new(&doc), doc.root().unwrap());
        let Some(Content::Object { width, height, .. }) = drawing else {
            panic!("{drawing:?}");
        };
        assert_eq!(width, Length::from_emus(most).unwrap() * 3);
        assert_eq!(height, Length::from_emus(914_400).unwrap());
    }

    /// The text of each run of `runs`, which holds one text alone.
    fn texts(runs: &[Run]) -> Vec<String> {
        (runs.iter())
            .map(|run| match run.content.as_slice() {
                [Content::Text(text)] => text.clone(),
                other => panic!("not one text: {other:?}"),
            })
            .collect()
    }

    /// A run of the text `text` alone.
    fn text_run(text: &str) -> Run {
        Run {
            content: vec![Content::Text(text.into())],
            ..Run::default()
        }
    }

    #[test]
    fn keeps_the_list_of_the_runs_of_a_paragraph_without_equations() {
        let doc = Document::parse(
            format!(r#"<w:p xmlns:w="{W}"/>"#).as_bytes(),
            &Limits::default(),
        )
        .unwrap();
        let mut slots = ParagraphSlots::default();
        slots.push_run(text_run("a"));
        slots.push_run(text_run("b"));
        let list = slots.runs.as_ptr();
        let runs = resolve_slots(&mut PartReader::new(&doc), slots);
        assert_eq!(runs.as_ptr(), list);
        assert_eq!(texts(&runs), ["a", "b"]);
    }

    #[test]
    fn orders_the_runs_by_their_slots_where_a_run_is_inserted_before_another() {
        let doc = Document::parse(
            format!(r#"<w:p xmlns:w="{W}"/>"#).as_bytes(),
            &Limits::default(),
        )
        .unwrap();
        let mut slots = ParagraphSlots::default();
        slots.push_run(text_run("b"));
        slots.insert_run(0, text_run("a"));
        let runs = resolve_slots(&mut PartReader::new(&doc), slots);
        assert_eq!(texts(&runs), ["a", "b"]);
    }
}
