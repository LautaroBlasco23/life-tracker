#!/usr/bin/env python3
"""Aggregate several Go-vs-Rust `compare.json` runs into medians (stdlib only).

Usage:
    summarize.py --out-prefix /tmp/lifetracker-compare-medians/medians \\
        run1/compare.json run2/compare.json run3/compare.json

For every phase (`smoke`, `read-heavy`, `write-heavy`, `mixed-rhythms`, ...) the
script reports the median absolute value per backend (Go = baseline, Rust =
candidate) and the median of the per-run percentage deltas. It also carries the
failed-request / checks / threshold outcomes and the run IDs.

Nothing is estimated: an input is refused, and no output is written, when any
selected phase is not `status: ok`, has incomplete metrics, a non-zero exit
code, an unavailable resource sample, failed requests or failed checks. Use the
original per-run reports to investigate such a run; do not quote it.
"""

from __future__ import annotations

import argparse
import json
import statistics
import sys
from datetime import datetime, timezone
from pathlib import Path

SCHEMA_VERSION = 1
ROLES = ("baseline", "candidate")
ROLE_LABELS = {"baseline": "Go", "candidate": "Rust"}

# key, JSON path inside a comparison/phase block, display label, decimals
METRICS = (
    ("throughput_rps", ("throughput_rps",), "Throughput (req/s)", 2),
    ("latency_mean_ms", ("latency_ms", "mean"), "Latency mean (ms)", 3),
    ("latency_p95_ms", ("latency_ms", "p95"), "Latency p95 (ms)", 3),
    ("cpu_avg_pct", ("cpu_percent", "avg"), "CPU avg (%)", 2),
    ("memory_avg_mib", ("memory_mib", "avg"), "Memory avg (MiB)", 2),
)

# Metric paths inside `backends.<role>.phases.<phase>` used for completeness.
PHASE_METRIC_PATHS = (
    ("throughput_rps",),
    ("latency_ms", "mean"),
    ("latency_ms", "median"),
    ("latency_ms", "min"),
    ("latency_ms", "max"),
    ("latency_ms", "p90"),
    ("latency_ms", "p95"),
    ("latency_ms", "p99"),
    ("failed_request_rate",),
    ("checks_pass_rate",),
)


class Refused(Exception):
    """Raised when inputs cannot be aggregated honestly."""


def dig(obj, path: tuple, default=None):
    current = obj
    for key in path:
        if not isinstance(current, dict) or key not in current:
            return default
        current = current[key]
    return current


def is_number(value) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def load_run(path: Path) -> dict:
    try:
        with open(path, encoding="utf-8") as handle:
            data = json.load(handle)
    except OSError as error:
        raise Refused(f"{path}: cannot read input ({error})") from error
    except ValueError as error:
        raise Refused(f"{path}: invalid JSON ({error})") from error
    if not isinstance(data, dict):
        raise Refused(f"{path}: top-level JSON value is not an object")
    return data


