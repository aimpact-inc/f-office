//! The least squares behind a chart's trendlines, in `f64`, the arithmetic in which the target
//! itself computes them. Their results go back to decimals before they become places.

#![expect(
    clippy::float_arithmetic,
    reason = "a least squares fit has no exact form in the layout's integers"
)]

/// What a trendline's line is of x.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Curve {
    /// A polynomial of this power.
    Polynomial(usize),
    /// A factor times e to the power of a multiple of x.
    Exponential,
    /// A multiple of the logarithm of x and a constant.
    Logarithmic,
    /// A factor times a power of x.
    Power,
}

impl Curve {
    /// Whether the least squares count the logarithms of the x values.
    const fn of_log_x(self) -> bool {
        matches!(self, Self::Logarithmic | Self::Power)
    }

    /// Whether the least squares count the logarithms of the values.
    const fn of_log_y(self) -> bool {
        matches!(self, Self::Exponential | Self::Power)
    }
}

/// The line of a trendline: a [`Curve`] by the least squares of what it makes straight.
#[derive(Clone, Debug)]
pub(super) struct Fit {
    curve: Curve,
    /// The line through the points as the curve counts them.
    line: Regression,
    /// The points as the curve counts them.
    points: Vec<(f64, f64)>,
}

impl Fit {
    /// The curve `curve` nearest to `points`, with the constant or the factor `intercept` when it
    /// is given ([`Regression::of`]). `None` when the points leave no line, or when one of them
    /// has no logarithm that the curve needs.
    pub(super) fn of(points: &[(f64, f64)], curve: Curve, intercept: Option<f64>) -> Option<Self> {
        let logarithm = |value: f64, needed: bool| {
            let given = !needed || value > 0.0;
            given.then(|| if needed { value.ln() } else { value })
        };
        let points: Vec<(f64, f64)> = points
            .iter()
            .map(|&(x, y)| {
                Some((
                    logarithm(x, curve.of_log_x())?,
                    logarithm(y, curve.of_log_y())?,
                ))
            })
            .collect::<Option<_>>()?;
        let intercept = match intercept {
            Some(value) => Some(logarithm(value, curve.of_log_y())?),
            None => None,
        };
        let order = match curve {
            Curve::Polynomial(order) => order,
            Curve::Exponential | Curve::Logarithmic | Curve::Power => 1,
        };
        Some(Self {
            curve,
            line: Regression::of(&points, order, intercept)?,
            points,
        })
    }

    /// The value of the curve at `x`.
    pub(super) fn at(&self, x: f64) -> f64 {
        let value = self.line.at(if self.curve.of_log_x() { x.ln() } else { x });
        if self.curve.of_log_y() {
            value.exp()
        } else {
            value
        }
    }

    /// Whether the target draws the curve between the x values `ends`: always a polynomial, and
    /// another curve when its points do not all have one value, and when its factor and what it
    /// multiplies are numbers of double precision above 0, which the exponential curve over the
    /// serial days of a date axis leaves.
    pub(super) fn is_drawn(&self, ends: [f64; 2]) -> bool {
        if let Curve::Polynomial(_) = self.curve {
            return true;
        }
        let first = self.points.first().map(|&(_, y)| y);
        if self.points.iter().all(|&(_, y)| Some(y) == first) {
            return false;
        }
        let (factor, power) = self.factor_and_power();
        let grown = |x: f64| (power * if self.curve.of_log_x() { x.ln() } else { x }).exp();
        !self.curve.of_log_y() || (factor.is_normal() && ends.iter().all(|&x| grown(x).is_finite()))
    }

    /// The points of the curve at the ends of `pieces` equal steps from the first x value of
    /// `ends` to the last.
    pub(super) fn samples(&self, [first, last]: [f64; 2], pieces: u32) -> Vec<(f64, f64)> {
        (0..=pieces)
            .map(|step| {
                let x = if step == pieces {
                    last
                } else {
                    first + (last - first) * f64::from(step) / f64::from(pieces)
                };
                (x, self.at(x))
            })
            .collect()
    }

    /// The curve's equation, without what is only rounding in it.
    pub(super) fn equation(&self) -> Equation {
        let terms = self.line.terms(&self.points);
        let factor_of = |power: usize| {
            let term = terms.iter().find(|term| term.0 == power);
            term.map(|&(_, factor)| factor)
        };
        match self.curve {
            Curve::Polynomial(_) => Equation::Terms(terms),
            Curve::Logarithmic => Equation::Logarithm(factor_of(1), factor_of(0)),
            Curve::Exponential | Curve::Power => {
                let (factor, power) = self.factor_and_power();
                Equation::Growth {
                    factor: unit_or(factor),
                    power: factor_of(1).map(|_| unit_or(power)),
                    of_power: self.curve == Curve::Power,
                }
            }
        }
    }

