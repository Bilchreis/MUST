# Proposal

## Why

Hub::activate omits empty cache slots. A client can receive active before startup reads or the first application push, despite the initial update guarantee in SECoP messages/update.rst.

## What Changes

Send an initial value or error for every selected nonconstant parameter, including during startup.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `sec-node-protocol` — Activation

## Impact

Independent protocol fix in must-server. Clients may see additional error_update lines. Keep constant reads and buffering unchanged.
