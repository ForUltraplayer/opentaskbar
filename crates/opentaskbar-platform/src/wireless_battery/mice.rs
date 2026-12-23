//! Descriptor-gated mouse telemetry. A catalog hit owns every collection of that
//! VID/PID, including unsupported shapes, so generic probes cannot cross protocols.
use super::*;
use crate::wireless_vendors_ext::compx_default_model_name;
mod catalog;
mod feature00;
use Profile::{
    A0, A5, A83, C17, Dw, EG4, Ec, G83, GWnew, GWold, HX, JM, Lamzu, Mad, NK, Nano, Press,
    SplitAny, SplitPct, SplitTen, Star, Ultimate, Ulx, We60, We61, Zero,
};
use Transport::{Cable, Unknown};
use catalog::DEVICES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transport {
    Rx,
    Cable,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Profile {
    A83,
    A5,
    Lamzu,
    HX,
    GWnew,
    GWold,
    NK,
    Zero,
    Ultimate,
    Press,
    A0,
    C17,
    JM,
    G83,
    Nano,
    Mad,
    We60,
    We61,
    /// Split feature/input receiver whose level byte is a percentage.
    SplitPct,
    /// Split receiver whose level byte is in steps of ten percent.
    SplitTen,
    /// Split receiver with an unconfirmed scale. Levels up to ten stay unreported.
    SplitAny,
    EG4,
    Ulx,
    Star,
    Ec,
    Dw,
}

impl Profile {
    pub(super) fn label(self) -> &'static str {
        match self {
            C17 => "C17",
            JM => "JM",
            Nano | Mad => "Nano",
            G83 => "G83",
            EG4 => "EG4",
            We60 => "Split-1960",
            We61 => "Split-1961",
            SplitPct => "Split-percent",
            SplitTen => "Split-tenths",
            SplitAny => "Split-guarded",
            Ec => "Zowie-EC",
            Dw => "Zowie-DW",
            Star => "FM-Starlight",
            Ulx => "FM-ULX",
            NK => "NK",
            Zero => "Zero",
            Ultimate => "Ultimate",
            A0 => "A0",
            Press => "Press",
            GWnew => "GWnew",
            GWold => "GWold",
            HX => "HX",
            Lamzu | A83 | A5 => "A83",
        }
    }
}

