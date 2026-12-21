# Design

## Context

The Linux bench host covers polling and matrices locally. There is no recurring comparison for client fan-out, activation memory or contention.

bench host, loadgen, benchmark documentation and a dedicated workflow.

## Goals / Non-Goals

Add scheduled and manual benchmarks with reproducible baselines, retained raw results and advisory regression reports.

Independent. Establish evidence for optimize-measured-hotspots. Keep routine PRs free of timing gates.

## Decisions

Run baseline and candidate release builds on the same runner. Alternate order after warmup and record revisions, toolchain, hardware, workload, repetitions, p50/p95/p99, throughput and peak RSS. Compare matching configurations only.

Extend the Linux C suite with stalled activation, independent clients, monitor modes and concurrent variant export. Exercise portable loadgen smoke cases on both Windows targets. Separate host-specific results.

## Risks / Trade-offs

Runner noise can dominate small deltas. Report dispersion, mark missing baselines explicitly and calibrate advisory thresholds from repeat runs.
