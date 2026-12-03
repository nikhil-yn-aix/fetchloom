//! help text, wrapped to the terminal and colored, and written to stdout.

use std::io::{IsTerminal, Write};

use anstyle::Style as Paint;

use super::{ColorChoice, PIN, Style, accent, accented, paint};
use crate::error::Error;
use crate::units;

/// prints help with the chosen palette and terminal width. a reader closing its pipe is no failure.
pub(crate) fn help(text: &str, choice: ColorChoice) -> Result<(), Error> {
    let terminal = std::io::stdout().is_terminal();
    let width = if terminal {
        console::Term::stdout()
            .size_checked()
            .map_or(80, |(_, columns)| usize::from(columns))
    } else {
        80
    };
    let wrapped = wrap_help(text.trim_end_matches('\n'), width.clamp(40, 100), terminal);
    let shown = help_text(&wrapped, Style::stdout_color(choice));
    stdout(|out| writeln!(out, "{shown}"))
}

pub(super) fn stdout(
    write: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
) -> Result<(), Error> {
    write_answer(&mut std::io::stdout().lock(), write)
}

pub(super) fn write_answer(
    out: &mut dyn Write,
    write: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
) -> Result<(), Error> {
    match write(out).and_then(|()| out.flush()) {
        Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => {
            Err(Error::io("could not print the answer", &error))
        }
        _ => Ok(()),
    }
}

/// help as wide as `width`. a row wraps under its description, or below a name half as wide, and
/// prose wraps flush. a command stays whole, but at a `terminal` goes on after a continuation mark.
pub(crate) fn wrap_help(text: &str, width: usize, terminal: bool) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut examples = false;
    let mut below = false;
    // the column every comment of an examples block starts at, so they line up
    let mut column = 0;
    for (at, line) in lines.iter().copied().enumerate() {
        if !line.starts_with(' ') {
            examples = line == "examples:";
            let block: Vec<&str> = lines[at + 1..]
                .iter()
                .copied()
                .take_while(|line| line.starts_with("  "))
                .collect();
            column = super::fit::comment_column(block.iter().copied());
            let aligned: Vec<String> = block
                .iter()
                .map(|line| super::fit::align(line, column))
                .collect();
            // comments that would not all fit in one column stay where the text has them
            if super::fit::comments_below(aligned.iter().map(String::as_str), width) {
                column = 0;
            }
            below = examples && super::fit::comments_below(block.iter().copied(), width);
        }
        let command = line.starts_with("  fetchloom ") && !line.trim_start().contains("  ");
        if (examples && line.starts_with("  ")) || command {
            let line = if examples {
                super::fit::align(line, column)
            } else {
                line.to_owned()
            };
            if terminal {
                out.extend(super::fit::example(&line, width, below));
            } else {
                out.push(line);
            }
            continue;
        }
        if units::columns(line) <= width {
            out.push(line.to_owned());
            continue;
        }
        // a row: the description starts after the last run of two or more spaces in its first
        // part, as in `  -o, --output <dir>       put the download in <dir>`
        // byte offsets for slicing, display widths for columns, since a name may not be ascii
        let indent = line.len() - line.trim_start().len();
        let gap = line[indent..].find("  ").map(|gap| {
            let after = &line[indent + gap..];
            indent + gap + (after.len() - after.trim_start().len())
        });
        let (head, body, column) = match gap {
            Some(split) if units::columns(&line[..split]) < width / 2 => {
                let (head, body) = line.split_at(split);
                (head.to_owned(), body, units::columns(head))
            }
            // a name too wide to stand beside its description takes a line of its own, and the
            // descriptions below their names share one column, deeper than a long option's name
            Some(split) => {
                out.push(line[..split].trim_end().to_owned());
                let column = (indent + 4).max(10);
                (" ".repeat(column), &line[split..], column)
            }
            None => (line[..indent].to_owned(), &line[indent..], indent),
        };
        let mut current = head;
        let fresh = column;
        for word in super::fit::words(line, line.len() - body.len()) {
            let room = units::columns(&current) + 1 + units::columns(word);
            if units::columns(&current) > fresh && room > width {
                out.push(current);
                current = " ".repeat(column);
            }
            if units::columns(&current) > fresh {
                current.push(' ');
            }
            current.push_str(word);
        }
        out.push(current);
    }
    out.join("\n")
}

