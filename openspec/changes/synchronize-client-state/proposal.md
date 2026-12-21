# Proposal

## Why

Identification leaves logging enabled. The monitor reconstructs subscriptions from events and loses module exclusions or missed transitions.

## What Changes

Reset subscriptions and remote logging together. Make live monitor state and fresh snapshots agree after resets, partial deactivation and event loss.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `sec-node-protocol` — Identification clears remote logging.
- `node-monitoring-endpoint` — Effective client subscriptions.

## Impact

Hub, monitoring endpoint, must-monitor and TUI. Keep existing clients compatible.

Follow bound-activation-snapshots. Preserve previously queued output and the identification reply format.
