# Packs dist\pdfres.exe and README.txt into release\PDFres-v<version>.zip.
# Run .\build.ps1 first. Usage:  .\release.ps1
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$m = [regex]::Match([IO.File]::ReadAllText("$PSScriptRoot\Cargo.toml"), '(?m)^version\s*=\s*"([^"]+)"')
$version = $m.Groups[1].Value
$exe = "$PSScriptRoot\dist\pdfres.exe"
if (-not (Test-Path $exe)) { throw 'dist\pdfres.exe not found; run .\build.ps1 first' }

$stage = Join-Path $env:TEMP "pdfres-release-$version"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory $stage | Out-Null
Copy-Item $exe "$stage\pdfres.exe"
Copy-Item "$PSScriptRoot\assets\README.txt" "$stage\README.txt"

New-Item -ItemType Directory -Force "$PSScriptRoot\release" | Out-Null
$zip = "$PSScriptRoot\release\PDFres-v$version.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path "$stage\*" -DestinationPath $zip
Remove-Item -Recurse -Force $stage
Write-Host "Created release\PDFres-v$version.zip"
