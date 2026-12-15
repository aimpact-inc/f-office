//! Lazy OPC-backed [`ImageLoader`] with a bounded LRU cache of encoded image bytes.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use f_office_opc::Package;
use f_office_paint::{
    DEFAULT_IMAGE_BYTES_CACHE, ImageFormat, ImageId, ImageLoader, ImageRef, LruBytesCache,
    next_store_id,
};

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
    /// Creates a new lazy loader sharing the indexed archive of `package`.
    pub(crate) fn new(package: &Package) -> Arc<Self> {
        Arc::new(Self {
            store_id: next_store_id(),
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
