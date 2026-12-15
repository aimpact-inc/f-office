//! Typed intermediate representation for parsed Office Math (`m:oMath` / `m:oMathPara`).
//!
//! Phase 1 ([`super`]) parses OMML elements into [`ParsedEquation`] and [`MathPart`] trees with no
//! spacing decisions. Phase 2 ([`super::spacing`]) consumes these typed atoms in one linear pass
//! to insert all operator, punctuation, ellipsis, fraction, n-ary, delimiter, and structure
//! spacing without touching raw XML.

use crate::body::{
    BarSide, BorderBoxFlags, CellJustification, Content, GroupChrPlacement, LimitSide,
    MatrixSettings, Run, RunRecord, ScriptMark,
};
use crate::props::{FontRef, MathScript, RunProps};

use super::classes::{OperatorClass, operator_class};
use super::{MATH_FONT, shown};

/// A parsed `m:oMath` or `m:oMathPara` ready for Phase 2 spacing and run emission.
pub(crate) struct ParsedEquation {
    pub(super) kind: EquationKind,
    pub(super) script: MathScript,
    pub(super) part: MathPart,
}

/// Whether a [`ParsedEquation`] came from an inline/continued `m:oMath` or an `m:oMathPara`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EquationKind {
    /// Single `m:oMath` element (may continue across adjacent inline `m:oMath` equations).
    Inline,
    /// `m:oMathPara` (or other container): walks its child equations independently.
    Container,
}

/// A parsed sequence of math items (an equation or one argument slot of a structure).
#[derive(Default)]
pub(super) struct MathPart {
    pub(super) items: Vec<MathItem>,
    /// Tracked-change wrappers (`w:ins`, `w:del`, `w:moveFrom`, `w:moveTo`) enclosing slices of
    /// `items`, recorded innermost-first so Phase 2 attributes their emitted runs without
    /// breaking spacing visibility across wrapper boundaries.
    pub(super) changes: Vec<ChangeSpan>,
}

/// A tracked-change wrapper around `items[start..end]`.
pub(super) struct ChangeSpan {
    pub(super) start: usize,
    pub(super) end: usize,
    /// The mark of the change's runs.
    pub(super) mark: crate::authors::ChangeMark,
}

/// One parsed item in a [`MathPart`], produced by Phase 1 with no spacing decisions.
pub(super) enum MathItem {
    /// Non-normal math run (`m:r` without `m:nor`), guaranteed non-empty text.
    MathRun(Box<MathRunAtom>),
    /// Normal text run (`m:r` with `m:nor`), already constructed as a [`Run`].
    NormalRun(Box<Run>),
    /// Explicit break (`w:br` or `w:cr`) inside an `<m:r>`, carrying the math run's properties
    /// so an empty broken line keeps its math font height.
    Break(Box<Run>),
    /// The place where a run border that shows or frames the run (`w:bdr`) starts or stops
    /// between two items of a part, in an equation whose first item has no such border: the
    /// spacing on each side of it is that of an edge of the equation.
    Edge,
    /// An isolated `m:oMath` inside an `m:oMathPara`.
    Equation(Box<MathPart>, MathScript),
    /// A math structure with its pre-resolved control properties and parsed child parts.
    Structure(Box<StructureAtom>),
    /// An unrecognized math structure laid out inline as a row.
    FallbackRow(Box<MathPart>, MathScript),
}

/// A non-normal math run (`m:r` without `m:nor`) parsed in Phase 1.
pub(super) struct MathRunAtom {
    /// Raw text concatenated from `<m:t>` children (non-empty).
    pub(super) text: String,
    /// Math letter style (`m:sty`, defaulting to italic).
    pub(super) style: LetterStyle,
    /// Pre-resolved run properties (including math font and script depth).
    pub(super) props: RunProps,
    /// Resolved [`MathScript`] for this run.
    pub(super) script: MathScript,
    /// Whether this run is child index 0 of a script, n-ary, or function base (`m:e`), where a
    /// leading sign (`+`, `−`, `±`, `∓`) is unary even after a preceding operand.
    pub(super) unary_leading_sign: bool,
}

