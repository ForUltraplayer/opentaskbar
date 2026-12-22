//! The Quick Settings "Schedule shutdown" section. (The Start context menu
//! entry of the same name instead opens Windows' own `shutdown /i` dialog.)
//! Windows' `shutdown.exe` holds the countdown, so the PC still shuts down
//! when OpenTaskbar exits or crashes; the dock only remembers what it asked
//! for, to show it and to cancel it.

use std::ops::RangeInclusive;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

use opentaskbar_core::{i18n as loc, log};

use super::format::time_of_day_text;
use opentaskbar_design;
use opentaskbar_ui::flyout::FlyoutBlock;
use opentaskbar_ui::flyout::FlyoutButton;

/// Quick Settings click ids owned by the section.
pub const SHUTDOWN_IDS: RangeInclusive<u32> = SECTION_ID..=CANCEL_ID;
const SECTION_ID: u32 = 22;
/// The time field; its text arrives through [`ShutdownTimer::commit_time`].
pub const SHUTDOWN_TIME_ID: u32 = 23;
const SCHEDULE_ID: u32 = 24;
const CANCEL_ID: u32 = 25;

const STEP_MINUTES: u32 = 15;
const MINUTES_PER_DAY: u32 = 24 * 60;
const SECONDS_PER_DAY: u32 = MINUTES_PER_DAY * 60;
/// How far ahead the time field starts, before rounding up to a step.
const DEFAULT_LEAD_MINUTES: u32 = 60;
/// A shutdown still not done this long after its time was cancelled elsewhere.
const EXPIRY_GRACE: Duration = Duration::from_mins(2);
/// `ERROR_SHUTDOWN_IS_SCHEDULED`: a shutdown from elsewhere is already pending.
const ERROR_SHUTDOWN_IS_SCHEDULED: i32 = 1190;
/// `ERROR_NO_SHUTDOWN_IN_PROGRESS`: there was nothing to cancel.
const ERROR_NO_SHUTDOWN_IN_PROGRESS: i32 = 1116;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Schedule {
    #[default]
    None,
    /// Requested for `minute` of the local day; Windows shuts down at `deadline`.
    At { minute: u32, deadline: Instant },
    /// Windows refused a new shutdown because another one is pending.
    Elsewhere,
}

/// What the note under the section says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Notice {
    #[default]
    None,
    /// The last `shutdown.exe` call failed.
    Failed,
    /// The typed time could not be read.
    InvalidTime,
}

/// State of the section while the dock runs.
#[derive(Debug, Default)]
pub struct ShutdownTimer {
    /// The time field is unfolded.
    open: bool,
    /// Typed local minute of the day; `None` until a time is entered.
    target: Option<u32>,
    schedule: Schedule,
    notice: Notice,
}

impl ShutdownTimer {
    /// Handles a click on one of [`SHUTDOWN_IDS`]. `now_seconds` is the local
    /// second of the day; `run` calls `shutdown.exe` and returns its exit code.
    pub fn click(
        &mut self,
        id: u32,
        now_seconds: u32,
        now: Instant,
        run: impl FnOnce(&[&str]) -> Option<i32>,
    ) {
        self.schedule = self.current(now);
        match id {
            SECTION_ID => {
                self.open = !self.open;
                self.notice = Notice::None;
            }
            SCHEDULE_ID => self.schedule(now_seconds, now, run),
            CANCEL_ID => self.cancel(run),
            _ => {}
        }
    }

    fn current(&self, now: Instant) -> Schedule {
        match self.schedule {
            Schedule::At { deadline, .. } if now >= deadline + EXPIRY_GRACE => Schedule::None,
            schedule => schedule,
        }
    }

    /// Whether the Quick Settings flyout should show the shutdown section:
    /// only while it is unfolded or a shutdown is pending.
    pub fn show_in_quick_settings(&self, now: Instant) -> bool {
        self.open || self.current(now) != Schedule::None
    }

    /// `ShutdownAt <time>` label while a shutdown is pending, for the Start
    /// menu entry; `None` when nothing is scheduled by us.
    pub fn pending_label(&self, now: Instant, use_24_hour: bool) -> Option<String> {
        match self.current(now) {
            Schedule::At { minute, .. } => Some(loc::t(
                loc::Key::ShutdownAt.arg(&time_of_day_text(minute, use_24_hour)),
            )),
            Schedule::Elsewhere => Some(loc::t(loc::Key::ShutdownElsewhere).to_owned()),
            Schedule::None => None,
        }
    }

