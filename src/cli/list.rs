//! `fetchloom list`: the datasets a project has, with where each comes from, how much it holds
//! and where its files go. it reads data.toml and data.lock and changes nothing.

use std::borrow::Cow;
use std::fmt::Write as _;

use serde::Serialize;

use super::Context;
use crate::cache::Cache;
use crate::digest::Sha256;
use crate::error::Error;
use crate::output::plain;
use crate::plan;
use crate::project::lock::archives::{self, Archive, Pinned};
use crate::project::lock::{self, Lock, Locked};
use crate::project::manifest::{Entry, Manifest};
use crate::source::Access;
use crate::units;

#[derive(Serialize)]
pub(super) struct Report {
    datasets: Vec<Listed>,
}

#[derive(Serialize)]
struct Listed {
    name: String,
    /// where the dataset is fetched from.
    #[serde(rename = "ref")]
    reference: String,
    /// the version data.lock pins, or none before the dataset is locked.
    resolved: Option<String>,
    files: Option<u64>,
    bytes: Option<u64>,
    folder: String,
    /// whether `fetchloom drop` freed it on this machine, so a plain sync leaves it out. only a
    /// dropped dataset says so.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    dropped: bool,
    /// the part of its file list that data.lock names and that is not beside it, so the dataset
    /// waits. only a waiting dataset says so.
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting: Option<String>,
    /// whether `folder` is the usual `data/<name>`, which a narrow table leaves to the name.
    #[serde(skip)]
    usual_folder: bool,
    title: Option<String>,
    license: Option<String>,
    doi: Option<String>,
    /// who may read the data, as its source said: a hint for sharing it, `unknown` when the
    /// source said nothing.
    access: Option<Access>,
    /// each source file data.lock pins, named so because `files` is the count.
    locked_files: Option<Vec<ListedFile>>,
    /// for a fetched dataset data.lock pins, whether a sync downloaded its files: false while only
    /// the size and SHA-256 or MD5 its source states pin them.
    downloaded: Option<bool>,
    /// what pins the files of a dataset not downloaded yet, such as its source's MD5.
    #[serde(skip)]
    pinned_by: Option<&'static str>,
    /// the files `files` and `bytes` count, by their paths in the dataset's folder, with their
    /// sizes.
    #[serde(skip)]
    held: Option<Vec<(String, u64)>>,
}

#[derive(Serialize)]
struct ListedFile {
    path: String,
    size: u64,
    sha256: Sha256,
    /// the link the file downloads from, or none when it holds a login, a secret or a character
    /// no line may hold, as `export` leaves it out.
    url: Option<String>,
}

pub(super) fn run(context: &Context, name: Option<&str>) -> Result<Report, Error> {
    let project = super::project::find(context)?;
    let (_, manifest) = project.manifest()?;
    if let Some(name) = name {
        super::project::known(&manifest, name, "list")?;
    }
    let lock = match name {
        Some(name) => project
            .lock_only(&|other| other == name)?
            .map(|(lock, _)| lock),
        None => project.lock()?,
    }
    .unwrap_or_default();
    let output = &context.output;
    let cache = super::peek_cache().ok();
    let mut report = report(&manifest, &lock, cache.as_ref(), name, output.json());
    let dropped = project.dropped();
    for dataset in &mut report.datasets {
        dataset.dropped = dropped.contains(&dataset.name);
        dataset.waiting = lock
            .waits(&dataset.name)
            .map(|waiting| waiting.part.clone());
    }
    let waiting: Vec<_> = lock.still_waiting().cloned().collect();
    super::project::tell_waiting(output, &waiting, &super::sync::Scope::All);
    if name.is_some() {
        // `--json` prints the report alone, so the lines for a person are not built
        if let Some(dataset) = report.datasets.first()
            && !output.json()
        {
            print_files(output, dataset);
        }
    } else if report.datasets.is_empty() {
        output.done("Ok", "data.toml has no datasets yet");
        output.hint(&format!(
            "add one with `{}`, or find one with `fetchloom search <words>`",
            crate::suggested::command("add <link>")
        ));
    } else {
        let marks = Marks {
            dot: output.dot(),
            more: output.more(),
        };
        output.answer(&table(&report.datasets, output.answer_width(), marks));
    }
    Ok(report)
}

/// one dataset's files on stdout, a path and a size per line. the heading is an aside for a
/// person, since data.lock and `--json` keep what it says.
fn print_files(output: &crate::output::Output, dataset: &Listed) {
    if let Some(part) = &dataset.waiting {
        // the warning above says how to bring the list back
        output.mark(
            "Waiting",
            &format!("{} · its file list {part} is not there", dataset.name),
        );
        return;
    }
    let Some(files) = &dataset.held else {
        // a state not reached yet is a difference, as status shows it, never an `Ok`
        {
            output.mark(
                "Unlocked",
                &format!("{} · data.lock has no pin of it yet", dataset.name),
            );
            output.hint(&format!(
                "run `{}` to lock it and fetch its files",
                crate::suggested::command("sync")
            ));
        }
        return;
    };
    output.aside(&heading(dataset));
    if files.is_empty() {
        output.done("Ok", &format!("{} has no files", dataset.name));
    } else {
        output.answer(&file_lines(files));
    }
    if let Some(by) = dataset.pinned_by {
        output.mark(
            "To download",
            &format!(
                "{} · pinned by its source's {by}, not downloaded yet; `{}` downloads and checks it",
                dataset.name,
                crate::suggested::command(&format!("sync {}", dataset.name))
            ),
        );
    }
}

fn heading(dataset: &Listed) -> String {
    let mut facts = vec![dataset.name.clone()];
    facts.extend(Some(source(dataset)).filter(|source| !source.is_empty()));
    facts.extend(dataset.title.clone());
    if let (Some(files), Some(bytes)) = (dataset.files, dataset.bytes) {
        facts.push(format!(
            "{} \u{b7} {}",
            units::count(files, "file", "files"),
            units::size(bytes)
        ));
    }
    facts.extend(
        dataset
            .license
            .as_deref()
            .map(|license| format!("license {}", license_shown(license))),
    );
    facts.extend(dataset.doi.as_ref().map(|doi| format!("doi {doi}")));
    facts.join(" \u{b7} ")
}