/// Control properties pre-resolved from a structure's `*Pr/m:ctrlPr` during Phase 1.
#[derive(Clone)]
pub(super) struct ControlStyle {
    pub(super) props: RunProps,
    pub(super) script: MathScript,
}

impl ControlStyle {
    /// Builds control properties for a child script level (such as an empty placeholder slot).
    pub(super) fn props_at(&self, script: MathScript) -> RunProps {
        let mut props = self.props.clone();
        if !script.in_no_structure() {
            props.size = script.outermost_size();
        }
        props.math_script = in_script(script);
        props
    }

    /// Creates a single-mark run with this structure's control properties.
    pub(super) fn mark(&self, content: Content) -> Run {
        run_with_props(self.props.clone(), content)
    }

    /// Creates a text control symbol run with this structure's control properties.
    pub(super) fn symbol(&self, text: &str) -> Run {
        self.mark(Content::Text(text.to_owned()))
    }

    /// Creates a text control symbol run at `script` (for child slots or placeholders).
    pub(super) fn symbol_at(&self, text: &str, script: MathScript) -> Run {
        run_with_props(self.props_at(script), Content::Text(text.to_owned()))
    }

    /// Creates a display-size large operator run with this structure's control properties.
    pub(super) fn large_operator(&self, operator: &str) -> Run {
        let mut run = self.symbol(operator);
        run.props.math_script = Some(self.script.without_outermost().large());
        run
    }
}

/// A parsed OMML structure carrying its pre-resolved [`ControlStyle`] and typed payload.
pub(super) struct StructureAtom {
    pub(super) control: ControlStyle,
    pub(super) kind: StructureKind,
}

/// Typed payload of every OMML structure supported by F-Office.
pub(super) enum StructureKind {
    Fraction(FractionAtom),
    Radical(RadicalAtom),
    Accent(AccentAtom),
    Bar(BarAtom),
    BorderBox(BorderBoxAtom),
    MathBox(MathBoxAtom),
    Function(FunctionAtom),
    Phantom(PhantomAtom),
    Delimiter(DelimiterAtom),
    Nary(NaryAtom),
    GroupChr(GroupChrAtom),
    Limit(LimitAtom),
    Grid(GridAtom),
    Script(ScriptAtom),
    PreScript(PreScriptAtom),
}

