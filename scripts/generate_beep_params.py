#!/usr/bin/env python3
"""Generate exact HyperFold-BEEP interactive IOP parameters and Rust tables.

Computes both profiles from data/{goldilocks,m127}-parameters.csv using exact
rational arithmetic matching Appendix B (Theorem 9 and p. 69) of the paper:

- ``min``: Lexicographically minimize challenge extension degree first
  (Goldilocks: 2 then 3; M127: 1 then 2), then minimize ``h_fold >= 4``.
- ``mca``: Use the non-BEEP MCA challenge extension fields (Goldilocks: 3;
  M127: 2) with ``h_fold = 4``.
"""
import argparse
import csv
import io
from fractions import Fraction
from math import isqrt, log2
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
COMMIT_OOD = 2
MIN_FOLD_OOD = 4
MAX_FOLD_OOD_SEARCH = 16
SCALE = 1 << 48
SLACK = Fraction(1, 1 << 18)
TARGET_TOTAL = Fraction(1, 1 << 100)
TARGET_QUERY = Fraction(1, 1 << 102)

CSV_COLUMNS = [
    "profile",
    "field",
    "bottom",
    "mu",
    "mu0",
    "r",
    "c",
    "extension_degree",
    "commit_ood",
    "fold_ood",
    "upstream_hfc_queries",
    "beep_queries",
    "minimum_total100_queries",
    "delta_min",
    "johnson_agreement_upper",
    "max_list_size",
    "setup_bits",
    "binding_bits",
    "init_bits",
    "fold_ood_bits",
    "fold_alpha_bits",
    "fold_batch_bits",
    "query_bits",
    "total_iop_bits",
    "max_single_round_rbr_bits",
]

FIELD_DEGREES = {
    "goldilocks": (2, 3),
    "m127": (1, 2),
}