/// a path and a size per line, the sizes right-aligned so their units line up.
fn file_lines(files: &[(String, u64)]) -> String {
    let width = files
        .iter()
        .map(|(path, _)| units::columns(path))
        .max()
        .unwrap_or_default();
    let sizes: Vec<String> = files.iter().map(|(_, size)| units::size(*size)).collect();
    let widest = sizes.iter().map(String::len).max().unwrap_or_default();
    files
        .iter()
        .zip(&sizes)
        .map(|((path, _), size)| {
            let pad = width - units::columns(path);
            format!("{path}{:pad$}  {size:>widest$}", "")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// the files the fetched dataset `name` puts in its folder, by their paths there. an archive counts
/// as the files its members table keeps of what `cache` recorded, or else as itself, every part. a
/// members table that does not fit the pin leaves every pinned file as it is.
fn held(
    manifest: &Manifest,
    name: &str,
    locked: &Locked,
    cache: Option<&Cache>,
) -> Vec<(String, u64)> {
    let mut held = Vec::new();
    each_held(manifest, name, locked, cache, &mut |path, size| {
        held.push((path.to_owned(), size));
    });
    held.sort();
    held
}

/// how many files [`held`] lists, and their bytes, without their paths.
fn held_total(
    manifest: &Manifest,
    name: &str,
    locked: &Locked,
    cache: Option<&Cache>,
) -> (u64, u64) {
    let mut totals = (0, 0);
    each_held(manifest, name, locked, cache, &mut |_, size| {
        totals = counted(totals, size);
    });
    totals
}

fn counted((files, bytes): (u64, u64), size: u64) -> (u64, u64) {
    (files + 1, bytes.saturating_add(size))
}

/// calls `each` for every file [`held`] lists, with its path in the folder and size, in no order.
fn each_held(
    manifest: &Manifest,
    name: &str,
    locked: &Locked,
    cache: Option<&Cache>,
    each: &mut dyn FnMut(&str, u64),
) {
    let as_pinned = |each: &mut dyn FnMut(&str, u64)| {
        for file in &locked.files {
            each(&file.path, file.size);
        }
    };
    let Some(source) = manifest.datasets.get(name).map(|entry| &entry.source) else {
        as_pinned(each);
        return;
    };
    let folder = plan::folder(manifest, name);
    let members = |archive: &Archive<'_>| cache.and_then(|cache| archive.recorded(cache));
    let mut planned = plan::Plan::default();
    let expanded = plan::expand(
        &mut planned,
        name,
        &folder,
        false,
        &locked.files,
        &source.members,
        &members,
    );
    if expanded.is_err() {
        as_pinned(each);
        return;
    }
    for target in &planned.targets {
        let path = target.path.as_str();
        let inside = path
            .strip_prefix(folder.as_str())
            .and_then(|path| path.strip_prefix('/'))
            .unwrap_or(path);
        each(inside, target.size);
    }
    for pinned in archives::pinned(&locked.files) {
        if let Pinned::Archive(archive) = pinned
            && planned
                .unknown
                .iter()
                .any(|(_, file)| file.path == archive.file.path)
        {
            for file in archive.files() {
                each(&file.path, file.size);
            }
        }
    }
}

/// what a list shows, so that it builds only that.
#[derive(Clone, Copy)]
struct View<'n> {
    /// the one dataset `list <name>` shows, or none for every dataset.
    name: Option<&'n str>,
    /// whether each dataset's files go in by path, as `list <name>` shows them to a person.
    paths: bool,
    /// whether each dataset's pinned files go in, as `--json` gives them.
    pinned: bool,
}

fn report(
    manifest: &Manifest,
    lock: &Lock,
    cache: Option<&Cache>,
    name: Option<&str>,
    json: bool,
) -> Report {
    let view = View {
        name,
        paths: name.is_some() && !json,
        pinned: json,
    };
    listed(manifest, lock, cache, view)
}

fn listed(manifest: &Manifest, lock: &Lock, cache: Option<&Cache>, view: View<'_>) -> Report {
    let chosen: Vec<(&String, &Entry)> = match view.name {
        Some(name) => manifest.datasets.get_key_value(name).into_iter().collect(),
        None => manifest.datasets.iter().collect(),
    };
    let datasets = chosen
        .into_iter()
        .map(|(name, entry)| {
            let locked = lock.get(name);
            let stated = lock.stated(name);
            let (held, totals) = match locked {
                Some(locked) if view.paths => {
                    let held = held(manifest, name, locked, cache);
                    let totals = held.iter().map(|(_, size)| *size).fold((0, 0), counted);
                    (Some(held), Some(totals))
                }
                Some(locked) => (None, Some(held_total(manifest, name, locked, cache))),
                None => match stated {
                    Some(stated) => (
                        view.paths.then(|| {
                            stated
                                .files
                                .iter()
                                .map(|file| (file.path.clone(), file.size))
                                .collect()
                        }),
                        Some((stated.files.len() as u64, stated.bytes())),
                    ),
                    None => (None, None),
                },
            };
            let pinned = locked.or(stated.map(|stated| &stated.pin));
            let folder = plan::folder(manifest, name);
            Listed {
                name: name.clone(),
                reference: crate::shown::mask_secrets(&entry.source.reference).into_owned(),
                resolved: pinned.map(|locked| locked.resolved.clone()),
                files: totals.map(|(files, _)| files),
                bytes: totals.map(|(_, bytes)| bytes),
                usual_folder: folder == format!("{}/{name}", manifest.data_dir),
                folder,
                dropped: false,
                waiting: None,
                title: pinned.and_then(|locked| locked.title.clone()),
                license: pinned.and_then(|locked| locked.license.clone()),
                doi: pinned.and_then(|locked| locked.doi.clone()),
                access: pinned.map(|locked| locked.access),
                downloaded: pinned.map(|_| stated.is_none()),
                pinned_by: stated.map(lock::Stated::digests),
                locked_files: locked.filter(|_| view.pinned).map(locked_files),
                held,
            }
        })
        .collect();
    Report { datasets }
}

/// the files `--json` lists for a dataset, with the links they download from.
fn locked_files(locked: &Locked) -> Vec<ListedFile> {
    locked
        .files
        .iter()
        .map(|file| ListedFile {
            path: file.path.clone(),
            size: file.size,
            sha256: file.sha256,
            url: super::export::link(&file.url).ok(),
        })
        .collect()
}

/// a license longer than this is cut, so one long statement does not push the table off screen.
const LICENSE: usize = 32;

/// a license as `list` shows it. a creative commons license's link, as arXiv states one, shows as
/// its id, such as `CC-BY-NC-ND-4.0`, which a column holds whole. any other license shows as
/// data.lock has it.
fn license_shown(license: &str) -> Cow<'_, str> {
    creative_commons(license).map_or(Cow::Borrowed(license), Cow::Owned)
}

/// the id of the creative commons license `link` names, as `CC-BY-SA-3.0-US` for
/// `http://creativecommons.org/licenses/by-sa/3.0/us/` or `CC0-1.0`. none for other text.
fn creative_commons(link: &str) -> Option<String> {
    let url = url::Url::parse(link.trim()).ok()?;
    let host = url.host_str()?;
    if !matches!(url.scheme(), "http" | "https")
        || !matches!(host, "creativecommons.org" | "www.creativecommons.org")
    {
        return None;
    }
    let parts: Vec<&str> = url
        .path_segments()?
        .filter(|part| !part.is_empty())
        .collect();
    // the deed and the legal code, in any language, name the same license
    let parts = match parts.split_last() {
        Some((last, rest)) if last.starts_with("legalcode") || last.starts_with("deed") => rest,
        _ => parts.as_slice(),
    };
    let version = |text: &str| {
        text.split_once('.').is_some_and(|(major, minor)| {
            [major, minor]
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        })
    };
    match parts {
        ["publicdomain", "zero", number] if version(number) => Some(format!("CC0-{number}")),
        ["licenses", terms, number, port @ ..]
            if version(number)
                && port.len() <= 1
                && port
                    .iter()
                    .all(|port| port.bytes().all(|byte| byte.is_ascii_alphabetic()))
                && terms
                    .to_ascii_uppercase()
                    .split('-')
                    .all(|term| matches!(term, "BY" | "NC" | "ND" | "SA")) =>
        {
            let mut id = format!("CC-{}-{number}", terms.to_ascii_uppercase());
            for port in port {
                id.push('-');
                id.push_str(&port.to_ascii_uppercase());
            }
            Some(id)
        }
        _ => None,
    }
}

/// the marks the table writes itself, in ascii where the terminal or locale shows no unicode.
/// they are what separates a file count from its size and what ends a license that was cut short.
#[derive(Clone, Copy)]
struct Marks {
    dot: &'static str,
    more: &'static str,
}

/// the narrowest a cut source gets before it gives way whole.
const SOURCE: usize = 16;

/// which folders a row shows. a dataset kept out of the data folder always says so.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Folders {
    All,
    /// all but the usual `data/<name>`, which the name tells.
    Unusual,
    None,
}

