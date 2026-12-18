[CmdletBinding()]
param([switch]$Offline, [string]$Artifacts)
$ErrorActionPreference = 'Stop'
$ui = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
if (-not $Artifacts) { $Artifacts = Join-Path $ui '.delivery' }
$delivery = [IO.Path]::GetFullPath($Artifacts)
$check = Join-Path $delivery 'check'
New-Item -ItemType Directory -Force "$check/core/src", "$check/src" | Out-Null
$manifest = [IO.File]::ReadAllText((Join-Path $ui 'Cargo.toml'))
$manifest = $manifest -replace 'version.workspace\s*=\s*true', 'version = "0.1.0"'
$manifest = $manifest -replace 'edition.workspace\s*=\s*true', 'edition = "2021"'
$manifest = $manifest -replace 'forge-core.workspace\s*=\s*true', 'forge-core = { path = "core" }'
$manifest = $manifest -replace 'serde.workspace\s*=\s*true', 'serde = { version = "1", features = ["derive"] }'
$manifest = $manifest -replace 'serde_json.workspace\s*=\s*true', 'serde_json = "1"'
$manifest += @'

[workspace]
[lib]
name = "forge_ui"
path = "UI_SOURCE_ROOT/src/lib.rs"
[[bin]]
name = "forge-ui"
path = "UI_SOURCE_ROOT/src/main.rs"
[profile.dev]
debug = 0
'@
$manifest = $manifest.Replace('UI_SOURCE_ROOT', $ui.Replace('\','/'))
[IO.File]::WriteAllText("$check/Cargo.toml", $manifest)
@'
[package]
name = "forge-core"
version = "0.1.0"
edition = "2021"
[dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
'@ | Set-Content "$check/core/Cargo.toml" -Encoding utf8
Copy-Item -LiteralPath (Join-Path $ui '../core/src/lib.rs') -Destination "$check/core/src/lib.rs" -Force
Copy-Item -LiteralPath (Join-Path $ui 'src/ipc.js') -Destination "$check/src/ipc.js" -Force
$oldHome = $env:CARGO_HOME
$env:CARGO_HOME = Join-Path $ui '.delivery/cargo-home'
$flags = @()
if ($Offline) { $flags += '--offline' }
Start-Transcript -Path (Join-Path $delivery 'VERIFICATION.txt') -Force | Out-Null
try {
    & rustfmt --check --edition 2021 "$ui/src/main.rs" "$ui/src/lib.rs" "$ui/src/model.rs" "$ui/src/ipc.rs" "$ui/src/app.rs"
    if ($LASTEXITCODE -ne 0) { throw 'Rust formatting check failed' }
    & cargo check @flags --manifest-path "$check/Cargo.toml" --target wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) { throw 'WASM check failed' }
    & cargo test @flags --manifest-path "$check/Cargo.toml" --lib
    if ($LASTEXITCODE -ne 0) { throw 'UI unit tests failed' }
    & node --test "$ui/tests/ipc.test.mjs"
    if ($LASTEXITCODE -ne 0) { throw 'IPC bridge tests failed' }
    Write-Host 'PASS: UI-only checks. No root configuration, lockfile, or other package was modified by this script.'
} finally {
    Stop-Transcript | Out-Null
    $env:CARGO_HOME = $oldHome
}
