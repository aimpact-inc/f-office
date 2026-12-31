//! The number formats of chart labels: how a value label or a data label writes its value under
//! its number format code (`formatCode` of a `c:numFmt`, or the `c:formatCode` of a series'
//! cache), as a spreadsheet's number format code says (ECMA-376 Part 1, 18.8.31).

use std::cmp::Ordering;
use std::sync::Arc;

use f_office_paint::Rgb;
use f_office_units::scale::TENTHS;

use super::Decimal;
use crate::configuration::NumberSeparators;
use crate::params::{
    CHART_AXIS_GENERAL_CHARACTERS, CHART_DIGIT_GROUP, CHART_EXPONENT_DIGITS, CHART_FORMAT_RED,
    CHART_FORMAT_SECTIONS, CHART_GENERAL_CHARACTERS, CHART_NUMBER_SECTIONS,
    CHART_SIGNIFICANT_DIGITS, CHART_TRENDLINE_GENERAL_CHARACTERS, HOURS_PER_DAY, MINUTES_PER_HOUR,
};

/// How a chart's labels write their values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelFormat(Form);

/// The kinds of [`LabelFormat`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum Form {
    /// General with every digit of the value, as its cache writes it.
    AllDigits,
    /// General in a few characters, with these separators.
    General(NumberSeparators, LabelPlace),
    /// A format code with up to three sections.
    Code(Arc<Code>),
    /// A clock or elapsed time format (`h:mm`, `hh:mm`, `h:mm:ss`, `[h]:mm`, etc.).
    Time(TimeFormat),
}

/// The text of a label in its number format: its pieces, and the color that the format's
/// section sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrittenLabel {
    /// The pieces in their order.
    pub pieces: Vec<LabelPiece>,
    /// The color of the section's text (`[Red]`), or `None` for the label's own.
    pub color: Option<Rgb>,
}

/// Where a label stands, which sets the most characters that General writes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelPlace {
    /// A data label: [`CHART_GENERAL_CHARACTERS`].
    Data,
    /// A numeric category label: [`CHART_GENERAL_CHARACTERS`], enabled under
    /// `ChartLabelFormats::Codes`.
    CategoryAxis,
    /// A value label of a value axis: [`CHART_AXIS_GENERAL_CHARACTERS`].
    ValueAxis,
    /// A number of a trendline's label whose sign stands apart from it, as between two terms:
    /// [`CHART_TRENDLINE_GENERAL_CHARACTERS`].
    Coefficient,
    /// A number of a trendline's label with its own sign: [`CHART_TRENDLINE_GENERAL_CHARACTERS`].
    SignedCoefficient,
}

impl LabelPlace {
    /// The most characters in which General writes a value at this place, its decimal point
    /// counted.
    const fn general_characters(self) -> usize {
        match self {
            Self::Data | Self::CategoryAxis => CHART_GENERAL_CHARACTERS,
            Self::ValueAxis => CHART_AXIS_GENERAL_CHARACTERS,
            Self::Coefficient | Self::SignedCoefficient => CHART_TRENDLINE_GENERAL_CHARACTERS,
        }
    }

    /// Whether the minus sign of a value below zero counts in those characters: on a value
    /// label and on a coefficient with its own sign, not on a data or category label.
    const fn counts_sign(self) -> bool {
        match self {
            Self::Data | Self::CategoryAxis | Self::Coefficient => false,
            Self::ValueAxis | Self::SignedCoefficient => true,
        }
    }
}

/// A piece of a written label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LabelPiece {
    /// Text that the label draws.
    Text(String),
    /// A blank as wide as this character (`_` and the character in a format code).
    Blank(char),
}

impl LabelFormat {
    /// General with every digit of the value.
    #[must_use]
    pub(crate) const fn all_digits() -> Self {
        Self(Form::AllDigits)
    }

    /// General as a target that writes number formats writes it at `place`: the value,
    /// rounded half away from zero after [`CHART_SIGNIFICANT_DIGITS`] significant digits, then
    /// within the place's characters ([`LabelPlace::general_characters`]) in decimal or in
    /// scientific notation, whichever shows more of its significant digits, decimal when both
    /// show as many, without trailing zeros, with the decimal separator `separators` gives.
    #[must_use]
    pub(crate) const fn general(separators: NumberSeparators, place: LabelPlace) -> Self {
        Self(Form::General(separators, place))
    }

    /// The format of the code `code` with the machine's separators `separators`, or `None`
    /// when the code holds a part that F-Office does not write: more than four sections, a
    /// condition, a bracket other than `[Red]`, elapsed-hour `[h]`/`[hh]`, or a currency-locale
    /// `[$<sym>-<lcid>]`, a fraction, a date, a text placeholder (`@`), an engineering exponent,
    /// a character that the code does not quote, or no code at all. A fourth section, for text,
    /// is left out.
    #[must_use]
    pub(crate) fn code(code: &str, separators: NumberSeparators) -> Option<Self> {
        if code.is_empty() {
            return None;
        }
        if let Some(time) = TimeFormat::parse(code) {
            return Some(Self(Form::Time(time)));
        }
        let texts = sections(code)?;
        let sections = texts
            .into_iter()
            .take(CHART_NUMBER_SECTIONS)
            .map(Section::read)
            .collect::<Option<Vec<_>>>()?;
        Some(Self(Form::Code(Arc::new(Code {
            sections,
            separators,
        }))))
    }

