use f_office_units::Length;

use f_office_fonts::FamilyName;
use f_office_paint::{Join, Outline, Rgb};

use super::{
    Edges, MathRoom, ScriptMove, ScriptScale, SpaceKind, SymbolFont, background, outline,
    size_and_rise, symbol_stand_in,
};
use crate::character_class::CharacterClass;
use crate::props::{
    Highlight, HighlightColor, Limit, MathScript, MathStep, OutlineColor, RunProps, TextOutline,
    VerticalAlign,
};
use crate::quirks::{
    DisplayFractionRoom, HighlightColors, LineHeight, MirroredBracketText, ScriptRoom,
    ShapedGlyphText, SymbolText, TextOutlineColor,
};

/// One dot of a layout device with `dots` per inch.
fn per_inch(dots: i64) -> crate::grid::Dot {
    crate::grid::Device::per_inch(dots).unwrap().dot_size()
}

/// The size and rise of a run of an equation, with a font that gives limits and delimiters no
/// shift.
fn math_size_and_rise(
    props: &RunProps,
    script: MathScript,
    dot: crate::grid::Dot,
) -> (Length, Length, bool) {
    let (size, rise, in_fraction, _) =
        super::math_size_and_rise(props, script, dot, &|_, _| None, &|_, _| None);
    (size, rise, in_fraction)
}

/// A black face of the first font with the metrics `metrics`, of the size `size` also for its
/// line, whose line height `line_height` gives, with no lines, rise, background or effects.
fn plain_face(metrics: crate::FaceMetrics, size: Length, line_height: LineHeight) -> super::Face {
    super::Face {
        font: f_office_fonts::FontId::from_index(0),
        metrics,
        size,
        line_size: size,
        single_line: super::SingleLine::of(line_height),
        color: Rgb::BLACK,
        lines: super::RunLines::default(),
        background: None,
        background_source: super::BackgroundSource::Shading,
        rise: Length::ZERO,
        raised: Length::ZERO,
        math: crate::text::MathFace::default(),
        outline: None,
        text_fill: super::DrawnTextFill::Solid,
        effect: false,
        shadow_room: super::ShadowRoom::default(),
        shadow: None,
        glow: None,
        reflection: None,
        relief: None,
        emphasis: None,
        kerned: false,
        east_asian_script: None,
        ligatures: false,
        scale: None,
        border: super::face::RunBorder::None,
        border_room: Length::ZERO,
        border_spec: None,
        balance_width: crate::text::BalanceWidth::AverageWidth,
        balance_bold_upm: None,
        math_symbol: None,
        color_emoji: super::ColorEmojiMode::Color,
        standing: super::Standing::default(),
    }
}

/// A font whose glyph IDs are the characters, 100 of 1000 units wide. "fi" joins into
/// glyph 500, which is 150 units wide and kerns with "x" by -20. The pair "f" and "i"
/// would kern by -999, which a ligature must skip.
struct Joining;

impl crate::Fonts for Joining {
    /// One regular face, so that bold text is synthetic bold.
    fn face(&self, _family: &FamilyName, bold: bool, _italic: bool) -> Option<crate::ChosenFace> {
        Some(crate::ChosenFace {
            font: f_office_fonts::FontId::from_index(0),
            metrics: crate::FaceMetrics {
                units_per_em: 1000,
                hhea_ascender: 800,
                hhea_descender: -200,
                hhea_line_gap: 0,
                descent: 200,
                underline_position: -100,
                underline_thickness: 50,
                strikeout_position: 250,
                strikeout_thickness: 50,
                superscript_offset: 0,
                subscript_offset: 0,
                superscript_size: 0,
                subscript_size: 0,
                line_top: 800,
                script_top: 800,
                east_asian: false,
                average_width: 500,
                target_units_per_em: None,
            },
            synthetic_bold: bold,
            synthetic_italic: false,
            stands_in: false,
        })
    }

    fn glyph(&self, _font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Some(u32::from(ch))
    }

    fn advance(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Some(if glyph == 500 { 150 } else { 100 })
    }

    fn kerning(
        &self,
        _font: f_office_fonts::FontId,
        left: u32,
        right: u32,
        _table: crate::KerningTable,
    ) -> i32 {
        match (left, char::from_u32(right)) {
            (500, Some('x')) => -20,
            (102, Some('i')) => -999,
            _ => 0,
        }
    }

    fn ligatures(
        &self,
        _font: f_office_fonts::FontId,
        glyphs: &[u32],
    ) -> Vec<f_office_fonts::Ligature> {
        glyphs
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair == &[102, 105])
            .map(|(start, _)| f_office_fonts::Ligature {
                start,
                len: 2,
                glyph: 500,
            })
            .collect()
    }
}

/// Fonts that have only the families in the list, each as the font with its index.
struct Only(&'static [&'static str]);

impl crate::Fonts for Only {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        let index = self.0.iter().position(|name| family.is(name))?;
        let font = f_office_fonts::FontId::from_index(u32::try_from(index).ok()?);
        Joining
            .face(family, bold, italic)
            .map(|chosen| crate::ChosenFace { font, ..chosen })
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn family_name(&self, font: f_office_fonts::FontId) -> Option<String> {
        let index = usize::try_from(font.index()).ok()?;
        self.0.get(index).map(|name| (*name).to_owned())
    }
}

/// The index of the font that a run of the named font gets from [`Only`] fonts.
/// A name of `+minor` stands for the theme's minor font.
fn chosen(fonts: &Only, theme: &crate::styles::Theme, name: Option<&str>) -> u32 {
    use crate::props::FontRef;
    let table = crate::styles::FontTable::default();
    let props = RunProps {
        font_ascii: name.map(|name| match name {
            "+minor" => FontRef::MinorLatin,
            name => FontRef::Name(name.into()),
        }),
        ..RunProps::default()
    };
    let mut shaper = super::Shaper::new(fonts, theme, &table, &super::ShaperSettings::base());
    let face = shaper.face(&props, true).unwrap();
    shaper.faces[face.0].font.index()
}

#[test]
fn only_fonts_measure_like_joining_fonts() {
    use crate::Fonts as _;
    let fonts = Only(&["Cambria"]);
    let font = f_office_fonts::FontId::from_index(0);
    assert!(
        fonts
            .face(&FamilyName::from_static("Missing"), false, false)
            .is_none()
    );
    assert_eq!(fonts.glyph(font, 'a'), Some(97));
    assert_eq!(fonts.advance(font, 97), Some(100));
}

/// The fonts of [`Joining`] with a shaper for the text of a shaped script: a lam with an
/// alef after it is the one glyph 900, 300 units wide, which the font also maps to U+FEFB;
/// a lam with a meem after it is the one glyph 902, which the font maps to no character; a
/// Farsi yeh shares the glyph of the Arabic yeh; a fatha is glyph 901, takes no room
/// and stands 40 units right and 120 up; every other character is its own glyph, 90 units
/// wide where its own advance is 100. The glyphs come in the order of the text.
struct Shaping;

impl crate::Fonts for Shaping {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        match ch {
            '\u{FEFB}' => Some(900),
            '\u{06CC}' => Some(u32::from('\u{064A}')),
            _ => Joining.glyph(font, ch),
        }
    }

    fn advance(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Some(if glyph == 900 { 300 } else { 100 })
    }

    fn kerning(
        &self,
        _font: f_office_fonts::FontId,
        _left: u32,
        _right: u32,
        _table: crate::KerningTable,
    ) -> i32 {
        -30
    }

    fn shape(
        &self,
        _font: f_office_fonts::FontId,
        request: &f_office_fonts::ShapeRequest<'_>,
    ) -> Result<Vec<f_office_fonts::ShapedGlyph>, f_office_fonts::ShapeFailure> {
        let shaped = |glyph, advance, offset, cluster| f_office_fonts::ShapedGlyph {
            glyph,
            advance,
            offset,
            cluster,
        };
        let mut glyphs = Vec::new();
        let mut chars = request.text.char_indices().peekable();
        while let Some((at, ch)) = chars.next() {
            match ch {
                'ل' if chars.next_if(|&(_, next)| next == 'ا').is_some() => {
                    glyphs.push(shaped(900, 300, (0, 0), at));
                }
                'ل' if chars.next_if(|&(_, next)| next == 'م').is_some() => {
                    glyphs.push(shaped(902, 90, (0, 0), at));
                }
                '\u{064E}' => {
                    let base = glyphs.last().map_or(at, |g| g.cluster);
                    glyphs.push(shaped(901, 0, (40, 120), base));
                }
                '\u{06CC}' => glyphs.push(shaped(u32::from('\u{064A}'), 90, (0, 0), at)),
                ' ' => glyphs.push(shaped(u32::from(' '), 100, (0, 0), at)),
                _ => glyphs.push(shaped(u32::from(ch), 90, (0, 0), at)),
            }
        }
        Ok(glyphs)
    }
}

#[test]
fn mirrors_brackets_in_right_to_left_runs() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let text = |rtl, complex| {
        let props = RunProps {
            complex,
            rtl,
            ..RunProps::default()
        };
        let mut shaper =
            super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(&props, "(a) [\u{AB}]", &mut glyphs);
        glyphs.iter().map(|g| g.ch).collect::<String>()
    };
    assert_eq!(text(Some(true), None), ")a( ]\u{BB}[");
    assert_eq!(text(None, None), "(a) [\u{AB}]");
    assert_eq!(text(None, Some(true)), "(a) [\u{AB}]");
}

#[test]
fn writes_the_character_of_the_file_for_a_mirrored_bracket_when_the_quirk_says_so() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let glyphs = |rtl, written| {
        let props = RunProps {
            rtl,
            ..RunProps::default()
        };
        let mut shaper = super::Shaper::new(
            &Joining,
            &theme,
            &table,
            &super::ShaperSettings::base_with(|p| p.with_variant(written)),
        );
        let mut glyphs = Vec::new();
        shaper.measure(&props, "(a] {7\u{BB}", &mut glyphs);
        glyphs
    };
    let text = |glyphs: &[super::Glyph]| glyphs.iter().map(|g| g.ch).collect::<String>();
    let as_in_file = glyphs(Some(true), MirroredBracketText::AsInFile);
    let mirrored = glyphs(Some(true), MirroredBracketText::Mirrored);
    assert_eq!(text(&as_in_file), "(a] {7\u{BB}");
    assert_eq!(text(&mirrored), ")a[ }7\u{AB}");
    // The quirk changes the written character only: the glyph drawn is the mirrored one.
    let drawn = |glyphs: &[super::Glyph]| glyphs.iter().map(|g| g.id).collect::<Vec<_>>();
    assert_eq!(drawn(&as_in_file), drawn(&mirrored));
    // A bracket of a run without `w:rtl` is not mirrored, so the quirk does not touch it.
    let plain = glyphs(None, MirroredBracketText::AsInFile);
    assert_eq!(text(&plain), "(a] {7\u{BB}");
    assert_ne!(drawn(&plain), drawn(&as_in_file));
}

#[test]
fn gives_unit_brackets_a_mirrored_glyph_by_the_east_asian_font() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    // For each bracket of the run, its mirrored glyph as the glyph ID of the other bracket
    // with the character written for it, or none.
    let mirrors = |east_asian: Option<&str>, rtl, text: &str| {
        let props = RunProps {
            rtl,
            font_east_asia: east_asian
                .map(|name| Box::new(crate::props::FontRef::Name(name.into()))),
            ..RunProps::default()
        };
        let mut shaper = super::Shaper::new(
            &Joining,
            &theme,
            &table,
            &super::ShaperSettings::base_with(|p| p.with_variant(MirroredBracketText::AsInFile)),
        );
        let mut glyphs = Vec::new();
        shaper.measure(&props, text, &mut glyphs);
        let id_of = |ch| glyphs.iter().find(|g| g.ch == ch).map(|g| g.id);
        glyphs
            .iter()
            .filter(|g| matches!(g.ch, '(' | ')'))
            .map(|g| {
                g.unit_mirror.map(|m| {
                    let other = if g.ch == '(' { ')' } else { '(' };
                    (m.ch, Some(m.id) == id_of(other))
                })
            })
            .collect::<Vec<_>>()
    };
    let mirrored = [Some(('(', true)), Some((')', true))];
    let none = [None, None];
    // No East Asian font at any level, or Times New Roman: the mirrored glyph, written as the
    // bracket of the file.
    assert_eq!(mirrors(None, None, "\u{0628} (7)"), mirrored);
    assert_eq!(
        mirrors(Some("Times New Roman"), None, "\u{0628} (7)"),
        mirrored
    );
    assert_eq!(
        mirrors(Some("times new roman"), None, "(7) \u{05D0}"),
        mirrored
    );
    // Another East Asian font, a missing one too: none.
    assert_eq!(mirrors(Some("Arial"), None, "\u{0628} (7)"), none);
    assert_eq!(mirrors(Some("Missing Face"), None, "\u{0628} (7)"), none);
    // A run without a right-to-left letter, and a run with `w:rtl`: none.
    assert_eq!(mirrors(None, None, "a (7)"), none);
    assert_eq!(mirrors(None, Some(true), "\u{0628} (7)"), none);
}

#[test]
fn takes_the_direction_of_a_computed_page_number_from_the_reader_of_fields() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let direction = |rtl, field_rtl| {
        let props = RunProps {
            rtl,
            field_rtl,
            ..RunProps::default()
        };
        let mut shaper =
            super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(&props, "7", &mut glyphs);
        glyphs.first().map(|g| g.direction)
    };
    let left = Some(super::RunDirection::LeftToRight);
    // The direction that the reader of fields gives decides, whatever the run's own says, and
    // the number keeps its UAX 9 classes.
    let unicode = crate::props::BidiLanguageClass::Unicode;
    let computed = Some(super::RunDirection::of(true, Some(unicode)));
    assert_eq!(direction(None, Some(true)), computed);
    assert_eq!(direction(Some(true), Some(false)), left);
    // Other text has the direction of its own run, with the class of a run without a bidi
    // language.
    let right = Some(super::RunDirection::of(true, None));
    assert_eq!(direction(Some(true), None), right);
    assert_eq!(direction(None, None), left);
}

/// A glyph of [`shaped_run`].
type ShapedRow = (char, u32, i64, bool, (i64, i64));

/// The glyphs of `text` with the fonts `fonts` at 10 pt: the character, the glyph ID, the
/// advance in twentieths of a point, whether it is a part, and the offset in the same unit.
fn shaped_run(fonts: &dyn crate::Fonts, text: &str) -> Vec<ShapedRow> {
    shaped_run_with(fonts, text, &super::ShaperSettings::base())
}

/// The glyphs of `text` as [`shaped_run`] gives them, with the decisions `settings`.
fn shaped_run_with(
    fonts: &dyn crate::Fonts,
    text: &str,
    settings: &super::ShaperSettings,
) -> Vec<ShapedRow> {
    let props = RunProps {
        size: Some(20),
        size_cs: Some(20),
        kern: Some(2),
        ..RunProps::default()
    };
    shaped_run_of(fonts, &props, text, settings)
}

/// The glyphs of `text` in a run of the properties `props`, as [`shaped_run`] gives them, with
/// the decisions `settings`.
fn shaped_run_of(
    fonts: &dyn crate::Fonts,
    props: &RunProps,
    text: &str,
    settings: &super::ShaperSettings,
) -> Vec<ShapedRow> {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let twentieths = |length: Length| length.units() / Length::UNITS_PER_TWIP;
    let mut shaper = super::Shaper::new(fonts, &theme, &table, settings);
    let mut glyphs = Vec::new();
    shaper.measure(props, text, &mut glyphs);
    glyphs
        .iter()
        .map(|g| {
            let offset = (twentieths(g.offset.0), twentieths(g.offset.1));
            (g.ch, g.id, twentieths(g.advance), g.part, offset)
        })
        .collect()
}

#[test]
fn a_stretch_of_a_shaped_script_takes_the_glyphs_of_the_layout_tables() {
    // A beh, a lam with its alef, a space and a beh with a fatha. The letters have the
    // shaper's advance of 90 units, the ligature writes the character that the font maps
    // to its glyph and stands for the alef too, and the mark has its offset. The space
    // between Arabic words stays in the Arabic stretch with its own advance and character,
    // and the kerning of the run does not touch a shaped glyph.
    let glyphs = shaped_run(&Shaping, "بلا ب\u{064E}");
    assert_eq!(
        glyphs,
        [
            ('ب', u32::from('ب'), 18, false, (0, 0)),
            ('\u{FEFB}', 900, 60, false, (0, 0)),
            (' ', u32::from(' '), 20, false, (0, 0)),
            ('ب', u32::from('ب'), 18, false, (0, 0)),
            ('\u{064E}', 901, 0, false, (8, 24)),
        ]
    );
}

#[test]
fn arabic_space_and_punctuation_stay_in_the_arabic_stretch_when_sharing_its_face() {
    /// Fake font whose OpenType shaper kerns `و` before ` ` or `.` by -20 units and ` ` before
    /// `ك` by -30 units, and whose character map maps an Arabic control character onto space so
    /// we verify `LowestMappedCharacter` never rewrites `' '` to an Arabic code point.
    struct ArabicSpaceKern;
    impl crate::Fonts for ArabicSpaceKern {
        fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
            Joining.face(family, bold, italic)
        }
        fn glyph(&self, _font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            Some(if ch == '\u{061C}' {
                u32::from(' ')
            } else {
                u32::from(ch)
            })
        }
        fn advance(&self, _font: f_office_fonts::FontId, _glyph: u32) -> Option<u16> {
            Some(100)
        }
        fn shape(
            &self,
            _font: f_office_fonts::FontId,
            request: &f_office_fonts::ShapeRequest<'_>,
        ) -> Result<Vec<f_office_fonts::ShapedGlyph>, f_office_fonts::ShapeFailure> {
            let chars: Vec<(usize, char)> = request.text.char_indices().collect();
            let mut out = Vec::with_capacity(chars.len());
            for (i, &(at, ch)) in chars.iter().enumerate() {
                let next = chars.get(i + 1).map(|&(_, c)| c);
                let (adv, xoff) = match (ch, next) {
                    ('و', Some(' ' | '.')) => (80, -20),
                    (' ', Some('ك')) => (70, -30),
                    _ => (100, 0),
                };
                out.push(f_office_fonts::ShapedGlyph {
                    glyph: u32::from(ch),
                    advance: adv,
                    offset: (xoff, 0),
                    cluster: at,
                });
            }
            Ok(out)
        }
    }

    let glyphs = shaped_run(&ArabicSpaceKern, "أو كتب");
    assert_eq!(
        glyphs,
        [
            ('أ', u32::from('أ'), 20, false, (0, 0)),
            ('و', u32::from('و'), 16, false, (-4, 0)),
            (' ', u32::from(' '), 14, false, (-6, 0)),
            ('ك', u32::from('ك'), 20, false, (0, 0)),
            ('ت', u32::from('ت'), 20, false, (0, 0)),
            ('ب', u32::from('ب'), 20, false, (0, 0)),
        ]
    );
    let punct = shaped_run(&ArabicSpaceKern, "أو.الم");
    assert_eq!(punct[1], ('و', u32::from('و'), 16, false, (-4, 0)));
    assert_eq!(punct[2], ('.', u32::from('.'), 20, false, (0, 0)));

    // When `rtl` and `cs` are unset, Arabic characters take the ASCII slot rather than `w:cs`, so
    // the entire Arabic phrase stays in the ASCII face; when `rtl` is set, the whole run takes
    // the complex-script face.
    let diff_fonts = Only(&["Latin", "Complex"]);
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Latin".into())),
        font_hansi: Some(crate::props::FontRef::Name("Latin".into())),
        font_cs: Some(Box::new(crate::props::FontRef::Name("Complex".into()))),
        ..RunProps::default()
    };
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper =
        super::Shaper::new(&diff_fonts, &theme, &table, &super::ShaperSettings::base());
    let mut mixed = Vec::new();
    shaper.measure(&props, "أو الم", &mut mixed);
    assert_eq!(
        mixed
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<_>>(),
        [0, 0, 0, 0, 0, 0]
    );
    let rtl_props = RunProps {
        rtl: Some(true),
        ..props
    };
    let mut rtl_mixed = Vec::new();
    shaper.measure(&rtl_props, "أو الم", &mut rtl_mixed);
    assert_eq!(
        rtl_mixed
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<_>>(),
        [1, 1, 1, 1, 1, 1]
    );
}

#[test]
fn a_shaped_glyph_writes_the_lowest_character_that_the_font_maps_to_it() {
    // A Farsi yeh draws the glyph that the font shares with the Arabic yeh, and writes the
    // lower of the two. A ligature that the font maps to no character keeps its letters:
    // the second is a part of the glyph.
    let glyphs = shaped_run(&Shaping, "\u{06CC}لم");
    assert_eq!(
        glyphs,
        [
            ('\u{064A}', u32::from('\u{064A}'), 18, false, (0, 0)),
            ('ل', 902, 18, false, (0, 0)),
            ('م', u32::from('م'), 0, true, (0, 0)),
        ]
    );
}

#[test]
fn a_shaped_glyph_writes_the_letters_of_the_document_when_the_quirk_says_so() {
    // A lam with its alef, which the font draws as one glyph that it also maps to U+FEFB, and
    // a Farsi yeh, whose glyph the font shares with the Arabic yeh. The glyphs drawn are the
    // same under both values; only their characters differ.
    let text = "\u{0644}\u{0627}\u{06CC}";
    let letters = shaped_run_with(
        &Shaping,
        text,
        &super::ShaperSettings::base_with(|p| p.with_variant(ShapedGlyphText::ClusterLetters)),
    );
    let lowest = shaped_run_with(
        &Shaping,
        text,
        &super::ShaperSettings::base_with(|p| {
            p.with_variant(ShapedGlyphText::LowestMappedCharacter)
        }),
    );
    // The ligature writes the lam, and the alef becomes a part of it that takes no room.
    assert_eq!(
        letters,
        [
            ('\u{0644}', 900, 60, false, (0, 0)),
            ('\u{0627}', u32::from('\u{0627}'), 0, true, (0, 0)),
            ('\u{06CC}', u32::from('\u{064A}'), 18, false, (0, 0)),
        ]
    );
    assert_eq!(
        lowest,
        [
            ('\u{FEFB}', 900, 60, false, (0, 0)),
            ('\u{064A}', u32::from('\u{064A}'), 18, false, (0, 0)),
        ]
    );
}

#[test]
fn a_part_of_a_ligature_takes_no_character_spacing() {
    // A lam with its alef and a yeh, in a run whose characters are 4 twentieths of a point
    // closer. The ligature takes the spacing once for both its letters, and the alef, a part
    // of it, keeps no room, as the yeh after it takes the spacing once.
    let props = RunProps {
        size: Some(20),
        size_cs: Some(20),
        spacing: Some(Length::from_units(-4 * Length::UNITS_PER_TWIP)),
        ..RunProps::default()
    };
    let settings =
        super::ShaperSettings::base_with(|p| p.with_variant(ShapedGlyphText::ClusterLetters));
    assert_eq!(
        shaped_run_of(&Shaping, &props, "\u{0644}\u{0627}\u{064A}", &settings),
        [
            ('\u{0644}', 900, 56, false, (0, 0)),
            ('\u{0627}', u32::from('\u{0627}'), 0, true, (0, 0)),
            ('\u{064A}', u32::from('\u{064A}'), 14, false, (0, 0)),
        ]
    );
}

#[test]
fn measures_a_text_of_many_shaped_words_with_one_look_at_a_stretch_for_each_character() {
    // 20,000 words of two behs, each with a space after it, make 20,000 stretches. A search
    // of all stretches for each character would look at about 2 · 60,000 · 20,000 of them.
    const WORDS: usize = 20_000;
    let text = "بب ".repeat(WORDS);
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Shaping, &theme, &table, &super::ShaperSettings::base());
    let mut glyphs = Vec::new();
    super::STRETCH_LOOKS.with(|looks| looks.set(0));
    shaper.measure(&RunProps::default(), &text, &mut glyphs);
    let looks = super::STRETCH_LOOKS.with(std::cell::Cell::get);
    assert!(looks <= 3 * WORDS, "{looks} looks");
    // Each beh takes the glyph of the layout tables, and each space the glyph of the
    // character map, in the order of the text.
    let ids: Vec<u32> = glyphs.iter().map(|g| g.id).collect();
    let word = [u32::from('ب'), u32::from('ب'), u32::from(' ')];
    assert_eq!(ids, word.repeat(WORDS));
    // Every beh has the one advance that the shaper gives it.
    let advances: std::collections::BTreeSet<Length> = glyphs
        .iter()
        .filter(|g| g.id == u32::from('ب'))
        .map(|g| g.advance)
        .collect();
    assert_eq!(advances.len(), 1);
}

#[test]
fn a_caller_without_a_shaper_draws_the_characters_and_the_shaper_keeps_the_cause() {
    let glyphs = shaped_run(&Joining, "بلا");
    let ids: Vec<u32> = glyphs.iter().map(|g| g.1).collect();
    assert_eq!(ids, "بلا".chars().map(u32::from).collect::<Vec<_>>());
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    shaper.measure(&RunProps::default(), "ب", &mut Vec::new());
    let notes = shaper.take_notes();
    let causes: Vec<_> = notes.unshaped.iter().map(|&(_, c)| c).collect();
    assert_eq!(causes, [f_office_fonts::ShapeFailure::NoShaper]);
    assert_eq!(shaper.take_notes(), super::FontNotes::default());
}

#[test]
fn a_fork_starts_with_no_notes_and_gives_its_own_back() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    shaper.measure(&RunProps::default(), "ب", &mut Vec::new());
    let mut fork = shaper.fork();
    assert_eq!(fork.take_notes(), super::FontNotes::default());
    fork.measure(&RunProps::default(), "ب", &mut Vec::new());
    let own = shaper.take_notes();
    shaper.add_notes(own.clone());
    shaper.add_notes(fork.take_notes());
    // The same note from both is one note, as in a set.
    assert_eq!(shaper.take_notes(), own);
}

#[test]
fn draws_complex_script_characters_with_the_complex_script_font() {
    use crate::props::FontRef;
    let fonts = Only(&["Latin", "Complex"]);
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let props = RunProps {
        font_ascii: Some(FontRef::Name("Latin".into())),
        font_hansi: Some(FontRef::Name("Latin".into())),
        font_cs: Some(Box::new(FontRef::Name("Complex".into()))),
        ..RunProps::default()
    };
    let fonts_of = |props: &RunProps, text: &str| {
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(props, text, &mut glyphs);
        glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<_>>()
    };
    // Without `w:rtl` or `w:cs`, Hebrew and Arabic letters take the ASCII font rather than
    // `w:cs`, matching Word's complex-script slot rules.
    assert_eq!(fonts_of(&props, "a \u{05D0}\u{0628}"), [0, 0, 0, 0]);
    // Chinese, Japanese and Korean characters take the East Asian font, and without one
    // the run's other font.
    let east_asian = RunProps {
        font_east_asia: Some(Box::new(FontRef::Name("Complex".into()))),
        ..props.clone()
    };
    assert_eq!(
        fonts_of(&east_asian, "a\u{4E2D}\u{3042}\u{AC00}"),
        [0, 1, 1, 1]
    );
    assert_eq!(fonts_of(&props, "a\u{4E2D}"), [0, 0]);
    // In a complex-script (`w:cs`) or right-to-left (`w:rtl`) run, every character takes `w:cs`.
    let cs = RunProps {
        complex: Some(true),
        ..props.clone()
    };
    assert_eq!(fonts_of(&cs, "a \u{05D0}"), [1, 1, 1]);
    let rtl = RunProps {
        rtl: Some(true),
        ..props
    };
    assert_eq!(fonts_of(&rtl, "a \u{05D0}\u{0628}"), [1, 1, 1, 1]);
}

/// [`Only`] fonts in which the first font has no glyphs for East Asian characters.
struct LatinFirst(&'static [&'static str]);

impl crate::Fonts for LatinFirst {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Only(self.0).face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        if font.index() == 0 && CharacterClass::EastAsianFont.contains(ch) {
            return None;
        }
        Only(self.0).glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Only(self.0).advance(font, glyph)
    }
}

#[test]
fn draws_east_asian_glyphs_that_the_font_lacks_with_the_fallback_fonts() {
    use crate::props::FontRef;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    // The East Asian font is the Latin one, which has no glyph for the ideograph.
    let latin = Some(FontRef::Name("Latin".into()));
    let props = RunProps {
        font_ascii: latin.clone(),
        font_east_asia: latin.map(Box::new),
        ..RunProps::default()
    };
    let drawn = |fonts: &LatinFirst| {
        let mut shaper = super::Shaper::new(fonts, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(&props, "a\u{4E2D}", &mut glyphs);
        glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<_>>()
    };
    // MS Mincho comes first, then Yu Gothic, then Microsoft JhengHei.
    let all = LatinFirst(&["Latin", "Microsoft JhengHei", "Yu Gothic", "MS Mincho"]);
    assert_eq!(drawn(&all), [0, 3]);
    assert_eq!(
        drawn(&LatinFirst(&["Latin", "Microsoft JhengHei", "Yu Gothic"])),
        [0, 2]
    );
    assert_eq!(drawn(&LatinFirst(&["Latin", "Microsoft JhengHei"])), [0, 1]);
}

/// Fonts with a Latin face without East Asian glyphs, and a face of another family that the
/// caller gives for characters of the families that only the target has.
struct WithStandIn;

impl crate::Fonts for WithStandIn {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        LatinFirst(&["Latin"]).face(family, bold, italic)
    }

    fn glyph_stand_in(
        &self,
        family: &FamilyName,
        _: char,
        _: (Option<f_office_fonts::FaceClassification>, bool),
        (bold, italic): (bool, bool),
    ) -> Option<crate::ChosenFace> {
        let fonts = Only(&["Latin", "Stand-in"]);
        let stand_in = FamilyName::from_static("Stand-in");
        family
            .is("MS Mincho")
            .then(|| fonts.face(&stand_in, bold, italic))
            .flatten()
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        LatinFirst(&["Latin", "Stand-in"]).glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Only(&["Latin", "Stand-in"]).advance(font, glyph)
    }
}

#[test]
fn draws_east_asian_glyphs_of_fallback_fonts_that_the_caller_lacks_with_its_stand_in() {
    use crate::props::FontRef;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let latin = Some(FontRef::Name("Latin".into()));
    let props = RunProps {
        font_ascii: latin.clone(),
        font_east_asia: latin.map(Box::new),
        ..RunProps::default()
    };
    let mut shaper =
        super::Shaper::new(&WithStandIn, &theme, &table, &super::ShaperSettings::base());
    let mut glyphs = Vec::new();
    shaper.measure(&props, "a\u{4E2D}", &mut glyphs);
    let fonts = glyphs
        .iter()
        .map(|g| shaper.faces[g.face.0].font.index())
        .collect::<Vec<_>>();
    // MS Mincho, the first of the fallback fonts, is the family that the stand-in draws for.
    assert_eq!(fonts, [0, 1]);
}

/// The fonts of [`WithStandIn`] whose stand-in has only a regular face, so that it draws bold
/// and italic text with a synthetic bold or italic.
struct WithRegularStandIn;

impl crate::Fonts for WithRegularStandIn {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        WithStandIn.face(family, bold, italic)
    }

    fn glyph_stand_in(
        &self,
        family: &FamilyName,
        ch: char,
        like: (Option<f_office_fonts::FaceClassification>, bool),
        (bold, italic): (bool, bool),
    ) -> Option<crate::ChosenFace> {
        let regular = WithStandIn.glyph_stand_in(family, ch, like, (false, false))?;
        Some(crate::ChosenFace {
            synthetic_bold: bold,
            synthetic_italic: italic,
            ..regular
        })
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        WithStandIn.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        WithStandIn.advance(font, glyph)
    }
}

#[test]
fn the_scan_names_the_style_that_a_stand_in_draws_without() {
    use crate::props::FontRef;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let latin = Some(FontRef::Name("Latin".into()));
    let props = RunProps {
        font_ascii: latin.clone(),
        font_east_asia: latin.map(Box::new),
        bold: Some(true),
        ..RunProps::default()
    };
    let settings = super::ShaperSettings::base();
    let mut shaper = super::Shaper::new(&WithRegularStandIn, &theme, &table, &settings);
    shaper.measure(&props, "a\u{4E2D}", &mut Vec::new());
    // The stand-in of MS Mincho draws the East Asian character in a synthetic bold, and the
    // layout notes MS Mincho as a family without its bold face.
    let noted: Vec<_> = (shaper.take_notes().unstyled.into_iter())
        .filter(|((asked, _), _)| asked.as_deref() == Some("MS Mincho"))
        .flat_map(|(font, styles)| styles.into_iter().map(move |style| (font.clone(), style)))
        .collect();
    assert_eq!(
        noted.iter().map(|(_, style)| *style).collect::<Vec<_>>(),
        [super::FaceStyle::Bold]
    );
    // The scan names that face, so that a caller that has the family's own face fetches it
    // before the layout.
    let mut needs = Vec::new();
    shaper.collect_run_needs(&props, "a\u{4E2D}", &mut needs);
    for ((asked, tried), style) in noted {
        assert!(needs.contains(&(asked, tried, style)), "{needs:?}");
    }
}

/// [`Only`] fonts in which each family lacks the characters listed with it.
struct Lacking(&'static [(&'static str, &'static [char])]);

impl crate::Fonts for Lacking {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        let index = self.0.iter().position(|(name, _)| family.is(name))?;
        let font = f_office_fonts::FontId::from_index(u32::try_from(index).ok()?);
        Joining
            .face(family, bold, italic)
            .map(|chosen| crate::ChosenFace { font, ..chosen })
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        let index = usize::try_from(font.index()).ok()?;
        let (_, lacks) = self.0.get(index)?;
        (!lacks.contains(&ch))
            .then(|| Joining.glyph(font, ch))
            .flatten()
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn family_name(&self, font: f_office_fonts::FontId) -> Option<String> {
        let index = usize::try_from(font.index()).ok()?;
        self.0.get(index).map(|(name, _)| (*name).to_owned())
    }
}

/// A font that the layout or the scan names: the family asked for and the style of its face.
type NamedFace = (Option<String>, super::FaceStyle);

/// The faces that the layout of `text` in a run with `props` looks for and the caller of
/// `shaper` lacks, by its notes of faces of which it found none, of the style or at all, and
/// the faces that the scan of font needs names for that run.
fn noted_and_scanned(
    shaper: &mut super::Shaper<'_>,
    props: &RunProps,
    text: &str,
) -> (
    std::collections::BTreeSet<NamedFace>,
    std::collections::BTreeSet<NamedFace>,
) {
    shaper.measure(props, text, &mut Vec::new());
    let taken = shaper.take_notes();
    let noted = [taken.not_drawn, taken.faceless, taken.unstyled]
        .into_iter()
        .flatten()
        .flat_map(|((asked, _), styles)| styles.into_iter().map(move |s| (asked.clone(), s)))
        .collect();
    let mut needs = Vec::new();
    shaper.collect_run_needs(props, text, &mut needs);
    let scanned = (needs.into_iter())
        .map(|(asked, _, style)| (asked, style))
        .collect();
    (noted, scanned)
}

#[test]
fn the_scan_names_the_substitutes_of_an_en_space_only_outside_form_text() {
    use crate::props::FontRef;
    use crate::quirks::SubstituteFaces::ByBlock;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    // The caller has Latin alone, which lacks the en space.
    let fonts = Lacking(&[("Latin", &['\u{2002}'])]);
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(ByBlock));
    for form_text in [false, true] {
        let props = RunProps {
            font_ascii: Some(FontRef::Name("Latin".into())),
            form_text: Some(form_text),
            ..RunProps::default()
        };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        let (noted, scanned) = noted_and_scanned(&mut shaper, &props, "a\u{2002}b");
        // Outside form text the layout looks for the en space in its substitutes, which the
        // caller lacks; form text keeps it in Latin and looks in no other face.
        assert_eq!(noted.is_empty(), form_text, "form text {form_text}");
        assert_eq!(scanned, noted, "form text {form_text}");
    }
}

#[test]
fn the_scan_names_the_complex_script_style_of_the_ascii_font_of_right_to_left_digits() {
    use crate::props::FontRef;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    // Each font has a regular face alone, so that bold text takes a synthetic bold.
    let fonts = Only(&["Latin", "Arabic"]);
    let props = RunProps {
        font_ascii: Some(FontRef::Name("Latin".into())),
        font_cs: Some(Box::new(FontRef::Name("Arabic".into()))),
        rtl: Some(true),
        bold_cs: Some(true),
        ..RunProps::default()
    };
    let settings = super::ShaperSettings::base();
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let (noted, scanned) = noted_and_scanned(&mut shaper, &props, "\u{0627} 12");
    // The digits take Latin with the complex script bold, which the caller lacks.
    let latin_bold = (Some("Latin".to_owned()), super::FaceStyle::Bold);
    assert!(noted.contains(&latin_bold), "{noted:?}");
    assert_eq!(scanned, noted);
}

#[test]
fn the_scan_names_no_substitute_of_an_operator_that_a_math_run_draws_in_the_math_font() {
    use crate::props::FontRef;
    use crate::quirks::SubstituteFaces::ByBlock;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    // A math run in Latin, where neither Latin nor the math font has the arrow.
    let fonts = Lacking(&[
        ("Latin", &['\u{2192}']),
        (crate::math::MATH_FONT, &['\u{2192}']),
    ]);
    let props = RunProps {
        font_ascii: Some(FontRef::Name("Latin".into())),
        math: Some(true),
        ..RunProps::default()
    };
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(ByBlock));
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let (noted, scanned) = noted_and_scanned(&mut shaper, &props, "a\u{2192}b");
    // The layout draws the arrow in the math font and looks in no substitute.
    assert_eq!(noted, std::collections::BTreeSet::new());
    assert_eq!(scanned, noted);
}

#[test]
fn east_asian_glyph_fallback_is_sticky_until_reset() {
    use crate::props::FontRef;
    use crate::{ChosenFace, Fonts};
    struct SplitCjk(&'static [&'static str]);
    impl Fonts for SplitCjk {
        fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<ChosenFace> {
            Only(self.0).face(family, bold, italic)
        }
        fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            let name = self.0.get(font.index() as usize).copied().unwrap_or("");
            let covered = match name {
                "Calibri" | "Times New Roman" => !CharacterClass::EastAsianFont.contains(ch),
                "MS Mincho" => ch == '度',
                "Yu Gothic" => matches!(ch, '度' | '强'),
                "Microsoft JhengHei" | "SimSun" => matches!(ch, '度' | '强' | '动'),
                _ => false,
            };
            covered.then_some(1)
        }
        fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
            Only(self.0).advance(font, glyph)
        }
        fn layout_family(&self, font: f_office_fonts::FontId) -> Option<String> {
            self.0.get(font.index() as usize).map(|s| (*s).to_owned())
        }
    }
    let fonts = SplitCjk(&[
        "Calibri",
        "Times New Roman",
        "MS Mincho",
        "Yu Gothic",
        "Microsoft JhengHei",
        "SimSun",
    ]);
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let run = |name: &str, text: &str| {
        let f = Some(FontRef::Name(name.into()));
        let props = RunProps {
            font_ascii: f.clone(),
            font_east_asia: f.map(Box::new),
            ..RunProps::default()
        };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(&props, text, &mut glyphs);
        let names: Vec<&str> = glyphs
            .iter()
            .map(|g| fonts.0[shaper.faces[g.face.0].font.index() as usize])
            .collect();
        let unsticky: Vec<bool> = glyphs
            .iter()
            .map(|g| g.unsticky_ea_face.is_some())
            .collect();
        (names, unsticky)
    };
    // Calibri: 动 -> JhengHei, 强 stays JhengHei (with unsticky Yu Gothic), a resets to Yu Gothic.
    let (cal_names, cal_unsticky) = run("Calibri", "度强动强a强");
    assert_eq!(
        cal_names,
        [
            "MS Mincho",
            "Yu Gothic",
            "Microsoft JhengHei",
            "Microsoft JhengHei",
            "Calibri",
            "Yu Gothic"
        ]
    );
    assert_eq!(cal_unsticky, [false, false, false, true, false, false]);
    // Times New Roman: 动 -> SimSun, 强 stays SimSun (with unsticky Yu Gothic), a resets.
    let (tnr_names, tnr_unsticky) = run("Times New Roman", "度强动强a强");
    assert_eq!(
        tnr_names,
        [
            "MS Mincho",
            "Yu Gothic",
            "SimSun",
            "SimSun",
            "Times New Roman",
            "Yu Gothic"
        ]
    );
    assert_eq!(tnr_unsticky, [false, false, false, true, false, false]);
}

#[test]
fn draws_east_asian_text_of_a_missing_font_with_microsoft_yahei() {
    use crate::props::FontRef;
    let fonts = Only(&["Latin", "Microsoft YaHei"]);
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let props = RunProps {
        font_ascii: Some(FontRef::Name("Latin".into())),
        font_east_asia: Some(Box::new(FontRef::Name("Missing".into()))),
        ..RunProps::default()
    };
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &super::ShaperSettings::base());
    let mut glyphs = Vec::new();
    shaper.measure(&props, "a\u{4E2D}", &mut glyphs);
    let drawn: Vec<u32> = glyphs
        .iter()
        .map(|g| shaper.faces[g.face.0].font.index())
        .collect();
    // The Latin letter keeps its font, and the Chinese character takes Microsoft YaHei.
    assert_eq!(drawn, [0, 1]);
}

#[test]
fn draws_a_missing_font_with_the_font_of_its_east_asian_character_set() {
    use crate::props::FontRef;
    let fonts = Only(&[
        "Latin",
        "Microsoft YaHei",
        "Microsoft JhengHei",
        "Yu Gothic",
        "Malgun Gothic",
    ]);
    let xml = format!(
        r#"<w:fonts xmlns:w="{}"><w:font w:name="Big5"><w:charset w:val="88"/></w:font><w:font w:name="標楷體"><w:charset w:val="88"/></w:font><w:font w:name="GB"><w:charset w:val="86"/></w:font><w:font w:name="JIS"><w:charset w:val="80"/></w:font><w:font w:name="Hangul"><w:charset w:val="81"/></w:font><w:font w:name="Ansi"><w:charset w:val="00"/></w:font></w:fonts>"#,
        crate::ns::W
    );
    let doc =
        f_office_xml::Document::parse(xml.as_bytes(), &f_office_xml::Limits::default()).unwrap();
    let table = crate::styles::FontTable::read(&doc, doc.root().unwrap());
    let theme = crate::styles::Theme::default();
    let drawn = |name: &str| {
        let props = RunProps {
            font_ascii: Some(FontRef::Name(name.into())),
            font_east_asia: Some(Box::new(FontRef::Name(name.into()))),
            ..RunProps::default()
        };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(&props, "a\u{4E2D}", &mut glyphs);
        glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<u32>>()
    };
    // Both the Latin letter and the Chinese character take the character set's font.
    assert_eq!(drawn("Big5"), [2, 2]);
    assert_eq!(drawn("標楷體"), [1, 1]);
    assert_eq!(drawn("GB"), [1, 1]);
    assert_eq!(drawn("JIS"), [3, 3]);
    assert_eq!(drawn("Hangul"), [4, 4]);
    // An entry without an East Asian character set sends only the Chinese character to
    // Microsoft YaHei; the Latin letter takes Word's default, which this set lacks.
    assert_eq!(drawn("Ansi").last(), Some(&1));
}

/// The indexes of the fonts that a Latin letter and a Chinese character of a run in the missing
/// font `name` take under `variant`, from fonts that have the one and the serif fonts of the East
/// Asian sets, and a font table whose entries name each set with a font class.
fn charset_class_drawn(variant: crate::quirks::CharsetClassFaces, name: &str) -> Vec<u32> {
    use std::fmt::Write as _;
    let fonts = Only(&[
        "Latin",
        "Microsoft YaHei",
        "Microsoft JhengHei",
        "Yu Gothic",
        "Malgun Gothic",
        "SimSun",
        "PMingLiU",
        "Batang",
    ]);
    let mut entries = String::new();
    for (name, charset, class) in [
        ("Big5", "88", "roman"),
        ("GB", "86", "roman"),
        ("JIS", "80", "roman"),
        ("Hangul", "81", "roman"),
        ("HangulSwiss", "81", "swiss"),
        ("標楷體", "88", "roman"),
    ] {
        let _ = write!(
            entries,
            r#"<w:font w:name="{name}"><w:charset w:val="{charset}"/><w:family w:val="{class}"/></w:font>"#
        );
    }
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(variant));
    entry_font_drawn(&fonts, &entries, name, &settings)
}

/// The fonts of a Latin letter and an ideograph in a run whose Latin and East Asian font is the
/// named font, with the font table entries `entries` and the settings `settings`.
fn entry_font_drawn(
    fonts: &impl crate::Fonts,
    entries: &str,
    name: &str,
    settings: &super::ShaperSettings,
) -> Vec<u32> {
    use crate::props::FontRef;
    let xml = format!(r#"<w:fonts xmlns:w="{}">{entries}</w:fonts>"#, crate::ns::W);
    let doc =
        f_office_xml::Document::parse(xml.as_bytes(), &f_office_xml::Limits::default()).unwrap();
    let table = crate::styles::FontTable::read(&doc, doc.root().unwrap());
    let theme = crate::styles::Theme::default();
    let props = RunProps {
        font_ascii: Some(FontRef::Name(name.into())),
        font_east_asia: Some(Box::new(FontRef::Name(name.into()))),
        ..RunProps::default()
    };
    let mut shaper = super::Shaper::new(fonts, &theme, &table, settings);
    let mut glyphs = Vec::new();
    shaper.measure(&props, "a\u{4E2D}", &mut glyphs);
    glyphs
        .iter()
        .map(|g| shaper.faces[g.face.0].font.index())
        .collect()
}

#[test]
fn draws_a_roman_missing_font_with_the_serif_font_of_its_set_where_the_target_decides_by_class() {
    let drawn = |name| charset_class_drawn(crate::quirks::CharsetClassFaces::RomanSerif, name);
    // The class roman takes the serif font of Big5, GB 2312 and Hangul for both scripts; Shift
    // JIS keeps its one font, as does another class and the name with its own font.
    assert_eq!(drawn("Big5"), [6, 6]);
    assert_eq!(drawn("GB"), [5, 5]);
    assert_eq!(drawn("Hangul"), [7, 7]);
    assert_eq!(drawn("JIS"), [3, 3]);
    assert_eq!(drawn("HangulSwiss"), [4, 4]);
    assert_eq!(drawn("標楷體"), [1, 1]);
}

#[test]
fn draws_a_roman_missing_font_with_the_one_font_of_its_set_where_every_class_takes_it() {
    let drawn = |name| charset_class_drawn(crate::quirks::CharsetClassFaces::OneFace, name);
    assert_eq!(drawn("Big5"), [2, 2]);
    assert_eq!(drawn("GB"), [1, 1]);
    assert_eq!(drawn("Hangul"), [4, 4]);
}

/// [`Only`] fonts of which the faces of the names in the second list are made for East Asian
/// text, as their code pages say.
struct EastAsianOnly(&'static [&'static str], &'static [&'static str]);

impl crate::Fonts for EastAsianOnly {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        let mut chosen = Only(self.0).face(family, bold, italic)?;
        chosen.metrics.east_asian = self.1.iter().any(|name| family.is(name));
        Some(chosen)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Only(self.0).glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Only(self.0).advance(font, glyph)
    }
}

/// The indexes of the fonts that a Latin letter and a Chinese character of a run in the missing
/// font `name` take under `variant`, from fonts of which all but Times New Roman are made for East
/// Asian text, and a font table whose entries name an East Asian set, a font class and an
/// alternate: `Times New Roman`, `SimSun`, or a font that the fonts lack; and an entry of the
/// character set `00` whose signature names the Shift JIS code page, under
/// `MissingFontSets::CharsetSignatureOrName`.
fn latin_alternate_drawn(variant: crate::quirks::LatinAlternate, name: &str) -> Vec<u32> {
    use std::fmt::Write as _;
    const EAST_ASIAN: [&str; 7] = [
        "SimSun",
        "Yu Gothic",
        "BIZ UDMincho Medium",
        "Klee One",
        "Dotum",
        "MingLiU",
        "Malgun Gothic",
    ];
    const FONTS: [&str; 8] = [
        "Times New Roman",
        "SimSun",
        "Yu Gothic",
        "BIZ UDMincho Medium",
        "Klee One",
        "Dotum",
        "MingLiU",
        "Malgun Gothic",
    ];
    let fonts = EastAsianOnly(&FONTS, &EAST_ASIAN);
    let mut entries = String::new();
    for (name, charset, class, alternate) in [
        ("JisRoman", "80", Some("roman"), "Times New Roman"),
        ("JisAuto", "80", Some("auto"), "Times New Roman"),
        ("JisNone", "80", None, "Times New Roman"),
        ("HangulSwiss", "81", Some("swiss"), "Times New Roman"),
        ("Big5Modern", "88", Some("modern"), "Times New Roman"),
        ("JisOtherSet", "80", Some("roman"), "SimSun"),
        ("JisMissing", "80", Some("roman"), "Missing Alternate"),
        ("HangulMissing", "81", Some("swiss"), "Missing Alternate"),
    ] {
        let class = class.map_or_else(String::new, |class| {
            format!(r#"<w:family w:val="{class}"/>"#)
        });
        let _ = write!(
            entries,
            r#"<w:font w:name="{name}"><w:altName w:val="{alternate}"/><w:charset w:val="{charset}"/>{class}</w:font>"#
        );
    }
    entries.push_str(
        r#"<w:font w:name="JisSignature"><w:altName w:val="Times New Roman"/><w:charset w:val="00"/><w:family w:val="swiss"/><w:sig w:usb0="00000000" w:usb1="00000000" w:usb2="00000000" w:usb3="00000000" w:csb0="00020001" w:csb1="00000000"/></w:font>"#,
    );
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(variant)
            .with_variant(crate::quirks::CharsetClassFaces::RomanSerif)
            .with_variant(crate::quirks::MissingFontSets::CharsetSignatureOrName)
    });
    entry_font_drawn(&fonts, &entries, name, &settings)
}

#[test]
fn passes_over_an_alternate_not_made_for_east_asian_text_to_the_face_of_the_set_by_class() {
    let drawn = |name| latin_alternate_drawn(crate::quirks::LatinAlternate::ClassFace, name);
    // Times New Roman draws nothing: the class gives the face of the set, for both scripts.
    assert_eq!(drawn("JisRoman"), [3, 3]);
    assert_eq!(drawn("JisAuto"), [4, 4]);
    assert_eq!(drawn("JisNone"), [4, 4]);
    assert_eq!(drawn("HangulSwiss"), [5, 5]);
    assert_eq!(drawn("Big5Modern"), [6, 6]);
}

#[test]
fn draws_an_east_asian_alternate_and_counts_a_missing_one_as_none_where_latin_ones_pass() {
    let drawn = |name| latin_alternate_drawn(crate::quirks::LatinAlternate::ClassFace, name);
    // A font made for East Asian text draws the text, also of another set.
    assert_eq!(drawn("JisOtherSet"), [1, 1]);
    // A missing alternate counts as none: the face of the set without an alternate.
    assert_eq!(drawn("JisMissing"), [2, 2]);
    assert_eq!(drawn("HangulMissing"), [7, 7]);
}

#[test]
fn keeps_a_latin_alternate_of_an_entry_whose_set_only_its_signature_gives() {
    let drawn = |name| latin_alternate_drawn(crate::quirks::LatinAlternate::ClassFace, name);
    assert_eq!(drawn("JisSignature"), [0, 0]);
}

#[test]
fn draws_the_alternate_of_a_missing_font_whatever_it_is_made_for_where_the_target_does() {
    let drawn = |name| latin_alternate_drawn(crate::quirks::LatinAlternate::Drawn, name);
    assert_eq!(drawn("JisRoman"), [0, 0]);
    assert_eq!(drawn("HangulSwiss"), [0, 0]);
    assert_eq!(drawn("JisOtherSet"), [1, 1]);
    assert_eq!(drawn("JisMissing"), [2, 2]);
}

/// The fonts of a run's Latin letter and ideograph in a missing font of the named entry, under
/// the variant of `MissingFontSets`, `CharsetClassFaces::RomanSerif` and
/// `MissingFontFallback::ByFontTable`, which gives the entries of other classes than roman
/// Calibri.
fn missing_font_set_drawn(variant: crate::quirks::MissingFontSets, name: &str) -> Vec<u32> {
    use std::fmt::Write as _;
    let fonts = Only(&[
        "Calibri",
        "Microsoft YaHei",
        "Microsoft JhengHei",
        "Yu Gothic",
        "Malgun Gothic",
        "MingLiU",
    ]);
    let mut entries = String::new();
    // Each entry names the character set 00 and a signature: the code pages of csb0 (Shift JIS
    // bit 17, GB 2312 bit 18, Wansung bit 19, Big5 bit 20, Johab bit 21) and the ranges of usb1
    // (Bopomofo bit 19).
    for (name, class, csb0, usb1) in [
        ("GbBig5", "swiss", "00140000", "00000000"),
        ("JisWansung", "swiss", "000A0000", "00000000"),
        ("Johab", "swiss", "00200000", "00000000"),
        ("Bopomofo", "swiss", "00000000", "00080000"),
        ("GbBopomofo", "swiss", "00040000", "00080000"),
        ("RomanBopomofo", "roman", "00000000", "00080000"),
        ("Zero", "auto", "00000000", "00000000"),
    ] {
        let _ = write!(
            entries,
            r#"<w:font w:name="{name}"><w:charset w:val="00"/><w:family w:val="{class}"/><w:sig w:usb0="00000000" w:usb1="{usb1}" w:usb2="00000000" w:usb3="00000000" w:csb0="{csb0}" w:csb1="00000000"/></w:font>"#
        );
    }
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(variant)
            .with_variant(crate::quirks::CharsetClassFaces::RomanSerif)
            .with_variant(crate::quirks::MissingFontFallback::ByFontTable)
    });
    entry_font_drawn(&fonts, &entries, name, &settings)
}

#[test]
fn gives_a_missing_font_the_set_of_its_signature_where_the_target_reads_it() {
    let drawn =
        |name| missing_font_set_drawn(crate::quirks::MissingFontSets::CharsetSignatureOrName, name);
    // Big5 comes before GB 2312 and Shift JIS before Wansung; Johab names no set. The range of
    // Bopomofo names Big5 after the code pages, and MingLiU for the class roman.
    assert_eq!(drawn("GbBig5"), [2, 2]);
    assert_eq!(drawn("JisWansung"), [3, 3]);
    assert_eq!(drawn("Bopomofo"), [2, 2]);
    assert_eq!(drawn("GbBopomofo"), [1, 1]);
    assert_eq!(drawn("RomanBopomofo"), [5, 5]);
    // Without a set, the ideograph starts from the Latin fallback, as the letter does, and not
    // from Microsoft YaHei.
    assert_eq!(drawn("Johab"), [0, 0]);
    assert_eq!(drawn("Zero"), [0, 0]);
}

/// The fonts of a run's Latin letter and ideograph in the missing font `name`, without an entry
/// or with the entry `entry`, under the variant of `MissingFontSets`,
/// `CharsetClassFaces::RomanSerif` and `MissingFontFallback::ByFontTable`.
fn name_set_drawn(variant: crate::quirks::MissingFontSets, name: &str, entry: &str) -> Vec<u32> {
    let fonts = Only(&[
        "Cambria",
        "Microsoft YaHei",
        "Yu Gothic",
        "SimSun",
        "NSimSun",
    ]);
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(variant)
            .with_variant(crate::quirks::CharsetClassFaces::RomanSerif)
            .with_variant(crate::quirks::MissingFontFallback::ByFontTable)
    });
    entry_font_drawn(&fonts, entry, name, &settings)
}

/// The fonts of a run's Latin letter and ideograph in the missing font `name` without an entry,
/// where the target reads the name of such a font.
fn name_drawn(name: &str) -> Vec<u32> {
    name_set_drawn(
        crate::quirks::MissingFontSets::CharsetSignatureOrName,
        name,
        "",
    )
}

#[test]
fn gives_a_known_name_of_a_missing_font_without_an_entry_the_set_of_its_font() {
    // A known name of the set GB 2312 and the class roman takes SimSun, in any case.
    assert_eq!(name_drawn("仿宋_GB2312"), [3, 3]);
    assert_eq!(name_drawn("仿宋_gb2312"), [3, 3]);
    assert_eq!(name_drawn("SimSun-18030"), [3, 3]);
}

#[test]
fn gives_a_known_name_of_big5_its_font_and_a_name_that_stands_for_a_font_that_font() {
    // The known name of Big5 takes the font that the name gives that set, and a known name that
    // stands for a font of the machine takes that font.
    assert_eq!(name_drawn("標楷體"), [1, 1]);
    assert_eq!(name_drawn("新宋体-18030"), [4, 4]);
}

#[test]
fn gives_another_name_with_an_east_asian_character_shift_jis_and_other_names_no_set() {
    // Any other name with a character of the East Asian font takes Shift JIS, Yu Gothic.
    assert_eq!(name_drawn("方正小标宋简体"), [2, 2]);
    assert_eq!(name_drawn("ＰＬＡＩＮ"), [2, 2]);
    // An English form of an old name, and accented Latin letters, give no set.
    assert_eq!(name_drawn("FangSong_GB2312"), [0, 0]);
    assert_eq!(name_drawn("Plàin"), [0, 0]);
}

#[test]
fn reads_no_name_of_a_missing_font_with_an_entry_or_where_the_target_reads_only_the_charset() {
    let entry =
        r#"<w:font w:name="仿宋_GB2312"><w:charset w:val="00"/><w:family w:val="roman"/></w:font>"#;
    assert_eq!(
        name_set_drawn(
            crate::quirks::MissingFontSets::CharsetSignatureOrName,
            "仿宋_GB2312",
            entry
        ),
        [0, 0]
    );
    let drawn = |name| name_set_drawn(crate::quirks::MissingFontSets::Charset, name, "");
    assert_eq!(drawn("仿宋_GB2312"), [0, 1]);
    assert_eq!(drawn("新宋体-18030"), [0, 1]);
}

#[test]
fn gives_a_missing_font_without_a_charset_set_microsoft_yahei_where_the_target_reads_no_signature()
{
    let drawn = |name| missing_font_set_drawn(crate::quirks::MissingFontSets::Charset, name);
    assert_eq!(drawn("GbBig5"), [0, 1]);
    assert_eq!(drawn("Bopomofo"), [0, 1]);
    assert_eq!(drawn("Zero"), [0, 1]);
}

#[test]
fn draws_shared_punctuation_with_the_east_asian_font_only_with_the_east_asian_hint() {
    use crate::props::FontRef;
    let fonts = Only(&["Latin", "East"]);
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let drawn = |hint: Option<bool>| {
        let props = RunProps {
            font_ascii: Some(FontRef::Name("Latin".into())),
            font_hansi: Some(FontRef::Name("Latin".into())),
            font_east_asia: Some(Box::new(FontRef::Name("East".into()))),
            east_asian_hint: hint,
            ..RunProps::default()
        };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(
            &props,
            "A \u{2018}B\u{2019}\u{203B}\u{2026}\u{2014}\u{00B7}",
            &mut glyphs,
        );
        glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<u32>>()
    };
    // With the hint, the quotes, the reference mark, the ellipsis, the em dash and the middle
    // dot take the East Asian font; the letters and the space keep the Latin font.
    assert_eq!(drawn(Some(true)), [0, 0, 1, 0, 1, 1, 1, 1, 1]);
    assert_eq!(drawn(Some(false)), [0; 9]);
    assert_eq!(drawn(None), [0; 9]);
}

#[test]
fn draws_hinted_symbols_with_the_east_asian_font_unless_it_is_times_new_roman() {
    use crate::props::FontRef;
    use crate::quirks::HintedSlot;
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let drawn = |families: &'static [&'static str], variant| {
        let fonts = Only(families);
        let props = RunProps {
            font_ascii: Some(FontRef::Name("Latin".into())),
            font_hansi: Some(FontRef::Name("Latin".into())),
            font_east_asia: Some(Box::new(FontRef::Name(families[1].into()))),
            east_asian_hint: Some(true),
            ..RunProps::default()
        };
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(variant));
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        let mut glyphs = Vec::new();
        shaper.measure(
            &props,
            "A\u{03C9}\u{0416}\u{2191}\u{2502} \u{2014}",
            &mut glyphs,
        );
        glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<u32>>()
    };
    // Greek, Cyrillic, the arrow and the box drawing join the em dash in the East Asian font;
    // the letter and the space keep the Latin font.
    assert_eq!(
        drawn(&["Latin", "East"], HintedSlot::Symbols),
        [0, 1, 1, 1, 1, 0, 1]
    );
    assert_eq!(
        drawn(&["Latin", "East"], HintedSlot::Punctuation),
        [0, 0, 0, 0, 0, 0, 1]
    );
    // Under Times New Roman the hint moves nothing, not even the em dash.
    assert_eq!(
        drawn(&["Latin", "Times New Roman"], HintedSlot::Symbols),
        [0; 7]
    );
}

/// A theme whose minor Latin font is Calibri.
fn calibri_theme() -> crate::styles::Theme {
    crate::styles::Theme {
        latin: crate::styles::MinorMajor {
            minor: Some("Calibri".into()),
            major: None,
        },
        ..crate::styles::Theme::default()
    }
}

/// A font signature (`w:sig`) of the Basic Latin and Arabic Unicode ranges with the code pages
/// `pages` (`w:csb0`).
fn signature(pages: &str) -> String {
    let mut sig = String::from(
        r#"<w:sig w:usb0="00002001" w:usb1="00000000" w:usb2="00000000" w:usb3="00000000" w:csb0=""#,
    );
    sig.push_str(pages);
    sig.push_str(r#"" w:csb1="00000000"/>"#);
    sig
}

/// The font table of `entries`, each a font name and the XML of its entry's children.
fn font_table(entries: &[(&str, String)]) -> crate::styles::FontTable {
    use crate::ns::W;
    use f_office_xml::{Document, Limits};
    let mut xml = String::from(r#"<w:fonts xmlns:w=""#);
    xml.push_str(W);
    xml.push_str(r#"">"#);
    for (name, parts) in entries {
        xml.push_str(r#"<w:font w:name=""#);
        xml.push_str(name);
        xml.push_str(r#"">"#);
        xml.push_str(parts);
        xml.push_str("</w:font>");
    }
    xml.push_str("</w:fonts>");
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    crate::styles::FontTable::read(&doc, doc.root().unwrap())
}

/// An entry's children of the character set `charset` and the font class `class`, with the
/// signature of `pages` when it is given.
fn entry_parts(charset: &str, class: &str, pages: Option<&str>) -> String {
    let mut parts = String::from(r#"<w:charset w:val=""#);
    parts.push_str(charset);
    parts.push_str(r#""/><w:family w:val=""#);
    parts.push_str(class);
    parts.push_str(r#""/>"#);
    if let Some(pages) = pages {
        parts.push_str(&signature(pages));
    }
    parts
}

#[test]
fn draws_complex_script_text_of_a_missing_font_with_the_font_of_the_quirk() {
    use crate::props::FontRef;
    use crate::quirks::MissingComplexFont::{self, Arial, ByFontTable};
    let fonts = Only(&[
        "Latin",
        "Arial",
        "Calibri",
        "Times New Roman",
        "Sakkal Majalla",
    ]);
    let theme = calibri_theme();
    let long = "A Missing Font Name Of 32 Chars.";
    assert_eq!(long.len(), 32);
    let table = font_table(&[
        ("Hebrew Swiss", entry_parts("B1", "swiss", None)),
        ("Arabic Roman", entry_parts("B2", "roman", None)),
        ("Paged Roman", entry_parts("00", "roman", Some("00000041"))),
        ("Paged Auto", entry_parts("00", "auto", Some("00000041"))),
        ("Ranged Auto", entry_parts("00", "auto", Some("00000001"))),
        ("European Auto", entry_parts("00", "auto", Some("0000005F"))),
        ("Plain Roman", entry_parts("00", "roman", None)),
        (long, entry_parts("B2", "swiss", None)),
    ]);
    let drawn = |quirk: MissingComplexFont, complex: &str| {
        let latin = RunProps {
            font_ascii: Some(FontRef::Name("Latin".into())),
            font_cs: Some(Box::new(FontRef::Name(complex.into()))),
            ..RunProps::default()
        };
        let rtl = RunProps {
            rtl: Some(true),
            ..latin.clone()
        };
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(quirk));
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        let mut glyphs = Vec::new();
        shaper.measure(&latin, "a", &mut glyphs);
        shaper.measure(&rtl, "\u{05D0}", &mut glyphs);
        let faces: Vec<u32> = glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect();
        (faces.first().copied(), faces.last().copied())
    };
    // The Latin letter keeps its font. The Hebrew letter takes Arial whatever the entry says,
    // or, by the entry: Times New Roman without one or for a name too long to read it; Arial
    // for an entry of another class than roman that names a complex script by its character
    // set or the code page 1256; Calibri for one that names none, also by a signature with the
    // four European code pages beside 1256; and for a roman entry, Sakkal Majalla when it names
    // the Arabic script and Times New Roman otherwise.
    let cases = [
        ("Missing", 3),
        ("Hebrew Swiss", 1),
        ("Arabic Roman", 4),
        ("Paged Roman", 4),
        ("Paged Auto", 1),
        ("Ranged Auto", 2),
        ("European Auto", 2),
        ("Plain Roman", 3),
        (long, 3),
    ];
    for (missing, face) in cases {
        assert_eq!(drawn(Arial, missing), (Some(0), Some(1)), "{missing}");
        assert_eq!(
            drawn(ByFontTable, missing),
            (Some(0), Some(face)),
            "{missing}"
        );
    }
}

/// The families of the tests of the other characters of a missing complex script font, each as
/// the font with its index.
const OTHER_CHARACTER_FAMILIES: [&str; 8] = [
    "Latin",
    "Arial",
    "Calibri",
    "Times New Roman",
    "Cambria",
    "Courier New",
    "Sakkal Majalla",
    "Yu Gothic",
];

/// The font index of each glyph of the text "\u{05D0}-. \u{05D0}" in a right-to-left run whose
/// complex script font is `complex`, whose Latin font is "Latin" and whose bidi language has the
/// script `language`, measured as text or as a list label (`label`) under `quirk`, with the
/// quirks that decide a missing font by the font table.
fn other_character_fonts(
    table: &crate::styles::FontTable,
    quirk: crate::quirks::MissingComplexOthers,
    (complex, language): (&crate::props::FontRef, Option<crate::props::BidiScript>),
    label: bool,
) -> Vec<u32> {
    let fonts = Only(&OTHER_CHARACTER_FAMILIES);
    other_character_glyphs(&fonts, table, quirk, (complex, language), label)
        .into_iter()
        .map(|(font, _)| font)
        .collect()
}

/// Each glyph of the text of [`other_character_fonts`] with the index of its font, measured with
/// `fonts`, which have the families [`OTHER_CHARACTER_FAMILIES`].
fn other_character_glyphs(
    fonts: &dyn crate::Fonts,
    table: &crate::styles::FontTable,
    quirk: crate::quirks::MissingComplexOthers,
    (complex, language): (&crate::props::FontRef, Option<crate::props::BidiScript>),
    label: bool,
) -> Vec<(u32, super::Glyph)> {
    use crate::props::FontRef;
    use crate::quirks::MissingComplexFont::ByFontTable;
    use crate::quirks::MissingFontFallback;
    let theme = calibri_theme();
    let props = RunProps {
        font_ascii: Some(FontRef::Name("Latin".into())),
        font_cs: Some(Box::new(complex.clone())),
        rtl: Some(true),
        bidi_script: language,
        ..RunProps::default()
    };
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(ByFontTable)
            .with_variant(MissingFontFallback::ByFontTable)
            .with_variant(quirk)
    });
    let mut shaper = super::Shaper::new(fonts, &theme, table, &settings);
    let mut glyphs = Vec::new();
    if label {
        shaper.measure_label(&props, "\u{05D0}-. \u{05D0}", &mut glyphs);
    } else {
        shaper.measure(&props, "\u{05D0}-. \u{05D0}", &mut glyphs);
    }
    glyphs
        .into_iter()
        .map(|g| (shaper.faces[g.face.0].font.index(), g))
        .collect()
}

#[test]
fn draws_the_other_characters_of_a_missing_complex_font_in_the_face_of_its_latin_text() {
    use crate::props::FontRef;
    use crate::quirks::MissingComplexOthers::{LatinFallback, LettersFace};
    let mut alternate = String::from(r#"<w:altName w:val="Courier New"/>"#);
    alternate.push_str(&entry_parts("B2", "auto", Some("00000040")));
    let table = font_table(&[
        ("Roman Western", entry_parts("00", "roman", None)),
        ("Roman Signed", entry_parts("00", "roman", Some("00000001"))),
        ("Roman Arabic", entry_parts("00", "roman", Some("00000041"))),
        (
            "A Swiss Arabic Name Of Length 32",
            entry_parts("B2", "swiss", Some("00000040")),
        ),
        (
            "European Pages",
            entry_parts("00", "auto", Some("0000005F")),
        ),
        ("Japanese Set", entry_parts("80", "swiss", None)),
        ("Arabic Pages", entry_parts("B2", "auto", Some("00000040"))),
        ("Latin Pages", entry_parts("B2", "auto", Some("00000041"))),
        ("Alternate Pages", alternate),
    ]);
    // The letters keep the face of the rule for complex script text. The hyphen, the full stop
    // and the space take the face of the missing font's Latin text: Cambria without an entry,
    // for the roman class without a complex script and for a name too long to read its entry
    // (beside Times New Roman letters), Calibri for a signature of the four European code pages,
    // Sakkal Majalla, Arial or the alternate Courier New where that is the letters' face too.
    // In a label, an entry whose signature lacks the code page 1252 gives them Times New Roman.
    let cases = [
        ("Missing", [3, 4, 4, 4, 3], [3, 4, 4, 4, 3]),
        ("Roman Western", [3, 4, 4, 4, 3], [3, 4, 4, 4, 3]),
        ("Roman Signed", [3, 4, 4, 4, 3], [3, 4, 4, 4, 3]),
        ("Roman Arabic", [6, 6, 6, 6, 6], [6, 6, 6, 6, 6]),
        (
            "A Swiss Arabic Name Of Length 32",
            [3, 4, 4, 4, 3],
            [3, 4, 4, 4, 3],
        ),
        ("European Pages", [2, 2, 2, 2, 2], [2, 2, 2, 2, 2]),
        ("Arabic Pages", [1, 1, 1, 1, 1], [1, 3, 3, 3, 1]),
        ("Latin Pages", [1, 1, 1, 1, 1], [1, 1, 1, 1, 1]),
        ("Alternate Pages", [5, 5, 5, 5, 5], [5, 3, 3, 3, 5]),
    ];
    for (missing, text, label) in cases {
        let font = FontRef::Name(missing.into());
        let drawn = |quirk, label| other_character_fonts(&table, quirk, (&font, None), label);
        assert_eq!(drawn(LatinFallback, false), text, "{missing}");
        assert_eq!(drawn(LatinFallback, true), label, "{missing}");
        let letters = [text[0]; 5];
        assert_eq!(drawn(LettersFace, false), letters, "{missing}");
        assert_eq!(drawn(LettersFace, true), letters, "{missing}");
    }
    // An entry that names the Japanese character set gives the hyphen, the full stop and the
    // space Yu Gothic, the font of that set, as Latin text has it. The target's substitute of a
    // family comes first; the test of the character set 80 with a substitute shows it.
    let japanese = FontRef::Name("Japanese Set".into());
    for label in [false, true] {
        let drawn = other_character_fonts(&table, LatinFallback, (&japanese, None), label);
        assert_eq!(drawn[1..4], [7, 7, 7], "label {label}");
    }
}

#[test]
fn the_scan_names_the_face_of_the_other_characters_where_the_layout_looks_for_it() {
    use crate::props::FontRef;
    use crate::quirks::MissingComplexFont::ByFontTable;
    use crate::quirks::MissingComplexOthers::LatinFallback;
    use crate::quirks::MissingFontFallback;
    let table = font_table(&[("Arabic Pages", entry_parts("B2", "auto", Some("00000040")))]);
    let theme = calibri_theme();
    let props = RunProps {
        font_ascii: Some(FontRef::Name("Latin".into())),
        font_cs: Some(Box::new(FontRef::Name("Arabic Pages".into()))),
        rtl: Some(true),
        ..RunProps::default()
    };
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(ByFontTable)
            .with_variant(MissingFontFallback::ByFontTable)
            .with_variant(LatinFallback)
    });
    // The caller lacks Times New Roman, which the hyphen, the full stop and the space of a label
    // take where the missing font's entry lacks the code page 1252, and not those of text.
    let fonts = Only(&["Latin", "Arial", "Calibri", "Cambria"]);
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let text = "\u{05D0}-. \u{05D0}";
    let names_last_resort = |asked: &Option<String>| asked.as_deref() == Some("Times New Roman");
    for label in [false, true] {
        let mut needs = Vec::new();
        if label {
            shaper.measure_label(&props, text, &mut Vec::new());
            shaper.collect_label_needs(&props, text, &mut needs);
        } else {
            shaper.measure(&props, text, &mut Vec::new());
            shaper.collect_run_needs(&props, text, &mut needs);
        }
        let noted =
            (shaper.take_notes().faceless.keys()).any(|(asked, _)| names_last_resort(asked));
        assert_eq!(noted, label, "label {label}");
        let named = needs.iter().any(|(asked, _, _)| names_last_resort(asked));
        assert_eq!(named, noted, "label {label}");
    }
}

#[test]
fn draws_the_other_characters_in_the_letters_face_where_the_entry_names_the_language_code_page() {
    use crate::props::BidiScript::{Arabic, Hebrew, Other};
    use crate::props::FontRef;
    use crate::quirks::MissingComplexOthers::LatinFallback;
    let table = font_table(&[
        ("European", entry_parts("00", "roman", Some("0000001F"))),
        (
            "European Hebrew",
            entry_parts("00", "roman", Some("0000003F")),
        ),
        (
            "European Arabic",
            entry_parts("00", "roman", Some("0000005F")),
        ),
        (
            "European Arabic No Latin",
            entry_parts("00", "roman", Some("0000005E")),
        ),
        ("Arabic Pages", entry_parts("B2", "auto", Some("00000040"))),
        (
            "A Roman Arabic Name Of Length 32",
            entry_parts("00", "roman", Some("0000005F")),
        ),
    ]);
    // The letters take Times New Roman by the rule for complex script text. The hyphen, the full
    // stop and the space take it too where the entry's signature names the code page of the
    // script of the run's bidi language (1255 for Hebrew, 1256 for Arabic), and else Cambria, the
    // face of the font's Latin text. Times New Roman in a label whose entry lacks the code page
    // 1252 comes first: the Arial letters of an entry of the code page 1256 alone leave the label
    // marks in Times New Roman. A name too long for Word to read its entry keeps Cambria.
    let letters = [3, 3, 3, 3, 3];
    let latin = [3, 4, 4, 4, 3];
    let cases = [
        ("European", Some(Arabic), latin, latin),
        ("European", Some(Hebrew), latin, latin),
        ("European Hebrew", Some(Hebrew), letters, letters),
        ("European Hebrew", Some(Arabic), latin, latin),
        ("European Arabic", Some(Arabic), letters, letters),
        ("European Arabic", Some(Hebrew), latin, latin),
        ("European Arabic", Some(Other), latin, latin),
        ("European Arabic", None, latin, latin),
        ("European Arabic No Latin", Some(Arabic), letters, letters),
        ("European Arabic No Latin", Some(Hebrew), latin, letters),
        (
            "Arabic Pages",
            Some(Arabic),
            [1, 1, 1, 1, 1],
            [1, 3, 3, 3, 1],
        ),
        (
            "A Roman Arabic Name Of Length 32",
            Some(Arabic),
            latin,
            latin,
        ),
    ];
    for (missing, language, text, label) in cases {
        let font = FontRef::Name(missing.into());
        let drawn = |label| other_character_fonts(&table, LatinFallback, (&font, language), label);
        assert_eq!(drawn(false), text, "{missing} {language:?}");
        assert_eq!(drawn(true), label, "{missing} {language:?}");
    }
}

/// The fonts of [`OTHER_CHARACTER_FAMILIES`], whose Cambria (font 4) has a full stop and a space
/// of 80 units where every other font has 100.
struct NarrowCambria;

impl crate::Fonts for NarrowCambria {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Only(&OTHER_CHARACTER_FAMILIES).face(family, bold, italic)
    }

    fn substitute(
        &self,
        _family: &FamilyName,
        _bold: bool,
        _italic: bool,
    ) -> Option<crate::ChosenFace> {
        None
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Only(&OTHER_CHARACTER_FAMILIES).glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        if font.index() == 4 && [u32::from('.'), u32::from(' ')].contains(&glyph) {
            return Some(80);
        }
        Only(&OTHER_CHARACTER_FAMILIES).advance(font, glyph)
    }
}

#[test]
fn fits_the_other_characters_in_the_letters_face_with_the_advances_of_the_latin_face() {
    use crate::props::BidiScript::Arabic;
    use crate::props::FontRef;
    use crate::quirks::MissingComplexOthers::{LatinFallback, LettersFace};
    let table = font_table(&[
        ("European", entry_parts("00", "roman", Some("0000001F"))),
        (
            "European Arabic",
            entry_parts("00", "roman", Some("0000005F")),
        ),
    ]);
    let glyphs = |missing: &str, quirk| {
        let font = FontRef::Name(missing.into());
        other_character_glyphs(&NarrowCambria, &table, quirk, (&font, Some(Arabic)), false)
    };
    // Where the entry names the code page of the run's bidi language, the hyphen, the full stop
    // and the space keep the letters' face, Times New Roman (font 3), and the line's fit counts
    // them with the advances of Cambria (font 4), the face of the font's Latin text, which draws
    // them where the entry does not name it.
    let kept = glyphs("European Arabic", LatinFallback);
    let latin = glyphs("European", LatinFallback);
    let fonts = |glyphs: &[(u32, super::Glyph)]| -> Vec<u32> {
        glyphs.iter().map(|(font, _)| *font).collect()
    };
    let differences = |glyphs: &[(u32, super::Glyph)]| -> Vec<Length> {
        glyphs.iter().map(|(_, g)| g.fit_difference).collect()
    };
    assert_eq!(fonts(&kept), [3; 5]);
    assert_eq!(fonts(&latin), [3, 4, 4, 4, 3]);
    let fitted: Vec<Length> = kept
        .iter()
        .map(|(_, g)| g.advance + g.fit_difference)
        .collect();
    let drawn: Vec<Length> = latin.iter().map(|(_, g)| g.advance).collect();
    assert_eq!(fitted, drawn);
    let narrower: Vec<bool> = differences(&kept)
        .iter()
        .map(|d| *d < Length::ZERO)
        .collect();
    assert_eq!(narrower, [false, false, true, true, false]);
    assert_eq!(differences(&latin), [Length::ZERO; 5]);
    // Where the target keeps them in the letters' face, they fit in it too.
    let letters_face = glyphs("European Arabic", LettersFace);
    assert_eq!(differences(&letters_face), [Length::ZERO; 5]);
}

#[test]
fn measures_the_line_of_the_other_characters_that_keep_the_letters_face_in_the_latin_face() {
    use crate::props::BidiScript::Arabic;
    use crate::props::FontRef;
    use crate::quirks::MissingComplexOthers::{LatinFallback, LettersFace};
    let table = font_table(&[
        ("European", entry_parts("00", "roman", Some("0000001F"))),
        (
            "European Arabic",
            entry_parts("00", "roman", Some("0000005F")),
        ),
    ]);
    let fit_faces = |missing: &str, quirk| -> Vec<Option<super::FaceIndex>> {
        let font = FontRef::Name(missing.into());
        other_character_glyphs(&NarrowCambria, &table, quirk, (&font, Some(Arabic)), false)
            .into_iter()
            .map(|(_, g)| g.fit_face)
            .collect()
    };
    // The hyphen, the full stop and the space keep the letters' face, Times New Roman, and the
    // line's fit measures them in one other face, Cambria, the face of the font's Latin text.
    let kept = fit_faces("European Arabic", LatinFallback);
    let measured: Vec<bool> = kept.iter().map(Option::is_some).collect();
    assert_eq!(measured, [false, true, true, true, false]);
    assert!(kept[1] == kept[2] && kept[2] == kept[3]);
    // Where Cambria draws them, or where the target keeps them in the letters' face, the faces
    // that draw them measure their line.
    assert_eq!(fit_faces("European", LatinFallback), [None; 5]);
    assert_eq!(fit_faces("European Arabic", LettersFace), [None; 5]);
}

/// Has the families "Named", "Arial", "Calibri" and "Times New Roman" as fonts 0 to 3, and
/// draws the missing family "Other" with "Named" as font 9, its target's substitute.
struct Substituting;

impl crate::Fonts for Substituting {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Only(&["Named", "Arial", "Calibri", "Times New Roman"]).face(family, bold, italic)
    }

    fn substitute(
        &self,
        _family: &FamilyName,
        _bold: bool,
        _italic: bool,
    ) -> Option<crate::ChosenFace> {
        None
    }

    fn family_substitute(
        &self,
        family: &FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        if !family.is("Other") {
            return None;
        }
        let chosen = self.face(&FamilyName::from_static("Named"), bold, italic)?;
        Some(crate::ChosenFace {
            font: f_office_fonts::FontId::from_index(9),
            ..chosen
        })
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }
}

#[test]
fn draws_complex_script_text_of_a_missing_family_with_its_substitute_first() {
    use crate::props::FontRef;
    use crate::quirks::MissingComplexFont::{Arial, ByFontTable};
    let table = crate::styles::FontTable::default();
    let theme = crate::styles::Theme::default();
    let drawn = |quirk, text: &str| {
        let props = RunProps {
            font_ascii: Some(FontRef::Name("Other".into())),
            font_cs: Some(Box::new(FontRef::Name("Other".into()))),
            ..RunProps::default()
        };
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(quirk));
        let mut shaper = super::Shaper::new(&Substituting, &theme, &table, &settings);
        let mut glyphs = Vec::new();
        shaper.measure(&props, text, &mut glyphs);
        glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<u32>>()
    };
    for quirk in [Arial, ByFontTable] {
        // The target's substitute of the family, font 9, comes before Arial or Times New
        // Roman, the fallbacks of a missing complex script font, for a Hebrew letter, as it
        // comes for a Latin letter.
        assert_eq!(drawn(quirk, "\u{05D0}"), [9], "{quirk:?}");
        assert_eq!(drawn(quirk, "a"), [9], "{quirk:?}");
    }
}

#[test]
fn draws_the_digits_of_a_right_to_left_run_with_its_ascii_font() {
    use crate::props::FontRef;
    let fonts = Only(&["Latin", "Arial", "Calibri"]);
    let theme = crate::styles::Theme {
        latin: crate::styles::MinorMajor {
            minor: Some("Calibri".into()),
            major: None,
        },
        ..crate::styles::Theme::default()
    };
    let table = crate::styles::FontTable::default();
    let drawn = |ascii: &str, (rtl, complex): (bool, bool), text: &str| {
        let props = RunProps {
            font_ascii: Some(FontRef::Name(ascii.into())),
            font_cs: Some(Box::new(FontRef::Name("Missing".into()))),
            rtl: rtl.then_some(true),
            complex: complex.then_some(true),
            ..RunProps::default()
        };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(&props, text, &mut glyphs);
        glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<_>>()
    };
    // The Hebrew letter and the hyphen take Arial for the missing complex script font, and the
    // digits the run's ASCII font, also with `w:cs` beside `w:rtl`.
    assert_eq!(drawn("Latin", (true, false), "\u{05D0}1-2"), [1, 0, 1, 0]);
    assert_eq!(drawn("Latin", (true, true), "\u{05D0}1-2"), [1, 0, 1, 0]);
    // A full stop, a comma and a colon between two digits take the face of the digits; a full
    // stop after the digits takes the complex script font.
    assert_eq!(
        drawn("Latin", (true, false), "5.0,6:1."),
        [0, 0, 0, 0, 0, 0, 0, 1]
    );
    assert_eq!(drawn("Latin", (true, false), ".5 :"), [1, 0, 1, 1]);
    // In a run with `w:cs` alone, the digits take the complex script font as the letters do.
    assert_eq!(drawn("Latin", (false, true), "\u{05D0}1.2"), [1, 1, 1, 1]);
    // When the ASCII font is missing too, the digits keep Arial.
    assert_eq!(drawn("Gone", (true, false), "\u{05D0}1-2"), [1, 1, 1, 1]);
}

#[test]
fn draws_the_digits_of_a_hebrew_right_to_left_run_with_its_complex_script_font() {
    use crate::props::{BidiScript, FontRef};
    let fonts = Only(&["Latin", "Arial"]);
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let drawn = |language: &str| {
        let props = RunProps {
            font_ascii: Some(FontRef::Name("Latin".into())),
            font_cs: Some(Box::new(FontRef::Name("Arial".into()))),
            rtl: Some(true),
            bidi_script: Some(BidiScript::of(language)),
            ..RunProps::default()
        };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(&props, "\u{05D0}1.2", &mut glyphs);
        glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<_>>()
    };
    // A bidi language that is not Hebrew leaves the digits and the full stop between them in
    // the ASCII font; with a Hebrew one they take the complex script font.
    assert_eq!(drawn("fa-IR"), [1, 0, 0, 0]);
    assert_eq!(drawn("ar-SA"), [1, 0, 0, 0]);
    assert_eq!(drawn("he-IL"), [1, 1, 1, 1]);
    assert_eq!(drawn("HE"), [1, 1, 1, 1]);
}

#[test]
fn draws_the_digits_of_a_right_to_left_run_at_the_complex_script_size_and_bold() {
    use crate::props::FontRef;
    let fonts = Only(&["Latin", "Arial"]);
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let props = RunProps {
        font_ascii: Some(FontRef::Name("Latin".into())),
        font_cs: Some(Box::new(FontRef::Name("Arial".into()))),
        size: Some(28),
        size_cs: Some(18),
        bold: Some(true),
        rtl: Some(true),
        ..RunProps::default()
    };
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &super::ShaperSettings::base());
    let mut glyphs = Vec::new();
    shaper.measure(&props, "5", &mut glyphs);
    // The digit has the ASCII font at `w:szCs`, with the bold of `w:bCs` and not of `w:b`.
    let face = &shaper.faces[glyphs[0].face.0];
    assert_eq!(face.font.index(), 0);
    assert_eq!(Some(face.size), Length::from_points(9));
    let plain = glyphs[0].face;
    glyphs.clear();
    let bold = RunProps {
        bold: None,
        bold_cs: Some(true),
        ..props
    };
    shaper.measure(&bold, "5", &mut glyphs);
    assert_ne!(glyphs[0].face, plain);
}

#[test]
fn draws_a_missing_font_with_cambria_only_in_a_document_without_a_theme() {
    use crate::styles::Theme;
    let fonts = Only(&["Times New Roman", "Cambria", "Carlito"]);
    let font = |theme: &Theme, name: Option<&str>| chosen(&fonts, theme, name);
    let none = Theme::default();
    assert_eq!(font(&none, Some("Missing")), 1);
    assert_eq!(font(&none, Some("\"Calibri\", Arial, sans-serif")), 1);
    assert_eq!(font(&none, Some("Times New Roman")), 0);
    assert_eq!(font(&none, None), 0);
    assert_eq!(font(&none, Some("+minor")), 0);
}

/// Has one family, "Named", which `face` gives as font 0 and `substitute` as font 1.
struct Standing;

impl crate::Fonts for Standing {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Only(&["Named", "Yu Gothic"]).face(family, bold, italic)
    }

    fn substitute(
        &self,
        family: &FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        let chosen = self.face(family, bold, italic)?;
        let font = f_office_fonts::FontId::from_index(1);
        Some(crate::ChosenFace { font, ..chosen })
    }

    fn family_substitute(
        &self,
        family: &FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        if !["Other", "Missing", "CharsetMissing"]
            .iter()
            .any(|name| family.is(name))
        {
            return None;
        }
        let chosen = self.face(&FamilyName::from_static("Named"), bold, italic)?;
        Some(crate::ChosenFace {
            font: f_office_fonts::FontId::from_index(2),
            ..chosen
        })
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }
}

#[test]
fn takes_a_substitute_for_the_first_font_of_a_list_and_for_an_alternate_name() {
    use crate::ns::W;
    use crate::props::FontRef;
    use f_office_xml::{Document, Limits};
    let xml = format!(
        r#"<w:fonts xmlns:w="{W}"><w:font w:name="Other"><w:altName w:val="Named"/></w:font><w:font w:name="CharsetMissing"><w:charset w:val="80"/></w:font></w:fonts>"#
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let table = crate::styles::FontTable::read(&doc, doc.root().unwrap());
    let theme = crate::styles::Theme::default();
    let font = |name: &str| {
        let props = RunProps {
            font_ascii: Some(FontRef::Name(name.into())),
            ..RunProps::default()
        };
        let mut shaper =
            super::Shaper::new(&Standing, &theme, &table, &super::ShaperSettings::base());
        let face = shaper.face(&props, true).unwrap();
        shaper.faces[face.0].font.index()
    };
    assert_eq!(font("Named"), 0);
    assert_eq!(font("Named, Arial, sans-serif"), 1);
    assert_eq!(font("Other"), 1);
    assert_eq!(font("Missing"), 2);
    assert_eq!(font("CharsetMissing"), 1);
}

#[test]
fn keeps_times_new_roman_for_text_without_a_font_also_with_a_theme() {
    let fonts = Only(&["Times New Roman", "Cambria", "Carlito", "Calibri"]);
    let themed = crate::styles::Theme {
        latin: crate::styles::MinorMajor {
            minor: Some("Carlito".into()),
            major: None,
        },
        ..crate::styles::Theme::default()
    };
    let font = |name: Option<&str>| chosen(&fonts, &themed, name);
    assert_eq!(font(None), 0);
    assert_eq!(font(Some("+minor")), 2);
}

#[test]
fn draws_a_missing_font_with_calibri_in_a_document_with_a_theme() {
    let fonts = Only(&["Times New Roman", "Cambria", "Carlito", "Calibri"]);
    let theme = |minor: &str| crate::styles::Theme {
        latin: crate::styles::MinorMajor {
            minor: Some(minor.into()),
            major: None,
        },
        ..crate::styles::Theme::default()
    };
    // Not the theme's minor font, also when the document has that font or names it.
    assert_eq!(chosen(&fonts, &theme("Cambria"), Some("Missing")), 3);
    assert_eq!(chosen(&fonts, &theme("Missing"), Some("Missing")), 3);
    // Without Calibri, Times New Roman keeps the text visible.
    let without = Only(&["Times New Roman", "Cambria"]);
    assert_eq!(chosen(&without, &theme("Cambria"), Some("Missing")), 0);
}

/// The face that a run in the font `name` takes among Times New Roman, Cambria, Carlito and
/// Calibri, by a font table of a `roman` entry, a `swiss` entry and an entry without a class,
/// with the fallback `fallback` and with a theme of Carlito or without a theme.
fn fallback_face(fallback: crate::quirks::MissingFontFallback, themed: bool, name: &str) -> u32 {
    use crate::ns::W;
    use crate::props::FontRef;
    use f_office_xml::{Document, Limits};
    let fonts = Only(&["Times New Roman", "Cambria", "Carlito", "Calibri"]);
    let xml = format!(
        r#"<w:fonts xmlns:w="{W}"><w:font w:name="Roman"><w:family w:val="roman"/></w:font><w:font w:name="Swiss"><w:family w:val="swiss"/></w:font><w:font w:name="NoClass"><w:charset w:val="00"/></w:font></w:fonts>"#
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let table = crate::styles::FontTable::read(&doc, doc.root().unwrap());
    let theme = crate::styles::Theme {
        latin: crate::styles::MinorMajor {
            minor: themed.then(|| "Carlito".into()),
            major: None,
        },
        ..crate::styles::Theme::default()
    };
    let props = RunProps {
        font_ascii: Some(FontRef::Name(name.into())),
        ..RunProps::default()
    };
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(fallback));
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let face = shaper.face(&props, true).unwrap();
    shaper.faces[face.0].font.index()
}

#[test]
fn draws_a_missing_font_by_its_font_table_entry_where_the_target_does() {
    use crate::quirks::MissingFontFallback::ByFontTable;
    // Cambria for no entry and for a roman entry, Calibri for another class or none, with a
    // theme and without one.
    for themed in [true, false] {
        let faces = ["Absent", "Roman", "Swiss", "NoClass"]
            .map(|name| fallback_face(ByFontTable, themed, name));
        assert_eq!(faces, [1, 1, 3, 3]);
    }
}

#[test]
fn draws_a_missing_font_by_the_theme_where_the_target_does() {
    use crate::quirks::MissingFontFallback::ByTheme;
    // Calibri with a theme and Cambria without, whatever the entry says.
    for name in ["Absent", "Roman", "Swiss"] {
        assert_eq!(
            [true, false].map(|themed| fallback_face(ByTheme, themed, name)),
            [3, 1]
        );
    }
}

fn assert_missing_font_picks(
    installed: &'static [&'static str],
    entries_xml: &str,
    cases: &[(crate::quirks::MissingFontFallback, &str, u32)],
) {
    use crate::ns::W;
    use crate::props::FontRef;
    use f_office_xml::{Document, Limits};

    let fonts = Only(installed);
    let xml = format!(r#"<w:fonts xmlns:w="{W}">{entries_xml}</w:fonts>"#);
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let table = crate::styles::FontTable::read(&doc, doc.root().unwrap());
    let theme = crate::styles::Theme::default();
    for &(fallback, name, expected) in cases {
        let props = RunProps {
            font_ascii: Some(FontRef::Name(name.into())),
            ..RunProps::default()
        };
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(fallback));
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        let face = shaper.face(&props, true).unwrap();
        assert_eq!(
            shaper.faces[face.0].font.index(),
            expected,
            "{fallback:?} {name}"
        );
    }
}

#[test]
fn draws_a_missing_symbol_charset_font_by_its_font_table_entry_on_by_font_table() {
    use crate::quirks::MissingFontFallback::{ByFontTable, ByTheme};

    // ByFontTable maps OpenSymbol/StarSymbol -> Segoe UI Symbol (3), roman or pictorial PANOSE
    // -> Symbol (4), absent/00 PANOSE -> Wingdings (5), Latin PANOSE -> Calibri (2), while an
    // installed w:altName wins (Georgia = 6). ByTheme keeps Cambria (1) without a theme.
    assert_missing_font_picks(
        &[
            "Times New Roman",
            "Cambria",
            "Calibri",
            "Segoe UI Symbol",
            "Symbol",
            "Wingdings",
            "Georgia",
        ],
        concat!(
            r#"<w:font w:name="OpenSymbol"><w:altName w:val="Arial Unicode MS"/><w:charset w:val="01"/><w:family w:val="auto"/></w:font>"#,
            r#"<w:font w:name="OpenSymbol"><w:altName w:val="Arial Unicode MS"/><w:charset w:val="02"/><w:family w:val="auto"/></w:font>"#,
            r#"<w:font w:name="StarSymbol"><w:charset w:val="02"/><w:family w:val="roman"/></w:font>"#,
            r#"<w:font w:name="SymRoman"><w:charset w:val="02"/><w:family w:val="roman"/></w:font>"#,
            r#"<w:font w:name="SymAuto"><w:charset w:val="02"/><w:family w:val="auto"/></w:font>"#,
            r#"<w:font w:name="SymPict"><w:panose1 w:val="05000000000000000000"/><w:charset w:val="02"/><w:family w:val="auto"/></w:font>"#,
            r#"<w:font w:name="SymLatin"><w:panose1 w:val="020F0502020204030204"/><w:charset w:val="02"/><w:family w:val="auto"/></w:font>"#,
            r#"<w:font w:name="SymAlt"><w:altName w:val="Georgia"/><w:charset w:val="02"/><w:family w:val="auto"/></w:font>"#,
        ),
        &[
            (ByFontTable, "OpenSymbol", 3),
            (ByFontTable, "StarSymbol", 3),
            (ByFontTable, "SymRoman", 4),
            (ByFontTable, "SymAuto", 5),
            (ByFontTable, "SymPict", 4),
            (ByFontTable, "SymLatin", 2),
            (ByFontTable, "SymAlt", 6),
            (ByTheme, "OpenSymbol", 1),
            (ByTheme, "SymAuto", 1),
        ],
    );
}

#[test]
fn draws_a_missing_non_wgl4_arabic_or_hebrew_font_by_script_for_latin_on_by_font_table() {
    use crate::quirks::MissingFontFallback::{ByFontTable, ByTheme};

    assert_missing_font_picks(
        &[
            "Times New Roman",
            "Cambria",
            "Calibri",
            "Arial",
            "Sakkal Majalla",
        ],
        concat!(
            r#"<w:font w:name="ArAuto"><w:charset w:val="00"/><w:family w:val="auto"/><w:sig w:csb0="000000D3"/></w:font>"#,
            r#"<w:font w:name="ArRoman"><w:charset w:val="00"/><w:family w:val="roman"/><w:sig w:csb0="000000D3"/></w:font>"#,
            r#"<w:font w:name="HebRoman"><w:charset w:val="00"/><w:family w:val="roman"/><w:sig w:csb0="00000020"/></w:font>"#,
            r#"<w:font w:name="ArCharset"><w:charset w:val="B2"/><w:family w:val="auto"/></w:font>"#,
            r#"<w:font w:name="Wgl4Auto"><w:charset w:val="00"/><w:family w:val="auto"/><w:sig w:csb0="000000DF"/></w:font>"#,
            r#"<w:font w:name="Wgl4Roman"><w:charset w:val="00"/><w:family w:val="roman"/><w:sig w:csb0="000001FF"/></w:font>"#,
        ),
        &[
            (ByFontTable, "ArAuto", 3),
            (ByFontTable, "ArRoman", 4),
            (ByFontTable, "HebRoman", 0),
            (ByFontTable, "ArCharset", 3),
            (ByFontTable, "Wgl4Auto", 2),
            (ByFontTable, "Wgl4Roman", 1),
            (ByTheme, "ArAuto", 1),
        ],
    );
}

#[test]
fn draws_a_missing_classic_prefix_or_vietnamese_thai_font_on_by_font_table() {
    use crate::quirks::MissingFontFallback::{ByFontTable, ByTheme};

    assert_missing_font_picks(
        &[
            "Times New Roman",
            "Cambria",
            "Calibri",
            "Arial",
            "Courier New",
            "Palatino Linotype",
            "Candara",
            "Georgia",
            "Wingdings",
            "Angsana New",
            "Browallia New",
        ],
        concat!(
            r#"<w:font w:name="TimesLT"><w:charset w:val="BA"/><w:family w:val="roman"/></w:font>"#,
            r#"<w:font w:name="timeszzz"><w:charset w:val="00"/><w:family w:val="swiss"/></w:font>"#,
            r#"<w:font w:name="MyTimes"><w:charset w:val="00"/><w:family w:val="swiss"/></w:font>"#,
            r#"<w:font w:name="HelvLT"><w:charset w:val="00"/><w:family w:val="roman"/></w:font>"#,
            r#"<w:font w:name="CourierLT"><w:charset w:val="00"/><w:family w:val="roman"/></w:font>"#,
            r#"<w:font w:name="Palatino"><w:charset w:val="00"/><w:family w:val="swiss"/></w:font>"#,
            r#"<w:font w:name="CG OmegaLT"><w:charset w:val="00"/><w:family w:val="roman"/></w:font>"#,
            r#"<w:font w:name="TimesAlt"><w:altName w:val="Georgia"/><w:charset w:val="00"/><w:family w:val="swiss"/></w:font>"#,
            r#"<w:font w:name="TimesSym"><w:charset w:val="02"/><w:family w:val="auto"/></w:font>"#,
            r#"<w:font w:name="TimesAr"><w:charset w:val="B2"/><w:family w:val="auto"/></w:font>"#,
            r#"<w:font w:name="TimesVn"><w:charset w:val="A3"/><w:family w:val="roman"/></w:font>"#,
            r#"<w:font w:name="VnCsb"><w:charset w:val="00"/><w:family w:val="roman"/><w:sig w:csb0="00000101"/></w:font>"#,
            r#"<w:font w:name="TimesTh"><w:charset w:val="DE"/><w:family w:val="roman"/></w:font>"#,
            r#"<w:font w:name="ThAuto"><w:charset w:val="DE"/><w:family w:val="auto"/></w:font>"#,
            r#"<w:font w:name="ThCsb"><w:charset w:val="00"/><w:family w:val="roman"/><w:sig w:csb0="00010000"/></w:font>"#,
        ),
        &[
            (ByFontTable, "TimesLT", 0),
            (ByFontTable, "timeszzz", 0),
            (ByFontTable, "TimesNoEntry", 0),
            (ByFontTable, "MyTimes", 2),
            (ByFontTable, "HelvLT", 3),
            (ByFontTable, "CourierLT", 4),
            (ByFontTable, "Palatino", 5),
            (ByFontTable, "CG OmegaLT", 6),
            (ByFontTable, "TimesAlt", 7),
            (ByFontTable, "TimesSym", 8),
            (ByFontTable, "TimesAr", 3),
            (ByFontTable, "TimesVn", 3),
            (ByFontTable, "VnCsb", 1),
            (ByFontTable, "TimesTh", 9),
            (ByFontTable, "ThAuto", 10),
            (ByFontTable, "ThCsb", 9),
            (ByTheme, "TimesLT", 1),
        ],
    );
}

/// The fonts of each glyph of `text` in a run in the font `name`, among Times New Roman,
/// Cambria, Calibri, Arial and Cambria Math, by a font table whose entries give
/// `Times New Roman CYR` and `Missing CYR` the Cyrillic character set, `Times New Roman CE`
/// the ANSI one and `Times New Roman Greek` the Cyrillic one and an alternate, each of the
/// class `roman`, with the fallback of a missing font by its font table entry.
fn suffixed_faces(names: crate::quirks::SuffixedFontNames, name: &str, text: &str) -> Vec<u32> {
    use crate::ns::W;
    use crate::props::FontRef;
    use f_office_xml::{Document, Limits};
    let fonts = Only(&[
        "Times New Roman",
        "Cambria",
        "Calibri",
        "Arial",
        "Cambria Math",
    ]);
    let entry = |name: &str, charset: &str, alternate: &str| {
        format!(
            r#"<w:font w:name="{name}">{alternate}<w:charset w:val="{charset}"/><w:family w:val="roman"/></w:font>"#
        )
    };
    let xml = format!(
        r#"<w:fonts xmlns:w="{W}">{}{}{}{}</w:fonts>"#,
        entry("Times New Roman CYR", "CC", ""),
        entry("Missing CYR", "CC", ""),
        entry("Times New Roman CE", "00", ""),
        entry(
            "Times New Roman Greek",
            "CC",
            r#"<w:altName w:val="Arial"/>"#
        ),
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let table = crate::styles::FontTable::read(&doc, doc.root().unwrap());
    let theme = crate::styles::Theme::default();
    let font = Some(FontRef::Name(name.into()));
    let props = RunProps {
        font_ascii: font.clone(),
        font_hansi: font,
        ..RunProps::default()
    };
    let fallback = match names {
        crate::quirks::SuffixedFontNames::DrawBase => {
            crate::quirks::MissingFontFallback::ByFontTable
        }
        crate::quirks::SuffixedFontNames::Missing => crate::quirks::MissingFontFallback::ByTheme,
    };
    let settings =
        super::ShaperSettings::base_with(|p| p.with_variant(fallback).with_variant(names));
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let mut glyphs = Vec::new();
    shaper.measure(&props, text, &mut glyphs);
    glyphs
        .iter()
        .map(|glyph| shaper.faces[glyph.face.0].font.index())
        .collect()
}

/// A, e acute, c caron, Cyrillic A, horizontal bar, numero sign: two characters of code page
/// 1252 and one of each class of a split run.
const SPLIT_TEXT: &str = "A\u{E9}\u{10D}\u{410}\u{2015}\u{2116}";

#[test]
fn splits_a_run_of_a_suffixed_font_name_whose_entry_gives_its_character_set() {
    use crate::quirks::SuffixedFontNames::DrawBase;
    // Code page 1252 keeps Times New Roman, letters take Calibri, General Punctuation Arial,
    // and the numero sign Cambria Math.
    assert_eq!(
        suffixed_faces(DrawBase, "Times New Roman CYR", SPLIT_TEXT),
        [0, 0, 2, 2, 3, 4]
    );
    // The suffix compares without regard to case.
    assert_eq!(
        suffixed_faces(DrawBase, "Times New Roman cyr", "A\u{410}"),
        [0, 2]
    );
}

#[test]
fn draws_a_suffixed_font_name_whole_with_its_family_without_that_entry() {
    use crate::quirks::SuffixedFontNames::DrawBase;
    // With an entry of another character set, or none, the family draws every character.
    assert_eq!(
        suffixed_faces(DrawBase, "Times New Roman CE", SPLIT_TEXT),
        [0; 6]
    );
    assert_eq!(
        suffixed_faces(DrawBase, "Times New Roman TUR", SPLIT_TEXT),
        [0; 6]
    );
    // A name whose family the caller lacks is a missing font: Cambria for its roman entry.
    assert_eq!(suffixed_faces(DrawBase, "Missing CYR", SPLIT_TEXT), [1; 6]);
    // The entry's alternate stands for the name first, and the run does not split.
    assert_eq!(
        suffixed_faces(DrawBase, "Times New Roman Greek", SPLIT_TEXT),
        [3; 6]
    );
}

#[test]
fn draws_a_suffixed_font_name_as_a_missing_font_where_the_target_does_not() {
    use crate::quirks::SuffixedFontNames::Missing;
    for name in ["Times New Roman CYR", "Times New Roman TUR"] {
        assert_eq!(suffixed_faces(Missing, name, SPLIT_TEXT), [1; 6], "{name}");
    }
}

#[test]
fn a_ligature_takes_its_own_advance_and_kerns_with_the_glyph_after_it() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    // A document in mode 14 or later, in which runs may turn on ligatures.
    let settings = super::ShaperSettings {
        ligatures: true,
        ..super::ShaperSettings::base()
    };
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings);
    let props = |ligatures| RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        ligatures,
        kern: Some(2),
        ..RunProps::default()
    };
    let measured = |shaper: &mut super::Shaper<'_>, ligatures| {
        let mut glyphs = Vec::new();
        shaper.measure(&props(ligatures), "fix", &mut glyphs);
        glyphs
            .iter()
            .map(|g| (g.id, g.advance.units(), g.part))
            .collect::<Vec<_>>()
    };
    // At 10 pt, 100 units are 25,400 and 1 unit is 254.
    assert_eq!(
        measured(&mut shaper, Some(true)),
        [
            (500, 150 * 254 - 20 * 254, false),
            (105, 0, true),
            (120, 25_400, false)
        ]
    );
    assert_eq!(
        measured(&mut shaper, None),
        [
            (102, 25_400 - 999 * 254, false),
            (105, 25_400, false),
            (120, 25_400, false)
        ]
    );
    // A kerned glyph keeps its own width for the PDF writer, 100 or 150 thousandths of an em;
    // a glyph that no kerning follows writes the rounding of its advance.
    let mut glyphs = Vec::new();
    shaper.measure(&props(None), "fix", &mut glyphs);
    let written: Vec<Option<u16>> = glyphs.iter().map(|g| g.written).collect();
    assert_eq!(written, [Some(100), None, None]);
    let mut glyphs = Vec::new();
    shaper.measure(&props(Some(true)), "fix", &mut glyphs);
    assert_eq!(glyphs.first().map(|g| g.written), Some(Some(150)));
    // Character spacing keeps the letters apart, also with ligatures turned on.
    let spaced = RunProps {
        spacing: Some(Length::from_units(-12_700)),
        ..props(Some(true))
    };
    let mut glyphs = Vec::new();
    shaper.measure(&spaced, "fix", &mut glyphs);
    let ids: Vec<u32> = glyphs.iter().map(|g| g.id).collect();
    assert_eq!(ids, [102, 105, 120]);
}

#[test]
fn an_older_compatibility_mode_keeps_the_letters_apart() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let shaper = super::Shaper::new(
        &Joining,
        &theme,
        &table,
        &super::ShaperSettings {
            ligatures: false,
            ..super::ShaperSettings::base()
        },
    );
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        ligatures: Some(true),
        ..RunProps::default()
    };
    // A shaper for another story of the document keeps the setting.
    for mut shaper in [shaper.fork(), shaper] {
        let mut glyphs = Vec::new();
        shaper.measure(&props, "fix", &mut glyphs);
        let ids: Vec<u32> = glyphs.iter().map(|g| g.id).collect();
        assert_eq!(ids, [102, 105, 120]);
    }
}

#[test]
fn applies_opentype_figure_forms_and_switches_stepping_when_enabled() {
    use crate::FaceMetrics;
    use f_office_fonts::{FontId, NumberForm, NumberSpacing};

    struct FigureFonts;
    impl crate::Fonts for FigureFonts {
        fn face(
            &self,
            _: &f_office_fonts::FamilyName,
            _: bool,
            _: bool,
        ) -> Option<crate::ChosenFace> {
            Some(crate::ChosenFace {
                font: FontId::from_index(0),
                metrics: FaceMetrics {
                    units_per_em: 1000,
                    ..FaceMetrics::default()
                },
                synthetic_bold: false,
                synthetic_italic: false,
                stands_in: false,
            })
        }
        fn glyph(&self, _: FontId, ch: char) -> Option<u32> {
            Some(u32::from(ch))
        }
        fn advance(&self, _: FontId, glyph: u32) -> Option<u16> {
            Some(if glyph == 500 { 340 } else { 500 })
        }
        fn figure_glyph(
            &self,
            _: FontId,
            glyph: u32,
            spacing: NumberSpacing,
            _: NumberForm,
        ) -> Option<u32> {
            (spacing == NumberSpacing::Proportional && glyph == u32::from('1')).then_some(500)
        }
    }

    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let base_props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        num_spacing: Some(NumberSpacing::Proportional),
        ..RunProps::default()
    };

    // Enabled (e.g. mode 15 default or enableOpenTypeFeatures="1"): substitutes '1' -> 500,
    // updates advance to 340/1000 em, and marks face for OpenType stepping.
    let mut on = super::Shaper::new(
        &FigureFonts,
        &theme,
        &table,
        &super::ShaperSettings {
            open_type_figures: crate::styles::OpenTypeFigures::On,
            ..super::ShaperSettings::base()
        },
    );
    let mut glyphs = Vec::new();
    on.measure(&base_props, "12", &mut glyphs);
    assert_eq!(
        glyphs.iter().map(|g| g.id).collect::<Vec<_>>(),
        [500, u32::from('2')]
    );
    assert!(glyphs[0].advance < glyphs[1].advance);
    assert!(on.faces().get(glyphs[0].face).unwrap().ligatures);

    // Disabled (e.g. enableOpenTypeFeatures="0" or mode 14 without it): no substitution and no
    // OpenType stepping flag.
    let mut off = super::Shaper::new(
        &FigureFonts,
        &theme,
        &table,
        &super::ShaperSettings {
            open_type_figures: crate::styles::OpenTypeFigures::Off,
            ..super::ShaperSettings::base()
        },
    );
    let mut off_glyphs = Vec::new();
    off.measure(&base_props, "12", &mut off_glyphs);
    assert_eq!(
        off_glyphs.iter().map(|g| g.id).collect::<Vec<_>>(),
        [u32::from('1'), u32::from('2')]
    );
    assert!(!off.faces().get(off_glyphs[0].face).unwrap().ligatures);
}

#[test]
fn open_type_run_features_enable_open_type_steps_only_when_open_type_figures_on() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let check = |props: &RunProps, open_type_figures| {
        let mut shaper = super::Shaper::new(
            &Joining,
            &theme,
            &table,
            &super::ShaperSettings {
                open_type_figures,
                ..super::ShaperSettings::base()
            },
        );
        let mut glyphs = Vec::new();
        shaper.measure(props, "ab", &mut glyphs);
        shaper.faces().get(glyphs[0].face).unwrap().ligatures
    };
    let base = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        ..RunProps::default()
    };
    let with_flags = |configure: fn(&mut crate::props::OpenTypeFlags)| {
        let mut flags = crate::props::OpenTypeFlags::default();
        configure(&mut flags);
        RunProps {
            open_type_flags: flags,
            ..base.clone()
        }
    };
    for configure in [
        (|f| f.set_contextual_alternates(true)) as fn(&mut crate::props::OpenTypeFlags),
        |f| f.set_stylistic_sets(true),
        |f| f.set_open_type_ligatures(true),
    ] {
        let props = with_flags(configure);
        assert!(check(&props, crate::styles::OpenTypeFigures::On));
        assert!(!check(&props, crate::styles::OpenTypeFigures::Off));
    }
    for configure in [
        (|f| f.set_contextual_alternates(false)) as fn(&mut crate::props::OpenTypeFlags),
        |f| f.set_stylistic_sets(false),
        |f| f.set_open_type_ligatures(false),
    ] {
        let props = with_flags(configure);
        assert!(!check(&props, crate::styles::OpenTypeFigures::On));
    }
}

#[test]
fn non_zero_character_spacing_disables_ligatures_open_type_steps_only() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let check = |props: &RunProps| {
        let mut shaper = super::Shaper::new(
            &Joining,
            &theme,
            &table,
            &super::ShaperSettings {
                open_type_figures: crate::styles::OpenTypeFigures::On,
                ..super::ShaperSettings::base()
            },
        );
        let mut glyphs = Vec::new();
        shaper.measure(props, "ab", &mut glyphs);
        shaper.faces().get(glyphs[0].face).unwrap().ligatures
    };
    let base = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        ..RunProps::default()
    };
    let mut ctx_flags = crate::props::OpenTypeFlags::default();
    ctx_flags.set_open_type_ligatures(true);
    let mut calt_flags = crate::props::OpenTypeFlags::default();
    calt_flags.set_contextual_alternates(true);
    let mut sset_flags = crate::props::OpenTypeFlags::default();
    sset_flags.set_stylistic_sets(true);
    for spacing in [Length::from_units(40 * 635), Length::from_units(-20 * 635)] {
        let spaced = Some(spacing);
        assert!(!check(&RunProps {
            ligatures: Some(true),
            spacing: spaced,
            ..base.clone()
        }));
        assert!(!check(&RunProps {
            open_type_flags: ctx_flags,
            spacing: spaced,
            ..base.clone()
        }));
        assert!(check(&RunProps {
            open_type_flags: calt_flags,
            spacing: spaced,
            ..base.clone()
        }));
        assert!(check(&RunProps {
            open_type_flags: sset_flags,
            spacing: spaced,
            ..base.clone()
        }));
        assert!(check(&RunProps {
            num_spacing: Some(f_office_fonts::NumberSpacing::Tabular),
            spacing: spaced,
            ..base.clone()
        }));
    }
}

#[test]
fn scales_the_characters_before_their_spacing() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        scale: Some(150),
        spacing: Some(Length::from_units(1_000)),
        ..RunProps::default()
    };
    let mut glyphs = Vec::new();
    shaper.measure(&props, "ab", &mut glyphs);
    // At 10 pt, a glyph of 100 units is 25,400 wide, so 38,100 at 150%, and the spacing
    // comes on top unscaled.
    let advances: Vec<i64> = glyphs.iter().map(|g| g.advance.units()).collect();
    assert_eq!(advances, [39_100, 39_100]);
}

#[test]
fn a_space_typed_in_a_math_run_holds_the_line_together_and_keeps_its_glyph() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    let text = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        ..RunProps::default()
    };
    let math = RunProps {
        math: Some(true),
        ..text.clone()
    };
    let normal_math = RunProps {
        math: Some(false),
        ..text.clone()
    };
    let (mut prose, mut equation, mut normal) = (Vec::new(), Vec::new(), Vec::new());
    shaper.measure(&text, "a b", &mut prose);
    shaper.measure(&math, "a b", &mut equation);
    shaper.measure(&normal_math, "a b", &mut normal);
    let kinds: Vec<SpaceKind> = equation.iter().map(|g| g.space).collect();
    assert_eq!(
        kinds,
        [SpaceKind::Free, SpaceKind::Equation, SpaceKind::Free]
    );
    assert_eq!(
        normal.iter().map(|g| g.space).collect::<Vec<_>>(),
        [SpaceKind::Free, SpaceKind::Equation, SpaceKind::Free]
    );
    assert!(crate::lines::is_space(&crate::lines::Piece::Glyph(
        prose[1]
    )));
    assert!(!crate::lines::is_space(&crate::lines::Piece::Glyph(
        equation[1]
    )));
    assert_eq!(equation[1].ch, ' ');
    assert_eq!(equation[1].id, prose[1].id);
    assert_eq!(equation[1].advance, prose[1].advance);
}

#[test]
fn an_operator_break_space_shapes_as_the_no_break_space_of_an_operator() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    let math = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        math: Some(true),
        ..RunProps::default()
    };
    let (mut no_break, mut operator) = (Vec::new(), Vec::new());
    shaper.measure(&math, "+\u{a0}", &mut no_break);
    shaper.measure(
        &math,
        &format!("+{}", super::OPERATOR_BREAK_SPACE),
        &mut operator,
    );
    assert_eq!(operator[1].ch, '\u{a0}');
    assert_eq!(operator[1].space, SpaceKind::Operator);
    assert_eq!(operator[1].id, no_break[1].id);
    assert_eq!(operator[1].advance, no_break[1].advance);
}

#[test]
fn a_spaced_glyph_keeps_its_own_written_width_and_carries_its_spacing() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        spacing: Some(Length::from_units(-12_700)),
        ..RunProps::default()
    };
    // A target that keeps the spacing in the advance writes the advance's rounding and
    // carries no spacing apart.
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    let mut glyphs = Vec::new();
    shaper.measure(&props, "ab", &mut glyphs);
    assert!(
        glyphs
            .iter()
            .all(|g| g.written.is_none() && g.spacing == Length::ZERO)
    );
    // A shaper for another story of the document keeps the setting.
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::DeviceAdvance::ExtrasOnTheirOwn)
    });
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings).fork();
    let mut glyphs = Vec::new();
    shaper.measure(&props, "ab", &mut glyphs);
    // At 10 pt, a glyph of 100 units is 25,400 wide, and condensed by 0.5 pt it steps 12,700.
    // The PDF writer writes its own width, 100 thousandths of an em, and the glyph keeps the
    // spacing apart for the device's steps.
    let measured: Vec<(i64, Option<u16>, i64)> = glyphs
        .iter()
        .map(|g| (g.advance.units(), g.written, g.spacing.units()))
        .collect();
    assert_eq!(
        measured,
        [(12_700, Some(100), -12_700), (12_700, Some(100), -12_700)]
    );
    // A run without spacing leaves the written width to the writer's rounding.
    let mut glyphs = Vec::new();
    let plain = RunProps {
        spacing: None,
        ..props
    };
    shaper.measure(&plain, "ab", &mut glyphs);
    assert!(
        glyphs
            .iter()
            .all(|g| g.written.is_none() && g.spacing == Length::ZERO)
    );
}

#[test]
fn clamps_condensed_character_spacing_at_zero_advance() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    // At 10 pt, a glyph of 100 units is 25,400 wide; condensing by 2 pt (-50,800) clamps
    // advance to 0 and caps spacing at -25,400 so ExtrasOnTheirOwn steps 0 rather than backward.
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        spacing: Length::from_twips(-40),
        ..RunProps::default()
    };
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::DeviceAdvance::ExtrasOnTheirOwn)
    });
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings);
    let mut glyphs = Vec::new();
    shaper.measure(&props, "a ", &mut glyphs);
    let measured: Vec<(i64, i64)> = glyphs
        .iter()
        .map(|g| (g.advance.units(), g.spacing.units()))
        .collect();
    assert_eq!(measured, [(0, -25_400), (0, -25_400)]);
}

#[test]
fn gives_full_width_characters_the_spacing_twice_when_byte_widths_balance() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        font_east_asia: Some(Box::new(crate::props::FontRef::Name("Any".into()))),
        spacing: Some(Length::from_units(1_000)),
        ..RunProps::default()
    };
    let advances = |spacing: crate::styles::FullWidthSpacing| {
        let mut shaper = super::Shaper::new(
            &Joining,
            &theme,
            &table,
            &super::ShaperSettings {
                full_width_spacing: spacing,
                ..super::ShaperSettings::base()
            },
        );
        let mut glyphs = Vec::new();
        shaper.measure(&props, "测、Ａa", &mut glyphs);
        glyphs
            .iter()
            .map(|g| g.advance.units())
            .collect::<Vec<i64>>()
    };
    // At 10 pt, a glyph of 100 units is 25,400 wide.
    assert_eq!(
        advances(crate::styles::FullWidthSpacing::Twice),
        [27_400, 27_400, 27_400, 26_400]
    );
    assert_eq!(
        advances(crate::styles::FullWidthSpacing::Once),
        [26_400, 26_400, 26_400, 26_400]
    );
}

#[test]
fn full_width_spacing_doubles_east_asian_side_em_glyphs_and_balanced_spaces() {
    struct FullEmEa;
    impl crate::Fonts for FullEmEa {
        fn face(
            &self,
            family: &FamilyName,
            _bold: bool,
            _italic: bool,
        ) -> Option<crate::ChosenFace> {
            let ea = family.as_str() == "EaFont";
            Some(crate::ChosenFace {
                font: f_office_fonts::FontId::from_index(u32::from(ea)),
                metrics: crate::FaceMetrics {
                    units_per_em: 1000,
                    east_asian: ea,
                    average_width: 500,
                    ..crate::FaceMetrics::default()
                },
                synthetic_bold: false,
                synthetic_italic: false,
                stands_in: false,
            })
        }
        fn glyph(&self, _font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            Some(u32::from(ch))
        }
        fn advance(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
            Some(if glyph <= 0x7F { 250 } else { 1000 })
        }
        fn kerning(
            &self,
            _: f_office_fonts::FontId,
            _: u32,
            _: u32,
            _: crate::KerningTable,
        ) -> i32 {
            0
        }
    }

    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::DeviceAdvance::ExtrasOnTheirOwn)
    });
    settings.full_width_spacing = crate::styles::FullWidthSpacing::Twice;

    let mut shaper = super::Shaper::new(&FullEmEa, &theme, &table, &settings);
    let base_props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("LatFont".into())),
        font_hansi: Some(crate::props::FontRef::Name("LatFont".into())),
        font_east_asia: Some(Box::new(crate::props::FontRef::Name("EaFont".into()))),
        size: Some(24),
        spacing: Some(Length::from_points(1).unwrap()),
        ..RunProps::default()
    };

    // With hint=eastAsia, full-em non-Latin-1 glyphs (“ — □ ①) get 2x spacing (12 + 2 = 14 pt),
    // while Latin-1 middle dot (·, U+00B7) gets 1x (12 + 1 = 13 pt).
    let hinted = RunProps {
        east_asian_hint: Some(true),
        ..base_props.clone()
    };
    let mut glyphs = Vec::new();
    shaper.measure(&hinted, "“—□①·", &mut glyphs);
    let pt14 = Length::from_points(14).unwrap();
    let pt13 = Length::from_points(13).unwrap();
    assert_eq!(
        glyphs.iter().map(|g| g.advance).collect::<Vec<_>>(),
        vec![pt14, pt14, pt14, pt14, pt13]
    );

    // Without hint=eastAsia, Latin-side 1-em punctuation (—) gets only 1x spacing.
    let mut lat_glyphs = Vec::new();
    shaper.measure(&base_props, "—", &mut lat_glyphs);
    assert_eq!(lat_glyphs[0].advance, pt13);

    // Horizontal scale (w:w=80) still applies 2x spacing to East Asian-side 1-em glyphs.
    let scaled_props = RunProps {
        scale: Some(80),
        ..hinted.clone()
    };
    let mut scaled_glyphs = Vec::new();
    shaper.measure(&scaled_props, "“", &mut scaled_glyphs);
    assert_eq!(
        scaled_glyphs[0].advance,
        (Length::from_points(12).unwrap() * 80).div_toward_zero(100)
            + Length::from_points(2).unwrap()
    );

    // Balanced spaces under FullWidthSpacing::Twice keep 2 * w:spacing and clear glyph.spacing.
    let mut sp_glyphs = Vec::new();
    shaper.measure(&base_props, " ", &mut sp_glyphs);
    shaper.balance_space_width(&mut sp_glyphs[0], true, true);
    assert_eq!(sp_glyphs[0].advance, Length::from_points(8).unwrap());
    assert_eq!(sp_glyphs[0].spacing, Length::ZERO);

    let neg_props = RunProps {
        spacing: Some(-Length::from_points(1).unwrap()),
        ..base_props
    };
    let mut neg_sp = Vec::new();
    shaper.measure(&neg_props, " ", &mut neg_sp);
    shaper.balance_space_width(&mut neg_sp[0], true, true);
    assert_eq!(neg_sp[0].advance, Length::from_points(4).unwrap());
    assert_eq!(neg_sp[0].spacing, Length::ZERO);
}

struct QuarterAndHalfSpace;

impl crate::Fonts for QuarterAndHalfSpace {
    fn face(&self, family: &FamilyName, _bold: bool, _italic: bool) -> Option<crate::ChosenFace> {
        let half = family.as_str() == "HalfSpace";
        Some(crate::ChosenFace {
            font: f_office_fonts::FontId::from_index(u32::from(half)),
            metrics: crate::FaceMetrics {
                units_per_em: 2048,
                east_asian: true,
                average_width: 1024,
                ..crate::FaceMetrics::default()
            },
            synthetic_bold: false,
            synthetic_italic: false,
            stands_in: false,
        })
    }
    fn glyph(&self, _font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Some(u32::from(ch))
    }
    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        if glyph == u32::from(' ') {
            Some(if font.index() == 1 { 1024 } else { 512 })
        } else {
            Some(2048)
        }
    }
    fn kerning(&self, _: f_office_fonts::FontId, _: u32, _: u32, _: crate::KerningTable) -> i32 {
        0
    }
}

#[test]
fn balanced_space_records_widening_extra_for_own_device_step() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let run = |font: &str, spacing: Option<Length>, scale: Option<i64>| RunProps {
        font_ascii: Some(crate::props::FontRef::Name(font.into())),
        font_hansi: Some(crate::props::FontRef::Name(font.into())),
        font_east_asia: Some(Box::new(crate::props::FontRef::Name(font.into()))),
        size: Some(32), // 16 pt (per_em = 133 dots at 600 DPI)
        spacing,
        scale,
        ..RunProps::default()
    };

    let pt = |n: i64| Length::from_points(n).unwrap();
    let balance = |shaper: &mut super::Shaper<'_>,
                   font: &str,
                   spacing: Option<Length>,
                   scale: Option<i64>,
                   times: usize| {
        let mut glyphs = Vec::new();
        shaper.measure(&run(font, spacing, scale), " ", &mut glyphs);
        for _ in 0..times {
            shaper.balance_space_width(&mut glyphs[0], true, true);
        }
        (glyphs[0].advance, glyphs[0].auto_space, glyphs[0].spacing)
    };

    // Under ExtrasOnTheirOwn, a 0.25-em space widened to 0.50 em records the +4 pt widening
    // delta in glyph.auto_space (idempotent on a second call), while a native 0.50-em space,
    // horizontally scaled runs (w:w != 100), and runs with non-zero w:spacing record zero.
    let mut extras = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::DeviceAdvance::ExtrasOnTheirOwn)
    });
    extras.full_width_spacing = crate::styles::FullWidthSpacing::Twice;
    let mut shaper = super::Shaper::new(&QuarterAndHalfSpace, &theme, &table, &extras);
    assert_eq!(
        [
            balance(&mut shaper, "QuarterSpace", None, None, 1),
            balance(&mut shaper, "QuarterSpace", None, None, 2),
            balance(&mut shaper, "HalfSpace", None, None, 1),
            balance(&mut shaper, "QuarterSpace", Some(pt(1)), None, 1),
            balance(&mut shaper, "QuarterSpace", None, Some(80), 1),
        ],
        [
            (pt(8), pt(4), Length::ZERO),
            (pt(8), pt(4), Length::ZERO),
            (pt(8), Length::ZERO, Length::ZERO),
            (pt(10), Length::ZERO, Length::ZERO),
            (
                (pt(8) * 80).div_toward_zero(100),
                Length::ZERO,
                Length::ZERO
            ),
        ],
    );

    // Under ExactAdvances, glyph.auto_space remains zero.
    let exact = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::DeviceAdvance::ExactAdvances)
    });
    let mut exact_shaper = super::Shaper::new(&QuarterAndHalfSpace, &theme, &table, &exact);
    assert_eq!(
        balance(&mut exact_shaper, "QuarterSpace", None, None, 1),
        (pt(8), Length::ZERO, Length::ZERO),
    );
}

#[test]
fn the_line_fit_in_whole_parts_counts_the_spacing_of_each_cell_at_its_nearest_part() {
    let point = Length::UNITS_PER_POINT;
    let parts = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::LineFitUnit::Whole4096ths)
    });
    // -9 twips are -1,843.2 4,096ths of a point, which the fit counts as -1,843: 0.2 of a part
    // more than the spacing, once for each cell.
    let condensed = Length::from_twips(-9).unwrap();
    assert_eq!(
        parts.spacing_fit_rounding(condensed, 1),
        -1_843 * point - condensed.units() * 4_096
    );
    assert_eq!(parts.spacing_fit_rounding(condensed, 1), point / 5);
    assert_eq!(parts.spacing_fit_rounding(condensed, 2), 2 * point / 5);
    // 3 twips are 614.4 parts, which the fit counts as 614.
    assert_eq!(
        parts.spacing_fit_rounding(Length::from_twips(3).unwrap(), 1),
        -2 * point / 5
    );
    // A spacing that is not whole twips counts as F-Office keeps it, as does a fit in
    // half-EMUs.
    assert_eq!(parts.spacing_fit_rounding(Length::from_units(1_000), 2), 0);
    let half_emus =
        super::ShaperSettings::base_with(|p| p.with_variant(crate::quirks::LineFitUnit::HalfEmus));
    assert_eq!(half_emus.spacing_fit_rounding(condensed, 2), 0);
}

#[test]
fn a_spaced_glyph_counts_in_the_line_fit_the_spacing_of_each_of_its_cells() {
    let point = Length::UNITS_PER_POINT;
    let condensed = Length::from_twips(-9).unwrap();
    // At 10 pt, a glyph of 100 units is 1 pt, a whole part, so its own advance counts nothing
    // beside it: a full-width character takes the spacing twice under
    // `FullWidthSpacing::Twice`, and counts it twice at its nearest part, 0.2 of a part more
    // than the spacing each time; a Latin letter once.
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        font_east_asia: Some(Box::new(crate::props::FontRef::Name("Any".into()))),
        spacing: Some(condensed),
        ..RunProps::default()
    };
    let settings = super::ShaperSettings {
        full_width_spacing: crate::styles::FullWidthSpacing::Twice,
        ..super::ShaperSettings::base_with(|p| {
            p.with_variant(crate::quirks::LineFitUnit::Whole4096ths)
        })
    };
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings);
    let mut glyphs = Vec::new();
    shaper.measure(&props, "测a", &mut glyphs);
    assert_eq!(
        glyphs.iter().map(|g| g.fit_rounding).collect::<Vec<_>>(),
        [2 * point / 5, point / 5]
    );
    // A balanced space counts its width, half an em, a whole part here, as its own advance,
    // and the spacing of both its cells.
    let mut spaces = Vec::new();
    shaper.measure(&props, " ", &mut spaces);
    let space = spaces.first_mut().expect("a space");
    shaper.balance_space(space);
    assert_eq!(
        space.advance,
        Length::from_points(5).unwrap() + condensed * 2
    );
    assert_eq!(space.fit_rounding, 2 * point / 5);
}

#[test]
fn punctuation_kerning_closes_shortened_mark_half_across_sizes_and_spacing() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut settings = super::ShaperSettings::base();
    settings.punctuation_kerning = crate::styles::PunctuationKerning::On;
    settings.full_width_spacing = crate::styles::FullWidthSpacing::Twice;
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings);

    let run = |sz: i64, sp: Option<i64>| RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        font_east_asia: Some(Box::new(crate::props::FontRef::Name("Any".into()))),
        east_asian_language: Some(crate::props::EastAsianLanguage::of("zh-CN")),
        size: Some(sz),
        kern: Some(2),
        spacing: sp.and_then(Length::from_points),
        ..RunProps::default()
    };

    // Mixed size KernedMark::Left (12 pt ） + 14 pt ：): closes left's half (6 pt).
    let (mut l1, mut r1) = (Vec::new(), Vec::new());
    shaper.measure(&run(24, None), "）", &mut l1);
    shaper.measure(&run(28, None), "：", &mut r1);
    let before = l1[0].advance;
    shaper.kern_across(&mut l1[0], &mut r1[0], None);
    assert_eq!(before - l1[0].advance, Length::from_points(6).unwrap());

    // Mixed size KernedMark::Right (12 pt （ + 16 pt 「): closes right's half (8 pt).
    let (mut l2, mut r2) = (Vec::new(), Vec::new());
    shaper.measure(&run(24, None), "（", &mut l2);
    shaper.measure(&run(32, None), "「", &mut r2);
    let before = l2[0].advance;
    shaper.kern_across(&mut l2[0], &mut r2[0], None);
    assert_eq!(before - l2[0].advance, Length::from_points(8).unwrap());

    // Shortened punctuation with w:spacing (+1 pt) under FullWidthSpacing::Twice closes
    // (12 + 2) / 2 = 7 pt on the shortened mark.
    let (mut l3, mut r3) = (Vec::new(), Vec::new());
    shaper.measure(&run(24, Some(1)), "）", &mut l3);
    shaper.measure(&run(24, None), "。", &mut r3);
    let before = l3[0].advance;
    shaper.kern_across(&mut l3[0], &mut r3[0], None);
    assert_eq!(before - l3[0].advance, Length::from_points(7).unwrap());
}

#[test]
fn punctuation_kerning_activates_from_east_asian_default_without_use_fe_layout() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let run = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        font_east_asia: Some(Box::new(crate::props::FontRef::Name("Any".into()))),
        east_asian_language: Some(crate::props::EastAsianLanguage::of("zh-CN")),
        size: Some(24),
        kern: Some(2),
        ..RunProps::default()
    };
    let measure_pair = |ea_default: bool, no_punct_kern: bool| {
        let mut settings = super::ShaperSettings::base_with(|p| {
            p.with_variant(crate::quirks::EastAsianAutoSpace::AverageWidthHalf)
        });
        settings.punctuation_kerning = crate::styles::PunctuationKerning::Off;
        settings.no_punctuation_kerning = no_punct_kern;
        let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings);
        shaper.set_east_asian_default(ea_default);
        let mut glyphs = Vec::new();
        shaper.measure(&run, "）。", &mut glyphs);
        glyphs[0].advance
    };
    let unkerned = measure_pair(false, false);
    assert_eq!(
        unkerned - measure_pair(true, false),
        Length::from_points(6).unwrap()
    );
    assert_eq!(measure_pair(true, true), unkerned);
}

#[test]
fn widens_synthetic_bold_glyphs_but_not_spaces_by_a_fiftieth_of_the_size() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    // The joining fonts have one regular face, so bold text is synthetic bold.
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    let advances = |shaper: &mut super::Shaper<'_>, bold| {
        let props = RunProps {
            font_ascii: Some(crate::props::FontRef::Name("Any".into())),
            bold: Some(bold),
            ..RunProps::default()
        };
        let mut glyphs = Vec::new();
        shaper.measure(&props, "a b", &mut glyphs);
        glyphs.iter().map(|g| g.advance.units()).collect::<Vec<_>>()
    };
    // At 10 pt, a glyph of 100 units is 25,400 wide, and a fiftieth of 10 pt is 5,080.
    assert_eq!(advances(&mut shaper, false), [25_400, 25_400, 25_400]);
    assert_eq!(advances(&mut shaper, true), [30_480, 25_400, 30_480]);
    // A target whose synthetic bold keeps the regular widths does not widen it, nor does a
    // shaper forked from it.
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::SyntheticBoldWidth::KeepsWidths)
    });
    let keeps = super::Shaper::new(&Joining, &theme, &table, &settings);
    assert_eq!(advances(&mut keeps.fork(), true), [25_400, 25_400, 25_400]);
}

#[test]
fn draws_small_capitals_at_four_fifths_of_the_size_to_the_nearest_half_point() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    let advances = |shaper: &mut super::Shaper<'_>, half_points| {
        let props = RunProps {
            font_ascii: Some(crate::props::FontRef::Name("Any".into())),
            size: Some(half_points),
            small_caps: Some(true),
            ..RunProps::default()
        };
        let mut glyphs = Vec::new();
        shaper.measure(&props, "Ab 1+", &mut glyphs);
        glyphs.iter().map(|g| g.advance.units()).collect::<Vec<_>>()
    };
    // A glyph of 100 units is a tenth of the size: 1.6 pt at 16 pt, and 1.3 pt at 13 pt,
    // which is 4/5 of 16 pt (12.8 pt) to the nearest half point. 4/5 of 12 pt (9.6 pt)
    // goes to 9.5 pt. The letter "b" and the space are small, and the capital, the digit
    // and the plus sign keep the full size.
    assert_eq!(
        advances(&mut shaper, 32),
        [40_640, 33_020, 33_020, 40_640, 40_640]
    );
    assert_eq!(
        advances(&mut shaper, 24),
        [30_480, 24_130, 24_130, 30_480, 30_480]
    );
}

#[test]
fn small_caps_scales_only_breaking_spaces_and_all_slots() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    let base = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        font_east_asia: Some(Box::new(crate::props::FontRef::Name("Any".into()))),
        font_cs: Some(Box::new(crate::props::FontRef::Name("Any".into()))),
        size: Some(32),    // 16 pt -> small 13 pt (33_020), full 16 pt (40_640)
        size_cs: Some(40), // 20 pt -> small 16 pt (40_640), full 20 pt (50_800)
        small_caps: Some(true),
        ..RunProps::default()
    };
    let full = 40_640;
    let small = 33_020;

    // Only U+0020, U+2005, and U+3000 scale to 4/5; NBSP and the other Unicode spaces stay full.
    let mut glyphs = Vec::new();
    shaper.measure(
        &base,
        " \u{2005}\u{3000}\u{00A0}\u{2002}\u{2003}\u{2004}\u{2007}\u{2009}\u{200A}\u{202F}",
        &mut glyphs,
    );
    assert_eq!(
        glyphs.iter().map(|g| g.advance.units()).collect::<Vec<_>>(),
        [
            small, small, small, full, full, full, full, full, full, full, full
        ]
    );

    // East Asian fullwidth lowercase and U+3000 scale to 4/5; ideographs and fullwidth uppercase keep full size.
    glyphs.clear();
    shaper.measure(&base, "\u{FF41}\u{FF21}\u{6F22}\u{3000}", &mut glyphs);
    assert_eq!(
        glyphs.iter().map(|g| g.advance.units()).collect::<Vec<_>>(),
        [small, full, full, small]
    );

    // Complex-script runs (<w:cs/> / <w:rtl/>) scale lowercase letters and plain spaces to 4/5 of w:szCs.
    let cs_props = RunProps {
        rtl: Some(true),
        ..base
    };
    glyphs.clear();
    shaper.measure(&cs_props, "a A\u{00A0}", &mut glyphs);
    assert_eq!(
        glyphs.iter().map(|g| g.advance.units()).collect::<Vec<_>>(),
        [40_640, 40_640, 50_800, 50_800]
    );
}

#[test]
fn leaves_out_the_format_characters_that_word_does_not_draw() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base());
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        ..RunProps::default()
    };
    let mut glyphs = Vec::new();
    shaper.measure(
        &props,
        "\u{FEFF}a\u{200B}b\u{200D}\u{2060}c\u{FE0F}\u{202C}",
        &mut glyphs,
    );
    let text: String = glyphs.iter().map(|g| g.ch).collect();
    assert_eq!(text, "abc");
}

/// The shaper leaves each format character out and marks the glyph after it, in a stretch of
/// Arabic letters, whose shaper takes the zero width non-joiner, and in other text alike; no
/// other glyph is marked, and an invisible operator marks none.
#[test]
fn marks_the_glyph_after_each_format_character() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let settings = super::ShaperSettings::base();
    let mut shaper = super::Shaper::new(&Shaping, &theme, &table, &settings);
    let props = RunProps {
        size: Some(20),
        size_cs: Some(20),
        ..RunProps::default()
    };
    let mut marked = |text: &str| {
        let mut glyphs = Vec::new();
        shaper.measure(&props, text, &mut glyphs);
        glyphs
            .iter()
            .map(|g| {
                (
                    g.ch,
                    g.left_out_before == super::LeftOutBefore::FormatCharacter,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        marked("\u{0628}\u{0646}\u{200C}\u{0645}\u{0647}"),
        [
            ('\u{0628}', false),
            ('\u{0646}', false),
            ('\u{0645}', true),
            ('\u{0647}', false),
        ]
    );
    assert_eq!(
        marked("ab\u{200C}c \u{200C}d"),
        [
            ('a', false),
            ('b', false),
            ('c', true),
            (' ', false),
            ('d', true),
        ]
    );
    let format = ('\u{200B}'..='\u{200F}')
        .chain('\u{202A}'..='\u{202E}')
        .chain(['\u{FEFF}']);
    for ch in format {
        assert_eq!(
            marked(&format!("ab{ch}c")),
            [('a', false), ('b', false), ('c', true)],
            "U+{:04X}",
            u32::from(ch)
        );
        assert_eq!(
            marked(&format!("\u{0628}{ch}\u{0646}")),
            [('\u{0628}', false), ('\u{0646}', true)],
            "U+{:04X}",
            u32::from(ch)
        );
    }
    assert!(
        marked("\u{0628}\u{0646} ab\u{2060}c")
            .iter()
            .all(|&(_, after)| !after)
    );
}

#[test]
fn draws_the_operators_and_joins_the_selectors_where_the_target_does() {
    use crate::quirks::InvisibleCharacters;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(InvisibleCharacters::OperatorsDrawnSelectorsJoined)
    });
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings);
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        ..RunProps::default()
    };
    let math = RunProps {
        math: Some(true),
        ..props.clone()
    };
    let mut measured_in = |props: &RunProps, text: &str| {
        let mut glyphs = Vec::new();
        shaper.measure(props, text, &mut glyphs);
        glyphs
    };
    // Text of an equation leaves every invisible character out.
    let in_math = measured_in(&math, "\u{FE00}f\u{2061}x\u{2060}\u{FE0F}");
    let mut measured = |text: &str| measured_in(&props, text);
    // The format characters are left out, the operators are drawn, and a selector inside its
    // run joins the character before it.
    let shown = |glyphs: &[super::Glyph]| glyphs.iter().map(|g| g.ch).collect::<String>();
    assert_eq!(shown(&in_math), "fx");
    assert_eq!(
        shown(&measured(
            "\u{FEFF}a\u{200B}b\u{200D}\u{2060}c\u{FE0F}\u{202C}"
        )),
        "ab\u{2060}c"
    );
    // A selector that opens its run, also after a format character, is drawn for the layout to
    // join or keep.
    let opening = measured("\u{200B}\u{FE00}d\u{2061}");
    assert_eq!(shown(&opening), "\u{FE00}d\u{2061}");
    let selectors: Vec<bool> = opening.iter().map(super::is_selector).collect();
    assert_eq!(selectors, [true, false, false]);
}

#[test]
fn decides_what_each_kind_of_invisible_character_does() {
    use super::decisions::Invisible;
    use crate::quirks::InvisibleCharacters;
    let chars = [
        'x', '\u{200C}', '\u{202E}', '\u{FEFF}', '\u{2060}', '\u{2064}', '\u{FE0F}',
    ];
    let decided = |variant, math| {
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(variant));
        chars.map(|ch| settings.invisible(ch, math))
    };
    let (drawn, left, joined) = (Invisible::Drawn, Invisible::Left, Invisible::Joined);
    let none_drawn = [drawn, left, left, left, left, left, left];
    for math in [false, true] {
        assert_eq!(decided(InvisibleCharacters::TakeNoRoom, math), none_drawn);
    }
    assert_eq!(
        decided(InvisibleCharacters::OperatorsDrawnSelectorsJoined, false),
        [drawn, left, left, left, drawn, drawn, joined]
    );
    // Text of an equation leaves every invisible character out.
    assert_eq!(
        decided(InvisibleCharacters::OperatorsDrawnSelectorsJoined, true),
        none_drawn
    );
}

/// The line of a run of the text color `0A141E` with the outline `line`, on a target whose
/// `TextOutlineColor` is `variant`.
fn drawn_outline(line: Option<TextOutline>, variant: TextOutlineColor) -> Option<Outline> {
    let props = RunProps {
        outline: line,
        color: Some(crate::props::Color::Rgb([10, 20, 30])),
        ..RunProps::default()
    };
    outline(
        &props,
        &super::ShaperSettings::base_with(|p| p.with_variant(variant)),
    )
}

#[test]
fn draws_outlines_with_a_theme_color_as_the_target_does() {
    let width = Length::from_emus(9_525).unwrap();
    let solid = |color| Some(TextOutline::Solid { width, color });
    let line = |r, g, b| {
        Some(Outline {
            width,
            color: Rgb { r, g, b },
            join: Join::Round,
        })
    };
    // Each line, and what a target that draws theme colors in yellow and one that draws the
    // theme's color give it: a theme color that F-Office does not resolve takes the run's text
    // color, and an RGB color is its own on both.
    let cases = [
        (
            solid(OutlineColor::Scheme(Some([0x44, 0x72, 0xC4]))),
            line(255, 255, 0),
            line(0x44, 0x72, 0xC4),
        ),
        (
            solid(OutlineColor::Scheme(None)),
            line(255, 255, 0),
            line(10, 20, 30),
        ),
        (
            solid(OutlineColor::Rgb([1, 2, 3])),
            line(1, 2, 3),
            line(1, 2, 3),
        ),
        (Some(TextOutline::None), None, None),
        (None, None, None),
    ];
    for (outline, yellow, theme) in cases {
        assert_eq!(drawn_outline(outline, TextOutlineColor::Yellow), yellow);
        assert_eq!(drawn_outline(outline, TextOutlineColor::Theme), theme);
    }
}

/// The fill behind a run with the highlight `highlight` over a red shading, in a document of
/// the compatibility mode `mode`, on a target whose `HighlightColors` is `variant`.
fn drawn_background(
    highlight: Option<Highlight>,
    mode: crate::mode::CompatibilityMode,
    variant: HighlightColors,
) -> Option<Rgb> {
    let props = RunProps {
        highlight,
        shading: Some(crate::props::Color::Rgb([255, 0, 0])),
        ..RunProps::default()
    };
    let settings = super::ShaperSettings {
        mode_rules: crate::mode::ModeRules::of(mode),
        ..super::ShaperSettings::base_with(|p| p.with_variant(variant))
    };
    background(&props, &settings)
}

#[test]
fn fills_highlights_in_the_targets_color_of_their_name() {
    use crate::mode::CompatibilityMode::{Below14, Mode14, Mode15};
    let rgb = |r, g, b| Some(Rgb { r, g, b });
    let red = rgb(255, 0, 0);
    // Each highlight, and the fill of a target that takes the table of ECMA-376 and of one
    // that takes the web's colors for six names in mode 14 and later: the highlight covers the
    // shading, and `none` or no highlight leaves the shading. In the modes before 14, both
    // targets take the table.
    let cases = [
        (
            Some(Highlight::Color(HighlightColor::LightGray)),
            rgb(192, 192, 192),
            rgb(211, 211, 211),
        ),
        (
            Some(Highlight::Color(HighlightColor::DarkGray)),
            rgb(128, 128, 128),
            rgb(169, 169, 169),
        ),
        (
            Some(Highlight::Color(HighlightColor::DarkBlue)),
            rgb(0, 0, 128),
            rgb(0, 0, 139),
        ),
        (
            Some(Highlight::Color(HighlightColor::DarkGreen)),
            rgb(0, 128, 0),
            rgb(0, 100, 0),
        ),
        (
            Some(Highlight::Color(HighlightColor::DarkMagenta)),
            rgb(128, 0, 128),
            rgb(128, 0, 128),
        ),
        (
            Some(Highlight::Color(HighlightColor::Green)),
            rgb(0, 255, 0),
            rgb(0, 255, 0),
        ),
        (Some(Highlight::None), red, red),
        (None, red, red),
    ];
    for (highlight, specified, six_web) in cases {
        for mode in [Below14, Mode14, Mode15] {
            assert_eq!(
                drawn_background(highlight, mode, HighlightColors::Specified),
                specified
            );
        }
        for (mode, fill) in [(Below14, specified), (Mode14, six_web), (Mode15, six_web)] {
            assert_eq!(
                drawn_background(highlight, mode, HighlightColors::SixWebColors),
                fill
            );
        }
    }
}

#[test]
fn scripts_of_equations_take_the_math_font_sizes_and_shifts() {
    use crate::props::MathScript;
    // Lengths in hundredths of a point.
    let pt = |hundredths: i64| Length::from_units(hundredths * Length::UNITS_PER_POINT / 100);
    let run = RunProps {
        size: Some(24),
        ..RunProps::default()
    };
    // Devices of a dot of a quarter point and of 0.24 pt.
    let (quarter, mac) = (per_inch(288), per_inch(300));
    let sup = MathScript::default().inside(MathStep::Superscript, None);
    let sub = MathScript::default().inside(MathStep::Subscript, None);
    // 73% of 12 pt is 8.76 pt, so 8.5 pt. A superscript rises 750/2048 of 12 pt, 4.39 pt, and a
    // subscript drops 418/2048 of it, 2.45 pt, each to the nearest dot.
    // A script is not a part of a fraction.
    let script = |size, rise| (pt(size), pt(rise), false);
    assert_eq!(math_size_and_rise(&run, sup, quarter), script(850, 450));
    assert_eq!(math_size_and_rise(&run, sub, quarter), script(850, -250));
    assert_eq!(math_size_and_rise(&run, sup, mac), script(850, 432));
    assert_eq!(math_size_and_rise(&run, sub, mac), script(850, -240));
    // A subscript inside the superscript takes 60%, 7.2 pt, so 7 pt, and drops 418/2048 of
    // its base's 8.5 pt from the superscript's baseline: 4.39 - 1.73 = 2.66, so 2.75.
    let inner = sup.inside(MathStep::Subscript, None);
    assert_eq!(math_size_and_rise(&run, inner, quarter), script(700, 275));
    // Raised text moves by its own distance as well.
    let raised = RunProps {
        position: Some(pt(100)),
        ..run.clone()
    };
    assert_eq!(math_size_and_rise(&raised, sup, quarter).1, pt(550));
    // A script of a display has the same size and shift.
    let display = MathScript::display();
    assert_eq!(
        math_size_and_rise(&run, display.inside(MathStep::Superscript, None), quarter),
        script(850, 450)
    );
}

#[test]
fn parts_of_fractions_take_the_math_font_sizes_and_shifts() {
    use crate::props::MathScript;
    let pt = |hundredths: i64| Length::from_units(hundredths * Length::UNITS_PER_POINT / 100);
    let quarter = per_inch(288);
    let run = |half_points| RunProps {
        size: Some(half_points),
        ..RunProps::default()
    };
    let part = |size, rise| (pt(size), pt(rise), true);
    let inline = MathScript::default();
    // In a line of text at 11 pt, the parts take script size, 8 pt; the numerator rises
    // 1200/2048 of 11 pt, 6.45 pt, and the denominator drops 1030/2048 of it, 5.53 pt.
    assert_eq!(
        math_size_and_rise(&run(22), inline.inside(MathStep::Numerator, None), quarter),
        part(800, 650)
    );
    assert_eq!(
        math_size_and_rise(
            &run(22),
            inline.inside(MathStep::Denominator, None),
            quarter
        ),
        part(800, -550)
    );
    // In a display at 12 pt, the parts keep the size, and shift 1550/2048 and 1370/2048 of it:
    // 9.08 and 8.03 pt.
    let display = MathScript::display();
    let numerator = display.inside(MathStep::Numerator, None);
    assert_eq!(
        math_size_and_rise(&run(24), numerator, quarter),
        part(1200, 900)
    );
    assert_eq!(
        math_size_and_rise(
            &run(24),
            display.inside(MathStep::Denominator, None),
            quarter
        ),
        part(1200, -800)
    );
    // A fraction in the numerator of a display stays in text style at full size (12 pt) unless
    // `m:smallFrac` is on, when it steps to script size (8.5 pt); either way its numerator rises
    // 1200/2048 of 12 pt more, 9.08 + 7.03 = 16.11 pt, so 16 pt.
    assert_eq!(
        math_size_and_rise(
            &run(24),
            numerator.inside(MathStep::Numerator, None),
            quarter
        ),
        part(1200, 1600)
    );
    assert_eq!(
        math_size_and_rise(
            &run(24),
            display
                .with_small_frac(crate::props::SmallFractions::On)
                .inside(MathStep::Numerator, None)
                .inside(MathStep::Numerator, None),
            quarter
        ),
        part(850, 1600)
    );
    // A superscript inside a numerator is still a part of the fraction.
    let inner = inline
        .inside(MathStep::Numerator, None)
        .inside(MathStep::Superscript, None);
    assert!(math_size_and_rise(&run(22), inner, quarter).2);
}

#[test]
fn parts_of_nobar_stacks_take_stack_shifts() {
    use crate::props::MathScript;
    let pt = |hundredths: i64| Length::from_units(hundredths * Length::UNITS_PER_POINT / 100);
    let quarter = per_inch(288);
    let run = RunProps {
        size: Some(24),
        ..RunProps::default()
    };
    let part = |size, rise| (pt(size), pt(rise), true);
    let inline = MathScript::default();
    let display = MathScript::display();
    assert_eq!(
        math_size_and_rise(&run, inline.inside(MathStep::StackTop, None), quarter),
        part(850, 550)
    );
    assert_eq!(
        math_size_and_rise(&run, inline.inside(MathStep::StackBottom, None), quarter),
        part(850, -450)
    );
    assert_eq!(
        math_size_and_rise(&run, display.inside(MathStep::StackTop, None), quarter),
        part(1200, 900)
    );
    assert_eq!(
        math_size_and_rise(&run, display.inside(MathStep::StackBottom, None), quarter),
        part(1200, -800)
    );
}

#[test]
fn structures_shift_their_parts_at_the_size_of_their_control_properties() {
    use crate::props::MathScript;
    let pt = |hundredths: i64| Length::from_units(hundredths * Length::UNITS_PER_POINT / 100);
    let quarter = per_inch(288);
    // Runs at 10 pt in a display fraction whose control properties are 14 pt: the parts keep
    // 10 pt, and shift 1550/2048 and 1370/2048 of 14 pt, 10.60 and 9.37 pt.
    let run = RunProps {
        size: Some(20),
        ..RunProps::default()
    };
    let display = MathScript::display();
    let numerator = display.inside(MathStep::Numerator, Some(28));
    let denominator = display.inside(MathStep::Denominator, Some(28));
    assert_eq!(
        math_size_and_rise(&run, numerator, quarter),
        (pt(1000), pt(1050), true)
    );
    assert_eq!(
        math_size_and_rise(&run, denominator, quarter),
        (pt(1000), pt(-925), true)
    );
    // A superscript in the numerator, of a structure whose control properties are 8 pt, rises
    // 750/2048 of 8 pt more, 2.93 pt: 13.53 pt in all, so 13.5. The superscript of a structure
    // without a control size rises at the size of its base's run, 10 pt: 3.66 pt, so 14.25.
    let sized = numerator.inside(MathStep::Superscript, Some(16));
    assert_eq!(math_size_and_rise(&run, sized, quarter).1, pt(1350));
    let plain = numerator.inside(MathStep::Superscript, None);
    assert_eq!(math_size_and_rise(&run, plain, quarter).1, pt(1425));
}

#[test]
fn superscripts_in_a_denominator_take_the_cramped_shift() {
    use crate::props::MathScript;
    let pt = |hundredths: i64| Length::from_units(hundredths * Length::UNITS_PER_POINT / 100);
    let quarter = per_inch(288);
    let run = RunProps {
        size: Some(24),
        ..RunProps::default()
    };
    let rise = |script| math_size_and_rise(&run, script, quarter).1;
    let display = MathScript::display();
    let numerator = display.inside(MathStep::Numerator, None);
    let denominator = display.inside(MathStep::Denominator, None);
    // In a display at 12 pt, the denominator drops 8.03 pt, to -8 on quarter points. A
    // superscript in it rises 615/2048 of 12 pt, 3.60 pt: -8.03 + 3.60 = -4.43, so -4.5. In
    // the numerator one rises 750/2048, 4.39 pt: 9.08 + 4.39 = 13.47, so 13.5.
    assert_eq!(rise(denominator), pt(-800));
    assert_eq!(
        rise(denominator.inside(MathStep::Superscript, None)),
        pt(-450)
    );
    assert_eq!(
        rise(numerator.inside(MathStep::Superscript, None)),
        pt(1350)
    );
    // Deeper in the denominator the part stays cramped: a superscript in the numerator of a
    // fraction in the denominator stays at 12 pt without `m:smallFrac` (-8.03 + 7.03 + 3.60 =
    // 2.60, so 2.5 pt), and takes script size 8.5 pt with `m:smallFrac` (-8.03 + 7.03 + 2.55 =
    // 1.55, so 1.5 pt).
    let inner = denominator.inside(MathStep::Numerator, None);
    let small_inner = display
        .with_small_frac(crate::props::SmallFractions::On)
        .inside(MathStep::Denominator, None)
        .inside(MathStep::Numerator, None);
    assert_eq!(
        (
            rise(inner.inside(MathStep::Superscript, None)),
            rise(small_inner.inside(MathStep::Superscript, None)),
        ),
        (pt(250), pt(150))
    );
    // A superscript beside a subscript in a denominator also takes the cramped shift:
    // -8.03 + 3.60 = -4.43, so -4.50 (keep_apart enforces SubSuperscriptGapMin afterward).
    let beside = denominator.inside(MathStep::SuperscriptBesideSubscript, None);
    assert_eq!(rise(beside), pt(-450));
    // The element of a radical is cramped: a superscript in it rises 3.60 pt, so 3.5, where
    // one outside rises 4.39, so 4.5.
    let element = display.cramped();
    assert_eq!(rise(element.inside(MathStep::Superscript, None)), pt(350));
    assert_eq!(rise(display.inside(MathStep::Superscript, None)), pt(450));
}

#[test]
fn superscripts_take_two_thirds_in_whole_half_points() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let run = |size, vertical| RunProps {
        size: Some(size),
        vertical,
        ..RunProps::default()
    };
    let sup = Some(VerticalAlign::Superscript);
    let lost = ScriptMove::LostSize(None);
    // 22 half-points: two thirds is 14.67, so 14.
    assert_eq!(
        size_and_rise(&run(22, sup), lost, ScriptScale::TwoThirds).0,
        points(14)
    );
    assert_eq!(
        size_and_rise(&run(24, sup), lost, ScriptScale::TwoThirds).0,
        points(16)
    );
    let sub = size_and_rise(
        &run(24, Some(VerticalAlign::Subscript)),
        lost,
        ScriptScale::TwoThirds,
    );
    assert_eq!(sub, (points(16), Length::from_units(-points(2).units())));
    assert_eq!(
        size_and_rise(&run(22, None), lost, ScriptScale::TwoThirds),
        (points(22), Length::ZERO)
    );
    // At 10 pt the run loses 3.5 pt: a superscript rises by that, a subscript drops a
    // quarter of it.
    assert_eq!(
        size_and_rise(&run(20, sup), lost, ScriptScale::TwoThirds),
        (points(13), points(7))
    );
    let sub = size_and_rise(
        &run(20, Some(VerticalAlign::Subscript)),
        lost,
        ScriptScale::TwoThirds,
    )
    .1;
    assert_eq!(sub, Length::from_units(-points(7).units() / 4));
}

fn script_size_in(
    half_points: i64,
    vertical: VerticalAlign,
    metrics: &crate::FaceMetrics,
) -> Length {
    let run = RunProps {
        size: Some(half_points),
        vertical: Some(vertical),
        ..RunProps::default()
    };
    let scale = ScriptScale::of_face(metrics, Some(vertical));
    size_and_rise(&run, ScriptMove::LostSize(None), scale).0
}

fn script_face(
    em: u16,
    superscript_size: i16,
    subscript_size: i16,
    superscript_offset: i16,
) -> crate::FaceMetrics {
    crate::FaceMetrics {
        units_per_em: em,
        superscript_size,
        subscript_size,
        superscript_offset,
        ..crate::FaceMetrics::default()
    }
}

#[test]
fn scripts_take_the_sizes_of_their_font_within_the_values_seen_to_keep_them() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let (sup, sub) = (VerticalAlign::Superscript, VerticalAlign::Subscript);
    // 1,229 of 2,048 units at 11 pt: 13.2 half-points, so 6.5 pt, where two thirds gives 7.
    let six_tenths = script_face(2048, 1229, 1229, 717);
    assert_eq!(script_size_in(22, sup, &six_tenths), points(13));
    // 1,331 of 2,048 units at 12 pt: 15.6 half-points, so 8 pt.
    assert_eq!(
        script_size_in(24, sup, &script_face(2048, 1331, 1331, 928)),
        points(16)
    );
    // A subscript takes the font's subscript size: 1,180 of 2,048 units at 12 pt is 13.8
    // half-points, so 7 pt, where the superscript is 7.5 pt.
    let apart = script_face(2048, 1250, 1180, 760);
    assert_eq!(script_size_in(24, sup, &apart), points(15));
    assert_eq!(script_size_in(24, sub, &apart), points(14));
    // Half an em with an offset of half an em keeps its own size: 6 pt at 12 pt.
    assert_eq!(
        script_size_in(24, sup, &script_face(256, 128, 128, 128)),
        points(12)
    );
}

#[test]
fn scripts_in_a_font_of_odd_values_take_three_fifths_of_the_size() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    // A superscript size of 0.3174 of the em (4 pt at 12 pt, a third of the line), an offset
    // of 0.8594 of the em, an offset of 0 or a font that gives no sizes takes three fifths:
    // 7 pt at 12 pt.
    for odd in [
        script_face(2048, 650, 650, 500),
        script_face(2048, 1579, 1579, 0),
        script_face(256, 128, 128, 220),
        script_face(2048, 1331, 1331, 0),
        script_face(1000, 0, 0, 0),
    ] {
        assert_eq!(
            script_size_in(24, VerticalAlign::Superscript, &odd),
            points(14)
        );
        assert_eq!(
            script_size_in(24, VerticalAlign::Subscript, &odd),
            points(14)
        );
    }
}

#[test]
fn scripts_of_at_most_a_third_of_their_line_take_three_fifths_line_by_line() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let (sup, sub) = (VerticalAlign::Superscript, VerticalAlign::Subscript);
    // 683 of 2,048 units: 7 half-points at 10 pt, more than a third, keeps; 7 at 10.5 pt and
    // 8 at 12 pt, a third, fall back to 6.5 and 7 pt.
    let third = script_face(2048, 683, 683, 976);
    assert_eq!(script_size_in(20, sup, &third), points(7));
    assert_eq!(script_size_in(21, sup, &third), points(13));
    assert_eq!(script_size_in(24, sub, &third), points(14));
    // 67 half-points at 100 pt keeps, 67 at 100.5 pt falls back.
    assert_eq!(script_size_in(200, sup, &third), points(67));
    assert_eq!(script_size_in(201, sup, &third), points(121));
}

#[test]
fn scripts_whose_superscript_offset_lies_below_a_quarter_of_their_line_fall_back_line_by_line() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let (sup, sub) = (VerticalAlign::Superscript, VerticalAlign::Subscript);
    let garamond = crate::FaceMetrics {
        line_top: 1765,
        script_top: 1765,
        descent: 539,
        ..script_face(2048, 1331, 1331, 469)
    };
    let perpetua = script_face(2048, 1331, 1331, 385);
    for (face, hp, kind, expected) in [
        (&garamond, 20, sup, 13),
        (&garamond, 23, sup, 15),
        (&garamond, 24, sup, 14),
        (&garamond, 24, sub, 14),
        (&garamond, 25, sup, 16),
        (&garamond, 28, sup, 17),
        (&perpetua, 18, sup, 11),
        (&perpetua, 19, sup, 12),
        (&perpetua, 20, sup, 12),
    ] {
        assert_eq!(script_size_in(hp, kind, face), points(expected));
    }
    // At 12 pt Garamond, fallback removes the 2.5 pt offset cap so the superscript rises 4.5 pt.
    for (hp, expected_rise) in [(20, 5), (24, 9)] {
        let run = RunProps {
            size: Some(hp),
            vertical: Some(sup),
            ..RunProps::default()
        };
        let edges = Edges {
            metrics: &garamond,
            dot: per_inch(600),
            heights: &|_| None,
            room: 0,
        };
        let scale = ScriptScale::of_face(&garamond, Some(sup));
        assert_eq!(
            size_and_rise(&run, ScriptMove::LineEdges(edges), scale).1,
            points(expected_rise)
        );
    }
}

#[test]
fn scripts_keep_sizes_of_the_font_up_to_its_em() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    // 0.90 and 1.00 of the em at 12 pt: 21.6 half-points, so 11 pt, and 12 pt.
    for (size, half_points) in [(1843, 22), (2048, 24)] {
        assert_eq!(
            script_size_in(
                24,
                VerticalAlign::Superscript,
                &script_face(2048, size, size, 976)
            ),
            points(half_points)
        );
    }
}

#[test]
fn scripts_meet_the_edges_of_their_line_on_dots_and_half_points() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let run = |size, vertical| RunProps {
        size: Some(size),
        vertical: Some(vertical),
        ..RunProps::default()
    };
    // The win metrics of Calibri, on a device of 288 dots per inch. The target with this
    // placement raises its superscripts at 10, 11 and 12 pt by 3, 3.5 and 4 pt, and drops its
    // subscripts by 1 pt.
    let dot = per_inch(288);
    let calibri = crate::FaceMetrics {
        units_per_em: 2048,
        line_top: 1950,
        script_top: 1950,
        descent: 550,
        ..crate::FaceMetrics::default()
    };
    let moved = |size, vertical, metrics| {
        let edges = Edges {
            metrics,
            dot,
            heights: &|_| None,
            room: 0,
        };
        size_and_rise(
            &run(size, vertical),
            ScriptMove::LineEdges(edges),
            ScriptScale::TwoThirds,
        )
        .1
    };
    for (size, rise) in [(20, 6), (22, 7), (24, 8)] {
        assert_eq!(
            moved(size, VerticalAlign::Superscript, &calibri),
            points(rise)
        );
        let drop = moved(size, VerticalAlign::Subscript, &calibri);
        assert_eq!(drop, Length::from_units(-points(2).units()));
    }
    // A font that raises superscripts by a quarter of an em and lowers subscripts by a tenth
    // keeps them there: at 14 pt, 3.5 pt and 1.5 pt, each to the nearest half-point.
    let low = crate::FaceMetrics {
        units_per_em: 1000,
        line_top: 1000,
        script_top: 1000,
        descent: 500,
        superscript_offset: 250,
        subscript_offset: 100,
        ..crate::FaceMetrics::default()
    };
    assert_eq!(moved(28, VerticalAlign::Superscript, &low), points(7));
    let drop = moved(28, VerticalAlign::Subscript, &low);
    assert_eq!(drop, Length::from_units(-points(3).units()));
}

#[test]
fn superscripts_whose_font_values_are_not_used_meet_the_line_top_within_the_em_without_a_cap() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let rise = |half_points: i64, metrics: &crate::FaceMetrics| {
        let run = RunProps {
            size: Some(half_points),
            vertical: Some(VerticalAlign::Superscript),
            ..RunProps::default()
        };
        let edges = Edges {
            metrics,
            dot: per_inch(600),
            heights: &|_| None,
            room: 0,
        };
        let scale = ScriptScale::of_face(metrics, Some(VerticalAlign::Superscript));
        size_and_rise(&run, ScriptMove::LineEdges(edges), scale).1
    };
    let with_top = |top: u16, offset: i16, size: i16, east_asian: bool| crate::FaceMetrics {
        line_top: top,
        script_top: top,
        descent: 500,
        east_asian,
        ..script_face(2048, size, size, offset)
    };
    // 0.317 of the em falls back at 12 pt: 7 pt, which loses 5 pt. A top of 0.928 of the em
    // meets the line's top 4.5 pt higher (11 pt against 6.5 pt), above the 3 pt to which an
    // offset of 0.244 of the em would cap it.
    assert_eq!(rise(24, &with_top(1900, 500, 650, false)), points(9));
    // A top above the em counts as the em, so the superscript rises by the size that it loses.
    assert_eq!(rise(24, &with_top(2300, 500, 650, false)), points(10));
    assert_eq!(rise(16, &with_top(2300, 0, 1331, false)), points(6));
    // So does a superscript in a font made for East Asian text, whatever its top.
    assert_eq!(rise(24, &with_top(1900, 0, 1331, true)), points(10));
    // A font that keeps its own size meets the line's top no higher than its offset: 0.3335 of
    // the em keeps 3.5 pt at 10 pt and rises by 5 pt, not the 6.5 pt that it loses.
    assert_eq!(rise(20, &with_top(1900, 976, 683, false)), points(10));
}

#[test]
fn subscripts_meet_the_line_bottom_by_their_font_values_and_the_east_asian_room() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let drop = |half_points: i64, metrics: &crate::FaceMetrics, room: i64| {
        let run = RunProps {
            size: Some(half_points),
            vertical: Some(VerticalAlign::Subscript),
            ..RunProps::default()
        };
        let edges = Edges {
            metrics,
            dot: per_inch(600),
            heights: &|_| None,
            room,
        };
        let scale = ScriptScale::of_face(metrics, Some(VerticalAlign::Subscript));
        Length::ZERO - size_and_rise(&run, ScriptMove::LineEdges(edges), scale).1
    };
    let face = |superscript_offset: i16, subscript_offset: i16| crate::FaceMetrics {
        line_top: 1638,
        script_top: 1638,
        descent: 600,
        subscript_offset,
        ..script_face(2048, 1331, 1331, superscript_offset)
    };
    // A font that keeps its values: at 12 pt the subscript of 8 pt meets the line's bottom
    // 1 pt lower (3.5 pt against 2.5 pt), and an offset of 100 units caps it at 0.5 pt.
    assert_eq!(drop(24, &face(600, 100), 0), points(1));
    // With a subscript offset of 0 it does not move.
    assert_eq!(drop(24, &face(600, 0), 0), Length::ZERO);
    // A font whose values are not used takes 7 pt and meets the bottom with no cap: 1.5 pt.
    assert_eq!(drop(24, &face(0, 100), 0), points(3));
    // The room of a font made for East Asian text lies below its descent: 150 more units put
    // the bottoms at 4.5 pt and 2.5 pt.
    assert_eq!(drop(24, &face(0, 100), 150), points(4));
    // With 600 more units they lie at 7 pt and 4 pt, but a fifth of the line, 2.4 pt to the
    // nearest half-point, caps the drop at 2.5 pt.
    assert_eq!(drop(24, &face(0, 100), 600), points(5));
}

#[test]
fn east_asian_superscripts_include_east_asian_room_above_script_top() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let rise = |half_points: i64, metrics: &crate::FaceMetrics, room: i64| {
        let run = RunProps {
            size: Some(half_points),
            vertical: Some(VerticalAlign::Superscript),
            ..RunProps::default()
        };
        let edges = Edges {
            metrics,
            dot: per_inch(600),
            heights: &|_| None,
            room,
        };
        let scale = ScriptScale::of_face(metrics, Some(VerticalAlign::Superscript));
        size_and_rise(&run, ScriptMove::LineEdges(edges), scale).1
    };
    // FangSong / KaiTi / SimHei (upm=256, win=220/36, hhea gap=0, room=38, sup=128/128):
    // top room lifts the line top so superscripts reach the 50% ySuperscriptYOffset cap.
    let fangsong = crate::FaceMetrics {
        line_top: 220,
        script_top: 220,
        descent: 36,
        east_asian: true,
        ..script_face(256, 128, 128, 128)
    };
    assert_eq!(rise(20, &fangsong, 38), points(10));
    assert_eq!(rise(28, &fangsong, 38), points(14));
    assert_eq!(rise(40, &fangsong, 38), points(20));
    // Batang (upm=1024, win=879/145, room=154, sup=665/488): at 20 pt, 20.0 - 11.0 = 9.0 pt,
    // staying below the 9.5 pt ySuperscriptYOffset cap.
    let batang = crate::FaceMetrics {
        line_top: 879,
        script_top: 879,
        descent: 145,
        east_asian: true,
        ..script_face(1024, 665, 665, 488)
    };
    assert_eq!(rise(20, &batang, 154), points(9));
    assert_eq!(rise(28, &batang, 154), points(13));
    assert_eq!(rise(40, &batang, 154), points(18));
}

#[test]
fn substitute_script_glyph_inherits_primary_face_rise_and_keeps_own_size() {
    use crate::props::FontRef;
    use crate::quirks::{ScriptPlacement, ScriptSize, SubstituteFaces};

    struct PrimaryAndSub;
    impl crate::Fonts for PrimaryAndSub {
        fn face(
            &self,
            family: &FamilyName,
            _bold: bool,
            _italic: bool,
        ) -> Option<crate::ChosenFace> {
            let (id, metrics) = if family.is("Times New Roman") {
                (
                    0,
                    crate::FaceMetrics {
                        units_per_em: 2048,
                        line_top: 1912,
                        script_top: 1825,
                        descent: 443,
                        superscript_size: 1331,
                        subscript_size: 1331,
                        superscript_offset: 928,
                        subscript_offset: 293,
                        ..crate::FaceMetrics::default()
                    },
                )
            } else if family.is("Cambria Math") {
                (
                    1,
                    crate::FaceMetrics {
                        units_per_em: 2048,
                        line_top: 1950,
                        script_top: 1950,
                        descent: 450,
                        superscript_size: 1024,
                        subscript_size: 1024,
                        superscript_offset: 512,
                        subscript_offset: 200,
                        ..crate::FaceMetrics::default()
                    },
                )
            } else {
                return None;
            };
            Some(crate::ChosenFace {
                font: f_office_fonts::FontId::from_index(id),
                metrics,
                synthetic_bold: false,
                synthetic_italic: false,
                stands_in: false,
            })
        }
        fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            match (font.index(), ch) {
                (0, '1') | (1, '\u{2460}') => Some(1),
                _ => None,
            }
        }
        fn advance(&self, _font: f_office_fonts::FontId, _glyph: u32) -> Option<u16> {
            Some(1024)
        }
    }

    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(SubstituteFaces::ByBlock)
            .with_variant(ScriptPlacement::AlignsLineEdges)
            .with_variant(ScriptSize::FaceValues)
    });
    let mut shaper = super::Shaper::new(&PrimaryAndSub, &theme, &table, &settings);
    let tnr = Some(FontRef::Name("Times New Roman".into()));
    for vertical in [VerticalAlign::Superscript, VerticalAlign::Subscript] {
        let props = RunProps {
            font_ascii: tnr.clone(),
            font_hansi: tnr.clone(),
            size: Some(28),
            vertical: Some(vertical),
            ..RunProps::default()
        };
        let mut glyphs = Vec::new();
        shaper.measure(&props, "1\u{2460}", &mut glyphs);
        assert_eq!(glyphs.len(), 2);
        let primary = &shaper.faces[glyphs[0].face.0];
        let sub = &shaper.faces[glyphs[1].face.0];
        assert_eq!(primary.font.index(), 0);
        assert_eq!(sub.font.index(), 1);
        assert_eq!(sub.rise, primary.rise);
        assert_eq!(sub.size, Length::from_half_points(14).unwrap());
        assert_eq!(primary.size, Length::from_half_points(18).unwrap());
    }
}

#[test]
fn scripts_take_the_heights_of_the_vdmx_table_when_the_font_gives_them() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let run = |vertical| RunProps {
        size: Some(24),
        vertical: Some(vertical),
        ..RunProps::default()
    };
    // Times New Roman's win metrics and line gap, and the heights of its VDMX table at 32
    // and 48 pixels per em: 8 pt and 12 pt at 288 dots per inch. The target raises a
    // superscript at 12 pt by 4.5 pt and drops a subscript by 1 pt; the win metrics alone give
    // 4 pt and 0.5 pt.
    let dot = per_inch(288);
    let times = crate::FaceMetrics {
        units_per_em: 2048,
        line_top: 1912,
        script_top: 1825,
        descent: 443,
        ..crate::FaceMetrics::default()
    };
    let vdmx = |pels: u16| match pels {
        32 => Some((28, -8)),
        48 => Some((43, -12)),
        _ => None,
    };
    let moved = |vertical, heights: &dyn Fn(u16) -> Option<(i16, i16)>| {
        let edges = Edges {
            metrics: &times,
            dot,
            heights,
            room: 0,
        };
        size_and_rise(
            &run(vertical),
            ScriptMove::LineEdges(edges),
            ScriptScale::TwoThirds,
        )
        .1
    };
    let down = |half_points| Length::from_units(-points(half_points).units());
    assert_eq!(moved(VerticalAlign::Superscript, &vdmx), points(9));
    assert_eq!(moved(VerticalAlign::Subscript, &vdmx), down(2));
    assert_eq!(moved(VerticalAlign::Superscript, &|_| None), points(8));
    assert_eq!(moved(VerticalAlign::Subscript, &|_| None), down(1));
}

#[test]
fn superscripts_rise_no_higher_than_their_font_raises_them() {
    let points = |half_points: i64| Length::from_half_points(half_points).unwrap();
    let sup = RunProps {
        size: Some(28),
        vertical: Some(VerticalAlign::Superscript),
        ..RunProps::default()
    };
    // At 14 pt the run loses 5 pt. A font that raises superscripts by 0.25 em gives
    // 3.5 pt, and one that raises them by 0.5 em leaves the 5 pt.
    let metrics = |offset| crate::FaceMetrics {
        units_per_em: 1000,
        superscript_offset: offset,
        ..crate::FaceMetrics::default()
    };
    let rise = |offset| {
        let cap = super::superscript_cap(&sup, &metrics(offset));
        size_and_rise(&sup, ScriptMove::LostSize(cap), ScriptScale::TwoThirds).1
    };
    assert_eq!(rise(250), points(7));
    assert_eq!(rise(500), points(10));
    // A font that does not say keeps the lost size.
    assert_eq!(rise(0), points(10));
    let sub = RunProps {
        vertical: Some(VerticalAlign::Subscript),
        ..sup
    };
    let cap = super::superscript_cap(&sub, &metrics(250));
    assert_eq!(
        size_and_rise(&sub, ScriptMove::LostSize(cap), ScriptScale::TwoThirds).1,
        Length::from_units(-points(10).units() / 4)
    );
}

#[test]
fn ignores_vertical_align_on_math_runs_but_keeps_it_on_normal_math_text() {
    let full = Length::from_half_points(24).unwrap();
    let lost = ScriptMove::LostSize(None);
    for vertical in [VerticalAlign::Subscript, VerticalAlign::Superscript] {
        let math_run = RunProps {
            size: Some(24),
            math: Some(true),
            vertical: Some(vertical),
            ..RunProps::default()
        };
        assert_eq!(
            size_and_rise(&math_run, lost, ScriptScale::TwoThirds),
            (full, Length::ZERO)
        );
        let normal_math = RunProps {
            math: Some(false),
            ..math_run
        };
        let (size, rise) = size_and_rise(&normal_math, lost, ScriptScale::TwoThirds);
        assert!(size < full);
        assert_ne!(rise, Length::ZERO);
    }
}

#[test]
fn symbol_characters_read_as_word_writes_them() {
    let symbol = Some(SymbolFont::Symbol);
    let cases = [
        ('\u{F0B7}', symbol, 1, '\u{2022}'),
        ('\u{F0B7}', None, 1, '\u{B7}'),
        ('\u{F0A7}', Some(SymbolFont::Wingdings), 1, '\u{A7}'),
        ('\u{F071}', symbol, 1, 'q'),
        ('a', symbol, 1, 'a'),
        ('\u{A7}', Some(SymbolFont::Wingdings), 1, '\u{A7}'),
        ('\u{F100}', None, 1, '\u{F100}'),
        // A character that the font draws with its missing glyph has no text of its own.
        ('\u{F07F}', symbol, 0, '\u{FFFD}'),
        ('a', None, 0, 'a'),
        // In the Symbol font, a middle dot stands for the Symbol bullet.
        ('\u{B7}', symbol, 1, '\u{2022}'),
        ('\u{B7}', None, 1, '\u{B7}'),
    ];
    for (ch, font, id, text) in cases {
        assert_eq!(
            super::ShaperSettings::base_with(|p| p.with_variant(SymbolText::LowByte))
                .symbol_text(ch, font, id),
            text,
            "{ch:?}"
        );
    }
}

#[test]
fn knows_the_symbol_fonts_by_name_and_stands_in_for_their_bullets() {
    let with_codes =
        |family| SymbolFont::of(family).filter(|&font| super::symbol_table::has_codes(font));
    assert_eq!(
        (with_codes("wingdings"), with_codes("Wingdings 2")),
        (Some(SymbolFont::Wingdings), None)
    );
    assert_eq!(
        (symbol_stand_in('\u{F0B7}'), symbol_stand_in('a')),
        (Some('\u{2022}'), None)
    );
}

#[test]
fn symbol_characters_read_as_the_table_gives_them_where_the_target_says_so() {
    let (symbol, wingdings) = (Some(SymbolFont::Symbol), Some(SymbolFont::Wingdings));
    let cases = [
        ('\u{F0A7}', wingdings, 1, '\u{25AA}'),
        ('\u{F0FC}', wingdings, 1, '\u{2713}'),
        ('\u{F0B7}', symbol, 1, '\u{2022}'),
        ('\u{F02D}', symbol, 1, '\u{2212}'),
        // A code that the table lacks keeps the character of the area.
        ('\u{F0A8}', wingdings, 1, '\u{F0A8}'),
        ('\u{F0AF}', symbol, 1, '\u{F0AF}'),
        ('\u{F061}', symbol, 1, '\u{F061}'),
        // A font that the table lacks, such as Wingdings 2, keeps every character.
        ('\u{F051}', None, 1, '\u{F051}'),
        ('a', None, 1, 'a'),
        // A character that draws the missing glyph keeps the character of the area too.
        ('\u{F07F}', symbol, 0, '\u{F07F}'),
        // A character of one byte (0x20..=0xFF, including U+0020) in any symbol font resolves
        // through U+F000 + byte: a table entry when present, and U+F000 + byte otherwise.
        ('\u{B7}', symbol, 1, '\u{2022}'),
        ('\u{E8}', wingdings, 1, '\u{2794}'),
        ('\u{A7}', wingdings, 1, '\u{25AA}'),
        ('a', symbol, 1, '\u{F061}'),
        ('\u{A8}', wingdings, 1, '\u{F0A8}'),
        ('\u{A3}', Some(SymbolFont::Wingdings2), 1, '\u{F0A3}'),
        ('R', Some(SymbolFont::Wingdings2), 1, '\u{F052}'),
        ('p', Some(SymbolFont::Wingdings3), 1, '\u{F070}'),
        ('a', Some(SymbolFont::Webdings), 1, '\u{F061}'),
        (' ', symbol, 1, ' '),
        (' ', wingdings, 1, ' '),
        (' ', Some(SymbolFont::Wingdings2), 1, '\u{F020}'),
        (' ', Some(SymbolFont::Webdings), 1, '\u{F020}'),
        ('\u{E8}', None, 1, '\u{E8}'),
    ];
    for (ch, font, id, text) in cases {
        let written =
            super::ShaperSettings::base_with(|p| p.with_variant(SymbolText::TableOrSymbol))
                .symbol_text(ch, font, id);
        assert_eq!(written, text, "{ch:?}");
    }
}

#[test]
fn symbol_font_space_codes_are_non_breaking_symbol_glyphs() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(SymbolText::TableOrSymbol));
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings);

    let measure_spaces = |shaper: &mut super::Shaper<'_>, family: &str| {
        let props = RunProps {
            font_ascii: Some(crate::props::FontRef::Name(family.into())),
            font_hansi: Some(crate::props::FontRef::Name(family.into())),
            ..RunProps::default()
        };
        let mut glyphs = Vec::new();
        shaper.measure(&props, "\u{F020} ", &mut glyphs);
        glyphs
    };

    for family in ["Symbol", "Wingdings"] {
        let glyphs = measure_spaces(&mut shaper, family);
        let summary: Vec<_> = glyphs
            .into_iter()
            .map(|g| {
                let p = crate::lines::Piece::Glyph(g);
                (
                    g.ch,
                    g.space,
                    g.space.is_fixed(),
                    crate::lines::is_space(&p),
                    crate::lines::is_trailing_space(&p),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![(' ', SpaceKind::Symbol, true, false, false); 2],
            "{family}"
        );
    }

    let webdings: Vec<char> = measure_spaces(&mut shaper, "Webdings")
        .into_iter()
        .map(|g| g.ch)
        .collect();
    assert_eq!(webdings, vec!['\u{F020}', '\u{F020}']);
}

#[test]
fn starts_a_piece_at_each_256th_character_of_a_run_or_of_a_page() {
    let cases = [
        // From the start of the run.
        ((256, 256, 300), (0, 0), 256, true),
        ((512, 512, 512), (0, 0), 256, true),
        ((0, 0, 256), (0, 0), 256, false),
        ((255, 255, 255), (0, 0), 256, false),
        // From the paragraph's first character on a new page, at 100.
        ((512, 512, 512), (100, 100), 256, false),
        ((356, 356, 356), (100, 100), 256, true),
        ((612, 612, 612), (100, 100), 256, true),
        // A run that starts after it counts from its own start.
        ((256, 256, 900), (100, 100), 256, true),
        // Same-page column wrap or drop-cap end: 512-char chunks stay on page_from.
        ((466, 466, 466), (0, 210), 256, true),
        ((256, 256, 256), (0, 210), 256, false),
        ((512, 512, 512), (0, 340), 256, true),
        ((596, 596, 596), (0, 340), 256, false),
        ((768, 768, 768), (0, 605), 256, false),
        ((861, 861, 861), (0, 605), 256, true),
        ((1024, 1024, 1024), (0, 605), 256, true),
        ((1117, 1117, 1117), (0, 605), 256, false),
        ((1280, 1280, 1280), (0, 605), 256, true),
        // Page 2 column wrap: 512-char chunks count from page_from (100), not from 0.
        ((956, 956, 956), (100, 700), 256, true),
        ((1024, 1024, 1024), (100, 700), 256, false),
        ((1124, 1124, 1124), (100, 700), 256, true),
        ((1212, 1212, 1212), (100, 700), 256, false),
        // Mode 14 (512-char pieces) across a same-page column wrap keeps 512/1024.
        ((512, 512, 512), (0, 250), 512, true),
        ((762, 762, 762), (0, 250), 512, false),
        ((1024, 1024, 1024), (0, 250), 512, true),
        // Font-side change resets 256-char count within a chunk without moving 512-char chunks.
        ((256, 211, 256), (0, 0), 256, false),
        ((301, 256, 301), (0, 0), 256, true),
        ((512, 467, 512), (0, 0), 256, true),
        ((557, 512, 557), (0, 0), 256, false),
        ((512, 467, 512), (0, 0), 512, true),
        ((557, 512, 557), (0, 0), 512, false),
    ];
    for ((in_run, in_side, in_paragraph), from, length, expected) in cases {
        let place = super::TextPlace {
            in_run,
            in_side,
            in_paragraph,
            starts_buffer: false,
            run: None,
        };
        assert_eq!(
            place.starts_piece(from, length),
            expected,
            "{place:?} {from:?} {length}"
        );
    }
}

#[test]
fn takes_the_hhea_line_or_the_taller_line_as_the_profile_says() {
    // The hhea values 1523, -525 and 425 make a line of 2,473 units. The win line of 1,950
    // and 550 units is 2,500 units, so the line's top lies 1,950 units above the baseline.
    let metrics = crate::FaceMetrics {
        units_per_em: 2048,
        hhea_ascender: 1523,
        hhea_descender: -525,
        hhea_line_gap: 425,
        descent: 550,
        line_top: 1950,
        script_top: 1950,
        ..crate::FaceMetrics::default()
    };
    let size = Length::from_units(2048 * 100);
    let face = |line_height| plain_face(metrics, size, line_height);
    let hhea = face(LineHeight::TakesHheaLine);
    let taller = face(LineHeight::TakesTallerLine);
    assert_eq!(hhea.line_height().units(), 247_300);
    assert_eq!(taller.line_height().units(), 250_000);
    // The descent stays, and the ascent takes the rest of the line.
    assert_eq!(hhea.descent().units(), 55_000);
    assert_eq!(taller.descent().units(), 55_000);
    assert_eq!(taller.ascent().units(), 195_000);
}

#[test]
fn leaves_out_the_line_gap_of_a_font_made_for_east_asian_text() {
    // SimSun's metrics: a hhea line of 220 and 36 units with a gap of 36, over a win line of
    // 220 and 36. Its own line is 256 units without the gap on both lines of the profiles,
    // and its room above and below is 0.15 of that, 38 units, so the line is 332 units.
    let metrics = crate::FaceMetrics {
        units_per_em: 256,
        hhea_ascender: 220,
        hhea_descender: -36,
        hhea_line_gap: 36,
        descent: 36,
        line_top: 256,
        script_top: 220,
        east_asian: true,
        ..crate::FaceMetrics::default()
    };
    let size = Length::from_units(256 * 100);
    let face = |metrics, line_height| plain_face(metrics, size, line_height);
    for line_height in [
        LineHeight::TakesHheaLine,
        LineHeight::TakesTallerLine,
        LineHeight::TakesTallerLineEastAsianWin,
    ] {
        let face = face(metrics, line_height);
        assert_eq!(face.line_height().units(), 33_200);
        assert_eq!(face.descent().units(), 7_400);
        assert_eq!(face.ascent().units(), 25_800);
    }
    // A hhea line of 200 and 56 units with a gap of 36 over a win line of 230 and 50: without
    // the gap, the win line of 280 units is the taller line, and the line is 1.3 times that.
    let win = crate::FaceMetrics {
        hhea_ascender: 200,
        hhea_descender: -56,
        descent: 50,
        line_top: 242,
        script_top: 230,
        ..metrics
    };
    assert_eq!(
        face(win, LineHeight::TakesTallerLine).line_height().units(),
        36_400
    );
    assert_eq!(
        face(win, LineHeight::TakesHheaLine).line_height().units(),
        33_200
    );
    // A font that is not made for East Asian text keeps the gap.
    let latin = crate::FaceMetrics {
        east_asian: false,
        ..metrics
    };
    assert_eq!(
        face(latin, LineHeight::TakesHheaLine).line_height().units(),
        29_200
    );
}

#[test]
fn takes_the_win_line_of_an_east_asian_font_whose_hhea_line_is_taller_where_the_target_does() {
    // STFangsong's metrics in thousandths of the em: a hhea line of 986 and 315 without a gap
    // over a win line of 860 and 260. The taller line is the hhea line, 1301 units with a
    // room of 195 above and below; the win line is 1120 units with a room of 168.
    let metrics = crate::FaceMetrics {
        units_per_em: 1000,
        hhea_ascender: 986,
        hhea_descender: -315,
        hhea_line_gap: 0,
        descent: 260,
        line_top: 1041,
        script_top: 860,
        east_asian: true,
        ..crate::FaceMetrics::default()
    };
    let size = Length::from_units(1000 * 100);
    let taller = plain_face(metrics, size, LineHeight::TakesTallerLine);
    let win = plain_face(metrics, size, LineHeight::TakesTallerLineEastAsianWin);
    assert_eq!(taller.line_height().units(), 169_100);
    assert_eq!(taller.descent().units(), 45_500);
    assert_eq!(win.line_height().units(), 145_600);
    assert_eq!(win.descent().units(), 42_800);
    assert_eq!(win.ascent().units(), 102_800);
    // A font that is not made for East Asian text keeps the taller line.
    let latin = crate::FaceMetrics {
        east_asian: false,
        ..metrics
    };
    assert_eq!(
        plain_face(latin, size, LineHeight::TakesTallerLineEastAsianWin)
            .line_height()
            .units(),
        130_100
    );
}

#[test]
fn cuts_pieces_of_256_characters_from_mode_15_and_of_512_before() {
    let at = |in_run| super::TextPlace {
        in_run,
        in_side: in_run,
        in_paragraph: in_run,
        starts_buffer: false,
        run: None,
    };
    assert!(!at(256).starts_piece((0, 0), 512));
    assert!(at(1024).starts_piece((0, 0), 512));
}

/// [`Joining`] fonts whose bi-level advance at 1000 pixels per em is 101 pixels for "a" and
/// 100 pixels, the rounded advance, for every other glyph, and which are the target's own
/// face `Face-One` of version 2.5.
struct Hinted;

impl crate::Fonts for Hinted {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn bi_level_advance(
        &self,
        _font: f_office_fonts::FontId,
        glyph: u32,
        ppem: u16,
    ) -> Option<i32> {
        (ppem == 1000).then_some(if glyph == u32::from('a') { 101 } else { 100 })
    }

    fn target_face(&self, _font: f_office_fonts::FontId) -> Option<(String, String)> {
        Some(("Face-One".to_owned(), "Version 2.5".to_owned()))
    }
}

/// [`Joining`] fonts that kern the pair of a small r and a hyphen-minus by -76 units, and no pair
/// with U+2011.
struct HyphenPairs;

impl crate::Fonts for HyphenPairs {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn kerning(
        &self,
        _font: f_office_fonts::FontId,
        left: u32,
        right: u32,
        _table: crate::KerningTable,
    ) -> i32 {
        if matches!(
            (left, right),
            (0x72, 0x2D)
                | (0x2D, 0x41)
                | (0x54, 0x2013 | 0x2014 | 0xA0)
                | (0x2013 | 0x2014, 0x61)
                | (0xA0, 0x54)
                | (0x41, 0x56)
        ) {
            -76
        } else {
            0
        }
    }
}

/// Under `KerningTableRead::KernTableBeforeMode` and `NonBreakingHyphen::AsHyphenMinus`:
/// - Legacy regime (before mode 15 without `enableOpenTypeFeatures`): hyphens, non-breaking
///   hyphens, en/em dashes, and no-break spaces all kern.
/// - Pre-mode-15 OpenType regime (before mode 15 with `enableOpenTypeFeatures`): hyphens,
///   non-breaking hyphens, en/em dashes, and no-break spaces do not kern on either side.
/// - Mode 15+ regime: hyphens, non-breaking hyphens, and en/em dashes kern, while no-break
///   spaces do not kern on either side.
#[test]
fn kerns_dashes_and_no_break_spaces_by_open_type_regime() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::quirks::{KerningTableRead, NonBreakingHyphen};
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let props = RunProps {
        size: Some(20),
        kern: Some(2),
        ..RunProps::default()
    };
    let kerning = |mode, open_type, text: &str| {
        let rules = ModeRules::of(CompatibilityMode::read(mode)).with_open_type_features(open_type);
        let settings = super::ShaperSettings {
            mode_rules: rules,
            ..super::ShaperSettings::base_with(|p| {
                p.with_variant(NonBreakingHyphen::AsHyphenMinus)
                    .with_variant(KerningTableRead::KernTableBeforeMode)
            })
        };
        let mut shaper = super::Shaper::new(&HyphenPairs, &theme, &table, &settings);
        let mut glyphs = Vec::new();
        shaper.measure(&props, text, &mut glyphs);
        glyphs.first().map(|g| g.kerning.units())
    };
    let nb_before = format!("r{}G", super::NON_BREAKING_HYPHEN);
    let nb_after = format!("{}A", super::NON_BREAKING_HYPHEN);
    let dashes = [
        "r-G",
        "-A",
        &nb_before,
        &nb_after,
        "T\u{2013}a",
        "\u{2013}a",
        "T\u{2014}a",
        "\u{2014}a",
    ];
    let nbsps = ["T\u{00A0}x", "\u{00A0}T"];
    let regimes = [
        (Some(14), false, true, true),
        (Some(14), true, false, false),
        (Some(15), false, true, false),
    ];
    for (mode, open_type, dashes_kern, nbsp_kerns) in regimes {
        assert_ne!(kerning(mode, open_type, "AV"), Some(0));
        for text in dashes {
            assert_eq!(kerning(mode, open_type, text) != Some(0), dashes_kern);
        }
        for text in nbsps {
            assert_eq!(kerning(mode, open_type, text) != Some(0), nbsp_kerns);
        }
    }
}

/// A non-breaking hyphen takes the face's glyph for U+2011 under `NonBreakingHyphen::OwnGlyph`
/// and the glyph of the hyphen-minus under `NonBreakingHyphen::AsHyphenMinus`.
#[test]
fn draws_a_non_breaking_hyphen_with_the_glyph_that_the_quirk_names() {
    use crate::quirks::NonBreakingHyphen;
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let id = |variant| {
        let mut shaper = super::Shaper::new(
            &Joining,
            &theme,
            &table,
            &super::ShaperSettings::base_with(|p| p.with_variant(variant)),
        );
        let face = shaper.face(&RunProps::default(), true).unwrap();
        shaper.glyph(face, super::NON_BREAKING_HYPHEN).unwrap().id
    };
    assert_eq!(id(NonBreakingHyphen::OwnGlyph), 0x2011);
    assert_eq!(id(NonBreakingHyphen::AsHyphenMinus), u32::from('-'));
}

#[test]
fn writes_the_bi_level_width_where_it_differs_from_the_rounded_advance() {
    use crate::quirks::WrittenWidths;
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let written = |widths, ch| {
        let mut shaper = super::Shaper::new(
            &Hinted,
            &theme,
            &table,
            &super::ShaperSettings::base_with(|p| p.with_variant(widths)),
        );
        let face = shaper.face(&RunProps::default(), true).unwrap();
        shaper.glyph(face, ch).unwrap().written
    };
    assert_eq!(written(WrittenWidths::HintedAdvanceAt1000, 'a'), Some(101));
    assert_eq!(written(WrittenWidths::HintedAdvanceAt1000, 'b'), None);
    assert_eq!(written(WrittenWidths::RoundsAdvance, 'a'), None);
}

/// [`Joining`] fonts in an em of 2,000 units whose every glyph is 1,181 units wide, 590.5
/// thousandths of an em, but the ligature of "fi", 1,500 units wide, and which F-Office cannot
/// hint.
struct HalfWidths;

impl crate::Fonts for HalfWidths {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        let mut face = Joining.face(family, bold, italic)?;
        face.metrics.units_per_em = 2000;
        Some(face)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Some(if glyph == 500 { 1500 } else { 1181 })
    }

    fn ligatures(
        &self,
        font: f_office_fonts::FontId,
        glyphs: &[u32],
    ) -> Vec<f_office_fonts::Ligature> {
        Joining.ligatures(font, glyphs)
    }
}

#[test]
fn writes_a_width_of_a_half_thousandth_from_font_units() {
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::WrittenWidths::HintedAdvanceAt1000)
    });
    let mut shaper = super::Shaper::new(&HalfWidths, &theme, &table, &settings);
    let props = RunProps {
        size: Some(24),
        ..RunProps::default()
    };
    let face = shaper.face(&props, true).unwrap();
    let glyph = shaper.glyph(face, 'T').unwrap();
    // At 12 pt the advance is 179,984.4 half-EMUs, kept as 179,984, which counts 590.4987
    // thousandths of the em and rounds to 590. The writer writes 591 from font units
    //.
    let size = 24 * 12_700;
    assert_eq!(glyph.advance.units(), 179_984);
    assert_eq!(f_office_units::div_round(179_984 * 1000, size), 590);
    assert_eq!(glyph.written, Some(591));
    // At 12.5 pt the advance is 187,483.75 half-EMUs, kept as 187,484, which rounds to 591:
    // the text object's rounding is the writer's width, and the glyph takes none.
    let props = RunProps {
        size: Some(25),
        ..RunProps::default()
    };
    let face = shaper.face(&props, true).unwrap();
    assert_eq!(shaper.glyph(face, 'T').unwrap().written, None);
}

#[test]
fn a_ligature_writes_its_own_width_and_not_its_first_letters() {
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let settings = super::ShaperSettings {
        ligatures: true,
        ..super::ShaperSettings::base_with(|p| {
            p.with_variant(crate::quirks::WrittenWidths::HintedAdvanceAt1000)
        })
    };
    let mut shaper = super::Shaper::new(&HalfWidths, &theme, &table, &settings);
    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        size: Some(24),
        ligatures: Some(true),
        ..RunProps::default()
    };
    let mut glyphs = Vec::new();
    shaper.measure(&props, "fix", &mut glyphs);
    // At 12 pt the "f" alone would write 591 (590.5 rounded up from font units); the ligature
    // of 750 thousandths takes the text object's rounding of its own advance.
    let first = glyphs.first().unwrap();
    assert_eq!((first.id, first.written), (500, None));
    let mut glyphs = Vec::new();
    shaper.measure(
        &RunProps {
            ligatures: None,
            ..props
        },
        "fix",
        &mut glyphs,
    );
    assert_eq!(
        glyphs.first().map(|g| (g.id, g.written)),
        Some((102, Some(591)))
    );
}

/// [`Hinted`] with an interpreter that gives every glyph a device width of 17 dots, whose
/// face is the target's own when `own` is true, whose pair kerning comes from `source`, and
/// which kerns the pair `AV` by -50 units.
struct Instructed {
    own: bool,
    source: f_office_fonts::KerningSource,
}

impl Instructed {
    /// The target's own face, or another face when `own` is false, as a legacy-kern face.
    const fn legacy(own: bool) -> Self {
        Self {
            own,
            source: f_office_fonts::KerningSource::KernTable,
        }
    }
}

impl crate::Fonts for Instructed {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Hinted.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Hinted.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Hinted.advance(font, glyph)
    }

    fn kerning_source(&self, _font: f_office_fonts::FontId) -> f_office_fonts::KerningSource {
        self.source
    }

    fn target_face(&self, font: f_office_fonts::FontId) -> Option<(String, String)> {
        self.own.then(|| Hinted.target_face(font)).flatten()
    }

    fn device_width(&self, _font: f_office_fonts::FontId, _glyph: u32, _ppem: u16) -> Option<i32> {
        Some(17)
    }

    fn kerning(
        &self,
        _font: f_office_fonts::FontId,
        left: u32,
        right: u32,
        _table: crate::KerningTable,
    ) -> i32 {
        if (left, right) == (u32::from('A'), u32::from('V')) {
            -50
        } else {
            0
        }
    }
}

#[test]
fn takes_the_device_width_of_the_targets_own_face_from_its_instructions() {
    use crate::quirks::GridAdvances::{RightEdgeSteps, RoundToPdfSteps};
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let size = 11 * f_office_units::Length::UNITS_PER_POINT;
    let width = |own, advances| {
        let fonts = Instructed::legacy(own);
        let settings = on_steps(|p| p.with_variant(advances));
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        let fork = shaper.fork().face(&RunProps::default(), true).unwrap();
        let face = shaper.face(&RunProps::default(), true).unwrap();
        let face = super::FaceIndex(face.0.max(fork.0));
        shaper.device_width(face, 'I', u32::from('I'), (size, 44))
    };
    // Joining's glyphs are 100 of 1000 units wide.
    assert_eq!(width(true, RightEdgeSteps), Some((17, size / 10)));
    // A face that is not the target's own, and a target without whole-dot steps, keep the
    // advance rounded.
    assert_eq!(width(false, RightEdgeSteps), None);
    assert_eq!(width(true, RoundToPdfSteps), None);
}

#[test]
fn keeps_or_drops_the_device_width_of_a_kerned_run_by_the_targets_variant() {
    use crate::quirks::KernedDeviceWidths;
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let size = 11 * f_office_units::Length::UNITS_PER_POINT;
    let fonts = Instructed {
        own: true,
        source: f_office_fonts::KerningSource::Gpos,
    };
    let mode_15 = crate::mode::ModeRules::of(crate::mode::CompatibilityMode::Mode15);
    let width = |kerned, kern: Option<i64>| {
        let settings = super::ShaperSettings {
            mode_rules: mode_15,
            ..device_steps(kerned)
        };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        let props = RunProps {
            kern,
            ..RunProps::default()
        };
        let face = shaper.face(&props, true).unwrap();
        shaper
            .device_width(face, 'I', u32::from('I'), (size, 44))
            .map(|(width, _)| width)
    };
    let own = KernedDeviceWidths::Own;
    let on_its_own = KernedDeviceWidths::OwnWithKerningOnItsOwn;
    let nearest = KernedDeviceWidths::Nearest;
    // A kerned run that steps at the nearest dot has no device width of its own.
    assert_eq!(width(nearest, Some(2)), None);
    // A run without kerning, or below the kerned size, keeps its width.
    assert_eq!(width(nearest, None), Some(17));
    assert_eq!(width(nearest, Some(400)), Some(17));
    // The other variants keep the width of a run without kerning.
    assert_eq!(width(own, Some(2)), width(own, None));
    assert_eq!(width(on_its_own, Some(2)), Some(17));
}

/// The settings on the profile of a target whose device steps glyphs by whole dots
/// (`GridAdvances::RightEdgeSteps`), whose kerned runs step as `kerned` says.
fn device_steps(kerned: crate::quirks::KernedDeviceWidths) -> super::ShaperSettings {
    on_steps(|p| p.with_variant(kerned))
}

/// The settings on the profile of a target whose device steps glyphs by whole dots
/// (`GridAdvances::RightEdgeSteps`), with some quirks of another variant (`change`). Its
/// kerning comes from each face's own source, under the face's own steps also for a stand-in
/// (`KerningTableRead::FaceSource`, `DeviceAdvance::ExactAdvances`), so that the steps of a kerned
/// run follow from `KernedDeviceWidths` alone.
fn on_steps(
    change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
) -> super::ShaperSettings {
    let steps = crate::Target::all()
        .map(|target| crate::profile::Profile::of(target).unwrap())
        .find(|profile| {
            profile.quirks().grid_advances == crate::quirks::GridAdvances::RightEdgeSteps
        })
        .expect("a target steps glyphs by whole dots");
    let profile = change(
        &steps
            .with_variant(crate::quirks::KerningTableRead::FaceSource)
            .with_variant(crate::quirks::DeviceAdvance::ExactAdvances),
    );
    super::ShaperSettings::of(
        &crate::styles::Settings::default(),
        &profile.quirks(),
        profile.device().dot_size(),
    )
}

/// Whether a run with the kerning `kern` steps without the bias, and its device width, for
/// the target's variant `kerned` in a document of `mode` and a face whose kerning comes from
/// `source`, asked of a fork of the shaper.
fn kerned_steps(
    kerned: crate::quirks::KernedDeviceWidths,
    (mode, source): (
        crate::mode::CompatibilityMode,
        f_office_fonts::KerningSource,
    ),
    kern: Option<i64>,
) -> (bool, Option<i64>) {
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let size = 11 * f_office_units::Length::UNITS_PER_POINT;
    let fonts = Instructed { own: true, source };
    let settings = super::ShaperSettings {
        mode_rules: crate::mode::ModeRules::of(mode),
        ..device_steps(kerned)
    };
    let shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let props = RunProps {
        kern,
        ..RunProps::default()
    };
    // A fork keeps the mode rules.
    let mut shaper = shaper.fork();
    let face = shaper.face(&props, true).unwrap();
    let width = shaper.device_width(face, 'I', u32::from('I'), (size, 44));
    (
        shaper.steps_without_bias(face, 'I'),
        width.map(|(width, _)| width),
    )
}

/// Whether a run with standard ligatures on and the kerning `kern` steps without the bias in a
/// document of mode 15 and a GPOS-kerned face, on a target whose kerned runs step at the
/// nearest dot and whose runs with ligatures step as `ligatures` says.
fn ligature_steps_without_bias(ligatures: crate::quirks::LigatureSteps, kern: Option<i64>) -> bool {
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let fonts = Instructed {
        own: true,
        source: f_office_fonts::KerningSource::Gpos,
    };
    let settings = super::ShaperSettings {
        mode_rules: crate::mode::ModeRules::of(crate::mode::CompatibilityMode::Mode15),
        ligatures: true,
        ..on_steps(|p| {
            p.with_variant(crate::quirks::KernedDeviceWidths::Nearest)
                .with_variant(ligatures)
        })
    };
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let props = RunProps {
        kern,
        ligatures: Some(true),
        ..RunProps::default()
    };
    let face = shaper.face(&props, true).unwrap();
    shaper.steps_without_bias(face, 'I')
}

#[test]
fn steps_a_run_with_ligatures_as_a_kerned_run_where_the_target_does() {
    use crate::quirks::LigatureSteps;
    assert!(ligature_steps_without_bias(
        LigatureSteps::AsKernedRun,
        None
    ));
    assert!(ligature_steps_without_bias(
        LigatureSteps::AsKernedRun,
        Some(2)
    ));
    assert!(!ligature_steps_without_bias(
        LigatureSteps::AsTheirRun,
        None
    ));
    assert!(ligature_steps_without_bias(
        LigatureSteps::AsTheirRun,
        Some(2)
    ));
}

#[test]
fn steps_a_kerned_run_without_the_bias_where_the_target_does() {
    use crate::quirks::KernedDeviceWidths;
    let nearest = KernedDeviceWidths::Nearest;
    let gpos_15 = (
        crate::mode::CompatibilityMode::Mode15,
        f_office_fonts::KerningSource::Gpos,
    );
    // A kerned run in a GPOS-kerned face of a document of mode 15, of a target whose kerned
    // runs step at the nearest dot, steps without the bias and without a device width.
    assert_eq!(kerned_steps(nearest, gpos_15, Some(2)), (true, None));
    // A run without kerning, or below the kerned size, keeps the bias and its width.
    assert_eq!(kerned_steps(nearest, gpos_15, None), (false, Some(17)));
    assert_eq!(kerned_steps(nearest, gpos_15, Some(400)), (false, Some(17)));
    // `OwnWithKerningOnItsOwn` and `Own` keep the width and the bias.
    let on_its_own = KernedDeviceWidths::OwnWithKerningOnItsOwn;
    assert_eq!(
        kerned_steps(on_its_own, gpos_15, Some(2)),
        (false, Some(17))
    );
    let own = KernedDeviceWidths::Own;
    assert_eq!(kerned_steps(own, gpos_15, Some(2)), (false, Some(17)));
    // `Rounded` has no device width and keeps the bias.
    let rounded = KernedDeviceWidths::Rounded;
    assert_eq!(kerned_steps(rounded, gpos_15, Some(2)), (false, None));
}

#[test]
fn steps_a_kerned_run_by_its_device_widths_before_mode_15_and_in_a_legacy_kern_face_without_open_type()
 {
    use crate::mode::CompatibilityMode;
    use f_office_fonts::KerningSource;
    let nearest = crate::quirks::KernedDeviceWidths::Nearest;
    // Before mode 15, with the bias and the device width of a run without kerning, in either
    // kind of face; from mode 15, a legacy-kern face without active OpenType run features keeps
    // its device width and bias too (`OwnWithKerningOnItsOwn`).
    let own = (false, Some(17));
    for mode in [CompatibilityMode::Mode14, CompatibilityMode::Below14] {
        for source in [KerningSource::Gpos, KerningSource::KernTable] {
            assert_eq!(kerned_steps(nearest, (mode, source), Some(2)), own);
        }
    }
    let legacy_15 = (CompatibilityMode::Mode15, KerningSource::KernTable);
    assert_eq!(kerned_steps(nearest, legacy_15, Some(2)), own);
}

#[test]
fn steps_an_open_type_run_at_the_nearest_dot_even_in_a_legacy_kern_face() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::quirks::{KernedDeviceWidths, LigatureSteps};
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let size = 11 * f_office_units::Length::UNITS_PER_POINT;
    let fonts = Instructed {
        own: true,
        source: f_office_fonts::KerningSource::KernTable,
    };
    let check = |mode_rules, props: &RunProps| {
        let settings = super::ShaperSettings {
            mode_rules,
            ligatures: true,
            open_type_figures: crate::styles::OpenTypeFigures::On,
            ..on_steps(|p| {
                p.with_variant(KernedDeviceWidths::Nearest)
                    .with_variant(LigatureSteps::AsKernedRun)
            })
        };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        let face = shaper.face(props, true).unwrap();
        let width = shaper
            .device_width(face, 'I', u32::from('I'), (size, 44))
            .map(|(w, _)| w);
        (shaper.steps_without_bias(face, 'I'), width)
    };
    let mode_15 = ModeRules::of(CompatibilityMode::Mode15);
    let mode_14_ot = ModeRules::of(CompatibilityMode::Mode14).with_open_type_features(true);
    let mode_14 = ModeRules::of(CompatibilityMode::Mode14);
    let lig = RunProps {
        ligatures: Some(true),
        ..RunProps::default()
    };
    // Active OpenType run features step at the nearest dot without device width or bias even on
    // a non-GPOS-kern face in mode 15 and mode 14 with `enableOpenTypeFeatures="1"`.
    assert_eq!(check(mode_15, &lig), (true, None));
    assert_eq!(check(mode_14_ot, &lig), (true, None));
    // Below mode 15 without `enableOpenTypeFeatures`, they keep device widths and bias.
    assert_eq!(check(mode_14, &lig), (false, Some(17)));
    // With non-zero `w:spacing`, `w14:ligatures` no longer activates OpenType stepping.
    let spaced_lig = RunProps {
        spacing: Some(Length::from_units(40 * 635)),
        ..lig
    };
    assert_eq!(check(mode_15, &spaced_lig), (false, Some(17)));
}

#[test]
fn keeps_a_pairs_kerning_apart_for_the_steps_where_the_kerned_run_steps_so() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::quirks::KernedDeviceWidths::{Nearest, Own};
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let fonts = Instructed {
        own: true,
        source: f_office_fonts::KerningSource::Gpos,
    };
    // The kerning that the first glyph of `AV` keeps, and what each glyph steps on its own.
    let kerning = |kerned, mode| {
        let settings = super::ShaperSettings {
            mode_rules: ModeRules::of(mode),
            ..device_steps(kerned)
        };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        let props = RunProps {
            kern: Some(2),
            ..RunProps::default()
        };
        let mut glyphs = Vec::new();
        shaper.measure(&props, "AV", &mut glyphs);
        let steps: Vec<Length> = glyphs
            .iter()
            .map(|g| shaper.kerning_on_its_own(g))
            .collect();
        (glyphs.first().map(|g| g.kerning), steps)
    };
    let (kept, steps) = kerning(Nearest, CompatibilityMode::Mode14);
    let kept = kept.unwrap();
    assert!(kept < Length::ZERO);
    // Below mode 15, the kerned run steps the pair's kerning on its own after the first glyph.
    assert_eq!(steps, [kept, Length::ZERO]);
    // From mode 15 on it steps at the nearest dot, and `Own` keeps the kerning in the advance.
    let zero = vec![Length::ZERO, Length::ZERO];
    assert_eq!(kerning(Nearest, CompatibilityMode::Mode15).1, zero);
    assert_eq!(kerning(Own, CompatibilityMode::Mode14).1, zero);
}

#[test]
fn steps_a_kerned_run_as_own_where_nearest_or_own_does_not_step_at_the_nearest_dot() {
    use crate::mode::CompatibilityMode;
    use f_office_fonts::KerningSource;
    let either = crate::quirks::KernedDeviceWidths::NearestOrOwn;
    // In a GPOS-kerned face from mode 15 on, without the bias and without a device width.
    let gpos_15 = (CompatibilityMode::Mode15, KerningSource::Gpos);
    assert_eq!(kerned_steps(either, gpos_15, Some(2)), (true, None));
    // Elsewhere with the bias and its own device width, as a run without kerning.
    let own = (false, Some(17));
    for mode in [CompatibilityMode::Mode14, CompatibilityMode::Below14] {
        assert_eq!(
            kerned_steps(either, (mode, KerningSource::Gpos), Some(2)),
            own
        );
    }
    let legacy_15 = (CompatibilityMode::Mode15, KerningSource::KernTable);
    assert_eq!(kerned_steps(either, legacy_15, Some(2)), own);
}

/// A math font: [`Joining`] with a `MATH` table, whose sum (U+2211) has the display variant
/// 9000, 1500 units wide, with ink from -700 to 1250 of its 1000 units per em and an italic
/// correction of 400, and whose `x` has the script glyphs 7001 and 7002. Its opening parenthesis
/// has ink from -250 to 750, its sum from -200 to 800, and both have the vertical variants 8000
/// (1600 units tall, 200 wide, ink from -500 to 1100) and 8001 (2400 tall, 300 wide, ink from
/// -900 to 1500) after their own glyph, 1000 units tall. The parenthesis has an assembly of a
/// bottom 8100 and a top 8102, each 1200 tall with ink from 0 to 1200 and connectors of 400,
/// around the extender 8101, 1000 tall with ink from 0 to 1000 and connectors of 900, which
/// overlap by at least 100.
struct Operators;

impl crate::Fonts for Operators {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Some(match glyph {
            9000 => 1500,
            8000 => 200,
            8001 => 300,
            _ => 100,
        })
    }

    fn ink(
        &self,
        _font: f_office_fonts::FontId,
        glyph: u32,
    ) -> Result<Option<(i32, i32)>, f_office_fonts::OutlineError> {
        Ok(match glyph {
            9000 => Some((-700, 1250)),
            0x28 => Some((-250, 750)),
            0x2211 => Some((-200, 800)),
            8000 => Some((-500, 1100)),
            8001 => Some((-900, 1500)),
            8100 | 8102 => Some((0, 1200)),
            8101 => Some((0, 1000)),
            _ => None,
        })
    }

    fn math_limits(&self, _font: f_office_fonts::FontId) -> Option<f_office_fonts::MathLimits> {
        Some(f_office_fonts::MathLimits {
            math_leading: 125,
            display_operator_min_height: 1300,
            upper_limit_baseline_rise_min: 250,
            lower_limit_baseline_drop_min: 500,
            superscript_baseline_drop_max: 290,
            subscript_baseline_drop_min: 200,
            delimited_sub_formula_min_height: 1465,
        })
    }

    fn display_variant(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u32> {
        (glyph == 0x2211).then_some(9000)
    }

    fn vertical_variant(
        &self,
        _font: f_office_fonts::FontId,
        glyph: u32,
        least: i32,
    ) -> Option<(u32, bool)> {
        let variants = [(glyph, 1000), (8000, 1600), (8001, 2400)];
        if !matches!(glyph, 0x28 | 0x2211) {
            return None;
        }
        variants
            .iter()
            .find(|&&(_, height)| height >= least)
            .map(|&(variant, _)| (variant, true))
            .or(Some((8001, false)))
    }

    fn glyph_construction(
        &self,
        _font: f_office_fonts::FontId,
        glyph: u32,
        direction: f_office_fonts::StretchDirection,
    ) -> Option<f_office_fonts::GlyphConstruction> {
        (glyph == 0x28 && direction == f_office_fonts::StretchDirection::Vertical)
            .then(super::fake_parentheses)
    }

    fn italic_correction(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<i32> {
        (glyph == 9000).then_some(400)
    }

    fn script_glyph(
        &self,
        _font: f_office_fonts::FontId,
        glyph: u32,
        level: f_office_fonts::ScriptLevel,
    ) -> Option<u32> {
        let script = match level {
            f_office_fonts::ScriptLevel::Script => 7001,
            f_office_fonts::ScriptLevel::ScriptOfScript => 7002,
        };
        (glyph == u32::from('x')).then_some(script)
    }
}

/// A length in hundredths of a point.
fn hundredths(n: i64) -> Length {
    Length::from_units(n * Length::UNITS_PER_POINT / 100)
}

/// A 12 pt run in the parts `script` of an equation.
fn math_run(script: MathScript) -> RunProps {
    RunProps {
        size: Some(24),
        math_script: Some(script),
        ..RunProps::default()
    }
}

#[test]
fn draws_a_display_operator_large_with_the_room_of_its_ink() {
    use crate::Fonts as _;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let sum = |fonts: &dyn crate::Fonts| {
        let mut shaper = super::Shaper::new(fonts, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        let run = math_run(MathScript::display().large());
        shaper.measure(&run, "\u{2211}", &mut glyphs);
        let face = shaper.faces[glyphs[0].face.0].math;
        (glyphs[0].id, glyphs[0].advance, face.large, face.room)
    };
    // The display's sum is the variant, 1500/1000 of 12 pt wide, and its line gets the room
    // of its ink with MathLeading over it: 125/1000 of 12 pt, 1.5 pt.
    let leading = hundredths(150);
    assert_eq!(
        sum(&Operators),
        (9000, hundredths(1800), true, MathRoom::Ink { leading })
    );
    // A font without the table keeps the character's glyph and the room of its lines.
    assert_eq!(
        sum(&Joining),
        (0x2211, hundredths(120), true, MathRoom::Lines)
    );
    let font = f_office_fonts::FontId::from_index(0);
    assert_eq!(Operators.display_variant(font, 97), None);
}

#[test]
fn draws_the_script_glyphs_of_the_level_that_the_style_gives() {
    use crate::Fonts as _;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let glyph = |fonts: &dyn crate::Fonts, script: MathScript| {
        let mut shaper = super::Shaper::new(fonts, &theme, &table, &super::ShaperSettings::base());
        let mut glyphs = Vec::new();
        shaper.measure(&math_run(script), "xy", &mut glyphs);
        (glyphs[0].id, glyphs[1].id)
    };
    let (x, y) = (u32::from('x'), u32::from('y'));
    let sup = MathStep::Superscript;
    // A display, a script, a script of a script, and a fraction's part, which takes text
    // style in a display and script style in a line.
    let display = MathScript::display();
    assert_eq!(glyph(&Operators, display), (x, y));
    assert_eq!(glyph(&Operators, display.inside(sup, None)), (7001, y));
    let twice = display.inside(sup, None).inside(MathStep::Subscript, None);
    assert_eq!(glyph(&Operators, twice), (7002, y));
    let numerator = MathStep::Numerator;
    assert_eq!(glyph(&Operators, display.inside(numerator, None)), (x, y));
    let inline = MathScript::default().inside(numerator, None);
    assert_eq!(glyph(&Operators, inline), (7001, y));
    // A font without the feature keeps the base glyph.
    assert_eq!(glyph(&Joining, display.inside(sup, None)), (x, y));
    assert_eq!(
        Joining.script_glyph(
            f_office_fonts::FontId::from_index(0),
            x,
            f_office_fonts::ScriptLevel::Script
        ),
        None
    );
}

#[test]
fn gives_a_part_of_a_fraction_the_room_of_its_ink_in_a_math_font() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let room_on = |fonts: &dyn crate::Fonts, script: MathScript, display: DisplayFractionRoom| {
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(display));
        let mut shaper = super::Shaper::new(fonts, &theme, &table, &settings);
        let face = shaper.face(&math_run(script), true).unwrap();
        let face = &shaper.faces[face.0];
        (face.size, face.math.room)
    };
    let room = |fonts: &dyn crate::Fonts, script: MathScript| {
        room_on(fonts, script, DisplayFractionRoom::FontLines)
    };
    // In a line, the numerator takes 73 % of 12 pt, down to a half point, 8.5 pt, and the room
    // of its ink with MathLeading at the equation's size over it: 125/1000 of 12 pt, 1.5 pt.
    let inline = MathScript::default().inside(MathStep::Numerator, None);
    let leading = hundredths(150);
    assert_eq!(
        room(&Operators, inline),
        (hundredths(850), MathRoom::Ink { leading })
    );
    // A font without a `MATH` table takes the room of its ink below the line only.
    assert_eq!(room(&Joining, inline).1, MathRoom::InkBelow);
    // On a target whose variant is `DisplayFractionRoom::Ink`, the parts of a fraction in a
    // display, and a script inside one, take the room of their ink with the same MathLeading
    // over it; a font without a `MATH` table keeps the room of its lines there. The other
    // variant keeps the room of the font's lines.
    let ink = DisplayFractionRoom::Ink;
    let display = MathScript::display().inside(MathStep::Numerator, None);
    assert_eq!(
        room_on(&Operators, display, ink).1,
        MathRoom::Ink { leading }
    );
    let script = MathScript::display()
        .inside(MathStep::Denominator, None)
        .inside(MathStep::Subscript, None);
    assert_eq!(
        room_on(&Operators, script, ink).1,
        MathRoom::Ink { leading }
    );
    assert_eq!(room_on(&Joining, display, ink).1, MathRoom::Lines);
    assert_eq!(room(&Operators, display).1, MathRoom::Lines);
}

#[test]
fn gives_a_script_of_an_inline_equation_the_room_of_its_lines_and_its_ink_on_a_target_that_asks() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let room = |fonts: &dyn crate::Fonts, script: MathScript, variant: ScriptRoom| {
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(variant));
        let mut shaper = super::Shaper::new(fonts, &theme, &table, &settings);
        let face = shaper.face(&math_run(script), true).unwrap();
        shaper.faces[face.0].math.room
    };
    // On a target whose variant is `ScriptRoom::Ink`, a superscript, a subscript and a script
    // of a script of an inline equation or a display take the room of their font's lines and of
    // their ink, with MathLeading at the equation's size over it: 125/1000 of 12 pt, 1.5 pt.
    let both = MathRoom::LinesAndInk {
        leading: hundredths(150),
    };
    let inline = MathScript::default();
    let superscript = inline.inside(MathStep::Superscript, None);
    for script in [
        superscript,
        inline.inside(MathStep::Subscript, None),
        inline.inside(MathStep::SuperscriptBesideSubscript, None),
        superscript.inside(MathStep::Subscript, None),
        MathScript::display().inside(MathStep::Subscript, None),
    ] {
        assert_eq!(
            room(&Operators, script, ScriptRoom::Ink),
            both,
            "{script:?}"
        );
        // The other variant keeps the room of the font's lines.
        assert_eq!(
            room(&Operators, script, ScriptRoom::FontLines),
            MathRoom::Lines
        );
    }
    // A script whose font and the equation's math font both lack a `MATH` table, the base of a
    // script and a script inside a fraction, which takes the room of a fraction's part, keep
    // their rooms.
    let ink = ScriptRoom::Ink;
    assert_eq!(room(&Joining, superscript, ink), MathRoom::Lines);
    assert_eq!(room(&Operators, inline, ink), MathRoom::Lines);
    let in_fraction = inline
        .inside(MathStep::Numerator, None)
        .inside(MathStep::Superscript, None);
    assert_eq!(
        room(&Operators, in_fraction, ink),
        MathRoom::Ink {
            leading: hundredths(150)
        }
    );
    // When the enclosing equation has a different control size (8 pt) than the run (12 pt),
    // MathLeading scales by the equation's outermost control size (125/1000 * 8 = 1.00 pt).
    let smaller_equation = inline.inside(MathStep::Numerator, Some(16));
    assert_eq!(
        room(&Operators, smaller_equation, ink),
        MathRoom::Ink {
            leading: hundredths(100)
        }
    );
}

/// Fonts with the family `Text`, without a `MATH` table, and the math font `Cambria Math`, whose
/// `MATH` table is that of [`Operators`].
struct TextAndMath;

impl crate::Fonts for TextAndMath {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Only(&["Text", crate::math::MATH_FONT]).face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn math_limits(&self, font: f_office_fonts::FontId) -> Option<f_office_fonts::MathLimits> {
        (font.index() == 1)
            .then(|| Operators.math_limits(font))
            .flatten()
    }
}

#[test]
fn gives_a_script_of_normal_text_the_room_of_its_ink_with_the_leading_of_the_math_font() {
    use crate::props::FontRef;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(ScriptRoom::Ink));
    let room = |script: MathScript| {
        let mut shaper = super::Shaper::new(&TextAndMath, &theme, &table, &settings);
        let text = Some(FontRef::Name("Text".into()));
        let props = RunProps {
            font_ascii: text.clone(),
            font_hansi: text,
            math: Some(false),
            ..math_run(script)
        };
        let face = shaper.face(&props, true).unwrap();
        shaper.faces[face.0].math.room
    };
    // On a target whose variant is `ScriptRoom::Ink`, a superscript and a subscript of normal
    // text in a font without a `MATH` table take the room of their font's lines and of their
    // ink, with the MathLeading of the equation's math font at the equation's size over it:
    // 125/1000 of 12 pt, 1.5 pt.
    let both = MathRoom::LinesAndInk {
        leading: hundredths(150),
    };
    let inline = MathScript::default();
    assert_eq!(room(inline.inside(MathStep::Superscript, None)), both);
    assert_eq!(room(inline.inside(MathStep::Subscript, None)), both);
    // The base keeps the room of its font's lines, and a script inside a fraction of an inline
    // equation the room of a part of a fraction in such a font, its ink below the line.
    assert_eq!(room(inline), MathRoom::Lines);
    let in_fraction = inline
        .inside(MathStep::Numerator, None)
        .inside(MathStep::Superscript, None);
    assert_eq!(room(in_fraction), MathRoom::InkBelow);
}

#[test]
fn places_the_limits_of_a_display_operator_by_its_ink() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Operators, &theme, &table, &super::ShaperSettings::base());
    let mut limit = |step| {
        let face = shaper
            .face(&math_run(MathScript::display().inside(step, None)), true)
            .unwrap();
        let face = &shaper.faces[face.0];
        (face.size, face.rise, face.math.room)
    };
    // The limits take 8.5 pt. The upper one's baseline stands 1250 + 250 units of 12 pt above
    // the operator's, 18 pt, and the lower one's 700 + 500 units below it, 14.4 pt, and both
    // get the room of their ink with 1.5 pt over it.
    let room = MathRoom::Ink {
        leading: hundredths(150),
    };
    let stacked = Limit {
        operator: '\u{2211}',
        beside: false,
    };
    assert_eq!(
        limit(MathStep::UpperLimit(stacked)),
        (hundredths(850), hundredths(1800), room)
    );
    assert_eq!(
        limit(MathStep::LowerLimit(stacked)),
        (hundredths(850), hundredths(-1440), room)
    );
    // Beside the operator, the upper limit's baseline stands 1250 - 290 units above the
    // operator's, 11.52 pt, and the lower one's 700 + 200 units below it, 10.8 pt.
    let beside = Limit {
        beside: true,
        ..stacked
    };
    assert_eq!(
        limit(MathStep::UpperLimit(beside)),
        (hundredths(850), hundredths(1152), room)
    );
    assert_eq!(
        limit(MathStep::LowerLimit(beside)),
        (hundredths(850), hundredths(-1080), room)
    );
    // A script of a display keeps the room of its lines.
    assert_eq!(limit(MathStep::Superscript).2, MathRoom::Lines);
}

#[test]
fn stands_a_delimiter_with_the_middle_of_its_ink_on_the_math_axis() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Operators, &theme, &table, &super::ShaperSettings::base());
    let mut rise = |script: MathScript| {
        let face = shaper.face(&math_run(script), true).unwrap();
        shaper.faces[face.0].rise
    };
    // The parenthesis's ink runs from -250 to 750 of 1000 units, so its middle lies 3 pt above
    // the baseline at 12 pt, and the math axis 585/2048 of 12 pt, 3.43 pt: the parenthesis
    // rises 0.43 pt, 0.48 pt in whole dots of 0.24 pt.
    let inline = MathScript::default();
    assert_eq!(rise(inline.on_axis('(')), hundredths(48));
    assert_eq!(rise(MathScript::display().on_axis('(')), hundredths(48));
    // In a numerator it rises with the numerator: 1550/2048 of 12 pt and 0.43 pt, 9.51 pt, in
    // whole dots 9.60 pt, where the numerator's other runs rise 9.12 pt.
    let numerator = MathScript::display().inside(MathStep::Numerator, None);
    assert_eq!(rise(numerator), hundredths(912));
    assert_eq!(rise(numerator.on_axis('(')), hundredths(960));
    // A glyph without ink, and a run that is no delimiter, do not move.
    assert_eq!(rise(inline.on_axis('x')), Length::ZERO);
    assert_eq!(rise(inline), Length::ZERO);
}

#[test]
fn grows_a_delimiter_into_the_first_variant_that_reaches_a_share_of_its_need_or_its_need_less_the_shortfall()
 {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Operators, &theme, &table, &super::ShaperSettings::base());
    let face = shaper.face(&math_run(MathScript::display()), true).unwrap();
    let leading = hundredths(150);
    let mut grow = |need: Length| {
        let mut glyph = shaper.glyph(face, '(').unwrap();
        let sub_formula = shaper
            .grow(&mut glyph, (need, Length::ZERO), leading)
            .sub_formula;
        let grown = shaper.faces[glyph.face.0];
        (
            glyph.id,
            glyph.advance,
            grown.rise,
            grown.raised,
            grown.math.room,
            sub_formula,
        )
    };
    let room = MathRoom::Ink { leading };
    // The shortfall is 854/2048 of 12 pt, 417 of the font's 1000 units, and the share 0.8308.
    // A need of 1.8 em, 1800 units, asks for the larger of 1495 and 1383 units: the variant
    // 8000, 1600 tall and 200/1000 of 12 pt wide. The middle of its ink, 300 units, 3.6 pt,
    // comes to the axis, 585/2048 of 12 pt, 3.43 pt: it lies 0.17 pt lower, 0.24 pt in whole
    // dots of 0.24 pt. The need reaches the font's 1465 units of a subformula.
    assert_eq!(
        grow(hundredths(2160)),
        (
            8000,
            hundredths(240),
            hundredths(-24),
            hundredths(-24),
            room,
            true
        )
    );
    // A need of 1.95 em asks for 1620 units by the share, more than its 1533 units less the
    // shortfall: the variant 8001, whose ink's middle lies at 300 units too.
    assert_eq!(grow(hundredths(2340)).0, 8001);
    // A need beyond the tallest variant takes the first part of the assembly.
    assert_eq!(grow(hundredths(6000)).0, 8100);
    // A need of one em asks for 831 units, which the base glyph reaches: it keeps its glyph
    // and width and stands with its ink's middle, 250 units, on the axis, 0.43 pt higher,
    // 0.48 pt in whole dots. It is no subformula.
    assert_eq!(
        grow(hundredths(1200)),
        (
            0x28,
            hundredths(120),
            hundredths(48),
            hundredths(48),
            room,
            false
        )
    );
    // A glyph without vertical variants stays as it is.
    let mut x = shaper.glyph(face, 'x').unwrap();
    let before = x;
    shaper.grow(&mut x, (hundredths(2400), Length::ZERO), leading);
    assert_eq!(x, before);
}

#[test]
fn grows_a_delimiter_beyond_its_tallest_variant_into_the_parts_of_its_assembly() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Operators, &theme, &table, &super::ShaperSettings::base());
    let face = shaper.face(&math_run(MathScript::display()), true).unwrap();
    let leading = hundredths(150);
    let mut glyph = shaper.glyph(face, '(').unwrap();
    let grown = shaper.grow(&mut glyph, (hundredths(6000), Length::ZERO), leading);
    // A need of 5 em asks for 5000 less 417 units, 4583, beyond the tallest variant's 2400.
    // Three extenders are the fewest whose longest length, 5400 less four joins of 100,
    // reaches it. The joins overlap by 817 units in all: the two beside the bottom and the top
    // fall to 100, and the two between extenders share the rest, 308.5 each. The origins stand
    // 0, 1100, 1791.5, 2483 and 3383 units above the first one's, and the stack's ink, 4583
    // units, has its middle on the axis, 3.43 pt above the baseline: the bottom's origin lies
    // 24.07 pt below the baseline, and each origin goes to the nearest dot of 0.24 pt.
    let placed = |glyph: &super::Glyph| (glyph.id, shaper.faces[glyph.face.0].rise);
    assert_eq!(placed(&glyph), (8100, hundredths(-2400)));
    assert_eq!(
        grown.parts.iter().map(placed).collect::<Vec<_>>(),
        [
            (8101, hundredths(-1080)),
            (8101, hundredths(-264)),
            (8101, hundredths(576)),
            (8102, hundredths(1656))
        ]
    );
    // The parts after the first show a space, so that the text keeps one parenthesis, and each
    // takes the room of its ink.
    let looks: Vec<_> = grown
        .parts
        .iter()
        .map(|part| (part.ch, part.space, shaper.faces[part.face.0].math.room))
        .collect();
    let part_look = (' ', super::SpaceKind::Assembly, MathRoom::Ink { leading });
    assert_eq!(looks, [part_look; 4]);
    assert!(grown.sub_formula);
}

#[test]
fn moves_the_lower_limit_beside_a_display_operator_by_its_italic_correction() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let correction = |fonts: &dyn crate::Fonts, operator| {
        let mut shaper = super::Shaper::new(fonts, &theme, &table, &super::ShaperSettings::base());
        let face = shaper.face(&math_run(MathScript::display()), true).unwrap();
        shaper.italic_correction(face, operator)
    };
    // The display variant's 400 units of 12 pt: 4.8 pt.
    assert_eq!(correction(&Operators, '\u{2211}'), hundredths(480));
    // A glyph that the table does not list, and a font without the table, move nothing.
    assert_eq!(correction(&Operators, 'x'), Length::ZERO);
    assert_eq!(correction(&Joining, '\u{2211}'), Length::ZERO);
}

#[test]
fn grows_a_sum_to_the_first_variant_that_reaches_nine_tenths_of_its_elements_need() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let settings =
        super::ShaperSettings::base_with(|p| p.with_variant(crate::quirks::NaryGrowth::AxisShare));
    // The glyph that a 12 pt inline sum draws over an element whose ink stands on the baseline
    // and reaches `top` hundredths of a point above it.
    let grown = |top: i64| {
        let mut shaper = super::Shaper::new(&Operators, &theme, &table, &settings);
        let run = math_run(MathScript::default());
        let mut glyphs = Vec::new();
        shaper.measure(&run, "\u{2211}", &mut glyphs);
        let mut sum = glyphs[0];
        shaper.grow_nary_operator(&mut sum, &run, (Length::ZERO, hundredths(top)), false);
        sum.id
    };
    // The math axis stands 585/2048 of 12 pt, 3.43 pt, above the baseline, so the need is twice
    // the ink above it. The sum's own glyph, 1000 units of 12 pt tall, reaches 0.9 of a need up
    // to 13.33 pt, the variant 8000 (1600 units) up to 21.33 pt, and 8001 beyond.
    assert_eq!(grown(950), 0x2211);
    assert_eq!(grown(1080), 8000);
    assert_eq!(grown(1340), 8000);
    assert_eq!(grown(1490), 8001);
}

/// [`Joining`] fonts without pair kerning or ligatures: the family "Plain" is a second font,
/// and the first font's `MATH` table gives "x" and "y" an italic correction of 300 units, and
/// no other glyph one.
struct Slanted;

impl crate::Fonts for Slanted {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        let mut face = Joining.face(family, bold, italic)?;
        if family.is("Plain") {
            face.font = f_office_fonts::FontId::from_index(1);
        }
        Some(face)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn italic_correction(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<i32> {
        (font.index() == 0 && matches!(char::from_u32(glyph), Some('x' | 'y'))).then_some(300)
    }
}

#[test]
fn adds_the_italic_correction_before_another_font_but_not_before_a_script() {
    use crate::props::FontRef;
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let mut shaper = super::Shaper::new(&Slanted, &theme, &table, &super::ShaperSettings::base());
    let props = RunProps::default();
    let mut slanted = Vec::new();
    shaper.measure(&props, "x", &mut slanted);
    let plain = slanted[0].advance.units();
    // The text after an equation, in another font, gets the correction.
    let text = RunProps {
        font_ascii: Some(FontRef::Name("Plain".into())),
        font_hansi: Some(FontRef::Name("Plain".into())),
        ..RunProps::default()
    };
    let mut after = Vec::new();
    shaper.measure(&text, " ", &mut after);
    let mut last = slanted[0];
    shaper.correct_italic(&mut last, &after[0]);
    assert_eq!(last.advance.units(), plain * 4);
    // A glyph of the same font at another size, as a script's, does not.
    let script = RunProps {
        size: Some(16),
        ..RunProps::default()
    };
    let mut small = Vec::new();
    shaper.measure(&script, "=", &mut small);
    let mut base = slanted[0];
    shaper.correct_italic(&mut base, &small[0]);
    assert_eq!(base.advance.units(), plain);
}

#[test]
fn adds_the_italic_correction_of_a_slanted_glyph_before_an_upright_one() {
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let mut shaper = super::Shaper::new(&Slanted, &theme, &table, &super::ShaperSettings::base());
    let props = RunProps::default();
    let mut glyphs = Vec::new();
    shaper.measure(&props, "xy=x", &mut glyphs);
    let advances: Vec<i64> = glyphs.iter().map(|g| g.advance.units()).collect();
    let plain = advances[0];
    // "x" before the slanted "y" keeps its advance, "y" before "=" gains three times it, and
    // the last "x" has nothing after it.
    assert_eq!(advances, [plain, plain * 4, plain, plain]);
    // The glyph before the first of the next run's glyphs gets the correction too.
    let mut next = Vec::new();
    shaper.measure(&props, "=", &mut next);
    let mut last = glyphs[3];
    shaper.correct_italic(&mut last, &next[0]);
    assert_eq!(last.advance.units(), plain * 4);
    // Before an ordinary glyph, such as a digit, of the same run it has none, but before the
    // first of the next run's glyphs it does.
    let mut digit = Vec::new();
    shaper.measure(&props, "x2", &mut digit);
    assert_eq!(digit[0].advance.units(), plain);
    let mut last = glyphs[3];
    shaper.correct_italic(&mut last, &digit[1]);
    assert_eq!(last.advance.units(), plain * 4);
    // Without the table's values, as in fonts that are not for equations, nothing changes.
    let mut joined = Vec::new();
    super::Shaper::new(&Joining, &theme, &table, &super::ShaperSettings::base()).measure(
        &props,
        "y=",
        &mut joined,
    );
    assert_eq!(joined[0].advance.units(), plain);
}

/// A character takes the face slot of its script, and the size of small capitals moves ASCII
/// and other characters to their small faces; complex formatting and the East Asian hint come
/// before both. The hint's set of symbols also moves Greek, Cyrillic and the symbols, but not
/// spaces, combining marks or Latin letters.
#[test]
fn gives_each_character_the_face_slot_of_its_script_and_size() {
    use super::{FaceSlot, HintedSet, face_slot};
    let plain = (false, None);
    let punctuation = (false, Some(HintedSet::Punctuation));
    let symbols = (false, Some(HintedSet::Symbols));
    let cases = [
        ('a', false, plain, FaceSlot::Ascii),
        ('\u{00E9}', false, plain, FaceSlot::Other),
        ('a', true, plain, FaceSlot::SmallAscii),
        ('\u{00E9}', true, plain, FaceSlot::SmallOther),
        ('\u{0628}', false, plain, FaceSlot::Ascii),
        ('\u{0628}', true, plain, FaceSlot::SmallAscii),
        ('\u{0628}', false, (true, None), FaceSlot::Complex),
        ('a', true, (true, None), FaceSlot::SmallComplex),
        ('\u{4E2D}', false, plain, FaceSlot::EastAsian),
        ('\u{3000}', true, plain, FaceSlot::SmallEastAsian),
        ('\u{2019}', false, plain, FaceSlot::Other),
        ('\u{2019}', false, punctuation, FaceSlot::EastAsian),
        ('\u{03C9}', false, punctuation, FaceSlot::Other),
        ('\u{03C9}', false, symbols, FaceSlot::EastAsian),
        ('\u{0416}', false, symbols, FaceSlot::EastAsian),
        ('\u{02C7}', false, symbols, FaceSlot::EastAsian),
        ('\u{2502}', false, symbols, FaceSlot::EastAsian),
        ('\u{2713}', false, symbols, FaceSlot::EastAsian),
        ('\u{2019}', false, symbols, FaceSlot::EastAsian),
        ('\u{2002}', false, symbols, FaceSlot::Other),
        ('\u{0301}', false, symbols, FaceSlot::Other),
        ('\u{00E9}', false, symbols, FaceSlot::Other),
        ('\u{00A7}', false, plain, FaceSlot::Other),
        ('\u{00A7}', false, punctuation, FaceSlot::Other),
        ('\u{00A7}', false, symbols, FaceSlot::EastAsian),
        ('\u{00B0}', false, symbols, FaceSlot::EastAsian),
        ('\u{00B1}', false, symbols, FaceSlot::EastAsian),
        ('\u{00D7}', false, symbols, FaceSlot::EastAsian),
        ('\u{00F7}', false, symbols, FaceSlot::EastAsian),
        ('\u{00A5}', false, symbols, FaceSlot::Other),
    ];
    for (ch, small, context, slot) in cases {
        assert_eq!(face_slot(ch, small, context), slot, "{ch:?} small {small}");
    }
}

/// A character of the class of the East Asian font lies on the East Asian side; without the
/// hint every other character lies on the other side, and with it ASCII stays there while the
/// middle dot, the section sign and the characters outside Latin-1 but the Latin letters and
/// Greek Extended move to the East Asian side. A complex script character lies on the complex
/// script side. Spaces, every character of a run with complex formatting, and with the hint the
/// other characters of Latin-1, the Latin letters outside it and Greek Extended are open where
/// the hint leaves them open.
#[test]
fn gives_each_character_its_font_side() {
    use super::FontSide::{ComplexScript, EastAsian, Open, Other};
    use super::font_side;
    use super::script::HintedLatin;
    let (plain, hint, complex) = (
        (false, None),
        (false, Some(HintedLatin::Open)),
        (true, None),
    );
    let cases = [
        ('\u{4E00}', plain, EastAsian),
        ('\u{FF17}', plain, EastAsian),
        ('\u{3002}', hint, EastAsian),
        ('7', plain, Other),
        ('7', hint, Other),
        ('k', hint, Other),
        ('\u{00E9}', plain, Other),
        ('\u{0101}', plain, Other),
        ('\u{201C}', plain, Other),
        ('\u{03B1}', plain, Other),
        ('\u{00B7}', hint, EastAsian),
        ('\u{00A7}', hint, EastAsian),
        ('\u{201C}', hint, EastAsian),
        ('\u{2026}', hint, EastAsian),
        ('\u{203B}', hint, EastAsian),
        ('\u{2192}', hint, EastAsian),
        ('\u{2460}', hint, EastAsian),
        ('\u{03B1}', hint, EastAsian),
        ('\u{0434}', hint, EastAsian),
        ('\u{00E9}', hint, Open),
        ('\u{0101}', hint, Open),
        ('\u{1F00}', hint, Open),
        ('\u{1F00}', plain, Other),
        (' ', plain, Open),
        ('\u{0628}', plain, Open),
        ('\u{0628}', complex, Open),
        ('a', complex, Open),
    ];
    for (ch, (all_complex, hint), side) in cases {
        let found = font_side(ch, all_complex, hint, (false, false), |_| true);
        assert_eq!(found, side, "{ch:?} {all_complex} {hint:?}");
    }
    assert_eq!(
        font_side('\u{0628}', false, None, (false, true), |_| true),
        ComplexScript
    );
    assert_eq!(
        font_side('\u{05E9}', false, None, (false, true), |_| true),
        ComplexScript
    );
    assert_eq!(
        font_side('\u{0628}', true, None, (false, true), |_| true),
        Open
    );
}

/// When a run's ASCII and High ANSI font slots differ, ASCII characters (including spaces) take
/// `Other` while High ANSI characters (including hinted Latin characters that stay outside the
/// East Asian font) take `HighAnsi`.
#[test]
fn separates_ascii_and_high_ansi_sides_when_latin_slots_differ() {
    use super::FontSide::{EastAsian, HighAnsi, Open, Other};
    use super::script::{HintLanguage, HintedLatin};
    use super::{ascii_hansi_differ, font_side};
    use crate::props::{FontRef, RunProps};

    let slot_cases = [
        (None, None, false),
        (Some(FontRef::Name("Times New Roman".into())), None, false),
        (Some(FontRef::Name("Calibri".into())), None, true),
        (
            Some(FontRef::Name("Calibri".into())),
            Some(FontRef::Name("calibri".into())),
            false,
        ),
        (
            Some(FontRef::Name("Calibri".into())),
            Some(FontRef::MinorLatin),
            true,
        ),
        (Some(FontRef::MinorLatin), Some(FontRef::MinorLatin), false),
        (Some(FontRef::MinorLatin), Some(FontRef::MajorLatin), true),
    ];
    for (font_ascii, font_hansi, expected) in slot_cases {
        let props = RunProps {
            font_ascii,
            font_hansi,
            ..RunProps::default()
        };
        assert_eq!(ascii_hansi_differ(&props), expected);
    }

    let hint_other = Some(HintedLatin::ByLanguage(HintLanguage::Other));
    let hint_zh = Some(HintedLatin::ByLanguage(HintLanguage::Chinese));
    let char_cases = [
        ('a', false, None, Other),
        (' ', false, None, Other),
        ('\u{2019}', false, None, HighAnsi),
        ('\u{00E9}', false, None, HighAnsi),
        ('\u{4E00}', false, None, EastAsian),
        ('\u{0628}', false, None, Open),
        (' ', true, None, Open),
        ('\u{00E9}', false, hint_other, HighAnsi),
        ('\u{00E9}', false, hint_zh, EastAsian),
        ('\u{2019}', false, hint_other, EastAsian),
    ];
    for (ch, all_complex, hint, expected) in char_cases {
        assert_eq!(
            font_side(ch, all_complex, hint, (true, false), |_| true),
            expected
        );
    }
}

/// With the hint read by language, the Latin-1 characters of the first list of the table of the
/// East Asian hint (ECMA-376 Part 1, 17.3.2.26) take the East Asian side in every run; its Latin-1 letters for Chinese and Latin Extended
/// Additional only in a Chinese run; Latin Extended-A, Latin Extended-B and the IPA Extensions
/// in a Chinese run or under a Chinese character set; and the other characters of Latin-1 and
/// Greek Extended the other side. A character that the face of its side lacks stays open, and
/// the characters outside these blocks keep their sides.
#[test]
fn gives_hinted_latin_characters_the_side_of_their_language() {
    use super::FontSide::{EastAsian, Open, Other};
    use super::font_side;
    use super::script::{HintLanguage, HintedLatin};
    let [chinese, set, other] = [
        HintLanguage::Chinese,
        HintLanguage::ChineseSet,
        HintLanguage::Other,
    ];
    let cases = [
        ('\u{00B0}', [EastAsian, EastAsian, EastAsian]),
        ('\u{00D7}', [EastAsian, EastAsian, EastAsian]),
        ('\u{00E9}', [EastAsian, Other, Other]),
        ('\u{00FC}', [EastAsian, Other, Other]),
        ('\u{1EA1}', [EastAsian, Other, Other]),
        ('\u{0101}', [EastAsian, EastAsian, Other]),
        ('\u{01CE}', [EastAsian, EastAsian, Other]),
        ('\u{0251}', [EastAsian, EastAsian, Other]),
        ('\u{00A9}', [Other, Other, Other]),
        ('\u{00F1}', [Other, Other, Other]),
        ('\u{00E4}', [Other, Other, Other]),
        ('\u{1F00}', [Other, Other, Other]),
        ('\u{00A7}', [EastAsian, EastAsian, EastAsian]),
        ('\u{03B1}', [EastAsian, EastAsian, EastAsian]),
        ('\u{4E00}', [EastAsian, EastAsian, EastAsian]),
        ('k', [Other, Other, Other]),
        (' ', [Open, Open, Open]),
    ];
    for (ch, sides) in cases {
        for (language, side) in [chinese, set, other].into_iter().zip(sides) {
            let hint = Some(HintedLatin::ByLanguage(language));
            assert_eq!(
                font_side(ch, false, hint, (false, false), |_| true),
                side,
                "{ch:?} {language:?}"
            );
        }
    }
    // The face of the side has no glyph: the character stays open, and the question names
    // the side whose face is asked.
    let hint = Some(HintedLatin::ByLanguage(chinese));
    let mut asked = None;
    let side = font_side('\u{00E9}', false, hint, (false, false), |side| {
        asked = Some(side);
        false
    });
    assert_eq!((side, asked), (Open, Some(EastAsian)));
    // A character that the hint does not read never asks for a face.
    let side = font_side('\u{00A7}', false, hint, (false, false), |_| false);
    assert_eq!(side, EastAsian);
}

/// A run's East Asian language decides Chinese for either Chinese script, and the character set
/// of its East Asian font decides only when the language is not Chinese.
#[test]
fn reads_the_hint_language_of_a_run() {
    use super::script::HintLanguage;
    use crate::props::EastAsianScript;
    use crate::styles::EastAsianCharset;
    let cases = [
        (
            Some(EastAsianScript::Simplified),
            None,
            HintLanguage::Chinese,
        ),
        (
            Some(EastAsianScript::Traditional),
            Some(EastAsianCharset::ShiftJis),
            HintLanguage::Chinese,
        ),
        (
            Some(EastAsianScript::Japanese),
            Some(EastAsianCharset::Gb2312),
            HintLanguage::ChineseSet,
        ),
        (None, Some(EastAsianCharset::Big5), HintLanguage::ChineseSet),
        (None, Some(EastAsianCharset::ShiftJis), HintLanguage::Other),
        (Some(EastAsianScript::Korean), None, HintLanguage::Other),
        (None, None, HintLanguage::Other),
    ];
    for (script, charset, language) in cases {
        assert_eq!(
            HintLanguage::of(script, charset),
            language,
            "{script:?} {charset:?}"
        );
    }
}

/// In a Chinese run with the hint, a letter between ideographs takes the East Asian side where
/// the run's East Asian face has its glyph, and stays open where that face lacks it even when
/// the face that draws the letter has it; in a Japanese run the letter takes the other side by
/// the face that draws it. A target that leaves such letters open keeps them open.
#[test]
fn asks_the_face_of_the_side_for_a_hinted_letter() {
    use super::FontSide::{EastAsian, Open, Other};
    use crate::props::{EastAsianScript, FontRef};
    use crate::quirks::HintedFontSide;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let run = |script| RunProps {
        font_ascii: Some(FontRef::Name("Latin".into())),
        font_hansi: Some(FontRef::Name("Latin".into())),
        font_east_asia: Some(Box::new(FontRef::Name("East".into()))),
        east_asian_hint: Some(true),
        east_asian_language: Some(crate::props::EastAsianLanguage::Script(script)),
        ..RunProps::default()
    };
    let sides = |fonts: &Lacking, script, variant| {
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(variant));
        let mut shaper = super::Shaper::new(fonts, &theme, &table, &settings);
        let mut glyphs = Vec::new();
        shaper.measure(&run(script), "\u{4E00}\u{00E9}\u{4E8C}", &mut glyphs);
        glyphs.iter().map(|g| g.side).collect::<Vec<_>>()
    };
    let (chinese, japanese) = (EastAsianScript::Simplified, EastAsianScript::Japanese);
    let by_language = HintedFontSide::ByLanguage;
    let full = Lacking(&[("East", &[]), ("Latin", &[])]);
    assert_eq!(
        sides(&full, chinese, by_language),
        [EastAsian, EastAsian, EastAsian]
    );
    assert_eq!(
        sides(&full, japanese, by_language),
        [EastAsian, Other, EastAsian]
    );
    let lacking = Lacking(&[("East", &['\u{00E9}']), ("Latin", &[])]);
    assert_eq!(
        sides(&lacking, chinese, by_language),
        [EastAsian, Open, EastAsian]
    );
    assert_eq!(
        sides(&lacking, japanese, by_language),
        [EastAsian, Other, EastAsian]
    );
    let latin_lacking = Lacking(&[("Latin", &['\u{00E9}']), ("East", &[])]);
    assert_eq!(
        sides(&latin_lacking, japanese, by_language),
        [EastAsian, Open, EastAsian]
    );
    assert_eq!(
        sides(&full, chinese, HintedFontSide::Open),
        [EastAsian, Open, EastAsian]
    );
}

/// [`Joining`] with a second kerning table: the face's kerning source kerns every pair by -20
/// units and its `kern` table by -50.
struct TwoTables;

impl crate::Fonts for TwoTables {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn kerning(
        &self,
        _font: f_office_fonts::FontId,
        _left: u32,
        _right: u32,
        table: crate::KerningTable,
    ) -> i32 {
        match table {
            crate::KerningTable::FaceSource | crate::KerningTable::KernFeature => -20,
            crate::KerningTable::KernTable => -50,
        }
    }
}

/// A minimal glyph for `kerning_units` tests with character `ch`, glyph ID `id`, and font side `side`.
fn kern_test_glyph(ch: char, id: u32, side: super::FontSide) -> super::Glyph {
    super::Glyph {
        face: super::FaceIndex::nth(0),
        ch,
        id,
        advance: Length::ZERO,
        offset: (Length::ZERO, Length::ZERO),
        spacing: Length::ZERO,
        run_spacing: Length::ZERO,
        kerning: Length::ZERO,
        auto_space: Length::ZERO,
        trailing_auto_space: Length::ZERO,
        ea_space_shrink: Length::ZERO,
        grid_pitch: Length::ZERO,
        counted: Length::ZERO,
        fit_difference: Length::ZERO,
        fit_rounding: 0,
        fit_face: None,
        written: None,
        part: false,
        label: false,
        space: SpaceKind::Free,
        starts_run: false,
        no_break_space_width: super::face::NoBreakSpaceWidth::PlainSpace,
        left_out_before: super::LeftOutBefore::Nothing,
        direction: super::RunDirection::LeftToRight,
        side,
        place: super::TextPlace::default(),
        sizing: super::LineSizing::ByFace,
        punctuation_half: super::PunctuationHalf::Open,
        east_asian_language: None,
        unit_mirror: None,
        trailing_italic: super::face::TrailingItalic::Pending,
        math_italic: Length::ZERO,
        run_border: None,
        fit_text: None,
        phonetic_guide: crate::text::PhoneticGuide::Outside,
        shaped_break: super::ShapedBreak::None,
        gap_island: super::face::GapIsland::None,
        distributed_sides: super::face::DistributedSides::Open,
        symbol_source: None,
        unsticky_ea_face: None,
        source: super::GlyphSource::Text,
    }
}

#[test]
fn kerns_by_the_kern_table_before_mode_15_where_the_target_does() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::quirks::KerningTableRead::{FaceSource, KernTableBeforeMode};
    let units = |read, value, open_type| {
        let theme = crate::styles::Theme::default();
        let table = crate::styles::FontTable::default();
        let rules = ModeRules::of(CompatibilityMode::read(value));
        let settings = super::ShaperSettings {
            mode_rules: rules.with_open_type_features(open_type),
            ..super::ShaperSettings::base_with(|p| p.with_variant(read))
        };
        let shaper = super::Shaper::new(&TwoTables, &theme, &table, &settings);
        let metrics = crate::FaceMetrics::default();
        let face = plain_face(metrics, Length::from_units(1000), LineHeight::TakesHheaLine);
        let left = kern_test_glyph('A', 1, super::FontSide::Other);
        let right = kern_test_glyph('V', 2, super::FontSide::Other);
        shaper.kerning_units((&face, &face), &left, &right, (true, true))
    };
    // Before mode 15, the target that reads the `kern` table there takes its value in a
    // document without the OpenType features setting, and the face's kerning source with it;
    // from mode 15 on, both take the face's kerning source.
    let cases = [
        (None, false, -50),
        (Some(12), false, -50),
        (Some(14), false, -50),
        (Some(14), true, -20),
        (None, true, -20),
        (Some(15), false, -20),
        (Some(16), true, -20),
    ];
    for (value, open_type, kerning) in cases {
        assert_eq!(units(KernTableBeforeMode, value, open_type), kerning);
        assert_eq!(units(FaceSource, value, open_type), -20);
    }
}

#[test]
fn open_type_features_suppress_legacy_kern_fallback_in_open_type_regimes() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::quirks::KerningTableRead::{FaceSource, KernTableBeforeMode};
    // `TwoTables` defaults `kerning_source` to `KerningSource::KernTable` (legacy-kern face).
    let units = |read, mode, open_type, ligatures| {
        let theme = crate::styles::Theme::default();
        let table = crate::styles::FontTable::default();
        let rules = ModeRules::of(CompatibilityMode::read(mode));
        let settings = super::ShaperSettings {
            mode_rules: rules.with_open_type_features(open_type),
            ..super::ShaperSettings::base_with(|p| p.with_variant(read))
        };
        let shaper = super::Shaper::new(&TwoTables, &theme, &table, &settings);
        let mut face = plain_face(
            crate::FaceMetrics::default(),
            Length::from_units(1000),
            LineHeight::TakesHheaLine,
        );
        face.ligatures = ligatures;
        let left = kern_test_glyph('A', 1, super::FontSide::Other);
        let right = kern_test_glyph('V', 2, super::FontSide::Other);
        shaper.kerning_units((&face, &face), &left, &right, (true, true))
    };
    // In Mode 15 or Mode 14 + enableOpenTypeFeatures, active OpenType features suppress legacy
    // `kern`-table fallback under `KernTableBeforeMode`, while Mode 14 without it keeps kerning.
    assert_eq!(units(KernTableBeforeMode, Some(15), false, false), -20);
    assert_eq!(units(KernTableBeforeMode, Some(15), false, true), 0);
    assert_eq!(units(KernTableBeforeMode, Some(14), true, false), -20);
    assert_eq!(units(KernTableBeforeMode, Some(14), true, true), 0);
    assert_eq!(units(KernTableBeforeMode, Some(14), false, true), -50);
    assert_eq!(units(FaceSource, Some(15), false, true), -20);
}

#[test]
fn east_asian_full_width_and_side_boundary_kerning_rules() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::quirks::KerningTableRead::{FaceSource, KernTableBeforeMode};

    /// A GPOS-kerned East Asian font (`upem = 2048`): glyph 10 is full-width (`2048`), glyph 11 is
    /// proportional (`1600`), and every pair kerns by `-100`.
    struct EastAsianGpos;
    impl crate::Fonts for EastAsianGpos {
        fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
            Joining.face(family, bold, italic)
        }
        fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            Joining.glyph(font, ch)
        }
        fn advance(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
            Some(if glyph == 10 { 2048 } else { 1600 })
        }
        fn kerning(
            &self,
            _font: f_office_fonts::FontId,
            _left: u32,
            _right: u32,
            _table: crate::KerningTable,
        ) -> i32 {
            -100
        }
        fn kerning_source(&self, _font: f_office_fonts::FontId) -> f_office_fonts::KerningSource {
            f_office_fonts::KerningSource::Gpos
        }
    }

    let units = |read, mode, open_type, ligatures, left, right| {
        let theme = crate::styles::Theme::default();
        let table = crate::styles::FontTable::default();
        let rules = ModeRules::of(CompatibilityMode::read(mode));
        let settings = super::ShaperSettings {
            mode_rules: rules.with_open_type_features(open_type),
            ..super::ShaperSettings::base_with(|p| p.with_variant(read))
        };
        let shaper = super::Shaper::new(&EastAsianGpos, &theme, &table, &settings);
        let metrics = crate::FaceMetrics {
            units_per_em: 2048,
            ..crate::FaceMetrics::default()
        };
        let mut face = plain_face(metrics, Length::from_units(1000), LineHeight::TakesHheaLine);
        face.ligatures = ligatures;
        shaper.kerning_units((&face, &face), &left, &right, (true, true))
    };

    let full_ea = kern_test_glyph('す', 10, super::FontSide::EastAsian);
    let stop_ea = kern_test_glyph('。', 10, super::FontSide::EastAsian);
    let prop_ea = kern_test_glyph('が', 11, super::FontSide::EastAsian);
    let lat = kern_test_glyph('A', 11, super::FontSide::Other);
    let quote_ea = kern_test_glyph('”', 11, super::FontSide::EastAsian);
    let quote_lat = kern_test_glyph('”', 11, super::FontSide::Other);
    let space_open = kern_test_glyph(' ', 11, super::FontSide::Open);

    let cases = [
        // Full-width East Asian skips OpenType pair kerning without ligatures in modes 15 and
        // 14+OT, but kerns when `w14:ligatures` is enabled or under `FaceSource`.
        (KernTableBeforeMode, Some(15), false, full_ea, stop_ea, 0),
        (KernTableBeforeMode, Some(14), false, full_ea, stop_ea, 0),
        (KernTableBeforeMode, Some(15), true, full_ea, stop_ea, -100),
        (FaceSource, Some(15), false, full_ea, stop_ea, -100),
        // Proportional East Asian (like Yu Gothic UI) kerns without ligatures, even before a
        // full-width right glyph (e.g. `が，`).
        (KernTableBeforeMode, Some(15), false, prop_ea, stop_ea, -100),
        (KernTableBeforeMode, Some(15), false, prop_ea, prop_ea, -100),
        // Crossing the East Asian font-side boundary suppresses OpenType pair kerning, whereas
        // non-East-Asian pairs (`Other`+`Other`, `Other`+`Open`) continue to kern.
        (KernTableBeforeMode, Some(15), false, lat, quote_ea, 0),
        (KernTableBeforeMode, Some(15), false, quote_ea, lat, 0),
        (KernTableBeforeMode, Some(15), false, lat, quote_lat, -100),
        (KernTableBeforeMode, Some(15), false, lat, space_open, -100),
    ];
    for (read, mode, lig, left, right, expected) in cases {
        assert_eq!(units(read, mode, true, lig, left, right), expected);
    }
}

/// A 1000-upem font where every pair kerns by `-100` in both `kern` and `GPOS`.
struct SmallCapsKern;

impl crate::Fonts for SmallCapsKern {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn kerning(
        &self,
        _font: f_office_fonts::FontId,
        _left: u32,
        _right: u32,
        _table: crate::KerningTable,
    ) -> i32 {
        -100
    }
}

#[test]
fn kerns_small_caps_across_size_boundaries_in_legacy_regime_only() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::quirks::KerningTableRead::{FaceSource, KernTableBeforeMode};

    let kerns = |read, mode, open_type| {
        let (theme, table) = (
            crate::styles::Theme::default(),
            crate::styles::FontTable::default(),
        );
        let rules = ModeRules::of(CompatibilityMode::read(mode)).with_open_type_features(open_type);
        let settings = super::ShaperSettings {
            mode_rules: rules,
            ..super::ShaperSettings::base_with(|p| p.with_variant(read))
        };
        let mut shaper = super::Shaper::new(&SmallCapsKern, &theme, &table, &settings);
        let props = RunProps {
            font_ascii: Some(crate::props::FontRef::Name("Any".into())),
            size: Some(40),
            small_caps: Some(true),
            kern: Some(2),
            ..RunProps::default()
        };
        let mut glyphs = Vec::new();
        shaper.measure(&props, "Av.", &mut glyphs);
        glyphs.iter().map(|g| g.kerning.units()).collect::<Vec<_>>()
    };

    // `-100/1000` scales by the left glyph's drawn size: 20 pt (`-50_800`) on `A -> v`,
    // and 16 pt (`-40_640`) on `v -> .`.
    let legacy = [-50_800, -40_640, 0];
    let none = [0, 0, 0];
    let cases = [
        (KernTableBeforeMode, None, false, legacy),
        (KernTableBeforeMode, Some(12), false, legacy),
        (KernTableBeforeMode, Some(14), false, legacy),
        (KernTableBeforeMode, Some(14), true, none),
        (KernTableBeforeMode, Some(15), false, none),
        (FaceSource, Some(12), false, none),
    ];
    for (read, mode, open_type, expected) in cases {
        assert_eq!(kerns(read, mode, open_type), expected);
    }
}

#[test]
fn kerns_across_runs_by_nominal_size_and_rise_in_legacy_regime() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::props::VerticalAlign;
    use crate::quirks::KerningTableRead::KernTableBeforeMode;

    let across = |mode, left_props: &RunProps, left_text, right_props: &RunProps, right_text| {
        let (theme, table) = (
            crate::styles::Theme::default(),
            crate::styles::FontTable::default(),
        );
        let rules = ModeRules::of(CompatibilityMode::read(mode));
        let settings = super::ShaperSettings {
            mode_rules: rules,
            ..super::ShaperSettings::base_with(|p| p.with_variant(KernTableBeforeMode))
        };
        let mut shaper = super::Shaper::new(&SmallCapsKern, &theme, &table, &settings);
        let (mut left, mut right) = (Vec::new(), Vec::new());
        shaper.measure(left_props, left_text, &mut left);
        shaper.measure(right_props, right_text, &mut right);
        if let (Some(l), Some(r)) = (left.last_mut(), right.first_mut()) {
            shaper.kern_across(
                l,
                r,
                Some((
                    super::KernRun::of(left_props),
                    super::KernRun::of(right_props),
                )),
            );
            l.kerning.units()
        } else {
            0
        }
    };

    let base = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        size: Some(40),
        kern: Some(2),
        ..RunProps::default()
    };
    let sc20 = RunProps {
        small_caps: Some(true),
        ..base.clone()
    };
    let sc20_raised = RunProps {
        position: Length::from_points(2),
        ..sc20.clone()
    };
    let sup20 = RunProps {
        vertical: Some(VerticalAlign::Superscript),
        ..base.clone()
    };
    let plain16 = RunProps {
        size: Some(32),
        ..base.clone()
    };

    // Legacy mode 14: normal 20pt + smallCaps 20pt and color-split smallCaps 20pt kern at the
    // left glyph's drawn size; superscript, raised w:position, and equal-drawn-size 16pt with
    // mismatched nominal size (20pt vs 16pt) do not.
    assert_eq!(across(Some(14), &base, "A", &sc20, "v"), -50_800);
    assert_eq!(across(Some(14), &sc20, "y", &sc20, "."), -40_640);
    assert_eq!(across(Some(14), &base, "A", &sup20, "V"), 0);
    assert_eq!(across(Some(14), &sc20, "A", &sc20_raised, "v"), 0);
    assert_eq!(across(Some(14), &sc20, "y", &plain16, "."), 0);
    // Mode 15 matches by drawn size instead.
    assert_eq!(across(Some(15), &base, "A", &sc20, "v"), 0);
    assert_eq!(across(Some(15), &sc20, "y", &plain16, "."), -40_640);
}

/// Two families of four faces each, as the fonts of [`Joining`] with an index of their own:
/// font `4 * family + 2 * italic + bold`. The upright faces hold Hebrew and Arabic letters;
/// the italic faces of "Serif" hold Hebrew letters but no Arabic letter, and those of "Sans"
/// hold neither.
struct Styled;

impl Styled {
    const FAMILIES: [&'static str; 2] = ["Serif", "Sans"];
}

impl crate::Fonts for Styled {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        let index = Self::FAMILIES.iter().position(|name| family.is(name))?;
        let index = u32::try_from(4 * index).ok()? + 2 * u32::from(italic) + u32::from(bold);
        let font = f_office_fonts::FontId::from_index(index);
        Joining
            .face(family, false, false)
            .map(|chosen| crate::ChosenFace { font, ..chosen })
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        let (sans, italic) = (font.index() >= 4, font.index() % 4 >= 2);
        let missing = match ch {
            '\u{590}'..='\u{5FF}' => italic && sans,
            '\u{600}'..='\u{6FF}' => italic,
            _ => false,
        };
        (!missing).then(|| u32::from(ch))
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn family_name(&self, font: f_office_fonts::FontId) -> Option<String> {
        let index = usize::try_from(font.index() / 4).ok()?;
        Self::FAMILIES.get(index).map(|name| (*name).to_owned())
    }
}

#[test]
fn an_italic_complex_run_takes_the_upright_face_where_its_italic_face_lacks_the_language_script() {
    use crate::props::{BidiScript, FontRef};
    use crate::quirks::ComplexItalicFace::{Italic, UprightForLanguage};
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let font = |family: &str, bold: bool, language: Option<BidiScript>, quirk| {
        let props = RunProps {
            font_cs: Some(Box::new(FontRef::Name(family.into()))),
            bold_cs: Some(bold),
            italic_cs: Some(true),
            bidi_script: language,
            ..RunProps::default()
        };
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(quirk));
        let mut shaper = super::Shaper::new(&Styled, &theme, &table, &settings);
        let face = shaper.complex_face(&props).unwrap();
        let face = shaper.faces[face.0];
        // Only the upright face of an italic run stands in for the italic face.
        let upright = face.font.index() % 4 < 2;
        assert_eq!(face.standing.synthetic_italic, upright, "{family} {bold}");
        face.font.index()
    };
    // The italic faces of "Serif" lack Arabic letters, the script of a run without a bidi
    // language: the upright face of the same weight.
    assert_eq!(font("Serif", false, None, UprightForLanguage), 0);
    assert_eq!(font("Serif", true, None, UprightForLanguage), 1);
    assert_eq!(
        font("Serif", false, Some(BidiScript::Other), UprightForLanguage),
        0
    );
    // They hold the Hebrew letters of a run whose bidi language is Hebrew.
    assert_eq!(
        font("Serif", false, Some(BidiScript::Hebrew), UprightForLanguage),
        2
    );
    // The italic faces of "Sans" hold no letter of a complex script, and stay.
    assert_eq!(font("Sans", false, None, UprightForLanguage), 6);
    // Under the other variant, every italic run keeps its italic face.
    assert_eq!(font("Serif", true, None, Italic), 3);
}

/// Fonts whose families have no italic face: an italic run takes the upright face, which
/// stands in for the italic one.
struct UprightOnly;

impl crate::Fonts for UprightOnly {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining
            .face(family, bold, italic)
            .map(|chosen| crate::ChosenFace {
                synthetic_italic: italic,
                ..chosen
            })
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }
}

#[test]
fn text_of_an_equation_asks_for_the_upright_face() {
    use crate::props::FontRef;
    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let synthetic = |math: Option<bool>| {
        let props = RunProps {
            font_ascii: Some(FontRef::Name("Cambria Math".into())),
            italic: Some(true),
            math,
            ..RunProps::default()
        };
        let mut shaper =
            super::Shaper::new(&UprightOnly, &theme, &table, &super::ShaperSettings::base());
        let face = shaper.face(&props, true).unwrap();
        shaper.faces[face.0].standing.synthetic_italic
    };
    // An italic run of a family without an italic face is a synthetic italic, and text of an
    // equation with the same italic is not.
    assert!(synthetic(None));
    assert!(!synthetic(Some(true)));
}

#[test]
fn math_run_uses_own_non_cambria_font_for_supported_alphanumerics_only() {
    use crate::props::FontRef;
    struct MathAndCalibri;
    impl crate::Fonts for MathAndCalibri {
        fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
            let index = match (family.as_str(), bold, italic) {
                ("Cambria Math", false, false) => 1,
                ("Calibri", false, true) => 2,
                ("Calibri", false, false) => 3,
                _ => return None,
            };
            let id = f_office_fonts::FontId::from_index(index);
            let metrics = if index == 1 {
                crate::FaceMetrics {
                    units_per_em: 2048,
                    hhea_ascender: 1950,
                    hhea_descender: -450,
                    descent: 450,
                    line_top: 1950,
                    script_top: 1950,
                    ..crate::FaceMetrics::default()
                }
            } else {
                crate::FaceMetrics {
                    units_per_em: 2048,
                    hhea_ascender: 2100,
                    hhea_descender: -600,
                    descent: 600,
                    line_top: 2100,
                    script_top: 2100,
                    ..crate::FaceMetrics::default()
                }
            };
            Some(crate::ChosenFace {
                font: id,
                metrics,
                synthetic_bold: false,
                synthetic_italic: false,
                stands_in: false,
            })
        }

        fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            if font.index() == 1 {
                return Some(u32::from(ch));
            }
            // Calibri has BMP digits and '+' but not Mathematical Italic '𝑥' (U+1D465).
            (ch.is_ascii_digit() || ch == '+').then_some(u32::from(ch))
        }

        fn advance(&self, _font: f_office_fonts::FontId, _glyph: u32) -> Option<u16> {
            Some(1000)
        }
    }

    let theme = crate::styles::Theme::default();
    let table = crate::styles::FontTable::default();
    let props = RunProps {
        font_ascii: Some(FontRef::Name("Calibri".into())),
        font_hansi: Some(FontRef::Name("Calibri".into())),
        italic: Some(true),
        math: Some(true),
        size: Some(32),
        ..RunProps::default()
    };
    let mut shaper = super::Shaper::new(
        &MathAndCalibri,
        &theme,
        &table,
        &super::ShaperSettings::base(),
    );
    let mut glyphs = Vec::new();
    shaper.measure(&props, "\u{1D465}1+", &mut glyphs);
    assert_eq!(glyphs.len(), 3);
    // '𝑥' (missing from Calibri) -> Cambria Math; '1' (alphanumeric in Calibri) -> Calibri-Italic;
    // '+' (operator, even though Calibri has it) -> Cambria Math.
    assert_eq!(shaper.faces[glyphs[0].face.0].font.index(), 1);
    assert_eq!(shaper.faces[glyphs[1].face.0].font.index(), 2);
    assert_eq!(shaper.faces[glyphs[2].face.0].font.index(), 1);
    // Non-Cambria math face keeps Cambria Math's line metrics.
    assert_eq!(shaper.faces[glyphs[1].face.0].metrics.line_top, 1950);
    assert_eq!(shaper.faces[glyphs[1].face.0].metrics.descent, 450);
}

/// [`Only`] fonts that know their family names, in which the first font has no Devanagari
/// glyphs.
struct NamedWithoutDevanagari(&'static [&'static str]);

impl crate::Fonts for NamedWithoutDevanagari {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Only(self.0).face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        if font.index() == 0 && ('\u{0900}'..='\u{097F}').contains(&ch) {
            return None;
        }
        Only(self.0).glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Only(self.0).advance(font, glyph)
    }

    fn family_name(&self, font: f_office_fonts::FontId) -> Option<String> {
        let index = usize::try_from(font.index()).ok()?;
        self.0.get(index).map(|name| (*name).to_owned())
    }
}

#[test]
fn draws_a_devanagari_digit_of_a_label_that_its_font_lacks_with_mangal() {
    use crate::props::FontRef;
    use crate::quirks::SubstituteFaces;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let fonts = NamedWithoutDevanagari(&["Tahoma", "Nirmala UI", "Mangal"]);
    let tahoma = Some(FontRef::Name("Tahoma".into()));
    let props = RunProps {
        font_ascii: tahoma.clone(),
        font_hansi: tahoma.clone(),
        font_cs: tahoma.map(Box::new),
        ..RunProps::default()
    };
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(SubstituteFaces::ByBlock));
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let mut drawn = |label: bool| {
        let mut glyphs = Vec::new();
        if label {
            shaper.measure_label(&props, "\u{0967}.", &mut glyphs);
        } else {
            shaper.measure(&props, "\u{0967}.", &mut glyphs);
        }
        glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect::<Vec<_>>()
    };
    // Body text takes the row of the table, and a label Mangal.
    assert_eq!(drawn(false), [1, 0]);
    assert_eq!(drawn(true), [2, 0]);
}

/// [`Only`] fonts that know their family names, in which the first font has no Thai, Lao,
/// Khmer or Myanmar glyphs and the second no Myanmar glyphs.
struct NamedWithoutSoutheastAsian(&'static [&'static str]);

impl crate::Fonts for NamedWithoutSoutheastAsian {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Only(self.0).face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        let myanmar = ('\u{1000}'..='\u{109F}').contains(&ch);
        let others =
            ('\u{0E00}'..='\u{0EFF}').contains(&ch) || ('\u{1780}'..='\u{17FF}').contains(&ch);
        match font.index() {
            0 if myanmar || others => None,
            1 if myanmar => None,
            _ => Only(self.0).glyph(font, ch),
        }
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Only(self.0).advance(font, glyph)
    }

    fn family_name(&self, font: f_office_fonts::FontId) -> Option<String> {
        let index = usize::try_from(font.index()).ok()?;
        self.0.get(index).map(|name| (*name).to_owned())
    }
}

#[test]
fn draws_thai_lao_khmer_and_myanmar_letters_that_the_face_lacks_in_their_own_face() {
    use crate::props::FontRef;
    use crate::quirks::SubstituteFaces;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let fonts = NamedWithoutSoutheastAsian(&["Calibri Light", "Leelawadee UI", "Myanmar Text"]);
    let named = Some(FontRef::Name("Calibri Light".into()));
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(SubstituteFaces::ByBlock));
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    // Plain, bold, and with every character in the complex script slot (`w:cs`).
    for (bold, complex) in [(false, false), (true, false), (false, true), (true, true)] {
        let props = RunProps {
            font_ascii: named.clone(),
            font_hansi: named.clone(),
            font_cs: named.clone().map(Box::new),
            bold: Some(bold),
            bold_cs: Some(bold),
            complex: Some(complex),
            ..RunProps::default()
        };
        let mut glyphs = Vec::new();
        shaper.measure(&props, "a\u{0E01}\u{0E81}\u{1780}\u{1000}a", &mut glyphs);
        let drawn: Vec<_> = glyphs
            .iter()
            .map(|g| shaper.faces[g.face.0].font.index())
            .collect();
        assert_eq!(drawn, [0, 1, 1, 1, 2, 0], "bold {bold}, complex {complex}");
    }
}

/// [`Only`] fonts that know their family names, in which the first font has no en or em space.
struct NamedWithoutFixedSpaces(&'static [&'static str]);

impl crate::Fonts for NamedWithoutFixedSpaces {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Only(self.0).face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        if font.index() == 0 && matches!(ch, '\u{2002}' | '\u{2003}') {
            return None;
        }
        Only(self.0).glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Only(self.0).advance(font, glyph)
    }

    fn family_name(&self, font: f_office_fonts::FontId) -> Option<String> {
        let index = usize::try_from(font.index()).ok()?;
        self.0.get(index).map(|name| (*name).to_owned())
    }
}

#[test]
fn keeps_an_en_space_in_its_own_face_in_a_text_form_field() {
    use super::LineSizing;
    use crate::props::FontRef;
    use crate::quirks::SubstituteFaces;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let fonts = NamedWithoutFixedSpaces(&[
        "Arial Narrow",
        "Arial",
        "Times New Roman",
        "Courier New",
        "Cambria Math",
    ]);
    let narrow = Some(FontRef::Name("Arial Narrow".into()));
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(SubstituteFaces::ByBlock));
    let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let mut drawn = |form_text: Option<bool>| {
        let props = RunProps {
            font_ascii: narrow.clone(),
            font_hansi: narrow.clone(),
            form_text,
            ..RunProps::default()
        };
        let mut glyphs = Vec::new();
        shaper.measure(&props, "\u{2002}", &mut glyphs);
        let glyph = glyphs.first().unwrap();
        (shaper.faces[glyph.face.0].font.index(), glyph.sizing)
    };
    // Elsewhere a substitute face draws the space, which sizes no line; in the result of a
    // text form field the space stays in its own face, which lacks it.
    let (font, sizing) = drawn(None);
    assert_ne!(font, 0);
    assert_eq!(sizing, LineSizing::Nothing);
    assert_eq!(drawn(Some(true)), (0, LineSizing::ByFace));
}

/// [`Joining`] fonts, with an em of 1,000 units, a win top of 800 and a descent of 200, whose
/// `VDMX` table lists only 13 pixels per em.
struct Vdmx13;

impl crate::Fonts for Vdmx13 {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Joining.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Joining.advance(font, glyph)
    }

    fn device_heights(&self, _font: f_office_fonts::FontId, pels: u16) -> Option<(i16, i16)> {
        (pels == 13).then_some((12, -4))
    }
}

#[test]
fn gives_whole_pixel_heights_from_the_vdmx_table_or_else_rounded_from_the_win_heights() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut shaper = super::Shaper::new(&Vdmx13, &theme, &table, &super::ShaperSettings::base());
    let face = shaper.face(&RunProps::default(), true).unwrap();
    assert_eq!(shaper.whole_pixel_heights(face, 13), Some((12, 4)));
    // 800 and 200 units of 1,000 at 14 pixels: 11.2 and 2.8 pixels.
    assert_eq!(shaper.whole_pixel_heights(face, 14), Some((11, 3)));
}

#[test]
fn the_exact_edge_check_cuts_each_advance_to_whole_parts_of_a_point() {
    let size = Length::from_points(11).unwrap().units();
    let point = Length::UNITS_PER_POINT;
    let exact =
        super::ShaperSettings::base_with(|p| p.with_variant(crate::quirks::GlyphEdgeCheck::Exact));
    // 556 units of a face of 1,000 units per em at 11 pt are 25,051.136 4,096ths of a point.
    assert_eq!(
        exact.counted_advance((556 * size, 1_000)),
        (25_051 * point, 4_096)
    );
    // 1,139 units of a face of 2,048 units per em at 11 pt are 25,058 of them exactly.
    let whole = exact.counted_advance((1_139 * size, 2_048));
    assert_eq!(whole, (25_058 * point, 4_096));
    assert_eq!(whole.0 * 2_048, 1_139 * size * whole.1);
    let tied = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::GlyphEdgeCheck::RoundedWithTie)
    });
    assert_eq!(
        tied.counted_advance((556 * size, 1_000)),
        (556 * size, 1_000)
    );
}

#[test]
fn the_line_fit_in_whole_parts_counts_each_own_advance_cut_down() {
    let size = Length::from_points(11).unwrap().units();
    let point = Length::UNITS_PER_POINT;
    let parts = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::LineFitUnit::Whole4096ths)
    });
    // 556 units of a face of 1,000 units per em at 11 pt are 25,051.136 4,096ths of a point,
    // and 155,346.4 half-EMUs, which the glyph keeps as 155,346: the fit counts 25,051 parts.
    let own = (556 * size, 1_000);
    let kept = f_office_units::div_round(own.0, own.1);
    assert_eq!(kept, 155_346);
    assert_eq!(
        parts.fit_rounding(|| Some((own, kept))),
        25_051 * point - kept * 4_096
    );
    // 1,139 units of a face of 2,048 units per em at 11 pt are 25,058 parts exactly; the fit
    // counts what the half-EMUs took from them.
    let whole = (1_139 * size, 2_048);
    let kept = f_office_units::div_round(whole.0, whole.1);
    assert_eq!(
        parts.fit_rounding(|| Some((whole, kept))),
        25_058 * point - kept * 4_096
    );
    // A glyph without an advance of its font counts nothing, nor does a fit in half-EMUs.
    assert_eq!(parts.fit_rounding(|| None), 0);
    let half_emus =
        super::ShaperSettings::base_with(|p| p.with_variant(crate::quirks::LineFitUnit::HalfEmus));
    assert_eq!(half_emus.fit_rounding(|| Some((own, 155_346))), 0);
}

/// The fonts of [`Joining`] whose en space is 500 units wide and its en dash 498, whose em space
/// is 1,000 and its em dash 900, and whose no-break space is 480 and its plain space 440; every
/// other glyph is 100.
struct Dashes;

impl crate::Fonts for Dashes {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining.face(family, bold, italic)
    }

    fn glyph(&self, _font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Some(u32::from(ch))
    }

    fn advance(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Some(match char::from_u32(glyph) {
            Some(' ') => 440,
            Some('\u{00A0}') => 480,
            Some('\u{2002}') => 500,
            Some('\u{2013}') => 498,
            Some('\u{2003}') => 1_000,
            Some('\u{2014}') => 900,
            _ => 100,
        })
    }
}

#[test]
fn lays_out_en_and_em_spaces_with_their_dashes_widths_where_the_target_does() {
    use crate::quirks::FixedSpaceWidths;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let measured = |widths: FixedSpaceWidths| {
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(widths));
        let mut shaper = super::Shaper::new(&Dashes, &theme, &table, &settings);
        let mut glyphs = Vec::new();
        shaper.measure(
            &RunProps::default(),
            "\u{2002}\u{2013}\u{2003}\u{2014}",
            &mut glyphs,
        );
        glyphs
            .iter()
            .map(|g| (g.advance, g.kerning))
            .collect::<Vec<_>>()
    };
    let own = measured(FixedSpaceWidths::OwnGlyphs);
    let dashes = measured(FixedSpaceWidths::DashWidths);
    assert_ne!(own[0].0, own[1].0);
    assert_ne!(own[2].0, own[3].0);
    // Each space takes its dash's advance as its own width, with no kerning.
    assert_eq!(dashes[0], dashes[1]);
    assert_eq!(dashes[2], dashes[3]);
    assert_eq!(dashes[0].1, Length::ZERO);
    assert_eq!(&dashes[1..2], &own[1..2]);
}

/// The fonts of [`Joining`] without the en space, the thin space or the letter `b`, and with a
/// plain space when `space` is set; the missing glyph is 700 units wide, the space 440 and every
/// other glyph 100.
struct Gaps {
    space: bool,
}

impl crate::Fonts for Gaps {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
        Joining.face(family, bold, italic)
    }

    fn glyph(&self, _font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        match ch {
            '\u{2002}' | '\u{2009}' | 'b' => None,
            ' ' if !self.space => None,
            _ => Some(u32::from(ch)),
        }
    }

    fn advance(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Some(match glyph {
            0 => 700,
            32 => 440,
            _ => 100,
        })
    }
}

#[test]
fn draws_white_space_that_its_face_lacks_with_the_space_glyph_where_the_target_does() {
    use crate::quirks::MissingWhiteSpaceGlyph;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let drawn = |glyph: MissingWhiteSpaceGlyph, space: bool| {
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(glyph));
        let fonts = Gaps { space };
        let mut shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        let mut glyphs = Vec::new();
        shaper.measure(&RunProps::default(), "\u{2002}\u{2009}ba", &mut glyphs);
        glyphs
            .iter()
            .map(|g| (g.id, g.advance, shaper.drawn_id(g).0))
            .collect::<Vec<_>>()
    };
    let missing = drawn(MissingWhiteSpaceGlyph::MissingGlyph, true);
    let space = drawn(MissingWhiteSpaceGlyph::SpaceGlyph, true);
    // Both lay out the missing glyph with its widths.
    let laid_out =
        |glyphs: &[(u32, Length, u32)]| glyphs.iter().map(|g| (g.0, g.1)).collect::<Vec<_>>();
    assert_eq!(laid_out(&missing), laid_out(&space));
    assert_eq!(
        &missing.iter().map(|g| g.0).collect::<Vec<_>>(),
        &[0, 0, 0, 97]
    );
    // The page draws the face's missing glyph for each, or the space glyph for the white space.
    assert_eq!(
        &missing.iter().map(|g| g.2).collect::<Vec<_>>(),
        &[0, 0, 0, 97]
    );
    assert_eq!(
        &space.iter().map(|g| g.2).collect::<Vec<_>>(),
        &[32, 32, 0, 97]
    );
    // A face without a space glyph keeps its missing glyph.
    let spaceless = drawn(MissingWhiteSpaceGlyph::SpaceGlyph, false);
    assert_eq!(
        &spaceless.iter().map(|g| g.2).collect::<Vec<_>>(),
        &[0, 0, 0, 97]
    );
}

#[test]
fn keeps_neutrals_in_arabic_text_where_the_target_does() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::quirks::ArabicStretchNeutrals;
    let settings = |variant: ArabicStretchNeutrals, template: bool, mode: CompatibilityMode| {
        let mut settings = super::ShaperSettings::base_with(|p| p.with_variant(variant))
            .with_template_run_defaults(template);
        settings.mode_rules = ModeRules::of(mode);
        settings
    };
    // (character, complex script run, East Asian slot named)
    let cases = [
        (' ', false, false),
        (' ', false, true),
        (' ', true, true),
        ('.', false, true),
        ('/', false, false),
        ('\u{00A0}', false, false),
        ('\u{00A0}', true, false),
        ('\u{060C}', false, true),
    ];
    let kept = |settings: super::ShaperSettings| {
        cases
            .iter()
            .map(|&(ch, complex, named)| settings.keeps_arabic_neutral(ch, complex, Some(named)))
            .collect::<Vec<_>>()
    };
    let (mode_14, mode_15) = (CompatibilityMode::Mode14, CompatibilityMode::Mode15);
    // Every neutral stays under the earlier layout.
    let same_face = settings(ArabicStretchNeutrals::SameFace, true, mode_14);
    assert_eq!(kept(same_face), [true; 8]);
    // A space of a plain run leaves where its East Asian font is non-default; a no-break space
    // always leaves, and an Arabic comma and the neutrals of a complex script run stay.
    let named = [true, false, true, false, true, false, false, true];
    let unnamed = ArabicStretchNeutrals::UnnamedEastAsianSlot;
    assert_eq!(kept(settings(unnamed, false, mode_14)), named);
    assert_eq!(kept(settings(unnamed, true, mode_15)), named);
    // When no East Asian slot is named (`None`), template defaults below mode 15 leave neutrals.
    assert!(!settings(unnamed, true, mode_14).keeps_arabic_neutral(' ', false, None));
    assert!(settings(unnamed, false, mode_14).keeps_arabic_neutral(' ', false, None));
    assert!(settings(unnamed, true, mode_15).keeps_arabic_neutral(' ', false, None));
}

#[test]
fn puts_the_arabic_text_of_a_plain_run_on_the_complex_script_side() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::quirks::ArabicStretchNeutrals;
    use crate::text::FontSide::{ComplexScript, Open, Other};
    let settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(ArabicStretchNeutrals::UnnamedEastAsianSlot)
    });
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let sides = |settings: &super::ShaperSettings, props: &RunProps, text: &str| {
        let mut shaper = super::Shaper::new(&Shaping, &theme, &table, settings);
        let mut glyphs = Vec::new();
        shaper.measure(props, text, &mut glyphs);
        glyphs.iter().map(|g| g.side).collect::<Vec<_>>()
    };
    let named = RunProps {
        font_east_asia: Some(Box::new(crate::props::FontRef::Name("Joining".into()))),
        ..RunProps::default()
    };
    let times = RunProps {
        font_east_asia: Some(Box::new(crate::props::FontRef::Name(
            "Times New Roman".into(),
        ))),
        ..RunProps::default()
    };
    let split = vec![
        ComplexScript,
        ComplexScript,
        Other,
        ComplexScript,
        ComplexScript,
    ];
    let split_two = vec![
        ComplexScript,
        ComplexScript,
        Other,
        Other,
        ComplexScript,
        ComplexScript,
    ];
    let ar_lat = vec![ComplexScript, ComplexScript, Other, Other, Other];
    let lat_ar = vec![Other, Other, Other, ComplexScript, ComplexScript];
    let open = vec![Open; 5];
    let mut bare_mode14 = settings.with_template_run_defaults(true);
    bare_mode14.mode_rules = ModeRules::of(CompatibilityMode::Mode14);
    let right_to_left = RunProps {
        rtl: Some(true),
        ..named.clone()
    };
    let base = super::ShaperSettings::base();
    let default_props = RunProps::default();
    let cases: &[(&super::ShaperSettings, &RunProps, &str, &[super::FontSide])] = &[
        (&settings, &named, "بب بب", &split),
        (&settings, &named, "بب  بب", &split_two),
        (&settings, &named, "שש שש", &split),
        (&settings, &named, "بب ab", &ar_lat),
        (&settings, &named, "ab بب", &lat_ar),
        (&settings, &default_props, "بب بب", &open),
        (&settings, &default_props, "שש שש", &open),
        (&settings, &times, "بب بب", &open),
        (&settings, &times, "שש שש", &open),
        (&bare_mode14, &default_props, "بب بب", &split),
        (&bare_mode14, &times, "بب بب", &open),
        (&settings, &right_to_left, "بب بب", &open),
        (&base, &named, "بب بب", &open),
    ];
    for &(cfg, props, text, expected) in cases {
        assert_eq!(sides(cfg, props, text), expected, "{text:?}");
    }
}

#[test]
fn lays_out_no_break_space_with_plain_space_width_where_the_target_does() {
    use crate::quirks::FixedSpaceWidths;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let measured = |widths: FixedSpaceWidths| {
        let settings = super::ShaperSettings::base_with(|p| p.with_variant(widths));
        let mut shaper = super::Shaper::new(&Dashes, &theme, &table, &settings);
        let mut glyphs = Vec::new();
        shaper.measure(&RunProps::default(), "\u{00A0} ", &mut glyphs);
        glyphs
            .iter()
            .map(|g| (g.ch, g.advance, g.kerning))
            .collect::<Vec<_>>()
    };
    let own = measured(FixedSpaceWidths::OwnGlyphs);
    let dashes = measured(FixedSpaceWidths::DashWidths);
    assert_ne!(own[0].1, own[1].1);
    assert_eq!(dashes[0].0, '\u{00A0}');
    assert_eq!(dashes[0].1, dashes[1].1);
    assert_eq!(dashes[0].2, Length::ZERO);
}

#[test]
fn keeps_own_no_break_space_width_when_starting_a_run_under_east_asian_defaults() {
    use crate::quirks::FixedSpaceWidths;
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let settings =
        super::ShaperSettings::base_with(|p| p.with_variant(FixedSpaceWidths::DashWidths));
    let mut shaper = super::Shaper::new(&Dashes, &theme, &table, &settings);
    let mut glyphs = Vec::new();
    shaper.measure(&RunProps::default(), "\u{00A0} ", &mut glyphs);
    let (space_id, space_advance) = (glyphs[1].id, glyphs[1].advance);
    let nbsp_id = glyphs[0].id;

    // Only a standalone U+00A0 under East Asian run defaults keeps its own glyph id.
    for (ea_default, own_nbsp, expected_own) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        shaper.set_east_asian_default(ea_default);
        glyphs[0].no_break_space_width = if own_nbsp {
            super::face::NoBreakSpaceWidth::OwnGlyph
        } else {
            super::face::NoBreakSpaceWidth::PlainSpace
        };
        let expected_id = if expected_own { nbsp_id } else { space_id };
        assert_eq!(
            (
                shaper.keeps_own_no_break_space_width(&glyphs[0]),
                shaper.width_glyph(&glyphs[0]),
            ),
            (expected_own, expected_id)
        );
    }

    shaper.restore_own_space_width(&mut glyphs[0]);
    assert_eq!(
        (
            glyphs[0].advance != space_advance,
            shaper.own_advance(&glyphs[0]),
        ),
        (true, Some(glyphs[0].advance))
    );
}

#[test]
fn resolves_an_east_asian_theme_font_without_typeface_by_the_language_of_the_variant() {
    use crate::props::{EastAsianScript, FontRef};
    use crate::quirks::ThemeEastAsian;
    let theme = crate::styles::Theme {
        scripts: crate::styles::MinorMajor {
            minor: vec![
                ("Jpan".into(), "Jpan Face".into()),
                ("Hans".into(), "Hans Face".into()),
            ],
            major: Vec::new(),
        },
        ..crate::styles::Theme::default()
    };
    let table = crate::styles::FontTable::default();
    let fonts = Only(&["Latin"]);
    let family = |variant, settings_script| {
        let settings = super::ShaperSettings {
            east_asian_script: settings_script,
            ..super::ShaperSettings::base_with(|p| p.with_variant(variant))
        };
        let shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
        shaper
            .theme_family(&FontRef::MinorEastAsia, Some(EastAsianScript::Japanese))
            .map(str::to_owned)
    };
    let simplified = Some(EastAsianScript::Simplified);
    assert_eq!(
        family(ThemeEastAsian::RunLanguage, simplified).as_deref(),
        Some("Jpan Face")
    );
    assert_eq!(
        family(ThemeEastAsian::SettingsLanguage, simplified).as_deref(),
        Some("Hans Face")
    );
    assert_eq!(
        family(ThemeEastAsian::SettingsLanguage, None).as_deref(),
        Some("MS Mincho")
    );
}

#[test]
fn east_asian_default_kind_ignores_latin_theme_script_for_hansi_slot() {
    use crate::props::{FontRef, RunProps};
    use crate::styles::{FontTable, MinorMajor, Theme};
    let theme = Theme {
        latin: MinorMajor {
            minor: Some("Calibri".into()),
            major: Some("Calibri Light".into()),
        },
        scripts: MinorMajor {
            minor: vec![("Hans".into(), "DengXian".into())],
            major: Vec::new(),
        },
        ..Theme::default()
    };
    let xml = concat!(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:font w:name="DengXian"><w:charset w:val="86"/></w:font></w:fonts>"#
    );
    let doc =
        f_office_xml::Document::parse(xml.as_bytes(), &f_office_xml::Limits::default()).unwrap();
    let table = FontTable::read(&doc, doc.root().unwrap());
    let fonts = Only(&["Calibri"]);
    let settings = super::ShaperSettings {
        latin_theme_script: Some("Hans"),
        ..super::ShaperSettings::base()
    };
    let shaper = super::Shaper::new(&fonts, &theme, &table, &settings);
    let defaults = RunProps {
        font_east_asia: Some(Box::new(FontRef::MinorLatin)),
        ..RunProps::default()
    };
    assert_eq!(
        shaper.east_asian_default_kind(&defaults),
        super::EastAsianDefault::None
    );
    assert_eq!(
        shaper.theme_family(&FontRef::MinorLatin, None),
        Some("DengXian")
    );
}

#[test]
fn legacy_text_offset_rounds_to_shadow_box_steps() {
    let pt = |n, d| Length::from_units(f_office_units::div_round(n * Length::UNITS_PER_POINT, d));
    assert_eq!(
        super::legacy_offset(Length::from_points(12).unwrap()),
        pt(48, 100)
    );
    assert_eq!(
        super::legacy_offset(Length::from_points(24).unwrap()),
        pt(96, 100)
    );
    assert_eq!(
        super::legacy_offset(Length::from_points(48).unwrap()),
        pt(204, 100)
    );
    assert_eq!(super::legacy_offset(Length::ZERO), pt(12, 100));
}

fn measure_legacy_face(
    variant: crate::quirks::TextShadows,
    props: &RunProps,
) -> (super::Face, (bool, bool, bool, bool)) {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let settings = super::ShaperSettings::base_with(|p| p.with_variant(variant));
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings);
    let mut glyphs = Vec::new();
    shaper.measure(props, "A", &mut glyphs);
    let face = *shaper.faces().get(glyphs[0].face).unwrap();
    let drawn = shaper.draws_text_effects(props);
    (face, drawn)
}

#[test]
fn draws_legacy_shadow_when_text_shadows_scale() {
    use crate::props::Color;
    use crate::quirks::TextShadows;
    let base_props = RunProps {
        size: Some(48),
        color: Some(Color::Rgb([0xC0, 0x00, 0x00])),
        ..RunProps::default()
    };
    let (base_face, base_drawn) = measure_legacy_face(
        TextShadows::Unknown,
        &RunProps {
            legacy_shadow: Some(true),
            legacy_outline: Some(true),
            ..base_props.clone()
        },
    );
    assert_eq!(
        (
            base_face.shadow,
            base_face.outline,
            base_face.text_fill,
            base_drawn.3
        ),
        (None, None, super::DrawnTextFill::Solid, false)
    );

    let (shadow_face, shadow_drawn) = measure_legacy_face(
        TextShadows::Scaled,
        &RunProps {
            legacy_shadow: Some(true),
            ..base_props
        },
    );
    let offset = super::legacy_offset(Length::from_points(24).unwrap());
    assert_eq!(
        shadow_face.shadow,
        Some(super::DrawnShadow {
            across: offset,
            down: offset,
            color: Rgb {
                r: 192,
                g: 192,
                b: 192,
            },
            form: super::ShadowForm::Paths,
        })
    );
    assert!(shadow_drawn.3);
}

#[test]
fn draws_legacy_outline_when_text_shadows_scale() {
    use crate::props::Color;
    use crate::quirks::TextShadows;
    let base_props = RunProps {
        size: Some(48),
        color: Some(Color::Rgb([0xC0, 0x00, 0x00])),
        ..RunProps::default()
    };
    let (outline_face, _) = measure_legacy_face(
        TextShadows::Scaled,
        &RunProps {
            legacy_outline: Some(true),
            ..base_props.clone()
        },
    );
    assert_eq!(
        (outline_face.outline, outline_face.text_fill),
        (
            Some(f_office_paint::Outline {
                width: crate::params::LEGACY_TEXT_OUTLINE_WIDTH,
                color: Rgb {
                    r: 0xC0,
                    g: 0x00,
                    b: 0x00,
                },
                join: f_office_paint::Join::Round,
            }),
            super::DrawnTextFill::None,
        )
    );

    let (both_face, _) = measure_legacy_face(
        TextShadows::Scaled,
        &RunProps {
            legacy_outline: Some(true),
            legacy_shadow: Some(true),
            ..base_props
        },
    );
    assert_eq!(both_face.text_fill, super::DrawnTextFill::White);
}

#[test]
fn draws_legacy_emboss_and_imprint_when_text_shadows_scale() {
    use crate::quirks::TextShadows;
    let base_props = RunProps {
        size: Some(48),
        ..RunProps::default()
    };

    // w:emboss and w:imprint set TextRelief and suppress legacy shadow/outline.
    let (emboss_face, _) = measure_legacy_face(
        TextShadows::Scaled,
        &RunProps {
            emboss: Some(true),
            legacy_shadow: Some(true),
            legacy_outline: Some(true),
            ..base_props.clone()
        },
    );
    assert_eq!(emboss_face.relief, Some(super::TextRelief::Emboss));
    assert_eq!(emboss_face.shadow, None);
    assert_eq!(emboss_face.outline, None);

    let (imprint_face, _) = measure_legacy_face(
        TextShadows::Scaled,
        &RunProps {
            imprint: Some(true),
            ..base_props
        },
    );
    assert_eq!(imprint_face.relief, Some(super::TextRelief::Imprint));
}

#[test]
fn draws_text_reflection_and_expands_descent_when_text_shadows_scale() {
    use crate::props::TextReflection;
    use crate::quirks::TextShadows;
    let refl = TextReflection {
        blur: Length::from_points(4).unwrap(),
        distance: Length::from_points(4).unwrap(),
        start_alpha: 50_000,
        start_pos: 0,
        end_alpha: 0,
        end_pos: 50_000,
        downward: true,
    };
    let props = RunProps {
        size: Some(56),
        reflection: Some(Box::new(refl)),
        ..RunProps::default()
    };
    let (base_face, base_drawn) = measure_legacy_face(TextShadows::Unknown, &props);
    assert_eq!(
        (base_face.reflection, base_face.shadow_room, base_drawn.2),
        (None, super::ShadowRoom::default(), false)
    );

    let (scaled_face, scaled_drawn) = measure_legacy_face(TextShadows::Scaled, &props);
    let drawn = scaled_face.reflection.expect("reflection drawn");
    assert!(scaled_drawn.2);
    assert!(drawn.pivot > Length::ZERO && drawn.blur > Length::ZERO);
    assert_eq!(scaled_face.shadow_room.above, Length::ZERO);
    assert!(scaled_face.shadow_room.below > Length::ZERO);
}

#[test]
fn east_asian_stand_in_rounds_line_room_whole_line_and_bold_unit_on_target_em_grid() {
    use crate::quirks::{LineHeight, SyntheticBoldWidth};
    use crate::text::decisions::{ShaperSettings, SingleLine};

    let size = Length::from_points(11).unwrap();
    let single = SingleLine::of(LineHeight::TakesHheaLine);
    let make_face = |metrics: crate::FaceMetrics| super::Face {
        font: f_office_fonts::FontId::from_index(0),
        metrics,
        size,
        line_size: size,
        single_line: single,
        color: f_office_paint::Rgb::BLACK,
        lines: super::RunLines::default(),
        background: None,
        background_source: super::BackgroundSource::Shading,
        rise: Length::ZERO,
        raised: Length::ZERO,
        math: super::MathFace::default(),
        outline: None,
        text_fill: super::DrawnTextFill::Solid,
        effect: false,
        shadow_room: super::ShadowRoom::default(),
        shadow: None,
        glow: None,
        reflection: None,
        relief: None,
        emphasis: None,
        kerned: false,
        east_asian_script: None,
        ligatures: false,
        standing: super::Standing {
            synthetic_bold: true,
            synthetic_italic: false,
            font: true,
        },
        scale: None,
        border: super::RunBorder::default(),
        border_room: Length::ZERO,
        border_spec: None,
        balance_width: crate::text::BalanceWidth::AverageWidth,
        balance_bold_upm: None,
        math_symbol: None,
        color_emoji: super::ColorEmojiMode::Color,
    };

    for (target_em, ascent, descent, scale) in [
        (256_u16, 224_u16, 32_u16, 8_u16),
        (1024_u16, 896_u16, 128_u16, 2_u16),
    ] {
        let asc_i = i16::try_from(ascent).unwrap();
        let desc_i = i16::try_from(descent).unwrap();
        let scale_i = i16::try_from(scale).unwrap();
        let native = make_face(crate::FaceMetrics {
            units_per_em: target_em,
            hhea_ascender: asc_i,
            hhea_descender: -desc_i,
            descent,
            line_top: ascent,
            script_top: ascent,
            east_asian: true,
            ..crate::FaceMetrics::default()
        });
        let stand_in = make_face(crate::FaceMetrics {
            units_per_em: 2048,
            hhea_ascender: asc_i * scale_i,
            hhea_descender: -desc_i * scale_i,
            descent: descent * scale,
            line_top: ascent * scale,
            script_top: ascent * scale,
            east_asian: true,
            target_units_per_em: Some(target_em),
            ..crate::FaceMetrics::default()
        });

        assert_eq!(
            stand_in.line_height(),
            native.line_height(),
            "upem={target_em}"
        );
        assert_eq!(stand_in.descent(), native.descent(), "upem={target_em}");
        // A face whose units per em divide 2,048 holds its single line in whole 1/4,096 pt at
        // every size in half points, and the stand-in holds it on the target's em grid too.
        assert!(native.whole_line().is_some(), "upem={target_em}");
        assert_eq!(
            stand_in.whole_line(),
            native.whole_line(),
            "upem={target_em}"
        );

        let settings = ShaperSettings::of(
            &crate::Settings::default(),
            &crate::profile::Profile::base()
                .with_variant(SyntheticBoldWidth::CountsAFontUnit)
                .quirks(),
            crate::grid::Device::per_inch(600).unwrap().dot_size(),
        );
        assert_eq!(
            settings.bold_counted_unit(
                size.units(),
                i64::from(stand_in.metrics.layout_units_per_em())
            ),
            Some((size.units(), i64::from(target_em)))
        );
    }
}

#[test]
fn charset_80_overrides_family_substitute_for_latin_while_ansi_uses_family_substitute() {
    use super::Script::{Complex, ComplexOthers, EastAsian, Latin};
    use crate::ns::W;
    use crate::props::FontRef;
    use f_office_xml::{Document, Limits};

    struct LackingFonts;
    impl crate::Fonts for LackingFonts {
        fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<crate::ChosenFace> {
            Only(&["Arial", "Yu Gothic"]).face(family, bold, italic)
        }
        fn family_substitute(
            &self,
            family: &FamilyName,
            bold: bool,
            italic: bool,
        ) -> Option<crate::ChosenFace> {
            if family.is("Arial Unicode MS") || family.is("AnsiPanUnicode") {
                return self.face(&FamilyName::from_static("Arial"), bold, italic);
            }
            None
        }
        fn family_substitute_name(&self, family: &FamilyName) -> Option<FamilyName> {
            (family.is("Arial Unicode MS") || family.is("AnsiPanUnicode"))
                .then_some(FamilyName::from_static("Arial"))
        }
        fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            Joining.glyph(font, ch)
        }
        fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
            Joining.advance(font, glyph)
        }
    }

    let xml = format!(
        r#"<w:fonts xmlns:w="{W}">
            <w:font w:name="Arial Unicode MS">
                <w:charset w:val="80"/>
                <w:family w:val="swiss"/>
                <w:sig w:csb0="003F01FF"/>
            </w:font>
            <w:font w:name="AnsiPanUnicode">
                <w:charset w:val="00"/>
                <w:family w:val="swiss"/>
                <w:sig w:csb0="003F01FF"/>
            </w:font>
        </w:fonts>"#
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let table = crate::styles::FontTable::read(&doc, doc.root().unwrap());
    let theme = crate::styles::Theme::default();
    let settings = super::ShaperSettings::base();

    let pick = |name: &str, script: super::Script| {
        let props = RunProps {
            font_ascii: Some(FontRef::Name(name.into())),
            font_east_asia: Some(Box::new(FontRef::Name(name.into()))),
            ..RunProps::default()
        };
        let shaper = super::Shaper::new(&LackingFonts, &theme, &table, &settings);
        let slot = match script {
            EastAsian => props.font_east_asia.as_deref(),
            Latin | Complex | ComplexOthers => props.font_ascii.as_ref(),
        };
        let (chosen, _) = shaper.find(slot, &props, script).unwrap();
        chosen.font.index()
    };

    // Index 0 = Arial, index 1 = Yu Gothic.
    // With w:charset="80" (Shift JIS), even pan-Unicode csb0="003F01FF" uses Yu Gothic for Latin
    // and East Asian, while Complex uses the target's family_substitute (Arial), and so do the
    // other characters of complex script text, which put the substitute before the set's font.
    for (script, font) in [(Latin, 1), (EastAsian, 1), (Complex, 0), (ComplexOthers, 0)] {
        assert_eq!(pick("Arial Unicode MS", script), font, "{script:?}");
    }
    // With w:charset="00" (ANSI), Latin falls through to the target's family_substitute (Arial).
    assert_eq!(pick("AnsiPanUnicode", super::Script::Latin), 0);

    // asked_and_tried emits "Arial" without "Yu Gothic" for ANSI Arial Unicode MS, and lists
    // "Yu Gothic" before "Arial" when w:charset="80" is set.
    let props_ansi = RunProps {
        font_ascii: Some(FontRef::Name("AnsiPanUnicode".into())),
        ..RunProps::default()
    };
    let shaper = super::Shaper::new(&LackingFonts, &theme, &table, &settings);
    let (_, tried_ansi) = shaper.asked_and_tried(
        props_ansi.font_ascii.as_ref(),
        &props_ansi,
        super::Script::Latin,
    );
    assert!(tried_ansi.iter().any(|f| f == "Arial"), "{tried_ansi:?}");
    assert!(
        !tried_ansi.iter().any(|f| f == "Yu Gothic"),
        "{tried_ansi:?}"
    );
    let props_sjis = RunProps {
        font_ascii: Some(FontRef::Name("Arial Unicode MS".into())),
        ..RunProps::default()
    };
    let (_, tried_sjis) = shaper.asked_and_tried(
        props_sjis.font_ascii.as_ref(),
        &props_sjis,
        super::Script::Latin,
    );
    assert!(
        tried_sjis.iter().any(|f| f == "Yu Gothic"),
        "{tried_sjis:?}"
    );
}

#[test]
fn lacks_punctuation_half_gates_curly_quotes_and_script_brackets() {
    use super::{FontSide, lacks_punctuation_half};
    use crate::props::{EastAsianLanguage, EastAsianScript};

    let em = Length::from_points(12).unwrap();
    let narrow = Length::from_points(5).unwrap();
    let (ea, hi) = (FontSide::EastAsian, FontSide::HighAnsi);
    let (cn, ja, tw) = (
        Some(EastAsianScript::Simplified),
        Some(EastAsianScript::Japanese),
        Some(EastAsianScript::Traditional),
    );
    let non_ea = Some(EastAsianLanguage::NonEastAsian);
    let cases = [
        ('‘', ea, em, None, cn, false),
        ('’', ea, em, None, ja, false),
        ('“', ea, em, None, tw, true),
        ('”', ea, em, non_ea, None, true),
        ('“', hi, em, None, cn, true),
        ('”', ea, narrow, None, cn, true),
        ('〖', ea, em, None, cn, false),
        ('〗', ea, em, None, ja, true),
        ('〗', ea, em, None, tw, true),
        ('〝', ea, em, None, tw, false),
        ('〞', ea, em, None, cn, true),
        ('〞', ea, em, None, ja, true),
    ];
    for (ch, side, adv, lang, script, want) in cases {
        assert_eq!(
            lacks_punctuation_half((ch, side, adv), lang, script, em),
            want,
            "{ch:?} {side:?} {script:?}"
        );
    }
}

#[test]
fn shaped_stretches_groups_hebrew_indic_zwj_and_combining_marks_without_slowing_ascii() {
    use super::{ShapedScript, shaped_stretches};
    let stretches_of = |s: &str| {
        let chars: Vec<char> = s.chars().collect();
        shaped_stretches(&chars, true, |_| false)
            .into_iter()
            .map(|st| (st.range, st.script))
            .collect::<Vec<_>>()
    };

    // Plain ASCII and unpointed Hebrew stay on the fast cmap path.
    assert_eq!(stretches_of("Hello, world! 123"), Vec::new());
    assert_eq!(stretches_of("שלום עולם"), Vec::new());

    // Pointed Hebrew stays in a single Hebrew stretch across base letters and niqqud.
    assert_eq!(stretches_of("שָׁלוֹם"), vec![(0..7, ShapedScript::Hebrew)]);

    // Malayalam ZWJ chillu inherits Malayalam instead of splitting into Arabic.
    assert_eq!(
        stretches_of("ന\u{0D4D}\u{200D}ക"),
        vec![(0..4, ShapedScript::Malayalam)]
    );

    // NFD Latin/Vietnamese combining marks group only the base+mark cluster as Latin.
    assert_eq!(
        stretches_of("a e\u{0301} E\u{0302}\u{0323} z"),
        vec![(2..4, ShapedScript::Latin), (5..8, ShapedScript::Latin),]
    );

    // Southeast Asian scripts group into their respective dictionary-break scripts.
    assert_eq!(
        stretches_of("ภาษาไทย ພາສາລາວ ភាសាខ្មែរ မြန်မာ"),
        vec![
            (0..7, ShapedScript::Thai),
            (8..15, ShapedScript::Lao),
            (16..25, ShapedScript::Khmer),
            (26..32, ShapedScript::Myanmar),
        ]
    );
}

#[test]
fn sea_line_breaks_segment_enabled_scripts_only() {
    use super::{SeaLineBreak, ShapedScript, sea_line_breaks};

    let mut thai_only = SeaLineBreak::NONE;
    thai_only.add_tag("th-TH");
    let thai = "ประเทศไทยมีภาษาไทย";
    let empty: Vec<usize> = Vec::new();
    assert_eq!(
        sea_line_breaks(ShapedScript::Thai, SeaLineBreak::NONE, thai),
        empty
    );
    assert_eq!(
        sea_line_breaks(ShapedScript::Latin, thai_only, "hello world"),
        empty
    );

    #[cfg(feature = "sea-line-break")]
    {
        let mut all_sea = thai_only;
        for tag in ["lo-LA", "km-KH", "my-MM"] {
            all_sea.add_tag(tag);
        }
        let samples = [
            (ShapedScript::Thai, thai_only, thai),
            (ShapedScript::Lao, all_sea, "ພາສາລາວເປັນພາສາປະຈຳຊາດ"),
            (ShapedScript::Khmer, all_sea, "ភាសាខ្មែរគឺជាភាសាផ្លូវការ"),
            (ShapedScript::Myanmar, all_sea, "မြန်မာဘာသာစကားသည်မြန်မာနိုင်ငံ"),
        ];
        for (script, enabled, sample) in samples {
            let breaks = sea_line_breaks(script, enabled, sample);
            assert_ne!(breaks, empty, "{script:?}");
            assert!(breaks.iter().all(|&b| sample.is_char_boundary(b)));
        }
        assert_eq!(
            sea_line_breaks(ShapedScript::Lao, thai_only, "ພາສາລາວເປັນພາສາປະຈຳຊາດ"),
            empty
        );
    }
}

#[test]
fn groups_emoji_sequences_and_keeps_plain_bmp_symbols_unshaped() {
    use f_office_fonts::ShapedScript;

    let stretches = |s: &str| -> Vec<(std::ops::Range<usize>, ShapedScript)> {
        let chars: Vec<char> = s.chars().collect();
        super::shaped_stretches(&chars, true, |_| false)
            .into_iter()
            .map(|st| (st.range, st.script))
            .collect()
    };
    let emoji_cases = [
        ("😀", 1),
        ("👨\u{200D}👩\u{200D}👧\u{200D}👦", 7),
        ("👍🏽", 2),
        ("🇺🇸", 2),
        ("1\u{FE0F}\u{20E3}", 3),
        ("❤\u{FE0F}", 2),
    ];
    for (sample, len) in emoji_cases {
        assert_eq!(stretches(sample), vec![(0..len, ShapedScript::Emoji)]);
    }
    let plain_cases = ["❤ ☀ ✈ ☺ ★", "Hello world 123"];
    for sample in plain_cases {
        assert_eq!(stretches(sample), Vec::new());
    }
}

#[test]
fn pre_mode15_space_shrink_scales_quarter_face_size_floor_by_w_scale() {
    let pt = |n: i64| Length::from_units(n * Length::UNITS_PER_POINT);
    let tw = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
    let mut face = super::Face::for_tests(pt(12));
    // 12 pt unscaled: floor = 3 pt, 6 pt space shrinks by 3 pt; 3 pt space shrinks by 0 pt.
    assert_eq!(face.pre_mode15_space_shrink(pt(6)), pt(3));
    assert_eq!(face.pre_mode15_space_shrink(pt(3)), Length::ZERO);
    // 80% horizontal scale (w:w="80"): scaled size = 9.6 pt, floor = 2.4 pt, 4.8 pt space shrinks by 2.4 pt.
    face.scale = Some(80);
    assert_eq!(face.pre_mode15_space_shrink(tw(96)), tw(48));
}

#[test]
fn horizontal_scale_scales_balanced_space_and_punctuation_kerning() {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let mut settings = super::ShaperSettings::base_with(|p| {
        p.with_variant(crate::quirks::DeviceAdvance::ExtrasOnTheirOwn)
            .with_variant(crate::quirks::ScaledSteps::NominalSum)
    });
    settings.punctuation_kerning = crate::styles::PunctuationKerning::On;
    settings.full_width_spacing = crate::styles::FullWidthSpacing::Twice;
    let mut shaper = super::Shaper::new(&Joining, &theme, &table, &settings);

    let props = RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Any".into())),
        font_east_asia: Some(Box::new(crate::props::FontRef::Name("Any".into()))),
        east_asian_language: Some(crate::props::EastAsianLanguage::of("zh-CN")),
        size: Some(24), // 12 pt
        kern: Some(2),
        scale: Some(80),
        ..RunProps::default()
    };

    // Balanced space scales half-em target (6 pt * 80% = 4.8 pt) while keeping w:spacing unscaled.
    let mut sp = Vec::new();
    shaper.measure(&props, " ", &mut sp);
    shaper.balance_space_width(&mut sp[0], true, true);
    let pt4_8 = (Length::from_points(6).unwrap() * 80).div_toward_zero(100);
    assert_eq!(sp[0].advance, pt4_8);
    assert_eq!(
        shaper.scaled_device_width(
            &sp[0],
            (Length::from_points(12).unwrap().units(), 1000),
            false
        ),
        None
    );

    let spaced_props = RunProps {
        spacing: Some(Length::from_points(1).unwrap()),
        ..props.clone()
    };
    let mut sp_spaced = Vec::new();
    shaper.measure(&spaced_props, " ", &mut sp_spaced);
    shaper.balance_space_width(&mut sp_spaced[0], true, true);
    assert_eq!(
        sp_spaced[0].advance,
        pt4_8 + Length::from_points(2).unwrap()
    );

    // Adjacent full-width punctuation keeps auto_space scaled alongside advance so alone = advance - auto_space.
    let mut punct = Vec::new();
    shaper.measure(&props, "）。", &mut punct);
    // Joining has advance=100/1000 (1.2 pt at 12 pt), so at 80% base is 0.96 pt and auto_space is -4.8 pt.
    let scaled_base =
        (Length::from_units(12 * Length::UNITS_PER_POINT / 10) * 80).div_toward_zero(100);
    assert_eq!(punct[0].auto_space, -pt4_8);
    assert_eq!(punct[0].advance, scaled_base - pt4_8);
}

fn kern_cross_run_units(
    rules: crate::mode::ModeRules,
    left_props: &RunProps,
    right_props: &RunProps,
) -> i64 {
    let (theme, table) = (
        crate::styles::Theme::default(),
        crate::styles::FontTable::default(),
    );
    let settings = super::ShaperSettings {
        mode_rules: rules,
        ..super::ShaperSettings::base_with(|p| {
            p.with_variant(crate::quirks::KerningTableRead::KernTableBeforeMode)
        })
    };
    let mut shaper = super::Shaper::new(&SmallCapsKern, &theme, &table, &settings);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    shaper.measure(left_props, "r", &mut left);
    shaper.measure(right_props, ",", &mut right);
    shaper.kern_across(
        &mut left[0],
        &mut right[0],
        Some((
            super::KernRun::of(left_props),
            super::KernRun::of(right_props),
        )),
    );
    left[0].kerning.units()
}

fn kern_boundary_base() -> RunProps {
    RunProps {
        font_ascii: Some(crate::props::FontRef::Name("Cambria".into())),
        size: Some(24),
        kern: Some(2),
        ..RunProps::default()
    }
}

fn kern_boundary_with_lig(base: &RunProps, val: &str) -> RunProps {
    let mut flags = crate::props::OpenTypeFlags::default();
    flags.set_ligature_value(val);
    RunProps {
        ligatures: Some(val.starts_with("standard") || val == "all"),
        open_type_flags: flags,
        ..base.clone()
    }
}

fn assert_kern_boundary_cases(
    rules: crate::mode::ModeRules,
    cases: &[(&str, RunProps, RunProps, bool)],
) {
    for (label, left, right, expect_kerned) in cases {
        let units = kern_cross_run_units(rules, left, right);
        assert_eq!(units < 0, *expect_kerned, "case {label}: units={units}");
    }
}

#[test]
fn open_type_cross_run_kerning_boundaries() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::props::{Strike, Underline};
    use f_office_fonts::{NumberForm, NumberSpacing};

    let base = kern_boundary_base();
    let with = |f: fn(&mut RunProps)| {
        let mut props = base.clone();
        f(&mut props);
        props
    };
    let lang = |tag: &str| RunProps {
        lang: Some(Box::from(tag)),
        ..base.clone()
    };
    let std_lig = kern_boundary_with_lig(&base, "standard");
    let ctx_lig = kern_boundary_with_lig(&base, "standardContextual");
    let mode15 = ModeRules::of(CompatibilityMode::read(Some(15)));
    assert_kern_boundary_cases(
        mode15,
        &[
            ("default vs en-US", base.clone(), lang("en-US"), true),
            ("en-US vs en-GB", lang("en-US"), lang("en-GB"), true),
            ("default vs id-ID", base.clone(), lang("id-ID"), false),
            ("en-US vs fr-FR", lang("en-US"), lang("fr-FR"), false),
            ("none vs standard lig", base.clone(), std_lig.clone(), false),
            ("std vs stdCtx lig", std_lig, ctx_lig.clone(), false),
            ("same stdCtx lig", ctx_lig.clone(), ctx_lig, true),
        ],
    );
    assert_kern_boundary_cases(
        mode15,
        &[
            (
                "oldstyle numForm",
                base.clone(),
                with(|p| p.num_form = Some(NumberForm::OldStyle)),
                false,
            ),
            (
                "tabular numSpacing",
                base.clone(),
                with(|p| p.num_spacing = Some(NumberSpacing::Tabular)),
                false,
            ),
            (
                "spacing diff",
                base.clone(),
                with(|p| p.spacing = Length::from_points(1)),
                false,
            ),
            (
                "scale diff",
                base.clone(),
                with(|p| p.scale = Some(110)),
                false,
            ),
            (
                "underline holds",
                base.clone(),
                with(|p| p.underline = Some(Underline::Single)),
                true,
            ),
            (
                "strike holds",
                base.clone(),
                with(|p| p.strike = Some(Strike::Single)),
                true,
            ),
            (
                "noProof holds",
                base.clone(),
                with(|p| p.no_proof = Some(true)),
                true,
            ),
        ],
    );
}

#[test]
fn legacy_cross_run_kerning_boundaries() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::props::{Strike, Underline};
    use f_office_fonts::NumberForm;

    let base = kern_boundary_base();
    let underline = RunProps {
        underline: Some(Underline::Single),
        ..base.clone()
    };
    let no_proof = RunProps {
        no_proof: Some(true),
        ..base.clone()
    };
    let legacy12 = ModeRules::of(CompatibilityMode::read(Some(12)));
    assert_kern_boundary_cases(
        legacy12,
        &[
            (
                "lang holds",
                base.clone(),
                RunProps {
                    lang: Some(Box::from("id-ID")),
                    ..base.clone()
                },
                true,
            ),
            (
                "ligature holds",
                base.clone(),
                kern_boundary_with_lig(&base, "standard"),
                true,
            ),
            (
                "oldstyle holds",
                base.clone(),
                RunProps {
                    num_form: Some(NumberForm::OldStyle),
                    ..base.clone()
                },
                true,
            ),
            (
                "spacing holds",
                base.clone(),
                RunProps {
                    spacing: Length::from_points(1),
                    ..base.clone()
                },
                true,
            ),
            (
                "scale holds",
                base.clone(),
                RunProps {
                    scale: Some(110),
                    ..base.clone()
                },
                true,
            ),
            ("underline breaks", base.clone(), underline.clone(), false),
            ("same underline holds", underline.clone(), underline, true),
            (
                "strike breaks",
                base.clone(),
                RunProps {
                    strike: Some(Strike::Single),
                    ..base.clone()
                },
                false,
            ),
            ("noProof breaks", base, no_proof.clone(), false),
            ("same noProof holds", no_proof.clone(), no_proof, true),
        ],
    );
}
