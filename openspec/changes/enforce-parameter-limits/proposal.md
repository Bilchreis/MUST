# Proposal

## Why

A constant target_max can be absent from the cache. A queued write can also outlive the bounds used at receipt. Integer comparisons through f64 lose distinctions above 2⁵³.

## What Changes

Validate change and parameter check at receipt and dispatch. Reject unavailable declared bounds and compare transported integers exactly.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `sec-node-protocol` — Validation of declared bounds.
- `secop-values` — Exact transported integer comparisons.

## Impact

must-types decoding, must-server model and actor, callback and polling hosts. Hosts may see errors until limits arrive.

Independent. Keep report decoding permissive and preserve constant reads.
