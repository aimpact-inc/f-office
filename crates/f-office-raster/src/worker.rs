//! The raster worker's engine: it keeps the font files and image files that requests send,
//! within a budget of bytes, and draws the regions that requests ask for.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use f_office_fonts::{FontDb, FontId};
use f_office_paint::{
    Image, ImageData, ImageFormat, ImageId, ImageLoader, ImageRef, Item, Page, next_store_id,
};

use crate::lru::ByteLru;
use crate::protocol::{each_item_mut, image_of};
use crate::{
    DEFAULT_IMAGE_CACHE_BYTES, FontUse, ImageUse, PixelRegion, Pixmap, RasterError, RasterFailure,
    RasterRequest, RasterResponse, RasterTiming, Rasterizer, Resource, ResourceDigest, Warned,
    Warning,
};

/// The default budget of the files that a worker keeps between requests: 96 MiB, room for the
/// fonts of a document, which a plan of the editor puts at 10 to 30 MB, and the image files of
/// the pages near the viewport.
pub const DEFAULT_RESOURCE_BYTES: usize = 96 * 1024 * 1024;

/// The index of an image of the worker's loader that has no bytes, for an image whose bytes the
/// viewer could not load: the rasterizer leaves it out with the warning that the viewer's
/// would give.
const NO_BYTES: u32 = u32::MAX;

/// The engine of a raster worker, which a thread or a Web Worker keeps for its life and gives
/// each request ([`RasterWorkerEngine::execute`]).
///
/// It keeps the files that requests send, by their digests: each font file loaded into its own
/// font database, whose IDs are its own, and each image file's bytes. After each request it
/// drops the least recently used files until the rest hold at most its budget of bytes, and the
/// response names them. Its rasterizer keeps the decoded images within a budget of its own.
pub struct RasterWorkerEngine {
    rasterizer: Rasterizer,
    resources: Resources,
}

/// The files that the worker keeps, with what it made of them.
struct Resources {
    files: ByteLru<ResourceDigest, Held>,
    fonts: FontDb,
    images: Arc<HeldImages>,
    /// The index of each image of the worker's loader, by its bytes and their format.
    slots: HashMap<ImageUse, u32>,
    next_slot: u32,
}

/// A file that the worker keeps.
enum Held {
    /// A font file, with the IDs of its faces in the worker's font database.
    Font {
        bytes: Arc<[u8]>,
        faces: Vec<FontId>,
    },
    /// An image file.
    Image(Arc<[u8]>),
}

/// The images that the worker hands the rasterizer, as a loader of images: each index names the
/// bytes of one file in one format. An index is never given again, so that the rasterizer's
/// cache of decoded images, which keys an image by its loader's store and index, never takes
/// another image's pixels.
#[derive(Debug)]
struct HeldImages {
    store: u64,
    slots: Mutex<HashMap<u32, ImageBytes>>,
}

/// The bytes of an image file and the format in which they decode.
type ImageBytes = (Arc<[u8]>, ImageFormat);

/// The worker's IDs of a request's fonts, by the viewer's IDs, and back.
#[derive(Default)]
struct FontNames {
    worker: HashMap<FontId, FontId>,
    viewer: HashMap<FontId, FontId>,
}

impl Default for RasterWorkerEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl RasterWorkerEngine {
    /// An engine with the default budgets: [`DEFAULT_RESOURCE_BYTES`] of files and
    /// [`DEFAULT_IMAGE_CACHE_BYTES`] of decoded images.
    #[must_use]
    pub fn new() -> Self {
        Self::with_budgets(DEFAULT_RESOURCE_BYTES, DEFAULT_IMAGE_CACHE_BYTES)
    }

    /// An engine that keeps `resource_bytes` bytes of files and `decoded_image_bytes` bytes of
    /// decoded images between requests.
    #[must_use]
    pub fn with_budgets(resource_bytes: usize, decoded_image_bytes: usize) -> Self {
        Self {
            rasterizer: Rasterizer::with_image_cache_bytes(decoded_image_bytes),
            resources: Resources {
                files: ByteLru::new(resource_bytes),
                fonts: FontDb::new(),
                images: Arc::new(HeldImages::new()),
                slots: HashMap::new(),
                next_slot: 0,
            },
        }
    }

    /// Draws the region of `request`, after it keeps the request's files, and answers with the
    /// pixels in the request's order, which are the pixels of the viewer's rasterizer for the
    /// same page, region and resolution, and with the files that it dropped after the drawing. `now` gives the time
    /// from any fixed start, by which the response says how long the parts took.
    pub fn execute(
        &mut self,
        request: RasterRequest,
        now: &dyn Fn() -> Duration,
    ) -> RasterResponse {
        let start = now();
        let RasterRequest {
            identity,
            region,
            order,
            page,
            fonts,
            images,
            font_files,
            image_files,
        } = request;
        let named = self
            .resources
            .take(font_files, image_files)
            .and_then(|()| self.resources.name(page, &fonts, &images));
        let ready = now();
        let drawing = named.and_then(|(page, names)| {
            draw(
                &mut self.rasterizer,
                &self.resources.fonts,
                (&page, region, identity.dpi),
                &names,
            )
            .map(|drawn| drawn.map(|pixmap| pixmap.in_order(order)))
        });
        let drawn = now();
        let evicted = self.resources.trim();
        RasterResponse {
            identity,
            region,
            drawing,
            timing: RasterTiming {
                resources: ready.saturating_sub(start),
                drawing: drawn.saturating_sub(ready),
            },
            evicted,
        }
    }
}

