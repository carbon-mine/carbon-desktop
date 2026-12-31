use super::*;

const CLIENT: Uuid = Uuid::from_u128(1);
const FOREST: Uuid = Uuid::from_u128(2);
const COAST: Uuid = Uuid::from_u128(3);

fn forest() -> SavedProfile {
    SavedProfile {
        id: FOREST,
        name: "Forest".into(),
    }
}
fn coast() -> SavedProfile {
    SavedProfile {
        id: COAST,
        name: "Coast".into(),
    }
}

#[test]
fn registry_survives_reopen_without_credentials_and_cas_prevents_stale_updates() {
    let root = tempfile::tempdir().unwrap();
    let fake = MemoryCredentials::default();
    let vault = fake.vault(root.path(), CLIENT);
    vault.add(forest(), "forest-first").unwrap();
    vault.add(coast(), "coast-first").unwrap();
    vault.select(FOREST).unwrap();
    drop(vault);

    let vault = fake.vault(root.path(), CLIENT);
    let metadata = vault.load().unwrap();
    assert_eq!(metadata.active, Some(FOREST));
    assert_eq!(metadata.accounts, [forest(), coast()]);
    let serialized = fs::read_to_string(&vault.lock().unwrap().registry).unwrap();
    assert!(!serialized.contains("first"));
    assert_eq!(
        vault
            .update(
                forest(),
                "forest-first",
                "forest-rotated",
                true,
                Some(FOREST)
            )
            .unwrap()
            .unwrap()
            .active,
        Some(FOREST),
    );
    assert!(vault
        .update(forest(), "forest-first", "stale-write", true, None)
        .unwrap()
        .is_none());
    assert!(vault
        .remove(FOREST, Some("forest-first"))
        .unwrap()
        .is_none());
    vault.remove(FOREST, None).unwrap();
    assert_eq!(vault.load().unwrap().active, Some(COAST));
    assert!(vault.read(FOREST).unwrap().is_none());
    assert_eq!(vault.read(COAST).unwrap().unwrap().as_str(), "coast-first");
}

#[test]
fn isolated_roots_and_app_registrations_do_not_share_a_slot() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let fake = MemoryCredentials::default();
    let vault = fake.vault(first.path(), CLIENT);
    vault.add(forest(), "one").unwrap();
    let other_app = fake.vault(first.path(), Uuid::from_u128(5));
    let other_root = fake.vault(second.path(), CLIENT);
    for other in [&other_app, &other_root] {
        assert!(other.load().unwrap().accounts.is_empty());
        assert!(other.read(FOREST).unwrap().is_none());
    }
    other_app.add(forest(), "other-app").unwrap();
    other_root.add(forest(), "other-root").unwrap();
    assert_eq!(vault.read(FOREST).unwrap().unwrap().as_str(), "one");
}

/// Test-only credential backend that can fail one profile's deletion while
/// leaving every other slot readable and removable. It never reaches an OS store.
#[derive(Clone, Default)]
struct FaultyCredentials {
    tokens: std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, Secret>>>,
    blocked_clear: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl FaultyCredentials {
    fn vault(&self, root: &Path, client_id: Uuid) -> Vault {
        Vault {
            root: root.to_owned(),
            client_id,
            credentials: Box::new(self.clone()),
        }
    }

    fn block_clear_for(&self, id: Uuid) {
        *self.blocked_clear.lock().unwrap() = Some(id.simple().to_string());
    }

    fn allow_clears(&self) {
        *self.blocked_clear.lock().unwrap() = None;
    }
}

impl Credentials for FaultyCredentials {
    fn read(&self, slot: &str) -> Result<Option<Secret>, ()> {
        Ok(self.tokens.lock().unwrap().get(slot).cloned())
    }

    fn write(&self, slot: &str, token: &str) -> Result<(), ()> {
        self.tokens
            .lock()
            .unwrap()
            .insert(slot.into(), Secret::new(token.to_owned()));
        Ok(())
    }

