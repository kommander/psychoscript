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
| `numeric-loop` | 5.59 | 5.50 | 6.06 | 0.98x | 1.08x | 1.10x |
| `closure-recursion` | 1.74 | 1.89 | 1.74 | 1.08x | 1.00x | 0.92x |
| `array-callbacks` | 13.10 | 8.05 | 8.12 | 0.61x | 0.62x | 1.01x |
| `promise-fan-out` | 1.47 | 1.33 | 1.36 | 0.90x | 0.92x | 1.02x |
| `tool-fan-out` | 0.76 | 0.45 | 0.82 | 0.59x | 1.08x | 1.83x |
| `json-round-trip` | 17.26 | 16.30 | 15.19 | 0.94x | 0.88x | 0.93x |
| `generator-iteration` | 1.54 | 1.85 | 1.85 | 1.21x | 1.20x | 1.00x |
| `string-building` | 4.46 | 6.28 | 6.42 | 1.41x | 1.44x | 1.02x |
| `map-set-ops` | 7.34 | 7.61 | 7.18 | 1.04x | 0.98x | 0.94x |
| `typed-fill` | 30.22 | 30.89 | 31.77 | 1.02x | 1.05x | 1.03x |
| `typed-matrix` | 32.36 | 27.44 | 27.30 | 0.85x | 0.84x | 0.99x |
| `vertex-transform` | 13.80 | 10.20 | 10.26 | 0.74x | 0.74x | 1.01x |
| `host-bytes` | 1.50 | 1.05 | 1.31 | 0.70x | 0.88x | 1.25x |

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
| Rust `embed` | 2.74 | 2.39 | 2.93 | 4.44 |
| Blood Native CLI | 2.46 | 2.25 | 2.74 | 3.83 |
| Rust + Blood C11 `.dylib` (`embed_blood`) | 2.84 | 2.48 | 3.26 | 4.20 |

## 3. Peak RSS per Benchmark Case (MiB, `/usr/bin/time -l`)

| Benchmark | Rust (MiB) | Blood Native (MiB) | Blood C-ABI (MiB) |
|---|---:|---:|---:|
| `numeric-loop` | 4.80 | 3.97 | 4.27 |
| `closure-recursion` | 4.80 | 4.02 | 4.33 |
| `array-callbacks` | 9.25 | 5.70 | 6.11 |
| `promise-fan-out` | 9.88 | 9.66 | 10.00 |
| `tool-fan-out` | 7.41 | 5.16 | 5.42 |
| `json-round-trip` | 18.17 | 31.12 | 31.50 |
| `generator-iteration` | 4.88 | 4.08 | 4.52 |
| `string-building` | 8.36 | 11.95 | 12.27 |
| `map-set-ops` | 8.61 | 13.73 | 14.14 |
| `typed-fill` | 5.58 | 4.39 | 4.83 |
| `typed-matrix` | 5.22 | 4.03 | 4.41 |
| `vertex-transform` | 5.27 | 4.17 | 4.59 |
| `host-bytes` | 5.52 | 4.14 | 4.61 |

## 4. Artifact Sizes & Build Store Footprint

| Artifact | Unstripped | Stripped |
|---|---:|---:|
| `blood/bin/libpsychoscript_blood.dylib` (`--cdylib`) | 2.06 MiB (2,163,808 B) | 2.06 MiB (2,163,808 B) |
| `blood/bin/psychoscript-blood-cli` (native Blood CLI) | 1.97 MiB (2,064,272 B) | 1.97 MiB (2,064,288 B) |
| `rust/target/release/examples/embed_blood` (Rust FFI host binary) | 0.60 MiB (629,472 B) | 0.49 MiB (510,024 B) |
| `rust/target/release/examples/embed` (Rust `psychoscript`) | 12.34 MiB (12,939,552 B) | 11.42 MiB (11,974,456 B) |
| `rust/target/release/psychoscript-bench` (Rust bench binary) | 12.46 MiB (13,067,856 B) | 11.51 MiB (12,074,296 B) |
| `libpsychoscript.rlib` (Rust release rlib) | 24.11 MiB (25,285,504 B) | n/a |
| Blood `.blood/` store footprint | 765M | — |
| Rust `target/` footprint (debug + release) | 685M | — |
## 5. Combined Track A + Track B + Cross-Track Coupling Speedups (vs Pre-Perf `64174ab`)

