$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
function Assert-Exit([string]$Step) {
  if ($LASTEXITCODE -ne 0) { throw "$Step failed (exit $LASTEXITCODE)" }
}
function Build-Frontend {
  if (!(Test-Path -LiteralPath "$Root/node_modules/.bin/tauri.cmd")) { npm.cmd ci --no-audit --no-fund; Assert-Exit 'npm ci' }
  $localTools = Join-Path $Root '.work/tools'
  if (Test-Path -LiteralPath "$localTools/trunk.exe") { $env:Path = "$localTools;$env:Path" }
  if (!(Get-Command trunk -ErrorAction SilentlyContinue)) { throw 'Install Trunk first: cargo install trunk --locked --version 0.22.2' }
  Push-Location "$Root/crates/ui"
  try {
    trunk build --release --locked
    Assert-Exit 'Leptos/WASM'
  } finally { Pop-Location }
  New-Item -ItemType Directory -Force "$Root/dist" | Out-Null
}
function Android-Environment {
  if (!$env:JAVA_HOME) { $env:JAVA_HOME = "$env:ProgramFiles/Android/Android Studio/jbr" }
  if (!$env:ANDROID_HOME) { $env:ANDROID_HOME = "$env:LOCALAPPDATA/Android/Sdk" }
  if (!$env:NDK_HOME) { $env:NDK_HOME = "$env:ANDROID_HOME/ndk/27.2.12479018" }
  foreach($item in @("$env:JAVA_HOME/bin/keytool.exe", "$env:NDK_HOME/toolchains/llvm", "$env:ANDROID_HOME/build-tools/37.0.0/apksigner.bat")) {
    if (!(Test-Path -LiteralPath $item)) { throw "Android prerequisite missing: $item" }
  }
  $env:Path = "$env:JAVA_HOME/bin;$env:Path"
}

function Set-ReleasePathRemapping {
  # Avoid embedding local usernames and checkout paths in PE/DWARF metadata.
  $userHome = [IO.Path]::GetFullPath($env:USERPROFILE).TrimEnd('\')
  $root = [IO.Path]::GetFullPath($Root).TrimEnd('\')
  $env:RUSTFLAGS = "--remap-path-prefix=$userHome=/build-user --remap-path-prefix=$root=/src"
}

