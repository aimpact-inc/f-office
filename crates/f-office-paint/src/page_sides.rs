//! The sides of a page that a PDF writer writes: layout gives each page's exact side, and the
//! writer writes it in whole page steps.

use f_office_units::{Length, div_round};

/// How a PDF writer writes a page's side, which layout gives exactly: as the nearest whole
/// page step, a half step up, of the exact side, or of the side in points held first in binary
/// fixed point ([`Self::with_fixed_points`]). The writer's page box takes these sides, and so
/// does its page offset, which reads the page's side in whole steps ([`crate::Writer`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct PageSides {
    /// The page step, in half-EMUs.
    step: i64,
    /// The bits of fraction of the point in which the writer holds the side first, or `None`
    /// for the exact side.
    fraction_bits: Option<u32>,
}

impl PageSides {
    /// The most bits of fraction of [`Self::with_fixed_points`]: with them a side within
    /// [`Length::FILE_LIMIT`] stays within an `i64` through every step of the rounding.
    pub const MAX_FRACTION_BITS: u32 = 16;

    /// Sides in whole steps of `step`, each the nearest step to the exact side, a half step
    /// up, or `None` when the step is not positive.
    #[must_use]
    pub const fn new(step: Length) -> Option<Self> {
        if step.units() > 0 {
            Some(Self {
                step: step.units(),
                fraction_bits: None,
            })
        } else {
            None
        }
    }

    /// The same sides, each taken from the side in points held first as the nearest
    /// `1 / 2^bits` pt, a half up, as a number in binary fixed point with `bits` bits of
    /// fraction, and that number to the nearest step, a half step up. A side that ends exactly
    /// half a step past a whole step so goes the way that the first rounding took it: at 600
    /// steps to the inch and 16 bits, a side of whole twips 0.1, 0.3 or 0.5 pt past a whole
    /// point takes the step above, and one 0.7 or 0.9 pt past takes the step below. `None`
    /// above [`Self::MAX_FRACTION_BITS`].
    #[must_use]
    pub const fn with_fixed_points(self, bits: u32) -> Option<Self> {
        if bits <= Self::MAX_FRACTION_BITS {
            Some(Self {
                fraction_bits: Some(bits),
                ..self
            })
        } else {
            None
        }
    }

    /// The page step.
    #[must_use]
    pub const fn step(self) -> Length {
        Length::from_units(self.step)
    }

    /// The side that the writer writes for a page's side of `length`. A page side that a file
    /// gives lies within [`Length::FILE_LIMIT`], since the reader bounds the page size there,
    /// and within it the rounding fits an `i64`. A length beyond it is no page that the writer
    /// writes, such as the endless page on which a layout places a story before its lines go
    /// onto the real page, and stays as it is.
    #[must_use]
    pub const fn side(self, length: Length) -> Length {
        if length.units() > Length::FILE_LIMIT || length.units() < -Length::FILE_LIMIT {
            return length;
        }
        let steps = match self.fraction_bits {
            None => div_round(length.units(), self.step),
            Some(bits) => {
                let one = 1_i64 << bits;
                let fixed = half_up(length.units() * one, Length::UNITS_PER_POINT);
                half_up(fixed * Length::UNITS_PER_POINT, self.step * one)
            }
        };
        Length::from_units(steps * self.step)
    }
}

/// `numerator / denominator` to the nearest whole number, a half up, for a positive
/// denominator, without doubling the numerator: a numerator near the largest `i64` of the
/// fixed point of a side at [`Length::FILE_LIMIT`] stays within it.
const fn half_up(numerator: i64, denominator: i64) -> i64 {
    let whole = numerator.div_euclid(denominator);
    if numerator.rem_euclid(denominator) >= denominator - numerator.rem_euclid(denominator) {
        whole + 1
    } else {
        whole
    }
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use super::PageSides;

    /// Sides in dots of 1/600 inch, from the points held in 16 bits of fraction.
    fn fixed_dots() -> PageSides {
        PageSides::new(Length::from_units(Length::UNITS_PER_INCH / 600))
            .and_then(|sides| sides.with_fixed_points(16))
            .unwrap()
    }

    /// The dots that `sides` write for a side of `twips`.
    fn dots(sides: PageSides, twips: i64) -> i64 {
        sides.side(Length::from_twips(twips).unwrap()).units() / sides.step().units()
    }

    #[test]
    fn takes_a_side_on_a_half_dot_the_way_its_points_in_fixed_point_round() {
        let fixed = fixed_dots();
        let nearest = PageSides::new(fixed.step()).unwrap();
        // 396.9 pt, 3,307.5 dots: 0.9 pt past a whole point is held a little below.
        assert_eq!(dots(fixed, 7_938), 3_307);
        assert_eq!(dots(nearest, 7_938), 3_308);
        // 595.5 pt, 4,962.5 dots: held exactly, a half up.
        assert_eq!(dots(fixed, 11_910), 4_963);
        // 842.1 pt, 7,017.5 dots: 0.1 pt is held a little above.
        assert_eq!(dots(fixed, 16_842), 7_018);
        // 1,190.7 pt, 9,922.5 dots: 0.7 pt is held a little below.
        assert_eq!(dots(fixed, 23_814), 9_922);
        assert_eq!(dots(nearest, 23_814), 9_923);
    }

    #[test]
    fn takes_every_other_side_of_whole_twips_to_the_nearest_dot() {
        let fixed = fixed_dots();
        let nearest = PageSides::new(fixed.step()).unwrap();
        for twips in (1..=31_680).filter(|twips| twips % 12 != 6) {
            assert_eq!(dots(fixed, twips), dots(nearest, twips), "{twips}");
        }
    }

    #[test]
    fn keeps_a_length_beyond_the_file_limit_as_it_is() {
        let fixed = fixed_dots();
        let endless = Length::from_units(i64::MAX / 4);
        assert_eq!(fixed.side(endless), endless);
        assert_eq!(PageSides::new(fixed.step()).unwrap().side(endless), endless);
        let largest = Length::from_units(i64::MAX);
        assert_eq!(fixed.side(largest), largest);
        // The file limit itself is a side that a file can give, and it takes its whole steps.
        let limit = fixed.side(Length::from_units(Length::FILE_LIMIT));
        assert_eq!(limit.units() % fixed.step().units(), 0);
    }

    #[test]
    fn refuses_more_fraction_bits_than_fit_and_a_step_that_is_not_positive() {
        let sides = fixed_dots();
        assert!(
            sides
                .with_fixed_points(PageSides::MAX_FRACTION_BITS)
                .is_some()
        );
        assert!(
            sides
                .with_fixed_points(PageSides::MAX_FRACTION_BITS + 1)
                .is_none()
        );
        assert!(PageSides::new(Length::ZERO).is_none());
    }
}
