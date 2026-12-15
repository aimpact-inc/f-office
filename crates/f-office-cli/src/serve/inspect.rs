//! Pure document inspection helpers for the local server: fidelity serialization, outline,
//! line/address boxes, highlight path resolution, and the engine's full-text search.

use std::collections::HashMap;

use f_office::{
    Document, FidelityReport, FontMatchKind, MatchBox, SearchOptions, SearchQuery, TextLine,
    TextStory,
};
use serde::{Deserialize, Serialize};

use super::state::{FidelitySummary, PageSizePt};

/// Geometry box in typographic points (`1/72` inch) from a page's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct RectPt {
    /// Distance from page left edge in points.
    pub(crate) left: f64,
    /// Distance from page top edge in points.
    pub(crate) top: f64,
    /// Width in points.
    pub(crate) width: f64,
    /// Height in points.
    pub(crate) height: f64,
}

/// One highlight entry matching `@f-office/docs`'s `HighlightItem` shape (0-based page).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct HighlightItemJson {
    /// Element address or caller identifier (e.g. `"p12"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) id: Option<String>,
    /// 0-based page index.
    pub(crate) page: usize,
    /// Rectangles in typographic points.
    pub(crate) rects: Vec<RectPt>,
    /// Optional highlight style kind (`"agent-edit"`, `"selection"`, `"annotation"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kind: Option<String>,
}

/// Heading entry matching `@f-office/docs`'s `OutlineEntry` shape.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OutlineEntryJson {
    /// The heading's level, from 0 for the top level to 8.
    pub(crate) level: u8,
    /// Heading plain text.
    pub(crate) text: String,
    /// 0-based page index where the heading begins.
    pub(crate) page: usize,
}

/// Serialized fidelity report matching `@f-office/docs`'s `FidelityReport` schema.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FidelityReportJson {
    /// `"exact"`, `"approximate"`, or `"degraded"`.
    pub(crate) level: String,
    /// Requested fonts sorted worst-first.
    pub(crate) fonts: Vec<FontStatusJson>,
    /// Grouped missing glyphs.
    pub(crate) missing_glyphs: Vec<MissingGlyphJson>,
    /// Non-font omissions and approximations.
    pub(crate) omissions: Vec<OmissionJson>,
}

/// One font entry inside [`FidelityReportJson`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FontStatusJson {
    /// Requested family name.
    pub(crate) asked: Option<String>,
    /// Resolved family name.
    pub(crate) used: Option<String>,
    /// Resolved face version.
    pub(crate) version: Option<String>,
    /// Match tier (`"native"`, `"exact-stand-in"`, `"fallback"`, etc.).
    pub(crate) match_kind: String,
}

/// One missing-glyph group inside [`FidelityReportJson`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MissingGlyphJson {
    /// Font family name.
    pub(crate) font: Option<String>,
    /// Stable Unicode block identifier.
    pub(crate) block: String,
    /// Human-readable Unicode block label.
    pub(crate) block_label: String,
    /// Count of missing glyphs.
    pub(crate) count: u32,
}

/// One omission group inside [`FidelityReportJson`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OmissionJson {
    /// Stable kebab-case omission kind.
    pub(crate) kind: String,
    /// Human-readable label.
    pub(crate) label: String,
    /// Total count.
    pub(crate) count: u32,
    /// Whether this omission degrades fidelity.
    pub(crate) degraded: bool,
    /// Specific feature breakdowns.
    pub(crate) details: Vec<OmissionDetailJson>,
}

/// One detail entry inside [`OmissionJson`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OmissionDetailJson {
    /// Human-readable description.
    pub(crate) label: String,
    /// Occurrence count.
    pub(crate) count: u32,
}

/// Full metadata response returned by `GET /api/docs/{id}/meta`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocMetaReply {
    /// Document identifier.
    pub(crate) doc_id: String,
    /// Current SHA-256 revision.
    pub(crate) rev: String,
    /// Total number of laid-out pages.
    pub(crate) page_count: usize,
    /// Page sizes in typographic points.
    pub(crate) pages: Vec<PageSizePt>,
    /// The document's outline ([`Document::outline`]).
    pub(crate) outline: Vec<OutlineEntryJson>,
    /// Full rendering fidelity report.
    pub(crate) fidelity: FidelityReportJson,
    /// Recommended UI zoom presets.
    pub(crate) zoom_steps: Vec<f64>,
    /// Minimum zoom factor.
    pub(crate) smallest_zoom: f64,
}

