//! The files of the pictures that a target's PDF writer writes again.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use f_office_paint::{
    AlphaMix, ColorEffectsOrder, DEFAULT_IMAGE_BYTES_CACHE, DisplayList, GroupPlaces, ImageColor,
    ImageData, ImageFormat, ImageId, ImageItem, ImageLoader, ImageRef, InkConversion, Item,
    JpegQuality, JpegSample, JpegShare, LruBytesCache, MAX_DECODED_BYTES,
    MAX_DECODED_BYTES_TO_WRITE_AGAIN, PaletteClass, PictureCrop, Resampler, Turn, next_store_id,
};
use f_office_units::{Length, div_round_i128};

use crate::{Warning, Warnings};
use f_office_paint::image_header::{
    JpegFrame, bmp_header, gif_pixels, jpeg_frame, png_can_be_clear, png_color_type, png_header,
    png_header_complete, png_palette_class, tiff_header,
};

mod resample;

/// The pixels of a file that the writer keeps, as left, top, right and bottom pixel edges.
type Part = [usize; 4];

/// Exact fractional source crop rectangle `[left, top, right, bottom]` stored as IEEE-754 bits
/// so it can participate in deduplication keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct FractionalBounds([u64; 4]);

impl FractionalBounds {
    fn from_f64(bounds: [f64; 4]) -> Self {
        Self(bounds.map(f64::to_bits))
    }

    fn as_f64(self) -> [f64; 4] {
        self.0.map(f64::from_bits)
    }
}

/// The pixel size to which the writer resamples a picture, and how it finds the new pixels.
type Resampled = ((usize, usize), Resampler);

/// A picture file, by the number of its bytes ([`Files::number`]), the part of its pixels that
/// the writer keeps, or `None` for all, any fractional crop bounds, the pixel size at which the
/// writer writes it with how it finds its pixels, or `None` for the part's own, its
/// four-component ink conversion, and whether a color effect requires lossless encoding.
type Key = (
    usize,
    Option<Part>,
    Option<FractionalBounds>,
    Option<Resampled>,
    InkConversion,
    bool,
    ImageColor,
);

/// The picture files of a display list. Each file gets a number for its bytes, so that two
/// files of the same bytes share what the writer writes, and the header of each file is read
/// once for each format. The uses of one file hold the same `Arc`, since a story reads each of
/// its parts once, so the bytes of each `Arc` are hashed only when the registry first meets
/// it: the work grows with the size of the files and with the count of their uses, and not
/// with the product of the two.
#[derive(Default)]
struct Files {
    /// The number of each `Arc`, by the place of its bytes in memory.
    by_place: HashMap<SamePlace, usize>,
    /// The number of each content, by its bytes.
    by_bytes: HashMap<Arc<[u8]>, usize>,
    /// What the header gives for each number in each format.
    headers: HashMap<(usize, ImageFormat), Header>,
}

impl Files {
    /// The number of the bytes of `data`: the same for two `Arc`s of the same bytes.
    fn number(&mut self, data: &Arc<[u8]>) -> usize {
        let by_bytes = &mut self.by_bytes;
        *self
            .by_place
            .entry(SamePlace(Arc::clone(data)))
            .or_insert_with(|| {
                count_read_bytes(data.len());
                let next = by_bytes.len();
                *by_bytes.entry(Arc::clone(data)).or_insert(next)
            })
    }

    /// What the header of the file `number`, whose bytes are `data`, gives in `format`.
    fn header(&mut self, number: usize, data: &[u8], format: ImageFormat) -> Header {
        *self.headers.entry((number, format)).or_insert_with(|| {
            count_read_bytes(data.len());
            Header::of(data, format)
        })
    }
}

/// The `Arc` of a file, compared and hashed by the place of its bytes in memory and not by the
/// bytes. It keeps the `Arc`, so that no other file takes that place while it lives.
struct SamePlace(Arc<[u8]>);

impl PartialEq for SamePlace {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for SamePlace {}

impl Hash for SamePlace {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.as_ptr().addr().hash(state);
    }
}

/// What the writer reads from the header of a picture file: the pixel size of a JPEG or PNG
/// file, when the header gives it, whether a JPEG frame header is supported by `f_office_jpeg`,
/// the class of the palette of a PNG file ([`png_palette_class`]), and whether a PNG file has an
/// RGB color type (2 or 6).
#[derive(Clone, Copy)]
struct Header {
    pixels: Option<(usize, usize)>,
    jpeg_rewritable: bool,
    palette: Option<PaletteClass>,
    png_rgb: bool,
    png_clear: bool,
}

impl Header {
    /// Reads the header of the file `data` in `format`.
    fn of(data: &[u8], format: ImageFormat) -> Self {
        match format {
            ImageFormat::Jpeg => {
                let frame = jpeg_frame(data);
                Self {
                    pixels: frame.map(|frame| frame.pixels),
                    jpeg_rewritable: frame.is_some_and(jpeg_frame_rewritable),
                    palette: None,
                    png_rgb: false,
                    png_clear: false,
                }
            }
            ImageFormat::Png => Self {
                pixels: png_header(data).map(|header| header.pixels),
                jpeg_rewritable: false,
                palette: png_palette_class(data),
                png_rgb: png_color_type(data).is_some_and(|kind| RGB_TYPES.contains(&kind)),
                png_clear: png_can_be_clear(data).unwrap_or(false),
            },
            ImageFormat::Bmp => bmp_header(data).map_or(Self::empty(), |header| Self {
                pixels: Some(header.pixels),
                jpeg_rewritable: false,
                palette: header.palette,
                png_rgb: header.truecolor,
                png_clear: false,
            }),
            ImageFormat::Gif => Self {
                pixels: gif_pixels(data),
                jpeg_rewritable: false,
                palette: None,
                png_rgb: true,
                png_clear: false,
            },
            ImageFormat::Tiff => tiff_header(data).map_or(Self::empty(), |header| Self {
                pixels: Some(header.pixels),
                jpeg_rewritable: false,
                palette: header.palette,
                png_rgb: header.rgb,
                png_clear: false,
            }),
            _ => Self::empty(),
        }
    }

    const fn empty() -> Self {
        Self {
            pixels: None,
            jpeg_rewritable: false,
            palette: None,
            png_rgb: false,
            png_clear: false,
        }
    }

    /// Reads the header of a lazy [`ImageRef`] from a bounded leading prefix, falling back to full
    /// bytes when a JPEG frame header or PNG pre-`IDAT` metadata lies past the prefix.
    fn of_lazy(handle: &ImageRef, format: ImageFormat) -> Self {
        const PREFIX: usize = 64 * 1024;
        if let Some(prefix) = handle.load_prefix(PREFIX) {
            let header = Self::of(&prefix, format);
            let complete = match format {
                ImageFormat::Jpeg | ImageFormat::Tiff => header.pixels.is_some(),
                ImageFormat::Png => png_header_complete(&prefix) || prefix.len() < PREFIX,
                _ => true,
            };
            if complete {
                return header;
            }
        }
        handle
            .load()
            .map_or(Self::empty(), |full| Self::of(&full, format))
    }
}

/// Checks from a JPEG's frame header alone whether `jpeg_again` can decode and re-encode it:
/// sequential/progressive 8-bit Huffman with 1 or 3 components within [`MAX_DECODED_BYTES`], or
/// 4-component CMYK/YCCK within [`MAX_DECODED_BYTES_TO_WRITE_AGAIN`].
fn jpeg_frame_rewritable(frame: JpegFrame<'_>) -> bool {
    if !matches!(frame.marker, 0xC0..=0xC2) || frame.precision != 8 {
        return false;
    }
    let (width, height) = frame.pixels;
    let count = usize::from(frame.components);
    if width == 0 || height == 0 {
        return false;
    }
    if count == 4 {
        return frame.component_fields.len() >= 3 * count
            && !exceeds_png_rewrite_limit(Some((width, height)));
    }
    if !matches!(count, 1 | 3) {
        return false;
    }
    let Some(fields) = frame.component_fields.get(..3 * count) else {
        return false;
    };
    jpeg_sampling_within_limit(fields, (width, height), count)
}

