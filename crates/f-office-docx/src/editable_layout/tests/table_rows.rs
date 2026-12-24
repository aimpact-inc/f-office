//! The row checkpoints: the pages that start between two rows of a long table, at which a
//! reflow resumes, converges and pauses, and the edits of the cells of such a table.

use std::fmt::Write as _;

use super::tail::assert_coherent;
use super::*;
use crate::text_map::TextStory;

/// What the rows of a generated table hold besides their text.
#[derive(Clone, Copy, Default)]
struct Rows {
    /// The number of rows at the top that repeat on each page.
    headers: usize,
    /// Every this many rows, the first cell starts a region merged over three rows.
    merged_every: Option<usize>,
    /// Every this many rows, the row is kept with the next row.
    kept_every: Option<usize>,
    /// Whether no row splits across pages.
    cant_split: bool,
    /// Whether the table is the body's first block, with no paragraph before it.
    first_block: bool,
    /// Whether the columns keep the widths of the grid, whatever the cells hold.
    fixed: bool,
    /// The rows of the table, each of four cells.
    count: usize,
}

impl Rows {
    /// The body block of the table.
    const fn block(self) -> usize {
        if self.first_block { 0 } else { 1 }
    }
}

/// The text of each cell that an edit gave another text, by its row and cell.
type Edits = [(usize, usize, String)];

/// The XML of a table of `rows.count` rows of four cells, whose cells hold a line of a few
/// words that wraps to two lines, or the text of `edits`, whose new paragraphs a line feed
/// starts.
fn table_xml(rows: Rows, edits: &Edits) -> String {
    let mut xml = String::from("<w:tbl><w:tblPr><w:tblW w:w=\"9360\" w:type=\"dxa\"/>");
    if rows.fixed {
        xml.push_str("<w:tblLayout w:type=\"fixed\"/>");
    }
    xml.push_str(
        "<w:tblBorders>\
         <w:top w:val=\"single\" w:sz=\"4\"/><w:left w:val=\"single\" w:sz=\"4\"/>\
         <w:bottom w:val=\"single\" w:sz=\"4\"/><w:right w:val=\"single\" w:sz=\"4\"/>\
         <w:insideH w:val=\"single\" w:sz=\"4\"/><w:insideV w:val=\"single\" w:sz=\"4\"/>\
         </w:tblBorders></w:tblPr><w:tblGrid>",
    );
    for _ in 0..4 {
        xml.push_str("<w:gridCol w:w=\"2340\"/>");
    }
    xml.push_str("</w:tblGrid>");
    for row in 0..rows.count {
        row_xml(&mut xml, rows, row, edits);
    }
    xml.push_str("</w:tbl>");
    xml
}

/// Writes row `row` of the table of `rows` with `edits` to `xml`.
fn row_xml(xml: &mut String, rows: Rows, row: usize, edits: &Edits) {
    let mut properties = String::new();
    if row < rows.headers {
        properties.push_str("<w:tblHeader/>");
    }
    if rows.cant_split {
        properties.push_str("<w:cantSplit/>");
    }
    let _ = write!(xml, "<w:tr><w:trPr>{properties}</w:trPr>");
    for cell in 0..4 {
        cell_xml(xml, rows, (row, cell), edits);
    }
    xml.push_str("</w:tr>");
}

/// Writes cell `cell` of row `row` of the table of `rows` with `edits` to `xml`: its text, or
/// the text of the last edit of the cell, whose new paragraphs a line feed starts. Every
/// `kept_every` rows, the first cell's paragraphs are kept with the next row.
fn cell_xml(xml: &mut String, rows: Rows, (row, cell): (usize, usize), edits: &Edits) {
    let kept = cell == 0 && rows.kept_every.is_some_and(|every| row % every == 1);
    let keep = if kept {
        "<w:pPr><w:keepNext/></w:pPr>"
    } else {
        ""
    };
    let edit = edits.iter().rev().find(|(r, c, _)| (*r, *c) == (row, cell));
    let text = edit.map_or_else(
        || format!("Row {row:04} Col {cell}: quarterly metric value"),
        |(_, _, text)| text.clone(),
    );
    let merge = cell_merge(rows, row, cell);
    let _ = write!(
        xml,
        "<w:tc><w:tcPr><w:tcW w:w=\"2340\" w:type=\"dxa\"/>{merge}</w:tcPr>"
    );
    for line in text.split('\n') {
        let _ = write!(xml, "<w:p>{keep}<w:r><w:t>{line}</w:t></w:r></w:p>");
    }
    xml.push_str("</w:tc>");
}

