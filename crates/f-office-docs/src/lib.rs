//! The viewer core: what a document viewer shows, decided without drawing any UI.
//!
//! A shell, such as the Web Component of a browser or a desktop app, sends a [`Viewer`] the
//! user's events: the viewport's size, a scroll, a zoom or a zoom gesture, the pointer's raw
//! events with their times ([`PointerEvent`]), a search. It then asks for a [`Frame`], which says what to show: the size
//! of the scroll area and where it is scrolled to, the box of each page near the viewport, the pages to draw
//! and the drawings to drop, the boxes of the selection and of the search's matches, and the
//! current page. The shell draws only that. The core has no clock and does no I/O, so the same
//! events always give the same frames.
//!
//! Lengths are CSS pixels of the scroll area unless a name says points. A page's size, its text
//! map and the story text come from the engine (`f-office`).

mod drawn;
pub mod editor;
mod input;
mod places;
mod text;
mod zoom;

use std::ops::Range;

use f_office::{Address, AddressStep, StoryLink, StoryParagraph, TextLine, TextStory};

/// A heading of the document's outline, as the engine gives it.
pub use f_office::OutlineEntry;

pub use crate::drawn::{DrawRequest, PIXEL_BUDGET};
pub use crate::input::{
    CLICK_TIME, DRAG_START, Down, Handled, HitKind, LONG_PRESS, PointerEvent, PointerKind,
    TOUCH_STILL,
};
pub use crate::places::{GAP, PIXELS_PER_POINT, Rect};
pub use crate::text::{
    CaretMove, DictionaryError, PageBox, PageLink, ReadingParagraph, StoryOffset, TableLine,
    TableLineKind, TextPlace, TextRange, Unit, Words,
};
pub use crate::zoom::{SMALLEST, STEPS, Zoom};

use crate::drawn::Drawings;
use crate::input::{Click, Input};
use crate::places::{Places, places};
use crate::text::{Found, Texts};

/// How near the viewport's top or bottom edge, in CSS pixels, a drag scrolls.
const DRAG_EDGE: f64 = 40.0;
/// How far past the edge a drag's speed still grows, in CSS pixels.
const DRAG_DEPTH: f64 = 160.0;
/// How fast a drag scrolls at the depth of [`DRAG_EDGE`], in CSS pixels per millisecond.
const DRAG_SPEED: f64 = 0.5;

/// A page near the viewport: its index, its box, and the resolution of the drawing of it that
/// the shell holds, which the shell stretches to the box while a sharper one is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownPage {
    /// The page's index, counted from 0.
    pub index: usize,
    /// The page's box.
    pub place: Rect,
    /// The resolution of the drawing that the shell holds, none before the first.
    pub drawn: Option<u32>,
}

/// Vertical alignment when scrolling a page or rectangle into the viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollBlock {
    /// Align the target near the top of the viewport.
    Start,
    /// Center the target vertically in the viewport.
    #[default]
    Center,
    /// Scroll only as far as needed to bring the target into view.
    Nearest,
}

/// Caller-supplied highlight item in typographic points (1/72 inch) from the page's top-left
/// corner, rendered lazily only while its page is near the viewport.
#[derive(Clone, Debug, PartialEq)]
pub struct Highlight {
    /// Optional caller-defined identifier (e.g. match index or annotation ID).
    pub id: Option<String>,
    /// Zero-based page index where the highlight appears.
    pub page: usize,
    /// Rectangles in typographic points relative to the page's top-left corner.
    pub rects: Vec<Rect>,
    /// Semantic category (`"search"`, `"active"`, `"note"`, `"comment"`, `"selection"`, or custom).
    pub kind: String,
    /// Optional CSS background color override.
    pub color: Option<String>,
}

/// One placed highlight box in scroll-area CSS pixels for a page near the viewport.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownHighlight {
    /// Optional caller-defined identifier.
    pub id: Option<String>,
    /// Semantic category.
    pub kind: String,
    /// Optional CSS background color override.
    pub color: Option<String>,
    /// Placed box in CSS pixels of the scroll area.
    pub place: Rect,
}

/// What the shell shows now.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// The width and the height of the scroll area.
    pub area: (f64, f64),
    /// The left and the top edge of the viewport in the scroll area.
    pub scroll: (f64, f64),
    /// The zoom factor, 1 for 100%.
    pub zoom: f64,
    /// The index of the page that holds the viewport's middle, counted from 0.
    pub current_page: usize,
    /// The index in the outline of the heading at the viewport's top
    /// ([`Viewer::current_heading`]).
    pub current_heading: Option<usize>,
    /// The number of pages.
    pub page_count: usize,
    /// The pages that meet the viewport or lie within one viewport's height of it, in order.
    pub pages: Vec<ShownPage>,
    /// The pages to draw, nearest to the viewport's middle first.
    pub draw: Vec<DrawRequest>,
    /// The pages whose drawings the shell drops.
    pub drop: Vec<usize>,
    /// The boxes of the selected text.
    pub selection: Vec<Rect>,
    /// The carets of the selection's start and end in the order of the text, each a box of no
    /// width as tall as its line, none for an end that lies on no page near the viewport, and
    /// both none without a selection. A touch shell puts its handles there.
    pub selection_ends: [Option<Rect>; 2],
    /// The collapsed caret box in scroll-area CSS pixels when the viewer holds a collapsed caret
    /// selection on a near page, or `None` when a non-empty range or nothing is selected.
    pub caret: Option<Rect>,
    /// The boxes of the search's matches, each match with its boxes.
    pub matches: Vec<Vec<Rect>>,
    /// The index in `matches` of the current match.
    pub current_match: Option<usize>,
    /// Caller-supplied highlight boxes whose pages are near the viewport.
    pub highlights: Vec<ShownHighlight>,
    /// The page point at the viewport's top left corner ([`Viewer::place`]).
    pub place: Option<PagePoint>,
    /// Whether the viewer needs the word dictionaries ([`Viewer::needs_dictionaries`]).
    pub needs_dictionaries: bool,
}

