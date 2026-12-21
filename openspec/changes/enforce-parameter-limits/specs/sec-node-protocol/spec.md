# Spec Delta

## ADDED Requirements

### Requirement: Validation of declared bounds

For writable change requests and checkable parameter checks the node SHALL enforce every declared bound at receipt and immediately before handler invocation. It SHALL use constant values directly, reject unavailable bounds with ReadFailed and reject violations with RangeError without invoking the handler.

#### Scenario: Constant upper bound

- **WHEN** target_max is constant 200 and a client requests target 300 within static limits
- **THEN** the node rejects the request with RangeError

#### Scenario: Unavailable bound

- **WHEN** the only declared bound is target_min and its cache entry is missing or an error
- **THEN** change and check fail with ReadFailed until a valid value arrives

#### Scenario: Queued write

- **WHEN** a target of 180 waits behind a change lowering target_max from 200 to 150
- **THEN** the node returns error_change with RangeError before the target handler runs
