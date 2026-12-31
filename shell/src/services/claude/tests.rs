use super::*;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::process::{Child, Stdio};

/// A `~/.claude` of its own, with processes that are not Claude.
struct Lab {
    base: PathBuf,
    children: Vec<Child>,
}
impl Lab {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!("nosbar-claude-{name}-{}", std::process::id())).join(".claude");
        std::fs::create_dir_all(base.join("sessions")).unwrap();
        Self { base, children: Vec::new() }
    }
    fn process(&mut self, stdin: Stdio) -> i32 {
        let child = super::super::util::command("cat").stdin(stdin).stdout(Stdio::null()).spawn().unwrap();
        self.children.push(child);
        self.children.last().unwrap().id() as i32
    }
    fn say(&self, pid: i32, id: &str, status: &str, why: Option<&str>, at: i64, prompted: i64) {
        let v = json!({"pid": pid, "sessionId": id, "cwd": "/home/ana/web", "startedAt": at - 60_000, "procStart": began(pid).unwrap(),
            "name": format!("Session {id}"), "status": status, "waitingFor": why.unwrap_or_default(), "statusUpdatedAt": at, "promptedAt": prompted});
        std::fs::write(self.base.join(format!("sessions/{pid}.json")), v.to_string()).unwrap();
    }
    fn agents(&self, id: &str) -> PathBuf {
        let dir = self.base.join("projects/-home-ana-web").join(id).join("subagents");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn phases(all: &Sessions) -> Vec<(String, String, u64)> {
        let t = all.topic(Path::new("/home/ana"));
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        t["sessions"].as_array().into_iter().flatten().map(|s| (text(&s["id"]), text(&s["phase"]), s["agents"].as_u64().unwrap())).collect()
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        for c in &mut self.children {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_dir_all(self.base.parent().unwrap());
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn row(id: &str, phase: &str, agents: u64) -> (String, String, u64) {
    (id.into(), phase.into(), agents)
}

#[test]
fn the_ones_that_wait_go_first_and_the_dead_are_not_there() {
    let mut lab = Lab::new("order");
    let t = now();
    let pids: Vec<i32> = (0..5).map(|_| lab.process(Stdio::piped())).collect();
    lab.say(pids[0], "a", "idle", None, t - 9_000, 0);
    lab.say(pids[1], "b", "busy", None, t - 50_000, t - 50_000);
    lab.say(pids[2], "c", "waiting", Some("input needed"), t - 1_000, t - 50_000);
    lab.say(pids[3], "d", "waiting", Some("permission prompt"), t - 30_000, t - 50_000);
    lab.say(pids[4], "e", "busy", None, t, t);
    let mut all = Sessions::default();
    let look = all.read(&lab.base, t);
    assert_eq!(Lab::phases(&all), [row("d", "permission", 0), row("c", "question", 0), row("b", "working", 0), row("e", "working", 0), row("a", "idle", 0)]);
    let topic = all.topic(Path::new("/home/ana"));
    assert_eq!((&topic["waiting"], &topic["sessions"][0]["folder"], &topic["sessions"][0]["since"]), (&json!(2), &json!("~/web"), &json!(t - 30_000)));
    assert!(look.pids.len() == 5 && look.again.is_none());
    // Killed: the file stays, and its process waits to be asked.
    lab.children[3].kill().unwrap();
    while began(pids[3]).is_some() {
        std::thread::yield_now();
    }
    // Another process with the number of one that ended.
    let mut other: Value = serde_json::from_slice(&std::fs::read(lab.base.join(format!("sessions/{}.json", pids[4]))).unwrap()).unwrap();
    other["procStart"] = "1".into();
    std::fs::write(lab.base.join(format!("sessions/{}.json", pids[4])), other.to_string()).unwrap();
    // One half written says what it said.
    std::fs::write(lab.base.join(format!("sessions/{}.json", pids[2])), "{\"pid\": 1").unwrap();
    std::fs::write(lab.base.join(format!("sessions/{}.0a.key", pids[1])), "not ours").unwrap();
    let look = all.read(&lab.base, t);
    assert_eq!(Lab::phases(&all), [row("c", "question", 0), row("b", "working", 0), row("a", "idle", 0)]);
    assert!(!look.pids.contains(&pids[3]), "or it would wake up without end");
    for f in std::fs::read_dir(lab.base.join("sessions")).unwrap().flatten() {
        std::fs::remove_file(f.path()).unwrap();
    }
    all.read(&lab.base, t);
    assert!(all.topic(Path::new("/")).is_null());
}

#[test]
fn it_counts_the_agents_that_still_work() {
    let mut lab = Lab::new("agents");
    let t = now();
    let pid = lab.process(Stdio::piped());
    lab.say(pid, "s", "busy", None, t, t);
    let mut all = Sessions::default();
    let projects = lab.base.join("projects");
    std::fs::create_dir_all(projects.join("-home-ana-web")).unwrap();
    // Until the folder is there, the one where it will be.
    assert!(all.read(&lab.base, t).paths.contains_key(&projects.join("-home-ana-web")));
    let dir = lab.agents("s");
    let meta = |n: u32, v: Value| std::fs::write(dir.join(format!("agent-{n}.meta.json")), v.to_string()).unwrap();
    for n in 0..4 {
        meta(n, json!({"agentType": "general-purpose", "spawnDepth": 1}));
        std::fs::write(dir.join(format!("agent-{n}.jsonl")), "{\"type\":\"user\"}\n{\"type\":\"api-request\"}\n").unwrap();
    }
    let look = all.read(&lab.base, t);
    assert_eq!((look.paths.get(&dir), Lab::phases(&all)), (Some(&watch::NEW), vec![row("s", "working", 4)]));
    // One ends, one is stopped, one is from another run, one asks for more.
    meta(0, json!({"agentType": "general-purpose", "spawnDepth": 1, "finished": true}));
    std::fs::write(dir.join("agent-1.jsonl"), "{\"type\":\"api-request\"}\n{\"type\":\"user\",\"interruptedBySystem\":true,\"message\":{}}\n").unwrap();
    let old = std::fs::File::options().write(true).open(dir.join("agent-2.meta.json")).unwrap();
    old.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
    std::fs::write(dir.join("agent-3.jsonl"), format!("{{\"type\":\"user\",\"message\":\"{}\"}}\n", "interruptedBySystem ".repeat(900))).unwrap();
    let look = all.read(&lab.base, t);
    assert_eq!(Lab::phases(&all), [row("s", "working", 1)]);
    // One that is stopped only says so in its own file, which nobody watches:
    // looked at again while there are any.
    assert_eq!(look.again, Some(t + AGENTS));
    // It moved to another folder: its files stay where they were.
    std::fs::write(projects.join("-home-ana-web/s.jsonl"), "").unwrap();
    let f = File { session_id: "s".into(), cwd: "/srv/other".into(), ..File::default() };
    assert_eq!(subagents(&lab.base, &f), Some(dir));
    // Its turn ended: none, whatever is written.
    lab.say(pid, "s", "idle", None, t, t);
    all.read(&lab.base, t);
    let look = all.read(&lab.base, t + phase::SETTLE);
    assert_eq!((look.again, Lab::phases(&all)), (None, vec![row("s", "idle", 0)]));
}

/// The whole way: a session ends, and somebody goes to its terminal.
#[test]
fn going_to_its_terminal_is_what_clears_one_that_ended() {
    let mut lab = Lab::new("tty");
    let (mut master, mut slave) = (0, 0);
    // SAFETY: two places for the fds, and nothing else asked.
    assert_eq!(unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) }, 0);
    // SAFETY: both are new and ours.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    let pid = lab.process(slave.into());
    let tty = terminal(pid).unwrap();
    let t = now();
    lab.say(pid, "s", "busy", None, t, t);
    let (mut all, mut watch, bell) = (Sessions::default(), Watch::new().unwrap(), Bell::new().unwrap());
    let look = all.read(&lab.base, t);
    assert!(!look.paths.contains_key(&tty), "nobody looks at who types while it works");
    watch.only(&look.paths, &look.pids);
    // Later than any read there was, to the second.
    let end = t + 10_000;
    lab.say(pid, "s", "idle", None, end, t);
    assert_eq!(watch.wait(&bell, 5_000), [lab.base.join("sessions")]);
    let look = all.read(&lab.base, end);
    assert_eq!((look.again, Lab::phases(&all)), (Some(end + phase::SETTLE), vec![row("s", "working", 0)]));
    let look = all.read(&lab.base, end + phase::SETTLE);
    assert_eq!((look.again, Lab::phases(&all)), (None, vec![row("s", "done", 0)]));
    assert!(watch.only(&look.paths, &look.pids) && watch.wait(&bell, 50).is_empty());
    // What the terminal sends when its focus comes.
    // SAFETY: three bytes, as we say.
    unsafe { libc::write(master.as_raw_fd(), c"\x1b[I".as_ptr().cast(), 3) };
    // `cat` waits for the whole line.
    // SAFETY: the same.
    unsafe { libc::write(master.as_raw_fd(), c"\n".as_ptr().cast(), 1) };
    assert_eq!(watch.wait(&bell, 5_000), [tty.clone()]);
    all.visited(&tty, end + 2_000);
    let look = all.read(&lab.base, end + 2_000);
    assert_eq!(Lab::phases(&all), [row("s", "idle", 0)]);
    assert!(!look.paths.contains_key(&tty), "and it is not looked at any more");
}

#[test]
fn without_claude_there_is_nothing_and_it_waits_for_it() {
    let lab = Lab::new("none");
    let home = lab.base.parent().unwrap();
    std::fs::remove_dir_all(&lab.base).unwrap();
    let mut all = Sessions::default();
    let look = all.read(&lab.base, 0);
    assert_eq!(look.paths, HashMap::from([(home.to_owned(), watch::NEW)]));
    assert!(all.topic(home).is_null() && look.pids.is_empty() && look.again.is_none());
}

/// Counts of the sessions of who runs it, without names or folders:
/// `scripts/dev/cargo-prueba test --profile prueba --lib claude_here -- --ignored --nocapture`
#[test]
#[ignore = "reads ~/.claude"]
fn claude_here() {
    let mut all = Sessions::default();
    let at = std::time::Instant::now();
    let look = all.read(&base(), now());
    println!("read in {:?}, {} folders and terminals to watch", at.elapsed(), look.paths.len());
    for s in all.0.values() {
        println!("{} {} for {} s, {} agents, tty {}", s.file.pid, s.track.phase.word(), (now() - s.track.since) / 1000, s.agents, s.tty.is_some());
    }
}
