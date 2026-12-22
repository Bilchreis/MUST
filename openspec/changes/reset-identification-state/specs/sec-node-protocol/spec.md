# Spec Delta

## MODIFIED Requirements

### Requirement: Identification
The node SHALL reply to `*IDN?` with `ISSE,SECoP,<draft-date>,v2.0`, where `<draft-date>` is the date of the SECoP 2.0 draft must implements, and SHALL deactivate all updates on that connection. The node SHALL clear all module overrides and remote logging for that connection before the reply and signal a global deactivation to monitoring when clearing an active subscription.

#### Scenario: Identification resets activation
- **WHEN** an activated client sends `*IDN?`
- **THEN** it receives the identification line and no further unrequested updates

#### Scenario: Identification while subscribed
- **WHEN** a client identifies twice after activating and enabling logging
- **THEN** its monitor entry becomes inactive and no new updates or logs are sent to it until requested again