impl StructureKind {
    /// The parts of the structure, such as the numerator and the denominator of a fraction, the
    /// elements of a delimiter or the cells of a matrix.
    pub(super) fn parts_mut(&mut self) -> Vec<&mut MathPart> {
        match self {
            Self::Fraction(f) => [f.num.as_mut(), f.den.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
            Self::Radical(r) => [r.degree.as_mut(), r.element.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
            Self::Accent(AccentAtom { base, .. })
            | Self::Bar(BarAtom { base, .. })
            | Self::GroupChr(GroupChrAtom { base, .. }) => base.iter_mut().collect(),
            Self::BorderBox(BorderBoxAtom { content, .. })
            | Self::Phantom(PhantomAtom { content, .. }) => content.iter_mut().collect(),
            Self::MathBox(b) => vec![&mut b.content],
            Self::Function(f) => [f.name.as_mut(), f.argument.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
            Self::Delimiter(d) => d.elements.iter_mut().collect(),
            Self::Nary(n) => [
                n.sub.as_mut().map(|s| &mut s.part),
                n.sup.as_mut().map(|s| &mut s.part),
                n.element.as_mut(),
            ]
            .into_iter()
            .flatten()
            .collect(),
            Self::Limit(l) => [l.base.as_mut(), l.lim.as_mut().map(|(part, _)| part)]
                .into_iter()
                .flatten()
                .collect(),
            Self::Grid(g) => g.rows.iter_mut().flatten().map(|(_, part)| part).collect(),
            Self::Script(s) => match &mut s.parts {
                ScriptParts::Single(children) => children
                    .iter_mut()
                    .map(|child| match child {
                        ScriptChild::Base(part)
                        | ScriptChild::Sub(part, _)
                        | ScriptChild::Sup(part, _) => part,
                    })
                    .collect(),
                ScriptParts::SubSup(parts) => {
                    let SubSupParts { base, sub, sup } = &mut **parts;
                    [
                        base.as_mut(),
                        sub.as_mut().map(|s| &mut s.part),
                        sup.as_mut().map(|s| &mut s.part),
                    ]
                    .into_iter()
                    .flatten()
                    .collect()
                }
            },
            Self::PreScript(p) => [p.sub.as_mut(), p.sup.as_mut(), p.base.as_mut()]
                .into_iter()
                .flatten()
                .collect(),
        }
    }
}

/// The kind of a fraction (`m:fPr/m:type`) as F-Office draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FractionKind {
    /// Stacked, with a fraction bar (`bar`).
    Bar,
    /// Stacked, without a fraction bar (`noBar`).
    NoBar,
    /// Numerator, fraction slash and denominator on one baseline (`lin`).
    Linear,
    /// Numerator raised and denominator lowered across a fraction slash (`skw`).
    Skewed,
}

pub(super) struct FractionAtom {
    pub(super) kind: FractionKind,
    pub(super) num: Option<MathPart>,
    pub(super) den: Option<MathPart>,
    pub(super) num_script: MathScript,
    pub(super) den_script: MathScript,
}

pub(super) struct RadicalAtom {
    pub(super) has_degree: bool,
    pub(super) degree: Option<MathPart>,
    pub(super) degree_script: MathScript,
    pub(super) element: Option<MathPart>,
    pub(super) element_script: MathScript,
}

pub(super) struct AccentAtom {
    pub(super) character: String,
    pub(super) base: Option<MathPart>,
    pub(super) base_script: MathScript,
}

pub(super) struct BarAtom {
    pub(super) side: BarSide,
    pub(super) base: Option<MathPart>,
    pub(super) base_script: MathScript,
}

pub(super) struct BorderBoxAtom {
    pub(super) flags: BorderBoxFlags,
    pub(super) content: Option<MathPart>,
}

pub(super) struct MathBoxAtom {
    pub(super) op_emu: bool,
    pub(super) diff: bool,
    pub(super) content: MathPart,
}

pub(super) struct FunctionAtom {
    pub(super) name: Option<MathPart>,
    pub(super) argument: Option<MathPart>,
}

/// Visibility mode of an `m:phant` structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PhantomHide {
    /// Shown normally (`m:show` on or omitted).
    Shown,
    /// Takes its normal width/height without drawing ink (`m:show` off, `m:zeroWid` off).
    Phantom,
    /// Takes no width (`m:show` off, `m:zeroWid` on).
    ZeroWidth,
}

pub(super) struct PhantomAtom {
    pub(super) content: Option<MathPart>,
    pub(super) hide: PhantomHide,
}

pub(super) struct DelimiterAtom {
    pub(super) open: String,
    pub(super) separator: String,
    pub(super) close: String,
    /// True when the delimiter stays at base glyph height rather than growing.
    pub(super) base: bool,
    /// True when nested directly beside the same fence inside a grown outer delimiter.
    pub(super) nested: bool,
    pub(super) elem_script: MathScript,
    pub(super) elements: Vec<MathPart>,
}

/// A child [`MathPart`] paired with its resolved [`MathScript`] (for script and n-ary limits).
pub(super) struct ScriptedPart {
    pub(super) part: MathPart,
    pub(super) script: MathScript,
}

/// How an `m:nary` operator arranges its glyph and limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NaryLayout {
    /// Display-size operator with no visible limits.
    DisplayBare,
    /// Display-size operator with limits stacked over and under it.
    DisplayOverUnder,
    /// Display-size operator with limits placed beside it.
    DisplayBeside,
    /// Inline operator with subscript/superscript limits; `drops` tracks integral drop placement.
    Inline { drops: bool },
}

