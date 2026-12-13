//! The 3-D bar groups of a chart part (`c:bar3DChart`, ECMA-376 Part 1, 21.2.2.15): what a 3-D
//! group adds to a bar group as the part writes it, and the drawn cases of clustered, stacked, and
//! 100%-stacked columns of box shape and clustered columns of the other shapes, seen with
//! right-angle axes, that a target whose plot rules draw them ([`PlotRules::draws_columns_3d`])
//! draws.

use f_office_drawingml::color::DrawColor;
use f_office_drawingml::shape::ShapeLook;
use f_office_units::scale::{DEGREE, PERCENT, QUARTER_TURN};
use f_office_warnings::Warnings;
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use super::{
    BarDirection, BarGrouping, BarStacking, ChartGroup, ChartReason, Flag, PlotRules, read_value,
    val_case,
};
use crate::ns::{A, C};
use crate::params::{
    CHART_DEPTH_PERCENT, CHART_DEPTH_PERCENTS, CHART_GAP_DEPTH, CHART_HEIGHT_PERCENTS,
    CHART_LARGEST_GAP,
};
use crate::reader::PartReader;

/// The largest tilt and turn of a drawn 3-D column chart's view, in degrees: a quarter turn.
const LARGEST_ANGLE: i64 = QUARTER_TURN / DEGREE;

/// The shape of a 3-D bar series' columns (`ST_Shape`, ECMA-376 Part 1, 21.2.3.40).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BarShape {
    /// A box (`box`), the default.
    #[default]
    Box,
    /// An elliptic cylinder in the box's footprint (`cylinder`).
    Cylinder,
    /// A cone in the box's footprint with its apex at the column's value (`cone`).
    Cone,
    /// A cone in the box's footprint with its apex at the chart's largest value, cut flat at the
    /// column's value (`coneToMax`).
    ConeToMax,
    /// A pyramid on the box's footprint with its apex at the column's value (`pyramid`).
    Pyramid,
    /// A pyramid on the box's footprint with its apex at the chart's largest value, cut flat at
    /// the column's value (`pyramidToMax`).
    PyramidToMax,
}

/// `ST_Shape`, the shape of a 3-D bar series' columns.
const BAR_SHAPE: &Values<BarShape> = &Values::new(&[
    own("box", BarShape::Box),
    own("cylinder", BarShape::Cylinder),
    own("cone", BarShape::Cone),
    own("coneToMax", BarShape::ConeToMax),
    own("pyramid", BarShape::Pyramid),
    own("pyramidToMax", BarShape::PyramidToMax),
]);

/// The fill and solid outline of one 3-D chart wall (`c:floor`, `c:sideWall`, or `c:backWall`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WallLook {
    /// Solid fill color of the wall, or `None` when unfilled or `a:noFill`.
    pub(crate) fill: Option<DrawColor>,
    /// Solid outline of the wall, read as a line shape (`a:ln`), or `None` when omitted or
    /// `a:noFill`.
    pub(crate) line: Option<ShapeLook>,
}

/// What a 3-D bar group adds to a bar group, with the chart's view and walls.
pub(super) struct Solid {
    /// The gap in depth in front of and behind the columns, as a percentage of a column's
    /// depth (`c:gapDepth`), [`CHART_GAP_DEPTH`] when it does not read.
    gap_depth: i64,
    /// The shape of each series' columns, in the order of the series: the series' own
    /// `c:shape`, else the group's, else a box.
    shapes: Vec<BarShape>,
    /// The chart's view as it writes it, `None` when its axes are not at right angles.
    view: Option<WrittenView>,
    /// The floor, side wall, and back wall looks (`[floor, sideWall, backWall]`), or `None` when
    /// any wall writes an unsupported fill or line kind (gradient, pattern, picture, dashed, or
    /// compound stroke).
    walls: Option<Box<[WallLook; 3]>>,
}

/// The view of a 3-D column chart with right-angle axes (`c:view3D` with `c:rAngAx` on).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColumnView {
    /// How far the view looks down onto the floor, in degrees (`c:rotX`).
    pub(crate) tilt: i64,
    /// How far the view looks from the right onto the columns' sides, in degrees (`c:rotY`).
    pub(crate) turn: i64,
    /// The depth of a column as a percentage of its width (`c:depthPercent`),
    /// [`CHART_DEPTH_PERCENT`] when it does not read.
    pub(crate) depth: i64,
    /// The front height of the 3-D walls as a percentage of the front width (`c:hPercent`), or
    /// `None` when `c:hPercent` is omitted (auto-sized to the plot box height).
    pub(crate) height_percent: Option<i64>,
}

