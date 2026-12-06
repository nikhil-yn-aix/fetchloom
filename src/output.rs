//! what fetchloom prints. stdout carries the answer and nothing else, stderr carries the story.

mod ask;
mod fit;
mod help;
mod json;
mod picker;
mod progress;
mod raw;
#[cfg(test)]
pub(crate) mod screen;
mod style;
mod warning;

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anstyle::Style as Paint;
use indicatif::{MultiProgress, ProgressDrawTarget};
use serde::Serialize;

#[cfg(test)]
use ask::{Edit, answer, masked};
use ask::{echo, key, typed_line};
use help::stdout;
#[cfg(test)]
use help::write_answer;
pub(crate) use help::{help, help_text, pinned_title, wrap_help};
#[cfg(test)]
use json::Pieces;
use json::encoded;
pub(crate) use picker::lead as picker_lead;
pub(crate) use progress::{Bar, Begun, Setup, Ticker, Wait};
pub(crate) use style::Tone;
pub(crate) use style::{ColorChoice, Style};
pub(crate) use warning::Warning;

use crate::error::Error;
use crate::units;
use crate::work::Counts;

/// how much of the story to tell, from `-q` to `-vv`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    Quiet,
    Normal,
    Verbose,
    Debug,
}

/// what interrupts a run: ctrl-c at a terminal, or the SIGTERM a scheduler sends a job it ends.
/// a second of either quits at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Interrupt {
    CtrlC,
    Terminate,
}

/// the one writer to the terminal, so lines, bars and questions never trample each other.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a separate yes or no the run was given"
)]
pub(crate) struct Output {
    style: Style,
    level: Level,
    json: bool,
    bars: Option<MultiProgress>,
    /// lines told while a person answers a question, written once the answer is in. every line goes
    /// out while holding this lock, so a first ctrl-c that takes it keeps all other lines back.
    held: Arc<Mutex<Option<Vec<String>>>>,
    /// taken while a question waits, so two never share the terminal.
    question: Mutex<()>,
    /// set when a question's read ended with ctrl-c, either the key or a signal from another
    /// process such as `kill -INT`. the signal cuts the read short and reads as that key. it can
    /// end the question before its stop is heard, and that stop then tells no `Stopping` line,
    /// since the question says what it cancelled.
    cut: AtomicBool,
    warnings: Mutex<Vec<Warned>>,
    failed: Mutex<Option<Error>>,
    /// off with `FETCHLOOM_NO_HINTS=1`, for people who know the next step already.
    hints: bool,
    /// whether plain progress lines still go to stderr beside `--json`, as `--progress` asks.
    progress: bool,
    /// whether `--locked` asked the run to leave data.lock as it is, so no fix may change it.
    locked: AtomicBool,
    /// set at the first ctrl-c, so every bar says the run is stopping.
    stopping: Arc<AtomicBool>,
    /// whether the interrupt heard last was a SIGTERM from a scheduler, so its lines say what a
    /// second SIGTERM does rather than ctrl-c.
    terminated: AtomicBool,
    /// the interrupt whose `Stopping` was told first, which the stop it asked names.
    stopped_by: std::sync::OnceLock<Interrupt>,
    /// whether report rows on stdout take color, which stdout decides apart from stderr.
    report_color: bool,
    /// whether the `--json` document is indented for a person at a terminal. a program reading a
    /// pipe gets it on one line.
    indented: bool,
    /// every bar made, so a first ctrl-c redraws each at once to say it is stopping.
    drawn: Mutex<Vec<indicatif::WeakProgressBar>>,
    /// how long work that is usually quick goes untold at a terminal.
    untold: Duration,
    /// how long a batch runs before its first plain line. none when a test turns off what only
    /// the machine's speed decides: those lines, and a slow disk's time in a download's closing line.
    moment: Option<Duration>,
    /// the last closing line, such as `Added iris`, and whether a finishing ctrl-c came after it.
    /// a terminal drops what it had not yet shown at a ctrl-c, so the line is told again at the end.
    closing: Mutex<(Option<String>, bool)>,
    /// what this run said once, by key. a line many paths reach, such as each open of the cache,
    /// is said only the first time.
    once: Mutex<std::collections::HashSet<String>>,
    /// lines told only once another line follows, such as a dry run's `Would start`. a run that
    /// fails first never says them.
    pending: Mutex<Vec<String>>,
    /// every line told, in the order it went out, for tests.
    #[cfg(test)]
    said: Mutex<Vec<String>>,
    /// the verb and what of each [`Output::lasting`] made, in order, for tests.
    #[cfg(test)]
    lasted: Mutex<Vec<String>>,
    /// reads the width of the terminal stderr goes to as each line is told, so a terminal resized
    /// during a run gets lines as wide as it is now. a line wraps between words at that width.
    /// none for a pipe, a file or a coding agent.
    columns: Option<Width>,
    /// reads the width of stdout where a person reads both streams at a terminal. a report's row
    /// wraps between words at that width, as a story line does. none where a script reads stdout.
    answer_columns: Option<Width>,
    /// the words withheld from the commands that rows on stdout name, so every row of the run
    /// gives one name one placeholder, said once.
    withheld: Mutex<crate::suggested::Withheld>,
    /// when the command started: an import's bars wait until it has lasted [`Output::untold`].
    started: Instant,
    /// an import's bars waiting for that moment. each joins the terminal's bars at its time,
    /// where bars draw.
    joining: Option<Arc<progress::Joining>>,
}

/// the output while a first ctrl-c is decided and told, from [`Output::alone`]. every other line
/// waits until it is dropped, so a line told by work that sees the stop never comes first.
pub(crate) struct Alone<'a> {
    output: &'a Output,
    held: MutexGuard<'a, Option<Vec<String>>>,
}

impl Alone<'_> {
    /// says that a first ctrl-c or SIGTERM was heard, and what a second one does. from then on,
    /// every bar says it is stopping.
    pub(crate) fn stopping(&mut self) {
        let output = self.output;
        output.stopping.store(true, Ordering::Relaxed);
        let by = if output.terminated.load(Ordering::Relaxed) {
            Interrupt::Terminate
        } else {
            Interrupt::CtrlC
        };
        let _ = output.stopped_by.set(by);
        // a question waiting for its answer, or one this signal cut short already, ends at once
        // and says what it cancelled, so no `Stopping` line comes before that
        let cut = output.cut.swap(false, Ordering::Relaxed);
        if self.held.is_none() && !cut {
            self.heard("Stopping", &format!("({})", output.again(true)));
        }
        // each bar says so now, not at its next tick, which a busy machine can put off
        let drawn = output
            .drawn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for bar in drawn.iter().filter_map(indicatif::WeakProgressBar::upgrade) {
            bar.tick();
        }
    }

    /// says that a first ctrl-c or SIGTERM came once the run marked its work as finishing, so it
    /// finishes, and what a second one does. a closing line told before it is told again later.
    pub(crate) fn finishing(&mut self) {
        {
            let mut closing = self
                .output
                .closing
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            closing.1 = closing.0.is_some();
        }
        let again = self.output.again(false);
        self.heard("Finishing", &format!("what it started ({again})"));
    }

    /// says that a first ctrl-c or SIGTERM came once every byte of `count` downloads was in and
    /// the disk only keeps them. the run finishes rather than download them again next time.
    pub(crate) fn finishing_downloads(&mut self, count: usize) {
        let which = if count == 1 {
            "the download is"
        } else {
            "the downloads are"
        };
        let again = self.output.again(false);
        self.heard("Finishing", &format!("({which} complete; {again})"));
    }

    /// a line told as a ctrl-c is heard, which clears what the terminal echoed of it. a question
    /// waiting for its answer keeps it with the lines it holds.
    fn heard(&mut self, verb: &str, text: &str) {
        let output = self.output;
        if output.tells(Level::Normal) {
            let line = output.prepared(&output.over_echo(&verb_line(
                verb,
                text,
                Tone::Warn,
                output.style.color,
            )));
            match self.held.as_mut() {
                Some(waiting) => waiting.push(line),
                None => output.write_lines(&[line]),
            }
        }
    }
}

/// work told once it lasts, as [`Output::lasting`] makes it, until dropped.
pub(crate) struct Lasting {
    setup: Setup,
    ticker: Ticker,
}

impl Lasting {
    /// whether the work's plain lines already said what it does. a step that says it first then
    /// tells only its time on its live line.
    pub(crate) fn begun(&self) -> Begun {
        self.ticker.begun().naming(self.setup.told())
    }
}

