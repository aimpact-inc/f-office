//! Phase 2 of the Office Math pipeline: single-pass spacing and [`Run`] emission over typed
//! [`MathPart`] / [`MathItem`] trees.
//!
//! This module intentionally does not import `f_office_xml` or `PartReader`: every spacing rule
//! (operator spacing, trailing operator omission, postfix signs, punctuation and ellipsis spacing,
//! comma-space swallowing, fraction/n-ary/function/delimiter/box thin spaces, and adjacent
//! `m:oMath` continuation) is resolved purely from the typed IR in [`super::atoms`].

use crate::body::{
    AccentMark, BarMark, BaseBox, CellJustification, Content, GridKind, GroupChrMark, GrownMark,
    LimitMark, MathBoxMark, MatrixMark, NaryMark, ROOT_SIGN, RadicalMark, Run, ScriptMark,
    ScriptSide, SlashKind, SlashMark, StackMark, mark_change,
};
use crate::props::{Limit, MathDelimiter, MathScript, MathStyle};
use crate::text::OPERATOR_BREAK_SPACE;

use super::atoms::{
    AccentAtom, BarAtom, BorderBoxAtom, ControlStyle, DelimiterAtom, EquationKind, FractionAtom,
    FractionKind, FunctionAtom, GridAtom, GroupChrAtom, LetterStyle, LimitAtom, LimitBaseSpace,
    MathBoxAtom, MathItem, MathPart, MathRunAtom, NaryAtom, NaryLayout, ParsedEquation,
    PhantomAtom, PhantomHide, PreScriptAtom, RadicalAtom, ScriptAtom, ScriptChild, ScriptParts,
    ScriptedPart, StructureAtom, StructureKind, symbol, text_run,
};
use super::classes::{OperatorClass, operator_class};
use super::{
    EM_QUAD, EN_QUAD, FRACTION_SLASH, HAIR_SPACE, OPERATOR_SPACE, THIN_SPACE, letter, shown,
};

/// The invisible placeholder glyph (DOTTED SQUARE, U+2B1A) reserved for an unhidden empty math
/// argument slot so it keeps its horizontal and vertical room without drawing ink.
const EMPTY_PLACEHOLDER: char = '\u{2B1A}';

/// A vertical bar, which closes an operand after an operand and opens one elsewhere.
const BAR: char = '|';

/// The multiplication sign, after which a line does not break when it has no operand before it.
const HELD_LEADING: char = '\u{00D7}';

/// The midline and the horizontal ellipsis, which take a thin space on each side between operands.
const ELLIPSES: [char; 2] = ['\u{22EF}', '\u{2026}'];

/// The punctuation marks after which Word puts a thin space before an operand outside script
/// style: Unicode's math class punctuation (including invisible separator `U+2063`), with `!` and `‼`.
const SPACED_MARKS: [char; 10] = [
    ',', ';', ':', '.', '?', '!', '\u{203C}', '\u{00A1}', '\u{00BF}', '\u{2063}',
];

/// The space on each side of a relation: 5/18 em, as a medium mathematical space (4/18 em) and a
/// hair space (1/18 em).
const RELATION_SPACE: [char; 2] = [OPERATOR_SPACE, HAIR_SPACE];

/// Running state threaded across consecutive adjacent inline `m:oMath` equations in a paragraph.
#[derive(Clone, Copy, Default)]
pub(crate) struct EquationChain {
    state: PrevState,
}

impl EquationChain {
    /// Resets the chain when a drawn non-math run or container boundary separates equations.
    pub(crate) fn reset(&mut self) {
        self.state = PrevState::default();
    }
}

/// Emits [`Run`]s for a [`ParsedEquation`], continuing `chain` across adjacent inline `m:oMath`
/// equations and peeking `next` (the immediately following adjacent inline `m:oMath`, if any)
/// for trailing-operator and cross-equation punctuation spacing.
pub(crate) fn emit_equation(
    eq: &ParsedEquation,
    chain: &mut EquationChain,
    next: Option<&ParsedEquation>,
    runs: &mut Vec<Run>,
) {
    match eq.kind {
        EquationKind::Inline => {
            let next_items = next.map_or(&[][..], |n| n.part.items.as_slice());
            let outer_next = next_after_in_items(next_items, NextAfter::End);
            let ctx = PartEmitContext {
                script: eq.script,
                outer_next,
                next_peer: next_items.first(),
                next_peer_tail: next_items.get(1..).unwrap_or(&[]),
                part_end: PartEnd::EquationEnd,
                outer_script_followed: false,
            };
            emit_part(&eq.part, &ctx, &mut chain.state, None, runs);
        }
        EquationKind::Container => {
            chain.reset();
            let mut local = PrevState::default();
            let ctx = PartEmitContext::equation(eq.script);
            emit_part(&eq.part, &ctx, &mut local, None, runs);
        }
    }
}

/// What immediately precedes the current position in a math part, maintained in O(1) during
/// Phase 2 emission instead of scanning already-emitted [`Run`]s backwards.
/// Operand status of the last significant item before the current position.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum OperandState {
    #[default]
    None,
    Operand,
    Ellipsis,
}

/// Math-space status at the end of the emitted output.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TrailingSpace {
    #[default]
    None,
    /// Ended in a math space (or a math space followed by literal `' '` spaces).
    Math,
    /// Ended directly in `THIN_SPACE`.
    Thin,
}

/// Whether the immediately preceding emitted item was `GrownMark::End`, storing its fence size.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum GrownEnd {
    #[default]
    None,
    After(Option<i64>),
}

#[derive(Clone, Copy, Default)]
struct PrevState {
    operand: OperandState,
    /// Immediately preceding raw item (not skipping `' '`) was a `Sign` or `Relation`, raising
    /// `U+2026` to `U+22EF`.
    after_midline_trigger: bool,
    trailing_space: TrailingSpace,
    /// Last non-math-space text character in this part (for decimal `.5`/`,5` detection).
    last_char: Option<char>,
    /// Whether a following fraction should take a leading thin space.
    wants_fraction_space: bool,
    after_grown_end: GrownEnd,
    preceding: Preceding,
    /// Trailing non-normal comma/period state for cross-run space swallowing.
    trailing_punct: TrailingPunct,
}

/// What the immediately preceding emitted text was, for the thin space before a structure
/// after it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Preceding {
    #[default]
    Other,
    /// A unary `Sign` (`+`, `−`, `±`, `∓`).
    UnarySign,
    /// The literal spaces of a run whose border shows or frames it, after which the math starts
    /// as at the start of the equation, but for an operator after them, which keeps the class of
    /// one after an operand.
    Edge,
}

/// Cross-run punctuation state carried from the end of one non-normal math run to the next.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TrailingPunct {
    #[default]
    None,
    /// Ended in `,`.
    Comma,
    /// Ended in `, ` (trailing space already omitted because the next run completes `,  `).
    CommaSpace,
    /// Ended in `.`.
    Period,
}

impl PrevState {
    const fn after_operand(&self) -> bool {
        !matches!(self.operand, OperandState::None)
    }

    const fn ends_with_math_space(&self) -> bool {
        !matches!(self.trailing_space, TrailingSpace::None)
    }

    const fn ends_with_thin_space(&self) -> bool {
        matches!(self.trailing_space, TrailingSpace::Thin)
    }

    const fn after_unary_sign(&self) -> bool {
        matches!(self.preceding, Preceding::UnarySign)
    }

    fn restore_operand(&mut self, was_operand: bool) {
        self.operand = if was_operand {
            if matches!(self.operand, OperandState::Ellipsis) {
                OperandState::Ellipsis
            } else {
                OperandState::Operand
            }
        } else {
            OperandState::None
        };
    }

    /// Updates state after a closed structure boundary mark (`Stack`, `Matrix`, `Slash`, `Limit`,
    /// `GroupChr`, `MathBox`, `LineBreak`).
    fn on_closed_mark(&mut self, ends_operand: bool) {
        self.operand = if ends_operand {
            OperandState::Operand
        } else {
            OperandState::None
        };
        self.after_midline_trigger = false;
        self.trailing_space = TrailingSpace::None;
        self.last_char = None;
        self.wants_fraction_space = ends_operand;
        self.after_grown_end = GrownEnd::None;
        self.preceding = Preceding::Other;
        self.trailing_punct = TrailingPunct::None;
    }

    /// Marks the end of a completed structure (`m:nary`, `m:func`, non-`opEmu` `m:box`, or
    /// open-ended `m:d`) whose inner part was emitted directly into `self`, so the structure acts
    /// as an operand atom to whatever follows it without erasing any trailing math space.
    fn finish_operand_structure(&mut self) {
        self.operand = OperandState::Operand;
        self.after_midline_trigger = false;
        self.last_char = None;
        if !self.ends_with_math_space() {
            self.wants_fraction_space = true;
        }
        self.preceding = Preceding::Other;
        self.trailing_punct = TrailingPunct::None;
    }

    /// Updates state after the literal spaces of a run whose border shows or frames it, which
    /// stand as an edge of the equation: the math after them starts as at the equation's start,
    /// and they count as an operand for the class of an operator after them.
    fn on_edge(&mut self) {
        *self = Self {
            preceding: Preceding::Edge,
            ..Self::default()
        };
    }

    /// Updates state after an emitted text piece (math run or control symbol).
    fn on_text(&mut self, text: &str, is_normal: bool) {
        self.on_text_with_unary(text, is_normal, false);
    }

    fn on_text_with_unary(&mut self, text: &str, is_normal: bool, unary_leading_sign: bool) {
        if text.is_empty() {
            return;
        }
        self.after_grown_end = GrownEnd::None;
        let mut seen_non_space = false;
        for ch in text.chars() {
            let force_unary = unary_leading_sign && !seen_non_space && ch != ' ';
            if ch != ' ' {
                seen_non_space = true;
            }
            self.on_emitted_char(ch, force_unary);
        }
        if is_normal {
            // A space of normal text is a character of the text, never a math space.
            self.trailing_space = TrailingSpace::None;
            self.trailing_punct = TrailingPunct::None;
        } else {
            self.trailing_punct = trailing_punct_of(text, self.trailing_punct);
        }
    }

    /// Updates state after an emitted single spacing character (clears `after_grown_end` and
    /// `trailing_punct`, matching `runs.push(space)`).
    fn on_space(&mut self, ch: char) {
        self.after_grown_end = GrownEnd::None;
        self.trailing_punct = TrailingPunct::None;
        self.on_emitted_char(ch, false);
    }

    fn on_emitted_char(&mut self, ch: char, force_unary: bool) {
        self.update_trailing_space(ch);
        if !is_math_space(ch) {
            self.last_char = Some(ch);
        }
        if !matches!(ch, OPERATOR_SPACE | OPERATOR_BREAK_SPACE | HAIR_SPACE) {
            self.after_midline_trigger = midline_ellipsis_trigger(ch);
        }
        self.preceding = if (!self.after_operand() || force_unary)
            && operator_class(ch) == Some(OperatorClass::Sign)
        {
            Preceding::UnarySign
        } else {
            Preceding::Other
        };
        self.update_operand(ch);
    }

    fn update_trailing_space(&mut self, ch: char) {
        if ch == THIN_SPACE {
            self.trailing_space = TrailingSpace::Thin;
            self.wants_fraction_space = false;
        } else if ch == ' ' {
            if self.trailing_space == TrailingSpace::Thin {
                self.trailing_space = TrailingSpace::Math;
            }
        } else {
            self.trailing_space = if is_math_space(ch) {
                TrailingSpace::Math
            } else {
                TrailingSpace::None
            };
            self.wants_fraction_space = fraction_space_after_char(ch);
        }
    }

    fn update_operand(&mut self, ch: char) {
        if is_math_space(ch) || ch == ' ' {
            return;
        }
        if ELLIPSES.contains(&ch) {
            self.operand = OperandState::Ellipsis;
        } else if ch != BAR {
            self.operand = if ends_operand(ch) {
                OperandState::Operand
            } else {
                OperandState::None
            };
        }
    }

    fn before_run(&self) -> BeforeRun {
        match self.operand {
            OperandState::Ellipsis => BeforeRun::Ellipsis,
            OperandState::Operand => BeforeRun::Operand,
            OperandState::None => match self.trailing_punct {
                TrailingPunct::Comma => BeforeRun::Comma,
                TrailingPunct::CommaSpace => BeforeRun::CommaSpace,
                TrailingPunct::Period => BeforeRun::Period,
                TrailingPunct::None if self.after_midline_trigger => BeforeRun::MidlineTrigger,
                TrailingPunct::None => BeforeRun::Other,
            },
        }
    }
}

