# Spec Delta

## MODIFIED Requirements

### Requirement: Logging request
The node SHALL answer `logging <module>[:<parameter>] <level>` by setting the requesting connection's level for that module. It SHALL answer `logging  <level>`, or `logging <level>` with one space, by setting it for all modules. The reply SHALL be `logging <module> <level>`, or `logging  <level>` for the whole node, naming only the module even when a parameter was given. Identification SHALL restore global and module levels to off for the requesting connection alone.

#### Scenario: Whole node
- **WHEN** a client sends `logging  "debug"`
- **THEN** it receives `logging  "debug"` and gets log events of every module at all levels

#### Scenario: One module
- **WHEN** a client sends `logging t1 "error"`
- **THEN** it receives `logging t1 "error"`

#### Scenario: Parameter specifier
- **WHEN** a client sends `logging t1:target "info"`
- **THEN** it receives `logging t1 "info"`, and the level applies to all log events of `t1`

#### Scenario: Single space
- **WHEN** a client sends `logging "info"`
- **THEN** it receives `logging  "info"`

#### Scenario: Independent clients
- **WHEN** A and B enable logging and A sends *IDN? twice
- **THEN** a subsequent matching log reaches B alone
