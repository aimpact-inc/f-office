//! Breaking a paragraph into lines.

use f_office_units::scale::THOUSANDTHS;
use f_office_units::{Length, count_factor};

use crate::character_class::CharacterClass;
use crate::kinsoku::{Kinsoku, breaks_between_cells};
use crate::props::{DisplayLineAlign, EastAsianLanguage, EastAsianScript};

use crate::props::{TabKind, TabStop};
use crate::tabs::Tabs;
use crate::text::{
    AUTOMATIC_HYPHEN, FaceIndex, Glyph, LINE_END_HYPHEN, NON_BREAKING_HYPHEN, SOFT_HYPHEN,
    SpaceKind,
};

pub(crate) mod joints;

use joints::JointCounts;

/// The no-break space, U+00A0, which joins the words on both of its sides.
const NO_BREAK_SPACE: char = '\u{a0}';

/// One unit of paragraph content after measuring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// A glyph.
    Glyph(Glyph),
    /// A tab, with the face of its run.
    Tab(Option<FaceIndex>),
    /// A list-label suffix tab (`Suffix::Tab`), with the face of the label's run. Matches a
    /// custom tab stop or hanging indent at `position >= from` rather than strictly `> from`.
    LabelTab(Option<FaceIndex>),
    /// A positional tab, with the face of its run and the stop that it goes to.
    PositionTab(Option<FaceIndex>, TabStop),
    /// A line break inside the paragraph, with the face of its run.
    LineBreak(Option<FaceIndex>),
    /// A page break.
    PageBreak,
    /// A column break.
    ColumnBreak,
    /// A mark without width for the footnote with this number, whose reference is on the line,
    /// carrying the glyph count of an auto-numbered reference (`0` for a custom mark).
    Note(NoteNumber, u16),
    /// A mark without width right after an auto-numbered endnote reference (`w:endnoteReference`)
    /// with this many glyphs on the line.
    Endnote(u16),
    /// A mark without width right after a footnote's own mark (`w:footnoteRef`) with this many
    /// glyphs in the footnote's text.
    NoteMarkEnd(u16),
    /// A mark without width right after an endnote's own mark (`w:endnoteRef`) with this many
    /// glyphs in the endnote's text.
    EndnoteMarkEnd(u16),
    /// A mark without width right after a `FORMDROPDOWN` form field's entry with this many glyphs.
    DropDownEnd(u16),
    /// A mark without width for the anchor of the comment with this index, whose balloon goes
    /// beside the line.
    Comment(CommentIndex),
    /// A mark without width for the anchor of the paragraph's floating drawing with this index,
    /// in the order of the paragraph's content, which is placed down from the line that holds
    /// the mark. [`break_lines`] takes the marks out before it breaks the other pieces, so that
    /// they change no line, and gives each to its line's [`Line::anchors`].
    Anchor(usize),
    /// A zero-width mark attaching a per-line display equation alignment to its line segment.
    /// [`break_lines`] strips it alongside [`Self::Anchor`] before breaking and sets
    /// [`Line::display_align`] on the line(s) of that break segment.
    DisplayLine(DisplayLineAlign),
    /// A mark without width that draws nothing and sizes its line with this face, such as the
    /// reference mark in a comment's text.
    Strut(FaceIndex),
    /// A mark without width at the start of a line after a clearing line break: the line
    /// goes below the floating objects.
    Clear,
    /// The rule of a note separator (`w:separator`), drawn at the strikeout position of the
    /// run's face.
    Rule {
        /// The face of its run.
        face: FaceIndex,
        /// Its length.
        width: Length,
    },
    /// The square of a check box form field, as wide as the single line of its run's face.
    CheckBox {
        /// The face of its run, at the size of the box.
        face: FaceIndex,
        /// Its advance: the single line height of the face.
        width: Length,
    },
    /// Horizontal padding (`border_width + space`) emitted at the start or end of a contiguous
    /// inline character border span on a line.
    BorderPad(Length),
    /// A move of the pieces after it by a length, back when negative, which draws nothing and
    /// keeps the line from breaking there: the places of the parts of a stacked fraction.
    Shift(Length),
    /// The move of an `ADVANCE` field: as [`Piece::Shift`], a move of the pieces after it,
    /// back when negative, which draws nothing. It belongs to the word before it, and the
    /// word ends after it, so the line can break after it but not before it.
    Advance(Length),
    /// The bar of a stacked fraction, which takes no room and runs from its place over its
    /// width, at the axis of its face's size.
    Bar {
        /// The face of the fraction's run.
        face: FaceIndex,
        /// Its length: the width of the wider part.
        width: Length,
    },
    /// A bar over or under an expression of an equation: the bar of a radical over its element,
    /// or the bar of a bar structure over or under its base. It has no advance and runs from
    /// its place over its width, with its top `top` above the baseline of its face and
    /// `thickness` thick, and its line has room for it and for `beyond` above and below it.
    Vinculum {
        /// The face of the root sign as drawn, or of the bar structure's marks.
        face: FaceIndex,
        /// Its length: the width of the element or the base.
        width: Length,
        /// The height of its top above the baseline of its face, on a dot.
        top: Length,
        /// Its thickness.
        thickness: Length,
        /// The room of its line above its top and below its bottom.
        beyond: (Length, Length),
        /// The white space above its top that the box of its structure holds: a radical's
        /// `RadicalExtraAscender`, an overbar's `OverbarExtraAscender`; none for an underbar.
        clear: Length,
        /// The structure whose line it draws, which decides how its thickness takes whole dots.
        of: VinculumOf,
    },
    /// A diagonal strike across a border box (`m:borderBox`): zero advance, connecting the box's
    /// corners from `x` to `x + width` between `bottom` and `top` above the face's baseline.
    Diagonal {
        /// The face of the border box's marks.
        face: FaceIndex,
        /// The horizontal span of the strike.
        width: Length,
        /// The lower edge above the face's baseline.
        bottom: Length,
        /// The upper edge above the face's baseline.
        top: Length,
        /// The stroke thickness.
        thickness: Length,
        /// Whether the strike rises from bottom-left to top-right (`strikeBLTR`); false for
        /// top-left to bottom-right (`strikeTLBR`).
        rising: bool,
    },
    /// An inline object that sits on the baseline, raised or lowered with its run.
    Object {
        /// Its advance.
        width: Length,
        /// Its height, which stands above its bottom.
        height: Length,
        /// How far its run raises its bottom above the baseline (`w:position`), or lowers it
        /// below the baseline when negative.
        raised: Length,
        /// The index of its picture in the layout's pictures, if it shows one.
        picture: Option<usize>,
        /// The index of its shape in the layout's inline drawings, if it shows one.
        drawing: Option<DrawingIndex>,
        /// Whether its run draws an underline, which stands below the object and needs room
        /// below the baseline when the object is alone on its line and taller than its font
        /// line (`UnderlinedObjectRoom`).
        underlined: bool,
        /// Its run's own unshifted face. On a target that sizes inline object lines by the
        /// objects' runs (`ObjectLineMultiple::ObjectRun`, compatibility mode 15 and later), this
        /// face sets the single line of an object-alone line in place of the paragraph mark or
        /// line break, scales multiple spacing below a tall object alone, and expands a text line
        /// when its single line exceeds the text's. `None` where the run has no face, as for a
        /// label's legacy spacer or picture bullet.
        run_face: Option<FaceIndex>,
        /// Whether the object attaches to the word before it with no break opportunity before
        /// the object, while still allowing a break after it: true for single inline VML vector
        /// shapes (`w:pict` without `v:imagedata`, `v:group`, or `o:hr="t"`) and false for inline
        /// pictures, OLE objects, VML groups, horizontal rules, DrawingML (`wp:inline`) shapes,
        /// and list label spacers.
        joins_before: bool,
        /// Whether it is a part of the paragraph's list label: a picture bullet, or the space or
        /// legacy gap after a label.
        label: bool,
    },
}

/// The structure whose line a `Piece::Vinculum` draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VinculumOf {
    /// The bar of a radical, whose thickness is a rule thickness of the math font and takes
    /// whole dots as the target's `MathBarDots` says.
    Radical,
    /// The bar of a bar structure (`m:bar`), whose thickness takes whole dots as a radical's
    /// does. Its structure's box holds the white space above an overbar (`clear`) and below an
    /// underbar (the room below it).
    Bar,
    /// A side or a strike of a border box (`m:borderBox`), whose thickness takes the nearest
    /// dot.
    BorderBox,
}

/// The index of an inline drawing among the drawings of a layout's pass output, which the
/// layout makes when it measures the drawing, and reads when it sizes and draws its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawingIndex(usize);

impl DrawingIndex {
    /// The drawing at `index` in the pass output's list.
    pub(crate) const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Its place in the pass output's list.
    pub(crate) const fn get(self) -> usize {
        self.0
    }
}

/// The index of a comment among the comments in the order of their first references, which
/// the layout makes at a comment's first reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CommentIndex(usize);

impl CommentIndex {
    /// The comment at `index` in the order of references.
    pub(crate) const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Its place in the order of references.
    pub(crate) const fn get(self) -> usize {
        self.0
    }
}

/// The number of a footnote: the place of its ID in the order of the first references of the
/// footnotes, from 0, which a footnote's reference piece names. Its reference and its mark show
/// its label, which the section's numbering of footnotes gives it at its first reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NoteNumber(usize);

impl NoteNumber {
    /// The number of the footnote whose ID has the place `index`, from 0, in the order of the
    /// first references.
    pub(crate) const fn of_index(index: usize) -> Self {
        Self(index)
    }

    /// The place of the footnote's ID in the order of the first references, from 0.
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

/// A piece placed on a line, at an offset from the line start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    /// The piece.
    pub piece: Piece,
    /// Its offset from the line start.
    pub x: Length,
    /// Its advance.
    pub advance: Length,
    /// For a tab, the character that fills its space.
    pub leader: Option<char>,
    /// For a tab, the kind of the stop that it goes to.
    pub tab: Option<TabKind>,
}

/// How a line ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnd {
    /// Where the next word does not fit, or at the end of the paragraph.
    #[default]
    Wrap,
    /// Inside a word that does not fit on a line of its own.
    Split,
    /// At a line break (`w:br`), with the face of its run.
    Break(Option<FaceIndex>),
    /// At a page break, which follows the line.
    PageBreak,
    /// At a column break, which follows the line.
    ColumnBreak,
}

/// A line of a paragraph.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    /// The pieces in order.
    pub placed: Vec<Placed>,
    /// How the line ends.
    pub end: LineEnd,
    /// The decision that kept the line's last word on it.
    pub kept: Option<Fit>,
    /// For a line that ends before a word that does not fit, the decision that moved it to
    /// the next line.
    pub wrapped: Option<Fit>,
    /// Whether this line keeps its final word with a trailing punctuation mark hanging past the
    /// right margin (`w:overflowPunct`), so the line justifies its text before the hanging mark
    /// to the right edge and ends immediately after the mark.
    pub hung: bool,
    /// The anchor marks on the line ([`Piece::Anchor`]), in their order, beside its placed
    /// pieces, which they do not change.
    pub anchors: Vec<LineAnchor>,
    /// The hyphen that the line shows at its end where a word breaks, which the text does not
    /// hold: its last glyph.
    pub hyphen: Option<EndHyphen>,
    /// How many of the spaces at the line's end, from the first, count as its written text:
    /// those that keep the right-to-left level of their runs in a left-to-right paragraph.
    /// Layout sets it when it places the line; 0 for every other line.
    pub written_end_spaces: usize,
    /// Whether this wrapped line of a left-to-right paragraph continues into a right-to-left
    /// letter on the next line in a mode before `RTL_WRAP_SPACE_DROP_MODE`, so UAX #9 resolves
    /// trailing neutrals and kept wrap spaces with a following right-to-left letter.
    pub wraps_into_rtl_letter: bool,
    /// Per-line display alignment override for an equation standing alone on a `w:br`-delimited
    /// line inside a mixed paragraph.
    pub(crate) display_align: Option<DisplayLineAlign>,
}

/// A hyphen that a line shows at its end where a word breaks, which the text does not hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndHyphen {
    /// At an automatic hyphenation point.
    Automatic,
    /// At a soft hyphen, which shows nothing inside a line.
    Soft,
}

/// An anchor mark on a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineAnchor {
    /// How many of the line's placed pieces come before the mark.
    pub at: usize,
    /// The index of the mark's drawing, in the order of the paragraph's content.
    pub drawing: usize,
}

/// What lies on a line before one of its drawn glyphs, in the order of drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    /// Nothing, or only spaces or an inline object: the glyph starts the line.
    Start,
    /// Nothing, and the glyph is the first of a list label.
    Label,
    /// A list label: the glyph is the first of the text after it.
    AfterLabel,
    /// A tab to a left stop, also a default stop or a positional tab that aligns at the left,
    /// also when the tab starts the line.
    Tab,
    /// A tab to a center, right or decimal stop, an aligned tab: the text after it centers on
    /// the stop, ends at it or puts its decimal separator at it.
    AlignedTab,
    /// Spaces that stretch or shrink on a justified line.
    Stretched,
    /// Spaces at their own width.
    Space,
    /// An inline object.
    Object,
    /// A tab before it, whose leader the glyph is a character of: it sits on the leader's grid.
    Leader,
    /// Only the glyph before it.
    Glyph,
}

/// The numbers of one decision whether a word fits on its line, from the start of the line, by
/// which a caller can replay the decision with another rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fit {
    /// The width of the line.
    pub width: Length,
    /// Where the word ends on the line, without the spaces after it.
    pub end: Length,
    /// The width of the word, without the spaces after it.
    pub word: Length,
    /// The width of the spaces on the line before the word, in all.
    pub spaces: Length,
    /// The width of the spaces right before the word.
    pub space: Length,
    /// How many spaces the line holds before the word, in all.
    pub space_count: usize,
    /// How many of them lie right before the word.
    pub last_space_count: usize,
    /// How far past its width a tab stop past the end lets the line run.
    pub room: Length,
    /// How far past its width the line may run for the word: the room, and on a justified
    /// line the shrinking of its spaces.
    pub over: Length,
    /// Whether the spaces of the line may shrink.
    pub shrinks: bool,
    /// What the target's line fit counts past `end`, less what it counts past `width` and the
    /// room of `over`, as a numerator over `params::ADVANCE_PARTS_PER_POINT` in half-EMUs: on a
    /// target whose fit counts in those parts of a point, what the glyphs' own advances cut down
    /// to whole parts add to their advances in half-EMUs (`Glyph::fit_rounding`), from the
    /// place of the line's last tab and with what that place adds (`FitWidth`), less what the
    /// fit counts for the line's limit: the width's nearest whole part, or the end of the room
    /// that a tab gives, where the text that the tab lets the line run on to ends; else zero.
    pub rounding: i64,
}

impl Fit {
    /// Whether the word fits: it ends at most `over` past the line's width, as the target's
    /// line fit counts both, with `rounding`.
    #[must_use]
    pub fn fits(&self) -> bool {
        ends_within(self.end - self.width - self.over, self.rounding)
    }
}

impl Line {
    /// The pieces of `lines` in order, with the breaks that ended them, so that they can be
    /// broken into lines again.
    #[must_use]
    pub fn pieces(lines: &[Self]) -> Vec<Piece> {
        let mut pieces = Vec::new();
        for line in lines {
            if let Some(align) = line.display_align {
                pieces.push(Piece::DisplayLine(align));
            }
            let mut marks = line.anchors.iter().peekable();
            for (index, placed) in line.placed.iter().enumerate() {
                while let Some(mark) = marks.next_if(|mark| mark.at <= index) {
                    pieces.push(Piece::Anchor(mark.drawing));
                }
                pieces.push(placed.piece);
            }
            pieces.extend(marks.map(|mark| Piece::Anchor(mark.drawing)));
            match line.end {
                LineEnd::PageBreak => pieces.push(Piece::PageBreak),
                LineEnd::ColumnBreak => pieces.push(Piece::ColumnBreak),
                LineEnd::Break(face) => pieces.push(Piece::LineBreak(face)),
                LineEnd::Wrap | LineEnd::Split => {}
            }
        }
        pieces
    }

    /// Whether the line is the first of several of its paragraph and holds only a page break,
    /// so that the paragraph starts with a page break and goes on after it.
    #[must_use]
    pub fn starts_with_page_break(&self, index: usize, last: bool) -> bool {
        index == 0 && !last && self.holds_only_page_break()
    }

    /// Whether the line holds nothing and ends at a page break.
    #[must_use]
    pub fn holds_only_page_break(&self) -> bool {
        self.placed.is_empty() && self.end == LineEnd::PageBreak
    }

    /// Whether the line holds no visible pieces (at most sizing struts) and ends at a column break.
    #[must_use]
    pub fn holds_only_column_break(&self) -> bool {
        self.end == LineEnd::ColumnBreak
            && self
                .placed
                .iter()
                .all(|placed| matches!(placed.piece, Piece::Strut(_)))
    }

    /// The index of the first line of a paragraph broken into `lines`: 0, or, when the
    /// paragraph holds more than page breaks, the count of the leading page breaks that
    /// `breaks` puts before its first line: the first of them or all of them.
    #[must_use]
    pub fn first_index(lines: &[Self], breaks: LeadingBreaks) -> usize {
        let leading = lines
            .iter()
            .take_while(|line| line.holds_only_page_break())
            .count();
        if leading == lines.len() {
            return 0;
        }
        breaks.before_first_line(leading)
    }

    /// Whether a page or column break follows the line.
    #[must_use]
    pub const fn breaks_page_or_column(&self) -> bool {
        matches!(self.end, LineEnd::PageBreak | LineEnd::ColumnBreak)
    }
}

impl Line {
    /// The width up to the end of the last glyph that is not a trailing space.
    #[must_use]
    pub fn width(&self) -> Length {
        self.end_of(self.written())
    }

    /// The width that the line's alignment counts: its width ([`Self::width`]) with what the fit
    /// test counts beside the advances of its written pieces, but the fit differences of their
    /// glyphs ([`aligned_counted`]).
    #[must_use]
    pub fn fit_width(&self) -> Length {
        self.fit_end_of(self.written())
    }

    /// The width that the fit test needs for the line: its width ([`Self::width`]) with all that
    /// the test counts beside the advances of its written pieces ([`counted`]), the fit
    /// differences of their glyphs too. A line whose glyphs fit narrower than they draw can be
    /// wider than this.
    #[must_use]
    pub fn tested_width(&self) -> Length {
        self.end_counting(self.written(), counted)
    }

    /// Where the first `pieces` pieces of the line end with what the line's alignment counts
    /// beside their advances since the last tab or the line's start ([`aligned_counted`]), from
    /// the line's start.
    #[must_use]
    pub fn fit_end_of(&self, pieces: usize) -> Length {
        self.end_counting(pieces, aligned_counted)
    }

    /// Where the first `pieces` pieces of the line end with what `beside` gives for each piece
    /// since the last tab or the line's start, from the line's start.
    fn end_counting(&self, pieces: usize, beside: fn(&Piece) -> Length) -> Length {
        let prefix = self.placed.get(..pieces).unwrap_or_default();
        let after_tab = prefix
            .iter()
            .rposition(|p| {
                matches!(
                    p.piece,
                    Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
                )
            })
            .map_or(0, |i| i + 1);
        self.end_of(pieces)
            + prefix
                .iter()
                .skip(after_tab)
                .map(|p| beside(&p.piece))
                .sum()
    }

    /// The number of pieces before the line's trailing spaces: the pieces of its written
    /// text.
    #[must_use]
    pub fn written(&self) -> usize {
        self.last_visible().map_or(0, |last| last + 1)
    }

    /// Where the first `pieces` pieces of the line end, from the line's start.
    #[must_use]
    pub fn end_of(&self, pieces: usize) -> Length {
        pieces
            .checked_sub(1)
            .and_then(|last| self.placed.get(last))
            .map_or(Length::ZERO, |p| p.x + p.advance)
    }

    /// Whether the line holds text of a run without `w:rtl`: a glyph of such a run that is
    /// not a space.
    #[must_use]
    pub fn holds_left_to_right_text(&self) -> bool {
        self.placed
            .iter()
            .any(|p| !is_space(&p.piece) && run_rtl(&p.piece) == Some(false))
    }

    /// Whether the line holds text of a run with `w:rtl`: a glyph of such a run that is
    /// not a space.
    #[must_use]
    pub(crate) fn holds_right_to_left_text(&self) -> bool {
        self.placed
            .iter()
            .any(|p| !is_space(&p.piece) && run_rtl(&p.piece) == Some(true))
    }

    /// The index of the last piece that is not a trailing space, of text or of an operator
    /// where an equation breaks, or of the last space at the line's end that counts as its
    /// written text ([`Self::written_end_spaces`]).
    #[must_use]
    pub fn last_visible(&self) -> Option<usize> {
        let last = self
            .placed
            .iter()
            .rposition(|p| !is_trailing_space(&p.piece) && !is_operator_space(&p.piece))?;
        let spaces = self.placed.len() - 1 - last;
        Some(last + self.written_end_spaces.min(spaces))
    }

    /// The index of the first piece whose spaces a justified line may stretch: the first piece
    /// that is not a space, so that spaces at the start of the line keep their width.
    #[must_use]
    pub fn first_stretched(&self) -> usize {
        let after_tab = self
            .placed
            .iter()
            .rposition(|p| {
                matches!(
                    p.piece,
                    Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
                )
            })
            .map_or(0, |i| i + 1);
        let rest = self.placed.get(after_tab..).unwrap_or(&[]);
        after_tab
            + rest
                .iter()
                .position(|p| !is_space(&p.piece))
                .unwrap_or(rest.len())
    }

    /// Whether `piece` at `logical_index` is a space adjusted by justification (stretched when
    /// `!shrinking`, or shrunk when `shrinking`), given the logical
    /// `(first_stretched, last_visible)` bounds of the line.
    #[must_use]
    pub(crate) fn is_adjusted_space(
        piece: &Piece,
        logical_index: usize,
        (first, visible): (usize, Option<usize>),
        shrinking: bool,
    ) -> bool {
        let adjusts = if shrinking {
            shrinks_space(piece)
        } else {
            stretches(piece)
        };
        adjusts && logical_index >= first && visible.is_some_and(|v| logical_index <= v)
    }

    /// Whether `piece` at `logical_index` is a space stretched by positive justification, given
    /// the logical `(first_stretched, last_visible)` bounds of the line.
    #[must_use]
    pub(crate) fn is_stretched_space(
        piece: &Piece,
        logical_index: usize,
        bounds: (usize, Option<usize>),
    ) -> bool {
        Self::is_adjusted_space(piece, logical_index, bounds, false)
    }

    /// Stretched spaces on this line and their Phase-1 width-share rooms under
    /// [`crate::params::STRETCH_BY_WIDTH`] (when `stretch` holds, or when shrinking without
    /// legacy `kern`-table kerning) or [`crate::params::JUSTIFIED_SPACE_SHRINK`] (when shrinking
    /// with legacy kerning).
    ///
    /// `is_stretched` selects stretched pieces by `(piece, index)` so callers on a bidi-reordered
    /// visual line can apply logical bounds; `legacy_kerning` gives each piece's legacy `kern`
    /// adjustment.
    pub(crate) fn stretched_space_rooms(
        &self,
        stretch: bool,
        mut is_stretched: impl FnMut(&Piece, usize) -> bool,
        mut legacy_kerning: impl FnMut(Piece) -> Length,
    ) -> SpaceStretchRooms {
        let raw: Vec<(usize, i128, i128)> = self
            .placed
            .iter()
            .enumerate()
            .filter(|&(index, placed)| is_stretched(&placed.piece, index))
            .map(|(index, placed)| {
                (
                    index,
                    i128::from(placed.advance.units()),
                    i128::from(legacy_kerning(placed.piece).units()),
                )
            })
            .collect();
        let has_legacy_kern = raw.iter().any(|&(_, _, kern)| kern != 0);
        let (part, whole) = if !stretch && has_legacy_kern {
            (
                i128::from(crate::params::JUSTIFIED_SPACE_SHRINK),
                i128::from(f_office_units::scale::THOUSANDTHS),
            )
        } else {
            let (p, w) = crate::params::STRETCH_BY_WIDTH;
            (i128::from(p), i128::from(w))
        };
        let spaces: Vec<(usize, i128)> = raw
            .into_iter()
            .map(|(index, advance, kern)| {
                let room = if has_legacy_kern {
                    let nominal = advance - kern;
                    if stretch {
                        (part * nominal - whole * kern).max(0)
                    } else {
                        (part * nominal + whole * kern).max(0)
                    }
                } else {
                    part * advance
                };
                (index, room)
            })
            .collect();
        let total = spaces.iter().map(|&(_, room)| room).sum();
        SpaceStretchRooms {
            spaces,
            total,
            whole,
        }
    }
}

/// Stretched spaces on a justified line and their Phase-1 width-share rooms scaled by `whole` so
/// each room stays exact in integer arithmetic.
pub(crate) struct SpaceStretchRooms {
    /// `(piece_index, scaled_room)` for each stretched space.
    pub(crate) spaces: Vec<(usize, i128)>,
    /// Sum of `scaled_room` across `spaces`.
    pub(crate) total: i128,
    /// Common denominator by which each room and `total` are scaled.
    pub(crate) whole: i128,
}

impl SpaceStretchRooms {
    /// Total Phase-1 stretch cap across all stretched spaces on the line.
    pub(crate) fn cap(&self) -> Length {
        if self.total <= 0 || self.whole <= 0 {
            return Length::ZERO;
        }
        Length::from_units(i64::try_from(self.total / self.whole).unwrap_or(0))
    }
}

/// Where the line breaker has met Thai text on the line that it fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThaiText {
    /// Neither on the line nor in the word that it tests.
    None,
    /// In the word that the line tests only.
    InWord,
    /// On the line.
    OnLine,
}

/// Whether `piece` is a glyph of the Thai block.
fn is_thai(piece: &Piece) -> bool {
    matches!(piece, Piece::Glyph(glyph) if CharacterClass::Thai.contains(glyph.ch))
}

/// The widths and tab settings that line breaking needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The width of the first line.
    pub first_width: Length,
    /// The width of the other lines.
    pub width: Length,
    /// The width of the text area of the column or cell, from the column edge: where the
    /// lines would end without a right indent.
    pub area_width: Length,
    /// The distance from the column edge to the start of the first line.
    pub first_start: Length,
    /// The distance from the column edge to the start of the other lines.
    pub start: Length,
    /// The tab stops.
    pub tabs: Tabs,
    /// How much each space on a justified line may shrink so that one more word fits.
    pub shrink: Shrink,
    /// Whether a line that holds a Thai character, with the word that it tests, keeps its
    /// spaces from shrinking ([`Frame::shrink`]).
    pub thai_keeps_spaces: bool,
    /// Which spaces at the end of a word count in the word's fit ([`Breaker::fitted_end_spaces`]).
    pub end_space_fit: EndSpaceFit,
    /// The characters that may not start or end a line of East Asian text, or `None` for text
    /// without an East Asian language, which breaks only where Latin text does.
    pub kinsoku: Option<Kinsoku>,
    /// Which characters make a run of white space beside them a joined space run, which keeps
    /// the words on both of its sides on one line, as from compatibility mode
    /// [`JOINED_SPACE_MODE`](crate::params::JOINED_SPACE_MODE).
    pub joined_spaces: JoinedSpaces,
    /// What the target's line breaking does with tabs and footnote references.
    pub breaking: LineBreaking,
    /// Whether the limit of [`LineBreaking::ends_aligned_text`] also holds for a stop at or past
    /// the line's end; where it does not, the text after such a stop keeps its place at the stop and the
    /// line runs on to where it ends.
    pub limits_past_end: bool,
    /// How far the blank halves of the punctuation on a justified line of East Asian text may
    /// shrink so that more text fits, or `None` where punctuation keeps its width.
    pub punctuation: Option<Compression>,
    /// Whether shrinkable spaces shrink down to a quarter of their scaled face size on every
    /// alignment under pre-mode-15 `compressPunctuation` (or `compressPunctuationAndJapaneseKana`).
    pub ea_space_shrink: EastAsianSpaceShrink,
    /// How a line may end at an automatic hyphenation point ([`AUTOMATIC_HYPHEN`]), or `None`
    /// where the paragraph's words have none.
    pub hyphenation: Option<Hyphenation>,
    /// What line breaking does when a trailing mark of [`Kinsoku::hangs`] overflows a line whose
    /// preceding pieces fit (`w:overflowPunct`).
    pub overflow_punct: OverflowPunct,
    /// What line breaking does when the first word of a line is wider than the line itself.
    pub word_overflow: WordOverflow,
}

/// What line breaking does when the first word of a line is wider than the line itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WordOverflow {
    /// Split the overflowing word across lines character by character.
    #[default]
    Split,
    /// Keep the overflowing word whole on the line (unbroken `wrap="none"` /
    /// `mso-wrap-style:none` text boxes).
    KeepWhole,
}

/// Whether pre-mode-15 `compressPunctuation` shrinks spaces down to a quarter of their scaled
/// face size on every alignment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EastAsianSpaceShrink {
    /// No pre-mode-15 East Asian space shrinking.
    #[default]
    Off,
    /// Shrink each shrinkable space down to `scaled_face_size / 4` on every alignment.
    QuarterFace,
}

/// What line breaking does when a trailing mark of [`Kinsoku::hangs`] overflows a line whose
/// preceding pieces fit (`w:overflowPunct`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverflowPunct {
    /// Disabled: wrap the word instead of hanging the trailing mark.
    #[default]
    Off,
    /// Keep the word on the line with its trailing mark hanging past the right margin
    /// ([`Line::hung`]).
    Hang,
}

/// Which spaces at the end of a word count in the word's fit on a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EndSpaceFit {
    /// None: a word fits without the spaces at its end, which hang past the line's width.
    #[default]
    WithoutSpaces,
    /// On a line that already holds text of a run without `w:rtl`, the right-to-left spaces at
    /// the word's end, from the first: the spaces of runs with `w:rtl`, and, on a line that
    /// already holds a left-to-right letter, after a word that ends with a right-to-left letter
    /// before a word that starts with one, the spaces between them, whether or not their runs
    /// have `w:rtl`. The spaces of runs with `w:rtl` keep their runs' right-to-left level when
    /// the line ends after them, and the line holds them as written text. A justified line
    /// counts all of them as its spaces ([`Breaker::shrink_over`]).
    WithRightToLeftSpaces,
}

impl EndSpaceFit {
    /// Whether the fit counts the spaces between right-to-left letters on `line`: where it
    /// counts right-to-left spaces, on a line that already holds a left-to-right letter.
    fn between_letters(self, line: &Line) -> bool {
        self == Self::WithRightToLeftSpaces
            && line
                .placed
                .iter()
                .filter_map(|p| run_glyph(&p.piece))
                .any(|glyph| left_to_right(glyph.ch))
    }
}

/// The spaces at the end of a word that count in its fit ([`EndSpaceFit`]): their width, how
/// many there are, and how far they may shrink in all.
#[derive(Clone, Copy, Debug, Default)]
struct EndSpaces {
    width: Length,
    /// What the line fit counts beside `width` ([`fit_rounding`]).
    rounding: i64,
    count: usize,
    shrink: Length,
    /// Whether the word starts with a right-to-left letter.
    starts_right_to_left: bool,
}

/// How a paragraph's lines may end at the automatic hyphenation points of its words. A word
/// that does not fit breaks at its last point whose part, with the hyphen, fits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hyphenation {
    /// The hyphenation zone where it holds: a word is hyphenated only when the room that the
    /// line leaves for it is wider than the zone. `None` where the zone does not hold.
    pub zone: Option<Length>,
    /// The most lines in a row that may end at an automatic point, or `None` for no limit.
    pub limit: Option<std::num::NonZeroUsize>,
}

/// What the target's line breaking does with the text after a tab, with a footnote reference's
/// mark and with a paragraph's leading page breaks, which a frame carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineBreaking {
    /// Whether the text after a tab to a right, center or decimal stop that would end past its
    /// limit ends there instead; otherwise it runs past.
    pub ends_aligned_text: bool,
    /// Whether a footnote reference's mark is text of its word, so that a line breaks after it
    /// only where its last glyph and the next piece allow a break.
    pub note_reference_in_word: bool,
    /// Whether a tab whose next stop is a custom left stop past the line's end goes to the
    /// line's end; otherwise it goes to its stop.
    pub left_stops_to_line_end: bool,
    /// Which of a paragraph's leading page breaks come before its first line, which takes the
    /// first line's start and width; the lines before it take those of the other lines.
    pub leading_breaks: LeadingBreaks,
    /// Whether a paragraph that ends with a page break keeps an empty trailing line for its
    /// paragraph mark (`w:splitPgBreakAndParaMark` below `SPLIT_MARK_IGNORED_MODE`).
    pub page_break_mark: PageBreakMark,
    /// Which dashes allow a line break immediately after them inside a word.
    pub dash_break: DashBreak,
    /// What line breaking does with trailing spaces after an inline object that already overflowed
    /// the line width.
    pub overflow_object_spaces: OverflowObjectSpaces,
    /// What line breaking does with extra trailing spaces past the line width
    /// (`w:wrapTrailSpaces` below compatibility mode 15).
    pub trail_spaces: TrailSpaces,
    /// How far a line runs on after a tab to a stop past its end, and where a tab after aligned
    /// text goes whose next stop lies past the end.
    pub past_end_tabs: PastEndTabs,
    /// What a line does with text at a right, center or decimal stop at or past its end that
    /// would end past its end, when a tab follows the text.
    pub past_end_text: PastEndText,
    /// How the line fit takes the line's width and its tabs' stops.
    pub fit_width: FitWidth,
}

/// How the line fit takes the width of a line, which it compares with where the text that it
/// tests ends, and the stops of its tabs, from which the text after them counts, with what the
/// glyphs count beside their advances ([`Glyph::fit_rounding`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FitWidth {
    /// The width and the stops as F-Office keeps them, in half-EMUs.
    #[default]
    Exact,
    /// A width or a stop's distance from the line's start of whole twips at its nearest whole
    /// part of `params::ADVANCE_PARTS_PER_POINT` of a point, a half up; another length as
    /// F-Office keeps it. Text that a tab aligns at its stop or at its limit ends there.
    NearestPart,
}

/// What a line does with the text after a tab to a right, center or decimal stop at or past the
/// line's end that would end past the line's end, when a tab follows the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PastEndText {
    /// The text stays whole on the line: where it would end past its limit it ends there
    /// instead ([`LineBreaking::ends_aligned_text`]), and the tab after it starts the next line.
    #[default]
    StaysWhole,
    /// The line breaks at the text's last space: the rest of the text ends at its stop, or at
    /// the line's end where the stop lies past it, and the text's last word starts the next
    /// line with the tab and what follows it. Text without a space starts the next line whole,
    /// with the tab before it.
    Breaks,
    /// As [`Self::Breaks`], where text that ends exactly at the line's end also counts as
    /// ending past it.
    BreaksAtEnd,
}

impl PastEndText {
    /// This rule where text that ends exactly at the line's end counts as ending past it when
    /// `ties` is true: [`Self::BreaksAtEnd`] in place of [`Self::Breaks`].
    #[must_use]
    pub fn with_ties(self, ties: bool) -> Self {
        match self {
            Self::Breaks if ties => Self::BreaksAtEnd,
            other => other,
        }
    }
}

/// How far a line runs on after a tab to a stop past its end, and where a tab after aligned text
/// goes whose next stop lies past the end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PastEndTabs {
    /// Up to the stop: a word after it that ends past the stop starts the next line, and a tab
    /// to a default stop past the end starts the next line wherever it stands.
    #[default]
    EndAtStop,
    /// With all its text up to [`PAST_END_LINE_LIMIT`](crate::params::PAST_END_LINE_LIMIT) from
    /// the column edge, past which a word starts the next line; and a tab right after text that
    /// a right or a decimal stop places goes to its next stop on its line also when that is a
    /// default stop past the end.
    RunOn,
}

/// What line breaking does with trailing spaces past the line width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrailSpaces {
    /// Hang all trailing spaces past the line end (`w:wrapTrailSpaces` absent or mode 15+).
    #[default]
    Hang,
    /// Keep the first trailing space after a word on its line and wrap subsequent trailing spaces
    /// past the line width onto the next line (`w:wrapTrailSpaces` before mode 15).
    Wrap,
}

/// What line breaking does with trailing spaces after an inline object that already overflowed
/// the line width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverflowObjectSpaces {
    /// Wrap trailing spaces onto a continuation line (before compatibility mode 15).
    #[default]
    Wrap,
    /// Keep trailing spaces on the overflowing object's line (compatibility mode 15 and later).
    Keep,
}

/// Which dashes allow a line break immediately after them inside a non-East-Asian word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DashBreak {
    /// Hyphen-minus (`-`), U+2010 HYPHEN, en dash (`–`) and em dash (`—`).
    #[default]
    All,
    /// Only U+2010 HYPHEN and en dash (`–`): pre-mode-15 documents with East Asian
    /// `compressPunctuation` and an East Asian default font keep hyphen-minus (`-`) and em dash
    /// (`—`) attached to the following non-East-Asian glyph.
    HyphenAndEnDash,
}

/// Whether a paragraph ending with a page break keeps a trailing empty line for its paragraph mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageBreakMark {
    /// Drop the trailing empty line after a page break at the end of a paragraph.
    #[default]
    Dropped,
    /// Keep the trailing empty line at the top of the next page (`w:splitPgBreakAndParaMark`).
    Kept,
}

/// Which of the page breaks that start a paragraph come before its first line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LeadingBreaks {
    /// None: the first line is the first break's line.
    #[default]
    None,
    /// The first: the line after it is the first line, also when it holds the next break.
    First,
    /// All: the first line is the first line that does not hold only a page break.
    All,
}

impl LeadingBreaks {
    /// How many of a paragraph's `leading` page breaks come before its first line.
    #[must_use]
    pub fn before_first_line(self, leading: usize) -> usize {
        match self {
            Self::None => 0,
            Self::First => leading.min(1),
            Self::All => leading,
        }
    }
}

impl Frame {
    /// The start and the width of the first line or of another line in a column `column`
    /// wide, from the column's left edge. The frame's starts lie at the side where the lines
    /// start, which is the right side of a right-to-left paragraph, so there they mirror across
    /// the column, and the indents swap sides on the page.
    #[must_use]
    pub fn on_page(&self, first: bool, column: Length, right_to_left: bool) -> (Length, Length) {
        let (start, width) = if first {
            (self.first_start, self.first_width)
        } else {
            (self.start, self.width)
        };
        if right_to_left {
            (column - start - width, width)
        } else {
            (start, width)
        }
    }
}

/// The full-width exclamation mark, which carries a blank right half in Simplified Chinese only.
const EXCLAMATION_MARK: char = '\u{FF01}';

/// Which trailing full-width closing punctuation marks may trim their blank right half
/// (`0.5 em`) to fit at the end of a line under `compressPunctuation` before
/// `TRAILING_PUNCTUATION_TRIM_MODE`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrailingTrim {
    /// No trailing closing-mark blank-half trim.
    #[default]
    None,
    /// Any full-width closing mark ([`closing_mark`]) trims its trailing blank right half.
    Closing,
    /// The closing marks of [`BlankMarks::Japanese`] except those centered in Japanese
    /// ([`japanese_centered_mark`]).
    NonJapaneseCentered,
    /// The closing marks of [`BlankMarks::Traditional`] except those centered in Traditional
    /// Chinese ([`centered_mark`]).
    NonTraditionalCentered,
}

/// Which full-width punctuation marks carry a blank half that compressed punctuation shrinks or
/// trims, by the script of the paragraph's punctuation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlankMarks {
    /// Every closing mark ([`closing_mark`]) and opening mark ([`opening_mark`]): Simplified
    /// Chinese and the other scripts.
    #[default]
    All,
    /// The closing and opening marks but the exclamation mark, and the middle dot: Japanese.
    Japanese,
    /// The closing and opening marks but the exclamation mark: Traditional Chinese.
    Traditional,
}

impl BlankMarks {
    /// The marks of a paragraph whose punctuation is of the script `script`.
    #[must_use]
    pub fn of(script: Option<crate::props::EastAsianScript>) -> Self {
        match script {
            Some(crate::props::EastAsianScript::Japanese) => Self::Japanese,
            Some(crate::props::EastAsianScript::Traditional) => Self::Traditional,
            _ => Self::All,
        }
    }

    /// Whether `ch` carries a blank half after it: a closing mark, the Latin-1 middle dot (`·`)
    /// in Simplified Chinese, and the Katakana middle dot (`・`) in Japanese. The exclamation
    /// mark has none in Japanese and Traditional Chinese.
    #[must_use]
    pub fn closing(self, ch: char) -> bool {
        match self {
            Self::All => closing_mark(ch) || ch == '\u{00B7}',
            Self::Japanese => (closing_mark(ch) && ch != EXCLAMATION_MARK) || middle_dot(ch),
            Self::Traditional => closing_mark(ch) && ch != EXCLAMATION_MARK,
        }
    }

    /// Whether `ch` carries a blank half: [`Self::closing`], or an opening mark.
    fn has_half(self, ch: char) -> bool {
        self.closing(ch) || opening_mark(ch)
    }
}

impl TrailingTrim {
    /// Whether `ch` carries an unsplit trailing blank right half that trims at line end.
    #[must_use]
    pub fn trims(self, ch: char) -> bool {
        match self {
            Self::None => false,
            Self::Closing => BlankMarks::All.closing(ch),
            Self::NonJapaneseCentered => {
                BlankMarks::Japanese.closing(ch) && !japanese_centered_mark(ch)
            }
            Self::NonTraditionalCentered => {
                BlankMarks::Traditional.closing(ch) && !centered_mark(ch)
            }
        }
    }
}

/// How a line with compressed punctuation chooses between shrinking the blank halves of its
/// punctuation marks so that the next word fits and stretching its gaps without the word: it
/// shrinks when the shrink per blank half is at most `ratio` times the stretch per gap of the line
/// without the word (`0` on non-justified lines). Before `TRAILING_PUNCTUATION_TRIM_MODE`, a
/// trailing closing mark matched by `trailing_trim` also gives up its own blank right half
/// directly at line end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Compression {
    /// How many times the stretch per gap each blank half may shrink on a justified line: a whole
    /// multiple, or `0` on non-justified lines.
    pub ratio: i64,
    /// Which marks carry a blank half, by the script of the paragraph's punctuation.
    pub marks: BlankMarks,
    /// Which trailing closing marks trim their blank right half at line end.
    pub trailing_trim: TrailingTrim,
    /// How far the blank halves may shrink in all.
    pub cap: ShrinkCap,
}

/// How far the blank halves of a line's punctuation marks may shrink in all, so that the line
/// takes its next word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShrinkCap {
    /// Each blank half by at most half the em of its mark, and all of them by at most
    /// [`Compression::ratio`] times the stretch per gap of the line without the word.
    #[default]
    EachHalf,
    /// All of them by at most their whole width, whatever the line without the word would
    /// stretch; but the line runs past its width by more than half the word's em only when the
    /// word starts at least its lead before the width ([`ShrinkCap::reach`]). A closing mark that
    /// ends the line without giving up its blank right half there adds no half, unless it is a
    /// Traditional Chinese mark that stands in the middle of its em and ends a paragraph that
    /// hangs no mark, and an opening mark that starts or ends the line adds none. Such a
    /// Traditional Chinese mark at the end of a paragraph never hangs past the margin
    /// ([`OverflowPunct::Hang`]): the line shrinks its marks to keep it, or wraps its word.
    /// Inside the paragraph, where its word would hang it, the mark stays within the line when
    /// the line's marks, its own blank quarters among them, can take the overrun
    /// ([`WordPlace::Hanging`]).
    Line,
}

impl ShrinkCap {
    /// The most that a line may run past its width for `word` in all, when `mark_em` is the em
    /// of the line's widest mark and `prev_half` is half the advance of the piece placed
    /// immediately before `word` (with no intervening space): under [`ShrinkCap::Line`], a single
    /// non-hanging glyph reaches at most `prev_half` (capped at its width), or half the word's em
    /// when `prev_half` is `None`; otherwise half the word's em or `width - lead` when that is
    /// more.
    fn reach_pieces(word: &[Piece], keep_trailing_spaces: bool) -> Option<&[Piece]> {
        if keep_trailing_spaces {
            (!word.is_empty()).then_some(word)
        } else {
            let end = word.iter().rposition(|piece| !is_trailing_space(piece))?;
            word.get(..=end)
        }
    }

    fn reach(
        self,
        word: &[Piece],
        mark_em: Length,
        prev_half: Option<Length>,
        keep_trailing_spaces: bool,
    ) -> Option<Length> {
        let pieces = Self::reach_pieces(word, keep_trailing_spaces)?;
        match self {
            Self::Line => {
                let em_of = |g: &Glyph| {
                    g.punctuation_half
                        .full_em(g.advance - g.trailing_auto_space)
                };
                let half = pieces
                    .iter()
                    .find_map(|piece| match piece {
                        Piece::Glyph(g) if CharacterClass::FullWidthCell.contains(g.ch) => {
                            Some(em_of(g))
                        }
                        _ => None,
                    })
                    .unwrap_or(mark_em)
                    .div_toward_zero(2);
                let first = pieces.iter().find_map(|piece| match piece {
                    Piece::Glyph(g) => Some(g),
                    _ => None,
                });
                let lead = match first {
                    Some(g) if g.punctuation_half.is_open() && hangs_in_its_script(g) => {
                        Length::ZERO
                    }
                    Some(g) if CharacterClass::FullWidthCell.contains(g.ch) => {
                        em_of(g).div_toward_zero(2)
                    }
                    Some(g) => g.advance - g.trailing_auto_space,
                    None => Length::ZERO,
                };
                let end_adjust = match pieces.last() {
                    Some(Piece::Glyph(g)) => {
                        g.punctuation_half.taken_at_line_end(false) - g.trailing_auto_space
                    }
                    _ => Length::ZERO,
                };
                let width: Length = pieces.iter().map(advance).sum::<Length>() + end_adjust;
                if pieces.len() == 1
                    && lead > Length::ZERO
                    && let Some(prev_half) = prev_half
                {
                    return Some(prev_half.min(width));
                }
                Some(half.max(width - lead))
            }
            Self::EachHalf => None,
        }
    }

    /// The pieces of `word` whose blank halves count: all of them, or under [`ShrinkCap::Line`]
    /// those before a closing or opening mark that ends the word, since the line would end with
    /// that mark; but a Traditional Chinese mark that stands in the middle of its em counts, with
    /// both its blank quarters, where it ends the paragraph or would hang
    /// ([`gives_quarters`]).
    fn counted(self, word: &[Piece], marks: BlankMarks, place: WordPlace) -> &[Piece] {
        let end = word.iter().rposition(|piece| !is_trailing_space(piece));
        match (
            self,
            end.and_then(|end| word.get(end).map(|piece| (end, piece))),
        ) {
            (Self::Line, Some((end, Piece::Glyph(mark))))
                if mark.punctuation_half.unshorten_at_line_end(false).is_open()
                    && (closing_mark(mark.ch) || opening_mark(mark.ch))
                    && !gives_quarters(mark.ch, marks, place) =>
            {
                word.get(..end).unwrap_or(&[])
            }
            _ => word,
        }
    }
}

/// Where a word stands in its paragraph, which decides whether the mark that ends it gives its
/// blank half under [`ShrinkCap::Line`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordPlace {
    /// Pieces other than spaces follow the word in its paragraph, or the paragraph may hang a
    /// mark past the margin ([`OverflowPunct::Hang`]), where a mark that ends the paragraph keeps
    /// its box within the line as one inside it does.
    Inside,
    /// Nothing but spaces follows the word in a paragraph that hangs no mark.
    ParagraphEnd,
    /// The word would hang its last mark past the margin, and the line measures whether that
    /// mark may stay within it instead ([`Breaker::stays_within`]).
    Hanging,
    /// The prefix of a word immediately before a hanging punctuation mark that stays on the same
    /// line ([`Breaker::fits_before_hang`]); its last glyph is not split from that mark.
    BeforeHang,
}

impl WordPlace {
    /// The place of a word that ends its paragraph or not, in a paragraph whose trailing marks
    /// do what `overflow` says.
    fn of(ends_paragraph: bool, overflow: OverflowPunct) -> Self {
        if overflow != OverflowPunct::Hang && ends_paragraph {
            Self::ParagraphEnd
        } else {
            Self::Inside
        }
    }
}

/// Whether `ch`, the mark that ends a word at `place`, gives both its blank quarters to the line
/// under [`ShrinkCap::Line`]: a Traditional Chinese mark that stands in the middle of its em
/// ([`centered_mark`]) at the end of its paragraph or where its word would hang it.
fn gives_quarters(ch: char, marks: BlankMarks, place: WordPlace) -> bool {
    matches!(place, WordPlace::ParagraphEnd | WordPlace::Hanging)
        && marks == BlankMarks::Traditional
        && centered_mark(ch)
}

/// The blank halves of the punctuation marks of some pieces: how many, the advance of the
/// widest mark, and the summed full em of those marks. The blank half of a closing mark is its
/// right half, that of an opening mark its left half, and in Japanese that of a middle dot its
/// two blank quarters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Halves {
    /// How many blank halves there are.
    pub count: usize,
    /// The advance of the widest of their marks.
    pub em: Length,
    /// The summed full em of their marks (`total_em / 2` is the total blank-half capacity).
    pub total_em: Length,
}

impl Halves {
    /// The blank halves among `pieces`. When `unshorten_last` is `Some(restore_closed)`, treats
    /// the last non-space glyph as un-kerned at a line end.
    fn of_with_end(pieces: &[Piece], marks: BlankMarks, unshorten_last: Option<bool>) -> Self {
        let last_non_space = unshorten_last.and_then(|restore| {
            pieces
                .iter()
                .rposition(|p| !is_trailing_space(p))
                .map(|idx| (idx, restore))
        });
        pieces
            .iter()
            .enumerate()
            .fold(Self::default(), |halves, (idx, piece)| match piece {
                Piece::Glyph(g)
                    if !g.label
                        && (match last_non_space {
                            Some((last, restore)) if idx == last => {
                                g.punctuation_half.unshorten_at_line_end(restore)
                            }
                            _ => g.punctuation_half,
                        })
                        .is_open()
                        && marks.has_half(g.ch)
                        && g.east_asian_language
                            != Some(EastAsianLanguage::Script(EastAsianScript::Korean)) =>
                {
                    let em = g.punctuation_half.full_em(g.advance);
                    Self {
                        count: halves.count + 1,
                        em: halves.em.max(em),
                        total_em: halves.total_em + em,
                    }
                }
                _ => halves,
            })
    }

    /// The blank halves among `pieces`.
    fn of(pieces: &[Piece], marks: BlankMarks) -> Self {
        Self::of_with_end(pieces, marks, None)
    }

    /// These blank halves and `other`.
    fn and(self, other: Self) -> Self {
        Self {
            count: self.count + other.count,
            em: self.em.max(other.em),
            total_em: self.total_em + other.total_em,
        }
    }
}

/// Stretch geometry of the current line when breaking before the next word: remaining room,
/// stretched gap count, whether plain ASCII spaces stretch, their Phase-1 half-width capacity,
/// and the count of East Asian full-width-adjacent gaps.
#[derive(Clone, Copy, Debug)]
struct LineStretch {
    room: Length,
    gaps: i64,
    has_spaces: bool,
    space_cap: Length,
    cjk_gaps: i64,
}

impl Compression {
    /// How far a line may run past its width for the next word, when the line with the word has
    /// the blank halves `halves`, and the line without it leaves `room` to stretch over `gaps`
    /// gaps. The halves shrink by at most what [`ShrinkCap`] lets them.
    #[cfg(test)]
    #[must_use]
    pub fn over(self, halves: Halves, (room, gaps): (Length, i64)) -> Length {
        self.over_with_auto(
            halves,
            (Length::ZERO, 0, Length::ZERO, 0, halves.em),
            LineStretch {
                room,
                gaps,
                has_spaces: false,
                space_cap: Length::ZERO,
                cjk_gaps: gaps,
            },
        )
    }

    /// How far a line may run past its width for a candidate word with total shrink capacity
    /// `shrink_cap` under [`ShrinkCap::EachHalf`], combining Phase-1 plain-space stretch
    /// (`space_cap`), Phase-2 automatic-space stretch (`auto_short`), and Phase-3 full-width gap
    /// stretch (`(cjk_gaps - auto_short_count) * em / (2 * ratio)`).
    fn each_half_elasticity(
        self,
        shrink_cap: Length,
        (auto_short, auto_short_count, em): (Length, usize, Length),
        stretch: LineStretch,
    ) -> Length {
        if self.ratio <= 0 || stretch.room <= Length::ZERO || shrink_cap <= Length::ZERO {
            return Length::ZERO;
        }
        let cjk_gaps = if stretch.has_spaces {
            stretch.cjk_gaps
        } else {
            stretch.gaps
        };
        let other_gaps = (cjk_gaps - count_factor(auto_short_count)).max(0);
        let scale = i128::from(2 * self.ratio);
        let phase12 = if stretch.has_spaces {
            stretch.space_cap + auto_short
        } else {
            auto_short
        };
        let num = i128::from(stretch.room.units()) * i128::from(shrink_cap.units()) * scale;
        let den =
            i128::from(phase12.units()) * scale + i128::from(other_gaps) * i128::from(em.units());
        if den <= 0 {
            return Length::ZERO;
        }
        let allowed = Length::from_units(i64::try_from(num / den).unwrap_or(i64::MAX));
        shrink_cap.min(allowed)
    }

    /// How far a line may run past its width for the next word when East Asian automatic spaces
    /// (`w:autoSpaceDE` / `w:autoSpaceDN`) sum to `auto_long` across `auto_long_count` gaps on
    /// the line with the word and `auto_short` across `auto_short_count` gaps on the line without
    /// it. Each automatic space shrinks by at most half its width (`auto_long / 2`), adding to
    /// `punct_cap`.
    ///
    /// Under [`ShrinkCap::EachHalf`], when the line has East Asian full-width gaps
    /// (`!has_spaces || cjk_gaps > 0`), the shorter line's stretch elasticity combines Phase-1
    /// plain-space half advances (`space_cap`), Phase-2 automatic spaces (`auto_short`), and Phase-3
    /// remaining full-width gaps (`(cjk_gaps - auto_short_count) * em / (2 * ratio)`), so the
    /// longer line shrinks by at most `shrink_cap * room / elasticity` (capped at `shrink_cap`).
    /// When there are no automatic or plain spaces, `em / 2` cancels and this reduces identically
    /// to `(room * ratio * halves.count) / gaps`. When a line stretches solely over plain spaces
    /// (`has_spaces && cjk_gaps == 0`), [`Self::over_with_spaces`] applies instead.
    fn over_with_auto(
        self,
        halves: Halves,
        (auto_long, auto_long_count, auto_short, auto_short_count, line_em): (
            Length,
            usize,
            Length,
            usize,
            Length,
        ),
        stretch: LineStretch,
    ) -> Length {
        let punct_cap = halves.total_em.div_toward_zero(2);
        let auto_cap = auto_long.div_toward_zero(2);
        let shrink_cap = punct_cap + auto_cap;
        if shrink_cap <= Length::ZERO {
            return Length::ZERO;
        }
        let em = if halves.em > Length::ZERO {
            halves.em
        } else {
            line_em
        };
        match self.cap {
            ShrinkCap::Line => shrink_cap,
            ShrinkCap::EachHalf
                if self.ratio <= 0 || stretch.gaps <= 0 || stretch.room <= Length::ZERO =>
            {
                Length::ZERO
            }
            ShrinkCap::EachHalf
                if !stretch.has_spaces
                    && auto_short <= Length::ZERO
                    && auto_cap <= Length::ZERO =>
            {
                (stretch.room * (self.ratio * count_factor(halves.count)))
                    .div_toward_zero(stretch.gaps)
                    .min(punct_cap)
            }
            ShrinkCap::EachHalf
                if stretch.has_spaces && (stretch.cjk_gaps <= 0 || em <= Length::ZERO) =>
            {
                self.over_with_spaces(
                    halves,
                    (punct_cap, auto_cap, auto_long_count, auto_short),
                    (stretch.room, stretch.gaps),
                )
            }
            ShrinkCap::EachHalf => {
                self.each_half_elasticity(shrink_cap, (auto_short, auto_short_count, em), stretch)
            }
        }
    }

    /// [`Self::over_with_auto`] under [`ShrinkCap::EachHalf`] when `gaps` counts plain spaces
    /// rather than full-width glyph gaps.
    fn over_with_spaces(
        self,
        halves: Halves,
        (punct_cap, auto_cap, auto_long_count, auto_short): (Length, Length, usize, Length),
        (room, gaps): (Length, i64),
    ) -> Length {
        let shrink_cap = punct_cap + auto_cap;
        if auto_short > Length::ZERO && room <= auto_short {
            let scaled = i128::from(shrink_cap.units()) * i128::from(room.units())
                / i128::from(auto_short.units());
            let phase2 = Length::from_units(i64::try_from(scaled).unwrap_or(i64::MAX));
            return shrink_cap.min(phase2).min(room * 2);
        }
        let punct_part = if halves.count > 0 {
            (room * (self.ratio * count_factor(halves.count)))
                .div_toward_zero(gaps)
                .min(punct_cap)
        } else {
            Length::ZERO
        };
        let auto_part = if auto_long_count > 0 {
            let phase3_room = room - auto_short;
            let num = i128::from(phase3_room.units())
                * i128::from(self.ratio)
                * i128::from(count_factor(auto_long_count));
            let den = i128::from(crate::params::EAST_ASIAN_SPACING_PARTS) * i128::from(gaps);
            Length::from_units(i64::try_from(num / den).unwrap_or(i64::MAX)).min(auto_cap)
        } else {
            Length::ZERO
        };
        punct_part + auto_part
    }
}

/// Summed pre-mode-15 space-shrink room of non-breaking spaces (`SpaceKind::NoBreak`) inside
/// `word` before its trailing spaces.
fn word_nbsp_shrink(word: &[Piece]) -> Length {
    let Some(end) = word.iter().rposition(|piece| !is_trailing_space(piece)) else {
        return Length::ZERO;
    };
    word.get(..=end)
        .unwrap_or(&[])
        .iter()
        .filter_map(|piece| match piece {
            Piece::Glyph(g) if g.space == SpaceKind::NoBreak => Some(g.ea_space_shrink),
            _ => None,
        })
        .sum()
}

/// Whether `g` carries a compressible East Asian automatic space: Korean (`ko-KR`) runs do not
/// compress automatic spaces under `compressPunctuation`.
fn compressible_auto_space(g: &Glyph) -> bool {
    !g.label
        && g.trailing_auto_space > Length::ZERO
        && g.east_asian_language != Some(EastAsianLanguage::Script(EastAsianScript::Korean))
}

/// Summed width of East Asian automatic spaces inside `word`: under [`ShrinkCap::Line`], only
/// inner automatic spaces before the last non-space piece; under [`ShrinkCap::EachHalf`], all
/// compressible automatic spaces carried by pieces of `word`, including the trailing gap of its
/// last non-space piece.
fn word_auto_space(word: &[Piece], cap: ShrinkCap) -> (Length, usize) {
    let Some(end) = word.iter().rposition(|piece| !is_trailing_space(piece)) else {
        return (Length::ZERO, 0);
    };
    let slice = match cap {
        ShrinkCap::Line => word.get(..end).unwrap_or(&[]),
        ShrinkCap::EachHalf => word.get(..=end).unwrap_or(&[]),
    };
    slice
        .iter()
        .fold((Length::ZERO, 0), |(sum, count), piece| match piece {
            Piece::Glyph(g) if compressible_auto_space(g) => {
                (sum + g.trailing_auto_space, count + 1)
            }
            _ => (sum, count),
        })
}

/// How many gaps each letter joint of a justified line counts as beside its spaces, in the
/// stretch per gap that the line would need without one more word: a line whose letter joints
/// take kashidas spreads that stretch over its joints too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JointGaps {
    /// The gaps of a letter joint after a seen, sheen, sad or dad.
    pub seen: i64,
    /// The gaps of each other letter joint.
    pub other: i64,
}

impl JointGaps {
    /// The gaps that the letter joints `joints` count as.
    #[must_use]
    pub fn of(self, joints: JointCounts) -> i64 {
        self.seen * count_factor(joints.seen) + self.other * count_factor(joints.other)
    }
}

/// The limits on shrinking the spaces of a justified line: each space by a share of its width,
/// and, to take one more word, each by a share of the stretch per gap that the line would need
/// without that word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shrink {
    /// The share of the space width, in thousandths.
    pub permille: i64,
    /// The most that each space of the line may shrink to take one more word, as a share of
    /// the stretch per gap that the line would need without that word, in thousandths. 0 sets
    /// no such limit.
    pub stretch_permille: i64,
    /// How far the line may run past its width to take a word, as a share of its natural width
    /// up to the word's end: a part and a whole. A whole of 0 sets no such limit.
    pub natural: (i64, i64),
    /// The gaps that the line's letter joints count as in the stretch per gap without the word;
    /// zero where the joints count as none.
    pub joints: JointGaps,
}

impl Shrink {
    /// How far a line whose natural width up to a word's end is `end` may run past its width
    /// to take the word, or `None` where the line has no limit of a share of its natural width.
    /// The line takes the word while its width is at least the rest of the natural width, to
    /// the nearest twip.
    #[must_use]
    pub fn of_natural(self, end: Length) -> Option<Length> {
        let (part, whole) = self.natural;
        (whole > 0).then(|| {
            end - (end * (whole - part))
                .div_round(whole)
                .nearest_whole(Length::UNITS_PER_TWIP)
        })
    }

    /// How much a space of this advance may shrink.
    #[must_use]
    pub fn of(self, advance: Length) -> Length {
        (advance * self.permille).div_toward_zero(THOUSANDTHS)
    }

    /// How far a line may run over the column to take a word of `word` after spaces of
    /// `space`, when its spaces may shrink by `spaces` in all, and it holds `count` spaces
    /// before the word, `last` of them right before it, and the letter joints `joints`.
    ///
    /// When the line runs over by `over`, each of its `count` spaces shrinks by
    /// `over / count`. Without the word, the line leaves `space + word - over` to stretch over
    /// its `count - last` gaps and the gaps that its joints count as ([`JointGaps`]), `j`. The
    /// word fits when the shrink is at most the share `stretch_permille` of that stretch:
    /// `over * (count - last + j) * 1000 <= stretch_permille * count * (space + word - over)`.
    #[must_use]
    pub fn over(
        self,
        spaces: Length,
        (space, word): (Length, Length),
        (count, last): (usize, usize),
        joints: JointCounts,
    ) -> Length {
        if self.stretch_permille == 0 || count == 0 {
            return spaces;
        }
        let (count, last) = (count_factor(count), count_factor(last));
        let gaps = count - last + self.joints.of(joints);
        let share = self.stretch_permille * count;
        spaces.min(((space + word) * share).div_toward_zero(THOUSANDTHS * gaps + share))
    }
}

/// Breaks pieces into lines. A paragraph always has at least one line. The anchor marks of the
/// pieces ([`Piece::Anchor`]) take no part in the breaks: each goes to the line that holds the
/// piece after it, or to the last line.
#[must_use]
pub fn break_lines(pieces: &[Piece], frame: &Frame) -> Vec<Line> {
    if !pieces
        .iter()
        .any(|piece| matches!(piece, Piece::Anchor(_) | Piece::DisplayLine(_)))
    {
        return break_pieces(pieces, frame);
    }
    let mut marks = Vec::new();
    let mut display_marks = Vec::new();
    let mut rest = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match piece {
            Piece::Anchor(drawing) => marks.push((rest.len(), *drawing)),
            Piece::DisplayLine(align) => display_marks.push((rest.len(), *align)),
            other => rest.push(*other),
        }
    }
    let mut lines = break_pieces(&rest, frame);
    give_marks(&mut lines, &rest, &marks, &display_marks);
    lines
}

/// Gives each anchor mark of `marks` and each per-line display-equation mark of `display_marks`
/// (the index in `pieces` of the piece that it stands before) to the line(s) of `lines`, broken
/// from `pieces`, that hold that piece. A line holds its placed pieces, the soft hyphens that it
/// drops between them and the break that ends it; a mark after every piece goes to the last line.
fn give_marks(
    lines: &mut [Line],
    pieces: &[Piece],
    marks: &[(usize, usize)],
    display_marks: &[(usize, DisplayLineAlign)],
) {
    let mut next = 0;
    // For each line, the index in `pieces` of each placed piece and the index after its end.
    let mut spans: Vec<(Vec<usize>, usize)> = Vec::with_capacity(lines.len());
    for line in lines.iter() {
        let find = |next: &mut usize, found: &dyn Fn(&Piece) -> bool| {
            while pieces.get(*next).is_some_and(|piece| !found(piece)) {
                *next += 1;
            }
            *next += 1;
            *next - 1
        };
        let placed = line
            .placed
            .iter()
            .map(|placed| {
                if matches!(placed.piece, Piece::BorderPad(_)) {
                    next
                } else {
                    find(&mut next, &|piece| same_piece(piece, &placed.piece))
                }
            })
            .collect();
        if line.end != LineEnd::Wrap && line.end != LineEnd::Split {
            find(&mut next, &|piece| {
                matches!(
                    piece,
                    Piece::LineBreak(_) | Piece::PageBreak | Piece::ColumnBreak
                )
            });
        }
        spans.push((placed, next));
    }
    for &(before, drawing) in marks {
        let index = spans
            .iter()
            .position(|(_, end)| *end > before)
            .unwrap_or(spans.len().saturating_sub(1));
        let at = spans.get(index).map_or(0, |(placed, _)| {
            placed.iter().filter(|&&at| at < before).count()
        });
        if let Some(line) = lines.get_mut(index) {
            line.anchors.push(LineAnchor { at, drawing });
        }
    }
    give_display_marks(lines, &spans, display_marks);
}

fn give_display_marks(
    lines: &mut [Line],
    spans: &[(Vec<usize>, usize)],
    display_marks: &[(usize, DisplayLineAlign)],
) {
    for &(before, align) in display_marks {
        let mut index = spans
            .iter()
            .position(|(_, end)| *end > before)
            .unwrap_or(spans.len().saturating_sub(1));
        while let Some(line) = lines.get_mut(index) {
            line.display_align = Some(align);
            if !matches!(line.end, LineEnd::Wrap | LineEnd::Split) {
                break;
            }
            index += 1;
        }
    }
}

/// Whether a placed piece is the piece `piece` of the pieces that were broken: a soft hyphen
/// or an automatic hyphenation point at the end of a wrapped line shows as a hyphen-minus.
fn same_piece(piece: &Piece, placed: &Piece) -> bool {
    match (piece, placed) {
        (Piece::Glyph(glyph), Piece::Glyph(shown)) if is_hyphen_point(glyph.ch) => {
            Glyph {
                ch: shown.ch,
                ..*glyph
            } == *shown
        }
        _ => piece == placed,
    }
}

/// Breaks pieces without anchor marks into lines.
fn break_pieces(pieces: &[Piece], frame: &Frame) -> Vec<Line> {
    let non_space_end = pieces
        .iter()
        .rposition(|piece| !is_trailing_space(piece))
        .map_or(0, |k| k + 1);
    let mut breaker = Breaker {
        frame,
        thai: ThaiText::None,
        lines: Vec::new(),
        line: Line::default(),
        x: Length::ZERO,
        shrink: Length::ZERO,
        spaces: Length::ZERO,
        space_count: 0,
        stretching: false,
        counted: Length::ZERO,
        tab_rounding: 0,
        placed_rounding_after_tab: 0,
        room: Length::ZERO,
        room_rounding: 0,
        blank: Halves::default(),
        auto_space: Length::ZERO,
        auto_space_count: 0,
        ea_space_shrink: Length::ZERO,
        line_em: Length::ZERO,
        hyphen_lines: 0,
        ends_at_point: false,
        all_leading_page_breaks: true,
        non_space_end,
        implicit_decimal: ImplicitDecimal::Pending,
        active_border: None,
        past_end_mark: None,
        forced_break: None,
        split_word: None,
    };
    let mut i = 0;
    while i < pieces.len() {
        i = breaker.step(pieces, i);
    }
    // A paragraph that ends with a page break has no empty line after it unless
    // `w:splitPgBreakAndParaMark` is active below `SPLIT_MARK_IGNORED_MODE`. After a column
    // break at its end, the paragraph has an empty line at the top of the next column.
    let after_page_break = breaker
        .lines
        .last()
        .is_some_and(|line| line.end == LineEnd::PageBreak);
    if !(after_page_break
        && breaker.line.placed.is_empty()
        && frame.breaking.page_break_mark == PageBreakMark::Dropped)
    {
        settle_soft_hyphens(&mut breaker.line, false);
        strip_trailing_auto_space(&mut breaker.line);
        close_line_borders(&mut breaker.line);
        breaker.lines.push(breaker.line);
    }
    breaker.lines
}

/// Per-line state of a table cell's implicit decimal tab stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ImplicitDecimal {
    /// Not yet attempted on this line.
    #[default]
    Pending,
    /// Placed at the start of this line; no explicit tab has followed it yet.
    Active,
    /// Already attempted and either skipped or superseded by an explicit tab.
    Done,
}

#[derive(Clone)]
struct Breaker<'a> {
    frame: &'a Frame,
    /// Whether the line, or the word that it tests, holds a Thai character.
    thai: ThaiText,
    lines: Vec<Line>,
    line: Line,
    x: Length,
    /// How far the spaces placed on the line may shrink in all.
    shrink: Length,
    /// The width of the spaces placed on the line that a justified line stretches: those after
    /// its last tab and after the first piece that follows it and is not a space.
    spaces: Length,
    /// How many such spaces are placed on the line.
    space_count: usize,
    /// Whether a piece that is not a space lies on the line after its last tab, or after its
    /// start, so that the spaces placed next stretch.
    stretching: bool,
    /// What the fit test counts beside the advances of the pieces placed on the line since its
    /// last tab or its start ([`counted`]).
    counted: Length,
    /// What the line fit counts for the place of the line's last tab beside the rounding of the
    /// pieces placed after it ([`Breaker::tab_rounding`]), and nothing on a line without a tab.
    tab_rounding: i64,
    /// Summed [`fit_rounding`] of pieces placed on the current line after its last tab (or from
    /// the start of the line when it holds no tab).
    placed_rounding_after_tab: i64,
    /// How far an aligned tab stop past the line end lets the line run on.
    room: Length,
    /// What the line fit counts for the end of `room` beside its length
    /// ([`Breaker::limit_rounding`]).
    room_rounding: i64,
    /// The blank halves of the punctuation marks placed on the line.
    blank: Halves,
    /// Summed East Asian automatic spaces (`w:autoSpaceDE` / `w:autoSpaceDN`) placed after the
    /// last tab, including any trailing gap on the last placed glyph.
    auto_space: Length,
    /// Number of non-zero East Asian automatic space gaps contributing to [`Self::auto_space`].
    auto_space_count: usize,
    /// Summed pre-mode-15 `compressPunctuation` space-shrink room placed after the last tab and
    /// first non-space piece.
    ea_space_shrink: Length,
    /// Widest full-width character em placed on the line after the last tab, used as a fallback
    /// for [`ShrinkCap::reach`] when the line has compressible automatic spaces but no punctuation
    /// marks.
    line_em: Length,
    /// How many lines in a row before this one end at an automatic hyphenation point.
    hyphen_lines: usize,
    /// Whether the line ends at an automatic hyphenation point.
    ends_at_point: bool,
    /// Whether every finished line in `self.lines` so far holds only a page break.
    all_leading_page_breaks: bool,
    /// Exclusive index of the last piece in the paragraph that is not a trailing space.
    non_space_end: usize,
    /// Per-line state of a table cell's implicit decimal tab stop.
    implicit_decimal: ImplicitDecimal,
    /// Currently open inline character border span on this line, if any.
    active_border: Option<(crate::text::RunBorderIndex, Length)>,
    /// The breaker as it stood before the line's last tab, where that tab goes to a stop at or
    /// past the line's end whose text would end past it ([`PastEndText`]), so that a tab after
    /// the text can lay the text out again with a break in it.
    past_end_mark: Option<PastEndMark<'a>>,
    /// The index of the piece that starts the next line, where the breaker lays out such text
    /// again.
    forced_break: Option<usize>,
    /// Cached suffix metrics for an overlong word currently being split across lines.
    split_word: Option<SplitWordCache>,
}

/// Cached suffix metrics for an overlong word being split across multiple lines by `place_split`.
///
/// Built once in `O(M)` when a word first splits with a remaining tail, so every subsequent line
/// of that word tests in `O(1)` whether the remaining tail still strictly overflows and jumps
/// straight to `place_split` without re-scanning `i..end`.
#[derive(Clone)]
struct SplitWordCache {
    origin: usize,
    end: usize,
    body_end: usize,
    vis_end: usize,
    had_joined_space: bool,
    has_auto_hyphen: bool,
    last_hangs: bool,
    tail_mark_allowance: Length,
    vis_tail_adjust: Length,
    vis_hyphen_rounding: i64,
    hang_width_delta: Length,
    hang_rounding_delta: i64,
    suffix_vis_width: Vec<Length>,
    suffix_vis_rounding: Vec<i64>,
    suffix_border_extra: Vec<Length>,
    suffix_max_over: Vec<Length>,
}

impl SplitWordCache {
    /// Builds suffix metrics for the remaining tail `pieces[origin..end]` of a split word.
    fn build(
        pieces: &[Piece],
        origin: usize,
        end: usize,
        had_joined_space: bool,
        frame: &Frame,
    ) -> Option<Self> {
        let slice = pieces.get(origin..end)?;
        let body_rel = slice.iter().rposition(|p| !is_trailing_space(p))? + 1;
        let vis_rel = slice
            .iter()
            .rposition(|p| !is_trailing_space(p) && !is_operator_space(p))
            .map_or(0, |k| k + 1);
        if vis_rel == 0 {
            return None;
        }
        let body_end = origin + body_rel;
        let vis_end = origin + vis_rel;
        let last_non_space = slice.get(body_rel - 1)?;
        let last_hangs =
            frame.overflow_punct != OverflowPunct::Off && glyph_can_hang(last_non_space, frame);
        let tail_mark_allowance = tail_mark_max_over(last_non_space, frame, last_hangs);
        let restore_closed = frame
            .punctuation
            .is_none_or(|c| c.trailing_trim == TrailingTrim::None);
        let (vis_tail_adjust, vis_hyphen_rounding) =
            tail_end_adjustments(slice.last(), restore_closed);
        let (hang_width_delta, hang_rounding_delta) =
            hang_prefix_deltas(slice, vis_rel, body_rel, last_non_space);
        let (
            has_auto_hyphen,
            suffix_vis_width,
            suffix_vis_rounding,
            suffix_border_extra,
            suffix_max_over,
        ) = scan_split_suffixes(slice, vis_rel, body_rel, frame);
        Some(Self {
            origin,
            end,
            body_end,
            vis_end,
            had_joined_space,
            has_auto_hyphen,
            last_hangs,
            tail_mark_allowance,
            vis_tail_adjust,
            vis_hyphen_rounding,
            hang_width_delta,
            hang_rounding_delta,
            suffix_vis_width,
            suffix_vis_rounding,
            suffix_border_extra,
            suffix_max_over,
        })
    }
}

/// Whether `piece` is a glyph that could hang past the right margin under `frame`.
fn glyph_can_hang(piece: &Piece, frame: &Frame) -> bool {
    let Piece::Glyph(mark) = piece else {
        return false;
    };
    match mark.east_asian_language {
        Some(EastAsianLanguage::NonEastAsian) => false,
        Some(EastAsianLanguage::Script(script)) => Kinsoku::of(script).hangs(mark.ch),
        None => frame.kinsoku.is_some_and(|k| k.hangs(mark.ch)),
    }
}

/// Maximum extra overrun allowance attributable solely to the last non-space glyph (hanging mark
/// em or trailing closing trim).
fn tail_mark_max_over(last_non_space: &Piece, frame: &Frame, last_hangs: bool) -> Length {
    let Piece::Glyph(mark) = last_non_space else {
        return Length::ZERO;
    };
    let trims = frame
        .punctuation
        .is_some_and(|c| c.trailing_trim != TrailingTrim::None && c.trailing_trim.trims(mark.ch));
    if !last_hangs && !trims {
        return Length::ZERO;
    }
    let em = mark
        .punctuation_half
        .full_em(mark.advance)
        .max(
            mark.punctuation_half
                .full_em(mark.advance - mark.trailing_auto_space),
        )
        .max(Length::ZERO);
    em + Length::from_units(1)
}

/// Constant end-of-word width and rounding adjustments from `widths_opt_end` and `visible_rounding`.
fn tail_end_adjustments(last: Option<&Piece>, restore_closed: bool) -> (Length, i64) {
    let Some(Piece::Glyph(g)) = last else {
        return (Length::ZERO, 0);
    };
    let last_auto = g.trailing_auto_space;
    let last_kern = g.punctuation_half.taken_at_line_end(restore_closed);
    let (hyphen_w, hyphen_r) = if is_hyphen_point(g.ch) {
        (g.advance, g.fit_rounding)
    } else {
        (Length::ZERO, 0)
    };
    (last_kern + hyphen_w - last_auto, hyphen_r)
}

/// Width and rounding deltas converting `slice[k..vis_rel]` into `slice[k..body_rel - 1]` for
/// `hanging_prefix`.
fn hang_prefix_deltas(
    slice: &[Piece],
    vis_rel: usize,
    body_rel: usize,
    last_non_space: &Piece,
) -> (Length, i64) {
    let op_tail = slice.get(vis_rel..body_rel).unwrap_or(&[]);
    let op_w: Length = op_tail.iter().map(|p| advance(p) + counted(p)).sum();
    let op_r: i64 = op_tail.iter().map(fit_rounding).sum();
    let last_w = advance(last_non_space) + counted(last_non_space);
    let last_r = fit_rounding(last_non_space);
    (op_w - last_w, op_r - last_r)
}

/// Upper bound on how much a single piece can add to `punctuation_over` / `word_nbsp_shrink`.
fn piece_max_over(piece: &Piece, frame: &Frame) -> Length {
    let Piece::Glyph(g) = piece else {
        return Length::ZERO;
    };
    let mut over = Length::ZERO;
    if frame.ea_space_shrink == EastAsianSpaceShrink::QuarterFace && g.space == SpaceKind::NoBreak {
        over += g.ea_space_shrink.max(Length::ZERO);
    }
    if frame.punctuation.is_some() {
        if !g.label {
            let em = g
                .punctuation_half
                .full_em(g.advance)
                .max(
                    g.punctuation_half
                        .full_em(g.advance - g.trailing_auto_space),
                )
                .max(Length::ZERO);
            over += em.div_toward_zero(2) + Length::from_units(1);
        }
        if compressible_auto_space(g) {
            over += g.trailing_auto_space.div_toward_zero(2) + Length::from_units(1);
        }
    }
    over
}

type SplitSuffixArrays = (bool, Vec<Length>, Vec<i64>, Vec<Length>, Vec<Length>);

/// Backward-scan state for the nearest piece to the right that participates in run borders.
#[derive(Copy, Clone)]
enum SuffixRightBorder {
    Unset,
    Seen(Option<(crate::text::RunBorderIndex, Length)>),
}

impl SuffixRightBorder {
    fn open_pad(self) -> Length {
        match self {
            Self::Seen(Some((_, pad))) => pad,
            Self::Unset | Self::Seen(None) => Length::ZERO,
        }
    }
}

/// Single `O(M)` backward scan computing exact suffix widths, roundings, border extras, and
/// sound compression upper bounds for `slice[..vis_rel]` / `slice[..body_rel]`.
fn scan_split_suffixes(
    slice: &[Piece],
    vis_rel: usize,
    body_rel: usize,
    frame: &Frame,
) -> SplitSuffixArrays {
    let mut suffix_vis_width = vec![Length::ZERO; vis_rel + 1];
    let mut suffix_vis_rounding = vec![0i64; vis_rel + 1];
    let mut suffix_border_extra = vec![Length::ZERO; vis_rel + 1];
    let mut suffix_max_over = vec![Length::ZERO; vis_rel + 1];
    let mut has_auto_hyphen = slice
        .get(body_rel..)
        .unwrap_or(&[])
        .iter()
        .any(|p| matches!(p, Piece::Glyph(g) if g.ch == AUTOMATIC_HYPHEN));
    let mut running = (Length::ZERO, 0i64, Length::ZERO);
    let mut inner_border = Length::ZERO;
    let mut right_border = SuffixRightBorder::Unset;
    for idx in (0..body_rel).rev() {
        let Some(piece) = slice.get(idx) else {
            continue;
        };
        has_auto_hyphen |= matches!(piece, Piece::Glyph(g) if g.ch == AUTOMATIC_HYPHEN);
        running.2 += piece_max_over(piece, frame);
        update_border_suffix(piece, &mut inner_border, &mut right_border);
        if idx < vis_rel {
            running.0 += advance(piece) + counted(piece);
            running.1 += fit_rounding(piece);
            record_split_suffix(
                idx,
                (
                    running.0,
                    running.1,
                    inner_border + right_border.open_pad(),
                    running.2,
                ),
                (
                    &mut suffix_vis_width,
                    &mut suffix_vis_rounding,
                    &mut suffix_border_extra,
                    &mut suffix_max_over,
                ),
            );
        }
    }
    (
        has_auto_hyphen,
        suffix_vis_width,
        suffix_vis_rounding,
        suffix_border_extra,
        suffix_max_over,
    )
}

/// Stores one backward-scan suffix entry into the four preallocated `SplitWordCache` arrays.
fn record_split_suffix(
    idx: usize,
    (width, rounding, border, over): (Length, i64, Length, Length),
    (widths, roundings, borders, overs): (&mut [Length], &mut [i64], &mut [Length], &mut [Length]),
) {
    if let (Some(w), Some(r), Some(b), Some(o)) = (
        widths.get_mut(idx),
        roundings.get_mut(idx),
        borders.get_mut(idx),
        overs.get_mut(idx),
    ) {
        *w = width;
        *r = rounding;
        *b = border;
        *o = over;
    }
}

/// Updates backward border-transition state for one piece inside `scan_split_suffixes`.
fn update_border_suffix(
    piece: &Piece,
    inner_border: &mut Length,
    right_border: &mut SuffixRightBorder,
) {
    let border = match piece {
        Piece::Glyph(g) => Some(g.run_border),
        Piece::Object { .. } | Piece::CheckBox { .. } | Piece::Rule { .. } => Some(None),
        _ => None,
    };
    let Some(cur) = border else {
        return;
    };
    let cur_pad = cur.map_or(Length::ZERO, |(_, pad)| pad);
    match *right_border {
        SuffixRightBorder::Unset => *inner_border += cur_pad,
        SuffixRightBorder::Seen(right) if right != cur => {
            *inner_border += cur_pad + right.map_or(Length::ZERO, |(_, pad)| pad);
        }
        SuffixRightBorder::Seen(_) => {}
    }
    *right_border = SuffixRightBorder::Seen(cur);
}

/// Whether `piece` starts a word body directly via the non-space glyph branch of `word_end_with`,
/// guaranteeing that `word_end(pieces, k, frame)` matches the enclosing word's `end` even when the
/// word contains joined spaces.
fn is_word_body_glyph(piece: Option<&Piece>) -> bool {
    matches!(
        piece,
        Some(Piece::Glyph(g))
            if !is_trailing_space_char(g.ch)
                || matches!(
                    g.space,
                    SpaceKind::Equation
                        | SpaceKind::Assembly
                        | SpaceKind::Fixed
                        | SpaceKind::FormBlank
                        | SpaceKind::Symbol
                )
    )
}

/// The state of a [`Breaker`] before a tab, with the tab's index in the paragraph's pieces and
/// the number of lines that the breaker had finished.
#[derive(Clone)]
struct PastEndMark<'a> {
    index: usize,
    lines: usize,
    state: Box<Breaker<'a>>,
}

impl Breaker<'_> {
    fn step(&mut self, pieces: &[Piece], i: usize) -> usize {
        if self.forced_break == Some(i) {
            self.finish(LineEnd::Wrap);
        }
        match pieces.get(i) {
            Some(Piece::LineBreak(face)) => {
                self.finish(LineEnd::Break(*face));
                i + 1
            }
            Some(Piece::PageBreak) => {
                self.finish(LineEnd::PageBreak);
                i + 1
            }
            Some(Piece::ColumnBreak) => {
                self.finish(LineEnd::ColumnBreak);
                i + 1
            }
            Some(piece @ (Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..))) => {
                self.step_tab(*piece, pieces, i)
            }
            Some(
                piece @ (Piece::Note(_, _)
                | Piece::Endnote(_)
                | Piece::NoteMarkEnd(_)
                | Piece::EndnoteMarkEnd(_)
                | Piece::DropDownEnd(_)
                | Piece::Comment(_)
                | Piece::Strut(_)
                | Piece::Clear),
            ) => {
                self.push(*piece, Length::ZERO);
                i + 1
            }
            Some(
                Piece::Glyph(_)
                | Piece::BorderPad(_)
                | Piece::Shift(_)
                | Piece::Advance(_)
                | Piece::Bar { .. }
                | Piece::Vinculum { .. }
                | Piece::Diagonal { .. }
                | Piece::Object { .. }
                | Piece::Rule { .. }
                | Piece::CheckBox { .. },
            ) => {
                self.try_implicit_decimal(pieces, i);
                self.place_word(pieces, i)
            }
            // `break_lines` has taken the anchor and display-line marks out.
            Some(Piece::Anchor(_) | Piece::DisplayLine(_)) | None => i + 1,
        }
    }

    fn finish(&mut self, end: LineEnd) {
        let mut line = std::mem::take(&mut self.line);
        settle_soft_hyphens(&mut line, false);
        strip_trailing_auto_space(&mut line);
        restore_trailing_punct_kerning(&mut line, self.restores_closed_punct_kern());
        close_line_borders(&mut line);
        line.end = end;
        self.all_leading_page_breaks &= line.holds_only_page_break();
        self.lines.push(line);
        self.x = Length::ZERO;
        self.thai = ThaiText::None;
        self.shrink = Length::ZERO;
        self.spaces = Length::ZERO;
        self.space_count = 0;
        self.stretching = false;
        self.counted = Length::ZERO;
        self.tab_rounding = 0;
        self.placed_rounding_after_tab = 0;
        self.room = Length::ZERO;
        self.room_rounding = 0;
        self.blank = Halves::default();
        self.auto_space = Length::ZERO;
        self.auto_space_count = 0;
        self.ea_space_shrink = Length::ZERO;
        self.line_em = Length::ZERO;
        self.hyphen_lines = if std::mem::take(&mut self.ends_at_point) {
            self.hyphen_lines + 1
        } else {
            0
        };
        self.implicit_decimal = ImplicitDecimal::Pending;
        self.active_border = None;
        self.past_end_mark = None;
        self.forced_break = None;
    }

    /// Places the tab `piece` at `i`. A tab right after text at a stop at or past the line's end
    /// that [`Self::mark_past_end_text`] marked lays that text out again instead
    /// ([`Self::break_past_end_text`]).
    fn step_tab(&mut self, piece: Piece, pieces: &[Piece], i: usize) -> usize {
        self.close_active_border();
        let tab = matches!(piece, Piece::Tab(_));
        if tab {
            self.try_implicit_decimal(pieces, i);
            if let Some(restart) = self.break_past_end_text(pieces, i) {
                return restart;
            }
        }
        if tab && self.stop_past_end() {
            self.finish(LineEnd::Wrap);
        }
        let end = self
            .forced_break
            .filter(|&at| at > i)
            .unwrap_or(pieces.len());
        let after = pieces.get(i + 1..end).unwrap_or(&[]);
        if tab {
            self.mark_past_end_text(piece, i, after);
        }
        self.place_tab(piece, after);
        i + 1
    }

    /// Keeps the breaker's state before the tab `piece` at `i` where the frame's
    /// [`LineBreaking::past_end_text`] breaks text and the tab goes to a right, center or
    /// decimal stop at or past the line's end whose text, `after`, would end past the line's
    /// end, or at it where the rule counts that as past. No text, or spaces only, before the
    /// next tab ends at the stop: it ends past the line's end only where the stop does and the
    /// line holds text before the tab, since a line that holds only tabs keeps them, and it
    /// never ties with the line's end.
    fn mark_past_end_text(&mut self, piece: Piece, i: usize, after: &[Piece]) {
        // quirk: AlignedTextPastEnd::Breaks (src/quirks.rs)
        let ties = match self.frame.breaking.past_end_text {
            PastEndText::StaysWhole => return,
            PastEndText::Breaks => false,
            PastEndText::BreaksAtEnd => true,
        };
        if self.forced_break.is_some() {
            return;
        }
        let absolute = self.start() + self.x;
        let end = self.start() + self.width();
        let stop = self.stop_of(&piece, absolute, self.is_at_implicit_decimal(absolute), end);
        if stop.kind == TabKind::Left || stop.position < end {
            return;
        }
        let width = following_width(after, None);
        if width <= Length::ZERO && !holds_text(&self.line.placed) {
            return;
        }
        let text_end = absolute + self.at_stop(stop, stop.position - absolute, after) + width;
        if text_end > end || (ties && text_end == end && width > Length::ZERO) {
            self.past_end_mark = Some(PastEndMark {
                index: i,
                lines: self.lines.len(),
                state: self.saved(),
            });
        }
    }

    /// A copy of the breaker without its finished lines, its mark, and its split-word cache.
    fn saved(&mut self) -> Box<Self> {
        let lines = std::mem::take(&mut self.lines);
        let split_word = self.split_word.take();
        self.past_end_mark = None;
        let state = Box::new(self.clone());
        self.lines = lines;
        self.split_word = split_word;
        state
    }

    /// Where the line breaks when the tab at `i` follows text that [`Self::mark_past_end_text`]
    /// marked on this line: the breaker goes back to its state before the text's tab, to lay
    /// the text out again up to the start of its last word, where the line then ends. Where the
    /// text is one word, the line ends before that tab, or, where the tab starts the line, after
    /// it, so that the tab stays alone on its line. Returns the index to go on from, or `None`
    /// where the line holds no such text.
    fn break_past_end_text(&mut self, pieces: &[Piece], i: usize) -> Option<usize> {
        let mark = self.past_end_mark.take()?;
        let text = pieces.get(mark.index + 1..i)?;
        if mark.lines != self.lines.len()
            || text.iter().any(|piece| {
                matches!(
                    piece,
                    Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
                )
            })
        {
            return None;
        }
        let mut word = mark.index + 1;
        let mut next = word;
        while next < i {
            word = next;
            next = word_end(pieces, next, self.frame).max(next + 1);
        }
        let at = if word > mark.index + 1 {
            word
        } else if mark.state.line.placed.is_empty() {
            mark.index + 1
        } else {
            mark.index
        };
        if at >= i {
            return None;
        }
        let lines = std::mem::take(&mut self.lines);
        *self = *mark.state;
        self.lines = lines;
        self.forced_break = Some(at);
        Some(mark.index)
    }

    fn width(&self) -> Length {
        if self.on_first_line() {
            self.frame.first_width
        } else {
            self.frame.width
        }
    }

    fn start(&self) -> Length {
        if self.on_first_line() {
            self.frame.first_start
        } else {
            self.frame.start
        }
    }

    /// The positive first-line indent (`first_start - start`) on the paragraph's first line, or
    /// zero on later lines (and on hanging indents). Under `w:wpJustification`, Word measures a
    /// first line's natural width from the paragraph's left indent (`start`), so the first-line
    /// indent counts in the natural width for the `WORDPERFECT_LINE_SHRINK` limit.
    fn first_line_indent(&self) -> Length {
        if self.on_first_line() {
            (self.frame.first_start - self.frame.start).max(Length::ZERO)
        } else {
            Length::ZERO
        }
    }

    /// Whether the line that the breaker fills is the paragraph's first: the first line of all,
    /// or, where the frame starts the first line after leading page breaks
    /// ([`LineBreaking::leading_breaks`]), the line after the first of them or after all of
    /// them.
    fn on_first_line(&self) -> bool {
        let before = self
            .frame
            .breaking
            .leading_breaks
            .before_first_line(self.lines.len());
        self.lines.len() == before && self.all_leading_page_breaks
    }

    /// Whether `absolute` is sitting right at the cell's implicit decimal stop before any
    /// explicit tab has been placed on the line.
    fn is_at_implicit_decimal(&self, absolute: Length) -> bool {
        self.implicit_decimal == ImplicitDecimal::Active
            && self
                .frame
                .tabs
                .implicit_decimal_stop()
                .is_some_and(|stop| stop.position == absolute)
    }

    /// Places the implicit zero-leader decimal tab at the start of a line inside a table cell
    /// whose sole tab mark is a decimal stop.
    fn try_implicit_decimal(&mut self, pieces: &[Piece], i: usize) {
        if self.implicit_decimal != ImplicitDecimal::Pending {
            return;
        }
        self.implicit_decimal = ImplicitDecimal::Done;
        let Some(stop) = self.frame.tabs.implicit_decimal_stop() else {
            return;
        };
        let absolute = self.start() + self.x;
        let end = self.start() + self.width();
        let after = pieces.get(i..).unwrap_or(&[]);
        let (advance, room) = self.tab_advance(stop, absolute, end, after);
        if advance <= Length::ZERO {
            return;
        }
        self.push_tab(
            Piece::Tab(None),
            (stop, None),
            (absolute, advance, room),
            after,
        );
        self.implicit_decimal = ImplicitDecimal::Active;
    }

    /// Whether a tab here would move from inside the line to a stop past its end, on a line
    /// that holds something: a default stop, or a custom left stop, not the hanging indent,
    /// where the frame's [`LineBreaking::left_stops_to_line_end`] says so. Such a tab starts the next line, and so does a tab after
    /// spaces that have run past the end. A line that already runs past its end, after a custom
    /// stop there, keeps its tabs.
    fn stop_past_end(&self) -> bool {
        let absolute = self.start() + self.x;
        let end = self.start() + self.width();
        let at_implicit = self.is_at_implicit_decimal(absolute);
        let (stop, default) = self
            .frame
            .tabs
            .next_stop_for_tab(absolute, false, at_implicit);
        let past = if absolute <= end {
            stop.position > end
        } else {
            self.room == Length::ZERO
        };
        let moves = default || self.left_stop_to_line_end(stop);
        moves && !self.line.placed.is_empty() && past && !self.keeps_tab_after_aligned_text()
    }

    /// Whether a tab here keeps its next stop past the line's end because the last tab of the
    /// line placed its text at a right or a decimal stop, where the line runs on after a tab past
    /// its end ([`PastEndTabs::RunOn`]). A tab after centered or left-aligned text does not.
    fn keeps_tab_after_aligned_text(&self) -> bool {
        // quirk: TabPastEndBefore15::RunsOn (src/quirks.rs)
        self.frame.breaking.past_end_tabs == PastEndTabs::RunOn
            && self
                .line
                .placed
                .iter()
                .rev()
                .find(|placed| {
                    matches!(
                        placed.piece,
                        Piece::Tab(_) | Piece::PositionTab(..) | Piece::LabelTab(_)
                    )
                })
                .is_some_and(|placed| {
                    matches!(placed.piece, Piece::Tab(_))
                        && matches!(placed.tab, Some(TabKind::Right | TabKind::Decimal))
                })
    }

    /// The stop that the tab `piece` at `absolute` goes to on a line ending at `end`, with
    /// `at_implicit` where it stands at a cell's implicit decimal stop. A positional tab goes to
    /// its own stop, whatever the tab stops of the paragraph.
    fn stop_of(&self, piece: &Piece, absolute: Length, at_implicit: bool, end: Length) -> TabStop {
        let stop = match piece {
            Piece::PositionTab(_, stop) => *stop,
            Piece::LabelTab(_) => self.frame.tabs.next_stop_from(absolute, true).0,
            _ => {
                self.frame
                    .tabs
                    .next_stop_for_tab(absolute, false, at_implicit)
                    .0
            }
        };
        self.stop_or_line_end(piece, stop, end)
    }

    /// The stop that a tab goes to: `stop`, or, for a tab to a custom left stop past the line's
    /// end that the frame's [`LineBreaking::left_stops_to_line_end`] sends to the line's end, a stop of the same kind
    /// and leader at the line's end.
    fn stop_or_line_end(&self, piece: &Piece, stop: TabStop, end: Length) -> TabStop {
        if matches!(piece, Piece::Tab(_)) && stop.position > end && self.left_stop_to_line_end(stop)
        {
            TabStop {
                position: end,
                ..stop
            }
        } else {
            stop
        }
    }

    /// Whether `stop` is a custom left stop, not the hanging indent, that the frame's
    /// [`LineBreaking::left_stops_to_line_end`] sends to the line's end when it lies past it.
    fn left_stop_to_line_end(&self, stop: TabStop) -> bool {
        // quirk: LeftStopPastEnd (src/quirks.rs)
        stop.kind == TabKind::Left
            && self.frame.tabs.is_custom(stop)
            && self.frame.breaking.left_stops_to_line_end
    }

    /// How far the text `after` a tab starts from the tab's start, placed at `stop` that lies
    /// `gap` from it: by the text's width at a right stop, half of it at a center stop, and the
    /// width before the decimal point at a decimal stop.
    fn at_stop(&self, stop: TabStop, gap: Length, after: &[Piece]) -> Length {
        gap - self.before_stop(stop.kind, after).0
    }

    /// The part of the text `after` a tab that lies before its stop of `kind`, as its width and
    /// what the line fit counts beside its advances ([`following_measure`]): all of it at a
    /// right stop, half of it at a center stop, the part before the decimal point at a decimal
    /// stop (after it in a right-to-left paragraph's left-to-right text), and none at a left stop.
    fn before_stop(&self, kind: TabKind, after: &[Piece]) -> (Length, i64) {
        match kind {
            TabKind::Right => following_measure(after, None),
            TabKind::Center => {
                let (width, rounding) = following_measure(after, None);
                (width.div_toward_zero(2), rounding / 2)
            }
            TabKind::Decimal => before_decimal(after, self.frame.tabs.is_right_to_left()),
            TabKind::Left => (Length::ZERO, 0),
        }
    }

    /// Computes the advance and updated overrun room for a tab moving from `absolute` to `stop`
    /// on a line ending at `end`, given the pieces `after` the tab.
    fn tab_advance(
        &self,
        stop: TabStop,
        absolute: Length,
        end: Length,
        after: &[Piece],
    ) -> (Length, Length) {
        let gap = stop.position - absolute;
        // The line may run on up to a stop that lies past its end, which lets the text after a
        // right, center or decimal stop line up there, or, where the line runs on after such a
        // tab, up to its limit from the column edge.
        let mut room = self.room.max(stop.position - end);
        if stop.position > end && self.frame.breaking.past_end_tabs == PastEndTabs::RunOn {
            // quirk: TabPastEndBefore15::RunsOn (src/quirks.rs)
            room = room.max(crate::params::PAST_END_LINE_LIMIT - end);
        }
        let at_stop = self.at_stop(stop, gap, after);
        // quirk: AlignedTabOverrun (src/quirks.rs)
        let advance = match stop.kind {
            TabKind::Right | TabKind::Center | TabKind::Decimal
                if self.frame.breaking.ends_aligned_text =>
            {
                // Text that would end past its limit from its stop, wherever the stop lies,
                // ends there instead, but never starts left of the tab. The limit is the end
                // of the text area for a stop past the line's end and inside the area, which
                // a right indent leaves between the two, and the line's end otherwise; the
                // line runs on to where the text ends, and never past the limit.
                let width = following_width(after, None);
                if stop.position >= end && !self.frame.limits_past_end {
                    let advance = at_stop.max(Length::ZERO);
                    room = room.max(absolute + advance + width - end);
                    advance
                } else {
                    let limit = if stop.position > end && stop.position <= self.frame.area_width {
                        self.frame.area_width
                    } else {
                        end
                    };
                    let advance = at_stop.min(limit - absolute - width).max(Length::ZERO);
                    room = room.max((absolute + advance + width).min(limit) - end);
                    advance
                }
            }
            _ => at_stop,
        };
        (advance.max(Length::ZERO), room)
    }

    fn place_tab(&mut self, piece: Piece, after: &[Piece]) {
        let absolute = self.start() + self.x;
        let at_implicit = matches!(piece, Piece::Tab(_)) && self.is_at_implicit_decimal(absolute);
        if self.implicit_decimal == ImplicitDecimal::Active {
            self.implicit_decimal = ImplicitDecimal::Done;
        }
        let end = self.start() + self.width();
        let stop = self.stop_of(&piece, absolute, at_implicit, end);
        let (advance, room) = self.tab_advance(stop, absolute, end, after);
        self.push_tab(piece, (stop, stop.leader), (absolute, advance, room), after);
    }

    /// Places the tab `piece` of `advance` from `absolute` to `stop`, with `leader` filling its
    /// space, which lets the line run `room` past its width before the text `after` it, and keeps
    /// what the line fit counts for its place ([`Self::tab_rounding`]) and for the room's end
    /// ([`Self::limit_rounding`]).
    fn push_tab(
        &mut self,
        piece: Piece,
        (stop, leader): (TabStop, Option<char>),
        (absolute, advance, room): (Length, Length, Length),
        after: &[Piece],
    ) {
        let rounding = self.tab_rounding(stop, absolute, advance, after);
        self.room_rounding = self.limit_rounding(room, absolute + advance, rounding, after);
        self.room = room;
        self.push(piece, advance);
        self.tab_rounding = rounding;
        if let Some(placed) = self.line.placed.last_mut() {
            placed.leader = leader;
            placed.tab = Some(stop.kind);
        }
    }

    /// What the line fit counts for the end of `room` past the line's width, which a tab gives
    /// whose text `after` starts at `start` from the column's edge, where the fit counts
    /// `rounding` for the tab's place: where the line runs on to the end of that text, the
    /// rounding at that end, so that the text ends at its limit in the fit too; where it runs on
    /// to a stop or another limit, that length's nearest part ([`Self::twips_rounding`]); and
    /// where the room stays, what the fit counted for it.
    fn limit_rounding(&self, room: Length, start: Length, rounding: i64, after: &[Piece]) -> i64 {
        if room == self.room {
            return self.room_rounding;
        }
        let (width, text) = following_measure(after, None);
        if start + width == self.start() + self.width() + room {
            rounding + text
        } else {
            self.twips_rounding(self.width() + room)
        }
    }

    /// What the line fit counts for the place of a tab of `advance` from `absolute` to `stop`,
    /// beside the rounding of the pieces after it ([`fit_rounding`]). The text after the tab
    /// starts from its stop, which enters the fit at its nearest whole part as the line's width
    /// does ([`Self::twips_rounding`]); a tab to a right, center or decimal stop takes its width
    /// from the text `after` it, which the fit counts in its own unit too, so that it takes back
    /// the rounding of the part of the text that lies before the stop, or of all of it where it
    /// ends the text at its limit. A tab that the text leaves no width keeps what the fit counted
    /// before it.
    fn tab_rounding(
        &self,
        stop: TabStop,
        absolute: Length,
        advance: Length,
        after: &[Piece],
    ) -> i64 {
        let (before, rounding) = self.before_stop(stop.kind, after);
        let at_stop = stop.position - absolute - before;
        if at_stop >= Length::ZERO && advance == at_stop {
            self.twips_rounding(stop.position - self.start()) - rounding
        } else if advance > Length::ZERO {
            let (width, all) = following_measure(after, None);
            self.twips_rounding(absolute + advance + width - self.start()) - all
        } else {
            self.placed_rounding()
        }
    }

    /// Fast `O(1)` continuation path for an overlong word already cached in `self.split_word`.
    ///
    /// Returns `Some(next_index)` when the line is empty and the remaining tail `pieces[i..end]`
    /// is mathematically guaranteed to overflow even under maximum possible shrink, punctuation
    /// compression, hanging punctuation, and trailing trim, jumping straight to `place_split`.
    fn try_split_word_fast_path(&mut self, pieces: &[Piece], i: usize) -> Option<usize> {
        if !self.line.placed.is_empty() || self.frame.word_overflow != WordOverflow::Split {
            return None;
        }
        let cache = self.split_word.as_ref()?;
        if i < cache.origin || i >= cache.vis_end || i >= cache.body_end {
            return None;
        }
        if cache.had_joined_space && !is_word_body_glyph(pieces.get(i)) {
            return None;
        }
        if cache.has_auto_hyphen && self.can_auto_hyphenate_empty_line() {
            return None;
        }
        let offset = i - cache.origin;
        let vis_w = *cache.suffix_vis_width.get(offset)?;
        let vis_r = *cache.suffix_vis_rounding.get(offset)?;
        let border = *cache.suffix_border_extra.get(offset)?;
        let suffix_over = *cache.suffix_max_over.get(offset)?;
        let visible = vis_w + cache.vis_tail_adjust + border;
        let rounding = vis_r + cache.vis_hyphen_rounding;
        let (lower_w, max_nat_w, min_r) = if cache.last_hangs {
            let hang_w = vis_w + cache.hang_width_delta;
            let hang_r = vis_r + cache.hang_rounding_delta;
            (
                visible.min(hang_w),
                visible.max(hang_w),
                rounding.min(hang_r),
            )
        } else {
            (visible, visible, rounding)
        };
        let width = self.width();
        let nat_over = self
            .frame
            .shrink
            .of_natural(self.first_line_indent() + max_nat_w)
            .unwrap_or(Length::ZERO)
            .max(Length::ZERO);
        let max_over = nat_over + suffix_over + cache.tail_mark_allowance;
        let worst_rounding = min_r - self.twips_rounding(width);
        if ends_within(lower_w - width - max_over, worst_rounding) {
            return None;
        }
        let end = cache.end;
        let word = pieces.get(i..end).unwrap_or(&[]);
        Some(i + self.place_split(word))
    }

    /// Whether automatic hyphenation is active and eligible on the current empty line.
    fn can_auto_hyphenate_empty_line(&self) -> bool {
        let Some(rules) = self.frame.hyphenation else {
            return false;
        };
        let under_limit = rules
            .limit
            .is_none_or(|limit| self.hyphen_lines < limit.get());
        let outside_zone = rules.zone.is_none_or(|zone| self.width() > zone);
        under_limit && outside_zone
    }

    /// Splits `pieces[i..end]` via `place_split` and caches suffix metrics for its remaining tail
    /// when `place_split` does not consume the whole word.
    fn split_and_cache(
        &mut self,
        pieces: &[Piece],
        i: usize,
        end: usize,
        had_joined_space: bool,
    ) -> usize {
        let word = pieces.get(i..end).unwrap_or(&[]);
        let placed = self.place_split(word);
        let next = i + placed;
        if next < end {
            let needs_cache = self
                .split_word
                .as_ref()
                .is_none_or(|c| c.end != end || next < c.origin);
            if needs_cache {
                self.split_word =
                    SplitWordCache::build(pieces, next, end, had_joined_space, self.frame);
            }
        }
        next
    }

    fn place_word(&mut self, pieces: &[Piece], i: usize) -> usize {
        if let Some(next) = self.try_split_word_fast_path(pieces, i) {
            return next;
        }
        if self.split_word.as_ref().is_some_and(|c| i >= c.end) {
            self.split_word = None;
        }
        let (base_end, had_joined_space) = word_end_with_joined(pieces, i, self.frame, false);
        let end = self.line_cap_ea_symbol_end(pieces, i, base_end);
        let word = pieces.get(i..end).unwrap_or(&[]);
        let ends = self.fitted_end_spaces(word, pieces.get(end));
        let wrapping_extra_space = self.is_wrapping_extra_space(word);
        let (visible, rounding) = self.tested_word(word, ends, wrapping_extra_space);
        if self.thai != ThaiText::OnLine {
            self.thai = if word.iter().any(is_thai) {
                ThaiText::InWord
            } else {
                ThaiText::None
            };
        }
        let ends_paragraph = self.non_space_end <= end;
        let place = WordPlace::of(ends_paragraph, self.frame.overflow_punct);
        let fit = self.fit_ending(visible, rounding, self.punctuation_over(word, place), ends);
        // Spaces that follow a word stay on its line, even one that runs past its width
        // because its spaces shrink (or, from compatibility mode 15, because an inline object
        // overflowed the line), so that no wrapped line starts with them.
        let room = self.shrink.max(self.ea_space_shrink).max(
            self.frame
                .shrink
                .of_natural(self.first_line_indent() + self.x)
                .unwrap_or(Length::ZERO),
        );
        let after_overflowing_object = self.frame.breaking.overflow_object_spaces
            == OverflowObjectSpaces::Keep
            && self
                .line
                .placed
                .iter()
                .rev()
                .find(|p| !is_trailing_space(&p.piece))
                .is_some_and(|p| matches!(p.piece, Piece::Object { .. }));
        let spaces = !self.line.hung
            && !wrapping_extra_space
            && word.iter().all(is_trailing_space)
            && (self.x <= self.width() + room || after_overflowing_object);
        let overflows = self.line.hung || !fit.fits();
        if overflows
            && !spaces
            && self.place_hanging_word(word, (visible, rounding), ends_paragraph)
        {
            return end;
        }
        if overflows
            && !spaces
            && !self.line.hung
            && let Some(point) = self.hyphen_point(word)
        {
            return i + self.place_to_point(word, point, fit);
        }
        if overflows
            && !spaces
            && !Self::holds_unsplit_span(word)
            && self.should_split_after_tab(word)
        {
            return self.split_and_cache(pieces, i, end, had_joined_space || end != base_end);
        }
        if overflows
            && !self.line.placed.is_empty()
            && !spaces
            && self.wrap_before_word(pieces, i, word, fit, ends_paragraph)
        {
            return i;
        }
        if !ends_within(
            self.x + visible - self.width() - self.trailing_trim_over(word),
            self.split_rounding(rounding),
        ) && self.line.placed.is_empty()
            && !Self::holds_unsplit_span(word)
            && self.frame.word_overflow == WordOverflow::Split
        {
            return self.split_and_cache(pieces, i, end, had_joined_space || end != base_end);
        }
        self.line.kept = Some(self.fit(visible, rounding));
        for piece in word {
            self.push(*piece, advance(piece));
        }
        end
    }

    /// The width of `word` that its fit tests, with the border padding before it, beside what the
    /// line fit counts with its advances ([`fit_rounding`]): all of it for an extra trailing space
    /// that wraps (`wrapping_extra_space`, [`Self::is_wrapping_extra_space`]), and otherwise its
    /// visible part with the spaces `ends` at its end that count in its fit.
    fn tested_word(
        &self,
        word: &[Piece],
        ends: EndSpaces,
        wrapping_extra_space: bool,
    ) -> (Length, i64) {
        let (full, visible) = widths_with_end(word, self.restores_closed_punct_kern());
        let border_pad = border_extra(self.active_border, word);
        if wrapping_extra_space {
            (full + border_pad, full_rounding(word))
        } else {
            (
                visible + ends.width + border_pad,
                visible_rounding(word) + ends.rounding,
            )
        }
    }

    /// Whether `word` holds a span that a line never splits by its letters: a fitted span
    /// (`w:fitText`) or a phonetic guide.
    fn holds_unsplit_span(word: &[Piece]) -> bool {
        word.iter().any(|p| {
            matches!(p, Piece::Glyph(g)
                if g.fit_text.is_some() || g.phonetic_guide == crate::text::PhoneticGuide::Inside)
        })
    }

    /// Whether `word` is an extra trailing space (after a trailing space already placed on the
    /// current line) that must be tested against the line width under [`TrailSpaces::Wrap`].
    fn is_wrapping_extra_space(&self, word: &[Piece]) -> bool {
        self.frame.breaking.trail_spaces == TrailSpaces::Wrap
            && self
                .line
                .placed
                .last()
                .is_some_and(|p| is_trailing_space(&p.piece))
            && word.iter().all(is_trailing_space)
    }

    /// The spaces at the end of `word` that count in its fit ([`Frame::end_space_fit`]).
    fn fitted_end_spaces(&self, word: &[Piece], next: Option<&Piece>) -> EndSpaces {
        if self.frame.end_space_fit == EndSpaceFit::WithoutSpaces
            || !self.line.holds_left_to_right_text()
        {
            return EndSpaces::default();
        }
        let Some(last) = word.iter().rposition(|piece| !is_space(piece)) else {
            return EndSpaces::default();
        };
        let letter = |piece: Option<&Piece>| {
            piece
                .and_then(run_glyph)
                .is_some_and(|glyph| right_to_left(glyph.ch))
        };
        let between = self.frame.end_space_fit.between_letters(&self.line)
            && letter(word.get(last))
            && letter(next);
        let start = EndSpaces {
            starts_right_to_left: letter(word.first()),
            ..EndSpaces::default()
        };
        word.iter()
            .skip(last + 1)
            .take_while(|piece| is_space(piece) && (between || run_rtl(piece) == Some(true)))
            .fold(start, |ends, piece| EndSpaces {
                width: ends.width + advance(piece) + counted(piece),
                rounding: ends.rounding + fit_rounding(piece),
                count: ends.count + 1,
                shrink: ends.shrink + self.frame.shrink.of(advance(piece) + fit_difference(piece)),
                ..ends
            })
    }

    /// The index in `word`, which does not fit, of its last automatic hyphenation point whose
    /// part, with the hyphen, fits on the line, where the line may end at a point: after fewer
    /// lines in a row that end at a point than the limit, and where the zone holds, when the
    /// room that the line leaves for the word is wider than the zone.
    fn hyphen_point(&self, word: &[Piece]) -> Option<usize> {
        let rules = self.frame.hyphenation?;
        if rules
            .limit
            .is_some_and(|limit| self.hyphen_lines >= limit.get())
        {
            return None;
        }
        if rules.zone.is_some_and(|zone| self.width() - self.x <= zone) {
            return None;
        }
        (0..word.len()).rev().find(|&k| {
            let Some(part) = word.get(..=k).filter(
                |part| matches!(part.last(), Some(Piece::Glyph(g)) if g.ch == AUTOMATIC_HYPHEN),
            ) else {
                return false;
            };
            let (_, visible) = widths(part);
            let rounding = visible_rounding(part);
            self.fit_with(
                visible,
                rounding,
                self.punctuation_over(part, WordPlace::Inside),
            )
            .fits()
        })
    }

    /// Places the part of `word` up to its automatic hyphenation point at `point`, which shows
    /// a hyphen, and ends the line there. Returns the count of pieces placed. `wrapped` is the
    /// decision that the whole word did not fit.
    fn place_to_point(&mut self, word: &[Piece], point: usize, wrapped: Fit) -> usize {
        let part = word.get(..=point).unwrap_or(&[]);
        let (_, visible) = widths(part);
        self.line.kept = Some(self.fit_with(
            visible,
            visible_rounding(part),
            self.punctuation_over(part, WordPlace::Inside),
        ));
        for piece in part {
            self.push(*piece, advance(piece));
        }
        settle_soft_hyphens(&mut self.line, true);
        self.line.wrapped = Some(wrapped);
        self.ends_at_point = true;
        self.finish(LineEnd::Wrap);
        part.len()
    }

    /// Keeps `word` on the current line with its trailing mark hanging past the right margin when
    /// hanging punctuation is enabled (`OverflowPunct::Hang`), the line is not already hung, no
    /// trailing tab sits right before `word`, and either the pieces before the mark fit or (under
    /// [`ShrinkCap::EachHalf`] with `compressPunctuation`) the unified elasticity budget with the
    /// hanging mark's full em accepts the word. Where the mark fits within the line's inner
    /// compression capacity, the line keeps the word inside the margin (`hung = false`).
    fn place_hanging_word(
        &mut self,
        word: &[Piece],
        (visible, rounding): (Length, i64),
        ends_paragraph: bool,
    ) -> bool {
        if self.frame.overflow_punct != OverflowPunct::Hang
            || self.line.hung
            || self.has_trailing_tab()
        {
            return false;
        }
        let within = if let Some(compression) = self
            .frame
            .punctuation
            .filter(|c| c.cap == ShrinkCap::EachHalf)
        {
            let Some(within) =
                self.fits_each_half_hanging(compression, word, (visible, rounding), ends_paragraph)
            else {
                return false;
            };
            within
        } else {
            if !self.fits_before_hang(word, ends_paragraph) {
                return false;
            }
            self.stays_within(word, (visible, rounding))
        };
        self.line.kept = Some(self.fit(visible, rounding));
        for piece in word {
            self.push(*piece, advance(piece));
        }
        self.line.hung = !within;
        true
    }

    /// Under [`ShrinkCap::EachHalf`] (mode 15+) with `compressPunctuation` and
    /// [`OverflowPunct::Hang`], tests whether `word` ending in a hanging punctuation mark stays
    /// on the line, and if so returns `Some(stays_inside)`.
    ///
    /// When the prefix before the mark already fits without punctuation compression, the word
    /// always stays on the line and hangs. Otherwise the hanging mark contributes its full em to
    /// the line's compression capacity (`inner_punct_cap + auto_cap + mark_em`) in the unified
    /// mode-15 elasticity check; if the whole word's overrun fits within that elasticity budget,
    /// the word stays on the line and remains inside the margin (`true`) whenever its overrun fits
    /// within the inner-compression capacity (`inner_punct_cap + auto_cap + mark_blank_half`), or
    /// hangs (`false`) otherwise.
    fn fits_each_half_hanging(
        &self,
        compression: Compression,
        word: &[Piece],
        (visible, rounding): (Length, i64),
        ends_paragraph: bool,
    ) -> Option<bool> {
        let rest = self.hanging_prefix(word, ends_paragraph)?;
        let last = word.iter().rposition(|piece| !is_trailing_space(piece))?;
        let Piece::Glyph(mark) = word.get(last)? else {
            return None;
        };
        let (prefix_full, _) = widths(rest);
        let natural_prefix = self.fit_with(prefix_full, full_rounding(rest), Length::ZERO);
        let mark_em = mark
            .punctuation_half
            .full_em(mark.advance - mark.trailing_auto_space);
        let mark_blank_half = if !mark.label
            && mark.punctuation_half.unshorten_at_line_end(true).is_open()
            && compression.marks.has_half(mark.ch)
            && mark.east_asian_language != Some(EastAsianLanguage::Script(EastAsianScript::Korean))
        {
            mark_em.div_toward_zero(2)
        } else {
            Length::ZERO
        };
        let inner_halves = self
            .blank
            .and(Halves::of_with_end(rest, compression.marks, None));
        let end_gap = match self.line.placed.last().map(|p| &p.piece) {
            Some(Piece::Glyph(g)) if compressible_auto_space(g) => g.trailing_auto_space,
            _ => Length::ZERO,
        };
        let auto_short = (self.auto_space - end_gap).max(Length::ZERO);
        let auto_short_count = self
            .auto_space_count
            .saturating_sub(usize::from(end_gap > Length::ZERO));
        let (word_auto, _) = word_auto_space(word, compression.cap);
        let auto_cap = (self.auto_space + word_auto).div_toward_zero(2);
        let inner_punct_cap = inner_halves.total_em.div_toward_zero(2);
        let inside_cap = inner_punct_cap + auto_cap + mark_blank_half;
        if natural_prefix.fits() {
            return Some(self.fit_with(visible, rounding, inside_cap).fits());
        }
        let stretch = self.stretch();
        let em = if inner_halves.em > Length::ZERO {
            inner_halves.em
        } else {
            self.compression_line_em(word).max(mark_em)
        };
        let shrink_cap_hang = inner_punct_cap + auto_cap + mark_em;
        let allowed_hang = if stretch.has_spaces && (stretch.cjk_gaps <= 0 || em <= Length::ZERO) {
            self.punctuation_over(rest, WordPlace::BeforeHang) + mark_em
        } else {
            compression.each_half_elasticity(
                shrink_cap_hang,
                (auto_short, auto_short_count, em),
                stretch,
            )
        };
        if self.x + self.counted + visible > self.width() + self.room + allowed_hang {
            return None;
        }
        Some(self.fit_with(visible, rounding, inside_cap).fits())
    }

    /// Whether the trailing mark of `word`, which would hang, stays within the line instead: a
    /// Traditional Chinese mark that stands in the middle of its em under [`ShrinkCap::Line`]
    /// ([`Self::shrinks_instead_of_hanging`]) where the line's marks, the mark's own blank
    /// quarters among them, can take the overrun ([`WordPlace::Hanging`]).
    fn stays_within(&self, word: &[Piece], (visible, rounding): (Length, i64)) -> bool {
        let Some(Piece::Glyph(mark)) = word.iter().rev().find(|piece| !is_trailing_space(piece))
        else {
            return false;
        };
        if !self.shrinks_instead_of_hanging(mark) {
            return false;
        }
        self.fit_with(
            visible,
            rounding,
            self.punctuation_over(word, WordPlace::Hanging),
        )
        .fits()
    }

    /// The pieces of `word` before a trailing mark matched by `Kinsoku::hangs`, or `None`.
    /// Checks the mark glyph's own run `w:lang w:eastAsia` when present (so an explicit
    /// non-East-Asian run language disables hanging, and an explicit East Asian run language
    /// activates its script's hanging set under `OverflowPunct::Hang`). A word that ends its
    /// paragraph (`ends_paragraph`) with a mark that the line shrinks instead
    /// ([`Self::shrinks_instead_of_hanging`]) has none.
    fn hanging_prefix<'w>(&self, word: &'w [Piece], ends_paragraph: bool) -> Option<&'w [Piece]> {
        if self.frame.overflow_punct == OverflowPunct::Off {
            return None;
        }
        let last = word.iter().rposition(|piece| !is_trailing_space(piece))?;
        let (Some(Piece::Glyph(mark)), Some(rest)) = (word.get(last), word.get(..last)) else {
            return None;
        };
        let hangs = match mark.east_asian_language {
            _ if ends_paragraph && self.shrinks_instead_of_hanging(mark) => false,
            Some(EastAsianLanguage::NonEastAsian) => false,
            Some(EastAsianLanguage::Script(script)) => Kinsoku::of(script).hangs(mark.ch),
            None => self.frame.kinsoku.is_some_and(|k| k.hangs(mark.ch)),
        };
        hangs.then_some(rest)
    }

    /// Whether the line's marks shrink under [`ShrinkCap::Line`] and `mark` is a Traditional
    /// Chinese mark that stands in the middle of its em with its blank half: at the end of a
    /// paragraph, Word keeps such a mark within the line by shrinking the marks, or wraps its
    /// word, and never hangs it; inside the paragraph, it hangs it only where the marks cannot
    /// keep it ([`Self::stays_within`]).
    fn shrinks_instead_of_hanging(&self, mark: &Glyph) -> bool {
        self.frame.punctuation.is_some_and(|compression| {
            compression.cap == ShrinkCap::Line && compression.marks == BlankMarks::Traditional
        }) && mark.punctuation_half.unshorten_at_line_end(false).is_open()
            && centered_mark(mark.ch)
    }

    /// Whether `word` ends with a hanging punctuation mark and its preceding pieces fit within
    /// the line's width, tab room, space shrink, and punctuation compression.
    fn fits_before_hang(&self, word: &[Piece], ends_paragraph: bool) -> bool {
        let Some(rest) = self.hanging_prefix(word, ends_paragraph) else {
            return false;
        };
        // `rest` is followed by the hanging mark on the same line, so any internal spaces and
        // punctuation kerning between `rest` and that hanging mark stay active.
        let (prefix_full, _) = widths(rest);
        let over = self.punctuation_over(rest, WordPlace::BeforeHang);
        self.fit_with(prefix_full, full_rounding(rest), over).fits()
    }

    /// Whether a trailing tab sits at the end of the line after at least one earlier piece.
    fn has_trailing_tab(&self) -> bool {
        self.line.placed.len() >= 2
            && matches!(
                self.line.placed.last().map(|p| &p.piece),
                Some(Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..))
            )
    }

    /// The numbers of the decision whether a word of visible width `word`, beside which the
    /// line fit counts `rounding`, fits after the pieces placed so far.
    fn fit(&self, word: Length, rounding: i64) -> Fit {
        self.fit_with(word, rounding, Length::ZERO)
    }

    /// How far the line may run past its width for `word` because a trailing full-width closing
    /// mark gives up its blank right half at line end.
    fn trailing_trim_over(&self, word: &[Piece]) -> Length {
        self.frame
            .punctuation
            .and_then(|c| trailing_closing_half(word, c.trailing_trim))
            .map_or(Length::ZERO, |(_, half)| half)
    }

    /// How far the line may run past its width for `word`, which stands at `place` in its
    /// paragraph, because its punctuation, automatic spaces, or pre-mode-15 shrinkable spaces
    /// shrink.
    fn punctuation_over(&self, word: &[Piece], place: WordPlace) -> Length {
        let ea_space_cap = if self.frame.ea_space_shrink == EastAsianSpaceShrink::QuarterFace {
            self.ea_space_shrink + word_nbsp_shrink(word)
        } else {
            Length::ZERO
        };
        let Some(compression) = self.frame.punctuation else {
            return if ea_space_cap > Length::ZERO {
                self.line_cap_reach(word, Length::ZERO, place)
                    .map_or(ea_space_cap, |reach| ea_space_cap.min(reach))
            } else {
                Length::ZERO
            };
        };
        self.compression_over(compression, word, place, ea_space_cap)
    }

    /// Computes compression budget for `word` under active `compression`, adding `ea_space_cap`
    /// and applying the pre-mode-15 reach limit under [`ShrinkCap::Line`].
    fn compression_over(
        &self,
        compression: Compression,
        word: &[Piece],
        place: WordPlace,
        ea_space_cap: Length,
    ) -> Length {
        let (rest, trimmed, ends_at_word_end) =
            if let Some((last, half)) = trailing_closing_half(word, compression.trailing_trim) {
                (word.get(..last).unwrap_or(&[]), half, false)
            } else {
                let counted = compression.cap.counted(word, compression.marks, place);
                (counted, Length::ZERO, counted.len() == word.len())
            };
        let restore_closed = compression.trailing_trim == TrailingTrim::None;
        let unshorten_end =
            (ends_at_word_end && place != WordPlace::BeforeHang).then_some(restore_closed);
        let halves = self
            .blank
            .and(Halves::of_with_end(rest, compression.marks, unshorten_end));
        let end_gap = match self.line.placed.last().map(|p| &p.piece) {
            Some(Piece::Glyph(g)) if compressible_auto_space(g) => g.trailing_auto_space,
            _ => Length::ZERO,
        };
        let auto_short = (self.auto_space - end_gap).max(Length::ZERO);
        let auto_short_count = self
            .auto_space_count
            .saturating_sub(usize::from(end_gap > Length::ZERO));
        let (word_auto, word_auto_count) = word_auto_space(word, compression.cap);
        let auto_long = self.auto_space + word_auto;
        let auto_long_count = self.auto_space_count + word_auto_count;
        let line_em = self.compression_line_em(word);
        let reach_em = if halves.em > Length::ZERO {
            halves.em
        } else if auto_long > Length::ZERO {
            line_em
        } else {
            Length::ZERO
        };
        let compressed = compression.over_with_auto(
            halves,
            (
                auto_long,
                auto_long_count,
                auto_short,
                auto_short_count,
                line_em,
            ),
            self.stretch(),
        );
        let cap = halves.total_em.div_toward_zero(2) + auto_long.div_toward_zero(2);
        let mut over = trimmed + compressed.min(cap);
        if compression.cap == ShrinkCap::Line {
            over += ea_space_cap;
            self.line_cap_reach(word, reach_em, place)
                .map_or(over, |reach| over.min(reach))
        } else {
            over
        }
    }

    /// Widest full-width character em on the line or in `word`, used as a fallback reach em.
    fn compression_line_em(&self, word: &[Piece]) -> Length {
        if self.line_em > Length::ZERO {
            return self.line_em;
        }
        word.iter()
            .filter_map(|piece| match piece {
                Piece::Glyph(g) if !g.label && CharacterClass::FullWidthCell.contains(g.ch) => {
                    Some(
                        g.punctuation_half
                            .full_em(g.advance - g.trailing_auto_space),
                    )
                }
                _ => None,
            })
            .max()
            .unwrap_or(Length::ZERO)
    }

    /// Under [`ShrinkCap::Line`] (pre-mode-15 `compressPunctuation`), when a word overflows
    /// naturally and its boundary separates two non-`FullWidthCell` glyphs with at least one
    /// East Asian-slot symbol (such as `≧ | 2`), extends the candidate word across contiguous
    /// non-`FullWidthCell` EA-symbol boundaries so punctuation compression tests the whole
    /// compound (`≧2`) rather than compressing to split it.
    fn line_cap_ea_symbol_end(&self, pieces: &[Piece], i: usize, base_end: usize) -> usize {
        let uses_line_cap = self
            .frame
            .punctuation
            .is_some_and(|c| c.cap == ShrinkCap::Line);
        if self.line.placed.is_empty()
            || !uses_line_cap
            || base_end <= i
            || !ea_symbol_token_boundary(pieces.get(base_end - 1), pieces.get(base_end))
        {
            return base_end;
        }
        let word = pieces.get(i..base_end).unwrap_or(&[]);
        if self.frame.overflow_punct == OverflowPunct::Hang
            && let Some(kinsoku) = self.frame.kinsoku
            && let Some(Piece::Glyph(last)) = word.last()
            && kinsoku.hangs(last.ch)
        {
            return base_end;
        }
        let (_, visible) = widths_with_end(word, self.restores_closed_punct_kern());
        let ends = self.fitted_end_spaces(word, pieces.get(base_end));
        let border_pad = border_extra(self.active_border, word);
        let natural = self.fit_ending(
            visible + ends.width + border_pad,
            visible_rounding(word) + ends.rounding,
            Length::ZERO,
            ends,
        );
        if natural.fits() {
            return base_end;
        }
        let mut ext = base_end;
        while ext < pieces.len() && ea_symbol_token_boundary(pieces.get(ext - 1), pieces.get(ext)) {
            let next = word_end(pieces, ext, self.frame);
            if next <= ext {
                break;
            }
            ext = next;
        }
        ext
    }

    /// Pre-mode-15 (`ShrinkCap::Line`) reach cap for `word` after the pieces already placed on the
    /// line: when trailing space(s) precede `word`, the line before those spaces must fit within
    /// the line width (`trailing_spaces + visible_word_width`); when `word` continues a
    /// non-`FullWidthCell` compound across an East Asian-slot symbol already placed on the line
    /// (such as `≥` before `28`), measures the combined compound (`≥28`); otherwise
    /// [`ShrinkCap::Line`] uses half the preceding piece's advance for a single non-hanging glyph.
    fn line_cap_reach(&self, word: &[Piece], reach_em: Length, place: WordPlace) -> Option<Length> {
        let keep_trailing_spaces = place == WordPlace::BeforeHang;
        let trailing_spaces: Length = self
            .line
            .placed
            .iter()
            .rev()
            .take_while(|p| is_trailing_space(&p.piece))
            .map(|p| p.advance)
            .sum();
        if trailing_spaces > Length::ZERO {
            let pieces = ShrinkCap::reach_pieces(word, keep_trailing_spaces)?;
            let last_auto = match pieces.last() {
                Some(Piece::Glyph(g)) => g.trailing_auto_space,
                _ => Length::ZERO,
            };
            let visible: Length = pieces.iter().map(advance).sum::<Length>() - last_auto;
            return Some(trailing_spaces + visible);
        }
        if let Some(combined) = self.ea_symbol_combined_token(word) {
            return ShrinkCap::Line.reach(&combined, reach_em, None, keep_trailing_spaces);
        }
        let prev_half = self
            .line
            .placed
            .iter()
            .rev()
            .find(|p| p.advance > Length::ZERO)
            .and_then(|p| match p.piece {
                Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..) => None,
                _ => Some(p.advance.div_toward_zero(2)),
            });
        ShrinkCap::Line.reach(word, reach_em, prev_half, keep_trailing_spaces)
    }

    /// Whether `prev` continues the placed non-`FullWidthCell` compound before `cur` under
    /// [`ShrinkCap::Line`].
    fn ea_symbol_prefix_continues(&self, prev: &Piece, cur: &Piece) -> bool {
        is_non_fullwidth_token_glyph(prev)
            && !matches!(prev, Piece::Glyph(pg)
            if !is_ea_slot_symbol(prev)
                && ends_word_after(
                    pg,
                    Some(cur),
                    self.frame.kinsoku,
                    self.frame.breaking.dash_break,
                ))
    }

    /// When `word` starts with a non-`FullWidthCell` glyph immediately following a placed
    /// East Asian-slot symbol (such as `≥` before `28`, or `17∶` before `30）`), returns the
    /// combined token (`prefix + word`) for [`ShrinkCap::reach`].
    fn ea_symbol_combined_token(&self, word: &[Piece]) -> Option<Vec<Piece>> {
        let first = word.first()?;
        let last_placed = &self.line.placed.last()?.piece;
        if !is_non_fullwidth_token_glyph(first) || !is_ea_slot_symbol(last_placed) {
            return None;
        }
        let mut start = self.line.placed.len() - 1;
        while start > 0 {
            let prev = &self.line.placed.get(start - 1)?.piece;
            let cur = &self.line.placed.get(start)?.piece;
            if !self.ea_symbol_prefix_continues(prev, cur) {
                break;
            }
            start -= 1;
        }
        let mut combined = Vec::with_capacity((self.line.placed.len() - start) + word.len());
        if let Some(prefix) = self.line.placed.get(start..) {
            combined.extend(prefix.iter().map(|p| p.piece));
        }
        combined.extend_from_slice(word);
        Some(combined)
    }

    /// The trailing East Asian automatic space on the last placed piece of the current line,
    /// which is stripped if the line ends before the next word.
    fn trailing_auto_space(&self) -> Length {
        match self.line.placed.last().map(|p| &p.piece) {
            Some(Piece::Glyph(g)) if !g.label => g.trailing_auto_space,
            _ => Length::ZERO,
        }
    }

    /// Whether a line break restores `ClosedShortened` punctuation kerning at line end (mode 15+
    /// or without `compressPunctuation` trailing trim). `OpenShortened` always restores.
    fn restores_closed_punct_kern(&self) -> bool {
        self.frame
            .punctuation
            .is_none_or(|c| c.trailing_trim == TrailingTrim::None)
    }

    /// The East Asian punctuation kerning removed from the last placed glyph of the current line,
    /// which is restored if the line ends before the following mark.
    fn trailing_punct_kern(&self) -> Length {
        let restore_closed = self.restores_closed_punct_kern();
        match self.line.placed.last().map(|p| &p.piece) {
            Some(Piece::Glyph(g)) if !g.label => {
                g.punctuation_half.taken_at_line_end(restore_closed)
            }
            _ => Length::ZERO,
        }
    }

    /// The room that the line leaves when it ends here, and the gaps that it stretches over:
    /// its plain spaces after the last tab (with their Phase-1 half-width capacity) and its
    /// full-width-adjacent glyph gaps after the last tab.
    fn stretch(&self) -> LineStretch {
        let first = self.line.first_stretched();
        let raw_placed = self.line.placed.get(first..).unwrap_or(&[]);
        let trailing_spaces = raw_placed
            .iter()
            .rev()
            .take_while(|p| is_trailing_space(&p.piece))
            .count();
        let placed = raw_placed
            .get(..raw_placed.len() - trailing_spaces)
            .unwrap_or(&[]);
        let trailing_width: Length = raw_placed
            .get(raw_placed.len() - trailing_spaces..)
            .unwrap_or(&[])
            .iter()
            .map(|p| p.advance + counted(&p.piece))
            .sum();
        let (spaces, space_cap) = placed
            .iter()
            .filter(|p| stretches(&p.piece))
            .fold((0i64, Length::ZERO), |(n, cap), p| {
                (n + 1, cap + p.advance.div_toward_zero(2))
            });
        let full_width = |p: &Placed| matches!(p.piece, Piece::Glyph(g) if g.is_east_asian_cell());
        let labeled = |p: &Placed| matches!(p.piece, Piece::Glyph(g) if g.label);
        let cjk_gaps = i64::try_from(
            placed
                .windows(2)
                .filter(|pair| {
                    let (Some(a), Some(b)) = (pair.first(), pair.get(1)) else {
                        return false;
                    };
                    !labeled(a) && !labeled(b) && (full_width(a) || full_width(b))
                })
                .count(),
        )
        .unwrap_or(0);
        let gaps = if spaces > 0 { spaces } else { cjk_gaps };
        let end_gap = if trailing_spaces == 0 {
            self.trailing_auto_space()
        } else {
            Length::ZERO
        };
        let end_kern = if trailing_spaces == 0 {
            self.trailing_punct_kern()
        } else {
            Length::ZERO
        };
        LineStretch {
            room: self.width() - (self.x - trailing_width - end_gap + end_kern),
            gaps,
            has_spaces: spaces > 0,
            space_cap,
            cjk_gaps,
        }
    }

    /// [`Breaker::fit`] for a word whose line may run `punctuation` past its width because
    /// its punctuation shrinks.
    fn fit_with(&self, word: Length, rounding: i64, punctuation: Length) -> Fit {
        self.fit_ending(word, rounding, punctuation, EndSpaces::default())
    }

    /// [`Breaker::fit_with`] for a word whose fit counts the spaces `ends` at its end, which
    /// `word` and `rounding` hold.
    fn fit_ending(&self, word: Length, rounding: i64, punctuation: Length, ends: EndSpaces) -> Fit {
        // A word holds no space before its end, so only the spaces placed so far may shrink,
        // and the spaces right before it only when they stretch. The space of an operator
        // right before a term of an equation hangs where the line would end without the term,
        // so it counts in the room that the line leaves then, but as no space of the line.
        let last: Vec<&Placed> = self
            .line
            .placed
            .iter()
            .rev()
            .take_while(|p| self.stretching && (is_space(&p.piece) || is_operator_space(&p.piece)))
            .collect();
        let space: Length = last.iter().map(|p| p.advance).sum();
        let last_space_count = last.iter().filter(|p| stretches_plain(&p.piece)).count();
        let end = self.x + self.counted + word;
        let kept = self.frame.thai_keeps_spaces && self.thai != ThaiText::None;
        let over = if kept {
            Length::ZERO
        } else {
            self.frame
                .shrink
                .of_natural(self.first_line_indent() + end)
                .unwrap_or_else(|| self.shrink_over(&last, (space, word), last_space_count, ends))
        };
        Fit {
            width: self.width(),
            end,
            word,
            spaces: self.spaces,
            space,
            space_count: self.space_count,
            last_space_count,
            room: self.room,
            over: over + self.room + punctuation,
            shrinks: !kept && (self.frame.shrink.permille > 0 || self.frame.shrink.natural.1 > 0),
            rounding: self.placed_rounding() + rounding - self.width_rounding(),
        }
    }

    /// What the line fit counts beside the advances of the pieces placed on the line: for the
    /// place of its last tab ([`Self::tab_rounding`]), from which the place counts again, and
    /// for each piece placed after it ([`fit_rounding`]).
    const fn placed_rounding(&self) -> i64 {
        self.tab_rounding + self.placed_rounding_after_tab
    }

    /// What the line fit adds to the line's limit: to its width ([`Self::twips_rounding`]), or,
    /// where a tab lets the line run past it, to the room's end ([`Self::limit_rounding`]).
    fn width_rounding(&self) -> i64 {
        if self.room == Length::ZERO {
            self.twips_rounding(self.width())
        } else {
            self.room_rounding
        }
    }

    /// What a `length` from the line's start gains in the line fit ([`FitWidth`]), as a numerator
    /// over `params::ADVANCE_PARTS_PER_POINT` in half-EMUs: under [`FitWidth::NearestPart`], what
    /// a length of whole twips gains at its nearest whole part of a point, a half up, and nothing
    /// for another length or under [`FitWidth::Exact`].
    fn twips_rounding(&self, length: Length) -> i64 {
        match self.frame.breaking.fit_width {
            FitWidth::Exact => 0,
            FitWidth::NearestPart => whole_twips_gain(length),
        }
    }

    /// How far the line may run past its width because its spaces shrink ([`Shrink::over`]),
    /// for `word` after the spaces `last`, `last_count` of them spaces of width `space`, with
    /// the spaces `ends` at its end that count in its fit. Where the line counts right-to-left
    /// spaces beside text of a run without `w:rtl` ([`EndSpaceFit::WithRightToLeftSpaces`]),
    /// they are spaces of the line: those at the word's end shrink as its other spaces, and
    /// those right before the word, of runs with `w:rtl` or between right-to-left letters, stay
    /// written text of the line without the word, so that they leave it no room and are among
    /// its gaps.
    fn shrink_over(
        &self,
        last: &[&Placed],
        (space, word): (Length, Length),
        last_count: usize,
        ends: EndSpaces,
    ) -> Length {
        let rtl_before = last.iter().all(|p| run_rtl(&p.piece) == Some(true));
        let letters_before = self.frame.end_space_fit.between_letters(&self.line)
            && ends.starts_right_to_left
            && self
                .line
                .placed
                .iter()
                .rev()
                .find(|p| !is_space(&p.piece))
                .and_then(|p| run_glyph(&p.piece))
                .is_some_and(|glyph| right_to_left(glyph.ch));
        let kept_before = self.frame.end_space_fit != EndSpaceFit::WithoutSpaces
            && (rtl_before || letters_before)
            && !last.is_empty()
            && self.line.holds_left_to_right_text();
        let (space, hanging) = if kept_before {
            (Length::ZERO, 0)
        } else {
            (space, last_count)
        };
        let joints = if self.frame.shrink.joints == JointGaps::default() {
            JointCounts::default()
        } else {
            joints::joint_counts(&self.line.placed)
        };
        self.frame.shrink.over(
            self.shrink + ends.shrink,
            (space, word),
            (self.space_count + ends.count, hanging + ends.count),
            joints,
        )
    }

    /// Wraps the current non-empty line before an overflowing `word`, carrying a trailing tab
    /// onto the new line when present. Returns `true` when that carried-over tab stays within the
    /// line width (`self.room == Length::ZERO`) so `word` must be re-evaluated after it.
    fn wrap_before_word(
        &mut self,
        pieces: &[Piece],
        i: usize,
        word: &[Piece],
        fit: Fit,
        ends_paragraph: bool,
    ) -> bool {
        // The tab immediately before a word that does not fit goes to the next line with it,
        // leaving earlier pieces (including earlier tabs) on this line.
        let tab = self.take_trailing_tab();
        settle_soft_hyphens(&mut self.line, tab.is_none());
        self.line.wrapped = Some(fit);
        let _ = (word, ends_paragraph);
        self.finish(LineEnd::Wrap);
        if let Some(tab) = tab {
            if matches!(tab, Piece::Tab(_)) {
                self.try_implicit_decimal(&[], 0);
            }
            self.place_tab(tab, pieces.get(i..).unwrap_or(&[]));
        } else {
            self.try_implicit_decimal(pieces, i);
        }
        tab.is_some() && self.room == Length::ZERO
    }

    /// Whether the line holds only a single tab and the first piece of `word` still fits after
    /// it, or ends with a list label's [`Piece::LabelTab`], so an overflowing word splits in
    /// place after the tab instead of wrapping to the next line.
    fn should_split_after_tab(&self, word: &[Piece]) -> bool {
        if matches!(
            self.line.placed.last().map(|p| &p.piece),
            Some(Piece::LabelTab(_))
        ) {
            return true;
        }
        let [only] = self.line.placed.as_slice() else {
            return false;
        };
        if !matches!(only.piece, Piece::Tab(_) | Piece::PositionTab(..)) {
            return false;
        }
        let Some(first) = word.first() else {
            return false;
        };
        let end_gap = match first {
            Piece::Glyph(g) => g.trailing_auto_space,
            _ => Length::ZERO,
        };
        let end_kern = match first {
            Piece::Glyph(g) => g
                .punctuation_half
                .taken_at_line_end(self.restores_closed_punct_kern()),
            _ => Length::ZERO,
        };
        self.x + self.counted + advance(first) - end_gap + end_kern + counted(first) <= self.width()
    }

    /// Removes the last tab at the end of the line when at least one piece stays before it.
    fn take_trailing_tab(&mut self) -> Option<Piece> {
        if self.line.placed.len() >= 2
            && matches!(
                self.line.placed.last().map(|p| &p.piece),
                Some(Piece::Tab(_) | Piece::PositionTab(..))
            )
        {
            let tab = self.line.placed.pop()?;
            self.x = tab.x;
            Some(tab.piece)
        } else {
            None
        }
    }

    /// What the line fit counts beside the advances when it tests whether a piece of an overlong
    /// word fits on its line, its width without the room of a tab, with `rounding` for the piece
    /// ([`fit_rounding`]): what it counts for the pieces placed since the line's last tab
    /// ([`Self::placed_rounding`]) and for the piece, less what the width gains
    /// ([`Self::twips_rounding`]).
    fn split_rounding(&self, rounding: i64) -> i64 {
        self.placed_rounding() + rounding - self.twips_rounding(self.width())
    }

    /// Places as many glyphs of an overlong word as fit, and at least one, each cluster tested
    /// as the line fit counts it ([`ends_within`]). The line ends when the rest of the word goes
    /// to the next line. A word that is placed whole, such as one inline picture wider than the
    /// line, keeps the line open, so that a paragraph that ends there gets no empty line after
    /// it.
    fn place_split(&mut self, word: &[Piece]) -> usize {
        let mut placed = 0;
        while placed < word.len() {
            let end = cluster_end(word, placed);
            let cluster = word.get(placed..end).unwrap_or_default();
            let cluster_adv: Length = cluster.iter().map(advance).sum();
            let cluster_counted: Length = cluster.iter().map(counted).sum();
            let end_gap = match cluster.last() {
                Some(Piece::Glyph(g)) => g.trailing_auto_space,
                _ => Length::ZERO,
            };
            let end_kern = match cluster.last() {
                Some(Piece::Glyph(g)) => g
                    .punctuation_half
                    .taken_at_line_end(self.restores_closed_punct_kern()),
                _ => Length::ZERO,
            };
            let pad = border_extra(self.active_border, cluster);
            let rounding = self.split_rounding(cluster.iter().map(fit_rounding).sum());
            if placed > 0
                && !ends_within(
                    self.x + self.counted + cluster_adv + pad - end_gap
                        + end_kern
                        + cluster_counted
                        - self.width(),
                    rounding,
                )
            {
                break;
            }
            for piece in cluster {
                self.push(*piece, advance(piece));
            }
            placed = end;
        }
        if placed < word.len() {
            self.finish(LineEnd::Split);
        }
        placed
    }

    /// Closes any currently open inline character border span on this line by emitting its
    /// trailing [`Piece::BorderPad`].
    fn close_active_border(&mut self) {
        if let Some((_, pad)) = self.active_border.take()
            && pad > Length::ZERO
        {
            self.push_border_pad(pad);
        }
    }

    /// Appends a [`Piece::BorderPad`] of `pad` to the current line without altering stretch state.
    fn push_border_pad(&mut self, pad: Length) {
        self.line.placed.push(Placed {
            piece: Piece::BorderPad(pad),
            x: self.x,
            advance: pad,
            leader: None,
            tab: None,
        });
        self.x += pad;
    }

    /// Emits border-edge padding when transitioning between inline character borders before `piece`.
    fn transition_border(&mut self, piece: Piece) {
        let next = match piece {
            Piece::Glyph(g) => g.run_border,
            Piece::Tab(_)
            | Piece::LabelTab(_)
            | Piece::PositionTab(..)
            | Piece::Object { .. }
            | Piece::CheckBox { .. }
            | Piece::Rule { .. } => None,
            _ => return,
        };
        if self.active_border == next {
            return;
        }
        if let Some((_, old_pad)) = self.active_border
            && old_pad > Length::ZERO
        {
            self.push_border_pad(old_pad);
        }
        if let Some((_, new_pad)) = next
            && new_pad > Length::ZERO
        {
            self.push_border_pad(new_pad);
        }
        self.active_border = next;
    }

    fn push(&mut self, piece: Piece, advance: Length) {
        self.transition_border(piece);
        self.line.placed.push(Placed {
            piece,
            x: self.x,
            advance,
            leader: None,
            tab: None,
        });
        self.x += advance;
        if is_thai(&piece) {
            self.thai = ThaiText::OnLine;
        }
        // Only the spaces and punctuation that a justified line stretches may shrink: a tab starts
        // the count again, and spaces count from the first piece after it that is not a space.
        if matches!(
            piece,
            Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
        ) {
            self.shrink = Length::ZERO;
            self.spaces = Length::ZERO;
            self.space_count = 0;
            self.stretching = false;
            self.counted = Length::ZERO;
            self.tab_rounding = 0;
            self.placed_rounding_after_tab = 0;
            self.blank = Halves::default();
            self.auto_space = Length::ZERO;
            self.auto_space_count = 0;
            self.ea_space_shrink = Length::ZERO;
        } else {
            self.placed_rounding_after_tab += fit_rounding(&piece);
            if !is_space(&piece) {
                self.record_ea_space_shrink(piece);
                self.stretching = true;
                if let Piece::Glyph(g) = piece {
                    self.record_glyph_spacing(g);
                }
            } else if self.stretching {
                self.record_stretched_space(piece, advance + fit_difference(&piece));
            }
        }
        self.counted += counted(&piece);
        if self.blank_counts(&piece) {
            let marks = self.frame.punctuation.map_or(BlankMarks::All, |c| c.marks);
            self.blank = self.blank.and(Halves::of(&[piece], marks));
        }
    }

    /// Accumulates `ea_space_shrink` for an interior shrinkable space piece (plain or NBSP).
    fn record_ea_space_shrink(&mut self, piece: Piece) {
        if self.stretching
            && shrinks_space(&piece)
            && let Piece::Glyph(g) = piece
        {
            self.ea_space_shrink += g.ea_space_shrink;
        }
    }

    /// Accumulates stretched-space and pre-mode-15 space-shrink totals for an interior space piece
    /// of the width `advance` that the fit test counts.
    fn record_stretched_space(&mut self, piece: Piece, advance: Length) {
        if stretches_plain(&piece) {
            self.shrink += self.frame.shrink.of(advance);
            self.spaces += advance;
            self.space_count += 1;
        }
        self.record_ea_space_shrink(piece);
    }

    /// Records the full-width em and compressible East Asian automatic space of a placed glyph.
    fn record_glyph_spacing(&mut self, glyph: Glyph) {
        if !glyph.label && CharacterClass::FullWidthCell.contains(glyph.ch) {
            let em = glyph
                .punctuation_half
                .full_em(glyph.advance - glyph.trailing_auto_space);
            self.line_em = self.line_em.max(em);
        }
        if compressible_auto_space(&glyph) {
            self.auto_space += glyph.trailing_auto_space;
            self.auto_space_count += 1;
        }
    }

    /// Whether the blank half of `piece`, the piece just placed, counts on this line: an opening
    /// mark that starts the line (including after leading ASCII spaces) never gives up its blank
    /// half.
    fn blank_counts(&self, piece: &Piece) -> bool {
        let opens_line = matches!(piece, Piece::Glyph(g) if opening_mark(g.ch))
            && self
                .line
                .placed
                .iter()
                .rev()
                .skip(1)
                .all(|p| is_space(&p.piece));
        !opens_line
    }
}

/// The end of the word that starts at `i`: its other glyphs, then the spaces after it. A word
/// also ends after a hyphen-minus, U+2010 HYPHEN, an en dash or an em dash, and after the space
/// of an operator where an equation may break ([`SpaceKind::Operator`]), when no more of that
/// space follows.
fn word_end(pieces: &[Piece], i: usize, frame: &Frame) -> usize {
    word_end_with(pieces, i, frame, false)
}

fn word_end_with(pieces: &[Piece], i: usize, frame: &Frame, break_auto_hyphen: bool) -> usize {
    word_end_with_joined(pieces, i, frame, break_auto_hyphen).0
}

fn word_end_with_joined(
    pieces: &[Piece],
    i: usize,
    frame: &Frame,
    break_auto_hyphen: bool,
) -> (usize, bool) {
    let mut j = i;
    let mut had_joined_space = false;
    loop {
        match pieces.get(j) {
            Some(Piece::Glyph(g))
                if !is_trailing_space_char(g.ch)
                    || matches!(
                        g.space,
                        SpaceKind::Equation
                            | SpaceKind::Assembly
                            | SpaceKind::Fixed
                            | SpaceKind::FormBlank
                            | SpaceKind::Symbol
                    ) =>
            {
                j += 1;
                if (g.space == SpaceKind::Operator && !pieces.get(j).is_some_and(is_operator_space))
                    || (break_auto_hyphen && is_hyphen_point(g.ch))
                    || ends_word_after(g, pieces.get(j), frame.kinsoku, frame.breaking.dash_break)
                {
                    return (j, had_joined_space);
                }
            }
            // The parts of a stacked fraction stay on one line, and a note's own mark with the
            // text after it.
            Some(
                Piece::BorderPad(_)
                | Piece::Shift(_)
                | Piece::Bar { .. }
                | Piece::Vinculum { .. }
                | Piece::Diagonal { .. }
                | Piece::Endnote(_)
                | Piece::NoteMarkEnd(_)
                | Piece::EndnoteMarkEnd(_)
                | Piece::DropDownEnd(_),
            ) => j += 1,
            // A single inline VML vector shape attaches to the word before it and allows a break
            // after it.
            Some(
                Piece::Object {
                    joins_before: true, ..
                }
                | Piece::Advance(_),
            ) => return (j + 1, had_joined_space),
            // A footnote reference's mark is text of its word, where the quirk says so: the
            // word goes on after it unless its last glyph and the next piece allow a break.
            // quirk: NoteReferenceBreak (src/quirks.rs)
            Some(Piece::Note(_, _)) if frame.breaking.note_reference_in_word => {
                j += 1;
                let before = j.checked_sub(2).and_then(|k| pieces.get(k));
                if let Some(Piece::Glyph(g)) = before
                    && ends_word_after(g, pieces.get(j), frame.kinsoku, frame.breaking.dash_break)
                {
                    return (j, had_joined_space);
                }
            }
            // A joined space run (beside U+00A0, or beside a non-breaking hyphen where the frame
            // says so) or a space run bounded by East Asian kinsoku (`no_end` before the spaces
            // or `no_start` after them) keeps the word after it on the line of this one.
            Some(_)
                if joins(pieces, (i, j), frame.joined_spaces)
                    || kinsoku_joins_spaces(pieces, (i, j), frame.kinsoku) =>
            {
                had_joined_space = true;
                j = spaces_end(pieces, j);
            }
            _ => break,
        }
    }
    (
        trailing_spaces_end(pieces, i, j, frame.breaking.trail_spaces),
        had_joined_space,
    )
}

/// Whether `placed` holds text: a glyph other than a space, or an inline object.
fn holds_text(placed: &[Placed]) -> bool {
    placed.iter().any(|placed| match placed.piece {
        piece @ Piece::Glyph(_) => !is_trailing_space(&piece),
        Piece::Object { .. } | Piece::CheckBox { .. } | Piece::Rule { .. } => true,
        _ => false,
    })
}

/// The end of trailing spaces starting at `j` after a word starting at `i`. Under
/// [`TrailSpaces::Wrap`], attaches at most one trailing space so subsequent spaces are tested
/// individually against the line width.
fn trailing_spaces_end(pieces: &[Piece], i: usize, j: usize, mode: TrailSpaces) -> usize {
    match mode {
        TrailSpaces::Hang => spaces_end(pieces, j).max(i + 1),
        TrailSpaces::Wrap => {
            if pieces.get(j).is_some_and(is_trailing_space) {
                j + 1
            } else {
                j.max(i + 1)
            }
        }
    }
}

/// Whether `pieces` belongs to an empty list paragraph (contains a [`Piece::LabelTab`] with no
/// visible body content after it). Word omits empty list paragraphs from cell autofit sizing.
pub(crate) fn is_empty_list_pieces(pieces: &[Piece]) -> bool {
    let Some(pos) = pieces.iter().position(|p| matches!(p, Piece::LabelTab(_))) else {
        return false;
    };
    widths(pieces.get(pos + 1..).unwrap_or_default()).1 == Length::ZERO
}

/// The widest word of `pieces` with its line's start indent (`first_start` for the first word,
/// `start` for later words) and non-negative `right` indent. Explicit `<w:tab/>` pieces
/// (`Piece::Tab`) attach their unbroken-line tab advance to the following word. Returns `None`
/// for paragraphs with no non-space words.
#[must_use]
pub(crate) fn widest_word_with_indents(
    pieces: &[Piece],
    frame: &Frame,
    right: Length,
    pre_m15_list_tab: Length,
) -> Option<Length> {
    if is_empty_list_pieces(pieces) {
        return None;
    }
    let mut widest: Option<Length> = None;
    let mut start = 0;
    let mut first = true;
    let mut line_x = frame.first_start;
    let mut pending_tab = Length::ZERO;
    // A table cell's implicit decimal stop places the first word of every line, and so each
    // word that may start a line, at the stop, until an explicit tab supersedes it on the line.
    let implicit = frame.tabs.implicit_decimal_stop();
    let mut explicit_tab = false;
    let mut line_start = true;
    while start < pieces.len() {
        match pieces.get(start) {
            Some(Piece::Tab(_)) => {
                let (advance, x) = least_width_tab(frame, implicit.filter(|_| line_start), line_x);
                pending_tab += advance;
                line_x = x;
                explicit_tab = true;
                line_start = false;
                start += 1;
                continue;
            }
            Some(Piece::LabelTab(_)) => {
                let stop = frame.tabs.next_stop_from(line_x, true).0;
                line_x = stop.position.max(line_x);
                if pre_m15_list_tab > Length::ZERO {
                    pending_tab += pre_m15_list_tab;
                }
                start += 1;
                continue;
            }
            Some(Piece::LineBreak(_) | Piece::PageBreak | Piece::ColumnBreak) => {
                line_x = frame.start;
                pending_tab = Length::ZERO;
                explicit_tab = false;
                line_start = true;
                start += 1;
                continue;
            }
            _ => {}
        }
        let end = word_end_with(pieces, start, frame, true);
        let word_pieces = pieces.get(start..end).unwrap_or_default();
        let (full_w, word) = widths(word_pieces);
        line_x += full_w;
        line_start = false;
        if word > Length::ZERO {
            let lead = if first {
                frame.first_start
            } else {
                frame.start
            };
            let aligned = implicit
                .filter(|_| !explicit_tab)
                .map_or(Length::ZERO, |stop| {
                    let before = before_decimal(word_pieces, frame.tabs.is_right_to_left()).0;
                    (stop.position - before).max(lead) + word
                });
            let w = (word + pending_tab + lead).max(aligned) + right;
            widest = Some(widest.map_or(w, |cur| cur.max(w)));
            first = false;
            pending_tab = Length::ZERO;
        }
        start = end;
    }
    widest
}

/// How far a tab at `line_x` moves the text after it in [`widest_word_with_indents`], and where
/// that text starts. A tab that starts a line of a cell with an implicit decimal stop
/// (`implicit`) follows the implicit tab, which goes to that stop because no text before the
/// tab has a decimal part; the tab then goes on from there to its next stop
/// ([`Tabs::next_stop_for_tab`]). Only a left stop moves the text after it.
fn least_width_tab(frame: &Frame, implicit: Option<TabStop>, line_x: Length) -> (Length, Length) {
    let (x, stop) = match implicit.filter(|stop| stop.position > line_x) {
        Some(lead) => (
            lead.position,
            frame.tabs.next_stop_for_tab(lead.position, false, true).0,
        ),
        None => (line_x, frame.tabs.next(line_x)),
    };
    let moved = if stop.kind == TabKind::Left {
        (stop.position - x).max(Length::ZERO)
    } else {
        Length::ZERO
    };
    (x - line_x + moved, stop.position.max(x))
}

/// The end of the spaces that start at `j`.
fn spaces_end(pieces: &[Piece], mut j: usize) -> usize {
    while matches!(pieces.get(j), Some(p) if is_trailing_space(p)) {
        j += 1;
    }
    j
}

/// Which characters make a run of white space beside them a joined space run, which keeps the
/// words on both of its sides on one line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum JoinedSpaces {
    /// None: a line may break after any run of plain spaces.
    #[default]
    None,
    /// A no-break space right before or right after the run.
    NoBreakSpace,
    /// A no-break space or a non-breaking hyphen ([`NON_BREAKING_HYPHEN`]) right before or
    /// right after the run.
    NoBreakSpaceAndHyphen,
}

impl JoinedSpaces {
    /// Whether `ch`, beside a run of white space, makes the run a joined space run.
    fn joins_beside(self, ch: char) -> bool {
        match self {
            Self::None => false,
            Self::NoBreakSpace => ch == NO_BREAK_SPACE,
            Self::NoBreakSpaceAndHyphen => matches!(ch, NO_BREAK_SPACE | NON_BREAKING_HYPHEN),
        }
    }
}

/// Whether the spaces at `j`, of the word that starts at `i`, belong to a joined space run of
/// `joined`: the glyph of the word before them or the first glyph after them joins them.
fn joins(pieces: &[Piece], (i, j): (usize, usize), joined: JoinedSpaces) -> bool {
    let no_break =
        |piece: Option<&Piece>| matches!(piece, Some(Piece::Glyph(g)) if joined.joins_beside(g.ch));
    let before = j > i && no_break(j.checked_sub(1).and_then(|k| pieces.get(k)));
    pieces.get(j).is_some_and(is_space) && (before || no_break(pieces.get(spaces_end(pieces, j))))
}

/// Whether the trailing-space run starting at `j` (after pieces `i..j` of the current word)
/// cannot break because East Asian kinsoku forbids ending a line on the glyph before the spaces
/// (`no_end`) or starting a line on the glyph after them (`no_start`).
fn kinsoku_joins_spaces(
    pieces: &[Piece],
    (i, j): (usize, usize),
    kinsoku: Option<Kinsoku>,
) -> bool {
    let Some(kinsoku) = kinsoku else {
        return false;
    };
    if j <= i || !pieces.get(j).is_some_and(is_trailing_space) {
        return false;
    }
    let Some(before) = pieces
        .get(i..j)
        .unwrap_or_default()
        .iter()
        .rev()
        .find_map(|p| match p {
            Piece::Glyph(g) => Some(g),
            _ => None,
        })
    else {
        return false;
    };
    let after_idx = spaces_end(pieces, j);
    let Some(Piece::Glyph(after)) = pieces.get(after_idx) else {
        return false;
    };
    kinsoku.forbids_break_across_spaces(
        before.east_asian_language,
        before.ch,
        after.east_asian_language,
        after.ch,
    )
}

/// Whether a word ends after a glyph: after a breaking dash (unless East Asian `kinsoku`
/// `no_start` forbids breaking before the next glyph in mode 15+), or where East Asian text
/// may break before the next piece.
fn ends_word_after(
    before: &Glyph,
    next: Option<&Piece>,
    kinsoku: Option<Kinsoku>,
    dash_break: DashBreak,
) -> bool {
    if let Some(Piece::Glyph(next_glyph)) = next
        && before.fit_text.is_some()
        && before.fit_text == next_glyph.fit_text
    {
        return false;
    }
    if before.ch == SOFT_HYPHEN {
        return true;
    }
    let breaks_dash = match dash_break {
        DashBreak::All => matches!(before.ch, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}'),
        DashBreak::HyphenAndEnDash => matches!(before.ch, '\u{2010}' | '\u{2013}'),
    };
    if breaks_dash {
        if let Some(Piece::Glyph(next)) = next
            && next.ch == ' '
            && next.space == SpaceKind::Fixed
        {
            return false;
        }
        if let (Some(kinsoku), Some(Piece::Glyph(next))) = (kinsoku, next)
            && kinsoku.blocks_hyphen_before(
                before.east_asian_language,
                next.east_asian_language,
                next.ch,
            )
        {
            return false;
        }
        return true;
    }
    let Some(Piece::Glyph(next)) = next else {
        return false;
    };
    if is_trailing_space_char(next.ch) && next.space.is_breakable() {
        return false;
    }
    if next.shaped_break == crate::text::ShapedBreak::Before {
        return true;
    }
    let kinsoku = kinsoku.map(|k| k.for_pair(before.east_asian_language, next.east_asian_language));
    breaks_between_cells(
        before.ch,
        before.is_east_asian_cell(),
        next.ch,
        next.is_east_asian_cell(),
        kinsoku,
    )
}

/// Exclusive end index of the atomic shaped cluster starting at `start` inside `word`.
fn cluster_end(word: &[Piece], start: usize) -> usize {
    let mut end = start + 1;
    while matches!(
        word.get(end),
        Some(Piece::Glyph(g)) if g.shaped_break == crate::text::ShapedBreak::Continuation
    ) {
        end += 1;
    }
    end
}

/// Whether a character is a place where a word may break with a hyphen that shows only at the
/// end of a line: a soft hyphen or an automatic hyphenation point.
const fn is_hyphen_point(ch: char) -> bool {
    matches!(ch, SOFT_HYPHEN | AUTOMATIC_HYPHEN)
}

/// Whether `piece` is a non-`FullWidthCell` glyph routed to `FontSide::EastAsian` (such as
/// `≥`, `≧`, `∶`, or `—` with `w:hint="eastAsia"`).
fn is_ea_slot_symbol(piece: &Piece) -> bool {
    matches!(
        piece,
        Piece::Glyph(g)
            if g.is_east_asian_cell() && !CharacterClass::FullWidthCell.contains(g.ch)
    )
}

/// Whether `piece` is a non-space, non-soft-hyphen, non-`FullWidthCell` glyph that forms part of
/// a Latin/numeric/EA-symbol compound under [`ShrinkCap::Line`].
fn is_non_fullwidth_token_glyph(piece: &Piece) -> bool {
    matches!(
        piece,
        Piece::Glyph(g)
            if !is_trailing_space_char(g.ch)
                && g.ch != SOFT_HYPHEN
                && !CharacterClass::FullWidthCell.contains(g.ch)
    )
}

/// Whether the boundary between `left` and `right` splits immediately after an East Asian-slot
/// symbol before another non-`FullWidthCell` glyph (such as `≧ | 2` or `∶ | 30`).
fn ea_symbol_token_boundary(left: Option<&Piece>, right: Option<&Piece>) -> bool {
    let (Some(left), Some(right)) = (left, right) else {
        return false;
    };
    is_ea_slot_symbol(left) && is_non_fullwidth_token_glyph(right)
}

/// The full width and the width without trailing spaces, each with what the fit test counts
/// beside the advances ([`counted`]). The space of an operator where an equation may break
/// trails as a space does. A word that ends with a soft hyphen or an automatic
/// hyphenation point needs the hyphen's width as well, for the line may end there.
fn widths(word: &[Piece]) -> (Length, Length) {
    widths_opt_end(word, None)
}

fn widths_with_end(word: &[Piece], restore_closed: bool) -> (Length, Length) {
    widths_opt_end(word, Some(restore_closed))
}

fn widths_opt_end(word: &[Piece], restore_closed: Option<bool>) -> (Length, Length) {
    let total: Length = word.iter().map(|p| advance(p) + counted(p)).sum();
    let trailing: Length = word
        .iter()
        .rev()
        .take_while(|p| is_trailing_space(p) || is_operator_space(p))
        .map(|p| advance(p) + counted(p))
        .sum();
    let last_auto_space = match word.last() {
        Some(Piece::Glyph(g)) => g.trailing_auto_space,
        _ => Length::ZERO,
    };
    let last_punct_kern = match (restore_closed, word.last()) {
        (Some(restore), Some(Piece::Glyph(g))) => g.punctuation_half.taken_at_line_end(restore),
        _ => Length::ZERO,
    };
    let hyphen = match word.last() {
        Some(Piece::Glyph(g)) if is_hyphen_point(g.ch) => g.advance,
        _ => Length::ZERO,
    };
    (
        total,
        total - trailing - last_auto_space + last_punct_kern + hyphen,
    )
}

/// Drops any East Asian / Latin or digit auto-space (`w:autoSpaceDE` / `w:autoSpaceDN`) from the
/// last placed glyph of a finished line, since the following character moved to the next line.
fn strip_trailing_auto_space(line: &mut Line) {
    if let Some(last) = line.placed.last_mut()
        && let Piece::Glyph(g) = &mut last.piece
        && g.trailing_auto_space > Length::ZERO
    {
        let gap = g.trailing_auto_space;
        g.advance -= gap;
        last.advance -= gap;
        if g.auto_space > Length::ZERO {
            g.auto_space = (g.auto_space - gap).max(Length::ZERO);
        }
        g.trailing_auto_space = Length::ZERO;
    }
}

/// Restores East Asian punctuation kerning removed from the last placed glyph of a finished line,
/// since the following punctuation mark moved to the next line.
fn restore_trailing_punct_kerning(line: &mut Line, restore_closed: bool) {
    if let Some(last) = line.placed.last_mut()
        && let Piece::Glyph(g) = &mut last.piece
    {
        let taken = g.punctuation_half.taken_at_line_end(restore_closed);
        if taken > Length::ZERO {
            g.advance += taken;
            last.advance += taken;
            let mut rem = taken;
            if g.auto_space < Length::ZERO {
                let add = rem.min(-g.auto_space);
                g.auto_space += add;
                rem -= add;
            } else if g.kerning < Length::ZERO {
                let add = rem.min(-g.kerning);
                g.kerning += add;
                rem -= add;
            }
            if rem > Length::ZERO && g.grid_pitch > Length::ZERO {
                g.grid_pitch += rem;
            }
            g.punctuation_half = g.punctuation_half.unshorten_at_line_end(restore_closed);
        }
    }
}

/// Extra horizontal width that inline character borders add when placing `word`'s visible pieces
/// after a line whose open border is `active`, including the closing right pad if `word`'s last
/// visible piece leaves a border open.
fn border_extra(active: Option<(crate::text::RunBorderIndex, Length)>, word: &[Piece]) -> Length {
    if active.is_none()
        && !word
            .iter()
            .any(|p| matches!(p, Piece::Glyph(g) if g.run_border.is_some()))
    {
        return Length::ZERO;
    }
    let visible_len = word
        .iter()
        .rposition(|p| !is_trailing_space(p))
        .map_or(0, |last| last + 1);
    let mut cur = active;
    let mut extra = Length::ZERO;
    for piece in word.get(..visible_len).unwrap_or(&[]) {
        let next = match piece {
            Piece::Glyph(g) => g.run_border,
            Piece::Object { .. } | Piece::CheckBox { .. } | Piece::Rule { .. } => None,
            _ => continue,
        };
        if next != cur {
            if let Some((_, old_pad)) = cur {
                extra += old_pad;
            }
            if let Some((_, new_pad)) = next {
                extra += new_pad;
            }
            cur = next;
        }
    }
    if let Some((_, close_pad)) = cur {
        extra += close_pad;
    }
    extra
}

/// Finalizes inline character border padding at the end of a completed line: strips any orphan
/// border pad preceding only wrap-end trailing spaces, and emits the closing right pad immediately
/// after the last written bordered glyph (shifting any trailing spaces after it).
fn close_line_borders(line: &mut Line) {
    let has_border = line.placed.iter().any(|p| {
        matches!(p.piece, Piece::BorderPad(_))
            || matches!(p.piece, Piece::Glyph(g) if g.run_border.is_some())
    });
    if !has_border {
        return;
    }
    let Some(last_written) = line
        .placed
        .iter()
        .rposition(|p| !is_trailing_space(&p.piece) && !matches!(p.piece, Piece::BorderPad(_)))
    else {
        line.placed
            .retain(|p| !matches!(p.piece, Piece::BorderPad(_)));
        return;
    };
    let after = last_written + 1;
    let trailing_border = match line.placed.get(last_written).map(|p| &p.piece) {
        Some(Piece::Glyph(g)) => g.run_border.filter(|(_, pad)| *pad > Length::ZERO),
        _ => None,
    };
    let mut removed_width = Length::ZERO;
    let mut idx = after;
    while let Some(placed) = line.placed.get_mut(idx) {
        if let Piece::BorderPad(w) = placed.piece {
            removed_width += w;
            line.placed.remove(idx);
        } else {
            placed.x -= removed_width;
            idx += 1;
        }
    }
    if let Some((_, pad)) = trailing_border
        && let Some(last) = line.placed.get(last_written)
    {
        let pad_x = last.x + last.advance;
        line.placed.insert(
            after,
            Placed {
                piece: Piece::BorderPad(pad),
                x: pad_x,
                advance: pad,
                leader: None,
                tab: None,
            },
        );
        for placed in line.placed.get_mut(after + 1..).unwrap_or(&mut []) {
            placed.x += pad;
        }
    }
}

/// Shows a soft hyphen at the end of a line as a hyphen-minus with its width, and an automatic
/// hyphenation point there as [`LINE_END_HYPHEN`], and records which the line shows; and drops
/// those inside the line, which show nothing. An unbroken soft hyphen (`w:softHyphen`) inside the
/// line marks the next glyph in reading order with [`crate::text::LeftOutBefore::FormatCharacter`]
/// so targets under `FormatCharacterObjects::StartsObject` start a new PDF text object there
/// without restarting device steps.
fn settle_soft_hyphens(line: &mut Line, wrapped: bool) {
    if wrapped
        && let Some(last) = line.placed.last_mut()
        && let Piece::Glyph(g) = &mut last.piece
        && is_hyphen_point(g.ch)
    {
        let hyphen = if g.ch == AUTOMATIC_HYPHEN {
            g.ch = LINE_END_HYPHEN;
            EndHyphen::Automatic
        } else {
            g.ch = '-';
            EndHyphen::Soft
        };
        last.advance = g.advance;
        line.hyphen = Some(hyphen);
    }
    let mut after_soft_hyphen = false;
    line.placed.retain_mut(|p| match &mut p.piece {
        Piece::Glyph(g) if is_hyphen_point(g.ch) => {
            if g.ch == SOFT_HYPHEN {
                after_soft_hyphen = true;
            }
            false
        }
        Piece::Glyph(g) => {
            if after_soft_hyphen {
                g.left_out_before = crate::text::LeftOutBefore::FormatCharacter;
                after_soft_hyphen = false;
            }
            true
        }
        _ => {
            if p.advance != Length::ZERO {
                after_soft_hyphen = false;
            }
            true
        }
    });
}

/// Whether the segment after a tab, up to the next tab or break, contains any right-to-left
/// glyph.
fn segment_has_rtl(after: &[Piece]) -> bool {
    for piece in after {
        match piece {
            Piece::Glyph(glyph) if right_to_left(glyph.ch) => return true,
            Piece::Tab(_)
            | Piece::LabelTab(_)
            | Piece::PositionTab(..)
            | Piece::LineBreak(_)
            | Piece::PageBreak
            | Piece::ColumnBreak
            | Piece::Strut(_)
            | Piece::Clear => break,
            _ => {}
        }
    }
    false
}

/// The part of the text `after` a tab that lies before its decimal stop, as its width and what
/// the line fit counts beside its advances ([`following_measure`]): the part before the decimal
/// point, or after it where `right_to_left` holds and the text is left-to-right.
fn before_decimal(after: &[Piece], right_to_left: bool) -> (Length, i64) {
    let before = following_measure(after, Some('.'));
    if right_to_left && !segment_has_rtl(after) {
        let all = following_measure(after, None);
        (all.0 - before.0, all.1 - before.1)
    } else {
        before
    }
}

/// Advances decimal-tab prefix scanning across `ch`, returning `true` when the decimal stop
/// aligns directly before `ch`: at `.`, or at the first character after an ASCII digit that is
/// neither an ASCII digit nor a thousands-grouping comma `,`.
pub(crate) fn decimal_stops_before(ch: char, seen_digit: &mut bool) -> bool {
    if ch == '.' {
        return true;
    }
    if ch.is_ascii_digit() {
        *seen_digit = true;
        return false;
    }
    *seen_digit && ch != ','
}

/// The width of the text and inline objects after a tab, up to the next tab or break and without
/// trailing spaces, with what the fit test counts beside the advances ([`counted`]). With a
/// decimal character, the width stops at the first decimal point or first non-digit, non-comma
/// character following a digit ([`decimal_stops_before`]).
pub(crate) fn following_width(after: &[Piece], decimal: Option<char>) -> Length {
    following_measure(after, decimal).0
}

/// [`following_width`] beside what the line fit counts with the advances of that text
/// ([`fit_rounding`]).
fn following_measure(after: &[Piece], decimal: Option<char>) -> (Length, i64) {
    let mut total = (Length::ZERO, 0);
    let mut visible = total;
    let mut seen_digit = false;
    for piece in after {
        match piece {
            Piece::Glyph(glyph) => {
                if decimal.is_some() && decimal_stops_before(glyph.ch, &mut seen_digit) {
                    return visible;
                }
                total = (
                    total.0 + glyph.advance + glyph.counted,
                    total.1 + fit_rounding(piece),
                );
                if !is_trailing_space(piece) {
                    visible = total;
                }
            }
            Piece::Object { width, .. }
            | Piece::CheckBox { width, .. }
            | Piece::Rule { width, .. } => {
                total.0 += *width;
                visible = total;
            }
            Piece::Shift(delta) | Piece::Advance(delta) | Piece::BorderPad(delta) => {
                total.0 += *delta;
                if *delta != Length::ZERO {
                    visible = total;
                }
            }
            Piece::Bar { .. }
            | Piece::Vinculum { .. }
            | Piece::Diagonal { .. }
            | Piece::Note(_, _)
            | Piece::Endnote(_)
            | Piece::NoteMarkEnd(_)
            | Piece::EndnoteMarkEnd(_)
            | Piece::DropDownEnd(_)
            | Piece::Comment(_)
            | Piece::Anchor(_)
            | Piece::DisplayLine(_) => {}
            Piece::Tab(_)
            | Piece::LabelTab(_)
            | Piece::PositionTab(..)
            | Piece::LineBreak(_)
            | Piece::PageBreak
            | Piece::ColumnBreak
            | Piece::Strut(_)
            | Piece::Clear => break,
        }
    }
    visible
}

/// What the fit test counts beside the advance of `piece`: a glyph's [`Glyph::counted`] and its
/// [`Glyph::fit_difference`], and nothing for a hyphenation point or another piece.
fn counted(piece: &Piece) -> Length {
    aligned_counted(piece) + fit_difference(piece)
}

/// What the line's alignment counts beside the advance of `piece`: a glyph's
/// [`Glyph::counted`], and nothing for a hyphenation point or another piece.
const fn aligned_counted(piece: &Piece) -> Length {
    match piece {
        Piece::Glyph(g) if !is_hyphen_point(g.ch) => g.counted,
        _ => Length::ZERO,
    }
}

/// How much more the fit test counts for `piece` than its advance in the face that draws it: a
/// glyph's [`Glyph::fit_difference`], and nothing for another piece.
const fn fit_difference(piece: &Piece) -> Length {
    match piece {
        Piece::Glyph(g) => g.fit_difference,
        _ => Length::ZERO,
    }
}

/// Whether text that ends `past` beyond its limit fits, as the target's line fit counts both,
/// with `rounding`, what the fit counts beside the advances less what it counts beside the
/// limit, as a numerator over `params::ADVANCE_PARTS_PER_POINT` in half-EMUs ([`Fit::rounding`]):
/// it ends at most at the limit so counted.
fn ends_within(past: Length, rounding: i64) -> bool {
    i128::from(past.units()) * i128::from(crate::params::ADVANCE_PARTS_PER_POINT)
        + i128::from(rounding)
        <= 0
}

/// What a `length` of whole twips gains at its nearest whole part of
/// `params::ADVANCE_PARTS_PER_POINT` of a point, a half up, as a numerator over
/// `params::ADVANCE_PARTS_PER_POINT` in half-EMUs; nothing for another length.
pub(crate) const fn whole_twips_gain(length: Length) -> i64 {
    let length = length.units();
    if length % Length::UNITS_PER_TWIP != 0 {
        return 0;
    }
    let parts = crate::params::ADVANCE_PARTS_PER_POINT;
    let nearest = f_office_units::div_round(
        length / Length::UNITS_PER_TWIP * parts,
        f_office_units::scale::TWIPS_PER_POINT,
    );
    nearest * Length::UNITS_PER_POINT - length * parts
}

/// What the line fit counts beside the advance of `piece` ([`Glyph::fit_rounding`]), as a
/// numerator over `params::ADVANCE_PARTS_PER_POINT` in half-EMUs: a glyph's own, and nothing for
/// a hyphenation point, which takes no room inside its word, or for another piece.
const fn fit_rounding(piece: &Piece) -> i64 {
    match piece {
        Piece::Glyph(g) if !is_hyphen_point(g.ch) => g.fit_rounding,
        _ => 0,
    }
}

/// What the line fit counts beside the full width of `word` ([`widths`]).
fn full_rounding(word: &[Piece]) -> i64 {
    word.iter().map(fit_rounding).sum()
}

/// What the line fit counts beside the visible width of `word` ([`widths`]): that of its pieces
/// without the spaces at its end, and of a hyphenation point that ends it.
fn visible_rounding(word: &[Piece]) -> i64 {
    let trailing = word
        .iter()
        .rev()
        .take_while(|p| is_trailing_space(p) || is_operator_space(p))
        .count();
    let hyphen = match word.last() {
        Some(Piece::Glyph(g)) if is_hyphen_point(g.ch) => g.fit_rounding,
        _ => 0,
    };
    full_rounding(word.get(..word.len() - trailing).unwrap_or(&[])) + hyphen
}

pub(crate) const fn advance(piece: &Piece) -> Length {
    match piece {
        Piece::Glyph(g) if is_hyphen_point(g.ch) => Length::ZERO,
        Piece::Glyph(g) => g.advance,
        Piece::Shift(length) | Piece::Advance(length) | Piece::BorderPad(length) => *length,
        Piece::Object { width, .. } | Piece::Rule { width, .. } | Piece::CheckBox { width, .. } => {
            *width
        }
        Piece::Bar { .. }
        | Piece::Vinculum { .. }
        | Piece::Diagonal { .. }
        | Piece::Tab(_)
        | Piece::LabelTab(_)
        | Piece::PositionTab(..)
        | Piece::LineBreak(_)
        | Piece::PageBreak
        | Piece::ColumnBreak
        | Piece::Note(_, _)
        | Piece::Endnote(_)
        | Piece::NoteMarkEnd(_)
        | Piece::EndnoteMarkEnd(_)
        | Piece::DropDownEnd(_)
        | Piece::Comment(_)
        | Piece::Anchor(_)
        | Piece::DisplayLine(_)
        | Piece::Strut(_)
        | Piece::Clear => Length::ZERO,
    }
}

/// If `word`'s last non-space piece is a full-width closing mark matched by `trim`, returns its
/// index in `word` and its blank right half (`advance / 2`).
fn trailing_closing_half(word: &[Piece], trim: TrailingTrim) -> Option<(usize, Length)> {
    if trim == TrailingTrim::None {
        return None;
    }
    let last = word.iter().rposition(|piece| !is_trailing_space(piece))?;
    match word.get(last) {
        Some(Piece::Glyph(mark))
            if mark.punctuation_half.unshorten_at_line_end(false).is_open()
                && trim.trims(mark.ch) =>
        {
            Some((
                last,
                mark.punctuation_half
                    .full_em(mark.advance)
                    .div_toward_zero(2),
            ))
        }
        _ => None,
    }
}

/// Whether the East Asian language of `glyph`'s run names a script whose marks that may stand
/// past the end of a line ([`Kinsoku::hangs`]) hold the glyph's character.
fn hangs_in_its_script(glyph: &Glyph) -> bool {
    matches!(
        glyph.east_asian_language,
        Some(EastAsianLanguage::Script(script)) if Kinsoku::of(script).hangs(glyph.ch)
    )
}

/// Whether a character is a full-width stop: an ideographic or full-width comma, a full stop,
/// a colon, a semicolon or an exclamation mark. Unlike a bracket, whose blank half lies on its
/// outer side in every script, a stop stands in the middle of its em in some scripts and not in
/// others.
#[must_use]
pub const fn stop_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{3001}' | '\u{3002}' | '\u{FF0C}' | '\u{FF0E}' | '\u{FF1A}' | '\u{FF1B}' | '\u{FF01}'
    )
}

/// Whether a character is a full-width punctuation mark whose right half is blank, such as a
/// closing bracket or an ideographic comma.
#[must_use]
pub fn closing_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{2019}'
            | '\u{201D}'
            | '\u{3001}'
            | '\u{3002}'
            | '\u{FF0C}'
            | '\u{FF0E}'
            | '\u{FF1A}'
            | '\u{FF1B}'
            | '\u{FF01}'
            | '\u{300D}'
            | '\u{300F}'
            | '\u{FF09}'
            | '\u{3011}'
            | '\u{3015}'
            | '\u{3017}'
            | '\u{301E}'
            | '\u{3009}'
            | '\u{300B}'
            | '\u{FF5D}'
            | '\u{FF3D}'
    )
}

/// Whether a character is a full-width punctuation mark that Traditional Chinese places in the
/// middle of its em, with a blank quarter on each side: the comma, the enumeration comma, the
/// full stop, the semicolon and the colon. Other scripts place them at the left of the em.
#[must_use]
pub const fn centered_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{FF0C}' | '\u{3001}' | '\u{3002}' | '\u{FF1B}' | '\u{FF1A}'
    )
}

/// Whether a character is a full-width punctuation mark that Japanese places in the middle of its
/// em, with a blank quarter on each side: the colon, the semicolon and the middle dot.
#[must_use]
pub const fn japanese_centered_mark(ch: char) -> bool {
    matches!(ch, '\u{FF1A}' | '\u{FF1B}' | '\u{30FB}')
}

/// Whether a character is the Katakana middle dot (`・`), which carries a compressible blank half
/// (two blank quarters) in Japanese.
#[must_use]
pub const fn middle_dot(ch: char) -> bool {
    ch == '\u{30FB}'
}

/// Whether a character is a full-width punctuation mark whose left half is blank, such as an
/// opening bracket.
#[must_use]
pub fn opening_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{2018}'
            | '\u{201C}'
            | '\u{300C}'
            | '\u{300E}'
            | '\u{FF08}'
            | '\u{3010}'
            | '\u{3014}'
            | '\u{3016}'
            | '\u{301D}'
            | '\u{3008}'
            | '\u{300A}'
            | '\u{FF5B}'
            | '\u{FF3B}'
    )
}

/// Which mark of a kerned East Asian punctuation pair gave up its blank half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KernedMark {
    /// The first mark had a blank right half and gave it up (`」，`, `），`, `」「`, `）（`, `，「`).
    Left,
    /// The second mark was an opening bracket and gave up its blank left half (`「「`, `，「` in
    /// Traditional Chinese).
    Right,
}

/// Which mark of the pair `(left, right)` gives up its blank half when a kerned run closes up
/// the pair of East Asian punctuation marks by half an em under the run's East Asian `script`
/// (`w:lang w:eastAsia`), or `None` when the pair does not kern: `left` has a blank right half or
/// `right` is an opening bracket, and both are marks for that script.
///
/// - Opening and closing brackets always qualify, even when `script` is `None`.
/// - Curly quotation marks (`‘`, `’`, `“`, `”`) qualify as opening/closing in Simplified Chinese
///   and Japanese (callers also exclude marks whose `punctuation_half` is `Absent`, such as
///   narrow proportional or non-East-Asian-side quotes).
/// - White lenticular brackets (`〖`, `〗`) qualify in Simplified Chinese only, and double prime
///   quotation marks (`〝`, `〞`) in Traditional Chinese only.
/// - Stops (`，`, `。`, `、`, `．`) have a blank right half in Simplified Chinese and Japanese,
///   stand in the middle in Traditional Chinese, and do not close up without an East Asian
///   script.
/// - Colon and semicolon (`：`, `；`) have a blank right half in Simplified Chinese and stand in
///   the middle in Japanese and Traditional Chinese.
/// - Exclamation (`！`) has a blank right half in Simplified Chinese only.
/// - Middle dot (`・`) stands in the middle in Japanese only.
/// - Question mark (`？`) never closes up.
#[must_use]
pub(crate) fn kerned_pair(
    left: char,
    right: char,
    script: Option<crate::props::EastAsianScript>,
) -> Option<KernedMark> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Opening,
        Closing,
        Middle,
    }
    let kind = |ch: char| -> Option<Kind> {
        use crate::props::EastAsianScript::{Japanese, Simplified, Traditional};
        if matches!(
            ch,
            '\u{300C}'
                | '\u{300E}'
                | '\u{FF08}'
                | '\u{3010}'
                | '\u{3014}'
                | '\u{3008}'
                | '\u{300A}'
                | '\u{FF5B}'
                | '\u{FF3B}'
        ) {
            return Some(Kind::Opening);
        }
        if matches!(
            ch,
            '\u{300D}'
                | '\u{300F}'
                | '\u{FF09}'
                | '\u{3011}'
                | '\u{3015}'
                | '\u{3009}'
                | '\u{300B}'
                | '\u{FF5D}'
                | '\u{FF3D}'
        ) {
            return Some(Kind::Closing);
        }
        match (ch, script) {
            ('\u{2018}' | '\u{201C}', Some(Simplified | Japanese))
            | ('\u{3016}', Some(Simplified))
            | ('\u{301D}', Some(Traditional)) => Some(Kind::Opening),
            (
                '\u{2019}' | '\u{201D}' | '\u{3001}' | '\u{3002}' | '\u{FF0C}' | '\u{FF0E}',
                Some(Simplified | Japanese),
            )
            | ('\u{3017}' | '\u{FF01}' | '\u{FF1A}' | '\u{FF1B}', Some(Simplified))
            | ('\u{301E}', Some(Traditional)) => Some(Kind::Closing),
            ('\u{3001}' | '\u{3002}' | '\u{FF0C}' | '\u{FF0E}', Some(Traditional))
            | ('\u{FF1A}' | '\u{FF1B}', Some(Japanese | Traditional))
            | ('\u{30FB}', Some(Japanese))
            | ('\u{00B7}', Some(Simplified)) => Some(Kind::Middle),
            _ => None,
        }
    };
    match (kind(left), kind(right)) {
        (Some(Kind::Closing), Some(_)) => Some(KernedMark::Left),
        (Some(_), Some(Kind::Opening)) => Some(KernedMark::Right),
        _ => None,
    }
}

/// Whether a character is a breakable space that Word strips at the end of a line or
/// tab-aligned segment and allows to hang past the right margin: plain space (`U+0020`), en
/// space (`U+2002`), em space (`U+2003`), four-per-em space (`U+2005`), and ideographic space
/// (`U+3000`). The same spaces size a line only when it holds nothing else.
pub(crate) const fn is_trailing_space_char(ch: char) -> bool {
    matches!(ch, ' ' | '\u{2002}' | '\u{2003}' | '\u{2005}' | '\u{3000}')
}

/// Whether a piece is a space glyph that trails off a line or tab-aligned segment without
/// adding to its aligned width or forcing a line wrap ([`is_trailing_space_char`]), and not an
/// equation or assembly space.
#[must_use]
pub fn is_trailing_space(piece: &Piece) -> bool {
    matches!(
        piece,
        Piece::Glyph(g) if is_trailing_space_char(g.ch) && g.space.is_breakable()
    )
}

/// Whether a piece is a plain space glyph that a line may break at: not an equation, assembly,
/// or fixed space ([`SpaceKind::is_breakable`]).
#[must_use]
pub fn is_space(piece: &Piece) -> bool {
    matches!(piece, Piece::Glyph(g) if g.ch == ' ' && g.space.is_breakable())
}

/// Whether a piece is a plain space glyph that a justified line may shrink during line breaking
/// ([`SpaceKind::Free`] or [`SpaceKind::BalancedShrink`], not [`SpaceKind::Balanced`] or
/// [`SpaceKind::BalancedStretch`]).
fn stretches_plain(piece: &Piece) -> bool {
    matches!(
        piece,
        Piece::Glyph(g)
            if g.ch == ' ' && matches!(g.space, SpaceKind::Free | SpaceKind::BalancedShrink)
    )
}

/// Whether a piece is a space that a justified line stretches when expanding: a free plain space
/// ([`SpaceKind::Free`]), a mode-15+ native half-em East Asian space
/// ([`SpaceKind::BalancedStretch`]), or a no-break space that takes a plain space's share
/// ([`SpaceKind::NoBreak`]).
#[must_use]
pub fn stretches(piece: &Piece) -> bool {
    matches!(
        piece,
        Piece::Glyph(g)
            if (g.ch == ' ' && matches!(g.space, SpaceKind::Free | SpaceKind::BalancedStretch))
                || g.space == SpaceKind::NoBreak
    )
}

/// Whether a piece is a space that an overfull justified line may shrink
/// ([`SpaceKind::Free`] or [`SpaceKind::NoBreak`], not [`SpaceKind::BalancedStretch`]).
#[must_use]
pub fn shrinks_space(piece: &Piece) -> bool {
    stretches_plain(piece) || matches!(piece, Piece::Glyph(g) if g.space == SpaceKind::NoBreak)
}

/// Whether a piece is the space of an operator where an equation may break
/// ([`SpaceKind::Operator`]).
pub(crate) fn is_operator_space(piece: &Piece) -> bool {
    matches!(piece, Piece::Glyph(g) if g.space == SpaceKind::Operator)
}

/// The glyph of a piece that is text of a run; none for a list label, which is not a run of
/// the text and keeps its UAX 9 classes, and for a piece that is no glyph.
pub(crate) const fn run_glyph(piece: &Piece) -> Option<&Glyph> {
    match piece {
        Piece::Glyph(glyph) if !glyph.label => Some(glyph),
        _ => None,
    }
}

/// Whether a piece is text of a run with `w:rtl`; none for a piece that is no text of a run.
pub(crate) fn run_rtl(piece: &Piece) -> Option<bool> {
    run_glyph(piece).map(|glyph| glyph.direction.class().is_some())
}

/// Whether a character is written from right to left, such as Hebrew or Arabic.
pub(crate) fn right_to_left(ch: char) -> bool {
    matches!(
        unicode_bidi::bidi_class(ch),
        unicode_bidi::BidiClass::R | unicode_bidi::BidiClass::AL
    )
}

/// Whether a character is a left-to-right letter, such as a Latin one.
fn left_to_right(ch: char) -> bool {
    unicode_bidi::bidi_class(ch) == unicode_bidi::BidiClass::L
}

#[cfg(test)]
mod tests {
    use super::{
        EndHyphen, EndSpaceFit, FitWidth, Frame, Hyphenation, JoinedSpaces, JointCounts, JointGaps,
        LeadingBreaks, Line, LineBreaking, LineEnd, NoteNumber, PastEndTabs, PastEndText, Piece,
        Shrink, break_lines, following_width, is_space,
    };
    use crate::props::{TabKind, TabStop};
    use crate::quirks::{AlignedTabOverrun, LeftStopPastEnd, NoteReferenceBreak};
    use crate::tabs::Tabs;
    use crate::text::{AUTOMATIC_HYPHEN, NON_BREAKING_HYPHEN};
    use crate::text::{FaceIndex, Glyph, SpaceKind};
    use f_office_units::Length;

    #[test]
    fn keeps_a_footnote_s_place_from_zero() {
        assert_eq!(NoteNumber::of_index(4).index(), 4);
    }

    fn glyphs(text: &str) -> Vec<Piece> {
        text.chars()
            .map(|ch| Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch)))
            .collect()
    }

    /// The pieces of `text`, of 10 units each, whose glyphs from the `first` on belong to a
    /// run with `w:rtl`.
    fn marked_from(text: &str, first: usize) -> Vec<Piece> {
        let mut pieces = glyphs(text);
        for piece in pieces.iter_mut().skip(first) {
            if let Piece::Glyph(glyph) = piece {
                glyph.direction = crate::text::RunDirection::of(true, None);
            }
        }
        pieces
    }

    #[test]
    fn fits_a_word_with_its_rtl_end_spaces_beside_left_to_right_text() {
        // "ab" in a run without `w:rtl`, then Hebrew words in a run with `w:rtl`. The third
        // word ends at 80 units and its space at 90: it fits a line of 85 only without it.
        let mixed = marked_from("ab \u{5d0}\u{5d1} \u{5d2}\u{5d3} \u{5d4}\u{5d5}", 3);
        let fitted = |width| Frame {
            end_space_fit: EndSpaceFit::WithRightToLeftSpaces,
            ..frame(width)
        };
        assert_eq!(
            texts(&break_lines(&mixed, &frame(85))),
            ["ab \u{5d0}\u{5d1} \u{5d2}\u{5d3} ", "\u{5d4}\u{5d5}"]
        );
        assert_eq!(
            texts(&break_lines(&mixed, &fitted(85))),
            ["ab \u{5d0}\u{5d1} ", "\u{5d2}\u{5d3} \u{5d4}\u{5d5}"]
        );
        // The spaces between right-to-left letters count in the same way in runs without
        // `w:rtl`; a space before a Latin word does not.
        let plain = glyphs("ab \u{5d0}\u{5d1} \u{5d2}\u{5d3} \u{5d4}\u{5d5}");
        assert_eq!(
            texts(&break_lines(&plain, &fitted(85))),
            ["ab \u{5d0}\u{5d1} ", "\u{5d2}\u{5d3} \u{5d4}\u{5d5}"]
        );
        let latin_after = glyphs("ab \u{5d0}\u{5d1} \u{5d2}\u{5d3} cd");
        assert_eq!(
            texts(&break_lines(&latin_after, &fitted(85))),
            ["ab \u{5d0}\u{5d1} \u{5d2}\u{5d3} ", "cd"]
        );
        // A line of right-to-left text only fits its words without their spaces.
        let pure = marked_from("\u{5d0}\u{5d1} \u{5d2}\u{5d3} \u{5d4}\u{5d5}", 0);
        assert_eq!(
            texts(&break_lines(&pure, &fitted(55))),
            texts(&break_lines(&pure, &frame(55)))
        );
        // So does one without `w:rtl`, which holds no left-to-right letter: the second word ends
        // at 50 and the space after it at 60.
        let plain_only = glyphs("\u{5d0}\u{5d1} \u{5d2}\u{5d3} \u{5d4}\u{5d5}");
        assert_eq!(
            texts(&break_lines(&plain_only, &fitted(55))),
            ["\u{5d0}\u{5d1} \u{5d2}\u{5d3} ", "\u{5d4}\u{5d5}"]
        );
    }

    #[test]
    fn counts_kept_rtl_spaces_as_spaces_of_a_justified_line() {
        // Four Latin words, then Hebrew words in a run with `w:rtl`, each piece 10 units; each
        // space may shrink by 2. The third Hebrew word ends at 180 with its space.
        let mixed = marked_from(
            "ab cd ef gh \u{5d0}\u{5d1} \u{5d2}\u{5d3} \u{5d4}\u{5d5}",
            12,
        );
        let justified = |width| Frame {
            shrink: Shrink {
                permille: 250,
                stretch_permille: 500,
                natural: (0, 0),
                joints: JointGaps::default(),
            },
            end_space_fit: EndSpaceFit::WithRightToLeftSpaces,
            ..frame(width)
        };
        let fitted = [
            "ab cd ef gh \u{5d0}\u{5d1} \u{5d2}\u{5d3} ",
            "\u{5d4}\u{5d5}",
        ];
        let wrapped = [
            "ab cd ef gh \u{5d0}\u{5d1} ",
            "\u{5d2}\u{5d3} \u{5d4}\u{5d5}",
        ];
        // Its end space shrinks too: 6 spaces may shrink by 11 units, as half the stretch per
        // gap allows; without it, the 5 spaces before the word only by 10.
        assert_eq!(texts(&break_lines(&mixed, &justified(169))), fitted);
        // The space before the word is a gap of the line without it, and leaves it no room: by
        // the stretch, the spaces may not shrink by 12, as they could if it hung.
        assert_eq!(texts(&break_lines(&mixed, &justified(168))), wrapped);
        // The same holds for the spaces between right-to-left letters in runs without `w:rtl`.
        let plain = glyphs("ab cd ef gh \u{5d0}\u{5d1} \u{5d2}\u{5d3} \u{5d4}\u{5d5}");
        assert_eq!(texts(&break_lines(&plain, &justified(169))), fitted);
        assert_eq!(texts(&break_lines(&plain, &justified(168))), wrapped);
        // On a line of right-to-left text only without `w:rtl`, which holds no left-to-right
        // letter, the spaces between its letters count in neither part.
        let only = glyphs(
            "\u{5e9}\u{5ea} \u{5e7}\u{5e8} \u{5e6}\u{5e4} \u{5e2}\u{5e1} \u{5d0}\u{5d1} \u{5d2}\u{5d3} \u{5d4}\u{5d5}",
        );
        for width in 160..180 {
            let hanging = Frame {
                end_space_fit: EndSpaceFit::WithoutSpaces,
                ..justified(width)
            };
            assert_eq!(
                texts(&break_lines(&only, &justified(width))),
                texts(&break_lines(&only, &hanging)),
                "{width}"
            );
        }
    }

    /// The pieces of "a b" whose glyphs `a` and `b` have the advances `a` and `b` in half-EMUs,
    /// the space 10, and of which `b` counts `rounding` in the line fit, over 4,096 half-EMUs.
    fn measured_words(a: i64, b: i64, rounding: i64) -> Vec<Piece> {
        let mut pieces = glyphs("a b");
        for (piece, (advance, counted)) in pieces.iter_mut().zip([(a, 0), (10, 0), (b, rounding)]) {
            if let Piece::Glyph(glyph) = piece {
                glyph.advance = Length::from_units(advance);
                glyph.fit_rounding = counted;
            }
        }
        pieces
    }

    #[test]
    fn fits_a_word_by_the_parts_that_its_glyphs_and_the_width_count() {
        // A line of 7 twips is 8,890 half-EMUs; its nearest whole 1/4096 pt, 1,434 parts, lies
        // 10,160/4,096 of a half-EMU, about 2.48, past it.
        let exact = frame(8_890);
        let nearest = Frame {
            breaking: LineBreaking {
                fit_width: FitWidth::NearestPart,
                ..LineBreaking::default()
            },
            ..frame(8_890)
        };
        // "b" ends 1 half-EMU past the line: it wraps at the exact width, and fits at the width's
        // nearest part, but not 3 half-EMUs past it.
        assert_eq!(
            texts(&break_lines(&measured_words(8_000, 881, 0), &exact)),
            ["a ", "b"]
        );
        assert_eq!(
            texts(&break_lines(&measured_words(8_000, 881, 0), &nearest)),
            ["a b"]
        );
        assert_eq!(
            texts(&break_lines(&measured_words(8_000, 883, 0), &nearest)),
            ["a ", "b"]
        );
        // What its glyph counts beside its advance moves where it ends, to a part of a half-EMU.
        assert_eq!(
            texts(&break_lines(&measured_words(8_000, 881, -4_096), &exact)),
            ["a b"]
        );
        assert_eq!(
            texts(&break_lines(&measured_words(8_000, 880, 1), &exact)),
            ["a ", "b"]
        );
        assert_eq!(
            texts(&break_lines(
                &measured_words(8_000, 882, 10_160 - 4_096 * 2),
                &nearest
            )),
            ["a b"]
        );
        assert_eq!(
            texts(&break_lines(
                &measured_words(8_000, 882, 10_160 - 4_096 * 2 + 1),
                &nearest
            )),
            ["a ", "b"]
        );
    }

    /// The lines of "a", a tab to a stop of `kind` at `position` and "b", whose glyphs have the
    /// advances `a` and `b` in half-EMUs and of which `b` counts `rounding` in the line fit, on
    /// a line of `width` half-EMUs whose fit takes its lengths at their nearest whole parts and
    /// that runs on to where the text at an aligned stop at or past its end ends.
    fn parts_after_tab(
        (kind, position): (TabKind, i64),
        (a, b, rounding): (i64, i64, i64),
        width: i64,
    ) -> Vec<String> {
        let mut f = frame(width);
        f.breaking.fit_width = FitWidth::NearestPart;
        f.breaking.ends_aligned_text = true;
        f.limits_past_end = false;
        let stop = TabStop {
            position: Length::from_units(position),
            kind,
            leader: None,
        };
        f.tabs = Tabs::new([stop], Length::from_units(25), None);
        let mut pieces = measured_words(a, b, rounding);
        pieces[1] = Piece::Tab(None);
        texts(&break_lines(&pieces, &f))
    }

    #[test]
    fn splits_a_word_wider_than_its_line_by_the_parts_that_the_fit_counts() {
        // "abc" ends at a line of 14 twips, 17,780 half-EMUs, exactly; the fit takes the line at
        // its nearest whole part, 0.2 of a part short of it, so "c" goes to the next line.
        let word = |width: i64, fit_width: FitWidth| {
            let mut pieces = glyphs("abc");
            for (piece, advance) in pieces.iter_mut().zip([5_000, 5_000, 7_780]) {
                if let Piece::Glyph(glyph) = piece {
                    glyph.advance = Length::from_units(advance);
                }
            }
            let mut f = frame(width);
            f.breaking.fit_width = fit_width;
            texts(&break_lines(&pieces, &f))
        };
        assert_eq!(word(17_780, FitWidth::NearestPart), ["ab", "c"]);
        assert_eq!(word(17_780, FitWidth::Exact), ["abc"]);
        // On a line of 7 twips the fit's nearest part lies about 2.48 half-EMUs past the width,
        // so a word that ends 2 half-EMUs past the width fits whole, and one that ends 3 past it
        // splits after the glyph that ends before the fit's width.
        let split = |advances: [i64; 3]| {
            let mut pieces = glyphs("abc");
            for (piece, advance) in pieces.iter_mut().zip(advances) {
                if let Piece::Glyph(glyph) = piece {
                    glyph.advance = Length::from_units(advance);
                }
            }
            let mut f = frame(8_890);
            f.breaking.fit_width = FitWidth::NearestPart;
            texts(&break_lines(&pieces, &f))
        };
        assert_eq!(split([3_000, 3_000, 2_892]), ["abc"]);
        assert_eq!(split([3_000, 3_000, 2_893]), ["ab", "c"]);
    }

    #[test]
    fn fits_text_after_a_tab_from_the_nearest_part_of_its_stop() {
        // Text at a right stop at the line's end ends there in the fit's parts too, however its
        // glyphs' advances round: the tab takes their rounding back.
        assert_eq!(
            parts_after_tab((TabKind::Right, 8_890), (100, 500, 3 * 4_096), 8_890),
            ["a|b"]
        );
        // Text too wide for the gap before a stop at the line's end starts at the tab, and the
        // line runs on to where it ends, in the fit's parts too.
        assert_eq!(
            parts_after_tab((TabKind::Right, 8_890), (8_000, 2_000, 3 * 4_096), 8_890),
            ["a|b"]
        );
        // After a left stop of 7 twips, 0.4 part past it in the fit, on a line of 14 twips, 0.2
        // part short of it, "b" that ends 2 half-EMUs, about 0.32 part, before the line's end
        // runs past it in the fit, and wraps with its tab.
        assert_eq!(
            parts_after_tab((TabKind::Left, 8_890), (100, 8_888, 0), 17_780),
            ["a", "|b"]
        );
        assert_eq!(
            parts_after_tab((TabKind::Left, 8_890), (100, 8_884, 0), 17_780),
            ["a|b"]
        );
    }

    fn frame(width: i64) -> Frame {
        Frame {
            first_width: Length::from_units(width),
            width: Length::from_units(width),
            area_width: Length::from_units(width),
            first_start: Length::ZERO,
            start: Length::ZERO,
            tabs: Tabs::new([], Length::from_units(25), None),
            shrink: Shrink::default(),
            thai_keeps_spaces: false,
            end_space_fit: EndSpaceFit::WithoutSpaces,
            kinsoku: None,
            joined_spaces: JoinedSpaces::None,
            breaking: LineBreaking::default(),
            limits_past_end: true,
            punctuation: None,
            ea_space_shrink: super::EastAsianSpaceShrink::Off,
            hyphenation: None,
            overflow_punct: super::OverflowPunct::Off,
            word_overflow: super::WordOverflow::Split,
        }
    }

    /// A frame of `width` with no kinsoku whose marks shrink under the line's cap.
    fn line_cap_frame(width: i64) -> Frame {
        Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::FREE),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks: super::BlankMarks::All,
                trailing_trim: super::TrailingTrim::None,
                cap: super::ShrinkCap::Line,
            }),
            ..frame(width)
        }
    }

    /// A frame of `width` for Traditional Chinese under the line cap, whose centered marks keep
    /// their blank halves at a line's end.
    fn traditional_line_cap_frame(width: i64) -> Frame {
        Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::of(
                crate::props::EastAsianScript::Traditional,
            )),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks: super::BlankMarks::Traditional,
                trailing_trim: super::TrailingTrim::NonTraditionalCentered,
                cap: super::ShrinkCap::Line,
            }),
            ..frame(width)
        }
    }

    /// The pieces of `text`, of 10 units each but the digits, of `digit` units.
    fn with_digits(text: &str, digit: i64) -> Vec<Piece> {
        glyphs(text)
            .into_iter()
            .map(|piece| match piece {
                Piece::Glyph(mut g) if g.ch.is_ascii_digit() => {
                    g.advance = Length::from_units(digit);
                    Piece::Glyph(g)
                }
                other => other,
            })
            .collect()
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.placed
                    .iter()
                    .map(|p| match p.piece {
                        Piece::Glyph(g) => g.ch,
                        _ => '|',
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn anchor_marks_change_no_line_and_go_to_the_line_of_the_piece_after_them() {
        let text = glyphs("ab cd ef");
        // Marks before "a", inside "cd", before "ef" and after the last piece.
        let mut marked = text.clone();
        for (at, drawing) in [(8, 3), (6, 2), (4, 1), (0, 0)] {
            marked.insert(at, Piece::Anchor(drawing));
        }
        for width in [25, 45, 55, 100] {
            assert_eq!(
                texts(&break_lines(&marked, &frame(width))),
                texts(&break_lines(&text, &frame(width))),
                "{width}"
            );
        }
        let anchors = |lines: &[Line]| -> Vec<Vec<(usize, usize)>> {
            lines
                .iter()
                .map(|line| line.anchors.iter().map(|a| (a.at, a.drawing)).collect())
                .collect()
        };
        let lines = break_lines(&marked, &frame(55));
        assert_eq!(texts(&lines), ["ab cd ", "ef"]);
        assert_eq!(
            anchors(&lines),
            [vec![(0, 0), (4, 1)], vec![(0, 2), (2, 3)]]
        );
        // Lines broken again from their pieces keep their marks in their places.
        let again = break_lines(&Line::pieces(&lines), &frame(100));
        assert_eq!(anchors(&again), [vec![(0, 0), (4, 1), (6, 2), (8, 3)]]);
    }

    #[test]
    fn a_footnote_reference_as_text_keeps_the_closing_parenthesis_after_it_on_its_line() {
        let with = |note_reference_break| Frame {
            breaking: LineBreaking {
                note_reference_in_word: note_reference_break == NoteReferenceBreak::AsText,
                ..LineBreaking::default()
            },
            ..frame(65)
        };
        let mut pieces = glyphs("ab (c1");
        pieces.push(Piece::Note(NoteNumber::of_index(0), 1));
        pieces.extend(glyphs(") d"));
        assert_eq!(
            texts(&break_lines(&pieces, &with(NoteReferenceBreak::After))),
            ["ab (c1|", ") d"]
        );
        assert_eq!(
            texts(&break_lines(&pieces, &with(NoteReferenceBreak::AsText))),
            ["ab ", "(c1|) d"]
        );
        // A space after the mark still ends the word.
        let mut spaced = glyphs("ab c1");
        spaced.push(Piece::Note(NoteNumber::of_index(0), 1));
        spaced.extend(glyphs(" de"));
        assert_eq!(
            texts(&break_lines(&spaced, &with(NoteReferenceBreak::AsText))),
            ["ab c1| ", "de"]
        );
    }

    #[test]
    fn a_joined_space_run_keeps_the_words_on_both_of_its_sides_on_one_line() {
        let with = |joined_spaces| Frame {
            joined_spaces,
            ..frame(70)
        };
        // A no-break space then a space, a space then a no-break space, and both around one;
        // then plain spaces and a no-break space alone, which no mode changes.
        for (text, apart, together) in [
            (
                "aa bb\u{a0} cc",
                ["aa bb\u{a0} ", "cc"],
                ["aa ", "bb\u{a0} cc"],
            ),
            (
                "aa bb \u{a0}cc",
                ["aa bb ", "\u{a0}cc"],
                ["aa ", "bb \u{a0}cc"],
            ),
            (
                "aa b \u{a0} cc",
                ["aa b \u{a0} ", "cc"],
                ["aa ", "b \u{a0} cc"],
            ),
            ("aa bb  cc", ["aa bb  ", "cc"], ["aa bb  ", "cc"]),
            (
                "aa bb\u{a0}cc",
                ["aa ", "bb\u{a0}cc"],
                ["aa ", "bb\u{a0}cc"],
            ),
        ] {
            assert_eq!(
                texts(&break_lines(&glyphs(text), &with(JoinedSpaces::None))),
                apart
            );
            for joined in [
                JoinedSpaces::NoBreakSpace,
                JoinedSpaces::NoBreakSpaceAndHyphen,
            ] {
                assert_eq!(texts(&break_lines(&glyphs(text), &with(joined))), together);
            }
        }
    }

    #[test]
    fn a_non_breaking_hyphen_joins_the_spaces_beside_it_where_the_frame_says_so() {
        let with = |joined_spaces| Frame {
            joined_spaces,
            ..frame(70)
        };
        let hyphen = NON_BREAKING_HYPHEN;
        // Spaces on both sides of the hyphen, before it only and after it only; U+2011 in the
        // text joins nothing.
        for (text, apart, together) in [
            (
                format!("aa b {hyphen} cc"),
                vec![format!("aa b {hyphen} "), "cc".to_owned()],
                vec!["aa ".to_owned(), format!("b {hyphen} cc")],
            ),
            (
                format!("aa bb {hyphen}cc"),
                vec!["aa bb ".to_owned(), format!("{hyphen}cc")],
                vec!["aa ".to_owned(), format!("bb {hyphen}cc")],
            ),
            (
                format!("aa bb{hyphen} cc"),
                vec![format!("aa bb{hyphen} "), "cc".to_owned()],
                vec!["aa ".to_owned(), format!("bb{hyphen} cc")],
            ),
            (
                "aa b \u{2011} cc".to_owned(),
                vec!["aa b \u{2011} ".to_owned(), "cc".to_owned()],
                vec!["aa b \u{2011} ".to_owned(), "cc".to_owned()],
            ),
        ] {
            for (joined, lines) in [
                (JoinedSpaces::None, &apart),
                (JoinedSpaces::NoBreakSpace, &apart),
                (JoinedSpaces::NoBreakSpaceAndHyphen, &together),
            ] {
                assert_eq!(
                    texts(&break_lines(&glyphs(&text), &with(joined))),
                    *lines,
                    "{text:?}, {joined:?}"
                );
            }
        }
    }

    #[test]
    fn breaks_east_asian_text_between_characters_with_kinsoku() {
        use crate::kinsoku::Kinsoku;
        use crate::props::EastAsianScript;
        let with = |kinsoku: Option<Kinsoku>| Frame {
            kinsoku,
            ..frame(40)
        };
        let text = glyphs("ab 日本語、文字");
        // Without an East Asian language, the run of East Asian characters is one word, which
        // goes to the next line whole and splits there.
        let latin = break_lines(&text, &with(None));
        assert_eq!(texts(&latin), vec!["ab ", "日本語、", "文字"]);
        // With one, a line breaks between characters.
        let japanese = Some(Kinsoku::of(EastAsianScript::Japanese));
        let lines = break_lines(&text, &with(japanese));
        assert_eq!(texts(&lines), vec!["ab 日", "本語、文", "字"]);
        // "、" may not start a line, so "文" goes to the next line with it. With kinsoku off,
        // "、" starts the line.
        let mark = glyphs("日本語文、字");
        let kept = break_lines(&mark, &with(japanese));
        assert_eq!(texts(&kept), vec!["日本語", "文、字"]);
        let free = break_lines(&mark, &with(Some(Kinsoku::FREE)));
        assert_eq!(texts(&free), vec!["日本語文", "、字"]);
    }

    #[test]
    fn hangs_or_wraps_a_word_that_fits_without_its_hanging_mark() {
        use crate::kinsoku::Kinsoku;
        use crate::props::EastAsianScript;
        let simplified = Kinsoku::of(EastAsianScript::Simplified);
        let with = |kinsoku: Kinsoku, overflow_punct: super::OverflowPunct| Frame {
            kinsoku: Some(kinsoku),
            overflow_punct,
            ..frame(40)
        };
        let run = |text: &str, kinsoku: Kinsoku, overflow_punct: super::OverflowPunct| {
            let lines = break_lines(&glyphs(text), &with(kinsoku, overflow_punct));
            (
                texts(&lines),
                lines.iter().map(|l| l.hung).collect::<Vec<_>>(),
            )
        };
        let lines = |a: &[&str]| a.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        // With hanging off, four glyphs of 10 units fill the line and "，" pulls "四" to the next
        // line; with hanging on, "四，" stays on the first line with `hung = true`.
        assert_eq!(
            run("一二三四，五", simplified, super::OverflowPunct::Off),
            (lines(&["一二三", "四，五"]), vec![false, false])
        );
        assert_eq!(
            run("一二三四，五", simplified, super::OverflowPunct::Hang),
            (lines(&["一二三四，", "五"]), vec![true, false])
        );
        assert_eq!(
            run("一(ab)", simplified, super::OverflowPunct::Hang),
            (lines(&["一(ab)"]), vec![true])
        );
        // No hang: with `without_hanging()`, before a non-hanging mark "…", where the character
        // before the mark does not fit, and with kinsoku off.
        for (text, kinsoku) in [
            ("一二三四，五", simplified.without_hanging()),
            ("一二三四…五", simplified),
            ("一二三四五，", simplified),
            ("一二三四，五", Kinsoku::FREE),
        ] {
            let (_, hung) = run(text, kinsoku, super::OverflowPunct::Hang);
            assert!(hung.iter().all(|hang| !hang), "{text}");
        }
    }

    #[test]
    fn breaks_after_spaces_and_hyphens() {
        let lines = break_lines(&glyphs("aa bb-cc dd"), &frame(60));
        assert_eq!(texts(&lines), vec!["aa bb-", "cc dd"]);
        let narrow = break_lines(&glyphs("aa bb-cc dd"), &frame(50));
        assert_eq!(texts(&narrow), vec!["aa ", "bb-cc ", "dd"]);
        assert_eq!(lines[0].width(), Length::from_units(60));
        assert_eq!(lines[1].last_visible(), Some(4));
    }

    #[test]
    fn fits_a_line_with_the_fit_differences_of_its_glyphs_but_aligns_it_without_them() {
        // Spaces of 10 units that the fit test counts as 6: "aa bb cc" fits a width of 75 at
        // 72 units, though it draws 80 units wide.
        let mut narrow_spaces = glyphs("aa bb cc dd");
        for piece in &mut narrow_spaces {
            if let Piece::Glyph(glyph) = piece
                && glyph.ch == ' '
            {
                glyph.fit_difference = Length::from_units(-4);
            }
        }
        let plain = break_lines(&glyphs("aa bb cc dd"), &frame(75));
        assert_eq!(texts(&plain), vec!["aa bb ", "cc dd"]);
        let lines = break_lines(&narrow_spaces, &frame(75));
        assert_eq!(texts(&lines), vec!["aa bb cc ", "dd"]);
        assert_eq!(lines[0].fit_width(), Length::from_units(80));
        assert_eq!(lines[0].tested_width(), Length::from_units(72));
    }

    #[test]
    fn breaks_an_equation_after_the_space_of_an_operator_which_hangs() {
        let pieces: Vec<Piece> = glyphs("a+\u{a0}b+\u{a0}cd")
            .into_iter()
            .map(|piece| match piece {
                Piece::Glyph(mut g) if g.ch == '\u{a0}' => {
                    g.space = SpaceKind::Operator;
                    Piece::Glyph(g)
                }
                other => other,
            })
            .collect();
        let lines = break_lines(&pieces, &frame(50));
        assert_eq!(texts(&lines), vec!["a+\u{a0}b+\u{a0}", "cd"]);
        assert_eq!(lines[0].last_visible(), Some(4));
        assert!(!is_space(&pieces[2]));
    }

    #[test]
    fn a_justified_line_counts_the_operator_space_before_a_term_in_its_room() {
        let pieces: Vec<Piece> = glyphs("a b c d+\u{a0}e+\u{a0}f")
            .into_iter()
            .map(|piece| match piece {
                Piece::Glyph(mut g) if g.ch == '\u{a0}' => {
                    g.space = SpaceKind::Operator;
                    Piece::Glyph(g)
                }
                other => other,
            })
            .collect();
        let mut f = frame(101);
        f.shrink = Shrink {
            permille: 500,
            stretch_permille: 500,
            natural: (0, 0),
            joints: JointGaps::default(),
        };
        // "a b c d+ e+" is 110 wide, 9 over a frame of 101. Without "e+", the line would leave
        // the 20 of the term and the 10 of the operator space before it to stretch over its 3
        // gaps, so it may run over by 30 * 1500 / (3000 + 1500) = 10.
        assert_eq!(
            texts(&break_lines(&pieces, &f)),
            vec!["a b c d+\u{a0}e+\u{a0}", "f"]
        );
        f.width = Length::from_units(99);
        f.first_width = f.width;
        assert_eq!(
            texts(&break_lines(&pieces, &f)),
            vec!["a b c d+\u{a0}", "e+\u{a0}f"]
        );
    }

    #[test]
    fn hangs_the_whole_space_after_a_relation() {
        let pieces: Vec<Piece> = glyphs("a=\u{200a}\u{a0}b=\u{200a}\u{a0}cd")
            .into_iter()
            .map(|piece| match piece {
                Piece::Glyph(mut g) if matches!(g.ch, '\u{200a}' | '\u{a0}') => {
                    g.space = SpaceKind::Operator;
                    Piece::Glyph(g)
                }
                other => other,
            })
            .collect();
        let lines = break_lines(&pieces, &frame(60));
        assert_eq!(
            texts(&lines),
            vec!["a=\u{200a}\u{a0}b=\u{200a}\u{a0}", "cd"]
        );
        assert_eq!(lines[0].last_visible(), Some(5));
    }

    #[test]
    fn keeps_the_numbers_of_its_decisions() {
        let lines = break_lines(&glyphs("aa bb cc"), &frame(50));
        assert_eq!(texts(&lines), vec!["aa bb ", "cc"]);
        // "bb" fit after "aa " and one space, and "cc" would have ended at 80 after two.
        let u = Length::from_units;
        let kept = lines[0].kept.unwrap();
        assert_eq!(
            (kept.end, kept.word, kept.spaces, kept.space),
            (u(50), u(20), u(10), u(10))
        );
        let wrapped = lines[0].wrapped.unwrap();
        assert_eq!(
            (wrapped.width, wrapped.end, wrapped.spaces),
            (u(50), u(80), u(20))
        );
        assert_eq!((wrapped.over, wrapped.shrinks), (Length::ZERO, false));
        // The last line ends its paragraph, not before a word.
        assert_eq!(lines[1].kept.unwrap().end, u(20));
        assert_eq!(lines[1].wrapped, None);
    }

    #[test]
    fn shows_a_soft_hyphen_only_where_a_line_ends() {
        // Each glyph is 10 units wide. "bbcc" fits with "aa " in 70 units, so its soft hyphen
        // shows nothing and takes no width.
        let text = "aa bb\u{E0AD}cc dd";
        let wide = break_lines(&glyphs(text), &frame(70));
        assert_eq!(texts(&wide), vec!["aa bbcc ", "dd"]);
        assert_eq!(wide[0].placed[5].x, Length::from_units(50));
        // In 60 units the line ends at the soft hyphen, which shows a hyphen-minus.
        let narrow = break_lines(&glyphs(text), &frame(60));
        assert_eq!(texts(&narrow), vec!["aa bb-", "cc dd"]);
        assert_eq!(narrow[0].width(), Length::from_units(60));
        // The hyphen needs room as well: in 50 units "bb-" goes to the next line, where
        // "bbcc" fits whole.
        let tight = break_lines(&glyphs(text), &frame(50));
        assert_eq!(texts(&tight), vec!["aa ", "bbcc ", "dd"]);
        // A soft hyphen at the end of the paragraph shows nothing.
        let end = break_lines(&glyphs("aa\u{E0AD}"), &frame(60));
        assert_eq!(texts(&end), vec!["aa"]);
        // A U+00AD in the text is an ordinary character.
        let literal = break_lines(&glyphs("aa bb\u{AD}cc dd"), &frame(70));
        assert_eq!(texts(&literal), vec!["aa ", "bb\u{AD}cc ", "dd"]);
    }

    #[test]
    fn marks_the_line_that_ends_at_a_soft_hyphen() {
        // Each glyph is 10 units wide, as in the test above.
        let hyphens = |text: &str, width| {
            let lines = break_lines(&glyphs(text), &frame(width));
            lines.iter().map(|line| line.hyphen).collect::<Vec<_>>()
        };
        assert_eq!(hyphens("aa bb\u{E0AD}cc dd", 70), [None, None]);
        assert_eq!(
            hyphens("aa bb\u{E0AD}cc dd", 60),
            [Some(EndHyphen::Soft), None]
        );
        assert_eq!(hyphens("aa\u{E0AD}", 60), [None]);
    }

    #[test]
    fn marks_glyph_after_unbroken_soft_hyphen_for_text_object_start() {
        let marks_of = |text: &str, width| {
            let lines = break_lines(&glyphs(text), &frame(width));
            lines[0]
                .placed
                .iter()
                .filter_map(|p| match p.piece {
                    Piece::Glyph(g) => Some((
                        g.ch,
                        g.left_out_before == crate::text::LeftOutBefore::FormatCharacter,
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        // An unbroken soft hyphen (SOFT_HYPHEN) marks the next glyph in reading order; consecutive
        // soft hyphens coalesce onto that same glyph.
        assert_eq!(
            marks_of("ab\u{E0AD}cd", 100),
            vec![('a', false), ('b', false), ('c', true), ('d', false)]
        );
        assert_eq!(
            marks_of("ab\u{E0AD}\u{E0AD}cd", 100),
            vec![('a', false), ('b', false), ('c', true), ('d', false)]
        );
        // An automatic hyphenation point (AUTOMATIC_HYPHEN) does not mark the next glyph.
        let auto = format!("ab{AUTOMATIC_HYPHEN}cd");
        assert_eq!(
            marks_of(&auto, 100),
            vec![('a', false), ('b', false), ('c', false), ('d', false)]
        );
    }

    #[test]
    fn breaks_after_the_move_of_an_advance_field_but_not_before_it() {
        // Each glyph is 10 units wide. The move of 30 belongs to "aa", and "bb" after it
        // starts a word: "aa" and the move take 50, and "bb" goes to the next line.
        let moved = |before: &str, after: &str| {
            let mut pieces = glyphs(before);
            pieces.push(Piece::Advance(Length::from_units(30)));
            pieces.extend(glyphs(after));
            pieces
        };
        let lines = break_lines(&moved("aa", "bb cc"), &frame(60));
        assert_eq!(texts(&lines), vec!["aa|", "bb cc"]);
        // In 50 units "aa" and its move (`|`) leave the line of "a " together.
        let lines = break_lines(&moved("a aa", "bb"), &frame(50));
        assert_eq!(texts(&lines), vec!["a ", "aa|", "bb"]);
    }

    /// The pieces of `text`, with an automatic hyphenation point at each `=`.
    fn with_points(text: &str) -> Vec<Piece> {
        glyphs(&text.replace('=', &AUTOMATIC_HYPHEN.to_string()))
    }

    /// The texts of `lines`, with the hyphen of an automatic point at a line end as `-`.
    fn hyphenated_texts(lines: &[Line]) -> Vec<String> {
        texts(lines)
            .into_iter()
            .map(|text| text.replace(super::LINE_END_HYPHEN, "-"))
            .collect()
    }

    #[test]
    fn ends_a_line_at_the_last_automatic_point_that_fits() {
        // Each glyph advances 10; the hyphen takes room only at the end of a line, so on a line
        // of 120 `hyphen-` fits after `aaaa ` and `hyphena-` does not.
        let hyphenated = |rules| Frame {
            hyphenation: Some(rules),
            ..frame(120)
        };
        let pieces = with_points("aaaa hy=phen=ation");
        let lines = break_lines(&pieces, &hyphenated(Hyphenation::default()));
        assert_eq!(hyphenated_texts(&lines), ["aaaa hyphen-", "ation"]);
        assert_eq!(lines[0].hyphen, Some(EndHyphen::Automatic));
        // Without hyphenation the word goes down whole, and no point shows.
        assert_eq!(
            hyphenated_texts(&break_lines(&pieces, &frame(120))),
            ["aaaa ", "hyphenation"]
        );
        // A zone as wide as the room of 70 keeps the word whole; a narrower one does not.
        let zone = |units| Hyphenation {
            zone: Some(Length::from_units(units)),
            limit: None,
        };
        assert_eq!(
            hyphenated_texts(&break_lines(&pieces, &hyphenated(zone(70)))),
            ["aaaa ", "hyphenation"]
        );
        assert_eq!(
            hyphenated_texts(&break_lines(&pieces, &hyphenated(zone(69)))),
            ["aaaa hyphen-", "ation"]
        );
    }

    #[test]
    fn ends_no_more_lines_in_a_row_at_a_point_than_the_limit() {
        let pieces = with_points("aaaa=aaaa=aaaa=aaaa=aaaa=aaaa");
        let limited = |limit| Frame {
            hyphenation: Some(Hyphenation {
                zone: None,
                limit: std::num::NonZeroUsize::new(limit),
            }),
            ..frame(60)
        };
        assert_eq!(
            hyphenated_texts(&break_lines(&pieces, &limited(0))),
            ["aaaa-", "aaaa-", "aaaa-", "aaaa-", "aaaa-", "aaaa"]
        );
        // The third line may not end at a point, so the word is split there as a word that fits
        // no line is, and the count starts again.
        assert_eq!(
            hyphenated_texts(&break_lines(&pieces, &limited(2))),
            ["aaaa-", "aaaa-", "aaaaaa", "aa-", "aaaa-", "aaaa"]
        );
    }

    #[test]
    fn breaks_after_en_and_em_dashes() {
        let en = break_lines(&glyphs("aa bb\u{2013}cc dd"), &frame(60));
        assert_eq!(texts(&en), vec!["aa bb\u{2013}", "cc dd"]);
        let em = break_lines(&glyphs("aa bb\u{2014}cc dd"), &frame(60));
        assert_eq!(texts(&em), vec!["aa bb\u{2014}", "cc dd"]);
    }

    #[test]
    fn breaks_after_a_unicode_hyphen() {
        let lines = break_lines(&glyphs("aa bb\u{2010}cc dd"), &frame(60));
        assert_eq!(texts(&lines), vec!["aa bb\u{2010}", "cc dd"]);
    }

    #[test]
    fn thai_text_keeps_the_spaces_of_its_line() {
        let mut f = frame(72);
        f.shrink = Shrink {
            permille: 400,
            stretch_permille: 0,
            natural: (0, 0),
            joints: JointGaps::default(),
        };
        f.thai_keeps_spaces = true;
        // As in the test below, "aa bb cc" fits only because its spaces shrink. A Thai word on
        // the line, or as the word that it tests, keeps them; a line of Latin words shrinks.
        assert_eq!(
            texts(&break_lines(&glyphs("aa bb cc"), &f)),
            vec!["aa bb cc"]
        );
        assert_eq!(
            texts(&break_lines(&glyphs("aa bb กข"), &f)),
            vec!["aa bb ", "กข"]
        );
        assert_eq!(
            texts(&break_lines(&glyphs("กข bb cc"), &f)),
            vec!["กข bb ", "cc"]
        );
        f.thai_keeps_spaces = false;
        assert_eq!(
            texts(&break_lines(&glyphs("กข bb cc"), &f)),
            vec!["กข bb cc"]
        );
    }

    #[test]
    fn justified_lines_may_shrink_their_spaces() {
        let mut f = frame(50);
        f.shrink = Shrink {
            permille: 400,
            stretch_permille: 0,
            natural: (0, 0),
            joints: JointGaps::default(),
        };
        // "aa bb cc" is 80 wide with two inner spaces of 10; each may shrink by 40% of it, 4,
        // so the line may be 8 wider than the frame.
        assert_eq!(
            texts(&break_lines(&glyphs("aa bb c"), &f)),
            vec!["aa bb ", "c"]
        );
        f.width = Length::from_units(72);
        f.first_width = f.width;
        assert_eq!(
            texts(&break_lines(&glyphs("aa bb cc"), &f)),
            vec!["aa bb cc"]
        );
        let u = Length::from_units;
        assert_eq!(f.shrink.of(u(10)), u(4));
        assert_eq!(
            Shrink {
                permille: 100,
                stretch_permille: 0,
                natural: (0, 0),
                joints: JointGaps::default(),
            }
            .of(u(10)),
            u(1)
        );
    }

    #[test]
    fn a_share_of_the_natural_width_limits_the_overrun_to_the_nearest_twip() {
        let twips = |t| Length::from_twips(t).unwrap();
        let shrink = Shrink {
            natural: (3, 80),
            ..Shrink::default()
        };
        // A natural width of 8,000 twips needs a width of 7,700; one of 8,001 needs 7,700.96,
        // 7,701 to the nearest twip.
        assert_eq!(shrink.of_natural(twips(8_000)), Some(twips(300)));
        assert_eq!(shrink.of_natural(twips(8_001)), Some(twips(300)));
        assert_eq!(shrink.of_natural(twips(8_010)), Some(twips(300)));
        assert_eq!(shrink.of_natural(twips(8_020)), Some(twips(301)));
        assert_eq!(Shrink::default().of_natural(twips(8_000)), None);
    }

    #[test]
    fn keeps_the_spaces_after_a_word_that_shrinks_its_line() {
        let mut f = frame(72);
        f.shrink = Shrink {
            permille: 400,
            stretch_permille: 0,
            natural: (0, 0),
            joints: JointGaps::default(),
        };
        // "aa bb c-" is 80 wide and fits by shrinking its two spaces. The space after the dash
        // stays on the line instead of starting the next one.
        let dashed = break_lines(&glyphs("aa bb c\u{2013} dd"), &f);
        assert_eq!(texts(&dashed), vec!["aa bb c\u{2013} ", "dd"]);
    }

    #[test]
    fn a_justified_line_takes_a_word_only_when_its_spaces_shrink_by_at_most_half_the_stretch() {
        let mut f = frame(82);
        f.shrink = Shrink {
            permille: 500,
            stretch_permille: 500,
            natural: (0, 0),
            joints: JointGaps::default(),
        };
        // "a b c d e" is 90 wide with 4 spaces before "e", 8 over a frame of 82, and the spaces
        // could take 20. Without "e", the line would stretch 20 over its 3 gaps. With it, each
        // of the 4 spaces shrinks by 8 / 4 = 2, which is not more than half of 20 / 3. The line
        // may run over by 4 * 20 / (3 * 2 + 4) = 8, so that E(3k - 2) <= k(g + s).
        assert_eq!(
            texts(&break_lines(&glyphs("a b c d e"), &f)),
            vec!["a b c d e"]
        );
        f.width = Length::from_units(81);
        f.first_width = f.width;
        assert_eq!(
            texts(&break_lines(&glyphs("a b c d e"), &f)),
            vec!["a b c d ", "e"]
        );
        // Without the share, the spaces alone take the 9.
        f.shrink.stretch_permille = 0;
        assert_eq!(
            texts(&break_lines(&glyphs("a b c d e"), &f)),
            vec!["a b c d e"]
        );
        f.shrink.stretch_permille = 500;
        let u = Length::from_units;
        assert_eq!(
            f.shrink
                .over(u(20), (u(10), u(10)), (4, 1), JointCounts::default()),
            u(8)
        );
        // The limit of each space still holds.
        assert_eq!(
            f.shrink
                .over(u(5), (u(10), u(10)), (4, 1), JointCounts::default()),
            u(5)
        );
        // A line with no gap without the word: only the limit of each space holds.
        assert_eq!(
            f.shrink
                .over(u(5), (u(10), u(10)), (1, 1), JointCounts::default()),
            u(5)
        );
        assert_eq!(
            Shrink::default().over(u(10), (u(10), u(20)), (2, 1), JointCounts::default()),
            u(10)
        );
    }

    #[test]
    fn a_justified_line_takes_a_word_less_often_when_its_letter_joints_count_as_gaps() {
        let mut shrink = Shrink {
            permille: 500,
            stretch_permille: 500,
            natural: (0, 0),
            joints: JointGaps { seen: 9, other: 3 },
        };
        let u = Length::from_units;
        // As in the test above, the line holds 4 spaces before the word, one of them right
        // before it. Letter joints that count as gaps spread the stretch without the word over
        // more gaps, so the line may run over less: with one other joint of 3 gaps, by
        // 4 * 20 / (2 * (3 + 3) + 4) = 5, and with one joint after a seen of 9 gaps instead, by
        // 4 * 14 / (2 * (3 + 9) + 4) = 2.
        let other = JointCounts { seen: 0, other: 1 };
        assert_eq!(shrink.over(u(20), (u(10), u(10)), (4, 1), other), u(5));
        let seen = JointCounts { seen: 1, other: 0 };
        assert_eq!(shrink.over(u(20), (u(7), u(7)), (4, 1), seen), u(2));
        // Joints of no weight leave the limit of the spaces alone.
        shrink.joints = JointGaps::default();
        assert_eq!(shrink.over(u(20), (u(10), u(10)), (4, 1), other), u(8));
    }

    #[test]
    fn trailing_spaces_do_not_force_a_break() {
        let lines = break_lines(&glyphs("aaaa    b"), &frame(40));
        assert_eq!(texts(&lines), vec!["aaaa    ", "b"]);
        assert_eq!(lines[0].width(), Length::from_units(40));
    }

    #[test]
    fn places_an_object_as_a_word_of_its_own() {
        let object = Piece::Object {
            width: Length::from_units(50),
            height: Length::from_units(200),
            raised: Length::ZERO,
            picture: None,
            drawing: None,
            underlined: false,
            run_face: None,
            joins_before: false,
            label: false,
        };
        let mut pieces = glyphs("ab ");
        pieces.push(object);
        pieces.extend(glyphs(" cd"));
        let lines = break_lines(&pieces, &frame(100));
        assert_eq!(texts(&lines), vec!["ab | ", "cd"]);
        assert_eq!(lines[0].placed[3].advance, Length::from_units(50));
        assert_eq!(lines[0].width(), Length::from_units(80));
        let narrow = break_lines(&pieces, &frame(70));
        assert_eq!(texts(&narrow), vec!["ab ", "| ", "cd"]);
    }

    #[test]
    fn attaches_a_joining_object_to_its_preceding_word_only() {
        let obj = |width: i64, joins_before: bool| Piece::Object {
            width: Length::from_units(width),
            height: Length::from_units(100),
            raised: Length::ZERO,
            picture: None,
            drawing: None,
            underlined: false,
            run_face: None,
            joins_before,
            label: false,
        };
        let mut pieces = glyphs("ab cd");
        pieces.push(obj(60, true));
        assert_eq!(texts(&break_lines(&pieces, &frame(85))), vec!["ab ", "cd|"]);
        let mut non_joining = glyphs("ab cd");
        non_joining.push(obj(60, false));
        assert_eq!(
            texts(&break_lines(&non_joining, &frame(85))),
            vec!["ab cd", "|"]
        );
        let mut after_text = glyphs("ab ");
        after_text.push(obj(50, true));
        after_text.extend(glyphs("ef"));
        assert_eq!(
            texts(&break_lines(&after_text, &frame(85))),
            vec!["ab |", "ef"]
        );
        let mut two_objs = glyphs("ab ");
        two_objs.push(obj(50, true));
        two_objs.push(obj(50, true));
        assert_eq!(
            texts(&break_lines(&two_objs, &frame(85))),
            vec!["ab |", "|"]
        );
        let mut hyphen = glyphs("ab cd-");
        hyphen.push(obj(60, true));
        assert_eq!(
            texts(&break_lines(&hyphen, &frame(85))),
            vec!["ab cd-", "|"]
        );
        let mut overlong = glyphs("ab cd");
        overlong.push(obj(75, true));
        assert_eq!(
            texts(&break_lines(&overlong, &frame(85))),
            vec!["ab ", "cd", "|"]
        );
    }

    #[test]
    fn measures_an_object_after_a_tab_as_text_with_its_width() {
        let object = Piece::Object {
            width: Length::from_units(50),
            height: Length::from_units(200),
            raised: Length::ZERO,
            picture: None,
            drawing: None,
            underlined: false,
            run_face: None,
            joins_before: false,
            label: false,
        };
        let mut after = vec![object];
        after.extend(glyphs("ab  "));
        assert_eq!(following_width(&after, None), Length::from_units(70));
        let mut spaced = vec![object];
        spaced.extend(glyphs("   "));
        assert_eq!(following_width(&spaced, None), Length::from_units(50));
    }

    #[test]
    fn splits_a_word_that_is_too_long() {
        let lines = break_lines(&glyphs("abcdefg"), &frame(30));
        assert_eq!(texts(&lines), vec!["abc", "def", "g"]);
        // The lines that end inside the word say so.
        let ends: Vec<LineEnd> = lines.iter().map(|l| l.end).collect();
        assert_eq!(ends, vec![LineEnd::Split, LineEnd::Split, LineEnd::Wrap]);
        assert_eq!(
            break_lines(&glyphs("ab cd"), &frame(30))[0].end,
            LineEnd::Wrap
        );
    }

    #[test]
    fn honors_shaped_word_breaks_and_keeps_clusters_atomic() {
        // Explicit `ShapedBreak::Before` splits at word boundaries without spaces.
        let mut words = glyphs("abcdef");
        if let Piece::Glyph(g) = &mut words[2] {
            g.shaped_break = crate::text::ShapedBreak::Before;
        }
        if let Piece::Glyph(g) = &mut words[4] {
            g.shaped_break = crate::text::ShapedBreak::Before;
        }
        assert_eq!(
            texts(&break_lines(&words, &frame(35))),
            vec!["ab", "cd", "ef"]
        );

        // `ShapedBreak::Continuation` keeps a multi-glyph cluster atomic under overflow splitting.
        let mut clustered = glyphs("abcde");
        if let Piece::Glyph(g) = &mut clustered[3] {
            g.shaped_break = crate::text::ShapedBreak::Continuation;
        }
        // Width 30 fits "ab" + "c" (30), but "cd" is an atomic 20-unit cluster so "cd" moves whole.
        assert_eq!(
            texts(&break_lines(&clustered, &frame(30))),
            vec!["ab", "cde"]
        );
    }

    #[test]
    fn honors_breaks_and_tabs() {
        let mut pieces = glyphs("a");
        pieces.push(Piece::Tab(None));
        pieces.extend(glyphs("b"));
        pieces.push(Piece::LineBreak(Some(FaceIndex::nth(3))));
        pieces.extend(glyphs("c"));
        pieces.push(Piece::PageBreak);
        let lines = break_lines(&pieces, &frame(100));
        assert_eq!(texts(&lines), vec!["a|b", "c"]);
        assert_eq!(lines[0].placed[1].advance, Length::from_units(15));
        assert_eq!(lines[0].placed[2].x, Length::from_units(25));
        assert_eq!(lines[1].end, LineEnd::PageBreak);
        assert_eq!(lines[0].end, LineEnd::Break(Some(FaceIndex::nth(3))));
        pieces.extend(glyphs("d"));
        assert_eq!(
            texts(&break_lines(&pieces, &frame(100))),
            vec!["a|b", "c", "d"]
        );
        assert_eq!(break_lines(&[], &frame(100)).len(), 1);
    }

    /// A frame whose first line is 50 units wide and the others 100, which puts `leading`
    /// page breaks before the first line: two words of 40 units with a space between them fit
    /// on another line but not on the first.
    fn narrow_first(leading: LeadingBreaks) -> Frame {
        let mut f = frame(100);
        f.first_width = Length::from_units(50);
        f.breaking.leading_breaks = leading;
        f
    }

    #[test]
    fn starts_the_first_line_after_leading_page_breaks_where_the_frame_says_so() {
        let (none, first, all) = (
            LeadingBreaks::None,
            LeadingBreaks::First,
            LeadingBreaks::All,
        );
        // (page breaks, leading breaks) and (lines, index of the first line). After the first
        // break only, the second break's line is the narrow first line, and the text takes the
        // other lines' width.
        let cases = [
            ((1, none), (2, 0)),
            ((1, first), (3, 1)),
            ((1, all), (3, 1)),
            ((2, none), (3, 0)),
            ((2, first), (3, 1)),
            ((3, first), (4, 1)),
            ((2, all), (4, 2)),
            ((0, all), (2, 0)),
            ((0, first), (2, 0)),
        ];
        for ((breaks, leading), expected) in cases {
            let mut pieces = vec![Piece::PageBreak; breaks];
            pieces.extend(glyphs("aaaa bbbb"));
            let lines = break_lines(&pieces, &narrow_first(leading));
            let found = (lines.len(), Line::first_index(&lines, leading));
            assert_eq!(found, expected, "{breaks} breaks, {leading:?}");
        }
    }

    #[test]
    fn keeps_the_first_line_at_the_start_after_text_or_without_text() {
        // A page break after text ends a line of the paragraph's first; the text after it
        // takes the other lines' width.
        let mut pieces = glyphs("c");
        pieces.push(Piece::PageBreak);
        pieces.extend(glyphs("aaaa bbbb"));
        let lines = break_lines(&pieces, &narrow_first(LeadingBreaks::All));
        assert_eq!(lines.len(), 2);
        assert_eq!(Line::first_index(&lines, LeadingBreaks::All), 0);
        // A paragraph of page breaks alone keeps its first line at the start.
        let only = [Piece::PageBreak, Piece::PageBreak];
        for leading in [LeadingBreaks::First, LeadingBreaks::All] {
            let lines = break_lines(&only, &narrow_first(leading));
            assert_eq!(Line::first_index(&lines, leading), 0);
        }
    }

    #[test]
    fn keeps_an_empty_line_after_a_column_break_that_ends_the_pieces() {
        let mut pieces = glyphs("a");
        pieces.push(Piece::ColumnBreak);
        let lines = break_lines(&pieces, &frame(100));
        assert_eq!(texts(&lines), vec!["a", ""]);
        assert_eq!(lines[0].end, LineEnd::ColumnBreak);
        // A page break at the end leaves no empty line.
        let mut pieces = glyphs("a");
        pieces.push(Piece::PageBreak);
        assert_eq!(break_lines(&pieces, &frame(100)).len(), 1);
    }

    #[test]
    fn gives_back_the_pieces_of_lines_with_their_breaks() {
        let mut pieces = glyphs("aaa bbb");
        pieces.push(Piece::LineBreak(Some(FaceIndex::nth(1))));
        pieces.extend(glyphs("ccc"));
        pieces.push(Piece::PageBreak);
        pieces.extend(glyphs("ddd"));
        let lines = break_lines(&pieces, &frame(100));
        assert_eq!(lines[0].end, LineEnd::Break(Some(FaceIndex::nth(1))));
        assert_eq!(lines[1].end, LineEnd::PageBreak);
        let again = Line::pieces(&lines);
        assert_eq!(again, pieces);
        // Broken again in a narrower frame, the explicit breaks stay.
        let narrow = break_lines(&again, &frame(40));
        assert_eq!(texts(&narrow), vec!["aaa ", "bbb", "ccc", "ddd"]);
        assert_eq!(narrow[1].end, LineEnd::Break(Some(FaceIndex::nth(1))));
        assert_eq!(narrow[2].end, LineEnd::PageBreak);
    }

    #[test]
    fn stretches_only_spaces_after_the_last_tab_and_the_first_glyph() {
        let line = |pieces: &[Piece]| break_lines(pieces, &frame(1000)).remove(0);
        assert_eq!(line(&glyphs("  a b")).first_stretched(), 2);
        assert_eq!(line(&glyphs("a b")).first_stretched(), 0);
        let mut pieces = glyphs("a b");
        pieces.push(Piece::Tab(None));
        pieces.extend(glyphs(" c d"));
        // "a b", the tab and the space after it keep their widths.
        assert_eq!(line(&pieces).first_stretched(), 5);
    }

    #[test]
    fn moves_a_tab_down_with_the_word_after_it() {
        let mut pieces = glyphs("aaaa");
        pieces.push(Piece::Tab(None));
        pieces.extend(glyphs("bbbbbb"));
        let lines = break_lines(&pieces, &frame(100));
        assert_eq!(texts(&lines), vec!["aaaa", "|bbbbbb"]);
        assert_eq!(lines[1].placed[0].advance, Length::from_units(25));
        assert_eq!(lines[1].placed[1].x, Length::from_units(25));
        // A leading tab followed by an overflowing word whose first glyph fits splits the word in
        // place after the tab (default stop 25 leaves room for 7 glyphs of width 10 in width 100).
        let mut alone = vec![Piece::Tab(None)];
        alone.extend(glyphs(&"c".repeat(12)));
        let lines = break_lines(&alone, &frame(100));
        assert_eq!(texts(&lines), vec!["|ccccccc", "ccccc"]);
    }

    #[test]
    fn splits_or_wraps_overflowing_content_after_a_lone_tab() {
        let stop = |position| TabStop {
            position: Length::from_units(position),
            kind: TabKind::Left,
            leader: None,
        };
        // Carried-over tab to 70 (30 left in width 100) followed by a 60-unit word: splits 3
        // glyphs after the tab on line 2 and wraps the rest to line 3 at x = 0.
        let mut f = frame(100);
        f.tabs = Tabs::new([stop(70)], Length::from_units(25), None);
        let mut carried_text = glyphs("aa");
        carried_text.push(Piece::Tab(None));
        carried_text.extend(glyphs("bbbbbb"));
        let lines = break_lines(&carried_text, &f);
        assert_eq!(
            (texts(&lines), lines[1].placed[1].x, lines[2].placed[0].x,),
            (
                vec!["aa".to_owned(), "|bbb".to_owned(), "bbb".to_owned()],
                Length::from_units(70),
                Length::ZERO,
            ),
        );

        // Carried-over tab to 95 (5 left < glyph width 10): tab stays alone on line 2 and the
        // whole word wraps to line 3 at x = 0.
        f.tabs = Tabs::new([stop(95)], Length::from_units(25), None);
        let lines = break_lines(&carried_text, &f);
        assert_eq!(
            (texts(&lines), lines[2].placed[0].x),
            (
                vec!["aa".to_owned(), "|".to_owned(), "bbbbbb".to_owned()],
                Length::ZERO,
            ),
        );

        // Carried-over tab to 70 followed by a 60-unit indivisible inline object: object cannot
        // fit in the remaining 30 units, so the tab stays alone on line 2 and the object starts
        // line 3 at x = 0.
        f.tabs = Tabs::new([stop(70)], Length::from_units(25), None);
        let obj = Piece::Object {
            width: Length::from_units(60),
            height: Length::from_units(20),
            raised: Length::ZERO,
            picture: None,
            drawing: None,
            underlined: false,
            run_face: None,
            joins_before: false,
            label: false,
        };
        let carried_obj = vec![obj, Piece::Tab(None), obj];
        let lines = break_lines(&carried_obj, &f);
        assert_eq!(
            (
                lines.len(),
                lines[0].placed.len(),
                lines[1].placed.len(),
                matches!(lines[1].placed[0].piece, Piece::Tab(_)),
                lines[2].placed[0].x,
            ),
            (3, 1, 1, true, Length::ZERO),
        );
    }

    #[test]
    fn starts_a_new_line_with_a_tab_whose_default_stop_lies_past_the_end() {
        // Default stops every 25 units in a line of 60: after "aa" the tabs go to 25 and 50,
        // and the third one, whose stop at 75 lies past the end, starts the next line. The
        // space after it follows it there.
        let mut pieces = glyphs("aa");
        pieces.extend([Piece::Tab(None); 3]);
        pieces.extend(glyphs(" bb"));
        let lines = break_lines(&pieces, &frame(60));
        assert_eq!(texts(&lines), vec!["aa||", "| bb"]);
        assert_eq!(lines[1].placed[2].x, Length::from_units(35));
        // A stop at the end itself still holds the tab.
        let mut pieces = glyphs("a");
        pieces.extend([Piece::Tab(None); 2]);
        let lines = break_lines(&pieces, &frame(50));
        assert_eq!(texts(&lines), vec!["a||"]);
        // Spaces may run past the end, but a tab after them starts the next line.
        let mut pieces = glyphs("aaaa      ");
        pieces.push(Piece::Tab(None));
        let lines = break_lines(&pieces, &frame(60));
        assert_eq!(texts(&lines), vec!["aaaa      ", "|"]);
    }

    #[test]
    fn aligns_text_at_right_center_and_decimal_stops() {
        let stop = |position, kind| TabStop {
            position: Length::from_units(position),
            kind,
            leader: Some('.'),
        };
        let mut f = frame(500);
        let mut run = |kind, text: &str| {
            f.tabs = Tabs::new([stop(200, kind)], Length::from_units(25), None);
            let mut pieces = glyphs("a");
            pieces.push(Piece::Tab(None));
            pieces.extend(glyphs(text));
            let lines = break_lines(&pieces, &f);
            (
                lines[0].placed[1].advance.units(),
                lines[0].placed[1].leader,
            )
        };
        assert_eq!(run(TabKind::Right, "bcd "), (160, Some('.')));
        assert_eq!(run(TabKind::Center, "bcd"), (175, Some('.')));
        assert_eq!(run(TabKind::Decimal, "12.5"), (170, Some('.')));
        assert_eq!(run(TabKind::Decimal, "125"), (160, Some('.')));
        assert_eq!(run(TabKind::Right, &"x".repeat(30)), (0, Some('.')));
    }

    #[test]
    fn ends_text_after_a_center_or_decimal_stop_at_the_line_end_where_the_quirk_says() {
        let (past, ends) = (
            AlignedTabOverrun::RunsPast,
            AlignedTabOverrun::EndsAtAreaEnd,
        );
        // Centered on the stop, the text would end at 105, past the line's end at 100.
        assert!(aligned_tab(TabKind::Center, 80, "bcdef", past, 0).0 > 1);
        assert_eq!(
            aligned_tab(TabKind::Center, 80, "bcdef", ends, 0),
            (1, Some(40))
        );
        // With its point at the stop, the text would end at 120.
        assert!(aligned_tab(TabKind::Decimal, 80, "12.345", past, 0).0 > 1);
        assert_eq!(
            aligned_tab(TabKind::Decimal, 80, "12.345", ends, 0),
            (1, Some(30))
        );
        // Text that ends inside the line keeps its place at the stop.
        assert_eq!(
            aligned_tab(TabKind::Center, 80, "bc", ends, 0),
            (1, Some(60))
        );
    }

    #[test]
    fn ends_text_after_a_stop_past_the_line_end_at_the_line_end_where_the_quirk_says() {
        let ends = AlignedTabOverrun::EndsAtAreaEnd;
        assert_eq!(
            aligned_tab(TabKind::Center, 120, "bc", ends, 0),
            (1, Some(70))
        );
        assert_eq!(
            aligned_tab(TabKind::Right, 120, "bc", ends, 0),
            (1, Some(70))
        );
    }

    #[test]
    fn wraps_only_the_last_trailing_tab_with_a_word_that_does_not_fit() {
        let stop = |position, kind| TabStop {
            position: Length::from_units(position),
            kind,
            leader: None,
        };
        // Line width 100, default stops every 50, center stop at 40 and right stop at 80.
        let mut f = frame(100);
        f.tabs = Tabs::new(
            [stop(40, TabKind::Center), stop(80, TabKind::Right)],
            Length::from_units(50),
            None,
        );
        // Tabs-only line: Tab1(40), Tab2(80), Tab3(100=end) before "ab" -> only Tab3 wraps to
        // line 2, centering "ab" (width 20) on 40 so "ab" starts at 30.
        let mut pieces = vec![Piece::Tab(None), Piece::Tab(None), Piece::Tab(None)];
        pieces.extend(glyphs("ab"));
        let lines = break_lines(&pieces, &f);
        assert_eq!(
            (lines.len(), lines[0].placed.len(), lines[1].placed[1].x),
            (2, 2, Length::from_units(30)),
        );

        // Mixed line with two left stops (80, then default 100=end): "a" + Tab1(80) + Tab2(100)
        // before "bc" -> only Tab2 wraps, placing "bc" at 80 (not 100).
        let mut f2 = frame(100);
        f2.tabs = Tabs::new([stop(80, TabKind::Left)], Length::from_units(20), None);
        let mut pieces2 = glyphs("a");
        pieces2.push(Piece::Tab(None));
        pieces2.push(Piece::Tab(None));
        pieces2.extend(glyphs("bc"));
        let lines2 = break_lines(&pieces2, &f2);
        assert_eq!(
            (lines2.len(), lines2[0].placed.len(), lines2[1].placed[1].x),
            (2, 2, Length::from_units(80)),
        );

        // Single tab alone on a line stays on line 1 so line 1 is not emptied.
        let mut f3 = frame(100);
        f3.tabs = Tabs::new([stop(100, TabKind::Left)], Length::from_units(50), None);
        let mut pieces3 = vec![Piece::Tab(None)];
        pieces3.extend(glyphs("ab"));
        let lines3 = break_lines(&pieces3, &f3);
        assert_eq!(
            (lines3.len(), lines3[0].placed.len(), lines3[1].placed[0].x),
            (2, 1, Length::ZERO),
        );
    }

    #[test]
    fn takes_the_text_area_end_as_the_limit_of_a_stop_beside_a_right_indent() {
        let ends = AlignedTabOverrun::EndsAtAreaEnd;
        // Beside a right indent of 20, the limit after a stop before the line's end at 80 is
        // that end; after a stop between it and the text area's end at 100, it is the area's
        // end; and after a stop past the area, it is the line's end again.
        assert_eq!(
            aligned_tab(TabKind::Center, 70, "bcd", ends, 20),
            (1, Some(40))
        );
        assert_eq!(
            aligned_tab(TabKind::Center, 90, "bcd", ends, 20),
            (1, Some(60))
        );
        assert_eq!(
            aligned_tab(TabKind::Center, 90, "bcdefgh", ends, 20),
            (1, Some(20))
        );
        assert_eq!(
            aligned_tab(TabKind::Center, 120, "bc", ends, 20),
            (1, Some(50))
        );
        // Text wider than the area after the tab's start goes to the next line with the tab.
        assert!(aligned_tab(TabKind::Center, 90, "bcdefghijk", ends, 20).0 > 1);
    }

    #[test]
    fn keeps_text_after_a_stop_past_the_line_end_at_the_stop_where_the_mode_says() {
        let older = (AlignedTabOverrun::EndsAtAreaEnd, false);
        // A center stop past the line's end keeps its text centered on the stop, on the line.
        assert_eq!(
            aligned_tab_in(TabKind::Center, 120, "bcde", older, 0),
            (1, Some(90))
        );
        // So does a stop exactly at the line's end, and a right stop past it.
        assert_eq!(
            aligned_tab_in(TabKind::Center, 100, "bcdefg", older, 0),
            (1, Some(60))
        );
        assert_eq!(
            aligned_tab_in(TabKind::Right, 130, "bc", older, 0),
            (1, Some(100))
        );
        // A stop before the line's end still ends its text at the line's end.
        assert_eq!(
            aligned_tab_in(TabKind::Center, 80, "bcdef", older, 0),
            (1, Some(40))
        );
    }

    /// The number of lines of a line of 100 less `indent` in a text area of 100 that holds `a`,
    /// a tab to one stop of `kind` at `position` and `text`, and the tab's advance.
    fn aligned_tab(
        kind: TabKind,
        position: i64,
        text: &str,
        overrun: AlignedTabOverrun,
        indent: i64,
    ) -> (usize, Option<i64>) {
        aligned_tab_in(kind, position, text, (overrun, true), indent)
    }

    /// As [`aligned_tab`], with the frame's `limits_past_end` beside the quirk.
    fn aligned_tab_in(
        kind: TabKind,
        position: i64,
        text: &str,
        (overrun, limits_past_end): (AlignedTabOverrun, bool),
        indent: i64,
    ) -> (usize, Option<i64>) {
        let mut f = frame(100 - indent);
        f.area_width = Length::from_units(100);
        f.breaking.ends_aligned_text = overrun == AlignedTabOverrun::EndsAtAreaEnd;
        f.limits_past_end = limits_past_end;
        let stop = TabStop {
            position: Length::from_units(position),
            kind,
            leader: None,
        };
        f.tabs = Tabs::new([stop], Length::from_units(25), None);
        let mut pieces = glyphs("a");
        pieces.push(Piece::Tab(None));
        pieces.extend(glyphs(text));
        let lines = break_lines(&pieces, &f);
        let tab = lines
            .first()
            .and_then(|line| line.placed.get(1))
            .map(|placed| placed.advance.units());
        (lines.len(), tab)
    }

    #[test]
    fn runs_on_to_a_right_stop_past_the_line_end() {
        let stop = |kind| TabStop {
            position: Length::from_units(120),
            kind,
            leader: None,
        };
        let line = |kind, after: &str| {
            // The text starts 10 after the column edge, so the line ends at 110.
            let mut f = frame(100);
            f.first_start = Length::from_units(10);
            f.tabs = Tabs::new([stop(kind)], Length::from_units(25), None);
            let mut pieces = glyphs("aaaa");
            pieces.push(Piece::Tab(None));
            pieces.extend(glyphs(after));
            texts(&break_lines(&pieces, &f))
        };
        assert_eq!(line(TabKind::Right, "bb"), ["aaaa|bb"]);
        // The room ends at the stop.
        assert_eq!(
            line(TabKind::Right, "bb cccccccc"),
            ["aaaa|bb ", "cccccccc"]
        );
        // Text after a left stop starts at the stop, so it cannot fit before it.
        assert_ne!(line(TabKind::Left, "bb"), ["aaaa|bb"]);
    }

    #[test]
    fn empty_paragraph_has_one_line() {
        let lines = break_lines(&[], &frame(100));
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].width(), Length::ZERO);
        assert!(!is_space(&Piece::LineBreak(None)));
    }

    #[test]
    fn an_object_wider_than_the_line_ends_its_paragraph_on_that_line() {
        let wide = Piece::Object {
            width: Length::from_units(150),
            height: Length::from_units(50),
            raised: Length::ZERO,
            picture: None,
            drawing: None,
            underlined: false,
            run_face: None,
            joins_before: false,
            label: false,
        };
        assert_eq!(texts(&break_lines(&[wide], &frame(100))), ["|"]);
        // Text after it goes to the next line, and an overlong word still breaks inside.
        let mut pieces = vec![wide];
        pieces.extend(glyphs("aa"));
        assert_eq!(texts(&break_lines(&pieces, &frame(100))), ["|", "aa"]);
        assert_eq!(
            texts(&break_lines(&glyphs("abcdefghijkl"), &frame(100))),
            ["abcdefghij", "kl"]
        );
    }

    #[test]
    fn punctuation_shrinks_up_to_r_times_the_stretch_per_gap_of_the_shorter_line() {
        let compression = super::Compression {
            ratio: 32,
            marks: super::BlankMarks::All,
            trailing_trim: super::TrailingTrim::None,
            cap: super::ShrinkCap::EachHalf,
        };
        let u = Length::from_units;
        let halves = |count| super::Halves {
            count,
            em: u(1_000),
            total_em: u(1_000 * i64::try_from(count).unwrap_or(0)),
        };
        // A line of 21 characters with 10 blank halves that ends with an ideograph: at 0.940 em
        // the shorter line leaves 0.060 em over 19 gaps, and the line may run 1.010 em past;
        // at 0.945 em only 0.926 em.
        assert_eq!(compression.over(halves(10), (u(60), 19)), u(1_010));
        assert_eq!(compression.over(halves(10), (u(55), 19)), u(926));
        // With a closing mark at the end, its blank half counts as an eleventh: 0.1 em of room
        // gives 1.852 em.
        assert_eq!(compression.over(halves(11), (u(100), 19)), u(1_852));
        // A half shrinks by its own width at most.
        assert_eq!(compression.over(halves(1), (u(900), 2)), u(500));
        assert_eq!(compression.over(halves(10), (u(60), 0)), Length::ZERO);
    }

    #[test]
    fn under_the_line_cap_the_halves_give_up_their_whole_width_with_no_ratio_rule() {
        let u = Length::from_units;
        let halves = |count| super::Halves {
            count,
            em: u(1_000),
            total_em: u(1_000 * i64::try_from(count).unwrap_or(0)),
        };
        let capped = |cap| super::Compression {
            ratio: 32,
            marks: super::BlankMarks::All,
            trailing_trim: super::TrailingTrim::None,
            cap,
        };
        // Three halves of half an em each give up 1,500 in all, with room or without.
        let roomy = (u(900), 2);
        let tight = (u(10), 19);
        assert_eq!(
            capped(super::ShrinkCap::EachHalf).over(halves(3), roomy),
            u(1_500)
        );
        assert_eq!(
            capped(super::ShrinkCap::EachHalf).over(halves(3), tight),
            u(50)
        );
        for room in [roomy, tight, (u(0), 0)] {
            assert_eq!(
                capped(super::ShrinkCap::Line).over(halves(3), room),
                u(1_500)
            );
        }
        assert_eq!(capped(super::ShrinkCap::Line).over(halves(0), roomy), u(0));
    }

    #[test]
    fn auto_space_shrinks_by_half_and_scales_with_elasticity() {
        let u = Length::from_units;
        let each_half = |ratio| super::Compression {
            ratio,
            marks: super::BlankMarks::All,
            trailing_trim: super::TrailingTrim::None,
            cap: super::ShrinkCap::EachHalf,
        };
        let cases = [
            // Mode 15 non-justified (`ratio == 0`) compresses nothing.
            (each_half(0), 0, (600, 600, 2), (1_000, 10), 0),
            // Short line with 1 half + 7/6 autoSpace (10 gaps => 4 non-auto gaps):
            // D = 1800 + 4*1200/64 = 1875; 1200 * 1650 / 1875 = 1056.
            (each_half(32), 1, (2_100, 1_800, 6), (1_200, 10), 1_056),
            // P1/P2 (4 halves + 1 autoSpace, 23 gaps => 22 non-auto gaps):
            // D = 300 + 22*1200/64 = 712.5; room = 254 => 909 (< 946, wraps); room = 304 => 1088 (>= 896, fits).
            (each_half(32), 4, (300, 300, 1), (254, 23), 909),
            (each_half(32), 4, (300, 300, 1), (304, 23), 1_088),
            // Saturation: 1 half (600) + 1 autoSpace (150) = 750.
            (each_half(32), 1, (300, 300, 1), (500, 9), 750),
            // E4 (1 half + 1 autoSpace, 25 gaps => 24 non-auto gaps): D = 300 + 450 = 750 == cap => 454.
            (each_half(32), 1, (300, 300, 1), (454, 25), 454),
            // P4 (0 halves + 2 autoSpace, 24 gaps => 22 non-auto gaps): D = 600 + 412.5 = 1012.5; 904*300/1012.5 = 267.
            (each_half(32), 0, (600, 600, 2), (904, 24), 267),
            // Long line F2 (2 halves + 2 autoSpace, 36 gaps => 34 non-auto gaps):
            // D = 600 + 34*1200/64 = 1237.5; room = 524 => 635 (< 676); room = 544 => 659 (>= 656).
            (each_half(32), 2, (600, 600, 2), (524, 36), 635),
            (each_half(32), 2, (600, 600, 2), (544, 36), 659),
            // Mode 14 (`ShrinkCap::Line`) allows full `punct_cap + auto_cap` (600 + 300 = 900).
            (
                super::Compression {
                    cap: super::ShrinkCap::Line,
                    ..each_half(0)
                },
                1,
                (600, 600, 2),
                (100, 10),
                900,
            ),
            // Mode 14 with zero punctuation marks still allows `auto_cap` (600 / 2 = 300).
            (
                super::Compression {
                    cap: super::ShrinkCap::Line,
                    ..each_half(0)
                },
                0,
                (600, 600, 2),
                (0, 0),
                300,
            ),
        ];
        for (compression, half_count, (auto_long, auto_short, auto_short_n), (room, gaps), want) in
            cases
        {
            let halves = super::Halves {
                count: half_count,
                em: if half_count > 0 { u(1_200) } else { u(0) },
                total_em: u(1_200 * i64::try_from(half_count).unwrap_or(0)),
            };
            assert_eq!(
                compression.over_with_auto(
                    halves,
                    (
                        u(auto_long),
                        auto_short_n,
                        u(auto_short),
                        auto_short_n,
                        u(1_200),
                    ),
                    super::LineStretch {
                        room: u(room),
                        gaps,
                        has_spaces: false,
                        space_cap: Length::ZERO,
                        cjk_gaps: gaps,
                    },
                ),
                u(want),
            );
        }
        // When `has_spaces` is true with no East Asian full-width gaps (`cjk_gaps == 0`), `gaps`
        // counts plain spaces rather than full-width gaps, keeping the `room * 2` Phase-2 guard.
        assert_eq!(
            each_half(32).over_with_auto(
                super::Halves {
                    count: 2,
                    em: u(1_200),
                    total_em: u(2_400),
                },
                (u(600), 2, u(600), 2, u(1_200)),
                super::LineStretch {
                    room: u(250),
                    gaps: 2,
                    has_spaces: true,
                    space_cap: Length::ZERO,
                    cjk_gaps: 0,
                },
            ),
            u(500),
        );
        // Mixed-size marks cap at the sum of their own blank halves (`(1600 + 800) / 2 = 1200`),
        // not `count * max(em) / 2 = 1600`.
        assert_eq!(
            each_half(32).over(
                super::Halves {
                    count: 2,
                    em: u(1_600),
                    total_em: u(2_400),
                },
                (u(500), 14),
            ),
            u(1_200),
        );
    }

    #[test]
    fn word_auto_space_includes_trailing_gap_only_under_each_half() {
        let u = Length::from_units;
        let glyph = |ch, adv, auto| {
            Piece::Glyph(Glyph {
                advance: u(adv + auto),
                trailing_auto_space: u(auto),
                ..Glyph::plain(FaceIndex::nth(0), ch)
            })
        };
        let word = [glyph('1', 700, 0), glyph('2', 700, 300)];
        assert_eq!(
            super::word_auto_space(&word, super::ShrinkCap::Line),
            (u(0), 0)
        );
        assert_eq!(
            super::word_auto_space(&word, super::ShrinkCap::EachHalf),
            (u(300), 1)
        );
    }

    #[test]
    fn line_cap_reach_strips_trailing_auto_space() {
        let u = Length::from_units;
        let glyph = |ch, adv, auto| {
            Piece::Glyph(Glyph {
                advance: u(adv + auto),
                trailing_auto_space: u(auto),
                ..Glyph::plain(FaceIndex::nth(0), ch)
            })
        };
        // A single full-width character carrying trailing autoSpace reaches half its own em, not
        // half of (em + autoSpace).
        let single_cjk = [glyph('永', 1_200, 300)];
        assert_eq!(
            super::ShrinkCap::Line.reach(&single_cjk, u(1_200), None, false),
            Some(u(600))
        );
        // A multi-character digit word carrying trailing autoSpace before CJK excludes that
        // trailing autoSpace from its width when computing `width - lead`.
        let digits = [
            glyph('1', 700, 0),
            glyph('2', 700, 0),
            glyph('.', 300, 0),
            glyph('3', 700, 300),
        ];
        assert_eq!(
            super::ShrinkCap::Line.reach(&digits, u(1_200), None, false),
            Some(u(1_700))
        );
        // Before a hanging mark (`keep_trailing_spaces = true`), internal spaces count in reach.
        let before_hang = [
            glyph('行', 1_200, 0),
            glyph(' ', 600, 0),
            glyph(' ', 600, 0),
        ];
        assert_eq!(
            super::ShrinkCap::Line.reach(&before_hang, u(1_200), Some(u(600)), true),
            Some(u(1_800))
        );
    }

    #[test]
    fn line_cap_zero_comma_auto_space_keeps_single_digit_up_to_half_line_em() {
        let u = Length::from_units;
        let glyph = |ch, adv, auto| {
            Piece::Glyph(Glyph {
                advance: u(adv + auto),
                trailing_auto_space: u(auto),
                ..Glyph::plain(FaceIndex::nth(0), ch)
            })
        };
        // 5 full-width glyphs (1200 each) + 5 digits (600 each) + 9 autoSpace gaps (300 each,
        // auto_cap = 1350): natural width is 11700; reach('1') = line_em / 2 = 600.
        let pieces = vec![
            glyph('永', 1_200, 300),
            glyph('1', 600, 300),
            glyph('永', 1_200, 300),
            glyph('2', 600, 300),
            glyph('永', 1_200, 300),
            glyph('3', 600, 300),
            glyph('永', 1_200, 300),
            glyph('4', 600, 300),
            glyph('永', 1_200, 300),
            glyph('1', 600, 0),
        ];
        // At 11100 (over 600 == line_em/2) the single digit stays.
        let kept = super::break_lines(&pieces, &line_cap_frame(11_100));
        assert_eq!(kept.len(), 1);
        // At 11099 (over 601 > line_em/2) the single digit wraps even though auto_cap is 1350.
        let wrapped = super::break_lines(&pieces, &line_cap_frame(11_099));
        assert_eq!(wrapped.len(), 2);
    }

    #[test]
    fn korean_runs_do_not_contribute_punctuation_halves_or_auto_space_shrink() {
        use crate::props::{EastAsianLanguage, EastAsianScript};
        let u = Length::from_units;
        let tagged = |ch, adv, auto, lang| {
            Piece::Glyph(Glyph {
                advance: u(adv + auto),
                trailing_auto_space: u(auto),
                east_asian_language: lang,
                ..Glyph::plain(FaceIndex::nth(0), ch)
            })
        };
        let ko = Some(EastAsianLanguage::Script(EastAsianScript::Korean));
        let cn = Some(EastAsianLanguage::Script(EastAsianScript::Simplified));
        let ko_pieces = [tagged('、', 1_200, 0, ko), tagged('가', 1_200, 300, ko)];
        let cn_pieces = [tagged('、', 1_200, 0, cn), tagged('永', 1_200, 300, cn)];
        assert_eq!(
            super::Halves::of(&ko_pieces, super::BlankMarks::All).count,
            0
        );
        assert_eq!(
            super::Halves::of(&cn_pieces, super::BlankMarks::All).count,
            1
        );
        assert_eq!(
            super::word_auto_space(&[ko_pieces[1], ko_pieces[0]], super::ShrinkCap::Line),
            (u(0), 0)
        );
        assert_eq!(
            super::word_auto_space(&[cn_pieces[1], cn_pieces[0]], super::ShrinkCap::Line),
            (u(300), 1)
        );
    }

    #[test]
    fn under_the_line_cap_a_last_word_of_digits_takes_the_whole_halves_and_starts_a_digit_in() {
        // Each case: the text, the advance of its digits, the widest frame at which the last
        // ideograph wraps, and the line it keeps one unit wider and that it keeps there.
        let cases: [(&str, i64, i64, &str, &str); 5] = [
            // Eight characters and four digits of 5 are 100; two halves give 10 for the digits.
            (
                "永、永永永、永永8888永",
                5,
                89,
                "永、永永永、永永8888",
                "永、永永永、永永",
            ),
            // Eight halves give 40, but the four digits of 20 start at least one digit, 5, before
            // the width: the line runs past it by at most 15.
            (
                "永、永、永、永、永、永、永、永、8888永",
                5,
                164,
                "永、永、永、永、永、永、永、永、8888",
                "永、永、永、永、永、永、永、永、",
            ),
            // Digits of 7, wider than half an em: the four of 28 start at least 7 before the
            // width, so the line of 188 runs past it by at most 21.
            (
                "永、永、永、永、永、永、永、永、8888永",
                7,
                166,
                "永、永、永、永、永、永、永、永、8888",
                "永、永、永、永、永、永、永、永、",
            ),
            // A last word of one such digit still runs past the width by half an em, 5.
            (
                "永、永永永、永永8永",
                7,
                81,
                "永、永永永、永永8",
                "永、永永永、永永",
            ),
            // An opening mark that starts the line gives up nothing, so a line one unit short
            // wraps its last ideograph.
            (
                "「永永永永永永永永永永",
                10,
                99,
                "「永永永永永永永永永",
                "「永永永永永永永永",
            ),
        ];
        for (text, digit, wraps, kept, wrapped) in cases {
            let pieces = with_digits(text, digit);
            let first = |width| texts(&break_lines(&pieces, &line_cap_frame(width)))[0].clone();
            assert_eq!(first(wraps + 1), kept, "{text} at {}", wraps + 1);
            assert_eq!(first(wraps), wrapped, "{text} at {wraps}");
        }
    }

    #[test]
    fn under_the_line_cap_a_lone_mark_that_its_script_hangs_stays_while_it_starts_in_the_line() {
        let frame = line_cap_frame;
        let in_language = |text: &str, language| -> Vec<Piece> {
            glyphs(text)
                .into_iter()
                .map(|piece| match piece {
                    Piece::Glyph(mut g) => {
                        g.east_asian_language = language;
                        Piece::Glyph(g)
                    }
                    other => other,
                })
                .collect()
        };
        let simplified = Some(crate::props::EastAsianLanguage::Script(
            crate::props::EastAsianScript::Simplified,
        ));
        // Without kinsoku the last comma is a word of its own. In Simplified Chinese it stays
        // while it starts within the line: the line of 90 runs past 80 by the two inner halves.
        let marks = in_language("永、永永永、永永、永", simplified);
        assert_eq!(
            texts(&break_lines(&marks, &frame(80))),
            ["永、永永永、永永、", "永"]
        );
        assert_eq!(
            texts(&break_lines(&marks, &frame(79))),
            ["永、永永永、永永", "、永"]
        );
        // A run with no East Asian language hangs no mark: the comma, as an ideograph, takes
        // half its em.
        let none = in_language("永、永永永、永永、永", None);
        assert_eq!(
            texts(&break_lines(&none, &frame(85))),
            ["永、永永永、永永、", "永"]
        );
        assert_eq!(
            texts(&break_lines(&none, &frame(84))),
            ["永、永永永、永永", "、永"]
        );
    }

    #[test]
    fn under_the_line_cap_an_opening_mark_that_ends_the_line_gives_up_nothing() {
        let frame = line_cap_frame;
        // Without kinsoku the bracket is a word of its own, and its blank half gives nothing at
        // the end of the line.
        let alone = glyphs("永永永永永永永永「永");
        assert_eq!(
            texts(&break_lines(&alone, &frame(89))),
            ["永永永永永永永永", "「永"]
        );
        // An inner comma still gives its half for it.
        let comma = glyphs("永、永永永永永永「永");
        assert_eq!(
            texts(&break_lines(&comma, &frame(85))),
            ["永、永永永永永永「", "永"]
        );
        assert_eq!(
            texts(&break_lines(&comma, &frame(84))),
            ["永、永永永永永永", "「永"]
        );
    }

    #[test]
    fn a_stop_with_no_blank_half_gives_up_nothing_where_a_bracket_still_does() {
        let frame = line_cap_frame;
        let absent = |text: &str| -> Vec<Piece> {
            glyphs(text)
                .into_iter()
                .map(|piece| match piece {
                    Piece::Glyph(mut g) if super::stop_mark(g.ch) => {
                        g.punctuation_half = crate::text::PunctuationHalf::Absent;
                        Piece::Glyph(g)
                    }
                    other => other,
                })
                .collect()
        };
        // Two commas without their halves give the ninth ideograph no room on a line of 89.
        let commas = absent("永、永永永、永永永永");
        assert_eq!(
            texts(&break_lines(&commas, &frame(89))),
            ["永、永永永、永永", "永永"]
        );
        // A pair of brackets keeps its two halves, which take the tenth ideograph half an em,
        // 5, past the width.
        let brackets = absent("永「永永」永永永永永永");
        assert_eq!(
            texts(&break_lines(&brackets, &frame(95))),
            ["永「永永」永永永永永", "永"]
        );
        assert_eq!(
            texts(&break_lines(&brackets, &frame(94))),
            ["永「永永」永永永永", "永永"]
        );
        assert!(super::stop_mark('，') && !super::stop_mark('」'));
    }

    #[test]
    fn under_the_line_cap_a_line_takes_a_character_for_half_an_em_and_no_trailing_half() {
        let frame = |width, cap| Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::FREE),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks: super::BlankMarks::All,
                trailing_trim: super::TrailingTrim::None,
                cap,
            }),
            ..frame(width)
        };
        // The eighth character needs 9: three halves give 15 of their own, but half an em is 5.
        let inner = glyphs("永、永、永、永永永");
        assert_eq!(
            texts(&break_lines(&inner, &frame(71, super::ShrinkCap::Line))),
            ["永、永、永、永", "永永"]
        );
        assert_eq!(
            texts(&break_lines(&inner, &frame(76, super::ShrinkCap::Line))),
            ["永、永、永、永永", "永"]
        );
        // A closing mark that ends the line and does not trim adds no half of its own.
        let trailing = glyphs("永永永永永永永永永、永");
        assert_eq!(
            texts(&break_lines(
                &trailing,
                &frame(98, super::ShrinkCap::EachHalf)
            )),
            ["永永永永永永永永永、", "永"]
        );
        assert_eq!(
            texts(&break_lines(&trailing, &frame(98, super::ShrinkCap::Line))),
            ["永永永永永永永永永", "、永"]
        );
    }

    #[test]
    fn opening_mark_at_line_start_gives_up_nothing_under_each_half() {
        let f = |width| Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::FREE),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks: super::BlankMarks::All,
                trailing_trim: super::TrailingTrim::None,
                cap: super::ShrinkCap::EachHalf,
            }),
            ..frame(width)
        };
        // Leading opening mark (and after leading ASCII spaces) gives up nothing in mode 15+.
        let leading = glyphs("「永永永永永永永永永");
        assert_eq!(
            texts(&break_lines(&leading, &f(99))),
            ["「永永永永永永永永", "永"]
        );
        let after_spaces = glyphs("  「永永永永永永永");
        assert_eq!(
            texts(&break_lines(&after_spaces, &f(99))),
            ["  「永永永永永永", "永"]
        );
        // After an ideographic space (U+3000) or inside the line, the opening mark compresses.
        let after_ideo = glyphs("\u{3000}「永永永永永永永永");
        assert_eq!(
            texts(&break_lines(&after_ideo, &f(99))),
            ["\u{3000}「永永永永永永永永"]
        );
        let inner = glyphs("永永「永永永永永永永");
        assert_eq!(
            texts(&break_lines(&inner, &f(99))),
            ["永永「永永永永永永永"]
        );
    }

    #[test]
    fn under_the_line_cap_a_traditional_centered_mark_gives_its_half_at_the_paragraphs_end_only() {
        let frame = traditional_line_cap_frame;
        // Two inner commas give 10. The full stop that ends the paragraph gives its half, 5, and
        // the last word of 20 reaches 15 past the width: the first line of 120 fits in 105.
        let last = glyphs("永永、永永永、永永永永。");
        assert_eq!(
            texts(&break_lines(&last, &frame(105))),
            ["永永、永永永、永永永永。"]
        );
        assert_eq!(
            texts(&break_lines(&last, &frame(104))),
            ["永永、永永永、永永永", "永。"]
        );
        // Inside the paragraph, the full stop gives nothing: the line takes only the commas' 10.
        let inside = glyphs("永永、永永永、永永永永。永");
        assert_eq!(
            texts(&break_lines(&inside, &frame(110))),
            ["永永、永永永、永永永永。", "永"]
        );
        assert_eq!(
            texts(&break_lines(&inside, &frame(109))),
            ["永永、永永永、永永永", "永。永"]
        );
    }

    #[test]
    fn under_the_line_cap_a_traditional_centered_mark_that_ends_a_paragraph_does_not_hang() {
        // Where the paragraph may hang a mark, the full stop that ends it gives nothing, and it
        // does not hang: the line keeps it on the two commas' 10 alone, or wraps its word.
        let last = glyphs("永永、永永永、永永永永。");
        assert_eq!(
            texts(&break_lines(&last, &hanging_traditional_frame(110))),
            ["永永、永永永、永永永永。"]
        );
        let lines = break_lines(&last, &hanging_traditional_frame(109));
        assert_eq!(texts(&lines), ["永永、永永永、永永永", "永。"]);
        assert!(lines.iter().all(|line| !line.hung));
    }

    fn hanging_traditional_frame(width: i64) -> Frame {
        Frame {
            overflow_punct: super::OverflowPunct::Hang,
            ..traditional_line_cap_frame(width)
        }
    }

    #[test]
    fn inside_the_paragraph_a_traditional_centered_mark_hangs_only_past_what_the_marks_can_give() {
        // A line of twelve with one comma. Inside the paragraph, the full stop stays within the
        // line while the comma's half and its own quarters, 10 in all, can take the overrun, and
        // hangs past that where the pieces before it fit, up to 15; past that, its word wraps.
        let inside = glyphs("永永、永永永永永永永永。永");
        let first = |width| {
            let lines = break_lines(&inside, &hanging_traditional_frame(width));
            texts(&lines)
                .into_iter()
                .zip(lines.iter().map(|line| line.hung))
                .next()
        };
        let line = "永永、永永永永永永永永。".to_owned();
        assert_eq!(first(110), Some((line.clone(), false)));
        assert_eq!(first(109), Some((line.clone(), true)));
        assert_eq!(first(105), Some((line, true)));
        assert_eq!(first(104), Some(("永永、永永永永永永永".to_owned(), false)));
    }

    #[test]
    fn each_half_traditional_centered_mark_adds_quarter_and_requires_natural_prefix_to_hang() {
        let mk = |width, overflow_punct| Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::of(
                crate::props::EastAsianScript::Traditional,
            )),
            punctuation: Some(super::Compression {
                ratio: 2,
                marks: super::BlankMarks::Traditional,
                trailing_trim: super::TrailingTrim::None,
                cap: super::ShrinkCap::EachHalf,
            }),
            overflow_punct,
            ..frame(width)
        };
        let first = |pieces: &[Piece], width, op| {
            let lines = break_lines(pieces, &mk(width, op));
            texts(&lines)
                .into_iter()
                .zip(lines.iter().map(|line| line.hung))
                .next()
        };
        // 10 glyphs (100, 9 gaps) before "永，" (20 -> 120); 1 inner mark "、" + trailing "，"
        // gives punct_cap 10. With ratio 2 at width 113 (room 13, overrun 7): over_with_auto =
        // floor(13 * 4 / 9) = 5 (< 7), + right quarter 2 = 7 <= 10 (fits with hung=false under
        // Hang, wraps under Off). At width 109 (overrun 11 > cap 10, prefix "永" 110 > 109):
        // wraps rather than hanging "，". Without inner marks at width 110 (prefix "永" fits
        // naturally at 110): hangs "，".
        let with_mark = glyphs("永、永永永永永永永永永，永");
        let no_mark = glyphs("永永永永永永永永永永永，永");
        assert_eq!(
            (
                first(&with_mark, 113, super::OverflowPunct::Hang),
                first(&with_mark, 113, super::OverflowPunct::Off),
                first(&with_mark, 109, super::OverflowPunct::Hang),
                first(&no_mark, 110, super::OverflowPunct::Hang),
            ),
            (
                Some(("永、永永永永永永永永永，".to_owned(), false)),
                Some(("永、永永永永永永永永".to_owned(), false)),
                Some(("永、永永永永永永永永".to_owned(), false)),
                Some(("永永永永永永永永永永永，".to_owned(), true)),
            )
        );
    }

    #[test]
    fn dash_break_hyphen_and_en_dash_keeps_ascii_hyphen_and_em_dash_whole() {
        let mk = |width, dash_break, kinsoku| Frame {
            kinsoku,
            breaking: super::LineBreaking {
                dash_break,
                ..super::LineBreaking::default()
            },
            ..frame(width)
        };
        let own = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let ascii_hyphen = glyphs("mmmm aa-bb");
        let wide_dash = glyphs("mmmm aa—bb");
        let unicode_hyphen = glyphs("mmmm aa\u{2010}bb");
        let range_dash = glyphs("mmmm aa\u{2013}bb");
        let cjk_dbl = glyphs("永永永永--永");
        let cjk_after = glyphs("永永aa-永永");
        // Width 80: "mmmm " is 50; "aa-" is 30 (fits at 80), "aa-bb" is 50 (overflows to 100).
        assert_eq!(
            (
                texts(&break_lines(
                    &ascii_hyphen,
                    &mk(80, super::DashBreak::HyphenAndEnDash, None)
                )),
                texts(&break_lines(
                    &ascii_hyphen,
                    &mk(80, super::DashBreak::All, None)
                )),
                texts(&break_lines(
                    &wide_dash,
                    &mk(80, super::DashBreak::HyphenAndEnDash, None)
                )),
                texts(&break_lines(
                    &unicode_hyphen,
                    &mk(80, super::DashBreak::HyphenAndEnDash, None)
                )),
                texts(&break_lines(
                    &range_dash,
                    &mk(80, super::DashBreak::HyphenAndEnDash, None)
                )),
                texts(&break_lines(
                    &cjk_dbl,
                    &mk(
                        52,
                        super::DashBreak::HyphenAndEnDash,
                        Some(crate::kinsoku::Kinsoku::FREE)
                    ),
                )),
                texts(&break_lines(
                    &cjk_after,
                    &mk(
                        50,
                        super::DashBreak::HyphenAndEnDash,
                        Some(crate::kinsoku::Kinsoku::FREE)
                    ),
                )),
            ),
            (
                own(&["mmmm ", "aa-bb"]),
                own(&["mmmm aa-", "bb"]),
                own(&["mmmm ", "aa—bb"]),
                own(&["mmmm aa\u{2010}", "bb"]),
                own(&["mmmm aa\u{2013}", "bb"]),
                own(&["永永永永", "--永"]),
                own(&["永永aa-", "永永"]),
            )
        );
    }

    #[test]
    fn under_the_line_cap_a_last_ideograph_reaches_half_its_preceding_glyph_past_a_wider_mark() {
        let frame = line_cap_frame;
        // The comma earlier on the line is 16 wide (half = 8), while the glyph immediately before
        // the last ideograph is 10 wide (half = 5), so the last ideograph runs past by at most 5.
        let mut pieces = glyphs("永永、永永永永永永永");
        if let Some(Piece::Glyph(mark)) = pieces.get_mut(2) {
            mark.advance = Length::from_units(16);
        }
        assert_eq!(
            texts(&break_lines(&pieces, &frame(101))),
            ["永永、永永永永永永永"]
        );
        assert_eq!(
            texts(&break_lines(&pieces, &frame(100))),
            ["永永、永永永永永永", "永"]
        );
    }

    #[test]
    fn pre_mode15_ea_space_shrink_respects_trailing_space_and_prev_half_reach() {
        let u = Length::from_units;
        let ch = |c: char, adv: i64, shrink: i64, space: SpaceKind| {
            Piece::Glyph(Glyph {
                advance: u(adv),
                ea_space_shrink: u(shrink),
                space,
                ..Glyph::plain(FaceIndex::nth(0), c)
            })
        };
        let ea_frame = |width: i64| Frame {
            ea_space_shrink: super::EastAsianSpaceShrink::QuarterFace,
            ..line_cap_frame(width)
        };
        // Leading spaces do not shrink; two interior Free spaces (300 each = 600) keep "YYYY"
        // (2400) up to 600 overrun when preceded by a space, and wrap at 700 overrun.
        let lead_and_inner = vec![
            ch(' ', 600, 300, SpaceKind::Free),
            ch(' ', 600, 300, SpaceKind::Free),
            ch('A', 600, 0, SpaceKind::Free),
            ch(' ', 600, 300, SpaceKind::Free),
            ch('B', 600, 0, SpaceKind::Free),
            ch(' ', 600, 300, SpaceKind::Free),
            ch('Y', 600, 0, SpaceKind::Free),
            ch('Y', 600, 0, SpaceKind::Free),
            ch('Y', 600, 0, SpaceKind::Free),
            ch('Y', 600, 0, SpaceKind::Free),
        ];
        // Natural width = 6000; 2 interior spaces = 600 shrink.
        assert_eq!(
            texts(&break_lines(&lead_and_inner, &ea_frame(5_400))),
            ["  A B YYYY"]
        );
        assert_eq!(
            texts(&break_lines(&lead_and_inner, &ea_frame(5_300))),
            ["  A B ", "YYYY"]
        );

        // Single CJK glyph after a 600-wide Latin glyph reaches at most prev_half = 300 even when
        // 4 interior spaces offer 1200 shrink.
        let latin_before_cjk = vec![
            ch('a', 600, 0, SpaceKind::Free),
            ch(' ', 600, 300, SpaceKind::Free),
            ch('b', 600, 0, SpaceKind::Free),
            ch(' ', 600, 300, SpaceKind::Free),
            ch('c', 600, 0, SpaceKind::Free),
            ch(' ', 600, 300, SpaceKind::Free),
            ch('d', 600, 0, SpaceKind::Free),
            ch(' ', 600, 300, SpaceKind::Free),
            ch('e', 600, 0, SpaceKind::Free),
            ch('永', 1_600, 0, SpaceKind::Free),
        ];
        // Natural width = 7000; prev_half(e) = 300 -> keeps at 6700, wraps at 6600.
        assert_eq!(
            texts(&break_lines(&latin_before_cjk, &ea_frame(6_700))),
            ["a b c d e永"]
        );
        assert_eq!(
            texts(&break_lines(&latin_before_cjk, &ea_frame(6_600))),
            ["a b c d e", "永"]
        );

        // Word preceded by a space keeps up to trailing_spaces + visible:
        // "a b Y" = 3000; x before trailing space = 1800, space = 600, Y = 600 -> keeps at 1800,
        // wraps at 1799 even if space_cap could cover more.
        let space_before_short = vec![
            ch('a', 600, 0, SpaceKind::Free),
            ch(' ', 600, 400, SpaceKind::Free),
            ch('b', 600, 0, SpaceKind::Free),
            ch(' ', 600, 400, SpaceKind::Free),
            ch('c', 600, 0, SpaceKind::Free),
            ch(' ', 600, 400, SpaceKind::Free),
            ch('d', 600, 0, SpaceKind::Free),
            ch(' ', 600, 400, SpaceKind::Free),
            ch('Y', 600, 0, SpaceKind::Free),
        ];
        // Natural = 5400, x_before_space = 4200, S + W = 1200, space_cap = 1600.
        assert_eq!(
            texts(&break_lines(&space_before_short, &ea_frame(4_200))),
            ["a b c d Y"]
        );
        assert_eq!(
            texts(&break_lines(&space_before_short, &ea_frame(4_150))),
            ["a b c d ", "Y"]
        );

        // Space shrink works without punctuation compression (Korean / no useFELayout)
        // and resets after a tab.
        let spaces_only_frame = Frame {
            punctuation: None,
            ea_space_shrink: super::EastAsianSpaceShrink::QuarterFace,
            kinsoku: Some(crate::kinsoku::Kinsoku::FREE),
            ..frame(5_400)
        };
        assert_eq!(
            texts(&break_lines(&lead_and_inner, &spaces_only_frame)),
            ["  A B YYYY"]
        );
    }

    #[test]
    fn the_exclamation_mark_has_a_blank_half_in_simplified_chinese_only() {
        assert!(super::TrailingTrim::Closing.trims('\u{FF01}'));
        assert!(!super::TrailingTrim::NonTraditionalCentered.trims('\u{FF01}'));
        assert!(!super::TrailingTrim::NonJapaneseCentered.trims('\u{FF01}'));
        assert!(super::TrailingTrim::NonTraditionalCentered.trims('」'));
        // Inside a line too: a Traditional Chinese or Japanese line cannot shrink it.
        let pieces = glyphs("永！永永");
        let frame = |marks| Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::FREE),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks,
                trailing_trim: super::TrailingTrim::None,
                cap: super::ShrinkCap::Line,
            }),
            ..frame(36)
        };
        assert_eq!(
            texts(&break_lines(&pieces, &frame(super::BlankMarks::All))),
            ["永！永永"]
        );
        for marks in [super::BlankMarks::Traditional, super::BlankMarks::Japanese] {
            assert_eq!(
                texts(&break_lines(&pieces, &frame(marks))),
                ["永！永", "永"]
            );
        }
    }

    #[test]
    fn a_justified_line_takes_one_more_character_when_its_halves_may_shrink() {
        let pieces = glyphs("永、永、永、永永永");
        let frame = |width, compressing: bool| Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::FREE),
            punctuation: compressing.then_some(super::Compression {
                ratio: 32,
                marks: super::BlankMarks::All,
                trailing_trim: super::TrailingTrim::None,
                cap: super::ShrinkCap::EachHalf,
            }),
            ..frame(width)
        };
        // The eighth character needs 9, and the three blank halves may give up their 15,
        // because the shorter line would stretch its 6 gaps by 1 in all. With no room, the
        // line takes nothing.
        assert_eq!(
            texts(&break_lines(&pieces, &frame(71, true))),
            ["永、永、永、永永", "永"]
        );
        assert_eq!(
            texts(&break_lines(&pieces, &frame(70, true))),
            ["永、永、永、永", "永永"]
        );
        assert_eq!(
            texts(&break_lines(&pieces, &frame(71, false))),
            ["永、永、永、永", "永永"]
        );
    }

    #[test]
    fn japanese_middle_dot_carries_a_blank_half_only_when_middle_dot_is_enabled() {
        let pieces = glyphs("所属・役職");
        let make = |middle_dot| Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::FREE),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks: if middle_dot {
                    super::BlankMarks::Japanese
                } else {
                    super::BlankMarks::All
                },
                trailing_trim: super::TrailingTrim::None,
                cap: super::ShrinkCap::EachHalf,
            }),
            ..frame(46)
        };
        assert_eq!(texts(&break_lines(&pieces, &make(true))), ["所属・役職"]);
        assert_eq!(
            texts(&break_lines(&pieces, &make(false))),
            ["所属・役", "職"]
        );
    }

    #[test]
    fn punctuation_compression_ignores_marks_before_tab() {
        let u = Length::from_units;
        let mut before_tab = glyphs("一、");
        before_tab.push(Piece::Tab(None));
        before_tab.extend(glyphs("甲乙丙"));
        let compressed = Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::FREE),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks: super::BlankMarks::All,
                trailing_trim: super::TrailingTrim::None,
                cap: super::ShrinkCap::EachHalf,
            }),
            tabs: crate::tabs::Tabs::new([], u(40), None),
            ..frame(66)
        };
        assert_eq!(
            texts(&break_lines(&before_tab, &compressed)),
            ["一、|甲乙", "丙"]
        );

        // Punctuation inside a list label without a tab (`g.label == true`) also carries no
        // compressible blank half.
        let mut labeled = glyphs("一、甲乙丙");
        for i in 0..2 {
            if let Some(Piece::Glyph(g)) = labeled.get_mut(i) {
                g.label = true;
            }
        }
        assert_eq!(
            texts(&break_lines(
                &labeled,
                &Frame {
                    tabs: crate::tabs::Tabs::new([], u(40), None),
                    ..Frame {
                        width: u(46),
                        first_width: u(46),
                        ..compressed
                    }
                }
            )),
            ["一、甲乙", "丙"]
        );
    }

    #[test]
    fn trailing_auto_space_is_dropped_at_line_end_but_kept_inside_line() {
        let u = Length::from_units;
        // 3 glyphs of advance 10, with glyph[1] carrying trailing_auto_space = 3 (advance 13).
        let mut pieces = glyphs("甲8壬");
        if let Some(Piece::Glyph(g)) = pieces.get_mut(1) {
            g.advance = u(13);
            g.auto_space = u(3);
            g.trailing_auto_space = u(3);
        }
        // Width 20 fits "甲8" once trailing auto-space (3) is dropped at line end, and strips
        // the trailing gap from the placed glyph so line.width() == 20.
        let wrapped = break_lines(&pieces, &frame(20));
        assert_eq!(texts(&wrapped), ["甲8", "壬"]);
        assert_eq!(wrapped[0].width(), u(20));
        if let Some(Piece::Glyph(g)) = wrapped[0].placed.get(1).map(|p| p.piece) {
            assert_eq!(
                (g.advance, g.auto_space, g.trailing_auto_space),
                (u(10), u(0), u(0))
            );
        }
        // Width 33 keeps all 3 glyphs on one line and retains the 3-unit auto-space inside.
        let single = break_lines(&pieces, &frame(33));
        assert_eq!(texts(&single), ["甲8壬"]);
        assert_eq!(single[0].width(), u(33));
    }

    #[test]
    fn punctuation_compression_ignores_closed_kerned_halves() {
        let u = Length::from_units;
        let pair_frame = |width| Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::FREE),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks: super::BlankMarks::All,
                trailing_trim: super::TrailingTrim::None,
                cap: super::ShrinkCap::EachHalf,
            }),
            ..frame(width)
        };
        let mut pair = glyphs("甲」，乙");
        if let Some(Piece::Glyph(close)) = pair.get_mut(1) {
            close.advance = u(5);
            close.punctuation_half = crate::text::PunctuationHalf::Closed;
        }
        assert_eq!(texts(&break_lines(&pair, &pair_frame(30))), ["甲」，乙"]);
        assert_eq!(
            texts(&break_lines(&pair, &pair_frame(28))),
            ["甲」，", "乙"]
        );

        let mut opens = glyphs("甲「「乙");
        if let Some(Piece::Glyph(first)) = opens.get_mut(1) {
            first.advance = u(5);
            first.punctuation_half = crate::text::PunctuationHalf::OpenShortened(u(5));
        }
        if let Some(Piece::Glyph(second)) = opens.get_mut(2) {
            second.punctuation_half = crate::text::PunctuationHalf::Closed;
        }
        assert_eq!(texts(&break_lines(&opens, &pair_frame(30))), ["甲「「乙"]);
        assert_eq!(
            texts(&break_lines(&opens, &pair_frame(28))),
            ["甲「「", "乙"]
        );
    }

    #[test]
    fn trailing_closing_trim_fits_half_em_overrun_by_script() {
        let make = |width, trailing_trim| Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::of(
                crate::props::EastAsianScript::Simplified,
            )),
            punctuation: Some(super::Compression {
                ratio: 0,
                marks: super::BlankMarks::All,
                trailing_trim,
                cap: super::ShrinkCap::EachHalf,
            }),
            ..frame(width)
        };
        // Each glyph has advance 10; 10 kanji + closing mark = 110, half-trimmed = 105.
        let comma = glyphs("漢漢漢漢漢漢漢漢漢漢、後");
        assert_eq!(
            texts(&break_lines(
                &comma,
                &make(105, super::TrailingTrim::Closing)
            )),
            ["漢漢漢漢漢漢漢漢漢漢、", "後"]
        );
        assert_eq!(
            texts(&break_lines(
                &comma,
                &make(104, super::TrailingTrim::Closing)
            )),
            ["漢漢漢漢漢漢漢漢漢", "漢、後"]
        );
        assert_eq!(
            texts(&break_lines(&comma, &make(105, super::TrailingTrim::None))),
            ["漢漢漢漢漢漢漢漢漢", "漢、後"]
        );
        // Japanese centers `；` (no trailing blank half), while Simplified Chinese trims it.
        let semi = glyphs("漢漢漢漢漢漢漢漢漢漢；後");
        assert_eq!(
            texts(&break_lines(
                &semi,
                &make(105, super::TrailingTrim::Closing)
            )),
            ["漢漢漢漢漢漢漢漢漢漢；", "後"]
        );
        assert_eq!(
            texts(&break_lines(
                &semi,
                &make(105, super::TrailingTrim::NonJapaneseCentered)
            )),
            ["漢漢漢漢漢漢漢漢漢", "漢；後"]
        );
    }

    #[test]
    fn overflow_punct_hangs_single_trailing_mark_and_ends_line() {
        use crate::kinsoku::Kinsoku;
        use crate::props::EastAsianScript;
        let cn = Kinsoku::of(EastAsianScript::Simplified);
        let ja = Kinsoku::of(EastAsianScript::Japanese);
        let free = Kinsoku::FREE.with_hanging_of(cn);
        for (text, kinsoku, want_texts, want_hung) in [
            (
                "漢漢漢漢漢漢漢漢漢漢、後",
                cn,
                &["漢漢漢漢漢漢漢漢漢漢、", "後"][..],
                true,
            ),
            (
                "漢漢漢漢漢漢漢漢漢漢、。後",
                cn,
                &["漢漢漢漢漢漢漢漢漢", "漢、。後"][..],
                false,
            ),
            (
                "漢漢漢漢漢漢漢漢漢漢、後",
                free,
                &["漢漢漢漢漢漢漢漢漢漢、", "後"][..],
                true,
            ),
            (
                "漢漢漢漢漢漢漢漢漢漢；後",
                ja,
                &["漢漢漢漢漢漢漢漢漢", "漢；後"][..],
                false,
            ),
            (
                "漢漢漢漢漢漢漢漢漢漢、",
                cn,
                &["漢漢漢漢漢漢漢漢漢漢、"][..],
                true,
            ),
        ] {
            let f = Frame {
                kinsoku: Some(kinsoku),
                overflow_punct: super::OverflowPunct::Hang,
                ..frame(102)
            };
            let lines = break_lines(&glyphs(text), &f);
            assert_eq!(texts(&lines), want_texts, "{text}");
            assert_eq!(lines.first().is_some_and(|l| l.hung), want_hung, "{text}");
        }
    }

    #[test]
    fn closes_up_pairs_after_a_blank_right_half_or_before_an_opening_mark() {
        use crate::props::EastAsianScript::{Japanese, Simplified, Traditional};
        let check = |script, yes: &[&str], no: &[&str]| {
            let kerned = |pair: &str| {
                let mut chars = pair.chars();
                super::kerned_pair(chars.next().unwrap(), chars.next().unwrap(), script).is_some()
            };
            assert!(yes.iter().all(|pair| kerned(pair)));
            assert!(no.iter().all(|pair| !kerned(pair)));
        };
        check(
            Some(Japanese),
            &[
                "。」", "，（", "」「", "）。", "。。", "、、", "：「", "・（", "（（", "）・",
                "、“", "”“", "。”", "““", "””", "、‘", "’、", "・“", "”・",
            ],
            &[
                "！，", "！（", "）！", "！？", "？（", "）？", "：：", "・・", "，〖", "〗，",
                "，〝", "〞，",
            ],
        );
        check(
            Some(Simplified),
            &[
                "！，", "！（", "！！", "）！", "：，", "：：", "；；", "，，", "，“", "”，", "”“",
                "““", "””", "！“", "，〖", "〗，", "〗〖", "〖〖", "〗〗",
            ],
            &[
                "！？", "？（", "）？", "・（", "）・", "测（", "）测", "」a", "，〝", "〞，",
            ],
        );
        check(
            Some(Traditional),
            &[
                "），", "。「", "：（", "）：", "、（", "、〝", "，〝", "〞、", "〞〝", "〝〝",
                "〞〞",
            ],
            &[
                "，，", "，。", "。、", "！，", "！（", "・（", "？（", "，“", "”，", "”“", "，〖",
                "〗，",
            ],
        );
        check(
            None,
            &["）【", "】）"],
            &["），", "。「", "，“", "”，", "，〖", "，〝"],
        );
    }

    #[test]
    fn a_tab_to_a_left_stop_past_the_line_end_starts_the_next_line_and_ends_at_its_end() {
        // A line 100 wide, a left stop at 120, and "a", a tab and "b", each glyph 10 wide.
        let stop = TabStop {
            position: Length::from_units(120),
            kind: TabKind::Left,
            leader: None,
        };
        let lay_out = |rule| {
            let mut f = frame(100);
            f.tabs = Tabs::new([stop], Length::from_units(25), None);
            f.breaking.left_stops_to_line_end = rule == LeftStopPastEnd::ToLineEnd;
            let mut pieces = glyphs("a");
            pieces.push(Piece::Tab(None));
            pieces.extend(glyphs("b"));
            let lines = break_lines(&pieces, &f);
            let tab = lines
                .iter()
                .flat_map(|line| &line.placed)
                .find(|placed| matches!(placed.piece, Piece::Tab(_)))
                .map(|placed| (placed.x.units(), placed.advance.units()));
            (texts(&lines), tab)
        };
        // To the stop: the tab goes to the next line with "b", and the line runs on to the
        // stop past its end.
        let (texts_to_stop, tab_to_stop) = lay_out(LeftStopPastEnd::ToStop);
        assert_eq!(texts_to_stop, ["a", "|b"]);
        assert_eq!(tab_to_stop, Some((0, 120)));
        // To the line's end: the tab starts the next line, fills it, and "b" follows below.
        let (texts_to_end, tab_to_end) = lay_out(LeftStopPastEnd::ToLineEnd);
        assert_eq!(texts_to_end, ["a", "|", "b"]);
        assert_eq!(tab_to_end, Some((0, 100)));
    }

    #[test]
    fn a_tab_to_a_left_stop_inside_the_line_keeps_its_place_on_both_variants() {
        let stop = TabStop {
            position: Length::from_units(80),
            kind: TabKind::Left,
            leader: None,
        };
        for rule in [LeftStopPastEnd::ToStop, LeftStopPastEnd::ToLineEnd] {
            let mut f = frame(100);
            f.tabs = Tabs::new([stop], Length::from_units(25), None);
            f.breaking.left_stops_to_line_end = rule == LeftStopPastEnd::ToLineEnd;
            let mut pieces = glyphs("a");
            pieces.push(Piece::Tab(None));
            pieces.extend(glyphs("b"));
            assert_eq!(texts(&break_lines(&pieces, &f)), ["a|b"], "{rule:?}");
        }
    }

    #[test]
    fn a_tab_to_a_hanging_indent_past_the_line_end_runs_on_on_both_variants() {
        // A line 100 wide whose hanging indent, at 120, is the next stop of the tab after "a".
        let lay_out = |rule| {
            let mut f = frame(100);
            f.tabs = Tabs::new([], Length::from_units(25), Some(Length::from_units(120)));
            f.breaking.left_stops_to_line_end = rule == LeftStopPastEnd::ToLineEnd;
            let mut pieces = glyphs("a");
            pieces.push(Piece::Tab(None));
            pieces.extend(glyphs("b"));
            texts(&break_lines(&pieces, &f))
        };
        assert_eq!(
            lay_out(LeftStopPastEnd::ToLineEnd),
            lay_out(LeftStopPastEnd::ToStop)
        );
    }

    #[test]
    fn overflow_punct_uses_mark_run_east_asian_language() {
        use crate::kinsoku::Kinsoku;
        use crate::props::{EastAsianLanguage, EastAsianScript};
        let tag = |text: &str, lang: Option<EastAsianLanguage>| -> Vec<Piece> {
            glyphs(text)
                .into_iter()
                .map(|p| match p {
                    Piece::Glyph(mut g) => {
                        g.east_asian_language = lang;
                        Piece::Glyph(g)
                    }
                    other => other,
                })
                .collect()
        };
        let cn = Some(EastAsianLanguage::Script(EastAsianScript::Simplified));
        let ko = Some(EastAsianLanguage::Script(EastAsianScript::Korean));
        let non_ea = Some(EastAsianLanguage::NonEastAsian);
        let f_cn = Frame {
            kinsoku: Some(Kinsoku::of(EastAsianScript::Simplified)),
            overflow_punct: super::OverflowPunct::Hang,
            ..frame(100)
        };
        // Non-East-Asian run inside a zh-CN paragraph does not hang or pull the preceding char.
        let non_ea_lines = break_lines(&tag("甲乙丙丁戊己庚辛壬癸、异", non_ea), &f_cn);
        assert_eq!(texts(&non_ea_lines), ["甲乙丙丁戊己庚辛壬癸", "、异"]);
        assert!(!non_ea_lines[0].hung);
        // zh-CN run inside a non-EA paragraph hangs the mark.
        let f_free = Frame {
            kinsoku: Some(Kinsoku::FREE.with_restricted(true)),
            overflow_punct: super::OverflowPunct::Hang,
            ..frame(100)
        };
        let ea_lines = break_lines(&tag("甲乙丙丁戊己庚辛壬癸、异", cn), &f_free);
        assert_eq!(texts(&ea_lines), ["甲乙丙丁戊己庚辛壬癸、", "异"]);
        assert!(ea_lines[0].hung);
        // Korean word followed by space hangs trailing comma even with kinsoku == None (wordWrap on).
        let f_ko = Frame {
            kinsoku: None,
            overflow_punct: super::OverflowPunct::Hang,
            ..frame(100)
        };
        let ko_lines = break_lines(&tag("가나다라마바사아자차, 카타", ko), &f_ko);
        assert_eq!(texts(&ko_lines), ["가나다라마바사아자차, ", "카타"]);
        assert!(ko_lines[0].hung);
    }

    #[test]
    fn overflow_punct_allows_space_shrink_before_hang() {
        use crate::kinsoku::Kinsoku;
        use crate::props::EastAsianScript;
        let f = Frame {
            kinsoku: Some(Kinsoku::of(EastAsianScript::Simplified)),
            overflow_punct: super::OverflowPunct::Hang,
            shrink: Shrink {
                permille: 250,
                ..Shrink::default()
            },
            ..frame(98)
        };
        // "aaa bbb cc" is 100 units (2 spaces of 10 -> up to 5 units shrink -> fits in 98),
        // and trailing ',' overflows -> hangs with shrunk spaces.
        let lines = break_lines(&glyphs("aaa bbb cc, next"), &f);
        assert_eq!(texts(&lines), ["aaa bbb cc, ", "next"]);
        assert!(lines[0].hung);
    }

    #[test]
    fn trailing_unicode_spaces_strip_and_hang_without_stretching() {
        for ch in [' ', '\u{2002}', '\u{2003}', '\u{2005}', '\u{3000}'] {
            let text = format!("ab{ch}{ch}{ch}");
            let pieces = glyphs(&text);
            let lines = break_lines(&pieces, &frame(100));
            assert_eq!(
                lines[0].last_visible(),
                Some(1),
                "strip U+{:04X}",
                ch as u32
            );
            assert_eq!(following_width(&pieces, None), Length::from_units(20));
            assert_eq!(super::stretches(&pieces[2]), ch == ' ');
            // Word fitting exact width followed by 3 trailing spaces hangs instead of wrapping.
            let wrap = format!("aaaaa{ch}{ch}{ch}bb");
            let wrapped = break_lines(&glyphs(&wrap), &frame(50));
            assert_eq!(
                texts(&wrapped),
                [format!("aaaaa{ch}{ch}{ch}"), "bb".to_owned()]
            );
        }
    }

    #[test]
    fn other_unicode_spaces_remain_visible_at_line_end() {
        let kept = [
            '\u{00A0}', '\u{2000}', '\u{2001}', '\u{2004}', '\u{2006}', '\u{2007}', '\u{2008}',
            '\u{2009}', '\u{200A}', '\u{202F}', '\u{205F}',
        ];
        for ch in kept {
            let text = format!("ab{ch}{ch}{ch}");
            let pieces = glyphs(&text);
            let lines = break_lines(&pieces, &frame(100));
            assert_eq!(lines[0].last_visible(), Some(4), "keep U+{:04X}", ch as u32);
            assert_eq!(following_width(&pieces, None), Length::from_units(50));
        }
    }

    #[test]
    fn following_width_measures_across_math_shifts_and_zero_width_marks() {
        let face = crate::text::FaceIndex::nth(0);
        // Stacked fraction-like sequence: 20pt numerator, Shift(-20), Bar, 30pt denominator,
        // trailing space, then Tab that stops the measurement.
        let mut frac = glyphs("ab");
        frac.push(Piece::Shift(Length::from_units(-20)));
        frac.push(Piece::Bar {
            face,
            width: Length::from_units(30),
        });
        frac.extend(glyphs("cde  "));
        frac.push(Piece::Tab(None));
        frac.extend(glyphs("xyz"));
        assert_eq!(following_width(&frac, None), Length::from_units(30));

        // Footnote mark inside a centered/right-aligned tab segment does not truncate the width.
        let mut noted = glyphs("ab");
        noted.push(Piece::Note(NoteNumber::of_index(0), 1));
        noted.extend(glyphs("cd"));
        assert_eq!(following_width(&noted, None), Length::from_units(40));

        // Border box shift + diagonal + trailing shift includes both pads.
        let mut boxed = vec![
            Piece::Shift(Length::from_units(5)),
            Piece::Diagonal {
                face,
                width: Length::from_units(30),
                bottom: Length::ZERO,
                top: Length::from_units(10),
                thickness: Length::from_units(1),
                rising: true,
            },
        ];
        boxed.extend(glyphs("ab"));
        boxed.push(Piece::Shift(Length::from_units(5)));
        assert_eq!(following_width(&boxed, None), Length::from_units(30));
    }

    #[test]
    fn hyphen_respects_kinsoku_no_start_in_mode_15() {
        use crate::kinsoku::Kinsoku;
        use crate::props::EastAsianScript;
        for script in [
            EastAsianScript::Simplified,
            EastAsianScript::Traditional,
            EastAsianScript::Japanese,
        ] {
            let f_m15 = Frame {
                kinsoku: Some(Kinsoku::of(script).with_hyphen_no_start(true)),
                ..frame(50)
            };
            let f_m14 = Frame {
                kinsoku: Some(Kinsoku::of(script).with_hyphen_no_start(false)),
                ..frame(50)
            };
            // "永永永9-，永" (70 units, width 50): mode 15 keeps "9-，" together across '-',
            // whereas mode 14 breaks after '-'.
            assert_eq!(
                texts(&break_lines(&glyphs("永永永9-，永"), &f_m15)),
                ["永永永", "9-，永"],
                "{script:?} mode 15"
            );
            assert_eq!(
                texts(&break_lines(&glyphs("永永永9-，永"), &f_m14)),
                ["永永永9-", "，永"],
                "{script:?} mode 14"
            );
            // ASCII ')' is also in kinsoku no_start across all three scripts.
            assert_eq!(
                texts(&break_lines(&glyphs("永永ab-)永"), &f_m15)),
                ["永永", "ab-)永"],
                "{script:?} mode 15 ascii )"
            );
            // Non-no_start digits still break after '-' in mode 15.
            assert_eq!(
                texts(&break_lines(&glyphs("永永永9-99"), &f_m15)),
                ["永永永9-", "99"],
                "{script:?} mode 15 digit"
            );
        }
        // Without East Asian kinsoku, "ab-)" still breaks after '-'.
        assert_eq!(
            texts(&break_lines(&glyphs("aaab-)cc"), &frame(60))),
            ["aaab-", ")cc"]
        );
    }

    #[test]
    fn decimal_following_width_stops_at_dot_or_first_non_digit_non_comma_after_digits() {
        // Each test glyph has advance 10 units.
        let cases = [
            ("12.34", 20),
            ("12  ", 20),
            ("12  .34", 20),
            ("5 or less", 10),
            ("1 234.5", 10),
            ("1 000", 10),
            ("(12) 34", 30),
            ("12,34", 50),
            ("12-34", 20),
            ("12\u{00A0}345.6", 20),
            ("12a 34.5", 20),
            ("12a", 20),
            ("12%", 20),
            ("alpha beta", 100),
            ("alpha beta.gamma", 100),
            ("alpha 12.34", 80),
            ("$ 12.34", 40),
            ("$ 12", 40),
            ("  1 234.5", 30),
            (".56", 0),
        ];
        for (text, want) in cases {
            assert_eq!(
                following_width(&glyphs(text), Some('.')).units(),
                want,
                "{text:?}"
            );
        }
    }

    fn implicit_decimal_frame(stop_pos: i64, width: i64, default_tab: i64, rtl: bool) -> Frame {
        let stop = TabStop {
            position: Length::from_units(stop_pos),
            kind: TabKind::Decimal,
            leader: Some('.'),
        };
        let mut tabs =
            Tabs::new([stop], Length::from_units(default_tab), None).with_implicit_decimal();
        if rtl {
            tabs = tabs.with_right_to_left();
        }
        Frame {
            tabs,
            breaking: LineBreaking {
                ends_aligned_text: true,
                ..LineBreaking::default()
            },
            ..frame(width)
        }
    }

    #[test]
    fn implicit_decimal_tab_aligns_plain_wrapped_broken_and_rtl_lines() {
        let f = implicit_decimal_frame(100, 200, 70, false);
        let lines = break_lines(&glyphs("12.34"), &f);
        assert_eq!(
            (
                lines.len(),
                lines[0].placed[0].advance.units(),
                lines[0].placed[0].leader,
                lines[0].placed[0].tab
            ),
            (1, 80, None, Some(TabKind::Decimal))
        );
        // Wrapped line 2 also gets the implicit decimal tab, while overflowing line 1 gets none.
        let wrapped = break_lines(
            &glyphs("alpha beta gamma 12.34"),
            &implicit_decimal_frame(100, 180, 70, false),
        );
        assert_eq!(wrapped.len(), 2);
        assert!(!matches!(wrapped[0].placed[0].piece, Piece::Tab(_)));
        assert_eq!(wrapped[1].placed[0].advance.units(), 80);
        // Manual line break resets implicit decimal alignment for the second line.
        let mut br = glyphs("12.34");
        br.push(Piece::LineBreak(None));
        br.extend(glyphs("5.6"));
        let br_lines = break_lines(&br, &f);
        assert_eq!(
            (
                br_lines[0].placed[0].advance.units(),
                br_lines[1].placed[0].advance.units()
            ),
            (80, 90)
        );
        // RTL cell with LTR number subtracts the suffix ".34" (30 units) from 100 -> advance 70.
        let rtl_lines = break_lines(
            &glyphs("12.34"),
            &implicit_decimal_frame(100, 200, 70, true),
        );
        assert_eq!(rtl_lines[0].placed[0].advance.units(), 70);
    }

    #[test]
    fn implicit_decimal_tab_handles_explicit_tab_at_and_off_default_multiples() {
        let mut at_mult = glyphs("A");
        at_mult.push(Piece::Tab(None));
        at_mult.extend(glyphs("12.34"));
        let first_digit_x = |stop_pos| {
            break_lines(&at_mult, &implicit_decimal_frame(stop_pos, 300, 70, false))[0]
                .placed
                .iter()
                .find(|p| matches!(p.piece, Piece::Glyph(g) if g.ch == '1'))
                .unwrap()
                .x
                .units()
        };
        assert_eq!((first_digit_x(140), first_digit_x(100)), (140, 140));
    }

    #[test]
    fn wrap_trail_spaces_keeps_first_and_wraps_extra_spaces() {
        let wrap_frame = Frame {
            breaking: LineBreaking {
                trail_spaces: super::TrailSpaces::Wrap,
                ..LineBreaking::default()
            },
            ..frame(55)
        };
        // 5-char word (50) + 1st space (60 > 55) stays on line 1; 2nd & 3rd spaces wrap onto line 2.
        let lines = break_lines(&glyphs("aaaaa   b"), &wrap_frame);
        let hang = break_lines(&glyphs("aaaaa   b"), &frame(55));
        let eol = break_lines(&glyphs("aaaaa  "), &wrap_frame);
        assert_eq!(
            (
                lines.len(),
                lines[0].placed.len(),
                lines[1].placed[0].x.units(),
                lines[1].placed[2].x.units(),
                hang.len(),
                matches!(hang[1].placed[0].piece, Piece::Glyph(g) if g.ch == 'b'),
                eol.len(),
                eol[1].placed.len(),
            ),
            (2, 6, 0, 20, 2, true, 2, 1)
        );
    }

    #[test]
    fn wp_justification_counts_first_line_indent_only() {
        let wp = Shrink {
            natural: (3, 80),
            ..Shrink::default()
        };
        let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
        let pieces: Vec<Piece> = format!("{} {}", "a".repeat(45), "b".repeat(6))
            .chars()
            .map(|ch| {
                let mut g = Glyph::plain(FaceIndex::nth(0), ch);
                g.advance = twips(144);
                Piece::Glyph(g)
            })
            .collect();
        // 50-char width (7200 twips), 52-char text (7488 twips): without first-line indent,
        // 7488 * 77/80 = 7207 > 7200 (wraps); with firstLine = 2160 twips, (2160 + 7488) * 3/80
        // = 362 twips so 7200 + 362 >= 7488 (fits on one line).
        let first_indented = Frame {
            first_start: twips(2160),
            first_width: twips(7200),
            start: Length::ZERO,
            width: twips(9360),
            shrink: wp,
            ..frame(9360 * Length::UNITS_PER_TWIP)
        };
        let left_indented = Frame {
            first_start: twips(2160),
            first_width: twips(7200),
            start: twips(2160),
            width: twips(7200),
            shrink: wp,
            ..frame(7200 * Length::UNITS_PER_TWIP)
        };
        assert_eq!(break_lines(&pieces, &first_indented).len(), 1);
        assert_eq!(break_lines(&pieces, &left_indented).len(), 2);
    }

    /// The pieces of `text` in glyphs `glyph` twips wide, with `\t` for a tab.
    fn tab_text(text: &str, glyph: i64) -> Vec<Piece> {
        text.chars()
            .map(|ch| {
                if ch == '\t' {
                    Piece::Tab(None)
                } else {
                    let mut g = Glyph::plain(FaceIndex::nth(0), ch);
                    g.advance = Length::from_units(glyph * Length::UNITS_PER_TWIP);
                    Piece::Glyph(g)
                }
            })
            .collect()
    }

    /// A frame of lines 9,360 twips long with default stops every 720 twips, the custom stops
    /// `stops` (place in twips and kind) and the line breaking `past_end_tabs`.
    fn past_end_frame(stops: &[(i64, TabKind)], past_end_tabs: PastEndTabs) -> Frame {
        let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
        let mut f = frame(9_360 * Length::UNITS_PER_TWIP);
        f.tabs = Tabs::new(
            stops.iter().map(|&(position, kind)| TabStop {
                position: twips(position),
                kind,
                leader: None,
            }),
            twips(720),
            None,
        );
        f.breaking.past_end_tabs = past_end_tabs;
        f
    }

    #[test]
    fn runs_a_line_on_after_a_stop_past_its_end_up_to_its_limit() {
        let past = [(9_727, TabKind::Left)];
        let run_on = past_end_frame(&past, PastEndTabs::RunOn);
        let words = tab_text("x\tab cd ef", 120);
        assert_eq!(texts(&break_lines(&words, &run_on)), vec!["x|ab cd ef"]);
        assert!(break_lines(&words, &past_end_frame(&past, PastEndTabs::EndAtStop)).len() > 1);
        // After the stop, "ab " ends at 10,087 twips, so a last word of 21,593 twips ends at the
        // limit, 31,680 twips, and stays, and one a twip wider starts the next line.
        let last_word = |width: i64| {
            let mut pieces = tab_text("x\tab ", 120);
            pieces.extend(tab_text("w", width));
            texts(&break_lines(&pieces, &run_on))[0].clone()
        };
        assert_eq!(
            (last_word(21_593), last_word(21_594)),
            ("x|ab w".to_owned(), "x|ab ".to_owned())
        );
    }

    #[test]
    fn keeps_a_tab_past_the_end_after_right_or_decimal_text_only() {
        // Four glyphs of 120 twips that end at the line's end, then a tab whose next stop is the
        // default stop at 10,080 twips, past the end, and a word.
        let lines = |stop: (i64, TabKind), past_end_tabs: PastEndTabs| {
            texts(&break_lines(
                &tab_text("\tdddd\tn", 120),
                &past_end_frame(&[stop], past_end_tabs),
            ))
            .len()
        };
        let run_on = PastEndTabs::RunOn;
        assert_eq!(
            (
                lines((9_360, TabKind::Right), run_on),
                lines((9_360, TabKind::Decimal), run_on),
                lines((9_120, TabKind::Center), run_on),
                lines((8_880, TabKind::Left), run_on),
                lines((9_360, TabKind::Right), PastEndTabs::EndAtStop),
            ),
            (1, 1, 2, 2, 2)
        );
    }

    /// The lines of `text`, of glyphs 120 twips wide, on a frame of lines 9,360 twips long with
    /// the custom stop `stop` (place in twips and kind), from mode 15, and the line breaking
    /// `past_end_text`.
    fn past_end_text_lines(
        text: &str,
        stop: (i64, TabKind),
        past_end_text: PastEndText,
    ) -> Vec<String> {
        let mut f = past_end_frame(&[stop], PastEndTabs::EndAtStop);
        f.breaking.past_end_text = past_end_text;
        texts(&break_lines(&tab_text(text, 120), &f))
    }

    #[test]
    fn breaks_aligned_text_past_the_line_end_at_its_last_space_when_a_tab_follows() {
        // At a right stop at 9,480 twips, "ab cd" would end 120 twips past the line's end.
        let right = (9_480, TabKind::Right);
        let lines = |text, rule| past_end_text_lines(text, right, rule);
        assert_eq!(
            lines("x\tab cd\tn", PastEndText::StaysWhole),
            vec!["x|ab cd", "|n"]
        );
        assert_eq!(
            lines("x\tab cd\tn", PastEndText::Breaks),
            vec!["x|ab ", "cd|n"]
        );
        // Without a tab after it, the text stays whole.
        assert_eq!(lines("x\tab cd", PastEndText::Breaks), vec!["x|ab cd"]);
    }

    #[test]
    fn counts_aligned_text_that_ends_at_the_line_end_as_past_it_only_with_ties() {
        // At a right stop at the line's end, "ab cd" ends exactly there.
        let lines = |rule| past_end_text_lines("x\tab cd\tn", (9_360, TabKind::Right), rule);
        assert_eq!(lines(PastEndText::Breaks), vec!["x|ab cd", "|n"]);
        assert_eq!(lines(PastEndText::BreaksAtEnd), vec!["x|ab ", "cd|n"]);
    }

    #[test]
    fn moves_aligned_text_without_a_space_to_the_next_line_with_its_tab() {
        let lines = |text| past_end_text_lines(text, (9_480, TabKind::Right), PastEndText::Breaks);
        // After "x", the tab and "abcd" start the next line; where the tab starts its line, the
        // tab stays alone on it. The tab after "abcd" then goes to the stop on the line of
        // "abcd".
        assert_eq!(lines("x\tabcd\tn"), vec!["x", "|", "abcd|n"]);
        assert_eq!(lines("\tabcd\tn"), vec!["|", "abcd|n"]);
    }

    #[test]
    fn breaks_before_a_tab_with_no_text_only_past_the_line_end_after_text() {
        // As a footer of tabs and a page number: the second tab goes to a right stop with
        // nothing, or spaces only, after it before the third.
        let lines = |text: &str, right: i64, rule| {
            let mut f = past_end_frame(
                &[(4_680, TabKind::Center), (right, TabKind::Right)],
                PastEndTabs::EndAtStop,
            );
            f.breaking.past_end_text = rule;
            texts(&break_lines(&tab_text(text, 120), &f))
        };
        // At the line's end, no text ties with the end, and a line of tabs alone keeps them,
        // also past the line's end.
        for (text, right) in [
            ("\t\t\t7", 9_360),
            ("\t\t  \t7", 9_360),
            ("x\t\t\t7", 9_360),
            ("\t\t\t7", 9_480),
            ("\t\t\t", 9_480),
        ] {
            assert_eq!(
                lines(text, right, PastEndText::BreaksAtEnd),
                lines(text, right, PastEndText::StaysWhole)
            );
        }
        // After text, the tab to the stop past the line's end starts the next line.
        assert_eq!(
            (
                lines("x\t\t\t7", 9_480, PastEndText::Breaks),
                lines("x\t\t\t7", 9_480, PastEndText::StaysWhole)
            ),
            (
                vec!["x|".to_owned(), "||7".to_owned()],
                vec!["x||".to_owned(), "|7".to_owned()]
            )
        );
    }

    #[test]
    fn keeps_aligned_text_whole_at_a_stop_before_the_line_end() {
        // At a center stop at 9,240 twips, "ab cd" would end 180 twips past the line's end, but
        // the stop lies before the end.
        assert_eq!(
            past_end_text_lines("x\tab cd\tn", (9_240, TabKind::Center), PastEndText::Breaks),
            past_end_text_lines(
                "x\tab cd\tn",
                (9_240, TabKind::Center),
                PastEndText::StaysWhole
            )
        );
    }

    #[test]
    fn label_tab_keeps_first_word_on_first_line_and_honors_stops_past_end() {
        let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
        let glyph = |ch: char, adv: i64, label: bool| {
            let mut g = Glyph::plain(FaceIndex::nth(0), ch);
            g.advance = twips(adv);
            g.label = label;
            Piece::Glyph(g)
        };
        let label_item = |text: &str| {
            let mut pieces = vec![
                glyph('1', 120, true),
                glyph('.', 80, true),
                Piece::LabelTab(None),
            ];
            pieces.extend(text.chars().map(|ch| glyph(ch, 120, false)));
            pieces
        };
        let lines_of = |text: &str, f: &Frame| -> (Vec<String>, Length) {
            let lines = break_lines(&label_item(text), f);
            let texts = lines
                .iter()
                .map(|line| {
                    line.placed
                        .iter()
                        .filter_map(|p| match p.piece {
                            Piece::Glyph(g) => Some(g.ch),
                            _ => None,
                        })
                        .collect()
                })
                .collect();
            (texts, lines[0].placed[3].x)
        };

        let narrow = Frame {
            tabs: Tabs::new([], twips(720), None),
            ..frame(782 * Length::UNITS_PER_TWIP)
        };
        let mut custom = narrow.clone();
        custom.tabs = Tabs::new(
            [TabStop {
                position: twips(1000),
                kind: TabKind::Left,
                leader: None,
            }],
            twips(720),
            None,
        );
        custom.breaking.left_stops_to_line_end = true;

        assert_eq!(
            (
                lines_of("a", &narrow),
                lines_of("foo bar", &narrow),
                lines_of("a", &custom),
            ),
            (
                (vec!["1.a".into()], twips(720)),
                (vec!["1.f".into(), "oo bar".into()], twips(720)),
                (vec!["1.a".into()], twips(1000)),
            )
        );
    }

    #[test]
    fn fit_end_of_counts_extra_after_last_tab() {
        let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
        let counted_glyph = |ch: char, adv: i64, extra: i64| {
            let mut g = Glyph::plain(FaceIndex::nth(0), ch);
            g.advance = twips(adv);
            g.counted = Length::from_units(extra);
            Piece::Glyph(g)
        };
        let pieces = vec![
            counted_glyph('1', 120, 500),
            Piece::LabelTab(None),
            counted_glyph('甲', 240, 1_191),
            counted_glyph('乙', 240, 1_191),
            counted_glyph('。', 240, 1_191),
        ];
        let f = Frame {
            tabs: Tabs::new([], twips(720), None),
            ..frame(7200 * Length::UNITS_PER_TWIP)
        };
        let lines = break_lines(&pieces, &f);
        assert_eq!(lines.len(), 1);
        let line = &lines[0];
        // The tab lands at 720 twips, absorbing the counted extra before it.
        assert_eq!(line.width(), twips(720 + 720));
        assert_eq!(
            line.fit_width(),
            line.width() + Length::from_units(3 * 1_191)
        );
        // Prefix before a hanging mark excludes the mark's advance and counted extra.
        assert_eq!(
            line.fit_end_of(line.written() - 1),
            twips(720 + 480) + Length::from_units(2 * 1_191)
        );
    }

    #[test]
    fn restores_split_punctuation_kerning_at_line_end() {
        let pt = |n: i64| Length::from_units(n * Length::UNITS_PER_POINT);
        let mk = |ch: char, adv: i64, half: crate::text::PunctuationHalf, auto: i64| {
            let mut g = Glyph::plain(FaceIndex::nth(0), ch);
            g.advance = pt(adv);
            g.punctuation_half = half;
            g.auto_space = pt(auto);
            Piece::Glyph(g)
        };
        let end_glyph = |pieces: &[Piece], f: &Frame| {
            let lines = break_lines(pieces, f);
            assert_eq!(lines.len(), 2);
            match lines[0].placed[1].piece {
                Piece::Glyph(g) => g,
                _ => panic!("expected trailing glyph"),
            }
        };
        let closed_pieces = vec![
            mk('甲', 12, crate::text::PunctuationHalf::Open, 0),
            mk(
                '、',
                6,
                crate::text::PunctuationHalf::ClosedShortened {
                    taken: pt(6),
                    reopen: true,
                },
                -6,
            ),
            mk('“', 12, crate::text::PunctuationHalf::Open, 0),
            mk('乙', 12, crate::text::PunctuationHalf::Open, 0),
        ];
        let m15 = Frame {
            kinsoku: Some(super::Kinsoku::of(super::EastAsianScript::Simplified)),
            ..frame(pt(30).units())
        };
        let end_m15 = end_glyph(&closed_pieces, &m15);
        assert_eq!(
            (
                end_m15.advance,
                end_m15.auto_space,
                end_m15.punctuation_half
            ),
            (pt(12), Length::ZERO, crate::text::PunctuationHalf::Open)
        );

        let m14 = Frame {
            kinsoku: Some(super::Kinsoku::of(super::EastAsianScript::Simplified)),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks: super::BlankMarks::All,
                trailing_trim: super::TrailingTrim::Closing,
                cap: super::ShrinkCap::Line,
            }),
            ..frame(pt(30).units())
        };
        assert_eq!(end_glyph(&closed_pieces, &m14).advance, pt(6));

        let open_pieces = vec![
            mk('甲', 12, crate::text::PunctuationHalf::Open, 0),
            mk(
                '。',
                6,
                crate::text::PunctuationHalf::OpenShortened(pt(6)),
                -6,
            ),
            mk('（', 12, crate::text::PunctuationHalf::Closed, 0),
            mk('乙', 12, crate::text::PunctuationHalf::Open, 0),
        ];
        let end_open = end_glyph(&open_pieces, &m14);
        assert_eq!(
            (
                end_open.advance,
                end_open.auto_space,
                end_open.punctuation_half
            ),
            (pt(12), Length::ZERO, crate::text::PunctuationHalf::Open)
        );
    }

    #[test]
    fn kerned_pair_includes_simplified_middle_dot() {
        use super::EastAsianScript::{Simplified, Traditional};
        assert_eq!(
            super::kerned_pair('）', '\u{00B7}', Some(Simplified)),
            Some(super::KernedMark::Left)
        );
        assert_eq!(
            super::kerned_pair('\u{00B7}', '（', Some(Simplified)),
            Some(super::KernedMark::Right)
        );
        assert_eq!(
            super::kerned_pair('）', '\u{00B7}', Some(Traditional)),
            None
        );
        assert_eq!(
            super::kerned_pair('\u{00B7}', '（', Some(Traditional)),
            None
        );
    }

    #[test]
    fn word_overflow_keep_whole_preserves_unbreakable_words_and_fixed_dash_spaces() {
        let mk = |ch: char, adv: i64, space: crate::text::SpaceKind| {
            let mut g = crate::text::Glyph::plain(FaceIndex::nth(0), ch);
            g.advance = Length::from_units(adv);
            g.space = space;
            Piece::Glyph(g)
        };
        let texts = |pieces: &[Piece], f: &Frame| -> Vec<String> {
            break_lines(pieces, f)
                .into_iter()
                .map(|line| {
                    line.placed
                        .iter()
                        .filter_map(|p| match p.piece {
                            Piece::Glyph(g) => Some(g.ch),
                            _ => None,
                        })
                        .collect()
                })
                .collect()
        };
        let keep = Frame {
            word_overflow: super::WordOverflow::KeepWhole,
            ..frame(150)
        };
        let digits = [
            mk('1', 100, crate::text::SpaceKind::Free),
            mk('0', 100, crate::text::SpaceKind::Free),
        ];
        assert_eq!(texts(&digits, &keep), ["10"]);
        assert_eq!(texts(&digits, &frame(150)), ["1", "0"]);

        let in_dashes = [
            mk('-', 60, crate::text::SpaceKind::Free),
            mk(' ', 100, crate::text::SpaceKind::Fixed),
            mk('1', 100, crate::text::SpaceKind::Free),
            mk('0', 100, crate::text::SpaceKind::Free),
            mk(' ', 100, crate::text::SpaceKind::Fixed),
            mk('-', 60, crate::text::SpaceKind::Free),
        ];
        assert_eq!(texts(&in_dashes, &keep), ["- 10 -"]);
    }

    #[test]
    fn simplified_middle_dot_blank_half_and_ea_em_dash_breaking() {
        assert!(super::BlankMarks::All.closing('\u{00B7}'));
        assert!(!super::BlankMarks::Traditional.closing('\u{00B7}'));
        assert!(!super::BlankMarks::Japanese.closing('\u{00B7}'));

        let mk_seq = |side: crate::text::FontSide| -> Vec<Piece> {
            "aaaa\u{2014}bbbb"
                .chars()
                .map(|ch| {
                    let mut g = Glyph::plain(FaceIndex::nth(0), ch);
                    if ch == '\u{2014}' {
                        g.side = side;
                    }
                    Piece::Glyph(g)
                })
                .collect()
        };
        let cn_m14 = Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::of(
                crate::props::EastAsianScript::Simplified,
            )),
            breaking: super::LineBreaking {
                dash_break: super::DashBreak::HyphenAndEnDash,
                ..super::LineBreaking::default()
            },
            ..frame(50)
        };
        // EA-routed em dash breaks after (and before at width 45) even under HyphenAndEnDash;
        // Latin-side em dash stays whole and overflows onto a single split line.
        assert_eq!(
            texts(&break_lines(
                &mk_seq(crate::text::FontSide::EastAsian),
                &cn_m14
            )),
            ["aaaa\u{2014}", "bbbb"]
        );
        let cn_m14_narrow = Frame {
            width: Length::from_units(45),
            first_width: Length::from_units(45),
            ..cn_m14
        };
        assert_eq!(
            texts(&break_lines(
                &mk_seq(crate::text::FontSide::EastAsian),
                &cn_m14_narrow
            )),
            ["aaaa", "\u{2014}", "bbbb"]
        );

        // Non-BMP Mathematical Alphanumeric Symbols (U+1D445) are not EA cells even when hinted.
        let mut math_r = Glyph::plain(FaceIndex::nth(0), '\u{1D445}');
        math_r.side = crate::text::FontSide::EastAsian;
        assert!(!math_r.is_east_asian_cell());
    }

    #[test]
    fn line_cap_treats_ea_symbol_and_adjacent_digits_as_one_compression_unit() {
        let mk_glyph = |ch: char, adv: i64, ea_hint: bool| {
            let mut g = Glyph::plain(FaceIndex::nth(0), ch);
            g.advance = Length::from_units(adv);
            if ea_hint {
                g.side = crate::text::FontSide::EastAsian;
            }
            Piece::Glyph(g)
        };
        let line_cap = |w: i64| Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::of(
                crate::props::EastAsianScript::Simplified,
            )),
            punctuation: Some(super::Compression {
                ratio: 32,
                marks: super::BlankMarks::All,
                trailing_trim: super::TrailingTrim::None,
                cap: super::ShrinkCap::Line,
            }),
            ..frame(w)
        };
        // Q1: "（2）甲，甲X28" (width 12+6+12+12+12+12+12+6+6 = 90; two inner halves = 12).
        // At width 81 (over=9 > 6): X='甲' wraps "28", X='≥' (EA-slot) fits "≥28" whole!
        let build_q1 = |x: char, ea_hint: bool| {
            vec![
                mk_glyph('（', 12, false),
                mk_glyph('2', 6, false),
                mk_glyph('）', 12, false),
                mk_glyph('甲', 12, false),
                mk_glyph('，', 12, false),
                mk_glyph('甲', 12, false),
                mk_glyph(x, 12, ea_hint),
                mk_glyph('2', 6, false),
                mk_glyph('8', 6, false),
            ]
        };
        assert_eq!(
            texts(&break_lines(&build_q1('甲', false), &line_cap(81))),
            ["（2）甲，甲甲", "28"]
        );
        assert_eq!(
            texts(&break_lines(&build_q1('\u{2265}', true), &line_cap(81))),
            ["（2）甲，甲\u{2265}28"]
        );

        // Q2: "（一）甲，≧2" (12*5=60 before ≧; at width 69, ≧ alone overflows by 3<=6,
        // but ≧2 overflows by 9 > reach(18-12=6) so ≧2 wraps whole, whereas ≧甲 fits ≧).
        let build_q2 = |tail: char, tail_adv: i64| {
            vec![
                mk_glyph('（', 12, false),
                mk_glyph('一', 12, false),
                mk_glyph('）', 12, false),
                mk_glyph('甲', 12, false),
                mk_glyph('，', 12, false),
                mk_glyph('\u{2267}', 12, true),
                mk_glyph(tail, tail_adv, false),
            ]
        };
        assert_eq!(
            texts(&break_lines(&build_q2('2', 6), &line_cap(69))),
            ["（一）甲，", "\u{2267}2"]
        );
        assert_eq!(
            texts(&break_lines(&build_q2('甲', 12), &line_cap(69))),
            ["（一）甲，\u{2267}", "甲"]
        );
    }

    #[test]
    fn mode15_hanging_punctuation_uses_unified_elasticity_and_inside_cap() {
        use crate::kinsoku::Kinsoku;
        use crate::props::EastAsianScript;

        let mk_cjk = |s: &str| -> Vec<Piece> {
            s.chars()
                .map(|ch| {
                    let mut g = Glyph::plain(FaceIndex::nth(0), ch);
                    g.advance = Length::from_units(120);
                    Piece::Glyph(g)
                })
                .collect()
        };
        let check = |text: &str,
                     width: i64,
                     script: EastAsianScript,
                     marks: super::BlankMarks,
                     want_written: usize,
                     want_hung: bool| {
            let f = Frame {
                kinsoku: Some(Kinsoku::of(script)),
                overflow_punct: super::OverflowPunct::Hang,
                punctuation: Some(super::Compression {
                    ratio: 32,
                    marks,
                    trailing_trim: super::TrailingTrim::None,
                    cap: super::ShrinkCap::EachHalf,
                }),
                ..frame(width)
            };
            let lines = break_lines(&mk_cjk(text), &f);
            assert_eq!(
                (lines[0].written(), lines[0].hung),
                (want_written, want_hung)
            );
        };

        // zh-CN: 2 inner commas (120 inner cap) + trailing 。 (240 hang cap, 180 inside cap).
        let cn = "甲乙丙丁戊己，庚辛壬癸甲乙丙丁，戊己庚辛壬癸甲乙。丙";
        check(
            cn,
            2795,
            EastAsianScript::Simplified,
            super::BlankMarks::All,
            23,
            false,
        );
        check(
            cn,
            2800,
            EastAsianScript::Simplified,
            super::BlankMarks::All,
            25,
            true,
        );
        check(
            cn,
            2820,
            EastAsianScript::Simplified,
            super::BlankMarks::All,
            25,
            false,
        );

        // zh-TW centered mark: 1 inner colon (60) + trailing ， (180 hang cap, 120 inside cap).
        let tw = "甲乙丙丁：戊己庚辛壬癸甲乙丙丁戊己庚辛壬癸甲乙，丙";
        check(
            tw,
            2680,
            EastAsianScript::Traditional,
            super::BlankMarks::Traditional,
            22,
            false,
        );
        check(
            tw,
            2700,
            EastAsianScript::Traditional,
            super::BlankMarks::Traditional,
            24,
            true,
        );
        check(
            tw,
            2760,
            EastAsianScript::Traditional,
            super::BlankMarks::Traditional,
            24,
            false,
        );
    }

    #[test]
    fn kinsoku_joins_spaces_before_no_start_and_after_no_end() {
        use crate::kinsoku::Kinsoku;
        use crate::props::EastAsianScript;

        let mk = |s: &str| -> Vec<Piece> {
            s.chars()
                .map(|ch| {
                    let mut g = Glyph::plain(FaceIndex::nth(0), ch);
                    g.advance = Length::from_units(if ch.is_ascii() || ch == '\u{00A0}' {
                        60
                    } else {
                        120
                    });
                    Piece::Glyph(g)
                })
                .collect()
        };
        let cn = Frame {
            kinsoku: Some(Kinsoku::of(EastAsianScript::Simplified)),
            joined_spaces: JoinedSpaces::NoBreakSpace,
            ..frame(660)
        };
        let free = Frame {
            kinsoku: Some(Kinsoku::FREE),
            joined_spaces: JoinedSpaces::NoBreakSpace,
            ..frame(660)
        };
        assert_eq!(
            texts(&break_lines(&mk("甲乙丙丁：   。戊"), &cn)),
            ["甲乙丙", "丁：   。戊"]
        );
        assert_eq!(
            texts(&break_lines(&mk("甲乙丙丁：   。戊"), &free)),
            ["甲乙丙丁：   ", "。戊"]
        );
        assert_eq!(
            texts(&break_lines(&mk("甲乙丙丁：   戊己"), &cn)),
            ["甲乙丙丁：   ", "戊己"]
        );
        assert_eq!(
            texts(&break_lines(&mk("甲乙丙丁（ abcdef"), &cn)),
            ["甲乙丙丁", "（ abcdef"]
        );
        assert_eq!(
            texts(&break_lines(&mk("甲乙丙丁（ abcdef"), &free)),
            ["甲乙丙丁（ ", "abcdef"]
        );
        assert_eq!(
            texts(&break_lines(&mk("甲乙丙项。 \u{00A0}（ab"), &cn)),
            ["甲乙丙", "项。 \u{00A0}（ab"]
        );
    }

    #[test]
    fn splits_overlong_unbroken_word_into_exact_lines() {
        // 32,768 unbroken glyphs in a 10-glyph frame split into 3,276 full lines + 1 tail line.
        let long = glyphs(&"a".repeat(32_768));
        let lines = break_lines(&long, &frame(100));
        assert_eq!(lines.len(), 3_277);
        assert!(lines[..3_276].iter().all(|line| {
            line.placed.len() == 10
                && line.width() == Length::from_units(100)
                && line.end == LineEnd::Split
        }));
        let last = lines.last().expect("final line");
        assert_eq!(
            (last.placed.len(), last.width(), last.end),
            (8, Length::from_units(80), LineEnd::Wrap)
        );
    }

    #[test]
    fn splits_overlong_words_with_spaces_borders_and_hanging_punct() {
        let trailing = glyphs(&format!("{}   ", "a".repeat(35)));
        let trailing_lines = break_lines(&trailing, &frame(100));
        assert_eq!(
            (texts(&trailing_lines), trailing_lines[3].width()),
            (
                vec![
                    "aaaaaaaaaa".to_string(),
                    "aaaaaaaaaa".to_string(),
                    "aaaaaaaaaa".to_string(),
                    "aaaaa   ".to_string(),
                ],
                Length::from_units(50),
            )
        );

        let joined_frame = Frame {
            joined_spaces: JoinedSpaces::NoBreakSpace,
            ..frame(100)
        };
        let joined_word = glyphs(&format!(
            "{} {}",
            "\u{00A0}".repeat(25),
            "\u{00A0}".repeat(14)
        ));
        let joined_lines = break_lines(&joined_word, &joined_frame);
        let joined_counts: Vec<usize> = joined_lines.iter().map(|l| l.placed.len()).collect();
        assert_eq!(
            (joined_counts, Line::pieces(&joined_lines)),
            (vec![10, 10, 10, 10], joined_word)
        );

        let hang_frame = Frame {
            kinsoku: Some(crate::kinsoku::Kinsoku::of(
                crate::props::EastAsianScript::Simplified,
            )),
            overflow_punct: super::OverflowPunct::Hang,
            ..frame(100)
        };
        let hanging = glyphs(&format!("{}，", "a".repeat(30)));
        assert_eq!(
            texts(&break_lines(&hanging, &hang_frame)),
            ["aaaaaaaaaa", "aaaaaaaaaa", "aaaaaaaaaa，"]
        );

        let border_id = crate::text::RunBorderIndex::from_slot(0).expect("border slot");
        let bordered: Vec<Piece> = glyphs(&"a".repeat(25))
            .into_iter()
            .map(|piece| match piece {
                Piece::Glyph(mut g) => {
                    g.run_border = Some((border_id, Length::from_units(10)));
                    Piece::Glyph(g)
                }
                other => other,
            })
            .collect();
        let bordered_lines = break_lines(&bordered, &frame(100));
        assert_eq!(
            (
                texts(&bordered_lines),
                bordered_lines[0].width(),
                bordered_lines[3].width(),
            ),
            (
                vec![
                    "|aaaaaaaa|".to_string(),
                    "|aaaaaaaa|".to_string(),
                    "|aaaaaaaa|".to_string(),
                    "|a|".to_string(),
                ],
                Length::from_units(100),
                Length::from_units(30),
            )
        );
    }

    #[test]
    fn preserves_first_line_width_after_many_leading_page_breaks() {
        let mut pieces = vec![Piece::PageBreak; 2_048];
        pieces.extend(glyphs("aaaa bbbb"));
        let none = break_lines(&pieces, &narrow_first(LeadingBreaks::None));
        assert_eq!(none.len(), 2_049);
        assert_eq!(Line::first_index(&none, LeadingBreaks::None), 0);
        assert_eq!(texts(&none[2_048..]), ["aaaa bbbb"]);

        let all = break_lines(&pieces, &narrow_first(LeadingBreaks::All));
        assert_eq!(all.len(), 2_050);
        assert_eq!(Line::first_index(&all, LeadingBreaks::All), 2_048);
        assert_eq!(texts(&all[2_048..]), ["aaaa ", "bbbb"]);
    }
}