    fn target(&self, now_minute: u32) -> u32 {
        self.target.unwrap_or_else(|| default_target(now_minute))
    }

    /// Takes the time typed into the field; text that is no time keeps the
    /// previous one and says so.
    pub fn commit_time(&mut self, text: &str) {
        match parse_time(text) {
            Some(minute) => {
                self.target = Some(minute);
                self.notice = Notice::None;
            }
            None => self.notice = Notice::InvalidTime,
        }
    }

    fn schedule(
        &mut self,
        now_seconds: u32,
        now: Instant,
        run: impl FnOnce(&[&str]) -> Option<i32>,
    ) {
        let minute = self.target(now_seconds / 60);
        let seconds = seconds_until(now_seconds, minute);
        // `/f` closes applications without waiting for them, so an unsaved
        // document or a hung program cannot hold the shutdown back.
        let code = run(&["/s", "/f", "/t", &seconds.to_string()]);
        self.notice = Notice::None;
        match code {
            Some(0) => {
                self.schedule = Schedule::At {
                    minute,
                    deadline: now + Duration::from_secs(seconds.into()),
                };
                self.open = false;
            }
            Some(ERROR_SHUTDOWN_IS_SCHEDULED) => self.schedule = Schedule::Elsewhere,
            code => {
                log::warn(format!("Scheduling a shutdown failed: {code:?}"));
                self.notice = Notice::Failed;
            }
        }
    }

    fn cancel(&mut self, run: impl FnOnce(&[&str]) -> Option<i32>) {
        match run(&["/a"]) {
            Some(0 | ERROR_NO_SHUTDOWN_IN_PROGRESS) => {
                self.schedule = Schedule::None;
                self.notice = Notice::None;
            }
            code => {
                log::warn(format!("Cancelling the shutdown failed: {code:?}"));
                self.notice = Notice::Failed;
            }
        }
    }

    /// The section's Quick Settings blocks: one row, a cancel button while a
    /// shutdown is pending, and the time field while it is unfolded.
    pub fn blocks(
        &self,
        now_seconds: u32,
        now: Instant,
        use_24_hour: bool,
        is_dark: bool,
    ) -> Vec<FlyoutBlock> {
        let pal = opentaskbar_design::active_palette(is_dark);
        let schedule = self.current(now);
        let subtitle = match schedule {
            Schedule::None => loc::t(loc::Key::QuickOff).to_owned(),
            Schedule::At { minute, .. } => {
                loc::t(loc::Key::ShutdownAt.arg(&time_of_day_text(minute, use_24_hour)))
            }
            Schedule::Elsewhere => loc::t(loc::Key::ShutdownElsewhere).to_owned(),
        };
        let mut blocks = vec![FlyoutBlock::GlyphActionRow {
            id: SECTION_ID,
            glyph: 0xE7E8,
            glyph_color: if schedule == Schedule::None {
                pal.text_secondary
            } else {
                pal.accent
            },
            title: loc::t(loc::Key::ScheduleShutdown).to_owned(),
            subtitle: Some(subtitle),
            badge: None,
        }];
        if schedule != Schedule::None {
            blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
                CANCEL_ID,
                loc::t(loc::Key::ShutdownCancel),
                false,
            )]));
        } else if self.open {
            let minute = self.target(now_seconds / 60);
            blocks.push(FlyoutBlock::TextInput {
                id: SHUTDOWN_TIME_ID,
                label: std::borrow::Cow::Borrowed(loc::t(loc::Key::ShutdownTime)),
                value: time_of_day_text(minute, use_24_hour),
                numeric: false,
                password: false,
                min: 0.0,
                max: 0.0,
            });
            blocks.push(FlyoutBlock::Note(std::borrow::Cow::Owned(loc::t(
                loc::Key::ShutdownIn.arg(&duration_text(seconds_until(now_seconds, minute))),
            ))));
            blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
                SCHEDULE_ID,
                loc::t(loc::Key::ShutdownStart),
                true,
            )]));
        }
        match self.notice {
            Notice::None => {}
            Notice::Failed => blocks.push(FlyoutBlock::Note(std::borrow::Cow::Borrowed(loc::t(
                loc::Key::ShutdownFailed,
            )))),
            Notice::InvalidTime => blocks.push(FlyoutBlock::Note(std::borrow::Cow::Borrowed(
                loc::t(loc::Key::ShutdownTimeInvalid),
            ))),
        }
        blocks
    }
}

