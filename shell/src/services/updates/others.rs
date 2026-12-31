//! The other package managers. Each is only asked, as the user and with
//! nothing locked: `apt-get -s` on the lists the system keeps fresh on its
//! own, `dnf check-update` and `zypper list-updates`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::arch::{find, said, Said};
use super::{Answer, Core, Manager, Origin, Update};
use crate::services::util;

const WITHIN: Duration = Duration::from_secs(180);
const STATUS: &str = "/var/lib/dpkg/status";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Apt,
    Dnf,
    Zypper,
}

pub struct Other {
    kind: Kind,
    program: PathBuf,
}

impl Other {
    pub fn find() -> Option<Self> {
        Self::among(find, Path::new(STATUS).is_file())
    }

    /// `apt-get` is in other distributions too, to build packages: it counts
    /// where the system is made of them (`dpkg`).
    fn among(find: impl Fn(&str) -> Option<PathBuf>, dpkg: bool) -> Option<Self> {
        let apt = find("apt-get").filter(|_| dpkg).map(|p| (Kind::Apt, p));
        let dnf = || ["dnf5", "dnf"].iter().find_map(|p| find(p)).map(|p| (Kind::Dnf, p));
        let zypper = || find("zypper").map(|p| (Kind::Zypper, p));
        let (kind, program) = apt.or_else(dnf).or_else(zypper)?;
        Some(Self { kind, program })
    }

    fn ask(&self) -> Result<Vec<Update>, String> {
        let mut cmd = util::command(&self.program);
        cmd.env("LC_ALL", "C");
        match self.kind {
            Kind::Apt => {
                cmd.args(["-s", "-q", "-o", "Debug::NoLocking=1", "dist-upgrade"]);
                ended(said(&mut cmd, WITHIN)?, &[0]).map(|t| apt(&t))
            }
            Kind::Dnf => {
                cmd.args(["-q", "check-update"]);
                // 100: there are some.
                let text = ended(said(&mut cmd, WITHIN)?, &[0, 100])?;
                Ok(dnf(&text, &versions()))
            }
            Kind::Zypper => {
                cmd.args(["-q", "--no-refresh", "--non-interactive", "list-updates"]);
                ended(said(&mut cmd, WITHIN)?, &[0]).map(|t| zypper(&t))
            }
        }
    }
}

fn ended(s: Said, well: &[i32]) -> Result<String, String> {
    if s.code.is_some_and(|c| well.contains(&c)) { Ok(s.out) } else { Err(s.why()) }
}

fn one(name: &str, old: &str, new: &str) -> Update {
    Update { name: name.into(), old: old.into(), new: new.into(), from: Origin::Repo }
}

/// `Inst git [1:2.47.0-1] (1:2.47.1-1 Debian:13/stable [amd64])`. What was not
/// there before has no old one, and is not an update.
fn apt(text: &str) -> Vec<Update> {
    text.lines()
        .filter_map(|l| {
            let mut words = l.strip_prefix("Inst ")?.split_whitespace();
            let (name, old, new) = (words.next()?, words.next()?, words.next()?);
            let old = old.strip_prefix('[')?.strip_suffix(']')?;
            Some(one(name, old, new.strip_prefix('(')?))
        })
        .collect()
}

/// `git.x86_64    2.47.1-1.fc41    updates`, until what it calls obsolete.
/// It doesn't say what there is: `installed`, by name and architecture.
fn dnf(text: &str, installed: &HashMap<String, String>) -> Vec<Update> {
    text.lines()
        .take_while(|l| !l.to_lowercase().starts_with("obsoleting"))
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let (whole, new, _) = (words.next()?, words.next()?, words.next()?);
            let old = installed.get(whole)?;
            // Without its epoch, as rpm tells the other one.
            let new = new.split_once(':').map_or(new, |(_, v)| v);
            Some(one(whole.rsplit_once('.')?.0, old, new)).filter(|u| u.old != u.new)
        })
        .collect()
}