/// the document `--json` prints, described in the JSON reference.
#[derive(Serialize)]
struct Document<'a, T> {
    schema: u32,
    /// none when no command ran, as for `--version` or a command line that could not be read.
    command: Option<&'a str>,
    status: &'static str,
    result: Option<DocumentResult<'a, T>>,
    warnings: Vec<Warned>,
    errors: Vec<Problem<'a>>,
    work: WorkDone,
}

#[derive(Serialize)]
#[serde(untagged)]
enum DocumentResult<'a, T> {
    Complete(&'a T),
    Partial(&'a serde_json::Value),
}

/// a warning as `--json` lists it: its kind, what it says, the paths or names it is about, and
/// what to do, as an error's are.
#[derive(Clone, Debug, Serialize)]
struct Warned {
    kind: &'static str,
    message: String,
    details: Vec<String>,
    help: Option<String>,
}

impl Warned {
    /// the warning as one sentence, as a person reads it.
    #[cfg(test)]
    fn said(&self) -> String {
        match &self.help {
            Some(help) => format!("{}; {help}", self.message),
            None => self.message.clone(),
        }
    }
}

#[derive(Serialize)]
struct Problem<'a> {
    kind: &'static str,
    message: &'a str,
    details: &'a [String],
    help: Option<&'a str>,
    /// the command `help` names, ready to run, for a script or an agent to act on.
    fix: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failures: Option<&'a [crate::error::FileFailure]>,
}

/// a quoted command fetchloom takes whole, as cli reads it: whether a script may run it with no
/// person to ask, and whether it may write data.lock.
pub(crate) struct Runnable {
    pub(crate) harmless: bool,
    pub(crate) changes_lock: bool,
}

/// the first `fetchloom` command quoted in `help`, without its backticks, when a script may run it
/// as the next step. json-output.md's `errors[].fix` lists what never is: an example, a guess, a
/// person's choice, one of the ways offered with `or`, a write to data.lock under `locked`, and a
/// command this run did not write itself, as `written` tells. that covers a command a name from
/// a project file or a server spells out between backticks, and the command that failed, given
/// back.
fn fix(
    help: &str,
    locked: bool,
    judge: fn(&str) -> Option<Runnable>,
    written: fn(&str) -> bool,
) -> Option<&str> {
    // a command after `then` or `and run` comes after a step the person takes first
    const NOT_A_FIX: [&str; 9] = [
        "as in",
        "such as",
        "for example",
        "e.g.",
        "did you mean",
        "own terminal, run",
        "and run",
        "then run",
        " then",
    ];
    let mut before = String::new();
    let mut offset = 0;
    for (index, part) in help.split('`').enumerate() {
        let at = offset;
        offset += part.len() + 1;
        if index % 2 == 0 {
            before.push_str(part);
            continue;
        }
        let lead = before
            .trim_end_matches([' ', ':', ','])
            .to_ascii_lowercase();
        let example = NOT_A_FIX.iter().any(|marker| lead.ends_with(marker));
        if !example
            && part.starts_with("fetchloom ")
            && !part.contains(['<', '>'])
            && let Some(runnable) = judge(part)
        {
            if !runnable.harmless || !written(part) {
                return None;
            }
            if !locked || !runnable.changes_lock {
                return (!offers_choice(help, at)).then_some(part);
            }
        }
        before.push_str(part);
    }
    None
}

/// whether the clause of `help` holding the quoted command at byte `at` offers a choice of ways.
/// that is an `or` after a comma, at the clause's start, or between two quoted commands. a clause
/// ends at `.`, `:`, `;` or `?`, so an `or` in a reason before it, as in "was refused, or has no
/// access", offers none.
fn offers_choice(help: &str, at: usize) -> bool {
    const ENDS: [&str; 4] = [". ", ": ", "; ", "? "];
    // what backticks quote is blanked, byte for byte, so only the prose is read
    let mut prose = String::with_capacity(help.len());
    let mut quoted = false;
    for c in help.chars() {
        if c == '`' {
            quoted = !quoted;
            prose.push(c);
        } else if quoted {
            prose.extend(std::iter::repeat_n('_', c.len_utf8()));
        } else {
            prose.push(c);
        }
    }
    let start = ENDS
        .iter()
        .filter_map(|end| prose[..at].rfind(end).map(|found| found + end.len()))
        .max()
        .unwrap_or(0);
    let end = ENDS
        .iter()
        .filter_map(|end| prose[at..].find(end).map(|found| at + found))
        .min()
        .unwrap_or(prose.len());
    let clause = &prose[start..end];
    clause.contains(", or ") || clause.starts_with("or ") || clause.contains("` or `")
}

#[derive(Serialize)]
struct WorkDone {
    #[serde(flatten)]
    counts: Counts,
    elapsed_ms: u64,
}

/// how many bytes of report rows [`Output::report_all`] gathers before it writes them.
const ROWS_AT_ONCE: usize = 64 << 10;

/// the widest a list of datasets lets its reference column grow. a longer reference runs past it
/// on its own row, so one long name does not push every other title and fact off the terminal.
pub(crate) const REFERENCE_COLUMN: usize = 48;

impl Output {
    /// `logs` says debug logs share stderr, which bars would garble.
    pub(crate) fn new(style: Style, level: Level, json: bool, logs: bool) -> Output {
        let unread = style::load_palette();
        // indicatif colors through the console crate, which decides on its own unless told
        console::set_colors_enabled_stderr(style.color);
        // a screen reader reads every redraw again, so accessible output tells progress in lines
        let bars =
            (style.interactive && !style.accessible && !json && !logs && level >= Level::Normal)
                .then(|| MultiProgress::with_draw_target(progress::terminal()));
        let joining = bars.as_ref().map(|_| Arc::default());
        let output = Output {
            style,
            level,
            json,
            bars,
            held: Arc::default(),
            question: Mutex::new(()),
            cut: AtomicBool::new(false),
            warnings: Mutex::new(Vec::new()),
            withheld: Mutex::new(crate::suggested::Withheld::default()),
            failed: Mutex::new(None),
            hints: true,
            progress: false,
            locked: AtomicBool::new(false),
            stopping: Arc::default(),
            terminated: AtomicBool::new(false),
            stopped_by: std::sync::OnceLock::new(),
            report_color: Style::stdout_colored(),
            indented: std::io::stdout().is_terminal(),
            drawn: Mutex::new(Vec::new()),
            untold: progress::UNTOLD,
            moment: progress::moment(),
            closing: Mutex::new((None, false)),
            once: Mutex::default(),
            pending: Mutex::default(),
            #[cfg(test)]
            said: Mutex::new(Vec::new()),
            #[cfg(test)]
            lasted: Mutex::new(Vec::new()),
            columns: None,
            answer_columns: style.watched.then_some(stdout_columns as Width),
            started: Instant::now(),
            joining,
        };
        if !unread.is_empty() {
            output.warn_with(
                Warning::SettingsColorsUnread,
                &format!(
                    "FETCHLOOM_COLORS: kept the default for {}",
                    unread.join(", ")
                ),
                "entries look like done=green, work=214 or accent=#d787ff",
            );
        }
        output
    }

