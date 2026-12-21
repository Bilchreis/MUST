# Spec Delta

## ADDED Requirements

### Requirement: Identification clears remote logging

Identification SHALL disable global and module logging and clear all activation state on that connection before the identification reply.

#### Scenario: Repeated identification

- **WHEN** a client enables debug logging and updates then sends *IDN? twice
- **THEN** subsequent publications and logs reach only other subscribed clients
