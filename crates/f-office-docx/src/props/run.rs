//! Run properties (`w:rPr`): fonts, sizes, character formats and text effects.

use f_office_drawingml::color::{ColorNames, DrawColor};
use f_office_drawingml::gradient::LinearGradient;
use f_office_units::Length;
use f_office_units::scale::DRAWING_WHOLE;
use f_office_xml::NodeId;
use f_office_xml::enumeration::{Case, Values, another, own};

use super::border::{BORDER_LINE, Border, LineStyle};
use super::color::{HIGHLIGHT, Highlight, parse_color, read_text_color, read_underline_color};
use super::{Color, SetIn, overlay, read_shading};
use crate::ns::{W, W14};
use crate::on_off::{self, off_also_for_none};
use crate::reader::{PartReader, attribute};
use crate::warnings::Feature;

/// A font named directly or through the theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontRef {
    /// A font family name.
    Name(String),
    /// The theme's minor (body) Latin font.
    MinorLatin,
    /// The theme's major (heading) Latin font.
    MajorLatin,
    /// The theme's minor (body) complex script font.
    MinorBidi,
    /// The theme's major (heading) complex script font.
    MajorBidi,
    /// The theme's minor (body) East Asian font.
    MinorEastAsia,
    /// The theme's major (heading) East Asian font.
    MajorEastAsia,
}

impl FontRef {
    /// The font that the typeface of a DrawingML run names (`a:latin`, `a:cs` or `a:ea`): the
    /// theme's minor or major Latin, complex script or East Asian font for the references
    /// `+mn-lt`, `+mj-lt`, `+mn-cs`, `+mj-cs`, `+mn-ea` and `+mj-ea`, else the family of that
    /// name.
    pub(crate) fn of_typeface(face: &str) -> Self {
        match face {
            "+mn-lt" => Self::MinorLatin,
            "+mj-lt" => Self::MajorLatin,
            "+mn-cs" => Self::MinorBidi,
            "+mj-cs" => Self::MajorBidi,
            "+mn-ea" => Self::MinorEastAsia,
            "+mj-ea" => Self::MajorEastAsia,
            name => Self::Name(name.to_owned()),
        }
    }
}

/// Run properties. `None` means "not set here", so that the cascade can fill it in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunProps {
    /// The font for ASCII characters.
    pub font_ascii: Option<FontRef>,
    /// The font for other Latin characters.
    pub font_hansi: Option<FontRef>,
    /// Bold.
    pub bold: Option<bool>,
    /// Italic.
    pub italic: Option<bool>,
    /// Font size in half-points.
    pub size: Option<i64>,
    /// Exact font size when finer than half-points (e.g. chart titles scaled by `1.2 * S`).
    pub(crate) exact_size: Option<Length>,
    /// Text color.
    pub color: Option<Color>,
    /// The underline (`w:u`): its kind, or [`Underline::None`].
    pub underline: Option<Underline>,
    /// The underline color (`w:u w:color`, `w:themeColor`, `w:themeTint`, `w:themeShade`).
    /// Cascades independently of [`Self::underline`]; [`Color::Auto`] uses the run's text color.
    pub underline_color: Option<Color>,
    /// The line through the text: a single one (`w:strike`), a double one (`w:dstrike`), or
    /// none.
    pub strike: Option<Strike>,
    /// The emphasis mark at each character (`w:em`), on a target that draws it.
    pub(crate) emphasis: Option<EmphasisMark>,
    /// Whether the run belongs to a tracked change, which marks its lines in the margin: it
    /// lies in `w:ins` or `w:del`, or its `w:rPr` holds `w:rPrChange`.
    pub changed: Option<bool>,
    /// The fill behind the text (`w:shd`).
    pub shading: Option<Color>,
    /// The highlight behind the text (`w:highlight`), which covers the shading.
    pub highlight: Option<Highlight>,
    /// Show all letters as capitals.
    pub caps: Option<bool>,
    /// Show lower-case letters as smaller capitals.
    pub small_caps: Option<bool>,
    /// Superscript or subscript.
    pub vertical: Option<VerticalAlign>,
    /// The scripts of an equation that the run of the equation is in, which set its size and
    /// rise in place of `vertical`.
    pub math_script: Option<MathScript>,
    /// Whether the run is text of an equation: `Some(true)` for a math run other than normal text
    /// (`m:nor`) or a character that a structure draws itself (which asks for the upright face
    /// whatever its italic, as the italic of math is the mathematical italic letters), and
    /// `Some(false)` for normal text (`m:nor`) inside an equation (which draws as paragraph text
    /// while holding its spaces as equation spaces so justification does not stretch or break
    /// them).
    pub math: Option<bool>,
    /// How far the text is raised (positive) or lowered (negative) from the baseline
    /// (`w:position`, in half-points).
    pub position: Option<Length>,
    /// Hidden text, which is not drawn.
    pub hidden: Option<bool>,
    /// The text of a phantom of an equation that is not shown: it takes its room in the line
    /// and draws nothing.
    pub phantom: Option<bool>,
    /// The smallest font size in half-points that is kerned (`w:kern`); 0 turns kerning off.
    pub kern: Option<i64>,
    /// Extra space after each character, negative to condense (`w:spacing` in `w:rPr`).
    pub spacing: Option<Length>,
    /// The width of the characters in percent of their normal width (`w:w`).
    pub scale: Option<i64>,
    /// The line along the outline of each glyph (`w14:textOutline`).
    pub outline: Option<TextOutline>,
    /// The fill of each glyph's interior (`w14:textFill`).
    pub text_fill: Option<TextFill>,
    /// The shadow of the run's text (`w14:shadow`), when it shows.
    pub shadow: Option<TextShadow>,
    /// The glow around the run's text (`w14:glow`), when it shows.
    pub glow: Option<TextGlow>,
    /// The reflection under the run's text (`w14:reflection`), when it shows.
    pub reflection: Option<Box<TextReflection>>,
    /// Legacy WordprocessingML text shadow (`w:shadow`).
    pub legacy_shadow: Option<bool>,
    /// Legacy WordprocessingML hollow text outline (`w:outline`).
    pub legacy_outline: Option<bool>,
    /// Legacy WordprocessingML embossed text relief (`w:emboss`).
    pub emboss: Option<bool>,
    /// Legacy WordprocessingML engraved/imprinted text relief (`w:imprint`).
    pub imprint: Option<bool>,
    /// Whether the run has a reflection or a 3-D format (`w14:reflection` or `w14:props3d`),
    /// whatever their values. F-Office does not draw these effects.
    pub effect: Option<bool>,
    /// Whether standard ligatures are on (`w14:ligatures`).
    pub ligatures: Option<bool>,
    /// OpenType figure spacing (`w14:numSpacing`).
    pub num_spacing: Option<f_office_fonts::NumberSpacing>,
    /// OpenType figure form (`w14:numForm`).
    pub num_form: Option<f_office_fonts::NumberForm>,
    /// Additional OpenType run feature flags (`w14:ligatures` != `none`, `w14:cntxtAlts`,
    /// `w14:stylisticSets`) packed as presence and value bitmasks.
    pub open_type_flags: OpenTypeFlags,
    /// The font for complex script characters, such as Arabic and Hebrew (`w:rFonts w:cs`).
    pub font_cs: Option<Box<FontRef>>,
    /// The font size of complex script characters in half-points (`w:szCs`).
    pub size_cs: Option<i64>,
    /// Bold for complex script characters (`w:bCs`).
    pub bold_cs: Option<bool>,
    /// Italic for complex script characters (`w:iCs`).
    pub italic_cs: Option<bool>,
    /// Whether every character of the run takes complex script properties (`w:cs`).
    pub complex: Option<bool>,
    /// The run direction (`w:rtl`), which also selects complex script formatting.
    pub rtl: Option<bool>,
    /// For a run that shows a page number or page count that Word computes: the direction of
    /// the number, in place of `rtl`. It is that of the run of the field's code, and right
    /// to left in a header or footer. No markup sets it; the reader of fields does.
    pub field_rtl: Option<bool>,
    /// Whether the run lies in the shown result of a text form field (`FORMTEXT`). No markup
    /// sets it; the reader of fields does.
    pub form_text: Option<bool>,
    /// The font for East Asian characters, such as Chinese, Japanese and Korean
    /// (`w:rFonts w:eastAsia`).
    pub font_east_asia: Option<Box<FontRef>>,
    /// Whether the punctuation that Latin and East Asian fonts share, such as quotes and
    /// dashes, takes the East Asian font (`w:rFonts w:hint="eastAsia"`).
    pub east_asian_hint: Option<bool>,
    /// The East Asian language of the run (`w:lang w:eastAsia`), which picks the theme's font for
    /// that script and governs per-run kinsoku and hanging punctuation. An explicit non-East-Asian
    /// language (such as `en-US`) clears an inherited East Asian script.
    pub east_asian_language: Option<EastAsianLanguage>,
    /// The language of the run's Latin text (`w:lang w:val`). Runs of different languages are
    /// different text objects in Word's PDFs.
    pub lang: Option<Box<str>>,
    /// The script of the language of the run's complex script text (`w:lang w:bidi`), which
    /// decides the face of the digits of a run with `w:rtl`.
    pub bidi_script: Option<BidiScript>,
    /// The class of the run's bidi language (`w:lang w:bidi`), which decides the order of a
    /// number in a sequence of runs with `w:rtl`.
    pub bidi_class: Option<BidiLanguageClass>,
    /// Whether the text of the run uses the document character grid (`w:rPr/w:snapToGrid`);
    /// `None` means on.
    pub snap_to_grid: Option<bool>,
    /// Inline character border (`w:rPr/w:bdr`), when explicitly set at this cascade level.
    pub(crate) border: Option<Box<RunBorderSpec>>,
    /// Run fit-to-width (`w:rPr/w:fitText`), when explicitly set at this cascade level.
    pub(crate) fit_text: Option<FitText>,
    /// Whether the run opts out of proofing (`w:noProof`). Breaks Legacy cross-run pair kerning
    /// on Word for Windows when adjacent runs differ.
    pub no_proof: Option<bool>,
    /// The properties that show a feature that F-Office does not draw, which the layout warns
    /// of where the run draws text.
    pub unsupported: UnsupportedProperties,
}

/// A target width that a run (or adjacent runs sharing [`Self::id`]) fits into (`w:rPr/w:fitText`,
/// ECMA-376 Part 1, 17.3.2.14).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FitText {
    /// The target width (`w:val`). Zero disables an inherited fit-to-width.
    pub(crate) width: Length,
    /// Grouping identifier (`w:id`), defaulting to `0` when omitted; adjacent runs with the same
    /// identifier fit together into the first run's width.
    pub(crate) id: i64,
}

/// The class of a bidi language (`w:lang w:bidi`) for the order of a number in a sequence
/// of runs with `w:rtl`: the classes that the measured languages fall into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BidiLanguageClass {
    /// An Arabic language other than that of Morocco, and a run without a bidi language: a
    /// number with no letter before it is an Arabic number, and a slash joins no numbers.
    #[default]
    Arabic,
    /// Another language of a right-to-left script that is not the Hebrew script, such as
    /// Persian (`fa-IR`) and Urdu (`ur-PK`), and the Arabic of Morocco (`ar-MA`): a slash
    /// joins no numbers.
    OtherRightToLeft,
    /// Every other language, such as Hebrew (`he-IL`) and English (`en-US`): the order of
    /// UAX 9.
    Unicode,
}

impl BidiLanguageClass {
    /// The class of a language tag such as `ar-SA`. An unrecognized tag falls back to the
    /// non-Arabic right-to-left class.
    #[must_use]
    pub fn of(lang: &str) -> Self {
        let lang = lang.to_ascii_lowercase();
        match lang.split('-').next().unwrap_or_default() {
            "ar" if lang == "ar-ma" => Self::OtherRightToLeft,
            "ar" => Self::Arabic,
            "fa" | "prs" | "ur" | "ps" | "ug" | "sd" | "ku" | "syr" | "dv" => {
                Self::OtherRightToLeft
            }
            _ => Self::Unicode,
        }
    }

    /// Whether a number with no letter before it in its sequence of runs with `w:rtl` is
    /// an Arabic number, as a number after an Arabic letter.
    #[must_use]
    pub fn starts_with_arabic_number(self) -> bool {
        self == Self::Arabic
    }

    /// Whether a slash is a neutral character, which joins no two groups of digits.
    #[must_use]
    pub fn has_neutral_slash(self) -> bool {
        self != Self::Unicode
    }
}

/// The script of a bidi language (`w:lang w:bidi`), as far as a measured rule tells the
/// scripts apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BidiScript {
    /// Hebrew (`he`).
    Hebrew,
    /// A language written in the Arabic script, such as Arabic (`ar-SA`), Persian (`fa-IR`) and
    /// Central Atlas Tamazight in the Arabic script (`tzm-Arab-MA`).
    Arabic,
    /// Every other language.
    Other,
}

