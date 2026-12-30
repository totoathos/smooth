//! Asks Claude Code and Codex how much of their limits is used. What they write down by themselves only changes while they are used in a
//! terminal. They sign in by themselves; Smooth sees percentages and times.
use smooth_core::usage::{self, Plan, Report};
use smooth_platform::ask::{talk, Next};
use smooth_platform::util;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// They take one or two seconds.
const PATIENCE: Duration = Duration::from_secs(30);
/// Seconds between two questions, and the age at which numbers are worth a new one, while somebody looks at all of them.
const AGAIN: i64 = 600;
/// The same while they are only on the bar.
const WATCH: i64 = 1800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Claude,
    Codex,
}
/// How the last question went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outcome {
    #[default]
    None,
    Limits,
    /// It is not on this computer, or only one that is too old.
    Missing,
    Old,
    /// It did not start, or did not answer in time.
    Silent,
    /// An answer without limits in it.
    Nothing,
    /// The question counted towards the limits.
    Spent,
}
/// Who would see new numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    Nobody,
    /// They are on the bar, among other things.
    Bar,
    /// Somebody has opened them.
    Panel,
}

struct Memory {
    /// When it was last asked, however that went.
    at: Option<i64>,
    outcome: Outcome,
    plan: Option<Plan>,
}
static MEMORY: [Mutex<Memory>; 2] = [const { Mutex::new(Memory::NEW) }; 2];

impl Memory {
    const NEW: Memory = Memory { at: None, outcome: Outcome::None, plan: None };
    /// Whether to ask now. `seen`: how old the newest numbers are, whoever they come from.
    fn due(&self, now: i64, seen: Option<i64>, by: Audience) -> bool {
        let within = |time: i64| [self.at, seen].into_iter().flatten().any(|t| (0..time).contains(&(now - t)));
        self.outcome != Outcome::Spent
            && match by {
                Audience::Nobody => false,
                Audience::Bar => !within(WATCH),
                Audience::Panel => !within(AGAIN),
            }
    }
    fn heard(&mut self, answer: Result<Report, Outcome>) {
        self.outcome = match answer {
            Ok(Report::Limits(p)) => {
                self.plan = Some(p);
                Outcome::Limits
            }
            Ok(Report::Nothing) => Outcome::Nothing,
            Ok(Report::Spent) => Outcome::Spent,
            Err(o) => o,
        };
    }
}

/// What is known from asking so far.
pub fn known(who: Who) -> (Option<Plan>, Outcome) {
    let m = MEMORY[who as usize].lock().unwrap();
    (m.plan.clone(), m.outcome)
}
/// It was switched off, or somebody else has signed in: the next question is the first again. Unless questions cost something.
pub fn forget(who: Who) {
    let mut m = MEMORY[who as usize].lock().unwrap();
    if m.outcome != Outcome::Spent {
        *m = Memory::NEW;
    }
}
/// Ask if it is time to, which takes a moment. `true` if there is something new to tell.
pub fn ask(who: Who, seen: Option<i64>, by: Audience) -> bool {
    {
        let mut m = MEMORY[who as usize].lock().unwrap();
        let now = util::now();
        if !m.due(now, seen, by) {
            return false;
        }
        // Nobody else asks while this one waits for the answer.
        m.at = Some(now);
    }
    let answer = match who {
        Who::Claude => find_claude().and_then(|exe| claude(&exe.path, &util::data_dir(), PATIENCE)),
        Who::Codex => find_codex().ok_or(Outcome::Missing).and_then(|exe| codex(&exe.path, &util::data_dir(), PATIENCE)),
    };
    MEMORY[who as usize].lock().unwrap().heard(answer);
    true
}

/// Claude Code answers `/usage` by itself, and that costs nothing. Anything else in its place would be a question to the model, so these go to
/// the program as they are, never through a shell. Versions without `--safe-mode` refuse to start with it, before they send anything; it also
/// keeps out hooks, plugins and servers of the user, which have no business here.
const QUESTION: [&str; 9] = ["-p", "/usage", "--output-format", "stream-json", "--verbose", "--safe-mode", "--no-session-persistence", "--tools", ""];
/// The first version with `--safe-mode`.
const OLDEST: Version = [2, 1, 169];
type Version = [u32; 3];

