# Tasks

## 1. Implementation

- [x] 1.1 Record connection time in runtime/mod.rs and test projections for all, exclusions, reactivation and no subscriptions.
- [x] 1.2 Implement reconciliation in monitor/mod.rs and follow.rs. Force lag, a lost disconnect and a delayed old event in the unit tests of follow.rs, where the follower can be held back, and compare with the live state. Compare a fresh snapshot with the events in tests/monitor.rs.
- [x] 1.3 Update must-tui/src/app.rs and connection handling. Simulate sustained lag with controlled time, retained subscriptions and repeated log history.

## 2. Verification and documentation

- [x] 2.1 Run `cargo test -p must-server --test monitor` and `cargo test -p must-tui`. Exercise Unix sockets and both Windows named-pipe targets.
- [x] 2.2 Document the event sequence, reconnect behavior and snapshot semantics in docs/monitoring-protocol.md.
