# Tasks

## 1. Preparation and implementation

- [ ] 1.1 Factor shared checks and verify the tag SHA and all three distribution targets feed the draft gate.
- [ ] 1.2 Enforce locked builds including xtask subprocesses and test a stale lockfile on a disposable copy.

## 2. Integration and verification

- [ ] 2.1 Pin Python dependencies, replace sleep with bounded identification checks and preserve node logs on failure.
- [ ] 2.2 Validate workflow syntax and simulate failing, skipped and successful prerequisites without publishing. Document dependency refresh and coverage review.
- [ ] 2.3 Verify the affected checks on Linux x86_64, Windows x86_64 and Windows i686, recording any platform-specific limitations.
