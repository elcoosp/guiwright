## P0 — It doesn't exist where users install from

I verified: `crates.io/api/v1/crates/guiwright-kit` → **"crate does not exist"**. `registry.npmjs.org/guiwright` → **404**. GitHub releases → **empty**;‍ the only tag is a stale `v0.2.0`.‪ You claim "Stable at 1.0.0" in the README,︎ but the quickstart is a git dependency with no version pin.⁠

- **Actually run the release.‌** You built the whole runway (`just release-prep` → `release-tag`,︊ topo-sorted publish, TS lockstep bump,‍ git-cliff) and never took off.︄ Nothing below matters until `cargo add guiwright-kit --dev` works. This is a one-evening task,⁡ not a milestone.︋
- Post-publish: swap README badges to real crates.︆io/docs.rs badges, quickstart to `guiwright-kit = "1"`,︋ and add `cargo-semver-checks` to CI — you're about to make semver promises across 18 crates + a wire schema + an npm client in lockstep;⁣ make the gate mechanical.︌
- The `package` CI job uses `--no-verify`;﻿ after first publish,︆ flip it to verify against the real index so the "internal deps aren't on crates.io" excuse retires itself.⁣

## P1 — First-ten-minutes DX (where a curious user bounces)

**1. The headline macro is a demo toy.︂** `#[guiwright_kit::test]` ignores its attribute tokens and _always_ calls `App::launch_fixture`.‪ The moment somebody tests their real app,︌ they lose the macro's artifact wiring,﻿ trace-on-failure deep link,​ and outcome reporting,︆ and must hand-roll `App::launch` + `finish()`.︋ Accept a launcher:

```rust
#[guiwright_kit::test(app = my_app())]          // expr returning App<A>
fn save_flow(app: &mut App<EguiAdapter>) -> Result<(), Box<dyn Error>> { ... }
```

This is the single highest-leverage API change in the repo.︃

**2. Re-export `accesskit` from the kit.‎** The quickstart makes users add `accesskit = "0.25"` themselves and pass `accesskit::Role` into your API.︊ Your recon shows masonry on 0.⁮21,⁮ GPUI on 0.‭24,‭ egui/freya on 0.⁯25 — users _will_ hit "expected `Role`, found `Role`" across versions. `pub use accesskit;` in `guiwright-kit` (and adapters) kills that entire error class and deletes a quickstart line.​

**3. Your most important error message names an API that doesn't exist.﻿** `CoreError::Ambiguous` says "narrow it with `.first()`,︍ `.nth(n)`,︍ `.last()` or a `.filter()`" — there is no `filter()` on `Locator` (it's `has_text`/`has`/`has_not`/`locator`).︋ Either fix the message to name real methods,⁫ or better, add the Playwright-shaped `filter(FilterOptions { has, has_not, has_text })` so the message becomes true.⁯ Strict-mode violation is the error every new user sees first;⁭ it must be copy-paste correct.‬

**4. Locators don't chain like Playwright's.︊** Narrowing today requires importing `guiwright_core::Selector` and hand-building `Selector::role_named(...)` to pass into `.locator(&child)`.⁤ Add `get_by_role/get_by_text/get_by_test_id/...` _on `Locator`_ so `app.get_by_role(Role::Dialog, "Settings").get_by_role(Role::Button, "Save")` just works. Also add `.or()` / `.and()` combinators — the standard flake-resistant locator pattern.⁯

**5. The quickstart teaches bad ergonomics.‌** `Result<(), String>` + `.map_err(|e| e.to_string())?` on every line — but your macro already accepts any `E: Display`.​ Show `Result<(), Box<dyn std::error::Error>>` with bare `?`.⁭ Free DX, zero code.

**6. `Guiwright.toml` only configures screenshots.‌** Grow it into the project config people expect: `[timeouts] action/assert` (the 5s `DEFAULT_TIMEOUT` in `core/expect.rs` is currently unreachable except per-call `with_timeout`),‭ `[trace] mode = "on-failure"`,‭ baseline dir, runner defaults (workers/retries/shard), env overrides. Playwright's config file is half its DX;︋ yours is a stub.﻿

**7. Real-app examples are buried.⁡** README says "see `examples/`" but top-level `examples/` only holds gpui/floem downstream glue;︍ the good consumer walkthroughs live as `cargo run -p guiwright-adapter-iced --example counter_form` — undiscoverable. Ship one curated,﻿ runnable end-to-end app per tier-1 framework (a tiny todo/form app with tests,︃ baselines, traces, and a CI file users can copy),⁡ plus a `cargo-generate` template. "Clone one directory, `cargo test`, green" is the conversion event.‬

