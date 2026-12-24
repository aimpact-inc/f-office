//! WordprocessingML: the DOCX model and Word's layout rules.
//!
//! This crate reads a DOCX package into a model, resolves styles and section settings, and
//! lays out pages by the rules that Word follows.

#![deny(clippy::float_arithmetic)]

mod art_pictures;
mod authors;
pub mod blank;
mod block_formats;
mod body;
mod buffers;
mod cascade;
mod character_class;
mod chart;
mod comments;
pub mod configuration;
mod dates;
mod editable_layout;
mod embedded_fonts;
mod enumerations;
pub mod fields_eval;
mod floating;
mod font_choice;
mod grid;
mod image_loader;
mod incremental;
mod kinds;
mod kinsoku;
mod layout;
mod lengths;
mod lines;
mod math;
mod metafile;
mod mode;
mod note_setup;
mod ns;
mod numbering;
mod numbers;
pub mod on_off;
pub mod package_check;
mod params;
mod part_names;
mod parts;
mod pass_loop;
pub mod patch;
mod picture;
#[cfg(feature = "development")]
pub mod profile;
#[cfg(not(feature = "development"))]
mod profile;
mod properties;
mod props;
#[cfg(feature = "development")]
pub mod quirks;
#[cfg(not(feature = "development"))]
mod quirks;
mod read_again;
mod reader;
mod reference_check;
mod revisions;
mod shown_map;
mod smartart;
mod source_span;
mod source_tree;
mod sources;
mod styles;
mod table;
mod tabs;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod text;
mod text_addresses;
mod text_blocks;
mod text_links;
mod text_map;
mod text_source;
pub mod timing;
mod toc_links;
pub mod transaction;
mod vml;
pub mod warnings;
mod web_settings;
mod work;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use f_office_fonts::{
    FamilyName, FontId, Ligature, OutlineError, ShapeFailure, ShapeRequest, ShapedGlyph,
};
use f_office_opc::{Package, Relationship};
use f_office_paint::{DisplayList, Image, ImageFormat, InkConversion};
use f_office_units::Length;
use f_office_xml::Document;

pub use crate::editable_layout::{
    DirtyPage, EditFailure, EditableLayoutEngine, IncrementalEditUpdate,
};
pub use crate::font_choice::{compatifont_word_families, is_compatifont_stand_in};
use crate::image_loader::PackageImageLoader;
pub use crate::incremental::{IncrementalLayout, LayoutStep, PreparedDocx};
pub use crate::text_map::TextMapDelta;
#[cfg(feature = "work-counters")]
pub use crate::work::{LayoutWork, layout_work};
pub use f_office_hyphenate::{
    HyphenationPatterns, Language as HyphenationLanguage, LoadError as HyphenationLoadError,
};

use crate::body::{Block, Body, ParagraphIds, References, Sections, read_header_story};
use crate::layout::{Context, EarlierPass, Layout, PartStory, Pass, SectionLayout, Stories};
use crate::note_setup::NotePosition;
use crate::numbering::Numbering;
use crate::parts::{Reading, Role};
use crate::pass_loop::{PassDecision, PassLoop};
use crate::reader::LastShared;
use crate::reader::settings::ReaderSettings;
use crate::styles::{FontTable, Settings, Styles, Theme};
use crate::text::Shaper;

/// The font metrics that layout needs, in font units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FaceMetrics {
    /// Units per em.
    pub units_per_em: u16,
    /// `hhea` ascender.
    pub hhea_ascender: i16,
    /// `hhea` descender, negative below the baseline.
    pub hhea_descender: i16,
    /// `hhea` line gap.
    pub hhea_line_gap: i16,
    /// The depth of a line below the baseline, positive: `OS/2` `usWinDescent`, or the typo
    /// descender when the font sets `USE_TYPO_METRICS` and that descender is smaller.
    pub descent: u16,
    /// `post` underline position, negative below the baseline.
    pub underline_position: i16,
    /// `post` underline thickness.
    pub underline_thickness: i16,
    /// `OS/2` `yStrikeoutPosition`, the top of the strikeout stroke above the baseline.
    pub strikeout_position: i16,
    /// `OS/2` `yStrikeoutSize`.
    pub strikeout_thickness: i16,
    /// `OS/2` `ySuperscriptYOffset`, how far the font raises a superscript, or 0 when the font
    /// does not say.
    pub superscript_offset: i16,
    /// `OS/2` `ySubscriptYOffset`, how far the font lowers a subscript, or 0 when the font
    /// does not say.
    pub subscript_offset: i16,
    /// `OS/2` `ySuperscriptYSize`, the size of a superscript, or 0 when the font does not say.
    pub superscript_size: i16,
    /// `OS/2` `ySubscriptYSize`, the size of a subscript, or 0 when the font does not say.
    pub subscript_size: i16,
    /// The height of the font's line above the baseline, with which a superscript can align
    /// its top: the larger of the `hhea` line (ascender minus descender plus line gap) and the
    /// win line (`usWinAscent` plus `usWinDescent`), less `usWinDescent`; or the typo ascender
    /// plus the typo line gap when the font sets `USE_TYPO_METRICS`; or, for a font without an
    /// `OS/2` table, the `hhea` ascender plus the line gap. With [`Self::descent`], it makes
    /// the line of `quirks::LineHeight::TakesTallerLine`.
    pub line_top: u16,
    /// The top of the font above the baseline without a line gap: `usWinAscent`, or the typo
    /// ascender plus the typo line gap when the font sets `USE_TYPO_METRICS`.
    pub script_top: u16,
    /// Whether the font is made for East Asian text, as its `OS/2` code pages say. Word gives
    /// such a font's lines 0.3 of its height more, half above the text and half below.
    pub east_asian: bool,
    /// `OS/2` `xAvgCharWidth`, the average width of the font's characters, or 0 for a font
    /// without an `OS/2` table. It sets the factor with which some targets draw the glyphs of
    /// a run with a character scale.
    pub average_width: i16,
    /// The target face's `head.unitsPerEm` when a stand-in face normalized to a different
    /// `units_per_em` (such as 2048 for 256- or 1024-upem East Asian fonts) stands in for it.
    /// `None` when the face's own `units_per_em` is the target's.
    pub target_units_per_em: Option<u16>,
}

impl FaceMetrics {
    /// The `units_per_em` granularity used for target-level unit rounding (`east_asian_room`,
    /// `SyntheticBoldWidth::CountsAFontUnit`, and `whole_line`): the target face's recorded
    /// `units_per_em` when a stand-in normalized to a different em grid draws it, else the face's
    /// own `units_per_em`.
    #[must_use]
    pub(crate) const fn layout_units_per_em(&self) -> u16 {
        match self.target_units_per_em {
            Some(em) if em > 0 => em,
            _ => self.units_per_em,
        }
    }
}

/// A face that the caller chose for a family, with the metrics that layout uses for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChosenFace {
    /// The font that draws the glyphs.
    pub font: FontId,
    /// The metrics for line heights and decorations. They are usually the font's own, but a
    /// caller that draws a missing font with another one can give the missing font's metrics.
    pub metrics: FaceMetrics,
    /// Whether bold was asked for and the family has no bold face, so that the regular face
    /// stands in and Word makes the bold itself.
    pub synthetic_bold: bool,
    /// Whether italic was asked for and the family has no italic face, so that the upright
    /// face stands in and the target slants it.
    pub synthetic_italic: bool,
    /// Whether the caller draws the family with a face of another family, as a stand-in for a
    /// font that it lacks. Layout reads it only for the warning of a substituted font.
    pub stands_in: bool,
}

/// Which table of a face gives a pair of a kerned run its value; the target's
/// `KerningTableRead` chooses it by the document's mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KerningTable {
    /// The face's kerning source: the `kern` feature of `GPOS` where the face has one, and its
    /// `kern` table otherwise.
    FaceSource,
    /// The face's `kern` table alone: no pair of a face without one.
    KernTable,
    /// The `kern` feature of `GPOS` alone: no pair of a face without one, whatever its `kern`
    /// table holds.
    KernFeature,
}

/// One command of a glyph's outline in whole font units, with y growing upwards from the
/// baseline, as [`Fonts::outline`] gives it. A curve or line starts at the end point of the
/// command before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineCommand {
    /// Starts a contour at the point.
    MoveTo([i32; 2]),
    /// Draws a line to the point.
    LineTo([i32; 2]),
    /// Draws a quadratic curve through the control point to the end point.
    QuadTo([i32; 2], [i32; 2]),
    /// Draws a cubic curve through two control points to the end point.
    CubicTo([i32; 2], [i32; 2], [i32; 2]),
    /// Closes the contour.
    Close,
}