/// the datasets in aligned columns, a line each for `grep`. on a narrow terminal things give way
/// in order: usual folders go, the source is cut to [`SOURCE`], then the license, the folders and
/// the source go, and then [`folded`] lays out the rows. while the folders show, a name wider than
/// half the width takes a line of its own above its row before anything gives way, so one long
/// name leaves the rest their columns.
fn table(datasets: &[Listed], width: Option<usize>, marks: Marks) -> String {
    let names: Vec<Cow<'_, str>> = datasets
        .iter()
        .map(|dataset| plain(&dataset.name))
        .collect();
    let half = width.unwrap_or(usize::MAX) / 2;
    let long = |line: &str| units::columns(line) > half && names.iter().any(|name| name == line);
    let widest = |text: &str| {
        let rows = text.lines().filter(|line| !long(line));
        rows.map(units::columns).max().unwrap_or_default()
    };
    let full = columns(
        datasets,
        (Some(usize::MAX), usize::MAX),
        (Folders::All, true),
        marks,
    );
    let Some(width) = width.filter(|width| widest(&full) > *width) else {
        return full;
    };
    let sources = datasets
        .iter()
        .map(|dataset| units::columns(&source(dataset)))
        .max()
        .unwrap_or_default();
    let lifts = names.iter().any(|name| units::columns(name) > half)
        && names.iter().any(|name| units::columns(name) <= half);
    for shown in [
        (Folders::Unusual, true),
        (Folders::Unusual, false),
        (Folders::None, false),
    ] {
        let lifted: &[usize] = if lifts && shown.0 == Folders::Unusual {
            &[usize::MAX, half]
        } else {
            &[usize::MAX]
        };
        for &names in lifted {
            let whole = columns(datasets, (Some(usize::MAX), names), shown, marks);
            let over = widest(&whole).saturating_sub(width);
            if over == 0 {
                return whole;
            }
            if sources.saturating_sub(over) >= SOURCE {
                let cut = columns(datasets, (Some(sources - over), names), shown, marks);
                if widest(&cut) <= width {
                    return cut;
                }
            }
        }
    }
    let plain = columns(
        datasets,
        (None, usize::MAX),
        (Folders::Unusual, false),
        marks,
    );
    if widest(&plain) <= width {
        return plain;
    }
    folded(datasets, width, marks)
}

