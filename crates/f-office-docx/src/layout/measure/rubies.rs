//! The phonetic guides of a paragraph (`w:ruby`): once a guide's base text and guide text are
//! measured, the guide text stands over the base text, the wider of the two sets the guide's
//! width, and the line breaks before or after the guide but not inside it.

use f_office_units::Length;

use crate::body::{RubyAlign, RubyMark};
use crate::lines::{Piece, advance};

/// A phonetic guide whose end is still to come: how its guide text is aligned, the index of
/// its base text's first piece among a paragraph's pieces, and the index of its guide text's
/// first piece, once it comes.
pub(in crate::layout) struct OpenRuby {
    align: RubyAlign,
    base: usize,
    guide: Option<usize>,
}

/// A measured phonetic guide whose texts still stand one after the other: how its guide text
/// is aligned and the indices, among a paragraph's measured pieces, of its base text's first
/// piece, of its guide text's first piece and of the piece after its guide text.
pub(in crate::layout) struct Ruby {
    align: RubyAlign,
    base: usize,
    guide: usize,
    end: usize,
}

/// Records a mark of a phonetic guide in a paragraph's `pieces`. A zero shift ends the base
/// text, so that the base text and the guide text fit their widths (`w:fitText`) apart. At the
/// guide's end the guide joins `done`, to be placed ([`place_all`]) once the paragraph's pieces
/// have their automatic spaces and fitted widths.
pub(in crate::layout) fn mark(
    open: &mut Option<OpenRuby>,
    (pieces, done): (&mut Vec<Piece>, &mut Vec<Ruby>),
    mark: RubyMark,
) {
    match mark {
        RubyMark::Start(align) => {
            *open = Some(OpenRuby {
                align,
                base: pieces.len(),
                guide: None,
            });
        }
        RubyMark::Guide => {
            if let Some(ruby) = open {
                pieces.push(Piece::Shift(Length::ZERO));
                ruby.guide = Some(pieces.len());
            }
        }
        RubyMark::End => {
            if let Some(OpenRuby {
                align,
                base,
                guide: Some(guide),
            }) = open.take()
            {
                done.push(Ruby {
                    align,
                    base,
                    guide,
                    end: pieces.len(),
                });
            }
        }
    }
}

/// Puts the guide text of each of `rubies`, whose indices count from `offset` in `pieces`,
/// over its base text ([`place`]), the last first, so that the indices of the others hold.
pub(in crate::layout) fn place_all(pieces: &mut Vec<Piece>, offset: usize, rubies: &[Ruby]) {
    for ruby in rubies.iter().rev() {
        place(pieces, offset, ruby);
    }
}

/// Puts the guide text of `ruby`, whose pieces follow its base text's in `pieces`,
/// over its base text. The narrower text spreads over the width of the wider one: a guide text
/// as its alignment says, a base text as with `distributeSpace`, with a part of the room
/// between each two of its letters and half a part before the first and after the last. The
/// base text's pieces come first, then shifts back to the guide text's start and the guide
/// text's pieces, the last of which ends at the guide's end. A shift between each two letters
/// keeps the line from breaking inside the guide, and the line breaks before its first letter
/// and after its last as it breaks around any other letters.
fn place(pieces: &mut Vec<Piece>, offset: usize, ruby: &Ruby) {
    let (start, guide_at, end) = (offset + ruby.base, offset + ruby.guide, offset + ruby.end);
    let (Some(base), Some(guide)) = (pieces.get(start..guide_at), pieces.get(guide_at..end)) else {
        return;
    };
    let (base_letters, guide_letters) = (letters(base), letters(guide));
    if base_letters == 0 || guide_letters == 0 || !matches!(base.first(), Some(Piece::Glyph(_))) {
        return;
    }
    let base_width = base.iter().map(advance).sum::<Length>();
    let guide_width = guide.iter().map(advance).sum::<Length>();
    let width = base_width.max(guide_width);
    let base_room = spread(width - base_width, base_letters, RubyAlign::DistributeSpace);
    let guide_room = spread(width - guide_width, guide_letters, ruby.align);
    let mut placed = Vec::with_capacity(2 * (base.len() + guide.len()) + 1);
    let mut pen = Length::ZERO;
    lay(base, base_room, (&mut placed, &mut pen));
    placed.push(Piece::Shift(guide_room.0 - pen));
    pen = guide_room.0;
    lay(guide, (Length::ZERO, guide_room.1), (&mut placed, &mut pen));
    match placed.last_mut() {
        Some(Piece::Glyph(last)) => last.advance += width - pen,
        _ => placed.push(Piece::Shift(width - pen)),
    }
    for piece in &mut placed {
        if let Piece::Glyph(glyph) = piece {
            glyph.phonetic_guide = crate::text::PhoneticGuide::Inside;
        }
    }
    pieces.splice(start..end, placed);
}

/// Adds the pieces of a text of a guide to `placed`, with the room `lead` before its first
/// letter and `gap` between each two of its letters, and moves the pen `pen` past them. The
/// room before the first letter moves that letter's glyph and adds to its advance; a shift
/// holds the room before each later letter.
fn lay(
    text: &[Piece],
    (lead, gap): (Length, Length),
    (placed, pen): (&mut Vec<Piece>, &mut Length),
) {
    let mut first = true;
    for piece in text {
        let mut piece = *piece;
        if let Piece::Glyph(glyph) = &mut piece
            && !glyph.part
        {
            if first {
                glyph.offset.0 += lead;
                glyph.advance += lead;
                first = false;
            } else {
                placed.push(Piece::Shift(gap));
                *pen += gap;
            }
        }
        *pen += advance(&piece);
        placed.push(piece);
    }
}

/// The letters of a text of a guide: its glyphs but the later parts of a ligature.
fn letters(text: &[Piece]) -> i64 {
    let count = text
        .iter()
        .filter(|piece| matches!(piece, Piece::Glyph(glyph) if !glyph.part))
        .count();
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// The room before the first of `letters` letters and between each two of them, when they
/// spread over `room` more than their own width as `align` says.
fn spread(room: Length, letters: i64, align: RubyAlign) -> (Length, Length) {
    match align {
        RubyAlign::DistributeSpace => (
            room.div_toward_zero(2 * letters),
            room.div_toward_zero(letters),
        ),
        RubyAlign::DistributeLetter if letters > 1 => {
            (Length::ZERO, room.div_toward_zero(letters - 1))
        }
        RubyAlign::DistributeLetter | RubyAlign::Center => (room.div_toward_zero(2), Length::ZERO),
        RubyAlign::Left => (Length::ZERO, Length::ZERO),
        RubyAlign::Right => (room, Length::ZERO),
    }
}
