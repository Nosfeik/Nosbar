//! `Msg::Latest`: the commands of a value that is being moved. Each `Msg::Run`
//! is a thread of its own, and two of them can pass each other: the old value
//! would be the last one. Here they go one by one, and a slow one (a
//! `brightnessctl`, a monitor) leaves only the newest waiting behind it.

use std::sync::Mutex;

/// What `Msg::Latest` has yet to run.
#[derive(Default)]
struct Queue {
    busy: bool,
    waiting: Vec<Vec<String>>,
}

impl Queue {
    /// True if somebody has to start running it.
    fn push(&mut self, args: Vec<String>) -> bool {
        let kind = |a: &[String]| a.split_last().map(|(_, k)| k.to_vec());
        match self.waiting.iter_mut().find(|w| kind(w) == kind(&args)) {
            Some(w) => *w = args,
            None => self.waiting.push(args),
        }
        !std::mem::replace(&mut self.busy, true)
    }
    fn next(&mut self) -> Option<Vec<String>> {
        self.busy = !self.waiting.is_empty();
        self.busy.then(|| self.waiting.remove(0))
    }
}

pub fn run(args: Vec<String>) {
    static QUEUE: Mutex<Queue> = Mutex::new(Queue { busy: false, waiting: Vec::new() });
    let queue = || QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if !queue().push(args) {
        return;
    }
    std::thread::spawn(move || loop {
        let Some(args) = queue().next() else { return };
        if let Err(e) = crate::ipc::dispatch(&args) {
            eprintln!("nosbar: {}: {e}", args.join(" "));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_of_each_kind_waits() {
        let mut q = Queue::default();
        let mut push = |s: &str| q.push(s.split(' ').map(str::to_owned).collect());
        assert!(push("brightness set-quiet 10"));
        for s in ["brightness set-quiet 20", "volume set 5", "brightness set-quiet 30", "volume mic-set 7", "volume set 6"] {
            assert!(!push(s), "somebody is at it");
        }
        let mut order = Vec::new();
        while let Some(a) = q.next() {
            order.push(a.join(" "));
        }
        assert_eq!(order, ["brightness set-quiet 30", "volume set 6", "volume mic-set 7"]);
        assert!(q.push(vec!["volume".into(), "set".into(), "1".into()]), "it had stopped");
    }
}
