//! The page items: the items of the page being filled, in the order of painting, with the table
//! border lines and the cell clips that name items by their places, and the fills entries of
//! the rows and merged regions of its tables and of its shaded paragraphs.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use f_office_paint::{GroupPlaces, Item};
use f_office_units::{Edges, Length};

use super::table::{CellClips, move_items};
use lines::BorderLines;
pub(in crate::layout) use lines::LineMark;
pub(in crate::layout) use places::{BodyPlaces, ItemPlaces};

mod lines;
mod places;

/// The key of the next fills entry. Each entry gets its own, so that a row whose page items
/// went aside while it was laid out, as those of a cell of a row that splits do, finds no
/// entry of its own among the page items that took their place.
static NEXT_FILLS_KEY: AtomicU64 = AtomicU64::new(0);

/// One place of the page items.
#[derive(Debug)]
enum Entry {
    /// An item.
    Item(Item),
    /// A fills entry, with its key and the fills that came to it, in the order of painting.
    Fills(u64, Vec<Item>),
    /// A place whose item was taken out.
    Empty,
}

/// How many items `item` paints, as the count of the page items counts them: a group of the
/// dashes of one line ([`GroupPlaces::Dashes`]) its dashes, at least one, and a line of waves
/// ([`waves`](super::dashes::waves)) its waves, so that the limit of dashed items bounds the
/// dashes of a page; any other item one.
pub(in crate::layout) fn painted(item: &Item) -> usize {
    match item {
        Item::Group(group) if matches!(group.places, GroupPlaces::Dashes { .. }) => {
            group.items.len().max(1)
        }
        Item::Group(group) if group.places == GroupPlaces::Points => match &group.items[..] {
            [Item::Path(path)] => super::dashes::waves::painted(path),
            _ => 1,
        },
        _ => 1,
    }
}

impl Entry {
    /// How many items the entry paints ([`painted`]).
    fn painted(&self) -> usize {
        self.items().iter().map(painted).sum()
    }

    /// The items that the entry paints, in their order.
    fn items(&self) -> &[Item] {
        match self {
            Self::Item(item) => std::slice::from_ref(item),
            Self::Fills(_, fills) => fills,
            Self::Empty => &[],
        }
    }

    /// The items that the entry paints, to change in place.
    fn items_mut(&mut self) -> &mut [Item] {
        match self {
            Self::Item(item) => std::slice::from_mut(item),
            Self::Fills(_, fills) => fills,
            Self::Empty => &mut [],
        }
    }

    /// The entry's item, when it is one.
    const fn item(&self) -> Option<&Item> {
        match self {
            Self::Item(item) => Some(item),
            Self::Fills(..) | Self::Empty => None,
        }
    }
}

/// A fills entry of the page items, which a table row, a merged region or a shaded paragraph
/// keeps to give it the fills that the layout knows only after its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct FillsEntry {
    at: usize,
    key: u64,
}

/// Where a shaded paragraph's fill lies among the page items, so that a later paragraph can
/// change it: at an index among the fills of a fills entry, or among the page's own fills,
/// counted from their end, which keeps its count as later fills come in front of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum FillPlace {
    /// The fills entry and the fill's index among its fills.
    Entry(FillsEntry, usize),
    /// The count of the page's own fills after it.
    Page(usize),
}

/// A DrawingML inline picture placed in a multi-column body block whose horizontal gutter clip
/// waits until the block ends on this page, so only populated neighboring columns clip it.
#[derive(Clone, Debug)]
pub(in crate::layout) struct ColumnPictureClip {
    /// Entry places in [`PageItems`] holding the picture's own image/group items.
    pub(in crate::layout) entries: Range<usize>,
    /// Zero-based index into `Layout::columns` where the picture was laid out.
    pub(in crate::layout) column: usize,
    /// Drawn bounds of the picture on the page.
    pub(in crate::layout) bounds: Edges<Length>,
    /// Vertical paragraph-band cut `(top, bottom)` already applied to the picture.
    pub(in crate::layout) cut_down: (Length, Length),
}