/// The state of a document's viewer.
#[derive(Clone, Debug)]
pub struct Viewer {
    sizes: Vec<(f64, f64)>,
    outline: Vec<OutlineEntry>,
    viewport: (f64, f64),
    device_pixel_ratio: f64,
    zoom: Zoom,
    scroll: (f64, f64),
    drawings: Drawings,
    texts: Texts,
    /// The selection's anchor and focus, both in one story.
    selection: Option<(TextPlace, TextPlace)>,
    /// Whether single clicks place a collapsed caret instead of clearing selection.
    caret_mode: bool,
    /// Horizontal page-point target preserved across consecutive vertical caret moves.
    goal_x: Option<f64>,
    press: Option<Press>,
    /// The input state of the pointer.
    input: Input,
    /// The last press of the viewer, for the count of quick clicks.
    last_click: Option<Click>,
    /// The longest time between two presses of quick clicks in milliseconds.
    click_time: f64,
    /// The story of the last press, which Ctrl+A selects.
    pressed_story: TextStory,
    matches: Vec<Found>,
    current_match: Option<usize>,
    highlights: Vec<Highlight>,
    gesture: Option<Gesture>,
    /// The heading that [`Viewer::go_to_heading`] went to, until the next scroll.
    chosen_heading: Option<usize>,
}

/// A point of a page in points from its top left corner (**Page point**), which stays where it
/// is in the document whatever the zoom and the viewport's size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PagePoint {
    /// The page's index, counted from 0.
    pub page: usize,
    /// The distance from the page's left edge in points.
    pub x: f64,
    /// The distance from the page's top edge in points.
    pub y: f64,
}

/// A press that selects while the pointer drags: the unit that it selects by, the range of
/// that unit where it began, and the pointer's last point in the viewport.
#[derive(Clone, Copy, Debug)]
struct Press {
    unit: Unit,
    anchor: (TextPlace, TextPlace),
    pointer: (f64, f64),
}

/// The stories that a hit of the pointer may land in.
#[derive(Clone, Copy, Debug)]
enum Reach {
    /// The story of a selection's anchor, which a drag or a press with Shift extends.
    Story(TextStory),
    /// The stories of the **Press part** of the last press or the selection: a single press
    /// stays in it.
    Part,
    /// Every story: a double or a triple press, which can go to the other part.
    Any,
}

/// Whether `story` belongs to the headers and footers, and not to the main document with its
/// notes, frames and text boxes: the two **Press parts**.
const fn in_headers_and_footers(story: TextStory) -> bool {
    matches!(story, TextStory::Header { .. } | TextStory::Footer { .. })
}

/// A zoom gesture that runs: the viewport's point that it zooms around, and the page point
/// that it keeps there.
#[derive(Clone, Copy, Debug)]
struct Gesture {
    anchor: (f64, f64),
    point: Option<PagePoint>,
}

impl Viewer {
    /// A viewer of pages whose width and height in points `sizes` gives, with the headings of
    /// `outline`, at 100% in an empty viewport and scrolled to the top.
    #[must_use]
    pub fn new(sizes: Vec<(f64, f64)>, outline: Vec<OutlineEntry>) -> Self {
        Self {
            drawings: Drawings::new(&sizes, PIXEL_BUDGET),
            texts: Texts::new(sizes.len()),
            sizes,
            outline,
            viewport: (0.0, 0.0),
            device_pixel_ratio: 1.0,
            zoom: Zoom::default(),
            scroll: (0.0, 0.0),
            selection: None,
            caret_mode: false,
            goal_x: None,
            press: None,
            input: Input::Idle,
            last_click: None,
            click_time: input::CLICK_TIME,
            pressed_story: TextStory::Body,
            matches: Vec::new(),
            current_match: None,
            highlights: Vec::new(),
            gesture: None,
            chosen_heading: None,
        }
    }

    /// The headings of the document's outline.
    #[must_use]
    pub fn outline(&self) -> &[OutlineEntry] {
        &self.outline
    }

    /// Updates page sizes, outline entries, and invalidated page indices while incremental layout
    /// streams or finishes. Preserves scroll position and valid cached drawings/text maps.
    pub fn sync_pages(
        &mut self,
        sizes: Vec<(f64, f64)>,
        outline: Vec<OutlineEntry>,
        invalidated: &[usize],
    ) {
        self.drawings.sync_pages(&sizes, invalidated);
        self.texts.sync_pages(sizes.len(), invalidated);
        self.sizes = sizes;
        self.outline = outline;
        if self
            .chosen_heading
            .is_some_and(|idx| idx >= self.outline.len())
        {
            self.chosen_heading = None;
        }
        self.clamp_scroll();
    }

    /// Synchronizes page sizes and invalidated page text/drawings while preserving the existing
    /// heading outline (used after fast single-paragraph edits that cannot change outline entries).
    pub fn sync_pages_keeping_outline(&mut self, sizes: Vec<(f64, f64)>, invalidated: &[usize]) {
        self.drawings.sync_pages(&sizes, invalidated);
        self.texts.sync_pages(sizes.len(), invalidated);
        self.sizes = sizes;
        self.clamp_scroll();
    }

    /// Takes the viewport's size in CSS pixels and the device pixels in one CSS pixel. A fitted
    /// zoom fits again.
    pub fn resize(&mut self, width: f64, height: f64, device_pixel_ratio: f64) {
        self.viewport = (width.max(0.0), height.max(0.0));
        self.device_pixel_ratio = if device_pixel_ratio > 0.0 {
            device_pixel_ratio
        } else {
            1.0
        };
        self.clamp_scroll();
    }

    /// Scrolls the viewport's top left corner to `left`, `top` of the scroll area, within it.
    ///
    /// During a zoom gesture, a scroll of less than a CSS pixel is the shell's rounding of the
    /// scroll that the core gave, and the gesture keeps its page point; a longer scroll makes
    /// it take the point at its anchor again.
    pub fn scroll_to(&mut self, left: f64, top: f64) {
        let moved = (left - self.scroll.0)
            .abs()
            .max((top - self.scroll.1).abs());
        if let Some(gesture) = self.gesture.as_mut().filter(|_| moved >= 1.0) {
            gesture.point = None;
        }
        if moved >= 1.0 {
            self.chosen_heading = None;
        }
        self.scroll = (left, top);
        self.clamp_scroll();
    }