/// Validates component sampling factors and block-buffer size against [`MAX_DECODED_BYTES`].
fn jpeg_sampling_within_limit(
    fields: &[u8],
    (width, height): (usize, usize),
    count: usize,
) -> bool {
    let mut parts = [(0_usize, 0_usize); 3];
    let (mut h_max, mut v_max) = (0_usize, 0_usize);
    for (idx, &[_, sampling, table]) in fields.as_chunks::<3>().0.iter().enumerate() {
        let (h, v) = (usize::from(sampling >> 4), usize::from(sampling & 15));
        if h == 0 || v == 0 || table > 3 {
            return false;
        }
        h_max = h_max.max(h);
        v_max = v_max.max(v);
        if let Some(slot) = parts.get_mut(idx) {
            *slot = (h, v);
        }
    }
    let Some(active) = parts.get(..count) else {
        return false;
    };
    if active.iter().any(|&(h, v)| {
        !h_max.is_multiple_of(h)
            || !v_max.is_multiple_of(v)
            || !matches!((h_max / h, v_max / v), (1 | 2, 1) | (2, 2))
    }) {
        return false;
    }
    let mcus = (width.div_ceil(8 * h_max), height.div_ceil(8 * v_max));
    let Some(blocks) = active.iter().try_fold(0_usize, |sum, &(h, v)| {
        sum.checked_add(mcus.0.checked_mul(h)?.checked_mul(mcus.1.checked_mul(v)?)?)
    }) else {
        return false;
    };
    blocks
        .checked_mul(size_of::<[i32; 64]>())
        .and_then(|bytes| u64::try_from(bytes).ok())
        .is_some_and(|bytes| bytes <= MAX_DECODED_BYTES)
}

/// Deferred rewrite rule for one lazy [`ImageRef`].
#[derive(Clone, Copy, Debug)]
enum LazyRewriteKind {
    Jpeg {
        quality: JpegQuality,
    },
    PngOrJpeg {
        quality: JpegQuality,
        share: JpegShare,
        jpeg_sample: Option<JpegSample>,
    },
    Png,
    LosslessPng,
}

/// Specification stored per deduplicated lazy image rewrite (no decoded/re-encoded bytes pinned).
#[derive(Clone, Debug)]
struct LazyRewriteSpec {
    source: ImageRef,
    format: ImageFormat,
    part: Option<Part>,
    fractional: Option<FractionalBounds>,
    size: Option<Resampled>,
    kind: LazyRewriteKind,
    crop: PictureCrop,
    alpha_mix: AlphaMix,
    inks: InkConversion,
    /// The color effects that the rewrite applies to the file's own pixels before it
    /// resamples them, or [`ImageColor::Original`] for none.
    color: ImageColor,
}

/// Deduplication key for lazy image rewrites.
type LazyKey = (
    ImageId,
    Option<Part>,
    Option<FractionalBounds>,
    Option<Resampled>,
    InkConversion,
    bool,
    ImageColor,
);

/// Lazily performs target picture rewriting (`jpeg_again`, `png_or_jpeg`, `png_again`) on demand
/// when a page or tile is rasterized or emitted to PDF, behind a bounded 16 MiB LRU cache.
#[derive(Debug)]
struct LazyRewritingLoader {
    store_id: u64,
    specs: Mutex<LazySpecTable>,
    cache: LruBytesCache,
}

#[derive(Debug, Default)]
struct LazySpecTable {
    list: Vec<LazyRewriteSpec>,
    by_key: HashMap<LazyKey, u32>,
}

impl LazyRewritingLoader {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            store_id: next_store_id(),
            specs: Mutex::new(LazySpecTable::default()),
            cache: LruBytesCache::new(DEFAULT_IMAGE_BYTES_CACHE),
        })
    }

    fn intern(self: &Arc<Self>, key: LazyKey, spec: LazyRewriteSpec) -> ImageRef {
        let byte_len = spec.source.byte_len();
        let index = {
            let Ok(mut table) = self.specs.lock() else {
                return spec.source;
            };
            if let Some(&existing) = table.by_key.get(&key) {
                existing
            } else {
                let next = u32::try_from(table.list.len()).unwrap_or(u32::MAX);
                table.list.push(spec);
                table.by_key.insert(key, next);
                next
            }
        };
        ImageRef::new(
            ImageId::new(self.store_id, index),
            byte_len,
            Arc::clone(self) as Arc<dyn ImageLoader>,
        )
    }

    fn spec(&self, index: u32) -> Option<LazyRewriteSpec> {
        let table = self.specs.lock().ok()?;
        let idx = usize::try_from(index).ok()?;
        table.list.get(idx).cloned()
    }
}

impl ImageLoader for LazyRewritingLoader {
    fn load(&self, index: u32) -> Option<Arc<[u8]>> {
        self.load_with_format(index, ImageFormat::Unknown)
            .map(|(bytes, _)| bytes)
    }

    fn load_with_format(
        &self,
        index: u32,
        fallback: ImageFormat,
    ) -> Option<(Arc<[u8]>, ImageFormat)> {
        if let Some(cached) = self.cache.get(index) {
            return Some(cached);
        }
        let spec = self.spec(index)?;
        let raw = spec.source.load()?;
        let dummy_resampling =
            |_pixels: (usize, usize), _palette: Option<PaletteClass>, _item: &ImageItem| None;
        let rewritten = match spec.kind {
            LazyRewriteKind::Jpeg { quality } => {
                jpeg_again(&raw, (spec.part, spec.size), quality, spec.crop, spec.inks)
                    .map(|bytes| (bytes, ImageFormat::Jpeg))
            }
            LazyRewriteKind::PngOrJpeg {
                quality,
                share,
                jpeg_sample,
            } => {
                let rewriting = Rewriting {
                    quality: Some(quality),
                    jpeg_share: Some(share),
                    jpeg_sample,
                    crop: spec.crop,
                    alpha_mix: spec.alpha_mix,
                    color_effects: ColorEffectsOrder::AfterResampling,
                    resampling: &dummy_resampling,
                };
                png_or_jpeg(
                    &raw,
                    spec.format,
                    (spec.part, spec.size),
                    (quality, share),
                    rewriting,
                )
            }
            LazyRewriteKind::Png => lossless_png_again(
                &raw,
                spec.format,
                (spec.part, None, spec.size),
                spec.alpha_mix,
                spec.crop,
                (InkConversion::default(), &ImageColor::Original),
            )
            .map(|bytes| (bytes, ImageFormat::Png)),
            LazyRewriteKind::LosslessPng => lossless_png_again(
                &raw,
                spec.format,
                (spec.part, spec.fractional, spec.size),
                spec.alpha_mix,
                spec.crop,
                (spec.inks, &spec.color),
            )
            .map(|bytes| (bytes, ImageFormat::Png)),
        };
        let (bytes, format) = rewritten.unwrap_or((
            raw,
            if spec.format == ImageFormat::Unknown {
                fallback
            } else {
                spec.format
            },
        ));
        self.cache.insert(index, Arc::clone(&bytes), format);
        Some((bytes, format))
    }
}

