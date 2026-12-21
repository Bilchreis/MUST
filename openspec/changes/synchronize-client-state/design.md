# Design

## Context

Identification leaves logging enabled. The monitor reconstructs subscriptions from events and loses module exclusions or missed transitions.

Hub, monitoring endpoint, must-monitor and TUI. Keep existing clients compatible.

## Goals / Non-Goals

Reset subscriptions and remote logging together. Make live monitor state and fresh snapshots agree after resets, partial deactivation and event loss.

Follow bound-activation-snapshots. Preserve previously queued output and the identification reply format.

## Decisions

Use one Hub transition for activation, deactivation and identification. Update the logging count once and emit reset notifications in order. Never hold the Hub lock while calling monitor code.

Project all minus exclusions as the explicit remaining module list with active_all false. Use authoritative client snapshots on reconnect and resync after lag. Serialize snapshot capture and event sequencing so old deltas cannot undo recovery.

## Risks / Trade-offs

Enumeration grows with module count. Prefer existing wire fields and a fresh snapshot through reconnect over a mandatory protocol upgrade.
