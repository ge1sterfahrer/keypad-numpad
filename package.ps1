# Builds the plugin and packs what a player needs into dist\KeypadNumpad-<version>.zip.
$ErrorActionPreference = 'Stop'

& "$PSScriptRoot\build.ps1"

$metadata = cargo metadata --manifest-path "$PSScriptRoot\Cargo.toml" --locked --no-deps --format-version 1
if ($LASTEXITCODE -ne 0) { throw "cargo failed with exit code $LASTEXITCODE" }
$version = ($metadata | ConvertFrom-Json).packages[0].version

$zip = "$PSScriptRoot\dist\KeypadNumpad-$version.zip"
$files = "$PSScriptRoot\dist\KeypadNumpad.asi", "$PSScriptRoot\README.md", "$PSScriptRoot\licenses"
Compress-Archive -Path $files -DestinationPath $zip -Force
Get-FileHash $zip | Format-List Path, Hash
