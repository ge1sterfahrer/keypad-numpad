$ErrorActionPreference = 'Stop'

$target = 'x86_64-pc-windows-msvc'
$dist = Join-Path $PSScriptRoot 'dist'
$oldFlags = $env:RUSTFLAGS

Push-Location $PSScriptRoot
try {
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --locked --release --target $target
    if ($LASTEXITCODE -ne 0) { throw "cargo failed with exit code $LASTEXITCODE" }

    New-Item -ItemType Directory -Path $dist -Force | Out-Null
    Copy-Item "target\$target\release\keypad_numpad.dll" "$dist\KeypadNumpad.asi" -Force
    Get-FileHash "$dist\KeypadNumpad.asi" | Format-List Path, Hash
}
finally {
    $env:RUSTFLAGS = $oldFlags
    Pop-Location
}
