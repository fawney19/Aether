use super::*;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

mod backend_contracts;
mod dead_letter_transfer;
mod memory;
mod redis_backend;
mod score_window;
mod stream_receive;
mod usage_limit_cleanup;
mod usage_limits;

async fn redis_test_connection(url: &str) -> ::redis::aio::MultiplexedConnection {
    ::redis::Client::open(url)
        .expect("test Redis client")
        .get_multiplexed_async_connection()
        .await
        .expect("test Redis connection")
}

async fn redis_runtime_for_test(prefix: &str) -> Option<(TestRedisServer, RuntimeState)> {
    let redis = TestRedisServer::start().await?;
    let runtime = RuntimeState::redis(
        RedisClientConfig {
            url: redis.redis_url.clone(),
            key_prefix: Some(format!(
                "aether-runtime-test-{prefix}-{}",
                std::process::id()
            )),
        },
        Some(1_000),
    )
    .await
    .ok()?;
    Some((redis, runtime))
}

struct TestRedisServer {
    child: Option<Child>,
    binary: String,
    port: u16,
    workdir: PathBuf,
    redis_url: String,
}

impl TestRedisServer {
    async fn start() -> Option<Self> {
        let port = reserve_local_port().ok()?;
        let workdir = std::env::temp_dir().join(format!(
            "aether-runtime-state-redis-{}-{port}",
            std::process::id()
        ));
        std::fs::create_dir_all(&workdir).ok()?;
        let binary = std::env::var("AETHER_REDIS_SERVER_BIN")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "redis-server".to_string());
        let mut server = Self {
            child: None,
            binary,
            port,
            workdir,
            redis_url: format!("redis://127.0.0.1:{port}/0"),
        };
        server.restart().await.ok()?;
        Some(server)
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    async fn restart(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.stop();
        let child = Command::new(&self.binary)
            .arg("--save")
            .arg("")
            .arg("--appendonly")
            .arg("no")
            .arg("--port")
            .arg(self.port.to_string())
            .arg("--dir")
            .arg(&self.workdir)
            .arg("--bind")
            .arg("127.0.0.1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        self.child = Some(child);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if redis_ping(self.port).await.unwrap_or(false) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.stop();
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timed out waiting for test redis-server",
        )
        .into())
    }
}

impl Drop for TestRedisServer {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.workdir);
    }
}

async fn redis_ping(port: u16) -> Result<bool, std::io::Error> {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
    stream.write_all(b"*1\r\n$4\r\nPING\r\n").await?;
    let mut buffer = [0_u8; 16];
    let len = stream.read(&mut buffer).await?;
    Ok(buffer[..len].starts_with(b"+PONG"))
}

fn reserve_local_port() -> Result<u16, std::io::Error> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}