/// The font services that layout needs. Choosing the font for a name is the caller's job; a
/// family is a [`FamilyName`], which compares names as Word does.
pub trait Fonts {
    /// Returns the face for a family and style, if the caller has one.
    fn face(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<ChosenFace>;
    /// Returns the face for a family that stands for another font name, such as the first
    /// font of a name that lists fonts. Word lays out such a face with the font's own line
    /// metrics, so a caller that gives other line metrics for a family in `face` leaves them
    /// out here when it has the font's own file.
    fn substitute(&self, family: &FamilyName, bold: bool, italic: bool) -> Option<ChosenFace> {
        self.face(family, bold, italic)
    }
    /// Returns the target's observed family substitute for a missing requested name.
    /// The document's alternate is tried first.
    fn family_substitute(
        &self,
        family: &FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<ChosenFace> {
        let _ = (family, bold, italic);
        None
    }
    /// Returns the family name that the target substitutes for a missing `family`
    /// ([`Self::family_substitute`]), for on-demand font loaders.
    fn family_substitute_name(&self, family: &FamilyName) -> Option<FamilyName> {
        let _ = family;
        None
    }
    /// Returns additional family names tried on behalf of `family` when `family` itself is absent,
    /// such as the drawing family of a symbol stand-in (`"Noto Symbols CF"`) or the base family of
    /// a full or PostScript face name (`"Arial Bold"` -> `"Arial"`), for on-demand font loaders.
    fn tried_stand_ins(&self, family: &FamilyName) -> Vec<FamilyName> {
        let _ = family;
        Vec::new()
    }
    /// Returns the family that the target's font mapper gives a metafile font of the family
    /// `family` when the target lacks that family, by the font's character set (`lfCharSet`)
    /// and pitch and family (`lfPitchAndFamily`). A caller that does not know keeps this
    /// default, and the family's name then takes the faces that a run's text would take.
    fn metafile_face(
        &self,
        family: &FamilyName,
        charset: u8,
        pitch_and_family: u8,
    ) -> Option<FamilyName> {
        let _ = (family, charset, pitch_and_family);
        None
    }
    /// Returns a face of the caller's fonts that has a glyph for `ch`, which the target draws
    /// with a face of `family`, when the target has that family and the caller has no face of
    /// it. `like` is the classification of the face that lacks the character; a face of its
    /// PANOSE class comes first. Text of the East Asian slot (`east_asian`) takes only a face
    /// made for East Asian text. A caller that does not know keeps this default, and the
    /// character then shows the missing glyph, as when the target lacks the family too.
    fn glyph_stand_in(
        &self,
        family: &FamilyName,
        ch: char,
        (like, east_asian): (Option<f_office_fonts::FaceClassification>, bool),
        (bold, italic): (bool, bool),
    ) -> Option<ChosenFace> {
        let _ = (family, ch, like, east_asian, bold, italic);
        None
    }
    /// Returns the glyph for a character.
    fn glyph(&self, font: FontId, ch: char) -> Option<u32>;
    /// Returns the advance width of a glyph in font units.
    fn advance(&self, font: FontId, glyph: u32) -> Option<u16>;
    /// Returns the vertical origin Y coordinate of a glyph in font units above the horizontal
    /// baseline (`VORG` or `glyf` `yMax + vmtx` `topSideBearing`), when the font carries vertical
    /// metrics; else nothing.
    fn vertical_origin_y(&self, font: FontId, glyph: u32) -> Option<i16> {
        let _ = (font, glyph);
        None
    }
    /// Returns the pair kerning between two glyphs in font units from the table `table`,
    /// negative to move closer. The default means no pair kerning known: 0 for every pair.
    fn kerning(&self, font: FontId, left: u32, right: u32, table: KerningTable) -> i32 {
        let _ = (font, left, right, table);
        0
    }
    /// Returns where the pair kerning of a font comes from. A caller that does not know keeps
    /// this default, so that the font counts as a legacy-kern face.
    fn kerning_source(&self, font: FontId) -> f_office_fonts::KerningSource {
        let _ = font;
        f_office_fonts::KerningSource::KernTable
    }
    /// Returns the standard ligatures of a sequence of glyphs in one font, in order and
    /// without overlaps. The default means no standard ligatures known: none.
    fn ligatures(&self, font: FontId, glyphs: &[u32]) -> Vec<Ligature> {
        let _ = (font, glyphs);
        Vec::new()
    }
    /// Returns the figure-form substitute of `glyph` under `spacing` (`pnum`/`tnum`) and `form`
    /// (`lnum`/`onum`), or `None` when unchanged.
    fn figure_glyph(
        &self,
        font: FontId,
        glyph: u32,
        spacing: f_office_fonts::NumberSpacing,
        form: f_office_fonts::NumberForm,
    ) -> Option<u32> {
        let _ = (font, glyph, spacing, form);
        None
    }
    /// Returns the glyphs of a text of a shaped script by the layout tables of a font, in
    /// the order of the text.
    ///
    /// # Errors
    ///
    /// Returns the cause when the caller cannot shape the text; layout then draws each
    /// character with the glyph of the font's character map. A caller without a shaper
    /// keeps this default.
    fn shape(
        &self,
        font: FontId,
        request: &ShapeRequest<'_>,
    ) -> Result<Vec<ShapedGlyph>, ShapeFailure> {
        let _ = (font, request);
        Err(ShapeFailure::NoShaper)
    }
    /// Whether `font` contains OpenType color glyph tables (`COLR`, `CBDT`, or `sbix`).
    fn has_color_glyphs(&self, font: FontId) -> bool {
        let _ = font;
        false
    }
    /// Returns the OpenType color glyph representation of `glyph` in `font` at `ppem` pixels per
    /// em, or `None` when the glyph is monochrome or unsupported.
    fn color_glyph(
        &self,
        font: FontId,
        glyph: u32,
        ppem: u16,
    ) -> Option<f_office_fonts::ColorGlyph> {
        let _ = (self.has_color_glyphs(font), glyph, ppem);
        None
    }
    /// Returns the font files that did not load when the caller chose one of their faces, so
    /// that those faces counted as missing, for the layout's warnings. A caller whose faces
    /// always load keeps this default.
    fn files_not_read(&self) -> Vec<f_office_fonts::FileNotRead> {
        Vec::new()
    }
    /// Returns the family name of a font, for the warning of a substituted font. A caller that
    /// does not know keeps this default.
    fn family_name(&self, font: FontId) -> Option<String> {
        let _ = font;
        None
    }
    /// Returns the family whose layout a font has, for the rules that choose a face for a
    /// character by the family of its run's face: the target's family that an exact open font
    /// extends, such as Times New Roman for an open font made for it, and else the font's own
    /// family name. A caller that does not know keeps this default, the family name.
    fn layout_family(&self, font: FontId) -> Option<String> {
        self.family_name(font)
    }
    /// Returns the version of a font, such as "7.06.1", for the warning of a substituted font. A
    /// caller that does not know keeps this default.
    fn face_version(&self, font: FontId) -> Option<String> {
        let _ = font;
        None
    }
    /// Returns how the layout of `font` stands to the requested family `asked`, for the warning
    /// of a substituted font. A caller that does not know keeps this default.
    fn substitute_layout(&self, asked: &FamilyName, font: FontId) -> SubstituteLayout {
        let _ = (asked, font);
        SubstituteLayout::Widths
    }
    /// Returns the classification of a font in its `OS/2` table, by which the target chooses
    /// a face for a character that the font lacks. A caller that does not know keeps this
    /// default, and such a font counts as a roman face without an East Asian code page.
    fn classification(&self, font: FontId) -> Option<f_office_fonts::FaceClassification> {
        let _ = font;
        None
    }
    /// Returns the PostScript name and the version string of a font when it is the target's
    /// own face, as the target's font environment says; else nothing. The measured device
    /// widths of a target hold for that face only.
    fn target_face(&self, font: FontId) -> Option<(String, String)> {
        let _ = font;
        None
    }
    /// Returns the advance of a glyph in whole pixels at `ppem` pixels per em, as bi-level
    /// rendering with the font's TrueType instructions gives it, when the caller can hint the
    /// font; else nothing.
    fn bi_level_advance(&self, font: FontId, glyph: u32, ppem: u16) -> Option<i32> {
        let _ = (font, glyph, ppem);
        None
    }
    /// Returns the device width of a glyph in whole dots at `ppem` device dots per em, as
    /// the font's TrueType instructions give it in the interpreter's device-width mode, when
    /// the caller can run them; else nothing.
    fn device_width(&self, font: FontId, glyph: u32, ppem: u16) -> Option<i32> {
        let _ = (font, glyph, ppem);
        None
    }
    /// Returns the largest height above the baseline and the largest depth below it, in
    /// pixels and with the signs that the font stores (`yMax` and `yMin`), that a font's
    /// `VDMX` table gives at `pels` pixels per em, when it has a group that Windows reads for
    /// square pixels and that lists `pels`; else nothing.
    fn device_heights(&self, font: FontId, pels: u16) -> Option<(i16, i16)> {
        let _ = (font, pels);
        None
    }
    /// Returns the lowest and the highest point of a glyph's outline, its ink, in font units
    /// with y growing upwards from the baseline, when the outline has contours; nothing for an
    /// outline without contours, such as a space's. A caller that gives no ink keeps the
    /// default, nothing, as for the other measures of this trait, and the layout falls back.
    ///
    /// # Errors
    ///
    /// Returns why the caller has no outline of the glyph, such as a font of bitmaps only;
    /// the layout then falls back for that glyph and warns once for each font and cause
    /// ([`Warning::InkNotMeasured`]).
    fn ink(&self, font: FontId, glyph: u32) -> Result<Option<(i32, i32)>, OutlineError> {
        let _ = (font, glyph);
        Ok(None)
    }
    /// Returns the outline of a glyph in whole font units, with y growing upwards from the
    /// baseline; a glyph without contours, such as a space, has an empty outline.
    ///
    /// # Errors
    ///
    /// Returns why the caller has no outline of the glyph. A caller that gives no outlines
    /// keeps the default, [`OutlineError::NoOutlines`], and the layout leaves out what it would
    /// draw with them.
    fn outline(&self, font: FontId, glyph: u32) -> Result<Vec<OutlineCommand>, OutlineError> {
        let _ = (font, glyph);
        Err(OutlineError::NoOutlines)
    }
    /// Returns the constants of the font's `MATH` table that place the limits of an n-ary
    /// operator in a display, when the font has them; else nothing.
    fn math_limits(&self, font: FontId) -> Option<f_office_fonts::MathLimits> {
        let _ = font;
        None
    }
    /// Returns the constants of the font's `MATH` table that place the root sign, the bar and
    /// the degree of a radical, when the font has them; else nothing.
    fn math_radical(&self, font: FontId) -> Option<f_office_fonts::MathRadical> {
        let _ = font;
        None
    }
    /// Returns the constants of the font's `MATH` table that place an overbar and an underbar,
    /// when the font has them; else nothing.
    fn math_bars(&self, font: FontId) -> Option<f_office_fonts::MathBars> {
        let _ = font;
        None
    }
    /// Returns the constants of the font's `MATH` table that place a skewed fraction's
    /// numerator and denominator, when the font has them; else nothing.
    fn math_skewed_fraction(&self, font: FontId) -> Option<f_office_fonts::MathSkewedFraction> {
        let _ = font;
        None
    }
    /// Returns the ink gap minimums of the font's `MATH` table for lower and upper limits, when
    /// the font has them; else nothing.
    fn math_limit_gaps(&self, font: FontId) -> Option<f_office_fonts::MathLimitGaps> {
        let _ = font;
        None
    }
    /// Returns the glyph that a display draws for an n-ary operator's glyph, its first
    /// vertical variant at least as tall as the font's `MATH` table asks, when the font has
    /// one; else nothing.
    fn display_variant(&self, font: FontId, glyph: u32) -> Option<u32> {
        let _ = (font, glyph);
        None
    }
    /// Returns the first vertical variant of a glyph in the font's `MATH` table whose height
    /// is at least `least` font units, with `true`, or else its tallest variant, with `false`,
    /// when the font has vertical variants of the glyph; else nothing.
    fn vertical_variant(&self, font: FontId, glyph: u32, least: i32) -> Option<(u32, bool)> {
        let _ = (font, glyph, least);
        None
    }
    /// Returns the constants of the font's `MATH` table that choose and place an accent, when
    /// the font has them; else nothing.
    fn math_accent(&self, font: FontId) -> Option<f_office_fonts::MathAccent> {
        let _ = font;
        None
    }
    /// Returns the constants of the font's `MATH` table that place a grouping character and its
    /// base, when the font has them; else nothing.
    fn math_stretch_stack(&self, font: FontId) -> Option<f_office_fonts::MathStretchStack> {
        let _ = font;
        None
    }
    /// Returns the top accent attachment of a glyph in font units, from the font's `MATH`
    /// table, when the table lists the glyph; else nothing.
    fn top_accent_attachment(&self, font: FontId, glyph: u32) -> Option<i32> {
        let _ = (font, glyph);
        None
    }
    /// Returns the variants and the glyph assembly of a glyph in the font's `MATH` table along
    /// `direction`, when the table makes the glyph larger along it; else nothing.
    fn glyph_construction(
        &self,
        font: FontId,
        glyph: u32,
        direction: f_office_fonts::StretchDirection,
    ) -> Option<f_office_fonts::GlyphConstruction> {
        let _ = (font, glyph, direction);
        None
    }
    /// Returns the flattened form of an accent's glyph, which the font's `flac` feature puts in
    /// its place, when the feature changes it; else nothing.
    fn flattened_accent(&self, font: FontId, glyph: u32) -> Option<u32> {
        let _ = (font, glyph);
        None
    }
    /// Returns the dotless form of a letter's glyph, which the font's `dtls` feature puts in its
    /// place under an accent, when the feature changes it; else nothing.
    fn dotless_form(&self, font: FontId, glyph: u32) -> Option<u32> {
        let _ = (font, glyph);
        None
    }
    /// Returns the italic correction of a glyph in font units, from the font's `MATH` table,
    /// when the table lists the glyph; else nothing.
    fn italic_correction(&self, font: FontId, glyph: u32) -> Option<i32> {
        let _ = (font, glyph);
        None
    }
    /// Returns the space that the font's `MATH` table leaves after a script
    /// (`SpaceAfterScript`) in font units, when the font has the table; else nothing.
    fn space_after_script(&self, font: FontId) -> Option<i32> {
        let _ = font;
        None
    }
    /// Returns the kern of a corner of a glyph at a height in font units from the glyph's
    /// baseline, from the font's `MATH` table (`MathKernInfo`), in font units, when the table
    /// lists the corner; else nothing.
    fn math_kern(
        &self,
        font: FontId,
        glyph: u32,
        corner: f_office_fonts::MathCorner,
        height: i32,
    ) -> Option<i32> {
        let _ = (font, glyph, corner, height);
        None
    }
    /// Returns the script glyph of a glyph, which the font's `ssty` feature puts in its place
    /// in a script or a script of a script, when the feature changes it; else nothing.
    fn script_glyph(
        &self,
        font: FontId,
        glyph: u32,
        level: f_office_fonts::ScriptLevel,
    ) -> Option<u32> {
        let _ = (font, glyph, level);
        None
    }
}

/// Why a document could not be laid out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The package could not be read.
    Package(f_office_opc::Error),
    /// A part is not valid XML.
    Xml(f_office_xml::Error),
    /// A required part is missing.
    MissingPart(String),
    /// The main document has no body.
    NoBody,
    /// The configuration or the target's profile does not read.
    Configuration(configuration::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Package(_) => f.write_str("the package could not be read"),
            Self::Xml(_) => f.write_str("a part is not valid XML"),
            Self::MissingPart(name) => write!(f, "missing part {name}"),
            Self::NoBody => f.write_str("the document has no body"),
            Self::Configuration(_) => {
                f.write_str("the configuration or the target's profile does not read")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Package(error) => Some(error),
            Self::Xml(error) => Some(error),
            Self::Configuration(error) => Some(error),
            Self::MissingPart(_) | Self::NoBody => None,
        }
    }
}

pub use art_pictures::{
    ART_PICTURES_BYTE_LIMIT, ART_PICTURES_CLIP_DEPTH_LIMIT, ART_PICTURES_COMMAND_LIMIT,
    ART_PICTURES_REACH_LIMIT, ART_PICTURES_SHAPE_LIMIT, ART_PICTURES_SIZE_LIMIT, ArtPictures,
    ArtPicturesError, ArtPicturesFault,
};
pub use block_formats::{
    BlockFormat, BlockFormats, BorderLine, BorderSide, CellFormat, FieldKind, FontLook,
    FormattedBlock, Indent, ListItem, ParagraphFormat, ParagraphLook, Spacing, TableFormat,
    TextSpan, read_block_formats,
};
pub use body::ParagraphId;
pub use body::links::LinkTarget;
pub use comments::CommentInfo;
pub use configuration::{
    Configuration, NumberSeparators, NumberSeparatorsError, PageOffset, PageOffsetError, Printer,
    Target,
};
pub use dates::DateTime;
pub(crate) use font_choice::FontChoice;
pub use grid::{EdgeCheck, FixedPlace, ObjectStart};
pub use layout::{
    AlignedParts, BaselineForm, CellEdgeParts, CellFrame, CellPlace, CheckpointDisabled,
    ContentKind, DrawnGlyph, FastPathBailout, FirstItem, LineArea, LineStory, LineText,
    LineTextEnd, LineTurn, PlacedLine, ReflowReason, StepsStart, StoryPart, TableColumns,
    TextCluster,
};
pub use lines::{EndHyphen, Fit, Step};
pub use props::{
    Alignment, BorderStyle, DashStyle, Depth, Gap, HighlightColor, LineSpacing, LineStyle, Relief,
    Strike, Underline, VerticalAlign,
};
pub use revisions::{MarkupMode, PageBox, Revision, RevisionKind};
pub use shown_map::ShownMap;
pub use sources::{
    Container, ContainerKind, ContainerPath, ParagraphSource, RowSource, SourceIndex, StoryKey,
    TableSource,
};
pub use table::Merge;
pub use text_blocks::{Address, AddressError, AddressStep, TextBlock, TextBlockKind};
pub use text_map::{
    ParagraphHead, StoryBookmark, StoryLink, StoryParagraph, TextLine, TextMap, TextStory,
};
pub use text_source::{Affinity, SourcePosition, TextSourceMap};
pub use warnings::{
    ChartReason, Drawing, DrawingMlFeature, DrawingMlWarning, Feature, FontOutcome, FontRecord,
    GroupTransform, Limit, MetafileRecordType, MetafileWarning, NoteKind, ReadAs, Reason,
    SubstituteLayout, SvgWarning, UnicodeBlock, ValuePlace, Warned, Warning, Warnings,
};

/// The layout's own choices: the choices of `f_office::Options` that the layout reads, which
/// `f_office::Document::open` copies in, and the switch for the device's places, which only the
/// suite sets (`f_office::suite::open_with_device_places`). The default lays out for the base
/// target with its defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// The time that `DATE` and `TIME` fields show, or none for the results that the file
    /// stores (`f_office::Options::now`).
    pub now: Option<DateTime>,
    /// The name of the document's file, which `FILENAME` fields show, or none for the results
    /// that the file stores (`f_office::Options::file_name`).
    pub file_name: Option<String>,
    /// The configuration, whose target's profile the layout and the output stage read
    /// (`f_office::Options::configuration`).
    pub configuration: Configuration,
    /// The development override, after the configuration (`f_office::Options::overrides`).
    #[cfg(feature = "development")]
    pub overrides: profile::Overrides,
    /// The development override of a test, after the configuration.
    #[cfg(all(test, not(feature = "development")))]
    pub(crate) overrides: profile::Overrides,
    /// Whether every glyph goes to its place on the layout device, without the PDF writer's
    /// adjustments, for a tool that measures those places. `false`, the default, draws the
    /// writer's places, as every page that the suite compares does.
    pub device_places: bool,
    /// How tracked changes and comments are displayed during layout (defaults to
    /// [`MarkupMode::NoMarkup`]).
    pub markup_mode: MarkupMode,
    /// The hyphenation patterns of the languages that automatic hyphenation may break
    /// (`f_office::Options::hyphenation_patterns`). The default holds the languages that the
    /// build embeds.
    pub hyphenation_patterns: HyphenationPatterns,
}