    /// The label of `value` in this format, or `None` when the format does not write the value:
    /// General for a value that needs more than [`CHART_GENERAL_CHARACTERS`] characters or
    /// whose digits it rounds away, or a section that writes nothing.
    #[must_use]
    pub fn write(&self, value: Decimal) -> Option<WrittenLabel> {
        let text = match &self.0 {
            Form::AllDigits => all_digits(value),
            Form::General(separators, place) => general(value, (*separators, *place))?,
            Form::Code(code) => return code.write(value),
            Form::Time(time) => return time.write(value),
        };
        Some(WrittenLabel {
            pieces: vec![LabelPiece::Text(text)],
            color: None,
        })
    }
}

/// A format code's sections and the machine's separators.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Code {
    /// One to three sections: for values at or above zero (all values when it is the only
    /// one), for values below zero, and for zero.
    sections: Vec<Section>,
    /// The decimal and group separators.
    separators: NumberSeparators,
}

impl Code {
    /// The label of `value`: rounded to [`CHART_SIGNIFICANT_DIGITS`] significant digits, in
    /// the section of its sign, a value below zero with a minus sign before a single section's
    /// text unless its number rounds to zero, and without one in its own section.
    fn write(&self, value: Decimal) -> Option<WrittenLabel> {
        let value = significant(value, CHART_SIGNIFICANT_DIGITS)?;
        let sign = value.digits.cmp(&0);
        let (section, minus) = match (self.sections.as_slice(), sign) {
            ([only], _) => (only, sign == Ordering::Less),
            ([_, below, ..], Ordering::Less) => (below, false),
            ([_, _, zero], Ordering::Equal) => (zero, false),
            ([above, ..], _) => (above, false),
            ([], _) => return None,
        };
        let number = match section.number.as_ref() {
            Some(digits) => {
                let shown = Decimal {
                    digits: value.digits.checked_abs()?,
                    exponent: value.exponent.checked_add(section.scale)?,
                };
                Some(digits.write(shown, self.separators)?)
            }
            None => None,
        };
        let rounds_to_zero = number
            .as_deref()
            .is_some_and(|pieces| !has_nonzero_digit(pieces));
        let mut pieces = Vec::new();
        if minus && !rounds_to_zero {
            pieces.push(LabelPiece::Text("-".to_owned()));
        }
        pieces.extend(section.before.iter().cloned());
        pieces.extend(number.into_iter().flatten());
        pieces.extend(section.after.iter().cloned());
        let pieces = joined(pieces);
        (!pieces.is_empty()).then_some(WrittenLabel {
            pieces,
            color: section.color,
        })
    }
}

/// Whether any text piece of `pieces` holds a nonzero digit (`1`..=`9`).
fn has_nonzero_digit(pieces: &[LabelPiece]) -> bool {
    pieces.iter().any(|piece| match piece {
        LabelPiece::Text(text) => text.chars().any(|ch| matches!(ch, '1'..='9')),
        LabelPiece::Blank(_) => false,
    })
}

/// One section of a format code: the literal pieces before and after its number, its number,
/// its color and the power of ten that it multiplies the value by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Section {
    /// The text and blanks before the number.
    before: Vec<LabelPiece>,
    /// The number's digit placeholders, or `None` when the section writes no number.
    number: Option<Digits>,
    /// The text and blanks after the number.
    after: Vec<LabelPiece>,
    /// The color that the section names, or `None`.
    color: Option<Rgb>,
    /// The power of ten that the value is multiplied by: 2 for each percent sign, -3 for each
    /// comma after the last digit placeholder.
    scale: i32,
}

/// Outcome of inspecting a possible literal or escaped space inside `Stage::Whole(0, _)`.
#[derive(Clone, Copy)]
enum SpaceStep {
    /// Consumed the token and transitioned to the given stage.
    Next(Stage),
    /// Token was not a space or backslash; handle it normally.
    Pass,
    /// Invalid syntax or overflow.
    Invalid,
}

/// Where the reading of a section stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Before the number.
    Before,
    /// In the number's whole part: commas read since its last digit placeholder, and literal
    /// spaces read since its last digit placeholder (which become embedded digit-group spaces if
    /// another whole placeholder follows, or trailing literals otherwise).
    Whole(i32, u32),
    /// In the number's decimals, after the point, with the commas read since its last digit
    /// placeholder.
    Decimals(i32),
    /// In the scientific exponent's digits, after `E+` or `E-`.
    Exponent,
    /// After the number.
    After,
}

impl Stage {
    /// The stage after a comma read at this one: one more comma in the number, or `None` for a
    /// comma outside it.
    fn comma(self) -> Option<Self> {
        match self {
            Self::Whole(commas, 0) => Some(Self::Whole(commas.checked_add(1)?, 0)),
            Self::Decimals(commas) => Some(Self::Decimals(commas.checked_add(1)?)),
            Self::Before | Self::Whole(_, _) | Self::Exponent | Self::After => None,
        }
    }
}

