# Design

## Context

Large monitor updates are parsed and cloned before coalescing. Variant exports hold a process-wide mutex and update publication scans every connection. Their relative costs are unknown.

Potential changes to must-server monitoring and publication or must-ffi variant handles. No C ABI change.

## Goals / Non-Goals

Optimize only paths demonstrated by paired measurements. Preserve protocol ordering, monitor modes and C handle lifetimes.

Requires track-scalability-regressions. Rebase measurements on the current runtime after any overlapping changes. Exclude speculative rewrites.

## Decisions

Choose the largest repeatable cost above the measured noise floor. For monitor load, retain shared encoded reports until flush. For sparse subscriptions, index recipients under the same ordering lock. For variant contention, acquire a stable per-handle reference before releasing the table mutex.

Implement one measured change at a time. Compare identical workloads and controls against the immediate parent, including low-load latency and memory. Record rejected alternatives. If no gain reproduces, publish the evidence and omit the code change.

## Risks / Trade-offs

Delayed decoding can reorder errors, indexes can drift and handle destruction can race access. Require targeted stress tests and revert any candidate that fails correctness or control checks.
