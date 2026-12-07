//! questions put to a person at the terminal, read key by key so ctrl-c cancels at once.

use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{Output, accent, paint};
use crate::error::Error;
use crate::units;

/// what a key did to a line typed at a prompt, for showing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edit {
    Typed(char),
    Erased(char),
}

/// a key `read` at a question, noting a ctrl-c in `cut`, as [`Output::cut`] says.
pub(super) fn key(
    read: impl FnOnce() -> std::io::Result<console::Key>,
    cut: &AtomicBool,
) -> std::io::Result<console::Key> {
    let key = read();
    let ctrl_c = match &key {
        Ok(key) => *key == console::Key::CtrlC,
        Err(err) => err.kind() == std::io::ErrorKind::Interrupted,
    };
    if ctrl_c {
        cut.store(true, Ordering::Relaxed);
    }
    key
}

/// a line typed at a prompt, read one key at a time from `key` until enter, each change told to
/// `edited`. ctrl-c arrives as a key and cancels it everywhere. read as whole lines, it would be a
/// signal that leaves the read waiting, and echo off on unix after a second ctrl-c.
pub(super) fn typed_line(
    mut key: impl FnMut() -> std::io::Result<console::Key>,
    mut edited: impl FnMut(Edit),
) -> std::io::Result<String> {
    let mut line = String::new();
    loop {
        match key()? {
            console::Key::Enter => return Ok(line),
            console::Key::CtrlC => return Err(std::io::ErrorKind::Interrupted.into()),
            console::Key::Backspace => {
                if let Some(erased) = line.pop() {
                    edited(Edit::Erased(erased));
                }
            }
            console::Key::Char(typed) if !typed.is_control() => {
                line.push(typed);
                edited(Edit::Typed(typed));
            }
            _ => {}
        }
    }
}

/// one answer to a yes or no question, typed with `key`: y or yes, n or no, or enter for `default`.
/// any other line, as q typed to quit, is none and asked again. a closed terminal answers no.
pub(super) fn answer(
    key: impl FnMut() -> std::io::Result<console::Key>,
    edited: impl FnMut(Edit),
    default: bool,
) -> Result<Option<bool>, Error> {
    let line = match typed_line(key, edited) {
        Ok(line) => line,
        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
            return Err(
                Error::new(crate::error::Kind::Interrupted, "stopped").cancelled("the question")
            );
        }
        Err(_) => return Ok(Some(false)),
    };
    match line.trim().to_lowercase().as_str() {
        "" => Ok(Some(default)),
        "y" | "yes" => Ok(Some(true)),
        "n" | "no" => Ok(Some(false)),
        _ => Ok(None),
    }
}

/// shows on `terminal` a change to an answer as it is typed. a terminal that reads no escape
/// codes, as under `TERM=dumb`, has an erased character written over with backspaces.
pub(super) fn echo(terminal: &console::Term, edit: Edit, escapes: bool) {
    let mut bytes = [0; 4];
    let _ = match edit {
        Edit::Typed(typed) => terminal.write_str(typed.encode_utf8(&mut bytes)),
        Edit::Erased(erased) => {
            let width = console::measure_text_width(erased.encode_utf8(&mut bytes));
            if escapes {
                terminal.clear_chars(width)
            } else {
                let back = "\u{8}".repeat(width);
                terminal.write_str(&format!("{back}{}{back}", " ".repeat(width)))
            }
        }
    };
}

/// a pasted secret shown without giving it away. a long key keeps 4 characters at each end, so a
/// person can tell which one arrived. anything shorter shows only as stars.
pub(super) fn masked(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    let count = chars.len();
    let shown = if count >= 24 {
        let start: String = chars[..4].iter().collect();
        let end: String = chars[count - 4..].iter().collect();
        format!("{start}...{end}")
    } else {
        "*".repeat(count.min(12))
    };
    format!(
        "{shown} \u{b7} {}",
        units::count(count as u64, "character", "characters")
    )
}

impl Output {
    /// asks a yes or no question on the terminal. none when nobody can answer, as in CI or a pipe.
    pub(crate) fn confirm(&self, question: &str) -> Result<Option<bool>, Error> {
        self.ask_yes_no(question, false)
    }

    /// whether a person can answer a question here: stderr and stdin are terminals, outside CI,
    /// and `--json` was not asked for. `FETCHLOOM_ACCESSIBLE` asks at a dumb terminal too.
    pub(crate) fn can_ask(&self) -> bool {
        !self.json
            && (self.style.interactive || self.style.accessible)
            && std::io::stdin().is_terminal()
    }