fn trailing_punct_of(text: &str, prev: TrailingPunct) -> TrailingPunct {
    let mut state = prev;
    for ch in text.chars() {
        state = match ch {
            ',' => TrailingPunct::Comma,
            '.' => TrailingPunct::Period,
            ' ' if state == TrailingPunct::Comma => TrailingPunct::CommaSpace,
            _ => TrailingPunct::None,
        };
    }
    state
}

/// What follows an operator after skipping ASCII `' '` characters across sibling items or into an
/// immediately adjacent `m:oMath`.
#[derive(Clone, Copy)]
enum NextAfter {
    /// No non-space math content follows.
    End,
    /// A non-`m:r` math structure, an `m:nor` run, or a soft outer continuation.
    Operand,
    /// An `m:box` with `m:opEmu`: stops trailing operator space without turning a preceding sign
    /// into a postfix sign.
    OpEmu,
    /// A math run character `ch` (after [`shown`]), with the immediately following character (if
    /// any) to distinguish decimal `.5`/`,5` and end-of-part `.`.
    Char(char, Option<char>),
}

impl NextAfter {
    const fn from_continued(continued: bool) -> Self {
        if continued { Self::Operand } else { Self::End }
    }

    const fn is_some(self) -> bool {
        !matches!(self, Self::End)
    }

    const fn first_char_hint(self) -> Option<char> {
        match self {
            Self::End => None,
            Self::Operand | Self::OpEmu => Some('x'),
            Self::Char(ch, _) => Some(ch),
        }
    }

    fn stops_after(self) -> bool {
        match self {
            Self::OpEmu => true,
            Self::Char(ch, after) => {
                leads(ch) || is_operator_close_fence(ch) || is_stop_punctuation(ch, after)
            }
            Self::End | Self::Operand => false,
        }
    }

    fn is_postfix_sign(self) -> bool {
        let Self::Char(ch, after) = self else {
            return false;
        };
        relation(ch)
            || is_operator_close_fence(ch)
            || (is_stop_punctuation(ch, after) && !(ch == '.' && after.is_none()))
    }
}

/// What immediately follows the end of a [`MathPart`] for trailing punctuation and comma/period
/// space swallowing.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PartEnd {
    /// Outermost end of an equation (`m:oMath` without an adjacent following `m:oMath`, or
    /// `m:oMathPara`): trailing spaces stay literal and trailing punctuation takes no thin space.
    #[default]
    EquationEnd,
    /// End of a closed inner structure part (`m:sub`, `m:sup`, `m:num`, `m:den`, `m:rad/m:e`,
    /// `m:bar/m:e`, `m:acc/m:e`, `m:sSub/m:e`, `m:m/m:mr/m:e`, `m:eqArr/m:e`, `m:box/m:e`,
    /// `m:func/m:e`, `m:nary/m:e`, `m:lim`, open-ended `m:d/m:e`): swallows 1 trailing space after
    /// `,`/`.` and 2 trailing spaces after `,` with zero replacement width, keeps 3+ spaces
    /// literal, and emits no trailing thin space inside the part.
    ClosedInner,
    /// An `m:d` element immediately followed by a non-empty separator (`m:sepChr`) or closing
    /// delimiter (`m:endChr`): behaves as a following math token (taking thin space after `,`,
    /// `;`, `:`, `.`, `?`, `…` — not `!` — and expanding `,  ` into `clause_space(elem_script)`).
    DelimiterToken,
}

/// Context passed into [`emit_part`] describing its script level and outer boundary.
#[derive(Clone, Copy)]
struct PartEmitContext<'a> {
    script: MathScript,
    outer_next: NextAfter,
    /// Immediate next sibling item outside this part when cross-equation/transparent-wrapper
    /// punctuation spacing applies (otherwise `None`).
    next_peer: Option<&'a MathItem>,
    next_peer_tail: &'a [MathItem],
    /// Boundary kind at the end of this part when neither `rest` nor `next_peer` follows.
    part_end: PartEnd,
    /// True inside the base (`m:e`) of `sSub`/`sSup`/`sSubSup` so nested scripts keep `followed`.
    outer_script_followed: bool,
}

impl PartEmitContext<'_> {
    const fn equation(script: MathScript) -> Self {
        Self {
            script,
            outer_next: NextAfter::End,
            next_peer: None,
            next_peer_tail: &[],
            part_end: PartEnd::EquationEnd,
            outer_script_followed: false,
        }
    }

    const fn closed(script: MathScript) -> Self {
        Self {
            script,
            outer_next: NextAfter::End,
            next_peer: None,
            next_peer_tail: &[],
            part_end: PartEnd::ClosedInner,
            outer_script_followed: false,
        }
    }

    const fn soft(script: MathScript, continued: bool) -> Self {
        Self {
            script,
            outer_next: NextAfter::from_continued(continued),
            next_peer: None,
            next_peer_tail: &[],
            part_end: PartEnd::ClosedInner,
            outer_script_followed: false,
        }
    }

    const fn delimiter_element(
        script: MathScript,
        continued: bool,
        has_following_token: bool,
    ) -> Self {
        Self {
            script,
            outer_next: NextAfter::from_continued(continued),
            next_peer: None,
            next_peer_tail: &[],
            part_end: if has_following_token {
                PartEnd::DelimiterToken
            } else {
                PartEnd::ClosedInner
            },
            outer_script_followed: false,
        }
    }

    const fn script_base(script: MathScript, followed: bool) -> Self {
        Self {
            script,
            outer_next: NextAfter::End,
            next_peer: None,
            next_peer_tail: &[],
            part_end: PartEnd::ClosedInner,
            outer_script_followed: followed,
        }
    }
}

/// Optional alignment state while emitting a row of an aligned `m:eqArr`.
struct AlignState<'a> {
    control: &'a ControlStyle,
    column: usize,
}

fn emit_part(
    part: &MathPart,
    ctx: &PartEmitContext<'_>,
    state: &mut PrevState,
    mut align: Option<&mut AlignState<'_>>,
    runs: &mut Vec<Run>,
) {
    let track_changes = !part.changes.is_empty();
    let mut item_ranges = if track_changes {
        Vec::with_capacity(part.items.len())
    } else {
        Vec::new()
    };
    for (index, item) in part.items.iter().enumerate() {
        let rest = part.items.get(index + 1..).unwrap_or(&[]);
        let run_start = runs.len();
        let next_item = rest.first().or(ctx.next_peer);
        let next_tail = if rest.is_empty() {
            ctx.next_peer_tail
        } else {
            rest.get(1..).unwrap_or(&[])
        };
        emit_item(
            item,
            (rest, next_item, next_tail),
            ctx,
            state,
            align.as_deref_mut(),
            runs,
        );
        if track_changes {
            item_ranges.push((run_start, runs.len()));
        }
    }
    if track_changes {
        apply_change_spans(&part.changes, &item_ranges, runs);
    }
}

fn apply_change_spans(
    changes: &[super::atoms::ChangeSpan],
    item_ranges: &[(usize, usize)],
    runs: &mut [Run],
) {
    for span in changes {
        let Some(&(run_start, _)) = item_ranges.get(span.start) else {
            continue;
        };
        let Some(&(_, run_end)) = span.end.checked_sub(1).and_then(|i| item_ranges.get(i)) else {
            continue;
        };
        for run in runs.get_mut(run_start..run_end).unwrap_or_default() {
            mark_change(&mut run.props, span.mark);
        }
    }
}

fn emit_item(
    item: &MathItem,
    (rest, next_item, next_tail): (&[MathItem], Option<&MathItem>, &[MathItem]),
    ctx: &PartEmitContext<'_>,
    state: &mut PrevState,
    align: Option<&mut AlignState<'_>>,
    runs: &mut Vec<Run>,
) {
    match item {
        MathItem::MathRun(run) => {
            emit_math_run(
                run,
                (rest, next_item, next_tail),
                (ctx.script, ctx.outer_next, ctx.part_end),
                state,
                align,
                runs,
            );
        }
        MathItem::NormalRun(run) => {
            emit_normal_run(run, (rest, next_item), ctx.script, state, runs);
        }
        MathItem::Break(run) => {
            runs.push((**run).clone());
            state.on_closed_mark(false);
        }
        MathItem::Edge => state.on_edge(),
        MathItem::Equation(part, script) => {
            let mut own = PrevState::default();
            emit_part(
                part,
                &PartEmitContext::equation(*script),
                &mut own,
                None,
                runs,
            );
            *state = own;
        }
        MathItem::FallbackRow(part, script) => {
            emit_part(part, &PartEmitContext::closed(*script), state, None, runs);
        }
        MathItem::Structure(structure) => {
            emit_structure(structure, (rest, next_item, next_tail), ctx, state, runs);
        }
    }
}

fn emit_normal_run(
    run: &Run,
    (rest, next_item): (&[MathItem], Option<&MathItem>),
    part_script: MathScript,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let mut out = run.clone();
    let text = run_text(run).unwrap_or("");
    if let GrownEnd::After(size) = state.after_grown_end {
        let first = (text, is_normal_text(run));
        emit_grown_space_before_runs(first, rest, (size, part_script), state, runs);
    }
    let prev_char = state.last_char;
    state.on_text(text, true);
    if is_normal_text(run) && !text.is_empty() {
        // Normal text, its spaces too, is an operand for what follows it.
        state.operand = OperandState::Operand;
    }
    if let Some(Content::Text(s)) = out.content.last_mut()
        && trailing_punct_needs_thin(s, prev_char, part_script, next_item, PartEnd::EquationEnd)
    {
        s.push(THIN_SPACE);
        state.on_space(THIN_SPACE);
    }
    runs.push(out);
}

fn emit_math_run(
    run: &MathRunAtom,
    (rest, next_item, next_tail): (&[MathItem], Option<&MathItem>, &[MathItem]),
    (part_script, outer_next, part_end): (MathScript, NextAfter, PartEnd),
    state: &mut PrevState,
    align: Option<&mut AlignState<'_>>,
    runs: &mut Vec<Run>,
) {
    let text = if matches!(rest.first(), Some(MathItem::Edge)) {
        without_taken_spaces(&run.text, state.trailing_punct)
    } else {
        &run.text
    };
    if text.is_empty() {
        return;
    }
    if let GrownEnd::After(size) = state.after_grown_end {
        emit_grown_space_before_runs((text, false), rest, (size, run.script), state, runs);
    }
    let after = classify_after_items(rest, next_item, part_end);
    let next_after = next_after_in_items(rest, outer_next);
    let ctx = RunContext {
        before: state.before_run(),
        after,
        prev_char: state.last_char,
        unary_leading_sign: run.unary_leading_sign,
        after_edge: state.preceding == Preceding::Edge,
        next_after,
    };
    let next_takes_comma_space = next_run_swallows_comma_space(next_item, next_tail, part_end);
    let (mut shown_text, omitted_comma_space) =
        styled(text, run.style, ctx, run.script, next_takes_comma_space);
    let prev_char = state.last_char;
    update_math_run_state(
        &mut shown_text,
        (
            prev_char,
            part_script,
            next_item,
            part_end,
            run.unary_leading_sign,
            omitted_comma_space,
        ),
        state,
    );
    let built = super::atoms::run_with_props(run.props.clone(), Content::Text(shown_text));
    if let Some(align) = align {
        push_aligned_run(built, align, state, runs);
    } else {
        runs.push(built);
    }
}

fn update_math_run_state(
    shown_text: &mut String,
    (prev_char, part_script, next_item, part_end, unary_leading_sign, omitted_comma_space): (
        Option<char>,
        MathScript,
        Option<&MathItem>,
        PartEnd,
        bool,
        bool,
    ),
    state: &mut PrevState,
) {
    if shown_text.is_empty() {
        state.trailing_punct = TrailingPunct::None;
    } else {
        state.on_text_with_unary(shown_text, false, unary_leading_sign);
    }
    if omitted_comma_space {
        state.trailing_punct = TrailingPunct::CommaSpace;
    } else if trailing_punct_needs_thin(shown_text, prev_char, part_script, next_item, part_end)
        || (shown_text.ends_with('\u{2061}') && next_item.is_some_and(func_app_item_takes_thin))
    {
        shown_text.push(THIN_SPACE);
        state.on_space(THIN_SPACE);
    }
}