/// The view of a 3-D column chart with right-angle axes as its `c:view3D` writes it, before
/// the target reads the tilt or the turn that it leaves out.
#[derive(Clone, Copy, Debug)]
struct WrittenView {
    /// The tilt (`c:rotX`) in degrees, `None` when the view does not write it or writes it
    /// without a value.
    tilt: Option<i64>,
    /// The turn (`c:rotY`) in degrees, `None` when the view does not write it or writes it
    /// without a value.
    turn: Option<i64>,
    /// The depth of a column as a percentage of its width (`c:depthPercent`).
    depth: i64,
    /// The front height of the 3-D walls as a percentage of the front width (`c:hPercent`).
    height_percent: Option<i64>,
}

impl Solid {
    /// Reads what the 3-D bar group `node` adds, with the chart's view `view` (`c:view3D`) and
    /// walls `walls` (`read_walls`).
    pub(super) fn read(
        reader: &mut PartReader,
        node: NodeId,
        (view, walls): (Option<NodeId>, Option<[WallLook; 3]>),
    ) -> Self {
        let doc = reader.doc;
        let group_shape = val_case(reader, node, "shape", BAR_SHAPE).unwrap_or_default();
        let series: Vec<NodeId> = doc
            .child_elements(node)
            .filter(|&n| doc.is(n, C, "ser"))
            .collect();
        let shapes = series
            .into_iter()
            .map(|ser| val_case(reader, ser, "shape", BAR_SHAPE).unwrap_or(group_shape))
            .collect();
        let gap_depth = read_value(reader, node, "gapDepth", f_office_drawingml::chart_percent)
            .filter(|gap| (0..=CHART_LARGEST_GAP).contains(gap))
            .unwrap_or(CHART_GAP_DEPTH);
        Self {
            gap_depth,
            shapes,
            view: view.and_then(|view| WrittenView::read(reader, view)),
            walls: walls.map(Box::new),
        }
    }

    /// The drawn group of these 3-D columns of `direction` and `grouping`, with the gap width
    /// `gap` and overlap `overlap`, on a target that draws 3-D columns (`rules`), or why it is
    /// not one: [`ChartReason::OtherGroup`] for another form. Columns of a shape other than a
    /// box are drawn clustered and upright only.
    pub(super) fn drawn(
        &self,
        (direction, grouping): (BarDirection, BarGrouping),
        (gap, overlap): (i64, i64),
        rules: PlotRules,
    ) -> Result<ChartGroup, ChartReason> {
        let raw_stacking = match grouping {
            BarGrouping::Clustered if overlap == 0 => Some(BarStacking::Clustered),
            BarGrouping::Stacked if overlap == 0 || overlap == PERCENT => {
                Some(BarStacking::Stacked)
            }
            BarGrouping::PercentStacked if overlap == 0 || overlap == PERCENT => {
                Some(BarStacking::PercentStacked)
            }
            _ => None,
        };
        let stacking = raw_stacking.and_then(|s| rules.bar_stacking(Some(s)).ok());
        let horizontal = direction == BarDirection::Horizontal;
        let boxes = self.shapes.iter().all(|&shape| shape == BarShape::Box);
        let shaped = boxes || (!horizontal && stacking == Some(BarStacking::Clustered));
        let drawn =
            rules.draws_columns_3d() && shaped && (!horizontal || rules.draws_horizontal_bars());
        let view = self
            .view
            .and_then(|view| view.seen(rules.missing_view_degrees()));
        // quirk: ChartColumns3D::Picture (src/quirks.rs)
        match (view, stacking, &self.walls) {
            (Some(view), Some(stacking), Some(walls)) if drawn => Ok(ChartGroup::Columns3D {
                horizontal,
                gap,
                gap_depth: self.gap_depth,
                stacking,
                view,
                walls: walls.clone(),
                shapes: self.shapes.clone(),
            }),
            _ => Err(ChartReason::OtherGroup),
        }
    }
}

