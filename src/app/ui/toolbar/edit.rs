//! The "Editar" ribbon tab: clipboard, transforms (move, copy, turn,
//! mirror), offset, trim and extend, and the selection commands.

use eframe::egui::{self, Ui};

use crate::app::tools::{ConstraintTool, ModifyKind};
use crate::app::ui::Glyph;
use crate::app::ui::icons::Icon;
use crate::app::ui::widgets::{
    RIBBON_PANEL_HEIGHT, ribbon_button, ribbon_panel, ribbon_small, ribbon_stack, tip,
    vertical_divider,
};
use crate::app::{FloorPlanApp, Tool};

impl FloorPlanApp {
    /// A button that picks a modify tool.
    fn modify_button(&mut self, ui: &mut Ui, kind: ModifyKind) {
        let enabled = !kind.uses_selection() || self.selection.is_some();
        let hint = match kind.key() {
            Some((_, key)) => format!("{} ({key})", kind.hint()),
            None if kind.uses_selection() => format!("{} Precisa de uma seleção.", kind.hint()),
            None => kind.hint().to_owned(),
        };
        let response = ui
            .add_enabled_ui(enabled, |ui| {
                tip(
                    ribbon_button(
                        ui,
                        Icon::Glyph(kind.glyph()),
                        kind.label(),
                        self.tool == Tool::Modify(kind),
                        false,
                    ),
                    &hint,
                )
            })
            .inner;
        if response.clicked() {
            self.choose_modify_tool(kind);
        }
    }

