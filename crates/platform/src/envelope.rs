pub const MAX_PLAINTEXT_BYTES: usize = 1024 * 1024;
#[cfg(any(target_os = "windows", test))]
pub(crate) const WINDOWS_HEADER: &[u8; 6] = b"PFGS\x01\x01";
pub(crate) const ANDROID_HEADER: &[u8; 6] = b"PFGS\x01\x02";
const MAX_OVERHEAD: usize = 4096;

pub(crate) fn check_plaintext(plain: &[u8]) -> Result<(), String> {
    if plain.len() > MAX_PLAINTEXT_BYTES {
        Err("凭据数据超过大小限制".into())
    } else {
        Ok(())
    }
}

pub(crate) fn wrap(header: &[u8; 6], payload: &[u8]) -> Result<Vec<u8>, String> {
    check_payload(header, payload)?;
    let mut result = Vec::with_capacity(header.len() + payload.len());
    result.extend_from_slice(header);
    result.extend_from_slice(payload);
    Ok(result)
}

pub(crate) fn unwrap<'a>(header: &[u8; 6], envelope: &'a [u8]) -> Result<&'a [u8], String> {
    if envelope.len() > MAX_PLAINTEXT_BYTES + MAX_OVERHEAD + header.len()
        || !envelope.starts_with(header)
    {
        return Err("凭据密文格式、版本或平台不匹配".into());
    }
    let payload = &envelope[header.len()..];
    check_payload(header, payload)?;
    Ok(payload)
}

fn check_payload(header: &[u8; 6], payload: &[u8]) -> Result<(), String> {
    let min = if header == ANDROID_HEADER { 12 + 16 } else { 1 };
    let overhead = if header == ANDROID_HEADER {
        12 + 16
    } else {
        MAX_OVERHEAD
    };
    if payload.len() < min || payload.len() > MAX_PLAINTEXT_BYTES + overhead {
        return Err("凭据密文长度无效".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_is_binary_safe_and_platform_bound() {
        let payload = [0, 255, 128, 0, 1];
        let encoded = wrap(WINDOWS_HEADER, &payload).unwrap();
        assert_eq!(unwrap(WINDOWS_HEADER, &encoded).unwrap(), payload);
        assert!(unwrap(ANDROID_HEADER, &encoded).is_err());
    }

    #[test]
    fn rejects_every_header_mutation_and_truncation() {
        let encoded = wrap(ANDROID_HEADER, &[0; 28]).unwrap();
        for index in 0..6 {
            let mut tampered = encoded.clone();
            tampered[index] ^= 1;
            assert!(unwrap(ANDROID_HEADER, &tampered).is_err());
        }
        for length in 0..encoded.len() {
            assert!(unwrap(ANDROID_HEADER, &encoded[..length]).is_err());
        }
    }

    #[test]
    fn rejects_plaintext_and_unknown_version() {
        assert!(unwrap(WINDOWS_HEADER, b"plaintext-api-key").is_err());
        assert!(unwrap(WINDOWS_HEADER, b"PFGS\x02\x01payload").is_err());
    }

    #[test]
    fn enforces_size_boundaries_including_empty_plaintext() {
        assert!(check_plaintext(&[]).is_ok());
        assert!(check_plaintext(&vec![0; MAX_PLAINTEXT_BYTES]).is_ok());
        assert!(check_plaintext(&vec![0; MAX_PLAINTEXT_BYTES + 1]).is_err());
        assert!(wrap(ANDROID_HEADER, &vec![0; MAX_PLAINTEXT_BYTES + 28]).is_ok());
        assert!(wrap(ANDROID_HEADER, &vec![0; MAX_PLAINTEXT_BYTES + 29]).is_err());
        assert!(wrap(WINDOWS_HEADER, &[]).is_err());
    }
}
