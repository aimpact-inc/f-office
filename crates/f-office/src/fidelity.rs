//! Typed rendering fidelity summary derived in one place from layout font records and warnings.

use std::collections::BTreeMap;

use f_office_docx::warnings::{DrawingMlFeature, DrawingMlWarning, Feature as DocxFeature};
use f_office_docx::{FontRecord, UnicodeBlock, Warning as DocxWarning};
use f_office_warnings::Name;

use crate::{Warning, Warnings};

/// Overall rendering fidelity of a laid-out document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum FidelityLevel {
    /// Every used font matched natively or with an exact metric stand-in, with zero missing
    /// glyphs, skipped content, or visual approximations.
    #[default]
    Exact,
    /// All text and drawings rendered, but at least one font used a fallback or approximate
    /// metrics, or a visual property was approximated (line breaks or appearance may differ).
    Approximate,
    /// Some text, glyphs, drawings, or document parts could not be rendered faithfully.
    Degraded,
}

impl FidelityLevel {
    /// Stable lowercase identifier for serialization across borders.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Approximate => "approximate",
            Self::Degraded => "degraded",
        }
    }
}

/// How a font family requested by the document was resolved for rendering.
///
/// Ordered from highest severity (`Missing`) to lowest (`Native`) so sorting puts actionable
/// font issues first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum FontMatchKind {
    /// No usable face was available (text or font marks were omitted).
    Missing,
    /// Fell back to another family because neither the requested family nor a metric stand-in
    /// was available.
    Fallback,
    /// Substituted with an unverified or approximate width-compatible font whose line breaks may
    /// still differ.
    Widths,
    /// Substituted with a metric stand-in made for a different version of the requested family.
    OtherVersion,
    /// Substituted with a verified metric-compatible stand-in whose advance widths and line
    /// metrics match the requested family and target version.
    MetricStandIn,
    /// Substituted with an exact layout stand-in for the requested family and target version.
    ExactStandIn,
    /// Rendered with the requested family's own native face.
    Native,
}

impl FontMatchKind {
    /// Stable kebab-case identifier for serialization across borders.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Fallback => "fallback",
            Self::Widths => "widths",
            Self::OtherVersion => "other-version",
            Self::MetricStandIn => "metric-stand-in",
            Self::ExactStandIn => "exact-stand-in",
            Self::Native => "native",
        }
    }
}

/// Resolution details for one font family requested by the document.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct FontStatus {
    /// The family requested by the document (`None` when text named no font).
    pub asked: Option<Name>,
    /// The family that rendered the text (`None` when missing or unknown).
    pub used: Option<Name>,
    /// The resolved face version, when known.
    pub version: Option<Name>,
    /// How the rendered face relates to the requested family.
    pub match_kind: FontMatchKind,
}

/// Missing (`.notdef`) characters grouped by font and coarse Unicode block, with zero raw text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct MissingGlyphGroup {
    /// The font family that rendered `.notdef`, or `None` when unknown.
    pub font: Option<Name>,
    /// Coarse Unicode script or block of the missing characters.
    pub block: UnicodeBlock,
    /// Number of `.notdef` glyphs in this font and block.
    pub count: u32,
}

/// Category of non-font rendering omission or approximation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum OmissionKind {
    /// A chart could not be drawn.
    ChartSkipped,
    /// A picture could not be drawn.
    PictureSkipped,
    /// A SmartArt diagram could not be drawn.
    SmartArtSkipped,
    /// A shape could not be drawn.
    ShapeSkipped,
    /// A document part or its relationships could not be read.
    PartSkipped,
    /// A footnote or endnote reference pointed to a missing note.
    NoteMissing,
    /// Complex-script text could not be shaped and fell back to character mapping.
    ScriptNotShaped,
    /// A font file failed to load.
    FontFileNotRead,
    /// An art page border was omitted because its artwork was not provided.
    ArtBorderNotDrawn,
    /// A page border side of pieces, such as `wave`, was omitted because a mask of its pieces
    /// was not provided.
    BorderPiecesNotDrawn,
    /// A tight or through wrap polygon fell back to box wrapping.
    WrapApproximated,
    /// A style, effect, or feature value was approximated.
    FeatureApproximated,
    /// A glyph outline could not be measured for ink bounds.
    InkNotMeasured,
    /// A document limit or malformed value triggered a fallback reading.
    DocumentLimitOrInvalid,
    /// A metafile or DrawingML detail was approximated or skipped.
    DrawingDetailSkipped,
}

