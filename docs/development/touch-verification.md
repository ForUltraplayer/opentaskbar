# Touch input verification matrix

> **What this is:** a checklist for testers, not a guide for users. It lists the touch, pen and fallback situations to try on a real Windows touch device before a release. The gesture recognizer itself is covered by 18 unit tests in `crates/opentaskbar-ui/src/touch/tests.rs`; this matrix covers the Win32 glue and the three surfaces around it.
>
> **How to read it:** "not run" means nobody has tried it yet. A passing automated test does not count as a real Windows check. The development machine has no touch hardware, so every row below is **not run** until verified on a touch device.

## Code to review

All paths are Rust-only, from the workspace root:

- `crates/opentaskbar-ui/src/touch.rs`: pure gesture state machine (tap, long-press, drag, pan, flick velocity, two-finger tap, handoff re-anchoring). No Win32; unit-testable in isolation.
- `crates/opentaskbar-ui/src/touch/win32.rs`: `WM_TOUCH` decoding — `GetTouchInputInfo` batch, palm filter (`TOUCHEVENTF_PALM`), batch-relative clock, `ScreenToClient` into client DIPs plus raw screen pixels.
- `crates/opentaskbar-app/src/dock/run.rs`, `crates/opentaskbar-app/src/dock/dynamic_island/render.rs`, `crates/opentaskbar-ui/src/flyout/render/methods.rs`: `RegisterTouchWindow(hwnd, TWF_FINETOUCH)` on each surface; failure is non-fatal (OS touch→mouse emulation remains).
- `crates/opentaskbar-app/src/dock/messages/input.rs`: dock `handle_touch`, two-finger pan, flick projection into `scroll_target` (bounded, animated by the existing `WM_APP_VSYNC` easing), `clear_pointer_press` on the second finger, `SetCursorPos` on every contact so `GetCursorPos`-based code (resize drag, hover) stays correct.
- `crates/opentaskbar-app/src/dock/dynamic_island/input/pointer.rs`: island `handle_touch`; two-finger pan unused (the island pages with a single-finger swipe), second finger clears the press via `handle_capture_changed`.
- `crates/opentaskbar-ui/src/flyout/input.rs`: flyout `handle_touch` plus the extracted `handle_lbutton_down` / `handle_mouse_move` / `handle_lbutton_up` / `handle_rbutton_up` shared with the mouse arms; second finger cancels any single-finger slider/row drag.

## P0: single-finger gestures

| ID | Scenario | Expected outcome |
|---|---|---|
| TCH-01 | Tap an app icon on the dock | Activates like a mouse click; no pressed visual lingers after the lift |
| TCH-02 | Tap a dock widget | Widget's own click path fires (expand, open, etc.) |
| TCH-03 | Long-press (≥ 450 ms) an app icon | Context menu opens at the touch position (right-click equivalent) |
| TCH-04 | Drag an icon past the 10 DIP tap slop | Reorder drag begins and follows the finger; drop commits |
| TCH-05 | Tap a Dynamic Island button | Button action fires |
| TCH-06 | Swipe a single finger across the island | Widget page changes (existing swipe path) |
| TCH-07 | Tap a flyout row | Click/dismiss path fires; tapping outside content dismisses non-tray flyouts |
| TCH-08 | Drag a flyout slider | Slider follows the finger; value commits on lift |
| TCH-09 | Drag a flyout row in a reorder group | Row drag works; reorder commits on lift |
| TCH-10 | Touch-drag the dock resize edge | Resize follows the finger (`SetCursorPos` keeps `GetCursorPos` correct) |

## P1: multi-finger gestures

| ID | Scenario | Expected outcome |
|---|---|---|
| TCH-11 | Two-finger pan on the dock | Content scrolls following the fingers; the second finger clears any single-finger press visual |
| TCH-12 | Fast two-finger pan, then lift (flick) | Scroll eases toward the projected target with deceleration; a pan that stops before the lift does not flick |
| TCH-13 | Two-finger tap (no movement) | Right-click equivalent at the remaining finger's position |
| TCH-14 | Two-finger pan on the flyout | Vertical scroll follows the fingers |
| TCH-15 | Second finger lands during a slider or row drag | The drag is cancelled; no drag visual lingers through the pan |

## P2: pen, fallback and edge cases

| ID | Scenario | Expected outcome |
|---|---|---|
| TCH-16 | Pen hover over the dock | Hover highlight follows the pen (pen contacts arrive through the same `WM_TOUCH` path) |
| TCH-17 | Pen tap on an icon | Activates like a finger tap |
| TCH-18 | Palm resting on the dock while tapping | Palm contacts are filtered (`TOUCHEVENTF_PALM`); no stray taps or pans |
| TCH-19 | 100 / 125 / 150 / 200 % DPI, mixed monitors | Gestures land on the intended target (contacts decode in client DIPs) |
| TCH-20 | Touch on each monitor's dock | Each dock responds independently; recognizers are per-surface |
| TCH-21 | Settings window (GPUI) touch | Classic touch-as-mouse emulation still works (documented limitation: no `WM_TOUCH` registration there) |

## Precision Touchpad (separate from touchscreen input)

Windows routes desktop gestures through the first `Shell_TrayWnd`. In community
and portable builds the live tray observer must pass both the desktop state
query and the directional commands to Explorer. A successful Win+D or a
touchscreen test does not exercise this path.

| ID | Scenario | Expected outcome |
|---|---|---|
| TCH-22 | Enable the Windows three-finger desktop gestures. Keep two windows open and one minimized. Swipe down and then up, first with Explorer alone and then with OpenTaskbar running. Repeat the cycle. | Down shows the desktop. Up restores both open windows and leaves the previously minimized window alone. |
| TCH-23 | With OpenTaskbar running, use a different Windows three-finger assignment, then restore the original assignment. | The gestures follow the Windows assignment without an extra desktop toggle. |

## Known limitations

- The GPUI Settings window keeps the OS touch→mouse emulation; it has no `RegisterTouchWindow` call. Touch there behaves like a mouse click.
- The island does not use two-finger pan; it pages with a single-finger swipe (existing mouse path).
- Flick inertia exists on the dock only (it reuses the `WM_APP_VSYNC` easing). The flyout and island scroll/pan without release inertia.