    /// records that this run says what `key` names. a line many paths reach is said only once, so
    /// this returns whether the run had not said it yet.
    pub(crate) fn once(&self, key: &str) -> bool {
        self.once
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.to_owned())
    }

    /// whether this run said what `key` names, as [`Output::once`] records it.
    pub(crate) fn said_once(&self, key: &str) -> bool {
        self.once
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(key)
    }

    /// [`Output::step`] told only once another line follows, and just before that line. a run
    /// that fails first never says it.
    pub(crate) fn step_before_next(&self, verb: &str, text: &str) {
        if self.tells(Level::Normal) {
            let line = verb_line(verb, text, verb_color(verb), self.style.color);
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(line);
        }
    }

    /// a finished step: a right-aligned verb, then the facts.
    pub(crate) fn step(&self, verb: &str, text: &str) {
        if self.tells(Level::Normal) {
            self.line(&verb_line(verb, text, verb_color(verb), self.style.color));
        }
    }

    /// a step in `tone`. the caller picks it where the verb alone would read wrong: a step still
    /// running is work, and one that discards a person's own bytes asks for attention.
    pub(crate) fn step_in(&self, verb: &str, text: &str, tone: Tone) {
        if self.tells(Level::Normal) {
            self.line(&verb_line(verb, text, tone, self.style.color));
        }
    }

    /// says at once that the work `verb` and `what` name begins, as a step still running. it says
    /// nothing if the plain lines of the work `begun` belongs to said so first.
    pub(crate) fn beginning(&self, begun: &Begun, verb: &str, what: &str) {
        if self.tells(Level::Normal) && begun.first() {
            self.step_in(verb, what, Tone::Work);
        }
    }

    /// a fact a report states, as `Cache` or `Machine` start: its label bold in the verb column,
    /// in no tone, since it is neither work nor its end.
    pub(crate) fn label(&self, label: &str, text: &str) {
        if self.tells(Level::Normal) {
            let bold = paint(self.style.color, Paint::new().bold());
            let shown = subject(&plain(text), self.style.color);
            self.line(&format!("{bold}{label:>11}{bold:#} {shown}"));
        }
    }

    /// a difference found, in the same rhythm as steps but in the color of its kind.
    pub(crate) fn mark(&self, verb: &str, text: &str) {
        if self.tells(Level::Normal) {
            self.line(&verb_line(verb, text, difference(verb), self.style.color));
        }
    }

    /// detail for `-v`: where things are, which method was used, full hashes.
    pub(crate) fn detail(&self, text: &str) {
        if self.tells(Level::Verbose) {
            self.dim_line(text);
        }
    }

    /// one of the things a step brought, listed dim under it, such as a file `get` fetched.
    pub(crate) fn item(&self, text: &str) {
        if self.tells(Level::Normal) {
            self.dim_line(text);
        }
    }

    /// a dim line under the steps that needs nothing done, such as an account nobody signed in to.
    fn dim_line(&self, text: &str) {
        let dim = paint(self.style.color, Paint::new().dimmed());
        self.line(&format!("{:>11} {dim}{}{dim:#}", "", plain(text)));
    }

    /// a step that matters little, all dimmed, with its verb in the verb column.
    pub(crate) fn faint_step(&self, verb: &str, text: &str) {
        if self.tells(Level::Normal) {
            let dim = paint(self.style.color, Paint::new().dimmed());
            self.line(&format!("{dim}{verb:>11} {}{dim:#}", plain(text)));
        }
    }

    /// [`Output::warned`] under another name.
    #[cfg(test)]
    pub(crate) fn told(&self) -> Vec<String> {
        self.warned()
    }

    /// a warning of `kind`, which `--json` names so a script can tell it from the others.
    pub(crate) fn warn(&self, kind: Warning, text: &str) {
        self.warn_detailed(kind, text, None, std::iter::empty::<&str>());
    }

    /// a warning and what to do about it. the help goes on a line of its own, as an error's does,
    /// so neither runs long. `--json` gives the help a field of its own.
    pub(crate) fn warn_with(&self, kind: Warning, text: &str, help: &str) {
        self.warn_detailed(kind, text, Some(help), std::iter::empty::<&str>());
    }

    /// a warning with the paths or names it is about. `--json` lists them in its `details`; a
    /// person reads them, if at all, in the lines its caller tells under it.
    pub(crate) fn warn_detailed(
        &self,
        kind: Warning,
        text: &str,
        help: Option<&str>,
        details: impl IntoIterator<Item = impl std::fmt::Display>,
    ) {
        // a name no command here can hold safely gets one placeholder in the message, its details
        // and its help, and is told once on a line of its own
        let details: Vec<String> = details
            .into_iter()
            .map(|detail| detail.to_string())
            .collect();
        let mut texts: Vec<&str> = vec![text];
        texts.extend(help);
        texts.extend(details.iter().map(String::as_str));
        let mut withheld = crate::suggested::Withheld::default();
        let mut named = Vec::new();
        let mut place = |part: &str| {
            let (shown, lines) = withheld.place(part, &texts);
            named.extend(lines);
            shown.into_owned()
        };
        let text = place(text);
        let help = help.map(&mut place);
        let details: Vec<String> = details.iter().map(|detail| place(detail)).collect();
        let text = text.as_str();
        self.warnings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Warned {
                kind: kind.name(),
                message: text.to_owned(),
                details: details.into_iter().chain(named.iter().cloned()).collect(),
                help: help.clone(),
            });
        // a warning is about the data, as a kept edit is, so -q keeps it as it keeps errors
        if self.tells(Level::Quiet) {
            let yellow = toned(self.style.color, Tone::Warn);
            let said = accented(&plain(text), Paint::new(), self.style.color);
            let mut told = format!("{yellow}warning:{yellow:#} {said}");
            for line in &named {
                let _ = write!(told, "\n  {}", plain(line));
            }
            if let Some(help) = help {
                let _ = write!(told, "\n{}", help_line(&help, self.style.color));
            }
            self.line(&told);
        }
    }

    /// every line told so far, for tests.
    #[cfg(test)]
    pub(crate) fn said(&self) -> Vec<String> {
        self.said
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// the verb and what of each [`Output::lasting`] made so far, for tests.
    #[cfg(test)]
    pub(crate) fn lasted(&self) -> Vec<String> {
        self.lasted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// for tests elsewhere: an output whose bars draw on `screen`, as a terminal's would, and
    /// which tells lasting work at once.
    #[cfg(test)]
    pub(crate) fn on_screen(screen: impl indicatif::TermLike + 'static) -> Output {
        let style = Style {
            color: false,
            unicode: false,
            interactive: false,
            watched: false,
            links: false,
            accessible: false,
        };
        let mut output = Output::new(style, Level::Normal, false, false);
        output.bars = Some(MultiProgress::with_draw_target(
            ProgressDrawTarget::term_like(Box::new(screen)),
        ));
        output.joining = Some(Arc::default());
        output.untold = Duration::ZERO;
        output
    }

    /// for tests elsewhere: [`Output::on_screen`], whose lasting work and import bars wait `moment`
    /// before they show.
    #[cfg(test)]
    pub(crate) fn on_screen_after(
        screen: impl indicatif::TermLike + 'static,
        moment: Duration,
    ) -> Output {
        let mut output = Output::on_screen(screen);
        output.untold = moment;
        output
    }

    /// the warnings told so far, each as a person reads it, for tests.
    #[cfg(test)]
    pub(crate) fn warned(&self) -> Vec<String> {
        self.warnings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(Warned::said)
            .collect()
    }

    /// the closing line of a run that worked.
    pub(crate) fn done(&self, verb: &str, text: &str) {
        if self.tells(Level::Normal) {
            let line = verb_line(verb, text, Tone::Done, self.style.color);
            self.closing
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .0 = Some(line.clone());
            self.line(&line);
        }
    }

    /// tells the closing line once more when a ctrl-c that let the run finish came after it,
    /// since the terminal may have dropped it then.
    pub(crate) fn retell(&self) {
        let closing = self
            .closing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let (Some(line), true) = closing {
            self.line(&line);
        }
    }

    /// wraps each line told on stderr between words at the width `columns` reads as it is told,
    /// that of the terminal it goes to, so the terminal never wraps one inside a word.
    pub(crate) fn fitted(mut self, columns: Option<Width>) -> Self {
        self.columns = columns;
        self
    }

    /// the width a line told now wraps at, as [`Output::fitted`] reads it.
    fn columns(&self) -> Option<usize> {
        self.columns.and_then(|read| read())
    }

    pub(crate) fn without_hints(mut self, off: bool) -> Self {
        self.hints = !off;
        self
    }

    /// keeps the plain progress lines on stderr under `--json`, as `--progress` asks. a script that
    /// reads the one document still shows a person how a long run goes.
    pub(crate) fn with_progress(mut self, on: bool) -> Self {
        self.progress = on;
        self
    }

    /// counts an import's moment from `started`, when the command started.
    pub(crate) fn started_at(mut self, started: Instant) -> Self {
        self.started = started;
        self
    }

    /// marks the run as one asked to leave data.lock as it is, as `--locked` asks, so `--json`
    /// offers no fix that would change it.
    pub(crate) fn leave_lock(&self) {
        self.locked.store(true, Ordering::Relaxed);
    }

    pub(crate) fn hint(&self, text: &str) {
        if self.shows_hints() {
            let (text, named) = crate::suggested::withheld(text);
            self.line(&hint_line(&text, self.style.color));
            for line in named {
                self.line(&format!("        {}", plain(&line)));
            }
        }
    }

    /// [`Output::hint`] told only once another line follows, queued after the lines
    /// [`Output::step_before_next`] already holds.
    pub(crate) fn hint_before_next(&self, text: &str) {
        if self.shows_hints() {
            let line = hint_line(text, self.style.color);
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(line);
        }
    }

    /// whether a hint would print, so work done only to find one can be skipped.
    pub(crate) fn shows_hints(&self) -> bool {
        self.hints && self.tells(Level::Normal)
    }

    /// whether [`Output::detail`] prints, as with `-v`.
    pub(crate) fn shows_details(&self) -> bool {
        self.tells(Level::Verbose)
    }

    /// whether [`Output::item`] prints: not with `-q` or `--json`.
    pub(crate) fn shows_items(&self) -> bool {
        self.tells(Level::Normal)
    }

    /// whether [`Output::step`] prints: not with `-q` or `--json`.
    pub(crate) fn shows_steps(&self) -> bool {
        self.tells(Level::Normal)
    }

    /// the step a person usually takes after a run that worked, such as committing data.lock.
    pub(crate) fn next(&self, text: &str) {
        if self.shows_next() {
            let dim = paint(self.style.color, Paint::new().dimmed());
            let (text, named) = crate::suggested::withheld(text);
            self.line(&format!(
                "  {dim}next: {}{dim:#}",
                accented(&plain(&text), dim, self.style.color)
            ));
            for line in named {
                self.line(&format!("        {dim}{}{dim:#}", plain(&line)));
            }
        }
    }

    /// whether [`Output::next`] prints: only to a person at a terminal, never with `-q` or
    /// `--json`, or when stdout goes to a pipe or a file.
    pub(crate) fn shows_next(&self) -> bool {
        self.hints && self.for_person()
    }

    /// whether a person reads both streams at a terminal, with the story on.
    fn for_person(&self) -> bool {
        self.style.watched && self.tells(Level::Normal)
    }

    /// free text from a source, such as a title, cut to fit one line of the story.
    pub(crate) fn clip(&self, text: &str, most: usize) -> String {
        units::clip(text, most, self.more())
    }

    /// what ends a text cut short: `…`, or `...` on a terminal that shows only ascii.
    pub(crate) fn more(&self) -> &'static str {
        self.style.more()
    }

    /// what parts the facts on a line: `·`, or `-` on a terminal that shows only ascii.
    pub(crate) fn dot(&self) -> &'static str {
        self.style.dot()
    }

    /// whether the terminal shows unicode symbols, not only ascii.
    pub(crate) fn draws_unicode(&self) -> bool {
        self.style.unicode
    }

    /// the arrow fetchloom writes between a value and the one that replaced it, as in `not set →
    /// 5`, or `->` where only ascii shows. a line takes it as it is made, since [`shown`] leaves
    /// alone an arrow inside a name, such as `x→y.csv` in a command a line suggests.
    pub(crate) fn arrow(&self) -> &'static str {
        if self.style.unicode { "\u{2192}" } else { "->" }
    }

    /// the width of the terminal a person watches the story on, or none for a pipe or a file.
    pub(crate) fn width(&self) -> Option<usize> {
        self.style
            .interactive
            .then(|| usize::from(console::Term::stderr().size().1))
    }

    /// the width of stdout when it is a terminal, or none when a script reads it.
    pub(crate) fn answer_width(&self) -> Option<usize> {
        self.answer_columns.and_then(|read| read())
    }

    /// one match of a search: what to type, padded to `pad`, then its padded title and dim facts.
    /// the facts go on a line of their own when `below`. a narrow terminal cuts the end, not the
    /// name.
    pub(crate) fn candidate(
        &self,
        typed: &str,
        pad: usize,
        title: &str,
        (facts, below): (&str, bool),
    ) {
        if !self.tells(Level::Normal) {
            return;
        }
        if below {
            self.candidate(typed, pad, title, ("", false));
            let dim = paint(self.style.color, Paint::new().dimmed());
            self.line(&format!("{:>11} {dim}{}{dim:#}", "", plain(facts)));
            return;
        }
        let color = self.style.color;
        let accent = paint(color, accent());
        let dim = paint(color, Paint::new().dimmed());
        let typed = plain(typed);
        let title = plain(title);
        let facts = plain(facts);
        let head = format!("{:>11} {accent}{typed:pad$}{accent:#}", "");
        let head_width = 12 + typed.chars().count().max(pad);
        let width = self.width().unwrap_or(usize::MAX);
        let mut line = if head_width > width {
            format!("    {accent}{typed}{accent:#}")
        } else {
            head
        };
        if head_width <= width {
            let room = width - head_width;
            let named = if title.is_empty() {
                String::new()
            } else {
                format!("  {title}")
            };
            let told = if facts.is_empty() {
                String::new()
            } else {
                format!("  {facts}")
            };
            let mut rest = format!("{named}{told}");
            if console::measure_text_width(&rest) > room {
                rest = console::truncate_str(&rest, room, self.style.more()).into_owned();
            }
            if rest.trim().chars().count() > 3 {
                let split = if rest.starts_with(&named) {
                    named.len()
                } else {
                    rest.len()
                };
                let (named, told) = rest.split_at(split);
                let _ = write!(line, "{named}{dim}{told}{dim:#}");
            }
        }
        self.line(line.trim_end());
    }

    /// one match of a search whose title has no room beside what to type, as a paper's on a
    /// narrow terminal. the title goes on a line of its own under it, then its dim facts, without
    /// the spaces that line sizes up in a column. `narrow` says some match's id has no room past
    /// the verb column. every match's id then starts near the edge, and what is under it just past.
    pub(crate) fn candidate_under(&self, typed: &str, title: &str, facts: &str, narrow: bool) {
        if !self.tells(Level::Normal) {
            return;
        }
        let under = if narrow {
            let accent = paint(self.style.color, accent());
            self.line(&format!("  {accent}{}{accent:#}", plain(typed)));
            "    ".to_owned()
        } else {
            self.candidate(typed, 0, "", ("", false));
            format!("{:>11} ", "")
        };
        if !title.is_empty() {
            self.line(&format!("{under}{}", plain(title)));
        }
        let facts = facts.trim_start();
        if !facts.is_empty() {
            let dim = paint(self.style.color, Paint::new().dimmed());
            self.line(&format!("{under}{dim}{}{dim:#}", plain(facts)));
        }
    }

    /// the answer on stdout, such as a path a script will read.
    pub(crate) fn answer(&self, text: &str) {
        if self.json {
            return;
        }
        let lines = self.answered(text);
        let written = stdout(|out| {
            for line in &lines {
                writeln!(out, "{line}")?;
            }
            Ok(())
        });
        if let Err(error) = written {
            self.failed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert(error);
        }
    }

    /// the lines an answer of `text` takes on stdout. a name no command here can hold safely is
    /// given its placeholder, the same one every row of the run gives it. the first row that
    /// shows it is followed by a line saying which name it stands for.
    fn answered(&self, text: &str) -> Vec<String> {
        let mut withheld = self.withheld.lock().unwrap_or_else(PoisonError::into_inner);
        let (shown, named) = withheld.place(text, &[]);
        std::iter::once(shown.into_owned())
            .chain(named.iter().map(|line| format!("        {line}")))
            .collect()
    }

    /// whether a person watches stderr, so a list there is read rather than logged twice.
    pub(crate) fn watched_story(&self) -> bool {
        self.style.interactive
    }

    /// whether stdout goes to a pipe or a file while a person watches stderr at a terminal, as in
    /// `fetchloom search iris | less`: what stderr tells then lands among what reads the pipe.
    pub(crate) fn pipes_answer(&self) -> bool {
        self.style.interactive && !self.style.watched
    }

    /// a dim remark for a person at a terminal, never for a script, such as which project a
    /// command found above the current folder.
    pub(crate) fn aside(&self, text: &str) {
        if self.for_person() {
            let dim = paint(self.style.color, Paint::new().dimmed());
            self.line(&format!("  {dim}{}{dim:#}", plain(text)));
        }
    }

    /// an answer the story already showed, printed only when a script reads stdout or `-q`
    /// hid the story.
    pub(crate) fn answer_untold(&self, text: &str) {
        if !self.for_person() {
            self.answer(text);
        }
    }

    /// a failure: the sentence, its supporting lines, and what to do next. a cancel the person
    /// chose, or a stop they asked for, is one line of what was cancelled or where it stopped.
    pub(crate) fn error(&self, error: &Error) {
        // what a step told before the next line would have led to never came
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        if !self.json {
            self.line(&failure_text(error, self.level, self.style.color));
        }
    }

    /// a bar for one download, hidden unless a person is watching the terminal.
    pub(crate) fn bar(&self, verb: &'static str, message: String) -> Bar {
        let Some(bars) = &self.bars else {
            return Bar::hidden();
        };
        let bar = Bar::add(
            bars,
            verb,
            message,
            (self.style.color, self.style.unicode),
            self.stopping.clone(),
        );
        self.remember(bar)
    }

    /// keeps `bar` among those a first ctrl-c redraws.
    fn remember(&self, bar: Bar) -> Bar {
        if let Some(weak) = bar.weak() {
            let mut drawn = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
            drawn.retain(|bar| bar.upgrade().is_some());
            drawn.push(weak);
        }
        bar
    }

    /// a bar for a step of work that usually ends in a moment, as an import's copying. it joins
    /// the terminal's bars once the command has lasted [`Output::untold`] since it started,
    /// whatever came before the step, or at once if that has passed. work that ends within the
    /// moment draws no frame. hidden unless a person is watching the terminal.
    pub(crate) fn short_bar(&self, verb: &'static str, message: String) -> Bar {
        let (Some(bars), Some(joining)) = (&self.bars, &self.joining) else {
            return self.bar(verb, message);
        };
        let due = self.started + self.untold;
        if due <= Instant::now() {
            return self.bar(verb, message);
        }
        let bar = joining.bar_at(
            bars,
            (verb, message),
            (self.style.color, self.style.unicode),
            self.stopping.clone(),
            due,
        );
        self.remember(bar)
    }

    /// a bar for one download of a batch whose own bar counts them all. it joins the terminal's
    /// bars once the download has lasted `after`, so a batch of quick files keeps one steady line
    /// instead of a bar per file that comes and goes many times a second. hidden unless a person
    /// is watching the terminal.
    pub(crate) fn bar_after(&self, verb: &'static str, message: String, after: Duration) -> Bar {
        let (Some(bars), Some(joining)) = (&self.bars, &self.joining) else {
            return self.bar(verb, message);
        };
        let bar = joining.bar_at(
            bars,
            (verb, message),
            (self.style.color, self.style.unicode),
            self.stopping.clone(),
            Instant::now() + after,
        );
        self.remember(bar)
    }

    /// when each bar waiting to join the terminal's is due, for tests.
    #[cfg(test)]
    pub(crate) fn bars_due(&self) -> Vec<Instant> {
        self.joining
            .as_ref()
            .map(|joining| joining.due())
            .unwrap_or_default()
    }

    /// [`Output::wait`] with a [`Output::short_bar`] for its bar. its plain lines, where no bar
    /// shows, are the same.
    pub(crate) fn short_wait(&self, verb: &'static str, what: String) -> Wait {
        Wait {
            _bar: self.short_bar(verb, what.clone()),
            _ticker: self.ticker(verb, what, [None]),
        }
    }

    /// a step before a command's own work, as `verb` and `what`, such as `Locking the project`: a
    /// debug line as it begins, and at a terminal a live line once it lasts a second.
    pub(crate) fn setup(&self, verb: &'static str, what: &'static str) -> Setup {
        tracing::debug!(step = %format!("{verb} {what}").to_lowercase(), "setting up");
        self.untold(verb, what.to_owned())
    }

    /// a live line for `verb` and `what` once they last [`Output::untold`], at a terminal.
    fn untold(&self, verb: &'static str, what: String) -> Setup {
        self.untold_for(self.untold, verb, what)
    }

    /// a live line for `verb` and `what` once they last `untold`, at a terminal.
    fn untold_for(&self, untold: Duration, verb: &'static str, what: String) -> Setup {
        match &self.bars {
            Some(bars) => Setup::after(
                untold,
                bars,
                (verb, what),
                (self.style.color, self.style.unicode),
                self.stopping.clone(),
            ),
            None => Setup::quiet(),
        }
    }

    /// work that is usually quick but grows with its size, such as placing many files. it shows a
    /// live line once it lasts a second, or, where no bar shows, a long batch's plain lines.
    pub(crate) fn lasting(&self, verb: &'static str, what: String) -> Lasting {
        #[cfg(test)]
        self.lasted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("{verb} {what}"));
        Lasting {
            setup: self.untold(verb, what.clone()),
            ticker: self.ticker(verb, what, [None]),
        }
    }

    /// [`Output::lasting`] for work a command reaches after other steps, as an import's walk of its
    /// folder. the live line shows once the command, not the work, has lasted [`Output::untold`],
    /// or at once if it already has. a person hears of the work about a second after pressing
    /// enter, whatever came before it.
    pub(crate) fn lasting_from_start(&self, verb: &'static str, what: String) -> Lasting {
        self.lasting_at(verb, what, Instant::now())
    }

    /// [`Output::lasting_from_start`] for work that begins at `now`.
    fn lasting_at(&self, verb: &'static str, what: String, now: Instant) -> Lasting {
        let left = (self.started + self.untold).saturating_duration_since(now);
        Lasting {
            setup: self.untold_for(left, verb, what.clone()),
            ticker: self.ticker(verb, what, [None]),
        }
    }

    /// whether bars draw, so a download's time shows live once it starts.
    pub(crate) fn shows_bars(&self) -> bool {
        self.bars.is_some()
    }

    /// a wait for another program, which a person may sit through for a while. on a terminal it is
    /// a live line that counts its seconds until dropped, elsewhere one line, as a log needs. words
    /// too long for the terminal's line are told whole once, wrapped, and the live line under them
    /// counts the seconds alone, so what they say stays after a ctrl-c.
    pub(crate) fn waiting(&self, verb: &'static str, text: &str) -> Bar {
        if self.bars.is_none() {
            self.step(verb, text);
            return Bar::hidden();
        }
        // a live line cut to fit hid the file to delete in the middle of the folder's path
        let line = verb_line(verb, text, Tone::Work, false);
        if self
            .columns()
            .is_some_and(|width| units::columns(&line) > width)
        {
            self.step(verb, text);
            return self.bar(verb, String::new());
        }
        self.bar(verb, text.to_owned())
    }

    /// a wait ends when dropped, with elapsed time on a terminal and occasional lines elsewhere.
    pub(crate) fn wait(&self, verb: &'static str, what: String) -> Wait {
        Wait {
            _bar: self.bar(verb, what.clone()),
            _ticker: self.ticker(verb, what, [None]),
        }
    }

    /// plain lines about a batch where no bar shows it, such as `Downloading 3 files`, and under
    /// `--json` too with `--progress`. `sizes` holds each file's size, or none for one not known.
    pub(crate) fn ticker(
        &self,
        verb: &'static str,
        what: String,
        sizes: impl IntoIterator<Item = Option<u64>>,
    ) -> Ticker {
        self.ticker_foreseen(verb, what, sizes, None)
    }

    /// [`Output::ticker`] for a download batch whose sizes are all known and which takes about
    /// `time`. its first line says the time where the run told no plan, as under `--json`.
    pub(crate) fn ticker_foreseen(
        &self,
        verb: &'static str,
        what: String,
        sizes: impl IntoIterator<Item = Option<u64>>,
        time: Option<String>,
    ) -> Ticker {
        let told = self.level >= Level::Normal && (!self.json || self.progress);
        let Some(moment) = self.moment.filter(|_| self.bars.is_none() && told) else {
            return Ticker::quiet();
        };
        let known = sizes
            .into_iter()
            .fold((0, 0), |(total, unknown), size| match size {
                Some(size) => (u64::saturating_add(total, size), unknown),
                None => (total, unknown + 1),
            });
        let color = self.style.color;
        let unicode = self.style.unicode;
        let columns = self.columns;
        let held = Arc::clone(&self.held);
        // a download batch's plan is a step, which --json hides
        let planned = self.tells(Level::Normal);
        Ticker::start(
            verb,
            what,
            known,
            (moment, planned, time),
            move |verb, text| {
                let line = verb_line(verb, text, Tone::Work, color);
                let line = shown(&line, unicode);
                let line = match columns.and_then(|read| read()) {
                    Some(columns) => fit::fit(&line, columns),
                    None => line.into_owned(),
                };
                // a question holds the lines told meanwhile, as [`Output::asking`] says
                let mut waiting = held.lock().unwrap_or_else(PoisonError::into_inner);
                match waiting.as_mut() {
                    Some(lines) => lines.push(line),
                    None => write_line(color, &line),
                }
            },
        )
    }

    /// how long downloads `took`, as their closing line tells it: where a test turned off what
    /// only the machine's speed decides, without the time a slow disk took after the last byte.
    pub(crate) fn took(&self, took: units::Took) -> units::Took {
        match self.moment {
            Some(_) => took,
            None => units::Took::from(took.arrived),
        }
    }

    /// whether `--json` asked for one document on stdout.
    pub(crate) fn json(&self) -> bool {
        self.json
    }

    /// what a read of the terminal's stdin waits for, as `-i -`'s links, told so it never looks
    /// hung. it is told with `-q` too, never with `--json`, as [`Output::read_hidden`]'s prompt is.
    pub(crate) fn awaiting(&self, text: &str) {
        if !self.json {
            self.line(&plain(text));
        }
    }

    /// a line fetchloom wrote itself, such as sign-in steps holding [`Output::link`]s. text from
    /// elsewhere goes through the other methods, which escape control characters.
    pub(crate) fn say(&self, text: &str) {
        if self.tells(Level::Normal) {
            self.line(text);
        }
    }

    /// `url` as a link a person can click where the terminal supports it, always showing the
    /// address itself, so it can be copied anywhere.
    pub(crate) fn link(&self, url: &str) -> String {
        let url = plain(url);
        if self.style.links {
            format!("\u{1b}]8;;{url}\u{1b}\\{url}\u{1b}]8;;\u{1b}\\")
        } else {
            url.into_owned()
        }
    }

    /// asks which option to use, or returns none when nobody can answer. accessible output lists
    /// the options once, numbered, and reads the number typed.
    pub(crate) fn choose(
        &self,
        question: &str,
        options: &[String],
        footer: &str,
    ) -> Result<Option<usize>, Error> {
        if !self.can_ask() {
            return Ok(None);
        }
        let ask = || {
            if self.style.accessible {
                picker::numbered(question, options, footer, self.style, &self.cut)
            } else {
                picker::choose(question, options, footer, self.style, &self.cut)
            }
        };
        self.asking(ask)
    }

    /// the counters at the end of a run, for `-v`.
    pub(crate) fn summary(&self, counts: Counts, elapsed: Duration) {
        self.detail(&work_line(counts, elapsed));
    }

    /// prints the `--json` document for a run, whatever its outcome. fails for an unencodable
    /// result or a failed stdout write, earlier text answers' included.
    pub(crate) fn document<T: Serialize>(
        &self,
        command: Option<&str>,
        outcome: Result<&T, &Error>,
        counts: Counts,
        elapsed: Duration,
        judge: fn(&str) -> Option<Runnable>,
    ) -> Result<(), Error> {
        if !self.json {
            return self
                .failed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
                .map_or(Ok(()), Err);
        }
        let told = outcome.err().map(Error::told);
        let errors = match &told {
            None => Vec::new(),
            Some(error) => vec![Problem {
                kind: error.kind.name(),
                message: &error.message,
                details: &error.details,
                help: error.help.as_deref(),
                fix: error.help.as_deref().and_then(|help| {
                    fix(
                        help,
                        self.locked.load(Ordering::Relaxed),
                        judge,
                        crate::suggested::is_written,
                    )
                }),
                failures: (!error.failures.is_empty()).then_some(&*error.failures),
            }],
        };
        let document = Document {
            schema: 1,
            command,
            status: if outcome.is_ok() { "ok" } else { "error" },
            result: match outcome {
                Ok(result) => Some(DocumentResult::Complete(result)),
                Err(error) => error.result.as_deref().map(DocumentResult::Partial),
            },
            warnings: std::mem::take(
                &mut *self.warnings.lock().unwrap_or_else(PoisonError::into_inner),
            ),
            errors,
            work: WorkDone {
                counts,
                elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
            },
        };
        // encoding can fail on a non-unicode path; stdout cannot retract a partial document
        let pieces = match encoded(&document, self.indented) {
            Ok(pieces) => pieces,
            Err(cause) => {
                let error = Error::new(
                    crate::error::Kind::LocalIo,
                    format!("could not encode the JSON report: {cause}"),
                )
                .help("use UTF-8 paths for JSON output, or run without --json");
                {
                    let mut warnings = self.warnings.lock().unwrap_or_else(PoisonError::into_inner);
                    let mut previous = document.warnings;
                    previous.append(&mut warnings);
                    *warnings = previous;
                }
                self.document::<()>(command, Err(&error), counts, elapsed, judge)?;
                return Err(error);
            }
        };
        stdout(|out| {
            for slice in pieces.slices() {
                out.write_all(slice)?;
            }
            out.write_all(b"\n")
        })
        .inspect_err(|error| {
            // stdout is unusable, so its failure can only be reported on stderr
            self.line(&error_text(error, self.level, self.style.color));
        })
    }

    fn tells(&self, level: Level) -> bool {
        !self.json && self.level >= level
    }

    /// runs `ask`, a question to a person, with the bars cleared and hidden but free to move.
    /// suspending them would stall every download's progress until the answer. lines told
    /// meanwhile wait.
    fn asking<R>(&self, ask: impl FnOnce() -> R) -> R {
        let _alone = self.question.lock().unwrap_or_else(PoisonError::into_inner);
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(Vec::new());
        if let Some(bars) = &self.bars {
            let _ = bars.clear();
            bars.set_draw_target(ProgressDrawTarget::hidden());
        }
        let answer = raw::question(ask);
        if let Some(bars) = &self.bars {
            bars.set_draw_target(progress::terminal());
        }
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let lines = held.take().unwrap_or_default();
        self.write_lines(&lines);
        answer
    }

    /// the output for a first ctrl-c or SIGTERM to decide and tell what it does, while every other
    /// line waits. no line of the stopping work comes before `Stopping`.
    pub(crate) fn alone(&self) -> Alone<'_> {
        Alone {
            output: self,
            held: self.held.lock().unwrap_or_else(PoisonError::into_inner),
        }
    }

    /// says which interrupt came last, ctrl-c or a SIGTERM. the lines told from then on name its
    /// second one.
    pub(crate) fn interrupted_by(&self, interrupt: Interrupt) {
        self.terminated
            .store(interrupt == Interrupt::Terminate, Ordering::Relaxed);
    }

    pub(crate) fn stopped_by(&self) -> Option<Interrupt> {
        self.stopped_by.get().copied()
    }

    /// what quits at once after the interrupt heard last, worded for a person to `press` it.
    fn again(&self, press: bool) -> &'static str {
        match (self.terminated.load(Ordering::Relaxed), press) {
            (true, _) => "a second SIGTERM quits at once",
            (false, true) => "press ctrl-c again to quit at once",
            (false, false) => "ctrl-c again to quit at once",
        }
    }

    /// says that the run finishes after all, as when a stop came after its last look for one but
    /// before it marked its work as finishing. it also says what a second ctrl-c or SIGTERM does.
    pub(crate) fn finishing(&self) {
        self.alone().finishing();
    }

    /// `line` with an erase-line escape before it at a terminal, which echoes `^C` where its
    /// cursor waits, so the line is written over that echo. a pipe gets the line as it is.
    fn over_echo(&self, line: &str) -> String {
        if self.style.interactive {
            format!("\u{1b}[2K{line}")
        } else {
            line.to_owned()
        }
    }

    /// `line` as it goes to a terminal: from the start of its own line, so a `^C` the terminal
    /// echoed there before it is written over rather than shifting the verb column.
    fn at_start(&self, line: &str) -> String {
        if self.style.interactive {
            format!("\r{line}")
        } else {
            line.to_owned()
        }
    }

    /// ends the story at a second ctrl-c. it clears the bars, tells in one line that the run quit
    /// and shows the cursor again, so the terminal is left as it was found.
    pub(crate) fn quit(&self) {
        self.abandon();
        if self.tells(Level::Normal) {
            let line = verb_line("Quit", "at once", Tone::Warn, self.style.color);
            // the bars are hidden, and a question may hold its lines back, so this goes out alone
            write_line(
                self.style.color,
                &shown(&self.at_start(&self.over_echo(&line)), self.style.unicode),
            );
        }
    }

    /// puts back the mode a question holds the terminal in, clears the bars and shows the cursor
    /// again, for a run that ends at once, as at a second ctrl-c. the terminal is left as it was
    /// found.
    pub(crate) fn abandon(&self) {
        raw::release();
        if let Some(bars) = &self.bars {
            let _ = bars.clear();
            bars.set_draw_target(ProgressDrawTarget::hidden());
        }
        if self.style.interactive {
            let _ = console::Term::stderr().show_cursor();
        }
    }

    fn line(&self, text: &str) {
        let pending =
            std::mem::take(&mut *self.pending.lock().unwrap_or_else(PoisonError::into_inner));
        // a name withheld from a command that reached a line no help went through is named under it
        let (text, named) = crate::suggested::withheld(text);
        let text = crate::suggested::marks_written_out(&text);
        let lines: Vec<String> = pending
            .iter()
            .map(|line| self.prepared(line))
            .chain(std::iter::once(self.prepared(&text)))
            .chain(
                named
                    .iter()
                    .map(|line| self.prepared(&format!("        {}", plain(line)))),
            )
            .collect();
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(waiting) = held.as_mut() {
            waiting.extend(lines);
            return;
        }
        // still holding `held`, so lines go out in the order they were told
        self.write_lines(&lines);
    }

    /// `text` as a line goes out: its symbols as the terminal shows them, wrapped to its width,
    /// from the start of the line.
    fn prepared(&self, text: &str) -> String {
        let text = shown(text, self.style.unicode);
        match self.columns() {
            Some(columns) => self.at_start(&fit::fit(&text, columns)),
            None => self.at_start(&text),
        }
    }

    /// writes `lines` on stderr below the bars. callers hold `held`, so no other line comes
    /// between.
    fn write_lines(&self, lines: &[String]) {
        if lines.is_empty() {
            return;
        }
        #[cfg(test)]
        self.said
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(lines);
        let write = || {
            for line in lines {
                write_line(self.style.color, line);
            }
        };
        match &self.bars {
            Some(bars) => bars.suspend(write),
            None => write(),
        }
    }
}

