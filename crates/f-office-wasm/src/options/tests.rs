//! Tests for typed `OpenOptions` parsing and per-document `installedFonts` isolation.

use std::io;
use std::sync::Arc;

use f_office::{DateTime, Limits, MarkupMode, Options, RandomAccessRead, Target};

use super::{LimitProfile, OpenOptions, options_from_json};
use crate::document::{Error, Renderer};
use crate::testing::{CARLITO, TWO_PAGES, docx};

#[derive(Debug)]
struct VecSource(Vec<u8>);

impl RandomAccessRead for VecSource {
    fn len(&self) -> u64 {
        u64::try_from(self.0.len()).unwrap_or(u64::MAX)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let Ok(start) = usize::try_from(offset) else {
            return Ok(0);
        };
        let Some(rest) = self.0.get(start..) else {
            return Ok(0);
        };
        let n = rest.len().min(buf.len());
        if let (Some(src), Some(dst)) = (rest.get(..n), buf.get_mut(..n)) {
            dst.copy_from_slice(src);
        }
        Ok(n)
    }
}

#[test]
fn parses_default_open_options_json() {
    assert_eq!(options_from_json(None), Ok(Options::default()));
    assert_eq!(options_from_json(Some("{}")), Ok(Options::default()));
}

#[test]
fn parses_full_open_options_json() {
    let json = format!(
        r#"{{
        "target": "{}",
        "now": "2026-12-13T10:20:30Z",
        "limits": "mobile",
        "markupMode": "all-markup",
        "installedFonts": ["Carlito", "  ", "calibri"]
    }}"#,
        Target::default(),
    );
    let parsed = OpenOptions::from_json(Some(&json)).unwrap();
    assert_eq!(parsed.limits, Some(LimitProfile::Mobile));
    let opts = parsed.into_options().unwrap();
    assert_eq!(opts.limits, Limits::mobile());
    assert_eq!(opts.markup_mode, MarkupMode::AllMarkup);
    assert_eq!(
        opts.now,
        Some(DateTime {
            year: 2026,
            month: 12,
            day: 13,
            hour: 10,
            minute: 20,
            second: 30,
        })
    );
    assert_eq!(
        opts.configuration.fonts.installed,
        std::collections::BTreeMap::from([
            (String::from("Carlito"), true),
            (String::from("calibri"), true),
        ])
    );
}

#[test]
fn rejects_malformed_json_and_unknown_fields() {
    for bad in [
        "{not json",
        r#"{"installedFont":["Carlito"]}"#,
        r#"{"limits":"turbo"}"#,
        r#"{"installedFonts":"Carlito"}"#,
    ] {
        let err = options_from_json(Some(bad)).unwrap_err();
        assert!(matches!(err, Error::Options(_)), "{bad}: {err}");
        assert!(err.to_string().starts_with("invalid open options: "));
    }
}

#[test]
fn rejects_invalid_typed_option_values() {
    assert!(matches!(
        options_from_json(Some(r#"{"target":"word-99"}"#)),
        Err(Error::Target(_))
    ));
    assert!(matches!(
        options_from_json(Some(r#"{"now":"yesterday"}"#)),
        Err(Error::Time(_))
    ));
    assert!(matches!(
        options_from_json(Some(r#"{"markupMode":"bogus"}"#)),
        Err(Error::MarkupMode(_))
    ));
}

#[test]
fn installed_fonts_are_case_insensitive_and_isolated_per_open() {
    let mut renderer = Renderer::new();
    assert_eq!(renderer.add_font(CARLITO), Ok(1));
    let bytes = docx(&TWO_PAGES.replace("Calibri", "Carlito"));

    // Duplicate spellings and built-in Calibri in another case work cleanly for one open.
    let with_installed = options_from_json(Some(
        r#"{"installedFonts":["Carlito","carlito","calibri",""]}"#,
    ))
    .unwrap();
    let doc = renderer.open_docx(&bytes, &with_installed).unwrap();
    assert_eq!(doc.font_needs(), Vec::<f_office::FontNeed>::new());
    assert!(doc.warnings().is_empty());

    // Opening the same document again without installedFonts restores the default target listing.
    let default_doc = renderer.open_docx(&bytes, &Options::default()).unwrap();
    assert!(
        default_doc
            .font_needs()
            .iter()
            .any(|need| need.family.as_deref() == Some("Carlito"))
    );
}

#[test]
fn fonts_needed_and_source_respect_installed_fonts() {
    // On the default target, Andalus is in the lacking table with Arial as its configured substitute.
    // Marking it installed removes that substitute from `fonts_needed` and `fonts_needed_source`.
    let bytes = docx(&TWO_PAGES.replace("Calibri", "Andalus"));
    let default_needs = Renderer::fonts_needed(&bytes, &Options::default()).unwrap();
    let default_andalus = default_needs
        .iter()
        .find(|need| need.family.as_deref() == Some("Andalus"))
        .expect("Andalus need under default options");
    assert!(
        default_andalus.tried.iter().any(|family| family == "Arial"),
        "without installedFonts, default target includes Arial substitute for Andalus: {default_andalus:?}"
    );

    let with_installed =
        options_from_json(Some(r#"{"installedFonts":["andalus","Calibri"]}"#)).unwrap();
    let custom_needs = Renderer::fonts_needed(&bytes, &with_installed).unwrap();
    let custom_andalus = custom_needs
        .iter()
        .find(|need| need.family.as_deref() == Some("Andalus"))
        .expect("Andalus need with installedFonts");
    assert_eq!(
        custom_andalus.tried.first().map(String::as_str),
        Some("Andalus")
    );
    assert!(
        !custom_andalus.tried.iter().any(|family| family == "Arial"),
        "with installedFonts, default target no longer substitutes Arial for Andalus: {custom_andalus:?}"
    );

    let source_needs =
        Renderer::fonts_needed_source(Arc::new(VecSource(bytes)), &with_installed).unwrap();
    assert_eq!(source_needs, custom_needs);
}
