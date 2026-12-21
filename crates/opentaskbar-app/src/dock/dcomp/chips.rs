use crate::dock::dcomp::*;

mod geometry;
mod ghost;
mod helpers;
mod paint;
mod productivity;
mod text;
pub(crate) mod wireless_battery;

pub use self::geometry::*;
pub use self::ghost::*;
pub use self::helpers::*;
pub use self::paint::*;
pub(crate) use self::productivity::flip_clock_anim_active;
pub use self::text::*;
