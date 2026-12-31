//! The least squares behind a chart's trendlines, in `f64`, the arithmetic in which the target
//! itself computes them. Their results go back to decimals before they become places.

#![expect(
    clippy::float_arithmetic,
    reason = "a least squares fit has no exact form in the layout's integers"
)]

/// A line of the least squares: a sum of powers of a centered and scaled x, which keeps the
/// digits of x values that lie far from 0, such as the serial days of a date axis.
#[derive(Clone, Debug)]
pub(super) struct Regression {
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
    pub(super) fn of(points: &[(f64, f64)], order: usize, intercept: Option<f64>) -> Option<Self> {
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
    pub(super) fn at(&self, x: f64) -> f64 {
        let scaled = (x - self.center) / self.scale;
        self.weights
            .iter()
            .rev()
            .fold(0.0, |sum, weight| sum * scaled + weight)
    }

    /// The terms of the line's equation, each a power of x with its factor, from the highest:
    /// without those that are only the rounding of the others beside `points`, and with 1 for a
    /// factor that is 1 but for its rounding.
    pub(super) fn terms(&self, points: &[(f64, f64)]) -> Vec<(usize, f64)> {
        let largest = |side: fn(&(f64, f64)) -> f64| points.iter().map(side).fold(0.0, f64::max);
        let (most_x, most_y) = (largest(|p| p.0.abs()), largest(|p| p.1.abs()));
        let mut terms: Vec<(usize, f64)> = self.factors().into_iter().enumerate().collect();
        terms.retain(|&(power, factor)| {
            factor.abs() * power_of(most_x, power) > most_y * ROUNDING_PART
        });
        for (_, factor) in &mut terms {
            if (factor.abs() - 1.0).abs() <= ROUNDING_PART {
                *factor = factor.signum();
            }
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
