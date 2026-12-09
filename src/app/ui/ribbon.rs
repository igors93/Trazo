//! The ribbon's building blocks and its adaptive layout.
//!
//! Like the ribbons of Office, Revit or AutoCAD, a tab does not scroll
//! sideways when the window is narrower than its groups: the groups give up
//! room one at a time, from the rightmost one leftwards. A group first turns
//! its large buttons into compact rows (icon and label, three to a column)
//! and, if that is still not enough, folds into one button that opens the
//! whole group in a drop-down panel. The leftmost groups, the ones used
//! most, keep their large buttons the longest.
//!
//! Every frame the tab is laid out twice where nobody sees it, once with
//! large and once with compact groups, to measure each group; the widths are
//! fitted to the room there is and the tab is then drawn once for real. The
//! tab code itself stays declarative: it calls [`ribbon_panel`],
//! [`ribbon_button`], [`ribbon_stack`] and [`ribbon_small`] as before, and
//! these read the size their group was given.

use std::cell::RefCell;

use eframe::egui::{
    self, Align, Id, Layout, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, pos2, vec2,
};

use super::icons::{self, Icon};
use super::widgets::{paint_control_background, tip, tones};
use crate::app::theme::*;

pub const RIBBON_ROW: f32 = 66.0;
pub const RIBBON_PANEL_HEIGHT: f32 = RIBBON_ROW + 16.0;

/// Compact rows in one column of a stack.
const STACK_ROWS: usize = 3;
const ROW_GAP: f32 = 2.0;
const ROW_HEIGHT: f32 = (RIBBON_ROW - (STACK_ROWS as f32 - 1.0) * ROW_GAP) / STACK_ROWS as f32;
const COLUMN_GAP: f32 = 4.0;
/// Room kept free at the right end so a fitted tab never touches the edge.
const FIT_SLACK: f32 = 4.0;

/// How much room a ribbon group takes, from the roomiest to the tightest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Density {
    /// Large buttons with the icon above the label.
    Large,
    /// Every button as a compact row, three to a column.
    Compact,
    /// One button that opens the group in a drop-down panel.
    Collapsed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Outside [`adaptive_ribbon`]: groups are drawn large.
    Direct,
    /// Laying the tab out unseen, every group at this density.
    Measure(Density),
    /// Drawing the tab with the densities in `RibbonState::plan`.
    Render,
}

/// Compact rows being placed in columns of [`STACK_ROWS`].
struct Flow {
    id: Id,
    top: f32,
    column_left: f32,
    column: usize,
    row: usize,
    /// Everything the rows cover so far.
    union: Rect,
    /// The widest label of each column this frame.
    widths: Vec<f32>,
    /// The same, from the previous frame, so the rows of a column line up.
    remembered: Vec<f32>,
}

/// What the unseen large layout learned about one group.
#[derive(Clone, Debug, Default)]
struct GroupFacts {
    title: String,
    width: f32,
    /// The first icon in the group, shown when the group is collapsed.
    icon: Option<Icon>,
    /// Whether a command of the group is the one in use.
    active: bool,
}

struct RibbonState {
    phase: Phase,
    /// Density of the group being drawn.
    density: Density,
    /// Index of the next [`ribbon_panel`] call in the tab.
    group: usize,
    measured: Vec<GroupFacts>,
    facts: Vec<GroupFacts>,
    plan: Vec<Density>,
    flows: Vec<Flow>,
    icon: Option<Icon>,
    active: bool,
}

impl RibbonState {
    const fn new() -> Self {
        Self {
            phase: Phase::Direct,
            density: Density::Large,
            group: 0,
            measured: Vec::new(),
            facts: Vec::new(),
            plan: Vec::new(),
            flows: Vec::new(),
            icon: None,
            active: false,
        }
    }
}

thread_local! {
    static RIBBON: RefCell<RibbonState> = const { RefCell::new(RibbonState::new()) };
}

