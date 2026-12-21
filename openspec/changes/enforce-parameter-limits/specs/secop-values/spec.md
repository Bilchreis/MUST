# Spec Delta

## ADDED Requirements

### Requirement: Exact transported integer comparisons

Request decoding SHALL compare int and scaled transported integers against inclusive static and dynamic integer bounds without loss of precision.

#### Scenario: Adjacent transported values

- **WHEN** the upper bound is 9007199254740992
- **THEN** that integer passes and 9007199254740993 fails with RangeError for either datatype