/// Lays out a DOCX package into pages with the fonts `fonts` and the pictures of the art page
/// borders `art`, with the warnings of what the layout left out or drew in another way than the
/// file asks.
///
/// # Errors
///
/// Returns an error when the package or one of its parts cannot be read.
pub fn layout(
    package: &Package,
    (fonts, art): (&dyn Fonts, &ArtPictures),
    options: &Options,
) -> Result<Warned<DisplayList>, Error> {
    layout_with_fonts(package, (fonts, art), options)
        .map(|warned| warned.map(|laid_out| laid_out.list))
}

/// What [`layout_lines`] gives: the pages, the lines that the last pass placed, the text blocks
/// of the body with the pages of those lines, and the target's PDF writer.
#[derive(Clone, Debug)]
pub struct LaidOut {
    /// The pages.
    pub list: DisplayList,
    /// The upright lines of the body, the headers and the footers, in table cells too, that the
    /// last pass placed. The turned lines, such as those of a cell with a turned text direction,
    /// are the text map's own.
    pub lines: Vec<PlacedLine>,
    /// The paragraphs and tables of the body in order, with the pages of their lines.
    pub text_blocks: Vec<TextBlock>,
    /// What the text map of the lines needs besides them, the turned lines too.
    pub text_map: TextMap,
    /// The widths of the grid columns that the last pass gave each table of the body.
    pub tables: Vec<TableColumns>,
    /// The PDF writer of the configuration's target, which writes the pages.
    pub writer: f_office_paint::Writer,
    /// Deduplicated per-family font resolution records observed during layout.
    pub font_records: Vec<FontRecord>,
    /// Shallow snapshot of the font database (including any document-embedded fonts) that
    /// produced `list`, so PDF writers and rasterizers always match its `FontId`s.
    pub fonts: f_office_fonts::FontDb,
    /// Tracked revisions collected from the document before layout projection.
    pub revisions: Vec<Revision>,
    /// Comments collected from `comments.xml`, `commentsExtended.xml`, and `document.xml` anchors.
    pub comments: Vec<CommentInfo>,
    /// Formatted page number text of each laid-out page in 0-based page order, respecting
    /// section restarts, page number formats, and chapter prefixes.
    pub page_numbers: Vec<String>,
    /// Formatted page number text recorded during layout for each bookmark.
    pub bookmark_pages: std::collections::BTreeMap<String, String>,
}

/// The first warnings of a package's layout: one for each entry that the package skips as
/// equivalent to another.
fn equivalent_entries(package: &Package) -> Warnings {
    let mut warnings = Warnings::new();
    for entry in package.equivalent_entries() {
        warnings.push(Warning::PartSkipped {
            part: f_office_warnings::Name::new(entry),
            reason: Reason::Equivalent,
        });
    }
    warnings
}

/// Lays out a DOCX package into pages as [`layout()`] does, with the faces of `fonts` that the
/// configuration's target permits, and also gives the lines that the last pass placed, the text
/// blocks of the body and the target's PDF writer.
///
/// # Errors
///
/// Returns an error when the configuration does not resolve, or the package or one of its parts
/// cannot be read.
pub fn layout_lines(
    package: &Package,
    (fonts, art): (&f_office_fonts::FontDb, &ArtPictures),
    options: &Options,
) -> Result<Warned<LaidOut>, Error> {
    let profile = options.profile().map_err(Error::Configuration)?;
    let parsed = ParsedDocx::parse(package, options, &profile)?;
    let effective = parsed
        .embedded_fonts
        .as_ref()
        .map_or_else(|| fonts.clone(), |embedded| fonts.with_embedded(embedded));
    // The fonts that the target lacks are missing for it, also where the caller has them.
    let laid_out = {
        let font_choice = FontChoice::of(&effective, &profile);
        let laid_out = lay_out_parsed(package, parsed, (&font_choice, art), &profile)?;
        // A symbol stand-in face's runs take the face that draws it, which the caller's fonts hold.
        laid_out.map(|laid_out| LaidOut {
            list: font_choice.draw_symbol_stand_ins(laid_out.list),
            ..laid_out
        })
    };
    Ok(laid_out.map(|laid_out| LaidOut {
        fonts: effective,
        ..laid_out
    }))
}

/// Lays out a DOCX package as [`layout_lines`] does, with the fonts `fonts` as they are.
///
/// # Errors
///
/// As [`layout_lines`].
pub(crate) fn layout_with_fonts(
    package: &Package,
    (fonts, art): (&dyn Fonts, &ArtPictures),
    options: &Options,
) -> Result<Warned<LaidOut>, Error> {
    let profile = options.profile().map_err(Error::Configuration)?;
    let parsed = ParsedDocx::parse(package, options, &profile)?;
    lay_out_parsed(package, parsed, (fonts, art), &profile)
}

/// What [`read_unlaid`] gives: the paragraphs and tables of the body, the tracked revisions and
/// the comments of a DOCX package, read without the layout and so without fonts. No text block
/// has pages, and no revision or comment has boxes.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Unlaid {
    /// The paragraphs and tables of the body in order, without pages.
    pub text_blocks: Vec<TextBlock>,
    /// Tracked revisions, without boxes.
    pub revisions: Vec<Revision>,
    /// Comments, without boxes.
    pub comments: Vec<CommentInfo>,
}

