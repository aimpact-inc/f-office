//! The warnings of a DOCX layout: what it left out of the file, or drew in another way than
//! the file asks, while it went on with the rest. A warning holds no content of the document,
//! only the names that the file uses to point at a part or a font, as `f_office_warnings::Name`
//! keeps them.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use f_office_fonts::{FaceStyle, FamilyName, FontId, NotReadCause, OutlineError, ShapeFailure};
use f_office_paint::{DisplayList, Image, Item};
use f_office_warnings::Name;

use crate::text::{FontNotes, FontResolution};
use crate::{Fonts, HyphenationLanguage};

/// What the player of an EMF or WMF picture left out of it, or drew in another way than it
/// asks, which [`Warning::Metafile`] holds.
pub use f_office_emf::Warning as MetafileWarning;

/// The type of a record of an EMF or WMF picture in the numbering of its format, which a
/// [`MetafileWarning`] of a record names.
pub use f_office_emf::RecordType as MetafileRecordType;

/// What the player of an SVG picture left out of it, which [`Warning::Svg`] holds.
pub use f_office_svg::Warning as SvgWarning;

/// What a reader of DrawingML read in another way than the file asks, which
/// [`Warning::DrawingMl`] holds.
pub use f_office_drawingml::Warning as DrawingMlWarning;

/// A feature of DrawingML that F-Office does not draw, which a [`DrawingMlWarning`] names. The
/// features of VML, WordprocessingML and OMML are [`Feature`]: one set of features for each
/// crate, as each crate has its own warnings.
pub use f_office_drawingml::Feature as DrawingMlFeature;

/// What a DOCX layout left out or drew in another way, and went on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Warning {
    /// A part that the layout does without: its name in the package, and why.
    PartSkipped {
        /// The part.
        part: Name,
        /// Why.
        reason: Reason,
    },
    /// A part whose relationships do not read, so that the layout draws it without what they
    /// name, such as its pictures: the part's name, or `/` for the package's own relationships.
    RelationshipsSkipped {
        /// The part.
        part: Name,
    },
    /// A drawing that the layout leaves out: its kind, the part that holds it (or, when its
    /// relationship ID names no part, the part that names it, and for a drawing that the reader
    /// of a part leaves out, that part), and why.
    DrawingSkipped {
        /// The kind of drawing.
        drawing: Drawing,
        /// The part.
        part: Name,
        /// Why.
        reason: Reason,
    },
    /// The polygon of a floating drawing's tight or through wrap (`wp:wrapPolygon`) that the
    /// layout leaves out, so that the text keeps out of the drawing's box, as for a wrap
    /// without a polygon: the part that holds the drawing, and why.
    WrapPolygonSkipped {
        /// The part.
        part: Name,
        /// Why.
        reason: Reason,
    },
    /// A page border's side of an art style, such as `apples`, that the layout leaves out
    /// because the caller gave no picture of the style at the side's size
    /// ([`crate::ArtPictures`]): the style and the size.
    ArtBorderNotDrawn {
        /// The art style, as the schema spells it.
        style: &'static str,
        /// The side's size, in points (`w:sz`).
        size: u32,
    },
    /// A page border's side of a style that the target draws as pieces, such as `wave`, that
    /// the layout leaves out because the caller gave no mask of one of its pieces
    /// ([`crate::ArtPictures`]): the style and the size.
    BorderPiecesNotDrawn {
        /// The style, as the schema spells it.
        style: &'static str,
        /// The side's size, in eighths of a point (`w:sz`).
        size: u32,
    },
    /// A font family that the document asks for and that a face of another family draws: the
    /// family asked for, and the family and version of the face that draws it, when the caller
    /// knows them, with how its layout stands to the family's.
    FontSubstituted {
        /// The family that the document asks for.
        asked: Name,
        /// The family of the face that draws it, `None` when the caller does not know it
        /// ([`crate::Fonts::family_name`]).
        used: Option<Name>,
        /// The version of the face that draws it, such as "7.06.1", `None` when the caller does
        /// not know it ([`crate::Fonts::face_version`]).
        version: Option<Name>,
        /// How the layout of the face that draws it stands to the family's.
        layout: SubstituteLayout,
    },
    /// Text that the layout leaves out because the caller has no face for it: none of the
    /// family that it asks for, nor of the names that stand for that family, nor of a family
    /// that Word draws in its place.
    TextNotDrawn {
        /// The family that the text asks for, `None` for text that names no font.
        asked: Option<Name>,
        /// The families that were tried, in order, each with the faces that stand in for it.
        tried: Vec<Name>,
        /// The styles of the faces that the text, and the other pieces of the family, ask
        /// for, each once, in the order of [`FaceStyle::ALL`].
        faces: Vec<FaceStyle>,
    },
    /// A font that the layout looks for, other than for text that it leaves out, when the
    /// caller has no face of it, nor of the names that stand for it, nor of a family that Word
    /// draws in its place: for a paragraph mark, a tab or a line break, which then takes no
    /// face, so that its height is not part of its line's, or for a character that its run's
    /// font lacks, which then does not take the family. A font whose text the layout leaves
    /// out gives [`Warning::TextNotDrawn`] only.
    FontNotFound {
        /// The family looked for, `None` for a piece that names no font.
        asked: Option<Name>,
        /// The families that were tried, in order, each with the faces that stand in for it.
        tried: Vec<Name>,
        /// The styles of the faces looked for, each once, in the order of [`FaceStyle::ALL`].
        faces: Vec<FaceStyle>,
    },
    /// A font of which the caller has a face, but none of a style that a run asks for, such as
    /// bold, so that the layout draws the run's text in another face of the family with a
    /// synthetic bold or italic, as Word does for a family without that face.
    FaceNotFound {
        /// The family that the text asks for, `None` for text that names no font.
        asked: Option<Name>,
        /// The families that were tried, in order, each with the faces that stand in for it.
        tried: Vec<Name>,
        /// The styles of the faces that the caller lacks, each once, in the order of
        /// [`FaceStyle::ALL`].
        faces: Vec<FaceStyle>,
    },
    /// A font whose text of a shaped script, such as Arabic, the caller could not shape, so
    /// that each of its characters has the glyph of the font's character map.
    ScriptNotShaped {
        /// The family of the font, `None` when the caller does not know it
        /// ([`crate::Fonts::family_name`]).
        font: Option<Name>,
        /// Why the caller could not shape it.
        cause: ShapeFailure,
    },
    /// A font file whose bytes did not load when the caller chose one of its faces, so that
    /// the face counted as missing: the file's path in its font folder, and why.
    FontFileNotRead {
        /// The file's path in its font folder.
        file: Name,
        /// Why the file did not load.
        cause: NotReadCause,
    },
    /// A font with a glyph whose ink the layout asked for, as for an equation, and that the
    /// caller could not measure, so that the layout places the glyph as one without ink.
    InkNotMeasured {
        /// The family of the font, `None` when the caller does not know it
        /// ([`crate::Fonts::family_name`]).
        font: Option<Name>,
        /// Why the caller could not measure it.
        cause: OutlineError,
    },
    /// Characters that rendered as `.notdef` because neither the chosen font nor character
    /// fallback had a glyph for them: the font family (when known), the coarse Unicode block, and
    /// how many characters rendered as `.notdef`. Never holds raw document text.
    GlyphMissing {
        /// The family of the font that drew `.notdef`, `None` when the caller does not know it
        /// ([`crate::Fonts::family_name`]).
        font: Option<Name>,
        /// The coarse Unicode script or block of the missing characters.
        block: UnicodeBlock,
        /// Number of characters in this font and block that rendered as `.notdef`.
        count: u32,
    },
    /// A value that does not read as its type, such as a length written as text: the part, the
    /// element and the place in the element that hold it, and the reading that the layout took
    /// in its place.
    InvalidValue {
        /// The part.
        part: Name,
        /// The element that holds the value.
        element: Name,
        /// Where the value lies in the element.
        place: ValuePlace,
        /// The reading that the layout took.
        read_as: ReadAs,
    },
    /// A value that is a value of its type and that the layout draws as another value of the
    /// type, such as a striped shading that it draws as its fill alone: the part, the element
    /// and the place in the element that hold it, and the value, a name of the type.
    ValueNotSupported {
        /// The part.
        part: Name,
        /// The element that holds the value.
        element: Name,
        /// Where the value lies in the element.
        place: ValuePlace,
        /// The value, a name of its type.
        value: Name,
    },
    /// A normal footnote or endnote whose ID has the number of an earlier normal note of its
    /// part: the part, and the number. The layout keeps one of the two, as the target's quirk
    /// `RepeatedNoteId` says, and a reference of the number finds it. The
    /// warning comes once for each note that repeats a number.
    NoteIdRepeated {
        /// The part.
        part: Name,
        /// The number of the ID.
        id: i64,
    },
    /// A reference to a footnote or an endnote (`w:footnoteReference`, `w:endnoteReference`)
    /// whose ID no normal note of the footnotes or the endnotes part has: the part of the
    /// reference, the kind of note, and the number of the ID. The reference's number is drawn,
    /// and no note. The warning comes once for each such reference.
    NoteMissing {
        /// The part of the reference.
        part: Name,
        /// Whether it refers to a footnote or an endnote.
        note: NoteKind,
        /// The number of the ID.
        id: i64,
    },
    /// A namespace prefix that a part, or a relationships part, uses on an element or an
    /// attribute without a declaration, which XML's namespaces forbid: the part, and the
    /// prefix. The reader goes on, once for each prefix of a part: an element of the prefix,
    /// with what it holds, is none that a reader takes, and an attribute of it reads as an
    /// attribute without a prefix ([`f_office_xml::Document::undeclared_prefixes`]).
    UndeclaredPrefix {
        /// The part.
        part: Name,
        /// The prefix.
        prefix: Name,
    },
    /// A value of the file beyond a limit of F-Office's work, which the reader takes as the
    /// limit before it goes on, such as a table of more grid columns than the layout takes: the
    /// part, and the limit.
    LimitReached {
        /// The part.
        part: Name,
        /// The limit.
        limit: Limit,
    },
    /// A record of an EMF or WMF picture that the layout leaves out or draws in another way:
    /// the picture's part, and what its player warns of.
    Metafile {
        /// The part of the picture.
        part: Name,
        /// What the player warns of.
        warning: MetafileWarning,
    },
    /// A part of an SVG picture that the layout leaves out, such as a text that it cannot place:
    /// the part that holds the picture, and what the player warns of. One warning for each
    /// time that the layout draws the picture.
    Svg {
        /// The part that holds the picture.
        part: Name,
        /// What the player warns of.
        warning: SvgWarning,
    },
    /// A value of DrawingML that a reader of DrawingML read in another way than the file asks,
    /// such as a line width that does not read: the part, and what the reader warns of.
    DrawingMl {
        /// The part.
        part: Name,
        /// What the reader of DrawingML warns of.
        warning: DrawingMlWarning,
    },
    /// A feature of VML, WordprocessingML or OMML that F-Office does not draw, which it draws
    /// in another way or leaves out, such as the rotation of a VML shape: the part, and the
    /// feature.
    FeatureNotSupported {
        /// The part.
        part: Name,
        /// The feature.
        feature: Feature,
    },
    /// Automatic hyphenation of the document (`w:autoHyphenation` on in the settings) in a
    /// language that the target hyphenates and whose hyphenation patterns the options lack
    /// (`Options::hyphenation_patterns`): no word of that language is hyphenated at the end of
    /// a line. One warning for each such language, in the settings part.
    HyphenationPatternsMissing {
        /// The settings part.
        part: Name,
        /// The language.
        language: HyphenationLanguage,
    },
}

