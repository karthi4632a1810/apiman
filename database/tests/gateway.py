"""Exercise the gateway binary against an isolated PostgreSQL 17 database and local mock upstream."""

import json
import os
import secrets
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from contextlib import contextmanager
from http.client import HTTPConnection, IncompleteRead
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from uuid import uuid4


def docker(*args, **kwargs):
    return subprocess.check_output(["docker", *args], text=True, timeout=120, **kwargs).strip()


def http_call(port, path, method="GET", body=None, headers=None, timeout_secs=8):
    conn = HTTPConnection("127.0.0.1", port, timeout=timeout_secs)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        response = conn.getresponse()
        return response.status, response.headers, response.read(65536)
    finally:
        conn.close()


def extract_cookie(headers):
    for header in headers.get_all("Set-Cookie") or []:
        first = header.split(";", 1)[0].strip()
        if first.startswith("apiman_session="):
            return first.split("=", 1)[1]
    return None


class GatewayTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.password = secrets.token_hex(24)
        cls.master_key = "phase4-gateway-test-master-key-32-bytes-" + secrets.token_hex(8)
        cls.container = docker(
            "run",
            "-d",
            "--rm",
            "--tmpfs",
            "/var/lib/postgresql/data",
            "-p",
            "127.0.0.1::5432",
            "-e",
            "POSTGRES_PASSWORD",
            "postgres:17-alpine",
            env={**os.environ, "POSTGRES_PASSWORD": cls.password},
        )
        cls.addClassCleanup(docker, "stop", cls.container)
        for _ in range(60):
            result = subprocess.run(
                [
                    "docker",
                    "exec",
                    cls.container,
                    "pg_isready",
                    "-q",
                    "-h",
                    "127.0.0.1",
                    "-U",
                    "postgres",
                ],
                timeout=5,
                check=False,
            )
            if result.returncode == 0:
                break
            time.sleep(0.5)
        else:
            raise RuntimeError("PostgreSQL did not become ready")
        host = docker("port", cls.container, "5432/tcp")
        cls.url = f"postgres://postgres:{cls.password}@{host}/postgres?sslmode=disable"

    def sql(self, statement, database="postgres"):
        return docker(
            "exec",
            "-i",
            self.container,
            "psql",
            "-XAtq",
            "-U",
            "postgres",
            "-d",
            database,
            "-v",
            "ON_ERROR_STOP=1",
            input=statement,
        )

    def run_management_cli(self, *args, stdin_text=None, **settings):
        env = {
            "APIMAN_ENV": "test",
            "DATABASE_URL": self.url,
            "RUST_LOG": "info",
            "APIMAN_MASTER_KEY": self.master_key,
        }
        env.update(settings)
        with tempfile.TemporaryDirectory() as cwd:
            return subprocess.run(
                [management_binary, *args],
                cwd=cwd,
                env=env,
                input=stdin_text,
                text=True,
                capture_output=True,
                timeout=30,
                check=False,
            )

    @contextmanager
    def management_service(self, database_url, **settings):
        with socket.socket() as available:
            available.bind(("127.0.0.1", 0))
            port = available.getsockname()[1]
        env = {
            "MANAGEMENT_HOST": "127.0.0.1",
            "MANAGEMENT_PORT": str(port),
            "APIMAN_ENV": "test",
            "DATABASE_URL": database_url,
            "MANAGEMENT_DB_MAX_CONNECTIONS": "2",
            "APIMAN_MASTER_KEY": self.master_key,
            "APIMAN_MASTER_KEY_VERSION": "v1",
            "MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS": "true",
            "RUST_LOG": "info",
        }
        env.update(settings)
        with tempfile.TemporaryDirectory() as cwd, tempfile.TemporaryFile() as logs:
            proc = subprocess.Popen(
                [management_binary],
                cwd=cwd,
                env=env,
                stdout=logs,
                stderr=subprocess.STDOUT,
            )
            try:
                deadline = time.monotonic() + 12
                while time.monotonic() < deadline:
                    try:
                        code, _, body = http_call(port, "/health/ready")
                    except ConnectionRefusedError:
                        time.sleep(0.1)
                        continue
                    if code == 200 and json.loads(body).get("status") == "ready":
                        break
                    time.sleep(0.1)
                else:
                    self.fail("management API did not become ready")
                yield port
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    proc.wait(timeout=10)

    @contextmanager
    def gateway_service(
        self,
        database_url,
        expected_error=None,
        secret_sentinels=(),
        rust_log="trace",
        **settings,
    ):
        with socket.socket() as available:
            available.bind(("127.0.0.1", 0))
            port = available.getsockname()[1]
        env = {
            "GATEWAY_HOST": "127.0.0.1",
            "GATEWAY_PORT": str(port),
            "APIMAN_ENV": "test",
            "DATABASE_URL": database_url,
            "GATEWAY_DB_MAX_CONNECTIONS": "4",
            "APIMAN_MASTER_KEY": self.master_key,
            "APIMAN_MASTER_KEY_VERSION": "v1",
            "GATEWAY_ALLOW_LOOPBACK_UPSTREAMS": "true",
            "RUST_LOG": rust_log,
        }
        env.update(settings)
        with tempfile.TemporaryDirectory() as cwd, tempfile.TemporaryFile() as logs:
            proc = subprocess.Popen(
                [gateway_binary],
                cwd=cwd,
                env=env,
                stdout=logs,
                stderr=subprocess.STDOUT,
            )
            try:
                if expected_error:
                    self.assertNotEqual(proc.wait(timeout=12), 0)
                yield port
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait()
                        self.fail("gateway shutdown timed out")
                logs.seek(0)
                output = logs.read().decode()
                if self.password in output or "postgres://" in output:
                    self.fail("database credential or connection string appeared in gateway logs")
                if self.master_key in output:
                    self.fail("master key appeared in gateway logs")
                for sentinel in secret_sentinels:
                    if sentinel and sentinel in output:
                        self.fail("sensitive sentinel appeared in gateway logs")
                lines = [line for line in output.splitlines() if line.strip()]
                self.assertTrue(lines)
                events = [json.loads(line) for line in lines]
                for event in events:
                    self.assertEqual(event["service"], "gateway")
                if expected_error:
                    self.assertIn(expected_error, output)
                else:
                    self.assertEqual(proc.returncode, 0, output)

    def wait_gateway_ready(self, port):
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline:
            try:
                code, _, body = http_call(port, "/health/ready")
            except ConnectionRefusedError:
                time.sleep(0.1)
                continue
            if code == 200:
                payload = json.loads(body)
                self.assertEqual(payload["service"], "gateway")
                self.assertEqual(payload["status"], "ready")
                return payload
            time.sleep(0.1)
        self.fail("gateway did not become ready")

    @contextmanager
    def mock_upstream(self):
        observed = []
        hold_gate = threading.Event()
        hold_entered = threading.Event()
        lock = threading.Lock()

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format, *args):
                return

            def do_ALL(self):
                length = int(self.headers.get("Content-Length") or "0")
                raw_body = self.rfile.read(length) if length else b""
                lower_headers = {k.lower(): v for k, v in self.headers.items()}
                with lock:
                    observed.append(
                        {
                            "method": self.command,
                            "path": self.path,
                            "headers": lower_headers,
                            "body": raw_body.decode("utf-8", errors="replace"),
                        }
                    )

                path_only = self.path.split("?", 1)[0]
                if path_only == "/echo/slow-headers":
                    time.sleep(0.8)
                    payload = json.dumps({"late": True}).encode()
                    try:
                        self.send_response(200)
                        self.send_header("Content-Type", "application/json")
                        self.send_header("Content-Length", str(len(payload)))
                        self.end_headers()
                        self.wfile.write(payload)
                    except OSError:
                        pass
                    return

                if path_only == "/echo/redirect":
                    body = b'{"redirected":false}'
                    self.send_response(302)
                    self.send_header("Location", f"http://127.0.0.1:{server.server_port}/echo/chat")
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                    return

                if path_only == "/echo/stream":
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream")
                    self.send_header("Cache-Control", "no-cache")
                    self.send_header("Transfer-Encoding", "chunked")
                    self.end_headers()
                    for chunk in (b"data: chunk-1\n\n", b"data: chunk-2\n\n"):
                        self.wfile.write(f"{len(chunk):x}\r\n".encode() + chunk + b"\r\n")
                        self.wfile.flush()
                        time.sleep(0.1)
                    self.wfile.write(b"0\r\n\r\n")
                    self.wfile.flush()
                    return

                if path_only == "/echo/slow-stream":
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream")
                    self.send_header("Transfer-Encoding", "chunked")
                    self.end_headers()
                    first = b"data: part-1\n\n"
                    self.wfile.write(f"{len(first):x}\r\n".encode() + first + b"\r\n")
                    self.wfile.flush()
                    time.sleep(0.8)
                    second = b"data: part-2\n\n"
                    try:
                        self.wfile.write(f"{len(second):x}\r\n".encode() + second + b"\r\n")
                        self.wfile.write(b"0\r\n\r\n")
                        self.wfile.flush()
                    except OSError:
                        pass
                    return

                if path_only == "/echo/hold":
                    hold_entered.set()
                    hold_gate.wait(timeout=10)
                    payload = json.dumps({"held": True}).encode()
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(payload)))
                    self.end_headers()
                    self.wfile.write(payload)
                    return

                payload = json.dumps(
                    {
                        "ok": True,
                        "method": self.command,
                        "path": self.path,
                        "body": raw_body.decode("utf-8", errors="replace"),
                        "forwarded_accept": lower_headers.get("accept"),
                        "forwarded_user_header": lower_headers.get("idempotency-key"),
                        "cookie_seen": "cookie" in lower_headers,
                        "client_api_key_seen": "x-api-key" in lower_headers,
                        "apiman_conn_seen": "x-apiman-connection-id" in lower_headers,
                    }
                ).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Set-Cookie", "upstream_secret=do_not_forward")
                self.send_header("Location", "https://evil.redirect.test/ignored")
                self.send_header("X-Request-ID", "upstream-req-42")
                self.send_header("X-RateLimit-Remaining", "42")
                self.send_header("Cache-Control", "public, max-age=30")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                if self.command != "HEAD":
                    self.wfile.write(payload)

            do_GET = do_ALL
            do_POST = do_ALL
            do_PUT = do_ALL
            do_PATCH = do_ALL
            do_DELETE = do_ALL
            do_HEAD = do_ALL
            do_OPTIONS = do_ALL

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield {
                "port": server.server_port,
                "base_url": f"http://127.0.0.1:{server.server_port}",
                "observed": observed,
                "hold_gate": hold_gate,
                "hold_entered": hold_entered,
            }
        finally:
            hold_gate.set()
            server.shutdown()
            server.server_close()
            thread.join(timeout=2)

    def provision_fixture(self, db_name, upstream_base_url):
        self.sql(f"CREATE DATABASE {db_name}")
        db_url = self.url.replace("/postgres?", f"/{db_name}?")
        admin_pw = "Phase4AdminPass!#2026"
        boot = self.run_management_cli(
            "bootstrap-admin",
            "--stdin-json",
            DATABASE_URL=db_url,
            stdin_text=json.dumps(
                {
                    "organization_name": "Alpha Org",
                    "organization_slug": "alpha-org",
                    "email": "alpha-admin@apiman.test",
                    "display_name": "Alpha Admin",
                    "password": admin_pw,
                }
            ),
        )
        self.assertEqual(boot.returncode, 0, boot.stderr + boot.stdout)
        return self._populate_via_management(db_name, db_url, admin_pw, upstream_base_url)

    def _populate_via_management(self, db_name, db_url, admin_pw, upstream_base_url):
        with self.management_service(db_url) as mgmt_port:
            conn = HTTPConnection("127.0.0.1", mgmt_port, timeout=6)
            conn.request(
                "POST",
                "/api/v1/auth/login",
                body=json.dumps({"email": "alpha-admin@apiman.test", "password": admin_pw}),
                headers={"Content-Type": "application/json", "Origin": "http://localhost:1008"},
            )
            resp = conn.getresponse()
            login_body = json.loads(resp.read())
            cookie = extract_cookie(resp.headers)
            csrf = login_body["csrf_token"]
            org_a = login_body["organizations"][0]["organization_id"]
            conn.close()

            def api(path, method="GET", body=None):
                headers = {
                    "Origin": "http://localhost:1008",
                    "Cookie": f"apiman_session={cookie}",
                }
                if method != "GET":
                    headers["X-CSRF-Token"] = csrf
                if body is not None:
                    headers["Content-Type"] = "application/json"
                c, _, b = http_call(
                    mgmt_port,
                    path,
                    method=method,
                    body=json.dumps(body) if body is not None else None,
                    headers=headers,
                )
                return c, json.loads(b) if b else None

            c, org_b_obj = api("/api/v1/organizations", "POST", {"name": "Beta Org", "slug": "beta-org"})
            self.assertEqual(c, 201)
            org_b = org_b_obj["id"]

            # Org A apps + envs
            c, app_a = api(
                f"/api/v1/organizations/{org_a}/applications",
                "POST",
                {"name": "Alpha App", "slug": "alpha-app"},
            )
            self.assertEqual(c, 201)
            app_a_id = app_a["id"]
            c, env_a_dev = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/environments",
                "POST",
                {"name": "development"},
            )
            self.assertEqual(c, 201)
            env_a_dev_id = env_a_dev["id"]

            # Key A: openrouter, gemini, sarvam, wati
            c, key_a_all_res = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/keys",
                "POST",
                {
                    "environment_id": env_a_dev_id,
                    "name": "Alpha Multi Key",
                    "scopes": ["proxy:openrouter", "proxy:gemini", "proxy:sarvam", "proxy:wati"],
                },
            )
            self.assertEqual(c, 201)
            key_a_all = key_a_all_res["secret"]
            key_a_all_id = key_a_all_res["key"]["id"]

            # Key A narrow: only proxy:sarvam
            c, key_a_narrow_res = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/keys",
                "POST",
                {
                    "environment_id": env_a_dev_id,
                    "name": "Alpha Narrow Key",
                    "scopes": ["proxy:sarvam"],
                },
            )
            self.assertEqual(c, 201)
            key_a_narrow = key_a_narrow_res["secret"]

            # Key A wildcard: proxy:all
            c, key_a_wild_res = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/keys",
                "POST",
                {
                    "environment_id": env_a_dev_id,
                    "name": "Alpha Wild Key",
                    "scopes": ["proxy:all"],
                },
            )
            self.assertEqual(c, 201)
            key_a_wild = key_a_wild_res["secret"]

            # Key A revoked & expired (via SQL expiry after issuance)
            c, key_a_rev_res = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/keys",
                "POST",
                {
                    "environment_id": env_a_dev_id,
                    "name": "Alpha Revoked Key",
                    "scopes": ["proxy:openrouter"],
                },
            )
            self.assertEqual(c, 201)
            key_a_revoked = key_a_rev_res["secret"]
            c, _ = api(
                f"/api/v1/organizations/{org_a}/keys/{key_a_rev_res['key']['id']}/revoke",
                "POST",
                {"reason": "test-revoked"},
            )
            self.assertEqual(c, 200)

            c, key_a_exp_res = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/keys",
                "POST",
                {
                    "environment_id": env_a_dev_id,
                    "name": "Alpha Expired Key",
                    "scopes": ["proxy:openrouter"],
                },
            )
            self.assertEqual(c, 201)
            key_a_expired = key_a_exp_res["secret"]
            self.sql(
                f"UPDATE api_keys SET expires_at = now() - interval '1 minute' WHERE id = '{key_a_exp_res['key']['id']}'",
                db_name,
            )

            # Org B app + env + key
            c, app_b = api(
                f"/api/v1/organizations/{org_b}/applications",
                "POST",
                {"name": "Beta App", "slug": "beta-app"},
            )
            self.assertEqual(c, 201)
            app_b_id = app_b["id"]
            c, env_b = api(
                f"/api/v1/organizations/{org_b}/applications/{app_b_id}/environments",
                "POST",
                {"name": "development"},
            )
            self.assertEqual(c, 201)
            c, key_b_res = api(
                f"/api/v1/organizations/{org_b}/applications/{app_b_id}/keys",
                "POST",
                {
                    "environment_id": env_b["id"],
                    "name": "Beta Key",
                    "scopes": ["proxy:all"],
                },
            )
            self.assertEqual(c, 201)
            key_b = key_b_res["secret"]

            # Connections for Org A -> mock upstream
            secrets_map = {
                "or1": "upstream-openrouter-secret-1",
                "or2": "upstream-openrouter-secret-2",
                "or_rot": "upstream-openrouter-rotated-secret-3",
                "gemini": "upstream-gemini-secret-1",
                "sarvam": "upstream-sarvam-secret-1",
                "wati": "upstream-wati-secret-1",
            }
            conns = {}
            for key_name, slug, name, secret in [
                ("or1", "openrouter", "OpenRouter One", secrets_map["or1"]),
                ("gemini", "gemini", "Gemini One", secrets_map["gemini"]),
                ("sarvam", "sarvam", "Sarvam One", secrets_map["sarvam"]),
                ("wati", "wati", "Wati One", secrets_map["wati"]),
            ]:
                c, created = api(
                    f"/api/v1/organizations/{org_a}/provider-connections",
                    "POST",
                    {
                        "provider_slug": slug,
                        "name": name,
                        "base_url": f"{upstream_base_url}/echo",
                        "credential": secret,
                    },
                )
                self.assertEqual(c, 201)
                conns[key_name] = created["id"]
                c, _ = api(
                    f"/api/v1/organizations/{org_a}/applications/{app_a_id}/provider-connections",
                    "POST",
                    {"provider_connection_id": created["id"]},
                )
                self.assertEqual(c, 201)

            # Second unassigned OpenRouter connection initially; assigned later when testing ambiguity
            c, or2_created = api(
                f"/api/v1/organizations/{org_a}/provider-connections",
                "POST",
                {
                    "provider_slug": "openrouter",
                    "name": "OpenRouter Two",
                    "base_url": f"{upstream_base_url}/echo",
                    "credential": secrets_map["or2"],
                },
            )
            self.assertEqual(c, 201)
            conns["or2"] = or2_created["id"]

        return {
            "db_name": db_name,
            "db_url": db_url,
            "admin_pw": admin_pw,
            "org_a": org_a,
            "org_b": org_b,
            "app_a_id": app_a_id,
            "key_a_all": key_a_all,
            "key_a_all_id": key_a_all_id,
            "key_a_narrow": key_a_narrow,
            "key_a_wild": key_a_wild,
            "key_a_revoked": key_a_revoked,
            "key_a_expired": key_a_expired,
            "key_b": key_b,
            "conns": conns,
            "secrets": secrets_map,
        }

    def test_production_guards_and_readiness_outage_recovery(self):
        self.sql("CREATE DATABASE gw_guard_db")
        guard_url = self.url.replace("/postgres?", "/gw_guard_db?")

        with self.gateway_service(
            guard_url,
            APIMAN_ENV="production",
            DATABASE_URL="postgres://apiman:secret@db.internal:5432/apiman?sslmode=disable",
            GATEWAY_ALLOW_LOOPBACK_UPSTREAMS="false",
            expected_error="sslmode=verify-full",
        ):
            pass

        with self.gateway_service(
            guard_url,
            APIMAN_ENV="production",
            DATABASE_URL="postgres://apiman:secret@db.internal:5432/apiman?sslmode=verify-full",
            APIMAN_MASTER_KEY="",
            GATEWAY_ALLOW_LOOPBACK_UPSTREAMS="false",
            expected_error="APIMAN_MASTER_KEY",
        ):
            pass

        with self.gateway_service(
            guard_url,
            APIMAN_ENV="production",
            DATABASE_URL="postgres://apiman:secret@db.internal:5432/apiman?sslmode=verify-full",
            APIMAN_MASTER_KEY="prod-master-key-at-least-32-bytes-long",
            GATEWAY_ALLOW_LOOPBACK_UPSTREAMS="true",
            expected_error="GATEWAY_ALLOW_LOOPBACK_UPSTREAMS",
        ):
            pass

        # Schema missing migration 5 fails startup wait cleanly; after management migrates it becomes ready.
        with self.gateway_service(guard_url) as gw_port:
            deadline = time.monotonic() + 6
            while time.monotonic() < deadline:
                try:
                    c, _, body = http_call(gw_port, "/health/ready")
                    if c == 503:
                        self.assertEqual(json.loads(body)["status"], "not_ready")
                        break
                except ConnectionRefusedError:
                    time.sleep(0.1)

        with self.management_service(guard_url):
            pass

        with self.gateway_service(guard_url) as gw_port:
            self.wait_gateway_ready(gw_port)
            c, _, _ = http_call(gw_port, "/health/live")
            self.assertEqual(c, 204)

            docker("pause", self.container)
            try:
                c, _, _ = http_call(gw_port, "/health/live")
                self.assertEqual(c, 204)
                c, _, ready_down = http_call(gw_port, "/health/ready")
                self.assertEqual(c, 503)
                self.assertEqual(json.loads(ready_down)["status"], "not_ready")
            finally:
                docker("unpause", self.container)

            self.wait_gateway_ready(gw_port)

    def test_auth_scopes_tenants_header_injection_streaming_and_tamper_rotation(self):
        with self.mock_upstream() as mock:
            fx = self.provision_fixture("gw_proxy_db", mock["base_url"])
            sentinels = [
                fx["key_a_all"],
                fx["key_a_narrow"],
                fx["key_a_wild"],
                fx["key_b"],
                *fx["secrets"].values(),
            ]
            with self.gateway_service(fx["db_url"], secret_sentinels=sentinels) as gw_port:
                self.wait_gateway_ready(gw_port)

                # 1. Missing, malformed, and dual key rejection -> 401 INVALID_API_KEY
                for bad_headers in [
                    {},
                    {"Authorization": "Bearer sk-wrong-prefix"},
                    {
                        "Authorization": f"Bearer {fx['key_a_all']}",
                        "X-API-Key": fx["key_a_all"],
                    },
                ]:
                    c, _, body = http_call(gw_port, "/api/openrouter/chat", "POST", b"{}", bad_headers)
                    self.assertEqual(c, 401)
                    self.assertEqual(json.loads(body)["error"]["code"], "INVALID_API_KEY")

                # 2. Revoked & expired -> 401 KEY_REVOKED
                for dead_key in (fx["key_a_revoked"], fx["key_a_expired"]):
                    c, _, body = http_call(
                        gw_port,
                        "/api/openrouter/chat",
                        "POST",
                        b"{}",
                        {"Authorization": f"Bearer {dead_key}"},
                    )
                    self.assertEqual(c, 401)
                    self.assertEqual(json.loads(body)["error"]["code"], "KEY_REVOKED")

                # 3. Scope enforcement -> 403 SCOPE_DENIED
                c, _, body = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"{}",
                    {"X-API-Key": fx["key_a_narrow"]},
                )
                self.assertEqual(c, 403)
                self.assertEqual(json.loads(body)["error"]["code"], "SCOPE_DENIED")

                # 4. Transparent forwarding: Bearer + X-API-Key, query/body/status/safe headers, cookie/location stripping
                c, resp_headers, body = http_call(
                    gw_port,
                    "/api/openrouter/chat?temperature=0.2",
                    "POST",
                    b'{"hello":"world"}',
                    {
                        "Authorization": f"Bearer {fx['key_a_all']}",
                        "Content-Type": "application/json",
                        "Accept": "application/json",
                        "Idempotency-Key": "idem-123",
                        "Cookie": "client_secret=must_strip",
                    },
                )
                self.assertEqual(c, 200)
                echo = json.loads(body)
                self.assertEqual(echo["path"], "/echo/chat?temperature=0.2")
                self.assertEqual(echo["body"], '{"hello":"world"}')
                self.assertEqual(echo["forwarded_user_header"], "idem-123")
                self.assertFalse(echo["cookie_seen"])
                self.assertEqual(resp_headers.get("X-Upstream-Request-ID"), "upstream-req-42")
                self.assertEqual(resp_headers.get("X-RateLimit-Remaining"), "42")
                self.assertIsNone(resp_headers.get("Set-Cookie"))
                self.assertIsNone(resp_headers.get("Location"))
                self.assertEqual(mock["observed"][-1]["headers"]["authorization"], f"Bearer {fx['secrets']['or1']}")

                last_used = self.sql(
                    f"SELECT last_used_at IS NOT NULL FROM api_keys WHERE id = '{fx['key_a_all_id']}'",
                    fx["db_name"],
                )
                self.assertEqual(last_used, "t")

                # Auth schemes: gemini (`x-goog-api-key`) via X-API-Key & sarvam (`api-subscription-key`)
                c, _, _ = http_call(
                    gw_port,
                    "/api/gemini/models",
                    "GET",
                    headers={"X-API-Key": fx["key_a_all"]},
                )
                self.assertEqual(c, 200)
                self.assertEqual(mock["observed"][-1]["headers"].get("x-goog-api-key"), fx["secrets"]["gemini"])
                self.assertNotIn("authorization", mock["observed"][-1]["headers"])

                c, _, _ = http_call(
                    gw_port,
                    "/api/sarvam/models",
                    "GET",
                    headers={"Authorization": f"Bearer {fx['key_a_narrow']}"},
                )
                self.assertEqual(c, 200)
                self.assertEqual(mock["observed"][-1]["headers"].get("api-subscription-key"), fx["secrets"]["sarvam"])

                # 5. Tenant isolation: Org B cannot use Org A's connection even if specifying its UUID
                c, _, body = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"{}",
                    {
                        "Authorization": f"Bearer {fx['key_b']}",
                        "X-APIMAN-Connection-ID": fx["conns"]["or1"],
                    },
                )
                self.assertEqual(c, 403)
                self.assertEqual(json.loads(body)["error"]["code"], "PROVIDER_DISABLED")

                # 6. Unknown provider slug -> 404 NOT_FOUND; path traversal -> 400; disallowed method -> 405
                c, _, body = http_call(
                    gw_port,
                    "/api/nonexistent/models",
                    "GET",
                    headers={"Authorization": f"Bearer {fx['key_a_wild']}"},
                )
                self.assertEqual(c, 404)
                self.assertEqual(json.loads(body)["error"]["code"], "NOT_FOUND")

                for bad_path in ("/api/openrouter/../secret", "/api/openrouter/%2e%2e/secret"):
                    c, _, body = http_call(
                        gw_port,
                        bad_path,
                        "GET",
                        headers={"Authorization": f"Bearer {fx['key_a_all']}"},
                    )
                    self.assertEqual(c, 400)
                    self.assertEqual(json.loads(body)["error"]["code"], "INVALID_REQUEST")

                c, _, body = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "TRACE",
                    headers={"Authorization": f"Bearer {fx['key_a_all']}"},
                )
                self.assertEqual(c, 405)

                # 7. Redirect non-following (`302` passed transparently without Location header)
                c, resp_headers, body = http_call(
                    gw_port,
                    "/api/openrouter/redirect",
                    "GET",
                    headers={"Authorization": f"Bearer {fx['key_a_all']}"},
                )
                self.assertEqual(c, 302)
                self.assertIsNone(resp_headers.get("Location"))

                # 8. Streaming on openrouter succeeds; SSE on wati (streaming=false) returns 400 UNSUPPORTED_CAPABILITY
                c, resp_headers, stream_body = http_call(
                    gw_port,
                    "/api/openrouter/stream",
                    "POST",
                    b'{"stream":true}',
                    {"Authorization": f"Bearer {fx['key_a_all']}", "Accept": "text/event-stream"},
                )
                self.assertEqual(c, 200)
                self.assertIn(b"data: chunk-1", stream_body)
                self.assertIn(b"data: chunk-2", stream_body)

                c, _, body = http_call(
                    gw_port,
                    "/api/wati/sendTemplateMessage",
                    "POST",
                    b"{}",
                    {"Authorization": f"Bearer {fx['key_a_all']}", "Accept": "text/event-stream"},
                )
                self.assertEqual(c, 400)
                self.assertEqual(json.loads(body)["error"]["code"], "UNSUPPORTED_CAPABILITY")

                # 9. Multi-connection disambiguation when second OpenRouter connection assigned
                with self.management_service(fx["db_url"]) as mgmt_port:
                    conn = HTTPConnection("127.0.0.1", mgmt_port, timeout=6)
                    conn.request(
                        "POST",
                        "/api/v1/auth/login",
                        body=json.dumps({"email": "alpha-admin@apiman.test", "password": fx["admin_pw"]}),
                        headers={"Content-Type": "application/json", "Origin": "http://localhost:1008"},
                    )
                    r = conn.getresponse()
                    csrf = json.loads(r.read())["csrf_token"]
                    cookie = extract_cookie(r.headers)
                    conn.close()
                    c, _, _ = http_call(
                        mgmt_port,
                        f"/api/v1/organizations/{fx['org_a']}/applications/{fx['app_a_id']}/provider-connections",
                        "POST",
                        json.dumps({"provider_connection_id": fx["conns"]["or2"]}),
                        {
                            "Origin": "http://localhost:1008",
                            "Cookie": f"apiman_session={cookie}",
                            "X-CSRF-Token": csrf,
                            "Content-Type": "application/json",
                        },
                    )
                    self.assertEqual(c, 201)

                c, _, body = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"{}",
                    {"Authorization": f"Bearer {fx['key_a_all']}"},
                )
                self.assertEqual(c, 409)
                self.assertEqual(json.loads(body)["error"]["code"], "CONFLICT")

                c, _, _ = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"{}",
                    {
                        "Authorization": f"Bearer {fx['key_a_all']}",
                        "X-APIMAN-Connection-ID": fx["conns"]["or2"],
                    },
                )
                self.assertEqual(c, 200)
                self.assertEqual(mock["observed"][-1]["headers"]["authorization"], f"Bearer {fx['secrets']['or2']}")

                # 10. Ciphertext tampering -> 503 SERVICE_UNAVAILABLE + marks 'invalid' -> next request 403;
                # rotation restores proxying with rotated credential.
                self.sql(
                    f"UPDATE provider_connections SET credential_ciphertext = set_byte(credential_ciphertext, 10, get_byte(credential_ciphertext, 10) # 255) WHERE id = '{fx['conns']['or1']}'",
                    fx["db_name"],
                )
                c, _, _ = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"{}",
                    {
                        "Authorization": f"Bearer {fx['key_a_all']}",
                        "X-APIMAN-Connection-ID": fx["conns"]["or1"],
                    },
                )
                self.assertEqual(c, 503)
                self.assertEqual(
                    self.sql(f"SELECT status FROM provider_connections WHERE id = '{fx['conns']['or1']}'", fx["db_name"]),
                    "invalid",
                )
                c, _, body = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"{}",
                    {
                        "Authorization": f"Bearer {fx['key_a_all']}",
                        "X-APIMAN-Connection-ID": fx["conns"]["or1"],
                    },
                )
                self.assertEqual(c, 403)
                self.assertEqual(json.loads(body)["error"]["code"], "PROVIDER_DISABLED")

                with self.management_service(fx["db_url"]) as mgmt_port:
                    conn = HTTPConnection("127.0.0.1", mgmt_port, timeout=6)
                    conn.request(
                        "POST",
                        "/api/v1/auth/login",
                        body=json.dumps({"email": "alpha-admin@apiman.test", "password": fx["admin_pw"]}),
                        headers={"Content-Type": "application/json", "Origin": "http://localhost:1008"},
                    )
                    r = conn.getresponse()
                    csrf = json.loads(r.read())["csrf_token"]
                    cookie = extract_cookie(r.headers)
                    conn.close()
                    c, _, _ = http_call(
                        mgmt_port,
                        f"/api/v1/organizations/{fx['org_a']}/provider-connections/{fx['conns']['or1']}/rotate",
                        "POST",
                        json.dumps({"credential": fx["secrets"]["or_rot"]}),
                        {
                            "Origin": "http://localhost:1008",
                            "Cookie": f"apiman_session={cookie}",
                            "X-CSRF-Token": csrf,
                            "Content-Type": "application/json",
                        },
                    )
                    self.assertEqual(c, 200)

                c, _, _ = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"{}",
                    {
                        "Authorization": f"Bearer {fx['key_a_all']}",
                        "X-APIMAN-Connection-ID": fx["conns"]["or1"],
                    },
                )
                self.assertEqual(c, 200)
                self.assertEqual(mock["observed"][-1]["headers"]["authorization"], f"Bearer {fx['secrets']['or_rot']}")

    def test_body_limit_timeouts_and_concurrency_controls(self):
        with self.mock_upstream() as mock:
            fx = self.provision_fixture("gw_limits_db", mock["base_url"])
            sentinels = [fx["key_a_all"], *fx["secrets"].values()]
            with self.gateway_service(
                fx["db_url"],
                secret_sentinels=sentinels,
                GATEWAY_UPSTREAM_HEADER_TIMEOUT_MS="300",
                GATEWAY_STREAM_IDLE_TIMEOUT_MS="300",
                GATEWAY_MAX_STREAM_DURATION_MS="2000",
                GATEWAY_MAX_REQUEST_BODY_BYTES="1024",
                GATEWAY_MAX_CONCURRENT_REQUESTS="4",
                GATEWAY_MAX_CONCURRENT_PER_ORG="1",
            ) as gw_port:
                self.wait_gateway_ready(gw_port)

                # 1. Oversized body -> 413 PAYLOAD_TOO_LARGE
                c, _, body = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"x" * 2048,
                    {"Authorization": f"Bearer {fx['key_a_all']}"},
                )
                self.assertEqual(c, 413)
                self.assertEqual(json.loads(body)["error"]["code"], "PAYLOAD_TOO_LARGE")

                # 2. Header timeout -> 504 UPSTREAM_TIMEOUT
                c, _, body = http_call(
                    gw_port,
                    "/api/openrouter/slow-headers",
                    "GET",
                    headers={"Authorization": f"Bearer {fx['key_a_all']}"},
                )
                self.assertEqual(c, 504)
                self.assertEqual(json.loads(body)["error"]["code"], "UPSTREAM_TIMEOUT")

                # 3. Stream idle timeout -> incomplete/aborted stream without chunk-2
                conn = HTTPConnection("127.0.0.1", gw_port, timeout=6)
                try:
                    conn.request(
                        "POST",
                        "/api/openrouter/slow-stream",
                        body=b"{}",
                        headers={"Authorization": f"Bearer {fx['key_a_all']}", "Accept": "text/event-stream"},
                    )
                    resp = conn.getresponse()
                    self.assertEqual(resp.status, 200)
                    try:
                        partial = resp.read()
                    except IncompleteRead as exc:
                        partial = exc.partial
                    self.assertIn(b"part-1", partial)
                    self.assertNotIn(b"part-2", partial)
                finally:
                    conn.close()

                # 4. Per-organization concurrency limit = 1 -> second concurrent call returns 429 + Retry-After: 1
                held_result = {}

                def run_held():
                    held_result["res"] = http_call(
                        gw_port,
                        "/api/openrouter/hold",
                        "GET",
                        headers={"Authorization": f"Bearer {fx['key_a_all']}"},
                    )

                holder = threading.Thread(target=run_held, daemon=True)
                holder.start()
                self.assertTrue(mock["hold_entered"].wait(timeout=5))

                c, resp_headers, body = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"{}",
                    {"Authorization": f"Bearer {fx['key_a_all']}"},
                )
                self.assertEqual(c, 429)
                self.assertEqual(resp_headers.get("Retry-After"), "1")
                self.assertEqual(json.loads(body)["error"]["code"], "CONCURRENCY_LIMIT_EXCEEDED")

                mock["hold_gate"].set()
                holder.join(timeout=5)
                self.assertEqual(held_result["res"][0], 200)

                # Slot is freed once held stream finishes -> next request succeeds 200
                c, _, _ = http_call(
                    gw_port,
                    "/api/openrouter/chat",
                    "POST",
                    b"{}",
                    {"Authorization": f"Bearer {fx['key_a_all']}"},
                )
                self.assertEqual(c, 200)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: gateway.py <management-api-binary> <gateway-binary>")
    management_binary = os.path.abspath(sys.argv[1])
    gateway_binary = os.path.abspath(sys.argv[2])
    sys.argv = [sys.argv[0]]
    unittest.main(verbosity=2)
