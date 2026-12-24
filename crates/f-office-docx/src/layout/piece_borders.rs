//! The pieces of a page border's sides of a style such as `wave`, on a target that draws them
//! (`PicturePageBorders::Pieces`), with the masks of the border pieces that the caller gives, or
//! as waves where the caller gives none and the target shows them (`WaveBorders::Waves`).

use f_office_effects::{Picture, Scene, Stencil};
use f_office_paint::{
    Group, GroupPlaces, Image, ImageColor, ImageFormat, ImageItem, InkConversion, Item, Opacity,
};
use f_office_units::{Edges, Length};

use super::dashes::{self, Direction};
use super::page_items::painted;
use crate::art_pictures::{ArtPictures, PieceKey, PieceMask};
use crate::body::PieceSide;
use crate::grid::{Device, Rounding};
use crate::params::PIECE_CORNER_DRAWINGS;
use crate::props::{DashStyle, PieceStyle};

/// A side at an end of a side of pieces, in device dots.
#[derive(Clone, Copy)]
struct End {
    /// The side's outer edge, across the side of pieces.
    outer: i64,
    /// The side's width.
    width: i64,
    /// Whether the side is of the same style and band as the side of pieces.
    same: bool,
}

/// A side of pieces with the sides at its ends.
struct PieceRun {
    /// The side.
    side: PieceSide,
    /// The side's band across it and the length of its full pieces, in device dots.
    band_and_tile: (i64, i64),
    /// Whether the side runs across the page, as the top and the bottom sides do.
    across: bool,
    /// The side's outer edge in device dots, and whether its band lies after it in x or y, as
    /// for the top and the left sides.
    outer: (i64, bool),
    /// The sides at its start and at its end, along x or y.
    ends: (End, End),
    /// Whether the side owns the corner square at its start and at its end, where it meets a
    /// side of the same style and band.
    owns: (bool, bool),
}

/// One piece of a side: its start along the side and its length, in device dots.
type Piece = (i64, i64);

/// Adds to `items` the pieces of the sides of pieces of a page border, `sides`, whose box has the
/// outer edges `edges` on the device dots, with each side `width` wide, and gives the style and
/// size of each side for which `pictures` lacks the mask of a piece, which is not drawn. Where
/// two sides of the same style and band meet, a square of the band fills the corner, owned by the
/// left or the right side at the top and by the bottom side at the bottom; at another corner, a
/// side across starts at the crossing side's outer edge and ends at its inner edge, and the
/// crossing side's width is one more run of its own; a side down starts and ends at the inner
/// edges of the sides across. Each run holds full pieces from its start, the last one cut to what
/// is left, and each piece is a picture of the side's color with the mask of its key; each corner
/// square is drawn [`PIECE_CORNER_DRAWINGS`] times, one on the other. The pictures lie on the
/// device's dots, in a group whose every point the writer places ([`GroupPlaces::Points`]), as
/// Word's PDF writer moves them by its page offsets. With `waves`, a side without its masks is
/// drawn as the waves or the strokes of its style from its first piece to its last
/// ([`dashes::drawn_piece`]), as a border line of a table is. Says also whether the limit of
/// dashed items made such a side one solid line.
pub(super) fn piece_items(
    sides: &Edges<Option<PieceSide>>,
    (edges, width): (Edges<Length>, Edges<Length>),
    (device, waves): (&Device, bool),
    pictures: &ArtPictures,
    items: &mut Vec<Item>,
) -> (Vec<(PieceStyle, u32)>, bool) {
    let mut missing = Vec::new();
    let mut limited = false;
    let mut border = Vec::new();
    for run in piece_runs(sides, (edges, width), device) {
        let masks: Option<Vec<_>> = run
            .pieces()
            .into_iter()
            .map(|piece| Some((piece, pictures.piece_mask(&run.key(piece))?)))
            .collect();
        if let Some(masks) = masks {
            border.extend(
                masks
                    .into_iter()
                    .map(|(piece, mask)| run.item(piece, mask, device)),
            );
        } else if waves {
            let held = items.iter().map(painted).sum();
            if let Some((item, whole)) = run.waves(device, held) {
                items.push(item);
                limited |= whole;
            }
        } else {
            let key = (run.side.style, run.side.size);
            if !missing.contains(&key) {
                missing.push(key);
            }
        }
    }
    if !border.is_empty() {
        items.push(Item::Group(Group {
            items: border,
            clip: None,
            places: GroupPlaces::Points,
            opacity: f_office_paint::Opacity::FULL,
        }));
    }
    (missing, limited)
}

/// A side's style with its band and full piece in device dots.
type Band = (PieceStyle, (i64, i64));