fn key(d: &HidDevice) -> u32 {
    u32::from(d.vid) << 16 | u32::from(d.pid)
}
fn entry(d: &HidDevice) -> Option<(Profile, Transport)> {
    let i = DEVICES.binary_search_by_key(&key(d), |r| r.0).ok()?;
    Some((DEVICES[i].1, DEVICES[i].2))
}
pub(super) fn is_catalog_pid(vid: u16, pid: u16) -> bool {
    let k = u32::from(vid) << 16 | u32::from(pid);
    DEVICES.binary_search_by_key(&k, |r| r.0).is_ok()
}
pub(super) fn reserved(d: &HidDevice) -> bool {
    entry(d).is_some() || matches!(key(d), 0x3554_FA09) || matches!(d.vid, 0x3367 | 0x361D | 0x04A5)
}
fn contains(s: &str, part: &str) -> bool {
    s.as_bytes()
        .windows(part.len())
        .any(|w| w.eq_ignore_ascii_case(part.as_bytes()))
}
fn mi1(d: &HidDevice) -> bool {
    contains(&d.path, "&mi_01")
}
fn shape(d: &HidDevice, p: Profile, t: Transport) -> bool {
    let (page, u, i, o, f) = (
        d.usage_page,
        d.usage,
        d.input_len,
        d.output_len,
        d.feature_len,
    );
    match p {
        A83 | A5 => page == 0xffff && f == 65,
        Lamzu => page == 0xffff && u == 0 && f == 65,
        HX | GWnew | GWold => f == 65,
        NK | Zero => (page, u, i, o) == (0xff05, 1, 64, 64),
        Ultimate => (page, u, i, o) == (if t == Cable { 0xffb2 } else { 0xffb3 }, 1, 64, 64),
        Press => (page, u, i, o) == (0xffb2, 1, 64, 64),
        A0 => (page, u, i, o) == (0xffa0, 2, 64, 64),
        SplitPct | SplitTen | SplitAny => (page, u, i, o, f) == (0xff02, 2, 0, 0, 17),
        C17 | JM => {
            (page, u, i, o) == (0xff02, 2, 17, 17)
                && (p == JM
                    || mi1(d)
                    || (d.vid != 0x3710
                        && !matches!(key(d), 0x3554_F5BC | 0x260D_1175 | 0x3554_F515)))
                && (key(d) != 0x3554_F515
                    || (t == Cable && contains(&d.product, "eweadn") && contains(&d.product, "s9")))
                && (key(d) != 0x3554_FB40
                    || (contains(&d.product, "mouse") && !contains(&d.product, "keyboard")))
        }
        Nano | Mad => (page, u) == (0xff10, 1) && f >= 9 && i >= 11,
        G83 => f == 65,
        We60 | We61 => (page, u, f) == (0xff02, 2, 17),
        EG4 => (page, u) == (0xff01, 2) && f >= 64,
        Ulx => (page, i, o) == (0xff00, 64, 64),
        Star => page == 0xff00 && i >= 7 && o >= 4,
        Ec => (page == 0xff || page >= 0xff00) && o == 65 && i == 65,
        Dw => page == 0xff03 && o == 16,
    }
}
pub(super) fn profile(d: &HidDevice) -> Option<Profile> {
    let (p, t) = entry(d)?;
    if matches!(key(d), 0x33E4_3854 | 0x33E4_4219) && mi1(d) && shape(d, C17, t) {
        return Some(C17);
    }
    shape(d, p, t).then_some(p)
}
fn same(a: &HidDevice, b: &HidDevice) -> bool {
    key(a) == key(b) && (!a.container.is_empty() && a.container == b.container || a.path == b.path)
}
fn score(d: &HidDevice, p: Profile) -> u8 {
    match p {
        C17 | JM => u8::from(mi1(d)),
        Ulx | Star => u8::from(d.usage == 1),
        A83 | A5 | Lamzu => u8::from(d.usage == 0) + u8::from(contains(&d.path, "&mi_02")),
        G83 => {
            u8::from(matches!(d.usage_page, 0xffa0 | 0xffff)) * 2
                + u8::from(contains(&d.path, "&mi_02"))
        }
        _ => 0,
    }
}
fn selected(d: &HidDevice, all: &[HidDevice], p: Profile, t: Transport) -> bool {
    if p == GWnew && all.iter().any(|b| same(d, b) && profile(b) == Some(C17)) {
        return false;
    }
    !all.iter().any(|b| {
        !std::ptr::eq(b, d)
            && same(d, b)
            && profile(b) == Some(p)
            && (t == Unknown || score(b, p) >= score(d, p))
    })
}
fn sibling<'a>(d: &HidDevice, all: &'a [HidDevice], page: u16, n: u16) -> Option<&'a HidDevice> {
    let mut hits = all
        .iter()
        .filter(|b| same(d, b) && b.usage_page == page && b.input_len == n);
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}
type Power = (u8, bool);
fn level(n: u8, c: bool) -> Option<Power> {
    (n <= 100).then_some((n, c))
}
fn sum(b: &[u8]) -> u8 {
    b.iter().copied().fold(0, u8::wrapping_add)
}
fn c17(b: &[u8], jm: bool) -> Option<Power> {
    if b.len() != 17 || !b.starts_with(&[8, 4]) || sum(b) != 0x55 || b[6..10] == [0; 4] {
        return None;
    }
    level(b[6], if jm { matches!(b[7], 1 | 2) } else { b[7] != 0 })
}
fn nano(b: &[u8], mad: bool) -> Option<Power> {
    let b = if b.first() == Some(&0) { &b[1..] } else { b };
    if b.len() < 10 || b[0] != 0x82 || b[9] == 0 {
        return None;
    }
    let n = b[8] & 127;
    level(n, b[8] >= 128).filter(|_| mad || n != 0)
}
fn split_level(p: Profile, power: Power) -> Option<Power> {
    match (p, power.0) {
        (SplitTen, n @ 0..=10) => Some((n * 10, power.1)),
        (SplitTen, _) | (SplitAny, 0..=10) => None,
        _ => Some(power),
    }
}
fn we(b: &[u8], cmd: u8, strict: bool) -> Option<Power> {
    if b.len() != 17
        || !b.starts_with(&[9, cmd, 0])
        || strict
            && (sum(b) != 0x55
                || b[3..5] != [0; 2]
                || !(1..=10).contains(&b[5])
                || cmd == 4 && b[5] < 2)
    {
        return None;
    }
    level(b[6], b[7] != 0)
}
pub(crate) fn glorious_power(payload: &[u8]) -> Option<Power> {
    if payload.len() < 8 || payload[0] != 0xa1 || payload[5] != 0x83 {
        return None;
    }
    level(payload[7], payload[6] != 0)
}
fn feature(p: Profile, b: &[u8]) -> Option<Power> {
    match p {
        G83 => glorious_power(b.strip_prefix(&[0])?),
        EG4 if b.len() >= 20 && b.starts_with(&[0xa1, 1]) => level(b[16], false),
        _ => None,
    }
}
fn curve(mv: u16, points: &[(u16, f64)], even: bool) -> u8 {
    let mut y = points[0].1;
    for pair in points.windows(2) {
        let [(a, x), (b, z)] = [pair[0], pair[1]];
        if mv <= b {
            y = x + (z - x) * f64::from(mv.saturating_sub(a)) / f64::from(b - a);
            break;
        }
        y = z;
    }
    if even {
        y.round_ties_even() as u8
    } else {
        y.round() as u8
    }
}
fn zowie(b: &[u8], dw: bool, cable: bool) -> Option<Power> {
    let mv = if dw {
        if b.len() != 16 || b[0] != 9 || b[1] == 0xe6 || b[4] != 0xc8 {
            return None;
        }
        u16::from_be_bytes([b[1], b[2]]).saturating_mul(10)
    } else {
        let body = match b {
            [0, rest @ ..] if rest.len() == 64 => rest,
            _ if b.len() == 64 => b,
            _ => return None,
        };
        let v = u16::from_le_bytes([body[0], body[1]]);
        if !(3000..=4500).contains(&v) {
            return None;
        }
        if (1..=100).contains(&body[2]) {
            return Some((body[2], cable));
        }
        v
    };
    (mv != 0).then(|| {
        (
            curve(
                mv,
                &[
                    (3500, 0.),
                    (3680, 10.),
                    (3760, 25.),
                    (3890, 50.),
                    (4000, 75.),
                    (4200, 100.),
                ],
                true,
            ),
            cable,
        )
    })
}
fn fm(b: &[u8], star: bool) -> Option<(u8, u8)> {
    if b.len() < 4 {
        return None;
    }
    let data = b.get(4..4 + usize::from(b[3]))?;
    if if star {
        b[0] != 2 || usize::from(b[1]) != data.len() + 2
    } else {
        b[0] != 5
    } {
        return None;
    }
    let cmd = if star { b[2] } else { b[2] & 127 };
    let n = match cmd {
        0x24 | 0x25 => *data.first()?,
        0x26 if data.len() >= 3 && data[0] <= 100 => data[0],
        5 if data.len() >= 2 => {
            let mv = u16::from_le_bytes([data[0], data[1]]);
            if matches!(mv, 0 | 65535) {
                return None;
            }
            curve(
                mv,
                &[
                    (3000, 0.2),
                    (3620, 5.),
                    (3660, 10.),
                    (3740, 25.),
                    (3880, 50.),
                    (4170, 75.),
                    (4380, 100.),
                ],
                false,
            )
        }
        _ => return None,
    };
    Some((cmd, n))
}

