//! Serial numeric date axes (`<c:dateAx>`, ECMA-376 Part 1, 21.2.2.40): calendar time-unit
//! slots, Excel date format codes (`mmm-yy`, `mmm yyyy`, `yyyy-mm`, `m/d/yyyy`, `d-mmm-yy`,
//! `mm/dd/yyyy`, etc.), and series scatter onto the uniform calendar grid.

use std::fmt::Write as _;

use f_office_units::scale::TENTHS;
use f_office_xml::{Document, NodeId};

use super::error_bars::{ErrorBarValue, ErrorBars};
use super::trendlines::{CategoryPlaces, LeftOutExtras, Trendline, added_categories};
use super::{
    Axis, AxisKind, CategoryCache, ChartReason, ChartSeries, Decimal, FormatCode, LabelPlace,
    LabelPosition, PlotRules, Series, SeriesFill, SeriesLabels, Values, own, plain_written,
    val_case,
};
use crate::dates::{DateTime, days_in_month};
use crate::params::{
    FULL_NAME_LETTERS, MAX_CHART_DATE_SLOTS, MONTHS_PER_YEAR, SHORT_NAME_LETTERS, YEAR_DIGITS,
    YEARS_PER_CENTURY,
};
use crate::reader::PartReader;

/// `ST_TimeUnit` (ECMA-376 Part 1, 21.2.3.49): base, major, or minor unit of a `<c:dateAx>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TimeUnit {
    /// Whole calendar days (`days`).
    Days,
    /// Whole calendar months (`months`).
    Months,
    /// Whole calendar years (`years`).
    Years,
}

/// `ST_TimeUnit` lookup table.
const TIME_UNITS: &Values<TimeUnit> = &Values::new(&[
    own("days", TimeUnit::Days),
    own("months", TimeUnit::Months),
    own("years", TimeUnit::Years),
]);

/// Reads an optional `ST_TimeUnit` child (`baseTimeUnit`, `majorTimeUnit`, `minorTimeUnit`).
pub(super) fn read_time_unit(
    reader: &mut PartReader,
    node: NodeId,
    name: &str,
) -> Option<TimeUnit> {
    val_case(reader, node, name, TIME_UNITS)
}

/// Reads the raw `formatCode` attribute of `<c:numFmt>` on `axis`, regardless of `sourceLinked`.
pub(super) fn axis_num_fmt(doc: &Document, axis: NodeId) -> Option<FormatCode> {
    let fmt = doc.child(axis, crate::ns::C, "numFmt")?;
    let code = doc.attribute(fmt, None, "formatCode")?;
    (!code.is_empty()).then(|| FormatCode(code.to_owned()))
}

/// Parsed pure-date Excel number format code for `<c:dateAx>` category labels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DateFormat {
    parts: Vec<DatePart>,
}

/// One token in a [`DateFormat`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum DatePart {
    Day(usize),
    Month(usize),
    Year(usize),
    Literal(String),
}

impl DateFormat {
    /// Parses a pure Excel date format code (such as `mmm-yy`, `mmm yyyy`, `yyyy-mm`, `m/d/yyyy`,
    /// `d-mmm-yy`, `mm/dd/yyyy`, `[$-409]mmm-yy;@`), returning `None` for non-date, time,
    /// numeric, non-English locale, or unsupported codes.
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let primary = strip_trailing_text_section(raw)?;
        let body = strip_date_prefixes(primary)?;
        let chars: Vec<char> = body.chars().collect();
        let mut parts = Vec::new();
        let mut has_field = false;
        let mut i = 0;
        while let Some(&ch) = chars.get(i) {
            i = parse_date_token(&chars, i, ch, &mut parts, &mut has_field)?;
        }
        has_field.then_some(Self { parts })
    }

    /// Formats Excel serial day `serial` under `date1904` into a label string.
    pub(super) fn format_serial(&self, serial: i64, date1904: bool) -> Option<String> {
        let dt = DateTime::from_excel_serial(serial, date1904)?;
        let mut out = String::new();
        for part in &self.parts {
            write_date_part(dt, part, &mut out);
        }
        Some(out)
    }
}