impl Section {
    /// Reads the text of one section, or `None` when it holds a part that F-Office does not
    /// write.
    fn read(text: &str) -> Option<Self> {
        let mut section = Self::default();
        let mut digits = Digits::default();
        let mut stage = Stage::Before;
        let mut chars = text.chars();
        while let Some(ch) = chars.next() {
            stage = section.step(&mut digits, ch, &mut chars, stage)?;
        }
        if digits.exponent.is_some_and(|exp| exp.digits == 0) {
            return None;
        }
        if let Stage::Whole(_, spaces) = stage {
            section.flush_whole_spaces(spaces);
        }
        section.end(stage)?;
        if stage != Stage::Before {
            for pos in &mut digits.whole_spaces {
                *pos = digits.whole_places.checked_sub(*pos)?;
            }
            section.number = Some(digits);
        }
        Some(section)
    }

    /// Appends `spaces` deferred literal spaces to `self.after`.
    fn flush_whole_spaces(&mut self, spaces: u32) {
        if let Ok(count) = usize::try_from(spaces)
            && count > 0
        {
            self.after.push(LabelPiece::Text(" ".repeat(count)));
        }
    }

    /// Reads one token starting at `ch` in `stage` and returns the next stage.
    fn step(
        &mut self,
        digits: &mut Digits,
        ch: char,
        chars: &mut std::str::Chars<'_>,
        stage: Stage,
    ) -> Option<Stage> {
        if let Stage::Whole(0, spaces) = stage {
            match self.whole_space_step(ch, chars, spaces) {
                SpaceStep::Next(next) => return Some(next),
                SpaceStep::Invalid => return None,
                SpaceStep::Pass if spaces > 0 && !matches!(ch, '0' | '#' | '?') => {
                    self.flush_whole_spaces(spaces);
                    return self.step(digits, ch, chars, Stage::After);
                }
                SpaceStep::Pass => {}
            }
        }
        match ch {
            '0' | '#' | '?' => digits.placeholder(ch, stage),
            '.' => digits.point(stage),
            ',' => stage.comma(),
            'E' | 'e' => digits.start_exponent(ch, chars, stage),
            '*' => self.fill(chars, stage),
            '[' => self.bracket(&until(chars, ']')?, stage),
            '%' => self.percent(stage),
            _ => self.literal(literal(ch, chars)?, stage),
        }
    }

    /// Handles a literal or escaped space inside the whole part (`Stage::Whole(0, spaces)`).
    fn whole_space_step(
        &mut self,
        ch: char,
        chars: &mut std::str::Chars<'_>,
        spaces: u32,
    ) -> SpaceStep {
        if ch == ' ' {
            return spaces
                .checked_add(1)
                .map_or(SpaceStep::Invalid, |n| SpaceStep::Next(Stage::Whole(0, n)));
        }
        if ch != '\\' {
            return SpaceStep::Pass;
        }
        let Some(escaped) = chars.next() else {
            return SpaceStep::Invalid;
        };
        if escaped == ' ' {
            return spaces
                .checked_add(1)
                .map_or(SpaceStep::Invalid, |n| SpaceStep::Next(Stage::Whole(0, n)));
        }
        self.flush_whole_spaces(spaces);
        self.after.push(LabelPiece::Text(escaped.to_string()));
        SpaceStep::Next(Stage::After)
    }

    /// Takes a repeating fill `*<ch>` read at `stage`, which writes no characters in chart
    /// labels and ends the number when it follows digit placeholders.
    fn fill(&mut self, rest: &mut std::str::Chars<'_>, stage: Stage) -> Option<Stage> {
        rest.next()?;
        if stage == Stage::Before {
            return Some(stage);
        }
        self.end(stage)?;
        Some(Stage::After)
    }

    /// Takes a percent sign read at `stage`, which writes itself and multiplies the value by a
    /// hundred, and gives the stage after it.
    fn percent(&mut self, stage: Stage) -> Option<Stage> {
        self.scale = self.scale.checked_add(2)?;
        self.literal(LabelPiece::Text("%".to_owned()), stage)
    }

    /// Takes the literal `piece` read at `stage`, and gives the stage after it: a literal
    /// after the number's first placeholder ends the number.
    fn literal(&mut self, piece: LabelPiece, stage: Stage) -> Option<Stage> {
        if stage == Stage::Before {
            self.before.push(piece);
            return Some(stage);
        }
        self.end(stage)?;
        self.after.push(piece);
        Some(Stage::After)
    }

    /// Ends the number at `stage`: each comma after its last digit placeholder drops a group
    /// of [`CHART_DIGIT_GROUP`] digits, scaling the value down by a thousand.
    fn end(&mut self, stage: Stage) -> Option<()> {
        if let Stage::Whole(commas, _) | Stage::Decimals(commas) = stage {
            let group = i32::try_from(CHART_DIGIT_GROUP).ok()?;
            self.scale = self.scale.checked_sub(commas.checked_mul(group)?)?;
        }
        Some(())
    }

    /// Takes a bracketed token `[...]` read at `stage`: either `[Red]` (in any case) or a
    /// currency-locale prefix `[$<sym>]` / `[$<sym>-<lcid>]` with a non-empty currency symbol.
    fn bracket(&mut self, token: &str, stage: Stage) -> Option<Stage> {
        if let Some(currency) = token.strip_prefix('$') {
            let symbol = currency.split('-').next()?;
            if symbol.is_empty() {
                return None;
            }
            return self.literal(LabelPiece::Text(symbol.to_owned()), stage);
        }
        if self.color.is_some() || !token.eq_ignore_ascii_case("Red") {
            return None;
        }
        self.color = Some(CHART_FORMAT_RED);
        Some(stage)
    }
}

