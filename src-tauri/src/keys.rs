//! Sync keys in the operating system's credential store: Windows Credential
//! Manager on Windows; on Android, the app's private storage, encrypted with
//! a key that the Android Keystore holds and never lets out. Other builds
//! (Linux and macOS, used for development) keep keys in files as before.

use tend_core::ProfileManager;

#[cfg(any(windows, target_os = "android"))]
mod os {
    use std::sync::Arc;

    use keyring_core::{CredentialStore, Entry, Error};

    pub struct OsKeys {
        store: Arc<CredentialStore>,
        name: &'static str,
    }

    impl OsKeys {
        pub fn new() -> Result<Self, String> {
            #[cfg(windows)]
            let (store, name): (Arc<CredentialStore>, _) =
                (windows_native_keyring_store::Store::new().map_err(|e| e.to_string())?, "Windows Credential Manager");
            #[cfg(target_os = "android")]
            let (store, name): (Arc<CredentialStore>, _) =
                (android_native_keyring_store::Store::new().map_err(|e| e.to_string())?, "the Android Keystore");
            Ok(Self { store, name })
        }

        fn entry(&self, profile_id: &str) -> Result<Entry, String> {
            Entry::new_in_store(&self.store, "tend", &format!("sync-key-{profile_id}")).map_err(|e| e.to_string())
        }
    }

    impl tend_core::KeyStore for OsKeys {
        fn name(&self) -> &str {
            self.name
        }

        fn get(&self, profile_id: &str) -> Result<Option<String>, String> {
            match self.entry(profile_id)?.get_password() {
                Ok(secret) => Ok(Some(secret)),
                Err(Error::NoEntry) => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }

        fn set(&self, profile_id: &str, secret: &str) -> Result<(), String> {
            self.entry(profile_id)?.set_password(secret).map_err(|e| e.to_string())
        }

        fn delete(&self, profile_id: &str) -> Result<(), String> {
            match self.entry(profile_id)?.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
    }
}

/// Keep sync keys in the OS store where there is one, moving key files into it.
pub fn attach(mgr: &mut ProfileManager) {
    #[cfg(any(windows, target_os = "android"))]
    match os::OsKeys::new() {
        Ok(keys) => {
            for problem in mgr.use_key_store(Box::new(keys)) {
                eprintln!("{problem}");
            }
        }
        Err(e) => eprintln!("sync keys stay in files: {e}"),
    }
    #[cfg(not(any(windows, target_os = "android")))]
    let _ = mgr;
}

#[cfg(all(test, windows))]
mod tests {
    use tend_core::KeyStore;

    /// Runs on CI's Windows machine against the real Credential Manager.
    #[test]
    fn credential_manager_keeps_and_removes_a_key() {
        let keys = super::os::OsKeys::new().unwrap();
        let id = format!("test-{}", std::process::id());
        assert_eq!(keys.get(&id).unwrap(), None);
        keys.set(&id, "00ff").unwrap();
        assert_eq!(keys.get(&id).unwrap().as_deref(), Some("00ff"));
        keys.set(&id, "11ee").unwrap();
        assert_eq!(keys.get(&id).unwrap().as_deref(), Some("11ee"));
        keys.delete(&id).unwrap();
        keys.delete(&id).unwrap(); // already gone: fine
        assert_eq!(keys.get(&id).unwrap(), None);
    }
}
