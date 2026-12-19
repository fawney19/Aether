"""Verify console workflows against a disposable gateway, PostgreSQL and Redis.

Run python3 -I tools/verify_console.py after building aether-gateway. No service
URLs, existing accounts, .env files or external providers are needed.
"""

import json
import os
import re
import secrets
import select
import signal
import socket
import subprocess
import sys
import tempfile
import time
import unittest
import uuid
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
from datetime import datetime, timedelta, timezone
from email import policy
from email.parser import BytesParser
from http.cookiejar import CookieJar
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from urllib.error import HTTPError
from urllib.parse import quote
from urllib.request import (
    HTTPCookieProcessor,
    HTTPRedirectHandler,
    ProxyHandler,
    Request,
    build_opener,
)

ROOT = Path(__file__).resolve().parents[1]
GATEWAY = ROOT / "target/debug/aether-gateway"
ADMIN = "consoleadmin"


def password():
    return secrets.token_hex(18) + "qZ8!"


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


@contextmanager
def local_provider_api():
    """Serve only synthetic responses, never log headers or request bodies."""
    events = []

    class Provider(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_CONNECT(self):
            # Terminate HTTPS connectivity probes here. This fake proxy does
            # not perform DNS resolution or forward any traffic.
            events.append((self.command, self.path))
            self.send_error(503, "Local offline proxy")

        def do_GET(self):
            events.append((self.command, self.path))
            status = 200
            if self.path.startswith("/upload/v1beta/files?"):
                content = self.rfile.read(int(self.headers.get("Content-Length", "0")))
                if content == b"local-file-content" and self.headers.get_content_type() == "text/plain":
                    body = {"file": {"name": "files/local-sample", "mimeType": "text/plain"}}
                else:
                    status, body = 400, {"error": {"message": "Unexpected file contents"}}
            elif self.path == "/models":
                body = {"object": "list", "data": [
                    {"id": "local-run", "object": "model", "owned_by": "local", "created": 100},
                ]}
            elif self.path == "/chat/completions":
                # Succeed for the direct request, fail the next candidate once.
                if events.count(("POST", self.path)) == 2:
                    status = 503
                    body = {"error": {"message": "Test service unavailable", "type": "server_error"}}
                else:
                    body = {
                        "id": "local-completion", "object": "chat.completion",
                        "model": "local-run", "created": 100,
                        "choices": [{"index": 0, "message": {"role": "assistant", "content": "local reply"},
                                     "finish_reason": "stop"}],
                        "usage": {"prompt_tokens": 2, "completion_tokens": 2, "total_tokens": 4},
                    }
            elif self.path in ("/api/user/self", "/api/user/balance", "/api/user/checkin"):
                body = {
                    "success": True, "message": "ok",
                    "data": {
                        "id": 1, "username": "example", "quota": 2500000, "used_quota": 1000000,
                        "quota_awarded": 5, "checked_in": True, "checkin_days": 1,
                    },
                }
            else:
                status = 404
                body = {"error": "Unknown local fixture"}
            payload = json.dumps(body).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        do_POST = do_GET

    with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
        thread = Thread(target=server.serve_forever, args=(0.05,), daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", events
        finally:
            server.shutdown()
            thread.join(timeout=2)


def receive_smtp_probe(listener):
    conn, _ = listener.accept()
    with conn, conn.makefile("rb") as stream:
        conn.settimeout(5)
        conn.sendall(b"220 console.test\r\n")
        if not stream.readline(1024).startswith(b"EHLO "):
            raise AssertionError("Expected a local SMTP handshake")
        conn.sendall(b"250 hello\r\n")
        if stream.readline(1024).strip() != b"QUIT":
            raise AssertionError("Probe must not send a message")
        conn.sendall(b"221 bye\r\n")


def receive_test_email(listener):
    """Accept one message on loopback, with no forwarding or disk storage."""
    conn, _ = listener.accept()
    with conn, conn.makefile("rb") as stream:
        conn.settimeout(5)
        conn.sendall(b"220 console.test\r\n")
        for verb, reply in (
            (b"EHLO ", b"250 hello"),
            (b"MAIL FROM:<owner@example.test>", b"250 ok"),
            (b"RCPT TO:<registration@example.test>", b"250 ok"),
            (b"DATA", b"354 continue"),
        ):
            if not stream.readline(1024).startswith(verb):
                raise AssertionError("Unexpected test mail envelope")
            conn.sendall(reply + b"\r\n")
        data = bytearray()
        while len(data) < 1024 * 1024:
            line = stream.readline(8192)
            if not line:
                raise AssertionError("Incomplete test message")
            if line == b".\r\n":
                break
            data.extend(line)
        else:
            raise AssertionError("Test message too large")
        conn.sendall(b"250 received\r\n")
        if stream.readline(1024).strip() != b"QUIT":
            raise AssertionError("Unexpected SMTP termination")
        conn.sendall(b"221 bye\r\n")
        return BytesParser(policy=policy.default).parsebytes(bytes(data))


def docker(*args, env=None, data=None):
    return subprocess.check_output(["docker", *args], text=True, env=env, input=data, timeout=60).strip()


def service_image(name):
    compose = (ROOT / "docker-compose.yml").read_text()
    match = re.search(rf"^\s*image:\s+({re.escape(name)}:\S+@sha256:[0-9a-f]{{64}})\s*$", compose, re.M)
    if not match:
        raise RuntimeError(f"Missing pinned {name} image in docker-compose.yml")
    return match[1]


@contextmanager
def service(name, container_port, *args, env=None, command=()):
    """Only publish the exact image pinned in compose to a random local port."""
    mount = "/var/lib/postgresql/data" if name == "postgres" else "/data"
    cid = docker(
        "run",
        "--rm",
        "--detach",
        "--pull=never",
        "--tmpfs",
        mount,
        "--publish",
        f"127.0.0.1::{container_port}",
        *args,
        service_image(name),
        *command,
        env=env,
    )
    try:
        addr = docker("port", cid, f"{container_port}/tcp")
        if not re.fullmatch(r"127\.0\.0\.1:\d+", addr):
            raise RuntimeError(f"Invalid {name} binding")
        yield cid, addr
    finally:
        docker("stop", "--time=4", cid)


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def transport(cookies=None):
    return build_opener(ProxyHandler({}), NoRedirect(), HTTPCookieProcessor(cookies))


@contextmanager
def isolated_gateway(*, track_sql=False, plugin_host=None, codex_service=None, release=False, static_dir=None):
    binary = ROOT / "target/release/aether-gateway" if release else GATEWAY
    if not binary.is_file():
        flag = " --release" if release else ""
        raise RuntimeError(f"Run cargo build --locked{flag} -p aether-gateway --bin aether-gateway first")
    with isolated_environment(track_sql=track_sql, plugin_host=plugin_host, codex_service=codex_service) as setup:
        work, env, base, pg, redis = setup
        if static_dir is not None:
            env["AETHER_GATEWAY_STATIC_DIR"] = str(static_dir.resolve(strict=True))
        gateway_port = base.rsplit(":", 1)[1]
        args = [binary, "--app-port", gateway_port, "--loopback-only", "--listener-shards", "1"]
        with gateway_process(work, env, base, args):
            yield base, env["ADMIN_PASSWORD"], pg, redis


@contextmanager
def isolated_environment(*, track_sql=False, plugin_host=None, codex_service=None):
    pg_password = secrets.token_hex(24)
    admin_password = password()
    with ExitStack() as stack:
        work = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="aether-console-")))
        pg, pg_addr = stack.enter_context(
            service(
                "postgres",
                5432,
                "-e",
                "POSTGRES_PASSWORD",
                "-e",
                "POSTGRES_DB=aether_test",
                env=dict(os.environ, POSTGRES_PASSWORD=pg_password),
                command=("-c", "shared_preload_libraries=pg_stat_statements") if track_sql else (),
            )
        )
        redis, redis_addr = stack.enter_context(service("redis", 6379))
        # A failed proxy is deterministic and prevents release checks from
        # contacting GitHub. The CONNECT handler never forwards requests.
        update_proxy, _ = stack.enter_context(local_provider_api())
        for _ in range(90):
            if (
                subprocess.run(
                    ["docker", "exec", pg, "pg_isready", "-h", "127.0.0.1", "-U", "postgres"],
                    stdout=subprocess.DEVNULL,
                    timeout=5,
                ).returncode
                == 0
                and docker("exec", redis, "redis-cli", "PING") == "PONG"
            ):
                break
            time.sleep(0.25)
        else:
            raise RuntimeError("Test services did not start")
        gateway_port = port()
        base = f"http://127.0.0.1:{gateway_port}"
        postgres_url = f"postgres://postgres:{pg_password}@{pg_addr}/aether_test"
        redis_url = f"redis://{redis_addr}/0"
        key = secrets.token_urlsafe(32) + "="
        env = {
            "PATH": os.environ["PATH"],
            "HOME": str(work),
            "TMPDIR": str(work),
            "DATABASE_URL": postgres_url,
            "AETHER_GATEWAY_DATA_POSTGRES_URL": postgres_url,
            "REDIS_URL": redis_url,
            "AETHER_GATEWAY_DATA_REDIS_URL": redis_url,
            "AETHER_RUNTIME_REDIS_URL": redis_url,
            "AETHER_PUBLIC_BASE_URL": base,
            "AETHER_UPDATE_PROXY_URL": update_proxy,
            # A test process must never manage the developer's installation.
            "AETHER_UPDATE_STRATEGY": "manual",
            # A cache miss must remain local, even if the source is rejected
            # by the production URL policy before an HTTP request is sent.
            "AETHER_GATEWAY_EXTERNAL_MODELS_URL": "http://127.0.0.1:1/api.json",
            "JWT_SECRET_KEY": secrets.token_hex(32),
            "ENCRYPTION_KEY": key,
            "AETHER_GATEWAY_DATA_ENCRYPTION_KEY": key,
            "ADMIN_EMAIL": "admin@example.test",
            "ADMIN_USERNAME": ADMIN,
            "ADMIN_PASSWORD": admin_password,
            "AETHER_GATEWAY_VIDEO_TASK_TRUTH_SOURCE_MODE": "rust-authoritative",
            "RUST_LOG": "warn",
        }
        for service_url in (plugin_host, codex_service[0] if codex_service else None):
            if service_url and not re.fullmatch(r"http://127\.0\.0\.1:\d+", service_url):
                raise ValueError("Test services must use loopback")
        if plugin_host:
            env.update(AETHER_PROVIDER_PLUGIN_HOST=plugin_host, AETHER_PROVIDER_PLUGIN_TOKEN="ae-integration-fixture")
        if codex_service:
            url, token = codex_service
            env.update(AETHER_VSCODEX_ENABLED="true", AETHER_VSCODEX_INTERNAL_URL=url,
                       AETHER_VSCODEX_INTERNAL_TOKEN=token)
        yield work.resolve(), env, base, pg, redis


@contextmanager
def gateway_process(work, env, base, args, *, startup=None):
    with (work / "gateway.log").open("ab") as log:
        gateway = subprocess.Popen(
            args, env=env, cwd=work,
            stdin=subprocess.PIPE if startup else subprocess.DEVNULL,
            stdout=log, stderr=log,
        )
        try:
            if startup:
                with gateway.stdin:
                    gateway.stdin.write(json.dumps(startup).encode())
            client = transport()
            for _ in range(200):
                if gateway.poll() is not None:
                    raise RuntimeError(f"Test gateway exited with status {gateway.returncode}")
                try:
                    with client.open(base + "/_gateway/health", timeout=2) as response:
                        if response.status == 200:
                            break
                except OSError:
                    time.sleep(0.25)
            else:
                raise RuntimeError("Test gateway not ready")
            yield gateway
        finally:
            if gateway.poll() is None:
                gateway.terminate()
                try:
                    gateway.wait(timeout=35)
                except subprocess.TimeoutExpired:
                    gateway.kill()
                    gateway.wait()


class ApiCoverage:
    """Track statuses by template. Only unambiguous 2xx responses count as hits."""

    def __init__(self):
        manifest = json.loads(subprocess.check_output(
            ["node", "frontend/scripts/check-api-compatibility.mjs", "--json"], cwd=ROOT,
        ))
        self.revision = manifest["revision"]
        self.previous = set(manifest["previous"])
        self.current = set(manifest["current"])
        self.gateway = set(manifest["gateway"])
        self.patterns = []
        for key, paths in manifest["routeVariants"].items():
            if "{param}" not in key:
                continue
            method = key.split(" ", 1)[0]
            alternatives = [r"[^/]+".join(map(re.escape, path.split("{param}"))) for path in paths]
            self.patterns.append((key, re.compile(method + " (?:" + "|".join(alternatives) + ")")))
        self.hits = set()
        self.libtest_hits = set()
        self.binary_hits = set()
        self.statuses = {}
        self.standard_errors = set()
        self.batches = set()
        self.error_shapes = {}
        self.pagination = {}

    BATCH_ROUTES = {
        "POST /api/admin/gemini-files/upload",
        "POST /api/admin/models/global/batch-delete",
        "POST /api/admin/provider-models/batch-delete",
        "POST /api/admin/models/global/{param}/assign-to-providers",
        "POST /api/admin/endpoints/keys/batch-delete",
        "POST /api/admin/endpoints/providers/{param}/refresh-quota",
        "POST /api/admin/providers/{param}/assign-global-models",
        "POST /api/admin/providers/{param}/import-from-upstream",
        "POST /api/admin/pool/{param}/keys/batch-action",
        "PATCH /api/admin/pool/{param}/keys/batch-update",
        "POST /api/admin/pool/{param}/keys/batch-import",
        "POST /api/admin/users/batch-action",
    }

    @staticmethod
    def check_batch(key, payload):
        # Only validate completed, itemized operations. A queued task has no
        # outcome yet, and a redeem-code batch is a resource of its own.
        batch = payload.get("batch") if isinstance(payload, dict) else None
        fields = ("succeeded", "failed", "skipped", "uncertain")
        if not isinstance(batch, dict) or not all(type(batch.get(k)) is int and batch[k] >= 0
                                                  for k in (*fields, "total")):
            raise AssertionError(f"{key}: missing batch fields")
        if sum(batch[k] for k in fields) != batch["total"]:
            raise AssertionError(f"{key}: inconsistent batch totals")
        for k in ("success", "imported", "success_count", "affected", "total_success"):
            if k in payload:
                value = payload[k]
                if batch["succeeded"] != (len(value) if isinstance(value, list) else value):
                    raise AssertionError(f"{key}: inconsistent success count")
        for k in ("errors", "failed_count", "fail_count", "total_errors"):
            if k in payload:
                value = payload[k]
                if batch["failed"] != (len(value) if isinstance(value, list) else value):
                    raise AssertionError(f"{key}: inconsistent failure count")
        if isinstance(payload.get("failed"), list) and len(payload["failed"]) != batch["failed"]:
            raise AssertionError(f"{key}: inconsistent failed item count")
        if key.endswith("/refresh-quota"):
            if (batch["failed"] != payload["failed"] or payload["total"] != len(payload["results"])
                    or batch["succeeded"] + batch["failed"] != payload["total"]):
                raise AssertionError(f"{key}: inconsistent quota batch")
        if key == "POST /api/admin/users/batch-action":
            if (batch["total"] != payload["total"] or batch["uncertain"] != len(payload.get("uncertain_user_ids", []))
                    or batch["skipped"] != len(payload.get("unprocessed_user_ids", []))):
                raise AssertionError(f"{key}: inconsistent interrupted batch")

    @staticmethod
    def error_shape(payload):
        # Only report fixed labels. Values and user-controlled field names
        # must not escape the temporary service, even on error responses.
        if not isinstance(payload, dict):
            return "non-object"
        if isinstance(payload.get("detail"), str):
            return "detail"
        if isinstance(payload.get("detail"), list):
            return "detail[]"
        error = payload.get("error")
        if isinstance(error, dict) and isinstance(error.get("message"), str):
            return "error.message"
        if isinstance(error, str):
            return "error"
        if isinstance(payload.get("message"), str):
            return "message"
        return "other"

    @staticmethod
    def check_pagination(key, payload):
        """Compare public pagination metadata with the legacy view of the same page."""
        if not isinstance(payload, dict):
            return None
        canonical = payload.get("pagination")
        legacy = None
        shape = None
        for prefix, value in (("", payload), ("data.", payload.get("data")), ("meta.", payload.get("meta"))):
            if not isinstance(value, dict):
                continue
            for a, b in (("page", "page_size"), ("limit", "offset"), ("limit", "skip"), ("page", "per_page")):
                if a in value and b in value:
                    legacy = value
                    shape = f"{prefix}{a}+{b}"
                    break
            if legacy is not None:
                break
        if shape is None and canonical is None:
            return None

        def check(condition, field):
            if not condition:
                raise AssertionError(f"{key}: invalid pagination.{field}")

        check(isinstance(canonical, dict), "object")
        limit, offset, total = (canonical.get(k) for k in ("limit", "offset", "total"))
        check(type(limit) is int and limit > 0, "limit")
        check(type(offset) is int and offset >= 0, "offset")
        check("total" in canonical and (total is None or type(total) is int and total >= 0), "total")
        check(type(canonical.get("has_more")) is bool, "has_more")
        if total is not None:
            check(canonical["has_more"] == (offset + limit < total), "has_more")
        if legacy is None:
            return "pagination"
        if a == "page":
            check(limit == legacy[b], "limit")
            check(offset == (legacy[a] - 1) * limit, "offset")
        else:
            check(limit == legacy[a] and offset == legacy[b], "offset")
        check(total == legacy.get("total"), "total")
        if "has_more" in legacy:
            check(canonical["has_more"] == legacy["has_more"], "has_more")
        if "total_is_estimated" in legacy:
            check(canonical.get("total_is_estimated", False) == legacy["total_is_estimated"], "total_is_estimated")
        return shape

    def record(self, method, path, status=200, payload=None, *, libtest=False):
        key = method + " " + path.partition("?")[0].rstrip("/")
        if key not in self.gateway:
            matches = [name for name, pattern in self.patterns if pattern.fullmatch(key)]
            if len(matches) != 1:
                return
            key = matches[0]
        self.statuses.setdefault(key, set()).add(status)
        if 200 <= status < 300:
            self.hits.add(key)
            (self.libtest_hits if libtest else self.binary_hits).add(key)
            if key in self.BATCH_ROUTES and status != 202:
                self.check_batch(key, payload)
                self.batches.add(key)
            if shape := self.check_pagination(key, payload):
                self.pagination.setdefault(key, set()).add(shape)
        elif status >= 400:
            error = payload.get("error") if isinstance(payload, dict) else None
            if (not isinstance(error, dict) or "detail" not in payload
                    or not all(isinstance(error.get(k), str) and error[k].strip() for k in ("type", "message"))):
                raise AssertionError(f"{key}: HTTP {status} missing error.type, error.message or detail")
            self.standard_errors.add(key)
            self.error_shapes.setdefault(key, set()).add(self.error_shape(payload))

    def report(self):
        # Output contains only paths from the static manifest. Never record
        # request parameters, credentials, response bodies or account IDs.
        print(json.dumps({
            "revision": self.revision,
            "baseline": len(self.previous),
            "current": len(self.current),
            "baseline_2xx": len(self.hits & self.previous),
            "current_2xx": len(self.hits & self.current),
            "gateway": len(self.gateway),
            "gateway_2xx": len(self.hits),
            "gateway_binary_2xx": len(self.binary_hits),
            "libtest_only_2xx": sorted(self.libtest_hits - self.binary_hits),
            "gateway_tested": len(self.statuses),
            "untested": sorted(self.gateway - self.statuses.keys()),
            "without_2xx": sorted(self.statuses.keys() - self.hits),
            "server_only": sorted(self.gateway - self.current),
            "observed": sorted(self.hits),
            "unobserved": sorted(self.gateway - self.hits),
            "statuses": {key: sorted(self.statuses[key]) for key in sorted(self.statuses)},
            "batches": sorted(self.batches),
            "standard_errors": sorted(self.standard_errors),
            "error_shapes": {key: sorted(self.error_shapes[key]) for key in sorted(self.error_shapes)},
            "pagination": {key: sorted(self.pagination[key]) for key in sorted(self.pagination)},
        }, indent=2))


class Client:
    """One independent browser device and its own in-memory cookie jar."""

    coverage = None

    def __init__(self, base, *, libtest=False):
        self.base = base
        self.libtest = libtest
        self.cookies = CookieJar()
        self.opener = transport(self.cookies)
        self.device = "check-" + str(uuid.uuid4())
        self.token = None

    def request(self, method, path, body=None, expect=200, *, content_type="application/json"):
        headers = {
            "Origin": self.base,
            "X-Client-Device-Id": self.device,
            "Content-Type": content_type,
        }
        if self.token and path not in ("/api/auth/login", "/api/auth/refresh"):
            headers["Authorization"] = "Bearer " + self.token
        data = body if body is None or isinstance(body, bytes) else json.dumps(body).encode()
        request = Request(self.base + path, method=method, data=data, headers=headers)
        try:
            response = self.opener.open(request, timeout=20)
        except HTTPError as exc:
            response = exc
        with response:
            raw = response.read()
            self.last_headers = response.headers
            self.last_body_bytes = len(raw)
            if response.status not in ((expect,) if isinstance(expect, int) else expect):
                raise AssertionError(
                    f"{method} {path.split('?')[0]} expected {expect}, got {response.status}"
                )
            if not raw:
                payload = None
            elif response.headers.get_content_type() == "video/mp4":
                payload = raw
            elif response.headers.get_content_type() == "text/plain":
                payload = raw.decode()
            else:
                payload = json.loads(raw)
            if self.coverage:
                self.coverage.record(method, path, response.status, payload, libtest=self.libtest)
            return payload

    def get(self, path, expect=200):
        return self.request("GET", path, expect=expect)

    def post(self, path, body=None, expect=200):
        return self.request("POST", path, body, expect)

    def login(self, username, secret):
        self.token = self.post(
            "/api/auth/login",
            {
                "email": username,
                "password": secret,
                "auth_type": "local",
            },
        )["access_token"]
        return self.get("/api/users/me?include_modules=true")

    def logout(self):
        self.post("/api/auth/logout", {})
        self.token = None


