//! Pattern fills (`a:pattFill`, ECMA-376 Part 1, 20.1.8.47): a preset pattern of eight by eight
//! cells in two colors, which repeats across the filled area.

use f_office_warnings::Warnings;
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use crate::color::{DrawColor, SchemeSlot};
use crate::{A, Warning, enumeration};

/// A preset pattern (`ST_PresetPatternVal`, ECMA-376 Part 1, 20.1.10.51), in the order in
/// which the schema lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PatternPreset {
    /// `pct5`, 5 percent.
    Pct5,
    /// `pct10`, 10 percent.
    Pct10,
    /// `pct20`, 20 percent.
    Pct20,
    /// `pct25`, 25 percent.
    Pct25,
    /// `pct30`, 30 percent.
    Pct30,
    /// `pct40`, 40 percent.
    Pct40,
    /// `pct50`, 50 percent.
    Pct50,
    /// `pct60`, 60 percent.
    Pct60,
    /// `pct70`, 70 percent.
    Pct70,
    /// `pct75`, 75 percent.
    Pct75,
    /// `pct80`, 80 percent.
    Pct80,
    /// `pct90`, 90 percent.
    Pct90,
    /// `horz`, horizontal.
    Horz,
    /// `vert`, vertical.
    Vert,
    /// `ltHorz`, light horizontal.
    LtHorz,
    /// `ltVert`, light vertical.
    LtVert,
    /// `dkHorz`, dark horizontal.
    DkHorz,
    /// `dkVert`, dark vertical.
    DkVert,
    /// `narHorz`, narrow horizontal.
    NarHorz,
    /// `narVert`, narrow vertical.
    NarVert,
    /// `dashHorz`, dashed horizontal.
    DashHorz,
    /// `dashVert`, dashed vertical.
    DashVert,
    /// `cross`.
    Cross,
    /// `dnDiag`, downward diagonal.
    DnDiag,
    /// `upDiag`, upward diagonal.
    UpDiag,
    /// `ltDnDiag`, light downward diagonal.
    LtDnDiag,
    /// `ltUpDiag`, light upward diagonal.
    LtUpDiag,
    /// `dkDnDiag`, dark downward diagonal.
    DkDnDiag,
    /// `dkUpDiag`, dark upward diagonal.
    DkUpDiag,
    /// `wdDnDiag`, wide downward diagonal.
    WdDnDiag,
    /// `wdUpDiag`, wide upward diagonal.
    WdUpDiag,
    /// `dashDnDiag`, dashed downward diagonal.
    DashDnDiag,
    /// `dashUpDiag`, dashed upward diagonal.
    DashUpDiag,
    /// `diagCross`, diagonal cross.
    DiagCross,
    /// `smCheck`, small checker board.
    SmCheck,
    /// `lgCheck`, large checker board.
    LgCheck,
    /// `smGrid`, small grid.
    SmGrid,
    /// `lgGrid`, large grid.
    LgGrid,
    /// `dotGrid`, dotted grid.
    DotGrid,
    /// `smConfetti`, small confetti.
    SmConfetti,
    /// `lgConfetti`, large confetti.
    LgConfetti,
    /// `horzBrick`, horizontal brick.
    HorzBrick,
    /// `diagBrick`, diagonal brick.
    DiagBrick,
    /// `solidDmnd`, solid diamond.
    SolidDmnd,
    /// `openDmnd`, open diamond.
    OpenDmnd,
    /// `dotDmnd`, dotted diamond.
    DotDmnd,
    /// `plaid`.
    Plaid,
    /// `sphere`.
    Sphere,
    /// `weave`.
    Weave,
    /// `divot`.
    Divot,
    /// `shingle`.
    Shingle,
    /// `wave`.
    Wave,
    /// `trellis`.
    Trellis,
    /// `zigZag`, zig zag.
    ZigZag,
}

impl PatternPreset {
    /// The number of presets.
    pub const COUNT: usize = 54;