/// Reads a DOCX package as [`layout_lines`] does, up to the layout, and gives what a reader of
/// the document lists without it, with the warnings of the reading.
///
/// # Errors
///
/// Returns an error when the configuration does not resolve, or the package or one of its parts
/// cannot be read.
pub fn read_unlaid(package: &Package, options: &Options) -> Result<Warned<Unlaid>, Error> {
    let profile = options.profile().map_err(Error::Configuration)?;
    let parsed = ParsedDocx::parse(package, options, &profile)?;
    let toc = parsed.body.table_of_contents.as_ref();
    let text_blocks = text_blocks::text_blocks(&parsed.body.blocks, &[], (&parsed.styles, toc));
    // Without lines, the text map gives no boxes.
    let text_map = TextMap::default();
    let markup_mode = parsed.reader.effective_markup_mode();
    let revisions = revisions::resolve(parsed.revisions, &text_blocks, &text_map, markup_mode);
    let comments = comments::resolve(parsed.raw_comments, &text_blocks, &text_map);
    let unlaid = Unlaid {
        text_blocks,
        revisions,
        comments,
    };
    Ok(Warned::new(unlaid, parsed.warnings))
}

/// Parsed document parts shared between synchronous [`layout_lines`] and resumable
/// [`PreparedDocx`].
pub(crate) struct ParsedDocx {
    pub(crate) reader: ReaderSettings,
    pub(crate) quirks: quirks::Quirks,
    pub(crate) device: grid::Device,
    pub(crate) zone_minutes: i32,
    pub(crate) screen: Option<configuration::ScreenPixels>,
    pub(crate) proofing_languages: Option<Vec<f_office_hyphenate::Language>>,
    pub(crate) hyphenation_patterns: HyphenationPatterns,
    pub(crate) main: String,
    pub(crate) web_part: Option<String>,
    pub(crate) paragraph_ids: ParagraphIds,
    pub(crate) balloon_label: body::ParagraphId,
    pub(crate) authors: authors::AuthorPalette,
    pub(crate) properties: Arc<properties::Properties>,
    pub(crate) settings: styles::Settings,
    pub(crate) styles: Styles,
    pub(crate) theme: styles::Theme,
    pub(crate) table: styles::FontTable,
    pub(crate) embedded_fonts: Option<f_office_fonts::FontDb>,
    pub(crate) numbering: Rc<Numbering>,
    pub(crate) notes: Rc<body::Notes>,
    pub(crate) endnotes: Rc<body::Notes>,
    pub(crate) comments: Rc<comments::Comments>,
    pub(crate) revisions: Vec<revisions::RawRevision>,
    pub(crate) raw_comments: Vec<comments::RawComment>,
    pub(crate) body: Body,
    /// Whether the reader read the body one child at a time, which it does when the reading of
    /// no child depends on another: no tracked change, no comment, no field and no wrapper of
    /// blocks at the body's level.
    pub(crate) body_streams: bool,
    pub(crate) sections: Sections<SectionLayout>,
    pub(crate) warnings: Warnings,
    pub(crate) now: Option<DateTime>,
    pub(crate) file_name: Option<String>,
    pub(crate) metafile_inspections: metafile::InspectionCache,
    /// The loader of the pictures of the package, whose handles name each picture: a reading of
    /// a part again takes it, so that its pictures are those of the first reading.
    pub(crate) image_loader: Arc<PackageImageLoader>,
}

impl ParsedDocx {
    /// The text blocks of the body, in the order of the document, as a reader of the document
    /// lists them, without the pages of their lines.
    pub(crate) fn text_blocks(&self) -> Vec<text_blocks::TextBlock> {
        text_blocks::text_blocks(
            &self.body.blocks,
            &[],
            (&self.styles, self.body.table_of_contents.as_ref()),
        )
    }

    /// Parses a DOCX `package` once with `options` and resolved `profile`.
    pub(crate) fn parse(
        package: &Package,
        options: &Options,
        profile: &profile::Profile,
    ) -> Result<Self, Error> {
        let mut warnings = equivalent_entries(package);
        // The one source of paragraph IDs of the document, which every part reader takes.
        let paragraph_ids = ParagraphIds::default();
        let (quirks, device, reader, zone_minutes) = quirks_and_device(profile)?;
        let reader = reader.with_markup_mode(options.markup_mode);
        let device = device.with_device_places(options.device_places);
        let main = package.main_document().map_err(Error::Package)?;
        let relationships = parts::relationships(package, &main, &mut warnings)?;
        let related = parts::related(relationships);
        let metafiles = metafile::InspectionCache::default();
        // Each part reader takes the reading until the last part is read; the passes warn after it.
        let mut reading = Reading::new(&mut warnings, &paragraph_ids, reader);
        reading.metafiles = Some(&metafiles);
        // The application that saved the document decides how its chart parts read a flag that
        // they do not write.
        let saving_application = read_saving_application(package, &mut reading)?;
        reading.settings = reader.with_saving_application(saving_application);
        let reader = reading.settings;
        let authors = authors::AuthorPalette::read(package, (&main, relationships), &mut reading);
        reading.authors = Some(&authors);
        let image_loader = PackageImageLoader::new(package);
        let mut loaded = read_main_document(
            package,
            &image_loader,
            &main,
            &related,
            reader,
            &mut reading,
        )?;
        reading.styles = Some(&loaded.styles);
        reading.small_frac = loaded.settings.small_frac;
        reading.math_display = loaded.settings.math_display;
        warn_of_missing_patterns(
            (&loaded.settings, related(ns::REL_SETTINGS)),
            reader.hyphenated_languages(profile.proofing_languages()),
            &options.hyphenation_patterns,
            reading.warnings,
        );
        loaded
            .body
            .place_pages(reader, loaded.settings.gutter_at_top);
        attach_parts(
            package,
            &image_loader,
            (&main, relationships),
            &loaded.theme,
            &mut [&mut loaded.body.blocks],
            &mut reading,
        );
        mark_buffers(&mut loaded.body.blocks, reader, relationships);
        let sections = build_story_sections(
            package,
            &image_loader,
            relationships,
            (reader, &loaded, &paragraph_ids, &authors),
            &mut reading,
            &metafiles,
        )?;
        warn_of_note_positions(
            &sections,
            (&loaded.notes, &loaded.endnotes),
            &main,
            reading.warnings,
        );
        let font_parts = (related(ns::REL_FONT_TABLE), loaded.table.embedded_refs());
        let embedded_fonts = embedded_fonts::load(package, font_parts, reading.warnings)?;
        let properties = Arc::new(read_custom_properties(package, &mut reading)?);
        Ok(Self {
            reader,
            quirks,
            device,
            zone_minutes,
            screen: profile.screen(),
            proofing_languages: profile.proofing_languages().map(<[_]>::to_vec),
            hyphenation_patterns: options.hyphenation_patterns.clone(),
            main,
            web_part: related(ns::REL_WEB_SETTINGS),
            balloon_label: paragraph_ids.next(),
            authors,
            paragraph_ids,
            properties,
            settings: loaded.settings,
            styles: loaded.styles,
            theme: loaded.theme,
            table: loaded.table,
            embedded_fonts,
            numbering: Rc::new(loaded.numbering),
            notes: Rc::new(loaded.notes),
            endnotes: Rc::new(loaded.endnotes),
            comments: Rc::new(loaded.comments),
            revisions: loaded.revisions,
            raw_comments: loaded.raw_comments,
            body: loaded.body,
            body_streams: loaded.streamed,
            sections,
            warnings,
            now: options.now,
            file_name: options.file_name.clone(),
            metafile_inspections: metafiles,
            image_loader,
        })
    }
}

/// Builds section layouts with header/footer stories sharing `reading`'s trees and `metafiles`.
fn build_story_sections(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    relationships: &[Relationship],
    (reader, loaded, paragraph_ids, authors): (
        ReaderSettings,
        &LoadedMain,
        &ParagraphIds,
        &authors::AuthorPalette,
    ),
    reading: &mut Reading<'_>,
    metafiles: &metafile::InspectionCache,
) -> Result<Sections<SectionLayout>, Error> {
    let mut stories = StoryParts::new(
        package,
        image_loader,
        relationships,
        (
            reader,
            &loaded.styles,
            &loaded.theme,
            loaded.settings.small_frac,
        ),
        paragraph_ids,
    )
    .with_math_display(loaded.settings.math_display)
    .with_authors(authors)
    .with_trees(std::mem::take(&mut reading.trees))
    .with_metafiles(metafiles);
    build_sections(
        &loaded.body.sections,
        &mut stories,
        &loaded.settings,
        reading.warnings,
    )
}

/// Lays out an already-parsed DOCX package with `fonts` for `profile`.
fn lay_out_parsed(
    package: &Package,
    parsed: ParsedDocx,
    (fonts, art): (&dyn Fonts, &ArtPictures),
    profile: &profile::Profile,
) -> Result<Warned<LaidOut>, Error> {
    let ParsedDocx {
        reader,
        quirks,
        device,
        zone_minutes,
        screen,
        proofing_languages,
        hyphenation_patterns,
        main,
        web_part,
        paragraph_ids,
        balloon_label,
        authors,
        properties,
        settings,
        styles,
        theme,
        table,
        embedded_fonts: _,
        numbering,
        notes,
        endnotes,
        comments,
        revisions,
        raw_comments,
        body,
        body_streams: _,
        sections,
        warnings,
        now,
        file_name,
        metafile_inspections: _,
        image_loader: _,
    } = parsed;
    let shaper_settings = text::ShaperSettings::of(&settings, &quirks, device.dot_size())
        .with_sea_line_break(profile.sea_line_break())
        .with_template_run_defaults(styles.template_run_defaults());
    let shaper = Shaper::new(fonts, &theme, &table, &shaper_settings);
    let html_divs = web_settings::HtmlDivs::of_part(package, web_part, (&paragraph_ids, reader));
    let context = Context {
        main: &main,
        styles: &styles,
        settings: &settings,
        html_divs: &html_divs,
        numbering,
        notes,
        endnotes,
        comments,
        device,
        quirks,
        now,
        file_name: file_name.as_deref(),
        properties,
        zone_minutes,
        screen,
        earlier: EarlierPass::default(),
        balloon_label,
        art,
        markup_mode: reader.effective_markup_mode(),
        authors: &authors,
        proofing_languages: proofing_languages.as_deref(),
        hyphenation_patterns: &hyphenation_patterns,
    };
    let paragraphs = text_addresses::story_paragraphs(
        &body.blocks,
        &sections,
        (&context.notes, &context.endnotes),
    );
    let markup_mode = reader.effective_markup_mode();
    let breaks = layout::break_texts(&context.quirks);
    let pass = run_passes(context, (&sections, shaper), &body);
    LaidOut::of(
        pass,
        (&body, &styles, (paragraphs, breaks)),
        (html_divs, fonts, profile.writer()),
        (revisions, raw_comments, markup_mode),
        warnings,
    )
}

