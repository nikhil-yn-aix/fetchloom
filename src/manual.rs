//! the manual page the release packages carry, docs/man/fetchloom.1. a test renders it from the
//! command line's definition, so the page lists the commands and options the help does.

use clap_mangen::Man;
use roff::{Roff, bold, roman};

use crate::error::SITE;

/// the page as the definition renders it: the top command's synopsis, description and options,
/// then each command. it names no version, so only a change to the help changes it.
fn rendered() -> String {
    let definition = crate::cli::definition();
    let examples = definition
        .get_after_help()
        .map(ToString::to_string)
        .unwrap_or_default();
    let commands: Vec<(String, String)> = definition
        .get_subcommands()
        .filter(|command| !command.is_hide_set())
        .map(|command| {
            let about = command.get_about().map(ToString::to_string);
            (command.get_name().to_owned(), about.unwrap_or_default())
        })
        .collect();
    // one page for the whole program: clap_mangen would point each command at a page of its own,
    // which the release does not ship
    let mut top = definition
        .about(env!("CARGO_PKG_DESCRIPTION"))
        .long_about(crate::cli::description())
        .version(None::<&str>);
    for (name, _) in &commands {
        top = top.mut_subcommand(name, |command| command.hide(true));
    }
    let mut page = Vec::new();
    Man::new(top)
        .source("fetchloom")
        .manual("fetchloom manual")
        .render(&mut page)
        .unwrap();
    let mut rest = Roff::new();
    rest.control("SH", ["COMMANDS"]);
    for (name, about) in &commands {
        rest.control("TP", []).text([bold(name.as_str())]);
        for line in about.lines() {
            rest.text([roman(line)]);
        }
    }
    rest.control("SH", ["SEE ALSO"]).text([
        bold("fetchloom <command> --help"),
        roman(" lists what a command takes, and "),
        bold("fetchloom help <topic>"),
        roman(" explains concepts, the environment and exit codes. the guide is at "),
        roman(SITE),
    ]);
    let page = String::from_utf8(page).unwrap();
    // clap_mangen fills both sections as paragraphs; the description is the text of the welcome
    // and the examples a block of commands, which only read as written
    let page = replaced(&page, "DESCRIPTION", &written(&crate::cli::description()));
    let examples = examples.strip_prefix("examples:\n").unwrap_or(&examples);
    let page =
        replaced(&page, "EXTRA", &written(examples)).replace(".SH EXTRA\n", ".SH EXAMPLES\n");
    page + &rest.to_roff()
}

/// `text` as roff that renders as written: no fill, so each line stays a line and a blank line
/// stays one.
fn written(text: &str) -> String {
    let mut block = Roff::new();
    block.control("nf", []);
    for line in text.lines() {
        block.text([roman(line)]);
    }
    block.control("fi", []);
    block.to_roff()
}

/// `page` with the body of its section `heading` replaced by `body`, which ends at the next
/// section.
fn replaced(page: &str, heading: &str, body: &str) -> String {
    let start = format!("\n.SH {heading}\n");
    let from = page.find(&start).unwrap() + start.len();
    let to = page[from..]
        .find("\n.SH ")
        .map_or(page.len(), |at| from + at + 1);
    format!("{}{body}{}", &page[..from], &page[to..])
}

/// the description and the examples render as written: a roff paragraph is filled and justified,
/// which would fuse the `more:` and `docs:` lines and run each example's comment into its command.
#[test]
fn the_description_and_examples_keep_their_lines() {
    let page = rendered();
    let section = |heading: &str| -> &str {
        let from = page.find(&format!("\n.SH {heading}\n")).unwrap_or_else(|| {
            panic!("no {heading} section in\n{page}");
        });
        let body = &page[from + 1..];
        let to = body[1..].find("\n.SH ").map_or(body.len(), |at| at + 1);
        &body[..to]
    };
    assert!(!page.contains(".SH EXTRA"), "{page}");
    for (heading, lines) in [
        (
            "DESCRIPTION",
            vec![
                "more: `fetchloom \\-\\-help` lists every command",
                "docs: https://nikhil\\-yn\\-aix.github.io/fetchloom/",
                "  fetchloom sync                  put the pinned files in data/",
            ],
        ),
        (
            "EXAMPLES",
            vec!["  fetchloom add iris    # in a project folder, pick an iris dataset"],
        ),
    ] {
        let body = section(heading);
        assert!(
            body.contains("\n.nf\n") && body.trim_end().ends_with("\n.fi"),
            "{heading} is filled:\n{body}"
        );
        for line in lines {
            assert!(
                body.lines().any(|found| found == line),
                "{heading} lacks {line:?}:\n{body}"
            );
        }
    }
}

/// the checked-in manual page is what the help renders. setting `FETCHLOOM_TEST_WRITE_MANUAL`
/// rewrites the page instead of checking it.
#[test]
fn the_manual_page_is_what_the_help_renders() {
    let page = rendered();
    if std::env::var_os("FETCHLOOM_TEST_WRITE_MANUAL").is_some() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/man/fetchloom.1");
        std::fs::write(path, &page).unwrap();
        return;
    }
    assert!(
        include_str!("../docs/man/fetchloom.1") == page,
        "docs/man/fetchloom.1 is not what the help renders: run \
         `FETCHLOOM_TEST_WRITE_MANUAL=1 cargo test --locked --lib manual` and commit the page"
    );
}
