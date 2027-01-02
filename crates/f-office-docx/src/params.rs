//! The parameter registry: every number that the DOCX layout uses, except 0, 1 and 2, array
//! lengths and indexes, and the unit conversions of `f-office-units`.
//!
//! The doc comment of each constant says what the value is and ends with its unit and its
//! status. The statuses are:
//!
//! - `specified`: ECMA-376 or another specification gives the value.
//! - `derived`: it follows from font data, units or other parameters.
//! - `measured`: Word's pages confirm its exact value.
//! - `fitted`: empirical target-matching value.
//! - `unknown`: observed target behavior without a documented derivation.
//! - `limit`: a value of F-Office itself that does not model Word, such as the deepest chain of
//!   styles that it follows or a default for a table that a font lacks.

use f_office_drawingml::pattern::PatternPreset;
use f_office_units::Length;
use f_office_units::scale::{HALF_POINTS_PER_POINT, PERCENT, THOUSANDTHS};

use f_office_paint::Rgb;
use f_office_paint::paper_forms::{ClassRule, PaperForm};

use crate::mode::CompatibilityMode;

/// A length of `points` points.
const fn points(points: i64) -> Length {
    Length::from_units(points * Length::UNITS_PER_POINT)
}

/// A length of `parts` of a point, a point in `per_point` parts, rounded toward zero.
const fn point_parts(parts: i64, per_point: i64) -> Length {
    Length::from_units(parts * Length::UNITS_PER_POINT / per_point)
}

/// A length of `twips` twips.
const fn twips(twips: i64) -> Length {
    Length::from_units(twips * Length::UNITS_PER_TWIP)
}

/// A length of `emus` EMUs.
const fn emus(emus: i64) -> Length {
    Length::from_units(emus * Length::UNITS_PER_EMU)
}

// Compatibility modes and Word's defaults.

/// The number of compatibility mode 14, Word 2010's, in the setting `compatibilityMode`. A
/// smaller number, and a document without the setting, is a mode below 14.
///
/// - unit: value of the setting
/// - status: specified
pub const MODE_14_NUMBER: u32 = 14;

/// The number of compatibility mode 15, Word 2013's, in the setting `compatibilityMode`. A
/// larger number acts as this mode.
///
/// - unit: value of the setting
/// - status: specified
pub const MODE_15_NUMBER: u32 = 15;

/// The thick band's share relative to the thin band and gap of an asymmetric
/// DrawingML compound line. The full stated width contains all three parts.
///
/// - unit: parts of the thin band
/// - status: measured
pub const COMPOUND_LINE_THICK_PARTS: i64 = 3;

/// The compatibility mode of Word 2010, from which Word for Windows fills a highlight in the
/// colors of `SIX_WEB_HIGHLIGHT_COLORS`; in the modes before it, and without a mode, it takes
/// those of `HIGHLIGHT_COLORS`.
///
/// - unit: compatibility mode
/// - status: measured
pub const WEB_HIGHLIGHT_MODE: CompatibilityMode = CompatibilityMode::Mode14;

/// The compatibility mode of Word 2010, from which Word joins standard ligatures that a run
/// turns on.
///
/// - unit: compatibility mode
/// - status: specified
pub const LIGATURE_MODE: CompatibilityMode = CompatibilityMode::Mode14;

/// The compatibility mode of Word 2010, from which a joined space run, a run of white space
/// that holds a no-break space, keeps the words on both of its sides on one line. Before it,
/// and in a document that names no mode, a line may break after the run's plain spaces.
///
/// - unit: compatibility mode
/// - status: measured
pub const JOINED_SPACE_MODE: CompatibilityMode = CompatibilityMode::Mode14;

/// The compatibility mode of Word 2010, from which `w:wordWrap` set off breaks inside words.
/// Before it, and in a document that names no mode, words stay whole at spaces even when
/// `w:wordWrap` is off.
///
/// - unit: compatibility mode
/// - status: measured
pub const WORD_WRAP_MODE: CompatibilityMode = CompatibilityMode::Mode14;

/// The compatibility mode of Word 2013, from which the text after a tab to a right, center or
/// decimal stop at or past the line's end ends at most at its limit where the target's quirk
/// `AlignedTabOverrun` says so. Before it, and in a document that names no mode, such text keeps
/// its place at the stop, and its line runs on to where it ends; a stop before the line's end
/// takes the limit in every mode.
///
/// - unit: compatibility mode
/// - status: measured
pub const ALIGNED_TAB_PAST_END_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a tab to a custom left stop past the line's
/// end starts the next line and ends there at the line's end, where the target's quirk
/// `LeftStopPastEnd` says so. Before it, and in a document that names no mode, such a tab goes to
/// its stop on its own line.
///
/// - unit: compatibility mode
/// - status: measured
pub const LEFT_STOP_PAST_END_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// How far from the column edge a line runs on, before compatibility mode
/// `LEFT_STOP_PAST_END_MODE` and in a document that names no mode, after a tab to a stop past the
/// line's end, where the target's quirk `TabPastEndBefore15` says so: 22 inches. A word that
/// would end past it starts the next line; a left indent does not move it.
///
/// - unit: twips from the column edge
/// - status: measured
pub const PAST_END_LINE_LIMIT: Length = twips(31_680);

