#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-or-later
"""Compare how two versions of the library scale (Linux).

usage: bench/compare.py [--baseline REF] [--candidate REF] [--pairs N] [--out DIR]

Builds the library of both commits, and bench_host and loadgen once, from this checkout.
Then runs each workload with the two libraries in turn, on fresh ports and processes, and
writes report.json (all samples), report.md and the logs to DIR.

The comparison is advisory: a flag asks for a look, it fails nothing. The exit code is 1
only if the candidate could not be measured. See README.md for the workloads.
"""

import argparse
import hashlib
import json
import math
import os
import platform
import re
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path
from statistics import median

BENCH = Path(__file__).resolve().parent
ROOT = BENCH.parent
TARGET = BENCH / "target"
LIBRARY = "libSHALLserver64.so"

# values per second of the paced part of fanout
RATE = 1000
# name: matrices of 1 MiB that the node has, arguments of loadgen. The matrices of the
# stalled readers are together more than the sockets of one take.
WORKLOADS = {
    "fanout, 1 subscriber": (0, ["fanout", "ADDR", "1", "3000", "50000"]),
    "fanout, 16 subscribers": (0, ["fanout", "ADDR", "16", "3000", "50000"]),
    "8 stalled snapshot readers": (8, ["stalled", "ADDR", "8", "5"]),
}
# Each run gets the same settings: nothing polled, no log files, no monitoring.
SETTINGS = {
    "BENCH_POLL": "0",
    "MUST_LOG_FILES": "0",
    "MUST_MONITOR": "0",
    "MUST_TUI": "0",
    # a function missing in the library shows at the start
    "LD_BIND_NOW": "1",
    # as the messages about it are looked for
    "LC_ALL": "C",
}

# metric: where it is in a sample, unit, whether more is better
METRICS = {
    "latency p50": (("measured", "latency_ms", "p50"), "ms", False),
    "latency p95": (("measured", "latency_ms", "p95"), "ms", False),
    "latency p99": (("measured", "latency_ms", "p99"), "ms", False),
    "timeouts": (("measured", "timeouts"), "", False),
    "throughput": (("measured", "throughput_per_s"), "/s", True),
    "peak memory": (("peak_rss_kib",), "KiB", False),
}
# An adverse change is flagged if the medians differ by more than both.
FLAG_RELATIVE = 0.10
FLAG_MADS = 3
# The payload of two samples may differ by the digits of timestamps, not by more.
PAYLOAD_TOLERANCE = 0.01


# --- comparing -----------------------------------------------------------------------


def spread(values):
    """The median absolute deviation."""
    middle = median(values)
    return median(abs(v - middle) for v in values)


def lookup(sample, path):
    for key in path:
        sample = (sample or {}).get(key)
    return sample


def side_problem(side, samples, pairs, unavailable):
    """Why the samples of one side are of no use, or None."""
    if side in unavailable:
        return f"no {side}: {unavailable[side]}"
    if "candidate" in unavailable:
        # the baseline was not measured
        return None
    for sample in samples:
        if not sample["valid"]:
            return f"{side} run {sample['pair']}: {sample['problem']}"
    if len(samples) < pairs:
        return f"{len(samples)} of {pairs} {side} samples"
    return None


def difference(samples):
    """Why valid samples cannot be compared with each other, or None."""
    for name, path in (
        ("workload", ("workload",)),
        ("harness", ("harness",)),
        ("number of values", ("measured", "delivered")),
    ):
        if any(lookup(s, path) != lookup(samples[0], path) for s in samples):
            return f"the {name} differs between samples"
    payloads = [s["measured"]["payload_bytes"] for s in samples]
    if max(payloads) - min(payloads) > PAYLOAD_TOLERANCE * min(payloads):
        return f"payloads of {min(payloads)} to {max(payloads)} bytes"
    return None


def exceeds(value, limit):
    """Whether it is more, by more than the rounding of the calculation."""
    return value > limit and not math.isclose(value, limit)


def compare_metric(baseline, candidate, more_is_better):
    before, after = median(baseline), median(candidate)
    change = after - before
    adverse = -change if more_is_better else change
    return {
        "baseline": {"median": before, "mad": spread(baseline), "samples": len(baseline)},
        "candidate": {"median": after, "mad": spread(candidate), "samples": len(candidate)},
        # from 0 there is no relative change
        "change": change / before if before else None,
        "flagged": exceeds(adverse, FLAG_RELATIVE * before)
        and exceeds(adverse, FLAG_MADS * spread(baseline)),
    }


