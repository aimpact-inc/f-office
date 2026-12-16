//! Public API of F-Office.
//!
//! F-Office renders Office Open XML documents the way Microsoft Office does, starting with
//! Word's DOCX format. This crate opens a file and lays it out into a display list, which
//! `f-office-raster` draws as pixels, or writes it as a PDF file. The other `f-office-*` crates
//! are internal and have no stability promise before 1.0.

use std::fmt;

mod blank;
mod block_formats;
pub mod edit;
mod export;
mod fidelity;
mod font_needs;
mod incremental;
mod outline;
pub mod package_check;
mod pdf_nav;
mod pictures;
mod redline;
mod review;
mod search;
#[cfg(any(test, feature = "development"))]
pub mod suite;
mod unlaid;

pub use blank::{BlankDocument, BlankError, PageSize, blank_document};
pub use block_formats::block_formats;
pub use fidelity::{
    FidelityLevel, FidelityReport, FontMatchKind, FontStatus, MissingGlyphGroup, Omission,
    OmissionDetail, OmissionKind,
};
pub use font_needs::{FontNeed, font_needs};
pub use incremental::{LayoutContinuation, LayoutProgress, PreparedDocument};
pub use outline::OutlineEntry;
pub use redline::redline;
pub use review::{CommentInfo, MarkupMode, PageBox, Revision, RevisionKind};
pub use search::{MatchBox, SearchOptions, SearchQuery, TextMatch};
pub use unlaid::UnlaidDocument;

#[cfg(any(test, feature = "development"))]
use f_office_docx::PlacedLine;
use f_office_docx::TextMap;
use f_office_fonts::FontDb;
use f_office_opc::Package;

/// The configuration: the setup of Word's machine and the user's choice of fonts, and the types
/// of its keys.
pub use f_office_docx::configuration;
/// Why a target's ID names no target, or the configuration or the target's profile does not
/// read: the error of `Target::from_str` and of [`Error::Configuration`].
pub use f_office_docx::configuration::Error as ConfigurationError;
/// Opt-in Word field formula evaluation (`=`, numeric picture switches, and table grids).
pub use f_office_docx::fields_eval;
/// The editable source of a document and the transactions that edit it.
pub use f_office_docx::transaction;
pub use f_office_docx::{
    ART_PICTURES_BYTE_LIMIT, ART_PICTURES_CLIP_DEPTH_LIMIT, ART_PICTURES_COMMAND_LIMIT,
    ART_PICTURES_REACH_LIMIT, ART_PICTURES_SHAPE_LIMIT, ART_PICTURES_SIZE_LIMIT, Address,
    AddressError, AddressStep, ArtPictures, ArtPicturesError, ArtPicturesFault, CellFrame,
    CellPlace, CheckpointDisabled, Configuration, ContentKind, DateTime, DirtyPage, EditFailure,
    EditableLayoutEngine, EndHyphen, FastPathBailout, HyphenationLanguage, HyphenationLoadError,
    HyphenationPatterns, IncrementalEditUpdate, LineTextEnd, LineTurn, LinkTarget,
    NumberSeparators, NumberSeparatorsError, ParagraphHead, ReflowReason, StoryBookmark, StoryLink,
    StoryParagraph, Target, TextBlock, TextBlockKind, TextCluster, TextLine, TextStory,
};
pub use f_office_docx::{
    Alignment, BlockFormat, BlockFormats, BorderLine, BorderSide, BorderStyle, CellFormat,
    DashStyle, Depth, FieldKind, FontLook, FormattedBlock, Gap, HighlightColor, Indent,
    LineSpacing, LineStyle, ListItem, Merge, ParagraphFormat, ParagraphLook, Relief, Spacing,
    Strike, TableFormat, TextSpan, Underline, VerticalAlign,
};
pub use f_office_fonts::FaceStyle;
pub use f_office_fonts::FontDb as FontDatabase;
pub use f_office_opc::{
    CompoundFile, Error as PackageError, Limits, RandomAccessRead, WriteError, XmlLimits,
};
pub use f_office_paint::{DisplayList, ImageFault, ImageFormat, Page};
pub use f_office_units::Length;
pub use f_office_warnings::Name;

/// The warnings of the DOCX layout, which [`Warning::Docx`] holds, and the types of their
/// fields.
pub mod docx {
    pub use f_office_docx::{
        ChartReason, Drawing, DrawingMlFeature, DrawingMlWarning, Feature, FontOutcome, FontRecord,
        GroupTransform, Limit, MetafileRecordType, MetafileWarning, NoteKind, ReadAs, Reason,
        SubstituteLayout, SvgWarning, UnicodeBlock, ValuePlace, Warning,
    };
    pub use f_office_fonts::ShapeFailure;
}

