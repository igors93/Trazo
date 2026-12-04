//! Individual element `RebarDetail` engineering drawings (`stations`, 2× cross-sections,
//! callout labels, bending sketches, and per-element steel schedule `N1..Nn`).
//!
//! Renders standalone vector SVG sheets (`420×297 mm` A3 or embedded inside `SheetSet` via
//! `SheetContent::RebarDetail`) for any reinforced concrete beam, column, footing, or slab.

use std::fmt::Write as _;

use crate::domain::model::Project;
use crate::domain::structure::StructureReport;

use super::cut_plan::{RebarMarkEntry, assign_marks};
use super::model3d::RebarBar3D;
use super::{ReinforcementReport, decimal, diameter_text};

/// Maximum number of cross-section cut stations per detailing sheet.
pub const MAX_DETAIL_STATIONS: usize = 6;

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Lists all reinforceable concrete elements `(host_id, label, category)` eligible for `RebarDetail`.
pub fn detailable_hosts(reinf: &ReinforcementReport) -> Vec<(u64, String, &'static str)> {
    let mut out = Vec::new();
    for b in &reinf.beams {
        out.push((b.beam_id, b.label.clone(), "Viga"));
    }
    for c in &reinf.columns {
        out.push((c.column_id, c.label.clone(), "Pilar"));
    }
    for f in &reinf.footings {
        out.push((f.footing_id, f.label.clone(), "Sapata"));
    }
    for s in &reinf.slabs {
        out.push((s.slab_id, format!("{} ({})", s.label, s.room), "Laje"));
    }
    out
}