def measured(samples, workload, side):
    """The samples that count: without the warm-up."""
    return [
        s for s in samples if s["name"] == workload and s["side"] == side and not s["warmup"]
    ]


def compare(samples, pairs, unavailable):
    """The comparison of each workload. `unavailable` says why a side has no samples."""
    result = {}
    for workload in WORKLOADS:
        sides = {side: measured(samples, workload, side) for side in ("baseline", "candidate")}
        problems = [side_problem(side, s, pairs, unavailable) for side, s in sides.items()]
        reason = "; ".join(p for p in problems if p) or difference(sum(sides.values(), []))
        if reason:
            result[workload] = {"paired": False, "reason": reason}
            continue
        metrics = {}
        for metric, (path, _, more_is_better) in METRICS.items():
            before, after = ([lookup(s, path) for s in side] for side in sides.values())
            missing = None in before or None in after
            metrics[metric] = None if missing else compare_metric(before, after, more_is_better)
        result[workload] = {"paired": True, "metrics": metrics}
    return result


def candidate_usable(samples, pairs, unavailable):
    return not any(
        side_problem("candidate", measured(samples, w, "candidate"), pairs, unavailable)
        for w in WORKLOADS
    )


def number(value):
    return f"{value:,.0f}" if abs(value) >= 1000 else f"{value:.3g}"


def markdown(report):
    lines = ["# Scalability comparison", ""]
    for side in ("baseline", "candidate"):
        revision = report["revisions"][side]
        lines.append(f"- {side}: `{revision['ref']}` ({revision['sha'] or 'not found'})")
    environment = report["environment"]
    lines += [
        f"- {environment['cpus']} CPUs, {environment['cpu']}, {environment['memory']}",
        "",
        "Medians ± median absolute deviation. ⚠ marks an adverse change of more than "
        f"{FLAG_RELATIVE:.0%} and {FLAG_MADS} deviations of the baseline: worth a look, not a "
        "verdict, as shared runners vary.",
    ]
    for workload, result in report["comparison"].items():
        lines += ["", f"## {workload}", ""]
        if not result["paired"]:
            lines.append(f"**Unpaired, no comparison**: {result['reason']}")
            continue
        lines += [
            "| | Baseline | Candidate | Change | |",
            "|---|---|---|---|---|",
        ]
        for metric, m in result["metrics"].items():
            if m is None:
                lines.append(f"| {metric} | not measured | not measured | | |")
                continue
            unit = METRICS[metric][1]
            cells = [
                f"{number(m[side]['median'])} ± {number(m[side]['mad'])} {unit}".rstrip()
                for side in ("baseline", "candidate")
            ]
            change = "" if m["change"] is None else f"{m['change']:+.1%}"
            flag = "⚠" if m["flagged"] else ""
            lines.append(f"| {metric} | {cells[0]} | {cells[1]} | {change} | {flag} |")
        lines += ["", f"{m_samples(result)} samples each."]
    return "\n".join(lines) + "\n"


def m_samples(result):
    return max(m["baseline"]["samples"] for m in result["metrics"].values() if m)


# --- measuring -----------------------------------------------------------------------


class Unavailable(Exception):
    """Why there is nothing to measure for one side."""


def output(*command):
    done = subprocess.run(command, capture_output=True, text=True, cwd=ROOT, check=False)
    return done.stdout.strip() if done.returncode == 0 else None


def resolve(ref):
    if not ref:
        return None
    return output("git", "rev-parse", "--verify", "--quiet", "--end-of-options", ref + "^{commit}")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def logged(log, *command, **options):
    """Runs a command with its output in a file; returns whether it succeeded."""
    print("+", *command, file=sys.stderr, flush=True)
    environ = os.environ | {"LC_ALL": "C"}
    with log.open("ab") as out:
        done = subprocess.run(command, stdout=out, stderr=out, check=False, env=environ, **options)
    return done.returncode == 0


def cargo_build(log, manifest, folder, name, *options):
    """Builds a release; returns the path of the file `name`, or None if it failed."""
    # named, as the environment or a configuration may set another one, and then the file
    # is in another folder
    host = re.search(r"^host: (\S+)$", output("rustc", "-vV") or "", re.MULTILINE)
    if not host:
        raise Unavailable("rustc does not name its host")
    built = folder / host[1] / "release" / name
    # that of an earlier run must not pass for this one
    built.unlink(missing_ok=True)
    done = logged(
        log, "cargo", "build", "--locked", "--release", "--manifest-path", str(manifest),
        "--target", host[1], "--target-dir", str(folder), *options, cwd=manifest.parent,
    )
    return built if done and built.exists() else None


