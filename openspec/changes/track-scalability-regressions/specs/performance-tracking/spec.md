# Spec Delta

## Purpose

Provide comparable measurements of server scalability over time and retain the evidence needed to investigate regressions.

## ADDED Requirements

### Requirement: Comparable scalability measurements

Scheduled and manual runs SHALL retain raw samples, workload and environment metadata, baseline and candidate revisions, latency percentiles, throughput and peak memory where supported. Reports SHALL distinguish unavailable measurements from improvements.

#### Scenario: Matched runs

- **WHEN** the same workload runs on both revisions on one host
- **THEN** the report shows sample counts, dispersion and relative changes with advisory flags

#### Scenario: No comparable baseline

- **WHEN** a workload lacks matching data
- **THEN** the report marks it unpaired and preserves samples without declaring a pass

#### Scenario: Scheduled baseline
- **WHEN** the weekly comparison finds a published stable release
- **THEN** it SHALL use the latest such release and the default branch commit with one identical harness for both libraries and retain their raw measurements as workflow artifacts
