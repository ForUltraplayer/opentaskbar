#!/usr/bin/env python3
"""VirusTotal release asset deployer and report/release-notes updater.

Pure Python 3 standard library implementation for scanning OpenTaskbar release
artifacts (.exe, .msi, .zip, .msix) against VirusTotal API v3, enforcing public
API rate limits, generating JSON/Markdown reports, and idempotently merging
scan summaries into GitHub Release notes.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
from datetime import datetime, timezone
import email.utils
import hashlib
import io
import json
import os
from pathlib import Path
import re
import sys
import time
from typing import Any, Callable, Mapping, Optional
import urllib.error
import urllib.parse
import urllib.request
import uuid

API_BASE = "https://www.virustotal.com/api/v3"
GUI_FILE_URL_TEMPLATE = "https://www.virustotal.com/gui/file/{sha256}"
DIRECT_UPLOAD_MAX_BYTES = 32 * 1024 * 1024  # 32 MiB
ALLOWED_EXTENSIONS = frozenset({".exe", ".msi", ".zip", ".msix"})
TRANSIENT_HTTP_STATUSES = frozenset({429, 500, 502, 503, 504})

MARKER_START = "<!-- virustotal:start -->"
MARKER_END = "<!-- virustotal:end -->"

DEFAULT_MIN_INTERVAL_SECONDS = 16.0
DEFAULT_POLL_TIMEOUT_SECONDS = 300.0
DEFAULT_POLL_INTERVAL_SECONDS = 20.0
DEFAULT_MAX_RETRIES = 4
DEFAULT_HTTP_TIMEOUT_SECONDS = 120.0

_CHECKSUM_LINE_RE = re.compile(r"^([0-9a-fA-F]{64})\s+\*?(.+?)\s*$")
_MARKER_BLOCK_RE = re.compile(
    re.escape(MARKER_START) + r".*?" + re.escape(MARKER_END),
    re.DOTALL,
)


def redact_secret(text: str, api_key: Optional[str]) -> str:
    """Remove any accidental occurrence of the API key from log/error text."""
    if not api_key:
        return text
    return text.replace(api_key, "[REDACTED]")


class VirusTotalError(RuntimeError):
    """Sanitized VirusTotal client error that never exposes API credentials."""

    def __init__(self, message: str, api_key: Optional[str] = None) -> None:
        super().__init__(redact_secret(message, api_key))


@dataclass(frozen=True)
class TransportResponse:
    """Normalized HTTP response returned by a transport callable."""

    status: int
    headers: Mapping[str, str]
    body: bytes


TransportFn = Callable[
    [str, str, Mapping[str, str], Optional[Any], float],
    TransportResponse,
]


@dataclass
class AssetReport:
    """Scan outcome and metadata for a single release asset."""

    filename: str
    size_bytes: int
    sha256: str
    checksum_status: str = "no_checksums_file"
    expected_sha256: Optional[str] = None
    action: str = "none"
    status: str = "pending"
    analysis_id: Optional[str] = None
    stats: dict[str, int] = field(default_factory=dict)
    gui_url: str = ""
    error: Optional[str] = None

    def __post_init__(self) -> None:
        if not self.gui_url and self.sha256:
            self.gui_url = GUI_FILE_URL_TEMPLATE.format(sha256=self.sha256)

    def to_dict(self) -> dict[str, Any]:
        return {
            "filename": self.filename,
            "sizeBytes": self.size_bytes,
            "sha256": self.sha256,
            "checksumStatus": self.checksum_status,
            "expectedSha256": self.expected_sha256,
            "action": self.action,
            "status": self.status,
            "analysisId": self.analysis_id,
            "stats": dict(self.stats),
            "guiUrl": self.gui_url,
            "error": self.error,
        }


class MultipartFileBody:
    """Memory-bounded streaming multipart/form-data body for a single file."""

    def __init__(
        self,
        file_path: Path,
        field_name: str = "file",
        boundary: Optional[str] = None,
    ) -> None:
        self.file_path = file_path
        self.field_name = field_name
        self.boundary = boundary or f"----OpenTaskbarVT{uuid.uuid4().hex}"
        safe_name = (
            file_path.name.replace("\\", "_")
            .replace('"', "_")
            .replace("\r", "")
            .replace("\n", "")
        )
        self._prefix = (
            f"--{self.boundary}\r\n"
            f'Content-Disposition: form-data; name="{self.field_name}"; '
            f'filename="{safe_name}"\r\n'
            f"Content-Type: application/octet-stream\r\n\r\n"
        ).encode("utf-8")
        self._suffix = f"\r\n--{self.boundary}--\r\n".encode("utf-8")
        self._file_size = file_path.stat().st_size
        self.content_length = len(self._prefix) + self._file_size + len(self._suffix)
        self.content_type = f"multipart/form-data; boundary={self.boundary}"

        self._prefix_buf = io.BytesIO(self._prefix)
        self._suffix_buf = io.BytesIO(self._suffix)
        self._file_handle: Optional[io.BufferedReader] = None
        self._stage = 0  # 0=prefix, 1=file, 2=suffix, 3=eof

    def __enter__(self) -> "MultipartFileBody":
        self._file_handle = self.file_path.open("rb")
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.close()

    def close(self) -> None:
        if self._file_handle is not None:
            self._file_handle.close()
            self._file_handle = None

    def __len__(self) -> int:
        return self.content_length

    def read(self, size: int = -1) -> bytes:
        if self._stage >= 3:
            return b""
        if self._file_handle is None:
            self._file_handle = self.file_path.open("rb")

        if size is None or size < 0:
            chunks: list[bytes] = []
            while True:
                chunk = self.read(65536)
                if not chunk:
                    break
                chunks.append(chunk)
            return b"".join(chunks)

        if size == 0:
            return b""

        out = bytearray()
        remaining = size
        while remaining > 0 and self._stage < 3:
            if self._stage == 0:
                piece = self._prefix_buf.read(remaining)
                if piece:
                    out.extend(piece)
                    remaining -= len(piece)
                else:
                    self._stage = 1
            elif self._stage == 1:
                piece = self._file_handle.read(remaining)
                if piece:
                    out.extend(piece)
                    remaining -= len(piece)
                else:
                    self._stage = 2
            elif self._stage == 2:
                piece = self._suffix_buf.read(remaining)
                if piece:
                    out.extend(piece)
                    remaining -= len(piece)
                else:
                    self._stage = 3
        return bytes(out)


class RateLimiter:
    """Enforces a minimum interval between consecutive API calls."""

    def __init__(
        self,
        min_interval_seconds: float,
        clock: Callable[[], float] = time.monotonic,
        sleeper: Callable[[float], None] = time.sleep,
    ) -> None:
        self.min_interval_seconds = max(0.0, float(min_interval_seconds))
        self.clock = clock
        self.sleeper = sleeper
        self._last_request_at: Optional[float] = None

    def wait(self) -> float:
        """Sleep if needed to satisfy the minimum interval. Returns sleep time."""
        slept = 0.0
        now = self.clock()
        if self._last_request_at is not None and self.min_interval_seconds > 0.0:
            elapsed = now - self._last_request_at
            remaining = self.min_interval_seconds - elapsed
            if remaining > 0.0:
                self.sleeper(remaining)
                slept = remaining
                now = self.clock()
        self._last_request_at = now
        return slept

    def note_backoff_sleep(self) -> None:
        """Record that an explicit retry/backoff sleep just completed."""
        self._last_request_at = self.clock()


def parse_retry_after(
    header_value: Optional[str],
    now_fn: Callable[[], float] = time.time,
) -> Optional[float]:
    """Parse an HTTP Retry-After header (delta-seconds or HTTP-date)."""
    if not header_value:
        return None
    raw = header_value.strip()
    if not raw:
        return None
    try:
        seconds = float(raw)
        return max(0.0, seconds)
    except ValueError:
        pass
    try:
        dt = email.utils.parsedate_to_datetime(raw)
        if dt is None:
            return None
        if dt.tzinfo is None:
            dt = dt.replace(tzinfo=timezone.utc)
        delta = dt.timestamp() - now_fn()
        return max(0.0, delta)
    except (TypeError, ValueError, OverflowError):
        return None


def _get_header_ci(headers: Mapping[str, str], name: str) -> Optional[str]:
    target = name.lower()
    for key, value in headers.items():
        if key.lower() == target:
            return value
    return None


def _default_transport(
    method: str,
    url: str,
    headers: Mapping[str, str],
    body: Optional[Any],
    timeout: float,
) -> TransportResponse:
    req = urllib.request.Request(
        url=url,
        data=body,
        headers=dict(headers),
        method=method,
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            status = getattr(resp, "status", resp.getcode())
            resp_headers = dict(resp.headers.items())
            resp_body = resp.read()
            return TransportResponse(
                status=int(status),
                headers=resp_headers,
                body=resp_body,
            )
    except urllib.error.HTTPError as exc:
        resp_headers = dict(exc.headers.items()) if exc.headers else {}
        try:
            resp_body = exc.read()
        except Exception:
            resp_body = b""
        return TransportResponse(
            status=int(exc.code),
            headers=resp_headers,
            body=resp_body,
        )


def compute_sha256(path: Path, chunk_size: int = 65536) -> str:
    """Compute the lowercase SHA-256 hex digest of a file."""
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(chunk_size)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def discover_assets(assets_dir: Path) -> list[Path]:
    """Discover binary/package assets in assets_dir (.exe, .msi, .zip, .msix)."""
    if not assets_dir.is_dir():
        raise FileNotFoundError(f"Assets directory does not exist: {assets_dir}")
    assets: list[Path] = []
    for entry in assets_dir.iterdir():
        if not entry.is_file():
            continue
        if entry.suffix.lower() in ALLOWED_EXTENSIONS:
            assets.append(entry)
    assets.sort(key=lambda p: (p.name.lower(), p.name))
    return assets


def parse_checksums_file(path: Path) -> dict[str, str]:
    """Parse sha256sum-style checksums.txt (`<sha256> *<name>` or `<sha256>  <name>`)."""
    checksums: dict[str, str] = {}
    text = path.read_text(encoding="utf-8")
    for line in text.splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        match = _CHECKSUM_LINE_RE.match(stripped)
        if not match:
            continue
        digest = match.group(1).lower()
        name = Path(match.group(2).strip()).name
        checksums[name] = digest
    return checksums


def verify_checksum(
    filename: str,
    actual_sha256: str,
    expected_checksums: Optional[Mapping[str, str]],
) -> tuple[str, Optional[str]]:
    """Verify an asset's computed SHA-256 against checksums.txt entries."""
    if expected_checksums is None:
        return ("no_checksums_file", None)
    expected = expected_checksums.get(filename)
    if expected is None:
        return ("missing_entry", None)
    expected_norm = expected.lower()
    if expected_norm == actual_sha256.lower():
        return ("verified", expected_norm)
    return ("mismatch", expected_norm)


