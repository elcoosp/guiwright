<div align="center">
  <img src="https://cdn.jsdelivr.net/gh/elcoosp/guiwright@main/docs/logo.png" alt="Guiwright Logo" width="300"/>
  <p>
    <strong>Playwright-style GUI testing for Rust, grounded in the real AccessKit tree.</strong><br/>
    Guiwright resolves <code>get_by_*</code> locators against each framework’s actual accessibility tree, sends input through its real pipeline, and waits on tree diffs—never sleeps. Use it to test egui, Masonry/Xilem, iced, Freya, Slint, Floem, or GPUI apps headlessly, in-process, or over a socket. The core is <code>unsafe</code>-free, runs on Rust 1.95+, and ships with perceptual screenshot baselines and replayable <code>gwtrace</code> archives.
  </p>
  <p>
    <a href="https://github.com/elcoosp/guiwright/actions"><img src="https://img.shields.io/github/actions/workflow/status/elcoosp/guiwright/ci.yml?style=flat-square&label=build" alt="Build status"/></a>
    <a href="https://crates.io/crates/guiwright-kit"><img src="https://img.shields.io/crates/v/guiwright-kit?style=flat-square" alt="crates.io"/></a>
    <a href="https://docs.rs/guiwright-kit"><img src="https://img.shields.io/docsrs/guiwright-kit?style=flat-square" alt="docs.rs"/></a>
    <a href="https://github.com/elcoosp/guiwright"><img src="https://img.shields.io/badge/MSRV-1.95-blue?style=flat-square" alt="MSRV 1.95"/></a>
    <a href="https://github.com/elcoosp/guiwright/blob/main/LICENSE-MIT"><img src="https://img.shields.io/github/license/elcoosp/guiwright?style=flat-square" alt="License"/></a>
    <a href="https://github.com/elcoosp/guiwright"><img src="https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-lightgrey?style=flat-square" alt="Platforms"/></a>
    <a href="https://github.com/elcoosp/guiwright"><img src="https://img.shields.io/badge/unsafe-forbidden-success?style=flat-square" alt="unsafe code forbidden"/></a>
  </p>
  <p>
    <a href="#quickstart">Quickstart</a> •
    <a href="#features">Features</a> •
    <a href="#how-it-works">How it works</a> •
    <a href="#usage">Usage</a> •
    <a href="#status">Status</a> •
    <a href="docs/">Docs</a>
  </p>
</div>

## Quickstart

Requires Rust 1.95+ (edition 2024). Tests run headless in your process—no display server, no window.

Add the kit as a dev-dependency:

```toml
[dev-dependencies]
guiwright-kit = "1"
```

> Pre-publish (or to track `main`): `guiwright-kit = { git = "https://github.com/elcoosp/guiwright" }`.

Write a test against the built-in fixture (a "Save" button, a "Welcome, Ada" label, and an "Email" input):

```rust
use guiwright_kit::accesskit::Role;
use guiwright_kit::{App, expect};

#[guiwright_kit::test]
fn login_flow(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    app.get_by_role(Role::Button, "Save").click()?;

    expect(app.get_by_text("Welcome, Ada")).to_be_visible()?;

    Ok(())
}
```

`accesskit` is re-exported from the kit (`guiwright_kit::accesskit`), so there is one
`Role` type across the whole test — no separate `accesskit` dependency to keep in sync.

Run it:

```bash
cargo test
```

The macro wires per-test artifacts and reports pass/fail. Swap in a real framework with `App::launch(name, adapter)`.

## Features

- **Playwright-shaped API** — `get_by_*` locators with strict mode, `expect().to_*()` retry-until-timeout assertions, `.not()`, `wait_for`, `all()`, count reads, and bulk text reads.
- **Event-driven auto-wait** — actions gate on attached / visible / stable / enabled / receives-events checks, woken by tree diffs and frame boundaries. No polling, no sleeps.
- **Real trees, real input** — selectors resolve against the framework’s AccessKit tree; clicks and keys go through its actual input pipeline at frame boundaries.
- **One contract, four doors** — the same `FrameworkAdapter` runs in-process and over Unix sockets, TCP, WebSocket, or an in-process duplex. Identical semantics everywhere.
- **Perceptual screenshots and traces** — weighted YIQ pixel diffs with per-OS baselines and a bless flow; `gwtrace/v1` archives render into a self-contained scrubber HTML or attach live to a running session.
- **Safe and lean** — `unsafe` is forbidden workspace-wide; the framework-agnostic core depends only on `accesskit`, `accesskit_consumer`, `thiserror`, `tracing`, and `regex`—no transport or UI stack.
- **Budgets as CI gates** — Criterion benches plus a `check_budgets` guard fail the build on p95 regressions against `bench/budgets.toml`.