    /// a yes or no question whose enter key means `default`, or none when nobody can answer. an
    /// answer that is neither yes nor no asks it again.
    pub(crate) fn ask_yes_no(&self, question: &str, default: bool) -> Result<Option<bool>, Error> {
        if !self.can_ask() {
            return Ok(None);
        }
        let ask = || {
            let terminal = console::Term::stderr();
            let choices = if default { "[Y/n]" } else { "[y/N]" };
            // wrapped between words at the terminal's width, as the story's lines are
            let asked = format!("{question} {choices}");
            let asked = match self.columns() {
                Some(columns) => super::fit::fit(&asked, columns),
                None => asked,
            };
            loop {
                let _ = terminal.write_str(&format!("{asked} "));
                let mut shown = 0_usize;
                // read ctrl-c as a key on both platforms instead of leaving a blocking read
                // waiting after the signal handler asks network tasks to stop
                let answer = answer(
                    || key(|| terminal.read_key_raw(), &self.cut),
                    |edit| {
                        match edit {
                            Edit::Typed(_) => shown += 1,
                            Edit::Erased(_) => shown -= 1,
                        }
                        echo(&terminal, edit, self.style.interactive);
                    },
                    default,
                );
                // enter alone shows what it chose, after the question, which may have wrapped
                let chosen = match answer {
                    Ok(Some(true)) if shown == 0 => "yes",
                    Ok(Some(false)) if shown == 0 => "no",
                    _ => "",
                };
                let _ = terminal.write_line(chosen);
                if !matches!(answer, Ok(None)) {
                    return answer;
                }
                let _ = terminal.write_line("type y or n, or press ctrl-c to cancel");
            }
        };
        self.asking(ask)
    }

    /// a line typed at the terminal on stdin, shown as nothing while typed, such as a key
    /// `--with-token` reads where no pipe brings it. a person sees `prompt`, then the masked key
    /// once enter ends it. `--json` writes nothing on stderr.
    pub(crate) fn read_hidden(&self, prompt: &str) -> Result<String, Error> {
        self.asking(|| self.hidden(prompt))
    }

    /// [`Output::read_hidden`] at a terminal held for it.
    fn hidden(&self, prompt: &str) -> Result<String, Error> {
        let terminal = console::Term::stderr();
        let tone = paint(self.style.color, accent().bold());
        let label = format!("{tone}{prompt:>11}{tone:#} ");
        if !self.json {
            let _ = terminal.write_str(&label);
        }
        let text = match typed_line(|| key(|| terminal.read_key_raw(), &self.cut), |_| {}) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {
                return Err(Error::new(crate::error::Kind::Interrupted, "stopped")
                    .cancelled("the question"));
            }
            Err(err) => return Err(Error::io("could not read from the terminal", &err)),
        };
        if !self.json {
            // keys read one by one bring no line break of their own
            let _ = terminal.write_line("");
            if !text.trim().is_empty() {
                if self.style.interactive && !self.style.accessible {
                    let _ = terminal.clear_last_lines(1);
                }
                let _ = terminal.write_line(&format!("{label}{}", masked(&text)));
            }
        }
        Ok(text)
    }

    /// asks for a line of text, such as a username, or none when nobody can answer. `hidden` shows
    /// nothing until enter, then a masked echo. a blank answer is asked again, twice at most.
    pub(crate) fn ask_text(&self, prompt: &str, hidden: bool) -> Result<Option<String>, Error> {
        if !self.can_ask() {
            return Ok(None);
        }
        let ask = || {
            let terminal = console::Term::stderr();
            let tone = paint(self.style.color, accent().bold());
            let label = format!("{tone}{prompt:>11}{tone:#} ");
            for _ in 0..3 {
                let _ = terminal.write_str(&label);
                let read = typed_line(
                    || key(|| terminal.read_key_raw(), &self.cut),
                    |edit| {
                        if !hidden {
                            echo(&terminal, edit, self.style.interactive);
                        }
                    },
                );
                // keys read one by one bring no line break of their own
                let _ = terminal.write_line("");
                // a password may start or end with a space; a visible answer, such as a name,
                // may not
                let text = match read {
                    Ok(text) if hidden => text,
                    Ok(text) => text.trim().to_owned(),
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {
                        return Err(Error::new(crate::error::Kind::Interrupted, "stopped")
                            .cancelled("the question"));
                    }
                    Err(err) => return Err(Error::io("could not read from the terminal", &err)),
                };
                let blank = text.trim().is_empty();
                if hidden && !blank {
                    // a terminal that reads no escape codes keeps the empty line it showed, and so
                    // does a screen reader's, which would read the line again
                    if self.style.interactive && !self.style.accessible {
                        let _ = terminal.clear_last_lines(1);
                    }
                    let _ = terminal.write_line(&format!("{label}{}", masked(&text)));
                }
                if !blank {
                    return Ok(Some(text));
                }
                let paste = if cfg!(windows) {
                    "ctrl+v or a right click"
                } else {
                    "ctrl+shift+v or cmd+v"
                };
                let _ = terminal.write_line(&format!(
                    "{:>11} nothing arrived; paste with {paste}, then press enter",
                    ""
                ));
            }
            Ok(Some(String::new()))
        };
        self.asking(ask)
    }
}