/// One positioned line box returned by `GET /api/docs/{id}/pages/{n}/words`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageLineBox {
    /// `foffice` element address for this paragraph (e.g. `"p12"` or `"t1/r2/c1/p1"`), if body.
    pub(crate) address: Option<String>,
    /// Story kind (`"body"`, `"header"`, `"footer"`, etc.).
    pub(crate) story: String,
    /// Rendered plain text of this line.
    pub(crate) text: String,
    /// Bounding box of the line in typographic points.
    pub(crate) rect: RectPt,
}

/// Response returned by `GET /api/docs/{id}/pages/{n}/words`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageWordsReply {
    /// 1-based page number.
    pub(crate) page: usize,
    /// Page width in points.
    pub(crate) width_pt: f64,
    /// Page height in points.
    pub(crate) height_pt: f64,
    /// Positioned text lines with their `foffice` element addresses.
    pub(crate) lines: Vec<PageLineBox>,
}

/// One full-text search hit returned by `GET /api/docs/{id}/search`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchHit {
    /// 0-based page index.
    pub(crate) page: usize,
    /// `foffice` element address when available.
    pub(crate) address: Option<String>,
    /// Matching text snippet.
    pub(crate) snippet: String,
    /// Highlight rectangles in typographic points on `page`.
    pub(crate) rects: Vec<RectPt>,
}

/// Extracts page dimensions in typographic points for every page of `doc`.
#[must_use]
pub(crate) fn page_sizes_pt(doc: &Document) -> Vec<PageSizePt> {
    doc.pages()
        .iter()
        .map(|page| PageSizePt {
            width_pt: page.width().points_f64(),
            height_pt: page.height().points_f64(),
        })
        .collect()
}

/// Builds the compact [`FidelitySummary`] stored inside `AppState`.
#[must_use]
pub(crate) fn fidelity_summary(report: &FidelityReport) -> FidelitySummary {
    let non_native_fonts = report
        .fonts
        .iter()
        .filter(|f| {
            !matches!(
                f.match_kind,
                FontMatchKind::Native | FontMatchKind::ExactStandIn
            )
        })
        .count();
    let warning_count = non_native_fonts + report.missing_glyphs.len() + report.omissions.len();
    FidelitySummary {
        level: report.level.as_str().to_owned(),
        warning_count,
    }
}