/// Runs `f` on the ribbon state; never call back into egui from `f`.
fn with_state<R>(f: impl FnOnce(&mut RibbonState) -> R) -> R {
    RIBBON.with(|state| f(&mut state.borrow_mut()))
}

/// Remembers a group's first icon and whether one of its commands is active.
fn note(icon: Icon, selected: bool) {
    with_state(|state| {
        if state.icon.is_none() {
            state.icon = Some(icon);
        }
        state.active |= selected;
    });
}

fn current_density() -> Density {
    with_state(|state| state.density)
}

fn in_flow() -> bool {
    with_state(|state| !state.flows.is_empty())
}

/// Starts placing compact rows in columns from the cursor of `ui`.
fn begin_flow(ui: &Ui) {
    let id = ui.unique_id().with("ribbon_flow");
    let remembered = ui
        .data(|data| data.get_temp::<Vec<f32>>(id))
        .unwrap_or_default();
    let origin = ui.cursor().min;
    with_state(|state| {
        state.flows.push(Flow {
            id,
            top: origin.y,
            column_left: origin.x,
            column: 0,
            row: 0,
            union: Rect::NOTHING,
            widths: Vec::new(),
            remembered,
        });
    });
}

/// Ends the innermost flow and makes `ui` take the room its rows cover.
fn end_flow(ui: &mut Ui) {
    let Some(flow) = with_state(|state| state.flows.pop()) else {
        return;
    };
    if flow.widths != flow.remembered {
        ui.data_mut(|data| data.insert_temp(flow.id, flow.widths));
    }
    if flow.union.is_positive() {
        ui.advance_cursor_after_rect(flow.union);
    }
}

/// Runs `add` with its compact rows placed in columns of three.
fn with_flow<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    begin_flow(ui);
    let inner = add(ui);
    end_flow(ui);
    inner
}

/// The next free row of the innermost flow: its top-left corner, the width
/// its column had last frame and an id for it. Starts a new column after
/// three rows.
fn next_row() -> Option<(Pos2, f32, Id)> {
    with_state(|state| {
        let flow = state.flows.last_mut()?;
        if flow.row >= STACK_ROWS {
            flow.column += 1;
            flow.row = 0;
            flow.column_left = flow.union.right() + COLUMN_GAP;
        }
        let top = flow.top + flow.row as f32 * (ROW_HEIGHT + ROW_GAP);
        let remembered = flow.remembered.get(flow.column).copied().unwrap_or(0.0);
        let id = flow.id.with((flow.column, flow.row));
        Some((pos2(flow.column_left, top), remembered, id))
    })
}

/// Records that the row at `rect`, whose content is `natural` wide, was placed.
fn commit_row(rect: Rect, natural: f32) {
    with_state(|state| {
        if let Some(flow) = state.flows.last_mut() {
            flow.row += 1;
            flow.union = flow.union.union(rect);
            if flow.widths.len() <= flow.column {
                flow.widths.resize(flow.column + 1, 0.0);
            }
            flow.widths[flow.column] = flow.widths[flow.column].max(natural);
        }
    });
}

/// A row-high slot for a compact control `natural` wide: the next free row of
/// the open flow, or simply the next place in `ui` outside a flow.
fn row_slot(ui: &mut Ui, natural: f32, sense: Sense) -> (Rect, Response) {
    match next_row() {
        Some((origin, remembered, id)) => {
            let rect = Rect::from_min_size(origin, vec2(natural.max(remembered), ROW_HEIGHT));
            commit_row(rect, natural);
            (rect, ui.interact(rect, id, sense))
        }
        None => ui.allocate_exact_size(vec2(natural, ROW_HEIGHT), sense),
    }
}

