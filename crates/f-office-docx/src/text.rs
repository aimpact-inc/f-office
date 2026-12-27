//! Fonts for runs, and measuring text into glyphs.

use std::borrow::Cow;

use f_office_fonts::{
    FaceStyle, FamilyName, FontId, OutlineError, ShapeContext, ShapeFailure, ShapeRequest,
    ShapedGlyph, ShapedScript, is_combining_mark,
};
use f_office_units::Length;

use crate::character_class::{CharacterClass, in_code_page_1252};
use crate::props::{
    BidiLanguageClass, EastAsianScript, FontRef, Highlight, RunProps, SmallCapsForm, Strike,
    Underline,
};
use crate::styles::{
    EastAsianCharset, EntryScript, EntrySet, FontClass, FontEntry, FontTable, SetSource,
    SpaceBalance, Theme,
};
use crate::{ChosenFace, FaceMetrics, Fonts};

/// Replaces the vertical line-height fields of `dst` with those of the math font `src`, scaled
/// to `dst.units_per_em`, so a non-Cambria alphanumeric glyph inside an equation keeps the math
/// font's line metrics.
fn apply_math_line_metrics(dst: &mut FaceMetrics, src: FaceMetrics) {
    let dst_em = i64::from(dst.units_per_em.max(1));
    let src_em = i64::from(src.units_per_em.max(1));
    let signed = |v: i16| {
        let scaled = f_office_units::div_round(i64::from(v) * dst_em, src_em);
        i16::try_from(scaled).unwrap_or(v)
    };
    let unsigned = |v: u16| {
        let scaled = f_office_units::div_round(i64::from(v) * dst_em, src_em);
        u16::try_from(scaled.max(0)).unwrap_or(v)
    };
    dst.hhea_ascender = signed(src.hhea_ascender);
    dst.hhea_descender = signed(src.hhea_descender);
    dst.hhea_line_gap = signed(src.hhea_line_gap);
    dst.descent = unsigned(src.descent);
    dst.line_top = unsigned(src.line_top);
    dst.script_top = unsigned(src.script_top);
    dst.east_asian = false;
}

/// Run properties that bound cross-run pair kerning on Word for Windows
/// (`KerningTableRead::KernTableBeforeMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernRun {
    /// Resolved primary Latin language subtag (`w:lang w:val`, lowercase, default `"en"`).
    latin_lang: [u8; 4],
    /// Resolved OpenType run feature key (`w14:ligatures` class, `cntxtAlts`, `stylisticSets`,
    /// `numSpacing`, `numForm`).
    open_type: (
        u16,
        f_office_fonts::NumberSpacing,
        f_office_fonts::NumberForm,
    ),
    /// Resolved character spacing (`w:spacing`, default `0`).
    spacing: Length,
    /// Resolved horizontal character scale (`w:w`, default 100%).
    scale: i64,
    /// Resolved underline (`w:u`, default `Underline::None`).
    underline: Underline,
    /// Resolved strikethrough (`w:strike` / `w:dstrike`, default `Strike::None`).
    strike: Strike,
    /// Resolved `w:noProof` flag (default `false`).
    no_proof: bool,
}

impl KernRun {
    /// Extracts the cross-run kerning boundary key of `props`.
    #[must_use]
    pub fn of(props: &RunProps) -> Self {
        Self {
            latin_lang: props.primary_latin_lang_key(),
            open_type: (
                props.open_type_flags.resolved_shaping_bits(),
                props
                    .num_spacing
                    .unwrap_or(f_office_fonts::NumberSpacing::Default),
                props
                    .num_form
                    .unwrap_or(f_office_fonts::NumberForm::Default),
            ),
            spacing: props.spacing.unwrap_or(Length::ZERO),
            scale: props.scale.unwrap_or(f_office_units::scale::PERCENT),
            underline: props.underline.unwrap_or(Underline::None),
            strike: props.strike.unwrap_or(Strike::None),
            no_proof: props.no_proof.unwrap_or(false),
        }
    }

    /// Whether `self` and `other` belong to the same OpenType shaping run on Word for Windows.
    #[must_use]
    pub const fn same_open_type_run(self, other: Self) -> bool {
        self.latin_lang[0] == other.latin_lang[0]
            && self.latin_lang[1] == other.latin_lang[1]
            && self.latin_lang[2] == other.latin_lang[2]
            && self.latin_lang[3] == other.latin_lang[3]
            && self.open_type.0 == other.open_type.0
            && matches!(
                (self.open_type.1, other.open_type.1),
                (
                    f_office_fonts::NumberSpacing::Default,
                    f_office_fonts::NumberSpacing::Default
                ) | (
                    f_office_fonts::NumberSpacing::Proportional,
                    f_office_fonts::NumberSpacing::Proportional
                ) | (
                    f_office_fonts::NumberSpacing::Tabular,
                    f_office_fonts::NumberSpacing::Tabular
                )
            )
            && matches!(
                (self.open_type.2, other.open_type.2),
                (
                    f_office_fonts::NumberForm::Default,
                    f_office_fonts::NumberForm::Default
                ) | (
                    f_office_fonts::NumberForm::Lining,
                    f_office_fonts::NumberForm::Lining
                ) | (
                    f_office_fonts::NumberForm::OldStyle,
                    f_office_fonts::NumberForm::OldStyle
                )
            )
            && self.spacing.units() == other.spacing.units()
            && self.scale == other.scale
    }

    /// Whether `self` and `other` share legacy Word for Windows decoration/proofing run flags.
    #[must_use]
    pub fn same_legacy_run(self, other: Self) -> bool {
        self.underline == other.underline
            && self.strike == other.strike
            && self.no_proof == other.no_proof
    }
}

/// The font that text falls back to when neither its font nor the theme font is available.
const LAST_RESORT: FamilyName = FamilyName::from_static("Times New Roman");

/// The font that Word draws instead of a missing font in a document with a theme, whatever
/// the theme's minor font is.
const MISSING_WITH_THEME: FamilyName = FamilyName::from_static("Calibri");

/// The font that Word draws instead of a missing font in a document without a theme.
const MISSING_WITHOUT_THEME: FamilyName = FamilyName::from_static("Cambria");

/// The font that Word draws on Windows for missing `OpenSymbol` / `StarSymbol` entries with
/// symbol character set (`w:charset="02"`).
const MISSING_UNICODE_SYMBOL: FamilyName = FamilyName::from_static("Segoe UI Symbol");

/// The color emoji fallback family for emoji clusters when the run's face lacks color glyphs.
const EMOJI_FALLBACK: FamilyName = FamilyName::from_static("Segoe UI Emoji");

/// The font that Word draws on Windows for a missing `roman` font with symbol character set
/// (`w:charset="02"`).
const MISSING_SYMBOL_ROMAN: FamilyName = FamilyName::from_static("Symbol");

/// The font that Word draws on Windows for any other missing font with symbol character set
/// (`w:charset="02"`).
const MISSING_SYMBOL_OTHER: FamilyName = FamilyName::from_static("Wingdings");

/// The font that Word draws complex script text with, such as Arabic and Hebrew, when the
/// run's complex script font is missing, where the target draws it with Arial.
const MISSING_COMPLEX: FamilyName = FamilyName::from_static("Arial");

/// The font that Word draws complex script text with when the run's complex script font is
/// missing and has no font table entry that counts, or one of the class `roman` that names no
/// Arabic script, where the target decides by the entry.
const MISSING_COMPLEX_SERIF: FamilyName = FamilyName::from_static("Times New Roman");

/// The font that Word draws complex script text with when the run's complex script font is
/// missing and its font table entry of the class `roman` names the Arabic script, where the
/// target decides by the entry.
const MISSING_COMPLEX_ARABIC_SERIF: FamilyName = FamilyName::from_static("Sakkal Majalla");

/// The font that Word draws on Windows for a missing `roman` font declaring Thai (`w:charset="DE"`
/// or non-WGL4 Thai `w:csb0`).
const MISSING_THAI_SERIF: FamilyName = FamilyName::from_static("Angsana New");

/// The font that Word draws on Windows for any other missing font declaring Thai (`w:charset="DE"`
/// or non-WGL4 Thai `w:csb0`).
const MISSING_THAI_OTHER: FamilyName = FamilyName::from_static("Browallia New");

/// Font-name prefixes that Word maps to a family of Windows when the requested font is missing:
/// classic Windows names, and names of fonts of other systems, foundries and Vietnamese font sets
/// (case-insensitive prefix match, ordered below `w:altName`, East Asian charsets, symbol charset
/// `02`, and non-WGL4 Arabic/Hebrew/Thai or Vietnamese charsets).
const CLASSIC_PREFIXES: &[(FamilyName, FamilyName)] = &[
    (FamilyName::from_static("times"), MISSING_COMPLEX_SERIF),
    (FamilyName::from_static("tms rmn"), MISSING_COMPLEX_SERIF),
    (FamilyName::from_static("new york"), MISSING_COMPLEX_SERIF),
    (FamilyName::from_static("cg times"), MISSING_COMPLEX_SERIF),
    (FamilyName::from_static("arial"), MISSING_COMPLEX),
    (FamilyName::from_static("helv"), MISSING_COMPLEX),
    (FamilyName::from_static("geneva"), MISSING_COMPLEX),
    (
        FamilyName::from_static("courier"),
        FamilyName::from_static("Courier New"),
    ),
    (
        FamilyName::from_static("palatino"),
        FamilyName::from_static("Palatino Linotype"),
    ),
    (
        FamilyName::from_static("ms sans serif"),
        FamilyName::from_static("Microsoft Sans Serif"),
    ),
    (
        FamilyName::from_static("cg omega"),
        FamilyName::from_static("Candara"),
    ),
    (
        FamilyName::from_static("baskerville"),
        FamilyName::from_static("Baskerville Old Face"),
    ),
    (
        FamilyName::from_static("adobe garamond pro"),
        FamilyName::from_static("Garamond"),
    ),
    (FamilyName::from_static(".vntime"), MISSING_COMPLEX_SERIF),
    (
        FamilyName::from_static("adobe caslon pro"),
        FamilyName::from_static("Palatino Linotype"),
    ),
    (
        FamilyName::from_static("myriad pro"),
        FamilyName::from_static("Segoe UI"),
    ),
    (
        FamilyName::from_static("futura"),
        FamilyName::from_static("Century Gothic"),
    ),
    (
        FamilyName::from_static("lucida grande"),
        FamilyName::from_static("Segoe UI"),
    ),
    (
        FamilyName::from_static("american typewriter"),
        FamilyName::from_static("Courier New"),
    ),
    (
        FamilyName::from_static("apple chancery"),
        FamilyName::from_static("Courier New"),
    ),
    (
        FamilyName::from_static("skia"),
        FamilyName::from_static("Verdana"),
    ),
    (
        FamilyName::from_static("segoe"),
        FamilyName::from_static("Segoe UI"),
    ),
    (FamilyName::from_static("liberation sans"), MISSING_COMPLEX),
    (
        FamilyName::from_static("liberation serif"),
        MISSING_COMPLEX_SERIF,
    ),
    (
        FamilyName::from_static("dejavu sans"),
        FamilyName::from_static("Verdana"),
    ),
    (FamilyName::from_static("albany"), MISSING_COMPLEX),
    (
        FamilyName::from_static("eurostile"),
        FamilyName::from_static("Agency FB"),
    ),
];

/// Returns the classic Windows fallback family for `family` when its ASCII prefix matches one of
/// Word's built-in font aliases, or `None`.
fn classic_prefix_fallback(family: &FamilyName) -> Option<FamilyName> {
    let name = family.as_str();
    CLASSIC_PREFIXES.iter().find_map(|(prefix, target)| {
        name.get(..prefix.as_str().len())
            .is_some_and(|head| prefix.is(head))
            .then(|| target.clone())
    })
}

/// The font that Word draws complex script text with when the run's complex script font is
/// missing and its font table entry of another class than `roman` names no complex script,
/// where the target decides by the entry.
const MISSING_COMPLEX_UNNAMED: FamilyName = FamilyName::from_static("Calibri");

/// The font that Word draws East Asian text with when the run's East Asian font is missing,
/// and the font of the character set GB 2312.
const MISSING_EAST_ASIAN: FamilyName = FamilyName::from_static("Microsoft YaHei");

/// The font of an East Asian theme font that the theme leaves without a typeface, in a document
/// whose settings name no East Asian language, where the target takes the settings' script.
const UNNAMED_THEME_EAST_ASIAN: &str = "MS Mincho";

/// What a document's default run properties (`w:docDefaults`) declare in their East Asian font
/// slot (`w:eastAsia` / `w:eastAsiaTheme`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EastAsianDefault {
    /// No East Asian font or theme slot, or an explicit non-East-Asian family.
    None,
    /// An East Asian theme slot (`minorEastAsia` or `majorEastAsia`).
    ThemeSlot,
    /// An explicit East Asian family name (such as `SimSun` or `Yu Mincho`) whose font table entry
    /// either omits `w:charset` or declares an East Asian `w:charset`.
    LiteralEastAsian,
    /// An explicit East Asian family name whose font table entry declares a non-East-Asian
    /// `w:charset` (such as `00` ANSI): activates space balancing only when the body holds East
    /// Asian text.
    LiteralNonEastAsianCharset,
}

/// The script by which a shaper resolves an East Asian theme font with an empty typeface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThemeScript {
    /// The theme's font of this script; no family for `None`.
    Of(Option<EastAsianScript>),
    /// [`UNNAMED_THEME_EAST_ASIAN`].
    Unnamed,
}

/// The requested family of `font`: the family that a font slot of text names, with a theme font
/// resolved by the theme `theme`, the document's theme font languages and the target's rule for
/// an East Asian theme font with an empty typeface in `settings`, for text whose East Asian
/// language has the script `run`. The fonts of the host then choose the face that draws it.
pub(crate) fn requested_family<'t>(
    theme: &'t Theme,
    settings: &ShaperSettings,
    font: &'t FontRef,
    run: Option<EastAsianScript>,
) -> Option<&'t str> {
    if matches!(font, FontRef::MinorLatin | FontRef::MajorLatin) {
        return theme.latin_family(font, settings.latin_theme_script);
    }
    if matches!(font, FontRef::MinorBidi | FontRef::MajorBidi) {
        return theme.bidi_family(font, settings.bidi_theme_script);
    }
    match settings.theme_script(run) {
        ThemeScript::Of(script) => theme.family_for(font, script),
        ThemeScript::Unnamed => theme.family_for(font, None).or_else(|| {
            matches!(font, FontRef::MinorEastAsia | FontRef::MajorEastAsia)
                .then_some(UNNAMED_THEME_EAST_ASIAN)
        }),
    }
}

/// A class of the characters that leave the face of a run that splits by the character set of
/// its suffixed font name: the characters of the class that code page 1252
/// lacks take the class's font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SplitClass {
    /// Letters, which take Calibri.
    Letter,
    /// General Punctuation, which takes Arial.
    Punctuation,
    /// Letterlike Symbols, such as the numero sign, which take Cambria Math.
    Symbol,
}

impl SplitClass {
    /// Every class, in the order in which a character is looked up.
    const ALL: [Self; 3] = [Self::Letter, Self::Punctuation, Self::Symbol];

    /// The class of a character that leaves a split run's face, or `None` for a character
    /// that keeps it: one of code page 1252, or of no class.
    fn of(ch: char) -> Option<Self> {
        if in_code_page_1252(ch) {
            return None;
        }
        Self::ALL
            .into_iter()
            .find(|class| class.characters().contains(ch))
    }

    /// Whether `text` holds a character of the class.
    fn in_text(self, text: &str) -> bool {
        text.chars().any(|ch| Self::of(ch) == Some(self))
    }

    /// The properties with which the class's characters of a split run with `props` take their
    /// face: the run's, with the class's font as the font of the Latin slots.
    fn props(self, props: &RunProps) -> RunProps {
        let named = Some(FontRef::Name(self.family().as_str().to_owned()));
        RunProps {
            font_ascii: named.clone(),
            font_hansi: named,
            ..props.clone()
        }
    }

    /// The characters of the class.
    const fn characters(self) -> CharacterClass {
        match self {
            Self::Letter => CharacterClass::SplitLetter,
            Self::Punctuation => CharacterClass::SplitPunctuation,
            Self::Symbol => CharacterClass::SplitSymbol,
        }
    }

    /// The font that the class's characters take.
    const fn family(self) -> FamilyName {
        match self {
            Self::Letter => FamilyName::from_static("Calibri"),
            Self::Punctuation => FamilyName::from_static("Arial"),
            Self::Symbol => FamilyName::from_static("Cambria Math"),
        }
    }
}

/// The name under which a missing font with a Big5 entry gives the font of GB 2312 in place of
/// the font of Big5.
const BIG5_YAHEI_NAME: FamilyName = FamilyName::from_static("標楷體");

/// The names of Chinese fonts that Word for Windows knows when the font table has no entry for
/// them, with what Word's knowledge of each gives its text: the set and the font class of its
/// font, as an entry that names them gives, or a font of the machine that the name stands for.
/// Family names compare without regard to case.
const KNOWN_NAMES: [(FamilyName, MissingFontSet); 9] = [
    (FamilyName::from_static("仿宋_GB2312"), ROMAN_GB2312),
    (FamilyName::from_static("楷体_GB2312"), ROMAN_GB2312),
    (FamilyName::from_static("宋体-18030"), ROMAN_GB2312),
    (FamilyName::from_static("SimSun-18030"), ROMAN_GB2312),
    (FamilyName::from_static("宋体-方正超大字符集"), ROMAN_GB2312),
    (
        FamilyName::from_static("SimSun (Founder Extended)"),
        ROMAN_GB2312,
    ),
    (FamilyName::from_static("宋体-PUA"), ROMAN_GB2312),
    (
        BIG5_YAHEI_NAME,
        MissingFontSet::Set(EntrySet {
            set: EastAsianCharset::Big5,
            source: SetSource::Name(FontEntry::NoClass),
        }),
    ),
    (
        FamilyName::from_static("新宋体-18030"),
        MissingFontSet::StandsFor(FamilyName::from_static("NSimSun")),
    ),
];

/// A known name of a font of the set GB 2312 and the class `roman`.
const ROMAN_GB2312: MissingFontSet = MissingFontSet::Set(EntrySet {
    set: EastAsianCharset::Gb2312,
    source: SetSource::Name(FontEntry::Class(FontClass::Roman)),
});

/// What the name of a missing font without an entry gives its text, where the target reads the
/// name: a name in [`KNOWN_NAMES`] what Word knows of it; any other name with a character of the
/// East Asian font, such as an ideograph, kana, Hangul or a full-width form, the set Shift JIS;
/// any other name nothing.
fn name_set(name: &FamilyName) -> Option<MissingFontSet> {
    KNOWN_NAMES
        .into_iter()
        .find_map(|(known, set)| (known == *name).then_some(set))
        .or_else(|| {
            name.as_str()
                .chars()
                .any(|ch| CharacterClass::EastAsianFont.contains(ch))
                .then_some(MissingFontSet::Set(EntrySet {
                    set: EastAsianCharset::ShiftJis,
                    source: SetSource::Name(FontEntry::NoClass),
                }))
        })
}

/// The font that Word draws both the East Asian and the Latin text of a missing font with
/// when the font's entry in the font table names an East Asian character set: the font of the
/// name, where the name has its own, or else the font that `of_set` gives for the one font of
/// the set.
fn charset_stand_in(
    name: &FamilyName,
    charset: EastAsianCharset,
    of_set: impl FnOnce(FamilyName) -> FamilyName,
) -> FamilyName {
    match charset {
        EastAsianCharset::Big5 if *name == BIG5_YAHEI_NAME => MISSING_EAST_ASIAN,
        EastAsianCharset::Big5 => of_set(FamilyName::from_static("Microsoft JhengHei")),
        EastAsianCharset::Gb2312 => of_set(MISSING_EAST_ASIAN),
        EastAsianCharset::ShiftJis => of_set(FamilyName::from_static("Yu Gothic")),
        EastAsianCharset::Hangul => of_set(FamilyName::from_static("Malgun Gothic")),
    }
}

/// The serif font of an East Asian set, which a missing font whose font table entry names the
/// set and the font class roman gives way to where the target decides by the class: `MingLiU`
/// for Big5 that only the script range Bopomofo names, `PMingLiU` for other Big5; Shift JIS has
/// none.
const fn charset_serif(set: EntrySet) -> Option<FamilyName> {
    match (set.set, set.source) {
        (EastAsianCharset::ShiftJis, _) => None,
        (EastAsianCharset::Hangul, _) => Some(FamilyName::from_static("Batang")),
        (EastAsianCharset::Gb2312, _) => Some(FamilyName::from_static("SimSun")),
        (EastAsianCharset::Big5, SetSource::CodePage | SetSource::Name(_)) => {
            Some(FamilyName::from_static("PMingLiU"))
        }
        (EastAsianCharset::Big5, SetSource::BopomofoRange) => {
            Some(FamilyName::from_static("MingLiU"))
        }
    }
}

/// The face that Word draws a missing font with whose font table entry names the East Asian set
/// `set` and whose alternate name is a font that is not made for East Asian text, by the entry's
/// font class: the set's serif, sans serif and monospaced faces for `roman`, `swiss` and
/// `modern`; for `script` and `decorative`, a face of each class for Shift JIS and the serif face
/// for the other sets; and for `auto` and no class a face of the set without a PANOSE class for
/// Shift JIS and Hangul and the serif face for GB 2312 and Big5.
pub(crate) const fn latin_alternate_face(set: EastAsianCharset, entry: FontEntry) -> FamilyName {
    let class = match entry {
        FontEntry::Class(FontClass::Auto) | FontEntry::NoClass | FontEntry::Absent => None,
        FontEntry::Class(class) => Some(class),
    };
    FamilyName::from_static(match (set, class) {
        (EastAsianCharset::ShiftJis, Some(FontClass::Roman)) => "BIZ UDMincho Medium",
        (EastAsianCharset::ShiftJis, Some(FontClass::Swiss)) => "Yu Gothic",
        (EastAsianCharset::ShiftJis, Some(FontClass::Modern)) => "MS Mincho",
        (EastAsianCharset::ShiftJis, Some(FontClass::Script)) => "HGGyoshotai",
        (EastAsianCharset::ShiftJis, Some(FontClass::Decorative)) => "HGSoeiKakupoptai",
        (EastAsianCharset::ShiftJis, _) => "Klee One",
        (EastAsianCharset::Hangul, Some(FontClass::Swiss)) => "Dotum",
        (EastAsianCharset::Hangul, Some(FontClass::Modern)) => "BatangChe",
        (EastAsianCharset::Hangul, None) => "Nanum Brush Script",
        (EastAsianCharset::Hangul, _) => "Batang",
        (EastAsianCharset::Gb2312, Some(FontClass::Swiss)) => "Microsoft YaHei",
        (EastAsianCharset::Gb2312, Some(FontClass::Modern)) => "SimHei",
        (EastAsianCharset::Gb2312, _) => "SimSun",
        (EastAsianCharset::Big5, Some(FontClass::Swiss)) => "Microsoft JhengHei",
        (EastAsianCharset::Big5, Some(FontClass::Modern)) => "MingLiU",
        (EastAsianCharset::Big5, _) => "PMingLiU",
    })
}

/// What a missing font's font table entry, or its name, gives its text, by the target's choice of
/// the parts of the entry that name an East Asian set and of whether it reads the name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MissingFontSet {
    /// The font of this set draws its Latin and its East Asian text.
    Set(EntrySet),
    /// No set: its East Asian text takes `Microsoft YaHei`.
    YaHei,
    /// No set: its East Asian text starts from the Latin fallback, which has no East Asian
    /// glyphs, and takes the fonts that Word tries for missing glyphs.
    LatinFallback,
    /// No set: its name stands for this font of the machine, which draws its text as the
    /// font's own name does.
    StandsFor(FamilyName),
}

/// The script of the text that a face is chosen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Script {
    /// Latin and other text that takes the run's ASCII or other font.
    Latin,
    /// Complex script text, such as Arabic and Hebrew, and the text of a right-to-left run.
    Complex,
    /// East Asian text.
    EastAsian,
    /// The characters of complex script text that are not letters of a complex script, where
    /// the face of the letters stands in for a missing font: they take the faces of Latin text,
    /// with the target's substitute of the family before the font of an East Asian character
    /// set, as complex script text has it.
    ComplexOthers,
}

/// The family of the other characters of the complex script text of a run whose complex script
/// font is missing, those that are not letters of a complex script, where the letters' face
/// stands in for that font.
#[derive(Clone, Debug, PartialEq, Eq)]
enum OthersFamily {
    /// The face of the font's Latin text.
    Latin,
    /// A family of its own: for a name of more than `LONGEST_READ_FONT_NAME` UTF-16 code units,
    /// whose entry Word does not read, the fallback of a missing font without an entry; in a list
    /// label whose font's entry has a font signature without the code page 1252, Times New Roman.
    Named(FamilyName),
    /// The letters' face, where the font's entry has a font signature that names the code page of
    /// the script of the run's bidi language, outside a list label whose entry lacks the code page
    /// 1252. The line's fit still counts them with the face of the font's Latin text.
    Letters,
}

/// The size of the small capitals of a run at `size` in the form `form`: 4/5 of it, to the
/// nearest whole half-point in a document's text and exactly in a chart's.
fn small_caps_size(size: Length, form: SmallCapsForm) -> Length {
    let (part, whole) = crate::params::SMALL_CAPS_SCALE;
    match form {
        SmallCapsForm::Document => {
            let step = whole * Length::UNITS_PER_HALF_POINT;
            let halves = (size.units() * part + step / 2) / step;
            Length::from_units(halves * Length::UNITS_PER_HALF_POINT)
        }
        SmallCapsForm::Chart => Length::from_units((size.units() * part + whole / 2) / whole),
    }
}

/// Whether a run in small capitals of the form `form` draws `ch` small: lower-case letters, and
/// in a document's text the breaking spaces U+0020, U+2005 and U+3000. Capitals, digits,
/// punctuation and the other spaces (such as U+00A0, U+2002, U+2003 and U+2009) keep the full
/// size.
fn small_in_caps(ch: char, form: SmallCapsForm) -> bool {
    ch.is_lowercase()
        || (form == SmallCapsForm::Document && matches!(ch, ' ' | '\u{2005}' | '\u{3000}'))
}

/// The properties in which the layout looks for the face of the other characters of the complex
/// script text of a run whose complex script properties are `complex`, in the family `family`:
/// that family's own name, or the complex script properties themselves.
fn others_props(complex: RunProps, family: &OthersFamily) -> RunProps {
    match family {
        OthersFamily::Named(family) => {
            let font = Some(FontRef::Name(family.as_str().to_owned()));
            RunProps {
                font_ascii: font.clone(),
                font_hansi: font,
                ..complex
            }
        }
        OthersFamily::Latin | OthersFamily::Letters => complex,
    }
}

/// The face of the other characters of the complex script text of a run whose complex script
/// font is missing, those that are not letters of a complex script, where it differs from the
/// letters' face ([`Shaper::complex_others_face`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OthersFace {
    /// They take this face.
    Drawn(FaceIndex),
    /// They keep the letters' face, and the line's fit counts their advances in this face.
    Fitted(FaceIndex),
}

/// The Arabic tatweel, the joining stroke that a kashida draws.
pub(crate) const TATWEEL: char = '\u{0640}';

/// The fonts that Word tries, in order, for an East Asian character that the run's
/// East Asian font has no glyph for.
const EAST_ASIAN_GLYPH_FALLBACK: [&str; 4] = [
    "MS Mincho",
    "Yu Gothic",
    "Malgun Gothic",
    "Microsoft JhengHei",
];

/// The East Asian glyph fallback order when the run's East Asian face is `Times New Roman`,
/// which tries `SimSun` and `Batang` before `Microsoft JhengHei` after `MS Mincho` and
/// `Yu Gothic`.
const TIMES_EAST_ASIAN_GLYPH_FALLBACK: [&str; 5] = [
    "MS Mincho",
    "Yu Gothic",
    "SimSun",
    "Batang",
    "Microsoft JhengHei",
];

/// The fonts that Word tries, in order, for an East Asian character that a face whose layout
/// is that of the family `family` has no glyph for.
fn east_asian_glyph_fallback(family: &str) -> &'static [&'static str] {
    if LAST_RESORT.is(family) {
        &TIMES_EAST_ASIAN_GLYPH_FALLBACK
    } else {
        &EAST_ASIAN_GLYPH_FALLBACK
    }
}

/// The character that stands in a paragraph's text for an object in its text line, such as a
/// picture or a shape: the object replacement character.
pub(crate) const OBJECT_REPLACEMENT: char = '\u{FFFC}';

/// The character that stands for `w:noBreakHyphen`, which looks like a hyphen-minus but never
/// breaks. It is a private-use character, because Word's PDFs give the element the text of a
/// hyphen-minus, while a U+2011 in the text of a run keeps its own text.
pub const NON_BREAKING_HYPHEN: char = '\u{E011}';

/// The character that stands for `w:softHyphen`: a place where a word may break, which shows a
/// hyphen only when a line ends there. It is a private-use character, because Word draws a
/// U+00AD in the text of a run as an ordinary character.
pub const SOFT_HYPHEN: char = '\u{E0AD}';

/// The character that stands for an automatic hyphenation point of a word: a place where the
/// layout may end a line with a hyphen under the document's automatic hyphenation, which shows
/// a hyphen only when a line ends there. It is a private-use character, and no text holds it.
pub const AUTOMATIC_HYPHEN: char = '\u{E0AE}';

/// The character of the hyphen that a line shows where it ends at an automatic hyphenation
/// point. It draws and reads as a hyphen-minus, but the PDF writer keeps it in the text object
/// of the letters before it, where it draws a typed hyphen-minus as a text object of its own.
pub const LINE_END_HYPHEN: char = '\u{E02D}';

/// Maps an internal private-use layout sentinel to its public Unicode character, or `None` for
/// synthetic hyphenation points that carry no source character.
#[must_use]
pub(crate) const fn public_text_char(ch: char) -> Option<char> {
    match ch {
        NON_BREAKING_HYPHEN => Some('\u{2011}'),
        SOFT_HYPHEN => Some('\u{00AD}'),
        AUTOMATIC_HYPHEN | LINE_END_HYPHEN => None,
        other if operator_break_of(other).is_some() => Some('\u{00A0}'),
        other => match typed_math_space_of(other) {
            Some(space) => Some(space),
            None => match slash_of_break(other) {
                Some((slash, _)) => Some(slash),
                None => Some(other),
            },
        },
    }
}

/// Records, for each character index `0..=chars.len()`, the glyph count emitted before it.
struct CharOffsets<'a> {
    start: usize,
    offsets: &'a mut Vec<usize>,
}

impl<'a> CharOffsets<'a> {
    fn new(start: usize, chars_len: usize, offsets: &'a mut Vec<usize>) -> Self {
        offsets.clear();
        offsets.resize(chars_len + 1, 0);
        Self { start, offsets }
    }

    fn record_opt(opt: Option<&mut Self>, char_index: usize, out_len: usize) {
        if let Some(map) = opt {
            map.record(char_index, out_len);
        }
    }

    fn record(&mut self, char_index: usize, out_len: usize) {
        if let Some(slot) = self.offsets.get_mut(char_index) {
            *slot = out_len.saturating_sub(self.start);
        }
    }

    fn fill(&mut self, range: std::ops::Range<usize>, out_len: usize) {
        if let Some(slice) = self.offsets.get_mut(range) {
            slice.fill(out_len.saturating_sub(self.start));
        }
    }

    fn record_cluster(
        &mut self,
        range: std::ops::Range<usize>,
        glyph_before: usize,
        emitted: usize,
    ) {
        let base = glyph_before.saturating_sub(self.start);
        if let Some(slice) = self.offsets.get_mut(range) {
            for (k, slot) in slice.iter_mut().enumerate() {
                *slot = base + k.min(emitted);
            }
        }
    }
}

/// Starting UTF-8 byte offset of each character in `text`, followed by `text.len()`.
fn char_byte_starts(text: &str) -> Vec<usize> {
    let mut bytes: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
    bytes.push(text.len());
    bytes
}

/// The glyphs of a run that come right after a format character (U+200B to U+200F, U+202A
/// to U+202E, U+FEFF), which draws nothing and which the shaper leaves out: their indices in
/// the glyphs that the shaper pushes. The zero width non-joiner among them stops the joining
/// of the letters on its two sides first. The direction marks among them (U+200E, U+200F) are
/// also noted with their characters, for the line's fit ([`Glyph::fit_face`]).
#[derive(Default)]
struct FormatCharacters {
    /// The indices of the glyphs that come right after a format character.
    after: Vec<usize>,
    /// The direction marks, each with the index of the glyph that comes right after it.
    marks: Vec<(usize, char)>,
}

impl FormatCharacters {
    /// Notes the character `ch` of the run's text, which the shaper looks at while the next
    /// glyph that it pushes has the index `at`: a format character marks that glyph.
    fn note(&mut self, ch: Option<char>, at: usize) {
        if matches!(
            ch.and_then(script::invisible_kind),
            Some(script::InvisibleKind::Format)
        ) {
            self.after.push(at);
        }
        if let Some(mark @ ('\u{200E}' | '\u{200F}')) = ch {
            self.marks.push((at, mark));
        }
    }

    /// Notes the characters `letters`, none of which the shaper draws, while the next glyph
    /// that it pushes has the index `at`.
    fn note_all(&mut self, letters: &[char], at: usize) {
        for &ch in letters {
            self.note(Some(ch), at);
        }
    }

    /// Gives the face that each noted direction mark takes as a character of a run whose faces
    /// are `faces`, as the fit face ([`Glyph::fit_face`]) to the glyph after the mark, or to the
    /// run's last glyph for a mark at the end of the run, whose glyphs start at `start`, where
    /// the glyph has no fit face of its own: the face of its slot, or in the complex script slot
    /// of a run whose other characters of complex script text keep the letters' face while the
    /// line's fit counts them in the face of the missing font's Latin text
    /// ([`OthersFace::Fitted`]), that face. `all_complex` says whether every character of the
    /// run takes the complex script slot.
    fn fit_marks(&self, faces: &RunFaces, all_complex: bool, out: &mut [Glyph], start: usize) {
        for &(at, mark) in &self.marks {
            let slot = face_slot(mark, false, (all_complex, faces.hinted));
            let face = match (slot, faces.complex_others) {
                (FaceSlot::Complex, Some(OthersFace::Fitted(fitted))) => Some(fitted),
                _ => faces.of(slot, mark),
            };
            let index = if at < out.len() {
                Some(at)
            } else {
                out.len().checked_sub(1)
            };
            if let Some(glyph) = index
                .filter(|&index| index >= start)
                .and_then(|index| out.get_mut(index))
                .filter(|glyph| glyph.fit_face.is_none())
            {
                glyph.fit_face = face;
            }
        }
    }

    /// Marks each noted glyph of `out` (`Glyph::left_out_before`).
    fn mark(&self, out: &mut [Glyph]) {
        for &at in &self.after {
            if let Some(glyph) = out.get_mut(at) {
                glyph.left_out_before = LeftOutBefore::FormatCharacter;
            }
        }
    }
}

/// The character that stands for the space after a binary operator or a relation at the top
/// level of an equation in a line: a place where the line may break. It is a private-use
/// character, and no text holds it; it shapes as a no-break space of an operator space
/// ([`SpaceKind::Operator`]).
pub const OPERATOR_BREAK_SPACE: char = '\u{E0A0}';

/// The character that stands for an operator break space of the low rank
/// ([`OperatorRank::Low`]), around the multiplication sign `×`: it shapes as the operator break
/// space does.
pub const OPERATOR_LOW_BREAK_SPACE: char = '\u{E0A1}';

/// The private-use character for an operator break space of `rank` and `keep`
/// ([`operator_break_of`]).
pub(crate) const fn operator_break_char(rank: OperatorRank, keep: OperatorBreakKeep) -> char {
    match (rank, keep) {
        (OperatorRank::Main, OperatorBreakKeep::None) => OPERATOR_BREAK_SPACE,
        (OperatorRank::Low, OperatorBreakKeep::None) => OPERATOR_LOW_BREAK_SPACE,
        (OperatorRank::Main, OperatorBreakKeep::HalfBefore) => '\u{E0AB}',
        (OperatorRank::Main, OperatorBreakKeep::HalfAfter) => '\u{E0AC}',
        (OperatorRank::Low, OperatorBreakKeep::HalfBefore) => '\u{E0AD}',
        (OperatorRank::Low, OperatorBreakKeep::HalfAfter) => '\u{E0AE}',
    }
}

/// The rank and half-width retention of `ch` when it is one of the operator break characters of
/// [`operator_break_char`].
pub(crate) const fn operator_break_of(ch: char) -> Option<(OperatorRank, OperatorBreakKeep)> {
    match ch {
        OPERATOR_BREAK_SPACE => Some((OperatorRank::Main, OperatorBreakKeep::None)),
        OPERATOR_LOW_BREAK_SPACE => Some((OperatorRank::Low, OperatorBreakKeep::None)),
        '\u{E0AB}' => Some((OperatorRank::Main, OperatorBreakKeep::HalfBefore)),
        '\u{E0AC}' => Some((OperatorRank::Main, OperatorBreakKeep::HalfAfter)),
        '\u{E0AD}' => Some((OperatorRank::Low, OperatorBreakKeep::HalfBefore)),
        '\u{E0AE}' => Some((OperatorRank::Low, OperatorBreakKeep::HalfAfter)),
        _ => None,
    }
}

/// The character that stands for a slash `/` or a backslash `\` of the top level of an
/// equation where a line may break right before or right after it (`place`), and the slash
/// itself for [`SlashBreak::None`] or another character. They are private-use characters, and
/// no text holds them; each shapes as its slash ([`slash_of_break`]).
pub(crate) const fn slash_break_char(slash: char, place: SlashBreak) -> char {
    match (slash, place) {
        ('/', SlashBreak::Before) => '\u{E0A2}',
        ('/', SlashBreak::After) => '\u{E0A3}',
        ('\\', SlashBreak::Before) => '\u{E0A4}',
        ('\\', SlashBreak::After) => '\u{E0A5}',
        _ => slash,
    }
}

/// The slash and the place to break that `ch` stands for, when it is one of the characters of
/// [`slash_break_char`].
pub(crate) const fn slash_of_break(ch: char) -> Option<(char, SlashBreak)> {
    match ch {
        '\u{E0A2}' => Some(('/', SlashBreak::Before)),
        '\u{E0A3}' => Some(('/', SlashBreak::After)),
        '\u{E0A4}' => Some(('\\', SlashBreak::Before)),
        '\u{E0A5}' => Some(('\\', SlashBreak::After)),
        _ => None,
    }
}