impl Output {
    /// one row of a report on stdout, as `mark` draws it on stderr. a pipe or a file gets the rows,
    /// which are the answer `-q` keeps; `--json` prints none.
    pub(crate) fn report(&self, verb: &str, text: &str) {
        let Some(line) = self.report_text(verb, text) else {
            return;
        };
        let write = || self.answer(&line);
        match &self.bars {
            Some(bars) => bars.suspend(write),
            None => write(),
        }
    }

    /// rows of a report under `verb`, each written as [`Output::report`] writes it. they go out
    /// together, one write per [`ROWS_AT_ONCE`] bytes rather than a write and a flush per row.
    pub(crate) fn report_all<T: AsRef<str>>(&self, verb: &str, texts: impl IntoIterator<Item = T>) {
        let mut texts = texts.into_iter().peekable();
        if !self.tells(Level::Quiet) || texts.peek().is_none() {
            return;
        }
        let write = || {
            if let Err(error) = stdout(|out| self.write_rows(out, verb, texts)) {
                self.failed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_or_insert(error);
            }
        };
        match &self.bars {
            Some(bars) => bars.suspend(write),
            None => write(),
        }
    }

    /// writes the rows of `texts` under `verb` to `out`, gathered into writes of at least
    /// [`ROWS_AT_ONCE`] bytes, except the last. each write ends with a whole row.
    fn write_rows<T: AsRef<str>>(
        &self,
        out: &mut dyn Write,
        verb: &str,
        texts: impl Iterator<Item = T>,
    ) -> std::io::Result<()> {
        let mut rows = String::new();
        let width = self.answer_width();
        for text in texts {
            let Some(line) = self.report_line(verb, text.as_ref(), width) else {
                continue;
            };
            for line in self.answered(&line) {
                rows.push_str(&line);
                rows.push('\n');
            }
            if rows.len() >= ROWS_AT_ONCE {
                out.write_all(rows.as_bytes())?;
                rows.clear();
            }
        }
        out.write_all(rows.as_bytes())
    }

