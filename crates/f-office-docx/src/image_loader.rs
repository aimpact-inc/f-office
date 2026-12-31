//! Lazy OPC-backed [`ImageLoader`] with a bounded LRU cache of encoded image bytes.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use f_office_opc::Package;
use f_office_paint::{
    DEFAULT_IMAGE_BYTES_CACHE, ImageFormat, ImageId, ImageLoader, ImageRef, LruBytesCache,
};

/// High bit set on content-derived [`PackageImageLoader`] store IDs so they never collide with
/// sequential IDs returned by [`f_office_paint::next_store_id`].
const CONTENT_STORE_ID_BIT: u64 = 1_u64 << 63;

/// Computes a deterministic 64-bit store identifier from the non-XML/rels parts of `package`
/// using only central-directory metadata (name, size, CRC-32), without inflating any part bytes.
fn package_store_id(package: &Package) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    let feed = |mut h: u64, bytes: &[u8]| {
        for &byte in bytes {
            h ^= u64::from(byte);
            h = h.wrapping_mul(FNV_PRIME);
        }
        h
    };
    let mut h = FNV_OFFSET;
    for name in package.part_names() {
        let lower = name.to_ascii_lowercase();
        if matches!(lower.rsplit_once('.'), Some((_, "xml" | "rels"))) {
            continue;
        }
        h = feed(h, lower.as_bytes());
        h = feed(h, &[0xff]);
        h = feed(h, &package.part_size(name).unwrap_or(0).to_le_bytes());
        h = feed(h, &package.part_crc32(name).unwrap_or(0).to_le_bytes());
    }
    // SplitMix64 finalizer for strong bit dispersion across the 63 hash bits.
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    CONTENT_STORE_ID_BIT | h
}

/// Loads encoded image parts lazily from an OPC [`Package`] on demand, retaining at most a
/// bounded LRU working set of raw bytes in memory.
pub(crate) struct PackageImageLoader {
    store_id: u64,
    package: Package,
    parts: Mutex<PartTable>,
    cache: LruBytesCache,
}

#[derive(Clone, Default)]
struct PartTable {
    names: Vec<(String, ImageFormat)>,
    by_name: HashMap<String, u32>,
}

impl fmt::Debug for PackageImageLoader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PackageImageLoader")
            .field("store_id", &self.store_id)
            .field("cached_bytes", &self.cache.total_bytes())
            .finish_non_exhaustive()
    }
}

impl PackageImageLoader {
    /// Creates a new lazy loader sharing the indexed archive of `package`, with a deterministic
    /// store identifier derived from the package's media/binary part metadata.
    pub(crate) fn new(package: &Package) -> Arc<Self> {
        Arc::new(Self {
            store_id: package_store_id(package),
            package: package.clone(),
            parts: Mutex::new(PartTable::default()),
            cache: LruBytesCache::new(DEFAULT_IMAGE_BYTES_CACHE),
        })
    }

    /// A loader of the pictures of `package`, a later version of this loader's package in which
    /// no picture that this loader interned changed: it keeps this loader's store and the place of
    /// each picture, so that the pictures of both stay equal.
    pub(crate) fn with_package(self: &Arc<Self>, package: &Package) -> Arc<Self> {
        let Some(table) = self.parts.lock().ok().map(|table| table.clone()) else {
            return Self::new(package);
        };
        Arc::new(Self {
            store_id: self.store_id,
            package: package.clone(),
            parts: Mutex::new(table),
            cache: LruBytesCache::new(DEFAULT_IMAGE_BYTES_CACHE),
        })
    }

    /// Whether the loader interned the part `name`.
    pub(crate) fn holds(&self, name: &str) -> bool {
        self.parts
            .lock()
            .map_or(true, |table| table.by_name.contains_key(name))
    }

    /// Interns an image part target and returns a lightweight [`ImageRef`] without inflating its
    /// bytes. Repeated references to the same OPC part share one stable [`ImageId`].
    pub(crate) fn intern(
        self: &Arc<Self>,
        target: &str,
        format: ImageFormat,
        byte_len: u64,
    ) -> ImageRef {
        let index = {
            let Ok(mut table) = self.parts.lock() else {
                return ImageRef::new(
                    ImageId::new(self.store_id, 0),
                    byte_len,
                    Arc::clone(self) as Arc<dyn ImageLoader>,
                );
            };
            if let Some(&existing) = table.by_name.get(target) {
                existing
            } else {
                let next = u32::try_from(table.names.len()).unwrap_or(u32::MAX);
                table.names.push((target.to_owned(), format));
                table.by_name.insert(target.to_owned(), next);
                next
            }
        };
        ImageRef::new(
            ImageId::new(self.store_id, index),
            byte_len,
            Arc::clone(self) as Arc<dyn ImageLoader>,
        )
    }

