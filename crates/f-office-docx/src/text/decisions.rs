//! The text decision module: the target's decisions about the widths and advances of glyphs
//! and about the faces that a run's text takes, made on the settings that a shaper applies to
//! every run ([`ShaperSettings`]).

use f_office_fonts::{FamilyName, KerningSource};
use f_office_units::Length;

use super::face::{DrawnGlow, DrawnReflection, DrawnShadow, TextRelief};
use super::script::{InvisibleKind, invisible_kind, mirror};
use super::{
    AUTOMATIC_HYPHEN, Edges, HintLanguage, HintedLatin, HintedSet, LINE_END_HYPHEN,
    MISSING_COMPLEX, MISSING_COMPLEX_ARABIC_SERIF, MISSING_COMPLEX_SERIF, MISSING_SYMBOL_OTHER,
    MISSING_SYMBOL_ROMAN, MISSING_THAI_OTHER, MISSING_THAI_SERIF, MISSING_UNICODE_SYMBOL,
    MISSING_WITH_THEME, MISSING_WITHOUT_THEME, MathRoom, MissingFontSet, NON_BREAKING_HYPHEN,
    OPERATOR_BREAK_SPACE, RunLines, SOFT_HYPHEN, ScriptMove, ScriptScale, ShadowRoom, SymbolFont,
    ThemeScript, charset_serif,
};
use crate::FaceMetrics;
use crate::font_choice::HELVETICA;
use crate::params::{
    ADVANCE_PARTS_PER_POINT, HIGHLIGHT_COLORS, OUTLINE_THEME_COLOR, SIX_WEB_HIGHLIGHT_COLORS,
    SYMBOL_AREA, SYMBOL_BULLET,
};
use crate::props::{
    EastAsianScript, HighlightColor, RunProps, Strike, TextGlow, TextReflection, TextShadow,
    ThemeBidiScript, Underline,
};
use crate::quirks::{
    ArabicStretchNeutrals, CharsetClassFaces, ComplexItalicFace, DeviceAdvance,
    DisplayFractionRoom, FixedSpaceWidths, GlyphEdgeCheck, GridAdvances, HelveticaLine,
    HighlightColors, HintedFontSide, HintedSlot, InvisibleCharacters, KernedDeviceWidths,
    LatinAlternate, LigatureSteps, LineFitUnit, LineHeight, MirroredBracketText,
    MissingComplexFont, MissingComplexOthers, MissingFontFallback, MissingFontSets,
    MissingWhiteSpaceGlyph, NonBreakingHyphen, ScriptPlacement, ScriptRoom, ScriptSize,
    ShapedGlyphText, SubstituteFaces, SuffixedFontNames, SymbolText, SyntheticBoldWidth,
    TextOutlineColor, TextShadows, ThemeEastAsian, WrittenWidths,
};
use crate::styles::{
    EntrySet, FontClass, FontEntry, FullWidthSpacing, PunctuationKerning, SetSource, Settings,
    SpaceBalance, SuffixCharset,
};

/// What the shaper does with a character of a text, from the target's
/// `InvisibleCharacters`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Invisible {
    /// The character takes its font's glyph, as any other character does.
    Drawn,
    /// The character takes no room, draws nothing and does not size its line.
    Left,
    /// A variation selector that joins the character before it in its paragraph: none inside
    /// its run, and one that opens its run is drawn as its font's missing glyph, which the
    /// layout makes a mark without width that sizes the line when a character comes before
    /// it in the paragraph.
    Joined,
}

/// The drawn text effects of a run resolved for the current target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct DrawnEffects {
    /// Drawn shadow (`w14:shadow`, or else legacy `w:shadow`).
    pub(super) shadow: Option<DrawnShadow>,
    /// Drawn glow (`w14:glow`).
    pub(super) glow: Option<DrawnGlow>,
    /// Drawn reflection (`w14:reflection`).
    pub(super) reflection: Option<DrawnReflection>,
    /// Drawn legacy relief (`w:emboss` or `w:imprint`).
    pub(super) relief: Option<TextRelief>,
    /// Whether legacy `w:outline` is active (without `w14:textOutline` or legacy relief).
    pub(super) legacy_outline: bool,
    /// Whether `w14:shadow` is drawn.
    pub(super) w14_shadow: bool,
    /// Whether legacy WordprocessingML effects (`w:shadow`, `w:outline`, `w:emboss`, `w:imprint`)
    /// are drawn on this target.
    pub(super) legacy: bool,
}

/// What a shaper and its forks apply to every run: the document's settings and the target's
/// quirks that shaping asks, made once for a layout ([`Self::of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShaperSettings {
    /// Whether runs may turn on standard ligatures: not in a compatibility mode before 14.
    pub ligatures: bool,
    /// Whether OpenType figure features (`w14:numSpacing`, `w14:numForm`) are enabled.
    pub(crate) open_type_figures: crate::styles::OpenTypeFigures,
    /// Whether kerned runs close up pairs of East Asian punctuation marks, the document's
    /// setting.
    pub punctuation_kerning: PunctuationKerning,
    /// Whether `w:noPunctuationKerning` explicitly disables East Asian punctuation kerning.
    pub(crate) no_punctuation_kerning: bool,
    /// How much of its run's character spacing a full-width character takes, the document's
    /// setting.
    pub full_width_spacing: FullWidthSpacing,
    /// How wide a space next to East Asian text is, the document's setting.
    pub space_balance: SpaceBalance,
    /// The script of the document's East Asian language (`w:themeFontLang w:eastAsia`).
    pub east_asian_script: Option<EastAsianScript>,
    /// How `w:themeFontLang w:bidi` resolves `minorBidi` and `majorBidi` theme fonts.
    pub(crate) bidi_theme_script: Option<ThemeBidiScript>,
    /// ISO 15924 script tag from `w:themeFontLang w:val` for resolving `minorHAnsi`/`majorHAnsi`.
    pub(crate) latin_theme_script: Option<&'static str>,
    /// The rules of the document's compatibility mode where they reach the shaper: the steps
    /// of a kerned run (`KernedDeviceWidths::in_run`).
    pub mode_rules: crate::mode::ModeRules,
    /// The variant of every quirk that the target's profile names, with which the methods of
    /// this module decide.
    pub quirks: crate::quirks::Quirks,
    /// One dot of the target's layout device, to which the edges of a superscript or
    /// subscript round and at whose pixels per em the shaper reads a font's pixel heights.
    pub dot: crate::grid::Dot,
    /// Southeast Asian scripts enabled for dictionary/LSTM line breaking.
    pub(crate) sea_line_break: super::face::SeaLineBreak,
    /// Whether the styles part has no `w:rPrDefault`, so that the runs take the default run
    /// properties of Word's template.
    pub(crate) template_run_defaults: bool,
}

impl ShaperSettings {
    /// The settings of a shaper for a document with the settings `settings`, on a target with
    /// the quirks `quirks` whose device has the dot `dot`: the one place where the shaper
    /// takes the document's settings and the target's quirks.
    #[must_use]
    pub fn of(settings: &Settings, quirks: &crate::quirks::Quirks, dot: crate::grid::Dot) -> Self {
        Self {
            ligatures: settings.mode_rules.joins_ligatures(),
            open_type_figures: settings.open_type_figures,
            punctuation_kerning: settings.punctuation_kerning,
            no_punctuation_kerning: settings.no_punctuation_kerning
                == crate::styles::CompatFlag::On,
            full_width_spacing: settings.full_width_spacing,
            space_balance: settings.space_balance,
            east_asian_script: settings.east_asian_script,
            bidi_theme_script: settings.bidi_theme_script,
            latin_theme_script: settings.latin_theme_script,
            mode_rules: settings.mode_rules,
            quirks: *quirks,
            dot,
            sea_line_break: super::face::SeaLineBreak::NONE,
            template_run_defaults: false,
        }
    }

