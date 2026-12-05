//! `Guiwright.toml` — screenshot tolerance config (§10: "config in
//! `Guiwright.toml` with per-OS `[macos]`/`[windows]`/`[linux]` overrides;
//! we inherit kittest.toml's shape *and* its parser, avoiding the
//! documented `acos]` README bug").
//!
//! Shape (kittest.toml-compatible, namespaced under `[screenshots]`):
//!
//! ```toml
//! [screenshots]
//! threshold = 0.6          # weighted squared YIQ distance (§10)
//! max_failed_pixels = 0    # absolute pixel count
//!
//! [screenshots.linux]
//! threshold = 0.6
//! max_failed_pixels = 2
//! ```

use std::path::Path;

use serde::Deserialize;

use crate::ShotError;
use crate::diff::DEFAULT_THRESHOLD;

/// Top-level `Guiwright.toml` (the screenshot section is the original M1
/// surface; the timeouts/trace/baseline/runner sections are the P1.6 growth
/// into the project config a suite expects — unknown keys are ignored so app
/// configs stay forward-compatible).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct GuiwrightConfig {
    pub screenshots: ScreenshotsConfig,
    /// `[timeouts]` — the action/assert defaults (P1.6). Previously the 5 s
    /// `DEFAULT_TIMEOUT` was unreachable except per-call `with_timeout`; now
    /// the project config sets it.
    pub timeouts: TimeoutsConfig,
    /// `[trace]` — trace recording mode (P1.6).
    pub trace: TraceConfig,
    /// `baseline_dir` — where screenshot baselines live (P1.6). `None` falls
    /// back to the per-test context default.
    pub baseline_dir: Option<String>,
    /// `[runner]` — runner defaults (workers/retries/shard) for the CLI (P1.6).
    pub runner: RunnerConfig,
}

/// Default action/assert timeout in milliseconds (Playwright's 5 s).
pub const DEFAULT_TIMEOUT_MS: u64 = 5_000;

/// `[timeouts]` (P1.6): action and assertion defaults, in milliseconds.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct TimeoutsConfig {
    pub action: Option<u64>,
    pub assert: Option<u64>,
}

impl TimeoutsConfig {
    /// The action timeout (default 5 s), env-overridable per call via
    /// [`GuiwrightConfig::with_env`].
    pub fn action(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.action.unwrap_or(DEFAULT_TIMEOUT_MS))
    }

    /// The assertion timeout (default 5 s).
    pub fn assert(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.assert.unwrap_or(DEFAULT_TIMEOUT_MS))
    }
}

/// `[trace]` (P1.6): when to record a `gwtrace/v1` archive.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TraceConfig {
    pub mode: TraceMode,
}

impl Default for TraceConfig {
    fn default() -> Self {
        Self {
            mode: TraceMode::Off,
        }
    }
}

/// Trace recording mode (P1.6). `OnFailure` records and keeps the archive
/// only when the test fails (the §12 "open on failure" default); `On` keeps
/// every archive; `Off` records nothing.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum TraceMode {
    #[default]
    Off,
    On,
    OnFailure,
}

/// `[runner]` (P1.6): CLI runner defaults. `None` fields fall back to the
/// runner's own built-in defaults.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RunnerConfig {
    pub workers: Option<usize>,
    pub retries: Option<u32>,
    pub shard: Option<String>,
}

impl GuiwrightConfig {
    /// Apply environment overrides (P1.6): `GUIWRIGHT_TIMEOUT_ACTION` /
    /// `GUIWRIGHT_TIMEOUT_ASSERT` (ms), `GUIWRIGHT_TRACE_MODE`
    /// (off|on|on-failure), `GUIWRIGHT_BASELINE_DIR`. Invalid values are
    /// ignored (the config value stands) — a bad env var never panics a run.
    pub fn with_env(mut self) -> Self {
        if let Ok(ms) = std::env::var("GUIWRIGHT_TIMEOUT_ACTION") {
            if let Ok(ms) = ms.parse::<u64>() {
                self.timeouts.action = Some(ms);
            }
        }
        if let Ok(ms) = std::env::var("GUIWRIGHT_TIMEOUT_ASSERT") {
            if let Ok(ms) = ms.parse::<u64>() {
                self.timeouts.assert = Some(ms);
            }
        }
        if let Ok(mode) = std::env::var("GUIWRIGHT_TRACE_MODE") {
            self.trace.mode = match mode.as_str() {
                "on" => TraceMode::On,
                "on-failure" => TraceMode::OnFailure,
                _ => TraceMode::Off,
            };
        }
        if let Ok(dir) = std::env::var("GUIWRIGHT_BASELINE_DIR") {
            if !dir.is_empty() {
                self.baseline_dir = Some(dir);
            }
        }
        self
    }
}

/// Tolerances with per-OS overrides (kittest.toml shape, §10).
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct ScreenshotsConfig {
    pub threshold: f32,
    pub max_failed_pixels: usize,
    pub linux: Option<OsTolerance>,
    pub macos: Option<OsTolerance>,
    pub windows: Option<OsTolerance>,
}

impl Default for ScreenshotsConfig {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_THRESHOLD,
            max_failed_pixels: 0,
            linux: None,
            macos: None,
            windows: None,
        }
    }
}

