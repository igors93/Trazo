//! Pure-Rust **BCF (BIM Collaboration Format) 2.1 / 3.0** `.bcfzip` import & export
//! (Phase 5.7 / ROADMAP T-48).
//!
//! Maps Trazo `Markup` items, linked element IFC GlobalIds, and `Camera3DView`
//! 3D camera viewpoints into standard buildingSMART BCF XML packages (`bcf.version`,
//! `<topic-guid>/markup.bcf`, `<topic-guid>/viewpoint.bcfv`), and imports external
//! `.bcf` / `.bcfzip` packages (Revit, ArchiCAD, Solibri, Navisworks, BIMcollab)
//! back into synced markups + 3D camera views.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::domain::{
    element::Element,
    geometry::Point,
    guid::{Guid, fnv1a_seed},
    markups::{Markup, MarkupKind},
    model::Project,
    view3d::VisualStyle3D,
    views::Camera3DView,
};
use crate::io::{container::unzip, office::zip};

/// Maximum decompressed size accepted when reading an external `.bcfzip` package (32 MiB).
const MAX_BCF_INFLATED: u64 = 32 << 20;

/// Target buildingSMART BCF schema version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BcfVersion {
    #[default]
    V2_1,
    #[allow(dead_code)]
    V3_0,
}

impl BcfVersion {
    pub fn id(self) -> &'static str {
        match self {
            Self::V2_1 => "2.1",
            Self::V3_0 => "3.0",
        }
    }
}

/// Summary returned after importing a `.bcf` / `.bcfzip` package.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BcfImportReport {
    pub version: String,
    pub topics_imported: usize,
    pub viewpoints_imported: usize,
    pub markups_added: usize,
    pub cameras_added: usize,
}

fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn xml_unescape(raw: &str) -> String {
    raw.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Extracts the inner text of the first `<tag ...>...</tag>` occurrence.
fn xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start_pos = xml.find(&open)?;
    let rest = &xml[start_pos + open.len()..];
    // Ensure tag boundary (space, '>', or '/')
    let first = rest.chars().next()?;
    if first != '>' && !first.is_whitespace() && first != '/' {
        return None;
    }
    let gt = rest.find('>')?;
    if rest[..gt].ends_with('/') {
        return Some(String::new());
    }
    let body = &rest[gt + 1..];
    let close = format!("</{tag}>");
    let end = body.find(&close)?;
    Some(xml_unescape(body[..end].trim()))
}

/// Extracts an attribute `attr="..."` from the first `<tag ...>` occurrence.
fn xml_tag_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start_pos = xml.find(&open)?;
    let rest = &xml[start_pos + open.len()..];
    let gt = rest.find('>')?;
    let header = &rest[..gt];
    let pat = format!("{attr}=\"");
    let a_start = header.find(&pat)? + pat.len();
    let a_end = header[a_start..].find('"')?;
    Some(xml_unescape(&header[a_start..a_start + a_end]))
}

/// Extracts a 3D `(X, Y, Z)` point/vector nested inside `<tag><X>...</X><Y>...</Y><Z>...</Z></tag>`.
fn xml_vec3(xml: &str, tag: &str) -> Option<[f64; 3]> {
    let block = xml_tag_text(xml, tag)?;
    let x = xml_tag_text(&block, "X")?.parse::<f64>().ok()?;
    let y = xml_tag_text(&block, "Y")?.parse::<f64>().ok()?;
    let z = xml_tag_text(&block, "Z")?.parse::<f64>().ok()?;
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some([x, y, z])
    } else {
        None
    }
}

/// Extracts all `IfcGuid="..."` values from `<Component .../>` tags in a `.bcfv`.
fn xml_component_guids(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<Component") {
        let after = &rest[pos + "<Component".len()..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let header = &after[..gt];
        let pat = "IfcGuid=\"";
        if let Some(a_start) = header.find(pat) {
            let val_rest = &header[a_start + pat.len()..];
            if let Some(a_end) = val_rest.find('"') {
                let g = val_rest[..a_end].trim();
                if !g.is_empty() {
                    out.push(g.to_owned());
                }
            }
        }
        rest = &after[gt + 1..];
    }
    out
}

