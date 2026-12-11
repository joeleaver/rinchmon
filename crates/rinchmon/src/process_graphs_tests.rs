//! The open process's graphs follow its points, and stay once it ends.

use std::io::ErrorKind;
use std::time::{Duration, SystemTime};

use rinchmon_probe::Unavailable;
use rinchmon_probe::process::{Point, Unread};

use super::*;

fn point(using: f32, threads: u32) -> Point {
    Point {
        using,
        ram: 1_024.0,
        swap: f32::NAN,
        read: 10.0,
        write: 20.0,
        threads,
    }
}

fn running(id: (u32, u64), points: &[Point]) -> Opened {
    Opened {
        asked: Some(id),
        running: true,
        points: points.to_vec(),
        samples_per_point: 3,
        newest_ago: Some(Duration::from_secs(1)),
        unread: Unread::default(),
    }
}

#[test]
fn a_running_process_shows_its_points() {
    let mut graphs = ProcessGraphs::new(4);
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    graphs.record(&running((10, 5), &[point(0.5, 2), point(1.5, 3)]), at);
    assert_eq!((graphs.process, graphs.ended), (Some((10, 5)), false));
    assert_eq!(graphs.samples_per_point, 3);
    assert_eq!(graphs.latest, Some(at - Duration::from_secs(1)));
    let using: Vec<f64> = graphs.using.series()[0].iter().collect();
    assert_eq!(using, [0.5, 1.5]);
    let threads: Vec<f64> = graphs.threads.series()[0].iter().collect();
    assert_eq!(threads, [2.0, 3.0]);
    assert!(
        graphs.memory.series()[1].iter().all(f64::is_nan),
        "swap not known is a gap"
    );
    assert_eq!(graphs.io.series()[1].latest(), Some(20.0));

    assert_eq!(graphs.unread, Unread::default());

    // Another user's process: its memory and I/O are unavailable, and say
    // why.
    let denied = Some(Unavailable::Unreadable(ErrorKind::PermissionDenied));
    let mut theirs = running((10, 5), &[point(0.5, 2)]);
    theirs.unread = Unread {
        memory: denied,
        io: denied,
    };
    graphs.record(&theirs, at);
    assert_eq!(graphs.unread, theirs.unread);

    // The next sample's points replace them.
    graphs.record(&running((10, 5), &[point(2.0, 4)]), at);
    assert_eq!(graphs.using.len(), 1);
}

#[test]
fn an_ended_process_keeps_its_graphs_until_another_is_asked_for() {
    let mut graphs = ProcessGraphs::new(4);
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    graphs.record(&running((10, 5), &[point(0.5, 2)]), at);
    let gone = Opened {
        asked: Some((10, 5)),
        ..Opened::default()
    };
    graphs.record(&gone, at + Duration::from_secs(1));
    assert_eq!((graphs.process, graphs.ended), (Some((10, 5)), true));
    assert_eq!(graphs.using.len(), 1, "kept as it was");
    assert_eq!(graphs.latest, Some(at - Duration::from_secs(1)));

    // Asked for one that is not running and was never shown: ended, and
    // nothing of the last one's is left.
    let other = Opened {
        asked: Some((11, 7)),
        ..Opened::default()
    };
    graphs.record(&other, at);
    assert_eq!((graphs.process, graphs.ended), (Some((11, 7)), true));
    assert!(graphs.using.is_empty() && graphs.latest.is_none());

    // Closed.
    graphs.record(&Opened::default(), at);
    assert_eq!((graphs.process, graphs.ended), (None, false));
}

#[test]
fn the_points_cover_the_history_kept() {
    assert_eq!(ProcessGraphs::for_samples(600).using.capacity(), 200);
    assert_eq!(ProcessGraphs::for_samples(120).using.capacity(), 120);
    assert_eq!(shape(3_600).samples_per_point, 18);
}
