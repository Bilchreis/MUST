# Spec Delta

## Purpose

The release job depends on version and distribution checks alone. Cargo can update the lockfile and interop startup depends on a fixed sleep. CI and release workflows, xtask child builds and Python interop environment.

## ADDED Requirements

### Requirement: Repeatable build and interoperability checks

CI and release builds SHALL use the checked-in Cargo lockfile without changes. Interop SHALL install pinned dependencies and wait for node identification within a finite deadline.

#### Scenario: Stale lockfile

- **WHEN** a build requires changing Cargo.lock
- **THEN** the job fails without rewriting the lockfile

#### Scenario: Delayed startup

- **WHEN** the example node becomes ready after one second but before the deadline
- **THEN** interop proceeds after identification and an early exit instead fails with node diagnostics
