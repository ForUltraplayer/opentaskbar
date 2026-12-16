#!/usr/bin/env python3
"""Unit tests for virustotal_deploy.py using pure Python stdlib unittest."""

from __future__ import annotations

from datetime import datetime, timedelta, timezone
import email.utils
import hashlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
import unittest
from unittest import mock

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import virustotal_deploy as vt  # noqa: E402


class FakeClock:
    """Deterministic monotonic clock + sleeper pair for fast rate-limit tests."""

    def __init__(self, start: float = 100.0) -> None:
        self.now = start
        self.sleeps: list[float] = []

    def monotonic(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.sleeps.append(seconds)
        self.now += seconds


class RecordingTransport:
    """Scripted HTTP transport that records calls and returns queued responses."""

    def __init__(self, handler) -> None:
        self._handler = handler
        self.calls: list[dict[str, object]] = []

    def __call__(
        self,
        method: str,
        url: str,
        headers: dict[str, str],
        body,
        timeout: float,
    ) -> vt.TransportResponse:
        raw_body = body.read() if hasattr(body, "read") else body
        self.calls.append(
            {
                "method": method,
                "url": url,
                "headers": dict(headers),
                "body": raw_body,
                "timeout": timeout,
            }
        )
        return self._handler(method, url, headers, raw_body, timeout)


def _json_resp(status: int, payload: dict, headers: dict[str, str] | None = None) -> vt.TransportResponse:
    return vt.TransportResponse(
        status=status,
        headers=headers or {"Content-Type": "application/json"},
        body=json.dumps(payload).encode("utf-8"),
    )


class AssetDiscoveryAndChecksumsTests(unittest.TestCase):
    def test_discover_assets_filters_binary_extensions_only(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            expected_names = [
                "OpenTaskbar-x64.exe",
                "OpenTaskbar-x64.msi",
                "OpenTaskbar-x64-portable.zip",
                "OpenTaskbar_0.3.5.0_x64.msix",
                "UPPERCASE.EXE",
            ]
            ignored_names = [
                "checksums.txt",
                "OpenTaskbar.OpenTaskbar.yaml",
                "config.yml",
                "opentaskbar.json",
                "release-manifest.json",
                "release-notes.md",
                "README.md",
                "notes.txt",
            ]
            for name in expected_names + ignored_names:
                (root / name).write_bytes(b"payload-" + name.encode("utf-8"))
            (root / "nested.exe").mkdir()  # directory with .exe suffix must be skipped

            found = [p.name for p in vt.discover_assets(root)]
            self.assertEqual(
                found,
                sorted(expected_names, key=lambda s: (s.lower(), s)),
            )

    def test_checksum_cross_check_verified_mismatch_and_missing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            good = root / "OpenTaskbar-x64.exe"
            bad = root / "OpenTaskbar-x86.exe"
            extra = root / "OpenTaskbar-x64.msi"
            good.write_bytes(b"good-binary")
            bad.write_bytes(b"corrupted-binary")
            extra.write_bytes(b"unlisted-installer")

            good_hash = hashlib.sha256(b"good-binary").hexdigest()
            wrong_hash = "0" * 64
            checksums_file = root / "checksums.txt"
            checksums_file.write_text(
                f"{good_hash} *OpenTaskbar-x64.exe\n"
                f"{wrong_hash}  OpenTaskbar-x86.exe\n"
                "# comment line\n\n",
                encoding="utf-8",
            )

            parsed = vt.parse_checksums_file(checksums_file)
            self.assertEqual(parsed["OpenTaskbar-x64.exe"], good_hash)
            self.assertEqual(parsed["OpenTaskbar-x86.exe"], wrong_hash)

            self.assertEqual(
                vt.verify_checksum("OpenTaskbar-x64.exe", good_hash, parsed),
                ("verified", good_hash),
            )
            self.assertEqual(
                vt.verify_checksum(
                    "OpenTaskbar-x86.exe",
                    vt.compute_sha256(bad),
                    parsed,
                ),
                ("mismatch", wrong_hash),
            )
            self.assertEqual(
                vt.verify_checksum(
                    "OpenTaskbar-x64.msi",
                    vt.compute_sha256(extra),
                    parsed,
                ),
                ("missing_entry", None),
            )

    def test_checksum_mismatch_skips_upload_and_flags_report(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            asset = root / "OpenTaskbar-x64.msi"
            asset.write_bytes(b"actual-bytes")
            (root / "checksums.txt").write_text(
                f"{'f' * 64} *OpenTaskbar-x64.msi\n",
                encoding="utf-8",
            )

            def unexpected_call(*_args):
                raise AssertionError("API should not be called on checksum mismatch")

            transport = RecordingTransport(unexpected_call)
            clock = FakeClock()
            client = vt.VirusTotalClient(
                "test-secret-key",
                min_interval_seconds=0,
                transport=transport,
                clock=clock.monotonic,
                sleeper=clock.sleep,
            )

            results = vt.deploy_directory(client, root)
            self.assertEqual(len(results), 1)
            self.assertEqual(results[0].status, "checksum_mismatch")
            self.assertEqual(results[0].action, "skipped")
            self.assertEqual(results[0].checksum_status, "mismatch")
            self.assertIn("SHA-256 mismatch", results[0].error or "")
            self.assertEqual(len(transport.calls), 0)

            md = vt.render_markdown_report(results, tag="v0.3.5-stable")
            self.assertIn("Checksum mismatch", md)
            self.assertIn("Checksum verification warnings", md)
            self.assertIn("skipped upload", md)


class UploadRoutingAndPrecheckTests(unittest.TestCase):
    def test_small_and_exact_32mib_upload_direct_large_uses_signed_url(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            small_file = root / "small.exe"
            small_file.write_bytes(b"hello-small")

            # Use exact 32 MiB boundary and 32 MiB + 1 byte without huge RAM overhead.
            boundary_file = root / "boundary.msi"
            with boundary_file.open("wb") as handle:
                handle.seek(vt.DIRECT_UPLOAD_MAX_BYTES - 1)
                handle.write(b"\x01")

            large_file = root / "large.msix"
            with large_file.open("wb") as handle:
                handle.seek(vt.DIRECT_UPLOAD_MAX_BYTES)
                handle.write(b"\x02")

            signed_url = "https://www.virustotal.com/_ah/upload/signed-large-token"

            def handler(method, url, headers, raw_body, _timeout):
                if method == "GET" and "/files/upload_url" in url:
                    return _json_resp(200, {"data": signed_url})
                if method == "GET" and "/files/" in url:
                    return _json_resp(404, {"error": {"code": "NotFoundError"}})
                if method == "POST" and url == f"{vt.API_BASE}/files":
                    self.assertIn("multipart/form-data; boundary=", headers["Content-Type"])
                    self.assertIn(b'name="file"', raw_body)
                    return _json_resp(200, {"data": {"type": "analysis", "id": "an-small"}})
                if method == "POST" and url == signed_url:
                    self.assertIn("multipart/form-data; boundary=", headers["Content-Type"])
                    self.assertIn(b'filename="large.msix"', raw_body)
                    return _json_resp(200, {"data": {"type": "analysis", "id": "an-large"}})
                raise AssertionError(f"Unexpected request: {method} {url}")

            transport = RecordingTransport(handler)
            clock = FakeClock()
            client = vt.VirusTotalClient(
                "vt-key-123",
                min_interval_seconds=0,
                transport=transport,
                clock=clock.monotonic,
                sleeper=clock.sleep,
            )

            small_report = vt.deploy_asset(client, small_file, wait_for_analysis=False)
            self.assertEqual(small_report.action, "uploaded")
            self.assertEqual(small_report.status, "submitted")
            self.assertEqual(small_report.analysis_id, "an-small")

            boundary_report = vt.deploy_asset(client, boundary_file, wait_for_analysis=False)
            self.assertEqual(boundary_report.action, "uploaded")

            large_report = vt.deploy_asset(client, large_file, wait_for_analysis=False)
            self.assertEqual(large_report.action, "uploaded_large")
            self.assertEqual(large_report.status, "submitted")
            self.assertEqual(large_report.analysis_id, "an-large")

            urls = [(c["method"], c["url"]) for c in transport.calls]
            self.assertIn(("GET", f"{vt.API_BASE}/files/upload_url"), urls)
            self.assertIn(("POST", signed_url), urls)
            # Only the >32 MiB file should request /files/upload_url.
            upload_url_calls = [u for u in urls if u == ("GET", f"{vt.API_BASE}/files/upload_url")]
            self.assertEqual(len(upload_url_calls), 1)

    def test_existing_report_reused_without_force_rescan(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / "OpenTaskbar-x64.zip"
            asset.write_bytes(b"known-artifact")
            sha = hashlib.sha256(b"known-artifact").hexdigest()

            def handler(method, url, _headers, _body, _timeout):
                self.assertEqual(method, "GET")
                self.assertEqual(url, f"{vt.API_BASE}/files/{sha}")
                return _json_resp(
                    200,
                    {
                        "data": {
                            "id": sha,
                            "attributes": {
                                "last_analysis_stats": {
                                    "malicious": 0,
                                    "suspicious": 0,
                                    "undetected": 68,
                                    "harmless": 4,
                                    "timeout": 0,
                                }
                            },
                        }
                    },
                )

            transport = RecordingTransport(handler)
            clock = FakeClock()
            client = vt.VirusTotalClient(
                "vt-key-reuse",
                min_interval_seconds=0,
                transport=transport,
                clock=clock.monotonic,
                sleeper=clock.sleep,
            )

            report = vt.deploy_asset(client, asset, force_rescan=False, wait_for_analysis=True)
            self.assertEqual(report.action, "reused")
            self.assertEqual(report.status, "completed")
            self.assertEqual(report.stats["undetected"], 68)
            self.assertEqual(report.stats["harmless"], 4)
            self.assertEqual(len(transport.calls), 1)


    def test_known_hash_without_engine_stats_is_rescanned_not_called_clean(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / "OpenTaskbar-x64.exe"
            asset.write_bytes(b"known-but-unanalysed")
            sha = hashlib.sha256(b"known-but-unanalysed").hexdigest()
            analyse_calls = {"n": 0}

            def handler(method, url, _headers, _body, _timeout):
                if method == "GET" and url == f"{vt.API_BASE}/files/{sha}":
                    return _json_resp(
                        200,
                        {
                            "data": {
                                "id": sha,
                                "attributes": {
                                    "last_analysis_stats": {
                                        "malicious": 0,
                                        "suspicious": 0,
                                        "undetected": 0,
                                        "harmless": 0,
                                    }
                                },
                            }
                        },
                    )
                if method == "POST" and url == f"{vt.API_BASE}/files/{sha}/analyse":
                    analyse_calls["n"] += 1
                    return _json_resp(200, {"data": {"id": "analysis-1"}})
                if method == "GET" and url == f"{vt.API_BASE}/analyses/analysis-1":
                    return _json_resp(
                        200,
                        {
                            "data": {
                                "id": "analysis-1",
                                "attributes": {
                                    "status": "completed",
                                    "stats": {
                                        "malicious": 0,
                                        "suspicious": 0,
                                        "undetected": 61,
                                        "harmless": 0,
                                    },
                                },
                            }
                        },
                    )
                raise AssertionError(f"unexpected call {method} {url}")

            transport = RecordingTransport(handler)
            clock = FakeClock()
            client = vt.VirusTotalClient(
                "vt-key-unanalysed",
                min_interval_seconds=0,
                transport=transport,
                clock=clock.monotonic,
                sleeper=clock.sleep,
            )

            report = vt.deploy_asset(
                client, asset, force_rescan=False, wait_for_analysis=True, poll_interval=0.0
            )
            self.assertEqual(analyse_calls["n"], 1)
            self.assertEqual(report.action, "rescan_requested")
            self.assertEqual(report.status, "completed")
            self.assertEqual(report.stats["undetected"], 61)
            self.assertIn("0/61 malicious", vt.format_detection_stats(report))

    def test_zero_stats_are_never_formatted_as_clean(self) -> None:
        report = vt.AssetReport(
            filename="OpenTaskbar-x64.exe",
            size_bytes=1,
            sha256="c" * 64,
            checksum_status="verified",
            expected_sha256="c" * 64,
            action="reused",
            status="completed",
            stats={"malicious": 0, "suspicious": 0, "undetected": 0, "harmless": 0},
        )
        self.assertEqual(vt.format_detection_stats(report), "No analysis")
        self.assertEqual(vt.format_status_label(report), "Not analysed")
        self.assertNotIn("Clean", vt.format_status_label(report))

    def test_force_rescan_triggers_analyse_and_polls_until_completed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / "OpenTaskbar-x64.exe"
            asset.write_bytes(b"rescan-artifact")
            sha = hashlib.sha256(b"rescan-artifact").hexdigest()
            poll_count = {"n": 0}

            def handler(method, url, _headers, _body, _timeout):
                if method == "GET" and url == f"{vt.API_BASE}/files/{sha}":
                    return _json_resp(
                        200,
                        {"data": {"id": sha, "attributes": {"last_analysis_stats": {"malicious": 1}}}},
                    )
                if method == "POST" and url == f"{vt.API_BASE}/files/{sha}/analyse":
                    return _json_resp(200, {"data": {"type": "analysis", "id": "rescan-42"}})
                if method == "GET" and url == f"{vt.API_BASE}/analyses/rescan-42":
                    poll_count["n"] += 1
                    if poll_count["n"] < 2:
                        return _json_resp(200, {"data": {"attributes": {"status": "queued"}}})
                    return _json_resp(
                        200,
                        {
                            "data": {
                                "attributes": {
                                    "status": "completed",
                                    "stats": {
                                        "malicious": 0,
                                        "suspicious": 0,
                                        "undetected": 70,
                                        "harmless": 0,
                                    },
                                }
                            }
                        },
                    )
                raise AssertionError(f"Unexpected call: {method} {url}")

            transport = RecordingTransport(handler)
            clock = FakeClock()
            client = vt.VirusTotalClient(
                "vt-key-rescan",
                min_interval_seconds=0,
                transport=transport,
                clock=clock.monotonic,
                sleeper=clock.sleep,
            )

            report = vt.deploy_asset(
                client,
                asset,
                force_rescan=True,
                wait_for_analysis=True,
                poll_timeout=120,
                poll_interval=15,
            )
            self.assertEqual(report.action, "rescan_requested")
            self.assertEqual(report.status, "completed")
            self.assertEqual(report.analysis_id, "rescan-42")
            self.assertEqual(report.stats["malicious"], 0)
            self.assertEqual(report.stats["undetected"], 70)
            self.assertEqual(poll_count["n"], 2)
            self.assertEqual(clock.sleeps, [15])

    def test_poll_timeout_returns_queued_without_crashing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / "OpenTaskbar-x86.msi"
            asset.write_bytes(b"slow-analysis")

            def handler(method, url, _headers, _body, _timeout):
                if method == "GET" and "/files/" in url:
                    return _json_resp(404, {"error": {"code": "NotFoundError"}})
                if method == "POST" and url == f"{vt.API_BASE}/files":
                    return _json_resp(200, {"data": {"type": "analysis", "id": "slow-1"}})
                if method == "GET" and url == f"{vt.API_BASE}/analyses/slow-1":
                    return _json_resp(200, {"data": {"attributes": {"status": "queued"}}})
                raise AssertionError(f"Unexpected call: {method} {url}")

            clock = FakeClock(start=0.0)
            client = vt.VirusTotalClient(
                "vt-key-timeout",
                min_interval_seconds=0,
                transport=RecordingTransport(handler),
                clock=clock.monotonic,
                sleeper=clock.sleep,
            )

            report = vt.deploy_asset(
                client,
                asset,
                wait_for_analysis=True,
                poll_timeout=30,
                poll_interval=15,
            )
            self.assertEqual(report.status, "queued")
            self.assertEqual(report.analysis_id, "slow-1")
            self.assertEqual(clock.sleeps, [15, 15])
            md = vt.render_markdown_report([report])
            self.assertIn("| Pending | In progress |", md)
            self.assertIn(report.gui_url, md)

    def test_poll_completed_falls_back_to_file_report_when_stats_missing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / "OpenTaskbar-x64.msix"
            asset.write_bytes(b"fallback-stats")
            sha = hashlib.sha256(b"fallback-stats").hexdigest()
            file_gets = {"n": 0}

            def handler(method, url, _headers, _body, _timeout):
                if method == "GET" and url == f"{vt.API_BASE}/files/{sha}":
                    file_gets["n"] += 1
                    if file_gets["n"] == 1:
                        return _json_resp(404, {"error": {"code": "NotFoundError"}})
                    return _json_resp(
                        200,
                        {
                            "data": {
                                "attributes": {
                                    "last_analysis_stats": {
                                        "malicious": 0,
                                        "suspicious": 0,
                                        "undetected": 60,
                                        "harmless": 2,
                                    }
                                }
                            }
                        },
                    )
                if method == "POST" and url == f"{vt.API_BASE}/files":
                    return _json_resp(200, {"data": {"type": "analysis", "id": "fb-1"}})
                if method == "GET" and url == f"{vt.API_BASE}/analyses/fb-1":
                    return _json_resp(200, {"data": {"attributes": {"status": "completed", "stats": {}}}})
                raise AssertionError(f"Unexpected call: {method} {url}")

            clock = FakeClock()
            client = vt.VirusTotalClient(
                "vt-key-fb",
                min_interval_seconds=0,
                transport=RecordingTransport(handler),
                clock=clock.monotonic,
                sleeper=clock.sleep,
            )

            report = vt.deploy_asset(client, asset, wait_for_analysis=True)
            self.assertEqual(report.status, "completed")
            self.assertEqual(report.stats["undetected"], 60)
            self.assertEqual(report.stats["harmless"], 2)
            self.assertEqual(file_gets["n"], 2)


class RateLimitingAndRetryTests(unittest.TestCase):
    def test_rate_limiter_enforces_min_interval(self) -> None:
        clock = FakeClock(start=50.0)
        limiter = vt.RateLimiter(16.0, clock=clock.monotonic, sleeper=clock.sleep)

        self.assertEqual(limiter.wait(), 0.0)
        clock.now += 5.0
        self.assertAlmostEqual(limiter.wait(), 11.0)
        clock.now += 20.0
        self.assertEqual(limiter.wait(), 0.0)
        self.assertEqual(clock.sleeps, [11.0])

    def test_http_429_honors_retry_after_and_succeeds(self) -> None:
        attempts = {"n": 0}
        logs: list[str] = []

        def handler(_method, _url, _headers, _body, _timeout):
            attempts["n"] += 1
            if attempts["n"] == 1:
                return vt.TransportResponse(
                    status=429,
                    headers={"Retry-After": "42"},
                    body=b'{"error": {"code": "QuotaExceededError"}}',
                )
            return _json_resp(200, {"data": {"attributes": {"status": "completed", "stats": {"undetected": 50}}}})

        clock = FakeClock(start=0.0)
        client = vt.VirusTotalClient(
            "secret-429-key",
            min_interval_seconds=16.0,
            max_retries=3,
            transport=RecordingTransport(handler),
            clock=clock.monotonic,
            sleeper=clock.sleep,
            logger=logs.append,
        )

        payload = client.get_analysis("an-1")
        self.assertEqual(attempts["n"], 2)
        self.assertEqual(clock.sleeps, [42.0])
        self.assertEqual(payload["data"]["attributes"]["status"], "completed")
        self.assertTrue(all("secret-429-key" not in line for line in logs))

    def test_parse_retry_after_http_date(self) -> None:
        base_dt = datetime(2026, 6, 1, 12, 0, 0, tzinfo=timezone.utc)
        target_dt = base_dt + timedelta(seconds=35)
        http_date = email.utils.format_datetime(target_dt, usegmt=True)
        parsed = vt.parse_retry_after(http_date, now_fn=lambda: base_dt.timestamp())
        self.assertAlmostEqual(parsed or 0.0, 35.0, places=3)

    def test_http_5xx_retries_with_backoff_then_fails_sanitized(self) -> None:
        secret = "SUPER_SECRET_VT_API_KEY_999"
        logs: list[str] = []

        def handler(_method, _url, _headers, _body, _timeout):
            return vt.TransportResponse(
                status=503,
                headers={},
                body=f"backend failed for key {secret}".encode("utf-8"),
            )

        clock = FakeClock()
        client = vt.VirusTotalClient(
            secret,
            min_interval_seconds=10.0,
            max_retries=2,
            transport=RecordingTransport(handler),
            clock=clock.monotonic,
            sleeper=clock.sleep,
            logger=logs.append,
        )

        with self.assertRaises(vt.VirusTotalError) as ctx:
            client.get_analysis("an-503")

        self.assertEqual(len(clock.sleeps), 2)
        self.assertEqual(clock.sleeps, [10.0, 20.0])
        self.assertNotIn(secret, str(ctx.exception))
        self.assertNotIn(secret, repr(client))
        self.assertTrue(all(secret not in line for line in logs))


class ReportingAndMergeTests(unittest.TestCase):
    def test_markdown_table_links_and_markers(self) -> None:
        sha = "a1b2c3d4e5f6" + "0" * 52
        results = [
            vt.AssetReport(
                filename="OpenTaskbar-x64.msi",
                size_bytes=123456,
                sha256=sha,
                checksum_status="verified",
                expected_sha256=sha,
                action="uploaded",
                status="completed",
                stats={"malicious": 0, "suspicious": 0, "undetected": 71, "harmless": 1},
            ),
            vt.AssetReport(
                filename="OpenTaskbar-x86.exe",
                size_bytes=65432,
                sha256="b" * 64,
                checksum_status="verified",
                expected_sha256="b" * 64,
                action="reused",
                status="completed",
                stats={"malicious": 1, "suspicious": 2, "undetected": 65, "harmless": 0},
            ),
        ]
        md = vt.render_markdown_report(results, tag="v0.3.5-stable")
        self.assertTrue(md.startswith(vt.MARKER_START + "\n"))
        self.assertTrue(md.rstrip("\n").endswith(vt.MARKER_END))
        self.assertIn(f"[View Report](https://www.virustotal.com/gui/file/{sha})", md)
        self.assertIn("`a1b2c3d4e5f6`", md)
        self.assertIn("0/72 malicious", md)
        self.assertIn("| Clean |", md)
        self.assertIn("1/68 malicious, 2 suspicious", md)
        self.assertIn("Flagged (1 malicious) (cached)", md)

    def test_merge_release_notes_append_and_idempotent_replace(self) -> None:
        existing = (
            "## OpenTaskbar v0.3.5-stable\n\n"
            "### Download\n\nSome links\n\n"
            "### Changes\n\n- Fixed tray icons\n"
        )
        report_v1 = (
            f"{vt.MARKER_START}\n"
            "### VirusTotal Scan Results\n\n"
            "First report\n"
            f"{vt.MARKER_END}\n"
        )
        report_v2 = (
            f"{vt.MARKER_START}\n"
            "### VirusTotal Scan Results\n\n"
            "Updated report with \\1 literal backslash\n"
            f"{vt.MARKER_END}\n"
        )

        appended = vt.merge_release_notes(existing, report_v1)
        self.assertIn("### Changes\n\n- Fixed tray icons", appended)
        self.assertIn("First report", appended)
        self.assertEqual(appended.count(vt.MARKER_START), 1)
        self.assertEqual(appended.count(vt.MARKER_END), 1)

        # Applying the same report again must be byte-for-byte identical.
        appended_again = vt.merge_release_notes(appended, report_v1)
        self.assertEqual(appended, appended_again)

        # Updating replaces only the marker section and preserves trailing text too.
        with_footer = appended + "\n### Footnote\n\nKeep this section.\n"
        replaced = vt.merge_release_notes(with_footer, report_v2)
        self.assertNotIn("First report", replaced)
        self.assertIn("Updated report with \\1 literal backslash", replaced)
        self.assertIn("### Footnote\n\nKeep this section.", replaced)
        self.assertEqual(replaced.count(vt.MARKER_START), 1)
        self.assertEqual(replaced.count(vt.MARKER_END), 1)

    def test_secret_never_leaks_in_cli_outputs_or_reports(self) -> None:
        secret = "TOP_SECRET_DO_NOT_LOG_VT_KEY"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            assets_dir = root / "assets"
            assets_dir.mkdir()
            (assets_dir / "OpenTaskbar-x64.exe").write_bytes(b"exe-data")

            report_json = root / "virustotal-report.json"
            report_md = root / "virustotal-report.md"
            summary_file = root / "step-summary.md"
            existing_notes = root / "existing.md"
            merged_notes = root / "merged.md"
            existing_notes.write_text("## Release v0.3.5\n", encoding="utf-8")

            def leaky_error_transport(_method, _url, _headers, _body, _timeout):
                return vt.TransportResponse(
                    status=400,
                    headers={},
                    body=f"Bad request echoing {secret}".encode("utf-8"),
                )

            stderr_buf = io.StringIO()
            stdout_buf = io.StringIO()

            with (
                mock.patch.object(vt, "_default_transport", side_effect=leaky_error_transport),
                mock.patch.dict(
                    os.environ,
                    {
                        "VIRUSTOTAL_API_KEY": secret,
                        "GITHUB_STEP_SUMMARY": str(summary_file),
                    },
                    clear=False,
                ),
                mock.patch.object(sys, "stderr", stderr_buf),
                mock.patch.object(sys, "stdout", stdout_buf),
            ):
                rc = vt.main(
                    [
                        "--assets-dir",
                        str(assets_dir),
                        "--tag",
                        "v0.3.5-stable",
                        "--report-json",
                        str(report_json),
                        "--report-md",
                        str(report_md),
                        "--min-interval-seconds",
                        "0",
                        "--max-retries",
                        "0",
                        "--merge-release-notes",
                        str(existing_notes),
                        "--output-release-notes",
                        str(merged_notes),
                    ]
                )

            self.assertEqual(rc, 0)
            for content in (
                stdout_buf.getvalue(),
                stderr_buf.getvalue(),
                report_json.read_text(encoding="utf-8"),
                report_md.read_text(encoding="utf-8"),
                summary_file.read_text(encoding="utf-8"),
                merged_notes.read_text(encoding="utf-8"),
            ):
                self.assertNotIn(secret, content)

            # Standalone merge mode should work without VIRUSTOTAL_API_KEY set.
            merged_standalone = root / "merged-standalone.md"
            with mock.patch.dict(os.environ, {"VIRUSTOTAL_API_KEY": ""}, clear=False):
                rc_merge = vt.main(
                    [
                        "--report-md",
                        str(report_md),
                        "--merge-release-notes",
                        str(existing_notes),
                        "--output-release-notes",
                        str(merged_standalone),
                    ]
                )
            self.assertEqual(rc_merge, 0)
            self.assertEqual(
                merged_standalone.read_text(encoding="utf-8"),
                merged_notes.read_text(encoding="utf-8"),
            )

            # Passing --fail-on-error returns non-zero when an asset errors.
            with (
                mock.patch.object(vt, "_default_transport", side_effect=leaky_error_transport),
                mock.patch.dict(os.environ, {"VIRUSTOTAL_API_KEY": secret}, clear=False),
                mock.patch.object(sys, "stderr", io.StringIO()),
            ):
                rc_strict = vt.main(
                    [
                        "--assets-dir",
                        str(assets_dir),
                        "--report-json",
                        str(report_json),
                        "--report-md",
                        str(report_md),
                        "--min-interval-seconds",
                        "0",
                        "--max-retries",
                        "0",
                        "--fail-on-error",
                    ]
                )
            self.assertEqual(rc_strict, 1)


class RealHttpMultipartUploadTests(unittest.TestCase):
    def test_default_transport_streams_multipart_body_over_http(self) -> None:
        received: dict[str, object] = {}

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802
                length = int(self.headers.get("Content-Length", "0"))
                received["path"] = self.path
                received["content_type"] = self.headers.get("Content-Type", "")
                received["apikey"] = self.headers.get("x-apikey", "")
                received["body"] = self.rfile.read(length)
                payload = json.dumps({"data": {"type": "analysis", "id": "http-ok-1"}}).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

            def log_message(self, format: str, *args) -> None:  # noqa: A002
                return

        server = HTTPServer(("127.0.0.1", 0), Handler)
        port = server.server_address[1]
        thread = threading.Thread(target=server.handle_request, daemon=True)
        thread.start()

        try:
            with tempfile.TemporaryDirectory() as tmp:
                sample = Path(tmp) / "OpenTaskbar-x64.msi"
                sample.write_bytes(b"MSI-BINARY-PAYLOAD-12345")
                client = vt.VirusTotalClient(
                    "local-http-key",
                    api_base=f"http://127.0.0.1:{port}/api/v3",
                    min_interval_seconds=0,
                    max_retries=0,
                )
                action, analysis_id = client.upload_file(sample)
        finally:
            thread.join(timeout=5)
            server.server_close()

        self.assertEqual(action, "uploaded")
        self.assertEqual(analysis_id, "http-ok-1")
        self.assertEqual(received["path"], "/api/v3/files")
        self.assertEqual(received["apikey"], "local-http-key")
        self.assertIn("multipart/form-data; boundary=", str(received["content_type"]))
        self.assertIn(b"MSI-BINARY-PAYLOAD-12345", bytes(received["body"]))
        self.assertIn(b'filename="OpenTaskbar-x64.msi"', bytes(received["body"]))


if __name__ == "__main__":
    unittest.main()
