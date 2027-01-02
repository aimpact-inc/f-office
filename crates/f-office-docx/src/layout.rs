//! Paragraphs and pages.
//!
//! The layout fills the pages of a body in one pass. Its parts live in submodules: `pages`
//! for page geometry, headers and footers, `paragraph` for the flow of paragraphs and the
//! page break rules, `measure` for resolving and measuring paragraphs, `line` for placing and
//! drawing lines, and `table`, `floating`, `frames`, `notes`, `endnotes` and `sections` for
//! those parts of a document.

mod art_borders;
mod bidi;
mod chart;
mod columns;
mod cursor;
mod dashes;
mod decisions;
mod edit_cache;
mod edit_route;
mod endnotes;
mod floating;
mod frames;
mod if_fields;
mod incremental_state;
mod line;
mod line_text;
pub(crate) mod markup;
mod measure;
mod metafile;
mod notes;
mod output;
mod page_items;
mod pages;
mod paragraph;
mod pattern_fills;
mod piece_borders;
mod sections;
mod shadow;
mod shift_list;
mod style_refs;
mod svg;
mod table;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
mod text_path;

pub(crate) use chart::chart_text_looks;
pub(crate) use cursor::{Budget, LayoutCursor};
pub(crate) use decisions::{break_texts, run_format, take_border_sides};
#[cfg(test)]
pub(crate) use edit_cache::Resume;
pub(crate) use edit_cache::{
    CheckpointMove, ConvergenceTarget, FastMultiPageResult, FastPagePatch, FastParagraphResult,
    FlowPlace, PageCheckpoint, ParagraphSlot, RecordedNotes, ReflowStart, SlotMove, cell_bailout,
    cell_keeps_bailout,
};
pub use edit_route::{CheckpointDisabled, ContentKind, FastPathBailout, ReflowReason};
pub use floating::{LaterAnchors, NoteHeights};
pub(crate) use incremental_state::LayoutState;
pub(crate) use line_text::RunSpan;
pub use line_text::{LineText, LineTextEnd, LineTurn, TextCluster};
pub(crate) use measure::{label_space_props, list_label_props, mark_run_props};
pub(crate) use metafile::metafile_props;
pub use notes::NotePlaces;
pub(crate) use shift_list::{Moved, Shift, ShiftList};
pub(crate) use table::{CellItems, CellSlot};

use std::borrow::Cow;
use std::rc::Rc;

use f_office_paint::{DisplayList, Item, Rect, Rgb};
use f_office_units::{Length, count_factor};

use crate::body::{Block, Body, NoteId, Notes, ParagraphId, Section, SectionStart, Sections};
use crate::comments::Comments;
use crate::dates::DateTime;
use crate::note_setup::{ByNoteKind, NoteLabel, NoteSetup};
use crate::numbering::{Label, NumberContext, Numbering};
use crate::props::{ParaProps, RunProps};
use crate::styles::{Settings, SideMargins, Styles, TableStyle};
use crate::table::Table;
use crate::text::Shaper;
use paragraph::{HeldBorders, NewPageSpace, Previous};
use sections::SectionIndex;

/// What every flow of a layout pass reads and no flow changes: the document's styles,
/// settings, lists and parts, the target's device and quirks, the date and the custom
/// properties, and what an earlier pass found. It has no `Clone`: a later pass takes what the
/// pass before found in place of `earlier`, and the passes borrow one copy of the document's
/// parts. The sections of the body are not in it: only the body's layout reads them
/// (`Layout::new`), and a story fills one section of its own (`Layout::story`).
pub struct Context<'a> {
    /// The name of the main document's part, which the warning of a setting names where its
    /// default acts and no layer of the cascade sets it (`Layout::setting_part`).
    pub main: &'a str,
    /// The styles.
    pub styles: &'a Styles,
    /// The settings.
    pub settings: &'a Settings,
    /// The HTML divs of the web settings part whose margins or borders change their
    /// paragraphs, of which the layout warns.
    pub html_divs: &'a crate::web_settings::HtmlDivs<'a>,
    /// The list definitions, with their counters at the start of the body.
    pub numbering: Rc<Numbering>,
    /// The footnotes.
    pub notes: Rc<Notes>,
    /// The endnotes.
    pub endnotes: Rc<Notes>,
    /// The comments, which Word prints in balloons beside the pages.
    pub comments: Rc<Comments>,
    /// The target's layout device, from its profile.
    pub device: crate::grid::Device,
    /// The variant of every quirk that the target's profile names, which the layout's rules
    /// of tables, VML shapes and page breaks read; the device reads its own quirks.
    pub quirks: crate::quirks::Quirks,
    /// The local date and time that `DATE` and `TIME` fields show, or none for their stored
    /// results.
    pub now: Option<DateTime>,
    /// The name of the document's file that `FILENAME` fields show, or none for their stored
    /// results.
    pub file_name: Option<&'a str>,
    /// The custom properties of the document, which `DOCPROPERTY` fields show.
    pub properties: std::sync::Arc<crate::properties::Properties>,
    /// The time zone of the machine, in minutes east of UTC, in which a target that writes a
    /// date property as its local date writes it (the last layer's that sets one).
    pub zone_minutes: i32,
    /// The screen of the machine, on whose pixels a target draws the WMF picture of an inline
    /// VML picture, or none for a target that draws nothing on them.
    pub screen: Option<crate::configuration::ScreenPixels>,
    /// What an earlier pass found, or nothing in a first pass.
    pub earlier: EarlierPass,
    /// The paragraph ID of the text that the layout builds for a balloon that shows no
    /// comment: the label of a deleted table cell and the words of a change of formatting. One
    /// ID of the document serves them all, as no record keeps a balloon's lines.
    pub balloon_label: ParagraphId,
    /// The pictures of the art page borders that the caller gives.
    pub art: &'a crate::ArtPictures,
    /// Active markup display mode for this layout pass.
    pub markup_mode: crate::revisions::MarkupMode,
    /// The markup colors of the document's authors, which their balloons and deleted cells take.
    pub authors: &'a crate::authors::AuthorPalette,
    /// Configured proofing languages for automatic hyphenation, or `None` to use the target's
    /// default language set.
    pub proofing_languages: Option<&'a [f_office_hyphenate::Language]>,
    /// The hyphenation patterns of the options, by which automatic hyphenation breaks words.
    pub hyphenation_patterns: &'a f_office_hyphenate::HyphenationPatterns,
}

impl Context<'_> {
    /// The context of the stories that the body's pages hold, such as headers, footers,
    /// footnotes, frames, text boxes and balloons: the same styles, settings, device, date and
    /// properties, with none of the document's parts and nothing of an earlier pass. It holds
    /// no lists either: a story's lists go on from the counters of the flow that holds it,
    /// which its layout takes (`Layout::story`), so a copy here would go unread.
    /// It copies the behavior from before the shared context, in which each story made its own
    /// empty parts: in a story, a footnote, endnote or comment reference finds no note or
    /// comment, and `PAGEREF`, `REF` and `STYLEREF` fields and the wraps of drawings find
    /// nothing of an earlier pass. Each is an open rule question.
    #[must_use]
    pub fn for_stories(&self) -> Self {
        Self {
            numbering: Rc::new(Numbering::default()),
            notes: Rc::new(Notes::default()),
            endnotes: Rc::new(Notes::default()),
            comments: Rc::new(Comments::default()),
            properties: std::sync::Arc::clone(&self.properties),
            earlier: EarlierPass::default(),
            ..*self
        }
    }
}

/// What an earlier pass of the layout found, which the next pass shows.
#[derive(Clone, Default)]
pub struct EarlierPass {
    /// The number of pages, which the body's `NUMPAGES` fields show.
    pub page_count: Option<i64>,
    /// The wraps of the drawings placed from a page or its margins, by page, which apply from
    /// the top of their page.
    pub wraps: PageWraps,
    /// The page number text of each bookmark, which `PAGEREF` fields show, or `None` before a
    /// pass found them.
    pub bookmarks: Option<BookmarkPages>,
    /// The paragraph number contexts of the bookmarks, which `REF` fields show.
    pub bookmark_numbers: BookmarkNumbers,
    /// Whether the `REF` fields keep their stored results, as in the passes that find the pages
    /// of the bookmarks that `PAGEREF` fields show.
    pub stored_number_refs: bool,
    /// The styled text of the pages, which sizes each page's header and footer while the body
    /// fills the pages, so that a `STYLEREF` field there has the text of its page.
    pub header_styles: HeaderStyles,
    /// The place of each footnote among the footnotes whose references stand on its page,
    /// which numbers the footnotes of a section that starts their numbers again on each page.
    pub note_places: NotePlaces,
    /// The drawings placed down from their paragraph whose anchor an earlier pass found on a
    /// later page than the paragraph's first line, which this pass places from the top of the
    /// paragraph's part on that page.
    pub later_anchors: LaterAnchors,
    /// The height of the footnotes of each page, which the floating drawings of the body that
    /// count from the body's area keep above its end.
    pub note_heights: NoteHeights,
}

impl EarlierPass {
    /// This earlier pass as a layout sees it whose first page is page `first` of the pass, as a
    /// reflow from the checkpoint of that page: what it found on each page counts from page
    /// `first`. A layout from a later page meets no wrap when none lies on page `first` or
    /// after it; else it gives the reason why such a layout cannot start there. The styled text
    /// of the pages keeps the pages of the whole pass, as such a layout looks it up by the page
    /// of the whole document.
    pub(crate) fn seen_from_page(&self, first: usize) -> Result<Self, CheckpointDisabled> {
        if first == 0 {
            return Ok(self.clone());
        }
        if self.wraps.end_page() > first {
            return Err(CheckpointDisabled::WRAPS);
        }
        Ok(Self {
            wraps: PageWraps::default(),
            note_heights: self.note_heights.seen_from_page(first),
            ..self.clone()
        })
    }
}

/// The styled text of the pages of a layout pass, which `STYLEREF` fields in the headers and
/// footers of a later pass show while that pass sizes its pages.
#[derive(Clone, Default)]
pub struct HeaderStyles(Option<std::rc::Rc<style_refs::StyledPages>>);

/// A section with the headers and footers that it uses.
#[derive(Clone, Debug)]
pub struct SectionLayout {
    /// The page size and margins.
    pub section: Section,
    /// How the section starts.
    pub start: SectionStart,
    /// The index after the section's last block.
    pub end: usize,
    /// Whether the section sets its own first page number.
    pub restarts_numbers: bool,
    /// The headers.
    pub headers: Stories,
    /// The footers.
    pub footers: Stories,
    /// The borders around the pages.
    pub borders: Option<crate::body::PageBorders>,
    /// How its footnotes and endnotes are numbered and where they stand: its own elements
    /// over the settings.
    pub notes: ByNoteKind<NoteSetup>,
    /// Whether the section's own `w:sectPr/w:footnotePr` sets `w:pos="beneathText"`.
    pub(crate) footnotes_beneath_text: bool,
    /// Whether the section suppresses endnote placement (`w:sectPr/w:noEndnote`).
    pub(crate) no_endnote: bool,
}

impl SectionLayout {
    /// A section of the page settings `section` that holds the `blocks` blocks of its flow,
    /// starts on a new page, sets no page number of its own, has no headers, footers or
    /// page borders and the notes of a document that sets nothing: the one section of a
    /// story, the area that the story fills.
    #[must_use]
    pub fn plain(section: &Section, blocks: usize) -> Self {
        Self {
            section: *section,
            start: SectionStart::NextPage,
            end: blocks,
            restarts_numbers: false,
            headers: Stories::default(),
            footers: Stories::default(),
            borders: None,
            notes: ByNoteKind::DEFAULT,
            footnotes_beneath_text: false,
            no_endnote: false,
        }
    }
}