    fn part_entry(&self, index: u32) -> Option<(String, ImageFormat)> {
        let table = self.parts.lock().ok()?;
        let idx = usize::try_from(index).ok()?;
        table.names.get(idx).cloned()
    }
}

impl ImageLoader for PackageImageLoader {
    fn load(&self, index: u32) -> Option<Arc<[u8]>> {
        if let Some((bytes, _)) = self.cache.get(index) {
            return Some(bytes);
        }
        let (target, format) = self.part_entry(index)?;
        let raw = self.package.read_part(&target).ok().flatten()?;
        let bytes: Arc<[u8]> = Arc::from(raw);
        self.cache.insert(index, Arc::clone(&bytes), format);
        Some(bytes)
    }

    fn load_prefix(&self, index: u32, max_bytes: usize) -> Option<Arc<[u8]>> {
        if let Some((bytes, _)) = self.cache.get(index) {
            return Some(bytes);
        }
        let (target, _) = self.part_entry(index)?;
        let prefix = self
            .package
            .read_part_prefix(&target, max_bytes)
            .ok()
            .flatten()?;
        Some(Arc::from(prefix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use f_office_opc::Limits;

    fn ole_package(png_a: &[u8], png_b: &[u8], label: &str) -> Vec<u8> {
        let body = format!(
            concat!(
                r#"<w:p><w:r><w:t>{label}</w:t></w:r></w:p>"#,
                r#"<w:p><w:r><w:object w:dxaOrig="1440" w:dyaOrig="720">"#,
                r#"<v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:72pt;height:36pt">"#,
                r#"<v:imagedata r:id="rId1"/></v:shape>"#,
                r#"<o:OLEObject xmlns:o="urn:schemas-microsoft-com:office:office" Type="Embed" ProgID="Excel.Sheet.12" r:id="rId2"/>"#,
                r#"</w:object></w:r></w:p>"#,
                r#"<w:p><w:r><w:object w:dxaOrig="1440" w:dyaOrig="720">"#,
                r#"<v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:72pt;height:36pt">"#,
                r#"<v:imagedata r:id="rId3"/></v:shape>"#,
                r#"<o:OLEObject xmlns:o="urn:schemas-microsoft-com:office:office" Type="Embed" ProgID="Excel.Sheet.12" r:id="rId4"/>"#,
                r#"</w:object></w:r></w:p>"#,
            ),
            label = label
        );
        testing::docx(&body)
            .relationship(testing::DOCUMENT, "rId1", "image", "media/image1.png")
            .relationship(
                testing::DOCUMENT,
                "rId2",
                "package",
                "embeddings/book1.xlsx",
            )
            .relationship(testing::DOCUMENT, "rId3", "image", "media/image2.png")
            .relationship(
                testing::DOCUMENT,
                "rId4",
                "package",
                "embeddings/book2.xlsx",
            )
            .part("word/media/image1.png", png_a.to_vec())
            .part("word/media/image2.png", png_b.to_vec())
            .part("word/embeddings/book1.xlsx", b"xlsx-bytes".to_vec())
            .part("word/embeddings/book2.xlsx", b"xlsx-bytes".to_vec())
            .zip()
            .expect("pack fixture")
    }

    #[test]
    fn store_id_is_deterministic_across_opens_and_sensitive_to_media_bytes() {
        let png_a = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4];
        let png_b = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 5];
        let bytes = ole_package(&png_a, &png_a, "first");
        let pkg1 = Package::open(&bytes, &Limits::default()).expect("open 1");
        let pkg2 = Package::open(&bytes, &Limits::default()).expect("open 2");
        let loader1 = PackageImageLoader::new(&pkg1);
        let loader2 = PackageImageLoader::new(&pkg2);
        assert_eq!(loader1.store_id, loader2.store_id);
        assert_ne!(loader1.store_id & CONTENT_STORE_ID_BIT, 0);

        let r1 = loader1.intern("word/media/image1.png", ImageFormat::Png, 12);
        let r2 = loader2.intern("word/media/image1.png", ImageFormat::Png, 12);
        assert_eq!(r1, r2);
        assert_eq!(
            loader1
                .intern("word/media/image2.png", ImageFormat::Png, 12)
                .id()
                .index(),
            1
        );

        let relabeled = ole_package(&png_a, &png_a, "second");
        let pkg_relabeled = Package::open(&relabeled, &Limits::default()).expect("open relabeled");
        assert_eq!(
            PackageImageLoader::new(&pkg_relabeled).store_id,
            loader1.store_id
        );

        let changed_media = ole_package(&png_b, &png_a, "first");
        let pkg_changed = Package::open(&changed_media, &Limits::default()).expect("open changed");
        let loader_changed = PackageImageLoader::new(&pkg_changed);
        assert_ne!(loader_changed.store_id, loader1.store_id);
        assert_ne!(
            loader_changed.intern("word/media/image1.png", ImageFormat::Png, 12),
            r1
        );
    }
}
