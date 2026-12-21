# Spec Delta

## ADDED Requirements

### Requirement: Incremental activation delivery

The runtime SHALL bound encoded initial output by the configured outgoing budget plus at most one record in flight. It SHALL prevent overlapping queued snapshots per connection and preserve live publications in order.

#### Scenario: Large snapshot

- **WHEN** a reading client activates a snapshot larger than its budget
- **THEN** the entire snapshot and active arrive without disconnect due to snapshot size

#### Scenario: Concurrent publication

- **WHEN** a parameter changes after capture during a stalled activation within the live update budget
- **THEN** another client can read it immediately and the activating client receives the new value after active
