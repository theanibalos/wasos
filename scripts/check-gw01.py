"""Verifica y resume las repeticiones de GW01 en una misma GPU física."""
import argparse
import hashlib
import math
from pathlib import Path
import re
from statistics import median


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def percentile(values, p):
    return sorted(values)[math.ceil(len(values) * p / 100) - 1]


def read_run(text):
    require("target/release/deps/gpu-" in text, "se requiere el perfil release")
    require("test result: ok. 2 passed; 0 failed; 0 ignored;" in text, "suite incompleta")
    blocks = text.split("test gw01::")[1:]
    require(len(blocks) == 2, "faltan casos o hay ejecuciones concatenadas")
    results = {}
    for block in blocks:
        name = block.split()[0]
        require(name in ("gw01_presented_baseline", "gw01_saturation_attack"), name)
        require(name not in results, "caso duplicado")
        headers = re.findall(r"^GW01 (.*)$", block, re.M)
        require(len(headers) == 2, "faltan contadores")
        fields = dict(item.split("=") for row in headers for item in row.split())
        attack = name == "gw01_saturation_attack"
        require(fields["window"] == "true", "ensayo sin ventana")
        require(fields["attack"] == str(attack).lower(), "escenario incorrecto")
        samples = [tuple(map(int, row.split())) for row in
                   re.findall(r"^GW01_SAMPLE (.*)$", block, re.M)]
        n = len(samples)
        require(n == int(fields["n"]) and 32 <= n <= 65536, "muestras incompletas")
        require(all(0 < step <= interval for interval, step in samples), "tiempo inválido")
        intervals, steps = zip(*samples)
        seconds = sum(intervals) / 1e9
        require(seconds >= 60, "duración insuficiente")
        require(abs(n / seconds - float(fields["frames_s"])) <= 0.0051, "frecuencia incoherente")
        metrics = {"FPS": n / seconds}
        for p in (50, 95, 99):
            ns = percentile(intervals, p)
            require(ns == int(fields[f"p{p}_ns"]), f"p{p} incoherente")
            metrics[f"p{p} (ms)"] = ns / 1e6
        metrics["Paso p95 (ms)"] = percentile(steps, 95) / 1e6
        for key in ("cpu_ticks", "rss_start_kib", "rss_end_kib", "peak_vram"):
            metrics[key] = int(fields[key])
            require(metrics[key] > 0, f"{key} vacío")
        results[name] = metrics
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="+", type=Path)
    args = parser.parse_args()
    runs, seen = [], set()
    for path in args.logs:
        try:
            raw = path.read_bytes()
            samples = b"\n".join(line for line in raw.splitlines() if line.startswith(b"GW01_SAMPLE "))
            digest = hashlib.sha256(samples).digest()
            require(digest not in seen, "ejecución repetida")
            seen.add(digest)
            runs.append(read_run(raw.decode()))
        except (ValueError, KeyError, OSError, IndexError) as error:
            parser.error(f"{path}: {error}")
    if len(runs) < 5:
        parser.error("se requieren al menos cinco ejecuciones independientes")
    print("| Métrica | Sola, mediana [mín., máx.] | Saturación, mediana [mín., máx.] |")
    print("|---|---:|---:|")
    names = ("gw01_presented_baseline", "gw01_saturation_attack")
    for metric in runs[0][names[0]]:
        cells = []
        for name in names:
            values = [run[name][metric] for run in runs]
            fmt = ".3f" if isinstance(values[0], float) else "g"
            cells.append(f"{median(values):{fmt}} [{min(values):{fmt}}, {max(values):{fmt}}]")
        print("|", metric, "|", " | ".join(cells), "|")


if __name__ == "__main__":
    main()
