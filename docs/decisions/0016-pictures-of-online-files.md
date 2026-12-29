<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0016: Pictures of files that are only online

**Status:** Accepted for the stored pictures (2026-12-29). Asking the cloud service itself is open, see below.

## Context
- Files in OneDrive that are only online had no thumbnail, and the preview had only a note. File Explorer shows pictures.
- `Instruction.md` forbids downloading such files for thumbnails and previews. The usual way to a picture reads the file.

## What the documentation says
- `WTS_INCACHEONLY`: "Only return the thumbnail if it is cached." [1] So nothing is extracted, and the file is not read.
- `SIIGBF_INCACHEONLY` also never extracts, but can answer with an icon instead of a picture. [2] `SIIGBF_MEMORYONLY` is
  about icons that are already in memory. [2]
- `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`: reading the file causes "at least some" of it to be fetched. [3] Any program
  that opens and reads a placeholder downloads it. [4]
- Cloud services can register their own thumbnail handler for placeholders. [4] [5]
- `IStorageItemProperties.GetThumbnailAsync` has "a special mechanism to obtain thumbnails from the cloud without
  downloading the full file". [6] That is the only promise found. It does not say that *nothing* of the file is
  downloaded, nor what happens if the service has no handler or no picture for a type.
- `thumbcache.h` has `WTS_E_EXTRACTIONPENDING` and `WTS_E_NOSTORAGEPROVIDERTHUMBNAILHANDLER`, but no page explains them.
  Microsoft's answer to a question about the first one is only to try again. [7]

## Decision
- For a file that is only online, the program asks `IThumbnailCache::GetThumbnail` with `WTS_INCACHEONLY`, and nothing else.
- This is a request of its own to the shell host, `StoredThumbnail`. `picture::way` is the only place that chooses, and it
  gives every file that is only online the way `Stored`.
- The shell host looks at the attributes again before every request that reads a file, and refuses it if the file is only
  online. The app knows the attributes from a listing, and OneDrive can free the space of a file at any time.
- Without a stored picture, the icon of the type is shown. It is found by the ending, also for programs and shortcuts,
  because their own icon is inside the file.
- The preview has a line "Only online" with a button "Download and show preview". Only this button downloads. It reads the
  file once from start to end on its own thread, and Windows fetches it. "Always keep on this device" was not used for
  this, because it changes what the user has chosen for the file for all time.
- A missing picture is not asked for again until "Refresh".

## Not done: the thumbnail handler of the cloud service
File Explorer also has pictures for files it has never shown before, because it lets the service make them. The rule says
"never download", and the documentation does not promise that. Comparing the attributes before and after would not be
enough either: a partly downloaded file keeps its mark, and a check afterwards comes too late. So this needs a decision of
the owner, after a test with a OneDrive account made for it.

## Consequences
- Pictures appear for files that File Explorer or another program has shown on this PC before, as long as Windows keeps
  them. Others show their icon.
- Windows may have only a smaller picture than wanted. It is shown in its own size.
- "Stop" takes effect after the part that is being read. Some services deliver a file only as a whole [4], and then the
  download goes on in the background, while the program is free.
- Windows may show its own message about the download, because it cannot know that the user asked for it. [4]
- Files on Google Drive have no mark of their own (see 0010), and are treated in the same way.
- Files on servers that only this program reaches are unknown to Windows. They keep the note.

## Sources
1. <https://learn.microsoft.com/windows/win32/api/thumbcache/ne-thumbcache-wts_flags>
2. <https://learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-ishellitemimagefactory-getimage>
3. <https://learn.microsoft.com/windows/win32/fileio/file-attribute-constants>
4. <https://learn.microsoft.com/windows/win32/cfapi/build-a-cloud-file-sync-engine>
5. <https://learn.microsoft.com/uwp/schemas/appxpackage/uapmanifestschema/element-desktop3-thumbnailproviderhandler>
6. <https://learn.microsoft.com/uwp/api/windows.storage.istorageitemproperties.getthumbnailasync>
7. <https://learn.microsoft.com/answers/questions/1635158/what-does-the-wts-e-extractionpending-hresult-retu>