impl OmissionKind {
    /// Stable kebab-case identifier for serialization across borders.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChartSkipped => "chart-skipped",
            Self::PictureSkipped => "picture-skipped",
            Self::SmartArtSkipped => "smartart-skipped",
            Self::ShapeSkipped => "shape-skipped",
            Self::PartSkipped => "part-skipped",
            Self::NoteMissing => "note-missing",
            Self::ScriptNotShaped => "script-not-shaped",
            Self::FontFileNotRead => "font-file-not-read",
            Self::ArtBorderNotDrawn => "art-border-not-drawn",
            Self::BorderPiecesNotDrawn => "border-pieces-not-drawn",
            Self::WrapApproximated => "wrap-approximated",
            Self::FeatureApproximated => "feature-approximated",
            Self::InkNotMeasured => "ink-not-measured",
            Self::DocumentLimitOrInvalid => "document-limit-or-invalid",
            Self::DrawingDetailSkipped => "drawing-detail-skipped",
        }
    }

    /// Human-readable plural label for UI display.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ChartSkipped => "Skipped charts",
            Self::PictureSkipped => "Skipped pictures",
            Self::SmartArtSkipped => "Skipped SmartArt diagrams",
            Self::ShapeSkipped => "Skipped shapes",
            Self::PartSkipped => "Skipped document parts",
            Self::NoteMissing => "Missing footnote or endnote targets",
            Self::ScriptNotShaped => "Unshaped complex-script runs",
            Self::FontFileNotRead => "Unreadable font files",
            Self::ArtBorderNotDrawn => "Omitted art page borders",
            Self::BorderPiecesNotDrawn => "Omitted page borders of pieces",
            Self::WrapApproximated => "Approximated wrap polygons",
            Self::FeatureApproximated => "Approximated styles or features",
            Self::InkNotMeasured => "Unmeasured glyph ink bounds",
            Self::DocumentLimitOrInvalid => "Malformed values or document limits",
            Self::DrawingDetailSkipped => "Approximated vector or DrawingML details",
        }
    }

    /// Whether this omission represents missing or unrendered content (`Degraded`) rather than
    /// an approximation (`Approximate`).
    #[must_use]
    pub const fn is_degraded(self) -> bool {
        matches!(
            self,
            Self::ChartSkipped
                | Self::PictureSkipped
                | Self::SmartArtSkipped
                | Self::ShapeSkipped
                | Self::PartSkipped
                | Self::NoteMissing
                | Self::ScriptNotShaped
                | Self::FontFileNotRead
        )
    }
}

/// One specific human-readable feature or value note inside an [`Omission`] category.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct OmissionDetail {
    /// Plain-English description with zero raw XML or document text.
    pub label: &'static str,
    /// Number of occurrences across the document.
    pub count: u32,
}

/// Counted summary of one category of rendering omission or approximation.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Omission {
    /// Category of omission or approximation.
    pub kind: OmissionKind,
    /// Total occurrences across the document.
    pub count: u32,
    /// Specific feature or value breakdowns within this category, sorted by count descending.
    pub details: Vec<OmissionDetail>,
}

impl Omission {
    /// Whether this omission causes `FidelityLevel::Degraded`.
    #[must_use]
    pub const fn degraded(&self) -> bool {
        self.kind.is_degraded()
    }
}

/// Complete typed rendering fidelity report for a laid-out document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FidelityReport {
    /// Overall fidelity tier (`Exact`, `Approximate`, or `Degraded`).
    pub level: FidelityLevel,
    /// Every font requested by the document, sorted worst-first (`Missing` -> `Native`).
    pub fonts: Vec<FontStatus>,
    /// Rendered `.notdef` characters grouped by font and Unicode block.
    pub missing_glyphs: Vec<MissingGlyphGroup>,
    /// Counted non-font omissions and approximations.
    pub omissions: Vec<Omission>,
}

/// Accumulated count and per-detail breakdown for one [`OmissionKind`].
#[derive(Default)]
struct OmissionBucket {
    count: u32,
    details: BTreeMap<&'static str, u32>,
}

