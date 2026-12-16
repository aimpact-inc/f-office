//! Bidirectional text: the visual order of the pieces of a line, by the Unicode
//! Bidirectional Algorithm (Unicode Standard Annex #9).

use std::borrow::Cow;

use f_office_units::Length;
use unicode_bidi::{BidiClass, BidiDataSource, BidiInfo, HardcodedBidiData, Level, bidi_class};

use crate::lines::{Line, Piece, is_trailing_space, right_to_left, run_glyph, run_rtl};
use crate::params::BRACKET_PAIR_DEPTH;
use crate::props::BidiLanguageClass;

/// The character that stands for a piece in the algorithm: its own for a glyph, a tab for a
/// tab, and the object replacement character, a neutral, for anything else.
fn char_of(piece: &Piece) -> char {
    match piece {
        Piece::Glyph(glyph) => glyph.ch,
        Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..) => '\t',
        _ => '\u{FFFC}',
    }
}

/// The strong character that stands for a piece in the algorithm, in place of its own. The
/// direction of a run gives it before UAX 9 resolves weak and neutral types, and a stand-in
/// changes no drawn glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stand {
    /// The piece's own character.
    Own,
    /// A left-to-right mark: the piece takes the direction of its run without `w:rtl`.
    Left,
    /// A right-to-left mark: the piece takes the direction of its run with `w:rtl`.
    Right,
}

impl Stand {
    /// The character of `piece` for the algorithm. A right-to-left mark after an Arabic
    /// letter (`arabic`) is the Arabic letter mark, so that a number after it keeps the
    /// class that UAX 9 (W2) gives a number after an Arabic letter.
    fn char_of(self, piece: &Piece, arabic: bool) -> char {
        match self {
            Self::Own => char_of(piece),
            Self::Left => '\u{200E}',
            Self::Right => right_mark(arabic),
        }
    }
}

/// The mark that stands for a right-to-left character: the Arabic letter mark after an
/// Arabic letter, and the right-to-left mark elsewhere.
fn right_mark(arabic: bool) -> char {
    if arabic {
        ARABIC_LETTER_MARK
    } else {
        '\u{200F}'
    }
}

/// The Arabic letter mark: a character without a glyph that has the class of an Arabic
/// letter.
const ARABIC_LETTER_MARK: char = '\u{061C}';

/// Whether the last strong character is an Arabic letter after `ch`, when it was `arabic`
/// before it.
fn arabic_after(arabic: bool, ch: char) -> bool {
    match bidi_class(ch) {
        BidiClass::AL => true,
        BidiClass::L | BidiClass::R => false,
        _ => arabic,
    }
}

/// The class of the bidi language of a piece that is text of a run with `w:rtl`.
fn run_class(piece: &Piece) -> Option<BidiLanguageClass> {
    run_glyph(piece).and_then(|glyph| glyph.direction.class())
}

/// The character that stands for a piece of a sequence of runs with `w:rtl` when the
/// algorithm resolves the sequence alone. A slash of a run whose bidi language makes it a
/// neutral character is the object replacement character, a neutral: it joins no two
/// groups of digits.
fn sequence_char(piece: &Piece) -> char {
    let ch = char_of(piece);
    let neutral = run_class(piece).is_some_and(BidiLanguageClass::has_neutral_slash);
    if ch == '/' && neutral { '\u{FFFC}' } else { ch }
}

/// Whether a sequence of runs with `w:rtl` starts as after an Arabic letter: its first
/// number has no letter before it in the sequence, and the bidi language of the number's
/// run makes such a number an Arabic number. `run` starts at the first piece of the
/// sequence.
fn starts_arabic(run: &[crate::lines::Placed]) -> bool {
    run.iter()
        .take_while(|placed| run_rtl(&placed.piece) == Some(true))
        .find_map(|placed| match class_of(&placed.piece) {
            BidiClass::L | BidiClass::R | BidiClass::AL => Some(false),
            BidiClass::EN => Some(
                run_class(&placed.piece).is_some_and(BidiLanguageClass::starts_with_arabic_number),
            ),
            _ => None,
        })
        .unwrap_or(false)
}

/// The UAX 9 class of the character of a piece.
fn class_of(piece: &Piece) -> BidiClass {
    bidi_class(char_of(piece))
}

/// Whether a class is one that the weak rules of UAX 9 join to a number: a number itself or
/// a separator or terminator.
fn numeric(class: BidiClass) -> bool {
    matches!(
        class,
        BidiClass::EN | BidiClass::AN | BidiClass::ES | BidiClass::ET | BidiClass::CS
    )
}

/// The stand-in of each piece of a line: the direction that a character without one of its
/// own takes from its run. A piece of a left-to-right unit (`units`, [`left_units`]) keeps
/// its own class, but for a European number in brackets ([`bracketed_numbers`]).
fn stands(placed: &[crate::lines::Placed], units: &[bool]) -> Vec<Stand> {
    let mut stands = vec![Stand::Own; placed.len()];
    let mut start = 0;
    while start < placed.len() {
        let end = run_end(placed, start);
        let run = placed.get(start..end).unwrap_or_default();
        let marks = stands.get_mut(start..end).unwrap_or_default();
        let in_unit = units.get(start).copied().unwrap_or(false);
        match run.first().and_then(|first| run_rtl(&first.piece)) {
            Some(false) if !in_unit => left_run(run, marks),
            Some(true) => right_run(run, marks),
            _ => {}
        }
        start = end;
    }
    numeric_tokens(placed, &mut stands, units);
    bracketed_numbers(placed, &mut stands, units);
    stands
}

/// For each piece of a line, whether it lies in a left-to-right unit: a sequence of adjacent
/// pieces of runs without `w:rtl` that holds a right-to-left letter (UAX 9 class R or AL).
fn left_units(placed: &[crate::lines::Placed]) -> Vec<bool> {
    let mut units = vec![false; placed.len()];
    let mut start = 0;
    while start < placed.len() {
        let count = placed
            .iter()
            .skip(start)
            .take_while(|p| run_rtl(&p.piece) == Some(false))
            .count();
        let end = start + count;
        if placed
            .get(start..end)
            .is_some_and(holds_right_to_left_letter)
        {
            units.get_mut(start..end).unwrap_or_default().fill(true);
        }
        start = end.max(start + 1);
    }
    units
}

/// Whether pieces hold a right-to-left letter (UAX 9 class R or AL).
fn holds_right_to_left_letter(pieces: &[crate::lines::Placed]) -> bool {
    pieces
        .iter()
        .any(|p| matches!(class_of(&p.piece), BidiClass::R | BidiClass::AL))
}

