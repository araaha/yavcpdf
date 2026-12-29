//! Printing: the document, or some of its pages, handed to a command such as `lp` on its standard input.
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::process::{Child, ChildStderr, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use pdfcraft_render::PageInfo;

use crate::form::{FormValue, Hidden, Report};
use crate::protect::Security;
use crate::store::Annotation;

/// The most of the command's error output that is shown, in characters.
const SHOWN_ERROR: usize = 200;
/// The most of the command's error output that is kept, in bytes.
const KEPT_ERROR: usize = 4096;
/// How long the command may run before it is stopped.
const TIMEOUT: Duration = Duration::from_secs(300);
/// How long its pipes are waited for once it has ended, as a process it left behind may hold them.
const GRACE: Duration = Duration::from_secs(1);
/// How often the command is looked at while it runs.
const POLL: Duration = Duration::from_millis(10);
const CANCELLED: &str = "print cancelled";

/// What a job shares with whoever may have to stop it.
#[derive(Default)]
pub struct Control(Mutex<State>);

#[derive(Default)]
struct State {
    cancelled: bool,
    child: Option<Child>,
}

impl Control {
    /// Stops the command and waits for it to be gone, and lets none start afterwards. Its input is
    /// still open when it is killed, so it cannot take a part of the document for the whole of it.
    /// False when the command had ended already: there is nothing to stop, and its outcome follows.
    pub fn cancel(&self) -> bool {
        let mut state = self.state();
        if state.child.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(Some(_)))) {
            return false;
        }
        state.cancelled = true;
        if let Some(child) = &mut state.child {
            stop(child);
        }
        true
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Kills `child` and reaps it. It may have ended already.
fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Everything one print job needs, so that it does not depend on the document staying open.
pub struct Job {
    /// The program, then its arguments.
    pub command: Vec<String>,
    /// The pages to print as `parse_pages` writes them; `None` for all.
    pub pages: Option<String>,
    /// Whether to leave out the annotations and form values.
    pub original: bool,
    /// The document's name, for the message.
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    pub password: Option<String>,
    pub geometry: Vec<PageInfo>,
    pub annotations: Vec<Annotation>,
    pub note_side: f32,
    pub form: BTreeMap<String, FormValue>,
    pub hidden: Hidden,
}

/// A job the command took.
#[derive(Debug)]
pub struct Sent {
    pub name: String,
    pub pages: Option<String>,
    /// What became of the form values, when they were put in.
    pub report: Option<Report>,
}

/// A job's end: what was sent, or the message saying why nothing was.
pub type Outcome = Result<Sent, String>;

impl Job {
    /// Builds the PDF to print and hands it to the command. This blocks until the command ends, is
    /// stopped through `control`, or has run too long.
    pub fn run(self, control: &Control) -> Outcome {
        let password = self.password.as_deref();
        let failed = |e: String| format!("print failed: {e}");
        // A print command can't open a protected file, and only the owner may take the password off.
        let security = crate::protect::security(self.bytes.clone(), password).map_err(failed)?;
        if security == Security::UserOnly {
            return Err("can't print a password-protected PDF: start yavcpdf with --password and its owner password".to_owned());
        }
        let (mut bytes, report) = if self.original {
            (self.bytes.clone(), None)
        } else {
            let additions =
                crate::export::Additions { annotations: &self.annotations, note_side: self.note_side, form: &self.form, hidden: &self.hidden };
            let (written, report) = crate::export::annotated(self.bytes.clone(), password, &self.geometry, &additions).map_err(failed)?;
            (Arc::new(written), Some(report))
        };
        if security == Security::Owner {
            // In memory only: no file of ours ever holds the document without its password.
            bytes = Arc::new(crate::protect::unprotect(bytes, password, None).map_err(failed)?);
        }
        send(control, &self.command, self.pages.as_deref(), bytes, TIMEOUT)?;
        Ok(Sent { name: self.name, pages: self.pages, report })
    }
}

/// The pages `text` names, such as `3-7,12`, in a document of `count` pages: in order, with no page
/// twice, as CUPS wants them. `None` when `text` is empty, for every page.
pub fn parse_pages(text: &str, count: usize) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let number = |part: &str| {
        let part = part.trim();
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("print: \"{text}\" is not a list of pages such as 3-7,12"));
        }
        // Digits that don't fit are past any end.
        match part.parse::<usize>() {
            Ok(0) => Err("print: pages are counted from 1".to_owned()),
            Ok(page) if page <= count => Ok(page),
            _ => Err(format!("print: there is no page {part}, the last is {count}")),
        }
    };
    let mut ranges = Vec::new();
    for part in text.split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        let (first, last) = (number(first)?, number(last)?);
        if first > last {
            return Err(format!("print: the range {first}-{last} is backwards"));
        }
        ranges.push((first, last));
    }
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (first, last) in ranges {
        match merged.last_mut() {
            Some((_, end)) if first <= end.saturating_add(1) => *end = (*end).max(last),
            _ => merged.push((first, last)),
        }
    }
    let written = |&(first, last): &(usize, usize)| if first == last { first.to_string() } else { format!("{first}-{last}") };
    Ok(Some(merged.iter().map(written).collect::<Vec<_>>().join(",")))
}

