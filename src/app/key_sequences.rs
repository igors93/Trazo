//! Two-letter shortcuts in the Revit way (T-21): `WA` wall, `DR` door,
//! `WN` window, `DI` dimensions, `VV` visibility/graphics, `MV` move, `TR`
//! trim, `SL` split, `MA` match properties, `PN`/`UP` pin and unpin,
//! `HH`/`HI`/`HR`/`RH` temporary hide/isolate, `DW` demolish, `TL` thin
//! lines, `GE` edit group, `DP` duplicate view, `RP` repeating detail and
//! `CM` the command palette. The codes are the person's to change (saved
//! with the preferences); a single-letter shortcut still works alone, and
//! the three that act at once (H mirror, G rotate, U join) wait a moment
//! when they may begin a code.

use eframe::egui::{self, Key};

use super::{DocDialog, FloorPlanApp, Tool, tools::ModifyKind};
use crate::domain::model::OpeningKind;

/// The second letter must come within this time (seconds).
const SEQUENCE_WINDOW: f64 = 0.7;

/// The default codes and the commands they run.
pub(super) const DEFAULT_KEYMAP: [(&str, &str); 31] = [
    ("WA", "parede"),
    ("DR", "porta"),
    ("WN", "janela"),
    ("DI", "cotas"),
    ("VV", "graficos"),
    ("MV", "mover"),
    ("TR", "aparar"),
    ("SL", "dividir"),
    ("SC", "escalar"),
    ("XP", "explodir"),
    ("MA", "igualar_propriedades"),
    ("PN", "fixar"),
    ("UP", "soltar"),
    ("HH", "ocultar_temporario"),
    ("HI", "isolar_temporario"),
    ("HR", "restaurar_temporario"),
    ("RH", "revelar_ocultos"),
    ("DW", "demolir"),
    ("TL", "linhas_finas"),
    ("GE", "editar_grupo"),
    ("DP", "duplicar_vista"),
    ("RP", "detalhe_repetido"),
    ("CM", "paleta"),
    ("BX", "section_box"),
    ("PT", "pintar_face_3d"),
    ("FY", "voo_3d"),
    ("TD", "vista_3d_vinculada"),
    ("ZW", "zoom_janela"),
    ("ZS", "zoom_selecao"),
    ("ZE", "enquadrar"),
    ("ZR", "reguas_tela"),
];

/// What a command does, for the shortcuts dialog.
pub(super) fn command_label(command: &str) -> &'static str {
    match command {
        "parede" => "Parede",
        "porta" => "Porta",
        "janela" => "Janela",
        "cotas" => "Cotas associativas",
        "graficos" => "Visibilidade/gráficos (VV)",
        "mover" => "Mover",
        "aparar" => "Aparar",
        "dividir" => "Dividir",
        "escalar" => "Escalar seleção (SC)",
        "explodir" => "Explodir objetos compostos (XP)",
        "igualar_propriedades" => "Igualar propriedades",
        "fixar" => "Fixar (não mover nem apagar)",
        "soltar" => "Soltar",
        "ocultar_temporario" => "Ocultar temporário",
        "isolar_temporario" => "Isolar temporário",
        "restaurar_temporario" => "Restaurar ocultos/isolados",
        "revelar_ocultos" => "Revelar ocultos",
        "demolir" => "Demolir (fase atual)",
        "linhas_finas" => "Linhas finas",
        "editar_grupo" => "Editar grupo",
        "duplicar_vista" => "Duplicar vista",
        "detalhe_repetido" => "Detalhe repetido na linha",
        "paleta" => "Paleta de comandos",
        "section_box" => "Section Box 3D (BX)",
        "pintar_face_3d" => "Pintar face 3D (PT)",
        "voo_3d" => "Fly Mode 3D (FY)",
        "vista_3d_vinculada" => "Vista 3D vinculada 2D+3D (TD)",
        "zoom_janela" => "Zoom por janela (ZW)",
        "zoom_selecao" => "Zoom na seleção (ZS)",
        "enquadrar" => "Enquadrar tudo (ZE)",
        "reguas_tela" => "Alternar réguas de tela (ZR)",
        _ => "?",
    }
}

