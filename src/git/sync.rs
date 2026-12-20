//! Network-bound operations: `git fetch`, `pull` and `push`.
//!
//! Every other write in this app is short, local and serialised through
//! [`super::jobs::Jobs`], because two of them racing for `.git/index` corrupts
//! it. A fetch is different in every way that matters: it is network-bound,
//! can take minutes, prints progress while it works, and *should* be
//! interruptible — nothing it does is half-written, so killing it is safe
//! (git restores its own refs from the lock files it left behind).
//!
//! So this is a deliberately separate mechanism:
//!
//! * one child process per job, owned here, so [`Sync::cancel`] can signal it;
//! * stdout and stderr each read on their own thread, both split on `\n` *and*
//!   `\r` (progress updates are `\r`-separated in-place lines), so the UI can
//!   show "receiving objects 42%" while the transfer runs;
//! * events travel through a channel and are only ever collected by
//!   [`Sync::poll`] from the render loop — this module never blocks, never
//!   draws and never locks the repository.
//!
//! Argument handling follows the house rule of `git/exec.rs`: argv only, never
//! a shell, and a remote or branch that looks like an option is rejected before
//! the process is spawned.

use std::io::{self, BufRead, BufReader, Read};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::repo::Repo;

/// How long `wait` sleeps between polls.
const WAIT_TICK: Duration = Duration::from_millis(10);

/// Non-progress stderr lines kept for the failure sentence. A failing git
/// explains itself in a handful of lines; keeping the tail is enough to name
/// the reason without unbounded growth on a chatty remote.
const STDERR_KEEP: usize = 16;

/// Case-insensitive fragments that mean "git wants credentials a human must
/// type". The UI keys off the `AUTH:` prefix of the returned error to offer the
/// terminal passthrough; without it an auth failure looks like any other dead
/// end.
const AUTH_HINTS: [&str; 5] = [
    "authentication failed",
    "could not read username",
    "permission denied",
    "host key verification failed",
    "terminal prompts disabled",
];

/// Which network operation to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fetch,
    Pull,
    Push,
}

impl Kind {
    /// The git subcommand this kind becomes.
    pub fn verb(self) -> &'static str {
        match self {
            Self::Fetch => "fetch",
            Self::Pull => "pull",
            Self::Push => "push",
        }
    }
}

/// What to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub kind: Kind,
    /// None = git's default remote (`origin` is what git picks).
    pub remote: Option<String>,
    /// None = the current branch / configured merge ref.
    ///
    /// A fetch ignores it: without a refspec git updates every branch, which is
    /// what a "fetch" job in an SCM sidebar means.
    pub branch: Option<String>,
    /// Push: also push tags. Fetch: also fetch tags (git does by default; here it
    /// selects `--tags`).
    pub tags: bool,
    /// Fetch: `--prune`.
    pub prune: bool,
    /// Push: `--force-with-lease` (already confirmed by the UI).
    pub force_lease: bool,
    /// Push: `--set-upstream` / `-u`, for a branch that is not published yet.
    pub set_upstream: bool,
}

