# Windows crate features

Each workspace crate declares only the `windows` (`0.62`) and `windows-sys` (`0.61`) features it uses. The root `Cargo.toml` pins the versions without a global feature list, so standalone builds and tests of `opentaskbar-core`, `opentaskbar-design`, `opentaskbar-ui`, `opentaskbar-shell`, `opentaskbar-platform` and `opentaskbar-widgets` do not compile app-only bindings. In a full workspace or `opentaskbar-app` build, Cargo unifies features into a single `windows 0.62` unit and a single `windows-sys 0.61` target unit.

Keep feature lists minimal: every enabled feature expands generated Win32/WinRT bindings and increases compile time.

## Duplicate versions in `Cargo.lock`

- **`windows 0.61.3`**: Pulled in solely by `gpui 0.2.2`. The dock split planned in #270 (issue #252) will remove `windows 0.61.3` from the dock build when it lands.
- **`windows-sys 0.61.2` (target vs. host)**:
  - The target build unifies OpenTaskbar's declared features with additional features (for example `Wdk_*`, `Win32_Networking_WinSock`, `Win32_Security_Authentication_*`, `Win32_System_IO` and `Win32_System_Pipes`) pulled in by `gpui`'s async/networking stack (`async-io`, `polling`, `rustix`, `schannel`, `socket2`, `tokio`, `stacker`, `tempfile`) and `zip`.
  - A second, smaller `windows-sys 0.61.2` host unit is compiled for build scripts, proc-macros, and `opentaskbar-xtask` (`winapi-util`, `winreg`, `embed-resource`).
- **`windows-sys 0.52.0` / `0.59.0`**: Present in `Cargo.lock` only for non-active target edges (`cargo tree -i windows-sys@0.52.0` and `0.59.0` are empty on `x86_64-pc-windows-msvc`).

## Intentionally omitted `windows 0.62` features

- **`Devices_Radios`**: Radio toggles use raw WinRT activation in `crates/opentaskbar-platform/src/radio.rs`.
- **`Win32_System_Ole`**: Avoided (~930 KB module plus 1,100+ OLE-gated methods across `Shell`, `Accessibility`, `Com`, `StructuredStorage`, and `Variant`) by using a local ABI-checked `RawVariant` in `crates/opentaskbar-widgets/src/uia_raw.rs` for `IUIAutomation::CreatePropertyCondition`, and an empty-`VARIANT` layout with vtable calls in `crates/opentaskbar-platform/src/logon_task.rs` for Task Scheduler `Connect`/`RegisterTask`.
- **`Graphics`**: Implied transitively by `Graphics_Capture`, `Graphics_DirectX`, and `Graphics_Effects`; no crate imports directly from `windows::Graphics`.

## Declared features per crate

| Crate | `windows 0.62` | `windows-sys 0.61` | Primary consumers |
|---|---:|---:|---|
| `opentaskbar-core` | 0 | 5 | Settings, paths, single-instance mutex, i18n |
| `opentaskbar-design` | 22 | 8 | Design tokens/themes, Direct2D/DirectWrite primitives, spatial glass, theme packs |
| `opentaskbar-ui` | 27 | 21 | DockFlyout host, popup menus/prompts, atmosphere scenes/motifs, touch, launcher policy |
| `opentaskbar-shell` | 7 | 10 | AppBar, tracker, flyout reposition, UIA |
| `opentaskbar-app` | 48 | 27 | Dock composition, GPUI settings, window picker |
| `opentaskbar-platform` | 25 | 22 | Icons, pins, audio, brightness, notifications, tray, wireless battery, logon task, monitors |
| `opentaskbar-widgets` | 10 | 17 | Media/telemetry, lyrics, diagnostics, UIA, widget snapshots |

### `opentaskbar-core` — `windows-sys` (5)

`Win32_Foundation`, `Win32_Globalization`, `Win32_Security`, `Win32_Storage_FileSystem`, `Win32_System_Threading`.

### `opentaskbar-design` — `windows` (22)

`Foundation`, `Graphics_DirectX`, `Graphics_Effects`, `System`, `UI`, `UI_Composition`, `UI_Composition_Desktop`, `UI_Composition_Effects`, `Win32_Foundation`, `Win32_Graphics_Direct2D`, `Win32_Graphics_Direct2D_Common`, `Win32_Graphics_Direct3D`, `Win32_Graphics_Direct3D11`, `Win32_Graphics_DirectComposition`, `Win32_Graphics_DirectWrite`, `Win32_Graphics_Dxgi`, `Win32_Graphics_Dxgi_Common`, `Win32_Graphics_Gdi`, `Win32_System_Com`, `Win32_System_WinRT`, `Win32_System_WinRT_Composition`, `Win32_System_WinRT_Graphics_Direct2D`.

