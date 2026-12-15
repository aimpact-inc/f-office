//! Sections: page size, margins, headers, footers and page numbers that change within a
//! body.

use crate::body::{Block, LineNumberRestart, ParagraphId, Section, SectionStart};

use super::cursor::SectionEntry;
use super::{Layout, PageInfo, SectionLayout};

/// Outcome of stepping one section through [`Layout::flow_section`].
pub(super) enum SectionFlow {
    /// The section had no entry in `self.sections`.
    Missing,
    /// The section's columns balanced and finished in one shot.
    Balanced { end: usize, block_count: usize },
    /// An unbalanced section paused mid-body when `step_blocks` returned `false`.
    Paused,
    /// An unbalanced section finished its body and tail.
    Finished { end: usize, trailing_empty: bool },
}

/// The place of one section among the sections of a layout, from 0. Only [`Layout::adopt`]
/// makes one, after it found its section there, besides [`SectionIndex::FIRST`], and the
/// sections of a layout do not change, so that every index names one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SectionIndex(usize);

impl SectionIndex {
    /// The first section, which every layout has.
    pub(super) const FIRST: Self = Self(0);

    /// Reconstructs a section index from a recorded checkpoint index.
    pub(super) const fn from_raw(index: usize) -> Self {
        Self(index)
    }
}

/// Whether a page number is odd or even. With different odd and even headers, the even
/// numbers take the even header and footer; mirrored margins swap the sides of an even page;
/// and a section that starts on an odd or even page starts on a page of that number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Parity {
    /// An odd number, a right-hand page.
    Odd,
    /// An even number, a left-hand page.
    Even,
}

impl Parity {
    /// The parity of the page number `number`.
    pub(super) const fn of(number: i64) -> Self {
        if number % 2 == 0 {
            Self::Even
        } else {
            Self::Odd
        }
    }
}