SCORED_STATS_KEYS = ("malicious", "suspicious", "undetected", "harmless")


def _scored_total(stats: Mapping[str, int]) -> int:
    """Engines that returned a verdict.

    VirusTotal returns a file object with zeroed (or empty) analysis stats when
    the hash is known but no completed analysis exists for it. Reporting that as
    "0/0 malicious" would present "never analysed" as "clean", so callers must
    check this before trusting `last_analysis_stats`.
    """
    return sum(stats.get(key, 0) for key in SCORED_STATS_KEYS)


def _normalize_stats(raw_stats: Any) -> dict[str, int]:
    if not isinstance(raw_stats, dict):
        return {}
    normalized: dict[str, int] = {}
    for key, value in raw_stats.items():
        if isinstance(key, str) and isinstance(value, int) and not isinstance(value, bool):
            normalized[key] = value
    return normalized


class VirusTotalClient:
    """Pure-stdlib VirusTotal v3 API client with pacing and retry/backoff."""

    def __init__(
        self,
        api_key: str,
        *,
        api_base: str = API_BASE,
        min_interval_seconds: float = DEFAULT_MIN_INTERVAL_SECONDS,
        max_retries: int = DEFAULT_MAX_RETRIES,
        http_timeout: float = DEFAULT_HTTP_TIMEOUT_SECONDS,
        transport: TransportFn = _default_transport,
        clock: Callable[[], float] = time.monotonic,
        sleeper: Callable[[float], None] = time.sleep,
        now_fn: Callable[[], float] = time.time,
        logger: Optional[Callable[[str], None]] = None,
    ) -> None:
        if not api_key or not api_key.strip():
            raise VirusTotalError("VIRUSTOTAL_API_KEY is empty")
        self._api_key = api_key.strip()
        self.api_base = api_base.rstrip("/")
        self.max_retries = max(0, int(max_retries))
        self.http_timeout = float(http_timeout)
        self.transport = transport
        self.clock = clock
        self.sleeper = sleeper
        self.now_fn = now_fn
        self.rate_limiter = RateLimiter(
            min_interval_seconds=min_interval_seconds,
            clock=clock,
            sleeper=sleeper,
        )
        self._logger = logger or (lambda msg: print(msg, file=sys.stderr))

    def __repr__(self) -> str:
        return (
            f"VirusTotalClient(api_base={self.api_base!r}, "
            f"min_interval_seconds={self.rate_limiter.min_interval_seconds!r}, "
            f"max_retries={self.max_retries!r})"
        )

    def _log(self, message: str) -> None:
        self._logger(redact_secret(message, self._api_key))

    def _compute_backoff(
        self,
        attempt: int,
        retry_after_header: Optional[str],
    ) -> float:
        retry_after = parse_retry_after(retry_after_header, now_fn=self.now_fn)
        if retry_after is not None:
            return retry_after
        base = max(self.rate_limiter.min_interval_seconds, 2.0)
        return min(120.0, base * (2 ** attempt))

    def _request_json(
        self,
        method: str,
        url: str,
        *,
        allow_404: bool = False,
        file_upload_path: Optional[Path] = None,
    ) -> tuple[int, dict[str, Any]]:
        last_error: Optional[str] = None
        for attempt in range(self.max_retries + 1):
            if attempt == 0:
                self.rate_limiter.wait()
            headers: dict[str, str] = {
                "x-apikey": self._api_key,
                "Accept": "application/json",
                "User-Agent": "OpenTaskbar-VirusTotal-Deployer/1.0",
            }
            body_ctx: Optional[MultipartFileBody] = None
            try:
                if file_upload_path is not None:
                    body_ctx = MultipartFileBody(file_upload_path)
                    body_ctx.__enter__()
                    headers["Content-Type"] = body_ctx.content_type
                    headers["Content-Length"] = str(body_ctx.content_length)
                    payload: Optional[Any] = body_ctx
                else:
                    payload = None

                resp = self.transport(
                    method,
                    url,
                    headers,
                    payload,
                    self.http_timeout,
                )
            except (urllib.error.URLError, TimeoutError, OSError) as exc:
                last_error = redact_secret(
                    f"Network error during {method} {url}: {exc}",
                    self._api_key,
                )
                if attempt < self.max_retries:
                    delay = self._compute_backoff(attempt, None)
                    self._log(
                        f"Transient network error ({last_error}); retrying in {delay:.1f}s "
                        f"(attempt {attempt + 1}/{self.max_retries})"
                    )
                    self.sleeper(delay)
                    self.rate_limiter.note_backoff_sleep()
                    continue
                raise VirusTotalError(last_error, self._api_key) from None
            finally:
                if body_ctx is not None:
                    body_ctx.close()

            if resp.status == 404 and allow_404:
                return (404, {})

            if resp.status in TRANSIENT_HTTP_STATUSES:
                retry_after = _get_header_ci(resp.headers, "Retry-After")
                last_error = (
                    f"VirusTotal API returned HTTP {resp.status} for {method} {url}"
                )
                if attempt < self.max_retries:
                    delay = self._compute_backoff(attempt, retry_after)
                    self._log(
                        f"{last_error}; backing off {delay:.1f}s "
                        f"(attempt {attempt + 1}/{self.max_retries})"
                    )
                    self.sleeper(delay)
                    self.rate_limiter.note_backoff_sleep()
                    continue
                raise VirusTotalError(
                    f"{last_error} after {self.max_retries} retries",
                    self._api_key,
                )

            if resp.status in (401, 403):
                raise VirusTotalError(
                    f"VirusTotal API authentication/authorization failed (HTTP {resp.status})",
                    self._api_key,
                )

            if resp.status < 200 or resp.status >= 300:
                snippet = redact_secret(
                    resp.body[:300].decode("utf-8", errors="replace").strip(),
                    self._api_key,
                )
                raise VirusTotalError(
                    f"VirusTotal API returned HTTP {resp.status} for {method} {url}: {snippet}",
                    self._api_key,
                )

            try:
                decoded = json.loads(resp.body.decode("utf-8")) if resp.body else {}
            except (UnicodeDecodeError, json.JSONDecodeError) as exc:
                raise VirusTotalError(
                    f"Invalid JSON response from {method} {url}: {exc}",
                    self._api_key,
                ) from None
            if not isinstance(decoded, dict):
                raise VirusTotalError(
                    f"Unexpected JSON payload type from {method} {url}",
                    self._api_key,
                )
            return (resp.status, decoded)

        raise VirusTotalError(
            last_error or f"Request failed for {method} {url}",
            self._api_key,
        )

    def get_file_report(self, sha256: str) -> Optional[dict[str, Any]]:
        """Fetch an existing VirusTotal file object by SHA-256, or None if 404."""
        url = f"{self.api_base}/files/{urllib.parse.quote(sha256, safe='')}"
        status, payload = self._request_json("GET", url, allow_404=True)
        if status == 404:
            return None
        return payload

    def request_rescan(self, sha256: str) -> str:
        """Trigger a re-analysis for an existing file record and return analysis ID."""
        url = f"{self.api_base}/files/{urllib.parse.quote(sha256, safe='')}/analyse"
        _, payload = self._request_json("POST", url)
        analysis_id = payload.get("data", {}).get("id")
        if not isinstance(analysis_id, str) or not analysis_id:
            raise VirusTotalError(
                "VirusTotal /analyse response missing analysis ID",
                self._api_key,
            )
        return analysis_id

    def get_large_upload_url(self) -> str:
        """Obtain a signed upload URL for files larger than 32 MiB."""
        url = f"{self.api_base}/files/upload_url"
        _, payload = self._request_json("GET", url)
        upload_url = payload.get("data")
        if not isinstance(upload_url, str) or not upload_url.startswith("https://"):
            raise VirusTotalError(
                "VirusTotal /files/upload_url returned an invalid upload URL",
                self._api_key,
            )
        return upload_url

    def upload_file(self, file_path: Path) -> tuple[str, str]:
        """Upload a file (<= 32 MiB direct, > 32 MiB signed URL).

        Returns (action, analysis_id).
        """
        file_size = file_path.stat().st_size
        if file_size > DIRECT_UPLOAD_MAX_BYTES:
            upload_url = self.get_large_upload_url()
            action = "uploaded_large"
        else:
            upload_url = f"{self.api_base}/files"
            action = "uploaded"

        _, payload = self._request_json(
            "POST",
            upload_url,
            file_upload_path=file_path,
        )
        analysis_id = payload.get("data", {}).get("id")
        if not isinstance(analysis_id, str) or not analysis_id:
            raise VirusTotalError(
                f"VirusTotal upload response for {file_path.name} missing analysis ID",
                self._api_key,
            )
        return (action, analysis_id)

    def get_analysis(self, analysis_id: str) -> dict[str, Any]:
        """Retrieve a VirusTotal analysis object by ID."""
        url = f"{self.api_base}/analyses/{urllib.parse.quote(analysis_id, safe='')}"
        _, payload = self._request_json("GET", url)
        return payload

    def poll_analysis(
        self,
        analysis_id: str,
        *,
        sha256: str,
        timeout_seconds: float = DEFAULT_POLL_TIMEOUT_SECONDS,
        poll_interval_seconds: float = DEFAULT_POLL_INTERVAL_SECONDS,
    ) -> tuple[str, dict[str, int]]:
        """Poll GET /analyses/{id} until completed or timeout expires."""
        deadline = self.clock() + max(0.0, float(timeout_seconds))
        interval = max(0.0, float(poll_interval_seconds))

        while True:
            payload = self.get_analysis(analysis_id)
            attrs = payload.get("data", {}).get("attributes", {})
            status = str(attrs.get("status", "queued"))
            if status == "completed":
                stats = _normalize_stats(attrs.get("stats"))
                if not stats:
                    file_report = self.get_file_report(sha256)
                    if file_report:
                        file_attrs = file_report.get("data", {}).get("attributes", {})
                        stats = _normalize_stats(file_attrs.get("last_analysis_stats"))
                return ("completed", stats)

            remaining = deadline - self.clock()
            if remaining <= 0.0:
                return (status or "queued", {})

            wait_time = min(interval, remaining)
            if wait_time > 0.0:
                self.sleeper(wait_time)


