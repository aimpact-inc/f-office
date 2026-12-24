//! The waves of an underline of `wave`, `wavyHeavy` or `wavyDouble`, on a target that draws them
//! (`UnderlineForms::ByKind`). The wave is fixed to the page across, as if it started with a crest
//! at the page's left edge, so that the runs, the spaces and the tabs of a line show one wave that
//! runs on.

use f_office_paint::{
    FillRule, Group, GroupClip, GroupPlaces, Item, PathCommand, PathItem, Point, Rgb,
};
use f_office_units::{Length, div_round};

use super::rules::UnderlineBand;
use crate::grid::{Device, Rounding};
use crate::params;
use crate::props::Underline;

/// The waves of an underline of `kind`, one of the three wave kinds, of a run, from its single
/// underline `single`, `p` below the baseline and `s` thick, in whole dots. They lie in the upper
/// half of a box less the thickness of a thin wave, and the two of `wavyDouble` each in half of
/// what they leave less that thickness, one at its top and one at its bottom, and at least a dot
/// high. The box is:
///
/// - for a Latin face, that of a double underline ([`double_box`]), its bottom no lower than the
///   face's `pixel_descent` and its top moved up with it, though not over the baseline;
/// - for a face made for East Asian text (`east_asian`), from the single line's top down three
///   times a twentieth of `size` in whole twips, and at least three times `s`.
pub(super) fn wave_band(
    device: &Device,
    (kind, size, east_asian): (Underline, Length, bool),
    single: UnderlineBand,
    pixel_descent: impl FnOnce() -> Option<i64>,
) -> UnderlineBand {
    let in_dots = |length: Length| device.count(length, Rounding::TowardZero);
    let (below, thick) = (in_dots(-single.above), in_dots(single.thickness));
    let (top, bottom) = if east_asian {
        let twip = Length::UNITS_PER_TWIP;
        let twips = div_round(size.units(), params::EAST_ASIAN_UNDERLINE_SIZE_PARTS * twip);
        let lines = device.count(Length::from_units(twips * twip * 3), Rounding::HalfUp);
        (below, below + lines.max(thick * 3))
    } else {
        let gap = in_dots(device.snap(params::UNDERLINE_DOUBLE_GAP));
        let (top, each, bottom) = double_box((below, thick), gap);
        match pixel_descent() {
            Some(descent) if descent < bottom => {
                (top.min((descent - 2 * each - gap).max(0)), descent)
            }
            _ => (top, bottom),
        }
    };
    let thin = in_dots(device.snap(params::UNDERLINE_WAVE_PEN));
    let half = |height: i64| (height - thin).div_euclid(2).max(1);
    let height = half(bottom - top);
    let (each, apart) = match kind {
        Underline::WavyDouble => (half(height), (height - 2 * half(height)).max(0)),
        _ => (height, 0),
    };
    UnderlineBand {
        above: -device.dots(top),
        thickness: device.dots(each),
        apart: device.dots(apart),
    }
}

/// The box of a double underline of a run whose single underline is `below` the baseline and
/// `thick`, in whole dots: its top below the baseline, `ceil(below / 2)`, how thick each of its
/// lines is, `ceil(thick / 2)`, and its bottom, that of the single line, or lower where the lines
/// would lie closer than `gap`.
pub(super) fn double_box((below, thick): (i64, i64), gap: i64) -> (i64, i64, i64) {
    let top = below - below.div_euclid(2);
    let each = thick - thick.div_euclid(2);
    (top, each, (below + thick).max(top + 2 * each + gap))
}

/// The waves of an underline of `kind`, one of the three wave kinds, and `color` over `span` on
/// `baseline`, as high and as far apart as `band` says ([`wave_band`]), cut to the places `seen`
/// across. `None` for a span without a dot there.
pub(super) fn wave_line(
    device: &Device,
    (kind, color): (Underline, Rgb),
    band: UnderlineBand,
    (span, seen): ((Length, Length), (Length, Length)),
    baseline: Length,
) -> Option<Item> {
    let in_dots = |length: Length| device.count(length, Rounding::HalfUp);
    let (left, right) = (in_dots(span.0.max(seen.0)), in_dots(span.1.min(seen.1)));
    if right <= left {
        return None;
    }
    let (top, height) = (in_dots(-band.above), in_dots(band.thickness));
    let lower = top + height + in_dots(band.apart);
    let (tops, pen) = match kind {
        Underline::WavyDouble => (vec![top, lower], params::UNDERLINE_WAVE_PEN),
        Underline::WavyHeavy => (vec![top], params::UNDERLINE_WAVE_HEAVY_PEN),
        _ => (vec![top], params::UNDERLINE_WAVE_PEN),
    };
    let mut commands = Vec::new();
    for &top in &tops {
        let bends = bends(device, (left, right), (top, height));
        let at = |(x, y): (i64, i64)| Point {
            x: device.dots(x),
            y: baseline + device.dots(y),
        };
        let bends: Vec<Point> = bends.into_iter().map(at).collect();
        commands.extend(ribbon(&bends, pen.div_round(2)));
    }
    let path = PathItem {
        commands,
        color,
        fill_rule: FillRule::NonZero,
    };
    // Room for the line's thickness around its ends and its bends.
    let clip = GroupClip::rect(
        device.dots(left) - pen,
        baseline + device.dots(top) - pen,
        device.dots(right - left) + pen * 2,
        device.dots(tops.last().map_or(0, |last| last - top) + height) + pen * 2,
    );
    Some(Item::Group(Group {
        places: GroupPlaces::Points,
        ..Group::of_page(vec![Item::Path(path)], clip)
    }))
}