/// Private-use sentinels for typed `U+00A0`, `U+2009`, `U+200A`, `U+2000`, and `U+2001` characters
/// in math runs, keeping them distinct from automatically inserted math spaces so Word's
/// equation-outermost-size space rule applies only to automatic spaces while typed spaces keep
/// their own run size.
pub(crate) const fn typed_math_space_char(ch: char) -> char {
    match ch {
        '\u{00A0}' => '\u{E0A6}',
        '\u{2009}' => '\u{E0A7}',
        '\u{200A}' => '\u{E0A8}',
        '\u{2000}' => '\u{E0A9}',
        '\u{2001}' => '\u{E0AA}',
        other => other,
    }
}

/// Maps a sentinel from [`typed_math_space_char`] back to its real Unicode space character.
pub(crate) const fn typed_math_space_of(ch: char) -> Option<char> {
    match ch {
        '\u{E0A6}' => Some('\u{00A0}'),
        '\u{E0A7}' => Some('\u{2009}'),
        '\u{E0A8}' => Some('\u{200A}'),
        '\u{E0A9}' => Some('\u{2000}'),
        '\u{E0AA}' => Some('\u{2001}'),
        _ => None,
    }
}

/// The letters by which a face counts as holding the letters of a script: alef of the Hebrew
/// and of the Arabic script.
const HEBREW_ALEF: char = '\u{5D0}';
const ARABIC_ALEF: char = '\u{627}';

mod accent;
mod bar;
mod decisions;
mod face;
pub(crate) use face::DrawnEmphasis;
mod look;
mod radical;
mod script;
mod script_place;
mod shadow;
mod substitute;
mod symbol_table;
#[cfg(test)]
mod tests;
mod vertical_assembly;

#[cfg(test)]
pub(crate) use vertical_assembly::fake_parentheses;

pub use accent::{AccentBase, AccentLengths, StretchStackLengths};
pub use bar::BarLengths;
use decisions::Invisible;
pub(crate) use decisions::StandInLines;
pub use decisions::{ShaperSettings, SingleLine};
pub(crate) use face::{
    AutoSpaceAtEnd, BackgroundSource, BalanceWidth, ColorEmojiMode, EquationText, GapIsland,
    GapRowRole, GlyphSource, HorizontalGlyph, HorizontalPart, NoBreakSpaceWidth, PhoneticGuide,
    RunBorder, RunBorderIndex, SeaLineBreak, ShapedBreak, SlashBreak, SplitGlyph, SplitPart,
    TrailingItalic, UnitEastAsia,
};
pub(crate) use script::complex_script as is_complex_script;
pub(crate) use script::invisible_kind;
pub(crate) use script::is_east_asian_text;
pub(crate) use substitute::PanoseClass;

/// Whether `glyph` is a variation selector's, which the shaper writes only for one that opens
/// its run where the target joins a selector to the character before it: the face's missing
/// glyph, which the layout makes a mark without width when a character comes before it in
/// its paragraph.
pub(crate) fn is_selector(glyph: &Glyph) -> bool {
    matches!(
        script::invisible_kind(glyph.ch),
        Some(script::InvisibleKind::Selector)
    )
}

/// Whether layout may show `shown` in line text for the single source character `source`
/// (symbol-font transcoding in U+F020..=U+F0FF or RTL bracket mirroring).
pub(crate) fn shows_as_transcoded(source: char, shown: char) -> bool {
    if script::mirror(source) == shown && source != shown {
        return true;
    }
    if script::symbol_stand_in(source) == Some(shown) {
        return true;
    }
    let base = u32::from(crate::params::SYMBOL_AREA[0]);
    let start = base + u32::from(' ');
    let end = u32::from(crate::params::SYMBOL_AREA[1]);
    let code = u32::from(source);
    let symbol_code = if (start..=end).contains(&code) {
        Some(code)
    } else if (' '..='\u{FF}').contains(&source) {
        Some(base + code)
    } else {
        None
    };
    let Some(symbol) = symbol_code.and_then(char::from_u32) else {
        return false;
    };
    if shown == symbol {
        return true;
    }
    if (start..=end).contains(&code)
        && (shown == char::REPLACEMENT_CHARACTER || char::from_u32(code - base) == Some(shown))
    {
        return true;
    }
    [SymbolFont::Symbol, SymbolFont::Wingdings]
        .into_iter()
        .any(|font| symbol_table::text(font, symbol) == Some(shown))
}
pub(crate) use face::MathPlace;
#[cfg(test)]
pub use face::MathRole;
pub use face::{
    DrawnGlow, DrawnReflection, DrawnShadow, DrawnTextFill, Face, FaceIndex, Faces, FontSide,
    Glyph, LeftOutBefore, LineSizing, MathFace, MathRoom, MirroredGlyph, OperatorBreakKeep,
    OperatorRank, PunctuationHalf, RoomLimit, RunDirection, RunLines, ShadowForm, ShadowRoom,
    SpaceKind, Standing, TextPlace, TextRelief,
};
use look::{
    Edges, ScriptMove, ScriptScale, background, color, full_size, hold_math_spaces, kerned,
    math_ink_below, math_size_and_rise, outline, scale, size_and_rise, spread, superscript_cap,
};
pub use radical::{RadicalElement, RadicalLengths, RadicalUnits};
pub(crate) use script::mirror;
use script::{
    FaceSlot, HintLanguage, HintedLatin, HintedSet, SymbolFont, complex_script, face_slot,
    font_side, mirrored, numeric_at, symbol_stand_in, takes_east_asian_face, upper,
};
pub(crate) use shadow::legacy_offset;

/// A character of a growing delimiter as [`Shaper::grow`] draws it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrownGlyph {
    /// Whether the delimiter's content counts as a subformula
    /// ([`Shaper::counts_as_sub_formula`]).
    pub sub_formula: bool,
    /// The parts of the glyph assembly after the first, from the bottom, when the character
    /// draws an assembly: the character's own glyph draws the first part, and each of these
    /// stands at the character's place, with its own rise; none for a character that draws one
    /// glyph.
    pub parts: Vec<Glyph>,
}

/// The faces that a run's text takes, each `None` when the run has no face for it, as
/// [`Shaper::faces_of`] finds them.
#[derive(Clone, Debug)]
struct RunFaces {
    /// The face of ASCII characters.
    ascii: Option<FaceIndex>,
    /// The face of other characters.
    other: Option<FaceIndex>,
    /// The face of ASCII characters at the size of small capitals.
    small_ascii: Option<FaceIndex>,
    /// The face of other characters at the size of small capitals.
    small_other: Option<FaceIndex>,
    /// The complex script face.
    complex: Option<FaceIndex>,
    /// The complex script face at the size of small capitals.
    small_complex: Option<FaceIndex>,
    /// The face of the characters of the complex script slot that are not letters of a complex
    /// script, where the target draws them, or fits them on their line, in another face than the
    /// letters because the run's complex script font is missing
    /// ([`Shaper::complex_others_face`]); `None` when they take the complex script face for both.
    complex_others: Option<OthersFace>,
    /// Same as `complex_others` at the size of small capitals.
    small_complex_others: Option<OthersFace>,
    /// The East Asian face.
    east_asian: Option<FaceIndex>,
    /// The East Asian face at the size of small capitals.
    small_east_asian: Option<FaceIndex>,
    /// The face of the digits of a run with `w:rtl`: the ASCII font with the complex script
    /// size, bold and italic.
    rtl_digits: Option<FaceIndex>,
    /// The faces of the characters that leave the run's face when it splits by the character
    /// set of its suffixed font name, or `None` when it does not split.
    split: Option<SplitFaces>,
    /// The characters that the run's East Asian hint moves into the East Asian slot, or `None`
    /// when it moves none.
    hinted: Option<HintedSet>,
    /// The upright math font face (`Cambria Math`) for operators, delimiters, punctuation,
    /// spaces, and alphanumeric characters that a math run's own non-Cambria font lacks.
    math_fallback: Option<FaceIndex>,
    /// The slots of which the shaper noted the run's characters as not drawn, so that it notes
    /// each slot of the run once ([`Shaper::note_slot_not_drawn`]).
    not_drawn: std::cell::RefCell<Vec<FaceSlot>>,
}

/// What a measure of a run's text gives ([`Shaper::measure`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Measure {
    /// The glyphs of the text.
    Glyphs,
    /// The layout's choice of a face for each character of the text, with the shaper's notes
    /// of the faces that it looks for, without shaping the text or measuring its glyphs. It
    /// keeps the first glyph of the run and of each shaped stretch, so that a variation
    /// selector finds a glyph before it where the layout finds one ([`Shaper::push_invisible`]).
    Faces,
}

/// The faces that the characters of each [`SplitClass`] take in a run that splits, each `None`
/// when the run's text holds no such character or the caller has no face for it, as
/// [`Shaper::split_faces`] finds them.
#[derive(Clone, Copy, Debug)]
struct SplitFaces {
    /// The face of letters.
    letter: Option<FaceIndex>,
    /// The face of General Punctuation.
    punctuation: Option<FaceIndex>,
    /// The face of Letterlike Symbols.
    symbol: Option<FaceIndex>,
}

impl SplitFaces {
    /// The face of a character that leaves the run's face, or `None` for one that keeps it.
    fn face(self, ch: char) -> Option<FaceIndex> {
        match SplitClass::of(ch)? {
            SplitClass::Letter => self.letter,
            SplitClass::Punctuation => self.punctuation,
            SplitClass::Symbol => self.symbol,
        }
    }
}

impl RunFaces {
    /// The face of a slot.
    const fn get(&self, slot: FaceSlot) -> Option<FaceIndex> {
        match slot {
            FaceSlot::Ascii => self.ascii,
            FaceSlot::Other => self.other,
            FaceSlot::SmallAscii => self.small_ascii,
            FaceSlot::SmallOther => self.small_other,
            FaceSlot::Complex => self.complex,
            FaceSlot::SmallComplex => self.small_complex,
            FaceSlot::EastAsian => self.east_asian,
            FaceSlot::SmallEastAsian => self.small_east_asian,
        }
    }

    /// The face of the character `ch` of a slot: the slot's face, or for a character of the
    /// complex script slot that is not a letter of a complex script, the face of those
    /// characters where it differs.
    fn of(&self, slot: FaceSlot, ch: char) -> Option<FaceIndex> {
        match slot {
            FaceSlot::Complex if !complex_script(ch) => match self.complex_others {
                Some(OthersFace::Drawn(face)) => Some(face),
                Some(OthersFace::Fitted(_)) | None => self.complex,
            },
            FaceSlot::SmallComplex if !complex_script(ch) => match self.small_complex_others {
                Some(OthersFace::Drawn(face)) => Some(face),
                Some(OthersFace::Fitted(_)) | None => self.small_complex,
            },
            _ => self.get(slot),
        }
    }
}

/// A place that a face of a run's text may come from, as [`Shaper::face_sources`] lists them.
/// A source borrows the family that the run asks for and the font table's alternate name, so
/// that a face lookup copies no name that the run or the table already holds.
#[derive(Clone, Debug, PartialEq, Eq)]
enum FaceSource<'a> {
    /// The family that the run asks for.
    Own(Cow<'a, FamilyName>),
    /// A name that stands for the family that the run asks for: the font table's alternate
    /// name, the first font of a name that lists fonts, or the family of a suffixed font name
    /// ([`Fonts::substitute`]).
    ///
    /// [`Fonts::substitute`]: crate::Fonts::substitute
    StandIn(Cow<'a, FamilyName>),
    /// The target's observed substitute of the missing family that the run asks for
    /// ([`Fonts::family_substitute`]).
    ///
    /// [`Fonts::family_substitute`]: crate::Fonts::family_substitute
    FamilySubstitute(Cow<'a, FamilyName>),
    /// A family that Word draws in place of a missing one.
    Fallback(Cow<'a, FamilyName>),
}

/// Whether a face that the caller chose has the style asked for, so that the layout makes no
/// synthetic bold or italic with it and asks for no other face.
const fn styled(chosen: &ChosenFace) -> bool {
    !chosen.synthetic_bold && !chosen.synthetic_italic
}

/// Adds `need` to `out` when `out` does not hold it.
fn push_need(out: &mut Vec<ScannedNeed>, need: ScannedNeed) {
    if !out.contains(&need) {
        out.push(need);
    }
}

/// The format that the face of `slot` takes in a run with `props`, whether its font is the
/// ASCII font of that format, and its script.
fn slot_props(props: &RunProps, slot: FaceSlot) -> (Cow<'_, RunProps>, bool, Script) {
    match slot {
        FaceSlot::Ascii | FaceSlot::SmallAscii => (Cow::Borrowed(props), true, Script::Latin),
        FaceSlot::Other | FaceSlot::SmallOther => (Cow::Borrowed(props), false, Script::Latin),
        FaceSlot::Complex | FaceSlot::SmallComplex => {
            (Cow::Owned(props.complex_script()), true, Script::Complex)
        }
        FaceSlot::EastAsian | FaceSlot::SmallEastAsian => {
            (Cow::Owned(props.east_asian()), true, Script::EastAsian)
        }
    }
}

/// The faces, in order, in which the layout looks for `ch`, which a face of the family `family`
/// and the classification of the pair lacks: the substitute of list labels where `label` says
/// that the text is a list label's and labels have one for `ch`, else the table of substitute
/// faces, with its Latin faces where `latin` says so.
fn block_substitutes(
    face: (&str, Option<f_office_fonts::FaceClassification>),
    (ch, latin): (char, bool),
    label: bool,
) -> Vec<FamilyName> {
    match label.then(|| substitute::label_substitute(ch)).flatten() {
        Some(substitute) => vec![substitute],
        None => substitute::substitutes(face, ch, latin),
    }
}

/// Whether the table of substitute faces gives `ch`, which the face of `slot` lacks, Latin
/// substitute faces.
fn latin_substitutes(slot: FaceSlot, ch: char) -> bool {
    match slot {
        FaceSlot::Complex | FaceSlot::SmallComplex => false,
        FaceSlot::EastAsian | FaceSlot::SmallEastAsian => {
            !CharacterClass::EastAsianFont.contains(ch)
        }
        _ => true,
    }
}

/// The font slot of a run's ASCII characters, or of its other characters: each falls back to
/// the other when the run leaves it out.
fn font_slot(props: &RunProps, ascii: bool) -> Option<&FontRef> {
    if ascii {
        props.font_ascii.as_ref().or(props.font_hansi.as_ref())
    } else {
        props.font_hansi.as_ref().or(props.font_ascii.as_ref())
    }
}

/// Whether the run's ASCII and High ANSI font slots differ at the slot/reference level: two
/// explicit names match ASCII case-insensitively, an omitted slot matches the default
/// [`LAST_RESORT`] (`Times New Roman`), and theme slots match only the same theme slot (not an
/// explicit family name or another theme slot).
fn ascii_hansi_differ(props: &RunProps) -> bool {
    !match (props.font_ascii.as_ref(), props.font_hansi.as_ref()) {
        (None, None) => true,
        (Some(FontRef::Name(a)), Some(FontRef::Name(b))) => FamilyName::new(a.as_str()).is(b),
        (Some(FontRef::Name(name)), None) | (None, Some(FontRef::Name(name))) => {
            LAST_RESORT.is(name)
        }
        (Some(a), Some(b)) => a == b,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// A stretch of characters of one shaped script in a run's text, by character index.
struct Stretch {
    range: std::ops::Range<usize>,
    script: ShapedScript,
}

/// The context of the stretch of the characters `range` of a text of `count` characters whose
/// context is `context`: the text's context on each side where the stretch reaches the text's
/// end on that side, and none elsewhere.
fn stretch_context<'a>(
    context: ShapeContext<'a>,
    range: &std::ops::Range<usize>,
    count: usize,
) -> ShapeContext<'a> {
    let before = if range.start == 0 { context.before } else { "" };
    let after = if range.end == count {
        context.after
    } else {
        ""
    };
    ShapeContext::new(before, after)
}

/// The letters of the neighbouring runs that a stretch of a run's text is shaped with, where its
/// text has a context: the letters of the stretch's script just before the text, back to a
/// character of another script or none, and just after it. Word shapes the text of two runs
/// whose letters join as one text, so that a cluster forms across their border and the glyphs
/// at the border take the places of the joined text. The rest of the context stays the context
/// of the shaping.
///
/// quirk: `LetterJoins::DrawingDifferences` (src/quirks.rs)
struct BorderLetters<'a> {
    /// The letters before the text.
    head: &'a str,
    /// The letters after the text.
    tail: &'a str,
    /// The characters around the head, the text and the tail.
    context: ShapeContext<'a>,
}

impl<'a> BorderLetters<'a> {
    /// The border letters of a stretch of `script` whose context is `context`: none for Latin
    /// text and emoji, whose glyphs keep the shaping of their own run.
    fn of(context: ShapeContext<'a>, script: ShapedScript) -> Self {
        let complex = !matches!(script, ShapedScript::Latin | ShapedScript::Emoji);
        let joins = |ch: char| complex && ShapedScript::of(ch) == Some(script);
        let head_start = context
            .before
            .char_indices()
            .rev()
            .take_while(|&(_, ch)| joins(ch))
            .last()
            .map_or(context.before.len(), |(at, _)| at);
        let tail_end = context
            .after
            .char_indices()
            .find(|&(_, ch)| !joins(ch))
            .map_or(context.after.len(), |(at, _)| at);
        let (before, head) = context
            .before
            .split_at_checked(head_start)
            .unwrap_or((context.before, ""));
        let (tail, after) = context
            .after
            .split_at_checked(tail_end)
            .unwrap_or(("", context.after));
        Self {
            head,
            tail,
            context: ShapeContext::new(before, after),
        }
    }

    /// The text to shape: `text` with the head before it and the tail after it.
    fn around<'t>(&'t self, text: &'t str) -> Cow<'t, str> {
        if self.head.is_empty() && self.tail.is_empty() {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(format!("{}{text}{}", self.head, self.tail))
        }
    }
}

/// The glyphs of a stretch's own text, of a text shaped with its border letters
/// ([`BorderLetters`]): the glyphs of the clusters that start in the own text, each cluster
/// counted from the own text's start. A cluster that starts in the head is drawn by the run
/// before, and one that starts in the tail by the run after.
///
/// quirk: `LetterJoins::DrawingDifferences` (src/quirks.rs)
struct OwnGlyphs {
    /// The glyphs.
    glyphs: Vec<ShapedGlyph>,
    /// The end, in bytes from the own text's start, of the own text and of the characters of
    /// the tail that its last cluster holds.
    end: usize,
    /// The characters of a split cluster that the own text holds: of its last cluster, when
    /// characters of the tail lie in it, or of the cluster that starts in the head and holds the
    /// whole own text, when no cluster starts in the own text.
    split: Option<SplitPart>,
}

impl OwnGlyphs {
    /// The own glyphs of `glyphs`, shaped from `text`, whose own text is the bytes `own`.
    fn of(glyphs: &[ShapedGlyph], text: &str, own: std::ops::Range<usize>) -> Self {
        let mut starts: Vec<usize> = glyphs.iter().map(|glyph| glyph.cluster).collect();
        starts.sort_unstable();
        starts.dedup();
        let end_of = |cluster: usize| {
            starts
                .iter()
                .copied()
                .find(|&start| start > cluster)
                .unwrap_or(text.len())
        };
        let chars = |range: std::ops::Range<usize>| {
            u16::try_from(text.get(range).map_or(0, |part| part.chars().count()))
                .unwrap_or(u16::MAX)
        };
        let part = |cluster: usize, (from, to): (usize, usize)| SplitPart {
            chars: chars(cluster..end_of(cluster)),
            from: chars(cluster..from),
            to: chars(cluster..to.min(end_of(cluster))),
        };
        let head = starts
            .iter()
            .copied()
            .rfind(|&start| start < own.start)
            .filter(|&cluster| end_of(cluster) > own.start);
        let last = starts.iter().copied().rfind(|start| own.contains(start));
        let split = match last {
            Some(cluster) => (end_of(cluster) > own.end).then(|| part(cluster, (cluster, own.end))),
            None => head.map(|cluster| part(cluster, (own.start, own.end))),
        };
        let end = last.map_or(own.end, |cluster| end_of(cluster).max(own.end));
        let glyphs = glyphs
            .iter()
            .filter(|glyph| own.contains(&glyph.cluster))
            .map(|&glyph| {
                let mut glyph = glyph;
                glyph.cluster -= own.start;
                glyph
            })
            .collect();
        Self {
            glyphs,
            end: end - own.start,
            split,
        }
    }
}

/// Gives the glyphs of the last cluster of a stretch's glyphs `pushed`, in the order of reading,
/// the characters `split` of a split cluster that their run holds and draws ([`Glyph::split`]):
/// every glyph from the last that starts a cluster on.
fn mark_split_cluster(pushed: &mut [Glyph], split: Option<SplitPart>) {
    let Some(split) = split else {
        return;
    };
    let last_start = pushed
        .iter()
        .rposition(|glyph| glyph.shaped_break != ShapedBreak::Continuation)
        .unwrap_or(0);
    for glyph in pushed.iter_mut().skip(last_start) {
        glyph.split = Some(SplitGlyph::Drawn(split));
    }
}

/// Puts the spaces of a run's glyphs `measured` that no rule gives a side and that lie next to
/// the run's complex script text, past the spaces between them, on the other side: the run's
/// ASCII font draws them, apart from the complex script font of that text. Other spaces keep
/// their side.
fn side_spaces_by_complex_script(measured: &mut [Glyph]) {
    fn pass<'a>(glyphs: impl Iterator<Item = &'a mut Glyph>) {
        let mut after_complex_script = false;
        for glyph in glyphs {
            if glyph.ch != ' ' {
                after_complex_script = glyph.side == FontSide::ComplexScript;
            } else if after_complex_script && glyph.side == FontSide::Open {
                glyph.side = FontSide::Other;
            }
        }
    }
    pass(measured.iter_mut());
    pass(measured.iter_mut().rev());
}

/// Neutral characters (spaces and non-mirrored punctuation) that stay inside an Arabic
/// shaped stretch when they share its face, so OpenType `GPOS`/`GSUB` lookups referencing
/// `space` or punctuation apply across Arabic words.
fn is_arabic_shaped_neutral(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\u{00A0}' | '.' | ':' | '!' | '/' | '،' | '؛' | '؟'
    )
}

/// Extends the trailing stretch when it ends at `start` with the same `script`, or starts a new
/// stretch covering `start..index + 1`.
fn push_stretch(stretches: &mut Vec<Stretch>, start: usize, index: usize, script: ShapedScript) {
    match stretches.last_mut() {
        Some(last) if last.range.end == start && last.script == script => {
            last.range.end = index + 1;
        }
        _ => stretches.push(Stretch {
            range: start..index + 1,
            script,
        }),
    }
}

/// The stretches of a text whose characters have a shaped script: each is as long as the
/// characters of one script go on without another character between them. For Arabic, neutral
/// spaces and non-mirrored punctuation that satisfy `arabic_neutral` stay inside adjacent
/// Arabic stretches so OpenType `GPOS`/`GSUB` lookups across word boundaries apply. Zero-width
/// joiners/non-joiners inherit an immediately preceding shaped script so Indic/Arabic conjuncts
/// stay unbroken, and combining diacritical marks attach to a preceding unshaped base character
/// as a [`ShapedScript::Latin`] cluster without slowing plain ASCII runs. `after` is the text's
/// context after it, whose border letters a stretch at the text's end is shaped with
/// ([`BorderLetters`]).
fn shaped_stretches(
    chars: &[char],
    (allow_combining, after): (bool, &str),
    mut arabic_neutral: impl FnMut(char) -> bool,
) -> Vec<Stretch> {
    let mut stretches: Vec<Stretch> = Vec::new();
    let mut pending_neutral: Option<usize> = None;
    let mut index = 0;
    while let Some(&ch) = chars.get(index) {
        if allow_combining && let Some(end) = emoji_sequence_end(chars, index) {
            pending_neutral = None;
            stretches.push(Stretch {
                range: index..end,
                script: ShapedScript::Emoji,
            });
            index = end;
            continue;
        }
        if matches!(ch, '\u{200C}' | '\u{200D}') && extend_adjacent(&mut stretches, index) {
            index += 1;
            continue;
        }
        if allow_combining && is_combining_mark(ch) {
            pending_neutral = None;
            extend_combining_mark(&mut stretches, index);
            index += 1;
            continue;
        }
        if let Some(script) = ShapedScript::of(ch) {
            push_script_stretch(&mut stretches, &mut pending_neutral, index, script);
        } else if is_arabic_shaped_neutral(ch) && arabic_neutral(ch) {
            handle_arabic_neutral(&mut stretches, &mut pending_neutral, index);
        } else {
            pending_neutral = None;
        }
        index += 1;
    }
    retain_shaped_stretches(&mut stretches, chars, after);
    stretches
}

/// Pushes one character of `script` into `stretches`, attaching any preceding neutral prefix
/// when `script` is Arabic.
fn push_script_stretch(
    stretches: &mut Vec<Stretch>,
    pending_neutral: &mut Option<usize>,
    index: usize,
    script: ShapedScript,
) {
    let start = if script == ShapedScript::Arabic {
        pending_neutral.take().unwrap_or(index)
    } else {
        *pending_neutral = None;
        index
    };
    push_stretch(stretches, start, index, script);
}

/// Exclusive end index of an emoji sequence starting at `start` (ZWJ sequences, Fitzpatrick
/// skin-tone modifiers, regional indicator flag pairs, keycaps, `FE0F` emoji presentation
/// sequences, and supplementary pictographs), or `None` for non-emoji text.
fn emoji_sequence_end(chars: &[char], start: usize) -> Option<usize> {
    let ch = *chars.get(start)?;
    // Regional indicator flag pair (e.g. 🇺🇸, 🇯🇵).
    if is_regional_indicator(ch) {
        let next = chars.get(start + 1).copied();
        return Some(if next.is_some_and(is_regional_indicator) {
            start + 2
        } else {
            start + 1
        });
    }
    // Keycap sequence: `[0-9#*]` + optional `FE0F` + `20E3`.
    if let Some(end) = keycap_end(chars, start, ch) {
        return Some(end);
    }
    let supplementary = is_supplementary_emoji(ch);
    let bmp_emoji = !supplementary && crate::character_class::is_emoji_above_latin_1(ch);
    if !supplementary && !bmp_emoji {
        return None;
    }
    let end = extend_emoji_cluster(chars, start + 1);
    // Standalone BMP symbols without FE0F/ZWJ/modifier stay on their native/symbol font path.
    if bmp_emoji && end == start + 1 {
        return None;
    }
    Some(end)
}

/// Exclusive end index of a keycap sequence (`[0-9#*] [FE0F]? 20E3`) starting at `start`.
fn keycap_end(chars: &[char], start: usize, ch: char) -> Option<usize> {
    if !matches!(ch, '0'..='9' | '#' | '*') {
        return None;
    }
    let mut cursor = start + 1;
    if chars.get(cursor) == Some(&'\u{FE0F}') {
        cursor += 1;
    }
    (chars.get(cursor) == Some(&'\u{20E3}')).then_some(cursor + 1)
}

/// Advances past emoji modifiers (`FE0F`, Fitzpatrick skin tones, subdivision tag characters,
/// and `ZWJ` + joined emoji segments) starting at `cursor`.
fn extend_emoji_cluster(chars: &[char], mut cursor: usize) -> usize {
    loop {
        if chars.get(cursor) == Some(&'\u{FE0F}') {
            cursor += 1;
        }
        if chars
            .get(cursor)
            .copied()
            .is_some_and(is_skin_tone_modifier)
        {
            cursor += 1;
        }
        while chars
            .get(cursor)
            .copied()
            .is_some_and(|c| matches!(c, '\u{E0020}'..='\u{E007F}'))
        {
            cursor += 1;
        }
        if chars.get(cursor) == Some(&'\u{200D}')
            && let Some(&after) = chars.get(cursor + 1)
            && is_emoji_join_target(after)
        {
            cursor += 2;
            continue;
        }
        return cursor;
    }
}

const fn is_regional_indicator(ch: char) -> bool {
    matches!(ch, '\u{1F1E6}'..='\u{1F1FF}')
}

const fn is_skin_tone_modifier(ch: char) -> bool {
    matches!(ch, '\u{1F3FB}'..='\u{1F3FF}')
}

const fn is_supplementary_emoji(ch: char) -> bool {
    matches!(ch, '\u{1F000}'..='\u{1FAFF}')
}

fn is_emoji_join_target(ch: char) -> bool {
    is_supplementary_emoji(ch) || crate::character_class::is_emoji_above_latin_1(ch)
}

/// Drops unpointed Hebrew stretches that contain no marks, presentation forms, or joiners so
/// non-joining Hebrew letters stay on the fast cmap + `w:kern` path. A stretch at the text's end
/// stays when the Hebrew letters of the context `after` it, its border letters, hold such a
/// character: a point after the border joins the cluster of the stretch's last letter.
fn retain_shaped_stretches(stretches: &mut Vec<Stretch>, chars: &[char], after: &str) {
    let pointed = |ch: char| {
        matches!(
            ch,
            '\u{0591}'..='\u{05C7}' | '\u{FB1D}'..='\u{FB4F}' | '\u{200C}' | '\u{200D}'
        )
    };
    let border_pointed = after
        .chars()
        .take_while(|&ch| ShapedScript::of(ch) == Some(ShapedScript::Hebrew))
        .any(pointed);
    stretches.retain(|stretch| {
        stretch.script != ShapedScript::Hebrew
            || (border_pointed && stretch.range.end == chars.len())
            || chars
                .get(stretch.range.clone())
                .unwrap_or_default()
                .iter()
                .any(|&ch| pointed(ch))
    });
}

/// Returns `(decomposed_extra, base_ligature_extra)` for an Arabic cluster of `group` shaped into
/// `glyph_count` glyphs: extra detached mark glyphs after `g_0` when `glyph_count > group.len()`,
/// or medial combining-mark characters absorbed into `g_0` when `1 < glyph_count < group.len()`
/// and the cluster ends on a base letter.
fn arabic_cluster_offsets(group: &[char], glyph_count: usize) -> (usize, usize) {
    let is_arabic = group
        .first()
        .is_some_and(|&ch| ShapedScript::of(ch) == Some(ShapedScript::Arabic));
    if !is_arabic {
        return (0, 0);
    }
    if glyph_count > group.len() {
        return (glyph_count - group.len(), 0);
    }
    let ends_on_letter = group
        .last()
        .is_some_and(|&ch| unicode_bidi::bidi_class(ch) != unicode_bidi::BidiClass::NSM);
    if glyph_count > 1 && glyph_count < group.len() && ends_on_letter {
        return (0, group.len() - glyph_count);
    }
    (0, 0)
}

/// Maps glyph `index` of a shaped cluster back to its source character and whether it is an
/// extra decomposed mark glyph.
fn cluster_char_at(
    group: &[char],
    index: usize,
    (arabic_extra, base_ligature_extra): (usize, usize),
) -> (Option<char>, bool) {
    if arabic_extra > 0 && index > 0 && index <= arabic_extra {
        return (group.first().copied(), true);
    }
    let ch = if arabic_extra > 0 && index > arabic_extra {
        group.get(index - arabic_extra).copied()
    } else if base_ligature_extra > 0 && index > 0 {
        group.get(index + base_ligature_extra).copied()
    } else {
        group.get(index).or(group.last()).copied()
    };
    (ch, false)
}

/// Line-break role for the glyph at `index` inside a shaped cluster, given whether a
/// dictionary/LSTM word boundary falls immediately before the cluster (`has_break`).
const fn cluster_break_role(index: usize, has_break: bool) -> ShapedBreak {
    if index > 0 {
        ShapedBreak::Continuation
    } else if has_break {
        ShapedBreak::Before
    } else {
        ShapedBreak::None
    }
}

/// Sorted inner byte offsets where a Southeast Asian stretch of `script` may break across lines:
/// the word ends of [`dictionary_breaks`] when the script needs them and `enabled` allows it,
/// and none otherwise.
fn sea_line_breaks(script: ShapedScript, enabled: SeaLineBreak, text: &str) -> Vec<usize> {
    if !script.needs_dictionary_breaks() || !enabled.allows(script) {
        return Vec::new();
    }
    dictionary_breaks(text)
}

/// Sorted inner byte offsets of the word ends that the ICU4X LSTM line segmenter finds in `text`.
#[cfg(feature = "sea-line-break")]
fn dictionary_breaks(text: &str) -> Vec<usize> {
    let segmenter =
        icu_segmenter::LineSegmenter::new_lstm(icu_segmenter::options::LineBreakOptions::default());
    segmenter
        .segment_str(text)
        .filter(|&offset| offset > 0 && offset < text.len())
        .collect()
}

/// No word ends: a build without the `sea-line-break` feature has no segmenter.
#[cfg(not(feature = "sea-line-break"))]
const fn dictionary_breaks(_text: &str) -> Vec<usize> {
    Vec::new()
}

/// Extends the trailing stretch to include `index` when it immediately precedes `index`.
fn extend_adjacent(stretches: &mut [Stretch], index: usize) -> bool {
    if let Some(last) = stretches.last_mut()
        && last.range.end == index
    {
        last.range.end = index + 1;
        true
    } else {
        false
    }
}

/// Extends an immediately preceding Arabic stretch across a neutral space/punctuation, or marks
/// `pending_neutral` if a following Arabic character may absorb it.
fn handle_arabic_neutral(
    stretches: &mut [Stretch],
    pending_neutral: &mut Option<usize>,
    index: usize,
) {
    if let Some(last) = stretches.last_mut()
        && last.range.end == index
        && last.script == ShapedScript::Arabic
    {
        last.range.end = index + 1;
    } else {
        pending_neutral.get_or_insert(index);
    }
}

/// Extends an immediately preceding stretch across a combining diacritical mark, or groups the
/// preceding unshaped base character with this mark into a [`ShapedScript::Latin`] stretch.
fn extend_combining_mark(stretches: &mut Vec<Stretch>, index: usize) {
    if extend_adjacent(stretches, index) {
        return;
    }
    let start = index.saturating_sub(1);
    push_stretch(stretches, start, index, ShapedScript::Latin);
}

#[cfg(test)]
thread_local! {
    /// The looks at a stretch of a shaped script on this thread: one each time that
    /// [`Shaper::measure`] asks whether a stretch starts at a character. A test bounds the
    /// work of a long text by this count, and not by a time.
    static STRETCH_LOOKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts a look at a stretch (`STRETCH_LOOKS`). Only a test build keeps the count.
fn count_stretch_look() {
    #[cfg(test)]
    STRETCH_LOOKS.with(|looks| looks.set(looks.get() + 1));
}

/// How a substituted font was resolved by [`Shaper`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FontResolution {
    /// Resolved through a named stand-in for the requested family (Compatifont stand-in,
    /// font-table alternate, comma-list head, suffixed base, or family substitute).
    StandIn,
    /// Resolved through Word's missing-font fallback (theme/font-table fallback, script
    /// fallback, or last resort).
    Fallback,
}

/// Which source resolved a face lookup in [`Shaper::find`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaceOrigin {
    /// Matched the requested family directly (may still have `chosen.stands_in == true`).
    Own,
    /// Resolved through an alternate name, comma-list head, suffixed base, or family substitute.
    StandIn,
    /// Resolved through missing-font fallback.
    Fallback,
}

/// The fonts that a shaper matched or drew in another way than the runs ask, for the warnings
/// and fidelity report of a layout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontNotes {
    /// Each family that a run asked for and that resolved natively (not a stand-in or fallback).
    pub matched: std::collections::BTreeSet<(String, FontId)>,
    /// Each family that a run asks for, with the font of the face that draws it in its place and
    /// whether it came from a stand-in or missing-font fallback.
    pub substituted: std::collections::BTreeMap<(String, FontId), FontResolution>,
    /// Each font whose text of a shaped script the caller could not shape, with the cause. Its
    /// characters have the glyphs of the font's character map.
    pub unshaped: std::collections::BTreeSet<(FontId, ShapeFailure)>,
    /// Each font with a glyph whose ink the layout asked for and the caller could not measure,
    /// with the cause. The layout places that glyph as one without ink.
    pub ink_not_measured: std::collections::BTreeSet<(FontId, OutlineError)>,
    /// Rendered `.notdef` glyphs grouped by `(font, UnicodeBlock)` with occurrence counts.
    pub missing_glyphs: std::collections::BTreeMap<(Option<FontId>, crate::UnicodeBlock), u32>,
    /// Each family whose text the layout left out because the caller has no face for it, nor
    /// for a family that Word draws in its place: the family that the text asks for, `None`
    /// for text that names no font, with the families tried, in order, and the styles of the
    /// faces that the text asks for.
    pub not_drawn: StyledFonts,
    /// Each family that the layout looked for a face of and found none, nor of a family that
    /// Word draws in its place: the family of a paragraph mark, a tab or a line break, which
    /// then takes no face, or a family of a glyph fallback, which a character that its run's
    /// font lacks then does not take. The family asked for, `None` where the run names no font,
    /// with the families tried, in order, and the styles of the faces looked for.
    pub faceless: StyledFonts,
    /// Each family of which the layout found a face, but none of a style that a run asks for,
    /// so that it draws the run's text with a synthetic bold or italic: the family asked for
    /// and the families tried, in order, with the styles of the faces that it lacked.
    pub unstyled: StyledFonts,
}

/// A font that runs ask for, by the family asked for (`None` where a run names no font) and
/// the families tried, in order, each with the styles of the faces that the runs ask for.
pub type StyledFonts = std::collections::BTreeMap<
    (Option<String>, Vec<String>),
    std::collections::BTreeSet<FaceStyle>,
>;

/// A font need that the scan of a document finds: the family asked for, `None` where a run
/// names no font, the families tried, in order, and the style of the face asked for.
pub(crate) type ScannedNeed = (Option<String>, Vec<String>, FaceStyle);

/// Whether a run with `props` whose font slot asks for `family` takes the math font itself.
/// Another font named on a math run keeps its bold and italic face for alphanumeric characters
/// that stay in that font.
fn takes_math_font(props: &RunProps, family: Option<&FamilyName>) -> bool {
    props.math == Some(true) && family.is_none_or(|f| f.is(crate::math::MATH_FONT))
}

/// Adds the style `style` to the font `font` of `fonts`.
pub(crate) fn note_style(
    fonts: &mut StyledFonts,
    font: (Option<String>, Vec<String>),
    style: FaceStyle,
) {
    fonts.entry(font).or_default().insert(style);
}