/// The text of a math run right before an edge of the equation without the literal spaces at
/// its end that a comma or a period before them takes, as it takes them before other math: one
/// after either mark and two after a comma. The edge puts no spacing in their place. `before` is
/// the mark that ends the math before the run, which counts for a run of spaces only.
fn without_taken_spaces(text: &str, before: TrailingPunct) -> &str {
    let body = text.trim_end_matches(' ');
    let mark = match body.chars().last() {
        Some(',') => TrailingPunct::Comma,
        Some('.') => TrailingPunct::Period,
        Some(_) => TrailingPunct::None,
        None => before,
    };
    match (mark, text.len() - body.len()) {
        (TrailingPunct::Comma | TrailingPunct::Period, 1) | (TrailingPunct::Comma, 2) => body,
        _ => text,
    }
}

fn run_text(run: &Run) -> Option<&str> {
    run.content.iter().find_map(|c| match c {
        Content::Text(t) => Some(t.as_str()),
        _ => None,
    })
}

fn run_first_text(run: &Run) -> Option<std::str::Chars<'_>> {
    run_text(run).map(str::chars)
}

/// Whether `run` is normal text (`m:nor`) of an equation, apart from a symbol (`w:sym`) that a
/// math run draws in a font of its own.
fn is_normal_text(run: &Run) -> bool {
    run.props.math == Some(false) && run_text(run).is_some()
}

/// The characters that decide the thin space after a grown delimiter whose end comes right
/// before the run `first` (its text, and whether it is normal text) and the runs of `rest` after
/// it, each with whether normal text holds it: their characters without the literal spaces of
/// math runs. A literal space of normal text stays.
fn deciding_chars<'a>(
    first: (&'a str, bool),
    rest: &'a [MathItem],
) -> impl Iterator<Item = (char, bool)> + 'a {
    let later = rest.iter().map_while(|item| match item {
        MathItem::MathRun(r) => Some((r.text.as_str(), false)),
        MathItem::NormalRun(r) => run_text(r).map(|text| (text, is_normal_text(r))),
        _ => None,
    });
    std::iter::once(first)
        .chain(later)
        .flat_map(|(text, normal)| {
            text.chars()
                .filter(move |&c| normal || c != ' ')
                .map(move |c| (c, normal))
        })
}

/// Pushes the thin space after a grown delimiter at its `size` before the run `first` and the
/// runs of `rest`, when the character that decides it is an operand.
fn emit_grown_space_before_runs(
    first: (&str, bool),
    rest: &[MathItem],
    (size, script): (Option<i64>, MathScript),
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let mut chars = deciding_chars(first, rest);
    if let Some(deciding) = chars.next() {
        let more_after = chars.any(|(c, _)| c != ' ') || has_structure_after_runs(rest);
        emit_grown_space_after(deciding, more_after, (size, script), state, runs);
    }
}

/// Whether a structure follows the runs at the start of `rest`, before an edge of the equation.
fn has_structure_after_runs(rest: &[MathItem]) -> bool {
    rest.iter()
        .skip_while(|item| matches!(item, MathItem::MathRun(_) | MathItem::NormalRun(_)))
        .take_while(|item| !matches!(item, MathItem::Edge))
        .any(MathItem::has_non_space)
}

/// Pushes the thin space after a grown delimiter when the character `first` that decides it is
/// an operand, which is neither an operator, a bracket, a bar, a space nor a comma or a period
/// that ends the equation, or when it is a space of normal text (`normal`).
fn emit_grown_space_after(
    (first, normal): (char, bool),
    more_after: bool,
    (size, script): (Option<i64>, MathScript),
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let end_punct = matches!(first, '.' | ',') && !more_after;
    let operand = !end_punct
        && !operator(first)
        && !matches!(
            first,
            '(' | '[' | '{' | '\u{27E8}' | ')' | ']' | '}' | '\u{27E9}' | BAR
        )
        && (!first.is_whitespace() || normal && first == ' ');
    if operand {
        push_grown_space_after(size, script, state, runs);
    }
}

/// Pushes the thin space after a grown delimiter at the delimiter's `size`, outside script
/// style; the layout keeps its width only when the delimiter's content counts as a subformula.
fn push_grown_space_after(
    size: Option<i64>,
    script: MathScript,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if script.style() < MathStyle::Script {
        let mut space = symbol(&THIN_SPACE.to_string(), script);
        space.props.size = size;
        space.content.push(Content::Grown(GrownMark::SpaceAfter));
        runs.push(space);
        state.on_space(THIN_SPACE);
    }
}

/// Whether `next_item` is a non-normal math run whose leading `' '` will complete a cross-run
/// `,  ` clause space when the current run ends in `, `.
fn next_run_swallows_comma_space(
    next_item: Option<&MathItem>,
    next_tail: &[MathItem],
    part_end: PartEnd,
) -> bool {
    let Some(MathItem::MathRun(next_run)) = next_item else {
        return false;
    };
    let after = classify_after_items(next_tail, next_tail.first(), part_end);
    let mut chars = next_run.text.chars().map(shown);
    if chars.next() != Some(' ') {
        return false;
    }
    match chars.next() {
        Some(c) => c != ' ',
        None => after.allows_trailing_comma_swallow(),
    }
}

fn emit_structure(
    structure: &StructureAtom,
    (rest, next_item, next_tail): (&[MathItem], Option<&MathItem>, &[MathItem]),
    ctx: &PartEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let control = &structure.control;
    let outer_followed = ctx.outer_next.is_some() || rest_has_content_before_break(rest);
    let emit_ctx = StructureEmitContext {
        rest,
        next_item,
        next_tail,
        part_end: ctx.part_end,
        outer_followed,
        outer_script_followed: ctx.outer_script_followed,
    };
    match &structure.kind {
        StructureKind::Fraction(f) => emit_fraction(control, f, rest, state, runs),
        StructureKind::Radical(r) => emit_radical(control, r, emit_ctx, state, runs),
        StructureKind::Accent(a) => emit_accent(control, a, emit_ctx, state, runs),
        StructureKind::Bar(b) => emit_bar(control, b, emit_ctx, state, runs),
        StructureKind::BorderBox(b) => emit_border_box(control, b, emit_ctx, state, runs),
        StructureKind::MathBox(b) => emit_math_box(control, b, rest, state, runs),
        StructureKind::Function(f) => emit_function(control, f, rest, state, runs),
        StructureKind::Phantom(p) => emit_phantom(control, p, emit_ctx, state, runs),
        StructureKind::Delimiter(d) => emit_delimiter(control, d, emit_ctx.next_item, state, runs),
        StructureKind::Nary(n) => emit_nary(control, n, rest, state, runs),
        StructureKind::GroupChr(g) => emit_group_chr(control, g, emit_ctx, state, runs),
        StructureKind::Limit(l) => emit_limit(control, l, (rest, outer_followed), state, runs),
        StructureKind::Grid(g) => emit_grid(control, g, state, runs),
        StructureKind::Script(s) => emit_script(control, s, emit_ctx, state, runs),
        StructureKind::PreScript(p) => emit_pre_script(control, p, rest, state, runs),
    }
}

#[derive(Clone, Copy)]
struct StructureEmitContext<'a> {
    rest: &'a [MathItem],
    next_item: Option<&'a MathItem>,
    next_tail: &'a [MathItem],
    part_end: PartEnd,
    outer_followed: bool,
    outer_script_followed: bool,
}

fn emit_placeholder(
    control: &ControlStyle,
    script: MathScript,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let mut placeholder = control.symbol_at(&EMPTY_PLACEHOLDER.to_string(), script);
    placeholder.props.phantom = Some(true);
    runs.push(placeholder);
    state.on_text(&EMPTY_PLACEHOLDER.to_string(), false);
}

fn emit_part_or_placeholder(
    control: &ControlStyle,
    slot: Option<&MathPart>,
    ctx: &PartEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let before = runs.len();
    if let Some(part) = slot {
        emit_part(part, ctx, state, None, runs);
    }
    if runs.len() == before {
        emit_placeholder(control, ctx.script, state, runs);
    }
}

fn emit_control_thin(control: &ControlStyle, state: &mut PrevState, runs: &mut Vec<Run>) {
    runs.push(control.symbol(&THIN_SPACE.to_string()));
    state.on_space(THIN_SPACE);
}

fn emit_fraction_space_before_base(
    control: &ControlStyle,
    base: Option<&MathPart>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if control.script.style() < MathStyle::Script
        && base.is_some_and(MathPart::starts_with_fraction)
        && state.wants_fraction_space
    {
        emit_control_thin(control, state, runs);
    }
}

fn emit_fraction_space_after_base(
    control: &ControlStyle,
    base: Option<&MathPart>,
    rest: &[MathItem],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if control.script.style() < MathStyle::Script
        && base.is_some_and(MathPart::ends_with_fraction)
        && needs_fraction_space_after_items(rest)
    {
        emit_control_thin(control, state, runs);
    }
}

fn emit_relation_space_after_base(
    control: &ControlStyle,
    base: Option<&MathPart>,
    rest: &[MathItem],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let Some(rel) = base.and_then(trailing_relation_in_part) else {
        return;
    };
    let space = space_after_operator(control.script, rel);
    if !space.is_empty() && rest_has_content_before_break(rest) {
        let text: String = space.iter().collect();
        runs.push(control.mark(Content::Text(text)));
        state.last_char = space.last().copied();
        state.after_grown_end = GrownEnd::None;
        state.wants_fraction_space = false;
    }
}

fn trailing_relation_in_part(part: &MathPart) -> Option<char> {
    let item = part
        .items
        .iter()
        .rev()
        .find(|item| !matches!(item, MathItem::MathRun(r) if r.text.trim().is_empty()))?;
    match item {
        MathItem::MathRun(run) => run
            .text
            .chars()
            .rev()
            .find(|c| !c.is_whitespace())
            .filter(|&c| relation(c)),
        _ => None,
    }
}

fn trailing_math_punct(part: &MathPart) -> Option<(Option<char>, char, usize)> {
    let mut spaces = 0usize;
    let mut found_mark: Option<char> = None;
    for item in part.items.iter().rev() {
        let MathItem::MathRun(run) = item else {
            return found_mark.map(|m| (None, m, spaces));
        };
        for raw in run.text.chars().rev() {
            let ch = shown(raw);
            if let Some(mark) = found_mark {
                return Some((Some(ch), mark, spaces));
            }
            if ch == ' ' {
                spaces += 1;
            } else {
                found_mark = Some(ch);
            }
        }
    }
    found_mark.map(|m| (None, m, spaces))
}

/// Emits the trailing punctuation or `,  ` clause space carried out of a base structure (`m:rad`,
/// `m:bar`, `m:acc`, or a scripted base) after its closing mark, keeping the structure itself tight
/// around the base text while matching Word's outer spacing before what follows.
fn emit_base_trailing_punct_space(
    control: &ControlStyle,
    base: Option<&MathPart>,
    ctx: StructureEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let Some((before, mark, spaces)) = base.and_then(trailing_math_punct) else {
        return;
    };
    let after = classify_after_items(ctx.rest, ctx.next_item, ctx.part_end);
    if mark == ',' && spaces == 2 && after.emits_clause_space() {
        let space: String = clause_space(control.script).iter().collect();
        if !space.is_empty() {
            runs.push(control.symbol(&space));
            state.on_text(&space, false);
        }
        return;
    }
    let next_is_sign = ctx
        .next_item
        .and_then(first_item_char)
        .is_some_and(|(c, _)| operator_class(c) == Some(OperatorClass::Sign));
    if next_is_sign {
        return;
    }
    let takes_thin = match spaces {
        1 => {
            matches!(mark, ',' | '.')
                && control.script.style() < MathStyle::Script
                && after.comma_takes_thin()
        }
        0 => trailing_punct_needs_thin(
            &mark.to_string(),
            before,
            control.script,
            ctx.next_item,
            ctx.part_end,
        ),
        _ => false,
    };
    if takes_thin {
        emit_control_thin(control, state, runs);
    }
}

fn emit_fraction(
    control: &ControlStyle,
    f: &FractionAtom,
    rest: &[MathItem],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if control.script.style() < MathStyle::Script && state.wants_fraction_space {
        emit_control_thin(control, state, runs);
    }
    match f.kind {
        FractionKind::Bar => emit_stacked_fraction(control, f, true, state, runs),
        FractionKind::NoBar => emit_stacked_fraction(control, f, false, state, runs),
        FractionKind::Linear => emit_slashed_fraction(control, f, SlashKind::Linear, state, runs),
        FractionKind::Skewed => emit_slashed_fraction(control, f, SlashKind::Skewed, state, runs),
    }
    if control.script.style() < MathStyle::Script && needs_fraction_space_after_items(rest) {
        emit_control_thin(control, state, runs);
    }
}

