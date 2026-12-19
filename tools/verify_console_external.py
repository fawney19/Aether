"""Run external-service branches with a separate Rust test executable.

The child process is a libtest fixture. Only its execution runtime, video body,
release files and object storage are simulated. Requests go through the gateway
router with real local sessions and an empty temporary PostgreSQL database.
Never start or restart an installed gateway, execute a downloaded binary, call
a vendor or use any credentials from the workspace.
"""
import hashlib
import io
import json
import platform
import runpy
import signal
import subprocess
import tarfile
import time
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from urllib.parse import parse_qs, urlencode, urlsplit

ROOT = Path(__file__).resolve().parents[1]
TEST_NAME = "tests::console_services::isolated_console_gateway"

# These scenarios rely on simulated media, grants, credits, object storage
# or releases. Don't let a successful call in the test executable hide a
# missing assertion on any other route in the normal gateway executable.
EXTERNAL_ROUTES = {
    "GET /api/admin/provider-oauth/providers/{param}/cookie-authorize/tasks/{param}",
    "GET /api/admin/video-tasks/{param}/video",
    "GET /api/users/me/tasks/{param}/video",
    "POST /api/admin/endpoints/keys/{param}/codex-reset-credit/consume",
    "POST /api/admin/provider-oauth/keys/{param}/refresh",
    "POST /api/admin/provider-oauth/providers/{param}/complete",
    "POST /api/admin/provider-oauth/providers/{param}/cookie-authorize",
    "POST /api/admin/provider-oauth/providers/{param}/cookie-authorize/tasks",
    "POST /api/admin/system/apply-update",
    "POST /api/admin/system/backups/s3/run",
    "POST /api/admin/system/prepare-update",
    "POST /api/admin/system/rollback",
}


def executable():
    output = subprocess.check_output(
        ["cargo", "test", "--locked", "-p", "aether-gateway", "--lib", "--no-run", "--message-format=json"],
        cwd=ROOT,
    )
    artifacts = [row["executable"] for row in map(json.loads, output.splitlines())
                 if row.get("executable") and row["target"]["name"] == "aether_gateway" and row["profile"]["test"]]
    if len(artifacts) != 1:
        raise RuntimeError("Expected one aether-gateway libtest executable")
    return artifacts[0]


def prepare_release(work):
    root = work / "installation"
    first = root / "releases/v0.0.1"
    for path in (root, root / "releases", first, first / "bin", first / "frontend"):
        path.mkdir(mode=0o700)
    (first / "bin/aether-gateway").write_bytes(b"first fixture")
    (first / "frontend/index.html").write_bytes(b"first")
    (root / "current").symlink_to(first, target_is_directory=True)
    os_name = {"Linux": "linux", "Darwin": "macos"}[platform.system()]
    arch = {"arm64": "arm64", "aarch64": "arm64", "x86_64": "amd64"}[platform.machine()]
    asset = f"aether-v0.0.2-{os_name}-{arch}.tar.gz"
    archive = work / "fixture.tar.gz"
    with tarfile.open(archive, mode="w:gz") as package:
        for name, body in [("bin/aether-gateway", b"second fixture"), ("frontend/index.html", b"second")]:
            entry = tarfile.TarInfo(name)
            entry.size = len(body)
            package.addfile(entry, io.BytesIO(body))
    checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
    (work / "fixture.sums").write_text(f"{checksum}  {asset}\n")
    return root, asset