/// A feature of VML, WordprocessingML or OMML that F-Office does not draw, which
/// [`Warning::FeatureNotSupported`] names. Each says what F-Office draws in its place. The
/// features of DrawingML are [`DrawingMlFeature`].
///
/// The warning names the part that sets the feature: the part of the layer of the cascade that
/// sets the property that shows it, such as the styles part for a style or the numbering part
/// for a list level; the main document's for a setting that acts by default where no layer
/// sets it, such as hanging punctuation; and the part that holds a table for the own properties
/// of its rows and cells. The readers of the parts give the features that act where they are
/// read, such as a rotation of a VML shape or a section's text direction. The layout gives the
/// features of text, paragraphs, frames and tables where it lays them out: a feature of runs
/// once for each paragraph whose text draws it and each part that sets it, with the list label
/// as a run of its paragraph, so that a style, a list level or a paragraph mark that draws no
/// text gives none; and a feature of a table once for each table and part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Feature {
    /// A VML shape whose outline is other than a rectangle, a rounded rectangle, an ellipse or
    /// a line: a `v:shape` of a type (`type`) other than the text box, the rectangle and the
    /// straight connector, whose outline, fill and line are not drawn, or a `v:shape` with its
    /// own path (`path`), which is drawn as a rectangle. Its text box is laid out.
    VmlGeometry,
    /// A rotation of a VML shape or picture other than a whole number of quarter turns
    /// (`rotation` in its CSS `style`): the shape or the picture is drawn upright.
    VmlRotation,
    /// An unsupported or unreadable color change of a VML picture (`embosscolor`,
    /// `recolortarget`, or an unreadable `gain`, `blacklevel`, or `chromakey` on `v:imagedata`):
    /// the unsupported attribute is ignored.
    VmlPictureColors,
    /// A text box of a VML picture in its text line (a `v:textbox` with `w:txbxContent` of a
    /// `v:shape` whose `v:imagedata` names an image): the picture is drawn without its text
    /// box. One warning for each such shape.
    VmlPictureTextBox,
    /// A fill of a run's text other than a solid opaque one (`w14:textFill`): an empty fill, a
    /// gradient, or a solid fill of a color that is not opaque. The text is drawn in its color
    /// (`w:color`). One warning for each paragraph whose text shows it, for each part that sets it.
    TextFill,
    /// A glow, shadow, reflection or 3-D look of a run's text that draws something
    /// (`w14:glow`, `w14:shadow`, `w14:reflection`, `w14:scene3d`, `w14:props3d`), or an
    /// outline, shadow, emboss or imprint of a run's text that is on (`w:outline`, `w:shadow`,
    /// `w:emboss`, `w:imprint`): the text is drawn without it. One warning for each paragraph whose text shows it, for each part that sets it.
    TextEffect,
    /// A fill of the line along the outline of a run's glyphs (`w14:textOutline`) other than a
    /// solid opaque one: a gradient (`w14:gradFill`), which is not drawn, or a solid fill of a
    /// color that is not opaque, which is drawn opaque. One warning for each paragraph whose text shows it, for each part that sets it.
    TextOutlineFill,
    /// A structure of an equation that F-Office does not lay out as a structure: a box that acts
    /// as an operator or holds a break (`m:box` with `m:opEmu` or `m:brk`). Its content is laid
    /// out in a row, without the structure's marks and places.
    MathStructure,
    /// A double strike through a run's text that is on (`w:dstrike`): a target whose quirk
    /// `UnderlineForms` is `AllSingle` draws it as a single strike. One warning for each
    /// paragraph whose text shows it, for each part that sets it.
    DoubleStrike,
    /// An emphasis mark of a run's text (`w:em` other than `none`) on a target whose quirk
    /// `EmphasisMarks` is `Undrawn`, or two lines in one or text turned in its line
    /// (`w:eastAsianLayout` with `w:combine` or `w:vert` on): the text is laid out in its line
    /// without them. One warning for each paragraph whose text shows it, for each part that sets it.
    EastAsianLayout,
    /// Automatic hyphenation of the document (`w:autoHyphenation` on in the settings) on a
    /// target whose configuration hyphenates no language: no word is hyphenated at the end of a
    /// line.
    AutoHyphenation,
    /// A section's text direction other than upright from left to right (`w:textDirection` of
    /// `w:sectPr` other than `lrTb` and `tb`): the section's text is laid out upright.
    SectionTextDirection,
    /// A place of a section's footnotes other than the bottom of the page (`w:pos` of
    /// `w:footnotePr` of the section or the settings other than `pageBottom`), in a document
    /// that holds footnotes: they stand at the bottom of the page.
    FootnotePosition,
    /// A place of a section's endnotes at the end of the section (`w:pos` of `w:endnotePr` of
    /// the section or the settings `sectEnd`), in a document that holds endnotes: they follow
    /// the text at the end of the document.
    EndnotePosition,
    /// A paragraph's text alignment at the top, the middle or the bottom of its lines
    /// (`w:textAlignment` of `top`, `center` or `bottom`), on a line whose pieces have two
    /// heights, such as runs of two font sizes or a picture beside text: every piece of the
    /// line stands on one baseline. One warning for each paragraph that holds such a line; a
    /// line of one height gives none.
    TextAlignment,
    /// A paragraph's text direction that turns its text (`w:textDirection` of `w:pPr` other
    /// than `lrTb` and `tb`), in a frame, where Word turns the paragraph ([MS-OI29500] 2.1.63):
    /// the paragraph is laid out upright. One warning for each such paragraph, a paragraph of a
    /// header or a footer once whatever the number of its pages. Outside frames Word lays the
    /// paragraph out upright too, and it gives none.
    ParagraphTextDirection,
    /// A text box whose text is turned (`vert` of `wps:bodyPr` other than `horz`, `layout-flow`
    /// of the style of `v:textbox` other than `horizontal`, or a VML or DrawingML shape turned
    /// by whole quarter turns other than none, unless `upright` of `wps:bodyPr` keeps the text
    /// upright): its text is laid out upright. One warning for each such box.
    TurnedTextBox,
    /// Mirrored indents (`w:mirrorIndents` on) of a paragraph whose left and right indents
    /// differ, which make them the inside and outside indents of mirrored pages: the left
    /// indent stays on the left of every page. One warning for each such paragraph.
    MirrorIndents,
    /// A right indent that moves to the section's grid of characters (`w:adjustRightInd`, on by
    /// default, in a paragraph on the grid of a section whose `w:docGrid` is of the type
    /// `linesAndChars`): the right indent stays as set. One warning for each such paragraph,
    /// with the part that sets `w:adjustRightInd`, or the main document's where no layer sets
    /// it.
    GridRightIndent,
    /// A frame of the body that overlaps an earlier frame of its page in the layout, where one
    /// of the two must not overlap other frames (`w:suppressOverlap` on): Word moves it, and it
    /// stays at its own place. One warning for each such frame, with the part that sets
    /// `w:suppressOverlap` for it, or else for the earlier frame.
    FrameOverlap,
    /// A paragraph of a text box whose lines take part in the box's tight wrap
    /// (`w:textboxTightWrap` other than `none`): the text around the box wraps around its
    /// rectangle. One warning for each such paragraph.
    TextBoxTightWrap,
    /// A row's own alignment (`w:jc` of `w:trPr` or of `w:tblPrEx`) other than its table's,
    /// in a table narrower than its column: the row stands where the table's alignment puts
    /// the table. One warning for each such row, with the part that holds the table.
    RowAlignment,
    /// A row's own cell spacing (`w:tblCellSpacing` of `w:trPr` or of `w:tblPrEx`) other than
    /// its table's: the row's cells keep the table's spacing. One warning for each such row, with
    /// the part that holds the table.
    RowCellSpacing,
    /// A paragraph of an HTML div (`w:divId`) that has, or lies in a div that has, a border line
    /// (`w:divBdr` of `w:div` in the web settings part): the border is left out while div margins
    /// are applied. One warning for each such paragraph.
    HtmlDiv,
    /// A drawing group's own turn or flip (its **group transform**: `rot`, `flipH` and `flipV` of
    /// the `a:xfrm` of `wpg:grpSpPr`), which says what is not drawn: the group's parts and their
    /// text are drawn upright and unflipped, at their places before the turn. One warning for
    /// each such group, an inner group too.
    GroupTransform(GroupTransform),
    /// A character of Word's symbol extension (`w16se:symEx`), such as an emoji, whose code
    /// (`w16se:char`) is missing or is no character: nothing is drawn in its place. One warning
    /// for each such character.
    SymbolExtension,
    /// A choice of alternate content (`mc:Choice`) that F-Office passes over because it does not
    /// read a namespace that the choice requires, and that holds no drawing: a later choice or
    /// the fallback is drawn in its place, or nothing. One warning for each such choice.
    AlternateChoice,
    /// Text in a bidirectional embedding or override of a paragraph (`w:dir`, `w:bdo`): its
    /// runs are drawn by their own directions. One warning for each such element.
    BidirectionalEmbedding,
    /// A page number written as an element of a run (`w:pgNum`), not as a field: no number is
    /// drawn in its place. One warning for each such element.
    PageNumberElement,
    /// A part of the current date written as an element of a run (`w:dayShort`, `w:dayLong`,
    /// `w:monthShort`, `w:monthLong`, `w:yearShort`, `w:yearLong`): nothing is drawn in its
    /// place. One warning for each such element.
    DateBlock,
    /// A border between the paragraphs of a group of the same borders (`w:between` of
    /// `w:pBdr`) with a line: it is not drawn. One warning for each paragraph or style whose
    /// own borders hold it.
    BetweenBorder,
    /// A bar border beside a paragraph (`w:bar` of `w:pBdr`) with a line: it is not drawn. One
    /// warning for each paragraph or style whose own borders hold it.
    BarBorder,
    /// An element in an equation outside Office Math that F-Office does not read: not a
    /// tracked change, a hyperlink, a smart tag, custom XML, a content control or a mark that
    /// draws nothing. What it holds is left out. One warning for each such element.
    MathElement,
    /// The title, the legend or labels of the axes of a chart that F-Office draws (`c:title`,
    /// `c:legend`, the labels of `c:catAx` and `c:valAx`), which F-Office does not draw: the
    /// chart is drawn without them. One warning for each chart drawn without a part of its text.
    ChartLabels,
    /// The picture bullet of a list label (`w:lvlPicBulletId`), which F-Office does not draw:
    /// the label takes no room and nothing is drawn in its place. One warning for each
    /// paragraph with such a label.
    PictureBullet,
    /// The mark of a footnote or an endnote (`w:footnoteRef`, `w:endnoteRef`) in a text box of
    /// its note, or the mark of an endnote in a frame of its note, which F-Office does not number
    /// from the note: the mark shows 1. One warning for each such text box or frame.
    NoteMarkInBox,
    /// The data labels of a chart that F-Office draws (`c:dLbls`, `c:dLbl`), which F-Office
    /// does not draw: the chart is drawn without them. One warning for each chart whose series
    /// show data labels.
    DataLabels,
    /// The outline of a pie's slices (`a:ln` of the shape properties of a point or a series of
    /// `c:pieChart` or `c:pie3DChart`) that F-Office does not draw: a line of a 3-D pie, a join
    /// other than round (`a:miter`, `a:bevel`), a dash, a compound line, or any outline on a
    /// target whose slice outlines are not known. The pie is drawn without it. One warning for
    /// each such pie.
    SliceOutline,
    /// The display units of a chart's value axis (`c:dispUnits`) on a target whose display
    /// units are not known, or with a value that a unit divides out of range: the chart shows its
    /// whole values. One warning for each such chart.
    DisplayUnits,
    /// The label of a value axis' display units (`c:dispUnitsLbl`), which F-Office does not
    /// draw: the chart is drawn without it and without its room. One warning for each such chart.
    DisplayUnitLabel,
    /// A non-empty continuation notice (`w:footnote` or `w:endnote` with
    /// `w:type="continuationNotice"`) for a note that splits across pages: F-Office does not draw
    /// the notice below the split note. Empty boilerplate notices give no warning.
    ContinuationNotice,
    /// A trendline of a chart's series (`c:trendline`) that F-Office does not draw: the chart is
    /// drawn without it. One warning for each such chart.
    Trendline,
    /// The label of a trendline (`c:trendlineLbl`), its equation or R², that F-Office does not
    /// draw: the trendline is drawn without it. One warning for each such chart.
    TrendlineLabel,
    /// The error bars of a chart's series (`c:errBars`) that F-Office does not draw: the chart is
    /// drawn without them. One warning for each such chart.
    ErrorBars,
}

