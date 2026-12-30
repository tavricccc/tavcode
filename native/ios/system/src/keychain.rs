//! Secrets kept in the app's default keychain group.
//!
//! Items stay on this device, are readable after the first unlock following a
//! restart, and usually survive deleting the app.

use std::ptr;

use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType};
use objc2_security::{
    SecItemAdd, SecItemCopyMatching, SecItemDelete, SecItemUpdate, errSecDuplicateItem,
    errSecItemNotFound, errSecSuccess, kSecAttrAccessible,
    kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, kSecAttrAccount, kSecAttrService, kSecClass,
    kSecClassGenericPassword, kSecMatchLimit, kSecMatchLimitOne, kSecReturnData, kSecValueData,
};

use crate::{Error, Result};

/// Creates or replaces the secret stored for `service` and `account`.
pub fn set(service: &str, account: &str, secret: &[u8]) -> Result<()> {
    let data = CFData::from_bytes(secret);
    let values: [(&CFString, &CFType); 2] = unsafe {
        [
            (kSecValueData, &data),
            (
                kSecAttrAccessible,
                kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            ),
        ]
    };
    let status = unsafe {
        SecItemAdd(
            query(service, account, &values).as_opaque(),
            ptr::null_mut(),
        )
    };
    if status != errSecDuplicateItem {
        return check(status);
    }
    check(unsafe {
        SecItemUpdate(
            query(service, account, &[]).as_opaque(),
            dictionary(&values).as_opaque(),
        )
    })
}

pub fn get(service: &str, account: &str) -> Result<Option<Vec<u8>>> {
    let query = unsafe {
        query(
            service,
            account,
            &[
                (kSecReturnData, CFBoolean::new(true)),
                (kSecMatchLimit, kSecMatchLimitOne),
            ],
        )
    };
    let mut item: *const CFType = ptr::null();
    let status = unsafe { SecItemCopyMatching(query.as_opaque(), &mut item) };
    if status == errSecItemNotFound {
        return Ok(None);
    }
    check(status)?;
    // SecItemCopyMatching returns an owned reference.
    let item = ptr::NonNull::new(item.cast_mut())
        .map(|item| unsafe { CFRetained::from_raw(item) })
        .and_then(|item| item.downcast::<CFData>().ok());
    Ok(item.map(|data| data.to_vec()))
}

/// Succeeds when there was nothing to delete.
pub fn delete(service: &str, account: &str) -> Result<()> {
    match unsafe { SecItemDelete(query(service, account, &[]).as_opaque()) } {
        status if status == errSecItemNotFound => Ok(()),
        status => check(status),
    }
}

fn check(status: i32) -> Result<()> {
    if status == errSecSuccess {
        Ok(())
    } else {
        Err(Error::Keychain(status))
    }
}

fn query(
    service: &str,
    account: &str,
    extra: &[(&CFString, &CFType)],
) -> CFRetained<CFDictionary<CFString, CFType>> {
    let service = CFString::from_str(service);
    let account = CFString::from_str(account);
    let mut entries: Vec<(&CFString, &CFType)> = unsafe {
        vec![
            (kSecClass, kSecClassGenericPassword),
            (kSecAttrService, &service),
            (kSecAttrAccount, &account),
        ]
    };
    entries.extend_from_slice(extra);
    dictionary(&entries)
}

fn dictionary(entries: &[(&CFString, &CFType)]) -> CFRetained<CFDictionary<CFString, CFType>> {
    let (keys, values): (Vec<_>, Vec<_>) = entries.iter().copied().unzip();
    CFDictionary::from_slices(&keys, &values)
}