def build_library(sha, log):
    """Builds the commit's library in a folder of its own; returns its path."""
    place = TARGET / f"rev-{sha}"
    source, library = place / "src", place / "lib" / LIBRARY
    shutil.rmtree(source, ignore_errors=True)
    source.mkdir(parents=True)
    library.parent.mkdir(exist_ok=True)
    library.unlink(missing_ok=True)
    with subprocess.Popen(["git", "archive", sha], cwd=ROOT, stdout=subprocess.PIPE) as archive:
        extracted = logged(log, "tar", "-x", "-C", str(source), stdin=archive.stdout)
    if not extracted or archive.returncode != 0:
        raise Unavailable("its source could not be extracted")
    # named, as cargo would look for one in the folders above, which are this checkout
    manifest = source / "Cargo.toml"
    if not manifest.exists():
        raise Unavailable("it has no Cargo.toml")
    built = cargo_build(log, manifest, place / "build", "libmust_ffi.so", "-p", "must-ffi")
    if not built:
        raise Unavailable(f"its library does not build, see {log.name}")
    shutil.copy(built, library)
    return library


def build_harness(library, log):
    """Builds bench_host and loadgen from this checkout; returns their paths. bench_host is
    linked with the candidate's library, but that makes no difference to the program."""
    host = TARGET / "compare_host"
    if not logged(
        log, "cc", "-O2", "-std=c99", "-Wall", "-Wextra", f"-I{ROOT / 'include'}",
        str(BENCH / "bench_host.c"), f"-L{library.parent}", "-lSHALLserver64", "-o", str(host),
    ):
        text = log.read_text(errors="replace")
        missing = sorted(set(re.findall(r"undefined reference to `(\w+)'", text)))
        if missing:
            raise Unavailable(f"ABI mismatch: the library has no {', '.join(missing)}")
        raise Unavailable(f"bench_host does not build, see {log.name}")
    manifest = BENCH / "loadgen" / "Cargo.toml"
    loadgen = cargo_build(log, manifest, TARGET / "loadgen", "loadgen")
    if not loadgen:
        raise Unavailable(f"loadgen does not build, see {log.name}")
    return host, loadgen


def free_port():
    with socket.create_server(("127.0.0.1", 0)) as server:
        return server.getsockname()[1]


def wait_for_port(process, port, log):
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if process.poll() is not None:
            missing = re.search(r"undefined symbol: (\S+)", log.read_text(errors="replace"))
            if missing:
                return f"ABI mismatch: the library has no {missing[1]}"
            return f"bench_host ended with exit code {process.returncode}"
        try:
            socket.create_connection(("127.0.0.1", port), timeout=1).close()
            return None
        except OSError:
            time.sleep(0.05)
    return "bench_host did not listen within 20 s"


def loaded_library(pid):
    """The file that the process really loaded."""
    for line in Path(f"/proc/{pid}/maps").read_text().splitlines():
        fields = line.split(maxsplit=5)
        if len(fields) == 6 and "libSHALLserver" in fields[5]:
            return fields[5]
    return None


def peak_rss_kib(pid):
    status = Path(f"/proc/{pid}/status").read_text()
    found = re.search(r"^VmHWM:\s+(\d+) kB", status, re.MULTILINE)
    return int(found[1]) if found else None


def measure(host, loadgen, library, workload, log):
    """Runs one workload with one library in new processes; returns the sample."""
    port = free_port()
    images, arguments = workload
    serve = [str(host), "stream", str(port), str(RATE), str(images)]
    load = [str(loadgen), *(a.replace("ADDR", f"127.0.0.1:{port}") for a in arguments)]
    sample = {"commands": [serve, load], "library": str(library), "valid": False}
    environment = os.environ | SETTINGS | {"LD_LIBRARY_PATH": str(library.parent)}
    # both programs append to it
    log.write_text("")
    with log.open("a") as out:
        process = subprocess.Popen(
            serve, env=environment, stdin=subprocess.DEVNULL, stdout=out, stderr=out
        )
    try:
        problem = wait_for_port(process, port, log)
        if problem:
            return sample | {"problem": problem}
        loaded = loaded_library(process.pid)
        if loaded != str(library.resolve()):
            return sample | {"problem": f"bench_host loaded {loaded}"}
        # loadgen has its own deadline; this one is for when that fails
        with log.open("a") as out:
            done = subprocess.run(
                load, stdout=subprocess.PIPE, stderr=out, text=True, timeout=120, check=False
            )
            out.write(done.stdout)
        if process.poll() is not None:
            return sample | {"problem": f"bench_host ended with exit code {process.returncode}"}
        return sample | json.loads(done.stdout) | {"peak_rss_kib": peak_rss_kib(process.pid)}
    except (subprocess.TimeoutExpired, ValueError, OSError) as error:
        return sample | {"valid": False, "problem": f"{type(error).__name__}: {error}"}
    finally:
        process.kill()
        process.wait()


