# Tasks

## 1. Preparation and implementation

- [ ] 1.1 Attach PR 5 samples and profiles, select one demonstrated bottleneck and record acceptance thresholds before editing.
- [ ] 1.2 Add targeted ordering, coalescing or concurrent handle lifetime tests for the selected path. Keep stale handles invalid.

## 2. Integration and verification

- [ ] 2.1 Implement the smallest measured improvement and rerun matched workloads including unaffected controls and memory.
- [ ] 2.2 Record raw evidence, check ABI exports and document the result or close the change without runtime edits if unsupported.
- [ ] 2.3 Verify the affected checks on Linux x86_64, Windows x86_64 and Windows i686, recording any platform-specific limitations.
