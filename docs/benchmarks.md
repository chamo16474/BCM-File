# Benchmarks

Release builds only. Record the machine, because results depend on it.

**Machine A:** Intel Core i7-13620H, 32 GB RAM, Intel UHD and NVIDIA RTX 3050 Laptop GPUs,
1920 px wide display at 144 Hz, Windows 11 build 26300, mains power.

## Phase 0, 2026-12-24, machine A
Command: `proto-ui --bench`. It scrolls 7 rows per frame through a 100,000-row list and
measures 1,000 frames after a warm-up.

| Run | Start to second frame | Average | Median | p95 | p99 | Worst | Frames over 16.7 ms |
|---|---|---|---|---|---|---|---|
| 1 | 298 ms | 132.0 fps | 7.1 ms | 11.7 ms | 15.6 ms | 145.4 ms | 8 |
| 2 | 301 ms | 136.0 fps | 7.1 ms | 12.1 ms | 14.2 ms | 18.3 ms | 1 |
| 3 | 274 ms | 134.5 fps | 7.1 ms | 12.2 ms | 14.3 ms | 16.2 ms | 0 |

Limits of this test:
- Rows are generated in memory. It does not measure listing a real folder (Phase 1).
- The cause of the single 145 ms frame in run 1 is unknown. Measure again in Phase 1.
- GPUI limits unfocused windows to 30 fps by default. The benchmark turns that off, because
  its window does not take the focus. The normal app keeps the limit.