def measure_all(host, loadgen, libraries, pairs, logs):
    """All samples: a warm-up, then `pairs` of each workload in alternating order."""
    harness = {"bench_host": digest(host), "loadgen": digest(loadgen)}
    samples = []
    for name, workload in WORKLOADS.items():
        for pair in range(pairs + 1):
            sides = list(libraries.items())
            for side, library in sides if pair % 2 else reversed(sides):
                log = logs / f"{len(samples):03}-{side}.log"
                sample = {
                    "name": name, "side": side, "pair": pair, "warmup": pair == 0,
                    "harness": harness, "log": log.name,
                    **measure(host, loadgen, library, workload, log),
                }
                samples.append(sample)
                state = "ok" if sample["valid"] else sample["problem"]
                print(f"{name}, {pair}/{pairs}, {side}: {state}", file=sys.stderr, flush=True)
    return samples


def environment():
    def field(path, name):
        found = re.search(rf"^{name}\s*:\s*(.*)$", Path(path).read_text(), re.MULTILINE)
        return found[1] if found else "unknown"

    return {
        "cpus": len(os.sched_getaffinity(0)),
        "cpu": field("/proc/cpuinfo", "model name"),
        "memory": field("/proc/meminfo", "MemTotal"),
        "kernel": platform.release(),
        "runner_image": os.environ.get("ImageVersion"),
        "rustc": output("rustc", "--version"),
        "cc": (output("cc", "--version") or "unknown").splitlines()[0],
        "harness_revision": resolve("HEAD"),
        "harness_changed": bool(output("git", "status", "--porcelain", "--", "bench", "include")),
        "settings": SETTINGS,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--baseline", default="", metavar="REF", help="without: no comparison")
    parser.add_argument("--candidate", default="HEAD", metavar="REF")
    parser.add_argument("--pairs", type=int, default=10, metavar="N")
    parser.add_argument("--out", type=Path, default=TARGET / "report", metavar="DIR")
    options = parser.parse_args()
    if options.pairs < 1:
        parser.error("--pairs must be positive")
    out = options.out.resolve()
    logs = out / "logs"
    logs.mkdir(parents=True, exist_ok=True)
    # those of an earlier run, and nothing else in a folder that the caller chose
    for old in logs.iterdir():
        if re.fullmatch(r"(build|\d{3})-(baseline|candidate)\.log|build-harness\.log", old.name):
            old.unlink()
    TARGET.mkdir(exist_ok=True)

    revisions, unavailable, samples = {}, {}, []
    for side in ("baseline", "candidate"):
        ref = getattr(options, side)
        revisions[side] = {"ref": ref, "sha": resolve(ref)}
        if revisions[side]["sha"] is None:
            unavailable[side] = f"commit {ref!r} not found" if ref else "none given"
    libraries = {}

    def build(side):
        sha = revisions[side]["sha"]
        if side == "baseline" and sha == revisions["candidate"]["sha"]:
            libraries[side] = libraries["candidate"]
        else:
            libraries[side] = build_library(sha, logs / f"build-{side}.log")
        revisions[side]["library_sha256"] = digest(libraries[side])

    # without a candidate there is nothing to learn, so it comes first
    if "candidate" not in unavailable:
        try:
            build("candidate")
            programs = build_harness(libraries["candidate"], logs / "build-harness.log")
        except Unavailable as error:
            unavailable["candidate"] = str(error)
    if not unavailable:
        try:
            build("baseline")
        except Unavailable as error:
            unavailable["baseline"] = str(error)
    if "candidate" not in unavailable:
        samples = measure_all(*programs, libraries, options.pairs, logs)
    report = {
        "revisions": revisions,
        "environment": environment(),
        "workloads": WORKLOADS,
        "rate_per_s": RATE,
        "comparison": compare(samples, options.pairs, unavailable),
        "samples": samples,
    }
    (out / "report.json").write_text(json.dumps(report, indent=1) + "\n")
    text = markdown(report)
    (out / "report.md").write_text(text)
    print(text, end="")
    if not candidate_usable(samples, options.pairs, unavailable):
        print("error: the candidate could not be measured", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