/// Splits optional trailing `;@` (or empty) text section from a date format code.
fn strip_trailing_text_section(raw: &str) -> Option<&str> {
    let mut parts = raw.split(';');
    let first = parts.next()?.trim();
    if first.is_empty() {
        return None;
    }
    for extra in parts {
        let trimmed = extra.trim();
        if !trimmed.is_empty() && trimmed != "@" {
            return None;
        }
    }
    Some(first)
}

/// Strips optional leading `[$-...]` English/system locale bracket prefixes from `code`.
fn strip_date_prefixes(mut code: &str) -> Option<&str> {
    while let Some(rest) = code.strip_prefix('[') {
        let (token, after) = rest.split_once(']')?;
        if !is_supported_date_bracket(token) {
            return None;
        }
        code = after;
    }
    Some(code)
}

/// Whether bracket token `token` inside `[...]` is a supported English/system date locale tag.
fn is_supported_date_bracket(token: &str) -> bool {
    let Some(rest) = token.strip_prefix('$') else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let Some(locale) = rest.strip_prefix('-') else {
        return false;
    };
    let lower = locale.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "409"
            | "0409"
            | "809"
            | "0809"
            | "c09"
            | "0c09"
            | "1009"
            | "1409"
            | "1809"
            | "en-us"
            | "en-gb"
            | "en-au"
            | "en-ca"
            | "f800"
            | "x-sysdate"
    )
}

/// Consumes one token at `chars[i]` into `parts`, returning the next index.
fn parse_date_token(
    chars: &[char],
    i: usize,
    ch: char,
    parts: &mut Vec<DatePart>,
    has_field: &mut bool,
) -> Option<usize> {
    match ch {
        '\\' => {
            let escaped = *chars.get(i + 1)?;
            parts.push(DatePart::Literal(escaped.to_string()));
            Some(i + 2)
        }
        '_' => {
            let _ = *chars.get(i + 1)?;
            parts.push(DatePart::Literal(" ".to_owned()));
            Some(i + 2)
        }
        '"' => {
            let tail = chars.get(i + 1..)?;
            let rel = tail.iter().position(|&c| c == '"')?;
            let text: String = tail.get(..rel)?.iter().collect();
            parts.push(DatePart::Literal(text));
            Some(i + rel + 2)
        }
        '-' | '/' | '.' | ',' | ' ' | '\'' => {
            parts.push(DatePart::Literal(ch.to_string()));
            Some(i + 1)
        }
        'd' | 'D' | 'm' | 'M' | 'y' | 'Y' => {
            let lower = ch.to_ascii_lowercase();
            let run = chars
                .get(i..)?
                .iter()
                .take_while(|c| c.to_ascii_lowercase() == lower)
                .count();
            let part = date_field_part(lower, run)?;
            *has_field = true;
            parts.push(part);
            Some(i + run)
        }
        _ => None,
    }
}

/// Maps a run of `run` copies of `'d'`, `'m'`, or `'y'` into a [`DatePart`].
const fn date_field_part(ch: char, run: usize) -> Option<DatePart> {
    match ch {
        'd' if run >= 1 && run <= FULL_NAME_LETTERS => Some(DatePart::Day(run)),
        'm' if run >= 1 && run <= FULL_NAME_LETTERS + 1 => Some(DatePart::Month(run)),
        'y' if run == 2 || run == SHORT_NAME_LETTERS || run == YEAR_DIGITS => {
            Some(DatePart::Year(run))
        }
        _ => None,
    }
}

