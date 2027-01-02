//! Measuring: a paragraph's properties after the cascade, its list label, its runs as pieces
//! with their widths, and the frame that its lines fill.

use std::num::NonZeroU32;
use std::rc::Rc;

use f_office_paint::Image;
use f_office_units::{Edges, Length, div_round_i128};

use crate::body::{
    Content, GapMinimum, GrownMark, InlineDrawing, NoteMark, NumberRef, Paragraph, Run, RunRecord,
    StackMark,
};
use crate::character_class::CharacterClass;
use crate::kinsoku::{CharBreak, Kinsoku};
use crate::lines::{Frame, JointGaps, LeadingBreaks, Line, Piece, Shrink, advance, break_lines};
use crate::mode::ModeRules;
use crate::note_setup::NoteLabel;
use crate::numbering::{Label, LabelAlign, Suffix};
use crate::params;
use crate::params::{AUTO_TEXT_DARK_LUMA, LUMA_WEIGHTS};
use crate::picture::{Picture, bullet_natural_size};
use crate::properties::Property;
use crate::props::{
    Alignment, BidiLanguageClass, Color, EastAsianScript, HtmlAutoSpacing, ParaProps, RunProps,
    TabKind, TabStop, Underline, WHITE,
};
use crate::styles::Justification;
use crate::tabs::Tabs;
use crate::text::{FaceIndex, SpaceKind};
use crate::warnings::Feature;

use super::decisions::{self, RevisionReading};
use super::{Layout, Resolved, Within};

/// What the measuring of a paragraph's runs takes from the paragraph: its direction, for the
/// faces of its manual line breaks, and the room of a horizontal rule in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct MeasuredParagraph {
    direction: ParagraphDirection,
    rule_room: RuleRoom,
}

/// The measured pieces of a paragraph's runs together with per-run grid, fit-text, and
/// header/footer page-field ranges.
#[derive(Default)]
struct MeasuredRuns {
    pieces: Vec<Piece>,
    off_grid: Vec<u32>,
    fit_runs: Vec<fit_text::FitRun>,
    page_fields: Vec<std::ops::Range<usize>>,
    open_ruby: Option<rubies::OpenRuby>,
    rubies: Vec<rubies::Ruby>,
}

/// The direction of the paragraph currently being measured, used for manual line break faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ParagraphDirection {
    /// Left-to-right paragraph (`w:bidi` unset or false).
    #[default]
    LeftToRight,
    /// Right-to-left paragraph (`w:bidi` true).
    RightToLeft,
}

impl ParagraphDirection {
    /// Whether this direction is right to left.
    pub(super) const fn is_rtl(self) -> bool {
        matches!(self, Self::RightToLeft)
    }
}

mod accents;
mod bars;
mod border_boxes;
mod fit_text;
mod gap_minimums;
mod group_chrs;
mod grown_delimiters;
mod horizontal_rules;
mod hyphen_points;
mod limits;
mod matrices;
mod nary;
mod radicals;
mod rubies;
mod scripts;
mod slashes;
mod structures;

use gap_minimums::Stacked;
pub(super) use gap_minimums::bar_edges;
use grown_delimiters::Grown;
use horizontal_rules::RuleRoom;
pub(super) use hyphen_points::HyphenRun;
use hyphen_points::WordRules;
use structures::{OpenStructures, close_equation_end, last_italic_correction};

/// The most that each space of a justified line may shrink: a quarter of its width. To take one
/// more word, each space also shrinks by at most half the stretch per gap that the line would
/// need without that word.
pub(super) const JUSTIFIED_SHRINK: Shrink = Shrink {
    permille: params::JUSTIFIED_SPACE_SHRINK,
    stretch_permille: params::NEXT_WORD_STRETCH_SHARE,
    natural: (0, 0),
    joints: JointGaps { seen: 0, other: 0 },
};

/// The gaps that the letter joints of a justified line whose joints after a seen take kashidas
/// count as, beside its spaces, when the line takes one more word by shrinking its spaces.
const KASHIDA_JOINT_GAPS: JointGaps = JointGaps {
    seen: params::NEXT_WORD_SEEN_JOINT_GAPS,
    other: params::NEXT_WORD_JOINT_GAPS,
};

/// How far a justified line with the justification of `WordPerfect` may run past its width to
/// take a word: a share of its natural width up to the word's end. Its spaces shrink only as
/// its drawing narrows the line.
pub(super) const WORD_PERFECT_SHRINK: Shrink = Shrink {
    permille: 0,
    stretch_permille: 0,
    natural: params::WORDPERFECT_LINE_SHRINK,
    joints: JointGaps { seen: 0, other: 0 },
};

/// The text that Word's English edition shows for a page reference to a bookmark that the
/// document does not have.
const MISSING_BOOKMARK: &str = "Error! Bookmark not defined.";

/// The text of an English number REF whose source bookmark does not exist.
const MISSING_REFERENCE: &str = "Error! Reference source not found.";

/// What a character is for Word's automatic space between East Asian text and Latin text or
/// digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spacing {
    /// A Chinese, Japanese or Korean letter: an ideograph, kana or Hangul
    /// ([`CharacterClass::EastAsianSpacing`]).
    EastAsian,
    /// A digit from 0 to 9.
    Digit,
    /// A Latin letter.
    Latin,
    /// Anything else, such as a space or punctuation.
    Other,
}

fn spacing_class(ch: char, side: crate::text::FontSide) -> Spacing {
    match ch {
        '\u{30FB}' | '\u{30FC}' => Spacing::Other,
        '\u{3100}'..='\u{312F}' | '\u{3300}'..='\u{33FF}' => Spacing::EastAsian,
        ch if CharacterClass::EastAsianSpacing.contains(ch) => Spacing::EastAsian,
        '0'..='9' => Spacing::Digit,
        'A'..='Z' | 'a'..='z' => Spacing::Latin,
        '\u{00C0}'..='\u{024F}' | '\u{0370}'..='\u{04FF}'
            if side != crate::text::FontSide::EastAsian && ch.is_alphabetic() =>
        {
            Spacing::Latin
        }
        _ => Spacing::Other,
    }
}

/// Whether the paragraph puts an automatic space between the letters of the glyphs `a` and `b`:
/// an East Asian letter beside a digit where it spaces `digits` (`w:autoSpaceDN`), or beside a
/// Latin letter where it spaces `latin` ones (`w:autoSpaceDE`).
pub(super) fn spaced_letters(
    a: &crate::text::Glyph,
    b: &crate::text::Glyph,
    (digits, latin): (bool, bool),
) -> bool {
    match (
        spacing_class(a.symbol_source.unwrap_or(a.ch), a.side),
        spacing_class(b.symbol_source.unwrap_or(b.ch), b.side),
    ) {
        (Spacing::EastAsian, Spacing::Digit) | (Spacing::Digit, Spacing::EastAsian) => digits,
        (Spacing::EastAsian, Spacing::Latin) | (Spacing::Latin, Spacing::EastAsian) => latin,
        _ => false,
    }
}

/// How much the spaces of a line may shrink, for a paragraph alignment, a compatibility mode
/// and the justification that the line takes ([`decisions::justification`]).
pub(super) fn shrink(
    alignment: Option<Alignment>,
    rules: ModeRules,
    justification: Justification,
) -> Shrink {
    match (
        alignment.filter(|&alignment| alignment.justified()),
        justification,
    ) {
        (Some(_), _) if rules.shrinks_justified_spaces() => JUSTIFIED_SHRINK,
        (Some(Alignment::Both), Justification::WordPerfect) => WORD_PERFECT_SHRINK,
        _ => Shrink::default(),
    }
}

/// Maps UTF-8 byte offsets in a measured text batch to piece indices in `O(1)` (ASCII)
/// or `O(log N)` (non-ASCII), matching `start + shaper.count(&props, text.get(..at).unwrap_or(""))`.
struct ByteToGlyph {
    start: usize,
    len: usize,
    char_bytes: Option<Vec<usize>>,
    char_offsets: Vec<usize>,
}

impl ByteToGlyph {
    fn new(start: usize, text: &str, char_offsets: Vec<usize>) -> Self {
        let char_bytes = (!char_offsets.is_empty() && !text.is_ascii()).then(|| {
            let mut bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).collect();
            bytes.push(text.len());
            bytes
        });
        Self {
            start,
            len: text.len(),
            char_bytes,
            char_offsets,
        }
    }

    fn at(&self, byte: usize) -> usize {
        if self.char_offsets.is_empty() {
            return self.start;
        }
        let char_index = match &self.char_bytes {
            None if byte <= self.len => Some(byte),
            None => None,
            Some(bytes) => bytes.binary_search(&byte).ok(),
        };
        match char_index.and_then(|idx| self.char_offsets.get(idx)) {
            Some(&offset) => self.start + offset,
            None => self.start,
        }
    }
}

/// The text of runs that follow each other with the same properties, which waits for the runs
/// after it.
struct Pending {
    /// The properties of the runs.
    props: RunProps,
    /// Their text.
    text: String,
    /// Where each run after the first starts in the text, in bytes, when its revision IDs or
    /// its run record differ from those of the run before, when it starts a text buffer, or
    /// when a field mark lies before it.
    starts: Vec<usize>,
    /// Where each run after the first starts in the text, in bytes, whatever the runs differ
    /// in.
    joins: Vec<usize>,
    /// Where each run that starts a text buffer starts in the text, in bytes, the first run
    /// among them. Only the trace of the test tools reads it, through the glyphs.
    buffer_starts: Vec<usize>,
    /// Whether a field mark lies between the text so far and the text that joins next: a
    /// field result starts or a field ends there, or a hyperlink's edge on a target whose
    /// writer takes a hyperlink as a field.
    field_mark: bool,
    /// The revision IDs of the last run, as the writer reads them.
    revisions: [Option<u32>; 4],
    /// How the writer reads the revision IDs.
    reading: RevisionReading,
    /// The run record of the last run.
    record: RunRecord,
    /// Where a run starts in the text, in bytes, whose bidi language has another class than
    /// that of the run before, with that class.
    classes: Vec<(usize, Option<BidiLanguageClass>)>,
    /// The class of the bidi language of the last run.
    class: Option<BidiLanguageClass>,
    /// Where the text of each run starts in the text, in bytes, with the index of the run
    /// among the runs of its paragraph; empty for the value of a field that layout computes,
    /// whose glyphs take the index of the run that shows it.
    runs: Vec<(usize, u32)>,
    /// Whether the first text of this pending batch began at the head of its `<w:r>` (false
    /// after an in-run tab or line break).
    starts_at_run_head: bool,
    /// Initial UTF-16 offset into the current text piece (`1` when continuing immediately after a
    /// `w:tab` with matching properties, revision IDs, and run record in the same text buffer).
    in_run_start: u32,
}

/// The run identity of a preceding tab (`w:tab`) whose 1 UTF-16 code unit starts the text-piece
/// count for immediately following text in the same text buffer.
struct TabPrefix {
    props: RunProps,
    revisions: [Option<u32>; 4],
    record: RunRecord,
}

impl TabPrefix {
    /// Whether text in `run` with resolved `props` continues this tab's text piece at offset 1.
    fn matches(&self, props: &RunProps, run: &Run, reading: RevisionReading) -> bool {
        !run.starts_buffer
            && self.props.joins(props)
            && self.revisions == reading.read(run.revisions)
            && self.record == run.record
    }

    /// Updates `slot` after measuring a `content` item of `run` with resolved `props`.
    fn update(
        slot: &mut Option<Self>,
        content: &Content,
        props: &RunProps,
        run: &Run,
        quirks: &crate::quirks::Quirks,
    ) {
        match content {
            Content::Text(_) => *slot = None,
            Content::Tab => {
                *slot = Some(Self {
                    props: props.clone(),
                    revisions: RevisionReading::of(quirks).read(run.revisions),
                    record: run.record.clone(),
                });
            }
            Content::FieldMark
            | Content::HyperlinkEdge
            | Content::ControlEdge
            | Content::RemovedEdge => {
                if decisions::starts_text_object(quirks, content) {
                    *slot = None;
                }
            }
            _ if decisions::ends_text(quirks, content) => *slot = None,
            _ => {}
        }
    }
}

/// Gives the glyphs of joined text the indexes of their runs: `firsts` holds the index of the
/// first piece of each run's text with the run's index, in order.
fn name_joined_runs(pieces: &mut [Piece], firsts: &[(usize, u32)]) {
    let end = pieces.len();
    for (at, &(first, run)) in firsts.iter().enumerate() {
        let next = firsts.get(at + 1).map_or(end, |&(next, _)| next);
        for piece in pieces.get_mut(first..next).unwrap_or_default() {
            if let Piece::Glyph(glyph) = piece {
                glyph.place.run = Some(run);
            }
        }
    }
}

/// Records a run index whose `w:rPr/w:snapToGrid` turns off the section's character grid.
fn record_off_grid(off_grid: &mut Vec<u32>, index: u32, props: &RunProps) {
    if props.snap_to_grid == Some(false) {
        off_grid.push(index);
    }
}

/// Gives each glyph of `pieces` from `from` on that has no run's index yet the index `run`: the
/// glyphs of a content of that run that is not text of the runs, such as a symbol or a computed
/// value.
fn name_runs(pieces: &mut [Piece], from: usize, run: u32) {
    for piece in pieces.get_mut(from..).unwrap_or_default() {
        if let Piece::Glyph(glyph) = piece
            && glyph.place.run.is_none()
        {
            glyph.place.run = Some(run);
        }
    }
}

/// Script/font-side class tracked by [`SideSpanState`] for mode-15 256-char sub-piece restarts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SpanSide {
    Open,
    Other,
    HighAnsi,
    Complex,
}

impl From<crate::text::FontSide> for SpanSide {
    fn from(side: crate::text::FontSide) -> Self {
        match side {
            crate::text::FontSide::Open => Self::Open,
            // East Asian sub-pieces do not reset here.
            crate::text::FontSide::Other | crate::text::FontSide::EastAsian => Self::Other,
            crate::text::FontSide::HighAnsi => Self::HighAnsi,
            crate::text::FontSide::ComplexScript => Self::Complex,
        }
    }
}

/// Tracks font-side, complex-script, and non-Latin-1 emoji transitions within a run for mode-15
/// 256-char sub-piece restarts (`TextPlace::in_side`).
struct SideSpanState {
    splits_sides: bool,
    prev_side: SpanSide,
    prev_emoji: bool,
}

impl SideSpanState {
    const fn new(device: &crate::grid::Device) -> Self {
        Self {
            splits_sides: !matches!(
                device.writer_side(crate::text::FontSide::Other),
                crate::text::FontSide::Open
            ),
            prev_side: SpanSide::Open,
            prev_emoji: false,
        }
    }

    fn reset(&mut self) {
        self.prev_side = SpanSide::Open;
        self.prev_emoji = false;
    }

    /// Advances over `glyph` and returns whether `in_side` restarts at `glyph`.
    fn step(&mut self, glyph: &crate::text::Glyph, all_complex: bool) -> bool {
        if !self.splits_sides {
            return false;
        }
        let side = if !all_complex && crate::text::is_complex_script(glyph.ch) {
            SpanSide::Complex
        } else if glyph.ch == ' ' && !all_complex {
            SpanSide::Other
        } else {
            SpanSide::from(glyph.side)
        };
        let emoji = crate::character_class::is_emoji_above_latin_1(glyph.ch);
        let side_changed =
            side != SpanSide::Open && self.prev_side != SpanSide::Open && side != self.prev_side;
        let restart = emoji || self.prev_emoji || side_changed;
        if !emoji && side != SpanSide::Open {
            self.prev_side = side;
        }
        self.prev_emoji = emoji;
        restart
    }
}

/// Marks with `mark` each glyph of `pieces` at one of `indexes`.
fn mark_glyphs(pieces: &mut [Piece], indexes: &[usize], mark: impl Fn(&mut crate::text::Glyph)) {
    for &index in indexes {
        if let Some(Piece::Glyph(glyph)) = pieces.get_mut(index) {
            mark(glyph);
        }
    }
}

/// Whether a non-glyph piece leaves an active character-bordered run uninterrupted.
const fn is_border_transparent(piece: &Piece) -> bool {
    matches!(
        piece,
        Piece::Note(_, _)
            | Piece::Endnote(_)
            | Piece::NoteMarkEnd(_)
            | Piece::EndnoteMarkEnd(_)
            | Piece::DropDownEnd(_)
            | Piece::Comment(_)
            | Piece::Strut(_)
            | Piece::Clear
    )
}

/// Script sub-run bucket for character-border vertical-room grouping: `2` for complex-script
/// characters in a non-complex run, `1` for `FontSide::EastAsian` under a non-default
/// `w:eastAsia` font, and `0` otherwise.
fn border_run_bucket(glyph: &crate::text::Glyph, split_east_asia: bool, all_complex: bool) -> u8 {
    if !all_complex && crate::text::is_complex_script(glyph.ch) {
        2
    } else {
        u8::from(split_east_asia && glyph.side == crate::text::FontSide::EastAsian)
    }
}

/// Adds run-start splits for runs whose resolved `w:eastAsia` font is not Word's default
/// (`Times New Roman`) and that begin with a `U+2000..=U+2BFF` symbol or punctuation character
/// not round-tripping in any legacy Windows ANSI/CJK code page (`is_unmapped_symbol`, including
/// General Punctuation spaces `U+2000..=U+200A`, `U+202F`, `U+205F` and unmapped math/geometric
/// symbols such as `U+2212` and `U+25BA`): Word groups that leading symbol and any immediately
/// following `U+2000..=U+2BFF` characters into their own text object and starts a new run (and
/// 256-character piece count) at the first character outside `U+2000..=U+2BFF`.
fn add_east_asian_leading_splits(
    pieces: &[Piece],
    firsts: &mut Vec<usize>,
    starts_at_run_head: bool,
) {
    let mut extra = Vec::new();
    let skip = usize::from(!starts_at_run_head);
    for (pos, &run_start) in firsts.iter().enumerate().skip(skip) {
        let run_end = firsts.get(pos + 1).copied().unwrap_or(pieces.len());
        let Some(Piece::Glyph(first)) = pieces.get(run_start) else {
            continue;
        };
        if !crate::character_class::is_unmapped_symbol(first.ch) {
            continue;
        }
        let mut cursor = run_start + 1;
        while cursor < run_end {
            match pieces.get(cursor) {
                Some(Piece::Glyph(glyph)) if ('\u{2000}'..='\u{2BFF}').contains(&glyph.ch) => {
                    cursor += 1;
                }
                _ => break,
            }
        }
        if cursor < run_end {
            extra.push(cursor);
        }
    }
    firsts.extend(extra);
}

/// Non-default-`eastAsia` sub-run bucket for Unicode blocks that Word segments into separate
/// text objects whenever the run's resolved `w:eastAsia` font is not `Times New Roman`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtendedBlock {
    Normal,
    IpaExtensions,
    CyrillicSupplement,
    PhoneticExtensions,
    LatinExtAdditional,
    GreekExtended,
}

/// The sub-run bucket of `ch` under a non-default `w:eastAsia` font, or `None` for characters
/// that stay with the preceding bucket (such as Latin Extended-C).
const fn extended_block(ch: char) -> Option<ExtendedBlock> {
    match ch {
        '\u{0250}'..='\u{02AF}' => Some(ExtendedBlock::IpaExtensions),
        '\u{0500}'..='\u{052F}' => Some(ExtendedBlock::CyrillicSupplement),
        '\u{1D00}'..='\u{1DBF}' => Some(ExtendedBlock::PhoneticExtensions),
        '\u{1E00}'..='\u{1EFF}' => Some(ExtendedBlock::LatinExtAdditional),
        '\u{1F00}'..='\u{1FFF}' => Some(ExtendedBlock::GreekExtended),
        '\u{2C60}'..='\u{2C7F}' => None,
        _ => Some(ExtendedBlock::Normal),
    }
}

/// Adds run-start splits at transitions into, out of, or between Unicode extended blocks
/// (`U+0250..=U+02AF`, `U+0500..=U+052F`, `U+1D00..=U+1DBF`, `U+1E00..=U+1EFF`,
/// `U+1F00..=U+1FFF`) in runs whose resolved `w:eastAsia` font is not Word's default
/// (`Times New Roman`).
fn add_east_asian_block_splits(pieces: &[Piece], start: usize, firsts: &mut Vec<usize>) {
    let mut prev: Option<ExtendedBlock> = None;
    let mut extra = Vec::new();
    for (index, piece) in pieces.iter().enumerate().skip(start) {
        let Piece::Glyph(glyph) = piece else {
            prev = None;
            continue;
        };
        if let Some(block) = extended_block(glyph.ch) {
            if let Some(was) = prev
                && was != block
            {
                extra.push(index);
            }
            prev = Some(block);
        }
    }
    firsts.extend(extra);
}

impl Pending {
    /// Adds the text `text` of the run `run`, which draws with the same properties, and which
    /// is `first` when the text starts the run. Runs with the same properties, revision IDs and
    /// run records, an accepted insertion among them, are one text object, unless the run
    /// starts a text buffer. Text after a field mark starts a text object, also inside a run;
    /// it is still measured with the text before it.
    fn join(&mut self, text: &str, run: &Run, first: bool) {
        let revisions = self.reading.read(run.revisions);
        let new_run = run.starts_buffer || self.revisions != revisions || self.record != run.record;
        let after_mark = std::mem::take(&mut self.field_mark);
        if after_mark || (first && new_run) {
            self.starts.push(self.text.len());
        }
        if first && !self.text.is_empty() {
            self.joins.push(self.text.len());
        }
        if first && run.starts_buffer {
            self.buffer_starts.push(self.text.len());
        }
        self.revisions = revisions;
        self.record.clone_from(&run.record);
        self.text.push_str(text);
    }

    /// Notes, before the text of the run of index `run` among the runs of its paragraph joins,
    /// that the run's text starts here.
    fn start_run(&mut self, run: u32) {
        self.runs.push((self.text.len(), run));
    }

    /// Notes, before [`Self::join`] adds the text of a run, that the run's bidi language has
    /// the class `class`: the letters of the runs join, and each run keeps its class.
    fn start_class(&mut self, class: Option<BidiLanguageClass>) {
        if self.class != class {
            self.classes.push((self.text.len(), class));
            self.class = class;
        }
    }

    /// The text `text` of a first run `run`, with the properties `props`, which is the run of
    /// index `index` among the runs of its paragraph.
    fn new(props: &RunProps, text: &str, (run, index): (&Run, u32)) -> Self {
        Self {
            runs: vec![(0, index)],
            revisions: run.revisions,
            record: run.record.clone(),
            buffer_starts: if run.starts_buffer {
                vec![0]
            } else {
                Vec::new()
            },
            ..Self::alone(props, text.to_owned())
        }
    }

    /// The same text, whose revision IDs, its own and those of the runs that join it, the writer
    /// reads as `reading` says.
    fn reading(self, reading: RevisionReading) -> Self {
        Self {
            revisions: reading.read(self.revisions),
            reading,
            ..self
        }
    }

    /// Records whether the first text of this batch started at the head of its `<w:r>`.
    fn at_run_head(self, starts_at_run_head: bool) -> Self {
        Self {
            starts_at_run_head,
            ..self
        }
    }

    /// Sets the initial UTF-16 offset into the current text piece (`1` after a matching `w:tab`).
    fn with_in_run_start(self, in_run_start: u32) -> Self {
        Self {
            in_run_start,
            ..self
        }
    }

    /// The text `text` with the properties `props`, which no other text joins: the value
    /// of a field that layout computes.
    fn alone(props: &RunProps, text: String) -> Self {
        Self {
            props: props.clone(),
            text,
            starts: Vec::new(),
            joins: Vec::new(),
            buffer_starts: Vec::new(),
            field_mark: false,
            revisions: [None; 4],
            reading: RevisionReading::AS_WRITTEN,
            record: RunRecord::default(),
            classes: Vec::new(),
            class: props.bidi_class,
            runs: Vec::new(),
            starts_at_run_head: true,
            in_run_start: 0,
        }
    }
}

/// Gives the glyphs of runs with `w:rtl` the class of their run's bidi language: `classes`
/// holds the index of the first piece of each run whose class differs from the run before.
fn set_classes(pieces: &mut [Piece], classes: &[(usize, Option<BidiLanguageClass>)]) {
    for &(from, class) in classes {
        for piece in pieces.iter_mut().skip(from) {
            if let Piece::Glyph(glyph) = piece {
                glyph.direction = glyph.direction.with_class(class);
            }
        }
    }
}

/// The length of a glyph's character in UTF-16 code units, in which Word counts the pieces of
/// a paragraph's text.
fn utf16_length(piece: &Piece) -> u32 {
    match piece {
        Piece::Glyph(glyph) => u32::try_from(glyph.ch.len_utf16()).unwrap_or(1),
        Piece::BorderPad(_)
        | Piece::Shift(_)
        | Piece::Advance(_)
        | Piece::Bar { .. }
        | Piece::Vinculum { .. }
        | Piece::Diagonal { .. } => 0,
        _ => 1,
    }
}

/// How a stack of two parts aligns the narrower part within the wider part's width.
#[derive(Clone, Copy)]
enum StackAlign {
    Left,
    Center,
    Right,
}

/// A stack whose end is still to come: the index of its bar, if it has one, with the gap
/// minimum that its parts keep from it, of the shift before its first part, and of the shift
/// before its second part, how it aligns the narrower part, and how far its first part
/// starts left of its second, in half-EMUs.
pub(super) struct OpenStack {
    bar: Option<(usize, GapMinimum)>,
    first: usize,
    second: Option<usize>,
    align: StackAlign,
    lead: Length,
}

/// Places the mark of a stack of two parts in `pieces`, such as a stacked fraction or the
/// scripts of a sub-superscript. At its start the stack puts down its bar, if it has one,
/// with the stack's `face`, and a shift; at the end of its first part a shift; and at its end
/// a shift, after which the shifts put the second part under the first, the narrower part
/// centered on the wider one or starting where it starts. The stack then takes the room of its
/// wider part. In a stack with a bar, each part is as wide as its pieces and their
/// `correction`, the italic correction of the glyph that ends them, by which widths the parts
/// are centered and the bar and the stack run to the end of the wider part. The stack of the limits
/// beside a display's n-ary operator starts its first part `lead` left of its second, and ends
/// where the part that ends later ends.
///
/// The italic correction of the glyph that ends a span of pieces.
type SpanCorrection<'a> = dyn Fn(&[Piece]) -> Length + 'a;

/// At its end, a stack with a bar gives its bar and the ranges of its two parts.
pub(super) fn stack(
    open: &mut Vec<OpenStack>,
    pieces: &mut Vec<Piece>,
    mark: StackMark,
    (face, lead, correction): (Option<FaceIndex>, Length, &SpanCorrection<'_>),
) -> Option<Stacked> {
    match mark {
        StackMark::Start { bar, centered } => {
            let bar = bar.zip(face).map(|(minimum, face)| {
                pieces.push(Piece::Bar {
                    face,
                    width: Length::ZERO,
                });
                (pieces.len() - 1, minimum)
            });
            open.push(OpenStack {
                bar,
                first: pieces.len(),
                second: None,
                align: if centered {
                    StackAlign::Center
                } else {
                    StackAlign::Left
                },
                lead: Length::ZERO,
            });
            pieces.push(Piece::Shift(Length::ZERO));
            None
        }
        StackMark::StartBeside(_) => {
            open.push(OpenStack {
                bar: None,
                first: pieces.len(),
                second: None,
                align: StackAlign::Left,
                lead,
            });
            pieces.push(Piece::Shift(Length::ZERO));
            None
        }
        StackMark::StartRight => {
            open.push(OpenStack {
                bar: None,
                first: pieces.len(),
                second: None,
                align: StackAlign::Right,
                lead: Length::ZERO,
            });
            pieces.push(Piece::Shift(Length::ZERO));
            None
        }
        StackMark::Middle => {
            if let Some(stack) = open.last_mut() {
                stack.second = Some(pieces.len());
            }
            pieces.push(Piece::Shift(Length::ZERO));
            None
        }
        StackMark::End => {
            let stack = open.pop()?;
            let end = pieces.len();
            let middle = stack.second.unwrap_or(end);
            let parts = end;
            // Each part's advance and the correction past it.
            let width = |range: std::ops::Range<usize>| -> (Length, Length) {
                let span = pieces.get(range).unwrap_or(&[]);
                let past = stack.bar.map_or(Length::ZERO, |_| correction(span));
                (span.iter().map(advance).sum(), past)
            };
            let (first, first_past) = width(stack.first + 1..middle);
            let (second, second_past) = width((middle + 1).min(end)..end);
            let wide = (first + first_past).max(second + second_past);
            let before = |part: Length| match stack.align {
                StackAlign::Left => Length::ZERO,
                StackAlign::Center => (wide - part).div_toward_zero(2),
                StackAlign::Right => wide - part,
            };
            let (before_first, before_second) = (
                before(first + first_past) - stack.lead,
                before(second + second_past),
            );
            // The wider part ends at `wide` unless the first part starts to the left.
            let end = (before_first + first + first_past).max(before_second + second + second_past);
            let shift = |at: usize, by: Length, pieces: &mut Vec<Piece>| {
                if let Some(piece) = pieces.get_mut(at) {
                    *piece = Piece::Shift(by);
                }
            };
            shift(stack.first, before_first, pieces);
            if let Some(middle) = stack.second {
                shift(middle, before_second - before_first - first, pieces);
            }
            pieces.push(Piece::Shift(end - before_second - second));
            if let Some(Piece::Bar { width, .. }) = stack.bar.and_then(|(at, _)| pieces.get_mut(at))
            {
                *width = end;
            }
            stack.bar.map(|(bar, minimum)| Stacked {
                bar,
                minimum,
                numerator: stack.first + 1..middle,
                denominator: (middle + 1).min(parts)..parts,
            })
        }
    }
}

/// Returns the `(first, end)` glyph spans of all auto-numbered footnote and endnote references
/// and own marks in `pieces`.
fn note_mark_ranges(pieces: &[Piece]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for (end, piece) in pieces.iter().enumerate() {
        let count = match *piece {
            Piece::Note(_, count)
            | Piece::Endnote(count)
            | Piece::NoteMarkEnd(count)
            | Piece::EndnoteMarkEnd(count)
                if count > 0 =>
            {
                usize::from(count)
            }
            _ => continue,
        };
        if let Some(first) = end.checked_sub(count)
            && matches!(pieces.get(first), Some(Piece::Glyph(_)))
        {
            ranges.push((first, end));
        }
    }
    ranges
}

/// Marks the glyphs of the automatic note marks and of the `equations` in `pieces` as those that a
/// distributed line keeps together ([`crate::text::DistributedSides::Whole`]).
fn keep_marks_and_equations_whole(pieces: &mut [Piece], equations: &[(usize, usize)]) {
    let mut ranges = note_mark_ranges(pieces);
    ranges.extend_from_slice(equations);
    for (first, end) in ranges {
        for piece in pieces.get_mut(first..end).into_iter().flatten() {
            if let Piece::Glyph(glyph) = piece {
                glyph.distributed_sides = crate::text::DistributedSides::Whole;
            }
        }
    }
}

/// Marks the glyphs of one auto-numbered note-mark span `(first, end)` as
/// [`crate::text::GapIsland::NoteMark`] and pushes its immediately preceding and following
/// non-transparent piece indices onto `adjacent`.
fn mark_note_mark_range(
    pieces: &mut [Piece],
    (first, end): (usize, usize),
    adjacent: &mut Vec<usize>,
) {
    for piece in pieces.get_mut(first..end).into_iter().flatten() {
        if let Piece::Glyph(glyph) = piece {
            glyph.gap_island = crate::text::GapIsland::NoteMark;
        }
    }
    let non_transparent = |at: &usize| pieces.get(*at).is_some_and(|p| !is_space_transparent(p));
    adjacent.extend((0..first).rev().find(non_transparent));
    adjacent.extend((end + 1..pieces.len()).find(non_transparent));
}

/// Whether `piece` is a zero-width metadata marker that neither starts a line/tab nor separates
/// adjacent characters when checking balanced spaces or East Asian gap-spread islands.
pub(in crate::layout) const fn is_space_transparent(piece: &Piece) -> bool {
    matches!(
        piece,
        Piece::Note(_, _)
            | Piece::Endnote(_)
            | Piece::NoteMarkEnd(_)
            | Piece::EndnoteMarkEnd(_)
            | Piece::DropDownEnd(_)
            | Piece::Comment(_)
            | Piece::Anchor(_)
            | Piece::DisplayLine(_)
            | Piece::Strut(_)
    )
}

/// Whether `content` ends the current `w:br`-delimited line segment.
const fn is_line_segment_break(content: &Content) -> bool {
    matches!(
        content,
        Content::LineBreak | Content::ClearingBreak | Content::PageBreak | Content::ColumnBreak
    )
}

/// Whether `piece` starts a new line or tab segment for single-space balancing.
const fn is_space_leader_break(piece: &Piece) -> bool {
    matches!(
        piece,
        Piece::Tab(_)
            | Piece::LabelTab(_)
            | Piece::PositionTab(..)
            | Piece::LineBreak(_)
            | Piece::PageBreak
            | Piece::ColumnBreak
            | Piece::Clear
    )
}

/// A space position returned by [`balanced_spaces_with_fields`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BalancedSpace {
    pub(super) index: usize,
    /// Whether this is an isolated single plain space strictly between two East Asian characters.
    pub(super) between_east_asian: bool,
}

