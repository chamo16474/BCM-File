<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0008: Servers over SFTP use the OpenSSH program of Windows

**Status:** Accepted (made during unattended work, for review by the owner)

## Context
The plan named `russh` and `opendal`. Both bring a complete SSH implementation into the app:
keys, known servers, algorithms and their security updates would become our responsibility.
Several of the needed cryptography crates also have licenses that `deny.toml` does not allow.

## Decision
- Windows includes OpenSSH. `ssh.exe -s <server> sftp` gives a pipe to the SFTP service of a
  server. The crate `bcm-remote` speaks only SFTP version 3 (about 500 lines) over that pipe.
- The encryption, the keys in `.ssh`, the settings in `.ssh/config` and the list of known
  servers stay with OpenSSH, and get their updates from Windows.
- OpenSSH asks for passwords and unknown servers through `bcm-shell-host.exe`. The answer goes
  straight back to OpenSSH. Nothing is stored, and the default answer about an unknown server is No.
- A server folder has a path such as `\\sftp:\user@server\folder`. No real share can have a
  colon in its name. So each server has its own worker thread, tabs, history and favorites work,
  and such a path can never reach a real server by accident.
- Only commands that were checked work on a server: browse, copy to and from this PC, new folder,
  rename, delete (always asks), open a copy. All others are refused, and a test goes through
  every command.
- User and server names are checked for letters that could be an option for `ssh.exe`.

## Consequences
- No new dependency.
- The OpenSSH client is an optional feature of Windows. It is there by default. If it is
  missing, the app says where to add it.
- A server that asks for a password asks again when a copy needs a second connection. Keys avoid this.
- Not possible yet: moving to a server, searching on it, previews, and saving an opened file back.
- FTP, S3, Google Drive and Dropbox need other programs or an account, and are not built.
  WebDAV works through "Map a network drive", because Windows supports it itself.
