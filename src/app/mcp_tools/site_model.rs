//! Masses (`massa`), 3D terrain (`terreno_3d`) and property lines
//! (`limite_propriedade`), T-29.

use serde_json::{Value, json};

use super::shapes::points_of;
use super::{Change, element_id, number, resolve_path, round, text, to_model, xy};
use crate::{
    app::FloorPlanApp,
    domain::{
        massing::Mass,
        toposolid::{
            BuildingPad, PropertyLine, SpotElevation, Toposolid, dms, parse_direction, read_csv,
            read_dxf,
        },
    },
    mcp::ToolOutput,
};

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_mass(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "info".to_owned())
            .to_lowercase();
        let study_json = |project: &crate::domain::model::Project,
                          id: u64|
         -> Result<(String, Value), String> {
            let mass = project
                .masses
                .iter()
                .find(|m| m.id == id)
                .ok_or("Massa não encontrada.")?;
            let s = mass.study(project.lot_area());
            let message = format!(
                "Massa {id}: {} pavimento(s), área computável {:.2} m², projeção {:.2} m², volume {:.1} m³{}.",
                s.floors.len(),
                s.gross_area_m2,
                s.footprint_m2,
                s.volume_m3,
                match (s.floor_area_ratio, s.coverage) {
                    (Some(ca), Some(to)) => format!(
                        ", coeficiente de aproveitamento {ca:.2} e taxa de ocupação {:.1} %",
                        to * 100.0
                    ),
                    _ => " (desenhe o terreno para ter coeficiente e taxa de ocupação)".to_owned(),
                }
            );
            Ok((
                message,
                json!({
                    "id": id,
                    "pavimentos": s.floors.iter().map(|(l, a)| json!({ "nivel_m": round(*l), "area_m2": round(*a) })).collect::<Vec<_>>(),
                    "area_computavel_m2": round(s.gross_area_m2),
                    "projecao_m2": round(s.footprint_m2),
                    "volume_m3": round(s.volume_m3),
                    "coeficiente_aproveitamento": s.floor_area_ratio.map(round),
                    "taxa_ocupacao_pct": s.coverage.map(|c| round(c * 100.0)),
                    "paredes_ligadas": mass.face_walls.len(),
                    "telhado_ligado": mass.face_roof,
                }),
            ))
        };
        match action.as_str() {
            "criar" => {
                let outline = points_of(args.get("pontos").ok_or("Informe 'pontos' da base.")?)?;
                let top = match args.get("topo") {
                    Some(v) => Some(points_of(v)?),
                    None => None,
                };
                let mass = Mass {
                    id: 0,
                    name: text(args, "nome").unwrap_or_default(),
                    outline,
                    top,
                    base_m: number(args, "base")?.unwrap_or(0.0),
                    height_m: number(args, "altura")?.ok_or("Informe 'altura' em m.")?,
                    floor_height_m: number(args, "pe_direito")?.unwrap_or(3.0),
                    face_walls: Vec::new(),
                    face_room: None,
                    face_roof: None,
                };
                self.apply_change(None, |project| {
                    let id = project.add_mass(mass)?;
                    let (message, data) = study_json(project, id)?;
                    Ok(Change::new(message).data(data))
                })
            }
            "info" => {
                let id = element_id(args, "id")?;
                let (message, data) = study_json(&self.project, id)?;
                Ok(ToolOutput::ok(message).with_structured(data))
            }
            "alterar" => {
                let id = element_id(args, "id")?;
                let outline = match args.get("pontos") {
                    Some(v) => Some(points_of(v)?),
                    None => None,
                };
                let height = number(args, "altura")?;
                let floor = number(args, "pe_direito")?;
                self.apply_change(Some("A massa já era assim."), |project| {
                    let mass = project.masses.iter_mut().find(|m| m.id == id).ok_or("Massa não encontrada.")?;
                    if let Some(o) = outline {
                        mass.outline = o;
                    }
                    if let Some(h) = height {
                        mass.height_m = h;
                    }
                    if let Some(f) = floor {
                        mass.floor_height_m = f;
                    }
                    mass.check()?;
                    let (message, data) = study_json(project, id)?;
                    Ok(Change::new(message).data(data))
                })
            }
            "paredes_pela_face" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    let (walls, room) = project.mass_walls_and_floor(id)?;
                    Ok(Change::new(format!("{walls} parede(s) e o piso (cômodo {room}) pelas faces da massa.")))
                })
            }
            "telhado_pela_face" => {
                let id = element_id(args, "id")?;
                let pitch = number(args, "inclinacao")?.unwrap_or(30.0);
                self.apply_change(None, |project| {
                    let roof = project.mass_roof(id, pitch)?;
                    Ok(Change::new(format!("Telhado {roof} no topo da massa.")))
                })
            }
            "atualizar" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Nada a atualizar."), |project| {
                    let problems = project.update_mass_faces(id)?;
                    Ok(Change::new(if problems.is_empty() {
                        "Paredes e telhado acompanharam as faces da massa.".to_owned()
                    } else {
                        format!("Atualizado, mas: {}", problems.join(" "))
                    }))
                })
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Massa não encontrada."), |project| {
                    project.masses.retain(|m| m.id != id);
                    Ok(Change::new(format!("Massa {id} removida (paredes e telhado feitos por ela ficam).")))
                })
            }
            _ => Err("Informe 'acao': criar, info, alterar, paredes_pela_face, telhado_pela_face, atualizar ou remover.".to_owned()),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_terrain_3d(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "info".to_owned())
            .to_lowercase();
        let summary = |topo: &Toposolid| -> Result<(String, Value), String> {
            let mesh = topo.mesh()?;
            let contours = topo.contours(&mesh);
            let message = format!(
                "Terreno: {} pontos, {} triângulos, cotas de {:.2} a {:.2} m (desnível {:.2} m), {} trechos de curva de nível a cada {:.2} m.",
                topo.points.len(),
                mesh.triangles.len(),
                mesh.lowest_m,
                mesh.highest_m,
                mesh.highest_m - mesh.lowest_m,
                contours.len(),
                topo.interval_m
            );
            Ok((
                message,
                json!({
                    "pontos": topo.points.len(),
                    "triangulos": mesh.triangles.len(),
                    "cota_minima_m": round(mesh.lowest_m),
                    "cota_maxima_m": round(mesh.highest_m),
                    "area_m2": round(mesh.area_m2),
                    "equidistancia_m": topo.interval_m,
                    "cota_do_zero_m": topo.reference_m,
                }),
            ))
        };
        let set = |app: &mut Self,
                   points: Vec<SpotElevation>,
                   replace: bool,
                   interval: Option<f64>,
                   reference: Option<f64>| {
            app.apply_change(None, |project| {
                let mut topo = project.toposolid.clone().unwrap_or(Toposolid {
                    points: Vec::new(),
                    interval_m: 0.5,
                    major_every: 5,
                    reference_m: 0.0,
                    pads: Vec::new(),
                });
                if replace {
                    topo.points.clear();
                }
                topo.points.extend(points);
                if let Some(i) = interval {
                    topo.interval_m = i;
                }
                if let Some(r) = reference {
                    topo.reference_m = r;
                }
                let (message, data) = summary(&topo)?;
                project.toposolid = Some(topo);
                Ok(Change::new(message).data(data))
            })
        };
        let interval = number(args, "equidistancia")?;
        let reference = number(args, "cota_do_zero")?;
        let replace = args
            .get("substituir")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        match action.as_str() {
            "pontos" => {
                let list = args.get("pontos").and_then(Value::as_array).ok_or("Informe 'pontos': [{x, y, z}].")?;
                let points = list
                    .iter()
                    .map(|p| {
                        let x = p.get("x").and_then(Value::as_f64).ok_or("Cada ponto precisa de x.")?;
                        let y = p.get("y").and_then(Value::as_f64).ok_or("Cada ponto precisa de y.")?;
                        let z = p.get("z").and_then(Value::as_f64).ok_or("Cada ponto precisa de z (cota).")?;
                        Ok(SpotElevation { at: to_model(x, y), z })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                set(self, points, replace, interval, reference)
            }
            "importar_csv" | "importar_dxf" => {
                let path = resolve_path(&text(args, "caminho").ok_or("Informe 'caminho'.")?, if action == "importar_csv" { "csv" } else { "dxf" })?;
                let raw = super::paths::read_bounded_bytes(&path, super::paths::MAX_MCP_IMPORT_BYTES)?;
                let text_content = String::from_utf8_lossy(&raw);
                let points = if action == "importar_csv" { read_csv(&text_content)? } else { read_dxf(&text_content)? };
                set(self, points, true, interval, reference)
            }
            "curvas" => {
                let topo = self.project.toposolid.clone().ok_or("Ainda não há terreno 3D.")?;
                set(self, Vec::new(), false, interval.or(Some(topo.interval_m)), reference)
            }
            "cota" => {
                let topo = self.project.toposolid.as_ref().ok_or("Ainda não há terreno 3D.")?;
                let mesh = topo.mesh()?;
                let p = to_model(number(args, "x")?.ok_or("Informe x.")?, number(args, "y")?.ok_or("Informe y.")?);
                let z = Toposolid::height_at(&mesh, p).ok_or("O ponto está fora da área levantada.")?;
                Ok(ToolOutput::ok(format!("Cota do terreno: {z:.3} m ({:+.3} m em relação ao ±0,00).", z - topo.reference_m))
                    .with_structured(json!({ "cota_m": round(z), "relativa_m": round(z - topo.reference_m) })))
            }
            "perfil" => {
                let a = points_of(args.get("pontos").ok_or("Informe 'pontos': [início, fim] do perfil.")?)?;
                if a.len() != 2 {
                    return Err("O perfil vai de um ponto a outro: 2 pontos.".to_owned());
                }
                let profile = self.project.terrain_profile(a[0], a[1]);
                let step = (profile.len() / 40).max(1);
                Ok(ToolOutput::ok(format!("Perfil com {} pontos.", profile.len())).with_structured(json!({
                    "perfil": profile.iter().step_by(step).map(|(d, z)| json!({ "distancia_m": round(*d), "cota_relativa_m": round(*z) })).collect::<Vec<_>>(),
                })))
            }
            "plato" => {
                let outline = points_of(
                    args.get("pontos")
                        .ok_or("Informe 'pontos': [[x, y], ...] do contorno do platô.")?,
                )?;
                let elev = number(args, "cota")?.ok_or("Informe 'cota' do platô (m).")?;
                let name = text(args, "nome").unwrap_or_else(|| "Platô".to_owned());
                let retaining = args
                    .get("arrimo")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let thickness = number(args, "espessura_arrimo")?.unwrap_or(0.25);
                self.apply_change(Some("Crie ou importe o terreno 3D antes de lançar um platô."), |project| {
                    let topo = project
                        .toposolid
                        .as_mut()
                        .ok_or("Ainda não há terreno 3D.")?;
                    let id = topo.add_pad(BuildingPad {
                        id: 0,
                        name: name.clone(),
                        outline,
                        elevation_m: elev,
                        retaining_wall: retaining,
                        retaining_thickness_m: thickness,
                    })?;
                    let ew = topo.earthworks()?;
                    let msg = format!(
                        "Platô #{id} ('{name}', cota {elev:.2} m): corte {:.1} m³, aterro {:.1} m³, saldo {:+.1} m³.",
                        ew.cut_m3, ew.fill_m3, ew.net_m3
                    );
                    Ok(Change::new(msg).data(json!({
                        "id": id,
                        "corte_m3": round(ew.cut_m3),
                        "aterro_m3": round(ew.fill_m3),
                        "saldo_m3": round(ew.net_m3),
                        "area_plato_m2": round(ew.pad_area_m2),
                        "arrimo_m": round(ew.retaining_wall_length_m),
                        "arrimo_m2": round(ew.retaining_wall_area_m2),
                    })))
                })
            }
            "terraplenagem" => {
                let topo = self.project.toposolid.as_ref().ok_or("Ainda não há terreno 3D.")?;
                let ew = topo.earthworks()?;
                let msg = format!(
                    "Terraplenagem ({} platô(s), {:.1} m²): corte {:.1} m³, aterro {:.1} m³, saldo {:+.1} m³, arrimo {:.1} m ({:.1} m²).",
                    topo.pads.len(),
                    ew.pad_area_m2,
                    ew.cut_m3,
                    ew.fill_m3,
                    ew.net_m3,
                    ew.retaining_wall_length_m,
                    ew.retaining_wall_area_m2
                );
                Ok(ToolOutput::ok(msg).with_structured(json!({
                    "platos": topo.pads.len(),
                    "corte_m3": round(ew.cut_m3),
                    "aterro_m3": round(ew.fill_m3),
                    "saldo_m3": round(ew.net_m3),
                    "area_plato_m2": round(ew.pad_area_m2),
                    "corte_max_m": round(ew.max_cut_m),
                    "aterro_max_m": round(ew.max_fill_m),
                    "arrimo_m": round(ew.retaining_wall_length_m),
                    "arrimo_m2": round(ew.retaining_wall_area_m2),
                })))
            }
            "editar_ponto" => {
                let x = number(args, "x")?.ok_or("Informe x.")?;
                let y = number(args, "y")?.ok_or("Informe y.")?;
                let z = number(args, "z")?.ok_or("Informe z (cota).")?;
                let p = to_model(x, y);
                self.apply_change(Some("Ainda não há terreno 3D."), |project| {
                    let topo = project.toposolid.as_mut().ok_or("Ainda não há terreno 3D.")?;
                    let idx = topo.upsert_spot(p, z, 0.25);
                    Ok(Change::new(format!("Ponto cotado #{idx} atualizado para z={z:.2} m.")))
                })
            }
            "info" => {
                let topo = self.project.toposolid.as_ref().ok_or("Ainda não há terreno 3D.")?;
                let (message, data) = summary(topo)?;
                Ok(ToolOutput::ok(message).with_structured(data))
            }
            "remover" => self.apply_change(Some("Não há terreno 3D."), |project| {
                project.toposolid = None;
                Ok(Change::new("Terreno 3D removido."))
            }),
            _ => Err("Informe 'acao': pontos, importar_csv, importar_dxf, curvas, cota, perfil, plato, terraplenagem, editar_ponto, info ou remover.".to_owned()),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_property_line(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "tabela".to_owned())
            .to_lowercase();
        let north = self.project.true_north_deg();
        let table = |line: &PropertyLine| -> (String, Value) {
            let sides = line.sides(north);
            let message = format!(
                "Limite {}: {} lados, área {:.2} m², perímetro {:.2} m{}.",
                line.id,
                sides.len(),
                line.area_m2(),
                line.perimeter_m(),
                if line.closure_error_m > 0.005 {
                    format!(
                        " — atenção: o memorial não fecha por {:.3} m",
                        line.closure_error_m
                    )
                } else {
                    String::new()
                }
            );
            (
                message,
                json!({
                    "id": line.id,
                    "nome": line.name,
                    "area_m2": round(line.area_m2()),
                    "perimetro_m": round(line.perimeter_m()),
                    "erro_de_fechamento_m": round(line.closure_error_m),
                    "lados": sides.iter().enumerate().map(|(i, s)| json!({
                        "lado": format!("{}-{}", i + 1, (i + 1) % sides.len() + 1),
                        "de": xy(s.from), "ate": xy(s.to),
                        "distancia_m": round(s.length_m),
                        "azimute": dms(s.azimuth_deg),
                        "rumo": s.bearing,
                    })).collect::<Vec<_>>(),
                }),
            )
        };
        match action.as_str() {
            "criar" => {
                let name = text(args, "nome").unwrap_or_default();
                let line = if let Some(list) = args.get("trechos").and_then(Value::as_array) {
                    let start = points_of(&json!([args
                        .get("inicio")
                        .ok_or("Informe 'inicio' {x, y}.")?]))?[0];
                    let sides = list
                        .iter()
                        .map(|t| {
                            let dir = t
                                .get("rumo")
                                .or_else(|| t.get("azimute"))
                                .and_then(|v| {
                                    v.as_str()
                                        .map(str::to_owned)
                                        .or_else(|| v.as_f64().map(|f| f.to_string()))
                                })
                                .ok_or("Cada trecho precisa de 'rumo' ou 'azimute'.")?;
                            let length = t
                                .get("distancia")
                                .and_then(Value::as_f64)
                                .ok_or("Cada trecho precisa de 'distancia'.")?;
                            Ok((parse_direction(&dir)?, length))
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    PropertyLine::from_traverse(start, &sides, north)?
                } else {
                    let vertices = points_of(
                        args.get("pontos")
                            .ok_or("Informe 'pontos' ou 'inicio' e 'trechos'.")?,
                    )?;
                    if vertices.len() < 3 {
                        return Err("O limite precisa de pelo menos 3 pontos.".to_owned());
                    }
                    PropertyLine {
                        id: 0,
                        name: String::new(),
                        vertices,
                        closure_error_m: 0.0,
                    }
                };
                self.apply_change(None, |project| {
                    let mut line = line;
                    line.id = project.id();
                    line.name = name;
                    let (message, data) = table(&line);
                    project.property_lines.push(line);
                    Ok(Change::new(message).data(data))
                })
            }
            "tabela" => {
                let lines: Vec<Value> = self
                    .project
                    .property_lines
                    .iter()
                    .map(|l| table(l).1)
                    .collect();
                Ok(
                    ToolOutput::ok(format!("{} limite(s) de propriedade.", lines.len()))
                        .with_structured(
                            json!({ "limites": lines, "norte_verdadeiro_graus": north }),
                        ),
                )
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Limite não encontrado."), |project| {
                    project.property_lines.retain(|l| l.id != id);
                    Ok(Change::new(format!("Limite {id} removido.")))
                })
            }
            _ => Err("Informe 'acao': criar, tabela ou remover.".to_owned()),
        }
    }
}