@contextmanager
def local_runtime():
    """Each plan terminates here. Never forward a URL or record headers."""
    events = []
    unknown = []
    reset_at = int(time.time()) + 3600

    class Runtime(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            if self.path != "/v1/execute/sync":
                self.send_error(404)
                return
            plan = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            name = plan["request_id"]
            path = urlsplit(plan["url"]).path
            response = {"request_id": name, "status_code": 200, "headers": {"content-type": "application/json"}}
            if name == "provider-oauth:claude-cookie-organizations":
                events.append("organizations")
                body = [{"uuid": "org-console", "raven_type": "team"}]
            elif name == "provider-oauth:claude-cookie-authorize":
                events.append("grant")
                args = {"code": "fixture-code", "state": plan["body"]["json_body"]["state"]}
                body = {"redirect_uri": "https://platform.claude.com/oauth/code/callback?" + urlencode(args)}
            elif name in ("provider-oauth:exchange-code", "provider-oauth:refresh-token",
                          "provider-oauth:local-refresh-token"):
                events.append("exchange" if name.endswith("exchange-code") else "refresh")
                seq = len(events)
                body = {"access_token": f"local-fixture-access-{seq}", "refresh_token": f"local-fixture-renew-{seq}",
                        "expires_in": 3600}
                if path.endswith("/claude/token"):
                    body.update(organization={"uuid": "org-console"},
                                account={"uuid": f"fixture-{seq}", "email_address": f"user{seq}@example.test"})
                else:
                    body.update(token_type="Bearer", email="local@example.test",
                                account_id="acct-local", plan_type="plus")
            elif name.startswith("claude-code-quota:"):
                events.append("claude-quota")
                body = {"five_hour": {"utilization": 10.0}}
            elif (path.endswith("/rate-limit-reset-credits/consume") and plan["method"] == "POST"
                  and plan["body"]["json_body"] == {"redeem_request_id": "console-local"}):
                events.append("consume")
                body = {"outcome": "reset"}
            elif path.endswith("/wham/usage"):
                events.append("usage")
                body = {"plan_type": "plus", "rate_limit": {"primary_window": {
                    "used_percent": 0.0 if "consume" in events else 100.0,
                    "reset_at": reset_at, "window_minutes": 300,
                }}}
            elif path.endswith("/rate-limit-reset-credits"):
                events.append("credits")
                body = {"available_count": 0 if "consume" in events else 1, "credits": []}
            else:
                unknown.append(name.partition(":")[0])
                response["status_code"] = 400
                body = {"error": "unknown local fixture"}
            now = int(time.time() * 1000)
            response["response_observation"] = {"request_started_at_unix_ms": now,
                "response_headers_observed_at_unix_ms": now, "request_order_id": f"event-{len(events)}"}
            response["body"] = {"json_body": body}
            encoded = json.dumps(response).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(encoded)))
            self.end_headers()
            self.wfile.write(encoded)

    with ThreadingHTTPServer(("127.0.0.1", 0), Runtime) as server:
        thread = Thread(target=server.serve_forever, args=(0.05,), daemon=True)
        thread.start()
        try:
            yield server.server_port, events
            assert not unknown, "Unexpected execution plan"
        finally:
            server.shutdown()
            thread.join(timeout=2)


def wait_for(fetch, finished):
    for _ in range(160):
        result = fetch()
        if finished(result):
            return result
        time.sleep(0.05)
    raise AssertionError("Timed out waiting for the local fixture")


def add_provider(admin, kind):
    return admin.post("/api/admin/providers/", {
        "name": "Local " + kind, "provider_type": kind, "is_active": False,
    }, (200, 201))["id"]


