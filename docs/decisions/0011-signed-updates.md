<!-- Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved. -->
# 0011: Updates are installed only with the owner's signature

**Status:** Accepted (made during unattended work, for review by the owner)

## Context
The app can already ask GitHub for the newest version. To install it, the app has to run a program
from the internet. HTTPS shows that the file came from GitHub. It does not show that the owner made
it: somebody with access to the GitHub account could publish another file.

## Decision
- A release has `SHA256SUMS.txt` and its signature, `SHA256SUMS.sig` (ECDSA P-256 with SHA-256).
  Windows itself makes and checks the signature (CNG). A published example of RFC 6979 is a test.
- `cargo xtask update-key` makes the key pair. Only the owner runs it. The public key goes to
  `UPDATE_KEY` in `provenance.rs`, the secret key to the GitHub secret `BCM_UPDATE_KEY`.
- The app asks first, then downloads the setup, checks the signature, the checksum and that the
  version is newer, and only then starts the setup.
- Without a key in the program, and for the portable version, the app only opens the release page.

## Consequences
- Until the owner makes a key, updates are not installed by the app.
- If the secret key is lost, old versions cannot check new releases. They must be updated by hand.
- The key is a secret of GitHub, so the build server can sign. Someone who controls the repository
  and its secrets can still sign. Keeping the key off GitHub is safer, but every release is then
  signed by hand.
- This does not replace a code signing certificate. SmartScreen still warns without one.
