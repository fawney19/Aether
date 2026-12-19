"""Run the browser against a disposable gateway serving the exact release directory."""

import json
from pathlib import Path
import runpy
import signal
import subprocess

ROOT = Path(__file__).resolve().parents[1]
FRONTEND = ROOT / "frontend"
DIST = FRONTEND / "dist"


def main():
    for entry in ("index.html", "aether-vscodex/index.html"):
        if not (DIST / entry).is_file():
            raise RuntimeError(f"Missing frontend/dist/{entry}. Run make verify-console-ui first.")
    fixtures = runpy.run_path(str(ROOT / "tools/verify_console_services.py"))
    console = fixtures["console"]
    with fixtures["optional_gateway"](static_dir=DIST) as (base, password):
        client = console["Client"](base)
        client.login(console["ADMIN"], password)
        try:
            personal = {"username": "personal", "password": console["password"]()}
            user = client.post("/api/admin/users", {
                **personal, "email": "personal@example.test", "role": "user",
            }, (200, 201))
            group = client.post("/api/admin/routing/groups", {"name": "Test policy"}, (200, 201))
            for module in ("referral", "management_tokens"):
                client.request("PUT", f"/api/admin/modules/status/{module}/enabled", {"enabled": True})
        finally:
            client.logout()
        # Disposable credentials go through stdin, never argv or a browser profile.
        subprocess.run(
            ["node", "--experimental-strip-types", "tests/console-browser.mjs"],
            cwd=FRONTEND / "react", check=True, timeout=420, text=True,
            input=json.dumps({
                "base": base,
                "admin": {"username": console["ADMIN"], "password": password},
                "personal": personal, "userId": user["id"], "groupId": group["id"],
            }),
        )


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    main()
