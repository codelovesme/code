# Public Code v2.40.0 — complete current website evidence

Measured on one fresh Ubuntu VM (AMD EPYC 9V74): [run 51076670031](https://github.com/codelovesme/code/actions/runs/51076670031).
Comparison: 2026-12-22T14:02:38+00:00–2026-12-22T14:03:15+00:00.
Histories: 2026-12-22T14:03:18+00:00–2026-12-22T14:03:28+00:00.
Both use CPU 0, the same public launcher/driver and toolchain.
Measurement source `976f84b1e24977458f2f2d0dc7e26d7cd4832ad9`; public release source `28da4e0eca5bd303c00512f36c3be3af19d603c0`.

[Comparison JSON](comparison/report.json) · [Comparison CSV](comparison/samples.csv) ·
[Histories JSON](history/report.json) · [Histories CSV](history/samples.csv).

All **785 samples / 55 entries** are here: 35 comparison entries (485
samples) and 20 retained-history entries (300 samples), the programs and
counts of the v2.38.0 report. Every unfavorable result stays. This one-host
dataset replaces the charts as a whole.

The host differs from v2.38.0's (an Intel Xeon 6975P-C), so times are not
compared across the two reports, only each report's Code against its own C and
Rust. Against C O2 that ratio fell for dictionary, points and sum_squares,
stayed for binary_trees, and grew for spectral_norm (1.57 to 1.70) and string_build
(0.99 to 1.03); against Rust O3 none of the five broader programs grew. Against
C's explicit sharing it fell for snapshots (1.99 to 1.51) and all four
histories, most for config_64k (9.9 to 1.3 times shared C).

Two of those are the language and not the host. On one machine (i7-5930K, 60
shuffled launches each) config_64k takes 8.7 ms on v2.38.0, 1.1 on v2.39.0 and
1.0 on v2.40.0; document_1m takes 74.0, 74.5 and 52.1 ms.

Startup, construction, algorithm, complete result verification and cleanup are
included for prebuilt programs; compilation is excluded. Cold source launches
include compilation; warm source runs reuse native artifacts. Compiler RSS
belongs to compilation, not application memory. Runtime entries use 15 fresh
launches, compiler entries five. OS caches remain warm. Memory is largest
process resident peak, not live heap, allocations or summed process-tree memory.

Generic Code values, typed C/Rust data, eager copies and explicit sharing differ.
Configuration histories check sharing-friendly edits; document histories copy
changed text and build expected values differently. These are complete-program
results, not isolated COW/update or arithmetic-kernel timings. No language-wide
performance or memory-management superiority is implied.

## Every measured outcome

### Original comparison

| Program / group | Entry | Median ms (range) | Peak MiB (range) |
|---|---|---:|---:|
| binary_trees / prebuilt | C O2 | 2.973 (2.930–3.026) | 1.977 (1.977–2.039) |
| binary_trees / prebuilt | Code release | 3.529 (3.467–3.601) | 2.844 (2.777–2.938) |
| binary_trees / prebuilt | Rust O3 | 3.301 (3.220–3.371) | 2.430 (2.320–2.473) |
| binary_trees / source | Code interpret | 77.968 (77.149–93.886) | 32.180 (31.637–32.566) |
| dictionary / prebuilt | C O2 | 2.872 (2.810–3.018) | 1.785 (1.785–1.785) |
| dictionary / prebuilt | Code release | 2.663 (2.602–2.708) | 1.629 (1.625–1.629) |
| dictionary / prebuilt | Rust O3 | 2.219 (2.176–2.252) | 2.199 (2.129–2.254) |
| dictionary / source | Code interpret | 18.658 (18.426–19.059) | 30.383 (29.680–30.789) |
| points / prebuilt | C O2 | 0.735 (0.707–0.779) | 1.785 (1.785–1.848) |
| points / prebuilt | Code release | 1.484 (1.422–1.590) | 1.758 (1.754–1.758) |
| points / prebuilt | Rust O3 | 1.257 (1.197–1.307) | 2.168 (2.078–2.238) |
| snapshots / prebuilt | C eager clone | 169.481 (166.440–188.560) | 261.727 (261.723–261.727) |
| snapshots / prebuilt | C explicit COW | 31.616 (31.430–32.238) | 7.352 (7.348–7.352) |
| snapshots / prebuilt | Code automatic COW | 47.623 (47.242–47.906) | 14.258 (14.254–14.258) |
| snapshots / prebuilt | Rust Rc COW | 31.828 (31.508–32.357) | 8.133 (8.082–8.238) |
| snapshots / prebuilt | Rust Vec clone | 169.404 (167.919–172.436) | 262.129 (262.113–262.152) |
| spectral_norm / prebuilt | C O2 | 57.786 (57.251–58.966) | 2.156 (2.098–2.219) |
| spectral_norm / prebuilt | Code release | 98.363 (98.165–102.861) | 1.637 (1.625–1.637) |
| spectral_norm / prebuilt | Rust O3 | 64.494 (64.383–64.773) | 2.188 (2.074–2.238) |
| string_build / prebuilt | C O2 | 1.298 (1.260–1.363) | 1.727 (1.723–1.727) |
| string_build / prebuilt | Code release | 1.339 (1.294–1.404) | 1.629 (1.625–1.754) |
| string_build / prebuilt | Rust O3 | 1.146 (1.088–1.195) | 2.094 (2.070–2.219) |
| sum_squares / compile | C O2 | 32.173 (31.375–32.574) | 24.363 (24.348–24.438) |
| sum_squares / compile | C O3 | 32.744 (32.034–33.943) | 24.953 (24.840–24.980) |
| sum_squares / compile | Code release | 32.289 (31.711–33.056) | 40.641 (40.355–40.777) |
| sum_squares / compile | Rust O3 | 67.555 (65.648–67.849) | 98.250 (98.188–100.160) |
| sum_squares / prebuilt | C O2 | 10.111 (10.085–10.218) | 1.227 (1.223–1.289) |
| sum_squares / prebuilt | C O3 | 10.104 (10.087–10.245) | 1.227 (1.223–1.227) |
| sum_squares / prebuilt | Code release | 8.796 (8.732–8.883) | 1.379 (1.375–1.379) |
| sum_squares / prebuilt | Rust O3 | 9.045 (8.978–10.265) | 2.070 (2.039–2.207) |
| sum_squares / source | Code cold run | 42.158 (41.737–44.980) | 40.293 (39.965–40.926) |
| sum_squares / source | Code interpret | 243.022 (239.371–249.060) | 30.148 (29.363–30.801) |
| sum_squares / source | Code warm run | 9.528 (9.465–9.620) | 2.152 (2.055–2.172) |
| sum_squares / source | Node/V8 | 34.236 (32.799–36.583) | 49.922 (49.672–49.957) |
| sum_squares / source | Python | 947.764 (901.021–1176.577) | 10.227 (10.203–10.262) |

### Configuration and document histories

| Program / group | Entry | Median ms (range) | Peak MiB (range) |
|---|---|---:|---:|
| config_4k / prebuilt | C eager | 9.946 (9.439–10.518) | 17.973 (17.910–17.973) |
| config_4k / prebuilt | C shared | 0.577 (0.536–0.659) | 1.473 (1.469–1.473) |
| config_4k / prebuilt | Code automatic | 0.723 (0.660–0.810) | 1.633 (1.629–1.633) |
| config_4k / prebuilt | Rust eager | 9.646 (9.354–10.340) | 18.281 (18.262–18.414) |
| config_4k / prebuilt | Rust shared | 0.778 (0.756–0.905) | 2.102 (2.070–2.203) |
| config_64k / prebuilt | C eager | 159.505 (156.078–163.334) | 261.723 (261.719–261.723) |
| config_64k / prebuilt | C shared | 0.622 (0.549–0.717) | 1.473 (1.473–1.473) |
| config_64k / prebuilt | Code automatic | 0.780 (0.708–0.854) | 1.762 (1.762–1.762) |
| config_64k / prebuilt | Rust eager | 158.329 (156.755–162.167) | 262.160 (262.133–262.289) |
| config_64k / prebuilt | Rust shared | 0.863 (0.828–0.960) | 2.297 (2.227–2.352) |
| document_1m / prebuilt | C eager | 36.955 (36.141–38.490) | 68.473 (68.410–68.473) |
| document_1m / prebuilt | C shared | 36.830 (35.306–37.536) | 67.473 (67.410–67.473) |
| document_1m / prebuilt | Code automatic | 48.023 (46.253–48.840) | 69.508 (69.488–69.512) |
| document_1m / prebuilt | Rust eager | 37.351 (36.401–38.580) | 69.227 (69.184–69.293) |
| document_1m / prebuilt | Rust shared | 37.029 (35.803–41.355) | 68.293 (68.168–68.293) |
| document_64k / prebuilt | C eager | 2.979 (2.746–3.150) | 5.473 (5.465–5.473) |
| document_64k / prebuilt | C shared | 3.122 (2.831–3.276) | 5.348 (5.285–5.348) |
| document_64k / prebuilt | Code automatic | 3.921 (3.654–4.254) | 5.887 (5.883–5.887) |
| document_64k / prebuilt | Rust eager | 3.278 (3.016–3.673) | 6.039 (6.008–6.164) |
| document_64k / prebuilt | Rust shared | 3.172 (2.941–3.328) | 6.035 (6.008–6.168) |

## Verification and limits

Independent verify_current.py matches every CSV/JSON field and sample index,
all medians/min/max/MAD/zero-RSS counts, native/source/wrapper/warm-cache bytes,
and matching job/CPU/OS/public source/binary identities. Both generated history
inputs match the locally smoke-validated sources. No samples are excluded.

Exact toolchain, runtime, V8, OS/CPU/runner image, affinity, pressure and binary
identities are in the reports. Physical isolation and fixed frequency are not
guaranteed. Preparation completes before runtime sampling; concurrent unrelated
compiler/test/profiler processes are rejected. Source-launch strategies include
cached native execution, forced bytecode interpreter, JIT and bytecode runtime.

The reviewed release manifest fixes tarball and launcher/driver SHA-256 values;
a same-version development binary is rejected. Keep the public pair together.
Historical samplers/data remain frozen. This publication does not silently
upgrade application module pins or deploy an application.
