# Proposal

## Why

The request loop applies backpressure between requests. A single activation can enqueue a whole encoded snapshot while holding the connections lock. The current reply contract permits this overshoot.

## What Changes

Limit encoded activation output and move formatting outside the global lock while preserving every report and live update.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `sec-node-runtime` — Slow clients

## Impact

Follow complete-activation-reports and track-scalability-regressions. Measure stalled activation before changing the writer. Keep ordinary replies and unsolicited overflow policy unchanged.
