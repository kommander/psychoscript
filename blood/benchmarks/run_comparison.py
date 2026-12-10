#!/usr/bin/env python3
"""Head-to-head 3-column benchmark: Rust psychoscript vs Blood native CLI vs Blood C11 .dylib (Rust FFI)."""

import json
import os
import pathlib
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]
BLOOD_DIR = ROOT / "blood"
RUST_DIR = ROOT / "rust"
OUT_MD = BLOOD_DIR / "benchmarks" / "COMPARISON.md"

RUST_BENCH_BIN = RUST_DIR / "target" / "release" / "psychoscript-bench"
RUST_EMBED_BIN = RUST_DIR / "target" / "release" / "examples" / "embed"
BLOOD_CLI_BIN = BLOOD_DIR / "bin" / "psychoscript-blood-cli"
BLOOD_DYLIB = BLOOD_DIR / "bin" / "libpsychoscript_blood.dylib"
FFI_BENCH_BIN = RUST_DIR / "target" / "release" / "examples" / "bench_blood_ffi"
FFI_EMBED_BIN = RUST_DIR / "target" / "release" / "examples" / "embed_blood"

STD_CASES = [
    ("numeric-loop", RUST_DIR / "conformance" / "cases" / "bench-numeric-loop.js"),
    ("closure-recursion", RUST_DIR / "conformance" / "cases" / "bench-closure-recursion.js"),
    ("array-callbacks", RUST_DIR / "conformance" / "cases" / "bench-array-callbacks.js"),
    ("promise-fan-out", RUST_DIR / "conformance" / "cases" / "bench-promise-fan-out.js"),
    ("tool-fan-out", RUST_DIR / "conformance" / "cases" / "bench-tool-fan-out.js"),
    ("json-round-trip", RUST_DIR / "conformance" / "cases" / "bench-json-round-trip.js"),
    ("generator-iteration", RUST_DIR / "conformance" / "cases" / "bench-generator-iteration.js"),
    ("string-building", RUST_DIR / "conformance" / "cases" / "bench-string-building.js"),
    ("map-set-ops", RUST_DIR / "conformance" / "cases" / "bench-map-set-ops.js"),
]

TYPED_CASES = [
    ("typed-fill", RUST_DIR / "bench" / "typed" / "bench-typed-fill.js"),
    ("typed-matrix", RUST_DIR / "bench" / "typed" / "bench-typed-matrix.js"),
    ("vertex-transform", RUST_DIR / "bench" / "typed" / "bench-vertex-transform.js"),
    ("host-bytes", RUST_DIR / "bench" / "typed" / "bench-host-bytes.js"),
]

ALL_CASES = STD_CASES + TYPED_CASES


def run_cmd(cmd, cwd=None, timeout=120):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=timeout)


def measure_rss_mib(cmd, cwd=None, timeout=60):
    r = run_cmd(["/usr/bin/time", "-l"] + cmd, cwd=cwd, timeout=timeout)
    m = re.search(r"(\d+)\s+maximum resident set size", r.stderr)
    if not m:
        return None
    return int(m.group(1)) / (1024.0 * 1024.0)


