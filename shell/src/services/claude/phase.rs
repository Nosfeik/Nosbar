//! What a session is doing, from the file Claude Code keeps of it and
//! nothing else: no text of a conversation gets here.
//!
//! `sessions/<pid>.json` (2.1.358; seen with a throwaway session of each):
//! - `status: "busy"`: a turn runs, or it ended and its agents still work.
//! - `"waiting"` with `waitingFor`: "permission prompt", "input needed" (a
//!   question), or "dialog open", a menu the user opened there (`/model`).
//! - `"shell"`: the turn ended and a command it left still runs. It may wake
//!   Claude up or be a server that never ends: nobody can tell.
//! - `"idle"`: the turn ended. Also for some ms between an agent that ends and
//!   the turn that reads its answer, so a change counts once it has settled.

use serde::Deserialize;

/// How long a change has to last to be one.
pub const SETTLE: i64 = 1200;

/// One session file. All of it can be missing: it is not a public format.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct File {
    pub pid: i32,
    pub session_id: String,
    pub cwd: String,
    pub name: String,
    /// Its start in clock ticks, as in `/proc/<pid>/stat`.
    pub proc_start: String,
    pub started_at: i64,
    pub status: String,
    pub waiting_for: String,
    pub status_updated_at: i64,
    /// The last time somebody sent something. 0: never.
    pub prompted_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Blocked until somebody says yes or no.
    Permission,
    /// Blocked on a question, or on something else only a person answers.
    Question,
    /// It ended its turn and nobody has been at its terminal since.
    Done,
    Working,
    /// It ended its turn; a command it left goes on.
    Background,
    /// Nothing asked yet, or already seen.
    Idle,
}

impl Phase {
    pub fn word(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Question => "question",
            Self::Done => "done",
            Self::Working => "working",
            Self::Background => "background",
            Self::Idle => "idle",
        }
    }
    /// It is the user's turn.
    pub fn waits(self) -> bool {
        matches!(self, Self::Permission | Self::Question | Self::Done)
    }
    fn asks(self) -> bool {
        matches!(self, Self::Permission | Self::Question)
    }
}

impl File {
    /// What it says now. None: nothing about Claude, a menu is open.
    fn says(&self) -> Option<Phase> {
        Some(match self.status.as_str() {
            "idle" | "" => Phase::Idle,
            "shell" => Phase::Background,
            "waiting" => match self.waiting_for.as_str() {
                "dialog open" => return None,
                "permission prompt" => Phase::Permission,
                _ => Phase::Question,
            },
            // One we don't know is no reason to call anybody.
            _ => Phase::Working,
        })
    }
}

/// A session as it is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub phase: Phase,
    /// Since when, Unix ms.
    pub since: i64,
    /// What it says now, if it is something else, and since when we know.
    next: Option<(Phase, i64)>,
}

impl Track {
    /// The first time it is seen: the bar may have started after it.
    /// `visited`: the last time its terminal read something, None without one.
    pub fn new(f: &File, visited: Option<i64>) -> Self {
        let mut phase = f.says().unwrap_or(Phase::Idle);
        let ended = f.prompted_at > 0 && f.status_updated_at >= f.prompted_at;
        if phase == Phase::Idle && f.status == "idle" && ended && visited.is_some_and(|v| v <= f.status_updated_at) {
            phase = Phase::Done;
        }
        Self { phase, since: f.status_updated_at.max(f.started_at), next: None }
    }