/// What F-Office does not draw of a drawing group's own **group transform**.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GroupTransform {
    /// A turn other than none, at any angle (`rot`).
    Turn,
    /// A flip across, down or both (`flipH`, `flipV`).
    Flip,
    /// A turn and a flip.
    TurnAndFlip,
}

impl GroupTransform {
    /// Every value, in the order of their declaration.
    pub const ALL: [Self; 3] = [Self::Turn, Self::Flip, Self::TurnAndFlip];
}

impl Feature {
    /// Every feature, in the order of their declaration, each kind once: a feature that says
    /// what is not drawn takes its first value, such as [`GroupTransform::Turn`].
    pub const ALL: [Self; 44] = [
        Self::VmlGeometry,
        Self::VmlRotation,
        Self::VmlPictureColors,
        Self::VmlPictureTextBox,
        Self::TextFill,
        Self::TextEffect,
        Self::TextOutlineFill,
        Self::MathStructure,
        Self::DoubleStrike,
        Self::EastAsianLayout,
        Self::AutoHyphenation,
        Self::SectionTextDirection,
        Self::FootnotePosition,
        Self::EndnotePosition,
        Self::TextAlignment,
        Self::ParagraphTextDirection,
        Self::TurnedTextBox,
        Self::MirrorIndents,
        Self::GridRightIndent,
        Self::FrameOverlap,
        Self::TextBoxTightWrap,
        Self::RowAlignment,
        Self::RowCellSpacing,
        Self::HtmlDiv,
        Self::GroupTransform(GroupTransform::Turn),
        Self::SymbolExtension,
        Self::AlternateChoice,
        Self::BidirectionalEmbedding,
        Self::PageNumberElement,
        Self::DateBlock,
        Self::BetweenBorder,
        Self::BarBorder,
        Self::MathElement,
        Self::ChartLabels,
        Self::PictureBullet,
        Self::NoteMarkInBox,
        Self::DataLabels,
        Self::SliceOutline,
        Self::DisplayUnits,
        Self::DisplayUnitLabel,
        Self::ContinuationNotice,
        Self::Trendline,
        Self::TrendlineLabel,
        Self::ErrorBars,
    ];

    /// The kind of the warning of the feature, as [`Warning::kind`] gives it.
    #[must_use]
    pub fn kind(self) -> &'static str {
        match self {
            Self::VmlGeometry => "vml-geometry-not-supported",
            Self::VmlRotation => "vml-rotation-not-supported",
            Self::VmlPictureColors => "vml-picture-colors-not-supported",
            Self::VmlPictureTextBox => "vml-picture-text-box-not-supported",
            Self::TextFill => "text-fill-not-supported",
            Self::TextEffect => "text-effect-not-supported",
            Self::TextOutlineFill => "text-outline-fill-not-supported",
            Self::MathStructure => "math-structure-not-supported",
            Self::DoubleStrike => "double-strike-not-supported",
            Self::EastAsianLayout => "east-asian-layout-not-supported",
            Self::AutoHyphenation => "auto-hyphenation-not-supported",
            Self::SectionTextDirection => "section-text-direction-not-supported",
            Self::FootnotePosition => "footnote-position-not-supported",
            Self::EndnotePosition => "endnote-position-not-supported",
            Self::TextAlignment => "text-alignment-not-supported",
            Self::ParagraphTextDirection => "paragraph-text-direction-not-supported",
            Self::TurnedTextBox => "turned-text-box-not-supported",
            Self::MirrorIndents => "mirror-indents-not-supported",
            Self::GridRightIndent => "grid-right-indent-not-supported",
            Self::FrameOverlap => "frame-overlap-not-supported",
            Self::TextBoxTightWrap => "text-box-tight-wrap-not-supported",
            Self::RowAlignment => "row-alignment-not-supported",
            Self::RowCellSpacing => "row-cell-spacing-not-supported",
            Self::HtmlDiv => "html-div-not-supported",
            Self::GroupTransform(_) => "group-transform-not-supported",
            Self::SymbolExtension => "symbol-extension-not-supported",
            Self::AlternateChoice => "alternate-choice-not-supported",
            Self::BidirectionalEmbedding => "bidirectional-embedding-not-supported",
            Self::PageNumberElement => "page-number-element-not-supported",
            Self::DateBlock => "date-block-not-supported",
            Self::BetweenBorder => "between-border-not-supported",
            Self::BarBorder => "bar-border-not-supported",
            Self::MathElement => "math-element-not-supported",
            Self::ChartLabels => "chart-labels-not-supported",
            Self::PictureBullet => "picture-bullet-not-supported",
            Self::NoteMarkInBox => "note-mark-in-box-not-supported",
            Self::DataLabels => "data-labels-not-supported",
            Self::SliceOutline => "slice-outline-not-supported",
            Self::DisplayUnits => "display-units-not-supported",
            Self::DisplayUnitLabel => "display-unit-label-not-supported",
            Self::ContinuationNotice => "continuation-notice-not-supported",
            Self::Trendline => "trendline-not-supported",
            Self::TrendlineLabel => "trendline-label-not-supported",
            Self::ErrorBars => "error-bars-not-supported",
        }
    }
}