/// In each left-to-right unit (`units`), a European number inside a bracket pair counts as
/// left to right, unless the nearest strong letter before it in the unit is an Arabic letter,
/// which makes it an Arabic number (W2). So the brackets take the unit's direction where
/// UAX 9 (N0) counts the number as right to left.
fn bracketed_numbers(placed: &[crate::lines::Placed], stands: &mut [Stand], units: &[bool]) {
    let mut start = 0;
    while start < placed.len() {
        let count = units.iter().skip(start).take_while(|&&unit| unit).count();
        let end = start + count;
        let unit = placed.get(start..end).unwrap_or_default();
        let mut inside = vec![false; unit.len()];
        for (open, close) in bracket_pairs(unit) {
            inside
                .get_mut(open + 1..close)
                .unwrap_or_default()
                .fill(true);
        }
        let mut arabic = false;
        for (index, (placed, &bracketed)) in unit.iter().zip(&inside).enumerate() {
            let class = class_of(&placed.piece);
            arabic = arabic_after(arabic, char_of(&placed.piece));
            if bracketed
                && class == BidiClass::EN
                && !arabic
                && let Some(stand) = stands.get_mut(start + index)
            {
                *stand = Stand::Left;
            }
        }
        start = end.max(start + 1);
    }
}

/// The bracket pairs of `pieces` by UAX 9 (BD16), each as the indexes of its opening and its
/// closing bracket.
fn bracket_pairs(pieces: &[crate::lines::Placed]) -> Vec<(usize, usize)> {
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut pairs = Vec::new();
    for (index, placed) in pieces.iter().enumerate() {
        let ch = char_of(&placed.piece);
        let Some(bracket) = HardcodedBidiData.bidi_matched_opening_bracket(ch) else {
            continue;
        };
        if bidi_class(ch) != BidiClass::ON {
            continue;
        }
        if bracket.is_open {
            if open.len() == BRACKET_PAIR_DEPTH {
                break;
            }
            open.push((bracket.opening, index));
        } else if let Some(depth) = open.iter().rposition(|&(ch, _)| ch == bracket.opening) {
            if let Some(&(_, first)) = open.get(depth) {
                pairs.push((first, index));
            }
            open.truncate(depth);
        }
    }
    pairs
}

/// The end of the run that starts at `start`: the next piece that has another direction or
/// is no text of a run and, without `w:rtl`, the next piece that starts a run. Adjacent runs
/// with `w:rtl` are one sequence.
fn run_end(placed: &[crate::lines::Placed], start: usize) -> usize {
    let rtl = placed.get(start).and_then(|first| run_rtl(&first.piece));
    let more = placed
        .iter()
        .skip(start + 1)
        .take_while(|next| {
            rtl.is_some()
                && run_rtl(&next.piece) == rtl
                && (rtl == Some(true)
                    || !run_glyph(&next.piece).is_some_and(|glyph| glyph.starts_run))
        })
        .count();
    start + 1 + more
}

/// In a run without `w:rtl` that holds no right-to-left letter and no Arabic number, every
/// character that is not a left-to-right letter is treated as left-to-right (including spaces).
/// Runs containing a right-to-left letter keep their original classes apart from numeric tokens.
fn left_run(run: &[crate::lines::Placed], stands: &mut [Stand]) {
    let foreign = |class| matches!(class, BidiClass::R | BidiClass::AL | BidiClass::AN);
    if run.iter().any(|p| foreign(class_of(&p.piece))) {
        return;
    }
    for (placed, stand) in run.iter().zip(stands) {
        let own = matches!(class_of(&placed.piece), BidiClass::L | BidiClass::NSM);
        if !own {
            *stand = Stand::Left;
        }
    }
}

/// In a sequence of runs with `w:rtl`, a space, a neutral character, a separator and a
/// terminator are right to left where UAX 9 makes them so in the sequence alone, as a
/// right-to-left text: at its edges and beside its right-to-left letters. Between two
/// left-to-right letters of the sequence, or between such a letter and a number after it,
/// and in a number, they keep their classes. The bidi language of a run decides whether the
/// sequence starts as after an Arabic letter ([`starts_arabic`]) and whether a slash is a
/// neutral character ([`sequence_char`]).
fn right_run(run: &[crate::lines::Placed], stands: &mut [Stand]) {
    let lead = starts_arabic(run).then_some(ARABIC_LETTER_MARK);
    let text: String = lead
        .into_iter()
        .chain(run.iter().map(|p| sequence_char(&p.piece)))
        .collect();
    let info = BidiInfo::new(&text, Some(Level::rtl()));
    let levels = text
        .char_indices()
        .skip(usize::from(lead.is_some()))
        .map(|(at, _)| info.levels.get(at));
    for ((placed, stand), level) in run.iter().zip(stands).zip(levels) {
        let weak = matches!(
            class_of(&placed.piece),
            BidiClass::WS | BidiClass::ON | BidiClass::ES | BidiClass::ET | BidiClass::CS
        );
        if weak && level.is_some_and(Level::is_rtl) {
            *stand = Stand::Right;
        }
    }
}

/// A numeric token of runs without `w:rtl` is left to right also across runs: adjacent
/// numbers, separators, terminators and neutral characters with at least one European number.
/// A piece of a left-to-right unit (`units`, [`left_units`]) belongs to no token.
fn numeric_tokens(placed: &[crate::lines::Placed], stands: &mut [Stand], units: &[bool]) {
    let eligible = |index: usize, piece: &Piece| {
        !units.get(index).copied().unwrap_or(false)
            && run_rtl(piece) == Some(false)
            && matches!(
                class_of(piece),
                BidiClass::EN | BidiClass::ES | BidiClass::ET | BidiClass::CS | BidiClass::ON
            )
    };
    let mut start = 0;
    while start < placed.len() {
        let count = placed
            .iter()
            .enumerate()
            .skip(start)
            .take_while(|&(index, p)| eligible(index, &p.piece))
            .count();
        let token = placed.get(start..start + count).unwrap_or_default();
        if token.iter().any(|p| class_of(&p.piece) == BidiClass::EN) {
            for stand in stands.get_mut(start..start + count).unwrap_or_default() {
                *stand = Stand::Left;
            }
        }
        start += count.max(1);
    }
}

/// Whether a right-to-left mark stands between two neighbours of a line: a number, a
/// separator that belongs to one, or a left-to-right letter of a run with `w:rtl` does not
/// join a piece of a run without `w:rtl` beside it in one left-to-right sequence, because
/// the runs with `w:rtl` are a unit of their own.
fn parted(before: (&Piece, Stand), after: (&Piece, Stand)) -> bool {
    let number = |(piece, stand): (&Piece, Stand)| {
        let class = class_of(piece);
        run_rtl(piece) == Some(true)
            && stand == Stand::Own
            && (numeric(class) || class == BidiClass::L)
    };
    let left = |(piece, _): (&Piece, Stand)| run_rtl(piece) == Some(false);
    (number(before) && left(after)) || (left(before) && number(after))
}

/// The embedding character that stands before a piece in a left-to-right paragraph: the
/// runs with `w:rtl` that stand side by side are one right-to-left unit of the line, also
/// with their left-to-right letters, as they are in a right-to-left paragraph. So a
/// right-to-left embedding starts before their first piece and ends after their last.
fn embedding(before: Option<&Piece>, here: &Piece) -> Option<char> {
    let inside = before.and_then(run_rtl) == Some(true);
    match (inside, run_rtl(here) == Some(true)) {
        (false, true) => Some('\u{202B}'),
        (true, false) => Some('\u{202C}'),
        _ => None,
    }
}