/// An inline picture laid out outside a text box, frame, or table cell whose vertical clip waits
/// until its paragraph ends on this page and column, so multi-line paragraphs clip to the
/// paragraph's full vertical band rather than one line's.
#[derive(Clone, Debug)]
pub(in crate::layout) struct ParagraphPictureClip {
    /// Entry places in [`PageItems`] holding the picture's own image/group items.
    pub(in crate::layout) entries: Range<usize>,
    /// Drawn bounds of the picture on the page.
    pub(in crate::layout) bounds: Edges<Length>,
    /// `(top, bottom)` shift for dot-aligned pictures (`Picture::lies_on_device_dots`), or `None`
    /// to snap the paragraph band's top and bottom edges to device dots.
    pub(in crate::layout) dot_shift: Option<(Length, Length)>,
    /// Zero-based column index when multi-column horizontal gutter clipping also applies.
    pub(in crate::layout) column: Option<usize>,
}

/// The page items: the entries of the page being filled, in the order of painting, with the
/// border line list and the cell clip list, which name entries by their places. An entry is an
/// item, a **fills entry**, which holds the fills of a table row, of a merged region or of a
/// shaded paragraph, or an empty place where an item was taken out. A place names an entry
/// that does not move while the page fills. The page's own fills come before all the
/// entries: the fill of the part of a shaded paragraph that goes on from an earlier page. A
/// cut drops the entries, lines and clips that reach past it. The undo list keeps the place of each fill that
/// went into the fills entry of a merged region, so that a row laid out again takes back the
/// fills that it gave earlier regions. The part of a cell of a row that splits fills page
/// items of its own while the page's wait.
#[derive(Debug, Default)]
pub(in crate::layout) struct PageItems {
    /// The page's own fills, which come before all the entries, the last first.
    page_fills: Vec<Item>,
    entries: Vec<Entry>,
    /// The count of the items that the entries paint.
    count: usize,
    /// The table border lines among the entries ([`BorderLines`]).
    lines: BorderLines,
    /// The clips of the table cells among the entries ([`CellClips`]).
    clips: CellClips,
    /// The places of the fills entries of merged regions, one for each fill that went in.
    undo: Vec<usize>,
    /// Multi-column inline pictures waiting for the multi-column block on this page to finish.
    column_pictures: Vec<ColumnPictureClip>,
    /// Line vertical bands `(entries, (top, bottom))` of the current paragraph on this page and
    /// column, trimmed automatically on [`Self::cut`].
    paragraph_band_marks: Vec<(Range<usize>, (Length, Length))>,
    /// Inline pictures of the current paragraph waiting for the paragraph's full vertical band.
    paragraph_pictures: Vec<ParagraphPictureClip>,
}

impl PageItems {
    /// No items.
    pub(in crate::layout) const fn new() -> Self {
        Self {
            page_fills: Vec::new(),
            entries: Vec::new(),
            count: 0,
            lines: BorderLines::new(),
            clips: CellClips::new(),
            undo: Vec::new(),
            column_pictures: Vec::new(),
            paragraph_band_marks: Vec::new(),
            paragraph_pictures: Vec::new(),
        }
    }

    /// Records the vertical band `(top, bottom)` of one line of the current paragraph whose items
    /// occupy `entry_start..self.entries.len()` on this page and column.
    pub(in crate::layout) fn extend_paragraph_band(
        &mut self,
        entry_start: usize,
        top: Length,
        bottom: Length,
    ) {
        let entries = entry_start..self.entries.len();
        self.paragraph_band_marks.push((entries, (top, bottom)));
    }

    /// Discards the current paragraph's accumulated band and pending inline pictures (used when
    /// rewinding a whole paragraph).
    pub(in crate::layout) fn clear_paragraph_pictures(&mut self) {
        self.paragraph_band_marks.clear();
        self.paragraph_pictures.clear();
    }

    /// Records an inline picture of the current paragraph for vertical paragraph-band clipping.
    pub(in crate::layout) fn push_paragraph_picture(&mut self, clip: ParagraphPictureClip) {
        self.paragraph_pictures.push(clip);
    }

