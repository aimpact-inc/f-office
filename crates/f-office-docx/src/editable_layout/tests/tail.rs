//! The tail reflow: a reflow that pauses past the viewport horizon, the steps that lay out the
//! paragraphs that wait, edits between them, and the pages that the engine reports as changed.

use super::*;
use crate::text_blocks::{Address, AddressStep};
use crate::text_map::{ParagraphHead, StoryParagraph, TextMap, TextStory};

/// A paragraph of a test document's body: its paragraph properties as markup (a `w:pPr` element
/// or nothing), the markup of the runs before its text (such as the run of a floating drawing,
/// or nothing) and the text of each of its runs, which keep their spaces. The session's edits
/// change it as an editor changes the paragraph, and its markup is what the engine and a layout
/// from scratch read.
#[derive(Clone, Debug, Default)]
struct Paragraph {
    properties: String,
    lead: String,
    runs: Vec<String>,
}

impl Paragraph {
    /// The paragraph of the paragraph properties `properties` and of runs of the texts `runs`.
    fn new(properties: &str, runs: &[&str]) -> Self {
        Self {
            properties: properties.to_owned(),
            lead: String::new(),
            runs: runs.iter().map(|&text| text.to_owned()).collect(),
        }
    }

    /// The paragraph's markup.
    fn markup(&self) -> String {
        let runs: String = (self.runs.iter())
            .map(|text| [r#"<w:r><w:t xml:space="preserve">"#, text, "</w:t></w:r>"].concat())
            .collect();
        format!("<w:p>{}{}{runs}</w:p>", self.properties, self.lead)
    }

    /// Types `text` at the start of the paragraph's first run.
    fn type_at_start(&mut self, text: &str) {
        match self.runs.first_mut() {
            Some(first) => first.insert_str(0, text),
            None => self.runs.push(text.to_owned()),
        }
    }

    /// The two paragraphs that Enter after `offset` bytes of the text makes: both keep the
    /// paragraph's properties, the first keeps the runs before the text, and the run that holds
    /// the place gives its text before the place to the first and the rest to the second.
    fn split(&self, offset: usize) -> (Self, Self) {
        let mut after = Self::new(&self.properties, &[]);
        let mut before = Self {
            lead: self.lead.clone(),
            ..after.clone()
        };
        let mut left = offset;
        for run in &self.runs {
            let (head, tail) = run.split_at(left.min(run.len()));
            left -= head.len();
            for (part, text) in [(&mut before, head), (&mut after, tail)] {
                if !text.is_empty() {
                    part.runs.push(text.to_owned());
                }
            }
        }
        (before, after)
    }
}

/// The markup of the paragraphs `body`, in order.
fn markup_of(body: &[Paragraph]) -> String {
    body.iter().map(Paragraph::markup).collect()
}

/// The paragraphs of a body of `count` paragraphs of [`multi_page_text`] each.
fn multi_page(count: usize) -> Vec<Paragraph> {
    (0..count)
        .map(|index| Paragraph::new("", &[&multi_page_text(index)]))
        .collect()
}

/// The paragraphs of a document, the engine that lays it out, and the copy of the engine's pages
/// that a caller keeps from the changed pages that the engine reports, as an editor keeps them.
struct Session {
    body: Vec<Paragraph>,
    document: fn(&str) -> Vec<u8>,
    engine: EditableLayoutEngine,
    fonts: FontDb,
    art: ArtPictures,
    told: Vec<Page>,
}

impl Session {
    /// The session of the document that `document` makes of the markup of the paragraphs
    /// `body`, whose engine lays out the whole document at its open and then through the
    /// viewport horizon `horizon`.
    fn open(body: Vec<Paragraph>, document: fn(&str) -> Vec<u8>, horizon: Option<usize>) -> Self {
        Self::open_with(body, document, (None, horizon))
    }

    /// The session of [`Self::open`] whose engine opens in steps through the page after
    /// `last_visible_page` and lays out through it as its horizon after.
    fn open_in_steps(
        body: Vec<Paragraph>,
        document: fn(&str) -> Vec<u8>,
        last_visible_page: usize,
    ) -> Self {
        Self::open_with(
            body,
            document,
            (Some(last_visible_page), Some(last_visible_page)),
        )
    }

    /// The session of the document that `document` makes of the markup of the paragraphs
    /// `body`, whose engine opens with the last visible page `opened` and then lays out through
    /// the viewport horizon `horizon`.
    fn open_with(
        body: Vec<Paragraph>,
        document: fn(&str) -> Vec<u8>,
        (opened, horizon): (Option<usize>, Option<usize>),
    ) -> Self {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let bytes = document(&markup_of(&body));
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), opened)
                .unwrap();
        engine.set_viewport_horizon(horizon);
        let told = engine.pages().to_vec();
        Self {
            body,
            document,
            engine,
            fonts,
            art,
            told,
        }
    }

    /// The document of the session's paragraphs as they are now.
    fn bytes(&self) -> Vec<u8> {
        (self.document)(&markup_of(&self.body))
    }

    /// Gives the engine the markup of the paragraphs `blocks` in place of the `removed`
    /// paragraphs from `blocks.start`.
    fn splice(&mut self, blocks: Range<usize>, removed: usize) -> IncrementalEditUpdate {
        let markups: Vec<String> = self.body[blocks.clone()]
            .iter()
            .map(Paragraph::markup)
            .collect();
        let update = self
            .engine
            .splice_body_paragraphs(blocks.start, removed, &markups, (&self.fonts, &self.art))
            .unwrap();
        self.told(update)
    }

