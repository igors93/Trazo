//! The interface language: switching it, saving it and the English labels
//! the real layout shows.
//!
//! The language is kept per thread and the tests' default is the source
//! language, so every test here puts it back when it ends, even on failure.

use eframe::egui::{self, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::{DocDialog, FloorPlanApp};
use crate::i18n::{self, Language};

/// Restores the source language when a test ends, so tests sharing a thread
/// (`--test-threads=1`) keep reading the text as written.
struct SourceLanguageAfterwards;

impl Drop for SourceLanguageAfterwards {
    fn drop(&mut self) {
        i18n::set_language(Language::SOURCE);
    }
}

#[test]
fn switching_the_language_translates_messages_and_is_saved() {
    let _restore = SourceLanguageAfterwards;
    let context = egui::Context::default();
    let mut app = FloorPlanApp::new(&context);
    assert_eq!(app.language, Language::SOURCE);
    assert_eq!(app.current_settings().language, Language::SOURCE);

    app.set_language(Language::English);
    assert_eq!(i18n::language(), Language::English);
    assert_eq!(app.current_settings().language, Language::English);
    assert_eq!(app.message, "Interface language: English.");
    assert_eq!(i18n::tr("Arquivo"), "File");
    // Status messages built at run time are shown translated.
    assert_eq!(
        i18n::tr_text("Parede criada (3,00 m)."),
        "Wall created (3,00 m)."
    );
    assert_eq!(
        i18n::tr_text("Medidas do cômodo alteradas para 3,50 × 4,00 m."),
        "Room size changed to 3,50 × 4,00 m."
    );
    // What the person typed, such as a room name, is never translated.
    assert_eq!(i18n::tr_text("Quarto da Ana"), "Quarto da Ana");

    app.set_language(Language::Portuguese);
    assert_eq!(app.message, "Idioma da interface: Português (Brasil).");
    assert_eq!(app.current_settings().language, Language::Portuguese);
}

#[test]
fn ctrl_comma_opens_the_settings() {
    let _restore = SourceLanguageAfterwards;
    let context = egui::Context::default();
    let mut app = FloorPlanApp::new(&context);
    app.show_start_page = false;
    let event = |pressed| egui::Event::Key {
        key: Key::Comma,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    context.begin_pass(egui::RawInput {
        events: vec![event(true), event(false)],
        ..Default::default()
    });
    app.handle_shortcuts(&context);
    context.end_pass().textures_delta.clear();
    assert_eq!(app.active_doc_dialog, DocDialog::Shortcuts);
}

fn harness(configure: impl FnOnce(&mut FloorPlanApp)) -> Harness<'static, FloorPlanApp> {
    let context = egui::Context::default();
    let mut app = FloorPlanApp::new(&context);
    app.show_start_page = false;
    configure(&mut app);
    let mut harness = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(16)
        .with_accessibility_check(false)
        .with_context_setup(super::theme::apply)
        .build_ui_state(|ui, state: &mut FloorPlanApp| state.show_layout(ui), app);
    harness.step();
    harness.step();
    harness
}

#[test]
fn the_layout_and_the_settings_show_english_labels() {
    let _restore = SourceLanguageAfterwards;
    let mut harness = harness(|app| {
        app.set_language(Language::English);
        app.active_doc_dialog = DocDialog::Shortcuts;
    });
    let shown = |harness: &Harness<'static, FloorPlanApp>, label: &str| {
        harness.query_all_by_label(label).count() > 0
    };
    for label in ["File", "Edit", "Draw", "Engineering", "View", "Help"] {
        assert!(shown(&harness, label), "menu {label} missing");
    }
    assert!(!shown(&harness, "Arquivo"));
    assert!(shown(&harness, "Settings"));
    assert!(shown(&harness, "Interface language"));
    assert!(shown(&harness, "Save shortcuts"));

    // Back to Portuguese from the same dialog's state.
    harness.state_mut().set_language(Language::Portuguese);
    harness.step();
    harness.step();
    assert!(shown(&harness, "Arquivo"));
    assert!(shown(&harness, "Configurações"));
}