impl fmt::Display for Feature {
    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each feature of the closed set, which says what is drawn in its place"
    )]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::VmlGeometry => {
                "a VML shape of an outline other than a rectangle, a rounded rectangle, an \
                 ellipse or a line is not supported, and the shape is drawn as a rectangle or \
                 not at all"
            }
            Self::VmlRotation => {
                "a rotation of a VML shape or picture other than a whole number of quarter turns \
                 is not supported, and it is drawn upright"
            }
            Self::VmlPictureColors => {
                "a color change of a VML picture in its text line is not supported, and the \
                 picture keeps its own colors"
            }
            Self::VmlPictureTextBox => {
                "a text box of a VML picture in its text line is not supported, and the picture \
                 is drawn without it"
            }
            Self::TextFill => {
                "a fill of text other than a solid opaque one is not supported, and the text is \
                 drawn in its color"
            }
            Self::TextEffect => {
                "a glow, shadow, reflection, 3-D look, outline, emboss or imprint of text is not \
                 supported, and the text is drawn without it"
            }
            Self::TextOutlineFill => {
                "an outline of text whose fill is other than a solid opaque one is not supported, \
                 and a gradient outline is not drawn and a transparent one is drawn opaque"
            }
            Self::MathStructure => {
                "a structure of an equation such as a radical, an accent or a matrix is not \
                 supported, and its content is laid out in a row"
            }
            Self::DoubleStrike => {
                "a double strike through text is not supported on a target that does not draw \
                 its own form, and it is drawn as a single strike"
            }
            Self::EastAsianLayout => {
                "an emphasis mark, two lines in one or text turned in its line is not supported, \
                 and the text is laid out in its line without them"
            }
            Self::AutoHyphenation => {
                "automatic hyphenation is not supported, and no word is hyphenated at the end of a \
                 line"
            }
            Self::SectionTextDirection => {
                "a section's vertical text direction is not supported, and its text is laid out \
                 upright"
            }
            Self::FootnotePosition => {
                "a place of a section's footnotes other than the bottom of the page is not \
                 supported, and they stand at the bottom of the page"
            }
            Self::EndnotePosition => {
                "a place of a section's endnotes at the end of the section is not supported, and \
                 they follow the text at the end of the document"
            }
            Self::TextAlignment => {
                "a paragraph's text alignment at the top, the middle or the bottom of its lines is \
                 not supported, and the pieces of a line of two heights stand on one baseline"
            }
            Self::ParagraphTextDirection => {
                "a vertical text direction of a paragraph in a frame is not supported, and the \
                 paragraph is laid out upright"
            }
            Self::TurnedTextBox => {
                "turned text in a text box is not supported, and the text is laid out upright"
            }
            Self::MirrorIndents => {
                "mirroring indents is not supported, and the left indent stays on the left"
            }
            Self::GridRightIndent => {
                "moving a right indent to the grid is not supported, and it stays as set"
            }
            Self::FrameOverlap => {
                "keeping frames apart is not supported, and a frame stays over the other"
            }
            Self::TextBoxTightWrap => {
                "a tight wrap of a text box is not supported, and text wraps around its box"
            }
            Self::RowAlignment => {
                "a row's own alignment is not supported, and it takes its table's"
            }
            Self::RowCellSpacing => {
                "a row's own cell spacing is not supported, and it takes its table's"
            }
            Self::HtmlDiv => "an HTML div with borders is not supported, and they are left out",
            Self::GroupTransform(GroupTransform::Turn) => {
                "a turn of a drawing group is not supported, and its parts are drawn upright"
            }
            Self::GroupTransform(GroupTransform::Flip) => {
                "a flip of a drawing group is not supported, and its parts are drawn unflipped"
            }
            Self::GroupTransform(GroupTransform::TurnAndFlip) => {
                "a turn and flip of a drawing group is not supported, and its parts are drawn \
                 upright and unflipped"
            }
            Self::SymbolExtension => {
                "a character of the symbol extension without a valid code is not supported, and \
                 nothing is drawn in its place"
            }
            Self::AlternateChoice => {
                "a choice of alternate content in a namespace that F-Office does not read is \
                 not supported, and a later choice, the fallback or nothing is drawn in its place"
            }
            Self::BidirectionalEmbedding => {
                "a bidirectional embedding or override is not supported, and its text is drawn \
                 by its own directions"
            }
            Self::PageNumberElement => {
                "a page number element is not supported, and no number is drawn in its place"
            }
            Self::DateBlock => "a date element is not supported, and nothing is drawn in its place",
            Self::BetweenBorder => {
                "a border between paragraphs is not supported, and it is not drawn"
            }
            Self::BarBorder => "a bar border of a paragraph is not supported, and it is not drawn",
            Self::MathElement => {
                "an element of an equation outside Office Math is not supported, and what it \
                 holds is left out"
            }
            Self::ChartLabels => {
                "the text of a chart's title, legend or axis labels is not supported, and the \
                 chart is drawn without it"
            }
            Self::PictureBullet => {
                "a picture bullet of a list label is not supported, and nothing is drawn in its \
                 place"
            }
            Self::NoteMarkInBox => {
                "a note mark in a text box or a frame of its note is not supported, and it \
                 shows 1"
            }
            Self::DataLabels => {
                "a data label of a chart is not supported, and the chart is drawn without its \
                 data labels"
            }
            Self::SliceOutline => {
                "an outline of a pie's slices is not supported, and the pie is drawn without it"
            }
            Self::DisplayUnits => {
                "the division of a chart's values by the display units of its value axis is not \
                 supported, and the chart shows its whole values"
            }
            Self::DisplayUnitLabel => {
                "the label of a value axis' display units is not supported, and the chart is \
                 drawn without it"
            }
            Self::ContinuationNotice => {
                "a continuation notice for a split footnote or endnote is not supported, and it \
                 is not drawn"
            }
            Self::Trendline => {
                "a trendline of a chart is not supported, and the chart is drawn without it"
            }
            Self::TrendlineLabel => {
                "the label of a chart's trendline is not supported, and the trendline is drawn \
                 without it"
            }
            Self::ErrorBars => {
                "a set of error bars of a chart is not supported, and the chart is drawn without it"
            }
        })
    }
}

/// The kinds of drawing that a layout can leave out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Drawing {
    /// A picture, whose image file is a part of the package.
    Picture,
    /// A chart.
    Chart,
    /// A SmartArt graphic.
    SmartArt,
    /// A shape, such as one of custom geometry.
    Shape,
}

/// Where a value lies in its element, which [`Warning::InvalidValue`] and
/// [`Warning::ValueNotSupported`] name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ValuePlace {
    /// The text of the element, such as the offset of `wp:posOffset`.
    Text,
    /// An attribute of the element.
    Attribute(Name),
    /// A property of the CSS declarations that an attribute of the element holds, such as
    /// `mso-position-horizontal-relative` in the `style` of a VML shape.
    Property {
        /// The attribute, such as `style`.
        attribute: Name,
        /// The property.
        property: Name,
    },
}

impl fmt::Display for ValuePlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text => f.write_str("the text"),
            Self::Attribute(attribute) => write!(f, "attribute {attribute}"),
            Self::Property {
                attribute,
                property,
            } => write!(f, "property {property} of attribute {attribute}"),
        }
    }
}

/// The reading that the layout takes for a value that does not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ReadAs {
    /// The value is 0, as Word for Windows reads a value of half points that does not read.
    Zero,
    /// The value counts as missing, as if the element had no such attribute.
    Missing,
    /// The value reads as the value of its type with this name, as the schema spells it, when
    /// unrecognized text uses a different fallback from a missing value, such as `subSup` for
    /// the place of an n-ary operator's limits (`m:limLoc`).
    Value(&'static str),
}

/// Why a part or a drawing is left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Reason {
    /// The package has no part of that name.
    Missing,
    /// The part is not XML that the reader takes, or has no root element.
    NotXml,
    /// The drawing names no part of the package: its relationship ID names no relationship of
    /// its part, or one to a file outside the package, or it links a file outside the package
    /// in place of a part, such as a linked image (`r:link` of `a:blip`, `o:href` of
    /// `v:imagedata`).
    Unlinked,
    /// The layout does not draw what the part holds, other than a chart part, which gives its
    /// own reason ([`Reason::Chart`]), or the drawing, such as a drawing canvas, ink, a VML group, polyline, arc,
    /// curve or image element, a floating VML picture whose colors change, a VML shape or
    /// picture without a CSS width or height, other than a floating line, a VML picture in its
    /// text line in another element than `v:shape`, or a VML shape after the first of its
    /// `w:pict` or `w:object`, or a VML text path with a letter whose outline the caller
    /// cannot give.
    Unsupported,
    /// An earlier entry of the package has a name that differs from this one only in ASCII
    /// case, which the package format forbids, and the reader keeps the earlier one.
    Equivalent,
    /// A place or a size that the values of a drawing or of its wrap polygon give lies beyond
    /// [`f_office_units::Length::FILE_LIMIT`], such as a point of a custom path with a tiny size and a far
    /// point.
    OutOfRange,
    /// The reader takes the drawing, but a step of its layout gives no place for what it
    /// holds, such as the value axis of a chart whose numbers leave the digits of a decimal,
    /// or a plot area without room in the chart's frame.
    NotPlaced,
    /// F-Office does not draw the chart that the part holds, for this reason.
    Chart(ChartReason),
}

