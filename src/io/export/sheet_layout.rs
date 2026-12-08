//! Placement of scaled plan geometry on a printable sheet.

use crate::domain::{
    dimensions::ResolvedDimension,
    geometry::Point,
    layers::LayerCategory,
    model::Project,
    notes::NoteKind,
    sheet::{DrawingScale, SheetLayout},
    sheet_set::SheetItem,
};

#[derive(Clone, Copy, Debug)]
pub(super) struct PaperRect {
    pub(super) left: f64,
    pub(super) top: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

impl PaperRect {
    pub(super) fn geometry_rect(self, has_dimensions: bool) -> Self {
        // Exterior dimension chains extend 11.5 mm above and left of the plan.
        let near = if has_dimensions { 16.0_f64 } else { 4.0_f64 };
        let left = near.min(self.width * 0.25);
        let top = near.min(self.height * 0.25);
        Self {
            left: self.left + left,
            top: self.top + top,
            width: self.width - left - 4.0_f64.min(self.width * 0.10),
            height: self.height - top - 4.0_f64.min(self.height * 0.10),
        }
    }
}

pub(super) fn schedule_width_mm(frame_width: f64) -> f64 {
    88.0_f64.min(frame_width * 0.42)
}

pub(super) fn sheet_title_height(frame_height: f64) -> f64 {
    44.0_f64.min(frame_height * 0.35)
}

pub(super) fn revision_table_height(item: &SheetItem) -> f64 {
    (item.revisions.len().min(4) + 2 + usize::from(item.release_review.is_some())) as f64 * 3.6
        + 1.0
}

pub(super) fn title_block_side_space_mm(layout: &SheetLayout, frame_width: f64) -> f64 {
    if layout.title_block.show_title_block {
        (frame_width - 175.0_f64.min(frame_width)).max(0.0)
    } else {
        frame_width
    }
}

/// Height of the legend and scale-bar block at the foot of the schedules
/// column, mm (see [`legend_beside_schedules`]).
pub(super) fn column_footer_mm(layout: &SheetLayout) -> f64 {
    let tb = &layout.title_block;
    let legend = if tb.show_legend { 22.0 } else { 0.0 };
    let scale_bar = if tb.show_scale_bar { 11.0 } else { 0.0 };
    legend + scale_bar
}

/// On narrow sheets (A4 portrait) the title block spans the whole width, so
/// the legend and the scale bar would take a full-width band above it. When
/// the schedules column is on the sheet they go to its foot instead, under
/// the tables, and the plan gets that height back (a larger scale).
pub(super) fn legend_beside_schedules(
    layout: &SheetLayout,
    frame_width: f64,
    schedules_on_sheet: bool,
    wire_legend: bool,
) -> bool {
    let tb = &layout.title_block;
    schedules_on_sheet
        && !wire_legend
        && tb.show_title_block
        && (tb.show_legend || tb.show_scale_bar)
        && title_block_side_space_mm(layout, frame_width) < 74.0
        && schedule_width_mm(frame_width) >= 66.0
}

pub(super) fn footer_reserve_mm(
    layout: &SheetLayout,
    frame_width: f64,
    frame_height: f64,
    wire_legend: bool,
    beside_schedules: bool,
    revision_item: Option<&SheetItem>,
) -> f64 {
    let tb = &layout.title_block;
    let mut reserve = layout.title_block_reserve_mm();
    let side_space = title_block_side_space_mm(layout, frame_width);
    let rev_h = revision_item
        .filter(|item| !item.revisions.is_empty())
        .map_or(0.0, |item| revision_table_height(item) + 2.5);

    if tb.show_title_block && side_space < 74.0 {
        // Narrow frames (e.g. A4 Portrait: 178 mm inner width) have no margin beside
        // the 175 mm ABNT title block, so legend and scale bar stack cleanly above it.
        let title_h = sheet_title_height(frame_height);
        let mut stacked = title_h + rev_h;
        if beside_schedules {
            // The legend and scale bar sit at the foot of the schedules column.
        } else if tb.show_legend {
            stacked += 24.0;
            if wire_legend {
                stacked += 26.0;
            }
        } else if tb.show_scale_bar {
            stacked += 14.0;
        }
        reserve = reserve.max(stacked + 2.0);
    } else {
        if tb.show_legend {
            reserve = reserve.max(if wire_legend { 66.0 } else { 36.0 });
        } else if !tb.show_title_block && tb.show_scale_bar {
            reserve = reserve.max(22.0);
        }
        if rev_h > 0.0 {
            let title_height = if tb.show_title_block {
                sheet_title_height(frame_height)
            } else {
                8.0
            };
            reserve = reserve.max(title_height + rev_h + 1.5);
        }
    }
    reserve.min(frame_height - 8.0)
}

pub(super) fn plan_rect(
    frame: PaperRect,
    footer: f64,
    schedules: bool,
    north: bool,
    dimensions: bool,
    plan_width_m: f64,
    plan_height_m: f64,
) -> PaperRect {
    let mut rect = PaperRect {
        height: frame.height - footer,
        ..frame
    };
    if schedules {
        // The schedules start 3 mm in from the right border and may extend
        // the full height of this column. Give them a separate strip of paper.
        rect.width -= schedule_width_mm(frame.width) + 7.0;
        return rect;
    }
    if !north {
        return rect;
    }
    let left = PaperRect {
        width: rect.width - 23.0_f64.min(rect.width * 0.4),
        ..rect
    };
    let below_north = 24.0_f64.min(rect.height * 0.45);
    rect.top += below_north;
    rect.height -= below_north;
    let capacity = |rect: PaperRect| {
        let fit = rect.geometry_rect(dimensions);
        (fit.width / plan_width_m).min(fit.height / plan_height_m)
    };
    if capacity(left) > capacity(rect) {
        left
    } else {
        rect
    }
}

pub(super) fn sheet_bounds(project: &Project, overlay: Option<&Project>) -> (Point, Point) {
    let mut bounds = super::super::markups::bounds(project);
    let mut include = |p: Point| {
        if !p.is_finite() {
            return;
        }
        let (min, max) = bounds.get_or_insert((p, p));
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    };
    if let Some((min, max)) = overlay.and_then(super::super::markups::bounds) {
        include(min);
        include(max);
    }
    if project.category_visible(LayerCategory::Walls) {
        for wall in project
            .walls
            .iter()
            .filter(|wall| project.is_wall_visible(wall))
        {
            let radius = wall.thickness() * 0.5;
            for point in wall.centerline() {
                include(Point::new(point.x - radius, point.y - radius));
                include(Point::new(point.x + radius, point.y + radius));
            }
        }
    }
    if project.category_visible(LayerCategory::Dimensions) {
        for measure in project.dimensions.iter().filter(|measure| measure.visible) {
            match project.resolve_dimension(measure) {
                Some(ResolvedDimension::Linear { dim_p1, dim_p2, .. }) => {
                    include(dim_p1);
                    include(dim_p2);
                }
                Some(arc @ ResolvedDimension::Angular { .. }) => {
                    for point in arc.arc_points(16) {
                        include(point);
                    }
                }
                Some(ResolvedDimension::Radial {
                    center,
                    rim,
                    opposite,
                    ..
                }) => {
                    include(center);
                    include(rim);
                    if let Some(opp) = opposite {
                        include(opp);
                    }
                }
                None => {}
            }
        }
    }
    if project.category_visible(LayerCategory::Annotations) {
        for note in project
            .notes
            .iter()
            .filter(|note| project.is_note_visible(note))
        {
            include(note.position);
            if let NoteKind::Callout { target } = note.kind {
                include(target);
            }
        }
        for section in &project.views.sections {
            include(section.start);
            include(section.end);
        }
        for detail in project
            .views
            .details
            .iter()
            .filter(|detail| detail.show_in_plan)
        {
            let delta = Point::new(detail.radius, detail.radius);
            include(detail.center.minus(delta));
            include(detail.center.translated(delta));
        }
    }
    bounds.unwrap_or((Point::ORIGIN, Point::new(8.0, 6.0)))
}

pub(super) fn export_scale_denominator(requested: DrawingScale, required: f64) -> f64 {
    if requested.denominator() >= required - 1e-7 {
        return requested.denominator();
    }
    let order = 10.0_f64.powf(required.log10().floor());
    [1.0, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 7.5, 10.0]
        .into_iter()
        .map(|step| (step * order).ceil())
        .find(|step| *step >= required)
        .unwrap_or_else(|| required.ceil())
}