    /// Splits paragraph `block` after `offset` characters, as Enter does.
    fn enter(&mut self, block: usize, offset: usize) -> IncrementalEditUpdate {
        let (before, after) = self.body[block].split(offset);
        self.body.splice(block..=block, [before, after]);
        self.splice(block..block + 2, 1)
    }

    /// Types `text` at the start of paragraph `block`.
    fn type_at(&mut self, block: usize, text: &str) -> IncrementalEditUpdate {
        self.body[block].type_at_start(text);
        let markup = self.body[block].markup();
        let update = self
            .engine
            .update_paragraph(block, &markup, (&self.fonts, &self.art))
            .unwrap();
        self.told(update)
    }

    /// Joins paragraph `block` to the paragraph before it, as Backspace at its start does.
    fn join_to_previous(&mut self, block: usize) -> IncrementalEditUpdate {
        let joined = self.body.remove(block);
        self.body[block - 1].runs.extend(joined.runs);
        self.splice(block - 1..block, 2)
    }

    /// Pastes `count` paragraphs of a word each at the start of paragraph `block`, as one splice
    /// of paragraph `block` into them and the rest of its text.
    fn paste_paragraphs(&mut self, block: usize, count: usize) -> IncrementalEditUpdate {
        let pasted = Paragraph::new(&self.body[block].properties, &["word "]);
        self.body.splice(block..block, vec![pasted; count]);
        self.splice(block..block + count + 1, 1)
    }

    fn step(&mut self, pages: usize) -> Option<IncrementalEditUpdate> {
        let update = self
            .engine
            .step_tail_reflow(pages, (&self.fonts, &self.art))?;
        Some(self.told(update))
    }

    /// Steps `pages` pages at a time until no paragraph and no page stamp waits, checking the
    /// engine's state after each step, and returns the number of steps.
    /// Steps `pages` at a time while paragraphs wait, and returns the steps.
    fn steps_through_tail(&mut self, pages: usize) -> usize {
        let mut steps = 0;
        while self.engine.has_pending_tail_reflow() {
            assert!(self.step(pages).is_some(), "a step while paragraphs wait");
            assert_coherent(&self.engine);
            steps += 1;
        }
        steps
    }

    fn steps_to_end(&mut self, pages: usize) -> usize {
        let mut steps = 0;
        while self.step(pages).is_some() {
            steps += 1;
            assert_coherent(&self.engine);
        }
        steps
    }

    fn flush(&mut self) -> IncrementalEditUpdate {
        let update = self
            .engine
            .flush_deferred_fields((&self.fonts, &self.art))
            .unwrap();
        self.told(update)
    }

    /// Takes the pages that `update` reports as changed into the caller's copy, with the pages
    /// past the copy's count, as the editor's viewport takes them.
    fn told(&mut self, update: IncrementalEditUpdate) -> IncrementalEditUpdate {
        let pages = self.engine.pages();
        let known = self.told.len().min(pages.len());
        self.told.truncate(known);
        self.told.extend(pages.iter().skip(known).cloned());
        for dirty in &update.dirty_pages {
            self.told[dirty.page] = pages[dirty.page].clone();
        }
        update
    }

    /// Checks that the engine's state is coherent, that the caller's copy holds each page that
    /// shows the document, and that each such page equals the page of a layout from scratch.
    fn assert_shown(&self) {
        assert_coherent(&self.engine);
        let shown = self
            .engine
            .pending_tail_page()
            .unwrap_or(self.engine.pages().len());
        for page in 0..shown {
            assert_eq!(
                self.told[page].items(),
                self.engine.pages()[page].items(),
                "page {page} changed and the engine did not report it"
            );
        }
        let fresh = cold_layout_of(&self.bytes(), &self.fonts, &self.art);
        assert!(shown <= fresh.list.pages().len());
        assert_first_pages_match(&self.engine, &fresh, shown);
    }

    /// Checks that the body's story text holds every paragraph with the text of a layout from
    /// scratch, also the paragraphs that wait, which lie on no page, and that a read of a
    /// paragraph from the pages that show the document counts them all.
    fn assert_story_complete(&self) {
        let fresh = cold_layout_of(&self.bytes(), &self.fonts, &self.art);
        let text_map = self.engine.text_map();
        let story = text_map.story(TextStory::Body);
        assert_eq!(story, fresh.text_map.story(TextStory::Body));
        let first_paragraph = Address::top(AddressStep::Paragraph(std::num::NonZeroUsize::MIN));
        let (count, read) = text_map.story_paragraphs_at(TextStory::Body, &[first_paragraph], &[0]);
        assert_eq!((count, read.len()), (story.len(), 1));
        let heads = body_heads(text_map);
        assert_eq!(
            heads,
            story
                .iter()
                .map(|paragraph| paragraph.head.clone())
                .collect::<Vec<_>>(),
            "the paragraph heads are those of the story text's paragraphs"
        );
        assert_eq!(
            heads,
            body_heads(&fresh.text_map),
            "the paragraph heads are those of a layout from scratch"
        );
        if let Some(waiting) = self.engine.pending_tail_block() {
            assert_eq!(
                text_map.story_first_pages(TextStory::Body, &[waiting]),
                [None],
                "paragraph {waiting} waits and lies on no page"
            );
        }
    }

    /// The paragraphs of the body's story text that wait, which lie on no page.
    fn waiting(&self) -> Vec<usize> {
        let text_map = self.engine.text_map();
        let all: Vec<usize> = (0..text_map.story(TextStory::Body).len()).collect();
        text_map
            .story_first_pages(TextStory::Body, &all)
            .iter()
            .zip(all)
            .filter_map(|(page, paragraph)| page.is_none().then_some(paragraph))
            .collect()
    }

