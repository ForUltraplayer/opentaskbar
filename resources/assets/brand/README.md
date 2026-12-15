# OpenTaskbar brand assets

The three-slot dock and running-app indicator are the canonical mark. The light and dark SVG files use true negative space. Use the dark application tile for native Windows icons so the white mark remains legible on different desktop backgrounds; the mark has slightly larger optical sizing than the standalone logo.

- `logo-*.svg`: standalone transparent symbols; use the light suffix on light backgrounds and dark suffix on dark backgrounds.
- `logo-compact-*.svg`: cropped horizontal symbols.
- `app-icon-*.svg`: square app tiles.
- `wordmark-*.svg`: horizontal logo and project name.
- `readme-cover-*.svg`: opaque and transparent README headers.

The native icon is at `crates/opentaskbar-app/resources/OpenTaskBar.ico` (16, 20, 24, 32, 40, 48, 64, 96, 128 and 256 px). MSI shortcuts and ARP reuse the executable icon. MSIX assets are under `packaging/msix/Assets` and retain their original dimensions. The internal watchdog and updater are not end-user branded applications.