    fn report_text(&self, verb: &str, text: &str) -> Option<String> {
        self.report_line(verb, text, self.answer_width())
    }

    /// a report's row as stdout takes it. at a terminal it wraps between words at `width`, so the
    /// terminal never wraps one inside a word. for a script, `width` is none and the row stays
    /// whole.
    fn report_line(&self, verb: &str, text: &str, width: Option<usize>) -> Option<String> {
        self.tells(Level::Quiet).then(|| {
            let line = verb_line(verb, text, difference(verb), self.report_color);
            let line = shown(&line, self.style.unicode);
            match width {
                Some(width) => fit::fit(&line, width),
                None => line.into_owned(),
            }
        })
    }
}

/// the counters of a run in words, as `-v` ends with them.
fn work_line(counts: Counts, elapsed: Duration) -> String {
    let parts = [
        (counts.requests, "request", "requests"),
        (counts.retries, "retry", "retries"),
        (counts.resumes, "resume", "resumes"),
        (
            counts.objects_written,
            "file written to the cache",
            "files written to the cache",
        ),
        (
            counts.downloads_skipped,
            "download skipped",
            "downloads skipped",
        ),
        (
            counts.mirror_objects,
            "file from a mirror",
            "files from mirrors",
        ),
        (
            counts.data_folder_objects,
            "file from the data folder",
            "files from the data folder",
        ),
        (
            counts.reused_objects,
            "file reused from this machine",
            "files reused from this machine",
        ),
        (counts.reflinks, "reflink", "reflinks"),
        (counts.hardlinks, "hardlink", "hardlinks"),
        (counts.copies, "copy", "copies"),
    ];
    let mut text: Vec<String> = parts
        .iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| units::count(*n, one, many))
        .collect();
    if counts.placed_from_cache > 0 {
        text.push(format!(
            "{} placed from the cache",
            units::grouped(counts.placed_from_cache)
        ));
    }
    if counts.bytes_down > 0 {
        text.insert(
            1.min(text.len()),
            format!("{} down", units::size(counts.bytes_down)),
        );
    }
    text.push(format!("{} in all", units::duration(elapsed)));
    text.join(" · ")
}