/// The text of a line for the algorithm in a paragraph that is right to left when `rtl`,
/// and for each of its characters the piece that it stands for; none for a mark that parts
/// two neighbours ([`parted`]), for an embedding character ([`embedding`]), and for a
/// trailing right-to-left mark when `followed_by_rtl` says a right-to-left letter opens the
/// next wrapped line.
fn ordering(
    all: &[crate::lines::Placed],
    rtl: bool,
    units: &[bool],
    followed_by_rtl: bool,
) -> (String, Vec<Option<usize>>) {
    let stands = stands(all, units);
    let mut text = String::new();
    let mut pieces = Vec::with_capacity(all.len() + usize::from(followed_by_rtl));
    let mut before: Option<(&Piece, Stand)> = None;
    let mut arabic = false;
    for (index, (placed, &stand)) in all.iter().zip(&stands).enumerate() {
        let here = (&placed.piece, stand);
        if before.is_some_and(|before| parted(before, here)) {
            text.push(right_mark(arabic));
            pieces.push(None);
        }
        let mark = embedding(before.map(|(piece, _)| piece), &placed.piece);
        if let Some(mark) = mark.filter(|_| !rtl) {
            text.push(mark);
            pieces.push(None);
        }
        // In a right-to-left paragraph, a left-to-right unit is a left-to-right embedding: it
        // has the order that a left-to-right paragraph gives it.
        let unit = units.get(index).copied().unwrap_or(false);
        let after_unit = index > 0 && units.get(index - 1).copied().unwrap_or(false);
        if rtl && unit != after_unit {
            text.push(if unit { '\u{202A}' } else { '\u{202C}' });
            pieces.push(None);
        }
        // A sequence of runs with `w:rtl` whose first number has no letter before it starts
        // as after an Arabic letter, when the bidi language of the number's run says so.
        let first = before.and_then(|(piece, _)| run_rtl(piece)) != Some(true);
        if first && starts_arabic(all.get(index..).unwrap_or_default()) {
            text.push(ARABIC_LETTER_MARK);
            pieces.push(None);
            arabic = true;
        }
        let ch = stand.char_of(&placed.piece, arabic);
        arabic = arabic_after(arabic, ch);
        text.push(ch);
        pieces.push(Some(index));
        before = Some(here);
    }
    if followed_by_rtl {
        text.push('\u{200F}');
        pieces.push(None);
    }
    (text, pieces)
}

/// A line in visual order, with the direction of each of its pieces.
pub(super) struct Visual<'a> {
    /// The line with its pieces in visual order.
    pub line: Cow<'a, Line>,
    /// For each piece of `line`, whether it lies at a right-to-left level of the algorithm;
    /// empty when every piece is left to right.
    pub right_to_left: Vec<bool>,
    /// For each piece of `line`, its resolved UAX 9 bidi level (`0` for left-to-right base,
    /// `1` for right-to-left, `2` for embedded left-to-right inside right-to-left, etc.); empty
    /// when every piece lies at level `0`.
    pub levels: Vec<u8>,
    /// How many pieces at the start of `line` hold its written text: all but the line's
    /// unkept trailing spaces in its own order, which stay at the visual end. In a
    /// right-to-left paragraph the spaces that start the line lie among them at the visual end;
    /// in a left-to-right paragraph kept end spaces (`Line::written_end_spaces`) and spaces of
    /// right-to-left runs that reorder to the visual end lie among them too.
    pub written: usize,
    /// For each piece of `line`, the index of the piece in the line's own order; empty when the
    /// two orders are the same.
    pub order: Vec<usize>,
    /// In a right-to-left paragraph, how many pieces at the visual end of `line` are its
    /// spaces at the end that stay there ([`trailing_spaces`]), in the line's own order; none
    /// in a left-to-right paragraph.
    pub end_spaces: usize,
}

/// The line with its pieces in visual order and their offsets from the line start in that
/// order, with the direction of each piece. A line in a left-to-right paragraph without
/// right-to-left characters stays as it is. The spaces at the end of the line stay at its
/// visual end, so that they take no room, and count as left to right, but for those that
/// count as the line's written text ([`Line::written_end_spaces`]), which take part in the
/// order as the line's other pieces do. With `units`, the runs without `w:rtl` side by side
/// that hold a right-to-left letter are left-to-right units ([`left_units`]).
pub(super) fn visual(line: &Line, rtl: bool, units: bool) -> Visual<'_> {
    let written = line.written();
    let end_spaces = if rtl { trailing_spaces(line) } else { 0 };
    let (line, right_to_left, levels, order) = reorder(line, rtl, units);
    Visual {
        line,
        right_to_left,
        levels,
        written,
        order,
        end_spaces,
    }
}

/// The number of spaces at the end of `line`.
fn end_spaces(line: &Line) -> usize {
    line.placed
        .iter()
        .rev()
        .take_while(|p| is_trailing_space(&p.piece))
        .count()
}

/// The number of spaces at the end of `line` that stay at its visual end: all but those that
/// count as its written text ([`Line::written_end_spaces`]).
fn trailing_spaces(line: &Line) -> usize {
    let spaces = end_spaces(line);
    spaces - line.written_end_spaces.min(spaces)
}

/// For each space at the end of `line`, in the line's order, whether its run's `w:rtl` equals
/// `want`; none for a line of spaces only.
pub(in crate::layout) fn end_space_runs(
    line: &Line,
    want: bool,
) -> impl Iterator<Item = bool> + '_ {
    let spaces = end_spaces(line);
    let first = match line.placed.len() - spaces {
        0 => line.placed.len(),
        first => first,
    };
    line.placed
        .get(first..)
        .unwrap_or_default()
        .iter()
        .map(move |p| run_rtl(&p.piece) == Some(want))
}

/// Whether `line` holds any right-to-left letter (UAX 9 class R or AL).
pub(in crate::layout) fn holds_rtl_letter(line: &Line) -> bool {
    holds_right_to_left_letter(&line.placed)
}