impl Request {
    /// Everything off, nothing named: the plainest form of the operation.
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            remote: None,
            branch: None,
            tags: false,
            prune: false,
            force_lease: false,
            set_upstream: false,
        }
    }

    pub fn with_remote(mut self, remote: impl Into<String>) -> Self {
        self.remote = Some(remote.into());
        self
    }

    pub fn with_branch(mut self, branch: impl Into<String>) -> Self {
        self.branch = Some(branch.into());
        self
    }

    /// "fetch origin", "push origin main --force-with-lease" — the job label.
    ///
    /// Built from what [`Self::argv`] will actually run, so the log never
    /// claims a flag the command did not get.
    pub fn label(&self) -> String {
        let mut parts = vec![self.kind.verb().to_owned()];
        parts.extend(self.positional());

        match self.kind {
            Kind::Fetch => {
                if self.prune {
                    parts.push("--prune".to_owned());
                }
                if self.tags {
                    parts.push("--tags".to_owned());
                }
            }
            Kind::Pull => {
                if self.tags {
                    parts.push("--tags".to_owned());
                }
            }
            Kind::Push => {
                if self.force_lease {
                    parts.push("--force-with-lease".to_owned());
                }
                if self.set_upstream {
                    parts.push("--set-upstream".to_owned());
                }
                if self.tags {
                    parts.push("--tags".to_owned());
                }
            }
        }

        parts.join(" ")
    }

    /// The argv this request becomes, without the leading `git`.
    ///
    /// `pull` carries no `--rebase`/`--no-rebase`: the user's `pull.rebase`
    /// config decides, and overriding it here would silently change what the
    /// command means.
    pub fn argv(&self) -> Vec<String> {
        let mut argv = vec![self.kind.verb().to_owned()];

        match self.kind {
            Kind::Fetch => {
                if self.prune {
                    argv.push("--prune".to_owned());
                }
                if self.tags {
                    argv.push("--tags".to_owned());
                }
                if let Some(remote) = &self.remote {
                    argv.push(remote.clone());
                }
            }
            Kind::Pull => {
                if self.tags {
                    argv.push("--tags".to_owned());
                }
                self.push_positional(&mut argv);
            }
            Kind::Push => {
                if self.force_lease {
                    argv.push("--force-with-lease".to_owned());
                }
                if self.set_upstream {
                    argv.push("--set-upstream".to_owned());
                }
                if self.tags {
                    argv.push("--tags".to_owned());
                }
                self.push_positional(&mut argv);
            }
        }

        argv
    }

    /// The remote and branch git will be given, in that order.
    ///
    /// git reads the first positional argument of `pull`/`push` as the
    /// *remote*, so a branch without a remote is not passed at all: git would
    /// try to find a remote called `main`. Omitting it is what makes "the
    /// current branch, its configured upstream" the default.
    fn positional(&self) -> Vec<String> {
        let mut parts = Vec::new();
        let Some(remote) = &self.remote else {
            return parts;
        };
        parts.push(remote.clone());

        // A fetch takes a refspec, not a branch, and the job wants every ref.
        if self.kind != Kind::Fetch
            && let Some(branch) = &self.branch
        {
            parts.push(branch.clone());
        }
        parts
    }

    fn push_positional(&self, argv: &mut Vec<String>) {
        argv.extend(self.positional());
    }
}

/// One observable thing that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A progress line worth showing, already shortened: "receiving objects 42%",
    /// "writing objects 3%". One per update, with `\r` handled.
    Progress(String),
    /// A line of git's own output that is not progress (an error, "Everything up
    /// to date", "To /tmp/x.git"). Kept verbatim, trimmed.
    Message(String),
    /// The process exited. `Ok(sentence)` for success, `Err(sentence)` otherwise.
    Finished(Result<String, String>),
    /// Cancelled by the user; no `Finished` follows.
    Cancelled,
}

/// A running sync job: owns the child process handle so it can be cancelled.
#[derive(Debug)]
pub struct Sync {
    label: String,
    request: Request,
    child: Child,
    events: Receiver<Event>,
    readers: [JoinHandle<()>; 2],
    /// What the readers saw but the [`Event`] stream does not carry: the tail
    /// of stderr, for the failure sentence, and the endpoint git named.
    sink: Arc<Sink>,
    /// Exit status, cached: `try_wait` reaps the child, and the answer cannot
    /// change once it is `Some`.
    exit: Option<ExitStatus>,
    cancelled: bool,
    running: bool,
}

impl Sync {
    /// Spawn the job. Returns an error only when the process cannot be spawned.
    ///
    /// A remote or branch that starts with `-` (or an empty one) is refused
    /// here rather than passed to git: `git push --force origin --upload-pack=…`
    /// is argv, not a shell, but it is still an option the user did not ask
    /// for.
    pub fn start(repo: &Repo, request: Request) -> Result<Self, io::Error> {
        validate(&request)?;

        let argv = request.argv();
        let args: Vec<&str> = argv.iter().map(String::as_str).collect();
        let mut command = repo.git().command(&args);
        // Nothing to type into: `BASE_ENV` already sets `GIT_TERMINAL_PROMPT=0`,
        // and a child that inherits our stdin could steal the terminal's input.
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command.spawn()?;

        // Pipes were requested above, so these cannot be `None`; if they ever
        // are, the child must not be left running.
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            return Err(io::Error::other("git produced no output pipes"));
        };

        let (tx, rx) = mpsc::channel();
        let sink = Arc::new(Sink::default());
        let readers = [
            read_stream(stdout, tx.clone(), Arc::clone(&sink), Stream::Stdout),
            read_stream(stderr, tx, Arc::clone(&sink), Stream::Stderr),
        ];

