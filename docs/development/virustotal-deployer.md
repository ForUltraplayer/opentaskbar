# VirusTotal Release Deployer

OpenTaskbar uses [`.github/workflows/virustotal.yml`](../../.github/workflows/virustotal.yml) and [`.github/scripts/virustotal_deploy.py`](../../.github/scripts/virustotal_deploy.py) (pure Python 3 standard library, no third-party packages) to scan published release binaries (`.exe`, `.msi`, `.zip`, `.msix`) on VirusTotal, archive structured reports as workflow artifacts, and idempotently append scan links to GitHub Release notes.

## Configuring `VIRUSTOTAL_API_KEY`

1. In GitHub, open **Settings -> Environments -> `release`**.
2. Add an environment secret named `VIRUSTOTAL_API_KEY` containing your VirusTotal API v3 key.

If `VIRUSTOTAL_API_KEY` is not set, the deployer writes a skip notice to `$GITHUB_STEP_SUMMARY` and exits `0` so release publishing is never blocked. The script never echoes, logs, or embeds the key in reports or error messages.

## Automatic Post-Release Deployment

- **Release pipeline (`release.yml`)**: After the `publish` job uploads the 9 public release assets (8 packages + `checksums.txt`), the post-publish `virustotal` job calls `.github/workflows/virustotal.yml` with `fail_on_error: false`; `virustotal.yml` reads `VIRUSTOTAL_API_KEY` from its `release` environment without `secrets: inherit` shadowing. Network or quota errors emit warnings without failing the release.
- **Trigger scope**: `virustotal.yml` runs via `workflow_call` from `release.yml` and manually via `workflow_dispatch`; it omits `on: release: published` to avoid duplicate sequential scans per release.
- **Public asset invariant**: Scan reports (`virustotal-report.json` and `virustotal-report.md`) are uploaded only as a 90-day GitHub Actions artifact (`virustotal-report-<tag>`), never attached to the GitHub Release, preserving the 9-public-asset contract enforced by `release.yml`.
- **Idempotent release notes**: When `update_release_notes` is enabled, the script replaces only the block between `<!-- virustotal:start -->` and `<!-- virustotal:end -->` (or appends it if absent), leaving all other release notes untouched.

## Manual `workflow_dispatch` and Retro-Scanning

Only the repository owner may dispatch `VirusTotal Deployer` manually from **Actions -> VirusTotal Deployer -> Run workflow**:

| Input | Default | Purpose |
| :--- | :--- | :--- |
| `tag_name` | _(blank)_ | Specific release tag to scan (for example `v0.3.6-stable`). Leave blank to scan the latest published release. |
| `force_rescan` | `false` | Call `POST /api/v3/files/{sha256}/analyse` on files already known to VirusTotal instead of reusing cached `last_analysis_stats`. |
| `wait_for_analysis` | `true` | Poll `GET /api/v3/analyses/{id}` (up to 300 s per asset) until each scan completes before writing the report. |
| `update_release_notes` | `true` | Merge the VirusTotal Markdown table into the target GitHub Release body. |

To retro-scan an older release, enter its tag in `tag_name` and keep `update_release_notes: true`. Concurrent runs for the same tag are serialized via `concurrency.group: virustotal-<tag>` (`cancel-in-progress: false`).

## Asset Verification and Large Uploads (>32 MiB)

- **Filtering**: Only `.exe`, `.msi`, `.zip`, and `.msix` files are scanned; `checksums.txt`, `.yaml`, `.json`, and `.md` files are skipped.
- **SHA-256 cross-check**: Every binary is hashed locally and compared against `checksums.txt` when present. Any digest mismatch is flagged clearly in the report and skipped (never uploaded).
- **Pre-check**: Each asset is first queried via `GET /api/v3/files/{sha256}`. Existing reports are reused unless `--force-rescan` is requested.
- **Upload routing**:
  - Files `<= 32 MiB` (`33,554,432` bytes) upload directly via streaming `multipart/form-data` to `POST /api/v3/files`.
  - Files `> 32 MiB` request a signed URL from `GET /api/v3/files/upload_url` and stream `multipart/form-data` to that signed URL in fixed-size chunks.

## Rate-Limit and Retry Behavior

VirusTotal's public API tier allows 4 requests per minute. To stay within quota:

- Consecutive API requests are paced by `--min-interval-seconds` (default `16` seconds).
- HTTP `429` responses honor the `Retry-After` header (both delta-seconds and HTTP-date formats).
- Transient `5xx` responses (`500`, `502`, `503`, `504`) and transient network errors use bounded exponential backoff (`--max-retries`, default `4`).
- If polling exceeds `--poll-timeout` (default `300` s), the asset is recorded as `In progress` with its clickable `https://www.virustotal.com/gui/file/<sha256>` link rather than failing the run.

## Local Testing

Run the pure-stdlib unit test suite without network access or credentials:

```bash
python3 -m unittest discover -s .github/scripts -p "test_*.py" -v
```

To test release-notes merging locally without calling the VirusTotal API:

```bash
python3 .github/scripts/virustotal_deploy.py \
  --report-md virustotal-report.md \
  --merge-release-notes existing-notes.md \
  --output-release-notes merged-notes.md
```
