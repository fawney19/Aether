"""Contract checks for source descriptors submitted to the official catalog."""

import base64
from pathlib import Path
import runpy
import tempfile
import unittest


validate = runpy.run_path(str(Path(__file__).with_name("validate_plugin_catalog.py")))["validate_descriptor"]


class CatalogDescriptorTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "sample.toml"
        self.base = (
            'id = "sample"\nkind = "provider"\n'
            'repository = "https://github.com/author/sample"\n'
            f'public_key = "{base64.b64encode(bytes(32)).decode()}"\n'
        )

    def check(self, content):
        self.path.write_text(self.base + content, encoding="utf-8")
        return validate(self.path)

    def test_review_source_once_without_pinning_versions(self):
        for fields in (
            'provider_type = "custom"',
            'provider_type = "codex"\n[auth]\nprofile = "codex_oauth"',
            'provider_type = "custom"\n[auth]\nprofile = "api_key"\n[capabilities]\nstream = true',
            'provider_type = "codex"\nformats = ["openai:responses"]',
        ):
            with self.subTest(fields=fields):
                self.assertEqual(self.check(fields), "https://github.com/author/sample")

    def test_unsupported_declarations_are_rejected(self):
        for fields in (
            'version = "1.0.0"',
            'formats = []',
            'formats = ["openai:chat", "openai:chat"]',
            'provider_type = "codex"\nformats = ["openai:chat"]',
            'provider_type = "custom"\n[auth]\nprofile = "codex_oauth"',
            'provider_type = "custom"\n[auth]\nprofile = "api_key"\nother = "unknown"',
            '[capabilities]\nstream = false',
            '[capabilities]\nstream = true\nwebsocket = true',
            '[capabilities]\nstream = true\nmodel_discovery = true',
            '[capabilities]\nstream = true\nunknown = false',
        ):
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                self.check(fields)


if __name__ == "__main__":
    unittest.main()
