# Outreach drafts — the four stargazers

Ready-to-send drafts (written 2026-12-11, **not sent**). Send R1 first: every draft promises
"publishing 1.0 this week", and the first command a recipient runs must work. Priority:
cpursley → JhonMA82 → syphrpunk (after the MCP surface exists) → jmikedupont2 (zero-call,
listing PR only).

## 1. cpursley (Chase Pursley) — design partner #1

**Evidence:** starred 2026-11-20 mid an iced-ecosystem sweep (AccessKit, iced-mcp,
shadcn-iced, iced-kit…). Active on Sketch-Rust, an appraisal sketching app in Rust
(iced + wgpu, Win/macOS/Android/web, real MSI releases). E6: an open issue in his orbit
asks for stable widget ids + iced selectors for headless tests and agents.

**Play:** write the first Sketch-Rust test suite yourself as a PR (headless iced harness,
a couple of flow tests + one baseline + an audit). Ambassador ask: a case study.

> Hi Chase — saw you starred guiwright while exploring the iced ecosystem, and that you're
> contributing to Sketch-Rust. Guiwright does Playwright-style headless tests on iced's real
> AccessKit tree (auto-wait locators, per-OS screenshot baselines, time-travel traces).
> I'm publishing 1.0 this week and would like Sketch-Rust to be the first real app it tests —
> I will write the initial suite as a PR, no work from you. Open to it? If it's useful, I
> would love to write up how you use it.

## 2. JhonMA82 (Juan José) — distribution integrator

**Evidence:** starred 2026-11-23. Ships universal-rust-app-starter ("agent-ready defaults",
`--capability automation --verify`, desktop profile).

**Play:** PR to his starter adding guiwright as the default GUI-test capability (generated
`tests/smoke.rs` + `--verify` runs `cargo test`). Ambassador ask: keep guiwright the default
in generated projects; co-write "agent-verified Rust app generation."

> Hola Juan José — vi tu estrella en guiwright y tu universal-rust-app-starter con
> `--verify`. Guiwright da tests GUI headless (árbol AccessKit real, auto-wait, trazas) y
> encaja justo como la capa de verificación de tus apps generadas. Estoy publicando 1.0 esta
> semana; te propongo un PR que añade guiwright como capability de test por defecto en el
> perfil desktop. ¿Te interesa?

## 3. syphrpunk (DK) — agent-surface evaluator

**Evidence:** mass-evaluating agent tooling (OmegaOS, MacOS-Agent, nanobot, attyx…).
His star date is buried in bulk activity — treat as given.

**Play (after R3 MCP):** send a 60-second demo of an agent driving a live iced app via
MCP → GWP. Ask what would make it useful in his stack. Ambassador ask: try it in one
harness, report what's missing.

## 4. jmikedupont2 (Mike DuPont) — low-signal, zero-call

**Evidence:** bulk stars; maintains devindex (AI dev-tool index) and ai-ticket.

**Play:** one PR listing guiwright in devindex; show the ai-ticket loop (ticket → agent
fix → guiwright trace as proof). Ambassador ask: a listing + a post if he likes it.
