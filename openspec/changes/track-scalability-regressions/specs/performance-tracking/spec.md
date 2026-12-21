# Spec Delta

## Purpose

Add scheduled and manual benchmarks with reproducible baselines, retained raw results and advisory regression reports. bench host, loadgen, benchmark documentation and a dedicated workflow.

## ADDED Requirements

### Requirement: Comparable scalability measurements

Scheduled and manual runs SHALL retain raw samples, workload and environment metadata, baseline and candidate revisions, latency percentiles, throughput and peak memory where supported. Reports SHALL distinguish unavailable measurements from improvements.

#### Scenario: Matched runs

- **WHEN** the same workload runs on both revisions on one host
- **THEN** the report shows sample counts, dispersion and relative changes with advisory flags

#### Scenario: No comparable baseline

- **WHEN** a workload lacks matching data
- **THEN** the report marks it unpaired and preserves samples without declaring a pass
