# Design

## Context

The local Linux benchmark builds the harness and library together. Comparing two revisions that way can measure a change in the load generator.

## Goals / Non-Goals

Compare fan-out and stalled activation with a shared harness on a schedule or by manual request.

Extend bench and add an advisory workflow. Keep routine CI free of timing gates. Defer monitor, handle and runtime optimization proposals until measurements justify them.

## Decisions

Weekly compare the default branch commit with the latest published stable release tag, resolving both to immutable SHAs. Manual runs accept a baseline and candidate. Build the trusted workflow revision of bench_host.c and loadgen once against the common ABI. Build each library separately in release mode, run the same binaries in isolated library directories and verify loaded paths.

On one Linux x86_64 runner warm up each workload, then alternate order for at least five pairs. Compare 1 and 16 subscribers receiving a fixed push stream, then a stalled snapshot reader alongside an independent ping client. Record payload size, counts, timeouts, p50/p95/p99 latency, throughput and peak host RSS. Check delivery before comparing. Run portable loadgen smoke tests on Windows x64 and i686 separately.

Upload raw JSON, logs and summary as Actions artifacts for 30 days subject to repository retention. Include runner resources, toolchain, revisions, harness digest, commands, samples and median absolute deviation. Flag adverse median changes exceeding both 10 percent and three baseline median absolute deviations.

## Risks / Trade-offs

Shared runners vary. Flags trigger investigation only. Missing releases, ABI mismatch or invalid samples yield explicit unpaired reports. Retain selected evidence in future optimization PRs before expiration.
