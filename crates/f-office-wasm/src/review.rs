//! Review inspection serialization, atomic edit application, and DOCX-to-DOCX redlining for
//! the WebAssembly bindings.
//!
//! All logic delegates directly to `f_office` (`Document::revisions`, `Document::comments`,
//! `edit::parse`, `edit::apply`, and `redline`).

use f_office::edit::{At, EditLimits, EditOptions, ListContext, TrackChanges};
use f_office::{
    CommentInfo, Document as EngineDocument, FontDatabase, MarkupMode, Options, PageBox, Revision,
    Target,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;

/// The result of `apply_edits` or `redline`: the updated DOCX package bytes and any distinct
/// warning messages emitted during patching.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditedDocx {
    /// The updated DOCX package bytes.
    pub docx: Vec<u8>,
    /// Distinct warnings emitted while applying edits.
    pub warnings: Vec<String>,
}

/// Parses a markup mode name (`"no-markup"` / `"none"`, `"simple-markup"` / `"simple"`,
/// `"all-markup"` / `"all"`, `"original"`).
///
/// # Errors
///
/// Returns [`Error::MarkupMode`] when `mode` is not one of the supported names.
pub fn parse_markup_mode(mode: &str) -> Result<MarkupMode, Error> {
    match mode {
        "no-markup" | "none" => Ok(MarkupMode::NoMarkup),
        "simple-markup" | "simple" => Ok(MarkupMode::SimpleMarkup),
        "all-markup" | "all" => Ok(MarkupMode::AllMarkup),
        "original" => Ok(MarkupMode::Original),
        other => Err(Error::MarkupMode(other.to_owned())),
    }
}

/// Serializes one [`PageBox`] to JSON in typographic points (`1/72 in`) from top-left.
fn page_box_json(page_box: &PageBox) -> Value {
    json!({
        "page": page_box.page,
        "left": page_box.x.points_f64(),
        "top": page_box.y.points_f64(),
        "width": page_box.width.points_f64(),
        "height": page_box.height.points_f64(),
    })
}

/// Serializes tracked revisions to JSON for JavaScript callers.
#[must_use]
pub fn revisions_json(revisions: &[Revision]) -> Value {
    let items: Vec<Value> = revisions
        .iter()
        .map(|rev| {
            let boxes: Vec<Value> = rev.boxes.iter().map(page_box_json).collect();
            json!({
                "id": rev.id,
                "kind": rev.kind.name(),
                "author": rev.author,
                "date": rev.date,
                "address": rev.address.as_ref().map(ToString::to_string),
                "text": rev.text,
                "boxes": boxes,
            })
        })
        .collect();
    Value::Array(items)
}

