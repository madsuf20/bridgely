//! Node key at rest, encrypted with DPAPI for the current Windows user.
use anyhow::{Result, bail};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

const ENTROPY: &[u8] = b"bridgely node key v1";

pub struct Dpapi;

fn blob(d: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: d.len() as u32, pbData: d.as_ptr() as *mut u8 }
}

fn run(data: &[u8], protect: bool) -> Result<Vec<u8>> {
    let input = blob(data);
    let entropy = blob(ENTROPY);
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let ok = if protect {
            CryptProtectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok.is_err() || out.pbData.is_null() {
            bail!("DPAPI gagal: {:?}", ok.err());
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(v)
    }
}

impl bridgely_core::KeyProtector for Dpapi {
    fn protect(&self, data: &[u8]) -> Result<Vec<u8>> {
        run(data, true)
    }
    fn unprotect(&self, data: &[u8]) -> Result<Vec<u8>> {
        run(data, false)
    }
}

#[cfg(test)]
mod tests {
    use bridgely_core::KeyProtector;

    #[test]
    fn roundtrip() {
        let secret = [7u8; 32];
        let sealed = super::Dpapi.protect(&secret).unwrap();
        assert!(!sealed.windows(32).any(|w| w == secret));
        assert_eq!(super::Dpapi.unprotect(&sealed).unwrap(), secret);
        assert!(super::Dpapi.unprotect(&sealed[..sealed.len() - 1]).is_err());
    }
}