    /// What the file says at `now`. The answer: when to look again though
    /// nothing changes.
    pub fn follow(&mut self, f: &File, visited: Option<i64>, now: i64) -> Option<i64> {
        if self.phase == Phase::Done && visited.is_none_or(|v| v > self.since) {
            self.phase = Phase::Idle;
        }
        // Done is a kind of idle: the file doesn't know who has seen it.
        let shown = if self.phase == Phase::Done { Phase::Idle } else { self.phase };
        let Some(says) = f.says().filter(|p| *p != shown) else {
            self.next = None;
            return None;
        };
        let from = match self.next {
            Some((p, from)) if p == says => from,
            _ => now,
        };
        self.next = Some((says, from));
        // A clock set back doesn't keep it waiting.
        if (0..SETTLE).contains(&(now - from)) {
            return Some(from + SETTLE);
        }
        // Out of a question without going on, somebody was there to say so.
        let ended = says == Phase::Idle && !self.phase.asks() && visited.is_some();
        *self = Self { phase: if ended { Phase::Done } else { says }, since: f.status_updated_at, next: None };
        if ended {
            // It may have been seen while it settled.
            return self.follow(f, visited, now);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_800_000_000_000;

    /// The files of throwaway sessions, with other names and folders.
    fn file(status: &str, why: Option<&str>, at: i64, prompted: Option<i64>) -> File {
        let mut v = serde_json::json!({"pid": 4242, "sessionId": "00000000-0000-4000-8000-000000000001", "cwd": "/home/ana/web",
            "startedAt": T - 60_000, "procStart": "2855426", "version": "2.1.358", "peerProtocol": 1, "kind": "interactive",
            "entrypoint": "cli", "name": "Login page", "nameSource": "auto", "nameSince": T, "status": status,
            "updatedAt": at, "statusUpdatedAt": at});
        if let Some(w) = why {
            v["waitingFor"] = w.into();
        }
        if let Some(p) = prompted {
            v["promptedAt"] = p.into();
        }
        serde_json::from_value(v).unwrap()
    }

    /// What it shows after each (ms from `T`, file), looking also when it asks
    /// to. `reads`: when the terminal read something.
    fn play(first: File, steps: &[(i64, File)], reads: &[i64]) -> Vec<Phase> {
        let visited = |now: i64| reads.iter().map(|r| T + r).filter(|r| *r <= now).max().or(Some(0));
        let mut t = Track::new(&first, visited(first.status_updated_at));
        let mut out = vec![t.phase];
        for (i, (at, f)) in steps.iter().enumerate() {
            let until = steps.get(i + 1).map_or(i64::MAX, |(at, _)| T + at);
            let mut now = T + at;
            while let Some(next) = t.follow(f, visited(now), now) {
                if next >= until {
                    break;
                }
                now = next;
            }
            // And the last read before the next change.
            if let Some(r) = reads.iter().map(|r| T + r).rfind(|r| *r > now && *r < until) {
                t.follow(f, visited(r), r);
            }
            if out.last() != Some(&t.phase) {
                out.push(t.phase);
            }
        }
        out
    }

    #[test]
    fn a_turn_ends_and_waits_until_somebody_goes_there() {
        use Phase::*;
        let new = file("idle", None, T - 50_000, None);
        assert_eq!(Track::new(&new, Some(0)).phase, Idle, "nothing asked yet");
        let turn = |p| [(0, file("busy", None, T, Some(p))), (20_000, file("idle", None, T + 20_000, Some(p)))];
        assert_eq!(play(new.clone(), &turn(T), &[]), [Idle, Working, Done]);
        // Typing the prompt is before; the focus that leaves is after.
        assert_eq!(play(new.clone(), &turn(T), &[-10]), [Idle, Working, Done]);
        assert_eq!(play(new.clone(), &turn(T), &[-10, 45_000]), [Idle, Working, Idle]);
        // Without a terminal nobody can say.
        let mut t = Track::new(&new, None);
        for (at, f) in turn(T) {
            t.follow(&f, None, T + at);
            t.follow(&f, None, T + at + SETTLE);
        }
        assert_eq!(t.phase, Idle);
    }

    /// 7 ms of "idle" between an agent that ends and the turn that follows.
    #[test]
    fn the_gap_between_an_agent_and_its_turn_calls_nobody() {
        let busy = |at| file("busy", None, T + at, Some(T));
        let steps = [(12_000, file("idle", None, T + 12_000, Some(T))), (12_007, busy(12_007)), (24_000, busy(24_000))];
        assert_eq!(play(busy(0), &steps, &[]), [Phase::Working]);
        // `since` is of what it shows, not of each write.
        let mut t = Track::new(&busy(0), Some(0));
        assert_eq!(t.follow(&steps[0].1, Some(0), T + 12_000), Some(T + 12_000 + SETTLE));
        assert_eq!(t.follow(&busy(12_007), Some(0), T + 12_010), None);
        assert_eq!((t.phase, t.since), (Phase::Working, T));
    }

    #[test]
    fn what_blocks_it_is_told_and_no_look_clears_it() {
        use Phase::*;
        let busy = file("busy", None, T, Some(T));
        let ask = |why| file("waiting", Some(why), T + 5_000, Some(T));
        let rest = file("idle", None, T + 90_000, Some(T));
        assert_eq!(play(busy.clone(), &[(5_000, ask("permission prompt"))], &[60_000]), [Working, Permission]);
        assert_eq!(play(busy.clone(), &[(5_000, ask("input needed"))], &[]), [Working, Question]);
        assert_eq!(play(busy.clone(), &[(5_000, ask("something new"))], &[]), [Working, Question]);
        // Said yes: it goes on. Escape: it stops, and who did it was there.
        assert_eq!(play(busy.clone(), &[(5_000, ask("permission prompt")), (9_000, file("busy", None, T + 9_000, Some(T)))], &[]), [Working, Permission, Working]);
        assert_eq!(play(busy, &[(5_000, ask("permission prompt")), (90_000, rest)], &[]), [Working, Permission, Idle]);
    }

    /// `/model`, `/config`: the user opened them.
    #[test]
    fn a_menu_the_user_opened_is_not_a_question() {
        use Phase::*;
        let menu = file("waiting", Some("dialog open"), T + 5_000, Some(T));
        assert_eq!(Track::new(&menu, Some(0)).phase, Idle);
        let rest = file("idle", None, T, Some(T - 9_000));
        assert_eq!(play(rest, &[(5_000, menu.clone())], &[1_000]), [Done, Idle]);
        assert_eq!(play(file("busy", None, T, Some(T)), &[(5_000, menu)], &[]), [Working]);
    }

    /// `/rename` is busy for less than a ms.
    #[test]
    fn a_command_of_the_terminal_is_not_a_turn() {
        let mut t = Track::new(&file("idle", None, T, Some(T - 9_000)), Some(T + 1_000));
        assert_eq!(t.phase, Phase::Idle);
        assert!(t.follow(&file("busy", None, T + 30_000, Some(T - 9_000)), Some(T + 1_000), T + 30_000).is_some());
        assert_eq!(t.follow(&file("idle", None, T + 30_001, Some(T - 9_000)), Some(T + 1_000), T + 30_004), None);
        assert_eq!(t.phase, Phase::Idle);
    }

    #[test]
    fn a_command_left_running_and_words_we_do_not_know_call_nobody() {
        use Phase::*;
        let busy = file("busy", None, T, Some(T));
        assert_eq!(play(busy.clone(), &[(100, file("shell", None, T + 100, Some(T)))], &[]), [Working, Background]);
        assert_eq!(play(busy, &[(100, file("thinking", None, T + 100, Some(T)))], &[]), [Working]);
        assert_eq!(Track::new(&File { pid: 1, ..File::default() }, Some(0)).phase, Idle, "a file without it");
        assert!(![Working, Background, Idle].iter().any(|p| p.waits()) && [Permission, Question, Done].iter().all(|p| p.waits()));
    }

    /// The bar starts after the session.
    #[test]
    fn a_bar_that_starts_later_knows_what_was_seen() {
        let ended = file("idle", None, T, Some(T - 9_000));
        assert_eq!(Track::new(&ended, Some(T - 9_000)).phase, Phase::Done);
        assert_eq!(Track::new(&ended, Some(T + 40_000)).phase, Phase::Idle);
        assert_eq!(Track::new(&ended, None).phase, Phase::Idle);
        assert_eq!(Track::new(&file("busy", None, T, Some(T)), Some(0)).since, T);
    }

    /// The clock goes back (NTP) while it settles.
    #[test]
    fn a_clock_set_back_does_not_leave_it_waiting() {
        let mut t = Track::new(&file("busy", None, T, Some(T)), Some(0));
        let idle = file("idle", None, T + 5_000, Some(T));
        assert!(t.follow(&idle, Some(0), T + 5_000).is_some());
        assert_eq!(t.follow(&idle, Some(0), T - 3_600_000), None);
        assert_eq!(t.phase, Phase::Done);
    }
}