/// A compact row: a 14 px mark painted by `paint_mark` and the label.
fn compact_row(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    sense: Sense,
    paint_mark: impl FnOnce(&Painter, Rect, bool),
) -> Response {
    let label_tr = crate::i18n::tr_text(label);
    let label: &str = &label_tr;
    let enabled = ui.is_enabled();
    let color = if !enabled {
        FAINT
    } else if selected {
        ACCENT_TEXT
    } else {
        TEXT_2
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), regular(12.0), color);
    let natural = galley.size().x + 34.0;
    let (rect, response) = row_slot(ui, natural, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let painter = ui.painter();
    paint_control_background(painter, rect, 5, &response, enabled, selected);
    paint_mark(
        painter,
        Rect::from_center_size(
            Pos2::new(rect.left() + 13.0, rect.center().y),
            vec2(14.0, 14.0),
        ),
        enabled,
    );
    painter.galley(
        Pos2::new(rect.left() + 25.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

fn compact_button(ui: &mut Ui, icon: Icon, label: &str, selected: bool, sense: Sense) -> Response {
    compact_row(ui, label, selected, sense, |painter, slot, enabled| {
        let (ink, accent) = tones(enabled, selected);
        icons::paint(painter, slot, icon, ink, accent);
    })
}

/// A large ribbon button: icon above, label below. In a compact group it is
/// drawn as a compact row instead.
pub fn ribbon_button(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    draggable: bool,
) -> Response {
    note(icon, selected);
    let sense = if draggable {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    if current_density() == Density::Compact && in_flow() {
        let response = compact_button(ui, icon, label, selected, sense);
        return if draggable && ui.is_enabled() {
            response.on_hover_cursor(egui::CursorIcon::Grab)
        } else {
            response
        };
    }
    let label_tr = crate::i18n::tr_text(label);
    let label: &str = &label_tr;
    let enabled = ui.is_enabled();
    let color = if !enabled {
        FAINT
    } else if selected {
        ACCENT_TEXT
    } else {
        TEXT_2
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), regular(12.0), color);
    let width = (galley.size().x + 18.0).max(54.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, RIBBON_ROW), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let painter = ui.painter();
    paint_control_background(painter, rect, 7, &response, enabled, selected);
    if selected {
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left() + 12.0, rect.bottom() - 3.0),
                Pos2::new(rect.right() - 12.0, rect.bottom() - 1.0),
            ),
            1.0,
            ACCENT,
        );
    }
    let (ink, accent) = tones(enabled, selected);
    icons::paint(
        painter,
        Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + 23.0),
            vec2(24.0, 24.0),
        ),
        icon,
        ink,
        accent,
    );
    painter.galley(
        Pos2::new(
            rect.center().x - galley.size().x / 2.0,
            rect.bottom() - 13.0 - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
    if enabled {
        response.on_hover_cursor(if draggable {
            egui::CursorIcon::Grab
        } else {
            egui::CursorIcon::PointingHand
        })
    } else {
        response
    }
}

/// A compact ribbon row: crisp 14 px icon and label. Inside a
/// [`ribbon_stack`] the rows go three to a column and the rows of a column
/// share its width.
pub fn ribbon_small(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response {
    note(icon, selected);
    compact_button(ui, icon, label, selected, Sense::click())
}

/// A compact row with a check box, for an on/off setting; flip the setting
/// when the response is clicked.
pub fn ribbon_check(ui: &mut Ui, label: &str, checked: bool) -> Response {
    let response = compact_row(
        ui,
        label,
        false,
        Sense::click(),
        |painter, slot, enabled| {
            if checked {
                painter.rect_filled(slot.expand(1.0), 4, ACCENT_SOFT);
                let (_, accent) = tones(enabled, true);
                icons::paint(painter, slot, Icon::Check, accent, accent);
            } else {
                painter.rect_stroke(
                    slot.shrink(1.5),
                    3,
                    Stroke::new(1.0, BORDER_STRONG),
                    StrokeKind::Inside,
                );
            }
        },
    );
    let label_tr = crate::i18n::tr_text(label);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::CheckBox,
            response.enabled(),
            checked,
            &*label_tr,
        )
    });
    response
}

