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
foreach ($place in 'dav', 's3\bucket') { New-Item -ItemType Directory "$folder\$place" | Out-Null }
$login = @('--user', 'me', '--pass', $secret, '--cert', $pem, '--key', $key, '--vfs-cache-mode', 'writes')
$servers = @(
    (Start-Process $rclone (@('serve', 'webdav', "$folder\dav", '--addr', 'localhost:8443') + $login) -PassThru -NoNewWindow),
    (Start-Process $rclone @('serve', 's3', "$folder\s3", '--addr', 'localhost:9000', '--auth-key', "tester,$secret", '--vfs-cache-mode', 'writes') -PassThru -NoNewWindow)
)
# Another program for FTP, because the one of rclone knows only the outdated encryption.
python -m pip install --quiet pyftpdlib==2.0.1 pyopenssl==24.3.0
if ($LASTEXITCODE) { throw 'pyftpdlib could not be installed' }
foreach ($place in 'ftps', 'ftp') { New-Item -ItemType Directory "$folder\$place" | Out-Null }
@'
import sys
from pyftpdlib.authorizers import DummyAuthorizer
from pyftpdlib.handlers import FTPHandler, TLS_FTPHandler
from pyftpdlib.servers import ThreadedFTPServer
folder, secret, cert, key, port = sys.argv[1:]
users = DummyAuthorizer()
users.add_user("me", secret, folder, perm="elradfmwMT")
FTPHandler.authorizer = users
TLS_FTPHandler.certfile, TLS_FTPHandler.keyfile = cert, key
TLS_FTPHandler.tls_control_required = TLS_FTPHandler.tls_data_required = True
ThreadedFTPServer(("localhost", int(port)), TLS_FTPHandler if port == "2121" else FTPHandler).serve_forever()
'@ | Set-Content "$folder\server.py" -Encoding utf8
$servers += Start-Process python @("$folder\server.py", "$folder\ftps", $secret, $pem, $key, '2121') -PassThru -NoNewWindow
$servers += Start-Process python @("$folder\server.py", "$folder\ftp", $secret, $pem, $key, '2122') -PassThru -NoNewWindow
Start-Sleep 5
$env:BCM_TEST_SECRET = $secret
bash .github/test.sh -p bcm-remote --test others -- --ignored --nocapture --test-threads=1
$result = $LASTEXITCODE
$servers | Stop-Process
exit $result