def deploy_asset(
    client: VirusTotalClient,
    asset_path: Path,
    *,
    expected_checksums: Optional[Mapping[str, str]] = None,
    force_rescan: bool = False,
    wait_for_analysis: bool = True,
    poll_timeout: float = DEFAULT_POLL_TIMEOUT_SECONDS,
    poll_interval: float = DEFAULT_POLL_INTERVAL_SECONDS,
) -> AssetReport:
    """Process a single asset: hash, verify checksum, pre-check/upload, poll."""
    size_bytes = asset_path.stat().st_size
    sha256 = compute_sha256(asset_path)
    checksum_status, expected_sha256 = verify_checksum(
        asset_path.name,
        sha256,
        expected_checksums,
    )
    report = AssetReport(
        filename=asset_path.name,
        size_bytes=size_bytes,
        sha256=sha256,
        checksum_status=checksum_status,
        expected_sha256=expected_sha256,
    )

    if checksum_status == "mismatch":
        report.action = "skipped"
        report.status = "checksum_mismatch"
        report.error = (
            f"SHA-256 mismatch for {asset_path.name}: "
            f"expected {expected_sha256}, computed {sha256}"
        )
        return report

    try:
        existing = client.get_file_report(sha256)
        if existing is not None:
            if not force_rescan:
                attrs = existing.get("data", {}).get("attributes", {})
                stats = _normalize_stats(attrs.get("last_analysis_stats"))
                if _scored_total(stats) > 0:
                    report.action = "reused"
                    report.status = "completed"
                    report.stats = stats
                    return report
                # The hash is known but VirusTotal has no engine verdicts for it
                # (never analysed, or the record predates the analysis cache).
                # Ask for an analysis instead of labelling 0/0 as "Clean".
            analysis_id = client.request_rescan(sha256)
            report.action = "rescan_requested"
            report.analysis_id = analysis_id
        else:
            action, analysis_id = client.upload_file(asset_path)
            report.action = action
            report.analysis_id = analysis_id

        if wait_for_analysis and report.analysis_id:
            poll_status, stats = client.poll_analysis(
                report.analysis_id,
                sha256=sha256,
                timeout_seconds=poll_timeout,
                poll_interval_seconds=poll_interval,
            )
            report.status = poll_status
            report.stats = stats
        else:
            report.status = "submitted"
    except VirusTotalError as exc:
        report.status = "error"
        report.error = str(exc)

    return report