impl FidelityReport {
    /// Derives one typed fidelity report from deduplicated per-family font records and
    /// accumulated warnings.
    #[must_use]
    pub(crate) fn from_parts(font_records: &[FontRecord], warnings: &Warnings) -> Self {
        let mut fonts: Vec<FontStatus> = font_records.iter().map(font_status_of).collect();
        let mut missing_glyph_counts: BTreeMap<(Option<Name>, UnicodeBlock), u32> = BTreeMap::new();
        let mut omission_buckets: BTreeMap<OmissionKind, OmissionBucket> = BTreeMap::new();

        for (warning, count) in warnings.iter() {
            classify_warning(
                warning,
                count,
                &mut missing_glyph_counts,
                &mut omission_buckets,
            );
        }

        fonts.sort_by(|a, b| {
            a.match_kind
                .cmp(&b.match_kind)
                .then_with(|| lower_opt(a.asked.as_ref()).cmp(&lower_opt(b.asked.as_ref())))
                .then_with(|| lower_opt(a.used.as_ref()).cmp(&lower_opt(b.used.as_ref())))
        });

        let mut missing_glyphs: Vec<MissingGlyphGroup> = missing_glyph_counts
            .into_iter()
            .map(|((font, block), count)| MissingGlyphGroup { font, block, count })
            .collect();
        missing_glyphs.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| lower_opt(a.font.as_ref()).cmp(&lower_opt(b.font.as_ref())))
                .then_with(|| a.block.cmp(&b.block))
        });

        let mut omissions: Vec<Omission> = omission_buckets
            .into_iter()
            .map(|(kind, bucket)| {
                let mut details: Vec<OmissionDetail> = bucket
                    .details
                    .into_iter()
                    .map(|(label, count)| OmissionDetail { label, count })
                    .collect();
                details.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(b.label)));
                Omission {
                    kind,
                    count: bucket.count,
                    details,
                }
            })
            .collect();
        omissions.sort_by(|a, b| {
            b.degraded()
                .cmp(&a.degraded())
                .then_with(|| a.kind.cmp(&b.kind))
        });

        let level = compute_level(&fonts, &missing_glyphs, &omissions);
        Self {
            level,
            fonts,
            missing_glyphs,
            omissions,
        }
    }
}

fn font_match_kind_of(kind: &str) -> FontMatchKind {
    match kind {
        "native" => FontMatchKind::Native,
        "missing" => FontMatchKind::Missing,
        "exact-stand-in" => FontMatchKind::ExactStandIn,
        "metric-stand-in" => FontMatchKind::MetricStandIn,
        "other-version" => FontMatchKind::OtherVersion,
        "fallback" => FontMatchKind::Fallback,
        _ => FontMatchKind::Widths,
    }
}

fn font_status_of(record: &FontRecord) -> FontStatus {
    FontStatus {
        asked: record.asked.clone(),
        used: record.used.clone(),
        version: record.version.clone(),
        match_kind: font_match_kind_of(record.outcome.match_kind()),
    }
}

fn lower_opt(name: Option<&Name>) -> String {
    name.map_or_default(|n| n.as_str().to_ascii_lowercase())
}

fn add_omission(
    omissions: &mut BTreeMap<OmissionKind, OmissionBucket>,
    kind: OmissionKind,
    detail: Option<&'static str>,
    count: u32,
) {
    let bucket = omissions.entry(kind).or_default();
    bucket.count = bucket.count.saturating_add(count);
    if let Some(label) = detail {
        bucket
            .details
            .entry(label)
            .and_modify(|existing| *existing = existing.saturating_add(count))
            .or_insert(count);
    }
}

fn classify_warning(
    warning: &Warning,
    count: u32,
    missing_glyphs: &mut BTreeMap<(Option<Name>, UnicodeBlock), u32>,
    omissions: &mut BTreeMap<OmissionKind, OmissionBucket>,
) {
    match warning {
        Warning::Docx(docx) => classify_docx_warning(docx, count, missing_glyphs, omissions),
        Warning::Pdf(_) => add_omission(omissions, OmissionKind::DrawingDetailSkipped, None, count),
        Warning::PictureNotWrittenAgain { .. } => add_omission(
            omissions,
            OmissionKind::FeatureApproximated,
            Some("Original embedded image kept"),
            count,
        ),
        Warning::SignatureBroken | Warning::NoteKept => {}
    }
}