/// Writes one [`DatePart`] for `dt` onto `out`.
fn write_date_part(dt: DateTime, part: &DatePart, out: &mut String) {
    match part {
        DatePart::Day(1) => {
            let _ = write!(out, "{}", dt.day);
        }
        DatePart::Day(2) => {
            let _ = write!(out, "{:02}", dt.day);
        }
        DatePart::Day(n) => out.push_str(&dt.weekday_name(*n)),
        DatePart::Month(1) => {
            let _ = write!(out, "{}", dt.month);
        }
        DatePart::Month(2) => {
            let _ = write!(out, "{:02}", dt.month);
        }
        DatePart::Month(n) if *n == FULL_NAME_LETTERS + 1 => out.push_str(&dt.month_name(1)),
        DatePart::Month(n) => out.push_str(&dt.month_name(*n)),
        DatePart::Year(2) => {
            let yy = dt.year.rem_euclid(YEARS_PER_CENTURY);
            let _ = write!(out, "{yy:02}");
        }
        DatePart::Year(_) => {
            let _ = write!(out, "{:04}", dt.year);
        }
        DatePart::Literal(text) => out.push_str(text),
    }
}

/// Truncates/floors a [`Decimal`] to its whole integer part (`floor(d)`), or `None` on overflow.
pub(super) fn decimal_floor_int(value: Decimal) -> Option<i64> {
    let digits = i128::from(value.digits);
    let whole = if value.exponent >= 0 {
        let pow = i128::from(TENTHS).checked_pow(u32::try_from(value.exponent).ok()?)?;
        digits.checked_mul(pow)?
    } else {
        let drop = u32::try_from(-value.exponent).ok()?;
        match i128::from(TENTHS).checked_pow(drop) {
            Some(pow) => digits.div_euclid(pow),
            None => i128::from(-(i8::from(digits < 0))),
        }
    };
    i64::try_from(whole).ok()
}

/// Maps an Excel serial day `serial` to a monotone integer slot index in `unit`.
fn date_slot(serial: i64, unit: TimeUnit, date1904: bool) -> Option<i64> {
    let dt = DateTime::from_excel_serial(serial, date1904)?;
    match unit {
        TimeUnit::Days => Some(serial),
        TimeUnit::Months => {
            Some(i64::from(dt.year) * i64::from(MONTHS_PER_YEAR) + i64::from(dt.month - 1))
        }
        TimeUnit::Years => Some(i64::from(dt.year)),
    }
}

/// Inverse of [`date_slot`]: canonical Excel serial day (day 1 for months/years) for `slot`.
fn slot_serial(slot: i64, unit: TimeUnit, date1904: bool) -> Option<i64> {
    match unit {
        TimeUnit::Days => {
            DateTime::from_excel_serial(slot, date1904)?;
            Some(slot)
        }
        TimeUnit::Months => {
            let mpy = i64::from(MONTHS_PER_YEAR);
            let year = i32::try_from(slot.div_euclid(mpy)).ok()?;
            let month = u8::try_from(slot.rem_euclid(mpy) + 1).ok()?;
            DateTime {
                year,
                month,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
            }
            .to_excel_serial(date1904)
        }
        TimeUnit::Years => {
            let year = i32::try_from(slot).ok()?;
            DateTime {
                year,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
            }
            .to_excel_serial(date1904)
        }
    }
}

/// Output of expanding a serial numeric `<c:dateAx>` onto a uniform calendar-slot grid.
pub(super) struct ExpandedDateAxis {
    pub(super) category_names: Vec<String>,
    pub(super) label_skip: Option<u32>,
    pub(super) empty_date_slots: Vec<Vec<bool>>,
    pub(super) places: CategoryPlaces,
}

/// Returns whether the first series carries numeric categories (`<c:cat><c:numRef>` or `<c:numLit>`)
/// with at least one non-blank entry.
pub(super) fn has_numeric_categories(series: &[ChartSeries]) -> bool {
    series.first().is_some_and(|s| {
        matches!(
            &s.categories,
            CategoryCache::Numbers { points, .. } if points.iter().any(Option::is_some)
        )
    })
}

/// Whether `axis` is a supported serial numeric `<c:dateAx>` under `rules`.
pub(super) fn is_numeric_date_axis(
    axis: &Axis,
    numeric_categories: bool,
    rules: PlotRules,
) -> bool {
    axis.kind == AxisKind::Date
        && numeric_categories
        && rules.draws_style_look()
        && axis.scaling.log_base.is_none()
        && axis.major_unit.is_none_or(Decimal::is_positive)
        && axis
            .scaling
            .min
            .zip(axis.scaling.max)
            .is_none_or(|(lo, hi)| lo <= hi)
}

