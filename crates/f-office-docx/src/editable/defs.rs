//! On-demand built-in style (`word/styles.xml`), non-colliding list definition
//! (`word/numbering.xml`), and `[Content_Types].xml` synthesis for [`EditableDoc`].

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::Arc;

use f_office_opc::{CONTENT_TYPES_NAMESPACE, Package};
use f_office_xml::{Document, Limits as XmlLimits, NodeId as XmlNodeId};

use super::EditableDoc;
use super::nodes::BuiltInStyle;
use crate::blank::{
    DECLARATION, WORD_TYPE, format_abstract_num, format_style_element, heading_style_content,
    title_style_content,
};
use crate::ns::{STRICT_ALIASES, W};

/// Content type of `word/styles.xml`.
pub(super) const STYLES_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml";
/// Content type of `word/numbering.xml`.
pub(super) const NUMBERING_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";
/// Content type of OPC `.rels` parts.
pub(super) const RELS_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-package.relationships+xml";

/// An optional auxiliary XML part (`word/styles.xml` or `word/numbering.xml`) tracked by
/// [`EditableDoc`] so missing definitions can be synthesized lazily without touching existing
/// parts when nothing is missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AuxXmlPart {
    /// Package part path without leading `/` (e.g. `"word/styles.xml"`).
    pub(crate) part_name: String,
    /// Relative relationship target from the main document part (e.g. `"styles.xml"`).
    pub(crate) rel_target: String,
    /// Current XML bytes (original if untouched, updated if synthesized), or `None` if absent.
    pub(crate) xml: Option<Arc<[u8]>>,
    /// Whether `part_name` already existed as a ZIP entry in the original archive.
    pub(crate) existed_in_package: bool,
    /// Whether the main document's `.rels` already declared a relationship for this role.
    pub(crate) has_rel_in_package: bool,
    /// Whether this part was created or mutated since opening.
    pub(crate) dirty: bool,
    /// How many edits added a definition to this part since opening.
    pub(crate) edits: u64,
}

impl AuxXmlPart {
    /// Inspects `package` for an auxiliary part linked from `main_part` by a relationship type
    /// ending in `rel_suffix` (e.g. `"/styles"`), falling back to a sibling part named
    /// `default_filename` (e.g. `"styles.xml"`) when no relationship exists.
    pub(super) fn load(
        package: &Package,
        main_part: &str,
        rel_suffix: &str,
        default_filename: &str,
    ) -> Self {
        let linked = package.relationships(main_part).ok().and_then(|rels| {
            rels.relationships
                .iter()
                .find(|rel| !rel.external && rel.rel_type.ends_with(rel_suffix))
                .map(|rel| rel.target.clone())
        });
        let (part_name, has_rel_in_package) = match linked {
            Some(target) => (target, true),
            None => (sibling_part_name(main_part, default_filename), false),
        };
        let raw = package.part(&part_name);
        let existed_in_package = raw.is_some();
        let xml = if has_rel_in_package {
            raw.map(Arc::<[u8]>::from)
        } else {
            None
        };
        Self {
            part_name,
            rel_target: default_filename.to_owned(),
            xml,
            existed_in_package,
            has_rel_in_package,
            dirty: false,
            edits: 0,
        }
    }

    /// Puts `xml` in place of the part's bytes, after an edit added a definition to them.
    fn replace(&mut self, xml: String) {
        self.xml = Some(Arc::<[u8]>::from(xml.into_bytes()));
        self.dirty = true;
        self.edits += 1;
    }
}

/// Kind of standard list definition that can be reused or allocated in `word/numbering.xml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListDefKind {
    /// Solid round disc bullet (`w:numFmt="bullet"`, `w:lvlText="•"`).
    BulletDisc,
    /// Standard decimal list (`w:numFmt="decimal"`, `w:lvlText="%1."`, start 1).
    NumberingDecimal,
}