/// The literal piece that `ch` starts, reading what it needs of `rest`: quoted text, an
/// escaped character, a blank, a percent sign, or a character that a code writes without
/// quotes. `None` for any other character.
fn literal(ch: char, rest: &mut std::str::Chars<'_>) -> Option<LabelPiece> {
    match ch {
        '"' => until(rest, '"').map(LabelPiece::Text),
        '\\' => rest
            .next()
            .map(|escaped| LabelPiece::Text(escaped.to_string())),
        '_' => rest.next().map(LabelPiece::Blank),
        '%' | '$' | '-' | '+' | '/' | '(' | ')' | ':' | '!' | '^' | '&' | '\'' | '~' | '{'
        | '}' | '<' | '>' | '=' | ' ' => Some(LabelPiece::Text(ch.to_string())),
        _ => None,
    }
}

/// The characters of `rest` up to `end`, which is taken out, or `None` without `end`.
fn until(rest: &mut std::str::Chars<'_>, end: char) -> Option<String> {
    let mut text = String::new();
    for ch in rest.by_ref() {
        if ch == end {
            return Some(text);
        }
        text.push(ch);
    }
    None
}

/// The sections of `code`, split at each `;` outside quotes and escapes, or `None` for more
/// than [`CHART_FORMAT_SECTIONS`].
fn sections(code: &str) -> Option<Vec<&str>> {
    let mut sections = Vec::new();
    let (mut start, mut quoted, mut escaped) = (0, false, false);
    for (at, ch) in code.char_indices() {
        match ch {
            _ if escaped => escaped = false,
            '\\' if !quoted => escaped = true,
            '"' => quoted = !quoted,
            ';' if !quoted => {
                sections.push(code.get(start..at)?);
                start = at + 1;
            }
            _ => {}
        }
    }
    sections.push(code.get(start..)?);
    (sections.len() <= CHART_FORMAT_SECTIONS).then_some(sections)
}

/// The adjacent text pieces of `pieces` joined.
fn joined(pieces: Vec<LabelPiece>) -> Vec<LabelPiece> {
    let mut out: Vec<LabelPiece> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match (out.last_mut(), piece) {
            (Some(LabelPiece::Text(last)), LabelPiece::Text(text)) => last.push_str(&text),
            (_, piece) => out.push(piece),
        }
    }
    out
}

/// The scientific exponent of a section's number (`E+00`, `E-00`, `e+00`, `e-00`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Exponent {
    /// Whether the exponent letter is uppercase (`E`) rather than lowercase (`e`).
    upper: bool,
    /// Whether non-negative exponents write `+` (`E+`), rather than omitting it (`E-`).
    always_plus: bool,
    /// The minimum number of exponent digits (`0` placeholders after `E+`/`E-`).
    digits: u32,
}

/// The digit placeholders of a section's number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Digits {
    /// The placeholders of the whole part.
    whole_places: u32,
    /// The digits that the whole part writes at least: its placeholders from its first `0`.
    whole: u32,
    /// The placeholders of the whole part from its first `?` or `0`: missing positions above
    /// `whole` write space-wide blanks.
    whole_pad: u32,
    /// Whether the whole part writes its digits in groups (`,` between its placeholders).
    grouped: bool,
    /// Positions (counted in digits from the right of the whole part) where embedded literal
    /// spaces (`\ ` or `' '`) appear between whole placeholders.
    whole_spaces: Vec<u32>,
    /// Whether the number writes the decimal separator.
    point: bool,
    /// The decimals that it writes always: its placeholders after the point up to the last
    /// `0`.
    fixed: u32,
    /// The decimals padded with space-wide blanks when omitted: up to the last `?` after the
    /// point.
    decimal_pad: u32,
    /// The decimals that it writes at most: its placeholders after the point.
    most: u32,
    /// Scientific notation exponent, when the format holds `E+`/`E-` after one whole placeholder.
    exponent: Option<Exponent>,
}

impl Digits {
    /// Takes the digit placeholder `ch` (`0`, `#`, or `?`) read at `stage`, and gives the
    /// stage after it, or `None` for a placeholder after the number.
    fn placeholder(&mut self, ch: char, stage: Stage) -> Option<Stage> {
        match stage {
            Stage::Before => self.whole_placeholder(ch, 0, 0),
            Stage::Whole(commas, spaces) => self.whole_placeholder(ch, commas, spaces),
            Stage::Decimals(0) => self.decimal_placeholder(ch),
            Stage::Exponent => self.exponent_placeholder(ch),
            Stage::Decimals(_) | Stage::After => None,
        }
    }

    /// Takes the digit placeholder `ch` of the whole part, read after `commas` commas and
    /// `spaces` literal spaces since the last one.
    fn whole_placeholder(&mut self, ch: char, commas: i32, spaces: u32) -> Option<Stage> {
        self.record_whole_separator(commas, spaces)?;
        self.whole_places = self.whole_places.checked_add(1)?;
        if ch == '0' || self.whole > 0 {
            self.whole = self.whole.checked_add(1)?;
        }
        if ch == '0' || ch == '?' || self.whole_pad > 0 {
            self.whole_pad = self.whole_pad.checked_add(1)?;
        }
        Some(Stage::Whole(0, 0))
    }

