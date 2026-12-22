use super::etw::{Counters, Direction, EVENT_BUFFER, Transfer, add_transfer, parse_transfer};
use super::*;

fn traffic(pid: u32, received: u64, sent: u64) -> ProcessTraffic {
    ProcessTraffic {
        pid,
        received,
        sent,
    }
}

fn section(processes: &[ProcessTraffic]) -> Vec<u8> {
    let mut buf = vec![0; SECTION_LEN];
    encode(&mut buf, 42, processes);
    buf
}

#[test]
fn snapshot_round_trips_through_the_section_layout() {
    let processes = [traffic(4321, 10_000_000_000, 7), traffic(8, 0, 1)];
    let decoded = decode(&section(&processes)).unwrap();
    assert_eq!(decoded.build, 42);
    assert_eq!(decoded.processes, processes);
    assert_eq!(decode(&section(&[])).unwrap().processes, []);
}

#[test]
fn foreign_newer_or_truncated_sections_are_rejected() {
    let mut foreign = section(&[traffic(1, 2, 3)]);
    foreign[0] ^= 0xff;
    assert_eq!(decode(&foreign), None);

    let mut newer = section(&[traffic(1, 2, 3)]);
    newer[4..8].copy_from_slice(&(PROTOCOL + 1).to_le_bytes());
    assert_eq!(decode(&newer), None);

    let mut overfull = section(&[]);
    overfull[12..16].copy_from_slice(&(MAX_PROCESSES as u32 + 1).to_le_bytes());
    assert_eq!(decode(&overfull), None);

    let full = section(&[traffic(1, 2, 3)]);
    assert_eq!(decode(&full[..HEADER_LEN + 10]), None);
    assert_eq!(decode(&full[..4]), None);
}

#[test]
fn only_the_busiest_processes_are_kept_when_there_are_too_many() {
    let processes: Vec<_> = (0..MAX_PROCESSES as u32 + 10)
        .map(|pid| traffic(pid, u64::from(pid), 0))
        .collect();
    let decoded = decode(&section(&processes)).unwrap();
    assert_eq!(decoded.processes.len(), MAX_PROCESSES);
    assert!(decoded.processes.iter().all(|p| p.pid >= 10));
}

#[test]
fn build_id_is_stable_for_this_version() {
    assert_eq!(build_id(), build_id());
    assert_ne!(build_id(), 0);
}

fn v4_payload(pid: u32, size: u32, daddr: [u8; 4], saddr: [u8; 4]) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(&pid.to_le_bytes());
    data.extend_from_slice(&size.to_le_bytes());
    data.extend_from_slice(&daddr);
    data.extend_from_slice(&saddr);
    data.extend_from_slice(&[0; 12]);
    data
}

fn v6_payload(pid: u32, size: u32, daddr: [u8; 16], saddr: [u8; 16]) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(&pid.to_le_bytes());
    data.extend_from_slice(&size.to_le_bytes());
    data.extend_from_slice(&daddr);
    data.extend_from_slice(&saddr);
    data
}

const REMOTE_V4: [u8; 4] = [93, 184, 216, 34];
const LOCAL_V4: [u8; 4] = [192, 168, 1, 20];
const REMOTE_V6: [u8; 16] = [0x26, 0x06, 0x28, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

#[test]
fn tcp_and_udp_data_events_are_attributed_to_their_process() {
    let v4 = v4_payload(1234, 1500, REMOTE_V4, LOCAL_V4);
    let v6 = v6_payload(77, 900, REMOTE_V6, REMOTE_V6);
    for (id, payload, pid, direction, bytes) in [
        (10, &v4, 1234, Direction::Sent, 1500),
        (11, &v4, 1234, Direction::Received, 1500),
        (42, &v4, 1234, Direction::Sent, 1500),
        (43, &v4, 1234, Direction::Received, 1500),
        (26, &v6, 77, Direction::Sent, 900),
        (27, &v6, 77, Direction::Received, 900),
        (58, &v6, 77, Direction::Sent, 900),
        (59, &v6, 77, Direction::Received, 900),
    ] {
        assert_eq!(
            parse_transfer(id, payload),
            Some(Transfer {
                pid,
                direction,
                bytes
            }),
            "event {id}"
        );
    }
}

#[test]
fn connection_events_loopback_empty_and_short_payloads_are_ignored() {
    let v4 = v4_payload(1, 100, REMOTE_V4, LOCAL_V4);
    for id in [12, 13, 14, 15, 16, 18, 28] {
        assert_eq!(parse_transfer(id, &v4), None, "event {id}");
    }
    assert_eq!(
        parse_transfer(10, &v4_payload(1, 100, [127, 0, 0, 1], LOCAL_V4)),
        None
    );
    assert_eq!(
        parse_transfer(11, &v4_payload(1, 100, LOCAL_V4, [127, 0, 0, 1])),
        None
    );
    let mut loopback_v6 = [0u8; 16];
    loopback_v6[15] = 1;
    assert_eq!(
        parse_transfer(26, &v6_payload(1, 100, loopback_v6, REMOTE_V6)),
        None
    );
    let mut mapped_v6 = [0u8; 16];
    mapped_v6[10..16].copy_from_slice(&[0xff, 0xff, 127, 0, 0, 1]);
    assert_eq!(
        parse_transfer(27, &v6_payload(1, 100, REMOTE_V6, mapped_v6)),
        None
    );
    assert_eq!(
        parse_transfer(10, &v4_payload(1, 0, REMOTE_V4, LOCAL_V4)),
        None
    );
    assert_eq!(parse_transfer(10, &v4[..10]), None);
    assert_eq!(
        parse_transfer(26, &v4),
        None,
        "an IPv4-sized payload is too short for IPv6"
    );
}

#[test]
fn transfers_accumulate_per_process_and_direction() {
    let mut counters = std::collections::HashMap::new();
    for (pid, direction, bytes) in [
        (1, Direction::Received, 100),
        (1, Direction::Received, 50),
        (1, Direction::Sent, 7),
        (2, Direction::Sent, 3),
    ] {
        add_transfer(
            &mut counters,
            Transfer {
                pid,
                direction,
                bytes,
            },
        );
    }
    assert_eq!(counters[&1], (150, 7));
    assert_eq!(counters[&2], (0, 3));
    counters.insert(3, (u64::MAX - 1, 0));
    add_transfer(
        &mut counters,
        Transfer {
            pid: 3,
            direction: Direction::Received,
            bytes: 10,
        },
    );
    assert_eq!(counters[&3].0, u64::MAX);
}

#[test]
fn buffered_events_are_published_without_loss_or_double_count() {
    let counters = Counters::default();
    // Past the ring capacity, so the overflow path (direct lock) runs too.
    let events = EVENT_BUFFER as u64 + 10;
    for _ in 0..events {
        counters.record(Transfer {
            pid: 7,
            direction: Direction::Received,
            bytes: 3,
        });
        counters.record(Transfer {
            pid: 7,
            direction: Direction::Sent,
            bytes: 2,
        });
    }
    let published = counters.snapshot();
    assert_eq!(
        published,
        [ProcessTraffic {
            pid: 7,
            received: 3 * events,
            sent: 2 * events,
        }]
    );
    // A second publish sees the same totals: draining is not double counting.
    assert_eq!(counters.snapshot(), published);
}