        Ok(Self {
            label: request.label(),
            request,
            child,
            events: rx,
            readers,
            sink,
            exit: None,
            cancelled: false,
            running: true,
        })
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn request(&self) -> &Request {
        &self.request
    }

    /// Drain everything that arrived since the last call. Never blocks.
    ///
    /// Once `Finished`/`Cancelled` has been returned, `poll` returns nothing:
    /// the job is over and later output (git shutting down, a pipe closing) is
    /// noise.
    pub fn poll(&mut self) -> Vec<Event> {
        if !self.running {
            return Vec::new();
        }

        // `try_wait` reaps the child, so cache it: the status cannot change.
        if self.exit.is_none() {
            self.exit = self.child.try_wait().ok().flatten();
        }
        if self.cancelled {
            // Best effort: the SIGKILL in `cancel` has almost certainly landed,
            // but a process stuck in uninterruptible sleep must not block the
            // render loop here.
            let _ = self.child.try_wait();
        }

        // Both readers must be done before the verdict is built: they are what
        // carries the last stderr lines the sentence is made of. Their events
        // are already queued at that point, so drain first, then append.
        let readers_done = self.readers.iter().all(JoinHandle::is_finished);
        let terminal = if self.cancelled {
            Some(Event::Cancelled)
        } else if self.exit.is_some() && readers_done {
            self.exit.map(|status| self.finish(status))
        } else {
            None
        };

        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            let is_terminal = matches!(event, Event::Finished(_) | Event::Cancelled);
            events.push(event);
            if is_terminal {
                self.running = false;
                return events;
            }
        }

        if let Some(event) = terminal {
            events.push(event);
            self.running = false;
        }
        events
    }

    /// `true` until `Finished`/`Cancelled` has been delivered by `poll`.
    pub fn running(&self) -> bool {
        self.running
    }

    /// Kill the child (SIGKILL, since a hung network read ignores SIGTERM for
    /// seconds) and mark the job cancelled. Idempotent.
    pub fn cancel(&mut self) {
        if !self.running || self.cancelled {
            return;
        }
        self.cancelled = true;
        // `Child::kill` is SIGKILL on unix. There is nothing to flush: git
        // writes refs through lock files it renames into place, so a half-done
        // fetch leaves the repository exactly as it was.
        let _ = self.child.kill();
    }

    /// Kill a still-running child on quit, so its reader threads see EOF and
    /// do not linger with the pipes open after the app is gone.
    fn stop(&mut self) {
        if !self.cancelled {
            let _ = self.child.kill();
            self.cancelled = true;
        }
        self.running = false;
    }

    /// Wait for termination up to `timeout`, draining events; used by tests and
    /// by headless `--frame` replay so the printed frame shows the result.
    pub fn wait(&mut self, timeout: Duration) -> Vec<Event> {
        let deadline = Instant::now() + timeout;
        let mut events = Vec::new();

        loop {
            events.extend(self.poll());
            if !self.running {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            std::thread::sleep(WAIT_TICK.min(deadline - now));
        }

        events
    }

    /// Turn an exit status into the terminal event.
    fn finish(&self, status: ExitStatus) -> Event {
        let stderr = lock(&self.sink.stderr).clone();
        let endpoint = lock(&self.sink.endpoint).clone();

        if status.success() {
            let base = match self.request.kind {
                Kind::Fetch => "fetch finished",
                Kind::Pull => "pulled",
                Kind::Push => "pushed",
            };
            // "pushed → To /tmp/x.git" names the endpoint the user cares about
            // without repeating git's own output into the job log.
            let sentence = match endpoint {
                Some(endpoint) => format!("{base} → {endpoint}"),
                None => base.to_owned(),
            };
            return Event::Finished(Ok(sentence));
        }

        Event::Finished(Err(self.failure(&stderr, status)))
    }

    /// The `Err` sentence: the label, then git's own explanation.
    fn failure(&self, stderr: &[String], status: ExitStatus) -> String {
        // Last three non-empty lines, in the order git printed them: the reason
        // is at the end, the noise ("hint: …") follows it.
        let mut kept: Vec<&str> = stderr
            .iter()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
            .collect();
        let mut tail = kept.split_off(kept.len().saturating_sub(3));

        // …except for a rejected push: git prints the rejection first and then a
        // page of `hint:` lines that can easily push it out of the last three,
        // leaving the user with "See the 'Note about fast-forwards'" and no
        // reason. The rejection is the sentence that matters, so it leads.
        let rejection = kept
            .iter()
            .copied()
            .find(|line| line.to_lowercase().contains("rejected"));
        if let Some(line) = rejection
            && !tail
                .iter()
                .any(|other| other.to_lowercase().contains("rejected"))
        {
            let mut chosen = vec![line];
            chosen.extend(tail.iter().rev().take(2).rev().copied());
            chosen.dedup();
            tail = chosen;
        }

        let detail = if tail.is_empty() {
            match status.code() {
                Some(code) => format!("git exited with status {code}"),
                None => "git was killed by a signal".to_owned(),
            }
        } else {
            tail.join("; ")
        };

        // Checked against every kept line, not only the tail: the credential
        // failure is often the *first* line of a longer explanation.
        if is_auth_failure(stderr) {
            format!("AUTH: {}: {detail}", self.label)
        } else {
            format!("{}: {detail}", self.label)
        }
    }
}