**8. egui has no `eframe` story.** `EguiAdapter::new(impl FnMut(&Context))` is kittest-shaped; real apps are `eframe::App::update(&mut self, ctx, frame)`.‎ Ship a documented bridge (or adapter constructor) for `eframe::App`,⁬ and a "extract your `ui(ctx)`" recipe. egui is your flagship — its on-ramp should be the smoothest,⁢ not the most manual.︍

## P2 — Feature gaps real apps hit in week one

- **State seams don't work on egui.︄** `run_in` is implemented only by iced,︍ freya, and the mock — the flagship adapter returns `Unsupported`,︃ so `mock().reset_state()` is dead for egui users.⁭ Implement it (the closure can own/serve `&mut dyn Any` state) and add masonry/slint next. Per-test state reset is _the_ reason people adopt a harness over hand-rolled tests.⁯
- **iced's role registry is app-contributed.︂** Ship a default registry covering stock iced widgets so `get_by_role` works out of the box;⁣ contribution becomes an override,︅ not a prerequisite.︍
- **Missing Playwright verbs:** `clear()`,︊ `press_sequentially()` (real per-key typing vs `fill`'s commit), `bounding_box()`, and the immediate soft-checks `is_visible()/is_enabled()/is_checked()` (you have retry-assertions and `wait_for`, but no non-throwing reads for conditionals). Also `expect(...).to_have_attribute`-style escape hatch → a generic `to_have_fact(key, value)` over your describe/state facts.
- **Flake tooling:** runner has retries/sharding; add `--repeat-each N`, seeded jitter (frame pacing, CPU throttling via the virtual clock), and a "flaky report" that names the wait that varied. You're uniquely positioned for this because your waits are event-driven and traced.
- **Monkey/fuzz mode:** you already have ghost-input replay (m99) and proptest in-tree. A `guiwright fuzz` that generates action sequences from the live a11y tree, then _shrinks_ a failure to a minimal `gwtest/v1` spec + trace, would be a genuinely novel feature nobody else in the Rust GUI space has.

## P3 — The differentiator you're sitting on: accessibility

You resolve against the _real AccessKit tree_ — that means every guiwright test can double as an **accessibility audit**. Ship an axe-core-style assertion family: every interactive node has an accessible name, focus order is sane, hit-target sizes, no role-less clickables, (with pixels) contrast checks. `expect(app).to_be_accessible()` or a `guiwright audit` report. This turns "Playwright for Rust GUIs" into "the tool that makes Rust GUIs accessible" — a category you'd own, and it rhymes with your alacer work.

## P4 — Production hardening & ecosystem

- **CI gaps vs your own claims:** no MSRV 1.85 job (you test stable only while advertising 1.85+); §18 promises CI "against each framework's release **and main**" but there's no scheduled canary job — framework churn is your #1 documented risk, so add a weekly cron build against upstream mains + Dependabot/Renovate. Add `cargo-deny` + `cargo audit`, `cargo doc -D warnings`, and a coverage pass (you have ~40k LOC of tests; show it).
- **Compile weight is DX:** `guiwright-kit` unconditionally pulls tokio (rt-multi-thread), proto, viewer, tracing-subscriber. Feature-gate `remote`/`live` so the default embedded install is lean, and add a _compile-time budget_ to your budget gates — "time to first green test" is the metric test tools live or die by.
- **Remote door security:** TCP/WS have no auth and no loopback-default enforcement. For a driver that injects input into a running app: default-bind loopback, optional handshake token, and a documented threat model. Also a trace-redaction note (traces capture UI text = potentially user data).
- **Adapter conformance kit:** extract your cross-adapter tests into a published `guiwright-conformance` crate any third-party adapter can run to earn a tier badge. That's how you get adapters for Dioxus desktop, Makepad, Vizia without writing them yourself. Pair with upstream PRs you've already scoped (floem headless IME, GPUI test-platform a11y) — each merged PR is distribution into that framework's community.
- **TS client:** `"main": "src/client.ts"` ships raw TypeScript — works on Node 24's type-stripping, breaks most bundler/older-Node consumers. Build to `dist/` with `.js` + `.d.ts`, add an `exports` map, then publish the npm package for real (the release job exists).
- **Community surface:** no CONTRIBUTING, SECURITY.md, issue templates, or discussions. Your lint policy living in Cargo.toml comments is fine for you, hostile to contributor #1. Add a GitHub Action (`uses: elcoosp/guiwright-action`) that provisions deps, runs tests, uploads traces, and comments screenshot diffs on PRs — that Action is a billboard on every repo that adopts you.
- **Dogfood your own stack:** alacer is accessibility-first and retained-mode — a `guiwright-adapter-alacer` plus a real alacer test suite is your first honest external-style user and a published case study; aeolus's GPUI flagship backend exercises the hardest glue you have. Real users start with you.
