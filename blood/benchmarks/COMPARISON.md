# Rust `psychoscript` vs Blood `psychoscript` (`--cdylib`) Benchmark Comparison
Measured on `macbook-m4` (Apple M4 Max, 14 cores, 36 GiB RAM, macOS arm64).
- **Methodology**: 1 untimed warmup checking result value + **11 timed iterations median** (matching `rust/bench/compare.sh`); cold start = **20 runs median** after 1 warmup (`return 1`); Peak RSS via `/usr/bin/time -l` (`maximum resident set size` / 1048576 MiB) on 1 warmup run (`--iterations 0`).
- **Three columns**:
  1. **Rust `psychoscript`** (`rust/target/release/psychoscript-bench`)
  2. **Blood Native** (`blood/bin/psychoscript-blood-cli` — pure Blood, zero C-ABI crossing)
  3. **Blood C11 `.dylib` (Rust FFI)** (`rust/target/release/examples/bench_blood_ffi` dynamically linked to `libpsychoscript_blood.dylib`)

## 1. Runtime Benchmarks (Median of 11 Iterations, ms)

| Benchmark | Rust (ms) | Blood Native (ms) | Blood C-ABI (ms) | Blood Native / Rust | Blood C-ABI / Rust | C-ABI / Native |
|---|---:|---:|---:|---:|---:|---:|
| `numeric-loop` | 4.66 | 16.99 | 18.30 | 3.65x | 3.93x | 1.08x |
| `closure-recursion` | 1.42 | 5.71 | 5.73 | 4.03x | 4.04x | 1.00x |
| `array-callbacks` | 10.02 | 42.38 | 43.68 | 4.23x | 4.36x | 1.03x |
| `promise-fan-out` | 0.99 | 2.84 | 2.88 | 2.85x | 2.90x | 1.02x |
| `tool-fan-out` | 0.51 | 0.47 | 1.77 | 0.91x | 3.43x | 3.78x |
| `json-round-trip` | 12.31 | 33.20 | 32.93 | 2.70x | 2.68x | 0.99x |
| `generator-iteration` | 1.14 | 11.95 | 11.98 | 10.46x | 10.49x | 1.00x |
| `string-building` | 3.41 | 532.07 | 532.62 | 156.08x | 156.24x | 1.00x |
| `map-set-ops` | 5.47 | 24.79 | 24.76 | 4.53x | 4.52x | 1.00x |
| `typed-fill` | 21.41 | 105.93 | 110.86 | 4.95x | 5.18x | 1.05x |
| `typed-matrix` | 23.97 | 80.94 | 82.50 | 3.38x | 3.44x | 1.02x |
| `vertex-transform` | 11.52 | 35.59 | 39.60 | 3.09x | 3.44x | 1.11x |
| `host-bytes` | 1.19 | 21.40 | 2.60 | 18.03x | 2.19x | 0.12x |

### Result Value Verification

| Benchmark | Rust Value | Blood Native Value | Blood C-ABI Value | Exact Parity |
|---|---|---|---|---|
| `numeric-loop` | `145003` | `145003` | `145003` | YES |
| `closure-recursion` | `17711` | `17711` | `17711` | YES |
| `array-callbacks` | `[1666633334, 2, 99992]` | `[1666633334, 2, 99992]` | `[1666633334, 2, 99992]` | YES |
| `promise-fan-out` | `5000` | `5000` | `5000` | YES |
| `tool-fan-out` | `1000` | `1000` | `1000` | YES |
| `json-round-trip` | `726380` | `726380` | `726380` | YES |
| `generator-iteration` | `1249975000` | `1249975000` | `1249975000` | YES |
| `string-building` | `258889` | `258889` | `258889` | YES |
| `map-set-ops` | `161996000` | `161996000` | `161996000` | YES |
| `typed-fill` | `25004250000` | `25004250000` | `25004250000` | YES |
| `typed-matrix` | `-2500` | `-2500` | `-2500` | YES |
| `vertex-transform` | `81.15693980455399` | `81.15693980455399` | `81.15693980455399` | YES |
| `host-bytes` | `989211` | `989211` | `989211` | YES |

## 2. Cold Start (`return 1`, Median of 20 Runs)