impl Layout<'_> {
    /// Runs the steps of section `index` starting at block `begin`, for the walk of
    /// [`super::cursor`].
    ///
    /// A new section (`entry`) starts via [`Self::start_section`]. Unless the section's blocks
    /// started already, the layout takes whether the next section continues on the same page,
    /// whether endnotes flush at this section's end, how a trailing empty section-end paragraph
    /// splits off, and, for a new section, whether its columns balance. For an unbalanced
    /// section, delegates laying out `body_part` to `step_blocks(layout, body_part)`, which
    /// returns `true` once all blocks of `body_part` are placed or `false` to pause
    /// mid-section.
    pub(super) fn flow_section(
        &mut self,
        blocks: &[Block],
        (index, begin): (usize, usize),
        entry: SectionEntry,
        step_blocks: impl FnOnce(&mut Self, &[Block]) -> bool,
    ) -> SectionFlow {
        let Some((raw_end, start)) = self.sections.get(index).map(|s| (s.end, s.start)) else {
            return SectionFlow::Missing;
        };
        if entry == SectionEntry::New && index > 0 {
            self.start_section(index, start);
        }
        let end = raw_end.clamp(begin, blocks.len());
        let part = blocks.get(begin..end).unwrap_or_default();
        // Columns before a continuous section break on the same page share their text evenly;
        // in compatibility mode 15+, a multi-column section flushing endnotes also balances
        // before its endnotes.
        let continuous = self.continues_on_same_page(index + 1);
        let final_section = index + 1 == self.sections.count();
        let flushes_endnotes = self.flushes_section_endnotes(index, final_section);
        let (body_part, trailing_empty_end, suppress_break) =
            Self::section_end_split(part, flushes_endnotes, final_section, continuous);
        if entry != SectionEntry::Entered {
            // The blocks from a restored page on end as the whole section's blocks do.
            self.section_end_paragraph =
                Self::section_end_paragraph_id(part, final_section, continuous);
            self.suppress_trailing_page_break = suppress_break;
        }
        if entry == SectionEntry::New
            && let Some(kind) = self.section_balance_kind(flushes_endnotes, continuous)
        {
            self.balanced_blocks(body_part, kind);
            self.finish_section_tail(
                part,
                body_part.len(),
                trailing_empty_end,
                (flushes_endnotes, final_section, continuous, false),
            );
            return SectionFlow::Balanced {
                end,
                block_count: part.len(),
            };
        }
        if !step_blocks(self, body_part) {
            return SectionFlow::Paused;
        }
        self.section_top = super::columns::SectionTop::Placed;
        let next_is_para = matches!(blocks.get(end), Some(Block::Paragraph(_)));
        self.finish_section_tail(
            part,
            body_part.len(),
            trailing_empty_end,
            (flushes_endnotes, final_section, continuous, next_is_para),
        );
        SectionFlow::Finished {
            end,
            trailing_empty: trailing_empty_end.is_some(),
        }
    }

    fn section_end_paragraph_id(
        part: &[Block],
        final_section: bool,
        continuous: bool,
    ) -> Option<(ParagraphId, bool)> {
        match part.last() {
            Some(Block::Paragraph(paragraph)) if !final_section => Some((paragraph.id, continuous)),
            _ => None,
        }
    }

    /// The empty paragraph that ends a section of one column before a continuous section, when
    /// it shows nothing, stands between the paragraph before it and the next section's first
    /// paragraph without a line, as below balanced columns: the space after of the paragraph
    /// before it stays in the section, and the next paragraph has only the part of its space
    /// before beyond the empty paragraph's space after. The empty paragraph's space before has
    /// no effect.
    ///
    /// Where the target keeps those spaces ([`super::decisions::spaced_section_end`]).
    pub(super) fn hidden_section_end(&mut self, blocks: &[Block]) {
        let Some(blocks) = super::decisions::spaced_section_end(&self.context.quirks, blocks)
        else {
            return;
        };
        if let Some((after, props)) = self.hidden_end(blocks) {
            self.y += after;
            self.section_previous = Some(super::Previous::of(&props));
        }
    }

    /// Whether section `index` starts continuously on the current page (continuous break with the
    /// same page size and orientation as the current section).
    pub(super) fn continues_on_same_page(&self, index: usize) -> bool {
        self.sections.get(index).is_some_and(|next| {
            next.start == SectionStart::Continuous && self.section.same_page_size(&next.section)
        })
    }

    /// Starts a section on a new page, or on this page for a continuous section with the same page
    /// size and orientation.
    pub(super) fn start_section(&mut self, index: usize, start: SectionStart) {
        let from_break = self.page_from_break == Some(self.output.pages.len());
        if start == SectionStart::Continuous && self.continues_on_same_page(index) {
            // The section before ends on this page with its columns.
            self.paint_column_separators();
            self.clip_column_pictures();
            if from_break && self.page_has_no_line() {
                // Nothing of the previous section has taken a line on the page that its page
                // break began, so the continuous section adopts this page directly.
                self.after_break = false;
                self.alone_break = None;
                self.section_previous = self
                    .previous
                    .take()
                    .or_else(|| self.section_previous.take());
                self.adopt(index);
                self.move_to_body_top(self.output.pages.len());
                self.column_top = self.y;
                self.section_top = super::columns::SectionTop::Placed;
                return;
            }
            // The margins, columns, right-to-left column direction, document grid, and line
            // numbering change at once; the page size and the headers change on the next page.
            if let Some(next) = self.sections.get(index).map(|s| s.section) {
                self.take_side_margins(&next);
                self.section.columns = next.columns;
                self.section.right_to_left = next.right_to_left;
                self.section.line_pitch = next.line_pitch;
                self.section.spacing_line_pitch = next.spacing_line_pitch;
                self.section.char_pitch = next.char_pitch;
                self.section.indent_char_space = next.indent_char_space;
                self.adopt_continuous_line_numbers(&next);
                self.set_columns();
                self.section_top = if self.columns.len() > 1 {
                    super::columns::SectionTop::Pending
                } else {
                    super::columns::SectionTop::Placed
                };
            }
            self.pending = Some(index);
            return;
        }
        // A section after a page break starts on the page that the break began, when nothing
        // but empty paragraphs has come onto it. Their line numbers and fills go with them,
        // and the count of numbered lines goes on from the break.
        if from_break && self.items.count() == self.break_numbers.0 {
            self.items.cut(0);
            self.output.line_count = self.break_numbers.1;
            self.break_numbers.0 = 0;
        }
        if !(from_break && self.page_is_empty()) {
            self.new_page();
        }
        // The space after the last paragraph of the section stays on its page.
        self.after_break = false;
        self.alone_break = None;
        self.section_previous = self
            .previous
            .take()
            .or_else(|| self.section_previous.take());
        self.adopt(index);
        let number = self.page_number(self.output.pages.len());
        let other_side = self.needs_restart_blank_page(index);
        let wrong = other_side
            || match start {
                SectionStart::EvenPage => Parity::of(number) != Parity::Even,
                SectionStart::OddPage => Parity::of(number) != Parity::Odd,
                SectionStart::NextPage | SectionStart::Continuous => false,
            };
        if wrong {
            // Word leaves a blank page, without a header or a footer, to start the section on
            // the right side. The section starts on the page after it.
            self.output.blank_pages.push(self.output.pages.len());
            self.new_page();
            self.adopt(index);
        }
        self.move_to_body_top(self.output.pages.len());
        self.column_top = self.y;
        self.section_top = super::columns::SectionTop::Placed;
    }

    /// Whether adopting section `index` on the page now starting puts a restarted page number on
    /// the wrong side under different odd and even headers (`w:evenAndOddHeaders`), requiring a
    /// blank parity page first.
    pub(super) fn needs_restart_blank_page(&self, index: usize) -> bool {
        let restarts = self.sections.get(index).is_some_and(|s| s.restarts_numbers);
        if !self.settings.even_and_odd_headers || !restarts {
            return false;
        }
        let number = self.page_number(self.output.pages.len());
        let right_hand = self.right_hand_next();
        (Parity::of(number) == Parity::Odd) != right_hand
    }

    /// Updates line numbering when a continuous section begins mid-page: enables or disables line
    /// numbers immediately, restarts the counter for `newSection` (or when turning numbering on),
    /// and preserves the running page counter and start offset for `newPage` until the next page.
    fn adopt_continuous_line_numbers(&mut self, next: &Section) {
        match (self.section.line_numbers, next.line_numbers) {
            (_, None) => {
                self.section.line_numbers = None;
                self.output.line_count.0 = 0;
            }
            (None, Some(next)) => {
                if next.restart != LineNumberRestart::Continuous {
                    self.output.line_count.0 = 0;
                }
                self.section.line_numbers = Some(next);
            }
            (Some(_), Some(next)) if next.restart == LineNumberRestart::NewSection => {
                self.output.line_count.0 = 0;
                self.section.line_numbers = Some(next);
            }
            (Some(prev), Some(mut next)) if next.restart == LineNumberRestart::NewPage => {
                next.start = prev.start;
                self.section.line_numbers = Some(next);
            }
            (Some(_), Some(next)) => {
                self.section.line_numbers = Some(next);
            }
        }
    }

    /// Whether the page being filled is a right-hand page for a section that restarts its page
    /// numbers: by its place in the document, the odd places, or by the number of the page
    /// before it, after which it takes the other side; the first page is a right-hand page.
    fn right_hand_next(&self) -> bool {
        super::decisions::restart_side(
            &self.context.quirks,
            || self.output.pages.len().is_multiple_of(2),
            || {
                self.output
                    .page_infos
                    .last()
                    .is_none_or(|before| Parity::of(before.number) == Parity::Even)
            },
        )
    }

    /// Makes a section the current one from the page being filled on.
    pub(super) fn adopt(&mut self, index: usize) {
        let Some((section, restarts)) = self
            .sections
            .get(index)
            .map(|s| (s.section, s.restarts_numbers))
        else {
            return;
        };
        let next = self
            .output
            .page_infos
            .last()
            .map_or(section.first_page_number, |p| p.number.saturating_add(1));
        self.number_start = if restarts {
            section.first_page_number
        } else {
            next
        };
        let restart = section.line_numbers.map(|n| n.restart);
        if restart != Some(LineNumberRestart::Continuous) {
            self.output.line_count.0 = 0;
        }
        self.section = section;
        self.take_section_device();
        self.section_index = SectionIndex(index);
        self.section_first_page = self.output.pages.len();
        self.section_title_page = Some(self.output.pages.len());
        self.take_side_margins(&section);
        self.set_columns();
        self.measure_body();
        self.start_wraps();
    }

    /// The section and the number of a page, finished or being filled.
    pub(super) fn page_info(&self, index: usize) -> PageInfo {
        if let Some(info) = self.output.page_infos.get(index) {
            return *info;
        }
        let offset = index.saturating_sub(self.section_first_page);
        PageInfo {
            section: self.section_index,
            number: self
                .number_start
                .saturating_add(f_office_units::count_factor(offset)),
            first: self.section_title_page == Some(index),
        }
    }

    /// The section `index` of the flow.
    pub(super) fn section_layout(&self, index: SectionIndex) -> &SectionLayout {
        // `get` finds every index that `adopt` made. A lookup by a number gives an `Option`,
        // and the workspace lints refuse `expect` and indexing, so a release build gives the
        // first section for the case that no index can reach; a debug build, as the tests
        // run, stops there.
        debug_assert!(
            index.0 < self.sections.count(),
            "a section index names a section of its layout"
        );
        self.sections
            .get(index.0)
            .unwrap_or_else(|| self.sections.first())
    }

    /// The page settings of a section, with its own side margins.
    pub(super) fn section_of(&self, index: SectionIndex) -> Section {
        self.section_layout(index).section
    }

    /// Whether the page currently being filled (or the page of the active header/footer story)
    /// has an even page number, used to flip `inside`/`outside` horizontal alignment.
    pub(super) fn current_page_is_even(&self) -> bool {
        let number = self.story_pages().map_or_else(
            || self.page_number(self.output.pages.len()),
            |(page, _)| page,
        );
        matches!(Parity::of(number), Parity::Even)
    }

    /// The section of the page `index`, with the side margins of its side.
    pub(super) fn page_section(&self, index: usize) -> Section {
        let info = self.page_info(index);
        let section = self.section_of(info.section);
        let even = matches!(Parity::of(info.number), Parity::Even);
        let (left, right) = section.side_margins(self.settings.side_margins, even);
        Section {
            right,
            left,
            ..section
        }
    }

    /// Lays out on the printer's dots of the current section's page size and orientation.
    pub(super) fn take_section_device(&mut self) {
        self.device = self.device.with_page(
            self.section.width,
            self.section.height,
            self.section.orientation,
        );
    }

    /// Gives the page being filled the side margins of `section` for its side.
    pub(super) fn take_side_margins(&mut self, section: &Section) {
        let number = self.page_number(self.output.pages.len());
        let even = matches!(Parity::of(number), Parity::Even);
        (self.section.left, self.section.right) =
            section.side_margins(self.settings.side_margins, even);
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::Parity;
    use crate::body::Body;
    use crate::layout::testing::{Fake, base_context, find, p, parse, sections_of};
    use crate::layout::{Context, Layout, Stories};
    use crate::ns::W;
    use crate::quirks::{BodyFieldResults, RestartSide};
    use crate::reader::PartReader;
    use crate::styles::{FontTable, Settings, Styles, Theme};
    use crate::text::{Shaper, ShaperSettings};

    /// The page, from 0, of the second section's first glyph in a body of two sections under
    /// different headers of odd and even pages: the first starts its page numbers at `first`
    /// and holds `pages` pages, and the second starts on the next page and restarts its
    /// numbers at `restart`, on the base target with the restart side `side`.
    fn second_section_page(side: RestartSide, first: u32, pages: usize, restart: u32) -> usize {
        let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
        let mut body = String::new();
        for _ in 1..pages {
            body.push_str(&p("A"));
            body.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#);
        }
        write!(
            body,
            r#"<w:p><w:pPr><w:sectPr>{page}<w:pgNumType w:start="{first}"/></w:sectPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#
        )
        .unwrap();
        body.push_str(&p("B"));
        write!(
            body,
            r#"<w:sectPr>{page}<w:pgNumType w:start="{restart}"/></w:sectPr>"#
        )
        .unwrap();
        let doc = parse(&format!(r#"<w:body xmlns:w="{W}">{body}</w:body>"#));
        let quirks = crate::profile::Profile::base().with_variant(side).quirks();
        let settings = Settings {
            even_and_odd_headers: true,
            ..Settings::default()
        };
        let body = Body::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            (
                crate::reader::settings::ReaderSettings::of(&quirks)
                    .with_body_results(BodyFieldResults::ComputesFields),
                settings.mode_rules,
            ),
        );
        let styles = Styles::default();
        let sections = sections_of(&body, &Stories::default());
        let context = Context {
            quirks,
            ..base_context(&styles, &settings)
        };
        let stories = context.for_stories();
        let (theme, fonts) = (Theme::default(), FontTable::default());
        let list = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
        )
        .run_with_wraps(&body)
        .list;
        find(&list, 'B').0
    }

    #[test]
    fn a_restarted_section_takes_its_side_from_the_number_of_the_page_before_where_the_target_does()
    {
        // The first number, the pages and the restart of each case. After a first page
        // numbered 1, both variants make the second page a left-hand page: a restart at 1 leaves
        // a blank page, one at 2 none. After a first page numbered 2, the second page is a
        // left-hand page by its place and a right-hand page by the number before it. After
        // pages 42 and 43, the third page is a right-hand page by its place and a left-hand page
        // by the number before it.
        let cases = [(1, 1, 1), (1, 1, 2), (2, 1, 1), (2, 1, 2), (42, 2, 1)];
        let pages = |side| {
            cases.map(|(first, count, restart)| second_section_page(side, first, count, restart))
        };
        assert_eq!(pages(RestartSide::Place), [2, 1, 2, 1, 2]);
        assert_eq!(pages(RestartSide::PreviousNumber), [2, 1, 1, 2, 3]);
    }

    #[test]
    fn tells_odd_and_even_page_numbers_apart_also_below_one() {
        let parities = [-3, -2, 0, 1, 2, 7].map(Parity::of);
        assert_eq!(
            parities,
            [
                Parity::Odd,
                Parity::Even,
                Parity::Even,
                Parity::Odd,
                Parity::Even,
                Parity::Odd
            ]
        );
    }

    fn flow_body_with_quirks<R>(
        xml: &str,
        quirks: &crate::quirks::Quirks,
        read: impl FnOnce(&Layout<'_>) -> R,
    ) -> R {
        let doc = parse(xml);
        let settings = Settings::default();
        let body = Body::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            (
                crate::reader::settings::ReaderSettings::of(quirks),
                settings.mode_rules,
            ),
        );
        let styles = Styles::default();
        let sections = sections_of(&body, &Stories::default());
        let context = Context {
            quirks: *quirks,
            ..base_context(&styles, &settings)
        };
        let stories = context.for_stories();
        let (theme, fonts) = (Theme::default(), FontTable::default());
        let mut layout = Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
        );
        layout.sections_flow(&body.blocks);
        read(&layout)
    }

    fn flow_body<R>(xml: &str, read: impl FnOnce(&Layout<'_>) -> R) -> R {
        flow_body_with_quirks(xml, &crate::profile::Profile::base().quirks(), read)
    }

    #[test]
    fn continuous_section_adopts_empty_page_started_by_page_break() {
        let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
        let run = |extra_empty: bool| {
            let empty = if extra_empty { "<w:p/>" } else { "" };
            let xml = format!(
                r#"<w:body xmlns:w="{W}">{p1}<w:p><w:r><w:br w:type="page"/></w:r></w:p>{empty}<w:p><w:pPr><w:sectPr>{page}</w:sectPr></w:pPr></w:p>{p2}<w:sectPr><w:type w:val="continuous"/>{page}</w:sectPr></w:body>"#,
                p1 = p("A"),
                p2 = p("B"),
            );
            flow_body(&xml, |layout| layout.page_info(1))
        };
        // No line of section 1 on page 2 -> continuous section 2 adopts page 2 immediately.
        let adopted = run(false);
        assert_eq!(adopted.section.0, 1);
        assert!(adopted.first);
        // An extra empty paragraph on page 2 keeps section 1 on page 2.
        let kept = run(true);
        assert_eq!(kept.section.0, 0);
    }

    #[test]
    fn continuous_section_with_different_page_size_starts_new_page() {
        let letter = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
        let a4 = r#"<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
        let tall_margin = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="2880" w:right="1440" w:bottom="2880" w:left="1440"/>"#;
        let run = |s2_props: &str, s2_body: &str| {
            let xml = format!(
                r#"<w:body xmlns:w="{W}">{p1}<w:p><w:pPr><w:sectPr>{letter}</w:sectPr></w:pPr></w:p>{s2_body}<w:sectPr><w:type w:val="continuous"/>{s2_props}</w:sectPr></w:body>"#,
                p1 = p("A"),
            );
            flow_body(&xml, |layout| {
                (layout.output.pages.len() + 1, layout.section.width)
            })
        };
        // Letter -> A4 continuous section forces page 2 even with only empty paragraphs.
        let (pages_a4, width_a4) = run(a4, "<w:p/>");
        assert_eq!(pages_a4, 2);
        assert_eq!(width_a4, f_office_units::Length::from_twips(11906).unwrap());
        // Same page size with changed top/bottom margins stays on page 1.
        let (pages_mar, _) = run(tall_margin, &p("B"));
        assert_eq!(pages_mar, 1);
    }

    #[test]
    fn continuous_section_restart_inserts_blank_parity_page_on_overflow() {
        let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
        let run = |s1_lines: usize, s2_start: u32, even_odd: bool| {
            let mut s1 = String::new();
            for _ in 1..s1_lines {
                s1.push_str(
                    r#"<w:p><w:pPr><w:spacing w:line="480" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
                );
            }
            let xml = format!(
                r#"<w:body xmlns:w="{W}">{s1}<w:p><w:pPr><w:spacing w:line="480" w:lineRule="exact"/><w:sectPr>{page}</w:sectPr></w:pPr><w:r><w:t>a</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:line="480" w:lineRule="exact"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p><w:sectPr><w:type w:val="continuous"/>{page}<w:pgNumType w:start="{s2_start}"/></w:sectPr></w:body>"#
            );
            let doc = parse(&xml);
            let quirks = crate::profile::Profile::base().quirks();
            let settings = Settings {
                even_and_odd_headers: even_odd,
                ..Settings::default()
            };
            let body = Body::read(
                &mut PartReader::new(&doc),
                doc.root().unwrap(),
                (
                    crate::reader::settings::ReaderSettings::of(&quirks),
                    settings.mode_rules,
                ),
            );
            let styles = Styles::default();
            let sections = sections_of(&body, &Stories::default());
            let context = Context {
                quirks,
                ..base_context(&styles, &settings)
            };
            let stories = context.for_stories();
            let (theme, fonts) = (Theme::default(), FontTable::default());
            let layout = Layout::new(
                (&context, &stories),
                &sections,
                Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
            );
            layout.run_with_wraps(&body).list.pages().len()
        };
        // Fits on page 1 -> stays on 1 page even after flushing the final page.
        assert_eq!(run(2, 1, true), 1);
        // Overflows odd page 1 onto even page 2 with start=1 (odd) and evenAndOddHeaders ->
        // inserts blank page 2 and puts section 2 on odd page 3.
        assert_eq!(run(27, 1, true), 3);
        // Without evenAndOddHeaders, no blank page is inserted.
        assert_eq!(run(27, 1, false), 2);
        // Matching parity (start=2 on even page 2) inserts no blank page.
        assert_eq!(run(27, 2, true), 2);
    }

    fn grid_section_block(tag: &str, break_sect: Option<&str>) -> String {
        let run_para = |text: &str, ppr: &str| {
            format!(
                r#"<w:p><w:pPr>{ppr}</w:pPr><w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
            )
        };
        let p1 = run_para(&format!("{tag}_A"), "");
        let p2 = run_para(
            &format!("{tag}_BL"),
            r#"<w:spacing w:beforeLines="100" w:after="0" w:line="240" w:lineRule="auto"/>"#,
        );
        let p3_ppr = match break_sect {
            Some(sect) => format!(r#"<w:ind w:firstLineChars="200"/>{sect}"#),
            None => r#"<w:ind w:firstLineChars="200"/>"#.to_string(),
        };
        let p3 = run_para(&format!("{tag}_FC"), &p3_ppr);
        format!("{p1}{p2}{p3}")
    }

    fn glyph_positions(
        layout: &Layout<'_>,
    ) -> std::collections::BTreeMap<String, (f_office_units::Length, f_office_units::Length)> {
        let mut positions = std::collections::BTreeMap::new();
        for idx in 0..layout.items.count() {
            if let Some(f_office_paint::Item::Glyphs(run)) = layout.items.item(idx)
                && let Some(first) = run.glyphs.first()
            {
                positions.insert(run.text.clone(), (first.x, first.y));
            }
        }
        positions
    }

    #[test]
    fn continuous_section_adopts_document_grid_mid_page() {
        let page = r#"<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="720" w:right="1440" w:bottom="720" w:left="1440"/>"#;
        let s1 = format!("<w:sectPr>{page}</w:sectPr>");
        let s2 = format!(
            r#"<w:sectPr><w:type w:val="continuous"/>{page}<w:docGrid w:type="lines" w:linePitch="480" w:charSpace="4096"/></w:sectPr>"#
        );
        let s3 = format!(
            r#"<w:sectPr><w:type w:val="continuous"/>{page}<w:docGrid w:type="linesAndChars" w:linePitch="360" w:charSpace="8192"/></w:sectPr>"#
        );
        let s4 = format!(r#"<w:sectPr><w:type w:val="continuous"/>{page}</w:sectPr>"#);
        let xml = format!(
            r#"<w:body xmlns:w="{W}">{b1}{b2}{b3}{b4}{s4}</w:body>"#,
            b1 = grid_section_block("S1", Some(&s1)),
            b2 = grid_section_block("S2", Some(&s2)),
            b3 = grid_section_block("S3", Some(&s3)),
            b4 = grid_section_block("S4", None),
        );
        let (pages, final_section, pos_map) = flow_body(&xml, |layout| {
            (
                layout.output.pages.len() + 1,
                layout.section,
                glyph_positions(layout),
            )
        });
        assert_eq!(pages, 1);
        assert_eq!(
            (
                final_section.line_pitch,
                final_section.spacing_line_pitch,
                final_section.char_pitch,
                final_section.indent_char_space,
            ),
            (None, None, None, None),
        );

        let pt = |n: i64| f_office_units::Length::from_points(n).unwrap();
        let dy = |a: &str, b: &str| pos_map[b].1 - pos_map[a].1;
        let dx = |a: &str, b: &str| pos_map[b].0 - pos_map[a].0;
        assert_eq!(
            (
                dy("S2_A", "S2_BL"),
                dy("S2_BL", "S2_FC"),
                dx("S2_A", "S2_FC")
            ),
            (pt(48), pt(24), pt(24)),
        );
        assert_eq!(
            (
                dy("S3_A", "S3_BL"),
                dy("S3_BL", "S3_FC"),
                dx("S3_A", "S3_FC")
            ),
            (pt(36), pt(18), pt(28)),
        );
        assert_eq!(
            (
                dy("S4_A", "S4_BL"),
                dy("S4_BL", "S4_FC"),
                dx("S4_A", "S4_FC")
            ),
            (dy("S1_A", "S1_BL"), dy("S1_BL", "S1_FC"), pt(24)),
        );
    }

    #[test]
    fn continuous_section_lines_and_chars_sets_all_grid_fields() {
        let page = r#"<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="720" w:right="1440" w:bottom="720" w:left="1440"/>"#;
        let s1 = format!("<w:sectPr>{page}</w:sectPr>");
        let s3 = format!(
            r#"<w:sectPr><w:type w:val="continuous"/>{page}<w:docGrid w:type="linesAndChars" w:linePitch="360" w:charSpace="8192"/></w:sectPr>"#
        );
        let xml = format!(
            r#"<w:body xmlns:w="{W}">{b1}{b3}{s3}</w:body>"#,
            b1 = grid_section_block("S1", Some(&s1)),
            b3 = grid_section_block("S3", None),
        );
        let section = flow_body(&xml, |layout| layout.section);
        let pt = |n: i64| f_office_units::Length::from_points(n).unwrap();
        assert_eq!(
            (
                section.line_pitch,
                section.spacing_line_pitch,
                section.char_pitch,
                section.indent_char_space,
            ),
            (Some(pt(18)), Some(pt(18)), Some(pt(2)), Some(pt(2))),
        );
    }

    #[test]
    fn continuous_section_adopts_and_reverts_bidi_columns() {
        let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
        let s1 = format!(r#"<w:sectPr>{page}<w:cols w:space="720"/></w:sectPr>"#);
        let s2 = format!(
            r#"<w:sectPr><w:type w:val="continuous"/>{page}<w:cols w:num="2" w:space="720"/><w:bidi/></w:sectPr>"#
        );
        let s3 = format!(
            r#"<w:sectPr><w:type w:val="continuous"/>{page}<w:cols w:num="2" w:space="720"/></w:sectPr>"#
        );
        let br = r#"<w:r><w:br w:type="column"/></w:r>"#;
        let xml = format!(
            r#"<w:body xmlns:w="{W}">
                <w:p><w:pPr>{s1}</w:pPr><w:r><w:t>HEAD</w:t></w:r></w:p>
                <w:p><w:r><w:t>RTL_C1</w:t></w:r></w:p>
                <w:p><w:pPr>{s2}</w:pPr>{br}<w:r><w:t>RTL_C2</w:t></w:r></w:p>
                <w:p><w:r><w:t>LTR_C1</w:t></w:r></w:p>
                <w:p>{br}<w:r><w:t>LTR_C2</w:t></w:r></w:p>
                {s3}
            </w:body>"#
        );
        let run = |mode: crate::quirks::RightToLeftSectionColumns| {
            let mut quirks = crate::profile::Profile::base().quirks();
            quirks.right_to_left_section_columns = mode;
            flow_body_with_quirks(&xml, &quirks, |layout| {
                (layout.section.right_to_left, glyph_positions(layout))
            })
        };
        let pt = |n: i64| f_office_units::Length::from_points(n).unwrap();
        let (rtl_flag, mirrored) = run(crate::quirks::RightToLeftSectionColumns::FromRight);
        assert!(!rtl_flag);
        assert_eq!(mirrored["RTL_C1"].0, pt(324));
        assert_eq!(mirrored["RTL_C2"].0, pt(72));
        assert_eq!(mirrored["LTR_C1"].0, pt(72));
        assert_eq!(mirrored["LTR_C2"].0, pt(324));

        let (_, unmirrored) = run(crate::quirks::RightToLeftSectionColumns::FromLeft);
        assert_eq!(unmirrored["RTL_C1"].0, pt(72));
        assert_eq!(unmirrored["RTL_C2"].0, pt(324));
    }
}
