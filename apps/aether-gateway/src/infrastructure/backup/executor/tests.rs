use super::super::config::S3BackupConfig;
use super::super::schedule::BackupSchedule;
use super::super::scopes::BackupScope;
use super::super::store::{BackupObjectStore, FakeBackupObjectStore};
use super::{
    backup_envelope_aad, decrypt_backup_bytes, derive_backup_encryption_key, encrypt_backup_bytes,
    restore_backup_json, run_backup_with_store, validate_new_backup_encryption_secret,
    BackupDecryptionKey, BackupRestoreError, BackupRestoreLimits, BACKUP_ENCRYPTION_CONTEXT_V1,
    BACKUP_ENVELOPE_MAGIC, BACKUP_ENVELOPE_NONCE_LEN, BACKUP_ENVELOPE_VERSION_V1,
    BACKUP_ENVELOPE_VERSION_V2,
};
use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use aes_gcm::Aes256Gcm;
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use base64::Engine as _;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde_json::json;

const TEST_NEW_BACKUP_ENCRYPTION_SECRET: &str = "test-only-backup-encryption-secret-2026-08-30";

fn compressed_json(value: serde_json::Value) -> Vec<u8> {
    zstd::stream::encode_all(serde_json::to_vec(&value).unwrap().as_slice(), 0).unwrap()
}

fn encrypt_v1_for_test(secret: &str, object_key: &str, plaintext: &[u8]) -> Vec<u8> {
    let key = derive_backup_encryption_key(secret, BACKUP_ENCRYPTION_CONTEXT_V1).unwrap();
    let cipher = Aes256Gcm::new_from_slice(&key).unwrap();
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let aad = backup_envelope_aad(BACKUP_ENVELOPE_VERSION_V1, None, object_key).unwrap();
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .unwrap();
    let mut envelope = Vec::with_capacity(
        BACKUP_ENVELOPE_MAGIC.len() + 1 + BACKUP_ENVELOPE_NONCE_LEN + ciphertext.len(),
    );
    envelope.extend_from_slice(BACKUP_ENVELOPE_MAGIC);
    envelope.push(BACKUP_ENVELOPE_VERSION_V1);
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&ciphertext);
    envelope
}

fn sample_backup_config(scope: BackupScope, retention_count: u32) -> S3BackupConfig {
    S3BackupConfig {
        enabled: true,
        scope,
        endpoint: "https://example.com".to_string(),
        region: "auto".to_string(),
        user_agent: "rclone/v1.68.0".to_string(),
        bucket: "aether-backups".to_string(),
        prefix: "prod/".to_string(),
        access_key_id: "test-access-key".to_string(),
        secret_access_key: "test-secret-key".to_string(),
        path_style: true,
        compression: "zstd".to_string(),
        schedule: BackupSchedule::default(),
        retention_count,
    }
}

