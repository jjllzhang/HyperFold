#!/usr/bin/env python3
"""Validate and publish the BEEP matrix in HyperFold's result-table layout."""
import argparse
import csv
import hashlib
import math
from pathlib import Path
from statistics import mean, median

from bench_beep_matrix import (
    ARITIES, BOTTOMS, FIELDS, INVERSE_RATES, MUS, ROOT, Case, cases, ledger_index,
    location, read, runs_for,
)


def write(path, rows):
    if not rows:
        return
    with path.open("w", newline="") as f:
        writer = csv.DictWriter(f,lineterminator="\n",fieldnames=rows[0].keys())
        writer.writeheader()
        writer.writerows(rows)


def ship_parameters(ledger):
    destination = ROOT/"data"/"beep-parameters.csv"
    selected = [ledger[case] for case in cases()]
    assert len(selected) == 96
    assert all(float(row["total_iop_bits"]) >= 100 for row in selected)
    write(destination, selected)


def collect(args, ledger):
    history = {}
    for row in read(ROOT/"results/hyperfold.csv"):
        bottom, field = row["variant"].split("-")
        key = Case(field,bottom,int(row["r"]),int(row["c"]),int(row["k"]))
        history[key] = row

    summaries, trials, checks, missing = [], [], [], []
    statements = {}
    for case in cases():
        plan = ledger[case]
        old = history[case]
        assert plan["upstream_hfc_queries"] == old["queries"],case
        field = "Goldilocks" if case.field == "goldilocks" else "M127"
        measurements, verifications = [], []
        for sample in (0,*runs_for(case,args.reps_small,args.reps_large)):
            path = location(args.out,case,sample)
            if not (path/"run.csv").exists():
                if sample:
                    missing.append((case.name,sample))
                continue
            raw, = read(path/"run.csv")
            key = Case(raw["field"].lower(),raw["bottom"].lower(),int(raw["r"]),
                       int(raw["rate_inverse"]),int(raw["mu"]))
            assert key == case and raw["mode"] == "HfcBeep" and raw["threads"] == "32",path
            assert int(raw["sample"]) == sample and raw["queries"] == plan["beep_queries"],path
            assert int(raw["commitment_bytes"]) + int(raw["opening_bytes"]) == int(raw["total_bytes"])
            assert len((path/"commitment.bin").read_bytes()) == int(raw["commitment_bytes"])
            proof = (path/"proof.bin").read_bytes()
            assert len(proof) == int(raw["opening_bytes"])
            value = (path/"value.bin").read_bytes()
            statement = (case.field, case.mu, sample)
            assert statements.setdefault(statement, value) == value, path
            replays = read(path/"verify.csv")
            assert [int(row["repetition"]) for row in replays] == list(range(30))
            trial = dict(phase="warmup" if sample == 0 else "formal", **raw,
                         proof_sha256=hashlib.sha256(proof).hexdigest())
            trials.append(trial)
            for replay in replays:
                checks.append(dict(case=case.name,sample=sample,phase=trial["phase"],**replay))
            if sample:
                measurements.append(trial)
                verifications.extend(float(row["verify_ms"]) for row in replays)
        if not measurements:
            continue
        times = sorted(verifications)
        assert all(math.isfinite(x) and x > 0 for x in times),case
        avg = lambda col: mean(float(row[col]) for row in measurements)
        commit, opening = avg("commit_ms"), avg("proof_generation_ms")
        summaries.append(dict(
            variant=f"{case.bottom}-{case.field}",field=field,bottom=case.bottom.upper(),
            r=case.r,c=case.c,k=case.mu,samples=len(measurements),verify_replays=len(times),
            commit_ms=commit,open_ms=opening,prover_ms=commit+opening,
            claim_ms=avg("claim_ms"),prover_with_claim_ms=avg("prover_ms"),
            verify_ms=avg("native_verify_ms"),verify_wire_median_ms=median(times),
            verify_wire_p95_ms=times[math.ceil(.95*len(times))-1],
            proof_bytes=round(avg("total_bytes")),
            opening_bytes=round(avg("opening_bytes")),
            commitment_bytes=round(avg("commitment_bytes")),
            setup_ms=avg("setup_ms"),rss_gib=max(int(row["rss_kib"]) for row in measurements)/(1<<20),
            queries=int(plan["beep_queries"]),total_iop_bits_lower=float(plan["total_iop_bits"]),
            upstream_queries=int(old["queries"]),upstream_commit_ms=float(old["commit_ms"]),
            upstream_open_ms=float(old["open_ms"]),upstream_prover_ms=float(old["prover_ms"]),
            upstream_verify_ms=float(old["verify_ms"]),upstream_proof_bytes=int(old["proof_bytes"]),
        ))
    return summaries,trials,checks,missing


