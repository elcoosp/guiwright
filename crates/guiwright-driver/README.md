# guiwright-driver

The in-app host of Guiwright: the `FrameworkAdapter` trait every framework adapter implements, the `Session` that drives an adapter at frame boundaries (resolve → actionability → act), the action scheduler and tree-service wiring, and the GWP session server behind the remote doors.

Adapter authors implement `FrameworkAdapter` against this crate. Test authors usually meet it indirectly through `guiwright-kit`. The default `mock` feature provides `MockAdapter`, a framework-free fixture adapter handy for testing adapters and drivers themselves.

```bash
cargo add guiwright-driver
```

- Documentation: <https://docs.rs/guiwright-driver>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