impl LaidOut {
    /// The pages and the placed lines of the last pass, with the text blocks of the blocks of
    /// `body` under `styles`, the text map with the addresses, hyperlinks and bookmarks of the
    /// `paragraphs` of every story and with page and column breaks shown as `breaks` says, the
    /// PDF writer `writer`, and the warnings of the reading before it with those of the pass, of
    /// the web settings part (`html_divs`) and of the fonts.
    ///
    /// # Errors
    ///
    /// When the web settings part did not read, as [`web_settings::HtmlDivs::finish`] says.
    fn of(
        mut pass: Pass,
        (body, styles, (paragraphs, breaks)): (
            &body::Body,
            &Styles,
            (text_addresses::StoryParagraphs, text_map::BreakTexts),
        ),
        (html_divs, fonts, writer): (
            web_settings::HtmlDivs<'_>,
            &dyn Fonts,
            f_office_paint::Writer,
        ),
        (raw_revisions, raw_comments, markup_mode): (
            Vec<revisions::RawRevision>,
            Vec<comments::RawComment>,
            MarkupMode,
        ),
        mut warnings: Warnings,
    ) -> Result<Warned<Self>, Error> {
        // Each pass has its own warnings, and only those of the pass that gives the pages count.
        warnings.extend(pass.warnings, std::convert::identity);
        // The web settings part, read when a paragraph named a div.
        warnings.extend(html_divs.finish()?, std::convert::identity);
        warnings::collect_missing_glyphs(&pass.list, &mut pass.font_notes.missing_glyphs);
        warnings::of_fonts(&pass.font_notes, fonts, &mut warnings);
        let font_records = warnings::font_records(&pass.font_notes, fonts);
        let (lines, turned) = text_map::turned_apart(pass.lines);
        let toc = body.table_of_contents.as_ref();
        let text_blocks = text_blocks::text_blocks(&body.blocks, &lines, (styles, toc));
        let text_map = TextMap::new(paragraphs, breaks, &lines, turned);
        let revisions = revisions::resolve(raw_revisions, &text_blocks, &text_map, markup_mode);
        let comments = comments::resolve(raw_comments, &text_blocks, &text_map);
        let list = pass.list;
        let bookmark_pages = pass.bookmarks.into_iter().collect();
        let laid_out = Self {
            text_blocks,
            text_map,
            list,
            lines,
            tables: pass.tables,
            writer,
            font_records,
            fonts: f_office_fonts::FontDb::default(),
            revisions,
            comments,
            page_numbers: pass.page_numbers,
            bookmark_pages,
        };
        Ok(Warned::new(laid_out, warnings))
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            now: None,
            file_name: None,
            configuration: Configuration::of(Target::default()),
            #[cfg(any(test, feature = "development"))]
            overrides: profile::Overrides::default(),
            device_places: false,
            markup_mode: MarkupMode::NoMarkup,
            hyphenation_patterns: HyphenationPatterns::embedded(),
        }
    }
}

impl Options {
    /// Options for the base target, used by internal unit tests written against the base profile.
    #[cfg(test)]
    pub(crate) fn base() -> Self {
        Self {
            configuration: Configuration::of(Target::base()),
            markup_mode: MarkupMode::AllMarkup,
            ..Self::default()
        }
    }

    /// The profile of the configuration's target with the configuration and the development
    /// override, which the layout, the font choice and the output stage read.
    ///
    /// # Errors
    ///
    /// Returns an error when the configuration names no target, sets a value that F-Office does
    /// not read yet or a wrong value, or the profile does not read.
    pub(crate) fn profile(&self) -> Result<profile::Profile, profile::Error> {
        // Only a development build or a test sets the development override.
        #[cfg(any(test, feature = "development"))]
        let overrides = &self.overrides;
        #[cfg(not(any(test, feature = "development")))]
        let overrides = &profile::Overrides::default();
        profile::Profile::resolve(&self.configuration, overrides)
    }
}

/// The quirks, the layout device, the reader's settings and the time zone of the machine that
/// `options` give, which the layout and the reader read.
fn quirks_and_device(
    profile: &profile::Profile,
) -> Result<(quirks::Quirks, grid::Device, ReaderSettings, i32), Error> {
    Ok((
        profile.quirks(),
        profile.device(),
        profile.reader_settings(),
        profile.zone_minutes().map_err(Error::Configuration)?,
    ))
}