/// The warnings of the PDF writer, which [`Warning::Pdf`] holds.
pub mod pdf {
    pub use f_office_pdf::Warning;
}

// A finished display list, and the document that holds
// it, stay `Send + Sync`.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<DisplayList>();
    shared::<Document>();
};

/// Timing spans of the rendering stages: `open` (the package),
/// `docx` (reading the parts and the layout), `layout` (the layout passes inside `docx`) and
/// `pdf` (writing the PDF file), recorded on a thread that called [`timing::arm`].
#[cfg(feature = "timing")]
pub mod timing {
    pub use f_office_docx::timing::{arm, take};
}

/// Why a document could not be rendered.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The package could not be read.
    Package(f_office_opc::Error),
    /// The DOCX content could not be laid out.
    Docx(f_office_docx::Error),
    /// The pages could not be written as PDF.
    Pdf(f_office_pdf::Error),
    /// The configuration or the target's profile does not read.
    Configuration(ConfigurationError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Package(_) => "the package could not be read",
            Self::Docx(_) => "the DOCX content could not be laid out",
            Self::Pdf(_) => "the pages could not be written as PDF",
            Self::Configuration(_) => "the configuration or the target's profile does not read",
        })
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Package(error) => error,
            Self::Docx(error) => error,
            Self::Pdf(error) => error,
            Self::Configuration(error) => error,
        })
    }
}

/// What a rendering left out of the file, or drew in another way than the file asks, while it
/// went on with the rest. A warning holds no content of the document, only the names that the
/// file uses to point at a part or a font, cut and with printable characters only ([`Name`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Warning {
    /// A warning of the DOCX layout.
    Docx(docx::Warning),
    /// A warning of the PDF writer.
    Pdf(pdf::Warning),
    /// A picture whose file the target's PDF writer writes again, such as each JPEG file at
    /// its quality, and that keeps its own file because its data does not decode.
    PictureNotWrittenAgain {
        /// The picture's format.
        format: ImageFormat,
    },
    /// An edit changed a package that holds a digital signature, which no longer matches the
    /// changed parts ([`edit::apply`]).
    SignatureBroken,
    /// A removed or replaced element held the reference of a footnote or an endnote, whose note
    /// stays in its part ([`edit::apply`]).
    NoteKept,
}

impl Warning {
    /// The warning's kind, a short name that stays the same across versions and holds no name
    /// of the file, such as `font-substituted`, for a caller that counts warnings or writes them
    /// where the names of the file may not go.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Docx(warning) => warning.kind(),
            Self::Pdf(warning) => warning.kind(),
            Self::PictureNotWrittenAgain { .. } => "picture-not-written-again",
            Self::SignatureBroken => "signature-broken",
            Self::NoteKept => "note-kept",
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Docx(warning) => warning.fmt(f),
            Self::Pdf(warning) => warning.fmt(f),
            Self::PictureNotWrittenAgain { format } => write!(
                f,
                "a picture in {format} format keeps its own file, which the target's PDF writer \
                 writes again: its data does not decode"
            ),
            Self::SignatureBroken => f.write_str(
                "the package holds a digital signature, which the edits break: sign the new file again",
            ),
            Self::NoteKept => f.write_str(
                "a removed block held the reference of a footnote or an endnote, and the note stays in its part: remove it by its part and path if it must go",
            ),
        }
    }
}

/// The warnings of a call, each distinct warning once with the number of times it came.
pub type Warnings = f_office_warnings::Warnings<Warning>;

/// The value of a call with its warnings.
pub type Warned<T> = f_office_warnings::Warned<T, Warning>;

/// The error chain of `error`: its own text, then the text of each cause that
/// [`source`](std::error::Error::source) gives, joined by `: `. Each error of F-Office writes only
/// its own text and gives its cause through `source`, so a place that shows an error to a person
/// writes this, so that the cause stays visible.
#[must_use]
pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        text.push_str(": ");
        text.push_str(&next.to_string());
        cause = next.source();
    }
    text
}

