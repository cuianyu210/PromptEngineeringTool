# Run as a script, not dot-sourced. Build artifacts are kept separate from sources.
. "$PSScriptRoot/common.ps1"
$oldTarget=$env:CARGO_TARGET_DIR; $oldPath=$env:Path; $oldRust=$env:RUSTFLAGS
Push-Location $Root
try {
  Set-ReleasePathRemapping
  $env:CARGO_TARGET_DIR = "$Root/target"
  Build-Frontend
  & "$Root/node_modules/.bin/tauri.cmd" build --ci --bundles nsis
  Assert-Exit 'Tauri Windows build'
  $version = (Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
  Copy-Item -LiteralPath "target/release/bundle/nsis/PromptForge_${version}_x64-setup.exe" -Destination dist/PromptForge-Setup.exe -Force
  Copy-Item -LiteralPath target/release/PromptForge.exe -Destination dist/PromptForge.exe -Force
  Get-FileHash dist/*.exe | Format-List
} finally { Pop-Location; $env:CARGO_TARGET_DIR=$oldTarget; $env:RUSTFLAGS=$oldRust; $env:Path=$oldPath }