impl BidiScript {
    /// The script of a language tag such as `he-IL`: Hebrew for the language `he`; else by the
    /// tag's script subtag (BCP 47, four letters, such as `Arab`) where it has one, and by the
    /// language's own script where it has none.
    #[must_use]
    pub fn of(lang: &str) -> Self {
        let mut subtags = lang.split('-');
        let primary = subtags.next().unwrap_or_default();
        let script = subtags.find(|tag| {
            tag.len() == crate::params::SCRIPT_SUBTAG_LETTERS
                && tag.bytes().all(|b| b.is_ascii_alphabetic())
        });
        let arabic = match script {
            Some(script) => script.eq_ignore_ascii_case(ARABIC_SCRIPT),
            None => matches!(
                ThemeBidiScript::of(lang),
                Some(ThemeBidiScript::Complex(ARABIC_SCRIPT, _))
            ),
        };
        if primary.eq_ignore_ascii_case("he") {
            Self::Hebrew
        } else if arabic {
            Self::Arabic
        } else {
            Self::Other
        }
    }

    /// The bit of the code page of the script in the code pages of a font signature (`w:csb0`):
    /// 1255 for Hebrew and 1256 for Arabic; `None` for the other languages.
    #[must_use]
    pub(crate) fn code_page_bit(self) -> Option<u32> {
        match self {
            Self::Hebrew => Some(crate::params::HEBREW_CODE_PAGE_BIT),
            Self::Arabic => Some(crate::params::ARABIC_CODE_PAGE_BIT),
            Self::Other => None,
        }
    }
}

/// The ISO 15924 tag of the Arabic script.
const ARABIC_SCRIPT: &str = "Arab";

/// What `Theme::bidi_family` falls back to when the theme names neither `a:font` for the
/// settings' complex script nor a non-empty `a:cs` typeface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BidiFallback {
    /// No theme font (Word falls back to Times New Roman).
    None,
    /// The theme's Latin font (`a:latin` of the same minor or major slot).
    Latin,
    /// Word's built-in Windows font for the script.
    Face(&'static str),
}

/// How `w:themeFontLang w:bidi` resolves a theme's complex script font (`minorBidi` / `majorBidi`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeBidiScript {
    /// A complex script, by its ISO 15924 tag in `a:font script="..."` and its fallback when
    /// neither `a:font` nor `a:cs` supplies a typeface.
    Complex(&'static str, BidiFallback),
    /// A Latin language tag (such as `en-US` or `fr-FR`), which resolves to `a:latin`.
    Latin,
}

impl ThemeBidiScript {
    /// Resolves a `w:themeFontLang w:bidi` language tag, or `None` when empty or `x-none`.
    #[must_use]
    pub(crate) fn of(lang: &str) -> Option<Self> {
        let trimmed = lang.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("x-none") {
            return None;
        }
        let primary = trimmed
            .split('-')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let resolved = match primary.as_str() {
            "ar" | "fa" | "ur" | "ps" | "ku" | "sd" | "prs" | "ckb" => {
                Self::Complex(ARABIC_SCRIPT, BidiFallback::None)
            }
            "he" | "yi" => Self::Complex("Hebr", BidiFallback::None),
            "hi" | "mr" | "ne" | "sa" | "kok" => {
                Self::Complex("Deva", BidiFallback::Face("Mangal"))
            }
            "th" => Self::Complex("Thai", BidiFallback::Face("Angsana New")),
            "bn" | "as" => Self::Complex("Beng", BidiFallback::Face("Vrinda")),
            "ta" => Self::Complex("Taml", BidiFallback::Face("Latha")),
            "gu" => Self::Complex("Gujr", BidiFallback::Face("Shruti")),
            "kn" => Self::Complex("Knda", BidiFallback::Face("Tunga")),
            "pa" => Self::Complex("Guru", BidiFallback::Face("Raavi")),
            "te" => Self::Complex("Telu", BidiFallback::Face("Gautami")),
            "ml" => Self::Complex("Mlym", BidiFallback::Face("Kartika")),
            "or" => Self::Complex("Orya", BidiFallback::Face("Kalinga")),
            "si" => Self::Complex("Sinh", BidiFallback::Face("Iskoola Pota")),
            "vi" => Self::Complex("Viet", BidiFallback::Latin),
            "km" => Self::Complex("Khmr", BidiFallback::Face("DaunPenh")),
            "lo" => Self::Complex("Laoo", BidiFallback::Face("DokChampa")),
            "am" | "ti" => Self::Complex("Ethi", BidiFallback::Latin),
            "bo" | "dz" => Self::Complex("Tibt", BidiFallback::Face("Microsoft Himalaya")),
            "dv" => Self::Complex("Thaa", BidiFallback::Face("MV Boli")),
            "syr" => Self::Complex("Syrc", BidiFallback::None),
            "ug" => Self::Complex("Uigh", BidiFallback::None),
            _ => Self::Latin,
        };
        Some(resolved)
    }
}

/// Maps a `w:themeFontLang w:val` language tag to the ISO 15924 script tag Word looks up in
/// `theme1.xml`'s `<a:font script="..."/>` before falling back to `<a:latin>` for `majorHAnsi`
/// and `minorHAnsi`. Returns `None` for standard Latin-script languages and empty/`x-none` tags.
#[must_use]
pub(crate) fn theme_latin_script(lang: &str) -> Option<&'static str> {
    if let Some(ea) = EastAsianScript::of(lang) {
        return Some(ea.theme_name());
    }
    if let Some(ThemeBidiScript::Complex(tag, _)) = ThemeBidiScript::of(lang) {
        return Some(tag);
    }
    let trimmed = lang.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("x-none") {
        return None;
    }
    let primary = trimmed
        .split('-')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match primary.as_str() {
        "ka" => Some("Geor"),
        "hy" => Some("Armn"),
        "el" => Some("Grek"),
        "ru" | "uk" | "bg" | "be" | "mk" | "kk" | "ky" | "tg" | "sr" => Some("Cyrl"),
        "mn" => Some("Mong"),
        "my" => Some("Mymr"),
        "jv" => Some("Java"),
        "chr" => Some("Cher"),
        "iu" => Some("Cans"),
        "ii" => Some("Yiii"),
        _ => None,
    }
}

/// The theme script of an East Asian language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EastAsianScript {
    /// Japanese (`Jpan`).
    Japanese,
    /// Simplified Chinese (`Hans`).
    Simplified,
    /// Traditional Chinese, of Taiwan, Hong Kong and Macao (`Hant`).
    Traditional,
    /// Korean (`Hang`).
    Korean,
}

impl EastAsianScript {
    /// The script of a language tag such as `ja-JP`, if it is East Asian.
    #[must_use]
    pub fn of(lang: &str) -> Option<Self> {
        let lang = lang.to_ascii_lowercase();
        if lang.starts_with("ja") {
            Some(Self::Japanese)
        } else if lang.starts_with("ko") {
            Some(Self::Korean)
        } else if matches!(lang.as_str(), "zh-tw" | "zh-hk" | "zh-mo") {
            Some(Self::Traditional)
        } else if lang.starts_with("zh") {
            Some(Self::Simplified)
        } else {
            None
        }
    }

    /// The name of the script in the theme's `a:font` elements.
    #[must_use]
    pub fn theme_name(self) -> &'static str {
        match self {
            Self::Japanese => "Jpan",
            Self::Simplified => "Hans",
            Self::Traditional => "Hant",
            Self::Korean => "Hang",
        }
    }
}

/// The East Asian language setting of a run (`w:lang w:eastAsia`), distinguishing an explicit
/// non-East-Asian language (such as `en-US`, which clears an inherited East Asian script) from an
/// East Asian script.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EastAsianLanguage {
    /// An East Asian language (`ja-*`, `ko-*`, `zh-*`).
    Script(EastAsianScript),
    /// A non-East-Asian language (such as `en-US`), overriding any inherited East Asian script.
    NonEastAsian,
}

impl EastAsianLanguage {
    /// Parses a `w:lang w:eastAsia` tag such as `zh-CN` or `en-US`.
    #[must_use]
    pub fn of(lang: &str) -> Self {
        EastAsianScript::of(lang).map_or(Self::NonEastAsian, Self::Script)
    }

    /// The East Asian script, if this language is East Asian.
    #[must_use]
    pub const fn script(self) -> Option<EastAsianScript> {
        match self {
            Self::Script(script) => Some(script),
            Self::NonEastAsian => None,
        }
    }
}

/// Packed flags for `w14` OpenType run features (`w14:ligatures` 4-bit class mask, `w14:cntxtAlts`,
/// `w14:stylisticSets`) that switch a run onto OpenType stepping and bound cross-run OpenType
/// kerning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenTypeFlags(u16);

impl OpenTypeFlags {
    const LIG_SET: u16 = 1 << 0;
    const LIG_STD: u16 = Self::LIG_SET << 1;
    const LIG_CTX: u16 = Self::LIG_STD << 1;
    const LIG_HIST: u16 = Self::LIG_CTX << 1;
    const LIG_DISC: u16 = Self::LIG_HIST << 1;
    const LIG_MASK: u16 = Self::LIG_STD | Self::LIG_CTX | Self::LIG_HIST | Self::LIG_DISC;
    const CALT_SET: u16 = Self::LIG_DISC << 1;
    const CALT_ON: u16 = Self::CALT_SET << 1;
    const SSET_SET: u16 = Self::CALT_ON << 1;
    const SSET_ON: u16 = Self::SSET_SET << 1;
    const ANY_ON: u16 = Self::LIG_MASK | Self::CALT_ON | Self::SSET_ON;

    #[cfg(test)]
    const fn get(self, set_bit: u16, on_bit: u16) -> Option<bool> {
        if self.0 & set_bit == 0 {
            None
        } else {
            Some(self.0 & on_bit != 0)
        }
    }

    const fn set(&mut self, set_bit: u16, on_bit: u16, value: bool) {
        self.0 |= set_bit;
        if value {
            self.0 |= on_bit;
        } else {
            self.0 &= !on_bit;
        }
    }

    const fn overlay_bit(&mut self, other: Self, set_bit: u16, on_bit: u16) {
        if other.0 & set_bit != 0 {
            self.set(set_bit, on_bit, other.0 & on_bit != 0);
        }
    }

    /// Parses an ECMA-376 `w14:ligatures` attribute value into its 4-bit ligature class mask.
    fn ligature_mask_of(val: &str) -> u16 {
        if val == "all" {
            return Self::LIG_MASK;
        }
        let mut mask = 0_u16;
        if val.starts_with("standard") {
            mask |= Self::LIG_STD;
        }
        if val.contains("contextual") || val.contains("Contextual") {
            mask |= Self::LIG_CTX;
        }
        if val.contains("historical") || val.contains("Historical") {
            mask |= Self::LIG_HIST;
        }
        if val.contains("discretional") || val.contains("Discretional") {
            mask |= Self::LIG_DISC;
        }
        mask
    }

    /// Whether `w14:ligatures` explicitly set a non-`none` ligature class.
    #[cfg(test)]
    #[must_use]
    pub const fn open_type_ligatures(self) -> Option<bool> {
        if self.0 & Self::LIG_SET == 0 {
            None
        } else {
            Some(self.0 & Self::LIG_MASK != 0)
        }
    }

    /// Whether `w14:cntxtAlts` is enabled.
    #[cfg(test)]
    #[must_use]
    pub const fn contextual_alternates(self) -> Option<bool> {
        self.get(Self::CALT_SET, Self::CALT_ON)
    }

    /// Whether at least one `w14:styleSet` in `w14:stylisticSets` is enabled.
    #[cfg(test)]
    #[must_use]
    pub const fn stylistic_sets(self) -> Option<bool> {
        self.get(Self::SSET_SET, Self::SSET_ON)
    }

    /// Records `w14:ligatures` != `none` (or `none` when `false`).
    #[cfg(test)]
    pub const fn set_open_type_ligatures(&mut self, value: bool) {
        self.0 = (self.0 & !Self::LIG_MASK) | Self::LIG_SET | if value { Self::LIG_STD } else { 0 };
    }

    /// Records the exact `w14:ligatures` class from its OOXML attribute value.
    pub fn set_ligature_value(&mut self, val: &str) {
        let mask = Self::ligature_mask_of(val);
        self.0 = (self.0 & !Self::LIG_MASK) | Self::LIG_SET | mask;
    }

    /// Records `w14:cntxtAlts`.
    pub const fn set_contextual_alternates(&mut self, value: bool) {
        self.set(Self::CALT_SET, Self::CALT_ON, value);
    }

    /// Records `w14:stylisticSets`.
    pub const fn set_stylistic_sets(&mut self, value: bool) {
        self.set(Self::SSET_SET, Self::SSET_ON, value);
    }

    /// Whether any of the packed OpenType run features is turned on.
    #[must_use]
    pub const fn any_on(self) -> bool {
        self.0 & Self::ANY_ON != 0
    }