#[cfg(test)]
thread_local! {
    /// The bytes of picture files that [`Files`] reads on this thread: the whole file for the
    /// hash of each `Arc` that it meets first, and the whole file for each header that it
    /// reads, as an upper bound. A test bounds the work of many uses of one file by this
    /// count, and not by a time.
    static READ_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `bytes` read bytes of picture files (`READ_BYTES`). Only a test build keeps the
/// count.
fn count_read_bytes(bytes: usize) {
    #[cfg(test)]
    READ_BYTES.with(|read| read.set(read.get() + bytes));
    #[cfg(not(test))]
    let _ = bytes;
}

/// The pixel size at which the writer writes a picture of the given pixels, of the given
/// palette class when it is a PNG picture of a palette of one, in its item, with how it finds
/// the new pixels, or `None` for its own ([`f_office_paint::Writer::resampled_size`]).
pub type Resampling<'a> =
    &'a dyn Fn((usize, usize), Option<PaletteClass>, &ImageItem) -> Option<Resampled>;

/// How the target's writer writes the files of pictures ([`f_office_paint::Writer`]).
#[derive(Clone, Copy)]
pub struct Rewriting<'a> {
    /// The quality at which it writes each JPEG picture again, or `None` to keep the files.
    pub quality: Option<JpegQuality>,
    /// The share of the color under Flate below which it writes an opaque RGB picture of a PNG
    /// file as a JPEG file at `quality`, or `None` to keep each PNG file lossless.
    pub jpeg_share: Option<JpegShare>,
    /// The second test of a picture that `jpeg_share` takes, which keeps it a JPEG file, or
    /// `None` for none.
    pub jpeg_sample: Option<JpegSample>,
    /// How it writes a cropped picture.
    pub crop: PictureCrop,
    /// How it mixes the colors of a picture with an alpha when it resamples it.
    pub alpha_mix: AlphaMix,
    /// When it applies a picture's color effects to a picture that it resamples.
    pub color_effects: ColorEffectsOrder,
    /// The pixel size to which it resamples a picture.
    pub resampling: Resampling<'a>,
}

/// Writes the file of each picture of the pages again as the target's writer does. With a JPEG
/// `quality`, each JPEG picture becomes a baseline JPEG file at that quality. When the writer
/// writes the visible part of a cropped picture ([`PictureCrop::keeps_visible_part`]), an
/// upright cropped JPEG or PNG picture keeps only the pixels of its visible part
/// ([`visible_part`]), and is drawn at its clip with no clip. Each JPEG or PNG picture to which
/// `resampling` gives a pixel size, for its own pixels or its visible part's and the class of
/// its palette ([`png_palette_class`]), is resampled to it first as `resampling` and the crop
/// say ([`part_resampled`]), and a PNG picture stays a PNG file. Pages that show the same file with the same part
/// at the same size share the new one, and each file is hashed and its header read once
/// ([`Files`]). A file that the decoder does not read, such as a CMYK or
/// a lossless JPEG file, a JPEG file whose frame needs more than [`MAX_DECODED_BYTES`] or a PNG
/// file whose RGBA pixels need more than [`MAX_DECODED_BYTES_TO_WRITE_AGAIN`], stays as it is with
/// its clip, with a warning for each use, and so do turned pictures and the pictures inside a
/// group of a picture's own items, which the writer writes in the picture's own space; a
/// picture in a group of the page's items, which only cuts it ([`page_images`]), is written as
/// the page's. Without a JPEG quality, a JPEG picture also stays as it is.
pub fn write_pictures_again(
    list: DisplayList,
    rewriting: Rewriting,
    warnings: &mut Warnings,
) -> DisplayList {
    let mut files = Files::default();
    let mut lazy_headers: HashMap<(ImageId, ImageFormat), Header> = HashMap::new();
    let mut written: HashMap<Key, Option<Written>> = HashMap::new();
    let lazy_loader = LazyRewritingLoader::new();
    let mut pages = Vec::new();
    for page in list.into_pages() {
        pages.push(page.map_items(|mut items| {
            for image in page_images(&mut items) {
                match &image.image.data {
                    ImageData::Lazy(handle) => {
                        let handle = handle.clone();
                        rewrite_lazy_image(
                            image,
                            handle,
                            rewriting,
                            (&mut lazy_headers, &lazy_loader),
                            warnings,
                        );
                    }
                    ImageData::Inline(data) => {
                        let data = Arc::clone(data);
                        rewrite_inline_image(
                            image,
                            &data,
                            rewriting,
                            (&mut files, &mut written),
                            warnings,
                        );
                    }
                }
            }
            items
        }));
    }
    DisplayList::new(pages)
}

/// Target-rewritten geometry derived from an image's header.
struct RewriteGeometry {
    part: Option<Part>,
    fractional: Option<FractionalBounds>,
    drawn: ImageItem,
    size: Option<Resampled>,
}

/// Computes target-rewritten crop (`part`, `fractional`), drawn geometry (`drawn`), and resampled
/// size (`size`) from an image's header alone.
fn rewrite_geometry(image: &ImageItem, header: Header, rewriting: Rewriting) -> RewriteGeometry {
    let own = header.pixels;
    let part = own
        .filter(|_| rewriting.crop.keeps_visible_part())
        .and_then(|own| visible_part(image, own));
    let drawn = part.map_or_else(|| image.clone(), |_| at_clip(image));
    let shown = part.map(|[left, top, right, bottom]| (right - left, bottom - top));
    let size = shown
        .or(own)
        .and_then(|pixels| (rewriting.resampling)(pixels, header.palette, &drawn));
    let fractional = own
        .filter(|_| part.is_some())
        .and_then(|own| fractional_crop(image, own, size, rewriting));
    RewriteGeometry {
        part,
        fractional,
        drawn,
        size,
    }
}

/// Exact fractional source crop rectangle `[left, top, right, bottom]` in source pixels when
/// `rewriting.crop` is [`PictureCrop::VisiblePartAtScale`], `image` carries a color effect, no
/// density resampling applies, and at least one crop edge is non-integer.
#[expect(
    clippy::cast_precision_loss,
    reason = "picture coordinates and pixel sizes stay far below 2^52"
)]
fn fractional_crop(
    image: &ImageItem,
    own: (usize, usize),
    size: Option<Resampled>,
    rewriting: Rewriting,
) -> Option<FractionalBounds> {
    if rewriting.crop != PictureCrop::VisiblePartAtScale
        || image.image.color == ImageColor::Original
        || size.is_some()
    {
        return None;
    }
    let (rect, clip) = rect_and_clip(image)?;
    let axis = |c0: i64, c1: i64, r0: i64, r1: i64, count: usize| -> Option<(f64, f64)> {
        let len = r1.checked_sub(r0)?;
        if len <= 0 {
            return None;
        }
        let scale = (count as f64) / (len as f64);
        let start = ((c0 - r0) as f64) * scale;
        let end = ((c1 - r0) as f64) * scale;
        let max = count as f64;
        (start >= 0.0 && end <= max && start < end).then_some((start, end))
    };
    let (left, right) = axis(clip[0], clip[2], rect[0], rect[2], own.0)?;
    let (top, bottom) = axis(clip[1], clip[3], rect[1], rect[3], own.1)?;
    let bounds = [left, top, right, bottom];
    let has_fraction = bounds.iter().any(|&v| (v - v.round()).abs() > 1e-6);
    has_fraction.then(|| FractionalBounds::from_f64(bounds))
}