/// The compatibility mode of Word 2013, from which default tab stops at negative horizontal
/// offsets (`from < 0`, e.g. under a negative left or first-line indent) compute `(from / step) *
/// step` truncated toward zero without adding one step, so exact negative multiples yield zero
/// advance. Before it, and in a document that names no mode, default stops use Euclidean floor
/// division plus one step so every default tab advances strictly past `from`.
///
/// - unit: compatibility mode
/// - status: measured
pub const NEGATIVE_DEFAULT_TAB_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a paragraph that starts with page breaks
/// and holds more after them starts its first line after the first of the breaks, where the
/// target's quirk `LeadingPageBreak` says so. Before it, and in a document that names no mode,
/// the first line comes after all of them.
///
/// - unit: compatibility mode
/// - status: measured
pub const LEADING_BREAK_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which Word lays out a paragraph's text in pieces
/// of [`TEXT_PIECE_LENGTH`] characters. Before it, and in a document that names no mode, the
/// pieces are [`OLD_MODE_TEXT_PIECE_LENGTH`] characters long.
///
/// - unit: compatibility mode
/// - status: measured
pub const TEXT_PIECE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which Word does not read the setting
/// `w:doNotUseIndentAsNumberingTabStop`. Before it, and in a document that names no mode, the
/// setting puts the left indent after the custom tab stops for the tab after a list label.
///
/// - unit: compatibility mode
/// - status: measured
pub const NUMBERING_INDENT_SETTING_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which the outer edge of a table's left border, and not the
/// text of its first cell, sits at the table indent.
///
/// - unit: compatibility mode
/// - status: specified
pub const EDGE_ALIGNED_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which justified lines shrink their spaces.
///
/// - unit: compatibility mode
/// - status: specified
pub const COMPRESSING_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which a line under `compressPunctuation` stops trimming the
/// trailing blank right half (`0.5 em`) of a closing punctuation mark at line end. Before this
/// mode (compatibility modes 14 and earlier), any line whose trailing character is an unsplit
/// full-width closing mark fits when removing half that mark's advance brings the line within
/// width, regardless of alignment or `w:overflowPunct`.
///
/// - unit: compatibility mode
/// - status: measured
pub const TRAILING_PUNCTUATION_TRIM_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which hanging punctuation (`w:overflowPunct`) applies only to
/// justified paragraphs outside table cells. Before this mode (compatibility modes 14 and
/// earlier), hanging punctuation applies across all paragraph alignments (`left`, `center`,
/// `right`, `both`) outside table cells whenever `w:docDefaults` names an East Asian font.
///
/// - unit: compatibility mode
/// - status: measured
pub const HANGING_PUNCTUATION_JUSTIFIED_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which the edge check of right-edge steps, on a target that
/// counts Word's shares of a justified line's free space (`EdgeShares::ExactFree`), rounds the
/// sum of the shares up to a glyph toward zero to whole parts of [`SHARE_PARTS_PER_POINT`]. In
/// an earlier mode, it rounds the line's free space to the nearest whole part, gives each
/// stretched space an equal share of those parts toward zero, and one part more to each of the
/// first spaces, as many as the equal shares leave.
///
/// - unit: compatibility mode
/// - status: measured
pub const SUMMED_SHARE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which the stretched spaces of a filled justified line take
/// the shares of its free space that the quirk `StretchedSpaceShare` says. In an earlier mode,
/// each stretched space takes the same share.
///
/// - unit: compatibility mode
/// - status: measured
pub const WIDTH_SHARE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which a justified line keeps the width of every no-break
/// space. In an earlier mode, a no-break space takes the share of a plain space where the quirk
/// `NoBreakSpaceShare` says.
///
/// - unit: compatibility mode
/// - status: measured
pub const NO_BREAK_SHARE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which a space or another neutral of a run without complex
/// script formatting stays in the Arabic text of its run where the styles part has no
/// `w:rPrDefault`. In an earlier mode it leaves where the quirk `ArabicStretchNeutrals` says.
///
/// - unit: compatibility mode
/// - status: measured
pub const ARABIC_NEUTRAL_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which Word drops wrapped trailing spaces between
/// right-to-left letters in runs without `w:rtl` (UAX #9 rule L1) instead of keeping them at
/// right-to-left level when the line also holds left-to-right text.
///
/// - unit: compatibility mode
/// - status: measured
pub const RTL_WRAP_SPACE_DROP_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which Word keeps the far-side cell margin (the right margin
/// for `btLr` and the left margin for `tbRl`) when aligning turned table-cell content across the
/// cell. In earlier modes, the far-side margin beyond half the far-side border width (or the full
/// far-side margin in spaced tables) is added back to the alignment room.
///
/// - unit: compatibility mode
/// - status: measured
pub const TURNED_FAR_MARGIN_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The lowest compatibility mode in which a justified line of a paragraph aligned `lowKashida`
/// no longer lengthens one joint of each of its last words that can take a kashida, where the
/// quirk `KashidaJustification` says so: from it, the line lengthens its joints after a seen,
/// sheen, sad or dad first, where the quirk `SeenKashidas` says so.
///
/// - unit: compatibility mode
/// - status: measured
pub const KASHIDA_WORDS_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The widest kashida after a seen, sheen, sad or dad of a justified line of a paragraph aligned
/// `lowKashida` from `KASHIDA_WORDS_MODE`, where the quirk `SeenKashidas` says so, in widths of a
/// space of the joint's face at its size, rounded to whole dots.
///
/// - unit: space widths
/// - status: measured
pub const SEEN_KASHIDA_SPACES: i64 = 3;

/// How many times what each stretched space widens a kashida before an alef or a heh that ends
/// a joined group takes, of the room that the kashidas after a seen, sheen, sad or dad leave in a
/// justified line of a paragraph aligned `lowKashida` from `KASHIDA_WORDS_MODE`, where the quirk
/// `SeenKashidas` says so.
///
/// - unit: space shares
/// - status: fitted
pub const FINAL_KASHIDA_SHARE: i64 = 3;

/// How many gaps between words each letter joint that does not follow a seen, sheen, sad or dad
/// counts as, beside the spaces, in the stretch per gap that a justified line of a paragraph
/// aligned `lowKashida` from `KASHIDA_WORDS_MODE` would need without one more word, where the
/// quirk `SeenKashidas` says so: the line takes that word by shrinking its spaces only while each
/// shrinks by at most the share `NEXT_WORD_STRETCH_SHARE` of that stretch.
///
/// - unit: gaps
/// - status: fitted
pub const NEXT_WORD_JOINT_GAPS: i64 = 3;

/// How many gaps between words each letter joint after a seen, sheen, sad or dad counts as in
/// the stretch per gap of `NEXT_WORD_JOINT_GAPS`.
///
/// - unit: gaps
/// - status: fitted
pub const NEXT_WORD_SEEN_JOINT_GAPS: i64 = 9;

/// The lowest compatibility mode in which automatic hyphenation ignores the hyphenation zone
/// and keeps [`HYPHEN_LEAST_AFTER`] letters after a point. Before it, a word that does not fit
/// is hyphenated only when the room that the line leaves for it is wider than the zone, and a
/// point keeps [`OLDER_HYPHEN_LEAST_AFTER`] letters after it.
///
/// - unit: compatibility mode
/// - status: measured
pub const HYPHENATION_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The fewest letters that automatic hyphenation leaves before a point.
///
/// - unit: letters
/// - status: measured
pub const HYPHEN_LEAST_BEFORE: usize = 2;

/// The fewest letters that automatic hyphenation leaves after a point from
/// [`HYPHENATION_MODE`].
///
/// - unit: letters
/// - status: measured
pub const HYPHEN_LEAST_AFTER: usize = 3;

/// The fewest letters that automatic hyphenation leaves after a point before
/// [`HYPHENATION_MODE`].
///
/// - unit: letters
/// - status: measured
pub const OLDER_HYPHEN_LEAST_AFTER: usize = 2;

/// The space after a paragraph when the styles have no default paragraph properties, as in
/// Word's own default template: 8 pt.
///
/// - unit: twips
/// - status: fitted
pub const DEFAULT_SPACE_AFTER: i64 = 160;

/// The line spacing when the styles have no default paragraph properties, as in Word's own
/// default template: 278/240 of a line.
///
/// - unit: 240ths of a line
/// - status: fitted
pub const DEFAULT_LINE_SPACING: i64 = 278;

/// The largest multiple of automatic line spacing that the reader takes, from `w:line` with
/// `w:lineRule="auto"` or from a DrawingML share of a line: 256 lines. A larger multiple reads
/// as the limit, and a multiple below its negative as its negative, with the warning
/// `limit-reached` (`Limit::LineMultiple`), so that a line of that multiple of the single line
/// of any face, at any size that the reader takes, stays a length. A bound of the work, not a
/// measure of Word: what Word does with such a multiple, or with a negative one, is not
/// measured.
///
/// - unit: 240ths of a line
/// - status: limit
pub const MAX_LINE_MULTIPLE: i64 = 61_440;

/// The distance between default tab stops when the settings give none (ECMA-376 Part 1,
/// 17.15.1.25).
///
/// - unit: twips
/// - status: specified
pub const DEFAULT_TAB_DISTANCE: i64 = 720;

/// The hyphenation zone when the settings turn automatic hyphenation on and give no zone
/// (ECMA-376 Part 1, 17.15.1.53).
///
/// - unit: twips
/// - status: specified
pub const DEFAULT_HYPHENATION_ZONE: i64 = 360;

/// The deepest chain of `w:basedOn` styles that F-Office follows, which stops a chain that
/// loops.
///
/// - unit: styles
/// - status: limit
pub const MAX_STYLE_CHAIN: usize = 32;

// Charts.

/// The gap between the clusters of a bar chart without `c:gapWidth`, as a percentage of a
/// bar's width (ECMA-376 Part 1, 21.2.2.75).
///
/// - unit: percent of a bar
/// - status: specified
pub const CHART_GAP_WIDTH: i64 = 150;

/// How far the bars of a cluster overlap without `c:overlap`, as a percentage of a bar's
/// width (ECMA-376 Part 1, 21.2.2.131).
///
/// - unit: percent of a bar
/// - status: specified
pub const CHART_OVERLAP: i64 = 0;

/// The gap in depth in front of and behind the columns of a 3-D bar chart that does not write
/// one (`c:gapDepth`, ECMA-376 Part 1, the default of `ST_GapAmount`), in percent of a
/// column's depth.
///
/// - unit: percent
/// - status: specified
pub const CHART_GAP_DEPTH: i64 = 150;

/// The depth of a 3-D chart that does not write one (`c:depthPercent`, ECMA-376 Part 1, the
/// default of `ST_DepthPercent`), in percent of its base: of a column's width for a
/// 3-D column chart.
///
/// - unit: percent
/// - status: specified
pub const CHART_DEPTH_PERCENT: i64 = 100;

/// The smallest and the largest depth of a 3-D chart (`c:depthPercent`, ECMA-376 Part 1, the
/// bounds of `ST_DepthPercent`), in percent of its base.
///
/// - unit: percent
/// - status: specified
pub const CHART_DEPTH_PERCENTS: (i64, i64) = (20, 2_000);

/// The smallest and the largest height of a 3-D chart (`c:hPercent`, ECMA-376 Part 1, §21.2.2.79,
/// the bounds of `ST_HPercent`), in percent of its base width.
///
/// - unit: percent
/// - status: specified
pub const CHART_HEIGHT_PERCENTS: (i64, i64) = (5, 500);

/// The largest gap in depth in front of and behind the columns of a 3-D bar chart
/// (`c:gapDepth`, ECMA-376 Part 1, the largest `ST_GapAmount`), in percent of a column's depth.
///
/// - unit: percent
/// - status: specified
pub const CHART_LARGEST_GAP: i64 = 500;

/// The major units that a value axis' automatic scale chooses from: these times a power of
/// ten.
///
/// - unit: multiples of a power of ten
/// - status: measured
pub const CHART_AXIS_UNITS: [i64; 3] = [1, 2, 5];

/// The headroom of a value axis' automatic scale: its top is at least the largest value times
/// this.
///
/// - unit: thousandths of the largest value
/// - status: measured
pub const CHART_AXIS_HEADROOM: i64 = 1_050;

/// Ratio `[numerator, denominator]` (`5/6`) above which an unstacked automatic value axis whose
/// values all share a sign moves its inner bound away from zero (`least - span / 2` for positive
/// data, `most + span / 2` for negative data) instead of anchoring at zero.
///
/// - unit: ratio `[numerator, denominator]`
/// - status: measured
pub const CHART_AXIS_NONZERO_RATIO: [i64; 2] = [5, 6];

/// The most major units from zero to the top of a value axis' automatic scale.
///
/// - unit: major units
/// - status: measured
pub const CHART_AXIS_STEPS: i64 = 10;

/// The part of a plot area's height that the value labels of an automatic scale leave free
/// where the count of major units is limited by the labels' lines: n units fit when n of the
/// labels' single lines fit the plot area's height less this.
///
/// - unit: points
/// - status: measured
pub const CHART_AXIS_LABEL_ROOM: Length = points(10);

/// The single lines of the chart text, beyond one for each major unit, that the plot area must
/// hold where the count of major units of a deleted value axis is limited: n units fit when
/// n plus this many lines of the chart text fit the height of the plot area without category
/// labels below it.
///
/// - unit: lines
/// - status: measured
pub const CHART_DELETED_AXIS_LINES: i64 = 2;

/// The largest power of ten, up or down, that the digits of a cached chart value may carry. A
/// value beyond it does not read, so its chart keeps its empty frame. The 17 digits of a double
/// carry a power from about -340 to 292, so the limit holds every value that a double can hold.
///
/// - unit: powers of ten
/// - status: limit
pub const CHART_EXPONENT_LIMIT: i64 = 350;

/// The significant digits of a chart value divided by a display unit that is not a power of
/// ten, rounded half away from zero: the 17 digits that always tell two doubles apart, so that
/// the quotient is the double that Word divides to, read as decimal.
///
/// - unit: decimal digits
/// - status: derived
pub const CHART_QUOTIENT_DIGITS: u32 = 17;

/// The significant digits of a value that a chart label keeps before its number format rounds
/// it: a value of a cache, written with 17 significant digits such as `1.0049999999999999`,
/// first rounds half away from zero to these, then to the format's decimals (`1.01` in `0.00`).
///
/// - unit: digits
/// - status: measured
pub const CHART_SIGNIFICANT_DIGITS: u32 = 15;

/// The most characters in which a chart's data label in General writes its value, its decimal
/// point counted and its minus sign not: one third writes `0.333333333` and minus one third
/// `-0.333333333`, and 123,456,789,012 writes `1.23457E+11`.
///
/// - unit: characters
/// - status: measured
pub const CHART_GENERAL_CHARACTERS: usize = 11;

/// The most characters in which a value label of a chart's value axis in General writes its
/// value, its minus sign and its decimal point counted: 800,000,000 writes `800000000`, and
/// 1,000,000,000 `1E+09` and -300,000,000 `-3E+08`.
///
/// - unit: characters
/// - status: measured
pub const CHART_AXIS_GENERAL_CHARACTERS: usize = 9;

/// The fewest digits of the exponent of a chart label that General writes in scientific
/// notation: `1.6E+09`.
///
/// - unit: digits
/// - status: measured
pub const CHART_EXPONENT_DIGITS: u32 = 2;

/// The digits of each group of a whole part that a number format with a group separator writes
/// apart, the thousands separator of a format code (ECMA-376 Part 1, 18.8.31).
///
/// - unit: digits
/// - status: specified
pub const CHART_DIGIT_GROUP: usize = 3;

/// The sections of a number format code at most: for values above zero, below zero, zero and
/// text (ECMA-376 Part 1, 18.8.31).
///
/// - unit: sections
/// - status: specified
pub const CHART_FORMAT_SECTIONS: usize = 4;

/// The sections of a number format code that write numbers: for values above zero, below zero
/// and zero (ECMA-376 Part 1, 18.8.31).
///
/// - unit: sections
/// - status: specified
pub const CHART_NUMBER_SECTIONS: usize = 3;

/// The color of a chart label whose number format's section names `[Red]`: `FF0000`.
///
/// - unit: RGB
/// - status: measured
pub const CHART_FORMAT_RED: Rgb = Rgb {
    r: u8::MAX,
    g: 0,
    b: 0,
};

/// The size of a chart's text when neither the element's own text nor the chart space's text
/// (`c:txPr` of `c:chartSpace`) sets one: 10 pt (ECMA-376 Part 1, 21.2.3.46).
///
/// - unit: half-points
/// - status: specified
pub const CHART_TEXT_SIZE: i64 = 20;

/// The smallest size at which the text of a chart's title or of an axis title is kerned when
/// neither the title nor the chart space's text (`c:txPr` of `c:chartSpace`) writes `kern`:
/// 12 pt, as if it wrote `kern="1200"`.
///
/// - unit: half-points
/// - status: measured
pub const CHART_TITLE_KERN: i64 = 24;

/// The size of a chart title that writes none, in a chart that names its chart style in Word's
/// form (`c14:style`) and whose chart space's text writes no size, where the target draws a
/// title's text: 18 pt.
///
/// - unit: half-points
/// - status: measured
pub const CHART_STYLED_TITLE_SIZE: i64 = 36;

/// The scale of a chart title that writes no size relative to the chart space's text size `S`
/// (`c:chartSpace/c:txPr/a:p/a:pPr/a:defRPr/@sz`), where the target draws a title's text: `1.2`
/// (`6 / 5`), with and without a chart style.
///
/// - unit: ratio
/// - status: measured
pub const CHART_TITLE_TEXT_SCALE: (i64, i64) = (6, 5);

/// The gap between the end of a bar and the text box of its data label: 3.00 pt.
///
/// - unit: hundredths of a point
/// - status: fitted
pub const CHART_DATA_LABEL_GAP: Length = point_parts(300, PERCENT);

/// The minimum marker diameter used when offsetting a line chart's data label (`t`, `b`, `l`,
/// `r`, or default) from its point: 5 pt (matching OOXML's default marker size, so lines without
/// markers or with markers up to 5 pt offset by 2.5 pt + [`CHART_DATA_LABEL_GAP`], while larger
/// markers offset by half their size + [`CHART_DATA_LABEL_GAP`]).
///
/// - unit: points
/// - status: measured
pub const CHART_LINE_DATA_LABEL_MARKER_MIN: Length = points(5);

/// The insets of a data label's text box when its `a:bodyPr` gives none: 3 pt at the sides
/// and 1.5 pt above and below, the insets that Word writes for data labels.
///
/// - unit: EMU
/// - status: fitted
pub const CHART_DATA_LABEL_INSETS: (Length, Length) = (emus(38_100), emus(19_050));
/// The parts of the chart frame's width of which one, less a data label's left and right
/// insets, is the widest line of the label's text: a fifth.
///
/// - unit: parts of the frame's width
/// - status: measured
pub const CHART_LABEL_WRAP_PARTS: i64 = 5;
/// How much more than half its side lies left of the legend key that a data label shows, in the
/// label's line, which is centered as the label without a key: 0.82 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LABEL_KEY_LEAD: Length = point_parts(82, PERCENT);
/// How much more than half its side lies between the right edge of the legend key that a data
/// label shows and the start of the label's text: 2.30 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LABEL_KEY_GAP: Length = point_parts(230, PERCENT);
/// The highest major version (`AppVersion`, before its first dot) of Word whose documents read
/// a chart flag that they do not write as off: Word 2007's, 12. Word 14 and later read it as on;
/// no Word was numbered 13.
///
/// - unit: major version of `AppVersion`
/// - status: measured
pub const EARLY_WORD_VERSION: u32 = 12;

/// The tilt (`c:rotX`) and the turn (`c:rotY`), in degrees, that a 3-D column chart of a
/// document that Word 2007 or an earlier Word saved takes when its `c:view3D` does not write
/// them or writes them without a value: Word's default view.
///
/// - unit: degrees
/// - status: measured
pub const CHART_EARLY_WORD_VIEW: (i64, i64) = (15, 20);

/// The distance from the plot area's right edge to the chart frame's right edge.
///
/// - unit: points
/// - status: measured
pub const CHART_PLOT_RIGHT: Length = points(11);

/// The share of a pie's radius and [`CHART_PLOT_RIGHT`] that the pie keeps of them when its
/// data labels may stand outside the circle, as a numerator and a denominator: its radius
/// with that edge is this share of the largest circle's with it.
///
/// - unit: share
/// - status: measured
pub const CHART_PIE_OUTSIDE_LABEL_SHARE: (i64, i64) = (7, 8);

/// The default tilt (`c:rotX`) of a 3-D chart when `c:view3D` is omitted (ECMA-376 Part 1,
/// 21.2.2.157): 15 degrees.
///
/// - unit: degrees
/// - status: specified
pub const CHART_VIEW_DEFAULT_TILT: i64 = 15;
/// The default perspective of a chart's 3-D view (`c:perspective`, ECMA-376 Part 1,
/// 21.2.2.141), whose value is twice its field of view in degrees.
///
/// - unit: half degrees
/// - status: specified
pub const CHART_VIEW_DEFAULT_PERSPECTIVE: i64 = 30;

/// The largest perspective of a chart's 3-D view (`ST_Perspective`, ECMA-376 Part 1,
/// 21.2.3.32).
///
/// - unit: half degrees
/// - status: specified
pub const CHART_VIEW_LARGEST_PERSPECTIVE: i64 = 240;

/// The pixels of the picture of a 3-D pie's plot area for each inch of the plot area, across
/// and down.
///
/// - unit: pixels per inch
/// - status: measured
pub const CHART_PIE_3D_PIXELS_PER_INCH: i64 = 200;

/// The thickness of a 3-D pie as a share of its radius: a numerator and a denominator.
///
/// - unit: share
/// - status: measured
pub const CHART_PIE_3D_THICKNESS: (i64, i64) = (24, 100);

/// The room that the figure of a 3-D pie leaves at each side of its picture, as a share of
/// the picture's width or height: a numerator and a denominator.
///
/// - unit: share
/// - status: measured
pub const CHART_PIE_3D_MARGIN: (i64, i64) = (139, 10_000);

/// The pixels of the picture of a 3-D column chart for each inch of its box, across and down.
///
/// - unit: pixels per inch
/// - status: measured
pub const CHART_COLUMN_3D_PIXELS_PER_INCH: i64 = 200;

/// The room that the figure of a 3-D column chart leaves at each side of its picture, in
/// pixels of the figure before its scale, whose front is its plot area at
/// [`CHART_COLUMN_3D_PIXELS_PER_INCH`]: a numerator and a denominator.
///
/// - unit: pixels
/// - status: measured
pub const CHART_COLUMN_3D_MARGIN: (i64, i64) = (57, 10);

/// The room that the figure of a 3-D column chart leaves beyond the depth of its floor, at the
/// right and at the top, for a sine of one of the turn or the tilt, in pixels of the figure
/// before its scale: a numerator and a denominator.
///
/// - unit: pixels
/// - status: measured
pub const CHART_COLUMN_3D_ROOM: (i64, i64) = (131, 10);

/// How far each edge of the plot area of a 3-D column chart's figure lies from the edge of the
/// plot area of its 2-D twin: the left, the top, the right and the bottom, each to the right or
/// down.
///
/// - unit: points
/// - status: measured
pub const CHART_COLUMN_3D_PLOT_MOVES: [Length; 4] =
    [emus(-1_143), emus(-1_016), emus(-1_397), emus(-2_159)];

/// The win descents that the baseline of a value label of a 3-D column chart takes off the
/// em and the win top, where a 2-D chart's takes [`CHART_LINES_VALUE_BASELINE_DESCENTS`].
///
/// - unit: win descents
/// - status: fitted
pub const CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS: i64 = 2;

/// How much further below the floor's front edge of a 3-D column chart a category label's
/// baseline lies than a 2-D chart's below its plot area.
///
/// - unit: points
/// - status: fitted
pub const CHART_COLUMN_3D_CATEGORY_DROP: Length = emus(1_524);

/// The share of its color that a gridline on the walls of a 3-D column chart shows: a
/// numerator and a denominator.
///
/// - unit: share
/// - status: measured
pub const CHART_COLUMN_3D_LINE_TONE: (i64, i64) = (991, 1_000);

/// The width of a gridline on the walls of a 3-D column chart's figure, before its scale, over
/// the gridline's own width: a numerator and a denominator.
///
/// - unit: share
/// - status: measured
pub const CHART_COLUMN_3D_LINE_WIDTH: (i64, i64) = (4, 3);

/// The pixels of the picture of a shape's outer shadow for each inch of the picture, across and
/// down, without a blur; a blurred shadow's picture has the largest whole part of them at which
/// its blur radius spans at most [`SHADOW_BLUR_PIXELS`].
///
/// - unit: pixels per inch
/// - status: measured
pub const SHADOW_PIXELS_PER_INCH: i64 = 200;

/// The widest pixel side of a shape's gradient effect picture, keeping full-page gradients bounded.
///
/// - unit: pixels
/// - status: limit
pub const GRADIENT_MAX_SIDE: i128 = 1_200;

/// The most pixels of its picture that the blur radius of a shape's outer shadow spans.
///
/// - unit: pixels
/// - status: measured
pub const SHADOW_BLUR_PIXELS: i64 = 8;

/// The standard deviation of the Gaussian that blurs a shape's outer shadow, as a share of its
/// blur radius (`blurRad`): a numerator and a denominator.
///
/// - unit: share
/// - status: measured
pub const SHADOW_BLUR_SPREAD: (i64, i64) = (1, 3);

/// The size of text at which its shadow (`w14:shadow`) takes its whole blur radius and
/// distance; at another size it takes the share of [`TEXT_SHADOW_POWER`].
///
/// - unit: points
/// - status: measured
pub const TEXT_SHADOW_SIZE: Length = points(72);

/// The power of the size over [`TEXT_SHADOW_SIZE`] that gives the share of its blur radius and
/// distance that the shadow of text takes: a numerator and a denominator, at most 1.
///
/// - unit: share
/// - status: measured
pub const TEXT_SHADOW_POWER: (u32, u32) = (7, 10);

/// The length that the offset of a sharp shadow of text, drawn as the paths of its glyphs,
/// keeps beyond the share of its distance: the offset is the share s of the distance and
/// (1 − s) of this length, 0.048 pt, so it vanishes at [`TEXT_SHADOW_SIZE`].
///
/// - unit: half-EMUs
/// - status: measured
pub const TEXT_SHADOW_BASE_OFFSET: Length = Length::from_units(1_219);

/// The divisor of a run's font size that sets the offset of legacy WordprocessingML text shadow,
/// emboss, and imprint effects (`w:shadow`, `w:emboss`, `w:imprint`), rounded to the nearest
/// [`SHADOW_BOX_STEP`] (0.12 pt).
///
/// - unit: divisor
/// - status: measured
pub const LEGACY_TEXT_SHADOW_DIVISOR: i64 = 24;

/// The stroke width of a legacy WordprocessingML text outline (`w:outline`), 0.14 pt.
///
/// - unit: half-EMUs
/// - status: measured
pub const LEGACY_TEXT_OUTLINE_WIDTH: Length = point_parts(7, 50);

/// The gray channel level (out of 255) of a legacy WordprocessingML text shadow (`w:shadow`),
/// `#C0C0C0`.
///
/// - unit: channel level
/// - status: measured
pub const LEGACY_TEXT_SHADOW_GRAY: u8 = 192;

/// The gray channel level (out of 255) of the light layer of legacy WordprocessingML emboss and
/// imprint effects (`w:emboss`, `w:imprint`), `#999999`.
///
/// - unit: channel level
/// - status: measured
pub const LEGACY_TEXT_RELIEF_GRAY: u8 = 153;

/// Reference distance of a Word 2010 text reflection (`w14:reflection`), 7.60 pt: the reflection's
/// mirror pivot lies `dist * descent / REFLECTION_DIST_SCALE` below the baseline.
///
/// - unit: half-EMUs (7.60 pt)
/// - status: measured
pub const REFLECTION_DIST_SCALE: Length = point_parts(38, 5);

/// Minimum ending opacity in 100,000ths (`1%`) above which a Word 2010 text reflection
/// (`w14:reflection`) keeps full ascent room below the baseline instead of stopping at `endPos`.
///
/// - unit: 100,000ths
/// - status: measured
pub const REFLECTION_END_ALPHA_FLOOR: i64 = 1_000;

/// The step of the page to which the edges of the box of a shadow's picture round: each edge of
/// the shape's outline moved by the shadow's offset rounds to the nearest step, and the box
/// grows from there by the blur radius rounded up to whole steps and [`SHADOW_BOX_ROOM`] more.
///
/// - unit: half-EMUs (0.12 pt)
/// - status: measured
pub const SHADOW_BOX_STEP: Length = point_parts(3, 25);

/// The steps of [`SHADOW_BOX_STEP`] by which the box of a shadow's picture grows past its
/// rounded blur at each side.
///
/// - unit: steps
/// - status: measured
pub const SHADOW_BOX_ROOM: i64 = 1;

/// The steps of [`SHADOW_BOX_STEP`] by which each rounded edge of the outline that a chart's
/// shape casts stays inside the clip of its shadow's picture, before the box grows by the blur.
///
/// - unit: steps
/// - status: measured
pub const CHART_SHADOW_CLIP_ROOM: i64 = 1;

/// The share of one of the picture's own pixels (its box's width over its pixels across, its
/// height over its pixels down) by which the right and bottom edges of a Word-for-Windows effect
/// picture (`Scene::Shadow`, `Scene::SoftEdge`, `Scene::Reflection`, `Scene::SurfaceReflection`,
/// including chart shadows) lie inside its box once any earlier image or `OfficeArt` graphic has
/// been painted in the document: a numerator and a denominator.
///
/// - unit: share
/// - status: measured
pub const CHART_SHADOW_TRIM: (i64, i64) = (1, 2);

/// The gap between the circle of a pie and the text boxes of its data labels at the inner end,
/// along each slice's bisector, as a share of the radius: a numerator and a denominator.
///
/// - unit: share
/// - status: measured
pub const CHART_PIE_INNER_END_GAP: (i64, i64) = (37, 1000);

/// The gap across between the circle of a pie and the text boxes of its data labels at the
/// outer end, as a share of the radius: the point from which a label stands lies this share
/// of the radius farther out across than the point where the slice's bisector meets the
/// circle.
///
/// - unit: share
/// - status: measured
pub const CHART_PIE_OUTER_END_ACROSS: (i64, i64) = (511, 10_000);

/// The gap down between the circle of a pie and the text boxes of its data labels at the outer
/// end, as a share of the radius, as [`CHART_PIE_OUTER_END_ACROSS`] is across.
///
/// - unit: share
/// - status: measured
pub const CHART_PIE_OUTER_END_DOWN: (i64, i64) = (1, 25);

/// The width that a pie's data label at the outer end takes beside its point, as a share of
/// its text box's width: a numerator and a denominator.
///
/// - unit: share
/// - status: measured
pub const CHART_PIE_OUTER_END_WIDTH: (i64, i64) = (127, 125);

/// How fast a pie's data label at the outer end slides across from its point, within 45
/// degrees of the vertical, as the slice's bisector leans from the vertical: the share of its
/// half width is this factor times the tangent of the lean, up to the whole.
///
/// - unit: factor
/// - status: measured
pub const CHART_PIE_OUTER_END_SLIDE: i64 = 3;

/// How far beyond the circle, on its slice's bisector, a pie's data label at the best fit that
/// does not fit inside its slice puts the near corner or side of its text box without insets:
/// 2.1 pt.
///
/// - unit: points
/// - status: fitted
pub const CHART_PIE_BEST_FIT_OUTSIDE_GAP: Length = point_parts(21, 10);

/// How far a pie's data label at the best fit inside its slice, hung from its hanging point on
/// the bisector, stands inside the circle beyond that point's distance to the farthest corner of
/// its text box without insets: the point stands this gap and that distance from the circle,
/// 3.75 pt.
///
/// - unit: points
/// - status: fitted
pub const CHART_PIE_BEST_FIT_CORNER_GAP: Length = point_parts(375, 100);

/// The pixels on which a pie's data label at the best fit stands: the top left corner of its text
/// box on lines of the face's win line lies on whole pixels counted from the top left corner of
/// the chart's frame, its row counted up from the frame's bottom.
///
/// - unit: pixels per inch
/// - status: measured
pub const CHART_PIE_BEST_FIT_PIXELS_PER_INCH: i64 = 96;

/// The gap across between the text of a pie's moved data label and the end of its leader line,
/// when the line ends beside the text on its first baseline.
///
/// - unit: points
/// - status: measured
pub const CHART_LEADER_SIDE_GAP: Length = emus(19_050);

/// The length of the last piece of a chart's leader line, from its bend to its end at the label,
/// at right angles to the side of the label's text, or of its text box in a bar, column or line
/// chart, where it ends. In a bar, column or line chart, a line also needs its start to lie
/// farther than this beside the label's text box, or above or below it.
///
/// - unit: points
/// - status: measured
pub const CHART_LEADER_BEND: Length = emus(57_150);

/// How far the start of a pie's leader line on its slice's arc must lie from the label's text
/// for the label to get a line: beside the text (from its left or right side), or above or below
/// its lines (from the top of the first line or the bottom of the last). A label whose line
/// would start nearer on both gets no line.
///
/// - unit: points
/// - status: measured
pub const CHART_LEADER_LEAST_GAPS: (Length, Length) = (emus(65_659), emus(76_200));

/// The width of a pie's leader lines when their properties write no line (`a:ln`).
///
/// - unit: points
/// - status: measured
pub const CHART_LEADER_WIDTH: Length = emus(12_700);

/// The color of the leader lines of a chart's data labels when their properties write no line
/// (`a:ln`): `000000`, in pies and in bar, column and line charts alike.
///
/// - unit: RGB
/// - status: measured
pub const CHART_LEADER_COLOR: Rgb = Rgb { r: 0, g: 0, b: 0 };

/// The width of the leader lines of the data labels of a bar, column or line chart when their
/// properties write no line (`a:ln`), half the width of a pie's.
///
/// - unit: points
/// - status: measured
pub const CHART_BAR_LEADER_WIDTH: Length = emus(6_350);

/// The distance from the chart frame's top to the plot area's top, less the title's lines.
///
/// - unit: points
/// - status: measured
pub const CHART_TITLE_TOP: Length = points(20);

/// The distance from the chart frame's top to the plot area's top below a title, less half a
/// line of the axis labels, when that is lower than the title's lines put it.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_TITLE_LABEL_TOP: Length = point_parts(3_109, PERCENT);

/// The distance from the chart frame's left edge to the start of the widest value label.
///
/// - unit: thousandths of a point
/// - status: measured
pub const CHART_VALUE_LABEL_LEFT: Length = point_parts(6_525, THOUSANDTHS);

/// The gap from the end of the widest value label to the plot area.
///
/// - unit: thousandths of the label size
/// - status: measured
pub const CHART_VALUE_LABEL_GAP: i64 = 925;

/// The distance from the plot area's bottom to the chart frame's bottom with the category
/// labels and the legend below the plot area, less [`CHART_BOTTOM_PER_SIZE`] of the label
/// size.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_BOTTOM: Length = point_parts(1_850, PERCENT);

/// The part of the distance from the plot area's bottom to the chart frame's bottom that grows
/// with the label size.
///
/// - unit: thousandths of the label size
/// - status: measured
pub const CHART_BOTTOM_PER_SIZE: i64 = 3_064;

/// The most units of a value axis whose major unit the axis sets: an axis with more draws no
/// plot area, since its gridlines would cover it.
///
/// - unit: units of an axis
/// - status: limit
pub const CHART_AXIS_STEP_LIMIT: i64 = 1_000;

// The plot area of `ChartPlotArea::FontLines`. Each length that a font gives is one of the
// labels' lines (`usWinAscent` plus `usWinDescent` at the labels' size) or their ascent
// (`usWinAscent` at that size).

/// The distance from the chart frame's left edge to the start of the widest value label.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LINES_LABEL_START: Length = point_parts(650, PERCENT);
/// The part of the value labels' line in the gap from the end of the widest value label to
/// the plot area.
///
/// - unit: thousandths of the labels' line
/// - status: measured
pub const CHART_LINES_LABEL_GAP_LINE: i64 = 500;
/// The parts into which a band of chart text divides the labels' ascent, of which it takes one:
/// in the gap from the end of the widest value label to the plot area, and in the room of the
/// category labels and of the legend below the plot area, each a line and a third of the
/// ascent.
///
/// - unit: parts of the labels' ascent
/// - status: measured
pub const CHART_LINES_BAND_ASCENT_PARTS: i64 = 3;
/// The parts into which the length from a value label's place to its baseline divides the em,
/// the win top and the win descents that it holds: `(em + top - 3 descent) / 4` of the
/// labels' font at their size, the mean of the win line centered on the label's place and the
/// em box with the baseline a descent above its bottom.
///
/// - unit: parts of a length
/// - status: measured
pub const CHART_LINES_VALUE_BASELINE_PARTS: i64 = 4;
/// The win descents that the length from a value label's place to its baseline takes away
///, beside the em and the win top, before [`CHART_LINES_VALUE_BASELINE_PARTS`] divides
/// it.
///
/// - unit: win descents
/// - status: measured
pub const CHART_LINES_VALUE_BASELINE_DESCENTS: i64 = 3;
/// The parts of the labels' win top, each [`CHART_LINES_BAND_ASCENT_PARTS`] of it, between the
/// plot area's bottom and the top of a category label's win line: the baseline lies the
/// win top and these parts below the plot area.
///
/// - unit: parts of the labels' win top
/// - status: measured
pub const CHART_LINES_CATEGORY_TOP_PARTS: i64 = 2;
/// The 0.75 pt tier pad (matching a 1 px / 0.75 pt axis divider stroke) added to each tier of
/// multi-level category labels (`<c:multiLvlStrRef>`).
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_MULTI_LEVEL_PAD: Length = point_parts(75, PERCENT);
/// The side of one cell of a preset pattern's eight by eight cells (`a:pattFill`) on the page,
/// so that the pattern repeats every 8 cells, 6 pt, across and down from the page's top left
/// corner, on shapes and charts alike.
///
/// - unit: hundredths of a point
/// - status: measured
pub const PATTERN_CELL: Length = point_parts(75, PERCENT);
/// The cells on each side of a preset pattern, each row one byte with a bit for each cell, so
/// that the picture of a preset has eight by eight cells.
///
/// - unit: cells
/// - status: measured
pub const PATTERN_CELLS: usize = 8;
/// The pixels of the side of one cell in the picture that Word for Windows draws for a preset
/// pattern, so that the picture of the eight by eight cells has 16 by 16 pixels.
///
/// - unit: pixels
/// - status: measured
pub const PATTERN_CELL_PIXELS: usize = 2;
/// The cells of each preset pattern (`ST_PresetPatternVal`), in the schema's order: eight rows
/// from the top, the highest bit the left cell, a set bit a cell of the foreground color and a
/// clear bit one of the background color, or for a preset of
/// [`PATTERN_THIRD_COLOR_PRESETS`] of the third color beside a set bit.
///
/// - unit: 8x8 bit masks
/// - status: measured
pub const PATTERN_BITMAPS: [[u8; PATTERN_CELLS]; PatternPreset::COUNT] = [
    [0x80, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00], // pct5
    [0x80, 0x00, 0x08, 0x00, 0x80, 0x00, 0x08, 0x00], // pct10
    [0x88, 0x00, 0x22, 0x00, 0x88, 0x00, 0x22, 0x00], // pct20
    [0x88, 0x22, 0x88, 0x22, 0x88, 0x22, 0x88, 0x22], // pct25
    [0xAA, 0x44, 0xAA, 0x11, 0xAA, 0x44, 0xAA, 0x11], // pct30
    [0xAA, 0x55, 0xAA, 0x51, 0xAA, 0x55, 0xAA, 0x15], // pct40
    [0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55], // pct50
    [0xEE, 0x55, 0xBB, 0x55, 0xEE, 0x55, 0xBB, 0x55], // pct60
    [0x77, 0xDD, 0x77, 0xDD, 0x77, 0xDD, 0x77, 0xDD], // pct70
    [0x77, 0xFF, 0xDD, 0xFF, 0x77, 0xFF, 0xDD, 0xFF], // pct75
    [0xEF, 0xFF, 0xFE, 0xFF, 0xEF, 0xFF, 0xFE, 0xFF], // pct80
    [0xFF, 0xFF, 0xFF, 0xF7, 0xFF, 0xFF, 0xFF, 0x7F], // pct90
    [0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // horz
    [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80], // vert
    [0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00], // ltHorz
    [0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88], // ltVert
    [0xFF, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00], // dkHorz
    [0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC], // dkVert
    [0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00], // narHorz
    [0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55], // narVert
    [0xF0, 0x00, 0x00, 0x00, 0x0F, 0x00, 0x00, 0x00], // dashHorz
    [0x80, 0x80, 0x80, 0x80, 0x08, 0x08, 0x08, 0x08], // dashVert
    [0xFF, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80], // cross
    [0x80, 0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x01], // dnDiag
    [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80], // upDiag
    [0x88, 0x44, 0x22, 0x11, 0x88, 0x44, 0x22, 0x11], // ltDnDiag
    [0x11, 0x22, 0x44, 0x88, 0x11, 0x22, 0x44, 0x88], // ltUpDiag
    [0xCC, 0x66, 0x33, 0x99, 0xCC, 0x66, 0x33, 0x99], // dkDnDiag
    [0x33, 0x66, 0xCC, 0x99, 0x33, 0x66, 0xCC, 0x99], // dkUpDiag
    [0xC1, 0xE0, 0x70, 0x38, 0x1C, 0x0E, 0x07, 0x83], // wdDnDiag
    [0x83, 0x07, 0x0E, 0x1C, 0x38, 0x70, 0xE0, 0xC1], // wdUpDiag
    [0x00, 0x00, 0x88, 0x44, 0x22, 0x11, 0x00, 0x00], // dashDnDiag
    [0x00, 0x00, 0x11, 0x22, 0x44, 0x88, 0x00, 0x00], // dashUpDiag
    [0x81, 0x42, 0x24, 0x18, 0x18, 0x24, 0x42, 0x81], // diagCross
    [0x99, 0x66, 0x66, 0x99, 0x99, 0x66, 0x66, 0x99], // smCheck
    [0xF0, 0xF0, 0xF0, 0xF0, 0x0F, 0x0F, 0x0F, 0x0F], // lgCheck
    [0xFF, 0x88, 0x88, 0x88, 0xFF, 0x88, 0x88, 0x88], // smGrid
    [0xFF, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80], // lgGrid
    [0xAA, 0x00, 0x80, 0x00, 0x80, 0x00, 0x80, 0x00], // dotGrid
    [0x80, 0x08, 0x40, 0x02, 0x10, 0x01, 0x20, 0x04], // smConfetti
    [0xB1, 0x30, 0x03, 0x1B, 0xD8, 0xC0, 0x0C, 0x8D], // lgConfetti
    [0xFF, 0x80, 0x80, 0x80, 0xFF, 0x08, 0x08, 0x08], // horzBrick
    [0x01, 0x02, 0x04, 0x08, 0x18, 0x24, 0x42, 0x81], // diagBrick
    [0x10, 0x38, 0x7C, 0xFE, 0x7C, 0x38, 0x10, 0x00], // solidDmnd
    [0x82, 0x44, 0x28, 0x10, 0x28, 0x44, 0x82, 0x01], // openDmnd
    [0x80, 0x00, 0x22, 0x00, 0x08, 0x00, 0x22, 0x00], // dotDmnd
    [0xAA, 0x55, 0xAA, 0x55, 0xF0, 0xF0, 0xF0, 0xF0], // plaid
    [0x77, 0x89, 0x8F, 0x8F, 0x77, 0x98, 0xF8, 0xF8], // sphere
    [0x88, 0x54, 0x22, 0x45, 0x88, 0x14, 0x22, 0x51], // weave
    [0x00, 0x10, 0x08, 0x10, 0x00, 0x80, 0x01, 0x80], // divot
    [0x03, 0x84, 0x48, 0x30, 0x0C, 0x02, 0x01, 0x01], // shingle
    [0x00, 0x18, 0x25, 0xC0, 0x00, 0x18, 0x25, 0xC0], // wave
    [0xFF, 0x66, 0xFF, 0x99, 0xFF, 0x66, 0xFF, 0x99], // trellis
    [0x81, 0x42, 0x24, 0x18, 0x81, 0x42, 0x24, 0x18], // zigZag
];
/// The presets whose picture has a third color: the cells beside each set bit of a row, one
/// to its left and one to its right with the row's ends joined, that are not set themselves.
///
/// - unit: presets
/// - status: measured
pub const PATTERN_THIRD_COLOR_PRESETS: [PatternPreset; 3] = [
    PatternPreset::DnDiag,
    PatternPreset::UpDiag,
    PatternPreset::DiagCross,
];
/// The foreground's share of the color of a set cell of a preset with a third color, the rest
/// the background's, each channel and the opacity rounded down.
///
/// - unit: share
/// - status: measured
pub const PATTERN_THIRD_COLOR_SET_SHARE: (i64, i64) = (117, 128);
/// The foreground's share of the third color, the rest the background's, each channel and the
/// opacity rounded down.
///
/// - unit: share
/// - status: measured
pub const PATTERN_THIRD_COLOR_BESIDE_SHARE: (i64, i64) = (1, 4);
/// The bits of the fraction of the fixed-point inverse of a translucent pattern color's opacity,
/// which divides the color by the opacity before Word writes it.
///
/// - unit: bits
/// - status: measured
pub const PATTERN_OPACITY_INVERSE_BITS: u32 = 16;
/// The times that Word divides a translucent pattern color by its opacity and multiplies it
/// again before it writes it: each time but the last rounds the product to the nearest whole
/// number, a half up, and the last rounds it down.
///
/// - unit: times
/// - status: measured
pub const PATTERN_OPACITY_ROUND_TRIPS: u32 = 4;
/// The distance from the end of a title's lines to the plot area's top, less half a value
/// label's line, where that is more than [`CHART_TITLE_TOP`].
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LINES_TITLE_LABEL_TOP: Length = point_parts(1_403, PERCENT);
/// The distance from the chart frame's top to the plot area's top without a title, and
/// from the plot area's bottom to the room of the legend at the bottom when the category labels
/// stand inside the plot area.
///
/// - unit: points
/// - status: measured
pub const CHART_LINES_UNTITLED_TOP: Length = points(11);
/// The distance from the chart frame's top to the plot area's top without a title, less half a
/// value label's line, where that is more than [`CHART_LINES_UNTITLED_TOP`]; and the
/// same at the bottom when the category labels stand inside the plot area.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LINES_UNTITLED_LABEL_TOP: Length = point_parts(503, PERCENT);
/// The distance from the plot area's bottom to the chart frame's bottom with the category
/// labels and the legend below it, less a band of each: its line and a part of its ascent
/// ([`CHART_LINES_BAND_ASCENT_PARTS`]).
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LINES_BOTTOM: Length = point_parts(1_836, PERCENT);
/// The distance from the chart frame's left edge to the plot area's left edge beyond the reach
/// of category labels turned 45 degrees: the most by which a label's advance over the square
/// root of two passes its category's middle, with the categories of a plot area that would
/// start at the frame's left edge.
///
/// - unit: thousandths of a point
/// - status: measured
pub const CHART_TURNED_LABEL_LEFT: Length = point_parts(10_906, THOUSANDTHS);
/// The share of the chart frame's height above which the room of category labels turned 90
/// degrees below the plot area makes Word wrap them into lines side by side, and above which
/// F-Office leaves out labels turned 45 degrees beside a manual plot area: a half.
///
/// - unit: a share, as numerator and denominator
/// - status: limit
pub const CHART_TURNED_LABEL_CUT_SHARE: (i64, i64) = (1, 2);
/// The room that an axis title takes from its side of the plot area beyond its single line
/// (its win line and its external leading) in its face at its size: 9 pt, whatever the face,
/// the size, bold and the labels.
///
/// - unit: points
/// - status: measured
pub const CHART_AXIS_TITLE_GAP: Length = points(9);
/// The distance from the chart frame's left edge to the start of the line box of the value
/// axis' title, which reads upward: its baseline lies its external leading and its win ascent
/// further right.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_VALUE_TITLE_LEFT: Length = point_parts(1_252, PERCENT);
/// The distance from the plot area's top down to the end of the text of a value axis' unit
/// label, which reads upward: its text starts its length further down, whatever its length.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_UNIT_LABEL_END: Length = point_parts(311, PERCENT);
/// The distance from the chart frame's bottom, or from the top of the room of a legend at the
/// bottom, to the end of the line box of the category axis' title: its baseline lies its win
/// descent higher.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_CATEGORY_TITLE_BOTTOM: Length = point_parts(1_245, PERCENT);
/// The part in points of the room that a legend takes from the plot area, at the bottom, the
/// top, the left or the right: 12 pt.
///
/// - unit: points
/// - status: measured
pub const CHART_LINES_LEGEND_PAD: Length = points(12);
/// The part of the legend's line in the room of a legend at the bottom or the top, between the
/// plot area and the category labels or the title, beside [`CHART_LINES_LEGEND_PAD`]: 0.990
/// lines.
///
/// - unit: thousandths of the legend's line
/// - status: measured
pub const CHART_LINES_LEGEND_ROOM: i64 = 990;
/// The part of the legend's line in the room of a legend at the left or the right beyond the
/// width of its widest series name and [`CHART_LINES_LEGEND_PAD`]: its keys, the gap after
/// them and its margins: 0.900 lines.
///
/// - unit: thousandths of the legend's line
/// - status: measured
pub const CHART_LINES_SIDE_LEGEND: i64 = 900;
/// The gap between the box of an `outer` manual layout and the start of the widest value label
/// at its left, and between the box and the category labels' band at its bottom: 1.50 pt at
/// both edges.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LINES_OUTER_GAP: Length = point_parts(150, PERCENT);
/// The part of the frame's top above the line of a chart's title: 7.50 pt. The title's first
/// baseline lies its face's single line, less its win descent, below that line's top.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_TITLE_LINE_TOP: Length = point_parts(750, PERCENT);
/// The share of the frame's width that holds a line of a chart's title: 0.8. A line may be
/// this share less [`CHART_TITLE_LINE_INSET`] wide; a title whose sum of advances is wider goes
/// on more lines, each with the most whole words that fit.
///
/// - unit: thousandths of the frame's width
/// - status: measured
pub const CHART_TITLE_LINE_SHARE: i64 = 800;
/// The length that a line of a chart's title gives up from [`CHART_TITLE_LINE_SHARE`] of the
/// frame's width: 6.00 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_TITLE_LINE_INSET: Length = point_parts(600, PERCENT);
/// The part of a scatter chart's frame width that its x axis' units leave: 22 pt. The x axis
/// takes at most as many units as the rest of the width holds at
/// [`CHART_SCATTER_ZERO_SPACING`].
///
/// - unit: points
/// - status: measured
pub const CHART_SCATTER_FRAME_ROOM: Length = points(22);
/// The width that a unit of a scatter chart's x axis needs: 7.5 advances of the zero of the
/// labels' face at their size.
///
/// - unit: tenths of the zero's advance
/// - status: measured
pub const CHART_SCATTER_ZERO_SPACING: i64 = 75;
/// How far the clip of a scatter chart's series lines reaches past the plot area's right edge
/// and bottom before it is rounded down to the layout device's dots: 0.75 pt.
///
/// - unit: points
/// - status: measured
pub const CHART_SCATTER_CLIP_ROOM: Length = point_parts(75, PERCENT);
/// The parts of the difference of an inner point's two neighbors that a smooth chart line's
/// tangent at the point takes: a sixth.
///
/// - unit: parts of the neighbors' difference
/// - status: measured
pub const CHART_SMOOTH_INNER_PARTS: i64 = 6;
/// The parts of the difference of a smooth chart line's first or last point and its neighbor
/// that the line's tangent there takes: a third.
///
/// - unit: parts of the end's difference
/// - status: measured
pub const CHART_SMOOTH_END_PARTS: i64 = 3;
/// The parts of a curve's chord of a smooth chart line that its longer tangent reaches at most:
/// a half.
///
/// - unit: parts of the chord
/// - status: measured
pub const CHART_SMOOTH_REACH_PARTS: i64 = 2;
/// The part of the frame's top above a legend's area with a title, beyond the title's lines:
/// 9.00 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LEGEND_AREA_TITLE: Length = point_parts(900, PERCENT);
/// The side of a legend's key: 0.450 of the legend's line.
///
/// - unit: thousandths of the legend's line
/// - status: measured
pub const CHART_LEGEND_KEY: i64 = 450;
/// How much less than half a key's side lies between the key's right edge and the start of its
/// name: 0.32 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LEGEND_NAME_INSET: Length = point_parts(32, PERCENT);
/// The width of a line key's area in a legend entry, where a square key's area is two of its
/// sides: 24 pt. The key stands in its middle, and the name starts
/// [`CHART_LEGEND_NAME_INSET`] before its end.
///
/// - unit: points
/// - status: measured
pub const CHART_LINE_KEY_AREA: Length = points(24);
/// The length of a line key's stroke between its ends, without its caps: 19.20 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LINE_KEY_STROKE: Length = point_parts(1_920, PERCENT);
/// The width of the area of a dashed line's key in a legend entry: 31.5 pt, in place of
/// [`CHART_LINE_KEY_AREA`]. The key's stroke takes the same share of it.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LINE_KEY_DASHED_AREA: Length = point_parts(3_150, PERCENT);
/// The part of the legend's text size, cut to a whole point, that the largest marker at a line
/// key's middle is, cut to a whole point: 0.6. A smaller marker keeps its size.
///
/// - unit: thousandths
/// - status: measured
pub const CHART_LINE_KEY_MARKER_SHARE: i64 = 600;
/// The distance from the plot area's right edge to a legend at the right, less half a key's
/// side: 13.25 pt to the keys' left edges.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LEGEND_SIDE_START: Length = point_parts(1_325, PERCENT);
/// The distance from the chart frame's left edge to a legend at the left, less half a key's
/// side: 8.25 pt to the keys' left edges.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LEGEND_LEFT_START: Length = point_parts(825, PERCENT);
/// How much less pad a multi-row (`>= 2` rows) horizontal legend takes compared to single-row
/// [`CHART_LINES_LEGEND_PAD`] plus `(rows - 1)` row steps, and how much closer to the frame's
/// bottom edge its last row sits: 1.50 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LEGEND_MULTI_ROW_TRIM: Length = point_parts(150, PERCENT);
/// The part in points of the step from one row of a legend at a side to the next, beside
/// [`CHART_LINES_LEGEND_ROOM`] of the line: 6.00 pt.
///
/// - unit: points
/// - status: measured
pub const CHART_LEGEND_ROW_PAD: Length = points(6);
/// What a legend's entry in the box of its manual layout counts beyond its drawn width (the
/// key, the gap and the name): 2.847 pt. The entries take one row when their counted widths fit
/// in the box, and one column when two counted widths of the widest entry do not.
///
/// - unit: thousandths of a point
/// - status: measured
pub const CHART_LEGEND_BOX_ENTRY: Length = point_parts(2_847, THOUSANDTHS);
/// How far a key of a legend in the box of its manual layout stands into its entry's counted
/// width ([`CHART_LEGEND_BOX_ENTRY`]) in one row, and in one column at the top or the bottom,
/// beyond a quarter of the key's side: 2.763 pt.
///
/// - unit: thousandths of a point
/// - status: measured
pub const CHART_LEGEND_BOX_ROW_KEY: Length = point_parts(2_763, THOUSANDTHS);
/// Where a key of a legend in the box of its manual layout stands, in one column at the left or
/// the right, from the left edge of the widest drawn entry less half a key's side, centered in
/// the box: 0.170 pt before it.
///
/// - unit: thousandths of a point
/// - status: measured
pub const CHART_LEGEND_BOX_COLUMN_KEY: Length = point_parts(-170, THOUSANDTHS);
/// What each column of a legend grid in the box of its manual layout counts beyond its widest
/// entry's drawn width and half a key's side: 3.3157 pt. The grid takes the most columns whose
/// counted widths and [`CHART_LEGEND_BOX_GRID_MARGIN`] fit in the box's width.
///
/// - unit: half-EMUs (3.3157 pt)
/// - status: fitted
pub const CHART_LEGEND_BOX_GRID_ROOM: Length = Length::from_units(84_219);
/// What the box of a legend's manual layout keeps beyond the columns of its legend grid, each
/// [`CHART_LEGEND_BOX_GRID_ROOM`] wider than the grid's widest entry and half a key's side:
/// 1.523 pt.
///
/// - unit: half-EMUs (1.523 pt)
/// - status: fitted
pub const CHART_LEGEND_BOX_GRID_MARGIN: Length = Length::from_units(38_684);
/// What a line of a name in a legend's box counts beyond its drawn width (the key, the gap and
/// the line's text) and half a key's side: 1.838 pt. A name whose counted width passes the box's
/// width breaks into lines that fit.
///
/// - unit: thousandths of a point
/// - status: fitted
pub const CHART_LEGEND_BOX_WRAP_ROOM: Length = point_parts(1_838, THOUSANDTHS);
/// The share of the legend's line by which a key of a legend with broken names stands above its
/// row's middle, for each line after the first of the tallest name, halved: 0.990.
///
/// - unit: thousandths of the legend's line
/// - status: fitted
pub const CHART_LEGEND_BOX_WRAP_LINE: i64 = 990;
/// What an entry of a legend with broken names counts in one row beyond its drawn width and half
/// its key's side: 0.32 pt. The entries take one row when their counted widths fit in the box.
///
/// - unit: hundredths of a point
/// - status: fitted
pub const CHART_LEGEND_BOX_WRAP_ENTRY: Length = point_parts(32, PERCENT);
/// How far the key of an entry of a legend with broken names in one row stands right of the
/// entry's start, beyond half the key's side: 1.50 pt.
///
/// - unit: hundredths of a point
/// - status: fitted
pub const CHART_LEGEND_BOX_WRAP_KEY: Length = point_parts(150, PERCENT);
/// The share of the legend's win line that a legend with broken names counts for each line of
/// the tallest of its first k names in each of its k rows: 0.8713, a numerator and a
/// denominator. The legend shows the most first entries whose rows count at most the box's
/// height.
///
/// - unit: share
/// - status: fitted
pub const CHART_LEGEND_BOX_WRAP_COUNT: (i64, i64) = (8_713, 10_000);
/// The height of the box in which the keys of a legend's entries in one row stand when the box
/// of its manual layout is lower than one row counts (`CHART_LEGEND_BOX_WRAP_COUNT`), from the
/// box's top: 0.981 of the legend's win line.
///
/// - unit: thousandths of the legend's line
/// - status: fitted
pub const CHART_LEGEND_BOX_ROW_LOW: i64 = 981;
/// How far the widest line of a chart title at the corner of its manual layout starts right of
/// the title's box, and ends left of the frame's right edge when the box moves left to fit:
/// 2.979 pt.
///
/// - unit: thousandths of a point
/// - status: measured
pub const CHART_TITLE_CORNER_LEFT: Length = point_parts(2_979, THOUSANDTHS);
/// How far the line of a chart title at the corner of its manual layout lies below the corner:
/// 1.505 pt. The title's first baseline lies its face's single line, less its win descent, below
/// that line's top.
///
/// - unit: thousandths of a point
/// - status: measured
pub const CHART_TITLE_CORNER_TOP: Length = point_parts(1_505, THOUSANDTHS);
/// How far the middle of a legend row's keys lies inside the frame's bottom, or inside the top of
/// the legend's area, beyond half the line: 8.90 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LEGEND_ROW_INSET: Length = point_parts(890, PERCENT);
/// How many key sides an entry of a legend row counts for, beside its name.
///
/// - unit: key sides
/// - status: measured
pub const CHART_LEGEND_ENTRY_SIDES: i64 = 2;
/// The part of its name's advances and its key sides that an entry of a legend row counts for:
/// 1.2.
///
/// - unit: thousandths
/// - status: measured
pub const CHART_LEGEND_ENTRY_FACTOR: i64 = 1_200;
/// The part of the line that a legend row counts for beside its entries: a quarter.
///
/// - unit: thousandths of the legend's line
/// - status: measured
pub const CHART_LEGEND_ROW_LINES: i64 = 250;
/// How far before the first key, beyond half a key's side, the extent of a legend row that is
/// centered on the frame starts: 1.15 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_LEGEND_ROW_LEAD: Length = point_parts(115, PERCENT);
/// The cap of a legend row, 0.9 of its frame's width. The entries of a row count at most the
/// cap, so that the spaces of a nearly full row shrink equally; and the row goes on more than
/// one line when its names' advances and two key sides of each entry pass the cap.
///
/// - unit: thousandths of the frame's width
/// - status: measured
pub const CHART_LEGEND_ROW_CAP: i64 = 900;
/// Distance from the bottom of a chart's frame (or above a bottom legend's room) to the bottom
/// border of a chart data table (`c:dTable`): 5.00 pt.
///
/// - unit: points
/// - status: measured
pub const CHART_DATA_TABLE_BOTTOM: Length = points(5);
/// Distance from the left edge of a chart's frame to the left border of a chart data table's
/// series-name stub (`c:dTable`): 17.00 pt.
///
/// - unit: points
/// - status: measured
pub const CHART_DATA_TABLE_LEFT: Length = points(17);
/// Minimum distance from the left edge of a chart's frame to the left border of a chart data
/// table's series-name stub (`c:dTable`) under a manual `inner` plot area layout: 12.00 pt.
///
/// - unit: points
/// - status: measured
pub const CHART_DATA_TABLE_MANUAL_LEFT: Length = points(12);
/// Vertical padding added to the table font's win line height to form each series row height of
/// a chart data table (`c:dTable`): 3.37 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_DATA_TABLE_ROW_PAD: Length = point_parts(337, PERCENT);
/// Left inset from the data table's stub border to the start of a legend key area when
/// `c:showKeys` is on: 0.75 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_DATA_TABLE_KEY_OFFSET: Length = point_parts(75, PERCENT);
/// Left inset from the data table's stub border to the series name when `c:showKeys` is off:
/// 1.89 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_DATA_TABLE_NO_KEY_LEFT: Length = point_parts(189, PERCENT);
/// Right padding from the widest series name in a data table's stub to the plot area's left
/// edge: 2.62 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_DATA_TABLE_STUB_RIGHT: Length = point_parts(262, PERCENT);
/// Upward shift of a data table series row's key middle and text baseline anchor above the
/// row's vertical midpoint: 0.25 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_DATA_TABLE_MID_SHIFT: Length = point_parts(25, PERCENT);
/// How many times the width of the theme's first line style a line chart's series line is when
/// the chart's style gives it: 3, in eight themes.
///
/// - unit: count
/// - status: measured
pub const CHART_STYLE_LINE_STYLES: i64 = 3;
/// The dot of a preset dash of a line (`a:prstDash` `dot`, `sysDot` and the dots of the
/// dash-dot presets): one width of the line.
///
/// - unit: line widths
/// - status: specified
pub const PRESET_DOT_WIDTHS: i64 = 1;
/// The dash of the presets `dash`, `dashDot`: four widths of the line.
///
/// - unit: line widths
/// - status: specified
pub const PRESET_DASH_WIDTHS: i64 = 4;
/// The dash of the long presets `lgDash`, `lgDashDot` and `lgDashDotDot`: eight widths of the
/// line.
///
/// - unit: line widths
/// - status: specified
pub const PRESET_LONG_DASH_WIDTHS: i64 = 8;
/// The gap of the presets that are not the system's (`dot`, `dash`, `lgDash` and their dot
/// forms): three widths of the line.
///
/// - unit: line widths
/// - status: specified
pub const PRESET_GAP_WIDTHS: i64 = 3;
/// The dash of the system presets `sysDash`, `sysDashDot` and `sysDashDotDot`: three widths of
/// the line.
///
/// - unit: line widths
/// - status: specified
pub const PRESET_SYSTEM_DASH_WIDTHS: i64 = 3;
/// The gap of the system presets (`sysDash`, `sysDot`, `sysDashDot` and `sysDashDotDot`): one
/// width of the line.
///
/// - unit: line widths
/// - status: specified
pub const PRESET_SYSTEM_GAP_WIDTHS: i64 = 1;
/// The most dashes with which a chart's series line of a preset dash is drawn: a chart whose
/// line would take more is left out, as a chart whose plot area has no place is. Without the
/// limit, a thin line through many points gives any count of dashes. A bound of the work, not a
/// measure of Word.
///
/// - unit: dashes
/// - status: limit
pub const MAX_CHART_LINE_DASHES: usize = 1 << 16;
/// The most points that the cache of a chart's series or categories (`c:numCache`, `c:strCache`
/// and their literal forms) may count (`c:ptCount`) when it leaves blank points out: a series
/// whose cache counts more gives no values. Without the limit, a count far above the points
/// that the cache writes would ask for any size of memory. A bound of the work, not a measure of
/// Word.
///
/// - unit: points
/// - status: limit
pub const MAX_CHART_POINTS: usize = 1 << 16;
/// The part of a marker's size that does not grow with the theme's first line style, when the
/// chart's style gives the size: 3 pt, of `3 + 6 w` cut to a whole point.
///
/// - unit: points
/// - status: measured
pub const CHART_STYLE_MARKER_BASE: i64 = 3;
/// How many times the width of the theme's first line style the chart's style adds to a
/// marker's size: 6, of `3 + 6 w` cut to a whole point.
///
/// - unit: count
/// - status: measured
pub const CHART_STYLE_MARKER_LINES: i64 = 6;
/// The lower bound of the linear-light shade/tint ramp that chart style 2 uses across its
/// lightness cycles (`N = count / 6 + 1`): cycle `k` takes whole percent
/// `30 + 140 * (k + 1) / (N + 1)` (shaded below 100%, plain at 100%, tinted to `200 - step`%
/// above 100%).
///
/// - unit: percent
/// - status: measured
pub const CHART_STYLE_SHADE_FLOOR: i64 = 30;
/// The six base linear-light tint percentages of `dk1` that column-0 grayscale chart styles
/// (`1, 17, 25` and `c14:style` `101, 117, 125`) cycle across items before applying the
/// style lightness ramp ([`CHART_STYLE_SHADE_FLOOR`]).
///
/// - unit: percent
/// - status: measured
pub const CHART_STYLE_DARK_TINTS: [i64; 6] = [88, 55, 78, 92, 70, 30];
/// The gallery rows (`(style - 1) / CHART_STYLE_COLUMNS`) that render with flat solid fills
/// and no bar outlines or dark background: row 0 (`1..=8`), row 2 (`17..=24`), and row 3
/// (`25..=32`).
///
/// - unit: gallery row
/// - status: measured
pub const CHART_STYLE_FLAT_ROWS: [u32; 3] = [0, 2, 3];
/// The number of columns per row in the Office chart style gallery (column 0 monochrome `dk1`,
/// column 1 colorful accents, columns 2..7 monochrome accents 1..6).
///
/// - unit: columns
/// - status: specified
pub const CHART_STYLE_COLUMNS: u32 = 8;
/// The highest ECMA-376 chart style index (`ST_Style`, `1..=48`, Part 1, 21.2.3.43).
///
/// - unit: style index
/// - status: specified
pub const CHART_STYLE_MAX: u32 = 48;
/// The offset added to `1..=48` by Office 2010 `<c14:style>` (`101..=148`).
///
/// - unit: style index offset
/// - status: specified
pub const CHART_STYLE_C14_OFFSET: u32 = 100;
/// How much of each channel, in linear light, the style look of chart style 2 keeps of the
/// text color (`tx1`) for a gridline, an axis line or the chart area's outline without
/// properties, the rest mixed with white: 75 %, before the modifiers of the theme's first line
/// style.
///
/// - unit: thousandths of a percent
/// - status: measured
pub const CHART_STYLE_LINE_TINT: i64 = 75_000;
/// How much of each channel, in linear light, the style look of chart style 2 keeps of the
/// text color (`tx1`) for bare minor gridlines (`<c:minorGridlines/>`), the rest mixed with
/// white: 50 %, before the modifiers of the theme's first line style (`#B7B7B7` in Office 2007).
///
/// - unit: thousandths of a percent
/// - status: measured
pub const CHART_STYLE_MINOR_GRID_TINT: i64 = 50_000;
/// Automatic minor gridline subdivisions per major unit when `<c:minorUnit>` is omitted: 5
/// (`minor_unit = major_unit / 5`).
///
/// - unit: subdivisions per major unit
/// - status: specified
pub const CHART_MINOR_GRID_SUBDIVISIONS: i64 = 5;
/// Upper bound on the number of minor gridlines emitted on one chart value axis, guarding against
/// pathologically tiny explicit `<c:minorUnit>` values.
///
/// - unit: minor gridlines
/// - status: limit
pub const MAX_CHART_MINOR_GRIDLINES: i64 = 200;
/// Half-width of a chart error-bar end cap (`<c:errBars>` without `<c:noEndCap val="1"/>`):
/// 2.25 pt on each side (4.5 pt total cap span), independent of bar width, stroke width, or
/// orientation.
///
/// - unit: half-EMU
/// - status: measured
pub const CHART_ERROR_BAR_CAP_HALF: Length = point_parts(9, 4);

/// The most categories that a trendline running back (`c:backward`) adds before the first one:
/// with two, Word stands the value axis inside the plot area, which F-Office does not place.
///
/// - unit: categories
/// - status: measured
pub const MAX_TRENDLINE_CATEGORIES_BEFORE: usize = 1;
/// The length along the plot area of one straight piece of a trendline that is a curve: 0.75 pt,
/// a pixel at 96 to the inch. The curve takes as many equal pieces as the length holds whole.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHART_TRENDLINE_PIECE: Length = point_parts(75, PERCENT);
/// The gap from the last point of a trendline back to the right side of its label's box, and the
/// least gap from the plot area's top down to the box: 6 pt.
///
/// - unit: points
/// - status: measured
pub const CHART_TRENDLINE_LABEL_GAP: Length = points(6);
/// The most characters in which a trendline's label in General writes a number: 1.1371, 113714
/// and 9E-05. A minus sign counts where the number holds it and not between two terms.
///
/// - unit: characters
/// - status: measured
pub const CHART_TRENDLINE_GENERAL_CHARACTERS: usize = 6;
/// The size of an exponent in the equation of a trendline's label, as a part of the label's: two
/// thirds.
///
/// - unit: ratio
/// - status: measured
pub const CHART_TRENDLINE_EXPONENT_SIZE: (i64, i64) = (2, 3);
/// How far an exponent in the equation of a trendline's label stands above its line, as a part of
/// the label's size: three tenths.
///
/// - unit: ratio
/// - status: measured
pub const CHART_TRENDLINE_EXPONENT_RISE: (i64, i64) = (3, 10);
/// The most that a trendline's stroke is thick in its legend key: 4 pt.
///
/// - unit: points
/// - status: measured
pub const CHART_TRENDLINE_KEY_WIDTH: Length = points(4);

// Justified lines.

/// The most that each space of a justified line may shrink: a quarter of its width.
///
/// - unit: thousandths of a space
/// - status: measured
pub const JUSTIFIED_SPACE_SHRINK: i64 = 250;

/// How many times the stretch per gap that a justified line with `compressPunctuation` would
/// need without its next word each blank half of its punctuation may shrink so that the word
/// fits: R, 32.
///
/// - unit: ratio
/// - status: measured
pub const PUNCTUATION_SHRINK_RATIO: i64 = 32;

/// The most that each space of a justified line may shrink to take one more word, as a share of
/// the stretch per gap that the line would need without that word: a half. With k spaces before
/// the word, g its width, s the space before it and E the line's natural width over the column,
/// the line takes the word when E(3k - 2) <= k(g + s). When the word is a term of an equation
/// after the hanging space of an operator, that space is s but not one of the k spaces, and the
/// line takes the term when E <= (g + s)/3. Word allows slightly more at more spaces, for a
/// reason that is not known.
///
/// - unit: thousandths of the stretch per gap
/// - status: unknown
pub const NEXT_WORD_STRETCH_SHARE: i64 = 500;

/// How far past its width a justified line with the justification of `WordPerfect` may run to
/// take a word, as a share of its natural width up to the word's end: 3/80, 3.75 %. The line
/// takes the word while its width is at least 77/80 of that natural width, to the nearest
/// twip.
///
/// - unit: share of the natural width
/// - status: measured
pub const WORDPERFECT_LINE_SHRINK: (i64, i64) = (3, 80);

// The device steps of `GridAdvances::RightEdgeSteps`.

/// How close to the limit a glyph's edge must lie for the edge check
/// `GlyphEdgeCheck::RoundedWithTie` to count it as on the limit. The target of that form
/// compares the edge with the limit exactly and moves a glyph whose edge lies exactly the limit
/// short of its exact edge. The form keeps each advance in half-EMUs, so the sum of a line's
/// rounded advances leaves such an edge a few half-EMUs off the limit.
///
/// - unit: half-EMUs
/// - status: limit
pub const GLYPH_EDGE_TIE: Length = Length::from_units(2);

/// The units per point in which the edge check and the restarts of right-edge steps count a
/// glyph's character spacing under `CharacterSpacingCount::NearestUnit`. One twip is then a
/// whole number and 0.8 of these units, so the spacing of k twips counts round(0.8 k) - 0.8 k
/// units more than the document gives.
///
/// - unit: units per point
/// - status: fitted
pub const CHARACTER_SPACING_UNITS_PER_POINT: i64 = 3_576;

/// The parts of a point in which the edge check of right-edge steps counts the shares of a
/// justified line's free space under `EdgeShares::ExactFree`: the line's free space that the
/// exact advances of its glyphs leave, over its stretched spaces, rounded to whole parts as
/// [`SUMMED_SHARE_MODE`] says.
///
/// - unit: parts of a point
/// - status: measured
pub const SHARE_PARTS_PER_POINT: i64 = 4_096;

/// The parts of a point down to which the edge check `GlyphEdgeCheck::Exact` cuts each glyph's
/// exact advance, the font's advance at the size, before it counts the advance in the exact
/// places, and in which the line fit `LineFitUnit::Whole4096ths` counts: each glyph's exact
/// advance cut down to whole parts and the line's width at its nearest whole part. The advance
/// that the glyph keeps, in whole half-EMUs, does not change.
///
/// - unit: parts of a point
/// - status: measured
pub const ADVANCE_PARTS_PER_POINT: i64 = 4_096;

/// How many device dots right of their steps the glyphs of a line of a right-to-left
/// paragraph (`w:bidi`) lie: every glyph of the line, its Hebrew and its Latin text alike, at
/// the start of the line and inside it.
///
/// - unit: dots
/// - status: measured
pub const RIGHT_TO_LEFT_LINE_DOTS: i64 = 1;

// The PDF writer of `GridAdvances::RightEdgeSteps`.

/// The significant digits with which the writer writes a text object's start in points, a
/// half rounded up: 0.01 pt from 100 pt and 0.1 pt from 1,000 pt. Below 100 pt a start on the
/// step of the target's start offset (`writer.start_offset_step_half_emus`) keeps its three
/// decimals.
///
/// - unit: digits
/// - status: measured
pub const WRITER_START_DIGITS: u32 = 5;

/// The share of a text object's steps that must exceed their widths by the same length for
/// the writer to give the object that length as character spacing: 20 of each 23.
///
/// - unit: share of the steps
/// - status: measured
pub const WRITER_SPACING_SHARE: (i64, i64) = (20, 23);

/// The part of its own width up to which a stretched space of a filled justified line takes a
/// share of the free space in proportion to that width, before the spaces take the rest in
/// equal parts, where the quirk `StretchedSpaceShare::WidthFirst` holds: a half, of a share
/// that widens the space or of one that narrows it.
///
/// - unit: share of the space's width
/// - status: measured
pub const STRETCH_BY_WIDTH: (i64, i64) = (1, 2);

/// Denominator of the Phase-2.5 gap-only threshold that each non-space, non-`autoSpace` East
/// Asian gap takes in mode 15+ after stretched spaces reach `STRETCH_BY_WIDTH` and `autoSpace`
/// doubles, before stretched spaces and `autoSpace` resume expanding equally in Phase 3: `1/64` of
/// the preceding glyph's nominal em (`Face::line_size`).
///
/// - unit: denominator of the preceding glyph's em
/// - status: measured
pub const EAST_ASIAN_GAP_LEAD_DENOMINATOR: i64 = 64;

/// The band within which a step's excess over its width lies from the first step's excess
/// when the writer of `WriterSpacing::FirstStep` counts it as sharing that excess: less than a
/// hundredth of a point, whatever the size, and not a share of the em.
///
/// - unit: hundredths of a point
/// - status: measured
pub const WRITER_SPACING_BAND: i64 = 1;

/// The steps of a text object, from its first, that the writer of `WriterSpacing::FirstStep`
/// looks at: when each of them lies less than `WRITER_SPACING_BAND` from the first step's
/// excess, the object takes that excess as its character spacing, whatever the later steps.
///
/// - unit: steps
/// - status: measured
pub const WRITER_SPACING_LOOKAHEAD: i64 = 7;

/// The steps per point in which the writer of `WriterSpacing::FirstStep` writes a text object's
/// character spacing, a half rounded up: 1,000, three decimals.
///
/// - unit: steps per point
/// - status: measured
pub const WRITER_SPACING_STEPS: i64 = 1_000;

/// The significant digits with which the writer of `WrittenSpacing::PrintedDigits` prints a text
/// object's character spacing in points, a dropped half away from zero: -1.51 pt for an excess
/// of -1.512 pt, 0.0178 pt for one of 0.01784 pt.
///
/// - unit: digits
/// - status: fitted
pub const WRITER_SPACING_DIGITS: u32 = 3;

/// The decimals that the writer of `WrittenSpacing::PrintedDigits` keeps at least when it prints
/// a text object's character spacing in points, beside `WRITER_SPACING_DIGITS`: 52.94 pt for an
/// excess of 52.944 pt.
///
/// - unit: decimals
/// - status: fitted
pub const WRITER_SPACING_LEAST_DECIMALS: u32 = 2;

/// What the writer adds to the ideal adjustment of a step longer than its width and spacing
/// before it rounds the adjustment half away from zero: a thousandth of an em.
///
/// - unit: thousandths of an em
/// - status: measured
pub const WRITER_LONGER_EXTRA: i64 = 1;

/// The adjustment below which the writer leaves a step as its width and spacing draw it, and
/// carries what the step left out to the next one: 3 thousandths of an em. Word writes no
/// adjustment of 1 or 2.
///
/// - unit: thousandths of an em
/// - status: measured
pub const WRITER_DEAD_ZONE: i64 = 3;

/// The bits of the mantissa with which the writer counts what its steps left out since its last
/// written adjustment: 24, binary single precision. The rounding of that count decides a step
/// whose adjustment is exactly the dead zone.
///
/// - unit: bits
/// - status: measured
pub const WRITER_COUNT_BITS: u32 = 24;

// The PDF writer of `PageOffsetSizes::PaperForms`. Each measured size's steps hold in the
// order in which Word for Windows places a dot inside a step: it rounds the product in
// sixteenths of a step before the division and so acts as a bias of 1/32 of a step. With
// `PageOffsetProduct::Binary32` the product of the dot and the page entry, 16 (5 + c / D),
// is held in binary32 first; the steps across of the sizes 4,961 and 7,016 dots wide give the
// page entries that hold on every dot across a page with that product. Every other measured
// side takes the entry whose steps differ least from its exact fit at the dots of its side,
// as the entries of those two sides and of Letter across do.

/// The steps of the page form of the writer's offset on a page of 4,961 by 7,016 written dots,
/// across and down: the factor `c` times 100,000.
///
/// - unit: written dots of 1/600 inch, and hundred-thousandths of a writer step
/// - status: fitted
pub const PAGE_4961_7016_STEPS: ((i64, i64), (i64, i64)) = ((4_961, 7_016), (472_645, 472_884));

/// The steps of a page of 4,960 by 7,015 written dots, across and down, as for
/// [`PAGE_4961_7016_STEPS`].
///
/// - unit: written dots of 1/600 inch, and hundred-thousandths of a writer step
/// - status: fitted
pub const PAGE_4960_7015_STEPS: ((i64, i64), (i64, i64)) = ((4_960, 7_015), (445_164, 445_257));

/// The steps of a page of 7,016 by 4,961 written dots, A4 across, in a section that sets the
/// landscape orientation, as for [`PAGE_4961_7016_STEPS`].
///
/// - unit: written dots of 1/600 inch, and hundred-thousandths of a writer step
/// - status: fitted
pub const PAGE_7016_4961_STEPS: ((i64, i64), (i64, i64)) = ((7_016, 4_961), (472_718, 472_645));

/// The steps of the page form of the writer's offset across a Letter page, 5,100 by 6,600
/// written dots: the factor `c` is 4.72515. Down, a Letter page keeps the profile's factor. A
/// Letter page across, in a landscape section, takes these steps down.
///
/// - unit: written dots of 1/600 inch, and hundred-thousandths of a writer step
/// - status: specified
pub const PAGE_5100_6600_ACROSS_STEPS: ((i64, i64), i64) = ((5_100, 6_600), 472_515);

/// The writer's paper forms: first the papers that the driver of the writer's printer offers, in
/// the driver's order, each with the sides of its form in the printer's list of forms, in whole mm
/// or thousandths of an inch; then the forms that Microsoft's public documentation of the
/// `DEVMODE` structure, field `dmPaperSize`
/// (<https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-devmodea>), names
/// rotated (`DMPAPER_*_ROTATED`), which are landscape forms, in the order of its table. The order
/// decides a tie of the class rule ([`PAPER_FORM_CLASS_RULE`]). A documented form that the driver
/// does not offer, such as Quarto or A4 Plus, takes no page. A page's entries follow from its
/// form's sides in whole mm and in dots alone.
///
/// - unit: whole mm or thousandths of an inch
/// - status: measured
pub const PAPER_FORMS: &[PaperForm] = &[
    LETTER,
    PaperForm::inches("Tabloid", 11_000, 17_000),
    PaperForm::inches("Legal", 8_500, 14_000),
    PaperForm::inches("Statement", 5_500, 8_500),
    PaperForm::inches("Executive", 7_250, 10_500),
    A3,
    A4,
    PaperForm::millimetres("A5", 148, 210),
    PaperForm::millimetres("B4 (JIS)", 257, 364),
    PaperForm::millimetres("B5 (JIS)", 182, 257),
    PaperForm::inches("Envelope #9", 3_875, 8_875),
    PaperForm::inches("Envelope #10", 4_125, 9_500),
    PaperForm::inches("C size sheet", 17_000, 22_000),
    PaperForm::inches("D size sheet", 22_000, 34_000),
    PaperForm::inches("E size sheet", 34_000, 44_000),
    PaperForm::millimetres("Envelope DL", 110, 220),
    PaperForm::millimetres("Envelope C5", 162, 229),
    PaperForm::millimetres("Envelope C4", 229, 324),
    PaperForm::millimetres("Envelope B5", 176, 250),
    PaperForm::inches("Envelope Monarch", 3_875, 7_500),
    PaperForm::millimetres("Japanese Postcard", 100, 148),
    PaperForm::millimetres("A2", 420, 594),
    PaperForm::millimetres("A6", 105, 148),
    PaperForm::millimetres("Japanese Envelope Kaku #2", 240, 332),
    PaperForm::millimetres("Japanese Envelope Kaku #3", 216, 277),
    PaperForm::millimetres("Japanese Envelope Chou #3", 120, 235),
    PaperForm::millimetres("Japanese Envelope Chou #4", 90, 205),
    PaperForm::millimetres("Japan Envelope You #4", 105, 235),
    PaperForm::inches("ASMEFSheet", 28_000, 40_000),
    PaperForm::inches("Architecture ASheet", 9_000, 12_000),
    PaperForm::inches("Architecture BSheet", 12_000, 18_000),
    PaperForm::inches("Architecture CSheet", 18_000, 24_000),
    PaperForm::inches("Architecture DSheet", 24_000, 36_000),
    PaperForm::inches("Architecture E1Sheet", 30_000, 42_000),
    PaperForm::inches("Architecture ESheet", 36_000, 48_000),
    PaperForm::inches("Business Card 2x 3 5", 2_000, 3_500),
    PaperForm::millimetres("Business Card 55x 85mm", 55, 85),
    PaperForm::millimetres("Business Card 55x 91mm", 55, 91),
    PaperForm::inches("English 14x 17", 14_000, 17_000),
    PaperForm::inches("English Photo L", 3_500, 5_000),
    PaperForm::millimetres("Japan Chou 40 Envelope", 90, 225),
    PaperForm::millimetres("Japan Kaku 4 Envelope", 197, 267),
    PaperForm::millimetres("Japan Kaku 5 Envelope", 190, 240),
    PaperForm::millimetres("Japan Kaku 8 Envelope", 119, 197),
    PaperForm::millimetres("Metric Photo L", 89, 119),
    PaperForm::inches("North America 3x 5", 3_000, 5_000),
    PaperForm::inches("North America 5x 8", 5_000, 8_000),
    PaperForm::inches("North America Super B", 13_000, 19_000),
    PaperForm::inches("Photo 10x 12", 10_000, 12_000),
    PaperForm::inches("Photo 4x 4", 4_000, 4_000),
    PaperForm::millimetres("Photo 5x 5", 127, 127),
    PaperForm::millimetres("Photo 89x 89mm", 89, 89),
    PaperForm::millimetres("10x15in", 254, 381),
    PaperForm::millimetres("114x162mm", 114, 162),
    PaperForm::millimetres("120x176mm", 120, 176),
    PaperForm::inches("12x16in", 12_000, 16_000),
    PaperForm::inches("13x22in", 13_000, 22_000),
    PaperForm::millimetres("142x205mm", 142, 205),
    PaperForm::inches("16x20in", 16_000, 20_000),
    PaperForm::inches("17x24in", 17_000, 24_000),
    PaperForm::inches("18x22in", 18_000, 22_000),
    PaperForm::millimetres("20x30in", 508, 762),
    PaperForm::millimetres("215x345mm", 215, 345),
    PaperForm::millimetres("250x353mm", 250, 353),
    PaperForm::millimetres("257x364mm", 257, 364),
    PaperForm::millimetres("300x900mm", 300, 900),
    PaperForm::millimetres("30x40in", 762, 1_016),
    PaperForm::millimetres("324x458mm", 324, 458),
    PaperForm::millimetres("353x500mm", 353, 500),
    PaperForm::millimetres("364x515mm", 364, 515),
    PaperForm::millimetres("458x648mm", 458, 648),
    PaperForm::millimetres("500x707mm", 500, 707),
    PaperForm::millimetres("515x728mm", 515, 728),
    PaperForm::millimetres("648x917mm", 648, 917),
    PaperForm::millimetres("707x1000mm", 707, 1_000),
    PaperForm::millimetres("917x1297mm", 917, 1_297),
    PaperForm::millimetres("98x148mm", 98, 148),
    PaperForm::millimetres("Credit Card", 54, 86),
    PaperForm::millimetres("ISOA0", 841, 1_189),
    PaperForm::millimetres("ISOA1", 594, 841),
    PaperForm::millimetres("Japan You 6 Envelope", 98, 190),
    PaperForm::inches("North America 4x 6", 4_000, 6_000),
    PaperForm::inches("North America 5x 7", 5_000, 7_000),
    PaperForm::inches("North America 8x 10", 8_000, 10_000),
    PaperForm::millimetres("A3_ROTATED", 420, 297).rotated(),
    PaperForm::millimetres("A4_ROTATED", 297, 210).rotated(),
    PaperForm::millimetres("A5_ROTATED", 210, 148).rotated(),
    PaperForm::millimetres("A6_ROTATED", 148, 105).rotated(),
    PaperForm::millimetres("B4_JIS_ROTATED", 364, 257).rotated(),
    PaperForm::millimetres("B5_JIS_ROTATED", 257, 182).rotated(),
    PaperForm::millimetres("B6_JIS_ROTATED", 182, 128).rotated(),
    PaperForm::millimetres("DBL_JAPANESE_POSTCARD_ROTATED", 148, 200).rotated(),
    PaperForm::millimetres("JAPANESE_POSTCARD_ROTATED", 148, 100).rotated(),
    PaperForm::inches("LETTER_ROTATED", 11_000, 8_500).rotated(),
    PaperForm::millimetres("P16K_ROTATED", 215, 146).rotated(),
    PaperForm::millimetres("P32K_ROTATED", 151, 97).rotated(),
    PaperForm::millimetres("P32KBIG_ROTATED", 151, 97).rotated(),
    PaperForm::millimetres("PENV_1_ROTATED", 165, 102).rotated(),
    PaperForm::millimetres("PENV_2_ROTATED", 176, 102).rotated(),
    PaperForm::millimetres("PENV_3_ROTATED", 176, 125).rotated(),
    PaperForm::millimetres("PENV_4_ROTATED", 208, 110).rotated(),
    PaperForm::millimetres("PENV_5_ROTATED", 220, 110).rotated(),
    PaperForm::millimetres("PENV_6_ROTATED", 230, 120).rotated(),
    PaperForm::millimetres("PENV_7_ROTATED", 230, 160).rotated(),
    PaperForm::millimetres("PENV_8_ROTATED", 309, 120).rotated(),
    PaperForm::millimetres("PENV_9_ROTATED", 324, 229).rotated(),
    PaperForm::millimetres("PENV_10_ROTATED", 458, 324).rotated(),
];

/// Letter, 8.5 by 11 inches, the first of [`PAPER_FORMS`] and the class rule's last form.
const LETTER: PaperForm = PaperForm::inches("Letter", 8_500, 11_000);
/// A3, 297 by 420 mm.
const A3: PaperForm = PaperForm::millimetres("A3", 297, 420);
/// A4, 210 by 297 mm.
const A4: PaperForm = PaperForm::millimetres("A4", 210, 297);

/// The class rule that gives a page of a size with no given steps its paper form
/// (`f_office_paint::paper_forms::ClassRule`): the nearest of [`PAPER_FORMS`] whose sides both
/// lie within 100 written dots of the page's (the reach), but no rotated form for a page in a
/// portrait section; else the first of A4 and A3 whose sides, 100 dots longer, hold the page;
/// else Letter. A page wider than high in a landscape section takes the form that the rule gives
/// its page turned upright in a portrait section, turned back. The writer reads the form that
/// the device assigns, which this rule stands in for, and some page sizes take another form than
/// the rule gives.
///
/// - unit: written dots of 1/600 inch for the reach
/// - status: fitted
pub const PAPER_FORM_CLASS_RULE: ClassRule = ClassRule {
    forms: PAPER_FORMS,
    reach: 100,
    holding: &[A4, A3],
    last: LETTER,
};

/// The most glyphs, spaces among them, that the PDF writer puts in one text object: it starts
/// a new object at the next glyph, at the glyph's own place.
///
/// - unit: glyphs
/// - status: measured
pub const TEXT_OBJECT_GLYPHS: usize = 125;

/// The binary fraction bits of the point in which a length from a page's or a column's edge
/// goes to the device of 600 dots per inch: the length goes to the nearest 1/65536 pt, a half
/// up, and that number to the nearest dot, a half up. So a length in whole twips that ends
/// exactly half a dot past a whole dot goes the way that the first step rounded it. With 8 or 12
/// bits every whole number of twips up to 31,680 gets the same dot. The rounded top of a line of
/// single spacing goes to its dot the same way (`TopHalves::FixedPoint`), and so does a page's
/// side that the PDF writer writes (`writer.page_sides` `"fixed_point"`).
///
/// - unit: bits
/// - status: measured
pub const LINE_START_FRACTION_BITS: u32 = 16;

/// The bits of fraction with which the bar of a radical or of a bar structure takes its
/// thickness on the device: the math font's thickness to the nearest 1/64 of a dot, as a
/// font scaler keeps a scaled value in fixed point, and then to the nearest dot, a half up
/// (`MathBarDots::SixtyFourths`). A thickness 0.4922 dots or more past a whole dot so takes the
/// dot above: 6.494 dots of Cambria Math's 133 units at 12 pt give 7, and 19.482 at 36 pt give 19.
///
/// - unit: bits
/// - status: measured
pub const MATH_BAR_FRACTION_BITS: u32 = 6;

/// The characters of a tab leader that the PDF writer puts in one text object: it starts a
/// new object at every this many characters of the leader, counted from its first character,
/// at that character's own place.
///
/// - unit: characters
/// - status: measured
pub const LEADER_OBJECT_GLYPHS: usize = 32;

/// Fallback underline for a face without a `post` table, which holds a face's underline position
/// and thickness: a tenth of an em below the baseline, and a twentieth of an em thick.
///
/// - unit: parts of an em, the position's and the thickness's
/// - status: limit
pub const UNDERLINE_WITHOUT_POST: (i16, i16) = (10, 20);

/// The least room between the two lines of a double underline, which moves the lower line
/// down where the single underline's bottom leaves less: 8 dots of the target's device.
///
/// - unit: points
/// - status: measured
pub const UNDERLINE_DOUBLE_GAP: Length = point_parts(96, PERCENT);

/// How far a wave underline goes along its line from a crest to the next trough, whatever the
/// face and the size.
///
/// - unit: points
/// - status: measured
pub const UNDERLINE_WAVE_STEP: Length = point_parts(120, PERCENT);

/// How thick the line of a wave underline is (`wave`, and each wave of `wavyDouble`), whatever
/// the face and the size.
///
/// - unit: points
/// - status: measured
pub const UNDERLINE_WAVE_PEN: Length = point_parts(24, PERCENT);

/// How thick the line of a heavy wave underline is (`wavyHeavy`), whatever the face and the size.
///
/// - unit: points
/// - status: measured
pub const UNDERLINE_WAVE_HEAVY_PEN: Length = point_parts(96, PERCENT);

/// The room that a line makes on each side where it holds emphasis marks (`w:em`), as a share of
/// its single line.
///
/// - unit: ratio, as (part, whole)
/// - status: measured
pub const EMPHASIS_ROOM: (i64, i64) = (1, 4);

/// The characters with a width that take no emphasis mark, besides white space: the signs that
/// Word shows for formatting marks (`¤`, `¬`, `°`, `¶` and `·`), and the two combining sound marks
/// of the kana, which Word gives no width. Every other sign of ASCII, Latin-1, the general
/// punctuation, the symbols and the kana takes one.
///
/// - unit: characters
/// - status: measured
pub const EMPHASIS_BARE: [char; 7] = [
    '\u{A4}', '\u{AC}', '\u{B0}', '\u{B6}', '\u{B7}', '\u{3099}', '\u{309A}',
];

/// The parts of an emphasis mark's size in which its place counts (`text::emphasis`).
///
/// - unit: count
/// - status: derived
pub const EMPHASIS_PLACE_PARTS: i64 = 10_000;

/// The row of a dotted underline, and of the heavy one in the band of a thick underline: a dot
/// and a gap in turn from the run's start, whatever the face and the size.
///
/// - unit: points, on and off in turn
/// - status: measured
pub const UNDERLINE_DOTTED: [Length; 2] = [point_parts(144, PERCENT), point_parts(144, PERCENT)];

/// The row of a dashed underline (`dash`, and `dashedHeavy` in the thick band).
///
/// - unit: points, on and off in turn
/// - status: measured
pub const UNDERLINE_DASH: [Length; 2] = [point_parts(396, PERCENT), point_parts(192, PERCENT)];

/// The row of an underline of long dashes (`dashLong`, and `dashLongHeavy` in the thick band).
///
/// - unit: points, on and off in turn
/// - status: measured
pub const UNDERLINE_DASH_LONG: [Length; 2] = [point_parts(792, PERCENT), point_parts(396, PERCENT)];

/// The row of an underline of dashes and dots (`dotDash`, and `dashDotHeavy` in the thick
/// band): a dash, a gap, a dot and a gap.
///
/// - unit: points, on and off in turn
/// - status: measured
pub const UNDERLINE_DOT_DASH: [Length; 4] = [
    point_parts(300, PERCENT),
    point_parts(96, PERCENT),
    point_parts(96, PERCENT),
    point_parts(96, PERCENT),
];

/// The row of an underline of a dash and two dots (`dotDotDash`, and `dashDotDotHeavy` in the
/// thick band): a dash, then a gap and a dot twice, and a gap.
///
/// - unit: points, on and off in turn
/// - status: measured
pub const UNDERLINE_DOT_DOT_DASH: [Length; 6] = [
    point_parts(216, PERCENT),
    point_parts(72, PERCENT),
    point_parts(72, PERCENT),
    point_parts(72, PERCENT),
    point_parts(72, PERCENT),
    point_parts(72, PERCENT),
];

/// The share of a face's depth below the baseline in whole pixels of the device at which the
/// top of the single underline of a face made for East Asian text lies, before
/// [`EAST_ASIAN_UNDERLINE_DROP`] (quirk `EastAsianUnderline::PixelDescent`): a numerator and a
/// denominator.
///
/// - unit: share
/// - status: measured
pub const EAST_ASIAN_UNDERLINE_DESCENT_SHARE: (i64, i64) = (7, 10);

/// The pixels of the device that the top of the single underline of a face made for East
/// Asian text lies below [`EAST_ASIAN_UNDERLINE_DESCENT_SHARE`] of the face's pixel depth.
///
/// - unit: pixels
/// - status: measured
pub const EAST_ASIAN_UNDERLINE_DROP: i64 = 4;

/// The parts of the size, of which the single underline of a face made for East Asian text is
/// one thick before it rounds to the nearest twip and then to the nearest dot.
///
/// - unit: parts of the size
/// - status: measured
pub const EAST_ASIAN_UNDERLINE_SIZE_PARTS: i64 = 20;

/// Fallback strikeout for a face without an `OS/2` table, which holds a face's strikeout position
/// and thickness: a quarter of an em above the baseline, and a twentieth of an em thick
/// (see [`UNDERLINE_WITHOUT_POST`]).
///
/// - unit: parts of an em, of the position and of the thickness
/// - status: limit
pub const STRIKEOUT_WITHOUT_OS2: (i16, i16) = (4, 20);

/// The longest font name whose font table entry decides the face of a missing complex script
/// font, where the target decides by the entry: a face name of a Windows `LOGFONT` holds 32
/// UTF-16 code units with the terminating null. The entry of a longer name counts as absent.
///
/// - unit: UTF-16 code units of the font name
/// - status: specified
pub const LONGEST_READ_FONT_NAME: usize = 31;

/// The `w:charset` value of the Arabic character set of a font table entry (ECMA-376 Part 1,
/// 17.8.3.2, as the character set values of a Windows `LOGFONT`), by which the entry names the
/// Arabic script.
///
/// - unit: value of `w:charset`
/// - status: specified
pub const ARABIC_CHARSET: i64 = 0xB2;

/// The `w:charset` value of the Hebrew character set of a font table entry, by which the entry
/// names the Hebrew script.
///
/// - unit: value of `w:charset`
/// - status: specified
pub const HEBREW_CHARSET: i64 = 0xB1;

/// The bit of the code page 1255, Hebrew, in the `w:csb0` field of a font table entry's font
/// signature, as in `ulCodePageRange1` of the OpenType `OS/2` table.
///
/// - unit: bit number
/// - status: specified
pub const HEBREW_CODE_PAGE_BIT: u32 = 5;

/// The bit of the code page 1256, Arabic, in the `w:csb0` field of a font table entry's font
/// signature.
///
/// - unit: bit number
/// - status: specified
pub const ARABIC_CODE_PAGE_BIT: u32 = 6;

/// The bit of the code page 1252, Latin 1, in the `w:csb0` field of a font table entry's font
/// signature.
///
/// - unit: bit number
/// - status: specified
pub const LATIN_CODE_PAGE_BIT: u32 = 0;

/// The bit of the code page 932, Shift JIS, in the `w:csb0` field of a font table entry's font
/// signature.
///
/// - unit: bit number
/// - status: specified
pub const SHIFT_JIS_CODE_PAGE_BIT: u32 = 17;

/// The bit of the code page 936, GB 2312, in the `w:csb0` field of a font table entry's font
/// signature.
///
/// - unit: bit number
/// - status: specified
pub const GB2312_CODE_PAGE_BIT: u32 = 18;

/// The bit of the code page 949, Korean Wansung, in the `w:csb0` field of a font table entry's
/// font signature.
///
/// - unit: bit number
/// - status: specified
pub const WANSUNG_CODE_PAGE_BIT: u32 = 19;

/// The bit of the code page 950, Big5, in the `w:csb0` field of a font table entry's font
/// signature.
///
/// - unit: bit number
/// - status: specified
pub const BIG5_CODE_PAGE_BIT: u32 = 20;

/// The bit of the Unicode range Bopomofo in the `w:usb1` field of a font table entry's font
/// signature, which holds the ranges 32 to 63 of `ulUnicodeRange` in the OpenType `OS/2` table:
/// the range 51.
///
/// - unit: bit number
/// - status: specified
pub const BOPOMOFO_RANGE_BIT: u32 = 19;

/// The length of the script subtag of a language tag (BCP 47, RFC 5646 section 2.2.3), such as
/// `Arab` in `tzm-Arab-MA`, by which the script of a bidi language (`w:lang w:bidi`) is read.
///
/// - unit: letters
/// - status: specified
pub const SCRIPT_SUBTAG_LETTERS: usize = 4;

/// The PANOSE family kind of Latin text faces, the first digit of a face's PANOSE number in the
/// OpenType `OS/2` table, by which the target's table of substitute faces counts a face as sans.
///
/// - unit: PANOSE digit
/// - status: specified
pub const PANOSE_LATIN_TEXT: u8 = 2;

/// The first PANOSE serif style that names a style (cove), the second digit of a Latin text
/// face's PANOSE number: 0 means any style and 1 no fit, so a face with either names none.
///
/// - unit: PANOSE digit
/// - status: specified
pub const PANOSE_FIRST_SERIF_STYLE: u8 = 2;

/// The first PANOSE serif style of a face without serifs (normal sans serif), the second digit of
/// a Latin text face's PANOSE number.
///
/// - unit: PANOSE digit
/// - status: specified
pub const PANOSE_FIRST_SANS_SERIF: u8 = 11;

/// The last PANOSE serif style of a face without serifs (rounded), the second digit of a Latin
/// text face's PANOSE number.
///
/// - unit: PANOSE digit
/// - status: specified
pub const PANOSE_LAST_SANS_SERIF: u8 = 15;

/// The PANOSE proportion of a monospaced face, the fourth digit of a Latin text face's PANOSE
/// number.
///
/// - unit: PANOSE digit
/// - status: specified
pub const PANOSE_MONOSPACED: u8 = 9;

/// The PANOSE family kind of pictorial faces, such as Symbol, the first digit of a face's PANOSE
/// number, whose characters the target's groups of substitute faces leave alone.
///
/// - unit: PANOSE digit
/// - status: specified
pub const PANOSE_LATIN_PICTORIAL: u8 = 5;

// Text.

/// The size of small capitals: 4/5 of the run's size, to the nearest whole half-point.
///
/// - unit: share of the font size
/// - status: measured
pub const SMALL_CAPS_SCALE: (i64, i64) = (4, 5);

/// How much a synthetic bold face widens each glyph: a fiftieth of the font size.
///
/// - unit: parts of the font size
/// - status: fitted
pub const SYNTHETIC_BOLD_PARTS: i64 = 50;

/// The room that the line of a font made for East Asian text gets above and below its text:
/// 15% of its own line each.
///
/// - unit: percent of the font's line
/// - status: fitted
pub const EAST_ASIAN_LINE_EXTRA: i64 = 15;

/// The space between East Asian text and Latin text or digits: a quarter of the font size.
///
/// - unit: parts of the font size
/// - status: fitted
pub const EAST_ASIAN_SPACING_PARTS: i64 = 4;

/// The first and the last character of the symbol area, where a symbol font has its glyphs:
/// U+F000 and U+F0FF.
///
/// - unit: characters
/// - status: specified
pub const SYMBOL_AREA: [char; 2] = ['\u{F000}', '\u{F0FF}'];

/// The depth of the stack of opening brackets at which the Unicode Bidirectional Algorithm
/// stops looking for bracket pairs in a sequence of text (BD16): 63 brackets.
///
/// - unit: opening brackets
/// - status: specified
pub const BRACKET_PAIR_DEPTH: usize = 63;

/// The character of the Symbol font's bullet, which Word's PDFs write as U+2022.
///
/// - unit: character
/// - status: fitted
pub const SYMBOL_BULLET: char = '\u{F0B7}';

// Run and paragraph properties.

/// The largest character scale (`w:w`): 600% (ECMA-376 Part 1, 17.3.2.43).
///
/// - unit: percent
/// - status: specified
pub const MAX_CHARACTER_SCALE: i64 = 600;

/// Automatic paragraph spacing (`w:beforeAutospacing` and `w:afterAutospacing`): 14 pt,
/// whatever the given value says.
///
/// - unit: twips
/// - status: measured
pub const AUTOMATIC_SPACING: i64 = 280;

/// Automatic paragraph spacing where the compatibility option
/// `w:doNotUseHTMLParagraphAutoSpacing` is set: 5 pt, the value that ECMA-376 gives above a
/// paragraph. The target that follows the option gives it below a paragraph too.
///
/// - unit: twips
/// - status: specified
pub const FIXED_AUTOMATIC_SPACING: i64 = 100;

/// The height of one line for `w:beforeLines` and `w:afterLines` where the section has no
/// typed document grid (or inside headers and footers): 12 pt (240 twips).
///
/// - unit: half-EMUs
/// - status: derived
pub const SPACING_LINE_UNIT: Length = points(12);

/// A double border is three times as wide as its line, and draws its first and last third.
///
/// - unit: parts of the border width
/// - status: measured
pub const DOUBLE_BORDER_PARTS: i64 = 3;

/// A triple border is three lines as wide as its line, with gaps of the same size between
/// them: five parts.
///
/// - unit: parts of the border width
/// - status: measured
pub const TRIPLE_BORDER_PARTS: i64 = 5;

/// The thin lines and the gaps of the compound borders with a small gap, such as
/// `thinThickSmallGap`, at every width: 0.75 pt.
///
/// - unit: eighths of a point
/// - status: measured
pub const SMALL_GAP_EIGHTHS: i64 = 6;

/// The thin lines and the gaps of the compound borders with a medium gap, such as
/// `thinThickMediumGap`, are this part of the thick line: half of it.
///
/// - unit: parts of the line width
/// - status: measured
pub const MEDIUM_GAP_PARTS: i64 = 2;

/// The count of the line styles of `ST_Border`, from `nil` to `inset`, which come before its
/// art styles, from `apples` to `zigZagStitch` (ECMA-376 Part 1, 17.18.2).
///
/// - unit: styles
/// - status: specified
pub const LINE_STYLE_NAMES: usize = 27;

/// The parts of a box in which the caller's art pictures give their points: a point of
/// `ART_PICTURE_UNIT` lies on the box's right or bottom edge. A value of F-Office's own form of
/// art pictures.
///
/// - unit: parts of a box
/// - status: limit
pub const ART_PICTURE_UNIT: i32 = 1_000_000;

/// The parts of a point in which the caller's art pictures give the width of the stroke around
/// a rectangle (a `rect` line): a stroke of `ART_STROKE_UNIT` is one point wide. A value of
/// F-Office's own form of art pictures.
///
/// - unit: parts of a point
/// - status: limit
pub const ART_STROKE_UNIT: u32 = 1_000;

/// The most bytes that one call of `ArtPictures::add` reads: 32 MiB.
///
/// - unit: bytes
/// - status: limit
pub const ART_PICTURES_BYTE_LIMIT: usize = 32 << 20;

/// The most items in one part of an art picture: its shapes and the starts and ends of its
/// clips.
///
/// - unit: items
/// - status: limit
pub const ART_PICTURES_SHAPE_LIMIT: usize = 1 << 16;

/// The most clips of an art picture that can hold one shape, one inside another.
///
/// - unit: clips
/// - status: limit
pub const ART_PICTURES_CLIP_DEPTH_LIMIT: usize = 16;

/// The most commands in the outline of one shape of an art picture: its moves, lines, curves and
/// closes.
///
/// - unit: commands
/// - status: limit
pub const ART_PICTURES_COMMAND_LIMIT: usize = 1 << 16;

/// The largest size of an art border, in points, of which a picture can be given: the largest
/// `w:sz` of an art side that the schema's byte holds.
///
/// - unit: points
/// - status: limit
pub const ART_PICTURES_SIZE_LIMIT: u32 = 255;

/// How far a point of an art picture may lie from its part's box: four boxes.
///
/// - unit: parts of a box
/// - status: limit
pub const ART_PICTURES_REACH_LIMIT: i32 = 4 * ART_PICTURE_UNIT;

/// How many device dots longer than its corner square each picture of a page border's side of
/// an art style is at the least, on a target that draws them (`ArtPageBorders::Pictures`): a
/// side of `L` dots between corner squares of `C` dots holds `floor(L / (C + 1))` pictures.
///
/// - unit: device dots
/// - status: measured
pub const ART_PICTURE_EXTRA_DOTS: i64 = 1;

/// How wide the band of a table's or a paragraph's line of `wave` or `dashDotStroked` is, on a
/// target that draws it as a band (`WaveBorders::Waves`), at every width of the line but
/// [`WIDE_WAVE_PIECE_EIGHTHS`] of a `wave`: 3 pt.
///
/// - unit: eighths of a point
/// - status: measured
pub const WAVE_BAND_EIGHTHS: i64 = 24;

/// How wide the band of a table's or a paragraph's line of `wave` is at
/// [`WIDE_WAVE_PIECE_EIGHTHS`]: 3.75 pt.
///
/// - unit: eighths of a point
/// - status: measured
pub const WIDE_WAVE_BAND_EIGHTHS: i64 = 30;

/// How wide the band of a table's or a paragraph's line of `doubleWave` is, at every width of the
/// line: 5.25 pt.
///
/// - unit: eighths of a point
/// - status: measured
pub const DOUBLE_WAVE_BAND_EIGHTHS: i64 = 42;

/// How many pixels of Word's pattern a border line's band of `wave` or `dashDotStroked` is wide,
/// and each of the two waves of `doubleWave` about as many: the line of a wave and each stroke
/// are one pixel thick.
///
/// - unit: count
/// - status: measured
pub const WAVE_BORDER_PIXELS: i64 = 8;

/// Where the strokes of a border line of `dashDotStroked` start along each repeat of its pattern,
/// which is 16 pixels long: a dash of five strokes and a dot of one.
///
/// - unit: pixels of [`WAVE_BORDER_PIXELS`] to the band
/// - status: measured
pub const DASH_DOT_STROKES: [i64; 6] = [0, 2, 4, 6, 8, 12];

/// How wide the band of a page border's side of `wave` is across the side, on a target that
/// draws its pieces (`PicturePageBorders::Pieces`), at every width but
/// [`WIDE_WAVE_PIECE_EIGHTHS`].
///
/// - unit: device dots
/// - status: measured
pub const WAVE_PIECE_BAND_DOTS: i64 = 25;

/// How long each full piece of a page border's side of `wave` is along the side, on a target
/// that draws its pieces, at every width but [`WIDE_WAVE_PIECE_EIGHTHS`].
///
/// - unit: device dots
/// - status: measured
pub const WAVE_PIECE_TILE_DOTS: i64 = 50;

/// The width (`w:sz`) at which a page border's side of `wave` has a band and pieces of its own,
/// on a target that draws its pieces: 1.5 pt.
///
/// - unit: eighths of a point
/// - status: measured
pub const WIDE_WAVE_PIECE_EIGHTHS: u32 = 12;

/// How wide the band of a page border's side of `wave` is at [`WIDE_WAVE_PIECE_EIGHTHS`].
///
/// - unit: device dots
/// - status: measured
pub const WIDE_WAVE_PIECE_BAND_DOTS: i64 = 31;

/// How long each full piece of a page border's side of `wave` is at
/// [`WIDE_WAVE_PIECE_EIGHTHS`].
///
/// - unit: device dots
/// - status: measured
pub const WIDE_WAVE_PIECE_TILE_DOTS: i64 = 62;

/// How wide the band of a page border's side of `doubleWave` is across the side, on a target
/// that draws its pieces, at every width.
///
/// - unit: device dots
/// - status: measured
pub const DOUBLE_WAVE_PIECE_BAND_DOTS: i64 = 43;

/// How long each full piece of a page border's side of `doubleWave` is along the side, on a
/// target that draws its pieces, at every width.
///
/// - unit: device dots
/// - status: measured
pub const DOUBLE_WAVE_PIECE_TILE_DOTS: i64 = 43;

/// How wide the band of a page border's side of `dashDotStroked` is across the side, on a
/// target that draws its pieces, at every width.
///
/// - unit: device dots
/// - status: measured
pub const DASH_DOT_STROKED_PIECE_BAND_DOTS: i64 = 25;

/// How long each full piece of a page border's side of `dashDotStroked` is along the side, on
/// a target that draws its pieces, at every width.
///
/// - unit: device dots
/// - status: measured
pub const DASH_DOT_STROKED_PIECE_TILE_DOTS: i64 = 48;

/// How many times a target that draws the pieces of a page border's side
/// (`PicturePageBorders::Pieces`) draws the picture of each corner square, one on the other, which
/// darkens the edges of its strokes.
///
/// - unit: pictures
/// - status: measured
pub const PIECE_CORNER_DRAWINGS: usize = 2;

/// The thin lines of the compound borders with a large gap, such as `thinThickLargeGap`, at
/// every width, on a target that draws their lines (`LargeGapBorders::Parts`): 0.75 pt.
///
/// - unit: eighths of a point
/// - status: measured
pub const LARGE_GAP_THIN_EIGHTHS: i64 = 6;

/// The thick line of the compound borders with a large gap, such as `thinThickLargeGap`, at
/// every width, on a target that draws their lines (`LargeGapBorders::Parts`): 1.5 pt. Their
/// gaps are as wide as the side's line.
///
/// - unit: eighths of a point
/// - status: measured
pub const LARGE_GAP_THICK_EIGHTHS: i64 = 12;

/// The dashes and the gaps of a `dotted` border, in widths of its line, from its first dash:
/// a dot as long as the line is wide, then a gap as long.
///
/// - unit: line widths
/// - status: measured
pub const DOTTED_BORDER_DASHES: [i64; 2] = [1, 1];

/// The dashes and the gaps of a `dashed` border, in widths of its line: a dash three widths
/// long, then a gap of one width.
///
/// - unit: line widths
/// - status: measured
pub const DASHED_BORDER_DASHES: [i64; 2] = [3, 1];

/// The dashes and the gaps of a `dotDash` border, in widths of its line: a dash, a gap, a dot
/// and a gap.
///
/// - unit: line widths
/// - status: measured
pub const DOT_DASH_BORDER_DASHES: [i64; 4] = [3, 1, 1, 1];

/// The dashes and the gaps of a `dotDotDash` border, in widths of its line: a dash and a gap,
/// then two dots, each with a gap.
///
/// - unit: line widths
/// - status: measured
pub const DOT_DOT_DASH_BORDER_DASHES: [i64; 6] = [3, 1, 1, 1, 1, 1];

/// The dashes and the gaps of a `dashSmallGap` border, in widths of its line: a dash four widths
/// long, then a gap of one width.
///
/// - unit: line widths
/// - status: measured
pub const SMALL_GAP_BORDER_DASHES: [i64; 2] = [4, 1];

/// How much further left a dashed line below a table's last row starts its pieces where no line
/// down meets them, and the squares at its passes, than the lines between rows, on a target that
/// starts them so (`ClosingDashStart::Early`): 0.72 pt at every width of the line, every cell
/// margin, size of the cells' text, rows' height and table indent.
///
/// - unit: half-EMU
/// - status: measured
pub const CLOSING_DASH_LEAD: Length = point_parts(72, PERCENT);

/// The outer and the inner band of a side of a 3-D border style (`threeDEmboss`,
/// `threeDEngrave`), which lie on both sides of its line: 0.75 pt each for a line narrower than
/// [`THREE_D_WIDE_LINE_EIGHTHS`], and 1.5 pt each from it.
///
/// - unit: eighths of a point
/// - status: measured
pub const THREE_D_BAND_EIGHTHS: [i64; 2] = [6, 12];

/// The width of the line of a 3-D border style from which its outer and inner bands take the
/// wider width of [`THREE_D_BAND_EIGHTHS`]: 3 pt.
///
/// - unit: eighths of a point
/// - status: measured
pub const THREE_D_WIDE_LINE_EIGHTHS: i64 = 24;

/// The steps of the lightness of the bands of a 3-D border style, from black to white, on which
/// [`THREE_D_LIGHTER_BELOW`], [`THREE_D_LIGHTER_STEP`] and [`THREE_D_DARKER`] count.
///
/// - unit: steps of lightness
/// - status: measured
pub const THREE_D_LIGHTNESS_STEPS: i64 = 240;

/// The lightnesses of a line's color below which the light band of a 3-D border style is
/// [`THREE_D_LIGHTER_STEP`] lighter than the line, once for each: a quarter and a half of
/// [`THREE_D_LIGHTNESS_STEPS`].
///
/// - unit: steps of lightness
/// - status: measured
pub const THREE_D_LIGHTER_BELOW: [i64; 2] = [60, 120];

/// How much lighter the light band of a 3-D border style is than its line, for each lightness
/// of [`THREE_D_LIGHTER_BELOW`] that the line's color lies below.
///
/// - unit: steps of lightness
/// - status: measured
pub const THREE_D_LIGHTER_STEP: i64 = 40;

/// How much darker the middle and the dark band of a 3-D border style are than its light band,
/// with the hue and the saturation of the line's color: the dark band's lightness, and the
/// middle band's own lightness, around which [`THREE_D_MIDDLE_SPREAD`] takes its two colors.
///
/// - unit: steps of lightness
/// - status: measured
pub const THREE_D_DARKER: [i64; 2] = [70, 80];

/// The steps of hue on the scale of [`THREE_D_LIGHTNESS_STEPS`] from one of red, yellow, green,
/// cyan, blue and magenta to the next: a sixth of the scale.
///
/// - unit: steps of hue
/// - status: measured
pub const THREE_D_HUE_SIXTH: i64 = 40;

/// How much darker and how much lighter than the middle band's own lightness, the first of
/// [`THREE_D_DARKER`] below the light band, the two colors lie whose mean is the middle band of
/// a 3-D border style in a color that is not a gray.
///
/// - unit: steps of lightness
/// - status: measured
pub const THREE_D_MIDDLE_SPREAD: [i64; 2] = [30, 30];

/// How much darker and how much lighter than the middle band's own lightness the two colors
/// lie whose mean is the middle band of a 3-D border style in a gray: one step further down
/// than [`THREE_D_MIDDLE_SPREAD`].
///
/// - unit: steps of lightness
/// - status: measured
pub const THREE_D_GRAY_MIDDLE_SPREAD: [i64; 2] = [31, 30];

/// The light, middle and dark bands of a 3-D border style in black or the automatic color.
///
/// - unit: red, green and blue
/// - status: measured
pub const THREE_D_BLACK_BANDS: [[u8; 3]; 3] = [[192, 192, 192], [96, 96, 96], [0, 0, 0]];

/// The light, middle and dark bands of a 3-D border style in white.
///
/// - unit: red, green and blue
/// - status: measured
pub const THREE_D_WHITE_BANDS: [[u8; 3]; 3] = [[255, 255, 255], [160, 160, 160], [128, 128, 128]];

/// The light and the dark shade of a line of the style `inset` or `outset` in the automatic
/// color, on a target that draws such lines in two shades (`DepthShades::SpacedTables`).
///
/// - unit: red, green and blue
/// - status: measured
pub const DEPTH_AUTO_SHADES: [[u8; 3]; 2] = [[240, 240, 240], [160, 160, 160]];

/// The dark shade of a line of the style `inset` or `outset` in a color is each channel of the
/// color divided by this, rounded down: half of it.
///
/// - unit: parts of a channel
/// - status: measured
pub const DEPTH_DARK_PARTS: u8 = 2;

/// The most items of a page's body with which a target that draws a table line or a paragraph
/// border line as its dashes draws them: a piece of a line whose dashes would take the page
/// beyond this many items is drawn whole, with the warning `limit-reached`
/// (`Limit::DashedItems`). Without the limit, a grid column as wide as a file can make it gives
/// a dashed line of any count of dashes. A bound of the work, not a measure of Word.
///
/// - unit: items
/// - status: limit
pub const MAX_DASHED_PAGE_ITEMS: usize = 1 << 20;

/// The base of hexadecimal values, such as the colors `FF0080` (ECMA-376 Part 1, 17.18.38).
///
/// - unit: radix
/// - status: specified
pub const HEX_RADIX: u32 = 16;

/// The colors of the highlight names (`ST_HighlightColor`, ECMA-376 Part 1, 17.18.40).
///
/// - unit: red, green and blue
/// - status: specified
pub const HIGHLIGHT_COLORS: [(&str, [u8; 3]); 16] = [
    ("black", [0, 0, 0]),
    ("blue", [0, 0, 255]),
    ("cyan", [0, 255, 255]),
    ("green", [0, 255, 0]),
    ("magenta", [255, 0, 255]),
    ("red", [255, 0, 0]),
    ("yellow", [255, 255, 0]),
    ("white", [255, 255, 255]),
    ("darkBlue", [0, 0, 128]),
    ("darkCyan", [0, 128, 128]),
    ("darkGreen", [0, 128, 0]),
    ("darkMagenta", [128, 0, 128]),
    ("darkRed", [128, 0, 0]),
    ("darkYellow", [128, 128, 0]),
    ("darkGray", [128, 128, 128]),
    ("lightGray", [192, 192, 192]),
];

/// The colors of the highlight names (`ST_HighlightColor`) in which Word for Windows fills a
/// highlighted run from `WEB_HIGHLIGHT_MODE`, in the order of `HIGHLIGHT_COLORS`: that table's
/// color for 10 names, and for `darkBlue`, `darkCyan`, `darkGreen`, `darkRed`, `darkGray` and
/// `lightGray` the color of the same name in the web's list of named colors.
///
/// - unit: red, green and blue
/// - status: measured
pub const SIX_WEB_HIGHLIGHT_COLORS: [(&str, [u8; 3]); 16] = [
    ("black", [0, 0, 0]),
    ("blue", [0, 0, 255]),
    ("cyan", [0, 255, 255]),
    ("green", [0, 255, 0]),
    ("magenta", [255, 0, 255]),
    ("red", [255, 0, 0]),
    ("yellow", [255, 255, 0]),
    ("white", [255, 255, 255]),
    ("darkBlue", [0, 0, 139]),
    ("darkCyan", [0, 139, 139]),
    ("darkGreen", [0, 100, 0]),
    ("darkMagenta", [128, 0, 128]),
    ("darkRed", [139, 0, 0]),
    ("darkYellow", [128, 128, 0]),
    ("darkGray", [169, 169, 169]),
    ("lightGray", [211, 211, 211]),
];

/// The share in percent of the foreground color in each percent pattern of shading (`ST_Shd`,
/// ECMA-376 Part 1): the number in the pattern's name, which rounds down the patterns of an
/// eighth, such as `pct12` for 12.5%.
///
/// - unit: percent
/// - status: specified
pub const SHADING_PERCENTS: [(&str, i64); 23] = [
    ("pct5", 5),
    ("pct10", 10),
    ("pct12", 12),
    ("pct15", 15),
    ("pct20", 20),
    ("pct25", 25),
    ("pct30", 30),
    ("pct35", 35),
    ("pct37", 37),
    ("pct40", 40),
    ("pct45", 45),
    ("pct50", 50),
    ("pct55", 55),
    ("pct60", 60),
    ("pct62", 62),
    ("pct65", 65),
    ("pct70", 70),
    ("pct75", 75),
    ("pct80", 80),
    ("pct85", 85),
    ("pct87", 87),
    ("pct90", 90),
    ("pct95", 95),
];

// The calendar of `DATE` and `TIME` fields.

/// The months of a year, and the number of the last month.
///
/// - unit: months
/// - status: specified
pub const MONTHS_PER_YEAR: u8 = 12;

/// The number of the last day that a month can have.
///
/// - unit: days
/// - status: specified
pub const MAX_DAY_OF_MONTH: u8 = 31;

/// The hours of a day.
///
/// - unit: hours
/// - status: specified
pub const HOURS_PER_DAY: u8 = 24;

/// The hours of a half day, from midnight or from noon, which the 12-hour clock counts.
///
/// - unit: hours
/// - status: specified
pub const HOURS_PER_HALF_DAY: u8 = 12;

/// The minutes of an hour.
///
/// - unit: minutes
/// - status: specified
pub const MINUTES_PER_HOUR: u8 = 60;

/// The largest absolute hour offset permitted in an `xsd:dateTime` timezone (W3C XML Schema
/// Part 2, section 3.2.7.3: `-14:00` through `+14:00`).
///
/// - unit: hours
/// - status: specified
pub const MAX_XSD_TZ_OFFSET_HOURS: u8 = 14;

/// The seconds that a minute can have, with room for a leap second.
///
/// - unit: seconds
/// - status: specified
pub const MAX_SECONDS_PER_MINUTE: u8 = 61;

/// The days of a week.
///
/// - unit: days
/// - status: specified
pub const DAYS_PER_WEEK: i32 = 7;

/// The number of March, the first month after the leap day.
///
/// - unit: month
/// - status: specified
pub const MARCH: usize = 3;

/// The days of each month of a common year of the Gregorian calendar, from January; February
/// has one more in a leap year.
///
/// - unit: days
/// - status: specified
pub const MONTH_DAYS: [u8; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/// The leap years of the Gregorian calendar: every fourth year, except every hundredth, except
/// every four hundredth.
///
/// - unit: years
/// - status: specified
pub const LEAP_YEAR_CYCLES: (i32, i32, i32) = (4, 100, 400);

/// The shifts of Sakamoto's method for the day of the week of the first of each month.
///
/// - unit: days
/// - status: derived
pub const WEEKDAY_SHIFTS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];

/// The years of a century, which a two-digit year (`yy`) leaves out.
///
/// - unit: years
/// - status: specified
pub const YEARS_PER_CENTURY: i32 = 100;

/// The digits of a four-digit year (`yyyy`).
///
/// - unit: digits
/// - status: specified
pub const YEAR_DIGITS: usize = 4;

/// The letters of a short day or month name, such as `ddd` and `MMM`, and of its picture item
/// (ECMA-376 Part 1, 17.16.4.1).
///
/// - unit: letters
/// - status: specified
pub const SHORT_NAME_LETTERS: usize = 3;

/// The letters of the picture item of a full day or month name, such as `dddd` and `MMMM`.
///
/// - unit: letters
/// - status: specified
pub const FULL_NAME_LETTERS: usize = 4;

/// The epoch year of Excel's 1900 serial date system (ECMA-376 Part 1, 18.17.4.1).
///
/// - unit: years
/// - status: specified
pub const EXCEL_1900_EPOCH_YEAR: i32 = 1900;

/// The epoch year of Excel's 1904 serial date system (ECMA-376 Part 1, 18.17.4.1).
///
/// - unit: years
/// - status: specified
pub const EXCEL_1904_EPOCH_YEAR: i32 = 1904;

/// The fictitious 1900-02-29 serial number in Excel's 1900 date system (ECMA-376 Part 1, 18.17.4.1).
///
/// - unit: days
/// - status: specified
pub const EXCEL_1900_LEAP_SERIAL: i64 = 60;

/// The largest valid Excel 1900 serial date (`9999-12-31`, ECMA-376 Part 1, 18.17.4.1).
///
/// - unit: days
/// - status: specified
pub const EXCEL_MAX_DATE_SERIAL: i64 = 2_958_465;

/// Cap on expanded calendar slots for a chart date axis (`<c:dateAx>`), bounding memory and work
/// on malformed or extreme date ranges.
///
/// - unit: slots
/// - status: limit
pub const MAX_CHART_DATE_SLOTS: usize = 10_000;

// Lists.

/// The levels of a list (`w:ilvl` from 0 to 8, ECMA-376 Part 1, 17.9.3).
///
/// - unit: levels
/// - status: specified
pub const LIST_LEVELS: usize = 9;

// Outline levels.

/// The outline level of body text (`w:outlineLvl`, ECMA-376 Part 1, 17.3.1.20), the largest
/// that the element may give: a paragraph at it is no heading. The levels of headings are 0 to
/// 8.
///
/// - unit: outline level
/// - status: specified
pub const BODY_TEXT_OUTLINE_LEVEL: u8 = 9;

/// The first and the last octet of a list level (`w:ilvl`, its value modulo 256) at which a
/// paragraph shows no number and takes no property of its list's levels, when the level reads
/// by its octet.
///
/// - unit: octet values
/// - status: measured
pub const UNNUMBERED_LEVEL_OCTETS: [u8; 2] = [9, 12];

/// The octet of a list level (`w:ilvl`, its value modulo 256) above the last octet without a
/// number at which a paragraph stands at the first level, when the level reads by its octet.
/// Every other octet above the levels stands at the deepest level.
///
/// - unit: octet value
/// - status: measured
pub const FIRST_LEVEL_OCTET: u8 = 15;

/// The place values of decimal numbers that English number words name: ten, a hundred and a
/// thousand.
///
/// - unit: number
/// - status: specified
pub const DECIMAL_PLACES: (i64, i64, i64) = (10, 100, 1_000);

/// The first number that `cardinalText` writes as digits, because it has no words below a
/// million.
///
/// - unit: number
/// - status: limit
pub const CARDINAL_TEXT_LIMIT: i64 = 1_000_000;

/// The letters of the alphabet that `lowerLetter` and `upperLetter` count with.
///
/// - unit: letters
/// - status: specified
pub const ALPHABET_LETTERS: i64 = 26;

/// The first number that `lowerLetter` and `upperLetter` write as digits, because a number from
/// the file could otherwise ask for a label of any length. Its labels have at most 3,847
/// letters.
///
/// - unit: number
/// - status: limit
pub const LETTER_LIMIT: i64 = 100_000;

/// The letters of the Arabic alphabet that `arabicAlpha` and `arabicAbjad` count with.
///
/// - unit: letters
/// - status: specified
pub const ARABIC_LETTERS: i64 = 28;

/// The numbers that Hebrew numerals (`hebrew1`) write as nine and a sign of ones, ט and ו and
/// ט and ז, rather than as ten and a sign of ones.
///
/// - unit: number
/// - status: measured
pub const HEBREW_NINE_AND: [i64; 2] = [15, 16];

/// The times that a sign of `russianLower`, `russianUpper` and `chicago` repeats at most:
/// after the last sign repeated this many times, the labels start again from the first sign
/// once.
///
/// - unit: times
/// - status: measured
pub const SIGN_REPEATS: i64 = 30;

/// The length of the cycle of the Hebrew and Arabic formats (`hebrew1`, `arabicAlpha`,
/// `arabicAbjad`): a number above it is written as the number modulo it.
///
/// - unit: number
/// - status: measured
pub const RIGHT_TO_LEFT_CYCLE: i64 = 392;

/// The first number that `chineseCounting` and `taiwaneseCounting` write digit by digit; below
/// it they count with signs of units.
///
/// - unit: number
/// - status: measured
pub const SHORT_COUNTING_LIMIT: i64 = 100;

/// The first number for which `japaneseDigitalTenThousand` writes nothing.
///
/// - unit: number
/// - status: measured
pub const TEN_THOUSAND_DIGITS_LIMIT: i64 = 10_000;

/// The largest number that `hindiNumbers` and `thaiNumbers` write as it is; a larger number is
/// written modulo it.
///
/// - unit: number
/// - status: measured
pub const DIGIT_SIGN_WRAP: i64 = 32_767;

/// The first number that the counting formats with signs of units write as decimal digits,
/// because they have no unit above ten thousand.
///
/// - unit: number
/// - status: limit
pub const COUNTING_LIMIT: i64 = 100_000_000;

/// The roman numerals with their values, largest first.
///
/// - unit: number
/// - status: specified
pub const ROMAN_NUMERALS: [(i64, &str); 13] = [
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];

/// The first number that roman numerals cannot write, which F-Office writes in digits.
///
/// - unit: number
/// - status: specified
pub const ROMAN_LIMIT: i64 = 4_000;

// The markup pane of comments.

/// The steps of the page scale of a print with markup: a scale is a whole number of 1/300.
///
/// - unit: steps
/// - status: fitted
pub const MARKUP_SCALE_STEPS: i64 = 300;

/// What the printed sheet leaves of the paper's width.
///
/// - unit: device dots
/// - status: fitted
pub const MARKUP_PAPER_MARGIN: i64 = 32;

/// How far the markup area reaches right of the text column: 266.4 pt.
///
/// - unit: device dots
/// - status: fitted
pub const MARKUP_REACH: i64 = 1_110;

/// Where the gray markup area starts right of the text column.
///
/// - unit: device dots
/// - status: fitted
pub const MARKUP_GRAY_START: i64 = 38;

/// Where a balloon starts right of the text column.
///
/// - unit: device dots
/// - status: fitted
pub const BALLOON_START: i64 = 131;

/// The width of a balloon: 230.4 pt.
///
/// - unit: device dots
/// - status: fitted
pub const BALLOON_WIDTH: i64 = 960;

/// The room between a balloon's side and its text.
///
/// - unit: device dots
/// - status: fitted
pub const BALLOON_PADDING: i64 = 19;

/// The room between a balloon's top and the top of its first line.
///
/// - unit: device dots
/// - status: fitted
pub const BALLOON_TOP: i64 = 9;

/// The room between the bottom of a balloon's last line and the top of the next balloon.
///
/// - unit: device dots
/// - status: fitted
pub const BALLOON_BOTTOM: i64 = 14;

/// Where the gray markup area starts right of the text column, on the page, where the
/// balloons have round corners: 7.11 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const ROUND_MARKUP_GRAY_START: Length = point_parts(711, PERCENT);

/// Where the middle of a round balloon's line starts right of the text column, on the page:
/// 30.87 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const ROUND_BALLOON_LEFT: Length = point_parts(3_087, PERCENT);

/// The width of a round balloon between the middles of its sides' lines, on the page:
/// 232.93 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const ROUND_BALLOON_WIDTH: Length = point_parts(23_293, PERCENT);

/// The radius of a round balloon's corners at the middle of its line, on the page: 3.00 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const ROUND_BALLOON_RADIUS: Length = point_parts(300, PERCENT);

/// The steps of an inch that hold the width of a round balloon's line on the paper: the line
/// is a whole number of them wide, the nearest to its width on the page times the scale.
///
/// - unit: steps per inch
/// - status: measured
pub const ROUND_BALLOON_LINE_STEPS_PER_INCH: i64 = 3_000;

/// The width of a round balloon's line on the page, in steps of 1/3000 in: 0.48 pt.
///
/// - unit: steps of 1/3000 in
/// - status: measured
pub const ROUND_BALLOON_LINE: i64 = 20;

/// The distance between the middles of the lines of two round balloons, one below the other,
/// when the lower one's anchor lies above the upper one's bottom, on the page: 1.20 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const ROUND_BALLOON_GAP: Length = point_parts(120, PERCENT);

/// Where a round balloon's connector leaves its left edge below the middle of its top line, on
/// the page: 6.00 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CONNECTOR_DROP: Length = point_parts(600, PERCENT);

/// Where a round balloon's connector turns from its slant to the anchor line, right of the
/// text column, on the page: 4.47 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CONNECTOR_ELBOW: Length = point_parts(447, PERCENT);

/// The side of each square of a round balloon's dotted connector, on the paper: 0.14 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CONNECTOR_DOT: Length = point_parts(14, PERCENT);

/// The distance from one square of a round balloon's dotted connector to the next, on the
/// paper: 0.28 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CONNECTOR_STEP: Length = point_parts(28, PERCENT);

/// The base of a change mark, the triangle that marks the anchor of a change of formatting or
/// of a deleted cell at the end of a round balloon's connector, on the page: 2.88 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHANGE_MARK_BASE: Length = point_parts(288, PERCENT);

/// The height of a change mark, from its base to its tip, on the page: 3.00 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHANGE_MARK_HEIGHT: Length = point_parts(300, PERCENT);

/// How far the middle of a change mark's base lies below the middle of the level line that it
/// ends, on the paper: 0.06 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CHANGE_MARK_DROP: Length = point_parts(6, PERCENT);

/// The width of the line about a change mark, on the paper: 0.144 pt.
///
/// - unit: thousandths of a point
/// - status: measured
pub const CHANGE_MARK_LINE: Length = point_parts(144, THOUSANDTHS);

/// Where the tip of the change mark of a change of a paragraph's properties lies right of the
/// text column, on the page: 0.09 pt. The mark points left, and the short level line from the
/// connector's elbow ends at its base.
///
/// - unit: hundredths of a point
/// - status: measured
pub const PARAGRAPH_CHANGE_MARK_TIP: Length = point_parts(9, PERCENT);

/// How far the top of the bar of a comment's bracket lies below the top of its line in whole
/// pixels of the layout device, on the page: 0.47 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const BRACKET_TOP_INSET: Length = point_parts(47, PERCENT);

/// How far the bottom of the bar of a comment's bracket lies above the bottom of its line in
/// whole pixels of the layout device, on the page: 0.20 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const BRACKET_BOTTOM_INSET: Length = point_parts(20, PERCENT);

/// How far the left edge of the bar of an opening bracket lies left of the left edge of the
/// fill of the comment's range, on the page: 0.25 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const OPENING_BRACKET_GAP: Length = point_parts(25, PERCENT);

/// How far the left edge of the bar of a closing bracket lies right of the right edge of the
/// fill of the comment's range, on the page: 0.23 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const CLOSING_BRACKET_GAP: Length = point_parts(23, PERCENT);

/// The width of the bar and of the serifs of a comment's bracket, on the paper: 0.14 pt.
///
/// - unit: hundredths of a point
/// - status: measured
pub const BRACKET_LINE: Length = point_parts(14, PERCENT);

/// How far the middle of each serif of a comment's bracket runs across and up or down, on the
/// page: 0.24 pt, two dots of 600 per inch.
///
/// - unit: hundredths of a point
/// - status: measured
pub const BRACKET_SERIF_RUN: Length = point_parts(24, PERCENT);

/// Where the middle of a serif of a comment's bracket starts from the end of the middle of its
/// bar, on the page: 0.12 pt above it for the top serif, and 0.12 pt below it and 0.12 pt
/// toward the range for the bottom serif.
///
/// - unit: hundredths of a point
/// - status: measured
pub const BRACKET_SERIF_START: Length = point_parts(12, PERCENT);

/// The color of a deleted table cell's round balloon, of its line, its connector and its
/// change mark, whoever deleted it.
///
/// - unit: red, green and blue
/// - status: measured
pub const DELETED_CELL_COLOR: [u8; 3] = [239, 112, 188];

/// The extra offset of the page from the top of the paper.
///
/// - unit: tenths of a device dot
/// - status: fitted
pub const MARKUP_TOP_OFFSET: i64 = 27;

/// The point about which the page scale shrinks its x offset.
///
/// - unit: device dots
/// - status: fitted
pub const MARKUP_X_PIVOT: i64 = 16;

/// The size of balloon text without a "Balloon Text" style.
///
/// - unit: half-points
/// - status: fitted
pub const BALLOON_SIZE: i64 = 18;

/// The color of the markup area.
///
/// - unit: red, green and blue
/// - status: fitted
pub const MARKUP_GRAY: [u8; 3] = [242, 242, 242];

/// The fill of a balloon.
///
/// - unit: red, green and blue
/// - status: fitted
pub const BALLOON_FILL: [u8; 3] = [213, 237, 255];

/// The colors that the words of a tracked change of formatting's balloon name by a name; the
/// words give any other color as a custom color by its red, green and blue.
///
/// - unit: red, green and blue, with the name
/// - status: measured
pub const FORMAT_WORD_COLORS: [([u8; 3], &str); 3] = [
    ([0xFF, 0x00, 0x00], "Red"),
    ([0x00, 0x00, 0xFF], "Blue"),
    ([0xFF, 0xFF, 0x00], "Yellow"),
];

/// The outline of a balloon.
///
/// - unit: red, green and blue
/// - status: fitted
pub const BALLOON_LINE: [u8; 3] = [0, 120, 212];

// Sections.

/// The page size when a section gives none: US Letter, as Word uses it.
///
/// - unit: twips
/// - status: measured
pub const DEFAULT_PAGE_SIZE: (Length, Length) = (twips(12_240), twips(15_840));

/// The page size of a document whose body has no section properties at all, on a target whose
/// default template has an A4 page: 210 by 297 mm, to whole twips.
///
/// - unit: twips
/// - status: measured
pub const A4_PAGE_SIZE: (Length, Length) = (twips(11_906), twips(16_838));

/// The smallest page width and height that the target prints, where the quirk `SmallPageSides`
/// says so: 0.1 inch. A side below it, also a side of 0, is printed and laid out at this side.
///
/// - unit: twips
/// - status: measured
pub const SMALLEST_PAGE_SIDE: Length = twips(144);

/// Each page margin when a section gives none: one inch.
///
/// - unit: twips
/// - status: measured
pub const DEFAULT_MARGIN: Length = twips(1_440);

/// The distance of the header from the top edge, and of the footer from the bottom edge, when a
/// section gives none: half an inch.
///
/// - unit: twips
/// - status: measured
pub const DEFAULT_HEADER_DISTANCE: Length = twips(720);

/// The indent step of Word's built-in list: each level hangs its label by one step, and its text
/// lies one step further right than the level before's.
///
/// - unit: twips
/// - status: measured
pub const BUILT_IN_LIST_INDENT: Length = twips(720);

/// The space between text columns when `w:cols` gives none: half an inch (ECMA-376 Part 1,
/// 17.6.4).
///
/// - unit: twips
/// - status: specified
pub const COLUMN_SPACE: Length = twips(720);

/// The width of the line that a target draws between two text columns of a section with
/// `w:sep` (`ColumnSeparator::SpaceMiddle`): 6 dots at 600 dots per inch, its left edge half
/// this width left of the space's middle.
///
/// - unit: pt
/// - status: measured
pub const COLUMN_SEPARATOR_WIDTH: Length = point_parts(72, PERCENT);

/// The most text columns whose own widths a section keeps. A section with more columns of
/// their own widths gets columns of equal width.
///
/// - unit: columns
/// - status: limit
pub const MAX_COLUMNS: usize = 8;

/// The most trials of balanced columns: the layouts of a section's blocks below a limit that
/// grows from the mean height of its columns until they fit. Each trial raises the limit by at
/// least one point, so this many trials balance the columns of every page up to 2,048 points
/// high, more than 28 inches. After the last trial the columns stay as they fill, with the
/// warning `limit-reached` (`Limit::BalanceTrials`). Without the limit, a page as high as a
/// file can make it asks for a trial for each of its points. A bound of the work, not a
/// measure of Word.
///
/// - unit: trials
/// - status: limit
pub const MAX_BALANCE_TRIALS: usize = 2_048;

/// The most text columns that Word gives a section. ECMA-376 allows any number in `w:num` of
/// `w:cols`, and [MS-OI29500] says that Word takes a number from 1 to 45 (Part 1, 17.6.4, a).
///
/// - unit: columns
/// - status: specified
pub const MAX_COLUMN_COUNT: usize = 45;

/// The distance between line numbers and the text when `w:lnNumType` gives none: a quarter
/// inch.
///
/// - unit: twips
/// - status: fitted
pub const LINE_NUMBER_DISTANCE: Length = twips(360);

/// The heading levels whose number can start a page number (`w:chapStyle`), from "heading 1"
/// to "heading 9".
///
/// - unit: levels
/// - status: specified
pub const HEADING_LEVELS: u8 = 9;

// Tracked changes.

/// The colors that Word's PDFs give the tracked changes of an author. How Word picks an
/// author's color in its session is not known, so F-Office picks one from the author's name.
///
/// - unit: red, green and blue
/// - status: unknown
pub const AUTHOR_COLORS: [[u8; 3]; 5] = [
    [177, 70, 194],
    [136, 23, 152],
    [204, 53, 149],
    [73, 130, 5],
    [0, 120, 212],
];

/// The colors of a document's authors where the target numbers them in the order in which it
/// meets them: the author numbered n draws its tracked changes, the lines of its balloons and
/// its deleted cells in the color n, from the first again after the last.
///
/// - unit: red, green and blue
/// - status: measured
pub const ORDERED_AUTHOR_COLORS: [[u8; 3]; 20] = [
    [209, 52, 56],
    [0, 120, 212],
    [92, 46, 145],
    [73, 130, 5],
    [204, 53, 149],
    [113, 96, 232],
    [3, 131, 135],
    [109, 87, 0],
    [207, 15, 31],
    [78, 106, 237],
    [177, 70, 194],
    [57, 65, 70],
    [11, 106, 11],
    [202, 80, 16],
    [117, 11, 28],
    [93, 90, 88],
    [136, 23, 152],
    [105, 121, 126],
    [0, 91, 112],
    [142, 86, 46],
];

/// The fills of the balloons of a document's authors, and of the highlights of the words that
/// their comments mark, in the order of [`ORDERED_AUTHOR_COLORS`]: each lies within one step of
/// each byte of its color with the hue and the saturation kept and a lightness of 0.9167.
///
/// - unit: red, green and blue
/// - status: measured
pub const ORDERED_AUTHOR_FILLS: [[u8; 3]; 20] = [
    [248, 220, 221],
    [213, 237, 255],
    [234, 223, 244],
    [236, 253, 215],
    [247, 221, 237],
    [222, 218, 250],
    [214, 253, 254],
    [255, 247, 213],
    [252, 216, 219],
    [217, 223, 251],
    [242, 223, 244],
    [232, 235, 236],
    [217, 251, 217],
    [252, 228, 216],
    [252, 216, 221],
    [235, 234, 233],
    [245, 218, 250],
    [232, 235, 236],
    [213, 247, 255],
    [244, 233, 223],
];

/// The color of moved text where the target marks moves apart from insertions and deletions,
/// whoever moved it.
///
/// - unit: red, green and blue
/// - status: measured
pub const MOVE_COLOR: [u8; 3] = [44, 98, 52];

/// The offset basis and the prime of the 32-bit FNV-1a hash, which picks an author's color
/// from the author's name.
///
/// - unit: hash constants
/// - status: specified
pub const FNV_32: (u32, u32) = (0x811c_9dc5, 0x0100_0193);

// Drawings.

/// The step to which `AreaShare::WholeTenths` cuts a share of an area of the page toward zero:
/// a tenth of a percent.
///
/// - unit: thousandths of a percent
/// - status: measured
pub const AREA_SHARE_STEP: i64 = THOUSANDTHS / 10;

/// How much wider than its line a frame without a width that holds one line is, where the
/// target's `FrameFittedWidth` is `HalfTwipWider`: 319 EMU, 0.5024 twip. The line's width counts
/// at its nominal size. The value fits Word's frames aligned right in twelve fonts at sizes from
/// 10 to 15.5 points to within about 0.002 twip; why Word adds about half a twip, and what makes
/// the last 0.002 twip, is not known.
///
/// - unit: EMU
/// - status: measured
pub const FRAME_FITTED_ROOM: Length = emus(319);

/// The insets of a DrawingML text box when `bodyPr` gives none: 0.1 inch at the sides and 0.05
/// inch above and below (ECMA-376 Part 1, 21.1.2.1.1).
///
/// - unit: EMU
/// - status: specified
pub const TEXT_BOX_INSETS: (Length, Length) = (emus(91_440), emus(45_720));

/// The share `(part, whole)` of a line's height placed above the baseline in a SmartArt shape's
/// text (`dsp:txBody`) when automatic line spacing exceeds single spacing (`> 100%`): three
/// quarters of the line's extra spacing above single, starting from the smaller of the font's
/// ascent and three quarters of its single line.
///
/// - unit: fraction
/// - status: measured
pub const SMARTART_TALL_BASELINE_SHARE: (i64, i64) = (3, 4);

/// The insets of a VML text box when `inset` gives none: 0.1 inch at the sides and 0.05 inch
/// above and below (ECMA-376 Part 4, 14.1.2.22).
///
/// - unit: thousandths of a point
/// - status: specified
pub const VML_TEXT_BOX_INSETS: (Length, Length) = (
    point_parts(7_200, THOUSANDTHS),
    point_parts(3_600, THOUSANDTHS),
);

/// The distance between a VML shape with square, tight or through wrap and the text at its
/// sides, when `mso-wrap-distance-left` and `-right` give none (ECMA-376 Part 4, 14.1.2.19).
///
/// - unit: pt
/// - status: specified
pub const VML_WRAP_DISTANCE: Length = points(9);

/// The corner radius of a VML round rectangle when `arcsize` gives none: 0.2 of half its
/// shorter side (ECMA-376 Part 4, 14.1.2.17).
///
/// - unit: 100,000ths
/// - status: specified
pub const VML_ARC_SIZE: i64 = 20_000;

/// The default corner adjust value of the built-in VML rounded rectangle preset shape type
/// (`_x0000_t2`, `msosptRoundRectangle`): 3,600 in the 21,600 coordinate space, one sixth of
/// the shorter side (MS-ODRAW 2.4.2).
///
/// - unit: VML coordinates
/// - status: specified
pub const VML_ROUND_RECT_TYPE_ADJUST: i64 = 3_600;

/// The default `coordsize` of a VML group (`v:group`) across and down when `coordsize` gives
/// none (ECMA-376 Part 4, 14.1.2.7).
///
/// - unit: group coordinates
/// - status: specified
pub const VML_GROUP_COORDINATES: i64 = 1_000;

/// The width of a VML shape's line when `strokeweight` gives none: 0.75 pt (ECMA-376 Part 4,
/// 14.1.2.19).
///
/// - unit: share of a point
/// - status: specified
pub const VML_STROKE_WEIGHT: Length = point_parts(3, 4);

/// The default horizontal and vertical offset of a VML `v:shadow` when `offset` gives none:
/// 2 pt (ECMA-376 Part 4, 14.1.2.18).
///
/// - unit: points
/// - status: specified
pub const VML_SHADOW_OFFSET: Length = points(2);

/// The default sRGB color of a VML `v:shadow` when `color` gives none: `gray` (`#808080`,
/// ECMA-376 Part 4, 14.1.2.18).
///
/// - unit: 8-bit sRGB channels
/// - status: specified
pub const VML_SHADOW_COLOR: [u8; 3] = [128, 128, 128];

/// The device on which an outlined inline VML rectangle with an anchor lock allocates room.
///
/// - unit: dots per inch
/// - status: measured
pub const VML_ANCHOR_DOTS_PER_INCH: i64 = 96;

/// The pixels on which an inline VML shape without a picture, a line or a horizontal rule takes
/// its room under `InlineVmlSize::PixelRoom`: its size in the nearest whole pixel, when that is
/// larger than its size in the nearest twip.
///
/// - unit: pixels per inch
/// - status: measured
pub const VML_ROOM_PIXELS_PER_INCH: i64 = 96;

/// The share of its room that a horizontal rule without `o:hrpct` takes: the whole room, in
/// tenths of a percent, whatever width its style writes.
///
/// - unit: tenths of a percent
/// - status: measured
pub const HORIZONTAL_RULE_WHOLE_SHARE: i64 = 1_000;

/// The room that a horizontal rule keeps on its line above it and below it. The rule's line
/// is at least the rule's height and twice this room high, and the rule's bottom stands this
/// room, in whole dots of the device, above the bottom of its line, also in whole dots.
///
/// - unit: points
/// - status: measured
pub const HORIZONTAL_RULE_MARGIN: Length = point_parts(5, 2);

/// The width of each side of the engraved edge of a standard horizontal rule, painted inside
/// the rule's box after its fill and its line.
///
/// - unit: points
/// - status: measured
pub const HORIZONTAL_RULE_EDGE: Length = point_parts(24, 100);

/// The color of the top and the left side of the engraved edge of a standard horizontal rule.
///
/// - unit: 8-bit sRGB channels
/// - status: measured
pub const HORIZONTAL_RULE_DARK_EDGE: [u8; 3] = [160, 160, 160];

/// The color of the bottom and the right side of the engraved edge of a standard horizontal
/// rule.
///
/// - unit: 8-bit sRGB channels
/// - status: measured
pub const HORIZONTAL_RULE_LIGHT_EDGE: [u8; 3] = [227, 227, 227];

/// The pixels of an image without a density of its own in an inch, for the natural size of an
/// inline VML picture under `VmlPictureRoom::NaturalScale`.
///
/// - unit: pixels per inch
/// - status: measured
pub const VML_PICTURE_PIXELS_PER_INCH: i64 = 96;

/// The steps of a whole in which an inline VML picture under `VmlPictureRoom::NaturalScale`
/// scales its image's natural size, and the preview of an embedded object under
/// `VmlPreviewRoom::OriginalScale` its object's original size: whole thousandths.
///
/// - unit: steps per whole
/// - status: measured
pub const VML_PICTURE_SCALE_STEPS: i64 = 1_000;

/// The pixels to which the box of a VML text path's turned letters grows under
/// `VmlTextPath::InkAligned`, before an alignment aligns it: each edge of the box of the
/// letters' outline points goes outward to a whole pixel counted from the top left corner of
/// the shape's box before its turn.
///
/// - unit: pixels per inch
/// - status: measured
pub const VML_TEXT_PATH_PIXELS_PER_INCH: i64 = 96;

/// The pixels of a floating VML drawing's pixel box under `VmlAlignedBox::PixelBox`: on each
/// axis, its width or height in the nearest whole pixel, a half up, when that is larger, which
/// an alignment aligns in place of the drawing's own box.
///
/// - unit: pixels per inch
/// - status: measured
pub const VML_ALIGNED_PIXELS_PER_INCH: i64 = 96;

/// The steps of a whole in which a VML text path under `VmlTextPath::InkAligned` fills its
/// letters with the opacity of its fill: the opacity in 65,536ths goes to the nearest whole
/// step, a half up, and the fill mixes with white by that many steps.
///
/// - unit: steps per whole
/// - status: measured
pub const VML_TEXT_PATH_ALPHA_STEPS: i64 = 255;

/// The steps of a millimeter in which a target under `WmfForm::ScreenForm` holds the own size
/// of the WMF file of a VML picture, inline or floating, rounded down, before it rounds that size
/// to whole pixels of the screen, and the origin of the bounding box of the WMF file of a
/// DrawingML picture, rounded to the nearest, a half down, where its box starts: hundredths of a
/// millimeter.
///
/// - unit: steps per millimeter
/// - status: measured
pub const WMF_SIZE_STEPS_PER_MILLIMETER: u64 = 100;

/// The coordinates of a wrap polygon across a drawing's width and height: from 0 to 21,600.
///
/// - unit: polygon steps
/// - status: specified
pub const WRAP_POLYGON_WHOLE: i64 = 21_600;

/// The font size of a DrawingML run of a SmartArt drawing when `sz` gives none. ECMA-376 takes
/// it from `a:defRPr`, and [MS-OI29500] says that Office uses 1800 hundredths of a point when
/// nothing gives it (Part 1, 21.1.2.3.9, e). A run without `sz` takes the size of its
/// paragraph's level in the body's list style (`a:lstStyle`), and this size without one.
///
/// - unit: pt
/// - status: specified
pub const DRAWING_FONT_SIZE: i64 = 18;

/// The font size of a DrawingML run of a shape over a chart (`c:userShapes`) when neither its
/// `sz` nor its paragraph's level in the body's list style gives one. Word draws such a run at
/// 11 pt, whatever size the document's defaults and the chart's own text give.
///
/// - unit: pt
/// - status: measured
pub const CHART_SHAPE_FONT_SIZE: i64 = 11;

/// The line of a DrawingML paragraph whose spacing is a share of a line: 1.2 times the font
/// size. No specification gives the factor: ECMA-376 makes `a:spcPct` a share of the largest
/// text size on the line (Part 1, 21.1.2.2.11), and [MS-OI29500] adds nothing to it. Whether
/// Word takes 1.2 times the size is not known.
///
/// - unit: share of the font size
/// - status: fitted
pub const DRAWING_LINE_SCALE: (i64, i64) = (6, 5);

// Lines and paragraphs.

/// The parts of a point in which Word for Windows holds the height of a line of automatic
/// spacing at or above single spacing whose faces' units per em divide
/// [`WHOLE_HEIGHT_UNITS_PER_EM`]: the faces' single line times the spacing in 240ths, rounded to a whole part, a half up,
/// with the tops of the lines added exactly (`LineHeightUnit::Whole4096ths`).
///
/// - unit: parts of a point
/// - status: measured
pub const HEIGHT_PARTS_PER_POINT: i64 = 4096;

/// The units per em that the units per em of a face divide, such as 256, 1,024 and 2,048, whose
/// lines Word for Windows holds in whole [`HEIGHT_PARTS_PER_POINT`]: at every size in half
/// points, such a face's single line is a whole number of those parts. The lines of faces of
/// other units per em, such as 1,000 and 4,096, keep F-Office's height.
///
/// - unit: font units per em
/// - status: measured
pub const WHOLE_HEIGHT_UNITS_PER_EM: u16 = 2048;

/// How much taller a line of a turned cell's text, or of a text box whose body turns its text,
/// is than an upright one, as a share of the line's largest font size, where the target's `TurnedLineRoom` is `SizeShare`: a 32nd, half
/// above the text and half below it. Why Word adds it is not known.
///
/// - unit: share of the font size
/// - status: measured
pub const TURNED_LINE_ROOM: (i64, i64) = (1, 32);

/// Where an exact line height puts the baseline: at four fifths of the line, whatever the
/// font. Why Word puts it there is not known.
///
/// - unit: share of the line height
/// - status: unknown
pub const EXACT_BASELINE: (i64, i64) = (4, 5);

/// How far below the baseline an East Asian face anchors its `w:textAlignment="bottom"` edge on
/// Word for Windows: three quarters of its pixel descent (`round_half_up(3 * descent / 4)`),
/// whereas a non-East-Asian face anchors at half its pixel descent (`floor(descent / 2)`).
///
/// - unit: share of the face's pixel descent
/// - status: measured
pub const EAST_ASIAN_BOTTOM_ANCHOR: (i64, i64) = (3, 4);

/// The length of the pieces in which Word lays out a paragraph's text from compatibility mode
/// [`TEXT_PIECE_MODE`]: at each multiple of it, counted in UTF-16 code units from the start of
/// each run and from the paragraph's first character on each page, the PDF writer starts a new
/// text object.
///
/// - unit: characters
/// - status: measured
pub const TEXT_PIECE_LENGTH: usize = 256;

/// The length of the text buffers in which Word gathers the text of a document's runs: a run
/// that does not fit in the rest of the buffer starts a new buffer, and with it a new text
/// object and a new count of the text pieces.
///
/// - unit: characters
/// - status: measured
pub const TEXT_BUFFER_LENGTH: usize = 512;

/// The length in a text buffer of each mark of Word's text that is no character of a run's
/// text: the end of a paragraph, the end of a table cell after the end of the cell's last
/// paragraph, the end of a table row, a tab, a line break, and each of the three marks of a
/// field.
///
/// - unit: characters
/// - status: measured
pub const TEXT_BUFFER_MARK_LENGTH: usize = 1;

/// The characters that the text buffer of a document's body holds before the document's
/// first character: 4.
///
/// - unit: characters
/// - status: measured
pub const TEXT_BUFFER_FIRST_FILL: usize = 4;

/// The extra boundary marks in Word's text-box story buffer before the first text box (beyond
/// [`TEXT_BUFFER_FIRST_FILL`]) and after each text box (beyond its paragraphs' marks): 2.
///
/// - unit: characters
/// - status: measured
pub const TEXT_BOX_BUFFER_BOUNDARY_LENGTH: usize = 2;

/// The extra characters in Word's header/footer story buffer before the first header or footer
/// story (beyond [`TEXT_BUFFER_FIRST_FILL`], giving a starting fill of 13): 9.
///
/// - unit: characters
/// - status: measured
pub const HEADER_FOOTER_BUFFER_PREFIX_LENGTH: usize = 9;

/// The characters that a `HYPERLINK` field takes in a text buffer beyond its three marks, its
/// code and its result, also the field that Word makes of a hyperlink, where it stands after
/// the field's start, and a reference with the link switch: 1.
///
/// - unit: characters
/// - status: derived
pub const HYPERLINK_FIELD_EXTRA_LENGTH: usize = 1;

/// The characters of the switch that the code of the field that Word makes of a hyperlink
/// holds when the hyperlink does not record history (`w:history` not on): 3.
///
/// - unit: characters
/// - status: derived
pub const HYPERLINK_HISTORY_OFF_LENGTH: usize = 3;

/// The length of the pieces of a paragraph's text in a document of a compatibility mode before
/// [`TEXT_PIECE_MODE`], or of none.
///
/// - unit: characters
/// - status: measured
pub const OLD_MODE_TEXT_PIECE_LENGTH: usize = 512;

/// The steps of an em in which Word's PDFs write each glyph advance: thousandths of an em with
/// one more decimal.
///
/// - unit: steps of an em
/// - status: fitted
pub const PDF_ADVANCE_STEPS: i64 = 10_000;

/// How far the top and bottom lines of a paragraph's border reach past its indents, before
/// rounding down to whole device dots: 1.5 pt.
///
/// - unit: half-points
/// - status: measured
pub const BORDER_REACH: Length = point_parts(3, HALF_POINTS_PER_POINT);

/// How far past the side lines of its last paragraph's box Word for Windows shows the text of a
/// text box whose body turns its text, along the lines: 7 pt past the line of a side with a
/// border, and 5.5 pt past the ends of a fill without side lines, where nothing is drawn.
///
/// - unit: points
/// - status: measured
pub const TURNED_BOX_CLIP_PAST: Length = point_parts(7, 1);

/// The steps of a point in which a character grid's `w:charSpace` gives the pitch that it adds
/// to each character (ECMA-376 Part 1, 17.6.5).
///
/// - unit: steps of a point
/// - status: specified
pub const CHAR_SPACE_STEPS: i64 = 4_096;

/// The fewest lines of a paragraph that widow control leaves at the bottom of a page or at the
/// top of the next one (ECMA-376 Part 1, 17.3.1.44).
///
/// - unit: lines
/// - status: specified
pub const WIDOW_LINES: usize = 2;

/// The weights of red, green and blue in the luma of a color, in thousandths: those of ITU-R
/// BT.601.
///
/// - unit: thousandths
/// - status: specified
pub const LUMA_WEIGHTS: [i64; 3] = [299, 587, 114];

/// The luma below which a shading is dark, so that text of the automatic color on it is
/// white: 59.75 of 255, in thousandths of a step, so that the text is white where
/// 299 R + 587 G + 114 B is below 59,750.
///
/// - unit: thousandths of a luma step
/// - status: measured
pub const AUTO_TEXT_DARK_LUMA: i64 = 59_750;

/// The compatibility mode of Word 2013, from which a drawing in the body that text wraps
/// around and that is placed from its paragraph does not go above the top margin.
///
/// - unit: compatibility mode
/// - status: specified
pub const MARGIN_KEEPING_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a line that holds only a column break has
/// the height of the break's own run. Before it, that line takes no room.
///
/// - unit: compatibility mode
/// - status: measured
pub const COLUMN_BREAK_LINE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which the limit of balanced columns grows by the
/// smallest height of the section. Before it, and in a document that names no mode, it grows by
/// the mean height of a line, where the target's quirk `ColumnBalanceBefore15` says so.
///
/// - unit: compatibility mode
/// - status: measured
pub const SMALLEST_BALANCE_STEP_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a target whose multiple-spaced line that holds
/// tall inline objects alone scales the spacing above single spacing by the largest line of the
/// objects' runs (`ObjectLineMultiple::ObjectRun`) does so. Before it, the paragraph mark's line
/// scales it.
///
/// - unit: compatibility mode
/// - status: measured
pub const OBJECT_LINE_RUN_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which the band of a frame at the text that keeps
/// the text below it reaches each line of the paragraph before it by the line's bottom. Before
/// it, the last line of that paragraph reaches into the band with the paragraph's space after.
///
/// - unit: compatibility mode
/// - status: measured
pub const FRAME_BAND_TOP_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a frame at the text right after a paragraph
/// whose own band moves none of that paragraph's lines counts from the lines as the bands of
/// the later frames leave them. Before it, such a frame keeps the place that the paragraph gave
/// it before the later bands.
///
/// - unit: compatibility mode
/// - status: measured
pub const FRAME_PLACE_FROM_LINES_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a table in the flow whose rows all go leaves
/// the space before of the paragraph after it, at the top of a page, as it would be without the
/// table. Before it, that paragraph has no space before there.
///
/// - unit: compatibility mode
/// - status: measured
pub const DELETED_TABLE_TOP_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which the paragraph that a run of paragraphs that
/// show nothing and whose marks are hidden joins draws the border lines of the run's first
/// paragraph, when it has a border or a fill of its own. Before it, the run's borders go.
///
/// - unit: compatibility mode
/// - status: measured
pub const HIDDEN_MARK_BORDERS_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which every line of a run-on paragraph takes the
/// indents and the alignment of its first run-on lead. Before it, only the first line does, and
/// the other lines take those of the paragraph that the leads run on into.
///
/// - unit: compatibility mode
/// - status: measured
pub const RUN_ON_LEAD_LINES_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which only the last line of a paragraph that draws
/// a bottom border needs the border's space and width below its text at the foot of a page,
/// where the target's quirk `FootBorderRoom` asks for that room. Before it, and in a document
/// that names no mode, each line of such a paragraph needs it.
///
/// - unit: compatibility mode
/// - status: measured
pub const FOOT_BORDER_LAST_LINE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a line above the footnotes of its page
/// needs its whole height, and the last line of a paragraph the space after too. Below it,
/// and without a mode, a line above the footnotes of earlier lines needs only the room of its
/// text, as on a page without footnotes, and a line that brings footnotes needs its whole
/// height above them, without the space after.
///
/// - unit: compatibility mode
/// - status: measured
pub const NOTE_WHOLE_ROOM_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which the rule above the rest of a footnote that
/// started on the page before (`w:continuationSeparator`) is as long as the separator's rule.
/// Below it, and without a mode, the rule is as wide as the column.
///
/// - unit: compatibility mode
/// - status: measured
pub const NOTE_NARROW_CONTINUATION_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which every footnote of a line starts on the
/// line's page: the line stays only when all its new footnotes but the last have room whole,
/// and the last has room whole or up to an allowed break. Below it, and without a mode, the
/// line stays when its first new footnote has room whole or up to an allowed break. The
/// footnotes take the room in the order of their references: the first one without room whole
/// keeps its lines up to its last allowed break with room, or none of them, and goes on to the
/// next page with every footnote of the line after it, below the continuation separator.
///
/// - unit: compatibility mode
/// - status: measured
pub const NOTES_OF_LINE_TOGETHER_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which `w:cantSplit` does not keep a row whole in
/// a table with `w:tblpPr`. In mode 14 the row moves whole, as in a table without `w:tblpPr`.
///
/// - unit: compatibility mode
/// - status: measured
pub const PLACED_ROW_SPLITS_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a row of a floating table that breaks across
/// pages, where the target's quirk `FloatingTableBreaks` says so, fits on its page when its
/// bottom lies above the body's end, as a row in the flow does. Before it, and in a document
/// that names no mode, the row fits when its top lies above the body's end.
///
/// - unit: compatibility mode
/// - status: measured
pub const FLOATING_ROW_BOTTOM_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a header row (`w:tblHeader`) is kept with
/// the next row of its table: it moves to the next page with the row below it, and a chain of
/// kept paragraphs before the table goes on through it. In modes 14 and 12 the header rows stay
/// at the page's foot and repeat above that row on the next page.
///
/// - unit: compatibility mode
/// - status: measured
pub const HEADER_ROWS_KEPT_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which the row below the header rows that repeat
/// at the top of a page keeps the room of the line between it and the row before it in the
/// table, where the line drawn above it is the last header row's bottom line or its own top
/// line (`RowBelowHeaders::LastHeader`). In the modes below, its content starts below the drawn
/// line, as below the row before it on one page.
///
/// - unit: compatibility mode
/// - status: measured
pub const HEADER_LINE_ROOM_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a right-to-left table in a right-to-left
/// section does not start left of the column: a table wider than the text starts at the
/// column's left edge and goes over its right edge.
///
/// - unit: compatibility mode
/// - status: measured
pub const WIDE_RIGHT_TO_LEFT_TABLE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which `w:keepNext` binds only a paragraph's last
/// line to the next paragraph, so that a kept paragraph that widow control lets split splits at
/// the page's foot also when all its lines fit. Before it, such a paragraph splits only when its
/// lines run past the foot, and otherwise the chain moves whole.
///
/// - unit: compatibility mode
/// - status: measured
pub const KEPT_SPLIT_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a paragraph that starts a page after a page
/// break before it has no space above it.
///
/// - unit: compatibility mode
/// - status: specified
pub const PAGE_BREAK_SPACE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which Word ignores `w:splitPgBreakAndParaMark`.
/// Before this mode (and when no compatibility mode is set), `w:splitPgBreakAndParaMark` keeps
/// the trailing empty paragraph-mark line after a page break at the end of a paragraph, placing
/// that line at the top of the next page.
///
/// - unit: compatibility mode
/// - status: measured
pub const SPLIT_MARK_IGNORED_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a drop cap is no link of a chain of
/// paragraphs that are kept with the next one, and goes to the next page with the paragraph
/// after it.
///
/// - unit: compatibility mode
/// - status: measured
pub const DROP_CAP_WITH_TEXT_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which Word sets the footnotes of a page in a
/// section of more than one text column in the columns of the footnote area, from the first
/// column on, each column filled before the next. Before it, each footnote stands at the foot of the text column that holds its
/// reference, as wide as that column, below a separator of its own.
///
/// - unit: compatibility mode
/// - status: measured
pub const NOTE_FLOW_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which the empty paragraph that ends a section of
/// one column before a continuous section keeps its line and its spaces when a table stands
/// right before it, on a target whose continuous section ends keep their spaces. Before it,
/// and in a document that names no mode, the paragraph shows nothing and the next paragraph
/// has only the part of its space before beyond the paragraph's space after.
///
/// - unit: compatibility mode
/// - status: measured
pub const SECTION_END_AFTER_TABLE_LINE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a target whose kerned runs step at the
/// nearest dot (`KernedDeviceWidths::Nearest` and `KernedDeviceWidths::NearestOrOwn`) steps a
/// glyph of a kerned run in a GPOS-kerned face (or any face with an active OpenType run feature
/// under `LigatureSteps::AsKernedRun`) by its exact distance to the next glyph at the nearest dot,
/// without the bias. With `Nearest`, a glyph of a legacy-kern face without active OpenType run
/// features, and every glyph before that mode without `enableOpenTypeFeatures`, steps by its own
/// device width and the bias plus the pair's kerning in whole dots on its own
/// (`KernedDeviceWidths::OwnWithKerningOnItsOwn`). With `NearestOrOwn`, the glyph steps before
/// it, and in a legacy-kern face in every mode, by its own device width and the bias
/// (`KernedDeviceWidths::Own`).
///
/// - unit: compatibility mode
/// - status: measured
pub const KERNED_STEP_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a target that reads the `kern` table before
/// a mode (`KerningTableRead::KernTableBeforeMode`) gives a kerned pair the value of the face's
/// kerning source, the `kern` feature of `GPOS` where the face has one. Before it, the pair
/// takes the value of the face's `kern` table alone. It is the mode of [`KERNED_STEP_MODE`].
///
/// - unit: compatibility mode
/// - status: measured
pub const KERNED_KERN_FEATURE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a target that steps right-to-left glyphs at
/// the nearest dot (`RightToLeftSteps::Nearest`) draws breaking dashes (`-`, `–`, `—`) in
/// right-to-left text mirrored by their own device width as other glyphs are. Before it, Word
/// draws each such dash per glyph at the left edge of its stepped slot minus one device dot.
///
/// - unit: compatibility mode
/// - status: measured
pub const LEGACY_RTL_DASH_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which a target that takes a later column's edge by
/// its parts (`ColumnEdgeHalves::ColumnParts`) takes it as one length, as `WholeEdge`. Before
/// it, the left margin and each earlier column's width with its space go to the dot one by one.
///
/// - unit: compatibility mode
/// - status: measured
pub const COLUMN_EDGE_WHOLE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The narrowest piece of a line beside a drawing that still takes text: a quarter inch.
///
/// - unit: pt
/// - status: measured
pub const NARROWEST_WRAP: Length = points(18);

/// The compatibility mode of Word 2013, from which the narrowest piece of a line beside a frame
/// that the text flows around is [`NARROWEST_WRAP`], as beside a drawing. Before it, the piece
/// must be [`FRAME_NARROWEST_PIECE`] wide.
///
/// - unit: compatibility mode
/// - status: measured
pub const FRAME_PIECE_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which the box of the last paragraph of a text box
/// that fits its text (`a:spAutoFit`) covers the space after the paragraph. Before it, the box
/// ends below the paragraph's last line.
///
/// - unit: compatibility mode
/// - status: measured
pub const FITTED_LAST_BOX_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which `w:adjustRightInd` stops adding the column's
/// character-grid remainder to a body paragraph's right indent under
/// `w:docGrid w:type="linesAndChars"`. Before it, `w:adjustRightInd` snaps the column width down
/// to a whole multiple of the character-grid step (`Normal` font size plus `w:charSpace`).
///
/// - unit: compatibility mode
/// - status: measured
pub const GRID_RIGHT_INDENT_STOP_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which the vertical alignment that a table style gives
/// the whole table wins over that of its regions. Before it, a region's alignment wins.
///
/// - unit: compatibility mode
/// - status: measured
pub const WHOLE_TABLE_ALIGN_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The compatibility mode of Word 2013, from which the default paragraph style keeps its font
/// size and alignment over a table style's when `overrideTableStyleFontSizeAndJustification` is
/// unset. Before it, [`YIELDING_FONT_SIZE`] and a left alignment yield.
///
/// - unit: compatibility mode
/// - status: measured
pub const DEFAULT_STYLE_YIELD_STOP_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The font size of the default paragraph style that yields to a table style's own before
/// [`DEFAULT_STYLE_YIELD_STOP_MODE`]: 12 pt. Sizes of 8, 10, 10.5, 11 and 14 pt did not yield,
/// whatever the document defaults.
///
/// - unit: half-points
/// - status: measured
pub const YIELDING_FONT_SIZE: i64 = 24;

/// The compatibility mode from which a direct `w:pPr/w:rPr/w:sz` matching `w:docDefaults` inside
/// a table cell keeps its font size even when `overrideTableStyleFontSizeAndJustification` is
/// unset. Before it, without that compatibility setting, the paragraph mark yields to `Normal`'s
/// font size when neither the table style nor a derived paragraph style sets its own `w:sz`.
///
/// - unit: compatibility mode
/// - status: measured
pub const TABLE_MARK_DEFAULT_SIZE_STOP_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The narrowest piece of a line beside a frame, between a margin and the frame's distance as
/// the frame lies on the page, that takes text before [`FRAME_PIECE_MODE`]: an inch, on either
/// side of the frame.
///
/// - unit: twip
/// - status: measured
pub const FRAME_NARROWEST_PIECE: Length = twips(1_440);

/// How far outside the text the bar that marks a tracked change sits: left of the left margin,
/// or right of the right margin on an odd page with odd and even headers.
///
/// - unit: pt
/// - status: fitted
pub const CHANGE_BAR_INSET: Length = points(36);

/// The width of the strokes of the square of a check box form field, before it is rounded to
/// whole device dots: 3 dots at 300 and at 288 dots per inch, 6 at 600.
///
/// - unit: pt
/// - status: fitted
pub const CHECK_BOX_STROKE: Length = point_parts(72, PERCENT);

/// The width of the bar that marks a tracked change.
///
/// - unit: device dots
/// - status: fitted
pub const CHANGE_BAR_WIDTH: i64 = 3;

/// The parts of the largest length of which a header or footer story takes one as its height,
/// so that it never ends and lengths can still be added to it.
///
/// - unit: parts
/// - status: limit
pub const STORY_HEIGHT_PARTS: i64 = 4;

/// The most layout passes after the second one. The passes end sooner when every drawing lies
/// on the page that its wrap started and no bookmark changes its page. A bound of the work,
/// not a measure of Word.
///
/// - unit: passes
/// - status: limit
pub const FURTHER_PASSES: usize = 3;

// The look of runs.

/// The font size when no style sets one: 10 pt (ECMA-376 Part 1, 17.3.2.38).
///
/// - unit: half-points
/// - status: specified
pub const DEFAULT_FONT_SIZE: i64 = 20;

/// The smallest font size of a run, at which a target lays out and draws a size of 0 where its
/// quirk `ZeroFontSize` says so: half a point.
///
/// - unit: half-points
/// - status: measured
pub const SMALLEST_FONT_SIZE: i64 = 1;

/// The font size of the run defaults of Word's own template, which a document without
/// `w:rPrDefault` takes: 12 pt.
///
/// - unit: half-points
/// - status: measured
pub const TEMPLATE_FONT_SIZE: i64 = 24;

/// The color scheme of the Office theme of Word's default template since 2023, the theme of the
/// fonts Aptos and Aptos Display, from `a:dk1` to `a:folHlink`, which a document without a theme
/// part takes for its theme colors on a target with that template: the colors of that theme's
/// own theme part.
///
/// - unit: red, green and blue
/// - status: derived
pub const OFFICE_2023_THEME_COLORS: [[u8; 3]; 12] = [
    [0x00, 0x00, 0x00],
    [0xFF, 0xFF, 0xFF],
    [0x0E, 0x28, 0x41],
    [0xE8, 0xE8, 0xE8],
    [0x15, 0x60, 0x82],
    [0xE9, 0x71, 0x32],
    [0x19, 0x6B, 0x24],
    [0x0F, 0x9E, 0xD5],
    [0xA0, 0x2B, 0x93],
    [0x4E, 0xA7, 0x2E],
    [0x46, 0x78, 0x86],
    [0x96, 0x60, 0x7D],
];

/// The color scheme of the Office theme of Word's default template from 2013 to 2022, the theme
/// of the fonts Calibri and Calibri Light, from `a:dk1` to `a:folHlink`, which a document without
/// a theme part takes for its theme colors on a target with that template: the colors of that
/// theme's own theme part.
///
/// - unit: red, green and blue
/// - status: derived
pub const OFFICE_2013_THEME_COLORS: [[u8; 3]; 12] = [
    [0x00, 0x00, 0x00],
    [0xFF, 0xFF, 0xFF],
    [0x44, 0x54, 0x6A],
    [0xE7, 0xE6, 0xE6],
    [0x44, 0x72, 0xC4],
    [0xED, 0x7D, 0x31],
    [0xA5, 0xA5, 0xA5],
    [0xFF, 0xC0, 0x00],
    [0x5B, 0x9B, 0xD5],
    [0x70, 0xAD, 0x47],
    [0x05, 0x63, 0xC1],
    [0x95, 0x4F, 0x72],
];

/// The largest font size that a run's `w:sz` or `w:szCs` gives: 2^28 half-points. A larger size
/// reads as the limit, with the warning `limit-reached` (`Limit::FontSize`), so that a size is
/// always a length and its products with a font's units and a glyph's advance fit in an `i64`.
/// A bound of the work, not a measure of Word: Word's own largest size, and what it does above
/// it, are not known.
///
/// - unit: half-points
/// - status: limit
pub const MAX_FONT_SIZE: i64 = 268_435_456;

/// The size of superscript and subscript text: two thirds of the run's size, rounded down to
/// whole half-points.
///
/// - unit: share of the font size
/// - status: fitted
pub const SCRIPT_SIZE: (i64, i64) = (2, 3);

/// The largest share of the run's size at which a script in a font's own size
/// (`quirks::ScriptSize::FaceValues`), to the nearest half-point, falls back to
/// [`SCRIPT_FALLBACK_SIZE`]: a script of at most a third of its line falls back, one of more
/// keeps its size, line by line.
///
/// - unit: share of the font size
/// - status: measured
pub const SCRIPT_FALLBACK_LINE_SHARE: (i64, i64) = (1, 3);

/// The smallest share of the run's size, cut toward zero to whole half-points, at which a font's
/// `ySuperscriptYOffset` (`quirks::ScriptSize::FaceValues`), to the nearest half-point, keeps the
/// font's own script values on that line: an offset below a quarter of the line falls back to
/// [`SCRIPT_FALLBACK_SIZE`] for both superscripts and subscripts, line by line.
///
/// - unit: share of the font size
/// - status: measured
pub const SCRIPT_FALLBACK_OFFSET_MIN: (i64, i64) = (1, 4);

/// The largest superscript y size of a font, as a share of its em, at which scripts take the
/// font's own sizes (`quirks::ScriptSize::FaceValues`): the largest size seen to keep them,
/// the whole em. No larger size has been seen.
///
/// - unit: share of the em
/// - status: measured
pub const SCRIPT_KEPT_SIZE_MAX: (i64, i64) = (1, 1);

/// The largest superscript y offset of a font, as a share of its em, at which scripts take the
/// font's own sizes (`quirks::ScriptSize::FaceValues`): offsets up to three quarters of the em keep
/// them and larger offsets fall back.
///
/// - unit: share of the em
/// - status: measured
pub const SCRIPT_KEPT_OFFSET_MAX: (i64, i64) = (3, 4);

/// The size of superscript and subscript text in a font whose own script values Word does not
/// take (`quirks::ScriptSize::FaceValues`): three fifths of the run's size, to the nearest
/// half-point.
///
/// - unit: share of the font size
/// - status: measured
pub const SCRIPT_FALLBACK_SIZE: (i64, i64) = (3, 5);

/// The farthest that a subscript in a font whose own script values Word does not take
/// (`quirks::ScriptSize::FaceValues`) drops to meet the bottom of its line: a fifth of the run's
/// size, to the nearest half-point.
///
/// - unit: share of the font size
/// - status: measured
pub const SCRIPT_FALLBACK_DROP_MAX: (i64, i64) = (1, 5);

/// The size of a script of an equation: the `ScriptPercentScaleDown` of Cambria Math's `MATH`
/// table, as a share of the size of the equation, rounded down to whole half-points.
///
/// - unit: percent of the font size
/// - status: derived
pub const MATH_SCRIPT_PERCENT: i64 = 73;

/// The distance between the baselines of two rows of an equation array (`m:eqArr`) at the
/// script size of its equation, in a script or a part of a fraction inside a line, as a share
/// of that size, where the rows' ink needs no more. A matrix there keeps the line of its rows'
/// size, and the value is not one of the font's.
///
/// - unit: share of the font size
/// - status: fitted
pub const MATH_ARRAY_SCRIPT_PITCH: (i64, i64) = (1695, 2048);

/// The distance between the baselines of two rows of an equation array at the scriptscript size
/// of its equation, as a share of that size, where the rows' ink needs no more. The value is not
/// one of the font's.
///
/// - unit: share of the font size
/// - status: fitted
pub const MATH_ARRAY_SCRIPT_SCRIPT_PITCH: (i64, i64) = (1726, 2048);

/// The size of a script inside a script of an equation: the `ScriptScriptPercentScaleDown` of
/// Cambria Math's `MATH` table, as a share of the size of the equation, rounded down to whole
/// half-points.
///
/// - unit: percent of the font size
/// - status: derived
pub const MATH_SCRIPT_SCRIPT_PERCENT: i64 = 60;

/// The width of the space on each side of a binary operator of an equation outside script
/// style, as a share of the em of the operator's face: Word draws it at exactly 4/18 em, wider
/// than the no-break space of Cambria Math that stands for it (451 of 2048 units).
///
/// - unit: share of the em
/// - status: specified
pub const MATH_OPERATOR_SPACE: (i64, i64) = (4, 18);

/// What the space on each side of a relation of an equation outside script style adds to the
/// space of a binary operator, as a share of the em: Word draws the relation's space at exactly
/// 5/18 em, and a hair space of this width follows the operator's space.
///
/// - unit: share of the em
/// - status: specified
pub const MATH_RELATION_SPACE_EXTRA: (i64, i64) = (1, 18);

/// How far a superscript of an equation rises above its base's baseline: the
/// `SuperscriptShiftUp` of Cambria Math's `MATH` table, in font units of its em of 2048, at the
/// size of the base.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_SUPERSCRIPT_SHIFT_UP: (i64, i64) = (750, 2048);

/// How far a superscript in a cramped part of an equation, a fraction's denominator at any
/// depth, rises above its base's baseline: the `SuperscriptShiftUpCramped` of Cambria Math's
/// `MATH` table, in font units of its em of 2048, at the size of the base.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_SUPERSCRIPT_SHIFT_UP_CRAMPED: (i64, i64) = (615, 2048);

/// How far a subscript of an equation drops below its base's baseline: the
/// `SubscriptShiftDown` of Cambria Math's `MATH` table, in font units of its em of 2048, at the
/// size of the base.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_SUBSCRIPT_SHIFT_DOWN: (i64, i64) = (418, 2048);

/// How high the top of a subscript's ink lies at most above its base's baseline: the
/// `SubscriptTopMax` of Cambria Math's `MATH` table, in font units of its em of 2048, at the
/// size of the base.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_SUBSCRIPT_TOP_MAX: (i64, i64) = (760, 2048);

/// The smallest gap between the ink of the superscript and of the subscript of one base: the
/// `SubSuperscriptGapMin` of Cambria Math's `MATH` table, in font units of its em of 2048, at
/// the size of the base.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_SUB_SUPERSCRIPT_GAP_MIN: (i64, i64) = (300, 2048);

/// How high the bottom of a superscript's ink rises at least when the superscript moves away
/// from a subscript of the same base: the `SuperscriptBottomMaxWithSubscript` of Cambria Math's
/// `MATH` table, in font units of its em of 2048, at the size of the base.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_SUPERSCRIPT_BOTTOM_MAX_WITH_SUBSCRIPT: (i64, i64) = (765, 2048);

/// How high the bottom of the ink of a superscript without a subscript lies at least above its
/// base's baseline: the `SuperscriptBottomMin` of Cambria Math's `MATH` table, in font units of
/// its em of 2048, at the size of the base.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_SUPERSCRIPT_BOTTOM_MIN: (i64, i64) = (239, 2048);

/// The deepest script or fraction part of an equation that F-Office tells apart; a part
/// further in sits as one at this depth.
///
/// - unit: scripts
/// - status: limit
pub const MATH_SCRIPT_DEPTH: usize = 8;

/// The most times that an extender of a glyph assembly repeats when an accent of an equation
/// draws the assembly over its base, so that a malformed font cannot make it draw without end.
///
/// - unit: repeats
/// - status: limit
pub const MATH_ASSEMBLY_REPEATS: usize = 64;

/// How far above the baseline the middle of a fraction's bar lies: the `AxisHeight` of Cambria
/// Math's `MATH` table, in font units of its em of 2048, at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_AXIS_HEIGHT: (i64, i64) = (585, 2048);

/// How far short of its content's need a growing delimiter may fall: a delimiter of `m:d` that
/// grows around content that is not line high draws the first vertical variant of its glyph
/// whose height reaches twice the larger of the content's ink above and below the math axis,
/// less this much, in font units of the math face's em of 2048 at the delimiter's size, and the
/// glyph's assembly for that height when no variant reaches it. The same value holds at every
/// size. The `MATH` table and ECMA-376 give no such value.
///
/// - unit: font units per em
/// - status: fitted
pub const MATH_DELIMITER_SHORTFALL: (i64, i64) = (854, 2048);

/// How far short of the ink of a linear or skewed fraction its slash may fall: the slash (`U+2044`)
/// draws the first vertical variant of its glyph whose height reaches the fraction's ink above
/// and below the math axis together, less this much, in font units of the math face's em of 2048
/// at the slash's size. The `MATH` table and ECMA-376 give no such value.
///
/// - unit: font units per em
/// - status: fitted
pub const MATH_FRACTION_SLASH_SHORTFALL: (i64, i64) = (900, 2048);

/// The share of its content's need that a variant of a growing delimiter must reach: the
/// variant reaches the larger of the need less `MATH_DELIMITER_SHORTFALL` and this share of the
/// need, so that this share decides around content of small need and the shortfall around tall
/// content. The `MATH` table and ECMA-376 give no such value.
///
/// - unit: ratio
/// - status: fitted
pub const MATH_DELIMITER_SHARE: (i64, i64) = (8308, 10000);

/// How much taller than its own least height a delimiter nested in another makes the other: a
/// delimiter that is the first element of a growing delimiter's content and opens with its
/// opening character, or the last one and closes with its closing character, makes the other
/// draw a variant that reaches this many times the least height that the nested one's need
/// alone asks (`MATH_DELIMITER_SHARE`, `MATH_DELIMITER_SHORTFALL`), the need being twice the
/// larger of its box above and below the math axis, where a radical's bar keeps the clear
/// space above it when it stands on the outer delimiter's side of a fraction's part. The
/// `MATH` table and ECMA-376 give no such value.
///
/// - unit: ratio
/// - status: fitted
pub const MATH_NESTED_DELIMITER_GROWTH: (i64, i64) = (4, 3);

/// The share of its element's need that the variant of a growing n-ary operator must reach
/// under `NaryGrowth::AxisShare`, the need being twice the larger of the element's ink above
/// and below the math axis at the operator's size. The `MATH` table and ECMA-376 give no such
/// value.
///
/// - unit: ratio
/// - status: fitted
pub const MATH_NARY_GROWTH_SHARE: (i64, i64) = (9, 10);

/// The thickness of a fraction's bar: the `FractionRuleThickness` of Cambria Math's `MATH`
/// table, in font units of its em of 2048, at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_FRACTION_RULE_THICKNESS: (i64, i64) = (133, 2048);

/// How far the baseline of a fraction's numerator lies above the fraction's baseline: the
/// `FractionNumeratorShiftUp` of Cambria Math's `MATH` table, in font units of its em of 2048,
/// at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_NUMERATOR_SHIFT_UP: (i64, i64) = (1200, 2048);

/// How far the baseline of a fraction's numerator lies above the fraction's baseline in a
/// display: the `FractionNumeratorDisplayStyleShiftUp` of Cambria Math's `MATH` table, in font
/// units of its em of 2048, at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_NUMERATOR_DISPLAY_SHIFT_UP: (i64, i64) = (1550, 2048);

/// How far the baseline of a fraction's denominator lies below the fraction's baseline: the
/// `FractionDenominatorShiftDown` of Cambria Math's `MATH` table, in font units of its em of
/// 2048, at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_DENOMINATOR_SHIFT_DOWN: (i64, i64) = (1030, 2048);

/// How far the baseline of a fraction's denominator lies below the fraction's baseline in a
/// display: the `FractionDenominatorDisplayStyleShiftDown` of Cambria Math's `MATH` table, in
/// font units of its em of 2048, at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_DENOMINATOR_DISPLAY_SHIFT_DOWN: (i64, i64) = (1370, 2048);

/// How far the baseline of a barless fraction's (`m:type="noBar"`) numerator lies above the
/// fraction's baseline outside display style: the `StackTopShiftUp` of Cambria Math's `MATH`
/// table, in font units of its em of 2048, at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_STACK_TOP_SHIFT_UP: (i64, i64) = (940, 2048);

/// How far the baseline of a barless fraction's (`m:type="noBar"`) denominator lies below the
/// fraction's baseline outside display style: the `StackBottomShiftDown` of Cambria Math's
/// `MATH` table, in font units of its em of 2048, at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_STACK_BOTTOM_SHIFT_DOWN: (i64, i64) = (770, 2048);

/// The smallest gap between the ink of a part of a fraction and the edge of its bar, for a
/// fraction in any style but display style: the `FractionNumeratorGapMin` and the
/// `FractionDenominatorGapMin` of Cambria Math's `MATH` table, which are equal, in font units
/// of its em of 2048, at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_FRACTION_GAP_MIN: (i64, i64) = (133, 2048);

/// The smallest gap between the ink of a part of a fraction and the edge of its bar, for a
/// fraction in display style: the `FractionNumDisplayStyleGapMin` and the
/// `FractionDenomDisplayStyleGapMin` of Cambria Math's `MATH` table, which are equal, in font
/// units of its em of 2048, at the size of the fraction.
///
/// - unit: font units per em
/// - status: derived
pub const MATH_FRACTION_DISPLAY_GAP_MIN: (i64, i64) = (260, 2048);

/// The most columns that one column setting of a matrix of an equation (`m:count` of `m:mcPr`)
/// covers: the largest value of its type.
///
/// - unit: columns
/// - status: specified
pub const MATH_MATRIX_COLUMNS: i64 = 255;

/// The distance between the baselines of two rows of a matrix of an equation with one and a
/// half lines' spacing (`m:rSpRule` 1), in lines of the matrix's font.
///
/// - unit: lines
/// - status: specified
pub const MATH_MATRIX_ONE_AND_A_HALF_LINES: (i64, i64) = (3, 2);

/// How far a subscript drops: a quarter of the size that it loses.
///
/// - unit: parts of the lost size
/// - status: fitted
pub const SUBSCRIPT_DROP_PARTS: i64 = 4;

/// The color in which a target that does not draw a text outline in its theme color draws it,
/// whatever the theme color is.
///
/// - unit: red, green and blue
/// - status: unknown
pub const OUTLINE_THEME_COLOR: [u8; 3] = [255, 255, 0];

// Tables.

/// The bits of `w:tblLook w:val` for the first row, the last row, the first column, the last
/// column, no row bands and no column bands (ECMA-376 Part 1, 17.4.56).
///
/// - unit: bits
/// - status: specified
pub const TABLE_LOOK_BITS: [u32; 6] = [0x0020, 0x0040, 0x0080, 0x0100, 0x0200, 0x0400];

/// The most grid columns that a `w:gridSpan` or a `w:gridBefore` counts, that a `w:tblGrid`
/// gives, and that a row adds to the grid of its table. A larger value reads as the limit, a
/// `w:tblGrid` gives its first columns up to it, and the grid stops at it, each with the warning
/// `limit-reached` (`Limit::GridColumns`), so that one value of the file cannot ask for a grid
/// of any size. A bound of the work, not a measure of Word.
///
/// - unit: grid columns
/// - status: limit
pub const MAX_GRID_COLUMNS: usize = 1_000;

/// The most fields that the reader keeps open at one place of a story: fields nested in the
/// code or the result of other fields, and fields that begin and do not end. A field that
/// begins while this many are open is read as content of the field around it: its marks and
/// the text of its code are left out, and its other content, such as its stored result, stays.
/// Each such field gives the warning `limit-reached` (`Limit::FieldDepth`). Without the limit,
/// the nesting of the file could ask for a recursion of any depth, which `IF` fields need to
/// give their text, and each content item would search a list of open fields of any length. A
/// bound of the work, not a measure of Word.
///
/// - unit: fields
/// - status: limit
pub const MAX_FIELD_DEPTH: usize = 64;

/// The most nested tables (`w:tbl`) that the reader descends into from one root story: a nested
/// table that starts while this many enclosing tables are open is skipped. Without the limit, a
/// small DOCX file can nest dozens of tables inside XML's depth limit and overflow the call stack
/// during reading or layout. A bound of the work, not a measure of Word.
///
/// - unit: tables
/// - status: limit
pub const MAX_TABLE_DEPTH: usize = 16;

// The edits of a document's source and their history.

/// The most entries that the history of a document's source keeps by default: beyond them, the
/// oldest entry goes. A bound of the work, not a measure of Word: how many steps Word undoes is
/// not measured.
///
/// - unit: entries
/// - status: limit
pub const HISTORY_ENTRIES: usize = 256;

/// The most bytes that the entries of the history of a document's source may cost by default, by
/// the estimate of what each transaction changed: 64 MiB. Beyond them, the oldest entry goes. A
/// bound of the work, not a measure of Word.
///
/// - unit: bytes
/// - status: limit
pub const HISTORY_BYTES: usize = 64 << 20;

/// The estimated cost in the history of each element that a transaction changed, added or
/// removed: the nodes on the path to it that the new version copies. Part of the bound
/// `HISTORY_BYTES`, not a measure of Word.
///
/// - unit: bytes
/// - status: limit
pub const HISTORY_ELEMENT_COST: usize = 512;

/// The estimated cost in the history of an entry itself. Part of the bound `HISTORY_BYTES`, not a
/// measure of Word.
///
/// - unit: bytes
/// - status: limit
pub const HISTORY_ENTRY_COST: usize = 256;

/// The farthest place of a tab stop that an edit sets, on either side of the start indent: 22
/// inches. An edit that asks for a stop farther away is refused. A bound of the work, not a
/// measure of Word: the farthest stop that Word's own edits set is not measured.
///
/// - unit: twips
/// - status: limit
pub const MAX_TAB_STOP_POSITION: i32 = 31_680;

/// The most columns of a table that an edit makes, in a new table or by inserting columns. An
/// edit that would make more is refused. A bound of the work, not a measure of Word: Word's own
/// most columns of a table is not measured.
///
/// - unit: columns
/// - status: limit
pub const MAX_EDIT_TABLE_COLUMNS: usize = 63;

/// The most rows that one edit makes, in a new table or by inserting rows. An edit that would
/// make more is refused. A bound of the work, not a measure of Word.
///
/// - unit: rows
/// - status: limit
pub const MAX_EDIT_TABLE_ROWS: usize = 32_767;

/// The least width of a column of a table's grid that a move of a line of the grid leaves: a
/// tenth of an inch. An edit that would make a column narrower is refused. A bound of the edit,
/// not a measure of Word: the least width that Word's own resize of a column leaves is not
/// measured.
///
/// - unit: twips
/// - status: limit
pub const MIN_EDIT_TABLE_COLUMN_WIDTH: i64 = 144;

/// The most width of a column of a table's grid and the most height of a table's row that an
/// edit sets: 22 inches. An edit that would set more is refused. A bound of the edit, not a
/// measure of Word.
///
/// - unit: twips
/// - status: limit
pub const MAX_EDIT_TABLE_LENGTH: i64 = 31_680;

// The indexes of an editing session.

/// The distance between the numbers of two element children of a body next to each other after
/// the body index of the change projection numbers them all: 2^24. The children that an edit
/// puts between two children take numbers between theirs, and the index numbers all the
/// children again when no number lies between. A bound of the work, not a measure of Word.
///
/// - unit: index numbers
/// - status: limit
pub const BODY_INDEX_GAP: u64 = 1 << 24;

/// The most moves that a shift list of the editable layout keeps owed: one more makes it pay the
/// owed move whose items lie nearest to those of the next one, so that a move costs at most the
/// list's length over this number of steps. A bound of the work, not a measure of Word.
///
/// - unit: moves
/// - status: limit
pub const SHIFT_LIST_OWED_MOVES: usize = 64;

// Rules whose reason is not known.
//
// Each of these is a condition or a choice of F-Office in a place where Word's rule is not
// known: Word sometimes does something else there, for a reason that is not known. The values
// keep the layout as it is. A model of Word that explains a case replaces its
// entry.

/// The style that a style ID without a definition in the styles part stands for: none, so that
/// it adds nothing. Whether Word takes its built-in style of that ID is not known.
///
/// - unit: style ID
/// - status: unknown
pub const MISSING_STYLE_FALLBACK: Option<&str> = None;

/// The compatibility mode of Word 2013, from which widow control applies in a cell of a row
/// that splits. Why Word splits some rows that it then moves whole is not known.
///
/// - unit: compatibility mode
/// - status: unknown
pub const CELL_WIDOW_MODE: CompatibilityMode = CompatibilityMode::Mode15;

/// The left or right margin of a table cell that no cell, row, table or table style sets, on a
/// target that gives such a side a margin (`UnsetCellMargins::DefaultSides`): 10 twips, 0.5 pt.
///
/// - unit: half-EMU
/// - status: measured
pub const UNSET_SIDE_MARGIN: Length = twips(10);

/// The built-in left and right cell margin of Word's immutable `Normal Table` style (`sti = 11`,
/// non-custom table style named `"Normal Table"` or `"Table Normal"`): 108 twips, 5.4 pt.
///
/// - unit: half-EMU
/// - status: measured
pub const NORMAL_TABLE_SIDE_MARGIN: Length = twips(108);

/// Half the right-edge room that an aligned left-to-right floating table takes from mode 15 (and
/// in nested tables in all modes) when the first row's last cell has no drawn right border and
/// the table's right border is not `nil`: 15 twips, 0.75 pt.
///
/// - unit: half-EMU
/// - status: measured
/// - targets: all
pub const FLOATING_UNBORDERED_RIGHT_HALF: Length = twips(15);

/// Minimum content width of any table cell in Word for Windows during autofit column sizing:
/// 6 twips, independent of font size, margins, borders, or compatibility mode.
///
/// - unit: half-EMU
/// - status: measured
/// - targets: all
pub const MIN_TABLE_CELL_CONTENT: Length = twips(6);

/// Word's 16-bit signed twip cap (`i16::MAX` = 32,767 twips) on unbroken paragraph width during
/// autofit column sizing.
///
/// - unit: half-EMU
/// - status: measured
/// - targets: all
pub const MAX_TABLE_UNBROKEN_CONTENT: Length = twips(32_767);

/// Scale factor (`41 / 40`) applied to the single-line height of a paragraph inside a turned
/// (`btLr`/`tbRl`) table cell during autofit width measurement.
///
/// - unit: ratio
/// - status: measured
/// - targets: all
pub const TURNED_CELL_LINE_HEIGHT_SCALE: (i64, i64) = (41, 40);

/// Maximum twip discrepancy between a fixed-layout table's saved `w:tblGrid` sum and its explicit
/// `w:tblW` (from outer half-border rounding) for which the saved grid is kept directly.
///
/// - unit: twips
/// - status: derived
pub const FIXED_TABLE_GRID_TOLERANCE: i64 = 16;

/// Maximum nesting depth visited when recursively measuring nested tables for autofit column
/// sizing.
///
/// - unit: nesting levels
/// - status: limit
pub const MAX_NESTED_TABLE_MEASURE_DEPTH: usize = 8;

// Notes.

/// The length of a note separator's rule: 2 inches.
///
/// - unit: pt
/// - status: fitted
pub const NOTE_SEPARATOR_WIDTH: Length = points(144);

// Pictures.

/// The weight from which a metafile font is bold: `FW_SEMIBOLD` of [MS-WMF].
///
/// - unit: font weight
/// - status: specified
pub const METAFILE_BOLD_WEIGHT: i32 = 600;

/// Leading bytes read from an image part to sniff its format before deferring full reads.
///
/// - unit: bytes
/// - status: limit
pub const IMAGE_FORMAT_PREFIX_BYTES: usize = 64;

/// Maximum leading bytes read from a lazy image part when inspecting headers before falling back
/// to a full read.
///
/// - unit: bytes
/// - status: limit
pub const IMAGE_HEADER_PREFIX_BYTES: usize = 64 * 1024;

// Embedded fonts.

/// Number of bytes in an OOXML embedded font obfuscation key (`w:fontKey` GUID, ECMA-376 Part 2,
/// 14.2.1).
///
/// - unit: bytes
/// - status: specified
pub const ODTTF_KEY_BYTES: usize = 16;

/// Number of leading bytes XOR-obfuscated in an OOXML embedded font (`.odttf`, ECMA-376 Part 2,
/// 14.2.1).
///
/// - unit: bytes
/// - status: specified
pub const ODTTF_XOR_BYTES: usize = 32;

/// Maximum number of embedded font parts loaded from one document's font table.
///
/// - unit: font parts
/// - status: limit
pub const MAX_EMBEDDED_FONT_PARTS: usize = 64;

// Edit limits and revision bounds.

/// Default maximum size of an edit list JSON payload in bytes (`16 MiB`).
///
/// - unit: bytes
/// - status: limit
pub const DEFAULT_EDIT_MAX_LIST_BYTES: usize = 16 << 20;

/// Default maximum number of operations in one edit list.
///
/// - unit: operations
/// - status: limit
pub const DEFAULT_EDIT_MAX_EDITS: usize = 10_000;

/// Default maximum size of one XML fragment or replacement value in bytes (`4 MiB`).
///
/// - unit: bytes
/// - status: limit
pub const DEFAULT_EDIT_MAX_XML_BYTES: usize = 4 << 20;

/// Default maximum size of one binary file payload in bytes (`32 MiB`).
///
/// - unit: bytes
/// - status: limit
pub const DEFAULT_EDIT_MAX_FILE_BYTES: usize = 32 << 20;

/// Maximum nesting depth walked when wrapping elements with tracked-change markup.
///
/// - unit: levels
/// - status: limit
pub const MAX_TRACK_CHANGES_DEPTH: usize = 64;

/// Maximum number of tracked revisions collected from one XML part for inspection.
///
/// - unit: revisions
/// - status: limit
pub const MAX_COLLECTED_REVISIONS: usize = 100_000;

/// Maximum number of comments collected from one document for inspection.
///
/// - unit: comments
/// - status: limit
pub const MAX_COLLECTED_COMMENTS: usize = 100_000;

/// Maximum valid `w14:paraId` value in WordprocessingML (ECMA-376 / MS-DOCX: `00000001..=7FFFFFFF`).
///
/// - unit: id
/// - status: specified
pub const MAX_PARA_ID: u32 = 0x7FFF_FFFF;

// Run fit-to-width (`w:rPr/w:fitText`).

/// Quarter-cell weight denominator for `w:fitText` inner gap expansion: one half-cell (or one
/// character without `balanceSingleByteDoubleByteWidth`) carries 4 quarter-cells, a full-width
/// cell carries 2x that (8), and an East Asian quarter-em auto-space carries 1 or 2 quarter-cells.
///
/// - unit: quarter-cells per character unit
/// - status: derived
pub const FIT_TEXT_QUARTER_CELLS: i64 = 4;

/// Minimum post-compression width shortfall (one half-point, 10 twips) above which Word
/// distributes residual character spacing across inner gaps after `w:fitText` horizontal scaling.
///
/// - unit: length
/// - status: derived
pub const FIT_TEXT_RESIDUAL_FLOOR: Length = Length::from_units(Length::UNITS_PER_HALF_POINT);

// Field formula evaluation (`fields_eval`).

/// Maximum nesting depth of expressions parsed in one Word `=` field formula.
///
/// - unit: levels
/// - status: limit
pub const MAX_FORMULA_DEPTH: usize = 32;

/// Maximum number of AST nodes allocated while parsing one Word `=` field formula.
///
/// - unit: nodes
/// - status: limit
pub const MAX_FORMULA_NODES: usize = 256;

/// Maximum magnitude of an integer exponent evaluated by `^` in a Word `=` field formula.
///
/// - unit: exponent
/// - status: limit
pub const MAX_FORMULA_EXPONENT: i32 = 1_000;

/// Maximum number of table cells collected from one explicit or directional formula range.
///
/// - unit: cells
/// - status: limit
pub const MAX_FORMULA_RANGE_CELLS: usize = 10_000;

/// Maximum 1-based column or row index parsed from an A1-style cell reference in a formula.
///
/// - unit: index
/// - status: limit
pub const MAX_FORMULA_CELL_INDEX: usize = 16_384;

/// Fractional decimal digits retained by fixed-point arithmetic in Word formula evaluation.
///
/// - unit: digits
/// - status: limit
pub const FORMULA_DECIMAL_PLACES: u32 = 9;

/// Maximum series terms evaluated for deterministic fixed-point `ln` and `exp` in fractional `^`.
///
/// - unit: iterations
/// - status: limit
pub const FORMULA_SERIES_TERMS: usize = 40;

/// Natural logarithm of 2 scaled by `10^9` (`round(ln(2) * 10^9)`), for fixed-point fractional `^`.
///
/// - unit: billionths
/// - status: derived
pub const FORMULA_LN2_SCALED: i128 = 693_147_181;
