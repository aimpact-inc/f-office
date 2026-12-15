//! The outline of a document (**Outline**): its headings with their levels, text and pages.

use crate::{Address, Document, TextBlock, TextBlockKind};

/// A heading of the document's outline (**Outline entry**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OutlineEntry {
    /// The heading's level, from 0 for the top level to 8: the level that the body's table of
    /// contents gives it when the outline follows that table, else its outline level.
    pub level: u8,
    /// The heading's text on one line: each tab and line break as a space, without the spaces
    /// at its ends.
    pub text: String,
    /// The index of the page of its first line, counted from 0.
    pub page: usize,
    /// The address of its paragraph in the body, which the story text of the body gives too.
    pub address: Address,
}

impl OutlineEntry {
    /// The heading at `address` on page `page` with `level` and `text`, for a caller that
    /// makes its own outline.
    #[must_use]
    pub const fn new(level: u8, text: String, page: usize, address: Address) -> Self {
        Self {
            level,
            text,
            page,
            address,
        }
    }

    /// The outline of the text blocks `blocks` of a body, as [`Document::outline`] gives it,
    /// with the pages that `first_pages` gives the headings: it takes the blocks of the
    /// headings, in order, and gives the index of the page of each one's first line, or none
    /// for one with no line on a page, which the outline then leaves out. A caller whose blocks
    /// carry no pages, such as an editor whose layout keeps its own text map, gives the pages
    /// from where it keeps them.
    #[must_use]
    pub fn of_blocks(
        blocks: &[TextBlock],
        first_pages: impl FnOnce(&[&TextBlock]) -> Vec<Option<usize>>,
    ) -> Vec<Self> {
        let by_toc = blocks.iter().any(|block| block.toc_level.is_some());
        let headings: Vec<(&TextBlock, u8, String)> = blocks
            .iter()
            .filter_map(|block| {
                let level = if by_toc {
                    block.toc_level
                } else {
                    block.outline_level
                }?;
                let TextBlockKind::Paragraph { text, .. } = &block.kind else {
                    return None;
                };
                let text = text.replace(['\t', '\n'], " ").trim().to_owned();
                (!text.is_empty()).then_some((block, level, text))
            })
            .collect();
        let blocks: Vec<&TextBlock> = headings.iter().map(|(block, _, _)| *block).collect();
        headings
            .into_iter()
            .zip(first_pages(&blocks))
            .filter_map(|((block, level, text), page)| {
                Some(Self::new(level, text, page?, block.address.clone()))
            })
            .collect()
    }
}

impl Document {
    /// The headings of the body in the order of the document, each with a line on a page and a
    /// text that is not empty: the paragraphs that the body's table of contents lists, at the
    /// level that it gives them ([`TextBlock::toc_level`]), or, when it lists none, the
    /// paragraphs with an outline level ([`TextBlock::outline_level`]), which the paragraph's
    /// own properties or its styles give, whatever the style's name.
    #[must_use]
    pub fn outline(&self) -> Vec<OutlineEntry> {
        OutlineEntry::of_blocks(self.text_blocks(), |headings| {
            headings
                .iter()
                .map(|block| block.page_indices.as_ref().map(|pages| *pages.start()))
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use f_office_docx::testing::{self, WordParts as _};

    use super::OutlineEntry;
    use crate::test_fonts::{CARLITO_RUN, carlito};
    use crate::{Document, Options};

    /// A heading style whose name is not `heading N`, with the outline level 0.
    const STYLES: &str = r#"<w:style w:type="paragraph" w:styleId="berschrift1"><w:name w:val="Überschrift 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/></w:style>"#;

    fn paragraph(properties: &str, text: &str) -> String {
        format!("<w:p><w:pPr>{properties}</w:pPr><w:r>{CARLITO_RUN}<w:t>{text}</w:t></w:r></w:p>")
    }

    #[test]
    fn takes_the_outline_level_of_the_style_chain_and_of_the_paragraph_whatever_the_style_name() {
        let body = [
            paragraph(r#"<w:pStyle w:val="berschrift1"/>"#, "Einleitung"),
            paragraph(r#"<w:outlineLvl w:val="1"/>"#, " Part\tone "),
            paragraph(r#"<w:pStyle w:val="Heading2"/>"#, "Named, no level"),
            paragraph(r#"<w:outlineLvl w:val="2"/>"#, " "),
        ]
        .concat();
        let docx = testing::docx(&body)
            .word_part("styles", "styles", "styles.xml", "styles", STYLES)
            .zip()
            .unwrap();
        let document = Document::open(&docx, &carlito(), &Options::base())
            .unwrap()
            .value;
        let entry = |level, text: &str, address: &str| {
            OutlineEntry::new(level, text.to_owned(), 0, address.parse().unwrap())
        };
        assert_eq!(
            document.outline(),
            [entry(0, "Einleitung", "p1"), entry(1, "Part one", "p2")]
        );
    }
}