fn emit_stacked_fraction(
    control: &ControlStyle,
    f: &FractionAtom,
    drawn_bar: bool,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let minimum = if control.script.style() == MathStyle::Display {
        crate::body::GapMinimum::Display
    } else {
        crate::body::GapMinimum::Line
    };
    let bar = drawn_bar.then_some(minimum);
    runs.push(control.mark(Content::Stack(StackMark::Start {
        bar,
        centered: true,
    })));
    state.on_closed_mark(false);
    if let Some(num) = &f.num {
        emit_part_or_placeholder(
            control,
            Some(num),
            &PartEmitContext::closed(f.num_script),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::Stack(StackMark::Middle)));
    state.on_closed_mark(false);
    if let Some(den) = &f.den {
        emit_part_or_placeholder(
            control,
            Some(den),
            &PartEmitContext::closed(f.den_script),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::Stack(StackMark::End)));
    state.on_closed_mark(true);
}

fn emit_slashed_fraction(
    control: &ControlStyle,
    f: &FractionAtom,
    kind: SlashKind,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    runs.push(control.mark(Content::MathSlash(SlashMark::Start(kind))));
    state.on_closed_mark(false);
    if let Some(num) = &f.num {
        emit_part_or_placeholder(
            control,
            Some(num),
            &PartEmitContext::closed(f.num_script),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::MathSlash(SlashMark::Slash)));
    runs.push(control.symbol(FRACTION_SLASH));
    runs.push(control.mark(Content::MathSlash(SlashMark::Denominator)));
    state.on_closed_mark(false);
    if let Some(den) = &f.den {
        emit_part_or_placeholder(
            control,
            Some(den),
            &PartEmitContext::closed(f.den_script),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::MathSlash(SlashMark::End)));
    state.on_closed_mark(true);
}

fn emit_radical(
    control: &ControlStyle,
    r: &RadicalAtom,
    ctx: StructureEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    runs.push(control.mark(Content::Radical(RadicalMark::Start {
        degree: r.has_degree,
        display: control.script.style() == MathStyle::Display,
    })));
    state.wants_fraction_space = false;
    state.after_grown_end = GrownEnd::None;
    if r.has_degree {
        emit_part_or_placeholder(
            control,
            r.degree.as_ref(),
            &PartEmitContext::closed(r.degree_script),
            state,
            runs,
        );
    }
    let mut sign = control.symbol(&ROOT_SIGN.to_string());
    sign.content.insert(0, Content::Radical(RadicalMark::Sign));
    runs.push(sign);
    state.on_text(&ROOT_SIGN.to_string(), false);
    runs.push(control.mark(Content::Radical(RadicalMark::Element)));
    state.wants_fraction_space = false;
    state.after_grown_end = GrownEnd::None;
    emit_part_or_placeholder(
        control,
        r.element.as_ref(),
        &PartEmitContext::soft(r.element_script, ctx.outer_followed),
        state,
        runs,
    );
    runs.push(control.mark(Content::Radical(RadicalMark::End)));
    state.wants_fraction_space = true;
    state.after_grown_end = GrownEnd::None;
    emit_base_trailing_punct_space(control, r.element.as_ref(), ctx, state, runs);
    emit_fraction_space_after_base(control, r.element.as_ref(), ctx.rest, state, runs);
}

fn emit_accent(
    control: &ControlStyle,
    a: &AccentAtom,
    ctx: StructureEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if a.character.is_empty() {
        if let Some(base) = &a.base {
            let inner_ctx = PartEmitContext {
                script: a.base_script,
                outer_next: NextAfter::from_continued(ctx.outer_followed),
                next_peer: ctx.next_item,
                next_peer_tail: ctx.next_tail,
                part_end: ctx.part_end,
                outer_script_followed: false,
            };
            emit_part(base, &inner_ctx, state, None, runs);
        }
        return;
    }
    runs.push(control.mark(Content::Accent(AccentMark::Start)));
    state.wants_fraction_space = false;
    state.after_grown_end = GrownEnd::None;
    if let Some(base) = &a.base {
        emit_part_or_placeholder(
            control,
            Some(base),
            &PartEmitContext::soft(a.base_script, ctx.outer_followed),
            state,
            runs,
        );
    }
    let mut glyph = control.symbol(&a.character);
    glyph
        .content
        .insert(0, Content::Accent(AccentMark::Character));
    runs.push(glyph);
    state.on_text(&a.character, false);
    runs.push(control.mark(Content::Accent(AccentMark::End)));
    state.wants_fraction_space = true;
    state.after_grown_end = GrownEnd::None;
    emit_base_trailing_punct_space(control, a.base.as_ref(), ctx, state, runs);
}

fn emit_bar(
    control: &ControlStyle,
    b: &BarAtom,
    ctx: StructureEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    emit_fraction_space_before_base(control, b.base.as_ref(), state, runs);
    runs.push(control.mark(Content::MathBar(BarMark::Start(b.side))));
    state.wants_fraction_space = false;
    state.after_grown_end = GrownEnd::None;
    if let Some(base) = &b.base {
        emit_part_or_placeholder(
            control,
            Some(base),
            &PartEmitContext::soft(b.base_script, ctx.outer_followed),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::MathBar(BarMark::End)));
    state.wants_fraction_space = true;
    state.after_grown_end = GrownEnd::None;
    emit_base_trailing_punct_space(control, b.base.as_ref(), ctx, state, runs);
    emit_fraction_space_after_base(control, b.base.as_ref(), ctx.rest, state, runs);
}

fn emit_border_box(
    control: &ControlStyle,
    b: &BorderBoxAtom,
    ctx: StructureEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if b.flags.is_empty() {
        if let Some(content) = &b.content {
            let mut inner = PrevState::default();
            let inner_ctx = PartEmitContext {
                script: control.script,
                outer_next: NextAfter::from_continued(ctx.outer_followed),
                next_peer: ctx.next_item,
                next_peer_tail: ctx.next_tail,
                part_end: ctx.part_end,
                outer_script_followed: false,
            };
            emit_part(content, &inner_ctx, &mut inner, None, runs);
            *state = inner;
        }
        return;
    }
    emit_fraction_space_before_base(control, b.content.as_ref(), state, runs);
    runs.push(control.mark(Content::MathBox(MathBoxMark::BorderStart(b.flags))));
    state.on_closed_mark(false);
    if let Some(content) = &b.content {
        emit_part(
            content,
            &PartEmitContext::soft(control.script, ctx.outer_followed),
            state,
            None,
            runs,
        );
    }
    runs.push(control.mark(Content::MathBox(MathBoxMark::BorderEnd)));
    state.on_closed_mark(true);
    emit_fraction_space_after_base(control, b.content.as_ref(), ctx.rest, state, runs);
}

fn emit_math_box_start(
    control: &ControlStyle,
    b: &MathBoxAtom,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if !state.after_operand() {
        return;
    }
    if b.op_emu {
        if control.script.style() < MathStyle::Script {
            runs.push(control.symbol(&OPERATOR_SPACE.to_string()));
            state.on_space(OPERATOR_SPACE);
        }
    } else if b.diff {
        if !state.ends_with_math_space() {
            emit_control_thin(control, state, runs);
        }
    } else {
        runs.push(control.mark(Content::MathBox(MathBoxMark::BoxEdge)));
    }
}

fn emit_math_box_end(
    control: &ControlStyle,
    b: &MathBoxAtom,
    rest: &[MathItem],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if b.op_emu {
        runs.push(control.mark(Content::MathBox(MathBoxMark::OpEmuEnd)));
        state.on_closed_mark(false);
        if control.script.style() < MathStyle::Script && op_emu_followed_space_items(rest) {
            let after: String = space_after_operator(control.script, '+').iter().collect();
            runs.push(control.symbol(&after));
            state.on_text(&after, false);
        }
    } else if b.diff {
        if !state.ends_with_math_space() && needs_diff_space_after_items(rest) {
            emit_control_thin(control, state, runs);
        }
    } else if state.after_operand() && !rest.is_empty() {
        runs.push(control.mark(Content::MathBox(MathBoxMark::BoxEdge)));
    }
}

fn emit_math_box(
    control: &ControlStyle,
    b: &MathBoxAtom,
    rest: &[MathItem],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    emit_math_box_start(control, b, state, runs);
    let before_content = runs.len();
    let mut inner = PrevState::default();
    emit_part(
        &b.content,
        &PartEmitContext::closed(control.script),
        &mut inner,
        None,
        runs,
    );
    *state = inner;
    if !b.op_emu && runs.len() > before_content {
        state.finish_operand_structure();
    }
    emit_math_box_end(control, b, rest, state, runs);
}

fn op_emu_followed_space_items(rest: &[MathItem]) -> bool {
    for item in rest {
        match item {
            MathItem::MathRun(run) => {
                if let Some(ch) = run.text.chars().next() {
                    let ch = shown(ch);
                    return !leads(ch) && !SPACED_MARKS.contains(&ch) && !is_close_fence(ch);
                }
            }
            MathItem::Structure(s) if matches!(s.kind, StructureKind::MathBox(ref b) if b.op_emu) =>
            {
                return false;
            }
            MathItem::Break(_) | MathItem::Edge => return false,
            _ => return true,
        }
    }
    false
}

fn emit_function(
    control: &ControlStyle,
    f: &FunctionAtom,
    rest: &[MathItem],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let lead_thin = state.after_operand()
        || (control.script.style() < MathStyle::Script && state.after_unary_sign());
    if lead_thin && !state.ends_with_math_space() {
        emit_control_thin(control, state, runs);
    }
    if let Some(name) = &f.name {
        emit_part(
            name,
            &PartEmitContext::closed(control.script),
            state,
            None,
            runs,
        );
    }
    let Some(argument) = &f.argument else {
        return;
    };
    let delimited = argument
        .items
        .first()
        .is_some_and(MathItem::is_open_delimiter);
    if !delimited {
        emit_control_thin(control, state, runs);
    }
    emit_part_or_placeholder(
        control,
        Some(argument),
        &PartEmitContext::script_base(control.script, false),
        state,
        runs,
    );
    state.finish_operand_structure();
    if control.script.style() < MathStyle::Script
        && !state.ends_with_math_space()
        && needs_fraction_space_after_items(rest)
    {
        emit_control_thin(control, state, runs);
    }
}

fn emit_phantom(
    control: &ControlStyle,
    p: &PhantomAtom,
    ctx: StructureEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let start = runs.len();
    if let Some(content) = &p.content {
        let inner_ctx = PartEmitContext {
            script: control.script,
            outer_next: NextAfter::End,
            next_peer: ctx.next_item,
            next_peer_tail: ctx.next_tail,
            part_end: ctx.part_end,
            outer_script_followed: false,
        };
        emit_part(content, &inner_ctx, state, None, runs);
    }
    match p.hide {
        PhantomHide::Shown => {}
        PhantomHide::Phantom => {
            for run in runs.get_mut(start..).unwrap_or_default() {
                run.props.phantom = Some(true);
            }
        }
        PhantomHide::ZeroWidth => {
            for run in runs.get_mut(start..).unwrap_or_default() {
                run.props.hidden = Some(true);
            }
        }
    }
}

fn emit_delimiter(
    control: &ControlStyle,
    d: &DelimiterAtom,
    next_item: Option<&MathItem>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let first = runs.len();
    emit_delimiter_start(control, d, state, runs);
    let first_elem_item = d.elements.first().and_then(|e| e.items.first());
    emit_delimiter_glyph(
        control,
        d.base,
        MathDelimiter::Open,
        &d.open,
        (d.elem_script, first_elem_item),
        state,
        runs,
    );
    emit_delimiter_elements(control, d, state, runs);
    let after_close = d.base.then_some(next_item).flatten();
    emit_delimiter_glyph(
        control,
        d.base,
        MathDelimiter::Close,
        &d.close,
        (control.script, after_close),
        state,
        runs,
    );
    if d.close.is_empty() {
        state.finish_operand_structure();
    }
    if !d.base {
        let mut end = text_run(Content::Grown(GrownMark::End), control.script);
        end.props.size = control.script.outermost_size();
        runs.push(end);
        state.wants_fraction_space = true;
        state.after_grown_end = GrownEnd::After(control.script.outermost_size());
    }
    if d.nested {
        if let Some(run) = runs.get_mut(first) {
            run.content
                .insert(0, Content::Grown(GrownMark::NestedStart));
        }
        if let Some(run) = runs.last_mut() {
            run.content.push(Content::Grown(GrownMark::NestedEnd));
        }
    }
}