impl Drop for Sync {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Reject values that would arrive at git as an option instead of a name.
fn validate(request: &Request) -> Result<(), io::Error> {
    for (value, what) in [(&request.remote, "remote"), (&request.branch, "branch")] {
        let Some(value) = value else { continue };
        if value.is_empty() || value.starts_with('-') || value.contains(['\n', '\r', '\0']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a {what} name: {value:?}"),
            ));
        }
    }
    Ok(())
}

/// Which stream a line came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stream {
    Stdout,
    Stderr,
}

/// What the readers collect for the verdict, which the [`Event`] stream does
/// not carry.
#[derive(Debug, Default)]
struct Sink {
    /// Non-progress stderr lines, oldest first, capped at [`STDERR_KEEP`].
    stderr: Mutex<Vec<String>>,
    /// The first `To …` / `From …` line: the endpoint of the transfer.
    endpoint: Mutex<Option<String>>,
}

impl Sink {
    fn note(&self, text: &str, from: Stream) {
        if text.starts_with("To ") || text.starts_with("From ") {
            let mut endpoint = lock(&self.endpoint);
            if endpoint.is_none() {
                *endpoint = Some(text.to_owned());
            }
        }

        if from == Stream::Stderr {
            let mut lines = lock(&self.stderr);
            lines.push(text.to_owned());
            if lines.len() > STDERR_KEEP {
                lines.remove(0);
            }
        }
    }
}

/// A mutex whose content is still usable after a panicking writer.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

/// Read one of the child's streams on its own thread until EOF.
///
/// `BufReader` is used without `lines()`: progress updates are separated by
/// `\r` and only the last one is followed by `\n`, so splitting on both is what
/// makes progress visible while it happens instead of after the transfer ends.
fn read_stream<R: Read + Send + 'static>(
    stream: R,
    tx: Sender<Event>,
    sink: Arc<Sink>,
    from: Stream,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name(format!("git-diff-sync-{from:?}"))
        .spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut line: Vec<u8> = Vec::new();
            let mut last_progress: Option<String> = None;

            loop {
                let used = {
                    let buf = match reader.fill_buf() {
                        Ok(buf) => buf,
                        Err(_) => break,
                    };
                    if buf.is_empty() {
                        break; // EOF
                    }

                    let mut start = 0;
                    for (index, byte) in buf.iter().enumerate() {
                        if *byte == b'\n' || *byte == b'\r' {
                            line.extend_from_slice(&buf[start..index]);
                            start = index + 1;
                            let text = String::from_utf8_lossy(&line).into_owned();
                            line.clear();
                            if !emit(text, &tx, &sink, from, &mut last_progress) {
                                return; // the job was dropped
                            }
                        }
                    }
                    line.extend_from_slice(&buf[start..]);
                    buf.len()
                };
                reader.consume(used);
            }

            // git may end on a partial line (no trailing newline at EOF).
            if !line.is_empty() {
                let text = String::from_utf8_lossy(&line).into_owned();
                emit(text, &tx, &sink, from, &mut last_progress);
            }
        })
        // A thread that cannot be spawned (resource exhaustion) leaves the job
        // with no events at all: `poll` then never sees the readers finish, so
        // the caller keeps seeing `running`. There is nothing better to do than
        // to let the process outlive us; `Sync` is still cancellable.
        .unwrap_or_else(|_| std::thread::spawn(|| {}))
}