    /// Scrolls so that the top of page `page` stands a gap below the viewport's top.
    pub fn go_to_page(&mut self, page: usize) {
        let places = self.places();
        if let Some(place) = places.pages.get(page) {
            self.scroll_to(self.scroll.0, place.top - GAP);
        }
        self.chosen_heading = None;
    }

    /// Scrolls to `page`, optionally focusing a point-space `rect` using `block` placement.
    pub fn scroll_to_rect(&mut self, page: usize, rect: Option<Rect>, block: ScrollBlock) {
        let places = self.places();
        let Some(page_box) = places.pages.get(page) else {
            return;
        };
        let Some(rect) = rect else {
            self.scroll_to(self.scroll.0, (page_box.top - GAP).max(0.0));
            return;
        };
        let scale = self.zoom_factor() * PIXELS_PER_POINT;
        let top = page_box.top + rect.top * scale;
        let height = rect.height * scale;
        let left = page_box.left + rect.left * scale;
        let width = rect.width * scale;
        let target_top = match block {
            ScrollBlock::Start => (top - GAP).max(0.0),
            ScrollBlock::Center => (top + height / 2.0 - self.viewport.1 / 2.0).max(0.0),
            ScrollBlock::Nearest => {
                if top < self.scroll.1 + GAP {
                    (top - GAP).max(0.0)
                } else if top + height > self.scroll.1 + self.viewport.1 - GAP {
                    (top + height - self.viewport.1 + GAP).max(0.0)
                } else {
                    self.scroll.1
                }
            }
        };
        let target_left = if left < self.scroll.0 || left + width > self.scroll.0 + self.viewport.0
        {
            (left + width / 2.0 - self.viewport.0 / 2.0).max(0.0)
        } else {
            self.scroll.0
        };
        self.scroll_to(target_left, target_top);
    }

    /// Replaces the caller-supplied highlight overlay items (rendered lazily on near pages).
    pub fn set_highlights(&mut self, items: Vec<Highlight>) {
        self.highlights = items;
    }

    /// Clears all caller-supplied highlights, or only those matching `kind` when provided.
    pub fn clear_highlights(&mut self, kind: Option<&str>) {
        match kind {
            None => self.highlights.clear(),
            Some(target) => self.highlights.retain(|item| item.kind != target),
        }
    }

    /// Scrolls so that the first line of the outline's heading `index` stands a gap below the
    /// viewport's top, as far as the scroll area lets it, or the top of its page while the
    /// viewer lacks the page's text map. The heading stays the current heading
    /// ([`Viewer::current_heading`]) until the next scroll, also where the scroll area ends
    /// before its line reaches the top. An index past the outline changes nothing.
    pub fn go_to_heading(&mut self, index: usize) {
        let Some(top) = self.heading_top(&self.places(), index) else {
            return;
        };
        self.scroll_to(self.scroll.0, top - GAP);
        self.chosen_heading = Some(index);
    }

    /// The index in the outline of the heading at the viewport's top: the heading that
    /// [`Viewer::go_to_heading`] went to, until the next scroll, and else the last heading whose
    /// first line starts no more than a gap below the viewport's top, as a heading that the
    /// outline went to stands. None above the first heading.
    #[must_use]
    pub fn current_heading(&self) -> Option<usize> {
        if self.chosen_heading.is_some() {
            return self.chosen_heading;
        }
        let places = self.places();
        let edge = self.scroll.1 + GAP + 1.0;
        let page = places.page_at(edge);
        let mut current = None;
        for (index, entry) in self.outline.iter().enumerate() {
            if entry.page > page {
                break;
            }
            if entry.page < page
                || self
                    .heading_top(&places, index)
                    .is_some_and(|top| top <= edge)
            {
                current = Some(index);
            }
        }
        current
    }

    /// The top of the first line of the outline's heading `index` in the scroll area, or the
    /// top of its page while the viewer lacks the page's text map.
    fn heading_top(&self, places: &Places, index: usize) -> Option<f64> {
        let entry = self.outline.get(index)?;
        let page = entry.page;
        let place = places.pages.get(page)?;
        let top = self
            .texts
            .paragraph_top(page, &entry.address)
            .unwrap_or(0.0);
        Some(place.top + top * self.zoom_factor() * PIXELS_PER_POINT)
    }

    /// The zoom factor now, 1 for 100%.
    #[must_use]
    pub fn zoom_factor(&self) -> f64 {
        let largest = self.sizes.iter().fold((0.0, 0.0), |(width, height), size| {
            (f64::max(width, size.0), f64::max(height, size.1))
        });
        self.zoom.factor(self.viewport, largest)
    }

    /// Sets the zoom, and keeps the point at `anchor` in the viewport, or the viewport's middle,
    /// on the same place of its page.
    pub fn set_zoom(&mut self, zoom: Zoom, anchor: Option<(f64, f64)>) {
        let anchor = self.anchor_or_middle(anchor);
        let point = self.page_point(anchor);
        self.zoom = zoom;
        self.put_at(point, anchor);
    }

    /// Zooms in to the next step, keeping the point at `anchor` as [`Viewer::set_zoom`] does.
    pub fn zoom_in(&mut self, anchor: Option<(f64, f64)>) {
        self.set_zoom(Zoom::Fixed(zoom::step_in(self.zoom_factor())), anchor);
    }

    /// Zooms out to the next step, keeping the point at `anchor` as [`Viewer::set_zoom`] does.
    pub fn zoom_out(&mut self, anchor: Option<(f64, f64)>) {
        self.set_zoom(Zoom::Fixed(zoom::step_out(self.zoom_factor())), anchor);
    }

