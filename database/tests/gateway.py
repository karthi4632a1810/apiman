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
from concurrent.futures import ThreadPoolExecutor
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

        cls.dragonfly_container = docker(
            "run",
            "-d",
            "--rm",
            "-p",
            "127.0.0.1::6379",
            "docker.dragonflydb.io/dragonflydb/dragonfly:latest",
            "--logtostderr",
        )
        cls.addClassCleanup(docker, "stop", cls.dragonfly_container)
        df_host = docker("port", cls.dragonfly_container, "6379/tcp")
        df_addr, df_port = df_host.rsplit(":", 1)
        for _ in range(60):
            try:
                with socket.create_connection((df_addr, int(df_port)), timeout=1) as df_sock:
                    df_sock.sendall(b"*1\r\n$4\r\nPING\r\n")
                    if df_sock.recv(32).startswith(b"+PONG"):
                        break
            except OSError:
                pass
            time.sleep(0.25)
        else:
            raise RuntimeError("DragonflyDB did not become ready")
        cls.dragonfly_url = f"redis://127.0.0.1:{df_port}"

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
            "DRAGONFLY_URL": self.dragonfly_url,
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
                self.gateway_events = events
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
                if path_only in ("/echo/api/ext/v3/messageTemplates", "/echo/api/v1/whatsApp/templates"):
                    result = {"ok": True, "result": {"id": "submitted"}} if self.command == "POST" else {
                        "templates": [{
                            "name": "order_update", "status": "APPROVED", "category": "UTILITY",
                            "language_option": {"value": "en"}, "body": "Hello {{name}}",
                            "custom_params": [{"name": "name", "value": "private-example"}],
                            "private": lower_headers.get("authorization"),
                        }, {"name": "new_offer", "status": "PENDING", "body": "New offer"}],
                        "total": 2,
                    }
                    payload = json.dumps(result).encode()
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(payload)))
                    self.end_headers()
                    self.wfile.write(payload)
                    return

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

                if path_only == "/echo/v1/chat/completions":
                    req_json = json.loads(raw_body.decode("utf-8"))
                    if req_json.get("model") == "error-429":
                        err_body = json.dumps({"error": {"message": "upstream-rate-secret-sentinel"}}).encode()
                        self.send_response(429)
                        self.send_header("Content-Type", "application/json")
                        self.send_header("Retry-After", "7")
                        self.send_header("Content-Length", str(len(err_body)))
                        self.end_headers()
                        self.wfile.write(err_body)
                        return
                    if req_json.get("model") == "error-500":
                        err_body = json.dumps({"error": {"message": "upstream-500-secret-sentinel"}}).encode()
                        self.send_response(500)
                        self.send_header("Content-Type", "application/json")
                        self.send_header("Content-Length", str(len(err_body)))
                        self.end_headers()
                        self.wfile.write(err_body)
                        return
                    if req_json.get("model") == "invalid-json":
                        err_body = b"upstream-malformed-secret-sentinel"
                        self.send_response(200)
                        self.send_header("Content-Type", "application/json")
                        self.send_header("Content-Length", str(len(err_body)))
                        self.end_headers()
                        self.wfile.write(err_body)
                        return
                    if req_json.get("stream"):
                        self.send_response(200)
                        self.send_header("Content-Type", "text/event-stream")
                        self.send_header("Transfer-Encoding", "chunked")
                        self.end_headers()
                        events = [
                            f"data: {json.dumps({'id': 'oa-stream-1', 'model': req_json['model'], 'choices': [{'index': 0, 'delta': {'role': 'assistant', 'content': 'Hello '}}]})}\n\n".encode(),
                            f"data: {json.dumps({'id': 'oa-stream-1', 'model': req_json['model'], 'choices': [{'index': 0, 'delta': {'content': 'unified!'}, 'finish_reason': 'stop'}], 'usage': {'prompt_tokens': 9, 'completion_tokens': 4, 'total_tokens': 13}})}\n\n".encode(),
                            b"data: [DONE]\n\n",
                        ]
                        for ev in events:
                            self.wfile.write(f"{len(ev):x}\r\n".encode() + ev + b"\r\n")
                            self.wfile.flush()
                        self.wfile.write(b"0\r\n\r\n")
                        self.wfile.flush()
                        return
                    ok_body = json.dumps(
                        {
                            "id": "oa-resp-1",
                            "model": req_json["model"],
                            "choices": [
                                {
                                    "index": 0,
                                    "message": {"role": "assistant", "content": "Unified OpenAI reply"},
                                    "finish_reason": "stop",
                                }
                            ],
                            "usage": {"prompt_tokens": 12, "completion_tokens": 6, "total_tokens": 18},
                        }
                    ).encode()
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(ok_body)))
                    self.end_headers()
                    self.wfile.write(ok_body)
                    return

                if path_only.startswith("/echo/v1beta/models/") and (
                    path_only.endswith(":generateContent") or path_only.endswith(":streamGenerateContent")
                ):
                    if path_only.endswith(":streamGenerateContent"):
                        self.send_response(200)
                        self.send_header("Content-Type", "text/event-stream")
                        self.send_header("Transfer-Encoding", "chunked")
                        self.end_headers()
                        events = [
                            f"data: {json.dumps({'responseId': 'gem-stream-1', 'modelVersion': 'gemini-2.5-flash-001', 'candidates': [{'content': {'parts': [{'text': 'Gem '}], 'role': 'model'}}]})}\n\n".encode(),
                            f"data: {json.dumps({'responseId': 'gem-stream-1', 'modelVersion': 'gemini-2.5-flash-001', 'candidates': [{'content': {'parts': [{'text': 'stream!'}], 'role': 'model'}, 'finishReason': 'STOP'}], 'usageMetadata': {'promptTokenCount': 8, 'candidatesTokenCount': 5, 'totalTokenCount': 13}})}\n\n".encode(),
                        ]
                        for ev in events:
                            self.wfile.write(f"{len(ev):x}\r\n".encode() + ev + b"\r\n")
                            self.wfile.flush()
                        self.wfile.write(b"0\r\n\r\n")
                        self.wfile.flush()
                        return
                    ok_body = json.dumps(
                        {
                            "responseId": "gem-resp-1",
                            "modelVersion": "gemini-2.5-flash-001",
                            "candidates": [
                                {
                                    "content": {"parts": [{"text": "Unified Gemini reply"}], "role": "model"},
                                    "finishReason": "STOP",
                                }
                            ],
                            "usageMetadata": {
                                "promptTokenCount": 10,
                                "candidatesTokenCount": 7,
                                "totalTokenCount": 17,
                                "cachedContentTokenCount": 2,
                            },
                        }
                    ).encode()
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(ok_body)))
                    self.end_headers()
                    self.wfile.write(ok_body)
                    return

                if path_only.endswith("/api/v1/getMessageTemplates"):
                    payload = json.dumps({"messageTemplates": [
                        {"elementName": "ip_alert_v1", "body": "Hello {{name}}"}
                    ]}).encode()
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(payload)))
                    self.end_headers()
                    self.wfile.write(payload)
                    return

                if path_only.endswith("/api/v1/sendTemplateMessage"):
                    body_text = raw_body.decode("utf-8", errors="replace")
                    if "fail-soft" in body_text:
                        wati_body = json.dumps(
                            {"result": False, "info": "Template not approved"}
                        ).encode()
                        self.send_response(200)
                    elif "fail-http" in body_text:
                        wati_body = json.dumps(
                            {"result": False, "info": "Invalid whatsappNumber"}
                        ).encode()
                        self.send_response(400)
                    else:
                        wati_body = json.dumps(
                            {"result": True, "info": "Message sent"}
                        ).encode()
                        self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(wati_body)))
                    self.end_headers()
                    self.wfile.write(wati_body)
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

            # Key A unified chat: chat:completions
            c, key_a_chat_res = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/keys",
                "POST",
                {
                    "environment_id": env_a_dev_id,
                    "name": "Alpha Unified Chat Key",
                    "scopes": ["chat:completions"],
                },
            )
            self.assertEqual(c, 201)
            key_a_chat = key_a_chat_res["secret"]
            key_a_chat_id = key_a_chat_res["key"]["id"]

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
                    "scopes": ["proxy:all", "chat:all"],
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
                "compat": "upstream-compat-secret-1",
                "wati": "upstream-wati-secret-1",
            }
            conns = {}
            for key_name, slug, name, secret in [
                ("or1", "openrouter", "OpenRouter One", secrets_map["or1"]),
                ("gemini", "gemini", "Gemini One", secrets_map["gemini"]),
                ("sarvam", "sarvam", "Sarvam One", secrets_map["sarvam"]),
                ("compat", "openai-compatible", "Compat One", secrets_map["compat"]),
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
            "key_a_chat": key_a_chat,
            "key_a_chat_id": key_a_chat_id,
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

            docker("pause", self.dragonfly_container)
            try:
                c, _, _ = http_call(gw_port, "/health/live")
                self.assertEqual(c, 204)
                c, _, ready_df_down = http_call(gw_port, "/health/ready")
                self.assertEqual(c, 503)
                self.assertEqual(json.loads(ready_df_down)["status"], "not_ready")
            finally:
                docker("unpause", self.dragonfly_container)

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

    def test_unified_chat_adapters_validation_streaming_and_usage_extraction(self):
        prompt_sentinel = "phase5-prompt-sentinel-secret"
        system_sentinel = "phase5-system-sentinel-secret"
        with self.mock_upstream() as mock:
            fx = self.provision_fixture("gw_unified_db", mock["base_url"])
            sentinels = [
                fx["key_a_all"],
                fx["key_a_chat"],
                fx["key_b"],
                *fx["secrets"].values(),
                prompt_sentinel,
                system_sentinel,
                "upstream-rate-secret-sentinel",
                "upstream-500-secret-sentinel",
                "upstream-malformed-secret-sentinel",
            ]
            with self.gateway_service(fx["db_url"], secret_sentinels=sentinels) as gw_port:
                self.wait_gateway_ready(gw_port)

                def unified(body_obj, api_key=None, conn_id=None, content_type="application/json"):
                    headers = {"Authorization": f"Bearer {api_key or fx['key_a_chat']}"}
                    if content_type is not None:
                        headers["Content-Type"] = content_type
                    if conn_id is not None:
                        headers["X-APIMAN-Connection-ID"] = conn_id
                    return http_call(
                        gw_port,
                        "/api/ai/v1/chat/completions",
                        "POST",
                        json.dumps(body_obj).encode(),
                        headers,
                    )

                # 1. Validation, content type, method, scope, capability, tenant checks
                c, _, body = unified({"provider": "openrouter"}, content_type="text/plain")
                self.assertEqual(c, 415)
                self.assertEqual(json.loads(body)["error"]["code"], "UNSUPPORTED_MEDIA_TYPE")

                c, _, _ = http_call(
                    gw_port,
                    "/api/ai/v1/chat/completions",
                    "GET",
                    headers={"Authorization": f"Bearer {fx['key_a_chat']}"},
                )
                self.assertEqual(c, 405)

                c, _, body = unified(
                    {
                        "provider": "openrouter",
                        "model": "openai/gpt-4o-mini",
                        "messages": [{"role": "system", "content": system_sentinel}],
                    }
                )
                self.assertEqual(c, 400)
                self.assertEqual(json.loads(body)["error"]["code"], "INVALID_REQUEST")

                c, _, body = unified(
                    {
                        "provider": "openrouter",
                        "model": "openai/gpt-4o-mini",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                        "unexpected": True,
                    }
                )
                self.assertEqual(c, 400)

                c, _, body = unified(
                    {
                        "provider": "gemini",
                        "model": "gemini-2.5-flash:hack",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                    }
                )
                self.assertEqual(c, 400)

                # Proxy-only key cannot call unified chat
                c, _, body = unified(
                    {
                        "provider": "openrouter",
                        "model": "openai/gpt-4o-mini",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                    },
                    api_key=fx["key_a_all"],
                )
                self.assertEqual(c, 403)
                self.assertEqual(json.loads(body)["error"]["code"], "SCOPE_DENIED")

                # WATI lacks unified_chat capability
                c, _, body = unified(
                    {
                        "provider": "wati",
                        "model": "wati-1",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                    }
                )
                self.assertEqual(c, 400)
                self.assertEqual(json.loads(body)["error"]["code"], "UNSUPPORTED_CAPABILITY")

                # Cross-tenant Org B denial even supplying Org A connection UUID
                c, _, body = unified(
                    {
                        "provider": "openrouter",
                        "model": "openai/gpt-4o-mini",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                    },
                    api_key=fx["key_b"],
                    conn_id=fx["conns"]["or1"],
                )
                self.assertEqual(c, 403)
                self.assertEqual(json.loads(body)["error"]["code"], "PROVIDER_DISABLED")

                # 2. Non-streaming unified chat across OpenRouter, Sarvam, OpenAI-Compatible, Gemini
                for provider_slug, model, secret_key, expected_path, auth_hdr, has_stream_opt_key in [
                    ("openrouter", "openai/gpt-4o-mini", "or1", "/echo/v1/chat/completions", "authorization", True),
                    ("sarvam", "sarvam-m", "sarvam", "/echo/v1/chat/completions", "api-subscription-key", False),
                    ("openai-compatible", "llama-3.3", "compat", "/echo/v1/chat/completions", "authorization", True),
                ]:
                    c, _, body = unified(
                        {
                            "provider": provider_slug,
                            "model": model,
                            "messages": [
                                {"role": "system", "content": system_sentinel},
                                {"role": "user", "content": prompt_sentinel},
                            ],
                            "temperature": 0.4,
                            "max_tokens": 120,
                            "stream": False,
                        }
                    )
                    self.assertEqual(c, 200, (provider_slug, body))
                    res = json.loads(body)
                    self.assertEqual(res["object"], "chat.completion")
                    self.assertEqual(res["provider"], provider_slug)
                    self.assertEqual(res["choices"][0]["message"]["content"], "Unified OpenAI reply")
                    self.assertEqual(res["choices"][0]["finish_reason"], "stop")
                    self.assertEqual(
                        res["usage"],
                        {"prompt_tokens": 12, "completion_tokens": 6, "total_tokens": 18, "exact": True},
                    )
                    last_req = mock["observed"][-1]
                    self.assertEqual(last_req["path"], expected_path)
                    expected_hdr_val = (
                        f"Bearer {fx['secrets'][secret_key]}"
                        if auth_hdr == "authorization"
                        else fx["secrets"][secret_key]
                    )
                    self.assertEqual(last_req["headers"].get(auth_hdr), expected_hdr_val)
                    sent_body = json.loads(last_req["body"])
                    self.assertEqual(sent_body["model"], model)
                    self.assertEqual(sent_body["stream"], False)

                # Gemini non-streaming mapping
                c, _, body = unified(
                    {
                        "provider": "gemini",
                        "model": "models/gemini-2.5-flash",
                        "messages": [
                            {"role": "system", "content": system_sentinel},
                            {"role": "user", "content": prompt_sentinel},
                        ],
                        "temperature": 0.3,
                        "max_tokens": 99,
                    }
                )
                self.assertEqual(c, 200, body)
                gem_res = json.loads(body)
                self.assertEqual(gem_res["provider"], "gemini")
                self.assertEqual(gem_res["choices"][0]["message"]["content"], "Unified Gemini reply")
                self.assertEqual(gem_res["usage"]["total_tokens"], 17)
                self.assertEqual(gem_res["provider_metadata"]["cached_content_tokens"], 2)
                gem_req = mock["observed"][-1]
                self.assertEqual(gem_req["path"], "/echo/v1beta/models/gemini-2.5-flash:generateContent")
                self.assertEqual(gem_req["headers"].get("x-goog-api-key"), fx["secrets"]["gemini"])
                gem_payload = json.loads(gem_req["body"])
                self.assertEqual(gem_payload["systemInstruction"]["parts"][0]["text"], system_sentinel)
                self.assertEqual(gem_payload["generationConfig"]["maxOutputTokens"], 99)

                # Key last_used_at touched
                self.assertEqual(
                    self.sql(
                        f"SELECT last_used_at IS NOT NULL FROM api_keys WHERE id = '{fx['key_a_chat_id']}'",
                        fx["db_name"],
                    ),
                    "t",
                )

                # 3. Streaming unified chat across OpenRouter, Sarvam, OpenAI-Compatible, and Gemini
                for provider_slug, model, expected_path, expect_stream_options in [
                    ("openrouter", "openai/gpt-4o-mini", "/echo/v1/chat/completions", True),
                    ("sarvam", "sarvam-m", "/echo/v1/chat/completions", False),
                    ("openai-compatible", "llama-3.3", "/echo/v1/chat/completions", True),
                    ("gemini", "gemini-2.5-flash", "/echo/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse", False),
                ]:
                    c, resp_headers, raw_sse = unified(
                        {
                            "provider": provider_slug,
                            "model": model,
                            "messages": [{"role": "user", "content": prompt_sentinel}],
                            "stream": True,
                        }
                    )
                    self.assertEqual(c, 200, (provider_slug, raw_sse))
                    self.assertIn("text/event-stream", resp_headers.get("Content-Type", ""))
                    sse_text = raw_sse.decode("utf-8")
                    self.assertIn("event: delta\n", sse_text)
                    self.assertIn("event: done\n", sse_text)
                    self.assertIn("data: [DONE]\n\n", sse_text)
                    self.assertIn('"total_tokens":13', sse_text)
                    if provider_slug == "gemini":
                        self.assertIn("Gem ", sse_text)
                        self.assertIn("stream!", sse_text)
                    else:
                        self.assertIn("Hello ", sse_text)
                        self.assertIn("unified!", sse_text)
                    last_req = mock["observed"][-1]
                    self.assertEqual(last_req["path"], expected_path)
                    if provider_slug != "gemini":
                        sent_payload = json.loads(last_req["body"])
                        self.assertEqual("stream_options" in sent_payload, expect_stream_options)

                # 4. Upstream error normalization without body leakage
                c, resp_headers, body = unified(
                    {
                        "provider": "openrouter",
                        "model": "error-429",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                    }
                )
                self.assertEqual(c, 429)
                self.assertEqual(resp_headers.get("Retry-After"), "7")
                self.assertEqual(json.loads(body)["error"]["code"], "RATE_LIMITED")
                self.assertNotIn(b"upstream-rate-secret-sentinel", body)

                c, _, body = unified(
                    {
                        "provider": "openrouter",
                        "model": "error-500",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                    }
                )
                self.assertEqual(c, 502)
                self.assertEqual(json.loads(body)["error"]["code"], "UPSTREAM_UNAVAILABLE")
                self.assertNotIn(b"upstream-500-secret-sentinel", body)

                c, _, body = unified(
                    {
                        "provider": "openrouter",
                        "model": "invalid-json",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                    }
                )
                self.assertEqual(c, 502)
                self.assertEqual(json.loads(body)["error"]["code"], "UPSTREAM_UNAVAILABLE")
                self.assertNotIn(b"upstream-malformed-secret-sentinel", body)

                # 5. Multi-connection ambiguity -> 409 CONFLICT, disambiguated via X-APIMAN-Connection-ID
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

                c, _, body = unified(
                    {
                        "provider": "openrouter",
                        "model": "openai/gpt-4o-mini",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                    }
                )
                self.assertEqual(c, 409)
                self.assertEqual(json.loads(body)["error"]["code"], "CONFLICT")

                c, _, _ = unified(
                    {
                        "provider": "openrouter",
                        "model": "openai/gpt-4o-mini",
                        "messages": [{"role": "user", "content": prompt_sentinel}],
                    },
                    conn_id=fx["conns"]["or2"],
                )
                self.assertEqual(c, 200)
                self.assertEqual(
                    mock["observed"][-1]["headers"].get("authorization"),
                    f"Bearer {fx['secrets']['or2']}",
                )

            # Verify safe usage telemetry events recorded in structured JSON gateway logs
            msg_names = {ev.get("message") for ev in self.gateway_events}
            self.assertIn("unified_chat_response", msg_names)
            self.assertIn("unified_chat_stream_completed", msg_names)

            # Graceful shutdown drains the asynchronous inserts. Each validated
            # request, including a failed HTTP 200 upstream reply, counts once.
            logs = self.sql(
                "SELECT json_agg(g) FROM gateway_request_logs AS g WHERE mode = 'unified'",
                fx["db_name"],
            )
            for sentinel in sentinels:
                if sentinel in logs:
                    self.fail("Sensitive data appeared in unified request analytics")
            rows = json.loads(logs)
            self.assertEqual(len(rows), len({row["request_id"] for row in rows}))
            self.assertEqual(sum(row["success"] for row in rows), 9)
            self.assertCountEqual(
                [(r["error_code"], r["http_status"], r["upstream_status"]) for r in rows if not r["success"]],
                [
                    ("INVALID_REQUEST", 400, None),  # Gemini rejected the model name.
                    ("SCOPE_DENIED", 403, None),
                    ("UNSUPPORTED_CAPABILITY", 400, None),
                    ("CONNECTION_RESOLUTION_FAILED", 403, None),
                    ("RATE_LIMITED", 429, 429),
                    ("UPSTREAM_UNAVAILABLE", 502, 500),
                    ("UPSTREAM_UNAVAILABLE", 502, 200),
                    ("CONNECTION_RESOLUTION_FAILED", 409, None),
                ],
            )

    def test_policies_rate_limits_quotas_budgets_multi_instance_and_cache_outage(self):
        with self.mock_upstream() as mock:
            fx = self.provision_fixture("gw_phase6_db", mock["base_url"])
            sentinels = [
                fx["key_a_all"],
                fx["key_a_chat"],
                *fx["secrets"].values(),
            ]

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

                def mgmt_api(path, method="GET", body=None):
                    hdrs = {
                        "Origin": "http://localhost:1008",
                        "Cookie": f"apiman_session={cookie}",
                    }
                    if method != "GET":
                        hdrs["X-CSRF-Token"] = csrf
                    if body is not None:
                        hdrs["Content-Type"] = "application/json"
                    c, _, b = http_call(
                        mgmt_port,
                        path,
                        method=method,
                        body=json.dumps(body) if body is not None else None,
                        headers=hdrs,
                    )
                    return c, json.loads(b) if b else None

                access_path = (
                    f"/api/v1/organizations/{fx['org_a']}/applications/{fx['app_a_id']}"
                    f"/provider-connections/{fx['conns']['or1']}/access-policy"
                )
                key_all_pol_path = f"/api/v1/organizations/{fx['org_a']}/usage-policies/api_key/{fx['key_a_all_id']}"
                key_chat_pol_path = f"/api/v1/organizations/{fx['org_a']}/usage-policies/api_key/{fx['key_a_chat_id']}"
                app_pol_path = f"/api/v1/organizations/{fx['org_a']}/usage-policies/application/{fx['app_a_id']}"

                with (
                    self.gateway_service(fx["db_url"], secret_sentinels=sentinels) as gw1,
                    self.gateway_service(fx["db_url"], secret_sentinels=sentinels) as gw2,
                ):
                    self.wait_gateway_ready(gw1)
                    self.wait_gateway_ready(gw2)

                    # 1. Route deny > allow (transparent), 0 upstream mock calls on deny.
                    c, _ = mgmt_api(
                        access_path,
                        "PUT",
                        {
                            "allowed_modes": ["transparent", "unified"],
                            "allowed_methods": ["POST"],
                            "allowed_routes": ["/v1/chat/*", "/chat/completions"],
                            "denied_routes": ["/chat/completions"],
                        },
                    )
                    self.assertEqual(c, 200)
                    before = len(mock["observed"])
                    c, _, body = http_call(
                        gw1,
                        "/api/openrouter/chat/completions",
                        "POST",
                        json.dumps({"model": "openai/gpt-4o-mini", "messages": [{"role": "user", "content": "hi"}]}),
                        {"Authorization": f"Bearer {fx['key_a_all']}", "Content-Type": "application/json"},
                    )
                    self.assertEqual(c, 403)
                    self.assertEqual(json.loads(body)["error"]["code"], "ROUTE_DENIED")
                    self.assertEqual(len(mock["observed"]), before)

                    # Update policy to allow /chat/completions and verify /other is denied.
                    c, _ = mgmt_api(
                        access_path,
                        "PUT",
                        {
                            "allowed_modes": ["transparent", "unified"],
                            "allowed_methods": ["POST"],
                            "allowed_routes": ["/chat/completions", "/v1/chat/completions"],
                            "denied_routes": [],
                            "allowed_models": ["openai/gpt-4o-*"],
                            "denied_models": ["openai/gpt-4o-audio*"],
                        },
                    )
                    self.assertEqual(c, 200)

                    c, _, body = http_call(
                        gw1,
                        "/api/openrouter/other",
                        "POST",
                        b"{}",
                        {"Authorization": f"Bearer {fx['key_a_all']}", "Content-Type": "application/json"},
                    )
                    self.assertEqual(c, 403)
                    self.assertEqual(json.loads(body)["error"]["code"], "ROUTE_DENIED")
                    self.assertEqual(len(mock["observed"]), before)

                    # 2. Model deny > allow across unified and transparent modes.
                    for bad_model in ("openai/gpt-4o-audio-preview", "anthropic/claude-3-5-sonnet"):
                        c, _, body = http_call(
                            gw1,
                            "/api/ai/v1/chat/completions",
                            "POST",
                            json.dumps(
                                {
                                    "provider": "openrouter",
                                    "model": bad_model,
                                    "messages": [{"role": "user", "content": "hi"}],
                                }
                            ),
                            {"Authorization": f"Bearer {fx['key_a_chat']}", "Content-Type": "application/json"},
                        )
                        self.assertEqual(c, 403)
                        self.assertEqual(json.loads(body)["error"]["code"], "MODEL_DENIED")

                        c, _, body = http_call(
                            gw2,
                            "/api/openrouter/v1/chat/completions",
                            "POST",
                            json.dumps(
                                {
                                    "model": bad_model,
                                    "messages": [{"role": "user", "content": "hi"}],
                                }
                            ),
                            {"Authorization": f"Bearer {fx['key_a_all']}", "Content-Type": "application/json"},
                        )
                        self.assertEqual(c, 403)
                        self.assertEqual(json.loads(body)["error"]["code"], "MODEL_DENIED")
                    self.assertEqual(len(mock["observed"]), before)

                    # Allowed model succeeds on both modes.
                    c, _, _ = http_call(
                        gw1,
                        "/api/ai/v1/chat/completions",
                        "POST",
                        json.dumps(
                            {
                                "provider": "openrouter",
                                "model": "openai/gpt-4o-mini",
                                "messages": [{"role": "user", "content": "ok"}],
                            }
                        ),
                        {"Authorization": f"Bearer {fx['key_a_chat']}", "Content-Type": "application/json"},
                    )
                    self.assertEqual(c, 200)

                    # Clear access policy so rate/quota/budget checks are uncluttered.
                    c, _ = mgmt_api(access_path, "DELETE")
                    self.assertEqual(c, 204)

                    # 3. Concurrent multi-instance rate limiting in DragonflyDB (3 RPS across gw1 + gw2).
                    c, _ = mgmt_api(
                        key_all_pol_path,
                        "PUT",
                        {"requests_per_second": 3, "requests_per_minute": 100},
                    )
                    self.assertEqual(c, 200)

                    # Align near start of a UTC second so all 6 parallel calls fall in 1 bucket.
                    frac = time.time() % 1.0
                    if frac > 0.25:
                        time.sleep(1.05 - frac)

                    def shoot_rate(port):
                        c_res, hdrs, b_res = http_call(
                            port,
                            "/api/openrouter/v1/chat/completions",
                            "POST",
                            json.dumps({"model": "openai/gpt-4o-mini", "messages": [{"role": "user", "content": "rl"}]}),
                            {"Authorization": f"Bearer {fx['key_a_all']}", "Content-Type": "application/json"},
                        )
                        return c_res, hdrs.get("Retry-After"), json.loads(b_res)

                    with ThreadPoolExecutor(max_workers=6) as pool:
                        results = list(pool.map(shoot_rate, [gw1, gw2, gw1, gw2, gw1, gw2]))
                    ok_count = sum(1 for status_c, _, _ in results if status_c == 200)
                    limited = [r for r in results if r[0] == 429]
                    self.assertLessEqual(ok_count, 3)
                    self.assertGreaterEqual(ok_count, 1)
                    self.assertEqual(ok_count + len(limited), 6)
                    for _, retry_after, err_json in limited:
                        self.assertEqual(err_json["error"]["code"], "RATE_LIMITED")
                        self.assertIsNotNone(retry_after)
                        self.assertGreaterEqual(int(retry_after), 1)

                    c, _ = mgmt_api(key_all_pol_path, "DELETE")
                    self.assertEqual(c, 204)

                    # 4. Daily quota across gw1 + gw2, then DragonflyDB outage fail-closed.
                    c, _ = mgmt_api(key_chat_pol_path, "PUT", {"daily_request_limit": 2})
                    self.assertEqual(c, 200)
                    chat_payload = json.dumps(
                        {
                            "provider": "openrouter",
                            "model": "openai/gpt-4o-mini",
                            "messages": [{"role": "user", "content": "quota"}],
                        }
                    )
                    chat_hdrs = {
                        "Authorization": f"Bearer {fx['key_a_chat']}",
                        "Content-Type": "application/json",
                    }
                    c1, _, _ = http_call(gw1, "/api/ai/v1/chat/completions", "POST", chat_payload, chat_hdrs)
                    self.assertEqual(c1, 200)
                    c2, _, _ = http_call(gw2, "/api/ai/v1/chat/completions", "POST", chat_payload, chat_hdrs)
                    self.assertEqual(c2, 200)
                    before_quota_deny = len(mock["observed"])
                    c3, hdrs3, b3 = http_call(gw1, "/api/ai/v1/chat/completions", "POST", chat_payload, chat_hdrs)
                    self.assertEqual(c3, 429)
                    self.assertEqual(json.loads(b3)["error"]["code"], "QUOTA_EXCEEDED")
                    self.assertIsNotNone(hdrs3.get("Retry-After"))
                    self.assertEqual(len(mock["observed"]), before_quota_deny)

                    # Remove daily quota, set high RPS policy to verify fail-closed outage on cache pause.
                    c, _ = mgmt_api(key_chat_pol_path, "PUT", {"requests_per_minute": 500})
                    self.assertEqual(c, 200)
                    docker("pause", self.dragonfly_container)
                    try:
                        c_down, _, b_down = http_call(gw1, "/api/ai/v1/chat/completions", "POST", chat_payload, chat_hdrs)
                        self.assertEqual(c_down, 503)
                        self.assertEqual(json.loads(b_down)["error"]["code"], "SERVICE_UNAVAILABLE")
                        self.assertEqual(len(mock["observed"]), before_quota_deny)
                    finally:
                        docker("unpause", self.dragonfly_container)
                    self.wait_gateway_ready(gw1)
                    self.wait_gateway_ready(gw2)

                    c, _ = mgmt_api(key_chat_pol_path, "DELETE")
                    self.assertEqual(c, 204)

                    # 5. Concurrent PostgreSQL transactional budget reservation & token reconciliation across gw1 + gw2.
                    c, app_pol = mgmt_api(
                        app_pol_path,
                        "PUT",
                        {
                            "monthly_budget_microusd": 25000,
                            "estimated_request_cost_microusd": 15000,
                            "input_token_cost_microusd_per_1k": 1000,
                            "output_token_cost_microusd_per_1k": 2000,
                        },
                    )
                    self.assertEqual(c, 200)
                    app_pol_id = app_pol["id"]

                    before_budget = len(mock["observed"])
                    def shoot_budget(port):
                        c_b, _, b_b = http_call(
                            port,
                            "/api/ai/v1/chat/completions",
                            "POST",
                            chat_payload,
                            chat_hdrs,
                        )
                        return c_b, json.loads(b_b)

                    with ThreadPoolExecutor(max_workers=2) as pool:
                        b_results = list(pool.map(shoot_budget, [gw1, gw2]))
                    b_statuses = sorted(r[0] for r in b_results)
                    self.assertEqual(b_statuses, [200, 402])
                    denied_payload = next(r[1] for r in b_results if r[0] == 402)
                    self.assertEqual(denied_payload["error"]["code"], "SPEND_LIMIT_EXCEEDED")
                    # Exactly 1 upstream mock call happened; the losing reservation never called upstream.
                    self.assertEqual(len(mock["observed"]), before_budget + 1)

                    # Mock returns usage: prompt_tokens=12 (12*1000/1000=12), completion_tokens=6 (6*2000/1000=12) => settled=24.
                    c_st, status_json = mgmt_api(
                        f"/api/v1/organizations/{fx['org_a']}/usage-policies/{app_pol_id}/budget",
                        "GET",
                    )
                    self.assertEqual(c_st, 200)
                    self.assertEqual(status_json["reserved_microusd"], 0)
                    self.assertEqual(status_json["settled_microusd"], 24)
                    self.assertEqual(status_json["remaining_microusd"], 24976)

                    # Raise estimated_request_cost_microusd to 25000 (24 + 25000 > 25000) -> deterministic 402 before upstream.
                    c, _ = mgmt_api(
                        app_pol_path,
                        "PUT",
                        {
                            "monthly_budget_microusd": 25000,
                            "estimated_request_cost_microusd": 25000,
                            "input_token_cost_microusd_per_1k": 1000,
                            "output_token_cost_microusd_per_1k": 2000,
                        },
                    )
                    self.assertEqual(c, 200)
                    c_over, _, b_over = http_call(gw2, "/api/ai/v1/chat/completions", "POST", chat_payload, chat_hdrs)
                    self.assertEqual(c_over, 402)
                    self.assertEqual(json.loads(b_over)["error"]["code"], "SPEND_LIMIT_EXCEEDED")
                    self.assertEqual(len(mock["observed"]), before_budget + 1)

    def test_wati_document_archive(self):
        import importlib.util
        from pathlib import Path
        path = Path(__file__).resolve().parents[2] / "deploy/document-reader/reader.py"
        spec = importlib.util.spec_from_file_location("reader", path)
        reader = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(reader)
        with self.mock_upstream() as mock, ThreadingHTTPServer(("127.0.0.1", 0), reader.Handler) as service:
            threading.Thread(target=service.serve_forever, daemon=True).start()
            self.addCleanup(service.shutdown)
            fx = self.provision_fixture("archive_db", mock["base_url"])
            org = fx["org_a"]
            with self.management_service(fx["db_url"]) as port, self.gateway_service(
                fx["db_url"], APIMAN_WATI_ARCHIVE_ORGS=org, APIMAN_TEST_READER_PORT=str(service.server_port),
                secret_sentinels=("Synthetic Patient",)
            ) as gw:
                self.wait_gateway_ready(gw)
                code, headers, data = http_call(port, "/api/v1/auth/login", "POST",
                    json.dumps({"email": "alpha-admin@apiman.test", "password": fx["admin_pw"]}),
                    {"Content-Type": "application/json", "Origin": "http://localhost:1008"})
                self.assertEqual(code, 200)
                auth = {"Origin": "http://localhost:1008", "Cookie": f"apiman_session={extract_cookie(headers)}",
                        "X-CSRF-Token": json.loads(data)["csrf_token"], "Content-Type": "application/json"}
                base = f"/api/v1/organizations/{org}"
                pw = "Archive-Test-Pass123"
                status, _, _ = http_call(port, base + "/provider-apps", "POST",
                    json.dumps(dict(provider_slug="wati",name="archiveapp",password=pw)),auth)
                self.assertEqual(status, 201)
                report = ("PATIENT\nSynthetic Patient\nIP No. : 999001\nUHID: AB-12345\n"
                          "Packed Cell Volume 31.5 L % 34 - 45\nUrine Glucose Negative\n"
                          "Hb 13.1 g/dL\nHbA1c 6.2 %")
                body = ('--test\r\nContent-Disposition: form-data; name="file"; filename="demo.txt"\r\n\r\n'
                        + report + '\r\n--test--\r\n')
                status, _, _ = http_call(gw,"/wati/archiveapp/api/v1/sendSessionFile/910000000001","POST",body,
                    {"Authorization": f"Bearer {pw}", "Content-Type": "multipart/form-data; boundary=test"})
                self.assertEqual(status, 200)
                for _ in range(25):
                    state = self.sql("SELECT status FROM wati_documents", "archive_db")
                    if state == "indexed":
                        break
                    time.sleep(.3)
                self.assertEqual(state, "indexed")
                self.assertEqual(self.sql("SELECT position('Synthetic Patient'::bytea in original) FROM wati_documents", "archive_db"), "0")
                def search(term, op, value=None, patient=None, expected=200):
                    payload = dict(action="search",term=term,op=op,value=value,until=int(time.time()*1000)+10000)
                    if patient is not None:
                        payload["patient"] = patient
                    c, _, result = http_call(port,base+"/wati/documents","POST",json.dumps(payload),auth)
                    self.assertEqual(c, expected)
                    if c == 200:
                        return json.loads(result)["items"]
                row, = search("packed cell volume","gt",30)
                self.assertEqual(row["patient"],"Synthetic Patient")
                self.assertEqual(row["phone"],"910000000001")
                self.assertEqual(row["value"],"31.5")
                self.assertEqual(search("packed cell volume","gt",32),[])
                self.assertEqual(search("IP999001","ip")[0]["id"],row["id"])
                self.assertEqual(search("urine glucose","negative")[0]["id"],row["id"])
                self.assertEqual(search("hemoglobin", "lt", 14)[0]["value"], "13.1")
                self.assertEqual(search("hba1c", "gt", 6)[0]["value"], "6.2")
                self.assertEqual(search("*", "patients")[0]["ip"], "IP999001")
                self.assertEqual(search("synthetic patient", "name")[0]["id"], row["id"])
                self.assertEqual(search("synthetic pat", "name"), [])
                self.assertEqual(search("ab-12345", "uhid")[0]["line"], "UHID: AB-12345")
                self.assertEqual(search("AB-1234", "uhid"), [])
                self.assertEqual(search("0000000001", "phone")[0]["id"], row["id"])
                self.assertEqual(search("0000000002", "phone"), [])
                for key, term in [("ip", "IP999001"), ("uhid", "AB-12345"), ("name", "Synthetic Patient")]:
                    patient = dict(op=key, term=term)
                    self.assertEqual(search("hemoglobin", "lt", 14, patient)[0]["value"], "13.1")
                self.assertEqual(search("hemoglobin", "text", patient=dict(op="ip", term="IP999002")), [])
                search("hemoglobin", "text", patient=dict(op="phone", term="910000000001"), expected=400)
                search("hemoglobin", "text", patient=dict(op="ip", term="IP"), expected=400)
                search("*", "all", patient=dict(op="ip", term="IP999001"), expected=400)
                payload = json.dumps(dict(action="download",id=row["id"]))
                c, _, original = http_call(port,base+"/wati/documents","POST",payload,auth)
                self.assertEqual(c,200)
                self.assertEqual(original,report.encode())
                other = f"/api/v1/organizations/{fx['org_b']}/wati/documents"
                self.assertIn(http_call(port,other,"POST",payload,auth)[0],(403,404))

    def test_app_scoped_wati_proxy_bearer_password_and_analytics(self):
        with self.mock_upstream() as mock:
            fx = self.provision_fixture("gw_wati_app_db", mock["base_url"])
            ipreport_pw_1 = "IpReportSecret!111"
            ipreport_pw_2 = "IpReportSecret!222"
            sentinels = [
                ipreport_pw_1,
                ipreport_pw_2,
                fx["key_a_all"],
                *fx["secrets"].values(),
            ]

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

                def mgmt_api(path, method="GET", body=None):
                    hdrs = {
                        "Origin": "http://localhost:1008",
                        "Cookie": f"apiman_session={cookie}",
                    }
                    if method != "GET":
                        hdrs["X-CSRF-Token"] = csrf
                    if body is not None:
                        hdrs["Content-Type"] = "application/json"
                    c, _, b = http_call(
                        mgmt_port,
                        path,
                        method=method,
                        body=json.dumps(body) if body is not None else None,
                        headers=hdrs,
                    )
                    return c, json.loads(b) if b else None

                # Provision second-level WATI app ("ipreport") with custom password via management API.
                c, app_obj = mgmt_api(
                    f"/api/v1/organizations/{fx['org_a']}/provider-apps",
                    "POST",
                    {
                        "provider_slug": "wati",
                        "name": "ipreport",
                        "password": ipreport_pw_1,
                    },
                )
                self.assertEqual(c, 201)
                self.assertEqual(app_obj["slug"], "ipreport")
                self.assertEqual(app_obj["gateway_path_prefix"], "/wati/ipreport/api/")
                ipreport_id = app_obj["application_id"]

                with self.gateway_service(fx["db_url"], secret_sentinels=sentinels, APIMAN_CAPTURE_JSON="1") as gw_port:
                    self.wait_gateway_ready(gw_port)

                    # 1. Wrong Bearer password -> 401 INVALID_API_KEY; key from alpha-app on ipreport -> 403 FORBIDDEN.
                    c, _, b = http_call(
                        gw_port,
                        "/wati/ipreport/api/v1/getMessageTemplates",
                        "GET",
                        headers={"Authorization": "Bearer wrong-password-123"},
                    )
                    self.assertEqual(c, 401)
                    self.assertEqual(json.loads(b)["error"]["code"], "INVALID_API_KEY")

                    c, _, b = http_call(
                        gw_port,
                        "/wati/ipreport/api/v1/getMessageTemplates",
                        "GET",
                        headers={"Authorization": f"Bearer {fx['key_a_all']}"},
                    )
                    self.assertEqual(c, 403)
                    self.assertEqual(json.loads(b)["error"]["code"], "FORBIDDEN")

                    # 2. Successful GET & POST template calls via /wati/ipreport/api/...
                    c, _, body_ok = http_call(
                        gw_port,
                        "/wati/ipreport/api/v1/sendTemplateMessage?whatsappNumber=911234567890",
                        "POST",
                        json.dumps({"template_name": "ip_alert_v1", "broadcast_name": "b1", "parameters": [{"name": "name", "value": "Demo"}]}),
                        {
                            "Authorization": f"Bearer {ipreport_pw_1}",
                            "Content-Type": "application/json",
                        },
                    )
                    self.assertEqual(c, 200)
                    self.assertTrue(json.loads(body_ok)["result"])
                    last_mock = mock["observed"][-1]
                    self.assertEqual(
                        last_mock["path"],
                        "/echo/api/v1/sendTemplateMessage?whatsappNumber=911234567890",
                    )
                    self.assertEqual(
                        last_mock["headers"].get("authorization"),
                        f"Bearer {fx['secrets']['wati']}",
                    )

                    # 3. WATI soft failure (HTTP 200 with result: false) and HTTP 400 failure.
                    c, _, _ = http_call(
                        gw_port,
                        "/wati/ipreport/api/v1/sendTemplateMessage?whatsappNumber=911234567890",
                        "POST",
                        json.dumps({"template_name": "ip_broken_v1", "broadcast_name": "fail-soft"}),
                        {
                            "Authorization": f"Bearer {ipreport_pw_1}",
                            "Content-Type": "application/json",
                        },
                    )
                    self.assertEqual(c, 200)

                    c, _, _ = http_call(
                        gw_port,
                        "/wati/ipreport/api/v1/sendTemplateMessage?whatsappNumber=0000",
                        "POST",
                        json.dumps({"template_name": "ip_broken_v1", "broadcast_name": "fail-http"}),
                        {
                            "Authorization": f"Bearer {ipreport_pw_1}",
                            "Content-Type": "application/json",
                        },
                    )
                    self.assertEqual(c, 400)

                    # Rotate app password -> old password immediately returns 401, new password works!
                    c, _ = mgmt_api(
                        f"/api/v1/organizations/{fx['org_a']}/applications/{ipreport_id}/password",
                        "POST",
                        {"password": ipreport_pw_2},
                    )
                    self.assertEqual(c, 200)

                    c, _, _ = http_call(
                        gw_port,
                        "/wati/ipreport/api/v1/getMessageTemplates",
                        "GET",
                        headers={"Authorization": f"Bearer {ipreport_pw_1}"},
                    )
                    self.assertEqual(c, 401)

                    c, _, _ = http_call(
                        gw_port,
                        "/wati/ipreport/api/v1/getMessageTemplates",
                        "GET",
                        headers={"Authorization": f"Bearer {ipreport_pw_2}"},
                    )
                    self.assertEqual(c, 200)

                # Poll briefly for spawned analytics inserts, then inspect management analytics endpoints.
                summary = None
                for _ in range(30):
                    c_sum, summary = mgmt_api(
                        f"/api/v1/organizations/{fx['org_a']}/analytics/summary?provider_slug=wati&application_id={ipreport_id}",
                        "GET",
                    )
                    self.assertEqual(c_sum, 200)
                    if summary["totals"]["total_calls"] >= 4:
                        break
                    time.sleep(0.1)

                self.assertEqual(summary["totals"]["total_calls"], 4)
                self.assertEqual(summary["totals"]["success_calls"], 2)
                self.assertEqual(summary["totals"]["failed_calls"], 2)

                # The send and list APIs have separate counters even though
                # only sends carry a named template.
                operations = {row["operation_id"]: row for row in summary["by_endpoint"]}
                self.assertEqual(set(operations), {"sendtemplatemessage", "getmessagetemplates"})
                self.assertEqual(operations["sendtemplatemessage"]["operation_name"], "Send template message (v1)")
                self.assertEqual(operations["sendtemplatemessage"]["total_calls"], 3)
                self.assertEqual(operations["sendtemplatemessage"]["failed_calls"], 2)
                self.assertEqual(operations["getmessagetemplates"]["operation_name"], "List templates (v1)")
                self.assertEqual(operations["getmessagetemplates"]["success_calls"], 1)

                tpl_map = {t["template_name"]: t for t in summary["by_template"]}
                self.assertEqual(tpl_map["ip_alert_v1"]["success_calls"], 1)
                self.assertEqual(tpl_map["ip_alert_v1"]["failed_calls"], 0)
                self.assertEqual(tpl_map["ip_broken_v1"]["total_calls"], 2)
                self.assertEqual(tpl_map["ip_broken_v1"]["failed_calls"], 2)

                err_codes = {f["error_code"]: f for f in summary["by_failure"]}
                self.assertIn("WATI_RESULT_FALSE", err_codes)
                self.assertEqual(err_codes["WATI_RESULT_FALSE"]["failure_reason"], "Template not approved")
                self.assertIn("UPSTREAM_HTTP_400", err_codes)
                self.assertEqual(err_codes["UPSTREAM_HTTP_400"]["failure_reason"], "Invalid whatsappNumber")

                c_req, reqs = mgmt_api(
                    f"/api/v1/organizations/{fx['org_a']}/analytics/requests?provider_slug=wati&application_id={ipreport_id}&outcome=failed",
                    "GET",
                )
                self.assertEqual(c_req, 200)
                self.assertEqual(len(reqs["items"]), 2)
                code, successes = mgmt_api(
                    f"/api/v1/organizations/{fx['org_a']}/analytics/requests?application_id={ipreport_id}&outcome=success"
                )
                self.assertEqual(code, 200)
                sent = next(row for row in successes["items"] if row["template_name"] == "ip_alert_v1")
                self.assertEqual(sent["exchange"]["request"]["query"]["whatsappNumber"], "911234567890")
                self.assertEqual(sent["exchange"]["request"]["body"]["broadcast_name"], "b1")
                self.assertEqual(sent["exchange"]["request"]["templateBody"], "Hello {{name}}")
                self.assertEqual(sent["exchange"]["request"]["body"]["parameters"][0]["value"], "Demo")
                self.assertTrue(sent["exchange"]["response"]["result"])
                self.assertNotIn(ipreport_pw_1, str(successes))

                org = f"/api/v1/organizations/{fx['org_a']}"
                templates = (
                    f"{org}/provider-connections/{fx['conns']['wati']}/wati/templates"
                )
                c, result = mgmt_api(templates)
                self.assertEqual(c, 200)
                self.assertEqual(result["items"][0]["parameters"], ["name"])
                self.assertNotIn("private-example", str(result))
                self.assertNotIn(fx["secrets"]["wati"], str(result))
                self.assertIn(
                    "page_number=1&page_size=20", mock["observed"][-1]["path"]
                )
                draft = {
                    "name": "order_update",
                    "category": "UTILITY",
                    "language": "en",
                    "body": "Hello {{name}}",
                    "examples": {"name": "Sam"},
                }
                self.assertEqual(
                    mgmt_api(templates, "POST", {**draft, "examples": {}})[0], 400
                )
                self.assertEqual(
                    mgmt_api(templates, "POST", draft), (201, {"submitted": True})
                )
                self.assertEqual(
                    json.loads(mock["observed"][-1]["body"])["customParams"],
                    [{"paramName": "name", "paramValue": "Sam"}],
                )
                self.assertEqual(
                    mock["observed"][-1]["headers"]["authorization"],
                    f"Bearer {fx['secrets']['wati']}",
                )
                self.assertEqual(
                    mgmt_api(templates.replace(fx["org_a"], fx["org_b"]))[0], 404
                )
                endpoints = f"{org}/applications/{ipreport_id}/wati/endpoints"
                policy = {"operation": "sendsessionmessage", "requests_per_minute": 2}
                for invalid in ({"requests_per_minute": 0}, {"operation": "bogus"}):
                    self.assertEqual(
                        mgmt_api(endpoints, "PUT", {**policy, **invalid})[0], 400
                    )
                self.assertEqual(mgmt_api(endpoints, "PUT", policy), (200, policy))
                c, catalog = mgmt_api(endpoints)
                self.assertEqual(c, 200)
                by_id = {row["operation"]["id"]: row for row in catalog["items"]}
                self.assertEqual(by_id["sendsessionmessage"]["requests_per_minute"], 2)
                self.assertEqual(by_id["sendtemplatemessage"]["calls"], 3)
                self.assertEqual(by_id["sendtemplatemessage"]["failed"], 2)

                with self.gateway_service(
                    fx["db_url"], secret_sentinels=sentinels
                ) as gw:
                    self.wait_gateway_ready(gw)

                    def send(index):
                        return http_call(
                            gw,
                            f"/wati/ipreport/api/v1/sendSessionMessage/91944433322{index}?messageText=hello",
                            "POST",
                            headers={"Authorization": f"Bearer {ipreport_pw_2}"},
                        )[0]

                    # Run away from the fixed window rollover.
                    if time.time() % 60 > 56:
                        time.sleep(4)
                    before = len(mock["observed"])
                    with ThreadPoolExecutor(max_workers=4) as workers:
                        self.assertEqual(
                            sorted(workers.map(send, range(4))), [200, 200, 429, 429]
                        )
                    self.assertEqual(len(mock["observed"]), before + 2)
                    # A different application and an unrelated operation keep working.
                    self.assertEqual(
                        http_call(
                            gw,
                            "/api/wati/api/V1/sendSessionMessage/919411111111/",
                            "POST",
                            headers={"Authorization": f"Bearer {fx['key_a_all']}"},
                        )[0],
                        200,
                    )
                    self.assertEqual(
                        http_call(
                            gw,
                            "/wati/ipreport/api/ext/v3/messageTemplates/send",
                            "POST",
                            json.dumps({"template_name": "order_update"}),
                            {
                                "Authorization": f"Bearer {ipreport_pw_2}",
                                "Content-Type": "application/json",
                            },
                        )[0],
                        200,
                    )
                    path = f"{org}/analytics/requests?provider_slug=wati&application_id={ipreport_id}&operation=sendsessionmessage"
                    for _ in range(30):
                        c, logs = mgmt_api(path)
                        if c == 200 and len(logs["items"]) == 4:
                            break
                        time.sleep(0.1)
                    self.assertEqual(len(logs["items"]), 4)
                    self.assertNotIn("91944433322", str(logs))
                    self.assertNotIn("messageText", str(logs))
                    self.assertEqual(
                        {row["application_slug"] for row in logs["items"]}, {"ipreport"}
                    )
                    self.assertEqual(
                        sum(r["http_status"] == 429 for r in logs["items"]), 2
                    )
                    cursor = logs["items"][1]["id"]
                    self.assertEqual(
                        mgmt_api(path + "&before_id=" + cursor)[1]["items"],
                        logs["items"][2:],
                    )
                    self.assertEqual(
                        mgmt_api(
                            endpoints, "PUT", {**policy, "requests_per_minute": None}
                        )[0],
                        200,
                    )
                    self.assertEqual(send(5), 200)
                    before = len(mock["observed"])
                    self.assertEqual(
                        http_call(
                            gw,
                            "/wati/ipreport/api/v1/rotateToken",
                            "POST",
                            headers={"Authorization": f"Bearer {ipreport_pw_2}"},
                        )[0],
                        403,
                    )
                    self.assertEqual(len(mock["observed"]), before)
                # Both gateway routes contribute to the same operation even
                # when the case, trailing slash and recipient differ.
                c, sessions = mgmt_api(
                    f"{org}/analytics/summary?provider_slug=wati&operation=sendsessionmessage"
                )
                self.assertEqual(c, 200)
                self.assertEqual(sessions["totals"]["total_calls"], 6)
                self.assertEqual(sessions["totals"]["failed_calls"], 2)
                self.assertEqual(len(sessions["by_application"]), 2)
                self.assertEqual(
                    [row["route_path"] for row in sessions["by_endpoint"]],
                    ["/api/v1/sendSessionMessage/{target}"],
                )
                self.assertNotIn("919411111111", str(sessions))
                self.assertEqual(
                    self.sql(
                        "SELECT count(*) FROM audit_logs WHERE action='wati.endpoint_limit.updated'",
                        fx["db_name"],
                    ),
                    "2",
                )

                # Per-service hourly rate limit configured via application_service enforces immediately
                # and updates cleanly via usage-policies API.
                c_svcs, svc_list = mgmt_api(f"{org}/applications/{ipreport_id}/services")
                self.assertEqual(c_svcs, 200)
                self.assertEqual(len(svc_list["items"]), 1)
                wati_svc = svc_list["items"][0]
                self.assertEqual(wati_svc["provider_slug"], "wati")
                self.assertGreaterEqual(wati_svc["total_calls"], 6)
                svc_pol_url = f"{org}/usage-policies/application_service/{wati_svc['id']}"
                self.assertEqual(
                    mgmt_api(svc_pol_url, "PUT", {"requests_per_hour": 1})[0],
                    200,
                )
                with self.gateway_service(
                    fx["db_url"], secret_sentinels=sentinels
                ) as gw2:
                    self.wait_gateway_ready(gw2)
                    tpl_path = "/wati/ipreport/api/v1/sendTemplateMessage?whatsappNumber=919444333229"
                    tpl_body = json.dumps(
                        {"template_name": "ip_alert_v1", "parameters": []}
                    )
                    tpl_headers = {
                        "Authorization": f"Bearer {ipreport_pw_2}",
                        "Content-Type": "application/json",
                    }
                    self.assertEqual(
                        http_call(gw2, tpl_path, "POST", tpl_body, tpl_headers)[0], 200
                    )
                    self.assertEqual(
                        http_call(gw2, tpl_path, "POST", tpl_body, tpl_headers)[0], 429
                    )
                    self.assertEqual(
                        mgmt_api(svc_pol_url, "PUT", {"requests_per_hour": 100})[0],
                        200,
                    )
                    self.assertEqual(
                        http_call(gw2, tpl_path, "POST", tpl_body, tpl_headers)[0], 200
                    )


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: gateway.py <management-api-binary> <gateway-binary>")
    management_binary = os.path.abspath(sys.argv[1])
    gateway_binary = os.path.abspath(sys.argv[2])
    sys.argv = [sys.argv[0]]
    unittest.main(verbosity=2)