/// Expands `series` (and `error_bars`) onto the uniform calendar grid of `axis`, returning the
/// slot count, formatted category labels, optional explicit tick skip, and per-series empty-slot
/// masks for connecting line series across unpopulated date gaps. The grid grows by the days that
/// `trendlines` need, of an axis of days without set bounds; the other axes leave a regression
/// line out, whose x values are days, and an extended one.
pub(super) fn expand_date_axis(
    axis: &Axis,
    raw_categories: &[CategoryCache],
    series: &mut [Series],
    error_bars: &mut [Option<ErrorBars>],
    (trendlines, left_out): (&mut Vec<Trendline>, &mut LeftOutExtras),
    (date_1904, rules): (bool, PlotRules),
) -> Result<ExpandedDateAxis, ChartReason> {
    let base_unit = axis.base_time_unit.unwrap_or(TimeUnit::Days);
    let series_slots = collect_series_slots(raw_categories, base_unit, date_1904)?;
    let (data_min, data_max) = data_slot_bounds(&series_slots)?;
    let (min_slot, max_slot) =
        resolve_slot_bounds(axis, (data_min, data_max), base_unit, date_1904)?;
    let count = usize::try_from(max_slot.checked_sub(min_slot).ok_or(ChartReason::Axes)? + 1)
        .ok()
        .filter(|&n| n > 0 && n <= MAX_CHART_DATE_SLOTS)
        .ok_or(ChartReason::Axes)?;
    if base_unit != TimeUnit::Days {
        let drawn = trendlines.len();
        trendlines.retain(|line| !line.kind.is_regression());
        left_out.trendlines |= trendlines.len() < drawn;
    }
    // A day before the first one that a serial counts has no label.
    let most_before = usize::try_from(min_slot - 1).unwrap_or(0);
    let limits = if axis.scaling.min.is_some() || axis.scaling.max.is_some() {
        (0, count)
    } else {
        (most_before, MAX_CHART_DATE_SLOTS)
    };
    let (before, after) = added_categories(trendlines, count, limits, left_out);
    let slots_of = |count: usize| i64::try_from(count).map_err(|_| ChartReason::Axes);
    let (min_slot, max_slot) = (min_slot - slots_of(before)?, max_slot + slots_of(after)?);
    let count = count + before + after;
    let (label_skip, tick_mask) =
        resolve_major_ticks(axis, (min_slot, max_slot, count), base_unit, date_1904)?;
    let format_code = effective_date_format_code(axis, raw_categories.first());
    let category_names = if axis.deleted || axis.labels == LabelPosition::None {
        vec![String::new(); count]
    } else {
        format_slot_labels(
            (min_slot, count),
            (base_unit, date_1904),
            tick_mask.as_deref(),
            &format_code,
            rules,
        )?
    };
    let mut empty_date_slots = Vec::with_capacity(series.len());
    for (idx, one) in series.iter_mut().enumerate() {
        let slots = series_slots
            .get(idx)
            .or_else(|| series_slots.first())
            .ok_or(ChartReason::Axes)?;
        let empty = scatter_series(
            one,
            error_bars.get_mut(idx).and_then(Option::as_mut),
            slots,
            min_slot,
            count,
        )?;
        empty_date_slots.push(empty);
    }
    Ok(ExpandedDateAxis {
        category_names,
        label_skip,
        empty_date_slots,
        places: CategoryPlaces {
            origin: min_slot,
            first: data_min,
            last: data_max,
        },
    })
}

