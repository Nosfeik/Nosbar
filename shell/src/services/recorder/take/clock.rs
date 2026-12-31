//! The clock of a recording. The pointer, the marks and the camera are
//! stamped with the machine's monotonic clock; the video starts later, skips
//! the pauses and shows each thing a little after it happened (what the
//! compositor, PipeWire and the encoder take). `Clock` goes from one to the
//! other.

/// The machine's monotonic clock, µs: the same one as `GLib.get_monotonic_time`.
pub fn now() -> i64 {
    // SAFETY: clock_gettime fills a local timespec.
    unsafe {
        let mut t: libc::timespec = std::mem::zeroed();
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t);
        t.tv_sec * 1_000_000 + t.tv_nsec / 1000
    }
}

/// The pauses, in order: from, until (None: still paused).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pauses(Vec<(i64, Option<i64>)>);

impl Pauses {
    pub fn paused(&self) -> bool {
        matches!(self.0.last(), Some((_, None)))
    }

    /// Pause or go on, at `t`.
    pub fn set(&mut self, on: bool, t: i64) {
        match self.0.last_mut() {
            Some((from, end @ None)) if !on => *end = Some(t.max(*from)),
            Some((_, None)) => {}
            _ if on => self.0.push((t, None)),
            _ => {}
        }
    }

    /// `t` without the pauses before it. None: inside of one.
    pub fn squeeze(&self, t: i64) -> Option<i64> {
        let mut lost = 0;
        for (from, until) in &self.0 {
            if t < *from {
                break;
            }
            match until {
                Some(u) if t >= *u => lost += u - from,
                _ => return None,
            }
        }
        Some(t - lost)
    }

    /// The same, where one inside of a pause is at its start.
    pub fn squeeze_at(&self, t: i64) -> i64 {
        self.squeeze(t).unwrap_or_else(|| {
            let from = self.0.iter().filter(|(from, _)| *from <= t).map(|(from, _)| *from).next_back().unwrap_or(t);
            // Its first instant would belong to the video.
            self.squeeze(from - 1).map_or(from, |v| v + 1)
        })
    }
}

/// What happens when the recorder is told to end would be this much after its
/// last picture, µs: it takes the next one that comes, which is of a while ago.
/// Measured: 20 to 26 ms, whatever is recorded and however big.
pub const LAST_LAG: i64 = 24_000;

/// Without the calibration of `finish`: what it took in the test session.
pub const USUAL_LAG: i64 = 45_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Clock {
    pauses: Pauses,
    /// Added to a time without pauses gives the time on the video's file.
    offset: i64,
    /// Time of the first frame on the file.
    first: i64,
}

impl Clock {
    /// `seen`: something that happened at that moment and where the video
    /// shows it (µs on its file).
    pub fn calibrated(pauses: Pauses, seen: (i64, i64), first: i64) -> Self {
        let offset = seen.1 - pauses.squeeze_at(seen.0);
        Self { pauses, offset, first }
    }

    /// From when the recorder wrote the first frame, which is a bit late.
    pub fn guessed(pauses: Pauses, written: i64, first: i64) -> Self {
        let offset = first - written + USUAL_LAG;
        Self { pauses, offset, first }
    }

    /// ms since the first frame; None inside of a pause. Before the first
    /// frame it is negative.
    pub fn ms(&self, t: i64) -> Option<i64> {
        self.pauses.squeeze(t).map(|v| (v + self.offset - self.first).div_euclid(1000))
    }

    /// The instant of the video, in ms, at which it went on for the last time
    /// before `t`: the end of a pause, or its beginning.
    pub fn resumed(&self, t: i64) -> i64 {
        let from = self.pauses.0.iter().rev().find_map(|(_, until)| until.filter(|u| *u <= t));
        from.map_or(0, |u| self.after(u)).max(0)
    }

    /// `ms`, where something inside of a pause is at the end of it.
    pub fn after(&self, t: i64) -> i64 {
        (self.pauses.squeeze_at(t) + self.offset - self.first).div_euclid(1000).max(0)
    }

    /// Where the file has to end so that the last thing on it is at `t`, µs.
    pub fn file_time(&self, t: i64) -> i64 {
        self.pauses.squeeze_at(t) + self.offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 1_000_000;

    #[test]
    fn pauses_take_no_time() {
        let mut p = Pauses::default();
        p.set(false, S);
        assert_eq!(p, Pauses::default());
        p.set(true, 10 * S);
        assert!(p.paused());
        // Twice the same is once.
        p.set(true, 11 * S);
        assert_eq!(p.squeeze(9 * S), Some(9 * S));
        assert_eq!(p.squeeze(12 * S), None);
        p.set(false, 15 * S);
        p.set(false, 16 * S);
        assert!(!p.paused());
        assert_eq!(p.squeeze(15 * S), Some(10 * S));
        p.set(true, 20 * S);
        p.set(false, 21 * S);
        assert_eq!(p.squeeze(22 * S), Some(16 * S));
        assert_eq!(p.squeeze(12 * S), None);
        assert_eq!(p.squeeze_at(12 * S), 10 * S);
        assert_eq!(p.squeeze_at(20 * S + 5), 15 * S);
    }

    #[test]
    fn calibrates_on_something_seen() {
        // First frame at 0.017 on the file; something of second 100 is seen
        // at 5.060, after a pause of two seconds.
        let mut p = Pauses::default();
        p.set(true, 97 * S);
        p.set(false, 99 * S);
        let c = Clock::calibrated(p, (100 * S, 5_060_000), 17_000);
        assert_eq!(c.ms(100 * S), Some(5043));
        assert_eq!(c.ms(96 * S), Some(3043));
        assert_eq!(c.ms(98 * S), None);
        // The gap is not in the video.
        assert_eq!(c.ms(97 * S - 1000).map(|v| v + 1), c.ms(99 * S));
        assert_eq!(c.ms(90 * S), Some(-2957));
        assert_eq!(c.file_time(100 * S), 5_060_000);
        // Stopped while paused: it ends where the pause began.
        assert_eq!(c.file_time(98 * S), 4_060_000);
    }

    #[test]
    fn guesses_without_it() {
        let c = Clock::guessed(Pauses::default(), 50 * S, 17_000);
        assert_eq!(c.ms(50 * S), Some(USUAL_LAG / 1000));
    }
}
