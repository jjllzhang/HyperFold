#!/usr/bin/env python3
"""Compute HyperFold+BEEP interactive parameters with exact rational inequalities."""
import argparse
import csv
from fractions import Fraction
from math import isqrt, log2
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FOLD_OOD = 4
COMMIT_OOD = 2
SCALE = 1 << 48
SLACK = Fraction(1, 1 << 18)


def ceil(x):
    return -(-x.numerator // x.denominator)


def bits(x):
    return log2(x.denominator) - log2(x.numerator) if x else float("inf")


def agreement(delta):
    alpha = 1 - delta
    num = alpha.numerator * SCALE**2
    root = isqrt(num // alpha.denominator)
    root += root * root * alpha.denominator < num
    return Fraction(root, SCALE) + SLACK


def min_queries(base, budget):
    q = max(1, int(bits(budget)/bits(base)))
    while base**q > budget:
        q += 1
    while q > 1 and base**(q-1) <= budget:
        q -= 1
    return q


def model(row, pure_rs):
    mu, mu0, r, c, depth, degree = (
        int(row[k]) for k in ("mu", "mu0", "r", "c", "depth", "extension_degree")
    )
    nu = r.bit_length() - 1
    p = int(row["base_field_modulus"])
    field_order = p**degree
    top_rows = c << (mu-nu)
    delta = Fraction(c-1,c) + Fraction(1,top_rows) if pure_rs else Fraction(row["Delta_d_exact"])
    beta = agreement(delta)
    assert Fraction(0) < 1-beta < delta < Fraction(1)
    # Distance is also preserved by interleaving. This ceiling bounds lists
    # uniformly for every retained or virtual oracle and for weighted prefixes.
    cap = ceil(1/(beta**2-(1-delta)))
    binding = Fraction(cap*(cap-1),2) * Fraction(mu,field_order)**COMMIT_OOD + Fraction(cap,field_order)
    fold_ood = fold_alpha = batch = Fraction(0)
    for level in range(depth,0,-1):
        length = c << (mu0+(level-1)*nu)
        radius = ((1-beta)*length).__floor__()
        level_cap = ceil(1/(Fraction(length-radius,length)**2-(1-delta)))
        for step in range(nu):
            dim = mu0+level*nu-step-1
            fold_ood += Fraction((field_order*level_cap)**3,(radius+1)**2) * Fraction(dim,field_order)**FOLD_OOD
            fold_alpha += Fraction(radius+1+2*level_cap,field_order)
            batch += Fraction(level_cap,field_order)
    bad_setup = Fraction(0) if pure_rs else (
        Fraction(row["qa_failure_upper_exact"])+Fraction(row["hfc_failure_upper_exact"])
    )
    other = binding+fold_ood+fold_alpha+batch+bad_setup
    target = Fraction(1,1<<100)
    assert other < target, (row["mu"], row["backend"], other)
    q_min = min_queries(beta, target-other)
    # Match the upstream certificate's query component ceiling (2^-102).
    queries = max(q_min, min_queries(beta,Fraction(1,1<<102)))
    assert beta**queries + other <= target
    return dict(
        code="full-rs" if pure_rs else "hfc",
        field=row["base_field"], bottom=row["backend"], mu=mu, mu0=mu0, r=r, c=c,
        extension_degree=degree, fold_ood=FOLD_OOD, commit_ood=COMMIT_OOD,
        upstream_hfc_queries=row["queries"],
        beep_queries=queries, minimum_total100_queries=q_min,
        delta_min=str(delta), johnson_agreement_upper=str(beta),
        max_list_size=cap, setup_bits=f"{bits(bad_setup):.6f}",
        binding_bits=f"{bits(binding):.6f}", fold_ood_bits=f"{bits(fold_ood):.6f}",
        fold_alpha_bits=f"{bits(fold_alpha):.6f}", fold_batch_bits=f"{bits(batch):.6f}",
        query_bits=f"{bits(beta**queries):.6f}", total_iop_bits=f"{bits(beta**queries+other):.6f}",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    records = []
    for field in ("goldilocks", "m127"):
        with (ROOT/"data"/f"{field}-parameters.csv").open(newline="") as src:
            for row in csv.DictReader(src):
                records.append(model(row,False))
                if field == "goldilocks" and row["backend"] == "RS":
                    records.append(model(row,True))
    args.out.parent.mkdir(parents=True,exist_ok=True)
    with args.out.open("w",newline="") as out:
        table = csv.DictWriter(out,lineterminator="\n",fieldnames=records[0].keys())
        table.writeheader()
        table.writerows(records)


if __name__ == "__main__":
    main()