def deploy_directory(
    client: VirusTotalClient,
    assets_dir: Path,
    *,
    checksums_path: Optional[Path] = None,
    force_rescan: bool = False,
    wait_for_analysis: bool = True,
    poll_timeout: float = DEFAULT_POLL_TIMEOUT_SECONDS,
    poll_interval: float = DEFAULT_POLL_INTERVAL_SECONDS,
) -> list[AssetReport]:
    """Scan all eligible assets in a directory."""
    assets = discover_assets(assets_dir)
    resolved_checksums = checksums_path or (assets_dir / "checksums.txt")
    expected_checksums: Optional[dict[str, str]] = None
    if resolved_checksums.is_file():
        expected_checksums = parse_checksums_file(resolved_checksums)

    results: list[AssetReport] = []
    for asset_path in assets:
        results.append(
            deploy_asset(
                client,
                asset_path,
                expected_checksums=expected_checksums,
                force_rescan=force_rescan,
                wait_for_analysis=wait_for_analysis,
                poll_timeout=poll_timeout,
                poll_interval=poll_interval,
            )
        )
    return results


def _escape_md_cell(value: str) -> str:
    return value.replace("|", "\\|").replace("\r", " ").replace("\n", " ")


def format_detection_stats(report: AssetReport) -> str:
    """Format VirusTotal analysis stats for the Markdown summary table."""
    if report.status == "checksum_mismatch":
        return "Checksum mismatch"
    if report.status == "error":
        return "Error"
    if not report.stats:
        if report.status in ("queued", "in-progress", "submitted"):
            return "Pending"
        return "N/A"
    malicious = report.stats.get("malicious", 0)
    suspicious = report.stats.get("suspicious", 0)
    scored_total = _scored_total(report.stats)
    if scored_total <= 0:
        return "No analysis"
    total = scored_total
    if suspicious > 0:
        return f"{malicious}/{total} malicious, {suspicious} suspicious"
    return f"{malicious}/{total} malicious"