/// Selects the lazy rewrite rule for `format` and `header`, or `None` when the image stays as is.
fn lazy_rewrite_kind(
    format: ImageFormat,
    header: Header,
    rewriting: Rewriting,
    (part, size): (Option<Part>, Option<Resampled>),
    has_color_effect: bool,
) -> Option<LazyRewriteKind> {
    if has_color_effect {
        return matches!(
            format,
            ImageFormat::Jpeg
                | ImageFormat::Png
                | ImageFormat::Bmp
                | ImageFormat::Gif
                | ImageFormat::Tiff
        )
        .then_some(())
        .filter(|()| part.is_some() || size.is_some())
        .map(|()| LazyRewriteKind::LosslessPng);
    }
    match (format, rewriting.quality, rewriting.jpeg_share) {
        (ImageFormat::Jpeg, Some(quality), _) => Some(LazyRewriteKind::Jpeg { quality }),
        (
            ImageFormat::Png | ImageFormat::Bmp | ImageFormat::Gif | ImageFormat::Tiff,
            Some(quality),
            Some(share),
        ) if header.png_rgb => Some(LazyRewriteKind::PngOrJpeg {
            quality,
            share,
            jpeg_sample: rewriting.jpeg_sample,
        }),
        (ImageFormat::Png | ImageFormat::Bmp | ImageFormat::Gif | ImageFormat::Tiff, _, _)
            if part.is_some()
                || size.is_some()
                || (rewriting.alpha_mix == AlphaMix::Weighted && header.png_clear) =>
        {
            Some(LazyRewriteKind::Png)
        }
        _ => None,
    }
}

/// Returns `true` when PNG header dimensions alone exceed the decoded-RGBA byte limit for
/// rewriting.
fn exceeds_png_rewrite_limit(own: Option<(usize, usize)>) -> bool {
    let Some((width, height)) = own else {
        return false;
    };
    let rgba_bytes = (width as u64)
        .saturating_mul(height as u64)
        .saturating_mul(4);
    rgba_bytes > MAX_DECODED_BYTES_TO_WRITE_AGAIN
}

/// The color effects of `image` that the writer applies to the file's own pixels before it
/// resamples the picture to `size`, as `rewriting` says ([`ColorEffectsOrder`]): the picture's
/// effects when the writer applies them first and resamples the picture, else
/// [`ImageColor::Original`], and the effects apply as the picture is drawn.
fn effects_before_resampling(
    image: &ImageItem,
    size: Option<Resampled>,
    rewriting: Rewriting,
) -> ImageColor {
    if rewriting.color_effects == ColorEffectsOrder::BeforeResampling && size.is_some() {
        image.image.color.clone()
    } else {
        ImageColor::Original
    }
}

/// Attaches a deferred [`LazyRewritingLoader`] handle to a lazy [`ImageItem`] using only its
/// header, without decoding or re-encoding pixels during `Document::open`.
fn rewrite_lazy_image(
    image: &mut ImageItem,
    handle: ImageRef,
    rewriting: Rewriting,
    (lazy_headers, lazy_loader): (
        &mut HashMap<(ImageId, ImageFormat), Header>,
        &Arc<LazyRewritingLoader>,
    ),
    warnings: &mut Warnings,
) {
    let format = image.image.format;
    let header = *lazy_headers
        .entry((handle.id(), format))
        .or_insert_with(|| Header::of_lazy(&handle, format));
    let has_color_effect = image.image.color != ImageColor::Original;
    let geom = rewrite_geometry(image, header, rewriting);
    let Some(kind) = lazy_rewrite_kind(
        format,
        header,
        rewriting,
        (geom.part, geom.size),
        has_color_effect,
    ) else {
        return;
    };
    let cannot_rewrite = match format {
        ImageFormat::Jpeg => !header.jpeg_rewritable,
        ImageFormat::Png | ImageFormat::Bmp | ImageFormat::Gif | ImageFormat::Tiff => {
            exceeds_png_rewrite_limit(header.pixels)
        }
        _ => false,
    };
    if cannot_rewrite {
        warnings.push(Warning::PictureNotWrittenAgain { format });
        return;
    }
    if geom.part.is_some() {
        *image = geom.drawn;
    }
    let inks = image.image.inks;
    let color = effects_before_resampling(image, geom.size, rewriting);
    let new_handle = lazy_loader.intern(
        (
            handle.id(),
            geom.part,
            geom.fractional,
            geom.size,
            inks,
            has_color_effect,
            color.clone(),
        ),
        LazyRewriteSpec {
            source: handle,
            format,
            part: geom.part,
            fractional: geom.fractional,
            size: geom.size,
            kind,
            crop: rewriting.crop,
            alpha_mix: rewriting.alpha_mix,
            inks,
            color: color.clone(),
        },
    );
    if color != ImageColor::Original {
        image.image.color = ImageColor::Original;
    }
    image.image.data = ImageData::Lazy(new_handle);
    if matches!(kind, LazyRewriteKind::LosslessPng | LazyRewriteKind::Png) {
        image.image.format = ImageFormat::Png;
    }
}

/// Eagerly rewrites an inline [`ImageItem`] (used for synthetic images and direct unit tests).
fn rewrite_inline_image(
    image: &mut ImageItem,
    data: &Arc<[u8]>,
    rewriting: Rewriting,
    (files, written): (&mut Files, &mut HashMap<Key, Option<Written>>),
    warnings: &mut Warnings,
) {
    let format = image.image.format;
    let file = files.number(data);
    let header = files.header(file, data, format);
    let has_color_effect = image.image.color != ImageColor::Original;
    let geom = rewrite_geometry(image, header, rewriting);
    let inks = image.image.inks;
    let color = effects_before_resampling(image, geom.size, rewriting);
    let key = (
        file,
        geom.part,
        geom.fractional,
        geom.size,
        inks,
        has_color_effect,
        color.clone(),
    );
    let again = if has_color_effect {
        if !matches!(
            format,
            ImageFormat::Jpeg
                | ImageFormat::Png
                | ImageFormat::Bmp
                | ImageFormat::Gif
                | ImageFormat::Tiff
        ) || (geom.part.is_none() && geom.size.is_none())
        {
            return;
        }
        written.entry(key).or_insert_with(|| {
            lossless_png_again(
                data,
                format,
                (geom.part, geom.fractional, geom.size),
                rewriting.alpha_mix,
                rewriting.crop,
                (inks, &color),
            )
            .map(|file| (file, ImageFormat::Png))
        })
    } else {
        match (format, rewriting.quality, rewriting.jpeg_share) {
            (ImageFormat::Jpeg, Some(quality), _) => written.entry(key).or_insert_with(|| {
                jpeg_again(data, (geom.part, geom.size), quality, rewriting.crop, inks)
                    .map(|file| (file, ImageFormat::Jpeg))
            }),
            (
                ImageFormat::Png | ImageFormat::Bmp | ImageFormat::Gif | ImageFormat::Tiff,
                Some(quality),
                Some(share),
            ) if header.png_rgb => written.entry(key).or_insert_with(|| {
                png_or_jpeg(
                    data,
                    format,
                    (geom.part, geom.size),
                    (quality, share),
                    rewriting,
                )
            }),
            (ImageFormat::Png | ImageFormat::Bmp | ImageFormat::Gif | ImageFormat::Tiff, _, _)
                if geom.part.is_some()
                    || geom.size.is_some()
                    || (rewriting.alpha_mix == AlphaMix::Weighted && header.png_clear) =>
            {
                written.entry(key).or_insert_with(|| {
                    lossless_png_again(
                        data,
                        format,
                        (geom.part, None, geom.size),
                        rewriting.alpha_mix,
                        rewriting.crop,
                        (InkConversion::default(), &ImageColor::Original),
                    )
                    .map(|file| (file, ImageFormat::Png))
                })
            }
            _ => return,
        }
    };
    let Some((rewritten, out_format)) = again else {
        warnings.push(Warning::PictureNotWrittenAgain { format });
        return;
    };
    let (rewritten, out_format) = (Arc::clone(rewritten), *out_format);
    if geom.part.is_some() {
        *image = geom.drawn;
    }
    if color != ImageColor::Original {
        image.image.color = ImageColor::Original;
    }
    image.image.data = ImageData::Inline(rewritten);
    image.image.format = out_format;
}

