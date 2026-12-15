//! Image insertion operations for [`super::EditableDoc`].
//!
//! Validates PNG, JPEG, and WebP magic bytes and pixel dimensions without panicking, allocates
//! non-colliding package media part names, relationship IDs, and `wp:docPr/@id` values, and
//! inserts a proportionally sized inline DrawingML `<w:r><w:drawing>...</w:drawing></w:r>`
//! clamped to the page's printable content box.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use f_office_opc::{Limits, Package};
use f_office_paint::ImageFormat;
use f_office_paint::image_header::{jpeg_header, png_header, webp_pixels};
use f_office_units::{Length, div_round_i128};
use f_office_xml::{Document, Limits as XmlLimits};

use super::nodes::{
    BlockNode, DocPosition, EditRefusal, InlineNode, OpaqueInlineNode, OpaqueKind, PageSetup,
    StoryId,
};
use super::ops::{normalize_inlines, split_inlines_at};
use super::{EditableDoc, StoryTree};
use crate::ns::{self, STRICT_ALIASES};
use crate::params::VML_PICTURE_PIXELS_PER_INCH;
use crate::patch::image::{Drawing, DrawingNamespaces, drawing};

/// Default raster display density used when converting image pixels to Word EMUs (96 DPI).
const DEFAULT_DPI: i128 = VML_PICTURE_PIXELS_PER_INCH as i128;
/// EMUs per inch (`914_400`).
const EMUS_PER_INCH: i128 = (Length::UNITS_PER_INCH / Length::UNITS_PER_EMU) as i128;
/// EMUs per 96-DPI pixel (`9_525`).
const EMUS_PER_PIXEL_96DPI: i128 = EMUS_PER_INCH / DEFAULT_DPI;
/// EMUs per twip (`635`).
const EMUS_PER_TWIP: i128 = (Length::UNITS_PER_TWIP / Length::UNITS_PER_EMU) as i128;
/// Relationship type URI for embedded images (ECMA-376 Part 1, 15.2.14).
pub(super) const IMAGE_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

/// One image binary part added during an edit session.
///
/// Binary payloads live behind [`Arc`] so `O(1)` undo/redo snapshots share bytes without copying.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AddedMedia {
    pub(crate) story: StoryId,
    pub(crate) part_name: String,
    pub(crate) rel_target: String,
    pub(crate) rel_id: String,
    pub(crate) ext: &'static str,
    pub(crate) content_type: &'static str,
    pub(crate) docpr_id: u64,
    pub(crate) data: Arc<[u8]>,
}

/// Supported raster image format for [`EditableDoc::insert_image`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SupportedImageFormat {
    Png,
    Jpeg,
    Webp,
}

impl SupportedImageFormat {
    const fn ext_and_content_type(self) -> (&'static str, &'static str) {
        match self {
            Self::Png => ("png", "image/png"),
            Self::Jpeg => ("jpeg", "image/jpeg"),
            Self::Webp => ("webp", "image/webp"),
        }
    }
}

/// Validated image header metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ImageInfo {
    format: SupportedImageFormat,
    width_px: u32,
    height_px: u32,
}

