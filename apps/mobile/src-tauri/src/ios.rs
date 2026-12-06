//! iOS Keychain sealing and device identification.
//!
//! A 32-byte random master key is stored in the iOS Keychain under
//! `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` (protected by iOS Data
//! Protection and never synced to iCloud). The Connect device key on disk
//! (`device.sealed`) is encrypted with XChaCha20-Poly1305 under that master
//! key with a fresh 24-byte random nonce per seal.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand_core::{OsRng, RngCore};

const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;

/// Seal `plain` with a 32-byte key using XChaCha20-Poly1305 (`nonce || ciphertext`).
pub(crate) fn seal_with_key(key: &[u8; KEY_LEN], plain: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce_bytes);
    let cipher_bytes = cipher
        .encrypt(XNonce::from_slice(&nonce_bytes), plain)
        .map_err(|_| "Octet could not seal the phone's key.".to_string())?;
    let mut out = Vec::with_capacity(NONCE_LEN + cipher_bytes.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&cipher_bytes);
    Ok(out)
}

/// Open `sealed` (`nonce || ciphertext`) with a 32-byte key.
pub(crate) fn open_with_key(key: &[u8; KEY_LEN], sealed: &[u8]) -> Result<Vec<u8>, String> {
    if sealed.len() <= NONCE_LEN {
        return Err("The phone's key is damaged or incomplete.".to_string());
    }
    let (nonce_bytes, cipher_bytes) = sealed.split_at(NONCE_LEN);
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(XNonce::from_slice(nonce_bytes), cipher_bytes)
        .map_err(|_| "The phone's key could not be opened from the Keychain.".to_string())
}

