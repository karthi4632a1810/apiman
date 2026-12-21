"""Exercise the actual management binary with an isolated PostgreSQL 17 server."""

import json
import os
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import threading
import unittest
from contextlib import contextmanager
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlencode
from uuid import uuid4


def docker(*args, **kwargs):
    return subprocess.check_output(["docker", *args], text=True, timeout=120, **kwargs).strip()


def request(port, path, method="GET", body=None, headers=None):
    conn = HTTPConnection("127.0.0.1", port, timeout=6)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        response = conn.getresponse()
        # The complete WATI operation catalog exceeds the API request body cap.
        max_bytes = 128 * 1024
        payload = response.read(max_bytes + 1)
        if len(payload) > max_bytes:
            raise AssertionError("Unexpectedly large management test response")
        return response.status, response.headers, payload
    finally:
        conn.close()


def extract_cookie(headers):
    for header in headers.get_all("Set-Cookie") or []:
        first = header.split(";", 1)[0].strip()
        if first.startswith("apiman_session="):
            return first.split("=", 1)[1]
    return None


class ManagementTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.password = secrets.token_hex(24)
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

    def run_cli(self, *args, stdin_text=None, **settings):
        env = {
            "APIMAN_ENV": "test",
            "DATABASE_URL": self.url,
            "RUST_LOG": "info",
        }
        env.update(settings)
        with tempfile.TemporaryDirectory() as cwd:
            return subprocess.run(
                [binary, *args],
                cwd=cwd,
                env=env,
                input=stdin_text,
                text=True,
                capture_output=True,
                timeout=30,
                check=False,
            )

    @contextmanager
    def service(self, expected_error=None, secret_sentinels=(), **settings):
        with socket.socket() as available:
            available.bind(("127.0.0.1", 0))
            port = available.getsockname()[1]
        # No inherited application environment or repository .env.
        env = {
            "MANAGEMENT_HOST": "127.0.0.1",
            "MANAGEMENT_PORT": str(port),
            "APIMAN_ENV": "test",
            "DATABASE_URL": self.url,
            "MANAGEMENT_DB_MAX_CONNECTIONS": "2",
            "RUST_LOG": "trace",
        }
        env.update(settings)
        with tempfile.TemporaryDirectory() as cwd, tempfile.TemporaryFile() as logs:
            proc = subprocess.Popen(
                [binary],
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
                        self.fail("management API shutdown timed out")
                logs.seek(0)
                output = logs.read().decode()
                if self.password in output or "postgres://" in output:
                    self.fail("database credential or connection string appeared in service logs")
                for sentinel in secret_sentinels:
                    if sentinel and sentinel in output:
                        self.fail("sensitive sentinel appeared in service logs")
                self.events = [json.loads(line) for line in output.splitlines()]
                self.assertTrue(self.events)
                for event in self.events:
                    self.assertEqual(event["service"], "management-api")
                if expected_error:
                    self.assertIn(expected_error, output)
                else:
                    self.assertEqual(proc.returncode, 0, output)

    def wait_ready(self, port):
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline:
            try:
                code, _, body = request(port, "/health/ready")
            except ConnectionRefusedError:
                time.sleep(0.1)
                continue
            if code == 200:
                self.assertEqual(json.loads(body), {"service": "management-api", "status": "ready"})
                return
            time.sleep(0.1)
        self.fail("management API did not become ready")

    def login(self, port, email, password, origin="http://localhost:1008", headers=None):
        req_headers = {"Content-Type": "application/json"}
        if origin is not None:
            req_headers["Origin"] = origin
        if headers:
            req_headers.update(headers)
        code, resp_headers, body = request(
            port,
            "/api/v1/auth/login",
            method="POST",
            body=json.dumps({"email": email, "password": password}),
            headers=req_headers,
        )
        return code, resp_headers, json.loads(body), extract_cookie(resp_headers)

    def test_error_ids_and_redacted_json_trace(self):
        self.sql("CREATE DATABASE http_contract")
        url = self.url.replace("/postgres?", "/http_contract?")
        correlation = str(uuid4())
        with self.service(DATABASE_URL=url) as port:
            self.wait_ready(port)
            code, resp_headers, body = request(
                port,
                f"/unknown/{self.password}?token={self.password}",
                method="POST",
                body=self.password,
                headers={
                    "Authorization": f"Bearer {self.password}",
                    "X-Request-ID": self.password,
                    "X-Correlation-ID": correlation,
                },
            )
            self.assertEqual(code, 404)
            error = json.loads(body)["error"]
            self.assertEqual(error["request_id"], resp_headers.get("X-Request-ID"))
            self.assertEqual(error["correlation_id"], correlation)
            self.assertEqual(resp_headers.get("X-Correlation-ID"), correlation)
        events = [e for e in self.events if e.get("request_id") == error["request_id"]]
        self.assertEqual(len(events), 1)
        event = events[0]
        self.assertEqual(event["correlation_id"], correlation)
        self.assertEqual(event["route"], "unmatched")
        self.assertEqual(event["error_code"], "NOT_FOUND")
        self.assertEqual(event["status"], 404)
        self.assertGreaterEqual(event["latency_ms"], 0)

    def test_invalid_configuration_and_bad_credentials(self):
        cases = [
            ("DATABASE_URL", {"DATABASE_URL": ""}),
            ("DATABASE_URL", {"DATABASE_URL": self.url + "&unknown=" + self.password}),
            ("MANAGEMENT_PORT", {"MANAGEMENT_PORT": "0"}),
            ("MANAGEMENT_HOST", {"MANAGEMENT_HOST": "invalid"}),
            ("APIMAN_ENV", {"APIMAN_ENV": "bad environment"}),
            ("MANAGEMENT_DB_MAX_CONNECTIONS", {"MANAGEMENT_DB_MAX_CONNECTIONS": "0"}),
            ("sslmode=verify-full", {"APIMAN_ENV": "production"}),
            (
                "MANAGEMENT_ALLOWED_ORIGINS",
                {
                    "APIMAN_ENV": "production",
                    "DATABASE_URL": self.url.replace("sslmode=disable", "sslmode=verify-full"),
                },
            ),
            (
                "must use https",
                {
                    "APIMAN_ENV": "production",
                    "DATABASE_URL": self.url.replace("sslmode=disable", "sslmode=verify-full"),
                    "MANAGEMENT_ALLOWED_ORIGINS": "http://console.example.invalid",
                },
            ),
            (
                "MANAGEMENT_COOKIE_SECURE",
                {
                    "APIMAN_ENV": "production",
                    "DATABASE_URL": self.url.replace("sslmode=disable", "sslmode=verify-full"),
                    "MANAGEMENT_ALLOWED_ORIGINS": "https://console.example.invalid",
                    "MANAGEMENT_COOKIE_SECURE": "false",
                },
            ),
            (
                "APIMAN_MASTER_KEY",
                {
                    "APIMAN_ENV": "production",
                    "DATABASE_URL": self.url.replace("sslmode=disable", "sslmode=verify-full"),
                    "MANAGEMENT_ALLOWED_ORIGINS": "https://console.example.invalid",
                },
            ),
            (
                "APIMAN_MASTER_KEY",
                {
                    "APIMAN_ENV": "production",
                    "DATABASE_URL": self.url.replace("sslmode=disable", "sslmode=verify-full"),
                    "MANAGEMENT_ALLOWED_ORIGINS": "https://console.example.invalid",
                    "APIMAN_MASTER_KEY": "replace_with_a_random_32_byte_or_longer_secret",
                },
            ),
            (
                "MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS",
                {
                    "APIMAN_ENV": "production",
                    "DATABASE_URL": self.url.replace("sslmode=disable", "sslmode=verify-full"),
                    "MANAGEMENT_ALLOWED_ORIGINS": "https://console.example.invalid",
                    "APIMAN_MASTER_KEY": "test-production-master-key-at-least-32-bytes",
                    "MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS": "true",
                },
            ),
            (
                "authentication failed",
                {"DATABASE_URL": self.url.replace(self.password, self.password + "x")},
            ),
        ]
        for error, settings in cases:
            with self.subTest(error=error), self.service(error, **settings):
                pass

    def test_manual_schema_requires_verified_history(self):
        self.sql("CREATE DATABASE legacy")
        self.sql("CREATE DATABASE reference")
        migrations = Path(__file__).resolve().parents[1] / "migrations"
        for migration in sorted(migrations.glob("*.sql")):
            self.sql(migration.read_text(), "legacy")
        self.sql("INSERT INTO organizations(name, slug) VALUES ('Legacy', 'legacy')", "legacy")
        legacy = self.url.replace("/postgres?", "/legacy?")
        with self.service("existing schema lacks SQLx history", DATABASE_URL=legacy):
            pass
        self.assertEqual(self.sql("SELECT count(*) FROM _sqlx_migrations", "legacy"), "0")

        with self.service(DATABASE_URL=self.url.replace("/postgres?", "/reference?")) as port:
            self.wait_ready(port)

        def schema(database):
            dump = docker(
                "exec",
                self.container,
                "pg_dump",
                "-U",
                "postgres",
                "--schema-only",
                "--no-owner",
                "--no-privileges",
                "-d",
                database,
            )
            # pg_dump emits a different random psql restrict key each run.
            return [
                line
                for line in dump.splitlines()
                if not line.startswith(("\\restrict ", "\\unrestrict "))
            ]

        self.assertEqual(schema("legacy"), schema("reference"))
        self.assertEqual(self.sql("SELECT count(*) FROM providers", "legacy"), "7")
        history = self.sql(
            "COPY (SELECT version, description, success, checksum, -1 "
            "FROM public._sqlx_migrations ORDER BY version) TO STDOUT",
            "reference",
        )
        self.sql(
            "COPY public._sqlx_migrations (version, description, success, checksum, execution_time) "
            "FROM STDIN;\n" + history + "\n\\.\n",
            "legacy",
        )
        with self.service(DATABASE_URL=legacy) as port:
            self.wait_ready(port)
            self.assertEqual(self.sql("SELECT slug FROM organizations", "legacy"), "legacy")

    def test_production_tls_requires_a_trusted_certificate(self):
        self.sql("CREATE DATABASE tls")
        with tempfile.TemporaryDirectory() as folder:
            cert = Path(folder) / "server.crt"
            key = Path(folder) / "server.key"
            subprocess.run(
                [
                    "openssl",
                    "req",
                    "-x509",
                    "-newkey",
                    "rsa:2048",
                    "-nodes",
                    "-days",
                    "1",
                    "-subj",
                    "/CN=localhost",
                    "-addext",
                    "subjectAltName=IP:127.0.0.1",
                    "-addext",
                    "basicConstraints=critical,CA:FALSE",
                    "-keyout",
                    key,
                    "-out",
                    cert,
                ],
                capture_output=True,
                check=True,
                timeout=15,
            )
            for file in (key, cert):
                docker(
                    "exec",
                    "-i",
                    "-u",
                    "postgres",
                    self.container,
                    "sh",
                    "-ec",
                    'umask 077; cat > "$PGDATA/$1"',
                    "sh",
                    file.name,
                    input=file.read_text(),
                )
            self.sql("ALTER SYSTEM SET ssl = 'on'; SELECT pg_reload_conf()")
            for _ in range(20):
                if self.sql("SHOW ssl") == "on":
                    break
                time.sleep(0.1)
            else:
                self.fail("PostgreSQL did not enable TLS")

            url = self.url.replace("/postgres?sslmode=disable", "/tls?sslmode=verify-full")
            prod_origin = "https://console.example.invalid"
            prod_master_key = secrets.token_hex(32)
            with self.service(
                "connection failed",
                APIMAN_ENV="production",
                DATABASE_URL=url,
                MANAGEMENT_ALLOWED_ORIGINS=prod_origin,
                APIMAN_MASTER_KEY=prod_master_key,
            ):
                pass
            admin_pw = "ProdTlsAdminPass!2026"
            tls_bootstrap = self.run_cli(
                "bootstrap-admin",
                "--stdin-json",
                stdin_text=json.dumps(
                    {
                        "organization_name": "TLS Org",
                        "organization_slug": "tls-org",
                        "email": "tls-admin@example.invalid",
                        "display_name": "TLS Admin",
                        "password": admin_pw,
                    }
                ),
                APIMAN_ENV="production",
                DATABASE_URL=f"{url}&sslrootcert={cert}",
            )
            self.assertEqual(tls_bootstrap.returncode, 0, tls_bootstrap.stderr)
            with self.service(
                APIMAN_ENV="production",
                DATABASE_URL=f"{url}&sslrootcert={cert}",
                MANAGEMENT_ALLOWED_ORIGINS=prod_origin,
                APIMAN_MASTER_KEY=prod_master_key,
                secret_sentinels=(admin_pw, prod_master_key),
            ) as port:
                self.wait_ready(port)
                self.assertEqual(
                    self.sql(
                        "SELECT ssl FROM pg_stat_ssl JOIN pg_stat_activity USING (pid) "
                        "WHERE datname = 'tls' AND application_name = 'apiman-management-api' LIMIT 1"
                    ),
                    "t",
                )
                code, headers, _, token = self.login(
                    port,
                    "tls-admin@example.invalid",
                    admin_pw,
                    origin=prod_origin,
                )
                self.assertEqual(code, 200)
                self.assertIsNotNone(token)
                set_cookie = headers.get("Set-Cookie")
                self.assertIn("; Secure", set_cookie)
                self.assertIn("HttpOnly", set_cookie)
                self.assertIn("SameSite=Lax", set_cookie)

    def test_bootstrap_cli_validation_idempotency_and_concurrency(self):
        self.sql("CREATE DATABASE bootstrap_db")
        url = self.url.replace("/postgres?", "/bootstrap_db?")

        # Reject CLI password arguments immediately.
        rejected = self.run_cli(
            "bootstrap-admin",
            "--organization-name",
            "Org",
            "--organization-slug",
            "org",
            "--email",
            "admin@example.com",
            "--display-name",
            "Admin",
            "--password",
            "plain-secret-arg",
            DATABASE_URL=url,
        )
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn("forbidden", rejected.stdout + rejected.stderr)

        admin_pw = "BootstrapRaceSecret#2026"
        payload = json.dumps(
            {
                "organization_name": "Concurrent Org",
                "organization_slug": "concurrent-org",
                "email": "Root@Example.COM",
                "display_name": "Root Operator",
                "password": admin_pw,
            }
        )

        # Spawn 4 concurrent bootstrap processes against a fresh database.
        procs = []
        with tempfile.TemporaryDirectory() as cwd:
            env = {"APIMAN_ENV": "test", "DATABASE_URL": url, "RUST_LOG": "info"}
            for _ in range(4):
                p = subprocess.Popen(
                    [binary, "bootstrap-admin", "--stdin-json"],
                    cwd=cwd,
                    env=env,
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                )
                procs.append(p)
            outputs = [p.communicate(payload, timeout=30) + (p.returncode,) for p in procs]

        successes = [out for out in outputs if out[2] == 0]
        failures = [out for out in outputs if out[2] != 0]
        self.assertEqual(len(successes), 1, outputs)
        self.assertEqual(len(failures), 3, outputs)
        for stdout, stderr, _ in outputs:
            combined = stdout + stderr
            self.assertNotIn(admin_pw, combined)
            for line in stdout.splitlines():
                event = json.loads(line)
                self.assertEqual(event["service"], "management-api")

        self.assertEqual(self.sql("SELECT count(*) FROM organizations", "bootstrap_db"), "1")
        self.assertEqual(
            self.sql("SELECT email || '|' || platform_role FROM users", "bootstrap_db"),
            "root@example.com|super_admin",
        )
        stored_hash = self.sql("SELECT password_hash FROM users", "bootstrap_db")
        self.assertTrue(stored_hash.startswith("$argon2id$v=19$"))
        self.assertNotIn(admin_pw, stored_hash)
        self.assertEqual(self.sql("SELECT count(*) FROM system_bootstrap", "bootstrap_db"), "1")
        self.assertEqual(
            self.sql("SELECT action FROM audit_logs", "bootstrap_db"),
            "auth.bootstrap",
        )

        # Subsequent bootstrap attempt must fail without altering data.
        repeat = self.run_cli("bootstrap-admin", "--stdin-json", stdin_text=payload, DATABASE_URL=url)
        self.assertNotEqual(repeat.returncode, 0)
        self.assertIn("already initialized", repeat.stdout + repeat.stderr)

    def test_auth_lifecycle_csrf_expiry_throttling_rbac_and_outage(self):
        self.sql("CREATE DATABASE auth_db")
        url = self.url.replace("/postgres?", "/auth_db?")
        shared_pw = "Phase2A-StrongPass#2026"

        res = self.run_cli(
            "bootstrap-admin",
            "--stdin-json",
            stdin_text=json.dumps(
                {
                    "organization_name": "Tenant Alpha",
                    "organization_slug": "tenant-alpha",
                    "email": "owner-a@alpha.test",
                    "display_name": "Alpha Owner",
                    "password": shared_pw,
                }
            ),
            DATABASE_URL=url,
        )
        self.assertEqual(res.returncode, 0, res.stderr)

        # Populate secondary tenant, additional roles, disabled/invited accounts, and suspended org.
        ids_raw = self.sql(
            """
            WITH
              org_a AS (SELECT id FROM organizations WHERE slug = 'tenant-alpha'),
              p AS (SELECT password_hash FROM users WHERE email = 'owner-a@alpha.test'),
              org_b AS (
                INSERT INTO organizations (name, slug, status)
                VALUES ('Tenant Beta', 'tenant-beta', 'active') RETURNING id
              ),
              org_c AS (
                INSERT INTO organizations (name, slug, status)
                VALUES ('Suspended Org', 'suspended-org', 'suspended') RETURNING id
              ),
              u_admin_a AS (
                INSERT INTO users (email, display_name, password_hash, status)
                SELECT 'admin-a@alpha.test', 'Alpha Admin', password_hash, 'active' FROM p
                RETURNING id
              ),
              u_dev_a AS (
                INSERT INTO users (email, display_name, password_hash, status)
                SELECT 'dev-a@alpha.test', 'Alpha Dev', password_hash, 'active' FROM p
                RETURNING id
              ),
              u_analyst_a AS (
                INSERT INTO users (email, display_name, password_hash, status)
                SELECT 'analyst-a@alpha.test', 'Alpha Analyst', password_hash, 'active' FROM p
                RETURNING id
              ),
              u_viewer_a AS (
                INSERT INTO users (email, display_name, password_hash, status)
                SELECT 'viewer-a@alpha.test', 'Alpha Viewer', password_hash, 'active' FROM p
                RETURNING id
              ),
              u_disabled AS (
                INSERT INTO users (email, display_name, password_hash, status)
                SELECT 'disabled@alpha.test', 'Disabled User', password_hash, 'disabled' FROM p
                RETURNING id
              ),
              u_invited AS (
                INSERT INTO users (email, display_name, password_hash, status)
                SELECT 'invited@alpha.test', 'Invited User', password_hash, 'invited' FROM p
                RETURNING id
              ),
              u_dev_b AS (
                INSERT INTO users (email, display_name, password_hash, status)
                SELECT 'dev-b@beta.test', 'Beta Dev', password_hash, 'active' FROM p
                RETURNING id
              ),
              m1 AS (
                INSERT INTO organization_memberships (organization_id, user_id, role, status)
                SELECT org_a.id, u_admin_a.id, 'admin', 'active' FROM org_a, u_admin_a
              ),
              m2 AS (
                INSERT INTO organization_memberships (organization_id, user_id, role, status)
                SELECT org_a.id, u_dev_a.id, 'developer', 'active' FROM org_a, u_dev_a
              ),
              m3 AS (
                INSERT INTO organization_memberships (organization_id, user_id, role, status)
                SELECT org_a.id, u_analyst_a.id, 'analyst', 'active' FROM org_a, u_analyst_a
              ),
              m4 AS (
                INSERT INTO organization_memberships (organization_id, user_id, role, status)
                SELECT org_a.id, u_viewer_a.id, 'viewer', 'active' FROM org_a, u_viewer_a
              ),
              m5 AS (
                INSERT INTO organization_memberships (organization_id, user_id, role, status)
                SELECT org_b.id, u_dev_b.id, 'developer', 'active' FROM org_b, u_dev_b
              ),
              m6 AS (
                INSERT INTO organization_memberships (organization_id, user_id, role, status)
                SELECT org_c.id, users.id, 'owner', 'active' FROM org_c, users WHERE email = 'owner-a@alpha.test'
              )
            SELECT
              (SELECT id FROM org_a) || '|' ||
              (SELECT id FROM org_b) || '|' ||
              (SELECT id FROM org_c) || '|' ||
              (SELECT id FROM users WHERE email = 'owner-a@alpha.test') || '|' ||
              (SELECT id FROM u_dev_a) || '|' ||
              (SELECT id FROM u_analyst_a) || '|' ||
              (SELECT id FROM u_viewer_a) || '|' ||
              (SELECT id FROM u_dev_b)
            """,
            "auth_db",
        )
        org_a, org_b, org_c, owner_a_id, dev_a_id, analyst_a_id, viewer_a_id, dev_b_id = ids_raw.split("|")

        wrong_pw = "WrongPasswordSentinel#999"
        with self.service(
            DATABASE_URL=url,
            MANAGEMENT_LOGIN_MAX_ATTEMPTS="3",
            MANAGEMENT_LOGIN_WINDOW_SECS="30",
            MANAGEMENT_LOGIN_LOCKOUT_SECS="2",
            MANAGEMENT_SESSION_IDLE_SECS="6",
            MANAGEMENT_SESSION_ABSOLUTE_SECS="10",
            MANAGEMENT_SESSION_RENEW_INTERVAL_SECS="1",
            secret_sentinels=(shared_pw, wrong_pw),
        ) as port:
            self.wait_ready(port)

            # 1. Anti-enumeration across missing, wrong password, disabled, invited users.
            expected_err_msgs = set()
            for email, pw in [
                ("nobody@alpha.test", wrong_pw),
                ("disabled@alpha.test", shared_pw),
                ("invited@alpha.test", shared_pw),
                ("owner-a@alpha.test", wrong_pw),
            ]:
                code, _, body, token = self.login(port, email, pw)
                self.assertEqual(code, 401)
                self.assertIsNone(token)
                self.assertEqual(body["error"]["code"], "INVALID_CREDENTIALS")
                expected_err_msgs.add(body["error"]["message"])
            self.assertEqual(len(expected_err_msgs), 1)

            # 2. Throttling + Retry-After + recovery.
            for _ in range(3):
                c, _, _, _ = self.login(port, "throttle@alpha.test", wrong_pw)
                self.assertEqual(c, 401)
            c, headers, body, _ = self.login(port, "throttle@alpha.test", wrong_pw)
            self.assertEqual(c, 429)
            self.assertEqual(body["error"]["code"], "RATE_LIMITED")
            self.assertGreaterEqual(int(headers.get("Retry-After")), 1)
            time.sleep(2.2)
            c, _, _, _ = self.login(port, "throttle@alpha.test", wrong_pw)
            self.assertEqual(c, 401)

            # 3. Successful login, cookie flags, hash-only DB storage, session rotation.
            code, headers, body1, tok1 = self.login(port, "owner-a@alpha.test", shared_pw)
            self.assertEqual(code, 200)
            self.assertIsNotNone(tok1)
            set_cookie = headers.get("Set-Cookie")
            self.assertIn("HttpOnly", set_cookie)
            self.assertIn("SameSite=Lax", set_cookie)
            self.assertEqual(body1["user"]["platform_role"], "super_admin")
            self.assertEqual(body1["active_organization_id"], org_a)
            self.assertEqual(self.sql(f"SELECT count(*) FROM management_sessions WHERE token_hash = '\\x{tok1.encode().hex()}'", "auth_db"), "0")

            code, _, body2, tok2 = self.login(port, "owner-a@alpha.test", shared_pw)
            self.assertEqual(code, 200)
            self.assertNotEqual(tok1, tok2)
            old_me, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={tok1}"})
            self.assertEqual(old_me, 401)

            # 4. CSRF & Origin enforcement without revoking valid session.
            for bad_headers in [
                {"Cookie": f"apiman_session={tok2}", "Origin": "http://localhost:1008"},
                {
                    "Cookie": f"apiman_session={tok2}",
                    "Origin": "http://localhost:1008",
                    "X-CSRF-Token": "tampered",
                },
                {
                    "Cookie": f"apiman_session={tok2}",
                    "Origin": "https://evil.example",
                    "X-CSRF-Token": body2["csrf_token"],
                },
                {
                    "Cookie": f"apiman_session={tok2}",
                    "Origin": "http://localhost:1008",
                    "Sec-Fetch-Site": "cross-site",
                    "X-CSRF-Token": body2["csrf_token"],
                },
            ]:
                c, _, b = request(port, "/api/v1/auth/logout", method="POST", headers=bad_headers)
                self.assertEqual(c, 403)
                self.assertEqual(json.loads(b)["error"]["code"], "CSRF_REJECTED")

            # Session still valid after rejected CSRF attempts.
            c, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={tok2}"})
            self.assertEqual(c, 200)

            # 5. Super Admin platform role cannot access Tenant B without Org B membership.
            c, _, b = request(
                port,
                f"/api/v1/organizations/{org_a}/access",
                headers={"Cookie": f"apiman_session={tok2}"},
            )
            self.assertEqual(c, 200)
            self.assertIn("organization:manage", json.loads(b)["permissions"])

            c, _, _ = request(
                port,
                f"/api/v1/organizations/{org_b}/access",
                headers={"Cookie": f"apiman_session={tok2}"},
            )
            self.assertEqual(c, 403)

            # Suspended org is denied even with owner membership.
            c, _, _ = request(
                port,
                f"/api/v1/organizations/{org_c}/access",
                headers={"Cookie": f"apiman_session={tok2}"},
            )
            self.assertEqual(c, 403)

            # 6. Role matrix & cross-tenant isolation.
            _, _, admin_body, admin_tok = self.login(port, "admin-a@alpha.test", shared_pw)
            _, _, dev_body, dev_tok = self.login(port, "dev-a@alpha.test", shared_pw)
            _, _, _, analyst_tok = self.login(port, "analyst-a@alpha.test", shared_pw)
            _, _, _, viewer_tok = self.login(port, "viewer-a@alpha.test", shared_pw)

            c, _, b = request(port, f"/api/v1/organizations/{org_a}/access", headers={"Cookie": f"apiman_session={admin_tok}"})
            self.assertEqual(c, 200)
            self.assertNotIn("organization:manage", json.loads(b)["permissions"])
            self.assertIn("members:manage", json.loads(b)["permissions"])

            c, _, b = request(port, f"/api/v1/organizations/{org_a}/access", headers={"Cookie": f"apiman_session={viewer_tok}"})
            self.assertEqual(c, 200)
            self.assertEqual(json.loads(b)["role_label"], "Read Only")

            # Admin A cannot read Org B, switch active org to Org B, revoke Org B dev, or revoke Org A owner.
            c, _, _ = request(port, f"/api/v1/organizations/{org_b}/access", headers={"Cookie": f"apiman_session={admin_tok}"})
            self.assertEqual(c, 403)
            c, _, _ = request(
                port,
                "/api/v1/auth/active-organization",
                method="POST",
                body=json.dumps({"organization_id": org_b}),
                headers={
                    "Cookie": f"apiman_session={admin_tok}",
                    "Origin": "http://localhost:1008",
                    "Content-Type": "application/json",
                    "X-CSRF-Token": admin_body["csrf_token"],
                },
            )
            self.assertEqual(c, 403)
            c, _, _ = request(
                port,
                f"/api/v1/organizations/{org_b}/members/{dev_b_id}/sessions/revoke",
                method="POST",
                headers={
                    "Cookie": f"apiman_session={admin_tok}",
                    "Origin": "http://localhost:1008",
                    "X-CSRF-Token": admin_body["csrf_token"],
                },
            )
            self.assertEqual(c, 403)
            c, _, _ = request(
                port,
                f"/api/v1/organizations/{org_a}/members/{owner_a_id}/sessions/revoke",
                method="POST",
                headers={
                    "Cookie": f"apiman_session={admin_tok}",
                    "Origin": "http://localhost:1008",
                    "X-CSRF-Token": admin_body["csrf_token"],
                },
            )
            self.assertEqual(c, 403)

            # Developer cannot revoke Viewer sessions.
            c, _, _ = request(
                port,
                f"/api/v1/organizations/{org_a}/members/{viewer_a_id}/sessions/revoke",
                method="POST",
                headers={
                    "Cookie": f"apiman_session={dev_tok}",
                    "Origin": "http://localhost:1008",
                    "X-CSRF-Token": dev_body["csrf_token"],
                },
            )
            self.assertEqual(c, 403)

            # Admin A revokes Developer A's session; Developer A is immediately 401.
            c, _, b = request(
                port,
                f"/api/v1/organizations/{org_a}/members/{dev_a_id}/sessions/revoke",
                method="POST",
                headers={
                    "Cookie": f"apiman_session={admin_tok}",
                    "Origin": "http://localhost:1008",
                    "X-CSRF-Token": admin_body["csrf_token"],
                },
            )
            self.assertEqual(c, 200)
            self.assertEqual(json.loads(b)["revoked_count"], 1)
            c, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={dev_tok}"})
            self.assertEqual(c, 401)

            # Disabling membership denies org access; disabling user invalidates session.
            self.sql(
                f"UPDATE organization_memberships SET status = 'disabled' WHERE organization_id = '{org_a}' AND user_id = '{analyst_a_id}'",
                "auth_db",
            )
            c, _, _ = request(port, f"/api/v1/organizations/{org_a}/access", headers={"Cookie": f"apiman_session={analyst_tok}"})
            self.assertEqual(c, 403)
            self.sql(f"UPDATE users SET status = 'disabled' WHERE id = '{viewer_a_id}'", "auth_db")
            c, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={viewer_tok}"})
            self.assertEqual(c, 401)

            # 7. Logout & replay rejection.
            c, headers, _ = request(
                port,
                "/api/v1/auth/logout",
                method="POST",
                headers={
                    "Cookie": f"apiman_session={tok2}",
                    "Origin": "http://localhost:1008",
                    "X-CSRF-Token": body2["csrf_token"],
                },
            )
            self.assertEqual(c, 204)
            self.assertIn("Max-Age=0", headers.get("Set-Cookie"))
            c, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={tok2}"})
            self.assertEqual(c, 401)

            # 8. Sliding idle renewal + idle expiry + absolute expiry.
            _, _, idle_body, idle_tok = self.login(port, "owner-a@alpha.test", shared_pw)
            time.sleep(1.3)
            c, _, b = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={idle_tok}"})
            self.assertEqual(c, 200)
            renewed = json.loads(b)
            self.assertGreater(renewed["idle_expires_at"], idle_body["idle_expires_at"])
            time.sleep(6.3)
            c, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={idle_tok}"})
            self.assertEqual(c, 401)

            _, _, _, abs_tok = self.login(port, "owner-a@alpha.test", shared_pw)
            for _ in range(4):
                time.sleep(2.2)
                c, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={abs_tok}"})
                if c == 401:
                    break
            else:
                time.sleep(2.0)
                c, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={abs_tok}"})
            self.assertEqual(c, 401)

            # 9. Database outage during auth returns bounded 503 while liveness stays 204.
            _, _, _, live_tok = self.login(port, "owner-a@alpha.test", shared_pw)
            docker("pause", self.container)
            try:
                c_me, _, b_me = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={live_tok}"})
                self.assertEqual(c_me, 503)
                self.assertEqual(json.loads(b_me)["error"]["code"], "SERVICE_UNAVAILABLE")
                c_login, _, b_login, _ = self.login(port, "owner-a@alpha.test", shared_pw)
                self.assertEqual(c_login, 503)
                self.assertEqual(b_login["error"]["code"], "SERVICE_UNAVAILABLE")
                self.assertEqual(request(port, "/health/live")[0], 204)
                self.assertEqual(request(port, "/health/ready")[0], 503)
            finally:
                docker("unpause", self.container)
            self.wait_ready(port)
            # The 10s outage exceeded live_tok's 6s/10s test expiry; new login recovers cleanly.
            c, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={live_tok}"})
            self.assertEqual(c, 401)
            c, _, _, recovered_tok = self.login(port, "owner-a@alpha.test", shared_pw)
            self.assertEqual(c, 200)
            c, _, _ = request(port, "/api/v1/auth/me", headers={"Cookie": f"apiman_session={recovered_tok}"})
            self.assertEqual(c, 200)

        # Verify audit trail completeness and secret redaction.
        actions = self.sql("SELECT string_agg(DISTINCT action, ',' ORDER BY action) FROM audit_logs", "auth_db")
        for expected in [
            "auth.bootstrap",
            "auth.login_failed",
            "auth.login_succeeded",
            "auth.logout",
            "auth.member_sessions_revoked",
        ]:
            self.assertIn(expected, actions)
        audit_dump = self.sql("SELECT metadata::text FROM audit_logs", "auth_db")
        self.assertNotIn(shared_pw, audit_dump)
        self.assertNotIn(wrong_pw, audit_dump)
        self.assertNotIn(live_tok, audit_dump)

    def test_control_plane_orgs_members_apps_envs_keys_and_audit(self):
        self.sql("CREATE DATABASE cp_db")
        url = self.url.replace("/postgres?", "/cp_db?")
        owner_pw = "CpOwnerStrongPass#2026"
        dev_pw = "CpDevStrongPass#2026"
        master_key = secrets.token_hex(32)

        boot = self.run_cli(
            "bootstrap-admin",
            "--stdin-json",
            stdin_text=json.dumps(
                {
                    "organization_name": "Primary Tenant",
                    "organization_slug": "primary-tenant",
                    "email": "owner@primary.test",
                    "display_name": "Primary Owner",
                    "password": owner_pw,
                }
            ),
            DATABASE_URL=url,
        )
        self.assertEqual(boot.returncode, 0, boot.stderr)

        issued_secrets = []
        with self.service(
            DATABASE_URL=url,
            APIMAN_MASTER_KEY=master_key,
            secret_sentinels=(owner_pw, dev_pw, master_key),
        ) as port:
            self.wait_ready(port)

            def api(path, method="GET", token=None, csrf=None, payload=None):
                hdrs = {}
                if token:
                    hdrs["Cookie"] = f"apiman_session={token}"
                if method != "GET":
                    hdrs["Origin"] = "http://localhost:1008"
                    if csrf:
                        hdrs["X-CSRF-Token"] = csrf
                body_str = None
                if payload is not None:
                    hdrs["Content-Type"] = "application/json"
                    body_str = json.dumps(payload)
                c, _, raw = request(port, path, method=method, body=body_str, headers=hdrs)
                return c, json.loads(raw) if raw else None

            c, _, owner_session, owner_tok = self.login(port, "owner@primary.test", owner_pw)
            self.assertEqual(c, 200)
            owner_csrf = owner_session["csrf_token"]
            org_a = owner_session["active_organization_id"]
            owner_id = owner_session["user"]["id"]

            # Create a second organization as Super Admin.
            c, org_b_obj = api(
                "/api/v1/organizations",
                "POST",
                owner_tok,
                owner_csrf,
                {"name": "Secondary Tenant", "slug": "secondary-tenant"},
            )
            self.assertEqual(c, 201)
            org_b = org_b_obj["id"]

            # Add developer with password + analyst + viewer + admin to Org A.
            c, dev_member = api(
                f"/api/v1/organizations/{org_a}/members",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "email": "dev@primary.test",
                    "display_name": "Primary Dev",
                    "role": "developer",
                    "password": dev_pw,
                },
            )
            self.assertEqual(c, 201)
            dev_id = dev_member["user_id"]

            # Adding existing user to Org B with a password must fail 409; without password succeeds.
            c, _ = api(
                f"/api/v1/organizations/{org_b}/members",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "email": "dev@primary.test",
                    "display_name": "Primary Dev",
                    "role": "viewer",
                    "password": "OverwriteAttempt#123",
                },
            )
            self.assertEqual(c, 409)

            c, _ = api(
                f"/api/v1/organizations/{org_b}/members",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "email": "dev@primary.test",
                    "display_name": "Primary Dev",
                    "role": "viewer",
                },
            )
            self.assertEqual(c, 201)

            c, admin_member = api(
                f"/api/v1/organizations/{org_a}/members",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "email": "admin@primary.test",
                    "display_name": "Primary Admin",
                    "role": "admin",
                    "password": dev_pw,
                },
            )
            self.assertEqual(c, 201)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/members",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "email": "analyst@primary.test",
                    "display_name": "Primary Analyst",
                    "role": "analyst",
                    "password": dev_pw,
                },
            )
            self.assertEqual(c, 201)

            # Last active owner cannot be demoted or disabled (409).
            c, _ = api(
                f"/api/v1/organizations/{org_a}/members/{owner_id}",
                "PATCH",
                owner_tok,
                owner_csrf,
                {"role": "admin"},
            )
            self.assertEqual(c, 409)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/members/{owner_id}",
                "PATCH",
                owner_tok,
                owner_csrf,
                {"status": "disabled"},
            )
            self.assertEqual(c, 409)

            # Log in as Org A admin, developer, and analyst.
            c, _, admin_session, admin_tok = self.login(port, "admin@primary.test", dev_pw)
            self.assertEqual(c, 200)
            admin_csrf = admin_session["csrf_token"]
            c, _, dev_session, dev_tok = self.login(port, "dev@primary.test", dev_pw)
            self.assertEqual(c, 200)
            dev_csrf = dev_session["csrf_token"]
            c, _, analyst_session, analyst_tok = self.login(port, "analyst@primary.test", dev_pw)
            self.assertEqual(c, 200)
            analyst_csrf = analyst_session["csrf_token"]

            # Non-super-admin cannot create organizations, access platform scope, or suspend orgs.
            c, _ = api(
                "/api/v1/organizations",
                "POST",
                admin_tok,
                admin_csrf,
                {"name": "Rogue", "slug": "rogue"},
            )
            self.assertEqual(c, 403)
            c, _ = api("/api/v1/organizations?scope=platform", "GET", admin_tok)
            self.assertEqual(c, 403)
            c, _ = api(
                f"/api/v1/platform/organizations/{org_a}/status",
                "PATCH",
                admin_tok,
                admin_csrf,
                {"status": "suspended"},
            )
            self.assertEqual(c, 403)

            # Admin cannot rename org (Owner-only) or promote self to owner.
            c, _ = api(
                f"/api/v1/organizations/{org_a}",
                "PATCH",
                admin_tok,
                admin_csrf,
                {"name": "Renamed"},
            )
            self.assertEqual(c, 403)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/members/{admin_member['user_id']}",
                "PATCH",
                admin_tok,
                admin_csrf,
                {"role": "owner"},
            )
            self.assertEqual(c, 403)

            # Owner renames Org A.
            c, renamed = api(
                f"/api/v1/organizations/{org_a}",
                "PATCH",
                owner_tok,
                owner_csrf,
                {"name": "Primary Tenant Updated"},
            )
            self.assertEqual(c, 200)
            self.assertEqual(renamed["name"], "Primary Tenant Updated")

            # Developer creates app + environments + scoped keys in Org A, cannot create app in Org B (viewer).
            c, _ = api(
                f"/api/v1/organizations/{org_b}/applications",
                "POST",
                dev_tok,
                dev_csrf,
                {"name": "Blocked App", "slug": "blocked-app"},
            )
            self.assertEqual(c, 403)

            c, app_obj = api(
                f"/api/v1/organizations/{org_a}/applications",
                "POST",
                dev_tok,
                dev_csrf,
                {"name": "Patient Portal", "slug": "patient-portal", "description": "Core API"},
            )
            self.assertEqual(c, 201)
            app_id = app_obj["id"]

            # Duplicate slug -> 409.
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications",
                "POST",
                dev_tok,
                dev_csrf,
                {"name": "Duplicate", "slug": "patient-portal"},
            )
            self.assertEqual(c, 409)

            # Cross-tenant application access returns 404 when queried under Org B.
            c, _ = api(f"/api/v1/organizations/{org_b}/applications/{app_id}", "GET", owner_tok)
            self.assertEqual(c, 404)

            c, prod_env = api(
                f"/api/v1/organizations/{org_a}/applications/{app_id}/environments",
                "POST",
                dev_tok,
                dev_csrf,
                {"name": "production"},
            )
            self.assertEqual(c, 201)
            prod_env_id = prod_env["id"]

            c, dev_env = api(
                f"/api/v1/organizations/{org_a}/applications/{app_id}/environments",
                "POST",
                dev_tok,
                dev_csrf,
                {"name": "development"},
            )
            self.assertEqual(c, 201)

            # Disabled environment refuses key issuance (409).
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{app_id}/environments/{dev_env['id']}",
                "PATCH",
                dev_tok,
                dev_csrf,
                {"status": "disabled"},
            )
            self.assertEqual(c, 200)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{app_id}/keys",
                "POST",
                dev_tok,
                dev_csrf,
                {"environment_id": dev_env["id"], "name": "Disabled Env Key", "scopes": ["proxy:wati"]},
            )
            self.assertEqual(c, 409)

            # Analyst cannot issue keys (403) or read keys (403), but can read apps & audit logs (200).
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{app_id}/keys",
                "POST",
                analyst_tok,
                analyst_csrf,
                {"environment_id": prod_env_id, "name": "Nope", "scopes": ["proxy:wati"]},
            )
            self.assertEqual(c, 403)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{app_id}/keys",
                "GET",
                analyst_tok,
            )
            self.assertEqual(c, 403)

            # Developer issues a production key -> one-time secret returned, hash-only in DB.
            c, issued = api(
                f"/api/v1/organizations/{org_a}/applications/{app_id}/keys",
                "POST",
                dev_tok,
                dev_csrf,
                {
                    "environment_id": prod_env_id,
                    "name": "Gateway Prod Key",
                    "scopes": ["proxy:wati", "chat:completions"],
                    "expires_in_days": 30,
                },
            )
            self.assertEqual(c, 201)
            key1_id = issued["key"]["id"]
            secret1 = issued["secret"]
            issued_secrets.append(secret1)
            self.assertTrue(secret1.startswith("apm_prd_"))
            self.assertTrue(secret1.startswith(issued["key"]["key_prefix"] + "_"))

            c, key_list = api(
                f"/api/v1/organizations/{org_a}/applications/{app_id}/keys",
                "GET",
                dev_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(len(key_list["items"]), 1)
            self.assertNotIn(secret1, json.dumps(key_list))
            self.assertNotIn("key_hash", json.dumps(key_list))

            db_hash = self.sql(f"SELECT key_hash FROM api_keys WHERE id = '{key1_id}'", "cp_db")
            self.assertTrue(db_hash.startswith("hmac-sha256-v1:"))
            self.assertNotIn(secret1, db_hash)

            # Rotate key -> revokes old key, issues linked replacement secret.
            c, rotated = api(
                f"/api/v1/organizations/{org_a}/keys/{key1_id}/rotate",
                "POST",
                dev_tok,
                dev_csrf,
                {},
            )
            self.assertEqual(c, 201)
            key2_id = rotated["key"]["id"]
            secret2 = rotated["secret"]
            issued_secrets.append(secret2)
            self.assertNotEqual(secret1, secret2)
            self.assertEqual(rotated["previous_key"]["status"], "revoked")
            self.assertEqual(rotated["key"]["rotated_from_key_id"], key1_id)

            # Rotating an already revoked key fails 409.
            c, _ = api(
                f"/api/v1/organizations/{org_a}/keys/{key1_id}/rotate",
                "POST",
                dev_tok,
                dev_csrf,
            )
            self.assertEqual(c, 409)

            # Revoke second key with empty body -> 200; double-revoke -> 409.
            c, revoked = api(
                f"/api/v1/organizations/{org_a}/keys/{key2_id}/revoke",
                "POST",
                dev_tok,
                dev_csrf,
            )
            self.assertEqual(c, 200)
            self.assertEqual(revoked["status"], "revoked")
            c, _ = api(
                f"/api/v1/organizations/{org_a}/keys/{key2_id}/revoke",
                "POST",
                dev_tok,
                dev_csrf,
            )
            self.assertEqual(c, 409)

            # Cross-tenant revoke of Org A key under Org B returns 404.
            c, _ = api(
                f"/api/v1/organizations/{org_b}/keys/{key2_id}/revoke",
                "POST",
                owner_tok,
                owner_csrf,
            )
            self.assertEqual(c, 404)

            # Audit log query: developer forbidden (403); analyst allowed (200) & scoped to Org A.
            c, _ = api(f"/api/v1/organizations/{org_a}/audit-logs", "GET", dev_tok)
            self.assertEqual(c, 403)
            c, audit_resp = api(
                f"/api/v1/organizations/{org_a}/audit-logs?limit=50",
                "GET",
                analyst_tok,
            )
            self.assertEqual(c, 200)
            seen_actions = {item["action"] for item in audit_resp["items"]}
            for expected in [
                "organization.updated",
                "member.added",
                "application.created",
                "environment.created",
                "environment.updated",
                "api_key.issued",
                "api_key.rotated",
                "api_key.revoked",
            ]:
                self.assertIn(expected, seen_actions)
            self.assertTrue(all(item["organization_id"] == org_a for item in audit_resp["items"]))
            audit_json = json.dumps(audit_resp)
            for s in issued_secrets + [owner_pw, dev_pw, master_key]:
                self.assertNotIn(s, audit_json)

            # Platform Super Admin suspends Org B; tenant access to Org B is immediately denied (403).
            c, suspended = api(
                f"/api/v1/platform/organizations/{org_b}/status",
                "PATCH",
                owner_tok,
                owner_csrf,
                {"status": "suspended"},
            )
            self.assertEqual(c, 200)
            self.assertEqual(suspended["status"], "suspended")
            c, _ = api(f"/api/v1/organizations/{org_b}/applications", "GET", owner_tok)
            self.assertEqual(c, 403)

            # Keep dev_id referenced cleanly for sanity.
            self.assertTrue(dev_id)

        # Ensure issued API secrets never appeared in service logs or DB audit_logs.
        log_output = "\n".join(json.dumps(e) for e in self.events)
        audit_db_dump = self.sql("SELECT metadata::text FROM audit_logs", "cp_db")
        for s in issued_secrets:
            self.assertNotIn(s, log_output)
            self.assertNotIn(s, audit_db_dump)

    def test_provider_catalog_envelope_vault_tamper_rotation_mock_test_and_assignment(self):
        self.sql("CREATE DATABASE vault_db")
        url = self.url.replace("/postgres?", "/vault_db?")
        owner_pw = "VaultOwnerPass#2026"
        dev_pw = "VaultDevPass#2026"
        master_key = secrets.token_hex(32)
        secret_1 = "sk-or-mock-secret-one-" + secrets.token_hex(12)
        secret_2 = "sk-or-mock-secret-two-" + secrets.token_hex(12)

        boot = self.run_cli(
            "bootstrap-admin",
            "--stdin-json",
            stdin_text=json.dumps(
                {
                    "organization_name": "Vault Alpha",
                    "organization_slug": "vault-alpha",
                    "email": "owner@vault.test",
                    "display_name": "Vault Owner",
                    "password": owner_pw,
                }
            ),
            DATABASE_URL=url,
        )
        self.assertEqual(boot.returncode, 0, boot.stderr)

        observed = []

        class MockProviderHandler(BaseHTTPRequestHandler):
            def do_GET(self):
                observed.append(
                    {
                        "path": self.path,
                        "auth": self.headers.get("Authorization"),
                        "gemini": self.headers.get("x-goog-api-key"),
                        "sarvam": self.headers.get("api-subscription-key"),
                    }
                )
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(b'{"data":[]}')

            def log_message(self, format, *args):
                pass

        mock_server = ThreadingHTTPServer(("127.0.0.1", 0), MockProviderHandler)
        mock_port = mock_server.server_address[1]
        mock_thread = threading.Thread(target=mock_server.serve_forever, daemon=True)
        mock_thread.start()
        self.addCleanup(mock_server.shutdown)
        self.addCleanup(mock_server.server_close)

        with self.service(
            DATABASE_URL=url,
            APIMAN_MASTER_KEY=master_key,
            MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS="true",
            secret_sentinels=(owner_pw, dev_pw, master_key, secret_1, secret_2),
        ) as port:
            self.wait_ready(port)

            def api(path, method="GET", token=None, csrf=None, payload=None):
                hdrs = {}
                if token:
                    hdrs["Cookie"] = f"apiman_session={token}"
                if method != "GET":
                    hdrs["Origin"] = "http://localhost:1008"
                    if csrf:
                        hdrs["X-CSRF-Token"] = csrf
                body_str = None
                if payload is not None:
                    hdrs["Content-Type"] = "application/json"
                    body_str = json.dumps(payload)
                c, _, raw = request(port, path, method=method, body=body_str, headers=hdrs)
                return c, json.loads(raw) if raw else None

            _, _, owner_session, owner_tok = self.login(port, "owner@vault.test", owner_pw)
            owner_csrf = owner_session["csrf_token"]
            org_a = owner_session["active_organization_id"]

            # Create second tenant and Org A developer.
            c, org_b_obj = api(
                "/api/v1/organizations",
                "POST",
                owner_tok,
                owner_csrf,
                {"name": "Vault Beta", "slug": "vault-beta"},
            )
            self.assertEqual(c, 201)
            org_b = org_b_obj["id"]

            c, _ = api(
                f"/api/v1/organizations/{org_a}/members",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "email": "dev@vault.test",
                    "display_name": "Vault Dev",
                    "role": "developer",
                    "password": dev_pw,
                },
            )
            self.assertEqual(c, 201)
            _, _, dev_session, dev_tok = self.login(port, "dev@vault.test", dev_pw)
            dev_csrf = dev_session["csrf_token"]

            # 1. Seven-provider catalog returned.
            c, catalog = api("/api/v1/providers", "GET", owner_tok)
            self.assertEqual(c, 200)
            slugs = {item["slug"] for item in catalog["items"]}
            self.assertEqual(
                slugs,
                {"wati", "openrouter", "sarvam", "gemini", "groq", "openai", "openai-compatible"},
            )

            # 2. SSRF blocks metadata IP and http:// non-loopback.
            for bad_url in [
                "https://169.254.169.254/latest",
                "https://10.0.0.5/api",
                "http://openrouter.ai/api",
            ]:
                c, _ = api(
                    f"/api/v1/organizations/{org_a}/provider-connections",
                    "POST",
                    owner_tok,
                    owner_csrf,
                    {
                        "provider_slug": "openrouter",
                        "name": "Bad SSRF",
                        "base_url": bad_url,
                        "credential": secret_1,
                    },
                )
                self.assertEqual(c, 400)

            # 3. Create two connections to the same provider in Org A.
            c, conn1 = api(
                f"/api/v1/organizations/{org_a}/provider-connections",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "provider_slug": "openrouter",
                    "name": "Mock OpenRouter 1",
                    "base_url": f"http://127.0.0.1:{mock_port}",
                    "credential": secret_1,
                },
            )
            self.assertEqual(c, 201)
            conn1_id = conn1["id"]

            c, conn2 = api(
                f"/api/v1/organizations/{org_a}/provider-connections",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "provider_slug": "openrouter",
                    "name": "Mock OpenRouter 2",
                    "base_url": f"http://127.0.0.1:{mock_port}",
                    "credential": secret_2,
                },
            )
            self.assertEqual(c, 201)
            conn2_id = conn2["id"]

            # Verify ciphertext format, distinctness, and redaction.
            c, conn_list = api(
                f"/api/v1/organizations/{org_a}/provider-connections",
                "GET",
                dev_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(len(conn_list["items"]), 2)
            self.assertNotIn(secret_1, json.dumps(conn_list))
            self.assertNotIn(secret_2, json.dumps(conn_list))
            self.assertNotIn("credential_ciphertext", json.dumps(conn_list))

            cipher_hex_1 = self.sql(
                f"SELECT encode(credential_ciphertext, 'hex') FROM provider_connections WHERE id = '{conn1_id}'",
                "vault_db",
            )
            cipher_hex_2 = self.sql(
                f"SELECT encode(credential_ciphertext, 'hex') FROM provider_connections WHERE id = '{conn2_id}'",
                "vault_db",
            )
            self.assertTrue(cipher_hex_1.startswith("01"))
            self.assertTrue(cipher_hex_2.startswith("01"))
            self.assertNotEqual(cipher_hex_1, cipher_hex_2)

            # Developer cannot manage connections (403).
            c, _ = api(
                f"/api/v1/organizations/{org_a}/provider-connections/{conn1_id}/test",
                "POST",
                dev_tok,
                dev_csrf,
            )
            self.assertEqual(c, 403)

            # 4. Probe conn1 -> mock receives exact Authorization: Bearer <secret_1>.
            c, test_res = api(
                f"/api/v1/organizations/{org_a}/provider-connections/{conn1_id}/test",
                "POST",
                owner_tok,
                owner_csrf,
            )
            self.assertEqual(c, 200)
            self.assertTrue(test_res["ok"])
            self.assertEqual(test_res["outcome"], "reachable_authenticated")
            self.assertEqual(test_res["upstream_status"], 200)
            self.assertEqual(len(observed), 1)
            self.assertEqual(observed[0]["path"], "/v1/models")
            self.assertEqual(observed[0]["auth"], f"Bearer {secret_1}")

            # 5. Tamper 1 byte of ciphertext in DB -> decryption_failed, mock NOT called, status='invalid'.
            self.sql(
                f"UPDATE provider_connections SET credential_ciphertext = set_byte(credential_ciphertext, 10, get_byte(credential_ciphertext, 10) # 255) WHERE id = '{conn1_id}'",
                "vault_db",
            )
            c, tamper_res = api(
                f"/api/v1/organizations/{org_a}/provider-connections/{conn1_id}/test",
                "POST",
                owner_tok,
                owner_csrf,
            )
            self.assertEqual(c, 200)
            self.assertFalse(tamper_res["ok"])
            self.assertEqual(tamper_res["outcome"], "decryption_failed")
            self.assertEqual(len(observed), 1)
            self.assertEqual(
                self.sql(f"SELECT status FROM provider_connections WHERE id = '{conn1_id}'", "vault_db"),
                "invalid",
            )

            # 6. Rotate credential -> version increments, status restored, mock receives secret_2.
            c, rotated = api(
                f"/api/v1/organizations/{org_a}/provider-connections/{conn1_id}/rotate",
                "POST",
                owner_tok,
                owner_csrf,
                {"credential": secret_2},
            )
            self.assertEqual(c, 200)
            self.assertEqual(rotated["credential_version"], 2)
            self.assertEqual(rotated["status"], "active")

            c, retest = api(
                f"/api/v1/organizations/{org_a}/provider-connections/{conn1_id}/test",
                "POST",
                owner_tok,
                owner_csrf,
            )
            self.assertEqual(c, 200)
            self.assertTrue(retest["ok"])
            self.assertEqual(len(observed), 2)
            self.assertEqual(observed[1]["auth"], f"Bearer {secret_2}")

            # 7. Application connection assignment + cross-tenant denial.
            c, app_a = api(
                f"/api/v1/organizations/{org_a}/applications",
                "POST",
                owner_tok,
                owner_csrf,
                {"name": "AI Consumer", "slug": "ai-consumer"},
            )
            self.assertEqual(c, 201)
            app_a_id = app_a["id"]

            c, app_b = api(
                f"/api/v1/organizations/{org_b}/applications",
                "POST",
                owner_tok,
                owner_csrf,
                {"name": "Beta Consumer", "slug": "beta-consumer"},
            )
            self.assertEqual(c, 201)
            app_b_id = app_b["id"]

            c, assigned = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/provider-connections",
                "POST",
                owner_tok,
                owner_csrf,
                {"provider_connection_id": conn1_id},
            )
            self.assertEqual(c, 201)
            self.assertEqual(assigned["provider_connection_id"], conn1_id)

            # Cross-tenant assignment of Org A connection to Org B app returns 404.
            c, _ = api(
                f"/api/v1/organizations/{org_b}/applications/{app_b_id}/provider-connections",
                "POST",
                owner_tok,
                owner_csrf,
                {"provider_connection_id": conn1_id},
            )
            self.assertEqual(c, 404)

            # Cross-tenant read of Org A connection under Org B returns 404.
            c, _ = api(
                f"/api/v1/organizations/{org_b}/provider-connections/{conn1_id}",
                "GET",
                owner_tok,
            )
            self.assertEqual(c, 404)

            c, assigned_list = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/provider-connections",
                "GET",
                dev_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(len(assigned_list["items"]), 1)

            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/provider-connections/{conn1_id}",
                "DELETE",
                owner_tok,
                owner_csrf,
            )
            self.assertEqual(c, 204)

            # Audit trail check without plaintext secrets.
            c, audit_resp = api(
                f"/api/v1/organizations/{org_a}/audit-logs?limit=50",
                "GET",
                owner_tok,
            )
            self.assertEqual(c, 200)
            actions = {item["action"] for item in audit_resp["items"]}
            for expected in [
                "provider_connection.created",
                "provider_connection.tested",
                "provider_connection.rotated",
                "application.provider_connection_assigned",
                "application.provider_connection_unassigned",
            ]:
                self.assertIn(expected, actions)

        # Verify default service instance (without MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS) blocks loopback URLs.
        with self.service(DATABASE_URL=url, APIMAN_MASTER_KEY=master_key) as default_port:
            self.wait_ready(default_port)
            _, _, s, tok = self.login(default_port, "owner@vault.test", owner_pw)
            hdrs = {
                "Cookie": f"apiman_session={tok}",
                "Origin": "http://localhost:1008",
                "X-CSRF-Token": s["csrf_token"],
                "Content-Type": "application/json",
            }
            c, _, _ = request(
                default_port,
                f"/api/v1/organizations/{s['active_organization_id']}/provider-connections",
                method="POST",
                body=json.dumps(
                    {
                        "provider_slug": "openrouter",
                        "name": "Loopback Blocked",
                        "base_url": f"http://127.0.0.1:{mock_port}",
                        "credential": secret_1,
                    }
                ),
                headers=hdrs,
            )
            self.assertEqual(c, 400)

    def test_policies_rbac_crud_cross_tenant_and_budget_status(self):
        self.sql("CREATE DATABASE pol_db")
        url = self.url.replace("/postgres?", "/pol_db?")
        owner_pw = "PolOwnerPass#2026"
        dev_pw = "PolDevPass#2026"
        master_key = secrets.token_hex(32)
        secret_a = "sk-pol-secret-a-" + secrets.token_hex(8)
        secret_b = "sk-pol-secret-b-" + secrets.token_hex(8)

        boot = self.run_cli(
            "bootstrap-admin",
            "--stdin-json",
            stdin_text=json.dumps(
                {
                    "organization_name": "Policy Alpha",
                    "organization_slug": "policy-alpha",
                    "email": "owner@pol.test",
                    "display_name": "Policy Owner",
                    "password": owner_pw,
                }
            ),
            DATABASE_URL=url,
        )
        self.assertEqual(boot.returncode, 0, boot.stderr)

        with self.service(
            DATABASE_URL=url,
            APIMAN_MASTER_KEY=master_key,
            MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS="true",
            secret_sentinels=(owner_pw, dev_pw, master_key, secret_a, secret_b),
        ) as port:
            self.wait_ready(port)

            def api(path, method="GET", token=None, csrf=None, payload=None):
                hdrs = {}
                if token:
                    hdrs["Cookie"] = f"apiman_session={token}"
                if method != "GET":
                    hdrs["Origin"] = "http://localhost:1008"
                    if csrf:
                        hdrs["X-CSRF-Token"] = csrf
                body_str = None
                if payload is not None:
                    hdrs["Content-Type"] = "application/json"
                    body_str = json.dumps(payload)
                c, _, raw = request(port, path, method=method, body=body_str, headers=hdrs)
                return c, json.loads(raw) if raw else None

            _, _, owner_s, owner_tok = self.login(port, "owner@pol.test", owner_pw)
            owner_csrf = owner_s["csrf_token"]
            org_a = owner_s["active_organization_id"]

            # Create second org + org_a developer.
            c, org_b_obj = api(
                "/api/v1/organizations",
                "POST",
                owner_tok,
                owner_csrf,
                {"name": "Policy Beta", "slug": "policy-beta"},
            )
            self.assertEqual(c, 201)
            org_b = org_b_obj["id"]

            c, _ = api(
                f"/api/v1/organizations/{org_a}/members",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "email": "dev@pol.test",
                    "display_name": "Policy Dev",
                    "role": "developer",
                    "password": dev_pw,
                },
            )
            self.assertEqual(c, 201)
            _, _, dev_s, dev_tok = self.login(port, "dev@pol.test", dev_pw)
            dev_csrf = dev_s["csrf_token"]

            # Seed org_a app, environment, API key, and connection, plus org_b connection/app.
            c, app_a = api(
                f"/api/v1/organizations/{org_a}/applications",
                "POST",
                owner_tok,
                owner_csrf,
                {"name": "App Alpha", "slug": "app-alpha"},
            )
            self.assertEqual(c, 201)
            app_a_id = app_a["id"]

            c, env_a = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/environments",
                "POST",
                owner_tok,
                owner_csrf,
                {"name": "production"},
            )
            self.assertEqual(c, 201)

            c, key_a = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/keys",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "environment_id": env_a["id"],
                    "name": "Pol Key",
                    "scopes": ["chat:completions"],
                },
            )
            self.assertEqual(c, 201)
            key_a_id = key_a["key"]["id"]

            c, conn_a = api(
                f"/api/v1/organizations/{org_a}/provider-connections",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "provider_slug": "openrouter",
                    "name": "Alpha OpenRouter",
                    "base_url": "http://127.0.0.1:19999",
                    "credential": secret_a,
                },
            )
            self.assertEqual(c, 201)
            conn_a_id = conn_a["id"]

            c, app_b = api(
                f"/api/v1/organizations/{org_b}/applications",
                "POST",
                owner_tok,
                owner_csrf,
                {"name": "App Beta", "slug": "app-beta"},
            )
            self.assertEqual(c, 201)
            app_b_id = app_b["id"]

            c, conn_b = api(
                f"/api/v1/organizations/{org_b}/provider-connections",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "provider_slug": "openrouter",
                    "name": "Beta OpenRouter",
                    "base_url": "http://127.0.0.1:19999",
                    "credential": secret_b,
                },
            )
            self.assertEqual(c, 201)
            conn_b_id = conn_b["id"]

            # 1. Developer has PoliciesRead but NOT PoliciesManage.
            c, _ = api(f"/api/v1/organizations/{org_a}/access-policies", "GET", dev_tok)
            self.assertEqual(c, 200)
            c, _ = api(f"/api/v1/organizations/{org_a}/usage-policies", "GET", dev_tok)
            self.assertEqual(c, 200)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/provider-connections/{conn_a_id}/access-policy",
                "PUT",
                dev_tok,
                dev_csrf,
                {"allowed_modes": ["unified"]},
            )
            self.assertEqual(c, 403)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/usage-policies/api_key/{key_a_id}",
                "PUT",
                dev_tok,
                dev_csrf,
                {"requests_per_minute": 10},
            )
            self.assertEqual(c, 403)

            # 2. Invalid access/usage policy inputs rejected with 400.
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/provider-connections/{conn_a_id}/access-policy",
                "PUT",
                owner_tok,
                owner_csrf,
                {"allowed_routes": ["/v1/*/bad"]},
            )
            self.assertEqual(c, 400)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/usage-policies/application/{app_a_id}",
                "PUT",
                owner_tok,
                owner_csrf,
                {"requests_per_second": 0},
            )
            self.assertEqual(c, 400)

            # 3. Cross-tenant entities rejected with 404.
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{app_a_id}/provider-connections/{conn_b_id}/access-policy",
                "PUT",
                owner_tok,
                owner_csrf,
                {"allowed_modes": ["unified"]},
            )
            self.assertEqual(c, 404)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{app_b_id}/provider-connections/{conn_a_id}/access-policy",
                "PUT",
                owner_tok,
                owner_csrf,
                {"allowed_modes": ["unified"]},
            )
            self.assertEqual(c, 404)
            c, _ = api(
                f"/api/v1/organizations/{org_b}/usage-policies/api_key/{key_a_id}",
                "PUT",
                owner_tok,
                owner_csrf,
                {"requests_per_minute": 10},
            )
            self.assertEqual(c, 404)

            # 4. Access policy CRUD + idempotent update + list.
            access_path = f"/api/v1/organizations/{org_a}/applications/{app_a_id}/provider-connections/{conn_a_id}/access-policy"
            c, pol1 = api(
                access_path,
                "PUT",
                owner_tok,
                owner_csrf,
                {
                    "allowed_modes": ["unified", "transparent"],
                    "allowed_methods": ["POST"],
                    "allowed_routes": ["/v1/*"],
                    "denied_routes": ["/v1/admin/*"],
                    "allowed_models": ["openai/gpt-4o-*"],
                    "denied_models": ["openai/gpt-4o-audio*"],
                    "status": "active",
                },
            )
            self.assertEqual(c, 200)
            self.assertEqual(pol1["allowed_routes"], ["/v1/*"])
            self.assertEqual(pol1["denied_models"], ["openai/gpt-4o-audio*"])

            c, pol1_updated = api(
                access_path,
                "PUT",
                owner_tok,
                owner_csrf,
                {"allowed_modes": ["unified"]},
            )
            self.assertEqual(c, 200)
            self.assertEqual(pol1_updated["id"], pol1["id"])
            self.assertEqual(pol1_updated["allowed_modes"], ["unified"])

            c, access_list = api(f"/api/v1/organizations/{org_a}/access-policies", "GET", dev_tok)
            self.assertEqual(c, 200)
            self.assertEqual(len(access_list["items"]), 1)

            # 5. Usage policy CRUD + budget status endpoint + cross-tenant isolation.
            c, key_pol = api(
                f"/api/v1/organizations/{org_a}/usage-policies/api_key/{key_a_id}",
                "PUT",
                owner_tok,
                owner_csrf,
                {
                    "requests_per_second": 5,
                    "requests_per_minute": 60,
                    "daily_request_limit": 1000,
                    "monthly_request_limit": 20000,
                    "monthly_budget_microusd": 500000,
                    "estimated_request_cost_microusd": 10000,
                    "input_token_cost_microusd_per_1k": 100,
                    "output_token_cost_microusd_per_1k": 200,
                },
            )
            self.assertEqual(c, 200)
            self.assertEqual(key_pol["scope_type"], "api_key")
            self.assertEqual(key_pol["monthly_budget_microusd"], 500000)

            c, budget = api(
                f"/api/v1/organizations/{org_a}/usage-policies/{key_pol['id']}/budget",
                "GET",
                dev_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(budget["usage_policy_id"], key_pol["id"])
            self.assertEqual(budget["reserved_microusd"], 0)
            self.assertEqual(budget["settled_microusd"], 0)
            self.assertEqual(budget["remaining_microusd"], 500000)

            # Cross-org budget status lookup must 404.
            c, _ = api(
                f"/api/v1/organizations/{org_b}/usage-policies/{key_pol['id']}/budget",
                "GET",
                owner_tok,
            )
            self.assertEqual(c, 404)

            # Delete access & usage policies (developer still denied -> 403, owner -> 204).
            c, _ = api(access_path, "DELETE", dev_tok, dev_csrf)
            self.assertEqual(c, 403)
            c, _ = api(access_path, "DELETE", owner_tok, owner_csrf)
            self.assertEqual(c, 204)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/usage-policies/api_key/{key_a_id}",
                "DELETE",
                owner_tok,
                owner_csrf,
            )
            self.assertEqual(c, 204)

            c, access_after = api(f"/api/v1/organizations/{org_a}/access-policies", "GET", dev_tok)
            self.assertEqual(access_after["items"], [])
            c, usage_after = api(f"/api/v1/organizations/{org_a}/usage-policies", "GET", dev_tok)
            self.assertEqual(usage_after["items"], [])

        actions = self.sql("SELECT string_agg(action, ',' ORDER BY created_at) FROM audit_logs", "pol_db")
        for expected_action in [
            "access_policy.upserted",
            "access_policy.deleted",
            "usage_policy.upserted",
            "usage_policy.deleted",
        ]:
            self.assertIn(expected_action, actions)

    def test_provider_apps_password_and_analytics_rbac(self):
        self.sql("CREATE DATABASE pa_db")
        url = self.url.replace("/postgres?", "/pa_db?")
        owner_pw = "PaOwnerPass#2026"
        dev_pw = "PaDevPass#2026"
        analyst_pw = "PaAnalystPass#2026"
        app_pw_1 = "IpReportPass#111"
        app_pw_2 = "IpReportPass#222"
        master_key = secrets.token_hex(32)
        wati_secret = "wati-token-" + secrets.token_hex(12)

        boot = self.run_cli(
            "bootstrap-admin",
            "--stdin-json",
            stdin_text=json.dumps(
                {
                    "organization_name": "PA Org A",
                    "organization_slug": "pa-org-a",
                    "email": "owner@pa.test",
                    "display_name": "PA Owner",
                    "password": owner_pw,
                }
            ),
            DATABASE_URL=url,
        )
        self.assertEqual(boot.returncode, 0, boot.stderr)

        with self.service(
            DATABASE_URL=url,
            APIMAN_MASTER_KEY=master_key,
            MANAGEMENT_ALLOW_LOOPBACK_UPSTREAMS="true",
            secret_sentinels=(owner_pw, dev_pw, analyst_pw, app_pw_1, app_pw_2, master_key, wati_secret),
        ) as port:
            self.wait_ready(port)

            def api(path, method="GET", token=None, csrf=None, payload=None):
                hdrs = {}
                if token:
                    hdrs["Cookie"] = f"apiman_session={token}"
                if method != "GET":
                    hdrs["Origin"] = "http://localhost:1008"
                    if csrf:
                        hdrs["X-CSRF-Token"] = csrf
                body_str = None
                if payload is not None:
                    hdrs["Content-Type"] = "application/json"
                    body_str = json.dumps(payload)
                c, _, raw = request(port, path, method=method, body=body_str, headers=hdrs)
                return c, json.loads(raw) if raw else None

            _, _, owner_s, owner_tok = self.login(port, "owner@pa.test", owner_pw)
            owner_csrf = owner_s["csrf_token"]
            org_a = owner_s["active_organization_id"]

            # Create Org B + developer + analyst.
            c, org_b_obj = api(
                "/api/v1/organizations",
                "POST",
                owner_tok,
                owner_csrf,
                {"name": "PA Org B", "slug": "pa-org-b"},
            )
            self.assertEqual(c, 201)
            org_b = org_b_obj["id"]

            for email, role, pw in [
                ("dev@pa.test", "developer", dev_pw),
                ("analyst@pa.test", "analyst", analyst_pw),
            ]:
                c, _ = api(
                    f"/api/v1/organizations/{org_a}/members",
                    "POST",
                    owner_tok,
                    owner_csrf,
                    {"email": email, "display_name": role, "role": role, "password": pw},
                )
                self.assertEqual(c, 201)
            _, _, dev_s, dev_tok = self.login(port, "dev@pa.test", dev_pw)
            dev_csrf = dev_s["csrf_token"]
            _, _, an_s, an_tok = self.login(port, "analyst@pa.test", analyst_pw)

            # Without a WATI connection yet, creating provider app returns 404.
            c, _ = api(
                f"/api/v1/organizations/{org_a}/provider-apps",
                "POST",
                owner_tok,
                owner_csrf,
                {"provider_slug": "wati", "name": "ipreport", "password": app_pw_1},
            )
            self.assertEqual(c, 404)

            # Create active WATI connection in Org A.
            c, wati_conn = api(
                f"/api/v1/organizations/{org_a}/provider-connections",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "provider_slug": "wati",
                    "name": "WATI Main",
                    "base_url": "http://127.0.0.1:19999/10190409",
                    "credential": wati_secret,
                },
            )
            self.assertEqual(c, 201)

            # Analyst lacks ApplicationsManage / ApiKeysManage / ProvidersManage -> 403.
            c, _ = api(
                f"/api/v1/organizations/{org_a}/provider-apps",
                "POST",
                an_tok,
                an_s["csrf_token"],
                {"provider_slug": "wati", "name": "ipreport", "password": app_pw_1},
            )
            self.assertEqual(c, 403)

            # Developer creates WATI app with 2 inputs (name + password).
            c, created = api(
                f"/api/v1/organizations/{org_a}/provider-apps",
                "POST",
                dev_tok,
                dev_csrf,
                {"provider_slug": "wati", "name": "ipreport", "password": app_pw_1},
            )
            self.assertEqual(c, 201)
            self.assertEqual(created["slug"], "ipreport")
            self.assertEqual(created["provider_slug"], "wati")
            self.assertEqual(created["gateway_path_prefix"], "/wati/ipreport/api/")
            self.assertTrue(created["has_password_key"])
            self.assertEqual(created["provider_connection_id"], wati_conn["id"])
            app_id = created["application_id"]
            endpoints = f"/api/v1/organizations/{org_a}/applications/{app_id}/wati/endpoints"
            # The dashboard uses an anonymous HEAD to distinguish a missing route
            # from an authenticated 404 after the assignment has disappeared.
            missing = endpoints.replace(app_id, str(uuid4()))
            self.assertEqual(api(missing, "GET", owner_tok)[0], 404)
            self.assertEqual(api(missing, "HEAD")[0], 401)
            self.assertEqual(api(endpoints, "HEAD")[0], 401)
            templates = f"/api/v1/organizations/{org_a}/provider-connections/{wati_conn['id']}/wati/templates"
            setting = {"operation": "sendtemplatemessage", "requests_per_minute": 10}
            draft = {"name": "greeting", "category": "UTILITY", "language": "en", "body": "Hello"}
            for path, method, body in ((endpoints, "PUT", setting), (templates, "POST", draft)):
                self.assertEqual(api(path, method, owner_tok, None, body)[0], 403)
                self.assertEqual(api(path, method, dev_tok, dev_csrf, body)[0], 403)
                self.assertEqual(api(path.replace(org_a, org_b), method, owner_tok, owner_csrf, body)[0], 404)
            self.assertEqual(api(endpoints, "PUT", owner_tok, owner_csrf, setting)[0], 200)
            self.assertEqual(api(endpoints, "GET", an_tok)[0], 200)
            self.assertEqual(api(endpoints, "PUT", owner_tok, owner_csrf, {"operation": "sendtemplatemessage"})[0], 400)
            self.assertEqual(api(f"/api/v1/organizations/{org_a}/applications/{app_id}/password",
                                 "POST", owner_tok, owner_csrf, {"password": app_pw_1})[0], 409)


            # Duplicate slug in same org returns 409 Conflict.
            c, _ = api(
                f"/api/v1/organizations/{org_a}/provider-apps",
                "POST",
                dev_tok,
                dev_csrf,
                {"provider_slug": "wati", "name": "ipreport", "password": app_pw_2},
            )
            self.assertEqual(c, 409)

            # Reject apm_ prefix or short password on password rotation -> 400.
            for bad_pw in ("short", "apm_looks_like_api_key", "has space 123"):
                c, _ = api(
                    f"/api/v1/organizations/{org_a}/applications/{app_id}/password",
                    "POST",
                    dev_tok,
                    dev_csrf,
                    {"password": bad_pw},
                )
                self.assertEqual(c, 400)

            # Rotate application password -> 200; verify previous key was revoked cleanly in DB.
            c, rot = api(
                f"/api/v1/organizations/{org_a}/applications/{app_id}/password",
                "POST",
                dev_tok,
                dev_csrf,
                {"password": app_pw_2},
            )
            self.assertEqual(c, 200)
            self.assertTrue(rot["updated"])
            self.assertEqual(
                self.sql(
                    f"SELECT count(*) FILTER (WHERE status = 'active'), count(*) FILTER (WHERE status = 'revoked') FROM api_keys WHERE application_id = '{app_id}'",
                    "pa_db",
                ),
                "1|1",
            )

            # Seed gateway_request_logs rows and verify analytics summary/requests (for analyst too).
            self.sql(
                f"INSERT INTO gateway_request_logs (organization_id, application_id, provider_connection_id, request_id, correlation_id, provider_slug, application_slug, mode, method, route_path, template_name, http_status, upstream_status, success, error_code, failure_reason, latency_ms) VALUES "
                f"('{org_a}', '{app_id}', '{wati_conn['id']}', gen_random_uuid(), gen_random_uuid(), 'wati', 'ipreport', 'transparent', 'POST', '/api/v1/sendTemplateMessage', 'ip_daily', 200, 200, true, NULL, NULL, 30), "
                f"('{org_a}', '{app_id}', '{wati_conn['id']}', gen_random_uuid(), gen_random_uuid(), 'wati', 'ipreport', 'transparent', 'POST', '/api/v1/sendTemplateMessage', 'ip_daily', 200, 200, false, 'WATI_RESULT_FALSE', 'Template paused', 45)",
                "pa_db",
            )

            c, apps_list = api(
                f"/api/v1/organizations/{org_a}/provider-apps?provider_slug=wati",
                "GET",
                dev_tok,
            )
            self.assertEqual(c, 200)
            apps_by_slug = {row["slug"]: row for row in apps_list["items"]}
            self.assertEqual(set(apps_by_slug), {"ipreport", "apiman"})
            self.assertEqual(apps_by_slug["apiman"]["total_calls"], 0)
            self.assertEqual(apps_by_slug["ipreport"]["total_calls"], 2)
            self.assertEqual(apps_by_slug["ipreport"]["success_calls"], 1)
            self.assertEqual(apps_by_slug["ipreport"]["failed_calls"], 1)
            self.sql("UPDATE gateway_request_logs SET exchange='{}' WHERE NOT success", "pa_db")

            c, summary = api(
                f"/api/v1/organizations/{org_a}/analytics/summary?provider_slug=wati&days=30",
                "GET",
                an_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(summary["totals"]["total_calls"], 2)
            self.assertEqual(summary["totals"]["success_calls"], 1)
            self.assertEqual(summary["totals"]["failed_calls"], 1)
            self.assertEqual(summary["by_template"][0]["template_name"], "ip_daily")
            self.assertEqual(summary["by_template"][0]["failed_calls"], 1)
            self.assertEqual(summary["by_failure"][0]["error_code"], "WATI_RESULT_FALSE")

            c, reqs = api(
                f"/api/v1/organizations/{org_a}/analytics/requests?outcome=failed",
                "GET",
                an_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(len(reqs["items"]), 1)
            self.assertEqual(reqs["items"][0]["failure_reason"], "Template paused")
            self.assertIs(reqs["items"][0]["can_view_exchange"], False)
            self.assertNotIn("exchange", reqs["items"][0])
            _, owner_calls = api(f"/api/v1/organizations/{org_a}/analytics/requests?outcome=failed", "GET", owner_tok)
            self.assertIs(owner_calls["items"][0]["can_view_exchange"], True)
            self.assertEqual(owner_calls["items"][0]["exchange"], {})

            self.check_call_activity(api, an_tok, org_a, org_b, app_id)

            # Cross-org isolation -> 404 / empty for Org B.
            c, _ = api(
                f"/api/v1/organizations/{org_b}/applications/{app_id}/password",
                "POST",
                owner_tok,
                owner_csrf,
                {"password": app_pw_1},
            )
            self.assertEqual(c, 404)

            # Create app with just name + password, assign multiple services (including unconfigured),
            # configure application_service rate limits, and clear back to 0 services cleanly.
            c, providers_resp = api("/api/v1/providers", "GET", dev_tok)
            self.assertEqual(c, 200)
            p_by_slug = {p["slug"]: p["id"] for p in providers_resp["items"]}
            c, simple_app = api(
                f"/api/v1/organizations/{org_a}/applications",
                "POST",
                dev_tok,
                dev_csrf,
                {"name": "Billing Suite", "password": "billing-pass-123"},
            )
            self.assertEqual(c, 201)
            self.assertEqual(simple_app["slug"], "billing-suite")
            self.assertTrue(simple_app["has_password"])
            self.assertEqual(simple_app["service_count"], 0)
            simple_id = simple_app["id"]

            c, svcs_empty = api(
                f"/api/v1/organizations/{org_a}/applications/{simple_id}/services",
                "GET",
                dev_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(svcs_empty["items"], [])

            c, svcs_two = api(
                f"/api/v1/organizations/{org_a}/applications/{simple_id}/services",
                "PUT",
                dev_tok,
                dev_csrf,
                {"provider_ids": [p_by_slug["wati"], p_by_slug["sarvam"]]},
            )
            self.assertEqual(c, 200)
            self.assertEqual(len(svcs_two["items"]), 2)
            by_slug = {item["provider_slug"]: item for item in svcs_two["items"]}
            self.assertIsNotNone(by_slug["wati"]["provider_connection_id"])
            self.assertIsNone(by_slug["sarvam"]["provider_connection_id"])

            sarvam_svc_id = by_slug["sarvam"]["id"]
            c, pol = api(
                f"/api/v1/organizations/{org_a}/usage-policies/application_service/{sarvam_svc_id}",
                "PUT",
                owner_tok,
                owner_csrf,
                {
                    "requests_per_second": 10,
                    "requests_per_minute": 1000,
                    "requests_per_hour": 10000,
                },
            )
            self.assertEqual(c, 200)
            self.assertEqual(pol["requests_per_minute"], 1000)
            self.assertEqual(pol["requests_per_hour"], 10000)

            c, svcs_with_limit = api(
                f"/api/v1/organizations/{org_a}/applications/{simple_id}/services",
                "GET",
                dev_tok,
            )
            self.assertEqual(c, 200)
            sarvam_row = next(
                x for x in svcs_with_limit["items"] if x["provider_slug"] == "sarvam"
            )
            self.assertEqual(sarvam_row["rate_limit"]["requests_per_minute"], 1000)
            self.assertEqual(sarvam_row["rate_limit"]["requests_per_hour"], 10000)

            c, svcs_cleared = api(
                f"/api/v1/organizations/{org_a}/applications/{simple_id}/services",
                "PUT",
                dev_tok,
                dev_csrf,
                {"provider_ids": []},
            )
            self.assertEqual(c, 200)
            self.assertEqual(svcs_cleared["items"], [])

            # Re-selecting Sarvam preserves the rate limit configured on that service row.
            c, svcs_re = api(
                f"/api/v1/organizations/{org_a}/applications/{simple_id}/services",
                "PUT",
                dev_tok,
                dev_csrf,
                {"provider_ids": [p_by_slug["sarvam"]]},
            )
            self.assertEqual(c, 200)
            self.assertEqual(svcs_re["items"][0]["rate_limit"]["requests_per_minute"], 1000)

            # Password reuse/rotation on 2nd change succeeds cleanly without 409 Conflict.
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{simple_id}/password",
                "POST",
                dev_tok,
                dev_csrf,
                {"password": "billing-pass-456"},
            )
            self.assertEqual(c, 200)
            c, _ = api(
                f"/api/v1/organizations/{org_a}/applications/{simple_id}/password",
                "POST",
                dev_tok,
                dev_csrf,
                {"password": "billing-pass-123"},
            )
            self.assertEqual(c, 200)

            # Services summary and per-service applications usage endpoints return active rows + limits.
            c, org_svcs = api(
                f"/api/v1/organizations/{org_a}/services",
                "GET",
                dev_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(len(org_svcs["items"]), 7)
            sarvam_svc = next(x for x in org_svcs["items"] if x["slug"] == "sarvam")
            self.assertEqual(sarvam_svc["application_count"], 1)

            c, sarvam_apps = api(
                f"/api/v1/organizations/{org_a}/services/{p_by_slug['sarvam']}/applications",
                "GET",
                dev_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(len(sarvam_apps["items"]), 1)
            self.assertEqual(sarvam_apps["items"][0]["application_name"], "Billing Suite")
            self.assertEqual(sarvam_apps["items"][0]["rate_limit"]["requests_per_minute"], 1000)

            # Cross-org isolation -> 404 / empty for other org.
            c, other_apps = api(
                f"/api/v1/organizations/{org_b}/services/{p_by_slug['sarvam']}/applications",
                "GET",
                owner_tok,
            )
            self.assertEqual(c, 200)
            self.assertEqual(other_apps["items"], [])

            # Audit activity recording: menu visits, duration, service/app open, inactive/live tab, and filtered queries.
            c, act = api(
                f"/api/v1/organizations/{org_a}/audit-activity",
                "POST",
                owner_tok,
                owner_csrf,
                {"event_type": "menu_enter", "menu": "overview", "tab_state": "live"},
            )
            self.assertEqual(c, 200)
            self.assertEqual(act["events_written"], 1)

            c, act = api(
                f"/api/v1/organizations/{org_a}/audit-activity",
                "POST",
                owner_tok,
                owner_csrf,
                {"event_type": "menu_enter", "menu": "services", "tab_state": "live"},
            )
            self.assertEqual(c, 200)
            self.assertEqual(act["events_written"], 2)

            c, act = api(
                f"/api/v1/organizations/{org_a}/audit-activity",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "event_type": "app_open",
                    "menu": "services",
                    "tab_state": "live",
                    "service_slug": "sarvam",
                    "application_id": simple_id,
                    "action_label": "Opened Billing Suite on Sarvam AI",
                },
            )
            self.assertEqual(c, 200)

            c, act = api(
                f"/api/v1/organizations/{org_a}/audit-activity",
                "POST",
                owner_tok,
                owner_csrf,
                {"event_type": "tab_state", "menu": "services", "tab_state": "inactive"},
            )
            self.assertEqual(c, 200)
            self.assertEqual(act["events_written"], 1)

            c, act = api(
                f"/api/v1/organizations/{org_a}/audit-activity",
                "POST",
                owner_tok,
                owner_csrf,
                {"event_type": "tab_state", "menu": "services", "tab_state": "live"},
            )
            self.assertEqual(c, 200)
            self.assertEqual(act["events_written"], 1)

            # Reject invalid menu / event / control chars.
            c, _ = api(
                f"/api/v1/organizations/{org_a}/audit-activity",
                "POST",
                owner_tok,
                owner_csrf,
                {"event_type": "menu_enter", "menu": "members"},
            )
            self.assertEqual(c, 400)

            # Cross-org application_id rejected cleanly.
            c, _ = api(
                f"/api/v1/organizations/{org_b}/audit-activity",
                "POST",
                owner_tok,
                owner_csrf,
                {
                    "event_type": "app_open",
                    "menu": "services",
                    "service_slug": "sarvam",
                    "application_id": simple_id,
                },
            )
            self.assertEqual(c, 404)

            c, activity_summary = api(
                f"/api/v1/organizations/{org_a}/audit-activity",
                "GET",
                owner_tok,
            )
            self.assertEqual(c, 200)
            self.assertGreaterEqual(len(activity_summary["presence"]), 1)
            self.assertEqual(activity_summary["presence"][0]["current_menu"], "services")
            self.assertEqual(activity_summary["presence"][0]["tab_state"], "live")
            self.assertGreaterEqual(len(activity_summary["menu_totals"]), 1)

            c, by_cat = api(
                f"/api/v1/organizations/{org_a}/audit-logs?category=presence&tab_state=inactive",
                "GET",
                owner_tok,
            )
            self.assertEqual(c, 200)
            self.assertTrue(any(x["action"] == "ui.tab_inactive" for x in by_cat["items"]))

            c, by_app_svc = api(
                f"/api/v1/organizations/{org_a}/audit-logs?menu=services&service_slug=sarvam&application_id={simple_id}",
                "GET",
                owner_tok,
            )
            self.assertEqual(c, 200)
            self.assertTrue(any(x["action"] == "ui.application_opened" for x in by_app_svc["items"]))

            base = f"/api/v1/organizations/{org_a}"
            memory = base + "/assistant/memory"
            def recall(payload):
                return api(memory,"POST",owner_tok,owner_csrf,payload)
            self.assertEqual(api(memory,"POST",owner_tok,None,{"action":"clear"})[0],403)
            for question in ("older", "private phone 9000012345"):
                self.assertEqual(recall({"action":"save","question":question,"answer":"A reply"})[0],200)
            self.assertEqual(self.sql("SELECT count(*) FROM assistant_turns WHERE position('private'::bytea in ciphertext)>0","pa_db"),"0")
            turns=recall({"action":"read"})[1]["items"]
            self.assertEqual([t["question"] for t in turns],["private phone 9000012345","older"])
            self.assertEqual(recall({"action":"read","before":turns[0]["id"]})[1]["items"],turns[1:])
            self.assertEqual(recall({"action":"read","until":1})[1]["items"],[])
            self.assertEqual(api(memory,"POST",an_tok,an_s["csrf_token"],{"action":"read"})[1]["items"],[])
            self.assertEqual(api(memory.replace(org_a,org_b),"POST",owner_tok,owner_csrf,{"action":"read"})[1]["items"],[])
            self.assertEqual(recall({"action":"clear"})[0],200)
            self.assertEqual(recall({"action":"read"})[1]["items"],[])
            _, applications = api(base + "/applications", token=owner_tok)
            builtin = next(a for a in applications["items"] if a["is_builtin"])
            self.assertEqual(builtin["slug"], "apiman")
            app_path = base + "/applications/" + builtin["id"]
            self.assertEqual(api(app_path, "DELETE", owner_tok, owner_csrf)[0], 404)
            c, issued = api(app_path + "/keys", "POST", owner_tok, owner_csrf, {
                "environment_id": builtin["environments"][0]["id"],
                "name": "Assistant test", "scopes": ["chat:groq", "chat:gemini"],
            })
            self.assertEqual(c, 201)
            calls = []

            class Gateway(BaseHTTPRequestHandler):
                def do_POST(self):
                    data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                    calls.append((data["provider"], self.headers.get("Authorization") == "Bearer " + issued["secret"]))
                    self.send_response(503 if data["provider"] == "groq" else 200)
                    self.send_header("Content-Type", "application/json")
                    self.end_headers()
                    self.wfile.write(json.dumps({"choices": [{"message": {
                        "content": json.dumps({"answer": "Ready", "screen": "analytics"})
                    }}]}).encode())

                def log_message(self, *args):
                    pass

            with ThreadingHTTPServer(("127.0.0.1", 0), Gateway) as server:
                threading.Thread(target=server.serve_forever, daemon=True).start()
                try:
                    with self.service(
                        DATABASE_URL=url, APIMAN_MASTER_KEY=master_key,
                        APIMAN_ASSISTANT_GATEWAY=f"http://127.0.0.1:{server.server_port}",
                        APIMAN_ASSISTANT_KEY=issued["secret"], APIMAN_GROQ_MODEL="a",
                        APIMAN_GEMINI_MODEL="b", secret_sentinels=(issued["secret"],),
                    ) as ai_port:
                        self.wait_ready(ai_port)
                        def ask(csrf):
                            return request(ai_port, base + "/assistant", "POST",
                                json.dumps({"question": "Show traffic", "screen": "overview"}),
                                {"Content-Type": "application/json", "Cookie": "apiman_session=" + owner_tok,
                                 "Origin": "http://localhost:1008", "X-CSRF-Token": csrf})
                        self.assertEqual(ask("invalid")[0], 403)
                        status, _, raw = ask(owner_csrf)
                        self.assertEqual(status, 200)
                        self.assertEqual(json.loads(raw)["answer"], "Ready")
                        self.assertEqual(calls, [("groq", True), ("gemini", True)])
                finally:
                    server.shutdown()

    def check_call_activity(self, api, token, org_a, org_b, app_id):
        # The same UTC date spans two local years. Both boundary sentinels are
        # failures on the selected API so a range leak is visible in all views.
        self.sql(
            f"""
            INSERT INTO applications (organization_id, name, slug) VALUES
                ('{org_a}', 'Daily Digest', 'digest'),
                ('{org_a}', 'New application', 'idle'),
                ('{org_b}', 'Other organization', 'ipreport');
            INSERT INTO gateway_request_logs (
                organization_id, application_id, application_slug, request_id, correlation_id,
                provider_slug, mode, method, route_path, template_name, created_at, success,
                http_status, latency_ms, error_code, failure_reason
            )
            SELECT a.organization_id, a.id, a.slug, gen_random_uuid(), gen_random_uuid(),
                   v.provider, 'transparent', v.method, v.path, v.template, v.stamp::timestamptz, v.ok,
                   200, v.ms, CASE WHEN NOT v.ok THEN 'WATI_RESULT_FALSE' END,
                   CASE WHEN NOT v.ok THEN 'Template paused' END
            FROM applications a JOIN (VALUES
                ('ipreport', 'wati', 'POST', '/api/v1/sendTemplateMessage', 'notice', '2020-12-31 18:14:59.999Z', false, 5),
                ('ipreport', 'wati', 'POST', '/api/v1/sendTemplateMessage', 'notice', '2020-12-31 18:15:00Z', true, 10),
                ('ipreport', 'wati', 'POST', '/api/v1/sendTemplateMessage', 'notice', '2020-12-31 18:30:00Z', false, 30),
                ('ipreport', 'wati', 'GET', '/api/ext/v3/messageTemplates', NULL, '2020-12-31 18:35:00Z', true, 20),
                ('ipreport', 'openai', 'POST', '/v1/chat/completions', NULL, '2020-12-31 19:30:00Z', true, 40),
                ('digest', 'wati', 'POST', '/api/v1/sendTemplateMessage', 'digest', '2021-01-01 18:30:00Z', true, 50),
                ('ipreport', 'wati', 'POST', '/api/v1/sendTemplateMessage', 'notice', '2021-01-01 18:45:00Z', false, 5)
            ) AS v(slug, provider, method, path, template, stamp, ok, ms) ON v.slug = a.slug;
            """,
            "pa_db",
        )
        period = {"from": "2020-12-31T23:45:00+05:30", "to": "2021-01-02T00:15:00+05:30"}

        def read(resource, *, org=org_a, status=200, **params):
            query = {**period, **params}
            if resource not in ("requests","wati-webhooks"):
                query.setdefault("timezone", "Asia/Kolkata")
            path = f"/api/v1/organizations/{org}/analytics/{resource}?{urlencode(query)}"
            code, payload = api(path, token=token)
            self.assertEqual(code, status, (resource, query, payload))
            return payload

        def point(day, ok, failed, hour=0):
            return {
                "bucket": f"{day}T{hour:02}:00:00",
                "total_calls": ok + failed,
                "success_calls": ok,
                "failed_calls": failed,
            }

        self.sql(f"""
            INSERT INTO wati_webhook_events (organization_id,application_id,event_type,normalized_status,received_at)
            VALUES ('{org_a}','{app_id}','sentMessageREAD','read','2020-12-31 18:30:00Z'),
                   ('{org_a}',NULL,'unknown',NULL,'2020-12-31 18:31:00Z'),
                   ('{org_b}',NULL,'unknown',NULL,'2020-12-31 18:32:00Z');
        """, "pa_db")
        apps = read("applications")["items"]
        receiver = next(a for a in apps if a["slug"] == "apiman")
        self.assertEqual(receiver["service_series"][0]["total_calls"], 2)
        self.assertFalse(any(p["series_key"] == "wati_events" for p in apps[0]["service_series"]))
        for app, expected in [(app_id, 0), (receiver["application_id"], 2), (None, 2)]:
            scope = {"application_id": app} if app else {}
            summary = read("summary", provider_slug="wati", wati_channel="webhook", **scope)
            self.assertEqual(summary["wati_delivery"]["webhook_events"], expected)
            self.assertEqual(summary["wati_delivery"]["event_statuses"].get("read",0), int(expected>0))
            self.assertEqual(sum(p["total_calls"] for p in summary["service_series"]),expected)
            events = read("wati-webhooks", include_unmatched="true", **scope)["items"]
            self.assertEqual(len(events),expected)
            if events:
                self.assertEqual(events[1]["sender_slug"],"ipreport")
                self.assertEqual(events[1]["application_slug"],"apiman")

        self.assertEqual({a["slug"] for a in apps}, {"ipreport", "digest", "idle", "apiman"})
        hourly = read("applications", interval="hour")["items"]
        self.assertEqual(hourly[0]["series"], [
            point("2020-12-31", 1, 0, 23), point("2021-01-01", 1, 1), point("2021-01-01", 1, 0, 1)
        ])
        read("applications", interval="week", status=400)
        self.assertEqual(apps[0]["application_id"], app_id)
        self.assertEqual(apps[1]["name"], "Daily Digest")
        self.assertEqual(apps[0]["series"], [point("2020-12-31", 1, 0), point("2021-01-01", 2, 1)])
        self.assertEqual(apps[1]["series"], [point("2021-01-02", 1, 0)])
        self.assertEqual(apps[2]["series"], [])
        self.assertEqual(read("summary", application_id=apps[2]["application_id"])["totals"]["total_calls"], 0)

        summary = read("summary", interval="day")
        self.assertEqual(summary["totals"]["total_calls"], 5)
        self.assertEqual(summary["series"], apps[0]["series"] + apps[1]["series"])
        self.assertEqual(
            read("summary", timezone="UTC")["series"],
            [point("2020-12-31", 3, 1), point("2021-01-01", 1, 0)],
        )
        self.assertEqual(read("summary", timezone="Asia/Calcutta")["series"], summary["series"])
        self.assertEqual(
            [(p["provider_slug"], p["total_calls"], p["failed_calls"]) for p in summary["by_provider"]],
            [("wati", 4, 1), ("openai", 1, 0)],
        )
        self.assertEqual(
            read("summary", interval="month")["series"],
            [point("2020-12-01", 1, 0), point("2021-01-01", 3, 1)],
        )
        self.assertEqual(
            read("summary", interval="year")["series"],
            [point("2020-01-01", 1, 0), point("2021-01-01", 3, 1)],
        )

        wati = {"application_id": app_id, "provider_slug": "wati"}
        scoped = read("summary", interval="hour", **wati)
        self.assertEqual(scoped["series"], [point("2020-12-31", 1, 0, 23), point("2021-01-01", 1, 1)])
        self.assertEqual(
            [(e["operation_id"], e["operation_name"], e["total_calls"]) for e in scoped["by_endpoint"]],
            [
                ("sendtemplatemessage", "Send template message (v1)", 2),
                ("messagetemplate_getmessagetemplates", "List templates", 1),
            ],
        )
        sent = {**wati, "operation": "sendtemplatemessage"}
        detail = read("summary", **sent)
        self.assertEqual(detail["totals"]["total_calls"], 2)
        self.assertEqual(detail["totals"]["success_rate_pct"], 50)
        self.assertEqual(detail["totals"]["avg_latency_ms"], 20)
        self.assertEqual(detail["by_failure"][0]["count"], 1)
        self.assertEqual(detail["by_template"][0]["template_name"], "notice")
        self.assertEqual(detail["by_template"][0]["total_calls"], 2)
        listed = read("summary", **wati, operation="messagetemplate_getmessagetemplates")
        self.assertEqual(listed["totals"]["total_calls"], 1)
        self.assertEqual(listed["by_template"], [])
        logs = read("requests", **sent)["items"]
        self.assertEqual([log["success"] for log in logs], [False, True])
        self.assertEqual(read("requests", **sent, outcome="failed")["items"], logs[:1])
        self.assertEqual(read("requests", **sent, before_id=logs[0]["id"])["items"], logs[1:])

        for resource in ("applications", "summary", "requests"):
            read(resource, org=org_b, status=403)
            read(resource, to=period["from"], status=400)
        for resource in ("applications", "summary"):
            read(resource, timezone="Invalid/Zone", status=400)
        read("applications", to="2021-06-01T00:00:00Z", status=400)
        read("summary", interval="week", status=400)
        read("summary", days=30, status=400)
        read("summary", operation="sendtemplatemessage", status=400)
        read("requests", provider_slug="wati", operation="unknown", status=400)

    def test_live_dashboard(self):
        self.sql("CREATE DATABASE live_dashboard")
        url = self.url.replace("/postgres?", "/live_dashboard?")
        email, password = "live@example.test", "LiveOwnerPass#2026"
        boot = self.run_cli(
            "bootstrap-admin", "--stdin-json", DATABASE_URL=url,
            stdin_text=json.dumps(dict(organization_name="Live Demo", organization_slug="live-demo",
                                      email=email, display_name="Live Owner", password=password)),
        )
        self.assertEqual(boot.returncode, 0, boot.stderr)
        with self.service(DATABASE_URL=url) as port:
            self.wait_ready(port)
            _, _, session, token = self.login(port, email, password)
            org = session["active_organization_id"]

            def connect(target, expected, origin="http://localhost:1008", cookie=token):
                conn = HTTPConnection("127.0.0.1", port, timeout=5)
                self.addCleanup(conn.close)
                headers = {
                    "Upgrade": "websocket", "Connection": "Upgrade",
                    "Sec-WebSocket-Version": "13", "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==",
                    "Cookie": f"apiman_session={cookie}",
                }
                if origin:
                    headers["Origin"] = origin
                conn.request("GET", f"/api/v1/organizations/{target}/live", headers=headers)
                response = conn.getresponse()
                self.addCleanup(response.close)
                self.assertEqual(response.status, expected)
                return response.fp

            connect(org, 403, origin=None)
            connect(org, 403, origin="https://untrusted.invalid")
            connect(org, 401, cookie="")
            connect(str(uuid4()), 403)
            stream = connect(org, 101)

            def frame(expected):
                # All server notifications fit in one unmasked short text frame.
                self.assertEqual(stream.read(2), bytes([0x81, len(expected)]))
                self.assertEqual(stream.read(len(expected)), expected)

            frame(b"ready")
            self.sql(f"""
                BEGIN;
                UPDATE applications SET name=name WHERE organization_id='{org}';
                ROLLBACK;
                SELECT pg_notify('apiman_dashboard','{uuid4()}:catalog');
            """, "live_dashboard")
            time.sleep(1)
            self.sql(f"""
                INSERT INTO gateway_request_logs (organization_id,application_id,request_id,
                    correlation_id,provider_slug,application_slug,mode,method,route_path,http_status,success)
                SELECT organization_id,id,gen_random_uuid(),gen_random_uuid(),'gemini',slug,
                    'transparent','POST','/test',200,true FROM applications WHERE organization_id='{org}';
            """, "live_dashboard")
            frame(b"traffic")
            self.sql(f"INSERT INTO wati_webhook_events(organization_id,event_type) VALUES ('{org}','read')", "live_dashboard")
            frame(b"traffic")
            self.sql(f"UPDATE applications SET name=name WHERE organization_id='{org}'", "live_dashboard")
            frame(b"catalog")

    def test_migrations_outage_recovery_and_drift(self):
        with self.service() as first, self.service() as second:
            self.wait_ready(first)
            self.wait_ready(second)
            self.assertEqual(self.sql("SELECT count(*) FROM providers"), "7")
            self.assertEqual(
                self.sql(
                    "SELECT string_agg(version::text, ',' ORDER BY version) "
                    "FROM _sqlx_migrations WHERE success"
                ),
                "1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18",
            )
            self.sql("INSERT INTO organizations(name, slug) VALUES ('Test', 'test')")

            # A blackholed connection must produce a bounded 503 without harming liveness.
            docker("pause", self.container)
            try:
                start = time.monotonic()
                code, _, body = request(first, "/health/ready")
                self.assertLess(time.monotonic() - start, 3.5)
                self.assertEqual(code, 503)
                self.assertEqual(
                    json.loads(body), {"service": "management-api", "status": "not_ready"}
                )
                self.assertEqual(request(first, "/health/live")[:1], (204,))
            finally:
                docker("unpause", self.container)
            self.wait_ready(first)

            # Invalidate live sessions, then verify that the same process reconnects.
            self.sql(
                "ALTER DATABASE postgres ALLOW_CONNECTIONS false; "
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity "
                "WHERE application_name = 'apiman-management-api'",
                database="template1",
            )
            try:
                self.assertEqual(request(first, "/health/ready")[0], 503)
                self.assertEqual(request(first, "/health/live")[0], 204)
            finally:
                self.sql("ALTER DATABASE postgres ALLOW_CONNECTIONS true", database="template1")
            self.wait_ready(first)

        with self.service() as restarted:
            self.wait_ready(restarted)
            self.assertEqual(self.sql("SELECT slug FROM organizations"), "test")
            self.sql("UPDATE _sqlx_migrations SET checksum = 'changed' WHERE version = 18")
            self.assertEqual(request(restarted, "/health/ready")[0], 503)
        with self.service("checksum mismatch"):
            pass


if __name__ == "__main__":
    binary = Path(sys.argv.pop(1)).resolve(strict=True)
    unittest.main(verbosity=2)