impl EditableDoc {
    /// Inserts an inline PNG, JPEG, or WebP image at `pos`, sizing it proportionally at 96 DPI
    /// and clamping it to the section's printable content width and height.
    ///
    /// Writes the binary payload into an unused `word/media/imageN.<ext>` part on export,
    /// registers its content type default if absent, allocates a fresh relationship ID and unique
    /// `wp:docPr/@id`, and returns the caret position immediately after the inserted drawing.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidArgument`] when `bytes` is empty, corrupt, has zero
    /// dimensions, or is not a PNG, JPEG, or WebP image, or any standard position/opaque refusal
    /// when `pos` is invalid or locked.
    pub fn insert_image(
        &mut self,
        pos: DocPosition,
        bytes: &[u8],
        filename: Option<&str>,
    ) -> Result<DocPosition, EditRefusal> {
        let info = parse_image_info(bytes)?;
        let loc = self.validate_editable_pos(pos)?;
        let (ext, content_type) = info.format.ext_and_content_type();
        let (part_name, rel_target, default_file) = self.alloc_media_part(pos.story, ext);
        let rel_id = self.alloc_story_rel_id(pos.story);
        let docpr_id = self.alloc_docpr_id();
        let size = clamped_image_size(info.width_px, info.height_px, &self.page_setup);
        let display_name = sanitize_display_name(filename).unwrap_or(default_file);

        let namespaces = DrawingNamespaces {
            wp: ns::WP,
            a: ns::A,
            pic: ns::PIC,
            r: ns::R,
        };
        let drawing_xml = drawing(
            "w",
            &namespaces,
            &Drawing {
                id: docpr_id,
                relationship: &rel_id,
                svg_relationship: None,
                file: &display_name,
                alt: &display_name,
                size,
            },
        );
        let inline = InlineNode::Opaque(OpaqueInlineNode {
            kind: OpaqueKind::Drawing,
            raw_xml: format!("<w:r>{drawing_xml}</w:r>"),
            zero_width: false,
        });

        let para = self.paragraph_mut_at_loc(pos.story, loc)?;
        let (left, right) = split_inlines_at(&para.children, pos.offset)?;
        let mut next = left;
        next.push(inline);
        next.extend(right);
        para.children = normalize_inlines(next);
        para.dirty = true;

        Rc::make_mut(&mut self.media_parts).push(AddedMedia {
            story: pos.story,
            part_name,
            rel_target,
            rel_id,
            ext,
            content_type,
            docpr_id,
            data: Arc::from(bytes),
        });
        self.mark_story_dirty(pos.story);
        Ok(DocPosition::new(
            pos.story,
            pos.node_id,
            pos.offset + '\u{FFFC}'.len_utf8(),
        ))
    }

    /// Allocates the first unused `{story_dir}media/imageN.{ext}` path across the original ZIP
    /// package and all media parts added in this session.
    fn alloc_media_part(&self, story: StoryId, ext: &str) -> (String, String, String) {
        let dir = self
            .stories
            .get(&story)
            .map_or("word/", |tree| parent_dir(&tree.part_name));
        let mut existing: HashSet<String> = self
            .media_parts
            .iter()
            .map(|media| media.part_name.to_ascii_lowercase())
            .collect();
        if let Ok(pkg) = Package::open(&self.original_bytes, &Limits::default()) {
            for name in pkg.part_names() {
                existing.insert(name.to_ascii_lowercase());
            }
        }
        let mut index = 1_u64;
        loop {
            let file_name = format!("image{index}.{ext}");
            let part_name = format!("{dir}media/{file_name}");
            if !existing.contains(&part_name.to_ascii_lowercase()) {
                return (part_name, format!("media/{file_name}"), file_name);
            }
            index = index.saturating_add(1);
        }
    }

    /// Allocates the first unused `rIdN` for `story` across its original `.rels` and all media
    /// added to `story` during this session.
    fn alloc_story_rel_id(&self, story: StoryId) -> String {
        let mut used: HashSet<String> =
            self.stories.get(&story).map_or_else(HashSet::new, |tree| {
                tree.existing_rel_ids.iter().cloned().collect()
            });
        for media in self.media_parts.iter() {
            if media.story == story {
                used.insert(media.rel_id.clone());
            }
        }
        let mut index = 1_u64;
        loop {
            let candidate = format!("rId{index}");
            if !used.contains(&candidate) {
                return candidate;
            }
            index = index.saturating_add(1);
        }
    }

