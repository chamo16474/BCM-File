# Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.
# Tests FTP, WebDAV and S3 with the servers of rclone, with encryption. Runs only on the build server.
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This trusts a new certificate, so it runs only in CI.' }
$version = 'v1.76.1'
$name = "rclone-$version-windows-amd64"
$folder = Join-Path $env:RUNNER_TEMP 'storage'
New-Item -ItemType Directory $folder | Out-Null
Invoke-WebRequest "https://downloads.rclone.org/$version/$name.zip" -OutFile "$folder\rclone.zip"
$hash = (Get-FileHash "$folder\rclone.zip" -Algorithm SHA256).Hash
if ($hash -ne 'dd427474e0cdb8bf1461c742340c893f153ec7bede92e5c1c80659248ec1dfa8') { throw "Another file: $hash" }
Expand-Archive "$folder\rclone.zip" $folder
$rclone = "$folder\$name\rclone.exe"

$openssl = "$env:ProgramFiles\Git\usr\bin\openssl.exe"
$pem = "$folder\cert.pem"; $key = "$folder\key.pem"
cmd /c "`"$openssl`" req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=localhost -addext subjectAltName=DNS:localhost -keyout `"$key`" -out `"$pem`" 2>nul"
Import-Certificate $pem -CertStoreLocation Cert:\LocalMachine\Root | Out-Null

$secret = "Aa1$([guid]::NewGuid().ToString('N'))"
foreach ($place in 'ftp', 'dav', 's3\bucket') { New-Item -ItemType Directory "$folder\$place" | Out-Null }
$login = @('--user', 'me', '--pass', $secret, '--cert', $pem, '--key', $key, '--vfs-cache-mode', 'writes')
$servers = @(
    (Start-Process $rclone (@('serve', 'ftp', "$folder\ftp", '--addr', 'localhost:2121') + $login) -PassThru -NoNewWindow),
    (Start-Process $rclone (@('serve', 'webdav', "$folder\dav", '--addr', 'localhost:8443') + $login) -PassThru -NoNewWindow),
    (Start-Process $rclone @('serve', 's3', "$folder\s3", '--addr', 'localhost:9000', '--auth-key', "me,$secret", '--vfs-cache-mode', 'writes') -PassThru -NoNewWindow)
)
Start-Sleep 5
$env:BCM_TEST_SECRET = $secret
bash .github/test.sh -p bcm-remote --test others -- --ignored --nocapture --test-threads=1
$result = $LASTEXITCODE
$servers | Stop-Process
exit $result
