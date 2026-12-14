//! The messages between a viewer and a raster worker, which draws regions of pages away from
//! the viewer's thread: a request to draw one region of one page, and its response.
//!
//! A request names the fonts and images of its page by the digests of their files' bytes, and
//! carries the bytes of a file only when the worker does not hold them yet, so that a file that
//! many pages use goes to the worker once. The glyph runs of its page keep the viewer's font
//! IDs, which are indexes into the viewer's font database only, and the request names the face
//! of each such ID by its file and its index in the file; the worker draws each run with its own
//! face of that file, and resolves no family name. The request's identity says which opening of
//! a document, which page, which version of the page's layout and which resolution it draws, so
//! that a viewer can tell a response that comes too late. A worker that shares no memory with the
//! viewer, such as a Web Worker, takes the request in bytes and gives the response in bytes with
//! its pixels apart ([`RasterRequest::to_bytes`], [`RasterResponse::to_bytes`]).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use f_office_fonts::{FontError, FontId};
use f_office_paint::{Image, ImageFormat, Item, Page};
use sha2::{Digest as _, Sha256};

use crate::{PixelOrder, PixelRegion, Pixmap, RasterError, Warned};

/// The SHA-256 of the bytes of a font file or an image file, by which a request names them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResourceDigest([u8; 32]);

impl ResourceDigest {
    /// The digest of `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// The 32 bytes of the digest.
    #[must_use]
    pub const fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The digest whose 32 bytes are `bytes`, which a message of a worker carries.
    pub(crate) const fn from_array(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

impl fmt::Debug for ResourceDigest {
    /// The first eight bytes in hexadecimal, which tell digests apart in a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .iter()
            .take(8)
            .try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// The bytes of a font file or an image file, with their digest.
#[derive(Clone, PartialEq, Eq)]
pub struct Resource {
    digest: ResourceDigest,
    bytes: Arc<[u8]>,
}

impl Resource {
    /// The bytes, with the digest that this computes of them.
    #[must_use]
    pub fn new(bytes: Arc<[u8]>) -> Self {
        Self {
            digest: ResourceDigest::of(&bytes),
            bytes,
        }
    }

    /// The bytes with their digest, which the caller computed of them.
    pub(crate) const fn digested(digest: ResourceDigest, bytes: Arc<[u8]>) -> Self {
        Self { digest, bytes }
    }

    /// The digest of the bytes.
    #[must_use]
    pub const fn digest(&self) -> ResourceDigest {
        self.digest
    }

    /// The bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The bytes, shared.
    pub(crate) fn into_bytes(self) -> Arc<[u8]> {
        self.bytes
    }
}

impl fmt::Debug for Resource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resource")
            .field("digest", &self.digest)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// One face of a font file: the digest of the file's bytes and the index of the face in the
/// file, which is 0 but in a font collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct FontKey {
    /// The digest of the font file's bytes.
    pub file: ResourceDigest,
    /// The index of the face in the file.
    pub index: u32,
}

/// A font of a request's page: the viewer's ID of it, which the page's glyph runs name, and its
/// face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FontUse {
    /// The viewer's ID of the face.
    pub font: FontId,
    /// The face.
    pub face: FontKey,
}

/// An image of a request's page: the digest of its file's bytes, and the format in which the
/// bytes decode, which can differ from the format that the image declares when the viewer's
/// loader rewrote the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ImageUse {
    /// The digest of the image file's bytes.
    pub bytes: ResourceDigest,
    /// The format in which the bytes decode.
    pub format: ImageFormat,
}

/// Which drawing a request asks for: the opening of a document, the request, the page, the
/// version of the page's layout and the resolution. A response carries its request's identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RequestIdentity {
    /// The opening of the document, which a viewer counts up for each document that it opens.
    pub doc_gen: u64,
    /// The request, unique among the requests of one client.
    pub request_id: u64,
    /// The page's index in the document.
    pub page_index: u32,
    /// The version of the page's layout, which the viewer counts up for each change of the page.
    pub page_version: u64,
    /// The resolution of the drawing, in pixels per inch.
    pub dpi: u32,
}

