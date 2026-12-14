//! The font choice: the face that the layout draws a family with for a target, from the
//! caller's font database (`FontChoice`). The caller's own face of the family counts when the
//! target's font environment permits it. Else another family draws it: the one that the
//! configuration names (`fonts.use`) or F-Office's own rule names, or else the best compatible
//! font that the Compatifont descriptions of the database and the known ones name, with the line
//! that Word gives the family where the font environment records one. A symbol font that the
//! database lacks takes a symbol stand-in face (`symbols`).

mod file_metrics;
mod symbols;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock};

use compatifont::{Description, Group, Item, Level};
use f_office_fonts::environment::{FontEnvironment, OwnFace, WordLine};
use f_office_fonts::{
    FaceInfo, FaceOrigin, FamilyName, FileNotRead, FontDb, FontId, KerningSource, Ligature,
    MathBars, MathLimits, MathRadical, Os2Metrics, OutlineError, PathCommand, ScriptLevel,
    ShapeFailure, ShapeRequest, ShapedGlyph, version_number,
};
use f_office_units::scale::THOUSANDTHS;
use sha2::{Digest, Sha256};

use crate::character_class::CharacterClass;
use crate::params::{STRIKEOUT_WITHOUT_OS2, UNDERLINE_WITHOUT_POST};
use crate::profile::Profile;
use crate::text::{PanoseClass, StandInLines};
use crate::{ChosenFace, FaceMetrics, Fonts, KerningTable, OutlineCommand, SubstituteLayout};
use f_office_warnings::Name;
pub(crate) use file_metrics::TargetFileMetrics;
use symbols::SymbolDrawing;
pub(crate) use symbols::SymbolFonts;

/// The metrics to lay out with for Word's line `line`, in the drawing font's units, which also
/// measure its glyph advances. Decorations keep the drawing font's own values. Each part is
/// rounded to the nearest font unit, a half away from zero.
fn apply_line(line: &WordLine, own: FaceMetrics) -> FaceMetrics {
    let em = i64::from(own.units_per_em.max(1));
    let units = |thousandths: i16| {
        let value = i64::from(thousandths) * em;
        i16::try_from((value + value.signum() * (THOUSANDTHS / 2)) / THOUSANDTHS).unwrap_or(0)
    };
    let ascent = u16::try_from(units(line.ascent)).unwrap_or(0);
    FaceMetrics {
        hhea_ascender: units(line.ascent),
        hhea_descender: -units(line.descent),
        hhea_line_gap: 0,
        descent: u16::try_from(units(line.descent)).unwrap_or(0),
        line_top: ascent,
        script_top: ascent,
        ..own
    }
}

/// The family whose line the target's rule for stand-ins decides ([`StandInLines`]).
pub(crate) const HELVETICA: &str = "Helvetica";

/// The families that F-Office draws another family with, before any compatible font of that
/// family, unless the configuration names one (`fonts.use`): the family, and the family that
/// draws it, which its own file or its compatible fonts then draw. This is not Office behavior:
/// these families have no compatible font, and the families that draw them share their widths.
const DRAWN_WITH: &[(&str, &str)] = &[
    (HELVETICA, "Arial"),
    ("Times", "Times New Roman"),
    ("Courier", "Courier New"),
];

/// The descriptions of fonts that Compatifont knows, such as Carlito and Liberation Sans, which
/// come after the database's own.
static KNOWN: LazyLock<Vec<Description>> =
    LazyLock::new(|| compatifont::known().unwrap_or_default());

/// The font choice of one layout: the faces of a font database for a target, with the
/// target's font environment and its line of Helvetica. It answers the layout's font queries
/// ([`Fonts`]).
pub struct FontChoice<'a> {
    db: &'a FontDb,
    /// The target's font environment, whose lacking families count as missing.
    environment: Arc<FontEnvironment>,
    /// The families that the configuration adds to the fonts of Word's machine
    /// (`fonts.installed`), which count as the target's.
    added_families: Vec<FamilyName>,
    /// The families that the configuration draws families with on this computer (`fonts.use`),
    /// by the family that each draws.
    uses: Vec<(FamilyName, String)>,
    /// The Compatifont descriptions of the database, then the known ones.
    descriptions: Vec<Description>,
    /// The target's rule for the line metrics of stand-ins.
    stand_in_lines: StandInLines,
    /// Word's numbers of the symbol fonts, for their symbol stand-in faces.
    symbols: Arc<SymbolFonts>,
    /// The face of the database that draws the symbol stand-in faces, without which a symbol
    /// font that the database lacks has none.
    symbol_drawing: Option<SymbolDrawing>,
    /// The metrics of the target's own files of the families that Word draws characters with
    /// when the run's face lacks them, with which their glyph stand-ins lay out.
    file_metrics: Arc<TargetFileMetrics>,
    /// The answers of [`FontChoice::choose`], by family and request. The answer depends on
    /// nothing else: `choose` reads its arguments, the three fields above, which do not change
    /// while the font choice lives, and the fixed table of stand-ins, and of the font
    /// database's own state it reads only whether a face's file loads, which the first load
    /// decides for every later one ([`FontDb::load`]). A layout makes its own font choice, so
    /// no answer outlives it. A family's key holds the name as the first request wrote it,
    /// which only the key's comparison reads: warnings and outputs take the run's own name
    /// from the layout.
    chosen: RefCell<HashMap<FamilyName, Answers>>,
    /// The answers of [`Fonts::kerning_source`], by face. The answer depends on the face's
    /// file and on the font environment, which do not change while the font choice lives.
    kerning_sources: RefCell<HashMap<FontId, KerningSource>>,
    /// What the descriptions say of each face's layout ([`FontChoice::described`]), by face. The
    /// answer depends on the face's file and on the descriptions and the font environment, which
    /// do not change while the font choice lives.
    described: RefCell<HashMap<FontId, Option<Described>>>,
    /// The font files that did not load when the font choice chose one of their faces, for
    /// the layout's warnings.
    not_read: RefCell<BTreeSet<FileNotRead>>,
    /// The answers of [`Fonts::glyph_stand_in`], by character, the PANOSE class asked for and
    /// the style. The answer depends on nothing else for families that the target has and the
    /// caller lacks: the caller's faces and their files do not change while the font choice
    /// lives.
    glyph_stand_ins: RefCell<HashMap<GlyphStandInKey, Option<ChosenFace>>>,
    /// Whether `db` contains any document-embedded faces ([`FaceOrigin::Embedded`]).
    has_embedded: bool,
}

/// What a glyph stand-in is chosen by: the character, the PANOSE class of the face that lacks
/// it, whether a face made for East Asian text is asked for, and whether bold and italic are.
type GlyphStandInKey = (char, PanoseClass, bool, bool, bool);

