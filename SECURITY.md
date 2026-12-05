# Security Policy

## Reporting a vulnerability

Please **do not** open a public GitHub issue for security problems.
Report privately via GitHub's ["Report a vulnerability"](https://github.com/elcoosp/guiwright/security/advisories/new)
form (Security → Advisories), or email the maintainers. We aim to acknowledge
within a few days and will keep you updated through remediation.

Include: affected version, a description, and reproduction steps.

## Threat model: the remote door

Guiwright's remote mode serves a `FrameworkAdapter` over a socket (Unix domain
socket, TCP, or WebSocket). A driver **injects input into a running app** and can
read the accessibility tree (which may contain user data).

- **Default-bind loopback.** The TCP/WS transports refuse a non-loopback bind
  by default (`GwpError::Protocol` / `CoreError::PublicBind`); exposing the door
  on a public interface requires the explicit `ServerOptions::allow_public_bind`
  opt-in. Do not set it without a front (auth proxy, firewall, or a future
  handshake token) — the door injects input and reads the accessibility tree.
- **Handshake token (roadmap).** A shared-secret handshake is planned for
  shared-host deployments; until then, keep the door on loopback or behind an
  authenticating proxy.
- **No auth by default on UDS.** Unix domain sockets rely on filesystem
  permissions; keep the socket in a 0700 directory.

## Trace redaction

Trace archives (`gwtrace/v1`, §12) capture UI text and frames — potentially user
data. Treat archives as sensitive: do not commit them, and redact or restrict
access when sharing. The `GUIWRIGHT_TRACE_MODE=on-failure` default keeps archives
only for failing runs to limit exposure.

## Supported versions

The latest 1.x release receives security fixes. Older versions do not.