    /// Records a comma-grouping separator or embedded literal spaces before the next whole
    /// placeholder, failing closed if both styles are mixed in the same section.
    fn record_whole_separator(&mut self, commas: i32, spaces: u32) -> Option<()> {
        if spaces > 0 {
            if self.grouped || commas > 0 {
                return None;
            }
            for _ in 0..spaces {
                self.whole_spaces.push(self.whole_places);
            }
        }
        if commas > 0 {
            if !self.whole_spaces.is_empty() {
                return None;
            }
            self.grouped = true;
        }
        Some(())
    }

    /// Takes the digit placeholder `ch` of the fractional part.
    fn decimal_placeholder(&mut self, ch: char) -> Option<Stage> {
        self.most = self.most.checked_add(1)?;
        if ch == '0' {
            self.fixed = self.most;
        } else if ch == '?' {
            self.decimal_pad = self.most;
        }
        Some(Stage::Decimals(0))
    }

    /// Takes a digit placeholder `ch` of the scientific exponent (`0` only).
    fn exponent_placeholder(&mut self, ch: char) -> Option<Stage> {
        if ch != '0' {
            return None;
        }
        let exp = self.exponent.as_mut()?;
        exp.digits = exp.digits.checked_add(1)?;
        Some(Stage::Exponent)
    }

    /// Starts a scientific exponent (`E+` or `E-`) after a single ungrouped whole placeholder.
    fn start_exponent(
        &mut self,
        ch: char,
        rest: &mut std::str::Chars<'_>,
        stage: Stage,
    ) -> Option<Stage> {
        let valid_stage = matches!(stage, Stage::Whole(0, 0) | Stage::Decimals(0));
        if !valid_stage
            || self.whole_places != 1
            || self.grouped
            || !self.whole_spaces.is_empty()
            || self.decimal_pad > 0
        {
            return None;
        }
        let always_plus = match rest.next()? {
            '+' => true,
            '-' => false,
            _ => return None,
        };
        self.exponent = Some(Exponent {
            upper: ch == 'E',
            always_plus,
            digits: 0,
        });
        Some(Stage::Exponent)
    }

    /// Takes the decimal point read at `stage`, and gives the stage after it, or `None` for a
    /// second point or a point after the number.
    fn point(&mut self, stage: Stage) -> Option<Stage> {
        match stage {
            Stage::Before | Stage::Whole(0, 0) => {
                self.point = true;
                Some(Stage::Decimals(0))
            }
            Stage::Whole(_, _) | Stage::Decimals(_) | Stage::Exponent | Stage::After => None,
        }
    }

    /// The pieces of `value`, at or above zero, rounded half away from zero to the most
    /// decimals, with at least the whole digits and the fixed decimals, space-wide blanks for
    /// omitted `?` placeholders, the group separator between groups of [`CHART_DIGIT_GROUP`]
    /// digits of a grouped whole part, and the decimal separator or scientific exponent where
    /// the format writes it.
    fn write(&self, value: Decimal, separators: NumberSeparators) -> Option<Vec<LabelPiece>> {
        if let Some(exp) = self.exponent {
            return self.write_scientific(value, separators, exp);
        }
        let (text, lead_blanks, trail_blanks) = self.format_decimal(value, separators)?;
        let mut pieces = vec![LabelPiece::Blank(' '); lead_blanks];
        if !text.is_empty() {
            pieces.push(LabelPiece::Text(text));
        }
        pieces.extend(std::iter::repeat_n(LabelPiece::Blank(' '), trail_blanks));
        Some(pieces)
    }

    /// Formats `value`, at or above zero, in fixed/grouped decimal form, returning its text
    /// along with the counts of leading and trailing `?` space blanks.
    fn format_decimal(
        &self,
        value: Decimal,
        separators: NumberSeparators,
    ) -> Option<(String, usize, usize)> {
        let rounded = places(value, self.most)?;
        let (whole, mut decimals) = split(rounded, self.most)?;
        let fixed = usize::try_from(self.fixed).ok()?;
        while decimals.len() > fixed && decimals.ends_with('0') {
            decimals.pop();
        }
        let shown = whole.trim_start_matches('0');
        let least = usize::try_from(self.whole).ok()?;
        let zeros = least.saturating_sub(shown.len());
        let lead_blanks = usize::try_from(self.whole_pad)
            .ok()?
            .saturating_sub(shown.len() + zeros);
        let mut text = "0".repeat(zeros);
        text.push_str(shown);
        if self.grouped {
            text = grouped(&text, separators.group());
        } else if !self.whole_spaces.is_empty() {
            text = with_whole_spaces(&text, &self.whole_spaces);
        }
        if self.point {
            text.push(separators.decimal());
            text.push_str(&decimals);
        }
        let trail_blanks = usize::try_from(self.decimal_pad)
            .ok()?
            .saturating_sub(decimals.len());
        Some((text, lead_blanks, trail_blanks))
    }

