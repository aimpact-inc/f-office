//! The kinds of parts that edits add as a whole, each with its content type and the end of its
//! relationship type: an XML part by its root element, a binary part by its first bytes
//! (ECMA-376 Part 1, 11 and 15.2; the image formats by their signatures).

use f_office_paint::ImageFormat;
use f_office_xml::Document;

use crate::ns::{A, W};

/// A kind of part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Kind {
    /// The content type.
    pub(crate) content_type: &'static str,
    /// The relationship type after the base of the package's types, such as `header`.
    pub(crate) relationship: &'static str,
    /// Whether a binary part, whose content type a default for its extension may give.
    pub(crate) binary: bool,
}

/// The kind of an XML part.
const fn xml(content_type: &'static str, relationship: &'static str) -> Kind {
    Kind {
        content_type,
        relationship,
        binary: false,
    }
}

/// A header part.
pub(crate) const HEADER: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
    "header",
);

/// A footer part.
pub(crate) const FOOTER: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml",
    "footer",
);

/// A footnotes part.
pub(crate) const FOOTNOTES: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml",
    "footnotes",
);

/// An endnotes part.
pub(crate) const ENDNOTES: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml",
    "endnotes",
);

/// A comments part.
pub(crate) const COMMENTS: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml",
    "comments",
);

/// A numbering definitions part.
pub(crate) const NUMBERING: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml",
    "numbering",
);

/// A style definitions part.
pub(crate) const STYLES: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
    "styles",
);

/// A document settings part.
pub(crate) const SETTINGS: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
    "settings",
);

/// A font table part.
pub(crate) const FONT_TABLE: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml",
    "fontTable",
);

/// A web settings part.
pub(crate) const WEB_SETTINGS: Kind = xml(
    "application/vnd.openxmlformats-officedocument.wordprocessingml.webSettings+xml",
    "webSettings",
);

/// A theme part.
pub(crate) const THEME: Kind = xml(
    "application/vnd.openxmlformats-officedocument.theme+xml",
    "theme",
);

/// Each XML kind with the namespace and the local name of its root element.
const XML_KINDS: [(&str, &str, Kind); 11] = [
    (W, "hdr", HEADER),
    (W, "ftr", FOOTER),
    (W, "footnotes", FOOTNOTES),
    (W, "endnotes", ENDNOTES),
    (W, "comments", COMMENTS),
    (W, "numbering", NUMBERING),
    (W, "styles", STYLES),
    (W, "settings", SETTINGS),
    (W, "fonts", FONT_TABLE),
    (W, "webSettings", WEB_SETTINGS),
    (A, "theme", THEME),
];

/// The kind of the XML part `doc`, by its root element, if F-Office knows it.
pub(crate) fn of_xml(doc: &Document) -> Option<Kind> {
    let root = doc.root().ok()?;
    XML_KINDS
        .iter()
        .find(|(namespace, local, _)| doc.is(root, namespace, local))
        .map(|(_, _, kind)| *kind)
}

/// The kind of the binary part `data`, by its first bytes, if F-Office knows it: a picture.
pub(crate) fn of_file(data: &[u8]) -> Option<Kind> {
    let content_type = match ImageFormat::detect(data) {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::Bmp => "image/bmp",
        ImageFormat::Tiff => "image/tiff",
        ImageFormat::Emf => "image/x-emf",
        ImageFormat::Wmf => "image/x-wmf",
        ImageFormat::Svg => "image/svg+xml",
        _ => return None,
    };
    Some(Kind {
        content_type,
        relationship: "image",
        binary: true,
    })
}