    /// Returns a copy with Southeast Asian word-boundary line breaking configured.
    #[must_use]
    pub(crate) const fn with_sea_line_break(
        mut self,
        sea_line_break: super::face::SeaLineBreak,
    ) -> Self {
        self.sea_line_break = sea_line_break;
        self
    }

    /// Returns a copy for a document whose styles part has no `w:rPrDefault` when
    /// `template_run_defaults` holds.
    #[must_use]
    pub(crate) const fn with_template_run_defaults(mut self, template_run_defaults: bool) -> Self {
        self.template_run_defaults = template_run_defaults;
        self
    }

    /// The settings of a shaper for a document with the default settings on the base target,
    /// for tests.
    #[cfg(test)]
    #[must_use]
    pub fn base() -> Self {
        Self::of(
            &Settings::default(),
            &crate::grid::base_quirks(),
            crate::grid::base_device().dot_size(),
        )
    }

    /// The settings of [`Self::base`] on the base target's configuration with some quirks of
    /// another variant (`change`), for a test that names the variant that it means.
    #[cfg(test)]
    #[must_use]
    pub fn base_with(
        change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
    ) -> Self {
        let profile = change(&crate::profile::Profile::base());
        Self::of(
            &Settings::default(),
            &profile.quirks(),
            profile.device().dot_size(),
        )
    }
}

impl ShaperSettings {
    /// Half of the full-width cell closed up by East Asian punctuation kerning for a shortened
    /// mark of size `mark_size` and raw run spacing `mark_spacing`, or `None` when punctuation
    /// kerning is inactive for a document whose default run properties have `east_asian_default`.
    #[must_use]
    pub(super) fn punctuation_kerning_half(
        self,
        east_asian_default: bool,
        mark_size: Length,
        mark_spacing: Length,
    ) -> Option<Length> {
        // quirk: EastAsianAutoSpace (src/quirks.rs)
        let active = self.punctuation_kerning == PunctuationKerning::On
            || (east_asian_default
                && !self.no_punctuation_kerning
                && self.quirks.east_asian_auto_space
                    == crate::quirks::EastAsianAutoSpace::AverageWidthHalf);
        if !active {
            return None;
        }
        let spacing_pitch = if self.full_width_spacing == FullWidthSpacing::Twice {
            mark_spacing * 2
        } else {
            mark_spacing
        };
        Some(
            (mark_size + spacing_pitch)
                .max(Length::ZERO)
                .div_toward_zero(2),
        )
    }

    /// The integer average-width scale ratio `(floor(average * percent / 100), average)` for a
    /// character-scaled run (`w:w`) under `ScaledSteps::NominalSum`, or `None` outside scaled
    /// runs, on targets using `ScaledSteps::DrawnSize`, or when the ratio is degenerate.
    #[must_use]
    pub(super) fn average_width_scale(
        self,
        percent: Option<i64>,
        average: i64,
    ) -> Option<(i64, i64)> {
        // quirk: ScaledSteps::NominalSum (src/quirks.rs)
        match self.quirks.scaled_steps {
            crate::quirks::ScaledSteps::DrawnSize => None,
            crate::quirks::ScaledSteps::NominalSum => {
                let percent = percent.filter(|&p| p > 0 && p != f_office_units::scale::PERCENT)?;
                if average <= 0 {
                    return None;
                }
                let scaled = (average * percent).div_euclid(f_office_units::scale::PERCENT);
                (scaled > 0).then_some((scaled, average))
            }
        }
    }

    /// The least height that the vertical variant of a growing n-ary operator must reach for an
    /// element whose need about the math axis is `need`, or none where the variant covers the
    /// element's ink instead (`NaryGrowth::Cover`).
    #[must_use]
    pub(super) fn nary_least_height(self, need: Length) -> Option<Length> {
        match self.quirks.nary_growth {
            crate::quirks::NaryGrowth::Cover => None,
            // quirk: NaryGrowth::AxisShare (src/quirks.rs)
            crate::quirks::NaryGrowth::AxisShare => {
                let (share, of) = crate::params::MATH_NARY_GROWTH_SHARE;
                Some((need * share).div_round(of))
            }
        }
    }

    /// The room in its line of the shadow, glow, and reflection of a run's text with line
    /// `(ascent, descent, size)` (the full size of a superscript or a subscript): on a target
    /// whose shadows of text take a share of their lengths by the size (`TextShadows::Scaled`),
    /// the maximum of their rooms above and below, and none elsewhere.
    pub(super) fn shadow_room(
        self,
        (shadow, glow, reflection): (Option<TextShadow>, Option<TextGlow>, Option<TextReflection>),
        (ascent, descent, size): (Length, Length, Length),
    ) -> ShadowRoom {
        match self.quirks.text_shadows {
            TextShadows::Unknown => ShadowRoom::default(),
            // quirk: TextShadows::Scaled (src/quirks.rs)
            TextShadows::Scaled => {
                let s = shadow.map_or_else(ShadowRoom::default, |s| super::shadow::room(s, size));
                let g =
                    glow.map_or_else(ShadowRoom::default, |g| super::shadow::glow_room(g, size));
                let r = reflection.map_or_else(ShadowRoom::default, |r| {
                    super::shadow::reflection_room(r, (ascent, descent, size))
                });
                ShadowRoom {
                    above: s.above.max(g.above).max(r.above),
                    below: s.below.max(g.below).max(r.below),
                }
            }
        }
    }

    /// The color of the line along a run's glyphs whose solid fill names a color of the theme:
    /// yellow where the target draws every such line yellow (`TextOutlineColor::Yellow`), and
    /// where it draws the theme's color (`TextOutlineColor::Theme`) that color, `theme`, as the
    /// reader resolved it in the document's theme, or the run's text color `text` where the
    /// reader resolved none.
    pub(super) fn theme_outline_color(
        self,
        theme: Option<[u8; 3]>,
        text: f_office_paint::Rgb,
    ) -> f_office_paint::Rgb {
        match self.quirks.text_outline_color {
            TextOutlineColor::Yellow => {
                let [r, g, b] = OUTLINE_THEME_COLOR;
                f_office_paint::Rgb { r, g, b }
            }
            // quirk: TextOutlineColor::Theme (src/quirks.rs)
            TextOutlineColor::Theme => {
                theme.map_or(text, |[r, g, b]| f_office_paint::Rgb { r, g, b })
            }
        }
    }

    /// The color in which the target fills a run highlighted in `color`: the color of its name
    /// in the table of ECMA-376 (`HighlightColors::Specified`), or, in a document of a
    /// compatibility mode from `WEB_HIGHLIGHT_MODE`, in Word for Windows' table, whose 6 names
    /// `darkBlue`, `darkCyan`, `darkGreen`, `darkRed`, `darkGray` and `lightGray` take the
    /// web's color of the same name (`HighlightColors::SixWebColors`).
    pub(super) fn highlight_color(self, color: HighlightColor) -> f_office_paint::Rgb {
        let [r, g, b] = match self.quirks.highlight_colors {
            HighlightColors::Specified => color.in_table(&HIGHLIGHT_COLORS),
            // quirk: HighlightColors::SixWebColors (src/quirks.rs)
            HighlightColors::SixWebColors => {
                if self.mode_rules.takes_web_highlight_colors() {
                    color.in_table(&SIX_WEB_HIGHLIGHT_COLORS)
                } else {
                    color.in_table(&HIGHLIGHT_COLORS)
                }
            }
        };
        f_office_paint::Rgb { r, g, b }
    }