    /// Allocates a package-wide unique `wp:docPr/@id` (`>= 1`) above every existing drawing ID
    /// in the original package XML parts, current in-memory stories, and added session media.
    fn alloc_docpr_id(&self) -> u64 {
        let mut max_id = self
            .media_parts
            .iter()
            .map(|media| media.docpr_id)
            .max()
            .unwrap_or(0);
        if let Ok(pkg) = Package::open(&self.original_bytes, &Limits::default()) {
            let xml_limits = XmlLimits::default();
            for name in pkg.part_names() {
                if std::path::Path::new(name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
                    && let Some(bytes) = pkg.part(name)
                    && let Ok(doc) =
                        Document::parse_with_aliases(bytes, &xml_limits, STRICT_ALIASES)
                {
                    max_id = max_id.max(max_docpr_in_xml(&doc));
                }
            }
        }
        for story in self.stories.values() {
            max_id = max_id.max(max_docpr_in_story(story));
        }
        max_id.saturating_add(1).max(1)
    }
}

/// Validates magic bytes and extracts positive pixel dimensions for PNG, JPEG, or WebP.
fn parse_image_info(bytes: &[u8]) -> Result<ImageInfo, EditRefusal> {
    if bytes.is_empty() {
        return Err(EditRefusal::InvalidArgument(
            "Image file is empty.".to_owned(),
        ));
    }
    match ImageFormat::detect(bytes) {
        ImageFormat::Png => {
            let header = png_header(bytes).ok_or_else(|| {
                EditRefusal::InvalidArgument(
                    "PNG image header is invalid or incomplete.".to_owned(),
                )
            })?;
            return make_image_info(SupportedImageFormat::Png, header.pixels);
        }
        ImageFormat::Jpeg => {
            let header = jpeg_header(bytes).ok_or_else(|| {
                EditRefusal::InvalidArgument(
                    "JPEG image header is invalid or incomplete.".to_owned(),
                )
            })?;
            return make_image_info(SupportedImageFormat::Jpeg, header.pixels);
        }
        _ => {}
    }
    if bytes.starts_with(b"RIFF") {
        let pixels = webp_pixels(bytes).ok_or_else(|| {
            EditRefusal::InvalidArgument("WebP image header is invalid or incomplete.".to_owned())
        })?;
        return make_image_info(SupportedImageFormat::Webp, pixels);
    }
    Err(EditRefusal::InvalidArgument(
        "Unsupported image format. Only PNG, JPEG, and WebP images are supported.".to_owned(),
    ))
}

fn make_image_info(
    format: SupportedImageFormat,
    (width, height): (usize, usize),
) -> Result<ImageInfo, EditRefusal> {
    let (Ok(width_px), Ok(height_px)) = (u32::try_from(width), u32::try_from(height)) else {
        return Err(EditRefusal::InvalidArgument(
            "Image dimensions exceed supported limits.".to_owned(),
        ));
    };
    if width_px == 0 || height_px == 0 {
        return Err(EditRefusal::InvalidArgument(
            "Image dimensions must be greater than zero.".to_owned(),
        ));
    }
    Ok(ImageInfo {
        format,
        width_px,
        height_px,
    })
}

/// Computes the proportionally clamped DrawingML `(width, height)` at 96 DPI inside the
/// section's printable content box.
fn clamped_image_size(width_px: u32, height_px: u32, setup: &PageSetup) -> (Length, Length) {
    let limit_width_emu = i128::from(usable_column_width_twips(setup)) * EMUS_PER_TWIP;
    let limit_height_emu = i128::from(usable_content_height_twips(setup)) * EMUS_PER_TWIP;

    let mut cx = i128::from(width_px) * EMUS_PER_PIXEL_96DPI;
    let mut cy = i128::from(height_px) * EMUS_PER_PIXEL_96DPI;
    if cx > limit_width_emu && cx > 0 {
        cy = div_round_i128(cy * limit_width_emu, cx);
        cx = limit_width_emu;
    }
    if cy > limit_height_emu && cy > 0 {
        cx = div_round_i128(cx * limit_height_emu, cy);
        cy = limit_height_emu;
    }
    let cx = emu_to_length(cx.max(EMUS_PER_PIXEL_96DPI));
    let cy = emu_to_length(cy.max(EMUS_PER_PIXEL_96DPI));
    (cx, cy)
}

fn usable_column_width_twips(setup: &PageSetup) -> i32 {
    let horiz_margins = setup
        .margin_left_twips
        .saturating_add(setup.margin_right_twips);
    let body_width = setup.width_twips.saturating_sub(horiz_margins);
    let cols = i32::from(setup.columns.max(1));
    let gutters = setup
        .column_space_twips
        .saturating_mul(cols.saturating_sub(1));
    let col_width = body_width.saturating_sub(gutters) / cols;
    if col_width > 0 {
        col_width
    } else {
        let default = PageSetup::default();
        default.width_twips.saturating_sub(
            default
                .margin_left_twips
                .saturating_add(default.margin_right_twips),
        )
    }
}

fn usable_content_height_twips(setup: &PageSetup) -> i32 {
    let vert_margins = setup
        .margin_top_twips
        .saturating_add(setup.margin_bottom_twips);
    let body_height = setup.height_twips.saturating_sub(vert_margins);
    if body_height > 0 {
        body_height
    } else {
        let default = PageSetup::default();
        default.height_twips.saturating_sub(
            default
                .margin_top_twips
                .saturating_add(default.margin_bottom_twips),
        )
    }
}

fn emu_to_length(emus: i128) -> Length {
    let max_emus = i128::from(Length::FILE_LIMIT / Length::UNITS_PER_EMU);
    let clamped = i64::try_from(emus.clamp(1, max_emus)).unwrap_or(1);
    Length::from_emus(clamped).unwrap_or(Length::from_units(Length::UNITS_PER_EMU))
}

/// Returns the folder prefix (including trailing `/`) of an OPC part path.
fn parent_dir(part_name: &str) -> &str {
    match part_name.rfind('/') {
        Some(idx) => part_name.get(..=idx).unwrap_or(""),
        None => "",
    }
}

/// Extracts a safe basename suitable for `pic:cNvPr/@name` and `wp:docPr/@descr`.
fn sanitize_display_name(filename: Option<&str>) -> Option<String> {
    let raw = filename?;
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .filter(|&ch| is_valid_xml_attr_char(ch))
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn is_valid_xml_attr_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{0020}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'
    )
}

