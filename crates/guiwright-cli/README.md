# guiwright-cli

The `guiwright` binary: attach to a live app session with `repl`, run `gwtest/v1` specs in CI with `test` (workers, retries, sharding, JUnit/HTML reports), record kit code with `codegen`, render traces with `show-trace` / `live-html`, bless screenshot baselines, fuzz action sequences from the live tree with `fuzz`, and provision CI hosts with `install-deps`.

Install the binary:

```bash
cargo install guiwright-cli
```

```bash
GUIWRIGHT_DRIVER=uds:///tmp/app.gwp ./my-app &
guiwright repl --uds /tmp/app.gwp
guiwright test --uds /tmp/app.gwp --report junit --report html
```

The same crate is also a library if you embed the runner/REPL in your own tooling.

- Documentation: <https://docs.rs/guiwright-cli>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
