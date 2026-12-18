param([Parameter(Mandatory=$true)][string]$Apk)
. "$PSScriptRoot/common.ps1"
Android-Environment
$tools = "$env:ANDROID_HOME/build-tools/37.0.0"
$directory = Join-Path $env:LOCALAPPDATA 'PromptForge-Signing'
$store = Join-Path $directory 'release.p12'
$sealed = Join-Path $directory 'password.dpapi'
$out = Join-Path $Root 'dist/PromptForge.apk'
if (!(Test-Path -LiteralPath $Apk -PathType Leaf)) { throw 'Unsigned APK missing' }
& "$tools/zipalign.exe" -c -P 16 4 $Apk
Assert-Exit 'APK alignment'
# A separate local signing identity, never the runtime Keystore key. Persist
# the password only through Windows current-user DPAPI. Never replace a key.
New-Item -ItemType Directory -Force $directory | Out-Null
if ((Test-Path -LiteralPath $store) -xor (Test-Path -LiteralPath $sealed)) { throw 'Incomplete signing identity. Restore the original files before signing.' }
try {
  if (!(Test-Path -LiteralPath $store)) {
    $bytes = New-Object byte[] 32
    $rng=[Security.Cryptography.RandomNumberGenerator]::Create(); $rng.GetBytes($bytes); $rng.Dispose()
    $env:PROMPTFORGE_SIGN_ONCE = [Convert]::ToBase64String($bytes)
    $secure = ConvertTo-SecureString $env:PROMPTFORGE_SIGN_ONCE -AsPlainText -Force
    $secure | ConvertFrom-SecureString | Set-Content -LiteralPath $sealed -Encoding Ascii
    & "$env:JAVA_HOME/bin/keytool.exe" -genkeypair -storetype PKCS12 -keystore $store -storepass:env PROMPTFORGE_SIGN_ONCE -keyalg RSA -keysize 3072 -validity 10000 -alias promptforge -dname 'CN=PromptForge Local Release' -noprompt
    Assert-Exit 'Android signing key creation'
  } else {
    $secure=Get-Content -LiteralPath $sealed | ConvertTo-SecureString
    $env:PROMPTFORGE_SIGN_ONCE = [System.Net.NetworkCredential]::new('', $secure).Password
  }
  & "$tools/apksigner.bat" sign --ks $store --ks-key-alias promptforge --ks-pass env:PROMPTFORGE_SIGN_ONCE --v4-signing-enabled false --out $out $Apk
  Assert-Exit 'APK signing'
} finally { $env:PROMPTFORGE_SIGN_ONCE=$null; if($secure){$secure.Dispose()} }
& "$tools/apksigner.bat" verify --verbose --print-certs $out
Assert-Exit 'Verify APK signature'
& "$tools/zipalign.exe" -c -P 16 4 $out
Assert-Exit 'Verify signed APK alignment'
Get-FileHash -LiteralPath $out | Format-List