/// What its description says of a face's layout against the target's own face of a family that
/// the face can replace.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Described {
    /// The face lays out as the target's own face, at this place of the font environment's faces,
    /// for the legacy family named by the Compatifont entry.
    Exact { at: usize, family: String },
    /// The face is verified (`Basis::Check`, `Level::Widths`) to match the target face's advance
    /// widths and line metrics for this family.
    Metrics { family: String },
    /// The face has the layout or metrics of another version of the family than the target's own face.
    OtherVersion {
        family: String,
        made_for: String,
        target: String,
    },
}

/// The answers of [`FontChoice::choose`] for one family: one for each request asked so far.
type Answers = Vec<(Request, Option<ChosenFace>)>;

/// What a font query asks for a family besides its name: the style, and whether the document
/// names the family itself, so that a stand-in's line can hold over the font's own file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Request {
    bold: bool,
    italic: bool,
    named: bool,
}

impl Fonts for FontChoice<'_> {
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<ChosenFace> {
        self.choose(family, bold, italic, true)
    }

    fn substitute(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<ChosenFace> {
        self.choose(family, bold, italic, false)
    }

    fn family_substitute(
        &self,
        family: &FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<ChosenFace> {
        if let Some(substitute) = self.environment.family_substitute(family.as_str()) {
            return self.choose(&FamilyName::new(substitute), bold, italic, false);
        }
        self.choose_postscript(family, bold, italic)
    }

    fn family_substitute_name(&self, family: &FamilyName) -> Option<FamilyName> {
        self.environment
            .family_substitute(family.as_str())
            .map(FamilyName::new)
    }

    fn tried_stand_ins(&self, family: &FamilyName) -> Vec<FamilyName> {
        let mut out = Vec::new();
        if self.symbols.named(family.as_str()).is_some() {
            out.push(FamilyName::from_static(
                f_office_fonts::SymbolFont::DRAWING_FAMILY,
            ));
        }
        if let Some(face) = self.environment.resolve_face_name(family.as_str()) {
            let base = FamilyName::new(face.family);
            if !out.contains(&base) {
                out.push(base);
            }
        }
        out
    }

    fn metafile_face(
        &self,
        family: &FamilyName,
        charset: u8,
        pitch_and_family: u8,
    ) -> Option<FamilyName> {
        self.environment
            .metafile_face(family.as_str(), charset, pitch_and_family)
            .map(FamilyName::new)
    }

    fn glyph_stand_in(
        &self,
        family: &FamilyName,
        ch: char,
        (like, east_asian): (Option<f_office_fonts::FaceClassification>, bool),
        (bold, italic): (bool, bool),
    ) -> Option<ChosenFace> {
        // Where the target lacks the family too, its text shows the missing glyph there.
        if self.environment.lacks(family.as_str())
            || self.choose(family, bold, italic, false).is_some()
        {
            return None;
        }
        let class = PanoseClass::of(like);
        let east_asian = east_asian || CharacterClass::EastAsianFont.contains(ch);
        let key = (ch, class, east_asian, bold, italic);
        let known = self.glyph_stand_ins.borrow().get(&key).copied();
        let found = known.unwrap_or_else(|| {
            let found = self.find_glyph_stand_in(ch, (class, east_asian), (bold, italic));
            self.glyph_stand_ins.borrow_mut().insert(key, found);
            found
        })?;
        Some(self.laid_out_as_target(family, (bold, italic), found))
    }

    fn glyph(&self, font: FontId, ch: char) -> Option<u32> {
        match self.symbol_face(font) {
            Some(face) => face.widths.code(ch),
            None => self.db.glyph_id(font, ch),
        }
    }

    fn advance(&self, font: FontId, glyph: u32) -> Option<u16> {
        match self.symbol_face(font) {
            Some(face) => face.widths.advance(glyph),
            None => self.db.advance(font, glyph),
        }
    }

    fn vertical_origin_y(&self, font: FontId, glyph: u32) -> Option<i16> {
        self.symbol_face(font)
            .is_none()
            .then(|| self.db.vertical_origin_y(font, glyph))
            .flatten()
    }

    fn kerning(&self, font: FontId, left: u32, right: u32, table: KerningTable) -> i32 {
        match table {
            KerningTable::FaceSource => self.db.kerning(font, left, right),
            KerningTable::KernTable => {
                self.db
                    .kerning_from(font, left, right, KerningSource::KernTable)
            }
            KerningTable::KernFeature => {
                self.db.kerning_from(font, left, right, KerningSource::Gpos)
            }
        }
    }

    fn kerning_source(&self, font: FontId) -> KerningSource {
        // The kerning source that the font environment records for a face holds over the source
        // that the face's own tables give.
        *self
            .kerning_sources
            .borrow_mut()
            .entry(font)
            .or_insert_with(|| {
                self.db
                    .info(font)
                    .and_then(|info| {
                        self.environment
                            .recorded_kerning(
                                &info.family,
                                &info.subfamily,
                                info.version.as_deref()?,
                            )
                            .or_else(|| self.exact_own_face(font)?.kerning)
                    })
                    .unwrap_or_else(|| self.db.kerning_source(font))
            })
    }

    fn ligatures(&self, font: FontId, glyphs: &[u32]) -> Vec<Ligature> {
        self.db.ligatures(font, glyphs)
    }

    fn figure_glyph(
        &self,
        font: FontId,
        glyph: u32,
        spacing: f_office_fonts::NumberSpacing,
        form: f_office_fonts::NumberForm,
    ) -> Option<u32> {
        self.db.figure_glyph(font, glyph, spacing, form)
    }

    fn shape(
        &self,
        font: FontId,
        request: &ShapeRequest<'_>,
    ) -> Result<Vec<ShapedGlyph>, ShapeFailure> {
        match self.symbol_face(font) {
            Some(face) => Ok(Self::symbol_shape(&face, request)),
            None => self.db.shape(font, request),
        }
    }

    fn has_color_glyphs(&self, font: FontId) -> bool {
        self.symbol_face(font).is_none() && self.db.has_color_glyphs(font)
    }

    fn color_glyph(
        &self,
        font: FontId,
        glyph: u32,
        ppem: u16,
    ) -> Option<f_office_fonts::ColorGlyph> {
        self.symbol_face(font)
            .is_none()
            .then(|| self.db.color_glyph(font, glyph, ppem))
            .flatten()
    }

    fn files_not_read(&self) -> Vec<FileNotRead> {
        self.not_read.borrow().iter().cloned().collect()
    }

    fn family_name(&self, font: FontId) -> Option<String> {
        if let Some(face) = self.symbol_face(font) {
            return self.symbol_drawing_names(&face).map(|(family, _)| family);
        }
        self.db.info(font).map(|info| info.family.clone())
    }

    fn layout_family(&self, font: FontId) -> Option<String> {
        if let Some(face) = self.symbol_face(font) {
            return Some(Self::symbol_family(&face));
        }
        let info = self.db.info(font)?;
        let target = match self.described(font) {
            Some(Described::Exact { family, .. }) => Some(family),
            _ => None,
        };
        Some(target.unwrap_or_else(|| info.family.clone()))
    }

    fn face_version(&self, font: FontId) -> Option<String> {
        if let Some(face) = self.symbol_face(font) {
            return self.symbol_drawing_names(&face)?.1;
        }
        let version = self.db.info(font)?.version.as_deref()?;
        Some(version_number(version).to_owned())
    }

    fn substitute_layout(&self, asked: &FamilyName, font: FontId) -> SubstituteLayout {
        // A symbol stand-in face lays out with Word's numbers only for its own symbol family.
        if let Some(face) = self.symbol_face(font) {
            return if asked.is(&Self::symbol_family(&face)) {
                SubstituteLayout::Exact
            } else {
                SubstituteLayout::Fallback
            };
        }
        // Full or PostScript face names (e.g. "Arial Bold", "Arial-BoldMT") resolve to their
        // target family ("Arial") so their exact Compatifont stand-in reports Exact layout.
        let resolved = self
            .environment
            .resolve_face_name(asked.as_str())
            .map(|face| FamilyName::new(face.family));
        let matches = |family: &str| {
            asked.is(family) || resolved.as_ref().is_some_and(|base| base.is(family))
        };
        let stands_in = || {
            self.is_stand_in_for(asked, font)
                || resolved
                    .as_ref()
                    .is_some_and(|base| self.is_stand_in_for(base, font))
        };
        match self.described(font) {
            Some(Described::Exact { family, .. }) if matches(&family) => SubstituteLayout::Exact,
            Some(Described::Metrics { family }) if matches(&family) => SubstituteLayout::Metrics,
            Some(Described::OtherVersion {
                family,
                made_for,
                target,
            }) if matches(&family) => SubstituteLayout::OtherVersion {
                family: Name::new(&family),
                made_for: Name::new(&made_for),
                target: Name::new(&target),
            },
            _ if stands_in() => SubstituteLayout::Widths,
            _ => SubstituteLayout::Fallback,
        }
    }

    fn classification(&self, font: FontId) -> Option<f_office_fonts::FaceClassification> {
        if let Some(face) = self.symbol_face(font) {
            return Some(face.widths.classification);
        }
        self.db.info(font).map(|info| info.classification)
    }

    fn target_face(&self, font: FontId) -> Option<(String, String)> {
        // A symbol stand-in face has the layout of the target's file of its font, and is the
        // target's own face where that file is.
        if let Some(face) = self.symbol_face(font) {
            return self.symbol_target_face(&face);
        }
        let info = self.db.info(font)?;
        let (name, version) = (info.postscript_name.as_ref()?, info.version.as_ref()?);
        // The face is the target's own when the font environment lists its family, style and
        // version as the target's own, whatever the file's PostScript name, or when its
        // description gives it the layout of the target's own face.
        (self
            .environment
            .is_target_file(&info.family, &info.subfamily, version)
            || self.exact_own_face(font).is_some())
        .then(|| (name.clone(), version.clone()))
    }

    fn bi_level_advance(&self, font: FontId, glyph: u32, ppem: u16) -> Option<i32> {
        match self.symbol_face(font) {
            Some(face) => Self::symbol_bi_level_advance(&face, glyph, ppem),
            None => self.db.bi_level_advance(font, glyph, ppem),
        }
    }

    fn device_width(&self, font: FontId, glyph: u32, ppem: u16) -> Option<i32> {
        match self.symbol_face(font) {
            Some(face) => face.widths.device_width(glyph, ppem),
            None => self.db.device_width(font, glyph, ppem),
        }
    }

    fn device_heights(&self, font: FontId, pels: u16) -> Option<(i16, i16)> {
        match self.symbol_face(font) {
            Some(face) => face.widths.heights(pels),
            None => self.db.device_heights(font, pels),
        }
    }

    fn ink(&self, font: FontId, glyph: u32) -> Result<Option<(i32, i32)>, OutlineError> {
        if let Some(face) = self.symbol_face(font) {
            return self.symbol_ink(&face, glyph);
        }
        // An outline that the font cannot give is the cause of the layout's warning.
        let outline = self.db.outline(font, glyph)?;
        // The outline's points, control points too, as the bounding box of a TrueType
        // glyph counts them.
        let heights = outline.iter().flat_map(|command| {
            let heights = match *command {
                PathCommand::MoveTo(p) | PathCommand::LineTo(p) => [Some(p.y), None, None],
                PathCommand::QuadTo(c, p) => [Some(c.y), Some(p.y), None],
                PathCommand::CubicTo(c, d, p) => [Some(c.y), Some(d.y), Some(p.y)],
                PathCommand::Close => [None, None, None],
            };
            heights.into_iter().flatten()
        });
        // An outline without points, such as a space's, has no ink.
        let range = heights.fold(None, |range: Option<(f32, f32)>, y| {
            Some(range.map_or((y, y), |(low, high)| (low.min(y), high.max(y))))
        });
        Ok(range.map(|(low, high)| (font_units(low.floor()), font_units(high.ceil()))))
    }

    fn outline(&self, font: FontId, glyph: u32) -> Result<Vec<OutlineCommand>, OutlineError> {
        if let Some(face) = self.symbol_face(font) {
            return self.symbol_outline(&face, glyph);
        }
        // A TrueType glyph's points are whole font units; a point of another outline rounds to
        // the nearest.
        let at = |p: f_office_fonts::Point| [font_units(p.x.round()), font_units(p.y.round())];
        let outline = self.db.outline(font, glyph)?;
        Ok(outline
            .into_iter()
            .map(|command| match command {
                PathCommand::MoveTo(p) => OutlineCommand::MoveTo(at(p)),
                PathCommand::LineTo(p) => OutlineCommand::LineTo(at(p)),
                PathCommand::QuadTo(c, p) => OutlineCommand::QuadTo(at(c), at(p)),
                PathCommand::CubicTo(c, d, p) => OutlineCommand::CubicTo(at(c), at(d), at(p)),
                PathCommand::Close => OutlineCommand::Close,
            })
            .collect())
    }

    fn math_limits(&self, font: FontId) -> Option<MathLimits> {
        self.db.math_limits(font)
    }

    fn math_radical(&self, font: FontId) -> Option<MathRadical> {
        self.db.math_radical(font)
    }

    fn math_bars(&self, font: FontId) -> Option<MathBars> {
        self.db.math_bars(font)
    }

    fn math_skewed_fraction(&self, font: FontId) -> Option<f_office_fonts::MathSkewedFraction> {
        self.db.math_skewed_fraction(font)
    }

    fn math_limit_gaps(&self, font: FontId) -> Option<f_office_fonts::MathLimitGaps> {
        self.db.math_limit_gaps(font)
    }

    fn display_variant(&self, font: FontId, glyph: u32) -> Option<u32> {
        self.db.display_variant(font, glyph)
    }

    fn vertical_variant(&self, font: FontId, glyph: u32, least: i32) -> Option<(u32, bool)> {
        self.db.vertical_variant(font, glyph, least)
    }

    fn math_accent(&self, font: FontId) -> Option<f_office_fonts::MathAccent> {
        self.db.math_accent(font)
    }

    fn math_stretch_stack(&self, font: FontId) -> Option<f_office_fonts::MathStretchStack> {
        self.db.math_stretch_stack(font)
    }

    fn top_accent_attachment(&self, font: FontId, glyph: u32) -> Option<i32> {
        self.db.top_accent_attachment(font, glyph)
    }

    fn glyph_construction(
        &self,
        font: FontId,
        glyph: u32,
        direction: f_office_fonts::StretchDirection,
    ) -> Option<f_office_fonts::GlyphConstruction> {
        self.db.glyph_construction(font, glyph, direction)
    }

    fn flattened_accent(&self, font: FontId, glyph: u32) -> Option<u32> {
        self.db.flattened_accent(font, glyph)
    }

    fn dotless_form(&self, font: FontId, glyph: u32) -> Option<u32> {
        self.db.dotless_form(font, glyph)
    }

    fn italic_correction(&self, font: FontId, glyph: u32) -> Option<i32> {
        self.db.italic_correction(font, glyph)
    }
    fn space_after_script(&self, font: FontId) -> Option<i32> {
        self.db.space_after_script(font)
    }
    fn math_kern(
        &self,
        font: FontId,
        glyph: u32,
        corner: f_office_fonts::MathCorner,
        height: i32,
    ) -> Option<i32> {
        self.db.math_kern(font, glyph, corner, height)
    }

    fn script_glyph(&self, font: FontId, glyph: u32, level: ScriptLevel) -> Option<u32> {
        self.db.script_glyph(font, glyph, level)
    }
}

/// A whole height in font units, which fits in an `i32`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a glyph's coordinates are font units, far inside i32"
)]
fn font_units(value: f32) -> i32 {
    value as i32
}

