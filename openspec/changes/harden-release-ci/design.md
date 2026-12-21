# Design

## Context

The release job depends on version and distribution checks alone. Cargo can update the lockfile and interop startup depends on a fixed sleep.

CI and release workflows, xtask child builds and Python interop environment.

## Goals / Non-Goals

Require successful tests of the tagged commit before drafting a release. Lock dependencies and probe readiness.

Independent. Retain manual publication, advisory scheduling and informational coverage.

## Decisions

Extract reusable checks called by CI and the tag workflow against the exact event commit. Require lint, docs, workspace tests, interop and distribution checks before the draft job. Keep write permission confined to that job.

Use cargo --locked on outer and nested builds, pin the resolved Python dependency set for both install phases and poll the expected node identity with a deadline and process liveness check.

## Risks / Trade-offs

Tag runs may repeat CI work. This avoids trusting unrelated branch results. Preserve diagnostics on startup failure and cancel superseded PR runs only.