#[tokio::test]
async fn backup_executor_encrypts_then_deletes_legacy_plaintext_objects() {
    let store = FakeBackupObjectStore::default();
    store
        .put_object(
            "prod/aether-data-backup-20260524-010000.json.zst",
            Bytes::from_static(b"old"),
        )
        .await
        .unwrap();
    store
        .put_object(
            "prod/aether-config-backup-20260524-010000.json.zst",
            Bytes::from_static(b"keep-config"),
        )
        .await
        .unwrap();

    let config = sample_backup_config(BackupScope::Data, 1);
    let payload = json!({
        "version": "1.0",
        "exported_at": "2026-05-24T03:15:00Z",
        "config_data": {},
        "user_data": {}
    });
    let now_utc = DateTime::parse_from_rfc3339("2026-05-24T03:15:00+08:00")
        .unwrap()
        .with_timezone(&Utc);

    let result = run_backup_with_store(
        &config,
        &store,
        payload,
        now_utc,
        TEST_NEW_BACKUP_ENCRYPTION_SECRET,
    )
    .await
    .expect("backup should succeed");

    assert_eq!(result.scope, BackupScope::Data);
    assert_eq!(result.bucket, "aether-backups");
    assert_eq!(
        result.object_key,
        "prod/aether-data-backup-20260523-191500.json.zst.aes256gcm"
    );
    assert!(result.bytes > 0);
    assert_eq!(result.sha256.len(), 64);
    assert_eq!(result.export_version, "1.0");
    assert_eq!(result.exported_at, "2026-05-24T03:15:00Z");
    assert_eq!(result.compression, "zstd");
    assert_eq!(result.encryption, "aes-256-gcm-v2");
    assert_eq!(result.key_id.len(), 32);
    assert!(result.key_id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(result.legacy_encrypted_copies_created, 2);
    assert_eq!(result.legacy_encrypted_copies_verified, 0);
    assert_eq!(result.legacy_plaintext_objects_deleted, 2);
    assert_eq!(result.legacy_plaintext_objects_retained, 0);
    assert_eq!(result.retention_cleanup_candidates, 1);
    assert!(result.versioned_storage_cleanup_required);

    let keys = store.list_keys_limited("prod/", 10).await.unwrap();
    assert!(keys
        .iter()
        .any(|key| key == "prod/aether-config-backup-20260524-010000.json.zst.aes256gcm"));
    assert!(!keys
        .iter()
        .any(|key| key == "prod/aether-config-backup-20260524-010000.json.zst"));
    assert!(keys
        .iter()
        .any(|key| key == "prod/aether-data-backup-20260523-191500.json.zst.aes256gcm"));
    assert!(!keys
        .iter()
        .any(|key| key == "prod/aether-data-backup-20260524-010000.json.zst"));

    let uploaded = store
        .object_bytes(&result.object_key)
        .await
        .expect("uploaded backup should be readable in the fake store");
    assert!(uploaded.starts_with(BACKUP_ENVELOPE_MAGIC));
    assert!(!uploaded
        .windows("config_data".len())
        .any(|window| window == b"config_data"));
    let compressed = decrypt_backup_bytes(
        TEST_NEW_BACKUP_ENCRYPTION_SECRET,
        &result.object_key,
        &uploaded,
    )
    .expect("encrypted backup should decrypt");
    let decoded = zstd::stream::decode_all(compressed.as_slice())
        .expect("decrypted backup should decompress");
    let decoded: serde_json::Value =
        serde_json::from_slice(&decoded).expect("decrypted backup should contain JSON");
    assert_eq!(decoded["version"], "1.0");

    let migrated_copy = store
        .object_bytes("prod/aether-config-backup-20260524-010000.json.zst.aes256gcm")
        .await
        .expect("legacy backup should be migrated");
    assert_eq!(
        decrypt_backup_bytes(
            TEST_NEW_BACKUP_ENCRYPTION_SECRET,
            "prod/aether-config-backup-20260524-010000.json.zst.aes256gcm",
            &migrated_copy,
        )
        .expect("migrated backup should decrypt")
        .as_slice(),
        b"keep-config".as_slice()
    );
}

#[tokio::test]
async fn legacy_migration_never_overwrites_an_existing_encrypted_object() {
    let store = FakeBackupObjectStore::default();
    let legacy_key = "prod/aether-data-backup-20260524-010000.json.zst";
    let preferred_encrypted_key = "prod/aether-data-backup-20260524-010000.json.zst.aes256gcm";
    store
        .put_object(legacy_key, Bytes::from_static(b"legacy payload"))
        .await
        .unwrap();
    store
        .put_object(
            preferred_encrypted_key,
            Bytes::from_static(b"existing encrypted object"),
        )
        .await
        .unwrap();

    let config = sample_backup_config(BackupScope::Data, 10);
    let migration =
        super::migrate_legacy_plaintext_backups(&config, &store, DEVELOPMENT_ENCRYPTION_KEY)
            .await
            .expect("legacy backup should migrate without overwriting");

    assert_eq!(migration.encrypted_copies_created, 1);
    assert_eq!(migration.encrypted_copies_verified, 0);
    assert_eq!(migration.plaintext_objects_deleted, 1);
    assert_eq!(migration.plaintext_objects_retained, 0);
    assert!(store.object_bytes(legacy_key).await.is_none());
    assert_eq!(
        store.object_bytes(preferred_encrypted_key).await.as_deref(),
        Some(b"existing encrypted object".as_slice())
    );

    let keys = store.list_keys_limited("prod/", 10).await.unwrap();
    let collision_key = keys
        .iter()
        .find(|key| {
            key.starts_with("prod/aether-data-backup-20260524-010000-")
                && key.ends_with(".json.zst.aes256gcm")
        })
        .expect("migration should create a collision-safe encrypted object");
    let migrated_bytes = store.object_bytes(collision_key).await.unwrap();
    assert_eq!(
        decrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, collision_key, &migrated_bytes)
            .expect("collision-safe backup should decrypt")
            .as_slice(),
        b"legacy payload".as_slice()
    );
}

