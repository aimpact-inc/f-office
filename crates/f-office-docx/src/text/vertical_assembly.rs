//! The glyph assembly that a growing delimiter of an equation draws when no vertical variant of
//! its glyph reaches the least height of its content: the parts of the glyph's assembly in the
//! math font's `MATH` table, stacked from the bottom with the fewest repeats of its extenders
//! that reach that height, and placed with the middle of their ink on the math axis.

use f_office_fonts::AssemblyPart;
use f_office_units::Length;

use super::{Face, Glyph, MathRoom, Shaper, SpaceKind};
use crate::params;

/// The parts of a vertical glyph assembly from the bottom, each with the distance of its origin
/// above the first part's origin in font units times `scale`, so that overlaps that the joins
/// share stay exact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stack {
    /// Each part's glyph and the distance of its origin above the first part's origin.
    pub(super) parts: Vec<(u32, i64)>,
    /// The number of steps of one font unit in the distances.
    pub(super) scale: i64,
}

/// Stacks the vertical glyph assembly `parts`, from the bottom, for `least` font units. Each
/// extender repeats the fewest times whose longest length, every join overlapping by
/// `min_overlap`, reaches `least`, and an assembly with parts that are not extenders may leave its
/// extenders out. Each join overlaps by the smaller of its two connector lengths less one amount
/// that all joins share, and never by less than `min_overlap`, so that the stack is `least` long,
/// held between its shortest length (each join at its full overlap) and its longest. Returns none
/// for no parts, or when no number of repeats up to `params::MATH_ASSEMBLY_REPEATS` reaches
/// `least`.
pub(super) fn stacked(parts: &[AssemblyPart], least: i32, min_overlap: i32) -> Option<Stack> {
    let first = usize::from(parts.iter().all(|part| part.extender));
    let least = i64::from(least);
    let min = i64::from(min_overlap);
    (first..=params::MATH_ASSEMBLY_REPEATS).find_map(|repeat| {
        let chain: Vec<AssemblyPart> = parts
            .iter()
            .flat_map(|part| std::iter::repeat_n(*part, if part.extender { repeat } else { 1 }))
            .collect();
        let full: i64 = chain.iter().map(|part| i64::from(part.full_advance)).sum();
        let joins: Vec<i64> = chain
            .windows(2)
            .filter_map(|pair| match pair {
                [below, above] => Some(i64::from(
                    below.end_connector_length.min(above.start_connector_length),
                )),
                _ => None,
            })
            .collect();
        let count = i64::try_from(joins.len()).ok()?;
        let longest = full - min * count;
        if chain.is_empty() || longest < least {
            return None;
        }
        let shortest = full - joins.iter().map(|&join| join.max(min)).sum::<i64>();
        let length = least.clamp(shortest.min(longest), longest);
        let (overlaps, scale) = shared_overlaps(&joins, full - length, min);
        let mut at = 0;
        let mut placed = Vec::with_capacity(chain.len());
        for (k, part) in chain.iter().enumerate() {
            placed.push((part.glyph, at));
            at += i64::from(part.full_advance) * scale - overlaps.get(k).copied().unwrap_or(0);
        }
        Some(Stack {
            parts: placed,
            scale,
        })
    })
}

/// The overlap of each join whose full overlap is `joins`, from the bottom, when the overlaps
/// add up to `total`: each join's full overlap less one amount that the joins share, and no less
/// than `min`. Returns the overlaps in font units times the returned scale.
fn shared_overlaps(joins: &[i64], total: i64, min: i64) -> (Vec<i64>, i64) {
    // The joins that still overlap by more than `min` after the shared cut; the cut grows as
    // joins drop to `min`, so the set only shrinks.
    let mut active: Vec<bool> = joins.iter().map(|&join| join > min).collect();
    loop {
        let sharing = i64::try_from(active.iter().filter(|&&a| a).count()).unwrap_or(0);
        if sharing == 0 {
            return (vec![min; joins.len()], 1);
        }
        let fixed = i64::try_from(joins.len()).unwrap_or(0) - sharing;
        let kept: i64 = joins
            .iter()
            .zip(&active)
            .filter(|&(_, &a)| a)
            .map(|(&join, _)| join)
            .sum();
        // The shared cut, times `sharing`.
        let cut = kept + min * fixed - total;
        let next: Vec<bool> = joins
            .iter()
            .map(|&join| join * sharing - cut > min * sharing)
            .collect();
        if next == active {
            let overlaps = joins
                .iter()
                .zip(&active)
                .map(|(&join, &a)| {
                    if a {
                        join * sharing - cut
                    } else {
                        min * sharing
                    }
                })
                .collect();
            return (overlaps, sharing);
        }
        active = next;
    }
}