/// `text` as the terminal can draw it: the few symbols fetchloom uses become ascii where the
/// terminal or locale cannot show unicode.
pub(super) fn shown(text: &str, unicode: bool) -> Cow<'_, str> {
    if unicode || text.is_ascii() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        text.replace('\u{b7}', "-")
            .replace('\u{2026}', "...")
            .replace('\u{203a}', ">")
            .replace('\u{2501}', "-"),
    )
}

/// puts the terminal back as a question found it, for a crash. a crash ends the run before the
/// question lets go of it.
pub(crate) fn release_terminal() {
    raw::release();
}

/// reads the width a line told on stderr wraps at as it is told.
pub(crate) type Width = fn() -> Option<usize>;

/// how a line told on stderr finds the width it wraps at between words. that is the terminal
/// stderr goes to, read as each line is told, or none for a pipe, a file or a coding agent, which
/// reads each line whole.
pub(crate) fn story_columns() -> Option<Width> {
    let terminal =
        std::io::stderr().is_terminal() && !style::by_agent(&|name| std::env::var_os(name));
    terminal.then_some(stderr_columns as Width)
}

/// the width of the terminal stderr goes to now, none when it gives none.
fn stderr_columns() -> Option<usize> {
    console::Term::stderr()
        .size_checked()
        .map(|(_, columns)| usize::from(columns))
}