/// Converts each series' numeric category cache into calendar slot indices in `unit`.
fn collect_series_slots(
    raw_categories: &[CategoryCache],
    unit: TimeUnit,
    date1904: bool,
) -> Result<Vec<Vec<Option<i64>>>, ChartReason> {
    let mut all: Vec<Vec<Option<i64>>> = Vec::with_capacity(raw_categories.len());
    for cache in raw_categories {
        let CategoryCache::Numbers { points, .. } = cache else {
            if matches!(cache, CategoryCache::Omitted)
                && let Some(first) = all.first()
            {
                all.push(first.clone());
                continue;
            }
            return Err(ChartReason::Axes);
        };
        let mut slots = Vec::with_capacity(points.len());
        for pt in points {
            match pt {
                Some(dec) => {
                    let serial = decimal_floor_int(*dec).ok_or(ChartReason::Axes)?;
                    let slot = date_slot(serial, unit, date1904).ok_or(ChartReason::Axes)?;
                    slots.push(Some(slot));
                }
                None => slots.push(None),
            }
        }
        all.push(slots);
    }
    Ok(all)
}

/// The first and the last slot of the points of all series.
fn data_slot_bounds(series_slots: &[Vec<Option<i64>>]) -> Result<(i64, i64), ChartReason> {
    let slots = || series_slots.iter().flatten().flatten().copied();
    slots().min().zip(slots().max()).ok_or(ChartReason::Axes)
}

/// Resolves `[min_slot, max_slot]` from data bounds and explicit `<c:scaling>` `min`/`max`.
fn resolve_slot_bounds(
    axis: &Axis,
    (data_min, data_max): (i64, i64),
    unit: TimeUnit,
    date1904: bool,
) -> Result<(i64, i64), ChartReason> {
    let bound_slot = |dec: Option<Decimal>, fallback: i64| -> Result<i64, ChartReason> {
        match dec {
            Some(d) => {
                let serial = decimal_floor_int(d).ok_or(ChartReason::Axes)?;
                date_slot(serial, unit, date1904).ok_or(ChartReason::Axes)
            }
            None => Ok(fallback),
        }
    };
    let min_slot = bound_slot(axis.scaling.min, data_min)?;
    let max_slot = bound_slot(axis.scaling.max, data_max)?;
    if min_slot > max_slot || data_min < min_slot || data_max > max_slot {
        return Err(ChartReason::Axes);
    }
    Ok((min_slot, max_slot))
}

/// Resolves explicit `majorUnit` / `majorTimeUnit` into either a uniform `tickLblSkip` or a
/// per-slot tick visibility mask (when stepping months/years on a daily base axis).
fn resolve_major_ticks(
    axis: &Axis,
    (min_slot, max_slot, count): (i64, i64, usize),
    base_unit: TimeUnit,
    date1904: bool,
) -> Result<(Option<u32>, Option<Vec<bool>>), ChartReason> {
    let Some(unit_dec) = axis.major_unit else {
        return Ok((axis.label_skip, None));
    };
    let step = decimal_floor_int(unit_dec)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v >= 1)
        .ok_or(ChartReason::Axes)?;
    let major_unit = axis.major_time_unit.unwrap_or(base_unit);
    match (base_unit, major_unit) {
        (TimeUnit::Days, TimeUnit::Days)
        | (TimeUnit::Months, TimeUnit::Months)
        | (TimeUnit::Years, TimeUnit::Years) => Ok((Some(step), None)),
        (TimeUnit::Months, TimeUnit::Years) => Ok((
            Some(
                step.checked_mul(u32::from(MONTHS_PER_YEAR))
                    .ok_or(ChartReason::Axes)?,
            ),
            None,
        )),
        (TimeUnit::Days, TimeUnit::Months | TimeUnit::Years) => {
            let mask =
                calendar_day_tick_mask((min_slot, max_slot, count), step, major_unit, date1904)?;
            Ok((None, Some(mask)))
        }
        _ => Err(ChartReason::Axes),
    }
}

