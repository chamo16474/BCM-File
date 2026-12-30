<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License. -->
# 0022: The search index follows the change journal, and has every name once

**Status:** Accepted (2026-12-29). Changes ADR 0005, points 1 and 2.
**Deciders:** the owner chose both goals. How they are reached was decided while building.

## Context
At every start, all folders of all local drives were read again, because nobody had seen what changed while the program was
closed. Windows knows it: NTFS writes every change into a journal. The usual way to read it needs an administrator, and so a
service. And the index kept every name twice, once as it is and once in lowercase.

## Decision
**The journal, without a service.** For every root the index file has the serial number of the drive, the number of its
journal, and a position in it. At the start, only folders that changed after the position are listed again.

- `FSCTL_QUERY_USN_JOURNAL` and `FSCTL_READ_UNPRIVILEGED_USN_JOURNAL` are called on a handle of the folder that is searched,
  opened with `FILE_READ_ATTRIBUTES`. The second one is only in the header `winioctl.h` of the Windows SDK, since Windows 10
  1607, with `FILE_ANY_ACCESS`. It has no page in the documentation. See "What was tried out".
- A record names the folder around an item only by its file number. So the index keeps that number for each folder (8 bytes).
  If another folder has taken over a name, its number differs, and everything in it is read again. This also corrects a fault
  while the program runs: after two folders exchanged their names, each kept the content of the other one in the index.
- Folders are looked at from the outside to the inside. So what was moved away is taken out before its old path is read.
- **The position is never newer than the index.** A full scan asks for it before it reads the first folder. Before every save
  the journal is read up to a new position, because the watchers of Windows can be late.
- When the watchers lose changes, the journal is asked first. Only if it cannot tell, everything is read.

**Everything is read again** if there is no position, no journal or no NTFS; if the drive, the journal or the folder is
another one; if the journal does not go back far enough or ends before the position; if a record has an unknown form; if a
changed folder cannot be read for an unknown reason; if more than 256 MB of the journal, more than 20,000 changed files, or more than a quarter of
all folders (at least 5,000) have to be looked at; and if the last full scan is 7 days old. Only the root in doubt is read, not the others.

**Every name once** (`names.rs`). A name is stored in lowercase, which a search needs, and after it what differs: nothing, one
bit for each letter that is a capital, or in rare cases the whole name in UTF-8 or UTF-16. A search looks at each different name
once, and then at the items. The same query finds the same items with the same scores as before.

## Options considered

| | Journal without rights | Journal with a service | Scan at every start |
|---|---|---|---|
| Work at the start | changed folders | changed folders | all folders |
| Needs an administrator | no | once, to install it | no |
| Documentation | only the name in the header | complete | complete |
| If it does not work | full scan | full scan | - |

## What was tried out
On Windows 11 build 26300 without administrator rights, in a temporary folder on NTFS:

| Question | Answer |
|---|---|
| Which rights does the handle need? | None. It works with 0, `FILE_READ_ATTRIBUTES`, `FILE_LIST_DIRECTORY`, `FILE_TRAVERSE` and `SYNCHRONIZE`. |
| Is a handle of the drive (`\\.\C:`) possible? | Not without rights: opened with 0, the question ends with "Incorrect function". |
| The usual `FSCTL_READ_USN_JOURNAL` | "Access is denied" |
| What is left out of the records? | The name (length 0). The numbers of the item and of its folder, the reason and the attributes are there. |
| Another number of the journal | `ERROR_INVALID_PARAMETER` |
| A position before the first record | `ERROR_JOURNAL_ENTRY_DELETED` |
| A position after the end | **No error**, and nothing is reported. So this is checked before. |
| A file with two names, changed through the second | **Only the folder of the first name is reported.** So files that changed are opened by their number, and if they have more than one name, the folders of all names are listed. |
| A file that the user may not read | is reported |

## Trade-offs
- A call without documentation can change. Every answer is checked, and in doubt everything is read as before.
- ReFS has a journal too, but with numbers of 128 bits. There was no such drive to test with, so it is always read completely.
- Changes by a system that does not write the journal, such as Linux on the same computer, are only seen by the scan every
  7 days. The same is true for a drive that was set back to an older state and then changed until the journal is longer again.
- A file with several names that the user may not even ask for its attributes is only followed in the folder that the journal
  names. Its size in the other folders can be old until the next full scan.

- The result is as after a full scan, except for the dates of folders. NTFS writes the date of a folder into the listing around
  it only some time later, so two full scans can differ in that, too. Folders in which something changed get their real date.

## Consequences
- The file has version 2. An older one is not read, so all drives are read once more after the update.
- One million invented names need 66.7 bytes for each item if all are different, and 38.5 if 70 of 100 are repeated. Before, it
  was 113.7 in both cases (`cargo run --release -p apilage-search --example speed`).
- Deleted items are not saved, so an index that is never scanned does not grow.
- Numbers in a damaged file are all checked, also if its sum is right. Memory is only taken for what is in the file.

## Action items
- [ ] Measure the start with the release build: `APILAGE_LOG=apilage_search=debug` says what is read.
- [ ] Try it with a ReFS drive (Dev Drive), and allow it then.

## Sources
- [Change journals](https://learn.microsoft.com/windows/win32/fileio/change-journals)
- [FSCTL_QUERY_USN_JOURNAL](https://learn.microsoft.com/windows/win32/api/winioctl/ni-winioctl-fsctl_query_usn_journal)
- [READ_USN_JOURNAL_DATA_V1](https://learn.microsoft.com/windows/win32/api/winioctl/ns-winioctl-read_usn_journal_data_v1)
- [USN_RECORD_V2](https://learn.microsoft.com/windows/win32/api/winioctl/ns-winioctl-usn_record_v2)
- [OpenFileById](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-openfilebyid)
- [FindFirstFileNameW](https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-findfirstfilenamew)
- [FILE_ID_BOTH_DIR_INFO](https://learn.microsoft.com/windows/win32/api/winbase/ns-winbase-file_id_both_dir_info)