/// the width of the terminal stdout goes to now, or console's default where it gives none.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it reads a width as stderr's reader does"
)]
fn stdout_columns() -> Option<usize> {
    Some(usize::from(console::Term::stdout().size().1))
}

/// fetchloom's mark, a pin's head seen from above, and nothing on an ascii terminal. the site's
/// pin, drawn from the side by `python/build_site.py`, is held to this glyph.
const PIN: (&str, &str) = ("•", "");

fn paint(color: bool, style: Paint) -> Paint {
    if color { style } else { Paint::new() }
}

/// the palette: green for what finished, cyan for work under way and anything a person types,
/// yellow for what needs attention, red for what failed.
fn verb_color(verb: &str) -> Tone {
    match verb {
        "Downloading" | "Unpacking" | "Waiting" | "Resolving" | "Checking" | "Searching" => {
            Tone::Work
        }
        "Missing" | "Extra" | "Kept" | "Edited" | "Unlocked" | "Untracked" | "Outdated" => {
            Tone::Warn
        }
        "Failed" | "Damaged" | "Blocked" => Tone::Fail,
        // a dry run's plan is work not yet done
        verb if verb.starts_with("Would ") => Tone::Work,
        // the numbers of a list to choose from
        verb if verb.bytes().all(|byte| byte.is_ascii_digit()) => Tone::Accent,
        _ => Tone::Done,
    }
}

/// the color a difference shows in, the same wherever a command reports it: red where the bytes
/// in place are wrong or an entry stands in a file's way, yellow for every other difference.
fn difference(verb: &str) -> Tone {
    match verb {
        "Damaged" | "Blocked" => Tone::Fail,
        _ => Tone::Warn,
    }
}

fn verb_line(verb: &str, text: &str, tone: Tone, color: bool) -> String {
    let style = toned(color, tone);
    // a dry run's `Would` takes the verb column, its action the start of the line
    if let Some(action) = verb.strip_prefix("Would ") {
        return format!(
            "{style}{:>11} {action}{style:#} {}",
            "Would",
            subject(&plain(text), color)
        );
    }
    format!(
        "{style}{verb:>11}{style:#} {}",
        subject(&plain(text), color)
    )
}