/// The vertical merge of cell `cell` of row `row`: every `merged_every` rows, the first cell of
/// a row below the header rows starts a region merged over three rows.
fn cell_merge(rows: Rows, row: usize, cell: usize) -> &'static str {
    let Some(every) = rows
        .merged_every
        .filter(|_| cell == 0 && row >= rows.headers)
    else {
        return "";
    };
    match row % every {
        2 => "<w:vMerge w:val=\"restart\"/>",
        3 | 4 => "<w:vMerge/>",
        _ => "",
    }
}

/// The body of a document of a heading paragraph, unless the table is the first block, the table
/// of `rows` with `edits`, and `after` paragraphs.
fn table_body(rows: Rows, after: usize, edits: &Edits) -> String {
    let mut body = String::new();
    if !rows.first_block {
        body.push_str("<w:p><w:r><w:t>Quarterly report</w:t></w:r></w:p>");
    }
    body.push_str(&table_xml(rows, edits));
    for i in 0..after {
        let _ = write!(
            body,
            "<w:p><w:r><w:t>Paragraph {i:03} after the table, with words to fill a line.</w:t></w:r></w:p>"
        );
    }
    body
}

/// The kinds of tables that the tests lay out.
fn table_kinds() -> Vec<(&'static str, Rows)> {
    let plain = Rows {
        count: 160,
        ..Rows::default()
    };
    vec![
        ("plain", plain),
        (
            "headers",
            Rows {
                headers: 2,
                ..plain
            },
        ),
        (
            "merged",
            Rows {
                merged_every: Some(7),
                ..plain
            },
        ),
        (
            "kept",
            Rows {
                kept_every: Some(5),
                ..plain
            },
        ),
        (
            "whole rows",
            Rows {
                cant_split: true,
                ..plain
            },
        ),
        (
            "first block",
            Rows {
                first_block: true,
                ..plain
            },
        ),
    ]
}

/// The pages of a reflow of `engine` from the checkpoint of page `page` that converges nowhere,
/// to the end of the body.
fn pages_resumed_from(
    engine: &mut EditableLayoutEngine,
    page: usize,
    (fonts, art): (&FontDb, &ArtPictures),
) -> Vec<Page> {
    let ckpt = engine.checkpoints.to_vec()[page].clone();
    let old_total_pages = engine.pages.len();
    let (_, _, pages) = engine.with_layout(
        (fonts, art),
        EarlierPass::default(),
        |parsed, ckpts, recorded_notes, font_choice, layout| {
            let convergence = ConvergenceTarget {
                old_checkpoints: ckpts,
                old_notes: recorded_notes,
                last_dirty: FlowPlace::through(usize::MAX),
                same_paragraphs_from: FlowPlace::through(usize::MAX),
                waiting_blocks: &[],
                block_delta: 0,
                start_page: page,
                old_total_pages,
                has_bookmark_refs: false,
                old_styles: HeaderStyles::default(),
                pause_after_page: None,
                unlaid_tail_end: None,
            };
            let reflow =
                layout.reflow_from(&parsed.body, ReflowStart::Checkpoint(&ckpt), convergence);
            font_choice
                .draw_symbol_stand_ins(DisplayList::new(reflow.pages))
                .into_pages()
        },
    );
    pages
}

/// The pages of `engine` that start between two rows of a table, from which a reflow resumes.
fn row_checkpoint_pages(engine: &EditableLayoutEngine) -> Vec<usize> {
    engine
        .checkpoints
        .to_vec()
        .iter()
        .enumerate()
        .filter(|(_, ckpt)| ckpt.resumable() && ckpt.table_row.is_some())
        .map(|(page, _)| page)
        .collect()
}

