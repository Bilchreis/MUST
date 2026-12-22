# Design

## Context

Tag pushes start CI and release independently. A draft can be created before tests on that commit finish. A stale manifest can also cause Cargo to change the dependency graph.

## Goals / Non-Goals

Gate draft creation on checks for the tagged commit, enforce locked builds and make interop startup failures diagnosable.

GitHub Actions, Cargo aliases, xtask and release documentation. Preserve manual publication, advisory scheduling and nonblocking coverage reports.

## Decisions

Run shared checks via workflow_call from PR and main CI and the release workflow. Restrict ordinary push CI to main and cancel superseded PR runs only. Set RUSTFLAGS=-D warnings and MUST_TUI=0 inside called jobs. Check out the triggering SHA throughout.

Require successful version, lint, docs, workspace, interop and three platform distribution checks. Keep release distribution builds uncached, including any shared build job. Package the exact tested outputs. Restrict write permission to draft creation and require a version tag push. A manual rehearsal evaluates the same gate with draft creation disabled.

Use --locked in CI, Pages, release, the outer xtask alias and nested build/test commands. Preserve intentional cargo update in xtask/src/release.rs. Pin both Python installation phases. Replace sleep with a bounded identity check and process diagnostics, accounting for the existing ten-second Frappy retry.

## Risks / Trade-offs

Main-only push CI removes standalone feature branch runs until a PR opens. Keep manual verification available. Refresh Python constraints together with upstream pins.