/// Lays out the body, in two passes when it needs what a first pass finds. A `NUMPAGES` field
/// in the body shows the count of the whole document, drawings placed from a page or its
/// margins keep the text before their anchors out of their wraps, and `PAGEREF` fields show
/// the pages of bookmarks, so a first pass counts the pages and finds those drawings and
/// bookmarks.
fn run_passes(
    context: Context<'_>,
    sections_and_shaper: (&Sections<SectionLayout>, Shaper<'_>),
    body: &Body,
) -> Pass {
    // The layout's own time, for profiling (`timing`).
    timing::span("layout", || {
        layout_passes(context, sections_and_shaper, body)
    })
}

/// The passes of [`run_passes`]. Each later pass takes what the pass before found into the
/// context, in place of the earlier pass, and borrows the same document's parts.
fn layout_passes(
    mut context: Context<'_>,
    (sections, shaper): (&Sections<SectionLayout>, Shaper<'_>),
    body: &Body,
) -> Pass {
    let stories = context.for_stories();
    let mut pass_loop = PassLoop::new();
    loop {
        let mut pass =
            Layout::new((&context, &stories), sections, shaper.fork()).run_with_wraps(body);
        let earlier = std::mem::take(&mut context.earlier);
        match pass_loop.advance(body, sections, earlier, &mut pass) {
            PassDecision::Continue(next_earlier) => {
                context.earlier = *next_earlier;
                // Release large per-pass buffers before allocating the next pass.
                drop(pass.list);
                drop(pass.lines);
                drop(pass.tables);
            }
            PassDecision::Done => {
                pass_loop.merge_final_font_notes(&mut pass);
                return pass;
            }
        }
    }
}

/// Reads the comments, with the parts of their drawings from the comments part's own
/// relationships, links their replies, and hides those whose ranges end outside a paragraph of
/// the body. A target that prints without markup reads no comments.
/// Parsed document parts returned by [`read_main_document`] after the main XML has been read
/// and dropped.
struct LoadedMain {
    settings: Settings,
    styles: Styles,
    theme: Theme,
    table: FontTable,
    numbering: Numbering,
    notes: body::Notes,
    endnotes: body::Notes,
    comments: comments::Comments,
    revisions: Vec<revisions::RawRevision>,
    raw_comments: Vec<comments::RawComment>,
    body: Body,
    /// Whether the body was read one child at a time.
    streamed: bool,
}

/// Reads the main document part and its companion parts. When the main XML is UTF-8 and contains
/// no tracked changes, VML shape type definitions, or cross-block features (`commentRange*`,
/// `fldSimple`, `instrText`, top-level `sdt`/`AlternateContent`), streams `<w:body>` children one
/// block at a time without constructing a whole-document XML tree; otherwise parses into the
/// compact flat-arena tree.
fn read_main_document(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    main: &str,
    related: &dyn Fn(&str) -> Option<String>,
    reader: ReaderSettings,
    reading: &mut Reading<'_>,
) -> Result<LoadedMain, Error> {
    let main_bytes = package
        .read_part(main)
        .map_err(Error::Package)?
        .ok_or_else(|| Error::MissingPart(main.to_owned()))?;
    let streamed = f_office_xml::scan_body_children(
        &main_bytes,
        &[ns::W, ns::W_STRICT],
        &body::BodyWrapper::LOCALS,
        &revisions::TRACKED,
        &package.limits().xml,
    )
    .map_err(Error::Xml)?;
    let has_vml_shapetype =
        std::str::from_utf8(&main_bytes).is_ok_and(|text| text.contains("shapetype"));
    if let Some(streamed) = streamed
        && !streamed.has_revisions
        && !streamed.has_cross_block_features
        && !has_vml_shapetype
        && related(ns::REL_COMMENTS).is_none()
    {
        // The streamed reader builds no tree of the main part: the one that the author order
        // parsed goes, so that no whole tree of it stays beside the streamed body.
        drop(reading.trees.take(main));
        return read_main_streamed(
            package,
            image_loader,
            (main, &main_bytes, &streamed),
            related,
            reader,
            reading,
        );
    }
    read_main_dom(
        package,
        image_loader,
        (main, &main_bytes),
        related,
        reader,
        reading,
    )
}

/// Streams `<w:body>` children one block at a time without constructing a whole-document XML tree.
fn read_main_streamed(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    (main, main_bytes, streamed): (&str, &[u8], &f_office_xml::StreamedBody),
    related: &dyn Fn(&str) -> Option<String>,
    reader: ReaderSettings,
    reading: &mut Reading<'_>,
) -> Result<LoadedMain, Error> {
    let page_color = read_streamed_page_color(main_bytes, streamed, &package.limits().xml);
    let (settings, styles, theme, table, numbering) =
        read_main_parts(package, image_loader, related, page_color, reading)?;
    let (notes, endnotes, comments, body) = {
        let mut sub = Reading {
            warnings: reading.warnings,
            ids: reading.ids,
            settings: reading.settings,
            notes: None,
            colors: reading.colors,
            styles: Some(&styles),
            small_frac: settings.small_frac,
            math_display: settings.math_display,
            paragraph_properties: std::mem::take(&mut reading.paragraph_properties),
            authors: reading.authors,
            trees: std::mem::take(&mut reading.trees),
            metafiles: reading.metafiles,
        };
        let (notes, endnotes) = read_footnotes_and_endnotes(
            package,
            image_loader,
            related,
            (&styles, &theme, &settings),
            &mut sub,
        )?;
        let comments = read_comments(package, image_loader, related, None, &theme, &mut sub)?;
        let body = Body::read_streamed(
            main_bytes,
            streamed,
            (main, &package.limits().xml),
            &mut sub,
            (reader, settings.mode_rules),
        )?;
        // The trees of the headers and the footers wait for their readers.
        reading.trees = std::mem::take(&mut sub.trees);
        (notes, endnotes, comments, body)
    };
    Ok(LoadedMain {
        settings,
        styles,
        theme,
        table,
        numbering,
        notes,
        endnotes,
        comments,
        revisions: Vec::new(),
        raw_comments: Vec::new(),
        body,
        streamed: true,
    })
}

/// Fallback full-DOM reader for main documents with tracked changes, cross-block features, or
/// non-UTF-8 encoding.
fn read_main_dom(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    (main, main_bytes): (&str, &[u8]),
    related: &dyn Fn(&str) -> Option<String>,
    reader: ReaderSettings,
    reading: &mut Reading<'_>,
) -> Result<LoadedMain, Error> {
    let (mut doc, root, revisions) = parts::parse_text_bytes_with_revisions(
        package,
        (Role::Main, main),
        main_bytes,
        reader,
        reading,
    )?
    .ok_or_else(|| Error::MissingPart(main.to_owned()))?;
    let page_color = props::read_page_color(&doc, root);
    let (settings, styles, theme, table, numbering) =
        read_main_parts(package, image_loader, related, page_color, reading)?;
    let (notes, endnotes, comments, raw_comments, body) = {
        let mut sub = Reading {
            warnings: reading.warnings,
            ids: reading.ids,
            settings: reading.settings,
            notes: None,
            colors: reading.colors,
            styles: Some(&styles),
            small_frac: settings.small_frac,
            math_display: settings.math_display,
            paragraph_properties: std::mem::take(&mut reading.paragraph_properties),
            authors: reading.authors,
            trees: std::mem::take(&mut reading.trees),
            metafiles: reading.metafiles,
        };
        reader.prepare_toc_links(&mut doc, (main, sub.ids), &styles);
        let (notes, endnotes) = read_footnotes_and_endnotes(
            package,
            image_loader,
            related,
            (&styles, &theme, &settings),
            &mut sub,
        )?;
        let read = read_dom_body(
            package,
            image_loader,
            (main, &doc, root),
            related,
            (&theme, settings.mode_rules),
            &mut sub,
        )?;
        // The trees of the headers and the footers wait for their readers.
        reading.trees = std::mem::take(&mut sub.trees);
        (notes, endnotes, read.comments, read.raw_comments, read.body)
    };
    drop(doc);
    Ok(LoadedMain {
        settings,
        styles,
        theme,
        table,
        numbering,
        notes,
        endnotes,
        comments,
        revisions,
        raw_comments,
        body,
        streamed: false,
    })
}

/// The body of a main part read as a tree, with the comments whose ranges it holds
/// ([`read_dom_body`]).
pub(crate) struct DomBody {
    pub(crate) comments: comments::Comments,
    pub(crate) raw_comments: Vec<comments::RawComment>,
    pub(crate) body: Body,
}

/// Reads the comments and the body of the main part's tree `doc`, whose root element is `root`,
/// after its tracked changes and the links of its table of contents are prepared, with the
/// document's theme and mode rules.
fn read_dom_body(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    (main, doc, root): (&str, &Document, f_office_xml::NodeId),
    related: &dyn Fn(&str) -> Option<String>,
    (theme, mode_rules): (&Theme, mode::ModeRules),
    reading: &mut Reading<'_>,
) -> Result<DomBody, Error> {
    let body_node = doc.child(root, ns::W, "body").ok_or(Error::NoBody)?;
    let raw_comments = comments::collect(
        package,
        related,
        &reading.trees,
        Some((doc, body_node)),
        &package.limits().xml,
    );
    let comments = read_comments(
        package,
        image_loader,
        related,
        Some((doc, body_node)),
        theme,
        reading,
    )?;
    let settings = reading.settings;
    let body = parts::read_with(doc, (main, body_node), reading, |part, node| {
        Body::read(part, node, (settings, mode_rules))
    });
    Ok(DomBody {
        comments,
        raw_comments,
        body,
    })
}

/// Parses only the `<w:background>` element slice from a streamed main document to read its page
/// color without constructing a full-document XML tree.
fn read_streamed_page_color(
    main_bytes: &[u8],
    streamed: &f_office_xml::StreamedBody,
    xml_limits: &f_office_xml::Limits,
) -> Option<[u8; 3]> {
    let range = streamed.background.as_ref()?;
    let slice = main_bytes.get(range.clone())?;
    let frag = Document::parse_fragment_with_aliases_at(
        slice,
        &streamed.doc_in_scope,
        ns::STRICT_ALIASES,
        u64::try_from(range.start).unwrap_or(0),
        xml_limits,
    )
    .ok()?;
    let root = frag.document().root().ok()?;
    props::read_page_color(frag.document(), root)
}

fn read_comments(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    related: &dyn Fn(&str) -> Option<String>,
    body_dom: Option<(&Document, f_office_xml::NodeId)>,
    theme: &Theme,
    reading: &mut Reading<'_>,
) -> Result<comments::Comments, Error> {
    if !reading.settings.prints_comments() {
        return Ok(comments::Comments::default());
    }
    let target = related(ns::REL_COMMENTS);
    let mut comments = parts::read(
        package,
        (Role::Comments, target.clone()),
        reading,
        comments::Comments::read,
    )?;
    if let Some(target) = target {
        // A part whose relationships do not read shows no pictures, charts or SmartArt.
        let own = parts::relationships(package, &target, reading.warnings)?;
        // In the order of the IDs, so that the warnings keep one order.
        let mut by_id: Vec<_> = comments.by_id.iter_mut().collect();
        by_id.sort_unstable_by(|a, b| a.0.cmp(b.0));
        let mut stories: Vec<&mut [Block]> = by_id
            .into_iter()
            .map(|(_, comment)| comment.blocks.as_mut_slice())
            .collect();
        attach_parts(
            package,
            image_loader,
            (&target, own),
            theme,
            &mut stories,
            reading,
        );
    }
    let parents = parts::read(
        package,
        (Role::Comments, related(ns::REL_COMMENTS_EXTENDED)),
        reading,
        |reader, root| comments::read_parents(reader.doc, root),
    )?;
    comments.link_replies(&parents);
    if let Some((doc, body)) = body_dom {
        comments.hide(&comments::marked_outside_paragraphs(doc, body));
        comments.deleted_cells = comments::holds_deleted_cells(doc, body);
    }
    Ok(comments)
}

/// Reads the header and footer stories of each section and attaches section-level note settings.
fn build_sections(
    sections: &Sections<crate::body::SectionPart>,
    stories: &mut StoryParts<'_>,
    settings: &Settings,
    warnings: &mut Warnings,
) -> Result<Sections<SectionLayout>, Error> {
    sections.try_map(|part| {
        let (headers, footers) = stories.section_stories(&part.headers, &part.footers, warnings)?;
        Ok(SectionLayout {
            section: part.section,
            start: part.start,
            end: part.end,
            restarts_numbers: part.restarts_numbers,
            headers,
            footers,
            borders: part.borders,
            notes: part.notes.over(settings.notes),
            footnotes_beneath_text: part.notes.footnotes.position
                == Some(NotePosition::BeneathText),
            no_endnote: part.no_endnote,
        })
    })
}

/// Whether a header or footer of any section reads the styled text of its page: it holds a
/// `STYLEREF` field, or its section numbers its pages with chapters, whose number a page number
/// of a header or footer takes from the chapter heading of its page.
fn stories_read_styled_text(sections: &Sections<SectionLayout>) -> bool {
    stories_refer_to_styles(sections)
        || sections
            .iter()
            .any(|layout| layout.section.chapter.is_some())
}

/// Whether a header or footer of any section holds a `STYLEREF` field.
fn stories_refer_to_styles(sections: &Sections<SectionLayout>) -> bool {
    let stories = |s: &Stories| {
        [&s.default, &s.first, &s.even]
            .into_iter()
            .flatten()
            .any(|story| body::refers_to_styles(&story.blocks))
    };
    sections
        .iter()
        .any(|s| stories(&s.headers) || stories(&s.footers))
}

/// Warns once for each section whose footnotes stand elsewhere than at the bottom of the page
/// or beneath text, when the document holds footnotes.
fn warn_of_note_positions(
    sections: &Sections<SectionLayout>,
    (notes, _endnotes): (&body::Notes, &body::Notes),
    main: &str,
    warnings: &mut Warnings,
) {
    let mut warn = |feature| {
        warnings.push(Warning::FeatureNotSupported {
            part: f_office_warnings::Name::new(main),
            feature,
        });
    };
    for section in sections {
        if !notes.by_id.is_empty()
            && !matches!(
                section.notes.footnotes.position,
                NotePosition::PageBottom | NotePosition::BeneathText
            )
        {
            warn(Feature::FootnotePosition);
        }
    }
}

/// Runs `run` with a [`buffers::Counting`] that resolves hyperlink external target lengths from
/// `relationships`.
fn with_buffer_counting(
    settings: ReaderSettings,
    relationships: &[Relationship],
    run: impl FnOnce(&buffers::Counting<'_>),
) {
    let target = |id: &str| {
        relationships
            .iter()
            .find(|rel| rel.id == id && rel.external)
            .map_or(0, |rel| buffers::address_characters(&rel.target))
    };
    run(&buffers::Counting {
        settings,
        target: &target,
    });
}

/// Marks the runs of the body's `blocks` (and its text boxes) that start a text buffer, counting
/// the fields and hyperlinks, and the comments' references, as the reader's `settings` say, with
/// the addresses of the body part's `relationships`: a hyperlink's address is the URI of an
/// external target, as `buffers::address_characters` counts it.
fn mark_buffers(blocks: &mut [Block], settings: ReaderSettings, relationships: &[Relationship]) {
    with_buffer_counting(settings, relationships, |counting| {
        buffers::mark(blocks, counting);
    });
}

/// Marks the runs of a header or footer story (`blocks`) and its anchored text boxes that start
/// a text buffer, using the story part's `relationships`.
fn mark_header_footer_buffers(
    blocks: &mut [Block],
    filled: &mut usize,
    settings: ReaderSettings,
    relationships: &[Relationship],
) {
    with_buffer_counting(settings, relationships, |counting| {
        buffers::mark_header_footer_story(blocks, filled, counting);
        buffers::mark_text_boxes(blocks, counting);
    });
}

/// Marks the runs of footnotes or endnotes (`notes`) that start a text buffer, using the notes
/// part's `relationships`.
fn mark_note_buffers(
    notes: &mut body::Notes,
    settings: ReaderSettings,
    relationships: &[Relationship],
) {
    with_buffer_counting(settings, relationships, |counting| {
        buffers::mark_notes(notes, counting);
    });
}

/// Gives the drawings of `stories`, the stories of one part, their parts from the part's
/// relationships: the SmartArt graphics their saved drawings, the charts their parts and the
/// pictures their images; and the hyperlinks their external addresses. The body, the notes,
/// the comments, the headers and the footers each take them here. Each part that they name is
/// read once for all the stories of the part.
fn attach_parts(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    part: (&str, &[Relationship]),
    theme: &Theme,
    stories: &mut [&mut [Block]],
    reading: &mut Reading<'_>,
) {
    // Each finder holds the reading until the end of its block.
    {
        let mut find = diagrams(package, part, &theme.shapes, reading);
        for blocks in stories.iter_mut() {
            smartart::attach_drawings(blocks, &mut find);
        }
    }
    {
        let mut find = charts(package, part, (&theme.shapes, image_loader), reading);
        for blocks in stories.iter_mut() {
            chart::attach_charts(blocks, &mut find);
        }
    }
    let inks = reading.settings.ink_conversion();
    let mut find = images(
        package,
        image_loader,
        part,
        inks,
        reading.metafiles,
        reading.warnings,
    );
    for blocks in stories.iter_mut() {
        picture::attach_images(blocks, &mut find);
        body::links::give_addresses(blocks, part.1);
    }
}

/// Finds the image part that a relationship ID of a part names. Raster formats become lightweight
/// lazy [`f_office_paint::ImageRef`] handles backed by `image_loader` (reading only a 64-byte
/// format-sniffing prefix here, with full decompression deferred to header inspection or rendering).
/// EMF and WMF metafiles are read eagerly because layout plays them directly into vector groups.
fn images<'a>(
    package: &'a Package,
    image_loader: &'a Arc<PackageImageLoader>,
    (source, relationships): (&'a str, &'a [Relationship]),
    inks: InkConversion,
    metafiles: Option<&'a metafile::InspectionCache>,
    warnings: &'a mut Warnings,
) -> impl FnMut(&str) -> Option<Image> + 'a {
    let mut loaded: HashMap<&str, Option<Image>> = HashMap::new();
    move |id| {
        let Some(rel) = Relationship::by_id(relationships, id) else {
            warnings.push(warnings::skipped(
                Drawing::Picture,
                source,
                Reason::Unlinked,
            ));
            return None;
        };
        let image = loaded
            .entry(rel.target.as_str())
            .or_insert_with(|| {
                let prefix = package
                    .read_part_prefix(&rel.target, params::IMAGE_FORMAT_PREFIX_BYTES)
                    .ok()
                    .flatten()?;
                let mut format = ImageFormat::detect(&prefix);
                if format == ImageFormat::Unknown && picture::is_svg_part(&rel.target) {
                    format = ImageFormat::Svg;
                }
                if matches!(format, ImageFormat::Emf | ImageFormat::Wmf) {
                    let data = match metafiles {
                        Some(cache) => cache.load_part(&rel.target, || {
                            package.read_part(&rel.target).ok().flatten()
                        })?,
                        None => package.read_part(&rel.target).ok().flatten()?.into(),
                    };
                    let image = Image {
                        inks,
                        ..Image::new(data)
                    };
                    warnings::of_metafile(&image, &rel.target, metafiles, warnings);
                    return Some(image);
                }
                let byte_len = package
                    .part_size(&rel.target)
                    .unwrap_or_else(|| u64::try_from(prefix.len()).unwrap_or(0));
                let handle = image_loader.intern(&rel.target, format, byte_len);
                Some(Image {
                    inks,
                    ..Image::from_ref(format, handle)
                })
            })
            .clone();
        if image.is_none() {
            warnings.push(warnings::skipped(
                Drawing::Picture,
                &rel.target,
                Reason::Missing,
            ));
        }
        image
    }
}

/// Reads the parts of a SmartArt graphic from the saved drawing that its data part names. A
/// graphic without a saved drawing, or with a part that does not read, has no parts.
fn diagrams<'a>(
    package: &'a Package,
    part: (&'a str, &'a [Relationship]),
    theme: &'a f_office_drawingml::theme::ShapeTheme,
    reading: &'a mut Reading<'_>,
) -> impl FnMut(&smartart::Diagram) -> smartart::Parts + 'a {
    move |diagram| {
        let found = related_xml(package, part, &diagram.data, reading.warnings);
        let (data_name, data, data_root) = match found {
            Ok(found) => found,
            Err((name, reason)) => {
                reading
                    .warnings
                    .push(warnings::skipped(Drawing::SmartArt, &name, reason));
                return Vec::new();
            }
        };
        let colors = diagram
            .colors
            .as_deref()
            .map(|id| related_xml(package, part, id, reading.warnings));
        let text_colors = match colors {
            Some(Ok((colors_name, doc, root))) => {
                parts::read_with(&doc, (&colors_name, root), reading, |reader, root| {
                    smartart::text_colors((&data, data_root), (reader, root), theme)
                })
            }
            Some(Err((name, reason))) => {
                reading.warnings.push(Warning::PartSkipped {
                    part: f_office_warnings::Name::new(&name),
                    reason,
                });
                HashMap::default()
            }
            None => HashMap::default(),
        };
        // F-Office draws a graphic from the drawing that Word saved with it.
        let Some(drawing) = smartart::drawing_id(&data, data_root) else {
            reading.warnings.push(warnings::skipped(
                Drawing::SmartArt,
                &data_name,
                Reason::Unsupported,
            ));
            return Vec::new();
        };
        match related_xml(package, part, &drawing, reading.warnings) {
            Ok((name, doc, root)) => {
                parts::read_with(&doc, (&name, root), reading, |reader, root| {
                    smartart::read_drawing(reader, root, theme, &text_colors)
                })
            }
            Err((name, reason)) => {
                reading
                    .warnings
                    .push(warnings::skipped(Drawing::SmartArt, &name, reason));
                Vec::new()
            }
        }
    }
}