/// The arguments the program of `command` gets: its own, then the pages.
fn arguments<'a>(command: &'a [String], pages: Option<&'a str>) -> Vec<&'a str> {
    let mut arguments: Vec<&str> = command.iter().skip(1).map(String::as_str).collect();
    if let Some(pages) = pages {
        arguments.extend(["-P", pages]);
    }
    arguments
}

/// A thread that does `work` on what it is sent, and sends back what came of it. It is never joined:
/// a process the command left behind can keep it blocked.
fn worker<T: Send + 'static, R: Send + 'static>(name: &str, work: impl FnOnce(T) -> R + Send + 'static) -> std::io::Result<(Sender<T>, Receiver<R>)> {
    let (give, take) = std::sync::mpsc::channel();
    let (done, result) = std::sync::mpsc::channel();
    std::thread::Builder::new().name(name.to_owned()).spawn(move || {
        if let Ok(input) = take.recv() {
            // Nobody may be waiting any more.
            let _ = done.send(work(input));
        }
    })?;
    Ok((give, result))
}

/// Reads all of `stderr`, so that the command is never blocked on it, and keeps the start of it in `said`.
fn listen(mut stderr: ChildStderr, said: &Mutex<Vec<u8>>) {
    let mut chunk = [0; 1024];
    loop {
        match stderr.read(&mut chunk) {
            Ok(0) => return,
            Ok(read) => {
                let mut said = said.lock().unwrap_or_else(PoisonError::into_inner);
                let room = KEPT_ERROR.saturating_sub(said.len());
                said.extend(chunk.iter().take(read.min(room)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// Starts the command and leaves it in `control`, unless the job is cancelled.
fn start(control: &Control, program: &str, arguments: &[&str]) -> Result<(Option<ChildStdin>, Option<ChildStderr>), String> {
    // Held until the child is in place, so a cancel either comes first or finds it.
    let mut state = control.state();
    if state.cancelled {
        return Err(CANCELLED.to_owned());
    }
    let mut child =
        Command::new(program).args(arguments).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| {
            match e.kind() {
                std::io::ErrorKind::NotFound => format!("print failed: {program} was not found: install CUPS or set print_command"),
                _ => format!("print failed: {program}: {e}"),
            }
        })?;
    let pipes = (child.stdin.take(), child.stderr.take());
    state.child = Some(child);
    Ok(pipes)
}

/// Waits for the command in `control` to end, and stops it after `limit`.
fn wait(control: &Control, program: &str, limit: Duration) -> Result<ExitStatus, String> {
    let began = Instant::now();
    loop {
        {
            let mut state = control.state();
            if state.cancelled {
                return Err(CANCELLED.to_owned());
            }
            let Some(child) = &mut state.child else { return Err(format!("print failed: {program} was not started")) };
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) if began.elapsed() < limit => {}
                Ok(None) => {
                    stop(child);
                    return Err(format!("print failed: {program} was stopped after running for {} seconds", limit.as_secs()));
                }
                Err(e) => {
                    stop(child);
                    return Err(format!("print failed: {program}: {e}"));
                }
            }
        }
        std::thread::sleep(POLL);
    }
}

/// Runs `command` with `bytes` on its standard input. No shell is involved.
fn send(control: &Control, command: &[String], pages: Option<&str>, bytes: Arc<Vec<u8>>, limit: Duration) -> Result<(), String> {
    let program = command.first().ok_or_else(|| "print failed: print_command is empty".to_owned())?;
    let failed = |e: std::io::Error| format!("print failed: {program}: {e}");
    let said = Arc::new(Mutex::new(Vec::new()));
    let heard = said.clone();
    // Both threads are there before the command is, so none is left with its input closed early.
    // They are apart so that a command that says much before it reads does not block on us.
    let (to_writer, written) = worker("print input", move |mut stdin: ChildStdin| stdin.write_all(&bytes)).map_err(failed)?;
    let (to_listener, listened) = worker("print errors", move |stderr| listen(stderr, &heard)).map_err(failed)?;
    let (stdin, stderr) = start(control, program, &arguments(command, pages))?;
    // The threads are waiting, so these arrive.
    let _ = stdin.map(|stdin| to_writer.send(stdin));
    let _ = stderr.map(|stderr| to_listener.send(stderr));
    let status = wait(control, program, limit)?;
    let ended = Instant::now();
    let written = written.recv_timeout(GRACE);
    let _ = listened.recv_timeout(GRACE.saturating_sub(ended.elapsed()));
    if !status.success() {
        let said = shortened(&String::from_utf8_lossy(&said.lock().unwrap_or_else(PoisonError::into_inner)));
        let why = if said.is_empty() { status.to_string() } else { said };
        return Err(format!("print failed: {program}: {why}"));
    }
    // A command that succeeds without reading it all has not printed the document.
    let written = written.unwrap_or_else(|_| Err(std::io::Error::other("its input was not read to the end")));
    written.map_err(|e| format!("print failed: {program} did not take the whole document: {e}"))
}

/// Error output as one line that fits a status bar.
fn shortened(text: &str) -> String {
    let line = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(SHOWN_ERROR) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    #[test]
    fn pages_are_put_in_order_and_joined() {
        let pages = |text| parse_pages(text, 20).unwrap();
        assert_eq!(pages("  "), None);
        assert_eq!(pages("3-7,12").as_deref(), Some("3-7,12"));
        assert_eq!(pages("12, 5 - 7,3-5,8").as_deref(), Some("3-8,12"));
        assert_eq!(pages("20,1-20").as_deref(), Some("1-20"));
    }

    #[test]
    fn pages_that_are_not_there_or_not_a_list_are_refused() {
        for bad in ["0", "0-3", "21", "3-21", "99999999999999999999999", "7-3", "a", "3a", "+3", "-3", "3-", "1-2-3", ",", "1,", "1,,2", "1 2"] {
            assert!(parse_pages(bad, 20).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_pages_follow_the_arguments_of_the_setting() {
        let command = words(&["lp", "-d", "an office"]);
        assert_eq!(arguments(&command, None), ["-d", "an office"]);
        assert_eq!(arguments(&command, Some("3-7,12")), ["-d", "an office", "-P", "3-7,12"]);
    }

    #[test]
    fn a_long_error_is_one_short_line() {
        assert_eq!(shortened(" lp: no\n\tdestination\u{1b} \n"), "lp: no destination");
        let long = shortened(&"é ".repeat(500));
        assert!(long.ends_with("...") && long.chars().count() < 250);
    }

    fn run(command: &[String], pages: Option<&str>, bytes: Vec<u8>) -> Result<(), String> {
        send(&Control::default(), command, pages, Arc::new(bytes), TIMEOUT)
    }

    #[test]
    fn a_command_that_does_not_exist_is_said_to_be_missing() {
        let missing = std::env::temp_dir().join("yavcpdf-no-such-dir").join("no-such-command");
        let error = run(&[missing.display().to_string()], None, b"x".to_vec()).unwrap_err();
        assert!(error.contains("was not found"), "{error}");
    }

    /// Stand-ins for the print command, as shell scripts.
    #[cfg(unix)]
    mod commands {
        use super::*;
        use pdfcraft_cos::{Algorithm, Document, NewEncryption, SaveOptions, write_full};
        use std::path::{Path, PathBuf};

        /// A command running `script`, whose `$1` is `out` and whose later arguments are what is appended.
        fn shell(script: &str, out: &Path) -> Vec<String> {
            words(&["sh", "-c", script, "sh", &out.display().to_string()])
        }

        fn scratch(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!("yavcpdf-print-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        /// More than a pipe holds.
        fn large() -> Vec<u8> {
            (0..1_000_000u32).map(|i| i.to_le_bytes()[0]).collect()
        }

        #[test]
        fn the_command_gets_the_bytes_and_the_pages_even_if_it_speaks_before_reading() {
            let dir = scratch("sent");
            let out = dir.join("out");
            let script = r#"head -c 300000 /dev/zero >&2; cat > "$1"; echo "$2 $3" > "$1.args""#;
            run(&shell(script, &out), Some("3-7,12"), large()).unwrap();
            assert_eq!(std::fs::read(&out).unwrap(), large());
            assert_eq!(std::fs::read_to_string(dir.join("out.args")).unwrap(), "-P 3-7,12\n");
            std::fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn a_command_that_fails_without_reading_is_reported_with_what_it_said() {
            let error = run(&shell("echo 'printer on fire' >&2; exit 3", Path::new("unused")), None, large()).unwrap_err();
            assert!(error.contains("printer on fire"), "{error}");
        }

        #[test]
        fn a_command_that_succeeds_without_reading_is_a_failure() {
            let error = run(&shell("exit 0", Path::new("unused")), None, large()).unwrap_err();
            assert!(error.contains("did not take the whole document"), "{error}");
        }

        /// Whether the command of `control` has been killed and reaped.
        fn stopped(control: &Control) -> bool {
            control.state().child.as_mut().is_some_and(|child| child.try_wait().unwrap().is_some_and(|status| !status.success()))
        }

        #[test]
        fn a_hanging_command_is_stopped_by_a_cancel() {
            let dir = scratch("cancel");
            let out = dir.join("out");
            let control = Arc::new(Control::default());
            let (shared, command) = (control.clone(), shell(r#": > "$1"; exec sleep 600"#, &out));
            let job = std::thread::spawn(move || send(&shared, &command, None, Arc::new(large()), TIMEOUT));
            while !out.exists() && !job.is_finished() {
                std::thread::sleep(POLL);
            }
            control.cancel();
            assert!(stopped(&control));
            assert_eq!(job.join().unwrap(), Err(CANCELLED.to_owned()));
            std::fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn nothing_is_started_after_a_cancel() {
            let control = Control::default();
            control.cancel();
            let sent = send(&control, &shell("exit 0", Path::new("unused")), None, Arc::new(Vec::new()), TIMEOUT);
            assert_eq!(sent, Err(CANCELLED.to_owned()));
            assert!(control.state().child.is_none());
        }

        #[test]
        fn a_command_that_runs_too_long_is_stopped() {
            let control = Control::default();
            let command = shell("exec sleep 600", Path::new("unused"));
            let error = send(&control, &command, None, Arc::new(large()), Duration::ZERO).unwrap_err();
            assert!(error.contains("was stopped"), "{error}");
            assert!(stopped(&control));
            assert!(!control.cancel(), "a command that has ended is not stopped again, so its outcome stands");
        }

        #[test]
        fn a_process_left_holding_the_pipes_is_not_waited_for() {
            let dir = scratch("left");
            let out = dir.join("out");
            // The one left behind holds the error output, then the input too.
            let heard = r#"sleep 60 & echo $! > "$1"; cat > /dev/null"#;
            let unread = r#"exec 3<&0; sleep 60 <&3 & echo $! > "$1""#;
            for (script, taken) in [(heard, true), (unread, false)] {
                let sent = run(&shell(script, &out), None, large());
                let left = std::fs::read_to_string(&out).unwrap();
                // It can still be signalled, so the job ended before it did.
                assert!(Command::new("kill").arg(left.trim()).status().unwrap().success(), "{script}");
                assert_eq!(sent.is_ok(), taken, "{sent:?}");
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }

        /// The placeholder with separate passwords, printed with `password` to `out`.
        fn print_protected(password: &str, original: bool, out: &Path) -> Outcome {
            let mut doc = Document::open(Arc::new(crate::doc::placeholder_pdf())).unwrap();
            let encryption = NewEncryption {
                algorithm: Algorithm::Aes128,
                user_password: "user",
                owner_password: "owner",
                permissions: -4,
                encrypt_metadata: true,
                seed: [4; 32],
            };
            doc.set_encryption(&encryption).unwrap();
            let job = Job {
                command: shell(r#"cat > "$1""#, out),
                pages: None,
                original,
                name: "a.pdf".to_owned(),
                bytes: Arc::new(write_full(&doc, &SaveOptions::default()).unwrap()),
                password: Some(password.to_owned()),
                geometry: Vec::new(),
                annotations: Vec::new(),
                note_side: 20.0,
                form: BTreeMap::new(),
                hidden: Hidden::new(),
            };
            job.run(&Control::default())
        }

        #[test]
        fn a_protected_document_is_printed_without_its_password_for_its_owner_alone() {
            let dir = scratch("protected");
            let out = dir.join("out");
            for original in [false, true] {
                assert!(print_protected("user", original, &out).unwrap_err().contains("owner password"));
                assert!(!out.exists(), "nothing is sent");
            }
            for original in [false, true] {
                print_protected("owner", original, &out).unwrap();
                let sent = Arc::new(std::fs::read(&out).unwrap());
                assert_eq!(crate::protect::security(sent, None), Ok(Security::None));
                std::fs::remove_file(&out).unwrap();
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }
}
