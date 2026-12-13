//! Tests that write a small DOCX file as PDF and compare it with the pages that
//! `f-office-raster` draws.

use f_office_docx::testing::{self, WordParts as _};
use f_office_raster::Pixmap;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use super::{Document, Options};
use crate::test_fonts::{CARLITO_FONTS, CARLITO_RUN, carlito};

/// The resolution of the comparison.
const DPI: u32 = 144;

/// A page of 300 by 200 points with two paragraphs of 11-point Carlito, one of them underlined.
fn body() -> String {
    format!(
        r#"<w:p><w:r>{CARLITO_RUN}<w:t xml:space="preserve">The quick brown fox jumps over the lazy dog, and then it runs back again to see whether the dog has noticed anything at all.</w:t></w:r></w:p><w:p><w:r><w:rPr>{CARLITO_FONTS}<w:u w:val="single"/></w:rPr><w:t>Underlined words</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="6000" w:h="4000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr>"#
    )
}

/// Packs `body` as the body of the main document of a DOCX file, with empty document defaults,
/// so that the text keeps the defaults of ECMA-376 and not those of Word's template.
fn docx(body: &str) -> Vec<u8> {
    testing::docx(body).plain_styles().zip().unwrap()
}

/// Draws each page of a PDF with hayro at [`DPI`] on white.
fn draw_pdf(pdf: &[u8], render_settings: RenderSettings) -> Vec<Pixmap> {
    let pdf = Pdf::new(pdf.to_vec()).unwrap();
    let cache = RenderCache::new();
    let scale = 2.0;
    let pixmap_settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    pdf.pages()
        .iter()
        .map(|page| {
            let settings = InterpreterSettings::default();
            let drawn = hayro::render(page, &cache, &settings, &render_settings, &pixmap_settings);
            Pixmap::new(
                u32::from(drawn.width()),
                u32::from(drawn.height()),
                drawn.data_as_u8_slice().to_vec(),
            )
            .unwrap()
        })
        .collect()
}

/// The page similarity of two images of one size. The ink of a channel is 255 less its value;
/// the similarity is the sum of the smaller ink of the two images over every pixel and every
/// channel of red, green and blue, divided by the sum of the larger ink. Alpha is ignored.
fn page_similarity(first: &Pixmap, second: &Pixmap) -> f64 {
    assert_eq!(
        (first.width(), first.height()),
        (second.width(), second.height())
    );
    let pairs = channel_inks(first).zip(channel_inks(second));
    let (smaller, larger) = pairs.fold((0_u32, 0_u32), |(smaller, larger), (a, b)| {
        (smaller + a.min(b), larger + a.max(b))
    });
    f64::from(smaller) / f64::from(larger)
}

/// The ink of each red, green and blue value of an image, pixel by pixel: 255 less the value.
fn channel_inks(pixmap: &Pixmap) -> impl Iterator<Item = u32> + '_ {
    let pixels = pixmap.data().as_chunks::<4>().0.iter();
    pixels.flat_map(|pixel| pixel[..3].iter().map(|&value| u32::from(255 - value)))
}

/// The one-page sample is 9,344 bytes, most of which is the subset of Carlito. The whole font
/// has 628,032 bytes.
#[test]
fn writes_the_pages_of_a_docx_file_with_a_font_subset() {
    let fonts = carlito();
    let file = docx(&body());
    let document = Document::open(&file, &fonts, &Options::base())
        .unwrap()
        .value;
    let pdf = document.write_pdf().unwrap().value;
    let written = f_office_pdf::write_pdf(document.display_list(), document.fonts());
    assert_eq!(pdf, written.unwrap().value);
    assert!(pdf.len() < 12_000, "{}", pdf.len());
    assert_eq!(Pdf::new(pdf).unwrap().pages().len(), document.page_count());
}

