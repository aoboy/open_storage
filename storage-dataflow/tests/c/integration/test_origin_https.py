#!/usr/bin/env python3
"""W6.15 HTTPS origin tests: loopback TLS server + the compiled C probe.

Requires an OpenSSL-enabled build (the test is only registered when
SDF_HAVE_OPENSSL=ON). Certificates are generated in a temporary directory
with the openssl CLI; the client trusts the test CA through SSL_CERT_FILE.
"""

from __future__ import annotations

import http.server
import os
import shutil
import ssl
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

OBJ = bytes((index * 37 + 11) % 256 for index in range(64 * 1024))
FNV_OFFSET = 0xCBF29CE484222325
FNV_PRIME = 0x100000001B3


def fnv1a(data: bytes) -> int:
    value = FNV_OFFSET
    for byte in data:
        value ^= byte
        value = (value * FNV_PRIME) & 0xFFFFFFFFFFFFFFFF
    return value


def run(cmd: list[str], cwd: Path) -> None:
    result = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    if result.returncode != 0:
        raise RuntimeError(f"{' '.join(cmd)} failed: {result.stderr.strip()}")


def make_ca(directory: Path, name: str) -> tuple[Path, Path]:
    key = directory / f"{name}.key"
    cert = directory / f"{name}.pem"
    run(
        [
            "openssl",
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            str(key),
            "-out",
            str(cert),
            "-days",
            "30",
            "-subj",
            f"/CN={name}",
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-addext",
            "keyUsage=critical,keyCertSign,cRLSign",
        ],
        directory,
    )
    return cert, key


def ca_database(directory: Path, name: str, ca_cert: Path, ca_key: Path) -> Path:
    db = directory / f"{name}-db"
    (db / "newcerts").mkdir(parents=True, exist_ok=True)
    (db / "index.txt").write_text("", encoding="utf-8")
    (db / "serial").write_text("1000\n", encoding="utf-8")
    config = db / "ca.cnf"
    config.write_text(
        f"""[ ca ]
default_ca = CA_default
[ CA_default ]
dir = {db}
database = $dir/index.txt
new_certs_dir = $dir/newcerts
certificate = {ca_cert}
private_key = {ca_key}
serial = $dir/serial
default_md = sha256
policy = policy_any
unique_subject = no
[ policy_any ]
commonName = supplied
""",
        encoding="utf-8",
    )
    return config


def issue_cert(
    directory: Path,
    name: str,
    ca_config: Path,
    san: str,
    expired: bool = False,
) -> tuple[Path, Path]:
    key = directory / f"{name}.key"
    csr = directory / f"{name}.csr"
    cert = directory / f"{name}.pem"
    ext = directory / f"{name}.ext"
    ext.write_text(
        f"""basicConstraints = CA:FALSE
keyUsage = digitalSignature, keyEncipherment
extendedKeyUsage = serverAuth
subjectAltName = {san}
""",
        encoding="utf-8",
    )
    run(
        [
            "openssl",
            "req",
            "-new",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            str(key),
            "-out",
            str(csr),
            "-subj",
            "/CN=localhost",
        ],
        directory,
    )
    command = [
        "openssl",
        "ca",
        "-batch",
        "-config",
        str(ca_config),
        "-in",
        str(csr),
        "-out",
        str(cert),
        "-extfile",
        str(ext),
        "-extensions",
        "server_ext",
    ]
    # The extension section name is chosen by -extensions; rename the section
    # by writing a matching header.
    ext.write_text(
        "[ server_ext ]\n" + ext.read_text(encoding="utf-8"), encoding="utf-8"
    )
    if expired:
        command += ["-startdate", "20200101000000Z", "-enddate", "20200102000000Z"]
    else:
        command += ["-days", "30"]
    run(command, directory)
    return cert, key


class RangeHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: object) -> None:
        return

    def do_GET(self) -> None:
        value = self.headers.get("Range", "")
        try:
            if not value.startswith("bytes="):
                raise ValueError(value)
            start_text, end_text = value[6:].split("-", 1)
            start, end = int(start_text), int(end_text)
            if start < 0 or end < start or end >= len(OBJ):
                raise ValueError(value)
        except ValueError:
            self.send_error(416)
            return
        body = OBJ[start : end + 1]
        self.send_response(206)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
        if getattr(self.server, "close_after", False):
            self.close_connection = True