### `opentaskbar-design` — `windows-sys` (8)

`Win32_Foundation`, `Win32_Globalization`, `Win32_Graphics_Dwm`, `Win32_Graphics_Gdi`, `Win32_System_LibraryLoader`, `Win32_System_Registry`, `Win32_UI_Controls`, `Win32_UI_WindowsAndMessaging`.

### `opentaskbar-ui` — `windows` (27)

`Foundation`, `Graphics_DirectX`, `Graphics_Effects`, `System`, `UI`, `UI_Composition`, `UI_Composition_Desktop`, `UI_Composition_Effects`, `Win32_Foundation`, `Win32_Graphics_Direct2D`, `Win32_Graphics_Direct2D_Common`, `Win32_Graphics_Direct3D`, `Win32_Graphics_Direct3D11`, `Win32_Graphics_DirectComposition`, `Win32_Graphics_DirectWrite`, `Win32_Graphics_Dxgi`, `Win32_Graphics_Dxgi_Common`, `Win32_Graphics_Gdi`, `Win32_Media_Audio`, `Win32_System_Com`, `Win32_System_Variant`, `Win32_System_WinRT`, `Win32_System_WinRT_Composition`, `Win32_System_WinRT_Graphics_Direct2D`, `Win32_UI_Shell`, `Win32_UI_Shell_Common`, `Win32_UI_Shell_PropertiesSystem`.

### `opentaskbar-ui` — `windows-sys` (21)

`Win32_Foundation`, `Win32_Globalization`, `Win32_Graphics_Dwm`, `Win32_Graphics_Gdi`, `Win32_NetworkManagement_IpHelper`, `Win32_NetworkManagement_Ndis`, `Win32_Security_Cryptography`, `Win32_Storage_FileSystem`, `Win32_System_Com`, `Win32_System_LibraryLoader`, `Win32_System_Power`, `Win32_System_Registry`, `Win32_System_Threading`, `Win32_UI_Accessibility`, `Win32_UI_Controls`, `Win32_UI_HiDpi`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_Input_Touch`, `Win32_UI_Shell`, `Win32_UI_Shell_Common`, `Win32_UI_WindowsAndMessaging`.

### `opentaskbar-shell` — `windows` (7)

`Win32_Foundation`, `Win32_System_Com`, `Win32_System_Com_StructuredStorage`, `Win32_System_Variant`, `Win32_UI_Accessibility`, `Win32_UI_Shell`, `Win32_UI_Shell_PropertiesSystem`.

### `opentaskbar-shell` — `windows-sys` (10)

`Win32_Foundation`, `Win32_Graphics_Dwm`, `Win32_Graphics_Gdi`, `Win32_System_ProcessStatus`, `Win32_System_Registry`, `Win32_System_Threading`, `Win32_UI_HiDpi`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging`.

### `opentaskbar-app` — `windows` (48)

`ApplicationModel`, `Data_Xml_Dom`, `Devices_Bluetooth`, `Devices_Bluetooth_GenericAttributeProfile`, `Devices_Display_Core`, `Devices_Enumeration`, `Foundation`, `Foundation_Collections`, `Foundation_Numerics`, `Graphics_Capture`, `Graphics_DirectX`, `Graphics_DirectX_Direct3D11`, `Graphics_Effects`, `Media_Control`, `Storage_Streams`, `System`, `UI`, `UI_Composition`, `UI_Composition_Desktop`, `UI_Composition_Effects`, `UI_Notifications`, `UI_Notifications_Management`, `Win32_Devices_Display`, `Win32_Foundation`, `Win32_Graphics_Direct2D`, `Win32_Graphics_Direct2D_Common`, `Win32_Graphics_Direct3D`, `Win32_Graphics_Direct3D11`, `Win32_Graphics_Direct3D_Fxc`, `Win32_Graphics_DirectComposition`, `Win32_Graphics_DirectWrite`, `Win32_Graphics_Dxgi`, `Win32_Graphics_Dxgi_Common`, `Win32_Graphics_Gdi`, `Win32_Media_Audio`, `Win32_Media_Audio_Endpoints`, `Win32_Storage_FileSystem`, `Win32_System_Com`, `Win32_System_Com_StructuredStorage`, `Win32_System_Variant`, `Win32_System_WinRT`, `Win32_System_WinRT_Composition`, `Win32_System_WinRT_Direct3D11`, `Win32_System_WinRT_Graphics_Capture`, `Win32_System_WinRT_Graphics_Direct2D`, `Win32_UI_Shell`, `Win32_UI_Shell_Common`, `Win32_UI_Shell_PropertiesSystem`.