fn classify_docx_warning(
    warning: &DocxWarning,
    count: u32,
    missing_glyphs: &mut BTreeMap<(Option<Name>, UnicodeBlock), u32>,
    omissions: &mut BTreeMap<OmissionKind, OmissionBucket>,
) {
    if let DocxWarning::GlyphMissing {
        font,
        block,
        count: glyph_count,
    } = warning
    {
        let total = glyph_count.saturating_mul(count);
        missing_glyphs
            .entry((font.clone(), *block))
            .and_modify(|existing| *existing = existing.saturating_add(total))
            .or_insert(total);
        return;
    }
    if let Some(kind) = omission_kind_of(warning) {
        add_omission(omissions, kind, omission_detail_of(warning), count);
    }
}

fn omission_kind_of(warning: &DocxWarning) -> Option<OmissionKind> {
    warning.omission_class().map(omission_kind_from_class)
}

fn omission_kind_from_class(class: &str) -> OmissionKind {
    match class {
        "chart-skipped" => OmissionKind::ChartSkipped,
        "picture-skipped" => OmissionKind::PictureSkipped,
        "smartart-skipped" => OmissionKind::SmartArtSkipped,
        "shape-skipped" => OmissionKind::ShapeSkipped,
        "part-skipped" => OmissionKind::PartSkipped,
        "note-missing" => OmissionKind::NoteMissing,
        "script-not-shaped" => OmissionKind::ScriptNotShaped,
        "font-file-not-read" => OmissionKind::FontFileNotRead,
        "art-border-not-drawn" => OmissionKind::ArtBorderNotDrawn,
        "border-pieces-not-drawn" => OmissionKind::BorderPiecesNotDrawn,
        "wrap-approximated" => OmissionKind::WrapApproximated,
        "ink-not-measured" => OmissionKind::InkNotMeasured,
        "document-limit-or-invalid" => OmissionKind::DocumentLimitOrInvalid,
        "drawing-detail-skipped" => OmissionKind::DrawingDetailSkipped,
        _ => OmissionKind::FeatureApproximated,
    }
}

fn omission_detail_of(warning: &DocxWarning) -> Option<&'static str> {
    match warning {
        DocxWarning::ValueNotSupported { .. } => Some("Unsupported style or attribute value"),
        DocxWarning::FeatureNotSupported { feature, .. } => Some(docx_feature_label(*feature)),
        DocxWarning::InvalidValue { .. } => Some("Invalid attribute value"),
        DocxWarning::NoteIdRepeated { .. } => Some("Duplicate footnote or endnote ID"),
        DocxWarning::UndeclaredPrefix { .. } => Some("Undeclared XML namespace prefix"),
        DocxWarning::LimitReached { .. } => Some("Document complexity limit reached"),
        DocxWarning::Metafile { .. } => Some("Metafile graphic detail"),
        DocxWarning::Svg { .. } => Some("SVG picture detail"),
        DocxWarning::HyphenationPatternsMissing { .. } => Some("Hyphenation patterns missing"),
        DocxWarning::DrawingMl { warning, .. } => Some(drawingml_detail_label(warning)),
        _ => None,
    }
}

