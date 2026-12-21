# Proposal

## Why

Large monitor updates are parsed and cloned before coalescing. Variant exports hold a process-wide mutex and update publication scans every connection. Their relative costs are unknown.

## What Changes

Optimize only paths demonstrated by paired measurements. Preserve protocol ordering, monitor modes and C handle lifetimes.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `performance-tracking` — Evidence for runtime optimizations.

## Impact

Potential changes to must-server monitoring and publication or must-ffi variant handles. No C ABI change.

Requires track-scalability-regressions. Rebase measurements on the current runtime after any overlapping changes. Exclude speculative rewrites.
