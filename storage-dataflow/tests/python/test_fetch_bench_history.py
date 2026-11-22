"""GitHub artifact-history download tests."""

from __future__ import annotations

import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

import fetch_bench_history as history  # noqa: E402


class QuietHandler(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:
        pass


def test_download_strips_authorization_on_cross_host_redirect() -> None:
    """A signed storage URL must not receive the GitHub API bearer token."""
    payload = b"artifact-zip-bytes"
    seen: dict[str, str | None] = {}

    class StorageHandler(QuietHandler):
        def do_GET(self) -> None:
            seen["storage"] = self.headers.get("Authorization")
            self.send_response(200)
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    storage = ThreadingHTTPServer(("127.0.0.1", 0), StorageHandler)
    storage_thread = threading.Thread(target=storage.serve_forever, daemon=True)
    storage_thread.start()
    storage_url = f"http://127.0.0.1:{storage.server_port}/signed-artifact.zip"

    class ApiHandler(QuietHandler):
        def do_GET(self) -> None:
            seen["api"] = self.headers.get("Authorization")
            self.send_response(302)
            self.send_header("Location", storage_url)
            self.end_headers()

    api = ThreadingHTTPServer(("127.0.0.1", 0), ApiHandler)
    api_thread = threading.Thread(target=api.serve_forever, daemon=True)
    api_thread.start()
    api_url = f"http://127.0.0.1:{api.server_port}/actions/artifacts/1/zip"

    try:
        assert history.download(api_url, "test-token") == payload
    finally:
        api.shutdown()
        storage.shutdown()
        api.server_close()
        storage.server_close()
        api_thread.join(timeout=5)
        storage_thread.join(timeout=5)

    assert seen["api"] == "Bearer test-token"
    assert seen["storage"] is None