fn max_docpr_in_xml(doc: &Document) -> u64 {
    let Ok(root) = doc.root() else {
        return 0;
    };
    let mut largest = 0_u64;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if doc.is(node, ns::WP, "docPr")
            && let Some(val) = doc
                .attribute(node, None, "id")
                .and_then(|s| s.trim().parse::<u64>().ok())
        {
            largest = largest.max(val);
        }
        for child in doc.child_elements(node) {
            stack.push(child);
        }
    }
    largest
}

fn max_docpr_in_story(story: &StoryTree) -> u64 {
    let mut largest = 0_u64;
    for block in &story.blocks {
        match block {
            BlockNode::Paragraph(para) => scan_docpr_in_para(para, &mut largest),
            BlockNode::Table(table) => {
                for para in table.paragraphs() {
                    scan_docpr_in_para(para, &mut largest);
                }
            }
            BlockNode::Opaque(opaque) => scan_docpr_ids(&opaque.raw_xml, &mut largest),
        }
    }
    largest
}

fn scan_docpr_in_para(para: &super::nodes::ParagraphNode, largest: &mut u64) {
    if let Some(raw) = &para.raw_xml {
        scan_docpr_ids(raw, largest);
    }
    for child in &para.children {
        if let InlineNode::Opaque(opaque) = child {
            scan_docpr_ids(&opaque.raw_xml, largest);
        }
    }
}

fn scan_docpr_ids(mut xml: &str, largest: &mut u64) {
    const NEEDLE: &str = "docPr";
    while let Some(pos) = xml.find(NEEDLE) {
        let Some(after) = xml.get(pos + NEEDLE.len()..) else {
            break;
        };
        let Some(tag_end) = after.find('>') else {
            break;
        };
        if let Some(attrs) = after.get(..tag_end)
            && let Some(id_val) = extract_id_attr(attrs)
        {
            *largest = (*largest).max(id_val);
        }
        xml = after.get(tag_end + 1..).unwrap_or("");
    }
}

