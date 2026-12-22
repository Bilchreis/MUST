# Spec Delta

## Purpose

Ensure each draft release contains tested distributions built from the same verified tag revision.

## ADDED Requirements

### Requirement: Verification of tagged sources

The release workflow SHALL create a draft only after version, lint, documentation, workspace, interoperability and distribution checks succeed for the same tagged commit on their configured platforms.

#### Scenario: Wrong revision

- **WHEN** a branch succeeds but the tagged commit fails the Windows i686 test
- **THEN** no draft is created

#### Scenario: Verified tag

- **WHEN** all required checks pass for the tag
- **THEN** the three checked distributions are attached to a draft awaiting manual publication

#### Scenario: Rehearsal or skipped prerequisite
- **WHEN** a manual rehearsal succeeds or a required tag check is skipped
- **THEN** no draft is created and the summary identifies the gate outcome