def format_status_label(report: AssetReport) -> str:
    """Human-readable status column value for the Markdown table."""
    if report.status == "checksum_mismatch":
        return "Checksum mismatch"
    if report.status == "error":
        return "Error"
    if report.status == "submitted":
        return "Submitted"
    if report.status in ("queued", "in-progress"):
        return "In progress"
    if report.status == "completed":
        if _scored_total(report.stats) <= 0:
            return "Not analysed"
        malicious = report.stats.get("malicious", 0)
        suspicious = report.stats.get("suspicious", 0)
        if malicious > 0:
            base = f"Flagged ({malicious} malicious)"
        elif suspicious > 0:
            base = f"Suspicious ({suspicious})"
        else:
            base = "Clean"
        if report.action == "reused":
            return f"{base} (cached)"
        return base
    return report.status


def build_json_report(
    results: list[AssetReport],
    *,
    tag: Optional[str] = None,
) -> dict[str, Any]:
    """Build the structured JSON report payload."""
    summary = {
        "total": len(results),
        "completed": sum(1 for r in results if r.status == "completed"),
        "reused": sum(1 for r in results if r.action == "reused"),
        "uploaded": sum(
            1 for r in results if r.action in ("uploaded", "uploaded_large")
        ),
        "rescanned": sum(1 for r in results if r.action == "rescan_requested"),
        "pending": sum(
            1 for r in results if r.status in ("submitted", "queued", "in-progress")
        ),
        "checksumMismatch": sum(1 for r in results if r.status == "checksum_mismatch"),
        "errors": sum(1 for r in results if r.status == "error"),
        "maliciousAssets": sum(
            1 for r in results if r.stats.get("malicious", 0) > 0
        ),
        "suspiciousAssets": sum(
            1 for r in results if r.stats.get("suspicious", 0) > 0
        ),
    }
    return {
        "schemaVersion": 1,
        "tag": tag,
        "generatedAt": datetime.now(timezone.utc)
        .isoformat(timespec="seconds")
        .replace("+00:00", "Z"),
        "summary": summary,
        "assets": [r.to_dict() for r in results],
    }