def validate_run(path: Path, data: dict, errors: list[str]) -> None:
    def fail(message: str) -> None:
        errors.append(f"{path}: {message}")

    run_id = data.get("run_id")
    if not isinstance(run_id, str) or not run_id.strip():
        fail("missing run_id")
    if data.get("schema_version") != SCHEMA_VERSION:
        fail(f"unsupported schema_version {data.get('schema_version')!r}")

    configuration = data.get("configuration")
    if not isinstance(configuration, dict):
        fail("missing configuration block")
    workloads = configuration.get("workloads") if isinstance(configuration, dict) else None
    if not isinstance(workloads, list) or not workloads:
        fail("configuration.workloads is missing or empty")
        return

    comparison = data.get("comparison")
    backends = data.get("backends")
    if not isinstance(comparison, dict) or not comparison:
        fail("missing comparison block")
        return
    if not isinstance(backends, dict):
        fail("missing backends block")
        return

    if set(comparison) != set(workloads):
        fail(
            "comparison phases "
            f"{sorted(comparison)} do not match configuration.workloads {sorted(workloads)}"
        )

    for phase in workloads:
        if not isinstance(phase, str):
            fail(f"non-string workload name {phase!r}")
            continue
        block = comparison.get(phase)
        if not isinstance(block, dict):
            fail(f"{phase}: no comparison block")
            continue

        for role in ROLES:
            prefix = f"{phase}/{role}"
            phase_data = dig(backends, (role, "phases", phase))
            if not isinstance(phase_data, dict):
                fail(f"{prefix}: missing phase data")
                continue
            if phase_data.get("status") != "ok":
                fail(f"{prefix}: status is {phase_data.get('status')!r}, expected 'ok'")
            if phase_data.get("exit_code") != 0:
                fail(f"{prefix}: exit_code is {phase_data.get('exit_code')!r}, expected 0")
            for metric_path in PHASE_METRIC_PATHS:
                value = dig(phase_data, ("metrics",) + metric_path)
                if not is_number(value):
                    fail(f"{prefix}: metric {'/'.join(metric_path)} is {value!r}")
            if dig(phase_data, ("metrics", "failed_request_rate")) != 0:
                fail(
                    f"{prefix}: failed_request_rate is "
                    f"{dig(phase_data, ('metrics', 'failed_request_rate'))!r}, expected 0"
                )
            if dig(phase_data, ("metrics", "checks_pass_rate")) != 1:
                fail(
                    f"{prefix}: checks_pass_rate is "
                    f"{dig(phase_data, ('metrics', 'checks_pass_rate'))!r}, expected 1"
                )
            if phase_data.get("thresholds_passed") is not True:
                fail(f"{prefix}: a k6 threshold failed (thresholds_passed is not true)")
            resource = phase_data.get("resource")
            if not isinstance(resource, dict) or resource.get("available") is not True:
                fail(f"{prefix}: resource samples unavailable")
            else:
                if not is_number(dig(resource, ("cpu_percent", "avg"))):
                    fail(f"{prefix}: resource cpu_percent.avg is missing")
                if not is_number(dig(resource, ("memory_mib", "avg"))):
                    fail(f"{prefix}: resource memory_mib.avg is missing")

        for role in ROLES:
            if block.get("status", {}).get(role) != "ok":
                fail(f"{phase}/{role}: comparison status is {block.get('status', {}).get(role)!r}")
            if block.get("thresholds_passed", {}).get(role) is not True:
                fail(f"{phase}/{role}: comparison thresholds_passed is not true")
            for metric_key, metric_path, _, _ in METRICS:
                for field in ("baseline", "candidate", "delta_pct"):
                    value = dig(block, metric_path + (field,))
                    if not is_number(value):
                        fail(
                            f"{phase}/{role}: {metric_key}.{field} is {value!r}"
                        )


def phase_order(configuration: dict, phases) -> list[str]:
    declared = configuration.get("workloads") or []
    ordered = [phase for phase in declared if phase in phases]
    ordered.extend(sorted(phase for phase in phases if phase not in ordered))
    return ordered


def summarize(paths: list[Path]) -> dict:
    errors: list[str] = []
    runs = []
    for path in paths:
        data = load_run(path)
        validate_run(path, data, errors)
        runs.append((path, data))

    if len(paths) < 2:
        errors.append(
            f"got {len(paths)} input(s); medians need at least 2 runs (3+ recommended)"
        )
    if errors:
        raise Refused("\n".join(errors))

    configurations = [run[1]["configuration"] for run in runs]
    canonical = json.dumps(configurations[0], sort_keys=True)
    for path, data in runs[1:]:
        if json.dumps(data["configuration"], sort_keys=True) != canonical:
            errors.append(f"{path}: configuration differs from {paths[0]}; refusing to pool runs")
    if errors:
        raise Refused("\n".join(errors))

    configuration = configurations[0]
    comparison = runs[0][1]["comparison"]
    phases = phase_order(configuration, set(comparison))

    workloads = {}
    for phase in phases:
        metrics = {}
        for metric_key, metric_path, _, _ in METRICS:
            baseline_values = []
            candidate_values = []
            delta_values = []
            for _, data in runs:
                block = data["comparison"][phase]
                baseline_values.append(dig(block, metric_path + ("baseline",)))
                candidate_values.append(dig(block, metric_path + ("candidate",)))
                delta_values.append(dig(block, metric_path + ("delta_pct",)))
            metrics[metric_key] = {
                "baseline_median": statistics.median(baseline_values),
                "candidate_median": statistics.median(candidate_values),
                "delta_pct_median": statistics.median(delta_values),
                "baseline_values": baseline_values,
                "candidate_values": candidate_values,
                "delta_pct_values": delta_values,
            }

        outcomes = []
        for path, data in runs:
            for role in ROLES:
                phase_data = dig(data, ("backends", role, "phases", phase))
                outcomes.append(
                    {
                        "run_id": data["run_id"],
                        "role": role,
                        "status": phase_data["status"],
                        "failed_request_rate": dig(phase_data, ("metrics", "failed_request_rate")),
                        "checks_pass_rate": dig(phase_data, ("metrics", "checks_pass_rate")),
                        "failed_checks": dig(phase_data, ("checks", "failures")),
                        "checks_total": dig(phase_data, ("checks", "total")),
                        "thresholds_passed": phase_data["thresholds_passed"],
                        "resource_samples": dig(phase_data, ("resource", "samples")),
                    }
                )

        workloads[phase] = {
            "run_ids": [data["run_id"] for _, data in runs],
            "metrics": metrics,
            "outcomes": outcomes,
            "failed_request_rate_max": max(
                item["failed_request_rate"] for item in outcomes
            ),
            "checks_pass_rate_min": min(item["checks_pass_rate"] for item in outcomes),
            "failed_checks_total": sum(item["failed_checks"] or 0 for item in outcomes),
            "thresholds_passed_all": all(item["thresholds_passed"] for item in outcomes),
        }

    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "method": (
            "median of absolute per-run values per backend; median of per-run "
            "percentage deltas (candidate vs baseline); no imputation"
        ),
        "run_count": len(runs),
        "run_ids": [data["run_id"] for _, data in runs],
        "runs": [
            {
                "run_id": data["run_id"],
                "generated_at": data.get("generated_at"),
                "input": str(path),
                "baseline_commit": dig(data, ("backends", "baseline", "git", "short_commit")),
                "candidate_commit": dig(data, ("backends", "candidate", "git", "short_commit")),
            }
            for path, data in runs
        ],
        "configuration": configuration,
        "environment_hosts": [dig(data, ("environment", "host")) for _, data in runs],
        "workloads": workloads,
    }