/// One compact row of free-form content, such as a drop-down list, placed
/// like a [`ribbon_small`] row.
pub fn ribbon_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let Some((origin, _, id)) = next_row() else {
        return ui
            .allocate_ui_with_layout(
                vec2(ui.available_width(), ROW_HEIGHT),
                Layout::left_to_right(Align::Center),
                add,
            )
            .inner;
    };
    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(Rect::from_min_size(origin, vec2(480.0, ROW_HEIGHT)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().interact_size.y = ROW_HEIGHT;
    let inner = add(&mut row);
    let used = row.min_rect();
    let rect = Rect::from_min_size(origin, vec2(used.width(), ROW_HEIGHT));
    commit_row(rect, rect.width());
    inner
}

/// The title strip under a group.
fn group_title(ui: &mut Ui, title: &str, width: f32) {
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_owned(), regular(10.5), MUTED);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0 + 1.0,
        ),
        galley,
        MUTED,
    );
}

/// A ribbon group at `density` (large or compact): its buttons, with its
/// subtle title underneath.
fn draw_group<R>(
    ui: &mut Ui,
    title: &str,
    density: Density,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let title_tr = crate::i18n::tr_text(title);
    let title: &str = &title_tr;
    let title_width = ui
        .painter()
        .layout_no_wrap(title.to_owned(), regular(10.5), MUTED)
        .size()
        .x
        + 14.0;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
        ui.set_min_width(title_width);
        let previous = with_state(|state| std::mem::replace(&mut state.density, density));
        let row = ui.horizontal_top(|ui| {
            ui.set_min_height(RIBBON_ROW);
            if density == Density::Compact {
                with_flow(ui, add)
            } else {
                add(ui)
            }
        });
        with_state(|state| state.density = previous);
        let width = row.response.rect.width().max(title_width);
        group_title(ui, title, width);
        row.inner
    })
}

fn collapsed_label_width(ui: &Ui, title: &str) -> f32 {
    let title_tr = crate::i18n::tr_text(title);
    ui.painter()
        .layout_no_wrap(title_tr.into_owned(), regular(12.0), TEXT_2)
        .size()
        .x
}

/// Width of a group folded into one button.
fn collapsed_width(ui: &Ui, title: &str) -> f32 {
    (collapsed_label_width(ui, title) + 22.0).max(58.0)
}

/// A group folded into one full-height button that opens the whole group,
/// large, in a drop-down panel. It is lit while the panel is open or one of
/// its commands is in use.
fn draw_collapsed<R>(
    ui: &mut Ui,
    title: &str,
    icon: Option<Icon>,
    active: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let title_tr = crate::i18n::tr_text(title);
    let label: &str = &title_tr;
    let enabled = ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(
        vec2(collapsed_width(ui, title), RIBBON_PANEL_HEIGHT),
        Sense::click(),
    );
    let popup_id = response.id.with("ribbon_group_popup");
    let mut open = ui
        .data(|data| data.get_temp::<bool>(popup_id))
        .unwrap_or(false);
    if response.clicked() {
        open = !open;
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let lit = open || active;
    let color = if !enabled {
        FAINT
    } else if lit {
        ACCENT_TEXT
    } else {
        TEXT_2
    };
    let painter = ui.painter();
    let face = Rect::from_min_max(
        rect.min,
        Pos2::new(rect.right(), rect.top() + RIBBON_ROW + 14.0),
    );
    paint_control_background(painter, face, 7, &response, enabled, lit);
    let (ink, accent) = tones(enabled, lit);
    icons::paint(
        painter,
        Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + 23.0),
            vec2(24.0, 24.0),
        ),
        icon.unwrap_or(Icon::Layers),
        ink,
        accent,
    );
    let galley = painter.layout_no_wrap(label.to_owned(), regular(12.0), color);
    painter.galley(
        Pos2::new(
            rect.center().x - galley.size().x / 2.0,
            rect.top() + RIBBON_ROW - 13.0 - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
    icons::paint(
        painter,
        Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + RIBBON_ROW + 5.0),
            vec2(11.0, 11.0),
        ),
        Icon::ChevronDown,
        if enabled { MUTED } else { FAINT },
        if enabled { MUTED } else { FAINT },
    );
    let hint = crate::i18n::trf("Mostrar os comandos do grupo {}", &[&label]);
    let response = tip(response, &hint);
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };

    let mut inner = None;
    if open {
        let ctx = ui.ctx().clone();
        let frame = egui::Frame::popup(ui.style())
            .fill(PANEL_ALT)
            .inner_margin(egui::Margin {
                left: 8,
                right: 8,
                top: 6,
                bottom: 2,
            });
        let shown = egui::Popup::new(popup_id, ctx.clone(), response.rect, ui.layer_id())
            .open_bool(&mut open)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .align(egui::RectAlign::BOTTOM_START)
            .align_alternatives(&[egui::RectAlign::BOTTOM_END])
            .gap(3.0)
            .frame(frame)
            .show(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(3.0, 2.0);
                    draw_group(ui, title, Density::Large, add).inner
                })
                .inner
            });
        if let Some(shown) = shown {
            // A command picked in the panel closes it, as in other ribbons,
            // unless it opened a menu or list of its own.
            let picked_inside = ctx.input(|input| {
                input.pointer.any_click()
                    && input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| shown.response.rect.contains(pos))
            });
            if picked_inside && !egui::Popup::is_any_open(&ctx) {
                open = false;
            }
            inner = Some(shown.inner);
        }
    }
    ui.data_mut(|data| data.insert_temp(popup_id, open));
    inner
}