def ceil_frac(x: Fraction) -> int:
    return -(-x.numerator // x.denominator)


def bits_lower(x: Fraction) -> float:
    return log2(x.denominator) - log2(x.numerator) if x else float("inf")


def agreement_upper(delta: Fraction) -> Fraction:
    alpha = 1 - delta
    num = alpha.numerator * SCALE * SCALE
    root = isqrt(num // alpha.denominator)
    if root * root * alpha.denominator < num:
        root += 1
    return Fraction(root, SCALE) + SLACK


def min_queries(base: Fraction, budget: Fraction) -> int:
    q = max(1, int(bits_lower(budget) / bits_lower(base)))
    while base**q > budget:
        q += 1
    while q > 1 and base ** (q - 1) <= budget:
        q -= 1
    return q


def evaluate_candidate(row: dict[str, str], profile: str, degree: int, fold_ood: int):
    mu, mu0, r, c, depth = (int(row[k]) for k in ("mu", "mu0", "r", "c", "depth"))
    nu = r.bit_length() - 1
    p = int(row["base_field_modulus"])
    q_ext = p**degree
    delta = Fraction(row["Delta_d_exact"])
    beta = agreement_upper(delta)
    if not (Fraction(0) < 1 - beta < delta < Fraction(1)):
        raise ValueError(f"invalid Johnson parameter for {row['base_field']} mu={mu}")

    cap = ceil_frac(1 / (beta * beta - (1 - delta)))
    binding = Fraction(cap * (cap - 1), 2) * Fraction(mu, q_ext) ** COMMIT_OOD
    init_err = Fraction(cap, q_ext)

    fold_ood_err = Fraction(0)
    fold_alpha_err = Fraction(0)
    fold_batch_err = Fraction(0)
    max_single_round = init_err

    for level in range(depth, 0, -1):
        length = c << (mu0 + (level - 1) * nu)
        e_i = ((1 - beta) * length).__floor__()
        level_cap = ceil_frac(1 / (Fraction(length - e_i, length) ** 2 - (1 - delta)))
        denom = (e_i + 2) * (e_i + 1)
        for step in range(nu):
            dim = mu0 + level * nu - step - 1
            e_ood = Fraction((q_ext * level_cap) ** 3, denom) * Fraction(dim, q_ext) ** fold_ood
            e_fold = Fraction(e_i + 1 + 2 * level_cap, q_ext)
            e_batch = Fraction(level_cap, q_ext)
            fold_ood_err += e_ood
            fold_alpha_err += e_fold
            fold_batch_err += e_batch
            if e_ood > max_single_round:
                max_single_round = e_ood
            if e_fold > max_single_round:
                max_single_round = e_fold
            if e_batch > max_single_round:
                max_single_round = e_batch

    bad_setup = Fraction(row["qa_failure_upper_exact"]) + Fraction(row["hfc_failure_upper_exact"])
    other = binding + init_err + fold_ood_err + fold_alpha_err + fold_batch_err + bad_setup
    if other >= TARGET_TOTAL:
        return None

    q_min = min_queries(beta, TARGET_TOTAL - other)
    queries = max(q_min, min_queries(beta, TARGET_QUERY))
    query_err = beta**queries
    total = query_err + other
    if not (query_err <= TARGET_QUERY and total <= TARGET_TOTAL):
        raise ValueError("exact soundness check failed")
    if query_err > max_single_round:
        max_single_round = query_err

    csv_row = {
        "profile": profile,
        "field": row["base_field"],
        "bottom": row["backend"],
        "mu": str(mu),
        "mu0": str(mu0),
        "r": str(r),
        "c": str(c),
        "extension_degree": str(degree),
        "commit_ood": str(COMMIT_OOD),
        "fold_ood": str(fold_ood),
        "upstream_hfc_queries": str(int(row["queries"])),
        "beep_queries": str(queries),
        "minimum_total100_queries": str(q_min),
        "delta_min": str(delta),
        "johnson_agreement_upper": str(beta),
        "max_list_size": str(cap),
        "setup_bits": f"{bits_lower(bad_setup):.6f}",
        "binding_bits": f"{bits_lower(binding):.6f}",
        "init_bits": f"{bits_lower(init_err):.6f}",
        "fold_ood_bits": f"{bits_lower(fold_ood_err):.6f}",
        "fold_alpha_bits": f"{bits_lower(fold_alpha_err):.6f}",
        "fold_batch_bits": f"{bits_lower(fold_batch_err):.6f}",
        "query_bits": f"{bits_lower(query_err):.6f}",
        "total_iop_bits": f"{bits_lower(total):.6f}",
        "max_single_round_rbr_bits": f"{bits_lower(max_single_round):.6f}",
    }
    backend_rs = "BaseCodeKind::Rs" if row["backend"] == "RS" else "BaseCodeKind::Qa"
    field_rs = "BaseFieldKind::" + row["base_field"]
    rust_entry = (
        "    BeepConfig { "
        f"base: HyperFoldConfig {{ base_field: {field_rs}, backend: {backend_rs}, "
        f"mu: {mu}, mu0: {mu0}, r: {r}, c: {c}, extension_degree: {degree}, "
        f"num_queries: {queries}, d0_lower: {int(row['d0_lower'])}, "
        f"b0_lower: {int(row['b0_lower'])}, td_upper: {int(row['td'])}, "
        f"eta_num: {SLACK.numerator}, eta_den: {SLACK.denominator}, certified: false }}, "
        f"fold_ood: {fold_ood}, commit_ood: {COMMIT_OOD}, certified: true }},"
    )
    return csv_row, rust_entry


def select_for_row(row: dict[str, str], field_name: str, profile: str):
    degrees = FIELD_DEGREES[field_name]
    if profile == "mca":
        res = evaluate_candidate(row, profile, degrees[-1], MIN_FOLD_OOD)
        if res is None:
            raise ValueError(f"MCA profile infeasible for {field_name} {row['backend']} mu={row['mu']}")
        return res
    if profile == "min":
        for degree in degrees:
            for fold_ood in range(MIN_FOLD_OOD, MAX_FOLD_OOD_SEARCH + 1):
                res = evaluate_candidate(row, profile, degree, fold_ood)
                if res is not None:
                    return res
        raise ValueError(f"Minimal profile infeasible for {field_name} {row['backend']} mu={row['mu']}")
    raise ValueError(f"unknown profile: {profile}")


def generate_outputs(root: Path = ROOT):
    csv_rows = []
    rust_min = []
    rust_mca = []
    for profile, bucket in (("min", rust_min), ("mca", rust_mca)):
        for field_name in ("goldilocks", "m127"):
            src_path = root / "data" / f"{field_name}-parameters.csv"
            with src_path.open(newline="") as src:
                rows = list(csv.DictReader(src))
            if len(rows) != 72:
                raise ValueError(f"{src_path}: expected 72 rows, got {len(rows)}")
            for row in rows:
                csv_row, rust_entry = select_for_row(row, field_name, profile)
                csv_rows.append(csv_row)
                bucket.append(rust_entry)

    buf = io.StringIO(newline="")
    writer = csv.DictWriter(buf, fieldnames=CSV_COLUMNS, lineterminator="\n")
    writer.writeheader()
    writer.writerows(csv_rows)
    csv_bytes = buf.getvalue().encode("utf-8")

    rust_text = (
        "// Generated by scripts/generate_beep_params.py from exact v4 official CSV. Do not hand-edit.\n"
        "pub const BEEP_MINIMAL_CONFIGS: &[BeepConfig] = &[\n"
        + "\n".join(rust_min)
        + "\n];\n"
        "pub const BEEP_MCA_CONFIGS: &[BeepConfig] = &[\n"
        + "\n".join(rust_mca)
        + "\n];\n"
    )
    return csv_bytes, rust_text.encode("utf-8"), csv_rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="verify checked-in data/beep-parameters.csv and src/beep_params.rs match",
    )
    args = parser.parse_args()
    csv_bytes, rust_bytes, csv_rows = generate_outputs(ROOT)
    csv_path = ROOT / "data" / "beep-parameters.csv"
    rust_path = ROOT / "src" / "beep_params.rs"
    if args.check:
        if not csv_path.exists() or csv_path.read_bytes() != csv_bytes:
            raise SystemExit(f"out of date: {csv_path}")
        if not rust_path.exists() or rust_path.read_bytes() != rust_bytes:
            raise SystemExit(f"out of date: {rust_path}")
        print(f"Verified {len(csv_rows)} HyperFold-BEEP parameter rows.")
        return
    csv_path.write_bytes(csv_bytes)
    rust_path.write_bytes(rust_bytes)
    print(f"Wrote {len(csv_rows)} HyperFold-BEEP parameter rows to {csv_path} and {rust_path}.")


if __name__ == "__main__":
    main()