    /// Drains the current paragraph's accumulated vertical band and recorded inline pictures.
    pub(in crate::layout) fn take_paragraph_pictures(
        &mut self,
    ) -> (Option<(Length, Length)>, Vec<ParagraphPictureClip>) {
        let band = self
            .paragraph_band_marks
            .drain(..)
            .map(|(_, span)| span)
            .reduce(|(top, bottom), (line_top, line_bottom)| {
                (top.min(line_top), bottom.max(line_bottom))
            });
        (band, std::mem::take(&mut self.paragraph_pictures))
    }

    /// Records a multi-column inline picture for gutter clipping once its block finishes.
    pub(in crate::layout) fn push_column_picture(&mut self, clip: ColumnPictureClip) {
        self.column_pictures.push(clip);
    }

    /// Drains all recorded multi-column inline pictures for the current block.
    pub(in crate::layout) fn take_column_pictures(&mut self) -> Vec<ColumnPictureClip> {
        std::mem::take(&mut self.column_pictures)
    }

    /// The count of the entries, which is the place of the next entry.
    pub(in crate::layout) const fn len(&self) -> usize {
        self.entries.len()
    }

    /// The count of the items that the entries paint, a group of a line's dashes counted by its
    /// dashes ([`painted`]).
    pub(in crate::layout) const fn count(&self) -> usize {
        self.count
    }

    /// Whether the entries paint no item.
    pub(in crate::layout) const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Number of page-level fills prepended ahead of `entries[0]` when this page is finalized.
    pub(in crate::layout) const fn page_fills_len(&self) -> usize {
        self.page_fills.len()
    }

    /// The range of the items that the entries of `range` paint among the flat items of the
    /// entries, in the order of painting: an item, or the fills of a fills entry, such as the
    /// run backgrounds of a line. The page's **item places** give where they stand on the
    /// finished page.
    pub(in crate::layout) fn flat_range(&self, range: Range<usize>) -> Option<Range<usize>> {
        let items =
            |entries: &[Entry]| -> usize { entries.iter().map(|entry| entry.items().len()).sum() };
        let start = items(self.entries.get(..range.start)?);
        Some(start..start + items(self.entries.get(range)?))
    }

    /// Whether the entries paint their items in place: no cell clip names items by their places
    /// and no page fill goes before them.
    pub(in crate::layout) fn paints_in_place(&self) -> bool {
        self.page_fills.is_empty() && self.clips.count() == 0
    }

    /// Takes the items of every entry, in the order of painting: each item, and the fills of
    /// each fills entry.
    pub(in crate::layout) fn take_items(&mut self) -> Vec<Item> {
        self.count = 0;
        let mut items = Vec::with_capacity(self.entries.len());
        for entry in self.entries.drain(..) {
            match entry {
                Entry::Item(item) => items.push(item),
                Entry::Fills(_, fills) => items.extend(fills),
                Entry::Empty => {}
            }
        }
        items
    }

    /// The count of the items that the entries before the place `at` paint.
    pub(in crate::layout) fn count_before(&self, at: usize) -> usize {
        let after: usize = (self.entries.get(at..).into_iter().flatten())
            .map(Entry::painted)
            .sum();
        self.count - after
    }

    /// The items, in the order of painting.
    #[cfg(test)]
    pub(in crate::layout) fn to_vec(&self) -> Vec<Item> {
        let entries = self.entries.iter().flat_map(Entry::items);
        self.page_fills.iter().chain(entries).cloned().collect()
    }

    /// The item at the place `at`, if an item stands there.
    pub(in crate::layout) fn item(&self, at: usize) -> Option<&Item> {
        self.entries.get(at)?.item()
    }

    /// The item at the place `at` to change in place, if an item stands there. A border line
    /// that changes no longer counts as the line that it was.
    pub(in crate::layout) fn item_mut(&mut self, at: usize) -> Option<&mut Item> {
        self.lines.stale();
        match self.entries.get_mut(at)? {
            Entry::Item(item) => Some(item),
            Entry::Fills(..) | Entry::Empty => None,
        }
    }