/// Returns the page similarity of each page as hayro draws the PDF with `settings` and as
/// `f-office-raster` draws the display list, both at 144 DPI.
fn similarities_against_the_raster(settings: RenderSettings) -> Vec<f64> {
    let fonts = carlito();
    let file = docx(&body());
    let document = Document::open(&file, &fonts, &Options::base())
        .unwrap()
        .value;
    let drawn = draw_pdf(&document.write_pdf().unwrap().value, settings);
    assert_eq!(drawn.len(), document.page_count());
    let pages = document.pages().iter().zip(&drawn);
    pages
        .map(|(page, from_pdf)| {
            let raster = f_office_raster::render_page(page, &fonts, DPI)
                .unwrap()
                .value;
            page_similarity(&raster, from_pdf)
        })
        .collect()
}

/// With hayro's default settings, the page similarity against `f-office-raster` is 0.822 on the
/// sample page, not 1, because the two rasterizers differ. hayro hints the glyph outlines and
/// caches the pixels of each glyph, which both move glyph edges onto other pixels, while
/// `f-office-raster` fills unhinted outlines at their exact positions. With hayro's hinting on
/// and its cache off the page similarity is 0.829, and with hinting off and the cache on it is
/// 0.848.
#[test]
fn draws_like_the_raster_of_the_display_list_with_default_hayro_settings() {
    for similarity in similarities_against_the_raster(RenderSettings::default()) {
        assert!((0.78..0.86).contains(&similarity), "{similarity}");
    }
}

/// With hayro's hinting and glyph cache off, both rasterizers fill the same unhinted outlines at
/// the same positions, and the page similarity is 0.9999 on the sample page. This shows that the
/// PDF puts every glyph and rectangle where the display list puts it.
#[test]
fn draws_like_the_raster_of_the_display_list_without_hinting() {
    let plain = RenderSettings {
        hinting: false,
        glyph_caching: false,
        ..RenderSettings::default()
    };
    for similarity in similarities_against_the_raster(plain) {
        assert!(similarity > 0.995, "{similarity}");
    }
}

fn embedded_odttf_docx() -> Vec<u8> {
    use crate::test_fonts::CARLITO;

    let guid = "{1A889E35-5035-426C-8991-AC4C48147CC6}";
    let key: [u8; 16] = [
        0xC6, 0x7C, 0x14, 0x48, 0x4C, 0xAC, 0x91, 0x89, 0x6C, 0x42, 0x35, 0x50, 0x35, 0x9E, 0x88,
        0x1A,
    ];
    let mut obfuscated = CARLITO.to_vec();
    for (byte, &mask) in obfuscated.iter_mut().take(32).zip(key.iter().cycle()) {
        *byte ^= mask;
    }

    let embedded_body = format!(
        r#"<w:p><w:pPr><w:rPr>{CARLITO_FONTS}</w:rPr></w:pPr><w:r>{CARLITO_RUN}<w:t xml:space="preserve">The quick brown fox jumps over the lazy dog.</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="6000" w:h="4000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr>"#
    );
    let font_table = format!(
        r#"<w:font w:name="Carlito"><w:embedRegular xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="rFont1" w:fontKey="{guid}"/></w:font>"#
    );
    testing::docx(&embedded_body)
        .plain_styles()
        .word_part(
            "rFontTable",
            "fontTable",
            "fontTable.xml",
            "fonts",
            &font_table,
        )
        .relationship("word/fontTable.xml", "rFont1", "font", "fonts/font1.odttf")
        .part("word/fonts/font1.odttf", obfuscated)
        .zip()
        .unwrap()
}

#[test]
fn opens_and_renders_obfuscated_odttf_embedded_font_without_mutating_base_font_db() {
    use crate::{FidelityLevel, FontDb, FontMatchKind};

    let file = embedded_odttf_docx();
    let base = FontDb::new();
    let opened = Document::open(&file, &base, &Options::base()).unwrap();
    assert!(base.is_empty());
    assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
    assert_eq!(opened.value.fidelity().level, FidelityLevel::Exact);
    let native_carlito = opened.value.fidelity().fonts.iter().any(|font| {
        font.asked.as_ref().map(crate::Name::as_str) == Some("Carlito")
            && font.match_kind == FontMatchKind::Native
    });
    assert!(native_carlito);

    let pdf = opened.value.write_pdf().unwrap().value;
    let plain = RenderSettings {
        hinting: false,
        glyph_caching: false,
        ..RenderSettings::default()
    };
    let drawn = draw_pdf(&pdf, plain);
    let raster =
        f_office_raster::render_page(opened.value.page(0).unwrap(), opened.value.fonts(), DPI)
            .unwrap()
            .value;
    assert!(page_similarity(&raster, &drawn[0]) > 0.995);
}

