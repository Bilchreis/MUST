# Proposal

## Why

The endpoint and TUI each replay activation events. Neither can subtract one module from active_all and a dropped disconnect can persist indefinitely.

## What Changes

Report effective module subscriptions and recover client state after lag with the existing monitoring protocol.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `node-monitoring-endpoint` — Snapshot on connect, Event stream
- `status-tui` — Lag and connection problems are visible

## Impact

Build on reset-identification-state for reset tests. No dependence on activation streaming. No mandatory wire format upgrade.