/// Why F-Office does not draw a chart, which [`Reason::Chart`] names: the first condition of
/// its drawn case that the chart does not meet, in the order in which the readers test them.
/// The reader of the part that holds the chart tests its drawing first (a chart of Office 2016
/// and later, a floating chart, a chart in a drawing group), before its chart part is read;
/// then the model of the chart part, the drawn case (one clustered column chart with both axes
/// shown, its labels, legend, title and series), and the scope of the target's rule of the plot
/// area (quirk `ChartPlotArea`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChartReason {
    /// The chart is one of Office 2016 and later (`cx:chart`), such as a waterfall chart.
    ChartEx,
    /// The chart is a part of a drawing group (`wpg:graphicFrame` of `wpg:wgp`).
    InGroup,
    /// The part has no chart (`c:chart`) or no plot area (`c:plotArea`).
    NoPlotArea,
    /// The plot area holds a chart group other than bars, lines and scatter points, such as a
    /// pie, an area or a 3-D chart.
    OtherGroup,
    /// A bar group has no direction that reads (`c:barDir`, which the schema requires).
    NoBarDirection,
    /// The plot area holds no chart group, or more than one, such as bars with a line.
    NotOneGroup,
    /// The one chart group is lines (`c:lineChart`), which the rule of
    /// `ChartPlotArea::DefaultChart` does not draw.
    Lines,
    /// The lines are stacked or stacked to 100 % (`c:grouping` of `c:lineChart`).
    StackedLines,
    /// The line group adds drop lines, high-low lines or up-down bars.
    LineExtras,
    /// A series of the line group shows markers at its points (`c:marker`) that F-Office does
    /// not draw: a symbol other than a circle, a diamond, a square, a triangle, an x and a star,
    /// a look other than a solid fill and a solid outline of a set width, or a look of the
    /// chart's style on a series that sets its own line.
    LineMarkers,
    /// A series of the line group takes the colors of the chart's style (no `c:spPr`) in a
    /// group of more than six series.
    StyleColors,
    /// A series of the line group has no properties (`c:spPr`) in a chart that names a chart
    /// style (`c:style`), which is not supported.
    ChartStyle,
    /// A series of the line or scatter group is smoothed (`c:smooth`), which the target does not
    /// draw (`ChartSmoothLines::Unknown`).
    SmoothLines,
    /// A series' line has a stroke that the target does not draw: under
    /// `ChartLineStrokes::Unknown` no width that reads, caps or joins that are not written round,
    /// or a dash; under `StyleRound` a flat or square cap, a miter or bevel join, or a dash of
    /// its own (`a:custDash`).
    LineLook,
    /// The one chart group is scatter points (`c:scatterChart`), which the target does not draw
    /// (`ChartScatter::Unknown`).
    Scatter,
    /// The scatter group's style is other than straight lines and markers (`c:scatterStyle`
    /// other than `lineMarker`), or than smooth lines and markers (`smoothMarker`) on a target
    /// that draws smooth lines, which is not supported.
    ScatterStyle,
    /// The scatter group lets the colors of its points vary (`c:varyColors` not off).
    VariedColors,
    /// A series of the scatter group adds a trendline or error bars (`c:trendline`,
    /// `c:errBars`), on a target that does not draw them.
    SeriesExtras,
    /// The scatter chart has not one value axis at the bottom (`c:axPos val="b"`), its x axis,
    /// and one at the left (`l`).
    ScatterAxes,
    /// The scatter chart's x axis draws gridlines (`c:majorGridlines` or `c:minorGridlines`).
    XGridlines,
    /// The scatter chart has a legend, which is not supported.
    ScatterLegend,
    /// The bars are horizontal (`c:barDir val="bar"`), on a target that does not draw them
    /// (`ChartHorizontalBars::Unknown`) or in the scope of Word's default chart.
    HorizontalBars,
    /// The bars are stacked, stacked to 100 % or one behind the other, not clustered
    /// (`c:grouping`).
    NotClustered,
    /// The plot area has not one category axis and one value axis, such as a date axis in
    /// place of the category axis.
    Axes,
    /// An axis is deleted (`c:delete`) or shows its labels other than next to it
    /// (`c:tickLblPos`).
    AxisNotShown,
    /// The value axis has a logarithm, runs from its highest value, or sets a major unit not
    /// above zero or a minimum not below its maximum.
    ValueScale,
    /// The legend stands at the top right corner (`c:legendPos val="tr"`).
    LegendTopRight,
    /// The title is one that F-Office does not know: an automatic one that is not deleted and
    /// that the target does not hide, a title of its own whose automatic title is deleted, or
    /// one whose size does not read.
    UnknownTitle,
    /// A series has no solid fill that reads.
    SeriesFill,
    /// A series has no cached value for each of its points.
    SeriesValues,
    /// The bar group has no series.
    NoSeries,
    /// The series have different numbers of values.
    SeriesLengths,
    /// Every value is zero.
    AllZero,
    /// The chart shows no title, which the rule of `ChartPlotArea::DefaultChart` needs.
    Untitled,
    /// The legend does not stand at the bottom, or the chart has none, which the rule of
    /// `ChartPlotArea::DefaultChart` needs.
    LegendNotAtBottom,
    /// The value axis sets its minimum, maximum or major unit, outside the scope of the rule
    /// of `ChartPlotArea::DefaultChart`.
    SetScale,
    /// A value is below zero, outside the scope of the rule of `ChartPlotArea::DefaultChart`.
    NegativeValue,
    /// An axis crosses the other elsewhere than at the automatic zero, outside the scope of
    /// the rule of `ChartPlotArea::FontLines`.
    SetCrossing,
    /// The plot area has a manual layout other than one in the edge mode, outside the scope
    /// of the rule of `ChartPlotArea::FontLines`.
    OtherPlotPlace,
    /// A series has no name while the legend stands at the left or the right, outside the
    /// scope of the rule of `ChartPlotArea::FontLines`.
    UnnamedSeriesBesideLegend,
    /// An axis shows a title, outside the scope of the rule of `ChartPlotArea::FontLines`.
    AxisTitle,
    /// The value labels have a number format other than General, outside the scope of the
    /// rule of `ChartPlotArea::FontLines`.
    OtherNumberFormat,
    /// The plot area shows a data table (`c:dTable`), the series' values in a table below the
    /// plot, which F-Office does not draw.
    DataTable,
    /// A pie's series or one of its points is pulled out of the circle (`c:explosion` above 0),
    /// which F-Office does not draw.
    PieExplosion,
    /// A pie shows data labels at a position whose room F-Office does not know: one other than
    /// the center, the inner end, the outer end, the best fit and the default, or one that its
    /// points do not share.
    PieLabels,
}

/// A limit of F-Office's work that a value of the file can reach, which
/// [`Warning::LimitReached`] names. It bounds the work, and is not a measure of Word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Limit {
    /// The largest multiple of automatic line spacing (`MAX_LINE_MULTIPLE`): a `w:line` of the
    /// rule `auto`, or a DrawingML share of a line, beyond it or below its negative.
    LineMultiple,
    /// The most grid columns of a table (`MAX_GRID_COLUMNS`): a `w:gridSpan` or a
    /// `w:gridBefore` above it, a `w:tblGrid` of more columns, or a row that would widen the
    /// grid beyond it.
    GridColumns,
    /// The most trials of balanced columns (`MAX_BALANCE_TRIALS`): a section whose columns
    /// end at a continuous section break and fit within no trial, which keeps its columns as
    /// they fill.
    BalanceTrials,
    /// The most items of a page with the dashes of border lines (`MAX_DASHED_PAGE_ITEMS`): a
    /// piece of a dashed table line or paragraph border line whose dashes would take its page
    /// beyond them, which is drawn whole.
    DashedItems,
    /// The range of a length: a line of a table row whose edges lie beyond it, which no file
    /// gives, since every length that a reader takes lies within `Length::FILE_LIMIT`, and
    /// which leaves the row's lines whole, not cut at their junctions.
    LineRange,
    /// The largest font size of a run (`MAX_FONT_SIZE`): a `w:sz` or a `w:szCs` above it.
    FontSize,
    /// The most fields open at one place of a story (`MAX_FIELD_DEPTH`): a field that begins
    /// while that many are open, which is read as content of the field around it.
    FieldDepth,
}

impl Warning {
    /// The warning's kind, a short name that stays the same across versions and holds no name
    /// of the file, for a caller that counts warnings or writes them where the names of the
    /// file may not go.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::PartSkipped { .. } => "part-skipped",
            Self::RelationshipsSkipped { .. } => "relationships-skipped",
            Self::DrawingSkipped { drawing, .. } => match drawing {
                Drawing::Picture => "picture-skipped",
                Drawing::Chart => "chart-skipped",
                Drawing::SmartArt => "smartart-skipped",
                Drawing::Shape => "shape-skipped",
            },
            Self::WrapPolygonSkipped { .. } => "wrap-polygon-skipped",
            Self::ArtBorderNotDrawn { .. } => "art-border-not-drawn",
            Self::BorderPiecesNotDrawn { .. } => "border-pieces-not-drawn",
            Self::FontSubstituted { .. } => "font-substituted",
            Self::TextNotDrawn { .. } => "text-not-drawn",
            Self::FontNotFound { .. } => "font-not-found",
            Self::FaceNotFound { .. } => "face-not-found",
            Self::ScriptNotShaped { .. } => "script-not-shaped",
            Self::FontFileNotRead { .. } => "font-file-not-read",
            Self::InkNotMeasured { .. } => "ink-not-measured",
            Self::GlyphMissing { .. } => "glyph-missing",
            Self::InvalidValue { .. } => "invalid-value",
            Self::ValueNotSupported { .. } => "value-not-supported",
            Self::NoteIdRepeated { .. } => "note-id-repeated",
            Self::NoteMissing { .. } => "note-missing",
            Self::UndeclaredPrefix { .. } => "undeclared-prefix",
            Self::LimitReached { .. } => "limit-reached",
            Self::Metafile { warning, .. } => warning.kind(),
            Self::Svg { warning, .. } => warning.kind(),
            Self::DrawingMl { warning, .. } => warning.kind(),
            Self::FeatureNotSupported { feature, .. } => feature.kind(),
            Self::HyphenationPatternsMissing { .. } => "hyphenation-patterns-missing",
        }
    }

    /// The fidelity omission category of this warning, or `None` when the warning is tracked
    /// separately through font records or missing-glyph counts.
    ///
    /// Matched exhaustively inside `f-office-docx` so adding a new [`Warning`] or [`Drawing`]
    /// variant requires classifying it here rather than silently ignoring it.
    #[must_use]
    pub const fn omission_class(&self) -> Option<&'static str> {
        match self {
            Self::FontSubstituted { .. }
            | Self::TextNotDrawn { .. }
            | Self::FontNotFound { .. }
            | Self::FaceNotFound { .. }
            | Self::GlyphMissing { .. } => None,
            Self::DrawingSkipped { drawing, .. } => Some(match drawing {
                Drawing::Chart => "chart-skipped",
                Drawing::Picture => "picture-skipped",
                Drawing::SmartArt => "smartart-skipped",
                Drawing::Shape => "shape-skipped",
            }),
            Self::PartSkipped { .. } | Self::RelationshipsSkipped { .. } => Some("part-skipped"),
            Self::NoteMissing { .. } => Some("note-missing"),
            Self::ScriptNotShaped { .. } => Some("script-not-shaped"),
            Self::FontFileNotRead { .. } => Some("font-file-not-read"),
            Self::ArtBorderNotDrawn { .. } => Some("art-border-not-drawn"),
            Self::BorderPiecesNotDrawn { .. } => Some("border-pieces-not-drawn"),
            Self::WrapPolygonSkipped { .. } => Some("wrap-approximated"),
            Self::ValueNotSupported { .. }
            | Self::FeatureNotSupported { .. }
            | Self::HyphenationPatternsMissing { .. } => Some("feature-approximated"),
            Self::InkNotMeasured { .. } => Some("ink-not-measured"),
            Self::InvalidValue { .. }
            | Self::NoteIdRepeated { .. }
            | Self::UndeclaredPrefix { .. }
            | Self::LimitReached { .. } => Some("document-limit-or-invalid"),
            Self::Metafile { .. } | Self::Svg { .. } | Self::DrawingMl { .. } => {
                Some("drawing-detail-skipped")
            }
        }
    }
}

