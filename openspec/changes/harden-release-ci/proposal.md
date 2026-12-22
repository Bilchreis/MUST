# Proposal

## Why

Tag pushes start CI and release independently. A draft can be created before tests on that commit finish. A stale manifest can also cause Cargo to change the dependency graph.

## What Changes

Gate draft creation on checks for the tagged commit, enforce locked builds and make interop startup failures diagnosable.

## Capabilities

### New Capabilities

- `ci-reproducibility` — Repeatable build and interoperability checks
- `release-verification` — Verification of tagged sources

### Modified Capabilities

None.

## Impact

GitHub Actions, Cargo aliases, xtask and release documentation. Preserve manual publication, advisory scheduling and nonblocking coverage reports.
