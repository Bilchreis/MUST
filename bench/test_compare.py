# SPDX-License-Identifier: LGPL-3.0-or-later
"""Tests of compare.py; run with `python3 -m unittest` in this folder."""

import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import compare

PAIRS = 5
FANOUT = "fanout, 1 subscriber"


def sample(name, side, pair, latency=1.0, throughput=1000.0, **changes):
    return {
        "name": name,
        "side": side,
        "pair": pair,
        "warmup": pair == 0,
        "harness": {"bench_host": "h", "loadgen": "l"},
        "workload": {"name": name},
        "valid": True,
        "measured": {
            "delivered": 100,
            "payload_bytes": 5000,
            "timeouts": 0,
            "latency_ms": {"p50": latency, "p95": latency * 2, "p99": latency * 3},
            "throughput_per_s": throughput,
        },
        "peak_rss_kib": 10000,
    } | changes


def samples(baseline, candidate, metric="latency"):
    """All workloads, with these values of a metric in the pairs."""
    result = []
    for name in compare.WORKLOADS:
        for side, values in (("baseline", baseline), ("candidate", candidate)):
            # the warm-up is far off and must not count
            for pair, value in enumerate([1e9, *values]):
                result.append(sample(name, side, pair, **{metric: value}))
    return result


def report(comparison):
    revision = {"ref": "x", "sha": "abc"}
    environment = {"cpus": 4, "cpu": "cpu", "memory": "1 kB"}
    return compare.markdown({
        "revisions": {"baseline": revision, "candidate": revision},
        "environment": environment,
        "comparison": comparison,
    })


class Compare(unittest.TestCase):
    def flags(self, baseline, candidate, metric="latency"):
        result = compare.compare(samples(baseline, candidate, metric), PAIRS, {})[FANOUT]
        self.assertTrue(result["paired"])
        return {name for name, m in result["metrics"].items() if m["flagged"]}

    def unpaired(self, samples, unavailable=None):
        result = compare.compare(samples, PAIRS, unavailable or {})[FANOUT]
        self.assertFalse(result["paired"])
        text = report({FANOUT: result})
        self.assertIn("**Unpaired, no comparison**: " + result["reason"], text)
        self.assertNotIn("⚠", text.split("##", 1)[1])
        return result["reason"]

    def test_equal(self):
        self.assertEqual(self.flags([1.0] * 5, [1.0] * 5), set())

    def test_noise(self):
        # 20 % more, but the baseline varies as much
        self.assertEqual(self.flags([0.8, 0.9, 1.0, 1.1, 1.2], [1.0, 1.1, 1.2, 1.3, 1.4]), set())
        # steady, but only 5 % more
        self.assertEqual(self.flags([1.0] * 5, [1.05] * 5), set())

    def test_regression(self):
        latencies = {"latency p50", "latency p95", "latency p99"}
        self.assertEqual(self.flags([1.0, 1.01, 0.99, 1.0, 1.0], [1.2] * 5), latencies)
        self.assertEqual(self.flags([1000.0] * 5, [800.0] * 5, "throughput"), {"throughput"})
        self.assertEqual(self.flags([10000] * 5, [20000] * 5, "peak_rss_kib"), {"peak memory"})
        result = compare.compare(samples([1.0] * 5, [1.2] * 5), PAIRS, {})
        self.assertIn("| latency p50 | 1 ± 0 ms | 1.2 ± 0 ms | +20.0% | ⚠ |", report(result))

    def test_exactly_at_a_limit(self):
        # 1.1 - 1.0 is a little more than 0.1
        self.assertEqual(self.flags([1.0] * 5, [1.1] * 5), set())
        self.assertIn("latency p50", self.flags([1.0] * 5, [1.101] * 5))
        # three deviations of 0.1
        self.assertEqual(self.flags([0.9, 0.9, 1.0, 1.1, 1.1], [1.3] * 5), set())

    def test_improvement_is_not_flagged(self):
        self.assertEqual(self.flags([1.0] * 5, [0.5] * 5), set())
        self.assertEqual(self.flags([1000.0] * 5, [2000.0] * 5, "throughput"), set())

    def test_first_timeouts(self):
        timeouts = compare.compare_metric([0] * 5, [2] * 5, more_is_better=False)
        self.assertTrue(timeouts["flagged"])
        self.assertIsNone(timeouts["change"])

    def test_unmeasured_is_no_improvement(self):
        result = compare.compare(samples([1.0] * 5, [None] * 5, "peak_rss_kib"), PAIRS, {})
        self.assertIsNone(result[FANOUT]["metrics"]["peak memory"])
        self.assertIn("| peak memory | not measured | not measured | | |", report(result))

    def test_missing_baseline(self):
        only = [s for s in samples([1.0] * 5, [1.0] * 5) if s["side"] == "candidate"]
        why = {"baseline": "commit 'v9' not found"}
        self.assertEqual(self.unpaired(only, why), "no baseline: commit 'v9' not found")
        self.assertTrue(compare.candidate_usable(only, PAIRS, why))

        # a failing candidate is named too
        failed = only[1:]
        failed[0] = failed[0] | {"valid": False, "problem": "it ended"}
        reason = "no baseline: commit 'v9' not found; candidate run 1: it ended"
        self.assertEqual(self.unpaired(failed, why), reason)
        self.assertFalse(compare.candidate_usable(failed, PAIRS, why))

    def test_failing_baseline(self):
        failed = [
            s | {"valid": False, "problem": "ABI mismatch"} if s["side"] == "baseline" else s
            for s in samples([1.0] * 5, [1.0] * 5)
        ]
        self.assertEqual(self.unpaired(failed), "baseline run 1: ABI mismatch")
        self.assertTrue(compare.candidate_usable(failed, PAIRS, {}))

    def test_missing_candidate(self):
        why = {"candidate": "does not build"}
        self.assertFalse(compare.candidate_usable([], PAIRS, why))
        self.assertFalse(compare.candidate_usable([], PAIRS, {}))
        self.assertEqual(self.unpaired([], why), "no candidate: does not build")
        both = why | {"baseline": "none given"}
        self.assertEqual(self.unpaired([], both), "no baseline: none given; no candidate: does not build")

    def test_incompatible_samples(self):
        for change, reason in (
            ({"valid": False, "problem": "value 6 instead of 5"}, "candidate run 3: value 6"),
            ({"harness": {"bench_host": "other"}}, "the harness differs"),
            ({"workload": {"name": "other"}}, "the workload differs"),
            ({"measured": {"delivered": 99, "payload_bytes": 5000}}, "the number of values"),
            ({"measured": {"delivered": 100, "payload_bytes": 6000}}, "payloads of 5000 to 6000"),
        ):
            changed = samples([1.0] * 5, [1.0] * 5)
            i = next(
                i for i, s in enumerate(changed)
                if (s["name"], s["side"], s["pair"]) == (FANOUT, "candidate", 3)
            )
            changed[i] = changed[i] | change
            with self.subTest(reason):
                self.assertIn(reason, self.unpaired(changed))
                usable = compare.candidate_usable(changed, PAIRS, {})
                self.assertEqual(usable, "valid" not in change)

    def test_too_few_samples(self):
        self.assertEqual(self.unpaired(samples([1.0] * 5, [1.0] * 4)), "4 of 5 candidate samples")


