# Tasks

## 1. Implementation

- [x] 1.1 Separate library selection from harness compilation in bench/run.sh. Verify both processes load their named library with identical harness hashes.
- [x] 1.2 Add bounded fan-out and stalled-reader cases in bench/loadgen and bench_host.c. Validate message counts and timed cleanup on failure.
- [x] 1.3 Implement paired reports and fixture tests for noise, regression, missing baseline and incompatible samples. Add weekly and manual workflows with artifact upload on failure.

## 2. Verification and documentation

- [ ] 2.1 Run `cargo test --manifest-path bench/loadgen/Cargo.toml`, both Windows smoke jobs and a Linux same-revision control followed by a release comparison.
- [ ] 2.2 Document reproduction commands, retention, workload constants and initial results in bench/README.md.