fn docx_feature_label(feature: DocxFeature) -> &'static str {
    match feature {
        DocxFeature::VmlGeometry => "Custom VML shape outline",
        DocxFeature::VmlRotation => "Rotated VML shape or picture",
        DocxFeature::VmlPictureColors => "VML picture color adjustment",
        DocxFeature::VmlPictureTextBox => "Text box inside a VML picture",
        DocxFeature::TextFill => "Gradient or transparent text fill",
        DocxFeature::TextEffect => "Text shadow, glow, or outline effect",
        DocxFeature::TextOutlineFill => "Gradient or transparent text outline",
        DocxFeature::MathStructure => "Unsupported equation structure",
        DocxFeature::DoubleStrike => "Double strikethrough",
        DocxFeature::EastAsianLayout => "East Asian emphasis or combined text",
        DocxFeature::AutoHyphenation => "Automatic hyphenation",
        DocxFeature::SectionTextDirection => "Vertical or rotated section text",
        DocxFeature::FootnotePosition => "Custom footnote placement",
        DocxFeature::EndnotePosition => "End-of-section endnote placement",
        DocxFeature::TextAlignment => "Vertical line text alignment",
        DocxFeature::ParagraphTextDirection => "Rotated paragraph text in frame",
        DocxFeature::TurnedTextBox => "Rotated text box",
        DocxFeature::MirrorIndents => "Mirrored page indents",
        DocxFeature::GridRightIndent => "Grid-snapped right indent",
        DocxFeature::FrameOverlap => "Non-overlapping frame adjustment",
        DocxFeature::TextBoxTightWrap => "Tight text wrapping around text box",
        DocxFeature::RowAlignment => "Row-specific table alignment",
        DocxFeature::RowCellSpacing => "Row-specific cell spacing",
        DocxFeature::HtmlDiv => "HTML div borders",
        DocxFeature::GroupTransform(_) => "Rotated or flipped drawing group",
        DocxFeature::SymbolExtension => "Extended symbol character",
        DocxFeature::AlternateChoice => "Alternate markup fallback",
        DocxFeature::BidirectionalEmbedding => "Bidirectional text override",
        DocxFeature::PageNumberElement => "Inline page number element",
        DocxFeature::DateBlock => "Inline date element",
        DocxFeature::BetweenBorder => "Between-paragraph border",
        DocxFeature::BarBorder => "Paragraph bar border",
        DocxFeature::MathElement => "Unsupported element in equation",
        DocxFeature::ChartLabels => "Chart title, legend, or axis labels",
        DocxFeature::PictureBullet => "Picture list bullet",
        DocxFeature::NoteMarkInBox => "Note mark inside text box or frame",
        DocxFeature::DataLabels => "Chart data labels",
        DocxFeature::SliceOutline => "Pie chart slice outline",
        DocxFeature::DisplayUnits => "Chart axis display units",
        DocxFeature::DisplayUnitLabel => "Chart display unit label",
        DocxFeature::ContinuationNotice => "Split footnote or endnote continuation notice",
        DocxFeature::Trendline => "Chart trendline",
        DocxFeature::TrendlineLabel => "Chart trendline label",
        DocxFeature::ErrorBars => "Chart error bars",
        _ => "Unsupported document feature",
    }
}

fn drawingml_detail_label(warning: &DrawingMlWarning) -> &'static str {
    match warning {
        DrawingMlWarning::FeatureNotSupported { feature } => match feature {
            DrawingMlFeature::PictureFill => "Picture shape fill",
            DrawingMlFeature::PatternFill => "Pattern shape fill",
            DrawingMlFeature::GroupFill => "Group shape fill",
            DrawingMlFeature::GradientFill => "Gradient fill",
            DrawingMlFeature::LineFill => "Patterned or picture line fill",
            DrawingMlFeature::Turn => "Arbitrary shape rotation",
            DrawingMlFeature::ShapedPicture => "Non-rectangular cropped picture",
            DrawingMlFeature::PictureLine => "Dashed or compound picture border",
            DrawingMlFeature::PictureEffect => "Picture color effect",
            DrawingMlFeature::ColorModifier => "Drawing color adjustment",
            DrawingMlFeature::ColorModel => "HSL or scRGB drawing color",
            DrawingMlFeature::Shadow => "Shape or picture shadow",
            DrawingMlFeature::Glow => "Shape or picture glow",
            DrawingMlFeature::SoftEdge => "Shape or picture soft edge",
            DrawingMlFeature::Reflection => "Shape or picture reflection",
            DrawingMlFeature::OtherEffect => "Shape or picture visual effect",
            DrawingMlFeature::ThreeD => "3-D shape or picture effect",
            DrawingMlFeature::ThemeStyle => "Theme drawing style",
            DrawingMlFeature::LineDash => "Dashed shape line",
            DrawingMlFeature::LineEnd => "Arrowhead or line end",
            DrawingMlFeature::CompoundOutline => "Compound shape outline",
            _ => "Unsupported drawing feature",
        },
        _ => "Unsupported drawing value",
    }
}

fn compute_level(
    fonts: &[FontStatus],
    missing_glyphs: &[MissingGlyphGroup],
    omissions: &[Omission],
) -> FidelityLevel {
    let degraded = !missing_glyphs.is_empty()
        || fonts
            .iter()
            .any(|font| font.match_kind == FontMatchKind::Missing)
        || omissions.iter().any(Omission::degraded);
    if degraded {
        return FidelityLevel::Degraded;
    }
    let approximate = !omissions.is_empty()
        || fonts.iter().any(|font| {
            matches!(
                font.match_kind,
                FontMatchKind::Fallback | FontMatchKind::Widths | FontMatchKind::OtherVersion
            )
        });
    if approximate {
        FidelityLevel::Approximate
    } else {
        FidelityLevel::Exact
    }
}