/// `v  | repo | git | 2.47.0-1.1 | 2.47.1-1.1 | x86_64`.
fn zypper(text: &str) -> Vec<Update> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('|').map(str::trim).collect();
            (f.len() >= 6 && f[0].starts_with('v')).then(|| one(f[2], f[3], f[4]))
        })
        .collect()
}

/// Each package of rpm, by `name.arch`.
fn versions() -> HashMap<String, String> {
    let Some(rpm) = find("rpm") else { return HashMap::new() };
    let mut cmd = util::command(rpm);
    cmd.args(["-qa", "--qf", "%{NAME}.%{ARCH} %{VERSION}-%{RELEASE}\\n"]).env("LC_ALL", "C");
    let text = said(&mut cmd, WITHIN).map(|s| s.out).unwrap_or_default();
    text.lines().filter_map(|l| l.split_once(' ')).map(|(n, v)| (n.to_owned(), v.trim().to_owned())).collect()
}

/// "name-version" of what dpkg has installed.
fn dpkg(status: &str) -> HashSet<String> {
    let field = |p: &str, name: &str| p.lines().find_map(|l| l.strip_prefix(name)).map(|v| v.trim().to_owned());
    status
        .split("\n\n")
        .filter(|p| field(p, "Status:").is_some_and(|s| s.ends_with(" installed")))
        .filter_map(|p| Some(format!("{}-{}", field(p, "Package:")?, field(p, "Version:")?)))
        .collect()
}

impl Manager for Other {
    fn look(&self) -> Vec<Answer> {
        vec![(Origin::Repo, self.ask())]
    }

    fn upgrade(&self) -> Vec<String> {
        let path = |p: Option<PathBuf>, name: &str| p.map_or_else(|| name.to_owned(), |p| p.to_string_lossy().into_owned());
        let (program, word) = match self.kind {
            Kind::Apt => (path(find("apt"), "apt"), "full-upgrade"),
            Kind::Dnf => (path(Some(self.program.clone()), ""), "upgrade"),
            Kind::Zypper => (path(Some(self.program.clone()), ""), "dup"),
        };
        vec![path(find("sudo"), "sudo"), program, word.into()]
    }

    fn installed(&self) -> Option<HashSet<String>> {
        let list = match self.kind {
            Kind::Apt => dpkg(&std::fs::read_to_string(STATUS).ok()?),
            _ => versions().into_iter().filter_map(|(n, v)| Some(format!("{}-{v}", n.rsplit_once('.')?.0))).collect(),
        };
        Some(list).filter(|l| !l.is_empty())
    }

    /// Theirs are always there, locked or not.
    fn lock(&self) -> Option<PathBuf> {
        None
    }

    /// dpkg writes its list again after each package; rpm's is a database that
    /// says nothing.
    fn settled(&self) -> Option<PathBuf> {
        (self.kind == Kind::Apt).then(|| STATUS.into())
    }