/// Adds the fonts of `other` to `fonts`, with the styles of both.
fn add_styled(fonts: &mut StyledFonts, other: StyledFonts) {
    for (font, styles) in other {
        fonts.entry(font).or_default().extend(styles);
    }
}

/// The style of the face that a run with `props` asks for. The math font itself asks for the
/// upright regular face: its bold and italic are the mathematical alphanumeric letters, and
/// `math_font` says that the run takes it.
pub(crate) fn asked_style(props: &RunProps, math_font: bool) -> FaceStyle {
    FaceStyle::of(
        props.bold.unwrap_or(false) && !math_font,
        props.italic.unwrap_or(false) && !math_font,
    )
}

impl FontNotes {
    /// Adds the notes of `other`; a note that both hold stays one.
    pub fn add(&mut self, other: Self) {
        self.matched.extend(other.matched);
        for (key, resolution) in other.substituted {
            self.substituted
                .entry(key)
                .and_modify(|existing| *existing = (*existing).max(resolution))
                .or_insert(resolution);
        }
        self.unshaped.extend(other.unshaped);
        self.ink_not_measured.extend(other.ink_not_measured);
        for (key, count) in other.missing_glyphs {
            self.missing_glyphs
                .entry(key)
                .and_modify(|existing| *existing = existing.saturating_add(count))
                .or_insert(count);
        }
        add_styled(&mut self.not_drawn, other.not_drawn);
        add_styled(&mut self.faceless, other.faceless);
        add_styled(&mut self.unstyled, other.unstyled);
    }
}

/// Chooses faces for runs and measures their text.
/// Cached result of [`Shaper::find_noted`] for one `(written, style, script)` lookup.
#[derive(Clone, Debug)]
enum FoundFace {
    Found(ChosenFace, FaceOrigin),
    Missing((Option<String>, Vec<String>)),
}

type FindKey = (Option<String>, FaceStyle, Script);

/// Which curly quotation marks (`‘’“”`) have the blank half of an East Asian mark, which kerning
/// closes up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlankQuotes {
    /// Those that the run's East Asian font draws.
    EastAsian,
    /// Those that its High-ANSI font draws too, in a paragraph with `w:wordWrap` off.
    HighAnsiToo,
}

impl BlankQuotes {
    /// The marks of a paragraph whose `w:wordWrap` is on or off.
    pub(crate) const fn of(word_wrap: bool) -> Self {
        if word_wrap {
            Self::EastAsian
        } else {
            Self::HighAnsiToo
        }
    }
}

pub struct Shaper<'a> {
    fonts: &'a dyn Fonts,
    theme: &'a Theme,
    /// Temporary per-chart theme override (`word/theme/themeOverride*.xml`), active while laying
    /// out a chart and its `c:userShapes`.
    theme_override: Option<Box<Theme>>,
    table: &'a FontTable,
    /// Every face used so far, which only [`Self::intern`] adds to.
    faces: Vec<Face>,
    /// The index of each face in `faces`, which only [`Self::intern`] adds to.
    face_indices: std::collections::HashMap<Face, FaceIndex>,
    /// Interned Word 2010 linear gradient text fills referenced by [`DrawnTextFill::Gradient`].
    text_gradients: Vec<f_office_drawingml::gradient::LinearGradient>,
    /// Interned inline character borders (`w:rPr/w:bdr`) referenced by [`Face::border_spec`].
    run_borders: Vec<crate::props::Border>,
    /// What the shaper drew in another way than the runs ask, for the warnings of the
    /// layout. A fork starts with none, and the layout that uses it gives them back to the
    /// shaper that it forked from ([`Self::add_notes`]). A cell, since the measures of ink
    /// that note a failure are asked through a shared shaper ([`Self::font_ink`]).
    notes: std::cell::RefCell<FontNotes>,
    /// For a glyph of a font, the lowest code point of the Arabic blocks that the font maps
    /// to it, if any ([`Self::written_char`]).
    written_chars: std::collections::HashMap<(FontId, u32), Option<char>>,
    /// The fonts used so far that are the target's own faces: their device widths come from
    /// their instructions.
    own_faces: std::collections::HashSet<FontId>,
    /// What the shaper applies to every run.
    settings: ShaperSettings,
    /// Whether the text that the shaper measures is a list label ([`Self::measure_label`]).
    label: bool,
    /// Whether the shaper is measuring ordinary lines, autofit table cell content, or a stacked
    /// warichu row.
    measure_pass: MeasurePass,
    /// Whether the document's default run properties name an East Asian font or East Asian theme
    /// slot in `w:eastAsia` / `w:eastAsiaTheme` ([`Self::names_east_asian_default`]).
    east_asian_default: bool,
    /// Whether the document uses the East Asian font that its default run properties name: a run
    /// of a story takes it, or the font table's entry for it gives it no character set or one
    /// other than the Western `00` ([`Self::set_east_asian_default_in_use`]); true until the
    /// layout of a body finds otherwise.
    east_asian_default_in_use: bool,
    /// The curly quotation marks that have a blank half in the paragraph that the shaper
    /// measures ([`Self::set_blank_quotes`]).
    blank_quotes: BlankQuotes,
    /// Sticky East Asian fallback family from the immediately preceding glyph in the current
    /// paragraph (paired with the primary East Asian face it fell back from), so consecutive
    /// glyphs missing from the primary face stay in that fallback font until a non-fallback glyph
    /// or line break resets it.
    sticky_ea_fallback: Option<(FaceIndex, &'static str)>,
    /// Sticky block-substitute face from the immediately preceding glyph missing from its primary
    /// face (`(primary_face, substitute_face)`), reused for consecutive missing glyphs that it
    /// covers before consulting the block table again.
    sticky_block_substitute: Option<(FaceIndex, FaceIndex)>,
    /// Memoized [`Self::find_noted`] lookups keyed by `(asked_family, style, script)`.
    found_faces: std::collections::HashMap<FindKey, FoundFace>,
}

/// Whether the shaper is measuring ordinary lines or table cell content (`min`/`max`) for
/// autofit column sizing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MeasurePass {
    #[default]
    Line,
    TableAutofit,
    WarichuRow,
}

/// Owned, lifetime-free shaper state preserved across incremental layout steps.
pub(crate) struct ShaperState {
    faces: Vec<Face>,
    face_indices: std::collections::HashMap<Face, FaceIndex>,
    text_gradients: Vec<f_office_drawingml::gradient::LinearGradient>,
    run_borders: Vec<crate::props::Border>,
    notes: FontNotes,
    written_chars: std::collections::HashMap<(FontId, u32), Option<char>>,
    own_faces: std::collections::HashSet<FontId>,
    settings: ShaperSettings,
    label: bool,
    measure_pass: MeasurePass,
    east_asian_default: bool,
    east_asian_default_in_use: bool,
}

/// Updates whether the nearest strong bidi character seen so far is left-to-right (`L`).
fn update_strong_ltr(ch: char, ltr: &mut bool) {
    match unicode_bidi::bidi_class(ch) {
        unicode_bidi::BidiClass::L => *ltr = true,
        unicode_bidi::BidiClass::R | unicode_bidi::BidiClass::AL => *ltr = false,
        _ => {}
    }
}

impl<'a> Shaper<'a> {
    /// Detaches the shaper's owned caches and font notes from its borrowed font/theme tables.
    pub(crate) fn into_state(self) -> ShaperState {
        ShaperState {
            faces: self.faces,
            face_indices: self.face_indices,
            text_gradients: self.text_gradients,
            run_borders: self.run_borders,
            notes: self.notes.into_inner(),
            written_chars: self.written_chars,
            own_faces: self.own_faces,
            settings: self.settings,
            label: self.label,
            measure_pass: self.measure_pass,
            east_asian_default: self.east_asian_default,
            east_asian_default_in_use: self.east_asian_default_in_use,
        }
    }

    /// Rehydrates a shaper from previously detached [`ShaperState`].
    #[must_use]
    pub(crate) fn from_state(
        fonts: &'a dyn Fonts,
        theme: &'a Theme,
        table: &'a FontTable,
        state: ShaperState,
    ) -> Self {
        Self {
            fonts,
            theme,
            theme_override: None,
            table,
            faces: state.faces,
            face_indices: state.face_indices,
            text_gradients: state.text_gradients,
            run_borders: state.run_borders,
            notes: std::cell::RefCell::new(state.notes),
            written_chars: state.written_chars,
            own_faces: state.own_faces,
            settings: state.settings,
            label: state.label,
            measure_pass: state.measure_pass,
            east_asian_default: state.east_asian_default,
            east_asian_default_in_use: state.east_asian_default_in_use,
            blank_quotes: BlankQuotes::EastAsian,
            sticky_ea_fallback: None,
            sticky_block_substitute: None,
            found_faces: std::collections::HashMap::new(),
        }
    }

    /// Collects the `(asked, tried, style)` font needs for a run with `props` and optional
    /// `text` without laying out lines: the faces of the run's fonts that the caller lacks, and
    /// the faces that the layout's measure of `text` looks for and the caller lacks.
    pub(crate) fn collect_run_needs(
        &self,
        props: &RunProps,
        text: &str,
        out: &mut Vec<ScannedNeed>,
    ) {
        self.collect_needs(props, (text, false), out);
    }

    /// Collects the font needs of the text of a list label with `props`, as
    /// [`Self::measure_label`] measures it: with the substitute faces of labels.
    pub(crate) fn collect_label_needs(
        &self,
        props: &RunProps,
        text: &str,
        out: &mut Vec<ScannedNeed>,
    ) {
        self.collect_needs(props, (text, true), out);
    }

    /// The needs of [`Self::collect_run_needs`] of `text`, of a list label where `label` says
    /// so.
    fn collect_needs(
        &self,
        props: &RunProps,
        (text, label): (&str, bool),
        out: &mut Vec<ScannedNeed>,
    ) {
        let mut push = |need: Option<ScannedNeed>| {
            if let Some(need) = need {
                push_need(out, need);
            }
        };
        push(self.need_for_slot(font_slot(props, true), props, Script::Latin));
        let mut saw_other = false;
        let mut saw_ea = false;
        let mut saw_complex = false;
        for ch in text.chars() {
            if ch.is_ascii() {
                continue;
            }
            if takes_east_asian_face(ch, None) {
                saw_ea = true;
            } else if complex_script(ch) {
                saw_complex = true;
            } else {
                saw_other = true;
            }
        }
        if saw_other || props.font_hansi.is_some() {
            push(self.need_for_slot(font_slot(props, false), props, Script::Latin));
        }
        if saw_ea || props.font_east_asia.is_some() {
            let ea = props.east_asian();
            push(self.need_for_slot(font_slot(&ea, true), &ea, Script::EastAsian));
        }
        if saw_complex || props.font_cs.is_some() || props.rtl.unwrap_or(false) {
            let cs = props.complex_script();
            push(self.need_for_slot(font_slot(&cs, true), &cs, Script::Complex));
        }
        self.push_complex_others_needs(props, (text, label), out);
        self.push_layout_needs(props, (text, label), out);
        self.push_split_needs(props, text, out);
    }

    /// Adds to `out` the need of the face of the other characters of the complex script text
    /// `text` of a run with `props`, those that are not letters of a complex script, where the
    /// run's complex script face stands in for its font, which the caller lacks, and the target
    /// draws them in another face ([`Self::complex_others_face`]); `label` says whether the
    /// text is a list label's.
    fn push_complex_others_needs(
        &self,
        props: &RunProps,
        (text, label): (&str, bool),
        out: &mut Vec<ScannedNeed>,
    ) {
        if !props.uses_complex_formatting() || text.chars().all(complex_script) {
            return;
        }
        let complex = props.complex_script();
        let standing = self
            .find(font_slot(&complex, true), &complex, Script::Complex)
            .is_some_and(|(_, origin)| origin != FaceOrigin::Own);
        if !standing || self.settings.missing_complex_others(|| Some(())).is_none() {
            return;
        }
        let family = self.complex_others_family(&complex, label);
        let others = others_props(complex, &family);
        if let Some(need) =
            self.need_for_slot(font_slot(&others, true), &others, Script::ComplexOthers)
        {
            push_need(out, need);
        }
    }

    /// Adds to `out` the needs of the fonts that the characters of `text` take when a run
    /// with `props` splits by the character set of its suffixed font name, which the scan with
    /// the caller's fonts can tell ([`Self::splits`]): each class's font in the run's style.
    fn push_split_needs(&self, props: &RunProps, text: &str, out: &mut Vec<ScannedNeed>) {
        if props.hidden.unwrap_or(false) || !self.splits(props) {
            return;
        }
        for class in SplitClass::ALL {
            if class.in_text(text) {
                let other = class.props(props);
                let need = self.need_for_slot(font_slot(&other, false), &other, Script::Latin);
                if let Some(need) = need {
                    push_need(out, need);
                }
            }
        }
    }

    /// Adds to `out` the faces that the layout of `text` in a run with `props` looks for and
    /// the caller lacks, by the notes of a fork of this shaper that chooses the faces of the
    /// text as the layout's measure does ([`Self::choose_faces`]): the faces of the fonts of the
    /// text whose characters it leaves out, and the faces of which it finds none, or none of
    /// the style that it asks for, such as the faces in which it looks for a character that the
    /// face of its slot lacks. `label` says whether the text is a list label's, which takes the
    /// substitute faces of labels.
    fn push_layout_needs(
        &self,
        props: &RunProps,
        (text, label): (&str, bool),
        out: &mut Vec<ScannedNeed>,
    ) {
        if text.is_empty() {
            return;
        }
        let mut fork = self.fork();
        fork.label = label;
        fork.choose_faces(props, text);
        let notes = fork.take_notes();
        for ((asked, tried), styles) in [notes.not_drawn, notes.faceless, notes.unstyled]
            .into_iter()
            .flatten()
        {
            for style in styles {
                push_need(out, (asked.clone(), tried.clone(), style));
            }
        }
    }

    /// Collects the `(asked, tried, style)` font needs for the target's math font using the
    /// same [`Self::math_font_props`] path that layout uses for equations.
    pub(crate) fn collect_math_needs(&self, props: &RunProps, out: &mut Vec<ScannedNeed>) {
        let math_props = Self::math_font_props(props);
        self.collect_run_needs(&math_props, "x", out);
    }

    /// Makes a shaper that applies `settings` to every run.
    #[must_use]
    pub fn new(
        fonts: &'a dyn Fonts,
        theme: &'a Theme,
        table: &'a FontTable,
        settings: &ShaperSettings,
    ) -> Self {
        Self {
            fonts,
            theme,
            theme_override: None,
            table,
            faces: Vec::new(),
            face_indices: std::collections::HashMap::new(),
            text_gradients: Vec::new(),
            run_borders: Vec::new(),
            notes: std::cell::RefCell::default(),
            written_chars: std::collections::HashMap::new(),
            own_faces: std::collections::HashSet::new(),
            settings: *settings,
            label: false,
            measure_pass: MeasurePass::Line,
            east_asian_default: false,
            east_asian_default_in_use: true,
            blank_quotes: BlankQuotes::EastAsian,
            sticky_ea_fallback: None,
            sticky_block_substitute: None,
            found_faces: std::collections::HashMap::new(),
        }
    }

    /// Sets whether the shaper is measuring table cell content for autofit sizing, returning the
    /// previous state so nested table measurements restore cleanly.
    pub(crate) fn set_measuring_table(&mut self, value: bool) -> bool {
        let next = if value {
            MeasurePass::TableAutofit
        } else {
            MeasurePass::Line
        };
        std::mem::replace(&mut self.measure_pass, next) == MeasurePass::TableAutofit
    }

    fn keeps_arabic_neutral(&self, ch: char, complex: bool, east_asia: Option<bool>) -> bool {
        let measuring_table = self.measure_pass == MeasurePass::TableAutofit;
        self.settings
            .keeps_arabic_neutral(ch, complex, east_asia, measuring_table)
    }

    /// Clears the sticky East Asian and block-substitute fallback fonts (at paragraph boundaries
    /// or non-text pieces).
    pub(crate) fn reset_sticky_ea_fallback(&mut self) {
        self.sticky_ea_fallback = None;
        self.sticky_block_substitute = None;
    }

    /// Records whether the document's default run properties name an East Asian font or theme slot
    /// in their East Asian slot ([`Self::names_east_asian_default`]).
    pub(crate) fn with_east_asian_default(mut self, defaults: &RunProps) -> Self {
        self.east_asian_default = self.names_east_asian_default(defaults);
        self
    }

    /// Records whether the document uses the East Asian font that its default run properties
    /// name, which a fork of the shaper keeps.
    pub(crate) const fn set_east_asian_default_in_use(&mut self, in_use: bool) {
        self.east_asian_default_in_use = in_use;
    }

    /// Whether the document uses the East Asian font that its default run properties name
    /// ([`Self::set_east_asian_default_in_use`]).
    pub(crate) const fn east_asian_default_in_use(&self) -> bool {
        self.east_asian_default_in_use
    }

    /// Sets the East Asian default-run flag directly (used by unit tests).
    #[cfg(test)]
    pub(crate) const fn set_east_asian_default(&mut self, value: bool) {
        self.east_asian_default = value;
    }

    /// The largest height above the baseline and the largest depth below it, in pixels and with
    /// the signs that the font stores, that the `VDMX` table of the font of the face `face`
    /// gives at `pels` pixels per em, when it has a group for square pixels that lists `pels`.
    pub(crate) fn pixel_heights(&self, face: FaceIndex, pels: u16) -> Option<(i16, i16)> {
        let face = self.faces().get(face)?;
        self.fonts.device_heights(face.font, pels)
    }

    /// The height above the baseline and the depth below it, both positive and in whole
    /// pixels, of the face `face` at `pels` pixels per em: its `VDMX` heights there
    /// ([`Self::pixel_heights`]), or else its win top and descent at that size, each rounded to
    /// the nearest pixel. `None` for an unknown face.
    pub(crate) fn whole_pixel_heights(&self, face: FaceIndex, pels: u16) -> Option<(i64, i64)> {
        let metrics = self.faces().get(face)?.metrics;
        let em = i64::from(metrics.units_per_em.max(1));
        let rounded = |font_units: u16| {
            f_office_units::div_round(i64::from(font_units) * i64::from(pels), em)
        };
        Some(self.pixel_heights(face, pels).map_or_else(
            || (rounded(metrics.script_top), rounded(metrics.descent)),
            |(y_max, y_min)| (i64::from(y_max), -i64::from(y_min)),
        ))
    }

    /// The face `face`'s height above the baseline and depth below it in whole pixels at `pels`
    /// pixels per em ([`Self::whole_pixel_heights`]), with its external leading in whole pixels
    /// above: what its `hhea` line holds beyond its win line, its line top above its win top,
    /// at that size, rounded to the nearest pixel. `None` for an unknown face.
    pub(crate) fn leaded_pixel_heights(&self, face: FaceIndex, pels: u16) -> Option<(i64, i64)> {
        let (height, depth) = self.whole_pixel_heights(face, pels)?;
        if self.settings.no_leading == crate::styles::CompatFlag::On {
            return Some((height, depth));
        }
        let metrics = self.faces().get(face)?.metrics;
        let leading = f_office_units::div_round(
            i64::from(metrics.line_top.saturating_sub(metrics.script_top)) * i64::from(pels),
            i64::from(metrics.units_per_em.max(1)),
        );
        Some((height + leading, depth))
    }

    /// The target's device width of the glyph `glyph` of the face `face` at `per_em` device
    /// dots per em, in dots, with the glyph's advance at the size `size` in half-EMUs: for the
    /// target's own face, the width that the face's instructions give in the interpreter's
    /// device-width mode. Nothing for another face, so
    /// that it steps by the advance rounded, and nothing in a kerned run that steps without
    /// device widths.
    pub(crate) fn device_width(
        &self,
        face: FaceIndex,
        ch: char,
        glyph: u32,
        (size, per_em): (i64, i64),
    ) -> Option<(i64, i64)> {
        let face = self.faces().get(face)?;
        self.settings
            .kerned_device_width(self.kerned_run(face), ch, Some(()))?;
        let width = self.own_device_width(face, glyph, per_em)?;
        let units = i64::from(self.fonts.advance(face.font, glyph)?);
        let em = i64::from(face.metrics.units_per_em.max(1));
        Some((width, f_office_units::div_round(units * size, em)))
    }

    /// The target's device width of a tab leader's glyph `glyph` of the face `face` at
    /// `per_em` device dots per em, in dots: the width that the face's instructions give, as
    /// for text, whether or not the leader's run kerns. Nothing for a face that is not the
    /// target's own, whose leader steps by its advance rounded.
    pub(crate) fn leader_width(&self, face: FaceIndex, glyph: u32, per_em: i64) -> Option<i64> {
        self.own_device_width(self.faces().get(face)?, glyph, per_em)
    }

    /// The device width of `glyph` of the target's own face `face` at `per_em` device dots per
    /// em, in dots; nothing for another face.
    fn own_device_width(&self, face: &Face, glyph: u32, per_em: i64) -> Option<i64> {
        if !self.own_faces.contains(&face.font) {
            return None;
        }
        let ppem = u16::try_from(per_em).ok()?;
        Some(i64::from(self.fonts.device_width(face.font, glyph, ppem)?))
    }

    /// The advance that a glyph's font gives it at its face's size, in half-EMUs, which the
    /// shaper takes away from a mark: nothing for a glyph whose font gives none.
    pub(crate) fn own_advance(&self, glyph: &Glyph) -> Option<Length> {
        let face = self.faces().get(glyph.face)?;
        let units = i64::from(self.fonts.advance(face.font, glyph.id)?);
        let em = i64::from(face.metrics.units_per_em.max(1));
        let scaled = f_office_units::div_round(units * face.size.units(), em);
        Some(Length::from_units(scaled))
    }

    /// The scaled font-unit advance for `units` under `ScaledSteps::NominalSum` (`w:w`), using
    /// the design-em average-width ratio `floor(xAvgCharWidth * w / 100) / xAvgCharWidth`.
    fn design_scaled_units(&self, face: &Face, units: i64) -> Option<i64> {
        let (n_des, avg) = self
            .settings
            .average_width_scale(face.scale, i64::from(face.metrics.average_width))?;
        Some(f_office_units::div_round(units * n_des, avg))
    }

    /// The device width in dots of a character-scaled (`w:w`) glyph under
    /// `ScaledSteps::NominalSum`, scaling its unscaled device width by the drawn-size average
    /// width ratio `floor(A * w / 100) / A`. Returns `None` outside scaled runs or when the
    /// ratio is degenerate.
    pub(crate) fn scaled_device_width(
        &self,
        glyph: &Glyph,
        (size, per_em): (i64, i64),
        without_bias: bool,
    ) -> Option<i64> {
        if glyph.ch == ' '
            && matches!(
                glyph.space,
                SpaceKind::Balanced | SpaceKind::BalancedStretch | SpaceKind::BalancedShrink
            )
        {
            return None;
        }
        let face = self.faces().get(glyph.face)?;
        let avg = i64::from(face.metrics.average_width);
        let em = i64::from(face.metrics.units_per_em.max(1));
        let (design_scaled, _) = self.settings.average_width_scale(face.scale, avg)?;
        let device_avg = f_office_units::div_round(avg * per_em, em);
        let (device_scaled, device_avg) =
            self.settings.average_width_scale(face.scale, device_avg)?;
        let width_glyph = self.width_glyph(glyph);
        let unscaled_dots = if !without_bias
            && self
                .settings
                .kerned_device_width(self.kerned_run(face), glyph.ch, Some(()))
                .is_some()
            && let Some(w) = self.own_device_width(face, width_glyph, per_em)
        {
            w
        } else {
            let base_units = i64::from(self.fonts.advance(face.font, width_glyph)?);
            let kern_units = if glyph.kerning == Length::ZERO || size <= 0 {
                0
            } else {
                f_office_units::div_round_i128(
                    i128::from(glyph.kerning.units()) * i128::from(em) * i128::from(avg),
                    i128::from(size) * i128::from(design_scaled),
                )
                .try_into()
                .unwrap_or(0)
            };
            f_office_units::div_round((base_units + kern_units) * per_em, em)
        };
        Some(
            f_office_units::binary::Binary32::nearest(
                i128::from(device_scaled),
                i128::from(device_avg),
            )
            .times(unscaled_dots)
            .whole(false),
        )
    }

    /// What rounding takes from a glyph's own advance at its face's size, as a numerator over a
    /// denominator in half-EMUs: the exact advance that the edge check counts (the font's
    /// advance in font units at the size, as [`ShaperSettings::counted_advance`] counts it)
    /// less the advance rounded to whole half-EMUs that the glyph keeps. Nothing for a later
    /// part of a ligature, which has no advance, or for a glyph whose font gives none.
    /// Kerning, character spacing and a synthetic bold add to the kept advance in whole
    /// half-EMUs and take nothing here.
    pub(crate) fn advance_rounding(&self, glyph: &Glyph) -> Option<(i64, i64)> {
        let (advance, kept) = self.exact_own_advance(glyph)?;
        let (exact, per) = self.settings.counted_advance(advance);
        Some((exact - per * kept, per))
    }

    /// What line breaking counts beside the advance of `glyph` for its own advance
    /// ([`Glyph::fit_rounding`]), as the target's line fit counts it
    /// ([`ShaperSettings::fit_rounding`]). When `em_1000` is true (under
    /// `w:useWord97LineBreakRules` below compatibility mode 15 with a non-default East Asian
    /// font), the glyph's advance rounds to whole thousandths of an em, half up, before
    /// cutting to whole 4,096ths of a point.
    fn fit_rounding(&self, glyph: &Glyph, em_1000: bool) -> i64 {
        self.settings
            .fit_rounding(|| self.fit_own_advance(glyph, em_1000))
    }

    /// The own advance of `glyph` at its face's size, the font's advance in font units at the
    /// size, as a numerator over the face's units per em in half-EMUs, and that advance rounded
    /// to whole half-EMUs, which the glyph keeps. Nothing for a later part of a ligature, which
    /// has no advance, or for a glyph whose font gives none.
    fn exact_own_advance(&self, glyph: &Glyph) -> Option<((i64, i64), i64)> {
        self.fit_own_advance(glyph, false)
    }

    /// The own advance of `glyph` for line-fit counting (with `em_1000` rounding font units to
    /// whole thousandths of an em, half up) alongside the exact advance rounded to whole
    /// half-EMUs that the glyph keeps.
    fn fit_own_advance(&self, glyph: &Glyph, em_1000: bool) -> Option<((i64, i64), i64)> {
        let face = self.faces().get(glyph.face).filter(|_| !glyph.part)?;
        let units = i64::from(self.fonts.advance(face.font, self.width_glyph(glyph))?);
        let units = self.design_scaled_units(face, units).unwrap_or(units);
        let em = i64::from(face.metrics.units_per_em.max(1));
        let size = face.size.units();
        let kept = f_office_units::div_round(units * size, em);
        let counted = if em_1000 {
            let thousandths_per_em = f_office_units::scale::THOUSANDTHS;
            let thousandths = f_office_units::div_round(units * thousandths_per_em, em);
            (thousandths * size, thousandths_per_em)
        } else {
            (units * size, em)
        };
        Some((counted, kept))
    }

    /// Whether `props` uses Word 97's 1,000-unit em advance rounding for line fitting under
    /// `<w:useWord97LineBreakRules/>` below compatibility mode 15: the option is active and
    /// the run's East Asian font resolves to a family other than Word's default
    /// `Times New Roman` (for `minorEastAsia`/`majorEastAsia` theme slots, only when resolved
    /// through an East Asian script rather than the unnamed theme fallback).
    fn uses_word97_em_fit(&self, props: &RunProps) -> bool {
        if self.settings.use_word97_line_break_rules != crate::styles::CompatFlag::On {
            return false;
        }
        let Some(slot) = props.font_east_asia.as_deref() else {
            return false;
        };
        let family = match slot {
            FontRef::MinorEastAsia | FontRef::MajorEastAsia => self
                .settings
                .east_asian_script
                .or_else(|| props.east_asian_script())
                .and_then(|script| self.theme().family_for(slot, Some(script))),
            _ => self.asked_family(Some(slot), props),
        };
        family.is_some_and(|name| !LAST_RESORT.is(name))
    }

    /// The pair kerning in the advance of `glyph` that the device steps in whole dots on its
    /// own, as character spacing, in a kerned run that steps so
    /// (`KernedDeviceWidths::OwnWithKerningOnItsOwn` after `KernedDeviceWidths::in_run`); zero
    /// elsewhere.
    pub(crate) fn kerning_on_its_own(&self, glyph: &Glyph) -> Length {
        let kerned = self
            .faces()
            .get(glyph.face)
            .and_then(|face| self.kerned_run(face));
        self.settings
            .kerning_on_its_own(kerned, glyph.ch, glyph.kerning)
    }

    /// Whether the device steps a glyph for `ch` of the face `face` by its exact distance
    /// rounded without the bias: the glyphs of a kerned run that so steps
    /// (`KernedDeviceWidths::Nearest` after `KernedDeviceWidths::in_run`).
    pub(crate) fn steps_without_bias(&self, face: FaceIndex, ch: char) -> bool {
        let kerned = self
            .faces()
            .get(face)
            .and_then(|face| self.kerned_run(face));
        self.settings.steps_without_bias(kerned, ch)
    }

    /// The kerning source of the face `face` of a run that steps as a kerned run and whether it
    /// steps as a face that stands in for the run's font, which decide how its glyphs step
    /// ([`ShaperSettings::kerned_device_width`]). Nothing for a run that steps as one without
    /// kerning ([`ShaperSettings::kerned_steps_of`]).
    fn kerned_run(&self, face: &Face) -> Option<(f_office_fonts::KerningSource, bool)> {
        self.settings
            .kerned_steps_of(face.kerned, face.ligatures, face.standing.font)
            .map(|(stands_in, open_type)| {
                let source = if open_type {
                    f_office_fonts::KerningSource::Gpos
                } else {
                    self.fonts.kerning_source(face.font)
                };
                (source, stands_in)
            })
    }

    /// What the automatic space after a glyph of `face` gives to a line that would end there.
    pub(crate) fn auto_space_at_end(&self, face: FaceIndex) -> AutoSpaceAtEnd {
        let kerned_by_gpos = self.faces().get(face).is_some_and(|face| {
            face.kerned
                && self.fonts.kerning_source(face.font) == f_office_fonts::KerningSource::Gpos
        });
        if kerned_by_gpos {
            AutoSpaceAtEnd::GivesNothing
        } else {
            AutoSpaceAtEnd::Shrinks
        }
    }

    /// Whether `face` takes its pair kerning from the legacy `kern` table rather than `GPOS`.
    pub(crate) fn legacy_kerning_face(&self, face: FaceIndex) -> bool {
        self.faces().get(face).is_some_and(|face| {
            self.fonts.kerning_source(face.font) == f_office_fonts::KerningSource::KernTable
        })
    }

    /// Whether the spaces next to East Asian text advance half an em.
    #[must_use]
    pub fn balances_spaces(&self) -> bool {
        self.settings.space_balance == SpaceBalance::HalfEm
    }

    /// Gives a space next to East Asian text half an em of its face as its advance. The space
    /// keeps its own width for the PDF writer, as a kerned glyph does.
    pub fn balance_space(&self, glyph: &mut Glyph) {
        self.balance_space_width(glyph, false, false);
    }

    /// The face's `OS/2` `xAvgCharWidth` scaled to its drawn size, or `None` when the face is
    /// missing or carries no positive `average_width`.
    pub(crate) fn scaled_average_width(&self, face: FaceIndex) -> Option<Length> {
        let face = self.faces().get(face)?;
        if face.metrics.average_width <= 0 {
            return None;
        }
        let em = i64::from(face.metrics.units_per_em.max(1));
        Some(Length::from_units(f_office_units::div_round(
            i64::from(face.metrics.average_width) * face.size.units(),
            em,
        )))
    }

    /// Scales `length` by `face.scale` (`w:w`), using `average_width_scale` under
    /// `ScaledSteps::NominalSum` and `percent / 100` otherwise.
    pub(crate) fn scale_length_for_face(&self, face: &Face, length: Length) -> Length {
        let Some(percent) = face
            .scale
            .filter(|&p| p > 0 && p != f_office_units::scale::PERCENT)
        else {
            return length;
        };
        if let Some((n_des, avg)) = self
            .settings
            .average_width_scale(Some(percent), i64::from(face.metrics.average_width))
        {
            return Length::from_units(f_office_units::div_round(length.units() * n_des, avg));
        }
        (length * percent).div_toward_zero(f_office_units::scale::PERCENT)
    }

    /// Gives a balanced space either half an em (when `use_average_width` is false, or the face
    /// uses the East Asian balance unit) or the face's scaled `OS/2` `xAvgCharWidth`, scaled by
    /// `w:w` (`face.scale`), plus its run's character spacing (twice the spacing when
    /// `w:balanceSingleByteDoubleByteWidth` is set). The space keeps its own width for the PDF
    /// writer, as a kerned glyph does. Under `DeviceAdvance::ExtrasOnTheirOwn`, an unspaced run
    /// records the balance widening in `glyph.auto_space` so the device steps the space's native
    /// device width and the balance extra separately in whole dots. The line fit counts the
    /// balanced width as the space's own advance and the spacing of each cell as [`look::spread`]
    /// counts it ([`Glyph::fit_rounding`]). When `use_average_width` is true, marks the space
    /// [`SpaceKind::Balanced`] if balancing widened it (`target > unspaced`) or `mark_unwidened`
    /// is true.
    pub(crate) fn balance_space_width(
        &self,
        glyph: &mut Glyph,
        use_average_width: bool,
        mark_unwidened: bool,
    ) {
        let Some(face) = self.faces().get(glyph.face) else {
            return;
        };
        let raw_target =
            if use_average_width && face.balance_width == face::BalanceWidth::AverageWidth {
                self.scaled_average_width(glyph.face)
                    .unwrap_or_else(|| face.size.div_toward_zero(2))
            } else {
                face.size.div_toward_zero(2)
            };
        let target = self.scale_length_for_face(face, raw_target);
        let unspaced = if glyph.run_spacing == Length::ZERO {
            glyph.advance
        } else {
            self.scale_length_for_face(
                face,
                face.scale(i64::from(self.advance_units(face.font, glyph.ch, glyph.id))),
            )
        };
        let widened = target > unspaced;
        let (final_advance, spacing_rounding) = if glyph.run_spacing == Length::ZERO {
            glyph.auto_space += face
                .scale
                .is_none_or(|p| p == f_office_units::scale::PERCENT)
                .then(|| self.settings.spacing_on_its_own(target - glyph.advance))
                .flatten()
                .unwrap_or(Length::ZERO);
            (target, 0)
        } else {
            let cells =
                if self.settings.full_width_spacing == crate::styles::FullWidthSpacing::Twice {
                    2
                } else {
                    1
                };
            let delta = (glyph.run_spacing * cells).max(-target);
            glyph.spacing = Length::ZERO;
            let counted = if delta == glyph.run_spacing * cells {
                self.settings.spacing_fit_rounding(glyph.run_spacing, cells)
            } else {
                0
            };
            (target + delta, counted)
        };
        self.kern_glyph(glyph, final_advance - glyph.advance);
        let own = target.units();
        glyph.fit_rounding =
            self.settings.fit_rounding(|| Some(((own, 1), own))) + spacing_rounding;
        if use_average_width && glyph.space == SpaceKind::Free {
            glyph.space = if widened || mark_unwidened {
                SpaceKind::Balanced
            } else {
                SpaceKind::BalancedStretch
            };
        }
        glyph.counted = self.bold_counted_length(glyph);
    }

    /// Whether the font of `chosen`, an East Asian font, gives some hiragana (`U+3041`..=`U+3093`)
    /// an advance other than its em: the faces that draw kana at their own widths, such as
    /// `MS PGothic`, `MS PMincho`, `BIZ UDPGothic` and `UD Digi Kyokasho NK-R`, against the faces
    /// whose kana all fill the em, such as `MS Gothic`, `Yu Gothic` or `UD Digi Kyokasho NP-R`.
    fn draws_proportional_kana(&self, chosen: &ChosenFace) -> bool {
        let em = chosen.metrics.units_per_em;
        chosen.metrics.east_asian
            && em > 0
            && ('\u{3041}'..='\u{3093}').any(|ch| {
                self.fonts
                    .glyph(chosen.font, ch)
                    .and_then(|id| self.fonts.advance(chosen.font, id))
                    .is_some_and(|advance| advance != em)
            })
    }

    /// Whether a character grid gives `glyph` half of its pitch, and character spacing
    /// (`w:spacing`) under `w:balanceSingleByteDoubleByteWidth` takes it once and not twice, in a
    /// face that draws its kana at their own widths (`Face::proportional_kana`), whatever the
    /// glyph's own advance: true for
    /// the kana letters (hiragana `U+3041`..=`U+3096`, katakana `U+30A1`..=`U+30FA`, the
    /// prolonged sound mark `U+30FC`), the ideographic space, comma and full stop
    /// (`U+3000`..=`U+3002`), and every character outside [`CharacterClass::FullWidthCell`] such
    /// as the reference mark, geometric shapes and the horizontal bar; the ideographs, the
    /// full-width forms (`U+FF01`..=`U+FF5E`) and the corner and lenticular brackets keep the
    /// whole pitch.
    pub(crate) fn kana_grid_half(&self, glyph: &Glyph) -> bool {
        self.faces()
            .get(glyph.face)
            .is_some_and(|face| face.proportional_kana)
            && (matches!(
                glyph.ch,
                '\u{3000}'..='\u{3002}' | '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}' | '\u{30FC}'
            ) || !CharacterClass::FullWidthCell.contains(glyph.ch))
    }

    /// Whether `glyph` occupies a full East Asian cell based on its character class and unscaled
    /// font-unit advance: for an ideographic space (`U+3000`), true only when its resolved face is
    /// not synthetically bolded, does not use proportional East Asian punctuation (`「` narrower
    /// than `一`), and gives `U+3000` a full-em advance (`units_per_em`); otherwise true for
    /// [`CharacterClass::FullWidthCell`], and true for non-Latin-1 glyphs routed to the East Asian
    /// font side whose font advance equals one em (`units_per_em`).
    pub(crate) fn is_full_width_cell(&self, glyph: &Glyph) -> bool {
        if glyph.ch == '\u{3000}' {
            return self.faces().get(glyph.face).is_some_and(|face| {
                let em = face.metrics.units_per_em;
                !face.standing.synthetic_bold
                    && em > 0
                    && self.advance_units(face.font, glyph.ch, glyph.id) == em
                    && !self.has_proportional_punctuation(face.font)
            });
        }
        if CharacterClass::FullWidthCell.contains(glyph.ch) {
            return true;
        }
        glyph.ch > '\u{00FF}'
            && glyph.side == FontSide::EastAsian
            && self.faces().get(glyph.face).is_some_and(|face| {
                let em = face.metrics.units_per_em;
                em > 0 && self.advance_units(face.font, glyph.ch, glyph.id) == em
            })
    }

