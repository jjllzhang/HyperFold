#!/usr/bin/env python3
"""Run or resume the 96-row HyperFold+BEEP matrix on a NUMA host."""
import argparse
import csv
import itertools
import subprocess
import time
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
GIB = 1 << 30
FIELDS = ("goldilocks", "m127")
BOTTOMS = ("qa", "rs")
MUS = (20, 22, 24, 26, 28, 30)
ARITIES = (4, 8)
INVERSE_RATES = (2, 4)


def read(path):
    with path.open(newline="") as f:
        return list(csv.DictReader(f))


@dataclass(frozen=True)
class Case:
    field: str
    bottom: str
    r: int
    c: int
    mu: int

    @property
    def name(self):
        return f"{self.field}-{self.bottom}-r{self.r}-c{self.c}-k{self.mu}"

    def rss_budget(self):
        """Reservation based on live encoding buffers, Merkle hashes and Open."""
        b = 8 if self.field == "goldilocks" else 16
        e = 24 if self.field == "goldilocks" else 32
        encoding = (1 + 4 * self.c) * b
        tree = (1 + 3 * self.c) * b + 64 * self.c / self.r
        fold = (1 + 2 * self.c) * b + 64 * self.c / self.r + 1.5 * e
        return int(1.05 * max(encoding, tree, fold) * (1 << self.mu) + GIB)


def available():
    for line in Path("/proc/meminfo").read_text().splitlines():
        if line.startswith("MemAvailable:"):
            return int(line.split()[1]) * 1024
    raise RuntimeError("missing Linux MemAvailable")


def cases():
    return [Case(*x) for x in itertools.product(FIELDS, BOTTOMS, ARITIES, INVERSE_RATES, MUS)]


def runs_for(case, reps_small, reps_large):
    return range(1, 1 + (reps_large if case.mu >= 28 else reps_small))


def location(out, case, sample):
    return out / ("warmup" if sample == 0 else "formal") / case.name / str(sample)


def ledger_index():
    return {
        Case(row["field"].strip().lower(), row["bottom"].lower().removesuffix("_units"), int(row["r"]), int(row["c"]), int(row["mu"])): row
        for row in read(ROOT/"results/beep/queries.csv") if row["code"] == "hfc"
    }


def run(args):
    ledger = ledger_index()
    selection = [x for x in cases() if x.mu in args.mus and x.field in args.fields]
    phases = [
        [(case,0) for case in selection if case.mu == 20 and not args.skip_warmup],
        [(case,sample) for case in selection for sample in runs_for(case,args.reps_small,args.reps_large)],
    ]
    args.out.mkdir(parents=True,exist_ok=True)
    log_path = args.out/"execution.csv"
    fresh = not log_path.exists()
    failed = []
    with log_path.open("a",newline="",buffering=1) as f:
        log = csv.writer(f,lineterminator="\n")
        if fresh:
            log.writerow(("event","case","sample","prover_cpus","verify_cpu","reserved_gib","elapsed_s","exit_code"))
        for jobs in phases:
            pending = [(c,s) for c,s in jobs if not (location(args.out,c,s)/"run.csv").exists()]
            pending.sort(key=lambda pair:(-pair[0].rss_budget(),pair[0].name,pair[1]))
            active = {}
            idle_since = time.monotonic()
            while pending or active:
                for cpus,(proc,stream,case,sample,start,cpu) in list(active.items()):
                    code = proc.poll()
                    if code is None:
                        continue
                    stream.close()
                    del active[cpus]
                    elapsed = time.monotonic()-start
                    log.writerow(("end",case.name,sample,cpus,cpu,case.rss_budget()/GIB,f"{elapsed:.3f}",code))
                    print(f"{case.name} sample={sample} exit={code} wall={elapsed:.1f}s",flush=True)
                    if code:
                        failed.append((case.name,sample,code))
                    idle_since = time.monotonic()

                for cpus in args.cpu_groups:
                    if cpus in active:
                        continue
                    reserved = sum(job[2].rss_budget() for job in active.values())
                    capacity = min(available()-args.reserve_gib*GIB,args.budget_gib*GIB-reserved)
                    candidate = next((i for i,(case,_) in enumerate(pending)
                                      if case.rss_budget() <= capacity),None)
                    if candidate is None:
                        continue
                    case,sample = pending.pop(candidate)
                    cpu = cpus.split(",")[0].split("-")[0]
                    dest = location(args.out,case,sample)
                    dest.mkdir(parents=True,exist_ok=True)
                    stream = (dest/"run.log").open("w",buffering=1)
                    command = [
                        "taskset","-c",cpus,ROOT/"target/release/beep_bench",
                        "--mode","hfc-beep","--field",case.field,"--bottom",case.bottom,
                        "--r",str(case.r),"--c",str(case.c),"--mu",str(case.mu),
                        "--sample",str(sample),"--threads","32","--verify-cpu",cpu,
                        "--verify-reps","30","--queries",ledger[case]["beep_queries"],"--out",dest,
                    ]
                    start = time.monotonic()
                    proc = subprocess.Popen(command,stdout=stream,stderr=subprocess.STDOUT)
                    active[cpus] = proc,stream,case,sample,start,cpu
                    log.writerow(("start",case.name,sample,cpus,cpu,case.rss_budget()/GIB,"",""))
                    idle_since = start
                if not active and pending and time.monotonic()-idle_since > args.resource_wait_sec:
                    raise SystemExit(f"memory unavailable for remaining runs: {[(c.name,s) for c,s in pending]}")
                if pending or active:
                    time.sleep(1)
    if failed:
        raise SystemExit(f"failed trials can be retried with the same command: {failed}")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, default=ROOT/"results/beep-matrix")
    p.add_argument("--mus", type=int, nargs="+", choices=MUS, default=MUS)
    p.add_argument("--fields", nargs="+", choices=FIELDS, default=FIELDS)
    p.add_argument("--cpu-groups", nargs="+", default=("0-31","32-63","64-95","96-127"))
    p.add_argument("--budget-gib", type=int, default=316)
    p.add_argument("--reserve-gib", type=int, default=24)
    p.add_argument("--resource-wait-sec", type=int, default=120)
    p.add_argument("--reps-small",type=int,default=3)
    p.add_argument("--reps-large",type=int,default=1)
    p.add_argument("--skip-warmup",action="store_true")
    args = p.parse_args()
    args.out = args.out.resolve()
    if min(args.reps_small,args.reps_large) < 1:
        p.error("positive sample counts required")
    run(args)
