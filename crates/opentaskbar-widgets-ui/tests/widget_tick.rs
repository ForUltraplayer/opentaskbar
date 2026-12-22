//! Run with --ignored --nocapture --test-threads=1 to compare warmed widget ticks and the
//! bytes a runtime holds after an hour of 2 s polls.
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use opentaskbar_core::settings::DockSettings;
use opentaskbar_widgets_ui::WidgetRuntime;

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

fn measure(label: &str, mut tick: impl FnMut()) {
    const TICKS: u32 = 1000;
    for _ in 0..10 {
        tick();
    }
    CALLS.store(0, Ordering::Relaxed);
    BYTES.store(0, Ordering::Relaxed);
    let start = Instant::now();
    for _ in 0..TICKS {
        tick();
    }
    let elapsed = start.elapsed();
    let calls = CALLS.load(Ordering::Relaxed);
    let bytes = BYTES.load(Ordering::Relaxed);
    println!(
        "{label} per iteration: {:.3} allocations, {:.3} bytes, {:?}",
        calls as f64 / f64::from(TICKS),
        bytes as f64 / f64::from(TICKS),
        elapsed / TICKS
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