/// The pictures that the writer writes as the page's own among `items`: each picture item,
/// each picture in a page or table-cell clip group ([`GroupPlaces::Page`], [`GroupPlaces::Cell`]),
/// and each BMP bitmap inside a metafile group ([`GroupPlaces::Own`]).
fn page_images(items: &mut [Item]) -> Vec<&mut ImageItem> {
    let mut found = Vec::new();
    for item in items {
        match item {
            Item::Image(image) => found.push(image),
            Item::Group(group) => match group.places {
                GroupPlaces::Page | GroupPlaces::Cell => {
                    found.extend(page_images(&mut group.items));
                }
                GroupPlaces::Own => found.extend(own_bmp_images(&mut group.items)),
                GroupPlaces::Points | GroupPlaces::Stroked { .. } => {}
            },
            Item::Glyphs(_)
            | Item::Rect(_)
            | Item::Path(_)
            | Item::Gradient(_)
            | Item::Tiling(_) => {}
        }
    }
    found
}

/// Collects `ImageFormat::Bmp` items (WMF/EMF DIB bitmaps) nested inside [`GroupPlaces::Own`]
/// metafile groups.
fn own_bmp_images(items: &mut [Item]) -> Vec<&mut ImageItem> {
    let mut found = Vec::new();
    for item in items {
        match item {
            Item::Image(image) if image.image.format == ImageFormat::Bmp => found.push(image),
            Item::Group(group)
                if matches!(
                    group.places,
                    GroupPlaces::Own | GroupPlaces::Page | GroupPlaces::Cell
                ) =>
            {
                found.extend(own_bmp_images(&mut group.items));
            }
            Item::Image(_)
            | Item::Glyphs(_)
            | Item::Rect(_)
            | Item::Path(_)
            | Item::Gradient(_)
            | Item::Tiling(_)
            | Item::Group(_) => {}
        }
    }
    found
}

/// The pixels of a file of `own` pixels that the clip of `image` shows, or `None` without a
/// clip, or for a clip that shows no whole pixel: from the clip's left and top edges in the
/// file's pixels, each rounded to the nearest pixel, a half up, as many pixels as the clip's
/// width and height in the file's pixels, each rounded the same way. An edge of the clip
/// beyond the file, from a crop below zero, counts as the file's edge.
fn visible_part(image: &ImageItem, own: (usize, usize)) -> Option<Part> {
    let (rect, clip) = rect_and_clip(image)?;
    edges_of(rect, clip, own)
}

/// Returns the exact integer entries `[xx, xy, yx, yy]` in `-1..=1` when `turn` is an orthogonal
/// quarter-turn or axis-aligned flip, or `None` for any other angle/skew.
fn orthogonal_turn(turn: Turn) -> Option<[i128; 4]> {
    let scale = Turn::SCALE;
    let is_axis = turn.xx.abs() == scale && turn.xy == 0 && turn.yx == 0 && turn.yy.abs() == scale;
    let is_quarter =
        turn.xx == 0 && turn.xy.abs() == scale && turn.yx.abs() == scale && turn.yy == 0;
    (is_axis || is_quarter).then(|| {
        [
            i128::from(turn.xx / scale),
            i128::from(turn.xy / scale),
            i128::from(turn.yx / scale),
            i128::from(turn.yy / scale),
        ]
    })
}

/// The left, top, right and bottom edges in units of the unrotated rectangle of `image` and of
/// the part of its clip that lies on it, or `None` without a clip (or for a non-orthogonal turn).
fn rect_and_clip(image: &ImageItem) -> Option<([i64; 4], [i64; 4])> {
    let edges = |x: i64, y: i64, width: i64, height: i64| {
        Some([x, y, x.checked_add(width)?, y.checked_add(height)?])
    };
    let rect = edges(
        image.x.units(),
        image.y.units(),
        image.width.units(),
        image.height.units(),
    )?;
    let Some(turn) = image.turn else {
        let clip = image.shown()?;
        let clip = edges(
            clip.x.units(),
            clip.y.units(),
            clip.width.units(),
            clip.height.units(),
        )?;
        return Some((rect, clip));
    };
    let [a, b, c, d] = orthogonal_turn(turn)?;
    let clip = image.clip?;
    let [sx, sy, sw, sh] = [
        i128::from(image.x.units()),
        i128::from(image.y.units()),
        i128::from(image.width.units()),
        i128::from(image.height.units()),
    ];
    let cx2 = sx * 2 + sw;
    let cy2 = sy * 2 + sh;
    let dx2 = i128::from(clip.x.units()) * 2 + i128::from(clip.width.units()) - cx2;
    let dy2 = i128::from(clip.y.units()) * 2 + i128::from(clip.height.units()) - cy2;
    // Orthogonal inverse T^-1 = T^T = [[a, c], [b, d]].
    let unrot_center_x = cx2 + a * dx2 + c * dy2;
    let unrot_center_y = cy2 + b * dx2 + d * dy2;
    let (uw, uh) = if a == 0 {
        (
            i128::from(clip.height.units()),
            i128::from(clip.width.units()),
        )
    } else {
        (
            i128::from(clip.width.units()),
            i128::from(clip.height.units()),
        )
    };
    let u_left = div_round_i128(unrot_center_x - uw, 2);
    let u_top = div_round_i128(unrot_center_y - uh, 2);
    let cl = u_left.max(sx);
    let ct = u_top.max(sy);
    let cr = (u_left + uw).min(sx + sw);
    let cb = (u_top + uh).min(sy + sh);
    if cl >= cr || ct >= cb {
        return None;
    }
    Some((
        rect,
        [
            i64::try_from(cl).ok()?,
            i64::try_from(ct).ok()?,
            i64::try_from(cr).ok()?,
            i64::try_from(cb).ok()?,
        ],
    ))
}

/// The pixels of a file of `own` pixels drawn in `rect` that `clip` shows, both given as left,
/// top, right and bottom edges in units ([`visible_part`]), or `None` when the rounded part
/// starts before the file or ends after it.
fn edges_of(rect: [i64; 4], clip: [i64; 4], own: (usize, usize)) -> Option<Part> {
    // The pixels that the clip from `start` to `end` shows on a side of `count` pixels from
    // `from` to `to`: its start and its length in pixels, each rounded to the nearest pixel, a
    // half up.
    let side = |start: i64, end: i64, from: i64, to: i64, count: usize| {
        let [start, end, from, to] = [start, end, from, to].map(i128::from);
        let (count, length) = (i128::try_from(count).ok()?, to - from);
        (length > 0).then_some(())?;
        let pixels = |offset: i128| div_round_i128(offset * count, length);
        let first = pixels(start - from);
        let last = first + pixels(end - start);
        let inside = first >= 0 && first < last && last <= count;
        inside.then_some((usize::try_from(first).ok()?, usize::try_from(last).ok()?))
    };
    let [x0, y0, x1, y1] = rect;
    let (left, right) = side(clip[0], clip[2], x0, x1, own.0)?;
    let (top, bottom) = side(clip[1], clip[3], y0, y1, own.1)?;
    Some([left, top, right, bottom])
}