def check_media(console, admin, pg):
    def user(name):
        secret = console["password"]()
        admin.post("/api/admin/users", {"username": name, "password": secret}, (200, 201))
        client = console["Client"](admin.base, libtest=True)
        identity = client.login(name, secret)
        assert identity["role"] == "user"
        return client, identity["id"]

    owner, user_id = user("movieowner")
    other, _ = user("movieviewer")
    # Use a literal address so the normal public address validator never
    # performs external DNS. The libtest transport produces bytes in memory.
    provider = add_provider(admin, "custom")
    api = f"/api/admin/endpoints/providers/{provider}"
    endpoint = admin.post(api + "/endpoints", {
        "provider_id": provider, "api_format": "gemini:video", "is_active": False,
        "base_url": "https://8.8.8.8",
    }, (200, 201))
    key = admin.post(api + "/keys", {
        "name": "Media", "api_formats": ["gemini:video"], "auth_type": "api_key", "api_key": "fixture-media",
    }, (200, 201))
    check = console["ConsoleChecks"]()
    check.pg = pg
    check.seed_database(f"""
        INSERT INTO video_tasks (id, user_id, short_id, request_id, model, prompt, client_api_format,
            provider_api_format, status, progress_percent, created_at, updated_at,
            provider_id, endpoint_id, key_id, video_url)
        VALUES ('media', '{user_id}', 'media', 'media-local', 'sample', 'sample',
           'gemini:video', 'gemini:video', 'completed', 100, NOW(), NOW(),
           '{provider}', '{endpoint["id"]}', '{key["id"]}', 'https://8.8.8.8/fixture.mp4');
    """)
    personal = "/api/users/me/tasks/media/video"
    management = "/api/admin/video-tasks/media/video"
    other.get(personal, 404)
    owner.get(management, 401)
    for client, path in ((owner, personal), (admin, management)):
        assert client.get(path) == b"local-video-content"
        assert client.last_headers["Content-Type"] == "video/mp4"
        assert "no-store" in client.last_headers["Cache-Control"]
        assert "x-upstream" not in client.last_headers
    owner.logout()
    other.logout()


def check_provider_grants(admin, events):
    prefix = "/api/admin/provider-oauth/providers/"
    provider = add_provider(admin, "claude_code")
    cookie = prefix + provider + "/cookie-authorize"
    item = admin.post(cookie, {"cookie": "local-fixture-one", "name": "One"})
    assert item["has_refresh_token"] and not item["temporary"]
    assert "local-fixture" not in json.dumps(item)
    start = admin.post(cookie + "/tasks", {"cookies": ["local-fixture-two", ""]})
    assert start["import_kind"] == "cookie_authorize"
    report = wait_for(lambda: admin.get(cookie + "/tasks/" + start["task_id"]),
                      lambda row: row["status"] in ("completed", "failed"))
    assert report["status"] == "completed" and report["processed"] == 2
    assert report["success"] == 1 and report["failed"] == 1
    assert "local-fixture" not in json.dumps(report)
    assert events.count("grant") == 2
    provider = add_provider(admin, "codex")
    path = prefix + provider
    auth = admin.post(path + "/start")
    state = parse_qs(urlsplit(auth["authorization_url"]).query)["state"][0]
    callback = auth["redirect_uri"] + "?" + urlencode({"code": "fixture", "state": state})
    linked = admin.post(path + "/complete", {"callback_url": callback, "name": "Local"})
    assert linked["provider_type"] == "codex" and linked["has_refresh_token"]
    assert "local-fixture" not in json.dumps(linked)
    key = linked["key_id"]
    result = admin.post(f"/api/admin/provider-oauth/keys/{key}/refresh")
    assert result["provider_type"] == "codex" and result["has_refresh_token"]
    assert events.count("refresh") == 1 and "local-fixture" not in json.dumps(result)
    return provider, key


def check_credit(admin, events, provider, key):
    endpoints = "/api/admin/endpoints/"
    api = endpoints + "providers/" + provider
    before = admin.post(api + "/refresh-quota", {"key_ids": [key]})
    assert before["success"] == 1
    row = next(row for row in admin.get(api + "/keys") if row["id"] == key)
    metadata = row["upstream_metadata"]["codex"]
    assert metadata["primary_used_percent"] == 100
    body = {"idempotency_key": "console-local",
            "expected_credential_generation": metadata.get("credential_generation")}
    path = endpoints + "keys/" + key + "/codex-reset-credit/consume"
    result = admin.post(path, body)
    assert result["status"] == "success" and result["refresh_status"] == "success"
    assert admin.post(path, body)["status"] == "success"
    assert events.count("consume") == 1
    updated = next(row for row in admin.get(api + "/keys") if row["id"] == key)
    assert updated["upstream_metadata"]["codex"]["primary_used_percent"] == 0