fn claude(exe: &Path, dir: &Path, time: Duration) -> Result<Report, Outcome> {
    let mut all = String::new();
    let done = talk(exe, &QUESTION, dir, time, None, |line| {
        all += line;
        all.push('\n');
        Next::Listen
    });
    match (usage::claude_report(&all, util::now()), done) {
        (Report::Nothing, Err(_) | Ok(false)) => Err(Outcome::Silent),
        (r, _) => Ok(r),
    }
}
/// Codex brings a server for programs like editors, which talks through its input and output, one JSON object per line.
fn codex(exe: &Path, dir: &Path, time: Duration) -> Result<Report, Outcome> {
    let hello = format!(r#"{{"id":1,"method":"initialize","params":{{"clientInfo":{{"name":"smooth","title":"Smooth","version":"{}"}},"capabilities":null}}}}"#, env!("CARGO_PKG_VERSION"));
    let mut answer = None;
    let done = talk(exe, &["app-server"], dir, time, Some(&hello), |line| {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return Next::Listen };
        // It tells news in between, which have no number.
        match v.get("id").and_then(|i| i.as_i64()) {
            Some(1) if v.get("result").is_some() => Next::Say("{\"method\":\"initialized\"}\n{\"id\":2,\"method\":\"account/rateLimits/read\"}".into()),
            Some(1 | 2) => {
                answer = Some(usage::codex_report(&v["result"], util::now()));
                Next::End
            }
            _ => Next::Listen,
        }
    });
    done.ok().and(answer).ok_or(Outcome::Silent)
}

/// Only execute a binary explicitly pinned by path and SHA-256. Do not discover programs in PATH,
/// extensions or writable npm directories. The pin must come from a source the user verified.
struct Pinned {
    path: PathBuf,
    // Hold the file open without write/delete sharing while the CLI runs.
    _file: std::fs::File,
}
fn pinned(name: &str) -> Option<Pinned> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    const MAX: u64 = 256 << 20;
    let path = PathBuf::from(std::env::var_os(format!("SMOOTH_{name}_EXE"))?);
    let expected = std::env::var(format!("SMOOTH_{name}_SHA256")).ok()?;
    if !path.is_absolute() || !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) || expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let path = path.canonicalize().ok()?;
    let file = std::fs::OpenOptions::new().read(true).share_mode(1).open(&path).ok()?;
    let mut bytes = Vec::new();
    (&file).take(MAX + 1).read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() || bytes.len() as u64 > MAX || !util::sha256(&bytes).eq_ignore_ascii_case(&expected) {
        return None;
    }
    Some(Pinned { path, _file: file })
}

fn find_claude() -> Result<Pinned, Outcome> {
    let p = pinned("CLAUDE").ok_or(Outcome::Missing)?;
    let says = |what| smooth_platform::wins::says(&p.path.to_string_lossy(), what);
    let v = says("ProductName").filter(|n| n == "Claude Code").and_then(|_| version(&says("ProductVersion")?)).ok_or(Outcome::Missing)?;
    if v < OLDEST {
        Err(Outcome::Old)
    } else {
        Ok(p)
    }
}
fn version(s: &str) -> Option<Version> {
    let mut n = s.split('.').map(|n| n.trim().parse().ok());
    Some([n.next()??, n.next()??, n.next()??])
}
fn find_codex() -> Option<Pinned> {
    pinned("CODEX")
}

#[cfg(test)]
mod tests {
    use super::*;
    /// PowerShell alone can take half a minute to start on a busy machine.
    const LONG: Duration = Duration::from_secs(180);