    /// The drawn text effects of a run with `props` at drawn size `size` and line metrics
    /// `(ascent, descent, line_size)`, with `outline` along its glyphs, if any: on a target whose
    /// text shadows scale with size (`TextShadows::Scaled`), resolves `w14:shadow`, `w14:glow`,
    /// `w14:reflection`, and legacy WordprocessingML text effects (`w:shadow`, `w:outline`,
    /// `w:emboss`, `w:imprint`), and none elsewhere.
    pub(super) fn drawn_text_effects(
        self,
        props: &RunProps,
        outline: Option<f_office_paint::Outline>,
        size: Length,
        metrics: (Length, Length, Length),
    ) -> DrawnEffects {
        match self.quirks.text_shadows {
            TextShadows::Unknown => DrawnEffects::default(),
            // quirk: TextShadows::Scaled (src/quirks.rs)
            TextShadows::Scaled => {
                let line_size = metrics.2;
                let scaled = super::shadow::scaled_run(props);
                let w14_shadow = props
                    .shadow
                    .and_then(|s| super::shadow::drawn(s, outline, scaled, line_size));
                let glow = props
                    .glow
                    .and_then(|g| super::shadow::drawn_glow(g, scaled, line_size));
                let reflection = props
                    .reflection
                    .as_deref()
                    .copied()
                    .and_then(|r| super::shadow::drawn_reflection(r, outline, scaled, metrics));
                let relief = if props.emboss.unwrap_or(false) {
                    Some(TextRelief::Emboss)
                } else if props.imprint.unwrap_or(false) {
                    Some(TextRelief::Imprint)
                } else {
                    None
                };
                let legacy_shadow = w14_shadow.is_none()
                    && relief.is_none()
                    && props.legacy_shadow.unwrap_or(false);
                let legacy_outline =
                    outline.is_none() && relief.is_none() && props.legacy_outline.unwrap_or(false);
                let shadow = w14_shadow
                    .or_else(|| legacy_shadow.then(|| super::shadow::legacy_shadow(size)));
                DrawnEffects {
                    shadow,
                    glow,
                    reflection,
                    relief,
                    legacy_outline,
                    w14_shadow: w14_shadow.is_some(),
                    legacy: true,
                }
            }
        }
    }

    /// The target face of a font, which `face` gives, when the target's device steps glyphs by
    /// whole dots, so that the glyphs of its own faces take the device widths that the face's
    /// instructions give (`GridAdvances::RightEdgeSteps`). `None` on a device that does not.
    pub(crate) fn device_width_face<T>(self, face: impl FnOnce() -> Option<T>) -> Option<T> {
        // quirk: GridAdvances::RightEdgeSteps (src/quirks.rs)
        match self.quirks.grid_advances {
            GridAdvances::RightEdgeSteps => face(),
            GridAdvances::RoundToPdfSteps => None,
        }
    }

    /// Whether a run steps as a kerned run, and then whether as a face that stands in for the
    /// run's font: a run that kerns (`kerned`) with its face's standing (`stands_in`), and
    /// under `LigatureSteps::AsKernedRun` a run whose standard ligatures are on (`ligatures`),
    /// as a face under its own name. Nothing for a run that steps as one without kerning.
    pub(crate) fn kerned_steps_of(
        self,
        kerned: bool,
        ligatures: bool,
        stands_in: bool,
    ) -> Option<bool> {
        // quirk: LigatureSteps (src/quirks.rs), whose variant the target carries.
        match self.quirks.ligature_steps {
            LigatureSteps::AsKernedRun if ligatures => Some(false),
            LigatureSteps::AsKernedRun | LigatureSteps::AsTheirRun => kerned.then_some(stands_in),
        }
    }

    /// How a glyph for `ch` of a kerned run steps, for a face whose kerning comes from `source`
    /// and that stands in for the run's font (`stands_in`) or not: the target's variant in the
    /// document's mode and the face's kerning source, which a stand-in face can change.
    fn kerned_steps(
        self,
        (source, stands_in): (KerningSource, bool),
        ch: char,
    ) -> KernedDeviceWidths {
        let steps =
            self.quirks
                .kerned_device_widths
                .in_run(self.mode_rules, source, self.shown_char(ch));
        // quirk: DeviceAdvance::ExtrasOnTheirOwn (src/quirks.rs)
        self.quirks.device_advance.stand_in_steps(steps, stands_in)
    }

    /// The device width `width` of a glyph for `ch` of a run that is kerned (`kerned`, with its
    /// face's kerning source and whether the face stands in) or not: kept unless the kerned run
    /// steps without device widths (`KernedDeviceWidths` other than `Own` and
    /// `OwnWithKerningOnItsOwn`, after `KernedDeviceWidths::in_run`).
    pub(crate) fn kerned_device_width<T>(
        self,
        kerned: Option<(KerningSource, bool)>,
        ch: char,
        width: Option<T>,
    ) -> Option<T> {
        // quirk: KernedDeviceWidths (src/quirks.rs), whose variant the run takes.
        let dropped = kerned.is_some_and(|run| {
            !matches!(
                self.kerned_steps(run, ch),
                KernedDeviceWidths::Own | KernedDeviceWidths::OwnWithKerningOnItsOwn
            )
        });
        width.filter(|_| !dropped)
    }

    /// The part of a glyph's pair kerning `kerning` that the device steps in whole dots on its
    /// own, as character spacing, in a kerned run (`kerned`) that steps so
    /// (`KernedDeviceWidths::OwnWithKerningOnItsOwn` after `KernedDeviceWidths::in_run`): all of
    /// it there, and zero elsewhere.
    pub(crate) fn kerning_on_its_own(
        self,
        kerned: Option<(KerningSource, bool)>,
        ch: char,
        kerning: Length,
    ) -> Length {
        // quirk: KernedDeviceWidths::OwnWithKerningOnItsOwn (src/quirks.rs)
        match kerned.map(|run| self.kerned_steps(run, ch)) {
            Some(KernedDeviceWidths::OwnWithKerningOnItsOwn) => kerning,
            _ => Length::ZERO,
        }
    }

    /// Whether the device steps a glyph for `ch` of a kerned run (`kerned`) by its exact distance
    /// rounded without the bias (`KernedDeviceWidths::Nearest` after
    /// `KernedDeviceWidths::in_run`).
    pub(crate) fn steps_without_bias(
        self,
        kerned: Option<(KerningSource, bool)>,
        ch: char,
    ) -> bool {
        // quirk: KernedDeviceWidths::Nearest (src/quirks.rs)
        kerned.map(|run| self.kerned_steps(run, ch)) == Some(KernedDeviceWidths::Nearest)
    }