/// The section and the number of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PageInfo {
    section: SectionIndex,
    number: i64,
    /// Whether the page is the first page of its section.
    first: bool,
}

/// The headers or the footers of a section. A missing one is blank. The sections that name
/// one part share it.
#[derive(Clone, Debug, Default)]
pub struct Stories {
    /// For most pages.
    pub default: Option<PartStory>,
    /// For the first page, when the section has a title page.
    pub first: Option<PartStory>,
    /// For even pages, when the settings ask for even and odd headers.
    pub even: Option<PartStory>,
}

/// A header or a footer: the blocks of its part, and the part's name, which names the story
/// among the stories of a pass ([`output::StoryKey::Part`]).
#[derive(Clone, Debug)]
pub struct PartStory {
    /// The name of its part, such as `word/header1.xml`.
    pub part: Rc<str>,
    /// Its blocks.
    pub blocks: Rc<[Block]>,
}

/// Which header and footer a page uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    First,
    Even,
    Default,
}

impl Stories {
    /// The header or footer of the pages of `kind`, or `None` when it is blank: missing, or
    /// a part without blocks.
    fn get(&self, kind: Kind) -> Option<&PartStory> {
        let story = match kind {
            Kind::First => &self.first,
            Kind::Even => &self.even,
            Kind::Default => &self.default,
        };
        story.as_ref().filter(|story| !story.blocks.is_empty())
    }
}

/// A paragraph's properties after the cascade, and its list label. Paragraphs whose cascade
/// gives equal properties share them ([`ResolvedReuse`]): a change copies them first
/// ([`Rc::make_mut`]).
struct Resolved {
    props: Rc<ParaProps>,
    run: Rc<RunProps>,
    label: Option<Box<Label>>,
    /// How far the label starts before the start of the first line: its width when it ends
    /// there, half of it when it is centered there.
    label_shift: Length,
    /// Whether the paragraph is a run-on lead or a run-on paragraph.
    run_on: paragraph::RunOn,
}

/// The properties that the cascade gave the last paragraph whose cascade another paragraph may
/// share, with the inputs that gave them: the paragraph's direct properties, the style of its
/// table cell and the line pitch of its section. A paragraph with the same inputs gets the
/// same properties, which it then shares.
struct ResolvedReuse {
    direct: Rc<ParaProps>,
    cell: Option<Rc<TableStyle>>,
    line_pitch: Option<Length>,
    props: Rc<ParaProps>,
    run: Rc<RunProps>,
}

impl ResolvedReuse {
    /// Whether a paragraph with the direct properties `direct`, in a cell of the style `cell`
    /// and a section of the line pitch `line_pitch`, gets this entry's properties.
    fn fits(
        &self,
        direct: &Rc<ParaProps>,
        cell: Option<&Rc<TableStyle>>,
        line_pitch: Option<Length>,
    ) -> bool {
        Rc::ptr_eq(&self.direct, direct)
            && match (&self.cell, cell) {
                (None, None) => true,
                (Some(kept), Some(cell)) => Rc::ptr_eq(kept, cell),
                _ => false,
            }
            && self.line_pitch == line_pitch
    }
}

/// The page number text of each bookmark, by its name.
pub type BookmarkPages = std::collections::HashMap<String, String>;

/// The number context of each bookmark's paragraph.
pub type BookmarkNumbers = std::collections::HashMap<String, NumberContext>;

/// A band that a `wrapTopAndBottom` floating drawing or `notBeside` frame keeps free of text,
/// with its vertical extent (`top` to `bottom`) and horizontal extent (`left` to `right`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Band {
    top: Length,
    bottom: Length,
    left: Length,
    right: Length,
}

/// The wrap box or band of a paragraph- or line-anchored drawing whose wrap reaches above its
/// anchor.
#[derive(Clone, Debug, PartialEq, Eq)]
enum UpwardShape {
    Band(Band),
    Square(floating::Square),
}

/// A paragraph- or line-anchored wrapped drawing whose wrap top reached above its anchor on an
/// earlier pass: its page, its floating-drawing ordinal, its pinned vertical position `y`, and
/// its wrap shape.
#[derive(Clone, Debug, PartialEq, Eq)]
struct UpwardWrap {
    page: usize,
    ordinal: usize,
    y: Length,
    wrap: UpwardShape,
}

/// Saved lengths of a [`PageWraps`] accumulator, for rewinding a trial pass.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct WrapCounts {
    bands: usize,
    squares: usize,
    upward: usize,
    legacy_candidates: usize,
    legacy_reflow_para: usize,
    legacy_para_seq: usize,
}

/// The wraps of floating drawings that are placed from a page or its margins, with the index
/// of the page that each one lies on, plus paragraph- or line-anchored wraps that reach above
/// their anchor.
#[derive(Clone, Debug, Default)]
pub struct PageWraps {
    bands: Vec<(usize, Band)>,
    squares: Vec<(usize, floating::Square)>,
    /// Paragraph- or line-anchored wrapped drawings whose wrap reaches above their anchor, or
    /// (in compatibility modes below 15) whose pass-1 placement is pinned by a later
    /// reflow-causing wrap on the same page.
    upward: Vec<UpwardWrap>,
    /// Non-upward wrapped paragraph- or line-anchored body drawings placed in the current pass
    /// in compatibility modes below 15, paired with their paragraph order. Cleared between passes.
    legacy_candidates: Vec<(usize, UpwardWrap)>,
    /// Pages and paragraph orders that triggered a page reflow in the current pass in
    /// compatibility modes below 15. Cleared between passes.
    legacy_reflow_para: Vec<(usize, usize)>,
    /// Monotonic paragraph order counter within the current pass. Cleared between passes.
    legacy_para_seq: usize,
    /// The pages that the anchor paragraphs of the drawings of the bands and the squares do
    /// not come before.
    held: HeldPages,
}

/// For each band and each square of the page wraps, in their order: the page that the anchor
/// paragraph of its drawing does not come before, or 0.
#[derive(Clone, Debug, Default)]
struct HeldPages {
    /// The pages of the bands.
    bands: Vec<usize>,
    /// The pages of the squares.
    squares: Vec<usize>,
}

impl PageWraps {
    /// The numbers of the bands, squares and upward wraps found so far, which a mark keeps: a
    /// pass only adds to them (`keep_wrap` and upward-wrap recording).
    fn counts(&self) -> WrapCounts {
        WrapCounts {
            bands: self.bands.len(),
            squares: self.squares.len(),
            upward: self.upward.len(),
            legacy_candidates: self.legacy_candidates.len(),
            legacy_reflow_para: self.legacy_reflow_para.len(),
            legacy_para_seq: self.legacy_para_seq,
        }
    }

    /// Takes back the bands, squares and upward wraps found after `counts`.
    fn take_back(&mut self, counts: WrapCounts) {
        self.bands.truncate(counts.bands);
        self.squares.truncate(counts.squares);
        self.upward.truncate(counts.upward);
        self.legacy_candidates.truncate(counts.legacy_candidates);
        self.legacy_reflow_para.truncate(counts.legacy_reflow_para);
        self.legacy_para_seq = counts.legacy_para_seq;
    }

    /// Allocates the next body paragraph order for tracking same-pass reflow pinning in
    /// compatibility modes below 15.
    fn next_legacy_para(&mut self) -> usize {
        self.legacy_para_seq += 1;
        self.legacy_para_seq
    }

    /// Notes that a reflow-causing wrap (a new page/margin early wrap or an upward wrap) was
    /// placed on `page` in paragraph `para_order` in compatibility mode below 15, promoting any
    /// earlier or same-paragraph wrapped body anchor on that page into `upward`.
    fn note_legacy_reflow(&mut self, page: usize, para_order: usize) {
        self.legacy_reflow_para.push((page, para_order));
        for (cand_para, entry) in &self.legacy_candidates {
            if entry.page == page
                && *cand_para <= para_order
                && !self.upward.iter().any(|u| u.ordinal == entry.ordinal)
            {
                self.upward.push(entry.clone());
            }
        }
    }

    /// Records a non-upward wrapped body anchor in compatibility mode below 15: pins it at once
    /// if the same paragraph already triggered a reflow on `entry.page`, or holds it for later
    /// reflows on that page.
    fn note_legacy_candidate(&mut self, para_order: usize, entry: UpwardWrap) {
        if self
            .legacy_reflow_para
            .iter()
            .any(|&(p, o)| p == entry.page && o >= para_order)
        {
            if !self.upward.iter().any(|u| u.ordinal == entry.ordinal) {
                self.upward.push(entry);
            }
        } else {
            self.legacy_candidates.push((para_order, entry));
        }
    }

    /// Whether no drawing placed from a page or its margins, or reaching above its anchor, has a
    /// wrap.
    pub fn is_empty(&self) -> bool {
        self.bands.is_empty() && self.squares.is_empty() && self.upward.is_empty()
    }

    /// The page after the last page that a band, a square, an upward wrap or a held anchor
    /// names; 0 when they name none. A layout that starts on this page or a later one meets
    /// none of them.
    pub(crate) fn end_page(&self) -> usize {
        let bands = self.bands.iter().map(|(page, _)| *page);
        let squares = self.squares.iter().map(|(page, _)| *page);
        let upward = self.upward.iter().map(|wrap| wrap.page);
        let held = self.held.bands.iter().chain(&self.held.squares).copied();
        bands
            .chain(squares)
            .chain(upward)
            .chain(held)
            .max()
            .map_or(0, |last| last + 1)
    }

    /// The wraps for the pass after one that started its pages with these wraps and found
    /// `found`, or `None` when it found every drawing on the page whose text its wrap moved.
    /// The next pass takes the pages that this one found, and a drawing that came to a later
    /// page than its wrap's page holds its anchor paragraph on that page or after it.
    #[must_use]
    pub fn after(&self, found: &Self) -> Option<Self> {
        let given: Vec<usize> = self.pages().collect();
        let pages: Vec<usize> = found.pages().collect();
        let same_drawings =
            self.bands.len() == found.bands.len() && self.squares.len() == found.squares.len();
        let early_moved = same_drawings && given != pages;
        let upward_moved = self.upward != found.upward;
        if !early_moved && !upward_moved {
            return None;
        }
        let mut next = found.clone();
        next.legacy_candidates.clear();
        next.legacy_reflow_para.clear();
        next.legacy_para_seq = 0;
        if early_moved {
            let (bands, squares) = pages.split_at(self.bands.len());
            let (given_bands, given_squares) = given.split_at(self.bands.len());
            next.held = HeldPages {
                bands: holds(&self.held.bands, given_bands, bands),
                squares: holds(&self.held.squares, given_squares, squares),
            };
        } else {
            next.held = self.held.clone();
        }
        Some(next)
    }

    /// The page of each band and then of each square.
    fn pages(&self) -> impl Iterator<Item = usize> + '_ {
        let bands = self.bands.iter().map(|(page, _)| *page);
        bands.chain(self.squares.iter().map(|(page, _)| *page))
    }
}

/// The pages that the anchors of drawings are held on: for each drawing the page `found` where
/// it lies after its wrap's page `given`, or else the page that `held` it on before.
fn holds(held: &[usize], given: &[usize], found: &[usize]) -> Vec<usize> {
    let before = |at: usize| held.get(at).copied().unwrap_or(0);
    given
        .iter()
        .zip(found)
        .enumerate()
        .map(|(at, (given, found))| {
            if found > given {
                before(at).max(*found)
            } else {
                before(at)
            }
        })
        .collect()
}

/// The story that a placed line belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LineStory {
    /// The main text of the document.
    Body,
    /// A page's header.
    Header,
    /// A page's footer.
    Footer,
    /// A footnote at the bottom of a page.
    Footnote,
    /// The text of a text box or a shape.
    TextBox,
}

