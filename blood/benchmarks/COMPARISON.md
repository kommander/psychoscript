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
| `numeric-loop` | 5.18 | 4.46 | 5.34 | 0.86x | 1.03x | 1.20x |
| `closure-recursion` | 1.43 | 1.53 | 1.55 | 1.07x | 1.08x | 1.01x |
| `array-callbacks` | 10.17 | 6.66 | 6.63 | 0.65x | 0.65x | 1.00x |
| `promise-fan-out` | 1.05 | 1.01 | 1.00 | 0.96x | 0.96x | 0.99x |
| `tool-fan-out` | 0.55 | 0.32 | 0.58 | 0.58x | 1.05x | 1.82x |
| `json-round-trip` | 12.68 | 11.97 | 12.30 | 0.94x | 0.97x | 1.03x |
| `generator-iteration` | 1.23 | 1.52 | 1.52 | 1.23x | 1.23x | 1.00x |
| `string-building` | 3.53 | 5.13 | 5.19 | 1.45x | 1.47x | 1.01x |
| `map-set-ops` | 5.91 | 5.86 | 5.78 | 0.99x | 0.98x | 0.99x |
| `typed-fill` | 22.91 | 24.80 | 24.39 | 1.08x | 1.06x | 0.98x |
| `typed-matrix` | 26.08 | 22.75 | 23.39 | 0.87x | 0.90x | 1.03x |
| `vertex-transform` | 12.11 | 9.02 | 9.42 | 0.74x | 0.78x | 1.04x |
| `host-bytes` | 1.31 | 0.94 | 1.25 | 0.71x | 0.95x | 1.33x |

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
| Rust `embed` | 2.59 | 2.45 | 2.72 | 4.44 |
| Blood Native CLI | 2.29 | 2.16 | 2.49 | 3.75 |
| Rust + Blood C11 `.dylib` (`embed_blood`) | 2.63 | 2.41 | 3.05 | 4.19 |

## 3. Peak RSS per Benchmark Case (MiB, `/usr/bin/time -l`)

| Benchmark | Rust (MiB) | Blood Native (MiB) | Blood C-ABI (MiB) |
|---|---:|---:|---:|
| `numeric-loop` | 4.78 | 3.95 | 4.27 |
| `closure-recursion` | 4.81 | 3.95 | 4.30 |
| `array-callbacks` | 9.23 | 5.73 | 6.14 |
| `promise-fan-out` | 9.88 | 9.53 | 9.97 |
| `tool-fan-out` | 7.39 | 5.08 | 5.42 |
| `json-round-trip` | 18.20 | 31.05 | 31.42 |
| `generator-iteration` | 4.89 | 4.08 | 4.44 |
| `string-building` | 8.38 | 11.88 | 12.28 |
| `map-set-ops` | 8.61 | 12.34 | 12.78 |
| `typed-fill` | 5.56 | 4.33 | 4.86 |
| `typed-matrix` | 5.23 | 4.06 | 4.42 |
| `vertex-transform` | 5.23 | 4.17 | 4.56 |
| `host-bytes` | 5.53 | 4.19 | 4.56 |

## 4. Artifact Sizes & Build Store Footprint

| Artifact | Unstripped | Stripped |
|---|---:|---:|
| `blood/bin/libpsychoscript_blood.dylib` (`--cdylib`) | 2.06 MiB (2,163,840 B) | 2.06 MiB (2,163,840 B) |
| `blood/bin/psychoscript-blood-cli` (native Blood CLI) | 1.97 MiB (2,064,336 B) | 1.97 MiB (2,064,336 B) |
| `rust/target/release/examples/embed_blood` (Rust FFI host binary) | 0.60 MiB (629,472 B) | 0.49 MiB (510,024 B) |
| `rust/target/release/examples/embed` (Rust `psychoscript`) | 12.34 MiB (12,939,552 B) | 11.42 MiB (11,974,456 B) |
| `rust/target/release/psychoscript-bench` (Rust bench binary) | 12.46 MiB (13,067,856 B) | 11.51 MiB (12,074,296 B) |
| `libpsychoscript.rlib` (Rust release rlib) | 24.11 MiB (25,285,504 B) | n/a |
| Blood `.blood/` store footprint | 979M | — |
| Rust `target/` footprint (debug + release) | 687M | — |
## 5. Combined Track A + Track B + Cross-Track Coupling + Stage 3 Hardening Speedups (vs Pre-Perf `64174ab`)

