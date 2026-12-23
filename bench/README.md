# Benchmarks

Latency and throughput measurements of MUST nodes, mainly through SHALL's C ABI used the way a C or LabVIEW program uses it. CI does not judge a change by them; a weekly workflow compares the scalability with the latest release ([below](#scalability-against-a-release)).

- `bench_host.c`: a program that builds one node `bench` (module `m`, readable doubles `p0`…`p9` and `value`, `status`, writable `w`, and for the matrix modes a 512×512 `<f4` matrix `image`) through `SECoP_S_*`, in callback mode, in polling mode with a LabVIEW-style loop, pushing values in a tight loop, or streaming values on request. See the comment at its top.
- `loadgen/`: a SECoP load client (its own Cargo project, not a workspace member).
- `run.sh`: builds both against the current checkout and runs a suite. With `BENCH_LIB=<path of a libSHALLserver64.so>`, the same `bench_host` runs with that library instead.
- `compare.py`: compares how two versions of the library scale, with the same programs for both.

Linux only (`bench_host.c` uses POSIX timing, `run.sh` links `libSHALLserver64.so`). Needs a C compiler and a Rust toolchain.

## Running

```bash
bench/run.sh polling      # polling-mode latency, both loop styles (about 30 s)
bench/run.sh stall        # client latency across a 60 s slow-tier poll tick (about 2.5 min)
bench/run.sh throughput   # reads and pushes per second, log files and monitoring on and off
bench/run.sh matrix       # time per push of a 1 MiB matrix through each C function (about 15 s)
bench/run.sh all
```

Build output and the nodes' log files go to `bench/target/`. The polling host answers every `read` with 1.5 and every `change` with the requested value, at once. "50 ms loop" means: sleep 50 ms, then call GET CMD (`SECoP_S_getStoredCommand2`) either until it returns no data or once.

## Baseline

Measured on `audit-perf-compat` before `concurrent-polled-requests` (4 cores, release build). Use them to compare after changes to request handling; absolute numbers depend on the machine.

`polling`, median latency:

| Scenario | GET CMD until no data | GET CMD once per pass |
|---|---|---|
| 1 client, one read at a time | 50 ms | 50 ms |
| 4 clients, different parameters | 200 ms | 200 ms |
| 8 clients, same parameter | 400 ms | 400 ms |
| 1 client, same read twice in a row | 100 ms | 100 ms |

With `concurrent-polled-requests`, every row of "until no data" is expected to drop to about 50 ms. For "once per pass" the second row stays at about 200 ms, as with SHALL, because the program fetches one request per pass; the third and fourth rows drop to about 50 ms, because the reads are merged into one request.

`stall`, one client reading `m:p0` for 75 s:

| | p99 | max |
|---|---|---|
| default polling (`value`/`status` 5 s, others 60 s) | 114 ms | 728 ms |
| `pollinterval` 0 | 53 ms | 114 ms |

`throughput`:

| | Log files and monitoring on | Off |
|---|---|---|
| Rust example node, 16 clients × 8 in flight | 43k replies/s | 89k replies/s |
| C callbacks, 16 clients × 8 in flight, one module | 10.8k replies/s | 21k replies/s |
| one `SECoP_S_updateParameter2` call | 7.9 µs | 1.2 µs |

See issue #16 for the CPU hotspots behind the difference.

After issue #16, on another machine (node pinned to 4 threads, load client to 4 others; median of 5 alternating runs), before → after:

| | Log files and monitoring on | Off |
|---|---|---|
| Rust example node, 16 clients × 8 in flight | 143k → 166k replies/s | 240k → 283k replies/s |
| C callbacks, 16 clients × 8 in flight, one module | 101k → 114k replies/s | 181k → 193k replies/s |
| one `SECoP_S_updateParameter2` call | 3.6 → 2.7 µs | 0.99 → 0.42 µs |

Instructions counted with callgrind, log files and monitoring on: 66k → 41k per read reply of the Rust node, 12.9k → 8.5k per update call (including start-up and idle work, so approximate).

The fixes also help a node with both off, so on stays at about 60% of off under full load. What is left is the work of logging itself: every request makes three events, which two tasks follow and a thread writes as three lines of text, and an update wakes those tasks.

## Matrix pushes

`matrix` pushes a 512×512 `<f4` matrix (1 MiB, about 1.4 MB as base64) to `m:image` in a loop, with log files and monitoring off. Measured with `add-matrix-datatype` (4 cores, release build):

| Function | Time per update | base64 work per update |
|---|---|---|
| `SECoP_S_updateParameter`, handle | 2.88 ms | 1 encode (for the wire) |
| `SECoP_V_toJSON` + `SECoP_S_updateParameter2` | 7.75 ms | 2 encodes, 1 decode |
| `SECoP_S_updateParameter2`, JSON made once | 5.48 ms | 1 decode, 1 encode |
| `SECoP_S_updateParameterMatrix` | 2.34 ms | 1 encode |