    /// Zooms to `factor` during a zoom gesture, such as a pinch of the touchpad, keeping the
    /// point at `anchor` as [`Viewer::set_zoom`] does. The gesture keeps the page point that
    /// was at its anchor when it began, until the anchor or the scroll moves, so the shell's
    /// rounding of each scroll does not add up. Until [`Viewer::end_gesture`], the frames ask
    /// for no drawing and drop none, so the shell stretches the drawings that it holds; the
    /// drawings asked for before the gesture are forgotten.
    pub fn gesture_zoom(&mut self, factor: f64, anchor: Option<(f64, f64)>) {
        let anchor = self.anchor_or_middle(anchor);
        let kept = match self.gesture {
            Some(gesture) if gesture.anchor == anchor => gesture.point,
            Some(_) => None,
            None => {
                self.drawings.forget_asked();
                None
            }
        };
        let point = kept.or_else(|| self.page_point(anchor));
        self.zoom = Zoom::Fixed(factor);
        self.put_at(point, anchor);
        self.gesture = Some(Gesture { anchor, point });
    }

    /// Ends a zoom gesture: the next frame asks for the drawings of the near pages at the zoom
    /// where the gesture stopped.
    pub fn end_gesture(&mut self) {
        self.gesture = None;
    }

    /// Enables or disables two-pass progressive drawing (fast 96 DPI draft before `HiDPI`).
    pub const fn set_progressive_draft(&mut self, enabled: bool) {
        self.drawings.set_progressive_draft(enabled);
    }

    /// The page point at the viewport's top left corner, from which [`Viewer::show_place`]
    /// shows the same place again, also at another viewport's size. None without pages.
    #[must_use]
    pub fn place(&self) -> Option<PagePoint> {
        self.page_point((0.0, 0.0))
    }

    /// Scrolls so that `place` stands at the viewport's top left corner, as far as the scroll
    /// area lets it. A place on a page that does not exist changes nothing.
    pub fn show_place(&mut self, place: PagePoint) {
        self.put_at(Some(place), (0.0, 0.0));
    }

    /// `anchor`, or the viewport's middle.
    fn anchor_or_middle(&self, anchor: Option<(f64, f64)>) -> (f64, f64) {
        anchor.unwrap_or((self.viewport.0 / 2.0, self.viewport.1 / 2.0))
    }

    /// The page point at the viewport's point `at`, on the page at its height.
    fn page_point(&self, at: (f64, f64)) -> Option<PagePoint> {
        let places = self.places();
        let at = (self.scroll.0 + at.0, self.scroll.1 + at.1);
        let page = places.page_at(at.1);
        let scale = self.zoom_factor() * PIXELS_PER_POINT;
        places.pages.get(page).map(|place| PagePoint {
            page,
            x: (at.0 - place.left) / scale,
            y: (at.1 - place.top) / scale,
        })
    }

    /// Scrolls so that the page point `point` stands at the viewport's point `at`, as far as
    /// the scroll area lets it.
    fn put_at(&mut self, point: Option<PagePoint>, at: (f64, f64)) {
        let places = self.places();
        let scale = self.zoom_factor() * PIXELS_PER_POINT;
        if let Some((point, place)) =
            point.and_then(|point| Some((point, places.pages.get(point.page)?)))
        {
            self.scroll = (
                place.left + point.x * scale - at.0,
                place.top + point.y * scale - at.1,
            );
        }
        self.clamp_scroll();
    }

    /// Takes the shell's drawing of `page` at `dpi`.
    pub fn drawn(&mut self, page: usize, dpi: u32) {
        self.drawings.take(page, dpi);
    }

    /// Forgets the drawings that the shell was asked for and has not given, so that the next
    /// frame asks for them again, as after the shell restarted its worker.
    pub fn forget_requests(&mut self) {
        self.drawings.forget_asked();
    }

    /// Takes the text map of `page` (`f_office_wasm::Document::text_map`), for the hit test and
    /// the boxes of the selection and of the matches on it.
    pub fn set_page_text(&mut self, page: usize, lines: &[TextLine]) {
        self.texts.set_page(page, lines);
    }

    /// Whether the shell gave the text map of `page`.
    #[must_use]
    pub fn has_page_text(&self, page: usize) -> bool {
        self.texts.has_page(page)
    }

    /// Forgets the text map of every page and keeps the pages' drawings, for a shell that gave a
    /// running story's text whole ([`Viewer::set_story_text`]) from a layout whose paragraphs the
    /// text maps that it gave before may number otherwise, such as the maps of pages after
    /// paragraphs that an edit added, which the layout did not change; the shell then gives the
    /// pages' text maps again from that layout.
    pub fn forget_page_text(&mut self) {
        self.texts.forget_pages();
    }

    /// Takes the story text of `story` (`f_office_wasm::Document::story_text`), for the
    /// selection's units, copy and search.
    pub fn set_story_text(&mut self, story: TextStory, paragraphs: Vec<StoryParagraph>) {
        self.texts.set_story(story, paragraphs);
    }

    /// Replaces `range` of `story`'s paragraphs in place with `replacement` in `O(changed)` time.
    /// When the paragraph count changes, it gives the later paragraphs of the body in
    /// `container`, the address steps of the body (none) or of the cell whose paragraph count
    /// the splice changes, the paragraph steps that follow from the change, and moves the
    /// paragraphs of the given text maps' lines of `story` after `range`. Returns `false` if
    /// `story` has not been set or `range` is out of bounds.
    pub fn splice_story_text(
        &mut self,
        story: TextStory,
        range: Range<usize>,
        replacement: Vec<StoryParagraph>,
        container: &[AddressStep],
    ) -> bool {
        self.texts
            .splice_story(story, range, replacement, container)
    }

    /// Number of stored paragraphs in `story`, or `0` if `story` has not been given.
    #[must_use]
    pub fn story_paragraph_count(&self, story: TextStory) -> usize {
        self.texts.story_len(story)
    }

    /// Takes the word segmenter of a double click, with or without dictionaries.
    pub fn set_words(&mut self, words: Words) {
        self.texts.set_words(words);
    }

    /// Whether the story text that the shell gave holds a script whose words only a dictionary
    /// finds, such as Chinese, Japanese or Thai, and the viewer's words have no dictionaries:
    /// then the shell gives it [`Words::with_dictionaries`] when it can.
    #[must_use]
    pub const fn needs_dictionaries(&self) -> bool {
        self.texts.needs_dictionaries()
    }