    /// The table that a pair of glyphs `(left, right)` with size matches `sizes`
    /// (`(same_drawn, same_nominal)`) in a kerned run reads, by the target's variant in the
    /// document's mode (`KerningTableRead::for_pair`), or `None` where the target suppresses
    /// kerning across either character, rejects the size match, or skips legacy `kern`-table
    /// fallback when OpenType features are active (`open_type_legacy_face`).
    pub(crate) fn kerning_table(
        self,
        (left, right): (char, char),
        sizes: (bool, bool),
        open_type_legacy_face: bool,
    ) -> Option<crate::KerningTable> {
        // quirk: KerningTableRead (src/quirks.rs), whose variant the document's mode takes.
        self.quirks.kerning_table_read.for_pair(
            self.mode_rules,
            (self.shown_char(left), self.shown_char(right)),
            sizes,
            open_type_legacy_face,
        )
    }

    /// The character that a glyph for the character `ch` shows: the hyphen-minus for a soft or
    /// automatic hyphen and for the hyphen at a line's end, the no-break space for an operator
    /// break space, and for a non-breaking hyphen
    /// U+2011 under `NonBreakingHyphen::OwnGlyph` and the hyphen-minus under `AsHyphenMinus`;
    /// every other character itself.
    pub(crate) fn shown_char(self, ch: char) -> char {
        match ch {
            SOFT_HYPHEN | AUTOMATIC_HYPHEN | LINE_END_HYPHEN => '-',
            OPERATOR_BREAK_SPACE => '\u{00A0}',
            // quirk: NonBreakingHyphen (src/quirks.rs), whose variant the target carries.
            NON_BREAKING_HYPHEN => match self.quirks.non_breaking_hyphen {
                NonBreakingHyphen::OwnGlyph => '\u{2011}',
                NonBreakingHyphen::AsHyphenMinus => '-',
            },
            _ => ch,
        }
    }

    /// What the shaper does with `ch`, one of the characters that F-Office takes as invisible
    /// or any other, in text of an equation when `math` holds: `Invisible::Drawn` for a
    /// character that it draws as any other. Text of an equation leaves every invisible
    /// character out.
    pub(crate) const fn invisible(self, ch: char, math: bool) -> Invisible {
        let Some(kind) = invisible_kind(ch) else {
            return Invisible::Drawn;
        };
        if math {
            return Invisible::Left;
        }
        match (self.quirks.invisible_characters, kind) {
            // quirk: InvisibleCharacters::TakeNoRoom (src/quirks.rs)
            (InvisibleCharacters::TakeNoRoom, _)
            // quirk: InvisibleCharacters::OperatorsDrawnSelectorsJoined (src/quirks.rs)
            | (InvisibleCharacters::OperatorsDrawnSelectorsJoined, InvisibleKind::Format) => {
                Invisible::Left
            }
            (InvisibleCharacters::OperatorsDrawnSelectorsJoined, InvisibleKind::Operator) => {
                Invisible::Drawn
            }
            (InvisibleCharacters::OperatorsDrawnSelectorsJoined, InvisibleKind::Selector) => {
                Invisible::Joined
            }
        }
    }

    /// Whether the shaper leaves `ch` out of a text whose glyphs come from the font's layout
    /// tables, in text of an equation when `math` holds: every character that it does not
    /// draw as any other.
    pub(crate) const fn leaves_out(self, ch: char, math: bool) -> bool {
        !matches!(self.invisible(ch, math), Invisible::Drawn)
    }

    /// What a synthetic bold adds to the advance of each of its glyphs of a face of the size
    /// `size`, but spaces and the later parts of a ligature: a fiftieth of the size under
    /// `SyntheticBoldWidth::WidensByFiftieth`. `None` under the other variants.
    pub(crate) fn bold_widening(self, size: Length) -> Option<Length> {
        // quirk: SyntheticBoldWidth::WidensByFiftieth (src/quirks.rs)
        (self.quirks.synthetic_bold_width == SyntheticBoldWidth::WidensByFiftieth)
            .then(|| Length::from_units(size.units() / crate::params::SYNTHETIC_BOLD_PARTS))
    }

    /// What the edge check and the segment rule count beside the advance of a glyph of a
    /// synthetic bold face of the size `size` in half-EMUs and `units_per_em` font units per em,
    /// a numerator over a denominator: one font unit of the face under
    /// `SyntheticBoldWidth::CountsAFontUnit`. `None` under the other variants.
    pub(crate) fn bold_counted_unit(self, size: i64, units_per_em: i64) -> Option<(i64, i64)> {
        // quirk: SyntheticBoldWidth::CountsAFontUnit (src/quirks.rs)
        (self.quirks.synthetic_bold_width == SyntheticBoldWidth::CountsAFontUnit)
            .then_some((size, units_per_em))
    }

    /// Scaled advance of a synthetic bold glyph inside a turned frame (`tbRlV`, `tbRl`, `btLr`)
    /// when `bold_counted_unit` is active, or `None` elsewhere.
    pub(crate) fn turned_bold_advance(self, base: Length, units_per_em: u16) -> Option<Length> {
        let (base_u, upm) = self.bold_counted_unit(base.units(), i64::from(units_per_em.max(1)))?;
        let parts = i128::from(crate::params::SYNTHETIC_BOLD_PARTS);
        let upm = i128::from(upm);
        let num = i128::from(base_u) * (upm + 1) * parts;
        let den = upm * (parts + 1);
        Some(Length::from_units(
            i64::try_from(f_office_units::div_round_i128(num, den)).unwrap_or(base_u),
        ))
    }

    /// Downward vertical-origin shift for an upright East Asian glyph of a synthetic bold face
    /// inside `tbRlV` when `bold_counted_unit` is active, or zero elsewhere.
    pub(crate) fn upright_bold_shift(self, size: Length) -> Length {
        self.bold_counted_unit(size.units(), 1)
            .map_or(Length::ZERO, |_| {
                size.div_round(crate::params::SYNTHETIC_BOLD_PARTS + 1)
            })
    }

    /// The exact advance that the edge check of right-edge steps counts for a glyph whose
    /// advance at the size is `advance`, a numerator over a positive denominator in half-EMUs
    /// (the font's advance times the size, over the font's units per em), as a numerator over a
    /// positive denominator in half-EMUs: that advance cut down to whole parts of
    /// `params::ADVANCE_PARTS_PER_POINT` under `GlyphEdgeCheck::Exact`, and the advance itself
    /// under `RoundedWithTie`, which counts the advances as the glyphs keep them.
    pub(crate) fn counted_advance(self, advance: (i64, i64)) -> (i64, i64) {
        match self.quirks.glyph_edge_check {
            // quirk: GlyphEdgeCheck::RoundedWithTie (src/quirks.rs)
            GlyphEdgeCheck::RoundedWithTie => advance,
            // quirk: GlyphEdgeCheck::Exact (src/quirks.rs)
            GlyphEdgeCheck::Exact => (
                advance_parts(advance) * Length::UNITS_PER_POINT,
                ADVANCE_PARTS_PER_POINT,
            ),
        }
    }

    /// What the line fit counts for a glyph's own advance beside the advance in whole
    /// half-EMUs that the glyph keeps for it, from `own`, which gives the own advance at the
    /// size, a numerator over a positive denominator in half-EMUs, and that kept advance, as a
    /// numerator over `params::ADVANCE_PARTS_PER_POINT` in half-EMUs: the own advance cut down
    /// to whole parts of a point less the kept advance under `LineFitUnit::Whole4096ths`, and
    /// nothing under `HalfEmus`, or where `own` gives no advance.
    pub(crate) fn fit_rounding(self, own: impl FnOnce() -> Option<((i64, i64), i64)>) -> i64 {
        match self.quirks.line_fit_unit {
            LineFitUnit::HalfEmus => 0,
            // quirk: LineFitUnit::Whole4096ths (src/quirks.rs)
            LineFitUnit::Whole4096ths => own().map_or(0, |(advance, kept)| {
                advance_parts(advance) * Length::UNITS_PER_POINT - kept * ADVANCE_PARTS_PER_POINT
            }),
        }
    }

