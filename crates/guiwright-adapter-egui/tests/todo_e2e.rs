//! Curated end-to-end example (P1.7): a tiny todo app on the flagship
//! framework, driven exactly the way a user's real test reads — the
//! `#[guiwright_kit::test(app = ...)]` launcher, chained `get_by_*`
//! locators, retry-until-timeout `expect`, and a state seam for per-test
//! reset. This is the "clone one directory, `cargo test` green" conversion
//! event: copy this file into your own crate, swap the app, keep the tests.
//!
//! The app is a stateful struct with an extracted `ui(ctx)` method — the
//! `eframe::App` shape (P1.8) — so the same `ui` runs under `eframe` and
//! under the headless adapter.

use guiwright_adapter_egui::EguiAdapter;
use guiwright_kit::accesskit::Role;
use guiwright_kit::{App, expect};

/// The app under test: a list of todos and an "add" field.
struct TodoApp {
    todos: Vec<String>,
    draft: String,
}

impl TodoApp {
    fn new() -> Self {
        Self {
            todos: vec!["Buy milk".into()],
            draft: String::new(),
        }
    }

    /// The extracted UI (call this from `eframe::App::update` too).
    fn ui(&mut self, ctx: &egui::Context) {
        ctx.root_ui(|ui| {
            egui::CentralPanel::default_margins().show(ui, |ui| {
                ui.heading("Todos");
                for todo in &self.todos {
                    ui.label(todo);
                }
                ui.add(egui::TextEdit::singleline(&mut self.draft).id_salt("draft"));
                if ui.button("Add").clicked() && !self.draft.is_empty() {
                    self.todos.push(std::mem::take(&mut self.draft));
                }
            });
        });
    }
}

/// Launch the todo app the way a real suite does (P1.1 + P1.8).
fn todo_app(name: &str) -> App<EguiAdapter> {
    App::launch(name, EguiAdapter::from_ui(TodoApp::new(), TodoApp::ui))
}

#[guiwright_kit::test(app = todo_app("todo_add_flow"))]
fn adding_a_todo_shows_it(app: &mut App<EguiAdapter>) -> Result<(), Box<dyn std::error::Error>> {
    app.role_locator(Role::TextInput).fill("Walk the dog")?;
    app.get_by_role(Role::Button, "Add").click()?;

    expect(app.get_by_text("Walk the dog").first()).to_be_visible()?;
    Ok(())
}

#[guiwright_kit::test(app = todo_app("todo_initial_state"))]
fn the_seed_todo_is_visible(app: &mut App<EguiAdapter>) -> Result<(), Box<dyn std::error::Error>> {
    expect(app.get_by_text("Buy milk").first()).to_be_visible()?;
    // The chained narrowing reads like Playwright's.
    expect(
        app.role_locator(Role::Window)
            .get_by_role(Role::Button, "Add"),
    )
    .to_be_visible()?;
    Ok(())
}