/// Converts a `f_office::FidelityReport` to its JSON wire representation.
#[must_use]
pub(crate) fn fidelity_to_json(report: &FidelityReport) -> FidelityReportJson {
    FidelityReportJson {
        level: report.level.as_str().to_owned(),
        fonts: report
            .fonts
            .iter()
            .map(|f| FontStatusJson {
                asked: f.asked.as_ref().map(ToString::to_string),
                used: f.used.as_ref().map(ToString::to_string),
                version: f.version.as_ref().map(ToString::to_string),
                match_kind: f.match_kind.as_str().to_owned(),
            })
            .collect(),
        missing_glyphs: report
            .missing_glyphs
            .iter()
            .map(|g| MissingGlyphJson {
                font: g.font.as_ref().map(ToString::to_string),
                block: format!("{:?}", g.block),
                block_label: format!("{:?}", g.block),
                count: g.count,
            })
            .collect(),
        omissions: report
            .omissions
            .iter()
            .map(|o| OmissionJson {
                kind: o.kind.as_str().to_owned(),
                label: o.kind.label().to_owned(),
                count: o.count,
                degraded: o.degraded(),
                details: o
                    .details
                    .iter()
                    .map(|d| OmissionDetailJson {
                        label: d.label.to_owned(),
                        count: d.count,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// The outline of `doc` ([`Document::outline`]) in its JSON form.
#[must_use]
pub(crate) fn extract_outline(doc: &Document) -> Vec<OutlineEntryJson> {
    (doc.outline().into_iter())
        .map(|entry| OutlineEntryJson {
            level: entry.level,
            text: entry.text,
            page: entry.page,
        })
        .collect()
}

/// Builds the full [`DocMetaReply`] for `doc`.
#[must_use]
pub(crate) fn build_meta(doc_id: &str, rev: &str, doc: &Document) -> DocMetaReply {
    DocMetaReply {
        doc_id: doc_id.to_owned(),
        rev: rev.to_owned(),
        page_count: doc.page_count(),
        pages: page_sizes_pt(doc),
        outline: extract_outline(doc),
        fidelity: fidelity_to_json(doc.fidelity()),
        zoom_steps: vec![0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0],
        smallest_zoom: 0.25,
    }
}

/// Extracts positioned text lines and their `foffice` element addresses for `page_idx` (0-based).
#[must_use]
pub(crate) fn extract_page_words(doc: &Document, page_idx: usize) -> Option<PageWordsReply> {
    let (w, h) = doc.page_size(page_idx)?;
    let body_paragraphs = doc.story_text(TextStory::Body);
    let mut story_cache: HashMap<TextStory, Vec<f_office::StoryParagraph>> = HashMap::new();
    story_cache.insert(TextStory::Body, body_paragraphs);

    let mut lines = Vec::new();
    for line in doc.text_map(page_idx) {
        let paragraphs = story_cache
            .entry(line.story)
            .or_insert_with(|| doc.story_text(line.story));
        let para = paragraphs.get(line.paragraph);
        let text = para.map_or_default(|p| slice_utf8(&p.text, line.start, line.end));
        let address = para
            .and_then(|p| p.head.address.as_ref())
            .map(ToString::to_string);
        lines.push(PageLineBox {
            address,
            story: story_name(line.story).to_owned(),
            text,
            rect: line_rect_pt(&line),
        });
    }
    Some(PageWordsReply {
        page: page_idx + 1,
        width_pt: w.points_f64(),
        height_pt: h.points_f64(),
        lines,
    })
}

/// Resolves a list of `foffice` element addresses (e.g. `p12`, `t1`, `t1/r2/c1`) to page rects.
#[must_use]
pub(crate) fn resolve_path_highlights(
    doc: &Document,
    paths: &[String],
    kind: Option<&str>,
) -> Vec<HighlightItemJson> {
    if paths.is_empty() {
        return Vec::new();
    }
    let body_paragraphs = doc.story_text(TextStory::Body);
    let mut grouped: HashMap<(String, usize), Vec<RectPt>> = HashMap::new();

    for page_idx in 0..doc.page_count() {
        for line in doc.text_map(page_idx) {
            if line.story != TextStory::Body {
                continue;
            }
            let Some(addr) = body_paragraphs
                .get(line.paragraph)
                .and_then(|p| p.head.address.as_ref())
                .map(ToString::to_string)
            else {
                continue;
            };
            for target in paths {
                if address_matches(&addr, target) {
                    grouped
                        .entry((target.clone(), page_idx))
                        .or_default()
                        .push(line_rect_pt(&line));
                }
            }
        }
    }

    let mut items: Vec<HighlightItemJson> = grouped
        .into_iter()
        .map(|((id, page), rects)| HighlightItemJson {
            id: Some(id),
            page,
            rects,
            kind: kind.map(str::to_owned),
        })
        .collect();
    items.sort_by(|a, b| a.page.cmp(&b.page).then_with(|| a.id.cmp(&b.id)));
    items
}

/// The first `max_hits` text matches of `query` in every story of `doc`, with full case
/// folding, in the reading order of its pages ([`Document::search`]).
#[must_use]
pub(crate) fn search_document(doc: &Document, query: &str, max_hits: usize) -> Vec<SearchHit> {
    let query = SearchQuery::new(query, SearchOptions::default());
    (doc.search(&query).into_iter())
        .take(max_hits)
        .map(|found| SearchHit {
            page: found.page,
            address: found.address.as_ref().map(ToString::to_string),
            snippet: found.snippet,
            rects: found.boxes.iter().map(match_rect_pt).collect(),
        })
        .collect()
}

/// The rectangle in points of the match box `found`.
fn match_rect_pt(found: &MatchBox) -> RectPt {
    RectPt {
        left: found.left.points_f64(),
        top: found.top.points_f64(),
        width: found.width.points_f64(),
        height: found.height.points_f64(),
    }
}

/// Checks whether a paragraph address `actual` equals `target` or lies inside `target` (e.g. table).
fn address_matches(actual: &str, target: &str) -> bool {
    if actual == target {
        return true;
    }
    actual
        .strip_prefix(target)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn line_rect_pt(line: &TextLine) -> RectPt {
    let left = line
        .clusters
        .first()
        .map_or(line.left, |c| c.left)
        .points_f64();
    let right = line
        .clusters
        .last()
        .map_or(line.left, |c| c.right)
        .points_f64();
    let width = (right - left).max(4.0);
    RectPt {
        left,
        top: line.top.points_f64(),
        width,
        height: line.height.points_f64().max(6.0),
    }
}

fn slice_utf8(text: &str, start: u32, end: u32) -> String {
    let s = usize::try_from(start).unwrap_or(0).min(text.len());
    let e = usize::try_from(end).unwrap_or(0).min(text.len());
    if s >= e || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
        return String::new();
    }
    text.get(s..e).unwrap_or("").to_owned()
}

fn story_name(story: TextStory) -> &'static str {
    match story {
        TextStory::Body => "body",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use f_office::{FontDatabase, Options};
    use f_office_docx::testing::{self, WordParts as _};

    use super::*;

    /// A heading style whose name is not `heading N`, with the outline level 0.
    const STYLES: &str = r#"<w:style w:type="paragraph" w:styleId="berschrift1"><w:name w:val="Überschrift 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#;

    fn paragraph(properties: &str, text: &str) -> String {
        format!(
            r#"<w:p><w:pPr>{properties}</w:pPr><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    }

    /// A document with a heading of a style named `Überschrift 1`, a paragraph with its own
    /// outline level, `über` in a paragraph and `Über` in a table cell, in Calibri, which Carlito
    /// draws on the default target.
    fn document() -> Document {
        let body = [
            paragraph(r#"<w:pStyle w:val="berschrift1"/>"#, "Einleitung"),
            paragraph(r#"<w:outlineLvl w:val="1"/>"#, "Teil"),
            paragraph("", "Text über alles"),
            format!(
                r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>"#,
                paragraph("", "Über")
            ),
        ]
        .concat();
        let docx = testing::docx(&body)
            .word_part("styles", "styles", "styles.xml", "styles", STYLES)
            .zip()
            .unwrap();
        let folder = std::path::Path::new(env!(
            "F_OFFICE_UNIT_TEST_FONTS",
            "set F_OFFICE_UNIT_TEST_FONTS to the folder of the test fonts, which holds Carlito-Regular.ttf"
        ));
        let mut fonts = FontDatabase::new();
        fonts
            .add_font(std::fs::read(folder.join("Carlito-Regular.ttf")).unwrap())
            .unwrap();
        Document::open(&docx, &fonts, &Options::default())
            .unwrap()
            .value
    }

    #[test]
    fn gives_the_outline_of_the_library_whatever_the_style_name() {
        let document = document();
        let outline: Vec<(u8, String, usize)> = (extract_outline(&document).into_iter())
            .map(|entry| (entry.level, entry.text, entry.page))
            .collect();
        let library: Vec<(u8, String, usize)> = (document.outline().into_iter())
            .map(|entry| (entry.level, entry.text, entry.page))
            .collect();
        assert_eq!(outline, library);
        assert_eq!(
            outline,
            [(0, "Einleitung".to_owned(), 0), (1, "Teil".to_owned(), 0)]
        );
    }

    #[test]
    fn gives_the_search_of_the_library_with_full_case_folding_in_every_paragraph() {
        let document = document();
        let hits = search_document(&document, "über", 200);
        let library = document.search(&SearchQuery::new("über", SearchOptions::default()));
        let addresses: Vec<Option<String>> = hits.iter().map(|hit| hit.address.clone()).collect();
        assert_eq!(
            addresses,
            [Some("p3".to_owned()), Some("t1/r1/c1/p1".to_owned())]
        );
        assert_eq!(hits.len(), library.len());
        for (hit, found) in hits.iter().zip(&library) {
            assert_eq!((hit.page, &hit.snippet), (found.page, &found.snippet));
            assert_eq!(hit.rects.len(), found.boxes.len());
            assert!(hit.rects.iter().all(|rect| rect.width > 0.0));
        }
        assert_eq!(search_document(&document, "über", 1).len(), 1);
    }

    #[test]
    fn address_matching_handles_prefixes_and_children() {
        assert!(address_matches("p12", "p12"));
        assert!(!address_matches("p120", "p12"));
        assert!(address_matches("t1/r2/c1/p1", "t1"));
        assert!(address_matches("t1/r2/c1/p1", "t1/r2"));
        assert!(!address_matches("t10/r1/c1/p1", "t1"));
    }
}