impl<'a> FontChoice<'a> {
    /// A font choice of `db` for the target of `profile` with its font environment, with no
    /// answers kept yet.
    pub(crate) fn of(db: &'a FontDb, profile: &Profile) -> Self {
        Self::with_environment(db, profile.shared_font_environment(), profile)
    }

    /// A font choice of `db` for the target of `profile` with `environment` instead of its
    /// own, with no answers kept yet.
    #[cfg(test)]
    pub(crate) fn new(db: &'a FontDb, environment: &FontEnvironment, profile: &Profile) -> Self {
        Self::with_environment(db, Arc::new(environment.clone()), profile)
    }

    /// A font choice of `db` for the target of `profile` with `environment`.
    fn with_environment(
        db: &'a FontDb,
        environment: Arc<FontEnvironment>,
        profile: &Profile,
    ) -> Self {
        let descriptions = (db.descriptions().iter())
            .chain(KNOWN.iter())
            .cloned()
            .collect();
        Self {
            db,
            environment,
            added_families: profile.added_families().map(FamilyName::new).collect(),
            uses: (profile.used_families())
                .map(|(family, uses)| (FamilyName::new(family), uses.to_owned()))
                .collect(),
            descriptions,
            stand_in_lines: profile.stand_in_lines(),
            symbols: profile.symbol_fonts(),
            symbol_drawing: SymbolDrawing::of(db),
            file_metrics: profile.file_metrics(),
            chosen: RefCell::default(),
            kerning_sources: RefCell::default(),
            described: RefCell::default(),
            glyph_stand_ins: RefCell::default(),
            not_read: RefCell::default(),
            has_embedded: db
                .faces()
                .any(|(id, _)| db.origin(id) == Some(FaceOrigin::Embedded)),
        }
    }

