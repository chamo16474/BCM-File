<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License. -->
# ADR 0019: Plan a copy first, fit it to the disk, and go on after a crash

**Status:** accepted for now. To be reviewed by the owner.
**Date:** 2026-12-29
**Deciders:** Buddhimal Chamod Madagedara
**Builds on:** ADR 0004. Its order of steps stays: temporary name first, nothing is removed before its replacement is
complete, nothing is overwritten without a question.

## Context

- 16 small files were copied at once on every drive. On a hard disk or a USB stick this makes the copy slower.
- Files over 1 MB were copied one after the other, also on an SSD that can do more.
- The room at the destination was not looked at. A copy failed after an hour, when the disk was full.
- Questions about names came one by one, in the middle of the work, when nobody sat there any more.
- After a crash the unfinished files were removed, but the user had to begin again.

## Decision

1. **Files at once by kind of disk** (`apilage_fs::disk`). Windows says whether a disk has a head that must move
   (`StorageDeviceSeekPenaltyProperty`) and how it is connected (`StorageDeviceProperty`). The slower side decides.

   | Disk | Files up to 1 MB | Larger files |
   |---|---|---|
   | Hard disk, USB stick | 1 | 1 |
   | Not known | 2 | 1 |
   | Network | 8 | 2 |
   | SSD | 8 | 4 |
   | NVMe SSD | 16 | 4 |

2. **A plan before the first change** (`apilage_ops::plan`). It counts everything and finds all names that are taken. If there
   are several, or if there is not enough room, the job waits for the user. It is a forecast only: the engine still looks
   at every name right before it uses it. An answer "Replace" counts only for exactly the file that was shown.
3. **Going on after a crash.** The journal notes first what the user wanted (format version 2; version 1 is still cleaned
   up). At the next start the clean-up runs as before, and then the app offers to go on. A file at the destination with the
   size and date of its source is compared with it byte by byte, and taken as done only if both are the same.
   **Changed on 2026-12-30:** at first, copies were trusted without that if Windows had not been started again. A test on GitHub
   showed the danger: an older file with the same size and date was taken for the copy, and nobody heard that it was not replaced.
4. **Recycling with progress and Stop.** The shell host answers after each item. Stop is a message, so that Windows finishes
   the item it is busy with. Ending the process would leave it unknown what was done.
5. **Time left and the taskbar.** The time comes from the smoothed speed, after three seconds. The taskbar belongs to Explorer,
   so an own thread talks to it.

## Options considered

### When to look for conflicts
| | Plan first (chosen) | Ask while copying (before) | Copy at once, and check beside it |
|---|---|---|---|
| Complexity | Medium | Low | High |
| Start | Waits for the list of all folders | At once | At once |
| Questions | Together at the start | Spread over the whole time | In the middle, with half the work done |

### How to know what a crashed copy has finished
| | Size and date, then compare the content (chosen) | A record in the journal for each file |
|---|---|---|
| Cost while copying | None | A forced write per file, slow with small files |
| Cost after a crash | Reads the finished files again | None |
| Danger | None known | A record that says more than the disk has |

## Trade-offs

- With very many files on a slow server, the copy begins later than before. In return nobody comes back to a question that
  has waited for hours.
- The numbers of files at once for hard disks, USB sticks and the network are careful guesses. They were not measured, because
  there is no such device here. RustyFiles reports the same direction from its users.
- Compressed or sparse files need less room than counted. So too little room is a question, not a refusal.

## Consequences

- Going on reads everything again that was finished before, on both sides. After a large copy, that can take minutes.
- A move that goes on asks if the copy has less extra data (streams) than the original, instead of deleting the original.
- Going on works file by file. A large file that was half copied begins again.
- Answers from before the crash are not kept. A file that got a new name with "Keep both" is asked about again.
- A copy into its own folder is not offered again, because its new names cannot be found again.
- Undo after going on takes back only what the second run did.
- The date of a folder that the first run made can be the date of the copy.

## Action items

1. [x] Measure one, two and four large files at once on NVMe: four are fastest (`docs/benchmarks.md`, 2026-12-30).
   [ ] Measure small files on a hard disk and a USB stick.
2. [ ] Test a copy to a share with much latency.
3. [ ] Test the Recycle Bin with Stop in CI, where the real one may be used.

## Sources

- [STORAGE_PROPERTY_QUERY](https://learn.microsoft.com/windows/win32/api/winioctl/ns-winioctl-storage_property_query)
- [DEVICE_SEEK_PENALTY_DESCRIPTOR](https://learn.microsoft.com/windows/win32/api/winioctl/ns-winioctl-device_seek_penalty_descriptor)
- [GetDiskFreeSpaceExW](https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-getdiskfreespaceexw)
- [IFileOperationProgressSink](https://learn.microsoft.com/windows/win32/api/shobjidl_core/nn-shobjidl_core-ifileoperationprogresssink)
- [ITaskbarList3](https://learn.microsoft.com/windows/win32/api/shobjidl_core/nn-shobjidl_core-itaskbarlist3)