/// Builds a boolean mask over `count` daily slots marking ticks stepped by `step` `major_unit`s
/// starting from `min_slot`.
fn calendar_day_tick_mask(
    (min_slot, max_slot, count): (i64, i64, usize),
    step: u32,
    major_unit: TimeUnit,
    date1904: bool,
) -> Result<Vec<bool>, ChartReason> {
    let start = DateTime::from_excel_serial(min_slot, date1904).ok_or(ChartReason::Axes)?;
    let mut mask = vec![false; count];
    let step_i64 = i64::from(step);
    let mpy = i64::from(MONTHS_PER_YEAR);
    let start_months = i64::from(start.year) * mpy + i64::from(start.month - 1);
    for k in 0..count {
        let k_i64 = i64::try_from(k).map_err(|_| ChartReason::Axes)?;
        let (year, month) = match major_unit {
            TimeUnit::Months => {
                let m = start_months
                    .checked_add(k_i64 * step_i64)
                    .ok_or(ChartReason::Axes)?;
                (
                    i32::try_from(m.div_euclid(mpy)).map_err(|_| ChartReason::Axes)?,
                    u8::try_from(m.rem_euclid(mpy) + 1).map_err(|_| ChartReason::Axes)?,
                )
            }
            TimeUnit::Years => (
                start
                    .year
                    .checked_add(i32::try_from(k_i64 * step_i64).map_err(|_| ChartReason::Axes)?)
                    .ok_or(ChartReason::Axes)?,
                start.month,
            ),
            TimeUnit::Days => return Err(ChartReason::Axes),
        };
        let dt = DateTime {
            year,
            month,
            day: start.day.min(days_in_month(year, month)),
            hour: 0,
            minute: 0,
            second: 0,
        };
        let Some(serial) = dt.to_excel_serial(date1904) else {
            break;
        };
        if serial > max_slot {
            break;
        }
        if let Some(slot) = usize::try_from(serial - min_slot)
            .ok()
            .and_then(|idx| mask.get_mut(idx))
        {
            *slot = true;
        }
    }
    Ok(mask)
}

/// Chooses the effective format code for a `<c:dateAx>`: own unlinked `c:numFmt`, else cache
/// `c:formatCode` when non-General, else linked `c:numFmt/@formatCode`, else `"General"`.
fn effective_date_format_code(axis: &Axis, first: Option<&CategoryCache>) -> FormatCode {
    if let Some(own) = &axis.own_format {
        return own.clone();
    }
    if let Some(CategoryCache::Numbers { format, .. }) = first
        && !format.is_general()
    {
        return format.clone();
    }
    if let Some(linked) = &axis.raw_format {
        return linked.clone();
    }
    FormatCode::general()
}

/// Formats the `count` calendar slot labels starting at `min_slot`.
fn format_slot_labels(
    (min_slot, count): (i64, usize),
    (unit, date1904): (TimeUnit, bool),
    tick_mask: Option<&[bool]>,
    format_code: &FormatCode,
    rules: PlotRules,
) -> Result<Vec<String>, ChartReason> {
    let date_fmt = DateFormat::parse(&format_code.0);
    let num_fmt = if date_fmt.is_none() {
        Some(
            format_code
                .decided(rules, LabelPlace::CategoryAxis)
                .ok_or(ChartReason::OtherNumberFormat)?,
        )
    } else {
        None
    };
    let mut labels = Vec::with_capacity(count);
    for k in 0..count {
        if tick_mask.is_some_and(|mask| !mask.get(k).copied().unwrap_or(false)) {
            labels.push(String::new());
            continue;
        }
        let slot = min_slot + i64::try_from(k).map_err(|_| ChartReason::Axes)?;
        let serial = slot_serial(slot, unit, date1904).ok_or(ChartReason::Axes)?;
        let text = if let Some(df) = &date_fmt {
            df.format_serial(serial, date1904)
                .ok_or(ChartReason::Axes)?
        } else if let Some(nf) = &num_fmt {
            let dec = Decimal {
                digits: serial,
                exponent: 0,
            };
            plain_written(&nf.write(dec).ok_or(ChartReason::OtherNumberFormat)?)
                .ok_or(ChartReason::OtherNumberFormat)?
        } else {
            return Err(ChartReason::OtherNumberFormat);
        };
        labels.push(text);
    }
    Ok(labels)
}

