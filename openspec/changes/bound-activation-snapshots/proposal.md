# Proposal

## Why

Hub::activate skips empty cache slots and builds an entire snapshot under the connections mutex. A slow reader can retain many large reports before backpressure starts.

## What Changes

Complete global and module snapshots from cache, represent missing values explicitly and pace initial delivery within the outgoing budget.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `sec-node-protocol` — Activation before initialization.
- `sec-node-runtime` — Incremental activation delivery.

## Impact

must-server runtime, TCP and WebSocket clients, including polling hosts with startup reads disabled.

Independent. Preserve module scope, constant exclusion and existing reply and live overflow rules.