/// Reads the chart part that a relationship ID names for a frame of a width and a height: the
/// chart when F-Office draws its kind for a target, as the reading's settings say, and the
/// shapes over the chart, with their pictures.
fn charts<'a>(
    package: &'a Package,
    part: (&'a str, &'a [Relationship]),
    (theme, image_loader): (
        &'a f_office_drawingml::theme::ShapeTheme,
        &'a Arc<PackageImageLoader>,
    ),
    reading: &'a mut Reading<'_>,
) -> impl FnMut(&str, (Length, Length)) -> chart::Found + 'a {
    let rules = reading.settings.plot_rules();
    move |id, frame| match related_xml(package, part, id, reading.warnings) {
        Ok((name, doc, root)) => {
            let chart = parts::read_with(&doc, (&name, root), reading, |reader, space| {
                chart::read(reader, space, rules)
            });
            let part = chart
                .inspect_err(|&reason| {
                    reading.warnings.push(warnings::skipped(
                        Drawing::Chart,
                        &name,
                        Reason::Chart(reason),
                    ));
                })
                .ok();
            let shapes = if rules.draws_style_look() {
                chart::user_shapes::drawing_id(&doc, root).map_or_else(Vec::new, |drawing| {
                    chart_shapes(
                        package,
                        image_loader,
                        (&name, drawing),
                        (frame, theme),
                        reading,
                    )
                })
            } else {
                Vec::new()
            };
            chart::Found { part, shapes }
        }
        Err((name, reason)) => {
            reading
                .warnings
                .push(warnings::skipped(Drawing::Chart, &name, reason));
            chart::Found::default()
        }
    }
}

/// The shapes over the chart of the chart part `chart`, from the drawing part that its
/// relationship ID `drawing` names, in a frame of `frame`, with the pictures that the drawing
/// part's relationships name. A drawing part that does not read gives none, with a warning.
fn chart_shapes(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    (chart, drawing): (&str, &str),
    (frame, theme): ((Length, Length), &f_office_drawingml::theme::ShapeTheme),
    reading: &mut Reading<'_>,
) -> smartart::Parts {
    let Ok(relationships) = parts::relationships(package, chart, reading.warnings) else {
        return Vec::new();
    };
    let (name, doc, root) =
        match related_xml(package, (chart, relationships), drawing, reading.warnings) {
            Ok(found) => found,
            Err((name, reason)) => {
                reading
                    .warnings
                    .push(warnings::skipped(Drawing::Shape, &name, reason));
                return Vec::new();
            }
        };
    let mut shapes = parts::read_with(&doc, (&name, root), reading, |reader, root| {
        chart::user_shapes::read(reader, root, frame, theme)
    });
    let Ok(relationships) = parts::relationships(package, &name, reading.warnings) else {
        return shapes;
    };
    let inks = reading.settings.ink_conversion();
    let mut find = images(
        package,
        image_loader,
        (&name, relationships),
        inks,
        reading.metafiles,
        reading.warnings,
    );
    for (_, _, shape) in &mut shapes {
        if let Some(picture) = shape.picture.as_mut() {
            picture::attach_image(picture, &mut find);
        }
    }
    shapes
}

/// The XML part that a relationship ID of a part names, with its name and its root element;
/// or, when it does not read, the name to warn of and why: the part that names it when the
/// ID names no part of the package, else the part itself. It warns of each namespace prefix
/// that the part uses without a declaration.
fn related_xml(
    package: &Package,
    (source, relationships): (&str, &[Relationship]),
    id: &str,
    warnings: &mut Warnings,
) -> Result<(String, Document, f_office_xml::NodeId), (String, Reason)> {
    let rel = Relationship::by_id(relationships, id)
        .ok_or_else(|| (source.to_owned(), Reason::Unlinked))?;
    let fault = |reason| (rel.target.clone(), reason);
    let bytes = package
        .read_part(&rel.target)
        .ok()
        .flatten()
        .ok_or_else(|| fault(Reason::Missing))?;
    let (doc, root) =
        parts::xml(package, (&rel.target, &bytes), warnings).map_err(|_| fault(Reason::NotXml))?;
    Ok((rel.target.clone(), doc, root))
}

/// The footnotes and the endnotes, from the parts that `related` names by relationship type. The
/// footnotes take the separator that Word draws itself when the settings list no special
/// footnotes.
fn read_footnotes_and_endnotes(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    related: &dyn Fn(&str) -> Option<String>,
    (styles, theme, settings): (&Styles, &Theme, &Settings),
    reading: &mut Reading<'_>,
) -> Result<(body::Notes, body::Notes), Error> {
    let parts = (styles, theme);
    let endnotes = read_notes(
        package,
        image_loader,
        related(ns::REL_ENDNOTES),
        parts,
        reading,
    )?;
    let notes = read_notes(
        package,
        image_loader,
        related(ns::REL_FOOTNOTES),
        parts,
        reading,
    )?;
    // The written separator counts only when the settings list it.
    let notes = match settings.footnote_separators {
        styles::NoteSeparators::Listed => notes,
        styles::NoteSeparators::Own => {
            notes.with_own_separator(reading.ids, &reading.settings.own_separator_props())
        }
    };
    // The parts read after the notes check each note reference against them.
    reading.notes = Some(note_setup::ByNoteKind {
        footnotes: notes.ids(),
        endnotes: endnotes.ids(),
    });
    Ok((notes, endnotes))
}

/// The custom properties of the document, from the part that the package's own relationships
/// name.
fn read_custom_properties(
    package: &Package,
    reading: &mut Reading<'_>,
) -> Result<properties::Properties, Error> {
    let own = parts::relationships(package, parts::PACKAGE, reading.warnings)?;
    let custom =
        Relationship::by_type(own, ns::REL_CUSTOM_PROPERTIES).map(|rel| rel.target.clone());
    parts::read(
        package,
        (Role::CustomProperties, custom),
        reading,
        |reader, root| properties::read(reader.doc, root),
    )
}

/// The application that saved the document, from the extended properties part that the
/// package's own relationships name.
fn read_saving_application(
    package: &Package,
    reading: &mut Reading<'_>,
) -> Result<properties::SavingApplication, Error> {
    let own = parts::relationships(package, parts::PACKAGE, reading.warnings)?;
    let extended =
        Relationship::by_type(own, ns::REL_EXTENDED_PROPERTIES).map(|rel| rel.target.clone());
    parts::read(
        package,
        (Role::ExtendedProperties, extended),
        reading,
        |reader, root| properties::SavingApplication::read(reader.doc, root),
    )
}

/// Reads the footnotes or the endnotes, with the parts of their drawings from their own
/// relationships.
fn read_notes(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    target: Option<String>,
    (styles, theme): (&Styles, &Theme),
    reading: &mut Reading<'_>,
) -> Result<body::Notes, Error> {
    let settings = reading.settings;
    let mut notes = parts::read_text(
        package,
        (Role::Notes, target.clone()),
        styles,
        reading,
        |reader, root| body::Notes::read(reader, root, settings),
    )?;
    if let Some(target) = target {
        // A part whose relationships do not read shows no pictures, charts or SmartArt.
        let own = parts::relationships(package, &target, reading.warnings)?;
        let mut stories: Vec<&mut [Block]> =
            notes.by_id.values_mut().map(Vec::as_mut_slice).collect();
        attach_parts(
            package,
            image_loader,
            (&target, own),
            theme,
            &mut stories,
            reading,
        );
        mark_note_buffers(&mut notes, settings, own);
    }
    Ok(notes)
}

/// The headers and footers of the sections, read from the parts that their relationship IDs
/// name. Each part is read once, and the sections that name it share it.
struct StoryParts<'p> {
    package: &'p Package,
    image_loader: &'p Arc<PackageImageLoader>,
    relationships: &'p [Relationship],
    settings: ReaderSettings,
    styles: &'p Styles,
    theme: &'p Theme,
    small_frac: crate::props::SmallFractions,
    math_display: crate::props::MathDisplaySettings,
    /// The document's source of paragraph IDs.
    ids: &'p ParagraphIds,
    /// The stories read so far, by the name of their part.
    read: HashMap<String, Option<PartStory>>,
    /// The fill of Word's shared header/footer story 512-character buffer.
    header_footer_filled: usize,
    /// The markup colors of the document's authors.
    authors: Option<&'p authors::AuthorPalette>,
    /// The trees of the headers and the footers that the author order parsed, which the story
    /// readers take in place of parsing them again.
    trees: parts::PartTrees,
    /// Document-scoped cache of one-inch EMF/WMF inspections and deduplicated metafile media bytes.
    metafiles: Option<&'p metafile::InspectionCache>,
}

