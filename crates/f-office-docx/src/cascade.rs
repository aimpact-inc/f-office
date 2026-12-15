//! The cascade of the properties of a paragraph and of a run that needs no layout: the document
//! defaults, the table style of the cell, the paragraph style, the list level and the direct
//! properties, and the character style and direct properties of a run. The layout and the reader
//! of the formatting of the blocks share it, so that both give a paragraph the same properties.

use std::num::NonZeroU32;

use crate::body::{Paragraph, Run};
use crate::numbering::Numbering;
use crate::props::{Alignment, ListLevel, ListRef, MarkChange, ParaProps, RunProps};
use crate::quirks::Quirks;
use crate::styles::{Settings, Styles, TableStyle, TableStyleOverride};

/// A list and a level of it, from 0, in which a paragraph counts.
pub(crate) type Counted = Option<(NonZeroU32, usize)>;

/// A paragraph's properties after the cascade, with the run properties that its styles give its
/// text and the list and level that number it.
#[derive(Clone, Debug)]
pub(crate) struct Cascaded {
    /// The paragraph's properties.
    pub(crate) props: ParaProps,
    /// The run properties of its text before a run's own: the document defaults, the table
    /// style and the paragraph style.
    pub(crate) run: RunProps,
    /// The list and the level that number the paragraph, if any.
    pub(crate) list: Counted,
}

/// The properties of a paragraph whose own properties are `own`, in a cell whose table style
/// gives `cell`, after the cascade of `styles`, the levels of the lists of `numbering` and the
/// table rules of `settings`. A list level's paragraph properties come after the paragraph style
/// and before the direct properties.
pub(crate) fn paragraph(
    (styles, settings, numbering): (&Styles, &Settings, &Numbering),
    own: &ParaProps,
    cell: Option<&TableStyle>,
) -> Cascaded {
    let (style_props, run) = styles.paragraph(own.style.as_deref(), cell);
    let mut props = style_props.clone();
    props.apply(own);
    // The list and the level may come from different layers of the cascade.
    let list = props.numbering.and_then(ListRef::id);
    // A paragraph whose level reads as none shows no number and takes no property of its
    // list's levels.
    // quirk: ListLevelReading::ByOctet (src/quirks.rs)
    let ilvl = props.numbering_level.unwrap_or(ListLevel::FIRST).index();
    let numbered = list.zip(ilvl);
    let level = numbered.and_then(|(num_id, ilvl)| numbering.level(num_id, ilvl).cloned());
    if let Some(level) = level {
        // A list that the paragraph names itself puts the level after its styles. A list
        // from its style puts the level right below the style that names it.
        if own.numbering.is_some() {
            props = style_props;
            props.apply(&level.para);
        } else {
            props = styles.paragraph_with_level(own.style.as_deref(), cell, &level.para);
        }
        props.apply(own);
    }
    // A conditional table style region (`w:tblStylePr`) overrides direct default alignment
    // (`left` / `start`) when the paragraph's own style chain sets no `w:jc`.
    if let Some(region_align) = cell.and_then(|cell| cell.region_alignment)
        && own.alignment == Some(Alignment::Start)
        && !styles.paragraph_style_sets_alignment(own.style.as_deref())
    {
        props.alignment = Some(region_align);
    }
    // Before mode 15 without `overrideTableStyleFontSizeAndJustification=1`, a direct
    // `w:pPr/w:rPr/w:sz` matching `w:docDefaults` inside a table cell yields to `Normal`'s
    // font size when neither the table style nor a derived paragraph style sets its own `w:sz`.
    if settings.table_style_override == TableStyleOverride::Off
        && settings.mode_rules.drops_table_mark_default_size()
        && let Some(cell_style) = cell
        && cell_style.run.size.is_none()
        && !styles.template_run_defaults()
        && let Some(default_size) = styles.default_run().size
        && props.mark.size == Some(default_size)
        && !styles.paragraph_style_overrides_normal_size(own.style.as_deref())
    {
        props.mark.size = None;
        if props.mark.size_cs == Some(default_size) {
            props.mark.size_cs = None;
        }
    }
    Cascaded {
        props,
        run,
        list: numbered,
    }
}

/// The properties of `run` over `base`, the run properties of its paragraph: its character
/// style, then its own properties, each of them as the target's quirks read a computed field's
/// value.
pub(crate) fn run(styles: &Styles, quirks: &Quirks, run: &Run, base: &RunProps) -> RunProps {
    let (style, direct) = crate::layout::run_format(quirks, run);
    character(styles, base, style, &direct)
}

/// The properties of text over `base`, the run properties that its paragraph gives it: the
/// character style `style`, then its own properties `own`. A run's text and a paragraph's mark
/// take their properties so.
pub(crate) fn character(
    styles: &Styles,
    base: &RunProps,
    style: Option<&str>,
    own: &RunProps,
) -> RunProps {
    let mut props = base.clone();
    if let Some(style) = style {
        styles.apply_character(&mut props, style);
    }
    props.apply(own);
    props
}

/// The lists in which `paragraph`, numbered by `list` in its new text, counts: in the new text
/// and in the original text. A paragraph whose mark is deleted is not in the new text, and one
/// whose mark is inserted is not in the original text. In the original text, the paragraph has
/// its properties from before a tracked change of them, in a cell whose table style gives
/// `cell`. The empty paragraph that ends a section counts in no list.
pub(crate) fn counted_lists(
    styles: &Styles,
    paragraph: &Paragraph,
    cell: Option<&TableStyle>,
    list: Counted,
) -> (Counted, Counted) {
    let flags = paragraph.props.flags();
    if flags.section_end || flags.continuous_end {
        return (None, None);
    }
    let change = paragraph.props.mark_change;
    let original_list = match &paragraph.props.original {
        Some(original) => {
            let props = styles.paragraph_properties_without_list_level(original, cell);
            let ilvl = props.numbering_level.unwrap_or(ListLevel::FIRST).index();
            props.numbering.and_then(ListRef::id).zip(ilvl)
        }
        None => list,
    };
    let new = list.filter(|_| change != Some(MarkChange::Deleted));
    let original = original_list.filter(|_| change != Some(MarkChange::Inserted));
    (new, original)
}