    /// The reading text of `page` ([`ReadingParagraph`]): the parts of its paragraphs that lie on
    /// it, in reading order, each heading of the outline with its level in the outline. Empty for a
    /// page whose text map the shell has not given.
    #[must_use]
    pub fn reading_text(&self, page: usize) -> Vec<ReadingParagraph> {
        self.texts.reading(page, |paragraph| {
            let address = paragraph.head.address.as_ref()?;
            self.outline
                .iter()
                .find(|entry| entry.address == *address)
                .map(|entry| entry.level)
        })
    }

    /// The pages near the viewport, which the next frame shows: the shell gives their text
    /// maps before it asks for the frame.
    #[must_use]
    pub fn near(&self) -> Vec<usize> {
        self.near_pages(&self.places())
    }

    /// Whether the point `at` of the viewport lies on a line of text, where the shell shows the
    /// text cursor.
    #[must_use]
    pub fn over_text(&self, at: (f64, f64)) -> bool {
        self.page_point(at)
            .is_some_and(|point| self.texts.over_line(point.page, (point.x, point.y)))
    }

    /// The innermost hyperlink of the text under the point `at` of the viewport, whose tooltip
    /// the shell shows and which it follows on Ctrl+click (Cmd+click on a Mac). None away from
    /// the text, and over text that no link holds.
    #[must_use]
    pub fn link_at(&self, at: (f64, f64)) -> Option<&StoryLink> {
        let point = self.page_point(at)?;
        self.texts.link_at(point.page, (point.x, point.y))
    }

    /// The line of a table's grid in the body nearest to the point `at` of the viewport, within
    /// `reach` pixels of it, which the pointer can take and drag ([`TableLine`]). None away
    /// from the tables, and for a table whose row splits between pages on that page.
    #[must_use]
    pub fn table_line_at(&self, at: (f64, f64), reach: f64) -> Option<TableLine> {
        let point = self.page_point(at)?;
        let scale = self.zoom_factor() * PIXELS_PER_POINT;
        (self.texts).table_line_at(point.page, (point.x, point.y), reach / scale)
    }

    /// The width of the cell of the body's tables that holds `place`, and the height of its row
    /// by the row's height rule (`w:trHeight`), in points: the height that the [`TableLine`]
    /// below the row sets where it lies, and none for a cell of a merged region over more rows.
    /// None away from the body's tables, before the shell gave the text map of the cell's page,
    /// and in a row that splits between pages.
    #[must_use]
    pub fn cell_size(&self, place: TextPlace) -> Option<(f64, Option<f64>)> {
        self.texts.cell_size(place)
    }

    /// The hyperlinks of `page` ([`PageLink`]) in the reading order of its text map, with their
    /// boxes in points of the page, which the shell's keys move through. Empty for a page whose
    /// text map the shell has not given.
    #[must_use]
    pub fn page_links(&self, page: usize) -> Vec<PageLink> {
        self.texts.page_links(page)
    }

    /// The width and the height of page `page` in points; none for a page that does not exist.
    #[must_use]
    pub fn page_size(&self, page: usize) -> Option<(f64, f64)> {
        self.sizes.get(page).copied()
    }

    /// The place where the bookmark `name` starts, with the address of its paragraph, in the
    /// story texts that the shell gave. None when none of them holds it.
    #[must_use]
    pub fn bookmark(&self, name: &str) -> Option<(TextPlace, Option<&Address>)> {
        self.texts.bookmark(name)
    }

    /// Whether the text map of page `page` holds a line of the paragraph of `place`.
    #[must_use]
    pub fn has_paragraph(&self, page: usize, place: TextPlace) -> bool {
        self.texts.has_paragraph(page, place)
    }

    /// Scrolls so that the line on page `page` that holds `place` stands a gap below the
    /// viewport's top, as far as the scroll area lets it, as [`Viewer::go_to_heading`] puts a
    /// heading. Returns whether it scrolled: it changes nothing while the viewer lacks the
    /// page's text map, or when the page holds no line of the place.
    pub fn go_to_text(&mut self, page: usize, place: TextPlace) -> bool {
        let Some(page_top) = self.places().pages.get(page).map(|at| at.top) else {
            return false;
        };
        let Some(top) = self.texts.place_top(page, place) else {
            return false;
        };
        let top = page_top + top * self.zoom_factor() * PIXELS_PER_POINT;
        self.scroll_to(self.scroll.0, top - GAP);
        self.chosen_heading = None;
        true
    }

    /// Starts a selection at the point `x`, `y` of the viewport for a press that selects by
    /// `unit` ([`Viewer::pointer`] decides it with [`Unit::of_press`]): it selects the range of
    /// the unit there, or with `extend` moves the focus of the selection there. A press away
    /// from the text clears the selection.
    pub(crate) fn pointer_down(&mut self, (x, y): (f64, f64), unit: Unit, extend: bool) {
        self.goal_x = None;
        let kept = self.selection.filter(|_| extend);
        // Word keeps a click in the part of the document that the insertion point lies in, the
        // main document or the headers and footers, and a double click goes to the other.
        let reach = match (kept, unit) {
            (Some((anchor, _)), _) => Reach::Story(anchor.story),
            (None, Unit::Grapheme | Unit::Sentence) => Reach::Part,
            (None, Unit::Word | Unit::Paragraph) => Reach::Any,
        };
        let place = self.text_place((x, y), reach);
        let Some(place) = place else {
            if !self.caret_mode {
                self.selection = kept;
            }
            self.press = None;
            return;
        };
        let (unit, anchor) = if let Some((anchor, _)) = kept {
            (Unit::Grapheme, (anchor, anchor))
        } else {
            (unit, self.unit_places(place, unit))
        };
        self.pressed_story = place.story;
        self.press = Some(Press {
            unit,
            anchor,
            pointer: (x, y),
        });
        self.select_to(anchor, place, unit);
    }