/// what [`Output::error`] writes for `error`, as it is told.
fn failure_text(error: &Error, level: Level, color: bool) -> String {
    let error = &error.told();
    if let Some(what) = &error.cancelled {
        let mut text = verb_line("Cancelled", what, Tone::Warn, color);
        if let Some(help) = &error.help {
            text.push('\n');
            text.push_str(&hint_line(help, color));
        }
        return text;
    }
    if error.kind == crate::error::Kind::Interrupted {
        return stopped_text(error, color);
    }
    error_text(error, level, color)
}

/// a stop the person asked for. it is a `Stopped` line made from the error's sentence, which
/// every stop starts with "stopped", with its supporting lines dim under it and its help as a hint.
fn stopped_text(error: &Error, color: bool) -> String {
    let style = toned(color, Tone::Warn);
    let dim = paint(color, Paint::new().dimmed());
    let message = plain(&error.message);
    let rest = match message.strip_prefix("stopped") {
        Some(rest) => Cow::Borrowed(rest),
        // a sentence that does not say so still reads, after a colon
        None => Cow::Owned(format!(": {message}")),
    };
    let mut text = format!(
        "{style}{:>11}{style:#}{}",
        "Stopped",
        accented(&rest, Paint::new(), color)
    );
    for line in error.details.iter().flat_map(|line| readable(line, 12)) {
        let _ = write!(
            text,
            "\n{:>11} {dim}{}{dim:#}",
            "",
            accented(&plain(&line), dim, color)
        );
    }
    if let Some(help) = &error.help {
        text.push('\n');
        text.push_str(&hint_line(help, color));
    }
    text
}

fn error_text(error: &Error, level: Level, color: bool) -> String {
    let red = toned(color, Tone::Fail);
    let dim = paint(color, Paint::new().dimmed());
    let mut text = format!(
        "{red}error:{red:#} {}",
        accented(&plain(&error.message), Paint::new(), color)
    );
    for line in error.details.iter().flat_map(|line| readable(line, 2)) {
        let _ = write!(
            text,
            "\n  {dim}{}{dim:#}",
            accented(&plain(&line), dim, color)
        );
    }
    if let Some(help) = &error.help {
        text.push('\n');
        text.push_str(&help_line(help, color));
    }
    if level >= Level::Verbose {
        let _ = write!(text, "\n  {dim}kind: {}{dim:#}", error.kind.name());
    }
    text
}

/// the lines a person reads for the detail `line`, `indent` columns in. two whole SHA-256 or MD5
/// values compared, as in `expected sha256 <a>, got <b>`, go one under the other with every digit,
/// to check against a published checksum. each label gets its own line where 80 columns would
/// wrap a hash. any other line is shown as [`hashes_apart`] shows it.
fn readable(line: &str, indent: usize) -> Vec<Cow<'_, str>> {
    const COLUMNS: usize = 80;
    let pair = [64, 32]
        .into_iter()
        .find_map(|digits| match whole_hashes(line, digits)[..] {
            [(first, a), (second, b)]
                if line[first + a.len()..second].starts_with(", ")
                    && second + b.len() == line.len() =>
            {
                Some((first, a, second, b))
            }
            _ => None,
        });
    if let Some((first, a, second, b)) = pair {
        let labels = [&line[..first], &line[first + a.len() + 2..second]].map(|label| {
            let label = label.trim_end();
            label.strip_suffix(" sha256").unwrap_or(label)
        });
        let width = 1 + labels
            .iter()
            .map(|label| label.chars().count())
            .max()
            .unwrap_or(0);
        let compared = labels.into_iter().zip([a, b]);
        if indent + width + a.len() <= COLUMNS {
            return compared
                .map(|(label, hash)| Cow::Owned(format!("{label:<width$}{hash}")))
                .collect();
        }
        return compared
            .flat_map(|(label, hash)| [format!("{label}:"), format!("  {hash}")])
            .map(Cow::Owned)
            .collect();
    }
    vec![hashes_apart(line)]
}

/// each whole hash of `digits` hex digits on `line`, a word of its own, with where it starts.
fn whole_hashes(line: &str, digits: usize) -> Vec<(usize, &str)> {
    let bytes = line.as_bytes();
    let digit = |byte: &u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let mut hashes: Vec<(usize, &str)> = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let run = bytes[start..].iter().take_while(|byte| digit(byte)).count();
        let end = start + run;
        // a word of its own, never part of a path or a longer name
        let opens = start == 0 || matches!(bytes[start - 1], b' ' | b'(');
        let closes = bytes
            .get(end)
            .is_none_or(|byte| matches!(byte, b' ' | b',' | b';' | b'.' | b')'));
        if run == digits && opens && closes {
            hashes.push((start, &line[start..end]));
        }
        start = end + 1;
    }
    hashes
}

/// `line` with each whole SHA-256 cut to its first 12 digits, or one past where it differs from
/// another on the line, so hashes that differ late still read apart. `--json` keeps them whole.
fn hashes_apart(line: &str) -> Cow<'_, str> {
    const WHOLE: usize = 64;
    const SHORT: usize = 12;
    let hashes = whole_hashes(line, WHOLE);
    if hashes.is_empty() {
        return Cow::Borrowed(line);
    }
    let mut shown = String::with_capacity(line.len());
    let mut at = 0;
    for (start, hash) in &hashes {
        let length = hashes
            .iter()
            .filter(|(other, _)| other != start)
            .map(|(_, other)| {
                hash.bytes()
                    .zip(other.bytes())
                    .take_while(|(a, b)| a == b)
                    .count()
                    + 1
            })
            .fold(SHORT, usize::max)
            .min(WHOLE);
        shown.push_str(&line[at..*start]);
        shown.push_str(&hash[..length]);
        at = start + WHOLE;
    }
    shown.push_str(&line[at..]);
    Cow::Owned(shown)
}

fn hint_line(text: &str, color: bool) -> String {
    let dim = paint(color, Paint::new().dimmed());
    format!("  {dim}hint: {}{dim:#}", accented(&plain(text), dim, color))
}

/// what to do about a warning or an error, on a line of its own.
fn help_line(text: &str, color: bool) -> String {
    let cyan = paint(color, accent().bold());
    format!(
        "  {cyan}help:{cyan:#} {}",
        accented(&plain(text), Paint::new(), color)
    )
}

/// the one color for what a person types, commands and options, wherever they appear.
fn accent() -> Paint {
    tinted(Tone::Accent)
}

fn tinted(tone: Tone) -> Paint {
    Paint::new().fg_color(Some(style::color(tone)))
}

/// bold in the color of `tone`, or plain when color is off.
fn toned(color: bool, tone: Tone) -> Paint {
    paint(color, tinted(tone).bold())
}

/// `text` with each command in backticks in the accent, then back to `around`. the backticks
/// stay, so a command still stands out without color.
fn accented(text: &str, around: Paint, color: bool) -> String {
    let accent = paint(color, accent().bold());
    let mut shown = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let Some(length) = rest[start + 1..].find('`') else {
            break;
        };
        let end = start + length + 2;
        let _ = write!(
            shown,
            "{}{around:#}{accent}{}{accent:#}{around}",
            &rest[..start],
            &rest[start..end]
        );
        rest = &rest[end..];
    }
    shown.push_str(rest);
    shown
}

/// a step's text with what it is about, such as a file or a dataset, in bold. that is the text
/// before the first `·`, or the whole text when it is one word. the facts after it are dim.
fn subject(text: &str, color: bool) -> String {
    let bold = paint(color, Paint::new().bold());
    let dim = paint(color, Paint::new().dimmed());
    match text.split_once(" · ") {
        Some((name, facts)) => format!(
            "{bold}{name}{bold:#}{dim} · {}{dim:#}",
            accented(facts, dim, color)
        ),
        None if !text.is_empty() && !text.contains(' ') => format!("{bold}{text}{bold:#}"),
        None => accented(text, Paint::new(), color),
    }
}

/// one line on stderr, with its colors only when they are on.
fn write_line(color: bool, text: &str) {
    let choice = if color {
        anstream::ColorChoice::Always
    } else {
        anstream::ColorChoice::Never
    };
    let mut err = anstream::AutoStream::new(std::io::stderr().lock(), choice);
    let _ = writeln!(err, "{text}");
}

/// `text` with control characters, bidi ones too, as escapes, so a server's text cannot move the
/// cursor, recolor or reorder words. a table a command lays out escapes each cell before measuring.
pub(crate) fn plain(text: &str) -> Cow<'_, str> {
    crate::name::escaped(text)
}

#[cfg(test)]
mod tests;