/// Opens Windows' own shutdown dialog (`shutdown /i`) without a console
/// window. `shutdown.exe` is a console program, so the usual shell launch
/// leaves its terminal visible for as long as the dialog is open. The child
/// is not waited on: the dialog runs until the user closes it, and dropping
/// its handle does not terminate it.
pub fn open_shutdown_dialog() {
    if let Err(error) = Command::new("shutdown.exe")
        .arg("/i")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        log::warn(format!("shutdown.exe /i did not start: {error}"));
    }
}

/// Runs `shutdown.exe` without a console window; `None` when it did not start.
pub fn run_shutdown_exe(args: &[&str]) -> Option<i32> {
    match Command::new("shutdown.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
    {
        Ok(status) => status.code(),
        Err(error) => {
            log::warn(format!("shutdown.exe did not start: {error}"));
            None
        }
    }
}

/// Reads a typed time of day as a local minute: `23:30`, `23.30`, `2330`,
/// `23`, or a 12-hour time with an AM/PM suffix (English or the locale's).
pub(super) fn parse_time(text: &str) -> Option<u32> {
    let text = text.trim().to_lowercase();
    let (clock, pm) = split_meridiem(&text);
    let clock = clock.trim();
    let (hour, minute) = match clock.split_once([':', '.']) {
        Some((hour, minute)) => (hour.trim().parse().ok()?, minute.trim().parse().ok()?),
        None if clock.chars().all(|c| c.is_ascii_digit()) => match clock.len() {
            1 | 2 => (clock.parse().ok()?, 0),
            3 | 4 => {
                let (hour, minute) = clock.split_at(clock.len() - 2);
                (hour.parse().ok()?, minute.parse().ok()?)
            }
            _ => return None,
        },
        None => return None,
    };
    if minute > 59 {
        return None;
    }
    let hour: u32 = match pm {
        None if hour < 24 => hour,
        Some(pm) if (1..=12).contains(&hour) => hour % 12 + if pm { 12 } else { 0 },
        _ => return None,
    };
    Some(hour * 60 + minute)
}

/// Splits an AM/PM suffix off `text`; `Some(true)` means PM.
fn split_meridiem(text: &str) -> (&str, Option<bool>) {
    let suffixes = [
        (loc::t(loc::Key::ClockPm).to_lowercase(), true),
        (loc::t(loc::Key::ClockAm).to_lowercase(), false),
        ("pm".to_owned(), true),
        ("am".to_owned(), false),
    ];
    suffixes
        .iter()
        .filter(|(suffix, _)| !suffix.is_empty())
        .find_map(|(suffix, pm)| {
            text.strip_suffix(suffix.as_str())
                .map(|rest| (rest, Some(*pm)))
        })
        .unwrap_or((text, None))
}

/// An hour from now, rounded up to the next step.
pub(super) fn default_target(now_minute: u32) -> u32 {
    (now_minute + DEFAULT_LEAD_MINUTES).div_ceil(STEP_MINUTES) * STEP_MINUTES % MINUTES_PER_DAY
}

/// Seconds from `now_seconds` to the next time the local clock reads `minute`;
/// a minute that already started today means tomorrow's.
fn seconds_until(now_seconds: u32, minute: u32) -> u32 {
    let ahead = (minute * 60 + SECONDS_PER_DAY - now_seconds % SECONDS_PER_DAY) % SECONDS_PER_DAY;
    if ahead == 0 { SECONDS_PER_DAY } else { ahead }
}

fn duration_text(seconds: u32) -> String {
    let minutes = seconds.div_ceil(60);
    if minutes < 60 {
        loc::t(loc::Key::MinutesFormat.arg(&minutes.to_string()))
    } else {
        loc::t(
            loc::Key::HoursMinutesFormat
                .args(&[&(minutes / 60).to_string(), &(minutes % 60).to_string()]),
        )
    }
}

#[cfg(test)]
mod tests;