    /// Formats `value`, at or above zero, in scientific notation (`0.00E+00`).
    fn write_scientific(
        &self,
        value: Decimal,
        separators: NumberSeparators,
        exp: Exponent,
    ) -> Option<Vec<LabelPiece>> {
        let (power, mantissa) = if value.digits == 0 {
            (
                0_i64,
                Decimal {
                    digits: 0,
                    exponent: 0,
                },
            )
        } else {
            let rounded = significant(value, self.most.checked_add(1)?)?.normalized();
            let power = leading_power(rounded);
            let exponent = rounded.exponent.checked_sub(i32::try_from(power).ok()?)?;
            (
                power,
                Decimal {
                    digits: rounded.digits,
                    exponent,
                },
            )
        };
        let (text, _, _) = self.format_decimal(mantissa, separators)?;
        let width = usize::try_from(exp.digits).ok()?;
        let letter = if exp.upper { 'E' } else { 'e' };
        let sign = if power < 0 {
            "-"
        } else if exp.always_plus {
            "+"
        } else {
            ""
        };
        let shown = format!("{text}{letter}{sign}{:0>width$}", power.unsigned_abs());
        Some(vec![LabelPiece::Text(shown)])
    }
}

/// `digits` with `separator` between each group of [`CHART_DIGIT_GROUP`] digits from the
/// right.
fn grouped(digits: &str, separator: char) -> String {
    let count = digits.chars().count();
    let mut out = String::with_capacity(digits.len() + count / CHART_DIGIT_GROUP);
    for (at, ch) in digits.chars().enumerate() {
        if at > 0 && (count - at).is_multiple_of(CHART_DIGIT_GROUP) {
            out.push(separator);
        }
        out.push(ch);
    }
    out
}

/// `digits` with literal spaces inserted at each declared right-indexed digit position in
/// `from_right` (positions at or above `digits.len()` stand as leading spaces before the digits,
/// matching Excel's literal-space placement inside whole-part placeholders).
fn with_whole_spaces(digits: &str, from_right: &[u32]) -> String {
    let count = digits.len();
    let count_u32 = u32::try_from(count).unwrap_or(u32::MAX);
    let mut out = String::with_capacity(count + from_right.len());
    for &pos in from_right {
        if pos >= count_u32 {
            out.push(' ');
        }
    }
    for (at, ch) in digits.chars().enumerate() {
        if at > 0 {
            let remaining = u32::try_from(count - at).unwrap_or(0);
            for &pos in from_right {
                if pos == remaining {
                    out.push(' ');
                }
            }
        }
        out.push(ch);
    }
    out
}

/// Clock or elapsed spreadsheet time format (`h:mm`, `hh:mm`, `h:mm:ss`, `[h]:mm`, etc.).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TimeFormat {
    /// Whether hours accumulate past 24 (`[h]` / `[hh]`) instead of wrapping modulo 24.
    elapsed: bool,
    /// Whether hours are zero-padded to two digits (`hh` / `[hh]`).
    pad_hours: bool,
    /// Whether minutes are zero-padded to two digits (`mm`).
    pad_minutes: bool,
    /// Optional seconds component (`Some(true)` for `ss`, `Some(false)` for `s`).
    seconds: Option<bool>,
    /// Optional `[Red]` section color.
    color: Option<Rgb>,
}

impl TimeFormat {
    /// Parses a pure clock or elapsed time format code (optionally prefixed with `[Red]`).
    fn parse(code: &str) -> Option<Self> {
        let (color, rest) =
            strip_red_prefix(code).map_or((None, code), |after| (Some(CHART_FORMAT_RED), after));
        let mut parts = rest.split(':');
        let (elapsed, pad_hours) = parse_hour_unit(parts.next()?)?;
        let pad_minutes = parse_time_unit(parts.next()?, "m", "mm")?;
        let seconds = match parts.next() {
            Some(tok) => Some(parse_time_unit(tok, "s", "ss")?),
            None => None,
        };
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            elapsed,
            pad_hours,
            pad_minutes,
            seconds,
            color,
        })
    }

    /// Formats a non-negative day fraction `value` as clock or elapsed time, rounding to the
    /// nearest second before splitting hours, minutes, and seconds.
    fn write(self, value: Decimal) -> Option<WrittenLabel> {
        let total_secs = rounded_day_seconds(value)?;
        let per_unit = u64::from(MINUTES_PER_HOUR);
        let total_mins = total_secs / per_unit;
        let secs = total_secs % per_unit;
        let raw_hours = total_mins / per_unit;
        let mins = total_mins % per_unit;
        let hours = if self.elapsed {
            raw_hours
        } else {
            raw_hours % u64::from(HOURS_PER_DAY)
        };
        let mut out = String::new();
        push_time_part(&mut out, hours, self.pad_hours);
        out.push(':');
        push_time_part(&mut out, mins, self.pad_minutes);
        if let Some(pad_secs) = self.seconds {
            out.push(':');
            push_time_part(&mut out, secs, pad_secs);
        }
        Some(WrittenLabel {
            pieces: vec![LabelPiece::Text(out)],
            color: self.color,
        })
    }
}

/// Strips a leading case-insensitive `[Red]` token from `code`.
fn strip_red_prefix(code: &str) -> Option<&str> {
    let rest = code.strip_prefix('[')?;
    let (token, after) = rest.split_once(']')?;
    token.eq_ignore_ascii_case("Red").then_some(after)
}

