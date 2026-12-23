# Performance and benchmarks

Measured 2026-12-22 on the development machine (Linux 7.2.15-kali-amd64, Intel Core
i7-13700HX, 24 threads, 15.7 GB RAM, release profile, rustc 1.100.1). Numbers vary by
hardware and load. The full methodology and the Newman comparison are in
[BENCHMARKS.md](BENCHMARKS.md).

## Headline numbers

| Metric | Result |
|---|---|
| Startup to first window | 165 to 1,035 ms under Xvfb + software GL (3 runs: 165, 402, 1,035 ms). Real GPU is faster |
| Idle RSS after 1.5 s | ~112 to 126 MB |
| Release binary | 43 MB (LTO thin, opt-level 2) |
| JSON pretty-print | 4.29 MB in 18 ms, ~245 MB/s |
| Request preparation | 2,000 ops in 2.6 ms, ~784 k ops/s |
| Local HTTP throughput (in-process) | ~889 req/s, avg 1.12 ms, p95 1.31 ms |
| `curl` CLI, new process per request | avg 6.41 ms |
| Collection runner vs Newman | ~728 req/s vs ~97 req/s (see BENCHMARKS.md for caveats) |

## Reproduce

```bash
cargo run --release --example bench
cargo build --release
scripts/measure-desktop.sh target/release/apiforge
ls -lh target/release/apiforge
```

## Why the binary is 43 MB

Rust GUI plus rustls, reqwest, tonic/gRPC, Boa JS, resvg, image codecs and the bundled
Inter/JetBrains Mono fonts. `strip` and LTO thin are already on. It is still far
smaller than an Electron app install, which ships a browser runtime.

## Honest gaps

- No side-by-side desktop GUI benchmark against Postman, Bruno or Insomnia on the same
  machine. Only the Newman CLI comparison exists.
- Large-response rendering and streaming-to-disk are not benchmarked.
- Numbers are from one machine, not a matrix of hardware.