    /// What the line fit counts for the character spacing `spacing` that a glyph's advance
    /// holds once for each of its `cells`, beside that spacing, as a numerator over
    /// `params::ADVANCE_PARTS_PER_POINT` in half-EMUs: under `LineFitUnit::Whole4096ths`, what
    /// a spacing of whole twips gains at its nearest whole part of a point, a half up, once for
    /// each cell; nothing under `HalfEmus`, or for a spacing that is not whole twips.
    pub(crate) fn spacing_fit_rounding(self, spacing: Length, cells: i64) -> i64 {
        match self.quirks.line_fit_unit {
            LineFitUnit::HalfEmus => 0,
            // quirk: LineFitUnit::Whole4096ths (src/quirks.rs)
            LineFitUnit::Whole4096ths => cells * crate::lines::whole_twips_gain(spacing),
        }
    }

    /// The width in whole thousandths of an em that the target's PDF writer writes for a glyph,
    /// where it differs from the text object's rounding of the glyph's own advance: under
    /// `WrittenWidths::HintedAdvanceAt1000`, from `widths`, which gives the glyph's advance at
    /// 1000 per em rounded from its font units (`linear`), its bi-level advance at 1000 pixels
    /// per em where the face can be hinted (`width`, else `linear`), and its advance kept at the
    /// size in thousandths (`kept`, none at a size of zero): `width` where it differs from
    /// `linear` or from `kept`. `None` under `RoundsAdvance`, where the writer's width is that
    /// rounding, and where `widths` gives none.
    pub(crate) fn written_width(
        self,
        widths: impl FnOnce() -> Option<(i64, i64, Option<i64>)>,
    ) -> Option<u16> {
        match self.quirks.written_widths {
            // quirk: WrittenWidths::RoundsAdvance (src/quirks.rs)
            WrittenWidths::RoundsAdvance => None,
            // quirk: WrittenWidths::HintedAdvanceAt1000 (src/quirks.rs)
            WrittenWidths::HintedAdvanceAt1000 => {
                let (linear, width, kept) = widths()?;
                (width != linear || kept.is_some_and(|kept| kept != width))
                    .then(|| u16::try_from(width).ok())
                    .flatten()
            }
        }
    }

    /// The character spacing `spacing` of a glyph that the device steps on its own, beside the
    /// glyph's own width (`DeviceAdvance::ExtrasOnTheirOwn`): all of it there. `None` where the
    /// spacing steps as a part of the advance.
    pub(crate) fn spacing_on_its_own<T>(self, spacing: T) -> Option<T> {
        // quirk: DeviceAdvance::ExtrasOnTheirOwn (src/quirks.rs)
        (self.quirks.device_advance == DeviceAdvance::ExtrasOnTheirOwn).then_some(spacing)
    }
}

impl ShaperSettings {
    /// The upright face that an italic complex script run takes instead of its italic face,
    /// which `upright` gives, under `ComplexItalicFace::UprightForLanguage`. `None` where the
    /// run keeps its italic face.
    pub(crate) fn complex_upright<T>(self, upright: impl FnOnce() -> Option<T>) -> Option<T> {
        match self.quirks.complex_italic_face {
            ComplexItalicFace::Italic => None,
            // quirk: ComplexItalicFace::UprightForLanguage (src/quirks.rs)
            ComplexItalicFace::UprightForLanguage => upright(),
        }
    }

    /// The family before the suffix of a suffixed font name `written`, such as Times New Roman
    /// CYR, with the suffix's character set, on a target that draws such a name with that
    /// family (`SuffixedFontNames::DrawBase`). `None` for another name, and on a target where
    /// the name is missing.
    pub(crate) fn suffixed_base(self, written: &str) -> Option<(&str, SuffixCharset)> {
        match self.quirks.suffixed_font_names {
            // quirk: SuffixedFontNames::DrawBase (src/quirks.rs)
            SuffixedFontNames::DrawBase => SuffixCharset::split(written),
            SuffixedFontNames::Missing => None,
        }
    }

    /// The face from the table of substitute faces, which `substitute` gives, for a character
    /// that its face lacks or that the target draws with a substitute by its block
    /// (`SubstituteFaces::ByBlock`). `None` where the target substitutes by its list of East
    /// Asian fonts only.
    pub(crate) fn block_substitute<T>(self, substitute: impl FnOnce() -> Option<T>) -> Option<T> {
        match self.quirks.substitute_faces {
            SubstituteFaces::EastAsianList => None,
            // quirk: SubstituteFaces::ByBlock (src/quirks.rs)
            SubstituteFaces::ByBlock => substitute(),
        }
    }

    /// The characters that a run's East Asian hint moves into the East Asian slot: the shared
    /// punctuation, or under `HintedSlot::Symbols` also the symbols, Greek and Cyrillic, and
    /// none when `times` says that the run's East Asian face is Times New Roman.
    pub(super) fn hinted_set(self, times: impl FnOnce() -> bool) -> Option<HintedSet> {
        match self.quirks.hinted_slot {
            HintedSlot::Punctuation => Some(HintedSet::Punctuation),
            // quirk: HintedSlot::Symbols (src/quirks.rs)
            HintedSlot::Symbols => (!times()).then_some(HintedSet::Symbols),
        }
    }

    /// The script whose theme font an East Asian theme font with an empty typeface stands for,
    /// in a run whose East Asian language has the script `run`: that script, or under
    /// `ThemeEastAsian::SettingsLanguage` the settings' script, and the unnamed face when the
    /// settings name none.
    pub(super) fn theme_script(self, run: Option<EastAsianScript>) -> ThemeScript {
        match self.quirks.theme_east_asian {
            ThemeEastAsian::RunLanguage => ThemeScript::Of(run),
            // quirk: ThemeEastAsian::SettingsLanguage (src/quirks.rs)
            ThemeEastAsian::SettingsLanguage => self
                .east_asian_script
                .map_or(ThemeScript::Unnamed, |script| ThemeScript::Of(Some(script))),
        }
    }

    /// The side that a run's East Asian hint gives the characters of Latin-1, the Latin
    /// letters outside it and Greek Extended: open, or under `HintedFontSide::ByLanguage` the
    /// side of the run's East Asian language and font, which `language` reads.
    pub(super) fn hinted_latin(self, language: impl FnOnce() -> HintLanguage) -> HintedLatin {
        match self.quirks.hinted_font_side {
            HintedFontSide::Open => HintedLatin::Open,
            // quirk: HintedFontSide::ByLanguage (src/quirks.rs)
            HintedFontSide::ByLanguage => HintedLatin::ByLanguage(language()),
        }
    }

