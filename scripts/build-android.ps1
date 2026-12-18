. "$PSScriptRoot/common.ps1"
$oldTarget=$env:CARGO_TARGET_DIR; $oldPath=$env:Path; $oldJava=$env:JAVA_HOME; $oldNdk=$env:NDK_HOME; $oldSdk=$env:ANDROID_HOME; $oldRust=$env:RUSTFLAGS
Push-Location $Root
try {
  Android-Environment
  Build-Frontend
  Set-ReleasePathRemapping
  $env:CARGO_TARGET_DIR = "$Root/target-android"
  & "$Root/node_modules/.bin/tauri.cmd" android build --ci --apk --target aarch64
  Assert-Exit 'Tauri Android build'
  $unsigned = @(Get-ChildItem -Path src-tauri/gen/android/app/build/outputs/apk/universal/release -Filter '*-unsigned.apk' -File)
  if ($unsigned.Count -ne 1) { throw 'Expected exactly one unsigned release APK' }
  & "$PSScriptRoot/sign-android.ps1" -Apk $unsigned[0].FullName
} finally {
  Pop-Location; $env:CARGO_TARGET_DIR=$oldTarget; $env:RUSTFLAGS=$oldRust; $env:Path=$oldPath; $env:JAVA_HOME=$oldJava; $env:NDK_HOME=$oldNdk; $env:ANDROID_HOME=$oldSdk
}