/// The part of its story that a placed line belongs to, for the text map, which reads each part
/// as a story of its own (**Story part**). The layout does not read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StoryPart {
    /// The story's own text.
    #[default]
    Own,
    /// The endnotes, which flow in the body after its text.
    Endnotes,
    /// The content of a frame of the body, by the number of its layout in the pass.
    Frame(u32),
    /// The text of one text box or shape, by the number of its layout in the pass.
    TextBox(u32),
}

/// Where in its story a placed line lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LineArea {
    /// Outside tables.
    OutsideTables,
    /// In a table cell. A row moves its cells' lines with their items.
    TableCell,
}

impl LineArea {
    /// The area of a line that the page breaks (`paginate`), outside tables, or else in a
    /// table cell.
    pub(crate) const fn of(paginate: bool) -> Self {
        if paginate {
            Self::OutsideTables
        } else {
            Self::TableCell
        }
    }
}

/// Which places and parts of a line the page rounds to the device's dots to put its baseline
/// (**Baseline form**). The parts that round are lengths of the line's box: its height, the
/// paragraph's own space before that it holds, its ascent and its descent, and the parts above
/// and below its baseline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BaselineForm {
    /// Single spacing whose box's height rounds up: the exact bottom rounds, and the baseline
    /// sits the rounded descent above it.
    SingleBottom,
    /// Single spacing whose box's height rounds down: the box's top rounds, and the baseline
    /// sits below it where the device's quirk `SingleBaseline` puts it in the rounded height.
    SingleTop,
    /// A line whose at-least minimum sets its height and whose box rounds down: the box's top
    /// and its height round, and the baseline sits the rounded part below the baseline above
    /// that bottom.
    AtLeastBox,
    /// A line of exact spacing whose box rounds down, under the quirk `ExactBaseline::BoxForms`:
    /// the box's top rounds, and the baseline sits below it as in the rounded-down box of a
    /// single line.
    ExactBox,
    /// A line of exact spacing, or one whose at-least minimum sets its height: the exact bottom
    /// rounds, and the baseline sits the rounded part below the baseline above it.
    Bottom,
    /// A line of exact spacing that ends its paragraph outside table cells, with the space
    /// after following it, under `ExactSpacedBottom::PartsRounded`: the exact top and the
    /// exact height round each on their own, and the baseline sits the rounded part below the
    /// baseline above their sum.
    SpacedBottom,
    /// A box that holds its paragraph's spaces where the descent goes above the extra spacing,
    /// or that holds the space after of a line whose at-least minimum sets its height: the
    /// box's top rounds, and the baseline sits the larger of the rounded part above it and the
    /// rounded descent part below that top.
    HeldSpaces,
    /// Multiple spacing below the paragraph's own space before: the box's top, the space before
    /// and the baseline's offset each round.
    SpaceAndAscent,
    /// A baseline whole dots below the top: the top rounds.
    WholeDotsBelowTop,
    /// A single line in the steps of a line grid under `GridSingleLine::PartsRounded`: the top
    /// rounds, a half up the page, and the baseline lies whole dots below it.
    GridSteps,
    /// A centered line of multiple spacing whose middle rounds
    /// (`CenteredMultiple::MiddleRounded`): the box's top, the space before and the line's
    /// ascent less the middle of its face's win line, or the box's height, the part below its
    /// single line and half the win line, each round, and the baseline lies half the face's
    /// pixel line below that middle.
    CenteredMiddle,
    /// A line below single spacing under `LowMultipleBaseline::HeightFraction`: the top rounds,
    /// and the baseline less half the part of a dot of the line's height rounds below it, where
    /// that part is less than half a dot; otherwise the exact bottom rounds, and the part below
    /// the baseline rounds above it.
    HeightFraction,
    /// The exact baseline rounds once.
    Baseline,
}

/// Whether the block `next` is a table that goes on the floating table `table` as more rows
/// of it: Word joins floating tables with the same properties and grid that follow each
/// other directly.
fn goes_on(table: &Table, next: Option<&Block>) -> bool {
    let floats = table.props.placement.is_some();
    matches!(next, Some(Block::Table(next)) if floats && next.props.lays_out_as(&table.props) && next.grid == table.grid)
}

/// The blocks of a story after a point, as the chunks of [`Layout::blocks`]: runs of
/// paragraphs, and tables, each a chunk of its own. A chain of kept paragraphs or table rows
/// looks into them.
#[derive(Clone, Copy, Default)]
pub(super) struct Rest<'b>(&'b [&'b [Block]]);

impl<'b> Rest<'b> {
    /// Whether no block comes after the point: the point is the end of the story.
    pub(super) const fn is_end(self) -> bool {
        self.0.is_empty()
    }

    /// The table that comes first, and the blocks after it.
    pub(super) fn table(self) -> Option<(&'b Table, Self)> {
        let (first, rest) = self.0.split_first()?;
        match first.first() {
            Some(Block::Table(table)) => Some((table, Self(rest))),
            _ => None,
        }
    }

    /// The paragraphs that come first, none when a table comes first, and the blocks after
    /// them.
    pub(super) fn paragraphs(self) -> (Vec<&'b crate::body::Paragraph>, Self) {
        let paragraph = |block: &'b Block| match block {
            Block::Paragraph(paragraph) => Some(paragraph),
            Block::Table(_) => None,
        };
        match self.0.split_first() {
            Some((first, rest)) if self.table().is_none() => {
                (first.iter().filter_map(paragraph).collect(), Self(rest))
            }
            _ => (Vec::new(), self),
        }
    }
}

/// The parts of the left edge of an upright table cell's text, from which its lines count
/// their start: the x of the table's leftmost grid line, the x of the grid line on the cell's
/// left, and the part of the text edge that lies inside the cell's edge, its left margin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellEdgeParts {
    /// The x of the table's leftmost grid line.
    pub table: Length,
    /// The x of the grid line on the cell's left.
    pub grid: Length,
    /// The part of the text edge inside the cell's edge: the cell's left margin.
    pub inner: Length,
    /// The outer edge of a centered table that a target keeps in fixed-point points
    /// (`CenteredTablePlace::FixedPointHalf`), from which the text edge then counts its parts.
    pub outer: Option<crate::grid::FixedPlace>,
}

/// How a centered or a right-aligned line that starts on a dot found its start: the dot of its
/// start at its indent, the dot where its written text ends from there, the dot of its space's
/// right edge, and the space's exact place, its indent past the column's left edge and its
/// width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlignedParts {
    /// The dot of the line's start at its indent.
    pub start: Length,
    /// The dot where its written text ends when it is drawn from `start`.
    pub end: Length,
    /// The dot of its space's right edge.
    pub edge: Length,
    /// The space's indent past the column's left edge.
    pub indent: Length,
    /// The space's width.
    pub width: Length,
}

/// The table cell that a placed line lies in, each number from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellPlace {
    /// The table, in the order in which the layout of its story starts its tables, nested
    /// tables too. A header or a footer counts its tables on each page anew.
    pub table: usize,
    /// The row of the table.
    pub row: usize,
    /// The first grid column that the cell covers.
    pub column: usize,
}

/// The box on its page of the table cell that a line lies in (**Cell frame**): the grid lines
/// on the cell's left and right, and the top of its row and the bottom of its last row there. A
/// cell that starts a merged region spans the region's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CellFrame {
    /// The x of the grid line on the cell's left.
    pub left: Length,
    /// The x of the grid line on the cell's right.
    pub right: Length,
    /// The top of its first row, where that row's top border starts.
    pub top: Length,
    /// The bottom of its last row, where the next row starts.
    pub bottom: Length,
    /// The number of rows that it spans: 1, or the rows of a merged region.
    pub rows: usize,
    /// The part of the height of its last row that the row's height rule (`w:trHeight`) leaves
    /// out: for a row of an exact height, the cell margin that comes on top of that height; for
    /// any other row, its top border and its largest pair of top and bottom cell margins, which
    /// come on top of a least height. A row of one row's frame whose rule sets the height `h`
    /// ends `h` below `top + outside_rule`, unless its content takes more room.
    pub outside_rule: Length,
}

impl CellFrame {
    /// The frame between the grid lines `sides`, from `top` down to `bottom`, over `rows` rows,
    /// whose last row's height rule leaves `outside_rule` out of its height. The grid lines go
    /// from left to right whatever their order in `sides`.
    #[must_use]
    pub fn new(
        sides: (Length, Length),
        (top, bottom): (Length, Length),
        rows: usize,
        outside_rule: Length,
    ) -> Self {
        Self {
            left: sides.0.min(sides.1),
            right: sides.0.max(sides.1),
            top,
            bottom,
            rows,
            outside_rule,
        }
    }

    /// Moves the frame `dx` right and `dy` down.
    fn move_by(&mut self, dx: Length, dy: Length) {
        self.left += dx;
        self.right += dx;
        self.top += dy;
        self.bottom += dy;
    }
}

/// Whether the next paragraph in a table cell sits at the true top of the cell or immediately
/// after a nested table (where `previous` is also `None`).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CellStart {
    #[default]
    Top,
    AfterTable,
}

impl CellStart {
    const fn after_table(in_cell: bool) -> Self {
        if in_cell { Self::AfterTable } else { Self::Top }
    }
}

/// The widths of the grid columns that the layout gave one table of the body, nested tables
/// too, for a tool that compares them with the grid that the file saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableColumns {
    /// The table's number, as [`CellPlace::table`] counts it.
    pub table: usize,
    /// The widths of its grid columns, from its leading edge.
    pub widths: Vec<Length>,
}

/// Where the items of a placed line lie among the items of its page while the layout runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstItem {
    /// Its first item has this index among the items of its page.
    At(usize),
    /// A carried line: its items join the page later as a whole. It is a line that a row that
    /// splits carries to the next column or page, or a line of a footnote or a text box. No
    /// move of the page's items applies to it.
    Carried,
}

impl FirstItem {
    /// The index of the first item, or `None` for a carried line.
    #[must_use]
    pub const fn index(self) -> Option<usize> {
        match self {
            Self::At(index) => Some(index),
            Self::Carried => None,
        }
    }
}

/// What a line records of a glyph that it draws: not a space, which it places but draws
/// nothing for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawnGlyph {
    /// The length that the run's character spacing adds to the glyph's advance.
    pub spacing: Length,
    /// The unrounded place from which the device's steps place the glyph, on the page.
    pub x: Length,
    /// The place on the page that the line's steps give the glyph, before the PDF writer
    /// moves it with its text object to that object's written start.
    pub place: Length,
    /// The spaces, stretched or not, that the line places between the drawn glyph before and
    /// this one.
    pub spaces: u32,
    /// Where the device's steps started again since the drawn glyph before.
    pub started: StepsStart,
    /// What the edge check of the device's steps found at the glyph, when the steps placed it
    /// from the glyph before (`EdgeSteps::take_checked`). The steps of right-to-left text run
    /// in reading order, from the right, and their check counts edges and moves in that order.
    pub checked: Option<crate::grid::EdgeCheck>,
    /// Why the PDF writer started its first text object since the drawn glyph before, at a
    /// space before this glyph or at the glyph, if it started one. Only the tests read it.
    pub object_start: Option<crate::grid::ObjectStart>,
    /// The place that the device's steps rounded to the glyph's dot, when they started again at
    /// the glyph (`EdgeSteps::take_start_place`): its exact place, or for a glyph that starts a
    /// segment the place that the segment rule counts. Only the tests read it.
    pub start_place: Option<Length>,
}

/// Where the device's steps started again between the drawn glyph before and a drawn glyph, as
/// they do at a line's start, after a tab or a gap, and at the end of a segment
/// (`EdgeSteps::started`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepsStart {
    /// They did not, or the target keeps the PDF writer's steps.
    #[default]
    Stepped,
    /// At the drawn glyph.
    Glyph,
    /// At one of the spaces before it: the n-th, from 1 for the first after the drawn glyph
    /// before.
    Space(u32),
}

