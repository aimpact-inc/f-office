//! The viewer's side of a raster worker: it makes the requests to draw regions of pages, sends
//! each font file and image file to the worker once, and tells which responses come too late.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use f_office_fonts::{FontBytes, FontDb, FontId};
use f_office_paint::{Image, ImageData, ImageKey, Item, Page};

use crate::lru::ByteLru;
use crate::protocol::{each_item_mut, image_of};
use crate::{
    FontKey, FontUse, ImageUse, PixelOrder, PixelRegion, RasterFailure, RasterRequest,
    RasterResponse, RequestIdentity, Resource, ResourceDigest, Stale,
};

/// The default budget of the client's record of image digests: 64 MiB of image files that it
/// keeps from being freed, so that the address of a file that it knows stays that file's.
pub const DEFAULT_CLIENT_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// The viewer's side of one raster worker ([`crate::RasterWorkerEngine`]).
///
/// It makes each request of the drawing of a region of a page at a resolution, in the client's
/// pixel order, with the identity of the request, the faces of the page's fonts and the bytes
/// of the page's images, and the files that the worker does not hold by its record. A response
/// that names files that the worker dropped, or does not hold, corrects the record, so that the
/// next request sends them. A response is the drawing that the viewer wants when it answers a
/// request of the client's current opening of a document, of the page's current version, and
/// the client still waits for it: a viewer that wants a page at another resolution, as after a
/// zoom, stops waiting for the drawings at the earlier one ([`RasterClient::cancel`]).
pub struct RasterClient {
    doc_gen: u64,
    order: PixelOrder,
    last_request: u64,
    versions: HashMap<u32, u64>,
    waiting: HashMap<u64, RequestIdentity>,
    sent: HashSet<ResourceDigest>,
    /// The digest of each font file by the address and the length of its bytes, which the
    /// entry keeps from being freed.
    font_files: HashMap<(usize, usize), (FontBytes, ResourceDigest)>,
    images: ByteLru<ImageKey, KnownImage>,
    no_bytes: Arc<[u8]>,
}

/// An image whose bytes the client read once, with the image's own bytes, which keep the
/// address of an inline image from being freed.
struct KnownImage {
    _held: Option<Arc<[u8]>>,
    found: ImageUse,
}

/// What a walk through a request's page finds.
#[derive(Default)]
struct Found {
    fonts: BTreeSet<FontId>,
    images: Vec<Option<ImageUse>>,
    image_files: Vec<Resource>,
}

impl RasterClient {
    /// A client for the opening `doc_gen` of a document, whose responses hold their pixels in
    /// `order`.
    #[must_use]
    pub fn new(doc_gen: u64, order: PixelOrder) -> Self {
        Self {
            doc_gen,
            order,
            last_request: 0,
            versions: HashMap::new(),
            waiting: HashMap::new(),
            sent: HashSet::new(),
            font_files: HashMap::new(),
            images: ByteLru::new(DEFAULT_CLIENT_IMAGE_BYTES),
            no_bytes: Arc::from(Vec::new()),
        }
    }

    /// The request to draw `region` of `page` at `dpi` pixels per inch, the page `index` of the
    /// document in the version `version` of its layout, whose fonts are faces of `fonts`. It
    /// makes the page's version the current one, and the client waits for the response.
    pub fn request(
        &mut self,
        page: &Page,
        fonts: &FontDb,
        (index, version): (u32, u64),
        region: PixelRegion,
        dpi: u32,
    ) -> RasterRequest {
        self.last_request += 1;
        let identity = RequestIdentity {
            doc_gen: self.doc_gen,
            request_id: self.last_request,
            page_index: index,
            page_version: version,
            dpi,
        };
        self.versions.insert(index, version);
        self.waiting.insert(identity.request_id, identity);
        let mut found = Found::default();
        let page = page.clone().map_items(|mut items| {
            each_item_mut(&mut items, &mut |item| self.compact(item, &mut found));
            items
        });
        self.images.trim();
        let mut font_files = Vec::new();
        let font_uses = found
            .fonts
            .iter()
            .filter_map(|&font| self.font_use(fonts, font, &mut font_files))
            .collect();
        RasterRequest {
            identity,
            region,
            order: self.order,
            page,
            fonts: font_uses,
            images: found.images,
            font_files,
            image_files: found.image_files,
        }
    }