    /// Whether any non-ligature packed OpenType run feature (`w14:cntxtAlts` or
    /// `w14:stylisticSets`) is turned on.
    #[must_use]
    pub const fn any_non_ligature_on(self) -> bool {
        self.0 & (Self::CALT_ON | Self::SSET_ON) != 0
    }

    /// Resolved active OpenType feature bits (ignoring unset vs explicit-off differences),
    /// for matching OpenType shaping runs across kerning boundaries.
    #[must_use]
    pub const fn resolved_shaping_bits(self) -> u16 {
        self.0 & Self::ANY_ON
    }

    /// Overlays each set flag of `other` onto `self`.
    pub const fn apply(&mut self, other: Self) {
        if other.0 & Self::LIG_SET != 0 {
            self.0 = (self.0 & !Self::LIG_MASK) | Self::LIG_SET | (other.0 & Self::LIG_MASK);
        }
        self.overlay_bit(other, Self::CALT_SET, Self::CALT_ON);
        self.overlay_bit(other, Self::SSET_SET, Self::SSET_ON);
    }
}

/// The `w14:textOutline` of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextOutline {
    /// No line (`w14:noFill`), which removes an inherited one.
    None,
    /// A solid line (`w14:solidFill`).
    Solid {
        /// The line width.
        width: Length,
        /// The line color.
        color: OutlineColor,
    },
}

/// The fill of a run's text (`w14:textFill`, [MS-DOCX] 2.6.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextFill {
    /// No interior fill (`w14:noFill`): hollow when outlined, hidden when not.
    None,
    /// A solid fill (`w14:solidFill`) whose color overrides `w:color` and may carry opacity.
    Solid(DrawColor),
    /// An opaque linear gradient fill (`w14:gradFill`).
    Gradient(Box<LinearGradient>),
}

/// The shadow of a run's text (`w14:shadow`, [MS-DOCX] 2.6.1, `CT_Shadow`): how far it lies
/// from the glyphs and in which direction, how far it blurs, and its color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TextShadow {
    /// The radius of its blur (`w14:blurRad`), 0 for a sharp shadow.
    pub blur: Length,
    /// How far it lies from the glyphs (`w14:dist`).
    pub distance: Length,
    /// The direction in which it lies, in 60,000ths of a degree clockwise from the right
    /// (`w14:dir`).
    pub direction: i64,
    /// Its color, in the theme's colors for a color of the theme, when the shadow is neither
    /// scaled nor skewed (`sx` and `sy` of 100%, `kx` and `ky` of 0); `None` for a scaled or
    /// skewed shadow, or a color that the theme or F-Office's reading of colors does not give.
    pub color: Option<[u8; 3]>,
    /// The transparency of the shadow's color (`w14:alpha`), in 1,000ths of a percent: 0 for an
    /// opaque color (also when `w14:alpha` is missing), up to 100,000 for wholly transparent.
    pub transparency: i64,
}

/// The glow around a run's text (`w14:glow`, [MS-DOCX] 2.6.1, `CT_Glow`): its radius, its
/// color, and its transparency.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TextGlow {
    /// The radius of the glow (`w14:rad`).
    pub radius: Length,
    /// Its color, in the theme's colors for a color of the theme; `None` when the color cannot
    /// be resolved.
    pub color: Option<[u8; 3]>,
    /// The transparency of the glow's color (`w14:alpha`), in 1,000ths of a percent: 0 for an
    /// opaque color (also when `w14:alpha` is missing), up to 100,000 for wholly transparent.
    pub transparency: i64,
}

/// The reflection under a run's text (`w14:reflection`, [MS-DOCX] 2.5.3.26, `CT_Reflection`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TextReflection {
    /// Blur radius (`w14:blurRad`), 0 when missing.
    pub blur: Length,
    /// Distance (`w14:dist`), 0 when missing.
    pub distance: Length,
    /// Starting opacity in 1,000ths of a percent (`w14:stA`, 0..=100,000).
    pub start_alpha: i64,
    /// Starting fade position in 1,000ths of a percent (`w14:stPos`, 0..=100,000).
    pub start_pos: i64,
    /// Ending opacity in 1,000ths of a percent (`w14:endA`, 0..=100,000).
    pub end_alpha: i64,
    /// Ending fade position in 1,000ths of a percent (`w14:endPos`, 0..=100,000).
    pub end_pos: i64,
    /// Whether this is an unskewed downward reflection (`dir = 90°`, `sx = 100%`, `sy = -100%`,
    /// `kx = ky = 0`).
    pub downward: bool,
}

/// The color of a text outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineColor {
    /// Red, green and blue (`w14:srgbClr`).
    Rgb([u8; 3]),
    /// A color of the theme (`w14:schemeClr`), with its modifiers, in the colors of the
    /// document's theme; `None` when the theme or F-Office's reading of colors does not give it.
    Scheme(Option<[u8; 3]>),
}

/// One step into a part of an equation that Word sets apart from its base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathStep {
    /// A superscript (`m:sup`), also the upper limit of an n-ary operator.
    Superscript,
    /// A superscript beside a subscript: of a sub-superscript (`m:sSubSup`) or of a
    /// pre-sub-superscript (`m:sPre`), or the upper limit of an n-ary operator whose lower limit
    /// shows. The `MATH` table keeps a gap between the two scripts, so the superscript does not
    /// take the cramped shift alone.
    SuperscriptBesideSubscript,
    /// A subscript (`m:sub`), also the lower limit of an n-ary operator.
    Subscript,
    /// The numerator of a stacked fraction (`m:num`).
    Numerator,
    /// The denominator of a stacked fraction (`m:den`).
    Denominator,
    /// The top of a barless stacked fraction (`m:f` with `m:type="noBar"`).
    StackTop,
    /// The bottom of a barless stacked fraction (`m:f` with `m:type="noBar"`).
    StackBottom,
    /// The degree of a radical (`m:deg`), in script-script style at any depth, which the
    /// layout raises once the root sign is chosen.
    Degree,
    /// The upper limit of an n-ary operator that a display draws with the larger variant of
    /// its glyph.
    UpperLimit(Limit),
    /// The lower limit of an n-ary operator that a display draws with the larger variant of
    /// its glyph.
    LowerLimit(Limit),
    /// The limit of a lower- or upper-limit structure (`m:limLow` or `m:limUpp`), sized one
    /// script level down and shifted once its base and limit are measured.
    Limit {
        /// Whether the limit lies under the base (`m:limLow`, cramped).
        lower: bool,
    },
}

/// A limit of an n-ary operator that a display draws with the larger variant of its glyph:
/// the operator's character, and whether the limit stands beside the operator (`m:limLoc`
/// `subSup`) rather than over or under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    /// The operator's character.
    pub operator: char,
    /// Whether the limit stands beside the operator.
    pub beside: bool,
}

/// The style of a part of an equation, which sets its size and the space around its
/// operators: display and text style at the equation's size, script style and script-script
/// style smaller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MathStyle {
    /// The outermost level of a display (`m:oMathPara`).
    Display,
    /// The outermost level of an equation in a line, and the parts of a display's fraction.
    Text,
    /// A script or a limit, and the parts of a fraction in text style.
    Script,
    /// A script or a fraction's part inside a part in script style.
    ScriptScript,
}

impl MathStyle {
    /// The level of the script glyphs of a part in this style: a script in script style and a
    /// script of a script in script-script style. Display and text style keep the base glyphs.
    /// The level follows the style that gives the part its size.
    #[must_use]
    pub fn script_level(self) -> Option<f_office_fonts::ScriptLevel> {
        match self {
            Self::Display | Self::Text => None,
            Self::Script => Some(f_office_fonts::ScriptLevel::Script),
            Self::ScriptScript => Some(f_office_fonts::ScriptLevel::ScriptOfScript),
        }
    }

    /// The style one step in: a script takes script style, or script-script style inside a
    /// script, and the parts of a fraction the style after the fraction's own.
    #[must_use]
    pub fn inside(self, step: MathStep) -> Self {
        match (step, self) {
            (MathStep::Degree, _) | (_, Self::Script | Self::ScriptScript) => Self::ScriptScript,
            (
                MathStep::Superscript
                | MathStep::SuperscriptBesideSubscript
                | MathStep::Subscript
                | MathStep::UpperLimit(_)
                | MathStep::LowerLimit(_)
                | MathStep::Limit { .. },
                _,
            )
            | (
                MathStep::Numerator
                | MathStep::Denominator
                | MathStep::StackTop
                | MathStep::StackBottom,
                Self::Text,
            ) => Self::Script,
            (
                MathStep::Numerator
                | MathStep::Denominator
                | MathStep::StackTop
                | MathStep::StackBottom,
                Self::Display,
            ) => Self::Text,
        }
    }
}

/// Whether stacked fractions inside a display equation step down in size like inline fractions
/// (`m:mathPr/m:smallFrac`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SmallFractions {
    /// Display fractions stay at text size at every depth (`m:smallFrac` absent or off).
    #[default]
    Off,
    /// Display fractions step down in size like inline fractions (`m:smallFrac` on).
    On,
}

/// Whether an equation is inline or a display (`m:oMathPara`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum EquationMode {
    /// Inline equation (`m:oMath` outside `m:oMathPara`).
    #[default]
    Inline,
    /// Display equation (`m:oMathPara`) in [`MathStyle::Display`].
    Display,
}

/// The parts of an equation that a run lies in, from the outermost: scripts (`m:sup` and
/// `m:sub`, also as the limits of `m:nary`) and the parts of stacked fractions, each with the
/// size of its structure's control properties when they give one, and whether the equation is
/// a display (`m:oMathPara`). Steps beyond [`crate::params::MATH_SCRIPT_DEPTH`] count as the
/// last one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MathScript {
    steps: [Option<MathStep>; crate::params::MATH_SCRIPT_DEPTH],
    /// For each step, the size in half-points that shifts its part: the size that the control
    /// properties (`m:ctrlPr`) of the equation's outermost structure give, or the paragraph's
    /// size, if known.
    control_sizes: [Option<i64>; crate::params::MATH_SCRIPT_DEPTH],
    mode: EquationMode,
    /// The depths at which the part enters the elements of a delimiter with more than one
    /// element, one bit for each depth from 0, outside every step: there its style becomes
    /// [`MathStyle::Text`], whatever it was, while the structures around the delimiter keep
    /// theirs ([`Self::in_text_style`]).
    text_steps: u16,
    /// Whether display fractions step down in size like inline fractions (`m:smallFrac`).
    small_frac: SmallFractions,
    large: bool,
    /// The character that the run draws with the middle of its ink on the math axis, as a
    /// delimiter of `m:d` and an n-ary operator inside a line do, if it is one.
    on_axis: Option<char>,
    /// Role of a base-height delimiter character (`m:d` begin, end, or separator character),
    /// for horizontal device stepping at math-object edges.
    delimiter: MathDelimiter,
    /// Whether the run lies in a cramped part that no step gives, such as the element of a
    /// radical, at any depth.
    cramped: bool,
    /// Whether the run lies in a structure of the equation, such as a fraction or a delimiter,
    /// with the size that the control properties of the outermost such structure give.
    outermost: OutermostStructure,
    /// Additional script-level reductions from `<m:argPr><m:argSz m:val="-1"|"-2"/>`.
    arg_sz_drop: u8,
}

/// Role of a base-height delimiter character (`m:d` begin, end, or separator character).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathDelimiter {
    /// Not a delimiter character (ordinary math run or structure).
    #[default]
    None,
    /// Opening character (`m:begChr`) of a base-height delimiter object (`m:d`).
    Open,
    /// Closing character (`m:endChr`) of a base-height delimiter object (`m:d`).
    Close,
    /// Separator character (`m:sepChr`) of a base-height delimiter object (`m:d`).
    Separator,
}

/// Whether a part of an equation lies in a structure, and the size in half-points that the
/// control properties (`m:ctrlPr`) of the outermost structure that holds it give, if any.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum OutermostStructure {
    /// The part lies in no structure.
    #[default]
    Outside,
    /// The part lies in a structure.
    Inside { control_size: Option<i64> },
}

impl MathScript {
    /// The outermost level of a display of equations.
    #[must_use]
    pub fn display() -> Self {
        Self {
            mode: EquationMode::Display,
            ..Self::default()
        }
    }

    /// The same part, for an n-ary operator that a display draws with the larger variant of
    /// its glyph.
    #[must_use]
    pub fn large(self) -> Self {
        Self {
            large: true,
            ..self
        }
    }

    /// Whether the run is an n-ary operator drawn with the larger variant of its glyph.
    #[must_use]
    pub fn is_large(self) -> bool {
        self.large
    }

    /// The same part, for a run that draws `ch` with the middle of its glyph's ink on the math
    /// axis, as a delimiter of `m:d` and an n-ary operator inside a line do.
    #[must_use]
    pub fn on_axis(self, ch: char) -> Self {
        Self {
            on_axis: Some(ch),
            ..self
        }
    }