    /// The family that a named font that is missing gives way to: in a document with a theme
    /// (`themed`) Calibri and without one Cambria; or under `MissingFontFallback::ByFontTable`
    /// a symbol-charset (`w:charset="02"`) fallback (`Segoe UI Symbol` for `OpenSymbol` /
    /// `StarSymbol`, `Symbol` for `roman` or pictorial PANOSE `05`, `Wingdings` for absent/`00`
    /// PANOSE), a non-WGL4 Arabic/Hebrew/Thai or Vietnamese (`w:charset="A3"`) script fallback,
    /// a classic Windows family-name prefix fallback (`Times*`/`Tms Rmn*`/`New York*`/`CG Times*`
    /// -> `Times New Roman`, `Arial*`/`Helv*`/`Geneva*` -> `Arial`, `Courier*` -> `Courier New`,
    /// `Palatino*` -> `Palatino Linotype`, `MS Sans Serif*` -> `Microsoft Sans Serif`,
    /// `CG Omega*` -> `Candara`), Cambria when the font table has no entry for the font or its
    /// entry's font class is roman, and Calibri otherwise.
    pub(crate) fn missing_font_fallback(
        self,
        themed: bool,
        family: &FamilyName,
        entry: impl FnOnce() -> (
            FontEntry,
            Option<crate::styles::SymbolCharset>,
            Option<crate::styles::EntryScript>,
        ),
    ) -> FamilyName {
        match self.quirks.missing_font_fallback {
            MissingFontFallback::ByTheme if themed => MISSING_WITH_THEME,
            MissingFontFallback::ByTheme => MISSING_WITHOUT_THEME,
            // quirk: MissingFontFallback::ByFontTable (src/quirks.rs)
            MissingFontFallback::ByFontTable => by_font_table_fallback(family, entry()),
        }
    }

    /// The family that a named complex script font that is missing gives way to for complex
    /// script text: Arial, or under `MissingComplexFont::ByFontTable` the family that its font
    /// table entry gives, which `by_table` reads.
    pub(crate) fn missing_complex_font(self, by_table: impl FnOnce() -> FamilyName) -> FamilyName {
        match self.quirks.missing_complex_font {
            MissingComplexFont::Arial => MISSING_COMPLEX,
            // quirk: MissingComplexFont::ByFontTable (src/quirks.rs)
            MissingComplexFont::ByFontTable => by_table(),
        }
    }

    /// The font that a missing font whose font table entry names the East Asian set `set` gives
    /// way to: the one font of the set, `set_font`, or under `CharsetClassFaces::RomanSerif` the
    /// set's serif font where the entry's font class, which `entry` reads, is roman and the set
    /// has one.
    pub(crate) fn charset_face(
        self,
        set_font: FamilyName,
        set: EntrySet,
        entry: impl FnOnce() -> FontEntry,
    ) -> FamilyName {
        match self.quirks.charset_class_faces {
            CharsetClassFaces::OneFace => set_font,
            // quirk: CharsetClassFaces::RomanSerif (src/quirks.rs)
            CharsetClassFaces::RomanSerif => {
                // A set that Word's knowledge of a name gives carries the class of its font.
                let class = match set.source {
                    SetSource::Name(class) => class,
                    SetSource::CodePage | SetSource::BopomofoRange => entry(),
                };
                match (class, charset_serif(set)) {
                    (FontEntry::Class(FontClass::Roman), Some(serif)) => serif,
                    _ => set_font,
                }
            }
        }
    }

    /// Whether a missing font whose font table entry names an East Asian set passes over the
    /// entry's alternate name: never, or under `LatinAlternate::ClassFace` where the caller has
    /// the alternate and its face is not made for East Asian text, which `latin` reads. The font
    /// then gives way to the face of [`latin_alternate_face`].
    ///
    /// [`latin_alternate_face`]: crate::text::latin_alternate_face
    pub(crate) fn passes_alternate(self, latin: impl FnOnce() -> bool) -> bool {
        match self.quirks.latin_alternate {
            LatinAlternate::Drawn => false,
            // quirk: LatinAlternate::ClassFace (src/quirks.rs)
            LatinAlternate::ClassFace => latin(),
        }
    }

    /// What a missing font's font table entry or name gives its text: the set that its
    /// character set names (`charset`), or else, under `MissingFontSets::CharsetSignatureOrName`,
    /// the set that its font signature names, which `signature` reads, or else what Word knows of
    /// its name, which `name` reads; without either, `Microsoft YaHei` for its East Asian text, or
    /// under `MissingFontSets::CharsetSignatureOrName` the fallback of a missing font.
    pub(crate) fn missing_font_set(
        self,
        charset: Option<EntrySet>,
        signature: impl FnOnce() -> Option<EntrySet>,
        name: impl FnOnce() -> Option<MissingFontSet>,
    ) -> MissingFontSet {
        match self.quirks.missing_font_sets {
            MissingFontSets::Charset => charset.map_or(MissingFontSet::YaHei, MissingFontSet::Set),
            // quirk: MissingFontSets::CharsetSignatureOrName (src/quirks.rs)
            MissingFontSets::CharsetSignatureOrName => charset
                .or_else(signature)
                .map(MissingFontSet::Set)
                .or_else(name)
                .unwrap_or(MissingFontSet::LatinFallback),
        }
    }

    /// The face of the other characters of a run's complex script text, those that are not
    /// letters of a complex script, where its complex script font is missing: the letters' face
    /// (`None`), or under `MissingComplexOthers::LatinFallback` the face that `latin` gives.
    pub(crate) fn missing_complex_others<T>(self, latin: impl FnOnce() -> Option<T>) -> Option<T> {
        match self.quirks.missing_complex_others {
            MissingComplexOthers::LettersFace => None,
            // quirk: MissingComplexOthers::LatinFallback (src/quirks.rs)
            MissingComplexOthers::LatinFallback => latin(),
        }
    }
}