/// Choices for opening a document that the document itself does not make. Start from
/// [`Options::default`] and set the fields that differ, so that a new field breaks no caller.
/// The default lays out for the default target with its defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// The local date and time that `DATE` and `TIME` fields show, as Word shows the time of
    /// printing. Without it, they show the results stored in the file, so that the same file
    /// always gives the same pages.
    pub now: Option<DateTime>,
    /// The name of the document's file, such as `report.docx`, as Word opened it. A `FILENAME`
    /// field of a header or footer shows it without its extension, as Word for Windows shows
    /// the name of the file that it opened when it prints. Without it, such fields show the
    /// results stored in the file, so that the same file always gives the same pages.
    pub file_name: Option<String>,
    /// The configuration of the pages: the target and the setup of Word's machine, such as the
    /// resolution of the printer that Word lays out for ([`Configuration::of`]).
    pub configuration: Configuration,
    /// The development override of the target profile's values, such as quirk variants,
    /// after the configuration.
    #[cfg(any(test, feature = "development"))]
    pub overrides: f_office_docx::profile::Overrides,
    /// The limits that protect the readers against a hostile file: those of the ZIP file and
    /// those of each XML part. A limit of the ZIP file that the file breaks stops the document
    /// ([`Error::Package`]), with an error that names the limit. An XML part that breaks a limit
    /// does not read, and the part policy decides: the main document part and the package's
    /// relationships stop the document ([`Error::Docx`]), and another part is skipped with a
    /// warning.
    pub limits: Limits,
    /// How tracked changes and comments are displayed during layout (defaults to
    /// [`MarkupMode::NoMarkup`]).
    pub markup_mode: MarkupMode,
    /// The hyphenation patterns of the languages that automatic hyphenation may break, which
    /// the caller owns, as it owns its fonts. The default holds the languages that the build
    /// embeds: English, French and Spanish, and with the feature `extended-hyphenation` the
    /// other languages of [`HyphenationLanguage`]. A caller loads another language into its
    /// own value ([`HyphenationPatterns::load`]); a document that asks for automatic hyphenation
    /// warns of each language that the target hyphenates and whose patterns the value lacks.
    pub hyphenation_patterns: HyphenationPatterns,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            now: None,
            file_name: None,
            configuration: Configuration::of(Target::default()),
            #[cfg(any(test, feature = "development"))]
            overrides: f_office_docx::profile::Overrides::default(),
            limits: Limits::default(),
            markup_mode: MarkupMode::NoMarkup,
            hyphenation_patterns: HyphenationPatterns::embedded(),
        }
    }
}

impl Options {
    /// Options for the base target, used by internal layout unit tests written against the base
    /// profile.
    #[cfg(test)]
    pub(crate) fn base() -> Self {
        Self {
            configuration: Configuration::of(Target::base()),
            markup_mode: MarkupMode::AllMarkup,
            ..Self::default()
        }
    }

    /// The options of the layout: the same choices without the limits, which the package
    /// carries to every reader of its parts.
    fn layout(&self) -> f_office_docx::Options {
        let mut layout = f_office_docx::Options::default();
        layout.now = self.now;
        layout.file_name.clone_from(&self.file_name);
        layout.configuration = self.configuration.clone();
        layout.markup_mode = self.markup_mode;
        layout
            .hyphenation_patterns
            .clone_from(&self.hyphenation_patterns);
        #[cfg(any(test, feature = "development"))]
        {
            layout.overrides = self.overrides.clone();
        }
        layout
    }
}

/// A DOCX file opened and laid out once for a target: its display list, which an output draws or
/// writes, the places of its lines, and the text blocks of its body. It holds no state of the
/// parse or the layout: what the layout left out or drew in another way comes out of
/// [`Document::open`] beside it.
#[derive(Clone, Debug)]
pub struct Document {
    list: DisplayList,
    #[cfg(any(test, feature = "development"))]
    lines: Vec<PlacedLine>,
    #[cfg(any(test, feature = "development"))]
    tables: Vec<f_office_docx::TableColumns>,
    text_blocks: Vec<TextBlock>,
    text_map: TextMap,
    revisions: Vec<Revision>,
    comments: Vec<CommentInfo>,
    page_numbers: Vec<String>,
    bookmark_pages: std::collections::BTreeMap<String, String>,
    fidelity: FidelityReport,
    fonts: FontDb,
}

impl Document {
    /// Opens a DOCX file and lays it out into pages for the target of `options`, with the
    /// warnings of what it left out or drew in another way. The layout runs once, here.
    ///
    /// # Errors
    ///
    /// Returns an error when the file is not a readable DOCX package or its content cannot be
    /// laid out, or when the configuration or the target's profile does not read.
    pub fn open(docx: &[u8], fonts: &FontDb, options: &Options) -> Result<Warned<Self>, Error> {
        Self::open_with_art(docx, fonts, &ArtPictures::new(), options)
    }