    /// Under pre-mode-15 `w:useFELayout` without `w:balanceSingleByteDoubleByteWidth`, marks
    /// native half-em East Asian font spaces in balanced positions as [`SpaceKind::BalancedShrink`]
    /// so they share positive full-width gap spread while still shrinking on overfull lines and
    /// during line breaking.
    pub(crate) fn balance_native_east_asian_space(&self, glyph: &mut Glyph) {
        let Some(face) = self.faces().get(glyph.face) else {
            return;
        };
        if !face.metrics.east_asian {
            return;
        }
        let half_em = face.size.div_toward_zero(2);
        if glyph.advance >= half_em && glyph.space == SpaceKind::Free {
            glyph.space = SpaceKind::BalancedShrink;
        }
    }

    /// Whether the target draws the `w14:shadow`, `w14:glow`, `w14:reflection`, and legacy
    /// WordprocessingML text effects (`w:shadow`, `w:outline`, `w:emboss`, `w:imprint`) of a run
    /// with `props`, so that the run shows no unsupported warning for the drawn effects.
    pub(crate) fn draws_text_effects(&self, props: &RunProps) -> (bool, bool, bool, bool) {
        let effects = self.settings.drawn_text_effects(
            props,
            outline(props, color(props), &self.settings).map(|o| o.outline),
            Length::ZERO,
            (Length::ZERO, Length::ZERO, Length::ZERO),
        );
        (
            effects.w14_shadow,
            effects.glow.is_some(),
            effects.reflection.is_some(),
            effects.legacy,
        )
    }