/// Ensures `style` has a `<w:style>` definition in `doc.styles_part`, creating `word/styles.xml`
/// or appending the missing `<w:style>` definition if absent. Existing definitions with the same
/// `w:styleId` are preserved untouched.
pub(super) fn ensure_builtin_style(doc: &mut EditableDoc, style: BuiltInStyle) {
    if style == BuiltInStyle::Normal {
        return;
    }
    let target_id = style.style_id();
    let updated = match doc.styles_part.xml.as_deref() {
        Some(bytes) => {
            let Some(next) = ensure_style_in_existing_xml(bytes, style, target_id) else {
                return;
            };
            next
        }
        None => build_minimal_styles_xml(style),
    };
    doc.styles_part.replace(updated);
    refresh_styles_context(doc);
}

/// Ensures `word/numbering.xml` contains a list definition matching `kind`, reusing an existing
/// non-overridden `w:num` only if its level-0 definition matches `kind`, and otherwise allocating
/// fresh non-colliding `abstractNumId` and `numId` values while preserving all existing lists.
pub(super) fn ensure_list_definition(doc: &mut EditableDoc, kind: ListDefKind) -> u32 {
    if let Some(bytes) = doc.numbering_part.xml.as_deref() {
        let inspection = inspect_numbering_xml(bytes, kind);
        if let Some(existing_num_id) = inspection.matching_num {
            return existing_num_id;
        }
        let new_abstract_id = inspection.next_abstract;
        let new_num_id = inspection.next_num;
        let updated = splice_list_into_numbering_xml(bytes, new_abstract_id, new_num_id, kind);
        doc.numbering_part.replace(updated);
        refresh_numbering_context(doc);
        return new_num_id;
    }
    let new_xml = build_minimal_numbering_xml(0, 1, kind);
    doc.numbering_part.replace(new_xml);
    refresh_numbering_context(doc);
    1
}

/// Updates `[Content_Types].xml` by adding any missing `<Default>` / `<Override>` entries for
/// newly added parts and, when `need_rels_default` is true, a `<Default Extension="rels" .../>`
/// if absent. Returns `None` when `[Content_Types].xml` already declares every required entry.
pub(super) fn update_content_types_xml(
    raw_bytes: Option<&[u8]>,
    extra_defaults: &[(&str, &str)],
    overrides: &[(&str, &str)],
    need_rels_default: bool,
) -> Option<(Vec<u8>, bool)> {
    if extra_defaults.is_empty() && overrides.is_empty() && !need_rels_default {
        return None;
    }
    let Some(bytes) = raw_bytes else {
        return Some((
            build_fresh_content_types(extra_defaults, overrides, need_rels_default).into_bytes(),
            true,
        ));
    };
    let raw = std::str::from_utf8(bytes).ok()?;
    let doc = Document::parse_with_aliases(bytes, &XmlLimits::default(), STRICT_ALIASES).ok()?;
    let root = doc.root().ok()?;

    let (existing_defaults, existing_overrides) = existing_content_types(&doc, root);
    let additions = format_missing_content_types(
        &existing_defaults,
        &existing_overrides,
        extra_defaults,
        overrides,
        need_rels_default,
    );
    if additions.is_empty() {
        return None;
    }
    let (prefix, suffix) = split_before_root_close(&doc, raw, root)?;
    Some((format!("{prefix}{additions}{suffix}").into_bytes(), false))
}

fn existing_content_types(doc: &Document, root: XmlNodeId) -> (HashSet<String>, HashSet<String>) {
    let mut defaults = HashSet::new();
    let mut overrides = HashSet::new();
    for child in doc.child_elements(root) {
        let Some(el) = doc.element(child) else {
            continue;
        };
        if el.name.local == "Default"
            && let Some(ext) = doc.attribute(child, None, "Extension")
        {
            defaults.insert(ext.to_ascii_lowercase());
        } else if el.name.local == "Override"
            && let Some(part) = doc.attribute(child, None, "PartName")
        {
            overrides.insert(normalize_part_name(part));
        }
    }
    (defaults, overrides)
}

