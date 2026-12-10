# Recipes — eframe and iced

The two beachhead on-ramps (docs/product/proposal.html §4): the smoothest path for an
egui/eframe app and for an iced app. Both snippets mirror code that compiles and runs in
this repo — the egui one is `crates/guiwright-adapter-egui/tests/todo_e2e.rs`; the iced one
is `crates/guiwright-adapter-iced/tests/iced_embedded.rs` +
`examples/counter_form.rs`. Copy the test, swap the app, keep the tests.

## eframe: extract `ui(ctx)`, test that

`EguiAdapter` drives an `egui::Context` windowlessly — the same callback shape as
`eframe::App::update`, minus the `Frame`. The recipe: keep your widget code in a
`fn ui(&mut self, ctx: &Context)` method, call it from `update`, and hand the adapter a
constructor over `&mut self`:

```rust
struct TodoApp { todos: Vec<String>, draft: String }

impl TodoApp {
    /// The extracted UI — this exact method runs under eframe and under
    /// the headless adapter.
    fn ui(&mut self, ctx: &egui::Context) {
        ctx.root_ui(|ui| {
            egui::CentralPanel::default_margins().show(ui, |ui| {
                ui.heading("Todos");
                for todo in &self.todos { ui.label(todo); }
                ui.add(egui::TextEdit::singleline(&mut self.draft).id_salt("draft"));
                if ui.button("Add").clicked() && !self.draft.is_empty() {
                    self.todos.push(std::mem::take(&mut self.draft));
                }
            });
        });
    }
}

impl eframe::App for TodoApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ui(ctx);
    }
}
```

Test it ahead-of-time with the launcher macro (per-test artifacts, trace-on-failure, and
outcome reporting ride along):

```rust
use guiwright_adapter_egui::EguiAdapter;
use guiwright_kit::accesskit::Role;
use guiwright_kit::{App, expect};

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
```

Need per-test state reset? `EguiAdapter::with_state(app)` + the kit's state seams
(`app.reset_state()` between tests) — see the todo e2e's state-seam test.

## iced: the emulator harness + default role registry

The iced adapter builds its AccessKit-shaped tree from widget reports plus a role
registry. `RoleRegistry::new()` starts from `defaults()` — stock widgets (button,
text_input, checkbox…) resolve by role out of the box; contribution is an override, not a
prerequisite. The harness is `iced_test::Emulator` behind
`guiwright_adapter_iced::emulator::embedded_adapter`:

```rust
use guiwright_adapter_iced::RoleRegistry;
use guiwright_adapter_iced::emulator::{embedded_adapter, EmulatorHarness};
use guiwright_kit::App;

// CounterForm is your stock iced `Program` (see
// crates/guiwright-adapter-iced/examples/counter_form.rs for a full one).
let harness = EmulatorHarness::new(CounterForm, (480.0, 320.0)).expect("harness boots");
let adapter = embedded_adapter(harness, RoleRegistry::new());
let mut app = App::launch("my_app", adapter);

app.get_by_role(accesskit::Role::Button, "Increment").click()?;
expect(app.get_by_text("1").first()).to_be_visible()?;
```

With the macro, the same launcher expression rides `#[guiwright_kit::test(app = ...)]`.
Add screenshots and traces the same way as egui — `app.screenshot("main", BlessMode::Failing)?`
(first run writes the per-OS baseline), `app.enable_trace(path)` + `app.finish()` — and audit
with `expect_app().to_be_accessible()` / `app.audit()`.

Feature flag: the iced harness is feature-gated (`--features iced` on
`guiwright-adapter-iced`) so the default build stays framework-free.
