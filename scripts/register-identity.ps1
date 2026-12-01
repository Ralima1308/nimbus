# Registers Nimbus's sparse package (app\identity\nimbus-identity.msix) over
# the folder of the built nimbus.exe, which gives it the package identity
# Windows asks of an app that listens to notifications. Run it from the
# repository after `cargo build --release`; -Remove takes the package out.
#
#   powershell -ExecutionPolicy Bypass -File scripts\register-identity.ps1
#
# Once per PC, as an administrator, Windows must trust the certificate first:
#   Import-Certificate -FilePath app\identity\Nimbus.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople

param([switch]$Remove)

$root = Join-Path $PSScriptRoot ".."
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root "target" }
$release = (Resolve-Path (Join-Path $target "release")).Path

Get-AppxPackage Nimbus.Windows | Remove-AppxPackage
if ($Remove) { "Removed"; return }

# The package holds no files: the logo it names is read beside nimbus.exe.
New-Item -ItemType Directory -Force (Join-Path $release "Assets") | Out-Null
# With its forms without the taskbar's accent plate, listed in resources.pri.
Copy-Item (Join-Path $root "app\identity\external\Assets\*.png") (Join-Path $release "Assets") -Force
Copy-Item (Join-Path $root "app\identity\external\resources.pri") $release -Force
Add-AppxPackage -Path (Join-Path $root "app\identity\nimbus-identity.msix") -ExternalLocation $release
(Get-AppxPackage Nimbus.Windows).PackageFullName
