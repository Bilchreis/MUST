# Tasks

## 1. Preparation and implementation

- [ ] 1.1 Add deterministic workload definitions, correctness checks, warmup and machine-readable samples to bench.
- [ ] 1.2 Implement paired comparison and fixture tests for regressions, missing samples and incompatible environments.

## 2. Integration and verification

- [ ] 2.1 Schedule bounded runs with manual revision selection, cleanup and artifact upload even on failure. Smoke-test Windows x64 and i686.
- [ ] 2.2 Publish a first baseline and document local reproduction, variance thresholds and interpretation.
- [ ] 2.3 Verify the affected checks on Linux x86_64, Windows x86_64 and Windows i686, recording any platform-specific limitations.
