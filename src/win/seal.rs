//! Packs and encrypts. The key is random and wrapped by Windows for this account,
//! so the files are noise to anybody else.

use crate::deck::Vault;
use std::{fs, io, path::Path, ptr::{null, null_mut}};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*, Storage::Compression::*};

pub struct Safe {
    key: [u8; 32],
}

const NONCE: usize = 12;
const TAG: usize = 16;

impl Safe {
    /// Reads the key, or makes one the first time. Fails when it belongs to another account.
    pub fn open(dir: &Path) -> io::Result<Safe> {
        let path = dir.join("key");
        match fs::read(&path) {
            Ok(wrapped) => {
                let key = dpapi(&wrapped, false)?.try_into().map_err(|_| io::Error::other("the key has the wrong size"))?;
                Ok(Safe { key })
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut key = [0; 32];
                random(&mut key).ok_or(io::Error::other("no random numbers"))?;
                fs::create_dir_all(dir)?;
                let part = dir.join("key.part");
                fs::write(&part, dpapi(&key, true)?)?;
                fs::rename(&part, &path)?;
                Ok(Safe { key })
            }
            Err(e) => Err(e),
        }
    }

    /// AES-256-GCM in one go. The tag is written when encrypting and checked when not.
    fn aes(&self, encrypt: bool, nonce: &[u8], tag: &mut [u8], input: &[u8]) -> Option<Vec<u8>> {
        let mut out = vec![0; input.len()];
        let len = u32::try_from(input.len()).ok()?;
        unsafe {
            let mut key = null_mut();
            if BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut key, null_mut(), 0, self.key.as_ptr(), 32, 0) != 0 {
                return None;
            }
            let mut info: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO = std::mem::zeroed();
            info.cbSize = size_of_val(&info) as u32;
            info.dwInfoVersion = 1;
            (info.pbNonce, info.cbNonce) = (nonce.as_ptr() as *mut u8, nonce.len() as u32);
            (info.pbTag, info.cbTag) = (tag.as_mut_ptr(), tag.len() as u32);
            let run = if encrypt { BCryptEncrypt } else { BCryptDecrypt };
            let mut done = 0;
            let status = run(key, input.as_ptr(), len, &raw const info as _, null_mut(), 0, out.as_mut_ptr(), len, &mut done, 0);
            BCryptDestroyKey(key);
            (status == 0 && done == len).then_some(out)
        }
    }
}

impl Vault for Safe {
    /// Nonce, tag, then the packed data.
    fn lock(&self, plain: &[u8]) -> Option<Vec<u8>> {
        let mut out = vec![0; NONCE + TAG];
        let (nonce, tag) = out.split_at_mut(NONCE);
        random(nonce)?;
        let sealed = self.aes(true, nonce, tag, &pack(plain))?;
        out.extend(sealed);
        Some(out)
    }

    fn unlock(&self, locked: &[u8]) -> Option<Vec<u8>> {
        let (nonce, rest) = locked.split_at_checked(NONCE)?;
        let (tag, sealed) = rest.split_at_checked(TAG)?;
        unpack(self.aes(false, nonce, &mut tag.to_vec(), sealed)?)
    }
}

fn random(out: &mut [u8]) -> Option<()> {
    let status = unsafe { BCryptGenRandom(null_mut(), out.as_mut_ptr(), out.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    (status == 0).then_some(())
}

fn dpapi(data: &[u8], wrap: bool) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    unsafe {
        let ok = match wrap {
            true => CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out),
            false => CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out),
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Ok(bytes)
    }
}