#[cfg(test)]
impl RasterWorkerEngine {
    /// The worker's ID of the face `face`.
    pub(crate) fn worker_face(&mut self, face: crate::FontKey) -> Option<FontId> {
        match self.resources.files.get(&face.file) {
            Some(Held::Font { faces, .. }) => faces.get(usize::try_from(face.index).ok()?).copied(),
            _ => None,
        }
    }

    /// The number of files that the worker holds.
    pub(crate) fn held_files(&self) -> usize {
        self.resources.files.len()
    }

    /// The bytes of the files that the worker holds.
    pub(crate) const fn held_bytes(&self) -> usize {
        self.resources.files.used()
    }
}

/// Draws `region` of `page` at `dpi` with the worker's fonts, and gives the viewer's font IDs
/// to the warnings and the error.
fn draw(
    rasterizer: &mut Rasterizer,
    fonts: &FontDb,
    (page, region, dpi): (&Page, PixelRegion, u32),
    names: &FontNames,
) -> Result<Warned<Pixmap>, RasterFailure> {
    match rasterizer.render_region(page, fonts, region, dpi) {
        Ok(drawn) => Ok(Warned::new(
            drawn.value,
            drawn.warnings.map(|warning| names.viewer_warning(warning)),
        )),
        Err(error) => Err(RasterFailure::Raster(names.viewer_error(error))),
    }
}

impl Resources {
    /// Keeps the files of a request: each font file loaded into the worker's font database.
    fn take(&mut self, fonts: Vec<Resource>, images: Vec<Resource>) -> Result<(), RasterFailure> {
        for file in images {
            let (digest, bytes) = (file.digest(), file.into_bytes());
            if !self.files.contains(&digest) {
                let length = bytes.len();
                self.files.insert(digest, Held::Image(bytes), length);
            }
        }
        for file in fonts {
            let (digest, bytes) = (file.digest(), file.into_bytes());
            if self.files.contains(&digest) {
                continue;
            }
            let faces =
                self.fonts
                    .add_font(Arc::clone(&bytes))
                    .map_err(|error| RasterFailure::Font {
                        file: digest,
                        error,
                    })?;
            let length = bytes.len();
            self.files
                .insert(digest, Held::Font { bytes, faces }, length);
        }
        Ok(())
    }

    /// The page of a request with the worker's fonts and images in place of the viewer's, and
    /// the names of its fonts, when the worker holds every file that it names.
    fn name(
        &mut self,
        page: Page,
        fonts: &[FontUse],
        images: &[Option<ImageUse>],
    ) -> Result<(Page, FontNames), RasterFailure> {
        let mut missing: Vec<ResourceDigest> = fonts
            .iter()
            .map(|font| font.face.file)
            .chain(images.iter().flatten().map(|image| image.bytes))
            .filter(|file| self.files.get(file).is_none())
            .collect();
        if !missing.is_empty() {
            missing.sort_unstable();
            missing.dedup();
            return Err(RasterFailure::Missing(missing));
        }
        let mut names = self.font_names(fonts);
        let slots = self.image_slots(images);
        let mut slots = slots.iter();
        let mut held = 0;
        let loader = &self.images;
        let page = page.map_items(|mut items| {
            each_item_mut(&mut items, &mut |item| {
                if let Item::Glyphs(run) = item {
                    run.font = names.worker_font(run.font);
                }
                if let Some(image) = image_of(item) {
                    held += 1;
                    loader.place(image, slots.next().copied().unwrap_or(NO_BYTES));
                }
            });
            items
        });
        if held == images.len() {
            Ok((page, names))
        } else {
            Err(RasterFailure::Images {
                named: images.len(),
                held,
            })
        }
    }

    /// The worker's face of each font of a request whose file the worker holds and has the face.
    fn font_names(&mut self, fonts: &[FontUse]) -> FontNames {
        let mut names = FontNames::default();
        for font in fonts {
            if let Some(Held::Font { faces, .. }) = self.files.get(&font.face.file)
                && let Some(&face) = usize::try_from(font.face.index)
                    .ok()
                    .and_then(|index| faces.get(index))
            {
                names.worker.insert(font.font, face);
                names.viewer.insert(face, font.font);
            }
        }
        names
    }

    /// The index in the worker's loader of each image of a request, which it makes for the
    /// bytes of a file in a format that no earlier request named, or [`NO_BYTES`].
    fn image_slots(&mut self, images: &[Option<ImageUse>]) -> Vec<u32> {
        let count = u32::try_from(images.len()).unwrap_or(NO_BYTES);
        if self.next_slot > NO_BYTES.saturating_sub(count) {
            // The indexes of this loader ran out: a loader with a store of its own starts
            // again from 0, so that no index names other bytes in the rasterizer's cache.
            self.images = Arc::new(HeldImages::new());
            self.slots.clear();
            self.next_slot = 0;
        }
        images
            .iter()
            .map(|image| image.map_or(NO_BYTES, |image| self.image_slot(image)))
            .collect()
    }

