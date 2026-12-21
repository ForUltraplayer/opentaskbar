use super::*;
use std::sync::atomic::AtomicU16;
static COUNTER: AtomicU16 = AtomicU16::new(1);

fn request(p: Profile, t: Transport, cmd: u8) -> [u8; 64] {
    let mut b = [0; 64];
    match p {
        NK | Zero => {
            b[..8].copy_from_slice(&[8, 0, 0x72, 2, 0, u8::from(t == Transport::Rx), cmd, 1]);
            b[1] = if p == Zero { 0x7d } else { sum(&b[2..]) };
        }
        Ultimate => {
            let counter = COUNTER
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    Some(n.wrapping_add(1).max(1))
                })
                .unwrap_or(1);
            b[0] = if t == Cable { 4 } else { 5 };
            b[1..3].copy_from_slice(&counter.to_le_bytes());
            b[3] = 0x1a;
        }
        A0 => b[..2].copy_from_slice(&[0xa0, 2]),
        Press => b[..2].copy_from_slice(&[6, 5]),
        _ => {}
    }
    b
}
fn parse(p: Profile, b: &[u8], cmd: u8, id: u8) -> Option<Power> {
    match p {
        NK | Zero
            if b.len() >= 8
                && b.starts_with(&[8, 0x72])
                && b[5] == cmd
                && if p == Zero {
                    b[2] == 0 && b[6] == 1
                } else {
                    b[2] != 255 && b[6] > 0
                } =>
        {
            if cmd == 15 {
                Some((0, b[7] == 1))
            } else {
                level(b[7], false).filter(|r| r.0 > 0)
            }
        }
        Ultimate if b.len() >= 10 && b[0] == id && b[3] == 0x1a => level(b[8], b[9] != 0),
        A0 if b.len() >= 23 && b.starts_with(&[0xa1, 2]) && b[20..22] == [2, 0x25] && b[22] > 0 => {
            level(b[22], false)
        }
        Press if b.len() >= 14 && b.starts_with(&[6, 5, 0x26]) => level(b[13], false),
        _ => None,
    }
}
pub(super) fn read(w: &Window<'_>, s: &HidSession, p: Profile, t: Transport) -> Option<Power> {
    let query = |cmd| {
        let b = request(p, t, cmd);
        w.send(s, &b, false)?;
        w.receive(
            s,
            64,
            if matches!(p, NK | Zero) { 700 } else { 500 },
            |frame| parse(p, frame, cmd, b[0]),
        )
    };
    let mut power = query(7)?;
    if p == NK {
        power.1 = query(15).is_some_and(|v| v.1);
    }
    Some(power)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nearlink_frames() {
        for (p, mut frame, offset) in [
            (NK, vec![8, 0x72, 0, 0, 0, 7, 1, 54], 7),
            (Zero, vec![8, 0x72, 0, 0, 0, 7, 1, 54], 7),
            (Ultimate, vec![5, 1, 0, 0x1a, 0, 0, 0, 0, 50, 0], 8),
            (
                Press,
                vec![6, 5, 0x26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 55],
                13,
            ),
            (
                A0,
                {
                    let mut b = vec![0; 23];
                    b[..2].copy_from_slice(&[0xa1, 2]);
                    b[20..].copy_from_slice(&[2, 0x25, 77]);
                    b
                },
                22,
            ),
        ] {
            let decode = |b: &[u8]| parse(p, b, 7, 5);
            assert_eq!(decode(&frame), Some((frame[offset], false)));
            assert_eq!(decode(&frame[..offset]), None);
            frame[0] ^= 1;
            assert_eq!(decode(&frame), None);
            frame[0] ^= 1;
            for n in [0, 100, 101] {
                frame[offset] = n;
                assert_eq!(
                    decode(&frame),
                    level(n, false).filter(|_| n > 0 || matches!(p, Press | Ultimate))
                );
            }
            if matches!(p, NK | Zero) {
                frame[7] = 54;
                frame[2] = 255;
                assert_eq!(decode(&frame), None);
            }
        }
        assert_eq!(
            request(NK, Transport::Rx, 7)[..8],
            [8, 0x7d, 0x72, 2, 0, 1, 7, 1]
        );
        assert_eq!(request(NK, Transport::Rx, 15)[1], 0x85);
        assert_eq!(request(NK, Cable, 7)[1], 0x7c);
        assert_eq!(request(NK, Cable, 15)[1], 0x84);
        assert_eq!(request(Zero, Cable, 7)[1], 0x7d);
    }
}