fn format_missing_content_types(
    existing_defaults: &HashSet<String>,
    existing_overrides: &HashSet<String>,
    extra_defaults: &[(&str, &str)],
    overrides: &[(&str, &str)],
    need_rels_default: bool,
) -> String {
    let mut additions = String::new();
    let mut seen_defaults: HashSet<String> = existing_defaults.clone();
    if need_rels_default && seen_defaults.insert("rels".to_owned()) {
        let _ = write!(
            additions,
            r#"<Default Extension="rels" ContentType="{RELS_CONTENT_TYPE}"/>"#
        );
    }
    for &(ext, content_type) in extra_defaults {
        let lower = ext.to_ascii_lowercase();
        if seen_defaults.insert(lower) {
            let _ = write!(
                additions,
                r#"<Default Extension="{ext}" ContentType="{content_type}"/>"#
            );
        }
    }
    for &(part_name, content_type) in overrides {
        let normalized = normalize_part_name(part_name);
        if existing_overrides.contains(&normalized) {
            continue;
        }
        let part_attr = part_name.trim_start_matches('/');
        let _ = write!(
            additions,
            r#"<Override PartName="/{part_attr}" ContentType="{content_type}"/>"#
        );
    }
    additions
}

/// Inserts a missing built-in `<w:style>` (plus `Normal` if absent) into an existing `styles.xml`.
/// Returns `None` if `target_id` is already defined.
fn ensure_style_in_existing_xml(
    bytes: &[u8],
    style: BuiltInStyle,
    target_id: &str,
) -> Option<String> {
    let Ok(raw) = std::str::from_utf8(bytes) else {
        return Some(build_minimal_styles_xml(style));
    };
    let Ok(doc) = Document::parse_with_aliases(bytes, &XmlLimits::default(), STRICT_ALIASES) else {
        return Some(build_minimal_styles_xml(style));
    };
    let Ok(root) = doc.root() else {
        return Some(build_minimal_styles_xml(style));
    };

    let mut has_target = false;
    let mut has_normal = false;
    let mut has_default_paragraph = false;
    for child in doc.child_elements(root) {
        if !doc.is(child, W, "style") {
            continue;
        }
        if let Some(id) = doc.attribute(child, Some(W), "styleId") {
            if id == target_id {
                has_target = true;
            }
            if id == "Normal" {
                has_normal = true;
            }
        }
        let is_para = doc
            .attribute(child, Some(W), "type")
            .is_none_or(|t| t == "paragraph");
        if is_para && crate::styles::is_default(&doc, child) {
            has_default_paragraph = true;
        }
    }
    if has_target {
        return None;
    }

    let ns_attr = w_namespace_attr_for_root(&doc, raw, root);
    let mut additions = String::new();
    if !has_normal {
        additions.push_str(&format_style_element(
            "paragraph",
            "Normal",
            "Normal",
            !has_default_paragraph,
            ns_attr,
            "<w:qFormat/>",
        ));
    }
    additions.push_str(&builtin_style_xml(style, ns_attr));

    if let Some((prefix, suffix)) = split_before_root_close(&doc, raw, root) {
        Some(format!("{prefix}{additions}{suffix}"))
    } else {
        Some(build_minimal_styles_xml(style))
    }
}

