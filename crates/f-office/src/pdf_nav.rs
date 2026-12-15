//! Builds deterministic PDF link annotations and document outline entries from a laid-out
//! [`Document`]'s text map and heading outline.

use std::collections::HashMap;

use f_office_paint::Turn;
use f_office_pdf::{
    PdfDestination, PdfLink, PdfLinkTarget, PdfNavigation, PdfOutlineItem, PdfRect,
};
use f_office_units::Length;

use crate::{Document, LineTurn, LinkTarget, StoryParagraph, TextCluster, TextLine, TextStory};

/// Adjacent horizontal clusters within 0.05 pt on the same line merge into one link rectangle.
const MERGE_GAP_UNITS: i64 = Length::UNITS_PER_POINT / 20;

/// Builds [`PdfNavigation`] (external URI links, internal bookmark destinations, and heading
/// outlines) from `document`'s laid-out text map and outline.
pub(crate) fn build(document: &Document) -> PdfNavigation {
    let page_count = document.page_count();
    if page_count == 0 {
        return PdfNavigation::default();
    }
    let page_indices: Vec<usize> = (0..page_count).collect();
    let page_lines = document.text_maps(&page_indices);

    // Collect every distinct story present on any page in deterministic reading order.
    let mut stories: Vec<TextStory> = Vec::new();
    let mut story_paragraphs: HashMap<TextStory, Vec<StoryParagraph>> = HashMap::new();
    for lines in &page_lines {
        for line in lines {
            story_paragraphs.entry(line.story).or_insert_with(|| {
                stories.push(line.story);
                document.story_text(line.story)
            });
        }
    }

    let bookmarks = resolve_bookmarks(&stories, &story_paragraphs, &page_lines);
    let links = collect_links(&page_lines, &story_paragraphs, &bookmarks);
    let outlines = collect_outlines(document, &story_paragraphs, &page_lines);

    PdfNavigation::new(links, outlines)
}

/// Maps every bookmark name in the document to the page and top-left offset of the line holding
/// its start byte.
fn resolve_bookmarks<'a>(
    stories: &[TextStory],
    story_paragraphs: &'a HashMap<TextStory, Vec<StoryParagraph>>,
    page_lines: &[Vec<TextLine>],
) -> HashMap<&'a str, PdfDestination> {
    let mut out = HashMap::new();
    for &story in stories {
        let Some(paragraphs) = story_paragraphs.get(&story) else {
            continue;
        };
        for (para_idx, paragraph) in paragraphs.iter().enumerate() {
            for bookmark in &paragraph.bookmarks {
                if out.contains_key(bookmark.name.as_str()) {
                    continue;
                }
                if let Some(dest) =
                    find_offset_destination(page_lines, story, para_idx, bookmark.offset_byte)
                {
                    out.insert(bookmark.name.as_str(), dest);
                }
            }
        }
    }
    out
}

/// Finds the destination `(page, left, top)` of `(story, paragraph, offset_byte)` across pages.
fn find_offset_destination(
    page_lines: &[Vec<TextLine>],
    story: TextStory,
    paragraph: usize,
    offset_byte: u32,
) -> Option<PdfDestination> {
    let mut fallback: Option<PdfDestination> = None;
    for (page_idx, lines) in page_lines.iter().enumerate() {
        let mut matched: Option<&TextLine> = None;
        for line in lines {
            if line.story != story || line.paragraph != paragraph {
                continue;
            }
            if fallback.is_none() {
                let (left, top) = line_origin_on_page(line);
                fallback = Some(PdfDestination::new(page_idx, Some(left), Some(top)));
            }
            if line.start <= offset_byte && offset_byte <= line.end {
                matched = Some(line);
            }
        }
        if let Some(line) = matched {
            let (left, top) = line_origin_on_page(line);
            return Some(PdfDestination::new(page_idx, Some(left), Some(top)));
        }
    }
    fallback
}

/// Collects clickable link annotations on every page in deterministic reading order.
fn collect_links(
    page_lines: &[Vec<TextLine>],
    story_paragraphs: &HashMap<TextStory, Vec<StoryParagraph>>,
    bookmarks: &HashMap<&str, PdfDestination>,
) -> Vec<PdfLink> {
    let mut links = Vec::new();
    for (page_idx, lines) in page_lines.iter().enumerate() {
        for line in lines {
            let Some(paragraph) = story_paragraphs
                .get(&line.story)
                .and_then(|paras| paras.get(line.paragraph))
            else {
                continue;
            };
            for link in &paragraph.links {
                if link.start_byte >= line.end || line.start >= link.end_byte {
                    continue;
                }
                let target = match &link.target {
                    LinkTarget::External(uri) => {
                        if uri.is_empty() {
                            continue;
                        }
                        PdfLinkTarget::Uri(uri.clone())
                    }
                    LinkTarget::Bookmark(name) => {
                        let Some(&dest) = bookmarks.get(name.as_str()) else {
                            continue;
                        };
                        PdfLinkTarget::Destination(dest)
                    }
                    _ => continue,
                };
                for rect in link_line_rects(line, link.start_byte, link.end_byte) {
                    links.push(PdfLink::new(page_idx, rect, target.clone()));
                }
            }
        }
    }
    links
}

