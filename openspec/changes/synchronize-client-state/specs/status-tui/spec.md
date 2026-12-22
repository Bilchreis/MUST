# Spec Delta

## MODIFIED Requirements

### Requirement: Lag and connection problems are visible
The TUI SHALL indicate when an endpoint reported dropped events (`lagged`), could not be connected, or rejected the protocol version. The TUI SHALL recover client state after lost events, preserve traffic and update preferences and avoid duplicating snapshot logs. Repeated recovery attempts SHALL be rate limited.

#### Scenario: Incompatible endpoint
- **WHEN** an endpoint answers with an unsupported protocol version
- **THEN** its process is listed with a version error instead of nodes

#### Scenario: Repeated lag
- **WHEN** an endpoint reports losses during recovery
- **THEN** only one refresh runs at a time and the next successful snapshot replaces stale clients without duplicating buffered logs
