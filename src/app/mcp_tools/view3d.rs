//! MCP tool `vista_3d`: headless 3D scene inspection, discipline filtering,
//! BVH ray picking, and PNG rendering (T-33, extended in T-34/T-35).

use serde_json::{Value, json};

use super::{documents_dir, ensure_parent, file_stem, number, resolve_path, text, unique_path};
use crate::app::FloorPlanApp;
use crate::domain::view3d::{
    Camera3D, DisciplineFilter3D, Projection3D, RasterOptions, Ray3, Scene3D, Vec3,
    raster::rasterize,
};
use crate::mcp::ToolOutput;

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_view_3d(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "consultar".to_owned())
            .to_lowercase();

        if let Some(disc_raw) = text(args, "disciplina") {
            let filter = DisciplineFilter3D::parse(&disc_raw).ok_or(
                "'disciplina' deve ser: todos, arquitetura, estrutura, eletrica ou hidraulica.",
            )?;
            self.view3d.filter = filter;
        }

        match action.as_str() {
            "abrir" => {
                self.view3d.open = true;
                self.sync_3d_scene();
                Ok(ToolOutput::ok(
                    "Vista 3D aberta e sincronizada com a planta.",
                ))
            }
            "fechar" => {
                self.view3d.open = false;
                Ok(ToolOutput::ok("Vista 3D fechada."))
            }
            "consultar" | "info" => {
                self.sync_3d_scene();
                let st = self.view3d.scene.stats;
                let b = self.view3d.scene.bounds;
                Ok(ToolOutput::ok(format!(
                    "Cena 3D ({}): {} triângulos opacos, {} translúcidos, {} instâncias GPU ({:.1} ms).",
                    self.view3d.filter.label(),
                    st.opaque_triangles,
                    st.translucent_triangles,
                    st.instances,
                    st.build_ms,
                ))
                .with_structured(json!({
                    "aberta": self.view3d.open,
                    "disciplina": self.view3d.filter.label(),
                    "triangulos_opacos": st.opaque_triangles,
                    "triangulos_translucidos": st.translucent_triangles,
                    "instancias": st.instances,
                    "fragmentos": st.fragments,
                    "tempo_build_ms": (st.build_ms * 100.0).round() / 100.0,
                    "limites_m": {
                        "min": [b.min.x, -b.max.y, b.min.z],
                        "max": [b.max.x, -b.min.y, b.max.z],
                    }
                })))
            }
            "selecionar_raio" | "pick" => {
                self.sync_3d_scene();
                let ox = number(args, "ox")?.unwrap_or(self.view3d.camera.eye.x as f64) as f32;
                let oy = number(args, "oy")?.unwrap_or(self.view3d.camera.eye.y as f64) as f32;
                let oz = number(args, "oz")?.unwrap_or(self.view3d.camera.eye.z as f64) as f32;
                let dx = number(args, "dx")?.unwrap_or(0.0) as f32;
                let dy = number(args, "dy")?.unwrap_or(1.0) as f32;
                let dz = number(args, "dz")?.unwrap_or(0.0) as f32;
                let ray = Ray3 {
                    origin: Vec3::new(ox, oy, oz),
                    dir: Vec3::new(dx, dy, dz).normalized(),
                };
                match self
                    .view3d
                    .scene
                    .pick_ray(ray, Some(self.view3d.section_box))
                {
                    Some(hit) => {
                        if let Some(el) = hit.element {
                            self.select(el);
                        }
                        Ok(ToolOutput::ok(format!(
                            "Raio 3D atingiu elemento a {:.2} m.",
                            hit.distance
                        ))
                        .with_structured(json!({
                            "atingiu": true,
                            "distancia_m": (hit.distance * 100.0).round() / 100.0,
                            "ponto": [hit.point.x, hit.point.y, hit.point.z],
                            "normal": [hit.normal.x, hit.normal.y, hit.normal.z],
                            "plane_id": hit.plane_id,
                            "elemento": hit.element.map(|e| format!("{e:?}")),
                        })))
                    }
                    None => Ok(ToolOutput::ok("Raio 3D não atingiu nenhum elemento.")
                        .with_structured(json!({ "atingiu": false }))),
                }
            }
            "renderizar_png" | "exportar_png" => {
                let width = number(args, "largura")?
                    .unwrap_or(960.0)
                    .clamp(160.0, 2048.0) as u32;
                let height = number(args, "altura")?
                    .unwrap_or(600.0)
                    .clamp(120.0, 2048.0) as u32;
                let scene = Scene3D::build(&self.project, self.view3d.filter);
                let proj = match text(args, "projecao").as_deref() {
                    Some("axonometrica" | "axonométrica" | "orto") => Projection3D::Axonometric,
                    _ => self.view3d.camera.projection,
                };
                let cam = Camera3D::fit_bounds(scene.bounds, proj);
                let buf = rasterize(
                    &scene,
                    &cam,
                    RasterOptions {
                        width,
                        height,
                        style: self.view3d.style,
                        silhouettes: self.view3d.silhouettes,
                        ambient_shadows: self.view3d.ambient_shadows,
                        section_box: self.view3d.section_box,
                        work_plane: self.view3d.work_plane,
                        selected: self.selection,
                        budget_ms: None,
                    },
                );
                let png = buf.to_png_bytes()?;
                let path = match text(args, "caminho") {
                    Some(p) => resolve_path(&p, "png"),
                    None => unique_path(
                        documents_dir().join(format!("{}-3d.png", file_stem(&self.project.name))),
                    ),
                };
                ensure_parent(&path)?;
                std::fs::write(&path, &png).map_err(|e| format!("Falha ao salvar PNG 3D: {e}"))?;
                Ok(
                    ToolOutput::ok(format!("Renderização 3D salva em {}.", path.display()))
                        .with_structured(json!({
                            "caminho": path.display().to_string(),
                            "largura": buf.width,
                            "altura": buf.height,
                            "triangulos": buf.triangles_drawn,
                            "standins": buf.standins_drawn,
                            "frustum_culled": buf.frustum_culled,
                            "tempo_render_ms": (buf.render_ms * 100.0).round() / 100.0,
                            "bytes": png.len(),
                        })),
                )
            }
            _ => Err(
                "Informe 'acao': consultar, abrir, fechar, selecionar_raio ou renderizar_png."
                    .to_owned(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::samples::SampleProject;
    use eframe::egui;

    #[test]
    fn mcp_vista_3d_builds_picks_and_exports_png_headless() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.project = SampleProject::Sobrado.build();

        let info = app
            .tool_view_3d(&json!({ "acao": "consultar", "disciplina": "estrutura" }))
            .unwrap();
        let data = info.structured.unwrap();
        assert!(data["triangulos_opacos"].as_u64().unwrap() > 10);

        let out = std::env::temp_dir().join("trazo-mcp-3d-test.png");
        let render = app
            .tool_view_3d(&json!({
                "acao": "renderizar_png",
                "disciplina": "todos",
                "largura": 320,
                "altura": 200,
                "caminho": out.to_string_lossy(),
            }))
            .unwrap();
        assert!(render.structured.unwrap()["bytes"].as_u64().unwrap() > 500);
        assert!(out.exists());
        let _ = std::fs::remove_file(&out);
    }
}