/// the datasets at a terminal `width`, as search folds rows: each name beside its contents, and an
/// unusual folder beside them or indented below. a name too wide takes a line, with the rest
/// below.
fn folded(datasets: &[Listed], width: usize, marks: Marks) -> String {
    let rows: Vec<(Cow<'_, str>, String, String)> = datasets
        .iter()
        .map(|dataset| {
            (
                plain(&dataset.name),
                contents(dataset, marks),
                folder(dataset, Folders::Unusual),
            )
        })
        .collect();
    let contents_width = rows
        .iter()
        .map(|(_, contents, _)| units::columns(contents))
        .max()
        .unwrap_or_default();
    let beside = |name: &str| units::columns(name) + 2 + contents_width <= width;
    let named = rows
        .iter()
        .filter(|(name, ..)| beside(name))
        .map(|(name, ..)| units::columns(name))
        .max()
        .unwrap_or_default();
    let spaces = |count: usize| " ".repeat(count);
    let mut lines = Vec::new();
    for (name, contents, folder) in &rows {
        if beside(name) {
            let head = format!("{name}{}  {contents}", spaces(named - units::columns(name)));
            let line = format!(
                "{head}{}  {folder}",
                spaces(contents_width - units::columns(contents))
            );
            if folder.is_empty() {
                lines.push(head);
            } else if units::columns(&line) <= width {
                lines.push(line);
            } else {
                lines.extend([head, format!("  {folder}")]);
            }
        } else {
            lines.push(name.clone().into_owned());
            let rest = format!("  {contents}  {folder}");
            if folder.is_empty() {
                lines.push(format!("  {contents}"));
            } else if units::columns(&rest) <= width {
                lines.push(rest);
            } else {
                lines.extend([format!("  {contents}"), format!("  {folder}")]);
            }
        }
    }
    lines.join("\n")
}

/// what a dataset holds, as its row says it. that is its files and bytes, or why it has none
/// yet, and that it is dropped here, which leaves the folder column to the datasets that have a
/// folder.
fn contents(dataset: &Listed, marks: Marks) -> String {
    let held = held_here(dataset, marks);
    if dataset.dropped {
        return format!("{held}, dropped here");
    }
    held
}

/// what a dataset holds, as [`contents`] says it.
fn held_here(dataset: &Listed, marks: Marks) -> String {
    match (dataset.files, dataset.bytes) {
        (Some(files), Some(bytes)) if dataset.downloaded == Some(false) => format!(
            "{} {} {}, not downloaded yet",
            units::count(files, "file", "files"),
            marks.dot,
            units::size(bytes)
        ),
        (Some(files), Some(bytes)) => format!(
            "{} {} {}",
            units::count(files, "file", "files"),
            marks.dot,
            units::size(bytes)
        ),
        _ if dataset.waiting.is_some() => "waiting for its file list".to_owned(),
        _ => "not locked yet".to_owned(),
    }
}

/// where a dataset's files are, as its row says it, when `folders` shows that folder.
fn folder(dataset: &Listed, folders: Folders) -> String {
    if dataset.dropped {
        String::new()
    } else if folders == Folders::All || (folders == Folders::Unusual && !dataset.usual_folder) {
        plain(&dataset.folder).into_owned()
    } else {
        String::new()
    }
}

/// where a dataset comes from: its reference.
fn source(dataset: &Listed) -> String {
    plain(&dataset.reference).into_owned()
}

/// the rows, aligned. the source is cut in the middle to `source` columns, or left out with none.
/// a name wider than `names` goes on a line of its own above its row. then come the folders and
/// whether the license shows.
fn columns(
    datasets: &[Listed],
    (source, names): (Option<usize>, usize),
    (folders, with_license): (Folders, bool),
    marks: Marks,
) -> String {
    let licensed = with_license && datasets.iter().any(|dataset| dataset.license.is_some());
    let mut rows: Vec<Vec<String>> = datasets
        .iter()
        .map(|dataset| {
            let mut row = vec![plain(&dataset.name).into_owned()];
            if let Some(most) = source {
                row.push(units::clip_middle(&self::source(dataset), most, marks.more));
            }
            row.extend([contents(dataset, marks), folder(dataset, folders)]);
            if licensed {
                let license = dataset.license.as_deref().unwrap_or_default();
                row.push(units::clip(
                    &plain(&license_shown(license)),
                    LICENSE,
                    marks.more,
                ));
            }
            row
        })
        .collect();
    let lifted: Vec<Option<String>> = rows
        .iter_mut()
        .map(|row| (units::columns(&row[0]) > names).then(|| std::mem::take(&mut row[0])))
        .collect();
    // a column every row leaves empty, as the folders once each is the usual one, goes
    let width = rows.first().map_or(0, Vec::len);
    for column in (0..width).rev() {
        if rows.iter().all(|row| row[column].is_empty()) {
            for row in &mut rows {
                row.remove(column);
            }
        }
    }
    let last = rows.first().map_or(0, Vec::len).saturating_sub(1);
    let widths: Vec<usize> = (0..last)
        .map(|column| {
            rows.iter()
                .map(|row| units::columns(&row[column]))
                .max()
                .unwrap_or_default()
        })
        .collect();
    let mut text = String::new();
    for (row, name) in rows.iter().zip(&lifted) {
        if !text.is_empty() {
            text.push('\n');
        }
        if let Some(name) = name {
            text.push_str(name);
            text.push('\n');
        }
        for (column, width) in widths.iter().enumerate() {
            let cell = &row[column];
            let pad = width - units::columns(cell);
            let _ = write!(text, "{cell}{:pad$}  ", "");
        }
        text.push_str(&row[last]);
        // a dataset with no license leaves no spaces at the end of its line
        let kept = text.trim_end_matches(' ').len();
        text.truncate(kept);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNICODE: Marks = Marks {
        dot: "\u{b7}",
        more: "\u{2026}",
    };

    #[test]
    fn one_dataset_lists_a_path_and_a_size_per_line() {
        let files = [
            ("iris.csv".to_owned(), 4551),
            ("docs/readme.txt".to_owned(), 12),
        ];
        assert_eq!(
            file_lines(&files),
            "iris.csv         4.4 KiB\ndocs/readme.txt     12 B"
        );
        let wide = [
            ("鸢尾花/数据.csv".to_owned(), 4551),
            ("docs/readme.txt".to_owned(), 12),
        ];
        assert_eq!(
            file_lines(&wide),
            "鸢尾花/数据.csv  4.4 KiB\ndocs/readme.txt     12 B",
            "a wide character takes two columns"
        );
    }

    #[test]
    fn the_heading_names_the_dataset_beside_its_license() {
        let mut dataset = Listed {
            reference: "hf:datasets/scikit-learn/iris".to_owned(),
            files: Some(4),
            bytes: Some(18_534),
            ..zenodo("iris", Some("cc0-1.0"))
        };
        assert_eq!(
            heading(&dataset),
            "iris · hf:datasets/scikit-learn/iris · 4 files · 18.1 KiB · license cc0-1.0"
        );
        dataset.title = Some("Iris Species".to_owned());
        dataset.doi = Some("10.5281/zenodo.1".to_owned());
        assert_eq!(
            heading(&dataset),
            "iris · hf:datasets/scikit-learn/iris · Iris Species · 4 files · 18.1 KiB · license cc0-1.0 · doi 10.5281/zenodo.1"
        );
    }

    #[test]
    fn locked_and_unlocked_datasets_line_up() {
        let manifest = Manifest::parse(
            "[datasets.iris]\nref = \"zenodo:3608990\"\n\n[datasets.mnist-digits]\nref = \"hf:datasets/ylecun/mnist\"\n",
        )
        .unwrap();
        let report = report(&manifest, &Lock::default(), None, None, true);
        assert_eq!(
            table(&report.datasets, None, UNICODE),
            "iris          zenodo:3608990            not locked yet  data/iris\n\
             mnist-digits  hf:datasets/ylecun/mnist  not locked yet  data/mnist-digits"
        );
        assert_eq!(
            table(&report.datasets, Some(50), UNICODE),
            "iris          zenodo:3608990        not locked yet\n\
             mnist-digits  hf:datase…ecun/mnist  not locked yet",
            "a narrow terminal leaves out the usual folder, then cuts the source in the middle"
        );
    }

    /// a placed dataset of one file from zenodo, with `license`; a test changes what it is about.
    fn zenodo(name: &str, license: Option<&str>) -> Listed {
        Listed {
            name: name.to_owned(),
            reference: format!("zenodo:{}", name.len()),
            resolved: Some(format!("zenodo:{}@1", name.len())),
            files: Some(1),
            bytes: Some(4551),
            folder: format!("data/{name}"),
            dropped: false,
            waiting: None,
            usual_folder: true,
            title: None,
            license: license.map(str::to_owned),
            doi: None,
            access: Some(Access::Unknown),
            locked_files: Some(Vec::new()),
            downloaded: None,
            pinned_by: None,
            held: Some(Vec::new()),
        }
    }

    #[test]
    fn the_license_comes_last_and_gives_way_after_the_folder() {
        let listed = zenodo;
        let datasets = [
            listed("iris", Some("cc-by-4.0")),
            listed(
                "tweets",
                Some("Data files © Original Authors, as the description says"),
            ),
            listed("wine", None),
        ];
        assert_eq!(
            table(&datasets, None, UNICODE),
            "iris    zenodo:4  1 file · 4.4 KiB  data/iris    cc-by-4.0\n\
             tweets  zenodo:6  1 file · 4.4 KiB  data/tweets  Data files © Original Authors…\n\
             wine    zenodo:4  1 file · 4.4 KiB  data/wine"
        );
        assert_eq!(
            table(&datasets, Some(70), UNICODE),
            "iris    zenodo:4  1 file · 4.4 KiB  cc-by-4.0\n\
             tweets  zenodo:6  1 file · 4.4 KiB  Data files © Original Authors…\n\
             wine    zenodo:4  1 file · 4.4 KiB",
            "the usual folder, data/<name>, gives way first"
        );
        assert_eq!(
            table(&datasets, Some(40), UNICODE),
            "iris    zenodo:4  1 file · 4.4 KiB\n\
             tweets  zenodo:6  1 file · 4.4 KiB\n\
             wine    zenodo:4  1 file · 4.4 KiB",
            "then the license"
        );
        let ascii = Marks {
            dot: "-",
            more: "...",
        };
        assert_eq!(
            table(&datasets[1..2], None, ascii),
            "tweets  zenodo:6  1 file - 4.4 KiB  data/tweets  Data files © Original Authors...",
            "a terminal that shows only ascii gets its marks"
        );
        let mut wide = listed("iris", Some("cc-by-4.0"));
        wide.folder = "data/鸢尾花".to_owned();
        wide.usual_folder = false;
        let datasets = [wide, listed("wine", Some("cc-by-4.0"))];
        let shown = table(&datasets, None, UNICODE);
        let starts: Vec<usize> = shown
            .lines()
            .map(|line| console::measure_text_width(&line[..line.find("cc-by").unwrap()]))
            .collect();
        assert_eq!(
            starts[0], starts[1],
            "a wide character takes two columns:\n{shown}"
        );
    }

    /// one long link cuts its own column in the middle, keeping the source of every row, before
    /// the license gives way; the source keeps at least 16 columns.
    #[test]
    fn a_long_source_is_cut_in_the_middle() {
        let listed = |name: &str, reference: &str, license: Option<&str>| Listed {
            reference: reference.to_owned(),
            ..zenodo(name, license)
        };
        let datasets = [
            listed(
                "iris",
                "https://zenodo.org/records/3608990/files/iris-measurements.csv",
                Some("cc0-1.0"),
            ),
            listed("wine", "zenodo:1", None),
        ];
        assert_eq!(
            table(&datasets, Some(80), UNICODE),
            "iris  https://zenodo.org/reco…s/iris-measurements.csv  1 file · 4.4 KiB  cc0-1.0\n\
             wine  zenodo:1                                         1 file · 4.4 KiB"
        );
        assert_eq!(
            table(&datasets, Some(40), UNICODE),
            "iris  https:/…ents.csv  1 file · 4.4 KiB\n\
             wine  zenodo:1          1 file · 4.4 KiB"
        );
        let ascii = Marks {
            dot: "-",
            more: "...",
        };
        assert_eq!(
            table(&datasets[..1], Some(40), ascii),
            "iris  https:...nts.csv  1 file - 4.4 KiB",
            "a terminal that shows only ascii gets three dots"
        );
        let mut tiny = listed("tiny", "zenodo:1", None);
        tiny.folder = "data/small/tiny".to_owned();
        tiny.usual_folder = false;
        let long = listed(
            "a-very-long-dataset-name-for-testing",
            "https://zenodo.org/records/3608990/files/iris-measurements.csv",
            None,
        );
        assert_eq!(
            table(&[long, tiny], Some(80), UNICODE),
            "a-very-long-dataset-name-for-testing  https://zen…urements.csv  1 file · 4.4 KiB\n\
             tiny                                  zenodo:1                  1 file · 4.4 KiB",
            "every folder gives way before the source does"
        );
    }

    /// a usual folder, data/<name>, repeats the name, while the source is the one column nothing
    /// else tells, so at 80 columns the source stays whole and the usual folder gives way. `list -h`
    /// says so, rather than promise a folder a narrow screen leaves out.
    #[test]
    fn a_narrow_screen_leaves_out_a_usual_folder_as_the_help_says() {
        let listed = |name: &str, reference: &str| Listed {
            reference: reference.to_owned(),
            ..zenodo(name, None)
        };
        let datasets = [
            listed("measurements", "local"),
            listed("table", "http://127.0.0.1:18871/files/set1/table.csv"),
        ];
        let narrow = table(&datasets, Some(80), UNICODE);
        assert!(!narrow.contains("data/table"), "{narrow}");
        assert!(
            narrow.contains("http://127.0.0.1:18871/files/set1/table.csv"),
            "{narrow}"
        );
        assert!(table(&datasets, Some(120), UNICODE).contains("data/table"));
        let about = super::super::args::command()
            .find_subcommand("list")
            .and_then(|list| list.get_about().map(ToString::to_string))
            .unwrap_or_default();
        assert!(about.contains("if there is room, folder"), "{about}");
    }

    /// a name wider than half the terminal takes a line of its own above its row, so the other
    /// rows keep their sources whole.
    #[test]
    fn a_name_wider_than_half_the_terminal_leaves_the_rest_their_columns() {
        let listed = |name: &str, reference: &str, bytes: u64| Listed {
            reference: reference.to_owned(),
            bytes: Some(bytes),
            ..zenodo(name, None)
        };
        let long = "a".repeat(64);
        let datasets = [
            listed(&long, "http://127.0.0.1:18871/files/hello.txt", 6),
            listed("nums", "http://127.0.0.1:18871/files/numbers.txt", 8909),
        ];
        assert_eq!(
            table(&datasets, Some(80), UNICODE),
            format!(
                "{long}\n      http://127.0.0.1:18871/files/hello.txt    1 file · 6 B\n\
                 nums  http://127.0.0.1:18871/files/numbers.txt  1 file · 8.7 KiB"
            )
        );
    }

    /// a dataset dropped here says so beside what it holds, so the other rows keep their sources
    /// whole and lose only their usual folders, as with no dropped dataset at all.
    #[test]
    fn a_dropped_dataset_takes_no_folder_column_from_the_rest() {
        let listed = |name: &str, reference: &str, bytes: u64| Listed {
            reference: reference.to_owned(),
            bytes: Some(bytes),
            ..zenodo(name, None)
        };
        let nums = listed("nums", "http://127.0.0.1:18871/files/numbers.txt", 8909);
        let mut table_set = listed("table", "http://127.0.0.1:18871/files/set1/table.csv", 8);
        table_set.dropped = true;
        assert_eq!(
            table(&[nums, table_set], Some(80), UNICODE),
            "nums   http://127.0.0.1:18871/files/numbers.txt     1 file · 8.7 KiB\n\
             table  http://127.0.0.1:18871/files/set1/table.csv  1 file · 8 B, dropped here"
        );
    }

    /// arXiv's creative commons license links show by their id, whole, piped or not, and in the
    /// heading; other licenses show as data.lock has them, and `--json` keeps the link.
    #[test]
    fn a_creative_commons_link_shows_as_its_id() {
        let listed = |name: &str, license: &str| Listed {
            reference: format!("arxiv:{name}"),
            ..zenodo(name, Some(license))
        };
        let datasets = [
            listed("a", "http://creativecommons.org/licenses/by-nc-nd/4.0/"),
            listed("b", "https://creativecommons.org/licenses/by/4.0/legalcode"),
            listed("c", "http://creativecommons.org/licenses/by-sa/3.0/us/"),
            listed("d", "http://creativecommons.org/publicdomain/zero/1.0/"),
            listed("e", "http://arxiv.org/licenses/nonexclusive-distrib/1.0/"),
            listed("f", "ODC-By-1.0"),
        ];
        let shown = table(&datasets, None, UNICODE);
        let licenses: Vec<&str> = shown
            .lines()
            .map(|line| line.rsplit("  ").next().unwrap_or_default())
            .collect();
        assert_eq!(
            licenses,
            [
                "CC-BY-NC-ND-4.0",
                "CC-BY-4.0",
                "CC-BY-SA-3.0-US",
                "CC0-1.0",
                "http://arxiv.org/licenses/nonexc\u{2026}",
                "ODC-By-1.0",
            ],
            "{shown}"
        );
        assert_eq!(
            heading(&datasets[0]),
            "a \u{b7} arxiv:a \u{b7} 1 file \u{b7} 4.4 KiB \u{b7} license CC-BY-NC-ND-4.0"
        );
        let value = serde_json::to_value(&datasets[0]).unwrap();
        assert_eq!(
            value["license"],
            "http://creativecommons.org/licenses/by-nc-nd/4.0/"
        );
    }

    /// a license a cloned data.lock or a server gives cannot steer the terminal: every cell from
    /// the project shows its control characters as escapes, in the table and the folded one.
    #[test]
    fn every_cell_shows_its_control_characters_escaped() {
        let dataset = Listed {
            reference: "https://lab.example/x\u{1b}[2J".to_owned(),
            folder: "data/ir\u{9b}is".to_owned(),
            usual_folder: false,
            ..zenodo("iris", Some("\u{1b}]0;TITLE\u{7}\u{9b}31m"))
        };
        let full = table(std::slice::from_ref(&dataset), None, UNICODE);
        assert!(
            full.ends_with("  \\u{1b}]0;TITLE\\u{7}\\u{9b}31m"),
            "{full:?}"
        );
        for width in [None, Some(60), Some(24)] {
            let shown = table(std::slice::from_ref(&dataset), width, UNICODE);
            assert!(
                shown
                    .lines()
                    .all(|line| !line.contains(crate::name::is_control)),
                "{shown:?}"
            );
        }
    }

    /// a row still wider than the terminal once the source and the license gave way puts its
    /// folder on an indented line of its own, as search puts facts below. a name too wide to stand
    /// beside its size takes a line of its own, whole, with the rest below it. a row that fits
    /// stays as it is.
    #[test]
    fn a_row_too_wide_for_the_terminal_puts_its_folder_below() {
        let listed = |name: &str| zenodo(name, None);
        let mut stations = listed("field-station-measurements");
        stations.folder = "data/field-station".to_owned();
        stations.usual_folder = false;
        let datasets = [stations, listed("iris")];
        assert_eq!(
            table(&datasets, Some(50), UNICODE),
            "field-station-measurements  1 file · 4.4 KiB\n  data/field-station\n\
             iris                        1 file · 4.4 KiB"
        );
        assert_eq!(
            table(&datasets, Some(40), UNICODE),
            "field-station-measurements\n  1 file · 4.4 KiB  data/field-station\n\
             iris  1 file · 4.4 KiB"
        );
        for width in [40, 50] {
            let shown = table(&datasets, Some(width), UNICODE);
            assert!(
                shown.lines().all(|line| units::columns(line) <= width),
                "{shown}"
            );
        }
    }

    /// files a members table leaves out do not count, `list <name>` names the rest by their paths
    /// there, and an archive not yet unpacked here counts as itself.
    #[test]
    fn an_archive_counts_as_the_files_it_places() {
        use crate::cache::Member;
        use crate::project::lock::LockedFile;
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let member = |path: &str, size| Member {
            path: path.to_owned(),
            size,
            sha256: crate::digest::sha256(path.as_bytes()),
        };
        let zip = crate::digest::sha256(b"shapes.zip");
        let members = [
            member("shapes/a.png", 1000),
            member("shapes/b.png", 2000),
            member("shapes/labels.csv", 24),
        ];
        let tree = cache.record_unpacked(&zip, &members).unwrap();
        let file = |path: &str, size, sha256, unpacks_to| LockedFile {
            path: path.to_owned(),
            size,
            sha256,
            md5: None,
            url: String::new(),
            unpacks_to,
        };
        let locked = |name: &str, files| Locked {
            name: name.to_owned(),
            reference: format!("https://example.org/{name}.zip"),
            spec: String::new(),
            at: None,
            extract: true,
            decompress: false,
            web_page: false,
            resolved: String::new(),
            title: None,
            license: None,
            doi: None,
            access: Access::Unknown,
            timestamp: String::new(),
            files,
        };
        let never = crate::digest::sha256(b"never unpacked");
        let lock = Lock {
            datasets: vec![
                locked("images", vec![file("shapes.zip", 3776, zip, Some(tree))]),
                locked(
                    "other",
                    vec![file(
                        "other.zip",
                        512,
                        crate::digest::sha256(b"o"),
                        Some(never),
                    )],
                ),
            ],
            ..Lock::default()
        };
        let manifest = Manifest::parse(
            "[datasets.images]\nref = \"https://example.org/images.zip\"\n\n[datasets.images.members.\"shapes.zip\"]\nexclude = [\"shapes/b.png\"]\n\n[datasets.other]\nref = \"https://example.org/other.zip\"\n",
        )
        .unwrap();
        let report = report(&manifest, &lock, Some(&cache), None, true);
        assert_eq!(
            table(&report.datasets, None, UNICODE),
            "images  https://example.org/images.zip  2 files · 1.0 KiB  data/images\n\
             other   https://example.org/other.zip   1 file · 512 B     data/other"
        );
        let one = super::report(&manifest, &lock, Some(&cache), Some("images"), false);
        let images = one.datasets[0].held.as_deref().unwrap_or_default();
        assert_eq!(file_lines(images), "a.png       1000 B\nlabels.csv    24 B");
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(
            (
                &value["datasets"][0]["files"],
                &value["datasets"][0]["bytes"]
            ),
            (&serde_json::json!(2), &serde_json::json!(1024))
        );
        assert_eq!(
            value["datasets"][0]["locked_files"][0]["path"],
            "shapes.zip"
        );
    }

    /// a project with one dataset of each kind a list shows. one has a link holding a secret, one
    /// is not locked, one is an archive this machine recorded with a members table, and one is an
    /// archive it never unpacked. the cache that recorded them comes with the project.
    fn every_kind() -> (Manifest, Lock, tempfile::TempDir, Cache) {
        use crate::project::lock::LockedFile;
        let manifest = Manifest::parse(concat!(
            "[datasets.iris]\nref = \"https://example.org/iris.csv?token=abc\"\n\n",
            "[datasets.later]\nref = \"zenodo:3\"\n\n",
            "[datasets.pets]\nref = \"zenodo:2\"\n\n",
            "[datasets.pets.members.\"pets.zip\"]\nexclude = [\"notes.txt\"]\n\n",
            "[datasets.scans]\nref = \"zenodo:5\"\n",
        ))
        .unwrap();
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::open(folder.path().join("cache")).unwrap();
        let member = |path: &str, size: u64| crate::cache::Member {
            path: path.to_owned(),
            size,
            sha256: crate::digest::sha256(path.as_bytes()),
        };
        let pets_zip = crate::digest::sha256(b"pets.zip");
        let tree = cache
            .record_unpacked(
                &pets_zip,
                &[
                    member("images/cat.jpg", 3_000),
                    member("images/dog.jpg", 5_000),
                    member("notes.txt", 20),
                ],
            )
            .unwrap();
        let file = |path: &str, size: u64, query: &str| LockedFile {
            path: path.to_owned(),
            size,
            sha256: crate::digest::sha256(path.as_bytes()),
            md5: None,
            url: format!("https://example.org/{path}{query}"),
            unpacks_to: None,
        };
        let pinned = |name: &str, files: Vec<LockedFile>| {
            let source = &manifest.datasets[name].source;
            Locked {
                name: name.to_owned(),
                reference: source.reference.clone(),
                spec: crate::project::lock::spec(source),
                at: None,
                extract: source.extract,
                decompress: source.decompress,
                web_page: false,
                resolved: format!("{name}-v1"),
                title: Some(format!("the {name} set")),
                license: Some("cc-by-4.0".to_owned()),
                doi: None,
                access: Access::Unknown,
                timestamp: "2026-01-01T00:00:00Z".to_owned(),
                files,
            }
        };
        let recorded = LockedFile {
            sha256: pets_zip,
            unpacks_to: Some(tree),
            ..file("pets.zip", 4_000, "")
        };
        let never = LockedFile {
            unpacks_to: Some(crate::digest::sha256(b"never unpacked")),
            ..file("scans.zip", 60_000, "")
        };
        let lock = Lock {
            datasets: vec![
                pinned(
                    "iris",
                    vec![
                        file("iris.csv", 4_551, "?token=abc"),
                        file("readme.txt", 12, ""),
                    ],
                ),
                pinned("pets", vec![recorded, file("labels.csv", 30, "")]),
                pinned("scans", vec![never]),
            ],
            stated: Vec::new(),
            waiting: Vec::new(),
        };
        (manifest, lock, folder, cache)
    }

    /// the views are every dataset or one, each for a person or as `--json`.
    #[test]
    fn each_view_lists_what_the_whole_list_has() {
        let (manifest, lock, _folder, cache) = every_kind();
        let shown =
            |name: Option<&str>, json: bool| report(&manifest, &lock, Some(&cache), name, json);
        let each = |report: &Report| -> Vec<String> {
            let value = serde_json::to_value(report).unwrap();
            value["datasets"]
                .as_array()
                .unwrap()
                .iter()
                .map(serde_json::Value::to_string)
                .collect()
        };
        let expected = [
            r#"{"access":"unknown","bytes":4563,"doi":null,"downloaded":true,"files":2,"folder":"data/iris","license":"cc-by-4.0","locked_files":[{"path":"iris.csv","sha256":"ab7cabb5c193f27616d6c479b5880441ab13117bebe91fdddc797bdfe88d3e08","size":4551,"url":null},{"path":"readme.txt","sha256":"9e6e4772050998a5c0dc3c61acf3dab0a7e594566171fa5746d6b62f9598efb6","size":12,"url":"https://example.org/readme.txt"}],"name":"iris","ref":"https://example.org/iris.csv?token=***","resolved":"iris-v1","title":"the iris set"}"#,
            r#"{"access":null,"bytes":null,"doi":null,"downloaded":null,"files":null,"folder":"data/later","license":null,"locked_files":null,"name":"later","ref":"zenodo:3","resolved":null,"title":null}"#,
            r#"{"access":"unknown","bytes":8030,"doi":null,"downloaded":true,"files":3,"folder":"data/pets","license":"cc-by-4.0","locked_files":[{"path":"pets.zip","sha256":"fa70fd5c3721e72a45715d3e82a49fcd15c1ed46aa714627a6fc0582b95c50c5","size":4000,"url":"https://example.org/pets.zip"},{"path":"labels.csv","sha256":"6bf6d3cb41de5ffae32a537c49ee7c4d8667314c5245cfdcd37399e1046d530e","size":30,"url":"https://example.org/labels.csv"}],"name":"pets","ref":"zenodo:2","resolved":"pets-v1","title":"the pets set"}"#,
            r#"{"access":"unknown","bytes":60000,"doi":null,"downloaded":true,"files":1,"folder":"data/scans","license":"cc-by-4.0","locked_files":[{"path":"scans.zip","sha256":"662d753124e3d540e95f3e4c988a0beb71357f542a7fa8358107c3cdb54e2d04","size":60000,"url":"https://example.org/scans.zip"}],"name":"scans","ref":"zenodo:5","resolved":"scans-v1","title":"the scans set"}"#,
        ];
        let table_text = "iris   https://example.org/iris.csv?token=***  2 files · 4.5 KiB  data/iris   cc-by-4.0\nlater  zenodo:3                                not locked yet     data/later\npets   zenodo:2                                3 files · 7.8 KiB  data/pets   cc-by-4.0\nscans  zenodo:5                                1 file · 58.6 KiB  data/scans  cc-by-4.0";
        let views: [(&str, &str, Option<&str>); 4] = [
            (
                "iris",
                "iris · https://example.org/iris.csv?token=*** · the iris set · 2 files · 4.5 KiB · license cc-by-4.0",
                Some("iris.csv    4.4 KiB\nreadme.txt     12 B"),
            ),
            ("later", "later · zenodo:3", None),
            (
                "pets",
                "pets · zenodo:2 · the pets set · 3 files · 7.8 KiB · license cc-by-4.0",
                Some(
                    "labels.csv              30 B\npets/images/cat.jpg  2.9 KiB\npets/images/dog.jpg  4.9 KiB",
                ),
            ),
            (
                "scans",
                "scans · zenodo:5 · the scans set · 1 file · 58.6 KiB · license cc-by-4.0",
                Some("scans.zip  58.6 KiB"),
            ),
        ];
        assert_eq!(each(&shown(None, true)), expected);
        assert_eq!(
            table(&shown(None, false).datasets, None, UNICODE),
            table_text
        );
        for ((name, heading_text, lines), expected) in views.into_iter().zip(expected) {
            assert_eq!(each(&shown(Some(name), true)), [expected], "{name}");
            let one = shown(Some(name), false);
            let [dataset] = one.datasets.as_slice() else {
                panic!("{name}");
            };
            let listed = dataset.held.as_deref().map(file_lines);
            assert_eq!(
                (heading(dataset).as_str(), listed.as_deref()),
                (heading_text, lines),
                "{name}"
            );
        }
    }
}
