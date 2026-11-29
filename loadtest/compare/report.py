#!/usr/bin/env python3
"""Aggregate k6 summaries + container stats into compare.json and compare.md.

Called by scripts/compare-backend-performance.sh after both backend runs.
Inputs (per phase, under <run-dir>/<label>/<phase>/):
    summary.json      k6 --summary-export (--summary-mode=full)
    exit_code         k6 process exit code (0 ok, 99 threshold failure)
    docker-stats.csv  `docker stats` samples: CPUPerc|MemUsage
    k6.log            captured stdout/stderr

Missing files are reported as `missing` / null. Nothing is estimated: every
unavailable metric stays null.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import re
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

SCHEMA_VERSION = 1

# summary key <-> public name
TREND_KEYS = {
    "mean": "avg",
    "median": "med",
    "min": "min",
    "max": "max",
    "p90": "p(90)",
    "p95": "p(95)",
    "p99": "p(99)",
}

STATUS_LABELS = {
    "ok": "ok",
    "threshold_failed": "threshold FAILED",
    "failed": "FAILED",
    "missing": "not run / missing",
}

MEM_UNITS = {
    "B": 1.0 / (1024 * 1024),
    "KiB": 1.0 / 1024,
    "MiB": 1.0,
    "GiB": 1024.0,
    "TiB": 1024.0 * 1024.0,
}

# Defensive: older/streamed `docker stats` output can contain screen refresh
# escapes. Strip them before parsing so the report never depends on TTY state.
ANSI_RE = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")


# --------------------------------------------------------------------------- #
# helpers
# --------------------------------------------------------------------------- #


def read_text(path: Path) -> str | None:
    try:
        return path.read_text(encoding="utf-8")
    except OSError:
        return None


def read_json(path: Path):
    try:
        with open(path, encoding="utf-8") as handle:
            return json.load(handle)
    except (OSError, ValueError):
        return None


def read_int(path: Path) -> int | None:
    raw = read_text(path)
    if raw is None:
        return None
    try:
        return int(raw.strip())
    except ValueError:
        return None


def number(value) -> float | None:
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        return float(value)
    return None


def nested(data, *keys, default=None):
    current = data
    for key in keys:
        if not isinstance(current, dict) or key not in current:
            return default
        current = current[key]
    return current


def pct_delta(base: float | None, cand: float | None) -> float | None:
    if base is None or cand is None or base == 0:
        return None
    return (cand - base) / base * 100.0


def summarize_values(values: list[float]) -> dict:
    if not values:
        return {"avg": None, "max": None}
    return {"avg": sum(values) / len(values), "max": max(values)}


def parse_docker_stats(path: Path) -> dict:
    raw = read_text(path)
    result = {
        "available": raw is not None,
        "samples": 0,
        "cpu_percent": {"avg": None, "max": None},
        "memory_mib": {"avg": None, "max": None},
    }
    if not raw:
        return result

    cpus: list[float] = []
    mems: list[float] = []
    for line in raw.splitlines():
        line = ANSI_RE.sub("", line)
        if "|" not in line:
            continue
        cpu_field, mem_field = line.split("|", 1)
        cpu_match = re.search(r"([\d.]+)\s*%", cpu_field)
        if cpu_match:
            cpus.append(float(cpu_match.group(1)))
        mem_match = re.search(r"([\d.]+)\s*([KMGTP]?i?B)", mem_field)
        if mem_match:
            unit = mem_match.group(2)
            mems.append(float(mem_match.group(1)) * MEM_UNITS.get(unit, 0.0))

    result["samples"] = max(len(cpus), len(mems))
    result["cpu_percent"] = summarize_values(cpus)
    result["memory_mib"] = summarize_values(mems)
    return result


def walk_checks(group) -> tuple[int, int]:
    """Return (failures, total) for every check in a k6 root_group tree."""
    if not isinstance(group, dict):
        return 0, 0
    failures = 0
    total = 0
    for check in (group.get("checks") or {}).values():
        if not isinstance(check, dict):
            continue
        passed = int(check.get("passes") or 0)
        failed = int(check.get("fails") or 0)
        failures += failed
        total += passed + failed
    for subgroup in (group.get("groups") or {}).values():
        sub_failures, sub_total = walk_checks(subgroup)
        failures += sub_failures
        total += sub_total
    return failures, total


def failed_thresholds(thresholds: dict) -> list[str]:
    failures = []
    for metric, expressions in thresholds.items():
        if not isinstance(expressions, dict):
            continue
        for expression, passed in expressions.items():
            if passed is False:
                failures.append(f"{metric}: {expression}")
    return failures


def git_info(repo: str | None) -> dict:
    info = {"commit": None, "short_commit": None, "branch": None, "dirty": None}
    if not repo:
        return info

    def git(*args: str) -> str | None:
        try:
            proc = subprocess.run(
                ["git", "-C", repo, *args],
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )
        except (OSError, subprocess.SubprocessError):
            return None
        if proc.returncode != 0:
            return None
        return proc.stdout.strip()

    info["commit"] = git("rev-parse", "HEAD")
    info["short_commit"] = git("rev-parse", "--short", "HEAD")
    info["branch"] = git("rev-parse", "--abbrev-ref", "HEAD")
    dirty = git("status", "--porcelain")
    info["dirty"] = None if dirty is None else bool(dirty)
    return info


def docker_server_version() -> str | None:
    try:
        proc = subprocess.run(
            ["docker", "version", "--format", "{{.Server.Version}}"],
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if proc.returncode != 0:
        return None
    return proc.stdout.strip() or None


def host_info() -> dict:
    memory_bytes = None
    try:
        with open("/proc/meminfo", encoding="utf-8") as handle:
            for line in handle:
                if line.startswith("MemTotal:"):
                    memory_bytes = int(line.split()[1]) * 1024
                    break
    except (OSError, ValueError, IndexError):
        memory_bytes = None
    return {
        "platform": platform.platform(),
        "machine": platform.machine(),
        "python": platform.python_version(),
        "cpus": os.cpu_count(),
        "memory_bytes": memory_bytes,
    }


# --------------------------------------------------------------------------- #
# extraction
# --------------------------------------------------------------------------- #


def extract_phase(phase_dir: Path) -> dict:
    summary = read_json(phase_dir / "summary.json")
    exit_code = read_int(phase_dir / "exit_code")

    result = {
        "status": "missing",
        "exit_code": exit_code,
        "summary_file": str(phase_dir / "summary.json") if (phase_dir / "summary.json").exists() else None,
        "log_file": str(phase_dir / "k6.log") if (phase_dir / "k6.log").exists() else None,
        "metrics": {
            "http_reqs_count": None,
            "throughput_rps": None,
            "latency_ms": {name: None for name in TREND_KEYS},
            "failed_request_rate": None,
            "checks_pass_rate": None,
        },
        "checks": {"failures": None, "total": None},
        "thresholds": {},
        "thresholds_passed": None,
        "failed_thresholds": [],
        "resource": parse_docker_stats(phase_dir / "docker-stats.csv"),
    }

    if summary is None:
        if exit_code is not None:
            result["status"] = "failed"
        return result

    if exit_code == 0:
        result["status"] = "ok"
    elif exit_code == 99:
        result["status"] = "threshold_failed"
    elif exit_code is None:
        # Summary exists but the exit code was not recorded: still usable data.
        result["status"] = "ok"
    else:
        result["status"] = "failed"

    metrics = summary.get("metrics") or {}
    duration = metrics.get("http_req_duration") or {}
    failed = metrics.get("http_req_failed") or {}
    requests = metrics.get("http_reqs") or {}
    checks = metrics.get("checks") or {}

    result["metrics"] = {
        "http_reqs_count": number(requests.get("count")),
        "throughput_rps": number(requests.get("rate")),
        "latency_ms": {name: number(duration.get(source)) for name, source in TREND_KEYS.items()},
        "failed_request_rate": number(failed.get("value")),
        "checks_pass_rate": number(checks.get("value")),
    }

    check_failures, check_total = walk_checks(summary.get("root_group"))
    result["checks"] = {
        "failures": check_failures if check_total else None,
        "total": check_total if check_total else None,
    }

    thresholds: dict[str, dict[str, bool]] = {}
    for metric_name, metric in metrics.items():
        if not isinstance(metric, dict):
            continue
        definitions = metric.get("thresholds")
        if isinstance(definitions, dict) and definitions:
            # k6's --summary-export serializes threshold results INVERTED:
            # `true` means the threshold expression was crossed (failed).
            # Normalize here so `true` always means "passed" in our output.
            thresholds[metric_name] = {key: not bool(value) for key, value in definitions.items()}
    result["thresholds"] = thresholds
    result["thresholds_passed"] = (
        all(all(expressions.values()) for expressions in thresholds.values()) if thresholds else None
    )
    result["failed_thresholds"] = failed_thresholds(thresholds)
    return result


def collect_backend(
    label: str,
    repo: str | None,
    out_dir: Path,
    workloads: list[str],
) -> dict:
    build_seconds = read_int(out_dir / "build_seconds")
    phases = {workload: extract_phase(out_dir / workload) for workload in workloads}

    present = [p for p in phases.values() if p["status"] != "missing"]
    if not present:
        status = "missing"
    elif all(p["status"] == "ok" for p in present):
        status = "ok"
    elif any(p["status"] == "failed" for p in present):
        status = "failed"
    else:
        status = "threshold_failed"

    return {
        "label": label,
        "repo": repo,
        "git": git_info(repo),
        "build_seconds": build_seconds,
        "status": status,
        "phases": phases,
    }


def compare_phase(baseline: dict, candidate: dict) -> dict:
    comparison: dict = {
        "status": {
            "baseline": baseline["status"],
            "candidate": candidate["status"],
        },
        "thresholds_passed": {
            "baseline": baseline.get("thresholds_passed"),
            "candidate": candidate.get("thresholds_passed"),
        },
    }

    for key in ("throughput_rps", "failed_request_rate", "checks_pass_rate", "http_reqs_count"):
        base = baseline["metrics"].get(key)
        cand = candidate["metrics"].get(key)
        comparison[key] = {
            "baseline": base,
            "candidate": cand,
            "delta_pct": pct_delta(base, cand),
        }

    latency = {}
    for name in TREND_KEYS:
        base = baseline["metrics"]["latency_ms"].get(name)
        cand = candidate["metrics"]["latency_ms"].get(name)
        latency[name] = {
            "baseline": base,
            "candidate": cand,
            "delta_pct": pct_delta(base, cand),
        }
    comparison["latency_ms"] = latency

    for resource in ("cpu_percent", "memory_mib"):
        base_stats = baseline.get("resource") or {}
        cand_stats = candidate.get("resource") or {}
        comparison[resource] = {
            "avg": {
                "baseline": nested(base_stats, resource, "avg"),
                "candidate": nested(cand_stats, resource, "avg"),
                "delta_pct": pct_delta(
                    nested(base_stats, resource, "avg"),
                    nested(cand_stats, resource, "avg"),
                ),
            },
            "max": {
                "baseline": nested(base_stats, resource, "max"),
                "candidate": nested(cand_stats, resource, "max"),
                "delta_pct": pct_delta(
                    nested(base_stats, resource, "max"),
                    nested(cand_stats, resource, "max"),
                ),
            },
        }

    comparison["resource_samples"] = {
        "baseline": nested(baseline, "resource", "samples"),
        "candidate": nested(candidate, "resource", "samples"),
    }
    return comparison


# --------------------------------------------------------------------------- #
# markdown rendering
# --------------------------------------------------------------------------- #


def fmt(value, digits: int = 2, suffix: str = "") -> str:
    if value is None:
        return "n/a"
    if isinstance(value, float):
        return f"{value:,.{digits}f}{suffix}"
    return f"{value}{suffix}"


def fmt_rate(value) -> str:
    if value is None:
        return "n/a"
    return f"{value * 100:.3f}%"


def fmt_delta(value) -> str:
    if value is None:
        return "n/a"
    return f"{value:+.1f}%"


def status_text(status: str) -> str:
    return STATUS_LABELS.get(status, status)


def render_phase_table(comparison: dict) -> list[str]:
    lines = [
        "| Metric | baseline | candidate | Δ (candidate vs baseline) |",
        "|---|---:|---:|---:|",
        f"| Run status | {status_text(comparison['status']['baseline'])} "
        f"| {status_text(comparison['status']['candidate'])} | |",
    ]

    def row(label: str, key: str, formatter, *, delta: bool = True) -> None:
        entry = comparison.get(key) or {}
        lines.append(
            f"| {label} | {formatter(entry.get('baseline'))} "
            f"| {formatter(entry.get('candidate'))} "
            f"| {fmt_delta(entry.get('delta_pct')) if delta else ''} |"
        )

    row("Throughput (req/s)", "throughput_rps", lambda v: fmt(v, 2))
    for name, label in (
        ("mean", "Latency mean (ms)"),
        ("median", "Latency median (ms)"),
        ("p90", "Latency p90 (ms)"),
        ("p95", "Latency p95 (ms)"),
        ("p99", "Latency p99 (ms)"),
    ):
        entry = comparison["latency_ms"].get(name) or {}
        lines.append(
            f"| {label} | {fmt(entry.get('baseline'), 2)} "
            f"| {fmt(entry.get('candidate'), 2)} "
            f"| {fmt_delta(entry.get('delta_pct'))} |"
        )
    row("Failed request rate", "failed_request_rate", fmt_rate)
    row("Checks pass rate", "checks_pass_rate", fmt_rate)
    row("Requests (count)", "http_reqs_count", lambda v: fmt(v, 0))

    for resource, label in (("cpu_percent", "API CPU"), ("memory_mib", "API memory")):
        entry = comparison.get(resource) or {}
        for stat in ("avg", "max"):
            values = entry.get(stat) or {}
            suffix = "%" if resource == "cpu_percent" else " MiB"
            lines.append(
                f"| {label} {stat} | {fmt(values.get('baseline'), 1, suffix)} "
                f"| {fmt(values.get('candidate'), 1, suffix)} "
                f"| {fmt_delta(values.get('delta_pct'))} |"
            )

    samples = comparison.get("resource_samples") or {}
    lines.append(
        f"| Resource samples | {fmt(samples.get('baseline'), 0)} "
        f"| {fmt(samples.get('candidate'), 0)} | |"
    )
    return lines


def render_markdown(report: dict) -> str:
    config = report["configuration"]
    environment = report["environment"]
    baseline = report["backends"]["baseline"]
    candidate = report["backends"]["candidate"]
    lines: list[str] = []

    lines.append("# Go baseline vs Rust candidate — performance comparison")
    lines.append("")
    lines.append(f"- Run ID: `{report['run_id']}`")
    lines.append(f"- Generated: {report['generated_at']}")
    lines.append(f"- k6 image: `{config['k6_image']}`")
    lines.append(f"- Baseline: `{baseline['repo']}` ({baseline['git']['short_commit'] or 'unknown commit'}"
                 f"{', dirty' if baseline['git']['dirty'] else ''})")
    lines.append(f"- Candidate: `{candidate['repo']}` ({candidate['git']['short_commit'] or 'unknown commit'}"
                 f"{', dirty' if candidate['git']['dirty'] else ''})")
    lines.append("")
    lines.append("## Configuration")
    lines.append("")
    lines.append("| Setting | Value |")
    lines.append("|---|---|")
    lines.append(f"| Workloads | {', '.join(config['workloads'])} |")
    lines.append(f"| Users (pool size) | {config['users']} |")
    lines.append(f"| Workload duration | {config['duration']} |")
    lines.append(f"| Mixed-rhythms duration | {config['mixed_duration']} |")
    lines.append(f"| Read rate | {config['read_rate']} req/s |")
    lines.append(f"| Write rate | {config['write_rate']} req/s |")
    lines.append(f"| Spike VUs | {config['spike_vus']} |")
    lines.append(f"| Warmup | {config['warmup_seconds']}s @ {config['warmup_rate']} req/s |")
    lines.append(f"| Seed items/user | {config['seed_items']} |")
    lines.append(f"| Baseline build | {fmt(baseline['build_seconds'], 0, ' s')} |")
    lines.append(f"| Candidate build | {fmt(candidate['build_seconds'], 0, ' s')} |")
    lines.append("")
    lines.append("## Environment")
    lines.append("")
    lines.append("| Item | Value |")
    lines.append("|---|---|")
    lines.append(f"| Host | {environment['host']['platform']} / {environment['host']['machine']} |")
    lines.append(f"| CPUs | {environment['host']['cpus']} |")
    lines.append(f"| Memory | {fmt(environment['host']['memory_bytes'], 0, ' bytes')} |")
    lines.append(f"| Docker server | {environment.get('docker_server') or 'unknown'} |")
    lines.append("")
    lines.append("## Results")
    lines.append("")

    lines.append("| Workload | Baseline | Candidate | Baseline req/s | Candidate req/s | Baseline p95 | Candidate p95 |")
    lines.append("|---|---|---|---:|---:|---:|---:|")
    for workload in config["workloads"]:
        comparison = report["comparison"][workload]
        phase = comparison
        lines.append(
            f"| {workload} | {status_text(phase['status']['baseline'])} "
            f"| {status_text(phase['status']['candidate'])} "
            f"| {fmt((phase.get('throughput_rps') or {}).get('baseline'), 2)} "
            f"| {fmt((phase.get('throughput_rps') or {}).get('candidate'), 2)} "
            f"| {fmt((phase['latency_ms'].get('p95') or {}).get('baseline'), 2)} "
            f"| {fmt((phase['latency_ms'].get('p95') or {}).get('candidate'), 2)} |"
        )
    lines.append("")

    for workload in config["workloads"]:
        comparison = report["comparison"][workload]
        lines.append(f"### {workload}")
        lines.append("")
        lines.extend(render_phase_table(comparison))
        lines.append("")

        base_phase = baseline["phases"][workload]
        cand_phase = candidate["phases"][workload]
        failures = []
        for label, phase in (("baseline", base_phase), ("candidate", cand_phase)):
            for name in phase.get("failed_thresholds") or []:
                failures.append(f"{label}: {name}")
        if failures:
            lines.append("Failed k6 thresholds:")
            for failure in failures:
                lines.append(f"- {failure}")
            lines.append("")

        for label, phase in (("baseline", base_phase), ("candidate", cand_phase)):
            failed_checks = nested(phase, "checks", "failures")
            if failed_checks:
                lines.append(
                    f"- {label}: {failed_checks} check failure(s) "
                    f"(see `{label}/{workload}/k6.log`), status `{phase['status']}`."
                )
        if any(nested(p, "checks", "failures") for p in (base_phase, cand_phase)):
            lines.append("")

        if base_phase["status"] in ("missing", "failed") or cand_phase["status"] in ("missing", "failed"):
            lines.append("> A run for this workload is missing or failed. Metrics for it are `n/a` and")
            lines.append("> were **not** estimated. Inspect the phase directories before drawing conclusions.")
            lines.append("")

    warnings = report.get("warnings") or []
    if warnings:
        lines.append("## Warnings")
        lines.append("")
        for warning in warnings:
            lines.append(f"- {warning}")
        lines.append("")

    lines.append("## Interpretation rules")
    lines.append("")
    lines.append("- Only compare like workloads: `read-heavy` against `read-heavy`, never across phases.")
    lines.append("- Both runs must come from the same host, sequentially, with release builds and no other")
    lines.append("  compose stack running. The script records these inputs but cannot enforce machine load.")
    lines.append("- Fresh databases and a deterministic seed make dataset shapes comparable; exact row")
    lines.append("  counts are equal only when provisioning and seeding succeeded (status `ok`).")
    lines.append("- `failed_request_rate` is k6's `http_req_failed` rate; nonzero values make latency")
    lines.append("  percentiles misleading (fast 4xx/5xx responses), so read it before the percentiles.")
    lines.append("- CPU% is `docker stats` for the API container only (100% = one core), sampled")
    lines.append("  every few seconds. It excludes PostgreSQL/MongoDB and the k6 container.")
    lines.append("- Run the comparison 3+ times and compare medians of runs if differences are small.")
    lines.append("")
    lines.append("## Reproduce")
    lines.append("")
    lines.append("```bash")
    lines.append(report["repro_command"] or "# (repro command not recorded)")
    lines.append("```")
    lines.append("")
    return "\n".join(lines) + "\n"


# --------------------------------------------------------------------------- #
# main
# --------------------------------------------------------------------------- #


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run-dir", required=True)
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--baseline-label", default="baseline")
    parser.add_argument("--candidate-label", default="candidate")
    parser.add_argument("--baseline-dir", default="")
    parser.add_argument("--candidate-dir", default="")
    parser.add_argument("--workloads", required=True)
    parser.add_argument("--k6-image", required=True)
    parser.add_argument("--users", type=int, required=True)
    parser.add_argument("--duration", required=True)
    parser.add_argument("--mixed-duration", required=True)
    parser.add_argument("--read-rate", type=int, required=True)
    parser.add_argument("--write-rate", type=int, required=True)
    parser.add_argument("--spike-vus", type=int, required=True)
    parser.add_argument("--warmup-seconds", type=int, required=True)
    parser.add_argument("--warmup-rate", type=int, required=True)
    parser.add_argument("--seed-items", type=int, required=True)
    parser.add_argument("--other-projects", default="")
    parser.add_argument("--repro-command", default="")
    parser.add_argument("--out-json", default="")
    parser.add_argument("--out-md", default="")
    args = parser.parse_args()

    run_dir = Path(args.run_dir).resolve()
    workloads = args.workloads.split()
    if not workloads:
        print("error: --workloads is empty", file=sys.stderr)
        return 2

    labels = {"baseline": args.baseline_label, "candidate": args.candidate_label}
    repo_dirs = {
        "baseline": args.baseline_dir or None,
        "candidate": args.candidate_dir or None,
    }
    backends = {
        role: collect_backend(labels[role], repo_dirs[role], run_dir / role, workloads)
        for role in ("baseline", "candidate")
    }

    comparison = {
        workload: compare_phase(
            backends["baseline"]["phases"][workload],
            backends["candidate"]["phases"][workload],
        )
        for workload in workloads
    }

    warnings = []
    warnings_text = read_text(run_dir / "warnings.txt")
    if warnings_text:
        warnings.extend(line.strip() for line in warnings_text.splitlines() if line.strip())

    for workload in workloads:
        for role in ("baseline", "candidate"):
            phase = backends[role]["phases"][workload]
            if phase["status"] == "missing":
                warnings.append(f"{labels[role]}/{workload}: no k6 summary (phase not run or aborted).")
            elif phase["status"] == "failed":
                warnings.append(f"{labels[role]}/{workload}: k6 failed (exit {phase['exit_code']}); metrics may be partial.")

    # The harness may already have written the same note to warnings.txt.
    deduped = []
    seen = set()
    for warning in warnings:
        if warning in seen:
            continue
        seen.add(warning)
        deduped.append(warning)
    warnings = deduped

    report = {
        "schema_version": SCHEMA_VERSION,
        "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "run_id": args.run_id,
        "configuration": {
            "workloads": workloads,
            "users": args.users,
            "duration": args.duration,
            "mixed_duration": args.mixed_duration,
            "read_rate": args.read_rate,
            "write_rate": args.write_rate,
            "spike_vus": args.spike_vus,
            "warmup_seconds": args.warmup_seconds,
            "warmup_rate": args.warmup_rate,
            "seed_items": args.seed_items,
            "k6_image": args.k6_image,
        },
        "environment": {
            "host": host_info(),
            "docker_server": docker_server_version(),
            "other_compose_projects": [p for p in args.other_projects.split(",") if p],
        },
        "backends": backends,
        "comparison": comparison,
        "thresholds_semantics": "true = threshold passed; false = threshold crossed (failed)",
        "warnings": warnings,
        "repro_command": args.repro_command,
    }

    out_json = Path(args.out_json).resolve() if args.out_json else run_dir / "compare.json"
    out_md = Path(args.out_md).resolve() if args.out_md else run_dir / "compare.md"
    out_json.parent.mkdir(parents=True, exist_ok=True)
    out_md.parent.mkdir(parents=True, exist_ok=True)

    out_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    out_md.write_text(render_markdown(report), encoding="utf-8")

    print(f"wrote {out_json}")
    print(f"wrote {out_md}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