    fn image_slot(&mut self, image: ImageUse) -> u32 {
        if let Some(&slot) = self.slots.get(&image) {
            return slot;
        }
        let Some(Held::Image(bytes)) = self.files.get(&image.bytes) else {
            return NO_BYTES;
        };
        let slot = self.next_slot;
        self.images.hold(slot, Arc::clone(bytes), image.format);
        self.slots.insert(image, slot);
        self.next_slot += 1;
        slot
    }

    /// Drops the least recently used files until the rest hold at most the budget, and returns
    /// their digests. When a font file goes, the font database loads the other font files again,
    /// with new IDs, since a database adds faces only.
    fn trim(&mut self) -> Vec<ResourceDigest> {
        let dropped = self.files.trim();
        let mut fonts_dropped = false;
        for (digest, held) in &dropped {
            match held {
                Held::Font { .. } => fonts_dropped = true,
                Held::Image(_) => self.images.drop_file(&mut self.slots, *digest),
            }
        }
        if fonts_dropped {
            self.fonts = FontDb::new();
            for held in self.files.values_mut() {
                if let Held::Font { bytes, faces } = held {
                    // The file loaded before, so it loads again; a face that did not would
                    // be unknown, as the viewer's rasterizer treats a face that it lacks.
                    *faces = self.fonts.add_font(Arc::clone(bytes)).unwrap_or_default();
                }
            }
        }
        dropped.into_iter().map(|(digest, _)| digest).collect()
    }
}

impl HeldImages {
    fn new() -> Self {
        Self {
            store: next_store_id(),
            slots: Mutex::new(HashMap::new()),
        }
    }

    /// Names by `slot` the bytes of an image file in `format`.
    fn hold(&self, slot: u32, bytes: Arc<[u8]>, format: ImageFormat) {
        let mut held = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(slot, (bytes, format));
    }

    /// Puts the worker's image of index `slot` in place of the bytes of `image`.
    fn place(self: &Arc<Self>, image: &mut Image, slot: u32) {
        let id = ImageId::new(self.store, slot);
        let length = self.slot(slot).map_or(0, |(bytes, _)| {
            u64::try_from(bytes.len()).unwrap_or(u64::MAX)
        });
        image.data = ImageData::Lazy(ImageRef::new(id, length, self.loader()));
    }

    /// Forgets every index of the bytes of the file `digest`.
    fn drop_file(&self, slots: &mut HashMap<ImageUse, u32>, digest: ResourceDigest) {
        let mut held = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots.retain(|image, slot| {
            let keep = image.bytes != digest;
            if !keep {
                held.remove(slot);
            }
            keep
        });
    }

    fn slot(&self, slot: u32) -> Option<ImageBytes> {
        let held = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        held.get(&slot).cloned()
    }

    fn loader(self: &Arc<Self>) -> Arc<dyn ImageLoader> {
        Arc::clone(self) as Arc<dyn ImageLoader>
    }
}

impl ImageLoader for HeldImages {
    fn load(&self, index: u32) -> Option<Arc<[u8]>> {
        self.slot(index).map(|(bytes, _)| bytes)
    }

    fn load_with_format(&self, index: u32, _: ImageFormat) -> Option<(Arc<[u8]>, ImageFormat)> {
        self.slot(index)
    }
}

impl FontNames {
    /// The worker's ID of the viewer's font `font`: its face, or for a font whose face the
    /// worker does not have, an ID that its database does not know, one for each such font,
    /// so that the rasterizer refuses it as the viewer's would and the error names it.
    fn worker_font(&mut self, font: FontId) -> FontId {
        if let Some(&face) = self.worker.get(&font) {
            return face;
        }
        let unknown = u32::try_from(self.worker.len()).map_or(FontId::from_index(0), |count| {
            FontId::from_index(u32::MAX - count)
        });
        self.worker.insert(font, unknown);
        self.viewer.insert(unknown, font);
        unknown
    }

    fn viewer_font(&self, face: FontId) -> FontId {
        self.viewer.get(&face).copied().unwrap_or(face)
    }

    fn viewer_warning(&self, warning: Warning) -> Warning {
        match warning {
            Warning::GlyphSkipped { font, glyph, cause } => Warning::GlyphSkipped {
                font: self.viewer_font(font),
                glyph,
                cause,
            },
            Warning::ImageSkipped { .. } => warning,
        }
    }

    fn viewer_error(&self, error: RasterError) -> RasterError {
        match error {
            RasterError::UnknownFont(font) => RasterError::UnknownFont(self.viewer_font(font)),
            RasterError::UnknownGlyph { font, glyph } => RasterError::UnknownGlyph {
                font: self.viewer_font(font),
                glyph,
            },
            RasterError::PageSize | RasterError::TooManyPixels { .. } => error,
        }
    }
}
