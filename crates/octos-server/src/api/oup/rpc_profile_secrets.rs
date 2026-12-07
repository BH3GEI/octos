use super::*;
/// Issue #3494: persist a newly pasted provider key as a scoped keychain
/// marker reference — the raw value never lands in the profile JSON.
/// Masked/no-op pasted values mean "keep the existing secret/marker"
/// (returns Ok(false)); a real new secret returns Ok(true) after storing
/// the marker. No plaintext fallback: an unsupported host or a failed
/// store write is a typed error and the caller's profile stays unchanged.
///
/// Returns the pre-existing secret captured from the same scoped account
/// (when the old entry was a marker) so a failed profile save can restore
/// it via `restore_scoped_secret`.
pub(crate) fn persist_pasted_key_as_marker(
    env_vars: &mut std::collections::HashMap<String, String>,
    env: &str,
    pasted: &str,
    profile_id: &str,
) -> Result<(bool, Option<String>), RpcError> {
    let pasted = pasted.trim();
    // Masked/no-op pasted values are display echoes of the stored secret —
    // keep whatever is configured instead of persisting the mask.
    if pasted.is_empty() || crate::profiles::is_display_secret_value(pasted) {
        return Ok((false, None));
    }
    if !crate::auth::keychain::is_available() {
        return Err(RpcError::internal_error(format!(
            "{env}: credential store is unavailable on this host ({}); the pasted key cannot be stored",
            crate::auth::keychain::backend_name()
        ))
        .with_data(serde_json::json!({ "kind": "credential_store_unavailable" })));
    }
    let account = crate::auth::keychain::scoped_account(env, profile_id);
    // Capture the current secret so a failed profile save can restore it —
    // the marker stays valid and the keychain must not keep the new secret
    // when the write to disk never happened.
    let prior = match env_vars.get(env) {
        Some(value) if crate::auth::keychain::is_marker(value) => {
            crate::auth::keychain::get_secret(&account).ok().flatten()
        }
        Some(value) => Some(value.clone()),
        None => None,
    };
    crate::auth::keychain::set_secret(&account, pasted).map_err(|error| {
        RpcError::internal_error(format!(
            "failed to store {env} in the credential store: {error}"
        ))
        .with_data(serde_json::json!({ "kind": "credential_store_failed" }))
    })?;
    env_vars.insert(env.to_string(), crate::auth::keychain::marker_for(&account));
    Ok((true, prior))
}

