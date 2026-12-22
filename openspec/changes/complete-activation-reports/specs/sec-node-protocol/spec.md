# Spec Delta

## MODIFIED Requirements

### Requirement: Activation
The node SHALL answer `activate` by sending the current value of every non-constant parameter as `update` (or `error_update` if its last read failed) and then `active`; with a module specifier it SHALL do so for that module only and reply `active <module>`. For each selected nonconstant parameter with no cache entry the node SHALL send an initial error_update with ReadFailed before active without reading hardware, changing the cache or notifying other connections.

#### Scenario: Global activation
- **WHEN** a client sends `activate` to a node with module `t1` having `value` and `status`
- **THEN** it receives `update t1:value ...` and `update t1:status ...` before `active`

#### Scenario: Module-wise activation of an unknown module
- **WHEN** a client sends `activate nope`
- **THEN** the node replies `error_activate nope` with a `NoSuchModule` error report

#### Scenario: Cold module
- **WHEN** activate m arrives before the first m:value reading
- **THEN** error_update m:value with ReadFailed precedes active m and a later push delivers the real value

#### Scenario: Mixed cache
- **WHEN** global activation selects a cached value, a cached hardware error, an empty slot and a constant
- **THEN** the first three each have one initial report before active, the hardware error retains its class and the constant is omitted
