//! External references (XREFs) & Federated BIM Coordination (#44 / Phase 5.7):
//! live `.trazo`/`.dxf` drawings, read-only federated `.ifc` models (structural,
//! plumbing, electrical), and per-discipline coordination approval workflows.

use serde::{Deserialize, Serialize};

use super::{discipline::Discipline, geometry::Point, model::Project};

fn default_xref_opacity() -> f32 {
    0.55
}

fn default_true() -> bool {
    true
}

fn default_xref_tint() -> [u8; 3] {
    [76, 114, 160]
}

/// Format / federation kind of an attached external reference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum XrefKind {
    #[default]
    Trazo,
    Dxf,
    /// Read-only federated OpenBIM IFC model overlay (never merged into host geometry).
    Ifc,
}

impl XrefKind {
    pub fn from_path(path: &str) -> Self {
        let lower = path.trim().to_ascii_lowercase();
        if lower.ends_with(".ifc") {
            Self::Ifc
        } else if lower.ends_with(".dxf") {
            Self::Dxf
        } else {
            Self::Trazo
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Trazo => "Projeto Trazo",
            Self::Dxf => "Desenho DXF",
            Self::Ifc => "IFC Federado (somente leitura)",
        }
    }
}

/// Multi-discipline coordination approval state for a linked reference / discipline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    #[default]
    Pending,
    InReview,
    Approved,
    Rejected,
}

impl ApprovalStatus {
    pub const ALL: [Self; 4] = [
        Self::Pending,
        Self::InReview,
        Self::Approved,
        Self::Rejected,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pendente",
            Self::InReview => "Em revisão",
            Self::Approved => "Aprovado",
            Self::Rejected => "Reprovado",
        }
    }
}

/// Summary of multi-discipline coordination and approval status across all linked models.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoordinationSummary {
    pub total_links: usize,
    pub federated_ifc_links: usize,
    pub approved: usize,
    pub in_review: usize,
    pub pending: usize,
    pub rejected: usize,
}

/// A linked external drawing or read-only federated IFC model shown live inside the project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExternalReference {
    pub id: u64,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub kind: XrefKind,
    #[serde(default)]
    pub discipline: Discipline,
    #[serde(default)]
    pub offset: Point,
    #[serde(default = "default_xref_opacity")]
    pub opacity: f32,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default = "default_true")]
    pub locked: bool,
    #[serde(default = "default_xref_tint")]
    pub tint: [u8; 3],
    #[serde(default)]
    pub approval: ApprovalStatus,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reviewer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub approval_notes: String,
}

impl ExternalReference {
    pub fn is_federated_ifc(&self) -> bool {
        self.kind == XrefKind::Ifc || XrefKind::from_path(&self.path) == XrefKind::Ifc
    }
}

impl Project {
    /// Attaches an external drawing or read-only federated IFC model (`.trazo`, `.json`, `.dxf`, or `.ifc`).
    pub fn add_xref(&mut self, name: String, path: String, offset: Point) -> u64 {
        let id = self.xrefs.iter().map(|x| x.id).max().unwrap_or(0) + 1;
        let clean_name = if name.trim().is_empty() {
            "Referência externa".to_owned()
        } else {
            name.trim().to_owned()
        };
        let kind = XrefKind::from_path(&path);
        let low = clean_name.to_lowercase();
        let discipline = if low.contains("estrut") || low.contains("eberick") || low.contains("tqs")
        {
            Discipline::Structure
        } else if low.contains("hidr") || low.contains("esgot") || low.contains("plumb") {
            Discipline::Plumbing
        } else if low.contains("eletr") || low.contains("elec") || low.contains("spda") {
            Discipline::Electrical
        } else if low.contains("fund") {
            Discipline::Foundations
        } else {
            Discipline::All
        };
        let tint = match discipline {
            Discipline::Structure => [180, 83, 9],
            Discipline::Plumbing => [14, 116, 144],
            Discipline::Electrical => [190, 24, 93],
            Discipline::Foundations => [107, 114, 128],
            _ => default_xref_tint(),
        };
        self.xrefs.push(ExternalReference {
            id,
            name: clean_name,
            path,
            kind,
            discipline,
            offset: offset.rounded(),
            opacity: default_xref_opacity(),
            visible: true,
            locked: true,
            tint,
            approval: ApprovalStatus::Pending,
            reviewer: String::new(),
            approval_notes: String::new(),
        });
        id
    }

    /// Updates discipline approval status, reviewer, and notes on a linked reference.
    #[allow(dead_code)]
    pub fn set_xref_approval(
        &mut self,
        id: u64,
        status: ApprovalStatus,
        reviewer: String,
        notes: String,
    ) -> Result<(), String> {
        let xref = self
            .xrefs
            .iter_mut()
            .find(|x| x.id == id)
            .ok_or_else(|| format!("Referência #{id} não encontrada."))?;
        xref.approval = status;
        xref.reviewer = reviewer.trim().to_owned();
        xref.approval_notes = notes.trim().to_owned();
        Ok(())
    }

    /// Summarizes multi-discipline coordination and approval status across attached links.
    pub fn coordination_summary(&self) -> CoordinationSummary {
        let mut s = CoordinationSummary {
            total_links: self.xrefs.len(),
            ..CoordinationSummary::default()
        };
        for x in &self.xrefs {
            if x.is_federated_ifc() {
                s.federated_ifc_links += 1;
            }
            match x.approval {
                ApprovalStatus::Approved => s.approved += 1,
                ApprovalStatus::InReview => s.in_review += 1,
                ApprovalStatus::Pending => s.pending += 1,
                ApprovalStatus::Rejected => s.rejected += 1,
            }
        }
        s
    }

    pub fn remove_xref(&mut self, id: u64) -> bool {
        let before = self.xrefs.len();
        self.xrefs.retain(|x| x.id != id);
        self.xrefs.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_references_round_trip_through_project_json() {
        let mut project = Project::default();
        let id = project.add_xref(
            "Estrutura".to_owned(),
            r"C:\Projetos\estrutura.ifc".to_owned(),
            Point::new(2.0, -1.5),
        );
        assert_eq!(project.xrefs.len(), 1);
        assert!(project.xrefs[0].is_federated_ifc());
        assert_eq!(project.xrefs[0].discipline, Discipline::Structure);

        project
            .set_xref_approval(
                id,
                ApprovalStatus::Approved,
                "Eng. Coordenador".to_owned(),
                "Sem interferências na arquitetura.".to_owned(),
            )
            .unwrap();
        let sum = project.coordination_summary();
        assert_eq!(sum.total_links, 1);
        assert_eq!(sum.federated_ifc_links, 1);
        assert_eq!(sum.approved, 1);

        let json = serde_json::to_string(&project).unwrap();
        let loaded: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.xrefs.len(), 1);
        assert_eq!(loaded.xrefs[0].id, id);
        assert_eq!(loaded.xrefs[0].name, "Estrutura");
        assert_eq!(loaded.xrefs[0].approval, ApprovalStatus::Approved);
        assert_eq!(loaded.xrefs[0].reviewer, "Eng. Coordenador");
        assert!((loaded.xrefs[0].offset.x - 2.0).abs() < 1e-6);

        assert!(project.remove_xref(id));
        assert!(project.xrefs.is_empty());
    }
}
