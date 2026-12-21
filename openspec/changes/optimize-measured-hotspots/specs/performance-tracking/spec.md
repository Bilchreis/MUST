# Spec Delta

## ADDED Requirements

### Requirement: Evidence for runtime optimizations

A runtime optimization submitted under this change SHALL demonstrate a repeatable gain beyond measured variation on a named workload and preserve correctness and predeclared control tolerances.

#### Scenario: Confirmed improvement

- **WHEN** paired measurements exceed the agreed noise threshold and controls remain within tolerance
- **THEN** the result includes both revisions, commands, samples and correctness checks

#### Scenario: Unconfirmed hypothesis

- **WHEN** the proposed improvement vanishes on repetition or harms a control beyond tolerance
- **THEN** the candidate is excluded from the runtime change and the result recorded