    fn has_embedded_faces(&self) -> bool {
        self.has_embedded
    }

    /// The face for a family, as [`FontChoice::choose_anew`] gives it the first time that the
    /// layout asks for the family and request, and from the font choice's answers after that.
    /// A face whose file does not load counts as missing: the choice searches again without it,
    /// so that another style, the older name or a stand-in draws the family, as for a face that
    /// the database lacks (a font file not read).
    fn choose(
        &self,
        family: &FamilyName,
        bold: bool,
        italic: bool,
        named: bool,
    ) -> Option<ChosenFace> {
        let request = Request {
            bold,
            italic,
            named,
        };
        let known = self.chosen.borrow().get(family).and_then(|answers| {
            answers
                .iter()
                .find(|(asked, _)| *asked == request)
                .map(|(_, face)| *face)
        });
        if let Some(face) = known {
            return face;
        }
        let face = self
            .load_chosen(|not_loaded| self.choose_anew(family, bold, italic, named, not_loaded));
        self.chosen
            .borrow_mut()
            .entry(family.clone())
            .or_default()
            .push((request, face));
        face
    }

    /// Calls `pick` until it returns a face whose file loads or `None`, skipping faces whose
    /// files failed to load.
    fn load_chosen(
        &self,
        mut pick: impl FnMut(&[FontId]) -> Option<ChosenFace>,
    ) -> Option<ChosenFace> {
        // Each pass leaves one more face out, so the passes end within the number of faces.
        let mut not_loaded = Vec::new();
        loop {
            let chosen = pick(&not_loaded)?;
            if self.loads(chosen.font) {
                return Some(chosen);
            }
            not_loaded.push(chosen.font);
        }
    }

    /// Whether `id`/`info` is an eligible face from the database for a family with
    /// `family_permitted`, excluding `not_loaded`.
    fn accepts_face(
        &self,
        id: FontId,
        info: &FaceInfo,
        family_permitted: bool,
        not_loaded: &[FontId],
    ) -> bool {
        if not_loaded.contains(&id) {
            return false;
        }
        if self.db.origin(id) == Some(FaceOrigin::Embedded) {
            return true;
        }
        family_permitted
            && self.permits_face(info)
            && !self.shadowed_by_target_file(info, not_loaded)
    }