| Runtime | Median (ms) | Min (ms) | Max (ms) | Peak RSS (MiB) |
|---|---:|---:|---:|---:|
| Rust `embed` | 2.38 | 2.14 | 2.50 | 4.44 |
| Blood Native CLI | 2.00 | 1.96 | 2.09 | 3.48 |
| Rust + Blood C11 `.dylib` (`embed_blood`) | 3.04 | 2.34 | 11.51 | 3.88 |

## 3. Peak RSS per Benchmark Case (MiB, `/usr/bin/time -l`)

| Benchmark | Rust (MiB) | Blood Native (MiB) | Blood C-ABI (MiB) |
|---|---:|---:|---:|
| `numeric-loop` | 4.80 | 3.59 | 3.98 |
| `closure-recursion` | 4.80 | 3.61 | 4.03 |
| `array-callbacks` | 9.23 | 5.45 | 5.84 |
| `promise-fan-out` | 9.89 | 11.86 | 12.23 |
| `tool-fan-out` | 7.39 | 5.20 | 5.55 |
| `json-round-trip` | 18.25 | 15.73 | 16.00 |
| `generator-iteration` | 4.89 | 10.48 | 10.84 |
| `string-building` | 8.38 | 1285.78 | 1287.09 |
| `map-set-ops` | 8.62 | 12.28 | 12.62 |
| `typed-fill` | 5.56 | 4.12 | 4.50 |
| `typed-matrix` | 5.22 | 3.78 | 4.09 |
| `vertex-transform` | 5.25 | 3.84 | 4.14 |
| `host-bytes` | 5.52 | 3.95 | 4.53 |

## 4. Artifact Sizes & Build Store Footprint

| Artifact | Unstripped | Stripped |
|---|---:|---:|
| `blood/bin/libpsychoscript_blood.dylib` (`--cdylib`) | 2.79 MiB (2,926,288 B) | 1.97 MiB (2,066,432 B) |
| `blood/bin/psychoscript-blood-cli` (native Blood CLI) | 1.70 MiB (1,783,808 B) | 1.70 MiB (1,783,808 B) |
| `rust/target/release/examples/embed_blood` (Rust FFI host binary) | 0.52 MiB (549,968 B) | 0.42 MiB (442,328 B) |
| `rust/target/release/examples/embed` (Rust `psychoscript`) | 12.34 MiB (12,939,552 B) | 11.42 MiB (11,974,456 B) |
| `rust/target/release/psychoscript-bench` (Rust bench binary) | 12.46 MiB (13,067,856 B) | 11.51 MiB (12,074,296 B) |
| `libpsychoscript.rlib` (Rust release rlib) | 24.11 MiB (25,285,504 B) | n/a |
| Blood `.blood/` store footprint | 1.0G | — |
| Rust `target/` footprint (debug + release) | 640M | — |

## 5. Build Time & Test Suite Speed Comparison

| Metric | Rust `psychoscript` | Blood `psychoscript` (`--cdylib`) |
|---|---:|---:|
| Cold release build (lib / `--cdylib`) | 73.40 s (`-p psychoscript`) | **9.79 s** (49 files incl. vendored `pkg/regex`, 76 objects) |
| Cold release build (CLI / bench+embed) | 108.22 s (`bench` + `embed`) | **1.56 s** incremental on top of cdylib / ~11.3 s total |
| Incremental 1-file rebuild | ~3–6 s (0.11 s no-op) | **1.42–1.94 s** (1 object compiled, 75 kept) |
| Fresh cold build store (`target/` vs `.blood/`) | 461 MiB (release) / 4.3 GiB (debug+tests) | **160 MiB** (fresh `.blood/`; grows to ~1.0 GiB over ~30 iterative edits without compaction) |
| Unit/integration tests (normal) | 114 s (594/596 pass; 2 arm64 debug stack overflows) + 7.57 s (442 conformance) | **7.10 s** (124/132 Blood unit tests, 0 crashes) + **0.06 s** (27/27 Rust FFI parity) + **20.75 s** (442 conformance via C11 `.dylib`) |
| Poisoned / hardened tests (`B2_VERIFY=1 BLOOD_RT_POISON=1 BLOOD_RT_NOCACHE=1`) | n/a | **52.97 s** (124/132 identical to normal, 0 crashes, 0 UB/poison traps) |
| C11 standalone smoke test (`-std=c11 -Wall -Wextra -Werror`) | n/a | **102 / 102 checks passed** (incl. 4-pthread concurrent sessions & snapshots) |