    #[test]
    fn asks_only_when_it_is_worth_it() {
        let due = |at, outcome, seen, by| Memory { at, outcome, plan: None }.due(5000, seen, by);
        assert!(due(None, Outcome::None, None, Audience::Bar) && due(None, Outcome::None, Some(4000), Audience::Panel));
        assert!(!due(None, Outcome::None, None, Audience::Nobody), "nobody sees it");
        assert!(!due(None, Outcome::None, Some(4500), Audience::Panel), "somebody else has just told");
        // A failure waits as long as an answer does.
        for o in [Outcome::Limits, Outcome::Missing, Outcome::Silent, Outcome::Nothing] {
            assert!(!due(Some(4500), o, None, Audience::Panel) && due(Some(4400), o, None, Audience::Panel), "{o:?}");
        }
        assert!(due(Some(3200), Outcome::Limits, None, Audience::Bar) && !due(Some(3201), Outcome::Limits, None, Audience::Bar), "every half hour on the bar");
        assert!(due(Some(9000), Outcome::Limits, Some(9000), Audience::Panel), "the clock was set back");
        assert!(!due(Some(0), Outcome::Spent, None, Audience::Panel), "never again");
    }
    #[test]
    fn parses_claude_version() {
        assert_eq!(version("2.1.358.0"), Some([2, 1, 358]));
        assert_eq!(version("2.x.400"), None);
    }
    /// A program that does this, in a folder of its own.
    fn fake(name: &str, script: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("smooth-ask-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("fake.cmd");
        std::fs::write(&exe, format!("@echo off\r\n{script}\r\n")).unwrap();
        (exe, dir)
    }
    #[test]
    fn never_asks_again_once_it_cost_something() {
        for (name, says, outcome, times) in [
            ("spent", r#"{"type":"result","num_turns":1,"total_cost_usd":0.01}"#, Outcome::Spent, 1),
            ("free", r#"{"usage_report":{"rate_limits":{"limits":[{"group":"session","percent":7}]}}}"#, Outcome::Limits, 3),
        ] {
            let (exe, dir) = fake(name, &format!("echo %*>>\"%~dp0asked.txt\"\r\necho {says}"));
            let mut m = Memory::NEW;
            for now in [10_000, 20_000, 30_000] {
                if m.due(now, None, Audience::Panel) {
                    m.at = Some(now);
                    m.heard(claude(&exe, &dir, LONG));
                }
            }
            let asked = std::fs::read_to_string(dir.join("asked.txt")).unwrap();
            assert!(asked.lines().all(|l| l.trim() == "-p /usage --output-format stream-json --verbose --safe-mode --no-session-persistence --tools \"\""), "{asked}");
            assert_eq!((m.outcome, asked.lines().count()), (outcome, times));
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    #[test]
    fn talks_with_codex() {
        // Batch files lose a line that comes together with another one.
        let script = r#"$in = [Console]::In
$a = $in.ReadLine()
'{"method":"news"}'
'{"id":1,"result":{}}'
$b = $in.ReadLine() + $in.ReadLine()
Set-Content "$PSScriptRoot\a.txt" $a
Set-Content "$PSScriptRoot\b.txt" $b
'{"id":2,"result":{"rateLimits":{"limitId":"codex","primary":{"usedPercent":19,"resetsAt":700}}}}'
Start-Sleep 300"#;
        let (exe, dir) = fake("codex", "powershell -NoProfile -ExecutionPolicy Bypass -File \"%~dp0fake.ps1\"");
        std::fs::write(dir.join("fake.ps1"), script).unwrap();
        let Ok(Report::Limits(p)) = codex(&exe, &dir, LONG) else { panic!("no limits") };
        assert_eq!((p.id.as_str(), p.windows[0].used), ("codex", 19.0));
        let said = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
        assert!(said("a.txt").contains(r#""method":"initialize""#));
        assert_eq!(said("b.txt").trim(), r#"{"method":"initialized"}{"id":2,"method":"account/rateLimits/read"}"#);
        let _ = std::fs::remove_dir_all(dir);
        // One that is not signed in, and one that hangs.
        let (exe, dir) = fake("codex-no", "set /p a=\r\necho {\"id\":1,\"error\":{\"message\":\"no\"}}");
        assert_eq!(codex(&exe, &dir, LONG), Ok(Report::Nothing));
        let _ = std::fs::remove_dir_all(dir);
        let (exe, dir) = fake("codex-hangs", "ping -n 300 127.0.0.1 >nul");
        assert_eq!(codex(&exe, &dir, Duration::from_secs(2)), Err(Outcome::Silent));
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn no_implicit_binary_discovery() {
        assert!(pinned("NONEXISTENT_TEST_PIN").is_none());
    }
}