    /// Checks that the body's story text holds every paragraph of a layout from scratch, that
    /// each paragraph on the pages that show the document has its text from that layout and each
    /// other paragraph either that text or its text in `before`, the story text of an earlier
    /// version, and returns how many have their text in `before`.
    fn paragraphs_with_text_before(&self, before: &[StoryParagraph]) -> usize {
        let first_waiting = self.engine.pending_tail_page();
        let fresh = cold_layout_of(&self.bytes(), &self.fonts, &self.art);
        let after = fresh.text_map.story(TextStory::Body);
        let text_map = self.engine.text_map();
        let story = text_map.story(TextStory::Body);
        assert_eq!(story.len(), after.len());
        let all: Vec<usize> = (0..story.len()).collect();
        let first_pages = text_map.story_first_pages(TextStory::Body, &all);
        let shows =
            |page: Option<(usize, _)>| page.is_some_and(|(page, _)| Some(page) < first_waiting);
        let mut with_text_before = 0;
        for (index, page) in first_pages.into_iter().enumerate() {
            let waits_with_text_before = !shows(page) && story[index] == before[index];
            if waits_with_text_before {
                with_text_before += 1;
            } else {
                assert_eq!(story[index], after[index], "paragraph {index}");
            }
        }
        with_text_before
    }

    /// Checks that no paragraph waits, that the caller's copy holds every page, and that the
    /// pages equal those of a layout from scratch.
    fn assert_cold(&self) {
        assert!(!self.engine.has_pending_tail_reflow());
        assert!(!self.engine.has_stale_page_stamps());
        assert_eq!(self.told.len(), self.engine.pages().len());
        self.assert_shown();
        assert_matches_layout_of(&self.engine, &self.bytes(), &self.fonts, &self.art);
    }
}

/// The paragraph heads of the body's story text of `text_map`.
fn body_heads(text_map: &TextMap) -> Vec<ParagraphHead> {
    text_map
        .story_heads()
        .into_iter()
        .find_map(|(story, heads)| (story == TextStory::Body).then_some(heads))
        .unwrap_or_default()
}

/// Checks that the places of the engine's page checkpoints never go back from one page to the
/// next, so that a search among them may halve.
pub(super) fn assert_checkpoints_in_order(engine: &EditableLayoutEngine) {
    assert!(
        engine
            .checkpoints
            .to_vec()
            .windows(2)
            .all(|pair| pair[0].place() <= pair[1].place()),
        "the places of the page checkpoints never go back"
    );
}

/// Checks the engine's state while paragraphs may wait: a checkpoint for each page, a slot place
/// for each block, every text map line and slot on a page that exists, and the first page that
/// waits among the pages.
pub(super) fn assert_coherent(engine: &EditableLayoutEngine) {
    let pages = engine.pages().len();
    assert_eq!(
        engine.checkpoints.len(),
        pages,
        "one checkpoint for each page"
    );
    assert_eq!(engine.slots.len(), engine.parsed.body.blocks.len());
    assert_checkpoints_in_order(engine);
    let last_line_page = engine.text_map().line_pages().max();
    assert!(
        last_line_page.is_none_or(|page| page < pages),
        "a text map line on page {last_line_page:?} of {pages}"
    );
    for slot in engine.slots.to_vec().iter().flatten() {
        assert!(slot.start_page <= slot.page && slot.page < pages);
        let items = engine.pages()[slot.page].items().len();
        assert!(slot.fast_bailout.is_some() || slot.items_range.end <= items);
    }
    // A first page whose layout waits past the last page starts an unlaid tail.
    assert!(
        engine
            .pending_tail_page()
            .is_none_or(|page| page < pages || (page == pages && engine.has_unlaid_tail()))
    );
}

/// The paragraph properties of a paragraph with a page break before it.
const BREAK_BEFORE: &str = "<w:pPr><w:pageBreakBefore/></w:pPr>";

/// The body of a document of `count` paragraphs of a few words, each of the paragraphs whose
/// index `breaks` names starting with a page break before it.
fn short_paragraphs(count: usize, breaks: impl Fn(usize) -> bool) -> Vec<Paragraph> {
    (0..count)
        .map(|i| {
            let properties = if breaks(i) { BREAK_BEFORE } else { "" };
            Paragraph::new(
                properties,
                &[&format!("Line {i}: words to fill the pages.")],
            )
        })
        .collect()
}

/// With the horizon on the second page, an Enter at the top of a long document lays out its
/// first three pages and pauses, and steps of two pages lay out the rest, with each page before
/// the first that waits equal to that of a layout from scratch after each step.
#[test]
fn a_paused_reflow_steps_to_the_layout_from_scratch() {
    let mut session = Session::open(multi_page(400), docx_of_body, Some(1));
    assert!(session.engine.pages().len() >= 10);
    let update = session.enter(0, 9);
    assert_eq!(update.reflowed_pages, 3, "{update:?}");
    assert_eq!(session.engine.pending_tail_page(), Some(3));
    session.assert_shown();
    let mut steps = 0;
    while session.step(2).is_some() {
        steps += 1;
        session.assert_shown();
    }
    assert!(steps >= 3, "{steps} steps");
    session.assert_cold();
}