struct Window<'a> {
    end: Instant,
    cancel: &'a AtomicBool,
}
impl Window<'_> {
    fn left(&self) -> Option<u32> {
        if self.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let ms = self
            .end
            .saturating_duration_since(Instant::now())
            .as_millis() as u32;
        (ms > 0).then_some(ms)
    }
    fn wait(&self, ms: u32) -> Option<()> {
        if self.left()? <= ms {
            return None;
        }
        let until = Instant::now() + Duration::from_millis(u64::from(ms));
        while Instant::now() < until {
            self.left()?;
            std::thread::sleep(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(25)),
            );
        }
        self.left().map(|_| ())
    }
    fn send(&self, s: &HidSession, bytes: &[u8], control: bool) -> Option<()> {
        let left = self.left()?;
        if left < 50 {
            return None;
        }
        if !control && s.write_report(bytes, left.min(100)) {
            return Some(());
        }
        self.left()?;
        s.set_output_report(bytes).then_some(())
    }
    fn receive<T>(
        &self,
        s: &HidSession,
        len: u16,
        ms: u32,
        parse: impl Fn(&[u8]) -> Option<T>,
    ) -> Option<T> {
        let mut buf = vec![0; usize::from(len)];
        let end = self
            .end
            .min(Instant::now() + Duration::from_millis(u64::from(ms)));
        for _ in 0..32 {
            let left = self
                .left()?
                .min(end.saturating_duration_since(Instant::now()).as_millis() as u32);
            if left < 50 {
                break;
            }
            if let Some(n) = s.read_report(&mut buf, left.min(100))
                && let Some(value) = parse(&buf[..n])
            {
                return Some(value);
            }
        }
        None
    }
    fn finalmouse(&self, s: &HidSession, d: &HidDevice, star: bool) -> Option<Power> {
        if star {
            let mut req = vec![0; usize::from(d.output_len)];
            for cmd in [0xb9, 0xe0] {
                req[..4].copy_from_slice(&[1, 2, cmd, 0]);
                self.send(s, &req, false)?;
            }
            let (mut pct, mut voltage, mut charge) = (None, None, None);
            let mut tail = self.end;
            for _ in 0..32 {
                let ms = tail.saturating_duration_since(Instant::now()).as_millis() as u32;
                let Some((cmd, n)) = self.receive(s, d.input_len, ms, |b| fm(b, true)) else {
                    break;
                };
                match cmd {
                    0x24 if n == 0 => return None,
                    0x25 => charge = Some(n == 1),
                    0x26 => pct = Some(n),
                    5 => voltage = Some(n),
                    _ => {}
                }
                if pct.is_some() || voltage.is_some() {
                    tail = tail.min(Instant::now() + Duration::from_millis(150));
                }
            }
            return Some((pct.or(voltage)?, charge.unwrap_or(false)));
        }
        let query = |cmd: u8| {
            let mut req = [0; 64];
            req[..4].copy_from_slice(&[4, 2, cmd, 0]);
            self.send(s, &req, false)?;
            self.receive(s, 64, 500, |b| {
                fm(b, false).filter(|r| r.0 == cmd & 127).map(|r| r.1)
            })
        };
        if query(0xa4)? == 0 {
            return None;
        }
        Some((query(0xa6).or_else(|| query(0x85))?, query(0xa5) == Some(1)))
    }
    fn read(&self, d: &HidDevice, all: &[HidDevice], p: Profile, t: Transport) -> Option<Power> {
        self.left()?;
        if matches!(p, GWold | GWnew | A83 | A5 | Lamzu | HX) {
            return feature00::read(self, &HidSession::open(&d.path, true)?, p, t);
        }
        if matches!(p, G83 | EG4) {
            let s = HidSession::open(&d.path, true)?;
            let mut buf = vec![0; usize::from(d.feature_len)];
            let (req, delays): (&[u8], &[u32]) = if p == EG4 {
                (&[0xa1, 0xb4, 0], &[150, 250, 350])
            } else {
                (&[0, 0, 0, 2, 2, 0, 0x83], &[100])
            };
            buf[..req.len()].copy_from_slice(req);
            if self.left()? <= delays[0] || !s.set_feature(&buf) {
                return None;
            }
            for &ms in delays {
                self.wait(ms)?;
                buf.fill(0);
                buf[0] = req[0];
                if !s.get_feature(&mut buf) {
                    return None;
                }
                if p != EG4 || buf[1] != 3 {
                    return feature(p, &buf);
                }
            }
            return None;
        }
        let input = match p {
            We60 | We61 | SplitPct | SplitTen | SplitAny => sibling(d, all, 0xff01, 17)?,
            Dw => sibling(d, all, 0xff04, 16)?,
            _ => d,
        };
        let split = !std::ptr::eq(input, d);
        let s = if split {
            HidSession::open_read_only(&input.path)?
        } else {
            HidSession::open(&d.path, false)?
        };
        s.flush_mouse_input()?;
        let output = if split {
            Some(HidSession::open(&d.path, p != Dw)?)
        } else {
            None
        };
        let out = output.as_ref().unwrap_or(&s);
        self.left()?;
        match p {
            NK | Zero | Ultimate | Press | A0 => nearlink::read(self, &s, p, t),
            C17 | JM => {
                if key(d) == 0x260D_1175 {
                    let mut identify = [0; 17];
                    identify[0] = 8;
                    identify[1] = 1;
                    identify[5] = 8;
                    identify[16] = 0x44;
                    self.send(out, &identify, false)?;
                    self.receive(&s, 17, 400, |b| {
                        (b.len() == 17
                            && b.starts_with(&[8, 1, 0])
                            && b[5] == 8
                            && b[10..13] == [10, 25, 0]
                            && sum(b) == 0x55)
                            .then_some(())
                    })?;
                }
                if key(d) == 0x33E4_3854 {
                    feature00::identify(self, &s)?;
                }
                self.send(out, &build_compx_request(), key(d) == 0x373B_1278)?;
                self.receive(&s, 17, 1000, |b| c17(b, p == JM))
            }
            Nano | Mad => {
                let mut req = vec![0; usize::from(d.feature_len)];
                req[1] = 0x82;
                out.set_feature(&req).then_some(())?;
                self.receive(&s, d.input_len, 700, |b| nano(b, p == Mad))
            }
            We60 | We61 | SplitPct | SplitTen | SplitAny => {
                let query = |cmd| {
                    self.left()?;
                    let mut req = build_compx_request();
                    req[1] = cmd;
                    req[16] = 0x4d - cmd;
                    out.set_feature(&req).then_some(())?;
                    self.receive(&s, 17, 1000, |b| we(b, cmd, p != We61))
                };
                let power = split_level(p, query(4)?)?;
                (p == We61 || power.1 || query(3)?.0 == 1).then_some(power)
            }
            Ec | Dw => {
                let mut req = [0; 65];
                req[..3].copy_from_slice(if p == Dw {
                    &[8, 0xb4, 0x15]
                } else {
                    &[0, 0xa5, 3]
                });
                self.send(out, &req[..usize::from(d.output_len)], false)?;
                self.receive(&s, input.input_len, 500, |b| zowie(b, p == Dw, t == Cable))
            }
            Star | Ulx => self.finalmouse(&s, d, p == Star),
            _ => None,
        }
    }
}