    /// The items of the entries at the places `places`, each with the place of its entry, in
    /// the order of painting.
    pub(in crate::layout) fn placed(
        &self,
        places: Range<usize>,
    ) -> impl Iterator<Item = (usize, &Item)> {
        let start = places.start;
        let entries = self.entries.get(places).unwrap_or_default();
        (start..)
            .zip(entries)
            .flat_map(|(at, entry)| entry.items().iter().map(move |item| (at, item)))
    }

    /// The items of the entries at the places `places`, copied, in the order of painting.
    pub(in crate::layout) fn cloned(&self, places: Range<usize>) -> Vec<Item> {
        self.placed(places).map(|(_, item)| item.clone()).collect()
    }

    /// The items of the entries from the place `from` on, to change in place.
    pub(in crate::layout) fn items_mut_from(
        &mut self,
        from: usize,
    ) -> impl Iterator<Item = &mut Item> {
        self.lines.stale();
        (self.entries.get_mut(from..).into_iter().flatten()).flat_map(Entry::items_mut)
    }

    /// Adds `item` after the others.
    pub(in crate::layout) fn push(&mut self, item: Item) {
        self.count += painted(&item);
        self.entries.push(Entry::Item(item));
    }

    /// Adds `items` after the others.
    pub(in crate::layout) fn extend(&mut self, items: impl IntoIterator<Item = Item>) {
        for item in items {
            self.push(item);
        }
    }

    /// Moves all of `items` after the others, and leaves `items` empty.
    pub(in crate::layout) fn append(&mut self, items: &mut Vec<Item>) {
        self.extend(items.drain(..));
    }

    /// Cuts the entries to their first `len`, with the border lines, the cell clips and the
    /// fills of the undo list that reach past the cut.
    pub(in crate::layout) fn cut(&mut self, len: usize) {
        self.lines.cut(len, &self.entries);
        let cut: usize = (self.entries.get(len..).into_iter().flatten())
            .map(Entry::painted)
            .sum();
        self.count -= cut;
        self.entries.truncate(len);
        self.clips.cut(len);
        self.undo.retain(|&at| at < len);
        self.column_pictures.retain(|clip| clip.entries.end <= len);
        self.paragraph_band_marks
            .retain(|(entries, _)| entries.end <= len);
        self.paragraph_pictures
            .retain(|clip| clip.entries.end <= len);
    }

    /// Takes out the item at `at`, a border line or a piece of one, and leaves its place
    /// empty. Gives the item, or `None` when no item stands at `at`.
    pub(in crate::layout) fn take_out(&mut self, at: usize) -> Option<Item> {
        let entry = self.entries.get_mut(at)?;
        if !matches!(entry, Entry::Item(_)) {
            return None;
        }
        let Entry::Item(item) = std::mem::replace(entry, Entry::Empty) else {
            return None;
        };
        self.lines.stale();
        self.count -= painted(&item);
        Some(item)
    }

    /// Clears all entries in `range` by replacing each with `Entry::Empty`, preserving the
    /// indices of all surrounding entries.
    pub(in crate::layout) fn clear_range(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        for entry in self.entries.get_mut(range.clone()).into_iter().flatten() {
            let old = std::mem::replace(entry, Entry::Empty);
            self.count -= old.painted();
        }
        self.lines.stale();
        self.column_pictures
            .retain(|clip| clip.entries.end <= range.start || clip.entries.start >= range.end);
        self.paragraph_band_marks
            .retain(|(entries, _)| entries.end <= range.start || entries.start >= range.end);
        self.paragraph_pictures
            .retain(|clip| clip.entries.end <= range.start || clip.entries.start >= range.end);
    }

    /// Moves the items of the entries at the places `range` down by `dy`, with the clip of each
    /// cell whose entries lie in `range`.
    pub(in crate::layout) fn move_down(&mut self, range: Range<usize>, dy: Length) {
        self.lines.stale();
        self.clips.moved(&range, dy);
        for clip in &mut self.column_pictures {
            if range.contains(&clip.entries.start) {
                clip.bounds.top += dy;
                clip.bounds.bottom += dy;
                clip.cut_down.0 += dy;
                clip.cut_down.1 += dy;
            }
        }
        for (entries, span) in &mut self.paragraph_band_marks {
            if range.start <= entries.start && entries.end <= range.end {
                span.0 += dy;
                span.1 += dy;
            }
        }
        for clip in &mut self.paragraph_pictures {
            if range.contains(&clip.entries.start) {
                clip.bounds.top += dy;
                clip.bounds.bottom += dy;
            }
        }
        for entry in self.entries.get_mut(range).into_iter().flatten() {
            move_items(entry.items_mut(), dy);
        }
    }

