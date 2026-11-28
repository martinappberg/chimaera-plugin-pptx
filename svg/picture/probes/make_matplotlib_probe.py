"""Writes 28-matplotlib.svg: a line plot with a legend and live text, as plotting code makes it.

python svg/picture/probes/make_matplotlib_probe.py   (writes next to this file)

svg.fonttype none keeps text as <text> so PowerPoint draws it with its own fonts; the fixed hashsalt and date
keep the file byte-stable across runs, so a re-run shows no diff unless matplotlib changed.
"""

import os

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402
import numpy as np  # noqa: E402

plt.rcParams.update({
    "svg.fonttype": "none",
    "svg.hashsalt": "svgpic-probe",
    "font.family": "sans-serif",
    "font.sans-serif": ["Arial", "Helvetica", "DejaVu Sans"],
    "font.size": 10,
})

x = np.linspace(0, 10, 60)
fig, ax = plt.subplots(figsize=(4, 3))  # 4:3 like every other probe, so all slides share one picture box
ax.plot(x, np.sin(x), label="sin x", color="#1f77b4", lw=2)
ax.plot(x, 0.6 * np.cos(1.5 * x), label="0.6 cos 1.5x", color="#ff7f0e", lw=2, ls="--")
ax.scatter(x[::6], np.sin(x[::6]), color="#2ca02c", zorder=3, s=18, label="samples")
ax.set_xlabel("time (s)")
ax.set_ylabel("signal")
ax.set_title("matplotlib", loc="left", fontsize=10)
ax.legend(loc="upper right", fontsize=8)
ax.grid(alpha=0.3)
fig.tight_layout()
out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "28-matplotlib.svg")
fig.savefig(out, metadata={"Date": None})
print("wrote", out, os.path.getsize(out), "bytes")
