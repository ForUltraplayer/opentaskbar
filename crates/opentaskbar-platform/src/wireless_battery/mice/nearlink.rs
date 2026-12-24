use super::*;
use std::sync::atomic::AtomicU16;
static COUNTER: AtomicU16 = AtomicU16::new(1);
const AHUB_POWER: u8 = 0x13;
const AHUB_AWAKE: u8 = 0x14;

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
        Ahub => b[..2].copy_from_slice(&[0x0b, cmd]),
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
        // Bytes 7 and 8 name the mouse. A sleeping one leaves the block empty, which is not 0%.
        Press if b.len() >= 14 && b.starts_with(&[6, 5]) && matches!(b[2], 0x24 | 0x26) => {
            level(b[13], false).filter(|r| r.0 > 0 || b[7..9] != [0; 2])
        }
        Ahub if cmd == AHUB_AWAKE && b.len() >= 5 && b.starts_with(&[0x0a, cmd, 3, 0]) => {
            Some((b[4], false))
        }
        // The level counts only while the receiver reports a linked mouse.
        Ahub if cmd == AHUB_POWER
            && b.len() >= 21
            && b.starts_with(&[0x0a, cmd, 0x37, 0])
            && b[20] == 1 =>
        {
            level(b[18], b[17] == 1).filter(|r| r.0 > 0)
        }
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
    if p == Ahub {
        return if query(AHUB_AWAKE)?.0 == 0 {
            None
        } else {
            query(AHUB_POWER)
        };
    }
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
                vec![6, 5, 0x26, 0, 0, 0, 0, 0x34, 0x6d, 0, 0, 0, 0, 55],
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
        // The other receiver of this family answers with a shorter frame.
        let short = [6, 5, 0x24, 0, 0, 1, 0, 0x2e, 0x6d, 0x0f, 0x10, 1, 1, 0x5a];
        assert_eq!(parse(Press, &short, 7, 6), Some((90, false)));
        let ajazz_6425 = [6, 5, 0x24, 0, 0, 1, 0, 0x25, 0x6d, 0x12, 0x10, 1, 1, 0x64];
        assert_eq!(parse(Press, &ajazz_6425, 7, 6), Some((100, false)));
        let asleep = [6, 5, 0x24, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(parse(Press, &asleep, 7, 6), None);
        assert_eq!(
            request(NK, Transport::Rx, 7)[..8],
            [8, 0x7d, 0x72, 2, 0, 1, 7, 1]
        );
        assert_eq!(request(NK, Transport::Rx, 15)[1], 0x85);
        assert_eq!(request(NK, Cable, 7)[1], 0x7c);
        assert_eq!(request(NK, Cable, 15)[1], 0x84);
        assert_eq!(request(Zero, Cable, 7)[1], 0x7d);
    }
    #[test]
    fn ahub_captures() {
        assert_eq!(
            request(Ahub, Transport::Rx, AHUB_POWER)[..3],
            [0x0b, 0x13, 0]
        );
        let power = |b: &[u8]| parse(Ahub, b, AHUB_POWER, 0x0b);
        let mut frame = [
            0x0a, 0x13, 0x37, 0, 0, 0xfe, 0xf6, 0x98, 0xcd, 0xe3, 0x85, 0x2b, 1, 0x2b, 1, 2, 1, 0,
            0x48, 0, 1,
        ];
        assert_eq!(power(&frame), Some((72, false)));
        assert_eq!(power(&frame[..20]), None);
        (frame[17], frame[18]) = (1, 0x60);
        assert_eq!(power(&frame), Some((96, true)));
        for (at, value) in [(0, 0x0b), (1, 0x14), (3, 1), (18, 0), (18, 101), (20, 0)] {
            let mut bad = frame;
            bad[at] = value;
            assert_eq!(power(&bad), None);
        }
        let awake = |b: &[u8]| parse(Ahub, b, AHUB_AWAKE, 0x0b).map(|r| r.0 != 0);
        assert_eq!(awake(&[0x0a, 0x14, 3, 0, 1]), Some(true));
        assert_eq!(awake(&[0x0a, 0x14, 3, 0, 0, 1]), Some(false));
        assert_eq!(awake(&frame), None);
    }
}