#[cfg(target_os = "ios")]
mod keychain {
    use std::ptr;

    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::data::{CFData, CFDataRef};
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};
    use zeroize::Zeroize;

    use super::*;
    use crate::phone::Seal;

    const SERVICE: &str = "app.octet.mobile";
    const ACCOUNT: &str = "device-seal-key";
    const ERR_SEC_SUCCESS: i32 = 0;
    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
    const ERR_SEC_DUPLICATE_ITEM: i32 = -25299;

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        static kSecClass: CFStringRef;
        static kSecClassGenericPassword: CFStringRef;
        static kSecAttrService: CFStringRef;
        static kSecAttrAccount: CFStringRef;
        static kSecAttrAccessible: CFStringRef;
        static kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly: CFStringRef;
        static kSecValueData: CFStringRef;
        static kSecReturnData: CFStringRef;
        static kSecMatchLimit: CFStringRef;
        static kSecMatchLimitOne: CFStringRef;

        fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> i32;
        fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> i32;
        fn SecItemDelete(query: CFDictionaryRef) -> i32;
    }

    unsafe fn cf_key(raw: CFStringRef) -> CFType {
        CFType::wrap_under_get_rule(raw as CFTypeRef)
    }

    fn read_master_key() -> Result<Option<[u8; KEY_LEN]>, String> {
        // SAFETY: all static CFStringRefs come from Security.framework, and
        // `CFDictionary` / `CFData` release their retained refs on drop.
        unsafe {
            let service = CFString::new(SERVICE).as_CFType();
            let account = CFString::new(ACCOUNT).as_CFType();
            let pairs = [
                (cf_key(kSecClass), cf_key(kSecClassGenericPassword)),
                (cf_key(kSecAttrService), service),
                (cf_key(kSecAttrAccount), account),
                (cf_key(kSecReturnData), CFBoolean::true_value().as_CFType()),
                (cf_key(kSecMatchLimit), cf_key(kSecMatchLimitOne)),
            ];
            let query = CFDictionary::<CFType, CFType>::from_CFType_pairs(&pairs);
            let mut result: CFTypeRef = ptr::null();
            let status = SecItemCopyMatching(query.as_concrete_TypeRef(), &mut result);
            if status == ERR_SEC_ITEM_NOT_FOUND {
                return Ok(None);
            }
            if status != ERR_SEC_SUCCESS || result.is_null() {
                return Err(format!("iOS Keychain could not be read (status {status})."));
            }
            let data = CFData::wrap_under_create_rule(result as CFDataRef);
            let bytes = data.bytes();
            if bytes.len() != KEY_LEN {
                return Err("The key stored in the iOS Keychain has an unexpected size.".to_string());
            }
            let mut out = [0u8; KEY_LEN];
            out.copy_from_slice(bytes);
            Ok(Some(out))
        }
    }

    fn store_master_key(key: &[u8; KEY_LEN]) -> Result<(), String> {
        // SAFETY: standard Security.framework generic password insertion.
        unsafe {
            let service = CFString::new(SERVICE).as_CFType();
            let account = CFString::new(ACCOUNT).as_CFType();
            let value = CFData::from_buffer(key).as_CFType();
            let pairs = [
                (cf_key(kSecClass), cf_key(kSecClassGenericPassword)),
                (cf_key(kSecAttrService), service.clone()),
                (cf_key(kSecAttrAccount), account.clone()),
                (cf_key(kSecAttrAccessible), cf_key(kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly)),
                (cf_key(kSecValueData), value),
            ];
            let attrs = CFDictionary::<CFType, CFType>::from_CFType_pairs(&pairs);
            let status = SecItemAdd(attrs.as_concrete_TypeRef(), ptr::null_mut());
            if status == ERR_SEC_DUPLICATE_ITEM {
                let del_pairs = [
                    (cf_key(kSecClass), cf_key(kSecClassGenericPassword)),
                    (cf_key(kSecAttrService), service),
                    (cf_key(kSecAttrAccount), account),
                ];
                let del_query = CFDictionary::<CFType, CFType>::from_CFType_pairs(&del_pairs);
                let _ = SecItemDelete(del_query.as_concrete_TypeRef());
                let retry = SecItemAdd(attrs.as_concrete_TypeRef(), ptr::null_mut());
                if retry != ERR_SEC_SUCCESS {
                    return Err(format!("iOS Keychain could not save the key (status {retry})."));
                }
                return Ok(());
            }
            if status != ERR_SEC_SUCCESS {
                return Err(format!("iOS Keychain could not save the key (status {status})."));
            }
            Ok(())
        }
    }

    fn load_or_create_key() -> Result<[u8; KEY_LEN], String> {
        if let Some(existing) = read_master_key()? {
            return Ok(existing);
        }
        let mut fresh = [0u8; KEY_LEN];
        OsRng.fill_bytes(&mut fresh);
        store_master_key(&fresh)?;
        Ok(fresh)
    }

    pub struct KeychainSeal;

    impl Seal for KeychainSeal {
        fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
            let mut key = load_or_create_key()?;
            let result = seal_with_key(&key, plain);
            key.zeroize();
            result
        }

        fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
            let mut key = read_master_key()?
                .ok_or_else(|| "The iOS Keychain does not hold Octet's sealing key.".to_string())?;
            let result = open_with_key(&key, sealed);
            key.zeroize();
            result
        }
    }

    /// Friendly default device name on iOS (`iPad` or `iPhone`).
    pub fn device_model() -> String {
        extern "C" {
            fn sysctlbyname(
                name: *const std::ffi::c_char,
                oldp: *mut std::ffi::c_void,
                oldlenp: *mut usize,
                newp: *mut std::ffi::c_void,
                newlen: usize,
            ) -> std::ffi::c_int;
        }
        let mut buf = [0u8; 64];
        let mut len = buf.len();
        let name = b"hw.machine\0";
        // SAFETY: valid NUL-terminated sysctl name and writable stack buffer.
        let rc = unsafe {
            sysctlbyname(name.as_ptr().cast(), buf.as_mut_ptr().cast(), &mut len, ptr::null_mut(), 0)
        };
        if rc == 0 && len > 0 {
            let raw = std::str::from_utf8(&buf[..len.min(buf.len())]).unwrap_or("").trim_end_matches('\0');
            if raw.starts_with("iPad") {
                return "iPad".to_string();
            }
        }
        "iPhone".to_string()
    }
}

#[cfg(target_os = "ios")]
pub use keychain::{device_model, KeychainSeal};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ios_keychain_cipher_round_trips_and_rejects_tampering() {
        let key = [0x42u8; KEY_LEN];
        let plain = b"octet-device-private-key-material";
        let sealed_a = seal_with_key(&key, plain).unwrap();
        let sealed_b = seal_with_key(&key, plain).unwrap();
        assert_ne!(sealed_a, sealed_b, "fresh nonce each time");
        assert_eq!(open_with_key(&key, &sealed_a).unwrap(), plain);
        assert_eq!(open_with_key(&key, &sealed_b).unwrap(), plain);

        let mut tampered = sealed_a.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(open_with_key(&key, &tampered).is_err());

        let wrong_key = [0x24u8; KEY_LEN];
        assert!(open_with_key(&wrong_key, &sealed_a).is_err());
        assert!(open_with_key(&key, &[0u8; NONCE_LEN]).is_err());
    }
}
