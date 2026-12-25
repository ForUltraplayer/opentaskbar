# Privacy Policy — OpenTaskbar

Last updated: 11 December 2026

## The short version

- OpenTaskbar does not collect your data and does not send it to us. There is no account, analytics, advertising, or crash reporting.
- Your settings and widget data stay on this device.
- Some features talk directly to outside services (weather, markets, email, and so on). Most only do this when you turn them on and set them up. The one exception: non-Store builds check GitHub Releases for updates by default (you can turn this off in Settings).
- You can stop any of this at any time by turning the feature off, disconnecting it in Settings, or deleting the app data folder.

## What stays on your device

OpenTaskbar stores its settings, pinned apps, widget data, themes, and logs in `%LOCALAPPDATA%\OpenTaskbar\`. Nothing in that folder is sent to us.

- The diagnostic log (`log.txt`, capped at 512 KB with one rotated backup) records local operational events — process start records (process and parent ids, exe name, truncated command-line arguments), app-bar and shell transitions, and widget errors — purely so problems can be diagnosed on your device. It is never uploaded, and API keys are never written to it. Note that log lines can contain full local file paths, which include your Windows user name.
- API keys you enter are stored separately from the settings file, encrypted with Windows DPAPI for your user account only (in the `secrets\` subfolder). They are not put in the settings file, logs, or `.otbackup` backups.
- A few values are stored in plain text in the settings file (and therefore in backups that include it): your weather place (city name and, if you used "Detect location", coordinates), and any site-uptime URLs you configure.
- If you turn on Clipboard History, copied text and images are kept on this device only, in plain text, for up to 50 items and 1–30 days by your choice; pinned items stay until you remove them.
- Notes, to-dos, and File Drop entries are local. File Drop stores file paths, not file contents, and clearing it does not delete the original files.
- When you enable Screen time, OpenTaskbar stores daily foreground usage totals, executable paths, display names and icon references for seven days in `screen-time.json` on this device. It records no window titles or input content and uploads nothing. You can pause tracking or clear history in Settings.
- When you enable Wireless & Bluetooth Batteries, OpenTaskbar keeps a bounded local battery history (`wireless-battery-history.json`, capped at 32 devices, 192 samples per device, 48 hours of history, and 256 KB on disk) on this device only, to draw the 12-hour history chart and calculate discharge-only battery estimates. Devices are keyed by a one-way SHA-256 hash of their physical identifier rather than clear-text serial numbers or Bluetooth addresses. Nothing is uploaded, and you can delete the history file or the `%LOCALAPPDATA%\OpenTaskbar` folder at any time.
- When you turn on daily data usage or the focus streak and daily sessions, OpenTaskbar keeps per-day download and upload totals for up to 90 days (`network-usage.json`) and per-day focus session and minute counts for up to 400 days (`focus-sessions.json`) on this device only. They contain no app names, addresses or sites.
- When price alerts are on, OpenTaskbar remembers which of your alert rules have already notified you (`finance-alert-state.json`: market, symbol, direction and limit, at most 20 entries) on this device only, so a restart does not repeat the same alert. No prices, times or history are stored, and turning the alerts off empties the list.

## When a feature talks to a service

Each feature sends only what it needs for that feature, directly to the service you chose. That service's own privacy policy applies to what it receives. Requests generally follow HTTPS redirects; for most authenticated provider calls the `Authorization` header is not stripped on cross-host redirects (the developer widgets are the exception and refuse redirects).

- **Weather and prayer times:** the city and country you picked, plus your app language, to Open-Meteo (`api.open-meteo.com`). If you tap "Detect location," your approximate coordinates are sent to BigDataCloud (`api.bigdatacloud.net`) to resolve a place name; the result is stored in plain text in your settings and the coordinates are then sent to Open-Meteo at roughly 100 m precision to fetch the forecast. Place and city searches use Nominatim (OpenStreetMap), and the country/city picker lists come from `countriesnow.space` (cached on disk).
- **Markets, stocks, finance, and analytics widgets:** the symbols, tickers, or API keys you configure, sent to the providers you set up — for example Binance, Kraken (`api.kraken.com`), MarketData (`api.marketdata.app`), the ECB, SEC EDGAR, payment providers such as Stripe, Polar, LemonSqueezy, Paddle, Gumroad, Dodo Payments, or Shopify, and analytics providers such as Plausible, DataFast, Dub, Resend, Supabase, and LeetCode. Off until you enable and configure them.
- **Lyrics:** the currently playing track title, artist, and track duration, sent to LRCLIB (`lrclib.net`).
- **Social and developer widgets (YouTube, Twitch, Kick, GitHub, Linear, and similar):** the channel names or usernames you enter, and your API key if you add one, sent to that service. Twitch lookups go to `gql.twitch.tv`. For GitHub, if you have not stored a token in OpenTaskbar it may read the token the GitHub CLI (`gh`) already saved on this device.
- **AI usage widgets:** only if a provider is configured. API keys you saved in Settings are used as-is, with no extra permission needed. For providers that can reuse a sign-in that already exists on this device (Claude Code, Codex, OpenCode, GitHub Copilot, Cursor), OpenTaskbar reads your local credential stores only after you explicitly agree: the first time you enable such a widget, a consent dialog tells you which local files and environment variables will be read (for example `~/.claude/.credentials.json`, `~/.codex/auth.json`, `~/.opencode/auth.json`, the GitHub Copilot app data and GitHub CLI token, and related environment variables) and asks for your confirmation. Declining keeps the widget switched off, records no consent, and the question comes back on the next activation attempt. The token is sent only as a Bearer credential to that provider's API (one provider additionally sends its account-id header) and is never sent to us. Sign-in itself happens in your own browser or terminal; with your consent given, OpenTaskbar then reads the resulting local credential files, so treat those files as readable by OpenTaskbar while the widget is enabled. If you paste your own API key instead, the local credential files are not read.
- **Email (Outlook):** only after you connect an account through Microsoft sign-in. The widget fetches only unread-message counts from Microsoft Graph (`graph.microsoft.com`); it does not download message contents. Disconnecting deletes the locally stored sign-in token; it does not revoke the token with Microsoft, so revoke access from your Microsoft account page if you want it fully invalidated.
- **Speed Test:** only when you run a test. It downloads and uploads data against Cloudflare's speed-test endpoint or a LibreSpeed server you pick (the server list is fetched from `librespeed.org`).
- **Site Uptime:** only the URLs you configure are probed. Because you enter these yourself, plain `http://` URLs are allowed and are requested exactly as typed, including any query string.
- **Connection check:** off by default. When you turn it on, a small fixed ping goes to your router, or to the address you enter, while the network details are open. The address is stored in plain text in your settings.
- **Calendar:** your calendar feed link goes to its host. The clock checks public holidays by default for supported regions. It requests the current and next year from raw.githubusercontent.com (Mainland China, holiday-cn) or date.nager.at (Japan, South Korea, Singapore, United States, France and Germany), or the Hong Kong holiday calendar from www.1823.gov.hk. The request identifies the region through the endpoint and excludes notes and reminders. Schedules and check dates are cached locally. You can turn off automatic checks or check manually in Date & Time settings.
- **Updates:** non-Store builds check GitHub Releases for a new version — this is on by default (Settings → check for updates) and checks `api.github.com` shortly after startup and every four hours, sending your app version in the request's user agent. Nothing is downloaded unless you apply the update (or enable automatic updates). Store builds update through the Microsoft Store instead.
- **Custom widgets:** a custom widget you approve runs its own program, which handles its own connections. We recommend only using custom widgets from sources you trust.

## Permissions and local features

To hide the Windows taskbar and show the dock, OpenTaskbar runs as a full-trust desktop app. It reads window and app details, media playback, and system stats locally to show widgets and shortcuts. It does not keep a history of your typing or clicks.

- Screen previews, the minimize effect, and the optional Screenshot widget capture images locally only. Genie snapshots stay in memory for up to five minutes and are never written to disk. Captures are not uploaded or logged.
- The per-process network monitor is optional and installs an elevated helper only after you approve a Windows prompt. Its traffic counters stay on this device.
- Camera/microphone indicators and notification mirroring read Windows' local state and stay on this device.

## Deleting your data

- Turn off a widget or disconnect an integration in Settings to stop its requests and remove its stored keys.
- Delete the `%LOCALAPPDATA%\OpenTaskbar` folder to remove all local data, including settings, history, secrets, and logs.

## Contact

Questions or privacy requests: https://github.com/alztrk/opentaskbar/issues
