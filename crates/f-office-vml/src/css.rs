//! The CSS `style` of a VML shape (ECMA-376 Part 4, 14.1.2.19), and the lengths and colors of
//! VML attributes.

use f_office_paint::Rgb;
use f_office_units::scale::DEGREE;
use f_office_units::{Length, div_round_i128};

/// The properties of a `style` attribute, such as `position:absolute;width:20pt`.
#[derive(Clone, Copy, Debug)]
pub struct Style<'a> {
    text: &'a str,
}

impl<'a> Style<'a> {
    /// Reads a `style` attribute.
    #[must_use]
    pub fn new(text: &'a str) -> Self {
        Self { text }
    }

    /// The value of a property, whose name matches without regard to case.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&'a str> {
        self.text.split(';').find_map(|part| {
            let (key, value) = part.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

/// A whole number, such as the value of `z-index`.
#[must_use]
pub fn number(text: &str) -> Option<i64> {
    text.parse().ok()
}

/// A length: a number, which may be negative, with the unit `pt`, `in`, `cm`, `mm`, `pc`, `px`
/// or `emu`, where a pixel is 0.75 pt as in CSS, or without a unit, which counts in pixels. A
/// length beyond [`Length::FILE_LIMIT`] does not read, as the other readers of a file's
/// lengths refuse it.
#[must_use]
pub fn length(text: &str) -> Option<Length> {
    let text = text.trim();
    let split = text
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let milli = thousandths(number.trim())?;
    let point = Length::UNITS_PER_POINT;
    // Length units per unit.
    let per_unit = match unit.trim().to_ascii_lowercase().as_str() {
        "pt" => point,
        "in" => 72 * point,
        "cm" => 72 * point * 100 / 254,
        "mm" => 72 * point * 10 / 254,
        "pc" => 12 * point,
        "px" | "" => point * 3 / 4,
        "emu" => Length::UNITS_PER_EMU,
        _ => return None,
    };
    let units = milli.checked_mul(per_unit)?;
    let half = if units < 0 { -500 } else { 500 };
    let units = (units + half) / 1_000;
    (-Length::FILE_LIMIT..=Length::FILE_LIMIT)
        .contains(&units)
        .then(|| Length::from_units(units))
}

/// The parts of a whole in a VML fixed-point number, such as the fraction `13107f`: 65,536ths.
pub const FIXED_WHOLE: i64 = 65_536;

/// A VML fraction, such as `0.2` or the fixed-point `13107f` in [`FIXED_WHOLE`]ths, in
/// 100,000ths.
#[must_use]
pub fn fraction(text: &str) -> Option<i64> {
    let text = text.trim();
    if let Some(fixed) = text.strip_suffix('f') {
        return fixed
            .trim()
            .parse::<i64>()
            .ok()
            .and_then(|v| v.checked_mul(100_000))
            .map(|v| v / FIXED_WHOLE);
    }
    thousandths(text).and_then(|milli| milli.checked_mul(100))
}

/// A VML fraction in [`FIXED_WHOLE`]ths, the unit of its fixed-point form: the fixed-point
/// `13107f` as it stands, and a decimal such as `0.2` to the nearest 65,536th after its
/// thousandths.
#[must_use]
pub fn fixed_fraction(text: &str) -> Option<i64> {
    let text = text.trim();
    if let Some(fixed) = text.strip_suffix('f') {
        return fixed.trim().parse::<i64>().ok();
    }
    let milli = thousandths(text)?;
    i64::try_from(div_round_i128(
        i128::from(milli) * i128::from(FIXED_WHOLE),
        1_000,
    ))
    .ok()
}

/// A VML angle, such as a shape's `rotation` (ECMA-376 Part 4, 19.1.2.19), in DrawingML's unit,
/// 60,000ths of a degree ([`DEGREE`]): degrees, which may be negative and hold a decimal
/// fraction, such as `90` or `-12.5`, or fixed-point 65,536ths of a degree with `fd` or with
/// `f`, as [`fraction`] reads `f`, such as `5898240fd`. Degrees read to a thousandth and
/// 65,536ths to the nearest 60,000th, and an angle beyond the range of DrawingML's `ST_Angle`
/// does not read.
#[must_use]
pub fn angle(text: &str) -> Option<i64> {
    let text = text.trim();
    let units = match text.strip_suffix("fd").or_else(|| text.strip_suffix('f')) {
        Some(fixed) => {
            let fixed = i128::from(fixed.trim().parse::<i64>().ok()?);
            div_round_i128(fixed * i128::from(DEGREE), i128::from(FIXED_WHOLE))
        }
        None => i128::from(thousandths(text)?) * i128::from(DEGREE / 1_000),
    };
    i32::try_from(units).ok().map(i64::from)
}

/// A decimal number in thousandths, rounded half away from zero, or `None` when its thousandths
/// do not fit in 64 bits.
fn thousandths(text: &str) -> Option<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() && fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let milli = with_fraction(whole.checked_mul(1_000)?, fraction)?;
    Some(if negative { -milli } else { milli })
}

/// `milli` with the thousandths of the digits `fraction` after the point added, rounded half
/// away from zero at the fourth digit, or `None` when the sum does not fit in 64 bits.
fn with_fraction(milli: i64, fraction: &str) -> Option<i64> {
    let mut milli = milli;
    let mut scale = 100;
    for (index, digit) in fraction.bytes().enumerate() {
        let digit = i64::from(digit - b'0');
        if index == 3 {
            return milli.checked_add(i64::from(digit >= 5));
        }
        milli = milli.checked_add(digit * scale)?;
        scale /= 10;
    }
    Some(milli)
}

/// A VML color (ECMA-376 Part 4, 14.1.2.1): `#rrggbb`, `#rgb` or a CSS color name, with an
/// optional index into the system palette after it, such as `#4f81bd [3204]`, which is left
/// out.
#[must_use]
pub fn color(text: &str) -> Option<Rgb> {
    let text = text.split('[').next().unwrap_or("").trim();
    if let Some(hex) = text.strip_prefix('#') {
        // Each digit of `#rgb` stands for itself twice, as in CSS.
        let width = match hex.len() {
            6 => 2,
            3 => 1,
            _ => return None,
        };
        let channel = |index: usize| {
            let digits = hex.get(index * width..(index + 1) * width)?;
            let value = u8::from_str_radix(digits, 16).ok()?;
            Some(if width == 1 { value * 17 } else { value })
        };
        return Some(Rgb {
            r: channel(0)?,
            g: channel(1)?,
            b: channel(2)?,
        });
    }
    let rgb = |r, g, b| Some(Rgb { r, g, b });
    match text.to_ascii_lowercase().as_str() {
        "black" | "windowtext" => rgb(0, 0, 0),
        "white" | "window" => rgb(255, 255, 255),
        "red" => rgb(255, 0, 0),
        "lime" => rgb(0, 255, 0),
        "blue" => rgb(0, 0, 255),
        "yellow" => rgb(255, 255, 0),
        "aqua" | "cyan" => rgb(0, 255, 255),
        "fuchsia" | "magenta" => rgb(255, 0, 255),
        "green" => rgb(0, 128, 0),
        "navy" => rgb(0, 0, 128),
        "maroon" => rgb(128, 0, 0),
        "purple" => rgb(128, 0, 128),
        "teal" => rgb(0, 128, 128),
        "olive" => rgb(128, 128, 0),
        "gray" | "grey" => rgb(128, 128, 128),
        "silver" => rgb(192, 192, 192),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Style, color, length, number};
    use f_office_paint::Rgb;
    use f_office_units::Length;

    fn points(milli: i64) -> Length {
        Length::from_units(milli * Length::UNITS_PER_POINT / 1_000)
    }

    #[test]
    fn reads_lengths_in_several_units() {
        let cases = [
            ("1in", 72_000),
            ("2.54cm", 72_000),
            ("4px", 3_000),
            ("4", 3_000),
            ("1pc", 12_000),
            ("-9.2pt", -9_200),
            (".5pt", 500),
            // A thousandth of a point is the finest step.
            ("0.0005pt", 1),
        ];
        for (text, milli) in cases {
            assert_eq!(length(text), Some(points(milli)), "{text}");
        }
    }

    #[test]
    fn refuses_a_length_beyond_the_file_limit() {
        let most = Length::from_units(70_368_744_174_600);
        assert_eq!(length("2770422999pt"), Some(most));
        assert_eq!(length("-2770422999pt"), Some(-most));
        assert_eq!(length("2770423000pt"), None);
        assert_eq!(length("-2770423000pt"), None);
    }

    /// A number at the edge of 64 bits reads while its thousandths fit, and is no number when
    /// its fraction or its rounding passes the edge, without an overflow.
    #[test]
    fn reads_no_number_whose_thousandths_pass_64_bits() {
        let edge = super::thousandths;
        assert_eq!(edge("9223372036854775.807"), Some(i64::MAX));
        assert_eq!(edge("-9223372036854775.807"), Some(-i64::MAX));
        assert_eq!(edge("9223372036854775.8065"), Some(i64::MAX));
        assert_eq!(edge("9223372036854775.808"), None);
        assert_eq!(edge("9223372036854775.8075"), None);
        assert_eq!(length("9223372036854775.999pt"), None);
    }

    #[test]
    fn reads_angles_in_degrees_and_in_fixed_65536ths_into_60000ths() {
        let cases = [
            ("90", Some(5_400_000)),
            (" -45 ", Some(-2_700_000)),
            ("12.5", Some(750_000)),
            ("+.001", Some(60)),
            ("5898240fd", Some(5_400_000)),
            ("20643840f", Some(18_900_000)),
            ("-2403486fd", Some(-2_200_457)),
            // One 65,536th of a degree rounds to the nearest 60,000th.
            ("1fd", Some(1)),
            // The range of `ST_Angle`, a 32-bit integer, is the limit.
            ("35791.394", Some(2_147_483_640)),
            ("35791.395", None),
            ("ninety", None),
            ("fd", None),
            ("1.5fd", None),
            ("", None),
        ];
        for (text, angle) in cases {
            assert_eq!(super::angle(text), angle, "{text}");
        }
    }

    #[test]
    fn reads_fractions() {
        assert_eq!(super::fraction("0.2"), Some(20_000));
        assert_eq!(super::fraction("10923f"), Some(16_667));
        assert_eq!(super::fraction("half"), None);
        // In 65,536ths: a decimal to the nearest, 0.1 is 6,553.6, and a fixed-point value as
        // it stands.
        assert_eq!(super::fixed_fraction(".1"), Some(6_554));
        assert_eq!(super::fixed_fraction("0.5"), Some(32_768));
        assert_eq!(super::fixed_fraction(" 10923f "), Some(10_923));
        assert_eq!(super::fixed_fraction("half"), None);
    }

    #[test]
    fn rejects_lengths_that_are_not_numbers() {
        assert_eq!(
            (length("auto"), length("pt"), length("1.2.3pt")),
            (None, None, None)
        );
    }

    #[test]
    fn reads_the_properties_of_a_style() {
        let style =
            Style::new("position:absolute; MARGIN-LEFT: -9.2pt;z-index:-251658240;width:447.9pt");
        assert_eq!(style.get("position"), Some("absolute"));
        assert_eq!(
            style.get("margin-left").and_then(length),
            Some(points(-9_200))
        );
        assert_eq!(style.get("z-index").and_then(number), Some(-251_658_240));
        assert_eq!(
            (style.get("height"), style.get("position").and_then(length)),
            (None, None)
        );
    }

    #[test]
    fn reads_colors() {
        let rgb = |r, g, b| Some(Rgb { r, g, b });
        assert_eq!(color("#4f81bd [3204]"), rgb(79, 129, 189));
        assert_eq!(color("#f00"), rgb(255, 0, 0));
        assert_eq!(color("Black"), rgb(0, 0, 0));
        assert_eq!(color("silver"), rgb(192, 192, 192));
        assert_eq!((color("#12345"), color("fill darken(118)")), (None, None));
    }

    #[test]
    fn reads_emu_lengths() {
        assert_eq!(length("12700emu"), Some(points(1_000)));
        assert_eq!(length("7560emu"), Length::from_emus(7_560));
        assert_eq!(length("25400EMU"), Some(points(2_000)));
    }
}