    /// The character that the run draws with the middle of its ink on the math axis, if any.
    #[must_use]
    pub fn axis_character(self) -> Option<char> {
        self.on_axis
    }

    /// Marks this run as a base-height delimiter character (`m:d` begin, end, or separator).
    #[must_use]
    pub fn with_delimiter(self, delimiter: MathDelimiter) -> Self {
        Self { delimiter, ..self }
    }

    /// The delimiter character role of this run, if it is a base-height delimiter character.
    #[must_use]
    pub const fn delimiter_role(self) -> MathDelimiter {
        self.delimiter
    }

    /// The same part, cramped: a superscript inside it, at any depth, rises by the cramped
    /// shift, as one in a fraction's denominator does. The element of a radical is cramped.
    #[must_use]
    pub fn cramped(self) -> Self {
        Self {
            cramped: true,
            ..self
        }
    }

    /// Whether the part is cramped by [`Self::cramped`].
    #[must_use]
    pub fn is_cramped(self) -> bool {
        self.cramped
    }
    /// The same part, inside a structure of the equation whose control properties
    /// (`m:ctrlPr`) give the size `control_size` in half-points, if any. The first structure
    /// that a run enters is the outermost structure of the equation that holds it, and its
    /// size stays with every structure further in.
    #[must_use]
    pub fn in_structure(self, control_size: Option<i64>) -> Self {
        if self.outermost != OutermostStructure::Outside {
            return self;
        }
        Self {
            outermost: OutermostStructure::Inside { control_size },
            ..self
        }
    }

    /// The same part without the outermost structure's size, which only the reading of the
    /// equation uses: what a run's properties keep, so that runs in one part stay equal.
    #[must_use]
    pub fn without_outermost(self) -> Self {
        Self {
            outermost: OutermostStructure::Outside,
            ..self
        }
    }

    /// Whether the part lies in no structure of its equation: at the equation's top level.
    #[must_use]
    pub fn in_no_structure(self) -> bool {
        self.outermost == OutermostStructure::Outside
    }

    /// The size in half-points that the control properties of the outermost structure of the
    /// equation that holds the run give, if any: the size of the fences of a delimiter.
    #[must_use]
    pub fn outermost_size(self) -> Option<i64> {
        match self.outermost {
            OutermostStructure::Outside => None,
            OutermostStructure::Inside { control_size } => control_size,
        }
    }

    /// Whether the run lies in a limit of an n-ary operator that a display draws with the
    /// larger variant of its glyph, at any depth.
    #[must_use]
    pub fn in_limit(self) -> bool {
        self.steps()
            .any(|step| matches!(step, MathStep::UpperLimit(_) | MathStep::LowerLimit(_)))
    }

    /// Whether the run lies in a superscript or a subscript (`m:sup`, `m:sub`), at any depth.
    #[must_use]
    pub fn in_script(self) -> bool {
        self.steps().any(|step| {
            matches!(
                step,
                MathStep::Superscript | MathStep::SuperscriptBesideSubscript | MathStep::Subscript
            )
        })
    }

    /// The part one step further in, of a structure whose control properties (`m:ctrlPr`)
    /// give the size `control_size` in half-points, if any. Inside an outermost structure, the
    /// step takes that structure's size instead, which shifts every part of the equation that
    /// it holds, or none when that structure gives no size.
    #[must_use]
    pub fn inside(self, step: MathStep, control_size: Option<i64>) -> Self {
        let size = match self.outermost {
            OutermostStructure::Outside => control_size,
            OutermostStructure::Inside {
                control_size: outermost,
            } => outermost,
        };
        let mut inner = self;
        let free = inner
            .steps
            .iter_mut()
            .zip(inner.control_sizes.iter_mut())
            .find(|(s, _)| s.is_none());
        if let Some((free_step, free_size)) = free {
            *free_step = Some(step);
            *free_size = size;
        }
        inner
    }

    /// Whether every step whose size is known shifts its part by `half_points`, the size of the
    /// run's own text. A part that another size shifts keeps its base glyphs.
    #[must_use]
    pub fn shifted_at(self, half_points: i64) -> bool {
        self.control_sizes
            .iter()
            .flatten()
            .all(|size| *size == half_points)
    }

    /// The same part, with the paragraph's size `half_points` for each step whose structure
    /// gives no size: the size that shifts the parts of an equation whose outermost structure
    /// has no control properties.
    #[must_use]
    pub fn at_paragraph_size(self, half_points: i64) -> Self {
        let mut sized = self;
        for (step, size) in sized.steps.iter().zip(sized.control_sizes.iter_mut()) {
            if step.is_some() && size.is_none() {
                *size = Some(half_points);
            }
        }
        sized
    }

    /// How many steps deep the run is: 0 outside every script and fraction.
    #[must_use]
    pub fn depth(self) -> usize {
        self.steps.iter().flatten().count()
    }

    /// Whether the equation is a display (`m:oMathPara`).
    #[must_use]
    pub fn is_display(self) -> bool {
        matches!(self.mode, EquationMode::Display)
    }

    /// The part inside the elements of a delimiter with more than one element at this part's
    /// depth: its style becomes [`MathStyle::Text`] here, from display style and from script
    /// style alike, and the steps further in step from there ([`Self::text_step`]). The
    /// structures around the delimiter keep their style, and [`Self::is_display`] still holds
    /// for the sizing of `m:smallFrac`.
    #[must_use]
    pub(crate) fn in_text_style(mut self) -> Self {
        self.text_steps |= 1 << self.depth();
        self
    }

    /// The style `style` that the part has before its step `index` (counted from 0 at the
    /// outermost), or after its last step when `index` is its depth: [`MathStyle::Text`] at the
    /// depth of each delimiter with more than one element that holds it
    /// ([`Self::in_text_style`]).
    #[must_use]
    pub(crate) fn text_step(self, index: usize, style: MathStyle) -> MathStyle {
        let entered = u32::try_from(index)
            .ok()
            .and_then(|index| 1_u16.checked_shl(index))
            .is_some_and(|bit| self.text_steps & bit != 0);
        if entered { MathStyle::Text } else { style }
    }

    /// The outermost style before any step of this script, reduced by any negative `m:argSz`.
    #[must_use]
    pub(crate) fn outermost_style(self) -> MathStyle {
        let mut style = if self.is_display() {
            MathStyle::Display
        } else {
            MathStyle::Text
        };
        for _ in 0..self.arg_sz_drop {
            style = match style {
                MathStyle::Display | MathStyle::Text => MathStyle::Script,
                MathStyle::Script | MathStyle::ScriptScript => MathStyle::ScriptScript,
            };
        }
        style
    }

    /// Sets whether display fractions step down in size (`m:smallFrac`).
    #[must_use]
    pub(crate) const fn with_small_frac(mut self, small_frac: SmallFractions) -> Self {
        self.small_frac = small_frac;
        self
    }

    /// Steps the script style down by `drop` additional levels from negative `m:argSz`.
    #[must_use]
    pub(crate) const fn with_arg_sz_drop(mut self, drop: u8) -> Self {
        self.arg_sz_drop = self.arg_sz_drop.saturating_add(drop);
        self
    }

    /// Whether this script carries any step or negative `m:argSz` size reduction.
    #[must_use]
    pub(crate) fn is_scaled(self) -> bool {
        self.depth() > 0 || self.arg_sz_drop > 0
    }

    /// The style one step in for this equation: in a display without `m:smallFrac`, stacked
    /// fractions step `Display` to `Text` and keep `Text`, `Script` and `ScriptScript` at their
    /// own size; inline or under `m:smallFrac`, every step follows [`MathStyle::inside`].
    #[must_use]
    pub(crate) fn step_style(self, style: MathStyle, step: MathStep) -> MathStyle {
        if self.is_display()
            && self.small_frac == SmallFractions::Off
            && matches!(
                step,
                MathStep::Numerator
                    | MathStep::Denominator
                    | MathStep::StackTop
                    | MathStep::StackBottom
            )
        {
            match style {
                MathStyle::Display => MathStyle::Text,
                other => other,
            }
        } else {
            style.inside(step)
        }
    }

    /// The style of the run's part: display or text style at the outermost level (including any
    /// negative `m:argSz` reduction), the style that each step in gives, and the step of a
    /// multi-element delimiter that holds it ([`Self::text_step`]).
    #[must_use]
    pub fn style(self) -> MathStyle {
        let style = self
            .steps()
            .enumerate()
            .fold(self.outermost_style(), |style, (index, step)| {
                self.step_style(self.text_step(index, style), step)
            });
        self.text_step(self.depth(), style)
    }

    /// The steps from the outermost.
    pub fn steps(self) -> impl Iterator<Item = MathStep> {
        self.steps.into_iter().flatten()
    }

    /// The steps from the outermost, each with the size in half-points that the control
    /// properties of its structure give, if any.
    pub fn steps_with_control_sizes(self) -> impl Iterator<Item = (MathStep, Option<i64>)> {
        self.steps
            .into_iter()
            .zip(self.control_sizes)
            .filter_map(|(step, size)| step.map(|step| (step, size)))
    }
}

/// The `w:vertAlign` of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum VerticalAlign {
    /// On the baseline.
    Baseline,
    /// Smaller and raised.
    Superscript,
    /// Smaller and lowered.
    Subscript,
}

impl VerticalAlign {
    /// The name of the place in `ST_VerticalAlignRun`: `baseline`, `superscript` or
    /// `subscript`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Superscript => "superscript",
            Self::Subscript => "subscript",
        }
    }
}

/// The properties that a page number, page count, style reference or file name that Word
/// computes, and the box of a check box form field, take from the first run of the field's code,
/// where the target says so: the faces, the sizes, bold and italic, and for a computed value the
/// color and the character style, as that run sets them, each `None` where it sets none. A
/// simple field's value takes them from a code run without properties.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeFormat {
    font_ascii: Option<FontRef>,
    font_hansi: Option<FontRef>,
    font_cs: Option<Box<FontRef>>,
    size: Option<i64>,
    size_cs: Option<i64>,
    bold: Option<bool>,
    bold_cs: Option<bool>,
    italic: Option<bool>,
    italic_cs: Option<bool>,
    color: CodeColor,
    style: CodeStyle,
}

/// The color that a value takes from the first run of its field's code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CodeColor {
    /// The color of the run that shows the value.
    #[default]
    Own,
    /// The code run's direct color, or none where it sets none.
    Code(Option<Color>),
}

/// The character style that a value takes from the code run of its field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum CodeStyle {
    /// The character style of the run that shows the value.
    #[default]
    Own,
    /// The code run's character style, or none where it sets none.
    Code(Option<String>),
}

impl CodeFormat {
    /// The format that the direct properties `props` of a code run give.
    #[must_use]
    pub fn of(props: &RunProps) -> Self {
        Self {
            font_ascii: props.font_ascii.clone(),
            font_hansi: props.font_hansi.clone(),
            font_cs: props.font_cs.clone(),
            size: props.size,
            size_cs: props.size_cs,
            bold: props.bold,
            bold_cs: props.bold_cs,
            italic: props.italic,
            italic_cs: props.italic_cs,
            color: CodeColor::Code(props.color),
            style: CodeStyle::Own,
        }
    }

    /// This format with the code run's character style (`w:rStyle`) in place of the showing
    /// run's own, also where the code run sets none.
    #[must_use]
    pub(crate) fn with_style(self, style: Option<String>) -> Self {
        Self {
            style: CodeStyle::Code(style),
            ..self
        }
    }

    /// The character style for the run that shows the value, with the code run's style in place
    /// of `own` where set.
    #[must_use]
    pub(crate) fn style_over<'a>(&'a self, own: Option<&'a str>) -> Option<&'a str> {
        match &self.style {
            CodeStyle::Own => own,
            CodeStyle::Code(style) => style.as_deref(),
        }
    }

    /// This format without the code run's color: the value keeps the color of its own run, as
    /// the box of a check box does.
    #[must_use]
    pub fn with_own_color(self) -> Self {
        Self {
            color: CodeColor::Own,
            ..self
        }
    }

    /// The direct properties `props` of the run that shows the value, with these in place of
    /// its own, also where these are not set.
    #[must_use]
    pub fn over(&self, props: &RunProps) -> RunProps {
        RunProps {
            font_ascii: self.font_ascii.clone(),
            font_hansi: self.font_hansi.clone(),
            font_cs: self.font_cs.clone(),
            size: self.size,
            size_cs: self.size_cs,
            bold: self.bold,
            bold_cs: self.bold_cs,
            italic: self.italic,
            italic_cs: self.italic_cs,
            color: match self.color {
                CodeColor::Own => props.color,
                CodeColor::Code(color) => color,
            },
            ..props.clone()
        }
    }
}