/// The text of [`Warning::InvalidValue`]: the value of `place` of the element `element` in the
/// part `part`, which does not read and reads as `read_as` says.
fn invalid_value(
    f: &mut fmt::Formatter<'_>,
    (part, element, place): (&Name, &Name, &ValuePlace),
    read_as: &ReadAs,
) -> fmt::Result {
    match place {
        ValuePlace::Text => f.write_str("the text")?,
        _ => write!(f, "the value of {place}")?,
    }
    write!(
        f,
        " of element {element} in part {part} does not read and {read_as}"
    )
}

/// The text of [`Warning::TextNotDrawn`].
fn not_drawn(f: &mut fmt::Formatter<'_>, asked: Option<&Name>, tried: &[Name]) -> fmt::Result {
    match asked {
        Some(asked) => write!(f, "text in font {asked} is not drawn")?,
        None => f.write_str("text that names no font is not drawn")?,
    }
    no_face(f, tried)
}

/// The text of [`Warning::FontNotFound`].
fn not_found(f: &mut fmt::Formatter<'_>, asked: Option<&Name>, tried: &[Name]) -> fmt::Result {
    match asked {
        Some(asked) => write!(f, "font {asked} is not found")?,
        None => f.write_str("the font of a mark, tab or break that names no font is not found")?,
    }
    no_face(f, tried)
}

/// The text of [`Warning::FaceNotFound`].
fn face_not_found(
    f: &mut fmt::Formatter<'_>,
    asked: Option<&Name>,
    faces: &[FaceStyle],
) -> fmt::Result {
    match asked {
        Some(asked) => write!(f, "font {asked} has no face of the style")?,
        None => f.write_str("the font of text that names no font has no face of the style")?,
    }
    for (index, style) in faces.iter().enumerate() {
        f.write_str(if index > 0 { ", " } else { " " })?;
        f.write_str(style.name())?;
    }
    f.write_str(", and its text in that style is drawn with a synthetic bold or italic")
}

/// The text of [`Warning::ScriptNotShaped`].
fn not_shaped(f: &mut fmt::Formatter<'_>, font: Option<&Name>, cause: ShapeFailure) -> fmt::Result {
    match font {
        Some(font) => write!(
            f,
            "text of a shaped script in {font} is not shaped: {cause}"
        ),
        None => write!(
            f,
            "text of a shaped script in a font of an unknown family is not shaped: {cause}"
        ),
    }
}

/// The end of the text of a warning of a font that no face draws: the families `tried`.
fn no_face(f: &mut fmt::Formatter<'_>, tried: &[Name]) -> fmt::Result {
    f.write_str(": the fonts have no face of ")?;
    for (index, family) in tried.iter().enumerate() {
        if index > 0 {
            f.write_str(", ")?;
        }
        write!(f, "{family}")?;
    }
    f.write_str(", nor one that stands in for them")
}

/// Coarse Unicode script or block for a character that rendered as `.notdef`, carrying no
/// document prose or raw code points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum UnicodeBlock {
    /// Basic Latin (U+0000–U+007F).
    BasicLatin,
    /// Latin-1 Supplement and Latin Extended blocks.
    LatinExtended,
    /// Greek and Coptic / Greek Extended.
    Greek,
    /// Cyrillic and Cyrillic extensions.
    Cyrillic,
    /// Hebrew.
    Hebrew,
    /// Arabic and Arabic presentation forms.
    Arabic,
    /// Devanagari and Devanagari Extended.
    Devanagari,
    /// Thai.
    Thai,
    /// CJK Unified Ideographs, radicals, and CJK punctuation/compatibility.
    Cjk,
    /// Hiragana.
    Hiragana,
    /// Katakana and Katakana Phonetic Extensions.
    Katakana,
    /// Hangul Jamo and Hangul Syllables.
    Hangul,
    /// General punctuation, arrows, box drawing, geometric shapes, dingbats, and symbols.
    Symbols,
    /// Mathematical operators and mathematical alphanumeric symbols.
    Mathematical,
    /// Emoticons, pictographs, and supplemental emoji symbols.
    Emoji,
    /// Private Use Area code points.
    PrivateUse,
    /// Any other Unicode block.
    Other,
}

impl UnicodeBlock {
    /// Classifies `ch` into a coarse Unicode script or block.
    #[must_use]
    pub const fn of(ch: char) -> Self {
        match ch {
            '\u{0000}'..='\u{007F}' => Self::BasicLatin,
            '\u{0080}'..='\u{02AF}'
            | '\u{1E00}'..='\u{1EFF}'
            | '\u{2C60}'..='\u{2C7F}'
            | '\u{A720}'..='\u{A7FF}' => Self::LatinExtended,
            '\u{0370}'..='\u{03FF}' | '\u{1F00}'..='\u{1FFF}' => Self::Greek,
            '\u{0400}'..='\u{052F}' | '\u{2DE0}'..='\u{2DFF}' | '\u{A640}'..='\u{A69F}' => {
                Self::Cyrillic
            }
            '\u{0590}'..='\u{05FF}' | '\u{FB1D}'..='\u{FB4F}' => Self::Hebrew,
            '\u{0600}'..='\u{06FF}'
            | '\u{0750}'..='\u{077F}'
            | '\u{08A0}'..='\u{08FF}'
            | '\u{FB50}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFF}' => Self::Arabic,
            '\u{0900}'..='\u{097F}' | '\u{A8E0}'..='\u{A8FF}' => Self::Devanagari,
            '\u{0E00}'..='\u{0E7F}' => Self::Thai,
            '\u{1100}'..='\u{11FF}'
            | '\u{3130}'..='\u{318F}'
            | '\u{A960}'..='\u{A97F}'
            | '\u{AC00}'..='\u{D7FF}' => Self::Hangul,
            '\u{3040}'..='\u{309F}' => Self::Hiragana,
            '\u{30A0}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' => Self::Katakana,
            '\u{2E80}'..='\u{303F}'
            | '\u{3100}'..='\u{312F}'
            | '\u{3190}'..='\u{31EF}'
            | '\u{3200}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE30}'..='\u{FE4F}'
            | '\u{FF00}'..='\u{FFEF}'
            | '\u{20000}'..='\u{2FFFF}' => Self::Cjk,
            '\u{2200}'..='\u{22FF}'
            | '\u{27C0}'..='\u{27EF}'
            | '\u{2980}'..='\u{2AFF}'
            | '\u{1D400}'..='\u{1D7FF}' => Self::Mathematical,
            '\u{1F000}'..='\u{1FAFF}' => Self::Emoji,
            '\u{2000}'..='\u{21FF}'
            | '\u{2300}'..='\u{27BF}'
            | '\u{27F0}'..='\u{297F}'
            | '\u{2B00}'..='\u{2BFF}' => Self::Symbols,
            '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFF}' => Self::PrivateUse,
            _ => Self::Other,
        }
    }

    /// Stable machine-readable identifier for this block.
    #[must_use]
    pub const fn kind(self) -> &'static str {
        match self {
            Self::BasicLatin => "basic-latin",
            Self::LatinExtended => "latin-extended",
            Self::Greek => "greek",
            Self::Cyrillic => "cyrillic",
            Self::Hebrew => "hebrew",
            Self::Arabic => "arabic",
            Self::Devanagari => "devanagari",
            Self::Thai => "thai",
            Self::Cjk => "cjk",
            Self::Hiragana => "hiragana",
            Self::Katakana => "katakana",
            Self::Hangul => "hangul",
            Self::Symbols => "symbols",
            Self::Mathematical => "mathematical",
            Self::Emoji => "emoji",
            Self::PrivateUse => "private-use",
            Self::Other => "other",
        }
    }

    /// Human-readable name for this Unicode block.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::BasicLatin => "Basic Latin",
            Self::LatinExtended => "Latin Extended",
            Self::Greek => "Greek",
            Self::Cyrillic => "Cyrillic",
            Self::Hebrew => "Hebrew",
            Self::Arabic => "Arabic",
            Self::Devanagari => "Devanagari",
            Self::Thai => "Thai",
            Self::Cjk => "CJK Unified Ideographs",
            Self::Hiragana => "Hiragana",
            Self::Katakana => "Katakana",
            Self::Hangul => "Hangul",
            Self::Symbols => "Punctuation & Symbols",
            Self::Mathematical => "Mathematical Operators",
            Self::Emoji => "Emoji",
            Self::PrivateUse => "Private Use",
            Self::Other => "Other Unicode",
        }
    }
}

impl fmt::Display for UnicodeBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// How a font family requested by the document resolved during layout.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FontOutcome {
    /// Resolved natively to a face of the requested family (installed or document-embedded).
    Native,
    /// Resolved to another family as a stand-in or fallback.
    Substituted(SubstituteLayout),
    /// No face could be found to draw the requested family.
    Missing,
}

impl FontOutcome {
    /// Stable kebab-case classification of how this font family resolved.
    ///
    /// Matched exhaustively inside `f-office-docx` so adding a new [`FontOutcome`] or
    /// [`SubstituteLayout`] variant requires classifying it here.
    #[must_use]
    pub const fn match_kind(&self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Missing => "missing",
            Self::Substituted(layout) => match layout {
                SubstituteLayout::Exact => "exact-stand-in",
                SubstituteLayout::Metrics => "metric-stand-in",
                SubstituteLayout::OtherVersion { .. } => "other-version",
                SubstituteLayout::Fallback => "fallback",
                SubstituteLayout::Widths => "widths",
            },
        }
    }
}

/// The resolved outcome for one font family touched during layout.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct FontRecord {
    /// The family requested by the document, or `None` when no family was named.
    pub asked: Option<Name>,
    /// The family name of the face that drew it, when known.
    pub used: Option<Name>,
    /// The version of the face that drew it, when known.
    pub version: Option<Name>,
    /// How the requested family resolved.
    pub outcome: FontOutcome,
}