    /// Resolves a non-symbol PostScript font name after `w:altName`.
    fn choose_postscript(&self, name: &FamilyName, bold: bool, italic: bool) -> Option<ChosenFace> {
        let family = name.as_str();
        if self.symbols.named(family).is_some() {
            return None;
        }
        let family_permitted = self.environment.permits(family);
        if !self.has_embedded_faces()
            && !family_permitted
            && self.environment.resolve_face_name(family).is_none()
        {
            return None;
        }
        let older = family.strip_suffix("MT").filter(|s| !s.is_empty());
        self.load_chosen(|not_loaded| {
            let accept = |id, info: &FaceInfo| {
                self.accepts_face(id, info, family_permitted, not_loaded)
                    && f_office_fonts::SymbolFont::of(&info.family).is_none()
            };
            let found = self.db.query_with(name, bold, italic, accept).or_else(|| {
                older.and_then(|s| {
                    self.db
                        .query_with(&FamilyName::new(s), bold, italic, accept)
                })
            });
            if let Some(font) = found {
                return self.chosen_own(font, family, (bold, italic), false);
            }
            self.draw_face_name(family, (bold, italic), not_loaded, false)
        })
    }

    /// The first face of the caller's fonts that has a glyph for `ch`: a face of the PANOSE
    /// class `class` before the others, a face whose PANOSE numbers name its class before one
    /// that is roman for want of them, then by family name without case, then the face nearest
    /// the style asked for. With `east_asian`, only a face whose code pages name an
    /// East Asian one counts. A symbol font, whose codes are not the characters that it draws,
    /// takes no part.
    fn find_glyph_stand_in(
        &self,
        ch: char,
        (class, east_asian): (PanoseClass, bool),
        (bold, italic): (bool, bool),
    ) -> Option<ChosenFace> {
        let mut candidates: Vec<(FontId, &FaceInfo)> = self
            .db
            .faces()
            .filter(|(_, info)| {
                f_office_fonts::SymbolFont::of(&info.family).is_none()
                    && (!east_asian || info.classification.east_asian)
            })
            .collect();
        candidates.sort_by_cached_key(|(_, info)| {
            (
                PanoseClass::of(Some(info.classification)) != class,
                !PanoseClass::named_by(info.classification),
                FamilyName::new(info.family.clone()),
                info.light() == bold,
                info.italic != italic,
            )
        });
        candidates.into_iter().find_map(|(font, info)| {
            if !self.db.maps_character(font, ch) || !self.loads(font) {
                return None;
            }
            Some(ChosenFace {
                font,
                metrics: self.metrics(font)?,
                synthetic_bold: bold && info.light(),
                synthetic_italic: italic && !info.italic,
                stands_in: true,
            })
        })
    }

    /// Whether the file of a chosen face loads ([`FontDb::load`]): the database reads a font
    /// folder's file when the font choice first chooses one of its faces. A face whose file
    /// did not load counts as missing ([`FontChoice::choose`]), and the font choice keeps the
    /// file for the layout's warning (a font file not read).
    fn loads(&self, font: FontId) -> bool {
        let Err(not_read) = self.db.load(font) else {
            return true;
        };
        self.not_read.borrow_mut().insert(not_read);
        false
    }

    /// The face for a family, among the faces other than `not_loaded`, the faces whose file
    /// did not load. When the document names the family itself (`named`), Word's line metrics
    /// for it hold also over the font's own file.
    fn choose_anew(
        &self,
        name: &FamilyName,
        bold: bool,
        italic: bool,
        named: bool,
        not_loaded: &[FontId],
    ) -> Option<ChosenFace> {
        let family = name.as_str();
        let drawn_with = self.drawn_with(family);
        let family_permitted = self.environment.permits(family);
        let has_embedded = self.has_embedded_faces();
        // A local face cannot supply a name absent from the target's full font listing.
        // Embedded faces carried inside the document itself bypass this target restriction.
        if !has_embedded
            && !family_permitted
            && drawn_with.is_empty()
            && self.environment.resolve_face_name(family).is_none()
        {
            return None;
        }
        // Older builds of some Microsoft fonts have family names without the " MS", such as
        // "Comic Sans" for "Comic Sans MS". PostScript names (including "MT" forms) resolve after
        // `w:altName` in [`Self::choose_postscript`].
        let older = family.strip_suffix(" MS").filter(|name| !name.is_empty());
        let direct = |target: &FamilyName, id, info: &FaceInfo| {
            self.accepts_face(id, info, family_permitted, not_loaded)
                && matches_direct_name(target, info)
        };
        let found = self
            .db
            .query_with(name, bold, italic, |id, info| direct(name, id, info))
            .or_else(|| {
                older.and_then(|older| {
                    let older = FamilyName::new(older);
                    self.db
                        .query_with(&older, bold, italic, |id, info| direct(&older, id, info))
                })
            });
        if let Some(font) = found {
            return self.chosen_own(font, family, (bold, italic), named);
        }
        // A face of another family in the same typographic family, such as Arial Narrow for
        // Arial, comes after the stand-ins.
        self.draw_stand_in(family, &drawn_with, (bold, italic), not_loaded)
            .or_else(|| self.symbol_stand_in(family, (bold, italic), named))
            .or_else(|| self.draw_face_name(family, (bold, italic), not_loaded, true))
            .or_else(|| {
                let font = self
                    .db
                    .query_typographic_with(name, bold, italic, |id, info| {
                        direct(name, id, info)
                    })?;
                self.chosen_own(font, family, (bold, italic), named)
            })
    }

    /// The face `font` that the database found for the requested `family`, or `None` when its
    /// family is one that the target lacks, which is missing, and no stand-in draws it.
    fn chosen_own(
        &self,
        font: FontId,
        family: &str,
        (bold, italic): (bool, bool),
        named: bool,
    ) -> Option<ChosenFace> {
        let info = self.db.info(font)?;
        if self.db.origin(font) != Some(FaceOrigin::Embedded)
            && self.environment.lacks(&info.family)
            && !self.added(&info.family)
            && !self.reference_stand_in(info)
        {
            return None;
        }
        let synthetic_bold = bold && info.light();
        let synthetic_italic = italic && !info.italic;
        let own = self.metrics(font)?;
        // Word's line for the family holds over its own file only where the document names the
        // family itself.
        let line = (self.line(family)).filter(|line| named && line.over_own_file);
        Some(ChosenFace {
            font,
            metrics: line.map_or(own, |line| apply_line(line, own)),
            synthetic_bold,
            synthetic_italic,
            stands_in: false,
        })
    }

