//! The credit file, credit/credit.txt: its first line is a seal (RSA-4096 with SHA-512) over all the rest.
//! Only the maker's private key can make one; this program only has the public half. See credit/HOW.md.
//! The "Made with" line, the web page, the QR code and the coffee link come from that file only.

use serde::Deserialize;
use std::sync::OnceLock;

// build.rs puts them there; empty if they are missing.
const FILE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/credit.txt"));
const KEY: &str = include_str!(concat!(env!("OUT_DIR"), "/credit.key"));

/// What a changed copy shows instead of the app.
pub const CHANGED: &str = "The file that says who made this app is missing, damaged or was changed, so the app does not start.";
pub const REAL: &str = "hojokaiser.github.io/lumaport";

#[derive(Deserialize)]
pub struct Credit {
    pub maker: String,
    pub words: Vec<String>,
    pub page: String,
    /// Where the QR code leads: the page's part with the coffee and the downloads.
    pub thanks: String,
    pub download: String,
    pub coffee: String,
    qr: Qr,
}

#[derive(Deserialize)]
struct Qr {
    size: u32,
    dots: String,
}

impl Credit {
    /// The QR code as an SVG. A soft grey, quiet in the dark window.
    pub fn qr(&self) -> String {
        let Qr { size, dots } = &self.qr;
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" width="{size}" height="{size}"><rect width="{size}" height="{size}" rx="1.5" fill="#c3ccd8"/><path fill="#0b0f16" d="{dots}"/></svg>"##
        )
    }
}

/// The credit, if it is as its maker sealed it. Without it the app does not start.
pub fn credit() -> Option<&'static Credit> {
    static CREDIT: OnceLock<Option<Credit>> = OnceLock::new();
    CREDIT.get_or_init(|| serde_json::from_slice(genuine(FILE, KEY)?).ok()).as_ref()
}

/// The part after the seal, if the seal is true.
fn genuine<'a>(file: &'a [u8], key: &str) -> Option<&'a [u8]> {
    let rest = file.strip_prefix(b"// ")?;
    if rest.get(1024) != Some(&b'\n') {
        return None;
    }
    let (seal, key, body) = (unhex(&rest[..1024])?, unhex(key.trim().as_bytes())?, &rest[1025..]);
    (key.len() == 512 && signed(&key, body, &seal)).then_some(body)
}

fn unhex(text: &[u8]) -> Option<Vec<u8>> {
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    text.chunks(2).map(|c| Some(digit(c[0])? << 4 | digit(*c.get(1)?)?)).collect()
}

#[cfg(unix)]
fn signed(key: &[u8], body: &[u8], seal: &[u8]) -> bool {
    use ring::signature::{RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA512};
    RsaPublicKeyComponents { n: key, e: &[1u8, 0, 1][..] }.verify(&RSA_PKCS1_2048_8192_SHA512, body, seal).is_ok()
}

#[cfg(windows)]
fn signed(key: &[u8], body: &[u8], seal: &[u8]) -> bool {
    use windows_sys::Win32::Security::Cryptography::*;
    let mut blob = Vec::new();
    for n in [BCRYPT_RSAPUBLIC_MAGIC, 4096, 3, 512, 0, 0] {
        blob.extend(n.to_le_bytes());
    }
    blob.extend([1, 0, 1]);
    blob.extend(key);
    let mut hash = [0u8; 64];
    let pad = BCRYPT_PKCS1_PADDING_INFO { pszAlgId: BCRYPT_SHA512_ALGORITHM };
    // SAFETY: every pointer is to a buffer of the length given with it, and the handles are closed once.
    unsafe {
        if BCryptHash(BCRYPT_SHA512_ALG_HANDLE, std::ptr::null(), 0, body.as_ptr(), body.len() as u32, hash.as_mut_ptr(), 64) != 0 {
            return false;
        }
        let (mut alg, mut k) = (std::ptr::null_mut(), std::ptr::null_mut());
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_RSA_ALGORITHM, std::ptr::null(), 0) != 0 {
            return false;
        }
        let mut fine = false;
        if BCryptImportKeyPair(alg, std::ptr::null_mut(), BCRYPT_RSAPUBLIC_BLOB, &mut k, blob.as_ptr(), blob.len() as u32, 0) == 0 {
            fine = BCryptVerifySignature(k, (&raw const pad).cast(), hash.as_ptr(), 64, seal.as_ptr(), seal.len() as u32, BCRYPT_PAD_PKCS1) == 0;
            BCryptDestroyKey(k);
        }
        BCryptCloseAlgorithmProvider(alg, 0);
        fine
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sealed_file_counts() {
        let c = credit().expect("credit/credit.txt is sealed");
        assert_eq!(c.words, ["Made with free open source app:", "LumaPort"]);
        assert!(c.thanks.starts_with(&c.page) && c.download.starts_with(&c.page) && c.page.contains(REAL));
        assert!(c.coffee.starts_with("https://") && c.qr().contains("viewBox=\"0 0 33 33\""));
        for at in [3, 500, 1026, 1027, FILE.len() / 2, FILE.len() - 1] {
            let mut file = FILE.to_vec();
            file[at] ^= 1;
            assert!(genuine(&file, KEY).is_none(), "byte {at} was changed");
        }
        assert!(genuine(b"", KEY).is_none() && genuine(&FILE[..FILE.len() - 1], KEY).is_none());
        assert!(genuine(&FILE[1028..], KEY).is_none(), "without the seal");
        assert!(genuine(FILE, "").is_none() && genuine(FILE, &KEY.replacen('a', "b", 1)).is_none());
    }
}