/// A line of the body, a header, a footer, a footnote or a text box that the layout placed,
/// outside tables or in a table cell, with the exact values before the page rounds its
/// baseline. Every line keeps one, which table rows move with its items. The records that only
/// some lines have are boxed, so that a layout of many lines stays small.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedLine {
    /// The paragraph whose line it is, which a text block finds its pages by.
    pub paragraph: ParagraphId,
    /// The index of its page.
    pub page: usize,
    /// The story that it belongs to.
    pub story: LineStory,
    /// The part of its story that it belongs to.
    pub part: StoryPart,
    /// Whether it lies outside tables or in a table cell.
    pub area: LineArea,
    /// The table cell that it lies in, when it lies in one.
    pub cell: Option<CellPlace>,
    /// Where its items lie among the items of its page, while the layout runs.
    pub item: FirstItem,
    /// Its exact top on the page.
    pub top: Length,
    /// What its exact top lies past `top`, in 1/512 of a half-EMU: the height rest that the
    /// layout's cursor carried there, and the twips rest where the cursor keeps one there. A
    /// table cell that moves its lines for its vertical alignment keeps the rests of their place
    /// before the move.
    pub top_rests: (i64, Option<i64>),
    /// The height that the next line starts below its top.
    pub height: Length,
    /// What its exact height lies past `height`, in 1/512 of a half-EMU, and its twips rest
    /// where its height is a length of whole twips or of whole 1/4096 pt.
    pub height_rests: (i64, Option<i64>),
    /// The offset of its baseline from its top.
    pub baseline: Length,
    /// The exact offset of its baseline from its top, before the page rounds its places and
    /// parts to the device's dots.
    pub unrounded_baseline: Length,
    /// Which places and parts of the line the page rounded to put its baseline on the device's
    /// dots.
    pub baseline_form: BaselineForm,
    /// How far its text goes above the baseline.
    pub ascent: Length,
    /// How far its text goes below the baseline.
    pub descent: Length,
    /// The line spacing of its paragraph.
    pub spacing: crate::props::LineSpacing,
    /// The index of the line in its paragraph, 0 for the first.
    pub index: usize,
    /// Whether it is the last line of its paragraph.
    pub last: bool,
    /// The space after its paragraph below it: on a last line, the space after that the next
    /// paragraph does not remove, and zero on the other lines.
    pub after: Length,
    /// The paragraph's own space before above it, on a first line that keeps it.
    pub before: Length,
    /// The decision that kept its last word on it.
    pub kept: Option<Box<crate::lines::Fit>>,
    /// For a line that ends before a word that does not fit, the decision that moved the word
    /// to the next line.
    pub wrapped: Option<Box<crate::lines::Fit>>,
    /// Whether its paragraph is justified.
    pub justified: bool,
    /// How the line itself is aligned, after the last line of a justified paragraph and
    /// right-to-left text change its paragraph's alignment.
    pub alignment: crate::props::Alignment,
    /// What lies before each glyph that the line draws, in the order of drawing.
    pub steps: Vec<crate::lines::Step>,
    /// What the line records of each glyph that it draws, in the order of drawing.
    pub drawn: Vec<DrawnGlyph>,
    /// How much each space that stretches gains on the line, below 0 when the spaces shrink.
    pub spread: Length,
    /// The free space that the line spreads over its stretched spaces, before each space's
    /// share of it goes toward zero to a whole half-EMU ([`Self::spread`]); 0 when its spaces
    /// neither stretch nor shrink.
    pub free_space: Length,
    /// What rounding to whole half-EMUs took from the advances of the line's glyphs from its
    /// last tab to its last visible piece, in thousandths of a half-EMU to the nearest one: the
    /// part of the free space that the rounded advances leave out. 0 when its spaces neither
    /// stretch nor shrink.
    pub free_rounding_thousandths: i64,
    /// The dot of the edge that the line counts its start from: its column's left edge on the
    /// nearest dot, or the wrap edge of a drawing on its left.
    pub edge: Length,
    /// The exact left edge of the line's column before it goes to a dot: the left edge of the
    /// page's column, or for a line of a table cell the left edge of the cell's text, its left
    /// margin and the table's place past the column included.
    pub column_left: Length,
    /// The left edge of the page's column that holds the line's column.
    pub column_origin: Length,
    /// For a line of an upright table cell, the parts of the cell's text edge.
    pub cell_edge: Option<Box<CellEdgeParts>>,
    /// For a line of an upright table cell, the cell's frame on the page, once the row that
    /// ends the cell stands there whole. A cell of a row that splits between pages, and a
    /// merged region whose content goes on to the next page, give their lines none.
    pub cell_frame: Option<Box<CellFrame>>,
    /// For a centered or a right-aligned line that starts on a dot, how it found its start.
    pub aligned: Option<Box<AlignedParts>>,
    /// When its page prints with the markup area, the scale of that print as a fraction, its
    /// numerator and its denominator. Its top, baseline and height and the places of its text
    /// across are then those of the printed page, and its other lengths, such as its ascent,
    /// its descent and its edges, those of the layout.
    pub markup_scale: Option<(i64, i64)>,
    /// The text that it shows, with the edges of its clusters on the page.
    pub text: LineText,
}

impl PlacedLine {
    /// Moves the line `dy` down the page: its top and its cell's frame, or for a turned line
    /// the place of its frame on the page, whose own places stay.
    pub(crate) fn move_down(&mut self, dy: Length) {
        match &mut self.text.turn {
            Some(turn) => turn.to.1 += dy,
            None => self.top += dy,
        }
        if let Some(frame) = &mut self.cell_frame {
            frame.move_by(Length::ZERO, dy);
        }
    }

    /// Moves the line `dx` right across the page: its column edges and clusters, or for a turned
    /// line the place of its frame on the page.
    pub(crate) fn move_right(&mut self, dx: Length) {
        if dx == Length::ZERO {
            return;
        }
        self.edge += dx;
        self.column_left += dx;
        self.column_origin += dx;
        if let Some(frame) = &mut self.cell_frame {
            frame.move_by(dx, Length::ZERO);
        }
        if let Some(turn) = &mut self.text.turn {
            turn.to.0 += dx;
        } else {
            self.text.left += dx;
            self.text.column = (self.text.column.0 + dx, self.text.column.1 + dx);
            for cluster in &mut self.text.clusters {
                cluster.left += dx;
                cluster.right += dx;
            }
        }
    }

    /// Whether the line lies upright on the page, and not in a frame that turned onto it.
    pub(crate) const fn upright(&self) -> bool {
        self.text.turn.is_none()
    }
}

/// The last widths of each table number of `starts`, in the order of the numbers.
fn last_columns(starts: Vec<TableColumns>) -> Vec<TableColumns> {
    let mut last = std::collections::BTreeMap::new();
    for columns in starts {
        last.insert(columns.table, columns);
    }
    last.into_values().collect()
}

/// What a layout pass gives: the pages, and what a later pass needs from them.
pub struct Pass {
    /// The pages.
    pub list: DisplayList,
    /// The formatted page number text of each page in order, respecting section restarts,
    /// number formats, and chapter prefixes.
    pub page_numbers: Vec<String>,
    /// The wraps of the drawings placed from a page or its margins.
    pub wraps: PageWraps,
    /// The page number text of the bookmarks.
    pub bookmarks: BookmarkPages,
    /// The paragraph numbers of the bookmarks.
    pub bookmark_numbers: BookmarkNumbers,
    /// The styled text of the pages.
    pub styles: HeaderStyles,
    /// The place of each footnote on its page.
    pub note_places: NotePlaces,
    /// The drawings placed down from their paragraph whose anchor stood on a later page than
    /// the paragraph's first line.
    pub later_anchors: LaterAnchors,
    /// The height of the footnotes of each page.
    pub note_heights: NoteHeights,
    /// Whether a floating drawing of the body that counts from the body's area took other
    /// footnotes than its page holds, so that a next pass places it with those of this pass.
    pub notes_missed: bool,
    /// The lines outside tables, in the order of placing.
    pub lines: Vec<PlacedLine>,
    /// The widths of the grid columns of the body's tables, the last that the pass gave each.
    pub tables: Vec<TableColumns>,
    /// The warnings of the pass and of its stories.
    pub warnings: crate::Warnings,
    /// The fonts that the pass and its stories drew in another way than the runs ask.
    pub font_notes: crate::text::FontNotes,
}

/// How a line that holds nothing meets the floating drawings of its story.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmptyLines {
    /// It goes below or beside them, as other lines do.
    Wrap,
    /// It stays where it is, as in a header of more than one paragraph.
    Stay,
}

/// The kind of a story that a layout fills on the body's pages. It decides how the story's
/// lines meet the drawings, which way they round, whether frames apply in it and how its line
/// records are named. The kinds whose warnings count once hold the name of their story
/// ([`Self::key`]). The body is no story.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StoryKind {
    /// A page's header.
    Header {
        /// The name of its part.
        part: Rc<str>,
    },
    /// A page's footer.
    Footer {
        /// The name of its part.
        part: Rc<str>,
    },
    /// A footnote.
    Footnote {
        /// Its ID in the footnotes part.
        id: NoteId,
    },
    /// A separator of the footnotes: above a page's footnotes, or above the part of a
    /// footnote that goes on.
    NoteSeparator(notes::Separator),
    /// The continuation notice at the foot of a footnote area that continues onto the next page.
    FootnoteContinuationNotice,
    /// The endnotes' continuation separator, at the top of a page that the endnotes go on to.
    EndnoteContinuation,
    /// The continuation notice at the foot of an endnote page that continues onto the next page.
    EndnoteContinuationNotice,
    /// The content of a frame.
    Frame {
        /// The frame's box on the page, outside which its inline pictures show nothing on a
        /// target that cuts them; `None` while the frame is measured.
        inside: Option<f_office_units::Edges<Length>>,
        /// The box of the frame's last paragraph, which reaches down to the frame's bottom
        /// ([`decisions::frame_last_box_bottom`]); `None` while the frame is measured and where
        /// the box ends below the paragraph's last line.
        last_box: Option<LastBox>,
    },
    /// The text of a text box or a shape.
    TextBox {
        /// The color of its text whose own color is automatic or missing, from the shape's
        /// style, `None` when the style gives none.
        text_color: Option<[u8; 3]>,
        /// The turn that takes the frame of a text box whose body turns its text onto the
        /// page, whose lines are then a turned frame's, with how its glyphs lie there, or
        /// `None` for upright text.
        turn: Option<(f_office_paint::Turn, TurnedGlyphs)>,
        /// Which rules its lines take.
        box_text: crate::floating::BoxText,
        /// The box's text area on the page, inside its insets and its line, outside which its
        /// inline pictures show nothing on a target that cuts them; `None` while the text is
        /// measured, for the text of a SmartArt graphic's shape, and for text turned onto the
        /// page.
        inside: Option<f_office_units::Edges<Length>>,
        /// Whether this text box belongs to a DrawingML group shape (`wpg:wgp`).
        in_group: bool,
        /// Whether this text box does not wrap (`wrap="none"` / `mso-wrap-style:none`), keeping
        /// an overflowing word at line start whole instead of splitting it character by character.
        fits_width: bool,
        /// The box of the text box's last paragraph, which reaches down to the bottom of the
        /// text area, moved down with the text by the text anchor
        /// ([`decisions::text_box_last_box_bottom`]); `None` while the text is measured and where
        /// the box ends below the paragraph's last line.
        last_box: Option<LastBox>,
    },
    /// The text of a comment balloon.
    Balloon,
}

/// The box of the last paragraph of a frame or a text box: its bottom line, its side lines and
/// its fill reach down to a bottom when the story's paragraphs end above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LastBox {
    /// The story's last paragraph.
    paragraph: ParagraphId,
    /// The bottom that its box reaches down to.
    reach: Length,
    /// What holds the story.
    holder: LastBoxHolder,
}

