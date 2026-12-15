//! What a viewer reads from a document besides its drawn pages: the first page of a paragraph and
//! page dimensions. Upright text runs come from [`f_office_paint::text_runs`], the outline of
//! headings comes from [`f_office::Document::outline`], and the fonts that its text asks for come
//! from [`f_office::font_needs`].

use f_office::{Address, Page, TextBlock};

pub use f_office::OutlineEntry;

/// The first page of the block of `blocks` whose address is the longest start of `address`,
/// among those on a page.
pub(crate) fn paragraph_page(blocks: &[TextBlock], address: &Address) -> Option<u32> {
    let steps = address.steps();
    blocks
        .iter()
        .filter(|block| steps.starts_with(block.address.steps()))
        .filter_map(|block| {
            Some((
                block.address.steps().len(),
                *block.page_indices.as_ref()?.start(),
            ))
        })
        .max_by_key(|(length, _)| *length)
        .map(|(_, page)| u32::try_from(page).unwrap_or(u32::MAX))
}

/// The width and the height of `page` in points.
pub(crate) fn page_points(page: &Page) -> (f64, f64) {
    (page.width().points_f64(), page.height().points_f64())
}

#[cfg(test)]
mod tests;
