# Code v3.0.1

Measured on one fresh Ubuntu machine with an Intel Xeon 6975P-C, one program after
another on one processor, with Node.js 22, GCC and Rust as the reports name them.
All **785 samples of 55 entries** are here:
[comparison](comparison/report.json) ([samples](comparison/samples.csv)) and
[kept versions](history/report.json) ([samples](history/samples.csv)).
[What is measured](../../README.md) says what is in the time and what is not.

## Every measured outcome

### Original comparison

| Program / group | Entry | Median ms (range) | Peak MiB (range) |
|---|---|---:|---:|
| binary_trees / prebuilt | C O2 | 2.418 (2.368–2.564) | 1.977 (1.973–2.039) |
| binary_trees / prebuilt | Code release | 2.929 (2.860–2.988) | 2.906 (2.836–2.969) |
| binary_trees / prebuilt | Rust O3 | 2.578 (2.512–2.673) | 2.348 (2.316–2.477) |
| binary_trees / source | Code interpret | 69.289 (68.396–70.176) | 33.824 (33.492–34.660) |
| dictionary / prebuilt | C O2 | 2.466 (2.118–2.942) | 1.785 (1.781–1.848) |
| dictionary / prebuilt | Code release | 2.166 (2.116–2.989) | 1.660 (1.656–1.660) |
| dictionary / prebuilt | Rust O3 | 1.925 (1.867–1.964) | 2.219 (2.129–2.254) |
| dictionary / source | Code interpret | 15.867 (15.702–16.082) | 32.156 (31.570–32.617) |
| points / prebuilt | C O2 | 0.526 (0.499–0.598) | 1.785 (1.781–1.785) |
| points / prebuilt | Code release | 1.332 (1.298–1.373) | 1.785 (1.785–1.785) |
| points / prebuilt | Rust O3 | 0.924 (0.870–0.956) | 2.191 (2.086–2.223) |
| snapshots / prebuilt | C eager clone | 136.897 (132.550–142.734) | 261.727 (261.727–261.727) |
| snapshots / prebuilt | C explicit COW | 21.333 (20.320–21.863) | 7.352 (7.352–7.352) |
| snapshots / prebuilt | Code automatic COW | 51.853 (51.211–52.854) | 14.285 (14.270–14.285) |
| snapshots / prebuilt | Rust Rc COW | 23.107 (21.580–23.510) | 8.121 (8.109–8.246) |
| snapshots / prebuilt | Rust Vec clone | 151.627 (149.511–152.915) | 262.129 (262.094–262.164) |
| spectral_norm / prebuilt | C O2 | 56.480 (56.347–56.674) | 2.199 (2.090–2.219) |
| spectral_norm / prebuilt | Code release | 104.316 (104.073–105.978) | 1.664 (1.660–1.664) |
| spectral_norm / prebuilt | Rust O3 | 57.231 (57.129–57.420) | 2.184 (2.082–2.211) |
| string_build / prebuilt | C O2 | 1.087 (1.052–1.303) | 1.727 (1.723–1.789) |
| string_build / prebuilt | Code release | 1.086 (1.057–1.113) | 1.781 (1.777–1.781) |
| string_build / prebuilt | Rust O3 | 0.859 (0.828–0.918) | 2.145 (2.070–2.230) |
| sum_squares / compile | C O2 | 23.549 (23.238–25.334) | 24.680 (24.543–24.734) |
| sum_squares / compile | C O3 | 25.209 (23.774–25.335) | 25.270 (25.160–25.336) |
| sum_squares / compile | Code release | 26.902 (26.791–27.546) | 43.012 (42.684–43.191) |
| sum_squares / compile | Rust O3 | 53.158 (52.831–53.894) | 98.273 (98.059–99.945) |
| sum_squares / prebuilt | C O2 | 6.214 (6.180–6.285) | 1.227 (1.227–1.227) |
| sum_squares / prebuilt | C O3 | 6.209 (6.180–6.287) | 1.227 (1.227–1.289) |
| sum_squares / prebuilt | Code release | 5.956 (5.929–6.034) | 1.406 (1.406–1.406) |
| sum_squares / prebuilt | Rust O3 | 5.751 (5.710–5.820) | 2.172 (2.051–2.219) |
| sum_squares / source | Code cold run | 33.934 (33.570–34.427) | 42.582 (42.414–42.848) |
| sum_squares / source | Code interpret | 224.753 (214.325–225.998) | 31.902 (31.520–32.684) |
| sum_squares / source | Code warm run | 6.492 (6.439–6.604) | 2.152 (2.059–2.195) |
| sum_squares / source | Node/V8 | 27.884 (26.394–29.480) | 49.797 (49.773–49.832) |
| sum_squares / source | Python | 709.541 (665.908–1081.571) | 10.223 (10.176–10.254) |

### Configuration and document histories

| Program / group | Entry | Median ms (range) | Peak MiB (range) |
|---|---|---:|---:|
| config_4k / prebuilt | C eager | 6.722 (6.150–7.060) | 17.973 (17.910–17.973) |
| config_4k / prebuilt | C shared | 0.401 (0.374–0.421) | 1.473 (1.410–1.473) |
| config_4k / prebuilt | Code automatic | 0.506 (0.483–0.547) | 1.660 (1.660–1.660) |
| config_4k / prebuilt | Rust eager | 6.544 (5.922–7.326) | 18.305 (18.289–18.414) |
| config_4k / prebuilt | Rust shared | 0.534 (0.511–0.755) | 2.164 (2.074–2.227) |
| config_64k / prebuilt | C eager | 118.746 (117.456–119.599) | 261.723 (261.660–261.723) |
| config_64k / prebuilt | C shared | 0.424 (0.394–0.483) | 1.473 (1.410–1.473) |
| config_64k / prebuilt | Code automatic | 0.556 (0.514–0.594) | 1.785 (1.785–1.785) |
| config_64k / prebuilt | Rust eager | 117.441 (116.263–119.245) | 262.160 (262.133–262.289) |
| config_64k / prebuilt | Rust shared | 0.599 (0.539–0.656) | 2.227 (2.191–2.344) |
| document_1m / prebuilt | C eager | 29.495 (27.858–30.942) | 68.473 (68.410–68.473) |
| document_1m / prebuilt | C shared | 29.595 (28.223–30.421) | 67.473 (67.410–67.473) |
| document_1m / prebuilt | Code automatic | 38.951 (36.429–43.868) | 69.531 (69.516–69.535) |
| document_1m / prebuilt | Rust eager | 29.530 (28.035–30.270) | 69.164 (69.145–69.289) |
| document_1m / prebuilt | Rust shared | 29.589 (27.967–30.126) | 68.160 (68.133–68.293) |
| document_64k / prebuilt | C eager | 1.958 (1.838–2.086) | 5.473 (5.410–5.473) |
| document_64k / prebuilt | C shared | 1.977 (1.807–2.091) | 5.348 (5.285–5.348) |
| document_64k / prebuilt | Code automatic | 2.340 (2.142–2.490) | 5.914 (5.910–5.914) |
| document_64k / prebuilt | Rust eager | 2.157 (1.958–2.368) | 6.039 (6.012–6.180) |
| document_64k / prebuilt | Rust shared | 2.059 (1.925–2.291) | 6.105 (6.027–6.168) |