#[tokio::test]
async fn legacy_migration_retry_reuses_matching_encrypted_copy() {
    let store = FakeBackupObjectStore::default();
    let legacy_key = "prod/aether-users-backup-20260524-010000.json.zst";
    let encrypted_key = "prod/aether-users-backup-20260524-010000.json.zst.aes256gcm";
    let (encrypted, _) =
        super::encrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, encrypted_key, b"legacy payload")
            .expect("test payload should encrypt");
    store
        .put_object(legacy_key, Bytes::from_static(b"legacy payload"))
        .await
        .unwrap();
    store
        .put_object(encrypted_key, Bytes::from(encrypted.clone()))
        .await
        .unwrap();

    let config = sample_backup_config(BackupScope::Data, 10);
    let migration =
        super::migrate_legacy_plaintext_backups(&config, &store, DEVELOPMENT_ENCRYPTION_KEY)
            .await
            .expect("retry should recognize the existing encrypted copy");

    assert_eq!(migration.encrypted_copies_created, 0);
    assert_eq!(migration.encrypted_copies_verified, 1);
    assert_eq!(migration.plaintext_objects_deleted, 1);
    assert_eq!(migration.plaintext_objects_retained, 0);
    assert!(store.object_bytes(legacy_key).await.is_none());
    assert_eq!(
        store.object_bytes(encrypted_key).await.as_deref(),
        Some(encrypted.as_slice())
    );
    assert_eq!(store.list_keys_limited("prod/", 10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn backup_executor_rejects_unknown_compression() {
    let store = FakeBackupObjectStore::default();
    let mut config = sample_backup_config(BackupScope::Data, 1);
    config.compression = "brotli".to_string();

    let payload = json!({
        "version": "1.0",
        "exported_at": "2026-05-24T03:15:00Z"
    });
    let now_utc = DateTime::parse_from_rfc3339("2026-05-24T03:15:00+08:00")
        .unwrap()
        .with_timezone(&Utc);

    let error = run_backup_with_store(
        &config,
        &store,
        payload,
        now_utc,
        TEST_NEW_BACKUP_ENCRYPTION_SECRET,
    )
    .await
    .expect_err("unknown compression should fail");

    assert!(error.to_string().contains("brotli"));
}

#[test]
fn new_backup_key_policy_rejects_weak_creation_keys_but_keeps_restore_compatibility() {
    for insecure in [
        "short-backup-key",
        "change-this-to-another-secure-random-string",
        "change-this-to-a-secure-random-string",
        DEVELOPMENT_ENCRYPTION_KEY,
    ] {
        let error = validate_new_backup_encryption_secret(insecure)
            .expect_err("new backup creation must reject weak or published keys");
        assert!(error.to_string().contains("unsafe"));

        BackupDecryptionKey::historical(insecure)
            .expect("historical restore must continue accepting legacy weak keys");
    }

    validate_new_backup_encryption_secret(TEST_NEW_BACKUP_ENCRYPTION_SECRET)
        .expect("strong new backup key should be accepted");
}

#[test]
fn backup_envelope_rejects_wrong_keys_and_tampering() {
    let object_key = "prod/aether-data-backup-20260524-010000.json.zst.aes256gcm";
    let (encrypted, _) =
        super::encrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, object_key, b"secret payload")
            .expect("backup should encrypt");
    assert!(decrypt_backup_bytes("wrong-key", object_key, &encrypted).is_err());
    assert!(decrypt_backup_bytes(
        DEVELOPMENT_ENCRYPTION_KEY,
        "prod/aether-users-backup-20260524-010000.json.zst.aes256gcm",
        &encrypted,
    )
    .is_err());

    let mut tampered = encrypted;
    let last = tampered.last_mut().expect("envelope should not be empty");
    *last ^= 1;
    assert!(decrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, object_key, &tampered).is_err());
}