/// Classify one raw line, remember what the verdict needs, and send it on.
///
/// Returns `false` when the receiving end is gone, which is the signal to stop
/// reading.
fn emit(
    raw: String,
    tx: &Sender<Event>,
    sink: &Sink,
    from: Stream,
    last_progress: &mut Option<String>,
) -> bool {
    let Some(event) = classify(&raw) else {
        return true;
    };

    match &event {
        Event::Progress(text) => {
            // git repaints the same percentage several times per second when
            // the transfer is slow; identical repaints carry no information.
            if last_progress.as_deref() == Some(text.as_str()) {
                return true;
            }
            *last_progress = Some(text.clone());
        }
        Event::Message(text) => sink.note(text, from),
        Event::Finished(_) | Event::Cancelled => {}
    }

    tx.send(event).is_ok()
}

/// Progress lines are on stderr, using `\r` for in-place updates. Split and
/// classify one already-split line (no `\r`, no trailing newline).
pub fn classify(line: &str) -> Option<Event> {
    let line = line.trim_end_matches(['\r', '\n']).trim();
    if line.is_empty() {
        return None;
    }

    // `remote: …` is the other end talking: its progress, its hook output, its
    // errors. It is not the local transfer's state, so it is a message — with
    // the prefix stripped, since the transport is an implementation detail.
    // (`remote:` without the space is what a `remote: \r` progress wipe leaves
    // behind; it carries nothing.)
    if let Some(rest) = line.strip_prefix("remote:") {
        let rest = rest.trim();
        if rest.is_empty() {
            return None;
        }
        return Some(Event::Message(rest.to_owned()));
    }

    if let Some(text) = progress(line) {
        return Some(Event::Progress(text));
    }

    Some(Event::Message(line.to_owned()))
}

/// "Receiving objects:  42% (42/100), 1.20 MiB | 900.00 KiB/s" -> Some("receiving objects 42%")
///
/// The percentage is the only part of the line the UI uses; counts, byte sizes
/// and rates are dropped, and the phase is lower-cased so it reads as a status
/// sentence rather than a git internal.
pub fn progress(line: &str) -> Option<String> {
    let line = line.trim();
    let (phase, rest) = line.split_once(':')?;
    let phase = phase.trim().to_ascii_lowercase();
    if !PHASES.contains(&phase.as_str()) {
        return None;
    }

    // " 42% (42/100), …" — the leading space is part of git's column alignment.
    let (digits, _) = rest.trim_start().split_once('%')?;
    let percent: u8 = digits.trim().parse().ok()?;
    if percent > 100 {
        return None;
    }

    Some(format!("{phase} {percent}%"))
}

/// The phases git reports as `<phase>: <pct>% (done/total)`. Anything else that
/// happens to contain a colon ("fatal: …", "hint: …") is not progress.
const PHASES: [&str; 7] = [
    "counting objects",
    "compressing objects",
    "enumerating objects",
    "receiving objects",
    "resolving deltas",
    "unpacking objects",
    "writing objects",
];

/// Run a request attached to the real terminal.
///
/// The UI cannot answer "Password for 'https://…':" — the child would block on a
/// tty it does not own. So the TUI suspends, drops the alternate screen, and this
/// runs git with inherited stdio: git prompts, the user types, the shell gets the
/// echo, and the UI comes back with the last line of output.
///
/// `GIT_TERMINAL_PROMPT` is deliberately NOT set to 0 here (unlike `exec::BASE_ENV`):
/// prompting is the entire point of this path.
pub fn run_attached(repo: &Repo, request: &Request) -> Result<String, String> {
    let argv = request.argv();
    let args: Vec<&str> = argv.iter().map(String::as_str).collect();
    let mut command = repo.git().command(&args);
    command.env_remove("GIT_TERMINAL_PROMPT");
    command.stdin(std::process::Stdio::inherit());
    command.stdout(std::process::Stdio::inherit());
    command.stderr(std::process::Stdio::inherit());

    let status = command
        .status()
        .map_err(|err| format!("could not run git: {err}"))?;
    if status.success() {
        Ok(request.label())
    } else {
        match status.code() {
            Some(code) => Err(format!("git {} exited with {code}", request.kind.verb())),
            None => Err(format!("git {} was killed", request.kind.verb())),
        }
    }
}

/// True when git's output says a human must authenticate.
fn is_auth_failure(lines: &[String]) -> bool {
    lines.iter().any(|line| {
        let lower = line.to_lowercase();
        AUTH_HINTS.iter().any(|hint| lower.contains(hint))
    })
}