    /// The target's own face that `font` lays out as, when its description gives it the layout
    /// of that face ([`FontChoice::described`]).
    fn exact_own_face(&self, font: FontId) -> Option<&OwnFace> {
        match self.described(font)? {
            Described::Exact { at, .. } => self.environment.faces().get(at),
            Described::Metrics { .. } | Described::OtherVersion { .. } => None,
        }
    }

    /// What the descriptions say of the layout of `font`, kept for each face. A face lays out as
    /// the target's own face of a family when its file is one of its description's, by its
    /// SHA-256, and the description has an entry from a check against that family whose items
    /// reach the layout level, or matches its metrics when its items reach the widths level with
    /// equal line metrics: as the own face of the entry's version, or else as a face of another
    /// version than the own face's.
    fn described(&self, font: FontId) -> Option<Described> {
        if let Some(known) = self.described.borrow().get(&font) {
            return known.clone();
        }
        let answer = self.describe(font);
        self.described.borrow_mut().insert(font, answer.clone());
        answer
    }

    /// What the descriptions say of the layout of `font` ([`FontChoice::described`]).
    fn describe(&self, font: FontId) -> Option<Described> {
        let info = self.db.info(font)?;
        let version = version_number(info.version.as_deref()?);
        let description = self.descriptions.iter().find(|description| {
            FamilyName::new(description.family_name.as_str()).is(&info.family)
                && description.version == version
        })?;
        let file = description.font(&info.subfamily)?;
        let (bytes, _) = self.db.data(font)?;
        if sha256(bytes) != file.sha256.as_str() {
            return None;
        }
        let mut metrics = None;
        let mut other = None;
        for entry in &description.compatible_with {
            match self.describe_entry(entry, &info.subfamily) {
                Some(exact @ Described::Exact { .. }) => return Some(exact),
                Some(found @ Described::Metrics { .. }) => {
                    metrics.get_or_insert(found);
                }
                Some(found @ Described::OtherVersion { .. }) => {
                    other.get_or_insert(found);
                }
                None => {}
            }
        }
        metrics.or(other)
    }

    /// Classifies one Compatifont `compatible_with` entry against the target's font environment.
    fn describe_entry(
        &self,
        entry: &compatifont::CompatibleWith,
        subfamily: &str,
    ) -> Option<Described> {
        if entry.basis != compatifont::Basis::Check {
            return None;
        }
        let level = entry.level()?;
        let exact_layout = level == Level::Layout;
        let exact_metrics = level == Level::Widths && line_metrics_equal(&entry.items);
        if !exact_layout && !exact_metrics {
            return None;
        }
        let style = entry
            .subfamilies
            .get(subfamily)
            .map_or(subfamily, String::as_str);
        let mut own = (self.environment.faces().iter().enumerate())
            .filter(|(_, own)| own_matches_entry(own, &entry.family_name, style));
        let made_for = entry.version.as_deref();
        if let Some((at, _)) = own
            .clone()
            .find(|(_, own)| Some(version_number(&own.version)) == made_for)
        {
            return Some(if exact_layout {
                Described::Exact {
                    at,
                    family: entry.family_name.clone(),
                }
            } else {
                Described::Metrics {
                    family: entry.family_name.clone(),
                }
            });
        }
        let (_, own) = own.next()?;
        Some(Described::OtherVersion {
            family: entry.family_name.clone(),
            made_for: made_for?.to_owned(),
            target: version_number(&own.version).to_owned(),
        })
    }

    /// The families that draw `family` in its place, best first: the family that the
    /// configuration names for it (`fonts.use`), or else F-Office's own rule
    /// ([`DRAWN_WITH`]), and the families that draw that one in turn, then the compatible fonts
    /// of the last family, as Compatifont ranks them for the target's version of it.
    fn drawn_with(&self, family: &str) -> Vec<String> {
        let mut drawn_with: Vec<String> = Vec::new();
        let mut last = family.to_owned();
        // A configuration that names families in a ring stops at the first family that comes
        // again.
        while let Some(next) = self.next_family(&last) {
            let again = |name: &String| FamilyName::new(name.as_str()).is(next);
            if FamilyName::new(family).is(next) || drawn_with.iter().any(again) {
                break;
            }
            drawn_with.push(next.to_owned());
            last = next.to_owned();
        }
        let version = self.target_version(&last);
        for candidate in compatifont::choose(&self.descriptions, &last, version) {
            let name = &candidate.description.family_name;
            if !(drawn_with.iter()).any(|other| FamilyName::new(other.as_str()).is(name)) {
                drawn_with.push(name.clone());
            }
        }
        drawn_with
    }

    /// The Compatifont family that draws `family` in its place where the fonts lack a face of
    /// `family` itself, whether or not they hold a face of that family yet: the first
    /// Compatifont family among the families that draw it ([`FontChoice::drawn_with`]), such
    /// as Tinos CF for Times New Roman, or Arimo CF for Helvetica, which Arial draws.
    pub(crate) fn stand_in_family(&self, family: &str) -> Option<String> {
        self.drawn_with(family)
            .into_iter()
            .find(|name| is_compatifont_stand_in(name))
    }

    /// Whether `font` is a configured, built-in, or Compatifont stand-in for `asked`.
    fn is_stand_in_for(&self, asked: &FamilyName, font: FontId) -> bool {
        let Some(info) = self.db.info(font) else {
            return false;
        };
        let used = FamilyName::new(&info.family);
        self.drawn_with(asked.as_str())
            .iter()
            .any(|candidate| used.is(candidate))
    }

    /// The family that draws `family` by the configuration (`fonts.use`) or else by
    /// F-Office's own rule ([`DRAWN_WITH`]).
    fn next_family(&self, family: &str) -> Option<&str> {
        (self.uses.iter())
            .find(|(of, _)| of.is(family))
            .map(|(_, uses)| uses.as_str())
            .or_else(|| {
                (DRAWN_WITH.iter())
                    .find(|(of, _)| FamilyName::from_static(of).is(family))
                    .map(|(_, uses)| *uses)
            })
    }

    /// The target's own face of `family`: its regular face, else its first face.
    fn target_own_face(&self, family: &str) -> Option<&OwnFace> {
        let faces =
            || (self.environment.faces().iter()).filter(|face| own_matches_family(face, family));
        faces()
            .find(|face| own_matches_entry(face, family, "Regular"))
            .or_else(|| faces().next())
    }

    /// The version of the target's own face of `family`, as Compatifont writes versions: of its
    /// regular face, else of its first face.
    fn target_version(&self, family: &str) -> Option<&str> {
        self.target_own_face(family)
            .map(|face| version_number(&face.version))
    }

