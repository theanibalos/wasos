"""Compara los pares de GW02 con su padre y la calibración física de GW01."""
import argparse
import hashlib
from pathlib import Path
import runpy
from statistics import median

read_run = runpy.run_path(str(Path(__file__).with_name("check-gw01.py")))["read_run"]


def load(paths, size, seen):
    runs = []
    for path in paths:
        raw = path.read_text()
        samples = "\n".join(line for line in raw.splitlines() if line.startswith("GW01_SAMPLE "))
        digest = hashlib.sha256(samples.encode()).digest()
        if digest in seen or raw.count(f"Aurora: {size} bytes") != 2:
            raise ValueError(f"{path}: serie repetida o tamaño de Aurora incorrecto")
        seen.add(digest)
        runs.append(read_run(raw))
    if len(runs) < 5:
        raise ValueError("Se requieren cinco series por grupo")
    return runs


def delta(value, ref):
    pct = f"{100 * (value - ref) / ref:+.3f} %" if ref else "base cero"
    return f"{value - ref:+.3f} ({pct})"


def compare(root, driver, count):
    seen = set()
    prior = load(sorted(root.glob(f"gw01-{driver}-window*.log")), 5589, seen)
    groups = []
    for variant, size in (("base", 5589), ("candidate", 5610)):
        paths = [root / f"gw02-{driver}-{variant}-{i}.log" for i in range(1, count + 1)]
        groups.append(load(paths, size, seen))
    for case, title in (("gw01_presented_baseline", "sola"), ("gw01_saturation_attack", "saturación")):
        print(f"\n### {driver} · {title}\n")
        print("| Métrica | Candidata | Δ padre | Δ GW01 | Pares con aumento / descenso |")
        print("|---|---:|---:|---:|---:|")
        for key in prior[0][case]:
            old, base, current = [[x[case][key] for x in group] for group in [prior, *groups]]
            value = median(current)
            changes = [a - b for a, b in zip(current, base, strict=True)]
            up = sum(x > 0 for x in changes)
            down = sum(x < 0 for x in changes)
            print(f"| {key} | {value:.3f} | {delta(value, median(base))} | "
                  f"{delta(value, median(old))} | {up} / {down} |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--pairs", type=int, default=5)
    args = parser.parse_args()
    for gpu in ("radeon", "nvidia"):
        compare(args.root, gpu, args.pairs)