/// Builds a minimal XSD-valid `word/styles.xml` defining `Normal` and `style` without injecting
/// `<w:docDefaults>` that could alter untouched paragraphs.
fn build_minimal_styles_xml(style: BuiltInStyle) -> String {
    let normal = format_style_element("paragraph", "Normal", "Normal", true, "", "<w:qFormat/>");
    let target = builtin_style_xml(style, "");
    format!(r#"{DECLARATION}<w:styles xmlns:w="{W}">{normal}{target}</w:styles>"#)
}

/// Formats the `<w:style>` definition for a non-`Normal` [`BuiltInStyle`].
fn builtin_style_xml(style: BuiltInStyle, ns_attr: &str) -> String {
    match style {
        BuiltInStyle::Normal => format_style_element(
            "paragraph",
            "Normal",
            "Normal",
            false,
            ns_attr,
            "<w:qFormat/>",
        ),
        BuiltInStyle::Title => format_style_element(
            "paragraph",
            "Title",
            "Title",
            false,
            ns_attr,
            title_style_content(),
        ),
        BuiltInStyle::Subtitle => format_style_element(
            "paragraph",
            "Subtitle",
            "Subtitle",
            false,
            ns_attr,
            r#"<w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="11"/><w:qFormat/><w:pPr><w:spacing w:after="160"/></w:pPr><w:rPr><w:sz w:val="28"/><w:szCs w:val="28"/></w:rPr>"#,
        ),
        BuiltInStyle::Heading1 => heading_xml("1", "0", "32", ns_attr),
        BuiltInStyle::Heading2 => heading_xml("2", "1", "26", ns_attr),
        BuiltInStyle::Heading3 => heading_xml("3", "2", "24", ns_attr),
        BuiltInStyle::Heading4 => heading_xml("4", "3", "22", ns_attr),
        BuiltInStyle::Heading5 => heading_xml("5", "4", "22", ns_attr),
        BuiltInStyle::Heading6 => heading_xml("6", "5", "20", ns_attr),
        BuiltInStyle::ListBullet => format_style_element(
            "paragraph",
            "ListBullet",
            "List Bullet",
            false,
            ns_attr,
            r#"<w:basedOn w:val="Normal"/><w:uiPriority w:val="34"/><w:qFormat/><w:pPr><w:ind w:left="720" w:hanging="360"/><w:contextualSpacing/></w:pPr>"#,
        ),
    }
}

fn heading_xml(level: &str, outline: &str, size: &str, ns_attr: &str) -> String {
    format_style_element(
        "paragraph",
        &format!("Heading{level}"),
        &format!("heading {level}"),
        false,
        ns_attr,
        &heading_style_content(outline, size),
    )
}

/// Summary of an existing `word/numbering.xml` part for non-colliding list reuse/allocation.
struct NumberingInspection {
    matching_num: Option<u32>,
    next_abstract: u32,
    next_num: u32,
}

fn inspect_numbering_xml(bytes: &[u8], kind: ListDefKind) -> NumberingInspection {
    let fallback = NumberingInspection {
        matching_num: None,
        next_abstract: 0,
        next_num: 1,
    };
    let Ok(doc) = Document::parse_with_aliases(bytes, &XmlLimits::default(), STRICT_ALIASES) else {
        return fallback;
    };
    let Ok(root) = doc.root() else {
        return fallback;
    };

    let mut max_abstract: i64 = -1;
    let mut matching_abstracts: HashMap<String, bool> = HashMap::new();
    for child in doc.child_elements(root) {
        if !doc.is(child, W, "abstractNum") {
            continue;
        }
        let Some(raw_id) = doc.attribute(child, Some(W), "abstractNumId") else {
            continue;
        };
        if let Ok(parsed) = raw_id.trim().parse::<i64>() {
            max_abstract = max_abstract.max(parsed);
        }
        matching_abstracts.insert(
            raw_id.trim().to_owned(),
            abstract_num_matches(&doc, child, kind),
        );
    }

    let mut max_num: i64 = 0;
    let mut matching_num_id: Option<u32> = None;
    for child in doc.child_elements(root) {
        if !doc.is(child, W, "num") {
            continue;
        }
        let Some(raw_id) = doc.attribute(child, Some(W), "numId") else {
            continue;
        };
        let parsed = raw_id.trim().parse::<i64>().ok();
        if let Some(id) = parsed {
            max_num = max_num.max(id);
        }
        let Some(num_id) = parsed.and_then(|v| (v >= 1).then(|| u32::try_from(v).ok()).flatten())
        else {
            continue;
        };
        let has_override = doc
            .child_elements(child)
            .any(|sub| doc.is(sub, W, "lvlOverride"));
        if has_override {
            continue;
        }
        let abs_id = doc
            .child(child, W, "abstractNumId")
            .and_then(|n| doc.attribute(n, Some(W), "val"))
            .map(str::trim);
        if abs_id.is_some_and(|id| matching_abstracts.get(id).copied().unwrap_or(false)) {
            matching_num_id = Some(matching_num_id.map_or(num_id, |prev| prev.min(num_id)));
        }
    }

    let next_abstract = u32::try_from(max_abstract.saturating_add(1).max(0)).unwrap_or(0);
    let next_num = u32::try_from(max_num.saturating_add(1).max(1)).unwrap_or(1);
    NumberingInspection {
        matching_num: matching_num_id,
        next_abstract,
        next_num,
    }
}

/// Checks whether `<w:abstractNum>`'s level-0 definition matches `kind`.
fn abstract_num_matches(doc: &Document, abs: XmlNodeId, kind: ListDefKind) -> bool {
    let Some(lvl0) = doc
        .child_elements(abs)
        .find(|&n| doc.is(n, W, "lvl") && doc.attribute(n, Some(W), "ilvl") == Some("0"))
    else {
        return false;
    };
    if doc.child(lvl0, W, "lvlPicBulletId").is_some() {
        return false;
    }
    let num_fmt = doc
        .child(lvl0, W, "numFmt")
        .and_then(|n| doc.attribute(n, Some(W), "val"));
    let lvl_text = doc
        .child(lvl0, W, "lvlText")
        .and_then(|n| doc.attribute(n, Some(W), "val"));
    match kind {
        ListDefKind::BulletDisc => num_fmt == Some("bullet") && lvl_text == Some("\u{2022}"),
        ListDefKind::NumberingDecimal => {
            let start_ok = doc
                .child(lvl0, W, "start")
                .and_then(|n| doc.attribute(n, Some(W), "val"))
                .is_none_or(|v| v.trim() == "1");
            num_fmt == Some("decimal") && lvl_text == Some("%1.") && start_ok
        }
    }
}

/// Splices `<w:abstractNum>` (strictly before any `<w:num>` or `<w:numIdMacAtCleanup>`) and
/// `<w:num>` (before `<w:numIdMacAtCleanup>` or `</w:numbering>`) into an existing
/// `word/numbering.xml`, maintaining strict `CT_Numbering` XSD child order.
fn splice_list_into_numbering_xml(
    bytes: &[u8],
    abstract_id: u32,
    num_id: u32,
    kind: ListDefKind,
) -> String {
    let Ok(raw) = std::str::from_utf8(bytes) else {
        return build_minimal_numbering_xml(abstract_id, num_id, kind);
    };
    let Ok(doc) = Document::parse_with_aliases(bytes, &XmlLimits::default(), STRICT_ALIASES) else {
        return build_minimal_numbering_xml(abstract_id, num_id, kind);
    };
    let Ok(root) = doc.root() else {
        return build_minimal_numbering_xml(abstract_id, num_id, kind);
    };
    let ns_attr = w_namespace_attr_for_root(&doc, raw, root);
    let is_bullet = kind == ListDefKind::BulletDisc;
    let abs_xml = format_abstract_num(abstract_id, is_bullet, ns_attr);
    let num_xml = format!(
        r#"<w:num{ns_attr} w:numId="{num_id}"><w:abstractNumId w:val="{abstract_id}"/></w:num>"#
    );

    let Ok(whole) = doc.span(root) else {
        return build_minimal_numbering_xml(abstract_id, num_id, kind);
    };
    let Ok(start_tag) = doc.start_tag_span(root) else {
        return build_minimal_numbering_xml(abstract_id, num_id, kind);
    };
    if raw.get(start_tag).is_some_and(|s| s.ends_with("/>")) {
        if let Some((prefix, suffix)) = split_before_root_close(&doc, raw, root) {
            return format!("{prefix}{abs_xml}{num_xml}{suffix}");
        }
        return build_minimal_numbering_xml(abstract_id, num_id, kind);
    }

    let Some(close_start) = raw.get(..whole.end).and_then(|s| s.rfind("</")) else {
        return build_minimal_numbering_xml(abstract_id, num_id, kind);
    };

    let mut abs_pos = close_start;
    let mut num_pos = close_start;
    for child in doc.child_elements(root) {
        let Ok(span) = doc.span(child) else {
            continue;
        };
        if doc.is(child, W, "num") && abs_pos == close_start {
            abs_pos = span.start;
        } else if doc.is(child, W, "numIdMacAtCleanup") {
            if abs_pos == close_start {
                abs_pos = span.start;
            }
            if num_pos == close_start {
                num_pos = span.start;
            }
            break;
        }
    }

    if abs_pos == num_pos {
        let head = raw.get(..abs_pos).unwrap_or("");
        let tail = raw.get(abs_pos..).unwrap_or("");
        format!("{head}{abs_xml}{num_xml}{tail}")
    } else {
        let head = raw.get(..abs_pos).unwrap_or("");
        let mid = raw.get(abs_pos..num_pos).unwrap_or("");
        let tail = raw.get(num_pos..).unwrap_or("");
        format!("{head}{abs_xml}{mid}{num_xml}{tail}")
    }
}

/// Builds a fresh XSD-valid `word/numbering.xml` containing a single list definition.
fn build_minimal_numbering_xml(abstract_id: u32, num_id: u32, kind: ListDefKind) -> String {
    let is_bullet = kind == ListDefKind::BulletDisc;
    let abs_xml = format_abstract_num(abstract_id, is_bullet, "");
    format!(
        r#"{DECLARATION}<w:numbering xmlns:w="{W}">{abs_xml}<w:num w:numId="{num_id}"><w:abstractNumId w:val="{abstract_id}"/></w:num></w:numbering>"#
    )
}

/// Rebuilds `doc.style_context.styles` from `doc.styles_part.xml` so `selection_format()` and
/// style resolution immediately reflect newly synthesized built-in styles.
fn refresh_styles_context(doc: &mut EditableDoc) {
    let Some(bytes) = doc.styles_part.xml.as_deref() else {
        return;
    };
    let Ok(profile) = crate::Options::default().profile() else {
        return;
    };
    let Ok(parsed) = Document::parse_with_aliases(bytes, &XmlLimits::default(), STRICT_ALIASES)
    else {
        return;
    };
    let Ok(root) = parsed.root() else {
        return;
    };
    let reader_settings = profile.reader_settings();
    let mut warnings = crate::Warnings::new();
    let ids = crate::body::ParagraphIds::default();
    let mut reading = crate::parts::Reading::new(&mut warnings, &ids, reader_settings);
    reading.colors = doc.style_context.theme.shapes.colors;
    let mut styles = crate::parts::read_with(
        &parsed,
        (doc.styles_part.part_name.as_str(), root),
        &mut reading,
        crate::styles::Styles::read,
    );
    let template_styles = doc.style_context.template_styles;
    reading
        .settings
        .link_template_styles(template_styles, &mut styles);
    reading.settings.refer_paragraphs(&mut styles);
    reading.settings.refer_runs(&mut styles);
    Rc::make_mut(&mut doc.style_context).styles = styles;
}

/// Rebuilds `doc.style_context.numbering` from `doc.numbering_part.xml` so `selection_format()`
/// immediately reflects newly allocated lists.
fn refresh_numbering_context(doc: &mut EditableDoc) {
    let Some(bytes) = doc.numbering_part.xml.as_deref() else {
        return;
    };
    let Ok(profile) = crate::Options::default().profile() else {
        return;
    };
    let Ok(parsed) = Document::parse_with_aliases(bytes, &XmlLimits::default(), STRICT_ALIASES)
    else {
        return;
    };
    let Ok(root) = parsed.root() else {
        return;
    };
    let reader_settings = profile.reader_settings();
    let mut warnings = crate::Warnings::new();
    let ids = crate::body::ParagraphIds::default();
    let mut reading = crate::parts::Reading::new(&mut warnings, &ids, reader_settings);
    let numbering = crate::parts::read_with(
        &parsed,
        (doc.numbering_part.part_name.as_str(), root),
        &mut reading,
        |reader, node| crate::numbering::Numbering::read(reader, node, reader_settings),
    );
    Rc::make_mut(&mut doc.style_context).numbering = numbering;
}

/// Computes a sibling part name in the same directory as `main_part` (e.g. `"word/document.xml"`
/// + `"styles.xml"` -> `"word/styles.xml"`).
fn sibling_part_name(main_part: &str, filename: &str) -> String {
    if let Some((dir, _)) = main_part.rsplit_once('/') {
        format!("{dir}/{filename}")
    } else {
        filename.to_owned()
    }
}

fn normalize_part_name(part: &str) -> String {
    part.trim_start_matches('/').to_ascii_lowercase()
}

/// Returns `r#" xmlns:w="...""#` if the XML root does not bind the `w` namespace prefix, or `""`
/// when `xmlns:w=` is already present on the root element.
fn w_namespace_attr_for_root(doc: &Document, raw: &str, root: XmlNodeId) -> &'static str {
    let has_w = doc
        .start_tag_span(root)
        .ok()
        .and_then(|span| raw.get(span))
        .is_some_and(|tag| tag.contains("xmlns:w="));
    if has_w {
        ""
    } else {
        r#" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#
    }
}

