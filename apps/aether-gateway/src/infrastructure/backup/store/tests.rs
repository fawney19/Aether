use super::{list_prefix_path, BackupObjectCreateResult, BackupObjectStore, FakeBackupObjectStore};

#[tokio::test]
async fn fake_backup_object_store_puts_and_lists() {
    let store = FakeBackupObjectStore::default();
    store
        .put_object(
            "prod/aether-data-backup-20260524-010000.json.zst",
            bytes::Bytes::from_static(b"one"),
        )
        .await
        .unwrap();
    store
        .put_object(
            "prod/aether-data-backup-20260524-020000.json.zst",
            bytes::Bytes::from_static(b"two"),
        )
        .await
        .unwrap();

    let keys = store.list_keys_limited("prod/", 2).await.unwrap();
    assert_eq!(
        keys,
        vec![
            "prod/aether-data-backup-20260524-010000.json.zst",
            "prod/aether-data-backup-20260524-020000.json.zst",
        ]
    );
}

#[tokio::test]
async fn fake_backup_object_store_enforces_read_and_listing_limits() {
    let store = FakeBackupObjectStore::default();
    store
        .put_object("prod/one", bytes::Bytes::from_static(b"1234"))
        .await
        .unwrap();
    store
        .put_object("prod/two", bytes::Bytes::from_static(b"5678"))
        .await
        .unwrap();

    assert!(store.get_object_limited("prod/one", 3).await.is_err());
    assert_eq!(
        store.get_object_limited("prod/one", 4).await.unwrap(),
        bytes::Bytes::from_static(b"1234")
    );
    assert!(store.list_keys_limited("prod/", 1).await.is_err());
    assert_eq!(store.list_keys_limited("prod/", 2).await.unwrap().len(), 2);
}

#[tokio::test]
async fn fake_backup_object_store_conditional_put_never_overwrites() {
    let store = FakeBackupObjectStore::default();
    let key = "prod/aether-data-backup-20260524-010000.json.zst.aes256gcm";

    assert_eq!(
        store
            .put_object_if_absent(key, bytes::Bytes::from_static(b"first"))
            .await
            .unwrap(),
        BackupObjectCreateResult::Created
    );
    assert_eq!(
        store
            .put_object_if_absent(key, bytes::Bytes::from_static(b"second"))
            .await
            .unwrap(),
        BackupObjectCreateResult::AlreadyExists
    );
    assert_eq!(
        store.object_bytes(key).await.as_deref(),
        Some(b"first".as_slice())
    );
}

#[tokio::test]
async fn fake_backup_object_store_lists_normalized_directory_prefixes() {
    let store = FakeBackupObjectStore::default();
    store
        .put_object(
            "prod/aether-data-backup-20260524-010000.json.zst",
            bytes::Bytes::from_static(b"one"),
        )
        .await
        .unwrap();
    store
        .put_object(
            "prod-backups/aether-data-backup-20260524-010000.json.zst",
            bytes::Bytes::from_static(b"two"),
        )
        .await
        .unwrap();

    let keys = store.list_keys_limited("prod", 10).await.unwrap();

    assert_eq!(
        keys,
        vec!["prod/aether-data-backup-20260524-010000.json.zst"]
    );
}

#[test]
fn s3_list_prefix_path_lets_object_store_add_directory_delimiter() {
    assert_eq!(
        list_prefix_path("prod/")
            .as_ref()
            .map(std::string::ToString::to_string)
            .as_deref(),
        Some("prod")
    );
    assert!(list_prefix_path("").is_none());
}