/// What comes before the opening character of the delimiter `d`. A delimiter that grows has
/// the thin space before it after an operand, a unary sign or normal text that ends with a
/// space, unless a math space ends what comes before, then the mark of its start. One that
/// stays at its glyph's height keeps the thin space after a grown delimiter before it.
fn emit_delimiter_start(
    control: &ControlStyle,
    d: &DelimiterAtom,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if d.base {
        if let GrownEnd::After(size) = state.after_grown_end
            && !d.open.is_empty()
        {
            push_grown_space_after(size, control.script, state, runs);
        }
        return;
    }
    if control.script.style() < MathStyle::Script
        && (state.after_operand() || state.after_unary_sign())
        && !state.ends_with_math_space()
    {
        let mut space = control.symbol(&THIN_SPACE.to_string());
        space.props.size = control.script.outermost_size();
        space.content.push(Content::Grown(GrownMark::SpaceBefore));
        runs.push(space);
        state.on_space(THIN_SPACE);
    }
    runs.push(text_run(Content::Grown(GrownMark::Start), control.script));
    state.wants_fraction_space = false;
    state.after_grown_end = GrownEnd::None;
}

fn emit_delimiter_glyph(
    control: &ControlStyle,
    base: bool,
    role: MathDelimiter,
    text: &str,
    (punct_script, next_item): (MathScript, Option<&MathItem>),
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let prev_char = state.last_char;
    let mut shown_text = text.to_owned();
    let needs_thin = trailing_punct_needs_thin(
        &shown_text,
        prev_char,
        punct_script,
        next_item,
        PartEnd::EquationEnd,
    );
    if needs_thin {
        shown_text.push(THIN_SPACE);
    }
    let mut run = control.symbol(&shown_text);
    run.props.size = control.script.outermost_size();
    if let Some(ch) = text.chars().next() {
        if base {
            let mut script = control.script.without_outermost().with_delimiter(role);
            if !SPACED_MARKS.contains(&ch) {
                script = script.on_axis(ch);
            }
            run.props.math_script = Some(script);
        } else {
            run.content
                .insert(0, Content::Grown(GrownMark::Character(ch)));
        }
    }
    runs.push(run);
    state.on_text(&shown_text, false);
}

fn emit_delimiter_elements(
    control: &ControlStyle,
    d: &DelimiterAtom,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let last_index = d.elements.len().saturating_sub(1);
    let sep_continues =
        !d.separator.is_empty() && !d.separator.chars().all(|c| SPACED_MARKS.contains(&c));
    let mut prev: Option<&MathPart> = None;
    for (index, element) in d.elements.iter().enumerate() {
        if let Some(previous) = prev {
            emit_delimiter_separator(control, d, previous, element.items.first(), state, runs);
        }
        let isolate = prev.is_some() && d.separator.is_empty();
        let continued = index < last_index && sep_continues;
        let has_following_token = if index < last_index {
            !d.separator.is_empty()
        } else {
            !d.close.is_empty()
        };
        let elem_ctx =
            PartEmitContext::delimiter_element(d.elem_script, continued, has_following_token);
        if isolate {
            let mut part_state = PrevState::default();
            emit_part_or_placeholder(control, Some(element), &elem_ctx, &mut part_state, runs);
            *state = part_state;
        } else {
            emit_part_or_placeholder(control, Some(element), &elem_ctx, state, runs);
        }
        prev = Some(element);
    }
}

fn emit_delimiter_separator(
    control: &ControlStyle,
    d: &DelimiterAtom,
    previous: &MathPart,
    next_item: Option<&MathItem>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let Some(sep_ch) = d.separator.chars().next() else {
        return;
    };
    if d.elem_script.style() < MathStyle::Script
        && !is_close_fence(sep_ch)
        && !state.ends_with_thin_space()
        && element_takes_space_before_sep_part(previous)
    {
        let mut space = control.symbol_at(&THIN_SPACE.to_string(), d.elem_script);
        space.props.size = control.script.outermost_size();
        runs.push(space);
        state.on_space(THIN_SPACE);
    }
    // The separator is a character of the delimiter, so its punctuation spacing follows the
    // delimiter's style, which its elements may leave for text style.
    emit_delimiter_glyph(
        control,
        d.base,
        MathDelimiter::Separator,
        &d.separator,
        (control.script, next_item),
        state,
        runs,
    );
}

fn element_takes_space_before_sep_part(element: &MathPart) -> bool {
    let Some(MathItem::Structure(s)) = element.last_non_space() else {
        return false;
    };
    match &s.kind {
        StructureKind::Fraction(_) | StructureKind::Nary(_) => true,
        StructureKind::Delimiter(d) => !d.base,
        StructureKind::Script(sc) => sc.base().is_some_and(MathPart::ends_with_fraction),
        StructureKind::PreScript(p) => p.base.as_ref().is_some_and(MathPart::ends_with_fraction),
        StructureKind::Bar(b) => b.base.as_ref().is_some_and(MathPart::ends_with_fraction),
        StructureKind::BorderBox(b) => b.content.as_ref().is_some_and(MathPart::ends_with_fraction),
        StructureKind::GroupChr(g) => g.base.as_ref().is_some_and(MathPart::ends_with_fraction),
        StructureKind::Radical(r) => r.element.as_ref().is_some_and(MathPart::ends_with_fraction),
        _ => false,
    }
}

fn emit_nary(
    control: &ControlStyle,
    n: &NaryAtom,
    rest: &[MathItem],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if (state.after_operand() || state.after_unary_sign()) && !state.ends_with_math_space() {
        emit_control_thin(control, state, runs);
    }
    if n.grows {
        runs.push(control.mark(Content::MathNary(NaryMark::Start {
            display: !matches!(n.layout, NaryLayout::Inline { .. }),
            over_and_under: matches!(n.layout, NaryLayout::DisplayOverUnder),
        })));
        state.after_grown_end = GrownEnd::None;
    }
    emit_nary_head(control, n, state, runs);
    if let Some(element) = &n.element {
        emit_nary_element(control, element, n.grows, rest, state, runs);
    }
}

fn emit_nary_element(
    control: &ControlStyle,
    element: &MathPart,
    grows: bool,
    rest: &[MathItem],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let spaced = element
        .items
        .first()
        .is_none_or(|first| !first.is_fraction() && !first.is_open_delimiter());
    if spaced {
        emit_control_thin(control, state, runs);
    }
    if grows {
        runs.push(control.mark(Content::MathNary(NaryMark::Element)));
        state.after_grown_end = GrownEnd::None;
    }
    emit_part_or_placeholder(
        control,
        Some(element),
        &PartEmitContext::script_base(control.script, false),
        state,
        runs,
    );
    if grows {
        runs.push(control.mark(Content::MathNary(NaryMark::End)));
        state.after_grown_end = GrownEnd::None;
    }
    state.finish_operand_structure();
    if control.script.style() < MathStyle::Script
        && !state.ends_with_math_space()
        && needs_fraction_space_after_items(rest)
    {
        emit_control_thin(control, state, runs);
    }
}

fn emit_nary_head(
    control: &ControlStyle,
    n: &NaryAtom,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    match n.layout {
        NaryLayout::DisplayBare => {
            if n.grows {
                runs.push(control.mark(Content::MathNary(NaryMark::Operator)));
            }
            runs.push(control.large_operator(&n.operator));
            state.on_text(&n.operator, false);
        }
        NaryLayout::DisplayOverUnder => emit_limits_over_and_under(control, n, state, runs),
        NaryLayout::DisplayBeside => emit_limits_beside(control, n, state, runs),
        NaryLayout::Inline { drops } => {
            if n.grows {
                runs.push(control.mark(Content::MathNary(NaryMark::Operator)));
            }
            let op_char = n.operator.chars().next().unwrap_or('\u{222B}');
            let mut op = control.symbol(&n.operator);
            if let Some(ch) = n.operator.chars().next() {
                op.props.math_script = Some(control.script.without_outermost().on_axis(ch));
            }
            runs.push(op);
            state.on_text(&n.operator, false);
            emit_scripts_block(
                control,
                (n.sub.as_ref(), n.sup.as_ref()),
                (
                    ScriptBlockKind::Operator {
                        operator: op_char,
                        drops,
                        grows: n.grows,
                    },
                    false,
                ),
                state,
                runs,
            );
        }
    }
}

fn emit_limits_over_and_under(
    control: &ControlStyle,
    n: &NaryAtom,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let start = StackMark::Start {
        bar: None,
        centered: true,
    };
    runs.push(control.mark(Content::Stack(start)));
    runs.push(control.mark(Content::Stack(start)));
    state.on_closed_mark(false);
    if let Some(sup) = &n.sup {
        emit_nary_limit(control, &sup.part, (sup.script, true, n.grows), state, runs);
    }
    runs.push(control.mark(Content::Stack(StackMark::Middle)));
    state.on_closed_mark(false);
    if n.grows {
        runs.push(control.mark(Content::MathNary(NaryMark::Operator)));
    }
    runs.push(control.large_operator(&n.operator));
    runs.push(control.mark(Content::Stack(StackMark::End)));
    runs.push(control.mark(Content::Stack(StackMark::Middle)));
    state.on_closed_mark(false);
    if let Some(sub) = &n.sub {
        emit_nary_limit(
            control,
            &sub.part,
            (sub.script, false, n.grows),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::Stack(StackMark::End)));
    state.on_closed_mark(true);
}

fn emit_limits_beside(
    control: &ControlStyle,
    n: &NaryAtom,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let limit = Limit {
        operator: n.operator.chars().next().unwrap_or('\u{222B}'),
        beside: true,
    };
    if n.grows {
        runs.push(control.mark(Content::MathNary(NaryMark::Operator)));
    }
    runs.push(control.large_operator(&n.operator));
    runs.push(control.mark(Content::Stack(StackMark::StartBeside(limit.operator))));
    state.on_closed_mark(false);
    if let Some(sub) = &n.sub {
        emit_nary_limit(
            control,
            &sub.part,
            (sub.script, false, n.grows),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::Stack(StackMark::Middle)));
    state.on_closed_mark(false);
    if let Some(sup) = &n.sup {
        emit_nary_limit(control, &sup.part, (sup.script, true, n.grows), state, runs);
    }
    runs.push(control.mark(Content::Stack(StackMark::End)));
    state.on_closed_mark(true);
}

fn emit_nary_limit(
    control: &ControlStyle,
    part: &MathPart,
    (script, upper, grows): (MathScript, bool, bool),
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if grows {
        runs.push(control.mark(Content::MathNary(NaryMark::LimitStart { upper })));
    }
    emit_part_or_placeholder(
        control,
        Some(part),
        &PartEmitContext::closed(script),
        state,
        runs,
    );
    if grows {
        runs.push(control.mark(Content::MathNary(NaryMark::LimitEnd)));
    }
}

fn emit_group_chr(
    control: &ControlStyle,
    g: &GroupChrAtom,
    ctx: StructureEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if g.character.is_empty() {
        if let Some(base) = &g.base {
            let inner_ctx = PartEmitContext {
                script: control.script,
                outer_next: NextAfter::End,
                next_peer: ctx.next_item,
                next_peer_tail: ctx.next_tail,
                part_end: ctx.part_end,
                outer_script_followed: false,
            };
            emit_part(base, &inner_ctx, state, None, runs);
        }
        return;
    }
    let spaced = control.script.style() < MathStyle::Script;
    if spaced && state.after_operand() && !state.ends_with_math_space() {
        emit_control_thin(control, state, runs);
    }
    runs.push(control.mark(Content::GroupChr(GroupChrMark::Start(g.placement))));
    state.on_closed_mark(false);
    if let Some(base) = &g.base {
        emit_part(
            base,
            &PartEmitContext::closed(g.base_script),
            state,
            None,
            runs,
        );
    }
    let mut glyph = control.symbol(&g.character);
    glyph
        .content
        .insert(0, Content::GroupChr(GroupChrMark::Character));
    runs.push(glyph);
    runs.push(control.mark(Content::GroupChr(GroupChrMark::End {
        operand: g.single_op.is_none(),
    })));
    state.on_closed_mark(g.single_op.is_none());
    let trail_thin = if g.single_op.is_some() {
        !ctx.rest.is_empty()
    } else {
        needs_fraction_space_after_items(ctx.rest)
    };
    if spaced && !state.ends_with_math_space() && trail_thin {
        emit_control_thin(control, state, runs);
    }
}

