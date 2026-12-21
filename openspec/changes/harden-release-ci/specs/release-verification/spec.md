# Spec Delta

## Purpose

The release job depends on version and distribution checks alone. Cargo can update the lockfile and interop startup depends on a fixed sleep. CI and release workflows, xtask child builds and Python interop environment.

## ADDED Requirements

### Requirement: Verification of tagged sources

The release workflow SHALL create a draft only after version, lint, documentation, workspace, interoperability and distribution checks succeed for the same tagged commit on their configured platforms.

#### Scenario: Wrong revision

- **WHEN** a branch succeeds but the tagged commit fails the Windows i686 test
- **THEN** no draft is created

#### Scenario: Verified tag

- **WHEN** all required checks pass for the tag
- **THEN** the three checked distributions are attached to a draft awaiting manual publication