/// The points in whole dots of a wave from `left` to `right`, its crests at `top` and its troughs
/// `height` below: the start, each crest and trough between, and the end. A crest lies at each
/// whole number of waves from the page's left edge and a trough in the middle between two; the
/// start and the end lie on the straight line between the two around them, on the nearest dot, a
/// half down the page.
fn bends(device: &Device, (left, right): (i64, i64), (top, height): (i64, i64)) -> Vec<(i64, i64)> {
    let step = device
        .count(params::UNDERLINE_WAVE_STEP, Rounding::HalfUp)
        .max(1);
    let y = |x: i64| {
        let into = x.rem_euclid(2 * step);
        let from_crest = into.min(2 * step - into);
        top + div_round(height * from_crest, step)
    };
    let first = (left.div_euclid(step) + 1) * step;
    let inner = (first..right).step_by(usize::try_from(step).unwrap_or(1));
    std::iter::once(left)
        .chain(inner)
        .chain(std::iter::once(right))
        .map(|x| (x, y(x)))
        .collect()
}

/// The outline of a line `half` thick on each side of the smooth curve through `bends`, along its
/// upper edge and back along its lower one, with flat ends. Between two bends the curve is cubic,
/// its control points a quarter of the way from the bend before to the bend after each away from
/// it, and so is each edge.
fn ribbon(bends: &[Point], half: Length) -> Vec<PathCommand> {
    let edge = |side: Length| -> Vec<[Point; 3]> {
        let pairs = bends.windows(2).enumerate();
        pairs
            .filter_map(|(index, pair)| {
                let [a, b] = *pair else { return None };
                let (out, into) = (slope(bends, index), slope(bends, index + 1));
                let lean = lean((b.x - a.x, b.y - a.y), side);
                let (start, end) = (beside(a, out, side), beside(b, into, side));
                Some([
                    moved(start, (out.0 + lean, out.1)),
                    moved(end, (lean - into.0, -into.1)),
                    end,
                ])
            })
            .collect()
    };
    let (Some(&first), Some(&last)) = (bends.first(), bends.last()) else {
        return Vec::new();
    };
    let start = |side: Length| beside(first, slope(bends, 0), side);
    let mut commands = vec![PathCommand::MoveTo(start(-half))];
    commands.extend(
        edge(-half)
            .into_iter()
            .map(|[c, d, to]| PathCommand::CubicTo(c, d, to)),
    );
    commands.push(PathCommand::LineTo(beside(
        last,
        slope(bends, bends.len() - 1),
        half,
    )));
    let lower = edge(half);
    for (index, &[c, d, _]) in lower.iter().enumerate().rev() {
        let before = index.checked_sub(1).and_then(|i| lower.get(i));
        let to = before.map_or_else(|| start(half), |&[_, _, end]| end);
        commands.push(PathCommand::CubicTo(d, c, to));
    }
    commands.push(PathCommand::Close);
    commands
}

/// A quarter of the way from the bend before the one at `index` of `bends` to the bend after it:
/// how far a control point of the curve lies from the bend.
fn slope(bends: &[Point], index: usize) -> (Length, Length) {
    let before = bends.get(index.saturating_sub(1)).or(bends.first());
    let after = bends.get(index + 1).or(bends.last());
    let (before, after) = (
        before.copied().unwrap_or_default(),
        after.copied().unwrap_or_default(),
    );
    (
        (after.x - before.x).div_round(4),
        (after.y - before.y).div_round(4),
    )
}

/// The point `by` away from `point`.
fn moved(point: Point, by: (Length, Length)) -> Point {
    Point {
        x: point.x + by.0,
        y: point.y + by.1,
    }
}

/// The point `side` below `point`, or above it where negative, square to the direction `along`.
fn beside(point: Point, along: (Length, Length), side: Length) -> Point {
    let share = |d: Length| scaled(side, d, hypotenuse(along.0, along.1));
    moved(point, (-share(along.1), share(along.0)))
}

