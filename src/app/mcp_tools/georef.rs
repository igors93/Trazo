//! Georeferencing (`georreferenciamento`, T-30).

use serde_json::{Value, json};

use super::{Change, number, round, text, to_model, xy};
use crate::{
    app::FloorPlanApp,
    domain::georef::{Crs, GeoSite, to_geographic, to_grid},
    mcp::ToolOutput,
};

const UTM_LIMIT: f64 = 100_000_000.0;

fn utm_number(args: &Value, key: &str) -> Result<Option<f64>, String> {
    let Some(raw) = args.get(key) else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let parsed = raw.as_f64().or_else(|| {
        raw.as_str()
            .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
    });
    match parsed {
        Some(value) if value.is_finite() && value.abs() <= UTM_LIMIT => Ok(Some(value)),
        _ => Err(format!(
            "'{key}' deve ser uma coordenada UTM numérica válida."
        )),
    }
}

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_georef(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "info".to_owned())
            .to_lowercase();
        let crs_arg = |args: &Value, lat: Option<f64>, lon: Option<f64>| -> Result<Crs, String> {
            if let Some(code) = args.get("epsg").and_then(Value::as_u64) {
                return Crs::from_epsg(code as u32).ok_or_else(|| {
                    "EPSG não suportado: use SIRGAS 2000 / UTM 31971–31985.".to_owned()
                });
            }
            match (lat, lon) {
                (Some(lat), Some(lon)) => Ok(Crs::utm_for(lat, lon)),
                _ => Err("Informe 'epsg' (ex.: 31983) ou a latitude e longitude.".to_owned()),
            }
        };
        let site_json = |site: &GeoSite, north: f64| {
            json!({
                "nome": site.name,
                "crs": site.crs.label(),
                "epsg": site.crs.epsg(),
                "ponto_base_interno": xy(site.base_internal),
                "ponto_base_e": round(site.base_east),
                "ponto_base_n": round(site.base_north),
                "ponto_base_cota": round(site.base_level),
                "rotacao_norte_quadricula_graus": round(site.grid_rotation_deg),
                "correcao_norte_verdadeiro_graus": round(north),
                "erro_ponto_de_levantamento_m": site.survey_misfit().map(round),
            })
        };
        match action.as_str() {
            "definir" => {
                let lat = number(args, "latitude")?;
                let lon = number(args, "longitude")?;
                let crs = crs_arg(args, lat, lon)?;
                let (east, north) = match (utm_number(args, "e")?, utm_number(args, "n")?, lat, lon)
                {
                    (Some(e), Some(n), _, _) => (e, n),
                    (_, _, Some(lat), Some(lon)) => to_grid(crs, lat, lon),
                    _ => {
                        return Err(
                            "Informe 'e' e 'n' do ponto base, ou latitude e longitude.".to_owned()
                        );
                    }
                };
                let base = match (number(args, "x")?, number(args, "y")?) {
                    (Some(x), Some(y)) => to_model(x, y),
                    _ => crate::domain::geometry::Point::ORIGIN,
                };
                let site = GeoSite {
                    name: text(args, "nome").unwrap_or_else(|| "Sítio".to_owned()),
                    crs,
                    base_internal: base,
                    base_east: east,
                    base_north: north,
                    base_level: number(args, "cota")?.unwrap_or(0.0),
                    grid_rotation_deg: number(args, "rotacao")?.unwrap_or(0.0),
                    survey: None,
                };
                let (la, lo) = to_geographic(crs, east, north);
                self.apply_change(None, |project| {
                    project.georeference.sites.retain(|s| !s.name.eq_ignore_ascii_case(&site.name));
                    project.georeference.sites.push(site);
                    project.georeference.active = project.georeference.sites.len() - 1;
                    project.codes.site.latitude = Some(la);
                    project.codes.site.longitude = Some(lo);
                    let north = project.true_north_deg();
                    let data = site_json(project.geo_site().ok_or("Sítio sumiu.")?, north);
                    Ok(Change::new(format!(
                        "Projeto georreferenciado em {} ({la:.6}°, {lo:.6}°); o norte verdadeiro fica a {:.3}° das plantas.",
                        project.geo_site().map(|s| s.crs.label()).unwrap_or_default(),
                        -north
                    ))
                    .data(data))
                })
            }
            "levantamento" => {
                let p = to_model(
                    number(args, "x")?.ok_or("Informe x.")?,
                    number(args, "y")?.ok_or("Informe y.")?,
                );
                let e = utm_number(args, "e")?.ok_or("Informe 'e' do marco.")?;
                let n = utm_number(args, "n")?.ok_or("Informe 'n' do marco.")?;
                let z = number(args, "cota")?.unwrap_or(0.0);
                self.apply_change(None, |project| {
                    let active = project.georeference.active.min(project.georeference.sites.len().saturating_sub(1));
                    let site = project.georeference.sites.get_mut(active).ok_or("Defina o georreferenciamento antes.")?;
                    site.survey = Some((p, e, n, z));
                    let misfit = site.survey_misfit().unwrap_or(0.0);
                    Ok(Change::new(if misfit > 0.01 {
                        format!("Ponto de levantamento registrado: ele está a {misfit:.3} m de onde o ponto base o coloca — confira a rotação ou as coordenadas.")
                    } else {
                        "Ponto de levantamento confere com o ponto base.".to_owned()
                    }))
                })
            }
            "sitio" => {
                let name = text(args, "nome").ok_or("Informe 'nome' do sítio.")?;
                self.apply_change(Some("O sítio já estava ativo."), |project| {
                    let index = project
                        .georeference
                        .sites
                        .iter()
                        .position(|s| s.name.eq_ignore_ascii_case(&name))
                        .ok_or("Sítio não encontrado.")?;
                    project.georeference.active = index;
                    Ok(Change::new(format!("Sítio {name} ativo.")))
                })
            }
            "converter" => {
                let site = self
                    .project
                    .geo_site()
                    .ok_or("O projeto ainda não está georreferenciado.")?
                    .clone();
                let (east, north, from) = if let (Some(lat), Some(lon)) =
                    (number(args, "latitude")?, number(args, "longitude")?)
                {
                    let (e, n) = to_grid(site.crs, lat, lon);
                    (e, n, "geográficas")
                } else if let (Some(e), Some(n)) = (utm_number(args, "e")?, utm_number(args, "n")?)
                {
                    (e, n, "UTM")
                } else {
                    let p = to_model(
                        number(args, "x")?
                            .ok_or("Informe x e y, e e n, ou latitude e longitude.")?,
                        number(args, "y")?.ok_or("Informe y.")?,
                    );
                    let (e, n) = site.to_shared(p);
                    (e, n, "planta")
                };
                let (lat, lon) = to_geographic(site.crs, east, north);
                let internal = site.to_internal(east, north);
                Ok(ToolOutput::ok(format!(
                    "De {from}: E {east:.3} N {north:.3} ({}) = {lat:.8}°, {lon:.8}° (SIRGAS 2000 ≈ WGS84) = planta {:.3}; {:.3}.",
                    site.crs.label(),
                    internal.x,
                    -internal.y
                ))
                .with_structured(json!({
                    "e": round(east), "n": round(north),
                    "latitude": lat, "longitude": lon,
                    "planta": xy(internal),
                })))
            }
            "coordenada" => {
                let p = to_model(
                    number(args, "x")?.ok_or("Informe x.")?,
                    number(args, "y")?.ok_or("Informe y.")?,
                );
                let remove = args
                    .get("remover")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if self.project.geo_site().is_none() {
                    return Err("O projeto ainda não está georreferenciado.".to_owned());
                }
                self.apply_change(None, |project| {
                    if remove {
                        project.georeference.spots.retain(|s| s.distance(p) > 0.05);
                        return Ok(Change::new("Coordenada removida."));
                    }
                    project.georeference.spots.push(p);
                    let spot = project.geo_site().ok_or("Sítio sumiu.")?.spot(p, 0.0);
                    Ok(Change::new(format!("Coordenada no ponto: E {:.3} N {:.3} (cota {:.3}).", spot.east, spot.north, spot.level)).data(json!({
                        "e": round(spot.east), "n": round(spot.north), "cota": round(spot.level), "latitude": spot.lat, "longitude": spot.lon,
                    })))
                })
            }
            "info" => {
                let north = self.project.true_north_deg();
                let sites: Vec<Value> = self
                    .project
                    .georeference
                    .sites
                    .iter()
                    .map(|s| site_json(s, s.true_north_correction()))
                    .collect();
                Ok(ToolOutput::ok(match self.project.geo_site() {
                    Some(site) => format!("{} sítio(s); ativo {} em {}; norte verdadeiro a {:.3}° das plantas.", sites.len(), site.name, site.crs.label(), -north),
                    None => "O projeto ainda não está georreferenciado.".to_owned(),
                })
                .with_structured(json!({ "sitios": sites, "ativo": self.project.georeference.active, "coordenadas": self.project.georeference.spots.len() })))
            }
            _ => Err(
                "Informe 'acao': definir, levantamento, sitio, converter, coordenada ou info."
                    .to_owned(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    #[test]
    fn georef_accepts_real_sirgas_utm_coordinates() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        let out = app.run_mcp_tool(
            "georreferenciamento",
            &json!({
                "acao": "definir",
                "epsg": 31983,
                "e": 333000.0,
                "n": 7395000.0,
            }),
        );
        assert!(!out.is_error, "unexpected error: {}", out.text);
        let conv = app.run_mcp_tool(
            "georreferenciamento",
            &json!({
                "acao": "converter",
                "e": 333010.0,
                "n": 7395020.0,
            }),
        );
        assert!(!conv.is_error, "unexpected error: {}", conv.text);
    }
}