impl RunProps {
    /// Primary ASCII-lowercased BCP-47 language subtag (up to 4 bytes, defaulting to `"en"`) for
    /// `w:lang w:val`, used to group adjacent Latin runs that share an OpenType shaping language.
    #[must_use]
    pub(crate) fn primary_latin_lang_key(&self) -> [u8; 4] {
        let primary = self
            .lang
            .as_deref()
            .and_then(|tag| tag.trim().split('-').next())
            .filter(|subtag| !subtag.is_empty())
            .unwrap_or("en");
        let mut key = [0_u8; 4];
        for (dst, &src) in key.iter_mut().zip(primary.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        key
    }

    /// The font size in half-points at which the run draws: its size, or Word's default size
    /// ([`crate::params::DEFAULT_FONT_SIZE`]) when it has none, or one of 0 or below.
    #[must_use]
    pub fn drawn_half_points(&self) -> i64 {
        self.size
            .filter(|size| *size > 0)
            .unwrap_or(crate::params::DEFAULT_FONT_SIZE)
    }

    /// The unscaled font size of this run for `<w:ind>` `*Chars` attributes (using `w:szCs` when
    /// complex-script formatting is active via `w:rtl` or `w:cs`).
    #[must_use]
    pub(crate) fn char_indent_font_size(&self) -> Length {
        if self.uses_complex_formatting() {
            let half_points = self
                .size_cs
                .filter(|&size| size > 0)
                .unwrap_or_else(|| self.drawn_half_points());
            return Length::from_units(half_points * (Length::UNITS_PER_POINT / 2));
        }
        self.exact_size.unwrap_or_else(|| {
            Length::from_units(self.drawn_half_points() * (Length::UNITS_PER_POINT / 2))
        })
    }

    /// The width of one character unit for `<w:ind>` `*Chars` attributes:
    /// `face_width + spacing_factor * w:spacing + char_space`, clamped at zero.
    /// `include_spacing` is false for special character-stream objects (`fSpec`) at CP 0, and
    /// `double_spacing` is true under `w:balanceSingleByteDoubleByteWidth`.
    #[must_use]
    pub(crate) fn char_indent_unit(
        &self,
        face_width: Length,
        char_space: Length,
        include_spacing: bool,
        double_spacing: bool,
    ) -> Length {
        let spacing = if include_spacing {
            let raw = self.spacing.unwrap_or(Length::ZERO);
            if double_spacing { raw * 2 } else { raw }
        } else {
            Length::ZERO
        };
        (face_width + spacing + char_space).max(Length::ZERO)
    }

    /// Whether all characters take complex script formatting, independently of direction.
    #[must_use]
    pub fn uses_complex_formatting(&self) -> bool {
        self.complex.unwrap_or(false) || self.rtl.unwrap_or(false)
    }

    /// Overlays `other` on `self`: every property set in `other` wins. It names each field of
    /// `other`, so that a new field does not compile until it is overlaid here.
    pub fn apply(&mut self, other: &Self) {
        macro_rules! apply_all {
            ($($field:ident),+ $(,)?) => {{
                let Self { $($field,)+ unsupported, open_type_flags } = other;
                $(overlay(&mut self.$field, $field.as_ref());)+
                self.unsupported.apply(unsupported);
                self.open_type_flags.apply(*open_type_flags);
            }};
        }
        apply_all!(
            font_ascii,
            font_hansi,
            bold,
            italic,
            size,
            exact_size,
            color,
            underline,
            underline_color,
            strike,
            emphasis,
            changed,
            shading,
            highlight,
            caps,
            small_caps,
            vertical,
            math_script,
            math,
            position,
            hidden,
            phantom,
            kern,
            spacing,
            scale,
            outline,
            text_fill,
            shadow,
            glow,
            reflection,
            legacy_shadow,
            legacy_outline,
            emboss,
            imprint,
            effect,
            ligatures,
            num_spacing,
            num_form,
            font_cs,
            size_cs,
            bold_cs,
            italic_cs,
            complex,
            rtl,
            field_rtl,
            form_text,
            font_east_asia,
            east_asian_hint,
            east_asian_language,
            lang,
            bidi_script,
            bidi_class,
            snap_to_grid,
            border,
            fit_text,
            no_proof,
        );
    }

    /// Whether the run carries an active character border (visible style or `w:frame="1"`), when
    /// explicitly set.
    pub(crate) fn is_bordered(&self) -> Option<bool> {
        self.border.as_deref().map(|spec| spec.active)
    }

    /// The vertical room added above and below a non-blank run by its character border, when set.
    pub(crate) fn border_room_length(&self) -> Option<Length> {
        self.border.as_deref().map(RunBorderSpec::vertical_room)
    }

    /// The resolved East Asian script of this run's `w:lang w:eastAsia`, or `None` when unset or
    /// set to a non-East-Asian language.
    #[must_use]
    pub fn east_asian_script(&self) -> Option<EastAsianScript> {
        self.east_asian_language.and_then(EastAsianLanguage::script)
    }

    /// Overlays the resolved run properties of a style layer (`other`: table style, paragraph
    /// style, or character style) onto `self`, combining ECMA-376 Part 1, 17.7.3 toggle
    /// properties with XOR when `defaults` does not turn the toggle on, and with normal overlay
    /// otherwise.
    pub(crate) fn apply_style_layer(&mut self, other: &Self, defaults: &Self) {
        let prev = (
            self.bold,
            self.bold_cs,
            self.italic,
            self.italic_cs,
            self.caps,
            self.small_caps,
            self.hidden,
            self.legacy_shadow,
            self.legacy_outline,
            self.emboss,
            self.imprint,
        );
        self.apply(other);
        self.bold = combine_toggle(prev.0, other.bold, defaults.bold);
        self.bold_cs = combine_toggle(prev.1, other.bold_cs, defaults.bold_cs);
        self.italic = combine_toggle(prev.2, other.italic, defaults.italic);
        self.italic_cs = combine_toggle(prev.3, other.italic_cs, defaults.italic_cs);
        self.caps = combine_toggle(prev.4, other.caps, defaults.caps);
        self.small_caps = combine_toggle(prev.5, other.small_caps, defaults.small_caps);
        self.hidden = combine_toggle(prev.6, other.hidden, defaults.hidden);
        self.legacy_shadow = combine_toggle(prev.7, other.legacy_shadow, defaults.legacy_shadow);
        self.legacy_outline = combine_toggle(prev.8, other.legacy_outline, defaults.legacy_outline);
        self.emboss = combine_toggle(prev.9, other.emboss, defaults.emboss);
        self.imprint = combine_toggle(prev.10, other.imprint, defaults.imprint);
    }
}

/// Combines one ECMA-376 Part 1, 17.7.3 toggle property across style layers: XOR when `default`
/// does not turn the toggle on, normal overlay otherwise.
fn combine_toggle(prev: Option<bool>, layer: Option<bool>, default: Option<bool>) -> Option<bool> {
    if default == Some(true) {
        layer.or(prev)
    } else if layer == Some(true) {
        Some(!prev.unwrap_or(false))
    } else {
        prev
    }
}

impl RunProps {
    /// The properties for East Asian characters: the East Asian font in place of the others.
    /// Without one, the others stay.
    #[must_use]
    pub fn east_asian(&self) -> Self {
        let font = self
            .font_east_asia
            .as_deref()
            .cloned()
            .or_else(|| self.font_hansi.clone())
            .or_else(|| self.font_ascii.clone());
        Self {
            font_ascii: font.clone(),
            font_hansi: font,
            ..self.clone()
        }
    }

    /// The size of text with complex script formatting. A run whose text all takes complex
    /// script formatting (`w:rtl` or `w:cs`) has its complex script size, or the default size
    /// when no level gives one; the complex script characters of an unmarked run take the
    /// run's own `w:sz` (or the default size when unset), ignoring `w:szCs`.
    fn complex_size(&self) -> Option<i64> {
        if self.uses_complex_formatting() {
            self.size_cs
        } else {
            self.size
        }
    }

    /// The properties for complex script characters: the complex script font, size, bold and
    /// italic in place of the others. Without a complex script font, the run's font stays, and
    /// the size is [`Self::complex_size`].
    #[must_use]
    pub fn complex_script(&self) -> Self {
        let font = self
            .font_cs
            .as_deref()
            .cloned()
            .or_else(|| self.font_ascii.clone());
        Self {
            font_ascii: font.clone(),
            font_hansi: font,
            size: self.complex_size(),
            bold: self.bold_cs,
            italic: self.italic_cs,
            ..self.clone()
        }
    }

    /// Whether the text of a run with the properties `other` is measured as one text with
    /// the text of a run with these, so that their letters join: the properties are the
    /// same, but for the class of the bidi language and the unsupported properties, which change
    /// no glyph that F-Office draws, for the kind of equation text (`Some(true)` vs `Some(false)`)
    /// when both are inside an equation and neither asks for italic, and for a missing hint
    /// against the default hint, which every face choice reads alike.
    #[must_use]
    pub fn joins(&self, other: &Self) -> bool {
        let italic = |props: &Self| props.italic == Some(true) || props.italic_cs == Some(true);
        let math =
            if self.math.is_some() == other.math.is_some() && !(italic(self) || italic(other)) {
                self.math
            } else {
                other.math
            };
        let hint = |props: &Self| props.east_asian_hint.unwrap_or(false);
        let east_asian_hint = if hint(self) == hint(other) {
            self.east_asian_hint
        } else {
            other.east_asian_hint
        };
        let snap = |props: &Self| props.snap_to_grid.unwrap_or(true);
        let snap_to_grid = if snap(self) == snap(other) {
            self.snap_to_grid
        } else {
            other.snap_to_grid
        };
        let fit = |props: &Self| props.fit_text.filter(|ft| ft.width > Length::ZERO);
        let fit_text = if fit(self) == fit(other) {
            self.fit_text
        } else {
            other.fit_text
        };
        if self.bidi_class == other.bidi_class
            && self.unsupported == other.unsupported
            && other.math == math
            && other.east_asian_hint == east_asian_hint
            && other.snap_to_grid == snap_to_grid
            && other.fit_text == fit_text
        {
            return self == other;
        }
        let measured_alike = Self {
            bidi_class: self.bidi_class,
            unsupported: self.unsupported.clone(),
            math,
            east_asian_hint,
            snap_to_grid,
            fit_text,
            ..other.clone()
        };
        *self == measured_alike
    }

    /// The bit of the code page of the script of the run's bidi language, its own or the document
    /// defaults', in the code pages of a font signature (`w:csb0`); `None` for a run that names
    /// none and for a language of another script ([`BidiScript::code_page_bit`]).
    #[must_use]
    pub(crate) fn bidi_code_page_bit(&self) -> Option<u32> {
        self.bidi_script.and_then(BidiScript::code_page_bit)
    }

    /// Whether the run's bidi language, its own or the document defaults', is Hebrew. A run
    /// that names none is not.
    #[must_use]
    pub fn hebrew_language(&self) -> bool {
        self.bidi_script == Some(BidiScript::Hebrew)
    }

    /// Whether the digits of the run have a face of their own: in a run with `w:rtl` whose
    /// bidi language is not Hebrew. With a Hebrew bidi language they take the complex
    /// script font, as the run's other characters.
    #[must_use]
    pub fn has_digit_face(&self) -> bool {
        self.rtl.unwrap_or(false) && self.bidi_script != Some(BidiScript::Hebrew)
    }

    /// The properties for the digits of a run with `w:rtl`: the run's own fonts with the
    /// size of [`Self::complex_size`] and the complex script bold and italic.
    #[must_use]
    pub fn complex_digits(&self) -> Self {
        Self {
            size: self.complex_size(),
            bold: self.bold_cs,
            italic: self.italic_cs,
            ..self.clone()
        }
    }

    /// Reads a `w:rPr` element.
    pub(crate) fn read(reader: &mut PartReader, rpr: NodeId) -> Self {
        let mut props = Self::default();
        props.read_into(reader, rpr);
        props
    }

    /// Reads the children of a `w:rPr` element onto `self`, overwriting only the properties
    /// that this element sets.
    pub(crate) fn read_into(&mut self, reader: &mut PartReader, rpr: NodeId) {
        for child in reader.doc.child_elements(rpr) {
            self.read_child(reader, child);
        }
    }