#[cfg(test)]
pub(super) fn balanced_spaces(pieces: &[Piece]) -> Vec<BalancedSpace> {
    balanced_spaces_with_fields(pieces, &[], &[])
}

/// Returns the non-part glyph at `at` in `pieces`, if any.
fn non_part_glyph(pieces: &[Piece], at: usize) -> Option<&crate::text::Glyph> {
    match pieces.get(at) {
        Some(Piece::Glyph(glyph)) if !glyph.part => Some(glyph),
        _ => None,
    }
}

/// Whether `glyph` acts as an East Asian neighbor for space balancing: any character in
/// [`CharacterClass::EastAsianFont`], or any non-PUA glyph routed to the East Asian font side.
fn is_east_asian_balance_neighbor(glyph: &crate::text::Glyph) -> bool {
    CharacterClass::EastAsianFont.contains(glyph.ch)
        || (glyph.side == crate::text::FontSide::EastAsian
            && !('\u{E000}'..='\u{F8FF}').contains(&glyph.ch))
}

/// The balanced spaces of `pieces` under `w:balanceSingleByteDoubleByteWidth`:
/// - Any run of two or more plain spaces (or plain spaces mixed with no-break spaces) in LTR runs.
/// - A single plain space in an LTR run at the start of the paragraph, immediately after a
///   line/page/column break or tab, adjacent to an East Asian character, adjacent to an inline
///   equation range in `equations` (`m:oMath`), or adjacent to any piece index inside
///   `page_fields` (dynamic `Content::PageNumber` / `Content::PageCount` fields in headers or
///   footers).
/// - A run of two or more no-break spaces, or a single no-break space at paragraph end, before a
///   line/page/column break, or before an East Asian character or inline equation, in an LTR run
///   immediately preceded by a non-East-Asian, non-equation character.
/// - A contiguous prefix of no-break spaces (`U+00A0`) at the start of a run (`starts_run == true`,
///   e.g. after a `w:rsidR`/`w:rsidRPr` or `w:rPr` boundary) is not balanced, even inside a
///   qualifying space run; once a non-no-break-space glyph (such as a plain space) appears in that
///   run, subsequent no-break spaces in the same run balance normally.
/// - Spaces in right-to-left (`w:rtl`) runs are not balanced.
pub(super) fn balanced_spaces_with_fields(
    pieces: &[Piece],
    page_fields: &[std::ops::Range<usize>],
    equations: &[(usize, usize)],
) -> Vec<BalancedSpace> {
    let is_plain = |g: &crate::text::Glyph| {
        g.ch == ' '
            && g.space == SpaceKind::Free
            && g.direction == crate::text::RunDirection::LeftToRight
    };
    let is_space_like = |g: &crate::text::Glyph| {
        is_plain(g) || (g.ch == '\u{00A0}' && g.direction == crate::text::RunDirection::LeftToRight)
    };
    let in_page_field =
        |at: Option<usize>| at.is_some_and(|i| page_fields.iter().any(|range| range.contains(&i)));
    let in_equation =
        |at: Option<usize>| at.is_some_and(|i| equations.iter().any(|&(s, e)| (s..e).contains(&i)));

    let mut found = Vec::new();
    let mut start = 0;
    while start < pieces.len() {
        if !non_part_glyph(pieces, start).is_some_and(is_space_like) {
            start += 1;
            continue;
        }
        let end = (start..pieces.len())
            .find(|&at| !non_part_glyph(pieces, at).is_some_and(is_space_like))
            .unwrap_or(pieces.len());
        let prev_idx = (0..start)
            .rev()
            .find(|&at| pieces.get(at).is_some_and(|p| !is_space_transparent(p)));
        let next_idx = (end..pieces.len())
            .find(|&at| pieces.get(at).is_some_and(|p| !is_space_transparent(p)));
        let prev_piece = prev_idx.and_then(|at| pieces.get(at));
        let next_piece = next_idx.and_then(|at| pieces.get(at));
        let prev_glyph = match prev_piece {
            Some(Piece::Glyph(g)) => Some(g),
            _ => None,
        };
        let next_glyph = match next_piece {
            Some(Piece::Glyph(g)) => Some(g),
            _ => None,
        };
        let after_start_or_break = prev_piece.is_none_or(is_space_leader_break);
        let before_end_or_break = next_piece.is_none_or(|piece| {
            matches!(
                piece,
                Piece::LineBreak(_) | Piece::PageBreak | Piece::ColumnBreak | Piece::Clear
            )
        });
        let has_plain = (start..end).any(|at| non_part_glyph(pieces, at).is_some_and(is_plain));
        let prev_ea = prev_glyph.is_some_and(is_east_asian_balance_neighbor);
        let next_ea = next_glyph.is_some_and(is_east_asian_balance_neighbor);
        let prev_equation = in_equation(prev_idx);
        let next_equation = in_equation(next_idx);
        let balanced = if has_plain {
            end - start >= 2
                || after_start_or_break
                || prev_ea
                || next_ea
                || prev_equation
                || next_equation
                || in_page_field(prev_idx)
                || in_page_field(next_idx)
        } else {
            (end - start >= 2 || before_end_or_break || next_ea || next_equation)
                && !prev_equation
                && prev_glyph.is_some_and(|g| !is_east_asian_balance_neighbor(g))
        };
        if balanced {
            let between_east_asian = end - start == 1 && has_plain && prev_ea && next_ea;
            push_balanced_span(pieces, start..end, between_east_asian, &mut found);
        }
        start = end;
    }
    found
}

/// Appends the qualifying indices of a balanced space span `range` to `found`, skipping any
/// contiguous prefix of no-break spaces (`U+00A0`) at the start of a run (`starts_run == true`).
fn push_balanced_span(
    pieces: &[Piece],
    range: std::ops::Range<usize>,
    between_east_asian: bool,
    found: &mut Vec<BalancedSpace>,
) {
    let mut run_leading_nbsp = false;
    for index in range {
        let Some(Piece::Glyph(glyph)) = pieces.get(index) else {
            continue;
        };
        if glyph.ch == '\u{00A0}' {
            run_leading_nbsp |= glyph.starts_run;
            if glyph.no_break_space_width == crate::text::NoBreakSpaceWidth::OwnGlyph
                || run_leading_nbsp
            {
                continue;
            }
        } else {
            run_leading_nbsp = false;
        }
        found.push(BalancedSpace {
            index,
            between_east_asian,
        });
    }
}

/// The indexes of the spaces (U+0020) of a paragraph's `pieces` that stand next to an East
/// Asian character, or among spaces next to one. A piece other than a glyph, such as a tab,
/// keeps spaces apart from the text beyond it.
pub(super) fn spaces_beside_east_asian(pieces: &[Piece]) -> Vec<usize> {
    let east = |at: Option<usize>| {
        at.and_then(|i| non_part_glyph(pieces, i))
            .is_some_and(is_east_asian_balance_neighbor)
    };
    let mut found = Vec::new();
    let mut start = 0;
    while start < pieces.len() {
        if non_part_glyph(pieces, start).map(|g| g.ch) != Some(' ') {
            start += 1;
            continue;
        }
        let end = (start..pieces.len())
            .find(|&at| non_part_glyph(pieces, at).map(|g| g.ch) != Some(' '))
            .unwrap_or(pieces.len());
        if east(start.checked_sub(1)) || east(Some(end)) {
            found.extend(start..end);
        }
        start = end;
    }
    found
}

/// Marks trailing Unicode spaces (`U+2002`, `U+2003`, `U+2005`, `U+3000`) as fixed under
/// non-Korean East Asian `w:wordWrap w:val="0"`, so they keep their width on hard-ended lines
/// and wrap character-by-character instead of hanging past the right margin.
fn fix_unicode_spaces(pieces: &mut [Piece]) {
    for piece in pieces {
        if let Piece::Glyph(glyph) = piece
            && matches!(glyph.ch, '\u{2002}' | '\u{2003}' | '\u{2005}' | '\u{3000}')
            && glyph.space == SpaceKind::Free
        {
            glyph.space = SpaceKind::Fixed;
        }
    }
}

/// Marks the glyphs of the runs of `paragraph` that are labels ([`Run::label`]) as glyphs of a
/// label, as a list label's are, among the paragraph's `pieces`.
fn mark_label_runs(paragraph: &Paragraph, pieces: &mut [Piece]) {
    if !paragraph.runs.iter().any(|run| run.label) {
        return;
    }
    let is_label = |run: Option<u32>| {
        run.and_then(|run| usize::try_from(run).ok())
            .and_then(|run| paragraph.runs.get(run))
            .is_some_and(|run| run.label)
    };
    for piece in pieces {
        if let Piece::Glyph(glyph) = piece
            && is_label(glyph.place.run)
        {
            glyph.label = true;
        }
    }
}

/// Marks any plain space (`U+0020`) immediately followed by a combining diacritical mark
/// ([`f_office_fonts::is_combining_mark`]) as [`SpaceKind::Fixed`]: the mark attaches to the
/// space as a spacing cluster, so the space neither stretches nor shrinks on justified lines,
/// keeps its width at line end, and stays attached across line wraps.
fn fix_combining_mark_spaces(pieces: &mut [Piece]) {
    for index in 1..pieces.len() {
        let followed_by_mark = matches!(
            pieces.get(index),
            Some(Piece::Glyph(next)) if f_office_fonts::is_combining_mark(next.ch)
        );
        if followed_by_mark
            && let Some(Piece::Glyph(glyph)) = pieces.get_mut(index - 1)
            && glyph.ch == ' '
            && matches!(
                glyph.space,
                SpaceKind::Free | SpaceKind::BalancedStretch | SpaceKind::BalancedShrink
            )
        {
            glyph.space = SpaceKind::Fixed;
        }
    }
}

/// Whether `content` is a math structure boundary handled by [`OpenStructures`].
const fn is_math_structure(content: &Content) -> bool {
    matches!(
        content,
        Content::Radical(_)
            | Content::Accent(_)
            | Content::MathBar(_)
            | Content::MathSlash(_)
            | Content::MathLimit(_)
            | Content::MathNary(_)
            | Content::GroupChr(_)
            | Content::MathBox(_)
            | Content::Matrix(_)
            | Content::Scripts(_)
    )
}

/// Tracks the piece ranges and immediately adjacent slots of each inline equation (`m:oMath`) in
/// a paragraph so touching equations act as East Asian gap-spread islands
/// ([`crate::text::GapIsland::Equation`]) and adjacent ordinary spaces become
/// [`SpaceKind::BalancedShrink`] when the document has an East Asian default font.
#[derive(Default)]
struct EquationEdges {
    inside: bool,
    start: usize,
    ranges: Vec<(usize, usize)>,
    slots: Vec<usize>,
}

impl EquationEdges {
    /// Closes any still-open inline equation range at the end of a paragraph.
    fn close(&mut self, len: usize) {
        if self.inside && self.start < len {
            self.ranges.push((self.start, len));
            self.inside = false;
        }
    }

    /// Closes any still-open inline equation range at the end of a paragraph and marks equation
    /// glyphs as [`crate::text::GapIsland::Equation`] and adjacent ordinary spaces as
    /// [`SpaceKind::BalancedShrink`] so justified lines expand them in Phase 3 rather than Phase 1.
    fn apply(&mut self, pieces: &mut [Piece]) {
        self.close(pieces.len());
        for &(start, end) in &self.ranges {
            for piece in pieces.get_mut(start..end).into_iter().flatten() {
                if let Piece::Glyph(glyph) = piece {
                    glyph.gap_island = crate::text::GapIsland::Equation;
                }
            }
        }
        for &at in &self.slots {
            if let Some(Piece::Glyph(glyph)) = pieces.get_mut(at)
                && glyph.ch == ' '
                && !glyph.label
                && matches!(glyph.space, SpaceKind::Free | SpaceKind::BalancedStretch)
            {
                glyph.space = SpaceKind::BalancedShrink;
            }
        }
    }
}

/// Gives each glyph of a paragraph's `pieces` its place in the paragraph's text.
pub(super) fn place_in_paragraph(pieces: &mut [Piece]) {
    let mut in_paragraph = 0;
    for piece in pieces {
        let length = utf16_length(piece);
        if let Piece::Glyph(glyph) = piece {
            glyph.place.in_paragraph = in_paragraph;
        }
        in_paragraph += length;
    }
}

/// The features that the runs of a paragraph that draw text show and F-Office does not draw,
/// each once with the part that sets the property that shows it (**Unsupported run property**),
/// in the order in which the paragraph first shows them. The list label counts as a run of
/// its paragraph, and the paragraph mark, which draws no text, as none.
#[derive(Debug, Default)]
pub(super) struct RunFeatures(Vec<(Feature, Rc<f_office_warnings::Name>)>);

impl RunFeatures {
    /// Adds the features that the unsupported properties of `props` show, when the run draws text:
    /// `draws_text` says that it holds text, and `props` do not hide it.
    fn add(&mut self, props: &RunProps, draws_text: impl FnOnce() -> bool) {
        let mut shown = props.unsupported.shown().peekable();
        if shown.peek().is_none() || props.hidden.unwrap_or(false) || !draws_text() {
            return;
        }
        for (feature, part) in shown {
            self.push(feature, part);
        }
    }

    /// Adds `feature` where the part `part` gives it, unless the paragraph shows it there
    /// already.
    fn push(&mut self, feature: Feature, part: &Rc<f_office_warnings::Name>) {
        let seen = self
            .0
            .iter()
            .any(|(seen, seen_part)| *seen == feature && seen_part == part);
        if !seen {
            self.0.push((feature, part.clone()));
        }
    }
}

impl IntoIterator for RunFeatures {
    type Item = (Feature, Rc<f_office_warnings::Name>);
    type IntoIter = std::vec::IntoIter<(Feature, Rc<f_office_warnings::Name>)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// Whether a run's content draws text: characters in the run's face, such as text, the result
/// of a field, the reference mark of a note or a check box. Tabs, breaks, the codes and marks
/// of fields, bookmarks, the marks of comments and equations, note separators, objects and
/// drawings draw none.
fn draws_text(content: &Content) -> bool {
    match content {
        Content::Text(text) => !text.is_empty(),
        Content::CheckBox(_)
        | Content::PageNumber
        | Content::PageCount
        | Content::Date(_)
        | Content::DocProperty(_)
        | Content::FileName(_)
        | Content::StyleRef(_)
        | Content::PageRef(_)
        | Content::NumberRef(_)
        | Content::If(_)
        | Content::FootnoteReference(..)
        | Content::FootnoteMark
        | Content::EndnoteReference(..)
        | Content::EndnoteMark => true,
        Content::Tab
        | Content::PositionTab { .. }
        | Content::LineBreak
        | Content::ClearingBreak
        | Content::PageBreak
        | Content::ColumnBreak
        | Content::FieldBegin
        | Content::FieldLock
        | Content::DropDown(_)
        | Content::DropDownMark(_)
        | Content::FieldCode(_)
        | Content::FieldSeparate
        | Content::FieldEnd
        | Content::FieldMark
        | Content::HyperlinkEdge
        | Content::ControlEdge
        | Content::RemovedEdge
        | Content::Bookmark(_)
        | Content::CommentAnchor(_)
        | Content::CommentMark
        | Content::Separator
        | Content::ContinuationSeparator
        | Content::Stack(_)
        | Content::Grown(_)
        | Content::Radical(_)
        | Content::Accent(_)
        | Content::Matrix(_)
        | Content::MathBar(_)
        | Content::MathSlash(_)
        | Content::MathLimit(_)
        | Content::MathNary(_)
        | Content::GroupChr(_)
        | Content::MathBox(_)
        | Content::Scripts(_)
        | Content::Advance(_)
        | Content::Ruby(_)
        | Content::Floating(_)
        | Content::Object { .. }
        | Content::Drawing(_) => false,
    }
}

/// Gives an automatic or missing text color the color of the story's text, `story`, such as
/// the font color of a shape's style around a text box, when it has one. Else turns it white
/// where the shading behind the text is dark: the run's own shading, white too, since the
/// run's fill covers what lies under it, or else the paragraph's or the cell's, `behind`. A
/// highlight does not count. The shading is dark when its luma, with the weights of ITU-R
/// BT.601, is below [`AUTO_TEXT_DARK_LUMA`]. Story font color takes precedence over dark shading.
fn automatic_color(props: &mut RunProps, (behind, story): (Option<[u8; 3]>, Option<[u8; 3]>)) {
    if !matches!(props.color, None | Some(Color::Auto)) {
        return;
    }
    if let Some(rgb) = story {
        props.color = Some(Color::Rgb(rgb));
        return;
    }
    let shading = match props.shading {
        Some(Color::Rgb(rgb)) => Some(rgb),
        _ => behind,
    };
    if shading.is_some_and(|rgb| luma(rgb) < AUTO_TEXT_DARK_LUMA) {
        props.color = Some(Color::Rgb(WHITE));
    }
}

/// The luma of a color in thousandths of a step, with the weights of ITU-R BT.601.
fn luma(rgb: [u8; 3]) -> i64 {
    rgb.iter()
        .zip(LUMA_WEIGHTS)
        .map(|(channel, weight)| i64::from(*channel) * weight)
        .sum()
}

/// Role of a [`Content`] item when locating CP 0 for `w:firstLineChars` and `w:hangingChars`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IndentRunRole {
    /// Does not occupy CP 0 in Word's character stream (bookmarks, comment anchors, empty text,
    /// field-lock flags, drop-down markers, removed-text markers).
    Skip,
    /// Regular character-stream content (`fSpec == 0`): sets CP 0 and includes `w:spacing`.
    Text,
    /// Special character-stream object (`fSpec == 1`: field/hyperlink/SDT boundaries, inline or
    /// floating drawings/objects, note references/marks, equations): sets CP 0 (`sz`, `w:w`,
    /// `w:b`, font) while omitting `w:spacing`.
    Special,
}

/// Classifies `content` for CP 0 resolution of `w:firstLineChars` and `w:hangingChars`.
fn content_indent_role(content: &Content) -> IndentRunRole {
    match content {
        Content::Text(text) if text.is_empty() => IndentRunRole::Skip,
        Content::Bookmark(_)
        | Content::RemovedEdge
        | Content::CommentAnchor(_)
        | Content::FieldLock
        | Content::DropDown(_)
        | Content::DropDownMark(_)
        | Content::Ruby(_) => IndentRunRole::Skip,

        Content::Text(_)
        | Content::Tab
        | Content::LineBreak
        | Content::ClearingBreak
        | Content::PageBreak
        | Content::ColumnBreak => IndentRunRole::Text,

        Content::PositionTab { .. }
        | Content::FieldBegin
        | Content::CheckBox(_)
        | Content::FieldCode(_)
        | Content::FieldSeparate
        | Content::FieldEnd
        | Content::PageNumber
        | Content::PageCount
        | Content::Date(_)
        | Content::DocProperty(_)
        | Content::FileName(_)
        | Content::StyleRef(_)
        | Content::PageRef(_)
        | Content::NumberRef(_)
        | Content::FieldMark
        | Content::HyperlinkEdge
        | Content::ControlEdge
        | Content::If(_)
        | Content::Advance(_)
        | Content::FootnoteReference(_, _)
        | Content::FootnoteMark
        | Content::EndnoteReference(_, _)
        | Content::EndnoteMark
        | Content::CommentMark
        | Content::Separator
        | Content::ContinuationSeparator
        | Content::Stack(_)
        | Content::Grown(_)
        | Content::Radical(_)
        | Content::Accent(_)
        | Content::Matrix(_)
        | Content::MathBar(_)
        | Content::MathSlash(_)
        | Content::MathLimit(_)
        | Content::MathNary(_)
        | Content::GroupChr(_)
        | Content::MathBox(_)
        | Content::Scripts(_)
        | Content::Floating(_)
        | Content::Object { .. }
        | Content::Drawing(_) => IndentRunRole::Special,
    }
}

/// The file name `name` without its extension: the part before its last period, or the whole
/// name where no period follows its first character.
fn without_extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(at) if at > 0 => name.get(..at).unwrap_or(name),
        _ => name,
    }
}

