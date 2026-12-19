"""Exercise a disposable native plugin host with the Rust gateway and a local upstream.

From Aether, run python3.11 -I tools/verify_provider_plugins.py. Use --local-fixture
for the bundled loopback worker in place of the Gemini checkout. No application
configuration, production credentials, or real provider requests are required.
"""

from __future__ import annotations

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import threading
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[1]


class GeminiFixture(BaseHTTPRequestHandler):
    def do_CONNECT(self):
        self.send_error(503, "offline test host")

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", "0"))))
        if (self.headers.get("x-goog-api-key") != "test-key" or self.headers.get("x-aether-plugin-token")
                or not body.get("contents") or not self.path.startswith("/v1beta/models/model-a:")):
            self.send_error(400, "unexpected account, model or payload")
            return
        self.server.seen.append(self.path)
        result = {"candidates": [{"content": {"role": "model", "parts": [{"text": "plugin reply"}]},
                                  "finishReason": "STOP", "index": 0}],
                  "usageMetadata": {"promptTokenCount": 3, "candidatesTokenCount": 2, "totalTokenCount": 5}}
        self.send_response(200)
        if self.path.endswith(":generateContent"):
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(json.dumps(result).encode())
        elif self.path.endswith(":streamGenerateContent?alt=sse"):
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            first = {"candidates": [{"content": {"role": "model", "parts": [{"text": "first"}]}, "index": 0}]}
            self.wfile.write(("data: " + json.dumps(first) + "\n\n").encode())
            self.wfile.flush()
            # Hold this request until the host actually switches workers.
            if "client question" in str(body):
                for _ in range(600):
                    if json.loads(self.server.active.read_text()).get("gemini") == "1.1.0":
                        self.server.switched = True
                        break
                    time.sleep(0.025)
            self.wfile.write(("data: " + json.dumps(result) + "\n\n").encode())
        else:
            raise ValueError("unexpected Gemini action")


def run(*args, cwd=ROOT, **kwargs):
    return subprocess.run(args, cwd=cwd, check=True, **kwargs)


@contextmanager
def fixture(work: Path, center: Path, plugin: Path | None, *, console_only=False):
    host = work / "host"
    pack = work / "pack"
    if console_only:
        run("go", "test", "-c", "-o", host, "./host", cwd=center)
    else:
        run("go", "build", "-o", host, "./host", cwd=center)
    run("go", "build", "-o", pack, "./cmd/plugin-bundle", cwd=center)
    state, staging = work / "state", work / "staging"
    with ThreadingHTTPServer(("127.0.0.1", 0), GeminiFixture) as upstream:
        upstream.active = state / "active.json"
        upstream.seen, upstream.switched = [], False
        worker = work / "worker"
        if plugin is None:
            run("go", "build", "-ldflags", f"-X main.fixturePort={upstream.server_port}",
                "-o", worker, "./testdata/gemini-relay", cwd=center)
        else:
            # Only a temporary build can contact the test server. The actual
            # plugin keeps its upstream fixed and accepts no override from AE.
            src = (plugin / "main.go").read_text()
            marker = 'const upstreamURL = "https://generativelanguage.googleapis.com"'
            if src.count(marker) != 1:
                raise SystemExit("Gemini fixture upstream marker missing")
            address = f"http://127.0.0.1:{upstream.server_port}"
            (work / "main.go").write_text(src.replace(marker, f'const upstreamURL = "{address}"'))
            run("go", "build", "-o", worker, work / "main.go", cwd=work)
        pub = run(pack, "keygen", work / "fixture.seed", cwd=work, capture_output=True, text=True).stdout.strip()
        for version in ("1.0.0", "1.1.0", "2.0.0"):
            native = "openai:chat" if version == "2.0.0" else "gemini:generate_content"
            run(pack, "pack", "-id", "gemini", "-provider-type", "custom", "-version", version,
                "-formats", native, "-bin", worker, "-key", work / "fixture.seed", "-staging", staging, cwd=work,
                stdout=subprocess.DEVNULL if console_only else None)
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            address = f"127.0.0.1:{listener.getsockname()[1]}"
        thread = threading.Thread(target=upstream.serve_forever, daemon=True)
        thread.start()
        base = "http://" + address
        env = {"AETHER_PLUGIN_STATE": str(state), "AETHER_PLUGIN_STAGING": str(staging),
               "AETHER_PLUGIN_PUBLIC_KEY": pub, "AETHER_PROVIDER_PLUGIN_TOKEN": "ae-integration-fixture",
               "AETHER_PLUGIN_LISTEN": address}
        command = [host]
        if console_only:
            env["AETHER_TEST_CONSOLE_HOST"] = "1"
            env["HTTPS_PROXY"] = f"http://127.0.0.1:{upstream.server_port}"
            command.append("-test.run=^TestConsoleFixtureHost$")
        with subprocess.Popen(command, cwd=work, env=env, stdout=subprocess.DEVNULL if console_only else None) as server:
            try:
                for _ in range(100):
                    if server.poll() is not None:
                        raise RuntimeError("plugin host exited during startup")
                    try:
                        with urllib.request.urlopen(base + "/healthz", timeout=1) as response:
                            if response.status == 200:
                                break
                    except OSError:
                        time.sleep(0.05)
                else:
                    raise RuntimeError("plugin host did not become ready")
                yield base
                if not console_only and (not upstream.switched or len(upstream.seen) < 3):
                    raise RuntimeError("missing model test, public request or in-flight activation")
                if (state / "bundles" / "gemini").exists():
                    raise RuntimeError("uninstall left a live worker directory")
            finally:
                server.send_signal(signal.SIGINT)
                try:
                    server.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait()
                upstream.shutdown()
                thread.join(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--center", type=Path, default=ROOT / "plugins" / "runtime",
                        help="Plugin host module (default: Aether/plugins/runtime)")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--plugin", type=Path, default=ROOT.parent / "aether-plugin-gemini",
                        help="Gemini plugin source (default: ../aether-plugin-gemini)")
    source.add_argument("--local-fixture", action="store_true",
                        help="Check the gateway and host with the bundled loopback test worker")
    args = parser.parse_args()
    if not (args.center / "host" / "main.go").is_file():
        parser.error(f"Plugin host not found in {args.center}. Use --center to select the host module.")
    plugin = None if args.local_fixture else args.plugin.resolve()
    if plugin is None:
        print("Using the local test worker. The standalone Gemini plugin is not under test.", flush=True)
    elif not (plugin / "main.go").is_file():
        parser.error(f"Gemini plugin not found in {args.plugin}. Use --plugin for its checkout or --local-fixture for host tests.")
    if plugin is not None:
        os.environ.setdefault("GOTOOLCHAIN", "go1.26.8")
    with tempfile.TemporaryDirectory(prefix="ae-provider-e2e-") as directory:
        with fixture(Path(directory), args.center.resolve(), plugin) as base:
            run("cargo", "test", "--locked", "-p", "aether-gateway", "--lib", "--",
                "--ignored", "provider_plugin_native_lifecycle", "--test-threads=1", "--nocapture",
                env=dict(os.environ, AE_DISPOSABLE_PLUGIN_HOST=base, RUST_MIN_STACK="33554432"))
    print("Verified install, activation, native endpoints, model test, Claude SSE conversion, rollback and uninstall.")


if __name__ == "__main__":
    main()