/// The item of `image` drawn at the part of its clip that lies on its rectangle, with no clip.
fn at_clip(image: &ImageItem) -> ImageItem {
    let mut drawn = image.clone();
    let Some((rect, clip)) = rect_and_clip(image) else {
        return drawn;
    };
    let Some(turn) = image.turn else {
        if let Some(shown) = image.shown() {
            (drawn.x, drawn.y, drawn.width, drawn.height) =
                (shown.x, shown.y, shown.width, shown.height);
            drawn.clip = None;
        }
        return drawn;
    };
    let Some([a, b, c, d]) = orthogonal_turn(turn) else {
        return drawn;
    };
    let cx2 = i128::from(rect[0]) + i128::from(rect[2]);
    let cy2 = i128::from(rect[1]) + i128::from(rect[3]);
    let offset_x = i128::from(clip[0]) + i128::from(clip[2]) - cx2;
    let offset_y = i128::from(clip[1]) + i128::from(clip[3]) - cy2;
    let px2 = cx2 + a * offset_x + b * offset_y;
    let py2 = cy2 + c * offset_x + d * offset_y;
    let nw = i128::from(clip[2]) - i128::from(clip[0]);
    let nh = i128::from(clip[3]) - i128::from(clip[1]);
    if let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
        i64::try_from(div_round_i128(px2 - nw, 2)),
        i64::try_from(div_round_i128(py2 - nh, 2)),
        i64::try_from(nw),
        i64::try_from(nh),
    ) {
        drawn.x = Length::from_units(x);
        drawn.y = Length::from_units(y);
        drawn.width = Length::from_units(w);
        drawn.height = Length::from_units(h);
        drawn.clip = None;
    }
    drawn
}

/// The samples of `part` of a picture of `own` pixels with `channels` interleaved samples each,
/// or `None` when the part does not lie inside it.
fn cut(samples: &[u8], own: (usize, usize), channels: usize, part: Part) -> Option<Vec<u8>> {
    let [left, top, right, bottom] = part;
    (right <= own.0 && bottom <= own.1 && left < right && top < bottom).then_some(())?;
    let row = own.0.checked_mul(channels)?;
    let mut out = Vec::with_capacity((right - left) * (bottom - top) * channels);
    for y in top..bottom {
        let start = y * row + left * channels;
        out.extend_from_slice(samples.get(start..start + (right - left) * channels)?);
    }
    Some(out)
}

/// A JPEG file written again at `quality`: its `part` resampled to `size` as `crop` says, each
/// when it is given ([`part_resampled`]). `None`, which keeps the file with a warning, when the
/// file does not decode, the part does not lie inside it, or the encoder cannot write the
/// result (a side of 0 or above 65,535 pixels).
fn jpeg_again(
    data: &[u8],
    (part, size): (Option<Part>, Option<Resampled>),
    quality: JpegQuality,
    crop: PictureCrop,
    inks: InkConversion,
) -> Option<Arc<[u8]>> {
    let (values, own, channels) = if jpeg_frame(data).map(|f| f.components) == Some(4) {
        let decoded = f_office_paint::decode_file_with_inks(
            data,
            ImageFormat::Jpeg,
            MAX_DECODED_BYTES_TO_WRITE_AGAIN,
            inks,
        )
        .ok()?;
        let rgb = decoded.to_rgb8();
        let own = (
            usize::try_from(rgb.width()).ok()?,
            usize::try_from(rgb.height()).ok()?,
        );
        (rgb.into_raw(), own, f_office_jpeg::Channels::Rgb)
    } else {
        let samples = f_office_jpeg::decode(data, MAX_DECODED_BYTES).ok()?;
        let channels = samples.channels();
        let own = (samples.width(), samples.height());
        (samples.into_data(), own, channels)
    };
    let (own, values) = part_resampled(
        (values, own, channels.count()),
        (part, size),
        (crop, AlphaMix::Plain),
    )?;
    let samples = f_office_jpeg::Samples::new(own, channels, values).ok()?;
    f_office_jpeg::encode(&samples, quality.get())
        .ok()
        .map(Into::into)
}

/// A file that the writer writes, with its format.
type Written = (Arc<[u8]>, ImageFormat);

/// The PNG color types that Word for Windows converts to RGB (and may re-encode as JPEG):
/// RGB (`2`), Grayscale + Alpha (`4`), and RGBA (`6`).
const RGB_TYPES: [u8; 3] = [2, 4, 6];

/// The level at which the writer's choice compresses a picture's color with Flate.
const FLATE_LEVEL: u32 = 6;

/// Compresses `color` (RGB bytes of `shown`) with Flate and JPEG at `quality`, returning the JPEG
/// bytes when `share` and `jpeg_sample` both accept it.
fn encode_jpeg_if_smaller(
    color: Vec<u8>,
    shown: (usize, usize),
    (quality, share): (JpegQuality, JpegShare),
    jpeg_sample: Option<JpegSample>,
) -> Option<Vec<u8>> {
    let flate = flate_size(&color)?;
    let second = match jpeg_sample {
        Some(sample) => sample.takes(sample_size(&color, shown)?, shown.1, (flate, color.len())),
        None => true,
    };
    let samples = f_office_jpeg::Samples::new(shown, f_office_jpeg::Channels::Rgb, color).ok()?;
    let jpeg = f_office_jpeg::encode(&samples, quality.get()).ok()?;
    (share.takes(jpeg.len(), flate) && second).then_some(jpeg)
}

/// Splits straight RGBA pixels into black-matte premultiplied RGB (`floor(c * a / 255)`) and
/// alpha bytes, matching Word for Windows's `/Matte [ 0 0 0 ]` PDF stream.
fn premultiply_on_black(rgba: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let pixels = rgba.len() / 4;
    let mut rgb = Vec::with_capacity(pixels * 3);
    let mut alpha = Vec::with_capacity(pixels);
    let mul = |channel: u8, a: u16| u8::try_from((u16::from(channel) * a) / 255).unwrap_or(0);
    for &[red, green, blue, a_byte] in rgba.as_chunks::<4>().0 {
        let a = u16::from(a_byte);
        rgb.push(mul(red, a));
        rgb.push(mul(green, a));
        rgb.push(mul(blue, a));
        alpha.push(a_byte);
    }
    (rgb, alpha)
}

/// Decodes `jpeg_bytes` (premultiplied RGB on black matte), un-premultiplies each channel against
/// `alpha` per PDF 1.7 §11.6.5.3 (`/Matte [0 0 0]`), and encodes the resulting RGBA PNG.
fn unpremultiply_jpeg_with_alpha(
    jpeg_bytes: &[u8],
    alpha: &[u8],
    shown: (usize, usize),
) -> Option<Arc<[u8]>> {
    let samples = f_office_jpeg::decode(jpeg_bytes, MAX_DECODED_BYTES).ok()?;
    if samples.channels() != f_office_jpeg::Channels::Rgb {
        return None;
    }
    let rgb = samples.into_data();
    let mut out = Vec::with_capacity(alpha.len() * 4);
    for (&[red, green, blue], &a) in rgb.as_chunks::<3>().0.iter().zip(alpha) {
        match a {
            0 => out.extend_from_slice(&[0, 0, 0, 0]),
            255 => out.extend_from_slice(&[red, green, blue, 255]),
            _ => {
                let a16 = u16::from(a);
                let un = |c: u8| {
                    u8::try_from(((u16::from(c) * 255 + a16 / 2) / a16).min(255)).unwrap_or(255)
                };
                out.extend_from_slice(&[un(red), un(green), un(blue), a]);
            }
        }
    }
    encode_png(&out, shown, image::ExtendedColorType::Rgba8)
}