fn topic_uuid(salt: &str, seq: u64) -> String {
    let seed = fnv1a_seed(&[b"trazo-bcf", salt.as_bytes(), &seq.to_le_bytes()]);
    Guid::seeded(seed, seq).to_uuid_string()
}

fn camera_for_markup(project: &Project, markup: &Markup) -> ([f64; 3], [f64; 3], f64) {
    // Compute markup centre in Trazo plan metres -> IFC right-handed (x, -y, z).
    let (lo, hi) = markup.bounds();
    let cx = (lo.x + hi.x) * 0.5;
    let cy = (lo.y + hi.y) * 0.5;
    let target = [cx, -cy, 1.4];

    // Prefer a saved 3D camera whose name mentions this markup label (if any).
    let label = markup.label();
    if let Some(cam) = project
        .views
        .cameras_3d
        .iter()
        .find(|c| c.name.contains(&label))
    {
        let eye = [cam.eye_plan.x, -cam.eye_plan.y, cam.eye_height_m];
        let tgt = [cam.target_plan.x, -cam.target_plan.y, cam.target_height_m];
        let dir = normalize3([tgt[0] - eye[0], tgt[1] - eye[1], tgt[2] - eye[2]]);
        let fov = (2.0 * (12.0_f64 / f64::from(cam.focal_length_mm.max(10.0))).atan())
            .to_degrees()
            .clamp(25.0, 95.0);
        return (eye, dir, fov);
    }

    let span = (hi.x - lo.x).hypot(hi.y - lo.y).clamp(1.5, 12.0);
    let eye = [
        target[0] + span * 1.4,
        target[1] - span * 1.4,
        target[2] + span * 0.9 + 1.2,
    ];
    let dir = normalize3([target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]]);
    (eye, dir, 60.0)
}