class Revisions(unittest.TestCase):
    def test_resolve(self):
        self.assertRegex(compare.resolve("HEAD"), "^[0-9a-f]{40}$")
        for ref in ("", "no-such-ref", "--all", "HEAD; true"):
            self.assertIsNone(compare.resolve(ref), ref)


class Report(unittest.TestCase):
    def test_unusable_candidate_still_gets_a_report(self):
        with tempfile.TemporaryDirectory() as out:
            other = Path(out) / "logs" / "build-other.log"
            other.parent.mkdir()
            other.write_text("not ours")
            command = ["./compare.py", "--candidate=no-such-ref", f"--out={out}"]
            done = subprocess.run(command, capture_output=True, text=True, check=False)
            self.assertEqual(done.returncode, 1, done.stderr)
            text = (Path(out) / "report.md").read_text()
            self.assertIn("no candidate: commit 'no-such-ref' not found", text)
            self.assertTrue((Path(out) / "report.json").exists())
            self.assertEqual(other.read_text(), "not ours")


class Build(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.scratch = Path(scratch.name)

    def test_revision_without_a_workspace(self):
        # an empty commit in a workspace, which cargo must not find instead
        repository = self.scratch / "repository"
        target = repository / "target"
        target.mkdir(parents=True)
        (repository / "Cargo.toml").write_text("[workspace]\n")
        identity = {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t", "GIT_COMMITTER_NAME": "t",
                    "GIT_COMMITTER_EMAIL": "t"}
        with (
            mock.patch.multiple(compare, ROOT=repository, TARGET=target),
            mock.patch.dict(os.environ, identity),
        ):
            compare.output("git", "init", "--quiet")
            compare.output("git", "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-m", "t")
            with self.assertRaisesRegex(compare.Unavailable, "it has no Cargo.toml"):
                compare.build_library(compare.resolve("HEAD"), self.scratch / "log")

    def cargo_build(self, name):
        manifest = self.scratch / "Cargo.toml"
        manifest.write_text('[package]\nname = "tiny"\nversion = "0.0.0"\nedition = "2021"\n')
        (self.scratch / "Cargo.lock").write_text(
            'version = 3\n\n[[package]]\nname = "tiny"\nversion = "0.0.0"\n'
        )
        (self.scratch / "src").mkdir(exist_ok=True)
        (self.scratch / "src" / "main.rs").write_text("fn main() {}\n")
        return compare.cargo_build(self.scratch / "log", manifest, self.scratch / "out", name)

    def test_target_of_the_environment_is_ignored(self):
        with mock.patch.dict(os.environ, {"CARGO_BUILD_TARGET": "no-such-target"}):
            built = self.cargo_build("tiny")
        self.assertIsNotNone(built, (self.scratch / "log").read_text())
        self.assertEqual(subprocess.run([built], check=False).returncode, 0)

    def test_file_of_an_earlier_build_does_not_count(self):
        old = self.cargo_build("tiny").with_name("other")
        old.write_text("old")
        self.assertIsNone(self.cargo_build("other"))
        self.assertFalse(old.exists())


class Host(unittest.TestCase):
    """What happens with a bench_host that does not serve."""

    def measure(self, script):
        with tempfile.TemporaryDirectory() as scratch:
            host = Path(scratch) / "host"
            host.write_text(f"#!/bin/sh\n{script}\n")
            host.chmod(0o755)
            library = Path(scratch) / compare.LIBRARY
            return compare.measure(host, Path("true"), library, (0, ["fanout", "ADDR"]),
                                   Path(scratch) / "log")

    def test_abi_mismatch(self):
        missing = "symbol lookup error: bench_host: undefined symbol: SECoP_S_new"
        result = self.measure(f"echo '{missing}' >&2; exit 127")
        self.assertFalse(result["valid"])
        self.assertEqual(result["problem"], "ABI mismatch: the library has no SECoP_S_new")

    def test_early_exit(self):
        self.assertEqual(self.measure("exit 3")["problem"], "bench_host ended with exit code 3")


if __name__ == "__main__":
    unittest.main()