/// A long table of each kind lays out as a layout from scratch does, also where the recorded
/// layout stops its rows at each page that starts between two of them, and most such pages get
/// a checkpoint from which a reflow resumes.
#[test]
fn a_long_table_lays_out_as_a_layout_from_scratch_with_row_checkpoints() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    for (kind, rows) in table_kinds() {
        let bytes = docx_of_body(&table_body(rows, 30, &[]));
        let engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        assert_matches_layout_of(&engine, &bytes, &fonts, &art);
        let pages = engine.pages().len();
        let rows_pages = row_checkpoint_pages(&engine);
        assert!(pages >= 8, "{kind}: {pages} pages");
        assert!(
            rows_pages.len() >= 2,
            "{kind}: row checkpoints on pages {rows_pages:?} of {pages}"
        );
    }
}

/// A reflow that resumes from the checkpoint of each page that starts between two rows of a long
/// table lays out each page after it as the full layout does.
#[test]
fn a_reflow_from_each_row_checkpoint_lays_out_the_pages_of_the_full_layout() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    for (kind, rows) in table_kinds() {
        let bytes = docx_of_body(&table_body(rows, 30, &[]));
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        for page in row_checkpoint_pages(&engine) {
            let resumed = pages_resumed_from(&mut engine, page, (&fonts, &art));
            let cached = engine.pages().get(page..).unwrap_or_default();
            assert_eq!(resumed.len(), cached.len(), "{kind}: from page {page}");
            for (at, (ours, theirs)) in resumed.iter().zip(cached).enumerate() {
                assert_eq!(
                    ours.items(),
                    theirs.items(),
                    "{kind}: page {} from the row checkpoint of page {page}",
                    page + at
                );
            }
        }
    }
}

/// A document of a long table after a paragraph, with the paragraphs after it, the engine that
/// lays it out, and the copy of its pages that a caller keeps from the changed pages that the
/// engine reports.
struct TableSession {
    rows: Rows,
    after: usize,
    edits: Vec<(usize, usize, String)>,
    engine: EditableLayoutEngine,
    fonts: FontDb,
    art: ArtPictures,
    told: Vec<Page>,
}

impl TableSession {
    fn open(rows: Rows, after: usize, horizon: Option<usize>) -> Self {
        Self::open_with(rows, after, horizon, Vec::new())
    }

    /// [`Self::open`] for a document whose cells hold the text of `edits` from the start.
    fn open_with(
        rows: Rows,
        after: usize,
        horizon: Option<usize>,
        edits: Vec<(usize, usize, String)>,
    ) -> Self {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let bytes = docx_of_body(&table_body(rows, after, &edits));
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        engine.set_viewport_horizon(horizon);
        let told = engine.pages().to_vec();
        Self {
            rows,
            after,
            edits,
            engine,
            fonts,
            art,
            told,
        }
    }

    /// The document as the edits left it.
    fn bytes(&self) -> Vec<u8> {
        docx_of_body(&table_body(self.rows, self.after, &self.edits))
    }

    /// Gives cell `cell` of row `row` the text `text`, as typing in the cell does.
    fn edit(&mut self, (row, cell): (usize, usize), text: &str) -> IncrementalEditUpdate {
        self.edits.push((row, cell, text.to_owned()));
        let xml = table_xml(self.rows, &self.edits);
        let update = self
            .engine
            .update_table(self.rows.block(), &xml, (&self.fonts, &self.art))
            .unwrap();
        self.told(update)
    }

    /// The page on which the text of row `row` starts, in a table whose cells hold one
    /// paragraph each.
    fn page_of_row(&self, row: usize) -> usize {
        let paragraph = self.rows.block() + 4 * row;
        let text_map = self.engine.text_map();
        (0..self.engine.pages().len())
            .find(|&page| {
                text_map
                    .page(page)
                    .iter()
                    .any(|line| line.story == TextStory::Body && line.paragraph == paragraph)
            })
            .unwrap()
    }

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

