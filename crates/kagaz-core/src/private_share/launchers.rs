//! Which app a sound comes from: the system's launchers, and the program
//! behind a stream of PipeWire's. Only what can be told for certain is
//! told; the rest has no app, and stays on the computer (`sound.rs`).

use super::App;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// What runs an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Program {
    Snap(String),
    Flatpak(String),
    File(PathBuf),
}

/// An app as the system lists it (a .desktop file).
#[derive(Debug, Clone)]
pub struct Launcher {
    pub id: String,
    pub name: String,
    pub icon: String,
    /// In the list of apps, not one of the system's own parts.
    pub shown: bool,
    pub runs: Option<Program>,
}

/// The program behind a sound.
#[derive(Debug, Clone, Default)]
pub struct Who {
    pub runs: Option<Program>,
    /// The launcher it was started by, as the system groups programs.
    pub started_as: Option<String>,
    /// What it calls itself.
    pub words: Vec<String>,
}

/// Folders many programs share: being in one says nothing.
fn shared_folder(d: &Path) -> bool {
    const SHARED: [&str; 14] = [
        "/", "/bin", "/sbin", "/usr/bin", "/usr/sbin", "/usr/games", "/usr/local/bin", "/usr/lib", "/usr/libexec", "/usr/share", "/usr/local",
        "/usr/local/lib", "/opt", "/tmp",
    ];
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    SHARED.iter().any(|s| d == Path::new(s))
        || d == home
        || d == home.join(".local/bin")
        || d == home.join("bin")
        || d.file_name().is_some_and(|n| n.to_string_lossy().ends_with("-linux-gnu"))
}

/// Whether two programs are the same app's: the same file, or files in one
/// folder of that app's own (a browser's launcher and its engine).
fn same_files(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.parent(), b.parent()) {
        (Some(a), Some(b)) => !shared_folder(a) && !shared_folder(b) && (a.starts_with(b) || b.starts_with(a)),
        _ => false,
    }
}

impl Program {
    pub fn is(&self, other: &Program) -> bool {
        match (self, other) {
            (Program::File(a), Program::File(b)) => same_files(a, b),
            (a, b) => a == b,
        }
    }

    /// From a launcher's command line.
    fn of_command(exec: &str) -> Option<Program> {
        let words = words(exec);
        let mut words = words.iter().map(String::as_str).peekable();
        if words.peek().is_some_and(|w| *w == "env" || w.ends_with("/env")) {
            words.next();
        }
        while words.peek().is_some_and(|w| w.contains('=') && !w.starts_with('/')) {
            words.next();
        }
        let program = words.next()?;
        let file = program.rsplit('/').next().unwrap_or(program);
        if file == "flatpak" {
            // flatpak run [--options] ID [...]
            return words.skip_while(|w| *w != "run").skip(1).find(|w| !w.starts_with('-')).map(|id| Program::Flatpak(id.into()));
        }
        if let Some(name) = program.strip_prefix("/snap/bin/") {
            // /snap/bin/SNAP or /snap/bin/SNAP.COMMAND
            return Some(Program::Snap(name.split('.').next().unwrap_or(name).into()));
        }
        // An interpreter runs many apps: it names none.
        const RUNNERS: [&str; 10] = ["sh", "bash", "dash", "perl", "node", "java", "gjs", "ruby", "wine", "electron"];
        if RUNNERS.contains(&file) || file.starts_with("python") {
            return None;
        }
        let path = if program.starts_with('/') {
            PathBuf::from(program)
        } else {
            std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(program)).find(|p| p.is_file())?
        };
        Some(Program::File(std::fs::canonicalize(&path).unwrap_or(path)))
    }
}

/// A command line's words, with its quotes and escapes undone.
fn words(line: &str) -> Vec<String> {
    let (mut out, mut word, mut some, mut quoted) = (Vec::new(), String::new(), false, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => (quoted, some) = (!quoted, true),
            '\\' => {
                word.extend(chars.next());
                some = true;
            }
            c if c.is_whitespace() && !quoted => {
                if some {
                    out.push(std::mem::take(&mut word));
                }
                some = false;
            }
            c => {
                word.push(c);
                some = true;
            }
        }
    }
    if some {
        out.push(word);
    }
    out
}