/// A ribbon group: its buttons, with its subtle title underneath. Inside
/// [`adaptive_ribbon`] the group is drawn large, compact or collapsed, as the
/// room allows; a collapsed group runs `add` only while its panel is open,
/// and then returns `None`.
pub fn ribbon_panel<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let (phase, index) = with_state(|state| {
        let index = state.group;
        state.group += 1;
        (state.phase, index)
    });
    match phase {
        Phase::Direct => Some(draw_group(ui, title, Density::Large, add).inner),
        Phase::Measure(density) => {
            with_state(|state| {
                state.icon = None;
                state.active = false;
            });
            let drawn = draw_group(ui, title, density, add);
            let width = drawn.response.rect.width();
            with_state(|state| {
                let icon = state.icon.take();
                let active = std::mem::take(&mut state.active);
                state.measured.push(GroupFacts {
                    title: title.to_owned(),
                    width,
                    icon,
                    active,
                });
            });
            Some(drawn.inner)
        }
        Phase::Render => {
            let (density, facts) = with_state(|state| {
                (
                    state.plan.get(index).copied().unwrap_or(Density::Large),
                    state.facts.get(index).cloned().unwrap_or_default(),
                )
            });
            if density == Density::Collapsed {
                draw_collapsed(ui, title, facts.icon, facts.active, add)
            } else {
                Some(draw_group(ui, title, density, add).inner)
            }
        }
    }
}

/// A column of [`ribbon_small`] rows inside a ribbon group, top-aligned with
/// the large buttons. More than three rows continue in a new column. In a
/// compact group the rows simply continue the group's columns.
pub fn ribbon_stack<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if in_flow() {
        return add(ui);
    }
    ui.horizontal_top(|ui| {
        ui.set_min_height(RIBBON_ROW);
        with_flow(ui, add)
    })
    .inner
}

pub fn vertical_divider(ui: &mut Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(13.0, height), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.top() + 5.0),
            Pos2::new(rect.center().x, rect.bottom() - 5.0),
        ],
        Stroke::new(1.0, BORDER),
    );
}

/// Unseen layout of the tab with every group at `density`.
struct Measured {
    total: f32,
    groups: Vec<GroupFacts>,
}