/// While paragraphs wait after an Enter at the top, the body's story text keeps them from their
/// last layout: after the Enter and after each step of a page, it holds every paragraph of the
/// document with its text, and the paragraph heads are those of its paragraphs and of a layout
/// from scratch. The Enter and each step report the blocks that they laid out: from their first
/// block through the block before the first that waits after them, among them each paragraph
/// that no longer waits and the paragraphs of the cached pages that they laid out again.
#[test]
fn the_body_story_keeps_the_paragraphs_that_wait() {
    let mut session = Session::open(multi_page(400), docx_of_body, Some(0));
    let update = session.enter(0, 9);
    let first_waiting = session.engine.pending_tail_block();
    assert_eq!(
        Some(update.laid_out_blocks.end),
        first_waiting,
        "the Enter lays out the blocks before the first that waits"
    );
    assert_eq!(update.laid_out_blocks.start, 0);
    session.assert_story_complete();
    loop {
        let waited = session.waiting();
        let first = session.engine.pending_tail_block();
        let Some(update) = session.step(1) else {
            break;
        };
        let still = session.waiting();
        let blocks = update.laid_out_blocks;
        assert_eq!(
            Some(blocks.start),
            first,
            "a step lays out from the first block that waits"
        );
        assert!(
            waited
                .iter()
                .filter(|paragraph| !still.contains(paragraph))
                .all(|paragraph| blocks.contains(paragraph)),
            "a step reports each paragraph that no longer waits after it: {blocks:?}"
        );
        if let Some(next) = session.engine.pending_tail_block() {
            assert_eq!(
                blocks.end, next,
                "a step lays out the blocks before the first that waits after it"
            );
        }
        session.assert_shown();
        session.assert_story_complete();
    }
    session.assert_cold();
}

/// A paste of paragraphs past the page after the horizon lays out each pasted paragraph before
/// the reflow pauses, so that each paragraph that waits has the lines of an earlier layout.
#[test]
fn a_reflow_pauses_only_after_the_pasted_paragraphs() {
    let mut session = Session::open(multi_page(400), docx_of_body, Some(0));
    let update = session.paste_paragraphs(0, 200);
    let resume = session.engine.pending_tail_block();
    assert!(
        resume.is_some_and(|block| block > 200),
        "{resume:?} {update:?}"
    );
    session.assert_shown();
    session.assert_story_complete();
    session.steps_to_end(2);
    session.assert_cold();
}

/// A change of the properties of every paragraph that keeps each paragraph, as a bold of the
/// whole document does, lays out the pages through the page after the horizon and pauses: the
/// paragraphs after wait with the lines of their layout before the change, the body's story text
/// keeps every paragraph with its text, and the steps lay out the rest to the layout from scratch.
#[test]
fn a_change_of_every_paragraph_pauses_after_the_horizon() {
    let mut session = Session::open(multi_page(400), docx_of_body, Some(1));
    let pages = session.engine.pages().len();
    assert!(pages >= 10, "{pages} pages");
    let count = session.body.len();
    for paragraph in &mut session.body {
        paragraph.properties = r#"<w:pPr><w:spacing w:after="240"/></w:pPr>"#.to_owned();
    }
    let update = session.splice(0..count, count);
    assert!(update.reflowed_pages <= 4, "{update:?}");
    assert!(session.engine.pending_tail_page().is_some(), "{update:?}");
    session.assert_shown();
    session.assert_story_complete();
    assert!(session.steps_to_end(3) >= 2);
    session.assert_cold();
}

/// A change of the text of every paragraph, as a replacement of every match of a word, pauses
/// after the horizon too: the paragraphs on the pages that show the document have their new
/// text, each other paragraph keeps the text of its layout before the change until a step lays
/// it out, and the steps lay out the rest to the layout from scratch.
#[test]
fn a_paragraph_whose_text_changed_waits_with_its_text_before() {
    let mut session = Session::open(multi_page(400), docx_of_body, Some(1));
    let before = session.engine.text_map().story(TextStory::Body);
    let count = session.body.len();
    for paragraph in &mut session.body {
        paragraph.type_at_start("New ");
    }
    let update = session.splice(0..count, count);
    assert!(session.engine.pending_tail_page().is_some(), "{update:?}");
    session.assert_shown();
    assert!(session.paragraphs_with_text_before(&before) > 0);
    session.steps_to_end(3);
    session.assert_cold();
    session.assert_story_complete();
}

/// Enters, typing and a join between the steps, on the pages that show the document and past
/// them, give the pages of a layout from scratch once the paragraphs that wait are laid out.
#[test]
fn edits_between_steps_give_the_layout_from_scratch() {
    let mut session = Session::open(multi_page(400), docx_of_body, Some(1));
    session.enter(0, 9);
    session.step(2);
    session.enter(3, 0);
    session.assert_shown();
    session.type_at(1, "x");
    session.assert_shown();
    session.type_at(10, &"Words that wrap onto more lines. ".repeat(6));
    session.assert_shown();
    session.join_to_previous(20);
    session.assert_shown();
    session.type_at(300, "Typed past the pages that show the document. ");
    session.assert_shown();
    session.enter(350, 4);
    session.assert_shown();
    session.steps_to_end(3);
    session.assert_cold();
}

/// Laying out through a page past those that show the document, as before a scroll to it, makes
/// each page through it show the document, and the flush of the deferred fields lays out the
/// rest.
#[test]
fn a_jump_and_a_flush_lay_out_the_paragraphs_that_wait() {
    let mut session = Session::open(multi_page(400), docx_of_body, Some(0));
    session.enter(0, 9);
    let update = session
        .engine
        .reflow_through_page(6, (&session.fonts, &session.art))
        .unwrap();
    session.told(update);
    assert!(
        session
            .engine
            .pending_tail_page()
            .is_none_or(|page| page > 6)
    );
    session.assert_shown();
    session.flush();
    session.assert_cold();
}