fn read(id: String, text: &str) -> Option<Launcher> {
    let mut l = Launcher { id, name: String::new(), icon: String::new(), shown: true, runs: None };
    let mut app = true;
    let (mut snap, mut flatpak, mut exec) = (None, None, None);
    let main = text.lines().map(str::trim).skip_while(|x| *x != "[Desktop Entry]").skip(1).take_while(|x| !x.starts_with('['));
    for (key, value) in main.filter_map(|x| x.split_once('=')) {
        let value = value.trim();
        match key.trim() {
            "Type" => app = value == "Application",
            "Name" => l.name = value.into(),
            "Icon" => l.icon = value.into(),
            "NoDisplay" | "Hidden" if value == "true" => l.shown = false,
            "X-SnapInstanceName" => snap = Some(Program::Snap(value.into())),
            "X-Flatpak" => flatpak = Some(Program::Flatpak(value.into())),
            "Exec" => exec = Program::of_command(value),
            _ => {}
        }
    }
    l.runs = snap.or(flatpak).or(exec);
    (app && !l.name.is_empty()).then_some(l)
}

fn folders() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let own = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local/share"));
    let all = std::env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut out = vec![own, home.join(".local/share/flatpak/exports/share")];
    out.extend(std::env::split_paths(&all));
    out.extend(["/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"].map(PathBuf::from));
    out.into_iter().map(|d| d.join("applications")).collect()
}

/// Every app the system lists. The person's own files come first, as the
/// desktop reads them.
pub fn all() -> Vec<Launcher> {
    fn walk(d: &Path, prefix: &str, depth: u8, seen: &mut HashSet<String>, out: &mut Vec<Launcher>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if p.is_dir() {
                if depth < 3 {
                    walk(&p, &format!("{prefix}{name}-"), depth + 1, seen, out);
                }
            } else if name.ends_with(".desktop") {
                let id = format!("{prefix}{name}");
                if seen.insert(id.clone()) {
                    out.extend(std::fs::read_to_string(&p).ok().and_then(|t| read(id, &t)));
                }
            }
        }
    }
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for d in folders() {
        walk(&d, "", 0, &mut seen, &mut out);
    }
    out
}

impl Launcher {
    pub fn app(&self) -> App {
        App { id: self.id.clone(), name: self.name.clone(), names: vec![self.id.clone()], icon: self.icon.clone(), windows: 0 }
    }
}

// ---------- a running program ----------

fn exe(pid: u32) -> Option<PathBuf> {
    let p = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    // Replaced by an update since it started.
    Some(match p.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(s) => PathBuf::from(s),
        None => p,
    })
}

fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name in brackets can hold anything; what follows cannot.
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

fn group(pid: u32) -> Option<String> {
    let t = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    t.lines().find_map(|l| l.strip_prefix("0::")).map(String::from)
}

/// `app-gnome-org.example.App-1234.scope` and its like: the launcher, and
/// the program first started.
fn scope(group: &str) -> Option<(String, Option<u32>)> {
    let unit = group.rsplit('/').find(|u| u.starts_with("app-") && !u.ends_with(".slice"))?;
    let unit = unescape(unit);
    let (body, first) = if let Some(b) = unit.strip_suffix(".scope") {
        let (b, pid) = b.rsplit_once('-')?;
        (b.to_string(), pid.parse().ok())
    } else {
        // app-[launcher-]ID[@what].service
        let b = unit.strip_suffix(".service")?;
        (b.split('@').next().unwrap_or(b).to_string(), None)
    };
    let id = body.strip_prefix("app-")?;
    let id = ["gnome-", "flatpak-", "dbus-"].iter().find_map(|p| id.strip_prefix(p)).unwrap_or(id);
    (!id.is_empty()).then(|| (format!("{id}.desktop"), first))
}