/// What holds a story whose last box reaches down to a bottom ([`LastBox`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LastBoxHolder {
    /// A frame.
    Frame,
    /// A text box with upright text.
    TextBox,
    /// A text box whose body turns its text: the target cuts the story at the top and the bottom
    /// of the text area in the turned frame.
    TurnedTextBox {
        /// The top of the text area.
        top: Length,
        /// The bottom of the text area.
        bottom: Length,
    },
}

impl StoryKind {
    /// Which way a position of a line halfway between two device dots rounds: up the page in
    /// a header, and in a footer down the page except a line's bottom, which the device's quirk
    /// `FooterHalves` decides.
    const fn ties(&self) -> line::height::Ties {
        match self {
            Self::Header { .. } => line::height::Ties::TowardTop,
            Self::Footer { .. } => line::height::Ties::Footer,
            _ => line::height::Ties::AwayFromTop,
        }
    }

    /// The name of the story among the stories of a pass, for the kinds whose warnings count
    /// as those of one layout of the story, whatever the number of its layouts
    /// ([`output::PassOutput::join_story_warnings`]): a header or a footer, which the layout
    /// lays out on each page that shows it and to measure it, by its part; a footnote, laid
    /// out to measure it, to find its breaks and to place it, whole or in parts, by its ID; and
    /// a separator, laid out on each page with footnotes, whose height each line that brings a
    /// page's first footnotes asks, by its kind. `None` for the endnotes' continuation
    /// separator, laid out once on each page that it starts, a frame, a text box and a
    /// balloon, whose layouts each add their warnings.
    fn key(&self) -> Option<output::StoryKey> {
        match self {
            Self::Header { part, .. } | Self::Footer { part } => {
                Some(output::StoryKey::Part(Rc::clone(part)))
            }
            Self::Footnote { id } => Some(output::StoryKey::Footnote(*id)),
            Self::NoteSeparator(separator) => Some(output::StoryKey::Separator(*separator)),
            Self::FootnoteContinuationNotice
            | Self::EndnoteContinuation
            | Self::EndnoteContinuationNotice
            | Self::Frame { .. }
            | Self::TextBox { .. }
            | Self::Balloon => None,
        }
    }

    /// The part of its story that a layout of the story gives the lines that it places: a
    /// frame and a text box are each a part of their own, numbered by what `number` gives;
    /// `None` for the kinds whose lines keep their own part.
    fn part(&self, number: impl FnOnce() -> u32) -> Option<StoryPart> {
        match self {
            Self::Frame { .. } => Some(StoryPart::Frame(number())),
            Self::TextBox { .. } => Some(StoryPart::TextBox(number())),
            _ => None,
        }
    }

    /// The box of the last paragraph of a frame or a text box that reaches down to a bottom.
    const fn last_box(&self) -> Option<LastBox> {
        match self {
            Self::Frame { last_box, .. } | Self::TextBox { last_box, .. } => *last_box,
            _ => None,
        }
    }

    /// Whether the story ends below the space after of its last paragraph: a frame is as tall
    /// as its lines and that space.
    const fn ends_below_space_after(&self) -> bool {
        matches!(self, Self::Frame { .. })
    }

    /// Whether frames apply in the story: not inside a frame or a text box.
    const fn holds_frames(&self) -> bool {
        !matches!(self, Self::Frame { .. } | Self::TextBox { .. })
    }

    /// The story of the records of the story's lines, for the kinds whose lines are recorded.
    /// The lines of a frame are recorded as lines of the body; a header, a footer
    /// or a footnote that holds the frame takes them as its own lines.
    const fn line_story(&self) -> Option<LineStory> {
        match self {
            Self::Header { .. } => Some(LineStory::Header),
            Self::Footer { .. } => Some(LineStory::Footer),
            Self::Footnote { .. } | Self::FootnoteContinuationNotice => Some(LineStory::Footnote),
            Self::TextBox { .. } => Some(LineStory::TextBox),
            Self::Frame { .. } | Self::EndnoteContinuationNotice => Some(LineStory::Body),
            Self::NoteSeparator(_) | Self::EndnoteContinuation | Self::Balloon => None,
        }
    }
}

/// The numbers that the fields of a story show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StoryNumbers {
    /// The page number, which `PAGE` shows.
    page: i64,
    /// The page count, which `NUMPAGES` shows.
    pages: i64,
    /// For a header or footer story (and any text box or frame laid out inside it), the page
    /// number of the first page in the current section that uses that header or footer slot.
    /// Unbroken text boxes fit their width once on that page and reuse it on later pages of the
    /// section; `Some` also marks that the story belongs to a header or footer.
    fit_page: Option<i64>,
    /// The label of the footnote that the story belongs to, which a footnote mark shows.
    note: Option<NoteLabel>,
}

impl StoryNumbers {
    /// Page 1 of 1 and no footnote: the numbers of a story laid out apart from the page
    /// count, such as a footnote's separator, a balloon, or a header measured for its height.
    const PAGE_ONE: Self = Self::on_page(1, 1);

    /// Page `page` of `pages`, and no footnote.
    const fn on_page(page: i64, pages: i64) -> Self {
        Self {
            page,
            pages,
            fit_page: None,
            note: None,
        }
    }

    /// Marks these numbers as belonging to a header or footer whose section slot first appeared
    /// on page `fit_page`.
    const fn with_fit_page(self, fit_page: i64) -> Self {
        Self {
            fit_page: Some(fit_page),
            ..self
        }
    }

    /// The numbers of the footnote whose mark shows `label`, on page 1 of 1.
    const fn of_note(label: NoteLabel) -> Self {
        Self {
            note: Some(label),
            ..Self::PAGE_ONE
        }
    }
}

/// A story that a layout fills: its kind and the numbers that its fields show.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Story {
    kind: StoryKind,
    numbers: StoryNumbers,
}

/// The twips rest of the cursor: the part of a half-EMU, in 1/512 of one, by which the lengths
/// of whole twips from the body's top on the page down to the place `at`, each in the target's
/// unit (`TwipLengthUnit`), lie past their exact sum (`line::height::twips_rest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TwipsRest {
    at: Length,
    rest: i64,
}

/// Where the body starts on the pages of one kind, and the twips rest that the cursor takes
/// there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyTop {
    /// At the top margin, a length of whole twips from the page's top, which starts the
    /// cursor's twips rest.
    Margin(Length),
    /// Below a header that reaches past the top margin, with the twips rest at the header's end
    /// and below the space after its last paragraph, where the target carries the header's rest
    /// into the body (`HeaderTwips::FromDistance`) and it is known there; otherwise none.
    BelowHeader(Length, Option<i64>),
}

impl BodyTop {
    /// The body's top on the page.
    const fn at(self) -> Length {
        match self {
            Self::Margin(at) | Self::BelowHeader(at, _) => at,
        }
    }
}

/// The rests of a table cell laid out in a row: the twips rest at its bottom where it is known
/// (`end`), the twips rest at its text top (`top`) and the height rest there (`top_height`),
/// and, where its content sets its bottom, the height rest there (`end_height`) and the sum of
/// the height rest and the twips rest there (`bottom`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CellRests {
    end: Option<TwipsRest>,
    top: Option<i64>,
    top_height: i64,
    end_height: Option<i64>,
    bottom: Option<i64>,
}

/// The rests of a place of a table row that the rows carry, `at`: its twips rest (`twips`)
/// and its height rest (`height`). At a row's end, the height rest is that of the cell whose
/// content sets the end, and 0 where the row's height rule sets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RowRests {
    at: Length,
    twips: i64,
    height: i64,
}

/// The rests that the text top of a table cell takes where the cell moves down for its
/// vertical alignment: the twips rest that it had there before the move (`twips`), and the
/// height rest of the move (`rest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MovedTop {
    twips: Option<i64>,
    rest: i64,
}

/// The twips rests of the table row being laid out, each with the place that it belongs to:
/// the text top of its cells below its top border, the rests of the cell laid out last
/// (`cell`), and the row's end, with their height rests; the rests that the cell being laid out takes at a text top
/// that its vertical alignment moved (`moved`); and whether the cell being laid out carries
/// its text top's rest from its row (`carried`), where a cell that starts its rest anew leaves
/// it `false`.
#[derive(Clone, Copy, Default)]
struct TableTwips {
    row: Option<RowRests>,
    cell: CellRests,
    row_end: Option<RowRests>,
    moved: Option<MovedTop>,
    carried: bool,
}

impl Layout<'_> {
    /// Moves the cursor to the place `y`, where a new exact sum of line heights starts: its
    /// height rest is 0, and it has no twips rest.
    fn move_to(&mut self, y: Length) {
        self.y = y;
        self.y_rest = 0;
        self.y_twips = None;
    }

    /// How a line that holds nothing meets the floating drawings: in a header before mode 15
    /// (`!self.uses_modern_floating_layout()`) outside table cells, it stays where it is; in mode
    /// 15+, inside table cells, and outside headers it wraps as other lines.
    fn empty_lines(&self) -> EmptyLines {
        if !self.uses_modern_floating_layout()
            && self.column.cell.is_none()
            && self
                .story
                .as_ref()
                .is_some_and(|story| matches!(story.kind, StoryKind::Header { .. }))
        {
            EmptyLines::Stay
        } else {
            EmptyLines::Wrap
        }
    }

    /// Which way a position of a line halfway between two device dots rounds: down the frame of
    /// a turned cell whose lines lie on the page's dots, else as
    /// the story's kind says ([`StoryKind::ties`]), and down the page in the body, with the
    /// rule of a single line's top of a table cell there whose text top starts its twips rest
    /// anew.
    fn ties(&self) -> line::height::Ties {
        if matches!(self.column.within, Within::TurnedFrame(true, ..)) {
            return line::height::Ties::TurnedFrame;
        }
        let ties = self
            .story
            .as_ref()
            .map_or(line::height::Ties::AwayFromTop, |story| story.kind.ties());
        if ties == line::height::Ties::AwayFromTop
            && self.column.cell.is_some()
            && !self.table_twips.carried
        {
            return line::height::Ties::Cell;
        }
        ties
    }

    /// Where the box of a line whose top is `top`, with `space` above it in its box, lies on
    /// its page: at the body's top on the page, which a line of the body or of a table row at
    /// the page's top reaches, or lower. A line of another story is never there.
    fn box_top(&self, (top, space): (Length, line::height::SpaceBefore)) -> line::height::BoxTop {
        if self.story.is_none() && top - space.length() == self.page_top(self.output.pages.len()) {
            line::height::BoxTop::PageTop
        } else {
            line::height::BoxTop::Lower
        }
    }

    /// Whether frames apply in this layout: in the body, and in a story whose kind holds them
    /// ([`StoryKind::holds_frames`]).
    fn holds_frames(&self) -> bool {
        self.story
            .as_ref()
            .is_none_or(|story| story.kind.holds_frames())
    }

    /// The page number and the page count that the fields of a story show; `None` in the
    /// body, which counts its own pages.
    fn story_pages(&self) -> Option<(i64, i64)> {
        self.story
            .as_ref()
            .map(|story| (story.numbers.page, story.numbers.pages))
    }

    /// The label of the footnote that this layout fills, if it fills one.
    fn footnote_label(&self) -> Option<NoteLabel> {
        self.story.as_ref().and_then(|story| story.numbers.note)
    }

    /// The page number and the page count of this layout, which a story inside it, such as a
    /// frame or a text box, shows: those of this story, or in the body the page's number as
    /// both the number and the count. They hold no footnote number.
    fn inner_numbers(&self) -> StoryNumbers {
        let (page, pages) = self.story_pages().unwrap_or_else(|| {
            let number = self.page_number(self.output.pages.len());
            (number, number)
        });
        StoryNumbers {
            fit_page: self.story.as_ref().and_then(|s| s.numbers.fit_page),
            ..StoryNumbers::on_page(page, pages)
        }
    }

    /// Warns that F-Office does not apply `feature` where the part `part` sets it
    /// (**Feature not supported**): the one place where the layout gives such a warning.
    fn warn_of_feature(&mut self, feature: crate::Feature, part: &str) {
        self.output
            .warnings
            .push(crate::Warning::FeatureNotSupported {
                part: f_office_warnings::Name::new(part),
                feature,
            });
    }
}

