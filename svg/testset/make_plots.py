"""Write the five matplotlib plots of the SVG test set into plots/.

    python svg/testset/make_plots.py

The SVGs keep live text (svg.fonttype none), use a fixed svg.hashsalt and no date or creator metadata, and draw
synthetic data from a fixed seed, so the same matplotlib writes the same bytes. Text is Arial, mathtext included:
the converter measures label widths with Arial and every PowerPoint, LibreOffice and resvg here resolves it.
"""
from pathlib import Path

import matplotlib

matplotlib.use("svg")
import matplotlib.pyplot as plt  # noqa: E402
import numpy as np  # noqa: E402

OUT = Path(__file__).resolve().parent / "plots"
META = {"Date": None, "Creator": None}

plt.rcParams.update({
    "svg.fonttype": "none",
    "svg.hashsalt": "chimaera-svg-testset",
    "font.family": "Arial",
    "font.size": 10,
    "mathtext.fontset": "custom",
    "mathtext.rm": "Arial",
    "mathtext.it": "Arial:italic",
    "mathtext.bf": "Arial:bold",
    "axes.spines.top": False,
    "axes.spines.right": False,
})


def save(fig, name):
    fig.savefig(OUT / name, metadata=META)
    plt.close(fig)


def volcano(rng):
    # 1,500 points: enough to stress the shape count while keeping the file near 200 kB.
    n = 1500
    lfc = rng.normal(0, 1.2, n)
    p = 10 ** -(np.abs(lfc) * rng.gamma(1.6, 1.1, n))
    p = np.clip(p, 1e-30, 1)
    nl = -np.log10(p)
    up = (lfc > 1) & (nl > 2)
    down = (lfc < -1) & (nl > 2)
    rest = ~(up | down)
    fig, ax = plt.subplots(figsize=(6.4, 3.6))
    ax.scatter(lfc[rest], nl[rest], s=6, c="#B0B0B0", linewidths=0, label="n.s.")
    ax.scatter(lfc[up], nl[up], s=8, c="#D62728", linewidths=0, label="up (%d)" % up.sum())
    ax.scatter(lfc[down], nl[down], s=8, c="#1F77B4", linewidths=0, label="down (%d)" % down.sum())
    ax.axhline(2, color="#555555", lw=0.8, ls="--")
    for x in (-1, 1):
        ax.axvline(x, color="#555555", lw=0.8, ls="--")
    top = np.argsort(-nl * np.abs(lfc))[:6]
    for k, i in enumerate(top):
        ax.annotate("GENE%d" % (k + 1), (lfc[i], nl[i]), xytext=(4, 2), textcoords="offset points", fontsize=8)
    ax.set_xlabel("log$_2$ fold change")
    ax.set_ylabel("$-$log$_{10}$ p")
    ax.legend(frameon=False, fontsize=8, loc="upper left")
    fig.tight_layout()
    save(fig, "volcano.svg")


def kaplan_meier(rng):
    fig, ax = plt.subplots(figsize=(6.4, 3.6))
    for name, scale, col in (("Wild type", 30, "#1F77B4"), ("Knockout", 16, "#D62728")):
        t = np.sort(rng.exponential(scale, 60))
        censored = rng.random(60) < 0.2
        at_risk = np.arange(60, 0, -1)
        s = np.cumprod(np.where(censored, 1.0, 1 - 1 / at_risk))
        var = np.cumsum(np.where(censored, 0.0, 1 / (at_risk * np.maximum(at_risk - 1, 1))))
        se = s * np.sqrt(var)
        tt = np.concatenate([[0], t])
        ss = np.concatenate([[1], s])
        lo = np.concatenate([[1], np.clip(s - 1.96 * se, 0, 1)])
        hi = np.concatenate([[1], np.clip(s + 1.96 * se, 0, 1)])
        ax.step(tt, ss, where="post", color=col, lw=1.6, label=name)
        ax.fill_between(tt, lo, hi, step="post", color=col, alpha=0.18, linewidth=0)
        ax.plot(t[censored], s[censored], "|", color=col, ms=6, mew=1)
    ax.set_xlim(0, 100)
    ax.set_ylim(0, 1.02)
    ax.set_xlabel("Days after treatment")
    ax.set_ylabel("Survival probability")
    ax.legend(frameon=False, loc="upper right", title="Genotype")
    fig.tight_layout()
    save(fig, "kaplan-meier.svg")