/// The runs of the sides of pieces of a page border, `sides`, whose box has the outer edges
/// `edges`, with each side `width` wide.
fn piece_runs(
    sides: &Edges<Option<PieceSide>>,
    (edges, width): (Edges<Length>, Edges<Length>),
    device: &Device,
) -> Vec<PieceRun> {
    let dots = |length: Length| device.count(length, Rounding::HalfUp);
    let bands =
        sides.map(|side| side.map(|side| (side.style, side.style.band_and_tile(side.size))));
    let end = |this: Option<PieceSide>, (other, outer, wide): (Option<Band>, Length, Length)| End {
        outer: dots(outer),
        width: dots(wide),
        same: other.is_some()
            && this.map(|side| (side.style, side.style.band_and_tile(side.size))) == other,
    };
    let top_ends = |side| {
        (
            end(side, (bands.left, edges.left, width.left)),
            end(side, (bands.right, edges.right, width.right)),
        )
    };
    let side_ends = |side| {
        (
            end(side, (bands.top, edges.top, width.top)),
            end(side, (bands.bottom, edges.bottom, width.bottom)),
        )
    };
    [
        (
            sides.top,
            true,
            (edges.top, true),
            top_ends(sides.top),
            (false, false),
        ),
        (
            sides.left,
            false,
            (edges.left, true),
            side_ends(sides.left),
            (true, false),
        ),
        (
            sides.bottom,
            true,
            (edges.bottom, false),
            top_ends(sides.bottom),
            (true, true),
        ),
        (
            sides.right,
            false,
            (edges.right, false),
            side_ends(sides.right),
            (true, false),
        ),
    ]
    .into_iter()
    .filter_map(|(side, across, (outer, after), ends, owns)| {
        let side = side?;
        Some(PieceRun {
            side,
            band_and_tile: side.style.band_and_tile(side.size),
            across,
            outer: (dots(outer), after),
            ends,
            owns,
        })
    })
    .collect()
}

impl PieceRun {
    /// The side's pieces: the corner squares that it owns, each [`PIECE_CORNER_DRAWINGS`] times, the
    /// full and the cut pieces of its run from its start, and for a side across the pieces over
    /// the width of a crossing side of another style at its end.
    fn pieces(&self) -> Vec<Piece> {
        let (band, tile) = self.band_and_tile;
        let (start, end) = self.ends;
        let mut out = Vec::new();
        let run_start = if start.same {
            if self.owns.0 {
                out.extend([(start.outer, band); PIECE_CORNER_DRAWINGS]);
            }
            start.outer + band
        } else if self.across {
            start.outer
        } else {
            start.outer + start.width
        };
        let run_end = if end.same {
            end.outer - band
        } else {
            end.outer - end.width
        };
        if end.same && self.owns.1 {
            out.extend([(run_end, band); PIECE_CORNER_DRAWINGS]);
        }
        out.extend(tiles((run_start, run_end), tile));
        if !end.same && self.across {
            out.extend(tiles((run_end, end.outer), tile));
        }
        out
    }

    /// The key of the mask of `piece`.
    fn key(&self, (start, length): Piece) -> PieceKey {
        let (band, tile) = self.band_and_tile;
        PieceKey {
            style: self.side.style,
            band,
            across: self.across,
            start: start.rem_euclid(tile),
            length,
        }
    }

    /// The side as the waves or the strokes of its style, in one band from its first piece to the
    /// end of its last, on a page that holds `held` items before it, and whether the limit of
    /// dashed items made it one solid line. `None` for a side without a piece.
    fn waves(&self, device: &Device, held: usize) -> Option<(Item, bool)> {
        let pieces = self.pieces();
        let start = pieces.iter().map(|&(at, _)| at).min()?;
        let end = pieces.iter().map(|&(at, length)| at + length).max()?;
        let near = self.near_edge();
        let far = near + self.band_and_tile.0;
        let (direction, [left, top, right, bottom]) = if self.across {
            (Direction::Across, [start, near, end, far])
        } else {
            (Direction::Down, [near, start, far, end])
        };
        let band = Edges {
            left: device.dots(left),
            top: device.dots(top),
            right: device.dots(right),
            bottom: device.dots(bottom),
        };
        let line = (
            Some(DashStyle::Pieces(self.side.style)),
            self.side.color.drawn(),
        );
        Some(dashes::drawn_piece(band, line, direction, held))
    }

    /// The top or the left edge of the side's band, in device dots.
    fn near_edge(&self) -> i64 {
        match self.outer {
            (outer, true) => outer,
            (outer, false) => outer - self.band_and_tile.0,
        }
    }

    /// The picture of `piece` with the mask `mask`, in its box on the device.
    fn item(&self, (start, length): Piece, mask: &PieceMask, device: &Device) -> Item {
        let (band, _) = self.band_and_tile;
        let cross = self.near_edge();
        let (x, y, width, height) = if self.across {
            (start, cross, length, band)
        } else {
            (cross, start, band, length)
        };
        let (columns, rows) = mask.size();
        let color = self.side.color.drawn();
        let picture = Picture {
            width: columns,
            height: rows,
            scene: Scene::Stencil(Stencil::new([color.r, color.g, color.b], mask.inked())),
        };
        Item::Image(ImageItem {
            x: device.dots(x),
            y: device.dots(y),
            width: device.dots(width),
            height: device.dots(height),
            clip: None,
            turn: None,
            image: Image {
                format: ImageFormat::EffectPicture,
                data: picture.encode().into(),
                opacity: Opacity::FULL,
                color: ImageColor::Original,
                inks: InkConversion::EmbeddedProfile,
            },
        })
    }
}

/// The pieces of the run from `start` to `end`: full pieces of `tile` from its start, the last
/// one cut to what is left.
fn tiles((start, end): (i64, i64), tile: i64) -> impl Iterator<Item = Piece> {
    let count = if end > start && tile > 0 {
        (end - start + tile - 1) / tile
    } else {
        0
    };
    (0..count).map(move |index| {
        let at = start + index * tile;
        (at, tile.min(end - at))
    })
}

#[cfg(test)]
mod tests;
