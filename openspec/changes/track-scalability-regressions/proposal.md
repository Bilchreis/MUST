# Proposal

## Why

The local Linux benchmark builds the harness and library together. Comparing two revisions that way can measure a change in the load generator.

## What Changes

Compare fan-out and stalled activation with a shared harness on a schedule or by manual request.

## Capabilities

### New Capabilities

- `performance-tracking` — Comparable scalability measurements

### Modified Capabilities

None.

## Impact

Extend bench and add an advisory workflow. Keep routine CI free of timing gates. Defer monitor, handle and runtime optimization proposals until measurements justify them.