    /// The `units_per_em` recorded for the target's own face of `family`, when its em grid
    /// differs from standard 2048-upem stand-ins.
    fn target_units_per_em(&self, family: &str) -> Option<u16> {
        self.target_own_face(family)
            .and_then(|face| face.units_per_em)
    }

    /// The line that Word gives `family` where the target's rule for stand-ins gives it one.
    fn line(&self, family: &str) -> Option<&WordLine> {
        (self.environment.line(family)).filter(|_| self.stand_in_lines.of_family(family))
    }

    fn permits_face(&self, info: &FaceInfo) -> bool {
        info.postscript_name
            .as_deref()
            .is_none_or(|name| self.environment.permits(name))
            || self.added(&info.family)
            || self.reference_stand_in(info)
    }

    /// Whether the configuration adds the family `family` to the fonts of Word's machine.
    fn added(&self, family: &str) -> bool {
        self.added_families.iter().any(|added| added.is(family))
    }

    /// Whether `info` is an exact target file listed by the target's font environment.
    fn is_target_file(&self, info: &FaceInfo) -> bool {
        info.version.as_deref().is_some_and(|version| {
            self.environment
                .is_target_file(&info.family, &info.subfamily, version)
        })
    }

    /// Whether a non-target-version duplicate `info` is shadowed by a target file of the same
    /// family and style already present in the database (outside `not_loaded`).
    fn shadowed_by_target_file(&self, info: &FaceInfo, not_loaded: &[FontId]) -> bool {
        if self.is_target_file(info) {
            return false;
        }
        let listed = self
            .environment
            .faces()
            .binary_search_by(|own| {
                (own.family.as_str(), own.style.as_str()).cmp(&(&info.family, &info.subfamily))
            })
            .is_ok();
        if !listed {
            return false;
        }
        self.db.faces().any(|(other_id, other)| {
            !not_loaded.contains(&other_id)
                && other.family == info.family
                && other.subfamily == info.subfamily
                && self.is_target_file(other)
        })
    }

    // A face of a family that a stand-in draws, such as Helvetica, which Word draws with
    // Arial, is permitted when the font environment lists it as the target's own.
    fn reference_stand_in(&self, info: &FaceInfo) -> bool {
        !self.environment.available().is_empty()
            && self.is_target_file(info)
            && !self.drawn_with(&info.family).is_empty()
    }

    /// The face that draws `family` in its place, of the first of the families `drawn_with`
    /// that the database has, among the faces other than `not_loaded`. Bold and italic beyond the
    /// chosen face's own style are synthetic, matching [`Self::chosen_own`] and
    /// [`Self::draw_face_name`].
    fn draw_stand_in(
        &self,
        family: &str,
        drawn_with: &[String],
        (bold, italic): (bool, bool),
        not_loaded: &[FontId],
    ) -> Option<ChosenFace> {
        let accept = |id, info: &FaceInfo| {
            !not_loaded.contains(&id) && !self.shadowed_by_target_file(info, not_loaded)
        };
        let font = drawn_with.iter().find_map(|other| {
            let other = FamilyName::new(other.as_str());
            self.db
                .query_with(&other, bold, italic, accept)
                .or_else(|| self.db.query_with(&other, false, false, accept))
        })?;
        let info = self.db.info(font)?;
        let own = self.metrics(font)?;
        let mut metrics = self.line(family).map_or(own, |line| apply_line(line, own));
        if let Some(target_em) = self.target_units_per_em(family)
            && target_em != metrics.units_per_em
        {
            metrics.target_units_per_em = Some(target_em);
        }
        Some(ChosenFace {
            font,
            metrics,
            synthetic_bold: bold && info.light(),
            synthetic_italic: italic && !info.italic,
            stands_in: true,
        })
    }

    /// The stand-in of the target's face that `name` names by its full or PostScript name, as
    /// the font environment records it. The run's bold and italic beyond the face's own are
    /// synthetic, as for the target's face found by that name. When `direct_only` is set, ASCII
    /// PostScript names (entries without a fixed style) wait until after `w:altName`.
    fn draw_face_name(
        &self,
        name: &str,
        (bold, italic): (bool, bool),
        not_loaded: &[FontId],
        direct_only: bool,
    ) -> Option<ChosenFace> {
        let face = self.environment.resolve_face_name(name)?;
        if direct_only && face.style.is_none() && name.is_ascii() {
            return None;
        }
        let style = face.style.map_or((bold, italic), |style| {
            (style.contains("Bold"), style.contains("Italic"))
        });
        let drawn_with = self.drawn_with(face.family);
        let chosen = self.draw_stand_in(face.family, &drawn_with, style, not_loaded)?;
        let info = self.db.info(chosen.font)?;
        Some(ChosenFace {
            synthetic_bold: bold && info.light(),
            synthetic_italic: italic && !info.italic,
            ..chosen
        })
    }

    /// The face metrics of `font` from its tables ([`metrics_of`]).
    fn metrics(&self, font: FontId) -> Option<FaceMetrics> {
        self.db.metrics(font).map(metrics_of)
    }
}

/// Whether `info` matches `name` directly by family name (name ID 1 or 16) or full name (name ID
/// 4), excluding PostScript-only matches (name ID 6), which resolve after `w:altName`.
fn matches_direct_name(name: &FamilyName, info: &FaceInfo) -> bool {
    info.family_names.iter().any(|n| name.is(n)) || info.full_names.iter().any(|n| name.is(n))
}

/// Whether `own` belongs to the legacy family `family`: either directly (`own.family == family`)
/// or under its typographic family (e.g. `("Aptos", "Display")` or `("Aptos", "Display Bold")`
/// for `"Aptos Display"`).
fn own_matches_family(own: &OwnFace, family: &str) -> bool {
    if own.family == family {
        return true;
    }
    let Some(suffix) = family
        .strip_prefix(&own.family)
        .and_then(|rest| rest.strip_prefix(' '))
    else {
        return false;
    };
    own.style == suffix
        || own
            .style
            .strip_prefix(suffix)
            .is_some_and(|rest| rest.starts_with(' '))
}

/// Whether `own` is the target face for legacy `(family, style)`: either directly
/// (`own.family == family && own.style == style`) or under its typographic family (e.g.
/// `("Aptos", "Display")` for `("Aptos Display", "Regular")`, or `("Arial", "Narrow Bold")` for
/// `("Arial Narrow", "Bold")`).
fn own_matches_entry(own: &OwnFace, family: &str, style: &str) -> bool {
    if own.family == family {
        return own.style == style;
    }
    let Some(suffix) = family
        .strip_prefix(&own.family)
        .and_then(|rest| rest.strip_prefix(' '))
    else {
        return false;
    };
    if style == "Regular" {
        own.style == suffix
    } else {
        own.style
            .strip_prefix(suffix)
            .and_then(|rest| rest.strip_prefix(' '))
            == Some(style)
    }
}