pub(super) struct NaryAtom {
    pub(super) operator: String,
    pub(super) sub: Option<ScriptedPart>,
    pub(super) sup: Option<ScriptedPart>,
    pub(super) element: Option<MathPart>,
    pub(super) grows: bool,
    pub(super) layout: NaryLayout,
}

pub(super) struct GroupChrAtom {
    pub(super) placement: GroupChrPlacement,
    pub(super) character: String,
    /// Operator character when `pos == vertJc` and `character` is a single math operator.
    pub(super) single_op: Option<char>,
    pub(super) base: Option<MathPart>,
    pub(super) base_script: MathScript,
}

/// Surrounding space kind when the base (`m:e`) of `m:limLow` / `m:limUpp` is a single operator.
#[derive(Clone, Copy)]
pub(super) enum LimitBaseSpace {
    Operator(char),
    Thin,
}

pub(super) struct LimitAtom {
    pub(super) side: LimitSide,
    pub(super) base: Option<MathPart>,
    pub(super) lim: Option<(MathPart, MathScript)>,
}

pub(super) struct GridAtom {
    pub(super) settings: MatrixSettings,
    pub(super) placeholder_empty: bool,
    pub(super) aligned: bool,
    pub(super) rows: Vec<Vec<(CellJustification, MathPart)>>,
}

/// Child element of an `m:sSub` or `m:sSup` structure in document order.
pub(super) enum ScriptChild {
    Base(MathPart),
    Sub(MathPart, MathScript),
    Sup(MathPart, MathScript),
}

/// Child parts of an `m:sSubSup` structure.
pub(super) struct SubSupParts {
    pub(super) base: Option<MathPart>,
    pub(super) sub: Option<ScriptedPart>,
    pub(super) sup: Option<ScriptedPart>,
}

/// Parts of a script structure (`m:sSub`, `m:sSup`, or `m:sSubSup`).
pub(super) enum ScriptParts {
    Single(Vec<ScriptChild>),
    SubSup(Box<SubSupParts>),
}

pub(super) struct ScriptAtom {
    pub(super) box_start: Option<ScriptMark>,
    pub(super) parts: ScriptParts,
}

pub(super) struct PreScriptAtom {
    pub(super) boxed: bool,
    pub(super) delimited: bool,
    pub(super) sub: Option<MathPart>,
    pub(super) sub_script: MathScript,
    pub(super) sup: Option<MathPart>,
    pub(super) sup_script: MathScript,
    pub(super) base: Option<MathPart>,
}

/// The style of the letters of a math run (`m:sty`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LetterStyle {
    /// Plain (`p`).
    Plain,
    /// Bold (`b`).
    Bold,
    /// Italic (`i`), the style of a run without `m:sty`.
    Italic,
    /// Bold italic (`bi`).
    BoldItalic,
}

impl MathItem {
    /// Whether this item draws non-space content (a structure, normal run, equation, or math run
    /// containing at least one non-`' '` character).
    pub(super) fn has_non_space(&self) -> bool {
        match self {
            Self::MathRun(run) => run.text.chars().any(|c| c != ' '),
            Self::Break(_) | Self::Edge => false,
            _ => true,
        }
    }

    /// Whether this item is an `m:f` fraction structure.
    pub(super) const fn is_fraction(&self) -> bool {
        matches!(
            self,
            Self::Structure(s) if matches!(s.kind, StructureKind::Fraction(_))
        )
    }

    /// Whether this item is a delimiter (`m:d`) or a math run whose first character is an opening
    /// fence (`(`, `[`, `{`, `⟨`).
    pub(super) fn is_open_delimiter(&self) -> bool {
        match self {
            Self::Structure(s) => matches!(s.kind, StructureKind::Delimiter(_)),
            Self::MathRun(run) => run
                .text
                .chars()
                .next()
                .is_some_and(|ch| matches!(ch, '(' | '[' | '{' | '\u{27E8}')),
            Self::NormalRun(run) => run
                .content
                .iter()
                .find_map(|c| match c {
                    Content::Text(t) => t.chars().next(),
                    _ => None,
                })
                .is_some_and(|ch| matches!(ch, '(' | '[' | '{' | '\u{27E8}')),
            _ => false,
        }
    }
}