    /// Moves the focus of the selection that a press started to the point `x`, `y` of the
    /// viewport, by the press's unit. Over another story, the focus stops at the edge of the
    /// anchor's story.
    pub(crate) fn pointer_move(&mut self, x: f64, y: f64) {
        let Some(press) = self.press.as_mut() else {
            return;
        };
        press.pointer = (x, y);
        let press = *press;
        if let Some(place) = self.text_place((x, y), Reach::Story(press.anchor.0.story)) {
            self.select_to(press.anchor, place, press.unit);
        }
    }

    /// Ends the selection that a press started.
    pub(crate) fn pointer_up(&mut self) {
        self.press = None;
    }

    /// While a press drags near the viewport's top or bottom edge, scrolls by an amount that
    /// grows with the pointer's depth into the edge and with the `elapsed` milliseconds since
    /// the last call, and moves the focus as [`Viewer::pointer_move`] does. Returns whether it
    /// scrolled.
    pub(crate) fn drag_scroll(&mut self, elapsed: f64) -> bool {
        let Some(press) = self.press else {
            return false;
        };
        let (x, y) = press.pointer;
        let bottom = self.viewport.1 - DRAG_EDGE;
        let depth = (y - DRAG_EDGE).min(0.0) + (y - bottom).max(0.0);
        let speed = depth.clamp(-DRAG_DEPTH, DRAG_DEPTH) / DRAG_EDGE * DRAG_SPEED;
        let before = self.scroll;
        self.scroll_to(self.scroll.0, self.scroll.1 + speed * elapsed.max(0.0));
        self.pointer_move(x, y);
        self.scroll != before
    }

    /// Selects the whole story of the last press, which is the body before any press.
    pub fn select_all(&mut self) {
        self.selection = Some(self.texts.story_range(self.pressed_story).places());
    }

    /// Clears the selection.
    pub fn clear_selection(&mut self) {
        self.selection = None;
        self.press = None;
        self.goal_x = None;
    }

    /// Enables or disables caret mode, where clicking places a collapsed caret instead of
    /// clearing the selection.
    pub const fn set_caret_mode(&mut self, enabled: bool) {
        self.caret_mode = enabled;
    }

    /// Whether caret mode is enabled.
    #[must_use]
    pub const fn caret_mode(&self) -> bool {
        self.caret_mode
    }

    /// Sets the active selection or collapsed caret from a [`TextRange`], or clears it with
    /// `None`.
    pub fn set_selection(&mut self, range: Option<TextRange>) {
        self.press = None;
        self.goal_x = None;
        self.selection = range.map(|r| {
            self.pressed_story = r.story;
            let anchor = TextPlace {
                story: r.story,
                at: r.start,
                line_end: false,
            };
            let focus = TextPlace {
                story: r.story,
                at: r.end,
                line_end: false,
            };
            (anchor, focus)
        });
    }

    /// Sets the active directional selection `(anchor, focus)`, preserving wrap affinity.
    pub fn set_selection_places(&mut self, places: Option<(TextPlace, TextPlace)>) {
        self.press = None;
        self.goal_x = None;
        if let Some((anchor, _)) = places {
            self.pressed_story = anchor.story;
        }
        self.selection = places;
    }

    /// The place that a single press at `point` (in typographic points relative to `page`'s
    /// top-left corner) lands on: the nearest among the lines of the **Press part** of the last
    /// press or the selection.
    #[must_use]
    pub fn text_place_at(&self, page: usize, point: (f64, f64)) -> Option<TextPlace> {
        self.page_place(page, point, Reach::Part)
    }

    /// Hit-tests `point` (in typographic points relative to `page`'s top-left corner) constrained
    /// to `story`.
    #[must_use]
    pub fn text_place_at_in_story(
        &self,
        page: usize,
        point: (f64, f64),
        story: TextStory,
    ) -> Option<TextPlace> {
        self.texts.hit(page, point, Some(story))
    }

    /// Moves the caret (or extends the selection when `extend` is true) by `motion`.
    ///
    /// Preserves the horizontal goal coordinate across consecutive vertical line moves. Returns
    /// `true` when the selection changed.
    pub fn move_caret(&mut self, motion: CaretMove, extend: bool) -> bool {
        let Some((anchor, focus)) = self.selection else {
            return false;
        };
        if !extend
            && anchor.at != focus.at
            && matches!(motion, CaretMove::GraphemeLeft | CaretMove::GraphemeRight)
        {
            self.goal_x = None;
            let target = if motion == CaretMove::GraphemeLeft {
                if anchor.at <= focus.at { anchor } else { focus }
            } else if anchor.at >= focus.at {
                anchor
            } else {
                focus
            };
            self.selection = Some((target, target));
            return true;
        }
        let page_jump = self.page_jump_metrics(motion);
        let next_focus = self.texts.move_place(
            focus,
            motion,
            &mut self.goal_x,
            page_jump
                .as_ref()
                .map(|(tops, step)| (tops.as_slice(), *step)),
        );
        let next = if extend {
            (anchor, next_focus)
        } else {
            (next_focus, next_focus)
        };
        let changed = self.selection != Some(next);
        self.selection = Some(next);
        changed
    }

    /// Cumulative page top coordinates and viewport step in points for `PageUp`/`PageDown`.
    fn page_jump_metrics(&self, motion: CaretMove) -> Option<(Vec<f64>, f64)> {
        if !matches!(motion, CaretMove::PageUp | CaretMove::PageDown) {
            return None;
        }
        let mut y = 0.0;
        let tops = self
            .sizes
            .iter()
            .map(|(_, h)| {
                let top = y;
                y += *h;
                top
            })
            .collect();
        let step_pt = (self.viewport.1 / (self.zoom_factor() * PIXELS_PER_POINT)).max(72.0);
        Some((tops, step_pt))
    }

    /// The selection's anchor and focus, none without a selection.
    #[must_use]
    pub const fn selection(&self) -> Option<(TextPlace, TextPlace)> {
        self.selection
    }

    /// The selected text, as a copy gives it ([`Viewer::set_story_text`]): paragraphs end with
    /// a line break, the cells of a table row are separated by a tab, and a soft wrap adds
    /// nothing. Empty without a selection.
    #[must_use]
    pub fn selected_text(&self) -> String {
        self.selected()
            .map_or_else(String::new, |range| self.texts.text(range))
    }