    /// The factor of an exponential curve or a power, and the multiple of x or the power of it.
    fn factor_and_power(&self) -> (f64, f64) {
        let factors = self.line.factors();
        let of = |power: usize| factors.get(power).copied().unwrap_or(0.0);
        (of(0).exp(), of(1))
    }
}

/// The equation of a trendline.
#[derive(Clone, Debug)]
pub(super) enum Equation {
    /// A sum of powers of x with their factors, from the highest.
    Terms(Vec<(usize, f64)>),
    /// A factor of the logarithm of x and a constant, each when the equation has it.
    Logarithm(Option<f64>, Option<f64>),
    /// A factor times what grows with x.
    Growth {
        /// The factor.
        factor: f64,
        /// The multiple of x to which e is raised, or the power to which x is, or `None` for a
        /// constant.
        power: Option<f64>,
        /// Whether x is raised to the power.
        of_power: bool,
    },
}

/// `value`, or 1 or -1 when it is that but for its rounding.
fn unit_or(value: f64) -> f64 {
    if (value.abs() - 1.0).abs() <= ROUNDING_PART {
        value.signum()
    } else {
        value
    }
}

/// A line of the least squares: a sum of powers of a centered and scaled x, which keeps the
/// digits of x values that lie far from 0, such as the serial days of a date axis.
#[derive(Clone, Debug)]
struct Regression {
    /// The x value that counts as 0.
    center: f64,
    /// The distance from [`Self::center`] that counts as 1.
    scale: f64,
    /// The factor of each power of the scaled x, from the power 0.
    weights: Vec<f64>,
}

impl Regression {
    /// The polynomial of the power `order` nearest to `points`, taking the value `intercept`
    /// where x is 0 when it is given. The power is at most one less than the count of different
    /// x values, or than that count with an intercept besides. `None` when the points leave no
    /// line: fewer than two, or all at one x value.
    fn of(points: &[(f64, f64)], order: usize, intercept: Option<f64>) -> Option<Self> {
        let mut places: Vec<f64> = points.iter().map(|&(x, _)| x).collect();
        places.sort_by(f64::total_cmp);
        places.dedup();
        let (low, high) = (*places.first()?, *places.last()?);
        if places.len() < 2 {
            return None;
        }
        let order = order.min(places.len() - 1);
        // A given value at x = 0 is the factor of the power 0 only of an x that is not moved.
        let (center, scale, first) = if intercept.is_some() {
            (0.0, low.abs().max(high.abs()), 1)
        } else {
            (f64::midpoint(low, high), (high - low) / 2.0, 0)
        };
        let base = intercept.unwrap_or(0.0);
        let columns = (first..=order)
            .map(|power| {
                let scaled = |&(x, _): &(f64, f64)| power_of((x - center) / scale, power);
                points.iter().map(scaled).collect()
            })
            .collect();
        let rests: Vec<f64> = points.iter().map(|&(_, y)| y - base).collect();
        let mut weights = least_squares(columns, rests)?;
        if intercept.is_some() {
            weights.insert(0, base);
        }
        Some(Self {
            center,
            scale,
            weights,
        })
    }

    /// The value of the line at `x`.
    fn at(&self, x: f64) -> f64 {
        let scaled = (x - self.center) / self.scale;
        self.weights
            .iter()
            .rev()
            .fold(0.0, |sum, weight| sum * scaled + weight)
    }

    /// The terms of the line's equation, each a power of x with its factor, from the highest:
    /// without those that are only the rounding of the others beside `points`, and with 1 for a
    /// factor that is 1 but for its rounding.
    fn terms(&self, points: &[(f64, f64)]) -> Vec<(usize, f64)> {
        let largest = |side: fn(&(f64, f64)) -> f64| points.iter().map(side).fold(0.0, f64::max);
        let (most_x, most_y) = (largest(|p| p.0.abs()), largest(|p| p.1.abs()));
        let mut terms: Vec<(usize, f64)> = self.factors().into_iter().enumerate().collect();
        terms.retain(|&(power, factor)| {
            factor.abs() * power_of(most_x, power) > most_y * ROUNDING_PART
        });
        for (_, factor) in &mut terms {
            *factor = unit_or(*factor);
        }
        terms.reverse();
        terms
    }