## How it works

Every framework implements one `FrameworkAdapter` trait whose methods execute on the UI thread at frame boundaries. Frameworks that already emit AccessKit trees (egui, Masonry, Freya) hand their `TreeUpdate`s to the adapter; for iced, the adapter builds one from widget reports plus an app-contributed role registry. Selectors resolve against that tree, actions rendezvous with the next frame, and waiters wake on diffs and frame-presented events. In remote mode the same contract is served as a GWP session over a socket.

```mermaid
flowchart LR
  T["Test / kit<br/>App, locators, expect"] --> C["guiwright-core<br/>selector resolution,<br/>actionability, wait"]
  C --> A["FrameworkAdapter<br/>egui, masonry, iced, freya"]
  A --> U["App under test"]
  A -- "tree diffs and presented frames" --> C
  C --> O["Artifacts<br/>guiwright-shot diffs,<br/>guiwright-trace zips"]
  T -. "remote mode" .-> P["guiwright-proto<br/>GWP over UDS/TCP/WS"]
  P --> D["guiwright-driver<br/>session server"]
  D --> A
```

## Usage

### Embedded tests

The quickstart above is the smallest useful case. For a real app, hand the macro a
launcher expression and drive it with the same API — the macro keeps the per-test
artifacts, trace-on-failure deep link and outcome reporting:

```rust
use guiwright_kit::accesskit::Role;
use guiwright_kit::{App, expect};
use guiwright_adapter_egui::EguiAdapter;

#[guiwright_kit::test(app = App::launch("my_app", EguiAdapter::new(my_ui)))]
fn save_flow(app: &mut App<EguiAdapter>) -> Result<(), Box<dyn std::error::Error>> {
    app.get_by_role(Role::Button, "Save").click()?;
    expect(app.get_by_text("Saved")).to_be_visible()?;
    Ok(())
}
```

Locators chain like Playwright's — `app.get_by_role(Role::Dialog, "Settings").get_by_role(Role::Button, "Save")` — with `.filter(...)`, `.or(...)`, `.and(...)`, `.first()`, `.nth(n)` and `.locator(child)` for narrowing.

### Remote sessions and the CLI

Serve an adapter over a Unix socket, then attach the `guiwright` REPL:

```bash
GUIWRIGHT_DRIVER=uds:///tmp/app.gwp ./my-app &
guiwright repl --uds /tmp/app.gwp
```

```text
gw> snapshot tree
@3: 12 nodes
gw> get role Button Save
resolved Button "Save" (generation 0) rect=[16,16 → 136,48]
gw> click
Button "Save": clicked (frame 7)
```

The same session pastes into a `gwtest/v1` spec and runs in CI with workers, retries, sharding, and JUnit/HTML reports:

```bash
guiwright test --uds /tmp/app.gwp
guiwright test --tcp 127.0.0.1:41234 --shard 1/3 --retries 2 \
  --report junit --report html --out guiwright-report
```

### Screenshots and traces

```rust
app.screenshot("main", BlessMode::Failing)?; // first run writes the baseline
app.screenshot("main", BlessMode::Off)?;     // later runs: matched or mismatch
```

A mismatch writes `.new.png` and `.diff.png`; `GUIWRIGHT_BLESS=1` (or `guiwright bless <dir>`) promotes them. Set `GW_TRACE=1` to record a `gwtrace/v1` zip per test; `guiwright show-trace <archive>` renders the scrubber.

For more, see the curated end-to-end example ([`crates/guiwright-adapter-egui/tests/todo_e2e.rs`](crates/guiwright-adapter-egui/tests/todo_e2e.rs) — a tiny todo app with the `#[test(app = ...)]` launcher, chained locators and `expect`), the [downstream glue](examples/downstream-glue), and the [architecture guide](docs/architecture.md).

Scaffold a new project with the template:

```bash
cargo generate elcoosp/guiwright
```

## Status

> [!NOTE]
> Stable at 1.0.0. CI tests egui and Masonry adapters on Linux, macOS, and Windows; iced and Freya run in feature-gated test jobs. Slint, Floem, and GPUI have documented build constraints. The core is `unsafe`-free and depends only on `accesskit`, `accesskit_consumer`, `thiserror`, `tracing`, and `regex`. See the [adapter tiers](docs/architecture.md) for per-framework coverage.

## Learn more

- [Architecture](docs/architecture.md) — the adapter contract, GWP wire format, and design decisions.
- [Examples](examples/) — downstream glue and end-to-end usage.
- [Playwright parity](docs/architecture.md) — the full locator and assertion mapping.