fn measure(ui: &mut Ui, density: Density, draw: &mut impl FnMut(&mut Ui)) -> Measured {
    // Far off screen, so no pointer can ever reach the unseen copy.
    let origin = pos2(-200_000.0, -200_000.0);
    let mut sizer = ui.new_child(
        UiBuilder::new()
            .id_salt(("ribbon_measure", density))
            .max_rect(Rect::from_min_size(
                origin,
                vec2(100_000.0, RIBBON_PANEL_HEIGHT + 8.0),
            ))
            .layout(*ui.layout())
            .invisible(),
    );
    with_state(|state| {
        state.phase = Phase::Measure(density);
        state.group = 0;
        state.measured.clear();
        state.flows.clear();
        state.density = Density::Large;
    });
    draw(&mut sizer);
    let groups = with_state(|state| {
        state.phase = Phase::Direct;
        std::mem::take(&mut state.measured)
    });
    Measured {
        total: sizer.min_rect().width(),
        groups,
    }
}

/// Picks a density for every group so that the tab fits `available`:
/// first the groups turn compact, from the rightmost one leftwards, then
/// they collapse in the same order. A step can free more room than was
/// missing, so the groups then take back what fits, from the leftmost one
/// rightwards: collapsed groups first, then compact ones. `overhead` is the
/// room taken by dividers and spacing, which does not change.
fn fit_groups(
    available: f32,
    overhead: f32,
    large: &[f32],
    compact: &[f32],
    collapsed: &[f32],
) -> Vec<Density> {
    let count = large.len();
    let mut plan = vec![Density::Large; count];
    if compact.len() != count || collapsed.len() != count {
        return plan;
    }
    let width_of = |plan: &[Density], index: usize| match plan[index] {
        Density::Large => large[index],
        Density::Compact => compact[index],
        Density::Collapsed => collapsed[index],
    };
    let total = |plan: &[Density]| overhead + (0..count).map(|i| width_of(plan, i)).sum::<f32>();
    let fits = |plan: &[Density]| total(plan) <= available;
    if fits(&plan) {
        return plan;
    }
    // A compact form only counts where it is narrower than the large one.
    let compacts = |index: usize| compact[index] + 0.5 < large[index];
    for index in (0..count).rev() {
        if compacts(index) {
            plan[index] = Density::Compact;
            if fits(&plan) {
                break;
            }
        }
    }
    if !fits(&plan) {
        for index in (0..count).rev() {
            if collapsed[index] + 0.5 < width_of(&plan, index) {
                plan[index] = Density::Collapsed;
                if fits(&plan) {
                    break;
                }
            }
        }
    }
    if !fits(&plan) {
        return plan;
    }
    for index in 0..count {
        if plan[index] != Density::Collapsed {
            continue;
        }
        for roomier in [Density::Large, Density::Compact] {
            if roomier == Density::Compact && !compacts(index) {
                continue;
            }
            let mut trial = plan.clone();
            trial[index] = roomier;
            if fits(&trial) {
                plan = trial;
                break;
            }
        }
    }
    for index in 0..count {
        if plan[index] == Density::Compact {
            let mut trial = plan.clone();
            trial[index] = Density::Large;
            if fits(&trial) {
                plan = trial;
            }
        }
    }
    plan
}

/// Draws one ribbon tab with `draw`, fitting its groups into `available`
/// points of width (see the module documentation). `draw` runs three times a
/// frame: twice unseen and disabled, to measure, then for real.
pub fn adaptive_ribbon(ui: &mut Ui, available: f32, mut draw: impl FnMut(&mut Ui)) {
    let large = measure(ui, Density::Large, &mut draw);
    let compact = measure(ui, Density::Compact, &mut draw);
    let large_widths: Vec<f32> = large.groups.iter().map(|group| group.width).collect();
    let compact_widths: Vec<f32> = compact.groups.iter().map(|group| group.width).collect();
    let collapsed_widths: Vec<f32> = large
        .groups
        .iter()
        .map(|group| collapsed_width(ui, &group.title))
        .collect();
    let overhead = (large.total - large_widths.iter().sum::<f32>()).max(0.0);
    let plan = fit_groups(
        available - FIT_SLACK,
        overhead,
        &large_widths,
        &compact_widths,
        &collapsed_widths,
    );
    with_state(|state| {
        state.phase = Phase::Render;
        state.group = 0;
        state.plan = plan;
        state.facts = large.groups;
        state.flows.clear();
        state.density = Density::Large;
    });
    draw(ui);
    with_state(|state| {
        state.phase = Phase::Direct;
        state.plan.clear();
        state.facts.clear();
    });
}