    /// Steps `pages` pages at a time until no row or paragraph waits, checking the engine's
    /// state and the pages that it shows after each step.
    fn steps_to_end(&mut self, pages: usize) {
        while let Some(update) = self
            .engine
            .step_tail_reflow(pages, (&self.fonts, &self.art))
        {
            self.told(update);
            self.assert_shown();
        }
    }

    /// Checks that the engine's state is coherent, that the caller's copy holds each page that
    /// shows the document, and that each such page, with its text map lines, equals the page
    /// of a layout from scratch; and with nothing waiting, that the engine has the pages of
    /// that layout.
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
        if self.engine.pending_tail_page().is_none() {
            assert_eq!(self.engine.pages().len(), fresh.list.pages().len());
        }
        assert_first_pages_match(&self.engine, &fresh, shown);
    }
}

/// The text of a cell of row `row` after an edit that keeps the cell's lines.
fn same_lines(row: usize, cell: usize) -> String {
    format!("Row {row:04} Col {cell}: quarterly metric total")
}

/// The text of a cell after an edit that gives it more lines.
fn more_lines(row: usize) -> String {
    format!(
        "Row {row:04} edited: {}",
        "longer words to fill more lines ".repeat(4)
    )
}

/// An edit of a cell at the top, in the middle and at the bottom of a long table of each kind
/// lays out the pages of a layout from scratch, when it keeps the cell's lines, when it adds
/// lines, when it adds a paragraph to the cell, and when it takes them away again; in the
/// table of merged regions also in the first cell of a region and in a cell that continues one.
#[test]
fn an_edit_of_a_cell_lays_out_the_pages_of_a_layout_from_scratch() {
    for (kind, rows) in table_kinds() {
        let mut session = TableSession::open(rows, 30, None);
        for (row, cell) in [(3, 1), (72, 0), (80, 0), (155, 1)] {
            for text in [
                same_lines(row, cell),
                more_lines(row),
                format!("{}\nA second paragraph", same_lines(row, cell)),
                same_lines(row, cell),
            ] {
                let update = session.edit((row, cell), &text);
                assert!(
                    update
                        .dirty_pages
                        .iter()
                        .all(|d| d.page < update.total_pages)
                );
                session.assert_shown();
            }
        }
        assert!(!session.edits.is_empty(), "{kind}");
    }
}

/// An edit of a header row, which repeats on every page, lays out the table from its start, as
/// a layout from scratch does.
#[test]
fn an_edit_of_a_header_row_lays_out_the_pages_of_a_layout_from_scratch() {
    let rows = Rows {
        headers: 2,
        count: 160,
        ..Rows::default()
    };
    let mut session = TableSession::open(rows, 30, None);
    session.edit((1, 2), &more_lines(1));
    session.assert_shown();
    session.edit((1, 2), &same_lines(1, 2));
    session.assert_shown();
}

/// An edit that keeps the lines of a cell of a long table lays out the cell alone in place, or
/// the page of its row and the page after it at most, and stops on the next page that starts
/// between two rows, or at the end of the body: the pages before stay, and the layout goes on
/// from the row that starts its page. Each page keeps the place of its checkpoint, and whether
/// a reflow resumes from it, so that a second such edit in the row lays out the same pages.
#[test]
fn an_edit_that_keeps_the_lines_of_a_cell_lays_out_two_pages_at_most() {
    let rows = Rows {
        count: 400,
        ..Rows::default()
    };
    let mut session = TableSession::open(rows, 10, None);
    let pages = session.engine.pages().len();
    assert!(pages >= 18, "{pages} pages");
    let places = checkpoint_places(&session.engine);
    for row in [40, 200, 390] {
        let page = session.page_of_row(row);
        for text in [
            same_lines(row, 2),
            format!("Row {row:04} Col 2: quarterly metric sum"),
        ] {
            let update = session.edit((row, 2), &text);
            let first = update.dirty_pages.iter().map(|d| d.page).min().unwrap();
            let to_end = first + update.reflowed_pages == update.total_pages;
            let bounded = update.reflowed_pages <= 2 && (update.converged_early || to_end);
            assert!(
                update.fast_path || bounded,
                "row {row} on page {page}: {update:?}"
            );
            assert!(first + 1 >= page, "row {row} on page {page}: {update:?}");
            assert_eq!(checkpoint_places(&session.engine), places, "row {row}");
            session.assert_shown();
        }
    }
}