def render_markdown_report(
    results: list[AssetReport],
    *,
    tag: Optional[str] = None,
) -> str:
    """Render the Markdown report wrapped in idempotent HTML comment markers."""
    lines: list[str] = [
        MARKER_START,
        "### VirusTotal Scan Results",
        "",
    ]
    if not results:
        lines.append("No eligible binary release assets were found to scan.")
    else:
        lines.extend(
            [
                "| Asset | SHA-256 | Detections | Status | Report |",
                "| :--- | :--- | :--- | :--- | :--- |",
            ]
        )
        for item in results:
            short_hash = item.sha256[:12] if item.sha256 else "N/A"
            detections = _escape_md_cell(format_detection_stats(item))
            status = _escape_md_cell(format_status_label(item))
            name = _escape_md_cell(item.filename)
            link = (
                f"[View Report]({item.gui_url})"
                if item.gui_url
                else "N/A"
            )
            lines.append(
                f"| `{name}` | `{short_hash}` | {detections} | {status} | {link} |"
            )

        mismatches = [r for r in results if r.status == "checksum_mismatch"]
        if mismatches:
            lines.append("")
            lines.append("**Checksum verification warnings:**")
            for item in mismatches:
                lines.append(
                    f"- `{_escape_md_cell(item.filename)}`: expected "
                    f"`{item.expected_sha256}`, got `{item.sha256}` (skipped upload)."
                )

        errors = [r for r in results if r.status == "error" and r.error]
        if errors:
            lines.append("")
            lines.append("**Scan warnings:**")
            for item in errors:
                lines.append(
                    f"- `{_escape_md_cell(item.filename)}`: {_escape_md_cell(item.error or '')}"
                )

        lines.append("")
        lines.append(
            "_Automated VirusTotal scan links are provided for transparency. "
            "Verify downloads against `checksums.txt` and SLSA provenance attestations._"
        )

    lines.append(MARKER_END)
    return "\n".join(lines) + "\n"