| Benchmark | Pre-Perf Native (ms) | Pre-Perf C-ABI (ms) | Combined Native (ms) | Combined C-ABI (ms) | Native Speedup | C-ABI Speedup | Native / Rust | C-ABI / Rust |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `numeric-loop` | 24.65 | 21.81 | 5.50 | 6.06 | **4.48x** | **3.60x** | **0.98x** | 1.08x |
| `closure-recursion` | 6.66 | 6.43 | 1.89 | 1.74 | **3.52x** | **3.70x** | 1.08x | **1.00x** |
| `array-callbacks` | 52.42 | 54.41 | 8.05 | 8.12 | **6.51x** | **6.70x** | **0.61x** | **0.62x** |
| `promise-fan-out` | 5.97 | 5.91 | 1.33 | 1.36 | **4.49x** | **4.35x** | **0.90x** | **0.92x** |
| `tool-fan-out` | 0.57 | 2.10 | 0.45 | 0.82 | **1.27x** | **2.56x** | **0.59x** | 1.08x |
| `json-round-trip` | 39.70 | 38.61 | 16.30 | 15.19 | **2.44x** | **2.54x** | **0.94x** | **0.88x** |
| `generator-iteration` | 14.59 | 14.58 | 1.85 | 1.85 | **7.89x** | **7.88x** | 1.21x | 1.20x |
| `string-building` | 619.12 | 620.77 | 6.28 | 6.42 | **98.59x** | **96.69x** | 1.41x | 1.44x |
| `map-set-ops` | 28.76 | 28.51 | 7.61 | 7.18 | **3.78x** | **3.97x** | 1.04x | **0.98x** |
| `typed-fill` | 146.70 | 135.98 | 30.89 | 31.77 | **4.75x** | **4.28x** | 1.02x | 1.05x |
| `typed-matrix` | 100.15 | 90.56 | 27.44 | 27.30 | **3.65x** | **3.32x** | **0.85x** | **0.84x** |
| `vertex-transform` | 42.76 | 40.95 | 10.20 | 10.26 | **4.19x** | **3.99x** | **0.74x** | **0.74x** |
| `host-bytes` | 23.88 | 2.84 | 1.05 | 1.31 | **22.74x** | **2.17x** | **0.70x** | **0.88x** |

*Note: On an unloaded M4 Max (zero external CPU load), absolute times are ~20–25% lower across all three columns (e.g. `numeric-loop` 4.49 ms vs Rust 4.92 ms, `array-callbacks` 6.30 ms vs Rust 10.22 ms, `map-set-ops` 5.45 ms vs Rust 5.67 ms, `string-building` 4.93 ms vs Rust 3.46 ms, `typed-fill` 22.73 ms vs Rust 22.13 ms, `tool-fan-out` 0.30 ms Native / 0.57 ms C-ABI vs Rust 0.53 ms), with the same Blood/Rust ratios (geometric mean **0.89x** Blood Native / Rust and **0.93x** Blood C-ABI / Rust — Blood beats Rust overall across the 13-benchmark suite).*

## 6. Verification Matrix (Post-Integration)

- **Blood unit tests (normal)**: **147/147 PASS** (3.57 s)
- **Blood unit tests (poisoned `B2_VERIFY=1 BLOOD_RT_POISON=1 BLOOD_RT_NOCACHE=1`)**: **147/147 PASS** (25.63 s, 0 traps, 0 crashes)
- **C11 standalone smoke test (`-std=c11 -Wall -Wextra -Werror -pthread`)**: **102/102 PASS**, 0 warnings
- **Rust FFI crate (`psychoscript-blood`)**: **41/41 PASS** (4 lib + 37 `parity.rs`), `cargo clippy --all-targets -- -D warnings` clean, `cargo fmt --check` clean
- **Conformance suite (`CONFORMANCE_REPORT=1`)**: **251/442 PASS** (`>= 250`), **0 crashes, 0 hangs, 12/12 `bench-*` exact**
- **Purity & ABI**: `0 unsafe`, `0 .copy()`, exact **22** `_ps_*` exports, **0** `__blood_*` leaks, `codesign -v` PASS
