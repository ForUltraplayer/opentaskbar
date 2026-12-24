#![allow(unused_imports)]
use crate::*;

// Modularized facade: implementation lives in the sibling `mod` files below.
mod ai_drawer;
mod analytics_drawer;
mod appearance_pickers;
mod card;
mod developer_drawer;
mod drawer;
mod email;
mod git_status;
mod github_activity;
mod helpers;
mod insights;
mod media_style_picker;
mod net_speed;
mod opencode_drawer;
pub(crate) mod personalize;
mod preview;
mod resource_pickers;
mod screen_time;
mod stock_market;
mod weather_appearance;

pub use self::ai_drawer::*;
pub use self::analytics_drawer::*;
pub use self::appearance_pickers::*;
pub use self::card::*;
pub use self::developer_drawer::*;
pub use self::drawer::*;
pub use self::email::*;
pub use self::git_status::*;
pub use self::github_activity::*;
pub use self::helpers::*;
pub use self::media_style_picker::*;
pub use self::net_speed::*;
pub use self::opencode_drawer::*;
pub use self::preview::*;
pub use self::screen_time::*;
pub use self::stock_market::*;
pub use self::weather_appearance::*;