impl Shaper<'_> {
    /// Draws `glyph`, of the face `f`, as the parts of `stack`: the glyph itself draws the first
    /// part, and the other parts, returned from the bottom, stand at the glyph's place, each
    /// with the text of a space so that the character's text stays one character. The middle of
    /// the stack's ink stands on the math axis, each part's origin on a whole dot, and each
    /// part takes the room of its ink, with `leading` above it.
    pub(super) fn draw_assembly(
        &mut self,
        glyph: &mut Glyph,
        f: Face,
        stack: &Stack,
        leading: Length,
    ) -> Vec<Glyph> {
        let em = i64::from(f.metrics.units_per_em.max(1));
        let scale = stack.scale.max(1);
        let ink = stack.parts.iter().filter_map(|&(id, at)| {
            let (low, high) = self.font_ink(f.font, id)?;
            Some((at + i64::from(low) * scale, at + i64::from(high) * scale))
        });
        let (low, high) = ink.fold((i64::MAX, i64::MIN), |(low, high), (l, h)| {
            (low.min(l), high.max(h))
        });
        let middle = if low <= high {
            (f.size * (low + high)).div_round(2 * em * scale)
        } else {
            Length::ZERO
        };
        let (axis, axis_em) = params::MATH_AXIS_HEIGHT;
        let by = (f.size * axis).div_round(axis_em) - middle;
        let original = *glyph;
        let mut parts = Vec::with_capacity(stack.parts.len().saturating_sub(1));
        for (k, &(id, at)) in stack.parts.iter().enumerate() {
            let mut drawn = f;
            drawn.rise = self
                .settings
                .dot
                .snap(f.rise + by + (f.size * at).div_round(em * scale));
            drawn.raised = drawn.rise;
            drawn.math.room = MathRoom::Ink { leading };
            drawn.math.shift_rest = Length::ZERO;
            if k == 0 {
                self.draw_variant(glyph, (f, drawn), id);
            } else {
                let mut part = original;
                part.ch = ' ';
                part.space = SpaceKind::Assembly;
                self.draw_variant(&mut part, (f, drawn), id);
                parts.push(part);
            }
        }
        parts
    }
}

/// The vertical glyph construction of the parentheses of the fake math fonts of the tests: a
/// bottom 8100 and a top 8102, each 1200 units long with connectors of 400, around the extender
/// 8101, 1000 long with connectors of 900, which overlap by at least 100.
#[cfg(test)]
pub(crate) fn fake_parentheses() -> f_office_fonts::GlyphConstruction {
    let part = |glyph, full_advance, (start, end), extender| AssemblyPart {
        glyph,
        start_connector_length: start,
        end_connector_length: end,
        full_advance,
        extender,
    };
    let mut construction = f_office_fonts::GlyphConstruction::default();
    construction.assembly = vec![
        part(8100, 1200, (0, 400), false),
        part(8101, 1000, (900, 900), true),
        part(8102, 1200, (400, 0), false),
    ];
    construction.min_connector_overlap = 100;
    construction
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part of `advance` font units whose connectors are `start` and `end` long.
    const fn part(
        glyph: u32,
        advance: i32,
        (start, end): (i32, i32),
        extender: bool,
    ) -> AssemblyPart {
        AssemblyPart {
            glyph,
            start_connector_length: start,
            end_connector_length: end,
            full_advance: advance,
            extender,
        }
    }

    /// Cambria Math's bracket: a bottom, an extender and a top.
    const BRACKET: [AssemblyPart; 3] = [
        part(1, 2478, (0, 2300), false),
        part(2, 2501, (2500, 2500), true),
        part(3, 2478, (2300, 0), false),
    ];

    /// The stack of the glyphs and places `parts`, in font units times `scale`.
    fn stack(parts: &[(u32, i64)], scale: i64) -> Option<Stack> {
        Some(Stack {
            parts: parts.to_vec(),
            scale,
        })
    }

    #[test]
    fn stacks_the_fewest_repeats_whose_longest_length_reaches_the_height() {
        // The bottom and the top alone reach 2478 * 2 - 200 = 4756 at the least overlap of
        // 200, and overlap by 356 for 4600.
        assert_eq!(stacked(&BRACKET, 4600, 200), stack(&[(1, 0), (3, 2122)], 1));
        // One extender reaches 7457 - 400 = 7057; each join overlaps by 228.5 for 7000.
        assert_eq!(
            stacked(&BRACKET, 7000, 200),
            stack(&[(1, 0), (2, 4499), (3, 9044)], 2)
        );
        let glyphs = stacked(&BRACKET, 7100, 200).map(|s| s.parts.iter().map(|p| p.0).collect());
        assert_eq!(glyphs, Some(vec![1, 2, 2, 3]));
    }

    #[test]
    fn shares_one_cut_among_the_joins_down_to_the_least_overlap() {
        // Two extenders: joins of 2300, 2500 and 2300 over 9958 units. For 9000 they overlap
        // by 958 in all, each by its full overlap less (7100 - 958) / 3.
        assert_eq!(
            stacked(&BRACKET, 9000, 200),
            stack(&[(1, 0), (2, 6676), (2, 12821), (3, 19566)], 3)
        );
        // For 9300 the joins of 2300 reach the least overlap, and the join of 2500 takes the
        // rest of the 658.
        assert_eq!(
            stacked(&BRACKET, 9300, 200),
            stack(&[(1, 0), (2, 2278), (2, 4521), (3, 6822)], 1)
        );
        // The longest length overlaps every join by 200.
        assert_eq!(
            stacked(&BRACKET, 9358, 200),
            stack(&[(1, 0), (2, 2278), (2, 4579), (3, 6880)], 1)
        );
    }

    #[test]
    fn holds_a_short_height_at_the_shortest_length() {
        // The bottom and the top at their full overlap of 2300 are 2656 long.
        assert_eq!(stacked(&BRACKET, 1000, 200), stack(&[(1, 0), (3, 178)], 1));
    }

    #[test]
    fn repeats_an_assembly_of_extenders_at_least_once() {
        let bar = [part(7, 8756, (8500, 8500), true)];
        assert_eq!(stacked(&bar, 100, 200), stack(&[(7, 0)], 1));
        assert_eq!(stacked(&bar, 9000, 200), stack(&[(7, 0), (7, 256)], 1));
        assert_eq!(stacked(&[], 100, 200), None);
    }
}
