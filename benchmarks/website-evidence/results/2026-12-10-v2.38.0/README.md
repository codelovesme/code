# Public Code v2.38.0 — complete current website evidence

Measured on one fresh Ubuntu VM (Intel(R) Xeon(R) 6975P-C): [run 48674848103](https://github.com/codelovesme/code/actions/runs/48674848103).
Comparison: 2026-12-10T23:42:47+00:00–2026-12-10T23:43:16+00:00.
Histories: 2026-12-10T23:43:19+00:00–2026-12-10T23:43:27+00:00.
Both use CPU 0, the same public launcher/driver and toolchain.
Measurement source `106725f60e4d819975f53464fc6ddb472677d23b`; public release source `374e82dfa9d33acfea51549d5d15b934b092f8d7`.

[Comparison JSON](comparison/report.json) · [Comparison CSV](comparison/samples.csv) ·
[Histories JSON](history/report.json) · [Histories CSV](history/samples.csv).

All **785 samples / 55 entries** are here: 35 comparison entries (485
samples) and 20 retained-history entries (300 samples), the programs and
counts of the v2.24.1 report. Every unfavorable result stays. This one-host
dataset replaces the charts as a whole.

The host differs from v2.24.1's (an AMD EPYC 9V74), so times are not compared
across the two reports, only each report's Code against its own C and Rust.
That ratio fell for binary_trees, dictionary, spectral_norm, string_build,
snapshots and both document histories, and stayed for points. It grew for
sum_squares (0.79 to 0.90 of C O2), config_4k and config_64k (5.8 to 9.9 times
shared C). On one machine (i7-5930K, twice 60 shuffled launches each) v2.24.1,
v2.36.2 and v2.38.0 take the same time on those three, so that is the host, not
the release.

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
| binary_trees / prebuilt | C O2 | 2.442 (2.378–2.519) | 1.977 (1.973–2.039) |
| binary_trees / prebuilt | Code release | 2.896 (2.735–3.251) | 2.500 (2.500–2.500) |
| binary_trees / prebuilt | Rust O3 | 2.626 (2.507–2.717) | 2.418 (2.355–2.496) |
| binary_trees / source | Code interpret | 72.756 (71.818–73.656) | 32.062 (31.832–32.809) |
| dictionary / prebuilt | C O2 | 2.406 (2.159–2.671) | 1.785 (1.785–1.785) |
| dictionary / prebuilt | Code release | 2.351 (2.298–2.594) | 1.625 (1.613–1.625) |
| dictionary / prebuilt | Rust O3 | 1.950 (1.870–1.986) | 2.203 (2.168–2.238) |
| dictionary / source | Code interpret | 15.613 (15.337–16.437) | 30.344 (30.000–30.953) |
| points / prebuilt | C O2 | 0.548 (0.510–0.604) | 1.785 (1.785–1.848) |
| points / prebuilt | Code release | 1.253 (1.187–1.294) | 1.750 (1.746–1.750) |
| points / prebuilt | Rust O3 | 0.938 (0.904–1.002) | 2.184 (2.082–2.223) |
| snapshots / prebuilt | C eager clone | 136.102 (133.004–141.343) | 261.727 (261.727–261.727) |
| snapshots / prebuilt | C explicit COW | 21.597 (20.720–23.505) | 7.352 (7.285–7.352) |
| snapshots / prebuilt | Code automatic COW | 42.915 (40.244–45.303) | 14.250 (14.242–14.250) |
| snapshots / prebuilt | Rust Rc COW | 23.907 (21.899–25.693) | 8.168 (8.090–8.223) |
| snapshots / prebuilt | Rust Vec clone | 150.981 (148.466–156.534) | 262.195 (262.141–262.309) |
| spectral_norm / prebuilt | C O2 | 56.339 (56.218–56.699) | 2.199 (2.090–2.219) |
| spectral_norm / prebuilt | Code release | 88.201 (87.990–94.003) | 1.625 (1.621–1.625) |
| spectral_norm / prebuilt | Rust O3 | 57.130 (56.948–57.663) | 2.109 (2.086–2.223) |
| string_build / prebuilt | C O2 | 1.095 (1.058–1.147) | 1.727 (1.727–1.789) |
| string_build / prebuilt | Code release | 1.087 (1.041–1.180) | 1.746 (1.742–1.746) |
| string_build / prebuilt | Rust O3 | 0.863 (0.819–0.969) | 2.105 (2.105–2.230) |
| sum_squares / compile | C O2 | 24.874 (24.618–26.129) | 24.727 (24.668–24.762) |
| sum_squares / compile | C O3 | 25.956 (24.577–26.406) | 25.270 (25.238–25.352) |
| sum_squares / compile | Code release | 26.858 (26.343–27.107) | 40.699 (40.438–41.273) |
| sum_squares / compile | Rust O3 | 55.073 (55.045–55.703) | 99.422 (98.133–99.902) |
| sum_squares / prebuilt | C O2 | 6.221 (6.182–6.285) | 1.227 (1.223–1.289) |
| sum_squares / prebuilt | C O3 | 6.236 (6.187–6.269) | 1.227 (1.215–1.289) |
| sum_squares / prebuilt | Code release | 5.618 (5.579–5.693) | 1.371 (1.371–1.371) |
| sum_squares / prebuilt | Rust O3 | 5.767 (5.728–5.824) | 2.090 (2.047–2.207) |
| sum_squares / source | Code cold run | 32.391 (31.666–36.695) | 40.332 (40.133–40.688) |
| sum_squares / source | Code interpret | 227.247 (225.979–229.701) | 30.102 (29.816–30.625) |
| sum_squares / source | Code warm run | 6.192 (6.098–6.246) | 2.137 (2.059–2.172) |
| sum_squares / source | Node/V8 | 28.633 (25.901–32.982) | 49.797 (49.781–49.832) |
| sum_squares / source | Python | 696.596 (661.465–832.662) | 10.227 (10.203–10.262) |

### Configuration and document histories

| Program / group | Entry | Median ms (range) | Peak MiB (range) |
|---|---|---:|---:|
| config_4k / prebuilt | C eager | 6.910 (6.212–7.340) | 17.973 (17.973–17.973) |
| config_4k / prebuilt | C shared | 0.406 (0.382–0.463) | 1.473 (1.410–1.473) |
| config_4k / prebuilt | Code automatic | 0.674 (0.652–0.728) | 1.625 (1.621–1.625) |
| config_4k / prebuilt | Rust eager | 6.641 (5.991–7.412) | 18.414 (18.289–18.414) |
| config_4k / prebuilt | Rust shared | 0.549 (0.517–0.605) | 2.164 (2.078–2.227) |
| config_64k / prebuilt | C eager | 120.018 (118.588–122.145) | 261.723 (261.719–261.723) |
| config_64k / prebuilt | C shared | 0.439 (0.398–0.485) | 1.473 (1.410–1.473) |
| config_64k / prebuilt | Code automatic | 4.330 (4.263–4.508) | 1.750 (1.746–1.750) |
| config_64k / prebuilt | Rust eager | 118.107 (116.243–121.121) | 262.156 (262.129–262.168) |
| config_64k / prebuilt | Rust shared | 0.603 (0.554–0.659) | 2.254 (2.223–2.289) |
| document_1m / prebuilt | C eager | 30.044 (27.508–30.611) | 68.473 (68.410–68.473) |
| document_1m / prebuilt | C shared | 30.009 (27.572–31.530) | 67.473 (67.410–67.473) |
| document_1m / prebuilt | Code automatic | 50.855 (48.418–51.790) | 70.496 (70.496–70.504) |
| document_1m / prebuilt | Rust eager | 30.122 (27.954–30.793) | 69.168 (69.141–69.289) |
| document_1m / prebuilt | Rust shared | 29.973 (27.158–31.206) | 68.242 (68.172–68.293) |
| document_64k / prebuilt | C eager | 1.993 (1.872–2.162) | 5.473 (5.469–5.473) |
| document_64k / prebuilt | C shared | 2.060 (1.845–2.156) | 5.348 (5.348–5.348) |
| document_64k / prebuilt | Code automatic | 2.800 (2.615–2.968) | 5.871 (5.871–5.871) |
| document_64k / prebuilt | Rust eager | 2.150 (1.946–2.407) | 6.039 (6.008–6.164) |
| document_64k / prebuilt | Rust shared | 2.120 (1.928–2.318) | 6.043 (6.012–6.184) |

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