    /// Every face used so far, at the face indices that glyphs and the pieces of lines name.
    #[must_use]
    pub fn faces(&self) -> Faces<'_> {
        Faces(&self.faces)
    }

    /// Makes another shaper with the same fonts and settings, no faces and no notes yet.
    #[must_use]
    pub fn fork(&self) -> Self {
        let mut forked = Self::new(self.fonts, self.theme, self.table, &self.settings);
        forked.theme_override.clone_from(&self.theme_override);
        forked.east_asian_default = self.east_asian_default;
        forked.east_asian_default_in_use = self.east_asian_default_in_use;
        forked.measure_pass = self.measure_pass;
        forked
    }

    /// Takes the fonts that this shaper drew in another way than the runs ask, for the warnings
    /// of the layout, and leaves it none.
    pub fn take_notes(&mut self) -> FontNotes {
        std::mem::take(self.notes.get_mut())
    }

    /// Adds the notes of a fork of this shaper, as when the layout of a story ends.
    pub fn add_notes(&mut self, notes: FontNotes) {
        self.notes.get_mut().add(notes);
    }

    /// The width in whole thousandths of an em that the target's PDF writer writes for a glyph
    /// of a face, where it differs from the text object's rounding of the glyph's own advance
    /// ([`crate::grid::TextObject::push_at`]). With `HintedAdvanceAt1000` the writer counts the
    /// width from the glyph's advance in font units: the bi-level advance at 1000 pixels per
    /// em, one pixel to the thousandth, or for a face that F-Office cannot hint the advance
    /// times 1000 over the units per em, a half rounded up. The text object rounds the advance
    /// kept at the size in whole half-EMUs, which can take the half of a width that ends in
    /// exactly half a thousandth, such as an odd advance in an em of 2,000 units, so the glyph takes the writer's width where it differs from that rounding or
    /// from the plain rounding in font units. `None` leaves the text object's rounding of the
    /// glyph's placed advance, which holds what a synthetic bold, a character scale or East
    /// Asian spacing adds to it: with `RoundsAdvance`, where the writer's width is that
    /// rounding, and for a glyph that the font gives no advance.
    fn written_width(&self, face: &Face, glyph: u32) -> Option<u16> {
        self.settings.written_width(|| {
            let thousandths = f_office_units::scale::THOUSANDTHS;
            let units = i64::from(self.fonts.advance(face.font, glyph)?);
            let em = i64::from(face.metrics.units_per_em.max(1));
            let linear = f_office_units::div_round(units * thousandths, em);
            let ppem = u16::try_from(thousandths).ok()?;
            let width = self
                .fonts
                .bi_level_advance(face.font, glyph, ppem)
                .map_or(linear, i64::from);
            let size = face.size.units();
            let kept = (size > 0)
                .then(|| f_office_units::div_round(face.scale(units).units() * thousandths, size));
            Some((linear, width, kept))
        })
    }

    /// The advance of a glyph of a font in font units.
    #[must_use]
    pub fn font_advance(&self, font: FontId, glyph: u32) -> Option<u16> {
        self.fonts.advance(font, glyph)
    }

    /// The lowest and the highest point of a glyph's ink, at the size of its face and from
    /// the face's baseline, up positive, within the room limit of its face
    /// ([`RoomLimit`]); none for a glyph without ink or without an outline, or with no
    /// ink within that limit.
    #[must_use]
    pub fn ink(&self, glyph: &Glyph) -> Option<(Length, Length)> {
        self.measured_ink(glyph, |face, (low, high)| {
            (face.scale(low), face.scale(high))
        })
    }

    /// The lowest and the highest point of a glyph's ink as the bar of a bar structure over or
    /// under it measures it, from the face's baseline, up positive, within the room limit of
    /// its face: in the whole dots of the glyph's box where the target's `BarStructureDots`
    /// gives one, and else as [`Self::ink`] gives it.
    #[must_use]
    pub fn bar_ink(&self, glyph: &Glyph) -> Option<(Length, Length)> {
        self.measured_ink(glyph, |face, (low, high)| {
            let em = i64::from(face.metrics.units_per_em.max(1));
            self.settings
                .bar_glyph_box(face.size, (low, high), em)
                .unwrap_or_else(|| (face.scale(low), face.scale(high)))
        })
    }

    /// The lowest and the highest point of a glyph's ink from the face's baseline, up positive,
    /// within the room limit of its face, each on the nearest dot of its exact place at the
    /// face's size, from the ink in font units, as the device places a radical's root sign in
    /// whole dots from the ink of its element.
    #[must_use]
    pub fn ink_dots(&self, glyph: &Glyph) -> Option<(Length, Length)> {
        self.glyph_ink_dots(glyph.face, glyph.id)
    }

    /// As [`Self::ink_dots`], looked up directly by resolved [`FaceIndex`] and glyph ID.
    #[must_use]
    pub(crate) fn glyph_ink_dots(
        &self,
        face_index: FaceIndex,
        id: u32,
    ) -> Option<(Length, Length)> {
        let face = self.faces().get(face_index)?;
        let (low, high) = self.font_ink(face.font, id)?;
        let em = i128::from(face.metrics.units_per_em.max(1));
        let size = i128::from(face.size.units());
        let dot = self.settings.dot;
        let at = |units: i64| {
            dot.count_exact(size * i128::from(units), em)
                .map_or_else(|| face.scale(units), |dots| dot.dots(dots))
        };
        face.math
            .room_limit
            .of((at(i64::from(low)), at(i64::from(high))))
    }

    /// The ink of `glyph` as `measure` takes it from its face and the ink's lowest and highest
    /// point in font units, within the room limit of its face; none for a glyph without ink or
    /// without an outline, or with no ink within that limit.
    fn measured_ink(
        &self,
        glyph: &Glyph,
        measure: impl Fn(&Face, (i64, i64)) -> (Length, Length),
    ) -> Option<(Length, Length)> {
        let face = self.faces().get(glyph.face)?;
        let (low, high) = self.font_ink(face.font, glyph.id)?;
        face.math
            .room_limit
            .of(measure(face, (i64::from(low), i64::from(high))))
    }

    /// The face `face` whose room ends where `limit` ends it as well, as for a run of a phantom
    /// that keeps no room above or below its baseline.
    pub fn limited(&mut self, face: FaceIndex, limit: RoomLimit) -> FaceIndex {
        let Some(mut limited) = self.faces().get(face).copied() else {
            return face;
        };
        limited.math.room_limit = limited.math.room_limit.and(limit);
        self.intern(&limited)
    }

    /// The lowest and the highest point of the ink of the glyph `glyph` of the font `font`, in
    /// font units from the baseline, up positive; none for a glyph without ink. Ink that the
    /// caller cannot measure counts as none, and the shaper notes the font and the cause for
    /// the layout's warning.
    fn font_ink(&self, font: FontId, glyph: u32) -> Option<(i32, i32)> {
        self.fonts.ink(font, glyph).unwrap_or_else(|cause| {
            self.notes
                .borrow_mut()
                .ink_not_measured
                .insert((font, cause));
            None
        })
    }

    /// The face `face` with its baseline raised by `by`, or lowered when `by` is negative, as
    /// a part of a fraction moves away from its bar: a face that takes its line raised or
    /// lowered with its text moves its line as well, and a face with the room of its ink, such
    /// as a row of a matrix in a script that rises, moves that room with its ink.
    pub fn moved(&mut self, face: FaceIndex, by: Length) -> FaceIndex {
        self.moved_exactly(face, (by, Length::ZERO))
    }

    /// The face `face` moved as [`Self::moved`] moves it by `by`, with its shift rest grown by
    /// `rest`: a part whose exact place moves by more or less than its drawn place.
    pub fn moved_exactly(&mut self, face: FaceIndex, (by, rest): (Length, Length)) -> FaceIndex {
        self.moved_with_lift(face, (by, rest), |lift| lift)
    }

    /// How much the drawn lift of each run of a part changes when a gap rule moves the part by
    /// `by` away from its base or its bar, whose drawn lift is `reference`, where `main` is the
    /// face of the part's own row: what the target gives that row's lift
    /// (`ShaperSettings::lift_after_gap_move`) less its lift.
    #[must_use]
    pub fn gap_lift_change(&self, main: FaceIndex, by: Length, reference: Length) -> Length {
        self.faces().get(main).map_or(Length::ZERO, |face| {
            let lift = face.math.drawn_lift;
            self.settings.lift_after_gap_move(lift, by, reference) - lift
        })
    }

    /// The face `face` moved as [`Self::moved_exactly`] moves it, by a gap rule, with its drawn
    /// lift changed by `change` ([`Self::gap_lift_change`]); a run at a place of its own is then
    /// carried ([`face::MathPlace::carried`]).
    pub fn moved_by_gap(
        &mut self,
        face: FaceIndex,
        (by, rest): (Length, Length),
        change: Length,
    ) -> FaceIndex {
        let Some(moved) = self.faces().get(face).copied() else {
            return face;
        };
        let mut moved = Self::moved_face(moved, (by, rest), |lift| lift + change);
        moved.math.place = moved.math.place.carried();
        self.intern(&moved)
    }

    /// The face `face` moved by `by` with its shift rest grown by `rest` and its drawn lift as
    /// `lift` gives it from the face's own.
    fn moved_with_lift(
        &mut self,
        face: FaceIndex,
        (by, rest): (Length, Length),
        lift: impl Fn(Length) -> Length,
    ) -> FaceIndex {
        let Some(moved) = self.faces().get(face).copied() else {
            return face;
        };
        let moved = Self::moved_face(moved, (by, rest), lift);
        self.intern(&moved)
    }

    /// `face` moved by `by` with its shift rest grown by `rest` and its drawn lift as `lift`
    /// gives it from the face's own.
    fn moved_face(
        mut face: Face,
        (by, rest): (Length, Length),
        lift: impl Fn(Length) -> Length,
    ) -> Face {
        face.rise += by;
        face.math.shift_rest += rest;
        face.math.drawn_lift = lift(face.math.drawn_lift);
        if face.math.in_fraction || matches!(face.math.room, MathRoom::Ink { .. }) {
            face.raised += by;
        }
        face
    }

    /// The face `face` raised by `by`, or lowered when it is negative, as [`Self::moved`] moves
    /// it, as a part of a skewed fraction moves: in a font with a `MATH` table the line gives it
    /// the room of its ink as drawn, at its rise with a script's rise in it, with the font's
    /// `MathLeading` at the face's size above it, and not the room of its font's lines; in
    /// another font the room of its lines moves with it.
    pub fn lifted(&mut self, face: FaceIndex, by: Length) -> FaceIndex {
        let leading = self.own_size_leading(face).unwrap_or(Length::ZERO);
        self.lifted_with_leading(face, by, leading)
    }

    /// As [`Self::lifted`], but with `leading` as the room above the lifted ink, such as the
    /// equation's `MathLeading` at the enclosing size rather than the script's size, as a row
    /// of a matrix or a limit moves; a font without a `MATH` table leaves `leading` out.
    pub fn lifted_with_leading(
        &mut self,
        face: FaceIndex,
        by: Length,
        leading: Length,
    ) -> FaceIndex {
        let Some(mut moved) = self.faces().get(face).copied() else {
            return face;
        };
        moved.rise += by;
        moved.raised += by;
        if self.fonts.math_limits(moved.font).is_some() {
            moved.raised = moved.rise;
            moved.math.room = MathRoom::Ink { leading };
        }
        self.intern(&moved)
    }

    /// The shaper's layout settings.
    #[must_use]
    pub(crate) const fn settings(&self) -> ShaperSettings {
        self.settings
    }

    /// The face `face` with horizontal character scale `percent` (`w:fitText` compression).
    pub(crate) fn scaled_face(&mut self, face: FaceIndex, percent: Option<i64>) -> FaceIndex {
        let Some(mut scaled) = self.faces().get(face).copied() else {
            return face;
        };
        scaled.scale = percent;
        self.intern(&scaled)
    }

    /// Records the glyph's unscaled font width in `glyph.written` before horizontal scaling or
    /// fitted character spacing modifies its advance.
    pub(crate) fn record_own_width(&self, glyph: &mut Glyph) {
        self.keep_own_width(glyph);
    }

    /// Applies `w:w`-style horizontal advance scaling (`percent` in 1..100) to a single glyph
    /// whose `glyph.face` already carries `scale = Some(percent)`.
    pub(crate) fn scale_single_glyph(&self, glyph: &mut Glyph, percent: i64) {
        self.scale_glyphs(std::slice::from_mut(glyph), Some(percent));
    }

    /// The active theme: the current chart's theme override when one is installed, else the
    /// document's theme.
    #[must_use]
    pub fn theme(&self) -> &Theme {
        self.theme_override.as_deref().unwrap_or(self.theme)
    }

    /// Replaces the active theme override and returns the previous one.
    pub(crate) fn replace_theme_override(
        &mut self,
        override_theme: Option<Box<Theme>>,
    ) -> Option<Box<Theme>> {
        std::mem::replace(&mut self.theme_override, override_theme)
    }

    /// The interned linear gradient text fill at `index`, if any.
    pub(crate) fn text_gradient(
        &self,
        index: usize,
    ) -> Option<&f_office_drawingml::gradient::LinearGradient> {
        self.text_gradients.get(index)
    }

    /// Whether any face shaped so far carries an interned inline character border.
    pub(crate) fn has_run_borders(&self) -> bool {
        !self.run_borders.is_empty()
    }

    /// The interned inline character border (`w:rPr/w:bdr`) at `index`, if any.
    pub(crate) fn run_border(&self, index: RunBorderIndex) -> Option<crate::props::Border> {
        self.run_borders.get(index.slot()).copied()
    }

    /// Interns `border` and returns its deduplicated [`RunBorderIndex`].
    fn intern_run_border(&mut self, border: crate::props::Border) -> Option<RunBorderIndex> {
        if let Some(slot) = self.run_borders.iter().position(|b| *b == border) {
            return RunBorderIndex::from_slot(slot);
        }
        let slot = self.run_borders.len();
        let index = RunBorderIndex::from_slot(slot)?;
        self.run_borders.push(border);
        Some(index)
    }

    /// Resolves `props.text_fill` against the document theme into `(color, text_fill)`.
    fn resolve_text_fill(&mut self, props: &RunProps) -> (f_office_paint::Rgb, DrawnTextFill) {
        match props.text_fill.as_ref() {
            Some(crate::props::TextFill::None) => (color(props), DrawnTextFill::None),
            Some(crate::props::TextFill::Solid(draw_color)) => {
                match draw_color.resolve(&self.theme().shapes.colors) {
                    Some((rgb, opacity)) if opacity == f_office_paint::Opacity::FULL => {
                        (rgb, DrawnTextFill::Solid)
                    }
                    Some((rgb, opacity)) if opacity.share() == 0 => (rgb, DrawnTextFill::None),
                    Some((rgb, opacity)) => (rgb, DrawnTextFill::Translucent(opacity)),
                    None => (color(props), DrawnTextFill::Solid),
                }
            }
            Some(crate::props::TextFill::Gradient(gradient)) => {
                let id = self.intern_text_gradient(gradient);
                (color(props), DrawnTextFill::Gradient(id))
            }
            None => (color(props), DrawnTextFill::Solid),
        }
    }

    /// Interns `gradient` and returns its index in [`Self::text_gradients`].
    fn intern_text_gradient(
        &mut self,
        gradient: &f_office_drawingml::gradient::LinearGradient,
    ) -> usize {
        if let Some(index) = self
            .text_gradients
            .iter()
            .position(|existing| existing == gradient)
        {
            return index;
        }
        let index = self.text_gradients.len();
        self.text_gradients.push(gradient.clone());
        index
    }

    /// The font services of the layout.
    pub(crate) fn fonts(&self) -> &'a dyn Fonts {
        self.fonts
    }

    /// Returns the face for ASCII or for other Latin characters of a run.
    pub fn face(&mut self, props: &RunProps, ascii: bool) -> Option<FaceIndex> {
        self.face_at(props, ascii, false, Script::Latin)
    }

    /// Returns the face for the complex script characters of a run: its complex script font,
    /// size, bold and italic, as every character of a run with complex formatting takes them.
    /// Where the target's quirk says so, an italic run takes the upright face of its weight
    /// instead ([`Self::upright_for_language`]).
    pub fn complex_face(&mut self, props: &RunProps) -> Option<FaceIndex> {
        self.complex_face_at(props, false)
    }

    /// Returns the complex-script face of a run, at 4/5 of its size when `small` is set.
    fn complex_face_at(&mut self, props: &RunProps, small: bool) -> Option<FaceIndex> {
        let complex = props.complex_script();
        let face = self.face_at(&complex, true, small, Script::Complex)?;
        let settings = self.settings;
        if complex.italic == Some(true)
            && complex.math != Some(true)
            && let Some(upright) =
                settings.complex_upright(|| self.upright_for_language(&complex, face))
        {
            return Some(self.slanted(upright));
        }
        Some(face)
    }

    /// The face of the other characters of the complex script text of a run whose complex script
    /// face is `letters`, those that are not letters of a complex script, where that face stands
    /// in for the run's complex script font, which is missing; `None` where they keep the
    /// letters' face for both their drawing and the line's fit. They take the face of the
    /// missing font's Latin text, its font table alternate, the font of an East Asian character
    /// set that its entry names or the fallback of a missing font, with the target's substitute
    /// of the family first, and with three exceptions ([`OthersFamily`]); where they keep the
    /// letters' face by the third, the line's fit counts them in that face of the Latin text.
    fn complex_others_face(
        &mut self,
        props: &RunProps,
        letters: FaceIndex,
        small: bool,
    ) -> Option<OthersFace> {
        if !self.faces().get(letters).is_some_and(|f| f.standing.font) {
            return None;
        }
        let complex = props.complex_script();
        let family = self.complex_others_family(&complex, self.label);
        let others = others_props(complex, &family);
        let face = self.face_at(&others, true, small, Script::ComplexOthers)?;
        let font = |face: FaceIndex| self.faces().get(face).map(|f| f.font);
        (font(face) != font(letters)).then_some(if family == OthersFamily::Letters {
            OthersFace::Fitted(face)
        } else {
            OthersFace::Drawn(face)
        })
    }

    /// Gives each glyph of `glyphs`, the glyphs of a run whose faces are `faces`, that is an other
    /// character of its complex script text and keeps the letters' face where the line's fit
    /// counts it in another face ([`OthersFace::Fitted`]), that face ([`Glyph::fit_face`]) and
    /// the difference of its advance in that face and in its own ([`Glyph::fit_difference`]).
    /// `all_complex` says whether every character of the run takes the complex script slot.
    fn count_fit_differences(&self, faces: &RunFaces, all_complex: bool, glyphs: &mut [Glyph]) {
        for (others, letters) in [
            (faces.complex_others, faces.complex),
            (faces.small_complex_others, faces.small_complex),
        ] {
            let (Some(OthersFace::Fitted(fitted)), Some(letters)) = (others, letters) else {
                continue;
            };
            for glyph in glyphs.iter_mut().filter(|g| {
                !g.part
                    && g.face == letters
                    && !complex_script(g.ch)
                    && face_slot(g.ch, false, (all_complex, faces.hinted)).is_complex()
            }) {
                glyph.fit_face = Some(fitted);
                if let (Some(fit), Some(own)) =
                    (self.glyph(fitted, glyph.ch), self.glyph(letters, glyph.ch))
                {
                    glyph.fit_difference = fit.advance - own.advance;
                }
            }
        }
    }

    /// The family of the other characters of the complex script text of a run whose complex
    /// script properties are `complex`, and whose font is missing; `label` says whether the run
    /// is a list label's.
    fn complex_others_family(&self, complex: &RunProps, label: bool) -> OthersFamily {
        let Some(name) = self.asked_family(font_slot(complex, true), complex) else {
            return OthersFamily::Latin;
        };
        let family = FamilyName::new(name);
        if family.as_str().encode_utf16().count() > crate::params::LONGEST_READ_FONT_NAME {
            let themed = self.theme().latin.minor.is_some();
            let unread = || (FontEntry::Absent, None, None, None);
            OthersFamily::Named(self.settings.missing_font_fallback(themed, &family, unread))
        } else if label && self.table.names_no_latin_code_page(&family) {
            OthersFamily::Named(LAST_RESORT)
        } else if complex
            .bidi_code_page_bit()
            .is_some_and(|bit| self.table.names_code_page(&family, bit))
        {
            OthersFamily::Letters
        } else {
            OthersFamily::Latin
        }
    }

    /// The face `face` as an upright face that stands in for an italic one, which the target
    /// slants as it slants the face of a family without an italic face.
    fn slanted(&mut self, face: FaceIndex) -> FaceIndex {
        let Some(&upright) = self.faces().get(face) else {
            return face;
        };
        self.intern(&Face {
            standing: Standing {
                synthetic_italic: true,
                ..upright.standing
            },
            ..upright
        })
    }

    /// The upright face of the same family and weight as `italic`, the italic complex script
    /// face of a run whose complex script properties are `complex`: when `italic` holds
    /// letters of a complex script but not the alef of the script of the run's bidi language
    /// (Arabic when the run and the document defaults name none), and the upright face holds
    /// it. Otherwise `None`, and the run keeps its italic face.
    fn upright_for_language(&mut self, complex: &RunProps, italic: FaceIndex) -> Option<FaceIndex> {
        let letter = if complex.hebrew_language() {
            HEBREW_ALEF
        } else {
            ARABIC_ALEF
        };
        let complex_letters =
            self.has_glyph(italic, HEBREW_ALEF) || self.has_glyph(italic, ARABIC_ALEF);
        if !complex_letters || self.has_glyph(italic, letter) {
            return None;
        }
        let upright = RunProps {
            italic: Some(false),
            ..complex.clone()
        };
        let face = self.face_at(&upright, true, false, Script::Complex)?;
        let family = |shaper: &Self, face: FaceIndex| {
            let font = shaper.faces().get(face)?.font;
            shaper.fonts.family_name(font)
        };
        (self.has_glyph(face, letter) && family(self, face) == family(self, italic)).then_some(face)
    }

    /// Notes the face that [`Self::find`] chose for a run: either a native match, a stand-in, or
    /// a missing-font fallback, and a face without the style that the run asks for, which
    /// draws its text with a synthetic bold or italic. Text that asks for no family gives no
    /// note of its match.
    fn note_face(
        &mut self,
        slot: Option<&FontRef>,
        (props, script): (&RunProps, Script),
        (chosen, origin): (&ChosenFace, FaceOrigin),
    ) {
        if chosen.synthetic_bold || chosen.synthetic_italic {
            let unstyled = self.asked_and_tried(slot, props, script);
            let style = self.slot_style(slot, props);
            note_style(&mut self.notes.get_mut().unstyled, unstyled, style);
        }
        let Some(family) = self.asked_family(slot, props) else {
            return;
        };
        let family = family.to_owned();
        let notes = self.notes.get_mut();
        match origin {
            FaceOrigin::Own if !chosen.stands_in => {
                notes.matched.insert((family, chosen.font));
            }
            FaceOrigin::Fallback => {
                notes
                    .substituted
                    .insert((family, chosen.font), FontResolution::Fallback);
            }
            FaceOrigin::Own | FaceOrigin::StandIn => {
                notes
                    .substituted
                    .entry((family, chosen.font))
                    .or_insert(FontResolution::StandIn);
            }
        }
    }

    /// Returns a face of a run for text of `script`, at 4/5 of its size for small capitals.
    fn face_at(
        &mut self,
        props: &RunProps,
        ascii: bool,
        small: bool,
        script: Script,
    ) -> Option<FaceIndex> {
        let slot = font_slot(props, ascii);
        let found = self.find_noted(slot, props, script)?;
        Some(self.face_of_chosen(props, (ascii, small), script, found))
    }

    /// Returns the single-line height rule for `font`, specialized for its pitch.
    fn single_line_for(&self, font: FontId) -> SingleLine {
        self.settings
            .single_line()
            .for_pitch(self.fonts.fixed_pitch(font))
    }

    /// Returns the face of a run for text of `script` with the caller's face `chosen`, which
    /// came from `origin`, at 4/5 of its size for small capitals.
    fn face_line_size(
        props: &RunProps,
        (size, rise, in_fraction, small): (Length, Length, bool, bool),
    ) -> (Length, Length, Length) {
        let raised = props.ruby_raise.or(props.position).unwrap_or(Length::ZERO);
        let (line_size, raised) = if in_fraction {
            (size, rise)
        } else {
            (full_size(props), raised)
        };
        let size = if small {
            small_caps_size(size, props.small_caps_form.unwrap_or_default())
        } else {
            size
        };
        (size, line_size, raised)
    }

    fn face_of_chosen(
        &mut self,
        props: &RunProps,
        (ascii, small): (bool, bool),
        script: Script,
        (mut chosen, origin): (ChosenFace, FaceOrigin),
    ) -> FaceIndex {
        let slot = font_slot(props, ascii);
        self.note_face(slot, (props, script), (&chosen, origin));
        // A font made for East Asian text gives the lines of its East Asian and Latin text
        // more room, and not those of its complex script text.
        if script == Script::Complex {
            chosen.metrics.east_asian = false;
        }
        let font = chosen.font;
        let (math_font, math_em) = self.math_metrics_for(slot, props, &mut chosen);
        let heights = |pels| self.fonts.device_heights(font, pels);
        let dot = self.settings.dot;
        let room = self.settings.single_line().east_asian_room(&chosen.metrics);
        let no_leading = self.settings.no_leading;
        let how = self.settings.script_move(
            || superscript_cap(props, &chosen.metrics),
            || Edges {
                metrics: &chosen.metrics,
                dot,
                heights: &heights,
                room,
                no_leading,
            },
        );
        // A part of a fraction takes its line at its own size, raised or lowered with its text.
        let (size, rise, in_fraction, (shift_rest, drawn_lift)) =
            if let Some(script) = props.math_script {
                self.math_script_steps(props, script, (math_font, math_em))
            } else {
                let scale = self
                    .settings
                    .script_scale(|| ScriptScale::of_face(&chosen.metrics, props.vertical));
                let (size, rise) = size_and_rise(props, how, scale);
                (size, rise, false, (Length::ZERO, Length::ZERO))
            };
        let (size, line_size, raised) =
            Self::face_line_size(props, (size, rise, in_fraction, small));
        let balance_width = self.face_balance_width(&chosen.metrics, props);
        let balance_bold_upm = self.face_balance_bold_upm(&chosen, balance_width, props);
        let mut face = Face {
            font: chosen.font,
            metrics: chosen.metrics,
            size,
            line_size,
            single_line: self.single_line_for(chosen.font),
            color: f_office_paint::Rgb::BLACK,
            lines: self.settings.run_lines(
                (props.underline, props.strike),
                props.changed.unwrap_or(false),
            ),
            background: background(props, &self.settings),
            background_pattern: None,
            background_source: face::BackgroundSource::Shading,
            rise,
            raised,
            ruby_guide: face::RubyGuide::of_run(
                props.ruby_raise.is_some(),
                self.measure_pass == MeasurePass::WarichuRow,
            ),
            math: face::MathFace {
                shift_rest,
                drawn_lift,
                ..self.math_face(props, in_fraction, math_font, math_em)
            },
            outline: None,
            outline_path_fill: None,
            text_fill: DrawnTextFill::Solid,
            effect: props.effect.unwrap_or(false),
            shadow_room: ShadowRoom::default(),
            shadow: None,
            glow: None,
            reflection: None,
            relief: None,
            kerned: kerned(props),
            east_asian_script: props
                .east_asian_script()
                .or(self.settings.east_asian_script),
            ligatures: self.open_type_steps(props),
            scale: props.scale,
            border: face::RunBorder::None,
            border_room: Length::ZERO,
            border_spec: None,
            balance_width,
            proportional_kana: self.draws_proportional_kana(&chosen),
            balance_bold_upm,
            math_symbol: (props.math == Some(true))
                .then(|| self.symbol_font(props))
                .flatten(),
            color_emoji: face::ColorEmojiMode::Color,
            emphasis: None,
            standing: Standing {
                synthetic_bold: chosen.synthetic_bold,
                synthetic_italic: chosen.synthetic_italic,
                font: origin != FaceOrigin::Own,
            },
        };
        face.emphasis = self.resolve_emphasis(props, &face);
        self.apply_face_effects(&mut face, props);
        self.intern(&face)
    }

    /// Resolves `<w:em>` (`props.emphasis`) into the mark font, glyph, size, offset geometry, and
    /// line-expansion side that the target uses for `(mark, east_asian_language)`.
    fn resolve_emphasis(&self, props: &RunProps, face: &Face) -> Option<face::DrawnEmphasis> {
        use crate::props::VerticalAlign;
        let mark = props.emphasis?;
        let (family, ch, style, expands_below) = self
            .settings
            .emphasis_mark(mark, props.east_asian_language)?;
        let chosen = self
            .fonts
            .face(&f_office_fonts::FamilyName::new(family), false, false);
        let (font, mark_metrics) =
            chosen.map_or((face.font, face.metrics), |c| (c.font, c.metrics));
        let glyph = self.fonts.glyph(font, ch)?;
        let size = if matches!(
            props.vertical,
            Some(VerticalAlign::Superscript | VerticalAlign::Subscript)
        ) && props.math != Some(true)
        {
            let scale = self
                .settings
                .script_scale(|| ScriptScale::of_face(&mark_metrics, props.vertical));
            scale.size(full_size(props))
        } else {
            face.size
        };
        Some(face::DrawnEmphasis {
            font,
            glyph,
            ch,
            size,
            style,
            expands_below,
        })
    }

    /// Resolves and interns the inline character border state of `props` for a [`Face`].
    fn face_run_border(&mut self, props: &RunProps) -> (RunBorder, Length, Option<RunBorderIndex>) {
        let active = if props.is_bordered().unwrap_or(false) {
            RunBorder::Active
        } else {
            RunBorder::None
        };
        let room = props.border_room_length().unwrap_or(Length::ZERO);
        let spec = props
            .border
            .as_deref()
            .and_then(|spec| spec.border)
            .and_then(|border| self.intern_run_border(border));
        (active, room, spec)
    }

    /// Resolves and writes color, text fill, outline, shadow room, and drawn text effects onto
    /// `face`.
    fn apply_face_effects(&mut self, face: &mut Face, props: &RunProps) {
        let line_metrics = (face.ascent(), face.descent(), face.line_size);
        let (color, mut text_fill) = self.resolve_text_fill(props);
        let resolved_outline = outline(props, color, &self.settings);
        let mut drawn_outline = resolved_outline.map(|o| o.outline);
        let outline_path_fill = resolved_outline.and_then(|o| o.path_fill);
        let effects =
            self.settings
                .drawn_text_effects(props, drawn_outline, face.size, line_metrics);
        if effects.legacy_outline {
            drawn_outline = Some(f_office_paint::Outline {
                width: crate::params::LEGACY_TEXT_OUTLINE_WIDTH,
                color,
                join: f_office_paint::Join::Round,
            });
            if props.text_fill.is_none() {
                text_fill = if effects.shadow.is_some() {
                    DrawnTextFill::White
                } else {
                    DrawnTextFill::None
                };
            }
        }
        face.color = color;
        let has_highlight = props.highlight.and_then(Highlight::color).is_some();
        face.background_source = if has_highlight {
            face::BackgroundSource::Highlight
        } else {
            face::BackgroundSource::Shading
        };
        face.background_pattern = (!has_highlight).then_some(props.shading_pattern).flatten();
        let (border, border_room, border_spec) = self.face_run_border(props);
        face.border = border;
        // Character borders inside an equation (`m:oMath`) do not expand line ascent/descent.
        face.border_room = if props.math.is_some() {
            Length::ZERO
        } else {
            border_room
        };
        face.border_spec = border_spec;
        face.lines.under_color = props.underline_color.and_then(crate::props::Color::rgb);
        face.text_fill = text_fill;
        face.outline = drawn_outline;
        face.outline_path_fill = outline_path_fill;
        face.color_emoji = if matches!(props.color, None | Some(crate::props::Color::Auto))
            && face.text_fill == DrawnTextFill::Solid
            && face.outline.is_none()
        {
            face::ColorEmojiMode::Color
        } else {
            face::ColorEmojiMode::Monochrome
        };
        face.shadow_room = self.settings.shadow_room(
            (
                props.shadow,
                props.glow,
                props.reflection.as_deref().copied(),
            ),
            line_metrics,
        );
        face.shadow = effects.shadow;
        face.glow = effects.glow;
        face.reflection = effects.reflection;
        face.relief = effects.relief;
    }

    /// Whether `slot` on `props` resolves to the default math font (`Cambria Math`) or has no
    /// named family.
    fn is_math_font_slot(&self, slot: Option<&FontRef>, props: &RunProps) -> bool {
        self.asked_family(slot, props)
            .map(FamilyName::new)
            .is_none_or(|f| f.is(crate::math::MATH_FONT))
    }

    /// A copy of `props` asking for the upright regular math font (`Cambria Math`).
    fn math_font_props(props: &RunProps) -> RunProps {
        let font = FontRef::Name(crate::math::MATH_FONT.to_owned());
        let mut plain = props.clone();
        plain.font_ascii = Some(font.clone());
        plain.font_hansi = Some(font);
        plain.bold = Some(false);
        plain.italic = Some(false);
        plain
    }

    /// The `FontId` and em of the math font for `props`, replacing the vertical line-height
    /// fields of `chosen.metrics` with the math font's when a math run draws in another font.
    fn math_metrics_for(
        &self,
        slot: Option<&FontRef>,
        props: &RunProps,
        chosen: &mut ChosenFace,
    ) -> (FontId, i64) {
        if props.math == Some(true)
            && !self.is_math_font_slot(slot, props)
            && let Some((math_font, math_metrics)) = self.math_font_base(props)
        {
            apply_math_line_metrics(&mut chosen.metrics, math_metrics);
            return (math_font, i64::from(math_metrics.units_per_em.max(1)));
        }
        (chosen.font, i64::from(chosen.metrics.units_per_em.max(1)))
    }

    /// The `FontId` and metrics of the upright math font for `props`, when available.
    fn math_font_base(&self, props: &RunProps) -> Option<(FontId, FaceMetrics)> {
        let plain = Self::math_font_props(props);
        self.find(plain.font_ascii.as_ref(), &plain, Script::Latin)
            .map(|(chosen, _)| (chosen.font, chosen.metrics))
    }

    /// The faces that a run's text takes: for ASCII and other characters, the same at the
    /// size of small capitals, for complex script characters, for East Asian characters, and
    /// for the digits of a run with `w:rtl`. Complex script characters, and every character
    /// of a right-to-left or complex script run, take the complex script font, size, bold and
    /// italic; the digits of a run with `w:rtl` take the ASCII font with the complex script
    /// size, bold and italic, unless the run's bidi language is Hebrew.
    fn faces_of(&mut self, props: &RunProps, text: &str, small_caps: bool) -> RunFaces {
        let small = |shaper: &mut Self, ascii| {
            small_caps
                .then(|| shaper.face_at(props, ascii, true, Script::Latin))
                .flatten()
        };
        let complex = props.uses_complex_formatting();
        let hinted = self.hinted_set(props);
        let east_asian = text.chars().any(|ch| takes_east_asian_face(ch, hinted));
        let math_fallback = (props.math == Some(true)
            && (!self.is_math_font_slot(font_slot(props, true), props)
                || !self.is_math_font_slot(font_slot(props, false), props)))
        .then(|| self.face(&Self::math_font_props(props), true))
        .flatten();
        let complex_face = complex.then(|| self.complex_face(props)).flatten();
        let small_complex_face = (small_caps && complex)
            .then(|| self.complex_face_at(props, true))
            .flatten();
        let has_non_complex = text.chars().any(|ch| !complex_script(ch));
        let complex_others = complex_face
            .filter(|_| has_non_complex)
            .and_then(|letters| {
                let settings = self.settings;
                settings.missing_complex_others(|| self.complex_others_face(props, letters, false))
            });
        let small_complex_others =
            small_complex_face
                .filter(|_| has_non_complex)
                .and_then(|letters| {
                    let settings = self.settings;
                    settings
                        .missing_complex_others(|| self.complex_others_face(props, letters, true))
                });
        let east_asian_props = east_asian.then(|| props.east_asian());
        RunFaces {
            ascii: self.face(props, true),
            other: self.face(props, false),
            small_ascii: small(self, true),
            small_other: small(self, false),
            complex: complex_face,
            small_complex: small_complex_face,
            complex_others,
            small_complex_others,
            east_asian: east_asian_props
                .as_ref()
                .and_then(|ea| self.face_at(ea, true, false, Script::EastAsian)),
            small_east_asian: small_caps
                .then_some(east_asian_props.as_ref())
                .flatten()
                .and_then(|ea| self.face_at(ea, true, true, Script::EastAsian)),
            rtl_digits: props
                .has_digit_face()
                .then(|| self.face(&props.complex_digits(), true))
                .flatten(),
            split: self.split_faces(props, text),
            hinted,
            math_fallback,
            not_drawn: std::cell::RefCell::default(),
        }
    }

    /// The faces of the characters of a run's text that leave its face when the run splits by
    /// the character set of its suffixed font name, or `None` when it does
    /// not split. A run splits on a target where the family of a suffixed font name stands for
    /// it, when its font for characters outside ASCII is such a name that the caller lacks,
    /// whose font table entry names the suffix's character set and no alternate, and whose
    /// family the caller has. Each class's font comes in the run's style.
    fn split_faces(&mut self, props: &RunProps, text: &str) -> Option<SplitFaces> {
        if !text.chars().any(|ch| SplitClass::of(ch).is_some()) || !self.splits(props) {
            return None;
        }
        let mut face = |class: SplitClass| {
            if !class.in_text(text) {
                return None;
            }
            self.face_at(&class.props(props), false, false, Script::Latin)
        };
        Some(SplitFaces {
            letter: face(SplitClass::Letter),
            punctuation: face(SplitClass::Punctuation),
            symbol: face(SplitClass::Symbol),
        })
    }

    /// Whether a run with `props` splits by the character set of its suffixed font name: on a
    /// target where the family of a suffixed font name stands for it, when its font for
    /// characters outside ASCII is such a name that the caller lacks, whose font table entry
    /// names the suffix's character set and no alternate, and whose family the caller has.
    fn splits(&self, props: &RunProps) -> bool {
        let Some(written) = self.asked_family(font_slot(props, false), props) else {
            return false;
        };
        let Some((base, set)) = self.settings.suffixed_base(written) else {
            return false;
        };
        let name = FamilyName::new(written);
        self.table.suffix_charset(&name) == Some(set)
            && self.table.alternate(&name).is_none()
            && self.fonts.face(&name, false, false).is_none()
            && self
                .fonts
                .substitute(&FamilyName::new(base), false, false)
                .is_some()
    }

    /// Measures the text of a list label into glyphs, as [`Self::measure`] does with the
    /// substitute faces of labels.
    pub fn measure_label(&mut self, props: &RunProps, text: &str, out: &mut Vec<Glyph>) {
        self.reset_sticky_ea_fallback();
        self.label = true;
        self.measure(props, text, out);
        self.label = false;
        self.reset_sticky_ea_fallback();
    }

    /// Measures one row of a stacked two-in-one warichu block, tagging its faces with
    /// [`face::RubyGuide::Warichu`] so line height uses its shifted extents directly without
    /// adding `shift_room` twice.
    pub(crate) fn measure_warichu_row(
        &mut self,
        props: &RunProps,
        text: &str,
        out: &mut Vec<Glyph>,
    ) {
        let prev = self.measure_pass;
        self.measure_pass = MeasurePass::WarichuRow;
        self.measure(props, text, out);
        self.measure_pass = prev;
    }

    /// Measures text into glyphs. Hidden text has no glyphs.
    pub fn measure(&mut self, props: &RunProps, text: &str, out: &mut Vec<Glyph>) {
        self.measure_in(props, (text, ShapeContext::default()), out);
    }

    /// Measures text into glyphs as [`Self::measure`] does, with the characters just around it
    /// that `context` gives, which choose the joining forms of its first and last letters.
    pub(crate) fn measure_in(
        &mut self,
        props: &RunProps,
        text: (&str, ShapeContext<'_>),
        out: &mut Vec<Glyph>,
    ) {
        self.measure_as(props, text, out, Measure::Glyphs, None);
    }

    /// Measures text, with the characters around it that its context gives, into glyphs and
    /// returns, for each character index `0..=chars.len()`, how many glyphs were emitted before
    /// that character. Hidden text returns an empty table.
    pub(crate) fn measure_with_char_offsets(
        &mut self,
        props: &RunProps,
        text: (&str, ShapeContext<'_>),
        out: &mut Vec<Glyph>,
    ) -> Vec<usize> {
        let mut offsets = Vec::new();
        self.measure_as(props, text, out, Measure::Glyphs, Some(&mut offsets));
        offsets
    }

    /// Chooses the faces of the characters of `text` in a run with `props` as [`Self::measure`]
    /// does, with its notes of the faces that it looks for, without measuring the glyphs.
    fn choose_faces(&mut self, props: &RunProps, text: &str) {
        self.measure_as(
            props,
            (text, ShapeContext::default()),
            &mut Vec::new(),
            Measure::Faces,
            None,
        );
    }

    /// Measures text, with the characters around it that its context gives, as `measure` says
    /// into `out`. Hidden text has no glyphs.
    fn measure_as(
        &mut self,
        props: &RunProps,
        (text, context): (&str, ShapeContext<'_>),
        out: &mut Vec<Glyph>,
        measure: Measure,
        offsets: Option<&mut Vec<usize>>,
    ) {
        if props.hidden.unwrap_or(false) {
            return;
        }
        let caps = props.caps.unwrap_or(false);
        let small_caps = !caps && props.small_caps.unwrap_or(false);
        let faces = self.faces_of(props, text, small_caps);
        let all_complex = props.uses_complex_formatting();
        let right_to_left = props.rtl.unwrap_or(false);
        let text = mirrored(text, right_to_left);
        let text = text.as_ref();
        let start = out.len();
        let symbol_font = self.any_symbol_font(props);
        let chars: Vec<char> = text.chars().collect();
        let mut char_offsets = offsets.map(|buf| CharOffsets::new(start, chars.len(), buf));
        let (unit_east_asia, unit_brackets) =
            self.unit_ea_and_brackets(props, right_to_left, &chars);
        // A stretch of characters of a shaped script takes its glyphs from the font's layout
        // tables; every other character takes the glyph of the font's character map. The
        // stretches are in the order of the text and do not overlap, so one walk over them
        // finds the stretch that starts at each character and the end of the one that holds
        // it: each character looks at one stretch only.
        let arabic_face = self.arabic_stretch_face(
            &chars,
            &faces,
            props,
            small_caps || props.math == Some(true) || symbol_font.is_some(),
        );
        let allow_combining = !(caps || small_caps || symbol_font.is_some());
        let east_asia_non_default = self.named_east_asia_non_default(props);
        let stretches = shaped_stretches(&chars, (allow_combining, context.after), |ch| {
            let Some(face) = arabic_face else {
                return false;
            };
            !self.settings.leaves_out(ch, false)
                && self.keeps_arabic_neutral(ch, all_complex, east_asia_non_default)
                && self.char_face(&faces, (ch, false, all_complex, false), props) == Some(face)
                && self.has_glyph(face, ch)
        });
        let mut ahead = stretches.iter().peekable();
        let mut shaped_end = 0;
        let mut last_strong_ltr = false;
        let mut format_characters = FormatCharacters::default();
        for (index, &original) in chars.iter().enumerate() {
            let starts = ahead.next_if(|stretch| {
                count_stretch_look();
                stretch.range.start == index
            });
            if let Some(stretch) = starts {
                self.measure_stretch(
                    (&chars, context),
                    (stretch, measure),
                    &faces,
                    props,
                    (out, &mut format_characters, char_offsets.as_mut()),
                );
                shaped_end = stretch.range.end;
            }
            if index < shaped_end {
                update_strong_ltr(original, &mut last_strong_ltr);
                continue;
            }
            CharOffsets::record_opt(char_offsets.as_mut(), index, out.len());
            if self.push_invisible(
                &faces,
                original,
                props,
                start,
                (out, &mut format_characters),
            ) {
                continue;
            }
            let numeric = numeric_at(&chars, index) && !(right_to_left && last_strong_ltr);
            update_strong_ltr(original, &mut last_strong_ltr);
            let small =
                small_caps && small_in_caps(original, props.small_caps_form.unwrap_or_default());
            let unit_flags = (unit_brackets, unit_east_asia);
            for ch in upper(original, caps || small) {
                self.emit_unshaped_char(
                    &faces,
                    props,
                    (ch, small, all_complex, numeric, right_to_left, unit_flags),
                    (symbol_font, measure, start),
                    out,
                );
            }
        }
        CharOffsets::record_opt(char_offsets.as_mut(), chars.len(), out.len());
        format_characters.mark(out);
        self.count_fit_differences(
            &faces,
            all_complex,
            out.get_mut(start..).unwrap_or_default(),
        );
        format_characters.fit_marks(&faces, all_complex, out, start);
        self.finish_run(
            props,
            out.get_mut(start..).unwrap_or_default(),
            east_asia_non_default,
        );
    }

    /// Emits one unshaped character glyph into `out` when a face covers it.
    fn emit_unshaped_char(
        &mut self,
        faces: &RunFaces,
        props: &RunProps,
        (ch, small, all_complex, numeric, right_to_left, (unit_brackets, unit_east_asia)): (
            char,
            bool,
            bool,
            bool,
            bool,
            (bool, face::UnitEastAsia),
        ),
        (symbol_font, measure, start): (Option<f_office_fonts::SymbolFont>, Measure, usize),
        out: &mut Vec<Glyph>,
    ) {
        let (face, unsticky_ea_face) =
            self.char_face_resolved(faces, (ch, small, all_complex, numeric), props, true);
        let measured = face.filter(|_| measure == Measure::Glyphs || out.len() == start);
        if let Some(mut glyph) = measured.and_then(|f| self.glyph(f, ch)) {
            glyph.unsticky_ea_face = unsticky_ea_face;
            glyph.unit_east_asia = unit_east_asia;
            glyph.sizing = self.line_sizing(faces, (ch, small, all_complex), glyph.face);
            let mapped = self.settings.symbol_text(ch, symbol_font, glyph.id);
            if mapped != ch {
                glyph.symbol_source = Some(ch);
                glyph.ch = mapped;
            }
            if (symbol_font.is_some() || ch == '\u{F020}') && glyph.ch == ' ' {
                glyph.space = SpaceKind::Symbol;
            }
            self.mark_bracket(&mut glyph, right_to_left, unit_brackets);
            out.push(glyph);
        }
    }

    /// Returns the run's non-default East Asian marker and whether its brackets mirror inside
    /// a left-to-right unit.
    fn unit_ea_and_brackets(
        &self,
        props: &RunProps,
        right_to_left: bool,
        chars: &[char],
    ) -> (face::UnitEastAsia, bool) {
        let non_default = !right_to_left && self.has_non_default_east_asia(props);
        let ea = if non_default {
            face::UnitEastAsia::NonDefault
        } else {
            face::UnitEastAsia::Default
        };
        let brackets = !right_to_left && self.mirrors_unit_brackets(props, chars);
        (ea, brackets)
    }

    /// Whether the brackets of the text `chars` of a run without `w:rtl` take a mirrored glyph
    /// where they resolve right to left in a left-to-right unit: when the text holds a bracket
    /// and a right-to-left letter, and the run's East Asian font is Times New Roman, by its name
    /// or because no level of the run's chain names one, so that Word's default font stands.
    /// With any other East Asian font, a missing one too, the brackets keep their own glyphs.
    // quirk: MixedRunNumbers::UnitOrder (src/quirks.rs)
    fn mirrors_unit_brackets(&self, props: &RunProps, chars: &[char]) -> bool {
        chars.iter().any(|&ch| mirror(ch) != ch)
            && chars.iter().any(|&ch| crate::lines::right_to_left(ch))
            && !self.has_non_default_east_asia(props)
    }

    /// Whether the run's East Asian font resolves to a family other than Word's default
    /// (`Times New Roman`), including a theme slot that resolves to another family.
    pub(crate) fn has_non_default_east_asia(&self, props: &RunProps) -> bool {
        self.asked_family(props.font_east_asia.as_deref(), props)
            .is_some_and(|family| !LAST_RESORT.is(family))
    }

    /// Whether a named East Asian font slot on `props` resolves to a family other than Word's
    /// default (`Times New Roman`), or `None` when no level names an East Asian font.
    fn named_east_asia_non_default(&self, props: &RunProps) -> Option<bool> {
        props.font_east_asia.as_deref().map(|slot| {
            self.asked_family(Some(slot), props)
                .is_some_and(|family| !LAST_RESORT.is(family))
        })
    }

    /// Gives a glyph of a run what its bracket asks: in a run with `w:rtl`, whose text is
    /// mirrored already, the character that the target writes for it, and with `unit_brackets`
    /// the mirrored glyph that it takes where it resolves right to left in a left-to-right unit.
    /// Another glyph stays as it is.
    fn mark_bracket(&self, glyph: &mut Glyph, right_to_left: bool, unit_brackets: bool) {
        if right_to_left {
            glyph.ch = self.settings.bracket_text(glyph.ch);
        } else if unit_brackets {
            glyph.unit_mirror = self.unit_mirror(glyph.face, glyph.ch);
        }
    }

    /// Populates `glyph.unit_mirror` for brackets inside explicit `<w:dir>` or `<w:bdo>` spans
    /// so UAX #9 mirroring applies whenever the glyph resolves to an odd (RTL) level.
    pub(crate) fn fill_bidi_bracket_mirror(&self, glyph: &mut Glyph) {
        if glyph.unit_mirror.is_none() {
            glyph.unit_mirror = self.unit_mirror(glyph.face, glyph.ch);
        }
    }

    /// The mirrored glyph of the bracket `ch` in the face `face`, with the character that the
    /// target writes for it; none for a character that is no bracket or that the face lacks.
    fn unit_mirror(&self, face: FaceIndex, ch: char) -> Option<MirroredGlyph> {
        let drawn = mirror(ch);
        if drawn == ch {
            return None;
        }
        let id = self
            .faces()
            .get(face)
            .and_then(|f| self.fonts.glyph(f.font, drawn))?;
        Some(MirroredGlyph {
            id,
            ch: self.settings.bracket_text(drawn),
        })
    }

    /// Marks en spaces (`U+2002`) inside `FORMTEXT` results as visible form blanks so they are
    /// neither stripped at line end nor hung past the right margin.
    fn mark_form_blanks(form_text: Option<bool>, measured: &mut [Glyph]) {
        if form_text != Some(true) {
            return;
        }
        for glyph in measured {
            if glyph.ch == '\u{2002}' {
                glyph.space = SpaceKind::FormBlank;
            }
        }
    }

    /// Holds equation run spaces and sizes operator spaces for math runs.
    fn finish_math_spaces(&self, props: &RunProps, measured: &mut [Glyph]) {
        let Some(italic_math) = props.math else {
            return;
        };
        for glyph in measured.iter_mut() {
            glyph.equation_text = EquationText::Inside;
        }
        hold_math_spaces(
            measured,
            u16::try_from(props.drawn_half_points()).unwrap_or(u16::MAX),
        );
        if italic_math {
            self.size_operator_spaces(measured);
        }
        for glyph in measured.iter_mut() {
            if let Some(real) = typed_math_space_of(glyph.ch) {
                glyph.ch = real;
            }
        }
    }

    /// Records the run's raw `w:spacing` on every non-part glyph before kerning so punctuation
    /// kerning reads the same spacing both inside a run and across run boundaries.
    fn record_run_spacing(measured: &mut [Glyph], spacing: Option<Length>) {
        if let Some(spacing) = spacing.filter(|s| *s != Length::ZERO) {
            for glyph in measured.iter_mut().filter(|g| !g.part) {
                glyph.run_spacing = spacing;
            }
        }
    }

    /// Sets the curly quotation marks that have a blank half in the paragraph that the shaper
    /// measures next, and returns those that stood before.
    pub(crate) const fn set_blank_quotes(&mut self, quotes: BlankQuotes) -> BlankQuotes {
        std::mem::replace(&mut self.blank_quotes, quotes)
    }

    /// Assigns direction, East Asian language, font side, and punctuation half status to each
    /// measured glyph of a run, and places spaces beside split complex-script text on
    /// [`FontSide::Other`].
    fn assign_font_sides(
        &self,
        props: &RunProps,
        measured: &mut [Glyph],
        direction: RunDirection,
        east_asia_non_default: Option<bool>,
    ) {
        let all_complex = props.uses_complex_formatting();
        let hint = self.hinted_latin(props);
        let split_latin = ascii_hansi_differ(props);
        let split_complex = !self.keeps_arabic_neutral(' ', all_complex, east_asia_non_default);
        // The font of the run's East Asian face, found when a character first asks for it.
        let mut east_asian: Option<Option<FontId>> = None;
        let mut last_punct_face: Option<(FaceIndex, bool)> = None;
        for glyph in measured.iter_mut() {
            glyph.direction = direction;
            glyph.east_asian_language = props.east_asian_language;
            let (ch, face) = (glyph.ch, glyph.face);
            let has_glyph = |side| match side {
                FontSide::EastAsian => east_asian
                    .get_or_insert_with(|| self.east_asian_font(props))
                    .is_some_and(|font| self.fonts.glyph(font, ch).is_some()),
                FontSide::HighAnsi | FontSide::ComplexScript | FontSide::Other | FontSide::Open => {
                    self.has_glyph(face, ch)
                }
            };
            glyph.side = font_side(
                ch,
                all_complex,
                hint,
                (split_latin, split_complex),
                has_glyph,
            );
            if self.glyph_lacks_punctuation_half(
                glyph,
                props.east_asian_language,
                &mut last_punct_face,
            ) {
                glyph.punctuation_half = PunctuationHalf::Absent;
            }
        }
        if split_complex {
            side_spaces_by_complex_script(measured);
        }
    }

    /// The font side that decides whether `glyph` carries a blank half: the East Asian side for a
    /// curly quotation mark of the High-ANSI font under [`BlankQuotes::HighAnsiToo`].
    fn blank_mark_side(&self, glyph: &Glyph) -> FontSide {
        if self.blank_quotes == BlankQuotes::HighAnsiToo
            && matches!(glyph.side, FontSide::HighAnsi | FontSide::Other)
            && matches!(glyph.ch, '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}')
        {
            FontSide::EastAsian
        } else {
            glyph.side
        }
    }

    /// Whether `glyph` carries no compressible East Asian punctuation blank half, either because
    /// its face uses proportional East Asian punctuation (`「` narrower than `一`) or because of
    /// its character, font side, advance, and East Asian script ([`lacks_punctuation_half`]).
    fn glyph_lacks_punctuation_half(
        &self,
        glyph: &Glyph,
        east_asian_language: Option<crate::props::EastAsianLanguage>,
        last_punct_face: &mut Option<(FaceIndex, bool)>,
    ) -> bool {
        let side = self.blank_mark_side(glyph);
        let Some(entry) = self.faces().get(glyph.face) else {
            return lacks_punctuation_half(
                (glyph.ch, side, glyph.advance),
                east_asian_language,
                self.settings.east_asian_script,
                Length::ZERO,
            );
        };
        let proportional = match *last_punct_face {
            Some((cached, prop)) if cached == glyph.face => prop,
            _ => {
                let prop = self.has_proportional_punctuation(entry.font);
                *last_punct_face = Some((glyph.face, prop));
                prop
            }
        };
        proportional
            || lacks_punctuation_half(
                (glyph.ch, side, glyph.advance),
                east_asian_language,
                self.settings.east_asian_script,
                entry.size,
            )
    }

    /// Whether `font` uses proportional East Asian punctuation rather than full-em marks, tested
    /// by checking whether `「` (`U+300C`) advances less than the full-width ideograph `一`
    /// (`U+4E00`). Word disables both East Asian punctuation kerning and justified punctuation
    /// compression for every mark shaped in such a face, even marks whose own glyph is full-em.
    fn has_proportional_punctuation(&self, font: FontId) -> bool {
        let Some(open) = self
            .fonts
            .glyph(font, '\u{300C}')
            .and_then(|id| self.fonts.advance(font, id))
        else {
            return false;
        };
        let Some(ideograph) = self
            .fonts
            .glyph(font, '\u{4E00}')
            .and_then(|id| self.fonts.advance(font, id))
        else {
            return false;
        };
        open < ideograph
    }

    /// Applies the run's direction, font sides, optional ligatures and spacing to its measured
    /// glyphs, where `east_asia_non_default` reports whether a named East Asian font slot on
    /// `props` resolves to a family other than Word's default `Times New Roman`.
    fn finish_run(
        &self,
        props: &RunProps,
        measured: &mut [Glyph],
        east_asia_non_default: Option<bool>,
    ) {
        // A page number that Word computes has the direction that the reader of fields gives
        // it, in place of that of its own run.
        // Such a number keeps its UAX 9 classes with every bidi language.
        let direction = match props.field_rtl {
            Some(rtl) => RunDirection::of(rtl, Some(BidiLanguageClass::Unicode)),
            None => RunDirection::of(props.rtl.unwrap_or(false), props.bidi_class),
        };
        self.assign_font_sides(props, measured, direction, east_asia_non_default);
        Self::mark_form_blanks(props.form_text, measured);
        self.finish_math_spaces(props, measured);
        // Character spacing keeps the letters apart.
        let spaced = props.spacing.is_some_and(|s| s != Length::ZERO);
        self.apply_figure_forms(props, measured);
        if self.settings.ligatures && props.ligatures.unwrap_or(false) && !spaced {
            self.join_ligatures(measured);
        }
        Self::record_run_spacing(measured, props.spacing);
        if kerned(props) {
            self.kern(measured);
        }
        self.correct_italics(measured, props.math == Some(true));
        self.embolden(measured);
        self.count_bold_units(measured);
        // The PDF font's width table holds unscaled glyph widths; record each glyph's own width
        // before horizontal scaling (`w:w`) or character spacing (`w:spacing`) changes its advance.
        let scaled = props
            .scale
            .is_some_and(|percent| percent != f_office_units::scale::PERCENT);
        let fitted = props.fit_text().is_some_and(|ft| ft.width > Length::ZERO);
        if scaled || fitted || self.settings.spacing_on_its_own(spaced) == Some(true) {
            for glyph in measured.iter_mut() {
                self.keep_own_width(glyph);
            }
        }
        self.scale_glyphs(measured, props.scale);
        self.count_fit_roundings(measured, self.uses_word97_em_fit(props));
        spread(measured, props.spacing, &self.settings, |glyph| {
            self.is_full_width_cell(glyph) && !self.kana_grid_half(glyph)
        });
    }

    /// Records for each of `glyphs` what the line fit counts beside its kept advance for its
    /// own advance ([`Glyph::fit_rounding`]), to which its character spacing adds (`spread`).
    fn count_fit_roundings(&self, glyphs: &mut [Glyph], em_1000: bool) {
        for glyph in glyphs.iter_mut() {
            glyph.fit_rounding = self.fit_rounding(glyph, em_1000);
        }
    }

    /// Scales glyph advances by `percent` (`w:w`): under `ScaledSteps::NominalSum`, scales each
    /// glyph's font-unit advance by the design-em average-width ratio
    /// `floor(xAvgCharWidth * w / 100) / xAvgCharWidth` rounded to whole font units; otherwise
    /// multiplies each advance directly by `percent / 100`.
    fn scale_glyphs(&self, glyphs: &mut [Glyph], percent: Option<i64>) {
        let Some(percent) = percent.filter(|&p| p > 0 && p != f_office_units::scale::PERCENT)
        else {
            scale(glyphs, percent);
            return;
        };
        for glyph in glyphs.iter_mut().filter(|g| !g.part) {
            self.scale_one_glyph(glyph, percent);
        }
    }

    /// Scales a single glyph's advance (and its punctuation kerning `auto_space` / inline kerning)
    /// by `percent`.
    fn scale_one_glyph(&self, glyph: &mut Glyph, percent: i64) {
        let Some(face) = self.faces().get(glyph.face) else {
            Self::scale_glyph_percent(glyph, percent);
            return;
        };
        let Some((n_des, avg)) = self
            .settings
            .average_width_scale(Some(percent), i64::from(face.metrics.average_width))
        else {
            Self::scale_glyph_percent(glyph, percent);
            return;
        };
        if !self.scale_glyph_font_units(glyph, face, n_des, avg) {
            if glyph.auto_space != Length::ZERO {
                glyph.auto_space = (glyph.auto_space * n_des).div_round(avg);
            }
            glyph
                .punctuation_half
                .scale_taken(|t| (t * n_des).div_round(avg));
            glyph.advance = (glyph.advance * n_des).div_round(avg);
        }
    }

    fn scale_glyph_percent(glyph: &mut Glyph, percent: i64) {
        if glyph.auto_space != Length::ZERO {
            glyph.auto_space =
                (glyph.auto_space * percent).div_toward_zero(f_office_units::scale::PERCENT);
        }
        glyph
            .punctuation_half
            .scale_taken(|t| (t * percent).div_toward_zero(f_office_units::scale::PERCENT));
        glyph.advance = (glyph.advance * percent).div_toward_zero(f_office_units::scale::PERCENT);
    }

    /// Scales `glyph` in whole font units by `n_des / avg` when its advance equals its unscaled
    /// font advance plus `kerning + auto_space`. Returns `true` when handled.
    fn scale_glyph_font_units(&self, glyph: &mut Glyph, face: &Face, n_des: i64, avg: i64) -> bool {
        let Some(u) = self.fonts.advance(face.font, self.width_glyph(glyph)) else {
            return false;
        };
        let em = i64::from(face.metrics.units_per_em.max(1));
        let size = face.size.units();
        let u = i64::from(u);
        let unscaled_base = Length::from_units(f_office_units::div_round(u * size, em));
        if glyph.advance != unscaled_base + glyph.kerning + glyph.auto_space {
            return false;
        }
        let scale_len = |len: Length| {
            let len_u = f_office_units::div_round(len.units() * em, size);
            let scaled_u = f_office_units::div_round(len_u * n_des, avg);
            Length::from_units(f_office_units::div_round(scaled_u * size, em))
        };
        let scaled_base = Length::from_units(f_office_units::div_round(
            f_office_units::div_round(u * n_des, avg) * size,
            em,
        ));
        if glyph.auto_space != Length::ZERO {
            glyph.auto_space = scale_len(glyph.auto_space);
            glyph.punctuation_half.scale_taken(scale_len);
        } else if glyph.kerning != Length::ZERO && self.kerning_on_its_own(glyph) == Length::ZERO {
            glyph.punctuation_half.scale_taken(scale_len);
        }
        if glyph.kerning != Length::ZERO && self.kerning_on_its_own(glyph) == Length::ZERO {
            glyph.kerning = scale_len(glyph.kerning);
        }
        glyph.advance = scaled_base + glyph.kerning + glyph.auto_space;
        true
    }

    /// The face that an Arabic stretch in `chars` uses, when `chars` contains at least one
    /// drawn Arabic character and neutral spaces/punctuation may join it (`!exclude`).
    fn arabic_stretch_face(
        &mut self,
        chars: &[char],
        faces: &RunFaces,
        props: &RunProps,
        exclude: bool,
    ) -> Option<FaceIndex> {
        if exclude {
            return None;
        }
        let settings = self.settings;
        let &lead = chars.iter().find(|&&ch| {
            ShapedScript::of(ch) == Some(ShapedScript::Arabic) && !settings.leaves_out(ch, false)
        })?;
        let slot = face_slot(lead, false, (props.uses_complex_formatting(), faces.hinted));
        let face = faces.get(slot)?;
        let face = settings
            .block_substitute(|| {
                (!self.has_glyph(face, lead))
                    .then(|| self.block_substitute(face, slot, props, lead))
                    .flatten()
            })
            .unwrap_or(face);
        Some(face)
    }

    /// Measures a stretch of characters of a shaped script as `measure` says: the glyphs that
    /// the font's layout tables give for it, in the order of the text, in the face of its first
    /// shaped character. When the caller cannot shape the text, each character takes the glyph
    /// of the character map, and the shaper keeps the cause. A measure of faces alone keeps the
    /// glyph of the first shaped character in that face ([`Measure::Faces`]). The characters
    /// around the text that `context` gives are the context of a stretch at the text's start or
    /// end.
    fn measure_stretch(
        &mut self,
        (chars, context): (&[char], ShapeContext<'_>),
        (stretch, measure): (&Stretch, Measure),
        faces: &RunFaces,
        props: &RunProps,
        (out, format_characters, mut char_offsets): (
            &mut Vec<Glyph>,
            &mut FormatCharacters,
            Option<&mut CharOffsets<'_>>,
        ),
    ) {
        let letters = chars.get(stretch.range.clone()).unwrap_or_default();
        let settings = self.settings;
        let math = props.math == Some(true);
        let Some(&lead) = letters.iter().find(|&&ch| {
            (matches!(stretch.script, ShapedScript::Latin | ShapedScript::Emoji)
                || ShapedScript::of(ch) == Some(stretch.script))
                && !settings.leaves_out(ch, math)
        }) else {
            if let Some(map) = char_offsets {
                map.fill(stretch.range.clone(), out.len());
            }
            format_characters.note_all(letters, out.len());
            return;
        };
        let slot = face_slot(lead, false, (props.uses_complex_formatting(), faces.hinted));
        let Some(face) = faces.of(slot, lead) else {
            if let Some(map) = char_offsets {
                map.fill(stretch.range.clone(), out.len());
            }
            self.note_slot_not_drawn(faces, props, slot);
            return;
        };
        let face = self.stretch_face(face, stretch.script, slot, props, lead);
        if measure == Measure::Faces {
            out.extend(self.glyph(face, lead));
            return;
        }
        let Some(font) = self.faces().get(face).map(|f| f.font) else {
            if let Some(map) = char_offsets {
                map.fill(stretch.range.clone(), out.len());
            }
            return;
        };
        let text: String = letters.iter().collect();
        let border = BorderLetters::of(
            stretch_context(context, &stretch.range, chars.len()),
            stretch.script,
        );
        let shaped = border.around(&text);
        let request = ShapeRequest {
            text: &shaped,
            script: stretch.script,
            direction: stretch.script.direction(),
            language: None,
            context: border.context,
        };
        match self.fonts.shape(font, &request) {
            Ok(glyphs) => {
                let own_start = border.head.len();
                let own = OwnGlyphs::of(&glyphs, &shaped, own_start..own_start + text.len());
                let own_text = shaped.get(own_start..own_start + own.end).unwrap_or(&text);
                let from = out.len();
                self.push_shaped(
                    face,
                    stretch.script,
                    (own_text, &own.glyphs, stretch.range.start, letters.len()),
                    math,
                    (out, format_characters, char_offsets),
                );
                self.close_split((out, from), (face, lead), &own);
            }
            Err(cause) => {
                self.notes.get_mut().unshaped.insert((font, cause));
                for (offset, &ch) in letters.iter().enumerate() {
                    if let Some(map) = char_offsets.as_mut() {
                        map.record(stretch.range.start + offset, out.len());
                    }
                    format_characters.note(Some(ch), out.len());
                    if !settings.leaves_out(ch, math) {
                        out.extend(self.glyph(face, ch));
                    }
                }
            }
        }
    }

    /// Resolves the face for a shaped stretch, preferring `EMOJI_FALLBACK` (`Segoe UI Emoji`)
    /// when shaping an emoji cluster whose current face carries no OpenType color tables.
    fn stretch_face(
        &mut self,
        face: FaceIndex,
        script: ShapedScript,
        slot: FaceSlot,
        props: &RunProps,
        lead: char,
    ) -> FaceIndex {
        if script == ShapedScript::Emoji {
            let has_color = self
                .faces()
                .get(face)
                .is_some_and(|f| self.fonts.has_color_glyphs(f.font));
            if !has_color || !self.has_glyph(face, lead) {
                let mut missed = Vec::new();
                if let Some(emoji_face) =
                    self.substitute_face(&EMOJI_FALLBACK, slot, props, lead, &mut missed)
                {
                    return emoji_face;
                }
            }
        }
        self.settings
            .block_substitute(|| {
                (!self.has_glyph(face, lead))
                    .then(|| self.block_substitute(face, slot, props, lead))
                    .flatten()
            })
            .unwrap_or(face)
    }

    /// The lowest code point of the Arabic blocks that the font maps to the glyph `id`, or
    /// nothing when the font maps none to it: the character that a target with
    /// `ShapedGlyphText::LowestMappedCharacter` writes for the glyph.
    fn written_char(&mut self, face: FaceIndex, id: u32) -> Option<char> {
        let font = self.faces().get(face)?.font;
        if let Some(&ch) = self.written_chars.get(&(font, id)) {
            return ch;
        }
        let blocks = [
            '\u{0600}'..='\u{06FF}',
            '\u{FB50}'..='\u{FDFF}',
            '\u{FE70}'..='\u{FEFF}',
        ];
        let ch = blocks
            .into_iter()
            .flatten()
            .find(|&c| self.fonts.glyph(font, c) == Some(id));
        self.written_chars.insert((font, id), ch);
        ch
    }

    /// Adds the glyphs of a shaped text. The glyphs of one group of characters take the
    /// group's characters in their order. Where the target writes the lowest character that
    /// the font maps to a glyph, each glyph writes that character ([`Self::written_char`])
    /// when there is one; else it writes its own character of the group. A character that has
    /// no glyph of its own, such as the alef of a lam-alef ligature, becomes a part of the
    /// glyph before it, unless that glyph is the only one of the group and writes a character
    /// that the font maps to it: the font's character for the ligature then stands for the
    /// whole group. A character that
    /// the shaper does not draw as any other, in text of an equation when `math` holds, adds
    /// no glyph. `format_characters` gets the index in `out` of the glyph that comes after each
    /// format character.
    fn push_shaped(
        &mut self,
        face: FaceIndex,
        script: ShapedScript,
        (text, glyphs, stretch_start, letters_len): (&str, &[ShapedGlyph], usize, usize),
        math: bool,
        (out, format_characters, mut char_offsets): (
            &mut Vec<Glyph>,
            &mut FormatCharacters,
            Option<&mut CharOffsets<'_>>,
        ),
    ) {
        let settings = self.settings;
        let breaks = sea_line_breaks(script, settings.sea_line_break, text);
        let stretch_bytes = char_offsets.is_some().then(|| char_byte_starts(text));
        let mut prev_char = 0;
        let mut at = 0;
        while let Some(first) = glyphs.get(at) {
            let rest = glyphs.get(at..).unwrap_or_default();
            let len = rest
                .iter()
                .take_while(|g| g.cluster == first.cluster)
                .count();
            let end = rest.get(len).map_or(text.len(), |g| g.cluster);
            let cluster_span = stretch_bytes.as_deref().map(|bytes| {
                let c_start = bytes
                    .partition_point(|&b| b < first.cluster)
                    .min(letters_len);
                let c_end = bytes
                    .partition_point(|&b| b < end)
                    .min(letters_len)
                    .max(c_start);
                (c_start, c_end)
            });
            let glyph_before = out.len();
            if let (Some(map), Some((c_start, _))) = (char_offsets.as_mut(), cluster_span)
                && c_start > prev_char
            {
                map.fill(
                    stretch_start + prev_char..stretch_start + c_start,
                    glyph_before,
                );
            }
            let group: Vec<char> = text
                .get(first.cluster..end)
                .unwrap_or_default()
                .chars()
                .collect();
            let has_break = breaks.binary_search(&first.cluster).is_ok();
            if script == ShapedScript::Emoji {
                self.push_shaped_emoji(
                    face,
                    (&group, rest.get(..len).unwrap_or_default()),
                    (has_break, math),
                    (out, format_characters),
                );
            } else {
                self.push_shaped_script(
                    face,
                    (&group, rest.get(..len).unwrap_or_default()),
                    (has_break, math),
                    (out, format_characters),
                );
            }
            if let (Some(map), Some((c_start, c_end))) = (char_offsets.as_mut(), cluster_span) {
                let emitted = out.len().saturating_sub(glyph_before);
                map.record_cluster(
                    stretch_start + c_start..stretch_start + c_end,
                    glyph_before,
                    emitted,
                );
                prev_char = prev_char.max(c_end);
            }
            at += len.max(1);
        }
        if let Some(map) = char_offsets
            && prev_char < letters_len
        {
            map.fill(
                stretch_start + prev_char..stretch_start + letters_len,
                out.len(),
            );
        }
    }

    /// Gives the glyphs of a stretch, those of `out` from `from` on, what they have of a split
    /// cluster, as its own glyphs `own` say: the glyphs of its last cluster, or, for a stretch
    /// that lies wholly in a split cluster that the run before draws and has no glyph, a glyph
    /// in `face` with the stretch's first character `lead` that only carries its fills and
    /// lines.
    fn close_split(
        &self,
        (out, from): (&mut Vec<Glyph>, usize),
        (face, lead): (FaceIndex, char),
        own: &OwnGlyphs,
    ) {
        match own.split {
            Some(part) if own.glyphs.is_empty() => {
                out.extend(self.marks_only_glyph(face, lead, part));
            }
            split => mark_split_cluster(out.get_mut(from..).unwrap_or_default(), split),
        }
    }

    /// The glyph of a stretch whose characters lie wholly in a split cluster that the run before
    /// draws: it draws nothing and takes no room, and stands for the stretch's characters, with
    /// `lead`, their first, as its character, so that the run's fills and lines cover their
    /// share of the cluster, `part` ([`SplitGlyph::MarksOnly`]).
    fn marks_only_glyph(&self, face: FaceIndex, lead: char, part: SplitPart) -> Option<Glyph> {
        let mut glyph = self.glyph(face, lead)?;
        glyph.advance = Length::ZERO;
        glyph.split = Some(SplitGlyph::MarksOnly(part));
        glyph.shaped_break = ShapedBreak::Continuation;
        Some(glyph)
    }

    /// Emits all shaped output glyphs of an emoji cluster mapped across its visible characters.
    fn push_shaped_emoji(
        &mut self,
        face: FaceIndex,
        (group, cluster_glyphs): (&[char], &[ShapedGlyph]),
        (has_break, math): (bool, bool),
        (out, format_characters): (&mut Vec<Glyph>, &mut FormatCharacters),
    ) {
        let settings = self.settings;
        let visible: Vec<char> = group
            .iter()
            .copied()
            .filter(|&ch| !settings.leaves_out(ch, math))
            .collect();
        let Some(&fallback) = visible.last() else {
            format_characters.note_all(group, out.len());
            return;
        };
        for (index, shaped) in cluster_glyphs.iter().enumerate() {
            let ch = visible.get(index).copied().unwrap_or(fallback);
            if let Some(mut glyph) = self.shaped_glyph(face, ch, shaped) {
                glyph.shaped_break = cluster_break_role(index, has_break);
                out.push(glyph);
            }
        }
        self.push_shaped_parts(
            face,
            &visible,
            cluster_glyphs.len(),
            math,
            (out, format_characters),
        );
    }

    /// Emits shaped output glyphs for one non-emoji complex-script cluster.
    fn push_shaped_script(
        &mut self,
        face: FaceIndex,
        (group, cluster_glyphs): (&[char], &[ShapedGlyph]),
        (has_break, math): (bool, bool),
        (out, format_characters): (&mut Vec<Glyph>, &mut FormatCharacters),
    ) {
        let len = cluster_glyphs.len();
        let (arabic_extra, base_ligature_extra) = arabic_cluster_offsets(group, len);
        let mut whole = false;
        for (index, shaped) in cluster_glyphs.iter().enumerate() {
            let (ch, decomposed) =
                cluster_char_at(group, index, (arabic_extra, base_ligature_extra));
            if !decomposed {
                format_characters.note(ch, out.len());
            }
            whole = self.push_script_glyph(
                face,
                (ch, decomposed, shaped),
                (index, len, has_break, math),
                out,
            );
            if index == 0 && base_ligature_extra > 0 {
                let end = 1 + base_ligature_extra;
                self.push_shaped_parts(
                    face,
                    group.get(..end).unwrap_or(group),
                    1,
                    math,
                    (out, format_characters),
                );
            }
        }
        let parts = if whole || base_ligature_extra > 0 {
            group.len()
        } else {
            len
        };
        self.push_shaped_parts(face, group, parts, math, (out, format_characters));
    }

    /// Emits one glyph of a non-emoji complex-script cluster; returns whether a single glyph
    /// absorbed the whole cluster under `LowestMappedCharacter`.
    fn push_script_glyph(
        &mut self,
        face: FaceIndex,
        (ch, decomposed, shaped): (Option<char>, bool, &ShapedGlyph),
        (index, len, has_break, math): (usize, usize, bool, bool),
        out: &mut Vec<Glyph>,
    ) -> bool {
        let settings = self.settings;
        let Some(ch) = ch.filter(|&ch| !settings.leaves_out(ch, math)) else {
            return false;
        };
        let written = if !decomposed
            && settings.writes_lowest_mapped_character()
            && ShapedScript::of(ch) == Some(ShapedScript::Arabic)
        {
            self.written_char(face, shaped.glyph)
        } else {
            None
        };
        let whole = len == 1 && written.is_some();
        if let Some(mut glyph) = self.shaped_glyph(face, written.unwrap_or(ch), shaped) {
            if decomposed {
                glyph.source = GlyphSource::Decomposed;
            }
            glyph.shaped_break = cluster_break_role(index, has_break);
            out.push(glyph);
        }
        whole
    }

    /// Emits zero-advance ligature continuation parts for trailing characters of a shaped cluster.
    fn push_shaped_parts(
        &mut self,
        face: FaceIndex,
        group: &[char],
        parts: usize,
        math: bool,
        (out, format_characters): (&mut Vec<Glyph>, &mut FormatCharacters),
    ) {
        for &ch in group.iter().skip(parts) {
            format_characters.note(Some(ch), out.len());
            if self.settings.leaves_out(ch, math) {
                continue;
            }
            if let Some(mut part) = self.glyph(face, ch) {
                part.part = true;
                part.advance = Length::ZERO;
                part.shaped_break = ShapedBreak::Continuation;
                out.push(part);
            }
        }
    }

    /// One glyph of a shaped text for the character `ch`. An advance other than the glyph's
    /// own is a change after the glyph's own width, as kerning is.
    fn shaped_glyph(&self, face: FaceIndex, ch: char, shaped: &ShapedGlyph) -> Option<Glyph> {
        let f = self.faces().get(face)?;
        let units = self.advance_units(f.font, ch, shaped.glyph);
        let own = f.scale(i64::from(units));
        let offset = (
            f.scale(i64::from(shaped.offset.0)),
            f.scale(i64::from(shaped.offset.1)),
        );
        let written = self.written_width(f, shaped.glyph);
        let mut glyph = text_glyph((face, ch), (shaped.glyph, own), offset, written);
        let glyph_units = self.fonts.advance(f.font, shaped.glyph).unwrap_or(0);
        let advance =
            f.scale(i64::from(shaped.advance) + i64::from(units) - i64::from(glyph_units));
        self.kern_glyph(&mut glyph, advance - own);
        Some(glyph)
    }

    /// The glyph of `font` whose widths the glyph `id` that draws `ch` takes, in the layout and
    /// in the device's steps: the glyph itself, or for a space that the target lays out with the
    /// advance of another character (`ShaperSettings::width_of`), that character's glyph, where
    /// the font has it.
    fn width_glyph_of(&self, font: f_office_fonts::FontId, ch: char, id: u32) -> u32 {
        self.settings
            .width_of(ch)
            .and_then(|other| self.fonts.glyph(font, other))
            .filter(|&other| self.fonts.advance(font, other).is_some())
            .unwrap_or(id)
    }

    /// Whether `glyph` is a standalone no-break space (`U+00A0`) in a document with East Asian
    /// run defaults (not continuing a non-East-Asian text object in the same face), which keeps
    /// its own glyph advance instead of taking the plain space's advance under
    /// `FixedSpaceWidths::DashWidths`.
    pub(crate) const fn keeps_own_no_break_space_width(&self, glyph: &Glyph) -> bool {
        self.east_asian_default
            && matches!(
                glyph.no_break_space_width,
                face::NoBreakSpaceWidth::OwnGlyph
            )
            && glyph.ch == '\u{00A0}'
    }

    /// Restores the advance of `glyph` from its substituted space width back to its own glyph
    /// advance when [`Self::keeps_own_no_break_space_width`] applies.
    pub(crate) fn restore_own_space_width(&self, glyph: &mut Glyph) {
        let Some(face) = self.faces().get(glyph.face) else {
            return;
        };
        let old_id = self.width_glyph_of(face.font, glyph.ch, glyph.id);
        if old_id == glyph.id {
            return;
        }
        let (Some(old_units), Some(own_units)) = (
            self.fonts.advance(face.font, old_id),
            self.fonts.advance(face.font, glyph.id),
        ) else {
            return;
        };
        let scaled = |units: u16| {
            let units = self
                .design_scaled_units(face, i64::from(units))
                .unwrap_or_else(|| i64::from(units));
            face.scale(units)
        };
        glyph.advance += scaled(own_units) - scaled(old_units);
    }

    /// The glyph that the page draws for `glyph`, with its written width: its own glyph, or,
    /// where its face lacks its character, the glyph that the target draws in its place, such as
    /// the face's space glyph for white space. The glyph's widths on the line stay those of its
    /// own glyph.
    pub(crate) fn drawn_id(&self, glyph: &Glyph) -> (u32, Option<u16>) {
        if glyph.id != 0 {
            return (glyph.id, glyph.written);
        }
        let Some(face) = self.faces().get(glyph.face) else {
            return (glyph.id, glyph.written);
        };
        match self
            .settings
            .missing_glyph(glyph.ch, self.fonts.glyph(face.font, ' '))
        {
            0 => (glyph.id, glyph.written),
            id => (id, self.written_width(face, id)),
        }
    }

    /// The glyph whose widths the glyph `glyph` takes ([`Self::width_glyph_of`]): its own id
    /// for a face that the shaper does not know, or for a run-starting no-break space that keeps
    /// its own width ([`Self::keeps_own_no_break_space_width`]).
    pub(crate) fn width_glyph(&self, glyph: &Glyph) -> u32 {
        if self.keeps_own_no_break_space_width(glyph) {
            return glyph.id;
        }
        self.faces().get(glyph.face).map_or(glyph.id, |face| {
            self.width_glyph_of(face.font, glyph.ch, glyph.id)
        })
    }

    /// The advance in font units of the glyph `id` of `font` that draws `ch`, as wide as the
    /// glyph whose widths it takes ([`Self::width_glyph_of`]).
    fn advance_units(&self, font: f_office_fonts::FontId, ch: char, id: u32) -> u16 {
        self.fonts
            .advance(font, self.width_glyph_of(font, ch, id))
            .unwrap_or(0)
    }

    /// Returns the active `(numSpacing, numForm)` pair for `props` when OpenType figure features
    /// are enabled in the document and at least one of the two is non-default.
    fn figure_features(
        &self,
        props: &RunProps,
    ) -> Option<(f_office_fonts::NumberSpacing, f_office_fonts::NumberForm)> {
        if self.settings.open_type_figures != crate::styles::OpenTypeFigures::On {
            return None;
        }
        let spacing = props.num_spacing.unwrap_or_default();
        let form = props.num_form.unwrap_or_default();
        if spacing == f_office_fonts::NumberSpacing::Default
            && form == f_office_fonts::NumberForm::Default
        {
            return None;
        }
        Some((spacing, form))
    }

    /// Whether `props` enables OpenType run features (`w14:ligatures`, non-default figure forms,
    /// `w14:cntxtAlts`, or `w14:stylisticSets`) that switch the run onto the OpenType stepping
    /// path (`LigatureSteps::AsKernedRun`) and suppress legacy `kern`-table fallback.
    fn open_type_steps(&self, props: &RunProps) -> bool {
        let spaced = props.spacing.is_some_and(|s| s != Length::ZERO);
        (!spaced && self.settings.ligatures && props.ligatures.unwrap_or(false))
            || self.figure_features(props).is_some()
            || (self.settings.open_type_figures == crate::styles::OpenTypeFigures::On
                && if spaced {
                    props.open_type_flags.any_non_ligature_on()
                } else {
                    props.open_type_flags.any_on()
                })
    }

    /// Applies `w14:numSpacing` (`pnum`/`tnum`) and `w14:numForm` (`lnum`/`onum`) single-glyph
    /// substitutions to `glyphs` when active for `props`.
    fn apply_figure_forms(&self, props: &RunProps, glyphs: &mut [Glyph]) {
        let Some((spacing, form)) = self.figure_features(props) else {
            return;
        };
        for glyph in glyphs.iter_mut() {
            let Some(f) = self.faces().get(glyph.face) else {
                continue;
            };
            let Some(substitute) = self.fonts.figure_glyph(f.font, glyph.id, spacing, form) else {
                continue;
            };
            let advance = self.fonts.advance(f.font, substitute).unwrap_or(0);
            glyph.id = substitute;
            glyph.advance = f.scale(i64::from(advance));
            glyph.written = self.written_width(f, substitute);
        }
    }

    /// Replaces the standard ligatures in each stretch of glyphs of one face. The ligature takes
    /// the place of its first glyph, and the other glyphs become parts of it.
    fn join_ligatures(&self, glyphs: &mut [Glyph]) {
        let mut start = 0;
        while let Some(face) = glyphs.get(start).map(|g| g.face) {
            let rest = glyphs.get_mut(start..).unwrap_or_default();
            let len = rest.iter().take_while(|g| g.face == face).count();
            if let (Some(stretch), Some(f)) = (rest.get_mut(..len), self.faces().get(face)) {
                let ids: Vec<u32> = stretch.iter().map(|g| g.id).collect();
                for ligature in self.fonts.ligatures(f.font, &ids) {
                    let end = ligature.start + ligature.len;
                    let Some(joined) = stretch.get_mut(ligature.start..end) else {
                        continue;
                    };
                    let advance = self.fonts.advance(f.font, ligature.glyph).unwrap_or(0);
                    // The writer writes the ligature's own width, not its first letter's.
                    let written = self.written_width(f, ligature.glyph);
                    for (index, glyph) in joined.iter_mut().enumerate() {
                        if index == 0 {
                            glyph.id = ligature.glyph;
                            glyph.advance = f.scale(i64::from(advance));
                            glyph.written = written;
                        } else {
                            glyph.part = true;
                            glyph.advance = Length::ZERO;
                        }
                    }
                }
            }
            start += len;
        }
    }

    /// Widens each glyph of a synthetic bold face, except spaces and the later parts of a
    /// ligature, by a fiftieth of the font size, when the target's variant widens it.
    fn embolden(&self, glyphs: &mut [Glyph]) {
        for glyph in glyphs.iter_mut().filter(|g| !g.part && g.ch != ' ') {
            if let Some(widening) = self
                .faces()
                .get(glyph.face)
                .filter(|f| f.standing.synthetic_bold)
                .and_then(|face| self.settings.bold_widening(face.size))
            {
                glyph.advance += widening;
            }
        }
    }

    /// Gives the spaces that stand around the operators, punctuation and clauses of a math run
    /// their widths at the equation's outermost control size (or the face's own size in script
    /// style or when unset), rounded to half-EMUs: the space of a binary operator its share, the
    /// hair space that a relation's space adds the rest of the relation's share, thin spaces their
    /// font advance at that size, and en/em quads their half-em and full-em widths.
    fn size_operator_spaces(&self, glyphs: &mut [Glyph]) {
        for glyph in glyphs.iter_mut() {
            let Some(face) = self.faces().get(glyph.face) else {
                continue;
            };
            let size = if face.math.space_size == Length::ZERO {
                face.size
            } else {
                face.math.space_size
            };
            if glyph.ch == crate::math::THIN_SPACE {
                if size != face.size
                    && let Some(units) = self.fonts.advance(face.font, glyph.id)
                {
                    let em = i64::from(face.metrics.units_per_em.max(1));
                    glyph.advance = Length::from_units(f_office_units::div_round(
                        size.units() * i64::from(units),
                        em,
                    ));
                }
                continue;
            }
            let (part, whole) = match glyph.ch {
                crate::math::OPERATOR_SPACE => crate::params::MATH_OPERATOR_SPACE,
                crate::math::HAIR_SPACE => crate::params::MATH_RELATION_SPACE_EXTRA,
                crate::math::EN_QUAD => (1, 2),
                crate::math::EM_QUAD => (1, 1),
                _ => continue,
            };
            glyph.advance =
                Length::from_units(f_office_units::div_round(size.units() * part, whole));
        }
    }

    /// Gives each glyph of a synthetic bold face what line breaking counts beside its advance,
    /// rounded to half-EMUs: what the edge check counts ([`Self::bold_counted_extra`]).
    fn count_bold_units(&self, glyphs: &mut [Glyph]) {
        for glyph in glyphs.iter_mut() {
            glyph.counted = self.bold_counted_length(glyph);
        }
    }

    /// Rounded half-EMU form of [`Self::bold_counted_extra`] for `glyph`.
    fn bold_counted_length(&self, glyph: &Glyph) -> Length {
        self.bold_counted_extra(glyph)
            .map_or(Length::ZERO, |(size, per)| {
                Length::from_units((2 * size + per) / (2 * per))
            })
    }

    /// Whether `glyph` is drawn with synthetic bold (`2 Tr`) and therefore carries synthetic bold
    /// entry/exit overhang (`short_ease`).
    pub(crate) fn is_synthetic_bold_glyph(&self, glyph: &Glyph) -> bool {
        !glyph.part
            && self
                .faces()
                .get(glyph.face)
                .is_some_and(|face| face.standing.synthetic_bold)
    }

    /// Scaled advance of `glyph`, a glyph of a synthetic bold face inside a turned frame
    /// (`tbRlV`, `tbRl`, `btLr`) whose regular advance is `base`, in whole font units of its
    /// face, or `None` when the target keeps regular turned advances or the face is unknown.
    pub(crate) fn turned_bold_advance(&self, glyph: &Glyph, base: Length) -> Option<Length> {
        let face = self.faces().get(glyph.face)?;
        self.settings.turned_bold_advance(
            base,
            face.size,
            i64::from(face.metrics.layout_units_per_em().max(1)),
        )
    }

    /// Downward vertical-origin shift for an upright East Asian glyph of a synthetic bold face
    /// inside `tbRlV`, or zero elsewhere.
    pub(crate) fn upright_bold_shift(&self, size: Length) -> Length {
        self.settings.upright_bold_shift(size)
    }

    /// What the edge check and the segment rule count beside the advance of `glyph`, a
    /// numerator over a denominator in half-EMUs: one font unit of the face, the font size over
    /// its units per em, for a glyph of a synthetic bold face under the variant
    /// `CountsAFontUnit`, a space too, except a later part of a ligature; half a font unit
    /// (`size / (2 * upm)`) for a half-em balanced space under `w:balanceSingleByteDoubleByteWidth`
    /// when either the space's own face or the run's East Asian face is synthetic bold; and
    /// nothing otherwise.
    pub(crate) fn bold_counted_extra(&self, glyph: &Glyph) -> Option<(i64, i64)> {
        let face = self.faces().get(glyph.face).filter(|_| !glyph.part)?;
        let balanced_half_em = glyph.ch == ' '
            && self.settings.full_width_spacing == crate::styles::FullWidthSpacing::Twice
            && face.balance_width == face::BalanceWidth::HalfEm
            && matches!(
                glyph.space,
                SpaceKind::Balanced | SpaceKind::BalancedStretch | SpaceKind::BalancedShrink
            );
        if balanced_half_em {
            let upm = i64::from(face.balance_bold_upm?);
            return self.settings.bold_counted_unit(face.size.units(), 2 * upm);
        }
        face.standing.synthetic_bold.then_some(()).and_then(|()| {
            self.settings.bold_counted_unit(
                face.size.units(),
                i64::from(face.metrics.layout_units_per_em().max(1)),
            )
        })
    }

    /// Whether a run's characters come from a symbol font that the table of symbol text has
    /// codes for, Symbol or Wingdings.
    #[must_use]
    pub fn names_symbol_font(&self, props: &RunProps) -> bool {
        self.symbol_font(props).is_some()
    }

    /// The symbol font that a run's characters come from, if they come from one that the table
    /// of symbol text has codes for.
    fn symbol_font(&self, props: &RunProps) -> Option<SymbolFont> {
        self.any_symbol_font(props)
            .filter(|&font| symbol_table::has_codes(font))
    }

    /// The symbol font that a run's characters come from, including Symbol, Wingdings,
    /// Wingdings 2, Wingdings 3, and Webdings.
    fn any_symbol_font(&self, props: &RunProps) -> Option<SymbolFont> {
        props
            .font_hansi
            .as_ref()
            .or(props.font_ascii.as_ref())
            .and_then(|f| self.theme().family(f))
            .and_then(SymbolFont::of)
    }

    /// Adds the pair kerning and East Asian punctuation kerning of each glyph and the next one
    /// to the first glyph's advance. The parts of a ligature are skipped, so the ligature kerns
    /// with the glyph after it.
    fn kern(&self, glyphs: &mut [Glyph]) {
        let mut left_index: Option<usize> = None;
        for index in 0..glyphs.len() {
            if glyphs.get(index).is_none_or(|g| g.part) {
                continue;
            }
            if let Some(at) = left_index
                && let Some((head, tail)) = glyphs.split_at_mut_checked(index)
                && let (Some(left), Some(right)) = (head.get_mut(at), tail.first_mut())
            {
                let adjust = self.pair_kerning(left, right);
                self.kern_pair(left, adjust);
                self.punctuation_kerning(left, right);
            }
            left_index = Some(index);
        }
    }

    /// Adds `adjust` of pair kerning to a glyph's advance, and keeps it apart in the glyph's
    /// kerning.
    fn kern_pair(&self, glyph: &mut Glyph, adjust: Length) {
        self.kern_glyph(glyph, adjust);
        glyph.kerning += adjust;
    }

    /// Subtracts `punct` of East Asian punctuation kerning from a glyph's advance; under
    /// `DeviceAdvance::ExtrasOnTheirOwn` keeps it in `glyph.auto_space` so the device steps it
    /// in whole dots on its own in every compatibility mode, else keeps it in `glyph.kerning`.
    fn kern_punctuation(&self, glyph: &mut Glyph, punct: Length) {
        if punct == Length::ZERO {
            return;
        }
        let adjust = -punct;
        self.kern_glyph(glyph, adjust);
        if let Some(extra) = self.settings.spacing_on_its_own(adjust) {
            glyph.auto_space += extra;
        } else {
            glyph.kerning += adjust;
        }
    }

    /// Adds `adjust` of kerning to a glyph's advance. A kerned glyph keeps its own width for
    /// the PDF writer: the writer writes the font's width of the glyph and puts the kerning
    /// into the adjustment after it, so a glyph without a written width of the target's gets
    /// its own advance, rounded to whole thousandths of an em, as its written width.
    fn kern_glyph(&self, glyph: &mut Glyph, adjust: Length) {
        if adjust == Length::ZERO {
            return;
        }
        self.keep_own_width(glyph);
        glyph.advance += adjust;
    }

    /// Adds a section character-grid pitch (`w:docGrid/@w:charSpace`) to `glyph`: under
    /// `DeviceAdvance::ExtrasOnTheirOwn`, preserves the glyph's own written width and records
    /// `added` in `glyph.grid_pitch` so the device steps it on its own, truncated toward zero.
    pub(crate) fn add_grid_pitch(&self, glyph: &mut Glyph, added: Length) {
        if added == Length::ZERO {
            return;
        }
        if let Some(grid_pitch) = self.settings.spacing_on_its_own(added) {
            self.keep_own_width(glyph);
            glyph.grid_pitch = grid_pitch;
        }
        glyph.advance += added;
    }

    /// Adds the rooms of character cells `(before, after)` a glyph that starts or ends a stretch
    /// of glyphs that are not full-width cells, on a section whose grid snaps characters to
    /// cells: its advance holds both, and under `DeviceAdvance::ExtrasOnTheirOwn` the glyph keeps
    /// its own written width and records them in `glyph.cell_lead` and `glyph.cell_trail`, so
    /// that the device steps each in whole dots on its own.
    pub(crate) fn add_cell_sides(&self, glyph: &mut Glyph, (before, after): (Length, Length)) {
        if before == Length::ZERO && after == Length::ZERO {
            return;
        }
        if let Some((before, after)) = self.settings.spacing_on_its_own((before, after)) {
            self.keep_own_width(glyph);
            glyph.cell_lead += before;
            glyph.cell_trail += after;
        }
        glyph.advance += before + after;
    }

    /// Gives a glyph without a written width of the target's its own advance, rounded to whole
    /// thousandths of an em, as its written width, before kerning or character spacing changes
    /// the advance: the PDF writer writes the font's width of the glyph and puts the change
    /// into the adjustment after it.
    fn keep_own_width(&self, glyph: &mut Glyph) {
        if glyph.written.is_some() {
            return;
        }
        let size = self.faces().get(glyph.face).map_or(0, |f| f.size.units());
        if size > 0 {
            let thousandths = f_office_units::scale::THOUSANDTHS;
            let width = f_office_units::div_round(glyph.advance.units() * thousandths, size);
            glyph.written = u16::try_from(width).ok();
        }
    }

    /// The tatweel glyph (U+0640) of the face `face`, with the advance `advance` where one is
    /// given, as a kashida draws it: an advance other than the glyph's own is a change after its
    /// width, as kerning is. `None` when the face's font has no tatweel.
    pub(crate) fn tatweel(&self, face: FaceIndex, advance: Option<Length>) -> Option<Glyph> {
        let f = self.faces().get(face)?;
        self.fonts.glyph(f.font, TATWEEL).filter(|&id| id != 0)?;
        let mut glyph = self.glyph(face, TATWEEL)?;
        if let Some(advance) = advance {
            let own = glyph.advance;
            self.kern_glyph(&mut glyph, advance - own);
        }
        Some(glyph)
    }

    /// Kerns the last glyph of one run with the first glyph of the next run, when both runs
    /// are kerned (font pair kerning when both draw the same font and belong to the same
    /// kerning run under `runs`; East Asian punctuation kerning also across fallback faces of
    /// the same drawn size).
    pub fn kern_across(
        &self,
        left: &mut Glyph,
        right: &mut Glyph,
        runs: Option<(KernRun, KernRun)>,
    ) {
        let (Some(l), Some(r)) = (self.faces().get(left.face), self.faces().get(right.face)) else {
            return;
        };
        if l.kerned && r.kerned && !right.part {
            if l.font == r.font {
                let same_runs = runs.map_or((true, true), |(a, b)| {
                    (a.same_open_type_run(b), a.same_legacy_run(b))
                });
                let units = self.kerning_units((l, r), left, right, same_runs);
                self.kern_pair(left, l.scale(i64::from(units)));
            }
            self.punctuation_kerning(left, right);
        }
    }

    /// Adds the italic correction of a slanted glyph, from the `MATH` table of its font, when an
    /// upright glyph follows it: one of the same font and size to which the table gives none, or
    /// one of another font, such as the text after an equation. Two slanted glyphs keep their
    /// advances, and so does a glyph before one of its own font at another size, a script's.
    pub fn correct_italic(&self, left: &mut Glyph, right: &Glyph) {
        if left.trailing_italic == face::TrailingItalic::Applied {
            return;
        }
        let (Some(l), Some(r)) = (self.faces().get(left.face), self.faces().get(right.face)) else {
            return;
        };
        let math_space = matches!(
            right.ch,
            crate::math::OPERATOR_SPACE
                | crate::math::HAIR_SPACE
                | crate::math::THIN_SPACE
                | crate::math::EN_QUAD
                | crate::math::EM_QUAD
        );
        let right_size = if math_space && r.math.is_equation() && r.math.space_size != Length::ZERO
        {
            r.math.space_size
        } else {
            r.size
        };
        let same_lifted_border = l.math.outer == crate::props::EquationOuter::FirstBorder
            && r.math.outer == crate::props::EquationOuter::Following;
        if (l.font == r.font && l.size != right_size)
            || right.part
            || r.math_symbol.is_some()
            || (l.border_spec != r.border_spec && !same_lifted_border)
        {
            return;
        }
        let Some(correction) = self.trailing_italic_correction(left) else {
            return;
        };
        if self.fonts.italic_correction(r.font, right.id).is_none() {
            self.kern_glyph(left, correction);
            left.math_italic += correction;
        }
    }

    /// Adds the italic correction of a slanted glyph before a character of a delimiter that the
    /// face `face` draws in the glyph's font at another size, as the characters of a delimiter
    /// in script style around elements in text style are. [`Self::correct_italic`] leaves such
    /// a glyph to a script, while a delimiter's characters are upright and take the correction
    /// at any size; the characters of other faces it gives the correction itself.
    pub(crate) fn correct_italic_before_character(&self, left: &mut Glyph, face: FaceIndex) {
        if left.trailing_italic == face::TrailingItalic::Applied || left.part {
            return;
        }
        let (Some(l), Some(r)) = (self.faces().get(left.face), self.faces().get(face)) else {
            return;
        };
        if l.font != r.font || l.size == r.size {
            return;
        }
        if let Some(correction) = self.trailing_italic_correction(left) {
            self.kern_glyph(left, correction);
            left.math_italic += correction;
        }
    }

    /// The trailing italic correction added to `glyph`'s advance before upright runs or box
    /// boundaries: none for an n-ary operator glyph (`m:nary`), whose `MATH` italic correction
    /// positions its limits rather than padding its advance.
    pub(crate) fn trailing_italic_correction(&self, glyph: &Glyph) -> Option<Length> {
        let face = self.faces().get(glyph.face)?;
        if face.math.operator == face::MathOperatorKind::Nary {
            return None;
        }
        self.glyph_italic_correction(glyph)
    }

    /// The italic correction of `glyph` at its size, from the `MATH` table of its font; none for
    /// a glyph that the table does not list or for a math run whose full size differs from the
    /// equation's outermost control size.
    pub fn glyph_italic_correction(&self, glyph: &Glyph) -> Option<Length> {
        let face = self.faces().get(glyph.face)?;
        if face.math.size_match == face::MathSizeMatch::OffEquationSize {
            return None;
        }
        let units = self.fonts.italic_correction(face.font, glyph.id)?;
        Some(face.scale(i64::from(units)))
    }

    /// The italic corrections inside one run's glyphs, by [`Self::correct_italic`], except before
    /// an ordinary glyph of the slanted glyph's own font, such as a digit or `∞`; a delimiter,
    /// punctuation, an operator, a unary sign such as `¬` or a space keeps it. The first glyph
    /// of the next run is no such exception, as [`Self::correct_italic_at_join`] adds.
    fn correct_italics(&self, glyphs: &mut [Glyph], math: bool) {
        let mut left: Option<usize> = None;
        for index in 0..glyphs.len() {
            let Some(right) = glyphs.get(index).copied().filter(|g| !g.part) else {
                continue;
            };
            if let Some(left) = left.and_then(|at| glyphs.get_mut(at))
                && !(crate::math::ordinary(right.ch) && (math || self.same_font(left, &right)))
            {
                self.correct_italic(left, &right);
            }
            left = Some(index);
        }
    }

    /// Adds the italic correction that [`Self::correct_italics`] leaves out inside one run, when
    /// `right` is the first glyph of a run measured in one text with the run of `left`.
    pub fn correct_italic_at_join(&self, left: &mut Glyph, right: &Glyph) {
        if crate::math::ordinary(right.ch) {
            self.correct_italic(left, right);
        }
    }

    /// Whether `left` and `right` are drawn in the same font.
    fn same_font(&self, left: &Glyph, right: &Glyph) -> bool {
        let faces = self.faces();
        matches!(
            (faces.get(left.face), faces.get(right.face)),
            (Some(l), Some(r)) if l.font == r.font
        )
    }

    /// Whether `left` and `right` in `face` skip OpenType pair kerning because they cross the
    /// East Asian font-side boundary or because `left` is a full-width East Asian glyph
    /// (`advance == units_per_em`) in a run without OpenType ligatures (`w14:ligatures`).
    fn skips_east_asian_pair_kerning(&self, face: &Face, left: &Glyph, right: &Glyph) -> bool {
        let left_ea = left.side == FontSide::EastAsian;
        let right_ea = right.side == FontSide::EastAsian;
        if left_ea != right_ea {
            return true;
        }
        left_ea
            && !face.ligatures
            && face.metrics.units_per_em > 0
            && self.fonts.advance(face.font, left.id) == Some(face.metrics.units_per_em)
    }

    /// The kerning of a pair of glyphs with faces `(left_face, right_face)` in font units, from
    /// the table that the target reads in the document's mode and compatibility settings, or 0
    /// where the target suppresses kerning across either glyph's character, rejects their size
    /// match, crosses an East Asian font-side boundary, follows a full-width East Asian glyph
    /// without OpenType ligatures, or skips legacy `kern`-table fallback when OpenType features
    /// are active on the run.
    fn kerning_units(
        &self,
        (left_face, right_face): (&Face, &Face),
        left: &Glyph,
        right: &Glyph,
        same_runs: (bool, bool),
    ) -> i32 {
        let skip_open_type = self.skips_east_asian_pair_kerning(left_face, left, right);
        let sizes = (
            left_face.size == right_face.size,
            left_face.line_size == right_face.line_size && left_face.rise == right_face.rise,
        );
        let Some(table) = self.settings.kerning_table(
            (left.ch, right.ch),
            sizes,
            same_runs,
            (left_face.ligatures, skip_open_type),
        ) else {
            return 0;
        };
        self.fonts.kerning(left_face.font, left.id, right.id, table)
    }

    /// The font-table pair kerning between two glyphs, or 0 when they draw different fonts or
    /// belong to a shaped script.
    fn pair_kerning(&self, left: &Glyph, right: &Glyph) -> Length {
        let faces = self.faces();
        let (Some(l), Some(r)) = (faces.get(left.face), faces.get(right.face)) else {
            return Length::ZERO;
        };
        if l.font != r.font
            // The layout tables kerned the glyphs of a shaped script already.
            || ShapedScript::of(left.ch).is_some()
            || ShapedScript::of(right.ch).is_some()
        {
            return Length::ZERO;
        }
        let units = self.kerning_units((l, r), left, right, (true, true));
        l.scale(i64::from(units))
    }

    /// Applies East Asian punctuation kerning to a pair of adjacent glyphs, closing the blank
    /// half of whichever mark gave it up so justified punctuation compression does not shrink it
    /// a second time. The closed-up half is half of the shortened mark's full cell width
    /// (`size + spacing_pitch`, where `spacing_pitch` is `2 * run_spacing` under
    /// `FullWidthSpacing::Twice` and `run_spacing` otherwise).
    fn punctuation_kerning(&self, left: &mut Glyph, right: &mut Glyph) {
        if left.punctuation_half == PunctuationHalf::Absent
            || right.punctuation_half == PunctuationHalf::Absent
        {
            return;
        }
        let (Some(l), Some(r)) = (self.faces().get(left.face), self.faces().get(right.face)) else {
            return;
        };
        let Some(closed) =
            crate::lines::kerned_pair(left.ch, right.ch, l.east_asian_script, r.east_asian_script)
        else {
            return;
        };
        let (mark_size, mark_spacing) = match closed {
            crate::lines::KernedMark::Left => (l.size, left.run_spacing),
            crate::lines::KernedMark::Right => (r.size, right.run_spacing),
        };
        let Some(half) = self.settings.punctuation_kerning_half(
            self.east_asian_default,
            mark_size,
            mark_spacing,
        ) else {
            return;
        };
        self.kern_punctuation(left, half);
        match closed {
            crate::lines::KernedMark::Left => {
                let reopen = left.punctuation_half.is_open();
                left.punctuation_half = PunctuationHalf::ClosedShortened {
                    taken: half,
                    reopen,
                };
            }
            crate::lines::KernedMark::Right => {
                left.punctuation_half = match left.punctuation_half {
                    PunctuationHalf::Open => PunctuationHalf::OpenShortened(half),
                    PunctuationHalf::Closed | PunctuationHalf::Absent => {
                        PunctuationHalf::ClosedShortened {
                            taken: half,
                            reopen: false,
                        }
                    }
                    other => other,
                };
                right.punctuation_half = PunctuationHalf::Closed;
            }
        }
    }

    /// The side that a run's East Asian hint gives the characters of Latin-1, the Latin letters
    /// outside it and Greek Extended, or `None` for a run without the hint.
    fn hinted_latin(&self, props: &RunProps) -> Option<HintedLatin> {
        self.hinted_set(props)?;
        Some(self.settings.hinted_latin(|| {
            let charset = self
                .asked_family(props.font_east_asia.as_deref(), props)
                .and_then(|family| self.table.east_asian_charset(&FamilyName::new(family)));
            HintLanguage::of(props.east_asian_script(), charset)
        }))
    }

    /// The characters that a run's East Asian hint moves into the East Asian slot, by the
    /// target's set and whether the run's East Asian face is Times New Roman, or `None` for a run
    /// without the hint.
    fn hinted_set(&self, props: &RunProps) -> Option<HintedSet> {
        if !props.east_asian_hint.unwrap_or(false) {
            return None;
        }
        self.settings.hinted_set(|| {
            self.east_asian_font(props).is_some_and(|font| {
                let family = self.fonts.layout_family(font).unwrap_or_default();
                FamilyName::new(&family).is("Times New Roman")
            })
        })
    }

    /// The font of the face that a run's East Asian font gives its text, without noting a
    /// substitution: the face that the run's East Asian characters take.
    fn east_asian_font(&self, props: &RunProps) -> Option<FontId> {
        let east_asian = props.east_asian();
        self.find(font_slot(&east_asian, true), &east_asian, Script::EastAsian)
            .map(|(chosen, _)| chosen.font)
    }

    /// Adds what the shaper draws for `ch` when it does not draw it as any other character,
    /// and gives whether it does not: a character that it leaves out adds nothing, and a
    /// variation selector joins the character before it, so that one inside its run adds
    /// nothing and one that opens its run, whose glyphs start at `start` of `out`, adds its
    /// face's missing glyph. `format_characters` notes a format character that it leaves out.
    fn push_invisible(
        &mut self,
        faces: &RunFaces,
        ch: char,
        props: &RunProps,
        start: usize,
        (out, format_characters): (&mut Vec<Glyph>, &mut FormatCharacters),
    ) -> bool {
        match self.settings.invisible(ch, props.math == Some(true)) {
            Invisible::Drawn => false,
            Invisible::Left => {
                format_characters.note(Some(ch), out.len());
                true
            }
            Invisible::Joined => {
                if out.len() == start {
                    out.extend(self.selector_glyph(faces, ch, props));
                }
                true
            }
        }
    }

    /// The glyph of a variation selector that opens its run: the missing glyph of the face of
    /// its slot, without a substitute face, with that glyph's advance.
    fn selector_glyph(&mut self, faces: &RunFaces, ch: char, props: &RunProps) -> Option<Glyph> {
        let slot = face_slot(ch, false, (props.uses_complex_formatting(), faces.hinted));
        let Some(face) = faces.of(slot, ch) else {
            self.note_slot_not_drawn(faces, props, slot);
            return None;
        };
        self.glyph(face, ch)
    }

    /// Measures one character in a face.
    #[must_use]
    /// The face of a character from the faces of its run, with the substitute face for a
    /// character that the face of its slot has no glyph for.
    fn char_face(
        &mut self,
        faces: &RunFaces,
        (ch, small, all_complex, numeric): (char, bool, bool, bool),
        props: &RunProps,
    ) -> Option<FaceIndex> {
        self.char_face_resolved(faces, (ch, small, all_complex, numeric), props, false)
            .0
    }

    fn char_face_resolved(
        &mut self,
        faces: &RunFaces,
        (ch, small, all_complex, numeric): (char, bool, bool, bool),
        props: &RunProps,
        update_sticky: bool,
    ) -> (Option<FaceIndex>, Option<FaceIndex>) {
        let clear_sticky = |shaper: &mut Self| {
            if update_sticky {
                shaper.sticky_ea_fallback = None;
                shaper.sticky_block_substitute = None;
            }
        };
        let slot = face_slot(ch, small, (all_complex, faces.hinted));
        let Some(face) = faces.of(slot, ch) else {
            clear_sticky(self);
            self.note_slot_not_drawn(faces, props, slot);
            return (None, None);
        };
        if slot == FaceSlot::Other
            && let Some(split) = faces.split.and_then(|split| split.face(ch))
        {
            clear_sticky(self);
            return (Some(split), None);
        }
        let face = self.digit_face(faces, (face, slot), numeric);
        if let Some(math_face) = faces.math_fallback
            && matches!(
                slot,
                FaceSlot::Ascii | FaceSlot::Other | FaceSlot::SmallAscii | FaceSlot::SmallOther
            )
        {
            clear_sticky(self);
            let symbol_pua = ('\u{F000}'..='\u{F0FF}').contains(&ch);
            return (
                Some(
                    if (ch.is_alphanumeric() || symbol_pua) && self.has_glyph(face, ch) {
                        face
                    } else {
                        math_face
                    },
                ),
                None,
            );
        }
        let settings = self.settings;
        if slot.is_east_asian()
            && let Some(substitute) = settings.block_substitute(|| {
                (!self.keeps_east_asian(face))
                    .then(|| {
                        let mut missed = Vec::new();
                        let found = self
                            .substitute_face(
                                &substitute::EAST_ASIAN_SUBSTITUTE,
                                slot,
                                props,
                                ch,
                                &mut missed,
                            )
                            .or_else(|| self.glyph_stand_in_face(&missed, face, slot, props, ch));
                        if found.is_none() {
                            self.record_faceless(missed);
                        }
                        found
                    })
                    .flatten()
            })
        {
            clear_sticky(self);
            return (
                Some(self.with_primary_script_rise(face, substitute, props)),
                None,
            );
        }
        if self.has_glyph(face, ch) {
            clear_sticky(self);
            return (Some(face), None);
        }
        if let Some(substitute) = settings.block_substitute(|| {
            if props.form_text == Some(true) && substitute::kept_in_form_text(ch) {
                return None;
            }
            self.sticky_block_substitute
                .filter(|&(primary, sub)| primary == face && self.has_glyph(sub, ch))
                .map(|(_, sub)| sub)
                .or_else(|| self.block_substitute(face, slot, props, ch))
        }) {
            if update_sticky {
                self.sticky_ea_fallback = None;
                self.sticky_block_substitute = Some((face, substitute));
            }
            return (
                Some(self.with_primary_script_rise(face, substitute, props)),
                None,
            );
        }
        if slot.is_east_asian() {
            let (fallback, unsticky) =
                self.east_asian_fallback(face, slot, props, ch, update_sticky);
            let chosen = fallback
                .map(|sub| self.with_primary_script_rise(face, sub, props))
                .or(Some(face));
            let unsticky = unsticky.map(|sub| self.with_primary_script_rise(face, sub, props));
            return (chosen, unsticky);
        }
        clear_sticky(self);
        (Some(face), None)
    }

    /// Applies the primary slot face's superscript or subscript vertical shift (`rise`) to a
    /// fallback or substitute face while keeping the substitute face's own script font size.
    fn with_primary_script_rise(
        &mut self,
        primary: FaceIndex,
        substitute: FaceIndex,
        props: &RunProps,
    ) -> FaceIndex {
        if props.math_script.is_some()
            || props.math == Some(true)
            || !matches!(
                props.vertical,
                Some(
                    crate::props::VerticalAlign::Superscript
                        | crate::props::VerticalAlign::Subscript
                )
            )
        {
            return substitute;
        }
        let Some(rise) = self.faces().get(primary).map(|f| f.rise) else {
            return substitute;
        };
        let Some(mut face) = self.faces().get(substitute).copied() else {
            return substitute;
        };
        if face.rise == rise {
            return substitute;
        }
        face.rise = rise;
        self.intern(&face)
    }

    /// Whether the glyph of `ch` that the face `drawn` draws sizes its line: an en or em space
    /// that the face of its slot lacks, drawn by another, a substitute face, sizes none.
    fn line_sizing(
        &self,
        faces: &RunFaces,
        (ch, small, all_complex): (char, bool, bool),
        drawn: FaceIndex,
    ) -> LineSizing {
        if !matches!(ch, '\u{2002}' | '\u{2003}') {
            return LineSizing::ByFace;
        }
        let substituted = faces
            .of(face_slot(ch, small, (all_complex, faces.hinted)), ch)
            .is_some_and(|own| own != drawn && !self.has_glyph(own, ch));
        if substituted {
            LineSizing::Nothing
        } else {
            LineSizing::ByFace
        }
    }

    /// Whether the face of the East Asian slot keeps a character that MS Mincho has, by the
    /// family whose layout its font has and the classification of its font
    /// ([`substitute::keeps_east_asian`]).
    fn keeps_east_asian(&self, face: FaceIndex) -> bool {
        let Some(font) = self.faces().get(face).map(|f| f.font) else {
            return true;
        };
        let family = self.fonts.layout_family(font).unwrap_or_default();
        substitute::keeps_east_asian(&family, self.fonts.classification(font))
    }

    /// The substitute face of `ch` that the table of substitute faces gives for `face`, which
    /// lacks it, or in a list label the label's substitute: the first of the table's faces for
    /// `ch` (its row, or its group's steps) that has it.
    fn block_substitute(
        &mut self,
        face: FaceIndex,
        slot: FaceSlot,
        props: &RunProps,
        ch: char,
    ) -> Option<FaceIndex> {
        if props.form_text == Some(true) && substitute::kept_in_form_text(ch) {
            return None;
        }
        let font = self.faces().get(face)?.font;
        let family = self.fonts.layout_family(font).unwrap_or_default();
        let latin = latin_substitutes(slot, ch);
        let class = self.fonts.classification(font);
        let substitutes = block_substitutes((&family, class), (ch, latin), self.label);
        let mut missed = Vec::new();
        for substitute in &substitutes {
            if let Some(found) = self.substitute_face(substitute, slot, props, ch, &mut missed) {
                return Some(found);
            }
        }
        if let Some(found) = self.glyph_stand_in_face(&missed, face, slot, props, ch) {
            return Some(found);
        }
        self.record_faceless(missed);
        None
    }

    /// The face of the caller's fonts that draws `ch` of `slot` for the first family of
    /// `missed`, the target's substitutes for it that the caller has no face of, that the
    /// target has ([`Fonts::glyph_stand_in`]), with the run's properties of that slot and the
    /// family's name, so that the warnings name the family that it stands in for. `face` is the
    /// face that lacks the character, whose PANOSE class the stand-in takes first.
    fn glyph_stand_in_face(
        &mut self,
        missed: &[(String, FaceStyle)],
        face: FaceIndex,
        slot: FaceSlot,
        props: &RunProps,
        ch: char,
    ) -> Option<FaceIndex> {
        let like = self
            .faces()
            .get(face)
            .and_then(|f| self.fonts.classification(f.font));
        let (base, script) = match slot {
            FaceSlot::Complex | FaceSlot::SmallComplex => (props.complex_script(), Script::Complex),
            FaceSlot::EastAsian | FaceSlot::SmallEastAsian => (props.east_asian(), Script::Latin),
            _ => (props.clone(), Script::Latin),
        };
        let style = (base.bold.unwrap_or(false), base.italic.unwrap_or(false));
        let (family, chosen) = missed.iter().find_map(|(name, _)| {
            let chosen = self.fonts.glyph_stand_in(
                &FamilyName::new(name),
                ch,
                (like, slot.is_east_asian()),
                style,
            )?;
            Some((name.clone(), chosen))
        })?;
        let named = Some(FontRef::Name(family));
        let other = RunProps {
            font_ascii: named.clone(),
            font_hansi: named,
            font_cs: None,
            ..base
        };
        let small = slot.is_small();
        Some(self.face_of_chosen(
            &other,
            (true, small),
            script,
            (chosen, FaceOrigin::Fallback),
        ))
    }

    /// The face of the family `family` for `ch` of `slot`, with the run's properties of that
    /// slot, when the caller has the family and it has a glyph for `ch`.
    fn substitute_face(
        &mut self,
        family: &FamilyName,
        slot: FaceSlot,
        props: &RunProps,
        ch: char,
        missed: &mut Vec<(String, FaceStyle)>,
    ) -> Option<FaceIndex> {
        let (base, script) = match slot {
            FaceSlot::Complex | FaceSlot::SmallComplex => (props.complex_script(), Script::Complex),
            FaceSlot::EastAsian | FaceSlot::SmallEastAsian => (props.east_asian(), Script::Latin),
            _ => (props.clone(), Script::Latin),
        };
        let (bold, italic) = (base.bold.unwrap_or(false), base.italic.unwrap_or(false));
        let chosen = self.fallback_family_face(family, bold, italic, missed)?;
        self.fonts.glyph(chosen.font, ch)?;
        let named = Some(FontRef::Name(family.as_str().to_owned()));
        let other = RunProps {
            font_ascii: named.clone(),
            font_hansi: named,
            font_cs: None,
            ..base
        };
        let small = slot.is_small();
        self.face_at(&other, true, small, script)
    }

    /// The face of a character that takes `face` from `slot`. In a run with `w:rtl`, a digit,
    /// and a full stop, comma or colon between two digits (`numeric`), takes the run's ASCII
    /// font with the complex script size, bold and italic, unless that face stands in for a
    /// font that is missing. In a run with `w:cs` alone they keep the complex script face.
    fn digit_face(
        &self,
        faces: &RunFaces,
        (face, slot): (FaceIndex, FaceSlot),
        numeric: bool,
    ) -> FaceIndex {
        if !slot.is_complex() || !numeric {
            return face;
        }
        faces
            .rtl_digits
            .filter(|&ascii| self.faces().get(ascii).is_some_and(|f| !f.standing.font))
            .unwrap_or(face)
    }

    /// Whether the font of a face has a glyph for a character.
    fn has_glyph(&self, face: FaceIndex, ch: char) -> bool {
        self.faces()
            .get(face)
            .is_some_and(|f| self.fonts.glyph(f.font, ch).is_some())
    }

    /// The caller's face of a family that a glyph fallback looks in, in the style asked for,
    /// or none. Missing families are collected into `missed` and only recorded as faceless when
    /// no candidate in the fallback chain supplies the glyph.
    fn fallback_family_face(
        &self,
        family: &FamilyName,
        bold: bool,
        italic: bool,
        missed: &mut Vec<(String, FaceStyle)>,
    ) -> Option<ChosenFace> {
        let chosen = self.fonts.face(family, bold, italic);
        if chosen.is_none() {
            missed.push((family.as_str().to_owned(), FaceStyle::of(bold, italic)));
        }
        chosen
    }

    /// Records candidate fallback families that were missing after the entire chain failed,
    /// each with the style of the face looked for.
    fn record_faceless(&self, missed: Vec<(String, FaceStyle)>) {
        if missed.is_empty() {
            return;
        }
        let mut notes = self.notes.borrow_mut();
        for (name, style) in missed {
            note_style(&mut notes.faceless, (Some(name.clone()), vec![name]), style);
        }
    }

    /// Fallback family chain for an East Asian character missing from `primary`.
    fn east_asian_fallback_chain(&self, primary: FaceIndex) -> &'static [&'static str] {
        let family = self
            .faces()
            .get(primary)
            .and_then(|f| self.fonts.layout_family(f.font))
            .unwrap_or_default();
        east_asian_glyph_fallback(&family)
    }

    fn fallback_face_index(
        &mut self,
        props: &RunProps,
        family: &str,
        small: bool,
    ) -> Option<FaceIndex> {
        let named = Some(FontRef::Name(family.to_owned()));
        let other = RunProps {
            font_ascii: named.clone(),
            font_hansi: named,
            ..props.east_asian()
        };
        self.face_at(&other, true, small, Script::Latin)
    }

    /// The face for an East Asian character that the run's East Asian font (`primary`) has no
    /// glyph for: sticks to the immediately preceding fallback font when it carries `ch`, else
    /// tries Word's fallback list in order. Returns `(chosen, unsticky_face)` where
    /// `unsticky_face` is `Some` only when stickiness overrode an earlier fallback font.
    fn east_asian_fallback(
        &mut self,
        primary: FaceIndex,
        slot: FaceSlot,
        props: &RunProps,
        ch: char,
        update_sticky: bool,
    ) -> (Option<FaceIndex>, Option<FaceIndex>) {
        let small = slot.is_small();
        let (bold, italic) = (props.bold.unwrap_or(false), props.italic.unwrap_or(false));
        let chain = self.east_asian_fallback_chain(primary);
        let mut missed = Vec::new();
        let fresh = chain.iter().copied().find(|family| {
            self.fallback_family_face(&FamilyName::from_static(family), bold, italic, &mut missed)
                .is_some_and(|chosen| self.fonts.glyph(chosen.font, ch).is_some())
        });
        if update_sticky
            && let Some((prev_primary, prev_family)) = self.sticky_ea_fallback
            && prev_primary == primary
            && self
                .fonts
                .face(&FamilyName::from_static(prev_family), bold, italic)
                .is_some_and(|chosen| self.fonts.glyph(chosen.font, ch).is_some())
        {
            let chosen = self.fallback_face_index(props, prev_family, small);
            let unsticky = fresh
                .filter(|&f| f != prev_family)
                .and_then(|f| self.fallback_face_index(props, f, small));
            return (chosen, unsticky);
        }
        let Some(family) = fresh else {
            if update_sticky {
                self.sticky_ea_fallback = None;
            }
            if let Some(found) = self.glyph_stand_in_face(&missed, primary, slot, props, ch) {
                return (Some(found), None);
            }
            self.record_faceless(missed);
            return (None, None);
        };
        if update_sticky {
            self.sticky_ea_fallback = Some((primary, family));
        }
        (self.fallback_face_index(props, family, small), None)
    }

    pub fn glyph(&self, face: FaceIndex, ch: char) -> Option<Glyph> {
        let f = self.faces().get(face)?;
        // A soft hyphen shows the hyphen-minus when a line ends there.
        // A non-breaking hyphen shows the font's U+2011, or else its hyphen-minus, or the
        // hyphen-minus itself, as the target's quirk says.
        let shown = self.settings.shown_char(ch);
        let id = self
            .fonts
            .glyph(f.font, shown)
            .or_else(|| symbol_stand_in(ch).and_then(|c| self.fonts.glyph(f.font, c)))
            .or_else(|| {
                (shown == '\u{2011}')
                    .then(|| self.fonts.glyph(f.font, '-'))
                    .flatten()
            })
            .unwrap_or(0);
        // A display draws an n-ary operator with the larger variant of its glyph.
        let id = if f.math.large {
            self.fonts.display_variant(f.font, id).unwrap_or(id)
        } else {
            id
        };
        // A script and a script of a script draw the font's script glyphs.
        let id = f
            .math
            .script_level
            .and_then(|level| self.fonts.script_glyph(f.font, id, level))
            .unwrap_or(id);
        let advance = f.scale(i64::from(self.advance_units(f.font, ch, id)));
        let written = self.written_width(f, id);
        let mut glyph = text_glyph(
            (face, ch),
            (id, advance),
            (Length::ZERO, Length::ZERO),
            written,
        );
        glyph.fit_rounding = self.fit_rounding(&glyph, false);
        Some(glyph)
    }

    /// The italic correction of the glyph that a display draws for the n-ary operator
    /// `operator` in the face `face`, the larger variant of its glyph or else the glyph, at the
    /// face's size: how far the lower limit beside the operator starts left of the upper one.
    /// Nothing when the face's font has no `MATH` table that lists the glyph.
    pub fn italic_correction(&self, face: FaceIndex, operator: char) -> Length {
        let Some(f) = self.faces().get(face) else {
            return Length::ZERO;
        };
        let correction = self.fonts.glyph(f.font, operator).and_then(|glyph| {
            let glyph = self.fonts.display_variant(f.font, glyph).unwrap_or(glyph);
            self.fonts.italic_correction(f.font, glyph)
        });
        correction.map_or(Length::ZERO, |units| f.scale(i64::from(units)))
    }

    /// How far the limits of an integral inside a line stand from its ink, in the face `face` of
    /// the operator, at the face's size: the upper limit's baseline at most the math font's
    /// `SuperscriptBaselineDropMax` below the top of the ink, and the lower limit's at least its
    /// `SubscriptBaselineDropMin` below the bottom. Nothing when the face's font has no `MATH`
    /// table.
    pub fn limit_drops(&self, face: FaceIndex) -> Option<(Length, Length)> {
        let f = self.faces().get(face)?;
        let limits = self.fonts.math_limits(f.font)?;
        Some((
            f.scale(i64::from(limits.superscript_baseline_drop_max)),
            f.scale(i64::from(limits.subscript_baseline_drop_min)),
        ))
    }

    /// The exact math-axis shift of a display n-ary operator with ink `(low, high)` in font units
    /// at `size` when the device centers glyphs on the math axis in whole dots; zero otherwise.
    fn display_nary_exact_axis(&self, size: Length, ink: (i64, i64), em: i64) -> Length {
        if self
            .settings
            .whole_dot_math_axis_shift(size, ink, em)
            .is_some()
        {
            crate::text::decisions::exact_math_axis_shift(size, ink, em)
        } else {
            Length::ZERO
        }
    }

    /// The `(drawn, exact)` shift of a limit of an n-ary operator that a display draws with the
    /// larger variant of its glyph (`step`), whose base has the size `base`, up positive, from the
    /// ink of that variant at the size of the base. A limit over the operator rises from the top
    /// of the ink by the math font's `UpperLimitBaselineRiseMin`, and one under it drops from the
    /// bottom by `LowerLimitBaselineDropMin`. A limit beside the operator rises to the top of the
    /// ink less `SuperscriptBaselineDropMax`, or drops to the bottom less
    /// `SubscriptBaselineDropMin`. Under `BarStructureDots::GlyphBoxes`, the drawn shift takes the
    /// operator edge from its whole-dot glyph box at `base` rounded to the nearest dot plus the
    /// limit constant rounded to the nearest dot at `MathShiftSize`. Nothing for another step, or
    /// when the font that places the limit, which `font` gives with its units per em, lacks the
    /// operator or its `MATH` table.
    fn limit_shift(
        &self,
        font: &dyn Fn() -> (FontId, i64),
        step: crate::props::MathStep,
        base: Length,
    ) -> Option<(Length, Length)> {
        use crate::props::MathStep;
        let (limit, upper) = match step {
            MathStep::UpperLimit(limit) => (limit, true),
            MathStep::LowerLimit(limit) => (limit, false),
            _ => return None,
        };
        let (font, em) = font();
        let limits = self.fonts.math_limits(font)?;
        let glyph = self.fonts.glyph(font, limit.operator)?;
        let glyph = self.fonts.display_variant(font, glyph).unwrap_or(glyph);
        let (low, high) = self.font_ink(font, glyph)?;
        let ink = (i64::from(low), i64::from(high));
        let (edge, gap) = match (upper, limit.beside) {
            (true, false) => (high, limits.upper_limit_baseline_rise_min),
            (false, false) => (low, -limits.lower_limit_baseline_drop_min),
            (true, true) => (high, -limits.superscript_baseline_drop_max),
            (false, true) => (low, -limits.subscript_baseline_drop_min),
        };
        let exact_axis = self.display_nary_exact_axis(base, ink, em);
        let exact = exact_axis + (base * (i64::from(edge) + i64::from(gap))).div_round(em);
        let drawn = self.settings.bar_glyph_box(base, ink, em).map_or_else(
            || self.settings.math_drawn_step(exact),
            |(box_low, box_high)| {
                let axis_shift = self
                    .settings
                    .whole_dot_math_axis_shift(base, ink, em)
                    .unwrap_or(Length::ZERO);
                let box_edge = if upper { box_high } else { box_low };
                let pixels = self.settings.dot.count(
                    self.settings.math_shift_size(base),
                    crate::grid::Rounding::HalfUp,
                );
                let gap_i = i64::from(gap);
                let drawn_gap = self
                    .settings
                    .dot
                    .dots(gap_i.signum() * f_office_units::div_round(gap_i.abs() * pixels, em));
                axis_shift + box_edge + drawn_gap
            },
        );
        Some((drawn, exact))
    }

    /// The exact baseline target of an `undOvr` upper limit above the operator glyph `op` of a
    /// display n-ary structure with control properties `props`, matching the exact shift computed
    /// by [`Self::limit_shift`] without the operator's drawn math-axis lift.
    pub fn display_upper_limit_baseline(&mut self, op: &Glyph, props: &RunProps) -> Option<Length> {
        let base_face = self
            .face(props, true)
            .and_then(|i| self.faces().get(i).copied())?;
        let limits = self.fonts.math_limits(base_face.font)?;
        let em = i64::from(base_face.metrics.units_per_em.max(1));
        let (low, high) = self.font_ink(base_face.font, op.id)?;
        let exact_axis =
            self.display_nary_exact_axis(base_face.size, (i64::from(low), i64::from(high)), em);
        let units = i64::from(high) + i64::from(limits.upper_limit_baseline_rise_min);
        Some(base_face.rise + exact_axis + (base_face.size * units).div_round(em))
    }

    /// The size, the rise, whether it stands in a fraction, and the rest of its shift and its
    /// drawn lift, of a run with `props` in the math script `script`, whose math font is `math`
    /// (its `FontId` and units per em): its limits stand by [`Self::limit_font`], and its parts
    /// on the math axis of `math`.
    fn math_script_steps(
        &self,
        props: &RunProps,
        script: crate::props::MathScript,
        (math_font, math_em): (FontId, i64),
    ) -> (Length, Length, bool, (Length, Length)) {
        let limit_font = || self.limit_font(props, (math_font, math_em));
        let limit = |step, base| self.limit_shift(&limit_font, step, base);
        let axis = |ch, size| self.axis_shift(math_font, math_em, ch, size);
        let size = |base| self.settings.math_shift_size(base);
        let round = |shift| self.settings.math_drawn_step(shift);
        let drawn = look::DrawnSteps {
            size: &size,
            round: &round,
        };
        math_size_and_rise(props, script, self.settings.dot, drawn, &limit, &axis)
    }

    /// The font, with its units per em, that places a limit of a display's n-ary operator in a
    /// run with `props` whose math font is `own`: `own` when it has a `MATH` table, and else, as
    /// for a run of normal text in a font of text, the equation's math font where the target's
    /// `LimitFont` takes it.
    fn limit_font(&self, props: &RunProps, own: (FontId, i64)) -> (FontId, i64) {
        let own_has_table = self.fonts.math_limits(own.0).is_some();
        self.settings.limit_font((own, own_has_table), || {
            self.math_font_base(props)
                .map(|(font, metrics)| (font, i64::from(metrics.units_per_em.max(1))))
        })
    }

    /// The vertical shift (up positive) that centers the glyph of `ch` in the font `font` (with
    /// `em` units per em, at `size`) on the math axis: the drawn shift (whole-dot box shift on
    /// Word for Windows) and the exact shift (`axis - middle`) that keeps the line's ink room
    /// unchanged.
    fn axis_shift(
        &self,
        font: FontId,
        em: i64,
        ch: char,
        size: Length,
    ) -> Option<(Length, Length)> {
        let glyph = self.fonts.glyph(font, ch)?;
        let (low, high) = self.font_ink(font, glyph)?;
        let ink = (i64::from(low), i64::from(high));
        let exact = crate::text::decisions::exact_math_axis_shift(size, ink, em);
        let drawn = self
            .settings
            .whole_dot_math_axis_shift(size, ink, em)
            .unwrap_or(exact);
        Some((drawn, exact))
    }

    /// Builds the equation metadata for a resolved run face.
    fn math_face(&self, props: &RunProps, in_fraction: bool, font: FontId, em: i64) -> MathFace {
        MathFace {
            role: if props.math == Some(true) {
                face::MathRole::Equation
            } else {
                face::MathRole::Plain
            },
            outer: if props.math.is_none() {
                crate::props::EquationOuter::Outside
            } else {
                match props.math_script.map(crate::props::MathScript::outer) {
                    Some(
                        role @ (crate::props::EquationOuter::FirstBg
                        | crate::props::EquationOuter::FirstBorder
                        | crate::props::EquationOuter::Following),
                    ) => role,
                    _ => crate::props::EquationOuter::Inside,
                }
            },
            in_fraction,
            large: props
                .math_script
                .is_some_and(crate::props::MathScript::is_large),
            operator: if props
                .math_script
                .is_some_and(crate::props::MathScript::is_nary)
            {
                face::MathOperatorKind::Nary
            } else {
                face::MathOperatorKind::Ordinary
            },
            size_match: if Self::is_off_equation_size(props) {
                face::MathSizeMatch::OffEquationSize
            } else {
                face::MathSizeMatch::Matched
            },
            space_size: if props.math == Some(true)
                && props
                    .math_script
                    .is_none_or(|s| s.style() < crate::props::MathStyle::Script)
            {
                props
                    .math_space_size
                    .as_deref()
                    .and_then(crate::props::MathSpaceSize::half_points)
                    .filter(|&half_points| half_points > 0)
                    .and_then(Length::from_half_points)
                    .unwrap_or(Length::ZERO)
            } else {
                Length::ZERO
            },
            script_level: (props.math != Some(false))
                .then_some(props.math_script)
                .flatten()
                .filter(|script| script.shifted_at(props.drawn_half_points()))
                .and_then(|script| script.style().script_level()),
            room: self.math_room(props, in_fraction, font, em),
            phantom: props.phantom.unwrap_or(false),
            delimiter: props.math_script.map_or(
                crate::props::MathDelimiter::None,
                crate::props::MathScript::delimiter_role,
            ),
            shift_rest: Length::ZERO,
            place: if props
                .math_script
                .and_then(crate::props::MathScript::axis_character)
                .is_some()
            {
                face::MathPlace::OnAxis
            } else {
                face::MathPlace::Shifted
            },
            drawn_lift: Length::ZERO,
            room_limit: RoomLimit::default(),
        }
    }

    /// Whether `props` is a math run whose full size differs from the equation's outermost
    /// control size.
    fn is_off_equation_size(props: &RunProps) -> bool {
        props.math == Some(true)
            && props
                .math_space_size
                .as_deref()
                .and_then(crate::props::MathSpaceSize::half_points)
                .is_some_and(|eq_hp| eq_hp > 0 && eq_hp != props.drawn_half_points())
    }

    /// How the line gives a run its room: a display's n-ary operator drawn with the larger
    /// variant of its glyph, a run in a limit over or under it, a part of a fraction
    /// (`in_fraction`) of an inline equation, and on a target whose quirk variant is
    /// `DisplayFractionRoom::Ink` a part of a fraction of a display, the room of their ink with
    /// the `MathLeading` of the math font `font`, with `em` units per em, at the size of the
    /// equation above it, when the font has a `MATH` table; a part of a fraction of an inline
    /// equation in a font without one, the room of its ink below the line; on a target
    /// whose quirk variant is `ScriptRoom::Ink` a superscript or a subscript outside a
    /// fraction, of an inline equation or a display, the room of its font's lines and of its
    /// ink with the same `MathLeading` above it; and a math run whose full size differs from
    /// the equation's outermost control size, the room of its ink with the same `MathLeading`.
    /// A run in a font without a `MATH` table, such as a run of normal text, takes the
    /// `MathLeading` of the equation's math font where the target's `LeadingFont` says.
    fn math_room(&self, props: &RunProps, in_fraction: bool, font: FontId, em: i64) -> MathRoom {
        let operator = props
            .math_script
            .is_some_and(|s| s.is_display() && (s.is_large() || s.in_limit()));
        let part = math_ink_below(props, in_fraction);
        let script = props
            .math_script
            .is_some_and(crate::props::MathScript::in_script);
        let off_equation_size = Self::is_off_equation_size(props);
        self.settings.math_room(
            (operator, part, in_fraction, script, off_equation_size),
            (
                || self.math_leading(props, font, em),
                || {
                    self.math_font_base(props).and_then(|(math_font, metrics)| {
                        let em = i64::from(metrics.units_per_em.max(1));
                        self.math_leading(props, math_font, em)
                    })
                },
            ),
        )
    }

    /// The `MathLeading` of the math font `font`, with `em` units per em, at the size of the
    /// equation of a run with `props`; none for a font without a `MATH` table.
    fn math_leading(&self, props: &RunProps, font: FontId, em: i64) -> Option<Length> {
        let size = props
            .math_script
            .and_then(|script| script.steps_with_control_sizes().next())
            .and_then(|(_, size)| size)
            .filter(|half_points| *half_points > 0)
            .and_then(Length::from_half_points)
            .unwrap_or_else(|| full_size(props));
        self.fonts
            .math_limits(font)
            .map(|limits| (size * i64::from(limits.math_leading)).div_round(em))
    }

    /// The `MathLeading` of the math font of a run with `props` at the size of its equation;
    /// none for a font without a `MATH` table.
    pub fn equation_leading(&mut self, props: &RunProps) -> Option<Length> {
        let face = self.face(props, true)?;
        let f = self.faces().get(face)?;
        let (font, em) = (f.font, i64::from(f.metrics.units_per_em.max(1)));
        self.math_leading(props, font, em)
    }

    /// Whether the font of `face` has a `MATH` table.
    pub(crate) fn has_math_table(&self, face: FaceIndex) -> bool {
        self.faces()
            .get(face)
            .is_some_and(|f| self.fonts.math_limits(f.font).is_some())
    }

    /// The `MathLeading` of the math font of `face` at the face's own size; none for a font
    /// without a `MATH` table.
    pub fn own_size_leading(&self, face: FaceIndex) -> Option<Length> {
        let f = self.faces().get(face)?;
        let em = i64::from(f.metrics.units_per_em.max(1));
        self.fonts
            .math_limits(f.font)
            .map(|limits| (f.size * i64::from(limits.math_leading)).div_round(em))
    }

    /// Whether the content of a delimiter whose character draws `glyph` counts as a subformula:
    /// whether its `need` reaches the font's `DelimitedSubFormulaMinHeight` at the glyph's size.
    pub fn counts_as_sub_formula(&self, glyph: &Glyph, need: Length) -> bool {
        self.faces().get(glyph.face).is_some_and(|f| {
            let em = i64::from(f.metrics.units_per_em.max(1));
            self.fonts.math_limits(f.font).is_some_and(|limits| {
                need >= (f.size * i64::from(limits.delimited_sub_formula_min_height)).div_round(em)
            })
        })
    }

    /// Draws `glyph`, a character of a delimiter that grows around content whose ink needs
    /// `need` about the math axis (twice the larger of its ink above and below the axis): the
    /// first vertical variant of the character's glyph in the font's `MATH` table whose height
    /// reaches the larger of `need` times `params::MATH_DELIMITER_SHARE` and `need` less
    /// `params::MATH_DELIMITER_SHORTFALL` at the glyph's size, with the middle of its ink on the
    /// axis, to the nearest dot, and the room of its ink as drawn, with `leading` above it. When
    /// no variant reaches that height, the glyph's assembly in the table, stacked for it, as
    /// [`GrownGlyph::parts`] says; without one, the tallest variant. A glyph whose font has no
    /// vertical variants of it stays as it is. Where the chosen variant is the base glyph, a
    /// script keeps its script glyph.
    ///
    /// A delimiter nested in the content whose need is `nested` makes the variant reach
    /// `params::MATH_NESTED_DELIMITER_GROWTH` times the height that `nested` alone asks, when
    /// that is taller.
    pub fn grow(
        &mut self,
        glyph: &mut Glyph,
        (need, nested): (Length, Length),
        leading: Length,
    ) -> GrownGlyph {
        let sub_formula = self.counts_as_sub_formula(glyph, need);
        let mut grown = GrownGlyph {
            sub_formula,
            parts: Vec::new(),
        };
        let Some(f) = self.faces().get(glyph.face).copied() else {
            grown.sub_formula = false;
            return grown;
        };
        let em = i64::from(f.metrics.units_per_em.max(1));
        let Some(base) = self.fonts.glyph(f.font, glyph.ch) else {
            return grown;
        };
        let (growth, growth_of) = crate::params::MATH_NESTED_DELIMITER_GROWTH;
        let least = least_height(f.size, need)
            .max((least_height(f.size, nested) * growth).div_round(growth_of));
        let least = f_office_units::div_round(least.units() * em, f.size.units().max(1));
        let least = i32::try_from(least.max(0)).unwrap_or(i32::MAX);
        let Some((variant, reached)) = self.fonts.vertical_variant(f.font, base, least) else {
            return grown;
        };
        let stack = (!reached)
            .then(|| {
                self.fonts.glyph_construction(
                    f.font,
                    base,
                    f_office_fonts::StretchDirection::Vertical,
                )
            })
            .flatten()
            .and_then(|construction| {
                vertical_assembly::stacked(
                    &construction.assembly,
                    least,
                    construction.min_connector_overlap,
                )
            });
        if let Some(stack) = stack {
            grown.parts = self.draw_assembly(glyph, &f, &stack, leading);
            return grown;
        }
        let id = if variant == base { glyph.id } else { variant };
        let Some((low, high)) = self.font_ink(f.font, id) else {
            return grown;
        };
        // The glyph stands in whole dots, as a delimiter of base glyphs does, while the line's
        // ink room keeps the exact axis-centered shift.
        let ink = (i64::from(low), i64::from(high));
        let exact_by = crate::text::decisions::exact_math_axis_shift(f.size, ink, em);
        let by = self
            .settings
            .whole_dot_math_axis_shift(f.size, ink, em)
            .unwrap_or(exact_by);
        let mut drawn = f;
        let exact_rise = self.settings.dot.snap(f.rise + exact_by);
        let drawn_rise = self.settings.dot.snap(f.rise + by);
        drawn.rise = exact_rise;
        drawn.raised = exact_rise;
        drawn.math.room = MathRoom::Ink { leading };
        drawn.math.stand_at_own_place(face::MathPlace::Own);
        drawn.math.drawn_lift = drawn_rise - exact_rise;
        self.draw_variant(glyph, (f, drawn), id);
        grown
    }

    /// Grows an n-ary operator `glyph` (`m:nary` with `m:grow` on) to the vertical variant that
    /// the target picks for the ink `(low, high)` of its element: the one that covers the ink
    /// (`NaryGrowth::Cover`), or the first whose height reaches the least height of the
    /// element's need, twice the larger of its ink above and below the math axis at the
    /// operator's size. Returns the grown glyph's ink bounds, limit shifts, and italic
    /// correction when a taller vertical variant is chosen.
    pub fn grow_nary_operator(
        &mut self,
        glyph: &mut Glyph,
        props: &RunProps,
        (low, high): (Length, Length),
        display: bool,
    ) -> Option<GrownNary> {
        let base_face = self
            .face(props, true)
            .and_then(|i| self.faces().get(i).copied())?;
        let old_face = self.faces().get(glyph.face).copied()?;
        let base = self.fonts.glyph(base_face.font, glyph.ch)?;
        let limits = self.fonts.math_limits(base_face.font)?;
        let em = i64::from(base_face.metrics.units_per_em.max(1));
        let base_y = self.settings.dot.snap(base_face.rise);
        // A display grows its operator from the variant that it draws without growth.
        let first = display
            .then(|| self.fonts.display_variant(base_face.font, base))
            .flatten();
        let (axis, axis_em) = crate::params::MATH_AXIS_HEIGHT;
        let axis = base_y + (base_face.size * axis).div_round(axis_em);
        let need = (high - axis).max(axis - low) * 2;
        let variant = match self.settings.nary_least_height(need) {
            None => self.covering_vertical_variant(&base_face, base, first, (low, high))?,
            Some(least) => self.reaching_vertical_variant(&base_face, base, first, least)?,
        };
        if variant == base || variant == glyph.id {
            if display {
                self.center_ungrown_display_nary(glyph, (&old_face, &base_face), em);
            }
            return None;
        }
        let (v_low, v_high) = self.font_ink(base_face.font, variant)?;
        let leading = self
            .math_leading(props, base_face.font, em)
            .unwrap_or(Length::ZERO);
        let mut drawn = base_face;
        let exact_axis =
            self.display_nary_exact_axis(base_face.size, (i64::from(v_low), i64::from(v_high)), em);
        let exact_op = base_face.rise + exact_axis;
        let exact_rise = self.settings.dot.snap(exact_op);
        let op_y = self.nary_operator_y(&base_face, (v_low, v_high), em, base_y);
        drawn.rise = exact_rise;
        drawn.raised = exact_rise;
        drawn.math.shift_rest = exact_op - exact_rise;
        drawn.math.drawn_lift = op_y - exact_rise;
        drawn.math.room = MathRoom::Ink { leading };
        self.draw_variant(glyph, (old_face, drawn), variant);
        let italic_correction = self
            .fonts
            .italic_correction(base_face.font, variant)
            .map_or(Length::ZERO, |u| base_face.scale(i64::from(u)));
        Some(GrownNary {
            low: base_y + base_face.scale(i64::from(v_low)),
            high: base_y + base_face.scale(i64::from(v_high)),
            exact_axis,
            upper_rise: base_face.scale(i64::from(limits.upper_limit_baseline_rise_min)),
            lower_drop: base_face.scale(i64::from(limits.lower_limit_baseline_drop_min)),
            sup_drop: base_face.scale(i64::from(limits.superscript_baseline_drop_max)),
            sub_drop: base_face.scale(i64::from(limits.subscript_baseline_drop_min)),
            italic_correction,
        })
    }

    fn center_ungrown_display_nary(
        &mut self,
        glyph: &mut Glyph,
        (old_face, base_face): (&Face, &Face),
        em: i64,
    ) {
        let Some((v_low, v_high)) = self.font_ink(base_face.font, glyph.id) else {
            return;
        };
        let ink = (i64::from(v_low), i64::from(v_high));
        let Some(by) = self
            .settings
            .whole_dot_math_axis_shift(base_face.size, ink, em)
        else {
            return;
        };
        let exact_axis = crate::text::decisions::exact_math_axis_shift(base_face.size, ink, em);
        let exact_op = base_face.rise + exact_axis;
        let exact_rise = self.settings.dot.snap(exact_op);
        let shift_rest = exact_op - exact_rise;
        let op_y = self.settings.dot.snap(base_face.rise + by);
        let drawn_lift = op_y - exact_rise;
        if exact_rise != old_face.rise
            || exact_rise != old_face.raised
            || shift_rest != old_face.math.shift_rest
            || drawn_lift != old_face.math.drawn_lift
        {
            let mut drawn = *old_face;
            drawn.rise = exact_rise;
            drawn.raised = exact_rise;
            drawn.math.shift_rest = shift_rest;
            drawn.math.drawn_lift = drawn_lift;
            self.draw_variant(glyph, (*old_face, drawn), glyph.id);
        }
    }

    fn nary_operator_y(
        &self,
        base_face: &Face,
        (v_low, v_high): (i32, i32),
        em: i64,
        base_y: Length,
    ) -> Length {
        self.settings
            .whole_dot_math_axis_shift(base_face.size, (i64::from(v_low), i64::from(v_high)), em)
            .map_or(base_y, |by| self.settings.dot.snap(base_face.rise + by))
    }

    /// Smallest vertical variant of `base`, from `first` on when it is given, whose ink at
    /// `face`'s baseline covers `(low, high)` within the font's limit-gap tolerance, or the
    /// tallest variant if none covers both bounds.
    fn covering_vertical_variant(
        &self,
        face: &Face,
        base: u32,
        first: Option<u32>,
        (low, high): (Length, Length),
    ) -> Option<u32> {
        let base_y = self.settings.dot.snap(face.rise);
        let (low_slack, high_slack) =
            self.fonts
                .math_limit_gaps(face.font)
                .map_or((Length::ZERO, Length::ZERO), |g| {
                    (
                        face.scale(i64::from(g.lower_limit_gap_min)),
                        face.scale(i64::from(g.upper_limit_gap_min)),
                    )
                });
        let mut least = 0;
        let mut previous = None;
        let mut first = first;
        loop {
            let (variant, reached) = match first.take() {
                Some(variant) => (variant, true),
                None => self.fonts.vertical_variant(face.font, base, least)?,
            };
            if !reached || previous == Some(variant) {
                return Some(variant);
            }
            let Some((v_low, v_high)) = self.font_ink(face.font, variant) else {
                return Some(variant);
            };
            if base_y + face.scale(i64::from(v_low)) - low_slack <= low
                && base_y + face.scale(i64::from(v_high)) + high_slack >= high
            {
                return Some(variant);
            }
            previous = Some(variant);
            least = least.max(v_high.saturating_sub(v_low)).saturating_add(2);
        }
    }

    /// The first vertical variant of `base` whose height reaches `least` at `face`'s size, or
    /// else the tallest one, and `first` instead when it is given and its ink is taller.
    fn reaching_vertical_variant(
        &self,
        face: &Face,
        base: u32,
        first: Option<u32>,
        least: Length,
    ) -> Option<u32> {
        let em = i64::from(face.metrics.units_per_em.max(1));
        let least = f_office_units::div_round(least.units() * em, face.size.units().max(1));
        let least = i32::try_from(least.max(0)).unwrap_or(i32::MAX);
        let (variant, _) = self.fonts.vertical_variant(face.font, base, least)?;
        let height = |id| self.font_ink(face.font, id).map(|(low, high)| high - low);
        Some(match first {
            Some(first) if height(first) > height(variant) => first,
            _ => variant,
        })
    }

    /// The horizontal and vertical gaps of a skewed fraction at the size of `face`, from the
    /// font's `MATH` table (`SkewedFractionHorizontalGap` and `SkewedFractionVerticalGap`);
    /// none for a font without them.
    pub fn skewed_fraction_gaps(&self, face: FaceIndex) -> Option<(Length, Length)> {
        let f = self.faces().get(face)?;
        let gaps = self.fonts.math_skewed_fraction(f.font)?;
        Some((
            f.scale(i64::from(gaps.horizontal_gap)),
            f.scale(i64::from(gaps.vertical_gap)),
        ))
    }

    /// The baseline drop/rise and ink gap minimums for a lower or upper limit structure at the
    /// size of `props`, from the font's `MATH` table: `(baseline_min, gap_min)`, the same pair at
    /// the size used for drawn shifts (`MathShiftSize`), and the face's baseline rise, or none for
    /// a font without `MATH` limit constants.
    pub fn limit_lengths(
        &mut self,
        props: &RunProps,
        lower: bool,
    ) -> Option<(Length, Length, Length, Length, Length)> {
        let face = self.face(props, true)?;
        let f = self.faces().get(face).copied()?;
        let limits = self.fonts.math_limits(f.font)?;
        let gaps = self.fonts.math_limit_gaps(f.font);
        let em = i64::from(f.metrics.units_per_em.max(1));
        let sized = self.settings.math_shift_size(f.size);
        let (baseline_units, gap_units) = if lower {
            (
                i64::from(limits.lower_limit_baseline_drop_min),
                i64::from(gaps.map_or(0, |g| g.lower_limit_gap_min)),
            )
        } else {
            (
                i64::from(limits.upper_limit_baseline_rise_min),
                i64::from(gaps.map_or(0, |g| g.upper_limit_gap_min)),
            )
        };
        Some((
            f.scale(baseline_units),
            f.scale(gap_units),
            (sized * baseline_units).div_round(em),
            (sized * gap_units).div_round(em),
            f.rise,
        ))
    }

    /// Sizes and places `glyph`, the fraction slash (`U+2044`) of a linear or skewed fraction,
    /// about the math axis `axis` (above the line's baseline), where `(above, below)` carries the
    /// fraction's vertical span (`above + below`, from the numerator's ink top down to the
    /// denominator's ink bottom).
    ///
    /// Chooses the largest vertical variant of the slash whose advance measurement does not exceed
    /// `above + below` (falling back to the first/base variant when every variant is taller). For
    /// a linear fraction, centers the variant's ink vertically on `axis` and keeps the base
    /// glyph's line room when the base glyph is drawn. For a skewed fraction, splits the variant's
    /// ink height about `axis` in the ratio of `above` to `below` and takes the room of its ink
    /// with `leading` above it.
    pub fn place_fraction_slash(
        &mut self,
        glyph: &mut Glyph,
        axis: Length,
        (above, below): (Length, Length),
        skewed: bool,
        leading: Length,
    ) {
        let Some(f) = self.faces().get(glyph.face).copied() else {
            return;
        };
        let em = i64::from(f.metrics.units_per_em.max(1));
        let Some(base) = self.fonts.glyph(f.font, glyph.ch) else {
            return;
        };
        let span = above + below;
        let span_units = (span.units() * em).div_euclid(f.size.units().max(1));
        let span_units = i32::try_from(span_units.max(0)).unwrap_or(i32::MAX);
        let id = self
            .fonts
            .glyph_construction(f.font, base, f_office_fonts::StretchDirection::Vertical)
            .and_then(|construction| {
                construction
                    .variants
                    .iter()
                    .rev()
                    .find(|&&(_, height)| height <= span_units)
                    .or_else(|| construction.variants.first())
                    .map(|&(variant, _)| if variant == base { glyph.id } else { variant })
            })
            .unwrap_or(glyph.id);
        let Some((low, high)) = self.font_ink(f.font, id) else {
            return;
        };
        let middle = (f.size * (i64::from(low) + i64::from(high))).div_round(2 * em);
        let target_mid = if skewed && span > Length::ZERO {
            let slash_h = (f.size * (i64::from(high) - i64::from(low))).div_round(em);
            let shift = f_office_units::div_round_i128(
                i128::from(slash_h.units()) * i128::from((above - below).units()),
                2 * i128::from(span.units()),
            );
            axis + Length::from_units(i64::try_from(shift).unwrap_or(0))
        } else {
            axis
        };
        let mut grown = f;
        grown.rise = self.settings.dot.snap(target_mid - middle);
        grown.math.stand_at_own_place(face::MathPlace::Own);
        if skewed || id != glyph.id {
            grown.raised = grown.rise;
            grown.math.room = MathRoom::Ink { leading };
        }
        self.draw_variant(glyph, (f, grown), id);
    }

    /// Whether `glyph`, a character of a delimiter, draws a taller vertical variant than its
    /// character's base glyph, as [`Self::grow`] makes a grown delimiter do: its glyph is
    /// neither the base glyph nor that glyph's script glyph.
    pub fn draws_grown_glyph(&self, glyph: &Glyph) -> bool {
        let Some(f) = self.faces().get(glyph.face) else {
            return false;
        };
        let Some(base) = self.fonts.glyph(f.font, glyph.ch) else {
            return false;
        };
        let script = f
            .math
            .script_level
            .and_then(|level| self.fonts.script_glyph(f.font, base, level));
        glyph.id != base && Some(glyph.id) != script
    }

    /// Draws `glyph`, of the face `own`, as the glyph `id` of the same font in the face `drawn`:
    /// its advance changes by the difference of the two glyphs' advances at the size of `own`.
    fn draw_variant(&mut self, glyph: &mut Glyph, (own, drawn): (Face, Face), id: u32) {
        let advance = |id| own.scale(i64::from(self.fonts.advance(own.font, id).unwrap_or(0)));
        glyph.advance += advance(id) - advance(glyph.id);
        glyph.written = self.written_width(&own, id);
        glyph.id = id;
        glyph.face = self.intern(&drawn);
    }

    /// How many glyphs [`Self::measure`] makes for `text` with `props`.
    #[cfg(test)]
    pub fn count(&mut self, props: &RunProps, text: &str) -> usize {
        let mut glyphs = Vec::new();
        self.measure(props, text, &mut glyphs);
        glyphs.len()
    }

    /// Whether the East Asian font of the document defaults `defaults` is a font made for East
    /// Asian text. A theme font counts, also one that the theme leaves without a face; a font
    /// name counts when its own face, or the face that stands for it, covers an East Asian code
    /// page, or when the caller has neither and the font table's entry names an East Asian
    /// character set. No font, a Latin face and a name that no font has do not count.
    /// Whether `defaults` names an East Asian font or East Asian theme slot in `w:eastAsia` /
    /// `w:eastAsiaTheme`, and whether it is a theme slot or a literal East Asian font name.
    pub(crate) fn east_asian_default_kind(&self, defaults: &RunProps) -> EastAsianDefault {
        let Some(slot) = defaults.font_east_asia.as_deref() else {
            return EastAsianDefault::None;
        };
        if matches!(slot, FontRef::MinorEastAsia | FontRef::MajorEastAsia) {
            return match self.theme_family(slot, defaults.east_asian_script()) {
                Some(written) if !self.is_east_asian_family(written) => EastAsianDefault::None,
                _ => EastAsianDefault::ThemeSlot,
            };
        }
        let Some(written) = self.default_east_asian_family(slot, defaults.east_asian_script())
        else {
            return if matches!(slot, FontRef::Name(_)) {
                EastAsianDefault::None
            } else {
                EastAsianDefault::ThemeSlot
            };
        };
        if !self.is_east_asian_family(written) {
            return EastAsianDefault::None;
        }
        if self
            .table
            .declares_east_asian_charset(&FamilyName::new(written))
            == Some(false)
        {
            EastAsianDefault::LiteralNonEastAsianCharset
        } else {
            EastAsianDefault::LiteralEastAsian
        }
    }

    /// Resolves `slot` for `w:docDefaults`'s East Asian font slot, ignoring `w:themeFontLang
    /// w:val` script overrides on `minorHAnsi` / `majorHAnsi`.
    fn default_east_asian_family<'s>(
        &'s self,
        slot: &'s FontRef,
        run: Option<EastAsianScript>,
    ) -> Option<&'s str> {
        match slot {
            FontRef::MinorLatin | FontRef::MajorLatin => self.theme().family(slot),
            _ => self.theme_family(slot, run),
        }
    }

    /// Whether a document's default run properties (`w:docDefaults`) name an East Asian font or
    /// theme slot in their East Asian font slot.
    pub(crate) fn names_east_asian_default(&self, defaults: &RunProps) -> bool {
        self.east_asian_default_kind(defaults) != EastAsianDefault::None
    }

    /// Whether the font table has an entry for the East Asian font that `defaults` name that
    /// gives it no character set, or one other than the Western `00`.
    pub(crate) fn table_names_east_asian_default(&self, defaults: &RunProps) -> bool {
        let Some(slot) = defaults.font_east_asia.as_deref() else {
            return false;
        };
        self.default_east_asian_family(slot, defaults.east_asian_script())
            .is_some_and(|written| self.table.names_beyond_western(&FamilyName::new(written)))
    }

    /// Whether `props`, the properties of a run after the cascade, take the East Asian font that
    /// `defaults`, the document's default run properties, name.
    pub(crate) fn takes_east_asian_default(&self, props: &RunProps, defaults: &RunProps) -> bool {
        let Some(slot) = defaults.font_east_asia.as_deref() else {
            return false;
        };
        let default = self.default_east_asian_family(slot, defaults.east_asian_script());
        let own = (props.font_east_asia.as_deref())
            .and_then(|own| self.theme_family(own, props.east_asian_script()));
        default
            .zip(own)
            .is_some_and(|(default, own)| FamilyName::new(default) == FamilyName::new(own))
    }

    /// Which width unit balanced spaces and East Asian auto-space use for a run with `metrics`
    /// and `props`.
    fn face_balance_width(&self, metrics: &FaceMetrics, props: &RunProps) -> face::BalanceWidth {
        if self.any_symbol_font(props).is_some() {
            face::BalanceWidth::AverageWidth
        } else if metrics.east_asian || self.run_has_east_asian_font(props) {
            face::BalanceWidth::HalfEm
        } else {
            face::BalanceWidth::AverageWidth
        }
    }

    /// Layout units per em of the synthetic bold face governing half-em balanced spaces in this
    /// run: the face's own units per em if it is synthetic bold, else the run's resolved East
    /// Asian face's units per em if that face is synthetic bold, else `None`.
    fn face_balance_bold_upm(
        &self,
        chosen: &ChosenFace,
        balance_width: face::BalanceWidth,
        props: &RunProps,
    ) -> Option<u16> {
        if balance_width != face::BalanceWidth::HalfEm || props.bold != Some(true) {
            return None;
        }
        if chosen.synthetic_bold {
            return Some(chosen.metrics.layout_units_per_em().max(1));
        }
        let (ea, _) = self.find(props.font_east_asia.as_deref(), props, Script::EastAsian)?;
        ea.synthetic_bold
            .then(|| ea.metrics.layout_units_per_em().max(1))
    }

    /// Scaled character-em width of `props` for `<w:ind>` `*Chars` attributes: scales `font_size`
    /// by `w:w` through `average_width_scale` on the resolved East Asian ideograph
    /// face (falling back when the named `w:eastAsia` font lacks CJK ideographs), then adds one
    /// unscaled font unit (`font_size / units_per_em`) under `SyntheticBoldWidth::CountsAFontUnit`
    /// whenever that face is synthetically bolded.
    pub(crate) fn char_indent_face_width(&self, props: &RunProps, font_size: Length) -> Length {
        const CJK_SAMPLE: char = '\u{4E00}';
        let bold = props.bold.unwrap_or(false);
        let italic = props.italic.unwrap_or(false);
        let chosen = self
            .find(props.font_east_asia.as_deref(), props, Script::EastAsian)
            .map(|(face, _)| face)
            .filter(|face| self.fonts.glyph(face.font, CJK_SAMPLE).is_some())
            .or_else(|| {
                EAST_ASIAN_GLYPH_FALLBACK.iter().find_map(|name| {
                    let face = self.fonts.face(&FamilyName::new(*name), bold, italic)?;
                    self.fonts
                        .glyph(face.font, CJK_SAMPLE)
                        .is_some()
                        .then_some(face)
                })
            });
        let scaled = match props
            .scale
            .filter(|&percent| percent > 0 && percent != f_office_units::scale::PERCENT)
        {
            Some(percent) => {
                if let Some((n_des, avg)) = chosen.and_then(|face| {
                    self.settings
                        .average_width_scale(Some(percent), i64::from(face.metrics.average_width))
                }) {
                    let units = f_office_units::div_round_i128(
                        i128::from(font_size.units()) * i128::from(n_des),
                        i128::from(avg),
                    );
                    Length::from_units(i64::try_from(units).unwrap_or(i64::MAX))
                } else {
                    let units = f_office_units::div_round_i128(
                        i128::from(font_size.units()) * i128::from(percent),
                        i128::from(f_office_units::scale::PERCENT),
                    );
                    Length::from_units(i64::try_from(units).unwrap_or(i64::MAX))
                }
            }
            None => font_size,
        };
        let bold_extra = if bold
            && self
                .settings
                .bold_counted_unit(font_size.units(), 1)
                .is_some()
        {
            chosen
                .filter(|face| face.synthetic_bold)
                .map_or(Length::ZERO, |face| {
                    let upm = i64::from(face.metrics.layout_units_per_em().max(1));
                    Length::from_units(f_office_units::div_round(font_size.units(), upm))
                })
        } else {
            Length::ZERO
        };
        scaled + bold_extra
    }

    /// Whether a run's resolved `w:eastAsia` / `w:eastAsiaTheme` font is a concrete East Asian
    /// font (not unset, not an East Asian theme slot without a configured East Asian language,
    /// and not a non-East-Asian family).
    pub(crate) fn run_has_east_asian_font(&self, props: &RunProps) -> bool {
        let Some(slot) = props.font_east_asia.as_deref() else {
            return false;
        };
        if matches!(slot, FontRef::MinorEastAsia | FontRef::MajorEastAsia) {
            let ThemeScript::Of(Some(script)) =
                self.settings.theme_script(props.east_asian_script())
            else {
                return false;
            };
            return self
                .theme
                .family_for(slot, Some(script))
                .is_some_and(|written| self.is_east_asian_family(written));
        }
        self.theme_family(slot, props.east_asian_script())
            .is_some_and(|written| self.is_east_asian_family(written))
    }

    /// Whether the concrete family name `written` resolves to an East Asian font on the target or
    /// carries an East Asian charset in `fontTable.xml`.
    fn is_east_asian_family(&self, written: &str) -> bool {
        let family = FamilyName::new(written);
        self.face_sources(Some(written), Some(&family), Script::EastAsian)
            .filter(|source| matches!(source, FaceSource::Own(_) | FaceSource::StandIn(_)))
            .find_map(|source| self.face_of(&source, false, false))
            .map_or_else(
                || self.table.east_asian_charset(&family).is_some(),
                |chosen| chosen.metrics.east_asian,
            )
    }

    /// The family that a run's font slot asks for, with a theme font resolved.
    fn asked_family<'s>(&'s self, slot: Option<&'s FontRef>, props: &RunProps) -> Option<&'s str> {
        slot.and_then(|s| self.theme_family(s, props.east_asian_script()))
    }

    /// The family that a font reference stands for, for text whose East Asian language has the
    /// script `run`, with an East Asian theme font of an empty typeface resolved by
    /// [`ShaperSettings::theme_script`].
    fn theme_family<'s>(
        &'s self,
        font: &'s FontRef,
        run: Option<EastAsianScript>,
    ) -> Option<&'s str> {
        requested_family(self.theme(), &self.settings, font, run)
    }

    /// The face of a run's text of `script`, from the first of its [face sources] that the
    /// caller has, together with whether it came from the requested family, a stand-in, or a
    /// missing-font fallback.
    ///
    /// [face sources]: Self::face_sources
    fn find(
        &self,
        slot: Option<&FontRef>,
        props: &RunProps,
        script: Script,
    ) -> Option<(ChosenFace, FaceOrigin)> {
        let written = self.asked_family(slot, props);
        let family = written.map(FamilyName::new);
        let style = asked_style(props, takes_math_font(props, family.as_ref()));
        let (bold, italic) = (style.bold(), style.italic());
        self.face_sources(written, family.as_ref(), script)
            .find_map(|source| {
                let chosen = self.face_of(&source, bold, italic)?;
                let origin = match source {
                    FaceSource::Own(_) => FaceOrigin::Own,
                    FaceSource::StandIn(_) | FaceSource::FamilySubstitute(_) => FaceOrigin::StandIn,
                    FaceSource::Fallback(_) => FaceOrigin::Fallback,
                };
                Some((chosen, origin))
            })
    }

    /// The face that [`Self::find`] finds, or none, which notes the family as one without a
    /// face.
    fn find_noted(
        &mut self,
        slot: Option<&FontRef>,
        props: &RunProps,
        script: Script,
    ) -> Option<(ChosenFace, FaceOrigin)> {
        let written = self.asked_family(slot, props);
        let style = self.slot_style(slot, props);
        let key: FindKey = (written.map(str::to_owned), style, script);
        let entry = if let Some(cached) = self.found_faces.get(&key) {
            cached
        } else {
            let computed = match self.find(slot, props, script) {
                Some((chosen, origin)) => FoundFace::Found(chosen, origin),
                None => FoundFace::Missing(self.asked_and_tried(slot, props, script)),
            };
            self.found_faces.entry(key).or_insert(computed)
        };
        match entry {
            FoundFace::Found(chosen, origin) => Some((*chosen, *origin)),
            FoundFace::Missing(missing) => {
                let faceless = &mut self.notes.get_mut().faceless;
                if !faceless
                    .get(missing)
                    .is_some_and(|styles| styles.contains(&style))
                {
                    note_style(faceless, missing.clone(), style);
                }
                None
            }
        }
    }

    /// The caller's face of one face source, in the style asked for or else regular; a
    /// family's substitute comes in the style asked for only.
    fn face_of(&self, source: &FaceSource, bold: bool, italic: bool) -> Option<ChosenFace> {
        match source {
            FaceSource::Own(name) | FaceSource::Fallback(name) => self
                .fonts
                .face(name, bold, italic)
                .or_else(|| self.fonts.face(name, false, false)),
            FaceSource::StandIn(name) => self
                .fonts
                .substitute(name, bold, italic)
                .or_else(|| self.fonts.substitute(name, false, false)),
            FaceSource::FamilySubstitute(name) => self.fonts.family_substitute(name, bold, italic),
        }
    }

    /// The places that a face of a run's text of `script` may come from, in the order that
    /// Word tries them: the family that the run asks for, the names that stand for it, the
    /// fallback of the script, the target's substitute of the family, the family of a
    /// suffixed font name, the fallback of a missing font, and Word's own default. `written`
    /// is the family as the run asks for it ([`Self::asked_family`]), and `family` its name.
    fn face_sources<'s>(
        &'s self,
        written: Option<&'s str>,
        family: Option<&'s FamilyName>,
        script: Script,
    ) -> impl Iterator<Item = FaceSource<'s>> + 's {
        // Text that names no font at all keeps Times New Roman, even with a theme. A font that
        // is missing gives way to Calibri in a document with a theme, and to Cambria without;
        // or, where the target decides by the font table, to the face of the script range that
        // its entry's signature names first, to Cambria when the table has no entry for it or
        // its entry's font class is roman, and to Calibri otherwise. When even
        // that font is missing, Word's own default keeps the text visible.
        let fallback = family.map_or(LAST_RESORT, |family| {
            let themed = self.theme().latin.minor.is_some();
            self.settings.missing_font_fallback(themed, family, || {
                let read =
                    family.as_str().encode_utf16().count() <= crate::params::LONGEST_READ_FONT_NAME;
                let latin_script = read
                    .then(|| self.table.latin_complex_script(family))
                    .flatten();
                (
                    self.table.entry(family),
                    self.table.symbol_charset(family),
                    latin_script,
                    read.then(|| self.table.script_range(family)).flatten(),
                )
            })
        });
        // The font table's alternate name and the first font of a list stand for the name.
        let alternate = family.and_then(|f| self.table.alternate(f));
        // A name that lists fonts with commas stands for its first font.
        let first = written
            .and_then(|f| f.split_once(','))
            .map(|(head, _)| FamilyName::new(head.trim()));
        // A missing font whose font table entry names an East Asian set gives way to that set's
        // font for East Asian and Latin text. The entry names it by its character set, or,
        // where the target reads the signature too, by the signature's code pages or the script
        // range Bopomofo, for a name that the target has no substitute of its own for. Where the
        // target reads the name too, a name without an entry and without such a substitute
        // gives what Word knows of it ([`name_set`]): a set, or a font that it stands for. The
        // East Asian text of any other missing font takes Microsoft YaHei, or, where the target
        // reads the signature, starts from the target's substitute or the fallback of a missing
        // font.
        // A named complex script font that is missing gives way to Arial for complex script
        // text, or, where the target decides by the font table, to a font by its entry; text
        // that names no font keeps Word's default.
        let complex = |family: &FamilyName| {
            self.settings
                .missing_complex_font(|| self.missing_complex_by_table(family))
        };
        let set = family.map(|family| self.missing_font_set(family));
        let passed = self.passes_alternate(family, alternate);
        let alternate = alternate.filter(|_| !passed);
        let charset = family.zip(set.as_ref()).and_then(|(family, set)| {
            let MissingFontSet::Set(set) = *set else {
                return None;
            };
            Some(charset_stand_in(family, set.set, |set_font| {
                if passed {
                    latin_alternate_face(set.set, self.table.entry(family))
                } else {
                    self.settings
                        .charset_face(set_font, set, || self.table.entry(family))
                }
            }))
        });
        let stands_for = match &set {
            Some(MissingFontSet::StandsFor(font)) => {
                Some(FaceSource::StandIn(Cow::Owned(font.clone())))
            }
            Some(
                MissingFontSet::LatinFallback | MissingFontSet::YaHei | MissingFontSet::Set(_),
            )
            | None => None,
        };
        let unset = match set {
            Some(MissingFontSet::LatinFallback | MissingFontSet::StandsFor(_)) => None,
            Some(MissingFontSet::YaHei | MissingFontSet::Set(_)) | None => Some(MISSING_EAST_ASIAN),
        };
        let of_script = match script {
            Script::EastAsian => [charset, unset],
            Script::Complex => [family.map(complex), None],
            Script::Latin | Script::ComplexOthers => [charset, None],
        };
        // Where the target draws a suffixed font name, such as Times New Roman CYR, with the
        // family before the suffix, that family stands for it.
        let base = written
            .and_then(|written| self.settings.suffixed_base(written))
            .map(|(base, _)| FamilyName::new(base));
        let own = family.map(|f| FaceSource::Own(Cow::Borrowed(f)));
        // The target's substitute of a family comes before the fallback of complex script
        // text, which it overrides whatever the font table says, and before the font of an
        // East Asian character set for the other characters of that text; it comes after the
        // fallbacks of the other scripts.
        let substitute = family.map(|f| FaceSource::FamilySubstitute(Cow::Borrowed(f)));
        let (substitute_first, substitute_last) = match script {
            Script::Complex | Script::ComplexOthers => (substitute, None),
            Script::EastAsian | Script::Latin => (None, substitute),
        };
        own.into_iter()
            .chain(alternate.map(|f| FaceSource::StandIn(Cow::Borrowed(f))))
            .chain(first.map(|f| FaceSource::StandIn(Cow::Owned(f))))
            .chain(stands_for)
            .chain(substitute_first)
            .chain(
                of_script
                    .into_iter()
                    .flatten()
                    .map(|f| FaceSource::Fallback(Cow::Owned(f))),
            )
            .chain(substitute_last)
            .chain(base.map(|f| FaceSource::StandIn(Cow::Owned(f))))
            .chain([
                FaceSource::Fallback(Cow::Owned(fallback)),
                FaceSource::Fallback(Cow::Owned(LAST_RESORT)),
            ])
    }

    /// What the font table entry or the name of the missing font `family` gives its text
    /// ([`MissingFontSet`]): the set of the entry's character set (`w:charset`); where the target
    /// reads the signature too and has no substitute of its own for the name, the set of the
    /// signature's code pages or of the script range Bopomofo; and where the target reads the
    /// name too, for a name without an entry and without such a substitute, what Word knows of
    /// the name ([`name_set`]).
    fn missing_font_set(&self, family: &FamilyName) -> MissingFontSet {
        let charset = self.table.east_asian_charset(family).map(|set| EntrySet {
            set,
            source: SetSource::CodePage,
        });
        let no_substitute = || self.fonts.family_substitute_name(family).is_none();
        self.settings.missing_font_set(
            charset,
            || {
                no_substitute()
                    .then(|| self.table.signature_set(family))
                    .flatten()
            },
            || {
                (self.table.entry(family) == FontEntry::Absent && no_substitute())
                    .then(|| name_set(family))
                    .flatten()
            },
        )
    }

    /// Whether the missing font `family` passes over its alternate name `alternate`: where its
    /// font table entry's character set (`w:charset`) names an East Asian set, the caller has the
    /// alternate, its face is not made for East Asian text and the target passes over such an
    /// alternate (`LatinAlternate`). The font then gives way to the face of the set by the
    /// entry's class ([`latin_alternate_face`]). A set that only the entry's signature gives
    /// keeps the alternate.
    fn passes_alternate(
        &self,
        family: Option<&FamilyName>,
        alternate: Option<&FamilyName>,
    ) -> bool {
        family.is_some_and(|family| self.table.east_asian_charset(family).is_some())
            && alternate.is_some_and(|alternate| {
                self.settings.passes_alternate(|| {
                    self.fonts
                        .substitute(alternate, false, false)
                        .is_some_and(|face| !face.metrics.east_asian)
                })
            })
    }

    /// The font of the complex script text of the missing font `family` where the target
    /// decides by its font table entry. Word reads the entry only of a name that a face name
    /// of the font interface of Windows holds; a longer name counts as one without an entry.
    fn missing_complex_by_table(&self, family: &FamilyName) -> FamilyName {
        let read = family.as_str().encode_utf16().count() <= crate::params::LONGEST_READ_FONT_NAME;
        let entry = if read {
            self.table.entry(family)
        } else {
            FontEntry::Absent
        };
        let script = self.table.complex_script(family);
        if script.is_none()
            && let Some(prefix) = classic_prefix_fallback(family)
        {
            return prefix;
        }
        match (entry, script) {
            (FontEntry::Class(FontClass::Roman), Some(EntryScript::Arabic)) => {
                MISSING_COMPLEX_ARABIC_SERIF
            }
            (FontEntry::Absent | FontEntry::Class(FontClass::Roman), _) => MISSING_COMPLEX_SERIF,
            (FontEntry::NoClass | FontEntry::Class(_), Some(_)) => MISSING_COMPLEX,
            (FontEntry::NoClass | FontEntry::Class(_), None) => MISSING_COMPLEX_UNNAMED,
        }
    }

    /// Notes that the characters of `slot` in a run with `props`, whose faces are `faces`, are
    /// left out ([`Self::note_not_drawn`]), once for each slot of the run: the note of a slot
    /// is the same for each of its characters.
    fn note_slot_not_drawn(&mut self, faces: &RunFaces, props: &RunProps, slot: FaceSlot) {
        let first = {
            let mut noted = faces.not_drawn.borrow_mut();
            let first = !noted.contains(&slot);
            if first {
                noted.push(slot);
            }
            first
        };
        if first {
            self.note_not_drawn(props, slot);
        }
    }

    /// Notes that the characters of `slot` in a run with `props` are left out: the caller has
    /// no face for them from any of their face sources.
    fn note_not_drawn(&mut self, props: &RunProps, slot: FaceSlot) {
        let (props, ascii, script) = slot_props(props, slot);
        let slot = font_slot(&props, ascii);
        let not_drawn = self.asked_and_tried(slot, &props, script);
        let style = self.slot_style(slot, &props);
        note_style(&mut self.notes.get_mut().not_drawn, not_drawn, style);
    }

    /// The style of the face that the font slot `slot` of a run with `props` asks for
    /// ([`asked_style`]).
    fn slot_style(&self, slot: Option<&FontRef>, props: &RunProps) -> FaceStyle {
        let family = self.asked_family(slot, props).map(FamilyName::new);
        asked_style(props, takes_math_font(props, family.as_ref()))
    }

    /// The family that the font slot `slot` of a run with `props` asks for, `None` when the run
    /// names no font, with the families that the layout tries for it in `script`, each once,
    /// in order.
    /// Returns `(asked, tried)` for an upfront font loader when the slot's primary family is not
    /// already resolved natively by `self.fonts` (such as from document-embedded fonts).
    fn need_for_slot(
        &self,
        slot: Option<&FontRef>,
        props: &RunProps,
        script: Script,
    ) -> Option<ScannedNeed> {
        let written = self.asked_family(slot, props);
        let family = written.map(FamilyName::new);
        let style = asked_style(props, takes_math_font(props, family.as_ref()));
        let primary = self.face_sources(written, family.as_ref(), script).next();
        if let Some(FaceSource::Own(name) | FaceSource::Fallback(name)) = primary
            && self
                .fonts
                .face(&name, style.bold(), style.italic())
                .is_some_and(|chosen| styled(&chosen))
        {
            return None;
        }
        let (asked, tried) = self.asked_and_tried(slot, props, script);
        Some((asked, tried, style))
    }

    fn asked_and_tried(
        &self,
        slot: Option<&FontRef>,
        props: &RunProps,
        script: Script,
    ) -> (Option<String>, Vec<String>) {
        let written = self.asked_family(slot, props);
        let family = written.map(FamilyName::new);
        let mut tried: Vec<FamilyName> = Vec::new();
        let mut push_unique = |name: FamilyName| {
            if !tried.contains(&name) {
                tried.push(name);
            }
        };
        for source in self.face_sources(written, family.as_ref(), script) {
            match &source {
                FaceSource::FamilySubstitute(name) => {
                    if let Some(sub) = self.fonts.family_substitute_name(name) {
                        push_unique(sub.clone());
                        for stand_in in self.fonts.tried_stand_ins(&sub) {
                            push_unique(stand_in);
                        }
                    }
                }
                FaceSource::Own(name) | FaceSource::StandIn(name) | FaceSource::Fallback(name) => {
                    push_unique((**name).clone());
                    for stand_in in self.fonts.tried_stand_ins(name) {
                        push_unique(stand_in);
                    }
                }
            }
        }
        let asked = written.map(str::to_owned);
        (asked, tried.iter().map(|f| f.as_str().to_owned()).collect())
    }

    /// The face of a line of text whose characters all take one face, such as a line of
    /// metafile text: the ASCII face of `props`. When there is none, the text is noted as not
    /// drawn.
    /// Adds to `out` the need of the face of a line in one face with `props`
    /// ([`Self::line_face`]), such as a line of metafile text, when the caller has no face of
    /// it in its style.
    pub(crate) fn collect_line_needs(&self, props: &RunProps, out: &mut Vec<ScannedNeed>) {
        if let Some(need) = self.need_for_slot(font_slot(props, true), props, Script::Latin) {
            push_need(out, need);
        }
    }

    pub fn line_face(&mut self, props: &RunProps) -> Option<FaceIndex> {
        let face = self.face(props, true);
        if face.is_none() {
            self.note_not_drawn(props, FaceSlot::Ascii);
        }
        face
    }

    /// The index of `face` in `faces`, which adds it when it is new.
    fn intern(&mut self, face: &Face) -> FaceIndex {
        if let Some(&index) = self.face_indices.get(face) {
            return index;
        }
        if !self.own_faces.contains(&face.font)
            && self
                .settings
                .device_width_face(|| self.fonts.target_face(face.font))
                .is_some()
        {
            self.own_faces.insert(face.font);
        }
        let index = FaceIndex(self.faces.len());
        self.faces.push(*face);
        self.face_indices.insert(*face, index);
        index
    }
}

