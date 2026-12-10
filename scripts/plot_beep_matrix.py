#!/usr/bin/env python3
"""Plot BEEP measurements alongside the recorded HyperFold reference."""
import argparse
from pathlib import Path

from bench_beep_matrix import ROOT, read
from plot_results import COLORS, MARKERS, METRICS, MUS, STYLE, plt
from matplotlib.ticker import FixedLocator, LogFormatterMathtext, NullLocator


def plot(rows, output_dir):
    output_dir.mkdir(parents=True,exist_ok=True)
    metrics = tuple((metric,label) for metric,label in METRICS)
    for field in ("Goldilocks","M127"):
        for rate in (2,4):
            chosen = [row for row in rows if row["field"] == field and int(row["c"]) == rate]
            with plt.rc_context(STYLE):
                fig, axes = plt.subplots(2,2,figsize=(10,7.2))
                for ax,(metric,label) in zip(axes.flat,metrics):
                    divisor = 1024 if metric == "proof_bytes" else 1
                    for bottom in ("qa","rs"):
                        for arity in (4,8):
                            series = sorted((row for row in chosen
                                             if row["bottom"].lower() == bottom and int(row["r"]) == arity),
                                            key=lambda row:int(row["k"]))
                            x = [2**int(row["k"]) for row in series]
                            color,marker = COLORS[bottom],MARKERS[arity]
                            # Only compare the metrics that share the upstream accounting scope.
                            old_key = {
                                "verify_ms":"upstream_verify_ms",
                                "proof_bytes":"upstream_proof_bytes",
                            }.get(metric)
                            if old_key is not None:
                                old = [float(row[old_key])/divisor for row in series]
                                ax.plot(x,old,color=color,linestyle="--",marker=marker,
                                        markerfacecolor="none",alpha=.58,linewidth=1)
                            ax.plot(x,[float(row[metric])/divisor for row in series],
                                    color=color,marker=marker,linewidth=1.4,
                                    label=f"{bottom.upper()}, r={arity}")
                    ax.set_xscale("log",base=2)
                    ax.set_yscale("log")
                    ax.xaxis.set_major_locator(FixedLocator([2**mu for mu in MUS]))
                    ax.xaxis.set_major_formatter(LogFormatterMathtext(base=2))
                    ax.xaxis.set_minor_locator(NullLocator())
                    ax.set_xlabel("Polynomial size")
                    ax.set_ylabel(label)
                    ax.grid(True,which="major",color="#CBD3E2",linewidth=.55)
                    ax.set_axisbelow(True)
                name = f"HyperFold + BEEP · {field} · rate 1/{rate}"
                fig.suptitle(name,y=.982,fontsize=14)
                handles, labels = axes[0,0].get_legend_handles_labels()
                fig.legend(handles,labels,loc="upper center",bbox_to_anchor=(.5,.939),
                           ncol=4,frameon=False,fontsize=10)
                fig.text(.5,.873,"Dashed lines in the bottom panels show the recorded HyperFold reference.",
                         ha="center",fontsize=9)
                fig.subplots_adjust(left=.11,right=.975,bottom=.10,top=.821,wspace=.32,hspace=.38)
                stem = output_dir/f"hyperfold-beep-{field.lower()}-c{rate}"
                try:
                    fig.savefig(stem.with_suffix(".pdf"),metadata={"CreationDate":None,"ModDate":None})
                    fig.savefig(stem.with_suffix(".png"),dpi=240)
                finally:
                    plt.close(fig)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input",type=Path,default=ROOT/"results/hyperfold-beep.csv")
    parser.add_argument("--output-dir",type=Path,default=ROOT/"figures/beep")
    args = parser.parse_args()
    rows = read(args.input)
    assert len(rows) == 96, "a complete BEEP benchmark matrix is required"
    plot(rows,args.output_dir)