// The receiver supplies the stable cache key when both transports are present.
// Only merge a documented model pair with one physical endpoint on each side.
// A shared dongle or two different serial numbers cannot establish identity.
fn receiver_for<'a>(d: &'a HidDevice, all: &'a [HidDevice]) -> Option<&'a HidDevice> {
    let (cable, rx) = match key(d) {
        0x258A_2018 | 0x258A_2031 => (0x258A_2018, 0x258A_2031),
        0x04A5_8005 | 0x04A5_8006 => (0x04A5_8005, 0x04A5_8006),
        0x373B_108B | 0x373B_108C => (0x373B_108B, 0x373B_108C),
        _ => return None,
    };
    let unique = |id| {
        let mut hits = all.iter().filter(|b| key(b) == id && profile(b).is_some());
        let first = hits.next()?;
        hits.all(|b| same(first, b)).then_some(first)
    };
    let a = unique(cable)?;
    let b = unique(rx)?;
    (a.serial.is_empty() || b.serial.is_empty() || a.serial == b.serial).then_some(b)
}
fn share(remaining: Duration, count: u32) -> Duration {
    (remaining / count.max(1)).min(Duration::from_millis(900))
}
pub(super) fn probe(
    devices: &[HidDevice],
    policy: &ProbePolicy,
    budget: &Budget,
    cancel: &AtomicBool,
    results: &mut Vec<WirelessReading>,
) {
    let candidates = devices.iter().filter_map(|d| {
        let p = profile(d)?;
        let (_, t) = entry(d)?;
        if (d.vid == 0x33e4
            && (policy.has_disabled_token("gwolves") || policy.has_disabled_token("g-wolves")))
            || (d.vid == 0x369b && policy.has_disabled_token("thunderobot"))
            || (d.vid == 0x046a && policy.has_disabled_token("cherry"))
            || (p == Press && policy.has_disabled_token("press"))
            || (d.vid == 0x391d && policy.has_disabled_token("vgn"))
            || (d.vid == 0x37b0 && policy.has_disabled_token("lamzu"))
            || (p == HX && policy.has_disabled_token("hitscan"))
            || (p == A5 && policy.has_disabled_token("mchose"))
            || (p == G83 && policy.has_disabled_token("glorious"))
            || policy.is_vid_disabled(d.vid, &d.product)
            || is_ignored_wired(d.vid, d.pid, &d.product)
            || is_ignored_wired_product(&d.product)
            || is_verified_keyboard_24g_profile(d.vid, d.pid).is_some()
            || crate::wireless_vendors_ext::is_glorious_keyboard(d.vid, d.pid, &d.product)
            || crate::wireless_vendors_ext::is_keychron_keyboard(
                d.vid,
                d.pid,
                &d.product,
                d.usage_page,
            )
            || contains(&d.product, "keyboard")
            || !selected(d, devices, p, t)
        {
            return None;
        }
        Some((d, p, t))
    });
    // Reserve a share for legacy collections (including WLMouse).
    let legacy = devices
        .iter()
        .any(|d| wlmouse_shape(d).is_ok() || compx_shape(d).is_ok());
    let mut count = candidates.clone().count() as u32 + u32::from(legacy);
    for (d, p, t) in candidates {
        if budget.expired(cancel) {
            break;
        }
        let now = Instant::now();
        let w = Window {
            end: now + share(budget.deadline.saturating_duration_since(now), count),
            cancel,
        };
        count -= 1;
        if let Some((n, c)) = w.read(d, devices, p, t)
            && !budget.expired(cancel)
        {
            let receiver = receiver_for(d, devices);
            let id = receiver.unwrap_or(d).id("compx");
            if let Some(previous) = results.iter_mut().find(|r| r.id == id) {
                if t == Cable {
                    previous.level_01 = percent_01(i32::from(n));
                    previous.is_charging = c || key(d) == 0x258A_2018;
                }
                continue;
            }
            let charging = c || receiver.is_some_and(|r| key(r) == 0x258A_2031);
            let name = if key(d) == 0x260D_1175 {
                "DAREU A950GM".to_owned()
            } else if d.product.trim().is_empty() {
                use crate::wireless_vendors_ext::{
                    endgame_gear_model_name, finalmouse_model_name, glorious_model_name,
                    zowie_model_name,
                };
                match p {
                    We60 | We61 | EG4 => endgame_gear_model_name(d.pid),
                    Ulx | Star => finalmouse_model_name(d.pid),
                    Ec | Dw => zowie_model_name(d.vid, d.pid),
                    G83 => glorious_model_name(d.vid, d.pid).unwrap_or("Glorious Wireless"),
                    _ => compx_default_model_name(d.vid, d.pid),
                }
                .to_owned()
            } else {
                d.product.clone()
            };
            results.push(reading_with_meta(
                id,
                name,
                percent_01(i32::from(n)),
                true,
                charging,
                BatterySource::CompxAtkVxe,
                WirelessDeviceKind::Mouse,
                None,
            ));
        }
    }
}
mod nearlink;
#[cfg(test)]
mod tests;