/// Scatters one series' values, point labels, per-point bar fills, and custom error bars from raw
/// point indices onto `0..count` calendar slots, returning a boolean mask of unpopulated slots.
fn scatter_series(
    one: &mut Series,
    error_bar: Option<&mut ErrorBars>,
    slots: &[Option<i64>],
    min_slot: i64,
    count: usize,
) -> Result<Vec<bool>, ChartReason> {
    let mut scattered = vec![None; count];
    let mut empty = vec![true; count];
    let mut mapping: Vec<Option<usize>> = vec![None; one.values.len()];
    for (i, (&val, slot_opt)) in one.values.iter().zip(slots).enumerate() {
        let Some(slot) = *slot_opt else {
            continue;
        };
        let target = usize::try_from(slot - min_slot).map_err(|_| ChartReason::Axes)?;
        let Some(dest) = scattered.get_mut(target) else {
            return Err(ChartReason::Axes);
        };
        let Some(is_empty) = empty.get_mut(target) else {
            return Err(ChartReason::Axes);
        };
        if !*is_empty && val.is_some() {
            return Err(ChartReason::Axes);
        }
        *dest = val;
        *is_empty = false;
        if let Some(slot_map) = mapping.get_mut(i) {
            *slot_map = Some(target);
        }
    }
    one.values = scattered;
    remap_series_extras(one, error_bar, &mapping, count);
    Ok(empty)
}

/// Remaps per-point label overrides/formats, bar fills, and custom error bars using `mapping`.
pub(super) fn remap_series_extras(
    one: &mut Series,
    error_bar: Option<&mut ErrorBars>,
    mapping: &[Option<usize>],
    count: usize,
) {
    let remap_idx = |idx: usize| mapping.get(idx).copied().flatten();
    if let SeriesLabels::Values(labels) = &mut one.labels {
        labels.point_formats = std::mem::take(&mut labels.point_formats)
            .into_iter()
            .filter_map(|(i, f)| Some((remap_idx(i)?, f)))
            .collect();
        labels.point_overrides = std::mem::take(&mut labels.point_overrides)
            .into_iter()
            .filter_map(|(i, ov)| Some((remap_idx(i)?, ov)))
            .collect();
    }
    remap_series_fill(&mut one.fill, mapping, count);
    if let Some(eb) = error_bar {
        remap_error_bars(eb, mapping, count);
    }
}

/// Remaps per-point fill vectors on `fill` onto `0..count` slots using `mapping`.
fn remap_series_fill(fill: &mut SeriesFill, mapping: &[Option<usize>], count: usize) {
    match fill {
        SeriesFill::Points(colors) => {
            if let Some(first) = colors.first().cloned() {
                let mut out = vec![first; count];
                for (i, c) in colors.iter().enumerate() {
                    if let Some(dest) = mapping
                        .get(i)
                        .copied()
                        .flatten()
                        .and_then(|t| out.get_mut(t))
                    {
                        *dest = c.clone();
                    }
                }
                *colors = out;
            }
        }
        SeriesFill::BarPoints { base, points, .. } => {
            let mut out = vec![(**base).clone(); count];
            for (i, p) in points.iter().enumerate() {
                if let Some(dest) = mapping
                    .get(i)
                    .copied()
                    .flatten()
                    .and_then(|t| out.get_mut(t))
                {
                    *dest = p.clone();
                }
            }
            *points = out;
        }
        SeriesFill::Color(_)
        | SeriesFill::Gradient(_)
        | SeriesFill::Pattern(_)
        | SeriesFill::None => {}
    }
}

/// Remaps custom per-point error-bar arrays onto `0..count` slots using `mapping`.
fn remap_error_bars(eb: &mut ErrorBars, mapping: &[Option<usize>], count: usize) {
    let ErrorBarValue::Custom { plus, minus } = &mut eb.value else {
        return;
    };
    for vec in [plus, minus] {
        let mut out = vec![None; count];
        for (i, &v) in vec.iter().enumerate() {
            if let Some(dest) = mapping
                .get(i)
                .copied()
                .flatten()
                .and_then(|t| out.get_mut(t))
            {
                *dest = v;
            }
        }
        *vec = out;
    }
}