impl WrittenView {
    /// Reads the view `node`, or `None` when its axes are not at right angles (`c:rAngAx`, read
    /// as the part reads a missing chart flag) or its `hPercent` is out of range.
    fn read(reader: &mut PartReader, node: NodeId) -> Option<Self> {
        if !Flag::of(reader.doc, node, "rAngAx").reads_on(reader.missing_chart_flags(), false) {
            return None;
        }
        let mut angle = |name: &str| read_value(reader, node, name, |v| v.parse::<i64>().ok());
        let (tilt, turn) = (angle("rotX"), angle("rotY"));
        let depth = read_value(
            reader,
            node,
            "depthPercent",
            f_office_drawingml::chart_percent,
        )
        .unwrap_or(CHART_DEPTH_PERCENT);
        let height_percent = if reader.doc.child(node, C, "hPercent").is_some() {
            let hp = read_value(reader, node, "hPercent", f_office_drawingml::chart_percent)?;
            (CHART_HEIGHT_PERCENTS.0..=CHART_HEIGHT_PERCENTS.1)
                .contains(&hp)
                .then_some(hp)?;
            Some(hp)
        } else {
            None
        };
        Some(Self {
            tilt,
            turn,
            depth,
            height_percent,
        })
    }

    /// The view seen with the tilt and the turn in degrees of `missing` where it leaves one out,
    /// or `None` when its tilt or turn lies outside 0 to a quarter turn or its depth is out of
    /// range.
    fn seen(self, missing: (i64, i64)) -> Option<ColumnView> {
        let (tilt, turn) = (
            self.tilt.unwrap_or(missing.0),
            self.turn.unwrap_or(missing.1),
        );
        let within = |value: i64| (0..=LARGEST_ANGLE).contains(&value);
        (within(tilt)
            && within(turn)
            && (CHART_DEPTH_PERCENTS.0..=CHART_DEPTH_PERCENTS.1).contains(&self.depth))
        .then_some(ColumnView {
            tilt,
            turn,
            depth: self.depth,
            height_percent: self.height_percent,
        })
    }
}

/// Reads the floor and walls of `chart` (`c:floor`, `c:sideWall`, and `c:backWall`) as solid
/// fills and solid outlines, returning `None` when any wall writes an unsupported fill or line
/// kind (gradient, pattern, picture, group fill, non-solid dash, compound line, or a line
/// without an explicit solid fill or `a:noFill`).
pub(super) fn read_walls(doc: &Document, chart: NodeId) -> Option<[WallLook; 3]> {
    Some([
        read_wall(doc, chart, "floor")?,
        read_wall(doc, chart, "sideWall")?,
        read_wall(doc, chart, "backWall")?,
    ])
}

/// Reads one 3-D wall child (`name`) of `chart`, or `None` if it uses an unsupported fill or line.
fn read_wall(doc: &Document, chart: NodeId, name: &str) -> Option<WallLook> {
    let Some(props) = doc
        .child(chart, C, name)
        .and_then(|wall| doc.child(wall, C, "spPr"))
    else {
        return Some(WallLook::default());
    };
    let unsupported_fill = doc.child_elements(props).any(|n| {
        ["gradFill", "pattFill", "blipFill", "grpFill"]
            .iter()
            .any(|kind| doc.is(n, A, kind))
    });
    if unsupported_fill {
        return None;
    }
    let fill = match doc.child(props, A, "solidFill") {
        Some(solid) => Some(DrawColor::read(doc, solid, &mut Warnings::new())?),
        None => None,
    };
    let line = match doc.child(props, A, "ln") {
        None => None,
        Some(ln) if doc.child(ln, A, "noFill").is_some() => None,
        Some(ln) => {
            let unsupported_line = doc.child(ln, A, "solidFill").is_none()
                || doc.child(ln, A, "gradFill").is_some()
                || doc.child(ln, A, "pattFill").is_some()
                || doc.child(ln, A, "custDash").is_some()
                || doc
                    .child(ln, A, "prstDash")
                    .and_then(|d| doc.attribute(d, None, "val"))
                    .is_some_and(|v| v != "solid")
                || doc.attribute(ln, None, "cmpd").is_some_and(|v| v != "sng");
            if unsupported_line {
                return None;
            }
            Some(ShapeLook::read_line(doc, Some(props), &mut Warnings::new()))
        }
    };
    Some(WallLook { fill, line })
}
