"""Unit tests for exact HyperFold-BEEP parameter generation."""

import csv
import sys
import unittest
from collections import Counter
from fractions import Fraction
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_beep_params as gen

ROOT = Path(__file__).resolve().parents[2]


class BeepParamTests(unittest.TestCase):
    def test_counts_and_minimal_profile_distribution(self):
        csv_bytes, rust_bytes, rows = gen.generate_outputs(ROOT)
        self.assertEqual(len(rows), 288)
        min_rows = [r for r in rows if r["profile"] == "min"]
        mca_rows = [r for r in rows if r["profile"] == "mca"]
        self.assertEqual(len(min_rows), 144)
        self.assertEqual(len(mca_rows), 144)

        dist = Counter(
            (r["field"], int(r["extension_degree"]), int(r["fold_ood"]))
            for r in min_rows
        )
        self.assertEqual(
            dist,
            {
                ("Goldilocks", 2, 5): 61,
                ("Goldilocks", 3, 4): 11,
                ("M127", 1, 5): 54,
                ("M127", 2, 4): 18,
            },
        )
        mca_dist = Counter(
            (r["field"], int(r["extension_degree"]), int(r["fold_ood"]))
            for r in mca_rows
        )
        self.assertEqual(
            mca_dist,
            {
                ("Goldilocks", 3, 4): 72,
                ("M127", 2, 4): 72,
            },
        )
        self.assertEqual(csv_bytes, (ROOT / "data" / "beep-parameters.csv").read_bytes())
        self.assertEqual(rust_bytes, (ROOT / "src" / "beep_params.rs").read_bytes())

    def test_lexicographic_minimality_and_exact_bounds(self):
        for field_name in ("goldilocks", "m127"):
            src_path = ROOT / "data" / f"{field_name}-parameters.csv"
            with src_path.open(newline="") as src:
                for row in csv.DictReader(src):
                    chosen_csv, _ = gen.select_for_row(row, field_name, "min")
                    chosen_deg = int(chosen_csv["extension_degree"])
                    chosen_h = int(chosen_csv["fold_ood"])
                    beta = Fraction(chosen_csv["johnson_agreement_upper"])
                    q = int(chosen_csv["beep_queries"])
                    self.assertLessEqual(beta**q, gen.TARGET_QUERY)
                    self.assertGreaterEqual(float(chosen_csv["total_iop_bits"]), 100.0)
                    # Every smaller extension degree must fail up to h_fold = 8.
                    for smaller_deg in gen.FIELD_DEGREES[field_name]:
                        if smaller_deg >= chosen_deg:
                            break
                        for h in range(gen.MIN_FOLD_OOD, 9):
                            self.assertIsNone(
                                gen.evaluate_candidate(row, "min", smaller_deg, h),
                                (field_name, row["backend"], row["mu"], smaller_deg, h),
                            )
                    # Every smaller h_fold >= 4 at chosen_deg must fail.
                    for h in range(gen.MIN_FOLD_OOD, chosen_h):
                        self.assertIsNone(
                            gen.evaluate_candidate(row, "min", chosen_deg, h),
                            (field_name, row["backend"], row["mu"], chosen_deg, h),
                        )

    def test_checked_in_csv_matches_columns(self):
        with (ROOT / "data" / "beep-parameters.csv").open(newline="") as f:
            reader = csv.DictReader(f)
            self.assertEqual(reader.fieldnames, gen.CSV_COLUMNS)
            rows = list(reader)
        self.assertEqual(len(rows), 288)
        for row in rows:
            self.assertEqual(int(row["commit_ood"]), 2)
            self.assertGreaterEqual(int(row["fold_ood"]), 4)
            self.assertGreaterEqual(float(row["total_iop_bits"]), 100.0)
            self.assertGreaterEqual(float(row["query_bits"]), 102.0)


if __name__ == "__main__":
    unittest.main()
