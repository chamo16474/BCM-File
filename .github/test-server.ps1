# Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.
# Tests SFTP with the OpenSSH server of Windows. Runs only on the build server.
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This adds a user and starts a server, so it runs only in CI.' }
if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) {
    Add-WindowsCapability -Online -Name 'OpenSSH.Server~~~~0.0.1.0' | Out-Null
}
$password = "Aa1!$([guid]::NewGuid())"
New-LocalUser apilage-sftp -Password (ConvertTo-SecureString $password -AsPlainText -Force) | Out-Null
Add-LocalGroupMember Users apilage-sftp
# Windows Server 2025 admits only this group and administrators.
if (Get-LocalGroup 'OpenSSH Users' -ErrorAction SilentlyContinue) {
    Add-LocalGroupMember 'OpenSSH Users' apilage-sftp
}
Start-Service sshd
$env:APILAGE_TEST_SERVER = 'apilage-sftp@localhost'
$env:APILAGE_TEST_PASSWORD = $password
bash .github/test.sh -p apilage-remote --test server -- --ignored --nocapture
exit $LASTEXITCODE
