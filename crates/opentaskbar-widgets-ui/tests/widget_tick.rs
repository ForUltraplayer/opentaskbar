//! Run with --ignored --nocapture --test-threads=1 to compare warmed widget ticks and the
//! bytes a runtime holds after an hour of 2 s polls.
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use opentaskbar_core::settings::{ChipLook, ChipLookFamily, DockSettings};
use opentaskbar_ui::chip_spec::{ChipChrome, WidgetInteraction};
use opentaskbar_widgets_ui::registry::BUILTINS;
use opentaskbar_widgets_ui::{WidgetRuntime, telemetry};

struct CountingAllocator;
static CALLS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
static LIVE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

// SAFETY: every allocation and deallocation is forwarded to the same system allocator.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        // SAFETY: the caller supplies a valid nonzero layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        // SAFETY: the pointer and layout match the forwarded allocation.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(new_size, Ordering::Relaxed);
        LIVE.fetch_add(
            new_size as isize - layout.size() as isize,
            Ordering::Relaxed,
        );
        // SAFETY: the caller supplies the original allocation and a valid new size.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[test]
#[ignore = "manual allocation and timing benchmark"]
fn widget_ticks() {
    let settings = DockSettings {
        weather_city: "Lisbon".into(),
        enabled_widgets: [
            "Clock",
            "Stopwatch",
            "Countdown",
            "DayProgress",
            "WeekProgress",
            "MonthProgress",
            "YearProgress",
            "Screenshot",
        ]
        .map(String::from)
        .into(),
        show_system_stats_widget: false,
        ..DockSettings::default()
    };
    let mut runtime = WidgetRuntime::default();
    for poll in [false, true] {
        measure(if poll { "poll" } else { "between polls" }, || {
            if poll {
                runtime.poll_now();
            }
            runtime.tick(black_box(&settings));
            black_box(&runtime);
        });
    }
    {
        let mut weather = runtime
            .weather
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        weather.city = settings.weather_city.clone();
        weather.temp_c = "21".into();
        weather.condition = "Clear".into();
        weather.today_range = "24 / 15".into();
        weather.forecast_days = vec![("Mon".into(), "Clear".into(), "24 / 15".into()); 3];
        weather.hourly = vec![
            opentaskbar_widgets_ui::telemetry::WeatherHourlyPoint {
                hour_label: "12:00".into(),
                temp_c: 21.0,
                kind: weather.kind,
                precip_prob: None
            };
            8
        ];
    }
    measure("weather chip", || {
        black_box(runtime.chip_spec("weather", &settings, false));
    });
}

/// One dock pass over every built-in widget: resolving the looks, building the specs and
/// writing the surface keys, which is all an unchanged chip costs.
#[test]
#[ignore = "manual allocation and timing benchmark"]
fn chip_look_passes() {
    let runtime = WidgetRuntime::default();
    {
        let mut currency = runtime
            .currency
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        currency.snapshot = Some(telemetry::CurrencyQuoteSnapshot {
            base: "USD".into(),
            quote: "TRY".into(),
            published_on: "2026-01-02".into(),
            latest_reference_date: "2026-01-02".into(),
            retrieved_at_unix_ms: 1,
            rate: 41.25,
            change_percent: Some(0.4),
            history: (0..30)
                .map(|day| telemetry::CurrencyRatePoint {
                    date: "2026-01-02".into(),
                    value: Some(f64::from(day)),
                })
                .collect(),
            eur_to_quote: None,
            gbp_to_quote: None,
        });
        currency.status = telemetry::CurrencyStatus::Available;
    }
    let ids: Vec<&str> = BUILTINS
        .iter()
        .filter(|widget| widget.catalog)
        .map(|widget| widget.id.as_ref())
        .collect();
    let mixed = {
        let mut settings = DockSettings::default();
        settings.set_chip_look("battery", ChipLook::Ring);
        settings
    };
    let mut selected = DockSettings::default();
    for id in &ids {
        if let Some(family) = ChipLookFamily::for_widget(id) {
            selected.set_chip_look(id, family.looks()[1]);
        }
    }
    for (name, settings) in [
        ("default", DockSettings::default()),
        ("mixed", mixed),
        ("selected", selected),
    ] {
        measure(&format!("{name} looks"), || {
            for id in &ids {
                black_box(black_box(&settings).chip_look(id));
            }
        });
        measure(&format!("{name} specs"), || {
            for id in &ids {
                black_box(runtime.chip_spec(id, black_box(&settings), true));
            }
        });
        let specs: Vec<_> = ids
            .iter()
            .map(|id| runtime.chip_spec(id, &settings, true))
            .collect();
        let mut key = String::new();
        measure(&format!("{name} surface keys"), || {
            for spec in &specs {
                spec.write_dock_surface_key(
                    &mut key,
                    (120.0, 40.0),
                    true,
                    (None, 1.0),
                    WidgetInteraction::Idle,
                    ChipChrome::Glass,
                );
                black_box(&key);
            }
        });
        for id in [
            "currency",
            "crypto",
            "stockmarket",
            "dayprogress",
            "gitstatus",
        ] {
            measure(&format!("{name} {id} spec"), || {
                black_box(runtime.chip_spec(id, black_box(&settings), true));
            });
        }
    }
    measure("forced colour query", || {
        black_box(opentaskbar_platform::win32_helpers::forced_window_colors());
    });
}

/// Prints the allocations of one warmed iteration and the median time of repeated rounds.
fn measure(label: &str, mut tick: impl FnMut()) {
    const ROUNDS: usize = 21;
    const TICKS: u32 = 100;
    for _ in 0..10 {
        tick();
    }
    CALLS.store(0, Ordering::Relaxed);
    BYTES.store(0, Ordering::Relaxed);
    let mut rounds: Vec<_> = (0..ROUNDS)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..TICKS {
                tick();
            }
            start.elapsed() / TICKS
        })
        .collect();
    let iterations = f64::from(TICKS) * ROUNDS as f64;
    let calls = CALLS.load(Ordering::Relaxed) as f64 / iterations;
    let bytes = BYTES.load(Ordering::Relaxed) as f64 / iterations;
    rounds.sort_unstable();
    println!(
        "{label} per iteration: {calls:.3} allocations, {bytes:.3} bytes, median {:?} ({:?} to {:?})",
        rounds[ROUNDS / 2],
        rounds[0],
        rounds[ROUNDS - 1],
    );
}

#[test]
#[ignore = "manual memory benchmark"]
fn bytes_held_after_an_hour() {
    let settings = DockSettings {
        enabled_widgets: ["Clock", "Stopwatch", "Stats", "NetSpeed", "Battery"]
            .map(String::from)
            .into(),
        show_system_stats_widget: false,
        ..DockSettings::default()
    };
    let before = LIVE.load(Ordering::Relaxed);
    let mut runtime = WidgetRuntime::default();
    for i in 1..=1800 {
        runtime.poll_now();
        runtime.tick(&settings);
        if i == 60 || i == 1800 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            println!(
                "live bytes after {i} polls: {}",
                LIVE.load(Ordering::Relaxed) - before
            );
        }
    }
    black_box(&runtime);
}
