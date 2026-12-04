# Performance baseline (T-07)

This baseline records the cost of representative model, analysis, file, and export operations. It helps track responsiveness on a range of hardware and is diagnostic evidence, not a release speed guarantee. See the [project principles](mission.md) for the shared-model workflow these operations support.

On computers with about 4 GB of RAM or less, the application enables a lighter mode automatically. It removes continuous animations and reduces undo memory from 128 MiB to 32 MiB. A person can change that setting, and Trazo remembers the choice.

## Reproduce the benchmark

`trazo --bench` runs a deterministic synthetic scenario without opening a window or reading a person's project files. The model contains three floors, 585 walls in total (195 on the active floor), four rooms, 88 openings, and 414 objects. The benchmark measures model construction, spatial indexing, snapping and selection, incremental editing, undo and redo, structural analysis, quantities, ZIP project save and load, and SVG generation.

```sh
cargo run -- --bench
cargo run -- --bench --bench-out target/bench.json
```

`--bench-out` writes the same results as JSON for automated comparison. Execution and write failures return a nonzero exit code. Compare timings only on the same machine, build profile, and Rust version; they are not hard CI limits.

## Initial measurement — 24 November 2026

Median of three consecutive runs after the build, using the `dev` profile and `CARGO_INCREMENTAL=0`. Machine: AMD Athlon 3000G (2 cores, 4 threads), 15.9 GiB RAM, Windows 11 Pro 10.0.26300, `rustc 1.99.1`.

| Operation | Median |
| --- | ---: |
| Build model | 473.56 ms |
| XY spatial index | 2.34 ms |
| Snap and pick, 20 queries | 23.33 ms (1.17 ms/query) |
| Incremental edit and validation | 4.36 ms |
| Undo and redo with structural sharing | 3.87 ms |
| Structural report | 301.75 ms |
| Three-floor quantities | 3.80 ms |
| Save `.trazo` ZIP | 115.14 ms |
| Load `.trazo` ZIP | 64.17 ms |
| Generate vector SVG | 24.53 ms |

The model JSON measured 229,691 bytes; its `.trazo` container measured 48,625 bytes, a 4.72× size reduction. SVG timing covers vector generation, not GPU presentation in the window.

## Regression coverage and frame pacing

`cargo test --all-targets --all-features` includes headless `egui_kittest` coverage for the start page, structure, What-if simulation, electrical design, safety, sheets, quantities, and templates. It also includes a hostile-input sweep across MCP tools and the 585-wall scenario. CI runs these tests on the configured platforms.

Continuous animations request repaints through `FramePacer`; input events wake the interface immediately. Vsync is on by default. `TRAZO_VSYNC=0` disables it for diagnostics, `TRAZO_MAX_FPS=30` limits animation cadence, and `TRAZO_RENDERER=llvmpipe` (or `WARP`) reduces load for software rendering. The pacer measurement covers UI work on the CPU, not GPU presentation time.