impl<'a> Layout<'a> {
    /// The name of the part that sets a setting, which acts also where no layer of the cascade
    /// sets it: `part`, the part of the layer that sets it ([`crate::props::SetIn`]), or the
    /// main document's where its default acts, such as hanging punctuation
    /// (`w:overflowPunct`, on by default).
    fn setting_part<'p>(&self, part: Option<&'p str>) -> &'p str
    where
        'a: 'p,
    {
        part.unwrap_or(self.context.main)
    }
}

/// Whether the chain of kept blocks of the block before the paragraphs about to be laid out
/// goes on into the first of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TableChain {
    /// The block before is not a table of the body whose last row is kept.
    #[default]
    Ends,
    /// The block before is a table of the body whose last row is kept, so the first
    /// paragraph after it goes on that table's chain.
    GoesOn,
}

/// Lays out a body into pages.
pub struct Layout<'a> {
    /// The context of the pass, which this layout reads.
    context: &'a Context<'a>,
    /// The context of the stories that this layout makes ([`Context::for_stories`]).
    stories: &'a Context<'a>,
    styles: &'a Styles,
    settings: &'a Settings,
    numbering: Numbering,
    /// The target's layout device, on which page sizes, column edges, baselines and drawn
    /// lines land.
    device: crate::grid::Device,
    /// The sections of the flow: the body's, which it borrows from its pass, or the one section
    /// of a story, its own area. `section_index` names the current one.
    sections: Cow<'a, Sections<SectionLayout>>,
    /// The page settings of the current section, with the side margins of the page being
    /// filled.
    section: Section,
    shaper: Shaper<'a>,
    /// The items of the page being filled, with the table border lines and the cell clips
    /// among them ([`page_items::PageItems`]).
    items: page_items::PageItems,
    /// The places among `items` at which the fills of cells that continue merged regions went
    /// under the content of earlier rows, in order, so that going back to a row mark takes
    /// them out again.
    y: Length,
    /// The height rest of the cursor: the part of a half-EMU, in 1/`REST_PARTS` of one, by
    /// which the exact sum of the heights of lines held in whole 1/4096 pt lies past `y`
    /// (`line::height::LineBox::rest`). A move to a new place starts a new sum
    /// ([`Self::move_to`]).
    y_rest: i64,
    /// The cursor's twips rest and the place that it belongs to (`line::Layout::twips_here`).
    /// A move to a new place ends it ([`Self::move_to`]).
    y_twips: Option<TwipsRest>,
    /// The twips rests that a body table carries from row to row (`table::rows`).
    table_twips: TableTwips,
    /// Cross-run kerning boundary key of the last measured non-part glyph in the active
    /// `measure_with_off_grid` `pieces` vector, keyed by its index.
    last_kern_run: Option<(usize, crate::text::KernRun)>,
    previous: Option<Previous>,
    /// Where the body starts on a page of each kind (first, even, default), and the twips rest
    /// that the cursor takes there.
    tops: [BodyTop; 3],
    /// Where the body ends on a page of each kind.
    bottoms: [Length; 3],
    /// The story that this layout fills, or `None` for the body.
    story: Option<Story>,
    /// The part that holds the body, which the warnings of the body's sections name: set when
    /// the body's layout runs ([`Self::run_with_wraps`]), and empty in a story's layout.
    body_part: std::rc::Rc<f_office_warnings::Name>,
    /// What this layout adds to its pass and gives back.
    output: output::PassOutput,
    /// The footnotes of the page being filled.
    page_notes: notes::PageNotes,
    /// The label of the endnote being laid out. Endnotes flow in the body, after its text.
    endnote: Option<NoteLabel>,
    /// State of the listed endnote `continuationNotice` while laying out endnotes.
    endnote_notice: endnotes::EndnoteNotice,
    /// Bottom of the text (`y + text_bottom`) of the most recently advanced line.
    last_line_text_end: Length,
    /// The page of the lines of the paragraph being laid out that have been placed on it, and
    /// the sum of their fit rooms ([`line::height::LineBox::fit_room`]), which comes below the
    /// paragraph's last line.
    paragraph_fit_room: (usize, Length),
    /// The comments, and where the body's lines put their anchors.
    comment_markup: markup::CommentMarkup<'a>,
    /// For a story, such as a header or a text box, the section of the page that it is on,
    /// whose height and margins place its floating drawings. A story itself runs on an
    /// endless page.
    page: Option<Section>,
    /// For a story on a page, the height of the page's footnotes, which its floating drawings
    /// without wrapping keep above the end of the page's margins.
    story_notes: Length,
    /// For a story on a page, the section's un-pushed `(top, bottom)` margins for `sizeRelV`
    /// relative to `bottomMargin` and for story floating-table and frame vertical anchors.
    story_margins: (Length, Length),
    /// The page whose header or footer is being laid out, counted from the whole document's
    /// first page, as the styled text of the pages counts them.
    story_page: Option<usize>,
    /// The styled text of the body's pages and the page of the header or footer that this
    /// layout fills, for its `STYLEREF` fields.
    style_page: Option<(std::rc::Rc<style_refs::StyledPages>, usize)>,
    /// The page of the whole document that this layout's first page is: the page of the
    /// checkpoint from which a reflow starts, else 0.
    first_page: usize,
    /// The styles whose text the headers and footers of the sections can show, found when the
    /// layout first asks for them.
    story_styles: std::cell::OnceCell<style_refs::StoryStyles>,
    /// The paragraph being measured, for relative number references.
    number_context: Option<NumberContext>,
    /// The bands of the page being filled that floating drawings keep free of text, with their
    /// vertical and horizontal extents.
    bands: Vec<Band>,
    /// The measured texts whose words may take automatic hyphenation points, while a paragraph
    /// that the document's automatic hyphenation applies to is measured; else `None`.
    hyphen_runs: Option<Vec<measure::HyphenRun>>,
    /// What the measuring of runs takes from the paragraph currently being measured, saved and
    /// restored around nested text-box paragraphs.
    measured: measure::MeasuredParagraph,
    /// The boxes of the page being filled that text flows beside.
    squares: Vec<floating::Square>,
    /// The boxes of the frames of the body on the page being filled.
    frame_boxes: Vec<frames::FrameBox>,
    /// The places in the text of the frames of the paragraphs at the indexes that they name,
    /// which the paragraph before them, laid out again below the frames' bands, no longer gives.
    frame_places: Vec<(usize, Length)>,
    /// The further free pieces of the line being placed, on its baseline, beside drawings
    /// with room on both sides.
    same_baseline: Vec<floating::NarrowedPiece>,
    /// The bottom of the first piece of such a line, below which the next line starts.
    line_floor: Option<Length>,
    /// The items of the floating drawings of the page being filled that lie behind the text,
    /// each with its drawing's place in the stack ([`crate::floating::Floating::stack`]).
    behind: Vec<(u64, Item)>,
    /// The items of the floating drawings of the page being filled that lie in front of the
    /// text, each with its drawing's place in the stack.
    front: Vec<(u64, Item)>,
    column: Column,
    /// The left edge and the width of each text column of the section.
    columns: Vec<(Length, Length)>,
    /// The column being filled.
    column_index: usize,
    /// Where the columns start on the page being filled.
    column_top: Length,
    /// How far down each column of the page has been filled.
    column_ends: Vec<Length>,
    /// The column bottom before the current line cleared floating wraps, used if that line leaves
    /// the column so speculative wrap clearance does not inflate `column_ends`.
    pre_wrap_column_end: Option<Length>,
    /// The paragraph that ends the section being laid out, when a later section follows, paired
    /// with whether the next section continues on the same page: its lines that draw nothing do
    /// not reach the line between the columns, and before a continuous section its empty last
    /// line stays at its flow position without wrapping around floats.
    section_end_paragraph: Option<(ParagraphId, bool)>,
    /// Body paragraph immediately before a skipped empty section-end paragraph in a section that
    /// flushes endnotes before a non-continuous section break: a trailing explicit page break on
    /// its last line stays on the current page so the section's endnotes follow on that page.
    suppress_trailing_page_break: Option<ParagraphId>,
    /// While the columns of a section are balanced, how far down they may go.
    balance: Option<columns::Balance>,
    /// Whether the next paragraph is the first one of a section whose columns are balanced.
    section_top: columns::SectionTop,
    /// While the first layout of a section of balanced columns keeps them, the mark of the
    /// first paragraph of the section that starts on the newest page.
    page_marks: Option<columns::PageMarks>,
    /// While a cell of a row that splits is laid out: its parts on this page and the pages
    /// after it. A floating table in the cell keeps it, so that its cells' lines stop against
    /// the cell's limit; another table in the cell takes it for its rows.
    fragment: Option<table::Fragment>,
    /// Whether a cell that holds the cell being laid out, in a row that splits, has moved on
    /// to a later part, so that the lines of this cell are carried lines: part of the state
    /// that a table cell starts afresh, which its table passes down to the cell's content.
    /// `false` outside a cell.
    cell_carried: bool,
    /// While a table cell is laid out, the lowest bottoms of the drawings anchored in it that
    /// are placed from their paragraph; `None` outside a cell.
    cell_floor: Option<table::CellFloor>,
    /// While a table cell is laid out, the top of its text below its top margin, which a
    /// drawing anchored in it and placed down from the margins counts from; `None` outside a
    /// cell.
    cell_top: Option<Length>,
    /// While a table cell is laid out, the inner edges of its side lines across, between which
    /// a drawing anchored in it that wraps text lies on a target that keeps it inside the cell;
    /// `None` outside a cell.
    cell_sides: Option<(Length, Length)>,
    /// While a table cell is laid out, the effective paragraph style ID of the paragraph
    /// immediately before the cell in document stream order (the previous cell's last paragraph,
    /// the previous row's end-of-row mark as the default style, or the paragraph before the table
    /// for the first cell of its first row); `None` outside a cell.
    cell_prev_style: Option<String>,
    /// Whether the next paragraph in the current table cell sits at the true top of the cell or
    /// immediately after a nested table (where `previous` is also `None`).
    cell_start: CellStart,
    /// While a table is laid out, the effective paragraph style ID of the paragraph immediately
    /// before the table (or the enclosing cell's predecessor style for a nested table at cell
    /// top); `None` when none preceded it.
    table_prev_style: Option<String>,
    /// State carried across directly adjacent inline tables that join into one table.
    joined_table_chain: Option<table::JoinedChain>,
    /// Number of wrapped paragraph- or line-anchored body floating drawings placed so far in this
    /// pass, used to match upward-reaching wraps across passes.
    body_floatings: usize,
    /// Number of wrapped paragraph- or line-anchored floating drawings placed so far in the
    /// current table cell.
    cell_floatings: usize,
    /// Upward-reaching wraps found on pass 1 of the current table cell, active on pass 2.
    cell_upward_earlier: Vec<UpwardWrap>,
    /// Upward-reaching wraps found during pass 1 of the current table cell.
    cell_upward_found: Vec<UpwardWrap>,
    /// Wraps found on pass 1 of a mode-15+ header or footer story, active on pass 2.
    story_earlier_wraps: Option<Box<PageWraps>>,
    /// Whether a paragraph has been laid out, so that the next one is not the first of the
    /// document.
    started: bool,
    /// Whether the last line ended with a page break, so that the next paragraph starts the
    /// new page.
    after_break: bool,
    /// The paragraph without text whose page break ended the last page, until the next
    /// paragraph starts the new page: the part of that paragraph's space before that is larger
    /// than this one's space after is a space that the new page dropped.
    alone_break: Option<Previous>,
    /// The last paragraph of the previous section, while a section that starts on a new page
    /// has no block yet. Its space after stays on its page.
    section_previous: Option<Previous>,
    /// Whether the chain of kept blocks of the table before the paragraphs about to be laid
    /// out goes on into them.
    table_chain: TableChain,
    /// The index of the last page that a page break started.
    page_from_break: Option<usize>,
    /// The number of items that line numbers and the fills of empty paragraphs have put on the
    /// page that a page break began, while nothing else has come onto it, and the count of
    /// numbered lines at the break.
    break_numbers: (usize, (i64, usize)),
    /// The pitch of the document grid that the paragraph being laid out follows, if any.
    grid_pitch: Option<Length>,
    /// The space after the paragraph being laid out that the next paragraph leaves below its
    /// last line: none when the next paragraph removes it by contextual spacing or by
    /// automatic spacing in one list. `None` where no next paragraph is known, and the
    /// paragraph's own space after follows.
    following_after: Option<Length>,
    /// The part of the paragraph's space before that is larger than the space after of the
    /// paragraph before it, where the paragraph starts a page with `w:pageBreakBefore` and drops
    /// the space there: its side lines still start that far above its first line.
    page_break_own: Option<Length>,
    /// The last lines of the kept paragraph being laid out that go to the next page with the
    /// paragraph after it, when all its lines fit on this page but what follows them does not
    /// (`KEPT_SPLIT_MODE`); `None` for every other paragraph.
    kept_tail: Option<usize>,
    /// What the pieces of the line being drawn share, where its paragraph's text alignment
    /// puts the middles of their win lines on one line (`Self::centered_line`); `None` for
    /// every other line, and between lines.
    centered_middle: Option<line::centered::CenteredMiddle>,
    /// The axis above the baseline of the line being drawn in a turned frame whose glyphs of the
    /// East Asian font side stand upright ([`TurnedGlyphs::EastAsianUpright`]); `None` for
    /// every other line, and between lines.
    east_asian_axis: Option<Length>,
    /// How the centered or right-aligned line being drawn found its start on a dot, for its
    /// record; `None` for every other line, and between lines.
    aligned_parts: Option<AlignedParts>,
    /// For each glyph of the line being drawn whose run is written, the index of its piece
    /// and its drawn place; empty between lines.
    glyph_places: Vec<(usize, Length)>,
    /// The cascade's last result that a paragraph with the same inputs shares.
    resolved_reuse: Option<ResolvedReuse>,
    /// The own space before of the paragraph being laid out, until its first line is placed:
    /// a drawing that moves that line down keeps this space above it.
    own_space_before: Length,
    /// The own space before of the paragraph being laid out as the paragraph starts, until its
    /// first line is placed: when it is more than 0, the box of that line takes the form of a
    /// box below space before, even where a new page leaves the space out.
    first_space_before: Length,
    /// The rooms (width and space) of the top and the bottom border of the paragraph being
    /// laid out that the boxes of its first and its last line hold, under
    /// `BorderSpace::Held`: the first until its first line is placed. Both are 0 otherwise.
    held_borders: HeldBorders,
    /// The drawings entry of the shaded paragraph of a table cell being laid out, which takes
    /// the drawings behind the text that the paragraph anchors, under its fill
    /// ([`page_items::PageItems::open_drawings`]); none otherwise.
    drawings_under_fill: Option<page_items::FillsEntry>,
    /// The part frame of the paragraph being laid out, whose side lines and shading the target
    /// draws on each part of it that a page or a column holds: the end of a page or a column
    /// draws them for the part there ([`Self::close_frame_part`]). None otherwise.
    open_frame: Option<paragraph::PartFrame>,
    /// The box of the last paragraph of a frame or a text box that reaches down to the bottom of
    /// the frame or of the text area, which the paragraph left open for its story to close once
    /// the story's last line has its place ([`Self::close_last_box`]). None otherwise.
    open_last_box: Option<paragraph::OpenLastBox>,
    /// What the own space before of the paragraph being laid out does at the top of the next
    /// page: it stays for the first paragraph after a continuous section end.
    new_page_space: NewPageSpace,
    /// The page and the index in its items of the change bar beside the last line of the
    /// paragraph being laid out, which reaches down past the paragraph's bottom border.
    last_bar: Option<(usize, usize)>,
    /// The page and column of the paragraph being laid out, and where its part on that page
    /// (`page_from`) and in that column or below a drop cap (`part_from`) start in its text,
    /// in UTF-16 code units.
    text_part: ((usize, usize), (u32, u32)),
    /// The text-piece length for the line currently being drawn, or `None` when pre-mode-15
    /// paragraph shading (`w:shd`) or visible borders (`w:pBdr`) omit piece splits.
    text_piece_length: Option<usize>,
    /// The section of the page being filled.
    section_index: SectionIndex,
    /// The index of the first page of that section.
    section_first_page: usize,
    /// The index of the page of that section that takes its first-page header and footer:
    /// `section_first_page`, or none when the section started with a continuous break on the
    /// page before it.
    section_title_page: Option<usize>,
    /// The number of that page.
    number_start: i64,
    /// A section that started on this page and takes over its size from the next page on.
    pending: Option<usize>,
    /// The number of the table whose rows the layout places, or 0 outside tables.
    table_number: usize,
    /// Where the layout stands with the pages that start between two rows of a table of the
    /// body: whether a recorded layout stops there, the frame of the table whose rows it lays
    /// out, the stop, and the row start from which it goes on.
    row_starts: table::RowStarts,
    /// The table cell whose content the layout places, for the line records.
    cell_place: Option<CellPlace>,
    /// Whether the body contains an East Asian character in a run that inherits or names an
    /// East Asian font, used when `w:docDefaults` names a literal East Asian family under
    /// `w:balanceSingleByteDoubleByteWidth`.
    east_asian_text: BodyEastAsian,
}

