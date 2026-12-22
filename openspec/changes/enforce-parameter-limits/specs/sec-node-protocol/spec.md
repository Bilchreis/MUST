# Spec Delta

## MODIFIED Requirements

### Requirement: Change
The node SHALL validate `change <module>:<parameter> <value>` in request mode and enforce static and known dynamic bounds at receipt and before handler dispatch. Resolve constant bounds directly and other _min, _max or _limits from cache. Skip only unavailable bounds. Reject violations with RangeError before invoking the handler. Perform valid changes and return `changed` with read-back or `error_change` with an error report.

#### Scenario: Readonly parameter
- **WHEN** a client sends `change t1:value 5`
- **THEN** it receives `error_change t1:value` with a `ReadOnly` error report

#### Scenario: Value beyond dynamic limit
- **WHEN** `t1:target_max` is 200 and a client sends `change t1:target 250`
- **THEN** it receives `error_change t1:target` with a `RangeError` error report and the hardware is not asked

#### Scenario: Constant limit
- **WHEN** target_max is constant 200 and a client requests 250 inside static bounds
- **THEN** the node replies error_change with RangeError

#### Scenario: Queued serial change
- **WHEN** a serial module commits target_max 150 while target 180 waits behind it
- **THEN** the waiting change fails before handler entry

#### Scenario: Unseeded polling host
- **WHEN** polling is disabled and target_max has no value or reports an error
- **THEN** a request within all known bounds reaches dispatch and subsequent requests enforce the bound once published

#### Scenario: Concurrent dispatch
- **WHEN** a polling host has an unfinished limit change
- **THEN** a target request may proceed using currently published limits without waiting for that change

### Requirement: Check
The node SHALL answer `check <module>:<accessible> [<value>]` without changing parameters, cache or hardware. Return NotCheckable unless marked `checkable: true`. Before the handler decides, validate command arguments as for `do` and parameters as for `change`, including known dynamic bounds at receipt and immediately before dispatch.

#### Scenario: Accepted value
- **WHEN** `t1:target` is checkable, its handler accepts 250, and a client sends `check t1:target 250`
- **THEN** it receives `checked t1:target [250, {"t": <time>}]`, `t1:target` keeps its value, and no `update` is sent

#### Scenario: Not checkable
- **WHEN** a client sends `check t1:target 5` and `t1:target` has no `checkable` property
- **THEN** it receives `error_check t1:target` with a `NotCheckable` error report

#### Scenario: Rejected by the handler
- **WHEN** `t1:target` is checkable and its handler rejects 250 with `Impossible` "heater off in this configuration"
- **THEN** the client receives `error_check t1:target ["Impossible", "heater off in this configuration", {...}]`

#### Scenario: Value outside datainfo
- **WHEN** `t1:target` is checkable with `max` 300 and a client sends `check t1:target 400`
- **THEN** it receives `error_check t1:target` with a `RangeError` error report and the handler is not asked

#### Scenario: Value beyond dynamic limit
- **WHEN** `t1:target` is checkable, `t1:target_max` is 200, and a client sends `check t1:target 250`
- **THEN** it receives `error_check t1:target` with a `RangeError` error report and the handler is not asked

#### Scenario: Readonly parameter
- **WHEN** a client sends `check t1:value 5` for the readonly parameter `t1:value`
- **THEN** it receives `error_check t1:value` with a `ReadOnly` error report

#### Scenario: Command argument
- **WHEN** the command `t1:ramp` with a double argument is checkable and a client sends `check t1:ramp "fast"`
- **THEN** it receives `error_check t1:ramp` with a `WrongType` error report

#### Scenario: Unknown accessible
- **WHEN** a client sends `check t1:nope 1`
- **THEN** it receives `error_check t1:nope` with a `NoSuchParameter` error report

#### Scenario: Recheck before dry run
- **WHEN** the upper limit drops below a queued parameter check before dispatch
- **THEN** error_check reports RangeError without a handler call or publication