| Benchmark | Pre-Perf Native (ms) | Pre-Perf C-ABI (ms) | Final Native (ms) | Final C-ABI (ms) | Native Speedup | C-ABI Speedup | Native / Rust | C-ABI / Rust |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `numeric-loop` | 24.65 | 21.81 | **4.46** | 5.34 | **5.53x** | **4.08x** | **0.86x** | 1.03x |
| `closure-recursion` | 6.66 | 6.43 | 1.53 | 1.55 | **4.35x** | **4.15x** | 1.07x | 1.08x |
| `array-callbacks` | 52.42 | 54.41 | **6.66** | **6.63** | **7.87x** | **8.21x** | **0.65x** | **0.65x** |
| `promise-fan-out` | 5.97 | 5.91 | **1.01** | **1.00** | **5.91x** | **5.91x** | **0.96x** | **0.96x** |
| `tool-fan-out` | 0.57 | 2.10 | **0.32** | 0.58 | **1.78x** | **3.62x** | **0.58x** | 1.05x |
| `json-round-trip` | 39.70 | 38.61 | **11.97** | **12.30** | **3.32x** | **3.14x** | **0.94x** | **0.97x** |
| `generator-iteration` | 14.59 | 14.58 | 1.52 | 1.52 | **9.60x** | **9.59x** | 1.23x | 1.23x |
| `string-building` | 619.12 | 620.77 | 5.13 | 5.19 | **120.69x** | **119.61x** | 1.45x | 1.47x |
| `map-set-ops` | 28.76 | 28.51 | **5.86** | **5.78** | **4.91x** | **4.93x** | **0.99x** | **0.98x** |
| `typed-fill` | 146.70 | 135.98 | 24.80 | 24.39 | **5.92x** | **5.58x** | 1.08x | 1.06x |
| `typed-matrix` | 100.15 | 90.56 | **22.75** | **23.39** | **4.40x** | **3.87x** | **0.87x** | **0.90x** |
| `vertex-transform` | 42.76 | 40.95 | **9.02** | **9.42** | **4.74x** | **4.35x** | **0.74x** | **0.78x** |
| `host-bytes` | 23.88 | 2.84 | **0.94** | **1.25** | **25.40x** | **2.27x** | **0.71x** | **0.95x** |

- **Blood Native beats Rust on 9 / 13 benchmarks** (geometric mean **0.91x** of Rust across all 13 benchmarks, **~1.10x faster than Rust** overall).
- **Blood C11 `.dylib` (Rust FFI) beats Rust on 7 / 13 benchmarks** (geometric mean **0.99x** of Rust across all 13 benchmarks).
- **Cold start (`return 1`, 20 runs median)**: Blood Native **2.29 ms** (3.75 MiB RSS) beats Rust `embed` **2.59 ms** (4.44 MiB RSS); Blood C-ABI `embed_blood` **2.63 ms** (4.19 MiB RSS).

## 6. Stage 3 Hardening Verification Matrix

- **Blood unit tests (normal)**: **147/147 PASS** (2.42 s)
- **Blood unit tests (poisoned `B2_VERIFY=1 BLOOD_RT_POISON=1 BLOOD_RT_NOCACHE=1`)**: **147/147 PASS** (23.06 s, 0 traps, 0 crashes)
- **C11 standalone smoke test (`-std=c11 -Wall -Wextra -Werror -pthread`)**: **102/102 PASS**, 0 warnings
- **Rust FFI crate (`psychoscript-blood`)**: **47/47 PASS** (4 lib + 43 `parity.rs`, including 6 new Stage 3 hardening regression suites), `cargo clippy --all-targets -- -D warnings` clean, `cargo fmt --check` clean
- **Conformance suite (`CONFORMANCE_REPORT=1`)**: **252/442 PASS** in **1.35 s** (`>= 251`), **0 crashes, 0 hangs, 12/12 `bench-*` exact**
- **Purity & ABI**: `0 unsafe`, `0 .copy()`, exact **22** `_ps_*` exports, **0** `__blood_*` leaks, `codesign -v` PASS