#[test]
fn incremental_open_and_font_needs_use_embedded_odttf_fonts() {
    use crate::{ArtPictures, FidelityLevel, FontDb, PreparedDocument};

    let file = embedded_odttf_docx();
    let prepared = PreparedDocument::open(&file, &Options::base()).unwrap();
    let needs = prepared.font_needs();
    assert!(
        !needs
            .iter()
            .any(|need| need.family.as_deref() == Some("Carlito")),
        "embedded font should not appear in font_needs: {needs:?}"
    );

    let base = FontDb::new();
    let art = ArtPictures::new();
    let (mut doc, cont, _progress) = Document::begin_open_prepared(prepared, &base, &art).unwrap();
    if let Some(cont) = cont {
        cont.finish(&mut doc.value, &base, &art).unwrap();
    }
    assert_eq!(doc.value.fidelity().level, FidelityLevel::Exact);
    assert!(doc.value.write_pdf().is_ok());
}

#[test]
fn writes_docx_hyperlinks_bookmarks_and_heading_outlines_into_pdf() {
    use f_office_docx::testing::RELATIONSHIPS;
    use hayro::hayro_syntax::object::dict::keys::{
        A, ANNOTS, COUNT, D, FIRST, LAST, OUTLINES, S, SUBTYPE, TITLE, URI,
    };
    use hayro::hayro_syntax::object::{Array, Dict, Name as PdfName, Object, String as PdfStr};

    let body = format!(
        r#"<w:p xmlns:r="{RELATIONSHIPS}"><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r>{CARLITO_RUN}<w:t>Chapter 1</w:t></w:r></w:p><w:p xmlns:r="{RELATIONSHIPS}"><w:r>{CARLITO_RUN}<w:t xml:space="preserve">Visit </w:t></w:r><w:hyperlink r:id="rIdWeb" w:anchor="intro"><w:r>{CARLITO_RUN}<w:t>F-Office</w:t></w:r></w:hyperlink><w:r>{CARLITO_RUN}<w:t xml:space="preserve"> or jump to </w:t></w:r><w:hyperlink w:anchor="TargetSection"><w:r>{CARLITO_RUN}<w:t>Section 2</w:t></w:r></w:hyperlink></w:p><w:p xmlns:r="{RELATIONSHIPS}"><w:pPr><w:pageBreakBefore/><w:outlineLvl w:val="1"/></w:pPr><w:bookmarkStart w:id="1" w:name="TargetSection"/><w:r>{CARLITO_RUN}<w:t>Section 2 — Details</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p><w:sectPr><w:pgSz w:w="6000" w:h="4000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr>"#
    );
    let file = testing::docx(&body)
        .external_relationship(
            "word/document.xml",
            "rIdWeb",
            "hyperlink",
            "https://f-office.org/word-to-pdf",
        )
        .plain_styles()
        .zip()
        .unwrap();

    let fonts = carlito();
    let doc = Document::open(&file, &fonts, &Options::base())
        .unwrap()
        .value;
    assert_eq!(doc.page_count(), 2);

    let pdf_bytes = doc.write_pdf().unwrap().value;
    let mut streamed = Vec::new();
    doc.write_pdf_to(&mut streamed).unwrap();
    assert_eq!(pdf_bytes, streamed);

    let parsed = Pdf::new(pdf_bytes).unwrap();
    let pages = parsed.pages();
    let dicts: Vec<Dict<'_>> = pages[0]
        .raw()
        .get::<Array<'_>>(ANNOTS)
        .unwrap()
        .iter::<Dict<'_>>()
        .collect();
    let uri_action = dicts[0].get::<Dict<'_>>(A).unwrap();
    let goto_action = dicts[1].get::<Dict<'_>>(A).unwrap();
    let dest_len = goto_action
        .get::<Array<'_>>(D)
        .unwrap()
        .iter::<Object<'_>>()
        .count();

    assert_eq!(
        (
            pages.len(),
            dicts.len(),
            dicts[0].get::<PdfName<'_>>(SUBTYPE).unwrap().as_str(),
            uri_action.get::<PdfName<'_>>(S).unwrap().as_str(),
            uri_action.get::<PdfStr<'_>>(URI).unwrap().as_ref(),
            dicts[1].get::<PdfName<'_>>(SUBTYPE).unwrap().as_str(),
            goto_action.get::<PdfName<'_>>(S).unwrap().as_str(),
            dest_len,
        ),
        (
            2,
            2,
            "Link",
            "URI",
            b"https://f-office.org/word-to-pdf#intro".as_slice(),
            "Link",
            "GoTo",
            5,
        )
    );

    let xref = parsed.xref();
    let root = xref.get::<Dict<'_>>(xref.root_id()).unwrap();
    let outlines = root.get::<Dict<'_>>(OUTLINES).unwrap();
    let chapter = outlines.get::<Dict<'_>>(FIRST).unwrap();
    let section = chapter.get::<Dict<'_>>(LAST).unwrap();
    assert_eq!(
        (
            outlines.get::<i32>(COUNT).unwrap(),
            chapter.get::<PdfStr<'_>>(TITLE).unwrap().as_ref(),
            section
                .get::<PdfStr<'_>>(TITLE)
                .unwrap()
                .starts_with(&[0xFE, 0xFF]),
        ),
        (2, b"Chapter 1".as_slice(), true)
    );
}