/// Parses an hour token (`h`, `hh`, `[h]`, or `[hh]`), returning `(elapsed, padded)`.
fn parse_hour_unit(token: &str) -> Option<(bool, bool)> {
    let (elapsed, inner) = token
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .map_or((false, token), |inner| (true, inner));
    let padded = parse_time_unit(inner, "h", "hh")?;
    Some((elapsed, padded))
}

/// Parses a single- or double-letter time unit token (`h`/`hh`, `m`/`mm`, or `s`/`ss`).
fn parse_time_unit(token: &str, single: &str, double: &str) -> Option<bool> {
    if token.eq_ignore_ascii_case(double) {
        Some(true)
    } else if token.eq_ignore_ascii_case(single) {
        Some(false)
    } else {
        None
    }
}

/// Appends `value` to `out`, zero-padded to two digits when `padded` is true.
fn push_time_part(out: &mut String, value: u64, padded: bool) {
    use std::fmt::Write as _;
    if padded {
        let _ = write!(out, "{value:02}");
    } else {
        let _ = write!(out, "{value}");
    }
}

/// Converts a non-negative day fraction `value` to total whole seconds, rounded half away from
/// zero after rounding to [`CHART_SIGNIFICANT_DIGITS`].
fn rounded_day_seconds(value: Decimal) -> Option<u64> {
    if value.digits < 0 {
        return None;
    }
    let value = significant(value, CHART_SIGNIFICANT_DIGITS)?;
    let secs_per_day =
        i128::from(HOURS_PER_DAY) * i128::from(MINUTES_PER_HOUR) * i128::from(MINUTES_PER_HOUR);
    let scaled = i128::from(value.digits).checked_mul(secs_per_day)?;
    if value.exponent >= 0 {
        let pow = i128::from(TENTHS).checked_pow(u32::try_from(value.exponent).ok()?)?;
        return u64::try_from(scaled.checked_mul(pow)?).ok();
    }
    let drop = u32::try_from(-value.exponent).ok()?;
    let Some(power) = i128::from(TENTHS).checked_pow(drop) else {
        return Some(0);
    };
    let rest = scaled % power;
    let rounded = (scaled / power) + i128::from(rest.checked_mul(2)? >= power);
    u64::try_from(rounded).ok()
}

/// The whole digits and exactly `decimals` decimal digits of `value`, at or above zero, whose
/// exponent is at least `-decimals`: the whole part `0` for a value below one.
fn split(value: Decimal, decimals: u32) -> Option<(String, String)> {
    let digits = value.digits.unsigned_abs().to_string();
    let shift = i64::from(value.exponent) + i64::from(decimals);
    let zeros = usize::try_from(shift).ok()?;
    let all = format!("{digits}{}", "0".repeat(zeros));
    let decimals = usize::try_from(decimals).ok()?;
    let padded = format!("{all:0>width$}", width = decimals + 1);
    let (whole, fraction) = padded.split_at(padded.len() - decimals);
    Some((whole.to_owned(), fraction.to_owned()))
}

/// The count of the digits of `digits`, at least one.
fn digit_count(digits: i64) -> u32 {
    digits
        .unsigned_abs()
        .checked_ilog10()
        .map_or(1, |log| log + 1)
}

/// The count of the digits of the whole part of `value`, at least one.
fn whole_digits(value: Decimal) -> Option<usize> {
    let whole = i64::from(digit_count(value.digits)) + i64::from(value.exponent);
    usize::try_from(whole.max(1)).ok()
}

/// `value` rounded half away from zero to `count` significant digits.
fn significant(value: Decimal, count: u32) -> Option<Decimal> {
    match digit_count(value.digits).checked_sub(count) {
        Some(drop) if drop > 0 => dropped(value, drop),
        _ => Some(value),
    }
}

/// `value` rounded half away from zero to `count` decimals.
fn places(value: Decimal, count: u32) -> Option<Decimal> {
    let below = -i64::from(value.exponent) - i64::from(count);
    match u32::try_from(below) {
        Ok(drop) if drop > 0 => dropped(value, drop),
        _ => Some(value),
    }
}

/// `value` without its last `drop` digits, rounded half away from zero, with its exponent
/// raised by `drop`. Beyond the 19 digits that a value holds, it rounds to zero.
fn dropped(value: Decimal, drop: u32) -> Option<Decimal> {
    let exponent = value.exponent.checked_add(i32::try_from(drop).ok()?)?;
    let Some(power) = i128::from(TENTHS).checked_pow(drop) else {
        return Some(Decimal {
            digits: 0,
            exponent,
        });
    };
    let digits = i128::from(value.digits);
    let rest = digits.checked_rem(power)?.checked_abs()?;
    let away = rest.checked_mul(2)? >= power;
    let kept = digits.checked_div(power)? + if away { digits.signum() } else { 0 };
    Some(Decimal {
        digits: i64::try_from(kept).ok()?,
        exponent,
    })
}