#[test]
fn v2_envelope_has_stable_non_secret_key_id_and_restores_json() {
    let object_key = "prod/aether-data-backup-20260524-010000.json.zst.aes256gcm";
    let compressed = compressed_json(json!({
        "version": "1.6",
        "exported_at": "2026-05-24T01:00:00Z",
        "value": 42
    }));
    let (first, first_id) =
        encrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, object_key, &compressed).unwrap();
    let (second, second_id) =
        encrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, object_key, &compressed).unwrap();

    assert_eq!(
        first[BACKUP_ENVELOPE_MAGIC.len()],
        BACKUP_ENVELOPE_VERSION_V2
    );
    assert_eq!(first_id, second_id);
    assert_ne!(
        first, second,
        "fresh nonces must produce different envelopes"
    );
    let (_, other_id) = encrypt_backup_bytes("different-secret", object_key, &compressed).unwrap();
    assert_ne!(first_id, other_id);

    let restored = restore_backup_json(
        object_key,
        &first,
        &[
            BackupDecryptionKey::current("wrong-secret").unwrap(),
            BackupDecryptionKey::current(DEVELOPMENT_ENCRYPTION_KEY).unwrap(),
        ],
        BackupRestoreLimits::default(),
    )
    .unwrap();
    assert_eq!(restored.envelope_version, BACKUP_ENVELOPE_VERSION_V2);
    assert_eq!(restored.scope(), super::BackupRestoreScope::Data);
    let expected_key_id = super::encode_key_id(&first_id);
    assert_eq!(restored.key_id.as_deref(), Some(expected_key_id.as_str()));
    let json: serde_json::Value = serde_json::from_slice(restored.json_bytes()).unwrap();
    assert_eq!(json["value"], 42);
}

#[test]
fn v2_unknown_key_id_fails_before_authenticated_decryption() {
    let object_key = "prod/aether-data-backup-20260524-010000.json.zst.aes256gcm";
    let compressed = compressed_json(json!({
        "version": "1.6",
        "exported_at": "2026-05-24T01:00:00Z"
    }));
    let (encrypted, _) =
        encrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, object_key, &compressed).unwrap();
    let mut forged_key_id = encrypted.clone();
    forged_key_id[BACKUP_ENVELOPE_MAGIC.len() + 1] ^= 1;

    let error = restore_backup_json(
        object_key,
        &forged_key_id,
        &[BackupDecryptionKey::current(DEVELOPMENT_ENCRYPTION_KEY).unwrap()],
        BackupRestoreLimits::default(),
    )
    .unwrap_err();
    assert!(matches!(error, BackupRestoreError::UnknownKeyId(_)));
}

#[test]
fn v2_aad_rejects_object_key_swap() {
    let object_key = "prod/aether-data-backup-20260524-010000.json.zst.aes256gcm";
    let compressed = compressed_json(json!({
        "version": "1.6",
        "exported_at": "2026-05-24T01:00:00Z"
    }));
    let (encrypted, _) =
        encrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, object_key, &compressed).unwrap();
    let error = restore_backup_json(
        "prod/aether-users-backup-20260524-010000.json.zst.aes256gcm",
        &encrypted,
        &[BackupDecryptionKey::current(DEVELOPMENT_ENCRYPTION_KEY).unwrap()],
        BackupRestoreLimits::default(),
    )
    .unwrap_err();
    assert!(matches!(error, BackupRestoreError::AuthenticationFailed));
}