    /// The places of the range of `unit` that holds `place`.
    fn unit_places(&self, place: TextPlace, unit: Unit) -> (TextPlace, TextPlace) {
        let (start, end) = self.texts.unit_range(place, unit);
        let at = |at| TextPlace {
            story: place.story,
            at,
            line_end: false,
        };
        match unit {
            Unit::Grapheme => (place, place),
            Unit::Word | Unit::Sentence | Unit::Paragraph => (at(start), at(end)),
        }
    }

    /// Selects from the range `anchor` where a press began to the range of `unit` that holds
    /// `place`: the anchor's far end stays, and the focus goes to the far end of the other.
    fn select_to(&mut self, anchor: (TextPlace, TextPlace), place: TextPlace, unit: Unit) {
        let focus = self.unit_places(place, unit);
        self.selection = Some(if focus.0.at < anchor.0.at {
            (anchor.1, focus.0)
        } else {
            (anchor.0, focus.1)
        });
    }

    /// Searches the story text that the shell gave for `query`, with Unicode full case
    /// folding, makes its first match from the current page on the current one and scrolls to
    /// it, and returns the number of matches. The matches are in the reading order of the pages
    /// whose text map the shell gave, and a match on another page comes after them.
    pub fn find(&mut self, query: &str) -> usize {
        self.matches = self.texts.find(query);
        let page = self.current_page();
        let from_here = self
            .matches
            .iter()
            .position(|found| found.page.is_some_and(|at| at >= page));
        let first = (!self.matches.is_empty()).then_some(0);
        self.current_match = from_here.or(first);
        self.show_current_match();
        self.matches.len()
    }

    /// Makes the next match the current one, after the last the first, and scrolls to it.
    pub fn find_next(&mut self) {
        let count = self.matches.len().max(1);
        self.current_match = self.current_match.map(|at| (at + 1) % count);
        self.show_current_match();
    }

    /// Makes the match before the current one current, before the first the last, and scrolls
    /// to it.
    pub fn find_previous(&mut self) {
        let count = self.matches.len().max(1);
        self.current_match = self.current_match.map(|at| (at + count - 1) % count);
        self.show_current_match();
    }

    /// What the shell shows now. It asks for the drawings that the near pages lack at the
    /// resolution of the zoom, and drops the farthest drawings over the budget, except during a
    /// zoom gesture.
    pub fn frame(&mut self) -> Frame {
        let places = self.places();
        let zoom = self.zoom_factor();
        let near = self.near_pages(&places);
        let (draw, drop) = if self.gesture.is_some() {
            (Vec::new(), Vec::new())
        } else {
            self.ask_and_drop(&places, &near, zoom)
        };
        let mut pages: Vec<ShownPage> = near
            .iter()
            .filter_map(|&index| {
                Some(ShownPage {
                    index,
                    place: *places.pages.get(index)?,
                    drawn: self.drawings.drawn(index),
                })
            })
            .collect();
        pages.sort_by_key(|page| page.index);
        let boxes = |range: TextRange| self.area_boxes(&places, zoom, range, &near);
        Frame {
            area: places.area,
            scroll: self.scroll,
            zoom,
            current_page: self.current_page(),
            current_heading: self.current_heading(),
            page_count: self.sizes.len(),
            pages,
            draw,
            drop,
            selection: self.selected().map_or_else(Vec::new, boxes),
            selection_ends: self.selection_ends(&places, zoom, &near),
            caret: self.collapsed_caret(&places, zoom, &near),
            matches: self
                .matches
                .iter()
                .map(|found| {
                    let shown = found
                        .page
                        .is_some_and(|page| near.contains(&page) || near.contains(&(page + 1)));
                    if shown {
                        boxes(found.range)
                    } else {
                        Vec::new()
                    }
                })
                .collect(),
            current_match: self.current_match,
            highlights: self.shown_highlights(&places, zoom, &near),
            place: self.place(),
            needs_dictionaries: self.needs_dictionaries(),
        }
    }

    /// The drawings that the near pages lack at `zoom`, and the drawings to drop.
    fn ask_and_drop(
        &mut self,
        places: &Places,
        near: &[usize],
        zoom: f64,
    ) -> (Vec<DrawRequest>, Vec<usize>) {
        let middle = self.scroll.1 + self.viewport.1 / 2.0;
        let draw = self.drawings.ask(near, self.dpi(zoom));
        let mut order: Vec<usize> = (0..self.sizes.len()).collect();
        order.sort_by(|a, b| distance(places, *a, middle).total_cmp(&distance(places, *b, middle)));
        let drop = self.drawings.drop_over_budget(&order, near);
        (draw, drop)
    }

    /// The index of the page that holds the viewport's middle.
    #[must_use]
    pub fn current_page(&self) -> usize {
        self.places().page_at(self.scroll.1 + self.viewport.1 / 2.0)
    }

    fn places(&self) -> Places {
        places(&self.sizes, self.zoom_factor(), self.viewport.0)
    }

    /// The pages that meet the viewport or lie within one viewport's height above or below it,
    /// nearest to the viewport's middle first.
    fn near_pages(&self, places: &Places) -> Vec<usize> {
        let (top, height) = (self.scroll.1, self.viewport.1);
        let (from, to) = (top - height, top + 2.0 * height);
        let mut near: Vec<usize> = places
            .pages
            .iter()
            .enumerate()
            .filter(|(_, place)| place.bottom() > from && place.top < to)
            .map(|(index, _)| index)
            .collect();
        let middle = top + height / 2.0;
        near.sort_by(|a, b| distance(places, *a, middle).total_cmp(&distance(places, *b, middle)));
        near
    }

