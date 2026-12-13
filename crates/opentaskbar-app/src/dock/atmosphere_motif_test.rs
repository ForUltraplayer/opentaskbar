//! Pixel test for the daytime atmosphere motifs.
//!
//! Relocated from `opentaskbar-design`'s `d2d` module when the design layer
//! became a standalone crate: drawing a motif needs
//! `dock::dcomp::draw_atmosphere_motif_with_progress` and the dock's
//! `SurfaceAtmosphere` scene types, which must not become dependencies of the
//! design crate. The DIB/D2D primitives themselves stay in `opentaskbar-design`.

use opentaskbar_design::d2d::{DcD2d, DibBuffer};

use crate::dock::dynamic_island::{SkyTime, SurfaceAtmosphere};
use crate::widgets::WeatherKind;
use crate::widgets::telemetry::PrayerPeriod;

#[test]
fn daytime_motifs_have_visible_solar_rays() {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::HDC;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

    std::thread::spawn(|| {
        // SAFETY: use a dedicated STA thread and drop all drawing resources before COM teardown.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            {
                let buffer = DibBuffer::new(std::ptr::null_mut(), 24, 24).expect("DIB");
                let d2d = DcD2d::create().expect("D2D render target");
                let target = d2d.target();
                target
                    .BindDC(
                        HDC(buffer.dc() as _),
                        &RECT {
                            left: 0,
                            top: 0,
                            right: 24,
                            bottom: 24,
                        },
                    )
                    .unwrap();
                let noon = SkyTime::from_minutes(720);
                for scene in [
                    SurfaceAtmosphere::Weather(WeatherKind::Clear, noon),
                    SurfaceAtmosphere::Clock(noon),
                    SurfaceAtmosphere::Prayer(PrayerPeriod::Dhuhr),
                ] {
                    target.BeginDraw();
                    target.Clear(Some(
                        &windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 1.0,
                        },
                    ));
                    crate::dock::dcomp::draw_atmosphere_motif_with_progress(
                        d2d.factory(),
                        target,
                        12.0,
                        12.0,
                        scene,
                        scene.palette(false),
                        false,
                        0.0,
                        0.0,
                    )
                    .unwrap();
                    target.EndDraw(None, None).unwrap();

                    let pixels =
                        std::slice::from_raw_parts(buffer.bits().cast::<u8>(), buffer.byte_len());
                    let blue = |x: usize, y: usize| pixels[(y * 24 + x) * 4];
                    assert!(blue(12, 12) < 220, "the solar disc must be visible");
                    assert!(
                        blue(18, 11) < 240,
                        "the solar ray must be visible outside the disc"
                    );
                    assert_eq!(blue(18, 8), 255, "the gap between rays must remain clear");
                }
            }
            CoUninitialize();
        }
    })
    .join()
    .unwrap();
}