/// A zero and the data as it is, or its length and the packed data.
fn pack(plain: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 8];
    if plain.len() > 512 {
        out.resize(8 + plain.len(), 0);
        let mut size = 0;
        unsafe {
            let mut handle = null_mut();
            if CreateCompressor(COMPRESS_ALGORITHM_XPRESS_HUFF, null(), &mut handle) != 0 {
                // refuses when the result would not be smaller, which is just what we want
                let ok = Compress(handle, plain.as_ptr() as _, plain.len(), out[8..].as_mut_ptr() as _, plain.len(), &mut size);
                size = if ok != 0 { size } else { 0 };
                CloseCompressor(handle);
            }
        }
        out.truncate(8 + size);
        if size > 0 {
            out[..8].copy_from_slice(&(plain.len() as u64).to_le_bytes());
            return out;
        }
    }
    out.extend(plain);
    out
}

fn unpack(mut data: Vec<u8>) -> Option<Vec<u8>> {
    let (len, packed) = data.split_at_checked(8)?;
    let len = u64::from_le_bytes(len.try_into().ok()?) as usize;
    if len == 0 {
        data.drain(..8);
        return Some(data);
    }
    let mut out = vec![0; len];
    let mut size = 0;
    unsafe {
        let mut handle = null_mut();
        if CreateDecompressor(COMPRESS_ALGORITHM_XPRESS_HUFF, null(), &mut handle) == 0 {
            return None;
        }
        let ok = Decompress(handle, packed.as_ptr() as _, packed.len(), out.as_mut_ptr() as _, len, &mut size);
        CloseDecompressor(handle);
        (ok != 0 && size == len).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::tests::Temp;

    #[test]
    fn what_goes_in_comes_out() {
        let t = Temp::new();
        let safe = Safe::open(&t.0).unwrap();
        let noise: Vec<u8> = (0..50_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for plain in [&b""[..], b"x", b"hello hello hello", &noise, &vec![0; 3_000_000]] {
            let locked = safe.lock(plain).unwrap();
            assert_eq!(safe.unlock(&locked).as_deref(), Some(plain));
        }
    }

    #[test]
    fn repetitive_data_gets_smaller() {
        let t = Temp::new();
        let safe = Safe::open(&t.0).unwrap();
        assert!(safe.lock(&vec![7; 3_000_000]).unwrap().len() < 300_000);
    }

    #[test]
    fn the_key_is_kept_but_not_in_the_open() {
        let t = Temp::new();
        let first = Safe::open(&t.0).unwrap();
        let locked = first.lock(b"still here").unwrap();
        let again = Safe::open(&t.0).unwrap();
        assert_eq!(again.unlock(&locked).as_deref(), Some(&b"still here"[..]));
        let file = std::fs::read(t.0.join("key")).unwrap();
        assert!(!file.windows(32).any(|w| w == first.key));
    }

    #[test]
    fn the_same_text_never_looks_the_same_twice() {
        let t = Temp::new();
        let safe = Safe::open(&t.0).unwrap();
        assert_ne!(safe.lock(b"same"), safe.lock(b"same"));
    }

    #[test]
    fn one_flipped_bit_is_noticed() {
        let t = Temp::new();
        let safe = Safe::open(&t.0).unwrap();
        let locked = safe.lock(b"do not touch").unwrap();
        for i in 0..locked.len() {
            let mut bad = locked.clone();
            bad[i] ^= 1;
            assert_eq!(safe.unlock(&bad), None, "{i}");
        }
        for n in 0..locked.len() {
            assert_eq!(safe.unlock(&locked[..n]), None, "{n}");
        }
    }

    #[test]
    fn a_key_that_cannot_be_opened_is_an_error_and_stays_put() {
        let t = Temp::new();
        std::fs::write(t.0.join("key"), b"from some other machine").unwrap();
        assert!(Safe::open(&t.0).is_err());
        assert_eq!(std::fs::read(t.0.join("key")).unwrap(), b"from some other machine");
    }

    #[test]
    fn another_key_opens_nothing() {
        let (a, b) = (Temp::new(), Temp::new());
        let locked = Safe::open(&a.0).unwrap().lock(b"mine").unwrap();
        assert_eq!(Safe::open(&b.0).unwrap().unlock(&locked), None);
    }
}