/// The single-letter actions that wait for a possible second letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeferredKey {
    Mirror,
    Rotate,
    Join,
}

fn letter_of(key: Key) -> Option<char> {
    let name = key.name();
    let mut chars = name.chars();
    let first = chars.next()?;
    (chars.next().is_none() && first.is_ascii_alphabetic()).then_some(first.to_ascii_uppercase())
}

impl FloorPlanApp {
    fn keymap_command(&self, code: &str) -> Option<String> {
        self.keymap
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(code))
            .map(|(_, command)| command.clone())
    }

    fn keymap_starts_with(&self, letter: char) -> bool {
        self.keymap.iter().any(|(code, _)| {
            code.chars()
                .next()
                .is_some_and(|c| c.eq_ignore_ascii_case(&letter))
        })
    }

    fn run_deferred(&mut self, deferred: DeferredKey) {
        match deferred {
            DeferredKey::Mirror => self.mirror_selection(true),
            DeferredKey::Rotate => self.rotate_fixture_or_next(),
            DeferredKey::Join => self.join_selection(),
        }
    }

    /// One frame of two-letter shortcuts; true when this frame's letter
    /// belongs to a code (its single-letter shortcut must not run).
    pub(super) fn step_key_sequence(&mut self, ctx: &egui::Context, idle: bool) -> bool {
        let now = ctx.input(|input| input.time);
        if let Some((_, at)) = self.key_sequence
            && now - at > SEQUENCE_WINDOW
        {
            self.key_sequence = None;
            if let Some(deferred) = self.deferred_key.take() {
                self.run_deferred(deferred);
            }
        }
        if !idle {
            return false;
        }
        let letter = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if modifiers.is_none() => letter_of(*key),
                _ => None,
            })
        });
        let Some(letter) = letter else {
            return false;
        };
        if let Some((first, _)) = self.key_sequence.take() {
            let code: String = [first, letter].iter().collect();
            if let Some(command) = self.keymap_command(&code) {
                self.deferred_key = None;
                self.run_key_command(&command);
                return true;
            }
            if let Some(deferred) = self.deferred_key.take() {
                self.run_deferred(deferred);
            }
        }
        if self.keymap_starts_with(letter) {
            self.key_sequence = Some((letter, now));
            let deferred = match letter {
                'H' => Some(DeferredKey::Mirror),
                'G' => Some(DeferredKey::Rotate),
                'U' => Some(DeferredKey::Join),
                _ => None,
            };
            if let Some(deferred) = deferred {
                self.deferred_key = Some(deferred);
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                    SEQUENCE_WINDOW + 0.05,
                ));
                return true;
            }
        }
        false
    }

    /// Runs a command by its name (from a code or the MCP).
    pub(super) fn run_key_command(&mut self, command: &str) {
        match command {
            "parede" => self.set_tool(Tool::Wall),
            "porta" => self.set_tool(Tool::Opening(OpeningKind::Door)),
            "janela" => self.set_tool(Tool::Opening(OpeningKind::Window)),
            "cotas" => self.active_doc_dialog = DocDialog::Dimensions,
            "graficos" => self.active_doc_dialog = DocDialog::Graphics,
            "mover" => self.set_tool(Tool::Modify(ModifyKind::Move)),
            "aparar" => self.set_tool(Tool::Modify(ModifyKind::Trim)),
            "dividir" => self.set_tool(Tool::Modify(ModifyKind::Split)),
            "escalar" => self.choose_modify_tool(ModifyKind::Scale),
            "explodir" => self.explode_selection(),
            "igualar_propriedades" => self.match_selection_properties(),
            "fixar" => self.pin_selection(true),
            "soltar" => self.pin_selection(false),
            "ocultar_temporario" => self.temporary_hide(),
            "isolar_temporario" => self.temporary_isolate(),
            "restaurar_temporario" => self.temporary_reset(),
            "revelar_ocultos" => self.toggle_reveal_hidden(),
            "demolir" => self.demolish_selection(),
            "linhas_finas" => self.toggle_thin_lines(),
            "editar_grupo" => self.edit_selected_group(),
            "duplicar_vista" => self.duplicate_active_view(),
            "detalhe_repetido" => self.repeating_detail_from_selection(),
            "paleta" => self.open_command_palette(),
            "section_box" => {
                if !self.view3d.open && !self.view3d.linked_split {
                    self.view3d.open = true;
                    self.sync_3d_scene();
                }
                self.view3d.section_box.enabled = !self.view3d.section_box.enabled;
                self.message = if self.view3d.section_box.enabled {
                    "Section Box 3D (BX) ativado.".to_owned()
                } else {
                    "Section Box 3D (BX) desativado.".to_owned()
                };
            }
            "pintar_face_3d" => {
                if !self.view3d.open && !self.view3d.linked_split {
                    self.view3d.open = true;
                    self.sync_3d_scene();
                }
                self.view3d.paint_mode = !self.view3d.paint_mode;
                self.message = if self.view3d.paint_mode {
                    "Pintar Face 3D (PT) ativado: clique numa face 3D para revestir.".to_owned()
                } else {
                    "Pintar Face 3D (PT) desativado.".to_owned()
                };
            }
            "voo_3d" => {
                if !self.view3d.open && !self.view3d.linked_split {
                    self.view3d.open = true;
                    self.sync_3d_scene();
                }
                self.view3d.fly.toggle(&mut self.view3d.camera);
                self.message = if self.view3d.fly.active {
                    "Fly Mode 3D (FY) ativado: WASD/QE + arraste para olhar + roda velocidade."
                        .to_owned()
                } else {
                    "Fly Mode 3D (FY) desativado.".to_owned()
                };
            }
            "vista_3d_vinculada" => {
                self.view3d.linked_split = !self.view3d.linked_split;
                if self.view3d.linked_split {
                    self.view3d.open = true;
                    self.sync_3d_scene();
                    self.message =
                        "Vista 3D Vinculada (TD) ativada lado a lado com a planta 2D.".to_owned();
                } else {
                    self.message = "Vista 3D Vinculada (TD) desativada.".to_owned();
                }
            }
            "zoom_janela" => self.set_tool(Tool::ZoomWindow),
            "zoom_selecao" => self.zoom_to_current_selection(),
            "enquadrar" => self.fit_view_requested(),
            "reguas_tela" => self.toggle_rulers(),
            _ => self.message = format!("Comando desconhecido: {command}."),
        }
    }

    /// `PN`/`UP` on the selection.
    pub(super) fn pin_selection(&mut self, pinned: bool) {
        let selected = self.selected();
        if selected.is_empty() {
            self.message = "Selecione o que fixar ou soltar.".to_owned();
            return;
        }
        let previous = self.project.clone();
        let count = self.project.set_pinned(&selected, pinned);
        if count > 0 && self.record_change(previous) {
            self.message = if pinned {
                format!(
                    "{count} elemento(s) fixado(s): não se movem nem se apagam até soltar (UP)."
                )
            } else {
                format!("{count} elemento(s) solto(s).")
            };
        }
    }

    /// `MA`: the first selected element gives its properties to the others.
    pub(super) fn match_selection_properties(&mut self) {
        let Some(source) = self.selection else {
            self.message = "MA: selecione a origem e, com Shift, os destinos.".to_owned();
            return;
        };
        let targets: Vec<_> = self.selection_extra.clone();
        if targets.is_empty() {
            self.message =
                "MA: com Shift+clique, junte à seleção os elementos que recebem as propriedades."
                    .to_owned();
            return;
        }
        let previous = self.project.clone();
        match self.project.match_properties(source, &targets) {
            Ok(count) => {
                if self.record_change(previous) {
                    self.message = format!("Propriedades igualadas em {count} elemento(s).");
                }
            }
            Err(error) => {
                self.project = previous;
                self.message = error;
            }
        }
    }

    /// `GE`: the selected element's group alone on screen, its members
    /// picked one by one; *Excluir do grupo* takes one out; `HR` ends it.
    pub(super) fn edit_selected_group(&mut self) {
        let Some(selected) = self.selection else {
            self.message = "GE: selecione um membro do grupo.".to_owned();
            return;
        };
        let Some(group) = self
            .project
            .groups
            .iter()
            .find(|g| g.members.contains(&selected))
            .cloned()
        else {
            self.message = "O elemento não está em um grupo.".to_owned();
            return;
        };
        self.editing_group = Some(group.id);
        self.set_selection_set(group.members.clone());
        self.temporary_isolate();
        self.set_selection(Some(selected));
        self.message = format!(
            "Editando o grupo \"{}\": o resto fica isolado; Ctrl+clique escolhe um membro, HR termina.",
            group.name
        );
    }

    /// Takes the selected element out of the group being edited.
    pub(super) fn exclude_selection_from_group(&mut self) {
        let Some(selected) = self.selection else {
            return;
        };
        let previous = self.project.clone();
        match self.project.exclude_from_group(selected) {
            Ok(()) => {
                if self.record_change(previous) {
                    self.message = "Membro excluído do grupo.".to_owned();
                }
            }
            Err(error) => {
                self.project = previous;
                self.message = error;
            }
        }
    }

    /// `DP`: a copy of the active plan view.
    fn duplicate_active_view(&mut self) {
        let Some(view) = self.project.graphics.active_view else {
            self.message = "DP: ative uma vista de planta para duplicá-la.".to_owned();
            return;
        };
        let previous = self.project.clone();
        match self.project.graphics.duplicate_view(
            view,
            crate::domain::graphics::DuplicateMode::Plain,
            None,
        ) {
            Ok(_) => {
                if self.record_change(previous) {
                    self.message = "Vista duplicada (sem cotas e notas).".to_owned();
                }
            }
            Err(error) => {
                self.project = previous;
                self.message = error;
            }
        }
    }

    /// `RP`: the selected drawn line becomes a repeating detail of bricks.
    fn repeating_detail_from_selection(&mut self) {
        use crate::domain::{drawing::Shape, editing_aids::DetailSymbol};
        let line = self.selection.and_then(|selected| match selected {
            super::Selection::Drawing(id) => self.project.drawing(id).and_then(|d| match d.shape {
                Shape::Line { start, end } => Some((id, start, end)),
                _ => None,
            }),
            _ => None,
        });
        let Some((id, start, end)) = line else {
            self.message =
                "RP: selecione uma linha desenhada; ela vira um detalhe repetido de tijolos."
                    .to_owned();
            return;
        };
        let previous = self.project.clone();
        let result = self
            .project
            .add_repeating_detail(start, end, DetailSymbol::Brick, 0.20, 0.10)
            .map(|_| {
                self.project
                    .delete_elements(&[super::Selection::Drawing(id)]);
            });
        match result {
            Ok(()) => {
                if self.record_change(previous) {
                    self.message =
                        "Detalhe repetido criado ao longo da linha (tijolos de 20 cm).".to_owned();
                }
            }
            Err(error) => {
                self.project = previous;
                self.message = error;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_two_letters_and_unique_and_every_command_has_a_label() {
        let mut seen = std::collections::HashSet::new();
        for (code, command) in DEFAULT_KEYMAP {
            assert_eq!(code.len(), 2);
            assert!(seen.insert(code), "{code} repetido");
            assert_ne!(command_label(command), "?", "{command}");
        }
        assert_eq!(letter_of(Key::W), Some('W'));
        assert_eq!(letter_of(Key::F1), None);
    }
}