    /// Takes the items of the page, each fills entry's fills at its place and the items of
    /// each cell grouped under its clip ([`CellClips::apply`]), with the **item places** of the
    /// entries' flat items, and starts afresh.
    pub(in crate::layout) fn take(&mut self) -> (Vec<Item>, ItemPlaces) {
        let Self {
            page_fills,
            entries,
            mut clips,
            ..
        } = std::mem::take(self);
        let fills = page_fills.len();
        let (items, starts) = flattened(page_fills, entries);
        let (items, places) = clips.apply(items, &starts);
        (items, places.counted_from(fills))
    }

    /// The items alone, without their clips: the part of a cell of a row that splits shows
    /// uncut on a later page.
    pub(in crate::layout) fn into_items(self) -> Vec<Item> {
        flattened(self.page_fills, self.entries).0
    }

    /// Adds an empty entry after the others, as [`Self::open_fills`] does, for the drawings
    /// behind the text that a shaded paragraph of a table cell anchors, which lie under the
    /// paragraph's fill. No cell clip cuts them.
    pub(in crate::layout) fn open_drawings(&mut self) -> FillsEntry {
        let entry = self.open_fills();
        self.clips.drawing(entry.at..entry.at + 1, false);
        entry
    }

    /// Adds an empty fills entry after the others, for the fills of a table row or of a merged
    /// region.
    pub(in crate::layout) fn open_fills(&mut self) -> FillsEntry {
        let entry = FillsEntry {
            at: self.entries.len(),
            key: NEXT_FILLS_KEY.fetch_add(1, Ordering::Relaxed),
        };
        self.entries.push(Entry::Fills(entry.key, Vec::new()));
        entry
    }

    /// The fills of the fills entry `entry`, to add to, if the entry is among these page items.
    fn fills_of(&mut self, entry: FillsEntry) -> Option<&mut Vec<Item>> {
        match self.entries.get_mut(entry.at)? {
            Entry::Fills(key, fills) if *key == entry.key => Some(fills),
            Entry::Fills(..) | Entry::Item(_) | Entry::Empty => None,
        }
    }

    /// Whether the fills entry `entry` is among these page items: not when the part of a cell
    /// of a row that splits went on to page items of its own after it.
    pub(in crate::layout) fn holds_fills(&self, entry: FillsEntry) -> bool {
        matches!(self.entries.get(entry.at), Some(Entry::Fills(key, _)) if *key == entry.key)
    }

    /// Adds the fills of a table row after those of its fills entry `entry`. A fills entry that
    /// the part of a cell of a row that splits took away gets none.
    pub(in crate::layout) fn put_fills(&mut self, entry: FillsEntry, mut fills: Vec<Item>) {
        let added = fills.iter().map(painted).sum::<usize>();
        if let Some(to) = self.fills_of(entry) {
            to.append(&mut fills);
            self.count += added;
        }
    }

    /// Adds the fill of a cell that goes on with a merged region after the fills of the
    /// region's fills entry `entry`, and notes it in the undo list.
    pub(in crate::layout) fn put_region_fill(&mut self, entry: FillsEntry, fill: Item) {
        let added = painted(&fill);
        if let Some(fills) = self.fills_of(entry) {
            fills.push(fill);
            self.count += added;
            self.undo.push(entry.at);
        }
    }

    /// Adds the fill of the part of a shaded paragraph that goes on from an earlier page to
    /// the page's own fills, in front of those that came before it.
    pub(in crate::layout) fn put_page_fill(&mut self, fill: Item) {
        self.count += painted(&fill);
        self.page_fills.insert(0, fill);
    }

