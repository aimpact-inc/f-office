//! Draws a display list as pixels.
//!
//! [`render_page`] draws one page into an RGBA8 [`Pixmap`] on a white background, and
//! [`page_size`] returns the size of that image without drawing it. In a browser, the page
//! copies the pixmap onto a `<canvas>`. Glyphs are filled from their unhinted outlines and never with the text
//! functions of a platform, so the pixels are the same on every machine. Rectangles and paths
//! are filled with the same anti-aliasing as glyphs. PNG, JPEG, GIF, BMP and TIFF images are
//! decoded when they are drawn, scaled to their rectangle, and left out in every other format;
//! each image that would show and is left out gives a [`Warning`] beside the page image. A page
//! decodes and scales an image once for each size that it draws the image at.
//!
//! [`render_region`] draws one rectangle of a page, whose pixels are the page's, with memory
//! that follows the rectangle's size. A viewer that draws away from its own thread makes a
//! [`RasterRequest`] of a region with a [`RasterClient`], which names the page's fonts and
//! images by the digests of their files and sends each file once, and a thread or a Web Worker
//! answers it with a [`RasterWorkerEngine`].
//!
//! Lengths become pixels as `units * dpi / (25,400 * 72)`, with the page origin at the top left
//! corner of the top left pixel.

mod cache;
mod canvas;
mod client;
mod lru;
mod picture;
mod pixmap;
mod protocol;
mod rect_clip;
mod render;
mod wire;
mod worker;

pub use crate::cache::DEFAULT_IMAGE_CACHE_BYTES;
pub use crate::client::{DEFAULT_CLIENT_IMAGE_BYTES, RasterClient};
pub use crate::pixmap::{PixelOrder, Pixmap, PixmapError, luma};
pub use crate::protocol::{
    FontKey, FontUse, ImageUse, RasterFailure, RasterRequest, RasterResponse, RasterTiming,
    RequestIdentity, Resource, ResourceDigest, Stale,
};
pub use crate::render::{
    MAX_PIXELS, PixelRegion, RasterError, Rasterizer, Warned, Warning, Warnings, page_size,
    render_page, render_region,
};
pub use crate::wire::{MAX_GROUP_DEPTH, WireError};
pub use crate::worker::{DEFAULT_RESOURCE_BYTES, RasterWorkerEngine};

#[cfg(test)]
mod region_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod wire_tests;
#[cfg(test)]
mod worker_tests;