/// Restore a scoped credential after a failed profile save (issue #3494):
/// re-store the pre-change secret (or delete the account when there was
/// none) so the marker in the unchanged profile resolves to the old secret.
pub(crate) fn restore_scoped_secret(account: &str, prior: Option<&str>) {
    let result = match prior {
        Some(secret) => crate::auth::keychain::set_secret(account, secret).map(|_| ()),
        None => crate::auth::keychain::delete_secret(account).map(|_| ()),
    };
    if let Err(error) = result {
        tracing::warn!(
            account = %crate::auth::keychain::backend_name(),
            error = %error,
            "failed to restore the credential store entry after a failed profile save",
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    fn fixture() -> (tempfile::TempDir, tempfile::TempDir, Arc<AppState>) {
        let profiles = tempfile::tempdir().unwrap();
        let secrets = tempfile::tempdir().unwrap();
        octos_services::auth::keychain::test_override_secrets_root(Some(
            secrets.path().to_path_buf(),
        ));
        let store = Arc::new(crate::profiles::ProfileStore::open_unified(profiles.path()).unwrap());
        let state = Arc::new(AppState {
            profile_store: Some(store),
            ..AppState::empty_for_tests()
        });
        (profiles, secrets, state)
    }
    async fn upsert(state: &Arc<AppState>, api_key: Value) -> Result<Value, RpcError> {
        rpc_peers::raw_profile_sub_providers_upsert(
            state,
            &RpcRequest::new(
                "t",
                "profile/sub_providers/upsert",
                serde_json::json!({
                    "profile_id": "coding",
                    "sub_provider": {
                        "key": "lane-a",
                        "provider": "openai",
                        "api_key_env": "PROVIDER_KEY"
                    },
                    "api_key": api_key,
                }),
            ),
            None,
        )
        .await
    }
    #[tokio::test]
    async fn real_paste_persists_marker_and_restart_resolves() {
        let (profiles, _secrets, state) = fixture();
        let result = upsert(&state, serde_json::json!("sk-canary"))
            .await
            .unwrap();
        eprintln!("DEBUG result: {result}");
        eprintln!(
            "DEBUG dir: {:?}",
            std::fs::read_dir(profiles.path())
                .unwrap()
                .collect::<Vec<_>>()
        );
        assert!(!result.to_string().contains("sk-canary"));
        let body =
            std::fs::read_to_string(profiles.path().join("profiles").join("coding.json")).unwrap();
        assert!(
            crate::auth::keychain::is_marker(
                &body[body.find("PROVIDER_KEY").unwrap_or(0)..]
                    .chars()
                    .collect::<String>()
            ) || body.contains("keychain"),
            "{body}"
        );
        assert!(!body.contains("sk-canary"));
        let account = crate::auth::keychain::scoped_account("PROVIDER_KEY", "coding");
        assert_eq!(
            crate::auth::keychain::get_secret(&account)
                .unwrap()
                .as_deref(),
            Some("sk-canary")
        );
        assert_eq!(
            crate::auth::keychain::get_secret(&account)
                .unwrap()
                .as_deref(),
            Some("sk-canary")
        );
        let llm = rpc_profile_llm::raw_profile_llm_upsert(
            &state,
            &RpcRequest::new(
                "t2",
                "profile/llm/upsert",
                serde_json::json!({
                    "profile_id": "coding",
                    "selection": {
                        "family_id": "openai",
                        "model_id": "gpt-4o",
                        "route": {"route_id": "primary", "api_key_env": "LLM_KEY"}
                    },
                    "api_key": "sk-llm"
                }),
            ),
            None,
        )
        .await;
        assert!(llm.is_ok(), "{llm:?}");
        let llm_account = crate::auth::keychain::scoped_account("LLM_KEY", "coding");
        assert_eq!(
            crate::auth::keychain::get_secret(&llm_account)
                .unwrap()
                .as_deref(),
            Some("sk-llm")
        );
        assert!(
            !std::fs::read_to_string(profiles.path().join("profiles").join("coding.json"))
                .unwrap()
                .contains("sk-llm")
        );
        octos_services::auth::keychain::test_override_secrets_root(None);
    }
    #[tokio::test]
    async fn masked_noop_and_failure_preserve_old_state() {
        let (profiles, _secrets, state) = fixture();
        upsert(&state, serde_json::json!("sk-old")).await.unwrap();
        upsert(&state, serde_json::json!("***")).await.unwrap();
        let after =
            std::fs::read_to_string(profiles.path().join("profiles").join("coding.json")).unwrap();
        assert!(after.contains("keychain:PROVIDER_KEY::coding"));
        assert!(!after.contains("***"));
        let profile_file = profiles.path().join("profiles").join("coding.json");
        std::fs::remove_file(&profile_file).unwrap();
        std::fs::create_dir(&profile_file).unwrap();
        let error = upsert(&state, serde_json::json!("sk-new"))
            .await
            .unwrap_err();
        assert!(error.message.contains("coding"), "{error:?}");
        let account = crate::auth::keychain::scoped_account("PROVIDER_KEY", "coding");
        assert_eq!(
            crate::auth::keychain::get_secret(&account)
                .unwrap()
                .as_deref(),
            Some("sk-old")
        );
        restore_scoped_secret(&account, Some("sk-old"));
        assert_eq!(
            crate::auth::keychain::get_secret(&account)
                .unwrap()
                .as_deref(),
            Some("sk-old")
        );
        octos_services::auth::keychain::test_override_secrets_root(None);
    }
}