    fn core(&self, name: &str) -> Option<Core> {
        let name = name.split(':').next().unwrap_or(name);
        let is = |base: &str| name == base || name.strip_prefix(base).is_some_and(|r| r.starts_with('-'));
        Some(match name {
            "gnome-shell" | "mutter" | "hyprland" => Core::Shell,
            _ if ["linux-image", "linux-generic", "kernel", "kernel-core", "kernel-default"].iter().any(|k| is(k)) && !name.contains("headers") && !name.contains("tools") => Core::Kernel,
            "libgl1-mesa-dri" | "mesa-dri-drivers" | "Mesa" | "Mesa-dri" => Core::Graphics,
            _ if is("nvidia") || is("akmod-nvidia") => Core::Graphics,
            "libc6" | "glibc" | "systemd" => Core::Base,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(all: &[Update]) -> Vec<String> {
        all.iter().map(|u| format!("{} {} {}", u.name, u.old, u.new)).collect()
    }

    #[test]
    fn what_apt_says() {
        let text = "Reading package lists...\nCalculating upgrade...\nThe following packages will be upgraded:\n  git libc6\n\
            Inst libc6 [2.41-12] (2.41-13 Debian:13.2/stable [amd64]) [libc6:amd64 ]\n\
            Inst git [1:2.47.0-1] (1:2.47.3-0+deb13u1 Debian-Security:13/stable-security [amd64])\n\
            Inst linux-image-6.12.57 (6.12.57-1 Debian:13.2/stable [amd64])\nConf libc6 (2.41-13 Debian:13.2/stable [amd64])\n";
        assert_eq!(names(&apt(text)), ["libc6 2.41-12 2.41-13", "git 1:2.47.0-1 1:2.47.3-0+deb13u1"], "a new package replaces nothing");
        assert!(apt("0 upgraded, 0 newly installed").is_empty());
        let status = "Package: git\nStatus: install ok installed\nVersion: 1:2.47.0-1\n\nPackage: old\nStatus: deinstall ok config-files\nVersion: 1\n\nPackage: libc6\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.41-12\n";
        assert_eq!(dpkg(status), HashSet::from(["git-1:2.47.0-1".to_owned(), "libc6-2.41-12".to_owned()]));
    }

    #[test]
    fn what_dnf_says() {
        let have = [("git.x86_64", "2.47.0-1.fc41"), ("vim-common.x86_64", "9.1.1-1.fc41"), ("same.noarch", "1-1")];
        let have = have.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect();
        let text = "\ngit.x86_64      2.47.1-1.fc41      updates\nvim-common.x86_64   2:9.1.9-1.fc41   updates\nsame.noarch 1-1 fedora\nunknown.x86_64 3-1 updates\nObsoleting Packages\ngit.x86_64  9-9 updates\n";
        assert_eq!(names(&dnf(text, &have)), ["git 2.47.0-1.fc41 2.47.1-1.fc41", "vim-common 9.1.1-1.fc41 9.1.9-1.fc41"]);
        assert!(dnf("", &have).is_empty());
    }

    #[test]
    fn what_zypper_says() {
        let text = "S  | Repository | Name | Current Version | Available Version | Arch\n---+---+---+---+---+---\nv  | repo-oss   | git  | 2.47.0-1.1      | 2.47.1-1.1        | x86_64\nNo updates found.\n";
        assert_eq!(names(&zypper(text)), ["git 2.47.0-1.1 2.47.1-1.1"]);
    }

    #[test]
    fn the_one_the_system_is_made_with() {
        let with = |all: &'static [&'static str]| move |p: &str| all.contains(&p).then(|| PathBuf::from("/usr/bin").join(p));
        let kind = |f, dpkg| Other::among(f, dpkg).map(|o| o.kind);
        assert_eq!(kind(with(&["apt-get", "dnf"]), true), Some(Kind::Apt));
        assert_eq!(kind(with(&["apt-get", "dnf"]), false), Some(Kind::Dnf));
        assert_eq!(kind(with(&["zypper"]), false), Some(Kind::Zypper));
        assert_eq!(kind(with(&[]), true), None, "and with none the bar has no piece for it");
        for k in [Kind::Apt, Kind::Dnf, Kind::Zypper] {
            let o = Other { kind: k, program: "/usr/bin/x".into() };
            let words = o.upgrade();
            assert!(words.len() == 3 && !words.iter().any(|w| w.starts_with('-')), "it asks before it does anything: {words:?}");
            assert_eq!(o.lock(), None);
            assert_eq!(o.settled().is_some(), k == Kind::Apt);
        }
    }

    #[test]
    fn what_the_system_stands_on() {
        let o = Other { kind: Kind::Dnf, program: "/usr/bin/dnf".into() };
        let of = |n: &str| o.core(n);
        assert_eq!((of("linux-image-6.12.57-amd64"), of("kernel-core"), of("linux-headers-generic")), (Some(Core::Kernel), Some(Core::Kernel), None));
        assert_eq!((of("gnome-shell"), of("libc6:amd64"), of("nvidia-driver"), of("git")), (Some(Core::Shell), Some(Core::Base), Some(Core::Graphics), None));
    }
}