fn normalize3(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-9 && len.is_finite() {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// Exports the project's review markups (and linked 3D camera viewpoints) as a
/// standards-compliant BCF 2.1 / 3.0 `.bcfzip` archive.
pub fn export_bcf_bytes(project: &Project, version: BcfVersion) -> Result<Vec<u8>, String> {
    export_markups_to_bcf(project, &project.markups, version)
}

/// Exports an arbitrary slice of markups (e.g. review markups or 3D clash issues)
/// alongside matching 3D viewpoints and IFC element GlobalIds into a `.bcfzip`.
pub fn export_markups_to_bcf(
    project: &Project,
    markups: &[Markup],
    version: BcfVersion,
) -> Result<Vec<u8>, String> {
    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
    let version_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Version VersionId=\"{}\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n  <DetailedVersion>{}</DetailedVersion>\n</Version>\n",
        version.id(),
        version.id()
    );
    owned.push(("bcf.version".to_owned(), version_xml.into_bytes()));

    let author = if project.sheet.title_block.author.trim().is_empty() {
        "Trazo BIM"
    } else {
        project.sheet.title_block.author.trim()
    };

    // If no markups exist but saved 3D camera views exist, export viewpoints as BCF topics.
    let mut synthetic_markups: Vec<Markup> = Vec::new();
    let items: &[Markup] = if markups.is_empty() && !project.views.cameras_3d.is_empty() {
        for cam in &project.views.cameras_3d {
            let p = cam.target_plan;
            synthetic_markups.push(Markup {
                id: cam.id,
                kind: MarkupKind::Rectangle,
                points: vec![
                    Point::new(p.x - 0.5, p.y - 0.5),
                    Point::new(p.x + 0.5, p.y + 0.5),
                ],
                color: [38, 112, 216],
                comment: format!("Vista 3D · {}", cam.name),
                resolved: false,
                linked_elements: Vec::new(),
            });
        }
        &synthetic_markups
    } else {
        markups
    };

    for (idx, m) in items.iter().enumerate() {
        let t_guid = topic_uuid(&format!("topic-{}-{}", m.id, m.comment), (idx + 1) as u64);
        let vp_guid = topic_uuid(&format!("vp-{}", m.id), (idx + 1001) as u64);
        let c_guid = topic_uuid(&format!("comment-{}", m.id), (idx + 2001) as u64);

        let title = if m.comment.trim().is_empty() {
            format!("Marcação {}", m.label())
        } else {
            m.comment
                .lines()
                .next()
                .unwrap_or("Revisão")
                .trim()
                .to_owned()
        };
        let status = if m.resolved { "Closed" } else { "Open" };

        let mut markup_xml = String::new();
        let _ = writeln!(markup_xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        let _ = writeln!(markup_xml, "<Markup>");
        let _ = writeln!(
            markup_xml,
            "  <Topic Guid=\"{t_guid}\" TopicType=\"Issue\" TopicStatus=\"{status}\">"
        );
        let _ = writeln!(markup_xml, "    <Title>{}</Title>", xml_escape(&title));
        let _ = writeln!(
            markup_xml,
            "    <CreationAuthor>{}</CreationAuthor>",
            xml_escape(author)
        );
        let _ = writeln!(
            markup_xml,
            "    <Description>{}</Description>",
            xml_escape(m.comment.trim())
        );
        let _ = writeln!(markup_xml, "  </Topic>");
        let _ = writeln!(markup_xml, "  <Comment Guid=\"{c_guid}\">");
        let _ = writeln!(markup_xml, "    <Author>{}</Author>", xml_escape(author));
        let _ = writeln!(
            markup_xml,
            "    <Comment>{}</Comment>",
            xml_escape(m.comment.trim())
        );
        let _ = writeln!(markup_xml, "    <Viewpoint Guid=\"{vp_guid}\"/>");
        let _ = writeln!(markup_xml, "  </Comment>");
        let _ = writeln!(markup_xml, "  <Viewpoints Guid=\"{vp_guid}\">");
        let _ = writeln!(markup_xml, "    <Viewpoint>viewpoint.bcfv</Viewpoint>");
        let _ = writeln!(markup_xml, "  </Viewpoints>");
        let _ = writeln!(markup_xml, "</Markup>");

        let (eye, dir, fov) = camera_for_markup(project, m);
        let mut vp_xml = String::new();
        let _ = writeln!(vp_xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        let _ = writeln!(vp_xml, "<VisualizationInfo Guid=\"{vp_guid}\">");
        if !m.linked_elements.is_empty() {
            let _ = writeln!(vp_xml, "  <Components>");
            let _ = writeln!(vp_xml, "    <Selection>");
            for el in &m.linked_elements {
                if let Some(g) = project.guids.element_guid(el.id()) {
                    let _ = writeln!(
                        vp_xml,
                        "      <Component IfcGuid=\"{}\"/>",
                        g.to_ifc_global_id()
                    );
                }
            }
            let _ = writeln!(vp_xml, "    </Selection>");
            let _ = writeln!(vp_xml, "  </Components>");
        }
        let _ = writeln!(vp_xml, "  <PerspectiveCamera>");
        let _ = writeln!(
            vp_xml,
            "    <CameraViewPoint><X>{:.4}</X><Y>{:.4}</Y><Z>{:.4}</Z></CameraViewPoint>",
            eye[0], eye[1], eye[2]
        );
        let _ = writeln!(
            vp_xml,
            "    <CameraDirection><X>{:.6}</X><Y>{:.6}</Y><Z>{:.6}</Z></CameraDirection>",
            dir[0], dir[1], dir[2]
        );
        let _ = writeln!(
            vp_xml,
            "    <CameraUpVector><X>0.000000</X><Y>0.000000</Y><Z>1.000000</Z></CameraUpVector>"
        );
        let _ = writeln!(vp_xml, "    <FieldOfView>{fov:.1}</FieldOfView>");
        let _ = writeln!(vp_xml, "  </PerspectiveCamera>");
        let _ = writeln!(vp_xml, "</VisualizationInfo>");

        owned.push((format!("{t_guid}/markup.bcf"), markup_xml.into_bytes()));
        owned.push((format!("{t_guid}/viewpoint.bcfv"), vp_xml.into_bytes()));
    }

    let entries: Vec<(&str, Vec<u8>, bool)> = owned
        .iter()
        .map(|(n, d)| (n.as_str(), d.clone(), false))
        .collect();
    zip(&entries)
}

/// Imports a `.bcf` / `.bcfzip` package into `project`, creating synced review
/// `Markup`s (with resolved IFC element links) and `Camera3DView` viewpoints.
pub fn import_bcf_bytes(project: &mut Project, bytes: &[u8]) -> Result<BcfImportReport, String> {
    let entries = unzip(bytes, MAX_BCF_INFLATED)?;
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    for (name, data) in entries {
        if let Ok(text) = String::from_utf8(data) {
            files.insert(name.replace('\\', "/"), text);
        }
    }

    let version = files
        .get("bcf.version")
        .and_then(|v| xml_tag_attr(v, "Version", "VersionId"))
        .unwrap_or_else(|| "2.1".to_owned());

    // Build reverse lookup: IFC GlobalId -> Element in host project.
    let mut guid_to_elem: BTreeMap<String, Element> = BTreeMap::new();
    for el in project.elements() {
        if let Some(g) = project.guids.element_guid(el.id()) {
            guid_to_elem.insert(g.to_ifc_global_id(), el);
        }
    }

    let mut report = BcfImportReport {
        version,
        ..BcfImportReport::default()
    };

    let markup_paths: Vec<String> = files
        .keys()
        .filter(|k| {
            k.to_ascii_lowercase().ends_with("/markup.bcf") || k.eq_ignore_ascii_case("markup.bcf")
        })
        .cloned()
        .collect();

    for mpath in markup_paths {
        let Some(mxml) = files.get(&mpath) else {
            continue;
        };
        let folder = mpath
            .rsplit_once('/')
            .map(|(dir, _)| format!("{dir}/"))
            .unwrap_or_default();

        let title = xml_tag_text(mxml, "Title").unwrap_or_else(|| "Tópico BCF".to_owned());
        let desc = xml_tag_text(mxml, "Description").unwrap_or_default();
        let status = xml_tag_attr(mxml, "Topic", "TopicStatus").unwrap_or_default();
        let resolved =
            status.eq_ignore_ascii_case("closed") || status.eq_ignore_ascii_case("resolved");

        let vp_file = xml_tag_text(mxml, "Viewpoint")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "viewpoint.bcfv".to_owned());
        let vp_key = format!("{folder}{vp_file}");
        let vp_xml = files.get(&vp_key).or_else(|| {
            files
                .iter()
                .find(|(k, _)| k.starts_with(&folder) && k.to_ascii_lowercase().ends_with(".bcfv"))
                .map(|(_, v)| v)
        });

        let mut target_plan = Point::new(0.0, 0.0);
        let mut linked_elements: Vec<Element> = Vec::new();

        if let Some(vxml) = vp_xml {
            report.viewpoints_imported += 1;
            for ifc_gid in xml_component_guids(vxml) {
                if let Some(&el) = guid_to_elem.get(&ifc_gid)
                    && !linked_elements.contains(&el)
                {
                    linked_elements.push(el);
                }
            }
            if let (Some(eye), Some(dir)) = (
                xml_vec3(vxml, "CameraViewPoint"),
                xml_vec3(vxml, "CameraDirection"),
            ) {
                let d = normalize3(dir);
                let dist = 4.0;
                let tgt = [
                    eye[0] + d[0] * dist,
                    eye[1] + d[1] * dist,
                    eye[2] + d[2] * dist,
                ];
                target_plan = Point::new(tgt[0], -tgt[1]);

                let fov_deg = xml_tag_text(vxml, "FieldOfView")
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(60.0)
                    .clamp(20.0, 100.0);
                let focal_mm = (12.0 / (fov_deg.to_radians() * 0.5).tan()) as f32;

                let cam_id = project.id();
                project.views.cameras_3d.push(Camera3DView {
                    id: cam_id,
                    name: format!("BCF · {title}"),
                    eye_plan: Point::new(eye[0], -eye[1]),
                    eye_height_m: eye[2].clamp(0.2, 50.0),
                    target_plan,
                    target_height_m: tgt[2].clamp(0.0, 50.0),
                    focal_length_mm: focal_mm.clamp(14.0, 120.0),
                    orthographic: false,
                    style: VisualStyle3D::default(),
                    target_sheet: None,
                });
                report.cameras_added += 1;
            }
        }

        let comment = if desc.is_empty() || desc == title {
            title.clone()
        } else {
            format!("{title}\n{desc}")
        };

        let markup = Markup {
            id: 0,
            kind: MarkupKind::Rectangle,
            points: vec![
                Point::new(target_plan.x - 0.6, target_plan.y - 0.6),
                Point::new(target_plan.x + 0.6, target_plan.y + 0.6),
            ],
            color: if resolved {
                [35, 142, 86]
            } else {
                [220, 65, 65]
            },
            comment,
            resolved,
            linked_elements,
        };
        if project.add_markup(markup).is_ok() {
            report.markups_added += 1;
        }
        report.topics_imported += 1;
    }

    if report.topics_imported == 0 {
        return Err("Nenhum tópico BCF válido encontrado no arquivo.".to_owned());
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::samples::SampleProject;

    #[test]
    fn bcf_export_and_import_round_trip_markups_guids_and_3d_viewpoints() {
        let mut project = SampleProject::CasaTerrea.build();
        project.ensure_all_guids();
        let wall_el = Element::Wall(project.walls[0].id);

        project
            .add_markup(Markup {
                id: 0,
                kind: MarkupKind::Rectangle,
                points: vec![Point::new(1.0, 1.0), Point::new(2.5, 2.0)],
                color: [220, 65, 65],
                comment: "Verificar passagem de eletroduto na parede".to_owned(),
                resolved: false,
                linked_elements: vec![wall_el],
            })
            .unwrap();
        project
            .add_markup(Markup {
                id: 0,
                kind: MarkupKind::Circle,
                points: vec![Point::new(3.0, 2.0), Point::new(3.5, 2.0)],
                color: [35, 142, 86],
                comment: "Ajuste de peitoril aprovado".to_owned(),
                resolved: true,
                linked_elements: Vec::new(),
            })
            .unwrap();

        let bytes = export_bcf_bytes(&project, BcfVersion::V3_0).unwrap();

        // Import into a fresh clone without markups and confirm full sync!
        let mut target = project.clone();
        target.markups.clear();
        target.views.cameras_3d.clear();

        let rep = import_bcf_bytes(&mut target, &bytes).unwrap();
        assert_eq!(rep.version, "3.0");
        assert_eq!(rep.topics_imported, 2);
        assert_eq!(rep.viewpoints_imported, 2);
        assert_eq!(rep.markups_added, 2);
        assert_eq!(rep.cameras_added, 2);
        assert_eq!(target.markups.len(), 2);
        assert_eq!(target.views.cameras_3d.len(), 2);

        let open_m = target
            .markups
            .iter()
            .find(|m| !m.resolved)
            .expect("open BCF topic");
        assert!(open_m.comment.contains("eletroduto"));
        assert!(open_m.linked_elements.contains(&wall_el));
        assert!(target.markups.iter().any(|m| m.resolved));
    }
}