#[test]
fn converts_dotx_and_docm_packages_to_deterministic_pdfs() {
    let body = format!(
        r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r>{CARLITO_RUN}<w:t>Template and Macro Check</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="6000" w:h="4000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr>"#
    );
    let fonts = carlito();
    let content_types = |main_ct: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{main_ct}"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#
        )
    };

    let dotx = testing::docx(&body)
        .plain_styles()
        .part(
            "[Content_Types].xml",
            content_types(
                "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
            )
            .into_bytes(),
        )
        .zip()
        .unwrap();
    let docm = testing::docx(&body)
        .plain_styles()
        .part(
            "[Content_Types].xml",
            content_types("application/vnd.ms-word.document.macroEnabled.main+xml").into_bytes(),
        )
        .part(
            "word/vbaProject.bin",
            vec![0xD0, 0xCF, 0x11, 0xE0, 0x00, 0x00],
        )
        .zip()
        .unwrap();

    let dotx_doc = Document::open(&dotx, &fonts, &Options::base())
        .unwrap()
        .value;
    let docm_doc = Document::open(&docm, &fonts, &Options::base())
        .unwrap()
        .value;
    let dotx_pdf = dotx_doc.write_pdf().unwrap().value;
    let docm_pdf = docm_doc.write_pdf().unwrap().value;

    assert!(dotx_pdf.starts_with(b"%PDF-1.7"));
    assert_eq!(
        dotx_pdf, docm_pdf,
        ".dotx and .docm with identical content must produce identical PDFs"
    );
    assert_eq!(Pdf::new(dotx_pdf).unwrap().pages().len(), 1);
}