    fn clear(&self, slot: &str) -> Result<(), ()> {
        if self
            .blocked_clear
            .lock()
            .unwrap()
            .as_deref()
            .is_some_and(|suffix| slot.ends_with(suffix))
        {
            return Err(());
        }
        self.tokens.lock().unwrap().remove(slot);
        Ok(())
    }
}

#[test]
fn profile_limit_is_sixteen_and_a_removed_row_frees_one_slot() {
    let root = tempfile::tempdir().unwrap();
    let fake = MemoryCredentials::default();
    let vault = fake.vault(root.path(), CLIENT);
    let profiles: Vec<_> = (0..ACCOUNT_LIMIT)
        .map(|index| SavedProfile {
            id: Uuid::from_u128(100 + index as u128),
            name: format!("P{index}"),
        })
        .collect();
    for (index, profile) in profiles.iter().enumerate() {
        vault
            .add(profile.clone(), &format!("token-{index}"))
            .unwrap();
    }
    let saved = vault.load().unwrap();
    assert_eq!(saved.accounts.len(), ACCOUNT_LIMIT);
    assert_eq!(saved.active, Some(profiles.last().unwrap().id));
    for (index, profile) in profiles.iter().enumerate() {
        assert_eq!(
            vault.read(profile.id).unwrap().unwrap().as_str(),
            format!("token-{index}")
        );
    }

    let overflow = SavedProfile {
        id: Uuid::from_u128(999),
        name: "Overflow".into(),
    };
    assert!(
        vault.add(overflow.clone(), "overflow-token").is_err(),
        "the vault refuses a seventeenth profile"
    );
    let saved = vault.load().unwrap();
    assert_eq!(saved.accounts.len(), ACCOUNT_LIMIT);
    assert!(!saved.includes(overflow.id));
    assert_eq!(
        saved.active,
        Some(profiles.last().unwrap().id),
        "a rejected add cannot change the active profile"
    );
    assert!(vault.read(overflow.id).unwrap().is_none());

    vault.remove(profiles[0].id, None).unwrap();
    vault.add(overflow.clone(), "overflow-token").unwrap();
    let saved = vault.load().unwrap();
    assert_eq!(saved.accounts.len(), ACCOUNT_LIMIT);
    assert!(saved.includes(overflow.id));
    assert_eq!(
        vault.read(overflow.id).unwrap().unwrap().as_str(),
        "overflow-token"
    );
}

#[test]
fn failed_profile_removal_keeps_its_row_and_never_touches_another_slot() {
    let root = tempfile::tempdir().unwrap();
    let faulty = FaultyCredentials::default();
    let vault = faulty.vault(root.path(), CLIENT);
    vault.add(forest(), "forest-token").unwrap();
    vault.add(coast(), "coast-token").unwrap();

    assert!(vault.remove(FOREST, Some("stale-token")).unwrap().is_none());
    assert_eq!(
        vault.read(FOREST).unwrap().unwrap().as_str(),
        "forest-token",
        "a mismatched expected token cannot delete the slot"
    );

    faulty.block_clear_for(FOREST);
    assert!(vault.remove(FOREST, None).is_err());
    let saved = vault.load().unwrap();
    assert!(saved.includes(FOREST) && saved.includes(COAST));
    assert_eq!(
        vault.read(FOREST).unwrap().unwrap().as_str(),
        "forest-token"
    );
    assert_eq!(vault.read(COAST).unwrap().unwrap().as_str(), "coast-token");

    // The failure is scoped to the affected slot: the other profile still goes.
    vault.remove(COAST, None).unwrap().unwrap();
    assert!(vault.read(COAST).unwrap().is_none());
    assert_eq!(
        vault.read(FOREST).unwrap().unwrap().as_str(),
        "forest-token"
    );

    faulty.allow_clears();
    let saved = vault.remove(FOREST, None).unwrap().unwrap();
    assert!(saved.accounts.is_empty());
    assert_eq!(saved.active, None);
    assert!(vault.read(FOREST).unwrap().is_none());
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[test]
#[ignore = "requires a desktop OS credential vault"]
fn native_vault_compare_replace_and_remove() {
    struct Cleanup<'a>(&'a Vault);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            for id in [FOREST, COAST] {
                let _ = self.0.remove(id, None);
            }
        }
    }
    let root = tempfile::tempdir().unwrap();
    let vault = Vault::new(root.path(), CLIENT);
    let _cleanup = Cleanup(&vault);
    let forest_token = "synthetic".repeat(222);
    let coast_token = "unrelated".repeat(200);
    let next = "replacement".repeat(182);
    vault.add(forest(), &forest_token).unwrap();
    vault.add(coast(), &coast_token).unwrap();
    assert!(vault
        .update(forest(), &forest_token, &next, true, None)
        .unwrap()
        .is_some());
    assert!(vault.remove(FOREST, Some(&forest_token)).unwrap().is_none());
    vault.remove(FOREST, Some(&next)).unwrap().unwrap();
    assert!(vault.read(FOREST).unwrap().is_none());
    assert_eq!(
        vault
            .read(COAST)
            .unwrap()
            .map(|secret| secret.as_str() == coast_token),
        Some(true)
    );
    assert!(fs::read(root.path().join("account-vault.lock"))
        .unwrap()
        .is_empty());
}

#[test]
fn moved_library_does_not_reuse_previous_vault_namespace() {
    let temp = tempfile::tempdir().unwrap();
    let credentials = MemoryCredentials::default();
    let previous = credentials.vault(&temp.path().join("previous"), CLIENT);
    let current = credentials.vault(&temp.path().join("current"), CLIENT);
    previous.add(forest(), "fixture-only").unwrap();
    let original_slot = previous.lock().unwrap().slot(FOREST);
    let fresh_slot = current.lock().unwrap().slot(FOREST);
    assert_ne!(original_slot, fresh_slot);
    assert!(current.load().unwrap().accounts.is_empty());
    assert_eq!(previous.load().unwrap().accounts, [forest()]);
}

#[test]
fn vault_refuses_non_regular_registry_and_lock() {
    let temp = tempfile::tempdir().unwrap();
    let vault = MemoryCredentials::default().vault(temp.path(), CLIENT);
    let registry = vault.lock().unwrap().registry.clone();
    fs::create_dir(&registry).unwrap();
    assert!(vault.load().is_err());
    let other = temp.path().join("other");
    fs::create_dir_all(other.join("account-vault.lock")).unwrap();
    assert!(MemoryCredentials::default()
        .vault(&other, CLIENT)
        .load()
        .is_err());
}

#[cfg(unix)]
#[test]
fn vault_refuses_symlinked_lock_and_registry() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("untouched");
    fs::write(&target, b"{}").unwrap();
    for name in [
        "account-vault.lock".to_owned(),
        format!("accounts-{}.json", CLIENT.simple()),
    ] {
        let root = tempfile::tempdir().unwrap();
        symlink(&target, root.path().join(name)).unwrap();
        assert!(MemoryCredentials::default()
            .vault(root.path(), CLIENT)
            .load()
            .is_err());
    }
    assert_eq!(fs::read(target).unwrap(), b"{}");
}
