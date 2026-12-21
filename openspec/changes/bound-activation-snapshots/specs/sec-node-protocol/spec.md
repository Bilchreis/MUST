# Spec Delta

## ADDED Requirements

### Requirement: Activation before initialization

The node SHALL send exactly one initial report per selected nonconstant parameter before active, preserving cached errors and using error_update with ReadFailed for missing values without triggering reads or changing the cache. Live updates remain separate.

#### Scenario: Cold module

- **WHEN** activate m arrives before m:value has a reading
- **THEN** error_update m:value precedes active m and the first later publication reaches the client normally
