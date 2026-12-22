# Tasks

## 1. Implementation

- [x] 1.1 In must-server/tests/runtime.rs block a startup read, activate globally and by module and assert initial errors precede active. Cover initial_read(false) and two connections.
- [x] 1.2 Implement the fallback in Hub::activate. Assert no handler call, cache mutation or report for constants.
- [x] 1.3 Update runtime.rs around lines 322 and 403 and nested.rs around 273 to distinguish initial errors from later updates. Check cached errors retain their class.

## 2. Verification and documentation

- [x] 2.1 Run `cargo test -p must-server --test runtime --test nested --test protocol --test websocket`. Check Linux x86_64 and Windows x86_64 and i686 in CI.
- [x] 2.2 Document activation before the first polling-host push in COMPATIBILITY.md.
