"""Exercise the actual management binary with an isolated PostgreSQL 17 server."""

import json
import os
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from contextlib import contextmanager
from http.client import HTTPConnection
from pathlib import Path
from uuid import uuid4


def docker(*args, **kwargs):
    return subprocess.check_output(["docker", *args], text=True, timeout=120, **kwargs).strip()


def request(port, path, method="GET", body=None, headers=None):
    conn = HTTPConnection("127.0.0.1", port, timeout=6)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        response = conn.getresponse()
        return response.status, response.headers, response.read(16384)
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
        self.assertEqual(self.sql("SELECT count(*) FROM providers", "legacy"), "4")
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
            with self.service(
                "connection failed",
                APIMAN_ENV="production",
                DATABASE_URL=url,
                MANAGEMENT_ALLOWED_ORIGINS=prod_origin,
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
                secret_sentinels=(admin_pw,),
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

    def test_migrations_outage_recovery_and_drift(self):
        with self.service() as first, self.service() as second:
            self.wait_ready(first)
            self.wait_ready(second)
            self.assertEqual(self.sql("SELECT count(*) FROM providers"), "4")
            self.assertEqual(
                self.sql(
                    "SELECT string_agg(version::text, ',' ORDER BY version) "
                    "FROM _sqlx_migrations WHERE success"
                ),
                "1,2,3",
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
            self.sql("UPDATE _sqlx_migrations SET checksum = 'changed' WHERE version = 3")
            self.assertEqual(request(restarted, "/health/ready")[0], 503)
        with self.service("checksum mismatch"):
            pass


if __name__ == "__main__":
    binary = Path(sys.argv.pop(1)).resolve(strict=True)
    unittest.main(verbosity=2)
