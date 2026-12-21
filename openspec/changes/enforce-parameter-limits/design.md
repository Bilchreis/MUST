# Design

## Context

A constant target_max can be absent from the cache. A queued write can also outlive the bounds used at receipt. Integer comparisons through f64 lose distinctions above 2⁵³.

must-types decoding, must-server model and actor, callback and polling hosts. Hosts may see errors until limits arrive.

## Goals / Non-Goals

Validate change and parameter check at receipt and dispatch. Reject unavailable declared bounds and compare transported integers exactly.

Independent. Keep report decoding permissive and preserve constant reads.

## Decisions

Resolve constants from ParameterModel and all remaining bounds under one cache read guard. Share validation between request_value and the actor before handler entry. Drop guards before awaiting hardware. A later concurrent hardware change remains the handler’s responsibility.

Keep int and scaled bounds typed as i64 through DynLimits, including tuple endpoints. Preserve floating-point semantics for doubles. Check public Rust callers for migration needs.

## Risks / Trade-offs

A missing bound blocks a previously accepted write. Name the missing accessible in the error and document how polling hosts seed it.
