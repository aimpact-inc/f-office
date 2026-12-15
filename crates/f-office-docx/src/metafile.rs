//! Single internal DOCX owner of `f_office_emf` playback:
//!
//! - **Inspection**: one-inch playback shared across read warnings and font discovery, cached per
//!   immutable image payload inside a document. Stores only the record warnings and flattened
//!   metafile text descriptors (never vector paths or bitmaps) and resolves font needs against the
//!   caller's current font database on every scan.
//! - **Drawing**: actual-frame playback called by the layout decision layer with resolved target
//!   inputs (`FrameSpan` and `WindowShare`).

#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use f_office_emf::{Drawing, Frame, FrameSpan, Text, Warned, Warning as EmfWarning, WindowShare};
use f_office_paint::{Image, ImageData, ImageFormat, ImageKey};
use f_office_units::Length;
use f_office_warnings::Warnings;

/// Immutable result of inspecting an EMF or WMF picture once in a one-inch frame.
#[derive(Clone, Debug)]
pub(crate) struct MetafileInspection {
    /// Record warnings reported by `f-office-emf` for this file.
    pub(crate) warnings: Warnings<EmfWarning>,
    /// Metafile text runs in drawing order, needed by font discovery.
    pub(crate) texts: Vec<Text>,
}

/// Cached inspection state for one `(ImageFormat, ImageKey)` payload.
#[derive(Debug)]
enum CacheEntry {
    /// Playback succeeded and produced immutable warnings + text descriptors.
    Played {
        /// Keeps an inline `Arc<[u8]>` alive so its pointer address in `ImageKey::Inline` cannot
        /// be reused while this cache lives.
        _pin: Option<Arc<[u8]>>,
        inspection: Arc<MetafileInspection>,
    },
    /// Bytes were loaded, but the file is permanently unplayable as a metafile.
    Invalid {
        /// Keeps an inline `Arc<[u8]>` alive for the same ABA-prevention guarantee.
        _pin: Option<Arc<[u8]>>,
    },
}

/// Document-scoped cache of one-inch metafile inspections and deduplicated metafile media bytes.
#[derive(Debug, Default)]
pub(crate) struct InspectionCache {
    /// Shared bytes for EMF/WMF media parts already read from the package so multiple story parts
    /// referencing the same media part share one `Arc<[u8]>` and one [`ImageKey`].
    parts: RefCell<HashMap<String, Arc<[u8]>>>,
    /// Cached one-inch inspection outcome per immutable image payload.
    entries: RefCell<HashMap<(ImageFormat, ImageKey), CacheEntry>>,
    /// Number of one-inch playbacks actually executed (unit tests only).
    #[cfg(test)]
    plays: Cell<usize>,
}

impl InspectionCache {
    /// Returns cached bytes for `part`, or calls `read` once and stores them for reuse across
    /// story parts of the same document.
    pub(crate) fn load_part(
        &self,
        part: &str,
        read: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Option<Arc<[u8]>> {
        if let Some(existing) = self.parts.borrow().get(part) {
            return Some(Arc::clone(existing));
        }
        let data: Arc<[u8]> = read()?.into();
        self.parts
            .borrow_mut()
            .insert(part.to_owned(), Arc::clone(&data));
        Some(data)
    }

    /// Returns the cached one-inch inspection of `image`, playing it once if needed.
    ///
    /// Preserves lazy image loading: non-EMF/WMF images return `None` without calling
    /// [`Image::load_bytes`], and unavailable bytes from a lazy loader return `None` without
    /// caching a permanent failure.
    pub(crate) fn inspect(&self, image: &Image) -> Option<Arc<MetafileInspection>> {
        if !matches!(image.format, ImageFormat::Emf | ImageFormat::Wmf) {
            return None;
        }
        let key = (image.format, image.data.key());
        if let Some(entry) = self.entries.borrow().get(&key) {
            return match entry {
                CacheEntry::Played { inspection, .. } => Some(Arc::clone(inspection)),
                CacheEntry::Invalid { .. } => None,
            };
        }
        let bytes = image.load_bytes()?;
        #[cfg(test)]
        self.plays.set(self.plays.get() + 1);
        let pin = match &image.data {
            ImageData::Inline(arc) => Some(Arc::clone(arc)),
            ImageData::Lazy(_) => None,
        };
        let entry = match play_one_inch(image.format, &bytes) {
            Some(played) => {
                let mut texts = Vec::new();
                collect_texts(played.value, &mut texts);
                let inspection = Arc::new(MetafileInspection {
                    warnings: played.warnings,
                    texts,
                });
                CacheEntry::Played {
                    _pin: pin,
                    inspection,
                }
            }
            None => CacheEntry::Invalid { _pin: pin },
        };
        let result = match &entry {
            CacheEntry::Played { inspection, .. } => Some(Arc::clone(inspection)),
            CacheEntry::Invalid { .. } => None,
        };
        self.entries.borrow_mut().insert(key, entry);
        result
    }

    /// Number of one-inch playbacks executed by this cache (for unit tests).
    #[cfg(test)]
    pub(crate) fn play_count(&self) -> usize {
        self.plays.get()
    }
}

/// Inspects `image` through `cache` when available, or directly without caching when `cache` is
/// `None` (standalone part-reading helpers without a document cache).
pub(crate) fn inspect_with(
    cache: Option<&InspectionCache>,
    image: &Image,
) -> Option<Arc<MetafileInspection>> {
    if let Some(cache) = cache {
        return cache.inspect(image);
    }
    if !matches!(image.format, ImageFormat::Emf | ImageFormat::Wmf) {
        return None;
    }
    let bytes = image.load_bytes()?;
    let played = play_one_inch(image.format, &bytes)?;
    let mut texts = Vec::new();
    collect_texts(played.value, &mut texts);
    Some(Arc::new(MetafileInspection {
        warnings: played.warnings,
        texts,
    }))
}

/// Plays an EMF picture into `frame` with the layout decision layer's resolved `span`.
pub(crate) fn play_emf(
    bytes: &[u8],
    frame: Frame,
    span: FrameSpan,
) -> Option<Warned<Vec<Drawing>>> {
    f_office_emf::play_with_span(bytes, frame, span)
}

/// Plays a WMF picture into `frame` with the layout decision layer's resolved `span` and `share`.
pub(crate) fn play_wmf(
    bytes: &[u8],
    frame: Frame,
    span: FrameSpan,
    share: WindowShare,
) -> Option<Warned<Vec<Drawing>>> {
    f_office_emf::play_wmf_with_span(bytes, frame, span, share)
}

/// Plays an EMF or WMF picture once into a one-inch frame for record-warning and font inspection.
fn play_one_inch(format: ImageFormat, bytes: &[u8]) -> Option<Warned<Vec<Drawing>>> {
    let inch = Length::from_units(Length::UNITS_PER_INCH);
    let frame = Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: inch,
        height: inch,
    };
    if format == ImageFormat::Emf {
        f_office_emf::play(bytes, frame)
    } else {
        f_office_emf::play_wmf(bytes, frame)
    }
}

/// Extracts metafile text runs in drawing order, descending into clipped groups.
fn collect_texts(drawings: Vec<Drawing>, out: &mut Vec<Text>) {
    for drawing in drawings {
        match drawing {
            Drawing::Item(_) => {}
            Drawing::Text(text) => out.push(text),
            Drawing::Clipped(clipped) => collect_texts(clipped.drawings, out),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