impl MathPart {
    /// First item in this part that draws non-space content.
    pub(super) fn first_non_space(&self) -> Option<&MathItem> {
        self.items.iter().find(|item| item.has_non_space())
    }

    /// Last item in this part that draws non-space content.
    pub(super) fn last_non_space(&self) -> Option<&MathItem> {
        self.items.iter().rev().find(|item| item.has_non_space())
    }

    /// Whether the first non-space item of this part is a fraction (`m:f`).
    pub(super) fn starts_with_fraction(&self) -> bool {
        self.first_non_space().is_some_and(MathItem::is_fraction)
    }

    /// Whether the last non-space item of this part is a fraction (`m:f`).
    pub(super) fn ends_with_fraction(&self) -> bool {
        self.last_non_space().is_some_and(MathItem::is_fraction)
    }

    /// If this part holds a single math run whose shown text is one binary or relation operator,
    /// or a single baseline `m:groupChr` operator, returns its [`LimitBaseSpace`].
    pub(super) fn single_operator_base(&self) -> Option<LimitBaseSpace> {
        if self.items.len() != 1 {
            return None;
        }
        match self.items.first()? {
            MathItem::MathRun(run) => {
                let mut chars = run.text.chars().map(shown);
                let ch = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                matches!(
                    operator_class(ch),
                    Some(OperatorClass::Relation | OperatorClass::Binary)
                )
                .then_some(LimitBaseSpace::Operator(ch))
            }
            MathItem::Structure(s) => match &s.kind {
                StructureKind::GroupChr(gc) if gc.single_op.is_some() => Some(LimitBaseSpace::Thin),
                _ => None,
            },
            _ => None,
        }
    }
}

impl ScriptAtom {
    /// The base (`m:e`) part of this script structure, if present.
    pub(super) fn base(&self) -> Option<&MathPart> {
        match &self.parts {
            ScriptParts::SubSup(parts) => parts.base.as_ref(),
            ScriptParts::Single(children) => children.iter().find_map(|c| match c {
                ScriptChild::Base(part) => Some(part),
                _ => None,
            }),
        }
    }
}

/// Constructs a plain [`Run`] with `props` and one [`Content`] piece.
pub(super) fn run_with_props(props: RunProps, content: Content) -> Run {
    Run {
        style: None,
        props,
        content: vec![content],
        revisions: Default::default(),
        starts_buffer: false,
        buffer_only: crate::body::BufferOnly::default(),
        record: RunRecord::default(),
        code_format: None,
        links: Vec::new(),
        display_align: None,
        format_change: None,
        comments: Vec::new(),
        label: false,
        nested_paragraph: None,
        source: crate::source_span::SourceSpan::NONE,
    }
}

/// The properties that every math run but normal text takes: the math font and script level.
pub(super) fn math_props(script: MathScript) -> RunProps {
    let font = FontRef::Name(MATH_FONT.to_owned());
    RunProps {
        font_ascii: Some(font.clone()),
        font_hansi: Some(font),
        math_script: in_script(script),
        math: Some(true),
        ..RunProps::default()
    }
}

/// The scripts of a run for its properties: `None` outside every script.
pub(super) fn in_script(script: MathScript) -> Option<MathScript> {
    script.is_scaled().then_some(script.without_outermost())
}

/// Creates a run with default math properties for `script`.
pub(super) fn text_run(content: Content, script: MathScript) -> Run {
    run_with_props(math_props(script), content)
}

/// Creates a text symbol run with default math properties for `script`.
pub(super) fn symbol(text: &str, script: MathScript) -> Run {
    text_run(Content::Text(text.to_owned()), script)
}