    fn read_child(&mut self, reader: &mut PartReader, child: NodeId) {
        let doc = reader.doc;
        let Some(element) = doc.element(child) else {
            return;
        };
        let local = element.name.local;
        if doc.is(child, W, local)
            && let Some((property, shows)) = unsupported_property(reader, child, local)
        {
            self.unsupported.set(property, SetIn::read(shows, reader));
        }
        match local {
            "rFonts" => self.read_fonts(reader, child),
            "b" => self.bold = Some(off_also_for_none(doc, child)),
            "i" => self.italic = Some(off_also_for_none(doc, child)),
            "bCs" => self.bold_cs = Some(off_also_for_none(doc, child)),
            "iCs" => self.italic_cs = Some(off_also_for_none(doc, child)),
            "szCs" => self.size_cs = reader.font_size(child, "val"),
            "rtl" => self.rtl = Some(off_also_for_none(doc, child)),
            "cs" => self.complex = Some(off_also_for_none(doc, child)),
            "bdr" => {
                self.border = Some(Box::new(read_run_border(reader, child)));
            }
            "fitText" => self.fit_text = read_fit_text(reader, child),
            "lang" => {
                if let Some(lang) = doc.attribute(child, Some(W), "eastAsia") {
                    self.east_asian_language = Some(EastAsianLanguage::of(lang));
                }
                if let Some(lang) = doc.attribute(child, Some(W), "val") {
                    self.lang = Some(lang.into());
                }
                if let Some(lang) = doc.attribute(child, Some(W), "bidi") {
                    self.bidi_script = Some(BidiScript::of(lang));
                    self.bidi_class = Some(BidiLanguageClass::of(lang));
                }
            }
            "caps" => self.caps = Some(off_also_for_none(doc, child)),
            "smallCaps" => self.small_caps = Some(off_also_for_none(doc, child)),
            "sz" => self.size = reader.font_size(child, "val"),
            "color" => self.color = read_text_color(reader, child),
            "u" => self.read_underline(reader, child),
            "strike" => {
                self.strike = Some(Strike::of(Strike::Single, off_also_for_none(doc, child)));
            }
            "dstrike" => {
                self.strike = Strike::with_double(self.strike, off_also_for_none(doc, child));
            }
            "em" => self.emphasis = drawn_emphasis(reader, child),
            // A tracked change of the formatting, and in a paragraph mark's properties an
            // inserted mark, mark the line in the margin.
            "rPrChange" | "ins" | "moveTo" => self.changed = Some(true),
            "shd" => self.shading = read_shading(reader, child),
            "highlight" => self.highlight = reader.enumeration(child, "val", HIGHLIGHT),
            "vertAlign" => self.vertical = reader.enumeration(child, "val", RUN_V_ALIGN),
            "position" => {
                self.position = reader
                    .half_points(child, "val")
                    .and_then(Length::from_half_points);
            }
            "vanish" => self.hidden = Some(off_also_for_none(doc, child)),
            "noProof" => self.no_proof = Some(off_also_for_none(doc, child)),
            "snapToGrid" => self.snap_to_grid = Some(off_also_for_none(doc, child)),
            "kern" => self.kern = reader.half_points(child, "val"),
            "spacing" => self.spacing = reader.twips(child, "val"),
            // ECMA-376 Part 1, 17.3.2.43: a percentage from 1 to 600.
            "w" => self.scale = reader.text_scale(child, "val"),
            local if doc.is(child, W14, local) => self.read_word_2010(reader, child, local),
            local if doc.is(child, W, local) => self.read_legacy_effect(reader, child, local),
            _ => {}
        }
    }

    /// Reads the underline kind (`w:val`) and color (`w:color`, `w:themeColor`, `w:themeTint`,
    /// `w:themeShade`) of a `w:u` element independently so omitted attributes inherit on overlay.
    fn read_underline(&mut self, reader: &mut PartReader, child: NodeId) {
        if let Some(under) = reader.enumeration(child, "val", UNDERLINE) {
            warn_of_underline_form(reader, child, under);
            self.underline = Some(under);
        }
        if let Some(color) = read_underline_color(reader, child) {
            self.underline_color = Some(color);
        }
    }

    /// Records a legacy WordprocessingML text effect toggle (`w:shadow`, `w:outline`, `w:emboss`,
    /// `w:imprint`).
    fn read_legacy_effect(&mut self, reader: &PartReader, child: NodeId, local: &str) {
        let on = || Some(off_also_for_none(reader.doc, child));
        match local {
            "shadow" => self.legacy_shadow = on(),
            "outline" => self.legacy_outline = on(),
            "emboss" => self.emboss = on(),
            "imprint" => self.imprint = on(),
            _ => {}
        }
    }

    /// Reads a run property of Word 2010 (`w14`, [MS-DOCX] 2.6.1): the outline and the fill
    /// of the text, its effects and its ligatures. F-Office draws no fill and no effect of
    /// them, and keeps each as an unsupported property, which shows its feature where F-Office
    /// draws it as another or leaves it out.
    fn read_word_2010(&mut self, reader: &mut PartReader, node: NodeId, local: &str) {
        if let Some(effect) = TextEffect::named(local) {
            if effect.draws_paths() {
                self.effect = Some(true);
            }
            let shows = effect.shows(reader, node);
            if effect == TextEffect::Shadow {
                self.shadow = shows.then(|| text_shadow(reader, node));
            } else if effect == TextEffect::Glow {
                self.glow = shows.then(|| text_glow(reader, node));
            } else if effect == TextEffect::Reflection {
                self.reflection = shows.then(|| Box::new(text_reflection(reader, node)));
            }
            self.unsupported.set(
                UnsupportedProperty::Effect(effect),
                SetIn::read(shows, reader),
            );
            return;
        }
        match local {
            "textOutline" => {
                let shows = outline_fill_replaced(reader, node);
                self.unsupported.set(
                    UnsupportedProperty::TextOutlineFill,
                    SetIn::read(shows, reader),
                );
                self.outline = text_outline(reader, node).or(self.outline);
            }
            "textFill" => {
                let (fill, unsupported) = text_fill(reader, node);
                self.unsupported.set(
                    UnsupportedProperty::TextFill,
                    SetIn::read(unsupported, reader),
                );
                self.text_fill = fill.or(self.text_fill.take());
            }
            // Every value that names standard ligatures turns them on, such as
            // `standardContextual`, and `all` does too; any value other than `none` enables
            // OpenType stepping when OpenType features are active in the document.
            "ligatures" => {
                if let Some(v) = reader.doc.attribute(node, Some(W14), "val") {
                    self.ligatures = Some(v.starts_with("standard") || v == "all");
                    self.open_type_flags.set_ligature_value(v);
                }
            }
            "numSpacing" | "numForm" => self.read_figure_option(reader, node, local),
            "cntxtAlts" => {
                self.open_type_flags
                    .set_contextual_alternates(on_off::element(reader.doc, node, W14));
            }
            "stylisticSets" => {
                let any_on = reader.doc.child_elements(node).any(|child| {
                    reader.doc.is(child, W14, "styleSet") && on_off::element(reader.doc, child, W14)
                });
                self.open_type_flags.set_stylistic_sets(any_on);
            }
            _ => {}
        }
    }

    fn read_figure_option(&mut self, reader: &PartReader, node: NodeId, local: &str) {
        let val = reader.doc.attribute(node, Some(W14), "val");
        if local == "numSpacing" {
            self.num_spacing = match val {
                Some("default") => Some(f_office_fonts::NumberSpacing::Default),
                Some("proportional") => Some(f_office_fonts::NumberSpacing::Proportional),
                Some("tabular") => Some(f_office_fonts::NumberSpacing::Tabular),
                _ => self.num_spacing,
            };
        } else {
            self.num_form = match val {
                Some("default") => Some(f_office_fonts::NumberForm::Default),
                Some("lining") => Some(f_office_fonts::NumberForm::Lining),
                Some("oldStyle") => Some(f_office_fonts::NumberForm::OldStyle),
                _ => self.num_form,
            };
        }
    }

    fn read_fonts(&mut self, reader: &mut PartReader, node: NodeId) {
        if let Some(font) = font_ref(reader, node, "ascii") {
            self.font_ascii = Some(font);
        }
        if let Some(font) = font_ref(reader, node, "hAnsi") {
            self.font_hansi = Some(font);
        }
        if let Some(font) = font_ref(reader, node, "cs") {
            self.font_cs = Some(Box::new(font));
        }
        if let Some(font) = font_ref(reader, node, "eastAsia") {
            self.font_east_asia = Some(Box::new(font));
        }
        if let Some(hint) = reader.enumeration(node, "hint", HINT) {
            self.east_asian_hint = Some(hint);
        }
    }
}

/// `ST_Theme`, a font of the theme that a run's `w:rFonts` names for a slot: the complex script
/// fonts, the East Asian fonts and the Latin fonts, which `majorAscii` and `majorHAnsi` name
/// alike. Text outside the type counts as missing, so the slot takes the font that it names,
/// where F-Office read it as the minor Latin font, or the major one for text that starts with
/// `major`, before.
pub(super) static THEME_FONT: Values<FontRef> = Values::new(&THEME_FONTS);

/// The names of [`THEME_FONT`], a static of their own since a [`FontRef`] can hold a name.
static THEME_FONTS: [Case<FontRef>; 8] = [
    own("majorAscii", FontRef::MajorLatin),
    own("majorHAnsi", FontRef::MajorLatin),
    own("minorAscii", FontRef::MinorLatin),
    own("minorHAnsi", FontRef::MinorLatin),
    own("majorBidi", FontRef::MajorBidi),
    own("minorBidi", FontRef::MinorBidi),
    own("majorEastAsia", FontRef::MajorEastAsia),
    own("minorEastAsia", FontRef::MinorEastAsia),
];

/// `ST_Hint` of a run's `w:rFonts`: whether the characters that the East Asian and the other
/// fonts share take the East Asian font. A complex script hint, `cs`, is drawn as the default
/// one. Text outside the type counts as missing, so the run takes its style's hint, where
/// F-Office read it as the default hint before.
pub(super) const HINT: &Values<bool> = &Values::new(&[
    own("default", false),
    own("eastAsia", true),
    another("cs", false),
]);

/// The font of the slot `slot` of the `w:rFonts` element `node`: the theme's font that the
/// slot's theme attribute names, else the font that the slot names.
fn font_ref(reader: &mut PartReader, node: NodeId, slot: &str) -> Option<FontRef> {
    let theme_attribute = if slot == "cs" {
        "cstheme".to_owned()
    } else {
        format!("{slot}Theme")
    };
    reader
        .enumeration(node, &theme_attribute, &THEME_FONT)
        .or_else(|| {
            reader
                .doc
                .attribute(node, Some(W), slot)
                .map(|name| FontRef::Name(name.to_owned()))
        })
}

/// Warns that the underline `kind` of the `w:u` element `node` is drawn as another value where
/// the part's target draws it in another form, such as a single underline.
fn warn_of_underline_form(reader: &mut PartReader, node: NodeId, kind: Underline) {
    if reader.line_kinds().drawn_underline(kind) == kind {
        return;
    }
    if let Some((_, spelling, _)) = reader
        .doc
        .attribute(node, Some(W), "val")
        .and_then(|name| UNDERLINE.find(name))
    {
        reader.not_supported(node, attribute("val"), spelling);
    }
}

/// A kind of underline (`ST_Underline`, ECMA-376 Part 1, 17.18.99). A target whose quirk
/// `UnderlineForms` is `ByKind` draws each kind in its own form; the others draw every kind
/// but `None` as a single underline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Underline {
    /// No underline.
    #[default]
    None,
    /// A single line, which `w:u` without `w:val` also means in a link of a table of contents.
    Single,
    /// A single line under the words and none under the spaces.
    Words,
    /// Two lines.
    Double,
    /// One thick line.
    Thick,
    /// A row of dots.
    Dotted,
    /// A row of thick dots.
    DottedHeavy,
    /// A row of dashes.
    Dash,
    /// A row of thick dashes.
    DashedHeavy,
    /// A row of long dashes.
    DashLong,
    /// A row of thick long dashes.
    DashLongHeavy,
    /// Dashes and dots in turn.
    DotDash,
    /// Thick dashes and dots in turn.
    DashDotHeavy,
    /// A dash and two dots in turn.
    DotDotDash,
    /// A thick dash and two thick dots in turn.
    DashDotDotHeavy,
    /// A wave.
    Wave,
    /// A thick wave.
    WavyHeavy,
    /// Two waves.
    WavyDouble,
}

impl Underline {
    /// Whether it is one of the kinds of waves.
    pub(crate) const fn is_wave(self) -> bool {
        matches!(self, Self::Wave | Self::WavyHeavy | Self::WavyDouble)
    }
}

/// `ST_Underline` of a run's `w:u`. Text outside the type counts as missing, so the run takes
/// its style's underline, where F-Office drew it as a single underline before. The reader of a
/// run warns of a kind that the part's target draws in another form.
pub(crate) const UNDERLINE: &Values<Underline> = &Values::new(&[
    own("single", Underline::Single),
    own("none", Underline::None),
    own("words", Underline::Words),
    own("double", Underline::Double),
    own("thick", Underline::Thick),
    own("dotted", Underline::Dotted),
    own("dottedHeavy", Underline::DottedHeavy),
    own("dash", Underline::Dash),
    own("dashedHeavy", Underline::DashedHeavy),
    own("dashLong", Underline::DashLong),
    own("dashLongHeavy", Underline::DashLongHeavy),
    own("dotDash", Underline::DotDash),
    own("dashDotHeavy", Underline::DashDotHeavy),
    own("dotDotDash", Underline::DotDotDash),
    own("dashDotDotHeavy", Underline::DashDotDotHeavy),
    own("wave", Underline::Wave),
    own("wavyHeavy", Underline::WavyHeavy),
    own("wavyDouble", Underline::WavyDouble),
]);

