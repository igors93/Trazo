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
                let raw_dir = Vec3::new(dx, dy, dz);
                if raw_dir.length() <= 1e-6 {
                    return Err("'dx', 'dy' e 'dz' não podem ser todos zero.".to_owned());
                }
                let ray = Ray3 {
                    origin: Vec3::new(ox, oy, oz),
                    dir: raw_dir.normalized(),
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
                let proj = match text(args, "projecao")
                    .map(|p| p.to_lowercase())
                    .as_deref()
                {
                    Some("axonometrica" | "axonométrica" | "orto") => Projection3D::Axonometric,
                    Some("perspectiva" | "persp") => Projection3D::default(),
                    Some(other) => {
                        return Err(format!(
                            "'projecao' inválida ('{other}'): use 'perspectiva' ou 'axonometrica'."
                        ));
                    }
                    None => self.view3d.camera.projection,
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
            "salvar_camera" => {
                let name = text(args, "nome").unwrap_or_default();
                let ex = number(args, "olho_x")?.unwrap_or(self.view3d.camera.eye.x as f64);
                let ey = number(args, "olho_y")?.unwrap_or(-self.view3d.camera.eye.y as f64);
                let ez = number(args, "olho_z")?.unwrap_or(1.60);
                let tx = number(args, "alvo_x")?.unwrap_or(self.view3d.camera.target.x as f64);
                let ty = number(args, "alvo_y")?.unwrap_or(-self.view3d.camera.target.y as f64);
                let tz = number(args, "alvo_z")?.unwrap_or(1.50);
                let focal = number(args, "distancia_focal_mm")?.unwrap_or(35.0) as f32;
                let ortho = match text(args, "projecao")
                    .map(|p| p.to_lowercase())
                    .as_deref()
                {
                    Some("axonometrica" | "axonométrica" | "orto") => true,
                    Some("perspectiva" | "persp") | None => false,
                    Some(other) => {
                        return Err(format!(
                            "'projecao' inválida ('{other}'): use 'perspectiva' ou 'axonometrica'."
                        ));
                    }
                };
                let sheet = text(args, "prancha_ref");
                let style = self.view3d.style;
                self.apply_change(None, |project| {
                    let id = project.add_camera_3d(
                        &name,
                        crate::domain::geometry::Point::new(ex, ey),
                        ez,
                        crate::domain::geometry::Point::new(tx, ty),
                        tz,
                        focal,
                        ortho,
                        style,
                        sheet.clone(),
                    )?;
                    Ok(super::Change::new(format!("Câmera 3D salva (id {id})."))
                        .data(json!({ "id": id, "distancia_focal_mm": focal })))
                })
            }
            "listar_cameras" => {
                let list: Vec<Value> = self
                    .project
                    .views
                    .cameras_3d
                    .iter()
                    .map(|c| {
                        json!({
                            "id": c.id,
                            "nome": c.name,
                            "olho": [c.eye_plan.x, c.eye_plan.y, c.eye_height_m],
                            "alvo": [c.target_plan.x, c.target_plan.y, c.target_height_m],
                            "distancia_focal_mm": c.focal_length_mm,
                            "ortografica": c.orthographic,
                            "prancha_ref": c.target_sheet,
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!("{} câmera(s) 3D salva(s).", list.len()))
                    .with_structured(json!({ "cameras": list })))
            }
            "exportar_camera_pdf" => {
                let id = super::element_id(args, "id")?;
                let cam = self
                    .project
                    .views
                    .cameras_3d
                    .iter()
                    .find(|c| c.id == id)
                    .ok_or("Câmera 3D não encontrada.")?
                    .clone();
                let svg = crate::domain::views::camera_3d_svg(&self.project, &cam)?;
                let path = match text(args, "caminho") {
                    Some(p) => resolve_path(&p, "pdf"),
                    None => unique_path(documents_dir().join(format!(
                        "{}-{}.pdf",
                        file_stem(&self.project.name),
                        file_stem(&cam.name)
                    ))),
                };
                ensure_parent(&path)?;
                crate::domain::views::export_view_pdf(&svg, &path)?;
                Ok(ToolOutput::ok(format!(
                    "Câmera 3D '{}' exportada em PDF: {}",
                    cam.name,
                    path.display()
                ))
                .with_structured(json!({
                    "id": id,
                    "caminho": path.display().to_string(),
                })))
            }
            "configurar_visual" => {
                if let Some(raw) = text(args, "estilo") {
                    self.view3d.style = match raw.trim().to_lowercase().as_str() {
                        "sombreado" | "shaded" => crate::domain::view3d::VisualStyle3D::Shaded,
                        "linha_oculta" | "hidden_line" => {
                            crate::domain::view3d::VisualStyle3D::HiddenLine
                        }
                        "aramado" | "wireframe" => crate::domain::view3d::VisualStyle3D::Wireframe,
                        "cores_consistentes" | "consistent_colors" => {
                            crate::domain::view3d::VisualStyle3D::ConsistentColors
                        }
                        _ => {
                            return Err(
                                "'estilo' deve ser sombreado, linha_oculta, aramado ou cores_consistentes."
                                    .to_owned(),
                            );
                        }
                    };
                }
                if let Some(s) = args.get("silhuetas").and_then(Value::as_bool) {
                    self.view3d.silhouettes = s;
                }
                if let Some(ao) = args.get("ssao").and_then(Value::as_bool) {
                    self.view3d.ambient_shadows = ao;
                }
                if let Some(f) = number(args, "distancia_focal_mm")? {
                    self.view3d.camera.projection = Projection3D::from_focal_mm(f as f32);
                }
                Ok(ToolOutput::ok(format!(
                    "Estilo 3D configurado: {} (silhuetas={}, SSAO={}).",
                    self.view3d.style.label(),
                    self.view3d.silhouettes,
                    self.view3d.ambient_shadows
                )))
            }
            "section_box" => {
                self.sync_3d_scene();
                let mut sb = self.view3d.section_box;
                if let Some(en) = args.get("ativo").and_then(Value::as_bool) {
                    sb.enabled = en;
                }
                if let Some(v) = number(args, "min_x")?.filter(|v| v.is_finite()) {
                    sb.min.x = v as f32;
                }
                if let Some(v) = number(args, "max_x")?.filter(|v| v.is_finite()) {
                    sb.max.x = v as f32;
                }
                if let Some(v) = number(args, "min_y")?.filter(|v| v.is_finite()) {
                    sb.min.y = v as f32;
                }
                if let Some(v) = number(args, "max_y")?.filter(|v| v.is_finite()) {
                    sb.max.y = v as f32;
                }
                if let Some(v) = number(args, "min_z")?.filter(|v| v.is_finite()) {
                    sb.min.z = v as f32;
                }
                if let Some(v) = number(args, "max_z")?.filter(|v| v.is_finite()) {
                    sb.max.z = v as f32;
                }
                if sb.min.x >= sb.max.x || sb.min.y >= sb.max.y || sb.min.z >= sb.max.z {
                    return Err(
                        "Section Box inválido: 'min_x < max_x', 'min_y < max_y' e 'min_z < max_z' são obrigatórios."
                            .to_owned(),
                    );
                }
                self.view3d.section_box = sb;
                let caps = crate::domain::view3d::caps::build_section_box_caps(
                    &self.view3d.scene,
                    self.view3d.section_box,
                );
                Ok(ToolOutput::ok(format!(
                    "Section Box {}: {} face(s) cortada(s) com cap hachurado.",
                    if self.view3d.section_box.enabled {
                        "ativado"
                    } else {
                        "desativado"
                    },
                    caps.cut_faces_count
                ))
                .with_structured(json!({
                    "ativo": self.view3d.section_box.enabled,
                    "faces_cortadas": caps.cut_faces_count,
                })))
            }
            "pintar_face" => {
                let wall_id = super::element_id(args, "parede_id")?;
                let wall_exists = self.project.walls.iter().any(|w| w.id == wall_id)
                    || self
                        .project
                        .floors
                        .levels
                        .iter()
                        .filter(|lvl| Some(lvl.id) != self.project.floors.active_floor_id)
                        .any(|lvl| lvl.data.walls.iter().any(|w| w.id == wall_id));
                if !wall_exists {
                    return Err(format!("Parede {wall_id} não encontrada no projeto."));
                }
                let plane_id = match super::optional_count(args, "plane_id")? {
                    Some(v) => u32::try_from(v)
                        .map_err(|_| "'plane_id' excede o limite suportado (u32).".to_owned())?,
                    None => 100,
                };
                let tex_raw = text(args, "textura").unwrap_or_else(|| "tijolo".to_owned());
                let tex = crate::domain::view3d::textures::TextureKind::parse(&tex_raw)
                    .ok_or_else(|| {
                        format!(
                            "'textura' inválida ('{tex_raw}'): use lisa, tijolo, bloco, madeira, telha, concreto, piso ou imagem."
                        )
                    })?;
                let name = text(args, "nome").unwrap_or_else(|| tex.label().to_owned());
                let tile_raw = number(args, "escala_m")?.unwrap_or(0.40);
                if tile_raw <= 0.0 {
                    return Err("'escala_m' deve ser maior que zero.".to_owned());
                }
                let tile_m = (tile_raw as f32).clamp(0.05, 20.0);
                let spec = crate::domain::view3d::textures::MaterialPaintSpec {
                    name: name.clone(),
                    texture: tex,
                    base_rgba: [0.76, 0.42, 0.28, 1.0],
                    tile_size_m: tile_m,
                    image_base64: None,
                    pbr: crate::domain::view3d::textures::PbrProperties::for_material_id(
                        tex.gpu_material_id(),
                    ),
                };
                let result = self.apply_change(None, |project| {
                    project.paint_face_3d(
                        crate::domain::element::Element::Wall(wall_id),
                        plane_id,
                        spec.clone(),
                    );
                    Ok(super::Change::new(format!(
                        "Face {plane_id} da parede {wall_id} pintada com '{name}'."
                    )))
                });
                if result.is_ok() {
                    self.view3d.invalidate_scene();
                }
                result
            }
            "navegacao" => {
                self.sync_3d_scene();
                let spd = number(args, "velocidade_mps")?;
                let align_dir = if let Some(axis_raw) = text(args, "alinhar_eixo") {
                    let dir = match axis_raw.trim().to_uppercase().as_str() {
                        "+X" | "X" | "LESTE" => Vec3::new(1.0, 0.0, 0.0),
                        "-X" | "OESTE" => Vec3::new(-1.0, 0.0, 0.0),
                        "+Y" | "Y" | "NORTE" => Vec3::Y,
                        "-Y" | "SUL" => Vec3::new(0.0, -1.0, 0.0),
                        "+Z" | "Z" | "TOPO" => Vec3::Z,
                        "-Z" | "BASE" => Vec3::new(0.0, 0.0, -1.0),
                        "ISO" | "ISOMETRICA" | "ISOMÉTRICA" => {
                            Vec3::new(0.62, -0.62, 0.48).normalized()
                        }
                        _ => {
                            return Err(format!(
                                "'alinhar_eixo' inválido ('{axis_raw}'): use +X, -X, +Y, -Y, +Z, -Z ou ISO."
                            ));
                        }
                    };
                    Some(dir)
                } else {
                    None
                };
                enum WorkPlaneCmd {
                    Set(crate::domain::view3d::WorkPlaneAxis),
                    Hide,
                }
                let wp_cmd = if let Some(wp_raw) = text(args, "plano_trabalho") {
                    let cmd = match wp_raw.trim().to_uppercase().as_str() {
                        "XY" => WorkPlaneCmd::Set(crate::domain::view3d::WorkPlaneAxis::XY),
                        "XZ" => WorkPlaneCmd::Set(crate::domain::view3d::WorkPlaneAxis::XZ),
                        "YZ" => WorkPlaneCmd::Set(crate::domain::view3d::WorkPlaneAxis::YZ),
                        "OCULTAR" | "OFF" => WorkPlaneCmd::Hide,
                        _ => {
                            return Err(format!(
                                "'plano_trabalho' inválido ('{wp_raw}'): use XY, XZ, YZ ou OCULTAR."
                            ));
                        }
                    };
                    Some(cmd)
                } else {
                    None
                };
                if let Some(v) = args.get("vinculado_3d").and_then(Value::as_bool) {
                    self.view3d.linked_split = v;
                    if v {
                        self.view3d.open = true;
                    }
                }
                if let Some(f) = args.get("fly_mode").and_then(Value::as_bool)
                    && self.view3d.fly.active != f
                {
                    self.view3d.fly.toggle(&mut self.view3d.camera);
                }
                if let Some(spd) = spd {
                    self.view3d.fly.speed_mps = (spd as f32).clamp(0.5, 20.0);
                }
                if let Some(dir) = align_dir {
                    crate::app::view3d::triad::apply_triad_action(
                        crate::app::view3d::triad::TriadAction::SnapView(dir),
                        &mut self.view3d.camera,
                        &mut self.view3d.work_plane,
                        self.view3d.scene.bounds,
                    );
                }
                if let Some(cmd) = wp_cmd {
                    match cmd {
                        WorkPlaneCmd::Set(axis) => {
                            crate::app::view3d::triad::apply_triad_action(
                                crate::app::view3d::triad::TriadAction::SetWorkPlane(axis),
                                &mut self.view3d.camera,
                                &mut self.view3d.work_plane,
                                self.view3d.scene.bounds,
                            );
                        }
                        WorkPlaneCmd::Hide => {
                            self.view3d.work_plane.visible = false;
                        }
                    }
                }
                Ok(ToolOutput::ok(format!(
                    "Navegação 3D: vinculado={}, fly_mode={} ({:.1} m/s), plano_trabalho={:?} (visivel={}).",
                    self.view3d.linked_split,
                    self.view3d.fly.active,
                    self.view3d.fly.speed_mps,
                    self.view3d.work_plane.axis,
                    self.view3d.work_plane.visible,
                ))
                .with_structured(json!({
                    "vinculado_3d": self.view3d.linked_split,
                    "fly_mode": self.view3d.fly.active,
                    "velocidade_mps": (self.view3d.fly.speed_mps * 10.0).round() / 10.0,
                    "plano_trabalho": format!("{:?}", self.view3d.work_plane.axis),
                    "plano_visivel": self.view3d.work_plane.visible,
                })))
            }
            _ => Err(
                "Informe 'acao': consultar, abrir, fechar, selecionar_raio, renderizar_png, salvar_camera, listar_cameras, exportar_camera_pdf, configurar_visual, section_box, pintar_face ou navegacao."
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

    #[test]
    fn mcp_vista_3d_t34_cameras_section_box_styles_and_face_paint() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.project = SampleProject::Sobrado.build();

        // Save perspective camera & export it to PDF sheet.
        let cam_res = app
            .tool_view_3d(&json!({
                "acao": "salvar_camera",
                "nome": "Fachada Principal",
                "olho_x": -4.0,
                "olho_y": 10.0,
                "olho_z": 2.2,
                "alvo_x": 4.0,
                "alvo_y": 3.0,
                "alvo_z": 2.0,
                "distancia_focal_mm": 28.0,
                "prancha_ref": "PR-04"
            }))
            .unwrap();
        let cam_id = cam_res.structured.unwrap()["id"].as_u64().unwrap();
        assert_eq!(app.project.views.cameras_3d.len(), 1);

        let pdf_out = std::env::temp_dir().join("trazo-mcp-camera-3d-t34.pdf");
        let _ = app
            .tool_view_3d(&json!({
                "acao": "exportar_camera_pdf",
                "id": cam_id,
                "caminho": pdf_out.to_string_lossy()
            }))
            .unwrap();
        assert!(pdf_out.exists());
        let _ = std::fs::remove_file(&pdf_out);

        // Cut house in half with Section Box and verify hatched caps are generated.
        app.sync_3d_scene();
        let mid = app.view3d.scene.bounds.center();
        let sb_res = app
            .tool_view_3d(&json!({
                "acao": "section_box",
                "ativo": true,
                "max_x": mid.x,
                "max_z": mid.z + 0.5
            }))
            .unwrap();
        assert!(
            sb_res.structured.unwrap()["faces_cortadas"]
                .as_u64()
                .unwrap()
                >= 1
        );

        // Configure visual style & paint a wall face with brick texture.
        app.tool_view_3d(&json!({
            "acao": "configurar_visual",
            "estilo": "linha_oculta",
            "silhuetas": true,
            "ssao": true,
            "distancia_focal_mm": 40.0
        }))
        .unwrap();
        let wall_id = app.project.walls[0].id;
        app.tool_view_3d(&json!({
            "acao": "pintar_face",
            "parede_id": wall_id,
            "plane_id": 100,
            "textura": "tijolo",
            "nome": "Tijolo Aparente"
        }))
        .unwrap();
        assert_eq!(app.project.views.face_paints.len(), 1);
    }

    #[test]
    fn mcp_vista_3d_t35_navigation_fly_linked_triad_and_shortcuts() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.project = SampleProject::CasaTerrea.build();

        let nav = app
            .tool_view_3d(&json!({
                "acao": "navegacao",
                "vinculado_3d": true,
                "fly_mode": true,
                "velocidade_mps": 6.5,
                "alinhar_eixo": "+Z",
                "plano_trabalho": "XZ"
            }))
            .unwrap();
        let data = nav.structured.unwrap();
        assert_eq!(data["vinculado_3d"], true);
        assert_eq!(data["fly_mode"], true);
        assert_eq!(data["velocidade_mps"], 6.5);
        assert_eq!(data["plano_trabalho"], "XZ");
        assert_eq!(data["plano_visivel"], true);
        assert!(app.view3d.linked_split);
        assert!(app.view3d.fly.active);

        // Exercise two-letter 3D shortcuts (`BX`, `PT`, `FY`, `TD`).
        app.run_key_command("section_box");
        assert!(app.view3d.section_box.enabled);
        app.run_key_command("pintar_face_3d");
        assert!(app.view3d.paint_mode);
        app.run_key_command("voo_3d");
        assert!(!app.view3d.fly.active);
        app.run_key_command("vista_3d_vinculada");
        assert!(!app.view3d.linked_split);
    }

    #[test]
    fn mcp_vista_3d_validates_inputs_and_accepts_large_plane_ids() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.project = SampleProject::CasaTerrea.build();
        let wall_id = app.project.walls[0].id;

        // Plane IDs for high wall IDs (> 155) and GPU instances (>= 1_000_000) must not hit
        // the +/- 10_000 metre coordinate cap.
        app.tool_view_3d(&json!({
            "acao": "pintar_face",
            "parede_id": wall_id,
            "plane_id": 1_000_042,
            "textura": "concreto",
            "escala_m": 0.01
        }))
        .unwrap();
        let paint = app
            .project
            .views
            .face_paints
            .iter()
            .find(|p| p.key.plane_id == 1_000_042)
            .expect("face paint with large plane_id should be stored");
        assert!((paint.material.tile_size_m - 0.05).abs() < 1e-6);

        // Non-existent wall, unknown texture, and non-positive scale must error.
        assert!(
            app.tool_view_3d(&json!({
                "acao": "pintar_face",
                "parede_id": 999_999,
                "plane_id": 100
            }))
            .is_err()
        );
        assert!(
            app.tool_view_3d(&json!({
                "acao": "pintar_face",
                "parede_id": wall_id,
                "plane_id": 100,
                "textura": "marmore_inexistente"
            }))
            .is_err()
        );
        assert!(
            app.tool_view_3d(&json!({
                "acao": "pintar_face",
                "parede_id": wall_id,
                "plane_id": 100,
                "escala_m": 0.0
            }))
            .is_err()
        );

        // Inverted section box must be rejected without corrupting prior state.
        app.sync_3d_scene();
        let prev_sb = app.view3d.section_box;
        assert!(
            app.tool_view_3d(&json!({
                "acao": "section_box",
                "ativo": true,
                "min_x": 10.0,
                "max_x": 5.0
            }))
            .is_err()
        );
        assert_eq!(app.view3d.section_box, prev_sb);

        // Zero direction vector in selecionar_raio must be rejected.
        assert!(
            app.tool_view_3d(&json!({
                "acao": "selecionar_raio",
                "dx": 0.0,
                "dy": 0.0,
                "dz": 0.0
            }))
            .is_err()
        );

        // Accented and shorthand orthographic projections in salvar_camera.
        app.tool_view_3d(&json!({
            "acao": "salvar_camera",
            "nome": "Orto Acento",
            "projecao": "axonométrica"
        }))
        .unwrap();
        app.tool_view_3d(&json!({
            "acao": "salvar_camera",
            "nome": "Orto Curta",
            "projecao": "orto"
        }))
        .unwrap();
        assert!(app.project.views.cameras_3d.iter().all(|c| c.orthographic));

        // Invalid navigation options must error without mutating linked_split.
        assert!(!app.view3d.linked_split);
        assert!(
            app.tool_view_3d(&json!({
                "acao": "navegacao",
                "vinculado_3d": true,
                "alinhar_eixo": "INVALIDO"
            }))
            .is_err()
        );
        assert!(!app.view3d.linked_split);
        assert!(
            app.tool_view_3d(&json!({
                "acao": "navegacao",
                "vinculado_3d": true,
                "plano_trabalho": "WW"
            }))
            .is_err()
        );
        assert!(!app.view3d.linked_split);
    }
}