/// An edit that adds pages to a document whose footer shows the page count, with the horizon on
/// the first page, leaves each page that a reflow laid out with the count of that reflow while
/// paragraphs wait; once none waits, the steps lay out again the pages whose footers show
/// another count, which gives the layout from scratch with no fields to flush.
#[test]
fn the_footers_show_the_page_count_once_no_paragraph_waits() {
    let body = short_paragraphs(150, |_| false);
    let mut session = Session::open(
        body,
        |body| docx_with_footer_field(body, "NUMPAGES"),
        Some(0),
    );
    let pages = session.engine.pages().len();
    let update = session.type_at(0, &"Words that wrap onto many more lines. ".repeat(40));
    assert!(session.engine.has_pending_tail_reflow(), "{update:?}");
    assert!(session.steps_to_end(1) >= 2);
    assert!(session.engine.pages().len() > pages);
    assert!(!session.engine.deferred_fields_dirty());
    session.assert_cold();
}

/// A reflow without a horizon that adds a page and converges keeps the cached pages after it,
/// whose footers show the page numbers from before; the steps lay out those pages again, which
/// gives the layout from scratch with no fields to flush.
#[test]
fn the_footers_of_the_pages_that_moved_show_their_new_page_numbers() {
    let body = short_paragraphs(120, |i| i > 0 && i % 20 == 0);
    let mut session = Session::open(body, |body| docx_with_footer_field(body, "PAGE"), None);
    let update = session.type_at(1, &"Words that wrap onto many more lines. ".repeat(60));
    assert!(update.converged_early, "{update:?}");
    assert!(session.engine.has_stale_page_stamps());
    assert!(session.steps_to_end(1) >= 2);
    assert!(!session.engine.deferred_fields_dirty());
    session.assert_cold();
}

/// A document opened in steps shows its first pages as a layout of the whole document does, its
/// other paragraphs on no page, and the steps add their pages until the pages are those of the
/// layout of the whole document, with or without a footer that shows the page number or the
/// page count (**progressive open**). The steps add the pages in their order, so that once no
/// paragraph waits only the pages of a footer that shows the page count wait for the page stamp
/// refresh.
#[test]
fn a_document_opened_in_steps_steps_to_the_layout_of_the_whole_document() {
    let documents: [fn(&str) -> Vec<u8>; 3] = [
        docx_of_body,
        |body| docx_with_footer_field(body, "PAGE"),
        |body| docx_with_footer_field(body, "NUMPAGES"),
    ];
    for (index, document) in documents.into_iter().enumerate() {
        let body = short_paragraphs(150, |i| i % 37 == 36);
        let whole = Session::open(body.clone(), document, None)
            .engine
            .pages()
            .len();
        let mut session = Session::open_in_steps(body, document, 0);
        let opened = session.engine.pages().len();
        assert!(
            opened < whole,
            "document {index}: {opened} of {whole} pages"
        );
        assert!(session.engine.has_pending_tail_reflow(), "document {index}");
        if index == 0 {
            session.assert_shown();
        }
        assert!(
            session.steps_through_tail(1) >= whole - opened,
            "document {index}"
        );
        assert_eq!(
            session.engine.has_stale_page_stamps(),
            index == 2,
            "document {index}: the pages wait for their refresh"
        );
        session.steps_to_end(1);
        session.assert_cold();
    }
}

/// A document opened in steps whose body holds a table whose rows go over several pages, a
/// section break to a section of another page size and the paragraphs after it steps to the
/// layout of the whole document.
#[test]
fn a_document_of_a_table_and_two_sections_opened_in_steps_steps_to_the_whole_layout() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let rows: String = (0..120)
        .map(|index| {
            [
                "<w:tr>",
                &cell("Row"),
                &cell(&multi_page_text(index)),
                "</w:tr>",
            ]
            .concat()
        })
        .collect();
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let section_break = concat!(
        r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
        r#"</w:sectPr></w:pPr></w:p>"#,
    );
    let body = [
        multi_page_body(40).concat(),
        table,
        section_break.to_owned(),
        multi_page_body(60).concat(),
    ]
    .concat();
    let bytes = docx_of_body(&body);
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), Some(0))
            .unwrap();
    assert!(engine.has_pending_tail_reflow());
    let mut steps = 0;
    while engine.step_tail_reflow(1, (&fonts, &art)).is_some() {
        steps += 1;
        assert_coherent(&engine);
    }
    assert!(steps >= 2);
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
}

/// A document opened in steps whose last paragraph ends with a page break before its mark, which
/// starts a page inside the paragraph, steps to the pages and the checkpoints of the whole open,
/// and an edit after the steps gives the layout of the edited document.
#[test]
fn a_document_that_ends_with_a_page_break_opened_in_steps_steps_to_the_whole_layout() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let mut body = multi_page_body(120);
    body.push(r#"<w:p><w:r><w:t>End</w:t><w:br w:type="page"/></w:r></w:p>"#.to_owned());
    let bytes = docx_of_body(&body.concat());
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), Some(0))
            .unwrap();
    let whole =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert!(engine.has_pending_tail_reflow());
    while engine.step_tail_reflow(1, (&fonts, &art)).is_some() {
        assert_checkpoints_in_order(&engine);
    }
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
    assert_eq!(engine.checkpoints.len(), whole.checkpoints.len());
    engine.set_viewport_horizon(None);
    type_into(
        (&mut body, ""),
        &mut engine,
        (100, &"Words that wrap onto many more lines. ".repeat(30)),
        (&fonts, &art),
    );
}

/// Edits of a document opened in steps, before and between the steps, give the layout of the
/// whole document once no paragraph waits.
#[test]
fn edits_of_a_document_opened_in_steps_give_the_layout_of_the_whole_document() {
    let body = short_paragraphs(150, |_| false);
    let mut session =
        Session::open_in_steps(body, |body| docx_with_footer_field(body, "NUMPAGES"), 0);
    session.type_at(2, &"Words that wrap onto many more lines. ".repeat(20));
    session.step(2);
    session.enter(100, 5);
    session.step(3);
    session.join_to_previous(4);
    session.steps_to_end(2);
    session.assert_cold();
}