/// Rewrites a picture whose decoded pixels include an alpha channel: opaque visible regions
/// become JPEG when smaller than `share`, and transparent visible regions round-trip through
/// black-premultiplied JPEG + `/Matte [0 0 0]` un-premultiplication when smaller than `share`.
fn png_or_jpeg_with_alpha(
    rgba: Vec<u8>,
    own: (usize, usize),
    (part, size): (Option<Part>, Option<Resampled>),
    (quality, share): (JpegQuality, JpegShare),
    rewriting: Rewriting,
) -> Option<Written> {
    let (shown, rgba) = part_resampled(
        (rgba, own, 4),
        (part, size),
        (rewriting.crop, rewriting.alpha_mix),
    )?;
    if rgba.as_chunks::<4>().0.iter().any(|&[_, _, _, a]| a < 255) {
        let (premul_rgb, alpha) = premultiply_on_black(&rgba);
        if let Some(jpeg) =
            encode_jpeg_if_smaller(premul_rgb, shown, (quality, share), rewriting.jpeg_sample)
        {
            let png = unpremultiply_jpeg_with_alpha(&jpeg, &alpha, shown)?;
            return Some((png, ImageFormat::Png));
        }
        if rewriting.alpha_mix == AlphaMix::Weighted {
            let quantized = matte_black_quantize(rgba);
            let png = encode_png(&quantized, shown, image::ExtendedColorType::Rgba8)?;
            return Some((png, ImageFormat::Png));
        }
        return None;
    }
    let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
    for &[red, green, blue, _] in rgba.as_chunks::<4>().0 {
        rgb.extend_from_slice(&[red, green, blue]);
    }
    let jpeg = encode_jpeg_if_smaller(rgb, shown, (quality, share), rewriting.jpeg_sample)?;
    Some((jpeg.into(), ImageFormat::Jpeg))
}

/// Encodes raw pixel bytes as a PNG image.
fn encode_png(
    pixels: &[u8],
    (width, height): (usize, usize),
    color: image::ExtendedColorType,
) -> Option<Arc<[u8]>> {
    let mut file = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut file),
        pixels,
        u32::try_from(width).ok()?,
        u32::try_from(height).ok()?,
        color,
    )
    .ok()?;
    Some(file.into())
}

/// The file of a picture of `data` in `format`, as the writer writes it when it writes pictures
/// whose RGB channel (premultiplied on black when transparent, matching PDF `/Matte [0 0 0]`)
/// compresses as JPEG below `share` of its Flate stream and passes `jpeg_sample`. Transparent
/// pictures that pass are round-tripped through black-premultiplied JPEG and un-premultiplied
/// back into RGBA PNG so both raster and PDF outputs reproduce Word's `/DCTDecode` + `/SMask`
/// appearance identically. Every other picture stays lossless via [`lossless_png_again`] when
/// cropped/resampled, or keeps its original bytes otherwise.
fn png_or_jpeg(
    data: &Arc<[u8]>,
    format: ImageFormat,
    (part, size): (Option<Part>, Option<Resampled>),
    (quality, share): (JpegQuality, JpegShare),
    rewriting: Rewriting,
) -> Option<Written> {
    let lossless = || {
        if part.is_none() && size.is_none() {
            return Some((Arc::clone(data), format));
        }
        lossless_png_again(
            data,
            format,
            (part, None, size),
            rewriting.alpha_mix,
            rewriting.crop,
            (InkConversion::default(), &ImageColor::Original),
        )
        .map(|file| (file, ImageFormat::Png))
    };
    let Ok(picture) = f_office_paint::decode_file(data, format, MAX_DECODED_BYTES_TO_WRITE_AGAIN)
    else {
        return lossless();
    };
    let (Ok(width), Ok(height)) = (
        usize::try_from(picture.width()),
        usize::try_from(picture.height()),
    ) else {
        return lossless();
    };
    if picture.color().has_alpha() {
        return png_or_jpeg_with_alpha(
            picture.to_rgba8().into_raw(),
            (width, height),
            (part, size),
            (quality, share),
            rewriting,
        )
        .or_else(lossless);
    }
    let pixels = picture.to_rgb8().into_raw();
    let (shown, color) = part_resampled(
        (pixels, (width, height), 3),
        (part, size),
        (rewriting.crop, AlphaMix::Plain),
    )?;
    encode_jpeg_if_smaller(color, shown, (quality, share), rewriting.jpeg_sample)
        .map(|jpeg| (jpeg.into(), ImageFormat::Jpeg))
        .or_else(lossless)
}

/// The size of `bytes` compressed with Flate at [`FLATE_LEVEL`], as a zlib stream.
fn flate_size(bytes: &[u8]) -> Option<usize> {
    let mut flate =
        flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(FLATE_LEVEL));
    std::io::Write::write_all(&mut flate, bytes).ok()?;
    flate.finish().ok().map(|stream| stream.len())
}

/// The size under Flate of the sample of the RGB `color` of a picture of `(width, height)`
/// pixels: the sum of the sizes of its strips ([`JpegSample::strips`]), each compressed on its
/// own ([`flate_size`]), so that the rows that two strips share count in each. `None` when the
/// color holds fewer rows.
fn sample_size(color: &[u8], (width, height): (usize, usize)) -> Option<usize> {
    let row = width.checked_mul(3)?;
    JpegSample::strips(height).try_fold(0_usize, |sum, rows| {
        let strip = color.get(rows.start.checked_mul(row)?..rows.end.checked_mul(row)?)?;
        sum.checked_add(flate_size(strip)?)
    })
}

/// A PNG file of its `part` resampled to `size` as `crop` says, each when it is given
/// ([`part_resampled`]), with its color and its alpha, if it has one, as 8-bit samples, the
/// colors of a picture with an alpha mixed as `alpha_mix` says when it is resampled
/// ([`AlphaMix`]). `None`, which keeps the file with a warning, when the file does not decode
/// with the picture decode's first step ([`f_office_paint::decode_file`]) within the writer's
/// own limit ([`MAX_DECODED_BYTES_TO_WRITE_AGAIN`], larger than the outputs' because the writer
/// writes a smaller file), or the part does not lie inside it.
#[cfg(test)]
fn png_again(
    data: &[u8],
    (part, size): (Option<Part>, Option<Resampled>),
    alpha_mix: AlphaMix,
    crop: PictureCrop,
) -> Option<Arc<[u8]>> {
    lossless_png_again(
        data,
        ImageFormat::Png,
        (part, None, size),
        alpha_mix,
        crop,
        (InkConversion::default(), &ImageColor::Original),
    )
}

/// Decodes a JPEG or PNG `data` within [`MAX_DECODED_BYTES_TO_WRITE_AGAIN`] with the conversion
/// of `inks`, applies the color effects of `effects` to the file's own pixels, applies either
/// fractional sub-pixel cropping (`fractional`) or [`part_resampled`], and writes lossless PNG.
fn lossless_png_again(
    data: &[u8],
    format: ImageFormat,
    (part, fractional, size): (Option<Part>, Option<FractionalBounds>, Option<Resampled>),
    alpha_mix: AlphaMix,
    crop: PictureCrop,
    (inks, effects): (InkConversion, &ImageColor),
) -> Option<Arc<[u8]>> {
    let picture =
        f_office_paint::decode_file_with_inks(data, format, MAX_DECODED_BYTES_TO_WRITE_AGAIN, inks)
            .ok()?;
    let own = (
        usize::try_from(picture.width()).ok()?,
        usize::try_from(picture.height()).ok()?,
    );
    let (pixels, channels, color) = own_samples(picture, effects);
    let (out_size, small) = if let (Some(part), Some(bounds)) = (part, fractional) {
        let out_size = (
            part[2].saturating_sub(part[0]),
            part[3].saturating_sub(part[1]),
        );
        let sampled = |samples: &[u8]| {
            resample::resample_fractional_crop(samples, own, channels, bounds.as_f64(), out_size)
        };
        (out_size, mixed(pixels, channels, alpha_mix, sampled))
    } else {
        part_resampled((pixels, own, channels), (part, size), (crop, alpha_mix))?
    };
    if channels == 4 && alpha_mix == AlphaMix::Weighted {
        if small.as_chunks::<4>().0.iter().any(|&[_, _, _, a]| a < 255) {
            let quantized = matte_black_quantize(small);
            return encode_png(&quantized, out_size, color);
        }
        if part.is_none() && size.is_none() && format == ImageFormat::Png {
            return Some(Arc::from(data));
        }
    }
    encode_png(&small, out_size, color)
}