class QuietTLSServer(http.server.ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def handle_error(self, request: object, client_address: object) -> None:
        return


def start_server(cert: Path, key: Path, close_after: bool = False) -> QuietTLSServer:
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(certfile=str(cert), keyfile=str(key))
    server = QuietTLSServer(("127.0.0.1", 0), RangeHandler)
    server.close_after = close_after  # type: ignore[attr-defined]
    server.socket = context.wrap_socket(server.socket, server_side=True)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server


def run_client(
    binary: str,
    url: str,
    ca: Path | None,
    requests: int = 2,
    length: int = 4096,
) -> tuple[list[dict[str, int]], dict[str, int]]:
    env = os.environ.copy()
    env.pop("SSL_CERT_DIR", None)
    if ca is None:
        env.pop("SSL_CERT_FILE", None)
    else:
        env["SSL_CERT_FILE"] = str(ca)
    result = subprocess.run(
        [binary, url, str(requests), str(length)],
        capture_output=True,
        text=True,
        env=env,
        timeout=30,
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"client failed ({result.returncode}): {result.stdout} {result.stderr}"
        )
    fetches: list[dict[str, int]] = []
    stats: dict[str, int] = {}
    for line in result.stdout.splitlines():
        parts = line.split()
        if parts and parts[0] == "FETCH":
            fields = dict(pair.split("=", 1) for pair in parts[2:])
            fetches.append(
                {
                    "status": int(fields["status"]),
                    "len": int(fields["len"]),
                    "hash": int(fields["hash"], 16),
                }
            )
        elif parts and parts[0] == "STATS":
            stats = {
                key: int(value) for key, value in (p.split("=", 1) for p in parts[1:])
            }
    return fetches, stats


def expect_ok(
    label: str,
    binary: str,
    url: str,
    ca: Path,
    close_after: bool = False,
    expects_connects: int = 1,
) -> None:
    server = start_server(*CERTIFICATES["valid"], close_after=close_after)
    try:
        fetches, stats = run_client(binary, url.format(port=server.server_port), ca)
    finally:
        server.shutdown()
        server.server_close()
    expected_hash = fnv1a(OBJ[:4096])
    if len(fetches) != 2:
        raise AssertionError(f"{label}: expected 2 fetches, got {fetches}")
    for fetch in fetches:
        if (
            fetch["status"] != 0
            or fetch["len"] != 4096
            or fetch["hash"] != expected_hash
        ):
            raise AssertionError(f"{label}: bad fetch {fetch}")
    if stats.get("done") != 2 or stats.get("failed") != 0 or stats.get("rx") != 8192:
        raise AssertionError(f"{label}: bad stats {stats}")
    if stats.get("connects") != expects_connects:
        raise AssertionError(
            f"{label}: connects={stats.get('connects')} want {expects_connects}"
        )
    if stats.get("body_allocs") != 1:
        raise AssertionError(f"{label}: body_allocs={stats.get('body_allocs')} want 1")


def expect_fail(label: str, binary: str, url: str, ca: Path | None, cert: str) -> None:
    server = start_server(*CERTIFICATES[cert])
    try:
        fetches, stats = run_client(binary, url.format(port=server.server_port), ca)
    finally:
        server.shutdown()
        server.server_close()
    if len(fetches) != 2:
        raise AssertionError(f"{label}: expected 2 fetches, got {fetches}")
    for fetch in fetches:
        if fetch["status"] == 0 or fetch["len"] != 0:
            raise AssertionError(f"{label}: fetch unexpectedly succeeded {fetch}")
    if stats.get("failed") != 2 or stats.get("done") != 0 or stats.get("rx") != 0:
        raise AssertionError(f"{label}: bad failure stats {stats}")
    if stats.get("hard_down") != 1:
        raise AssertionError(f"{label}: hard_down not latched {stats}")


CERTIFICATES: dict[str, tuple[Path, Path]] = {}


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print(f"usage: {argv[0]} CLIENT_BINARY", file=sys.stderr)
        return 2
    binary = argv[1]
    if shutil.which("openssl") is None:
        print("test_origin_https: openssl CLI absent; skipping", file=sys.stderr)
        return 0

    with tempfile.TemporaryDirectory(prefix="sdf-https-") as tmp:
        directory = Path(tmp)
        ca, ca_key = make_ca(directory, "test-ca")
        other_ca, other_key = make_ca(directory, "other-ca")
        ca_config = ca_database(directory, "test", ca, ca_key)
        other_config = ca_database(directory, "other", other_ca, other_key)
        CERTIFICATES["valid"] = issue_cert(
            directory,
            "valid",
            ca_config,
            "DNS:localhost,IP:127.0.0.1",
        )
        CERTIFICATES["wrong_ca"] = issue_cert(
            directory,
            "wrong-ca",
            other_config,
            "DNS:localhost,IP:127.0.0.1",
        )
        CERTIFICATES["wrong_host"] = issue_cert(
            directory,
            "wrong-host",
            ca_config,
            "DNS:wrong.example",
        )
        CERTIFICATES["expired"] = issue_cert(
            directory,
            "expired",
            ca_config,
            "DNS:localhost,IP:127.0.0.1",
            expired=True,
        )

        expect_ok("valid-ip", binary, "https://127.0.0.1:{port}/obj", ca)
        expect_ok("valid-localhost", binary, "https://localhost:{port}/obj", ca)
        expect_ok(
            "stale-reconnect",
            binary,
            "https://127.0.0.1:{port}/obj",
            ca,
            close_after=True,
            expects_connects=2,
        )
        expect_fail(
            "untrusted-ca",
            binary,
            "https://127.0.0.1:{port}/obj",
            ca,
            "wrong_ca",
        )
        expect_fail(
            "hostname-mismatch",
            binary,
            "https://127.0.0.1:{port}/obj",
            ca,
            "wrong_host",
        )
        expect_fail(
            "expired-cert",
            binary,
            "https://127.0.0.1:{port}/obj",
            ca,
            "expired",
        )
        expect_fail(
            "no-ca-env",
            binary,
            "https://127.0.0.1:{port}/obj",
            None,
            "valid",
        )

    print(
        "test_origin_https: OK (valid ip/localhost, keep-alive reuse, stale reconnect, "
        "untrusted CA, hostname mismatch, expired cert, missing CA env)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
