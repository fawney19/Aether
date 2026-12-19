//! Opt-in HTTP fixture for tools/verify_console_external.py. This harness
//! belongs to the libtest executable only. The production binary has no
//! fixture flags, alternate trust roots, test accounts or mock routes.
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::infrastructure::backup::store::FakeBackupObjectStore;
use crate::{build_router_with_state, GatewayDataConfig, VideoTaskTruthSourceMode};

pub(crate) struct Services {
    pub(crate) backups: FakeBackupObjectStore,
    asset: String,
    sums: String,
}

static SERVICES: OnceLock<Services> = OnceLock::new();

pub(crate) fn services() -> Option<&'static Services> {
    SERVICES.get()
}

impl Services {
    pub(crate) fn target(&self) -> (String, String, Option<String>) {
        ("v0.0.2".into(), self.asset.clone(), Some(self.sums.clone()))
    }

    pub(crate) fn download(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
        let name = if url == self.asset {
            "fixture.tar.gz"
        } else if url == self.sums {
            "fixture.sums"
        } else {
            return Err("unexpected fixture download".into());
        };
        let bytes = std::fs::read(name).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > max_bytes {
            return Err("oversized fixture".into());
        }
        Ok(bytes)
    }

    pub(crate) fn media(&self, url: &url::Url, header: Option<(&str, &str)>) -> reqwest::Response {
        // Called only after the application's origin and target policy checks.
        // Never connect to the public IP used by the URL validation test.
        assert_eq!(url.path(), "/fixture.mp4");
        assert_eq!(header.map(|(k, _)| k), Some("x-goog-api-key"));
        http::Response::builder()
            .header("content-type", "video/mp4")
            .header("cache-control", "public")
            .header("x-upstream", "private")
            .body(reqwest::Body::from("local-video-content"))
            .unwrap()
            .into()
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Startup {
    port: u16,
    runtime_port: u16,
    postgres_port: u16,
    postgres_password: String,
    asset_name: String,
}

#[test]
#[ignore = "managed by tools/verify_console_external.py in a disposable directory"]
fn isolated_console_gateway() {
    if std::env::var("AETHER_TEST_CONSOLE_PROCESS").as_deref() != Ok("1") {
        return;
    }
    let input: Startup = serde_json::from_reader(std::io::stdin().lock()).unwrap();
    assert!(input
        .postgres_password
        .bytes()
        .all(|b| b.is_ascii_hexdigit()));
    let work = std::env::current_dir().unwrap();
    assert!(work
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("aether-console-"));
    assert_eq!(
        PathBuf::from(std::env::var_os("AETHER_BASE_DIR").unwrap()),
        work.join("installation")
    );
    let prefix = "https://github.com/fawney19/Aether/releases/download/v0.0.2/";
    assert!(SERVICES
        .set(Services {
            backups: FakeBackupObjectStore::default(),
            asset: format!("{prefix}{}", input.asset_name),
            sums: format!("{prefix}SHA256SUMS"),
        })
        .is_ok());

    super::run_async_test_on_large_stack("console-services", 16 << 20, move || async move {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", input.port))
            .await
            .unwrap();
        let runtime = format!("http://127.0.0.1:{}", input.runtime_port);
        let database = format!(
            "postgres://postgres:{}@127.0.0.1:{}/aether_test",
            input.postgres_password, input.postgres_port
        );
        let config = GatewayDataConfig::from_postgres_url(database, false)
            .with_encryption_key(std::env::var("AETHER_GATEWAY_DATA_ENCRYPTION_KEY").unwrap());
        // The unit-test defaults store users and wallets in memory. They must
        // share PostgreSQL with group membership, sessions and video owners.
        let mut state = super::build_state_with_execution_runtime_override(runtime.clone())
            .with_data_config(config)
            .unwrap()
            .without_auth_user_store_for_tests()
            .without_auth_session_store_for_tests()
            .without_auth_user_model_capability_store_for_tests()
            .with_video_task_truth_source_mode(VideoTaskTruthSourceMode::RustAuthoritative)
            .with_provider_oauth_token_url_for_tests("codex", format!("{runtime}/oauth/token"))
            .with_provider_oauth_token_url_for_tests(
                "claude_code",
                format!("{runtime}/claude/token"),
            )
            .with_provider_oauth_token_url_for_tests("claude_code_cookie_base_url", runtime);
        state.auth_wallet_store = None;
        state.prepare_database_for_startup().await.unwrap();
        state.run_database_migrations().await.unwrap();
        state.run_database_backfills().await.unwrap();
        state.bootstrap_admin_from_env().await.unwrap();
        let router = build_router_with_state(state);
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
}