    /// The preset's place in the schema's list, from 0.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// The names of `ST_PresetPatternVal` and their presets.
const PRESETS: &Values<PatternPreset> = &Values::new(&[
    own("pct5", PatternPreset::Pct5),
    own("pct10", PatternPreset::Pct10),
    own("pct20", PatternPreset::Pct20),
    own("pct25", PatternPreset::Pct25),
    own("pct30", PatternPreset::Pct30),
    own("pct40", PatternPreset::Pct40),
    own("pct50", PatternPreset::Pct50),
    own("pct60", PatternPreset::Pct60),
    own("pct70", PatternPreset::Pct70),
    own("pct75", PatternPreset::Pct75),
    own("pct80", PatternPreset::Pct80),
    own("pct90", PatternPreset::Pct90),
    own("horz", PatternPreset::Horz),
    own("vert", PatternPreset::Vert),
    own("ltHorz", PatternPreset::LtHorz),
    own("ltVert", PatternPreset::LtVert),
    own("dkHorz", PatternPreset::DkHorz),
    own("dkVert", PatternPreset::DkVert),
    own("narHorz", PatternPreset::NarHorz),
    own("narVert", PatternPreset::NarVert),
    own("dashHorz", PatternPreset::DashHorz),
    own("dashVert", PatternPreset::DashVert),
    own("cross", PatternPreset::Cross),
    own("dnDiag", PatternPreset::DnDiag),
    own("upDiag", PatternPreset::UpDiag),
    own("ltDnDiag", PatternPreset::LtDnDiag),
    own("ltUpDiag", PatternPreset::LtUpDiag),
    own("dkDnDiag", PatternPreset::DkDnDiag),
    own("dkUpDiag", PatternPreset::DkUpDiag),
    own("wdDnDiag", PatternPreset::WdDnDiag),
    own("wdUpDiag", PatternPreset::WdUpDiag),
    own("dashDnDiag", PatternPreset::DashDnDiag),
    own("dashUpDiag", PatternPreset::DashUpDiag),
    own("diagCross", PatternPreset::DiagCross),
    own("smCheck", PatternPreset::SmCheck),
    own("lgCheck", PatternPreset::LgCheck),
    own("smGrid", PatternPreset::SmGrid),
    own("lgGrid", PatternPreset::LgGrid),
    own("dotGrid", PatternPreset::DotGrid),
    own("smConfetti", PatternPreset::SmConfetti),
    own("lgConfetti", PatternPreset::LgConfetti),
    own("horzBrick", PatternPreset::HorzBrick),
    own("diagBrick", PatternPreset::DiagBrick),
    own("solidDmnd", PatternPreset::SolidDmnd),
    own("openDmnd", PatternPreset::OpenDmnd),
    own("dotDmnd", PatternPreset::DotDmnd),
    own("plaid", PatternPreset::Plaid),
    own("sphere", PatternPreset::Sphere),
    own("weave", PatternPreset::Weave),
    own("divot", PatternPreset::Divot),
    own("shingle", PatternPreset::Shingle),
    own("wave", PatternPreset::Wave),
    own("trellis", PatternPreset::Trellis),
    own("zigZag", PatternPreset::ZigZag),
]);

/// A pattern fill (`a:pattFill`): its preset and its two colors.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PatternFill {
    /// The preset pattern (`prst`).
    pub preset: PatternPreset,
    /// The foreground color (`a:fgClr`), the scheme's first dark color when it is left out.
    pub fg: DrawColor,
    /// The background color (`a:bgClr`), white when it is left out.
    pub bg: DrawColor,
}

impl PatternFill {
    /// The pattern fill of `preset` in the foreground `fg` and the background `bg`.
    #[must_use]
    pub const fn new(preset: PatternPreset, fg: DrawColor, bg: DrawColor) -> Self {
        Self { preset, fg, bg }
    }

    /// Reads the pattern fill `node` (`a:pattFill`): `None` when it gives no preset, a name
    /// that is no preset (with a warning), or a color that does not read.
    #[must_use]
    pub fn read(doc: &Document, node: NodeId, warnings: &mut Warnings<Warning>) -> Option<Self> {
        let preset = enumeration(doc, node, "prst", (PRESETS, warnings))?;
        let fg = match doc.child(node, A, "fgClr") {
            Some(color) => DrawColor::read(doc, color, warnings)?,
            None => DrawColor::scheme(SchemeSlot::Dark1),
        };
        let bg = match doc.child(node, A, "bgClr") {
            Some(color) => DrawColor::read(doc, color, warnings)?,
            None => DrawColor::rgb(f_office_paint::Rgb::WHITE),
        };
        Some(Self { preset, fg, bg })
    }
}

#[cfg(test)]
mod tests {
    use f_office_xml::Limits;

    use super::*;

    /// The pattern fill of `attributes` and `inner`, read with its warnings.
    fn read(attributes: &str, inner: &str) -> (Option<PatternFill>, Warnings<Warning>) {
        let xml = format!(r#"<a:pattFill xmlns:a="{A}" {attributes}>{inner}</a:pattFill>"#);
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut warnings = Warnings::new();
        let fill = PatternFill::read(&doc, doc.root().unwrap(), &mut warnings);
        (fill, warnings)
    }

    #[test]
    fn reads_presets_in_the_schema_order_with_the_default_colors() {
        assert_eq!(PatternPreset::COUNT, PatternPreset::ZigZag.index() + 1);
        for (name, preset) in [
            ("pct5", PatternPreset::Pct5),
            ("dnDiag", PatternPreset::DnDiag),
            ("zigZag", PatternPreset::ZigZag),
        ] {
            let (fill, warnings) = read(&format!(r#"prst="{name}""#), "");
            let fill = fill.unwrap();
            assert_eq!(fill.preset, preset);
            assert_eq!(fill.fg, DrawColor::scheme(SchemeSlot::Dark1));
            assert_eq!(fill.bg, DrawColor::rgb(f_office_paint::Rgb::WHITE));
            assert!(warnings.is_empty());
        }
    }

    #[test]
    fn a_missing_or_unknown_preset_or_an_unread_color_reads_no_fill() {
        assert_eq!(read("", "").0, None);
        let (fill, warnings) = read(r#"prst="stripes""#, "");
        assert_eq!(fill, None);
        assert!(!warnings.is_empty());
        assert_eq!(read(r#"prst="cross""#, "<a:fgClr/>").0, None);
    }
}