/// A reflow without a horizon that adds a page and converges at a page break before reports
/// the pages after the new pages too, which all moved by a page.
#[test]
fn a_converged_reflow_reports_the_pages_that_moved() {
    let body = short_paragraphs(120, |i| i > 0 && i % 20 == 0);
    let mut session = Session::open(body, docx_of_body, None);
    let pages = session.engine.pages().len();
    let update = session.type_at(1, &"Words that wrap onto many more lines. ".repeat(60));
    assert!(update.converged_early, "{update:?}");
    let total = session.engine.pages().len();
    assert!(total > pages);
    let reported: Vec<usize> = update.dirty_pages.iter().map(|dirty| dirty.page).collect();
    assert_eq!(reported, (0..total).collect::<Vec<_>>());
    session.assert_cold();
}

/// The body of a document of `count` paragraphs of three runs each, of the same properties: an
/// edit that changes the length of the text moves the runs at which the text buffers start in
/// the paragraphs after it, and each such run starts a text object of its own.
fn three_run_paragraphs(count: usize) -> Vec<Paragraph> {
    three_run_paragraphs_with_break(count, 0, count)
}

/// The text buffer starts of each body block of `engine`.
fn buffer_starts(engine: &EditableLayoutEngine) -> Vec<Vec<bool>> {
    engine
        .parsed
        .body
        .blocks
        .iter()
        .map(crate::buffers::starts)
        .collect()
}

/// Text that moves the text buffer starts of the paragraphs after the one that it goes into.
const BUFFER_SHIFT: &str = "Typed words that move the buffers. ";

/// Typing near the start of a document of paragraphs of three runs moves the runs at which the
/// text buffers start in the paragraphs after it, also on the cached pages that a reflow with a
/// horizon keeps when it pauses; the steps after it converge with the cached pages only after
/// the last such paragraph, and give the pages of a layout from scratch.
#[test]
fn a_reflow_pauses_before_the_paragraphs_whose_buffer_starts_moved() {
    let mut session = Session::open(three_run_paragraphs(400), docx_of_body, Some(1));
    let before = buffer_starts(&session.engine);
    let update = session.type_at(1, BUFFER_SHIFT);
    let after = buffer_starts(&session.engine);
    let last_moved = (0..before.len())
        .rev()
        .find(|&block| before[block] != after[block]);
    let pending = session.engine.pending_tail_page();
    let kept_first = pending.map(|page| session.engine.checkpoints.to_vec()[page].first_block_idx);
    assert!(
        last_moved
            .zip(kept_first)
            .is_some_and(|(moved, kept)| moved >= kept),
        "moved {last_moved:?}, first block of the kept pages {kept_first:?}: {update:?}"
    );
    session.assert_shown();
    session.steps_to_end(2);
    session.assert_cold();
}

/// An edit above paragraphs that wait, whose cached pages hold paragraphs whose buffer starts
/// moved, does not converge with those pages: the pages from scratch come once the paragraphs
/// that wait are laid out.
#[test]
fn an_edit_above_moved_buffer_starts_keeps_them_waiting() {
    let mut session = Session::open(three_run_paragraphs(400), docx_of_body, Some(1));
    session.type_at(200, BUFFER_SHIFT);
    assert!(session.engine.has_pending_tail_reflow());
    session.assert_shown();
    session.type_at(1, "y");
    session.assert_shown();
    session.enter(2, 3);
    session.assert_shown();
    session.step(1);
    session.assert_shown();
    session.join_to_previous(3);
    session.assert_shown();
    session.steps_to_end(3);
    session.assert_cold();
}

/// The last block whose text buffer starts differ between `before` and `after`.
fn last_moved(before: &[Vec<bool>], after: &[Vec<bool>]) -> Option<usize> {
    (0..before.len().min(after.len()))
        .rev()
        .find(|&block| before[block] != after[block])
}

/// The body of a document of `count` paragraphs as [`three_run_paragraphs`], with `words` more
/// words in the first run of paragraph 1 and a page break before paragraph `page_break`.
fn three_run_paragraphs_with_break(
    count: usize,
    words: usize,
    page_break: usize,
) -> Vec<Paragraph> {
    (0..count)
        .map(|i| {
            let properties = if i == page_break { BREAK_BEFORE } else { "" };
            let more = if i == 1 {
                "word ".repeat(words)
            } else {
                String::new()
            };
            let first = format!("Line {i}: {more}");
            Paragraph::new(properties, &[&first, "more words ", "to fill the pages."])
        })
        .collect()
}

/// Types `letters` letters at the start of paragraph 1 of a document of paragraphs of three runs
/// whose paragraph 1 is `words` words longer, after typing that moved the buffer starts of the
/// paragraphs on the cached pages that a paused reflow kept, from the page break before paragraph
/// 75; checks that the typing moved no buffer start of the kept pages, and returns the session
/// and the update of the typing.
fn type_above_waiting_paragraphs(words: usize, letters: usize) -> (Session, IncrementalEditUpdate) {
    let body = three_run_paragraphs_with_break(200, words, 75);
    let mut session = Session::open(body, docx_of_body, Some(1));
    let third_page = session.engine.checkpoints.to_vec()[2].first_block_idx;
    let before = buffer_starts(&session.engine);
    session.type_at(third_page + 1, BUFFER_SHIFT);
    let first_moved = last_moved(&before, &buffer_starts(&session.engine));
    assert_eq!(session.engine.pending_tail_page(), Some(3));
    let kept_first = session.engine.checkpoints.to_vec()[3].first_block_idx;
    assert!(
        first_moved.is_some_and(|moved| moved >= kept_first),
        "the first edit moved buffer starts through {first_moved:?}, before {kept_first}"
    );
    let before = buffer_starts(&session.engine);
    let update = session.type_at(1, &"x".repeat(letters));
    let moved = last_moved(&before, &buffer_starts(&session.engine));
    assert!(
        moved.is_none_or(|moved| moved < kept_first),
        "the second edit moved buffer starts through {moved:?}, from {kept_first}"
    );
    (session, update)
}