/// The line through a run's text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Strike {
    /// No line.
    #[default]
    None,
    /// One line (`w:strike`).
    Single,
    /// Two lines (`w:dstrike`), which a target whose quirk `UnderlineForms` is `ByKind` draws
    /// as two lines and the others as one.
    Double,
}

impl Underline {
    /// The name of the underline in `ST_Underline`, such as `single` or `dotted`.
    #[must_use]
    pub fn name(self) -> &'static str {
        UNDERLINE.names_of(&self).next().unwrap_or("single")
    }
}

impl Strike {
    /// The name of the line: `none`, `single` (`w:strike`) or `double` (`w:dstrike`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Single => "single",
            Self::Double => "double",
        }
    }

    /// `kind` when the property is on, else no line.
    const fn of(kind: Self, on: bool) -> Self {
        if on { kind } else { Self::None }
    }

    /// The line through a run's text read so far, `read`, after a double strike that is `on`
    /// or off: on, two lines; off, it takes back only a double strike of the same run, so that
    /// it leaves a single strike, of the run or of its styles, as it is.
    fn with_double(read: Option<Self>, on: bool) -> Option<Self> {
        match read {
            _ if on => Some(Self::Double),
            Some(Self::Double) => Some(Self::None),
            other => other,
        }
    }

    /// Whether the run has a line through its text.
    #[must_use]
    pub const fn is_on(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// `ST_VerticalAlignRun` of a run's `w:vertAlign`. Text outside the type counts as missing, so
/// the run takes its style's position, where F-Office read it as the baseline before.
pub(super) const RUN_V_ALIGN: &Values<VerticalAlign> = &Values::new(&[
    own("baseline", VerticalAlign::Baseline),
    own("superscript", VerticalAlign::Superscript),
    own("subscript", VerticalAlign::Subscript),
]);

/// The emphasis mark at each character of a run's text (`w:em`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EmphasisMark {
    /// No mark, also over an inherited one.
    None,
    /// A dot.
    Dot,
    /// A comma.
    Comma,
    /// A circle.
    Circle,
    /// A dot under the text.
    UnderDot,
}

/// `ST_Em` of a run's `w:em`. Text outside the type counts as missing.
const EMPHASIS: &Values<EmphasisMark> = &Values::new(&[
    own("none", EmphasisMark::None),
    own("dot", EmphasisMark::Dot),
    own("comma", EmphasisMark::Comma),
    own("circle", EmphasisMark::Circle),
    own("underDot", EmphasisMark::UnderDot),
]);

/// The emphasis mark of `node`, a `w:em`, on a target that draws the marks. On another target
/// it stays unread, so that runs with and without a mark join as the same text.
fn drawn_emphasis(reader: &mut PartReader, node: NodeId) -> Option<EmphasisMark> {
    if reader.line_kinds().draws_emphasis() {
        reader.enumeration(node, "val", EMPHASIS)
    } else {
        None
    }
}

/// The unsupported property of the run property `node`, a WordprocessingML element of the name
/// `local`, if it is one, and whether it shows its feature: an outline, a shadow, an emboss or
/// an imprint that is on (ECMA-376 Part 1, 17.3.2.23, 17.3.2.31, 17.3.2.13, 17.3.2.18), a
/// double strike that is on where the part's target draws it as a single strike (17.3.2.9), an
/// emphasis mark where the target draws none (17.3.2.12), and two lines in one or text turned in
/// its line (17.3.2.10).
fn unsupported_property(
    reader: &mut PartReader,
    node: NodeId,
    local: &str,
) -> Option<(UnsupportedProperty, bool)> {
    let doc = reader.doc;
    let on = || off_also_for_none(doc, node);
    let value = || doc.attribute(node, Some(W), "val");
    let unsupported = match local {
        "outline" => (UnsupportedProperty::Outline, on()),
        "shadow" => (UnsupportedProperty::Shadow, on()),
        "emboss" => (UnsupportedProperty::Emboss, on()),
        "imprint" => (UnsupportedProperty::Imprint, on()),
        "dstrike" => (
            UnsupportedProperty::DoubleStrike,
            on() && reader.line_kinds().drawn_strike(Strike::Double) != Strike::Double,
        ),
        "em" => (
            UnsupportedProperty::Emphasis,
            !reader.line_kinds().draws_emphasis()
                && value()
                    .and_then(|mark| EMPHASIS.find(mark))
                    .is_some_and(|(mark, ..)| *mark != EmphasisMark::None),
        ),
        "eastAsianLayout" => (
            UnsupportedProperty::EastAsianLayout,
            ["combine", "vert"].into_iter().any(|name| {
                doc.attribute(node, Some(W), name).and_then(on_off::read) == Some(true)
            }),
        ),
        _ => return None,
    };
    Some(unsupported)
}

/// Reads a `w14:*` EMU length attribute of `node`, 0 when missing or unreadable.
fn emu_length_attr(reader: &mut PartReader, node: NodeId, name: &str) -> Length {
    Length::from_emus(size(reader, node, name)).unwrap_or(Length::ZERO)
}

/// Reads a `w14:shadow`: its lengths, each 0 when it is missing or does not read, and the color
/// of [`TextShadow::color`].
fn text_shadow(reader: &mut PartReader, node: NodeId) -> TextShadow {
    // `ST_PositiveFixedAngle`: a whole number from 0 to below a whole turn.
    let direction = reader
        .or_missing_in(node, (Some(W14), "dir"), |value| {
            f_office_drawingml::integer(value)
                .filter(|angle| (0..f_office_units::scale::FULL_TURN).contains(angle))
        })
        .unwrap_or(0);
    let doc = reader.doc;
    let untransformed = percent(reader, node, "sx") == DRAWING_WHOLE
        && percent(reader, node, "sy") == DRAWING_WHOLE
        && percent(reader, node, "kx") == 0
        && percent(reader, node, "ky") == 0;
    let transparency = transparency(reader, node)
        .unwrap_or(0)
        .clamp(0, DRAWING_WHOLE);
    let color = untransformed
        .then(|| {
            f_office_drawingml::color::DrawColor::read_in(
                doc,
                node,
                f_office_drawingml::color::ColorNames::Word2010,
                reader.drawing_warnings(),
            )
            .and_then(|color| color.resolve(reader.scheme()))
            .map(|(rgb, _)| [rgb.r, rgb.g, rgb.b])
        })
        .flatten();
    TextShadow {
        blur: emu_length_attr(reader, node, "blurRad"),
        distance: emu_length_attr(reader, node, "dist"),
        direction,
        color,
        transparency,
    }
}

/// Reads a `w14:glow`: its radius in EMU (`w14:rad`), its resolved color, and its transparency
/// (`w14:alpha`).
fn text_glow(reader: &mut PartReader, node: NodeId) -> TextGlow {
    let radius = Length::from_emus(size(reader, node, "rad")).unwrap_or(Length::ZERO);
    let transparency = transparency(reader, node)
        .unwrap_or(0)
        .clamp(0, DRAWING_WHOLE);
    let color = f_office_drawingml::color::DrawColor::read_in(
        reader.doc,
        node,
        f_office_drawingml::color::ColorNames::Word2010,
        reader.drawing_warnings(),
    )
    .and_then(|color| color.resolve(reader.scheme()))
    .map(|(rgb, _)| [rgb.r, rgb.g, rgb.b]);
    TextGlow {
        radius,
        color,
        transparency,
    }
}

/// Reads a `w14:reflection`: its blur radius, distance, opacity ramp (`stA`, `stPos`, `endA`,
/// `endPos`), and whether it is a standard unskewed downward reflection (`dir = 90°`, `sx = 100%`,
/// `sy = -100%`, `kx = ky = 0`).
fn text_reflection(reader: &mut PartReader, node: NodeId) -> TextReflection {
    let direction = reader
        .or_missing_in(node, (Some(W14), "dir"), |value| {
            f_office_drawingml::integer(value)
                .filter(|angle| (0..f_office_units::scale::FULL_TURN).contains(angle))
        })
        .unwrap_or(f_office_units::scale::QUARTER_TURN);
    let downward = direction == f_office_units::scale::QUARTER_TURN
        && percent(reader, node, "sx") == DRAWING_WHOLE
        && percent(reader, node, "sy") == -DRAWING_WHOLE
        && percent(reader, node, "kx") == 0
        && percent(reader, node, "ky") == 0;
    TextReflection {
        blur: emu_length_attr(reader, node, "blurRad"),
        distance: emu_length_attr(reader, node, "dist"),
        start_alpha: percent(reader, node, "stA").clamp(0, DRAWING_WHOLE),
        start_pos: percent(reader, node, "stPos").clamp(0, DRAWING_WHOLE),
        end_alpha: percent(reader, node, "endA").clamp(0, DRAWING_WHOLE),
        end_pos: percent(reader, node, "endPos").clamp(0, DRAWING_WHOLE),
        downward,
    }
}

/// Reads a `w14:textOutline`. A gradient (`w14:gradFill`) is not read, and a solid color that is
/// not opaque is read as opaque ([`outline_fill_replaced`]). A color of the theme keeps its color
/// in the document's theme with its modifiers, which the target may draw or not.
fn text_outline(reader: &mut PartReader, node: NodeId) -> Option<TextOutline> {
    let doc = reader.doc;
    if doc.child(node, W14, "noFill").is_some() {
        return Some(TextOutline::None);
    }
    if doc.child(node, W14, "gradFill").is_some() {
        return None;
    }
    let fill = doc.child(node, W14, "solidFill")?;
    let color = if let Some(rgb) = doc.child(fill, W14, "srgbClr") {
        match doc.attribute(rgb, Some(W14), "val").map(parse_color)? {
            Color::Rgb(rgb) => OutlineColor::Rgb(rgb),
            Color::Auto => return None,
        }
    } else {
        doc.child(fill, W14, "schemeClr")?;
        let theme = f_office_drawingml::color::DrawColor::read_in(
            doc,
            fill,
            f_office_drawingml::color::ColorNames::Word2010,
            reader.drawing_warnings(),
        )
        .and_then(|color| color.resolve(reader.scheme()))
        .map(|(rgb, _)| [rgb.r, rgb.g, rgb.b]);
        OutlineColor::Scheme(theme)
    };
    // The width is an `ST_LineWidth` in EMU, read as DrawingML reads it.
    let width = reader
        .or_missing_in(node, (Some(W14), "w"), f_office_drawingml::emu_length)
        .unwrap_or(Length::ZERO);
    Some(TextOutline::Solid { width, color })
}

/// Whether F-Office draws the fill of the line along a run's glyphs (`w14:textOutline`) as
/// another one: it does not draw a gradient (`w14:gradFill`), and it draws a solid fill of a
/// color that is not opaque as opaque. An empty fill (`w14:noFill`) draws no line, as Word does.
fn outline_fill_replaced(reader: &mut PartReader, node: NodeId) -> bool {
    let doc = reader.doc;
    if doc.child(node, W14, "noFill").is_some() {
        return false;
    }
    if doc.child(node, W14, "gradFill").is_some() {
        return true;
    }
    doc.child(node, W14, "solidFill")
        .is_some_and(|fill| translucent(reader, fill))
}

/// Reads a `w14:textFill` element and reports whether F-Office cannot draw it natively
/// (`Feature::TextFill`). Supports `w14:noFill`, `w14:solidFill` (with supported modifiers),
/// and opaque linear `w14:gradFill`.
fn text_fill(reader: &mut PartReader, node: NodeId) -> (Option<TextFill>, bool) {
    let doc = reader.doc;
    if doc.child(node, W14, "noFill").is_some() {
        return (Some(TextFill::None), false);
    }
    if let Some(grad) = doc.child(node, W14, "gradFill") {
        return match LinearGradient::read_word2010(doc, grad, reader.drawing_warnings()) {
            Some(gradient) => (Some(TextFill::Gradient(Box::new(gradient))), false),
            None => (None, true),
        };
    }
    if let Some(solid) = doc.child(node, W14, "solidFill") {
        return match DrawColor::read_in(doc, solid, ColorNames::Word2010, reader.drawing_warnings())
        {
            Some(color) => (Some(TextFill::Solid(color)), false),
            None => (None, translucent(reader, solid)),
        };
    }
    (None, false)
}

/// Whether the color of a solid fill `fill` is not opaque: its transparency is above 0.
fn translucent(reader: &mut PartReader, fill: NodeId) -> bool {
    transparency(reader, fill).is_some_and(|transparency| transparency > 0)
}