/// The layout device configured for `section`'s page size and orientation.
fn section_device(context: &Context<'_>, section: &Section) -> crate::grid::Device {
    context
        .device
        .with_page(section.width, section.height, section.orientation)
}

/// The initial column areas and active first column for `section`.
fn initial_columns(
    section: &Section,
    quirks: &crate::quirks::Quirks,
) -> (Vec<(Length, Length)>, Column) {
    let columns = columns::areas(section, quirks);
    let (left, width) = columns.first().copied().unwrap_or_default();
    (columns, Column::page(left, width))
}

/// Whether the document body contains East Asian text shaped with an East Asian font.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BodyEastAsian {
    /// No East Asian text (or not checked because `w:docDefaults` is not a literal East Asian font).
    #[default]
    Absent,
    /// At least one body run holds an East Asian character shaped with an East Asian font.
    Present,
}

/// What holds a column of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Within {
    /// The page, or a story such as a header or a note.
    Page,
    /// An upright table cell, with the parts of the column's left edge (the table's leftmost
    /// grid line, the cell's grid line, and the part that lies inside the cell's edge, the
    /// cell's left margin) and the whole-twip half of the cell's own left border that splits
    /// that inner margin when summing the edge in fixed point.
    Cell(CellEdgeParts, Length),
    /// The frame of a turned cell, or of a text box whose body turns its text, whose lines run
    /// along the page's other axis, with whether its lines lie on the page's dots across the
    /// page, else on the frame's, the turn that takes the frame onto the page, and how its
    /// glyphs lie there.
    TurnedFrame(bool, f_office_paint::Turn, TurnedGlyphs),
}

/// How the glyphs of a turned frame's lines lie on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TurnedGlyphs {
    /// Every glyph turns with its line.
    WithLine,
    /// A glyph of a character of the East Asian font side stands upright: it is turned back
    /// about the centre of its em box in the line, half an em along the line from its origin
    /// and half the face's ascent less its descent above the baseline. The other glyphs turn
    /// with their line.
    EastAsianUpright,
}

impl Within {
    /// The parts of the column's left edge in an upright table cell, or none outside one.
    const fn cell_edge(self) -> Option<CellEdgeParts> {
        match self {
            Self::Cell(parts, _) => Some(parts),
            Self::Page | Self::TurnedFrame(..) => None,
        }
    }
}

/// The column that paragraphs fill: the text column of the page, or the text area of a table
/// cell.
#[derive(Clone, Debug)]
struct Column {
    left: Length,
    width: Length,
    /// What holds the column.
    within: Within,
    /// The left edge of the column of the page that holds this column.
    origin: Length,
    /// Inside a table cell, what the table style gives the cell. A line in a cell never starts
    /// a new page itself. Its row moves or splits instead. The copies of the column, such as
    /// the one that a mark of the layout keeps, share it, since the layout only reads it.
    cell: Option<Rc<TableStyle>>,
    /// Inside an upright table cell, the horizontal inner box `(left, width)` inside its borders
    /// without cell margins, used as the `w:horzAnchor="page"` anchor for nested floating tables.
    cell_box: Option<(Length, Length)>,
    /// Whether this column lies inside a cell of a `w:tblLayout="fixed"` table (inherited by
    /// nested tables whose own `w:tblLayout` is omitted).
    in_fixed_table: bool,
}

impl Column {
    /// A top-level page column starting at `left` with width `width`.
    const fn page(left: Length, width: Length) -> Self {
        Self {
            left,
            width,
            within: Within::Page,
            origin: left,
            cell: None,
            cell_box: None,
            in_fixed_table: false,
        }
    }
}

impl<'a> Layout<'a> {
    /// Makes the layout of a body with the sections `sections`, which reads `context` and
    /// makes its stories with `stories`. It starts in the first section.
    #[must_use]
    pub fn new(
        contexts: (&'a Context<'a>, &'a Context<'a>),
        sections: &'a Sections<SectionLayout>,
        shaper: Shaper<'a>,
    ) -> Self {
        let numbering = (*contexts.0.numbering).clone();
        Self::with_sections(contexts, Cow::Borrowed(sections), shaper, numbering)
    }

    /// Makes the layout of a story of `blocks` blocks, which fills the one section `section`
    /// and whose lists go on from the counters of `numbering` in place of a copy of the
    /// context's, so that a story copies the lists of the flow that holds it once.
    fn story(
        contexts: (&'a Context<'a>, &'a Context<'a>),
        section: &Section,
        blocks: usize,
        shaper: Shaper<'a>,
        numbering: Numbering,
    ) -> Self {
        let sections = Sections::one(SectionLayout::plain(section, blocks));
        Self::with_sections(contexts, Cow::Owned(sections), shaper, numbering)
    }

