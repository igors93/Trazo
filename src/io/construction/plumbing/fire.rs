//! CBPMESP IT-22/2025 fire hydrant sheet rendered on A3 landscape when fire
//! protection is active (`hydrant_design(project)` returns `Some`).

use std::fmt::Write as _;

use super::{Plan, draw_building, label, wrap};
use crate::domain::model::Project;
use crate::domain::plumbing::hydrant::hydrant_design;
use crate::io::construction::{Drawn, INK, MUTED, Sheet, decimal};

use super::points::TABLE_W;

const FIRE: &str = "#c92a2a";

pub(crate) fn fire_drawing(project: &Project) -> Option<Drawn> {
    let fire = hydrant_design(project)?;
    let mut sheet = Sheet::new();
    let (ax, ay, aw, ah) = sheet.area;
    let extent = project
        .walls
        .iter()
        .flat_map(|w| [w.start, w.end])
        .chain(fire.hydrants.iter().map(|h| h.at))
        .chain(project.plumbing.tank_at);
    let plan = Plan::new(extent, (ax, ay, aw - TABLE_W - 6.0, ah));
    draw_building(&mut sheet, project, &plan);

    let tank_at = project.plumbing.tank_at.unwrap_or_else(|| {
        fire.hydrants
            .first()
            .map_or(crate::domain::geometry::Point::ORIGIN, |h| h.at)
    });
    let tp = plan.pt(tank_at);
    sheet.rect((tp.0 - 2.6, tp.1 - 2.6, 5.2, 5.2), "#fff5f5", FIRE, 0.45);
    label(
        &mut sheet,
        (tp.0 + 3.4, tp.1 - 1.5),
        2.3,
        FIRE,
        &format!("RTI {:.0} m³", fire.reserve_m3),
    );

    for node in &fire.hydrants {
        let hp = plan.pt(node.at);
        let corner = plan.pt(crate::domain::geometry::Point::new(node.at.x, tank_at.y));
        sheet.line(tp, corner, FIRE, 0.55, None);
        sheet.line(corner, hp, FIRE, 0.55, None);
        let _ = writeln!(
            sheet.svg,
            "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"2.00\" fill=\"#ffe3e3\" stroke=\"{FIRE}\" stroke-width=\"0.45\"/>",
            hp.0, hp.1
        );
        label(
            &mut sheet,
            (hp.0 + 2.8, hp.1 + 1.0),
            2.3,
            FIRE,
            &format!(
                "{} · DN {:.0} ({:.1} mca)",
                node.label, fire.main_dn_mm, node.required_pump_mca
            ),
        );
    }

    // Side technical card.
    let tx = ax + aw - TABLE_W;
    let mut y = ay + 6.0;
    sheet.text(tx, y, 3.2, true, INK, "Combate a Incêndio · CBPMESP IT-22");
    y += 5.0;
    for line in [
        format!(
            "Tipo {}: coluna {}, área {:.0} m²",
            fire.system_type, fire.occupation_col, fire.built_area_m2
        ),
        format!(
            "RTI: {} m³ · {}: {} L/min",
            decimal(fire.reserve_m3, 0),
            crate::domain::plumbing::hydrant::jets_text(fire.jets),
            decimal(fire.design_flow_l_min, 0)
        ),
        format!(
            "Tubo DN {:.0} ({}) · C = {:.0}",
            fire.main_dn_mm, fire.pipe_material, fire.hazen_c
        ),
        format!(
            "Velocidade: {} m/s (máx. {:.1})",
            decimal(fire.velocity_m_s, 2),
            fire.max_speed_limit
        ),
        format!(
            "Esguicho Ø{:.0} mm · Mangueira Ø{:.0} mm × {:.0} m",
            fire.nozzle_dn, fire.hose_dn, fire.hose_length_m
        ),
        format!(
            "Altura manométrica req.: {} mca",
            decimal(fire.required_head_mca, 1)
        ),
    ] {
        for w in wrap(&line, 36) {
            sheet.text(tx, y, 2.5, false, MUTED, &w);
            y += 3.8;
        }
        y += 0.8;
    }

    Some(Drawn {
        sheet,
        title: "Combate a Incêndio (Hidrantes IT-22)".to_owned(),
        scale: plan.scale.label(),
    })
}
