//! Kablosuz/Bluetooth pil veri katmanı (Rust implementation of `Services/Hardware/WirelessBattery`).
//!
//! Tek dosyada, dış bağımlılık gerektirmeyen ham Win32 FFI (setupapi.dll, hid.dll,
//! kernel32.dll, advapi32.dll) ve dinamik olarak yüklenen xinput1_4.dll kullanılır.
//! Hiçbir sağlayıcı cihazı özel olarak kilitlemez; HID I/O sınırlı overlapped
//! işlemlerle yapılır. Her sağlayıcı ayrı bir iş parçacığında çalışır ve 1.2 sn
//! içinde sonuç vermezse atlanır. 30 dakikadan eski okumalar önbellekten silinir.
//!
//! Gerçek protokoller: XInput, standart HID pil capacity/usages, Logitech HID++ 2.0,
//! Razer 90 bayt feature report, SteelSeries HID (Nova/Arctis/fare), BLE GATT
//! kayıt defteri önbelleği (WinRT yerine fallback), ayrıca vendor HID pil usages
//! (ASUS ROG, Corsair, HyperX, gamepad, ATK/VXE, 2.4G klavye). BLE GATT okuması
//! gerçek WinRT `BluetoothLEDevice` + Battery Service (0x180F / 0x2A19) üzerinden
//! yapılır; WinRT başlatılamazsa kayıt defteri önbelleğine düşülür.

#![allow(unused_imports)]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::mem::size_of;
use std::net::{TcpStream, ToSocketAddrs};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use opentaskbar_core::settings::DockSettings;

// ---------------------------------------------------------------------------
// Ortak API tipleri
// ---------------------------------------------------------------------------

use crate::win32_helpers::wide;

mod aggregate;
mod diagnostics;
mod helpers;
mod mice;
pub(crate) use mice::glorious_power;
mod model;
mod poll;
mod vendors;

pub use self::aggregate::*;
pub use self::diagnostics::request_hid_collection_dump;
pub use self::helpers::*;
pub use self::model::*;
pub use self::poll::*;
pub use self::vendors::*;

#[cfg(test)]
#[path = "../tests/unit/wireless_battery_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/wireless_battery_ws_g_tests.rs"]
mod ws_g_tests;