impl ShaperSettings {
    /// How a superscript or subscript of a face moves: by the size that it loses, no higher
    /// than the cap that `cap` gives, or under `ScriptPlacement::AlignsLineEdges` to the edges
    /// of its line, which `edges` gives.
    pub(super) fn script_move<'e>(
        self,
        cap: impl FnOnce() -> Option<Length>,
        edges: impl FnOnce() -> Edges<'e>,
    ) -> ScriptMove<'e> {
        match self.quirks.script_placement {
            ScriptPlacement::LostSize => ScriptMove::LostSize(cap()),
            // quirk: ScriptPlacement::AlignsLineEdges (src/quirks.rs)
            ScriptPlacement::AlignsLineEdges => ScriptMove::LineEdges(edges()),
        }
    }

    /// How large a superscript or subscript is: two thirds of its run's size, or under
    /// `ScriptSize::FaceValues` the share of its font, which `of_face` gives.
    pub(super) fn script_scale(self, of_face: impl FnOnce() -> ScriptScale) -> ScriptScale {
        match self.quirks.script_size {
            ScriptSize::TwoThirds => ScriptScale::TwoThirds,
            // quirk: ScriptSize::FaceValues (src/quirks.rs)
            ScriptSize::FaceValues => of_face(),
        }
    }

    /// How the line gives a run of an equation its room, from where the run lies: a display's
    /// n-ary operator drawn with the larger variant of its glyph or a run in a limit over or
    /// under it (`operator`), a part of a fraction that takes the room of its ink below the
    /// line (`part`), a part of any fraction (`in_fraction`) and a superscript or a subscript
    /// (`script`); and from the `MathLeading` of its math font, which `leading` gives where the
    /// font has a `MATH` table, and for a script outside a fraction in another font, such as a
    /// run of normal text, that of the equation's math font. The room of the ink with the
    /// leading above it for an operator, a part and, under `DisplayFractionRoom::Ink`, a part
    /// of a display's fraction; under `ScriptRoom::Ink` the room of the font's lines and of
    /// the ink for a script outside a fraction; without a `MATH` table the room of the
    /// ink below the line for a part; and otherwise the room of the font's lines.
    pub(super) fn math_room(
        self,
        (operator, part, in_fraction, script): (bool, bool, bool, bool),
        leading: impl FnOnce() -> Option<Length>,
    ) -> MathRoom {
        // quirk: DisplayFractionRoom::Ink (src/quirks.rs)
        let display_part =
            in_fraction && self.quirks.display_fraction_room == DisplayFractionRoom::Ink;
        // quirk: ScriptRoom::Ink (src/quirks.rs)
        let script = !in_fraction && self.quirks.script_room == ScriptRoom::Ink && script;
        let leading = (operator || part || display_part || script)
            .then(leading)
            .flatten();
        match leading {
            Some(leading) if script => MathRoom::LinesAndInk { leading },
            Some(leading) => MathRoom::Ink { leading },
            None if part => MathRoom::InkBelow,
            None => MathRoom::Lines,
        }
    }

    /// The character that the target writes for a symbol `ch` of a symbol font `font`, drawn
    /// with the glyph `id`: for a code of the symbol area, or a non-space character of one byte of
    /// such a font, which takes the area's code of its byte. Under `SymbolText::TableOrSymbol`, a
    /// symbol is the character that the table of symbol text gives for the font and the code,
    /// and otherwise the symbol-area character `U+F000 + byte` (or `ch` itself). Under
    /// `SymbolText::LowByte`, it is the bullet U+2022 for the Symbol bullet, the replacement
    /// character U+FFFD when the font draws the character with its missing glyph (`id` 0), and
    /// otherwise the character of the low byte.
    pub(super) fn symbol_text(self, ch: char, font: Option<SymbolFont>, id: u32) -> char {
        let (start, end) = SYMBOL_AREA.map(u32::from).into();
        let one_byte = font.is_some() && ('!'..='\u{FF}').contains(&ch);
        let code = if one_byte {
            start + u32::from(ch)
        } else {
            u32::from(ch)
        };
        if !(start..=end).contains(&code) {
            return ch;
        }
        if self.quirks.symbol_text == SymbolText::TableOrSymbol {
            // quirk: SymbolText::TableOrSymbol (src/quirks.rs)
            let symbol = char::from_u32(code);
            if let Some(text) = font
                .zip(symbol)
                .and_then(|(font, symbol)| super::symbol_table::text(font, symbol))
            {
                return text;
            }
            return symbol.unwrap_or(ch);
        }
        // quirk: SymbolText::LowByte (src/quirks.rs)
        match code {
            _ if id == 0 => char::REPLACEMENT_CHARACTER,
            _ if font == Some(SymbolFont::Symbol) && code == u32::from(SYMBOL_BULLET) => '\u{2022}',
            _ => char::from_u32(code - start).unwrap_or(ch),
        }
    }

    /// The character that the target writes for the character `drawn` of a run that reads from
    /// right to left, whose brackets are mirrored already: the mirrored bracket itself, or
    /// under `MirroredBracketText::AsInFile` the bracket of the file, which is its mirror image.
    pub(super) fn bracket_text(self, drawn: char) -> char {
        // quirk: MirroredBracketText (src/quirks.rs)
        match self.quirks.mirrored_bracket_text {
            MirroredBracketText::Mirrored => drawn,
            MirroredBracketText::AsInFile => mirror(drawn),
        }
    }

    /// Whether the target writes, for a glyph of shaped Arabic text, the lowest character that
    /// the font maps to the glyph (`ShapedGlyphText::LowestMappedCharacter`), or else the
    /// letters of the document that the glyph stands for.
    pub(super) fn writes_lowest_mapped_character(self) -> bool {
        // quirk: ShapedGlyphText (src/quirks.rs)
        matches!(
            self.quirks.shaped_glyph_text,
            ShapedGlyphText::LowestMappedCharacter
        )
    }

    /// The character whose glyph's advance the space `ch` takes in place of its own: a plain space
    /// for a no-break space (`U+00A0`), the en dash for an en space (`U+2002`), and the em dash
    /// for an em space (`U+2003`), where the target lays them out so
    /// (`FixedSpaceWidths::DashWidths`); `None` for any other character or target.
    pub(super) const fn width_of(self, ch: char) -> Option<char> {
        // quirk: FixedSpaceWidths (src/quirks.rs)
        match self.quirks.fixed_space_widths {
            FixedSpaceWidths::OwnGlyphs => None,
            FixedSpaceWidths::DashWidths => match ch {
                '\u{00A0}' => Some(' '),
                '\u{2002}' => Some('\u{2013}'),
                '\u{2003}' => Some('\u{2014}'),
                _ => None,
            },
        }
    }

    /// The glyph that the character `ch` draws in a face that has no glyph for it: the face's
    /// space glyph `space`, which draws no ink, for a white space character where the target
    /// draws it so (`MissingWhiteSpaceGlyph::SpaceGlyph`) and the face has one; else the face's
    /// missing glyph, glyph 0.
    pub(super) fn missing_glyph(self, ch: char, space: Option<u32>) -> u32 {
        // quirk: MissingWhiteSpaceGlyph (src/quirks.rs)
        match self.quirks.missing_white_space_glyph {
            MissingWhiteSpaceGlyph::SpaceGlyph if ch.is_whitespace() => space.unwrap_or(0),
            MissingWhiteSpaceGlyph::SpaceGlyph | MissingWhiteSpaceGlyph::MissingGlyph => 0,
        }
    }

    /// Whether a package without `w:rPrDefault` below `ARABIC_NEUTRAL_MODE` supplies Word's
    /// template East Asian font (which is not `Times New Roman`), taking ASCII neutrals out of
    /// complex script text in runs without `w:rtl` and `w:cs` when no level names an East Asian
    /// font.
    pub(super) fn template_leaves_arabic_neutrals(self) -> bool {
        self.template_run_defaults && self.mode_rules.takes_neutrals_out_of_arabic()
    }

    /// Whether the target puts complex script characters of a run without `w:rtl` and `w:cs`
    /// onto [`super::FontSide::ComplexScript`] (and adjacent ASCII spaces onto
    /// [`super::FontSide::Other`]) when `non_default_east_asia` holds.
    pub(super) const fn splits_complex_script_side(self, non_default_east_asia: bool) -> bool {
        // quirk: ArabicStretchNeutrals (src/quirks.rs)
        matches!(
            self.quirks.arabic_stretch_neutrals,
            ArabicStretchNeutrals::UnnamedEastAsianSlot
        ) && non_default_east_asia
    }

    /// Whether the neutral character `ch` between the letters of an Arabic text of a run stays
    /// in that text where the face of the letters draws it, for a run with complex script
    /// formatting when `complex` holds and one whose East Asian font is not Word's default
    /// `Times New Roman` (explicitly, via theme, or via Word's template defaults when
    /// `w:rPrDefault` is absent below `ARABIC_NEUTRAL_MODE`) when `non_default_east_asia`
    /// holds: every neutral under `ArabicStretchNeutrals::SameFace`; under
    /// `UnnamedEastAsianSlot`, never a no-break space, a space or another neutral of the Latin
    /// letters' block only in a run with complex script formatting or where
    /// `!non_default_east_asia`, and an Arabic punctuation mark always.
    pub(super) fn keeps_arabic_neutral(
        self,
        ch: char,
        complex: bool,
        non_default_east_asia: bool,
    ) -> bool {
        // quirk: ArabicStretchNeutrals (src/quirks.rs)
        match self.quirks.arabic_stretch_neutrals {
            ArabicStretchNeutrals::SameFace => true,
            ArabicStretchNeutrals::UnnamedEastAsianSlot => match ch {
                '\u{00A0}' => false,
                ' ' | '.' | ':' | '!' | '/' => complex || !non_default_east_asia,
                _ => true,
            },
        }
    }

    /// The target's rule for the single line of each face.
    pub(super) fn single_line(self) -> SingleLine {
        SingleLine(self.quirks.line_height)
    }

    /// The lines of a run whose properties give the underline `under` and the line through
    /// `through`, as the target draws them: every line that is on as a single one, or under
    /// `UnderlineForms::ByKind` each kind as itself but the waves, which stay single.
    pub(crate) fn run_lines(
        self,
        (under, through): (Option<Underline>, Option<Strike>),
        change_bar: bool,
    ) -> RunLines {
        // quirk: UnderlineForms (src/quirks.rs)
        let forms = self.quirks.underline_forms;
        let under = under.map_or(Underline::None, |kind| forms.under(kind));
        let through = through.map_or(Strike::None, |kind| forms.through(kind));
        RunLines {
            under,
            under_color: None,
            through,
            change_bar,
        }
    }
}