/// The interleaved samples of a decoded `picture`, with the color effects of `effects` applied,
/// their count of channels and their color type: RGBA when the picture or its effects have an
/// alpha, else RGB.
fn own_samples(
    picture: image::DynamicImage,
    effects: &ImageColor,
) -> (Vec<u8>, usize, image::ExtendedColorType) {
    let rgba = |samples: Vec<u8>| (samples, 4, image::ExtendedColorType::Rgba8);
    if *effects == ImageColor::Original {
        if picture.color().has_alpha() {
            return rgba(picture.into_rgba8().into_raw());
        }
        return (
            picture.into_rgb8().into_raw(),
            3,
            image::ExtendedColorType::Rgb8,
        );
    }
    let alpha = picture.color().has_alpha();
    let mut samples = picture.into_rgba8().into_raw();
    effects.apply(&mut samples);
    if alpha
        || samples
            .as_chunks::<4>()
            .0
            .iter()
            .any(|&[_, _, _, a]| a < 255)
    {
        return rgba(samples);
    }
    let rgb = samples
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[red, green, blue, _]| [red, green, blue])
        .collect();
    (rgb, 3, image::ExtendedColorType::Rgb8)
}

/// The pixel size and the samples of `part` of a picture of `own` pixels with `channels`
/// interleaved samples each, resampled to the size of `wanted` as its resampler says, the colors
/// of RGBA samples mixed as `alpha_mix` says. The part is cut first and resampled as a picture
/// of its own, unless `crop` resamples a part at its scale
/// ([`PictureCrop::VisiblePartAtScale`]) and the part takes the mean of the area: then it comes
/// from the whole picture ([`resample::resample_part_at_scale`]). With no part, the whole
/// picture; with no size, or the part's own, the part as it is. `None` when the part does not
/// lie inside the picture.
fn part_resampled(
    (pixels, own, channels): (Vec<u8>, (usize, usize), usize),
    (part, wanted): (Option<Part>, Option<Resampled>),
    (crop, alpha_mix): (PictureCrop, AlphaMix),
) -> Option<((usize, usize), Vec<u8>)> {
    let Some(part) = part else {
        return Some(resampled_mix((pixels, own, channels), wanted, alpha_mix));
    };
    let [left, top, right, bottom] = part;
    let shown = (right.saturating_sub(left), bottom.saturating_sub(top));
    if let Some((size, Resampler::Filter(limit))) = wanted
        && crop == PictureCrop::VisiblePartAtScale
        && size != shown
        && !limit.takes_linear(shown)
    {
        (right <= own.0 && bottom <= own.1 && left < right && top < bottom).then_some(())?;
        let at_scale =
            |samples: &[u8]| resample::resample_part_at_scale(samples, own, channels, part, size);
        return Some((size, mixed(pixels, channels, alpha_mix, at_scale)));
    }
    let pixels = cut(&pixels, own, channels, part)?;
    Some(resampled_mix((pixels, shown, channels), wanted, alpha_mix))
}

/// The pixel size and the `pixels` of a picture of `own` pixels with `channels` interleaved
/// samples each, resampled to the size of `wanted` as its resampler says, the colors of RGBA
/// samples mixed as `alpha_mix` says; with no size, or its own, the picture as it is.
fn resampled_mix(
    (pixels, own, channels): (Vec<u8>, (usize, usize), usize),
    wanted: Option<Resampled>,
    alpha_mix: AlphaMix,
) -> ((usize, usize), Vec<u8>) {
    let Some((size, resampler)) = wanted.filter(|(size, _)| *size != own) else {
        return (own, pixels);
    };
    let by_filter = |samples: &[u8]| resample::resample_by(resampler, samples, own, channels, size);
    (size, mixed(pixels, channels, alpha_mix, by_filter))
}

/// The samples that `resample` makes of `pixels` of `channels` interleaved samples each: of
/// RGBA samples whose colors `alpha_mix` weights, from the premultiplied samples, each new color
/// unpremultiplied back to 8-bit straight ARGB via a 16-bit fixed-point reciprocal; else
/// from the samples as they are.
fn mixed(
    pixels: Vec<u8>,
    channels: usize,
    alpha_mix: AlphaMix,
    resample: impl Fn(&[u8]) -> Vec<u8>,
) -> Vec<u8> {
    if channels == 4 && alpha_mix == AlphaMix::Weighted {
        unpremultiply_fixed_point(resample(&premultiplied(pixels)))
    } else {
        resample(&pixels)
    }
}

/// Converts resampled premultiplied RGBA samples back to straight 8-bit ARGB via a 16-bit
/// fixed-point reciprocal `((cp * ((255 << 16) / a)) >> 16).min(255)` (0 when `a == 0`).
fn unpremultiply_fixed_point(mut samples: Vec<u8>) -> Vec<u8> {
    for [red, green, blue, alpha] in samples.as_chunks_mut::<4>().0 {
        let a = u32::from(*alpha);
        if a == 0 {
            *red = 0;
            *green = 0;
            *blue = 0;
        } else if a < 255 {
            let inv = (255 << 16) / a;
            for color in [red, green, blue] {
                let straight = (u32::from(*color) * inv) >> 16;
                *color = u8::try_from(straight.min(255)).unwrap_or(u8::MAX);
            }
        }
    }
    samples
}

/// Applies Word for Windows's PDF `/Matte [ 0 0 0 ]` black-matte premultiplication (`floor(c * a
/// / 255)`) and recovers the corresponding straight RGB via [`divided_by_alpha`].
fn matte_black_quantize(mut samples: Vec<u8>) -> Vec<u8> {
    for [red, green, blue, alpha] in samples.as_chunks_mut::<4>().0 {
        let a = u32::from(*alpha);
        if a < 255 {
            for color in [red, green, blue] {
                *color = u8::try_from((u32::from(*color) * a) / 255).unwrap_or(0);
            }
        }
    }
    divided_by_alpha(samples)
}

/// RGBA samples with each color multiplied by its alpha over 255, rounded to the nearest
/// level, a half to even ([`AlphaMix::Weighted`]).
fn premultiplied(mut samples: Vec<u8>) -> Vec<u8> {
    for [red, green, blue, alpha] in samples.as_chunks_mut::<4>().0 {
        let alpha = u32::from(*alpha);
        for color in [red, green, blue] {
            *color = weighted_level(u32::from(*color) * alpha);
        }
    }
    samples
}

/// `product` over 255, rounded to the nearest whole level, a half to even.
fn weighted_level(product: u32) -> u8 {
    let (whole, rest) = (product / 255, product % 255);
    // A rest of 127.5 cannot occur, as 255 is odd, so the nearest level is plain.
    let level = if rest * 2 > 255 { whole + 1 } else { whole };
    u8::try_from(level).unwrap_or(u8::MAX)
}

/// Premultiplied RGBA samples with each color divided by its alpha again, as a reader of a
/// soft mask marked with a black matte does: the color times 255 over the alpha, rounded to the
/// nearest level and at most 255, and 0 where the alpha is 0.
fn divided_by_alpha(mut samples: Vec<u8>) -> Vec<u8> {
    for [red, green, blue, alpha] in samples.as_chunks_mut::<4>().0 {
        let alpha = u32::from(*alpha);
        for color in [red, green, blue] {
            *color = if alpha == 0 {
                0
            } else {
                let value = (u32::from(*color) * 255 * 2 + alpha) / (alpha * 2);
                u8::try_from(value.min(255)).unwrap_or(u8::MAX)
            };
        }
    }
    samples
}

#[cfg(test)]
mod tests;
