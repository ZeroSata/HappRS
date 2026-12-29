# Package only the explicit runtime files. The lab tests and guest launcher stay outside.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Source,
    [Parameter(Mandatory)][ValidatePattern('^HappRS-[0-9.]+-windows-x64-[a-f0-9]+$')][string]$Name,
    [Parameter(Mandatory)][ValidatePattern('^P(44|50)-[a-f0-9]+-\d{14}$')][string]$Tag
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$dest = (New-Item -ItemType Directory -Path "$PSScriptRoot\..\..\target\dist\$Tag").FullName
$zip = "$dest\$Name.zip"
$payload = @('happrs.exe','xray.exe','wintun.dll','LICENSE-Wintun','LICENSE','LICENSE-circle-flags','LICENSE-lucide','README.txt')
Copy-Item -LiteralPath "$PSScriptRoot\Portable.txt" -Destination "$Source\README.txt"
$payload | ForEach-Object {
    "$((Get-FileHash -LiteralPath "$Source\$_" -Algorithm SHA256).Hash)  $_"
} | Set-Content -Encoding ASCII "$Source\SHA256SUMS.txt"
$payload += 'SHA256SUMS.txt'
$paths = $payload | ForEach-Object { Join-Path $Source $_ }
Compress-Archive -LiteralPath $paths -DestinationPath $zip -CompressionLevel Optimal
Expand-Archive -LiteralPath $zip -DestinationPath "$dest\check"
$actual = Get-ChildItem -LiteralPath "$dest\check" -Force
if (Compare-Object $payload $actual.Name -CaseSensitive) { throw 'Unexpected ZIP contents' }
foreach ($file in $payload) {
    if ((Get-FileHash "$dest\check\$file").Hash -ne (Get-FileHash "$Source\$file").Hash) {
        throw "Archive verification failed for $file"
    }
}
"$((Get-FileHash -LiteralPath $zip).Hash)  $Name.zip" | Set-Content -Encoding ASCII "$zip.sha256"
Write-Host "Verified $zip"