/// Splits `raw` right before the closing tag of `root`, expanding a self-closing root `<tag .../>`
/// into `<tag ...>` and `</tag>`.
pub(super) fn split_before_root_close(
    doc: &Document,
    raw: &str,
    root: XmlNodeId,
) -> Option<(String, String)> {
    let whole = doc.span(root).ok()?;
    let start_tag = doc.start_tag_span(root).ok()?;
    let start_slice = raw.get(start_tag.clone())?;
    if start_slice.ends_with("/>") {
        let open_end = start_tag.end.checked_sub(2)?;
        let tag_name = raw
            .get(start_tag.start + 1..open_end)?
            .split(|c: char| c.is_ascii_whitespace())
            .next()?;
        let prefix = format!("{}>", raw.get(..open_end)?);
        let suffix = format!("</{tag_name}>{}", raw.get(whole.end..)?);
        Some((prefix, suffix))
    } else {
        let close_start = raw.get(..whole.end)?.rfind("</")?;
        Some((
            raw.get(..close_start)?.to_owned(),
            raw.get(close_start..)?.to_owned(),
        ))
    }
}

fn build_fresh_content_types(
    extra_defaults: &[(&str, &str)],
    overrides: &[(&str, &str)],
    need_rels_default: bool,
) -> String {
    let mut entries = String::new();
    let mut seen_defaults = HashSet::new();
    if need_rels_default && seen_defaults.insert("rels".to_owned()) {
        let _ = write!(
            entries,
            r#"<Default Extension="rels" ContentType="{RELS_CONTENT_TYPE}"/>"#
        );
    }
    seen_defaults.insert("xml".to_owned());
    entries.push_str(r#"<Default Extension="xml" ContentType="application/xml"/>"#);
    for &(ext, content_type) in extra_defaults {
        if seen_defaults.insert(ext.to_ascii_lowercase()) {
            let _ = write!(
                entries,
                r#"<Default Extension="{ext}" ContentType="{content_type}"/>"#
            );
        }
    }
    let _ = write!(
        entries,
        r#"<Override PartName="/word/document.xml" ContentType="{WORD_TYPE}.document.main+xml"/>"#
    );
    for &(part_name, content_type) in overrides {
        let part_attr = part_name.trim_start_matches('/');
        let _ = write!(
            entries,
            r#"<Override PartName="/{part_attr}" ContentType="{content_type}"/>"#
        );
    }
    format!(r#"{DECLARATION}<Types xmlns="{CONTENT_TYPES_NAMESPACE}">{entries}</Types>"#)
}