fn limit_base_space_text(kind: LimitBaseSpace, script: MathScript, after: bool) -> String {
    match kind {
        LimitBaseSpace::Operator(op) if after => space_after_operator(script, op).iter().collect(),
        LimitBaseSpace::Operator(op) => operator_space(script, op).iter().collect(),
        LimitBaseSpace::Thin if script.style() < MathStyle::Script => THIN_SPACE.to_string(),
        LimitBaseSpace::Thin => String::new(),
    }
}

fn emit_limit(
    control: &ControlStyle,
    l: &LimitAtom,
    (rest, outer_followed): (&[MathItem], bool),
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let base_op = l.base.as_ref().and_then(MathPart::single_operator_base);
    if let Some(kind) = base_op
        && state.after_operand()
    {
        let before = limit_base_space_text(kind, control.script, false);
        if !before.is_empty() {
            runs.push(control.symbol(&before));
            state.on_text(&before, false);
        }
    }
    runs.push(control.mark(Content::MathLimit(LimitMark::Start(l.side))));
    state.on_closed_mark(false);
    if let Some(base) = &l.base {
        emit_part_or_placeholder(
            control,
            Some(base),
            &PartEmitContext::soft(control.script, base_op.is_none() && outer_followed),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::MathLimit(LimitMark::Limit)));
    state.on_closed_mark(false);
    if let Some((lim, lim_script)) = &l.lim {
        emit_part_or_placeholder(
            control,
            Some(lim),
            &PartEmitContext::closed(*lim_script),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::MathLimit(LimitMark::End {
        operand: base_op.is_none(),
    })));
    state.on_closed_mark(base_op.is_none());
    let next_is_op_emu = matches!(next_after_in_items(rest, NextAfter::End), NextAfter::OpEmu);
    if let Some(kind) = base_op
        && !rest.is_empty()
        && !next_is_op_emu
    {
        let after = limit_base_space_text(kind, control.script, true);
        if !after.is_empty() {
            runs.push(control.symbol(&after));
            state.on_text(&after, false);
        }
    }
}

fn emit_grid(control: &ControlStyle, g: &GridAtom, state: &mut PrevState, runs: &mut Vec<Run>) {
    runs.push(control.mark(Content::Matrix(MatrixMark::Start(g.settings))));
    state.on_closed_mark(false);
    for (row_idx, row) in g.rows.iter().enumerate() {
        if row_idx > 0 {
            runs.push(control.mark(Content::Matrix(MatrixMark::Row)));
            state.on_closed_mark(false);
        }
        emit_grid_row(control, g, row, state, runs);
    }
    runs.push(control.mark(Content::Matrix(MatrixMark::End)));
    state.on_closed_mark(true);
}

fn emit_grid_row(
    control: &ControlStyle,
    g: &GridAtom,
    row: &[(CellJustification, MathPart)],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    for (justification, cell) in row {
        runs.push(control.mark(Content::Matrix(MatrixMark::Cell(*justification))));
        state.on_closed_mark(false);
        if g.aligned {
            let mut align = AlignState { control, column: 0 };
            emit_part(
                cell,
                &PartEmitContext::closed(control.script),
                state,
                Some(&mut align),
                runs,
            );
        } else if g.placeholder_empty {
            emit_part_or_placeholder(
                control,
                Some(cell),
                &PartEmitContext::closed(control.script),
                state,
                runs,
            );
        } else {
            emit_part(
                cell,
                &PartEmitContext::closed(control.script),
                state,
                None,
                runs,
            );
        }
    }
}

fn push_aligned_run(
    run: Run,
    align: &mut AlignState<'_>,
    state: &mut PrevState,
    out: &mut Vec<Run>,
) {
    let has_amp = run
        .content
        .iter()
        .any(|c| matches!(c, Content::Text(t) if t.contains('&')));
    if !has_amp {
        out.push(run);
        return;
    }
    let template = Run {
        content: Vec::new(),
        ..run.clone()
    };
    for item in run.content {
        if let Content::Text(ref s) = item
            && s.contains('&')
        {
            push_amp_parts(s, &template, align, state, out);
        } else {
            let mut piece = template.clone();
            piece.content.push(item);
            out.push(piece);
        }
    }
}