def grouped_bars(rng):
    genes = ["TP53", "MYC", "EGFR", "KRAS", "PTEN", "BRCA1", "CDKN2A"]
    conds = (("Control", "#7F7F7F"), ("Drug A", "#2CA02C"), ("Drug B", "#9467BD"))
    x = np.arange(len(genes))
    w = 0.26
    fig, ax = plt.subplots(figsize=(6.4, 3.6))
    for k, (c, col) in enumerate(conds):
        m = rng.uniform(0.5, 3.0, len(genes))
        e = rng.uniform(0.1, 0.4, len(genes))
        ax.bar(x + (k - 1) * w, m, w, yerr=e, color=col, label=c, capsize=2.5, error_kw={"lw": 0.8})
    ax.set_xticks(x)
    ax.set_xticklabels(genes, rotation=45, ha="right")
    ax.set_ylabel("Relative expression")
    ax.legend(frameon=False, ncol=3, loc="upper left")
    fig.tight_layout()
    save(fig, "grouped-bars.svg")


def order_by_linkage(m):
    """Greedy nearest-neighbour ordering of rows by correlation (stands in for hierarchical clustering; no scipy)."""
    c = np.corrcoef(m)
    left = list(range(len(m)))
    order = [left.pop(int(np.argmax(c.sum(1))))]
    while left:
        j = max(left, key=lambda i: c[order[-1], i])
        left.remove(j)
        order.append(j)
    return order


def heatmap(rng):
    genes, samples = 30, 16
    base = rng.normal(0, 1, (genes, samples))
    base[:10, :8] += 2.0
    base[10:20, 8:] += 1.8
    base[20:, ::2] -= 1.5
    z = (base - base.mean(1, keepdims=True)) / base.std(1, keepdims=True)
    z = z[order_by_linkage(z)][:, order_by_linkage(z.T)]
    fig, ax = plt.subplots(figsize=(6.4, 3.6))
    im = ax.imshow(z.T, aspect="auto", cmap="RdBu_r", vmin=-2.5, vmax=2.5, interpolation="nearest")
    ax.set_yticks(range(samples))
    ax.set_yticklabels(["S%02d" % (i + 1) for i in range(samples)], fontsize=6)
    ax.set_xticks(range(genes))
    ax.set_xticklabels(["g%d" % (i + 1) for i in range(genes)], fontsize=6, rotation=90)
    ax.set_xlabel("Genes (clustered)")
    ax.set_ylabel("Samples")
    cb = fig.colorbar(im, ax=ax, fraction=0.04, pad=0.02)
    cb.set_label("z-score")
    fig.tight_layout()
    save(fig, "heatmap.svg")


def two_panel(rng):
    fig, (a, b) = plt.subplots(1, 2, figsize=(6.4, 3.6))
    dose = np.logspace(-3, 2, 30)
    for ec50, col in ((0.05, "#1F77B4"), (2.0, "#FF7F0E")):
        y = 1 / (1 + (ec50 / dose) ** 1.2) + rng.normal(0, 0.03, dose.size)
        a.semilogx(dose, y, "o-", ms=3, lw=1, color=col, label="EC$_{50}$ = %g $\\mu$M" % ec50)
    a.set_xlabel("Dose ($\\mu$M)")
    a.set_ylabel("Response ($\\Delta F/F_0$)")
    a.legend(frameon=False, fontsize=7, loc="upper left")
    a.set_title("a  Dose response", loc="left", fontsize=10, fontweight="bold")
    t = np.linspace(0, 10, 200)
    y = np.exp(-t / 3) * np.cos(2 * np.pi * t / 2.5)
    b.plot(t, y, color="#2CA02C", lw=1.4)
    b.set_xlabel("Time (s)")
    b.set_ylabel("$\\sigma^{2}$ / $\\sigma_{0}^{2}$")
    b.annotate("$\\tau$ = 3 s decay", xy=(2.5, np.exp(-2.5 / 3)), xytext=(4.5, 0.75),
               arrowprops={"arrowstyle": "->", "color": "#333333", "lw": 1})
    b.text(9.8, -0.85, "$\\alpha \\approx 10^{-2}$", ha="right", fontsize=9)
    b.set_title("b  Relaxation", loc="left", fontsize=10, fontweight="bold")
    fig.tight_layout()
    save(fig, "two-panel.svg")


def main():
    OUT.mkdir(exist_ok=True)
    volcano(np.random.default_rng(1))
    kaplan_meier(np.random.default_rng(2))
    grouped_bars(np.random.default_rng(3))
    heatmap(np.random.default_rng(4))
    two_panel(np.random.default_rng(5))


if __name__ == "__main__":
    main()
