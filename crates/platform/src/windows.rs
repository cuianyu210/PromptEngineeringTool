use std::{ptr, slice};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};
use zeroize::Zeroize;

use crate::envelope::{self, WINDOWS_HEADER};

// Domain separation, not a secret. DPAPI still binds to the signed-in Windows user.
const ENTROPY: &[u8] = b"com.promptforge.app/forge-platform/PFGS\x01\x01";

struct LocalBlob(CRYPT_INTEGER_BLOB);

impl LocalBlob {
    fn empty() -> Self {
        Self(CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        })
    }

    fn bytes(&self) -> &[u8] {
        if self.0.pbData.is_null() || self.0.cbData == 0 {
            &[]
        } else {
            // SAFETY: DPAPI allocated cbData bytes; self owns the allocation until Drop.
            unsafe { slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }
        }
    }
}

impl Drop for LocalBlob {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            // SAFETY: this is the sole owning view of a DPAPI LocalAlloc allocation.
            unsafe {
                slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}

fn input_blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        // Windows' C ABI is mutable, but Crypt[Un]ProtectData only reads this input.
        pbData: bytes.as_ptr().cast_mut(),
    }
}

pub(crate) fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    envelope::check_plaintext(plain)?;
    let input = input_blob(plain);
    let entropy = input_blob(ENTROPY);
    let mut output = LocalBlob::empty();
    // SAFETY: valid bounded inputs live through the call, and output owns the result.
    // CRYPTPROTECT_LOCAL_MACHINE is intentionally absent: only the current user.
    let ok = unsafe {
        CryptProtectData(
            &input,
            ptr::null(),
            &entropy,
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output.0,
        )
    };
    if ok == 0 {
        return Err("Windows 用户凭据加密失败".into());
    }
    envelope::wrap(WINDOWS_HEADER, output.bytes())
}

pub(crate) fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
    decrypt_with_entropy(cipher, ENTROPY)
}

fn decrypt_with_entropy(cipher: &[u8], entropy_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let payload = envelope::unwrap(WINDOWS_HEADER, cipher)?;
    let input = input_blob(payload);
    let entropy = input_blob(entropy_bytes);
    let mut output = LocalBlob::empty();
    // SAFETY: input/entropy are bounded slices, output is freed and scrubbed by RAII.
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            ptr::null_mut(),
            &entropy,
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output.0,
        )
    };
    if ok == 0 {
        return Err("凭据解密失败：数据损坏或不属于当前 Windows 用户".into());
    }
    envelope::check_plaintext(output.bytes())?;
    Ok(output.bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrips_empty_binary_and_unicode() {
        for plain in [
            b"".as_slice(),
            b"\x00\xff\x80\x00",
            "凭据🔒\0换行\n".as_bytes(),
        ] {
            assert_eq!(unprotect(&protect(plain).unwrap()).unwrap(), plain);
        }
    }

    #[test]
    fn dpapi_is_randomized_and_not_plaintext() {
        let plain = b"secret-should-never-appear-in-output";
        let first = protect(plain).unwrap();
        let second = protect(plain).unwrap();
        assert_ne!(first, second);
        assert!(!first.windows(plain.len()).any(|window| window == plain));
    }

    #[test]
    fn dpapi_tampering_never_returns_modified_plaintext() {
        let plain = b"integrity test";
        let cipher = protect(plain).unwrap();
        let mut rejected = 0;
        for index in WINDOWS_HEADER.len()..cipher.len() {
            let mut tampered = cipher.clone();
            tampered[index] ^= 0x80;
            // DPAPI owns its opaque format; some metadata is ignored. The security
            // invariant is rejection OR exactly the original authenticated plaintext.
            match unprotect(&tampered) {
                Ok(value) => assert_eq!(value, plain, "forged plaintext at byte {index}"),
                Err(_) => rejected += 1,
            }
        }
        assert!(rejected > cipher.len() / 2);
    }

    #[test]
    fn dpapi_rejects_truncation_and_never_decrypts_appended_data() {
        let cipher = protect(b"integrity test").unwrap();
        for length in 0..cipher.len() {
            assert!(unprotect(&cipher[..length]).is_err());
        }
        let mut trailing = cipher;
        trailing.push(1);
        if let Ok(value) = unprotect(&trailing) {
            assert_eq!(value, b"integrity test");
        }
    }

    #[test]
    fn dpapi_rejects_wrong_application_entropy() {
        let cipher = protect(b"domain bound").unwrap();
        assert!(decrypt_with_entropy(&cipher, b"other-application").is_err());
    }

    #[test]
    fn dpapi_enforces_plaintext_limit() {
        let plain = vec![0xA5; envelope::MAX_PLAINTEXT_BYTES];
        let cipher = protect(&plain).unwrap();
        assert_eq!(unprotect(&cipher).unwrap(), plain);
        assert!(protect(&vec![0; envelope::MAX_PLAINTEXT_BYTES + 1]).is_err());
    }
}
