# Design

## Context

The request loop applies backpressure between requests. A single activation can enqueue a whole encoded snapshot while holding the connections lock. The current reply contract permits this overshoot.

## Goals / Non-Goals

Limit encoded activation output and move formatting outside the global lock while preserving every report and live update.

Follow complete-activation-reports and track-scalability-regressions. Measure stalled activation before changing the writer. Keep ordinary replies and unsolicited overflow policy unchanged.

## Decisions

Capture ordered shared cache references and empty slots while registering the subscription under the same lock. Insert a single cursor into the outgoing FIFO before releasing it. Let the writer format one report at a time outside the lock and finish with active. Queue live events after the cursor under their existing budget.

Block further request admission on this connection until cursor completion. Account each transmitted line including active through the normal MessageSent and counter path. Release the cursor and wake waiters on failure, shutdown or cancellation. Never await capacity under the lock.

## Risks / Trade-offs

The encoded bound excludes shared cache references. A stalled client can pin an entire older generation. Measure retained bytes and process RSS independently and revisit the design if the benchmark shows no benefit.