/// Typing near the start that moves the paragraphs at the end of the first page to the next, above
/// cached pages that wait and hold paragraphs whose buffer starts an earlier edit moved, lays out
/// the paragraphs that move through the page break before those pages, where its pages start as
/// the cached pages do; it does not converge with them, and the steps give the pages of a layout
/// from scratch. Each case gives the words that make paragraph 1 longer and the letters typed at
/// its start.
#[test]
fn a_reflow_does_not_converge_inside_the_cached_pages_that_wait() {
    for (words, letters) in [(45, 1), (45, 9), (60, 11)] {
        let (mut session, update) = type_above_waiting_paragraphs(words, letters);
        assert!(
            update.reflowed_pages >= 3,
            "the typing adds a line and lays out the pages through the page break: {update:?}"
        );
        session.assert_shown();
        session.steps_to_end(2);
        session.assert_cold();
    }
}

/// Typing near the start that adds no line, above cached pages that wait, converges with the
/// cached pages after its own changed blocks and before the pages that wait, which keep waiting.
#[test]
fn a_reflow_converges_before_the_cached_pages_that_wait() {
    let (mut session, update) = type_above_waiting_paragraphs(8, 2);
    assert!(
        update.converged_early && update.reflowed_pages == 2,
        "the typing converges on the third page: {update:?}"
    );
    assert_eq!(session.engine.pending_tail_page(), Some(3));
    session.assert_shown();
    session.steps_to_end(2);
    session.assert_cold();
}

/// The paragraph after the body's paragraphs of a document of [`docx_with_page_fields`]: the
/// page count (`NUMPAGES`) and the page of its own bookmark (`PAGEREF`), which the layout finds
/// in an earlier pass.
const PAGE_FIELDS: &str = concat!(
    r#"<w:p><w:bookmarkStart w:id="0" w:name="last"/><w:r><w:t xml:space="preserve">Pages </w:t></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> NUMPAGES </w:instrText></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
    r#"<w:r><w:t xml:space="preserve">, this one on page </w:t></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGEREF last </w:instrText></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
    r#"<w:bookmarkEnd w:id="0"/></w:p>"#,
);

/// A document of the body `body` and, after it, the paragraph [`PAGE_FIELDS`]: its blocks keep
/// the indexes of the session's paragraphs.
fn docx_with_page_fields(body: &str) -> Vec<u8> {
    docx_of_body(&[body, PAGE_FIELDS].concat())
}

/// Text that wraps onto many lines, which moves the page breaks after its paragraph.
const MANY_LINES: &str = "Words that wrap onto many more lines. ";

/// An edit that moves the pages of a document whose body shows the page count and the page of a
/// bookmark, which its layout finds in an earlier pass, lays out from a page checkpoint with
/// what the earlier pass found, leaves the fields to the deferred fields, and their flush gives
/// the layout from scratch.
#[test]
fn a_document_of_two_passes_reflows_from_a_checkpoint_and_defers_its_fields() {
    let mut session = Session::open(
        short_paragraphs(150, |_| false),
        docx_with_page_fields,
        None,
    );
    assert!(session.engine.kept_earlier.is_some());
    assert_eq!(session.engine.checkpoint_disabled, CheckpointDisabled::NONE);
    let pages = session.engine.pages().len();
    let update = session.type_at(60, &MANY_LINES.repeat(120));
    let total = session.engine.pages().len();
    assert_eq!(
        (
            update.reflow_reason,
            update.reflowed_pages < total,
            total > pages
        ),
        (Some(ReflowReason::Checkpoint), true, true),
        "{update:?}"
    );
    assert!(update.deferred_fields_dirty && session.engine.deferred_fields_dirty());
    session.flush();
    assert!(!session.engine.deferred_fields_dirty());
    session.assert_cold();
}

/// An edit of such a document that moves no page break converges with the cached pages, and its
/// pages are those of a layout from scratch before the flush: what the earlier pass found holds
/// for the edited document.
#[test]
fn a_reflow_of_two_passes_that_moves_no_page_break_shows_the_fields_as_from_scratch() {
    let body = short_paragraphs(120, |i| i > 0 && i % 20 == 0);
    let mut session = Session::open(body, docx_with_page_fields, None);
    let pages = session.engine.pages().len();
    let update = session.enter(30, 4);
    assert_eq!(
        (update.reflow_reason, update.converged_early),
        (Some(ReflowReason::Checkpoint), true),
        "{update:?}"
    );
    assert_eq!(session.engine.pages().len(), pages);
    session.assert_shown();
    session.flush();
    session.assert_cold();
}

/// The paragraph properties of a heading of style `Heading1` that starts a page.
const CHAPTER_HEADING: &str = r#"<w:pPr><w:pStyle w:val="Heading1"/><w:pageBreakBefore/></w:pPr>"#;

/// A body of 160 short paragraphs whose every 20th paragraph, from the first, is a heading of
/// the paragraph properties `heading`.
fn chapters(heading: &str) -> Vec<Paragraph> {
    let mut body = short_paragraphs(160, |_| false);
    for paragraph in body.iter_mut().step_by(20) {
        paragraph.properties = heading.to_owned();
    }
    body
}

