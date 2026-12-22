# Spec Delta

## MODIFIED Requirements

### Requirement: Numeric values
The library SHALL decode `double` from any JSON number, and `int`, `scaled` and `enum` from JSON numbers with an integral value that fits in a signed 64-bit integer; limits are inclusive. Request decoding SHALL compare static int and scaled bounds in exact transported integer units.

#### Scenario: Integer accepted for double
- **WHEN** `5` is decoded against `{"type": "double"}`
- **THEN** the double value 5.0 is returned

#### Scenario: Fraction rejected for int
- **WHEN** `2.5` is decoded against `{"type": "int", "min": 0, "max": 10}`
- **THEN** decoding fails with a `WrongType` error

#### Scenario: Integral float accepted for int
- **WHEN** `3.0` is decoded against `{"type": "int", "min": 0, "max": 10}`
- **THEN** the integer value 3 is returned

#### Scenario: Inclusive limit
- **WHEN** `10` is decoded in request mode against `{"type": "int", "min": 0, "max": 10}`
- **THEN** decoding succeeds

#### Scenario: Adjacent integers
- **WHEN** the inclusive maximum is 9007199254740992
- **THEN** that value passes and 9007199254740993 fails with RangeError

### Requirement: Dynamic limits
The library SHALL accept, when decoding a `double`, `scaled` or `int` value in request mode, an optional dynamic lower and upper limit (the current values of the `_min`/`_max` or `_limits` parameters, in the parent's transport units) and reject a value outside them with a `RangeError`, in addition to the static `min`/`max`. Integer bounds supplied in transport units SHALL retain signed 64-bit precision for both individual limits and tuple endpoints.

#### Scenario: Value outside dynamic limits
- **WHEN** `250.0` is decoded in request mode against `{"type": "double", "min": 0, "max": 300}` with dynamic limits 10 to 200
- **THEN** decoding fails with a `RangeError` that names the dynamic upper limit 200

#### Scenario: Value inside dynamic limits
- **WHEN** `150.0` is decoded in request mode with the same limits
- **THEN** decoding succeeds

#### Scenario: Static limits still apply
- **WHEN** `-5.0` is decoded in request mode against the same datainfo with only a dynamic upper limit of 200
- **THEN** decoding fails with a `RangeError` naming the static lower limit 0

#### Scenario: Dynamic limits ignored in report mode
- **WHEN** `250.0` is decoded in report mode with dynamic limits 10 to 200
- **THEN** decoding succeeds

#### Scenario: Scaled dynamic limits use transported integers
- **WHEN** `1500` is decoded in request mode against `{"type": "scaled", "scale": 0.1, "min": 0, "max": 2500}` with a dynamic upper limit of 1000
- **THEN** decoding fails with a `RangeError`

#### Scenario: Exact lower bound
- **WHEN** an int or scaled tuple sets a minimum of -9007199254740992
- **THEN** the minimum passes and -9007199254740993 fails with RangeError