The second row is the route a handle took before matrices bypassed JSON inside MUST: the handle was exported to JSON, which encodes the bytes, and decoded again against the datainfo. Taking the differences, encoding and serializing the JSON costs about 2.3 ms and parsing and decoding it about 3.1 ms, so a path that encoded twice could not stay below about 4 ms. A handle now costs one copy of its bytes more than `SECoP_S_updateParameterMatrix`, which copies the host's buffer once.

## Scalability against a release

```bash
bench/compare.py --baseline v0.3.1                      # with the last commit here
bench/compare.py --baseline main --candidate my-branch  # any two commits
(cd bench && python3 -m unittest)                       # tests of the comparison
cargo test --manifest-path bench/loadgen/Cargo.toml     # tests of the load client
```

`compare.py` builds the library of both commits, but `bench_host` and `loadgen` only once, from the checkout it is in. So a difference comes from the library, not from the programs that measure it. Only commits are measured, not uncommitted changes to the library. For each run it starts new processes on a free port, checks in `/proc/<pid>/maps` that `bench_host` loaded the intended library, and takes the peak memory (`VmHWM`) at the end.

Each workload runs once with each library to warm up, then in ten pairs (`--pairs`; fewer than five say little), with the order alternating. Log files and monitoring are off, nothing is polled.

| Workload | What happens |
|---|---|
| fanout, 1 and 16 subscribers | The clients activate everything. The host pushes 3000 values at 1000/s: the latency is the time from the push call to the receipt by each client. Then it pushes 50,000 values at once: the throughput is all receipts divided by the time from the request to the last one. Every client must get every value once, in order. |
| 8 stalled snapshot readers | For 5 s, one client sends a `ping` every ms, or once the last is answered if that takes longer; the latency is the time to `pong`, and one over 1 s counts as timeout. Meanwhile 8 clients with small receive buffers activate everything one after the other and do not read. Their snapshots of 11 MB (eight 512×512 `<f4` matrices as base64) are more than the sockets take, so the library has to keep the rest: compare the peak memory. At the end they read, and must get every parameter once, the matrices complete. |

The report goes to `bench/target/report/` (`--out`): `report.md`, `report.json` with every sample, the commands, the checksums of the libraries and programs, the toolchain and the machine, and the logs. It shows medians ± median absolute deviation. ⚠ marks a change for the worse of more than 10 % and more than three deviations of the baseline. That is a reason to look, not a verdict: even with ten samples the deviation is a rough guess, and tail latencies jump when something else uses the machine. Repeat the comparison, also with the same commit on both sides, before believing a flag.

A workload is *unpaired*, without a comparison, if the baseline does not exist, does not build or lacks a function that `bench_host` uses, if a run failed, lost or repeated a value, or if the samples are not alike (other workload, programs, number of values, or payloads more than 1 % apart). The exit code is 1 only if the candidate could not be measured.

The workflow *Performance* does this every Monday for the default branch against the latest published release, for pull requests that change `bench/`, and by hand for any two commits:

```bash
gh workflow run Performance -f baseline=v0.3.1 -f candidate=my-branch
```

The report is in the run's summary, and with all samples and logs in its artifact `performance-report`, kept for 30 days (or less, if the repository's limit is lower). Copy what matters into the pull request or issue before that.

The first results, of the version after 0.3.1 against 0.3.1 with ten pairs on a runner with 4 CPUs (22 December 2026), as medians of the baseline → the candidate:

| Workload | Latency p50 | p95 | p99 | Throughput | Peak memory |
|---|---|---|---|---|---|
| fanout, 1 subscriber | 0.040 → 0.039 ms | 0.045 → 0.046 ms | 0.053 → 0.098 ms ⚠ | 162,000 → 161,000/s | 10.4 → 10.6 MiB |
| fanout, 16 subscribers | 0.096 → 0.096 ms | 0.126 → 0.126 ms | 0.138 → 0.138 ms | 484,000 → 486,000/s | 27.2 → 27.1 MiB |
| 8 stalled snapshot readers | 0.044 → 0.044 ms | 0.053 → 0.054 ms | 0.067 → 0.068 ms | | 129.6 → 129.8 MiB |

The flag is an example of one not to believe at once: half of the candidate's ten runs were as fast as the baseline's, the others took 0.14 to 0.22 ms, and two comparisons shortly before showed no difference.

Since then a snapshot is encoded line by line while it is sent. With five pairs against the version before, on a desktop machine, that took the peak memory of the stalled snapshot readers from 133 to 65 MB; latency and throughput did not change by more than they vary.