#[cfg(test)]
mod tests {
    use f_office_docx::testing::{self, WordParts as _};
    use f_office_docx::{Drawing, FontOutcome, FontRecord, Reason, SubstituteLayout, UnicodeBlock};
    use f_office_warnings::Name;

    use super::{
        FidelityLevel, FidelityReport, FontMatchKind, FontStatus, MissingGlyphGroup, Omission,
        OmissionKind,
    };
    use crate::test_fonts::{CARLITO_RUN, carlito};
    use crate::{Document, FontDb, Options, Warning, Warnings};

    fn docx_with(body: &str, theme: bool) -> Vec<u8> {
        let mut pkg = testing::docx(body).plain_styles();
        if theme {
            pkg = pkg
                .relationship(testing::DOCUMENT, "th", "theme", "theme/theme1.xml")
                .part(
                    "word/theme/theme1.xml",
                    r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme name="Test"><a:majorFont><a:latin typeface="Calibri"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#,
                );
        }
        pkg.zip().unwrap()
    }

    #[test]
    fn custom_uninstalled_font_falling_back_to_carlito_is_fallback_not_exact() {
        let rpr = r#"<w:rPr><w:rFonts w:ascii="MyBrandFont" w:hAnsi="MyBrandFont"/></w:rPr>"#;
        let body =
            format!("<w:p><w:pPr>{rpr}</w:pPr><w:r>{rpr}<w:t>Hello custom font</w:t></w:r></w:p>");
        let bytes = docx_with(&body, true);
        let fonts = carlito();
        let opened = Document::open(&bytes, &fonts, &Options::base()).unwrap();
        let report = opened.value.fidelity();

        assert_eq!(report.level, FidelityLevel::Approximate, "{report:?}");
        let custom = report
            .fonts
            .iter()
            .find(|font| font.asked.as_ref().map(Name::as_str) == Some("MyBrandFont"))
            .expect("MyBrandFont must appear in fidelity report");
        assert_eq!(custom.match_kind, FontMatchKind::Fallback);
        assert_ne!(custom.match_kind, FontMatchKind::ExactStandIn);
        assert_eq!(custom.used.as_ref().map(Name::as_str), Some("Carlito"));
    }

    #[test]
    fn native_font_reports_exact_and_native_match_kind() {
        let body = format!(
            "<w:p><w:pPr>{CARLITO_RUN}</w:pPr><w:r>{CARLITO_RUN}<w:t>Native Carlito text</w:t></w:r></w:p>"
        );
        let bytes = docx_with(&body, false);
        let fonts = carlito();
        let mut options = Options::base();
        options
            .configuration
            .fonts
            .installed
            .insert("Carlito".to_owned(), true);
        let opened = Document::open(&bytes, &fonts, &options).unwrap();
        let report = opened.value.fidelity();

        assert_eq!(report.level, FidelityLevel::Exact, "{report:?}");
        assert_eq!(report.missing_glyphs, []);
        assert_eq!(report.omissions, []);
        assert!(report.fonts.iter().any(|font| {
            font.asked.as_ref().map(Name::as_str) == Some("Carlito")
                && font.used.as_ref().map(Name::as_str) == Some("Carlito")
                && font.match_kind == FontMatchKind::Native
        }));
    }

