"""Validate Aether's official plugin descriptors using Python 3.11+."""

import base64
import binascii
from pathlib import Path
import re
import sys
import tomllib


PLUGIN_ID = re.compile(r"[a-z][a-z0-9-]{0,63}")
REPOSITORY = re.compile(
    r"https://github\.com/[A-Za-z0-9][A-Za-z0-9-]{0,38}/"
    r"[A-Za-z0-9_-][A-Za-z0-9._-]{0,99}"
)
FORMATS = {"openai:chat", "openai:responses", "claude:messages", "gemini:generate_content"}
DISPLAY_FIELDS = {"name": 256, "description": 4096, "introduction": 16 * 1024, "author": 256}
REQUIRED = {"id", "repository", "public_key"}


def validate_descriptor(path: Path) -> str:
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 65536:
        raise ValueError("expected a regular TOML file of at most 64 KiB")
    with path.open("rb") as descriptor:
        data = tomllib.load(descriptor)

    missing = REQUIRED - data.keys()
    unknown = data.keys() - REQUIRED - DISPLAY_FIELDS.keys() - {"kind", "provider_type", "formats", "auth", "capabilities"}
    if missing or unknown:
        raise ValueError(f"missing fields {sorted(missing)!r}, unknown fields {sorted(unknown)!r}")
    if not PLUGIN_ID.fullmatch(path.stem) or data["id"] != path.stem:
        raise ValueError("id must be a valid plugin ID matching the TOML filename")
    repository = data["repository"]
    if not isinstance(repository, str) or not REPOSITORY.fullmatch(repository) or repository.endswith(".git"):
        raise ValueError("repository must have the form https://github.com/owner/repo")
    for key, limit in DISPLAY_FIELDS.items():
        if key in data and (not isinstance(data[key], str) or len(data[key].encode("utf-8")) > limit):
            raise ValueError(f"{key} must be a string of at most {limit} UTF-8 bytes")

    formats = data.get("formats")
    if formats is not None and (not isinstance(formats, list) or not formats or any(
        not isinstance(fmt, str) or fmt not in FORMATS for fmt in formats
    ) or len(set(formats)) != len(formats)):
        raise ValueError(f"formats must be a nonempty list of distinct values from {sorted(FORMATS)}")

    if data.get("kind", "") not in ("", "provider"):
        raise ValueError('kind must be "provider"')
    provider_type = data.get("provider_type", "")
    if provider_type not in ("", "custom", "codex"):
        raise ValueError('provider_type must be "custom" or "codex"')
    if provider_type == "codex" and formats and "openai:responses" not in formats:
        raise ValueError('provider_type "codex" requires openai:responses')

    if "auth" in data and data["auth"] != {"profile": "codex_oauth" if provider_type == "codex" else "api_key"}:
        raise ValueError("auth.profile does not match provider_type")
    if "capabilities" in data:
        features = data["capabilities"]
        if (not isinstance(features, dict) or features.get("stream") is not True
                or any(k not in {"websocket", "model_discovery", "quota_query"} or v is not False
                       for k, v in features.items() if k != "stream")):
            raise ValueError("provider v1 requires HTTP/SSE and supports no extra operations")

    key = data["public_key"]
    if not isinstance(key, str):
        raise ValueError("public_key must be a Base64 string")
    try:
        raw = base64.b64decode(key, validate=True)
    except (binascii.Error, ValueError) as exc:
        raise ValueError("public_key must use standard Base64") from exc
    if len(raw) != 32 or base64.b64encode(raw).decode("ascii") != key:
        raise ValueError("public_key must be the standard Base64 encoding of a 32-byte Ed25519 key")
    return repository.lower()


def validate_catalog(directory: Path) -> None:
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError("expected a catalog directory")
    repositories = {}
    for path in sorted(directory.iterdir()):
        if path.name == "README.md" and path.is_file() and not path.is_symlink():
            continue
        if path.suffix != ".toml":
            raise ValueError(f"unexpected entry {path.name!r}, expected <id>.toml")
        try:
            repository = validate_descriptor(path)
        except ValueError as exc:
            raise ValueError(f"{path.name!r}: {exc}") from exc
        if repository in repositories:
            raise ValueError(f"{path.name!r} and {repositories[repository]!r} use the same repository")
        repositories[repository] = path.name
    print(f"Validated {len(repositories)} official plugin descriptors.")


if __name__ == "__main__":
    try:
        validate_catalog(Path(__file__).resolve().parents[1] / "plugins" / "catalog")
    except (ValueError, OSError) as exc:
        sys.exit(f"Invalid plugin catalog: {exc}")