    pub(super) fn edit_tab(&mut self, ui: &mut Ui) {
        let selected = self.selection.is_some();
        ribbon_panel(ui, "Área de transferência", |ui| {
            ribbon_stack(ui, |ui| {
                if ui
                    .add_enabled_ui(selected, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::Copy), "Copiar", false),
                            "Copiar a seleção (Ctrl+C)",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.copy_selection();
                }
                if ui
                    .add_enabled_ui(selected, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::Cut), "Recortar", false),
                            "Recortar a seleção (Ctrl+X)",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.cut_selection();
                }
                if ui
                    .add_enabled_ui(self.clipboard.is_some(), |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::Paste), "Colar", false),
                            "Colar o que foi copiado; pelo teclado cola sob o cursor (Ctrl+V)",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.paste();
                }
            });
            if ui
                .add_enabled_ui(selected, |ui| {
                    tip(
                        ribbon_button(ui, Icon::Glyph(Glyph::Duplicate), "Duplicar", false, false),
                        "Uma cópia da seleção 1 m abaixo e à direita (Ctrl+D)",
                    )
                })
                .inner
                .clicked()
            {
                self.duplicate_selection();
            }
        });
        vertical_divider(ui, RIBBON_PANEL_HEIGHT);
        ribbon_panel(ui, "Transformar", |ui| {
            for kind in [
                ModifyKind::Move,
                ModifyKind::Copy,
                ModifyKind::Rotate,
                ModifyKind::Mirror,
                ModifyKind::Scale,
            ] {
                self.modify_button(ui, kind);
            }
            ribbon_stack(ui, |ui| {
                for (icon, label, hint, action) in [
                    (
                        Icon::Glyph(Glyph::RotateCw),
                        "Girar 90° ↻",
                        "Girar a seleção 90° no sentido horário, em torno do centro (G)",
                        0,
                    ),
                    (
                        Icon::Glyph(Glyph::RotateCcw),
                        "Girar 90° ↺",
                        "Girar a seleção 90° no sentido anti-horário (Shift+G)",
                        1,
                    ),
                    (
                        Icon::Glyph(Glyph::Mirror),
                        "Espelhar ↔",
                        "Espelhar a seleção da esquerda para a direita, no lugar (H)",
                        2,
                    ),
                ] {
                    if ui
                        .add_enabled_ui(selected, |ui| {
                            tip(ribbon_small(ui, icon, label, false), hint)
                        })
                        .inner
                        .clicked()
                    {
                        match action {
                            0 => self.rotate_selection_quarter(true),
                            1 => self.rotate_selection_quarter(false),
                            _ => self.mirror_selection(true),
                        }
                    }
                }
            });
        });
        vertical_divider(ui, RIBBON_PANEL_HEIGHT);
        ribbon_panel(ui, "Geometria", |ui| {
            for kind in [
                ModifyKind::Offset,
                ModifyKind::Trim,
                ModifyKind::Extend,
                ModifyKind::Fillet,
                ModifyKind::Chamfer,
                ModifyKind::Stretch,
            ] {
                self.modify_button(ui, kind);
            }
        });
        vertical_divider(ui, RIBBON_PANEL_HEIGHT);
        ribbon_panel(ui, "Organizar", |ui| {
            self.modify_button(ui, ModifyKind::Split);
            let several = self.is_multi_selection();
            let grouped = self
                .selected()
                .iter()
                .any(|item| self.project.group_of(*item).is_some());
            // One stack, three rows to a column: grouping, then joining and
            // lining up, then the array.
            ribbon_stack(ui, |ui| {
                if ui
                    .add_enabled_ui(several, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::Group), "Agrupar", false),
                            "Agrupa a seleção: um clique pega o grupo todo, Ctrl+clique um elemento só (Ctrl+G)",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.group_selection();
                }
                if ui
                    .add_enabled_ui(grouped, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::Ungroup), "Desagrupar", false),
                            "Desfaz os grupos da seleção (Ctrl+Shift+G)",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.ungroup_selection();
                }
                if ui
                    .add_enabled_ui(selected, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::Ungroup), "Explodir", false),
                            "Decompõe polilinhas, retângulos, polígonos, grupos, blocos ou cômodos em elementos simples (XP)",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.explode_selection();
                }
                if ui
                    .add_enabled_ui(several, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::Join), "Unir", false),
                            "Une paredes em linha que se tocam, ou desenhos que se tocam pelas pontas (U)",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.join_selection();
                }
                let align = ui
                    .add_enabled_ui(several, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::AlignLeft), "Alinhar ▾", false),
                            "Alinha pelas bordas ou pelo centro da seleção",
                        )
                    })
                    .inner;
                egui::Popup::menu(&align).show(|ui| self.align_menu_items(ui));
                let distribute = ui
                    .add_enabled_ui(self.selection_count() >= 3, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::Distribute), "Distribuir ▾", false),
                            "Espaços iguais entre três ou mais elementos",
                        )
                    })
                    .inner;
                egui::Popup::menu(&distribute).show(|ui| self.distribute_menu_items(ui));
                if ui
                    .add_enabled_ui(selected, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Glyph(Glyph::Repeat), "Repetir...", false),
                            "Cópias em linhas e colunas, ou em volta de um centro",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.open_repeat_dialog();
                }
            });
        });
        vertical_divider(ui, RIBBON_PANEL_HEIGHT);
        ribbon_panel(ui, "Restrições", |ui| {
            for kind in ConstraintTool::ALL {
                if tip(
                    ribbon_button(
                        ui,
                        Icon::Glyph(kind.glyph()),
                        kind.label(),
                        self.tool == Tool::Constrain(kind),
                        false,
                    ),
                    kind.hint(),
                )
                .clicked()
                {
                    self.set_tool(Tool::Constrain(kind));
                }
            }
            let constrained = self.selection_has_constraints();
            ribbon_stack(ui, |ui| {
                if ui
                    .add_enabled_ui(constrained, |ui| {
                        tip(
                            ribbon_small(ui, Icon::Delete, "Remover", false),
                            "Remove as restrições das paredes e desenhos selecionados (a geometria fica como está)",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.remove_selection_constraints();
                }
            });
        });
        vertical_divider(ui, RIBBON_PANEL_HEIGHT);
        ribbon_panel(ui, "Seleção", |ui| {
            ribbon_stack(ui, |ui| {
                if tip(
                    ribbon_small(ui, Icon::Glyph(Glyph::SelectAll), "Selecionar tudo", false),
                    "Selecionar tudo o que o filtro deixa passar (Ctrl+A)",
                )
                .clicked()
                {
                    self.select_all();
                }
                if ui
                    .add_enabled_ui(selected, |ui| {
                        tip(
                            ribbon_small(
                                ui,
                                Icon::Glyph(Glyph::SelectSimilar),
                                "Semelhantes",
                                false,
                            ),
                            "Selecionar os elementos do mesmo tipo do selecionado",
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.select_similar();
                }
                if tip(
                    ribbon_small(ui, Icon::Glyph(Glyph::InvertSelection), "Inverter", false),
                    "Selecionar o que não está selecionado (segue o filtro)",
                )
                .clicked()
                {
                    self.invert_selection();
                }
            });
        });
    }
}
