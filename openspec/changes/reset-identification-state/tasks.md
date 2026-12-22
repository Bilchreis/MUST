# Tasks

## 1. Implementation

- [x] 1.1 Add two-client global and module cases to tests/remote_logging.rs and tests/protocol.rs under must-server.
- [x] 1.2 Update Hub::identify in runtime/mod.rs and share the logging transition accounting with set_logging and disconnect.
- [x] 1.3 In tests/monitor.rs verify the reset event and snapshot for a still connected client without requiring a reconnect.

## 2. Verification and documentation

- [ ] 2.1 Run `cargo test -p must-server --test remote_logging --test protocol --test monitor`. Check Linux x86_64 and Windows x86_64 and i686 in CI.
- [x] 2.2 Document reset behavior in docs/monitoring-protocol.md.