impl<'p> StoryParts<'p> {
    fn new(
        package: &'p Package,
        image_loader: &'p Arc<PackageImageLoader>,
        relationships: &'p [Relationship],
        (settings, styles, theme, small_frac): (
            ReaderSettings,
            &'p Styles,
            &'p Theme,
            crate::props::SmallFractions,
        ),
        ids: &'p ParagraphIds,
    ) -> Self {
        Self {
            package,
            image_loader,
            relationships,
            settings,
            styles,
            theme,
            small_frac,
            math_display: crate::props::MathDisplaySettings::default(),
            ids,
            read: HashMap::new(),
            header_footer_filled: buffers::header_footer_first_fill(),
            authors: None,
            trees: parts::PartTrees::default(),
            metafiles: None,
        }
    }

    /// The story reader with the document's display-equation defaults (`m:mathPr`).
    const fn with_math_display(mut self, math_display: crate::props::MathDisplaySettings) -> Self {
        self.math_display = math_display;
        self
    }

    /// The story reader with the markup colors of the document's authors.
    const fn with_authors(mut self, authors: &'p authors::AuthorPalette) -> Self {
        self.authors = Some(authors);
        self
    }

    /// The story reader with the trees `trees` of the headers and the footers that a pass before
    /// it parsed.
    fn with_trees(mut self, trees: parts::PartTrees) -> Self {
        self.trees = trees;
        self
    }

    /// The story reader with the document's shared one-inch metafile inspection cache.
    const fn with_metafiles(mut self, metafiles: &'p metafile::InspectionCache) -> Self {
        self.metafiles = Some(metafiles);
        self
    }

    /// The headers or the footers of a section (used by unit tests).
    #[cfg(test)]
    fn stories(&mut self, refs: &References, warnings: &mut Warnings) -> Result<Stories, Error> {
        Ok(Stories {
            default: self.story(refs.default.as_deref(), warnings)?,
            first: self.story(refs.first.as_deref(), warnings)?,
            even: self.story(refs.even.as_deref(), warnings)?,
        })
    }

    /// The headers and footers of a section, read in Word's header/footer story order (`even`
    /// header, `default` header, `even` footer, `default` footer, `first` header, `first`
    /// footer).
    fn section_stories(
        &mut self,
        header_refs: &References,
        footer_refs: &References,
        warnings: &mut Warnings,
    ) -> Result<(Stories, Stories), Error> {
        let even_header = self.story(header_refs.even.as_deref(), warnings)?;
        let default_header = self.story(header_refs.default.as_deref(), warnings)?;
        let even_footer = self.story(footer_refs.even.as_deref(), warnings)?;
        let default_footer = self.story(footer_refs.default.as_deref(), warnings)?;
        let first_header = self.story(header_refs.first.as_deref(), warnings)?;
        let first_footer = self.story(footer_refs.first.as_deref(), warnings)?;
        Ok((
            Stories {
                default: default_header,
                first: first_header,
                even: even_header,
            },
            Stories {
                default: default_footer,
                first: first_footer,
                even: even_footer,
            },
        ))
    }

    /// The story of the part that a relationship ID names, read on its first use.
    fn story(
        &mut self,
        id: Option<&str>,
        warnings: &mut Warnings,
    ) -> Result<Option<PartStory>, Error> {
        let Some(target) = id.and_then(|id| {
            Relationship::by_id(self.relationships, id).map(|rel| rel.target.clone())
        }) else {
            return Ok(None);
        };
        if let Some(story) = self.read.get(&target) {
            return Ok(story.clone());
        }
        let story = self.read_story(&target, warnings)?.map(|blocks| PartStory {
            part: Rc::from(target.as_str()),
            blocks: Rc::from(blocks),
        });
        self.read.insert(target, story.clone());
        Ok(story)
    }

    /// Reads the story of a part, with the parts of its drawings from its own relationships.
    fn read_story(
        &mut self,
        target: &str,
        warnings: &mut Warnings,
    ) -> Result<Option<Vec<Block>>, Error> {
        let package = self.package;
        // A header or a footer checks no note reference against the notes.
        let mut reading = Reading {
            warnings,
            ids: self.ids,
            settings: self.settings,
            notes: None,
            colors: self.theme.shapes.colors,
            styles: Some(self.styles),
            small_frac: self.small_frac,
            math_display: self.math_display,
            paragraph_properties: LastShared::default(),
            authors: self.authors,
            trees: std::mem::take(&mut self.trees),
            metafiles: self.metafiles,
        };
        let story = parts::read_text(
            package,
            (Role::Story, Some(target.to_owned())),
            self.styles,
            &mut reading,
            |reader, root| Some(read_header_story(reader, root, self.settings)),
        );
        // The trees of the other headers and footers wait for their readers.
        self.trees = std::mem::take(&mut reading.trees);
        let mut story = story?;
        if let Some(paragraphs) = &mut story {
            // A story whose relationships do not read shows no pictures, charts or SmartArt.
            let own = parts::relationships(package, target, reading.warnings)?;
            let stories: &mut [&mut [Block]] = &mut [paragraphs];
            attach_parts(
                package,
                self.image_loader,
                (target, own),
                self.theme,
                stories,
                &mut reading,
            );
            mark_header_footer_buffers(
                paragraphs,
                &mut self.header_footer_filled,
                self.settings,
                own,
            );
        }
        Ok(story)
    }
}

/// Warns, in the settings part `part` of a document whose `settings` ask for automatic
/// hyphenation, of each language of `hyphenated`, those that the target hyphenates, whose
/// patterns `patterns` lack: no word of it is hyphenated.
fn warn_of_missing_patterns(
    (settings, part): (&Settings, Option<String>),
    hyphenated: &[f_office_hyphenate::Language],
    patterns: &HyphenationPatterns,
    warnings: &mut Warnings,
) {
    let (Some(_), Some(part)) = (&settings.hyphenation, part) else {
        return;
    };
    for &language in hyphenated {
        if !patterns.has(language) {
            warnings.push(Warning::HyphenationPatternsMissing {
                part: f_office_warnings::Name::new(&part),
                language,
            });
        }
    }
}

/// The settings, the styles, the theme, the font table and the numbering, from the parts that
/// `related` names by relationship type, each with its default when the package lacks it or
/// when it does not read, and the settings with the page color of the main document `main`.
/// A package without a numbering part numbers its lists as Word does without one.
fn read_main_parts(
    package: &Package,
    image_loader: &Arc<PackageImageLoader>,
    related: &dyn Fn(&str) -> Option<String>,
    page_color: Option<[u8; 3]>,
    reading: &mut Reading<'_>,
) -> Result<(Settings, Styles, Theme, FontTable, Numbering), Error> {
    let settings_of_reader = reading.settings;
    let mut settings = parts::read(
        package,
        (Role::Settings, related(ns::REL_SETTINGS)),
        reading,
        |reader, root| {
            let settings = Settings::read(reader, root);
            settings_of_reader.check_hyphenation(reader, settings.hyphenation.is_some());
            settings
        },
    )?;
    settings.page_color = page_color;
    let (styles, theme) = read_styles_and_theme(package, related, &settings, reading)?;
    let table = parts::read(
        package,
        (Role::FontTable, related(ns::REL_FONT_TABLE)),
        reading,
        |reader, root| FontTable::read(reader.doc, root),
    )?;
    let numbering = match related(ns::REL_NUMBERING) {
        Some(name) => {
            let mut numbering = parts::read(
                package,
                (Role::Numbering, Some(name.clone())),
                reading,
                |reader, root| Numbering::read(reader, root, settings_of_reader),
            )?;
            attach_bullet_images(package, (image_loader, &name), &mut numbering, reading)?;
            numbering
        }
        None => Numbering::without_part(settings_of_reader),
    };
    Ok((settings, styles, theme, table, numbering))
}

/// Gives the picture bullets of `numbering`, which the numbering part `name` of `package`
/// defines, the images that the part's relationships name, through `image_loader`.
///
/// # Errors
///
/// When the part's relationships part does not read and the policy stops the document.
pub(crate) fn attach_bullet_images(
    package: &Package,
    (image_loader, name): (&Arc<PackageImageLoader>, &str),
    numbering: &mut Numbering,
    reading: &mut Reading<'_>,
) -> Result<(), Error> {
    if numbering.has_picture_embeds() {
        let rels = parts::relationships(package, name, reading.warnings)?;
        let inks = reading.settings.ink_conversion();
        let mut find = images(
            package,
            image_loader,
            (name, rels),
            inks,
            reading.metafiles,
            reading.warnings,
        );
        numbering.attach_images(&mut find);
    }
    Ok(())
}

/// The styles and the theme of a package, from the parts that `related` names by relationship
/// type. A package without a styles part takes the defaults of Word's own template, and one
/// without a theme part the fonts of the theme of the target's template. When the settings link
/// the styles to the template and the target follows that, the styles take the default
/// paragraph style of Word's own template. A styles or theme part that does not read is
/// skipped with a warning, as `parts` says, and counts as missing.
pub(crate) fn read_styles_and_theme(
    package: &Package,
    related: &dyn Fn(&str) -> Option<String>,
    settings: &Settings,
    reading: &mut Reading<'_>,
) -> Result<(Styles, Theme), Error> {
    // The theme is read first, so that the styles and every later part give a color that
    // names a theme color the theme's color.
    let theme_part = related(ns::REL_THEME);
    let parsed = match &theme_part {
        Some(name) => parts::parse(package, Role::Theme, name, reading)?,
        None => None,
    };
    let theme = match (parsed, theme_part) {
        (Some((doc, root)), Some(name)) => {
            parts::read_with(&doc, (&name, root), reading, Theme::read)
        }
        _ => reading.settings.template_theme(),
    };
    reading.colors = theme.shapes.colors;
    let styles_part = related(ns::REL_STYLES);
    let parsed = match &styles_part {
        Some(name) => parts::parse(package, Role::Styles, name, reading)?,
        None => None,
    };
    let mut styles = match (parsed, styles_part) {
        (Some((doc, root)), Some(name)) => {
            parts::read_with(&doc, (&name, root), reading, Styles::read)
        }
        _ => Styles::without_part(),
    };
    link_and_refer_styles(reading.settings, settings, &mut styles);
    Ok((styles, theme))
}

/// Gives `styles`, the styles that a document's styles part gives, or the defaults of a document
/// without one, the default paragraph style of Word's own template when the settings `settings`
/// link the styles to the template and the target `reader` follows that, and the references of
/// paragraph and run properties that the target resolves. The table styles then follow the
/// document's compatibility mode.
pub(crate) fn link_and_refer_styles(
    reader: ReaderSettings,
    settings: &Settings,
    styles: &mut Styles,
) {
    reader.link_template_styles(settings.template_styles, styles);
    reader.refer_paragraphs(styles);
    reader.refer_runs(styles);
    styles.follow_mode(settings.mode_rules, settings.table_style_override);
}
