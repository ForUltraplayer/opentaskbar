use super::*;

pub(super) fn parse(p: Profile, b: &[u8]) -> Option<Power> {
    if b.len() < 7 || b[0] != 0 {
        return None;
    }
    if p == GWold {
        return b
            .starts_with(&[0, 0xa1, 2, 0x8f])
            .then(|| level(b[6], b[5] != 0))
            .flatten();
    }
    if b.len() < 9 || b[6] != 0x83 || !matches!(b[1], 0xa1 | 0xa2) {
        return None;
    }
    let valid = match p {
        GWnew => b[3..6] == [2, 2, 0],
        Lamzu => b[1] == 0xa1 && b[5] == 0 && (2..=b.len() - 7).contains(&usize::from(b[4])),
        A5 => b[1] == 0xa1 && b[5] == 0 && b[4] == 2,
        A83 => b[4] == 2,
        HX => true,
        _ => false,
    };
    if !valid {
        return None;
    }
    let charging = if p == GWnew { b[7] != 0 } else { b[7] == 1 };
    let pct = if p == HX { b[8].max(1) } else { b[8] };
    level(pct, charging).filter(|_| pct != 0 || charging || p == GWnew)
}
pub(super) fn read(w: &Window<'_>, s: &HidSession, p: Profile, t: Transport) -> Option<Power> {
    let mut b = [0; 65];
    if p == GWold {
        b[..5].copy_from_slice(&[0, 0, 2, 0x8f, u8::from(t == Transport::Rx)]);
    } else {
        b[..7].copy_from_slice(&[0, 0, 0, 2, 2, 0, 0x83]);
    }
    let delays: &[u32] = match p {
        Lamzu => &[0, 30, 30, 30, 300, 300, 300, 300, 300, 300, 300, 300],
        GWnew | GWold => &[50; 15],

        _ => &[50; 16],
    };
    if w.left()? <= delays[0] || !s.set_feature(&b) {
        return None;
    }
    for &ms in delays {
        w.wait(ms)?;
        b.fill(0);
        if !s.get_feature(&mut b) {
            return None;
        }
        if let Some(value) = parse(p, &b) {
            return Some(value);
        }
        // A0 is pending only on Hitscan. Never poll through an explicit sleep or offline state.
        if b[1] == 0xa0 && p != HX
            || (0xa3..=0xaf).contains(&b[1])
            || (p == GWold && b[1] == 0xa2)
            || (b[6] == 0x83 && matches!(b[1], 0xa1 | 0xa2))
        {
            break;
        }
    }
    None
}

fn warg_request(nonce: u32) -> [u8; 17] {
    let mut b = [0; 17];
    b[0] = 8;
    b[1] = 1;
    b[5] = 8;
    b[6..10].copy_from_slice(&nonce.to_le_bytes());
    b[16] = 0x55u8.wrapping_sub(sum(&b));
    b
}
fn warg_reply(b: &[u8]) -> Option<()> {
    (b.len() == 17 && b.starts_with(&[8, 1, 0]) && b[5] == 8 && b[11] == 12 && sum(b) == 0x55)
        .then_some(())
}
pub(super) fn identify(w: &Window<'_>, s: &HidSession) -> Option<()> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    w.send(
        s,
        &warg_request(NEXT.fetch_add(1, Ordering::Relaxed)),
        false,
    )?;
    w.receive(s, 17, 400, warg_reply)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feature_frames() {
        for p in [A83, A5, Lamzu, HX, GWnew, GWold] {
            let mut b = [0, 0xa1, 0, 2, 2, 0, 0x83, 1, 56];
            let offset = if p == GWold {
                b[..7].copy_from_slice(&[0, 0xa1, 2, 0x8f, 1, 0, 39]);
                6
            } else {
                8
            };
            assert_eq!(parse(p, &b), Some((b[offset], p != GWold)));
            assert_eq!(parse(p, &b[..offset]), None);
            let echo = if p == GWold { 3 } else { 6 };
            b[echo] ^= 1;
            assert_eq!(parse(p, &b), None);
            b[echo] ^= 1;
            b[1] = 0xa0;
            assert_eq!(parse(p, &b), None);
            b[1] = 0xa2;
            assert_eq!(parse(p, &b).is_some(), matches!(p, A83 | GWnew | HX));
            b[1] = 0xa1;
            for n in [0, 100, 101] {
                b[offset] = n;
                assert_eq!(
                    parse(p, &b),
                    level(if p == HX { n.max(1) } else { n }, p != GWold)
                );
            }
            b[7] = 0;
            b[offset] = 0;
            assert_eq!(parse(p, &b).is_none(), matches!(p, A83 | A5 | Lamzu));
        }
    }
    #[test]
    fn warg_identity() {
        let mut b = warg_request(0x1234);
        assert_eq!(sum(&b), 0x55);
        assert!(warg_reply(&b).is_none());
        b[11] = 12;
        b[16] = b[16].wrapping_sub(12);
        assert_eq!(warg_reply(&b), Some(()));
        b[16] ^= 1;
        assert_eq!(warg_reply(&b), None);
    }
}
