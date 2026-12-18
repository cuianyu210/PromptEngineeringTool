param(
    [ValidateSet('Windows', 'Release', 'Android', 'Format', 'All')]
    [string]$Mode = 'Windows',
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$verification = Join-Path $root '.verification'
$crate = Join-Path $verification 'crate'
New-Item -ItemType Directory -Force $crate | Out-Null

# Isolate Cargo.lock/build products from the multi-agent parent workspace.
@'
[workspace]
members = ["crate"]
resolver = "2"
[profile.dev]
debug = 0
[profile.release]
opt-level = 2
strip = true
'@ | Set-Content -Encoding utf8 (Join-Path $verification 'Cargo.toml')
(Get-Content -Raw (Join-Path $root 'Cargo.toml')).
    Replace('version.workspace = true', 'version = "0.1.0"').
    Replace('edition.workspace = true', 'edition = "2021"') |
    Set-Content -Encoding utf8 (Join-Path $crate 'Cargo.toml')
Copy-Item -LiteralPath (Join-Path $root 'build.rs') -Destination $crate -Force
foreach ($dir in @('src', 'android', 'windows')) {
    # Copy only authored sources; never copy Android build caches or generated APIs.
    $source = Join-Path $root $dir
    Get-ChildItem -LiteralPath $source -Recurse -File | Where-Object {
        $_.FullName -notmatch '[\\/](\.gradle|\.tauri|build)[\\/]'
    } | ForEach-Object {
        $relative = [IO.Path]::GetRelativePath($root, $_.FullName)
        $dest = Join-Path $crate $relative
        New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
        Copy-Item -LiteralPath $_.FullName -Destination $dest -Force
    }
}
$manifest = Join-Path $crate 'Cargo.toml'
$results = [Collections.Generic.List[object]]::new()
$failed = $false

function Run-Step([string]$Name, [string]$Command, [string[]]$Arguments) {
    $log = Join-Path $verification "$Name.log"
    "COMMAND: $Command $($Arguments -join ' ')" | Set-Content -Encoding utf8 $log
    & $Command @Arguments 2>&1 | Tee-Object -FilePath $log -Append
    $exitCode = $LASTEXITCODE
    "EXIT_CODE: $exitCode" | Add-Content -Encoding utf8 $log
    $results.Add([pscustomobject]@{ name=$Name; exit_code=$exitCode; log=$log })
    if ($exitCode -ne 0) { $script:failed = $true }
}

# Reuse a task-local Cargo home when present; otherwise respect the caller's setup.
$localCargo = Join-Path $verification 'cargo-home'
if (Test-Path -LiteralPath $localCargo) { $env:CARGO_HOME = $localCargo }
$env:CARGO_TARGET_DIR = Join-Path $verification 'target'
$offlineArgs = @()
if ($Offline) { $offlineArgs += '--offline' }

if ($Mode -in @('Format', 'All')) {
    Run-Step 'format' 'rustfmt' @('--edition', '2021', '--check',
        (Join-Path $root 'src/lib.rs'), (Join-Path $root 'build.rs'))
}
if ($Mode -in @('Windows', 'All')) {
    Run-Step 'windows-tests' 'cargo' (@('test', '--manifest-path', $manifest, '--lib') + $offlineArgs)
    Run-Step 'windows-clippy' 'cargo' (@('clippy', '--manifest-path', $manifest,
        '--all-targets') + $offlineArgs + @('--', '-D', 'warnings'))
}
if ($Mode -in @('Release', 'All')) {
    Run-Step 'windows-release-tests' 'cargo' (@('test', '--manifest-path', $manifest,
        '--lib', '--release') + $offlineArgs)
}
if ($Mode -in @('Android', 'All')) {
    $sdk = $env:ANDROID_HOME
    if (!$sdk) { $sdk = $env:ANDROID_SDK_ROOT }
    if (!$sdk) { throw 'Set ANDROID_HOME to an Android SDK with the NDK installed.' }
    $ndk = Get-ChildItem -LiteralPath (Join-Path $sdk 'ndk') -Directory |
        Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
    if (!$ndk) { throw 'Install an Android NDK before running the Android check.' }
    $bin = Join-Path $ndk.FullName 'toolchains/llvm/prebuilt/windows-x86_64/bin'
    $env:CC_aarch64_linux_android = Join-Path $bin 'aarch64-linux-android24-clang.cmd'
    $env:CXX_aarch64_linux_android = Join-Path $bin 'aarch64-linux-android24-clang++.cmd'
    $env:AR_aarch64_linux_android = Join-Path $bin 'llvm-ar.exe'
    $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = $env:CC_aarch64_linux_android
    Run-Step 'android-rust-check' 'cargo' (@('check', '--manifest-path', $manifest,
        '--target', 'aarch64-linux-android', '--lib') + $offlineArgs)
}
$results | ConvertTo-Json -Depth 4 | Set-Content -Encoding utf8 (Join-Path $verification 'results.json')
if ($failed) { exit 1 }
