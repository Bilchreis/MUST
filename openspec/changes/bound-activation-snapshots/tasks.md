# Tasks

## 1. Implementation

- [x] 1.1 Capture baseline results with the shared bench/run.sh harness. Add stalled and oversized cases in must-server/tests/slow_clients.rs.
- [x] 1.2 Implement ordered capture in runtime/mod.rs and cursor consumption in runtime/connection.rs. Cover disconnect, shutdown, repeated requests and live overflow.
- [x] 1.3 Assert one MessageSent per transmitted line, byte totals, publication order and independent client progress on TCP and WebSockets.

## 2. Verification and documentation

- [x] 2.1 Run `cargo test -p must-server --test slow_clients --test websocket --test events --test log_files`. Check Linux x86_64 and Windows x86_64 and i686 in CI.
- [x] 2.2 Compare paired trials and document encoded versus retained memory under NodeBuilder::max_outgoing_bytes.