    /// The resolution of a drawing at `zoom` on the device: device pixels per inch.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a zoom of the steps on a real screen gives a small positive resolution"
    )]
    fn dpi(&self, zoom: f64) -> u32 {
        (zoom * 96.0 * self.device_pixel_ratio).round().max(1.0) as u32
    }

    fn clamp_scroll(&mut self) {
        let area = self.places().area;
        let most = (
            (area.0 - self.viewport.0).max(0.0),
            (area.1 - self.viewport.1).max(0.0),
        );
        self.scroll = (
            self.scroll.0.clamp(0.0, most.0),
            self.scroll.1.clamp(0.0, most.1),
        );
    }

    /// The text place nearest to the point `at` of the viewport, on the page at its height,
    /// among the lines of the stories that `reach` names.
    fn text_place(&self, at: (f64, f64), reach: Reach) -> Option<TextPlace> {
        let point = self.page_point(at)?;
        self.page_place(point.page, (point.x, point.y), reach)
    }

    /// The text place nearest to the point `at` in points of page `page`, among the lines of
    /// the stories that `reach` names.
    fn page_place(&self, page: usize, at: (f64, f64), reach: Reach) -> Option<TextPlace> {
        match reach {
            Reach::Story(story) => self.texts.hit_in_story(page, at, story),
            Reach::Part => {
                let part = in_headers_and_footers(self.pressed_story);
                (self.texts).hit_where(page, at, |story| in_headers_and_footers(story) == part)
            }
            Reach::Any => self.texts.hit(page, at, None),
        }
    }

    fn selected(&self) -> Option<TextRange> {
        let (anchor, focus) = self.selection?;
        TextRange::between(anchor, focus).filter(|range| !range.is_empty())
    }

    /// The middle of the caret of the selection's start, when `start` is set, or of its end, as
    /// a point of the viewport, none when it lies on no page near the viewport.
    pub(crate) fn end_point(&self, start: bool) -> Option<(f64, f64)> {
        let places = self.places();
        let near = self.near_pages(&places);
        let [first, last] = self.selection_ends(&places, self.zoom_factor(), &near);
        let caret = if start { first } else { last }?;
        Some((
            caret.left - self.scroll.0,
            caret.top + caret.height / 2.0 - self.scroll.1,
        ))
    }

    /// The carets of the selection's start and end on the pages of `pages` in the scroll area.
    fn selection_ends(&self, places: &Places, zoom: f64, pages: &[usize]) -> [Option<Rect>; 2] {
        let Some(range) = self.selected() else {
            return [None, None];
        };
        let caret = |offset, at_end| {
            let found = self
                .texts
                .caret(range.story, offset, at_end, |page| pages.contains(&page))?;
            area_rect(places, zoom, found)
        };
        [caret(range.start, false), caret(range.end, true)]
    }

    /// The collapsed caret box in scroll-area CSS pixels when `self.selection` is collapsed.
    fn collapsed_caret(&self, places: &Places, zoom: f64, pages: &[usize]) -> Option<Rect> {
        let (anchor, focus) = self.selection?;
        if anchor.at != focus.at || anchor.story != focus.story {
            return None;
        }
        let found = self
            .texts
            .caret(focus.story, focus.at, focus.line_end, |page| {
                pages.contains(&page)
            })?;
        area_rect(places, zoom, found)
    }

    /// The boxes of `range` on the pages near the viewport, in scroll-area CSS pixels.
    #[must_use]
    pub fn range_boxes(&self, range: TextRange) -> Vec<Rect> {
        let zoom = self.zoom_factor();
        let places = self.places();
        let near = self.near_pages(&places);
        self.area_boxes(&places, zoom, range, &near)
    }

    /// The boxes of `range` on the pages of `pages` in the scroll area.
    fn area_boxes(
        &self,
        places: &Places,
        zoom: f64,
        range: TextRange,
        pages: &[usize],
    ) -> Vec<Rect> {
        self.texts
            .boxes(range, |page| pages.contains(&page))
            .into_iter()
            .filter_map(|found| area_rect(places, zoom, found))
            .collect()
    }

    /// Caller-supplied highlight boxes whose pages are in `near`, scaled into scroll-area CSS px.
    fn shown_highlights(&self, places: &Places, zoom: f64, near: &[usize]) -> Vec<ShownHighlight> {
        let scale = zoom * PIXELS_PER_POINT;
        let mut out = Vec::new();
        for item in &self.highlights {
            if !near.contains(&item.page) {
                continue;
            }
            let Some(page_box) = places.pages.get(item.page) else {
                continue;
            };
            for r in &item.rects {
                out.push(ShownHighlight {
                    id: item.id.clone(),
                    kind: item.kind.clone(),
                    color: item.color.clone(),
                    place: Rect {
                        left: page_box.left + r.left * scale,
                        top: page_box.top + r.top * scale,
                        width: r.width * scale,
                        height: r.height * scale,
                    },
                });
            }
        }
        out
    }

    /// Scrolls the current match into the viewport's middle, unless it is in the viewport.
    fn show_current_match(&mut self) {
        let Some(found) = self
            .current_match
            .and_then(|at| self.matches.get(at))
            .copied()
        else {
            return;
        };
        let places = self.places();
        let zoom = self.zoom_factor();
        let Some(page) = found.page else {
            return;
        };
        let boxes = self.area_boxes(&places, zoom, found.range, &[page]);
        let Some(first) = boxes.first().copied() else {
            return;
        };
        let (top, height) = (self.scroll.1, self.viewport.1);
        if first.top < top || first.bottom() > top + height {
            self.scroll_to(self.scroll.0, first.top - height / 2.0);
        }
    }
}

/// The box `found` of a page at `zoom` in the scroll area, none for a page that `places` lacks.
fn area_rect(places: &Places, zoom: f64, found: PageBox) -> Option<Rect> {
    let scale = zoom * PIXELS_PER_POINT;
    let place = places.pages.get(found.page)?;
    Some(Rect {
        left: place.left + found.left * scale,
        top: place.top + found.top * scale,
        width: found.width * scale,
        height: found.height * scale,
    })
}

/// How far the page `page` lies from the height `middle` of the scroll area: 0 for the page that
/// holds it.
fn distance(places: &Places, page: usize, middle: f64) -> f64 {
    places.pages.get(page).map_or(f64::INFINITY, |place| {
        (place.top - middle).max(middle - place.bottom()).max(0.0)
    })
}

#[cfg(test)]
mod tests;
