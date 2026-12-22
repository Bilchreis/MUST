# Design

## Context

Identification currently clears activation alone. SECoP messages/identification.rst calls for a fresh connection state.

## Goals / Non-Goals

Clear remote logging and subscriptions on *IDN? and notify monitoring when an active client resets.

Independent change to the server Hub. Preserve the identification format, connection identity and previously queued output. Monitor lag recovery is separate.

## Decisions

Under the connection lock, clear global, excluded and individually selected modules and replace logging with its default. Decrement the logging count only when transitioning from enabled. Queue identification after the reset.

Reuse ClientDeactivated with no module for an activation reset. Emit after releasing the lock and before processing another request on this connection. Do not send an unsolicited inactive reply.

## Risks / Trade-offs

Double decrement can suppress logging for peers. Exercise repeated identification while a second client remains subscribed.