impl Layout<'_> {
    /// Resolves the cascade. A list level's paragraph properties come after the paragraph style
    /// and before the direct properties. A paragraph with the inputs of the last paragraph
    /// whose cascade another may share ([`Self::resolve_cascade`]) shares that paragraph's
    /// properties ([`super::ResolvedReuse`]).
    pub(super) fn resolve(&mut self, paragraph: &Paragraph) -> Resolved {
        let line_pitch = self.section.spacing_line_pitch;
        if let Some(reuse) = self
            .resolved_reuse
            .as_ref()
            .filter(|reuse| reuse.fits(&paragraph.props, self.column.cell.as_ref(), line_pitch))
        {
            return Resolved {
                props: Rc::clone(&reuse.props),
                run: Rc::clone(&reuse.run),
                label: None,
                label_shift: Length::ZERO,
                run_on: super::paragraph::RunOn::Alone,
            };
        }
        let (resolved, reusable) = self.resolve_cascade(paragraph);
        if reusable {
            self.resolved_reuse = Some(super::ResolvedReuse {
                direct: Rc::clone(&paragraph.props),
                cell: self.column.cell.clone(),
                line_pitch,
                props: Rc::clone(&resolved.props),
                run: Rc::clone(&resolved.run),
            });
        }
        resolved
    }

    /// Resolves the cascade of `paragraph`, and whether another paragraph with its inputs may
    /// share the result: it has no list label, no tracked change of its properties and no
    /// character indents, which its first run sizes, and gave no warning.
    fn resolve_cascade(&mut self, paragraph: &Paragraph) -> (Resolved, bool) {
        let crate::cascade::Cascaded {
            mut props,
            run,
            list: numbered,
        } = crate::cascade::paragraph(
            (self.styles, self.settings, &self.numbering),
            &paragraph.props,
            self.column.cell.as_deref(),
        );
        let label = self.tracked_label(paragraph, numbered);
        decisions::take_border_sides(&self.context.quirks, &mut props);
        self.device.read_paragraph_borders(&mut props);
        decisions::order_far_border_sides(&self.context.quirks, self.column.within, &mut props);
        let dropped_between = decisions::drop_between_border(&self.context.quirks, &mut props);
        if dropped_between {
            let part = self.context.main;
            self.warn_of_feature(crate::Feature::BetweenBorder, part);
        }
        let in_cell = self.column.cell.is_some();
        decisions::cell_frame(&self.context.quirks, in_cell, &mut props);
        if let reading @ HtmlAutoSpacing::Fixed =
            decisions::html_auto_spacing(self.settings, &self.context.quirks)
        {
            props.html_auto_spacing = Some(reading);
        }
        let line_unit = self
            .section
            .spacing_line_pitch
            .unwrap_or(params::SPACING_LINE_UNIT);
        props.resolve_line_spacing(line_unit);
        let char_indents = !props.char_indents.is_empty();
        self.resolve_char_indents(paragraph, &run, &mut props);
        self.apply_div_indents(&mut props);
        let label_shift = label
            .as_ref()
            .map_or(Length::ZERO, |label| self.label_shift(label, &run, &props));
        let resolved = Resolved {
            props: Rc::new(props),
            run: Rc::new(run),
            label: label.map(Box::new),
            label_shift,
            run_on: super::paragraph::RunOn::Alone,
        };
        let reusable = numbered.is_none()
            && paragraph.props.original.is_none()
            && !char_indents
            && !dropped_between;
        (resolved, reusable)
    }

    /// Resolves `<w:ind>` character-unit indents (`leftChars`/`startChars`,
    /// `rightChars`/`endChars`, `firstLineChars`, `hangingChars`) against the `Normal` style's
    /// character unit (for left/right) and the first visible content run's character unit (for
    /// first-line/hanging), each including the section's `w:docGrid` `w:charSpace` on
    /// `linesAndChars` and `snapToChars` grids.
    fn resolve_char_indents(
        &self,
        paragraph: &Paragraph,
        base_run: &RunProps,
        props: &mut ParaProps,
    ) {
        if props.char_indents.is_empty() {
            return;
        }
        let char_space = self.section.indent_char_space.unwrap_or(Length::ZERO);
        let double_spacing =
            self.settings.full_width_spacing == crate::styles::FullWidthSpacing::Twice;
        let normal_run = self.styles.default_paragraph_run();
        let normal_unit = self.char_indent_unit_of(&normal_run, char_space, true, double_spacing);
        let (first_run, first_includes_spacing) =
            self.first_indent_run_props(paragraph, base_run, props);
        let first_run_unit = self.char_indent_unit_of(
            &first_run,
            char_space,
            first_includes_spacing,
            double_spacing,
        );
        props.resolve_char_indents(normal_unit, first_run_unit);
    }

    /// Computes one character-indent unit for `run_props`, scaling by `w:w` on the resolved East
    /// Asian ideograph face and adding synthetic bold's unscaled one-font-unit extra.
    fn char_indent_unit_of(
        &self,
        run_props: &RunProps,
        char_space: Length,
        include_spacing: bool,
        double_spacing: bool,
    ) -> Length {
        let font_size = run_props.char_indent_font_size();
        let face_width = self.shaper.char_indent_face_width(run_props, font_size);
        run_props.char_indent_unit(face_width, char_space, include_spacing, double_spacing)
    }

    /// The resolved run properties of the paragraph's first character-stream run (CP 0) and
    /// whether that item includes `w:spacing` (`false` for special `fSpec` objects such as
    /// field/hyperlink/SDT boundaries, drawings, and footnote/endnote marks), falling back to the
    /// paragraph mark's properties when the paragraph has no CP 0 run.
    fn first_indent_run_props(
        &self,
        paragraph: &Paragraph,
        base_run: &RunProps,
        props: &ParaProps,
    ) -> (RunProps, bool) {
        if let Some(captured) = paragraph.props.first_cp_indent.as_deref() {
            let mut resolved = base_run.clone();
            if let Some(style) = captured.style.as_deref() {
                self.styles.apply_character(&mut resolved, style);
            }
            resolved.apply(&captured.props);
            return (resolved, captured.include_spacing);
        }
        for run in &paragraph.runs {
            for content in &run.content {
                match content_indent_role(content) {
                    IndentRunRole::Skip => {}
                    IndentRunRole::Text => return (self.run_props(run, base_run), true),
                    IndentRunRole::Special => return (self.run_props(run, base_run), false),
                }
            }
        }
        (self.mark_props(base_run, props), true)
    }

    /// Adds cumulative horizontal HTML `w:div` margins (`w:marLeft`, `w:marRight`) from
    /// `word/webSettings.xml` to a paragraph's left and right indents.
    fn apply_div_indents(&self, props: &mut ParaProps) {
        let Some(div) = &props.div else {
            return;
        };
        let (left, right) = self.context.html_divs.indents(div.value);
        if left != Length::ZERO {
            props.indent_left = Some(props.indent_left.unwrap_or(Length::ZERO) + left);
        }
        if right != Length::ZERO {
            props.indent_right = Some(props.indent_right.unwrap_or(Length::ZERO) + right);
        }
    }

    /// Counts a paragraph in its list of the new text, `list`, and in its list of the original
    /// text, and returns its label. A paragraph whose mark is deleted is not in the new text,
    /// and one whose mark is inserted is not in the original text. In the original text, the
    /// paragraph has its properties from before a tracked change of them, and the paragraph's
    /// indents stay those of the new text.
    fn tracked_label(
        &mut self,
        paragraph: &Paragraph,
        list: Option<(NonZeroU32, usize)>,
    ) -> Option<Label> {
        let (new, original) = crate::cascade::counted_lists(
            self.styles,
            paragraph,
            self.column.cell.as_deref(),
            list,
        );
        self.numbering.next_label(new, original)
    }

    /// The run properties of a paragraph mark: the paragraph's, then the mark's character
    /// style (`w:rStyle` in `w:pPr/w:rPr`), then the mark's own.
    pub(super) fn mark_props(&self, run: &RunProps, props: &ParaProps) -> RunProps {
        mark_run_props(self.styles, run, props)
    }

    /// The stop of a positional tab: the left edge, the middle or the right edge of the text
    /// column, between the margins.
    fn position_stop(&self, kind: TabKind, leader: Option<char>) -> TabStop {
        let width = self.column.width;
        let position = match kind {
            TabKind::Center => width.div_toward_zero(2),
            TabKind::Right => width,
            _ => Length::ZERO,
        };
        TabStop {
            position,
            kind,
            leader,
        }
    }

    /// How far a label starts before the start of the first line: its width when it ends
    /// there (`w:lvlJc="right"`), half of it when it is centered there.
    fn label_shift(&mut self, label: &Label, run: &RunProps, props: &ParaProps) -> Length {
        if label.align == LabelAlign::Left {
            return Length::ZERO;
        }
        let mut label_props = self.mark_props(run, props);
        label_props.apply(&label.run);
        label_props.kern = None;
        let width = if label.picture {
            label
                .bullet_image
                .as_ref()
                .and_then(|image| self.picture_bullet_size(image, label.bullet_size, &label_props))
                .map_or(Length::ZERO, |(width, _)| width)
        } else {
            let mut glyphs = Vec::new();
            self.shaper.measure(&label_props, &label.text, &mut glyphs);
            glyphs.iter().map(|g| g.advance).sum()
        };
        if label.align == LabelAlign::Center {
            width.div_toward_zero(2)
        } else {
            width
        }
    }

    /// Size `(width, height)` of a picture bullet for `image` (with optional declared
    /// `shape_size` from `v:shape/@style` or `wp:extent`) at the label's run properties `props`:
    /// `base = max(2 pt, font_size - 2 pt)`, scaled by `shape_size / natural_height` (or
    /// `natural_size / natural_height` when `shape_size` is absent) and snapped to device dots.
    fn picture_bullet_size(
        &self,
        image: &Image,
        shape_size: Option<(Length, Length)>,
        props: &RunProps,
    ) -> Option<(Length, Length)> {
        let (nat_w, nat_h) = bullet_natural_size(image)?;
        let (box_w, box_h) = shape_size
            .filter(|(w, h)| *w > Length::ZERO && *h > Length::ZERO)
            .unwrap_or((nat_w, nat_h));
        let font_size = Length::from_half_points(props.drawn_half_points())?;
        let two_pt = Length::from_points(2)?;
        let base = (font_size - two_pt).max(two_pt);
        let denom = nat_h.max(box_h);
        let scale = |side: Length| {
            Some(Length::from_units(
                i64::try_from(div_round_i128(
                    i128::from(base.units()) * i128::from(side.units()),
                    i128::from(denom.units()),
                ))
                .ok()?,
            ))
        };
        let dot = Length::from_units(Length::UNITS_PER_DOT);
        let width = self.device.snap(scale(box_w)?).max(dot);
        let height = self.device.snap(scale(box_h)?).max(dot);
        Some((width, height))
    }

    /// The color that the story gives its automatic text: the font color of the shape around
    /// a text box, if any.
    fn story_text_color(&self) -> Option<[u8; 3]> {
        match self.story.as_ref()?.kind {
            super::StoryKind::TextBox { text_color, .. } => text_color,
            _ => None,
        }
    }

    /// Whether the story is the text of a SmartArt graphic's shape.
    pub(in crate::layout) fn smartart_text(&self) -> bool {
        self.story.as_ref().is_some_and(|story| {
            matches!(
                story.kind,
                super::StoryKind::TextBox {
                    box_text: crate::floating::BoxText::SmartArt,
                    ..
                }
            )
        })
    }

    /// The shading that the text of a paragraph stands on: the paragraph's own, or else the
    /// fill of the table cell that holds it, or else the page color. A white fill covers the
    /// page color as any other fill does.
    fn text_background(&self, props: &ParaProps) -> Option<[u8; 3]> {
        let fill = |color: Option<Color>| match color {
            Some(Color::Rgb(rgb)) => Some(rgb),
            _ => None,
        };
        fill(props.shading)
            .or_else(|| fill(self.column.cell.as_deref()?.shading))
            .or(self.settings.page_color)
    }

    /// Measures a paragraph and breaks it into lines, and returns them with the face of its
    /// paragraph mark and the features that its runs and its list label that draw text show.
    pub(super) fn prepare(
        &mut self,
        paragraph: &Paragraph,
        resolved: &Resolved,
    ) -> (Vec<Line>, Option<FaceIndex>, RunFeatures) {
        let (lines, mark_face, features, _) =
            self.prepare_with(paragraph, resolved, self.drops_leading_break_space());
        (lines, mark_face, features)
    }

    /// As [`Self::prepare`], also returning whether a leading page or column break in a table
    /// cell was ignored in a mode that drops leading space before, list label, and first-line
    /// indent (`drops_cell_lead`).
    pub(super) fn prepare_with(
        &mut self,
        paragraph: &Paragraph,
        resolved: &Resolved,
        drops_cell_lead: bool,
    ) -> (Vec<Line>, Option<FaceIndex>, RunFeatures, bool) {
        let (pieces, mark_face, features, dropped_lead) = self.paragraph_pieces(
            paragraph,
            resolved,
            drops_cell_lead,
            self.rule_room_of(&resolved.props),
        );
        let frame = self.frame_with(resolved, dropped_lead);
        let mut lines = break_lines(&pieces, &frame);
        self.reset_line_start_sticky_fallback(&mut lines);
        if self.column.cell.is_none() && self.story.is_none() {
            if resolved.props.flags().continuous_break_end {
                super::paragraph::drop_trailing_empty_break_line(&mut lines);
            }
            if resolved.props.internal.continuous_page_break_end()
                || self.suppress_trailing_page_break == Some(paragraph.id)
            {
                super::paragraph::clear_trailing_continuous_page_break(&mut lines);
            }
        }
        (lines, mark_face, features, dropped_lead)
    }

    /// Resets sticky East Asian glyph fallback at the start of each wrapped line (`lines[1..]`),
    /// since Word's font-linking fallback stickiness does not cross a line break.
    fn reset_line_start_sticky_fallback(&self, lines: &mut [Line]) {
        for line in lines.iter_mut().skip(1) {
            for placed in &mut line.placed {
                let Piece::Glyph(glyph) = &mut placed.piece else {
                    break;
                };
                let Some(fresh) = glyph.unsticky_ea_face.take() else {
                    break;
                };
                if let Some(updated) = self.shaper.glyph(fresh, glyph.ch) {
                    glyph.face = updated.face;
                    glyph.id = updated.id;
                }
            }
        }
    }

    /// The width that a paragraph needs at the least: its widest word with its line's start
    /// indent (`first_start` for the first word, `start` for later words) and right indent.
    /// In compatibility mode 15+ (`aligns_table_edge`), negative right indents are ignored; in
    /// earlier modes, negative right indents reduce the cell's right margin and list paragraphs
    /// add their hanging indent. Returns `None` for an empty paragraph. A horizontal rule has no
    /// room yet ([`RuleRoom::Open`]).
    pub(super) fn least_width(
        &mut self,
        paragraph: &Paragraph,
        resolved: &Resolved,
        margin_left: Length,
        margin_right: Length,
    ) -> Option<Length> {
        let (pieces, _, _, dropped_lead) = self.paragraph_pieces(
            paragraph,
            resolved,
            self.drops_leading_break_space(),
            RuleRoom::Open,
        );
        let mut frame = self.frame_with(resolved, dropped_lead);
        let pre_m15 = !self.settings.mode_rules.aligns_table_edge();
        // Before mode 15, Word measures a list paragraph's first body word at
        // `first_start + start` (bullet indent + hanging tab stop) and wrapped lines at
        // `first_start`.
        let pre_m15_list_tab =
            if pre_m15 && resolved.label.is_some() && frame.start > frame.first_start {
                let tab = frame.start;
                frame.start = frame.first_start;
                tab
            } else {
                Length::ZERO
            };
        if pre_m15
            && resolved.label.is_none()
            && resolved.props.alignment == Some(Alignment::Center)
            && frame.start > frame.first_start
        {
            frame.start = frame.first_start;
        }
        let raw_right = resolved.props.indent_right.unwrap_or(Length::ZERO);
        let right = if pre_m15 {
            raw_right.max(-(margin_left + margin_right))
        } else {
            raw_right.max(Length::ZERO)
        };
        let mut widest =
            crate::lines::widest_word_with_indents(&pieces, &frame, right, pre_m15_list_tab);
        for run in &paragraph.runs {
            for content in &run.content {
                if let Content::Floating(drawing) = content
                    && !drawing.behind
                    && drawing.wrap.is_some()
                    && drawing.width > Length::ZERO
                    && (drawing.written_in == crate::floating::DrawingMarkup::Vml
                        || (drawing.cell_layout == crate::floating::CellLayout::InCell
                            && matches!(
                                drawing.h.from,
                                crate::floating::Relative::Column
                                    | crate::floating::Relative::Paragraph
                                    | crate::floating::Relative::Line
                            )))
                {
                    let w = drawing.width + drawing.effect.left + drawing.effect.right;
                    widest = Some(widest.map_or(w, |cur| cur.max(w)));
                }
            }
        }
        widest
    }

    /// Horizontal width contribution of a paragraph in a turned (`btLr`/`tbRl`) cell: one single
    /// line height (maximum across the paragraph mark and its runs) scaled by its line spacing
    /// and Word's turned-cell line-height factor, plus its before/after paragraph spacing.
    /// Returns `None` for an empty paragraph, which Word sizes as a normal empty cell. A
    /// horizontal rule has no room yet ([`RuleRoom::Open`]).
    pub(super) fn turned_cell_width(
        &mut self,
        paragraph: &Paragraph,
        resolved: &Resolved,
    ) -> Option<Length> {
        let (pieces, _, _, _) = self.paragraph_pieces(
            paragraph,
            resolved,
            self.drops_leading_break_space(),
            RuleRoom::Open,
        );
        if pieces.is_empty() || crate::lines::is_empty_list_pieces(&pieces) {
            return None;
        }
        let dir = if resolved.props.bidi.unwrap_or(false) {
            ParagraphDirection::RightToLeft
        } else {
            ParagraphDirection::LeftToRight
        };
        let face_line_height = |this: &mut Self, props: &RunProps| -> Length {
            let face = this.mark_face_of(props, dir);
            face.and_then(|idx| this.shaper.faces().get(idx))
                .map(crate::text::Face::line_height)
                .filter(|h| *h > Length::ZERO)
                .or_else(|| props.size.and_then(Length::from_half_points))
                .unwrap_or(Length::ZERO)
        };
        let mark = self.mark_props(&resolved.run, &resolved.props);
        let mut single = face_line_height(self, &mark);
        for run in &paragraph.runs {
            let props = self.run_props(run, &resolved.run);
            single = single.max(face_line_height(self, &props));
        }
        let line_h = match resolved.props.line {
            Some(crate::props::LineSpacing::Auto(n)) if n > 0 => {
                let units = div_round_i128(
                    i128::from(single.units()) * i128::from(n),
                    i128::from(f_office_units::scale::LINE),
                );
                i64::try_from(units).map_or(single, Length::from_units)
            }
            Some(crate::props::LineSpacing::Exact(h)) => h,
            Some(crate::props::LineSpacing::AtLeast(h)) => single.max(h),
            _ => single,
        };
        let (scale_num, scale_den) = crate::params::TURNED_CELL_LINE_HEIGHT_SCALE;
        let scaled_h = i64::try_from(div_round_i128(
            i128::from(line_h.units()) * i128::from(scale_num),
            i128::from(scale_den),
        ))
        .map_or(line_h, Length::from_units);
        let before = resolved.props.space_before().max(Length::ZERO);
        let after = resolved.props.space_after().max(Length::ZERO);
        Some(scaled_h + before + after)
    }

    /// Unbroken line width of a paragraph inside a table cell for autofit sizing. Unlike
    /// [`Self::unbroken_width`] (for textboxes), an empty or space-only paragraph contributes zero
    /// rather than a pilcrow (`¶`) or space advance, negative left indents beyond `margin_left`
    /// reduce the line width, and negative right indents are ignored. A horizontal rule has no
    /// room yet ([`RuleRoom::Open`]).
    pub(super) fn cell_unbroken_width(
        &mut self,
        paragraph: &Paragraph,
        resolved: &Resolved,
        margin_left: Length,
    ) -> Length {
        let (pieces, _, _, dropped_lead) = self.paragraph_pieces(
            paragraph,
            resolved,
            self.drops_leading_break_space(),
            RuleRoom::Open,
        );
        if pieces.is_empty() || crate::lines::is_empty_list_pieces(&pieces) {
            return Length::ZERO;
        }
        let mut frame = self.frame_with(resolved, dropped_lead);
        let unbounded = Length::from_units(Length::FILE_LIMIT);
        frame.first_width += unbounded;
        frame.width += unbounded;
        frame.area_width += unbounded;
        let right = resolved
            .props
            .indent_right
            .unwrap_or(Length::ZERO)
            .max(Length::ZERO);
        break_lines(&pieces, &frame)
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let start = if index == 0 {
                    frame.first_start
                } else {
                    frame.start
                };
                let line_width = if line.written() > 0 {
                    line.fit_width()
                } else {
                    return Length::ZERO;
                };
                let start_adj = (start + margin_left).min(start.max(Length::ZERO));
                (line_width + start_adj + right).max(Length::ZERO)
            })
            .max()
            .unwrap_or(Length::ZERO)
    }

    /// The width of a paragraph's widest line where only its own breaks end its lines, as in a
    /// text body that does not wrap, with its indents. An empty line measures the pilcrow (`¶`)
    /// in the paragraph mark's font, and a line of spaces alone keeps its first space's advance.
    pub(super) fn unbroken_width(&mut self, paragraph: &Paragraph, resolved: &Resolved) -> Length {
        let (pieces, _, _, dropped_lead) = self.paragraph_pieces(
            paragraph,
            resolved,
            self.drops_leading_break_space(),
            self.rule_room_of(&resolved.props),
        );
        let mut frame = self.frame_with(resolved, dropped_lead);
        let unbounded = Length::from_units(Length::FILE_LIMIT);
        frame.first_width += unbounded;
        frame.width += unbounded;
        frame.area_width += unbounded;
        let right = resolved.props.indent_right.unwrap_or(Length::ZERO);
        let mut empty_mark: Option<Length> = None;
        let widest = break_lines(&pieces, &frame)
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let start = if index == 0 {
                    frame.first_start
                } else {
                    frame.start
                };
                let line_width = if line.written() > 0 {
                    line.fit_width()
                } else if !line.placed.is_empty() {
                    line.end_of(1)
                } else {
                    *empty_mark.get_or_insert_with(|| self.empty_mark_width(resolved))
                };
                line_width + start.max(Length::ZERO)
            })
            .max()
            .unwrap_or(Length::ZERO);
        widest + right.max(Length::ZERO)
    }

    /// Advance width of the paragraph mark (`¶`, U+00B6) in `resolved`'s paragraph-mark font,
    /// used as the content width of an empty auto-sized text box or frame.
    pub(super) fn empty_mark_width(&mut self, resolved: &Resolved) -> Length {
        let mark = self.mark_props(&resolved.run, &resolved.props);
        let mut glyphs = Vec::new();
        self.shaper.measure(&mark, "\u{00B6}", &mut glyphs);
        glyphs.iter().map(|g| g.advance).sum()
    }

    /// The face of a paragraph mark or manual line break with properties `props` in a paragraph
    /// whose direction is `direction`.
    fn mark_face_of(
        &mut self,
        props: &RunProps,
        direction: ParagraphDirection,
    ) -> Option<FaceIndex> {
        decisions::mark_face(
            &self.context.quirks,
            props.uses_complex_formatting(),
            direction.is_rtl(),
            |kind| match kind {
                decisions::MarkFaceKind::Complex => self.shaper.complex_face(props),
                decisions::MarkFaceKind::ComplexSize => {
                    let mut sized = props.clone();
                    sized.size = props.size_cs;
                    self.shaper.face(&sized, true)
                }
                decisions::MarkFaceKind::Ascii => self.shaper.face(props, true),
            },
        )
    }

    /// Measures a paragraph into its pieces, with its list label, and returns them with the
    /// face of its paragraph mark and the features that its runs and its label that draw text
    /// show. A horizontal rule of the paragraph takes the room `rule_room`.
    fn paragraph_pieces(
        &mut self,
        paragraph: &Paragraph,
        resolved: &Resolved,
        drops_cell_lead: bool,
        rule_room: RuleRoom,
    ) -> (Vec<Piece>, Option<FaceIndex>, RunFeatures, bool) {
        let base_run = &resolved.run;
        let mark = self.mark_props(base_run, &resolved.props);
        let right_to_left = resolved.props.bidi.unwrap_or(false);
        let direction = if right_to_left {
            ParagraphDirection::RightToLeft
        } else {
            ParagraphDirection::LeftToRight
        };
        let mark_face = self.mark_face_of(&mark, direction);
        let mut pieces = Vec::new();
        self.shaper.reset_sticky_ea_fallback();
        let mut features = RunFeatures::default();
        let behind = self.text_background(&resolved.props);
        if let Some(label) = resolved.label.as_ref() {
            // The label of a run-on paragraph takes the mark of its lead.
            let label_mark = resolved.label_mark().unwrap_or(&mark);
            let has_first_indent = resolved
                .props
                .indent_first
                .is_some_and(|first| first != Length::ZERO);
            self.measure_label(
                label,
                (label_mark, behind, right_to_left, has_first_indent),
                (&mut pieces, &mut features),
            );
        }
        let previous = self.number_context.take();
        self.number_context = resolved.label.as_ref().map(|label| label.reference.clone());
        let rules = self.word_rules(&resolved.props);
        // A paragraph inside this one, such as one of a text box, keeps its own runs.
        let outer = std::mem::replace(&mut self.hyphen_runs, rules.map(|_| Vec::new()));
        let measured = MeasuredParagraph {
            direction,
            rule_room,
        };
        let outer_measured = std::mem::replace(&mut self.measured, measured);
        let offset = pieces.len();
        let word_wrap_off =
            self.east_asian_word_wrap_off(&resolved.props, resolved.run.east_asian_script());
        let word_wrap_off_balance = word_wrap_off
            && self.settings.full_width_spacing == crate::styles::FullWidthSpacing::Twice;
        let measured = self.measure_with_off_grid(
            paragraph,
            (base_run, resolved.lead_bases()),
            behind,
            (word_wrap_off_balance, resolved.props.flags().bidi),
            &mut features,
        );
        pieces.extend(measured.pieces);
        mark_label_runs(paragraph, pieces.get_mut(offset..).unwrap_or_default());
        if word_wrap_off {
            fix_unicode_spaces(pieces.get_mut(offset..).unwrap_or_default());
        }
        fix_combining_mark_spaces(pieces.get_mut(offset..).unwrap_or_default());
        self.measured = outer_measured;
        let runs = std::mem::replace(&mut self.hyphen_runs, outer);
        self.number_context = previous;
        self.auto_space(
            &mut pieces,
            resolved,
            &measured.off_grid,
            offset,
            &measured.page_fields,
        );
        fit_text::apply(&mut self.shaper, &mut pieces, offset, &measured.fit_runs);
        rubies::place_all(&mut pieces, offset, &measured.rubies);
        self.stretching_no_break_spaces(pieces.get_mut(offset..).unwrap_or_default());
        if let (Some(rules), Some(runs)) = (rules, runs) {
            pieces = hyphen_points::with_points(
                pieces,
                offset,
                (&runs, self.context.hyphenation_patterns),
                rules,
            );
        }
        let mut dropped_lead = false;
        if self.column.cell.is_some() {
            let on_leading = drops_cell_lead.then_some(|| dropped_lead = true);
            decisions::cell_breaks(&self.context.quirks, &mut pieces, offset, on_leading);
        }
        if !dropped_lead {
            let breaking = decisions::line_breaking(
                &self.context.quirks,
                self.settings.mode_rules,
                self.settings.wrap_trail_spaces,
            );
            let starts_with_hidden = paragraph_starts_with_hidden(paragraph);
            label_after_page_breaks(
                &mut pieces,
                offset,
                breaking.leading_breaks,
                starts_with_hidden,
            );
        }
        (pieces, mark_face, features, dropped_lead)
    }

    /// Adds Word's space of a quarter em between an East Asian character and a digit
    /// (`w:autoSpaceDN`) or a Latin letter (`w:autoSpaceDE`) next to it, to the advance of the
    /// first of the two. Both are on unless the paragraph turns them off, and only a document
    /// whose run defaults name a font made for East Asian text in their East Asian slot gets
    /// them, whatever the language. Dynamic `PAGE` and `NUMPAGES` fields in headers and footers
    /// (`page_fields`, indexed relative to `offset`) and auto-numbered footnote/endnote marks
    /// (`GapIsland::NoteMark`) never receive automatic spacing on either side; inline equations
    /// (`GapIsland::Equation`) do not receive automatic spacing across their boundary with outer
    /// text while keeping automatic spacing between adjacent glyphs inside the equation; and
    /// zero-width custom-mark footnote anchors (`Piece::Note(_, 0)`) are transparent so the
    /// following custom-mark text keeps automatic spacing.
    fn auto_space(
        &self,
        pieces: &mut [Piece],
        resolved: &Resolved,
        off_grid: &[u32],
        offset: usize,
        page_fields: &[std::ops::Range<usize>],
    ) {
        let flags = resolved.props.flags();
        let (digits, latin) = (flags.auto_space_digits, flags.auto_space_latin);
        if (!digits && !latin)
            || !self
                .shaper
                .names_east_asian_default(self.styles.default_run())
        {
            return;
        }
        let in_page_field = |at: usize| {
            at.checked_sub(offset)
                .is_some_and(|rel| page_fields.iter().any(|range| range.contains(&rel)))
        };
        let mut prev_glyph: Option<usize> = None;
        for index in 0..pieces.len() {
            let Some(piece) = pieces.get(index) else {
                break;
            };
            if matches!(piece, Piece::Note(_, 0)) {
                continue;
            }
            let Piece::Glyph(b) = piece else {
                prev_glyph = None;
                continue;
            };
            if in_page_field(index) || b.gap_island == crate::text::GapIsland::NoteMark {
                prev_glyph = None;
                continue;
            }
            let prev = prev_glyph.replace(index);
            let Some((prev_idx, Piece::Glyph(a))) =
                prev.and_then(|i| pieces.get(i).map(|p| (i, p)))
            else {
                continue;
            };
            if let Some((advance, extra)) = self.auto_space_between(a, b, digits, latin, off_grid)
                && let Some(Piece::Glyph(a)) = pieces.get_mut(prev_idx)
            {
                a.advance += advance;
                a.auto_space += extra;
                a.trailing_auto_space += advance;
            }
        }
    }

    fn auto_space_between(
        &self,
        a: &crate::text::Glyph,
        b: &crate::text::Glyph,
        digits: bool,
        latin: bool,
        off_grid: &[u32],
    ) -> Option<(Length, Length)> {
        if a.gap_island != b.gap_island || !spaced_letters(a, b, (digits, latin)) {
            return None;
        }
        let balanced = self.settings.full_width_spacing == crate::styles::FullWidthSpacing::Twice;
        let char_pitch = self
            .section
            .char_pitch
            .filter(|_| !a.place.run.is_some_and(|run| off_grid.contains(&run)))
            .unwrap_or(Length::ZERO);
        let spacing_pitch = if balanced {
            a.run_spacing * 2
        } else {
            a.run_spacing
        };
        let space = self.shaper.faces().get(a.face).map_or_default(|f| {
            let scaled_size = self.shaper.scale_length_for_face(f, f.size);
            decisions::east_asian_auto_space(
                &self.context.quirks,
                scaled_size,
                char_pitch + spacing_pitch,
                &f.metrics,
                balanced && f.balance_width == crate::text::BalanceWidth::HalfEm,
            )
        });
        Some((space.advance, space.extra))
    }

    /// Marks each no-break space of a paragraph's runs (`pieces`) as one that a justified line
    /// stretches and shrinks as a plain space, where the target and the document's compatibility
    /// mode and run defaults give it that share (`NoBreakSpaceShare`): the run defaults are Word's
    /// own template's, or their East Asian font is one made for East Asian text. A no-break space
    /// that is the first glyph of a text object keeps its width.
    fn stretching_no_break_spaces(&self, pieces: &mut [Piece]) {
        let defaults = self.styles.template_run_defaults()
            || self
                .shaper
                .names_east_asian_default(self.styles.default_run());
        let stretch = decisions::no_break_spaces_stretch(
            &self.context.quirks,
            self.settings.mode_rules,
            defaults,
        );
        if !stretch {
            return;
        }
        for piece in pieces {
            if let Piece::Glyph(glyph) = piece
                && glyph.ch == '\u{a0}'
                && glyph.space == SpaceKind::Free
                && !glyph.starts_run
            {
                glyph.space = SpaceKind::NoBreak;
            }
        }
    }

    /// Adds the pitch of the section's character grid to each glyph whose run snaps to the grid
    /// (`w:rPr/w:snapToGrid`, on by default; runs listed in `off_grid` turned it off): the whole
    /// pitch to an unshortened full-width cell (a [`CharacterClass::FullWidthCell`] character or
    /// a full-em glyph on the East Asian font side), and half of it to any other glyph (including
    /// a punctuation mark shortened by East Asian punctuation kerning).
    fn char_grid(&self, pieces: &mut [Piece], off_grid: &[u32]) {
        let Some(pitch) = self.section.char_pitch else {
            return;
        };
        for piece in pieces {
            if let Piece::Glyph(glyph) = piece
                && !glyph.place.run.is_some_and(|run| off_grid.contains(&run))
            {
                let added = if self.is_full_grid_cell(glyph) {
                    pitch
                } else {
                    glyph.punctuation_half.add_grid_pitch(pitch);
                    pitch.div_toward_zero(2)
                };
                self.shaper.add_grid_pitch(glyph, added);
            }
        }
    }

    /// Whether `glyph` occupies a full character-grid cell (`w:docGrid/@w:charSpace`) rather than
    /// a half cell: false if East Asian punctuation kerning already shortened its advance to half
    /// an em; true for every unshortened glyph when `w:balanceSingleByteDoubleByteWidth` is off
    /// (`FullWidthSpacing::Once`), and when it is on (`FullWidthSpacing::Twice`) true for
    /// [`CharacterClass::FullWidthCell`] and full-em glyphs on the East Asian font side.
    fn is_full_grid_cell(&self, glyph: &crate::text::Glyph) -> bool {
        !glyph.punctuation_half.is_shortened()
            && (self.settings.full_width_spacing != crate::styles::FullWidthSpacing::Twice
                || self.shaper.is_full_width_cell(glyph))
    }

    /// Which automatic hyphenation points the words of a paragraph with the properties `props`
    /// take, or `None` where the document's automatic hyphenation is off, the target
    /// hyphenates no language or the paragraph keeps its words whole
    /// (`w:suppressAutoHyphens`). The compatibility mode decides the fewest letters before and
    /// after a point.
    fn word_rules(&self, props: &ParaProps) -> Option<WordRules> {
        let hyphenation = self.settings.hyphenation?;
        decisions::hyphenation(&self.context.quirks, || {
            (!props.flags().suppress_auto_hyphens).then(|| WordRules {
                least: self.settings.mode_rules.hyphen_least_letters(),
                capitals: hyphenation.capitals,
            })
        })
    }

    /// The extra right indent added by `w:adjustRightInd` on a top-level body paragraph under
    /// `w:docGrid w:type="linesAndChars"`, or zero when not active.
    fn grid_right_indent(&self, props: &ParaProps) -> Length {
        if self.story.is_some() || self.table_number != 0 || !props.flags().adjust_right_indent {
            return Length::ZERO;
        }
        let Some(char_pitch) = self.section.char_pitch else {
            return Length::ZERO;
        };
        let grid_step = self.styles.default_font_size() + char_pitch;
        decisions::grid_right_indent(
            &self.context.quirks,
            self.settings.mode_rules,
            self.column.width,
            grid_step,
        )
        .unwrap_or(Length::ZERO)
    }

    /// The indents, tab stops and space shrinking of a paragraph's lines in the column.
    pub(super) fn frame(&self, resolved: &Resolved) -> Frame {
        self.frame_with(resolved, false)
    }

    /// Physical `(left, right)` display-equation margins (`m:lMargin`/`m:rMargin`), swapped into
    /// logical frame indents under `<w:bidi/>` so `Frame::on_page` restores physical left/right.
    fn display_math_margins(&self, props: &ParaProps) -> (Length, Length) {
        if !props.internal.display_equation() || !self.settings.math_display.disp_def {
            return (Length::ZERO, Length::ZERO);
        }
        let (left, right) = (
            self.settings.math_display.left_margin,
            self.settings.math_display.right_margin,
        );
        if props.flags().bidi {
            (right, left)
        } else {
            (left, right)
        }
    }

    /// Space and kashida-joint shrinking for a paragraph's lines (display-equation paragraphs
    /// never justify).
    fn frame_shrink(&self, props: &ParaProps) -> Shrink {
        let base = shrink(
            (!props.internal.display_equation())
                .then_some(props.alignment)
                .flatten(),
            self.settings.mode_rules,
            decisions::justification(&self.context.quirks, self.settings),
        );
        if decisions::kashida_joints(&self.context.quirks, self.settings, props.kashidas)
            == Some(decisions::KashidaJoints::SeensThenFinals)
        {
            Shrink {
                joints: KASHIDA_JOINT_GAPS,
                ..base
            }
        } else {
            base
        }
    }

    /// As [`Self::frame`], omitting the first-line/hanging indent and list-label shift when
    /// `dropped_lead` is true (an ignored leading page or column break in a table cell in mode
    /// 15+).
    pub(super) fn frame_with(&self, resolved: &Resolved, dropped_lead: bool) -> Frame {
        let props = &resolved.props;
        let column = self.column.width;
        // The left indent of a hanging indent is one more tab stop. In a list paragraph of a
        // document that turns that off, in a compatibility mode that still reads the
        // setting, the indent comes after the custom stops.
        let reads_indent_compat = self.settings.mode_rules.reads_numbering_indent_setting();
        let indent_last = !dropped_lead
            && resolved.label.is_some()
            && !self.settings.indent_is_numbering_tab_stop
            && reads_indent_compat;
        let no_hanging_stop =
            self.settings.no_tab_hang_ind == crate::styles::CompatFlag::On && reads_indent_compat;
        let (math_left, math_right) = self.display_math_margins(props);
        let left = props.indent_left.unwrap_or(Length::ZERO) + math_left;
        let right =
            props.indent_right.unwrap_or(Length::ZERO) + self.grid_right_indent(props) + math_right;
        // A label that ends or is centered at the start of the first line starts before it.
        let first = if dropped_lead {
            Length::ZERO
        } else {
            props.indent_first.unwrap_or(Length::ZERO) - resolved.label_shift
        };
        // The first line of a run-on paragraph can take the indents of its lead.
        let opening = resolved.first_line_props().unwrap_or(props);
        let opening_left = opening.indent_left.unwrap_or(Length::ZERO) + math_left;
        let opening_right = opening.indent_right.unwrap_or(Length::ZERO)
            + self.grid_right_indent(opening)
            + math_right;
        let opening_first = if dropped_lead {
            Length::ZERO
        } else {
            opening.indent_first.unwrap_or(Length::ZERO) - resolved.label_shift
        };
        let overflow_punct = self.overflow_punct(props);
        let kinsoku =
            self.paragraph_kinsoku(props, resolved.run.east_asian_script(), overflow_punct);
        Frame {
            first_width: column - opening_left - opening_right - opening_first,
            width: column - left - right,
            area_width: column,
            first_start: opening_left + opening_first,
            start: left,
            tabs: self.paragraph_tabs(
                props,
                (!no_hanging_stop && first < Length::ZERO).then_some(left),
                indent_last,
            ),
            // A justified line whose joints after a seen take kashidas takes one more word by
            // shrinking its spaces as another justified line does, but the stretch per gap that
            // it would need without the word spreads over its letter joints too.
            shrink: self.frame_shrink(props),
            thai_keeps_spaces: !props.internal.display_equation()
                && props.alignment == Some(Alignment::ThaiDistribute),
            end_space_fit: decisions::end_space_fit(&self.context.quirks, props.flags().bidi),
            kinsoku,
            joined_spaces: decisions::joined_spaces(
                &self.context.quirks,
                self.settings.mode_rules.joins_space_runs() || kinsoku.is_some(),
            ),
            breaking: crate::lines::LineBreaking {
                page_break_mark: self.settings.page_break_mark(),
                dash_break: if !self.uses_width_share_mode()
                    && self.settings.punctuation == crate::styles::Punctuation::Compressed
                    && self
                        .shaper
                        .names_east_asian_default(self.styles.default_run())
                {
                    crate::lines::DashBreak::HyphenAndEnDash
                } else {
                    crate::lines::DashBreak::All
                },
                ..self.line_breaking()
            },
            limits_past_end: self.settings.mode_rules.limits_text_past_the_line_end(),
            punctuation: self.line_punctuation(props),
            ea_space_shrink: if self.compresses_spaces_every_line() {
                crate::lines::EastAsianSpaceShrink::QuarterFace
            } else {
                crate::lines::EastAsianSpaceShrink::Off
            },
            // The zone holds only in the older compatibility modes.
            hyphenation: self
                .word_rules(props)
                .and(self.settings.hyphenation)
                .map(|hyphenation| crate::lines::Hyphenation {
                    zone: self
                        .settings
                        .mode_rules
                        .hyphenation_zone_holds()
                        .then_some(hyphenation.zone),
                    limit: hyphenation.limit,
                }),
            overflow_punct,
            word_overflow: self.frame_word_overflow(),
        }
    }

    /// What the target's line breaking does in this story: the document's rules, where in the
    /// paragraphs of a header, a footer and a footnote outside tables, text at an aligned stop
    /// that ends exactly at the line's end counts as ending past it.
    fn line_breaking(&self) -> crate::lines::LineBreaking {
        let breaking = decisions::line_breaking(
            &self.context.quirks,
            self.settings.mode_rules,
            self.settings.wrap_trail_spaces,
        );
        let ties = self.column.cell.is_none()
            && matches!(
                self.story.as_ref().map(|story| &story.kind),
                Some(
                    super::StoryKind::Header { .. }
                        | super::StoryKind::Footer { .. }
                        | super::StoryKind::Footnote { .. }
                )
            );
        crate::lines::LineBreaking {
            past_end_text: breaking.past_end_text.with_ties(ties),
            ..breaking
        }
    }

    /// Whether an overflowing first word stays whole (unbroken `wrap="none"` /
    /// `mso-wrap-style:none` text boxes) or splits across lines.
    fn frame_word_overflow(&self) -> crate::lines::WordOverflow {
        if matches!(
            self.story.as_ref().map(|story| &story.kind),
            Some(super::StoryKind::TextBox {
                fits_width: true,
                ..
            })
        ) {
            crate::lines::WordOverflow::KeepWhole
        } else {
            crate::lines::WordOverflow::Split
        }
    }

    /// Builds the paragraph's tab stops with the target's default-tab quantization and mode rules.
    fn paragraph_tabs(&self, props: &ParaProps, indent: Option<Length>, indent_last: bool) -> Tabs {
        let default_tab = self.settings.default_tab_stop;
        let mut tabs = Tabs::new(props.tab_stops(), default_tab, indent);
        if default_tab.units() > 0
            && default_tab.units() % Length::UNITS_PER_TWIP == 0
            && let Some(parts) = self
                .device
                .twip_parts(default_tab.units() / Length::UNITS_PER_TWIP)
            && parts > 0
        {
            // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
            tabs = tabs.with_default_parts(parts);
        }
        if indent_last {
            tabs = tabs.with_indent_after_custom_stops();
        }
        if self.settings.mode_rules.truncates_negative_default_tabs() {
            tabs = tabs.with_truncated_negative_default_tabs();
        }
        if self.column.cell.is_some() && props.has_sole_decimal_tab() {
            tabs = tabs.with_implicit_decimal();
        }
        if props.flags().bidi {
            tabs = tabs.with_right_to_left();
        }
        tabs
    }

    /// Punctuation compression settings for a paragraph's lines: justified blank-half shrinking
    /// under `compressPunctuation` (on lines of every alignment, capped for the whole line and
    /// without the ratio rule, where [`decisions::shrinks_marks_of_every_line`] says so), plus
    /// trailing closing-mark
    /// blank-half trimming in compatibility modes before `TRAILING_PUNCTUATION_TRIM_MODE`
    /// regardless of alignment.
    fn line_punctuation(&self, props: &ParaProps) -> Option<crate::lines::Compression> {
        if !self.compresses_punctuation() {
            return None;
        }
        let justified =
            !props.internal.display_equation() && props.alignment.is_some_and(Alignment::justified);
        let script = self.east_asian_punctuation_script();
        let trailing_trim = if self
            .settings
            .mode_rules
            .trims_trailing_closing_punctuation()
        {
            match script {
                Some(EastAsianScript::Japanese) => crate::lines::TrailingTrim::NonJapaneseCentered,
                Some(EastAsianScript::Traditional) => {
                    crate::lines::TrailingTrim::NonTraditionalCentered
                }
                _ => crate::lines::TrailingTrim::Closing,
            }
        } else {
            crate::lines::TrailingTrim::None
        };
        let every_line =
            decisions::shrinks_marks_of_every_line(&self.context.quirks, self.settings.mode_rules);
        if !justified && !every_line && trailing_trim == crate::lines::TrailingTrim::None {
            return None;
        }
        Some(crate::lines::Compression {
            ratio: if justified {
                params::PUNCTUATION_SHRINK_RATIO
            } else {
                0
            },
            marks: crate::lines::BlankMarks::of(script),
            trailing_trim,
            cap: if every_line {
                crate::lines::ShrinkCap::Line
            } else {
                crate::lines::ShrinkCap::EachHalf
            },
        })
    }

    /// Whether overflowing trailing punctuation marks hang past the right margin (`w:overflowPunct`)
    /// rather than wrapping: outside table cells, in left-to-right paragraphs with `w:overflowPunct`
    /// on, when `w:docDefaults` names an East Asian font, and either the compatibility mode precedes
    /// `HANGING_PUNCTUATION_JUSTIFIED_MODE` (all alignments, regardless of `w:kinsoku`) or the
    /// paragraph is justified with `w:kinsoku` enabled.
    pub(in crate::layout) fn overflow_punct(
        &self,
        props: &ParaProps,
    ) -> crate::lines::OverflowPunct {
        let flags = props.flags();
        if !flags.overflow_punct {
            return crate::lines::OverflowPunct::Off;
        }
        let active = self.column.cell.is_none()
            && !flags.bidi
            && self.settings.alt_kinsoku == crate::styles::AltKinsoku::Standard
            && self
                .shaper
                .names_east_asian_default(self.styles.default_run())
            && (self
                .settings
                .mode_rules
                .hangs_punctuation_on_all_alignments()
                || (props.alignment.is_some_and(Alignment::justified) && flags.kinsoku));
        if active {
            crate::lines::OverflowPunct::Hang
        } else {
            crate::lines::OverflowPunct::Off
        }
    }

    /// Whether `props` and the document's defaults activate Word's East Asian `w:wordWrap w:val="0"`
    /// space rules: `w:wordWrap` is off, the run defaults name a font made for East Asian text in
    /// their East Asian slot, and the paragraph's East Asian script is not Korean.
    pub(super) fn east_asian_word_wrap_off(
        &self,
        props: &ParaProps,
        run_script: Option<EastAsianScript>,
    ) -> bool {
        !props.flags().word_wrap
            && self
                .shaper
                .names_east_asian_default(self.styles.default_run())
            && run_script != Some(EastAsianScript::Korean)
    }

    /// Line-breaking and kinsoku rules for a paragraph, from its East Asian language, the
    /// document's East Asian language, `w:kinsoku`, `w:overflowPunct`, `w:wordWrap`, and
    /// compatibility mode.
    fn paragraph_kinsoku(
        &self,
        props: &ParaProps,
        run_script: Option<EastAsianScript>,
        overflow_punct: crate::lines::OverflowPunct,
    ) -> Option<Kinsoku> {
        let flags = props.flags();
        let break_words =
            !flags.word_wrap && self.settings.mode_rules.breaks_words_when_word_wrap_off();
        let sets = |script: EastAsianScript| {
            let full = Kinsoku::of(script);
            let base = if flags.kinsoku {
                full
            } else if overflow_punct == crate::lines::OverflowPunct::Hang {
                Kinsoku::FREE.with_hanging_of(full)
            } else {
                Kinsoku::FREE
            };
            if flags.overflow_punct {
                base
            } else {
                base.without_hanging()
            }
        };
        let non_korean_mode = if break_words {
            CharBreak::Any
        } else {
            CharBreak::CjkNonHangul
        };
        let hyphen_no_start = self.uses_width_share_mode();
        match (run_script, self.settings.east_asian_script) {
            (Some(EastAsianScript::Korean), _) => break_words
                .then(|| sets(EastAsianScript::Korean).with_char_break(CharBreak::FullWidth)),
            (Some(script), _) => Some(sets(script).with_char_break(non_korean_mode)),
            (None, Some(_)) => Some(
                Kinsoku::FREE
                    .with_restricted(flags.kinsoku)
                    .with_char_break(non_korean_mode),
            ),
            (None, None) => break_words.then(|| {
                Kinsoku::FREE
                    .with_restricted(flags.kinsoku)
                    .with_char_break(CharBreak::Any)
            }),
        }
        .map(|kinsoku| kinsoku.with_hyphen_no_start(hyphen_no_start))
    }

    /// Measures a list label with the paragraph mark's properties and the level's run
    /// properties, followed by its suffix. The mark's underline does not reach the label,
    /// which only the level's own run properties underline, and the mark's bold and italic do
    /// not reach a label in a symbol font ([`symbol_label_style`]). The label of a paragraph
    /// that is right to left (`right_to_left`) is a right-to-left run
    /// ([`Self::list_label_props`]).
    fn measure_label(
        &mut self,
        label: &Label,
        (mark, behind, right_to_left, has_first_indent): (&RunProps, Option<[u8; 3]>, bool, bool),
        (pieces, features): (&mut Vec<Piece>, &mut RunFeatures),
    ) {
        let mut props = self.list_label_props(label, mark, right_to_left);
        automatic_color(&mut props, (behind, self.story_text_color()));
        self.drawn_effects(&mut props);
        features.add(&props, || !label.picture && !label.text.is_empty());
        // A picture bullet shows a picture instead of the level's text, scaled from the label's
        // font size; when the image is missing or unreadable, warn when the label is not hidden.
        let width = if label.picture {
            if let Some(image) = label.bullet_image.as_ref()
                && let Some((width, height)) =
                    self.picture_bullet_size(image, label.bullet_size, &props)
            {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: width,
                    bottom: height,
                };
                self.output.pictures.push(Picture {
                    image: Some(image.clone()),
                    on_device_dots: true,
                    ..Picture::new(
                        self.context.numbering.part().as_str(),
                        "",
                        frame,
                        Edges::default(),
                    )
                });
                pieces.push(Piece::Object {
                    width,
                    height,
                    raised: props.position.unwrap_or(Length::ZERO),
                    picture: Some(self.output.pictures.len() - 1),
                    drawing: None,
                    underlined: false,
                    run_face: None,
                    joins_before: false,
                    label: true,
                });
                width
            } else {
                if !props.hidden.unwrap_or(false) {
                    features.push(Feature::PictureBullet, self.numbering.part());
                }
                Length::ZERO
            }
        } else {
            let mut glyphs = Vec::new();
            self.shaper.measure_label(&props, &label.text, &mut glyphs);
            let width: Length = glyphs.iter().map(|g| g.advance).sum();
            pieces.extend(glyphs.into_iter().map(|glyph| {
                Piece::Glyph(crate::text::Glyph {
                    label: true,
                    ..glyph
                })
            }));
            width
        };
        match label.suffix {
            // The tab after a label has no underline. An empty label with no first-line/hanging
            // indent emits no tab stop jump.
            Suffix::Tab => {
                if label.picture || !label.text.is_empty() || has_first_indent {
                    let plain = RunProps {
                        underline: Some(Underline::None),
                        ..props.clone()
                    };
                    pieces.push(Piece::LabelTab(self.shaper.face(&plain, true)));
                }
            }
            Suffix::Space => pieces.push(self.label_space_gap(&props)),
            Suffix::Nothing => {}
            // The text starts the legacy indent after the start of the label, and at least
            // the legacy space after its end, without a tab.
            Suffix::Legacy { space, indent } => pieces.push(Piece::Object {
                width: (indent - width).max(space),
                height: Length::ZERO,
                raised: Length::ZERO,
                picture: None,
                drawing: None,
                underlined: false,
                run_face: None,
                joins_before: false,
                label: true,
            }),
        }
        if props.snap_to_grid.unwrap_or(true) {
            self.char_grid(pieces, &[]);
        }
        self.attach_run_borders(pieces);
        self.mark_leading_whitespace_border_runs(&props, pieces, None);
    }

    /// The gap of a space list-label suffix (`<w:suff w:val="space"/>`): Word draws the suffix
    /// space in Arial at the label's size, bold, and italic, and snaps the following body text to
    /// the nearest whole device dot as after a label tab or legacy gap.
    fn label_space_gap(&mut self, props: &RunProps) -> Piece {
        let space_props = label_space_props(props);
        let mut space_glyphs = Vec::new();
        self.shaper.measure(&space_props, " ", &mut space_glyphs);
        let width: Length = space_glyphs.iter().map(|g| g.advance).sum();
        Piece::Object {
            width,
            height: Length::ZERO,
            raised: Length::ZERO,
            picture: None,
            drawing: None,
            underlined: false,
            run_face: None,
            joins_before: false,
            label: true,
        }
    }

    /// The run properties of a list label: the paragraph mark's without its underline, with the
    /// level's own on top. The label is a right-to-left run, with complex script properties,
    /// only in a paragraph that is right to left (`right_to_left`), whatever the mark's
    /// direction, and never in a symbol font; elsewhere the mark's `w:rtl` does not reach it.
    fn list_label_props(&self, label: &Label, mark: &RunProps, right_to_left: bool) -> RunProps {
        list_label_props(&self.shaper, label, mark, right_to_left)
    }

    /// Places a mark of a stack, with the face of its run. At the end of a fraction, a part
    /// whose ink comes closer to the bar than the gap minimum moves away from it.
    fn measure_stack(
        &mut self,
        mark: StackMark,
        props: &RunProps,
        (stacks, pieces): (&mut Vec<OpenStack>, &mut Vec<Piece>),
    ) {
        let face = self.shaper.face(props, true);
        let lead = match (mark, face) {
            (StackMark::StartBeside(operator), Some(face)) => structures::ending_glyph(pieces)
                .and_then(|at| match pieces.get(at) {
                    Some(Piece::Glyph(glyph)) => self.shaper.glyph_italic_correction(glyph),
                    _ => None,
                })
                .unwrap_or_else(|| self.shaper.italic_correction(face, operator)),
            _ => Length::ZERO,
        };
        let correction = |part: &[Piece]| last_italic_correction(&self.shaper, part);
        if let Some(stacked) = stack(stacks, pieces, mark, (face, lead, &correction)) {
            gap_minimums::keep((&mut self.shaper, self.device), pieces, &stacked);
        }
    }

    /// Places a mark of a grown delimiter, with the properties of its run, on a target that grows
    /// delimiters: the mark ends the text before it, and the delimiter's end draws the glyphs of
    /// its characters. On the other targets the marks place nothing and end no text, and the
    /// thin spaces beside a delimiter lose their width.
    fn measure_grown(
        &mut self,
        mark: GrownMark,
        props: &RunProps,
        (pending, grown, pieces): (&mut Option<Pending>, &mut Grown, &mut Vec<Piece>),
    ) {
        if !decisions::grows_delimiters(&self.context.quirks) {
            if matches!(mark, GrownMark::SpaceBefore | GrownMark::SpaceAfter) {
                self.measure_pending(pending.take(), pieces);
                let last = pieces.len().checked_sub(1);
                grown_delimiters::hide(pieces, last);
            }
            return;
        }
        self.measure_pending(pending.take(), pieces);
        grown_delimiters::mark(
            (&mut self.shaper, self.device),
            (grown, pieces),
            mark,
            props,
        );
    }

    /// Leaves out of the unsupported properties of `props` the text effects that the target
    /// draws: `w14:shadow`, `w14:glow`, `w14:reflection`, and legacy WordprocessingML text effects
    /// (`w:shadow`, `w:outline`, `w:emboss`, `w:imprint`).
    fn drawn_effects(&self, props: &mut RunProps) {
        let (shadow, glow, reflection, legacy) = self.shaper.draws_text_effects(props);
        if shadow {
            props.unsupported.shadow_drawn();
        }
        if glow {
            props.unsupported.glow_drawn();
        }
        if reflection {
            props.unsupported.reflection_drawn();
        }
        if legacy {
            props.unsupported.legacy_effects_drawn();
        }
    }

    /// Measures the runs of a paragraph. The text of runs that follow each other with the same
    /// properties is measured as one text, so that ligatures join across them.
    #[cfg(test)]
    fn measure(
        &mut self,
        paragraph: &Paragraph,
        base_run: &RunProps,
        behind: Option<[u8; 3]>,
        features: &mut RunFeatures,
    ) -> Vec<Piece> {
        self.measure_with_off_grid(paragraph, (base_run, &[]), behind, (false, false), features)
            .pieces
    }

    /// Measures the runs of a paragraph and returns its pieces together with per-run grid,
    /// fit-text, and header/footer page-field metadata. Each run starts from `base_run`, the run
    /// properties of the paragraph's style, and a run of a run-on lead from the base of
    /// `lead_bases` that holds it.
    /// Measures the text that waits before a mark of a phonetic guide, then records the mark in
    /// `out` ([`rubies::mark`]).
    fn ruby_mark(
        &mut self,
        pending: Option<Pending>,
        out: &mut MeasuredRuns,
        mark: crate::body::RubyMark,
    ) {
        self.measure_pending(pending, &mut out.pieces);
        rubies::mark(&mut out.open_ruby, (&mut out.pieces, &mut out.rubies), mark);
    }

    fn measure_with_off_grid(
        &mut self,
        paragraph: &Paragraph,
        (base_run, lead_bases): (&RunProps, &[(usize, RunProps)]),
        behind: Option<[u8; 3]>,
        (word_wrap_off_balance, para_bidi): (bool, bool),
        features: &mut RunFeatures,
    ) -> MeasuredRuns {
        let (mut out, saved_kern_run) = (MeasuredRuns::default(), self.last_kern_run.take());
        let (mut pending, mut equation_edges) = (None::<Pending>, EquationEdges::default());
        let (mut stacks, mut grown, mut structures) =
            (Vec::new(), Grown::default(), OpenStructures::default());
        let (mut drawings, mut named, mut index) = (0, 0, 0);
        let (mut drop_down_start, mut tab_prefix, mut line_display_emitted) = (None, None, None);
        for (place, run) in paragraph.runs.iter().enumerate() {
            index = u32::try_from(place).unwrap_or(u32::MAX);
            // The runs of a run-on lead start from the run properties of its paragraph style.
            let base = super::paragraph::run_base(base_run, lead_bases, place);
            let mut props = self.run_props(run, base);
            fit_text::record_run(&mut out.fit_runs, index, &props);
            self.step_equation_edge(
                &mut equation_edges,
                props.math.is_some(),
                (&mut pending, &mut tab_prefix, &mut out.pieces),
            );
            record_off_grid(&mut out.off_grid, index, &props);
            automatic_color(&mut props, (behind, self.story_text_color()));
            self.drawn_effects(&mut props);
            features.add(&props, || run.content.iter().any(draws_text));
            let mut first = true;
            for content in &run.content {
                self.step_display_line(
                    (content, run.display_align),
                    (&mut line_display_emitted, &mut pending, &mut out.pieces),
                );
                match (content, &mut pending) {
                    (Content::Text(text), _) => self.push_pending_text(
                        text,
                        (&props, run, index, first),
                        (&mut pending, &mut tab_prefix, &mut out.pieces),
                    ),
                    // A field mark, and on some targets the edge of a hyperlink, of a content
                    // control or of removed text, starts a text object at the text after it;
                    // the text on both sides is still one text.
                    (
                        Content::FieldMark
                        | Content::HyperlinkEdge
                        | Content::ControlEdge
                        | Content::RemovedEdge,
                        Some(joined),
                    ) => {
                        joined.field_mark |=
                            decisions::starts_text_object(&self.context.quirks, content);
                    }
                    (Content::DropDownMark(mark), _) => {
                        self.measure_drop_down_mark(
                            *mark,
                            &mut drop_down_start,
                            (&mut pending, &mut out.pieces),
                        );
                        first = true;
                    }
                    (Content::Stack(mark), _) => {
                        self.measure_pending(pending.take(), &mut out.pieces);
                        self.measure_stack(*mark, &props, (&mut stacks, &mut out.pieces));
                    }
                    (Content::Grown(mark), _) => {
                        self.measure_grown(
                            *mark,
                            &props,
                            (&mut pending, &mut grown, &mut out.pieces),
                        );
                    }
                    (Content::Ruby(mark), _) => self.ruby_mark(pending.take(), &mut out, *mark),
                    (content, _) if is_math_structure(content) => {
                        self.measure_pending(pending.take(), &mut out.pieces);
                        structures.mark(
                            (&mut self.shaper, self.device),
                            &mut out.pieces,
                            content,
                            &props,
                        );
                    }
                    (Content::Floating(drawing), _) => {
                        self.measure_floating_anchor(
                            drawing,
                            &mut drawings,
                            (&mut pending, &mut out.pieces),
                        );
                    }
                    _ => self.measure_other(
                        content,
                        (&props, para_bidi),
                        (&mut pending, &mut out.pieces, &mut out.page_fields),
                    ),
                }
                TabPrefix::update(&mut tab_prefix, content, &props, run, &self.context.quirks);
                first &= !matches!(content, Content::Text(_));
                name_runs(&mut out.pieces, named, index);
                named = out.pieces.len();
            }
        }
        self.finish_measured_pieces(
            pending,
            &mut out,
            (named, index),
            word_wrap_off_balance,
            &mut equation_edges,
        );
        self.last_kern_run = saved_kern_run;
        out
    }

    /// Joins `text` onto `pending` when its properties match, or flushes `pending` and starts a
    /// new batch (starting its text-piece count at `1` when continuing a matching preceding tab).
    fn push_pending_text(
        &mut self,
        text: &str,
        (props, run, index, first): (&RunProps, &Run, u32, bool),
        (pending, tab_prefix, pieces): (
            &mut Option<Pending>,
            &mut Option<TabPrefix>,
            &mut Vec<Piece>,
        ),
    ) {
        // Runs whose bidi languages have different classes join their letters.
        if let Some(joined) = pending.as_mut().filter(|joined| joined.props.joins(props)) {
            *tab_prefix = None;
            joined.start_class(props.bidi_class);
            if first {
                joined.start_run(index);
            }
            joined.join(text, run, first);
            return;
        }
        let reading = RevisionReading::of(&self.context.quirks);
        let in_run_start = u32::from(
            tab_prefix
                .take()
                .is_some_and(|tab| tab.matches(props, run, reading)),
        );
        self.measure_pending(pending.take(), pieces);
        *pending = Some(
            Pending::new(props, text, (run, index))
                .at_run_head(first)
                .with_in_run_start(in_run_start)
                .reading(reading),
        );
    }

    /// Records a per-line display-equation mark before the first non-break content on a line
    /// segment belonging to a `w:br`-isolated display equation, and clears the segment state on
    /// breaks.
    fn step_display_line(
        &mut self,
        (content, align): (&Content, Option<crate::props::DisplayLineAlign>),
        (emitted, pending, pieces): (
            &mut Option<crate::props::DisplayLineAlign>,
            &mut Option<Pending>,
            &mut Vec<Piece>,
        ),
    ) {
        if is_line_segment_break(content) {
            *emitted = None;
        } else if let Some(align) = align
            && *emitted != Some(align)
        {
            self.measure_pending(pending.take(), pieces);
            pieces.push(Piece::DisplayLine(align));
            *emitted = Some(align);
        }
    }

    /// Records the piece boundary when runs enter or leave an inline equation (`m:oMath`).
    fn step_equation_edge(
        &mut self,
        edges: &mut EquationEdges,
        entering: bool,
        (pending, tab_prefix, pieces): (
            &mut Option<Pending>,
            &mut Option<TabPrefix>,
            &mut Vec<Piece>,
        ),
    ) {
        if entering == edges.inside {
            return;
        }
        *tab_prefix = None;
        self.measure_pending(pending.take(), pieces);
        if entering {
            edges.start = pieces.len();
            if edges.slots.last() == Some(&pieces.len()) {
                edges.slots.pop();
            } else if let Some(prev) = pieces.len().checked_sub(1) {
                edges.slots.push(prev);
            }
        } else {
            if edges.start < pieces.len() {
                edges.ranges.push((edges.start, pieces.len()));
            }
            edges.slots.push(pieces.len());
        }
        edges.inside = entering;
    }

    /// Flushes pending text and records an anchor mark for a floating drawing that waits for the
    /// line of its anchor (leaving none when no piece precedes it on the first line).
    fn measure_floating_anchor(
        &mut self,
        drawing: &crate::floating::Floating,
        drawings: &mut usize,
        (pending, pieces): (&mut Option<Pending>, &mut Vec<Piece>),
    ) {
        self.measure_pending(pending.take(), pieces);
        if !pieces.is_empty() && self.marks_anchor(drawing) {
            pieces.push(Piece::Anchor(*drawings));
        }
        *drawings += 1;
    }

    /// Flushes trailing text and applies space balancing, equation-edge marking, character grid
    /// widening, and paragraph offsets to the measured pieces.
    fn finish_measured_pieces(
        &mut self,
        pending: Option<Pending>,
        out: &mut MeasuredRuns,
        (named, index): (usize, u32),
        word_wrap_off_balance: bool,
        equation_edges: &mut EquationEdges,
    ) {
        self.measure_pending(pending, &mut out.pieces);
        let shaper = &self.shaper;
        decisions::correct_equation_end(&self.context.quirks, || {
            close_equation_end(shaper, &mut out.pieces);
        });
        name_runs(&mut out.pieces, named, index);
        equation_edges.close(out.pieces.len());
        self.balance_spaces(
            &mut out.pieces,
            word_wrap_off_balance,
            &out.page_fields,
            &equation_edges.ranges,
        );
        self.adjust_turned_synthetic_bold(&mut out.pieces);
        keep_marks_and_equations_whole(&mut out.pieces, &equation_edges.ranges);
        if self
            .shaper
            .names_east_asian_default(self.styles.default_run())
        {
            equation_edges.apply(&mut out.pieces);
            self.mark_note_mark_islands(&mut out.pieces);
        }
        self.char_grid(&mut out.pieces, &out.off_grid);
        self.attach_run_borders(&mut out.pieces);
        self.mark_pre_mode15_space_shrink(&mut out.pieces);
        place_in_paragraph(&mut out.pieces);
    }

    /// Scales glyph advances of synthetic bold faces inside turned frames (`tbRlV`, `tbRl`,
    /// `btLr`) via [`crate::text::Shaper::turned_bold_advance`] and clears per-glyph counted font
    /// units when active.
    fn adjust_turned_synthetic_bold(&self, pieces: &mut [Piece]) {
        if !matches!(self.column.within, super::Within::TurnedFrame(..)) {
            return;
        }
        let faces = self.shaper.faces();
        for piece in pieces {
            let Piece::Glyph(glyph) = piece else {
                continue;
            };
            if glyph.part {
                continue;
            }
            let Some(face) = faces.get(glyph.face).filter(|f| f.standing.synthetic_bold) else {
                continue;
            };
            let base = glyph.advance - glyph.spacing - glyph.kerning - glyph.auto_space;
            let Some(scaled) = self
                .shaper
                .turned_bold_advance(base, face.metrics.layout_units_per_em())
            else {
                return;
            };
            let delta = scaled - base;
            glyph.advance += delta;
            glyph.spacing += delta;
            glyph.counted = Length::ZERO;
        }
    }

    /// Populates [`crate::text::Glyph::ea_space_shrink`] on shrinkable spaces when pre-mode-15
    /// `compressPunctuation` space shrinking is active.
    fn mark_pre_mode15_space_shrink(&self, pieces: &mut [Piece]) {
        if !self.compresses_spaces_every_line() {
            return;
        }
        for piece in pieces {
            if crate::lines::shrinks_space(piece)
                && let Piece::Glyph(glyph) = piece
                && let Some(face) = self.shaper.faces().get(glyph.face)
            {
                glyph.ea_space_shrink = face.pre_mode15_space_shrink(glyph.advance);
            }
        }
    }

    /// Marks glyphs of auto-numbered footnote/endnote references and own marks as East Asian
    /// gap-spread islands ([`crate::text::GapIsland::NoteMark`]) and converts any immediately
    /// adjacent ordinary plain LTR spaces into [`SpaceKind::InlineEdge`] (widening them first when
    /// `w:balanceSingleByteDoubleByteWidth` is active) when `w:docDefaults` names an East Asian
    /// default font.
    fn mark_note_mark_islands(&self, pieces: &mut [Piece]) {
        let ranges = note_mark_ranges(pieces);
        if ranges.is_empty() {
            return;
        }
        let widen = matches!(
            self.space_balance_mode(),
            decisions::SpaceBalance::ConsecutiveAndLeading { .. }
        );
        let mut adjacent_spaces = Vec::new();
        for range in ranges {
            mark_note_mark_range(pieces, range, &mut adjacent_spaces);
        }
        for at in adjacent_spaces {
            self.mark_inline_edge_space(pieces, at, widen);
        }
    }

    /// Converts an ordinary plain LTR space at `at` into [`SpaceKind::InlineEdge`], widening it
    /// first when `widen` is set (`w:balanceSingleByteDoubleByteWidth`).
    fn mark_inline_edge_space(&self, pieces: &mut [Piece], at: usize, widen: bool) {
        if let Some(Piece::Glyph(glyph)) = pieces.get_mut(at)
            && glyph.ch == ' '
            && !glyph.label
            && glyph.direction == crate::text::RunDirection::LeftToRight
            && matches!(glyph.space, SpaceKind::Free | SpaceKind::BalancedStretch)
        {
            if widen {
                self.shaper.balance_space_width(glyph, true, true);
            }
            glyph.space = SpaceKind::InlineEdge;
        }
    }

    /// Marks glyphs of any character-bordered sub-run that begins with ordinary whitespace
    /// (anything with `char::is_whitespace()` except `SpaceKind::Fixed` spaces and
    /// `SpaceKind::FormBlank` form blanks) as
    /// [`crate::text::LineSizing::ByFaceNoBorderRoom`], so the sub-run keeps its font metrics and
    /// drawn border box without expanding line ascent/descent across any lines it spans.
    ///
    /// Sub-runs split at `glyph.starts_run` (any change in run properties, `RunRecord` such as
    /// `w:noProof`, revision IDs such as `w:rsidR`, text buffers, or non-default East Asian
    /// leading/block splits), at transitions into or out of complex scripts when `!all_complex`,
    /// and at transitions into or out of `FontSide::EastAsian` when `split_east_asia` holds.
    fn mark_leading_whitespace_border_runs(
        &self,
        props: &RunProps,
        pieces: &mut [Piece],
        split_east_asia: Option<bool>,
    ) {
        if props
            .border
            .as_deref()
            .is_none_or(|b| b.vertical_room() <= Length::ZERO)
        {
            return;
        }
        let split_east_asia =
            split_east_asia.unwrap_or_else(|| self.shaper.has_non_default_east_asia(props));
        let all_complex = props.uses_complex_formatting();
        let faces = self.shaper.faces();
        let mut active: Option<(u8, bool)> = None;
        for piece in pieces {
            let Piece::Glyph(g) = piece else {
                if !is_border_transparent(piece) {
                    active = None;
                }
                continue;
            };
            if faces
                .get(g.face)
                .is_none_or(|f| f.border_room <= Length::ZERO)
            {
                active = None;
                continue;
            }
            let bucket = border_run_bucket(g, split_east_asia, all_complex);
            let visible = g.sizing == crate::text::LineSizing::ByFace
                && (!g.ch.is_whitespace() || g.space.is_fixed());
            let counts = match active {
                Some((prev_bucket, prev)) if !g.starts_run && prev_bucket == bucket => prev,
                _ => {
                    active = Some((bucket, visible));
                    visible
                }
            };
            if !counts && g.sizing == crate::text::LineSizing::ByFace {
                g.sizing = crate::text::LineSizing::ByFaceNoBorderRoom;
            }
        }
    }

    /// Attaches `(RunBorderIndex, horizontal_pad)` to every glyph whose face carries a character
    /// border (`Face::border_spec`). Fast-paths out with zero work when no run border is interned.
    fn attach_run_borders(&self, pieces: &mut [Piece]) {
        if !self.shaper.has_run_borders() {
            return;
        }
        let faces = self.shaper.faces();
        for piece in pieces {
            if let Piece::Glyph(g) = piece
                && let Some(id) = faces.get(g.face).and_then(|f| f.border_spec)
                && let Some(border) = self.shaper.run_border(id)
            {
                let pad = super::paragraph::box_corners::run_border_pad(&self.device, border);
                g.run_border = Some((id, pad));
            }
        }
    }

    /// Flushes any pending text at a `FORMDROPDOWN` entry boundary, recording where its glyphs
    /// start and appending [`Piece::DropDownEnd`] with their count at the end.
    fn measure_drop_down_mark(
        &mut self,
        mark: crate::body::DropDownMark,
        start: &mut Option<usize>,
        (pending, pieces): (&mut Option<Pending>, &mut Vec<Piece>),
    ) {
        self.measure_pending(pending.take(), pieces);
        match mark {
            crate::body::DropDownMark::Start => *start = Some(pieces.len()),
            crate::body::DropDownMark::End => {
                if let Some(begin) = start.take() {
                    let count = u16::try_from(pieces.len().saturating_sub(begin)).unwrap_or(0);
                    if count > 0 {
                        pieces.push(Piece::DropDownEnd(count));
                    }
                }
            }
        }
    }

    /// Returns the run properties for `content`, overriding `field_rtl` for a computed `PAGE` or
    /// `NUMPAGES` field inside a header or footer to inherit the preceding text piece's run
    /// direction (or `para_bidi` when no text piece precedes it).
    fn page_field_props<'a>(
        content: &Content,
        (props, para_bidi): (&'a RunProps, bool),
        pieces: &[Piece],
        in_header_or_footer: bool,
    ) -> std::borrow::Cow<'a, RunProps> {
        if !in_header_or_footer
            || !matches!(content, Content::PageNumber | Content::PageCount)
            || props.field_rtl.is_none()
        {
            return std::borrow::Cow::Borrowed(props);
        }
        let prev_rtl = pieces
            .iter()
            .rev()
            .find_map(crate::lines::run_rtl)
            .unwrap_or(para_bidi);
        std::borrow::Cow::Owned(RunProps {
            field_rtl: Some(prev_rtl),
            ..props.clone()
        })
    }

    /// Ends the text that waits for the next run before a content that is not text, and measures
    /// the content. A bookmark's start ends nothing on a target that measures the text on both
    /// sides of it as one.
    fn measure_other(
        &mut self,
        content: &Content,
        (props, para_bidi): (&RunProps, bool),
        (pending, pieces, page_fields): (
            &mut Option<Pending>,
            &mut Vec<Piece>,
            &mut Vec<std::ops::Range<usize>>,
        ),
    ) {
        if decisions::ends_text(&self.context.quirks, content) {
            self.measure_pending(pending.take(), pieces);
            self.shaper.reset_sticky_ea_fallback();
        }
        let in_header_or_footer = self.story.as_ref().is_some_and(|story| {
            matches!(
                story.kind,
                super::StoryKind::Header { .. } | super::StoryKind::Footer { .. }
            ) || story.numbers.fit_page.is_some()
        });
        let content_props =
            Self::page_field_props(content, (props, para_bidi), pieces, in_header_or_footer);
        let before = pieces.len();
        self.measure_content(content, &content_props, pieces);
        if matches!(content, Content::PageNumber | Content::PageCount) && pieces.len() > before {
            if let Some(slice) = pieces.get_mut(before..) {
                for piece in slice {
                    if let Piece::Glyph(glyph) = piece
                        && glyph.ch == ' '
                        && glyph.space == SpaceKind::Free
                    {
                        glyph.space = SpaceKind::Fixed;
                    }
                }
            }
            if in_header_or_footer {
                page_fields.push(before..pieces.len());
            }
        }
    }

    /// Resolves how spaces in this document are balanced under [`decisions::space_balance`].
    fn space_balance_mode(&self) -> decisions::SpaceBalance {
        decisions::space_balance(
            &self.context.quirks,
            self.settings,
            self.shaper
                .east_asian_default_kind(self.styles.default_run()),
            self.styles.default_run().font_east_asia.is_some(),
            self.east_asian_text == super::BodyEastAsian::Present,
            (self.shaper.balances_spaces(), self.uses_width_share_mode()),
        )
    }

    /// Gives the spaces of a paragraph's `pieces` their balanced advance when the document's
    /// settings say so: every plain space when `all_spaces` (non-Korean East Asian
    /// `w:wordWrap w:val="0"` with `w:balanceSingleByteDoubleByteWidth`), balanced spaces under
    /// `w:balanceSingleByteDoubleByteWidth` with East Asian document defaults, and otherwise
    /// those that [`spaces_beside_east_asian`] finds when `w:useFELayout` is also set.
    fn balance_spaces(
        &self,
        pieces: &mut [Piece],
        all_spaces: bool,
        page_fields: &[std::ops::Range<usize>],
        equations: &[(usize, usize)],
    ) {
        if all_spaces {
            self.balance_all_plain_spaces(pieces);
            return;
        }
        match self.space_balance_mode() {
            decisions::SpaceBalance::None => {}
            decisions::SpaceBalance::ConsecutiveAndLeading { width_share_mode } => {
                Self::apply_balanced_spaces(pieces, page_fields, equations, |glyph, between_ea| {
                    let mark_unwidened = !width_share_mode || between_ea;
                    self.shaper.balance_space_width(glyph, true, mark_unwidened);
                });
            }
            decisions::SpaceBalance::PreMode15Native => {
                Self::apply_balanced_spaces(pieces, page_fields, equations, |glyph, _| {
                    self.shaper.balance_native_east_asian_space(glyph);
                });
            }
            decisions::SpaceBalance::BesideEastAsian => {
                for at in spaces_beside_east_asian(pieces) {
                    if let Some(Piece::Glyph(glyph)) = pieces.get_mut(at) {
                        self.shaper.balance_space(glyph);
                    }
                }
            }
        }
    }

    /// Applies `balance` to every glyph selected by [`balanced_spaces_with_fields`].
    fn apply_balanced_spaces(
        pieces: &mut [Piece],
        page_fields: &[std::ops::Range<usize>],
        equations: &[(usize, usize)],
        balance: impl Fn(&mut crate::text::Glyph, bool),
    ) {
        for entry in balanced_spaces_with_fields(pieces, page_fields, equations) {
            if let Some(Piece::Glyph(glyph)) = pieces.get_mut(entry.index) {
                balance(glyph, entry.between_east_asian);
            }
        }
    }

    /// Balances every plain space in `pieces` (used under non-Korean `w:wordWrap w:val="0"`).
    fn balance_all_plain_spaces(&self, pieces: &mut [Piece]) {
        for piece in pieces {
            if let Piece::Glyph(glyph) = piece
                && !glyph.part
                && glyph.ch == ' '
                && glyph.space == SpaceKind::Free
            {
                self.shaper.balance_space(glyph);
            }
        }
    }

    /// Whether any run in `blocks` (paragraphs or table cells) holds an East Asian character and
    /// does not override `w:eastAsia` to a non-East-Asian family.
    pub(super) fn blocks_have_east_asian_text(&self, blocks: &[crate::body::Block]) -> bool {
        blocks.iter().any(|block| match block {
            crate::body::Block::Paragraph(paragraph) => {
                self.paragraph_has_east_asian_text(paragraph)
            }
            crate::body::Block::Table(table) => table.rows.iter().any(|row| {
                row.cells
                    .iter()
                    .any(|cell| self.blocks_have_east_asian_text(&cell.blocks))
            }),
        })
    }

    /// Whether any run in `paragraph` holds an East Asian character without overriding
    /// `w:eastAsia` to a non-East-Asian family.
    fn paragraph_has_east_asian_text(&self, paragraph: &Paragraph) -> bool {
        paragraph.runs.iter().any(|run| {
            let has_ea_char = run.content.iter().any(|content| match content {
                Content::Text(text) => text
                    .chars()
                    .any(|ch| CharacterClass::EastAsianFont.contains(ch)),
                _ => false,
            });
            if !has_ea_char {
                return false;
            }
            run.props.font_east_asia.is_none() || self.shaper.run_has_east_asian_font(&run.props)
        })
    }

    /// Measures text that waits for the runs after it, and marks the first glyph of each run in
    /// it.
    fn measure_pending(&mut self, pending: Option<Pending>, pieces: &mut Vec<Piece>) {
        let Some(Pending {
            mut props,
            text,
            starts,
            joins,
            buffer_starts,
            classes,
            runs,
            starts_at_run_head,
            in_run_start,
            ..
        }) = pending
        else {
            return;
        };
        let start = pieces.len();
        let is_fit_text = props.fit_text.is_some_and(|ft| ft.width > Length::ZERO);
        if is_fit_text {
            props.spacing = None;
            props.scale = None;
        }
        let needs_offsets = starts
            .iter()
            .chain(&buffer_starts)
            .chain(&joins)
            .any(|&at| at > 0)
            || runs.iter().any(|&(at, _)| at > 0)
            || classes.iter().any(|&(at, _)| at > 0);
        let char_offsets = if needs_offsets {
            self.measure_text_with_offsets(&text, &props, pieces)
        } else {
            self.measure_text(&text, &props, pieces);
            Vec::new()
        };
        let offsets = ByteToGlyph::new(start, &text, char_offsets);
        let mut firsts = Vec::with_capacity(1 + starts.len());
        firsts.push(start);
        for &at in &starts {
            firsts.push(offsets.at(at));
        }
        let buffer_firsts: Vec<usize> = buffer_starts.iter().map(|&at| offsets.at(at)).collect();
        let join_firsts: Vec<usize> = joins.iter().map(|&at| offsets.at(at)).collect();
        let run_firsts: Vec<(usize, u32)> = runs
            .iter()
            .map(|&(at, run)| (offsets.at(at), run))
            .collect();
        let classes: Vec<(usize, Option<BidiLanguageClass>)> = classes
            .into_iter()
            .map(|(at, class)| (offsets.at(at), class))
            .collect();
        self.correct_italics_at_joins(pieces, &join_firsts);
        if !is_fit_text {
            self.keep_hyphen_run(&props, (start, pieces.len()));
        }
        // Each run of the joined text has the class of its own bidi language. A number that
        // Word computes keeps the class that the reader of fields gives it.
        if props.field_rtl.is_none() {
            set_classes(pieces, &classes);
        }
        let split_east_asia = self.shaper.has_non_default_east_asia(&props);
        if split_east_asia {
            add_east_asian_leading_splits(pieces, &mut firsts, starts_at_run_head);
            add_east_asian_block_splits(pieces, start, &mut firsts);
        }
        mark_glyphs(pieces, &firsts, |glyph| {
            glyph.starts_run = true;
        });
        if let Some(slice) = pieces.get_mut(start..) {
            self.mark_own_no_break_spaces(slice, in_run_start);
            self.mark_leading_whitespace_border_runs(&props, slice, Some(split_east_asia));
        }
        name_joined_runs(pieces, &run_firsts);
        mark_glyphs(pieces, &buffer_firsts, |glyph| {
            glyph.place.starts_buffer = true;
        });
        // Word counts the pieces of the text from the start of each text object: from a run
        // whose properties or revision IDs differ from the run before, from a run that starts a
        // text buffer, and from a preceding `w:tab` (offset 1) when text immediately follows it
        // with matching properties, revision IDs, and run record in the same text buffer. The
        // count goes through a run that continues the text object of the run before it.
        self.assign_run_places(
            pieces,
            (start, &firsts),
            in_run_start,
            props.uses_complex_formatting(),
        );
    }

    /// Marks every no-break space (`U+00A0`) in `slice` that does not continue a non-East-Asian
    /// text object in the same face (at the start of a text object without a preceding matching
    /// tab, after an East Asian glyph, or after a face change) with `own_no_break_space = true`,
    /// restoring its own glyph advance under East Asian run defaults.
    fn mark_own_no_break_spaces(&self, slice: &mut [Piece], in_run_start: u32) {
        let mut prev_latin_face: Option<Option<FaceIndex>> = (in_run_start > 0).then_some(None);
        for (index, piece) in slice.iter_mut().enumerate() {
            let Piece::Glyph(glyph) = piece else {
                prev_latin_face = None;
                continue;
            };
            if index > 0 && glyph.starts_run {
                prev_latin_face = None;
            }
            if glyph.ch == '\u{00A0}' {
                let continues_latin = match prev_latin_face {
                    Some(None) => true,
                    Some(Some(face)) => face == glyph.face,
                    None => false,
                };
                if continues_latin {
                    prev_latin_face = Some(Some(glyph.face));
                } else {
                    glyph.no_break_space_width = crate::text::NoBreakSpaceWidth::OwnGlyph;
                    prev_latin_face = None;
                    if self.shaper.keeps_own_no_break_space_width(glyph) {
                        self.shaper.restore_own_space_width(glyph);
                    }
                }
            } else if glyph.side != crate::text::FontSide::EastAsian {
                prev_latin_face = Some(Some(glyph.face));
            } else {
                prev_latin_face = None;
            }
        }
    }

    /// Assigns `in_run` and `in_side` UTF-16 offsets to each measured glyph from `start`.
    /// `in_run` resets at every run/buffer start in `firsts` (governing 512-char chunks), while
    /// `in_side` also resets on font-side changes and non-Latin-1 emoji under
    /// `FontSideChange::StartsObject` (governing mode-15 256-char sub-pieces).
    fn assign_run_places(
        &self,
        pieces: &mut [Piece],
        (start, firsts): (usize, &[usize]),
        in_run_start: u32,
        all_complex: bool,
    ) {
        let mut in_run = in_run_start;
        let mut in_side = in_run_start;
        let mut side_state = SideSpanState::new(&self.device);
        for (index, piece) in pieces.iter_mut().enumerate().skip(start) {
            if index > start && firsts.contains(&index) {
                in_run = 0;
                in_side = 0;
                side_state.reset();
            }
            let length = utf16_length(piece);
            if let Piece::Glyph(glyph) = piece {
                if side_state.step(glyph, all_complex) {
                    in_side = 0;
                }
                glyph.place.in_run = in_run;
                glyph.place.in_side = in_side;
            }
            in_run += length;
            in_side += length;
        }
    }

    /// Keeps the measured text of the pieces from `start` to `end` among the texts whose words may
    /// take automatic hyphenation points, with the hyphen of its properties, when a paragraph
    /// that hyphenates is measured, the target hyphenates the text's language and the options
    /// hold its patterns.
    fn keep_hyphen_run(&mut self, props: &RunProps, (start, end): (usize, usize)) {
        if self.hyphen_runs.is_none() || start == end {
            return;
        }
        let Some(language) = props
            .lang
            .as_deref()
            .and_then(|tag| {
                decisions::hyphenation_language(
                    &self.context.quirks,
                    self.context.proofing_languages,
                    tag,
                )
            })
            .filter(|&language| self.context.hyphenation_patterns.has(language))
        else {
            return;
        };
        // The hyphen is a hyphen-minus of the run, in the face and on the font side that the run
        // gives that character.
        let mut hyphen = Vec::new();
        self.shaper.measure(props, "-", &mut hyphen);
        if let (Some(&hyphen), Some(runs)) = (hyphen.first(), self.hyphen_runs.as_mut()) {
            runs.push(HyphenRun {
                start,
                end,
                language,
                hyphen,
            });
        }
    }

    /// The rule of a note separator, `width` long, in the face of its run.
    fn measure_rule(&mut self, width: Length, props: &RunProps, pieces: &mut Vec<Piece>) {
        pieces.extend(
            self.shaper
                .face(props, true)
                .map(|face| Piece::Rule { face, width }),
        );
    }

    /// Whether an inline object's run (`props`) draws an underline below the object. Word keeps
    /// room below the baseline for it when the object is alone on its line and taller than its
    /// font line (`UnderlinedObjectRoom`).
    fn object_underlined(&mut self, props: &RunProps) -> bool {
        self.shaper
            .face(props, true)
            .and_then(|index| self.shaper.faces().get(index))
            .is_some_and(|face| face.lines.under != Underline::None)
    }

    /// The unshifted face of an inline object's run (`props`), used to size the line and scale
    /// multiple spacing on targets with `ObjectLineMultiple::ObjectRun` from compatibility mode
    /// 15. Vertical position (`w:position`) is cleared because `Piece::Object::raised` carries it
    /// separately.
    fn object_run_face(&mut self, props: &RunProps) -> Option<FaceIndex> {
        if props.position.is_some() {
            let unshifted = RunProps {
                position: None,
                ..props.clone()
            };
            self.shaper.face(&unshifted, true)
        } else {
            self.shaper.face(props, true)
        }
    }

    /// Measures an inline object of `width` and `height` that shows `picture`, with the room
    /// that the target gives its height on its line, raised or lowered with its run (`props`).
    fn measure_object(
        &mut self,
        (width, height): (Length, Length),
        (picture, extent): (Option<&Picture>, Option<Length>),
        props: &RunProps,
        pieces: &mut Vec<Piece>,
    ) {
        // In the frame of a turned cell a picture that stays upright on the page takes its
        // height along the line and its width across it.
        let upright = match self.column.within {
            Within::TurnedFrame(..) => decisions::upright_picture(&self.context.quirks, picture),
            Within::Page | Within::Cell(..) => None,
        };
        let (width, height, extent) = if upright.flatten().is_some() {
            (height, width, extent.map(|_| width))
        } else {
            (width, height, extent)
        };
        let picture = picture.map(|picture| {
            self.output.pictures.push(picture.clone());
            self.output.pictures.len() - 1
        });
        let underlined = self.object_underlined(props);
        let run_face = self.object_run_face(props);
        pieces.push(Piece::Object {
            width,
            height: self.device.inline_room_height(height, extent),
            raised: props.position.unwrap_or(Length::ZERO),
            picture,
            drawing: None,
            underlined,
            run_face,
            joins_before: false,
            label: false,
        });
    }

    /// Measures an inline drawing, with the room that the target gives its height on its line,
    /// raised or lowered with its run (`props`).
    fn measure_drawing(
        &mut self,
        drawing: &Rc<InlineDrawing>,
        props: &RunProps,
        pieces: &mut Vec<Piece>,
    ) {
        // A horizontal rule takes its room and its width from its paragraph, or on a target
        // that draws it as the shape that its style writes, is that shape.
        let sized = match drawing.rule {
            None => None,
            Some(rule) => match decisions::rule_on_own_line(&self.context.quirks, || {
                self.sized_rule(drawing, rule)
            }) {
                // A rule with a share gives the cell whose content a table measures no width.
                Some(None) => return,
                Some(sized) => sized,
                None => Some(Rc::new(InlineDrawing {
                    rule: None,
                    ..(**drawing).clone()
                })),
            },
        };
        let drawing = sized.as_ref().unwrap_or(drawing);
        let index = self.output.add_drawing(Rc::clone(drawing));
        // An outlined VML shape can take the room of its outline instead of its size.
        let (width, height) = self
            .outline_room(drawing)
            .unwrap_or((drawing.width, drawing.height));
        let underlined = self.object_underlined(props);
        let run_face = self.object_run_face(props);
        pieces.push(Piece::Object {
            width,
            height: self.device.inline_room_height(height, drawing.extent),
            raised: props.position.unwrap_or(Length::ZERO),
            picture: None,
            drawing: Some(index),
            underlined,
            run_face,
            joins_before: drawing.drops && drawing.shape.parts.is_empty(),
            label: false,
        });
    }

    /// The piece that a page or column break of the run `props` becomes in a header or footer
    /// outside table cells, where the target starts no page or column at it
    /// ([`super::decisions::header_footer_break`]); `None` elsewhere.
    fn header_footer_break(&mut self, props: &RunProps) -> Option<Piece> {
        if self.column.cell.is_some() || !self.is_header_or_footer_story() {
            return None;
        }
        let direction = self.measured.direction;
        let context = self.context;
        decisions::header_footer_break(&context.quirks, || self.mark_face_of(props, direction))
    }

    fn measure_content(&mut self, content: &Content, props: &RunProps, pieces: &mut Vec<Piece>) {
        match content {
            Content::Text(text) => self.measure_text(text, props, pieces),
            Content::Tab => pieces.push(Piece::Tab(self.shaper.face(props, true))),
            Content::PositionTab { kind, leader } => {
                let stop = self.position_stop(*kind, *leader);
                pieces.push(Piece::PositionTab(self.shaper.face(props, true), stop));
            }
            Content::Separator => self.measure_rule(self.separator_rule_width(), props, pieces),
            Content::ContinuationSeparator => {
                self.measure_rule(self.continuation_rule_width(), props, pieces);
            }
            Content::LineBreak => {
                let face = self.mark_face_of(props, self.measured.direction);
                pieces.push(Piece::LineBreak(face));
            }
            Content::ClearingBreak => {
                let face = self.mark_face_of(props, self.measured.direction);
                pieces.push(Piece::LineBreak(face));
                pieces.push(Piece::Clear);
            }
            Content::PageBreak => {
                let piece = self.header_footer_break(props);
                pieces.push(piece.unwrap_or(Piece::PageBreak));
            }
            Content::ColumnBreak => {
                if let Some(piece) = self.header_footer_break(props) {
                    pieces.push(piece);
                } else {
                    // The run of a column break sizes the line that the break ends.
                    if self.settings.mode_rules.column_break_line_has_height() {
                        pieces.extend(self.shaper.face(props, true).map(Piece::Strut));
                    }
                    pieces.push(Piece::ColumnBreak);
                }
            }
            Content::PageNumber
            | Content::PageCount
            | Content::Date(_)
            | Content::DocProperty(_)
            | Content::FileName(_)
            | Content::StyleRef(_)
            | Content::PageRef(_)
            | Content::NumberRef(_)
            | Content::If(_) => {
                // The value is a field result, which starts a text object.
                let text = self.field_text(content);
                if matches!(content, Content::StyleRef(_)) && text.contains(['\t', '\n']) {
                    self.measure_style_ref(&text, props, pieces);
                } else {
                    self.measure_pending(Some(Pending::alone(props, text)), pieces);
                }
            }
            Content::Object {
                width,
                height,
                picture,
                extent,
            } => self.measure_object(
                (*width, *height),
                (picture.as_deref(), *extent),
                props,
                pieces,
            ),
            Content::Drawing(drawing) => self.measure_drawing(drawing, props, pieces),
            Content::Advance(by) => pieces.push(Piece::Advance(*by)),
            Content::FootnoteReference(_, _)
            | Content::FootnoteMark
            | Content::EndnoteReference(_, _)
            | Content::EndnoteMark => self.measure_note_content(content, props, pieces),
            Content::CheckBox(check_box) => self.measure_check_box(*check_box, props, pieces),
            Content::CommentMark => pieces.extend(self.shaper.face(props, true).map(Piece::Strut)),
            Content::CommentAnchor(id) => {
                pieces.extend(self.comment_markup.index(id).map(Piece::Comment));
            }
            // `floating` places a floating drawing, and `measure` the marks of equations.
            Content::Floating(_)
            | Content::Stack(_)
            | Content::Grown(_)
            | Content::Radical(_)
            | Content::Accent(_)
            | Content::Matrix(_)
            | Content::MathBar(_)
            | Content::MathSlash(_)
            | Content::MathLimit(_)
            | Content::MathNary(_)
            | Content::GroupChr(_)
            | Content::MathBox(_)
            | Content::Scripts(_)
            | Content::Ruby(_)
            | Content::Bookmark(_)
            | Content::FieldMark
            | Content::HyperlinkEdge
            | Content::ControlEdge
            | Content::RemovedEdge
            | Content::FieldBegin
            | Content::FieldLock
            | Content::DropDown(_)
            | Content::DropDownMark(_)
            | Content::FieldCode(_)
            | Content::FieldSeparate
            | Content::FieldEnd => {}
        }
    }

    /// Measures an auto-numbered note label (ignoring run character spacing, which Word does not
    /// apply to auto-numbered footnote marks) and returns how many pieces were pushed.
    fn measure_note_label(
        &mut self,
        label: NoteLabel,
        props: &RunProps,
        clear_spacing: bool,
        pieces: &mut Vec<Piece>,
    ) -> u16 {
        let before = pieces.len();
        let text = Content::Text(label.to_string());
        if clear_spacing && props.spacing.is_some() {
            let mut plain = props.clone();
            plain.spacing = None;
            self.measure_content(&text, &plain, pieces);
        } else {
            self.measure_content(&text, props, pieces);
        }
        u16::try_from(pieces.len().saturating_sub(before)).unwrap_or(0)
    }

    /// Measures a footnote or endnote reference or mark into `pieces`.
    fn measure_note_content(
        &mut self,
        content: &Content,
        props: &RunProps,
        pieces: &mut Vec<Piece>,
    ) {
        match content {
            Content::FootnoteReference(id, mark) => {
                let number = self.note_number(*id, *mark);
                let count = if *mark == NoteMark::Number {
                    let label = self.note_label(number);
                    self.measure_note_label(label, props, true, pieces)
                } else {
                    0
                };
                pieces.push(Piece::Note(number, count));
            }
            Content::FootnoteMark => {
                let label = self.footnote_label().unwrap_or(NoteLabel::FIRST);
                let count = self.measure_note_label(label, props, true, pieces);
                pieces.push(Piece::NoteMarkEnd(count));
            }
            Content::EndnoteReference(id, mark) => {
                let label = self.endnote_label(Some((*id, *mark)));
                if *mark == NoteMark::Number {
                    let count = self.measure_note_label(label, props, false, pieces);
                    if count > 0 {
                        pieces.push(Piece::Endnote(count));
                    }
                }
            }
            Content::EndnoteMark => {
                let label = self.endnote_label(None);
                let count = self.measure_note_label(label, props, false, pieces);
                pieces.push(Piece::EndnoteMarkEnd(count));
            }
            _ => {}
        }
    }

    /// The width of the separator's rule: 2 inches, and no wider than the column that the
    /// footnotes stand in where each footnote stands in the column of its reference.
    fn separator_rule_width(&self) -> Length {
        if self.settings.mode_rules.notes_in_reference_column() {
            params::NOTE_SEPARATOR_WIDTH.min(self.column.width)
        } else {
            params::NOTE_SEPARATOR_WIDTH
        }
    }

    /// The width of the rule above the rest of the notes: as wide as the column below the
    /// compatibility mode of Word 2013, and above endnotes that go on in every mode.
    fn continuation_rule_width(&self) -> Length {
        let endnotes = self
            .story
            .as_ref()
            .is_some_and(|story| story.kind == super::StoryKind::EndnoteContinuation);
        if self.settings.mode_rules.shortens_continuation_rule() && !endnotes {
            params::NOTE_SEPARATOR_WIDTH
        } else {
            self.column.width
        }
    }

    /// Measures text and joins its first glyph to the preceding glyph when no piece separates them.
    fn measure_text(&mut self, text: &str, props: &RunProps, pieces: &mut Vec<Piece>) {
        let mut glyphs = Vec::new();
        self.shaper.measure(props, text, &mut glyphs);
        self.push_measured_glyphs(glyphs, crate::text::KernRun::of(props), pieces);
    }

    /// Measures text into `pieces` and returns, for each character index `0..=chars.len()`,
    /// the number of glyphs emitted before that character.
    fn measure_text_with_offsets(
        &mut self,
        text: &str,
        props: &RunProps,
        pieces: &mut Vec<Piece>,
    ) -> Vec<usize> {
        let mut glyphs = Vec::new();
        let offsets = self
            .shaper
            .measure_with_char_offsets(props, text, &mut glyphs);
        self.push_measured_glyphs(glyphs, crate::text::KernRun::of(props), pieces);
        offsets
    }

    /// Appends shaped glyphs into `pieces`, joining a leading variation selector and kerning
    /// across the boundary with the preceding glyph.
    fn push_measured_glyphs(
        &mut self,
        glyphs: Vec<crate::text::Glyph>,
        kern_run: crate::text::KernRun,
        pieces: &mut Vec<Piece>,
    ) {
        // A variation selector that opens its run joins the character before it in the
        // paragraph, where there is one: it takes no room and draws nothing, and its face
        // sizes the line.
        // quirk: InvisibleCharacters::OperatorsDrawnSelectorsJoined (src/quirks.rs)
        let joined = glyphs
            .first()
            .filter(|first| {
                crate::text::is_selector(first)
                    && pieces.iter().any(|piece| matches!(piece, Piece::Glyph(_)))
            })
            .map(|first| Piece::Strut(first.face));
        let mut glyphs: Vec<_> = glyphs
            .into_iter()
            .skip(usize::from(joined.is_some()))
            .collect();
        let before = pieces
            .iter_mut()
            .enumerate()
            .rev()
            .find(|(_, piece)| !matches!(piece, Piece::Glyph(g) if g.part));
        if let (Some((left_idx, Piece::Glyph(left))), Some(right)) = (before, glyphs.first_mut()) {
            let runs = self
                .last_kern_run
                .filter(|&(idx, _)| idx == left_idx)
                .map(|(_, prev)| (prev, kern_run));
            self.shaper.kern_across(left, right, runs);
            self.shaper.correct_italic(left, right);
        }
        pieces.extend(joined);
        pieces.extend(glyphs.into_iter().map(Piece::Glyph));
        self.last_kern_run = pieces
            .iter()
            .enumerate()
            .rev()
            .find(|(_, piece)| matches!(piece, Piece::Glyph(g) if !g.part))
            .map(|(idx, _)| (idx, kern_run));
    }

    /// Gives the glyph before each of `firsts`, the first glyphs of runs measured in one text
    /// with the run before them, the italic correction that the shaper leaves out inside a run.
    fn correct_italics_at_joins(&self, pieces: &mut [Piece], firsts: &[usize]) {
        for &first in firsts {
            let Some((before, after)) = pieces.split_at_mut_checked(first) else {
                continue;
            };
            let left = before
                .iter_mut()
                .rev()
                .find(|piece| !matches!(piece, Piece::Glyph(g) if g.part));
            if let (Some(Piece::Glyph(left)), Some(Piece::Glyph(right))) = (left, after.first()) {
                self.shaper.correct_italic_at_join(left, right);
            }
        }
    }

    /// Measures the box of a check box form field. It takes the run's face, at the box's own
    /// size when it has one, and is as wide as the face's single line.
    fn measure_check_box(
        &mut self,
        check_box: crate::body::CheckBox,
        props: &RunProps,
        pieces: &mut Vec<Piece>,
    ) {
        let mut props = props.clone();
        if check_box.size.is_some() {
            props.size = check_box.size;
        }
        if let Some(face) = self.shaper.face(&props, true) {
            let width = self
                .shaper
                .faces()
                .get(face)
                .map_or(Length::ZERO, crate::text::Face::line_height);
            pieces.push(Piece::CheckBox { face, width });
        }
    }

    /// Measures the text of a `STYLEREF` field that holds tabs or line breaks, as the tabs and
    /// line breaks of the paragraph that it shows: each stretch between them starts a text
    /// object, a tab goes to the next stop and a line break starts a new line.
    fn measure_style_ref(&mut self, text: &str, props: &RunProps, pieces: &mut Vec<Piece>) {
        let mut rest = text;
        loop {
            let end = rest.find(['\t', '\n']).unwrap_or(rest.len());
            if end > 0 {
                let stretch = Pending::alone(props, rest[..end].to_owned());
                self.measure_pending(Some(stretch), pieces);
            }
            match rest[end..].chars().next() {
                Some('\t') => pieces.push(Piece::Tab(self.shaper.face(props, true))),
                Some('\n') => {
                    let face = self.mark_face_of(props, self.measured.direction);
                    pieces.push(Piece::LineBreak(face));
                }
                _ => break,
            }
            rest = &rest[end + 1..];
        }
    }

    /// The text of a `PAGE` or `NUMPAGES` field. In the body, a page count is the count of an
    /// earlier pass, or else the page number so far.
    fn page_text(&self, content: &Content) -> String {
        let (number, count) = self.story_pages().unwrap_or_else(|| {
            let number = self.page_number(self.output.pages.len());
            (number, self.context.earlier.page_count.unwrap_or(number))
        });
        if *content == Content::PageNumber {
            self.chapter_prefix().unwrap_or_default() + &self.section.page_number(number)
        } else {
            count.to_string()
        }
    }

    /// The properties of `run` over `base_run`, the properties of its paragraph.
    fn run_props(&self, run: &Run, base_run: &RunProps) -> RunProps {
        let mut props = if let Some((style, direct)) = self.error_format(run) {
            // Word prints a field's error text in the whole format of the field's code run, with
            // its bold turned the other way.
            let mut props = base_run.clone();
            if let Some(style) = style {
                self.styles.apply_character(&mut props, style);
            }
            props.apply(direct);
            props.bold = Some(!props.bold.unwrap_or(false));
            props.bold_cs = Some(!props.bold_cs.unwrap_or(false));
            props
        } else {
            crate::cascade::run(self.styles, &self.context.quirks, run, base_run)
        };
        props.math_script = props
            .math_script
            .map(|script| script.at_paragraph_size(base_run.drawn_half_points()));
        props
    }

    /// The character style and the direct properties of the format that `run` takes when it
    /// shows the error text of a page or `REF` field whose bookmark is missing: those of the
    /// field's code run, or the run's own where the field has none, as a simple field.
    fn error_format<'r>(&self, run: &'r Run) -> Option<(&'r Option<String>, &'r RunProps)> {
        run.content.iter().find_map(|content| {
            let code = match content {
                Content::PageRef(field) => field.code.as_ref(),
                Content::NumberRef(field) => field.code.as_ref(),
                _ => return None,
            };
            let text = self.field_text(content);
            (text == MISSING_BOOKMARK || text == MISSING_REFERENCE)
                .then(|| code.map_or((&run.style, &run.props), |code| (&code.style, &code.props)))
        })
    }

    /// The text of a field that layout computes.
    pub(super) fn field_text(&self, content: &Content) -> String {
        match content {
            // A date shows the time of layout when the caller gives one, and else its stored
            // result.
            Content::Date(field) => self
                .context
                .now
                .map_or_else(|| field.stored.clone(), |now| now.write(&field.picture)),
            // A document property shows its text, or its date as the target writes it with the
            // field's picture, and else the stored result.
            // The built-in time of the last save is the time when Word printed, since it saves
            // the document as it makes the PDF.
            Content::DocProperty(field) if field.name.eq_ignore_ascii_case("LastSavedTime") => {
                let picture = field.picture.clone().unwrap_or_else(|| {
                    format!(
                        "{} {}",
                        crate::dates::DATE_PICTURE,
                        crate::dates::TIME_PICTURE
                    )
                });
                self.context
                    .now
                    .map_or_else(|| field.stored.clone(), |now| now.write(&picture))
            }
            Content::DocProperty(field) => {
                match (self.context.properties.get(&field.name), &field.picture) {
                    (Some(Property::Text(text)), None) => text.clone(),
                    (Some(Property::Date(date)), picture) => decisions::property_date(
                        &self.context.quirks,
                        self.context.zone_minutes,
                        *date,
                        picture.as_deref(),
                    )
                    .unwrap_or_else(|| field.stored.clone()),
                    // Word reads a text value as a date for a picture.
                    (Some(Property::Text(text)), Some(picture)) => {
                        crate::dates::DateTime::parse_text(text)
                            .map_or_else(|| field.stored.clone(), |date| date.write(picture))
                    }
                    _ => field.stored.clone(),
                }
            }
            // A file name shows the name that the caller gives without its extension, in the
            // case of the field's format switch, and else the stored result.
            Content::FileName(field) => self.context.file_name.map_or_else(
                || field.stored.clone(),
                |name| field.case.apply(without_extension(name)),
            ),
            Content::StyleRef(field) => self.style_ref_text(field),
            // A page reference shows the page of its bookmark in an earlier pass, or Word's
            // error text when the document has no such bookmark. A first pass, which knows no
            // pages yet, shows the stored result.
            Content::PageRef(field) => match &self.context.earlier.bookmarks {
                Some(pages) => pages
                    .get(&field.bookmark)
                    .cloned()
                    .unwrap_or_else(|| MISSING_BOOKMARK.to_owned()),
                None => field.stored.clone(),
            },
            Content::NumberRef(field) => self.number_ref_text(field),
            Content::If(field) => self.if_text(field),
            Content::PageNumber | Content::PageCount => self.page_text(content),
            _ => String::new(),
        }
    }

    /// Existing unnumbered bookmarks have number zero; missing bookmarks show an error. A field
    /// of text shows its stored result where its bookmark exists.
    /// A first pass retains the stored result until it has found the bookmarks, and so do the
    /// passes that find the pages of the bookmarks for `PAGEREF` fields.
    fn number_ref_text(&self, field: &NumberRef) -> String {
        let earlier = &self.context.earlier;
        let Some(bookmarks) = earlier
            .bookmarks
            .as_ref()
            .filter(|_| !earlier.stored_number_refs)
        else {
            return field.stored.clone();
        };
        if !bookmarks.contains_key(&field.bookmark) {
            return MISSING_REFERENCE.to_owned();
        }
        let Some(kind) = field.kind else {
            return field.stored.clone();
        };
        self.context
            .earlier
            .bookmark_numbers
            .get(&field.bookmark)
            .map_or_else(
                || "0".to_owned(),
                |number| {
                    number
                        .reference(kind, self.number_context.as_ref())
                        .unwrap_or_else(|| field.stored.clone())
                },
            )
    }
}