/// The document of `body` whose footer shows the text of the first heading of its page, or else
/// of the last one before it (`STYLEREF`), which an earlier pass finds.
fn docx_with_heading_footer(body: &str) -> Vec<u8> {
    docx_with_footer_field(body, r#"STYLEREF "Heading 1""#)
}

/// An edit that moves no heading to another page and changes no heading's text lays out from a
/// page checkpoint, as the footers show of the headings what they showed, and the pages are
/// those of a layout from scratch.
#[test]
fn an_edit_that_keeps_what_the_footers_show_reflows_from_a_checkpoint() {
    let mut session = Session::open(chapters(CHAPTER_HEADING), docx_with_heading_footer, None);
    assert!(session.engine.kept_earlier.is_some());
    assert_eq!(session.engine.checkpoint_disabled, CheckpointDisabled::NONE);
    let pages = session.engine.pages().len();
    let update = session.type_at(65, &MANY_LINES.repeat(2));
    assert_eq!(
        (update.reflow_reason, update.converged_early),
        (Some(ReflowReason::Checkpoint), true),
        "{update:?}"
    );
    assert_eq!(session.engine.pages().len(), pages);
    session.assert_shown();
    session.flush();
    session.assert_cold();
}

/// Typing in a heading whose text the footers show leaves the fast path, and its reflow, which
/// finds another text of the heading, gives way to a layout of the whole document.
#[test]
fn typing_in_a_heading_that_the_footers_show_lays_out_the_whole_document() {
    let heading = r#"<w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#;
    let mut session = Session::open(chapters(heading), docx_with_heading_footer, None);
    let update = session.type_at(60, "New ");
    assert_eq!(
        (update.fast_path_bailout, update.reflow_reason),
        (
            Some(FastPathBailout::StoryText),
            Some(ReflowReason::CheckpointsDisabled(
                CheckpointDisabled::HEADER_STYLES
            ))
        ),
        "{update:?}"
    );
    session.assert_cold();
}

/// An edit that moves the later headings to other pages gives way to a layout of the whole
/// document, as the footers of the pages after it show other headings.
#[test]
fn an_edit_that_moves_the_headings_lays_out_the_whole_document() {
    let mut session = Session::open(chapters(CHAPTER_HEADING), docx_with_heading_footer, None);
    let pages = session.engine.pages().len();
    let update = session.type_at(65, &MANY_LINES.repeat(60));
    assert_eq!(
        update.reflow_reason,
        Some(ReflowReason::CheckpointsDisabled(
            CheckpointDisabled::HEADER_STYLES
        )),
        "{update:?}"
    );
    assert!(session.engine.pages().len() > pages);
    session.assert_cold();
}

/// The run of a rectangle of 2 by 1 inches placed from the top left corner of the margins,
/// which the text beside it wraps around: a drawing placed from its page's margins, whose wrap
/// the layout finds in a first pass and shows on the lines of its page in the next.
fn margin_drawing() -> String {
    use crate::ns::{A, WP, WPS};
    format!(
        r#"<w:r><w:drawing><wp:anchor xmlns:wp="{WP}" distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="1828800" cy="914400"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="1" name="B"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#
    )
}

/// A document of 200 short paragraphs whose paragraph `anchor` holds [`margin_drawing`].
fn short_paragraphs_with_drawing(anchor: usize) -> Vec<Paragraph> {
    let mut body = short_paragraphs(200, |_| false);
    body[anchor].lead = margin_drawing();
    body
}

/// An edit after the last page that a wrap of the earlier pass lies on lays out from a page
/// checkpoint: the reflow meets no wrap, as the final pass of a whole layout meets none there.
#[test]
fn an_edit_after_the_last_page_of_the_wraps_reflows_from_a_checkpoint() {
    let mut session = Session::open(short_paragraphs_with_drawing(50), docx_of_body, None);
    let wraps_end = (session.engine.kept_earlier.as_ref()).map(|kept| kept.wraps.end_page());
    assert!(
        wraps_end.is_some_and(|end| end > 0 && end < 3),
        "{wraps_end:?}"
    );
    assert_eq!(session.engine.checkpoint_disabled, CheckpointDisabled::NONE);
    let update = session.type_at(190, &MANY_LINES.repeat(10));
    assert_eq!(
        update.reflow_reason,
        Some(ReflowReason::Checkpoint),
        "{update:?}"
    );
    session.assert_shown();
    session.flush();
    session.assert_cold();
}

/// An edit on a page before the last page that a wrap of the earlier pass lies on lays out the
/// whole document, as a reflow from there would meet the wrap.
#[test]
fn an_edit_before_the_last_page_of_the_wraps_lays_out_the_whole_document() {
    let mut session = Session::open(short_paragraphs_with_drawing(50), docx_of_body, None);
    let update = session.type_at(5, &MANY_LINES.repeat(10));
    assert_eq!(
        update.reflow_reason,
        Some(ReflowReason::CheckpointsDisabled(CheckpointDisabled::WRAPS)),
        "{update:?}"
    );
    session.assert_cold();
}

/// An edit that adds a drawing whose wrap needs a pass after the first, to a document of one
/// pass, lays out the whole document: the reflow that found the wrap does not show it.
#[test]
fn a_reflow_that_finds_a_wrap_lays_out_the_whole_document() {
    let mut session = Session::open(short_paragraphs(200, |_| false), docx_of_body, None);
    assert!(session.engine.kept_earlier.is_none());
    session.body[150].lead = margin_drawing();
    let update = session.splice(150..151, 1);
    assert_eq!(
        update.reflow_reason,
        Some(ReflowReason::CheckpointsDisabled(CheckpointDisabled::WRAPS)),
        "{update:?}"
    );
    assert!(session.engine.kept_earlier.is_some());
    session.assert_cold();
}