    /// Makes a layout that fills `sections` from the first, with the lists of `numbering`.
    #[expect(
        clippy::too_many_lines,
        reason = "one line for each field of the layout"
    )]
    fn with_sections(
        (context, stories): (&'a Context<'a>, &'a Context<'a>),
        sections: Cow<'a, Sections<SectionLayout>>,
        shaper: Shaper<'a>,
        numbering: Numbering,
    ) -> Self {
        let section = sections.first().section;
        let (columns, column) = initial_columns(&section, &context.quirks);
        Self {
            context,
            stories,
            styles: context.styles,
            settings: context.settings,
            numbering,
            device: section_device(context, &section),
            sections,
            section,
            shaper: shaper.with_east_asian_default(context.styles.default_run()),
            items: page_items::PageItems::new(),
            y: section.top,
            y_rest: 0,
            y_twips: None,
            table_twips: TableTwips::default(),
            last_kern_run: None,
            previous: None,
            tops: [BodyTop::Margin(section.top); 3],
            bottoms: [section.height - section.bottom; 3],
            story: None,
            body_part: std::rc::Rc::default(),
            output: output::PassOutput::default(),
            page_notes: notes::PageNotes::default(),
            endnote: None,
            endnote_notice: endnotes::EndnoteNotice::default(),
            last_line_text_end: Length::ZERO,
            paragraph_fit_room: (0, Length::ZERO),
            comment_markup: markup::CommentMarkup::new(&context.comments),
            page: None,
            story_notes: Length::ZERO,
            story_margins: (Length::ZERO, Length::ZERO),
            story_page: None,
            style_page: None,
            first_page: 0,
            story_styles: std::cell::OnceCell::new(),
            number_context: None,
            bands: Vec::new(),
            hyphen_runs: None,
            measured: measure::MeasuredParagraph::default(),
            squares: Vec::new(),
            frame_boxes: Vec::new(),
            frame_places: Vec::new(),
            same_baseline: Vec::new(),
            line_floor: None,
            behind: Vec::new(),
            front: Vec::new(),
            column,
            columns,
            column_index: 0,
            column_top: section.top,
            column_ends: Vec::new(),
            pre_wrap_column_end: None,
            section_end_paragraph: None,
            suppress_trailing_page_break: None,
            balance: None,
            section_top: columns::SectionTop::Placed,
            page_marks: None,
            fragment: None,
            cell_carried: false,
            cell_floor: None,
            cell_top: None,
            cell_sides: None,
            cell_prev_style: None,
            cell_start: CellStart::Top,
            table_prev_style: None,
            joined_table_chain: None,
            body_floatings: 0,
            cell_floatings: 0,
            cell_upward_earlier: Vec::new(),
            cell_upward_found: Vec::new(),
            story_earlier_wraps: None,
            started: false,
            after_break: false,
            alone_break: None,
            section_previous: None,
            table_chain: TableChain::Ends,
            page_from_break: None,
            break_numbers: (0, (0, 0)),
            grid_pitch: None,
            following_after: None,
            page_break_own: None,
            kept_tail: None,
            centered_middle: None,
            east_asian_axis: None,
            aligned_parts: None,
            glyph_places: Vec::new(),
            resolved_reuse: None,
            own_space_before: Length::ZERO,
            first_space_before: Length::ZERO,
            held_borders: HeldBorders::NONE,
            drawings_under_fill: None,
            open_frame: None,
            open_last_box: None,
            new_page_space: NewPageSpace::Goes,
            last_bar: None,
            text_part: ((0, 0), (0, 0)),
            text_piece_length: None,
            section_index: SectionIndex::FIRST,
            section_first_page: 0,
            section_title_page: Some(0),
            number_start: section.first_page_number,
            pending: None,
            table_number: 0,
            row_starts: table::RowStarts::default(),
            cell_place: None,
            east_asian_text: BodyEastAsian::Absent,
        }
    }

    /// Prepares the layout for stepping or running through `body`.
    pub(crate) fn begin_body(&mut self, body: &Body) {
        crate::work::count(crate::work::Counter::WholeLayouts, 1);
        self.body_part = std::rc::Rc::clone(&body.part);
        let needs_ea_scan = self.settings.full_width_spacing
            == crate::styles::FullWidthSpacing::Twice
            || self.settings.gap_spread == crate::styles::GapSpread::Spread;
        let default_kind = self
            .shaper
            .east_asian_default_kind(self.styles.default_run());
        let has_ea = needs_ea_scan
            && matches!(
                default_kind,
                crate::text::EastAsianDefault::LiteralEastAsian
                    | crate::text::EastAsianDefault::LiteralNonEastAsianCharset
            )
            && self.blocks_have_east_asian_text(&body.blocks);
        self.east_asian_text = if has_ea {
            BodyEastAsian::Present
        } else {
            BodyEastAsian::Absent
        };
        // Only the headers and footers read the styled text of the pages.
        self.output.styled =
            crate::stories_read_styled_text(&self.sections).then(style_refs::Record::default);
        if self.settings.side_margins != SideMargins::Section {
            // The first page takes the side margins of its side.
            let section = self.section_of(SectionIndex::FIRST);
            self.take_side_margins(&section);
            self.set_columns();
        }
        self.measure_body();
        self.start_wraps();
        self.move_to_body_top(0);
        self.column_top = self.y;
    }

    /// Whether the current open page is an empty trailing page created by a page break at the end
    /// of the body (which Word omits when nothing follows the break).
    pub(super) fn is_trailing_empty_page(&self) -> bool {
        !self.output.pages.is_empty()
            && self.page_from_break == Some(self.output.pages.len())
            && self.page_is_empty()
            && self.y == self.page_top(self.output.pages.len())
    }

    /// Stamps the headers, the footers and the page color onto every finished page of the pass,
    /// whose page count `count` their fields show, and gives the pages with the lines of their
    /// headers and footers.
    pub(super) fn stamp_pages_with_chrome(&mut self, count: i64) -> StampedPages {
        let page_len = self.output.pages.len();
        // Headers and footers lie behind the body, so that their drawings behind the text do
        // not cover it.
        let mut behind = Vec::with_capacity(page_len);
        let mut lines = Vec::new();
        for index in 0..page_len {
            if self.output.blank_pages.contains(&index) {
                behind.push(Vec::new());
                continue;
            }
            let (items, page_lines) = self.headers_and_footers(index, count);
            behind.push(items);
            lines.extend(page_lines);
        }
        let pages = std::mem::take(&mut self.output.pages);
        let page_color = self.settings.page_color;
        let (pages, prefixes) = pages
            .into_iter()
            .zip(behind)
            .map(|(page, items)| stamp_page(page, items, page_color))
            .unzip();
        StampedPages {
            pages,
            prefixes,
            lines,
        }
    }

    /// Finalizes a body pass after all sections have flowed: ends the body's flow
    /// ([`Self::end_body`]) and finishes the pass ([`Self::finish_ended_pass`]).
    #[must_use]
    pub(crate) fn finish_body_pass(mut self) -> Pass {
        self.end_body();
        self.finish_ended_pass()
    }

    /// Ends the body's flow after all sections have flowed: lays out the endnotes at the
    /// document's end, finishes the last page, and gives the rest of a footnote that goes on
    /// after it a page. A reflow that runs to the end of the body ends it in the same way.
    fn end_body(&mut self) {
        self.endnotes_flow();
        // A page break at the end of the document starts no page when nothing, not even an
        // empty paragraph, comes after it.
        if !self.is_trailing_empty_page() {
            if !self.rest_waits() {
                self.pending = None;
            }
            self.new_page();
        }
        // The rest of a footnote that goes on after the last page of the body has a page.
        if self.rest_waits() {
            self.pending = None;
            self.new_page();
        }
    }

    /// Finishes a body pass whose flow [`Self::end_body`] ended: stamps final headers/footers
    /// and page color, prints the markup, and builds [`Pass`].
    #[must_use]
    fn finish_ended_pass(self) -> Pass {
        self.finish_ended_pass_with_meta().0
    }

    /// Like [`Self::finish_ended_pass`], also returning per-page header prefixes, the places of
    /// each page's body items ([`page_items::BodyPlaces`]), and the finalized footnote and
    /// endnote numbering tables.
    #[must_use]
    fn finish_ended_pass_with_meta(
        mut self,
    ) -> (
        Pass,
        Vec<usize>,
        Vec<page_items::BodyPlaces>,
        Vec<notes::NumberedNote>,
        Vec<notes::NumberedNote>,
    ) {
        self.output.style_pages = self.output.styled.take().map(style_refs::Record::finish);
        let count = count_factor(self.output.pages.len());
        let stamped = self.stamp_pages_with_chrome(count);
        self.output.pages = stamped.pages;
        if decisions::shape_shadow(&self.context.quirks, || ()).is_some() {
            shadow::trim_effect_pictures(&mut self.output.pages);
        }
        self.output.placed.extend(stamped.lines);
        let header_prefixes = stamped.prefixes;
        self.print_markup();
        let styles = HeaderStyles(self.output.style_pages.clone());
        let note_places = self.output.notes.take_places();
        let page_body_places = std::mem::take(&mut self.output.page_body_places);
        let recorded_footnotes = self.output.notes.numbered().to_vec();
        let recorded_endnotes = std::mem::take(&mut self.output.endnotes);
        let areas = &self.output.body_areas;
        let notes_missed = self
            .output
            .margin_notes
            .iter()
            .any(|&(page, notes)| areas.get(page).is_some_and(|area| area.notes != notes));
        let note_heights = NoteHeights::of_areas(areas);
        let pass = Pass {
            list: DisplayList::new(self.output.pages),
            page_numbers: self.output.page_numbers,
            wraps: self.output.found,
            bookmarks: self.output.found_bookmarks.into_values(),
            bookmark_numbers: self.output.found_numbers.into_values(),
            styles,
            note_places,
            later_anchors: LaterAnchors::found(&self.output.found_later),
            note_heights,
            notes_missed,
            lines: self.output.placed,
            tables: last_columns(self.output.table_columns),
            warnings: self.output.warnings,
            font_notes: self.shaper.take_notes(),
        };
        (
            pass,
            header_prefixes,
            page_body_places,
            recorded_footnotes,
            recorded_endnotes,
        )
    }

    /// Lays out a whole body, then the header and footer of each page. Gives the pages with
    /// the wraps of the drawings that it placed from a page or its margins, the page number
    /// text of its bookmarks, the styled text of its pages and its placed lines.
    #[must_use]
    pub fn run_with_wraps(mut self, body: &Body) -> Pass {
        self.begin_body(body);
        self.sections_flow(&body.blocks);
        self.finish_body_pass()
    }

    /// Lays out paragraphs and tables in order. The paragraphs between two tables flow
    /// together, so that neighbors with equal borders form a group.
    fn blocks(&mut self, blocks: &[Block]) {
        self.blocks_from(blocks, columns::BlockStart::default());
    }
}

/// Extracts paragraph references from a paragraph chunk produced by [`paragraph_chunks`].
pub(super) fn paragraphs_in_chunk(chunk: &[Block]) -> Vec<&crate::body::Paragraph> {
    chunk
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => Some(p),
            Block::Table(_) => None,
        })
        .collect()
}

/// Groups consecutive paragraphs into chunks while keeping each table in a chunk of its own.
pub(super) fn paragraph_chunks(blocks: &[Block]) -> Vec<&[Block]> {
    blocks
        .chunk_by(|a, b| matches!((a, b), (Block::Paragraph(_), Block::Paragraph(_))))
        .collect()
}

/// The finished pages of a pass with their headers, footers and page color
/// ([`Layout::stamp_pages_with_chrome`]).
pub(super) struct StampedPages {
    /// The pages.
    pub(super) pages: Vec<f_office_paint::Page>,
    /// How many items each page has before its body: its page color, and the items of its
    /// header and footer.
    pub(super) prefixes: Vec<usize>,
    /// The lines of the headers and footers, in the order of their pages.
    pub(super) lines: Vec<PlacedLine>,
}

/// Puts the items of the header and footer `items` and the page color `page_color` behind the
/// body of `page`, and gives the page with how many items it has before its body.
pub(super) fn stamp_page(
    page: f_office_paint::Page,
    items: Vec<Item>,
    page_color: Option<[u8; 3]>,
) -> (f_office_paint::Page, usize) {
    // The page color fills the whole page under the headers, the footers and the body.
    let color = page_color.map(|[r, g, b]| {
        Item::Rect(Rect {
            x: Length::ZERO,
            y: Length::ZERO,
            width: page.width(),
            height: page.height(),
            color: Rgb { r, g, b },
        })
    });
    let prefix = usize::from(color.is_some()) + items.len();
    let page = page.map_items(|mut body| {
        body.splice(0..0, color.into_iter().chain(items));
        body
    });
    (page, prefix)
}