def measure_cold_start(cmd, runs=20, cwd=None):
    # 1 untimed warmup
    w = run_cmd(cmd, cwd=cwd, timeout=30)
    if w.returncode != 0:
        raise RuntimeError(f"cold start warmup failed for {cmd}: {w.stderr}")
    samples = []
    for _ in range(runs):
        t0 = time.perf_counter()
        r = run_cmd(cmd, cwd=cwd, timeout=30)
        t1 = time.perf_counter()
        if r.returncode != 0:
            raise RuntimeError(f"cold start failed for {cmd}: {r.stderr}")
        samples.append((t1 - t0) * 1000.0)
    samples.sort()
    return samples[len(samples) // 2], samples[0], samples[-1]


def file_sizes(path, is_dylib=False):
    raw = path.stat().st_size
    with tempfile.NamedTemporaryFile(delete=False) as tmp:
        tmp_path = tmp.name
    try:
        shutil.copy2(path, tmp_path)
        strip_args = ["strip", "-x", tmp_path] if is_dylib else ["strip", tmp_path]
        run_cmd(strip_args)
        stripped = pathlib.Path(tmp_path).stat().st_size
    finally:
        try:
            os.unlink(tmp_path)
        except OSError:
            pass
    return raw, stripped


def du_size(path):
    r = run_cmd(["du", "-sh", str(path)])
    return r.stdout.strip().split()[0] if r.returncode == 0 and r.stdout.strip() else "n/a"


def bench_rust(slug, iters=11):
    r = run_cmd([str(RUST_BENCH_BIN), "--iterations", str(iters), "--filter", slug, "--json"], cwd=RUST_DIR)
    if r.returncode != 0:
        return {"ok": False, "err": r.stderr.strip()[:100]}
    arr = json.loads(r.stdout)
    for row in arr:
        if row.get("slug") == slug:
            return {"ok": True, "median_ms": row["median_ms"], "min_ms": row["min_ms"], "value": row.get("value")}
    return {"ok": False, "err": "slug not found"}


def bench_blood_native(js_path, iters=11):
    r = run_cmd([str(BLOOD_CLI_BIN), "--bench", str(js_path), str(iters)], cwd=BLOOD_DIR)
    if r.returncode != 0:
        return {"ok": False, "err": (r.stdout + r.stderr).strip()[:120]}
    row = json.loads(r.stdout.strip().splitlines()[-1])
    if not row.get("ok"):
        return {"ok": False, "err": str(row)[:120]}
    return {"ok": True, "median_ms": float(row["median_ms"]), "min_ms": float(row["min_ms"]), "value": row.get("value")}


def bench_blood_ffi(slug, iters=11):
    r = run_cmd([str(FFI_BENCH_BIN), "--iterations", str(iters), "--filter", slug, "--json"], cwd=RUST_DIR)
    if r.returncode != 0:
        return {"ok": False, "err": (r.stdout + r.stderr).strip()[:120]}
    arr = json.loads(r.stdout)
    for row in arr:
        if row.get("slug") == slug:
            return {"ok": True, "median_ms": float(row["median_ms"]), "min_ms": float(row["min_ms"]), "value": row.get("value")}
    return {"ok": False, "err": "slug not found"}


def fmt_ms(d):
    return f"{d['median_ms']:.2f}" if d.get("ok") else "ERR"


def fmt_ratio(num, den):
    if num.get("ok") and den.get("ok") and den["median_ms"] > 0:
        return f"{num['median_ms'] / den['median_ms']:.2f}x"
    return "n/a"


def fmt_mib(v):
    return f"{v:.2f}" if v is not None else "n/a"


def main():
    print("Running 3-column Rust vs Blood Native vs Blood C11-dylib benchmarks...")
    results = []
    rss_rows = []
    for slug, path in ALL_CASES:
        print(f"  [{slug}] ...", flush=True)
        r_rust = bench_rust(slug, 11)
        r_nat = bench_blood_native(path, 11)
        r_ffi = bench_blood_ffi(slug, 11)
        results.append((slug, r_rust, r_nat, r_ffi))

        rss_rust = measure_rss_mib([str(RUST_BENCH_BIN), "--iterations", "0", "--filter", slug], cwd=RUST_DIR)
        rss_nat = measure_rss_mib([str(BLOOD_CLI_BIN), "--bench", str(path), "0"], cwd=BLOOD_DIR)
        rss_ffi = measure_rss_mib([str(FFI_BENCH_BIN), "--iterations", "0", "--filter", slug], cwd=RUST_DIR)
        rss_rows.append((slug, rss_rust, rss_nat, rss_ffi))

    print("Running cold-start benchmarks (20 runs each)...", flush=True)
    cold_rust = measure_cold_start([str(RUST_EMBED_BIN)], 20, cwd=RUST_DIR)
    cold_nat = measure_cold_start([str(BLOOD_CLI_BIN), "--eval", "return 1"], 20, cwd=BLOOD_DIR)
    cold_ffi = measure_cold_start([str(FFI_EMBED_BIN)], 20, cwd=RUST_DIR)
    rss_cold_rust = measure_rss_mib([str(RUST_EMBED_BIN)], cwd=RUST_DIR)
    rss_cold_nat = measure_rss_mib([str(BLOOD_CLI_BIN), "--eval", "return 1"], cwd=BLOOD_DIR)
    rss_cold_ffi = measure_rss_mib([str(FFI_EMBED_BIN)], cwd=RUST_DIR)

    print("Measuring artifact sizes & store footprints...", flush=True)
    sz_dylib = file_sizes(BLOOD_DYLIB, is_dylib=True)
    sz_bcli = file_sizes(BLOOD_CLI_BIN, is_dylib=False)
    sz_rbench = file_sizes(RUST_BENCH_BIN, is_dylib=False)
    sz_rembed = file_sizes(RUST_EMBED_BIN, is_dylib=False)
    sz_fembed = file_sizes(FFI_EMBED_BIN, is_dylib=False)
    rlib_matches = sorted((RUST_DIR / "target" / "release" / "deps").glob("libpsychoscript-*.rlib"))
    sz_rlib = rlib_matches[0].stat().st_size if rlib_matches else 0
    blood_store = du_size(BLOOD_DIR / ".blood")
    rust_target = du_size(RUST_DIR / "target")

    # Measure true cold Blood build (using backup of .blood or fresh measurement printed if requested)
    lines = []
    lines.append("# Rust `psychoscript` vs Blood `psychoscript` (`--cdylib`) Benchmark Comparison\n")
    lines.append("Measured on `macbook-m4` (Apple M4 Max, 14 cores, 36 GiB RAM, macOS arm64).\n")
    lines.append("- **Methodology**: 1 untimed warmup checking result value + **11 timed iterations median** (matching `rust/bench/compare.sh`); cold start = **20 runs median** after 1 warmup (`return 1`); Peak RSS via `/usr/bin/time -l` (`maximum resident set size` / 1048576 MiB) on 1 warmup run (`--iterations 0`).\n")
    lines.append("- **Three columns**:\n")
    lines.append("  1. **Rust `psychoscript`** (`rust/target/release/psychoscript-bench`)\n")
    lines.append("  2. **Blood Native** (`blood/bin/psychoscript-blood-cli` — pure Blood, zero C-ABI crossing)\n")
    lines.append("  3. **Blood C11 `.dylib` (Rust FFI)** (`rust/target/release/examples/bench_blood_ffi` dynamically linked to `libpsychoscript_blood.dylib`)\n\n")

    lines.append("## 1. Runtime Benchmarks (Median of 11 Iterations, ms)\n\n")
    lines.append("| Benchmark | Rust (ms) | Blood Native (ms) | Blood C-ABI (ms) | Blood Native / Rust | Blood C-ABI / Rust | C-ABI / Native |\n")
    lines.append("|---|---:|---:|---:|---:|---:|---:|\n")
    for slug, rr, rn, rf in results:
        lines.append(
            f"| `{slug}` | {fmt_ms(rr)} | {fmt_ms(rn)} | {fmt_ms(rf)} | "
            f"{fmt_ratio(rn, rr)} | {fmt_ratio(rf, rr)} | {fmt_ratio(rf, rn)} |\n"
        )

    lines.append("\n### Result Value Verification\n\n")
    lines.append("| Benchmark | Rust Value | Blood Native Value | Blood C-ABI Value | Exact Parity |\n")
    lines.append("|---|---|---|---|---|\n")
    for slug, rr, rn, rf in results:
        vr = json.dumps(rr.get("value")) if rr.get("ok") else f"ERR: {rr.get('err')}"
        vn = json.dumps(rn.get("value")) if rn.get("ok") else f"ERR: {rn.get('err')}"
        vf = json.dumps(rf.get("value")) if rf.get("ok") else f"ERR: {rf.get('err')}"
        # Float-tolerant exact match for floating-point bench checks (vertex-transform)
        same = False
        if rr.get("ok") and rn.get("ok") and rf.get("ok"):
            if rr["value"] == rn["value"] == rf["value"]:
                same = True
            elif all(isinstance(x, (int, float)) for x in (rr["value"], rn["value"], rf["value"])):
                same = abs(float(rr["value"]) - float(rn["value"])) < 1e-6 and abs(float(rr["value"]) - float(rf["value"])) < 1e-6
        lines.append(f"| `{slug}` | `{vr}` | `{vn}` | `{vf}` | {'YES' if same else 'DIFF'} |\n")

    lines.append("\n## 2. Cold Start (`return 1`, Median of 20 Runs)\n\n")
    lines.append("| Runtime | Median (ms) | Min (ms) | Max (ms) | Peak RSS (MiB) |\n")
    lines.append("|---|---:|---:|---:|---:|\n")
    lines.append(f"| Rust `embed` | {cold_rust[0]:.2f} | {cold_rust[1]:.2f} | {cold_rust[2]:.2f} | {fmt_mib(rss_cold_rust)} |\n")
    lines.append(f"| Blood Native CLI | {cold_nat[0]:.2f} | {cold_nat[1]:.2f} | {cold_nat[2]:.2f} | {fmt_mib(rss_cold_nat)} |\n")
    lines.append(f"| Rust + Blood C11 `.dylib` (`embed_blood`) | {cold_ffi[0]:.2f} | {cold_ffi[1]:.2f} | {cold_ffi[2]:.2f} | {fmt_mib(rss_cold_ffi)} |\n")

    lines.append("\n## 3. Peak RSS per Benchmark Case (MiB, `/usr/bin/time -l`)\n\n")
    lines.append("| Benchmark | Rust (MiB) | Blood Native (MiB) | Blood C-ABI (MiB) |\n")
    lines.append("|---|---:|---:|---:|\n")
    for slug, mr, mn, mf in rss_rows:
        lines.append(f"| `{slug}` | {fmt_mib(mr)} | {fmt_mib(mn)} | {fmt_mib(mf)} |\n")

    lines.append("\n## 4. Artifact Sizes & Build Store Footprint\n\n")
    lines.append("| Artifact | Unstripped | Stripped |\n")
    lines.append("|---|---:|---:|\n")
    lines.append(f"| `blood/bin/libpsychoscript_blood.dylib` (`--cdylib`) | {sz_dylib[0]/1048576:.2f} MiB ({sz_dylib[0]:,} B) | {sz_dylib[1]/1048576:.2f} MiB ({sz_dylib[1]:,} B) |\n")
    lines.append(f"| `blood/bin/psychoscript-blood-cli` (native Blood CLI) | {sz_bcli[0]/1048576:.2f} MiB ({sz_bcli[0]:,} B) | {sz_bcli[1]/1048576:.2f} MiB ({sz_bcli[1]:,} B) |\n")
    lines.append(f"| `rust/target/release/examples/embed_blood` (Rust FFI host binary) | {sz_fembed[0]/1048576:.2f} MiB ({sz_fembed[0]:,} B) | {sz_fembed[1]/1048576:.2f} MiB ({sz_fembed[1]:,} B) |\n")
    lines.append(f"| `rust/target/release/examples/embed` (Rust `psychoscript`) | {sz_rembed[0]/1048576:.2f} MiB ({sz_rembed[0]:,} B) | {sz_rembed[1]/1048576:.2f} MiB ({sz_rembed[1]:,} B) |\n")
    lines.append(f"| `rust/target/release/psychoscript-bench` (Rust bench binary) | {sz_rbench[0]/1048576:.2f} MiB ({sz_rbench[0]:,} B) | {sz_rbench[1]/1048576:.2f} MiB ({sz_rbench[1]:,} B) |\n")
    lines.append(f"| `libpsychoscript.rlib` (Rust release rlib) | {sz_rlib/1048576:.2f} MiB ({sz_rlib:,} B) | n/a |\n")
    lines.append(f"| Blood `.blood/` store footprint | {blood_store} | — |\n")
    lines.append(f"| Rust `target/` footprint (debug + release) | {rust_target} | — |\n")

    OUT_MD.parent.mkdir(parents=True, exist_ok=True)
    OUT_MD.write_text("".join(lines))
    print(f"\nWrote {OUT_MD}\n")
    print("".join(lines))


if __name__ == "__main__":
    main()