/// the welcome's first lines: the pin's head in the accent, the name in bold and the version, then
/// `purpose` under the name and a blank line. none when a line needs `width` columns or more.
pub(crate) fn pinned_title(
    version: &str,
    purpose: &str,
    width: usize,
    color: bool,
    unicode: bool,
) -> String {
    let mark = if unicode { PIN.0 } else { PIN.1 };
    let indent = if mark.is_empty() { 0 } else { 2 };
    let name = format!("fetchloom {version}");
    if [name.as_str(), purpose]
        .iter()
        .any(|line| indent + units::columns(line) >= width)
    {
        return String::new();
    }
    let tint = paint(color, accent().bold());
    let bold = paint(color, Paint::new().bold());
    let dim = paint(color, Paint::new().dimmed());
    let head = if mark.is_empty() {
        String::new()
    } else {
        format!("{tint}{mark}{tint:#} ")
    };
    format!(
        "{head}{bold}fetchloom{bold:#} {dim}{version}{dim:#}\n{}{purpose}\n\n",
        " ".repeat(indent)
    )
}

pub(crate) fn help_text(text: &str, color: bool) -> String {
    if !color {
        return text.to_owned();
    }
    let bold = Paint::new().bold();
    let accent = accent();
    let mut commands = false;
    // whether the line before ended in the mark a shell continues a command at
    let mut continued = false;
    text.split('\n')
        .map(|line| {
            if !line.starts_with(' ') {
                commands = line == "commands:";
            }
            if std::mem::replace(&mut continued, line.ends_with(super::fit::MARK)) {
                let indent = &line[..line.len() - line.trim_start().len()];
                return format!("{indent}{accent}{}{accent:#}", line.trim_start());
            }
            for heading in [
                "usage:",
                "commands:",
                "arguments:",
                "options:",
                "global options:",
                "examples:",
                "on disk:",
                "start in a folder for your project:",
                "in a project you cloned:",
                "what fetchloom writes:",
            ] {
                if let Some(rest) = line.strip_prefix(heading) {
                    let rest = if heading == "usage:" {
                        format!(" {accent}{}{accent:#}", rest.trim_start())
                    } else {
                        accented(rest, Paint::new(), true)
                    };
                    return format!("{bold}{heading}{bold:#}{rest}");
                }
            }
            if let Some(command) = line.strip_prefix("  ") {
                if command.starts_with("fetchloom ") {
                    let (command, description) = command.split_once("  ").unwrap_or((command, ""));
                    let gap = if description.is_empty() { "" } else { "  " };
                    return format!("  {accent}{command}{accent:#}{gap}{description}");
                }
                // an option or an argument: its spelling is what a person types. a description
                // below its name sits deeper, though it may start with < or - too
                let indent = &command[..command.len() - command.trim_start().len()];
                if indent.len() <= 4 && command.trim_start().starts_with(['-', '<']) {
                    let entry = command.trim_start();
                    let (flag, description) = entry.split_once("  ").unwrap_or((entry, ""));
                    let gap = &entry[flag.len()..entry.len() - description.trim_start().len()];
                    return format!(
                        "  {indent}{accent}{flag}{accent:#}{gap}{}",
                        description.trim_start()
                    );
                }
                if commands {
                    let end = command.find(' ').unwrap_or(command.len());
                    return format!("  {accent}{}{accent:#}{}", &command[..end], &command[end..]);
                }
                if let Some((name, analogy)) = command.split_once(", ")
                    && matches!(name, "data.toml" | "data.lock" | "the cache" | "sync")
                {
                    let style = if name == "sync" { accent } else { bold };
                    return format!("  {style}{name}{style:#}, {analogy}");
                }
                // what the welcome says each file fetchloom writes holds
                for name in ["data.toml", "data.lock", "the cache"] {
                    if let Some(what) = command.strip_prefix(name)
                        && what.starts_with("  ")
                    {
                        return format!("  {bold}{name}{bold:#}{what}");
                    }
                }
            }
            for heading in ["fetchloom", "try it", "learn more"] {
                if let Some(rest) = line.strip_prefix(heading) {
                    return format!(
                        "{bold}{heading}{bold:#}{}",
                        accented(rest, Paint::new(), true)
                    );
                }
            }
            accented(line, Paint::new(), true)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