/// Deterministic 4x4 RGB checkerboard PNG embedded by the multi-construct PDF-vs-PNG parity test.
const PARITY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x08, 0x02, 0x00, 0x00, 0x00, 0x26, 0x93, 0x09,
    0x29, 0x00, 0x00, 0x00, 0x27, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xB8, 0xA3, 0xA1, 0xA1,
    0xB1, 0xC5, 0x46, 0x23, 0xEA, 0xCE, 0x87, 0x7D, 0x72, 0x0C, 0x70, 0xD6, 0x1D, 0x0D, 0x0D, 0x06,
    0x38, 0x4B, 0x63, 0x8B, 0x0D, 0x03, 0x9C, 0xA5, 0x11, 0x75, 0x07, 0x00, 0x37, 0xFA, 0x15, 0xB9,
    0x28, 0x80, 0x5F, 0xE7, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn parity_drawings_xml() -> String {
    let wp = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
    let a = "http://schemas.openxmlformats.org/drawingml/2006/main";
    let pic = "http://schemas.openxmlformats.org/drawingml/2006/picture";
    let wps = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
    let mc = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    format!(
        r#"<w:p>
             <w:r>
               <w:drawing>
                 <wp:inline xmlns:wp="{wp}" distT="0" distB="0" distL="0" distR="0">
                   <wp:extent cx="914400" cy="914400"/>
                   <wp:docPr id="1" name="Checkers"/>
                   <a:graphic xmlns:a="{a}">
                     <a:graphicData uri="{pic}">
                       <pic:pic xmlns:pic="{pic}">
                         <pic:nvPicPr><pic:cNvPr id="0" name="img.png"/><pic:cNvPicPr/></pic:nvPicPr>
                         <pic:blipFill><a:blip r:embed="rImg1"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>
                         <pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>
                       </pic:pic>
                     </a:graphicData>
                   </a:graphic>
                 </wp:inline>
               </w:drawing>
             </w:r>
             <w:r>
               <mc:AlternateContent xmlns:mc="{mc}">
                 <mc:Choice Requires="wps">
                   <w:drawing>
                     <wp:inline xmlns:wp="{wp}" distT="0" distB="0" distL="0" distR="0">
                       <wp:extent cx="1828800" cy="685800"/>
                       <wp:docPr id="2" name="GradRect"/>
                       <a:graphic xmlns:a="{a}">
                         <a:graphicData uri="{wps}">
                           <wps:wsp xmlns:wps="{wps}">
                             <wps:spPr>
                               <a:xfrm><a:off x="0" y="0"/><a:ext cx="1828800" cy="685800"/></a:xfrm>
                               <a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom>
                               <a:gradFill>
                                 <a:gsLst>
                                   <a:gs pos="0"><a:srgbClr val="1F4E79"/></a:gs>
                                   <a:gs pos="50000"><a:srgbClr val="5B9BD5"/></a:gs>
                                   <a:gs pos="100000"><a:srgbClr val="ED7D31"/></a:gs>
                                 </a:gsLst>
                                 <a:lin ang="0" scaled="1"/>
                               </a:gradFill>
                               <a:ln w="19050"><a:solidFill><a:srgbClr val="262626"/></a:solidFill></a:ln>
                             </wps:spPr>
                           </wps:wsp>
                         </a:graphicData>
                       </a:graphic>
                     </wp:inline>
                   </w:drawing>
                 </mc:Choice>
               </mc:AlternateContent>
             </w:r>
           </w:p>"#
    )
}