# Expected fields are chosen from the UI contracts, independently of the
# implementation under test. "[]" denotes an array at the response root.
PUBLIC_READS = {
    "auth/settings": "local_enabled",
    "auth/invite-code?code=not-a-real-code": "valid",
    "capabilities": "capabilities",
    "capabilities/user-configurable": "capabilities",
    "public/health/related?dimension=model&value=sample": "dimension related_models",
    "auth/registration-settings": "enable_registration",
    "modules/auth-status": "[]",
    "public/global-models": "models",
    "public/site-info": "site_name site_subtitle",
    "public/health/api-formats": "generated_at formats",
    "public/health/models": "generated_at models",
    "oauth/providers": "providers",
}

PERSONAL_READS = {
    "users/me": "id username role",
    "users/me/api-keys": "[]",
    "users/me/available-models": "models total",
    "users/me/client-config": "base_url",
    "users/me/endpoint-status": "[]",
    "users/me/model-capabilities": "model_capability_settings",
    "users/me/preferences": "language timezone theme",
    "users/me/providers": "[]",
    "users/me/routing-groups": "items total",
    "users/me/sessions": "[]",
    "users/me/tasks": "items page page_size has_more",
    "users/me/usage": "total_requests pagination",
    "users/me/usage/active": "requests",
    "users/me/usage/heatmap": "start_date end_date",
    "users/me/usage/interval-timeline": "points analysis_period_hours",
    "announcements": "items total",
    "announcements/active": "items total",
    "wallet/recharge": "items total balance",
    "users/me/referral": "invite_code summary",
    "wallet/balance": "wallet balance gift_balance",
    "wallet/flow": "items today_entry",
    "wallet/recharge/options": "items",
    "wallet/refunds": "items total",
    "wallet/refunds/eligible-providers": "payment_methods",
    "wallet/today-cost": "date timezone",
    "wallet/transactions": "items total",
    "user/oauth/bindable-providers": "providers",
    "user/oauth/links": "links",
    "me/management-tokens": "items total",
    "billing/entitlements": "items total",
    "billing/plans": "items total",
    "announcements/users/me": "items total unread_count",
    "announcements/users/me/unread-count": "unread_count",
    "announcements/users/me/required-unread?include_count=true": "items total unread_count",
    "dashboard/daily-stats": "daily_stats",
    "dashboard/recent-requests": "requests",
    "dashboard/stats": "scope period",
    "modules/user-status": "referral management_tokens",
    "monitoring/my-audit-logs": "items meta",
}


def admin_reads():
    now = datetime.now(timezone.utc)
    end = now.date()
    start = end - timedelta(days=7)
    period = f"from={start}T00:00:00Z&to={end}T00:00:00Z&timezone=UTC&granularity=day"
    epoch = int(now.timestamp())
    reads = {
        "users": "items total",
        "user-groups": "items",
        "api-keys": "api_keys total",
        "providers/summary": "items total",
        "endpoints/health/api-formats": "generated_at formats",
        "endpoints/health/models": "generated_at models",
        "endpoints/health/providers": "generated_at providers",
        "endpoints/health/summary": "endpoints keys",
        "endpoints/health/related?dimension=model&value=sample": "related_models related_providers",
        "endpoints/defaults/openai:chat/body-rules": "api_format body_rules",
        "pool/overview": "items",
        "pool/scheduling-presets": "[]",
        "provider-ops/architectures": "[]",
        "billing/provider-accounts": "observed_at items",
        "billing/provider-expenses": "items total providers totals",
        "models/external/config": "proxy_node_id",
        "system/cleanup/usage/preview": "mode targets counts",
        "providers/": "[]",
        "routing/groups": "items total",
        "routing/bindings": "items total",
        "models/catalog": "models",
        "models/global": "models total",
        "modules/status": "ldap oauth management_tokens",
        "system/configs": "[]",
        "system/stats": "users",
        "system/api-formats": "formats",
        "system/version": "version",
        "system/email/templates": "templates",
        "system/cleanup/runs": "items",
        "system/update-capability": "supported",
        "system/update-history": "entries",
        "system/update-status": "phase",
        "system/aws-regions": "regions",
        "oauth/providers": "[]",
        "oauth/supported-types": "[]",
        "ldap/config": "server_url",
        "management-tokens": "items total",
        "management-tokens/permissions/catalog": "items",
        "payments/callbacks": "items",
        "payments/orders": "items total",
        "payments/redeem-codes/batches": "items",
        "wallets": "items total",
        "wallets/ledger": "items total",
        "wallets/refund-requests": "items total",
        "billing/plans": "items total",
        "referral-rewards": "items",
        "referrals": "items",
        "referrals/overview": "stats",
        "monitoring/audit-logs": "items meta",
        "monitoring/suspicious-activities": "activities",
        "monitoring/resilience-status": "timestamp",
        "monitoring/resilience/circuit-history": "items",
        "monitoring/system-status": "timestamp",
        "announcements": "items total",
        "tasks": "items total definitions",
        "tasks/stats": "total by_status by_kind",
        "video-tasks": "items total",
        "video-tasks/stats": "total by_status",
        "overview/dashboard": "today",
        "overview/dashboard/summary": "stats_since",
        "overview/operations/live": "meta",
        "overview/operations/resources": "meta",
        f"overview/channels?date={end - timedelta(days=1)}&timezone=UTC": "date series",
        "usage/active": "requests",
        "usage/cache-affinity/hit-analysis": "total_requests request_cache_hit_rate",
        "usage/cache-affinity/ttl-analysis": "total_users_analyzed ttl_distribution users",
        "usage/cache-affinity/interval-timeline": "points analysis_period_hours",
        "usage/heatmap": "start_date",
        "usage/records": "records",
        "usage/stats": "total_requests",
        "usage/aggregation/stats?group_by=model": "[]",
        f"stats/comparison?current_start={start}&current_end={end}": "current",
        "stats/cost/forecast": "history",
        "stats/cost/savings": "cache_read_tokens",
        "stats/errors/distribution": "distribution",
        "stats/performance/percentiles": "[]",
        "stats/performance/providers": "summary",
        "stats/providers/quota-usage": "providers",
        "stats/time-series": "[]",
        "proxy-nodes": "items",
        f"proxy-nodes/metrics/fleet?from={epoch - 3600}&to={epoch}": "step",
        "security/ip/blacklist": "items",
        "security/ip/blacklist/stats": "available",
        "security/ip/whitelist": "whitelist",
        "gemini-files/capable-keys": "[]",
        "gemini-files/mappings": "items",
        "gemini-files/stats": "total_mappings",
    }
    for route in ("stats", "config", "affinities", "redis-keys", "model-mapping/stats"):
        reads["monitoring/cache/" + route] = "status data"
    for route in ("api-keys", "models", "user-groups", "users"):
        reads["stats/leaderboard/" + route] = "items"
    for route in (
        "dashboard/charts",
        "summary",
        "timeseries",
        "users",
        "consumption",
        "costs",
        "operations/performance",
        "breakdown",
    ):
        reads[f"overview/{route}?{period}"] = "meta"
    return reads