def check_storage(admin):
    system = "/api/admin/system/"
    for key, value in {
        "endpoint": "https://storage.example.test", "bucket": "console-test",
        "access_key_id": "test-storage-id", "secret_access_key": "test-storage-secret",
        "scope": "config", "region": "us-east-1",
    }.items():
        admin.request("PUT", system + "configs/backup_s3_" + key, {"value": value})
    task = admin.post(system + "backups/s3/run", {})["task"]
    assert task["status"] == "queued"
    report = wait_for(lambda: admin.get("/api/admin/tasks/" + task["id"]),
                      lambda row: row["status"] in ("succeeded", "failed"))
    assert report["status"] == "succeeded"
    result = report["result"]
    assert result["scope"] == "config" and result["bytes"] > 0 and result["encryption"]
    assert "test-storage-secret" not in json.dumps(report)


def check_updates(admin, root, process):
    path = "/api/admin/system/"
    capabilities = admin.get(path + "update-capability")
    assert capabilities["supported"] and not capabilities["rollback_available"]
    version = {"version": "v0.0.2"}
    admin.post(path + "apply-update", version, 428)
    admin.post(path + "rollback", {}, 428)
    started = admin.post(path + "prepare-update", version)
    assert started["started"] and not started["need_restart"]
    report = wait_for(lambda: admin.get(path + "update-status"),
                      lambda row: row["phase"] in ("prepared", "failed"))
    assert report["phase"] == "prepared" and not report["error"]
    assert (root / "current/frontend/index.html").read_bytes() == b"first"
    assert (root / "releases/v0.0.2/frontend/index.html").read_bytes() == b"second"
    applied = admin.post(path + "apply-update", version)
    assert applied["started"] and applied["need_restart"]
    assert process.wait(timeout=12) == 75
    assert (root / "current").resolve() == root / "releases/v0.0.2"


def check_rollback(admin, root, process):
    path = "/api/admin/system/"
    assert admin.get(path + "update-capability")["rollback_available"]
    rollback = admin.post(path + "rollback", {})
    assert rollback["started"] and rollback["need_restart"]
    assert process.wait(timeout=12) == 75
    assert (root / "current").resolve() == root / "releases/v0.0.1"


def run(console):
    program = executable()
    with console["isolated_environment"]() as (work, env, base, pg, _), local_runtime() as (runtime_port, events):
        installation, asset = prepare_release(work)
        env.update(AETHER_BASE_DIR=str(installation), AETHER_UPDATE_STRATEGY="self", AETHER_TEST_CONSOLE_PROCESS="1")
        db = urlsplit(env["DATABASE_URL"])
        startup = {"port": urlsplit(base).port, "runtime_port": runtime_port,
                   "postgres_port": db.port, "postgres_password": db.password, "asset_name": asset}
        args = [program, "--exact", TEST_NAME, "--ignored", "--nocapture"]
        for step in ("apply", "rollback", "history"):
            with console["gateway_process"](work, env, base, args, startup=startup) as process:
                admin = console["Client"](base, libtest=True)
                admin.login(console["ADMIN"], env["ADMIN_PASSWORD"])
                if step == "apply":
                    check_media(console, admin, pg)
                    provider, key = check_provider_grants(admin, events)
                    check_credit(admin, events, provider, key)
                    check_storage(admin)
                    check_updates(admin, installation, process)
                elif step == "rollback":
                    check_rollback(admin, installation, process)
                else:
                    system = "/api/admin/system/"
                    assert not admin.get(system + "update-capability")["rollback_available"]
                    history = admin.get(system + "update-history")["entries"]
                    assert {entry["operation"] for entry in history if entry["success"]} == {"prepare", "apply", "rollback"}
                    admin.logout()
    missing = EXTERNAL_ROUTES - console["Client"].coverage.libtest_hits
    if missing:
        raise AssertionError(f"Missing external service assertions: {sorted(missing)}")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    checks = runpy.run_path(str(ROOT / "tools/verify_console.py"))
    coverage = checks["Client"].coverage = checks["ApiCoverage"]()
    run(checks)
    coverage.report()