The app keeps its original list because the dock, design system and settings UI still consume these bindings directly.

### `opentaskbar-app` — `windows-sys` (27)

`Win32_Foundation`, `Win32_Globalization`, `Win32_Graphics_Dwm`, `Win32_Graphics_Gdi`, `Win32_NetworkManagement_IpHelper`, `Win32_NetworkManagement_Ndis`, `Win32_Networking_WinHttp`, `Win32_Security_Cryptography`, `Win32_Storage_FileSystem`, `Win32_System_DataExchange`, `Win32_System_IO`, `Win32_System_JobObjects`, `Win32_System_LibraryLoader`, `Win32_System_Memory`, `Win32_System_Power`, `Win32_System_ProcessStatus`, `Win32_System_Registry`, `Win32_System_Shutdown`, `Win32_System_SystemInformation`, `Win32_System_Threading`, `Win32_UI_Accessibility`, `Win32_UI_Controls`, `Win32_UI_HiDpi`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_Input_Touch`, `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging`.

### `opentaskbar-platform` — `windows` (25)

`ApplicationModel`, `Data_Xml_Dom`, `Devices_Bluetooth`, `Devices_Bluetooth_GenericAttributeProfile`, `Devices_Display_Core`, `Devices_Enumeration`, `Foundation`, `Foundation_Numerics`, `Media_Control`, `Storage_Streams`, `UI_Notifications`, `UI_Notifications_Management`, `Win32_Devices_Display`, `Win32_Foundation`, `Win32_Graphics_Gdi`, `Win32_Media_Audio`, `Win32_Media_Audio_Endpoints`, `Win32_Storage_FileSystem`, `Win32_System_Com`, `Win32_System_TaskScheduler`, `Win32_System_Variant`, `Win32_System_Wmi`, `Win32_UI_Shell`, `Win32_UI_Shell_Common`, `Win32_UI_Shell_PropertiesSystem`.

`Devices_Display_Core` (plus `Foundation_Numerics`) backs the stable monitor-id probe in `monitors.rs` (WinRT `DisplayManager`).

`Win32_Storage_FileSystem` is required by the `windows 0.62` method gate on `IShellLinkW::GetPath` (`*mut WIN32_FIND_DATAW`) in `pins.rs` and `startup_registration.rs`.

### `opentaskbar-platform` — `windows-sys` (22)

`Win32_Foundation`, `Win32_Globalization`, `Win32_Graphics_Dwm`, `Win32_Graphics_Gdi`, `Win32_NetworkManagement_IpHelper`, `Win32_NetworkManagement_Ndis`, `Win32_Networking_WinHttp`, `Win32_Security_Cryptography`, `Win32_Storage_FileSystem`, `Win32_System_Com`, `Win32_System_LibraryLoader`, `Win32_System_Power`, `Win32_System_ProcessStatus`, `Win32_System_Registry`, `Win32_System_SystemInformation`, `Win32_System_Threading`, `Win32_UI_Accessibility`, `Win32_UI_Controls`, `Win32_UI_HiDpi`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging`.

### `opentaskbar-widgets` — `windows` (10)

`Foundation`, `Media_Control`, `Storage_Streams`, `Win32_Foundation`, `Win32_Media_Audio`, `Win32_Media_Audio_Endpoints`, `Win32_System_Com`, `Win32_System_Variant`, `Win32_UI_Shell`, `Win32_UI_Shell_PropertiesSystem`.

### `opentaskbar-widgets` — `windows-sys` (17)

`Win32_Foundation`, `Win32_Globalization`, `Win32_NetworkManagement_IpHelper`, `Win32_NetworkManagement_Ndis`, `Win32_Security_Cryptography`, `Win32_Storage_FileSystem`, `Win32_System_Com`, `Win32_System_LibraryLoader`, `Win32_System_Power`, `Win32_System_ProcessStatus`, `Win32_System_Registry`, `Win32_System_SystemInformation`, `Win32_System_Threading`, `Win32_UI_Accessibility`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging`.
