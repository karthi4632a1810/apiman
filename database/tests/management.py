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


def request(port, path):
    conn = HTTPConnection("127.0.0.1", port, timeout=4)
    try:
        conn.request("GET", path)
        response = conn.getresponse()
        return response.status, response.read(1024)
    finally:
        conn.close()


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

    @contextmanager
    def service(self, expected_error=None, **settings):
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
                code, body = request(port, "/health/ready")
            except ConnectionRefusedError:
                time.sleep(0.1)
                continue
            if code == 200:
                self.assertEqual(json.loads(body), {"service": "management-api", "status": "ready"})
                return
            time.sleep(0.1)
        self.fail("management API did not become ready")

    def test_error_ids_and_redacted_json_trace(self):
        self.sql("CREATE DATABASE http_contract")
        url = self.url.replace("/postgres?", "/http_contract?")
        correlation = str(uuid4())
        with self.service(DATABASE_URL=url) as port:
            self.wait_ready(port)
            conn = HTTPConnection("127.0.0.1", port, timeout=4)
            try:
                conn.request(
                    "POST",
                    f"/unknown/{self.password}?token={self.password}",
                    body=self.password,
                    headers={
                        "Authorization": f"Bearer {self.password}",
                        "X-Request-ID": self.password,
                        "X-Correlation-ID": correlation,
                    },
                )
                response = conn.getresponse()
                self.assertEqual(response.status, 404)
                error = json.loads(response.read(1024))["error"]
                self.assertEqual(error["request_id"], response.getheader("X-Request-ID"))
                self.assertEqual(error["correlation_id"], correlation)
                self.assertEqual(response.getheader("X-Correlation-ID"), correlation)
            finally:
                conn.close()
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
            with self.service("connection failed", APIMAN_ENV="production", DATABASE_URL=url):
                pass
            with self.service(
                APIMAN_ENV="production", DATABASE_URL=f"{url}&sslrootcert={cert}"
            ) as port:
                self.wait_ready(port)
                self.assertEqual(
                    self.sql(
                        "SELECT ssl FROM pg_stat_ssl JOIN pg_stat_activity USING (pid) "
                        "WHERE datname = 'tls' AND application_name = 'apiman-management-api' LIMIT 1"
                    ),
                    "t",
                )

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
                "1,2",
            )
            self.sql("INSERT INTO organizations(name, slug) VALUES ('Test', 'test')")

            # A blackholed connection must produce a bounded 503 without harming liveness.
            docker("pause", self.container)
            try:
                start = time.monotonic()
                code, body = request(first, "/health/ready")
                self.assertLess(time.monotonic() - start, 3.5)
                self.assertEqual(code, 503)
                self.assertEqual(
                    json.loads(body), {"service": "management-api", "status": "not_ready"}
                )
                self.assertEqual(request(first, "/health/live"), (204, b""))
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
            self.sql("UPDATE _sqlx_migrations SET checksum = 'changed' WHERE version = 2")
            self.assertEqual(request(restarted, "/health/ready")[0], 503)
        with self.service("checksum mismatch"):
            pass


if __name__ == "__main__":
    binary = Path(sys.argv.pop(1)).resolve(strict=True)
    unittest.main(verbosity=2)