def ensure_wrapped_report(report_md: str) -> str:
    """Ensure a report Markdown fragment is cleanly wrapped in start/end markers."""
    normalized = report_md.replace("\r\n", "\n").strip()
    match = _MARKER_BLOCK_RE.search(normalized)
    if match:
        return match.group(0).strip()
    return f"{MARKER_START}\n{normalized}\n{MARKER_END}"


def merge_release_notes(existing_body: str, report_md: str) -> str:
    """Idempotently replace or append the VirusTotal section in release notes."""
    normalized_body = existing_body.replace("\r\n", "\n")
    wrapped = ensure_wrapped_report(report_md)

    if _MARKER_BLOCK_RE.search(normalized_body):
        first_replaced = _MARKER_BLOCK_RE.sub(
            lambda _: wrapped,
            normalized_body,
            count=1,
        )
        # Clean up any accidental duplicate marker blocks after the first one.
        first_end = first_replaced.find(MARKER_END) + len(MARKER_END)
        head = first_replaced[:first_end]
        tail = _MARKER_BLOCK_RE.sub("", first_replaced[first_end:])
        merged = (head + tail).rstrip()
        return merged + "\n"

    stripped_body = normalized_body.rstrip()
    if not stripped_body:
        return wrapped + "\n"
    return f"{stripped_body}\n\n{wrapped}\n"


def append_step_summary(markdown_report: str) -> None:
    """Append Markdown report to $GITHUB_STEP_SUMMARY when running in GitHub Actions."""
    summary_path = os.environ.get("GITHUB_STEP_SUMMARY", "").strip()
    if not summary_path:
        return
    with Path(summary_path).open("a", encoding="utf-8", newline="\n") as handle:
        handle.write("\n")
        handle.write(markdown_report.rstrip("\n"))
        handle.write("\n")