/// Whether every line-height item (`Group::Line`) in a Compatifont check matches.
fn line_metrics_equal(items: &std::collections::BTreeMap<Item, compatifont::ItemResult>) -> bool {
    Item::all()
        .filter(|item| item.group() == Group::Line)
        .all(|item| items.get(&item).is_some_and(|result| result.is_same()))
}

/// The face metrics of a face with the metrics `m` of its tables. A face without a `post` table
/// takes the underline of `UNDERLINE_WITHOUT_POST`, and one without an `OS/2` table the
/// strikeout of `STRIKEOUT_WITHOUT_OS2`.
fn metrics_of(m: &f_office_fonts::FontMetrics) -> FaceMetrics {
    let hhea_descent = u16::try_from(i32::from(m.hhea.descender).abs()).unwrap_or(0);
    let hhea_ascent = u16::try_from(m.hhea.ascender.max(0)).unwrap_or(0);
    let hhea_line =
        i32::from(m.hhea.ascender) - i32::from(m.hhea.descender) + i32::from(m.hhea.line_gap);
    // Without an OS/2 table, the line is the hhea line, and its top lies above the hhea
    // descent.
    let hhea_top = u16::try_from((hhea_line - i32::from(hhea_descent)).max(0)).unwrap_or(0);
    let (line_top, script_top) = m
        .os2
        .as_ref()
        .map_or((hhea_top, hhea_ascent), |os2| script_tops(os2, hhea_line));
    let em = i16::try_from(m.units_per_em).unwrap_or(i16::MAX);
    // A part of the em, which is no larger than the em.
    let part = |parts: i16| em / parts;
    let (underline_position, underline_thickness) = UNDERLINE_WITHOUT_POST;
    let (strikeout_position, strikeout_thickness) = STRIKEOUT_WITHOUT_OS2;
    FaceMetrics {
        units_per_em: m.units_per_em,
        hhea_ascender: m.hhea.ascender,
        hhea_descender: m.hhea.descender,
        hhea_line_gap: m.hhea.line_gap,
        descent: m.os2.as_ref().map_or(hhea_descent, line_descent),
        underline_position: m
            .underline
            .as_ref()
            .map_or(-part(underline_position), |u| u.position),
        underline_thickness: m
            .underline
            .as_ref()
            .map_or(part(underline_thickness), |u| u.thickness),
        strikeout_position: m
            .os2
            .as_ref()
            .map_or(part(strikeout_position), |os2| os2.strikeout.position),
        strikeout_thickness: m
            .os2
            .as_ref()
            .map_or(part(strikeout_thickness), |os2| os2.strikeout.thickness),
        superscript_offset: m.os2.as_ref().map_or(0, |os2| os2.superscript.y_offset),
        subscript_offset: m.os2.as_ref().map_or(0, |os2| os2.subscript.y_offset),
        superscript_size: m.os2.as_ref().map_or(0, |os2| os2.superscript.y_size),
        subscript_size: m.os2.as_ref().map_or(0, |os2| os2.subscript.y_size),
        line_top,
        script_top,
        east_asian: m.os2.as_ref().is_some_and(|os2| os2.east_asian),
        average_width: m.os2.as_ref().map_or(0, |os2| os2.average_width),
        target_units_per_em: None,
    }
}

/// The top of a font's line and its top without a line gap, above the baseline, for placing
/// superscripts: with `USE_TYPO_METRICS`, both are the typo ascender plus the typo line gap;
/// else the line's top is the larger of the `hhea` line (`hhea_line`) and the win line, less
/// `usWinDescent`, and the top without a gap is `usWinAscent`.
fn script_tops(os2: &Os2Metrics, hhea_line: i32) -> (u16, u16) {
    let clamp = |value: i32| u16::try_from(value.max(0)).unwrap_or(u16::MAX);
    if os2.use_typo_metrics {
        let top = clamp(i32::from(os2.typo.ascender) + i32::from(os2.typo.line_gap));
        return (top, top);
    }
    let (ascent, descent) = (i32::from(os2.win_ascent), i32::from(os2.win_descent));
    (
        clamp(hhea_line.max(ascent + descent) - descent),
        clamp(ascent),
    )
}

/// The depth that a line keeps below the baseline for a font: `usWinDescent`, or the typo
/// descender when the font sets `USE_TYPO_METRICS`.
fn line_descent(os2: &Os2Metrics) -> u16 {
    let typo = os2.typo.descender.unsigned_abs();
    if os2.use_typo_metrics {
        typo
    } else {
        os2.win_descent
    }
}

/// The SHA-256 of `bytes`, in lowercase hexadecimal, as Compatifont writes it.
fn sha256(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    digest
        .iter()
        .fold(String::with_capacity(digest.len() * 2), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// Whether `name` ends with the Compatifont stand-in suffix `" CF"` (ASCII case-insensitively).
fn has_cf_suffix(name: &str) -> bool {
    const CF_SUFFIX: &str = " CF";
    let Some(tail) = name
        .len()
        .checked_sub(CF_SUFFIX.len())
        .and_then(|start| name.get(start..))
    else {
        return false;
    };
    FamilyName::from_static(CF_SUFFIX).is(tail)
}

/// Whether `family` is a Compatifont stand-in family (such as `Arimo CF`, `Tinos CF`, or
/// `Gelasio CF`) rather than a user-facing Windows/Word font family.
#[must_use]
pub fn is_compatifont_stand_in(family: &str) -> bool {
    let trimmed = family.trim();
    if has_cf_suffix(trimmed) {
        return true;
    }
    KNOWN.iter().any(|description| {
        let name = description.family_name.trim();
        has_cf_suffix(name) && FamilyName::new(name).is(trimmed)
    })
}

/// Real Windows/Word font family names backed by a Compatifont `* CF` stand-in, derived directly
/// from the Compatifont registry (`compatifont::known()`), sorted alphabetically and deduplicated
/// case-insensitively.
#[must_use]
pub fn compatifont_word_families() -> Vec<String> {
    let mut seen: BTreeSet<FamilyName> = BTreeSet::new();
    for description in KNOWN.iter() {
        if !is_compatifont_stand_in(&description.family_name) {
            continue;
        }
        for entry in &description.compatible_with {
            let name = entry.family_name.trim();
            if !name.is_empty() {
                seen.insert(FamilyName::new(name));
            }
        }
    }
    seen.into_iter()
        .map(|name| name.as_str().to_owned())
        .collect()
}

#[cfg(test)]
mod tests;