    /// Opens a DOCX file as [`Document::open`] does, with the pictures of the art page borders
    /// `art`, which the caller adds beside the fonts ([`ArtPictures::add`]). A page border's side
    /// of an art style whose picture `art` lacks is not drawn, with a warning.
    ///
    /// # Errors
    ///
    /// As [`Document::open`].
    pub fn open_with_art(
        docx: &[u8],
        fonts: &FontDb,
        art: &ArtPictures,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        Self::open_with((docx, fonts, art), &options.limits, &options.layout())
    }

    /// Opens a DOCX file from disk and lays it out into pages for the target of `options`,
    /// reading only the ZIP central directory and the parts needed for layout without loading
    /// the entire file into memory.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be opened as a DOCX package, its content cannot be
    /// laid out, or the configuration or target profile does not read.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_file(
        path: &std::path::Path,
        fonts: &FontDb,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        Self::open_file_with_art(path, fonts, &ArtPictures::new(), options)
    }

    /// Opens a DOCX file from disk as [`Document::open_file`] does, with art page-border
    /// pictures `art`.
    ///
    /// # Errors
    ///
    /// As [`Document::open_file`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_file_with_art(
        path: &std::path::Path,
        fonts: &FontDb,
        art: &ArtPictures,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        let package =
            f_office_docx::timing::span("open", || Package::open_file(path, &options.limits))
                .map_err(Error::Package)?;
        Self::open_package((&package, fonts, art), &options.layout())
    }

    /// Opens a DOCX package from a caller-provided random-access byte source (such as a browser
    /// `File.slice()` or OPFS sync handle) without copying the whole archive into memory.
    ///
    /// # Errors
    ///
    /// As [`Document::open`].
    pub fn open_source(
        source: std::sync::Arc<dyn RandomAccessRead>,
        fonts: &FontDb,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        Self::open_source_with_art(source, fonts, &ArtPictures::new(), options)
    }

    /// Opens a DOCX package from a random-access byte source as [`Document::open_source`] does,
    /// with art page-border pictures `art`.
    ///
    /// # Errors
    ///
    /// As [`Document::open`].
    pub fn open_source_with_art(
        source: std::sync::Arc<dyn RandomAccessRead>,
        fonts: &FontDb,
        art: &ArtPictures,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        let package =
            f_office_docx::timing::span("open", || Package::open_source(source, &options.limits))
                .map_err(Error::Package)?;
        Self::open_package((&package, fonts, art), &options.layout())
    }

    /// Opens a DOCX file within `limits` with its fonts and art pictures, and lays it out with
    /// the layout's own options, as [`Document::open_with_art`] does.
    fn open_with(
        (docx, fonts, art): (&[u8], &FontDb, &ArtPictures),
        limits: &Limits,
        layout: &f_office_docx::Options,
    ) -> Result<Warned<Self>, Error> {
        let package = f_office_docx::timing::span("open", || Package::open(docx, limits))
            .map_err(Error::Package)?;
        Self::open_package((&package, fonts, art), layout)
    }

    /// Lays out an already-indexed OPC `package` with `fonts`, `art`, and `layout`.
    fn open_package(
        (package, fonts, art): (&Package, &FontDb, &ArtPictures),
        layout: &f_office_docx::Options,
    ) -> Result<Warned<Self>, Error> {
        let laid_out = f_office_docx::timing::span("docx", || {
            f_office_docx::layout_lines(package, (fonts, art), layout)
        })
        .map_err(|error| match error {
            f_office_docx::Error::Configuration(error) => Error::Configuration(error),
            error => Error::Docx(error),
        })?;
        let (doc, warnings) = incremental::finish_laid_out(laid_out);
        Ok(Warned::new(doc, warnings))
    }

    /// The display list of the pages, the only border between the layout and an output.
    #[must_use]
    pub fn display_list(&self) -> &DisplayList {
        &self.list
    }

    /// Typed rendering fidelity summary derived from layout font records and warnings.
    #[must_use]
    pub fn fidelity(&self) -> &FidelityReport {
        &self.fidelity
    }

    /// Returns the shallow font database snapshot (including any document-embedded fonts) that
    /// laid out this document, so rasterizers and PDF writers always match its `FontId`s.
    #[must_use]
    pub fn fonts(&self) -> &FontDb {
        &self.fonts
    }

    /// The pages in order: the pages of the display list ([`Document::display_list`]).
    #[must_use]
    pub fn pages(&self) -> &[Page] {
        self.list.pages()
    }

    /// The number of pages.
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.pages().len()
    }

    /// The page at `index`, counted from 0, or none past the last page.
    #[must_use]
    pub fn page(&self, index: usize) -> Option<&Page> {
        self.pages().get(index)
    }

    /// The formatted page number text of the page at `index` (counted from 0), respecting section
    /// restarts, page number formats, and chapter prefixes, or none past the last page.
    #[must_use]
    pub fn page_number(&self, index: usize) -> Option<&str> {
        self.page_numbers.get(index).map(String::as_str)
    }

    pub(crate) fn page_numbers(&self) -> &[String] {
        &self.page_numbers
    }

    pub(crate) fn bookmark_pages(&self) -> &std::collections::BTreeMap<String, String> {
        &self.bookmark_pages
    }

    /// The width and the height of the page at `index`, counted from 0, without drawing it, or
    /// none past the last page.
    #[must_use]
    pub fn page_size(&self, index: usize) -> Option<(Length, Length)> {
        self.page(index).map(|page| (page.width(), page.height()))
    }

    /// The paragraphs and tables of the body in the order of the document, each with its
    /// address, which counts from 1, its kind with its style and text, and the indices of the
    /// pages that its lines lie on, which count from 0 as [`Document::page`] does. The pages are
    /// those of this document's layout, so of the configuration that it was opened with
    /// ([`Options::configuration`]): the same file can give other pages for another target.
    /// The paragraphs of a table's cells follow the table. Headers, footers, notes and text
    /// boxes are not text blocks.
    #[must_use]
    pub fn text_blocks(&self) -> &[TextBlock] {
        &self.text_blocks
    }

    /// Tracked revisions collected from the document before layout projection, each with its
    /// revision identifier, kind, author, date, body address, plain text, and laid-out page boxes
    /// where visible.
    #[must_use]
    pub fn revisions(&self) -> &[Revision] {
        &self.revisions
    }

    /// Comments collected from `word/comments.xml`, `word/commentsExtended.xml`, and main-body
    /// comment anchors, including parent thread links, resolution status, and laid-out page boxes.
    #[must_use]
    pub fn comments(&self) -> &[CommentInfo] {
        &self.comments
    }

    /// The text map of the page at `index`, counted from 0 (**Text map**): its lines in reading
    /// order, the header first, then the body, the endnotes, the frames, the text boxes, the
    /// footnotes and the footer.
    /// Each line names its story and its paragraph in [`Document::story_text`], with its range
    /// of the paragraph's text, its line box and its clusters in visual order with their edges
    /// on the page. It is empty past the last page.
    #[must_use]
    pub fn text_map(&self, index: usize) -> Vec<TextLine> {
        self.text_map.page(index)
    }

    /// The text maps of the pages at `indices`, each as [`Document::text_map`] gives it, from
    /// one read of each story on them: a viewer that needs many pages, such as for a search,
    /// reads the body once and not once for each page.
    #[must_use]
    pub fn text_maps(&self, indices: &[usize]) -> Vec<Vec<TextLine>> {
        self.text_map.pages(indices)
    }

    /// The text of `story` by paragraph (**Story text**): the texts of the paragraph's laid out
    /// lines joined, so that a field gives its shown result, a list label is given as drawn,
    /// hidden text is left out, and an automatic hyphen at a wrap is not in it.
    #[must_use]
    pub fn story_text(&self, story: TextStory) -> Vec<StoryParagraph> {
        self.text_map.story(story)
    }

    /// Writes the pages as a PDF file, with the fonts subset and embedded, clickable link
    /// annotations, document outlines (bookmarks), and the warnings of the PDF writer.
    ///
    /// Each page becomes one PDF page of the same size, with every glyph at its laid out position
    /// and with its text, so that a viewer can search and copy it. The same document and fonts
    /// always give the same bytes.
    ///
    /// # Errors
    ///
    /// Returns an error when the pages cannot be written as PDF.
    pub fn write_pdf(&self) -> Result<Warned<Vec<u8>>, Error> {
        let navigation = pdf_nav::build(self);
        let pdf = f_office_docx::timing::span("pdf", || {
            f_office_pdf::write_pdf_with_navigation(&self.list, &self.fonts, &navigation)
        })
        .map_err(Error::Pdf)?;
        Ok(Warned::new(pdf.value, pdf.warnings.map(Warning::Pdf)))
    }

    /// Streams the pages directly as a PDF 1.7 document into `writer` without buffering the
    /// complete PDF bytes in memory, including clickable link annotations and document outlines.
    ///
    /// # Errors
    ///
    /// Returns an error when the pages cannot be written as PDF or when writing to `writer` fails.
    pub fn write_pdf_to<W: std::io::Write>(&self, writer: &mut W) -> Result<Warned<()>, Error> {
        let navigation = pdf_nav::build(self);
        let pdf = f_office_docx::timing::span("pdf", || {
            f_office_pdf::write_pdf_with_navigation_to(&self.list, &self.fonts, &navigation, writer)
        })
        .map_err(Error::Pdf)?;
        Ok(Warned::new((), pdf.warnings.map(Warning::Pdf)))
    }

    /// Explicitly refreshes cached `=` formulas, `SEQ` counters, and two-pass `TOC`/`TOF` fields
    /// (with laid-out `PAGEREF` page numbers, capped at 3 fixed-point iterations) in `docx`.
    ///
    /// Unlike [`Document::open`], which keeps cached field results untouched for 100% read/render
    /// purity, this opt-in helper rewrites cached field results in place for edit workflows.
    ///
    /// # Errors
    ///
    /// Returns [`edit::EditError`] when the package cannot be opened, refreshed, or written.
    pub fn refresh_fields(
        docx: &[u8],
        fonts: &FontDatabase,
        options: &Options,
    ) -> Result<Warned<edit::RefreshedFields>, edit::EditError> {
        edit::refresh_fields_with_fonts(docx, fonts, options)
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, Error, FontDb, Options, error_chain};

    #[test]
    fn says_the_warnings_of_the_output_with_their_kinds() {
        use super::{ImageFault, ImageFormat, Warning, pdf};
        let skipped = Warning::Pdf(pdf::Warning::ImageSkipped {
            format: ImageFormat::Wmf,
            fault: ImageFault::Format,
        });
        assert_eq!(skipped.kind(), "pdf-image-skipped");
        assert_eq!(
            skipped.to_string(),
            "an image in WMF format is left out of the PDF: the output draws no image of this \
             format"
        );
        let kept = Warning::PictureNotWrittenAgain {
            format: ImageFormat::Jpeg,
        };
        assert_eq!(kept.kind(), "picture-not-written-again");
        assert_eq!(
            kept.to_string(),
            "a picture in JPEG format keeps its own file, which the target's PDF writer writes \
             again: its data does not decode"
        );
    }

    #[test]
    fn rejects_a_file_that_is_not_a_package_for_every_target() {
        let error = Document::open(b"not a zip", &FontDb::new(), &Options::default()).unwrap_err();
        assert!(matches!(error, Error::Package(_)));
        assert_ne!(error.to_string(), "");
        // The same error, with the same text and cause, for every target.
        for target in super::Target::all() {
            let options = Options {
                configuration: super::Configuration::of(target),
                ..Options::default()
            };
            let with = Document::open(b"not a zip", &FontDb::new(), &options).unwrap_err();
            assert!(matches!(with, Error::Package(_)));
            assert_eq!(error_chain(&with), error_chain(&error));
        }
    }

    #[test]
    fn gives_the_pdf_error_as_its_cause() {
        let error = Error::Pdf(f_office_pdf::Error::NoPages);
        assert_eq!(error.to_string(), "the pages could not be written as PDF");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(cause.as_deref(), Some("the display list has no page"));
    }

    #[test]
    fn writes_the_error_chain_down_to_the_first_cause() {
        let error = Document::open(b"not a zip", &FontDb::new(), &Options::default()).unwrap_err();
        let chain = error_chain(&error);
        assert_eq!(chain, "the package could not be read: not a ZIP package");
        let docx = Error::Docx(f_office_docx::Error::Package(
            f_office_opc::Error::NoMainDocument,
        ));
        assert_eq!(
            error_chain(&docx),
            "the DOCX content could not be laid out: the package could not be read: package has \
             no main document"
        );
        let leaf = f_office_pdf::Error::NoPages;
        assert_eq!(error_chain(&leaf), "the display list has no page");
    }
}

#[cfg(test)]
mod comment_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod pdf_tests;
#[cfg(test)]
mod picture_tests;
#[cfg(test)]
mod test_fonts;
#[cfg(test)]
mod text_block_tests;
#[cfg(test)]
mod text_extraction_tests;