impl FontRecord {
    /// Creates one font resolution record.
    #[must_use]
    pub const fn new(
        asked: Option<Name>,
        used: Option<Name>,
        version: Option<Name>,
        outcome: FontOutcome,
    ) -> Self {
        Self {
            asked,
            used,
            version,
            outcome,
        }
    }
}

/// How the layout of a face that draws another family stands to that family's layout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SubstituteLayout {
    /// A face with the family's glyph widths at most, such as Liberation Sans for Arial, so
    /// that lines can break where the family's do not.
    #[default]
    Widths,
    /// A verified metric-compatible stand-in whose advance widths and line metrics match the
    /// target's own face of the family, so lines break in the same places.
    Metrics,
    /// An open font made from the target's own face of the family, which has its layout.
    Exact,
    /// An open font made for another version of a family than the target's own face of it.
    OtherVersion {
        /// The family that the open font stands in for.
        family: Name,
        /// The version of the family that it was made for, such as "7.06".
        made_for: Name,
        /// The version of the target's own face of the family, such as "5.01.2x".
        target: Name,
    },
    /// A fallback font of another family used because neither the requested family nor a
    /// metric-compatible stand-in was available, so lines can break in other places.
    Fallback,
}

/// The text of the warning of a substituted font.
fn substituted(
    f: &mut fmt::Formatter<'_>,
    asked: &Name,
    used: Option<&Name>,
    version: Option<&Name>,
    layout: &SubstituteLayout,
) -> fmt::Result {
    let Some(used) = used else {
        return write!(f, "font {asked} is drawn with another font");
    };
    write!(f, "font {asked} is drawn with {used}")?;
    let Some(version) = version else {
        return Ok(());
    };
    match layout {
        SubstituteLayout::Widths => Ok(()),
        SubstituteLayout::Metrics => write!(f, " {version}, which matches its metrics"),
        SubstituteLayout::Exact => write!(f, " {version}, which has its layout"),
        SubstituteLayout::Fallback => write!(f, " {version} as a fallback"),
        SubstituteLayout::OtherVersion {
            family,
            made_for,
            target,
        } => write!(
            f,
            " {version}, made for {family} {made_for}; this target has {family} {target}, so \
             lines can break in other places"
        ),
    }
}

/// The text of [`Warning::GlyphMissing`].
fn glyph_missing(
    f: &mut fmt::Formatter<'_>,
    font: Option<&Name>,
    block: UnicodeBlock,
    count: u32,
) -> fmt::Result {
    let unit = if count == 1 { "glyph" } else { "glyphs" };
    match font {
        Some(font) => write!(f, "font {font} is missing {count} {unit} in {block}"),
        None => write!(
            f,
            "a font of an unknown family is missing {count} {unit} in {block}"
        ),
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PartSkipped { part, reason } => write!(f, "part {part} is skipped: {reason}"),
            Self::RelationshipsSkipped { part } => write!(
                f,
                "the relationships of part {part} do not read, and what they name is left out"
            ),
            Self::DrawingSkipped {
                drawing,
                part,
                reason,
            } => write!(f, "a {drawing} of part {part} is left out: {reason}"),
            Self::WrapPolygonSkipped { part, reason } => write!(
                f,
                "a wrap polygon of part {part} is left out, and the text keeps out of its \
                 drawing's box: {reason}"
            ),
            Self::ArtBorderNotDrawn { style, size } => write!(
                f,
                "a page border side of the art style {style} at {size} pt is not drawn: the \
                 caller gave no picture of it"
            ),
            Self::BorderPiecesNotDrawn { style, size } => write!(
                f,
                "a page border side of the style {style} at {size} eighths of a point is not \
                 drawn: the caller gave no mask of one of its pieces"
            ),
            Self::FontSubstituted {
                asked,
                used,
                version,
                layout,
            } => substituted(f, asked, used.as_ref(), version.as_ref(), layout),
            Self::TextNotDrawn { asked, tried, .. } => not_drawn(f, asked.as_ref(), tried),
            Self::FontNotFound { asked, tried, .. } => not_found(f, asked.as_ref(), tried),
            Self::FaceNotFound { asked, faces, .. } => face_not_found(f, asked.as_ref(), faces),
            Self::ScriptNotShaped { font, cause } => not_shaped(f, font.as_ref(), *cause),
            Self::FontFileNotRead { file, cause } => write!(
                f,
                "font file {file} did not load, and its face counts as missing: {cause}"
            ),
            Self::InkNotMeasured {
                font: Some(font),
                cause,
            } => write!(
                f,
                "the ink of a glyph of {font} is not measured, and the glyph is placed as one \
                 without ink: {cause}"
            ),
            Self::InkNotMeasured { font: None, cause } => write!(
                f,
                "the ink of a glyph of a font of an unknown family is not measured, and the \
                 glyph is placed as one without ink: {cause}"
            ),
            Self::GlyphMissing { font, block, count } => {
                glyph_missing(f, font.as_ref(), *block, *count)
            }
            Self::InvalidValue {
                part,
                element,
                place,
                read_as,
            } => invalid_value(f, (part, element, place), read_as),
            Self::ValueNotSupported {
                part,
                element,
                place,
                value,
            } => write!(
                f,
                "the value {value} of {place} of element {element} in part {part} is drawn as \
                 another value"
            ),
            Self::NoteIdRepeated { part, id } => write!(
                f,
                "a note of part {part} has the ID {id} of an earlier note, and one of the two is kept"
            ),
            Self::NoteMissing { part, note, id } => write!(
                f,
                "a reference of part {part} names the {note} {id}, which no note has, and its \
                 number is drawn without a note"
            ),
            Self::UndeclaredPrefix { part, prefix } => write!(
                f,
                "part {part} uses the namespace prefix {prefix} without a declaration, and \
                 no reader takes an element of it"
            ),
            Self::LimitReached { part, limit } => write!(f, "in part {part}, {limit}"),
            Self::Metafile { part, warning } => write!(f, "in the picture {part}, {warning}"),
            Self::Svg { part, warning } => write!(f, "in part {part}, {warning}"),
            Self::DrawingMl { part, warning } => write!(f, "in part {part}, {warning}"),
            Self::FeatureNotSupported { part, feature } => write!(f, "in part {part}, {feature}"),
            Self::HyphenationPatternsMissing { part, language } => write!(
                f,
                "in part {part}, automatic hyphenation has no hyphenation patterns of the \
                 language {}, and no word of it is hyphenated at the end of a line",
                language.tag()
            ),
        }
    }
}

impl fmt::Display for ReadAs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Zero => f.write_str("reads as 0"),
            Self::Missing => f.write_str("counts as missing"),
            Self::Value(name) => write!(f, "reads as {name}"),
        }
    }
}

impl fmt::Display for Drawing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Picture => "picture",
            Self::Chart => "chart",
            Self::SmartArt => "SmartArt graphic",
            Self::Shape => "shape",
        })
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LineMultiple => {
                "a paragraph asks for a larger multiple of automatic line spacing than F-Office \
                 takes, and its spacing stops at the limit"
            }
            Self::GridColumns => {
                "a table asks for more grid columns than F-Office takes, and its grid stops at \
                 the limit"
            }
            Self::BalanceTrials => {
                "a section's balanced columns fit within no trial that F-Office makes, and they \
                 stay as they fill"
            }
            Self::DashedItems => {
                "a page's border lines have more dashes than F-Office draws, and a line past the \
                 limit is drawn whole"
            }
            Self::LineRange => {
                "a table line lies beyond the range of a length, and the lines of its row are \
                 drawn whole"
            }
            Self::FontSize => {
                "a run asks for a larger font size than F-Office takes, and its size stops at the \
                 limit"
            }
            Self::FieldDepth => {
                "a field begins inside more fields than F-Office keeps open, and it is read as \
                 the content of the field around it"
            }
        })
    }
}

/// Whether a note reference names a footnote or an endnote, which [`Warning::NoteMissing`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoteKind {
    /// A footnote (`w:footnoteReference`).
    Footnote,
    /// An endnote (`w:endnoteReference`).
    Endnote,
}

impl fmt::Display for NoteKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Footnote => "footnote",
            Self::Endnote => "endnote",
        })
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Missing => "the package has no such part",
            Self::NotXml => "the part is not XML that reads",
            Self::Unlinked => "it names no part of the package",
            Self::Unsupported => "F-Office does not draw what it holds",
            Self::Equivalent => "an earlier entry has a name that differs only in case",
            Self::OutOfRange => {
                "a place or a size that its values give lies beyond the range of a length"
            }
            Self::NotPlaced => "its layout gives no place for what it holds",
            Self::Chart(reason) => return write!(f, "F-Office does not draw a chart {reason}"),
        })
    }
}