/// Whether the first visible piece of `line` is a glyph whose character is a right-to-left
/// letter (UAX 9 class R or AL).
pub(in crate::layout) fn starts_with_rtl_letter(line: &Line) -> bool {
    line.placed
        .iter()
        .find_map(|p| match p.piece {
            Piece::Glyph(g) => Some(right_to_left(g.ch)),
            Piece::Tab(_)
            | Piece::LabelTab(_)
            | Piece::PositionTab(..)
            | Piece::Object { .. }
            | Piece::Rule { .. }
            | Piece::CheckBox { .. } => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

/// How many trailing spaces at the end of a wrapped `line` in a left-to-right paragraph
/// resolve to an odd (right-to-left) level and land strictly inside the line (after at least
/// one level-0 piece) when UAX #9 resolves the line's tail as followed by a right-to-left
/// letter on the next line.
pub(in crate::layout) fn wrapped_rtl_letter_end_spaces(line: &Line, units: bool) -> usize {
    let spaces = end_spaces(line);
    let content_end = line.placed.len().saturating_sub(spaces);
    if spaces == 0 || content_end == 0 || !holds_right_to_left_letter(&line.placed) {
        return 0;
    }
    let units = if units {
        left_units(&line.placed)
    } else {
        vec![false; line.placed.len()]
    };
    let (text, stood) = ordering(&line.placed, false, &units, true);
    let info = BidiInfo::new(&text, Some(Level::ltr()));
    let Some(paragraph) = info.paragraphs.first() else {
        return 0;
    };
    let levels = info.reordered_levels_per_char(paragraph, 0..text.len());
    let mut piece_levels = vec![0u8; line.placed.len()];
    for (at, &piece) in stood.iter().enumerate() {
        if let Some(index) = piece
            && let Some(slot) = piece_levels.get_mut(index)
        {
            *slot = levels.get(at).map_or(0, Level::number);
        }
    }
    if !piece_levels
        .get(..content_end)
        .is_some_and(|before| before.contains(&0))
    {
        return 0;
    }
    piece_levels
        .get(content_end..)
        .unwrap_or_default()
        .iter()
        .take_while(|&&level| level % 2 == 1)
        .count()
}

/// For each of `pieces`, whether it takes the mirrored glyph that its run gives a bracket
/// (`Glyph::unit_mirror`): where it lies in a left-to-right unit (`units`) and resolves right to
/// left (`visual`, each piece with its direction); empty for a line without a unit.
// quirk: MixedRunNumbers::UnitOrder (src/quirks.rs)
fn unit_mirrors(
    pieces: &[crate::lines::Placed],
    units: &[bool],
    visual: &[(usize, bool)],
) -> Vec<bool> {
    if !units.contains(&true) {
        return Vec::new();
    }
    let mut mirrors = vec![false; pieces.len()];
    for &(index, rtl) in visual {
        let bracket = pieces
            .get(index)
            .and_then(|placed| run_glyph(&placed.piece))
            .is_some_and(|glyph| glyph.unit_mirror.is_some());
        if let Some(mirror) = mirrors.get_mut(index) {
            *mirror = rtl && bracket && units.get(index) == Some(&true);
        }
    }
    mirrors
}

/// Gives a bracket's glyph the mirrored glyph that its run gives it (`Glyph::unit_mirror`).
fn mirror_bracket(piece: &mut Piece) {
    if let Piece::Glyph(glyph) = piece
        && let Some(mirrored) = glyph.unit_mirror
    {
        glyph.id = mirrored.id;
        glyph.ch = mirrored.ch;
    }
}

/// How many spaces past the last non-space glyph in `placed[..content]` belong to the line's
/// kept logical end spaces (`kept`) after reordering into `order[..content]`.
fn reordered_written_end_spaces(
    placed: &[crate::lines::Placed],
    order: &[usize],
    content: usize,
    kept: usize,
) -> usize {
    if kept == 0 {
        return 0;
    }
    let kept_start = content.saturating_sub(kept);
    let last_non_space = placed
        .get(..content)
        .unwrap_or_default()
        .iter()
        .rposition(|p| !is_trailing_space(&p.piece) && !crate::lines::is_operator_space(&p.piece));
    let last_kept = order
        .get(..content)
        .unwrap_or_default()
        .iter()
        .rposition(|&orig| orig >= kept_start);
    match (last_non_space, last_kept) {
        (Some(non_space), Some(last_kept)) => last_kept.saturating_sub(non_space),
        _ => 0,
    }
}

/// The pieces of [`visual`] and their directions.
fn reorder(line: &Line, rtl: bool, units: bool) -> (Cow<'_, Line>, Vec<bool>, Vec<u8>, Vec<usize>) {
    let turns = |piece: &Piece| right_to_left(char_of(piece)) || run_rtl(piece) == Some(true);
    if !rtl && !line.placed.iter().any(|p| turns(&p.piece)) {
        return (Cow::Borrowed(line), Vec::new(), Vec::new(), Vec::new());
    }
    let trailing = trailing_spaces(line);
    let content = line.placed.len() - trailing;
    let pieces = line.placed.get(..content).unwrap_or_default();
    let units = if units {
        left_units(pieces)
    } else {
        vec![false; pieces.len()]
    };
    // A character without a direction of its own takes one from its run, in a paragraph of
    // either direction.
    let (text, stood) = ordering(pieces, rtl, &units, !rtl && line.wraps_into_rtl_letter);
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(&text, Some(base));
    let Some(paragraph) = info.paragraphs.first() else {
        return (Cow::Borrowed(line), Vec::new(), Vec::new(), Vec::new());
    };
    let levels = info.reordered_levels_per_char(paragraph, 0..text.len());
    // The marks between neighbours take part in the order and are no pieces of the line.
    let visual: Vec<(usize, u8)> = BidiInfo::reorder_visual(&levels)
        .into_iter()
        .filter_map(|at| {
            let piece = stood.get(at).copied().flatten()?;
            Some((piece, levels.get(at).map_or(0, Level::number)))
        })
        .collect();
    let order: Vec<usize> = visual.iter().map(|&(piece, _)| piece).collect();
    let directions: Vec<bool> = visual
        .iter()
        .map(|&(_, level)| level % 2 == 1)
        .chain((content..line.placed.len()).map(|_| false))
        .collect();
    let visual_levels: Vec<u8> = visual
        .iter()
        .map(|&(_, level)| level)
        .chain((content..line.placed.len()).map(|_| 0))
        .collect();
    let visual_rtl: Vec<(usize, bool)> = visual
        .iter()
        .map(|&(piece, level)| (piece, level % 2 == 1))
        .collect();
    let mirrors = unit_mirrors(pieces, &units, &visual_rtl);
    if order.iter().enumerate().all(|(i, &j)| i == j) {
        if !mirrors.contains(&true) {
            return (Cow::Borrowed(line), directions, visual_levels, Vec::new());
        }
        let mut placed = line.placed.clone();
        for (piece, _) in placed
            .iter_mut()
            .zip(&mirrors)
            .filter(|(_, mirror)| **mirror)
        {
            mirror_bracket(&mut piece.piece);
        }
        return (
            Cow::Owned(Line {
                placed,
                ..line.clone()
            }),
            directions,
            visual_levels,
            Vec::new(),
        );
    }
    let order: Vec<usize> = order
        .into_iter()
        .chain(content..line.placed.len())
        .collect();
    let mut x = line.placed.first().map_or(Length::ZERO, |p| p.x);
    let mut placed = Vec::with_capacity(line.placed.len());
    for &index in &order {
        let Some(mut piece) = line.placed.get(index).copied() else {
            continue;
        };
        if mirrors.get(index) == Some(&true) {
            mirror_bracket(&mut piece.piece);
        }
        piece.x = x;
        x += piece.advance;
        placed.push(piece);
    }
    let written_end_spaces =
        reordered_written_end_spaces(&placed, &order, content, line.written_end_spaces);
    (
        // Kept logical end spaces that stay past the last non-space glyph remain written text.
        Cow::Owned(Line {
            placed,
            written_end_spaces,
            wraps_into_rtl_letter: false,
            ..line.clone()
        }),
        directions,
        visual_levels,
        order,
    )
}

#[cfg(test)]
mod tests {
    use super::visual;
    use crate::lines::{Line, NoteNumber, Piece, Placed};
    use crate::props::BidiLanguageClass;
    use crate::text::{FaceIndex, Glyph, MirroredGlyph};
    use f_office_units::Length;

    /// The text of a line for the algorithm.
    fn ordering_text(placed: &[Placed]) -> String {
        super::ordering(placed, true, &vec![false; placed.len()], false).0
    }

    /// A line of glyphs 10 wide each, in logical order.
    fn line(text: &str) -> Line {
        Line {
            placed: text
                .chars()
                .enumerate()
                .map(|(i, ch)| Placed {
                    piece: Piece::Glyph(Glyph::plain(FaceIndex::nth(0), ch)),
                    x: Length::from_units(i64::try_from(i).unwrap() * 10),
                    advance: Length::from_units(10),
                    leader: None,
                    tab: None,
                })
                .collect(),
            ..Line::default()
        }
    }

    /// The characters of a line from left to right, by their offsets.
    fn shown(line: &Line) -> String {
        let mut placed = line.placed.clone();
        placed.sort_by_key(|p| p.x);
        placed
            .iter()
            .map(|p| match p.piece {
                Piece::Glyph(g) => g.ch,
                _ => '?',
            })
            .collect()
    }

    #[test]
    fn leaves_left_to_right_lines_alone() {
        let plain = line("abc def");
        let shown = visual(&plain, false, false);
        assert!(matches!(shown.line, std::borrow::Cow::Borrowed(_)));
        assert_eq!(shown.right_to_left, [] as [bool; 0]);
    }

    #[test]
    fn turns_hebrew_around_inside_left_to_right_text() {
        let mixed = line("ab \u{5d0}\u{5d1}\u{5d2} cd");
        let reordered = visual(&mixed, false, false);
        assert_eq!(shown(&reordered.line), "ab \u{5d2}\u{5d1}\u{5d0} cd");
        let directions: String = reordered
            .right_to_left
            .iter()
            .map(|&rtl| if rtl { 'r' } else { 'l' })
            .collect();
        assert_eq!(directions, "lllrrrlll");
    }

    #[test]
    fn orders_the_runs_of_a_right_to_left_paragraph_from_the_right() {
        // In a right-to-left paragraph, the Latin word stays readable and comes after the
        // Hebrew one, on its left, and the space at the end stays at the visual end.
        let mixed = line("\u{5d0}\u{5d1} copy ");
        let reordered = visual(&mixed, true, false);
        assert_eq!(shown(&reordered.line), "copy \u{5d1}\u{5d0} ");
        // The Latin word is left to right; the space between it and the Hebrew word takes the
        // paragraph's direction.
        assert_eq!(
            reordered.right_to_left,
            [false, false, false, false, true, true, true, false]
        );
    }

    #[test]
    fn keeps_non_rtl_numbers_and_punctuation_together_after_arabic() {
        for token in ["(83.6%)", "[%83.6]", "[83/6%]", "(83-6%)"] {
            let mixed = line(&format!("\u{062A}\u{062A} {token}"));
            let reordered = visual(&mixed, true, false);
            assert_eq!(shown(&reordered.line), format!("{token} \u{062A}\u{062A}"));
            assert!(
                reordered.right_to_left[..token.chars().count()]
                    .iter()
                    .all(|rtl| !rtl)
            );
        }
    }

    #[test]
    fn orders_a_left_to_right_unit_with_arabic_letters_by_its_own_classes() {
        // One run without `w:rtl`: two Arabic words, then a year in brackets and marks. In a
        // left-to-right unit, the year is an Arabic number after the letters, its brackets join
        // their right-to-left sequence, and nothing mirrors them; the paragraph's direction
        // changes nothing.
        let mixed = line("\u{062A}\u{062A} \u{062B}\u{062B} (2010).,");
        let unit = ")2010( \u{062B}\u{062B} \u{062A}\u{062A}.,";
        assert_eq!(shown(&visual(&mixed, false, true).line), unit);
        assert_eq!(shown(&visual(&mixed, true, true).line), unit);
        assert_eq!(
            shown(&visual(&mixed, false, false).line),
            "\u{062B}\u{062B} \u{062A}\u{062A} (2010).,"
        );
        let token = line("\u{062A}\u{062A} (83.6%)");
        assert_eq!(
            shown(&visual(&token, true, true).line),
            ")%83.6( \u{062A}\u{062A}"
        );
    }

    #[test]
    fn mirrors_the_brackets_of_a_unit_that_resolve_right_to_left_where_their_run_gives_a_glyph() {
        // The shaper gives each bracket of the run the mirrored glyph 7, written as the bracket
        // of the file. Inside the unit after the Arabic letters the brackets resolve right to
        // left and take it, in a paragraph of either direction; without units they stay.
        let marked = |text: &str| {
            let mut mixed = line(text);
            for placed in &mut mixed.placed {
                if let Piece::Glyph(glyph) = &mut placed.piece
                    && matches!(glyph.ch, '(' | ')')
                {
                    glyph.unit_mirror = Some(MirroredGlyph {
                        id: 7,
                        ch: glyph.ch,
                    });
                }
            }
            mixed
        };
        let ids = |shown: &Line| -> Vec<(char, u32)> {
            let mut placed = shown.placed.clone();
            placed.sort_by_key(|p| p.x);
            placed
                .iter()
                .filter_map(|p| match p.piece {
                    Piece::Glyph(g) if matches!(g.ch, '(' | ')') => Some((g.ch, g.id)),
                    _ => None,
                })
                .collect()
        };
        let mixed = marked("\u{062A}\u{062A} (2010)");
        for rtl in [false, true] {
            let unit = visual(&mixed, rtl, true);
            assert_eq!(shown(&unit.line), ")2010( \u{062A}\u{062A}");
            assert_eq!(ids(&unit.line), [(')', 7), ('(', 7)]);
        }
        assert_eq!(
            ids(&visual(&mixed, false, false).line),
            [('(', 1), (')', 1)]
        );
        // A bracket that resolves left to right, before the Arabic letters, keeps its glyph.
        let before = marked("(2010) \u{062A}\u{062A}");
        assert_eq!(
            ids(&visual(&before, false, true).line),
            [('(', 1), (')', 1)]
        );
        // A bracket without a mirrored glyph from its run keeps its own.
        let plain = line("\u{062A}\u{062A} (2010)");
        assert_eq!(ids(&visual(&plain, false, true).line), [(')', 1), ('(', 1)]);
    }

    #[test]
    fn keeps_a_bracketed_number_after_hebrew_left_to_right_in_a_unit() {
        // After a Hebrew letter, a European number in brackets is left to right, and a number
        // without brackets keeps its class, in a paragraph of either direction.
        for rtl in [false, true] {
            let bracketed = line("\u{05D0}\u{05D1} (2010)");
            assert_eq!(
                shown(&visual(&bracketed, rtl, true).line),
                "\u{05D1}\u{05D0} (2010)"
            );
            let bare = line("\u{05D0}\u{05D1} 12/5");
            assert_eq!(
                shown(&visual(&bare, rtl, true).line),
                "12/5 \u{05D1}\u{05D0}"
            );
        }
    }

    #[test]
    fn joins_a_run_without_letters_to_the_unit_of_the_run_before() {
        // A token in a run of its own after a run without `w:rtl` with Arabic letters is part
        // of their unit: an Arabic number in brackets that join the letters' sequence.
        let mut mixed = line("\u{062A}\u{062A} (2010)");
        if let Some(Piece::Glyph(glyph)) = mixed.placed.get_mut(3).map(|p| &mut p.piece) {
            glyph.starts_run = true;
        }
        assert_eq!(
            shown(&visual(&mixed, false, true).line),
            ")2010( \u{062A}\u{062A}"
        );
        assert_eq!(
            shown(&visual(&mixed, false, false).line),
            "\u{062A}\u{062A} (2010)"
        );
    }

    #[test]
    fn ends_the_rtl_sequence_at_a_number_of_a_left_to_right_paragraph() {
        // In a left-to-right paragraph, a number of a run without `w:rtl` between two
        // right-to-left words ends their sequence: the first word stays at the left.
        let mixed = line("\u{05D0}\u{05D1} 2 \u{05D2}\u{05D3} 3");
        assert_eq!(
            shown(&visual(&mixed, false, false).line),
            "\u{05D1}\u{05D0} 2 \u{05D3}\u{05D2} 3"
        );
    }

    #[test]
    fn keeps_a_number_of_an_rtl_run_in_the_sequence_of_a_left_to_right_paragraph() {
        let mut mixed = line("\u{05D0}\u{05D1} 2 \u{05D2}\u{05D3} 3");
        for placed in &mut mixed.placed {
            if let Piece::Glyph(glyph) = &mut placed.piece {
                glyph.direction = crate::text::RunDirection::of(true, None);
            }
        }
        assert_eq!(
            shown(&visual(&mixed, false, false).line),
            "3 \u{05D3}\u{05D2} 2 \u{05D1}\u{05D0}"
        );
    }

    /// The line of `text` whose glyphs from the `first` on belong to a run with `w:rtl`.
    fn marked_from(text: &str, first: usize) -> Line {
        let mut marked = line(text);
        for placed in marked.placed.iter_mut().skip(first) {
            if let Piece::Glyph(glyph) = &mut placed.piece {
                glyph.direction = crate::text::RunDirection::of(true, None);
            }
        }
        marked
    }

    #[test]
    fn puts_a_kept_line_end_space_of_an_rtl_run_before_its_word() {
        // A Latin word, then a run with `w:rtl` of a Hebrew word and the space after it at the
        // line's end. Kept at its run's level, the space lies at the Hebrew word's left.
        let mut mixed = marked_from("ab \u{5d0}\u{5d1} ", 3);
        assert_eq!(
            super::end_space_runs(&mixed, true).collect::<Vec<_>>(),
            [true]
        );
        let plain = visual(&mixed, false, false);
        assert_eq!(shown(&plain.line), "ab \u{5d1}\u{5d0} ");
        assert_eq!(plain.written, 5);
        mixed.written_end_spaces = 1;
        assert_eq!(mixed.written(), 6);
        let kept = visual(&mixed, false, false);
        assert_eq!(shown(&kept.line), "ab  \u{5d1}\u{5d0}");
        assert_eq!(kept.written, 6);
    }

    #[test]
    fn tells_a_line_with_text_of_a_run_without_rtl() {
        let marked = marked_from("\u{5d0}\u{5d1} \u{5d2} ", 0);
        assert!(!marked.holds_left_to_right_text());
        let mixed = marked_from("a \u{5d0}\u{5d1} ", 1);
        assert!(mixed.holds_left_to_right_text());
        // A space of a run without `w:rtl` is no text of its own.
        let spaced = marked_from(" \u{5d0}\u{5d1}", 1);
        assert!(!spaced.holds_left_to_right_text());
    }

    #[test]
    fn leaves_a_list_label_to_its_own_classes() {
        let mut mixed = line("1- \u{062A}\u{062A}");
        for placed in mixed.placed.iter_mut().take(2) {
            if let Piece::Glyph(glyph) = &mut placed.piece {
                glyph.label = true;
            }
        }
        assert_eq!(ordering_text(&mixed.placed), "1- \u{062A}\u{062A}");
        assert_eq!(
            shown(&visual(&mixed, true, false).line),
            "\u{062A}\u{062A} -1"
        );
    }

    #[test]
    fn keeps_a_numeric_token_across_run_boundaries() {
        let mut mixed = line("\u{062A}\u{062A} (83.6%)");
        // Each character of the token is a run of its own.
        for placed in mixed.placed.iter_mut().skip(3) {
            if let Piece::Glyph(glyph) = &mut placed.piece {
                glyph.starts_run = true;
            }
        }
        assert_eq!(
            shown(&visual(&mixed, true, false).line),
            "(83.6%) \u{062A}\u{062A}"
        );
    }

    /// A line of the runs of `runs`, each a text and whether its run has `w:rtl`.
    fn runs(runs: &[(&str, bool)]) -> Line {
        let text: String = runs.iter().map(|run| run.0).collect();
        let mut built = line(&text);
        let mut glyphs = built.placed.iter_mut();
        for &(text, rtl) in runs {
            for (index, placed) in glyphs.by_ref().take(text.chars().count()).enumerate() {
                if let Piece::Glyph(glyph) = &mut placed.piece {
                    glyph.starts_run = index == 0;
                    glyph.direction = crate::text::RunDirection::of(rtl, None);
                }
            }
        }
        built
    }

    /// The two right-to-left contexts of the lines below, and each as a page shows it.
    const H1: &str = "\u{05D1}\u{05D3}";
    const H2: &str = "\u{05D4}\u{05E7}";
    const D1: &str = "\u{05D3}\u{05D1}";
    const D2: &str = "\u{05E7}\u{05D4}";

    /// The order of a line in a right-to-left paragraph and in a left-to-right one.
    fn both(line: &[(&str, bool)]) -> [String; 2] {
        let line = runs(line);
        [true, false].map(|rtl| shown(&visual(&line, rtl, false).line))
    }

    #[test]
    fn draws_the_marks_of_a_run_without_rtl_from_the_left() {
        let alone = both(&[(H1, true), (":;", false), (H2, true)]);
        assert_eq!(alone, [format!("{D2}:;{D1}"), format!("{D1}:;{D2}")]);
        let before = both(&[(H1, true), ("#*ef", false), (H2, true)]);
        assert_eq!(before, [format!("{D2}#*ef{D1}"), format!("{D1}#*ef{D2}")]);
        let after = both(&[(H1, true), ("ef#*", false), (H2, true)]);
        assert_eq!(after, [format!("{D2}ef#*{D1}"), format!("{D1}ef#*{D2}")]);
        let space = both(&[(H1, true), (" ", false), (H2, true)]);
        assert_eq!(space, [format!("{D2} {D1}"), format!("{D1} {D2}")]);
    }

    #[test]
    fn draws_the_spaces_of_a_run_without_rtl_from_the_left() {
        // Spaces alongside punctuation or Latin letters in a run without `w:rtl` keep the
        // run's left-to-right order in a right-to-left paragraph too.
        assert_eq!(both(&[("- ", false), (H1, true)])[0], format!("{D1}- "));
        assert_eq!(both(&[("ab ", false), (H1, true)])[0], format!("{D1}ab "));
        assert_eq!(
            both(&[(H1, true), ("   ef", false)])[0],
            format!("   ef{D1}")
        );
        assert_eq!(
            both(&[(H1, true), ("  ef", false), (H2, true)])[0],
            format!("{D2}  ef{D1}")
        );
        assert_eq!(
            both(&[(H1, true), ("ef  ", false), (H2, true)])[0],
            format!("{D2}ef  {D1}")
        );
    }

    #[test]
    fn puts_a_kept_line_end_space_of_an_ltr_run_after_its_word_in_bidi() {
        let mut mixed = runs(&[(H1, true), ("   ef ", false)]);
        assert!(mixed.holds_right_to_left_text());
        assert_eq!(
            super::end_space_runs(&mixed, false).collect::<Vec<_>>(),
            [true]
        );
        mixed.written_end_spaces = 1;
        let kept = visual(&mixed, true, false);
        assert_eq!(shown(&kept.line), format!("   ef {D1}"));
        assert_eq!(kept.written, 8);
    }

    #[test]
    fn draws_the_neutral_characters_of_a_run_with_rtl_from_the_right() {
        let marks = both(&[("ef", false), (" ;", true), ("gh", false)]);
        assert_eq!(marks, ["gh; ef", "ef; gh"]);
        // The spaces of the runs with `w:rtl` stand on the far side of their words.
        let spaces = both(&[
            ("\u{05D1}\u{05D3} ", true),
            ("ef", false),
            (" \u{05D4}\u{05E7}", true),
        ]);
        assert_eq!(spaces, [format!("{D2} ef {D1}"), format!(" {D1}ef{D2} ")]);
    }

    #[test]
    fn keeps_a_number_after_arabic_letters_an_arabic_number_behind_the_marks() {
        // The space and the bracket of the run with `w:rtl` stand for right-to-left
        // characters, and the number after them is still one after an Arabic letter: its
        // percent sign stays outside it, at its left.
        let all = both(&[("\u{062A}\u{062A} (27,4%)", true)]);
        assert_eq!(all[0], ")%27,4( \u{062A}\u{062A}");
    }

    #[test]
    fn keeps_a_space_between_a_latin_word_and_a_number_of_runs_with_rtl() {
        // After a right-to-left word, a Latin word and the number after it, all in runs with
        // `w:rtl`, stay one left-to-right sequence with their space.
        let line = [(H1, true), (" ", true), ("ab", true), (" 7", true)];
        assert_eq!(both(&line)[0], format!("ab 7 {D1}"));
    }

    #[test]
    fn draws_runs_with_rtl_as_one_right_to_left_unit_in_both_paragraph_directions() {
        let first = format!("{H1} ");
        let last = format!(" {H2}");
        let word = [
            (first.as_str(), true),
            ("pq", true),
            (" 46", true),
            (&last, true),
        ];
        let order = format!("{D2} pq 46 {D1}");
        assert_eq!(both(&word), [order.clone(), order]);
        let marks = [
            ("pq", true),
            (" ", true),
            (H1, true),
            ("!?", true),
            ("uv", true),
        ];
        let order = format!("uv?!{D1} pq");
        assert_eq!(both(&marks), [order.clone(), order]);
        // A word of a run without `w:rtl` stands between two such units.
        let plain = [
            (first.as_str(), true),
            ("pq", false),
            (" 46", true),
            (&last, true),
        ];
        assert_eq!(both(&plain)[1], format!(" {D1}pq{D2} 46 "));
    }

    #[test]
    fn parts_a_number_with_rtl_from_marks_without_it() {
        let first = format!("{H1} ");
        let last = format!(" {H2}");
        let after = both(&[(&first, true), ("37", true), ("-/", false), (&last, true)]);
        assert_eq!(
            after,
            [format!("{D2} -/37 {D1}"), format!("37 {D1}-/{D2} ")]
        );
        let before = both(&[(&first, true), ("!?", false), ("58", true), (&last, true)]);
        assert_eq!(
            before,
            [format!("{D2} 58!? {D1}"), format!(" {D1}!?{D2} 58")]
        );
    }

    #[test]
    fn parts_a_number_with_rtl_from_a_word_or_number_without_it() {
        let first = format!("{H1} ");
        let last = format!(" {H2}");
        let word = both(&[(&first, true), ("6", true), ("ef", false), (&last, true)]);
        assert_eq!(word, [format!("{D2} ef6 {D1}"), format!("6 {D1}ef{D2} ")]);
        let number = both(&[(&first, true), ("12", false), ("9", true), (&last, true)]);
        assert_eq!(number, [format!("{D2} 912 {D1}"), format!(" {D1}12{D2} 9")]);
    }

    /// A line of one run with `w:rtl` whose bidi language has the class `class`.
    fn classed(text: &str, class: BidiLanguageClass) -> Line {
        let mut built = line(text);
        for placed in &mut built.placed {
            if let Piece::Glyph(glyph) = &mut placed.piece {
                glyph.direction = crate::text::RunDirection::of(true, Some(class));
            }
        }
        built
    }

    /// The order of `text` in a run with `w:rtl` of the class `class`, from the left.
    fn order(text: &str, class: BidiLanguageClass) -> String {
        shown(&visual(&classed(text, class), false, true).line)
    }

    #[test]
    fn leaves_the_numeric_types_of_a_language_of_the_unicode_class_unchanged() {
        let mixed = classed("(83/6%)", BidiLanguageClass::Unicode);
        // The brackets are neutral characters of the run and take its direction.
        assert_eq!(ordering_text(&mixed.placed), "\u{200F}83/6%\u{200F}");
        assert_eq!(order("47%", BidiLanguageClass::Unicode), "47%");
        assert_eq!(order("47/6", BidiLanguageClass::Unicode), "47/6");
    }

    #[test]
    fn starts_a_sequence_of_the_arabic_class_as_after_an_arabic_letter() {
        // A number with no letter before it is an Arabic number: the percent sign stands
        // outside it, and the plus and the hyphen join no groups.
        let class = BidiLanguageClass::Arabic;
        assert_eq!(order("38%", class), "%38");
        assert_eq!(order("%38", class), "38%");
        assert_eq!(order("38+5", class), "5+38");
        assert_eq!(order("38.5", class), "38.5");
        // A run without a bidi language has this class.
        let plain = classed("38%", BidiLanguageClass::default());
        assert_eq!(shown(&visual(&plain, true, false).line), "%38");
    }

    #[test]
    fn lets_a_letter_before_a_number_decide_in_the_arabic_class() {
        // A letter before the number decides as in UAX 9.
        let class = BidiLanguageClass::Arabic;
        assert_eq!(order("\u{05D0}\u{05D1} 38%", class), "38% \u{05D1}\u{05D0}");
        assert_eq!(order("ab 38%", class), "ab 38%");
        assert_eq!(order("38%", BidiLanguageClass::OtherRightToLeft), "38%");
    }

    #[test]
    fn makes_a_slash_a_neutral_character_but_for_the_unicode_class() {
        for class in [
            BidiLanguageClass::Arabic,
            BidiLanguageClass::OtherRightToLeft,
        ] {
            assert_eq!(order("38/5", class), "5/38");
            assert_eq!(
                order("\u{05D0}\u{05D1} 38/5", class),
                "5/38 \u{05D1}\u{05D0}"
            );
            assert_eq!(
                order("\u{062F}\u{0632} 38/5", class),
                "5/38 \u{0632}\u{062F}"
            );
            assert_eq!(order("38:5", class), "38:5");
        }
    }

    #[test]
    fn starts_a_sequence_after_a_run_without_rtl_as_after_an_arabic_letter() {
        // The letters of a run without `w:rtl` are no letters of the sequence.
        assert_eq!(both(&[("ab ", false), ("47%", true)])[1], "ab %47");
    }

    #[test]
    fn ends_numeric_tokens_at_spaces_letters_objects_and_rtl_runs() {
        let mut mixed = line("(8) x (.)\u{FFFC}[3%]");
        mixed.placed[9].piece = Piece::Note(NoteNumber::of_index(0), 1);
        assert_eq!(
            ordering_text(&mixed.placed),
            "\u{200E}\u{200E}\u{200E}\u{200E}x\u{200E}\u{200E}\u{200E}\u{200E}\u{FFFC}\u{200E}\u{200E}\u{200E}\u{200E}"
        );
        if let Piece::Glyph(glyph) = &mut mixed.placed[12].piece {
            glyph.direction = crate::text::RunDirection::of(true, None);
        }
        assert_eq!(
            ordering_text(&mixed.placed),
            "\u{200E}\u{200E}\u{200E}\u{200E}x\u{200E}\u{200E}\u{200E}\u{200E}\u{FFFC}\u{200E}\u{200E}\u{200F}\u{200E}"
        );
    }

    #[test]
    fn keeps_wrapped_rtl_letter_end_spaces_beside_level_zero_pieces() {
        // Leading `-`, digits, `(`, Latin, or middle Latin put a level-0 piece before the
        // wrapped RTL tail, so the trailing spaces (and trailing comma) resolve RTL and sit
        // strictly inside the visual line.
        for (input, expected_kept, expected_visual) in [
            ("-\u{0627}\u{0628} ", 1, "- \u{0628}\u{0627}"),
            ("-\u{0627}\u{0628}  ", 2, "-  \u{0628}\u{0627}"),
            ("-\u{0627}\u{0628}, ", 1, "- ,\u{0628}\u{0627}"),
            ("123 \u{0627}\u{0628} ", 1, "123  \u{0628}\u{0627}"),
            ("(\u{0627}\u{0628} ", 1, "( \u{0628}\u{0627}"),
            (
                "\u{0627}\u{0628} ab \u{0629}\u{062A} ",
                1,
                "\u{0628}\u{0627} ab  \u{062A}\u{0629}",
            ),
            ("-\u{05D0}\u{05D1} ", 1, "- \u{05D1}\u{05D0}"),
        ] {
            let mut l = line(input);
            assert_eq!(
                super::wrapped_rtl_letter_end_spaces(&l, true),
                expected_kept,
                "kept count for {input:?}"
            );
            l.written_end_spaces = expected_kept;
            l.wraps_into_rtl_letter = true;
            let v = visual(&l, false, true);
            assert_eq!(shown(&v.line), expected_visual, "visual for {input:?}");
            assert_eq!(v.written, l.placed.len(), "written for {input:?}");
        }

        // All-RTL lines, embedded Arabic numbers after AL (level 2 inside level 1), and lines
        // ending in Latin keep 0 wrapped end spaces.
        for input in [
            "\u{0627}\u{0628} \u{0629}\u{062A} ",
            "\u{0627}\u{0628} 123 \u{0629}\u{062A} ",
            "\u{0627}\u{0628} abc ",
        ] {
            let l = line(input);
            assert_eq!(
                super::wrapped_rtl_letter_end_spaces(&l, true),
                0,
                "expected 0 kept spaces for {input:?}"
            );
        }
    }

    #[test]
    fn preserves_kept_end_spaces_in_ltr_reorder() {
        // LTR line with an RTL run (such as a header/footer PAGE field or Hebrew text) followed
        // by kept trailing LTR spaces (`w:wordWrap w:val="0"`): both `visual.written` and
        // `visual.line.written()` must keep those spaces after reordering.
        let mut page_dash = runs(&[("- 1 -", true), ("  ", false)]);
        page_dash.written_end_spaces = 2;
        let vis = visual(&page_dash, false, false);
        assert_eq!(shown(&vis.line), "- 1 -  ");
        assert_eq!((vis.written, vis.line.written()), (7, 7));

        // Unkept trailing spaces stay excluded when `written_end_spaces == 0`.
        let unkept = runs(&[("- 1 -", true), ("  ", false)]);
        let vis_unkept = visual(&unkept, false, false);
        assert_eq!((vis_unkept.written, vis_unkept.line.written()), (5, 5));
    }

    #[test]
    fn preserves_visual_end_rtl_space_room_in_ltr_reorder() {
        // Leading space in an RTL run reorders between the RTL word and kept LTR trailing spaces.
        let mut bridged = runs(&[(" \u{05D0}\u{05D1}", true), ("  ", false)]);
        bridged.written_end_spaces = 2;
        let vis_bridged = visual(&bridged, false, false);
        assert_eq!(shown(&vis_bridged.line), "\u{05D1}\u{05D0}   ");
        assert_eq!((vis_bridged.written, vis_bridged.line.written()), (5, 5));

        // An inner RTL-run space that reorders to the visual right end of an LTR line counts as
        // written alignment room (`visual.written == 8`), while `visual.line.written()` stays at
        // the last non-space piece (`7`) because no logical end spaces were kept.
        let inner_rtl = runs(&[
            ("\u{05D1}\u{05D3} ", true),
            ("ef", false),
            (" \u{05D4}\u{05E7}", true),
        ]);
        let vis_inner = visual(&inner_rtl, false, false);
        assert_eq!(shown(&vis_inner.line), format!(" {D1}ef{D2} "));
        assert_eq!((vis_inner.written, vis_inner.line.written()), (8, 7));
    }
}
