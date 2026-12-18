# forge-platform

Implements the four unchanged signatures in `crates/core/CONTRACT.md`, for Tauri 2.

## Host integration (the app owner performs these steps)

```rust,ignore
tauri::Builder::default()
    .plugin(tauri_plugin_clipboard_manager::init())
    .plugin(forge_platform::init());
```

Keep `tauri-plugin-clipboard-manager = "2"` in the host's dependencies, as planned.
This crate never registers a second clipboard plugin. Missing clipboard registration
returns a Chinese error instead of panicking. `copy_text` uses the native plugin,
not JavaScript, the browser clipboard, or a subprocess. It writes only the text
requested by the caller, including empty strings and Unicode. Do not use it to
automatically copy stored credentials.

### Android

* Set the app identifier/applicationId to **`com.promptforge.app`**. Generate the
  Android project yourself using the normal Tauri CLI. No files under `src-tauri/gen`
  are supplied or changed by this crate.
* Requirements: Android API **24+**, compile SDK **36**, Build-Tools **36.0.0**,
  JDK **17/21** (isolated plugin tests; see root README for host build) and a compatible Android Gradle Plugin/Kotlin toolchain.
  The Keystore APIs themselves require API 23; Tauri 2's
  application minimum is 24. The plugin uses no extra Android permissions.
* Register `forge_platform::init()` on **all platforms**, not only desktop. Its
  `build.rs` uses `tauri_plugin::Builder::android_path("android")` and `links` metadata;
  Rust calls `register_android_plugin("com.promptforge.app.platform", "ForgePlatformPlugin")`.
  The Tauri build attaches this native library automatically. Do not copy Kotlin
  sources into generated app directories or manually instantiate the Kotlin plugin.
* **All three synchronous functions must run on a worker**, not the setup/UI/event
  thread. Use an async host command and `tauri::async_runtime::spawn_blocking`:

  ```rust,ignore
  // Inside the host's async command/service:
  let bytes = tauri::async_runtime::spawn_blocking(move || {
      forge_platform::protect(&app, &plain)
  }).await.map_err(|_| "凭据工作线程失败".to_string())??;
  ```

  `unprotect` and `copy_text` follow the same pattern. The plugin rejects calls
  from its setup thread to prevent a synchronous bridge deadlock. Do not hold a
  store/UI mutex across the bridge call. On Windows the calls can be synchronous.
* If your generated build uses release minification, the supplied
  `consumer-rules.pro` keeps Tauri's reflection-loaded plugin and argument class.
* Disable backup for the credential database or explicitly exclude it in your
  host's Android backup/data-extraction rules. Android Keystore keys are not
  portable; restored ciphertext without its original key must prompt for credentials
  again. The host must not overwrite saved credentials after a failed decryption.
* No `forge-platform` WebView capability is needed: there is intentionally no
  JavaScript crypto API. Even calls bypassing ACL are rejected before the Android
  fallback. The host can expose its existing `copy_text` command; no broad direct
  clipboard read permission is necessary for a native Rust write.

After generating/building the app, run the supplied Android instrumentation tests
on an emulator and a real device. Use the Gradle module path shown by `gradlew projects`
(normally `:forge-platform`):

```powershell
./gradlew.bat :forge-platform:connectedDebugAndroidTest
```

Also verify in the actual host: save/restart/decrypt; Unicode/empty clipboard writes;
release build with shrinking; no ANR when saving; uninstall/reinstall or restoring
a database returns a credential error instead of a new/plaintext key. Instrumentation
uses unique test aliases and never deletes the application's key.

## Protection and limits

* Windows: `CryptProtectData` / `CryptUnprotectData` with
  `CRYPTPROTECT_UI_FORBIDDEN`, **without** `CRYPTPROTECT_LOCAL_MACHINE`.
  Fixed application entropy provides domain separation, not a secret or same-user
  process isolation. DPAPI output allocations are wiped and `LocalFree`d with RAII.
* Android: AES-256-GCM, fresh provider-generated 96-bit IV, 128-bit tag, Keystore
  alias `com.promptforge.app.credentials.v1`, AAD bound to app/format/platform.
  The AES key never leaves Android Keystore. Hardware backing is device-dependent;
  this does not claim StrongBox, mandatory biometric authentication, or protection
  from a compromised app process. Decryption never creates/replaces a missing key.
* Binary envelope: `PFGS | version=1 | backend (1=DPAPI, 2=Keystore) | payload`.
  Android payload is `12-byte IV | ciphertext | 16-byte GCM tag`; Windows payload
  is the opaque DPAPI blob. Unknown versions/backend, truncation and oversized input
  fail closed. Maximum plaintext is **1 MiB**; empty/binary/Unicode data are supported.
* No plaintext fallback, file-based AES key, logs of secrets, or cross-platform
  ciphertext migration. Callers own/wipe their plaintext buffers after use. Temporary
  native buffers are cleared where practical, but managed/JSON string copies cannot
  be guaranteed erased.
* DPAPI does not authenticate every byte of its opaque metadata and can ignore
  trailing data. Tests require mutations to reject or return **exactly the original
  authenticated plaintext**, never a forged plaintext; they do not mistake metadata
  canonicalization for a DPAPI security guarantee. The outer format header is strict.

## Validation

Run `./scripts/verify.ps1` from PowerShell. It snapshots only this crate into its
own `.verification` workspace, so the shared workspace lockfile, other agents'
sources and `src-tauri/gen` remain untouched. Modes: `-Mode Windows` (test + clippy),
`Release` (optimized tests with the workspace's release settings), `Android`
(Rust cross-check with automatic Windows NDK toolchain configuration), `Format`, or `All`.
Kotlin/device testing is separately described above. Exact results and unrun checks
are recorded in the release verification report; never interpret a Rust cross-check as a passed
Android device test.

### Windows lib-test startup regression

A workspace build can enable Tauri's `common-controls-v6` feature and link
`comctl32!TaskDialogIndirect`. Rust library test executables do not automatically
inherit the main Tauri executable's manifest. Without a v6 activation context,
Windows can load comctl32 v5 and exit **before tests start** with
`0xc0000139 / STATUS_ENTRYPOINT_NOT_FOUND`. This is not a DPAPI invocation failure.
`build.rs` therefore embeds `windows/test.manifest` into this crate's MSVC-linked
executables. Normal library consumption does not replace the host app's manifest.
The test dependency enables `common-controls-v6` so isolated tests exercise the
same feature configuration instead of hiding the workspace-only regression.
