# Spec Delta

## MODIFIED Requirements

### Requirement: Snapshot on connect
After a valid hello the endpoint SHALL send a snapshot with: process id, process name, library version, start time; per node its name, equipment_id, listen address, state (see "Node states"), context ID if any, structure report once running and the current value, timestamp or error of every parameter; the connected SECoP clients; and the buffered log records. Client membership, original connection times and effective subscriptions SHALL reflect the live node even after missed events.

#### Scenario: Snapshot content
- **WHEN** a monitor connects to a process with node `cryo` (module `t1`) and one SECoP client connected
- **THEN** the snapshot contains node `cryo` with its structure report, the current `t1:value`, and one client entry with its peer address and connect time

#### Scenario: Missed disconnect
- **WHEN** a disconnect was dropped before a new monitor connects
- **THEN** the snapshot omits that client and preserves the connection times of remaining clients

### Requirement: Event stream
After the snapshot the endpoint SHALL report node creation, start, stop, failure and removal, client connections, disconnections and activation changes, sent and received messages (direction, node, client, text, time), parameter values or errors per "Parameter update rate", and logs. Reconcile clients after loss without replaying stale state. Represent global exclusions by global deactivation then activation of each remaining module.

#### Scenario: Traffic event
- **WHEN** a SECoP client sends `read t1:value` to node `cryo`
- **THEN** a connected monitor receives a message event for the request and one for the `reply`, both naming node `cryo` and that client

#### Scenario: Client disconnect
- **WHEN** a SECoP client closes its connection
- **THEN** connected monitors receive a client-disconnected event

#### Scenario: Partial deactivation
- **WHEN** a globally activated client deactivates a on a node with a and b
- **THEN** the monitor receives global deactivation then activation of b and sees only b active in a fresh snapshot