fn push_amp_parts(
    s: &str,
    template: &Run,
    align: &mut AlignState<'_>,
    state: &mut PrevState,
    out: &mut Vec<Run>,
) {
    for (index, part) in s.split('&').enumerate() {
        if index > 0 {
            align.column += 1;
            let jc = if align.column.is_multiple_of(2) {
                CellJustification::Right
            } else {
                CellJustification::Left
            };
            out.push(align.control.mark(Content::Matrix(MatrixMark::Cell(jc))));
            state.on_closed_mark(false);
        }
        if !part.is_empty() {
            let mut piece = template.clone();
            piece.content.push(Content::Text(part.to_owned()));
            out.push(piece);
            if index > 0 {
                state.on_text(part, false);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum ScriptBlockKind {
    Base {
        boxed: bool,
    },
    Operator {
        operator: char,
        drops: bool,
        grows: bool,
    },
}

impl ScriptBlockKind {
    const fn start(self, stacked: bool, followed: bool) -> ScriptMark {
        match self {
            Self::Operator { drops, .. } => ScriptMark::Operator { stacked, drops },
            Self::Base { boxed } => ScriptMark::Base {
                stacked,
                followed,
                boxed,
            },
        }
    }

    const fn grows(self) -> bool {
        matches!(self, Self::Operator { grows: true, .. })
    }

    const fn beside_operator(self) -> Option<char> {
        match self {
            Self::Operator {
                operator,
                drops: true,
                ..
            } => Some(operator),
            _ => None,
        }
    }
}

fn emit_scripts_block(
    control: &ControlStyle,
    (sub, sup): (Option<&ScriptedPart>, Option<&ScriptedPart>),
    (kind, followed): (ScriptBlockKind, bool),
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let saved_after_operand = state.after_operand();
    let beside = kind.beside_operator();
    let stacked = (sub.is_some() && sup.is_some()) || (sub.is_some() && beside.is_some());
    let grows = kind.grows();
    runs.push(control.mark(Content::Scripts(kind.start(stacked, followed))));
    state.after_grown_end = GrownEnd::None;
    if stacked {
        let start = beside.map_or(
            StackMark::Start {
                bar: None,
                centered: false,
            },
            StackMark::StartBeside,
        );
        runs.push(control.mark(Content::Stack(start)));
        state.on_closed_mark(false);
    }
    if let Some(sub) = sub {
        emit_script_part(
            control,
            &sub.part,
            (ScriptSide::Sub, sub.script, grows),
            state,
            runs,
        );
    }
    if stacked {
        runs.push(control.mark(Content::Stack(StackMark::Middle)));
        state.on_closed_mark(false);
    }
    if let Some(sup) = sup {
        emit_script_part(
            control,
            &sup.part,
            (ScriptSide::Sup, sup.script, grows),
            state,
            runs,
        );
    }
    if stacked {
        runs.push(control.mark(Content::Stack(StackMark::End)));
        state.on_closed_mark(true);
    }
    runs.push(control.mark(Content::Scripts(ScriptMark::After)));
    state.restore_operand(saved_after_operand);
    state.after_grown_end = GrownEnd::None;
}

fn emit_script_part(
    control: &ControlStyle,
    part: &MathPart,
    (side, script, grows): (ScriptSide, MathScript, bool),
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    runs.push(control.mark(Content::Scripts(ScriptMark::Start(side))));
    state.operand = OperandState::None;
    state.after_grown_end = GrownEnd::None;
    emit_nary_limit(
        control,
        part,
        (script, side == ScriptSide::Sup, grows),
        state,
        runs,
    );
    runs.push(control.mark(Content::Scripts(ScriptMark::End)));
    state.after_grown_end = GrownEnd::None;
}

/// Marks the start of a script base: the start of a base that may be a box, after which the
/// base's first run takes no space for a grown delimiter before it, unless the base is a box only
/// by its last run of normal text; else the box edge after an operand.
fn emit_script_box_start(
    control: &ControlStyle,
    box_start: Option<ScriptMark>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    if let Some(start) = box_start {
        runs.push(control.mark(Content::Scripts(start)));
        if start != ScriptMark::BoxStart(BaseBox::NormalText) {
            state.after_grown_end = GrownEnd::None;
        }
    } else if state.after_operand() {
        runs.push(control.mark(Content::MathBox(MathBoxMark::BoxEdge)));
    }
}

fn emit_script(
    control: &ControlStyle,
    s: &ScriptAtom,
    ctx: StructureEmitContext<'_>,
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let followed = ctx.outer_script_followed || rest_has_content_before_break(ctx.rest);
    let boxed = s.box_start.is_some();
    match &s.parts {
        ScriptParts::SubSup(parts) => {
            emit_script_box_start(control, s.box_start, state, runs);
            if let Some(base) = &parts.base {
                emit_part_or_placeholder(
                    control,
                    Some(base),
                    &PartEmitContext::script_base(control.script, true),
                    state,
                    runs,
                );
            }
            emit_scripts_block(
                control,
                (parts.sub.as_ref(), parts.sup.as_ref()),
                (ScriptBlockKind::Base { boxed }, followed),
                state,
                runs,
            );
        }
        ScriptParts::Single(children) => {
            for child in children {
                match child {
                    ScriptChild::Base(base) => {
                        emit_script_box_start(control, s.box_start, state, runs);
                        emit_part_or_placeholder(
                            control,
                            Some(base),
                            &PartEmitContext::script_base(control.script, true),
                            state,
                            runs,
                        );
                    }
                    ScriptChild::Sub(sub, script) => {
                        emit_single_script_child(
                            control,
                            sub,
                            (ScriptSide::Sub, *script, boxed, followed),
                            state,
                            runs,
                        );
                    }
                    ScriptChild::Sup(sup, script) => {
                        emit_single_script_child(
                            control,
                            sup,
                            (ScriptSide::Sup, *script, boxed, followed),
                            state,
                            runs,
                        );
                    }
                }
            }
        }
    }
    emit_base_trailing_punct_space(control, s.base(), ctx, state, runs);
    emit_fraction_space_after_base(control, s.base(), ctx.rest, state, runs);
    emit_relation_space_after_base(control, s.base(), ctx.rest, state, runs);
}

fn emit_single_script_child(
    control: &ControlStyle,
    part: &MathPart,
    (side, script, boxed, followed): (ScriptSide, MathScript, bool, bool),
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    let saved_after_operand = state.after_operand();
    runs.push(control.mark(Content::Scripts(ScriptMark::Base {
        stacked: false,
        followed,
        boxed,
    })));
    runs.push(control.mark(Content::Scripts(ScriptMark::Start(side))));
    state.operand = OperandState::None;
    state.after_grown_end = GrownEnd::None;
    emit_part_or_placeholder(
        control,
        Some(part),
        &PartEmitContext::closed(script),
        state,
        runs,
    );
    runs.push(control.mark(Content::Scripts(ScriptMark::End)));
    runs.push(control.mark(Content::Scripts(ScriptMark::After)));
    state.restore_operand(saved_after_operand);
    state.after_grown_end = GrownEnd::None;
}

fn emit_pre_script(
    control: &ControlStyle,
    p: &PreScriptAtom,
    rest: &[MathItem],
    state: &mut PrevState,
    runs: &mut Vec<Run>,
) {
    runs.push(control.mark(Content::Scripts(ScriptMark::PreStart)));
    runs.push(control.mark(Content::Stack(StackMark::StartRight)));
    runs.push(control.mark(Content::Scripts(ScriptMark::Start(ScriptSide::Sub))));
    state.on_closed_mark(false);
    emit_part_or_placeholder(
        control,
        p.sub.as_ref(),
        &PartEmitContext::closed(p.sub_script),
        state,
        runs,
    );
    runs.push(control.mark(Content::Scripts(ScriptMark::End)));
    runs.push(control.mark(Content::Stack(StackMark::Middle)));
    runs.push(control.mark(Content::Scripts(ScriptMark::Start(ScriptSide::Sup))));
    state.on_closed_mark(false);
    emit_part_or_placeholder(
        control,
        p.sup.as_ref(),
        &PartEmitContext::closed(p.sup_script),
        state,
        runs,
    );
    runs.push(control.mark(Content::Scripts(ScriptMark::End)));
    runs.push(control.mark(Content::Stack(StackMark::End)));
    runs.push(control.mark(Content::Scripts(ScriptMark::PreBase {
        boxed: p.boxed,
        delimited: p.delimited,
    })));
    state.on_closed_mark(false);
    if let Some(base) = &p.base {
        emit_part_or_placeholder(
            control,
            Some(base),
            &PartEmitContext::script_base(control.script, false),
            state,
            runs,
        );
    }
    runs.push(control.mark(Content::Scripts(ScriptMark::PreEnd)));
    state.after_grown_end = GrownEnd::None;
    emit_fraction_space_after_base(control, p.base.as_ref(), rest, state, runs);
}

// ---------------------------------------------------------------------------
// Typed neighbor queries on `&[MathItem]` (replacing all raw-XML lookaheads)
// ---------------------------------------------------------------------------

fn first_item_char(item: &MathItem) -> Option<(char, bool)> {
    match item {
        MathItem::NormalRun(_) => Some(('x', false)),
        MathItem::MathRun(run) => {
            let bold_digits = matches!(run.style, LetterStyle::Bold | LetterStyle::BoldItalic);
            run.text.chars().next().map(|c| {
                let c = shown(c);
                let mapped = if bold_digits && c.is_ascii_digit() {
                    letter(c, LetterStyle::Bold)
                } else {
                    c
                };
                (mapped, false)
            })
        }
        MathItem::Structure(s) => first_structure_char(s),
        _ => None,
    }
}

fn first_structure_char(s: &StructureAtom) -> Option<(char, bool)> {
    match &s.kind {
        StructureKind::Grid(g) if g.settings.kind == GridKind::EquationArray => None,
        StructureKind::Script(sc) => {
            let first = sc.base()?.items.first()?;
            match first {
                MathItem::MathRun(_) | MathItem::NormalRun(_) => {
                    first_item_char(first).map(|(c, _)| (c, true))
                }
                _ => Some(('x', false)),
            }
        }
        _ => Some(('x', false)),
    }
}

fn next_non_space_is_operator_item(item: &MathItem) -> bool {
    let MathItem::MathRun(run) = item else {
        return false;
    };
    run.text
        .chars()
        .find(|&c| c != ' ')
        .is_some_and(|c| operator(shown(c)))
}

fn trailing_punct_needs_thin(
    text: &str,
    prev_char: Option<char>,
    script: MathScript,
    next_item: Option<&MathItem>,
    part_end: PartEnd,
) -> bool {
    if script.style() >= MathStyle::Script {
        return false;
    }
    let mut ends = text.chars().rev();
    let Some(mark) = ends.next() else {
        return false;
    };
    let Some(next_item) = next_item else {
        return part_end == PartEnd::DelimiterToken
            && (ELLIPSES.contains(&mark)
                || matches!(mark, ',' | ';' | ':' | '.' | '?' | '\u{00BF}' | '\u{2063}'));
    };
    let Some((next, in_script_base)) = first_item_char(next_item) else {
        return false;
    };
    let before = ends.next().or(prev_char);
    if ELLIPSES.contains(&mark) {
        let followed_by_op = if in_script_base {
            leads(next)
        } else {
            operator(next)
        };
        return !followed_by_op && (next != ' ' || !next_non_space_is_operator_item(next_item));
    }
    if !SPACED_MARKS.contains(&mark) {
        return false;
    }
    // A space that starts the base of a script is math of the structure: the mark takes the
    // thin space that it takes before other math, and the space stays a plain space of the base.
    if next == ' ' && !in_script_base {
        return matches!(mark, ';' | '?' | '!' | '\u{203C}' | '\u{00A1}' | '\u{00BF}');
    }
    let blocked = operator_class(next) == Some(OperatorClass::Binary)
        || (operator_class(next) == Some(OperatorClass::Sign)
            && !in_script_base
            && ends_operand(mark));
    !blocked && !decimal(before, mark, next)
}

fn first_non_space_char_pair_str(text: &str) -> Option<(char, Option<char>)> {
    let mut found = None;
    for ch in text.chars() {
        if let Some(first) = found {
            return Some((first, Some(shown(ch))));
        }
        if ch != ' ' {
            found = Some(ch);
        }
    }
    found.map(|first| (first, None))
}

fn rest_has_content_before_break(rest: &[MathItem]) -> bool {
    rest.first()
        .is_some_and(|item| !matches!(item, MathItem::Break(_) | MathItem::Edge))
}

fn next_raw_char_hint_items(rest: &[MathItem], outer: NextAfter) -> Option<char> {
    for item in rest {
        match item {
            MathItem::MathRun(run) => {
                if let Some(ch) = run.text.chars().next() {
                    return Some(shown(ch));
                }
            }
            MathItem::Break(_) | MathItem::Edge => return None,
            _ => return Some('x'),
        }
    }
    outer.first_char_hint()
}

fn next_after_in_items(rest: &[MathItem], outer: NextAfter) -> NextAfter {
    for (pos, item) in rest.iter().enumerate() {
        let tail = rest.get(pos + 1..).unwrap_or(&[]);
        match item {
            MathItem::MathRun(run) => {
                if let Some((ch, next_in_run)) = first_non_space_char_pair_str(&run.text) {
                    let after = next_in_run.or_else(|| next_raw_char_hint_items(tail, outer));
                    return NextAfter::Char(shown(ch), after);
                }
            }
            MathItem::Structure(s) if matches!(s.kind, StructureKind::MathBox(ref b) if b.op_emu) =>
            {
                return NextAfter::OpEmu;
            }
            MathItem::Break(_) | MathItem::Edge => return NextAfter::End,
            _ => return NextAfter::Operand,
        }
    }
    outer
}

fn classify_after_items(
    after: &[MathItem],
    next_item: Option<&MathItem>,
    part_end: PartEnd,
) -> AfterRun {
    let Some(next_item) = after.first().or(next_item) else {
        return match part_end {
            PartEnd::EquationEnd => AfterRun::End,
            PartEnd::ClosedInner => AfterRun::ClosedInner,
            PartEnd::DelimiterToken => AfterRun::Content {
                comma_takes_thin: true,
                ellipsis_takes_thin: true,
            },
        };
    };
    if matches!(next_item, MathItem::Break(_) | MathItem::Edge) {
        return AfterRun::End;
    }
    let next_info = first_item_char(next_item);
    let ellipsis_takes_thin = next_info.is_some_and(|(c, in_base)| {
        let op = if in_base { leads(c) } else { operator(c) };
        !op && (c != ' ' || !next_non_space_is_operator_item(next_item))
    });
    // A space that starts the base of a script after the run is math of the structure: the
    // comma and the space that end the run take the thin space before it, and the space stays
    // a plain space of the base.
    if next_info.is_some_and(|(c, in_base)| c == ' ' && !in_base) {
        AfterRun::Space {
            ellipsis_takes_thin,
        }
    } else {
        AfterRun::Content {
            comma_takes_thin: next_info
                .is_some_and(|(c, _)| operator_class(c) != Some(OperatorClass::Binary)),
            ellipsis_takes_thin,
        }
    }
}

fn needs_fraction_space_after_items(rest: &[MathItem]) -> bool {
    needs_space_after_items(rest, true)
}

fn needs_diff_space_after_items(rest: &[MathItem]) -> bool {
    needs_space_after_items(rest, false)
}

fn needs_space_after_items(rest: &[MathItem], space_before_punct: bool) -> bool {
    for (pos, item) in rest.iter().enumerate() {
        let tail = rest.get(pos + 1..).unwrap_or(&[]);
        match item {
            MathItem::MathRun(run) => {
                if let Some((ch, more_in_run)) = first_non_space_pair_non_space(&run.text) {
                    return (!SPACED_MARKS.contains(&ch) || space_before_punct)
                        && fraction_space_before_run_char(false, tail, (ch, more_in_run));
                }
            }
            MathItem::NormalRun(run) => {
                let text = run
                    .content
                    .iter()
                    .find_map(|c| match c {
                        Content::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .unwrap_or("");
                if let Some((ch, more_in_run)) = first_non_space_pair_non_space(text) {
                    return (!SPACED_MARKS.contains(&ch) || space_before_punct)
                        && fraction_space_before_run_char(true, tail, (ch, more_in_run));
                }
            }
            MathItem::Structure(s) => return fraction_space_before_structure_atom(s),
            _ => return false,
        }
    }
    false
}

fn first_non_space_pair_non_space(text: &str) -> Option<(char, bool)> {
    let mut non_space = text.chars().filter(|&c| c != ' ');
    let first = non_space.next()?;
    Some((first, non_space.next().is_some()))
}

fn fraction_space_before_run_char(
    normal: bool,
    tail: &[MathItem],
    (ch, more_in_run): (char, bool),
) -> bool {
    if is_close_fence(ch) || ch.is_whitespace() {
        return false;
    }
    if SPACED_MARKS.contains(&ch) && !more_in_run && !tail.iter().any(MathItem::has_non_space) {
        return false;
    }
    if normal {
        return true;
    }
    let shown = shown(ch);
    !operator(shown) && !ELLIPSES.contains(&shown)
}

fn fraction_space_before_structure_atom(s: &StructureAtom) -> bool {
    match &s.kind {
        StructureKind::Fraction(_)
        | StructureKind::Nary(_)
        | StructureKind::Function(_)
        | StructureKind::GroupChr(_) => false,
        StructureKind::Grid(g) => g.settings.kind == GridKind::Matrix,
        StructureKind::MathBox(b) => !b.op_emu && !b.diff,
        StructureKind::Limit(l) => l
            .base
            .as_ref()
            .and_then(MathPart::single_operator_base)
            .is_none(),
        _ => true,
    }
}

// ---------------------------------------------------------------------------
// Per-run character styling and spacing table
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum BeforeRun {
    Other,
    MidlineTrigger,
    Comma,
    CommaSpace,
    Period,
    Operand,
    Ellipsis,
}

impl BeforeRun {
    const fn is_operand(self) -> bool {
        matches!(self, Self::Operand | Self::Ellipsis)
    }

    const fn is_ellipsis(self) -> bool {
        matches!(self, Self::Ellipsis)
    }

    const fn is_midline_trigger(self) -> bool {
        matches!(self, Self::MidlineTrigger)
    }
}

#[derive(Clone, Copy)]
enum AfterRun {
    End,
    ClosedInner,
    Space {
        ellipsis_takes_thin: bool,
    },
    Content {
        comma_takes_thin: bool,
        ellipsis_takes_thin: bool,
    },
}

impl AfterRun {
    const fn allows_trailing_comma_swallow(self) -> bool {
        matches!(self, Self::ClosedInner | Self::Content { .. })
    }

    const fn emits_clause_space(self) -> bool {
        matches!(self, Self::Content { .. })
    }

    const fn comma_takes_thin(self) -> bool {
        matches!(
            self,
            Self::Content {
                comma_takes_thin: true,
                ..
            }
        )
    }

    const fn ellipsis_takes_thin(self) -> bool {
        matches!(
            self,
            Self::Space {
                ellipsis_takes_thin: true
            } | Self::Content {
                ellipsis_takes_thin: true,
                ..
            }
        )
    }
}

#[derive(Clone, Copy)]
struct RunContext {
    before: BeforeRun,
    after: AfterRun,
    prev_char: Option<char>,
    unary_leading_sign: bool,
    /// Whether the run comes right after an edge of the equation, so that an operator that
    /// starts it keeps the class of one after an operand and only the space after it.
    after_edge: bool,
    next_after: NextAfter,
}

fn styled(
    text: &str,
    style: LetterStyle,
    ctx: RunContext,
    script: MathScript,
    next_takes_comma_space: bool,
) -> (String, bool) {
    let chars = map_math_chars(text, ctx.before.is_midline_trigger());
    let mut out = String::new();
    let start = consume_leading_comma_spaces(&mut out, &chars, ctx, script);
    let mut after_operand = ctx.before.is_operand();
    let mut after_ellipsis = ctx.before.is_ellipsis();
    let omit_last =
        next_takes_comma_space && ends_with_cross_run_comma_space(&chars, start, ctx.before);
    let limit = if omit_last {
        chars.len().saturating_sub(1)
    } else {
        chars.len()
    };
    let mut index = start;
    let mut beyond_edge = ctx.after_edge;
    while index < limit {
        let Some(&ch) = chars.get(index) else {
            break;
        };
        let unary_sign = ctx.unary_leading_sign && index == start;
        let step = if beyond_edge && !unary_sign && operator_class(ch).is_some() {
            let next_after = next_after_in_run(&chars, index, ctx.next_after);
            leading(
                &mut out,
                script,
                ch,
                next_after.is_some() && !next_after.stops_after(),
            );
            1
        } else {
            emit_math_char(
                &mut out,
                (style, script, ctx),
                &chars,
                index,
                (after_operand, after_ellipsis, unary_sign),
            )
        };
        if ch != BAR && ch != ' ' {
            beyond_edge = false;
            after_operand = ends_operand(ch);
            after_ellipsis = ELLIPSES.contains(&ch);
        }
        index += step;
    }
    (out, omit_last)
}

/// Whether `chars[start..]` ends with `, ` (which will be consumed with the next run's leading
/// `' '` to form a `,  ` clause space without emitting and later popping the trailing `' '`).
fn ends_with_cross_run_comma_space(chars: &[char], start: usize, before: BeforeRun) -> bool {
    let tail = chars.get(start..).unwrap_or(&[]);
    matches!(tail, [.., ',', ' ']) || (matches!(before, BeforeRun::Comma) && tail == [' '])
}

fn map_math_chars(text: &str, after_midline_trigger: bool) -> Vec<char> {
    let mut prev_trigger = after_midline_trigger;
    let mut chars = Vec::with_capacity(text.len());
    for raw in text.chars() {
        let mut ch = shown(raw);
        if ch == '\u{2026}' && prev_trigger {
            ch = '\u{22EF}';
        }
        prev_trigger = midline_ellipsis_trigger(ch);
        chars.push(ch);
    }
    chars
}

fn consume_leading_comma_spaces(
    out: &mut String,
    chars: &[char],
    ctx: RunContext,
    script: MathScript,
) -> usize {
    match ctx.before {
        BeforeRun::CommaSpace if swallows_comma_space(chars, 0, ctx) => {
            if chars.get(1).is_some() || ctx.after.emits_clause_space() {
                out.extend(clause_space(script));
            }
            1
        }
        BeforeRun::Comma if swallows_clause_space(chars, 0, ctx) => {
            if chars.get(2).is_some() || ctx.after.emits_clause_space() {
                out.extend(clause_space(script));
            }
            2
        }
        BeforeRun::Comma | BeforeRun::Period if swallows_comma_space(chars, 0, ctx) => {
            let next_takes_thin = chars.get(1).map_or(ctx.after.comma_takes_thin(), |&c| {
                operator_class(c) != Some(OperatorClass::Binary)
            });
            if script.style() < MathStyle::Script && next_takes_thin {
                out.push(THIN_SPACE);
            }
            1
        }
        _ => 0,
    }
}

fn swallows_comma_space(chars: &[char], space_index: usize, ctx: RunContext) -> bool {
    if chars.get(space_index) != Some(&' ') {
        return false;
    }
    match chars.get(space_index + 1) {
        Some(&next) => next != ' ',
        None => ctx.after.allows_trailing_comma_swallow(),
    }
}

fn swallows_clause_space(chars: &[char], space_index: usize, ctx: RunContext) -> bool {
    if chars.get(space_index) != Some(&' ') || chars.get(space_index + 1) != Some(&' ') {
        return false;
    }
    match chars.get(space_index + 2) {
        Some(&next) => next != ' ',
        None => ctx.after.allows_trailing_comma_swallow(),
    }
}

fn next_after_in_run(chars: &[char], index: usize, after_run: NextAfter) -> NextAfter {
    let tail = chars.get(index + 1..).unwrap_or(&[]);
    let Some(offset) = tail.iter().position(|&c| c != ' ') else {
        return after_run;
    };
    let Some(&ch) = tail.get(offset) else {
        return after_run;
    };
    let after = tail
        .get(offset + 1)
        .copied()
        .or_else(|| after_run.first_char_hint());
    NextAfter::Char(ch, after)
}

fn emit_math_char(
    out: &mut String,
    (style, script, ctx): (LetterStyle, MathScript, RunContext),
    chars: &[char],
    index: usize,
    (after_operand, after_ellipsis, unary_sign): (bool, bool, bool),
) -> usize {
    let Some(&ch) = chars.get(index) else {
        return 1;
    };
    let next_after = next_after_in_run(chars, index, ctx.next_after);
    match operator_class(ch) {
        Some(class) if after_operand && !(unary_sign && class == OperatorClass::Sign) => {
            between(out, script, (ch, class), next_after, after_ellipsis);
            1
        }
        Some(OperatorClass::Binary | OperatorClass::Relation) => {
            leading(
                out,
                script,
                ch,
                next_after.is_some() && !next_after.stops_after(),
            );
            1
        }
        _ => operand_char(out, (style, script, ctx), chars, index, after_operand),
    }
}

fn leading(out: &mut String, script: MathScript, ch: char, more: bool) {
    out.push(ch);
    if !more {
        return;
    }
    if ch == HELD_LEADING {
        out.extend(operator_space(script, ch));
    } else {
        out.extend(space_after_operator(script, ch));
    }
}

fn between(
    out: &mut String,
    script: MathScript,
    (ch, class): (char, OperatorClass),
    next_after: NextAfter,
    after_ellipsis: bool,
) {
    let postfix_sign = class == OperatorClass::Sign && next_after.is_postfix_sign();
    if !postfix_sign {
        if after_ellipsis && class != OperatorClass::Relation && script.style() < MathStyle::Script
        {
            out.push(THIN_SPACE);
        } else {
            out.extend(operator_space(script, ch));
        }
    }
    out.push(ch);
    if next_after.is_some() && !next_after.stops_after() {
        out.extend(space_after_operator(script, ch));
    }
}

fn operand_char(
    out: &mut String,
    (style, script, ctx): (LetterStyle, MathScript, RunContext),
    chars: &[char],
    index: usize,
    after_operand: bool,
) -> usize {
    let Some(&ch) = chars.get(index) else {
        return 1;
    };
    let ellipsis = ELLIPSES.contains(&ch) && script.style() < MathStyle::Script;
    if ellipsis && after_operand {
        out.push(THIN_SPACE);
    }
    out.push(letter(ch, style));
    if ch == ',' && swallows_clause_space(chars, index + 1, ctx) {
        let step = 1 + 2;
        if chars.get(index + step).is_some() || ctx.after.emits_clause_space() {
            out.extend(clause_space(script));
        }
        return step;
    }
    if matches!(ch, ',' | '.') && swallows_comma_space(chars, index + 1, ctx) {
        let next_takes_thin = chars
            .get(index + 2)
            .map_or(ctx.after.comma_takes_thin(), |&c| {
                operator_class(c) != Some(OperatorClass::Binary)
            });
        if script.style() < MathStyle::Script && next_takes_thin {
            out.push(THIN_SPACE);
        }
        return 2;
    }
    if (ellipsis && ellipsis_space_after(chars, index, ctx))
        || punctuation_space((script, style), chars, index, ctx.prev_char)
        || (ch == '\u{2061}'
            && chars
                .get(index + 1)
                .is_some_and(|&next| func_app_char_takes_thin(next)))
    {
        out.push(THIN_SPACE);
    }
    1
}

fn func_app_char_takes_thin(next: char) -> bool {
    next != ' '
        && !matches!(next, '(' | '[' | '{' | '\u{27E8}')
        && !is_operator_close_fence(next)
        && !SPACED_MARKS.contains(&next)
        && operator_class(next).is_none()
}

fn func_app_item_takes_thin(item: &MathItem) -> bool {
    if item.is_open_delimiter() {
        return false;
    }
    match item {
        MathItem::MathRun(run) => run
            .text
            .chars()
            .next()
            .is_some_and(func_app_char_takes_thin),
        MathItem::NormalRun(run) => run_first_text(run)
            .and_then(|mut chars| chars.next())
            .is_some_and(func_app_char_takes_thin),
        MathItem::Structure(_) => true,
        MathItem::Equation(part, _) | MathItem::FallbackRow(part, _) => {
            part.items.first().is_some_and(func_app_item_takes_thin)
        }
        MathItem::Break(_) | MathItem::Edge => false,
    }
}

fn ellipsis_space_after(chars: &[char], index: usize, ctx: RunContext) -> bool {
    let Some(&next) = chars.get(index + 1) else {
        return false;
    };
    if next != ' ' {
        return !operator(next);
    }
    chars
        .get(index + 1..)
        .unwrap_or(&[])
        .iter()
        .find(|&&c| c != ' ')
        .map_or(ctx.after.ellipsis_takes_thin(), |&c| !operator(c))
}

fn punctuation_space(
    (script, style): (MathScript, LetterStyle),
    chars: &[char],
    index: usize,
    prev_char: Option<char>,
) -> bool {
    let (Some(&ch), Some(&next)) = (chars.get(index), chars.get(index + 1)) else {
        return false;
    };
    if script.style() >= MathStyle::Script || !SPACED_MARKS.contains(&ch) {
        return false;
    }
    if next == ' ' {
        return matches!(ch, ';' | '?' | '!' | '\u{203C}' | '\u{00A1}' | '\u{00BF}')
            && chars
                .get(index + 2..)
                .is_some_and(|tail| tail.iter().any(|&c| c != ' '));
    }
    if operator_class(next) == Some(OperatorClass::Binary)
        || (operator_class(next) == Some(OperatorClass::Sign) && ends_operand(ch))
    {
        return false;
    }
    let before = index
        .checked_sub(1)
        .and_then(|before| chars.get(before).copied().map(|c| letter(c, style)))
        .or(prev_char);
    !decimal(before, ch, letter(next, style))
}

// ---------------------------------------------------------------------------
// Character classification & math spacing constants
// ---------------------------------------------------------------------------

fn operator_space(script: MathScript, ch: char) -> &'static [char] {
    if script.style() >= MathStyle::Script {
        &[]
    } else if relation(ch) {
        &RELATION_SPACE
    } else {
        &[OPERATOR_SPACE]
    }
}

fn space_after_operator(script: MathScript, ch: char) -> &'static [char] {
    let space = operator_space(script, ch);
    if space.is_empty() || script.is_display() || !script.in_no_structure() {
        space
    } else if relation(ch) {
        &[HAIR_SPACE, OPERATOR_BREAK_SPACE]
    } else {
        &[OPERATOR_BREAK_SPACE]
    }
}

fn clause_space(script: MathScript) -> &'static [char] {
    match script.style() {
        MathStyle::Display => &[EM_QUAD, EM_QUAD],
        MathStyle::Text => &[EN_QUAD],
        MathStyle::Script | MathStyle::ScriptScript => &[],
    }
}

fn is_math_space(ch: char) -> bool {
    matches!(
        ch,
        OPERATOR_SPACE | OPERATOR_BREAK_SPACE | HAIR_SPACE | THIN_SPACE | EN_QUAD | EM_QUAD
    )
}

fn ends_operand(ch: char) -> bool {
    !operator(ch) && !matches!(ch, '(' | '[' | '{' | '\u{27E8}' | ',' | ';' | '.')
}

fn fraction_space_after_char(ch: char) -> bool {
    !is_math_space(ch) && !is_open_fence(ch) && !leads(ch)
}

fn midline_ellipsis_trigger(ch: char) -> bool {
    matches!(
        operator_class(ch),
        Some(OperatorClass::Sign | OperatorClass::Relation)
    )
}

fn decimal(before: Option<char>, mark: char, next: char) -> bool {
    matches!(mark, ',' | '.')
        && next.is_ascii_digit()
        && before.is_some_and(|c| c.is_ascii_digit() || !ends_operand(c))
}

fn is_open_fence(ch: char) -> bool {
    matches!(
        ch,
        '(' | '['
            | '{'
            | '\u{27E8}'
            | '\u{2308}'
            | '\u{230A}'
            | '\u{27E6}'
            | '\u{27EA}'
            | '\u{2016}'
    )
}

fn is_close_fence(ch: char) -> bool {
    matches!(
        ch,
        ')' | ']'
            | '}'
            | '\u{27E9}'
            | '\u{2309}'
            | '\u{230B}'
            | '\u{27E7}'
            | '\u{27EB}'
            | '\u{2016}'
    )
}

fn is_operator_close_fence(ch: char) -> bool {
    is_close_fence(ch) && ch != '\u{2016}'
}

fn is_stop_punctuation(ch: char, after: Option<char>) -> bool {
    matches!(ch, ',' | ';' | ':' | '.' | '?' | '\u{00BF}')
        && !(matches!(ch, ',' | '.') && after.is_some_and(|d| d.is_ascii_digit()))
}

fn leads(ch: char) -> bool {
    matches!(
        operator_class(ch),
        Some(OperatorClass::Binary | OperatorClass::Relation)
    )
}

fn operator(ch: char) -> bool {
    operator_class(ch).is_some()
}

fn relation(ch: char) -> bool {
    operator_class(ch) == Some(OperatorClass::Relation)
}