/// The run properties of a paragraph mark: the paragraph's, then the mark's character style
/// (`w:rStyle` in `w:pPr/w:rPr`), then the mark's own.
pub(crate) fn mark_run_props(
    styles: &crate::styles::Styles,
    run: &RunProps,
    props: &ParaProps,
) -> RunProps {
    crate::cascade::character(styles, run, props.mark_style.as_deref(), &props.mark)
}

/// The run properties of the space of a space list-label suffix (`<w:suff w:val="space"/>`)
/// after a label with `props`: the label's, with Arial for every slot, in which Word draws it.
/// Shared between layout and staged font discovery.
pub(crate) fn label_space_props(props: &RunProps) -> RunProps {
    let arial = crate::props::FontRef::Name("Arial".to_owned());
    RunProps {
        font_ascii: Some(arial.clone()),
        font_hansi: Some(arial.clone()),
        font_east_asia: Some(Box::new(arial.clone())),
        font_cs: Some(Box::new(arial)),
        ..props.clone()
    }
}

/// The run properties of a list label: the paragraph mark's without its underline, with the
/// level's own (`Label::run`) on top and pair kerning turned off (Word never kerns list labels).
/// Shared between layout and staged font discovery.
pub(crate) fn list_label_props(
    shaper: &crate::text::Shaper<'_>,
    label: &Label,
    mark: &RunProps,
    right_to_left: bool,
) -> RunProps {
    let mut props = RunProps {
        underline: None,
        rtl: None,
        ..mark.clone()
    };
    props.apply(&label.run);
    props.kern = None;
    if shaper.names_symbol_font(&props) {
        symbol_label_style(&mut props, &label.run);
    } else if right_to_left {
        props.rtl = Some(true);
    }
    props
}