def fmt(value: float, decimals: int = 2) -> str:
    return f"{value:.{decimals}f}"


def fmt_delta(value: float) -> str:
    return f"{value:+.2f}%"


def render_markdown(summary: dict) -> str:
    configuration = summary["configuration"]
    run_rows = "\n".join(
        f"| `{run['run_id']}` | {run.get('generated_at') or 'n/a'} |"
        f" `{run.get('baseline_commit') or 'n/a'}` | `{run.get('candidate_commit') or 'n/a'}` |"
        for run in summary["runs"]
    )

    latency_rows = []
    resource_rows = []
    for phase, data in summary["workloads"].items():
        cells = []
        for metric_key in ("throughput_rps", "latency_mean_ms", "latency_p95_ms"):
            metric = data["metrics"][metric_key]
            decimals = next(spec[3] for spec in METRICS if spec[0] == metric_key)
            cells.append(
                f"{fmt(metric['baseline_median'], decimals)} | "
                f"{fmt(metric['candidate_median'], decimals)} | "
                f"{fmt_delta(metric['delta_pct_median'])}"
            )
        latency_rows.append(f"| `{phase}` | " + " | ".join(cells) + " |")

        cells = []
        for metric_key in ("cpu_avg_pct", "memory_avg_mib"):
            metric = data["metrics"][metric_key]
            decimals = next(spec[3] for spec in METRICS if spec[0] == metric_key)
            cells.append(
                f"{fmt(metric['baseline_median'], decimals)} | "
                f"{fmt(metric['candidate_median'], decimals)} | "
                f"{fmt_delta(metric['delta_pct_median'])}"
            )
        resource_rows.append(f"| `{phase}` | " + " | ".join(cells) + " |")

    per_run_rows = []
    for phase, data in summary["workloads"].items():
        for metric_key in ("latency_p95_ms", "cpu_avg_pct"):
            values = data["metrics"][metric_key]["delta_pct_values"]
            per_run_rows.append(
                f"| `{phase}` | {metric_key} | "
                + " | ".join(fmt_delta(value) for value in values)
                + f" | {fmt_delta(data['metrics'][metric_key]['delta_pct_median'])} |"
            )

    per_run_header = ["Workload", "Metric"] + [
        f"`{run_id}`" for run_id in summary["run_ids"]
    ] + ["Median"]
    per_run_header_line = "| " + " | ".join(per_run_header) + " |"
    per_run_separator_line = "|" + "|".join("---" for _ in per_run_header) + "|"

    lines = [
        "# Go vs Rust — medians across runs",
        "",
        f"Generated {summary['generated_at']} from {summary['run_count']} comparison runs.",
        "Values are medians across runs; Δ is the median of the per-run percentage",
        "deltas (Rust vs Go). Positive Δ = higher in Rust (faster throughput, but also",
        "higher latency, CPU or memory).",
        "",
        "## Runs",
        "",
        "| Run ID | Generated | Go commit | Rust commit |",
        "|---|---|---|---|",
        run_rows,
        "",
        "## Settings",
        "",
        f"- Workloads: {', '.join(f'`{w}`' for w in configuration['workloads'])}",
        f"- Users: {configuration['users']}; read/write duration: "
        f"`{configuration['duration']}`; mixed duration: `{configuration['mixed_duration']}`",
        f"- Read rate: {configuration['read_rate']} req/s; write rate: "
        f"{configuration['write_rate']} req/s; mixed spike: {configuration['spike_vus']} VUs",
        f"- Warmup: {configuration['warmup_seconds']} s @ {configuration['warmup_rate']} req/s; "
        f"seed items per user: {configuration['seed_items']}",
        f"- k6: `{configuration['k6_image']}`",
        "",
        "## Throughput and latency",
        "",
        "| Workload | Throughput Go (req/s) | Rust | Δ | Mean Go (ms) | Rust | Δ | p95 Go (ms) | Rust | Δ |",
        "|---|---|---|---|---|---|---|---|---|---|",
        *latency_rows,
        "",
        "## API container resources",
        "",
        "`docker stats` for the API container only (100% = one core), sampled every 2–3 s.",
        "",
        "| Workload | CPU avg Go (%) | Rust | Δ | Memory avg Go (MiB) | Rust | Δ |",
        "|---|---|---|---|---|---|---|",
        *resource_rows,
        "",
        "## Per-run deltas (traceability)",
        "",
        per_run_header_line,
        per_run_separator_line,
        *per_run_rows,
        "",
        "## Outcomes",
        "",
    ]

    for phase, data in summary["workloads"].items():
        lines.append(
            f"- `{phase}`: {data['failed_checks_total']} failed check(s); "
            f"max failed-request rate {data['failed_request_rate_max']:.2%}; "
            f"min checks pass rate {data['checks_pass_rate_min']:.2%}; "
            f"all thresholds passed: {str(data['thresholds_passed_all']).lower()}"
        )

    lines.extend(
        [
            "",
            "Inputs were validated before aggregation: every selected phase is `status: ok`",
            "with exit code 0, complete metrics, available resource samples, zero failed",
            "requests and 100% checks. The script aborts instead of emitting partial values.",
            "",
            "Medians of a laptop-class host are directional, not a production guarantee:",
            "read p95 within noise means parity, not a win; a positive mixed p95 Δ is a",
            "regression. Compare only like workloads and only on this host.",
            "",
        ]
    )
    return "\n".join(lines)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        description="Aggregate compare.json runs into median values (stdlib only)."
    )
    parser.add_argument(
        "inputs",
        nargs="+",
        metavar="COMPARE_JSON",
        help="compare.json produced by loadtest/compare/report.py",
    )
    parser.add_argument(
        "--out-prefix",
        required=True,
        metavar="PREFIX",
        help="write PREFIX.json and PREFIX.md (directories are created)",
    )
    args = parser.parse_args(argv)

    paths = [Path(item) for item in args.inputs]
    try:
        summary = summarize(paths)
    except Refused as error:
        print("refusing to summarize:", file=sys.stderr)
        for line in str(error).splitlines():
            print(f"  {line}", file=sys.stderr)
        return 2

    prefix = Path(args.out_prefix)
    prefix.parent.mkdir(parents=True, exist_ok=True)
    json_path = prefix.with_suffix(".json") if prefix.suffix != ".json" else prefix
    md_path = json_path.with_suffix(".md")

    json_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    md_path.write_text(render_markdown(summary), encoding="utf-8")

    print(f"wrote {json_path}")
    print(f"wrote {md_path}")
    print(f"runs: {', '.join(summary['run_ids'])}")
    for phase, data in summary["workloads"].items():
        latency = data["metrics"]["latency_p95_ms"]
        cpu = data["metrics"]["cpu_avg_pct"]
        print(
            f"  {phase}: p95 {fmt_delta(latency['delta_pct_median'])}, "
            f"CPU {fmt_delta(cpu['delta_pct_median'])}, "
            f"failed {data['failed_request_rate_max']:.2%}, "
            f"checks {data['checks_pass_rate_min']:.2%}"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