/// The target's rule for a face's single line ([`ShaperSettings::single_line`]), which a face
/// keeps to give its line height from its metrics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SingleLine(LineHeight);

impl SingleLine {
    /// The rule of a variant of the quirk, for tests.
    #[cfg(test)]
    pub(crate) const fn of(line_height: LineHeight) -> Self {
        Self(line_height)
    }

    /// The single line in font units of a face of the metrics `m`: the `hhea` ascender minus
    /// descender plus line gap, or the top of the font's line above the baseline plus its
    /// descent, which is the taller of the `hhea` line and the win line, or the typographic
    /// line when the font sets `USE_TYPO_METRICS`. A font made for East Asian text leaves its
    /// `hhea` line gap out of its `hhea` line, on every target.
    pub(crate) fn of_metrics(self, m: &FaceMetrics) -> i64 {
        let hhea = i64::from(m.hhea_ascender) - i64::from(m.hhea_descender);
        let gap = i64::from(m.hhea_line_gap);
        match self.0 {
            LineHeight::TakesHheaLine if m.east_asian => hhea,
            LineHeight::TakesHheaLine => hhea + gap,
            // quirk: LineHeight::TakesTallerLine (src/quirks.rs)
            // quirk: LineHeight::TakesTallerLineEastAsianWin (src/quirks.rs)
            LineHeight::TakesTallerLine | LineHeight::TakesTallerLineEastAsianWin => {
                let taller = i64::from(m.line_top) + i64::from(m.descent);
                // When the hhea line with its gap is the taller line, the font made for East
                // Asian text takes the taller of the hhea line without it and the win line, or
                // the win line where the target takes it.
                if m.east_asian && taller == hhea + gap {
                    let win = i64::from(m.script_top) + i64::from(m.descent);
                    if self.0 == LineHeight::TakesTallerLineEastAsianWin {
                        win
                    } else {
                        hhea.max(win)
                    }
                } else {
                    taller
                }
            }
        }
    }

    /// The room that the line of a font of the metrics `m` gets above and below its text, in
    /// font units: [`crate::params::EAST_ASIAN_LINE_EXTRA`] of its single line each for a font
    /// made for East Asian text, rounded to the nearest unit of the target's em grid (rescaled
    /// back to `m.units_per_em` when a stand-in uses a finer em grid), and 0 for another font.
    pub(crate) fn east_asian_room(self, m: &FaceMetrics) -> i64 {
        if !m.east_asian {
            return 0;
        }
        let own_line = self.of_metrics(m);
        let em = i64::from(m.units_per_em.max(1));
        let target_em = i64::from(m.layout_units_per_em().max(1));
        if target_em == em {
            f_office_units::div_round(
                own_line * crate::params::EAST_ASIAN_LINE_EXTRA,
                f_office_units::scale::PERCENT,
            )
        } else {
            let target_line = f_office_units::div_round(own_line * target_em, em);
            let target_room = f_office_units::div_round(
                target_line * crate::params::EAST_ASIAN_LINE_EXTRA,
                f_office_units::scale::PERCENT,
            );
            f_office_units::div_round(target_room * em, target_em)
        }
    }
}

/// The target's rule for the families that a stand-in lays out with its own line metrics,
/// which are those of the base target, in place of the line of the face that draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StandInLines(HelveticaLine);

impl StandInLines {
    /// The rule of the target with `quirks`.
    pub(crate) const fn of(quirks: &crate::quirks::Quirks) -> Self {
        Self(quirks.helvetica_line)
    }

    /// Whether the stand-in of `family` gives the family its own line metrics. A target that
    /// draws Helvetica with another font takes the line of the face that draws it.
    pub(crate) fn of_family(self, family: &str) -> bool {
        // quirk: HelveticaLine
        family != HELVETICA || self.0 == HelveticaLine::TwelveTenthsEm
    }
}

/// Resolves a missing Latin font under `MissingFontFallback::ByFontTable`.
fn by_font_table_fallback(
    family: &FamilyName,
    entry: (
        FontEntry,
        Option<crate::styles::SymbolCharset>,
        Option<crate::styles::EntryScript>,
    ),
) -> FamilyName {
    use crate::styles::{EntryScript, SymbolCharset};
    match entry {
        (_, Some(_), _) if family.is("OpenSymbol") || family.is("StarSymbol") => {
            MISSING_UNICODE_SYMBOL
        }
        (_, Some(SymbolCharset::Pictorial), _)
        | (FontEntry::Class(FontClass::Roman), Some(SymbolCharset::Any), _) => MISSING_SYMBOL_ROMAN,
        (_, Some(SymbolCharset::Any), _) => MISSING_SYMBOL_OTHER,
        (FontEntry::Class(FontClass::Roman), None, Some(EntryScript::Arabic)) => {
            MISSING_COMPLEX_ARABIC_SERIF
        }
        (FontEntry::Class(FontClass::Roman), None, Some(EntryScript::Hebrew)) => {
            MISSING_COMPLEX_SERIF
        }
        (FontEntry::Class(FontClass::Roman), None, Some(EntryScript::Thai)) => MISSING_THAI_SERIF,
        (FontEntry::NoClass | FontEntry::Class(_), None, Some(EntryScript::Thai)) => {
            MISSING_THAI_OTHER
        }
        (FontEntry::NoClass | FontEntry::Class(_), None, Some(_)) => MISSING_COMPLEX,
        (class, None, None) | (class @ FontEntry::Absent, None, Some(_)) => {
            if let Some(prefix) = super::classic_prefix_fallback(family) {
                prefix
            } else if matches!(
                class,
                FontEntry::Absent | FontEntry::Class(FontClass::Roman)
            ) {
                MISSING_WITHOUT_THEME
            } else {
                MISSING_WITH_THEME
            }
        }
    }
}

/// A glyph's advance at its size, a numerator over a positive denominator in half-EMUs, cut
/// down to whole parts of `params::ADVANCE_PARTS_PER_POINT` of a point: the advance that Word
/// for Windows counts for the glyph in the edge check and in the line fit.
fn advance_parts((scaled, per): (i64, i64)) -> i64 {
    (scaled * ADVANCE_PARTS_PER_POINT).div_euclid(per.max(1) * Length::UNITS_PER_POINT)
}