/// The least height that a variant of a growing delimiter at `size` must reach around content
/// whose ink needs `need`: the larger of `need` times `params::MATH_DELIMITER_SHARE` and `need`
/// less `params::MATH_DELIMITER_SHORTFALL`.
/// Metrics of a grown n-ary operator variant chosen by [`Shaper::grow_nary_operator`].
#[derive(Clone, Copy, Debug)]
pub struct GrownNary {
    /// Bottom of the grown operator's ink, above the line's baseline.
    pub low: Length,
    /// Top of the grown operator's ink, above the line's baseline.
    pub high: Length,
    /// Exact math-axis shift of the grown operator variant for line ink room.
    pub exact_axis: Length,
    /// `UpperLimitBaselineRiseMin` at the operator's size.
    pub upper_rise: Length,
    /// `LowerLimitBaselineDropMin` at the operator's size.
    pub lower_drop: Length,
    /// `SuperscriptBaselineDropMax` at the operator's size.
    pub sup_drop: Length,
    /// `SubscriptBaselineDropMin` at the operator's size.
    pub sub_drop: Length,
    /// Italic correction of the grown operator variant at the operator's size.
    pub italic_correction: Length,
}

fn least_height(size: Length, need: Length) -> Length {
    let (shortfall, shortfall_em) = crate::params::MATH_DELIMITER_SHORTFALL;
    let (share, share_of) = crate::params::MATH_DELIMITER_SHARE;
    (need - (size * shortfall).div_round(shortfall_em)).max((need * share).div_round(share_of))
}