/// systemd's `\x2d` for a dash.
fn unescape(unit: &str) -> String {
    let mut out = Vec::new();
    let b = unit.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let code = b[i..].strip_prefix(b"\\x").and_then(|r| r.get(..2)).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match code {
            Some(c) => {
                out.push(c);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Who {
    /// `snap`, `flatpak`: the sandbox's name, as PipeWire knows it.
    pub fn of(pid: Option<u32>, snap: Option<&str>, flatpak: Option<&str>, words: Vec<String>) -> Who {
        let mut who = Who { words, ..Default::default() };
        if let Some(f) = flatpak.filter(|f| !f.is_empty()) {
            // Its process number is the sandbox's own: of no use here.
            who.runs = Some(Program::Flatpak(f.into()));
            return who;
        }
        let file = pid.and_then(exe);
        if let Some(s) = snap.filter(|s| !s.is_empty()) {
            who.runs = Some(Program::Snap(s.into()));
        } else if let Some(p) = &file {
            who.runs = Some(match p.strip_prefix("/snap").ok().and_then(|r| r.components().next()) {
                Some(s) => Program::Snap(s.as_os_str().to_string_lossy().into_owned()),
                None => Program::File(p.clone()),
            });
        }
        who.words.extend(file.as_ref().and_then(|f| f.file_name()).map(|f| f.to_string_lossy().into_owned()));
        if let (Some(pid), Some(file)) = (pid, &file) {
            who.started_as = started_as(pid, file);
        }
        who
    }
}

/// The launcher a program was started by, when it is that launcher's own
/// program: one started from inside another app (an editor's terminal) is
/// grouped with that app, and is not it.
fn started_as(pid: u32, file: &Path) -> Option<String> {
    let own = group(pid)?;
    let (id, first) = scope(&own)?;
    let shell = |p: &Path| p.file_name().is_some_and(|f| ["sh", "bash", "dash", "env"].iter().any(|s| f == *s));
    let same = |other: u32| exe(other).is_none_or(|e| shell(&e) || same_files(&e, file));
    if first.is_some_and(|f| !same(f)) {
        return None;
    }
    // Everything above it in the group.
    let mut at = pid;
    for _ in 0..64 {
        at = match parent(at) {
            Some(p) if p > 1 && group(p).as_deref() == Some(&own) => p,
            _ => return Some(id),
        };
        if !same(at) {
            return None;
        }
    }
    None
}

// ---------- the two together ----------

/// A browser's app of one site, known only by its window's name:
/// "chrome-<32 letters>-Default". The browser plays its sound.
fn browser_of(class: &str) -> Option<&str> {
    let (browser, rest) = class.split_once('-')?;
    (rest.len() >= 32 && rest.as_bytes()[..32].iter().all(|b| (b'a'..=b'p').contains(b))).then_some(browser)
}

/// Whether `who` can be the app with these names. Errs on the side of yes:
/// a hidden app's sound is held by it.
pub fn can_be(who: &Who, names: &[String], launchers: &[Launcher]) -> bool {
    names.iter().any(|n| {
        if who.started_as.as_deref() == Some(n) {
            return true;
        }
        let l = launchers.iter().find(|l| l.id == *n);
        if l.and_then(|l| l.runs.as_ref()).zip(who.runs.as_ref()).is_some_and(|(a, b)| a.is(b)) {
            return true;
        }
        // The name its windows give, or its launcher's.
        let n = n.strip_prefix("class:").or_else(|| n.strip_suffix(".desktop")).unwrap_or(n).to_lowercase();
        let says = |w: &str| who.words.iter().any(|x| x.to_lowercase() == w);
        let sandbox = match &who.runs {
            Some(Program::Snap(s) | Program::Flatpak(s)) => s.to_lowercase() == n,
            _ => false,
        };
        sandbox || says(&n) || browser_of(&n).is_some_and(|b| who.words.iter().any(|x| x.to_lowercase().contains(b)))
    })
}

/// The app `who` is for certain, if the system lists it.
pub fn app_of(who: &Who, launchers: &[Launcher]) -> Option<App> {
    let shown = || launchers.iter().filter(|l| l.shown);
    if let Some(l) = who.started_as.as_ref().and_then(|id| shown().find(|l| l.id == *id)) {
        return Some(l.app());
    }
    let runs = who.runs.as_ref()?;
    // Several launchers can start one program (a browser and its sites):
    // the program's own is the one with the shortest name.
    shown().filter(|l| l.runs.as_ref().is_some_and(|r| r.is(runs))).min_by_key(|l| (l.id.len(), l.id.clone())).map(Launcher::app)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launcher(id: &str, exec: &str) -> Launcher {
        read(id.into(), &format!("[Desktop Entry]\nType=Application\nName={id}\nExec={exec}\n[Desktop Action x]\nExec=/other\n")).unwrap()
    }

    fn file(p: &str) -> Who {
        Who { runs: Some(Program::File(p.into())), ..Default::default() }
    }

    #[test]
    fn a_launcher_says_what_it_runs() {
        assert_eq!(launcher("a", "/snap/bin/firefox %u").runs, Some(Program::Snap("firefox".into())));
        assert_eq!(launcher("a", "env X=1 Y=2 /snap/bin/chat.main").runs, Some(Program::Snap("chat".into())));
        assert_eq!(
            launcher("a", "/usr/bin/flatpak run --branch=stable --command=x org.example.Chat @@u %u").runs,
            Some(Program::Flatpak("org.example.Chat".into()))
        );
        assert_eq!(launcher("a", "\"/opt/My Chat/chat\" --x").runs, Some(Program::File("/opt/My Chat/chat".into())));
        assert_eq!(launcher("a", "python3 /opt/x/y.py").runs, None);
    }

    #[test]
    fn a_folder_of_its_own_makes_it_one_app_and_a_shared_one_does_not() {
        let same = |a: &str, b: &str| same_files(Path::new(a), Path::new(b));
        assert!(same("/opt/google/chrome/chrome", "/opt/google/chrome/google-chrome"));
        assert!(same("/usr/share/code/code", "/usr/share/code/bin/code"));
        assert!(!same("/opt/google/chrome/chrome", "/opt/google/earth/earth"));
        assert!(!same("/usr/bin/a", "/usr/bin/b"));
        assert!(!same("/usr/lib/x86_64-linux-gnu/a", "/usr/lib/x86_64-linux-gnu/b"));
    }

    #[test]
    fn a_group_names_its_launcher() {
        assert_eq!(
            scope("/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-my\\x2dchat-6740.scope"),
            Some(("my-chat.desktop".into(), Some(6740)))
        );
        assert_eq!(scope("/x/app.slice/app-flatpak-org.example.Chat-12.scope"), Some(("org.example.Chat.desktop".into(), Some(12))));
        assert_eq!(scope("/x/app-org.example.Notes@autostart.service"), Some(("org.example.Notes.desktop".into(), None)));
        assert_eq!(scope("/user.slice/session.slice/org.gnome.Shell@ubuntu.service"), None);
    }

    #[test]
    fn a_site_of_a_browsers_holds_the_browsers_sound() {
        let ls = [
            launcher("browser.desktop", "/opt/acme/browser/browser %U"),
            launcher("chrome-abcdefghijklmnopabcdefghijklmnop-Default.desktop", "/opt/acme/browser/browser --app-id=x"),
        ];
        let who = file("/opt/acme/browser/engine");
        assert_eq!(app_of(&who, &ls).unwrap().id, "browser.desktop");
        assert!(can_be(&who, &[ls[1].id.clone()], &ls), "the site's app, by the program they share");
        // Without a launcher, by the window's name alone.
        let who = Who { words: vec!["Google Chrome".into(), "chrome".into()], ..file("/opt/google/chrome/chrome") };
        assert!(can_be(&who, &["class:chrome-abcdefghijklmnopabcdefghijklmnop-Default".into()], &[]));
        assert!(!can_be(&who, &["class:chrome-remote".into()], &[]));
    }

    #[test]
    fn an_unknown_program_has_no_app() {
        let ls = [launcher("a.desktop", "/usr/bin/a")];
        assert!(app_of(&file("/usr/bin/b"), &ls).is_none());
        assert!(app_of(&Who { words: vec!["a".into()], ..Default::default() }, &ls).is_none(), "a name alone is no proof");
        assert!(can_be(&Who { words: vec!["A".into()], ..Default::default() }, &["class:a".into()], &ls), "but is enough to hold it");
    }

    #[test]
    fn this_test_is_no_app_of_the_systems() {
        // Run from an editor's terminal, it is in the editor's group.
        let who = Who::of(Some(std::process::id()), None, None, vec![]);
        assert!(matches!(who.runs, Some(Program::File(_))));
    }
}