fn extract_id_attr(attrs: &str) -> Option<u64> {
    const ATTR: &[u8] = b"id=";
    let bytes = attrs.as_bytes();
    let quote_offset = ATTR.len();
    let value_offset = quote_offset + 1;
    let mut idx = 0;
    while idx + value_offset <= bytes.len() {
        let preceded_by_space = idx == 0 || bytes.get(idx - 1).is_some_and(u8::is_ascii_whitespace);
        if preceded_by_space
            && bytes.get(idx..idx + quote_offset) == Some(ATTR)
            && let Some(&quote) = bytes.get(idx + quote_offset)
            && (quote == b'"' || quote == b'\'')
        {
            let rest = attrs.get(idx + value_offset..)?;
            let end = rest.find(char::from(quote))?;
            if let Some(val_str) = rest.get(..end)
                && let Ok(val) = val_str.trim().parse::<u64>()
            {
                return Some(val);
            }
        }
        idx += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal valid PNG header with arbitrary `(width, height)` for dimension & magic-byte tests.
    fn minimal_png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(57);
        out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        out.extend_from_slice(&13_u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        // 8-bit RGB, deflate, filter 0, non-interlaced.
        out.extend_from_slice(&[8, 2, 0, 0, 0]);
        out.extend_from_slice(&0_u32.to_be_bytes()); // CRC placeholder (header parser ignores CRC)
        out.extend_from_slice(&0_u32.to_be_bytes());
        out.extend_from_slice(b"IEND");
        out.extend_from_slice(&0_u32.to_be_bytes());
        out
    }

    /// Minimal valid JPEG with SOI + SOF0 frame header + EOI.
    fn minimal_jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xC0];
        // SOF0 length = 11 (2 len + 1 prec + 2 h + 2 w + 1 comps + 3*1 comp spec)
        out.extend_from_slice(&11_u16.to_be_bytes());
        out.push(8); // precision
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.push(1); // 1 component
        out.extend_from_slice(&[1, 0x11, 0]);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    fn wrap_webp(chunk_tag: [u8; 4], payload: &[u8]) -> Vec<u8> {
        let padded_len = payload.len() + (payload.len() & 1);
        let riff_size = u32::try_from(4 + 8 + padded_len).unwrap_or(0);
        let mut out = Vec::with_capacity(12 + 8 + padded_len);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WEBP");
        out.extend_from_slice(&chunk_tag);
        out.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() & 1 == 1 {
            out.push(0);
        }
        out
    }

    fn minimal_webp_vp8(width: u16, height: u16) -> Vec<u8> {
        let mut payload = [0_u8; 10];
        payload[3] = 0x9D;
        payload[4] = 0x01;
        payload[5] = 0x2A;
        let wb = width.to_le_bytes();
        let hb = height.to_le_bytes();
        payload[6] = wb[0];
        payload[7] = wb[1];
        payload[8] = hb[0];
        payload[9] = hb[1];
        wrap_webp(*b"VP8 ", &payload)
    }

    fn minimal_webp_vp8l(width: u32, height: u32) -> Vec<u8> {
        let bits = (width - 1) | ((height - 1) << 14);
        let b = bits.to_le_bytes();
        wrap_webp(*b"VP8L", &[0x2F, b[0], b[1], b[2], b[3]])
    }

    fn minimal_webp_vp8x(width: u32, height: u32) -> Vec<u8> {
        let w = (width - 1).to_le_bytes();
        let h = (height - 1).to_le_bytes();
        wrap_webp(*b"VP8X", &[0, 0, 0, 0, w[0], w[1], w[2], h[0], h[1], h[2]])
    }

    fn assert_zero_package_findings(bytes: &[u8]) {
        let checker = crate::package_check::PackageCheck::of(crate::Target::default())
            .expect("package checker");
        let findings = checker
            .check(bytes, &Limits::default())
            .expect("package check runs");
        assert!(findings.is_empty(), "PackageCheck findings: {findings:?}");
    }

    struct ImageCase {
        filename: &'static str,
        bytes: Vec<u8>,
        ext: &'static str,
        content_type: &'static str,
        width_px: u32,
        height_px: u32,
    }

    fn verify_inserted_image_case(case: &ImageCase) {
        let mut doc = EditableDoc::blank().expect("blank doc");
        let p0 = doc.start_position(StoryId::Body).expect("first pos");
        let after = doc
            .insert_image(p0, &case.bytes, Some(case.filename))
            .expect("insert image");
        assert_eq!(after.offset, '\u{FFFC}'.len_utf8());

        let saved = doc.to_docx_bytes().expect("serialize");
        assert_zero_package_findings(&saved);

        let pkg = Package::open(&saved, &Limits::default()).expect("open saved");
        let expected_part = format!("word/media/image1.{}", case.ext);
        assert_eq!(pkg.part(&expected_part), Some(case.bytes.as_slice()));

        let ct = std::str::from_utf8(pkg.part("[Content_Types].xml").expect("ct")).unwrap();
        let expected_ct = format!(
            r#"Extension="{}" ContentType="{}""#,
            case.ext, case.content_type
        );
        assert!(
            ct.contains(&expected_ct),
            "missing content type default for {}: {ct}",
            case.ext
        );

        let doc_xml = std::str::from_utf8(pkg.part("word/document.xml").expect("doc xml")).unwrap();
        let cx = i128::from(case.width_px) * EMUS_PER_PIXEL_96DPI;
        let cy = i128::from(case.height_px) * EMUS_PER_PIXEL_96DPI;
        let expected_extent = format!(r#"<wp:extent cx="{cx}" cy="{cy}"/>"#);
        assert!(
            doc_xml.contains(&expected_extent) && doc_xml.contains(case.filename),
            "expected exact 96 DPI extent and filename for {}: {doc_xml}",
            case.filename
        );
        assert_layout_picture(&pkg, case.ext, case.filename);
    }

    fn assert_layout_picture(pkg: &Package, ext: &str, filename: &str) {
        let fonts = f_office_fonts::FontDb::new();
        let options = crate::Options::default();
        let profile = options.profile().expect("default profile");
        let choice = crate::FontChoice::new(
            &fonts,
            &f_office_fonts::environment::FontEnvironment::default(),
            &profile,
        );
        let art = crate::ArtPictures::default();
        let laid_out = crate::layout(pkg, (&choice, &art), &options).expect("layout open");
        assert_ne!(laid_out.value.pages().len(), 0);
        if ext != "webp" {
            let has_image = laid_out.value.pages()[0]
                .items()
                .iter()
                .any(|item| matches!(item, f_office_paint::Item::Image(_)));
            assert!(has_image, "expected rendered Item::Image for {filename}");
        }
    }

    #[test]
    fn insert_image_png_jpeg_webp_valid_ooxml_and_layout() {
        let cases = [
            ImageCase {
                filename: "photo.png",
                bytes: minimal_png(120, 80),
                ext: "png",
                content_type: "image/png",
                width_px: 120,
                height_px: 80,
            },
            ImageCase {
                filename: "shot.jpg",
                bytes: minimal_jpeg(200, 100),
                ext: "jpeg",
                content_type: "image/jpeg",
                width_px: 200,
                height_px: 100,
            },
            ImageCase {
                filename: "lossy.webp",
                bytes: minimal_webp_vp8(160, 90),
                ext: "webp",
                content_type: "image/webp",
                width_px: 160,
                height_px: 90,
            },
            ImageCase {
                filename: "lossless.webp",
                bytes: minimal_webp_vp8l(64, 48),
                ext: "webp",
                content_type: "image/webp",
                width_px: 64,
                height_px: 48,
            },
            ImageCase {
                filename: "extended.webp",
                bytes: minimal_webp_vp8x(300, 150),
                ext: "webp",
                content_type: "image/webp",
                width_px: 300,
                height_px: 150,
            },
        ];

        for case in &cases {
            verify_inserted_image_case(case);
        }
    }

    #[test]
    fn insert_image_clamps_oversized_landscape_portrait_and_multicolumn() {
        // Explicit Letter setup: 12240x15840 twips, 1440 twips margins -> 9360x12960 twips
        // content box -> 5_943_600 x 8_229_600 EMU.
        let letter = PageSetup::default();

        let mut doc = EditableDoc::blank().expect("blank");
        doc.set_page_setup(letter.clone()).unwrap();
        let p0 = doc.start_position(StoryId::Body).unwrap();
        doc.insert_image(p0, &minimal_png(4000, 2000), Some("wide.png"))
            .unwrap();
        let saved = doc.to_docx_bytes().unwrap();
        let pkg = Package::open(&saved, &Limits::default()).unwrap();
        let xml = std::str::from_utf8(pkg.part("word/document.xml").unwrap()).unwrap();
        assert!(
            xml.contains(r#"<wp:extent cx="5943600" cy="2971800"/>"#),
            "wide image should clamp proportionally to 6.5in width: {xml}"
        );

        let mut tall_doc = EditableDoc::blank().expect("blank");
        tall_doc.set_page_setup(letter.clone()).unwrap();
        let p0 = tall_doc.start_position(StoryId::Body).unwrap();
        tall_doc
            .insert_image(p0, &minimal_png(1000, 4000), Some("tall.png"))
            .unwrap();
        let saved = tall_doc.to_docx_bytes().unwrap();
        let pkg = Package::open(&saved, &Limits::default()).unwrap();
        let xml = std::str::from_utf8(pkg.part("word/document.xml").unwrap()).unwrap();
        assert!(
            xml.contains(r#"<wp:extent cx="2057400" cy="8229600"/>"#),
            "tall image should clamp proportionally to 9.0in height: {xml}"
        );

        // Two-column Letter layout (720 twip gutter -> column width = (9360 - 720) / 2 = 4320 twips = 2_743_200 EMU).
        let mut cols_doc = EditableDoc::blank().expect("blank");
        cols_doc.set_page_setup(letter).unwrap();
        cols_doc.set_columns(2).unwrap();
        let p0 = cols_doc.start_position(StoryId::Body).unwrap();
        cols_doc
            .insert_image(p0, &minimal_png(1000, 500), Some("col.png"))
            .unwrap();
        let saved = cols_doc.to_docx_bytes().unwrap();
        let pkg = Package::open(&saved, &Limits::default()).unwrap();
        let xml = std::str::from_utf8(pkg.part("word/document.xml").unwrap()).unwrap();
        assert!(
            xml.contains(r#"<wp:extent cx="2743200" cy="1371600"/>"#),
            "2-column image should clamp to single column width: {xml}"
        );
    }

    #[test]
    fn insert_image_avoids_existing_media_rel_and_docpr_id_collisions() {
        let existing_png = minimal_png(20, 20);
        let mut doc = EditableDoc::blank().unwrap();
        let p0 = doc.start_position(StoryId::Body).unwrap();
        let p1 = doc
            .insert_image(p0, &existing_png, Some("first.png"))
            .unwrap();
        let p2 = doc
            .insert_image(p1, &minimal_png(30, 30), Some("second.png"))
            .unwrap();
        let _ = p2;
        let first_save = doc.to_docx_bytes().unwrap();
        assert_zero_package_findings(&first_save);

        // Re-open the saved package (now containing image1.png, image2.png, docPr 1 & 2) and insert a third!
        let mut reopened = EditableDoc::from_docx_bytes(&first_save).unwrap();
        let pos = reopened.start_position(StoryId::Body).unwrap();
        reopened
            .insert_image(pos, &minimal_png(40, 40), Some("third.png"))
            .unwrap();
        let second_save = reopened.to_docx_bytes().unwrap();
        assert_zero_package_findings(&second_save);

        let pkg = Package::open(&second_save, &Limits::default()).unwrap();
        assert!(pkg.part("word/media/image1.png").is_some());
        assert!(pkg.part("word/media/image2.png").is_some());
        assert!(pkg.part("word/media/image3.png").is_some());
    }

    #[test]
    fn insert_image_rejects_empty_corrupt_and_unsupported_without_mutating() {
        let invalid_cases: [&[u8]; 6] = [
            b"",
            b"plain text is not an image",
            b"\x89PNG\r\n\x1a\nshort",
            &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x02],
            b"RIFF\x10\x00\x00\x00WEBPVP8 \x04\x00\x00\x00\x00\x00\x00\x00",
            &minimal_png(0, 100),
        ];

        for bad in invalid_cases {
            let mut doc = EditableDoc::blank().unwrap();
            let pos = doc.start_position(StoryId::Body).unwrap();
            let err = doc
                .insert_image(pos, bad, Some("bad.bin"))
                .expect_err("must reject invalid image");
            assert!(
                matches!(err, EditRefusal::InvalidArgument(_)),
                "unexpected refusal: {err:?}"
            );
            assert!(!doc.is_dirty());
        }
    }

    #[test]
    fn insert_image_undo_redo_and_delete_cleanup() {
        let mut doc = EditableDoc::blank().unwrap();
        let orig_bytes = doc.to_docx_bytes().unwrap();
        let p0 = doc.start_position(StoryId::Body).unwrap();

        let draft = doc.begin_story_undo(super::super::DocRange::collapsed(p0), false, false);
        let after = doc
            .insert_image(p0, &minimal_png(50, 50), Some("undo.png"))
            .unwrap();
        let undo_patch = doc.finish_undo(draft);
        assert!(doc.is_dirty());

        // Undo restores original state and drops added media in O(1).
        let redo_patch = doc.apply_undo_patch(undo_patch);
        assert!(!doc.is_dirty());
        assert_eq!(doc.to_docx_bytes().unwrap(), orig_bytes);

        // Redo brings back image1.png cleanly with 0 PackageCheck findings.
        let _ = doc.apply_undo_patch(redo_patch);
        let redone = doc.to_docx_bytes().unwrap();
        assert_zero_package_findings(&redone);
        let pkg = Package::open(&redone, &Limits::default()).unwrap();
        assert!(pkg.part("word/media/image1.png").is_some());

        // Deleting the inserted drawing with Backspace omits the dead media part on save.
        doc.delete_backward(after).unwrap();
        let deleted_save = doc.to_docx_bytes().unwrap();
        assert_zero_package_findings(&deleted_save);
        let pkg = Package::open(&deleted_save, &Limits::default()).unwrap();
        assert!(pkg.part("word/media/image1.png").is_none());
    }
}