/// The place of the checkpoint of each page of `engine`, and whether a reflow resumes from it.
fn checkpoint_places(engine: &EditableLayoutEngine) -> Vec<(FlowPlace, bool)> {
    engine
        .checkpoints
        .to_vec()
        .iter()
        .map(|ckpt| (ckpt.place(), ckpt.resumable()))
        .collect()
}

/// With the horizon on the page of the edited row, an edit that adds lines to a cell in the
/// middle of a long table pauses past the horizon at a page that starts between two rows, and
/// steps from there lay out the rest of the table and the paragraphs after it; each page that
/// shows the document equals the page of a layout from scratch.
#[test]
fn an_edit_past_which_the_layout_pauses_goes_on_from_a_row_checkpoint() {
    for (kind, rows) in table_kinds() {
        let mut session = TableSession::open(rows, 30, None);
        let page = session.page_of_row(60);
        session.engine.set_viewport_horizon(Some(page));
        session.edit((60, 1), &more_lines(60));
        session.assert_shown();
        let paused = session.engine.pending_tail_page();
        assert!(paused.is_some(), "{kind}: the reflow pauses");
        session.edit((61, 3), &more_lines(61));
        session.assert_shown();
        session.steps_to_end(2);
        assert!(session.engine.pending_tail_page().is_none(), "{kind}");
        session.assert_shown();
    }
}

/// An edit of the first row of a table that is the body's first block: an edit that keeps the
/// cell's lines lays out the cell alone in place, and one that adds lines lays out from the
/// first page, as the first page starts with the table, and pauses past the horizon; steps from
/// there lay out the rest, and each page that shows the document equals the page of a layout
/// from scratch.
#[test]
fn an_edit_of_the_first_row_of_a_table_that_starts_the_body_lays_out_a_few_pages() {
    let rows = Rows {
        first_block: true,
        count: 160,
        ..Rows::default()
    };
    let mut session = TableSession::open(rows, 30, Some(0));
    let pages = session.engine.pages().len();
    assert!(pages >= 8, "{pages} pages");
    let update = session.edit((0, 1), &same_lines(0, 1));
    assert!(update.fast_path && update.reflowed_pages == 0, "{update:?}");
    session.assert_shown();
    let update = session.edit((0, 1), &more_lines(0));
    assert!(update.reflowed_pages <= 3, "{update:?}");
    assert!(session.engine.pending_tail_page().is_some());
    session.assert_shown();
    session.steps_to_end(2);
    session.assert_shown();
}

/// An edit that puts a word wider than its column into a cell in the middle of a long table
/// widens that column on every page of the table: the layout lays out the table again from its
/// start, and its pages, and those after the edit takes the word away again, equal the pages of
/// a layout from scratch.
#[test]
fn an_edit_that_widens_a_column_lays_out_the_table_from_its_start() {
    let rows = Rows {
        count: 160,
        ..Rows::default()
    };
    let mut session = TableSession::open(rows, 30, None);
    let page = session.page_of_row(80);
    assert!(page >= 2, "row 80 on page {page}");
    for text in [
        "Row0080WithAnUnbreakableIdentifierFarWiderThanItsColumn".to_owned(),
        same_lines(80, 1),
    ] {
        let update = session.edit((80, 1), &text);
        session.assert_shown();
        let first = update.dirty_pages.iter().map(|d| d.page).min();
        assert_eq!(first, Some(0), "{update:?}");
    }
}

