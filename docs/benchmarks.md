# Benchmarks

Release builds only. Record the machine, because results depend on it.

**Machine A:** Intel Core i7-13620H, 32 GB RAM, Intel UHD and NVIDIA RTX 3050 Laptop GPUs,
1920 px wide display at 144 Hz, Windows 11 build 26300, mains power.

## Phase 0, 2026-12-24, machine A
Command: `proto-ui --bench` (removed with `prototypes/` on 2026-12-28, last in commit 95d654d). It scrolls 7 rows per frame through a 100,000-row list and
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

## Phase 1 folder reading, 2026-12-24, machine A
100,000 empty files in one new local folder, five runs, just created and therefore cached.

| Measure | Target | Result |
|---|---|---|
| First batch of entries | under 100 ms | 41 to 62 ms, one run 127 ms |
| Full listing | under 300 ms | 157 to 192 ms, one run 253 ms |
| Sorting by name, in memory | none | 105 to 145 ms (was about 300 ms before precomputed keys) |

This measures reading only. Drawing the rows is measured with the main window.

## App start, 2026-12-24

Release build, 12 starts of each version in turn, from process start until the main window
exists. Target: under 500 ms.

| Version | Median | Range |
|---|---|---|
| Before: component library checks for a missing font | 357 ms | 318 to 413 ms |
| After: code font named before the library starts | 189 ms | 139 to 210 ms, first start 1,503 ms |

- The first start of a newly built program is slower. The cause was not examined; a virus scan
  is likely.
- Times vary with the load on the computer: the "before" version had medians of 744 and 761 ms
  in two earlier runs on the same evening.
- This does not yet measure when the first rows are drawn.

## Search, 2026-12-25, machine A

Release build, `cargo run --release -p bcm-search --example speed`: one million invented names in
10,000 folders, the best 200 matches, 15 runs of each search. Target: under 50 ms.

| Search | Found | Median | Worst |
|---|---|---|---|
| `a` | 524,303 | 4.2 ms | 5.4 ms |
| `report` | 120,507 | 3.5 ms | 4.2 ms |
| `annual report` | 7,614 | 3.6 ms | 3.7 ms |
| `98765` | 49 | 9.7 ms | 10.4 ms |
| `*.pdf` | 164,354 | 14.7 ms | 22.1 ms |
| `anrep` (letters in order) | 6,407 | 10.9 ms | 11.7 ms |
| a word that is nowhere | 0 | 11.7 ms | 13.1 ms |

- This measures the search itself. Reading all folders for the first time takes much longer, and
  depends on the disk. Later starts load the stored index.
- The Windows service that would read the NTFS file table directly is not built, because it has
  to be installed by an administrator. Without it, only the first scan is slower.

## Copying, 2026-12-25, machine A

Release build, `cargo run --release -p bcm-ops --example copy_speed`: 10,000 files of 4 KB in 100
folders, on the system drive with virus protection on, 7 runs each in turn. Target: close to
`robocopy /MT:16`.

| Version | Median |
|---|---|
| Before: every file forced to the disk, and renamed one after the other | 15 s |
| After: forced only where something is deleted, several folders at the same time | 5 s |
| `robocopy /MT:16` | 3 s |

- The rest of the difference is the price of a temporary name for each file, and of comparing size,
  dates and extra data of every copy with its original. `robocopy` does neither.
- One folder with very many small files gains less, because Windows changes one folder only one
  file at a time.
- A move to another drive still forces every file to the disk before the original is deleted. It
  is as slow as before, on purpose.

## Processor use in the background, 2026-12-28, machine A

Release build, one window with 13 files, all local drives in the index (697,000 items). Between the
lines "quiet" and "after", another program wrote 60,000 to 70,000 small files in a temporary folder and
deleted them. 100 % is one of 16 logical processors. One run each.

| State | Before | After |
|---|---|---|
| Quiet, 20 s | 6 % | 7 % |
| While the files are written, 25 s | 36 % | 20 % |
| After it, 10 s | 72 % | 3 % |

- Before, Windows had more changes than fit in the list, so all drives were read again, and again while changes went on.
  And each changed folder needed a look at every item of the index.
- The quiet use is not ours: with an index of 13 items it is the same. GPUI wakes the window at every refresh of the
  screen. The index itself needs about 0.1 %.
