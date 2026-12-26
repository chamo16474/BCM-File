<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0010: FTP, WebDAV, S3, phones, Google Drive and Dropbox

**Status:** Accepted (made during unattended work, for review by the owner)

## Context
The plan named `opendal`. It brings `reqwest`, `tokio` and a second TLS implementation for a few
simple protocols. As in decision 0008, whatever is secret or signed should stay with Windows.

## Decision
- `bcm-remote` has one small interface, `Storage`. SFTP, FTP, WebDAV, S3 and phones are behind it.
  Copying, browsing, renaming and deleting are the same code for all of them.
- **HTTPS** goes through WinHTTP, a part of Windows. It checks certificates and knows the proxy.
  It never follows to another address and never logs in with the account of Windows.
- **FTPS** uses `schannel` (MIT, the TLS of Windows). A server without encryption gets no password.
  It starts with "AUTH TLS". The outdated kind on port 990 is refused: a server in
  the tests said that a list was sent although it was not. A full folder would then look empty, and a
  file in it could be replaced.
- **S3** is signed with `hmac` and `sha2`, tested with the example that Amazon has published.
- A certificate that Windows does not trust is always refused. There is no "connect anyway".
- Some WebDAV servers answer that a new folder was made although it was there before. So the app always
  looks first. The servers of `rclone` in the tests showed this.
- FTP and WebDAV without encryption are possible, but the dialog warns in red.
- **Passwords** are kept in memory. If the user ticks "save", they go to the Credential Manager of
  Windows, and only after they have worked.
- **Phones and cameras** (MTP and PTP) use "Windows Portable Devices". Nothing is installed.
- **Copy and paste:** items on a phone, on a server or in an archive have no path that other programs
  could use. BCM Files remembers them itself, together with the number of the Windows clipboard, so
  that a later copy in any program counts more. They can only be pasted in BCM Files.
- **Files that Explorer copied from a phone** are on the clipboard without paths. The shell host lets
  Windows copy them into a new temporary folder in the destination. Then they move to free names, so
  nothing is replaced, and "Stop" leaves no half files.
- A WebDAV server can still create a file after a stopped upload was cleaned up. So the program
  reads the first part of a file before it sends the request, and looks again for 1.5 seconds after a stop.
- **Dropbox** says in a file where its folder is. It appears in the sidebar like OneDrive.
- **Google Drive for desktop** makes a drive. Its files have no mark for "only online". So nothing
  on that drive is read without being asked for: no thumbnails, previews, or search in contents.
- Both use the program of the provider, as the rules say for OneDrive ("use the existing sync folder,
  not the online API"). So no developer account is needed, and we never see a password.

## Consequences
- New crates: `schannel` and `hmac` (which was already used indirectly).
- WebDAV, S3 and phones do not keep the date of a file. The app says so after a copy.
- S3 cannot rename folders. The app says so instead of copying everything behind the scenes.
- Self-signed certificates of a NAS must first be added to Windows by the user.
- Google Drive and Dropbox need their own programs on the PC.
