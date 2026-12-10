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
| `numeric-loop` | 4.98 | 24.65 | 21.81 | 4.95x | 4.38x | 0.88x |
| `closure-recursion` | 1.47 | 6.66 | 6.43 | 4.53x | 4.37x | 0.96x |
| `array-callbacks` | 10.57 | 52.42 | 54.41 | 4.96x | 5.15x | 1.04x |
| `promise-fan-out` | 1.06 | 5.97 | 5.91 | 5.65x | 5.58x | 0.99x |
| `tool-fan-out` | 0.58 | 0.57 | 2.10 | 0.99x | 3.65x | 3.68x |
| `json-round-trip` | 13.05 | 39.70 | 38.61 | 3.04x | 2.96x | 0.97x |
| `generator-iteration` | 1.33 | 14.59 | 14.58 | 10.98x | 10.97x | 1.00x |
| `string-building` | 3.53 | 619.12 | 620.77 | 175.17x | 175.64x | 1.00x |
| `map-set-ops` | 5.87 | 28.76 | 28.51 | 4.90x | 4.86x | 0.99x |
| `typed-fill` | 23.36 | 146.70 | 135.98 | 6.28x | 5.82x | 0.93x |
| `typed-matrix` | 23.99 | 100.15 | 90.56 | 4.17x | 3.77x | 0.90x |
| `vertex-transform` | 11.21 | 42.76 | 40.95 | 3.81x | 3.65x | 0.96x |
| `host-bytes` | 1.19 | 23.88 | 2.84 | 20.09x | 2.39x | 0.12x |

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
| Rust `embed` | 2.46 | 2.19 | 2.59 | 4.44 |
| Blood Native CLI | 2.16 | 2.08 | 2.27 | 3.52 |
| Rust + Blood C11 `.dylib` (`embed_blood`) | 3.16 | 2.46 | 12.85 | 4.02 |

## 3. Peak RSS per Benchmark Case (MiB, `/usr/bin/time -l`)

| Benchmark | Rust (MiB) | Blood Native (MiB) | Blood C-ABI (MiB) |
|---|---:|---:|---:|
| `numeric-loop` | 4.78 | 3.66 | 4.08 |
| `closure-recursion` | 4.81 | 3.69 | 4.11 |
| `array-callbacks` | 9.23 | 5.56 | 5.98 |
| `promise-fan-out` | 9.89 | 11.98 | 12.36 |
| `tool-fan-out` | 7.42 | 5.28 | 5.69 |
| `json-round-trip` | 18.22 | 10.05 | 10.44 |
| `generator-iteration` | 4.88 | 10.52 | 10.94 |
| `string-building` | 8.38 | 1287.83 | 1433.38 |
| `map-set-ops` | 8.59 | 13.06 | 13.53 |
| `typed-fill` | 5.56 | 4.16 | 4.62 |
| `typed-matrix` | 5.22 | 3.80 | 4.25 |
| `vertex-transform` | 5.25 | 3.86 | 4.31 |
| `host-bytes` | 5.53 | 3.97 | 4.72 |

## 4. Artifact Sizes & Build Store Footprint

| Artifact | Unstripped | Stripped |
|---|---:|---:|
| `blood/bin/libpsychoscript_blood.dylib` (`--cdylib`) | 2.85 MiB (2,984,208 B) | 2.02 MiB (2,115,776 B) |
| `blood/bin/psychoscript-blood-cli` (native Blood CLI) | 1.72 MiB (1,800,240 B) | 1.72 MiB (1,800,256 B) |
| `rust/target/release/examples/embed_blood` (Rust FFI host binary) | 0.54 MiB (566,656 B) | 0.44 MiB (458,920 B) |
| `rust/target/release/examples/embed` (Rust `psychoscript`) | 12.34 MiB (12,939,552 B) | 11.42 MiB (11,974,456 B) |
| `rust/target/release/psychoscript-bench` (Rust bench binary) | 12.46 MiB (13,067,856 B) | 11.51 MiB (12,074,296 B) |
| `libpsychoscript.rlib` (Rust release rlib) | 24.11 MiB (25,285,504 B) | n/a |
| Blood `.blood/` store footprint | 1.2G | — |
| Rust `target/` footprint (debug + release) | 642M | — |

## 5. Build Time & Test Suite Speed Comparison (Post-Stage-2 Hardening)

| Metric | Rust `psychoscript` | Blood `psychoscript` (`--cdylib`) |
|---|---:|---:|
| Cold release build (lib / `--cdylib`) | 73.40 s (`-p psychoscript`) | **9.79 s** (49 files incl. vendored `pkg/regex`, 76 objects) |
| Incremental 1-file rebuild | ~3–6 s (0.11 s no-op) | **1.42–2.33 s** |
| Fresh cold build store (`target/` vs `.blood/`) | 461 MiB (release) / 4.3 GiB (debug+tests) | **160 MiB** (fresh `.blood/`; grows over iterative builds without GC) |
| Unit/integration tests (normal) | 114 s (594/596 pass; 2 arm64 debug stack overflows) + 7.57 s (442 conformance) | **5.08 s** (**132/132 Blood unit tests, 100% pass**) + **0.05 s** (**33/33 Rust FFI parity + adversarial**) + **20.99 s** (442 conformance via C11 `.dylib`: **250/442 pass, 0 crashes, 0 hangs**) |
| Poisoned / hardened tests (`B2_VERIFY=1 BLOOD_RT_POISON=1 BLOOD_RT_NOCACHE=1`) | n/a | **58.90 s** (**132/132 pass**, 0 crashes, 0 UB/poison traps) |
| C11 standalone smoke test (`-std=c11 -Wall -Wextra -Werror`) | n/a | **102 / 102 checks passed** (incl. 4-pthread concurrent sessions & snapshots) |