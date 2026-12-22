# Tasks

## 1. Implementation

- [x] 1.1 Add adjacent integer tests in must-types/src/value/tests.rs at ±2⁵³ and both i64 endpoints, including scaled transport, tuples and permissive reports.
- [x] 1.2 Update value/decode.rs and the model resolver. Verify a downstream DynLimits struct literal still compiles and run `cargo test -p must-types`.
- [x] 1.3 Share validation in runtime/connection.rs and actor.rs. Use a blocked serial actor in protocol.rs and check.rs to prove rejected requests never reach handlers.

## 2. Verification and documentation

- [ ] 2.1 Exercise callback and polling hosts with polling disabled, delayed or errored bounds, recovery and overlapping changes. Run `cargo test -p must-server --test protocol --test check` and `cargo test -p must-ffi`. Check Linux x86_64 and Windows x86_64 and i686 in CI.
- [x] 2.2 Explain host responsibility, current fallback and constant bounds in COMPATIBILITY.md.
