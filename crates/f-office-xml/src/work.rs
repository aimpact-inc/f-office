//! The work counters of XML (**Work counter**): the bytes that the parser read and the writer
//! wrote, and the nodes of a part's current version that a reader looked at, on the current
//! thread. They count only in a build with the feature `work-counters`, which the tests that
//! bound the work of an edit turn on; in every other build each count is a no-op.

/// The work of XML on the current thread since it started.
#[cfg(feature = "work-counters")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct XmlWork {
    /// The bytes of XML that the parser read: those of whole parts, of the body that a scan
    /// read, and of fragments.
    pub bytes_parsed: u64,
    /// The bytes that the writer of a part's current version wrote or copied.
    pub bytes_written: u64,
    /// The nodes of a part's current version that a reader looked at, each time it looked.
    pub nodes_visited: u64,
}

#[cfg(feature = "work-counters")]
thread_local! {
    static XML_WORK: std::cell::Cell<XmlWork> = const {
        std::cell::Cell::new(XmlWork {
            bytes_parsed: 0,
            bytes_written: 0,
            nodes_visited: 0,
        })
    };
}

/// The work of XML on the current thread so far.
#[cfg(feature = "work-counters")]
#[must_use]
pub fn xml_work() -> XmlWork {
    XML_WORK.with(std::cell::Cell::get)
}

/// Adds `amount` to the counter that `counter` picks.
#[cfg(feature = "work-counters")]
fn add_to_xml_work(amount: usize, counter: fn(&mut XmlWork) -> &mut u64) {
    XML_WORK.with(|cell| {
        let mut work = cell.get();
        let total = counter(&mut work);
        *total = total.saturating_add(u64::try_from(amount).unwrap_or(u64::MAX));
        cell.set(work);
    });
}

/// Counts `bytes` bytes that the parser read.
#[inline]
pub(crate) fn parsed(bytes: usize) {
    #[cfg(feature = "work-counters")]
    add_to_xml_work(bytes, |work| &mut work.bytes_parsed);
    #[cfg(not(feature = "work-counters"))]
    let _ = bytes;
}

/// Counts `bytes` bytes that the writer wrote or copied.
#[inline]
pub(crate) fn written(bytes: usize) {
    #[cfg(feature = "work-counters")]
    add_to_xml_work(bytes, |work| &mut work.bytes_written);
    #[cfg(not(feature = "work-counters"))]
    let _ = bytes;
}

/// Counts one look at a node of a part's current version.
#[inline]
pub(crate) fn visited() {
    #[cfg(feature = "work-counters")]
    add_to_xml_work(1, |work| &mut work.nodes_visited);
}
