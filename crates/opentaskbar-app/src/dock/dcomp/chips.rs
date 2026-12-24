use crate::dock::dcomp::*;

mod chip_marks;
mod clock_styles;
mod geometry;
mod ghost;
mod helpers;
mod media_styles;
mod net_speed;
mod opencode;
mod paint;
mod power_mode_styles;
mod productivity;
mod resources;
mod screen_time;
mod squeeze;
mod text;
pub(crate) mod weather;
pub(crate) mod wireless_battery;

pub use self::geometry::*;
pub use self::ghost::*;
pub use self::helpers::*;
pub use self::paint::*;
pub(crate) use self::productivity::flip_clock_anim_active;
pub use self::text::*;