/// Per-OS tolerance override (missing fields fall back to the top level).
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct OsTolerance {
    pub threshold: Option<f32>,
    pub max_failed_pixels: Option<usize>,
}

/// The effective tolerances for the host OS (§10 "per-OS overrides").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectiveTolerance {
    pub threshold: f32,
    pub max_failed_pixels: usize,
}

impl ScreenshotsConfig {
    /// Resolve for the running OS (`std::env::consts::OS`: "linux",
    /// "macos", "windows"); unknown OSes get the top-level values.
    pub fn effective(&self) -> EffectiveTolerance {
        self.effective_for(std::env::consts::OS)
    }

    /// Resolve for an explicit OS token (testable without host coupling).
    pub fn effective_for(&self, os: &str) -> EffectiveTolerance {
        let over = match os {
            "linux" => &self.linux,
            "macos" => &self.macos,
            "windows" => &self.windows,
            _ => &None,
        };
        EffectiveTolerance {
            threshold: over.and_then(|o| o.threshold).unwrap_or(self.threshold),
            max_failed_pixels: over
                .and_then(|o| o.max_failed_pixels)
                .unwrap_or(self.max_failed_pixels),
        }
    }
}

/// Parse `Guiwright.toml` bytes.
pub fn parse_config(bytes: &str) -> Result<GuiwrightConfig, ShotError> {
    toml::from_str(bytes).map_err(|e| ShotError::Config(e.to_string()))
}

/// Load `Guiwright.toml` from a directory (missing file = defaults — a
/// project without visual tolerances gets the kittest defaults, §10).
pub fn load_from_dir(dir: &Path) -> Result<GuiwrightConfig, ShotError> {
    let config = match std::fs::read_to_string(dir.join("Guiwright.toml")) {
        Ok(text) => parse_config(&text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => GuiwrightConfig::default(),
        Err(e) => return Err(ShotError::Io(e)),
    };
    Ok(config.with_env())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_config_defaults() {
        let cfg = parse_config("").expect("empty table");
        let eff = cfg.screenshots.effective_for("linux");
        // The default is a written constant — the pin is the exact value.
        assert_eq!(eff.threshold.to_bits(), DEFAULT_THRESHOLD.to_bits());
        assert_eq!(eff.max_failed_pixels, 0);
    }

    #[test]
    fn per_os_overrides_win() {
        let cfg = parse_config(
            r"
            [screenshots]
            threshold = 0.6
            max_failed_pixels = 0

            [screenshots.macos]
            threshold = 1.5
            max_failed_pixels = 8
            ",
        )
        .expect("parse");
        let mac = cfg.screenshots.effective_for("macos");
        assert_eq!((mac.threshold, mac.max_failed_pixels), (1.5, 8));
        let lin = cfg.screenshots.effective_for("linux");
        assert_eq!((lin.threshold, lin.max_failed_pixels), (0.6, 0));
        let win = cfg.screenshots.effective_for("windows");
        assert_eq!((win.threshold, win.max_failed_pixels), (0.6, 0));
    }

    #[test]
    fn override_fields_fall_back_independently() {
        let cfg = parse_config(
            r"
            [screenshots]
            threshold = 0.6

            [screenshots.windows]
            max_failed_pixels = 4
            ",
        )
        .expect("parse");
        let win = cfg.screenshots.effective_for("windows");
        assert_eq!((win.threshold, win.max_failed_pixels), (0.6, 4));
    }

    #[test]
    fn unknown_keys_and_sections_are_forward_compatible() {
        let cfg = parse_config(
            r#"
            [app]
            name = "demo"

            [screenshots]
            threshold = 0.6
            future_setting = "ignored"
            "#,
        )
        .expect("unknown keys must not break parsing");
        assert_eq!(
            cfg.screenshots.effective_for("linux").threshold.to_bits(),
            0.6f32.to_bits()
        );
    }

    #[test]
    fn malformed_config_is_a_soft_error() {
        let err = parse_config("[screenshots\nthreshold = ").expect_err("toml error");
        assert!(err.to_string().contains("config"), "{err}");
    }

    #[test]
    fn timeouts_default_to_five_seconds() {
        let cfg = parse_config("").expect("empty");
        assert_eq!(cfg.timeouts.action(), std::time::Duration::from_secs(5));
        assert_eq!(cfg.timeouts.assert(), std::time::Duration::from_secs(5));
    }

    #[test]
    fn timeouts_parse_from_the_config() {
        let cfg = parse_config(
            r"
            [timeouts]
            action = 2000
            assert = 8000
            ",
        )
        .expect("parse");
        assert_eq!(cfg.timeouts.action().as_millis(), 2000);
        assert_eq!(cfg.timeouts.assert().as_millis(), 8000);
    }

    #[test]
    fn trace_and_runner_sections_parse() {
        let cfg = parse_config(
            r#"
            baseline_dir = "tests/screenshots"

            [trace]
            mode = "on-failure"

            [runner]
            workers = 4
            retries = 2
            shard = "1/3"
            "#,
        )
        .expect("parse");
        assert_eq!(cfg.trace.mode, TraceMode::OnFailure);
        assert_eq!(cfg.baseline_dir.as_deref(), Some("tests/screenshots"));
        assert_eq!(cfg.runner.workers, Some(4));
        assert_eq!(cfg.runner.retries, Some(2));
        assert_eq!(cfg.runner.shard.as_deref(), Some("1/3"));
    }
}
