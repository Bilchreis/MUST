# Design

## Context

Hub::activate omits empty cache slots. A client can receive active before startup reads or the first application push, despite the initial update guarantee in SECoP messages/update.rst.

## Goals / Non-Goals

Send an initial value or error for every selected nonconstant parameter, including during startup.

Independent protocol fix in must-server. Clients may see additional error_update lines. Keep constant reads and buffering unchanged.

## Decisions

In runtime/mod.rs use the existing ordered cache traversal. Keep cached value timestamps and errors. Only an absent entry needs a transient ReadFailed report with the current time, consistent with an empty cached read.

Do not write the synthetic error into the cache or publish it to other clients. Waiting for hardware would stall hosts that only push values.

## Risks / Trade-offs

Existing tests expecting active first must consume the initial errors and still verify later real publications.
