# guiwright-proto

Guiwright Protocol (GWP): the versioned wire protocol between an app under test and its test driver — postcard codec, length-prefixed framing, the blob side-channel, and the Unix-socket / TCP / WebSocket transports, all with identical semantics.

This is the entry point if you are building a client in another language or embedding the remote door yourself. The TypeScript client (`@guiwright/gwp` on npm) speaks the same schema; the schema is append-only so old clients keep decoding.

```bash
cargo add guiwright-proto
```

- Documentation: <https://docs.rs/guiwright-proto>
- Repository: <https://github.com/elcoosp/guiwright>

Licensed MIT OR Apache-2.0. MSRV 1.100.