/// The style of a list label in a symbol font, whose properties `props` join the paragraph
/// mark's and the level's (`level`): bold and italic only where the level's own run properties
/// give them, so that the mark's bold and italic, such as an italic mark's, which would slant
/// a bullet of Symbol, do not reach it.
fn symbol_label_style(props: &mut RunProps, level: &RunProps) {
    if level.bold.is_none() {
        props.bold = Some(false);
    }
    if level.italic.is_none() {
        props.italic = Some(false);
    }
}

/// Whether a paragraph has content that would show (ignoring run-level hiding, such as a
/// vanished text run) before its first page break.
fn paragraph_starts_with_hidden(paragraph: &Paragraph) -> bool {
    paragraph
        .runs
        .iter()
        .flat_map(|run| &run.content)
        .find_map(|content| match content {
            Content::PageBreak => Some(false),
            content if !super::paragraph::shows_nothing(content, false) => Some(true),
            _ => None,
        })
        .unwrap_or(false)
}

/// Moves the list label, the first `label` of a paragraph's `pieces`, after the page breaks
/// that start the paragraph's own pieces and that `breaks` puts before its first line, when
/// something other than page breaks follows them: the label goes on the paragraph's first line.
/// When the paragraph holds only page breaks (and no hidden content precedes the first break),
/// the label is dropped while the list counter keeps its step.
fn label_after_page_breaks(
    pieces: &mut Vec<Piece>,
    label: usize,
    breaks: LeadingBreaks,
    starts_with_hidden: bool,
) {
    let leading = pieces
        .get(label..)
        .unwrap_or_default()
        .iter()
        .take_while(|piece| matches!(piece, Piece::PageBreak))
        .count();
    let before = breaks.before_first_line(leading);
    if label == 0 || before == 0 {
        return;
    }
    if label + leading < pieces.len() {
        if let Some(lead) = pieces.get_mut(..label + before) {
            lead.rotate_right(before);
        }
    } else if !starts_with_hidden {
        pieces.drain(..label);
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use f_office_xml::{Document, Limits};

    use super::Pending;

    #[test]
    fn moves_a_list_label_after_the_page_breaks_that_start_its_paragraph() {
        use crate::lines::{LeadingBreaks, Piece};
        use crate::text::{FaceIndex, Glyph};
        let glyph = |ch| Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch));
        let moved = |mut pieces: Vec<Piece>, label, breaks, starts_with_hidden| {
            super::label_after_page_breaks(&mut pieces, label, breaks, starts_with_hidden);
            pieces
        };
        let label = [glyph('1'), Piece::Tab(None)];
        let (text, page) = (glyph('a'), Piece::PageBreak);
        let mut pieces = label.to_vec();
        pieces.extend([page, page, text]);
        // With all leading breaks before the first line, both go before the label, which then
        // starts the text's line; with the first only, the label starts the second break's line.
        let mut all = vec![page, page];
        all.extend(label);
        all.push(text);
        assert_eq!(moved(pieces.clone(), 2, LeadingBreaks::All, false), all);
        let mut first = vec![page];
        first.extend(label);
        first.extend([page, text]);
        assert_eq!(moved(pieces.clone(), 2, LeadingBreaks::First, false), first);
        assert_eq!(moved(pieces.clone(), 2, LeadingBreaks::None, false), pieces);
        // Without a label, or with text before the break, the pieces stay as they are.
        for (pieces, label) in [
            (vec![page, text], 0),
            (vec![label[0], label[1], text, page, text], 2),
        ] {
            for breaks in [LeadingBreaks::First, LeadingBreaks::All] {
                assert_eq!(moved(pieces.clone(), label, breaks, false), pieces);
            }
        }
    }

    #[test]
    fn drops_a_list_label_on_page_break_only_pieces() {
        use crate::lines::{LeadingBreaks, Piece};
        use crate::text::{FaceIndex, Glyph};
        let label = [
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), '1')),
            Piece::Tab(None),
        ];
        let page = Piece::PageBreak;
        let moved = |mut pieces: Vec<Piece>, breaks, starts_with_hidden| {
            super::label_after_page_breaks(&mut pieces, 2, breaks, starts_with_hidden);
            pieces
        };
        for (only_breaks, expected) in [
            (vec![label[0], label[1], page], vec![page]),
            (vec![label[0], label[1], page, page], vec![page, page]),
        ] {
            for breaks in [LeadingBreaks::First, LeadingBreaks::All] {
                assert_eq!(moved(only_breaks.clone(), breaks, false), expected);
                assert_eq!(moved(only_breaks.clone(), breaks, true), only_breaks);
            }
            assert_eq!(
                moved(only_breaks.clone(), LeadingBreaks::None, false),
                only_breaks
            );
        }
    }

    #[test]
    fn a_symbol_label_takes_bold_and_italic_from_its_level_only() {
        let mark = RunProps {
            bold: Some(true),
            italic: Some(true),
            ..RunProps::default()
        };
        let mut props = mark.clone();
        super::symbol_label_style(&mut props, &RunProps::default());
        assert_eq!((props.bold, props.italic), (Some(false), Some(false)));
        let level = RunProps {
            italic: Some(true),
            ..RunProps::default()
        };
        let mut props = mark.clone();
        props.apply(&level);
        super::symbol_label_style(&mut props, &level);
        assert_eq!((props.bold, props.italic), (Some(false), Some(true)));
    }

    #[test]
    fn automatic_spacing_is_fixed_where_the_option_and_the_target_say_so() {
        use crate::props::HtmlAutoSpacing;
        use crate::quirks::FixedAutoSpacing;
        let set = crate::styles::Settings {
            html_auto_spacing: HtmlAutoSpacing::Fixed,
            ..crate::styles::Settings::default()
        };
        let unset = crate::styles::Settings::default();
        let quirks = |variant| crate::layout::testing::on_base_with(|p| p.with_variant(variant)).1;
        let followed = quirks(FixedAutoSpacing::OptionFollowed);
        let ignored = quirks(FixedAutoSpacing::Ignored);
        let reading = super::decisions::html_auto_spacing;
        assert_eq!(reading(&set, &followed), HtmlAutoSpacing::Fixed);
        assert_eq!(reading(&set, &ignored), HtmlAutoSpacing::Html);
        assert_eq!(reading(&unset, &followed), HtmlAutoSpacing::Html);
        assert_eq!(reading(&unset, &ignored), HtmlAutoSpacing::Html);
    }

    #[test]
    fn automatic_text_takes_the_story_color_before_the_white_of_dark_shading() {
        use crate::props::Color;
        let colored = |color, (behind, story)| {
            let mut props = RunProps {
                color,
                ..RunProps::default()
            };
            super::automatic_color(&mut props, (behind, story));
            props.color
        };
        let (dark, orange) = (Some([0, 0, 0x80]), Some([0xED, 0x7D, 0x31]));
        let rgb = |rgb: Option<[u8; 3]>| rgb.map(Color::Rgb);
        assert_eq!(colored(None, (None, orange)), rgb(orange));
        assert_eq!(colored(Some(Color::Auto), (dark, orange)), rgb(orange));
        assert_eq!(colored(None, (dark, None)), rgb(Some([255; 3])));
        assert_eq!(colored(None, (None, None)), None);
        let blue = rgb(Some([0, 0, 255]));
        assert_eq!(colored(blue, (dark, orange)), blue);
    }
    use crate::body::{Block, Content, Run, Section, Sections, read_story};
    use crate::layout::testing::{Fake, base_context};
    use crate::layout::{Layout, SectionLayout};
    use crate::lines::Piece;
    use crate::ns::{V, W};
    use crate::props::{BidiLanguageClass, RunProps};
    use crate::reader::PartReader;
    use crate::styles::{FontTable, Settings, Styles, Theme};
    use crate::text::{Shaper, ShaperSettings};

    #[test]
    fn shares_the_inline_drawing_of_a_paragraph_measured_twice() {
        // A paragraph that a kept chain measures again gives the layout the drawing that it
        // holds, not a copy of the drawing's text box.
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:v="{V}"><w:p><w:r><w:pict><v:rect style="width:20pt;height:20pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>a</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></w:pict></w:r></w:p></w:hdr>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let blocks = read_story(&mut PartReader::new(&doc), doc.root().unwrap());
        let Some(Block::Paragraph(paragraph)) = blocks.first() else {
            panic!("no paragraph");
        };
        let Some(Content::Drawing(drawing)) =
            paragraph.runs.first().and_then(|r| r.content.first())
        else {
            panic!("no inline drawing");
        };
        assert_eq!(drawing.shape.blocks.len(), 1);
        let (styles, settings) = (Styles::default(), Settings::default());
        let (theme, fonts) = (Theme::default(), FontTable::default());
        let context = base_context(&styles, &settings);
        let stories = context.for_stories();
        let sections = Sections::one(SectionLayout::plain(&Section::default(), blocks.len()));
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
        );
        for _ in 0..2 {
            layout.measure(
                paragraph,
                &RunProps::default(),
                None,
                &mut super::RunFeatures::default(),
            );
        }
        assert_eq!(layout.output.drawings.len(), 2);
        assert!(
            layout
                .output
                .drawings
                .iter()
                .all(|measured| Rc::ptr_eq(measured, drawing))
        );
    }

    /// Whether each glyph of the paragraph `xml`, read as a story, starts a glyph run, and its
    /// count in the text object.
    fn glyph_starts(paragraph_xml: &str) -> Vec<(bool, u32)> {
        glyph_starts_with(paragraph_xml, crate::profile::Profile::clone)
    }

    /// As [`glyph_starts`], with the base quirks as `adjust` changes them.
    fn glyph_starts_with(
        paragraph_xml: &str,
        adjust: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
    ) -> Vec<(bool, u32)> {
        let xml = format!(r#"<w:hdr xmlns:w="{W}">{paragraph_xml}</w:hdr>"#);
        measured(&xml, &Fake, adjust, |_, pieces| {
            pieces
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Glyph(glyph) => Some((glyph.starts_run, glyph.place.in_run)),
                    _ => None,
                })
                .collect()
        })
    }

    /// What `read` gives of the pieces of the first paragraph of the story `xml`, measured
    /// with the faces of `fonts` on the base target's profile with some quirks of another
    /// variant (`change`), and of the layout that measured them.
    pub(super) fn measured<T>(
        xml: &str,
        fonts: &dyn crate::Fonts,
        change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
        read: impl FnOnce(&Layout<'_>, &[Piece]) -> T,
    ) -> T {
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        measured_doc(&doc, fonts, change, read)
    }

    fn measured_doc<T>(
        doc: &Document,
        fonts: &dyn crate::Fonts,
        change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
        read: impl FnOnce(&Layout<'_>, &[Piece]) -> T,
    ) -> T {
        let blocks = read_story(&mut PartReader::new(doc), doc.root().unwrap());
        let Some(Block::Paragraph(paragraph)) = blocks.first() else {
            panic!("no paragraph");
        };
        let (styles, settings) = (Styles::default(), Settings::default());
        let (theme, table) = (Theme::default(), FontTable::default());
        let mut context = base_context(&styles, &settings);
        (context.device, context.quirks) = crate::layout::testing::on_base_with(change);
        let shaper = ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
        let stories = context.for_stories();
        let sections = Sections::one(SectionLayout::plain(&Section::default(), blocks.len()));
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(fonts, &theme, &table, &shaper),
        );
        let pieces = layout.measure(
            paragraph,
            &RunProps::default(),
            None,
            &mut super::RunFeatures::default(),
        );
        read(&layout, &pieces)
    }

    #[test]
    fn starts_a_text_object_where_the_run_record_changes() {
        let objects = |first: &str, second: &str| {
            glyph_starts(&format!(
                "<w:p><w:r><w:rPr>{first}</w:rPr><w:t>ab</w:t></w:r><w:r><w:rPr>{second}</w:rPr><w:t>cd</w:t></w:r></w:p>"
            ))
        };
        let snap_off = r#"<w:snapToGrid w:val="0"/>"#;
        // Runs that draw alike and differ in a property that draws nothing: the second run
        // starts a text object, and Word counts its pieces from it.
        let cut = [(true, 0), (false, 1), (true, 0), (false, 1)];
        let joined = [(true, 0), (false, 1), (false, 2), (false, 3)];
        assert_eq!(objects("", "<w:noProof/>"), cut);
        assert_eq!(objects("", r#"<w:snapToGrid w:val="1"/>"#), cut);
        // The same children in another order, or an on/off value spelled otherwise: one object.
        let swapped = (
            format!("<w:noProof/>{snap_off}"),
            format!("{snap_off}<w:noProof/>"),
        );
        assert_eq!(objects(&swapped.0, &swapped.1), joined);
        assert_eq!(objects("<w:b/>", r#"<w:b w:val="1"/>"#), joined);
        assert_eq!(objects("", ""), joined);
    }

    #[test]
    fn starts_a_text_object_at_field_results_and_after_field_ends() {
        let field = |code: &str| {
            format!(
                r#"<w:fldChar w:fldCharType="begin"/><w:instrText xml:space="preserve"> {code} </w:instrText><w:fldChar w:fldCharType="separate"/><w:t>cd</w:t><w:fldChar w:fldCharType="end"/>"#
            )
        };
        let starts = [
            (true, 0),
            (false, 1),
            (true, 0),
            (false, 1),
            (true, 0),
            (false, 1),
        ];
        // A stored result and the text after the field's end each start a text object, also
        // inside one run, and Word counts their pieces from there.
        let stored = field("TITLE");
        assert_eq!(
            glyph_starts(&format!(
                "<w:p><w:r><w:t>ab</w:t>{stored}<w:t>ef</w:t></w:r></w:p>"
            )),
            starts
        );
        // A value that layout computes, here a date that shows its stored result without a
        // time of layout, starts one too.
        let date = field(r#"DATE \@ "d""#);
        assert_eq!(
            glyph_starts(&format!(
                "<w:p><w:r><w:t>ab</w:t>{date}<w:t>ef</w:t></w:r></w:p>"
            )),
            starts
        );
        // Without a field, the run is one text object.
        assert_eq!(
            glyph_starts("<w:p><w:r><w:t>abcdef</w:t></w:r></w:p>"),
            [0, 1, 2, 3, 4, 5].map(|count| (count == 0, count))
        );
    }

    #[test]
    fn starts_a_text_object_at_control_edges_and_after_removed_text_as_the_quirks_say() {
        // Three runs alike, the second in a content control; then two runs alike, the second
        // after a deleted run accepted by the revisions pass.
        let control = "<w:p><w:r><w:t>ab</w:t></w:r><w:sdt><w:sdtContent><w:r><w:t>cd</w:t></w:r></w:sdtContent></w:sdt><w:r><w:t>ef</w:t></w:r></w:p>";
        let removed = r#"<w:p><w:r><w:t>ab</w:t></w:r><w:del w:id="1" w:author="A"><w:r><w:delText>x</w:delText></w:r></w:del><w:r><w:t>cd</w:t></w:r></w:p>"#;
        let objects = |count: usize, every: usize| -> Vec<(bool, u32)> {
            (0..count)
                .map(|at| (at % every == 0, u32::try_from(at % every).unwrap()))
                .collect()
        };
        let at_controls = |value| glyph_starts_with(control, |p| p.with_variant(value));
        assert_eq!(
            at_controls(crate::quirks::ControlObjects::StartsObject),
            objects(6, 2)
        );
        assert_eq!(
            at_controls(crate::quirks::ControlObjects::Joins),
            objects(6, 6)
        );
        let after_removed = |value| {
            let xml = format!(r#"<w:hdr xmlns:w="{W}">{removed}</w:hdr>"#);
            let mut doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
            crate::revisions::accept(&mut doc, crate::reader::settings::ReaderSettings::base());
            measured_doc(
                &doc,
                &Fake,
                |p| p.with_variant(value),
                |_, pieces| {
                    pieces
                        .iter()
                        .filter_map(|piece| match piece {
                            Piece::Glyph(glyph) => Some((glyph.starts_run, glyph.place.in_run)),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                },
            )
        };
        assert_eq!(
            after_removed(crate::quirks::RemovedTextObjects::StartsObject),
            objects(4, 2)
        );
        assert_eq!(
            after_removed(crate::quirks::RemovedTextObjects::Joins),
            objects(4, 4)
        );
    }

    #[test]
    fn starts_a_text_object_at_the_edges_of_a_hyperlink_as_the_quirk_says() {
        let paragraph = "<w:p><w:r><w:t>ab</w:t></w:r><w:hyperlink><w:r><w:t>cd</w:t></w:r></w:hyperlink><w:r><w:t>ef</w:t></w:r></w:p>";
        // The hyperlink's content and the text after its end each start a text object, though
        // the three runs have the same properties.
        let starts = |objects| glyph_starts_with(paragraph, |p| p.with_variant(objects));
        assert_eq!(
            starts(crate::quirks::HyperlinkObjects::StartsObject),
            [
                (true, 0),
                (false, 1),
                (true, 0),
                (false, 1),
                (true, 0),
                (false, 1)
            ]
        );
        // On a target that keeps one object, the three runs are one text object.
        assert_eq!(
            starts(crate::quirks::HyperlinkObjects::Joins),
            [0, 1, 2, 3, 4, 5].map(|count| (count == 0, count))
        );
    }

    #[test]
    fn ends_the_measured_text_at_a_bookmark_start_as_the_quirk_says() {
        let paragraph = r#"<w:p><w:r><w:t>ab</w:t></w:r><w:bookmarkStart w:id="1" w:name="m"/><w:bookmarkEnd w:id="1"/><w:r><w:t>cd</w:t></w:r></w:p>"#;
        let starts = |text| glyph_starts_with(paragraph, |p| p.with_variant(text));
        // The text after the bookmark's start is measured alone: its first glyph counts as a
        // run's first glyph, though both runs have the same properties.
        assert_eq!(
            starts(crate::quirks::BookmarkText::Splits),
            [(true, 0), (false, 1), (true, 0), (false, 1)]
        );
        // On a target that joins them, the two runs are one measured text.
        assert_eq!(
            starts(crate::quirks::BookmarkText::Joins),
            [0, 1, 2, 3].map(|count| (count == 0, count))
        );
    }

    #[test]
    fn keeps_the_class_of_each_run_of_a_joined_text() {
        let persian = Some(BidiLanguageClass::OtherRightToLeft);
        let run = Run::default();
        let mut pending = Pending::new(&RunProps::default(), "ab", (&run, 0));
        // A run of the same class adds no start.
        pending.start_class(None);
        pending.join("cd", &run, true);
        pending.start_class(persian);
        pending.join("ef", &run, true);
        pending.start_class(None);
        pending.join("g", &run, true);
        assert_eq!(pending.text, "abcdefg");
        assert_eq!(pending.classes, [(4, persian), (6, None)]);
        assert_eq!(pending.starts, [] as [usize; 0]);
    }

    #[test]
    fn reads_a_revision_id_of_zero_as_the_quirk_says() {
        let without = Run::default();
        let zero = Run {
            revisions: [Some(0), Some(0), Some(0), None],
            ..Run::default()
        };
        let other = Run {
            revisions: [Some(0x00A1_1111), None, None, None],
            ..Run::default()
        };
        let deleted = Run {
            revisions: [Some(0x00A1_1111), None, Some(0x0040_2F3A), None],
            ..Run::default()
        };
        // A run whose IDs are zero continues the text of a run without IDs only where zero is no
        // ID; a nonzero ID (including w:rsidDel) starts a text object either way.
        let cases: [(crate::quirks::ZeroRevision, &[usize]); 2] = [
            (crate::quirks::ZeroRevision::AnId, &[2, 4, 6]),
            (crate::quirks::ZeroRevision::NoId, &[4, 6]),
        ];
        for (zero_revision, starts) in cases {
            let mut pending = Pending::new(&RunProps::default(), "ab", (&without, 0))
                .reading(super::RevisionReading::with(zero_revision));
            pending.join("cd", &zero, true);
            pending.join("ef", &other, true);
            pending.join("gh", &deleted, true);
            pending.join("ij", &deleted, true);
            assert_eq!(pending.starts, starts);
        }
    }

    #[test]
    fn starts_a_text_object_where_rsid_del_changes() {
        let paragraph = concat!(
            r#"<w:p>"#,
            r#"<w:r w:rsidR="00112233"><w:t>ab</w:t></w:r>"#,
            r#"<w:r w:rsidR="00112233" w:rsidDel="00402F3A"><w:t>cd</w:t></w:r>"#,
            r#"<w:r w:rsidR="00112233" w:rsidDel="00402F3A"><w:t>ef</w:t></w:r>"#,
            r#"<w:r w:rsidR="00112233" w:rsidDel="008D7C6C"><w:t>gh</w:t></w:r>"#,
            r#"<w:r w:rsidR="00112233"><w:t>ij</w:t></w:r>"#,
            r#"<w:r w:rsidR="00112233" w:rsidDel="00000000"><w:t>kl</w:t></w:r>"#,
            r#"</w:p>"#,
        );
        let starts = |zero| glyph_starts_with(paragraph, |p| p.with_variant(zero));
        // Distinct w:rsidDel starts a new text object and resets in_run; equal w:rsidDel joins;
        // w:rsidDel="00000000" beside absent w:rsidDel joins under ZeroRevision::NoId.
        assert_eq!(
            starts(crate::quirks::ZeroRevision::NoId),
            [
                (true, 0),
                (false, 1),
                (true, 0),
                (false, 1),
                (false, 2),
                (false, 3),
                (true, 0),
                (false, 1),
                (true, 0),
                (false, 1),
                (false, 2),
                (false, 3),
            ]
        );
        assert_eq!(
            starts(crate::quirks::ZeroRevision::AnId),
            [
                (true, 0),
                (false, 1),
                (true, 0),
                (false, 1),
                (false, 2),
                (false, 3),
                (true, 0),
                (false, 1),
                (true, 0),
                (false, 1),
                (true, 0),
                (false, 1),
            ]
        );
    }

    #[test]
    fn keeps_where_each_run_that_starts_a_text_buffer_starts() {
        let run = Run::default();
        let buffer = Run {
            starts_buffer: true,
            ..Run::default()
        };
        let mut pending = Pending::new(&RunProps::default(), "ab", (&buffer, 0));
        pending.join("cd", &run, true);
        pending.join("ef", &buffer, true);
        pending.join("g", &buffer, false);
        assert_eq!(pending.buffer_starts, [0, 4]);
        assert_eq!(pending.starts, [4]);
    }

    #[test]
    fn run_snap_to_grid_controls_character_pitch_independently_of_paragraph_snap() {
        let xml = format!(
            concat!(
                r#"<w:hdr xmlns:w="{W}"><w:p><w:pPr><w:snapToGrid w:val="0"/></w:pPr>"#,
                r#"<w:r><w:t>a</w:t></w:r>"#,
                r#"<w:r><w:rPr><w:snapToGrid w:val="0"/></w:rPr><w:t>a</w:t></w:r>"#,
                r#"<w:r><w:rPr><w:snapToGrid w:val="1"/></w:rPr><w:t>a</w:t></w:r>"#,
                r#"</w:p></w:hdr>"#,
            ),
            W = W
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let blocks = read_story(&mut PartReader::new(&doc), doc.root().unwrap());
        let Some(Block::Paragraph(paragraph)) = blocks.first() else {
            panic!("no paragraph");
        };
        let (styles, settings) = (Styles::default(), Settings::default());
        let (theme, table) = (Theme::default(), FontTable::default());
        let context = base_context(&styles, &settings);
        let shaper = ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
        let stories = context.for_stories();
        let pitch = f_office_units::Length::from_points(2).unwrap();
        let section = Section {
            char_pitch: Some(pitch),
            ..Section::default()
        };
        let sections = Sections::one(SectionLayout::plain(&section, blocks.len()));
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &table, &shaper),
        );
        let pieces = layout.measure(
            paragraph,
            &RunProps::default(),
            None,
            &mut super::RunFeatures::default(),
        );
        let advances: Vec<f_office_units::Length> = pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Glyph(glyph) => Some(glyph.advance),
                _ => None,
            })
            .collect();
        // Run 0 (default) and run 2 (w:val="1") take the full character pitch when
        // `w:balanceSingleByteDoubleByteWidth` is off (`FullWidthSpacing::Once`), even with
        // w:pPr/w:snapToGrid=0; run 1 (w:rPr/w:snapToGrid=0) keeps its unpitched advance.
        let [a0, a1, a2] = advances.as_slice() else {
            panic!("expected 3 glyphs, got {}", advances.len());
        };
        assert_eq!(a0, a2);
        assert_eq!(*a0 - *a1, pitch);
    }

    fn measure_ea_run_splits(text: &str, east_asia: bool) -> Vec<(bool, u32)> {
        let ea = if east_asia {
            r#" w:eastAsia="Calibri""#
        } else {
            ""
        };
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}"><w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri"{ea}/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p></w:hdr>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let blocks = read_story(&mut PartReader::new(&doc), doc.root().unwrap());
        let Block::Paragraph(paragraph) = &blocks[0] else {
            panic!("no paragraph");
        };
        let (styles, settings) = (Styles::default(), Settings::default());
        let (theme, table) = (Theme::default(), FontTable::default());
        let context = base_context(&styles, &settings);
        let shaper = ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
        let stories = context.for_stories();
        let sections = Sections::one(SectionLayout::plain(&Section::default(), blocks.len()));
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &table, &shaper),
        );
        layout
            .measure(
                paragraph,
                &RunProps::default(),
                None,
                &mut super::RunFeatures::default(),
            )
            .into_iter()
            .filter_map(|p| match p {
                Piece::Glyph(g) => Some((g.starts_run, g.place.in_run)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn east_asian_run_splits_after_leading_general_punctuation_space() {
        type Case = (&'static str, bool, &'static [(bool, u32)]);
        let cases: [Case; 10] = [
            ("\u{202F}A", true, &[(true, 0), (true, 0)]),
            (
                "\u{202F}\u{201C}W",
                true,
                &[(true, 0), (false, 1), (true, 0)],
            ),
            (
                "\u{202F}\u{00B7}K",
                true,
                &[(true, 0), (true, 0), (false, 1)],
            ),
            ("a\u{202F}b", true, &[(true, 0), (false, 1), (false, 2)]),
            (
                "\u{202F}\u{201C}W",
                false,
                &[(true, 0), (false, 1), (false, 2)],
            ),
            ("\u{25BA}A", true, &[(true, 0), (true, 0)]),
            (
                "\u{25BA}\u{2022}A",
                true,
                &[(true, 0), (false, 1), (true, 0)],
            ),
            (
                "\u{2022}\u{25BA}A",
                true,
                &[(true, 0), (false, 1), (false, 2)],
            ),
            ("\u{2212}A", false, &[(true, 0), (false, 1)]),
            ("a\u{25BA}b", true, &[(true, 0), (false, 1), (false, 2)]),
        ];
        for (text, east_asia, expected) in cases {
            assert_eq!(
                measure_ea_run_splits(text, east_asia),
                expected,
                "{text:?} ea={east_asia}"
            );
        }
    }

    #[test]
    fn east_asian_run_splits_at_extended_unicode_blocks() {
        type Case = (&'static str, bool, &'static [(bool, u32)]);
        let cases: [Case; 9] = [
            ("a\u{1EA4}b", true, &[(true, 0), (true, 0), (true, 0)]),
            ("a\u{1EA4}b", false, &[(true, 0), (false, 1), (false, 2)]),
            (
                "a\u{1EA4}\u{1EE4}b",
                true,
                &[(true, 0), (true, 0), (false, 1), (true, 0)],
            ),
            (
                "\u{1EA4}\u{1F00}\u{1D00}\u{0259}\u{0500}",
                true,
                &[(true, 0), (true, 0), (true, 0), (true, 0), (true, 0)],
            ),
            (
                "\u{1EA4} \u{1EE4}",
                true,
                &[(true, 0), (true, 0), (true, 0)],
            ),
            (
                "\u{0110}\u{1EA4}\u{0102}",
                true,
                &[(true, 0), (true, 0), (true, 0)],
            ),
            (
                "a\u{0110}\u{01A1}\u{0219}b",
                true,
                &[(true, 0), (false, 1), (false, 2), (false, 3), (false, 4)],
            ),
            ("a\u{2C60}b", true, &[(true, 0), (false, 1), (false, 2)]),
            (
                "\u{1D00}\u{2C60}b",
                true,
                &[(true, 0), (false, 1), (true, 0)],
            ),
        ];
        for (text, east_asia, expected) in cases {
            assert_eq!(
                measure_ea_run_splits(text, east_asia),
                expected,
                "{text:?} ea={east_asia}"
            );
        }
    }

    struct EastAsianWidthFonts;

    impl crate::Fonts for EastAsianWidthFonts {
        fn face(
            &self,
            family: &f_office_fonts::FamilyName,
            bold: bool,
            italic: bool,
        ) -> Option<crate::ChosenFace> {
            Fake.face(family, bold, italic)
        }
        fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            Fake.glyph(font, ch)
        }
        fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
            match char::from_u32(glyph) {
                Some(
                    '\u{00A7}' | '\u{00B1}' | '\u{00D7}' | '\u{2116}' | '\u{201C}' | '\u{201D}'
                    | '\u{3001}' | '\u{3002}' | '\u{300C}' | '\u{FF08}' | '\u{FF09}' | '\u{6F22}',
                ) => Some(1000),
                Some('\u{25CB}') => Some(604),
                Some('\u{25B2}') => Some(990),
                Some('\u{2014}') => Some(1080),
                _ => Fake.advance(font, glyph),
            }
        }
        fn ink(
            &self,
            font: f_office_fonts::FontId,
            glyph: u32,
        ) -> Result<Option<(i32, i32)>, f_office_fonts::OutlineError> {
            Fake.ink(font, glyph)
        }
    }

    fn measure_char_grid_glyphs(
        xml: &str,
        pitch: Option<f_office_units::Length>,
    ) -> Vec<crate::text::Glyph> {
        measure_char_grid_glyphs_with(xml, pitch, crate::quirks::DeviceAdvance::ExactAdvances)
    }

    fn measure_char_grid_glyphs_with(
        xml: &str,
        pitch: Option<f_office_units::Length>,
        device_advance: crate::quirks::DeviceAdvance,
    ) -> Vec<crate::text::Glyph> {
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let blocks = read_story(&mut PartReader::new(&doc), doc.root().unwrap());
        let Block::Paragraph(paragraph) = &blocks[0] else {
            panic!("no paragraph");
        };
        let styles = Styles::default();
        let settings = Settings {
            punctuation_kerning: crate::styles::PunctuationKerning::On,
            east_asian_script: Some(crate::props::EastAsianScript::Japanese),
            full_width_spacing: crate::styles::FullWidthSpacing::Twice,
            ..Settings::default()
        };
        let (theme, table) = (Theme::default(), FontTable::default());
        let mut context = base_context(&styles, &settings);
        context.quirks.device_advance = device_advance;
        let shaper = ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
        let stories = context.for_stories();
        let section = Section {
            char_pitch: pitch,
            ..Section::default()
        };
        let sections = Sections::one(SectionLayout::plain(&section, blocks.len()));
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&EastAsianWidthFonts, &theme, &table, &shaper),
        );
        layout
            .measure(
                paragraph,
                &RunProps::default(),
                None,
                &mut super::RunFeatures::default(),
            )
            .into_iter()
            .filter_map(|piece| match piece {
                Piece::Glyph(g) => Some(g),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn char_grid_gives_half_pitch_to_kerned_punctuation() {
        let pitch = f_office_units::Length::from_points(2).unwrap();
        let half = pitch.div_toward_zero(2);
        let punct_xml = format!(
            concat!(
                r#"<w:hdr xmlns:w="{W}"><w:p><w:r><w:rPr>"#,
                r#"<w:rFonts w:ascii="Times New Roman" w:eastAsia="MS Mincho" w:hint="eastAsia"/>"#,
                r#"<w:kern w:val="2"/><w:sz w:val="24"/>"#,
                r#"<w:lang w:val="en-US" w:eastAsia="ja-JP"/></w:rPr>"#,
                r#"<w:t>）「漢（「</w:t></w:r></w:p></w:hdr>"#,
            ),
            W = W
        );
        let base_p = measure_char_grid_glyphs(&punct_xml, None);
        let grid_p = measure_char_grid_glyphs(&punct_xml, Some(pitch));
        assert_eq!(grid_p[0].advance - base_p[0].advance, half);
        assert_eq!(grid_p[1].advance - base_p[1].advance, pitch);
        assert_eq!(grid_p[2].advance - base_p[2].advance, pitch);
        assert_eq!(grid_p[3].advance - base_p[3].advance, half);
        assert_eq!(grid_p[4].advance - base_p[4].advance, pitch);
        let full_em = f_office_units::Length::from_points(12).unwrap() + pitch;
        assert_eq!(
            grid_p[3].punctuation_half.full_em(grid_p[3].advance),
            full_em
        );
    }

    #[test]
    fn char_grid_records_grid_pitch_and_preserves_written_width_when_extras_step_alone() {
        let pitch = f_office_units::Length::from_points(2).unwrap();
        let half = pitch.div_toward_zero(2);
        let xml = format!(
            concat!(
                r#"<w:hdr xmlns:w="{W}"><w:p><w:r><w:rPr>"#,
                r#"<w:rFonts w:ascii="Times New Roman" w:eastAsia="MS Mincho" w:hint="eastAsia"/>"#,
                r#"<w:sz w:val="24"/>"#,
                r#"<w:lang w:val="en-US" w:eastAsia="ja-JP"/></w:rPr>"#,
                r#"<w:t>漢A</w:t></w:r></w:p></w:hdr>"#,
            ),
            W = W
        );
        // Under the base profile (`DeviceAdvance::ExactAdvances`), `grid_pitch` stays zero and
        // `written` is left unchanged.
        let base_glyphs = measure_char_grid_glyphs(&xml, Some(pitch));
        assert_eq!(base_glyphs[0].grid_pitch, f_office_units::Length::ZERO);
        assert_eq!(base_glyphs[1].grid_pitch, f_office_units::Length::ZERO);
        assert_eq!(base_glyphs[0].written, None);

        // Under `DeviceAdvance::ExtrasOnTheirOwn`, `char_grid` records `grid_pitch` (full pitch on
        // the CJK glyph, half on Latin) and preserves each glyph's unpitched written width.
        let own_glyphs = measure_char_grid_glyphs_with(
            &xml,
            Some(pitch),
            crate::quirks::DeviceAdvance::ExtrasOnTheirOwn,
        );
        assert_eq!(own_glyphs[0].grid_pitch, pitch);
        assert_eq!(own_glyphs[1].grid_pitch, half);
        assert_eq!(own_glyphs[0].written, Some(1_000));
        assert_eq!(own_glyphs[1].written, Some(500));
    }

    #[test]
    fn curly_quote_punctuation_kerning_requires_east_asian_side_and_full_width() {
        let em = f_office_units::Length::from_points(12).unwrap();
        let half = em.div_toward_zero(2);
        let hinted = format!(
            concat!(
                r#"<w:hdr xmlns:w="{W}"><w:p><w:r><w:rPr>"#,
                r#"<w:rFonts w:ascii="MS Mincho" w:eastAsia="MS Mincho" w:hAnsi="MS Mincho" w:hint="eastAsia"/>"#,
                r#"<w:kern w:val="2"/><w:sz w:val="24"/>"#,
                r#"<w:lang w:val="en-US" w:eastAsia="ja-JP"/></w:rPr>"#,
                r#"<w:t>、“”“。”、‘</w:t></w:r></w:p></w:hdr>"#,
            ),
            W = W
        );
        let unhinted = hinted.replace(r#" w:hint="eastAsia""#, "");
        let glyphs_hinted = measure_char_grid_glyphs(&hinted, None);
        // Full-width curly quotes (`“`, `”`) on the East Asian side kern by half an em;
        // narrow `‘` (advance == em/2 in EastAsianWidthFonts) does not.
        assert_eq!(glyphs_hinted[0].advance, half);
        assert_eq!(glyphs_hinted[2].advance, half);
        assert_eq!(glyphs_hinted[4].advance, half);
        assert_eq!(glyphs_hinted[6].advance, em);
        let glyphs_unhinted = measure_char_grid_glyphs(&unhinted, None);
        assert_eq!(glyphs_unhinted[0].advance, em);
        assert_eq!(glyphs_unhinted[2].advance, em);
        assert_eq!(glyphs_unhinted[4].advance, em);
    }

    #[test]
    fn char_grid_gives_full_pitch_to_east_asian_full_em_glyphs() {
        let pitch = f_office_units::Length::from_points(2).unwrap();
        let half = pitch.div_toward_zero(2);
        let ea_xml = format!(
            concat!(
                r#"<w:hdr xmlns:w="{W}"><w:p>"#,
                r#"<w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:eastAsia="MS Mincho" w:hint="eastAsia"/>"#,
                r#"<w:sz w:val="24"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/></w:rPr><w:t>№ｱ○▲—§±×</w:t></w:r>"#,
                r#"<w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:eastAsia="MS Mincho"/>"#,
                r#"<w:sz w:val="24"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/></w:rPr><w:t>№</w:t></w:r>"#,
                r#"</w:p></w:hdr>"#,
            ),
            W = W
        );
        let base_c = measure_char_grid_glyphs(&ea_xml, None);
        let grid_c = measure_char_grid_glyphs(&ea_xml, Some(pitch));
        // Only non-Latin-1 East Asian-side glyphs with advance == 1.0 em (`№`) take full pitch;
        // half-em (`ｱ`), proportional below/above 1.0 em (`○` 0.604 em, `▲` 0.990 em, `—` 1.080 em),
        // Latin-1 at 1.0 em (`§`, `±`, `×`), and unhinted glyphs take half pitch.
        let expected = [pitch, half, half, half, half, half, half, half, half];
        for (i, want) in expected.into_iter().enumerate() {
            assert_eq!(grid_c[i].advance - base_c[i].advance, want, "glyph {i}");
        }
    }

    #[test]
    fn grid_right_indent_snaps_column_before_mode_15_in_whole_twips() {
        use crate::layout::decisions;
        use crate::mode::{CompatibilityMode, ModeRules};
        use crate::quirks::CharGridRightIndent;
        use f_office_units::Length;

        let kept = crate::quirks::Quirks {
            char_grid_right_indent: CharGridRightIndent::Kept,
            ..crate::grid::base_quirks()
        };
        let snap = crate::quirks::Quirks {
            char_grid_right_indent: CharGridRightIndent::SnapColumn,
            ..crate::grid::base_quirks()
        };
        let m14 = ModeRules::of(CompatibilityMode::Mode14);
        let m15 = ModeRules::of(CompatibilityMode::Mode15);
        let below14 = ModeRules::of(CompatibilityMode::Below14);
        let col = Length::from_units(13_958 * Length::UNITS_PER_TWIP);
        let step12 = Length::from_points(12).unwrap();
        let expected38 = Length::from_units(38 * Length::UNITS_PER_TWIP);

        assert_eq!(decisions::grid_right_indent(&kept, m14, col, step12), None);
        assert_eq!(
            decisions::grid_right_indent(&snap, m14, col, step12),
            Some(expected38)
        );
        assert_eq!(
            decisions::grid_right_indent(&snap, below14, col, step12),
            Some(expected38)
        );
        assert_eq!(
            decisions::grid_right_indent(&snap, m15, col, step12),
            Some(Length::ZERO)
        );
        // Fractional charSpace remainder truncates toward zero to whole twips:
        // 8845 twips % (16 pt - 842/4096 pt = 401179 half-EMUs) = 138 half-EMUs (< 1 twip) -> 0.
        let tiny_col = Length::from_units(8_845 * Length::UNITS_PER_TWIP);
        let frac_step = Length::from_units(401_179);
        assert_eq!(
            decisions::grid_right_indent(&snap, m14, tiny_col, frac_step),
            Some(Length::ZERO)
        );
        // 13958 twips % 401179 = 74784 half-EMUs = 58.885 twips -> 58 twips.
        assert_eq!(
            decisions::grid_right_indent(&snap, m14, col, frac_step),
            Some(Length::from_units(58 * Length::UNITS_PER_TWIP))
        );
    }

    #[test]
    fn default_font_size_prefers_normal_over_doc_defaults_and_falls_back_to_ten_pt() {
        use f_office_units::Length;

        let styles_xml = format!(
            concat!(
                r#"<w:styles xmlns:w="{W}">"#,
                r#"<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults>"#,
                r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal">"#,
                r#"<w:rPr><w:sz w:val="24"/></w:rPr></w:style></w:styles>"#,
            ),
            W = W
        );
        let parsed = Document::parse(styles_xml.as_bytes(), &Limits::default()).unwrap();
        let styles = Styles::read(&mut PartReader::new(&parsed), parsed.root().unwrap());
        assert_eq!(styles.default_font_size(), Length::from_points(12).unwrap());
        assert_eq!(
            Styles::default().default_font_size(),
            Length::from_points(10).unwrap()
        );
    }

    #[test]
    fn footnote_marks_ignore_run_spacing_while_plain_superscript_keeps_it() {
        let xml = format!(
            concat!(
                r#"<w:hdr xmlns:w="{W}"><w:p>"#,
                r#"<w:r><w:rPr><w:spacing w:val="-20"/><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#,
                r#"<w:r><w:rPr><w:spacing w:val="-20"/><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>"#,
                r#"<w:r><w:rPr><w:spacing w:val="-20"/><w:vertAlign w:val="superscript"/></w:rPr><w:t>1</w:t></w:r>"#,
                r#"<w:r><w:rPr><w:spacing w:val="-20"/><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:customMarkFollows="1" w:id="2"/><w:t>*</w:t></w:r>"#,
                r#"</w:p></w:hdr>"#,
            ),
            W = W
        );
        let parsed = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let blocks =
            crate::body::read_blocks(&mut PartReader::new(&parsed), parsed.root().unwrap());
        let Block::Paragraph(paragraph) = &blocks[0] else {
            panic!("expected paragraph");
        };
        let (styles, settings) = (Styles::default(), Settings::default());
        let (theme, table) = (Theme::default(), FontTable::default());
        let context = base_context(&styles, &settings);
        let shaper = ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
        let stories = context.for_stories();
        let section = Section::default();
        let sections = Sections::one(SectionLayout::plain(&section, blocks.len()));
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&EastAsianWidthFonts, &theme, &table, &shaper),
        );
        let pieces = layout.measure(
            paragraph,
            &RunProps::default(),
            None,
            &mut super::RunFeatures::default(),
        );
        let advances: Vec<_> = pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Glyph(g) => Some(g.advance),
                _ => None,
            })
            .collect();
        let marks: Vec<_> = pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Note(_, count) => Some(('N', *count)),
                Piece::NoteMarkEnd(count) => Some(('M', *count)),
                _ => None,
            })
            .collect();
        // Auto-numbered footnoteReference ('1') and footnoteRef ('1') ignore w:spacing="-20",
        // while plain superscript '1' applies it (so its advance is strictly smaller by 1 pt).
        assert_eq!(
            (
                advances.len(),
                advances[0] == advances[1],
                advances[2] < advances[0]
            ),
            (4, true, true)
        );
        assert_eq!(marks, [('N', 1), ('M', 1), ('N', 0)]);
    }

    struct NarrowSpaceFonts;
    impl crate::Fonts for NarrowSpaceFonts {
        fn face(
            &self,
            family: &f_office_fonts::FamilyName,
            bold: bool,
            italic: bool,
        ) -> Option<crate::ChosenFace> {
            Fake.face(family, bold, italic)
        }
        fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            Fake.glyph(font, ch)
        }
        fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
            if glyph == u32::from(' ') {
                Some(250)
            } else {
                Fake.advance(font, glyph)
            }
        }
    }

    fn run_ea_test_layout<R>(
        ea_attr: &str,
        half_points: u32,
        balance: bool,
        run: impl FnOnce(&mut Layout<'_>, &Styles) -> R,
    ) -> R {
        let styles_xml = format!(
            concat!(
                r#"<w:styles xmlns:w="{W}">"#,
                r#"<w:docDefaults><w:rPrDefault><w:rPr>"#,
                r#"<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" {ea_attr}/>"#,
                r#"<w:sz w:val="{half_points}"/>"#,
                r#"</w:rPr></w:rPrDefault></w:docDefaults></w:styles>"#,
            ),
            W = W,
            ea_attr = ea_attr,
            half_points = half_points,
        );
        let sp = Document::parse(styles_xml.as_bytes(), &Limits::default()).unwrap();
        let styles = Styles::read(&mut PartReader::new(&sp), sp.root().unwrap());
        let mut settings = Settings::default();
        if balance {
            settings.full_width_spacing = crate::styles::FullWidthSpacing::Twice;
        }
        let (theme, table) = (Theme::default(), FontTable::default());
        let mut context = base_context(&styles, &settings);
        context.quirks.east_asian_auto_space = crate::quirks::EastAsianAutoSpace::AverageWidthHalf;
        let shaper = ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
        let stories = context.for_stories();
        let section = Section::default();
        let sections = Sections::one(SectionLayout::plain(&section, 1));
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&NarrowSpaceFonts, &theme, &table, &shaper),
        );
        run(&mut layout, &styles)
    }

    fn measure_note_mark_case(
        paragraph: &crate::body::Paragraph,
        ea_attr: &str,
        balance: bool,
    ) -> Vec<(
        char,
        crate::text::SpaceKind,
        crate::text::GapIsland,
        f_office_units::Length,
    )> {
        run_ea_test_layout(ea_attr, 22, balance, |layout, styles| {
            layout
                .measure(
                    paragraph,
                    styles.default_run(),
                    None,
                    &mut super::RunFeatures::default(),
                )
                .into_iter()
                .filter_map(|p| match p {
                    Piece::Glyph(g) => Some((g.ch, g.space, g.gap_island, g.advance)),
                    _ => None,
                })
                .collect()
        })
    }

    #[test]
    fn east_asian_default_marks_auto_note_marks_as_gap_islands_and_edges() {
        use crate::text::{GapIsland, SpaceKind};

        let para_xml = format!(
            concat!(
                r#"<w:hdr xmlns:w="{W}"><w:p>"#,
                r#"<w:r><w:t xml:space="preserve">a </w:t></w:r>"#,
                r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#,
                r#"<w:r><w:t xml:space="preserve"> b </w:t></w:r>"#,
                r#"<w:r><w:footnoteReference w:customMarkFollows="1" w:id="2"/><w:t>*</w:t></w:r>"#,
                r#"<w:r><w:t xml:space="preserve"> c</w:t></w:r>"#,
                r#"</w:p></w:hdr>"#,
            ),
            W = W
        );
        let parsed = Document::parse(para_xml.as_bytes(), &Limits::default()).unwrap();
        let blocks =
            crate::body::read_blocks(&mut PartReader::new(&parsed), parsed.root().unwrap());
        let Block::Paragraph(paragraph) = &blocks[0] else {
            panic!("expected paragraph");
        };

        let ea_plain = measure_note_mark_case(paragraph, r#"w:eastAsia="Fake Mincho""#, false);
        let ea_bal = measure_note_mark_case(paragraph, r#"w:eastAsia="Fake Mincho""#, true);
        let latin = measure_note_mark_case(paragraph, r#"w:eastAsia="Calibri""#, false);

        assert_eq!(
            (
                ea_plain[1].1,
                ea_plain[2].2,
                ea_plain[3].1,
                ea_plain[5].1,
                ea_plain[6].2,
                ea_plain[7].1,
            ),
            (
                SpaceKind::InlineEdge,
                GapIsland::NoteMark,
                SpaceKind::InlineEdge,
                SpaceKind::Free,
                GapIsland::None,
                SpaceKind::Free,
            )
        );
        assert_eq!(
            (
                ea_bal[1].1,
                ea_bal[3].1,
                ea_bal[1].3 > ea_plain[1].3,
                ea_bal[3].3 > ea_plain[3].3,
                latin
                    .iter()
                    .all(|&(_, _, island, _)| island == GapIsland::None),
                latin[1].1,
                latin[3].1,
            ),
            (
                SpaceKind::InlineEdge,
                SpaceKind::InlineEdge,
                true,
                true,
                true,
                SpaceKind::Free,
                SpaceKind::Free,
            )
        );
    }

    fn measure_ea_auto_space(inner: &str) -> Vec<(char, f_office_units::Length)> {
        use super::RuleRoom;

        run_ea_test_layout(r#"w:eastAsia="Fake Mincho""#, 24, false, |layout, _| {
            let para_xml = format!(
                r#"<w:hdr xmlns:w="{W}" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><w:p>{inner}</w:p></w:hdr>"#,
            );
            let parsed = Document::parse(para_xml.as_bytes(), &Limits::default()).unwrap();
            let blocks =
                crate::body::read_blocks(&mut PartReader::new(&parsed), parsed.root().unwrap());
            let Block::Paragraph(paragraph) = &blocks[0] else {
                panic!("expected paragraph");
            };
            let resolved = layout.resolve(paragraph);
            let (pieces, _, _, _) =
                layout.paragraph_pieces(paragraph, &resolved, false, RuleRoom::default());
            pieces
                .into_iter()
                .filter_map(|p| match p {
                    Piece::Glyph(g) => Some((g.ch, g.auto_space)),
                    _ => None,
                })
                .collect()
        })
    }

    #[test]
    fn east_asian_auto_space_skips_note_marks_and_equations_but_keeps_custom_and_script_runs() {
        use f_office_units::Length;

        let spaced = |inner: &str| -> Vec<(char, bool)> {
            measure_ea_auto_space(inner)
                .into_iter()
                .map(|(ch, space)| (ch, space > Length::ZERO))
                .collect()
        };

        // Plain superscript keeps autoSpaceDN on both sides.
        assert_eq!(
            spaced(
                r#"<w:r><w:t>氣</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:t>1</w:t></w:r><w:r><w:t>標</w:t></w:r>"#
            ),
            vec![('氣', true), ('1', true), ('標', false)]
        );
        // Auto-numbered footnoteReference and footnoteRef suppress autoSpaceDN on both sides.
        assert_eq!(
            spaced(
                r#"<w:r><w:t>氣</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r><w:r><w:t>標</w:t></w:r>"#
            ),
            vec![('氣', false), ('1', false), ('標', false)]
        );
        assert_eq!(
            spaced(r"<w:r><w:t>註</w:t></w:r><w:r><w:footnoteRef/></w:r><w:r><w:t>氣</w:t></w:r>"),
            vec![('註', false), ('1', false), ('氣', false)]
        );
        // Custom-mark footnoteReference (Piece::Note(_, 0)) is transparent so custom text keeps autoSpaceDN.
        assert_eq!(
            spaced(
                r#"<w:r><w:t>氣</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:customMarkFollows="1" w:id="2"/><w:t>9</w:t></w:r><w:r><w:t>標</w:t></w:r>"#
            ),
            vec![('氣', true), ('9', true), ('標', false)]
        );
        // Inline m:oMath suppresses autoSpaceDN/DE across its outer boundaries while keeping it inside.
        assert_eq!(
            spaced(
                r"<w:r><w:t>氣</w:t></w:r><m:oMath><m:r><m:rPr><m:nor/></m:rPr><m:t>1第2a</m:t></m:r></m:oMath><w:r><w:t>標</w:t></w:r>"
            ),
            vec![
                ('氣', false),
                ('1', true),
                ('第', true),
                ('2', false),
                ('a', false),
                ('標', false),
            ]
        );
    }

    fn with_test_layout<R>(
        block_count: usize,
        font_side_change: Option<crate::quirks::FontSideChange>,
        run: impl FnOnce(&mut Layout<'_>) -> R,
    ) -> R {
        let (styles, settings) = (Styles::default(), Settings::default());
        let (theme, table) = (Theme::default(), FontTable::default());
        let mut context = base_context(&styles, &settings);
        if let Some(change) = font_side_change {
            context.device = crate::grid::Device::per_inch_with(600, |p| p.with_variant(change));
        }
        let shaper = ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
        let stories = context.for_stories();
        let sections = Sections::one(SectionLayout::plain(&Section::default(), block_count));
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &table, &shaper),
        );
        run(&mut layout)
    }

    fn measure_test_glyphs(
        runs_xml: &str,
        starts_buffer: bool,
        font_side_change: crate::quirks::FontSideChange,
    ) -> Vec<crate::text::Glyph> {
        let xml = format!(r#"<w:hdr xmlns:w="{W}"><w:p>{runs_xml}</w:p></w:hdr>"#);
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut blocks = read_story(&mut PartReader::new(&doc), doc.root().unwrap());
        let count = blocks.len();
        let Block::Paragraph(paragraph) = &mut blocks[0] else {
            panic!("no paragraph");
        };
        if starts_buffer && let Some(run) = paragraph.runs.last_mut() {
            run.starts_buffer = true;
        }
        with_test_layout(count, Some(font_side_change), |layout| {
            layout
                .measure(
                    paragraph,
                    &RunProps::default(),
                    None,
                    &mut super::RunFeatures::default(),
                )
                .into_iter()
                .filter_map(|p| match p {
                    Piece::Glyph(g) => Some(g),
                    _ => None,
                })
                .collect()
        })
    }

    fn measure_run_places(
        runs_xml: &str,
        starts_buffer: bool,
        font_side_change: crate::quirks::FontSideChange,
    ) -> Vec<(u32, u32)> {
        measure_test_glyphs(runs_xml, starts_buffer, font_side_change)
            .into_iter()
            .map(|g| (g.place.in_run, g.place.in_side))
            .collect()
    }

    #[test]
    fn tab_starts_text_piece_count_at_one_for_matching_following_text() {
        let in_runs = |runs_xml: &str, starts_buffer: bool| -> Vec<u32> {
            measure_run_places(
                runs_xml,
                starts_buffer,
                crate::quirks::FontSideChange::Joins,
            )
            .into_iter()
            .map(|(in_run, _)| in_run)
            .collect()
        };
        let cases: [(&str, bool, &[u32]); 8] = [
            ("<w:r><w:tab/><w:t>ab</w:t></w:r>", false, &[1, 2]),
            ("<w:r><w:tab/><w:tab/><w:t>ab</w:t></w:r>", false, &[1, 2]),
            (
                "<w:r><w:tab/></w:r><w:r><w:t>ab</w:t></w:r>",
                false,
                &[1, 2],
            ),
            (
                r#"<w:r w:rsidR="00010001"><w:tab/></w:r><w:r w:rsidR="00020002"><w:t>ab</w:t></w:r>"#,
                false,
                &[0, 1],
            ),
            (
                "<w:r><w:rPr><w:b/></w:rPr><w:tab/></w:r><w:r><w:t>ab</w:t></w:r>",
                false,
                &[0, 1],
            ),
            (
                "<w:r><w:t>xy</w:t><w:tab/><w:t>ab</w:t></w:r>",
                false,
                &[0, 1, 1, 2],
            ),
            ("<w:r><w:br/><w:t>ab</w:t></w:r>", false, &[0, 1]),
            ("<w:r><w:tab/><w:t>ab</w:t></w:r>", true, &[0, 1]),
        ];
        for (xml, starts_buffer, expected) in cases {
            assert_eq!(in_runs(xml, starts_buffer), expected, "{xml}");
        }
    }

    #[test]
    fn font_side_and_non_latin1_emoji_reset_in_side_without_resetting_in_run() {
        use crate::quirks::FontSideChange::{Joins, StartsObject};
        let places = |xml: &str, mode| measure_run_places(xml, false, mode);
        // Non-Latin-1 emoji (U+2122 '™') resets in_side at '™' and again at the following space,
        // while leaving in_run untouched (512-char chunk counter).
        assert_eq!(
            places(
                r#"<w:r><w:t xml:space="preserve">ab™ cd</w:t></w:r>"#,
                StartsObject,
            ),
            vec![(0, 0), (1, 1), (2, 0), (3, 0), (4, 1), (5, 2)]
        );
        // Complex-script character ('ا') surrounded by ASCII resets in_side at 'ا' and at ' '.
        assert_eq!(
            places(
                r#"<w:r><w:t xml:space="preserve">abا cd</w:t></w:r>"#,
                StartsObject,
            ),
            vec![(0, 0), (1, 1), (2, 0), (3, 0), (4, 1), (5, 2)]
        );
        // Latin-1 symbols like '©' with matching ascii/hAnsi do not reset in_side.
        assert_eq!(
            places(
                r#"<w:r><w:t xml:space="preserve">ab© cd</w:t></w:r>"#,
                StartsObject,
            ),
            vec![(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)]
        );
        // High-ANSI character when w:ascii != w:hAnsi resets in_side at '’' and at ' '.
        assert_eq!(
            places(
                r#"<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Arial"/></w:rPr><w:t xml:space="preserve">ab’ cd</w:t></w:r>"#,
                StartsObject,
            ),
            vec![(0, 0), (1, 1), (2, 0), (3, 0), (4, 1), (5, 2)]
        );
        // Under FontSideChange::Joins, in_side tracks in_run without resetting.
        assert_eq!(
            places(
                r#"<w:r><w:t xml:space="preserve">ab™ cd</w:t></w:r>"#,
                Joins,
            ),
            vec![(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)]
        );
    }

    #[test]
    fn spacing_class_handles_extended_cjk_and_hinted_letters() {
        use super::{Spacing, spacing_class};
        use crate::text::FontSide::{EastAsian, Other};

        let cases = [
            ('\u{33A1}', EastAsian, Spacing::EastAsian), // ㎡
            ('\u{338F}', EastAsian, Spacing::EastAsian), // ㎏
            ('\u{3105}', EastAsian, Spacing::EastAsian), // ㄅ
            ('\u{30FC}', EastAsian, Spacing::Other),     // ー
            ('\u{30FB}', EastAsian, Spacing::Other),     // ・
            ('\u{3007}', EastAsian, Spacing::Other),     // 〇
            ('\u{2103}', EastAsian, Spacing::Other),     // ℃
            ('\u{03B2}', Other, Spacing::Latin),         // β unhinted
            ('\u{03B2}', EastAsian, Spacing::Other),     // β hinted EA
            ('\u{0410}', Other, Spacing::Latin),         // А unhinted
            ('\u{0410}', EastAsian, Spacing::Other),     // А hinted EA
            ('\u{00E9}', Other, Spacing::Latin),         // é unhinted
            ('\u{00E9}', EastAsian, Spacing::Other),     // é hinted EA
        ];
        for (ch, side, expected) in cases {
            assert_eq!(spacing_class(ch, side), expected, "{ch:?} {side:?}");
        }
    }

    fn char_indent_test_styles() -> Styles {
        let styles_xml = format!(
            concat!(
                r#"<w:styles xmlns:w="{W}">"#,
                r#"<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="21"/></w:rPr></w:rPrDefault></w:docDefaults>"#,
                r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
                r#"<w:style w:type="paragraph" w:styleId="Big"><w:name w:val="Big"/><w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="36"/></w:rPr></w:style>"#,
                r#"</w:styles>"#,
            ),
            W = W
        );
        let sdoc = Document::parse(styles_xml.as_bytes(), &Limits::default()).unwrap();
        Styles::read(&mut PartReader::new(&sdoc), sdoc.root().unwrap())
    }

    fn resolve_char_indent_para(
        styles: &Styles,
        para_xml: &str,
        full_width_spacing: crate::styles::FullWidthSpacing,
        accept_revisions: bool,
    ) -> crate::props::ParaProps {
        let xml = format!(r#"<w:hdr xmlns:w="{W}">{para_xml}</w:hdr>"#);
        let mut doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        if accept_revisions {
            crate::revisions::accept(&mut doc, crate::reader::settings::ReaderSettings::base());
        }
        let blocks = read_story(&mut PartReader::new(&doc), doc.root().unwrap());
        let Block::Paragraph(paragraph) = &blocks[0] else {
            panic!("expected paragraph");
        };
        let settings = Settings {
            full_width_spacing,
            ..Settings::default()
        };
        let (theme, table) = (Theme::default(), FontTable::default());
        let context = base_context(styles, &settings);
        let shaper = ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
        let stories = context.for_stories();
        let section = Section::default();
        let sections = Sections::one(SectionLayout::plain(&section, blocks.len()));
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &table, &shaper),
        );
        Rc::unwrap_or_clone(layout.resolve(paragraph).props)
    }

    #[test]
    fn resolves_char_indents_with_normal_first_cp_and_balanced_spacing() {
        use f_office_units::Length;

        let styles = char_indent_test_styles();
        let once = crate::styles::FullWidthSpacing::Once;
        let twice = crate::styles::FullWidthSpacing::Twice;

        // `leftChars` uses Normal (10.5 pt), while `firstLineChars` skips empty runs/bookmarks and
        // uses the first CP run (20 pt).
        let split_units = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:pStyle w:val="Big"/><w:ind w:leftChars="200" w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:bookmarkStart w:id="0" w:name="b"/><w:r><w:rPr><w:sz w:val="60"/></w:rPr></w:r>"#,
                r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
            ),
            once,
            false,
        );
        assert_eq!(split_units.indent_left, Length::from_twips(420));
        assert_eq!(split_units.indent_first, Length::from_twips(800));

        // Opening `<w:sdt>` uses `<w:sdtPr><w:rPr>` (12 pt), and vanished runs still supply CP 0.
        let sdt_props = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:sdt><w:sdtPr><w:rPr><w:sz w:val="24"/></w:rPr></w:sdtPr>"#,
                r#"<w:sdtContent><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>x</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
            ),
            once,
            false,
        );
        assert_eq!(sdt_props.indent_first, Length::from_twips(480));

        let vanish_props = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:vanish/><w:sz w:val="40"/></w:rPr><w:t>h</w:t></w:r>"#,
                r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>v</w:t></w:r></w:p>"#,
            ),
            once,
            false,
        );
        assert_eq!(vanish_props.indent_first, Length::from_twips(800));

        // `balanceSingleByteDoubleByteWidth` doubles `w:spacing` in the character indent unit.
        let spaced_xml = concat!(
            r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
            r#"<w:r><w:rPr><w:spacing w:val="-12"/><w:sz w:val="32"/></w:rPr><w:t>二</w:t></w:r></w:p>"#,
        );
        assert_eq!(
            resolve_char_indent_para(&styles, spaced_xml, once, false).indent_first,
            Length::from_twips(616)
        );
        assert_eq!(
            resolve_char_indent_para(&styles, spaced_xml, twice, false).indent_first,
            Length::from_twips(592)
        );
    }

    #[test]
    fn resolves_char_indents_omitting_spacing_for_special_cp0_objects() {
        use f_office_units::Length;

        let styles = char_indent_test_styles();
        let twice = crate::styles::FullWidthSpacing::Twice;

        // Special CP 0 objects (`<w:footnoteRef/>`, `<w:sdt>`) omit `w:spacing`, whereas vanished
        // text keeps `w:spacing`.
        let fnref_spaced = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:ind w:hangingChars="200"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:sz w:val="20"/><w:spacing w:val="20"/></w:rPr><w:footnoteRef/></w:r>"#,
                r#"<w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>note</w:t></w:r></w:p>"#,
            ),
            twice,
            false,
        );
        assert_eq!(fnref_spaced.indent_first, Length::from_twips(-400));

        let sdt_spaced = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:sdt><w:sdtPr><w:rPr><w:sz w:val="28"/><w:spacing w:val="20"/></w:rPr></w:sdtPr>"#,
                r#"<w:sdtContent><w:r><w:t>x</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
            ),
            twice,
            false,
        );
        assert_eq!(sdt_spaced.indent_first, Length::from_twips(560));

        let vanish_spaced = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:vanish/><w:sz w:val="28"/><w:spacing w:val="20"/></w:rPr><w:t>v</w:t></w:r>"#,
                r#"<w:r><w:t>x</w:t></w:r></w:p>"#,
            ),
            twice,
            false,
        );
        assert_eq!(vanish_spaced.indent_first, Length::from_twips(640));
    }

    #[test]
    fn resolves_char_indents_with_average_width_scale_and_synthetic_bold() {
        use f_office_units::Length;

        struct CjkSimSun;
        impl crate::Fonts for CjkSimSun {
            fn face(
                &self,
                family: &f_office_fonts::FamilyName,
                bold: bool,
                italic: bool,
            ) -> Option<crate::ChosenFace> {
                let mut face = Fake.face(family, bold, italic)?;
                face.metrics.units_per_em = 256;
                face.metrics.average_width = 128;
                face.synthetic_bold = bold;
                Some(face)
            }
            fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
                Fake.glyph(font, ch)
            }
            fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
                Fake.advance(font, glyph)
            }
        }

        // Under `ScaledSteps::NominalSum` + `SyntheticBoldWidth::CountsAFontUnit`, `w:w` scales
        // through `average_width_scale` on the East Asian face (`avg = 128`, `upm = 256`) and
        // synthetic bold adds one unscaled font unit (`font_size / upm`).
        let styles = char_indent_test_styles();
        let win_settings = Settings::default();
        let mut win_context = base_context(&styles, &win_settings);
        win_context.quirks.scaled_steps = crate::quirks::ScaledSteps::NominalSum;
        win_context.quirks.synthetic_bold_width =
            crate::quirks::SyntheticBoldWidth::CountsAFontUnit;
        let (theme, table) = (Theme::default(), FontTable::default());
        let shaper_settings = ShaperSettings::of(
            &win_settings,
            &win_context.quirks,
            win_context.device.dot_size(),
        );
        let shaper = Shaper::new(&CjkSimSun, &theme, &table, &shaper_settings);
        let mut run = crate::props::RunProps {
            size: Some(28),
            scale: Some(95),
            ..crate::props::RunProps::default()
        };
        let font_size = run.char_indent_font_size();
        let reg_width = shaper.char_indent_face_width(&run, font_size);
        let mut p_reg = crate::props::ParaProps::default();
        p_reg.char_indents.left = Some(200);
        p_reg.resolve_char_indents(reg_width, reg_width);
        assert_eq!(p_reg.indent_left, Length::from_twips(529));

        run.bold = Some(true);
        let bold_width = shaper.char_indent_face_width(&run, font_size);
        let mut p_bold = crate::props::ParaProps::default();
        p_bold.char_indents.left = Some(200);
        p_bold.resolve_char_indents(bold_width, bold_width);
        assert_eq!(p_bold.indent_left, Length::from_twips(532));
    }

    #[test]
    fn resolves_char_indents_for_rtl_deletions_fields_symbols_and_block_sdt() {
        use f_office_units::Length;

        let styles = char_indent_test_styles();
        let once = crate::styles::FullWidthSpacing::Once;

        // RTL/complex-script CP 0 runs use `w:szCs` rather than `w:sz`.
        let rtl_props = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:bidi/><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:rtl/><w:sz w:val="20"/><w:szCs w:val="40"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
            ),
            once,
            false,
        );
        assert_eq!(rtl_props.indent_first, Length::from_twips(800));

        // A leading tracked deletion (`<w:del>`) preserved across revision acceptance supplies CP 0.
        let del_props = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:del w:id="1" w:author="A"><w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:delText>D</w:delText></w:r></w:del>"#,
                r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>live</w:t></w:r></w:p>"#,
            ),
            once,
            true,
        );
        assert_eq!(del_props.indent_first, Length::from_twips(960));

        // Leading complex-field `begin` run (`sz=48`) keeps CP 0 even after field resolution.
        let fld_props = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:fldChar w:fldCharType="begin"/></w:r>"#,
                r#"<w:r><w:instrText> TITLE </w:instrText></w:r>"#,
                r#"<w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:fldChar w:fldCharType="separate"/></w:r>"#,
                r#"<w:r><w:rPr><w:sz w:val="32"/></w:rPr><w:t>x</w:t></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
            ),
            once,
            false,
        );
        assert_eq!(fld_props.indent_first, Length::from_twips(960));

        // Leading `<w:sym>` is `fSpec == 1`, omitting `w:spacing` while keeping `w:sz`.
        let sym_props = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:sz w:val="40"/><w:spacing w:val="40"/></w:rPr><w:sym w:font="Wingdings" w:char="F0FC"/></w:r>"#,
                r#"<w:r><w:t>x</w:t></w:r></w:p>"#,
            ),
            once,
            false,
        );
        assert_eq!(sym_props.indent_first, Length::from_twips(800));

        // Opening block-level `<w:sdt>` occupies CP 0 of its first wrapped `<w:p>` (using
        // `<w:sdtPr><w:rPr>` omitting `w:spacing`, or style `base_run` when absent).
        let block_sdt_no_rpr = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:sdt><w:sdtPr><w:id w:val="1"/></w:sdtPr><w:sdtContent>"#,
                r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
                r#"</w:sdtContent></w:sdt>"#,
            ),
            once,
            false,
        );
        assert_eq!(block_sdt_no_rpr.indent_first, Length::from_twips(420));

        let block_sdt_with_rpr = resolve_char_indent_para(
            &styles,
            concat!(
                r#"<w:sdt><w:sdtPr><w:rPr><w:sz w:val="30"/><w:spacing w:val="40"/></w:rPr></w:sdtPr><w:sdtContent>"#,
                r#"<w:p><w:pPr><w:ind w:firstLineChars="200"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
                r#"</w:sdtContent></w:sdt>"#,
            ),
            once,
            false,
        );
        assert_eq!(block_sdt_with_rpr.indent_first, Length::from_twips(600));
    }

    #[test]
    fn byte_to_glyph_matches_shaper_count_across_scripts_ligatures_and_caps() {
        let (styles, settings) = (Styles::default(), Settings::default());
        let (theme, table) = (Theme::default(), FontTable::default());
        let context = base_context(&styles, &settings);
        let shaper_settings =
            ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
        let cases: [(&str, RunProps); 8] = [
            ("hello world  test", RunProps::default()),
            (
                "stra\u{00DF}e gr\u{00FC}\u{00DF}e",
                RunProps {
                    caps: Some(true),
                    ..RunProps::default()
                },
            ),
            (
                "office flag affine",
                RunProps {
                    ligatures: Some(true),
                    ..RunProps::default()
                },
            ),
            ("a\u{200B}b\u{200E}c\u{FE0F}d", RunProps::default()),
            (
                "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627} \u{0644}\u{0627} \u{0639}\u{0627}\u{0644}\u{0645}",
                RunProps {
                    rtl: Some(true),
                    ..RunProps::default()
                },
            ),
            (
                "\u{05E9}\u{05DC}\u{05D5}\u{05DD} \u{05E2}\u{05D5}\u{05DC}\u{05DD}",
                RunProps {
                    rtl: Some(true),
                    ..RunProps::default()
                },
            ),
            ("cafe\u{0301} \u{4E2D}\u{6587} ok", RunProps::default()),
            (
                "hidden text",
                RunProps {
                    hidden: Some(true),
                    ..RunProps::default()
                },
            ),
        ];

        let mut shaper = Shaper::new(&Fake, &theme, &table, &shaper_settings);
        for (text, props) in &cases {
            let mut glyphs = Vec::new();
            let char_offsets = shaper.measure_with_char_offsets(props, text, &mut glyphs);
            let start = 7;
            let map = super::ByteToGlyph::new(start, text, char_offsets);
            for byte in 0..=text.len() + 2 {
                let expected = start + shaper.count(props, text.get(..byte).unwrap_or(""));
                assert_eq!(
                    map.at(byte),
                    expected,
                    "mismatch for {text:?} at byte {byte}"
                );
            }
        }
    }

    fn measure_pending_summary(inner: &str) -> Vec<(char, bool, Option<u32>, u32)> {
        measure_test_glyphs(inner, false, crate::quirks::FontSideChange::Joins)
            .into_iter()
            .map(|g| (g.ch, g.starts_run, g.place.run, g.place.in_run))
            .collect()
    }

    #[test]
    fn measure_pending_preserves_fragmented_and_bookmarked_runs() {
        let fragmented = measure_pending_summary(concat!(
            r#"<w:r w:rsidR="00000001"><w:t>of</w:t></w:r>"#,
            r#"<w:r w:rsidR="00000002"><w:t>fi</w:t></w:r>"#,
            r#"<w:r w:rsidR="00000003"><w:t>ce</w:t></w:r>"#,
        ));
        assert_eq!(
            fragmented,
            [
                ('o', true, Some(0), 0),
                ('f', false, Some(0), 1),
                ('f', true, Some(1), 0),
                ('i', false, Some(1), 1),
                ('c', true, Some(2), 0),
                ('e', false, Some(2), 1),
            ]
        );

        let bookmarked = measure_pending_summary(concat!(
            r#"<w:bookmarkStart w:id="0" w:name="b0"/><w:r><w:t xml:space="preserve">  </w:t></w:r><w:bookmarkEnd w:id="0"/>"#,
            r#"<w:bookmarkStart w:id="1" w:name="b1"/><w:r><w:t xml:space="preserve">  </w:t></w:r><w:bookmarkEnd w:id="1"/>"#,
        ));
        let runs: Vec<Option<u32>> = bookmarked.iter().map(|t| t.2).collect();
        assert_eq!(runs.len(), 4);
        assert!(runs[0] == runs[1] && runs[2] == runs[3] && runs[0] != runs[2]);
    }

    #[test]
    fn measure_pending_preserves_hyperlink_and_rtl_runs() {
        let linked = measure_pending_summary(concat!(
            r#"<w:r><w:t>a</w:t></w:r>"#,
            r#"<w:hyperlink><w:r><w:t>bc</w:t></w:r></w:hyperlink>"#,
            r#"<w:r><w:t>d</w:t></w:r>"#,
        ));
        assert_eq!(
            linked
                .iter()
                .map(|&(ch, starts, run, _)| (ch, starts, run))
                .collect::<Vec<_>>(),
            [
                ('a', true, Some(0)),
                ('b', true, Some(3)),
                ('c', false, Some(3)),
                ('d', true, Some(5)),
            ]
        );

        let rtl = measure_pending_summary(concat!(
            r#"<w:r w:rsidR="00000001"><w:rPr><w:rtl/></w:rPr><w:t>"#,
            "\u{0645}\u{0631}",
            r#"</w:t></w:r>"#,
            r#"<w:r w:rsidR="00000002"><w:rPr><w:rtl/></w:rPr><w:t>"#,
            "\u{062D}\u{0628}",
            r#"</w:t></w:r>"#,
        ));
        assert_eq!(
            rtl.iter()
                .map(|&(_, starts, run, _)| (starts, run))
                .collect::<Vec<_>>(),
            [
                (true, Some(0)),
                (false, Some(0)),
                (true, Some(1)),
                (false, Some(1)),
            ]
        );
    }

    #[test]
    fn header_footer_page_field_inherits_preceding_or_paragraph_direction() {
        let field_rtl_for = |runs_xml: &str, para_bidi: bool| -> Vec<bool> {
            let xml = format!(r#"<w:hdr xmlns:w="{W}"><w:p>{runs_xml}</w:p></w:hdr>"#);
            let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
            let blocks = crate::body::read_header_story(
                &mut PartReader::new(&doc),
                doc.root().unwrap(),
                crate::reader::settings::ReaderSettings::base(),
            );
            let Block::Paragraph(paragraph) = &blocks[0] else {
                panic!("no paragraph");
            };
            with_test_layout(blocks.len(), None, |layout| {
                layout.story = Some(crate::layout::Story {
                    kind: crate::layout::StoryKind::Header {
                        part: std::rc::Rc::from("word/header1.xml"),
                    },
                    numbers: crate::layout::StoryNumbers::on_page(1, 1),
                });
                layout
                    .measure_with_off_grid(
                        paragraph,
                        (&RunProps::default(), &[]),
                        None,
                        (false, para_bidi),
                        &mut super::RunFeatures::default(),
                    )
                    .pieces
                    .iter()
                    .filter_map(crate::lines::run_rtl)
                    .collect()
            })
        };
        let page_rtl_all = concat!(
            r#"<w:r><w:rPr><w:rtl/></w:rPr><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:rPr><w:rtl/></w:rPr><w:instrText> PAGE </w:instrText></w:r>"#,
            r#"<w:r><w:rPr><w:rtl/></w:rPr><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:rPr><w:rtl/></w:rPr><w:t>1</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:rtl/></w:rPr><w:fldChar w:fldCharType="end"/></w:r>"#,
        );
        let page_plain = concat!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText> PAGE </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:t>1</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        );
        // Alone in LTR paragraph: LTR even when all field runs set w:rtl.
        assert_eq!(field_rtl_for(page_rtl_all, false), [false]);
        // Alone in w:bidi paragraph: RTL even when no field run sets w:rtl.
        assert_eq!(field_rtl_for(page_plain, true), [true]);
        // Preceded by w:rtl run in LTR paragraph: inherits RTL.
        let after_rtl = format!(r"<w:r><w:rPr><w:rtl/></w:rPr><w:t>a</w:t></w:r>{page_plain}");
        assert_eq!(field_rtl_for(&after_rtl, false), [true, true]);
        // Preceded by non-w:rtl run in w:bidi paragraph: inherits LTR.
        let after_ltr = format!(r"<w:r><w:t>/</w:t></w:r>{page_plain}");
        assert_eq!(field_rtl_for(&after_ltr, true), [false, false]);
    }
}