/// Every digit of `value`, as its cache writes it: the digits and the sign of the value, with
/// the decimal point where its exponent puts it.
pub(crate) fn all_digits(value: Decimal) -> String {
    let value = value.normalized();
    let sign = if value.digits < 0 { "-" } else { "" };
    let digits = value.digits.unsigned_abs().to_string();
    match usize::try_from(-value.exponent) {
        Ok(0) | Err(_) => {
            let zeros = usize::try_from(value.exponent).unwrap_or(0);
            format!("{sign}{digits}{}", "0".repeat(zeros))
        }
        Ok(places) if places < digits.len() => {
            let (whole, fraction) = digits.split_at(digits.len() - places);
            format!("{sign}{whole}.{fraction}")
        }
        Ok(places) => format!("{sign}0.{}{digits}", "0".repeat(places - digits.len())),
    }
}

/// `value` in General at `place`: rounded to [`CHART_SIGNIFICANT_DIGITS`] significant digits,
/// then within the place's characters ([`LabelPlace::general_characters`], the minus sign
/// counted only where [`LabelPlace::counts_sign`]) in decimal ([`general_decimal`]) when that
/// shows at least as many of the value's significant digits as scientific notation
/// ([`general_scientific`]), and in scientific notation otherwise. `None` when neither fits.
fn general(value: Decimal, (separators, place): (NumberSeparators, LabelPlace)) -> Option<String> {
    let value = significant(value, CHART_SIGNIFICANT_DIGITS)?.normalized();
    if value.digits == 0 {
        return Some("0".to_owned());
    }
    let below = value.digits < 0;
    let room = place
        .general_characters()
        .checked_sub(usize::from(below && place.counts_sign()))?;
    let magnitude = Decimal {
        digits: value.digits.checked_abs()?,
        exponent: value.exponent,
    };
    let held = i64::from(digit_count(magnitude.digits));
    let decimal = general_decimal(magnitude, (separators, room));
    let scientific = general_scientific(magnitude, (separators, room));
    let text = match (decimal, scientific) {
        (Some((text, shown)), Some((_, other))) if shown.min(held) >= other.min(held) => text,
        (Some((text, _)), None) | (_, Some((text, _))) => text,
        (None, None) => return None,
    };
    Some(if below { format!("-{text}") } else { text })
}

/// `magnitude`, above zero, in decimal within `room` characters: rounded to the most decimals
/// that fit, without trailing zeros, and the count of the significant digits that those
/// decimals can hold. `None` when its whole part does not fit, or when the rounding leaves zero.
fn general_decimal(
    magnitude: Decimal,
    (separators, room): (NumberSeparators, usize),
) -> Option<(String, i64)> {
    let left = room.checked_sub(whole_digits(magnitude)?)?;
    let decimals = u32::try_from(left.saturating_sub(1)).ok()?;
    let shown = i64::from(decimals) + leading_power(magnitude) + 1;
    let rounded = places(magnitude, decimals)?.normalized();
    if rounded.digits == 0 {
        return None;
    }
    let (mut text, fraction) = split(rounded, decimals)?;
    let fraction = fraction.trim_end_matches('0');
    if !fraction.is_empty() {
        text.push(separators.decimal());
        text.push_str(fraction);
    }
    (text.chars().count() <= room).then_some((text, shown))
}

/// `magnitude`, above zero, in scientific notation within `room` characters: one digit, the
/// decimal separator and the most digits that fit, rounded half away from zero, then `E`, the
/// exponent's sign and at least [`CHART_EXPONENT_DIGITS`] digits of the exponent, without the
/// zeros at the end of its digits, such as `1.6E+09`; and the count of the significant digits
/// that it can hold. `None` when not even its first digit fits.
fn general_scientific(
    magnitude: Decimal,
    (separators, room): (NumberSeparators, usize),
) -> Option<(String, i64)> {
    let mut best = None;
    for kept in 1..=CHART_SIGNIFICANT_DIGITS {
        let (length, text) = scientific(magnitude, kept, separators)?;
        if length > room {
            break;
        }
        best = Some((text, i64::from(kept)));
    }
    best
}

/// `value`, not zero, rounded half away from zero to `kept` significant digits, in scientific
/// notation without its sign: the length of the text with all `kept` digits, and the text
/// without the zeros at the end of its digits.
fn scientific(value: Decimal, kept: u32, separators: NumberSeparators) -> Option<(usize, String)> {
    let rounded = significant(value, kept)?.normalized();
    let power = leading_power(rounded);
    let digits = rounded.digits.unsigned_abs().to_string();
    let width = usize::try_from(kept).ok()?;
    let padded = format!("{digits:0<width$}");
    let (first, rest) = padded.split_at(1);
    let width = usize::try_from(CHART_EXPONENT_DIGITS).ok()?;
    let exponent_sign = if power < 0 { '-' } else { '+' };
    let exponent = format!("E{exponent_sign}{:0>width$}", power.unsigned_abs());
    let length = padded.len() + usize::from(!rest.is_empty()) + exponent.len();
    let rest = rest.trim_end_matches('0');
    let text = if rest.is_empty() {
        format!("{first}{exponent}")
    } else {
        format!("{first}{}{rest}{exponent}", separators.decimal())
    };
    Some((length, text))
}

/// The power of ten of the first digit of `value`, not zero: `9` for 1,600,000,000 and `-5` for
/// 0.0000123.
fn leading_power(value: Decimal) -> i64 {
    i64::from(digit_count(value.digits)) - 1 + i64::from(value.exponent)
}

#[cfg(test)]
mod tests;
