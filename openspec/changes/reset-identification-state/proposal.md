# Proposal

## Why

Identification currently clears activation alone. SECoP messages/identification.rst calls for a fresh connection state.

## What Changes

Clear remote logging and subscriptions on *IDN? and notify monitoring when an active client resets.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `sec-node-protocol` — Identification
- `sec-node-remote-logging` — Logging request

## Impact

Independent change to the server Hub. Preserve the identification format, connection identity and previously queued output. Monitor lag recovery is separate.
