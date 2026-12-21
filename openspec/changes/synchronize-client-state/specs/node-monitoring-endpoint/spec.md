# Spec Delta

## ADDED Requirements

### Requirement: Effective client subscriptions

The endpoint SHALL report effective subscriptions including exclusions and resets. After event loss a fresh snapshot SHALL agree with live connections without requiring another subscription change.

#### Scenario: Partial deactivation

- **WHEN** a client activates all of a and b then deactivates a
- **THEN** the monitor shows only b active and shows neither after identification

#### Scenario: Lost disconnect

- **WHEN** a disconnect event is missed during lag and the monitor reconnects
- **THEN** the disconnected client is absent from its snapshot