/// How far both control points of the edge `side` below a piece of the curve that goes `(dx, dy)`
/// lie forward of the curve's own, so that the edge lies `side` from the middle of the piece too.
/// The middle is `2 dy / dx` steep.
fn lean((dx, dy): (Length, Length), side: Length) -> Length {
    let excess = (hypotenuse(dx, dy * 2) - dx) * 2;
    let most = Length::from_units(dx.units().abs() / 2);
    (-scaled(side, excess, dy * 3)).clamp(-most, most)
}

/// The length of the straight line that goes `x` across and `y` down.
fn hypotenuse(x: Length, y: Length) -> Length {
    let square = |length: Length| i128::from(length.units()) * i128::from(length.units());
    let root = (square(x) + square(y)).isqrt();
    Length::from_units(i64::try_from(root).unwrap_or(i64::MAX))
}

/// `length` times `part` over `whole`, toward zero, and zero for no `whole`.
fn scaled(length: Length, part: Length, whole: Length) -> Length {
    let product = i128::from(length.units()) * i128::from(part.units());
    let share = product.checked_div(i128::from(whole.units())).unwrap_or(0);
    Length::from_units(i64::try_from(share).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::{UnderlineBand, bends, wave_band, wave_line};
    use crate::grid::Device;
    use crate::props::Underline;
    use f_office_paint::{Item, PathCommand, Point, Rgb};
    use f_office_units::Length;

    /// A device of 600 dots per inch, whose dot is 0.12 pt.
    fn device() -> Device {
        Device::per_inch(600).unwrap()
    }

    #[test]
    fn puts_the_waves_in_the_upper_half_of_the_double_underlines_box() {
        use Underline::{Wave, WavyDouble, WavyHeavy};
        let dots = |count| device().dots(count);
        // As Word 16 for Windows draws them in Times New Roman, whose pixel descent at 6 pt is 12,
        // and in SimSun: (kind, size in points, East Asian, single line's place and thickness,
        // pixel descent), then the waves' top, their height and the room between two.
        let cases = [
            ((Wave, 12, false, (11, 5), 24), (6, 6, 0)),
            ((WavyHeavy, 12, false, (11, 5), 24), (6, 6, 0)),
            ((WavyDouble, 12, false, (11, 5), 24), (6, 2, 2)),
            ((WavyDouble, 24, false, (22, 10), 47), (11, 3, 3)),
            // The face's descent ends the box, and its top moves up with the bottom.
            ((Wave, 6, false, (5, 2), 12), (2, 4, 0)),
            ((WavyDouble, 6, false, (5, 2), 12), (2, 1, 2)),
            // An East Asian face's box starts at the single line's top.
            ((Wave, 12, true, (14, 5), 14), (14, 6, 0)),
            ((WavyDouble, 24, true, (24, 10), 28), (24, 6, 2)),
        ];
        for ((kind, points, east_asian, (below, thick), descent), (top, height, apart)) in cases {
            let single = UnderlineBand {
                above: -dots(below),
                thickness: dots(thick),
                apart: Length::ZERO,
            };
            let size = Length::from_points(points).unwrap();
            let waves = wave_band(&device(), (kind, size, east_asian), single, || {
                Some(descent)
            });
            let expected = UnderlineBand {
                above: -dots(top),
                thickness: dots(height),
                apart: dots(apart),
            };
            assert_eq!(waves, expected, "{kind:?} {points} {east_asian}");
        }
    }

    #[test]
    fn bends_a_wave_at_fixed_places_of_the_page() {
        // From dot 603 to 633, the crests 6 dots down and 6 dots high: a crest lies at 620, the
        // troughs at 610 and 630, and the ends on the way between two of them.
        assert_eq!(
            bends(&device(), (603, 633), (6, 6)),
            [(603, 8), (610, 12), (620, 6), (630, 12), (633, 10)]
        );
    }

    #[test]
    fn draws_each_half_wave_seen_with_a_curve_on_each_side() {
        let dots = |count| device().dots(count);
        let band = UnderlineBand {
            above: -dots(6),
            thickness: dots(6),
            apart: Length::ZERO,
        };
        // An absurdly long line, of which only the half waves up to dot 100 are seen.
        let span = (dots(50), Length::from_units(i64::MAX / 4));
        let wave = (Underline::Wave, Rgb::BLACK);
        let item = wave_line(
            &device(),
            wave,
            band,
            (span, (dots(-9), dots(100))),
            dots(0),
        );
        let Some(Item::Group(group)) = item else {
            panic!("a wave is a group");
        };
        let Item::Path(path) = &group.items[0] else {
            panic!("a wave is a path");
        };
        let curves: Vec<Point> = path
            .commands
            .iter()
            .filter_map(|command| match command {
                PathCommand::CubicTo(_, _, to) => Some(*to),
                _ => None,
            })
            .collect();
        assert_eq!(curves.len(), 2 * 5);
        // The trough at dot 70, a dot of the line's half thickness above and below its bend.
        for y in [11, 13] {
            let (x, y) = (dots(70), dots(y));
            assert!(curves.contains(&Point { x, y }), "{curves:?}");
        }
    }
}
