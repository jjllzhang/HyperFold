#!/usr/bin/env python3
"""Run paired Goldilocks half-rate benchmarks and check each opening value."""
import argparse
import csv
import math
import random
import subprocess
from pathlib import Path
from statistics import median

ROOT = Path(__file__).resolve().parents[1]
MODES = ("hfc-legacy", "hfc-beep", "full-rs-beep")


def read(path):
    with path.open(newline="") as stream:
        return list(csv.DictReader(stream))


def write(path, rows):
    with path.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0].keys())
        writer.writeheader()
        writer.writerows(rows)


def run(args):
    ledger = {(r["code"], int(r["mu"]), int(r["r"])): r for r in read(args.queries)
              if r["field"] == "Goldilocks" and r["c"] == "2" and r["bottom"] == "RS"}
    order = random.Random(args.seed)
    args.out.mkdir(parents=True, exist_ok=True)
    with (args.out/"order.csv").open("w",newline="",buffering=1) as f:
        writer = csv.writer(f,lineterminator="\n")
        writer.writerow(("phase","mu","r","sample","mode","order_seed","prover_cpus","verify_cpu"))
        jobs = [("warmup",20,0,mode) for mode in order.sample(MODES,len(MODES))]
        for sample in (1,2,3):
            jobs.extend(("formal",args.mu,sample,mode) for mode in order.sample(MODES,len(MODES)))
        for phase,mu,sample,mode in jobs:
            dest = args.out/phase/str(sample)/mode
            dest.mkdir(parents=True,exist_ok=True)
            writer.writerow((phase,mu,args.r,sample,mode,args.seed,args.cpus,args.verify_cpu))
            command = ["taskset","-c",args.cpus,ROOT/"target/release/beep_bench",
                       "--mode",mode,"--mu",str(mu),"--r",str(args.r),
                       "--threads","32","--sample",str(sample),"--verify-reps","30",
                       "--verify-cpu",str(args.verify_cpu),"--out",dest]
            if mode != "hfc-legacy":
                mode_key = "hfc" if mode == "hfc-beep" else "full-rs"
                command.extend(("--queries", ledger[mode_key,mu,args.r]["beep_queries"]))
            with (dest/"run.log").open("w", buffering=1) as log:
                subprocess.run(command,stdout=log,stderr=subprocess.STDOUT,check=True)


def summarize(args):
    records, verifier = [], {}
    for sample in (1,2,3):
        values = []
        hfc_roots = []
        for mode in MODES:
            path = args.out/"formal"/str(sample)/mode
            row, = read(path/"run.csv")
            row["benchmark_mode"] = mode
            times = sorted(float(r["verify_ms"]) for r in read(path/"verify.csv"))
            assert len(times) == 30 and row["threads"] == "32" and int(row["sample"]) == sample
            assert int(row["commitment_bytes"]) + int(row["opening_bytes"]) == int(row["total_bytes"])
            row["verify_ms"] = median(times)
            row["verify_p95_ms"] = times[math.ceil(.95*len(times))-1]
            values.append((path/"value.bin").read_bytes())
            if mode.startswith("hfc-"):
                # Both commitment types begin with the fixed-width parameter ID and root.
                hfc_roots.append((path/"commitment.bin").read_bytes()[32:64])
            verifier.setdefault(mode,[]).extend(times)
            records.append(row)
        assert len(set(values)) == 1, sample
        assert hfc_roots[0] == hfc_roots[1], sample
    write(args.out/"samples.csv",records)
    summary = []
    for mode in MODES:
        rows = [r for r in records if r["benchmark_mode"] == mode]
        times = sorted(verifier[mode])
        cols = ("setup_ms","commit_ms","open_ms","prover_ms","serialize_ms",
                "commitment_bytes","opening_bytes","total_bytes","rss_kib")
        summary.append(dict(mode=mode,mu=rows[0]["mu"],r=rows[0]["r"],queries=rows[0]["queries"],
                            proofs=len(rows),verify_replays=len(times),verify_ms=median(times),
                            verify_p95_ms=times[math.ceil(.95*len(times))-1],
                            **{c:median(float(row[c]) for row in rows) for c in cols}))
    write(args.out/"summary.csv",summary)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=("run","summarize"))
    p.add_argument("--mu",type=int,default=26)
    p.add_argument("--r",type=int,default=8)
    p.add_argument("--cpus",default="32-63")
    p.add_argument("--verify-cpu",type=int,default=32)
    p.add_argument("--seed",type=int,default=601)
    p.add_argument("--queries",type=Path,default=ROOT/"results/beep/queries.csv")
    p.add_argument("--out",type=Path,required=True)
    args = p.parse_args()
    (run if args.action == "run" else summarize)(args)