#[cfg(test)]
mod tests {
    use super::{Density, fit_groups};

    const LARGE: [f32; 4] = [200.0, 300.0, 250.0, 150.0];
    const COMPACT: [f32; 4] = [120.0, 180.0, 160.0, 150.0];
    const COLLAPSED: [f32; 4] = [70.0, 80.0, 75.0, 60.0];

    #[test]
    fn a_tab_that_fits_keeps_every_group_large() {
        let plan = fit_groups(1000.0, 40.0, &LARGE, &COMPACT, &COLLAPSED);
        assert_eq!(plan, vec![Density::Large; 4]);
    }

    #[test]
    fn groups_turn_compact_from_the_right_before_any_collapses() {
        // 940 large; turning the third group compact saves the 90 needed
        // (the fourth has no smaller compact form and is skipped).
        let plan = fit_groups(850.0, 40.0, &LARGE, &COMPACT, &COLLAPSED);
        assert_eq!(
            plan,
            vec![
                Density::Large,
                Density::Large,
                Density::Compact,
                Density::Large
            ]
        );
        // Then the second group (730), and the first only when that is
        // still too wide (650).
        let plan = fit_groups(750.0, 40.0, &LARGE, &COMPACT, &COLLAPSED);
        assert_eq!(
            plan,
            vec![
                Density::Large,
                Density::Compact,
                Density::Compact,
                Density::Large
            ]
        );
        let plan = fit_groups(700.0, 40.0, &LARGE, &COMPACT, &COLLAPSED);
        assert_eq!(
            plan,
            vec![
                Density::Compact,
                Density::Compact,
                Density::Compact,
                Density::Large
            ]
        );
    }

    #[test]
    fn groups_collapse_from_the_right_when_compact_is_not_enough() {
        // All compact: 40 + 120 + 180 + 160 + 150 = 650.
        let plan = fit_groups(600.0, 40.0, &LARGE, &COMPACT, &COLLAPSED);
        assert_eq!(
            plan,
            vec![
                Density::Compact,
                Density::Compact,
                Density::Compact,
                Density::Collapsed
            ]
        );
        let plan = fit_groups(10.0, 40.0, &LARGE, &COMPACT, &COLLAPSED);
        assert_eq!(plan, vec![Density::Collapsed; 4]);
    }

    #[test]
    fn groups_take_back_the_room_a_collapse_left_free() {
        // The third group is wide even compact; folding it frees far more
        // than was missing, so the first two get their large buttons back.
        let large = [100.0, 100.0, 600.0];
        let compact = [90.0, 90.0, 500.0];
        let collapsed = [50.0, 50.0, 50.0];
        let plan = fit_groups(400.0, 0.0, &large, &compact, &collapsed);
        assert_eq!(
            plan,
            vec![Density::Large, Density::Large, Density::Collapsed]
        );
        // A group collapsed only on the way there is opened again.
        let large = [100.0, 600.0, 80.0];
        let compact = [90.0, 500.0, 80.0];
        let collapsed = [50.0, 50.0, 50.0];
        let plan = fit_groups(300.0, 0.0, &large, &compact, &collapsed);
        assert_eq!(
            plan,
            vec![Density::Large, Density::Collapsed, Density::Large]
        );
    }

    #[test]
    fn mismatched_measurements_fall_back_to_large_groups() {
        let plan = fit_groups(10.0, 0.0, &LARGE, &COMPACT[..2], &COLLAPSED);
        assert_eq!(plan, vec![Density::Large; 4]);
    }
}