/// A request to draw one region of one page ([`crate::RasterClient::request`]).
///
/// The page's glyph runs hold no text, which drawing does not read, and its images no bytes:
/// [`RasterRequest::images`] names each image's bytes, in the order in which a walk through the
/// page's items meets the images, each group's items after the group.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RasterRequest {
    /// Which drawing the request asks for.
    pub identity: RequestIdentity,
    /// The region of the page in pixels at the identity's resolution.
    pub region: PixelRegion,
    /// The order of the bytes of each pixel of the response, such as the order of the viewer's
    /// textures, so that the viewer's thread puts the pixels on the screen as they come.
    pub order: PixelOrder,
    /// The page, with its size and its drawing items.
    pub page: Page,
    /// The face of each font that the page's glyph runs name and the viewer has.
    pub fonts: Vec<FontUse>,
    /// The bytes of each image of the page, or `None` where the viewer could not load them.
    pub images: Vec<Option<ImageUse>>,
    /// The font files of [`RasterRequest::fonts`] that the worker does not hold yet.
    pub font_files: Vec<Resource>,
    /// The image files of [`RasterRequest::images`] that the worker does not hold yet.
    pub image_files: Vec<Resource>,
}

/// How long the worker took for a request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RasterTiming {
    /// The loading of the request's files and the naming of its fonts and images.
    pub resources: Duration,
    /// The drawing of the region.
    pub drawing: Duration,
}

/// Why the worker did not draw a request's region.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RasterFailure {
    /// The worker does not hold the files of these digests, which the request names without
    /// their bytes; the client sends them with its next request.
    Missing(Vec<ResourceDigest>),
    /// A font file of the request does not load as a font.
    Font {
        /// The digest of the file.
        file: ResourceDigest,
        /// Why it does not load.
        error: FontError,
    },
    /// The request names another number of images than its page holds.
    Images {
        /// The images that the request names.
        named: usize,
        /// The images that the page holds.
        held: usize,
    },
    /// The rasterizer refused the page, as it would refuse it in the viewer; a font in it is the
    /// viewer's.
    Raster(RasterError),
}

impl fmt::Display for RasterFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(files) => write!(f, "the worker does not hold {} files", files.len()),
            Self::Font { file, error } => {
                write!(f, "the font file {file:?} does not load: {error}")
            }
            Self::Images { named, held } => {
                write!(f, "the request names {named} images of a page of {held}")
            }
            Self::Raster(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RasterFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Font { error, .. } => Some(error),
            Self::Raster(error) => Some(error),
            Self::Missing(_) | Self::Images { .. } => None,
        }
    }
}

/// The answer of the worker to a request ([`crate::RasterWorkerEngine::execute`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RasterResponse {
    /// The identity of the request.
    pub identity: RequestIdentity,
    /// The region of the request.
    pub region: PixelRegion,
    /// The region's pixels, four bytes for each in the request's order, row by row, with the
    /// warnings of the images and glyphs left out, whose fonts are the viewer's.
    pub drawing: Result<Warned<Pixmap>, RasterFailure>,
    /// How long the worker took.
    pub timing: RasterTiming,
    /// The files that the worker dropped after the request to keep within its budget, which the
    /// client sends again when a page needs them.
    pub evicted: Vec<ResourceDigest>,
}

/// Why a response is no longer the drawing that the viewer wants
/// ([`crate::RasterClient::receive`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stale {
    /// It is a drawing of another opening of a document.
    Document,
    /// The client did not ask for it, or no longer waits for it.
    Request,
    /// The page's layout changed after the request.
    PageVersion,
}

impl fmt::Display for Stale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Document => "the drawing is of another opening of a document",
            Self::Request => "the drawing is of a request that the viewer does not wait for",
            Self::PageVersion => "the page changed after the request",
        })
    }
}

impl std::error::Error for Stale {}

/// Calls `visit` with each item of `items` and of the groups among them, in the order of a walk
/// through them, each group's items after the group. The client and the worker walk a request's
/// page in this one order, which pairs its images with [`RasterRequest::images`].
pub(crate) fn each_item_mut(items: &mut [Item], visit: &mut impl FnMut(&mut Item)) {
    for item in items {
        visit(item);
        if let Item::Group(group) = item {
            each_item_mut(&mut group.items, visit);
        }
    }
}

/// The image that an item draws, of an image item or a tiling item.
pub(crate) fn image_of(item: &mut Item) -> Option<&mut Image> {
    match item {
        Item::Image(image) => Some(&mut image.image),
        Item::Tiling(tiling) => Some(&mut tiling.image),
        Item::Glyphs(_) | Item::Rect(_) | Item::Path(_) | Item::Gradient(_) | Item::Group(_) => {
            None
        }
    }
}