/// An edit that makes the second row of a pair of kept rows shorter, where the pair moved to
/// the next page because it did not fit at the foot of the page before, can let the pair go
/// back to that page: the layout starts on the page before, and each page equals the page of a
/// layout from scratch. The second row of each pair starts with several lines in each cell.
#[test]
fn an_edit_that_shortens_a_kept_row_lets_its_chain_go_back_a_page() {
    let rows = Rows {
        kept_every: Some(5),
        cant_split: true,
        fixed: true,
        count: 160,
        ..Rows::default()
    };
    let tall = (0..rows.count)
        .filter(|row| row % 5 == 2)
        .flat_map(|row| (0..4).map(move |cell| (row, cell, more_lines(row))))
        .collect();
    let mut session = TableSession::open_with(rows, 30, None, tall);
    let chains: Vec<usize> = session
        .engine
        .checkpoints
        .to_vec()
        .iter()
        .filter(|ckpt| ckpt.resumable() && ckpt.starts_in_kept_rows())
        .filter_map(|ckpt| ckpt.table_row.as_ref().map(|start| start.row()))
        .collect();
    assert!(!chains.is_empty(), "no page starts with a kept chain");
    let mut back = 0;
    for first in chains {
        let page = session.page_of_row(first);
        for cell in 0..4 {
            session.edit((first + 1, cell), &format!("Row {:04}", first + 1));
            session.assert_shown();
        }
        back += usize::from(session.page_of_row(first) < page);
    }
    assert!(back > 0, "no chain went back a page");
}

#[test]
fn edits_cells_of_adjacent_joined_tables_with_bundled_font() {
    const CARLITO: &[u8] = include_bytes!(concat!(
        env!(
            "F_OFFICE_UNIT_TEST_FONTS",
            "set F_OFFICE_UNIT_TEST_FONTS to the folder of the test fonts, which holds Carlito-Regular.ttf"
        ),
        "/Carlito-Regular.ttf"
    ));
    let mut fonts = FontDb::new();
    fonts.add_font(CARLITO).unwrap();
    let art = ArtPictures::default();
    let make_tbl = |label: &str| {
        format!(
            concat!(
                "<w:tbl><w:tblPr>",
                r#"<w:tblW w:w="6000" w:type="dxa"/>"#,
                r#"<w:tblLayout w:type="fixed"/>"#,
                "<w:tblBorders>",
                r#"<w:top w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
                r#"<w:left w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
                r#"<w:bottom w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
                r#"<w:right w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
                r#"<w:insideH w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
                r#"<w:insideV w:val="single" w:sz="8" w:space="0" w:color="777777"/>"#,
                "</w:tblBorders></w:tblPr>",
                r#"<w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>"#,
                r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>"#,
                "<w:p><w:r><w:t>{label} left</w:t></w:r></w:p></w:tc>",
                r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>"#,
                "<w:p><w:r><w:t>{label} right</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"
            ),
            label = label
        )
    };
    let make_docx = |first: &str, second: &str| {
        let mut parts = BlankDocument::default().parts().unwrap();
        let body = format!("{first}{second}");
        for (name, xml) in &mut parts {
            match *name {
                "word/document.xml" => *xml = crate::testing::word_2013_document(&body),
                "word/styles.xml" => *xml = xml.replace("\"Arial\"", "\"Calibri\""),
                _ => {}
            }
        }
        let refs: Vec<(&str, &[u8])> = parts.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
        write_new_package(&refs, &Limits::default()).unwrap()
    };
    let first = make_tbl("T0");
    let second = make_tbl("T1");
    let bytes = make_docx(&first, &second);
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();

    let first_edited = make_tbl("T0-updated");
    engine
        .update_table(0, &first_edited, (&fonts, &art))
        .unwrap();
    assert_matches_layout_of(&engine, &make_docx(&first_edited, &second), &fonts, &art);

    let second_edited = make_tbl("T1-updated");
    engine
        .update_table(1, &second_edited, (&fonts, &art))
        .unwrap();
    assert_matches_layout_of(
        &engine,
        &make_docx(&first_edited, &second_edited),
        &fonts,
        &art,
    );
}
