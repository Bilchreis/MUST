# Design

## Context

The endpoint and TUI each replay activation events. Neither can subtract one module from active_all and a dropped disconnect can persist indefinitely.

## Goals / Non-Goals

Report effective module subscriptions and recover client state after lag with the existing monitoring protocol.

Build on reset-identification-state for reset tests. No dependence on activation streaming. No mandatory wire format upgrade.

## Decisions

Store connected_at once during Hub registration. Copy client identity, peer, time and effective subscriptions under the Hub lock. Use all only for global without exclusions. Otherwise enumerate selected modules in model order.

In monitor/follow.rs treat lifecycle events as invalidations. Use a single reconciliation path for snapshot registration, transitions and upstream Lagged. Under the monitor state lock compare a fresh Hub projection to the last projection, discard obsolete transitions and emit differences. Ensure Hub code never acquires the monitor lock while holding its own. Never await I/O under either lock.

For global minus a module, send global deactivation then module activations for the remaining set. On upstream loss reconcile connects and disconnects too. For downstream loss, the TUI refreshes from a new hello snapshot, discards events from old sessions and reapplies traffic and update preferences. Replace overlapping buffered logs rather than appending the same history twice.

## Risks / Trade-offs

Repeated loss can cause reconnect loops. Permit one recovery per endpoint at a time with exponential backoff from one to sixty seconds and reset after a stable minute. Keep the lag indication visible.