def build_argument_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Deploy release assets to VirusTotal and update release notes.",
    )
    parser.add_argument(
        "--assets-dir",
        type=Path,
        help="Directory containing release binary assets to scan.",
    )
    parser.add_argument(
        "--tag",
        default=None,
        help="Optional release tag label stored in the JSON report.",
    )
    parser.add_argument(
        "--checksums",
        type=Path,
        default=None,
        help="Optional checksums.txt path (defaults to <assets-dir>/checksums.txt).",
    )
    parser.add_argument(
        "--report-json",
        type=Path,
        default=Path("virustotal-report.json"),
        help="Output path for JSON report (default: virustotal-report.json).",
    )
    parser.add_argument(
        "--report-md",
        type=Path,
        default=Path("virustotal-report.md"),
        help="Output/input path for Markdown report (default: virustotal-report.md).",
    )
    parser.add_argument(
        "--force-rescan",
        action="store_true",
        help="Trigger /analyse on existing VirusTotal file records instead of reusing stats.",
    )
    parser.add_argument(
        "--wait-for-analysis",
        action=argparse.BooleanOptionalAction,
        default=True,
        help="Poll VirusTotal until analyses complete (default: enabled).",
    )
    parser.add_argument(
        "--poll-timeout",
        type=float,
        default=DEFAULT_POLL_TIMEOUT_SECONDS,
        help=f"Maximum seconds to poll each analysis (default: {int(DEFAULT_POLL_TIMEOUT_SECONDS)}).",
    )
    parser.add_argument(
        "--poll-interval",
        type=float,
        default=DEFAULT_POLL_INTERVAL_SECONDS,
        help=f"Seconds between poll attempts (default: {int(DEFAULT_POLL_INTERVAL_SECONDS)}).",
    )
    parser.add_argument(
        "--min-interval-seconds",
        type=float,
        default=DEFAULT_MIN_INTERVAL_SECONDS,
        help=f"Minimum seconds between API requests (default: {int(DEFAULT_MIN_INTERVAL_SECONDS)}).",
    )
    parser.add_argument(
        "--max-retries",
        type=int,
        default=DEFAULT_MAX_RETRIES,
        help=f"Maximum retries on HTTP 429/5xx or transient network errors (default: {DEFAULT_MAX_RETRIES}).",
    )
    parser.add_argument(
        "--http-timeout",
        type=float,
        default=DEFAULT_HTTP_TIMEOUT_SECONDS,
        help=f"Per-request HTTP timeout in seconds (default: {int(DEFAULT_HTTP_TIMEOUT_SECONDS)}).",
    )
    parser.add_argument(
        "--fail-on-error",
        action=argparse.BooleanOptionalAction,
        default=False,
        help="Exit non-zero if any asset encounters an API or checksum error.",
    )
    parser.add_argument(
        "--merge-release-notes",
        type=Path,
        default=None,
        help="Path to existing release notes file to merge the VirusTotal section into.",
    )
    parser.add_argument(
        "--output-release-notes",
        type=Path,
        default=None,
        help="Output path for merged release notes (required with --merge-release-notes).",
    )
    return parser


def main(argv: Optional[list[str]] = None) -> int:
    parser = build_argument_parser()
    args = parser.parse_args(argv)

    if args.merge_release_notes is not None and args.output_release_notes is None:
        parser.error("--output-release-notes is required with --merge-release-notes")
    if args.output_release_notes is not None and args.merge_release_notes is None:
        parser.error("--merge-release-notes is required with --output-release-notes")
    if args.assets_dir is None and args.merge_release_notes is None:
        parser.error("Provide --assets-dir and/or --merge-release-notes")

    markdown_report: Optional[str] = None
    had_errors = False

    if args.assets_dir is not None:
        api_key = os.environ.get("VIRUSTOTAL_API_KEY", "").strip()
        if not api_key:
            print(
                "Error: VIRUSTOTAL_API_KEY environment variable is not set.",
                file=sys.stderr,
            )
            return 1

        client = VirusTotalClient(
            api_key=api_key,
            min_interval_seconds=args.min_interval_seconds,
            max_retries=args.max_retries,
            http_timeout=args.http_timeout,
        )
        results = deploy_directory(
            client,
            args.assets_dir,
            checksums_path=args.checksums,
            force_rescan=args.force_rescan,
            wait_for_analysis=args.wait_for_analysis,
            poll_timeout=args.poll_timeout,
            poll_interval=args.poll_interval,
        )

        json_report = build_json_report(results, tag=args.tag)
        markdown_report = render_markdown_report(results, tag=args.tag)

        args.report_json.parent.mkdir(parents=True, exist_ok=True)
        args.report_json.write_text(
            json.dumps(json_report, indent=2) + "\n",
            encoding="utf-8",
            newline="\n",
        )
        args.report_md.parent.mkdir(parents=True, exist_ok=True)
        args.report_md.write_text(
            markdown_report,
            encoding="utf-8",
            newline="\n",
        )
        append_step_summary(markdown_report)

        for item in results:
            if item.status in ("error", "checksum_mismatch"):
                had_errors = True
                print(
                    f"::warning::VirusTotal issue for {item.filename}: {item.error}",
                    file=sys.stderr,
                )
            else:
                print(
                    f"VirusTotal [{item.action}/{item.status}] {item.filename} "
                    f"({item.sha256[:12]}): {format_detection_stats(item)}"
                )

    if args.merge_release_notes is not None and args.output_release_notes is not None:
        if markdown_report is None:
            markdown_report = args.report_md.read_text(encoding="utf-8")
        existing_body = (
            args.merge_release_notes.read_text(encoding="utf-8")
            if args.merge_release_notes.is_file()
            else ""
        )
        merged = merge_release_notes(existing_body, markdown_report)
        args.output_release_notes.parent.mkdir(parents=True, exist_ok=True)
        args.output_release_notes.write_text(
            merged,
            encoding="utf-8",
            newline="\n",
        )

    if had_errors and args.fail_on_error:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