/// Whether `glyph` carries no compressible East Asian punctuation blank half under its run's
/// `east_asian_language`, effective `script`, `FontSide`, and advance relative to `face_size`:
///
/// - Stops (`，`, `。`, `、`, `．`, `：`, `；`, `！`) have no blank half when `east_asian_language`
///   is explicitly non-East-Asian.
/// - Curly quotation marks (`‘`, `’`, `“`, `”`) have a compressible blank half only when shaped on
///   the East Asian slot (`FontSide::EastAsian`), wider than half an em (full-width rather than a
///   narrow proportional quote), and in Simplified Chinese or Japanese. Under `w:wordWrap` off the
///   caller passes the High-ANSI slot as the East Asian one ([`BlankQuotes::HighAnsiToo`]).
/// - White lenticular brackets (`〖`, `〗`) have a blank half in Simplified Chinese only.
/// - Double prime quotation marks (`〝`, `〞`) have a blank half in Traditional Chinese only.
fn lacks_punctuation_half(
    (ch, side, advance): (char, FontSide, Length),
    east_asian_language: Option<crate::props::EastAsianLanguage>,
    default_script: Option<crate::props::EastAsianScript>,
    face_size: Length,
) -> bool {
    use crate::props::EastAsianLanguage::{NonEastAsian, Script};
    use crate::props::EastAsianScript::{Japanese, Simplified, Traditional};
    if east_asian_language == Some(NonEastAsian) && crate::lines::stop_mark(ch) {
        return true;
    }
    let script = match east_asian_language {
        Some(Script(s)) => Some(s),
        Some(NonEastAsian) => None,
        None => default_script,
    };
    match ch {
        '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}' => {
            side != FontSide::EastAsian
                || advance <= face_size.div_toward_zero(2)
                || !matches!(script, Some(Simplified | Japanese))
        }
        '\u{00B7}' => {
            side != FontSide::EastAsian
                || advance <= face_size.div_toward_zero(2)
                || script != Some(Simplified)
        }
        '\u{3016}' | '\u{3017}' => script != Some(Simplified),
        '\u{301D}' | '\u{301E}' => script != Some(Traditional),
        _ => false,
    }
}