/// Serializes threaded comments to JSON for JavaScript callers.
#[must_use]
pub fn comments_json(comments: &[CommentInfo]) -> Value {
    let items: Vec<Value> = comments
        .iter()
        .map(|comment| {
            let boxes: Vec<Value> = comment.boxes.iter().map(page_box_json).collect();
            json!({
                "id": comment.id,
                "parentId": comment.parent_id,
                "author": comment.author,
                "initials": comment.initials,
                "date": comment.date,
                "text": comment.text,
                "resolved": comment.resolved,
                "anchorAddress": comment.anchor_address.as_ref().map(ToString::to_string),
                "anchorText": comment.anchor_text,
                "boxes": boxes,
            })
        })
        .collect();
    Value::Array(items)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsTrackChanges {
    author: String,
    date: Option<String>,
    #[serde(default)]
    enable_in_settings: bool,
}

/// Applies an atomic JSON edit list (bare array or `{ "track_changes", "edits" }` envelope) to
/// `docx`, optionally overriding tracked-changes settings and default comment author.
///
/// # Errors
///
/// Returns [`Error::Edit`] when the JSON edit list or tracked-changes options cannot be parsed or
/// any operation fails to apply.
pub fn apply_edits(
    docx: &[u8],
    edits_json: &str,
    author: Option<&str>,
    track_changes_json: Option<&str>,
) -> Result<EditedDocx, Error> {
    let limits = EditLimits::default();
    let no_file = |path: &str| {
        Err(format!(
            "file payloads ({path:?}) are not supported in stateless WASM applyEdits"
        ))
    };
    let list_context = ListContext {
        author,
        date: None,
        read_file: &no_file,
    };
    let parsed = f_office::edit::parse(edits_json.as_bytes(), &limits, &list_context)
        .map_err(|err| Error::Edit(f_office::error_chain(&err)))?;
    let track_override = parse_track_override(track_changes_json)?;
    let mut edit_options = EditOptions::with_limits(limits);
    edit_options.track_changes = track_override.or(parsed.track_changes);
    let needs_blocks = parsed
        .operations
        .iter()
        .any(|op| matches!(op.at, Some(At::Address(_))));
    let opened = if needs_blocks {
        Some(
            EngineDocument::open(docx, &FontDatabase::default(), &Options::default())
                .map_err(Error::Docx)?,
        )
    } else {
        None
    };
    let blocks = opened
        .as_ref()
        .map_or(&[][..], |doc| doc.value.text_blocks());
    let edited = f_office::edit::apply(
        docx,
        blocks,
        &parsed.operations,
        Target::default(),
        &edit_options,
    )
    .map_err(|err| Error::Edit(f_office::error_chain(&err)))?;
    let warnings = edited
        .warnings
        .iter()
        .map(|(warning, _)| warning.to_string())
        .collect();
    Ok(EditedDocx {
        docx: edited.value.docx,
        warnings,
    })
}

fn parse_track_override(track_changes_json: Option<&str>) -> Result<Option<TrackChanges>, Error> {
    let Some(raw) = track_changes_json else {
        return Ok(None);
    };
    let parsed: JsTrackChanges =
        serde_json::from_str(raw).map_err(|err| Error::Edit(format!("trackChanges: {err}")))?;
    let mut track = TrackChanges::new(parsed.author);
    track.date = parsed.date;
    track.enable_in_settings = parsed.enable_in_settings;
    Ok(Some(track))
}

/// Computes a deterministic tracked-change redline DOCX from `original_docx` to `revised_docx`.
///
/// # Errors
///
/// Returns [`Error::Redline`] when either package cannot be read or diffing fails.
pub fn redline(
    original_docx: &[u8],
    revised_docx: &[u8],
    author: &str,
    date: Option<&str>,
    enable_in_settings: bool,
) -> Result<EditedDocx, Error> {
    let mut track = TrackChanges::new(author.to_owned());
    track.date = date.map(str::to_owned);
    track.enable_in_settings = enable_in_settings;
    let edited = f_office::redline(original_docx, revised_docx, &track, EditLimits::default())
        .map_err(|err| Error::Redline(f_office::error_chain(&err)))?;
    let warnings = edited
        .warnings
        .iter()
        .map(|(warning, _)| warning.to_string())
        .collect();
    Ok(EditedDocx {
        docx: edited.value.docx,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::{apply_edits, comments_json, parse_markup_mode, redline, revisions_json};
    use crate::Renderer;
    use crate::options::OpenOptions;
    use crate::testing::CARLITO;

    #[test]
    fn markup_mode_parses_canonical_and_short_names() {
        for valid in [
            "no-markup",
            "none",
            "simple-markup",
            "simple",
            "all-markup",
            "all",
            "original",
        ] {
            assert!(parse_markup_mode(valid).is_ok(), "{valid}");
        }
        assert!(parse_markup_mode("bogus").is_err());
    }

    fn test_docx(paragraph_text: &str) -> Vec<u8> {
        let blank = f_office::blank_document(&f_office::BlankDocument::default()).unwrap();
        let add = format!(
            r#"[{{"op": "add", "at": "p1", "pos": "append", "value": "<w:r><w:t>{paragraph_text}</w:t></w:r>"}}]"#
        );
        apply_edits(&blank, &add, None, None).unwrap().docx
    }

    fn build_commented_redline() -> Vec<u8> {
        let v1 = test_docx("Payment is due within 30 days of invoice.");
        let v2 = test_docx("Payment is due within 45 business days of invoice.");
        let redlined = redline(&v1, &v2, "Alice", Some("2026-12-07T09:00:00Z"), true).unwrap();
        let edits = r#"[{"op": "add", "at": "p1", "text": "45 business", "comment": {"author": "Bob", "value": "Confirm term."}}]"#;
        apply_edits(&redlined.docx, edits, None, None).unwrap().docx
    }

    #[test]
    fn apply_edits_and_redline_round_trip_with_revisions_and_comments() {
        let commented = build_commented_redline();
        let mut renderer = Renderer::new();
        renderer.add_font(CARLITO).unwrap();
        let opts = OpenOptions {
            markup_mode: Some("all-markup".to_owned()),
            ..OpenOptions::default()
        }
        .into_options()
        .unwrap();
        let opened = renderer.open_docx(&commented, &opts).unwrap();

        assert_eq!(revisions_json(opened.revisions())[0]["author"], "Alice");
        assert_eq!(comments_json(opened.comments())[0]["author"], "Bob");
        assert!(opened.write_pdf().unwrap().value.starts_with(b"%PDF-"));
    }

    #[test]
    fn apply_edits_accept_all_clears_revisions() {
        let commented = build_commented_redline();
        let mut renderer = Renderer::new();
        renderer.add_font(CARLITO).unwrap();
        let accepted = apply_edits(
            &commented,
            r#"[{"op": "accept", "at": "revisions"}]"#,
            None,
            None,
        )
        .unwrap();
        let clean = renderer
            .open_docx(
                &accepted.docx,
                &OpenOptions::default().into_options().unwrap(),
            )
            .unwrap();
        assert_eq!(clean.revisions(), &[]);
        assert!(clean.to_plain_text().contains("45 business days"));
    }
}
