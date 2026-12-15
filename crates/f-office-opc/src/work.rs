//! The work counters of packages (**Work counter**): the packages opened and the bytes of the
//! packages written on the current thread. They count only in a build with the feature
//! `work-counters`, which the tests that bound the work of an edit turn on; in every other build
//! each count is a no-op.

/// The work of packages on the current thread since it started.
#[cfg(feature = "work-counters")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PackageWork {
    /// The packages that were opened, from bytes, a file or another source.
    pub opens: u64,
    /// The bytes of the packages that the writer wrote.
    pub bytes_written: u64,
}

#[cfg(feature = "work-counters")]
thread_local! {
    static PACKAGE_WORK: std::cell::Cell<PackageWork> = const {
        std::cell::Cell::new(PackageWork {
            opens: 0,
            bytes_written: 0,
        })
    };
}

/// The work of packages on the current thread so far.
#[cfg(feature = "work-counters")]
#[must_use]
pub fn package_work() -> PackageWork {
    PACKAGE_WORK.with(std::cell::Cell::get)
}

/// Counts one package opened.
#[inline]
pub(crate) fn opened() {
    #[cfg(feature = "work-counters")]
    PACKAGE_WORK.with(|cell| {
        let mut work = cell.get();
        work.opens = work.opens.saturating_add(1);
        cell.set(work);
    });
}

/// Counts a written package of `bytes` bytes.
#[inline]
pub(crate) fn written(bytes: usize) {
    #[cfg(feature = "work-counters")]
    PACKAGE_WORK.with(|cell| {
        let mut work = cell.get();
        work.bytes_written = work
            .bytes_written
            .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        cell.set(work);
    });
    #[cfg(not(feature = "work-counters"))]
    let _ = bytes;
}