fn multi_construct_parity_docx() -> Vec<u8> {
    use crate::text_extraction_tests::{ARIMO_RTL_RUN, ARIMO_RUN, CJK_RUN, omml_fraction_xml};

    let drawings = parity_drawings_xml();
    let omml = omml_fraction_xml();
    let body = format!(
        r#"<w:p>
             <w:pPr>
               <w:pBdr>
                 <w:top w:val="single" w:sz="12" w:space="4" w:color="1F4E79"/>
                 <w:bottom w:val="double" w:sz="6" w:space="4" w:color="C00000"/>
               </w:pBdr>
               <w:shd w:val="clear" w:fill="EEF4FA"/>
             </w:pPr>
             <w:r><w:rPr>{CARLITO_FONTS}<w:b/><w:color w:val="1F4E79"/><w:u w:val="single"/></w:rPr><w:t>Cross-backend PDF vs PNG parity</w:t></w:r>
           </w:p>
           <w:tbl>
             <w:tblPr>
               <w:tblBorders>
                 <w:top w:val="single" w:sz="8" w:color="2F5597"/>
                 <w:left w:val="single" w:sz="8" w:color="2F5597"/>
                 <w:bottom w:val="single" w:sz="8" w:color="2F5597"/>
                 <w:right w:val="single" w:sz="8" w:color="2F5597"/>
                 <w:insideH w:val="single" w:sz="4" w:color="8FAADC"/>
                 <w:insideV w:val="single" w:sz="4" w:color="8FAADC"/>
               </w:tblBorders>
             </w:tblPr>
             <w:tr>
               <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/><w:shd w:val="clear" w:fill="D9E1F2"/></w:tcPr><w:p><w:r>{CARLITO_RUN}<w:t>Header A</w:t></w:r></w:p></w:tc>
               <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/><w:shd w:val="clear" w:fill="E2EFDA"/></w:tcPr><w:p><w:r>{CARLITO_RUN}<w:t>Header B</w:t></w:r></w:p></w:tc>
               <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/><w:shd w:val="clear" w:fill="FFF2CC"/></w:tcPr><w:p><w:r>{CARLITO_RUN}<w:t>Header C</w:t></w:r></w:p></w:tc>
             </w:tr>
             <w:tr>
               <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/></w:tcPr><w:p><w:r>{CARLITO_RUN}<w:t>Value 1</w:t></w:r></w:p></w:tc>
               <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/></w:tcPr><w:p><w:r>{CARLITO_RUN}<w:t>Value 2</w:t></w:r></w:p></w:tc>
               <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/></w:tcPr><w:p><w:r>{CARLITO_RUN}<w:t>Value 3</w:t></w:r></w:p></w:tc>
             </w:tr>
           </w:tbl>
           {drawings}
           <w:p><w:pPr><w:bidi/></w:pPr><w:r>{ARIMO_RTL_RUN}<w:t xml:space="preserve">مرحبا </w:t></w:r><w:r>{ARIMO_RUN}<w:t>World 2026</w:t></w:r><w:r>{ARIMO_RTL_RUN}<w:t xml:space="preserve"> عالم — שלום</w:t></w:r></w:p>
           <w:p><w:r>{CJK_RUN}<w:t>中文档排版测试 2026 日本語テスト 한국어문서。</w:t></w:r></w:p>
           <w:p>
             <w:r>{CARLITO_RUN}<w:t xml:space="preserve">Math: </w:t></w:r>
             {omml}
           </w:p>"#
    );
    testing::docx(&body)
        .plain_styles()
        .relationship("word/document.xml", "rImg1", "image", "media/image1.png")
        .part("word/media/image1.png", PARITY_PNG.to_vec())
        .zip()
        .unwrap()
}

/// Locks `Document::write_pdf` (rasterized with unhinted `hayro`) against direct `f-office-raster`
/// PNG rendering across text, borders, shading, tables, embedded PNG pictures, gradient shapes,
/// RTL/BiDi, CJK, and OMML equations.
#[test]
fn multi_construct_pdf_matches_direct_raster_at_high_similarity() {
    let fonts = crate::text_extraction_tests::shared_fonts();
    let docx = multi_construct_parity_docx();
    let doc = Document::open(&docx, fonts, &Options::default())
        .unwrap()
        .value;
    let pdf = doc.write_pdf().unwrap().value;
    let plain = RenderSettings {
        hinting: false,
        glyph_caching: false,
        ..RenderSettings::default()
    };
    let from_pdf = draw_pdf(&pdf, plain);
    assert_eq!(from_pdf.len(), doc.page_count());
    for (page_idx, (page, pdf_img)) in doc.pages().iter().zip(&from_pdf).enumerate() {
        let raster = f_office_raster::render_page(page, doc.fonts(), DPI)
            .unwrap()
            .value;
        let ink_pixels = raster
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] != 255 || px[1] != 255 || px[2] != 255)
            .count();
        assert!(
            ink_pixels > 5_000,
            "page {} rendered too little ink: {ink_pixels}",
            page_idx + 1
        );
        let sim = page_similarity(&raster, pdf_img);
        assert!(
            sim >= 0.995,
            "page {} PDF-vs-PNG similarity {sim:.5} < 0.995",
            page_idx + 1
        );
    }
}
