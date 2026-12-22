# Proposal

## Why

The cache omits constants, queued work can outlive a limit update and f64 comparisons collapse adjacent large integers.

## What Changes

Enforce known limits on change and parameter check, including at handler dispatch. Compare transported integers exactly.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `sec-node-protocol` — Change, Check
- `secop-values` — Numeric values, Dynamic limits

## Impact

Preserve unseeded polling hosts, the public Rust DynLimits fields and the C ABI. A stricter policy for unavailable bounds requires a separate compatibility decision.