def report(summaries):
    peak = max(summaries, key=lambda row: row["rss_gib"])
    prover_ratios = [row["prover_ms"] / row["upstream_prover_ms"] for row in summaries]
    verify_faster = sum(row["verify_ms"] < row["upstream_verify_ms"] for row in summaries)
    lines = [
        "# HyperFold + BEEP Benchmark Results", "",
        "All 96 configurations use native 4- or 8-way HFC and four MLE OOD points per binary fold.",
        "Both QA and RS are bottom codes. See [BEEP protocol and query accounting](../BEEP-REPORT.md).",
        "", "## Setup and measurements", "",
        "- AMD EPYC 9754, 32 physical cores and 32 Rayon prover threads per process. Optimized native build. [Compiler, CPU flags and binary digest](beep-matrix/environment.txt)",
        "- Goldilocks cubic or M127 quadratic challenges, initial and recursive rates 1/2 or 1/4, and the specialized HFC matrices.",
        "- One small warmup per field, bottom code, arity and rate. Three fresh samples through 2²⁶ and one at 2²⁸ and 2³⁰. Large-size rows therefore report single observations.",
        f"- {sum(row['samples'] for row in summaries):,} formal proofs and {sum(row['verify_replays'] for row in summaries):,} formal wire verifier replays.",
        f"- Maximum process peak RSS was {peak['rss_gib']:.2f} GiB for {peak['field']} {peak['bottom']}, r={peak['r']}, rate 1/{peak['c']}, log₂ K={peak['k']}.",
        "- Commit, Open and native Verify are arithmetic means. They include dispatch to the 32-thread pool. Native Verify times the first typed verification for each proof. The upstream benchmark starts these timers inside its worker pool. The one-core Wire Verify figures include strict decoding and contain 30 hot replays per proof.",
        "- Open measures proof generation. The claimed MLE value has its own timer. Proof size is the arithmetic mean of serialized commitment plus opening bytes. Setup, disk I/O and memory are recorded separately.",
        "- The comparison columns use upstream revision `de2eace`. Different process launches and background load can affect latency comparisons. [Historical upstream CSV](hyperfold.csv)",
        "- Parameters target the interactive IOP plus commitment-binding budget. The ROM compilation and the public-seed model require separate analysis.",
        "",
        "[Parameters](../data/beep-parameters.csv) · [Summary CSV](hyperfold-beep.csv) · [Individual prover runs](beep-matrix/samples.csv) · [Single-core replay samples](beep-matrix/verifier.csv) · [Run order](beep-matrix/execution.csv)",
        "", "## Differences from the upstream results", "",
        f"Across the 96 configurations the median prover time was {median(prover_ratios):.3f}× the historical reference. Native Verify was faster in {verify_faster} configurations.", "",
        "Ranges cover all six sizes, both arities and both bottom codes within each field and rate. Negative values are reductions. The verifier comparison uses the typed API.", "",
        "| Field | Rate | Queries | Serialized proof | Prover | Native Verify |",
        "|---|---:|---:|---:|---:|---:|",
    ]
    for field in FIELDS:
        for c in INVERSE_RATES:
            group = [row for row in summaries if row["field"].lower() == field and row["c"] == c]
            changes = []
            for metric in ("queries", "proof_bytes", "prover_ms", "verify_ms"):
                delta = [100 * (row[metric] / row[f"upstream_{metric}"] - 1) for row in group]
                changes.append(f"{min(delta):+.1f}% to {max(delta):+.1f}%")
            lines.append(f"| {group[0]['field']} | 1/{c} | {' | '.join(changes)} |")
    lines += [
        "", "## Results", "",
    ]
    for field,bottom in (("goldilocks","qa"),("goldilocks","rs"),("m127","qa"),("m127","rs")):
        name = "Goldilocks" if field == "goldilocks" else "M127"
        lines += [
            f"### {bottom.upper()} — {name}", "",
            "| r | c | k | Queries old → BEEP | Commit (s) | Open (s) | Prover (s) | Verify (ms) | Wire Verify median / P95 (ms) | Proof (KiB) | Peak RSS (GiB) | Samples |",
            "|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
        ]
        for row in summaries:
            if row["variant"] != f"{bottom}-{field}":
                continue
            lines.append(
                f"| {row['r']} | {row['c']} | {row['k']} | {row['upstream_queries']} → {row['queries']} | "
                f"{row['commit_ms']/1000:.3f} | {row['open_ms']/1000:.3f} | {row['prover_ms']/1000:.3f} | "
                f"{row['verify_ms']:.3f} | {row['verify_wire_median_ms']:.3f} / {row['verify_wire_p95_ms']:.3f} | "
                f"{row['proof_bytes']/1024:.3f} | {row['rss_gib']:.2f} | {row['samples']} |"
            )
        lines.append("")
    (ROOT/"results/hyperfold-beep.md").write_text("\n".join(lines),encoding="utf-8")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out",type=Path,default=ROOT/"results/beep-matrix")
    p.add_argument("--reps-small",type=int,default=3)
    p.add_argument("--reps-large",type=int,default=1)
    p.add_argument("--parameters-only",action="store_true")
    p.add_argument("--allow-partial",action="store_true")
    args = p.parse_args()
    ledger = ledger_index()
    ship_parameters(ledger)
    if args.parameters_only:
        return
    summaries,trials,checks,missing = collect(args,ledger)
    if missing:
        print(f"Missing {len(missing)} formal trials, first 8: {missing[:8]}")
        if not args.allow_partial:
            raise SystemExit(1)
    write(args.out/"samples.csv",trials)
    write(args.out/"verifier.csv",checks)
    if missing:
        write(args.out/"partial-summary.csv",summaries)
    else:
        assert len(summaries) == 96
        write(ROOT/"results/hyperfold-beep.csv",summaries)
        report(summaries)
    print(f"{len(summaries)} configurations, {sum(row['phase']=='formal' for row in trials)} formal proofs")


if __name__ == "__main__":
    main()
