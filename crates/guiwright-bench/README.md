# guiwright-bench

Criterion benchmark suites and the CI perf-budget guards for Guiwright (architecture §15.7): measured workloads over tree resolution, actionability, diffing and friends, with a `check_budgets` binary that fails the build on p95 regressions against `bench/budgets.toml`.

This crate is mostly infrastructure for the Guiwright CI pipeline rather than an end-user dependency — you would only pull it in to run or extend the suites yourself (the `iced` feature enables the iced-adapter benches).

```bash
cargo bench -p guiwright-bench
cargo run --release -p guiwright-bench --bin check_budgets
```

- Documentation: <https://docs.rs/guiwright-bench>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
