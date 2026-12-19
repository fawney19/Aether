"""Exercise optional console integrations entirely on loopback.

Run with make verify-console-services. Uses the checked-in Go fixture worker,
a temporary VS Codex data directory and the same disposable DB as verify-console.
No installed plugins, devices or credentials from the developer are used.
"""

import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import runpy
import secrets
import signal
import shutil
import subprocess
import tempfile
import time
import unittest

TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parent
console = runpy.run_path(str(TOOLS / "verify_console.py"))
plugins = runpy.run_path(str(TOOLS / "verify_provider_plugins.py"))
Client = console["Client"]


@contextmanager
def codex_sidecar(work):
    source = ROOT / "aether-vscodex"
    node = work / "sidecar"
    node.mkdir()
    for file in ("package.json", "package-lock.json"):
        shutil.copy2(source / file, node / file)
    subprocess.run(
        ["npm", "ci", "--ignore-scripts", "--prefer-offline", "--no-audit", "--no-fund"],
        cwd=node, check=True, stdout=subprocess.DEVNULL,
    )
    port = console["port"]()
    url = f"http://127.0.0.1:{port}"
    token = secrets.token_hex(32)
    env = {
        "PATH": os.environ["PATH"], "HOME": str(node),
        "NODE_PATH": str(node / "node_modules"),
        "HOST": "127.0.0.1", "PORT": str(port),
        "AETHER_VSCODEX_DATA_DIR": str(node / "data"),
        "AETHER_VSCODEX_INTERNAL_TOKEN": token,
        "AETHER_VSCODEX_PUBLIC_WS_URL": f"ws://127.0.0.1:{port}/api/vscodex/ws",
    }
    with subprocess.Popen(
        ["node", source / "cloud" / "server.js"], cwd=node, env=env,
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
    ) as server:
        try:
            opener = console["transport"]()
            for _ in range(100):
                if server.poll() is not None:
                    raise RuntimeError("VS Codex exited during startup")
                try:
                    with opener.open(url + "/healthz", timeout=1) as response:
                        if response.status == 200:
                            break
                except OSError:
                    time.sleep(0.05)
            else:
                raise RuntimeError("VS Codex did not become ready")
            yield url, token
        finally:
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()


def check_devices(admin):
    path = "/api/users/me/vscodex"
    assert admin.get(path + "/devices")["devices"] == []
    pairing = admin.post(path + "/pairings", {"name": "Local fixture"}, 201)
    assert "no-store" in admin.last_headers["Cache-Control"]
    paired = Client(admin.base).post("/api/vscodex/pair", {"code": pairing["code"], "name": "Local fixture"}, 201)
    device_id = paired["device_id"]
    devices = admin.get(path + "/devices")["devices"]
    assert len(devices) == 1 and devices[0]["id"] == device_id
    assert not {"device_token", "secret_hash", "secret_salt"} & devices[0].keys()
    ticket = admin.post(path + "/ws-tickets", {"device_id": device_id}, 201)
    assert ticket["ticket"] and "no-store" in admin.last_headers["Cache-Control"]
    admin.request("DELETE", path + "/devices/" + device_id, expect=204)
    assert admin.get(path + "/devices")["devices"] == []


def check_plugins(admin):
    path = "/api/admin/provider-plugins"
    assert admin.get(path)["plugins"] == []
    assert admin.get(path + "/repositories")["repositories"] == []
    admin.post(path + "/repositories", {}, 400)
    assert admin.get(path + "/repositories")["repositories"] == []
    catalog = admin.get(path + "/catalog?summary=true&limit=5")
    assert catalog["official_status"] == "unavailable" and catalog["warnings"]
    for version in ("1.0.0", "1.1.0"):
        admin.post(path + "/install", {"id": "gemini", "version": version}, 204)
    admin.post(path + "/gemini/activate", {"version": "1.0.0"}, 204)
    listing = admin.get(path + "?summary=true&limit=1")
    assert listing["total"] == 2 and len(listing["plugins"][0]["versions"]) == 1
    metadata = admin.get(path + "/gemini/versions/1.0.0")
    assert metadata["version"] == "1.0.0" and metadata["metadata_verified"]
    active = admin.get(path + "/gemini/capabilities")
    assert active["active_version"] == "1.0.0" and "gemini:generate_content" in active["formats"]
    assert admin.get(path + "/gemini/impact")["providers"] == []
    admin.request("DELETE", path + "/gemini/versions/1.1.0", expect=204)
    assert admin.get(path + "?summary=true&limit=1")["total"] == 1
    admin.request("DELETE", path + "/gemini", expect=204)
    assert admin.get(path)["plugins"] == []
    # Only the descriptor download uses a test transport in the Go process.
    # Registration, URL normalization and duplicate handling use the real host.
    repositories = path + "/repositories"
    url = "https://github.com/console-fixture/example"
    entry = admin.post(repositories, {"url": url + ".git"}, 201)
    assert entry["id"] == "example" and entry["url"] == url
    assert admin.post(repositories, {"url": url}) == entry
    assert admin.get(repositories)["repositories"] == [entry]


@contextmanager
def optional_gateway(*, static_dir=None):
    with tempfile.TemporaryDirectory(prefix="aether-optional-") as directory:
        work = Path(directory)
        with (
            plugins["fixture"](work, ROOT / "plugins" / "runtime", None, console_only=True) as host,
            codex_sidecar(work) as codex,
            console["isolated_gateway"](plugin_host=host, codex_service=codex, static_dir=static_dir) as (base, password, _, _),
        ):
            yield base, password


def main():
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--with-console", action="store_true",
                        help="Run the core suite too and require HTTP assertions on every gateway template")
    options = parser.parse_args()
    coverage = Client.coverage = console["ApiCoverage"]()
    if options.with_console:
        checks = console["ConsoleChecks"]
        try:
            suite = unittest.defaultTestLoader.loadTestsFromTestCase(checks)
            suite.addTest(checks("check_compatibility_metrics"))
            if not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful():
                raise SystemExit(1)
        finally:
            checks.doClassCleanups()
    with optional_gateway() as (base, password):
        admin = Client(base)
        admin.login(console["ADMIN"], password)
        try:
            check_devices(admin)
            check_plugins(admin)
        finally:
            admin.logout()
    if options.with_console:
        external = runpy.run_path(str(TOOLS / "verify_console_external.py"))
        external["run"](console)
        missing = coverage.gateway - coverage.statuses.keys()
        unverified_batches = coverage.BATCH_ROUTES - coverage.batches
        if missing or unverified_batches:
            raise AssertionError(f"Missing HTTP assertions: {sorted(missing)}; "
                                 f"missing batch assertions: {sorted(unverified_batches)}")
        discontinued = "POST /api/admin/provider-ops/providers/{param}/connect"
        if coverage.gateway - coverage.hits != {discontinued} or coverage.statuses[discontinued] != {400, 403}:
            raise AssertionError(f"Unexpected routes without success: {sorted(coverage.gateway - coverage.hits)}")
        unexpected = coverage.libtest_hits - coverage.binary_hits - external["EXTERNAL_ROUTES"]
        if unexpected:
            raise AssertionError(f"Missing normal gateway assertions: {sorted(unexpected)}")
    coverage.report()


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    main()