#[test]
fn restore_rejects_traversal_and_non_backup_object_keys_before_decryption() {
    for object_key in [
        "../aether-data-backup-20260524-010000.json.zst.aes256gcm",
        "/aether-data-backup-20260524-010000.json.zst.aes256gcm",
        "prod//aether-data-backup-20260524-010000.json.zst.aes256gcm",
        "prod/aether-data-backup-invalid.json.zst.aes256gcm",
        "prod/not-an-aether-backup-20260524-010000.json.zst.aes256gcm",
    ] {
        let error = restore_backup_json(object_key, b"", &[], BackupRestoreLimits::default())
            .expect_err("unsafe object key must fail before envelope processing");
        assert!(
            matches!(error, BackupRestoreError::InvalidObjectKey),
            "unexpected error for {object_key}: {error}"
        );
    }
}

#[test]
fn restore_keeps_v1_compatibility_and_tries_only_legacy_candidates() {
    let object_key = "prod/aether-config-backup-20260524-010000.json.zst.aes256gcm";
    let compressed = compressed_json(json!({
        "version": "2.3",
        "exported_at": "2026-05-24T01:00:00Z",
        "config_data": {}
    }));
    let encrypted = encrypt_v1_for_test(DEVELOPMENT_ENCRYPTION_KEY, object_key, &compressed);
    let restored = restore_backup_json(
        object_key,
        &encrypted,
        &[
            BackupDecryptionKey::v2_only(DEVELOPMENT_ENCRYPTION_KEY).unwrap(),
            BackupDecryptionKey::historical("wrong-legacy-secret").unwrap(),
            BackupDecryptionKey::historical(DEVELOPMENT_ENCRYPTION_KEY).unwrap(),
        ],
        BackupRestoreLimits::default(),
    )
    .unwrap();
    assert_eq!(restored.envelope_version, BACKUP_ENVELOPE_VERSION_V1);
    assert_eq!(restored.key_id, None);
    assert_eq!(restored.export_version.as_deref(), Some("2.3"));

    // 17 个互不相同的合法 base64-32 字节直接密钥：本段只验证“legacy 候选 >16 → TooManyLegacyKeys”，
    // 不测口令强度、不解密。直接密钥走 decode_direct_fernet_key（生产已支持路径），跳过 PBKDF2，
    // 避免本用例为计数语义再付 17×10 万次迭代；上半段 DEVELOPMENT_ENCRYPTION_KEY 真实 v1 兼容
    // 与 wrong-legacy-secret 派生路径保持不变。
    let too_many: Vec<_> = (0..17)
        .map(|index| {
            let mut material = [0u8; 32];
            material[0] = index as u8 + 1;
            material[31] = index as u8 + 1;
            let secret = base64::engine::general_purpose::STANDARD.encode(material);
            BackupDecryptionKey::historical(secret).unwrap()
        })
        .collect();
    assert!(matches!(
        restore_backup_json(
            object_key,
            &encrypted,
            &too_many,
            BackupRestoreLimits::default()
        ),
        Err(BackupRestoreError::TooManyLegacyKeys)
    ));
}

#[test]
fn restore_rejects_zstd_output_over_limit() {
    let object_key = "prod/aether-users-backup-20260524-010000.json.zst.aes256gcm";
    let compressed = compressed_json(json!({
        "version": "1.6",
        "exported_at": "2026-05-24T01:00:00Z",
        "padding": "x".repeat(4096)
    }));
    let (encrypted, _) =
        encrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, object_key, &compressed).unwrap();
    let error = restore_backup_json(
        object_key,
        &encrypted,
        &[BackupDecryptionKey::current(DEVELOPMENT_ENCRYPTION_KEY).unwrap()],
        BackupRestoreLimits {
            max_encrypted_bytes: encrypted.len(),
            max_json_bytes: 128,
        },
    )
    .unwrap_err();
    assert!(matches!(error, BackupRestoreError::JsonSizeLimit { .. }));
}