/// A glyph of the document's text in the face `face` for the character `ch`: the glyph `id` of
/// the advance `advance`, drawn `offset` from its place, of the written width `written`, left to
/// right, with no spacing of its own and nothing that a line adds yet.
fn text_glyph(
    (face, ch): (FaceIndex, char),
    (id, advance): (u32, Length),
    offset: (Length, Length),
    written: Option<u16>,
) -> Glyph {
    Glyph {
        face,
        ch,
        id,
        advance,
        offset,
        spacing: Length::ZERO,
        run_spacing: Length::ZERO,
        kerning: Length::ZERO,
        auto_space: Length::ZERO,
        trailing_auto_space: Length::ZERO,
        auto_space_at_end: crate::text::AutoSpaceAtEnd::Shrinks,
        cell_lead: Length::ZERO,
        cell_trail: Length::ZERO,
        split: None,
        ea_space_shrink: Length::ZERO,
        grid_pitch: Length::ZERO,
        counted: Length::ZERO,
        fit_difference: Length::ZERO,
        fit_rounding: 0,
        fit_face: None,
        written,
        part: false,
        label: false,
        space: SpaceKind::Free,
        starts_run: false,
        no_break_space_width: face::NoBreakSpaceWidth::PlainSpace,
        left_out_before: LeftOutBefore::Nothing,
        direction: RunDirection::LeftToRight,
        side: FontSide::Open,
        place: TextPlace::default(),
        sizing: LineSizing::ByFace,
        punctuation_half: PunctuationHalf::Open,
        east_asian_language: None,
        unit_mirror: None,
        trailing_italic: face::TrailingItalic::Pending,
        math_italic: Length::ZERO,
        run_border: None,
        fit_text: None,
        phonetic_guide: PhoneticGuide::Outside,
        equation_text: EquationText::Outside,
        slash_break: SlashBreak::None,
        shaped_break: ShapedBreak::None,
        gap_island: face::GapIsland::None,
        symbol_source: None,
        unsticky_ea_face: None,
        source: face::GlyphSource::Text,
        unit_east_asia: face::UnitEastAsia::Default,
        horizontal: None,
    }
}