    #[test]
    fn missing_notdef_glyphs_report_degraded_without_leaking_text() {
        let secret_cjk = "漢字";
        let body = format!(
            "<w:p><w:pPr>{CARLITO_RUN}</w:pPr><w:r>{CARLITO_RUN}<w:t>Hello {secret_cjk}</w:t></w:r></w:p>"
        );
        let bytes = docx_with(&body, false);
        let fonts = carlito();
        let mut options = Options::base();
        options
            .configuration
            .fonts
            .installed
            .insert("Carlito".to_owned(), true);
        let opened = Document::open(&bytes, &fonts, &options).unwrap();

        // Warning::GlyphMissing must never contain raw document text.
        let glyph_warnings: Vec<_> = opened
            .warnings
            .iter()
            .filter_map(|(warning, _)| match warning {
                Warning::Docx(f_office_docx::Warning::GlyphMissing { font, block, count }) => {
                    assert!(!warning.to_string().contains(secret_cjk));
                    Some((font.clone(), *block, *count))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            glyph_warnings,
            vec![(Some(Name::new("Carlito")), UnicodeBlock::Cjk, 2)]
        );

        let report = opened.value.fidelity();
        assert_eq!(report.level, FidelityLevel::Degraded);
        assert_eq!(
            report.missing_glyphs,
            vec![MissingGlyphGroup {
                font: Some(Name::new("Carlito")),
                block: UnicodeBlock::Cjk,
                count: 2,
            }]
        );
    }

    #[test]
    fn missing_font_with_empty_font_db_reports_degraded_missing() {
        let rpr = r#"<w:rPr><w:rFonts w:ascii="MyBrandFont" w:hAnsi="MyBrandFont"/></w:rPr>"#;
        let body =
            format!("<w:p><w:pPr>{rpr}</w:pPr><w:r>{rpr}<w:t>No fonts loaded</w:t></w:r></w:p>");
        let bytes = docx_with(&body, false);
        let opened = Document::open(&bytes, &FontDb::new(), &Options::base()).unwrap();
        let report = opened.value.fidelity();

        assert_eq!(report.level, FidelityLevel::Degraded);
        assert_eq!(report.fonts[0].match_kind, FontMatchKind::Missing);
        assert_eq!(
            report.fonts[0].asked.as_ref().map(Name::as_str),
            Some("MyBrandFont")
        );
    }

    #[test]
    fn sorts_fonts_worst_first_and_aggregates_omissions() {
        let mut warnings = Warnings::new();
        warnings.push(Warning::Docx(f_office_docx::Warning::DrawingSkipped {
            drawing: Drawing::Chart,
            part: Name::new("word/document.xml"),
            reason: Reason::Unsupported,
        }));
        warnings.push(Warning::Docx(f_office_docx::Warning::ArtBorderNotDrawn {
            style: "apples",
            size: 12,
        }));

        let records = vec![
            FontRecord::new(
                Some(Name::new("Arial")),
                Some(Name::new("Arimo CF")),
                Some(Name::new("7.06.1")),
                FontOutcome::Substituted(SubstituteLayout::Exact),
            ),
            FontRecord::new(
                Some(Name::new("BrandSans")),
                Some(Name::new("Carlito CF")),
                Some(Name::new("1.103")),
                FontOutcome::Substituted(SubstituteLayout::Fallback),
            ),
            FontRecord::new(
                Some(Name::new("Georgia")),
                Some(Name::new("Gelasio")),
                None,
                FontOutcome::Substituted(SubstituteLayout::Widths),
            ),
            FontRecord::new(
                Some(Name::new("AbsentFont")),
                None,
                None,
                FontOutcome::Missing,
            ),
            FontRecord::new(
                Some(Name::new("Carlito")),
                Some(Name::new("Carlito")),
                Some(Name::new("1.103")),
                FontOutcome::Native,
            ),
        ];

        let report = FidelityReport::from_parts(&records, &warnings);
        assert_eq!(report.level, FidelityLevel::Degraded);
        let kinds: Vec<FontMatchKind> = report.fonts.iter().map(|f| f.match_kind).collect();
        assert_eq!(
            kinds,
            vec![
                FontMatchKind::Missing,
                FontMatchKind::Fallback,
                FontMatchKind::Widths,
                FontMatchKind::ExactStandIn,
                FontMatchKind::Native,
            ]
        );
        assert_eq!(
            report.fonts[0],
            FontStatus {
                asked: Some(Name::new("AbsentFont")),
                used: None,
                version: None,
                match_kind: FontMatchKind::Missing,
            }
        );
        assert_eq!(
            report.omissions,
            vec![
                Omission {
                    kind: OmissionKind::ChartSkipped,
                    count: 1,
                    details: Vec::new(),
                },
                Omission {
                    kind: OmissionKind::ArtBorderNotDrawn,
                    count: 1,
                    details: Vec::new(),
                },
            ]
        );
        assert!(report.omissions[0].degraded());
        assert!(!report.omissions[1].degraded());
    }

    #[test]
    fn collects_specific_omission_details() {
        let mut warnings = Warnings::new();
        warnings.push(Warning::Docx(f_office_docx::Warning::FeatureNotSupported {
            part: Name::new("word/document.xml"),
            feature: f_office_docx::warnings::Feature::EastAsianLayout,
        }));
        warnings.push(Warning::Docx(f_office_docx::Warning::FeatureNotSupported {
            part: Name::new("word/document.xml"),
            feature: f_office_docx::warnings::Feature::EastAsianLayout,
        }));
        warnings.push(Warning::Docx(f_office_docx::Warning::FeatureNotSupported {
            part: Name::new("word/document.xml"),
            feature: f_office_docx::warnings::Feature::DoubleStrike,
        }));

        let records = vec![FontRecord::new(
            Some(Name::new("Segoe UI Symbol")),
            Some(Name::new("Celeborn CF")),
            Some(Name::new("6.27.1")),
            FontOutcome::Substituted(SubstituteLayout::Fallback),
        )];

        let report = FidelityReport::from_parts(&records, &warnings);
        assert_eq!(report.level, FidelityLevel::Approximate);
        assert_eq!(report.fonts.len(), 1);
        assert_eq!(report.fonts[0].match_kind, FontMatchKind::Fallback);
        assert_eq!(report.omissions.len(), 1);
        assert_eq!(report.omissions[0].kind, OmissionKind::FeatureApproximated);
        assert_eq!(report.omissions[0].count, 3);
        assert_eq!(
            report.omissions[0].details,
            vec![
                super::OmissionDetail {
                    label: "East Asian emphasis or combined text",
                    count: 2,
                },
                super::OmissionDetail {
                    label: "Double strikethrough",
                    count: 1,
                },
            ]
        );
    }

    #[test]
    fn verified_metric_stand_ins_are_exact_while_unverified_widths_are_approximate() {
        let exact_records = vec![
            FontRecord::new(
                Some(Name::new("Aptos")),
                Some(Name::new("Intos CF")),
                Some(Name::new("2.01.1")),
                FontOutcome::Substituted(SubstituteLayout::Metrics),
            ),
            FontRecord::new(
                Some(Name::new("Calibri")),
                Some(Name::new("Celeborn CF")),
                Some(Name::new("6.27.1")),
                FontOutcome::Substituted(SubstituteLayout::Metrics),
            ),
        ];
        let exact_report = FidelityReport::from_parts(&exact_records, &Warnings::new());
        assert_eq!(exact_report.level, FidelityLevel::Exact);
        assert_eq!(exact_report.fonts.len(), 2);
        assert!(
            exact_report
                .fonts
                .iter()
                .all(|f| f.match_kind == FontMatchKind::MetricStandIn)
        );

        let approx_records = vec![FontRecord::new(
            Some(Name::new("Calibri")),
            Some(Name::new("Carlito")),
            Some(Name::new("1.104")),
            FontOutcome::Substituted(SubstituteLayout::Widths),
        )];
        let approx_report = FidelityReport::from_parts(&approx_records, &Warnings::new());
        assert_eq!(approx_report.level, FidelityLevel::Approximate);
        assert_eq!(approx_report.fonts[0].match_kind, FontMatchKind::Widths);
    }

    #[test]
    fn omission_and_font_match_classes_round_trip() {
        let all_omissions = [
            OmissionKind::ChartSkipped,
            OmissionKind::PictureSkipped,
            OmissionKind::SmartArtSkipped,
            OmissionKind::ShapeSkipped,
            OmissionKind::PartSkipped,
            OmissionKind::NoteMissing,
            OmissionKind::ScriptNotShaped,
            OmissionKind::FontFileNotRead,
            OmissionKind::ArtBorderNotDrawn,
            OmissionKind::BorderPiecesNotDrawn,
            OmissionKind::WrapApproximated,
            OmissionKind::FeatureApproximated,
            OmissionKind::InkNotMeasured,
            OmissionKind::DocumentLimitOrInvalid,
            OmissionKind::DrawingDetailSkipped,
        ];
        for kind in all_omissions {
            assert_eq!(super::omission_kind_from_class(kind.as_str()), kind);
        }
        assert_eq!(
            super::omission_kind_from_class("future-omission-kind"),
            OmissionKind::FeatureApproximated
        );

        let all_font_kinds = [
            FontMatchKind::Missing,
            FontMatchKind::Fallback,
            FontMatchKind::Widths,
            FontMatchKind::OtherVersion,
            FontMatchKind::MetricStandIn,
            FontMatchKind::ExactStandIn,
            FontMatchKind::Native,
        ];
        for kind in all_font_kinds {
            assert_eq!(super::font_match_kind_of(kind.as_str()), kind);
        }
    }
}