    /// Adds the fill of a shaded paragraph after the fills of its fills entry `entry`, or, without
    /// one, in front of the page's own fills, and gives its place. A fills entry that the part
    /// of a cell of a row that splits took away gets none, and then there is no place.
    pub(in crate::layout) fn put_paragraph_fill(
        &mut self,
        entry: Option<FillsEntry>,
        fill: Item,
    ) -> Option<FillPlace> {
        let Some(entry) = entry else {
            let after = self.page_fills.len();
            self.put_page_fill(fill);
            return Some(FillPlace::Page(after));
        };
        let at = self.fills_of(entry)?.len();
        self.put_fills(entry, vec![fill]);
        Some(FillPlace::Entry(entry, at))
    }

    /// The rectangle of the fill at `place`, to change in place, while it is still `was`: not
    /// when a row laid out again or a cut took it away.
    pub(in crate::layout) fn fill_at_mut(
        &mut self,
        place: FillPlace,
        was: &f_office_paint::Rect,
    ) -> Option<&mut f_office_paint::Rect> {
        let item = match place {
            FillPlace::Entry(entry, at) => self.fills_of(entry)?.get_mut(at)?,
            FillPlace::Page(after) => {
                let at = self.page_fills.len().checked_sub(after + 1)?;
                self.page_fills.get_mut(at)?
            }
        };
        if let Item::Rect(rect) = item
            && &*rect == was
        {
            Some(rect)
        } else {
            None
        }
    }

    /// The count of the fills in the undo list, which a row mark keeps.
    pub(in crate::layout) const fn region_fill_count(&self) -> usize {
        self.undo.len()
    }

    /// Takes back the region fills of the undo list after its first `count`, the last first,
    /// when a row is laid out again.
    pub(in crate::layout) fn take_back_region_fills(&mut self, count: usize) {
        let later = self.undo.split_off(count.min(self.undo.len()));
        for at in later.into_iter().rev() {
            if let Some(Entry::Fills(_, fills)) = self.entries.get_mut(at)
                && let Some(fill) = fills.pop()
            {
                self.count -= painted(&fill);
            }
        }
    }

    /// The place of the border line that is the item `line`, if any.
    pub(in crate::layout) fn place_of_line(&mut self, line: &Item) -> Option<usize> {
        self.lines.place_of(&self.entries, line)
    }

    /// Whether one of the border lines is the item `line`.
    pub(in crate::layout) fn holds_line(&mut self, line: &Item) -> bool {
        self.lines.holds(&self.entries, line)
    }

    /// The mark of the border line at the place `at`: its dashes and its side, if any.
    pub(in crate::layout) fn line_mark(&self, at: usize) -> LineMark {
        self.lines.mark(at)
    }

    /// Adds the border line `line` after the others, with its mark `mark`.
    pub(in crate::layout) fn push_line(&mut self, line: Item, mark: LineMark) {
        self.lines.push(self.entries.len(), mark, &line);
        self.push(line);
    }

    /// Adds the border lines `lines` after the others, drawn as they are.
    pub(in crate::layout) fn extend_lines(&mut self, lines: impl IntoIterator<Item = Item>) {
        let at = self.entries.len();
        self.extend(lines);
        self.lines
            .extend(at, self.entries.get(at..).unwrap_or_default());
    }

    /// The count of the cell clips, which a row mark keeps.
    pub(in crate::layout) const fn clip_count(&self) -> usize {
        self.clips.count()
    }

    /// Drops the cell clips added after the first `count`, when a row is laid out again.
    pub(in crate::layout) fn truncate_clips(&mut self, count: usize) {
        self.clips.truncate(count);
    }

    /// Adds the clip of a cell whose content is the entries at the places `items`: `rect` for its
    /// text and fills (`None` in tables with cell spacing), and `picture_rect` (snapped to the
    /// device grid) for its inline pictures.
    pub(in crate::layout) fn clip_cell(
        &mut self,
        items: Range<usize>,
        rect: Option<Edges<Length>>,
        picture_rect: Edges<Length>,
    ) {
        self.clips.push(items, rect, picture_rect);
    }

    /// Lets no cell clip cut the entries from the place `first` on, the border lines of a
    /// paragraph.
    pub(in crate::layout) fn stand_alone(&mut self, first: usize) {
        self.clips.drawing(first..self.entries.len(), false);
    }