class ConsoleChecks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        stack = ExitStack()
        cls.addClassCleanup(stack.close)
        cls.base, secret, cls.pg, cls.redis = stack.enter_context(isolated_gateway())
        cls.admin = Client(cls.base)
        if cls.admin.login(ADMIN, secret)["role"] != "admin":
            raise RuntimeError("Unexpected bootstrap administrator role")
        cls.audit, _ = cls.create_account("auditor", "audit_admin")
        cls.user, cls.first = cls.create_account("personal")
        cls.other, cls.second = cls.create_account("another")

    @classmethod
    def create_account(cls, name, role="user"):
        login_password = password()
        account = cls.admin.post(
            "/api/admin/users",
            {
                "username": name,
                "password": login_password,
                "email": name + "@example.test",
                "role": role,
            },
            (200, 201),
        )
        client = Client(cls.base)
        me = client.login(name, login_password)
        if me["id"] != account["id"] or me["role"] != role:
            raise AssertionError("Login identity does not match the new account")
        return client, me

    def verify_reads(self, client, paths, prefix="/api/"):
        for path, fields in paths.items():
            with self.subTest(path=path):
                data = client.get(prefix + path)
                if fields == "[]":
                    self.assertIsInstance(data, list)
                else:
                    self.assertIsInstance(data, dict)
                    self.assertFalse(set(fields.split()) - data.keys(), "Response contract is incomplete")
                    if "items" in fields.split():
                        self.assertIsInstance(data["items"], list)

    def test_public_and_personal_pages(self):
        visitor = Client(self.base)
        self.verify_reads(visitor, PUBLIC_READS)
        visitor.get("/api/users/me", 401)
        visitor.get("/api/admin/users", 401)
        self.verify_reads(self.user, PERSONAL_READS)
        self.assertEqual(set(self.first["user_modules"]), {"referral", "management_tokens"})
        self.assertIs(self.first["vscodex_enabled"], False)
        self.assertNotIn("provider_plugins_configured", self.first)
        self.user.get("/api/users/me/vscodex/devices", 503)
        plain = self.user.get("/api/users/me")
        self.assertNotIn("user_modules", plain)
        self.assertNotIn("vscodex_enabled", plain)
        self.user.get("/api/admin/users", 401)
        self.user.get("/api/dashboard/provider-status", 403)
        self.admin.get("/api/dashboard/provider-status")

    def test_admin_and_audit_pages(self):
        # An absent optional host has a distinct response from a missing route.
        self.admin.get("/api/admin/provider-plugins", 503)
        self.admin.get("/api/admin/provider-plugins/catalog", 503)
        pages = admin_reads()
        for role, client in [("admin", self.admin), ("audit_admin", self.audit)]:
            with self.subTest(role=role):
                self.assertNotIn("provider_plugins_configured", client.get("/api/users/me"))
                snapshot = client.get("/api/users/me?include_modules=true")
                self.assertIs(snapshot["provider_plugins_configured"], False)
                self.verify_reads(client, pages, "/api/admin/")
                for _ in range(50):
                    total = client.get("/api/admin/overview/dashboard/total?timezone=UTC", (200, 202))
                    if total.get("status") != "pending":
                        break
                    time.sleep(0.1)
                self.assertIn("history_complete", total)
        metrics = self.admin.get("/_gateway/metrics")
        self.assertIsInstance(metrics, str)
        self.assertTrue(any(
            line.endswith('service_up{service="aether-gateway"} 1')
            for line in metrics.splitlines()
        ), "Gateway service_up metric is missing")
        architectures = self.admin.get("/api/admin/provider-ops/architectures")
        self.assertTrue(architectures)
        arch_id = architectures[0]["architecture_id"]
        self.assertEqual(self.admin.get("/api/admin/provider-ops/architectures/" + arch_id)["architecture_id"], arch_id)
        # No plugin host is configured for this disposable gateway.
        self.admin.get("/api/admin/provider-plugins", 503)

    def test_health_publication_and_paging(self):
        public = "/api/public/health/v2"
        settings = "/api/admin/endpoints/health/v2/publication"
        visitor = Client(self.base)
        original = self.admin.get(settings)
        self.assertFalse(original["enabled"])
        visitor.get(public + "/objects?include_summary=true", 404)
        publication = {
            "enabled": True,
            "objects": [
                {"public_id": "chat", "kind": "api_format", "value": "private-a", "display_name": "Chat"},
                {"public_id": "text", "kind": "api_format", "value": "private-b", "display_name": "Text"},
                {"public_id": "llm", "kind": "model", "value": "private-model", "display_name": "Model"},
            ],
        }
        self.audit.request("PUT", settings, publication, 403)
        self.assertEqual(original, self.admin.get(settings))
        self.addCleanup(self.admin.request, "PUT", settings, original)
        self.assertEqual(publication, self.admin.request("PUT", settings, publication))
        self.assertEqual(publication, self.admin.get(settings))
        summary = visitor.get(public + "/summary")["data"]
        self.assertEqual(summary["object_count"], 2)
        plain = visitor.get(public + "/objects?limit=1")["data"]
        self.assertNotIn("summary", plain)
        for offset, expected in enumerate([["chat"], ["text"], []]):
            page = visitor.get(public + f"/objects?include_summary=true&limit=1&offset={offset}")
            self.assertEqual(page["meta"]["scope"]["kind"], "published")
            data = page["data"]
            self.assertEqual(data["total"], 2)
            self.assertEqual(data["summary"], summary)
            self.assertEqual([item["id"] for item in data["items"]], expected)
            self.assertNotIn("private-", json.dumps(page))
            for item in data["items"]:
                self.assertNotIn("attempts", item)
                self.assertNotIn("source_value", item)
                detail = visitor.get(public + "/objects/" + item["id"])["data"]
                self.assertEqual(item, detail)
        self.assertEqual(visitor.get(public + "/objects?kind=model&include_summary=1")["data"]["total"], 1)
        visitor.get(public + "/objects?kind=provider&include_summary=true", 400)
        visitor.get(public + "/summary?include_summary=true", 400)
        visitor.get(public + "/objects/llm", 404)
        self.admin.request("PUT", settings, original)
        visitor.get(public + "/objects?include_summary=true", 404)
        visitor.get(public + "/objects/chat", 404)

    def test_authenticated_health_scopes(self):
        personal = "/api/users/me/health/v2"
        admin = "/api/admin/endpoints/health/v2"
        Client(self.base).get(personal + "/objects?include_summary=true", 401)
        self.user.get(personal + "/objects?kind=provider", 400)
        models = "/api/admin/models/global"
        model = self.admin.post(models, {"name": "health-test", "display_name": "Health test"}, (200, 201))
        self.addCleanup(self.admin.request, "DELETE", models + "/" + model["id"], expect=(200, 204))
        for client, path, scope in [
            (self.user, personal, "authenticated"),
            (self.admin, admin, "installation"),
            (self.audit, admin, "installation"),
        ]:
            with self.subTest(scope=scope):
                response = client.get(path + "/objects?kind=model&include_summary=true")
                self.assertEqual(response["meta"]["scope"]["kind"], scope)
                page = response["data"]
                self.assertEqual(page["summary"], client.get(path + "/summary?kind=model")["data"])
                self.assertEqual(page["summary"]["object_count"], page["total"])
                item = next(row for row in page["items"] if row["name"] == "Health test")
                detail = client.get(path + "/objects/" + item["id"] + "?kind=model")["data"]
                self.assertEqual(item, detail)
                self.assertEqual("attempts" in item, path == admin)
                self.assertEqual("source_value" in item, path == admin)

    def test_read_only_role_cannot_mutate(self):
        path = "/api/admin/users"
        before = self.admin.get(path)["total"]
        self.audit.post(path, {"username": "denied", "password": password()}, 403)
        self.audit.request("PUT", path + "/" + self.first["id"], {"is_active": False}, 403)
        self.audit.post("/api/announcements", {"title": "denied", "content": "test"}, 403)
        self.assertEqual(before, self.admin.get(path)["total"])
        self.assertTrue(self.user.get("/api/users/me")["is_active"])

    def test_profile_and_sessions(self):
        account = "sessiontest"
        first_password = password()
        self.admin.post("/api/admin/users", {"username": account, "password": first_password}, (200, 201))
        current, other = Client(self.base), Client(self.base)
        identity = current.login(account, first_password)
        other.login(account, first_password)
        # Access tokens issued in the same second can be identical. The
        # refresh cookie is the rotating credential.
        old_cookie = next(iter(current.cookies)).value
        current.token = current.post("/api/auth/refresh")["access_token"]
        self.assertTrue(current.token and next(iter(current.cookies)).value != old_cookie)
        self.assertEqual(current.get("/api/users/me")["id"], identity["id"])
        prefs = {"language": "en-US", "theme": "dark", "timezone": "UTC"}
        current.request("PUT", "/api/users/me/preferences", prefs)
        saved = other.get("/api/users/me/preferences")
        self.assertEqual(prefs, {key: saved[key] for key in prefs})
        sessions = "/api/users/me/sessions"
        devices = current.get(sessions)
        self.assertEqual(len(devices), 2)
        here = next(item["id"] for item in devices if item["is_current"])
        current.request("PATCH", sessions + "/" + here, {"device_label": "Console test"})
        self.assertIn("Console test", {item["device_label"] for item in current.get(sessions)})
        remote = next(item["id"] for item in devices if not item["is_current"])
        current.request("DELETE", sessions + "/" + remote)
        other.get("/api/users/me", 401)
        other.login(account, first_password)
        current.request("DELETE", sessions + "/others")
        other.get("/api/users/me", 401)
        current.request("PUT", "/api/users/me", {"username": "renamedprofile"})
        self.assertEqual(current.get("/api/users/me")["username"], "renamedprofile")
        current.get("/api/users/me")
        current.logout()
        current.post("/api/auth/refresh", expect=401)

    def test_password_change_invalidates_existing_sessions(self):
        account, old, new = "passwordcheck", password(), password()
        self.admin.post("/api/admin/users", {"username": account, "password": old}, (200, 201))
        current, other = Client(self.base), Client(self.base)
        identity = current.login(account, old)
        other.login(account, old)
        current.request("PATCH", "/api/users/me/password", {"old_password": old, "new_password": new})
        for client in (current, other):
            client.get("/api/users/me", 401)
            client.post("/api/auth/refresh", expect=401)
        self.assertEqual(current.login(account, new)["id"], identity["id"])

    def test_module_state_matches_user_snapshot(self):
        name = "management_tokens"
        status = "/api/admin/modules/status/" + name
        previous = self.admin.get(status)["enabled"]
        self.audit.request("PUT", status + "/enabled", {"enabled": not previous}, 403)
        self.assertEqual(self.admin.get(status)["enabled"], previous)
        try:
            for enabled in (not previous, previous):
                saved = self.admin.request("PUT", status + "/enabled", {"enabled": enabled})
                self.assertEqual(saved["enabled"], enabled)
                modules = self.user.get("/api/users/me?include_modules=true")["user_modules"]
                standalone = self.user.get("/api/modules/user-status")
                self.assertEqual(modules, standalone)
                self.assertEqual(modules[name]["enabled"], enabled)
                self.assertEqual(modules[name]["active"], modules[name]["available"] and enabled)
        finally:
            self.admin.request("PUT", status + "/enabled", {"enabled": previous})

    def test_module_order_persistence(self):
        path = "/api/admin/system/configs/module_management.extension_order"
        value = ["bark_push", "referral"]
        self.admin.get(path, 404)
        self.audit.request("PUT", path, {"value": value}, 403)
        self.admin.request("PUT", path, {"value": value, "description": "Test order"})
        self.assertEqual(self.admin.get(path)["value"], value)
        self.admin.request("DELETE", path)
        self.admin.get(path, 404)

    def test_local_registration_and_default_group(self):
        client = Client(self.base)
        config = "/api/admin/system/configs/enable_registration"
        settings = "/api/auth/registration-settings"
        original = client.get(settings)
        self.assertFalse(original["enable_registration"])
        self.assertFalse(original["email_configured"])
        self.admin.request("PUT", config, {"value": True})
        try:
            self.assertTrue(client.get(settings)["enable_registration"])
            identity = {"email": "signup@example.test", "username": "signup", "password": password()}
            created = client.post("/api/auth/register", identity)
            self.assertEqual(created["username"], identity["username"])
            logged_in = client.login(identity["username"], identity["password"])
            self.assertEqual(logged_in["id"], created["user_id"])
            self.assertEqual(logged_in["role"], "user")
            default = self.admin.get("/api/admin/user-groups")["default_group_id"]
            groups = self.admin.get("/api/admin/users/" + created["user_id"])["groups"]
            self.assertIn(default, {group["id"] for group in groups})
            client.logout()
        finally:
            self.admin.request("DELETE", config)
        self.assertFalse(client.get(settings)["enable_registration"])

    def test_manual_proxy_node_lifecycle(self):
        base = "/api/admin/proxy-nodes"
        body = {"name": "Offline node", "proxy_url": "http://node.example.test:8080", "region": "east"}
        self.audit.post(base + "/manual", body, 403)
        created = self.admin.post(base + "/manual", body)
        path = base + "/" + created["node_id"]
        self.assertTrue(created["node"]["is_manual"])
        self.assertEqual(self.audit.get(path)["node"]["name"], body["name"])
        self.audit.request("PATCH", path, {"region": "west"}, 403)
        self.admin.request("PATCH", path, {"region": "west"})
        self.assertEqual(self.admin.get(path)["node"]["region"], "west")
        self.assertIsInstance(self.audit.get(path + "/events?limit=5")["items"], list)
        now = int(time.time())
        metrics = self.audit.get(path + f"/metrics?from={now - 3600}&to={now}&step=1m")
        self.assertEqual(metrics["step"], "1m")
        self.assertIn("samples", metrics["summary"])
        self.assertEqual(self.admin.request("DELETE", path)["node_id"], created["node_id"])
        self.admin.get(path, 404)

    def test_disconnected_node_and_rollout_state(self):
        # A single row in the disposable DB, no tunnel or node process. No
        # software can be installed and no external network request is made.
        base = "/api/admin/proxy-nodes"
        node_id = str(uuid.uuid4())
        node = base + "/" + node_id
        self.seed_database(f"""
            INSERT INTO proxy_nodes (id, name, ip, port, status, is_manual, tunnel_mode, tunnel_connected, tunnel_generation)
            VALUES ('{node_id}', 'Local test node', '192.0.2.1', 8443, 'offline', false, true, false, 'local-test-generation');
        """)
        self.addCleanup(self.seed_database, f"DELETE FROM proxy_nodes WHERE id='{node_id}'")
        self.audit.post(base + "/test-url", {"proxy_url": ""}, 403)
        self.admin.post(base + "/test-url", {"proxy_url": ""}, 400)
        with local_provider_api() as (url, events):
            probe = self.admin.post(base + "/test-url", {"proxy_url": url})
            self.assertFalse(probe["success"])
            self.assertTrue(probe["error"])
            self.assertEqual([method for method, _ in events], ["CONNECT"])
        self.audit.request("PUT", node + "/config", {}, 403)
        self.admin.request("PUT", node + "/config", {"allowed_ports": [0]}, 400)
        config = self.admin.request("PUT", node + "/config", {"log_level": "info", "allowed_ports": [443, 8443]})
        self.assertEqual(config["remote_config"]["allowed_ports"], [443, 8443])
        self.assertEqual(config["node_id"], node_id)
        self.assertFalse(self.admin.post(node + "/test", {})["success"])
        rollout = base + "/upgrade"
        self.audit.post(rollout, {"version": "2.0.0"}, 403)
        self.admin.post(rollout, {"version": ""}, 400)
        self.assertFalse(self.admin.post(rollout + "/cancel", {})["cancelled"])
        self.assertEqual(self.admin.post(rollout + "/clear-conflicts", {})["cleared"], 0)
        self.assertEqual(self.admin.post(rollout + "/restore-skipped", {})["restored"], 0)
        for operation in ("skip", "retry"):
            path = node + "/upgrade/" + operation
            self.audit.post(path, {}, 403)
            status = self.admin.post(path, {})
            self.assertFalse(status["rollout_active"])
            self.assertEqual(status["node_id"], node_id)
        first = self.admin.post(rollout, {"version": "2.0.0"})
        self.assertEqual(first["node_ids"], [node_id])
        self.assertEqual(first["updated"], 1)
        repeated = self.admin.post(rollout, {"version": "2.0.0"})
        self.assertEqual(repeated["updated"], 0)
        self.assertEqual(repeated["node_ids"], [])

    def test_offline_identity_settings(self):
        # Validate without connecting to a real directory or starting a remote OAuth exchange.
        oauth = "/api/admin/oauth/providers/linuxdo"
        settings = {
            "display_name": "Offline", "client_id": "local", "client_secret": secrets.token_urlsafe(24),
            "redirect_uri": self.base + "/api/oauth/linuxdo/callback",
            "frontend_callback_url": self.base + "/auth/callback", "is_enabled": False,
        }
        self.audit.request("PUT", oauth, settings, 403)
        self.admin.request("PUT", oauth, settings)
        current = self.admin.get(oauth)
        self.assertTrue(current["has_secret"])
        self.assertFalse(current["is_enabled"])
        self.assertNotIn("client_secret", current)
        self.assertNotIn("linuxdo", [p["provider_type"] for p in Client(self.base).get("/api/oauth/providers")["providers"]])
        # A known provider with a malformed URL must be rejected before any network request.
        trial = {"client_id": "fixture", "redirect_uri": settings["redirect_uri"],
                 "authorization_url_override": "invalid"}
        self.audit.post(oauth + "/test", trial, 403)
        checked = self.admin.post(oauth + "/test", trial)
        self.assertFalse(checked["authorization_url_reachable"])
        self.assertFalse(checked["token_url_reachable"])
        self.assertTrue(checked["details"])

        module = "/api/admin/modules/status/oauth"
        previous = self.admin.get(module)["enabled"]
        self.addCleanup(self.admin.request, "PUT", module + "/enabled", {"enabled": previous})
        self.admin.request("PUT", oauth, dict(settings, is_enabled=True))
        self.admin.request("PUT", module + "/enabled", {"enabled": True})
        bind = "/api/user/oauth/linuxdo"
        # Inspect the local authorization link only. Never follow the provider redirect.
        Client(self.base).post(bind + "/bind-token", expect=401)
        link = self.user.post(bind + "/bind-token")
        self.assertEqual(set(link), {"authorize_url"})
        self.assertTrue(link["authorize_url"].startswith("https://"))
        self.assertIn("no-store", self.user.last_headers["Cache-Control"])
        self.assertNotIn(settings["client_secret"], link["authorize_url"])
        owner = str(uuid.UUID(self.first["id"]))
        self.seed_database(f"""
            INSERT INTO user_oauth_links (id,user_id,provider_type,provider_user_id,linked_at,last_login_at)
            VALUES ('{uuid.uuid4()}', '{owner}', 'linuxdo', 'local-user', NOW(), NOW());
        """)
        self.assertEqual(len(self.user.get("/api/user/oauth/links")["links"]), 1)
        self.user.request("DELETE", bind)
        self.assertEqual(self.user.get("/api/user/oauth/links")["links"], [])
        self.admin.request("DELETE", oauth)
        self.admin.get(oauth, 404)
        self.audit.post("/api/admin/ldap/test", {}, 403)
        missing = self.admin.post("/api/admin/ldap/test", {})
        self.assertFalse(missing["success"])
        self.assertIn("server_url", missing["message"])
        ldap = "/api/admin/ldap/config"
        data = {
            "server_url": "ldaps://directory.example.test", "bind_dn": "cn=reader,dc=example,dc=test",
            "base_dn": "dc=example,dc=test", "bind_password": secrets.token_urlsafe(24), "is_enabled": False,
        }
        self.audit.request("PUT", ldap, data, 403)
        self.admin.request("PUT", ldap, data)
        current = self.admin.get(ldap)
        self.assertFalse(current["is_enabled"])
        self.assertTrue(current["has_bind_password"])
        self.assertEqual(current["base_dn"], data["base_dn"])
        self.assertNotIn("bind_password", current)

    def test_offline_release_checks_and_backup_permissions(self):
        path = "/api/admin/system/"
        current = self.admin.get(path + "check-update?force=true")
        self.assertFalse(current["has_update"] or current["updatable"])
        self.assertTrue(current["error"])
        releases = self.admin.get(path + "releases")
        self.assertEqual(releases["current_version"], current["current_version"])
        self.assertEqual(releases["releases"], [])
        self.assertTrue(releases["error"])
        capability = self.admin.get(path + "update-capability")
        self.assertEqual(capability["update_strategy"], "manual")
        self.assertFalse(capability["supported"] or capability["rollback_available"])
        before = self.admin.get(path + "update-status")
        for action in ("prepare-update", "apply-update", "rollback"):
            self.audit.post(path + action, {}, 403)
            self.assertTrue(self.admin.post(path + action, {}, 428)["detail"])
        self.assertEqual(self.admin.get(path + "update-status"), before)
        self.audit.post(path + "backups/s3/run", {}, 403)
        self.admin.post(path + "backups/s3/run", {}, 400)

    def test_interactive_backup_round_trip(self):
        # Exercise the interactive, redacted export. Import only into the same
        # disposable database, without overwriting any existing record.
        pid = self.local_provider("Backup provider")
        name = "transfer-model"
        models = "/api/admin/models/global"
        gid = self.admin.post(models, {"name": name, "display_name": "Backup"}, (200, 201))["id"]
        self.addCleanup(self.admin.request, "DELETE", models + "/" + gid, expect=(200, 204))
        self.admin.post("/api/admin/providers/" + pid + "/models", {
            "global_model_id": gid, "provider_model_name": "offline-alias", "is_active": False,
        }, (200, 201))
        owner = str(uuid.UUID(self.first["id"]))
        auditor = str(uuid.UUID(self.audit.get("/api/users/me")["id"]))
        self.seed_database(f"""
            INSERT INTO stats_user_daily (id, user_id, date, total_requests)
            VALUES ('backup-user', '{owner}', DATE '2022-03-01', 2),
                   ('backup-auditor', '{auditor}', DATE '2022-03-01', 3);
        """)
        self.addCleanup(self.seed_database, "DELETE FROM stats_user_daily WHERE id IN ('backup-user', 'backup-auditor')")
        for section in ("config", "users", "data"):
            path = "/api/admin/system/" + section
            self.user.get(path + "/export", 401)
            exported = self.admin.get(path + "/export")
            self.assertIn("no-store", self.admin.last_headers["Cache-Control"])
            if section != "users":
                config = exported.get("config_data", exported)
                self.assertEqual(config["credential_state"], "not_exported")
                provider = next(row for row in config["providers"] if row["name"] == "Backup provider")
                self.assertEqual([model["global_model_name"] for model in provider["models"]], [name])
                self.assertFalse(provider["models"][0]["is_active"])
            if section != "config":
                data = exported.get("user_data", exported)
                self.assertTrue(all(row["role"] == "user" and "password_hash" not in row for row in data["users"]))
                self.assertIn(owner, {row["id"] for row in data["users"]})
                ids = {row["user_id"] for row in data["usage_aggregates"]["stats_user_daily"]}
                self.assertIn(owner, ids)
                self.assertNotIn(auditor, ids)
            body = {**exported, "merge_mode": "skip"}
            self.audit.post(path + "/import", body, 403)
            result = self.admin.post(path + "/import", body)
            if section != "users":
                stats = result.get("config", result)["stats"]
                self.assertFalse(stats["errors"])
                self.assertGreaterEqual(stats["providers"]["skipped"], 1)
            if section != "config":
                stats = result.get("users", result)["stats"]
                self.assertFalse(stats["errors"])
                self.assertGreaterEqual(stats["users"]["skipped"], 2)

    def test_concurrent_smtp_changes_do_not_mix_fields(self):
        # Block only the disposable database's SMTP rows. Both requests must
        # observe the same initial config before either writer can commit.
        path = "/api/admin/system/smtp"
        fields = {
            "smtp_host": "original.example.test", "smtp_port": 587,
            "smtp_user": None, "smtp_use_tls": True, "smtp_use_ssl": False,
            "smtp_from_email": "old@example.test", "smtp_from_name": "Original",
        }
        self.admin.request("PUT", path, fields)
        for key in [*fields, "smtp_password"]:
            self.addCleanup(self.admin.request, "DELETE", "/api/admin/system/configs/" + key)
        editor, _ = self.create_account("mailadmin", "admin")
        changes = [{**fields, "smtp_host": name + ".example.test", "smtp_from_name": name}
                   for name in ("first", "second")]
        db = ["exec", "-i", self.pg, "psql", "-qtAX", "-v", "ON_ERROR_STOP=1",
              "-U", "postgres", "-d", "aether_test"]
        with subprocess.Popen(["docker", *db], text=True, stdin=subprocess.PIPE,
                              stdout=subprocess.DEVNULL) as lock, ThreadPoolExecutor(max_workers=2) as pool:
            try:
                lock.stdin.write("BEGIN; SELECT 1 FROM system_configs WHERE key='smtp_host' FOR UPDATE;\n")
                lock.stdin.flush()
                for _ in range(40):
                    if docker(*db, data="SELECT count(*) FROM pg_stat_activity WHERE state='idle in transaction'"
                              " AND query LIKE '%smtp_host%FOR UPDATE%';") == "1":
                        break
                    time.sleep(0.05)
                else:
                    self.fail("SMTP test row was not locked")
                attempts = [pool.submit(account.request, "PUT", path, body, (200, 409))
                            for account, body in zip((self.admin, editor), changes)]
                for _ in range(40):
                    if docker(*db, data="SELECT count(*) FROM pg_stat_activity WHERE wait_event_type='Lock'"
                              " AND query LIKE '%system_configs%FOR UPDATE%';") == "2":
                        break
                    time.sleep(0.05)
                else:
                    self.fail("Both SMTP writers did not reach the lock")
            finally:
                lock.communicate("COMMIT;\n", timeout=5)
            results = [attempt.result() for attempt in attempts]
        winners = [i for i, result in enumerate(results) if result.get("email_configured")]
        self.assertEqual(len(winners), 1)
        self.assertIn("detail", results[1 - winners[0]])
        saved = {row["key"]: row["value"] for row in self.admin.get("/api/admin/system/configs")}
        self.assertEqual({key: saved[key] for key in fields}, changes[winners[0]])

    def test_smtp_atomic_save_and_credential_binding(self):
        path = "/api/admin/system/smtp"
        configs = "/api/admin/system/configs"
        fields = {
            "smtp_host": "relay.example.test", "smtp_port": 587, "smtp_user": "member",
            "smtp_use_tls": True, "smtp_use_ssl": False, "smtp_from_email": "owner@example.test",
            "smtp_from_name": "Example",
        }

        def snapshot():
            return {r["key"]: r for r in self.admin.get(configs) if r["key"].startswith("smtp_")}

        before = snapshot()
        self.user.request("PUT", path, fields, 401)
        self.audit.request("PUT", path, fields, 403)
        self.admin.request("PUT", path, {**fields, "unsupported": 1}, 400)
        self.admin.request("PUT", path, fields, 400)
        self.assertEqual(before, snapshot())
        secret = password()
        result = self.admin.request("PUT", path, {**fields, "smtp_password": secret})
        self.assertEqual(result, {"email_configured": True, "password_is_set": True})
        for key in [*fields, "smtp_password"]:
            self.addCleanup(self.admin.request, "DELETE", configs + "/" + key)
        saved = snapshot()
        self.assertIsNone(saved["smtp_password"]["value"])
        self.assertTrue(saved["smtp_password"]["is_set"])
        self.assertFalse(secret in json.dumps(saved))
        self.assertEqual({k: saved[k]["value"] for k in fields}, fields)
        fields["smtp_from_name"] = "Updated sender"
        self.assertEqual(self.admin.request("PUT", path, fields), result)
        updated = snapshot()
        self.assertEqual(updated["smtp_from_name"]["value"], fields["smtp_from_name"])
        for patch in [
            {"smtp_host": "changed.example.test"}, {"smtp_user": "other"}, {"smtp_port": 465},
            {"smtp_use_tls": False, "smtp_use_ssl": True}, {"smtp_port": 0},
            {"smtp_password": "********"}, {"clear_password": True},
            {"smtp_from_email": "bad address"}, {"smtp_use_ssl": True},
        ]:
            self.admin.request("PUT", path, {**fields, "smtp_from_name": "Must not persist", **patch}, 400)
        self.assertEqual(updated, snapshot())
        self.assertEqual(self.admin.request("PUT", path, {
            **fields, "smtp_host": "changed.example.test", "smtp_password": password(),
        }), result)
        cleared = self.admin.request("PUT", path, {
            **fields, "smtp_user": None, "clear_password": True,
        })
        self.assertEqual(cleared, {"email_configured": True, "password_is_set": False})
        self.assertFalse(snapshot()["smtp_password"]["is_set"])

    @contextmanager
    def local_mailbox(self):
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.settimeout(5)
            listener.listen(1)
            settings = {
                "smtp_host": "127.0.0.1", "smtp_port": listener.getsockname()[1],
                "smtp_use_tls": False, "smtp_use_ssl": False, "smtp_from_email": "owner@example.test",
                "smtp_user": None, "smtp_from_name": "Local sender",
            }
            self.assertFalse(self.admin.request("PUT", "/api/admin/system/smtp", settings)["password_is_set"])
            for name in [*settings, "smtp_password"]:
                self.addCleanup(self.admin.request, "DELETE", "/api/admin/system/configs/" + name)
            yield listener

    def test_notification_test_validates_channel_before_delivery(self):
        path = "/api/admin/system/important-notification/test"
        with self.local_mailbox() as listener:
            for key, value in [("email_recipients", "registration@example.test"), ("default_channel", "email")]:
                config = "/api/admin/system/configs/module.important_notification." + key
                self.admin.request("PUT", config, {"value": value})
                self.addCleanup(self.admin.request, "DELETE", config)
            self.audit.post(path, {"channel": "email"}, 403)
            for body in [{"channel": "unknown"}, {"channeel": "bark"}, {"channel": 123}, []]:
                response = self.admin.post(path, body, 400)
                self.assertEqual(response["error"]["type"], "invalid_request")
            self.assertFalse(select.select([listener], [], [], 0)[0])
            with ThreadPoolExecutor(max_workers=1) as pool:
                for body in [{"channel": "email"}, {}]:
                    received = pool.submit(receive_test_email, listener)
                    result = self.admin.post(path, body)
                    self.assertTrue(result["success"])
                    self.assertEqual([(r["channel"], r["success"]) for r in result["channels"]], [("email", True)])
                    message = received.result(timeout=6)
                    self.assertIn("通知服务测试", str(message["Subject"]))
                    self.assertIn("测试", message.get_body(preferencelist=("plain",)).get_content())
                self.assertFalse(select.select([listener], [], [], 0)[0])

    def test_email_verification_with_local_mailbox(self):
        client = Client(self.base)
        email = "registration@example.test"
        auth = "/api/auth/"
        config = "/api/admin/system/configs/"
        self.assertFalse(client.get(auth + "registration-settings")["email_configured"])
        with self.local_mailbox() as listener:
            for name in ["enable_registration", "require_email_verification"]:
                self.admin.request("PUT", config + name, {"value": True})
                if name == "require_email_verification":
                    self.addCleanup(self.admin.request, "PUT", config + name, {"value": False})
                else:
                    self.addCleanup(self.admin.request, "DELETE", config + name)
            self.assertTrue(client.get(auth + "registration-settings")["email_configured"])
            with ThreadPoolExecutor(max_workers=1) as pool:
                probe = pool.submit(receive_smtp_probe, listener)
                self.assertTrue(self.admin.post("/api/admin/system/smtp/test", {})["success"])
                probe.result(timeout=6)
                received = pool.submit(receive_test_email, listener)
                reply = client.post(auth + "send-verification-code", {"email": email})
                self.assertTrue(reply["success"])
                self.assertIn("no-store", client.last_headers.get("Cache-Control", ""))
                message = received.result(timeout=6)
        plain = message.get_body(preferencelist=("plain",)).get_content()
        code = re.search(r"(?<!\d)\d{6}(?!\d)", plain)
        self.assertIsNotNone(code)
        self.assertTrue(code.group() in message.get_body(preferencelist=("html",)).get_content())
        proof = {"email": email, "verification_token": reply["verification_token"]}
        before = client.post(auth + "verification-status", proof)
        self.assertTrue(before["has_pending_code"])
        self.assertFalse(before["is_verified"])
        self.assertTrue(client.post(auth + "verify-email", {**proof, "code": code.group()})["success"])
        after = client.post(auth + "verification-status", proof)
        self.assertTrue(after["is_verified"])
        self.assertFalse(after["has_pending_code"])
        secret = password()
        created = client.post(auth + "register", {
            "email": email, "username": "mailtest", "password": secret,
            "email_verification_token": reply["verification_token"],
        })
        self.assertEqual(client.login("mailtest", secret)["id"], created["user_id"])
        client.logout()

    def test_email_template_preview_save_and_reset(self):
        # Rendering and persistence only. This gateway has no email transport.
        path = "/api/admin/system/email/templates/verification"
        default = self.admin.get(path)
        self.assertFalse(default["is_custom"])
        update = {"subject": "Example " + default["subject"], "html": "<p>Fixture</p>" + default["html"]}
        preview = self.admin.post(path + "/preview", {"html": update["html"]})
        self.assertIn("<p>Fixture</p>", preview["html"])
        self.assertFalse(self.admin.get(path)["is_custom"])
        self.audit.request("PUT", path, update, 403)
        self.admin.request("PUT", path, update)
        custom = self.admin.get(path)
        self.assertTrue(custom["is_custom"])
        self.assertEqual(custom["subject"], update["subject"])
        self.assertIn("<p>Fixture</p>", custom["html"])
        self.admin.post(path + "/reset")
        restored = self.admin.get(path)
        for field in ["subject", "html", "is_custom"]:
            self.assertEqual(restored[field], default[field])

    def test_management_token_pages(self):
        flag = "/api/admin/modules/status/management_tokens"
        old = self.admin.get(flag)["enabled"]
        self.addCleanup(self.admin.request, "PUT", flag + "/enabled", {"enabled": old})
        self.admin.request("PUT", flag + "/enabled", {"enabled": True})
        self.user.post("/api/me/management-tokens", {"name": "Denied"}, 403)
        self.audit.post("/api/admin/management-tokens", {"name": "Denied"}, 403)
        for path in ["/api/me/management-tokens", "/api/admin/management-tokens"]:
            with self.subTest(path=path):
                created = self.admin.post(path, {"name": "Test only"}, (200, 201))
                item = path + "/" + created["data"]["id"]
                self.assertTrue(created.get("token"))
                self.assertNotIn("token", self.admin.get(item))
                self.admin.request("PUT", item, {"description": "Updated"})
                self.assertEqual(self.admin.get(item)["description"], "Updated")
                for active in [False, True]:
                    self.admin.request("PATCH", item + "/status")
                    self.assertIs(self.admin.get(item)["is_active"], active)
                changed = self.admin.post(item + "/regenerate")
                self.assertTrue(changed.get("token") and changed["token"] != created["token"])
                self.admin.request("DELETE", item, expect=(200, 204))
                self.admin.get(item, 404)

    def test_standalone_key_limits_and_user_key_lock(self):
        path = "/api/admin/api-keys"
        data = {"name": "Standalone", "initial_balance_usd": 4, "rate_limit": 7}
        self.audit.post(path, data, 403)
        key = self.admin.post(path, data, (200, 201))
        item = path + "/" + key["id"]
        detail = self.admin.get(item + "?include_key=false")
        self.assertNotIn("key", detail)
        self.assertTrue(detail["is_standalone"])
        self.assertEqual(detail["rate_limit"], 7)
        self.admin.request("PUT", item, {"name": "Limited", "rate_limit": 14, "concurrent_limit": 2})
        for active in (False, True):
            changed = self.admin.request("PATCH", item)
            self.assertIs(changed["is_active"], active)
            current = self.admin.get(item)
            self.assertIs(current["is_active"], active)
            self.assertEqual((current["name"], current["rate_limit"], current["concurrent_limit"]), ("Limited", 14, 2))
        self.admin.request("DELETE", item, expect=(200, 204))
        self.admin.get(item, 404)
        personal = "/api/admin/users/" + self.first["id"] + "/api-keys"
        owned = self.admin.post(personal, {"name": "Lock test"}, (200, 201))
        item = personal + "/" + owned["id"]
        for locked in (True, False):
            self.audit.request("PATCH", item + "/lock", expect=403)
            change = self.admin.request("PATCH", item + "/lock")
            self.assertIs(change["is_locked"], locked)
            saved = self.user.get("/api/users/me/api-keys/" + owned["id"])
            self.assertIs(saved["is_locked"], locked)
        self.admin.request("DELETE", item, expect=(200, 204))

    def test_offline_install_instructions(self):
        # Check the response contract only. Never execute the generated instructions.
        options = {"target_cli": "codex_cli", "target_system": "macos"}
        for client, path in (
            (self.user, "/api/users/me/api-keys"),
            (self.admin, "/api/admin/api-keys"),
        ):
            body = {"name": "Install fixture"}
            if client is self.admin:
                body["initial_balance_usd"] = 1
            created = client.post(path, body, (200, 201))
            item = path + "/" + created["id"]
            self.addCleanup(client.request, "DELETE", item, expect=(200, 204))
            endpoint = item + "/install-sessions"
            if client is self.admin:
                self.audit.post(endpoint, options, 403)
            else:
                self.other.post(endpoint, options, 404)
            session = client.post(endpoint, options)
            for field, value in options.items():
                self.assertEqual(session[field], value)
            self.assertGreater(session["expires_in_seconds"], 0)
            self.assertTrue(session["install_code"])
            self.assertFalse(created["key"] in json.dumps(session))
            client.request("PATCH", item, None if client is self.admin else {"is_active": False})
            client.post(endpoint, options, 400)
        endpoint = "/api/admin/proxy-nodes/install-sessions"
        payload = {"node_name": "Offline node"}
        self.audit.post(endpoint, payload, 403)
        session = self.admin.post(endpoint, payload)
        self.assertEqual(session["node_name"], payload["node_name"])
        self.assertGreater(session["expires_in_seconds"], 0)
        self.assertTrue(session["unix_command"] and session["powershell_command"])

    def test_key_lifecycle_and_ownership(self):
        path = "/api/users/me/api-keys"
        key = self.user.post(path, {"name": "verification"}, (200, 201))
        detail = path + "/" + key["id"]
        self.assertTrue(key.get("key"))
        self.assertNotIn("key", self.user.get(detail))
        self.assertTrue(all("key" not in item for item in self.user.get(path)))
        self.other.get(detail, 404)
        self.assertNotIn(key["id"], {item["id"] for item in self.other.get(path)})
        # Request-only capabilities are not persistent user overrides.
        for url, field, invalid in [
            ("/api/users/me/model-capabilities", "model_capability_settings", {"sample": {"cache_1h": True}}),
            (detail + "/capabilities", "force_capabilities", {"cache_1h": True}),
        ]:
            self.user.request("PUT", url, {field: invalid}, 400)
            self.assertEqual(self.user.request("PUT", url, {field: {}})[field], {})
        self.user.request("PUT", detail + "/providers", {"allowed_providers": []})
        self.user.request("PATCH", detail, {"is_active": False})
        self.user.request("PUT", detail, {"name": "renamed"})
        updated = self.user.get(detail)
        self.assertEqual(updated["name"], "renamed")
        self.assertFalse(updated["is_active"])
        self.user.request("DELETE", detail, expect=(200, 204))
        self.user.get(detail, 404)

    def test_referral_registration_reward_and_ledger(self):
        inviter, identity = self.create_account("inviter")
        settings = "/api/admin/system/referral-settings"
        registration = "/api/admin/system/configs/enable_registration"
        data = {
            "referral_enabled": True,
            "referral_reward_mode": "headcount",
            "referral_headcount_trigger": "registration",
            "referral_headcount_amount_usd": 3,
        }
        self.audit.request("PUT", settings, data, 403)
        self.admin.request("PUT", settings, {**data, "referral_headcount_trigger": "email_verified"}, 400)
        self.admin.request("PUT", settings, data)
        self.addCleanup(self.admin.request, "PUT", settings, {"referral_enabled": False})
        self.admin.request("PUT", registration, {"value": True})
        self.addCleanup(self.admin.request, "DELETE", registration)
        rules = self.admin.get("/api/admin/referrals/overview")["rules"]
        self.assertEqual((rules["enabled"], rules["headcount_amount_usd"]), (True, 3))
        section = "/api/users/me/referral"
        invite_code = inviter.get(section)["invite_code"]
        wallet = "/api/wallet/balance"
        before = inviter.get(wallet)["balance"]
        invited = Client(self.base).post("/api/auth/register", {
            "email": "invited@example.test", "username": "invited",
            "password": password(), "invite_code": invite_code,
        })
        rewards = "/api/admin/referral-rewards"
        rows = self.admin.get(rewards)["items"]
        reward = next(row for row in rows if row["inviter_user_id"] == identity["id"])
        detail = self.admin.get(rewards + "/" + reward["id"])
        self.assertEqual(detail["relationship"]["invitee_user_id"], invited["user_id"])
        self.assertEqual((reward["trigger_point"], reward["status"], reward["amount_usd"]),
                         ("registration", "applied", 3))
        self.assertEqual(len(detail["ledger_entries"]), 1)
        self.assertEqual(inviter.get(wallet)["balance"], before + 3)
        self.assertEqual(inviter.get(section)["summary"]["paid_reward_usd"], 3)

    def test_referral_reward_notes_and_retries(self):
        inviter, identity = self.create_account("rewardowner")
        owner = str(uuid.UUID(identity["id"]))
        member = str(uuid.UUID(self.second["id"]))
        balance = "/api/wallet/balance"
        initial = inviter.get(balance)
        admin_id = self.admin.get("/api/users/me")["id"]
        rewards = "/api/admin/referral-rewards/"
        self.seed_database(f"""
            INSERT INTO user_referrals
              (id, inviter_user_id, invitee_user_id, invite_code_snapshot)
            VALUES ('reward-example', '{owner}', '{member}', 'fixture-only');
            INSERT INTO referral_rewards
              (id, referral_id, inviter_user_id, invitee_user_id, reward_type, trigger_point,
               idempotency_key, amount_usd, status)
            VALUES
              ('example-void', 'reward-example', '{owner}', '{member}', 'headcount', 'registration',
               'example-void', 2, 'failed'),
              ('example-retry', 'reward-example', '{owner}', '{member}', 'headcount', 'registration',
               'example-retry', 5, 'failed');
        """)
        for action, outcome, amount in (("void", "voided", 0), ("retry", "applied", 5)):
            detail = rewards + "example-" + action
            url = detail + "/" + action
            note = "Test " + action
            self.audit.post(url, {"note": note}, 403)
            self.admin.post(url, {"note": 123}, 400)
            updated = self.admin.post(url, {"note": "  " + note + "  "})["reward"]
            self.assertEqual(updated["status"], outcome)
            self.assertEqual(updated["admin_note"], note)
            self.assertEqual(updated["admin_operator_id"], admin_id)
            self.admin.post(url, {"note": "duplicate"}, 400)
            saved = self.admin.get(detail)
            self.assertEqual(saved["reward"]["admin_note"], note)
            self.assertEqual(len(saved["ledger_entries"]), int(amount > 0))
            current = inviter.get(balance)
            self.assertEqual(current["balance"], initial["balance"] + amount)
            self.assertEqual(current["gift_balance"], initial["gift_balance"] + amount)
            self.assertEqual(current["recharge_balance"], initial["recharge_balance"])
            self.assertEqual(current["refundable_balance"], initial["refundable_balance"])

    def test_announcement_lifecycle(self):
        notices = "/api/announcements"
        status = notices + "/users/me/required-unread"
        created = []
        for title, required in [("Release note", False), ("Please confirm", True)]:
            item = self.admin.post(
                notices,
                {
                    "title": title,
                    "content": "Test content",
                    "type": "info",
                    "requires_ack": required,
                },
                (200, 201),
            )
            created.append(item["id"])
        self.admin.request("PUT", notices + "/" + created[0], {"title": "Updated"})
        self.assertEqual(self.user.get(notices + "/" + created[0])["title"], "Updated")
        combined = self.user.get(status + "?include_count=true")
        self.assertEqual([row["id"] for row in combined["items"]], created[1:])
        self.assertEqual(combined["unread_count"], 2)
        self.assertNotIn("unread_count", self.user.get(status))
        self.user.request("PATCH", notices + "/" + created[1] + "/read-status")
        before = self.user.get(status + "?include_count=true")
        self.assertEqual((before["items"], before["unread_count"]), ([], 1))
        for _ in range(2):
            self.user.post(notices + "/read-all")
        count = notices + "/users/me/unread-count"
        self.assertEqual(self.user.get(count)["unread_count"], 0)
        self.assertEqual(self.other.get(count)["unread_count"], 2)
        for item in created:
            self.admin.request("DELETE", notices + "/" + item, expect=(200, 204))
        self.assertEqual(self.other.get(count)["unread_count"], 0)

    def test_local_checkout_reuses_pending_orders_without_credit(self):
        # Epay builds the checkout link locally. Never follow it, submit payment
        # instructions or deliver any callback. The entire gateway is disposable.
        customer, _ = self.create_account("checkout")
        path = "/api/admin/payments/gateways/epay"
        data = {
            "enabled": True,
            "endpoint_url": "https://merchant.example.test",
            "callback_base_url": "https://gateway.example.test",
            "merchant_id": "console-fixture",
            "merchant_key": secrets.token_hex(16),
            "usd_exchange_rate": 7.2,
            "min_recharge_usd": 2,
        }
        self.audit.request("PUT", path, data, 403)
        self.admin.request("PUT", path, data)
        self.addCleanup(self.admin.request, "PUT", path, {**data, "enabled": False})
        saved = self.admin.get(path)
        self.assertNotIn("merchant_key", saved)
        self.assertTrue(saved["has_secret"])
        self.assertTrue(self.admin.post(path + "/test", {})["ok"])

        recharge = "/api/wallet/recharge"
        before = customer.get("/api/wallet/balance")["balance"]
        method = {"payment_method": "epay", "payment_provider": "epay", "payment_channel": "alipay"}
        options = customer.get(recharge + "/options")["items"]
        self.assertTrue(any(method.items() <= option.items() for option in options))
        payment = {**method, "amount_usd": 3, "idempotency_key": uuid.uuid4().hex}
        charge = customer.post(recharge, payment, (200, 201))
        retry = customer.post(recharge, payment, (200, 201))
        self.assertTrue(retry["reused_idempotent_order"])
        self.assertEqual(charge["order"]["id"], retry["order"]["id"])
        self.assertAlmostEqual(charge["order"]["pay_amount"], 21.6)
        self.assertEqual(charge["order"]["status"], "pending")
        self.assertTrue(charge["payment_instructions"]["payment_url"].startswith("https://merchant.example.test/"))

        plans = "/api/admin/billing/plans"
        data = {
            "title": "Checkout plan", "price_amount": 2, "price_currency": "CNY",
            "duration_unit": "month", "duration_value": 1, "enabled": True,
            "max_active_per_user": 1, "purchase_limit_scope": "active_period",
            "entitlements": [{"type": "daily_quota", "daily_quota_usd": 3}],
        }
        plan = self.admin.post(plans, data, (200, 201))
        self.addCleanup(self.admin.request, "PATCH", plans + "/" + plan["id"] + "/status", {"enabled": False})
        checkout = "/api/billing/plans/" + plan["id"] + "/checkout"
        first = customer.post(checkout, method, (200, 201))
        second = customer.post(checkout, method, (200, 201))
        self.assertTrue(second["reused_pending_order"])
        self.assertEqual(second["order"]["id"], first["order"]["id"])
        self.assertEqual(first["order"]["order_kind"], "plan_purchase")
        self.assertEqual(first["order"]["status"], "pending")
        self.assertEqual(customer.get("/api/billing/entitlements")["total"], 0)
        self.assertEqual(customer.get("/api/wallet/balance")["balance"], before)
        page = customer.get(recharge + "?track_ids=" + first["order"]["id"])
        self.assertEqual([row["id"] for row in page["items"]], [charge["order"]["id"]])
        self.assertEqual(page["tracked_statuses"], {})

    def test_billing_plan_visibility(self):
        path = "/api/admin/billing/plans"
        data = {
            "title": "Local test plan",
            "price_amount": 2,
            "price_currency": "CNY",
            "duration_unit": "month",
            "duration_value": 1,
            "enabled": False,
            "sort_order": 1,
            "max_active_per_user": 1,
            "purchase_limit_scope": "active_period",
            "entitlements": [{"type": "daily_quota", "daily_quota_usd": 3}],
        }
        self.admin.post(path, {**data, "entitlements": [{"type": "wallet_credit", "amount_usd": 3}]}, 400)
        plan = self.admin.post(path, data, (200, 201))
        item = path + "/" + plan["id"]
        self.admin.request("PUT", item, {**data, "title": "Renamed"})
        for enabled in [False, True, False]:
            self.admin.request("PATCH", item + "/status", {"enabled": enabled})
            visible = {row["id"]: row["title"] for row in self.user.get("/api/billing/plans")["items"]}
            self.assertEqual(visible.get(plan["id"]), "Renamed" if enabled else None)
        self.admin.request("DELETE", item, expect=(200, 204))
        self.assertNotIn(plan["id"], {row["id"] for row in self.admin.get(path)["items"]})

        customer, identity = self.create_account("testgrant")
        available = self.admin.post(path, {**data, "enabled": True}, (200, 201))
        billing = "/api/admin/users/" + identity["id"] + "/billing"
        grant = {"plan_id": available["id"], "reason": "Temporary grant"}
        self.audit.post(billing + "/grant-plan", grant, 403)
        result = self.admin.post(billing + "/grant-plan", grant)
        self.assertTrue(result["credited"])
        entitlement = result["items"][0]
        self.assertEqual(entitlement["plan_id"], available["id"])
        active = "/api/billing/entitlements"
        self.assertEqual(customer.get(active)["items"][0]["id"], entitlement["id"])
        self.assertEqual(self.other.get(active)["total"], 0)
        self.admin.request("DELETE", billing + "/entitlements/" + entitlement["id"])
        self.assertEqual(customer.get(active)["total"], 0)
        self.assertEqual(self.admin.get(billing + "/entitlements")["total"], 0)
        # A plan with order history must be disabled instead of deleted.
        item = path + "/" + available["id"]
        self.admin.request("DELETE", item, expect=409)
        self.admin.request("PATCH", item + "/status", {"enabled": False})

    def test_redeem_and_trace_local_order(self):
        # No payment provider participates. All amounts and codes are disposable.
        customer, _ = self.create_account("testredeem")
        payments = "/api/admin/payments"
        codes = payments + "/redeem-codes"
        batches = codes + "/batches"
        data = {"name": "Temporary codes", "amount_usd": 3.5, "total_count": 3}
        created = self.admin.post(batches, data, (200, 201))
        batch = batches + "/" + created["batch"]["id"]
        first, second, _ = created["codes"]
        self.assertEqual(self.admin.get(batch + "/codes")["total"], 3)
        before = customer.get("/api/wallet/balance")["balance"]
        result = customer.post("/api/wallet/redeem", {"code": first["code"]})
        self.assertEqual(result["amount_usd"], data["amount_usd"])
        order_id = result["order"]["id"]
        for reader, path in [(customer, "/api/wallet/recharge/"), (self.audit, payments + "/orders/")]:
            self.assertEqual(reader.get(path + order_id)["order"]["id"], order_id)
        self.assertAlmostEqual(customer.get("/api/wallet/balance")["balance"], before + 3.5)
        history = "/api/wallet/recharge"
        plain = customer.get(history)
        self.assertNotIn("tracked_statuses", plain)
        self.assertEqual(plain["items"][0]["id"], order_id)
        tracked = history + "?track_ids=" + order_id
        visible = customer.get(tracked)
        self.assertEqual(visible["tracked_statuses"], {})
        self.assertEqual(visible["items"], plain["items"])
        outside = customer.get(tracked + "%2Cunknown&limit=1&offset=1")
        self.assertEqual(outside["items"], [])
        self.assertEqual(outside["total"], plain["total"])
        self.assertEqual(outside["tracked_statuses"], {order_id: "credited"})
        self.assertEqual(self.other.get(tracked)["tracked_statuses"], {})
        customer.get(tracked + "&track_ids=duplicate", 400)
        customer.get(history + "?track_ids=" + ",".join(str(i) for i in range(33)), 400)
        self.assertEqual(self.admin.get(batch)["batch"]["redeemed_count"], 1)
        disabled = self.admin.post(codes + "/codes/" + second["id"] + "/disable", {})
        self.assertEqual(disabled["code"]["status"], "disabled")
        self.assertEqual(self.admin.post(batch + "/disable", {})["batch"]["status"], "disabled")
        self.admin.post(batch + "/delete", {}, 400)
        empty = self.admin.post(batches, {**data, "name": "Unused"}, (200, 201))["batch"]
        unused = batches + "/" + empty["id"]
        self.admin.post(unused + "/disable", {})
        self.assertEqual(self.admin.post(unused + "/delete", {})["batch"]["id"], empty["id"])

    def test_wallet_adjustment_and_ledger(self):
        path = "/api/wallet/balance"
        before = self.user.get(path)
        second = self.other.get(path)
        gift = 5.25
        admin_path = "/api/admin/wallets/" + before["wallet"]["id"] + "/adjust"
        payload = {"amount_usd": gift, "balance_type": "gift", "description": "Temporary ledger check"}
        self.audit.post(admin_path, payload, 403)
        tx = self.admin.post(admin_path, payload)["transaction"]
        updated = self.user.get(path)
        self.assertAlmostEqual(updated["gift_balance"], before["gift_balance"] + gift)
        self.assertAlmostEqual(updated["balance"], before["balance"] + gift)
        self.assertEqual(self.other.get(path)["balance"], second["balance"])
        ledger = self.user.get("/api/wallet/transactions")["items"]
        entry = next(row for row in ledger if row["id"] == tx["id"])
        self.assertAlmostEqual(entry["amount"], gift)
        self.assertAlmostEqual(entry["balance_after"], updated["balance"])
        wallet = "/api/admin/wallets/" + before["wallet"]["id"]
        self.assertEqual(self.admin.get(wallet)["user_id"], self.first["id"])
        rows = self.admin.get(wallet + "/transactions")["items"]
        self.assertIn(tx["id"], {row["id"] for row in rows})
        detail = self.admin.get(wallet + "/transactions/" + tx["id"])["transaction"]
        self.assertEqual(detail["id"], tx["id"])
        self.assertAlmostEqual(detail["amount"], gift)
        self.assertEqual(self.audit.get(wallet + "/refunds")["total"], 0)

    def test_local_order_expiry_failure_and_idempotent_credit(self):
        # Simulate the orders locally. No external payment requests are made.
        customer, identity = self.create_account("orderstates")
        before = customer.get("/api/wallet/balance")
        wallet = str(uuid.UUID(before["wallet"]["id"]))
        user = str(uuid.UUID(identity["id"]))
        self.seed_database(f"""
            INSERT INTO payment_orders
                (id, order_no, wallet_id, user_id, order_kind, payment_method,
                 amount_usd, status, created_at, expires_at)
            SELECT 'state-' || n, 'OFFLINE-' || n, '{wallet}', '{user}', 'wallet_recharge',
                   'admin_manual', 2, 'pending', now() - n * interval '1 minute', now() + interval '1 hour'
            FROM generate_series(1, 3) AS n;
        """)
        path = "/api/admin/payments/orders/state-"
        self.audit.post(path + "1/credit", {}, 403)
        self.assertTrue(self.admin.post(path + "1/credit", {})["credited"])
        self.assertFalse(self.admin.post(path + "1/credit", {})["credited"])
        self.assertEqual(self.admin.post(path + "2/fail", {})["order"]["status"], "failed")
        self.assertTrue(self.admin.post(path + "3/expire", {})["expired"])
        result = customer.get("/api/wallet/recharge?limit=1&offset=2&track_ids=state-1,state-2,state-3")
        self.assertEqual(result["items"][0]["status"], "expired")
        self.assertEqual(result["tracked_statuses"], {"state-1": "credited", "state-2": "failed"})
        self.assertAlmostEqual(customer.get("/api/wallet/balance")["balance"], before["balance"] + 2)

    def test_manual_refund_settlement_and_release(self):
        customer, _ = self.create_account("testrefund")
        balance = "/api/wallet/balance"
        before = customer.get(balance)
        wallet = "/api/admin/wallets/" + before["wallet"]["id"]
        charged = self.admin.post(wallet + "/recharge", {"amount_usd": 8})
        self.assertEqual(charged["payment_order"]["payment_method"], "admin_manual")
        self.assertAlmostEqual(customer.get(balance)["balance"], before["balance"] + 8)
        refunds = "/api/wallet/refunds"
        for action, final, payload, delta in [
            ("fail", "failed", {"reason": "Test cancellation"}, 8),
            ("complete", "succeeded", {"payout_reference": "test_offline"}, 6),
        ]:
            body = {"amount_usd": 2, "reason": "Offline check", "idempotency_key": str(uuid.uuid4())}
            refund = customer.post(refunds, body, (200, 201))
            self.assertEqual(refund["status"], "pending_approval")
            self.assertEqual(customer.post(refunds, body, (200, 201))["id"], refund["id"])
            path = "/refunds/" + refund["id"]
            self.other.get("/api/wallet" + path, 404)
            item = wallet + path
            self.assertEqual(self.admin.get(item)["refund"]["id"], refund["id"])
            preview = self.admin.get(item + "/referral-preview?stage=process")
            self.assertEqual(preview["refund_id"], refund["id"])
            self.audit.post(item + "/process", {}, 403)
            processing = self.admin.post(item + "/process", {})
            self.assertEqual(processing["refund"]["status"], "processing")
            self.assertAlmostEqual(customer.get(balance)["balance"], before["balance"] + 6)
            self.assertEqual(self.admin.post(item + "/" + action, payload)["refund"]["status"], final)
            self.assertEqual(customer.get("/api/wallet" + path)["status"], final)
            self.assertAlmostEqual(customer.get(balance)["balance"], before["balance"] + delta)

    def test_routing_edits_and_concurrent_conflict(self):
        groups = "/api/admin/routing/groups"
        group = self.admin.post(groups, {"name": "Test policy", "is_system_default": True}, (200, 201))
        path = groups + "/" + group["id"]
        same_version = group["version"]

        editor, _ = self.create_account("secondadmin", "admin")

        def rename(client, name):
            result = client.request(
                "PATCH", path, {"name": name, "expected_version": same_version}, (200, 409)
            )
            return result.get("name")

        with ThreadPoolExecutor(max_workers=2) as pool:
            saved = list(pool.map(rename, (self.admin, editor), ("Draft A", "Draft B")))
        winners = [name for name in saved if name]
        self.assertEqual(len(winners), 1)
        updated = self.admin.get(path)
        self.assertEqual(updated["name"], winners[0])
        self.assertGreater(updated["version"], same_version)
        self.admin.request("PATCH", path, {"expected_version": same_version, "enabled": False}, 409)
        self.assertTrue(self.admin.get(path)["enabled"])
        replacement = self.admin.post(
            groups, {"name": "Replacement", "is_system_default": True}, (200, 201)
        )
        former = self.admin.get(path)
        self.assertFalse(former["is_system_default"])
        self.assertGreater(former["version"], updated["version"])
        self.admin.request(
            "PATCH",
            path,
            {
                "expected_version": updated["version"],
                "is_system_default": True,
            },
            409,
        )
        active = [row["id"] for row in self.admin.get(groups)["items"] if row["is_system_default"]]
        self.assertEqual(active, [replacement["id"]])

        current = self.admin.request(
            "PATCH",
            path,
            {
                "expected_version": former["version"],
                "is_system_default": True,
            },
        )
        second_path = groups + "/" + replacement["id"]
        demoted = editor.get(second_path)
        self.assertFalse(demoted["is_system_default"])
        self.assertGreater(demoted["version"], replacement["version"])
        editor.request(
            "PATCH",
            second_path,
            {
                "expected_version": replacement["version"],
                "is_system_default": True,
            },
            409,
        )
        published = self.admin.post(path + "/publish")
        self.assertGreaterEqual(published["version"], current["version"])
        versions = self.admin.get(path + "/versions")["items"]
        self.assertIn(published["version"], {item["version"] for item in versions})
        self.admin.request("DELETE", second_path, expect=(200, 204))
        self.admin.get(second_path, 404)

    def test_routing_binding_and_dry_run(self):
        _, member = self.create_account("boundmember")
        path = "/api/admin/routing"
        group = self.admin.post(path + "/groups", {"name": "Bound group"}, (200, 201))
        bindings = path + "/bindings"
        binding = self.admin.post(bindings, {
            "group_id": group["id"], "subject_type": "user", "subject_id": member["id"],
            "is_default": True, "allow_explicit_select": True,
        }, (200, 201))
        item = bindings + "/" + binding["id"]
        selected = bindings + "?subject_type=user&subject_id=" + member["id"]
        self.assertTrue(self.admin.get(selected)["items"][0]["allow_explicit_select"])
        self.admin.request("PATCH", item, {"allow_explicit_select": False})
        self.assertFalse(self.admin.get(selected)["items"][0]["allow_explicit_select"])
        url = path + "/groups/" + group["id"]
        preview = self.admin.post(url + "/dry-run", {
            "model": "local", "user_id": member["id"], "api_format": "openai:chat"
        })
        self.assertEqual(preview["group"]["id"], group["id"])
        self.assertIn("candidate_preview", preview)
        self.admin.request("DELETE", item, expect=(200, 204))
        self.assertEqual(self.admin.get(selected)["items"], [])
        self.admin.request("DELETE", url, expect=(200, 204))

    def test_admin_account_sessions_and_batch_selection(self):
        base = "/api/admin/users"
        account = "testdevices"
        secret = password()
        member = self.admin.post(base, {"username": account, "password": secret}, (200, 201))
        user = base + "/" + member["id"]
        sessions = user + "/sessions"
        one, two = Client(self.base), Client(self.base)
        one.login(account, secret)
        session = self.admin.get(sessions)[0]["id"]
        two.login(account, secret)
        self.admin.request("DELETE", sessions + "/" + session)
        one.get("/api/users/me", 401)
        two.get("/api/users/me")
        self.assertEqual(self.admin.request("DELETE", sessions)["revoked_count"], 1)
        two.get("/api/users/me", 401)
        selected = {"user_ids": [member["id"]]}
        preview = self.admin.post(base + "/resolve-selection", selected)
        self.assertEqual([row["user_id"] for row in preview["items"]], selected["user_ids"])
        for action in ["disable", "enable"]:
            result = self.admin.post(base + "/batch-action", {"selection": selected, "action": action})
            self.assertEqual((result["success"], result["failed"]), (1, 0))
            self.assertIs(self.admin.get(user)["is_active"], action == "enable")

    def test_daily_report_scope_budget_and_assignment(self):
        day = datetime.now(timezone.utc).date() - timedelta(days=2)
        month = day.strftime("%Y-%m")
        query = f"/daily?date={day}&timezone=UTC&group_by=api_key"
        system = "/api/admin/overview"
        personal = "/api/users/me/usage"
        self.audit.request("PUT", system + "/monthly-budget", {"month": month, "amount": "10"}, 403)
        for client, path, amount in [
            (self.admin, system, "123.45678901"),
            (self.user, personal, "50.5"),
            (self.other, personal, "32.25"),
        ]:
            client.request("PUT", path + "/monthly-budget", {"month": month, "amount": amount})
        for client, path, scope, amount in [
            (self.admin, system, "installation", "123.45678901"),
            (self.audit, system, "installation", "123.45678901"),
            (self.user, personal, "personal", "50.50000000"),
            (self.other, personal, "personal", "32.25000000"),
        ]:
            data = client.get(path + query)
            self.assertEqual(data["scope"], scope)
            self.assertEqual(data["budget"]["limit"], amount)
            self.assertIn("no-store", client.last_headers.get("Cache-Control", ""))
        self.user.get(personal + query + "&user_id=" + self.second["id"], 400)
        keys = "/api/users/me/api-keys"
        key = self.user.post(keys, {"name": "Daily assignment"}, (200, 201))
        assignment = {"api_key_id": key["id"], "project": "Local", "department": "Test"}
        self.audit.request("PUT", system + "/key-assignment", assignment, 403)
        self.admin.request("PUT", system + "/key-assignment", assignment)
        self.user.request("DELETE", keys + "/" + key["id"], expect=(200, 204))

    def test_default_group_backfills_only_ungrouped_users(self):
        groups = "/api/admin/user-groups"
        original = self.admin.get(groups)["default_group_id"]
        target = self.admin.post(groups, {"name": "Registration group"}, (200, 201))["id"]
        team = self.admin.post(groups, {"name": "Existing membership"}, (200, 201))["id"]
        assigned = self.create_account("assignedmember")[1]["id"]
        self.admin.request("PUT", "/api/admin/users/" + assigned, {"group_ids": [team]})
        # Reproduce legacy accounts created without a group in the disposable DB.
        fresh = [str(uuid.UUID(self.create_account("ungrouped" + n)[1]["id"])) for n in ["one", "two"]]
        self.seed_database(f"DELETE FROM user_group_members WHERE user_id IN ('{fresh[0]}', '{fresh[1]}')")
        item = groups + "/" + target
        self.audit.request("PUT", groups + "/default", {"group_id": target}, 403)
        for _ in range(2):
            saved = self.admin.request("PUT", groups + "/default", {"group_id": target})
            self.assertEqual(saved["default_group_id"], target)
            self.assertEqual(self.admin.get(groups)["default_group_id"], target)
            rows = self.admin.get(item + "/members")["items"]
            ids = [row["user_id"] for row in rows]
            self.assertTrue(set(fresh) <= set(ids))
            self.assertEqual(len(ids), len(set(ids)))
            self.assertNotIn(assigned, ids)
            self.assertNotIn("admin", {row["role"] for row in rows})
        self.admin.request("DELETE", item, expect=400)
        reset = self.admin.request("PUT", groups + "/default", {"group_id": None})
        self.assertEqual(reset["default_group_id"], original)
        self.assertEqual(self.admin.get(groups)["default_group_id"], original)
        self.admin.request("DELETE", item, expect=(200, 204))
        self.admin.request("DELETE", groups + "/" + team, expect=(200, 204))

    def test_user_group_changes_and_disabled_account(self):
        member, identity = self.create_account("groupmember")
        user = "/api/admin/users/" + identity["id"]
        groups = "/api/admin/user-groups"
        team = self.admin.post(groups, {"name": "Verification team"}, (200, 201))
        group = groups + "/" + team["id"]
        self.admin.request("PUT", group, {"name": "Updated team"})
        self.admin.request("PUT", user, {"group_ids": [team["id"]]})
        self.assertEqual(self.admin.get(user)["groups"][0]["name"], "Updated team")
        members = group + "/members"
        self.assertEqual(len(self.admin.get(members)["items"]), 1)
        self.admin.request("PUT", members, {"user_ids": []})
        self.assertEqual(self.admin.get(members)["items"], [])
        self.admin.request("PUT", members, {"user_ids": [identity["id"]]})
        self.assertEqual(len(self.admin.get(members)["items"]), 1)
        self.assertEqual(len(self.admin.get(user + "/sessions")), 1)
        keys = user + "/api-keys"
        self.assertEqual(self.admin.get(keys)["total"], 0)
        key = self.admin.post(keys, {"name": "User key"}, (200, 201))
        item = keys + "/" + key["id"]
        self.audit.get(item + "/full-key", 403)
        revealed = self.admin.get(item + "/full-key")
        self.assertTrue(bool(revealed.get("key")))
        self.assertIn("no-store", self.admin.last_headers["Cache-Control"])
        self.admin.request("PUT", item, {"name": "Renamed key"})
        self.assertEqual(member.get("/api/users/me/api-keys")[0]["name"], "Renamed key")
        self.admin.request("DELETE", item, expect=(200, 204))
        self.assertEqual(member.get("/api/users/me/api-keys"), [])
        self.assertEqual(self.admin.get(user + "/billing/entitlements")["total"], 0)
        behavior = self.admin.get("/api/admin/monitoring/user-behavior/" + identity["id"])
        self.assertEqual(behavior["user_id"], identity["id"])
        self.admin.request("PUT", user, {"is_active": False, "group_ids": []})
        member.get("/api/users/me", (401, 403))
        self.admin.request("DELETE", group, expect=(200, 204))
        self.admin.request("DELETE", user, expect=(200, 204))
        self.admin.get(user, 404)

    def test_usage_trace_detail_and_imported_model_mapping(self):
        provider = self.local_provider("Trace sample")
        user = str(uuid.UUID(self.first["id"]))
        # Two views of one local request. No inference call or upstream import
        # fetch is involved. The caller supplies the selected model names.
        self.seed_database(f"""
            INSERT INTO usage (id, request_id, user_id, provider_id, provider_name, model, status_code, created_at)
            VALUES ('local-usage', 'trace-sample', '{user}', '{provider}', 'Trace sample', 'test-model', 200, NOW());
            INSERT INTO request_candidates
                (id, request_id, user_id, provider_id, candidate_index, status, status_code, created_at)
            VALUES ('local-attempt', 'trace-sample', '{user}', '{provider}', 0, 'success', 200, NOW());
        """)
        trace = "/api/admin/monitoring/trace/"
        detail = self.admin.get(trace + "trace-sample")
        self.assertEqual((detail["request_id"], detail["total_candidates"], detail["final_status"]),
                         ("trace-sample", 1, "success"))
        self.assertEqual(detail["candidates"][0]["provider_id"], provider)
        stats = self.admin.get(trace + "stats/provider/" + provider)
        self.assertEqual((stats["total_attempts"], stats["success_count"]), (1, 1))
        usage = self.admin.get("/api/admin/usage/local-usage")
        self.assertEqual((usage["model"], usage["user_id"], usage["status_code"]), ("test-model", user, 200))
        capture = self.admin.get("/api/admin/usage/local-usage/curl")
        self.assertEqual(capture["method"], "POST")
        self.assertIsNone(capture["body"])
        self.assertFalse(capture["captured_request_body_available"])
        # The replay endpoint returns a preview. No request, with or without
        # an explicit body, should be sent to the selected provider.
        replay = "/api/admin/usage/local-usage/replay"
        self.admin.post(replay, {"provider_id": ["bad"]}, 400)
        self.admin.post(replay, {"provider_id": provider}, 400)
        with local_provider_api() as (url, events):
            endpoint = self.admin.post(f"/api/admin/endpoints/providers/{provider}/endpoints", {
                "provider_id": provider, "api_format": "openai:chat", "base_url": url, "is_active": True,
            }, (200, 201))
            target = {"provider_id": provider, "endpoint_id": endpoint["id"]}
            self.audit.post(replay, target, 403)
            self.user.post(replay, target, (401, 403))
            plan = self.admin.post(replay, target)
            self.assertTrue(plan["dry_run"])
            self.assertFalse(plan["request_body_available"])
            self.assertEqual(plan["target_endpoint_id"], endpoint["id"])
            self.assertEqual(plan["target_provider_name"], "Trace sample")
            self.assertEqual(plan["resolved_model"], "test-model")
            override = {"model": "test-model", "messages": []}
            plan = self.admin.post(replay, {**target, "body_override": override})
            self.assertTrue(plan["dry_run"] and plan["request_body_available"])
            self.assertEqual(plan["request_body"], override)
            key = self.admin.post(f"/api/admin/endpoints/providers/{provider}/keys", {
                "name": "Trace sample", "api_formats": ["openai:chat"], "auth_type": "api_key",
                "api_key": secrets.token_urlsafe(24), "is_active": True,
            }, (200, 201))
            selected = self.admin.post(replay, {**target, "api_key_id": key["id"]})
            self.assertEqual(selected["target_api_key_id"], key["id"])
            self.admin.post(replay, {**target, "api_key_id": "missing"}, 400)
            key_id = str(uuid.UUID(key["id"]))
            self.seed_database(f"""
                UPDATE usage SET provider_api_key_id='{key_id}', endpoint_api_format='openai:chat'
                WHERE id='local-usage';
            """)
            other = self.local_provider("Trace alternative")
            self.admin.post(f"/api/admin/endpoints/providers/{other}/endpoints", {
                "provider_id": other, "api_format": "openai:responses", "base_url": url, "is_active": True,
            }, (200, 201))
            self.admin.post(replay, {**target, "provider_id": other}, 400)
            self.admin.post(replay, {"provider_id": other, "api_key_id": key["id"]}, 400)
            changed = self.admin.post(replay, {"provider_id": other})
            self.assertIsNone(changed["target_api_key_id"])
            self.assertEqual(changed["mode"], "cross_provider_remap")
            self.assertEqual(changed["url"], url + "/responses")
            self.assertEqual(events, [])
        path = "/api/admin/providers/" + provider + "/import-from-upstream"
        payload = {"model_ids": ["local-model"], "price_per_request": 0.1}
        first = self.admin.post(path, payload)
        second = self.admin.post(path, payload)
        self.assertEqual((first["errors"], second["errors"]), ([], []))
        self.assertEqual(first["success"][0]["provider_model_id"], second["success"][0]["provider_model_id"])
        model = first["success"][0]["global_model_id"]
        self.admin.request("DELETE", "/api/admin/models/global/" + model, expect=(200, 204))

    def test_ip_list_changes_and_catalog_cache_settings(self):
        # The addresses are documentation fixtures and never used for traffic.
        for kind, address in (("blacklist", "192.0.2.15"), ("whitelist", "192.0.2.16")):
            path = "/api/admin/security/ip/" + kind
            data = {"ip_address": address}
            if kind == "blacklist":
                data.update(reason="Local test", ttl=120)
            self.audit.post(path, data, 403)
            self.assertTrue(self.admin.post(path, data)["success"])
            for listed in (True, False):
                if not listed:
                    self.audit.request("DELETE", path + "/" + address, expect=403)
                    self.assertTrue(self.admin.request("DELETE", path + "/" + address)["success"])
                current = self.admin.get(path)
                addresses = ([row["ip_address"] for row in current["items"]]
                             if kind == "blacklist" else current["whitelist"])
                self.assertEqual(address in addresses, listed)
        path = "/api/admin/models/external"
        self.audit.request("PUT", path + "/config", {"proxy_node_id": None}, 403)
        self.admin.request("PUT", path + "/config", {"proxy_node_id": None})
        self.assertIsNone(self.admin.get(path + "/config")["proxy_node_id"])
        key = "aether:external:models_dev:v2"
        sample = {"openai": {"id": "openai", "name": "Local catalog", "models": {
            "local-sample": {"id": "local-sample", "name": "Local sample"},
        }}}
        cached = json.dumps({"schema_version": 2, "proxy_node_id": None, "payload": sample})
        docker("exec", self.redis, "redis-cli", "-e", "SET", key, cached, "EX", "60")
        self.audit.request("DELETE", path + "/cache", expect=403)
        self.assertIn("local-sample", self.admin.get(path)["openai"]["models"])
        self.assertIn("cleared", self.admin.request("DELETE", path + "/cache"))
        self.assertEqual(docker("exec", self.redis, "redis-cli", "-e", "EXISTS", key).strip(), "0")

    def test_model_and_provider_configuration(self):
        models = "/api/admin/models/global"
        model = self.admin.post(models, {"name": "console-sample", "display_name": "Initial"}, (200, 201))
        path = models + "/" + model["id"]
        self.admin.request("PATCH", path, {"display_name": "Renamed model"})
        saved = next(item for item in self.admin.get(models)["models"] if item["id"] == model["id"])
        self.assertEqual(saved["display_name"], "Renamed model")
        self.assertEqual(self.admin.get(path)["display_name"], "Renamed model")
        self.assertEqual(self.admin.get(path + "/providers")["total"], 0)
        self.assertEqual(self.admin.get(path + "/routing")["global_model_id"], model["id"])
        self.assertEqual(self.user.get("/api/capabilities/model/console-sample")["global_model_id"], model["id"])
        providers = "/api/admin/providers/"
        provider = self.admin.post(
            providers,
            {
                "name": "Local fixture",
                "provider_type": "custom",
                "is_active": False,
            },
            (200, 201),
        )
        path = providers + provider["id"]
        self.admin.request("PATCH", path, {"description": "Updated fixture"})
        saved = self.admin.get(path + "/summary")
        self.assertEqual(saved["description"], "Updated fixture")
        self.assertFalse(saved["is_active"])
        self.assertIn(
            provider["id"], {item["id"] for item in self.admin.get(providers + "summary")["items"]}
        )
        pid = provider["id"]
        self.verify_reads(self.admin, {
            f"providers/{pid}/pool-status": "total_keys pool_enabled",
            f"providers/{pid}/available-source-models": "models total",
            f"providers/{pid}/mapping-preview": "total_matches keys",
            f"provider-ops/providers/{pid}/config": "provider_id is_configured",
            f"pool/{pid}/keys": "total keys",
            f"pool/{pid}/scores": "items provider_id",
            f"endpoints/providers/{pid}/keys": "[]",
        }, "/api/admin/")
        self.check_provider_model(path + "/models", model["id"])
        self.admin.request("DELETE", models + "/" + model["id"], expect=(200, 204))
        self.assertNotIn(model["id"], {item["id"] for item in self.admin.get(models)["models"]})
        submission = self.admin.request("DELETE", path, expect=(200, 202))
        task_path = path + "/delete-task/" + submission["task_id"]
        for _ in range(50):
            task = self.admin.get(task_path)
            self.assertEqual(task["provider_id"], pid)
            self.assertNotEqual(task["status"], "failed")
            if task["status"] == "completed":
                break
            time.sleep(0.1)
        else:
            self.fail("Provider removal did not complete")
        progress = "/api/admin/pool/{}/keys/batch-delete-task/" + submission["task_id"]
        completed = self.admin.get(progress.format(pid))
        self.assertEqual((completed["provider_id"], completed["status"]), (pid, "completed"))
        self.admin.get(progress.format("other-provider"), 404)
        self.assertNotIn(pid, {row["id"] for row in self.admin.get(providers + "summary")["items"]})

    def check_provider_model(self, models, global_id):
        request = {"global_model_id": global_id, "provider_model_name": "local-alias", "is_active": False}
        first = self.admin.post(models, request, (200, 201))
        path = models + "/" + first["id"]
        self.assertEqual(self.audit.get(path)["global_model_id"], global_id)
        self.admin.request("PATCH", path, {"provider_model_name": "renamed-alias"})
        self.assertEqual(self.admin.get(path)["provider_model_name"], "renamed-alias")
        self.admin.request("DELETE", path, expect=(200, 204))
        self.assertEqual(self.admin.get(models), [])
        batch = self.admin.post(models + "/batch", [request], (200, 201))
        self.assertEqual([row["provider_model_name"] for row in batch], ["local-alias"])
        self.admin.request("DELETE", models + "/" + batch[0]["id"], expect=(200, 204))

    def local_provider(self, name, provider_type="custom", *, active=False):
        providers = "/api/admin/providers/"
        row = self.admin.post(providers, {"name": name, "provider_type": provider_type, "is_active": active}, (200, 201))
        self.addCleanup(self.admin.request, "DELETE", providers + row["id"], expect=(200, 202, 204))
        return row["id"]

    def test_catalog_options_and_provider_model_pages(self):
        summary = "/api/admin/providers/summary?search=Picker"
        provider = self.admin.post("/api/admin/providers/", {
            "name": "Picker primary", "provider_type": "custom", "is_active": True,
        }, (200, 201))["id"]
        self.addCleanup(self.admin.request, "DELETE", "/api/admin/providers/" + provider, expect=(200, 202, 204))
        secondary = self.local_provider("Picker secondary")
        self.admin.post(f"/api/admin/endpoints/providers/{provider}/endpoints", {
            "provider_id": provider, "api_format": "openai:chat", "base_url": "https://example.test", "is_active": True,
        }, (200, 201))
        options = summary + "&view=options"
        self.user.get(options, (401, 403))
        rows = self.admin.get(options)["items"]
        self.assertEqual([item["id"] for item in rows], [provider, secondary])
        self.assertTrue(all(set(item) == {"id", "name", "is_active"} for item in rows))
        self.assertEqual(self.admin.get(options + "&page=2&page_size=1")["items"], rows[1:])
        self.assertEqual(self.admin.get(options + "&status=active&has_active_endpoint=true")["items"], rows[:1])
        self.assertEqual(self.admin.get(options + "&api_format=openai%3Achat")["items"], rows[:1])
        self.assertIn("active_endpoints", self.admin.get(summary)["items"][0])

        models = "/api/admin/models/global"
        links = f"/api/admin/providers/{provider}/models"
        self.addCleanup(self.seed_database, """
            DELETE FROM models WHERE id LIKE 'pick-link-%';
            DELETE FROM global_models WHERE id LIKE 'pick-global-%';
        """)
        self.seed_database(f"""
            INSERT INTO global_models (id, name, display_name, is_active, usage_count, created_at, updated_at)
            SELECT 'pick-global-'||n, 'pick-name-'||n, 'Picker '||n, TRUE, 0, NOW(), NOW()
            FROM generate_series(1,1003) n;
            INSERT INTO models (id, provider_id, global_model_id, provider_model_name,
                                is_active, is_available, created_at, updated_at)
            SELECT 'pick-link-'||n, '{provider}', 'pick-global-'||n, 'pick-name-'||n, TRUE, TRUE, NOW(), NOW()
            FROM generate_series(1,1003) n;
        """)
        query = models + "?search=pick-name-&is_active=true&view=options&limit=1000"
        first, last = self.admin.get(query), self.admin.get(query + "&skip=1000")
        self.assertEqual(first["total"], 1003)
        self.assertTrue(first["pagination"]["has_more"])
        self.assertFalse(last["pagination"]["has_more"])
        self.assertEqual(len(last["models"]), 3)
        empty = self.admin.get(query + "&skip=1003")
        self.assertEqual(empty["total"], 1003)
        self.assertEqual(empty["models"], [])
        self.assertFalse(empty["pagination"]["has_more"])
        combined = first["models"] + last["models"]
        self.assertTrue(all(set(row) == {"id", "name", "display_name", "is_active"} for row in combined))
        self.assertEqual(len({row["id"] for row in combined}), 1003)
        pages = [self.admin.get(links + f"?limit=500&skip={offset}") for offset in (0, 500, 1000)]
        self.assertEqual([len(page) for page in pages], [500, 500, 3])
        self.assertCountEqual([row["global_model_id"] for page in pages for row in page],
                              [row["id"] for row in combined])

    def test_batch_create_model_links_is_atomic_and_ordered(self):
        provider = self.local_provider("Batch create links")
        models = "/api/admin/models/global"
        links = f"/api/admin/providers/{provider}/models"
        path = links + "/batch"
        model = self.admin.post(models, {"name": "raw-model-batch", "display_name": "Raw batch"}, (200, 201))
        self.addCleanup(self.admin.request, "DELETE", models + "/" + model["id"], expect=(200, 204))
        rows = [{
            "global_model_id": model["id"], "provider_model_name": f"alias-{n}",
            "is_active": n % 2 == 0, "supports_vision": n % 3 == 0, "price_per_request": 0.75,
        } for n in range(100)]
        self.audit.post(path, rows, 403)
        self.admin.post(path, rows + [dict(rows[0], provider_model_name="extra")], 400)
        self.admin.post(path, [rows[0], dict(rows[1], provider_model_name=" alias-0 ")], 400)
        self.admin.post(path, [rows[0], dict(rows[1], global_model_id="not-present")], 400)
        self.assertEqual(self.admin.get(links), [])
        with ThreadPoolExecutor(max_workers=2) as workers:
            answers = list(workers.map(lambda batch: self.admin.post(path, batch), [rows, rows[::-1]]))
        self.assertEqual(sorted(map(len, answers)), [0, 100])
        for answer, requested in zip(answers, (rows, rows[::-1])):
            if answer:
                self.assertEqual([{k: item[k] for k in rows[0]} for item in answer], requested)
        self.assertEqual(self.admin.post(path, rows), [])
        self.assertEqual(len(self.admin.get(links)), 100)

    def test_model_import_reuses_aliases_and_concurrent_rows(self):
        pid = self.local_provider("Import provider")
        target = f"/api/admin/providers/{pid}"
        models = "/api/admin/models/global"
        path = target + "/import-from-upstream"
        self.addCleanup(self.seed_database, """
            DELETE FROM models WHERE provider_model_name LIKE 'import-fixture-%';
            DELETE FROM global_models WHERE name LIKE 'import-fixture-%';
        """)
        body = {"model_ids": ["import-fixture-a", " import-fixture-a ", "", "bad" * 40, "bad\x00id", "import-fixture-b"],
                "price_per_request": 0.5}
        self.audit.post(path, body, 403)
        self.user.post(path, body, (401, 403))
        result = self.admin.post(path, body)
        self.assertEqual(result["batch"], {"total": 6, "succeeded": 3, "failed": 3, "skipped": 0, "uncertain": 0})
        a, again, b = result["success"]
        self.assertEqual(a["provider_model_id"], again["provider_model_id"])
        self.assertTrue(a["created_global_model"] and b["created_global_model"])
        self.assertFalse(again["created_global_model"])
        links = target + "/models"
        self.admin.request("PATCH", links + "/" + a["provider_model_id"], {
            "provider_model_name": "import-fixture-alias", "is_active": False,
        })
        self.admin.request("DELETE", links + "/" + b["provider_model_id"], expect=(200, 204))
        replay = self.admin.post(path, {"model_ids": ["import-fixture-alias", "import-fixture-b"],
                                       "price_per_request": 0.25})
        first, second = replay["success"]
        self.assertEqual(first["provider_model_id"], a["provider_model_id"])
        self.assertEqual(first["global_model_name"], "import-fixture-a")
        self.assertEqual(second["global_model_id"], b["global_model_id"])
        self.assertFalse(first["created_global_model"] or second["created_global_model"])
        self.assertEqual(self.admin.get(models + "?search=import-fixture-")["total"], 2)
        self.assertEqual(self.admin.get(models + "/" + b["global_model_id"])["default_price_per_request"], 0.5)
        old = self.admin.get(links + "/" + first["provider_model_id"])
        self.assertFalse(old["is_active"])
        self.assertEqual(old["price_per_request"], 0.5)

        names = [f"import-fixture-parallel-{i}" for i in range(20)]
        with ThreadPoolExecutor(max_workers=2) as workers:
            results = list(workers.map(lambda ids: self.admin.post(path, {"model_ids": ids}), [names, names[::-1]]))
        self.assertFalse(any(r["errors"] for r in results))
        self.assertEqual([r["model_id"] for r in results[0]["success"]], names)
        self.assertEqual([r["model_id"] for r in results[1]["success"]], names[::-1])
        self.assertEqual(sum(r["created_global_model"] for result in results for r in result["success"]), len(names))
        self.assertEqual([r["provider_model_id"] for r in results[0]["success"]],
                         [r["provider_model_id"] for r in reversed(results[1]["success"])])
        self.assertEqual(len(self.admin.get(links)), 22)
        directory = self.admin.get("/api/admin/models/catalog")
        entries = {row["global_model_name"]: row for row in directory["models"]}
        self.assertEqual(entries["import-fixture-a"]["providers"][0]["target_model"], "import-fixture-alias")
        self.assertEqual(entries["import-fixture-b"]["providers"][0]["price_per_request"], 0.25)
        self.assertTrue(all(entries[n]["total_providers"] == 1 for n in names))

    def test_batch_remove_provider_models_preserves_other_pairs_and_catalog(self):
        providers = [self.local_provider("Links first"), self.local_provider("Links second")]
        models = "/api/admin/models/global"
        model = self.admin.post(models, {"name": "link-selection", "display_name": "Selection"}, (200, 201))
        self.addCleanup(self.admin.request, "DELETE", models + "/" + model["id"], expect=(200, 204))
        assigned = self.admin.post(models + "/" + model["id"] + "/assign-to-providers", {
            "provider_ids": providers, "create_models": True,
        })
        links = {item["provider_id"]: item["provider_model_id"] for item in assigned["success"]}
        first, second = providers
        a, b = ({"provider_id": owner, "model_id": links[owner]} for owner in providers)
        path = "/api/admin/provider-models/batch-delete"
        for body in ({}, {"items": []}, {"items": [a] * 101}, {"items": [a, {"model_id": " ", "provider_id": first}]},
                     {"items": [a, dict(a, provider_id=second)]}):
            self.admin.post(path, body, 400)
        self.audit.post(path, {"items": [a]}, 403)
        self.user.post(path, {"items": [a]}, (401, 403))
        wrong = self.admin.post(path, {"items": [dict(a, provider_id=second), dict(b, provider_id=first)]})
        self.assertEqual(wrong["success_count"], 0)
        self.assertEqual([row["id"] for row in wrong["failed"]], [links[first], links[second]])
        result = self.admin.post(path, {"items": [a, a, dict(b, provider_id=first)]})
        self.assertEqual(result["batch"], {"total": 3, "succeeded": 1, "failed": 1, "skipped": 1, "uncertain": 0})
        self.assertEqual(self.admin.get(f"/api/admin/providers/{first}/models"), [])
        other = self.admin.get(f"/api/admin/providers/{second}/models")
        self.assertEqual([row["id"] for row in other], [links[second]])
        self.assertEqual(self.admin.get(models + "/" + model["id"])["name"], model["name"])
        with ThreadPoolExecutor(max_workers=2) as workers:
            removed = list(workers.map(lambda _: self.admin.post(path, {"items": [b]}), range(2)))
        self.assertEqual(sum(row["success_count"] for row in removed), 1)
        self.assertEqual(sum(row["failed_count"] for row in removed), 1)
        self.assertEqual(self.admin.get(f"/api/admin/providers/{second}/models"), [])

    def test_model_batch_assignment_and_partial_deletion(self):
        models = "/api/admin/models/global"
        gids = [
            self.admin.post(models, {"name": "batch-test-" + str(i), "display_name": "Batch"}, (200, 201))["id"]
            for i in range(4)
        ]
        pid = self.local_provider("Batch mapping")
        provider = "/api/admin/providers/" + pid
        links = provider + "/models"
        forward = models + "/" + gids[0] + "/assign-to-providers"
        body = {"provider_ids": [pid, "unknown", " " + pid], "create_models": False}
        self.audit.post(forward, body, 403)
        disabled = self.admin.post(forward, body)
        self.assertEqual([item["provider_id"] for item in disabled["errors"]], [pid, "unknown"])
        self.assertEqual(self.admin.get(links), [])
        body["create_models"] = True
        result = self.admin.post(forward, body)
        self.assertEqual((result["total_success"], result["total_errors"]), (1, 1))
        self.assertEqual(result["batch"], {"total": 3, "succeeded": 1, "failed": 1, "skipped": 1, "uncertain": 0})
        mapping = result["success"][0]
        self.assertEqual((mapping["global_model_id"], mapping["provider_id"]), (gids[0], pid))
        # Inactive aliases must still prevent a second assignment. A different
        # global model using an existing alias must not abort unrelated inserts.
        self.admin.request("PATCH", links + "/" + mapping["provider_model_id"],
                           {"provider_model_name": "batch-test-2", "is_active": False})
        reverse = provider + "/assign-global-models"
        batch = {"global_model_ids": [gids[0], "unknown", gids[2], gids[1], " " + gids[1], " "]}
        self.audit.post(reverse, batch, 403)
        result = self.admin.post(reverse, batch)
        self.assertEqual(result["batch"], {"total": 6, "succeeded": 1, "failed": 3, "skipped": 2, "uncertain": 0})
        self.assertEqual([item["global_model_id"] for item in result["errors"]], [gids[0], "unknown", gids[2]])
        self.assertEqual(len(result["success"]), 1)
        new = result["success"][0]
        self.assertEqual((new["global_model_id"], new["global_model_name"]), (gids[1], "batch-test-1"))
        self.assertEqual({row["id"] for row in self.admin.get(links)},
                         {mapping["provider_model_id"], new["provider_model_id"]})
        # Concurrent assignments may have different per-item errors. Only one
        # successful row can be returned for each new provider and model pair.
        with ThreadPoolExecutor(max_workers=2) as pool:
            results = list(pool.map(lambda _: self.admin.post(reverse, {"global_model_ids": [gids[3]]}), range(2)))
        self.assertEqual(sum(len(result["success"]) for result in results), 1)
        self.assertEqual(sum(len(result["errors"]) for result in results), 1)
        self.assertEqual(len(self.admin.get(links)), 3)

        delete = models + "/batch-delete"
        body = {"ids": [gids[0], "unknown", gids[1], " " + gids[0], " "]}
        self.audit.post(delete, body, 403)
        self.admin.post(delete, {"ids": [gids[0]] * 101}, 400)
        deleted = self.admin.post(delete, body)
        self.assertEqual(deleted["success_count"], 2)
        self.assertEqual(deleted["batch"], {"total": 5, "succeeded": 2, "failed": 2, "skipped": 1, "uncertain": 0})
        self.assertEqual([entry["id"] for entry in deleted["failed"]], ["unknown", " "])
        self.assertEqual([row["global_model_id"] for row in self.admin.get(links)], [gids[3]])
        self.assertEqual(self.admin.post(delete, body)["success_count"], 0)
        self.assertEqual(self.admin.post(delete, {"ids": gids[2:]})["success_count"], 2)
        self.assertEqual(self.admin.get(links), [])

    def test_endpoint_health_detail(self):
        provider = self.local_provider("Endpoint fixture")
        endpoints = "/api/admin/endpoints/"
        listing = endpoints + "providers/" + provider + "/endpoints"
        data = {
            "api_format": "openai:chat",
            "base_url": "https://fixture.example.test",
            "provider_id": provider,
            "is_active": False,
        }
        endpoint = self.admin.post(listing, data, (200, 201))
        self.assertIs(endpoint["is_active"], False)
        item = endpoints + endpoint["id"]
        detail = endpoints + "health/endpoint/" + endpoint["id"]
        self.assertEqual([row["id"] for row in self.admin.get(listing)], [endpoint["id"]])
        self.user.get(detail, 401)
        for active in [False, True]:
            if active:
                self.admin.request("PUT", item, {"is_active": True, "max_retries": 4})
                self.assertEqual(self.admin.get(item)["max_retries"], 4)
            row = self.audit.get(detail)
            self.assertEqual(set(row), {"endpoint_id", "endpoint_health_score", "endpoint_is_active"})
            self.assertEqual(row["endpoint_id"], endpoint["id"])
            self.assertIs(row["endpoint_is_active"], active)
            self.assertIsInstance(row["endpoint_health_score"], (float, int))
        self.admin.request("DELETE", item, expect=(200, 204))
        self.admin.get(detail, 404)
        self.assertEqual(self.admin.get(listing), [])

    def test_multipart_file_upload_uses_selected_keys(self):
        provider = self.local_provider("Local file upload", active=True)
        path = "/api/admin/endpoints/providers/" + provider
        base = "/api/admin/gemini-files"
        with local_provider_api() as (url, events):
            self.admin.post(path + "/endpoints", {
                "provider_id": provider, "api_format": "gemini:generate_content",
                "base_url": url, "is_active": True,
            }, (200, 201))
            key = self.admin.post(path + "/keys", {
                "name": "Local file upload", "api_formats": ["gemini:generate_content"],
                "capabilities": {"gemini_files": True},
                "auth_type": "api_key", "api_key": secrets.token_urlsafe(24), "is_active": True,
            }, (200, 201))
            self.assertIn(key["id"], [row["id"] for row in self.admin.get(base + "/capable-keys")])
            boundary = "test-" + uuid.uuid4().hex
            payload = (f"--{boundary}\r\n"
                       'Content-Disposition: form-data; name="file"; filename="fixture.txt"\r\n'
                       "Content-Type: text/plain\r\n\r\n"
                       f"local-file-content\r\n--{boundary}--\r\n").encode()
            content_type = "multipart/form-data; boundary=" + boundary
            target = base + "/upload?key_ids="
            self.audit.request("POST", target + key["id"], payload, 403, content_type=content_type)
            self.admin.request("POST", target, payload, 400, content_type=content_type)
            self.assertEqual(events, [])
            keys = [key["id"], key["id"], str(uuid.uuid4())]
            result = self.admin.request("POST", target + ",".join(keys), payload, content_type=content_type)
            self.assertEqual((result["display_name"], result["mime_type"], result["size_bytes"]),
                             ("fixture.txt", "text/plain", len(b"local-file-content")))
            self.assertEqual([item["success"] for item in result["results"]], [True, False])
            self.assertEqual(result["results"][0]["file_name"], "files/local-sample")
            self.assertEqual(result["batch"], {"total": 3, "succeeded": 1, "failed": 1, "skipped": 1, "uncertain": 0})
            self.assertEqual(len(events), 1)
            self.assertEqual(events[0][0], "POST")
            rows = self.admin.get(base + "/mappings")["items"]
            self.assertEqual([(row["file_name"], row["key_id"]) for row in rows],
                             [("files/local-sample", key["id"])])
            self.admin.request("DELETE", base + "/mappings/" + rows[0]["id"])

    def test_file_mapping_expiry_and_cleanup(self):
        # The fixture contains metadata only. No file is uploaded or downloaded.
        provider = self.local_provider("Local file metadata")
        path = "/api/admin/endpoints/providers/" + provider
        self.admin.post(path + "/endpoints", {
            "provider_id": provider, "api_format": "gemini:generate_content",
            "base_url": "https://files.example.test", "is_active": False,
        }, (200, 201))
        key = self.admin.post(path + "/keys", {
            "name": "Local file fixture", "api_formats": ["gemini:generate_content"],
            "auth_type": "api_key", "api_key": secrets.token_urlsafe(24),
        }, (200, 201))
        key_id = str(uuid.UUID(key["id"]))
        self.seed_database(f"""
            INSERT INTO gemini_file_mappings (id, file_name, key_id, created_at, expires_at)
            VALUES
              ('file-owned', 'files/current', '{key_id}', NOW(), NOW() + INTERVAL '1 hour'),
              ('file-old', 'files/old', '{key_id}', NOW() - INTERVAL '2 hours', NOW() - INTERVAL '1 hour');
        """)
        base = "/api/admin/gemini-files"
        mappings = base + "/mappings"
        stats = self.audit.get(base + "/stats")
        self.assertEqual((stats["active_mappings"], stats["expired_mappings"]), (1, 1))
        for invalid in ("page=0", "page=bad", "page_size=101", "page_size=0",
                        "page=18446744073709551615", "include_expired=neither"):
            self.admin.get(mappings + "?" + invalid, 400)
        self.assertEqual(self.admin.get(mappings + "?include_expired=true")["total"], 2)
        page = self.admin.get(mappings + "?include_expired=true&page=2&page_size=1")
        self.assertEqual(page["pagination"], {"total": 2, "limit": 1, "offset": 1, "has_more": False})
        self.audit.request("DELETE", mappings, expect=403)
        self.assertEqual(self.admin.request("DELETE", mappings)["deleted_count"], 1)
        self.assertEqual(self.admin.request("DELETE", mappings)["deleted_count"], 0)
        self.assertEqual([row["id"] for row in self.audit.get(mappings)["items"]], ["file-owned"])
        item = mappings + "/file-owned"
        self.audit.request("DELETE", item, expect=403)
        self.assertEqual(self.admin.request("DELETE", item)["file_name"], "files/current")
        self.admin.request("DELETE", item, expect=404)
        self.assertEqual(self.admin.get(base + "/stats")["total_mappings"], 0)

    def test_provider_authorization_start_is_local_and_admin_only(self):
        # Generate the authorization URL on the disposable gateway. Never
        # follow it, display the URL, or exchange credentials with a provider.
        provider = self.local_provider("Authorization preview", provider_type="codex")
        base = f"/api/admin/provider-oauth/providers/{provider}/"
        self.user.post(base + "start", {}, (401, 403))
        self.audit.post(base + "start", {}, 403)
        result = self.admin.post(base + "start")
        self.assertEqual(result["provider_type"], "codex")
        self.assertTrue(result["authorization_url"].startswith("https://"))
        self.assertTrue(bool(result["redirect_uri"]))
        self.assertIn("no-store", self.admin.last_headers["Cache-Control"])
        for action in ("complete", "batch-import", "import-refresh-token", "cookie-authorize",
                       "cookie-authorize/tasks", "device-authorize", "device-poll", "batch-import/tasks"):
            self.audit.post(base + action, {}, 403)
        self.audit.post("/api/admin/provider-oauth/keys/absent/refresh", {}, 403)
        self.audit.post("/api/admin/endpoints/keys/absent/codex-reset-credit/consume", {}, 403)

    def test_local_device_grant_waits_for_browser(self):
        provider = self.local_provider("Device preview", provider_type="windsurf")
        path = f"/api/admin/provider-oauth/providers/{provider}/"
        # This flow only builds the sign-in URL. Polling without the callback
        # must leave the device waiting, with no provider account assigned.
        grant = self.admin.post(path + "device-authorize", {"auth_type": "browser", "login_option": "github"})
        self.assertTrue(grant["callback_required"])
        self.assertEqual(grant["auth_type"], "browser")
        self.assertIn("no-store", self.admin.last_headers["Cache-Control"])
        request = {"session_id": grant["session_id"]}
        self.audit.post(path + "device-poll", request, 403)
        for _ in range(2):
            poll = self.admin.post(path + "device-poll", request)
            self.assertEqual(poll["status"], "pending")
            self.assertFalse(poll["replaced"])
        self.assertEqual(self.admin.get(f"/api/admin/endpoints/providers/{provider}/keys"), [])

    def test_local_provider_import_and_export_round_trip(self):
        # Only ephemeral, non-functional data, no refresh or authorization
        # exchange. The provider is disabled and has no third-party endpoint.
        provider = self.local_provider("Offline imports", provider_type="chatgpt_web")
        path = f"/api/admin/provider-oauth/providers/{provider}/"
        entries = [{
            "access_token": "fixture-" + secrets.token_hex(12),
            "email": f"offline-{n}@example.test", "account_id": f"local-{n}",
            "expires_at": int(time.time()) + 86400,
        } for n in range(3)]

        def check_redaction(result):
            encoded = json.dumps(result)
            self.assertFalse(any(entry["access_token"] in encoded for entry in entries))

        single = self.admin.post(path + "import-refresh-token", entries[0])
        check_redaction(single)
        export = f"/api/admin/endpoints/keys/{single['key_id']}/export"
        self.audit.get(export, 403)
        exported = self.admin.get(export)
        self.assertTrue(exported.get("access_token") == entries[0]["access_token"])
        self.assertIn("no-store", self.admin.last_headers["Cache-Control"])
        result = self.admin.post(path + "batch-import", {"credentials": json.dumps(entries[1:2])})
        check_redaction(result)
        self.assertEqual((result["total"], result["success"], result["failed"]), (1, 1, 0))
        tasks = path + "batch-import/tasks"
        started = self.admin.post(tasks, {"credentials": json.dumps(entries[2:])})
        check_redaction(started)
        self.assertEqual(started["status"], "submitted")
        uri = tasks + "/" + started["task_id"]
        for _ in range(100):
            report = self.admin.get(uri)
            check_redaction(report)
            if report["status"] in ("completed", "failed"):
                break
            time.sleep(0.05)
        self.assertEqual(report["status"], "completed")
        self.assertEqual(report["provider_id"], provider)
        self.assertEqual((report["processed"], report["success"], report["failed"]), (1, 1, 0))
        keys = self.admin.get(f"/api/admin/endpoints/providers/{provider}/keys")
        check_redaction(keys)
        self.assertEqual(len(keys), 3)

    def test_missing_provider_import_is_rejected_after_parsing(self):
        # Exercise only routing and body handling. No provider is created
        # and no import job can be started.
        prefix = "/api/admin/provider-oauth/providers/not-configured/"
        for suffix in ("cookie-authorize/tasks", "batch-import/tasks", "agent-identity-import/tasks"):
            self.admin.get(prefix + suffix + "/missing", 404)
        for suffix in ("batch-import/tasks", "agent-identity-import/tasks"):
            self.admin.post(prefix + suffix, {}, 400)
            self.admin.post(prefix + suffix, {"credentials": "[]"}, 404)

    def test_provider_key_health_limits_and_pool_batches(self):
        # The provider stays disabled. Synthetic values never leave this gateway.
        provider = self.local_provider("Pool capacity")
        endpoints = "/api/admin/endpoints/"
        base = endpoints + "providers/" + provider
        endpoint = self.admin.post(base + "/endpoints", {
            "provider_id": provider, "api_format": "openai:chat",
            "is_active": False, "base_url": "https://pool.example.test",
        }, (200, 201))
        rules = endpoints + endpoint["id"] + "/rules/reveal"
        self.audit.get(rules, 403)
        result = self.admin.get(rules)
        self.assertIn("no-store", self.admin.last_headers["Cache-Control"])
        self.assertTrue({"header_rules", "body_rules"} <= result.keys())
        keys = base + "/keys"
        data = {"name": "Temporary", "api_formats": ["openai:chat"], "auth_type": "api_key"}
        sample = secrets.token_urlsafe(24)
        key = self.admin.post(keys, {**data, "api_key": sample, "rpm_limit": 12}, (200, 201))
        key_id = key["id"]
        item = endpoints + "keys/" + key_id
        self.audit.get(item + "/reveal", 403)
        self.audit.get(item + "/export", 403)
        # Only OAuth accounts can be exported. This synthetic API key stays local.
        self.admin.get(item + "/export", 400)
        self.assertTrue(self.admin.get(item + "/reveal").get("api_key") == sample)
        self.assertIn("no-store", self.admin.last_headers["Cache-Control"])
        health = endpoints + "health/"
        status = self.audit.get(health + "key/" + key_id)
        self.assertEqual(status["key_id"], key_id)
        self.assertIn("key_health_score", status)
        recovered = self.admin.request("PATCH", health + "keys/" + key_id)
        self.assertFalse(recovered["details"]["circuit_breaker_open"])
        self.assertEqual(self.admin.request("PATCH", health + "keys")["recovered_count"], 0)
        adaptive = "/api/admin/adaptive/keys/" + key_id
        self.assertEqual(self.admin.get(adaptive + "/stats")["rpm_limit"], 12)
        self.assertTrue(self.admin.request("PATCH", adaptive + "/mode", {"enabled": True})["is_adaptive"])
        self.assertEqual(self.admin.request("DELETE", adaptive + "/learning")["key_id"], key_id)
        limited = self.admin.request("PATCH", adaptive + "/limit?limit=18")
        self.assertFalse(limited["is_adaptive"])
        self.assertEqual(limited["rpm_limit"], 18)
        self.admin.request("PUT", item, {"name": "Updated"})
        self.admin.post(item + "/clear-oauth-invalid", {})
        pool = "/api/admin/pool/" + provider + "/keys/"
        self.assertEqual(self.admin.post(pool + "cleanup-banned")["affected"], 0)
        for operation in ("clear-cooldown", "reset-cost"):
            url = f"/api/admin/providers/{provider}/pool/{operation}/{key_id}"
            self.audit.post(url, expect=403)
            self.assertTrue(self.admin.post(url)["message"])
        selection = self.admin.post(pool + "resolve-selection", {"search": "Updated"})
        self.assertEqual([row["key_id"] for row in selection["items"]], [key_id])
        changes = {"key_ids": [key_id], "patch": {"rpm_limit": 20}}
        self.audit.request("PATCH", pool + "batch-update", changes, 403)
        self.assertEqual(self.admin.request("PATCH", pool + "batch-update", changes)["affected"], 1)
        action = {"key_ids": [key_id], "action": "disable"}
        self.assertEqual(self.admin.post(pool + "batch-action", action)["affected"], 1)
        imported = self.admin.post(pool + "batch-import", {
            "keys": [{**data, "name": "Imported " + str(i), "api_key": secrets.token_urlsafe(24)}
                     for i in range(2)]
        })
        self.assertEqual((imported["imported"], imported["skipped"]), (2, 0))
        saved = {entry["id"]: entry for entry in self.admin.get(keys)}
        self.assertFalse(saved[key_id]["is_active"])
        self.assertEqual(saved[key_id]["rpm_limit"], 20)
        self.admin.request("DELETE", item, expect=(200, 204))
        del saved[key_id]
        deleted = self.admin.post(endpoints + "keys/batch-delete", {"ids": list(saved)})
        self.assertEqual((deleted["success_count"], deleted["failed_count"]), (2, 0))
        self.assertEqual(self.admin.get(keys), [])

    def test_local_codex_cycle_reset(self):
        pid = self.local_provider("Quota fixture", provider_type="codex")
        other = self.local_provider("Different quota scope")
        self.seed_database(f"""
            INSERT INTO provider_api_keys (id, name, provider_id, total_tokens, total_cost_usd, is_active, created_at, updated_at)
            VALUES ('scope-only', 'other', '{other}', 0, 0, FALSE, NOW(), NOW());
        """)
        refresh = f"/api/admin/endpoints/providers/{pid}/refresh-quota"
        self.audit.post(refresh, {"key_ids": []}, 403)
        for body in ({"key_ids": []}, {"key_ids": ["  "]}, {"key_ids": ["not-in-fixture"]},
                     {"key_ids": ["scope-only", "scope-only"]}, {}):
            result = self.admin.post(refresh, body)
            self.assertEqual(result["batch"]["skipped"], len(body.get("key_ids", [])))
            self.assertEqual((result["total"], result["success"], result["failed"], result["results"]), (0, 0, 0, []))
        snapshot = {"quota": {"windows": [
            {"code": "primary", "scope": "account", "window_minutes": 300, "usage": {"request_count": 4}},
            {"code": "spark_test", "scope": "account", "window_minutes": 300, "usage": {"request_count": 3}},
            {"code": "shared", "scope": "group", "window_minutes": 300, "usage": {"request_count": 2}},
        ]}}
        self.seed_database(f"""
            INSERT INTO provider_api_keys
                (id, name, provider_id, total_tokens, total_cost_usd, is_active, created_at, updated_at, status_snapshot)
            VALUES ('cycle-fixture','cycle','{pid}',0,0,FALSE,NOW(),NOW(),'{json.dumps(snapshot)}'::jsonb);
        """)
        path = "/api/admin/endpoints/keys/cycle-fixture/reset-cycle-stats"
        self.audit.post(path, expect=403)
        self.assertEqual(self.admin.post(path)["windows"], 1)
        self.seed_database("""
            DO $$ DECLARE windows jsonb;
            BEGIN
                SELECT status_snapshot::jsonb #> '{quota,windows}' INTO STRICT windows
                    FROM provider_api_keys WHERE id = 'cycle-fixture';
                IF windows #>> '{0,usage,request_count}' IS DISTINCT FROM '0'
                    OR windows #>> '{0,usage_reset_at}' IS NULL
                    OR windows #>> '{1,usage,request_count}' IS DISTINCT FROM '3'
                    OR windows #>> '{2,usage,request_count}' IS DISTINCT FROM '2'
                THEN RAISE EXCEPTION 'quota reset changed the wrong window'; END IF;
            END $$;
        """)

    def test_bulk_key_deletion_scope_reports_and_overlapping_requests(self):
        first = self.local_provider("First key batch")
        second = self.local_provider("Other key batch")
        path = "/api/admin/endpoints/keys/batch-delete"
        keys = "/api/admin/endpoints/providers/{}/keys"
        pool = f"/api/admin/pool/{first}/keys/batch-action"
        ids = [f"bulk-key-{n}" for n in range(1, 8)]
        self.seed_database(f"""
            INSERT INTO provider_api_keys (id, name, provider_id, total_tokens, total_cost_usd, is_active, created_at, updated_at)
            SELECT 'bulk-key-'||n, 'Key '||n, CASE WHEN n=7 THEN '{second}' ELSE '{first}' END, 0, 0, FALSE, NOW(), NOW()
            FROM generate_series(1,7) n;
            INSERT INTO pool_member_scores (id,pool_kind,pool_id,member_kind,member_id,capability,scope_kind,score_reason,updated_at)
            SELECT 'score-'||i||'-'||n, 'provider_key_pool', CASE WHEN i=1 THEN '{first}' ELSE '{second}' END,
                   'provider_api_key', 'bulk-key-'||n, 'account', 'account', '{{}}'::jsonb, 1
            FROM generate_series(1,2) i CROSS JOIN generate_series(1,7) n;
        """)
        scores = f"/api/admin/pool/{first}/scores?page_size=4&page="
        pages = [self.admin.get(scores + str(i)) for i in range(1, 4)]
        self.assertEqual([len(r["items"]) for r in pages], [4, 3, 0])
        self.assertEqual([r["pagination"]["has_more"] for r in pages], [True, False, False])
        self.assertEqual([r["pagination"]["offset"] for r in pages], [0, 4, 8])
        self.assertCountEqual([item["member_id"] for r in pages for item in r["items"]], ids)
        self.audit.post(path, {"ids": ids}, 403)
        self.admin.post(path, {"ids": ids * 15}, 400)
        self.assertEqual(self.admin.post(path, {"ids": []})["batch"]["total"], 0)
        deleted = self.admin.post(pool, {"key_ids": [ids[0], ids[6]], "action": "delete"})
        self.assertEqual(deleted["affected"], 1)
        self.assertEqual(deleted["batch"]["skipped"], 1)
        self.assertEqual([key["id"] for key in self.admin.get(keys.format(second))], [ids[6]])
        result = self.admin.post(path, {"ids": ["missing", ids[1], ids[1], ids[6]]})
        self.assertEqual(result["batch"], {"total": 4, "succeeded": 2, "failed": 1, "skipped": 1, "uncertain": 0})
        self.assertEqual([r["id"] for r in result["failed"]], ["missing"])
        with ThreadPoolExecutor(max_workers=2) as workers:
            requests = list(workers.map(lambda selected: self.admin.post(path, {"ids": selected}),
                                        (ids[2:6], ids[2:6][::-1])))
        self.assertEqual(sum(r["success_count"] for r in requests), 4)
        self.assertEqual(sum(r["failed_count"] for r in requests), 4)
        for provider_id in (first, second):
            self.assertEqual(self.admin.get(keys.format(provider_id)), [])
        # Verify paired identities. The extra cross-pool score rows are synthetic
        # and must survive deletion of a key with the same ID in the other pool.
        self.seed_database(f"""
            DO $$ BEGIN
                IF (SELECT count(*) FROM pool_member_scores WHERE pool_id IN ('{first}','{second}')) <> 7
                   OR EXISTS (SELECT FROM pool_member_scores WHERE pool_id='{first}' AND member_id <> 'bulk-key-7')
                   OR EXISTS (SELECT FROM pool_member_scores WHERE pool_id='{second}' AND member_id = 'bulk-key-7')
                THEN RAISE EXCEPTION 'Incorrect score selection'; END IF;
            END $$;
        """)

    def test_model_directory_cache_and_failover(self):
        with local_provider_api() as (url, events):
            providers = "/api/admin/providers/"
            pid = self.admin.post(providers, {
                "name": "Local model fixture", "provider_type": "custom", "is_active": True,
            }, (200, 201))["id"]
            self.addCleanup(self.admin.request, "DELETE", providers + pid, expect=(200, 202, 204))
            path = "/api/admin/endpoints/providers/" + pid
            endpoint = self.admin.post(path + "/endpoints", {
                "provider_id": pid, "api_format": "openai:chat", "base_url": url, "is_active": True,
            }, (200, 201))
            keys = [self.admin.post(path + "/keys", {
                "name": name, "api_formats": ["openai:chat"], "auth_type": "api_key",
                "api_key": secrets.token_urlsafe(24), "is_active": True,
            }, (200, 201))["id"] for name in ("Primary", "Secondary")]
            query = "/api/admin/provider-query/"
            directory = {"provider_id": pid, "api_key_id": keys[0]}
            for from_cache in (False, True):
                response = self.admin.post(query + "models", directory)
                self.assertTrue(response["success"])
                self.assertEqual(response["data"]["from_cache"], from_cache)
                self.assertEqual([row["id"] for row in response["data"]["models"]], ["local-run"])
            self.assertEqual(events.count(("GET", "/models")), 1)
            probe = {
                "provider_id": pid, "mode": "direct", "model_name": "local-run", "endpoint_id": endpoint["id"],
                "api_format": "openai:chat", "message": "fixture",
            }
            direct = self.admin.post(query + "test-model", {**probe, "api_key_id": keys[0]})
            self.assertTrue(direct["success"])
            self.assertEqual(direct["total_attempts"], 1)
            multi = {**probe, "api_key_ids": keys, "failover_models": ["local-run", "backup-run"]}
            answer = self.admin.post(query + "test-model-failover", multi)
            self.assertTrue(answer["success"])
            self.assertEqual(answer["total_attempts"], 2)
            self.assertEqual([row["status"] for row in answer["attempts"]], ["failed", "success"])
            self.assertEqual(events.count(("POST", "/chat/completions")), 3)

    def compatibility_counts(self):
        text = self.admin.get("/_gateway/metrics")
        family = "aether_gateway_console_compatibility_requests_total"
        rows = [line for line in text.splitlines() if family in line and not line.startswith("#")]
        for kind in ("HELP", "TYPE"):
            headers = [line for line in text.splitlines() if line.startswith(f"# {kind} {family} ")]
            self.assertEqual(len(headers), int(bool(rows)))
        counts = {}
        for row in rows:
            match = re.fullmatch(family + r'\{action="([a-z_]+)"\} (\d+)', row)
            self.assertIsNotNone(match, "Expected one fixed action label without request parameters")
            action, value = match.groups()
            self.assertNotIn(action, counts)
            self.assertGreater(int(value), 0)
            counts[action] = int(value)
        return counts

    def check_compatibility_metrics(self):
        # The joint verifier runs this only after exercising every retained route.
        coverage = Client.coverage
        retained = coverage.gateway - coverage.current - {"GET /_gateway/metrics"}
        self.assertEqual(len(self.compatibility_counts()), len(retained))

    def test_provider_operations_with_local_upstream(self):
        provider = self.local_provider("Loopback operations")
        base = "/api/admin/provider-ops"
        prefix = base + "/providers/" + provider
        batch = base + "/batch/balance"
        followup = batch + "?refresh_cached=false"

        before_calls = self.compatibility_counts()
        self.audit.post(prefix + "/connect", {}, 403)
        self.assertEqual(self.compatibility_counts(), before_calls)
        self.assertIn("verify", self.admin.post(prefix + "/connect", {}, 400)["detail"])
        self.admin.post(batch + "?refresh_cached=invalid", [provider], 400)
        self.admin.post(batch, [provider, 12], 400)
        self.assertEqual(self.admin.post(batch, []), {})
        with local_provider_api() as (url, events):
            config = {
                "architecture_id": "generic_api", "base_url": url,
                "connector": {
                    "auth_type": "api_key", "credentials": {"api_key": secrets.token_urlsafe(24)},
                },
                "actions": {"checkin": {"enabled": True}, "query_balance": {"enabled": True}},
            }
            self.assertTrue(self.admin.post(prefix + "/verify", config)["success"])
            self.assertTrue(self.admin.request("PUT", prefix + "/config", config)["success"])
            balance = prefix + "/balance"
            self.audit.get(balance, 403)
            self.audit.post(batch, [provider], 403)
            self.audit.post(prefix + "/checkin", expect=403)
            self.assertEqual(events, [("GET", "/api/user/self")])
            # Fetch once synchronously, then read the same result without
            # inadvertently scheduling another background refresh on a hit.
            first = self.admin.get(balance + "?refresh=false")
            self.assertEqual(first["status"], "success")
            self.assertEqual((first["data"]["total_available"], first["data"]["total_used"]), (5, 2))
            self.assertEqual(events.count(("GET", "/api/user/balance")), 1)
            before = events.copy()
            self.assertEqual(self.admin.get(balance + "?refresh=false")["data"]["total_available"], 5)
            for ids in ([provider, "missing", provider], {"provider_ids": ["missing", " " + provider]}):
                cached = self.admin.post(followup, ids)
                self.assertEqual(set(cached), {provider, "missing"})
                self.assertEqual(cached[provider]["data"]["total_available"], 5)
                self.assertEqual(cached["missing"]["status"], "not_configured")
            self.assertEqual(events, before)
            self.assertEqual(self.admin.post(balance)["status"], "success")
            self.assertEqual(self.admin.post(prefix + "/checkin")["status"], "success")
            action = self.admin.post(prefix + "/actions/query_balance", {})
            self.assertEqual((action["status"], action["data"]["total_available"]), ("success", 5))
            self.assertEqual(events.count(("GET", "/api/user/balance")), 3)
            # Legacy stateless connector has no persistent session to open.
            self.admin.post(prefix + "/connect", {}, 400)
            self.assertTrue(self.admin.post(prefix + "/disconnect")["success"])
            after_calls = self.compatibility_counts()
            for action, delta in {"connect_provider": 2, "disconnect_provider": 1,
                                  "get_provider_balance": 2, "refresh_provider_balance": 1,
                                  "provider_checkin": 1, "execute_provider_action": 1}.items():
                self.assertEqual(after_calls.get(action), before_calls.get(action, 0) + delta, action)
            self.assertNotIn("verify_provider", after_calls)
            self.assertNotIn("batch_balance", after_calls)
            self.assertTrue(self.admin.request("DELETE", prefix + "/config")["success"])
            self.assertEqual(self.admin.get(balance)["status"], "not_configured")

    def test_first_provider_operations_configuration(self):
        # The provider is disabled. Save and read settings locally, without
        # asking the gateway to connect to or verify an external service.
        provider = self.local_provider("Configuration sample")
        prefix = "/api/admin/provider-ops/providers/" + provider
        config = prefix + "/config"
        status = prefix + "/status"
        sample = secrets.token_urlsafe(24)
        connector = {"auth_type": "api_key", "config": {}, "credentials": {"api_key": sample}}
        draft = {
            "architecture_id": "new_api", "base_url": "https://provider.example.test",
            "connector": connector, "actions": {}, "schedule": {},
        }
        self.assertFalse(self.admin.get(status)["is_configured"])
        self.audit.request("PUT", config, draft, 403)
        self.assertTrue(self.admin.request("PUT", config, draft)["success"])
        saved = self.admin.get(config)
        self.assertTrue(self.admin.get(status)["is_configured"])
        self.assertEqual(saved["architecture_id"], draft["architecture_id"])
        self.assertEqual(saved["base_url"].rstrip("/"), draft["base_url"])
        self.assertTrue(saved["connector"]["credentials"]["api_key"])
        self.assertFalse(sample in json.dumps(saved))
        # Reuse the same settings, then confirm that the original destination
        # survives a rejected address change.
        edit = {**draft, "connector": {**connector, "credentials": {}}}
        del edit["base_url"]
        self.assertTrue(self.admin.request("PUT", config, edit)["success"])
        self.admin.request("PUT", config, {**edit, "base_url": "https://other.example.test"}, 400)
        self.assertEqual(self.admin.get(config)["base_url"], saved["base_url"])
        self.assertTrue(self.admin.request("DELETE", config)["success"])
        self.assertFalse(self.admin.get(status)["is_configured"])
        self.assertTrue(self.admin.request("PUT", config, draft)["success"])

    def test_local_provider_expense(self):
        provider = self.local_provider("Expense fixture")
        path = "/api/admin/billing/provider-expenses"
        data = {
            "client_request_id": uuid.uuid4().hex,
            "provider_id": provider,
            "kind": "other",
            "amount": "3.25",
            "currency": "USD",
            "paid_at": datetime.now(timezone.utc).isoformat(),
        }
        entry = self.admin.post(path, data, (200, 201))["item"]
        self.assertEqual(self.admin.post(path, data, (200, 201))["item"]["id"], entry["id"])
        self.assertEqual([row["id"] for row in self.audit.get(path)["items"]], [entry["id"]])
        voided = self.admin.post(path + "/" + entry["id"] + "/void", {})["item"]
        self.assertEqual(voided["status"], "void")

    def seed_database(self, sql):
        docker(
            "exec",
            "-i",
            self.pg,
            "psql",
            "-tAX",
            "-v",
            "ON_ERROR_STOP=1",
            "-U",
            "postgres",
            "-d",
            "aether_test",
            data=sql,
        )

    def seed_video_tasks(self):
        # Insert completed fixtures so no worker ever contacts a video provider.
        owner = str(uuid.UUID(self.first["id"]))
        other = str(uuid.UUID(self.second["id"]))
        self.seed_database(f"""
            INSERT INTO video_tasks
              (id, user_id, short_id, request_id, model, prompt, client_api_format,
               provider_api_format, status, progress_percent, created_at, updated_at)
            SELECT 'fixture-' || n, CASE WHEN n = 4 THEN '{other}' ELSE '{owner}' END,
              'shortfixture' || n, 'request-fixture-' || n, 'sample-video',
              'private-prompt-' || n, 'openai:video', 'openai:video',
              CASE WHEN n = 1 THEN 'failed' ELSE 'completed' END, 100,
              NOW() - n * INTERVAL '1 minute', NOW() - n * INTERVAL '1 minute'
            FROM generate_series(1,4) n;
        """)

    def test_personal_task_isolation_and_pagination(self):
        self.seed_video_tasks()
        path = "/api/users/me/tasks"
        first = self.user.get(path + "?page_size=2")
        self.assertIn("no-store", self.user.last_headers["Cache-Control"])
        last = self.user.get(path + "?page=2&page_size=2")
        self.assertTrue(first["has_more"])
        self.assertFalse(last["has_more"])
        self.assertEqual(first["pagination"], {"total": None, "limit": 2, "offset": 0, "has_more": True})
        self.assertEqual(last["pagination"], {"total": None, "limit": 2, "offset": 2, "has_more": False})
        self.assertEqual(
            [row["id"] for row in first["items"] + last["items"]], ["fixture-1", "fixture-2", "fixture-3"]
        )
        for row in first["items"] + last["items"]:
            self.assertFalse({"prompt", "user_id", "video_url", "request_id"}.intersection(row))
        done = self.user.get(path + "?status=completed&model=sample-video")
        self.assertEqual(len(done["items"]), 2)
        detail = self.user.get(path + "/fixture-2")
        self.assertEqual(detail["prompt"], "private-prompt-2")
        self.assertFalse(detail["has_video"])
        self.assertFalse({"video_url", "original_request_body", "api_key_id"}.intersection(detail))
        self.user.get(path + "/fixture-2/video", 404)
        self.other.get(path + "/fixture-2/video", 404)
        video = "/api/admin/video-tasks/"
        self.user.get(video + "fixture-2/video", 401)
        self.assertEqual(self.admin.get(video + "missing/video", 404)["detail"], "Video task not found")
        self.assertEqual(self.admin.get(video + "fixture-2/video", 404)["detail"], "Video not available")
        self.other.get(path + "/fixture-2", 404)
        self.user.get(path + "/fixture-4", 404)
        self.assertEqual([row["id"] for row in self.other.get(path)["items"]], ["fixture-4"])
        self.user.get(path + "?status=unknown", 400)

    def seed_affinities(self):
        epoch = int(time.time())
        commands = []
        for i in range(110):
            value = {
                "provider_id": "beta" if i >= 100 else "alpha",
                "endpoint_id": "test-endpoint",
                "key_id": "fixture-key",
                "expire_at": epoch + 1800 if i < 107 else epoch - 20,
                "created_at": epoch - 300,
                "request_count": i,
            }
            commands.append(
                f"SET cache_affinity:fixture-{i:03}:openai:sample '{json.dumps(value)}' EX 3600"
            )
        for key in ["model:id:fixture", "global_model:name:fixture", "model:provider_global:hits:one"]:
            commands.append(f"SET {key} 1 EX 3600")
        docker("exec", "-i", self.redis, "redis-cli", "-e", data="\n".join(commands) + "\n")

    def test_cache_inventory_and_page_boundaries(self):
        self.seed_affinities()
        cache = "/api/admin/monitoring/cache/"
        page = self.admin.get(
            cache + "affinities?active_only=true&include_summary=true&limit=10&offset=100"
        )["data"]
        self.assertEqual(page["meta"], {"total": 107, "count": 7, "offset": 100, "limit": 10})
        self.assertEqual(
            [row["affinity_key"] for row in page["items"]], [f"fixture-{i:03}" for i in range(100, 107)]
        )
        self.assertIn("config", page)
        self.assertEqual(page["stats"]["total_affinities"], 107)
        search = self.admin.get(cache + "affinities?keyword=beta&active_only=true&include_summary=true")[
            "data"
        ]
        self.assertEqual(search["meta"]["total"], 7)
        self.assertEqual(search["stats"]["total_affinities"], 107)
        legacy = self.admin.get(cache + "affinities")["data"]
        self.assertEqual(legacy["meta"]["total"], 110)
        self.assertNotIn("stats", legacy)
        inventory = self.admin.get(cache + "redis-keys?include_model_mapping=true")["data"]
        mapping = self.admin.get(cache + "model-mapping/stats")["data"]
        self.assertEqual(inventory["model_mapping"], mapping)
        self.assertEqual(mapping["total_keys"], 2)
        self.assertNotIn("model_mapping", self.admin.get(cache + "redis-keys")["data"])

        self.audit.request("DELETE", cache + "providers/beta", expect=403)
        deleted = self.admin.request("DELETE", cache + "providers/beta")
        self.assertEqual(deleted["deleted_affinities"], 10)
        self.assertEqual(deleted["provider_id"], "beta")
        remaining = self.admin.get(cache + "affinities?include_summary=true")["data"]
        self.assertEqual(remaining["meta"]["total"], 100)
        self.assertEqual(remaining["stats"]["total_affinities"], 100)
        single = cache + "affinity/fixture-000/test-endpoint/sample/openai"
        self.admin.request("DELETE", single)
        self.admin.request("DELETE", single, expect=404)
        flushed = self.admin.request("DELETE", cache.rstrip("/"))
        self.assertEqual(flushed["deleted_affinities"], 99)
        self.assertEqual(self.admin.get(cache + "affinities")["data"]["meta"]["total"], 0)
        self.assertEqual(self.admin.get(cache + "model-mapping/stats")["data"]["total_keys"], 2)

        # Category and mapping invalidations must leave unrelated entries intact.
        insert = [
            "upstream_models:temporary",
            "model:provider_global:alpha:sample",
            "model:provider_global:hits:alpha:sample",
            "model:provider_global:beta:sample",
        ]
        docker("exec", "-i", self.redis, "redis-cli", "-e",
               data="".join(f"SET {key} 1 EX 3600\n" for key in insert))
        category = cache + "redis-keys/upstream_models"
        self.audit.request("DELETE", category, expect=403)
        self.assertEqual(self.admin.request("DELETE", category)["deleted_count"], 1)
        model = cache + "model-mapping"
        stats = model + "/stats"
        self.assertEqual(self.admin.get(stats)["data"]["total_keys"], 4)
        self.admin.request("DELETE", model + "/provider/alpha/sample")
        self.assertEqual(self.admin.get(stats)["data"]["total_keys"], 3)
        self.assertEqual(docker("exec", self.redis, "redis-cli", "EXISTS", insert[2]), "0")
        self.assertEqual(docker("exec", self.redis, "redis-cli", "EXISTS", insert[3]), "1")
        self.admin.request("DELETE", model + "/fixture")
        self.assertEqual(self.admin.get(stats)["data"]["total_keys"], 2)
        self.admin.request("DELETE", model)
        self.assertEqual(self.admin.get(stats)["data"]["total_keys"], 0)

        name = "team/chat?01"
        exact = "global_model:name:" + name
        other = "global_model:name:team/chat201"
        docker("exec", "-i", self.redis, "redis-cli", "-e",
               data=f"SET {exact} 1 EX 3600\nSET {other} 1 EX 3600\n")
        url = model + "/" + quote(name, safe="")
        deleted = self.admin.request("DELETE", url)
        self.assertEqual(deleted["model_name"], name)
        self.assertEqual(deleted["deleted_keys"], [exact])
        self.assertEqual(self.admin.request("DELETE", url)["deleted_keys"], [])
        self.assertEqual(docker("exec", self.redis, "redis-cli", "EXISTS", other), "1")

    def test_cache_affinity_identifiers_and_owner_scope(self):
        cache = "/api/admin/monitoring/cache/"
        email = "cache+alias@example.test"
        owner = self.admin.post("/api/admin/users", {
            "username": "cacheowner", "email": email, "password": password()
        }, (200, 201))
        key = self.admin.post("/api/admin/users/" + owner["id"] + "/api-keys",
                              {"name": "cache key"}, (200, 201))["id"]
        raw_keys = [f"cache_affinity:{item}:openai:sample" for item in (key, "unrelated-key")]
        now = int(time.time())
        payload = json.dumps({
            "provider_id": "test", "endpoint_id": "ep", "key_id": "test-upstream",
            "created_at": now, "expire_at": now + 900, "request_count": 1,
        })
        docker("exec", "-i", self.redis, "redis-cli", "-e",
               data="".join(f"SET {item} '{payload}' EX 900\n" for item in raw_keys))
        for identifier in [owner["username"], email, owner["id"], key]:
            lookup = self.admin.get(cache + "affinity/" + quote(identifier, safe=""))
            self.assertEqual(lookup["user_info"]["user_id"], owner["id"])
            self.assertEqual(len(lookup["affinities"]), 1)
        page = self.admin.get(cache + "affinities?keyword=" + owner["id"])["data"]
        self.assertEqual(page["matched_user_id"], owner["id"])
        self.assertEqual([row["affinity_key"] for row in page["items"]], [key])
        target = cache + "users/" + owner["id"]
        self.audit.request("DELETE", target, expect=403)
        self.assertEqual(self.admin.request("DELETE", target)["status"], "ok")
        self.assertEqual(self.admin.get(cache + "affinity/" + key)["affinities"], [])
        self.assertEqual(docker("exec", self.redis, "redis-cli", "EXISTS", raw_keys[1]), "1")
        docker("exec", self.redis, "redis-cli", "DEL", raw_keys[1])

    def test_cleanup_preserves_administrator_accounts(self):
        # Maintenance gets its own fresh gateway, independent even of the other
        # console fixtures. Never accept an address or account from the caller.
        with isolated_gateway() as (base, secret, _, _):
            admin, auditor = Client(base), Client(base)
            admin.login(ADMIN, secret)
            audit_password = password()
            users = "/api/admin/users"
            audit_id = admin.post(users, {
                "username": "reviewer", "password": audit_password, "role": "audit_admin",
            }, (200, 201))["id"]
            member_id = admin.post(users, {
                "username": "regular", "password": password(), "role": "user",
            }, (200, 201))["id"]
            auditor.login("reviewer", audit_password)
            keys = users + "/" + audit_id + "/api-keys"
            audit_key = admin.post(keys, {"name": "reviewer-key"}, (200, 201))
            prefs = "/api/users/me/preferences"
            auditor.request("PUT", prefs, {"language": "en-US", "timezone": "UTC", "theme": "dark"})
            root = "/api/admin/system/"
            manual = {"mode": "older_than_days", "older_than_days": 30, "targets": ["detail_body"]}
            paths = ["cleanup/usage/manual"] + ["purge/" + target for target in (
                "request-bodies", "request-bodies/task", "stats", "usage", "audit-logs", "config", "users",
            )]
            for path in paths:
                body = manual if path == "cleanup/usage/manual" else None
                auditor.post(root + path, body, 403)
                task = admin.post(root + path, body)["task"]
                for _ in range(100):
                    runs = admin.get(root + "cleanup/runs")["items"]
                    current = next((row for row in runs if row["id"] == task["id"]), None)
                    if current and current["status"] != "processing":
                        self.assertEqual(current["status"], "completed", path)
                        break
                    time.sleep(0.1)
                else:
                    self.fail(f"Timed out waiting for {path}")
            admin.get(users + "/" + member_id, 404)
            self.assertEqual(admin.get("/api/users/me")["role"], "admin")
            self.assertEqual(auditor.get("/api/users/me")["id"], audit_id)
            self.assertEqual(auditor.get(prefs)["theme"], "dark")
            self.assertIn(audit_key["id"], {item["id"] for item in admin.get(keys)["api_keys"]})
            self.assertEqual(Client(base).login(ADMIN, secret)["role"], "admin")
            self.assertEqual(Client(base).login("reviewer", audit_password)["role"], "audit_admin")

    def test_task_trigger_and_cancellation(self):
        tasks = "/api/admin/tasks/"
        trigger = tasks + "admin.provider.delete/trigger"
        for invalid in ({}, {"provider_id": " "}, {"provider_id": 123}):
            self.admin.post(trigger, invalid, 400)
        self.admin.post(trigger, {"provider_id": "missing-provider"}, 404)
        providers = "/api/admin/providers/"
        provider = self.admin.post(providers, {
            "name": "On-demand task fixture", "provider_type": "custom", "is_active": False,
        }, (200, 201))["id"]
        self.audit.post(trigger, {"provider_id": provider}, 403)
        queued = self.admin.post(trigger, {"provider_id": provider})
        self.assertEqual(queued["status"], "queued")
        path = tasks + queued["run_id"]
        for _ in range(100):
            detail = self.admin.get(path)
            if detail["status"] in ("succeeded", "failed", "cancelled", "skipped"):
                break
            time.sleep(0.1)
        self.assertEqual(detail["status"], "succeeded")
        self.assertEqual(detail["created_by"], "admin")
        self.admin.post(path + "/cancel", expect=409)
        self.assertFalse(self.admin.get(path)["cancel_requested"])
        self.admin.post(tasks + "not-found/cancel", expect=404)

        # A run with no worker is deterministic even if a real job would
        # normally finish immediately. Verify a request, not worker shutdown.
        self.seed_database("""
            INSERT INTO background_task_runs
              (id, task_key, kind, "trigger", status, created_by, created_at_unix_secs, updated_at_unix_secs)
            VALUES ('fixture:run', 'local-job', 'on_demand', 'manual', 'running', 'admin', 101, 102);
        """)
        path = tasks + "fixture%3Arun"
        self.audit.post(path + "/cancel", expect=403)
        self.assertFalse(self.admin.get(path)["cancel_requested"])
        editor, _ = self.create_account("taskeditor", "admin")
        with ThreadPoolExecutor(max_workers=2) as pool:
            requests = list(pool.map(lambda c: c.post(path + "/cancel"), (self.admin, editor)))
        self.assertEqual([row["status"] for row in requests], ["cancel_requested"] * 2)
        self.assertEqual(self.admin.post(path + "/cancel")["status"], "cancel_requested")
        self.assertTrue(self.admin.get(path)["cancel_requested"])
        events = self.admin.get(path + "/events")["items"]
        self.assertEqual([event["event_type"] for event in events], ["cancel_requested"])

    def test_task_paging_summary_and_details(self):
        # Ties are intentional. Generated scheduler runs can change during a read.
        self.seed_database("""
            INSERT INTO background_task_runs
              (id, task_key, kind, "trigger", status, created_at_unix_secs, updated_at_unix_secs,
               payload_json, result_json, error_message)
            SELECT 'verification:' || n, 'verification.paginate', 'on_demand', 'manual', 'failed',
              EXTRACT(EPOCH FROM NOW())::bigint, EXTRACT(EPOCH FROM NOW())::bigint,
              '{"request":"example"}', '{"outcome":"example"}', 'test failure'
            FROM generate_series(1,5) n;
            INSERT INTO background_task_events (id, run_id, event_type, message, payload_json, created_at_unix_secs)
            SELECT 'verify-event-' || n, 'verification:1', 'running', 'progress ' || n,
                   jsonb_build_object('total', n, 'test_progress', n),
                   EXTRACT(EPOCH FROM NOW())::bigint
            FROM generate_series(1,4) n;
        """)
        tasks = "/api/admin/tasks"
        events = tasks + "/verification%3A1/events?page_size=2&page="
        self.audit.get(events + "1", 403)
        self.audit.get(events + "1&include_payload=false", 403)
        self.audit.get(tasks + "/verification%3A1", 403)
        self.admin.get(events + "1&include_payload=invalid", 400)
        self.assertEqual(self.admin.get(events + "1")["items"][0]["payload"], {"total": 1})
        pages = [self.admin.get(events + str(page) + "&include_payload=false") for page in (1, 2, 3)]
        self.assertTrue(all("payload" not in event for page in pages for event in page["items"]))
        self.assertEqual([len(page["items"]) for page in pages], [2, 2, 0])
        self.assertEqual([page["pagination"]["has_more"] for page in pages], [True, False, False])
        self.assertEqual([event["id"] for page in pages for event in page["items"]],
                         [f"verify-event-{i}" for i in range(1, 5)])
        self.assertTrue(all(page["pagination"]["total"] is None for page in pages))
        query = tasks + "?task_key=verification.paginate&page_size=2&include_definitions=false&page="
        results = [self.admin.get(query + str(page)) for page in (1, 2, 3, 4)]
        self.assertEqual([len(page["items"]) for page in results], [2, 2, 1, 0])
        self.assertEqual([page["total"] for page in results], [5] * 4)
        self.assertEqual([page["pagination"]["offset"] for page in results], [0, 2, 4, 6])
        self.assertEqual([page["pagination"]["has_more"] for page in results], [True, True, False, False])
        rows = [item for page in results for item in page["items"]]
        self.assertEqual([item["id"] for item in rows], [f"verification:{i}" for i in range(5, 0, -1)])
        for row in rows:
            self.assertTrue(row["has_payload"] and row["has_result"] and row["has_error"])
            self.assertFalse({"payload", "result", "error_message"}.intersection(row))
        self.assertEqual(self.audit.get(query + "2")["items"], results[1]["items"])

        old = self.admin.get(tasks + "?page_size=2")
        self.assertNotIn("stats", old)
        self.assertIn("definitions", old)
        combined = self.admin.get(tasks + "?page_size=3&include_stats=true&include_definitions=false")
        self.assertNotIn("definitions", combined)
        stats = combined["stats"]
        self.assertEqual(sum(stats["by_status"].values()), stats["total"])
        self.assertEqual(sum(stats["by_kind"].values()), stats["total"])
        self.assertGreater(combined["total"], 3)
        for item in combined["items"]:
            self.assertFalse({"payload", "result", "error_message"}.intersection(item))
        empty = self.admin.get(tasks + "?task_key=no-such-task&include_stats=true")
        self.assertEqual(empty["total"], 0)
        self.assertGreater(empty["stats"]["total"], 0)
        item = self.admin.get(tasks + "?task_key=video.task.poller")["items"][0]
        for run_id in (item["id"], quote(item["id"], safe="")):
            path = tasks + "/" + run_id
            self.assertEqual(self.admin.get(path)["id"], item["id"])
            self.assertIn("items", self.admin.get(path + "/events"))
        self.admin.get(tasks + "?status=invalid", 400)
        self.admin.get(tasks + "?kind=invalid", 400)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    if sys.argv[1:] == ["--pull-images"]:
        for name in ("postgres", "redis"):
            subprocess.run(["docker", "pull", service_image(name)], check=True, timeout=600)
        sys.exit(0)
    if "--api-coverage" in sys.argv:
        sys.argv.remove("--api-coverage")
        Client.coverage = ApiCoverage()
    try:
        result = unittest.main(verbosity=2, exit=False).result
        if not result.wasSuccessful():
            sys.exit(1)
        if Client.coverage:
            Client.coverage.report()
    finally:
        # unittest skips its class cleanup on an interrupted test.
        ConsoleChecks.doClassCleanups()
