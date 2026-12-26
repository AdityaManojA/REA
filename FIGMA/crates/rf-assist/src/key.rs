//! The Anthropic API key in the OS credential store (Windows Credential Manager, macOS
//! Keychain, Linux kernel keyutils). Never written to files or logs; error messages never
//! contain it. The browser build has no credential store and keeps no key (see
//! `anthropic::NOT_IN_BROWSER`).

#[cfg(target_arch = "wasm32")]
pub fn load() -> Result<Option<String>, String> {
    Ok(None)
}

#[cfg(target_arch = "wasm32")]
pub fn save(_: &str) -> Result<(), String> {
    Err(crate::anthropic::NOT_IN_BROWSER.into())
}

#[cfg(not(target_arch = "wasm32"))]
const SERVICE: &str = "rf";
#[cfg(not(target_arch = "wasm32"))]
const USER: &str = "anthropic-api-key";

#[cfg(not(target_arch = "wasm32"))]
fn entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, USER)
        .map_err(|e| format!("the credential store is not available: {e}"))
}

/// The stored key, if any.
#[cfg(not(target_arch = "wasm32"))]
pub fn load() -> Result<Option<String>, String> {
    match entry()?.get_password() {
        Ok(k) => Ok(Some(k)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!(
            "could not read the API key from the credential store: {e}"
        )),
    }
}

/// Stores `key`; an empty key removes the stored one.
#[cfg(not(target_arch = "wasm32"))]
pub fn save(key: &str) -> Result<(), String> {
    let e = entry()?;
    if key.trim().is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!(
                "could not remove the API key from the credential store: {e}"
            )),
        };
    }
    e.set_password(key.trim())
        .map_err(|e| format!("could not save the API key in the credential store: {e}"))
}