    /// The factor of each power of x itself, from the power 0.
    fn factors(&self) -> Vec<f64> {
        let (slope, shift) = (1.0 / self.scale, -self.center / self.scale);
        let mut factors: Vec<f64> = Vec::with_capacity(self.weights.len());
        for weight in self.weights.iter().rev() {
            // The sum so far times the scaled x, `slope` x + `shift`, and the next factor.
            let mut raised = 0.0;
            for factor in &mut factors {
                let next = *factor * slope;
                *factor = *factor * shift + raised;
                raised = next;
            }
            if !factors.is_empty() {
                factors.push(raised);
            }
            match factors.first_mut() {
                Some(constant) => *constant += weight,
                None => factors.push(*weight),
            }
        }
        factors
    }
}

/// The square of the correlation of the first with the second of each of `pairs`, which are the
/// values of the points and of the line there, or `None` when one of them is the same everywhere.
pub(super) fn correlation_squared(pairs: &[(f64, f64)]) -> Option<f64> {
    let count = f64::from(u32::try_from(pairs.len()).ok()?);
    let of = |side: fn(&(f64, f64)) -> f64| mean(&pairs.iter().map(side).collect::<Vec<_>>());
    let (first, second) = (of(|pair| pair.0)?, of(|pair| pair.1)?);
    let [across, down, both] = pairs.iter().fold([0.0; 3], |[a, b, c], &(x, y)| {
        let (x, y) = (x - first, y - second);
        [a + x * x, b + y * y, c + x * y]
    });
    let least = |mean: f64| power_of(mean * f64::EPSILON, 2) * count;
    (across > least(first) && down > least(second)).then(|| (both * both / across / down).min(1.0))
}

/// The factors of the `columns` whose sum lies nearest to `rest`, by orthogonal vectors: each
/// column less its parts along those before it, taken twice so that rounding leaves none. `None`
/// when a column is a sum of the others.
fn least_squares(columns: Vec<Vec<f64>>, mut rest: Vec<f64>) -> Option<Vec<f64>> {
    let count = columns.len();
    let mut factors = vec![0.0; count];
    // Each vector of the length 1 with its own factors of the columns.
    let mut done: Vec<(Vec<f64>, Vec<f64>)> = Vec::with_capacity(count);
    for (index, mut column) in columns.into_iter().enumerate() {
        let whole = dot(&column, &column).sqrt();
        let mut own: Vec<f64> = (0..count)
            .map(|other| if other == index { 1.0 } else { 0.0 })
            .collect();
        for _ in 0..2 {
            for (vector, parts) in &done {
                let along = dot(vector, &column);
                add(&mut column, vector, -along);
                add(&mut own, parts, -along);
            }
        }
        let length = dot(&column, &column).sqrt();
        if length <= whole * LEAST_INDEPENDENT || !length.is_finite() {
            return None;
        }
        for value in column.iter_mut().chain(&mut own) {
            *value /= length;
        }
        let along = dot(&column, &rest);
        add(&mut rest, &column, -along);
        add(&mut factors, &own, along);
        done.push((column, own));
    }
    Some(factors)
}

/// The part of the largest value below which a term of an equation is only rounding.
const ROUNDING_PART: f64 = 1e-12;

/// `points` with their values times `unit`.
pub(super) fn in_units(points: Vec<(f64, f64)>, unit: f64) -> Vec<(f64, f64)> {
    points.into_iter().map(|(x, y)| (x, y * unit)).collect()
}

/// The mean of `values`, or `None` for none.
pub(super) fn mean(values: &[f64]) -> Option<f64> {
    let count = u32::try_from(values.len())
        .ok()
        .filter(|&count| count > 0)?;
    Some(values.iter().sum::<f64>() / f64::from(count))
}

/// `value` to the power `power`, by its products alone, which are the same on every machine.
fn power_of(value: f64, power: usize) -> f64 {
    (0..power).fold(1.0, |product, _| product * value)
}

/// The part of a column's length below which what the columns before it leave of it is rounding.
const LEAST_INDEPENDENT: f64 = 1e-12;

/// The sum of the products of `a` and `b`.
fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Adds `times` × `other` to `values`.
fn add(values: &mut [f64], other: &[f64], times: f64) {
    for (value, other) in values.iter_mut().zip(other) {
        *value += times * other;
    }
}