impl fmt::Display for ChartReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ChartEx => "of Office 2016 and later",
            Self::InGroup => "in a drawing group",
            Self::NoPlotArea => "without a plot area",
            Self::OtherGroup => {
                "whose plot area holds a chart group other than bars, lines and scatter points"
            }
            Self::NoBarDirection => "with a bar group whose direction does not read",
            Self::NotOneGroup => "whose plot area holds no chart group or more than one",
            Self::Lines => "of lines on this target",
            Self::StackedLines => "of stacked lines",
            Self::LineExtras => "of lines with drop lines, high-low lines or up-down bars",
            Self::LineMarkers => "of lines with markers of another kind",
            Self::StyleColors => "of more than six lines in the colors of the chart's style",
            Self::ChartStyle => {
                "of lines in the look of a chart style other than style 2 that it names"
            }
            Self::SmoothLines => "of smoothed lines",
            Self::LineLook => "of lines without a width, round caps and round joins",
            Self::Scatter => "of scatter points on this target",
            Self::ScatterStyle => "of scatter points in a style other than lines and markers",
            Self::VariedColors => "of scatter points whose colors vary",
            Self::SeriesExtras => "with a trendline or error bars on this target",
            Self::ScatterAxes => {
                "of scatter points without one value axis below and one at the left"
            }
            Self::XGridlines => "of scatter points with gridlines of the x axis",
            Self::ScatterLegend => "of scatter points with a legend",
            Self::HorizontalBars => "of horizontal bars",
            Self::NotClustered => "whose bars are not clustered",
            Self::Axes => "without one category axis and one value axis",
            Self::AxisNotShown => "with an axis that is deleted or whose labels are not next to it",
            Self::ValueScale => "whose value axis has a scale that it does not draw",
            Self::LegendTopRight => "whose legend stands at the top right corner",
            Self::UnknownTitle => "whose title it does not know",
            Self::SeriesFill => "with a series without a solid fill",
            Self::SeriesValues => "with a series without a cached value for each point",
            Self::NoSeries => "without a series",
            Self::SeriesLengths => "whose series differ in their numbers of values",
            Self::AllZero => "whose values are all zero",
            Self::Untitled => "without a title on this target",
            Self::LegendNotAtBottom => "whose legend is not at the bottom on this target",
            Self::SetScale => "whose value axis sets its scale on this target",
            Self::NegativeValue => "with a value below zero on this target",
            Self::SetCrossing => "whose axes cross elsewhere than at zero on this target",
            Self::OtherPlotPlace => "whose plot area has another manual layout on this target",
            Self::UnnamedSeriesBesideLegend => {
                "with a series without a name beside its legend on this target"
            }
            Self::AxisTitle => "with an axis title on this target",
            Self::OtherNumberFormat => {
                "whose value labels have a number format other than General on this target"
            }
            Self::DataTable => "whose plot area shows a data table",
            Self::PieExplosion => "of a pie whose slices are pulled out",
            Self::PieLabels => "of a pie with data labels at another position",
        })
    }
}

/// The warnings of a layout.
pub type Warnings = f_office_warnings::Warnings<Warning>;

/// A value of a layout with its warnings.
pub type Warned<T> = f_office_warnings::Warned<T, Warning>;

/// The warning of a drawing that the layout leaves out.
pub(crate) fn skipped(drawing: Drawing, part: &str, reason: Reason) -> Warning {
    Warning::DrawingSkipped {
        drawing,
        part: Name::new(part),
        reason,
    }
}

/// The warnings of the records of an EMF or WMF picture of `part`, from one play into a frame
/// of one inch. Which records its player leaves out depends on the file only, so one play for
/// each story part that shows it gives them, however many times and at whatever size the layout
/// draws it.
pub(crate) fn of_metafile(
    image: &Image,
    part: &str,
    metafiles: Option<&crate::metafile::InspectionCache>,
    warnings: &mut Warnings,
) {
    if let Some(inspected) = crate::metafile::inspect_with(metafiles, image) {
        let part = Name::new(part);
        warnings.extend(inspected.warnings.clone(), |warning| Warning::Metafile {
            part: part.clone(),
            warning,
        });
    }
}

fn font_family_name(fonts: &dyn Fonts, font: FontId) -> Option<Name> {
    fonts
        .family_name(font)
        .map(|family| Name::new(&family))
        .filter(|family| !family.as_str().is_empty())
}

/// Counts rendered `.notdef` glyphs (`id == 0`) in `list`, grouped by `(Some(font), UnicodeBlock)`.
/// Never records raw document text or code points.
pub(crate) fn collect_missing_glyphs(
    list: &DisplayList,
    out: &mut BTreeMap<(Option<FontId>, UnicodeBlock), u32>,
) {
    fn walk(items: &[Item], out: &mut BTreeMap<(Option<FontId>, UnicodeBlock), u32>) {
        for item in items {
            match item {
                Item::Glyphs(run) => {
                    for glyph in &run.glyphs {
                        if glyph.id != 0 {
                            continue;
                        }
                        let ch = run
                            .glyph_text(glyph)
                            .and_then(|text| text.chars().find(|ch| !ch.is_control()));
                        let block = ch.map_or(UnicodeBlock::Other, UnicodeBlock::of);
                        out.entry((Some(run.font), block))
                            .and_modify(|count| *count = count.saturating_add(1))
                            .or_insert(1);
                    }
                }
                Item::Group(group) => walk(&group.items, out),
                _ => {}
            }
        }
    }
    for page in list.pages() {
        walk(page.items(), out);
    }
}

/// Returns deduplicated per-family font resolution records derived directly from `notes`:
/// substituted families first, then missing families not already resolved by substitution, then
/// native matches not already covered by a non-native outcome.
pub(crate) fn font_records(notes: &FontNotes, fonts: &dyn Fonts) -> Vec<FontRecord> {
    let mut records = Vec::new();
    let mut seen = HashSet::new();
    let mut substituted_asked = HashSet::new();
    let mut non_native_asked = HashSet::new();

    for ((asked, font), resolution) in &notes.substituted {
        let layout = match resolution {
            FontResolution::Fallback => SubstituteLayout::Fallback,
            FontResolution::StandIn => fonts.substitute_layout(&FamilyName::new(asked), *font),
        };
        let key = asked.to_ascii_lowercase();
        substituted_asked.insert(key.clone());
        non_native_asked.insert(key);
        push_font_record(
            FontRecord {
                asked: Some(Name::new(asked)),
                used: font_family_name(fonts, *font),
                version: fonts.face_version(*font).map(|version| Name::new(&version)),
                outcome: FontOutcome::Substituted(layout),
            },
            &mut records,
            &mut seen,
        );
    }

    for (asked, _) in (notes.not_drawn.keys()).chain(faceless_only(notes)) {
        if let Some(name) = asked.as_deref() {
            let key = name.to_ascii_lowercase();
            if substituted_asked.contains(&key) {
                continue;
            }
            non_native_asked.insert(key);
        }
        push_font_record(
            FontRecord {
                asked: asked.as_deref().map(Name::new),
                used: None,
                version: None,
                outcome: FontOutcome::Missing,
            },
            &mut records,
            &mut seen,
        );
    }

    for (asked, font) in &notes.matched {
        if non_native_asked.contains(&asked.to_ascii_lowercase()) {
            continue;
        }
        push_font_record(
            FontRecord {
                asked: Some(Name::new(asked)),
                used: font_family_name(fonts, *font),
                version: fonts.face_version(*font).map(|version| Name::new(&version)),
                outcome: FontOutcome::Native,
            },
            &mut records,
            &mut seen,
        );
    }

    records
}

fn push_font_record(
    record: FontRecord,
    records: &mut Vec<FontRecord>,
    seen: &mut HashSet<FontRecord>,
) {
    if seen.insert(record.clone()) {
        records.push(record);
    }
}

fn push_font_failures(notes: &FontNotes, fonts: &dyn Fonts, warnings: &mut Warnings) {
    for &(font, cause) in &notes.unshaped {
        warnings.push(Warning::ScriptNotShaped {
            font: font_family_name(fonts, font),
            cause,
        });
    }
    for &(font, cause) in &notes.ink_not_measured {
        warnings.push(Warning::InkNotMeasured {
            font: font_family_name(fonts, font),
            cause,
        });
    }
    for (&(font, block), &count) in &notes.missing_glyphs {
        if count > 0 {
            warnings.push(Warning::GlyphMissing {
                font: font.and_then(|font| font_family_name(fonts, font)),
                block,
                count,
            });
        }
    }
    for not_read in fonts.files_not_read() {
        warnings.push(Warning::FontFileNotRead {
            file: Name::new(&not_read.file),
            cause: not_read.cause,
        });
    }
}

/// The warnings of the faces that the shapers chose: each family that a face of another
/// family drew, each family whose text no face drew, each other family that it found no face of,
/// each font whose text of a shaped script
/// the caller could not shape, each font with a glyph whose ink the caller could not
/// measure, once for each cause, each font with missing `.notdef` glyphs by Unicode block,
/// and each font file that did not load when the caller chose one of its faces.
pub(crate) fn of_fonts(notes: &FontNotes, fonts: &dyn Fonts, warnings: &mut Warnings) {
    for ((asked, font), resolution) in &notes.substituted {
        let layout = match resolution {
            FontResolution::Fallback => SubstituteLayout::Fallback,
            FontResolution::StandIn => fonts.substitute_layout(&FamilyName::new(asked), *font),
        };
        warnings.push(Warning::FontSubstituted {
            asked: Name::new(asked),
            used: font_family_name(fonts, *font),
            version: fonts.face_version(*font).map(|version| Name::new(&version)),
            layout,
        });
    }
    for ((asked, tried), styles) in &notes.not_drawn {
        // A family whose text is left out warns of that only, though its marks take no face
        // too: the warning names the styles of both.
        let marks = notes.faceless.get(&(asked.clone(), tried.clone()));
        warnings.push(Warning::TextNotDrawn {
            asked: asked.as_deref().map(Name::new),
            tried: tried.iter().map(|family| Name::new(family)).collect(),
            faces: in_order(styles.iter().chain(marks.into_iter().flatten())),
        });
    }
    for key @ (asked, tried) in faceless_only(notes) {
        warnings.push(Warning::FontNotFound {
            asked: asked.as_deref().map(Name::new),
            tried: tried.iter().map(|family| Name::new(family)).collect(),
            faces: in_order(notes.faceless.get(key).into_iter().flatten()),
        });
    }
    for ((asked, tried), styles) in &notes.unstyled {
        warnings.push(Warning::FaceNotFound {
            asked: asked.as_deref().map(Name::new),
            tried: tried.iter().map(|family| Name::new(family)).collect(),
            faces: in_order(styles.iter()),
        });
    }
    push_font_failures(notes, fonts, warnings);
}

/// The fonts of which the layout found no face, other than those whose text it left out.
fn faceless_only(notes: &FontNotes) -> impl Iterator<Item = &(Option<String>, Vec<String>)> {
    (notes.faceless.keys()).filter(|key| !notes.not_drawn.contains_key(*key))
}

/// The styles `styles`, each once, in the order of [`FaceStyle::ALL`].
fn in_order<'a>(styles: impl Iterator<Item = &'a FaceStyle>) -> Vec<FaceStyle> {
    let styles: std::collections::BTreeSet<FaceStyle> = styles.copied().collect();
    styles.into_iter().collect()
}

#[cfg(test)]
mod tests;