    /// Adds the items of a drawing that no cell clip cuts, a floating drawing anchored in a table
    /// cell or a horizontal rule, and which lies in front of the text when `front` is true.
    pub(in crate::layout) fn push_drawing(&mut self, items: Vec<Item>, front: bool) {
        let at = self.entries.len();
        self.extend(items);
        self.clips.drawing(at..self.entries.len(), front);
    }
}

/// The items of `page_fills` and then those of `entries`, in their order, with the index among
/// them of the first item of each entry and, last, their count.
fn flattened(page_fills: Vec<Item>, entries: Vec<Entry>) -> (Vec<Item>, Vec<usize>) {
    let mut items = page_fills;
    let mut starts = Vec::with_capacity(entries.len() + 1);
    for entry in entries {
        starts.push(items.len());
        match entry {
            Entry::Item(item) => items.push(item),
            Entry::Fills(_, mut fills) => items.append(&mut fills),
            Entry::Empty => {}
        }
    }
    starts.push(items.len());
    (items, starts)
}

#[cfg(test)]
mod tests {
    use f_office_paint::{Item, Rect, Rgb};
    use f_office_units::{Edges, Length};

    use super::{LineMark, PageItems};

    fn rect(y: i64) -> Item {
        Item::Rect(Rect {
            x: Length::ZERO,
            y: Length::from_units(y),
            width: Length::from_units(1),
            height: Length::from_units(1),
            color: Rgb::BLACK,
        })
    }

    #[test]
    fn puts_the_drawings_of_a_drawings_entry_at_its_place_and_lets_them_stand_alone() {
        let mut items = PageItems::new();
        let drawings = items.open_drawings();
        let fills = items.open_fills();
        items.push(rect(0));
        items.clip_cell(0..3, Some(Edges::default()), Edges::default());
        items.put_fills(drawings, vec![rect(1)]);
        items.put_fills(fills, vec![rect(2)]);
        assert_eq!(items.to_vec(), [1, 2, 0].map(rect));
        let (taken, _) = items.take();
        assert_eq!(taken.first(), Some(&rect(1)));
        assert!(matches!(taken.get(1), Some(Item::Group(_))));
    }

    #[test]
    fn keeps_its_border_lines_in_step_through_a_take_out_and_a_take() {
        let mut items = PageItems::new();
        items.push(rect(2));
        items.push(rect(0));
        items.push_line(rect(1), LineMark::default());
        assert_eq!(items.place_of_line(&rect(1)), Some(2));
        assert_eq!(items.take_out(0), Some(rect(2)));
        assert_eq!(items.place_of_line(&rect(1)), Some(2));
        assert_eq!(items.take_out(0), None);
        assert_eq!(items.take().0, [rect(0), rect(1)]);
        assert!(items.is_empty());
        items.push(rect(1));
        assert!(!items.holds_line(&rect(1)));
    }

    #[test]
    fn paints_the_fills_of_each_entry_at_its_place_in_the_order_they_came() {
        let mut items = PageItems::new();
        let row = items.open_fills();
        items.push(rect(0));
        let region = items.open_fills();
        items.push(rect(1));
        assert_eq!((items.len(), items.count()), (4, 2));
        items.put_region_fill(region, rect(5));
        let mark = items.region_fill_count();
        items.put_region_fill(region, rect(6));
        items.put_fills(row, vec![rect(3), rect(4)]);
        assert_eq!(items.to_vec(), [3, 4, 0, 5, 6, 1].map(rect));
        items.take_back_region_fills(mark);
        assert_eq!(items.to_vec(), [3, 4, 0, 5, 1].map(rect));
        assert_eq!(items.count(), 5);
        // A fills entry of other page items gets nothing here.
        let other = PageItems::new().open_fills();
        items.put_fills(other, vec![rect(7)]);
        assert_eq!(items.count(), 5);
        // The page's own fills come before all the entries, the last first.
        items.put_page_fill(rect(8));
        items.put_page_fill(rect(9));
        assert_eq!(items.count(), 7);
        assert_eq!(items.take().0, [9, 8, 3, 4, 0, 5, 1].map(rect));
    }
}