/// A run property that shows a feature that F-Office does not draw, when its value draws
/// something (**Unsupported run property**). The run keeps it with the part that sets it
/// ([`UnsupportedProperties`]), and the layout warns of its feature
/// ([`UnsupportedProperty::feature`]) once for each paragraph whose text shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnsupportedProperty {
    /// An outline of the glyphs (`w:outline`).
    Outline,
    /// A shadow of the glyphs (`w:shadow`).
    Shadow,
    /// An emboss (`w:emboss`).
    Emboss,
    /// An imprint (`w:imprint`).
    Imprint,
    /// A double strike (`w:dstrike`), which F-Office draws as a single strike on a target
    /// whose quirk `UnderlineForms` is `AllSingle`.
    DoubleStrike,
    /// An emphasis mark (`w:em`), on a target whose quirk `EmphasisMarks` is `Undrawn`.
    Emphasis,
    /// Two lines in one or text turned in its line (`w:eastAsianLayout`).
    EastAsianLayout,
    /// A text effect of Word 2010.
    Effect(TextEffect),
    /// A fill of the text (`w14:textFill`), which F-Office draws in the run's color.
    TextFill,
    /// A fill of the line along the outline of the glyphs (`w14:textOutline`).
    TextOutlineFill,
}

impl UnsupportedProperty {
    /// Every unsupported property, which the tests read each of.
    #[cfg(test)]
    pub const ALL: [Self; 14] = [
        Self::Outline,
        Self::Shadow,
        Self::Emboss,
        Self::Imprint,
        Self::DoubleStrike,
        Self::Emphasis,
        Self::EastAsianLayout,
        Self::Effect(TextEffect::Glow),
        Self::Effect(TextEffect::Shadow),
        Self::Effect(TextEffect::Reflection),
        Self::Effect(TextEffect::Scene),
        Self::Effect(TextEffect::Depth),
        Self::TextFill,
        Self::TextOutlineFill,
    ];

    /// The feature that the property shows.
    #[must_use]
    pub const fn feature(self) -> Feature {
        match self {
            Self::Outline | Self::Shadow | Self::Emboss | Self::Imprint | Self::Effect(_) => {
                Feature::TextEffect
            }
            Self::DoubleStrike => Feature::DoubleStrike,
            Self::Emphasis | Self::EastAsianLayout => Feature::EastAsianLayout,
            Self::TextFill => Feature::TextFill,
            Self::TextOutlineFill => Feature::TextOutlineFill,
        }
    }
}

/// The unsupported properties that the layers of a run's cascade set, each with whether it shows
/// its feature and the part that sets it, in the order of [`UnsupportedProperty`]. A layer that
/// sets a property replaces the value of the layers below it, also to turn it off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnsupportedProperties(Vec<(UnsupportedProperty, SetIn<bool>)>);

impl UnsupportedProperties {
    /// Sets `property` to `shows`, in the place of a value that a layer below set.
    pub(crate) fn set(&mut self, property: UnsupportedProperty, shows: SetIn<bool>) {
        match self.0.binary_search_by_key(&property, |(set, _)| *set) {
            Ok(at) => {
                if let Some((_, value)) = self.0.get_mut(at) {
                    *value = shows;
                }
            }
            Err(at) => self.0.insert(at, (property, shows)),
        }
    }

    /// Leaves the shadow of the run's text (`w14:shadow`) out, as one that F-Office draws.
    pub(crate) fn shadow_drawn(&mut self) {
        let shadow = UnsupportedProperty::Effect(TextEffect::Shadow);
        self.0.retain(|(set, _)| *set != shadow);
    }

    /// Leaves the glow of the run's text (`w14:glow`) out, as one that F-Office draws.
    pub(crate) fn glow_drawn(&mut self) {
        let glow = UnsupportedProperty::Effect(TextEffect::Glow);
        self.0.retain(|(set, _)| *set != glow);
    }

    /// Leaves the reflection of the run's text (`w14:reflection`) out, as one that F-Office draws.
    pub(crate) fn reflection_drawn(&mut self) {
        let reflection = UnsupportedProperty::Effect(TextEffect::Reflection);
        self.0.retain(|(set, _)| *set != reflection);
    }

    /// Leaves drawn legacy WordprocessingML text effects (`w:shadow`, `w:outline`, `w:emboss`,
    /// `w:imprint`) out of the unsupported properties list.
    pub(crate) fn legacy_effects_drawn(&mut self) {
        self.0.retain(|(set, _)| {
            !matches!(
                set,
                UnsupportedProperty::Outline
                    | UnsupportedProperty::Shadow
                    | UnsupportedProperty::Emboss
                    | UnsupportedProperty::Imprint
            )
        });
    }

    /// Overlays the properties that `other` sets on these.
    fn apply(&mut self, other: &Self) {
        for (property, shows) in &other.0 {
            self.set(*property, shows.clone());
        }
    }

    /// The features that the properties show, each with the name of the part that sets the
    /// property, in the order of [`UnsupportedProperty`].
    pub fn shown(&self) -> impl Iterator<Item = (Feature, &std::rc::Rc<f_office_warnings::Name>)> {
        self.0
            .iter()
            .filter(|(_, shows)| shows.value)
            .map(|(property, shows)| (property.feature(), &shows.part))
    }
}

/// A text effect of Word 2010 in a run's properties ([MS-DOCX] 2.6.1), which F-Office does not
/// draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TextEffect {
    /// A glow around the glyphs (`w14:glow`).
    Glow,
    /// A shadow (`w14:shadow`).
    Shadow,
    /// A reflection (`w14:reflection`).
    Reflection,
    /// The camera and the light of a 3-D look (`w14:scene3d`).
    Scene,
    /// The bevels, the extrusion and the contour of a 3-D look (`w14:props3d`).
    Depth,
}

impl TextEffect {
    /// The effect that the element `local` of the `w14` namespace gives, if any.
    fn named(local: &str) -> Option<Self> {
        Some(match local {
            "glow" => Self::Glow,
            "shadow" => Self::Shadow,
            "reflection" => Self::Reflection,
            "scene3d" => Self::Scene,
            "props3d" => Self::Depth,
            _ => return None,
        })
    }

    /// Whether Word draws the text of a run with the effect as filled paths, whatever its
    /// values.
    fn draws_paths(self) -> bool {
        matches!(self, Self::Reflection | Self::Depth)
    }

    /// Whether the effect, with the values of `node`, draws something that can be seen. Each
    /// size, percentage and angle of these types is 0 when it is missing ([MS-DOCX] 2.5:
    /// `CT_Glow`, `CT_Shadow`, `CT_Reflection`, `CT_Bevel`, `CT_Props3D`), so these draw
    /// nothing: a glow of no radius, a shadow or a reflection scaled to 0 on one axis, a
    /// reflection of no opacity at its start and its end, a glow or a shadow of a color whose
    /// transparency is whole, and a 3-D look without a bevel of some width and height, an extrusion or
    /// a contour.
    ///
    /// A scene counts when its camera has a preset other than the flat view from the front
    /// (`orthographicFront`). The camera of text has a preset and nothing else ([MS-DOCX]
    /// 2.6.3.2, `CT_Camera`), so this check reads no turn, unlike the check of a shape's 3-D
    /// look, whose DrawingML camera can turn (`a:rot`). [MS-DOCX] Appendix B, note 51, says
    /// that Word 2010 and later write `orthographicFront` and ignore the preset when they read
    /// it, so this warning is conservative: an extra warning is safer than silently skipping an
    /// effect.
    fn shows(self, reader: &mut PartReader, node: NodeId) -> bool {
        let doc = reader.doc;
        let seen = |reader: &mut PartReader| {
            transparency(reader, node).is_none_or(|transparency| transparency < DRAWING_WHOLE)
        };
        match self {
            Self::Glow => size(reader, node, "rad") > 0 && seen(reader),
            Self::Shadow => scaled(reader, node) && seen(reader),
            Self::Reflection => {
                scaled(reader, node)
                    && (percent(reader, node, "stA") > 0 || percent(reader, node, "endA") > 0)
            }
            Self::Scene => doc.child(node, W14, "camera").is_some_and(|camera| {
                doc.attribute(camera, Some(W14), "prst") != Some("orthographicFront")
            }),
            Self::Depth => {
                let bevel = ["bevelT", "bevelB"]
                    .into_iter()
                    .filter_map(|name| doc.child(node, W14, name))
                    .any(|bevel| size(reader, bevel, "w") > 0 && size(reader, bevel, "h") > 0);
                bevel || size(reader, node, "extrusionH") > 0 || size(reader, node, "contourW") > 0
            }
        }
    }
}

/// The size in EMU of the attribute `name` of a text effect's element `node`
/// (`ST_PositiveCoordinate`), 0 when it is missing or does not read.
fn size(reader: &mut PartReader, node: NodeId, name: &str) -> i64 {
    reader
        .or_missing_in(node, (Some(W14), name), f_office_drawingml::emus)
        .unwrap_or(0)
}

/// The percentage in 1,000ths of a percent of the attribute `name` of a text effect's element
/// `node` (`ST_Percentage`, `ST_PositiveFixedPercentage`), 0 when it is missing or does not
/// read.
fn percent(reader: &mut PartReader, node: NodeId, name: &str) -> i64 {
    reader
        .or_missing_in(
            node,
            (Some(W14), name),
            f_office_drawingml::color::percentage,
        )
        .unwrap_or(0)
}

/// Whether a shadow or a reflection keeps a size on both axes: a scale (`sx`, `sy`) of 0 shrinks
/// it to nothing, and a negative scale flips it.
fn scaled(reader: &mut PartReader, node: NodeId) -> bool {
    percent(reader, node, "sx") != 0 && percent(reader, node, "sy") != 0
}

/// The transparency of the color of a fill or an effect `node`, in 1,000ths of a percent: the
/// value of its color's `w14:alpha`, which Word writes as the share of the color that lets the
/// page show through, unlike DrawingML's `a:alpha`; `None` for a color without one, which is
/// opaque.
fn transparency(reader: &mut PartReader, node: NodeId) -> Option<i64> {
    let doc = reader.doc;
    let alpha = doc
        .child_elements(node)
        .find_map(|color| doc.child(color, W14, "alpha"))?;
    reader.or_missing_in(
        alpha,
        (Some(W14), "val"),
        f_office_drawingml::color::percentage,
    )
}

/// Parsed inline character border (`w:rPr/w:bdr`): the resolved border (when a visible line style
/// or `w:val="none"` with positive `w:space` is present) and whether it is active for PDF space
/// splitting (visible line style or `w:frame="1"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RunBorderSpec {
    /// Resolved border for layout padding and box drawing; `None` for `w:val="nil"` or
    /// `w:val="none"` with zero `w:space`.
    pub(crate) border: Option<Border>,
    /// Whether spaces inside the run split into separate PDF text objects (visible style or
    /// `w:frame="1"`).
    pub(crate) active: bool,
}

impl RunBorderSpec {
    /// Vertical room added above and below a non-blank run by this character border.
    pub(crate) fn vertical_room(&self) -> Length {
        self.border
            .map_or(Length::ZERO, |border| border.total_width() + border.space)
    }
}

/// Reads a `w:rPr/w:fitText` element (`w:val` twips measure and optional `w:id`).
fn read_fit_text(reader: &mut PartReader, node: NodeId) -> Option<FitText> {
    let width = reader.twips(node, "val")?;
    let id = reader
        .doc
        .attribute(node, Some(W), "id")
        .and_then(|value| value.trim().parse::<i64>().ok())
        .unwrap_or(0);
    Some(FitText { width, id })
}

/// Reads a character border (`w:rPr/w:bdr`).
fn read_run_border(reader: &mut PartReader, node: NodeId) -> RunBorderSpec {
    let doc = reader.doc;
    let val = doc.attribute(node, Some(W), "val");
    let style = val
        .and_then(|name| BORDER_LINE.find(name))
        .map(|(style, ..)| reader.border_styles().drawn(*style));
    let visible = style.is_some_and(|s| s != LineStyle::None);
    let frame = doc.attribute(node, Some(W), "frame").and_then(on_off::read) == Some(true);
    let space = Length::from_points(reader.whole_number(node, "space").unwrap_or(0))
        .unwrap_or(Length::ZERO);
    let border = match style {
        Some(style) if style != LineStyle::None => {
            let line = Length::from_eighth_points(reader.whole_number(node, "sz").unwrap_or(0))
                .unwrap_or(Length::ZERO);
            let color = read_underline_color(reader, node).unwrap_or(Color::Auto);
            let dash = super::border::dash_of(doc, node);
            let shadow = doc
                .attribute(node, Some(W), "shadow")
                .and_then(on_off::read)
                == Some(true);
            Some(Border {
                dash,
                shadow,
                ..Border::new(super::border::border_parts(style, line), space, color)
            })
        }
        _ if val == Some("none") && space > Length::ZERO => Some(Border::none(space)),
        _ => None,
    };
    RunBorderSpec {
        border,
        active: visible || frame,
    }
}
