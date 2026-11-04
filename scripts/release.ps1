# Builds Nimbus and its installer and puts the installer into a GitHub release
# of the private repository Ralima1308/nimbus: v<version>, the version of
# app\Cargo.toml. Run it on main, clean and equal to origin/main, after the
# version was raised in a PR:
#
#   powershell -ExecutionPolicy Bypass -File scripts\release.ps1 [-Notes "..."]
#
# The notes default to the subject of the last commit. Needs gh (logged in)
# and NSIS 3.11 where Tauri puts it (%LOCALAPPDATA%\tauri\NSIS).

param([string]$Notes)

$repo = "Ralima1308/nimbus"
$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root "target" }
$makensis = Join-Path $env:LOCALAPPDATA "tauri\NSIS\makensis.exe"
# git's and gh's output is UTF-8 (commit subjects with umlauts).
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false

function Stop-Release([string]$text) {
  Write-Host $text
  exit 1
}

Set-Location $root
$branch = git rev-parse --abbrev-ref HEAD
if ($branch -ne "main") { Stop-Release "Not on main: $branch" }
if (git status --porcelain) { Stop-Release "Working tree not clean" }
git fetch --quiet origin main
if ($LASTEXITCODE -ne 0) { Stop-Release "git fetch origin main failed" }
$head = git rev-parse HEAD
if ($head -ne (git rev-parse origin/main)) { Stop-Release "main is not equal to origin/main" }

$private = gh repo view $repo --json isPrivate --jq .isPrivate
if ($private -ne "true") { Stop-Release "$repo is not private (isPrivate: $private)" }

$version = (Select-String -Path (Join-Path $root "app\Cargo.toml") -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$tag = "v$version"
gh release view $tag -R $repo *> $null
if ($LASTEXITCODE -eq 0) { Stop-Release "Release $tag exists already: raise the version in app\Cargo.toml in a PR first" }
if (-not (Test-Path $makensis)) { Stop-Release "NSIS not found: $makensis" }

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { Stop-Release "cargo build failed" }
$release = (Resolve-Path (Join-Path $target "release")).Path
& $makensis /V2 /WX "/DVERSION=$version" "/DRELEASE=$release" (Join-Path $root "installer\nimbus.nsi")
if ($LASTEXITCODE -ne 0) { Stop-Release "makensis failed" }
$setup = Join-Path $release "installer\Nimbus_${version}_x64-setup.exe"

if (-not $Notes) { $Notes = git log -1 --format=%s }
# Through a file: Windows PowerShell drops quotes inside arguments to programs.
$notesFile = Join-Path $env:TEMP "nimbus-release-notes.txt"
[System.IO.File]::WriteAllText($notesFile, $Notes, (New-Object System.Text.UTF8Encoding $false))
gh release create $tag $setup -R $repo --target $head --title "Nimbus $version" --notes-file $notesFile
$created = $LASTEXITCODE
Remove-Item $notesFile
if ($created -ne 0) { Stop-Release "gh release create failed" }
"Released $tag"