/// Renders an individual A3 landscape reinforcement detailing sheet (elevation/plan, up to `6`
/// cross-sections at 2× zoom, callout marks `N1..Nn`, bending diagram sketches, and bar list).
pub fn render_element_detail_svg(
    project: &Project,
    _structure: &StructureReport,
    reinf: &ReinforcementReport,
    bars3d: &[RebarBar3D],
    host_id: u64,
    stations_m: &[f64],
) -> Result<String, String> {
    let (_map, marks) = assign_marks(bars3d);
    let host_marks: Vec<&RebarMarkEntry> = marks.iter().filter(|m| m.host_id == host_id).collect();

    let (title, dim_summary, span_m, sec_w_m, sec_h_m, is_beam, is_col) =
        if let Some(b) = reinf.beams.iter().find(|b| b.beam_id == host_id) {
            (
                format!("DETALHE EXECUTIVO PRELIMINAR — VIGA {}", b.label),
                format!(
                    "Seção {:.0}×{:.0} cm · Vão {:.2} m · Inf. {} · Sup. {}/{} · Est. {}",
                    b.width_m * 100.0,
                    b.height_m * 100.0,
                    b.length_m,
                    b.bottom.notation(),
                    b.top.left().notation(),
                    b.top.right().notation(),
                    b.stirrups.notation()
                ),
                b.length_m,
                b.width_m,
                b.height_m,
                true,
                false,
            )
        } else if let Some(c) = reinf.columns.iter().find(|c| c.column_id == host_id) {
            (
                format!("DETALHE EXECUTIVO PRELIMINAR — PILAR {}", c.label),
                format!(
                    "Seção {:.0}×{:.0} cm · Altura {:.2} m · Long. {} (l0={:.0} cm) · Est. {}",
                    c.width_m * 100.0,
                    c.depth_m * 100.0,
                    c.height_m,
                    c.longitudinal.notation(),
                    c.lap_length_m * 100.0,
                    c.ties.notation()
                ),
                c.height_m,
                c.width_m,
                c.depth_m,
                false,
                true,
            )
        } else if let Some(f) = reinf.footings.iter().find(|f| f.footing_id == host_id) {
            (
                format!("DETALHE EXECUTIVO PRELIMINAR — SAPATA {}", f.label),
                format!(
                    "Base {:.0}×{:.0} cm · h={:.0} cm · X: {} · Y: {}",
                    f.width_m * 100.0,
                    f.depth_m * 100.0,
                    f.height_m * 100.0,
                    f.bars_x.notation(),
                    f.bars_y.notation()
                ),
                f.width_m,
                f.depth_m,
                f.height_m,
                false,
                false,
            )
        } else if let Some(s) = reinf.slabs.iter().find(|s| s.slab_id == host_id) {
            (
                format!(
                    "DETALHE EXECUTIVO PRELIMINAR — LAJE {} ({})",
                    s.label, s.room
                ),
                format!(
                    "Principal {} · Distribuição {}",
                    s.main.notation(),
                    s.distribution.notation()
                ),
                3.0,
                1.0,
                0.12,
                false,
                false,
            )
        } else {
            return Err(format!("Elemento de concreto #{host_id} não encontrado."));
        };

    let mut stations: Vec<f64> = stations_m
        .iter()
        .copied()
        .filter(|x| x.is_finite() && *x >= 0.0 && *x <= span_m + 1e-4)
        .take(MAX_DETAIL_STATIONS)
        .collect();
    if stations.is_empty() {
        if is_beam {
            stations = vec![span_m * 0.15, span_m * 0.50];
        } else {
            stations = vec![span_m * 0.50];
        }
    }

    let host_mass: f64 = host_marks.iter().map(|m| m.mass_kg).sum();
    let fck = project.structure.settings.fck_mpa;
    let mut svg = String::with_capacity(14_000);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="420mm" height="297mm" viewBox="0 0 420 297">"#
    );
    let _ = writeln!(
        svg,
        r#"  <style>
    .bg {{ fill: #ffffff; }}
    .frame {{ fill: none; stroke: #1f2937; stroke-width: 0.45; }}
    .panel {{ fill: #f8fafc; stroke: #cbd5e1; stroke-width: 0.35; rx: 1.2; }}
    .title {{ fill: #0f172a; font-family: "DejaVu Sans", Arial, sans-serif; font-size: 5.8px; font-weight: 700; }}
    .sub {{ fill: #475569; font-family: "DejaVu Sans", Arial, sans-serif; font-size: 3.3px; }}
    .hdr {{ fill: #0f172a; font-family: "DejaVu Sans", Arial, sans-serif; font-size: 3.9px; font-weight: 700; }}
    .txt {{ fill: #1e293b; font-family: "DejaVu Sans", Arial, sans-serif; font-size: 3.0px; }}
    .txt-b {{ fill: #0f172a; font-family: "DejaVu Sans", Arial, sans-serif; font-size: 3.1px; font-weight: 700; }}
    .dim {{ fill: #334155; font-family: "DejaVu Sans", Arial, sans-serif; font-size: 2.8px; }}
    .conc {{ fill: #e2e8f0; stroke: #334155; stroke-width: 0.4; }}
    .bar-b {{ fill: none; stroke: #dc2626; stroke-width: 0.7; stroke-linecap: round; }}
    .bar-t {{ fill: none; stroke: #b45309; stroke-width: 0.65; stroke-linecap: round; }}
    .stirrup {{ fill: none; stroke: #0284c7; stroke-width: 0.42; }}
    .dot-b {{ fill: #dc2626; stroke: #7f1d1d; stroke-width: 0.2; }}
    .dot-t {{ fill: #b45309; stroke: #78350f; stroke-width: 0.2; }}
    .cut-line {{ stroke: #0f766e; stroke-width: 0.35; stroke-dasharray: 2.0 1.2; }}
    .sketch {{ fill: none; stroke: #1d4ed8; stroke-width: 0.55; stroke-linejoin: round; }}
    .tbl-hdr {{ fill: #e2e8f0; }}
    .tbl-grid {{ stroke: #cbd5e1; stroke-width: 0.22; }}
  </style>"#
    );
    let _ = writeln!(
        svg,
        r#"  <rect class="bg" x="0" y="0" width="420" height="297"/>"#
    );
    let _ = writeln!(
        svg,
        r#"  <rect class="frame" x="8" y="8" width="404" height="281"/>"#
    );

    // Header
    let _ = writeln!(
        svg,
        r#"  <text class="title" x="14" y="18">{}</text>"#,
        escape_xml(&title)
    );
    let _ = writeln!(
        svg,
        r#"  <text class="sub" x="14" y="24">{}  ·  Concreto C{:.0}  ·  Aço CA-50/CA-60</text>"#,
        escape_xml(&dim_summary),
        fck
    );
    let _ = writeln!(
        svg,
        r#"  <text class="txt-b" x="406" y="18" text-anchor="end">Massa do elemento: {} kg</text>"#,
        decimal(host_mass, 1)
    );

    // Panel 1: Main Elevation / Plan View (left top: x=14..264, y=30..155)
    let _ = writeln!(
        svg,
        r#"  <rect class="panel" x="14" y="30" width="250" height="125"/>"#
    );
    let _ = writeln!(
        svg,
        r#"  <text class="hdr" x="19" y="37">1. ELEVAÇÃO / VISTA LONGITUDINAL E POSIÇÃO DOS CORTES</text>"#
    );

    let ox = 28.0_f64;
    let oy = 62.0_f64;
    let draw_w = 216.0_f64;
    let draw_h = 56.0_f64;
    let elev_sx = draw_w / span_m.max(0.5);
    let elev_sz = (draw_h / sec_h_m.max(0.15)).min(elev_sx * 2.5);
    let concrete_h = (sec_h_m * elev_sz).clamp(16.0, 56.0);
    let _ = writeln!(
        svg,
        r#"  <rect class="conc" x="{ox:.1}" y="{oy:.1}" width="{draw_w:.1}" height="{concrete_h:.1}"/>"#
    );

    // Draw top & bottom longitudinal bars + hooks + stirrups across elevation.
    let bar_top_y = oy + 4.5;
    let bar_bot_y = oy + concrete_h - 4.5;
    let _ = writeln!(
        svg,
        r#"  <polyline class="bar-b" points="{:.1},{:.1} {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}"/>"#,
        ox + 2.0,
        bar_top_y + 4.0,
        ox + 2.0,
        bar_bot_y,
        ox + draw_w - 2.0,
        bar_bot_y,
        ox + draw_w - 2.0,
        bar_top_y + 4.0
    );
    let _ = writeln!(
        svg,
        r#"  <polyline class="bar-t" points="{:.1},{:.1} {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}"/>"#,
        ox + 2.0,
        bar_bot_y - 4.0,
        ox + 2.0,
        bar_top_y,
        ox + draw_w - 2.0,
        bar_top_y,
        ox + draw_w - 2.0,
        bar_bot_y - 4.0
    );
    for k in 0..=16 {
        let sx = ox + 6.0 + (draw_w - 12.0) * (k as f64 / 16.0);
        let _ = writeln!(
            svg,
            r#"  <line class="stirrup" x1="{sx:.1}" y1="{:.1}" x2="{sx:.1}" y2="{:.1}"/>"#,
            oy + 2.5,
            oy + concrete_h - 2.5
        );
    }

    // Section cut station markers & callout stack.
    for (idx, &st_m) in stations.iter().enumerate() {
        let letter = char::from_u32(('A' as u32) + idx as u32).unwrap_or('A');
        let sx = ox + (st_m / span_m.max(0.2)) * draw_w;
        let _ = writeln!(
            svg,
            r#"  <line class="cut-line" x1="{sx:.1}" y1="{:.1}" x2="{sx:.1}" y2="{:.1}"/>"#,
            oy - 6.0,
            oy + concrete_h + 7.0
        );
        let _ = writeln!(
            svg,
            r#"  <text class="txt-b" x="{sx:.1}" y="{:.1}" text-anchor="middle">Corte {letter}-{letter} ({:.2} m)</text>"#,
            oy - 7.5,
            st_m
        );
    }

    // Callout stack on right inside Panel 1
    let mut call_y = oy + concrete_h + 15.0;
    for mark in host_marks.iter().take(4) {
        let _ = writeln!(
            svg,
            r#"  <text class="txt" x="22" y="{call_y:.1}">• {} ({}): {} Ø{} mm · c = {} cm · massa {} kg</text>"#,
            escape_xml(&mark.mark),
            escape_xml(&mark.role_label),
            mark.count,
            diameter_text(mark.diameter_mm),
            decimal(mark.unit_length_m * 100.0, 0),
            decimal(mark.mass_kg, 2)
        );
        call_y += 5.0;
    }

    // Panel 2: 2× Cross Sections at each Station (right top: x=268..406, y=30..155)
    let _ = writeln!(
        svg,
        r#"  <rect class="panel" x="268" y="30" width="138" height="125"/>"#
    );
    let _ = writeln!(
        svg,
        r#"  <text class="hdr" x="273" y="37">2. SEÇÕES TRANSVERSAIS (2× AMPLIADAS)</text>"#
    );
    let sec_slot_w = if stations.len() > 1 { 62.0 } else { 110.0 };
    for (idx, &st_m) in stations.iter().take(2).enumerate() {
        let letter = char::from_u32(('A' as u32) + idx as u32).unwrap_or('A');
        let sx = 282.0 + (idx as f64) * (sec_slot_w + 6.0);
        let sy = 56.0;
        let box_scale = (44.0 / sec_h_m.max(sec_w_m).max(0.15)).min(95.0);
        let rw = (sec_w_m * box_scale).clamp(14.0, 38.0);
        let rh = (sec_h_m * box_scale).clamp(18.0, 56.0);
        let _ = writeln!(
            svg,
            r#"  <rect class="conc" x="{sx:.1}" y="{sy:.1}" width="{rw:.1}" height="{rh:.1}"/>"#
        );
        let _ = writeln!(
            svg,
            r#"  <rect class="stirrup" x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="0.8"/>"#,
            sx + 2.5,
            sy + 2.5,
            (rw - 5.0).max(4.0),
            (rh - 5.0).max(4.0)
        );
        // Bottom & top dot pairs
        let dot_cols = 2 + usize::from(is_col);
        for d in 0..dot_cols {
            let dx = sx + 4.0 + (rw - 8.0) * (d as f64 / (dot_cols - 1).max(1) as f64);
            let _ = writeln!(
                svg,
                r#"  <circle class="dot-b" cx="{dx:.1}" cy="{:.1}" r="1.2"/>"#,
                sy + rh - 4.0
            );
            let _ = writeln!(
                svg,
                r#"  <circle class="dot-t" cx="{dx:.1}" cy="{:.1}" r="1.1"/>"#,
                sy + 4.0
            );
        }
        let _ = writeln!(
            svg,
            r#"  <text class="dim" x="{:.1}" y="{:.1}" text-anchor="middle">Seção {letter}-{letter} (x={:.2} m)</text>"#,
            sx + rw * 0.5,
            sy + rh + 6.5,
            st_m
        );
        let _ = writeln!(
            svg,
            r#"  <text class="dim" x="{:.1}" y="{:.1}" text-anchor="middle">{:.0}×{:.0} cm</text>"#,
            sx + rw * 0.5,
            sy + rh + 10.5,
            sec_w_m * 100.0,
            sec_h_m * 100.0
        );
    }

    // Panel 3: Bending Sketches + Element Steel Schedule (bottom: x=14..406, y=160..283)
    let _ = writeln!(
        svg,
        r#"  <rect class="panel" x="14" y="160" width="392" height="123"/>"#
    );
    let _ = writeln!(
        svg,
        r#"  <text class="hdr" x="19" y="167">3. CROQUIS DE DOBRAMENTO E RELAÇÃO DE AÇO DO ELEMENTO (N1..Nn)</text>"#
    );

    let mut row_y = 174.0;
    let _ = writeln!(
        svg,
        r#"  <rect class="tbl-hdr" x="19" y="{row_y:.1}" width="382" height="7"/>"#
    );
    for (col_x, text) in [
        (22.0, "Pos."),
        (38.0, "Aço / Bitola"),
        (72.0, "Qtd."),
        (90.0, "Compr. unit."),
        (120.0, "Total (m)"),
        (148.0, "Massa (kg)"),
        (182.0, "Trechos (cm) e Croqui"),
    ] {
        let _ = writeln!(
            svg,
            r#"  <text class="txt-b" x="{col_x:.1}" y="{:.1}">{text}</text>"#,
            row_y + 4.8
        );
    }
    row_y += 8.0;

    for mark in host_marks.iter().take(7) {
        let _ = writeln!(
            svg,
            r#"  <text class="txt-b" x="22" y="{:.1}">{}</text>"#,
            row_y + 5.5,
            escape_xml(&mark.mark)
        );
        let _ = writeln!(
            svg,
            r#"  <text class="txt" x="38" y="{:.1}">{} Ø{}</text>"#,
            row_y + 5.5,
            escape_xml(&mark.grade),
            diameter_text(mark.diameter_mm)
        );
        let _ = writeln!(
            svg,
            r#"  <text class="txt" x="72" y="{:.1}">{}</text>"#,
            row_y + 5.5,
            mark.count
        );
        let _ = writeln!(
            svg,
            r#"  <text class="txt" x="90" y="{:.1}">{:.0} cm</text>"#,
            row_y + 5.5,
            mark.unit_length_m * 100.0
        );
        let _ = writeln!(
            svg,
            r#"  <text class="txt" x="120" y="{:.1}">{}</text>"#,
            row_y + 5.5,
            decimal(mark.total_length_m, 2)
        );
        let _ = writeln!(
            svg,
            r#"  <text class="txt" x="148" y="{:.1}">{}</text>"#,
            row_y + 5.5,
            decimal(mark.mass_kg, 2)
        );
        let _ = writeln!(
            svg,
            r#"  <text class="txt" x="182" y="{:.1}">{}</text>"#,
            row_y + 5.5,
            escape_xml(&mark.shape.label_cm())
        );

        // Mini bending diagram sketch at x=335..395
        if mark.shape.closed {
            let _ = writeln!(
                svg,
                r#"  <rect class="sketch" x="345" y="{:.1}" width="18" height="9" rx="0.6"/>"#,
                row_y + 1.0
            );
        } else if mark.shape.legs_mm.len() >= 3 {
            let _ = writeln!(
                svg,
                r#"  <polyline class="sketch" points="342,{:.1} 342,{:.1} 388,{:.1} 388,{:.1}"/>"#,
                row_y + 2.0,
                row_y + 9.0,
                row_y + 9.0,
                row_y + 2.0
            );
        } else {
            let _ = writeln!(
                svg,
                r#"  <line class="sketch" x1="342" y1="{:.1}" x2="388" y2="{:.1}"/>"#,
                row_y + 5.5,
                row_y + 5.5
            );
        }
        let _ = writeln!(
            svg,
            r#"  <line class="tbl-grid" x1="19" y1="{:.1}" x2="401" y2="{:.1}"/>"#,
            row_y + 12.0,
            row_y + 12.0
        );
        row_y += 13.0;
    }

    let _ = writeln!(svg, "</svg>");
    Ok(svg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;
    use crate::domain::reinforcement::build_reinforcement_report;
    use crate::domain::reinforcement::model3d::build_rebar_3d;

    #[test]
    fn detail_sheet_renders_valid_svg_with_stations_and_bending_marks() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project.generate_structure();
        let st = project.structure_report();
        let reinf = build_reinforcement_report(&project, &st);
        let bars3d = build_rebar_3d(&project, &st, &reinf);
        let first_beam = reinf.beams[0].beam_id;
        let svg =
            render_element_detail_svg(&project, &st, &reinf, &bars3d, first_beam, &[0.5, 2.0])
                .expect("detail svg");
        assert!(svg.contains("<svg"));
        assert!(svg.contains("Corte A-A"));
        assert!(svg.contains("Corte B-B"));
        assert!(svg.contains("N1"));
    }
}