    /// Takes `response`, whose files the worker dropped or does not hold go again with the next
    /// request that needs them, and says whether it is the drawing that the viewer wants. The
    /// client waits for a request's response once.
    ///
    /// # Errors
    ///
    /// [`Stale`] says why the response is no longer the drawing that the viewer wants.
    pub fn receive(&mut self, response: &RasterResponse) -> Result<(), Stale> {
        for file in &response.evicted {
            self.sent.remove(file);
        }
        if let Err(RasterFailure::Missing(files)) = &response.drawing {
            for file in files {
                self.sent.remove(file);
            }
        }
        let identity = response.identity;
        let asked = self.waiting.remove(&identity.request_id);
        if identity.doc_gen != self.doc_gen {
            return Err(Stale::Document);
        }
        if asked != Some(identity) {
            return Err(Stale::Request);
        }
        if self.versions.get(&identity.page_index) != Some(&identity.page_version) {
            return Err(Stale::PageVersion);
        }
        Ok(())
    }

    /// Stops waiting for the response to the request `request_id`, and says whether the client
    /// waited for it.
    pub fn cancel(&mut self, request_id: u64) -> bool {
        self.waiting.remove(&request_id).is_some()
    }

    /// Makes `version` the current version of the layout of the page `index`.
    pub fn page_changed(&mut self, index: u32, version: u64) {
        self.versions.insert(index, version);
    }

    /// Serves the opening `doc_gen` of a document from the next request: the client waits for
    /// no response of the earlier one and knows none of its pages. The worker keeps its files.
    pub fn set_document(&mut self, doc_gen: u64) {
        self.doc_gen = doc_gen;
        self.waiting.clear();
        self.versions.clear();
        self.font_files.clear();
    }

    /// Takes the text out of a glyph run and the bytes out of an image, and notes the run's font
    /// and the image's bytes.
    fn compact(&mut self, item: &mut Item, found: &mut Found) {
        if let Item::Glyphs(run) = item {
            found.fonts.insert(run.font);
            run.text = String::new();
        }
        if let Some(image) = image_of(item) {
            let named = self.image_use(image, &mut found.image_files);
            found.images.push(named);
            image.data = ImageData::Inline(Arc::clone(&self.no_bytes));
        }
    }

    /// The bytes of `image`, whose file goes to `files` when the worker does not hold it, or
    /// `None` when they do not load.
    fn image_use(&mut self, image: &Image, files: &mut Vec<Resource>) -> Option<ImageUse> {
        let key = image.cache_key();
        let (found, loaded) = if let Some(known) = self.images.get(&key) {
            (known.found, None)
        } else {
            let (found, bytes) = self.read_image(image, key)?;
            (found, Some(bytes))
        };
        if !self.sent.contains(&found.bytes) {
            let bytes = match loaded {
                Some(bytes) => bytes,
                None => image.load_bytes_with_format()?.0,
            };
            self.sent.insert(found.bytes);
            files.push(Resource::digested(found.bytes, bytes));
        }
        Some(found)
    }

    /// The bytes of `image`, which the client reads for the first time, and their digest and
    /// format, which it keeps under `key`, or `None` when they do not load.
    fn read_image(&mut self, image: &Image, key: ImageKey) -> Option<(ImageUse, Arc<[u8]>)> {
        let (bytes, format) = image.load_bytes_with_format()?;
        let found = ImageUse {
            bytes: ResourceDigest::of(&bytes),
            format,
        };
        let held = image.data.inline_bytes().cloned();
        let pinned = held.as_ref().map_or(0, |held| held.len());
        self.images
            .insert(key, KnownImage { _held: held, found }, pinned);
        Some((found, bytes))
    }

    /// The face of the font `font` of `fonts`, whose file goes to `files` when the worker does
    /// not hold it, or `None` for a face that `fonts` does not have or whose file did not load,
    /// which the worker then does not know, as the viewer's rasterizer would not.
    fn font_use(
        &mut self,
        fonts: &FontDb,
        font: FontId,
        files: &mut Vec<Resource>,
    ) -> Option<FontUse> {
        let (bytes, index) = fonts.data(font)?;
        let address = (bytes.as_ptr().addr(), bytes.len());
        let file = self
            .font_files
            .entry(address)
            .or_insert_with(|| (bytes.clone(), ResourceDigest::of(bytes)))
            .1;
        if self.sent.insert(file) {
            files.push(Resource::digested(file, Arc::from(&**bytes)));
        }
        Some(FontUse {
            font,
            face: FontKey { file, index },
        })
    }
}