/// Builds PDF outline entries from [`Document::outline`], attaching the laid-out vertical position
/// of each heading on its start page when present in the body text map.
fn collect_outlines(
    document: &Document,
    story_paragraphs: &HashMap<TextStory, Vec<StoryParagraph>>,
    page_lines: &[Vec<TextLine>],
) -> Vec<PdfOutlineItem> {
    let body_paragraphs = story_paragraphs.get(&TextStory::Body);
    let mut address_to_para: HashMap<&crate::Address, usize> = HashMap::new();
    if let Some(paragraphs) = body_paragraphs {
        for (idx, para) in paragraphs.iter().enumerate() {
            if let Some(ref addr) = para.head.address {
                address_to_para.entry(addr).or_insert(idx);
            }
        }
    }

    document
        .outline()
        .into_iter()
        .map(|entry| {
            let dest = address_to_para
                .get(&entry.address)
                .and_then(|&para_idx| {
                    page_lines.get(entry.page).and_then(|lines| {
                        lines
                            .iter()
                            .find(|line| {
                                line.story == TextStory::Body && line.paragraph == para_idx
                            })
                            .map(|line| {
                                let (left, top) = line_origin_on_page(line);
                                PdfDestination::new(entry.page, Some(left), Some(top))
                            })
                    })
                })
                .unwrap_or_else(|| PdfDestination::new(entry.page, None, None));
            PdfOutlineItem::new(entry.level, entry.text, dest)
        })
        .collect()
}

/// Computes merged clickable rectangles on `line` for the paragraph byte range `start_byte..end_byte`.
fn link_line_rects(line: &TextLine, start_byte: u32, end_byte: u32) -> Vec<PdfRect> {
    if line.height <= Length::ZERO {
        return Vec::new();
    }
    let mut spans: Vec<(Length, Length)> = Vec::new();
    for cluster in &line.clusters {
        if let Some((left, right)) = cluster_overlap(cluster, start_byte, end_byte) {
            spans.push((left, right));
        }
    }
    if spans.is_empty() {
        return Vec::new();
    }
    spans.sort_by_key(|&(left, right)| (left, right));

    let mut merged: Vec<(Length, Length)> = Vec::with_capacity(spans.len());
    for (left, right) in spans {
        if let Some(last) = merged.last_mut()
            && left.units() <= last.1.units().saturating_add(MERGE_GAP_UNITS)
        {
            last.1 = last.1.max(right);
        } else {
            merged.push((left, right));
        }
    }

    merged
        .into_iter()
        .filter_map(|(left, right)| {
            let width = right - left;
            if width <= Length::ZERO {
                return None;
            }
            Some(frame_rect_to_page(
                left,
                line.top,
                width,
                line.height,
                line.turn.as_ref(),
            ))
        })
        .collect()
}

/// Returns the horizontal `(left, right)` slice of `cluster` covered by `start_byte..end_byte`.
fn cluster_overlap(
    cluster: &TextCluster,
    start_byte: u32,
    end_byte: u32,
) -> Option<(Length, Length)> {
    if cluster.end <= start_byte || end_byte <= cluster.start {
        return None;
    }
    let left = cluster.left.min(cluster.right);
    let right = cluster.left.max(cluster.right);
    if right <= left {
        return None;
    }
    Some((left, right))
}

/// Maps the start of `line` (left, top) into page coordinates, accounting for rotated frames.
fn line_origin_on_page(line: &TextLine) -> (Length, Length) {
    let rect = frame_rect_to_page(
        line.left,
        line.top,
        Length::ZERO,
        line.height.max(Length::ZERO),
        line.turn.as_ref(),
    );
    (rect.x, rect.y)
}

/// Converts a rectangle in line-frame coordinates into an axis-aligned bounding rectangle on the
/// page, transforming all four corners when `turn` is present.
fn frame_rect_to_page(
    x: Length,
    y: Length,
    width: Length,
    height: Length,
    turn: Option<&LineTurn>,
) -> PdfRect {
    let Some(turn) = turn else {
        return PdfRect::new(x, y, width, height);
    };
    let [first, c1, c2, c3] = [
        turn_point(turn, x, y),
        turn_point(turn, x + width, y),
        turn_point(turn, x, y + height),
        turn_point(turn, x + width, y + height),
    ];
    let mut min_x = first.0;
    let mut max_x = first.0;
    let mut min_y = first.1;
    let mut max_y = first.1;
    for (cx, cy) in [c1, c2, c3] {
        min_x = min_x.min(cx);
        max_x = max_x.max(cx);
        min_y = min_y.min(cy);
        max_y = max_y.max(cy);
    }
    PdfRect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Applies `turn` to `(x, y)` in frame coordinates, returning page coordinates in `Length`.
fn turn_point(turn: &LineTurn, x: Length, y: Length) -> (Length, Length) {
    let dx = i128::from(x.units() - turn.from.0.units());
    let dy = i128::from(y.units() - turn.from.1.units());
    let scale = i128::from(Turn::SCALE);
    let px = (i128::from(turn.turn.xx) * dx + i128::from(turn.turn.xy) * dy) / scale;
    let py = (i128::from(turn.turn.yx) * dx + i128::from(turn.turn.yy) * dy) / scale;
    let out_x = turn
        .to
        .0
        .units()
        .saturating_add(i64::try_from(px).unwrap_or(0));
    let out_y = turn
        .to
        .1
        .units()
        .saturating_add(i64::try_from(py).unwrap_or(0));
    (Length::from_units(out_x), Length::from_units(out_y))
}
