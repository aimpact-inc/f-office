//! The hyperlinks of a page with their boxes, where a bookmark of the text starts, and the line
//! of a text place on a page, for a link that goes to a bookmark.

use f_office::{Address, StoryLink, TextStory};

use super::reading::readable;
use super::{Line, PageBox, StoryOffset, TextPlace, TextRange, Texts};

/// A hyperlink that a page shows (**Page link**): its story link, the text that shows it, and
/// the boxes of that text on the page, which the shell's keys move through.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PageLink {
    /// The link.
    pub link: StoryLink,
    /// The text of its bytes, without the inline objects and the spaces at its ends.
    pub text: String,
    /// The boxes of its text on the page, in points, in the order of the page's lines.
    pub boxes: Vec<PageBox>,
}

impl Texts {
    /// The hyperlinks of page `page` in the reading order of its text map: each link of a
    /// paragraph once, from the first line of the page that shows a part of it, with its text
    /// and its boxes on the page. A link inside another comes after it. A link that shows no
    /// text on the page is left out. Empty for a page whose text map the shell has not given.
    pub(crate) fn page_links(&self, page: usize) -> Vec<PageLink> {
        let mut seen: Vec<(TextStory, usize, usize)> = Vec::new();
        let mut links = Vec::new();
        for line in self.lines(page) {
            let Some(paragraph) = self.paragraphs(line.story).get(line.paragraph) else {
                continue;
            };
            for (index, link) in paragraph.links.iter().enumerate() {
                let key = (line.story, line.paragraph, index);
                if !shows(line, link) || seen.contains(&key) {
                    continue;
                }
                seen.push(key);
                let range = TextRange {
                    story: line.story,
                    start: line.at(link.start_byte),
                    end: line.at(link.end_byte),
                };
                let boxes = self.boxes(range, |at| at == page);
                let bytes = link.start_byte as usize..link.end_byte as usize;
                let text = paragraph.text.get(bytes).map_or_else(String::new, readable);
                if !boxes.is_empty() {
                    links.push(PageLink {
                        link: link.clone(),
                        text,
                        boxes,
                    });
                }
            }
        }
        links
    }

    /// The place where the bookmark `name` starts, with the address of its paragraph, in the
    /// first story text that the shell gave and that holds it. None when none holds it.
    pub(crate) fn bookmark(&self, name: &str) -> Option<(TextPlace, Option<&Address>)> {
        self.stories.iter().find_map(|(story, paragraphs)| {
            paragraphs
                .iter()
                .enumerate()
                .find_map(|(index, paragraph)| {
                    let bookmark =
                        (paragraph.bookmarks.iter()).find(|bookmark| bookmark.name == name)?;
                    let place = TextPlace {
                        story: *story,
                        at: StoryOffset {
                            paragraph: index,
                            offset: bookmark.offset_byte,
                        },
                        line_end: false,
                    };
                    Some((place, paragraph.head.address.as_ref()))
                })
        })
    }

    /// Whether page `page` holds a line of the paragraph of `place`.
    pub(crate) fn has_paragraph(&self, page: usize, place: TextPlace) -> bool {
        self.lines(page)
            .iter()
            .any(|line| line.story == place.story && line.paragraph == place.at.paragraph)
    }

    /// The top in points on page `page` of the line there that holds `place`: the last line of
    /// its paragraph that starts at or before it and ends at or after it, so that a place at a
    /// wrap belongs to the line after. For a turned line, the top of the box that holds it on
    /// the page. None when the page holds no such line.
    pub(crate) fn place_top(&self, page: usize, place: TextPlace) -> Option<f64> {
        let offset = place.at.offset;
        self.lines(page)
            .iter()
            .rev()
            .find(|line| {
                line.story == place.story
                    && line.paragraph == place.at.paragraph
                    && line.start <= offset
                    && offset <= line.end
            })
            .map(|line| line.page_box(page, line.span()).top)
    }
}

/// Whether `shown` shows a part of `link`'s bytes.
fn shows(shown: &Line, link: &StoryLink) -> bool {
    link.start_byte < shown.text_end() && shown.start < link.end_byte
}
