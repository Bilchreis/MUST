# Proposal

## Why

The release job depends on version and distribution checks alone. Cargo can update the lockfile and interop startup depends on a fixed sleep.

## What Changes

Require successful tests of the tagged commit before drafting a release. Lock dependencies and probe readiness.

## Capabilities

### New Capabilities

- `release-verification` — Verification of tagged sources.
- `ci-reproducibility` — Repeatable build and interoperability checks.

### Modified Capabilities

None.

## Impact

CI and release workflows, xtask child builds and Python interop environment.

Independent. Retain manual publication, advisory scheduling and informational coverage.
