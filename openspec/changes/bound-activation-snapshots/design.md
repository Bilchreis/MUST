# Design

## Context

Hub::activate skips empty cache slots and builds an entire snapshot under the connections mutex. A slow reader can retain many large reports before backpressure starts.

must-server runtime, TCP and WebSocket clients, including polling hosts with startup reads disabled.

## Goals / Non-Goals

Complete global and module snapshots from cache, represent missing values explicitly and pace initial delivery within the outgoing budget.

Independent. Preserve module scope, constant exclusion and existing reply and live overflow rules.

## Decisions

Capture an ordered list of shared cache entries and register the subscription in one critical section. Enqueue a snapshot cursor before subsequent live events. Let the writer advance it outside the lock and serialize one record at a time.

Account for pending activation until the writer finishes so pipelined requests cannot accumulate cursors. Keep live updates separately budgeted in FIFO order. Release references on disconnect or shutdown.

## Risks / Trade-offs

Shared references can pin an older cache generation. Measure retained bytes separately from encoded queue bytes. Never await capacity under the hub lock.
