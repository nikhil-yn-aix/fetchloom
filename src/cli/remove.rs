//! `fetchloom remove`: a dataset out of data.toml and data.lock, and its unchanged files out of the
//! data folder. it downloads nothing.

use std::collections::HashSet;

use super::args::Remove;
use super::project::{Outcome, Report, committed, dry_run_done, find, hold, known_with_rest};
use super::sync::disk::{Folders, Survey};
use super::sync::{Scope, arrange};
use super::{Context, open_cache, peek_cache};
use crate::digest::Sha256;
use crate::error::{Error, Kind};
use crate::output::{Output, Warning};
use crate::plan;
use crate::project::Project;
use crate::project::lock;
use crate::project::manifest::{self, Manifest};
use crate::stop::Stop;

pub(super) async fn remove(context: &Context, args: Remove) -> Result<Report, Error> {
    if args.names.is_empty() {
        return Err(unnamed(context));
    }
    let names = without_repeats(args.names);
    let project = find(context)?;
    let dry_run = args.dry.dry_run;
    let mut read = None;
    if !dry_run && let Ok((text, manifest)) = project.manifest() {
        // check the names first, so no yes is asked for a removal that a typo then stops, and
        // before the project is held, so other runs never wait on the answer
        named(&manifest, &names)?;
        ask_import(context, &manifest, &names)?;
        read = Some((text, manifest));
    }
    let _held = if dry_run {
        None
    } else {
        Some(hold(context, &project, "remove").await?)
    };
    let (text, mut kept) = read_again(&project, read)?;
    named(&kept, &names)?;
    // one edit of data.toml covers every name, so a stop between names leaves nothing written
    let updated = manifest::without_datasets(&text, &names, |at| {
        stop_for_tests(&context.stop, at);
        context.stop.check()
    })?;
    // what stays is planned from the entries read, whose lines are those data.toml holds until
    // the removal writes it
    let gone = kept.take(&names);
    let mut lock = project.lock()?.unwrap_or_default();
    let imported: Vec<Sha256> = names
        .iter()
        .filter(|name| gone.datasets[name.as_str()].is_import())
        .filter_map(|name| lock.get(name))
        .flat_map(|locked| locked.files.iter().map(|file| file.sha256))
        .collect();
    let going: HashSet<&str> = names.iter().map(String::as_str).collect();
    lock.datasets
        .retain(|dataset| !going.contains(dataset.name.as_str()));
    lock.stated
        .retain(|stated| !names.iter().any(|name| name == stated.name()));
    // one waiting for its file list goes too, as a removal needs nothing of its list
    lock.waiting
        .retain(|waiting| !going.contains(waiting.name.as_str()));
    let listed = crate::units::listed(&names, "and");
    let cache = if dry_run {
        peek_cache()?
    } else {
        open_cache()?
    };
    let stop = &context.stop;
    let folders = Folders::of(&kept);
    let survey = Survey::read(&project, &folders, context.threads, stop)?;
    let unrecorded = unrecorded(&survey, &gone, &names);
    let mut placing =
        arrange::Placing::new(&project, &kept, &lock, &cache, false, &Scope::All, survey)?;
    placing.unmark_removed(unlisted_outputs(&gone, &folders));
    placing.removing_datasets();
    if dry_run {
        let outcome = previewed(context, &placing, &kept, &listed, &unrecorded);
        tell_would_ask(context, &gone, &names);
        dry_run_done(&context.output, None);
        return Ok(Report::dry(project.root, names, outcome));
    }
    // a stop asked while the data folder was read leaves the project as it was; once the files
    // change, the removal runs to its end
    context.stop.check()?;
    // gc then asks before it frees these files, even if they reached the cache from data/
    cache
        .mark_imported(&imported)
        .map_err(|err| Error::io("could not record the imported files in the cache", &err))?;
    context.stop.finish();
    project.write(manifest::FILE, updated.as_bytes())?;
    context.wrote_lists(&project.root, project.write_lists(&lock)?);
    project.write(lock::FILE, lock.render().as_bytes())?;
    project.sweep_lists(&lock);
    // said before the files go, as they went from data.toml and data.lock first
    context
        .output
        .done("Removed", &format!("{listed} from data.toml and data.lock"));
    let placement = placing.remove_only(&context.output).map_err(|error| {
        error
            .finished_by(&crate::suggested::command("sync"), "the removal")
            .detail(format!(
                "data.toml and data.lock already leave out {listed}"
            ))
    })?;
    tell_unrecorded(&context.output, &unrecorded, false);
    context.output.next(&next(&project, &gone, &names));
    Ok(Report {
        project: project.root,
        datasets: names,
        lock_changed: true,
        placement: Some(placement),
        ..Report::default()
    })
}

/// the hint for what to do after removing `names`, the datasets in `gone`: commit, and what other
/// clones do with their files. a fetched dataset's unchanged files go from other clones on their
/// next sync, and an output's folder keeps its files in every clone.
fn next(project: &crate::project::Project, gone: &Manifest, names: &[String]) -> String {
    let commit = format!("commit {}", committed(project));
    let (outputs, fetched): (Vec<&String>, Vec<&String>) = names
        .iter()
        .partition(|name| gone.datasets[name.as_str()].is_output());
    let folders: Vec<String> = outputs
        .iter()
        .map(|name| super::folder_from_here(&project.root, &plan::folder(gone, name)))
        .collect();
    let keep = match folders.as_slice() {
        [] => String::new(),
        [one] => format!("{one} keeps its files, here and in other clones"),
        many => format!(
            "{} keep their files, here and in other clones",
            crate::units::listed(many, "and")
        ),
    };
    let sync = crate::suggested::command("sync");
    match (fetched.is_empty(), keep.is_empty()) {
        (false, true) => {
            format!("{commit}; after pulling, other clones remove unchanged files with `{sync}`")
        }
        (true, _) => format!("{commit}; {keep}"),
        (false, false) => format!(
            "{commit}; after pulling, other clones remove unchanged files with `{sync}`, and {keep}"
        ),
    }
}

/// the folders of the outputs in `gone` that none of `folders` holds. `folders` are the ones the
/// removal lists.
fn unlisted_outputs(gone: &Manifest, folders: &Folders) -> Vec<String> {
    gone.datasets
        .values()
        .filter_map(|entry| entry.at.clone())
        .filter(|at| folders.holding(at).is_none())
        .collect()
}

/// data.toml as the project's hold finds it. it is the earlier `read` when the text is unchanged
/// since before the hold, and parsed anew otherwise.
fn read_again(
    project: &Project,
    read: Option<(String, Manifest)>,
) -> Result<(String, Manifest), Error> {
    let text = project.manifest_text()?;
    match read {
        Some((before, manifest)) if before == text => Ok((text, manifest)),
        _ => {
            let manifest = Project::parse_manifest(&text)?;
            Ok((text, manifest))
        }
    }
}

/// what the removal of `listed` would change, told as the removal tells it.
fn previewed(
    context: &Context,
    placing: &arrange::Placing<'_>,
    manifest: &Manifest,
    listed: &str,
    unrecorded: &[(String, Vec<String>)],
) -> Outcome<arrange::Preview> {
    let preview = placing.preview_removal();
    context.output.step(
        "Would remove",
        &format!("{listed} from data.toml and data.lock"),
    );
    arrange::tell_preview(&context.output, manifest, &Scope::All, &preview);
    tell_unrecorded(&context.output, unrecorded, true);
    Outcome {
        lock_changed: true,
        pins: Vec::new(),
        placed: preview,
        behind: super::project::Behind::default(),
    }
}

/// the files below the folders of `names` when the state records nothing for this project folder,
/// as in a copy or a clone not yet synced, by folder. removal cannot tell which of them fetchloom
/// placed, so it deletes none. a dataset placed in the data folder itself names no folder of its own.
fn unrecorded(
    survey: &Survey,
    manifest: &Manifest,
    names: &[String],
) -> Vec<(String, Vec<String>)> {
    if survey.state.was_read() {
        return Vec::new();
    }
    names
        .iter()
        .map(|name| plan::folder(manifest, name))
        .filter(|folder| *folder != manifest.data_dir)
        .filter_map(|folder| {
            let below = format!("{folder}/");
            let mut files: Vec<String> = survey
                .disk
                .keys()
                .filter(|path| path.starts_with(&below))
                .filter(|path| {
                    !crate::place::is_copy_temporary(path.rsplit('/').next().unwrap_or(path))
                })
                .filter(|path| !survey.made_by_system(path))
                .cloned()
                .collect();
            files.sort_unstable();
            (!files.is_empty()).then_some((folder, files))
        })
        .collect()
}

/// one line for the folders [`unrecorded`] found, which the removal leaves as they are. `-v`
/// names each file.
fn tell_unrecorded(output: &Output, unrecorded: &[(String, Vec<String>)], dry_run: bool) {
    if unrecorded.is_empty() {
        return;
    }
    let folders: Vec<&str> = unrecorded
        .iter()
        .map(|(folder, _)| folder.as_str())
        .collect();
    let files: Vec<&String> = unrecorded.iter().flat_map(|(_, files)| files).collect();
    let (keep, its) = match (folders.len(), dry_run) {
        (1, false) => ("keeps", "its"),
        (1, true) => ("would keep", "its"),
        (_, false) => ("keep", "their"),
        (_, true) => ("would keep", "their"),
    };
    output.warn_detailed(
        Warning::PlaceLeftBehind,
        &format!(
            "{} {keep} {its} {}, since fetchloom cannot tell which files it placed in this project folder",
            crate::units::listed(&folders, "and"),
            crate::units::count(files.len() as u64, "file", "files")
        ),
        None,
        &files,
    );
    for path in files {
        output.detail(path);
    }
}

/// `asked` without the names given twice, in the order given.
fn without_repeats(asked: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::with_capacity(asked.len());
    asked
        .into_iter()
        .filter(|name| seen.insert(name.clone()))
        .collect()
}

/// refuses the first of `names` that data.toml does not have. for a path in the data folder, the
/// help names the dataset or `exclude`. for a name close to no dataset that was given with others,
/// the help gives the command line that leaves it out.
fn named(manifest: &Manifest, names: &[String]) -> Result<(), Error> {
    for name in names {
        known_with_rest(manifest, name, "", "remove", names).map_err(|error| {
            match exclusion(manifest, name) {
                Some(help) => error.help(help),
                None if names.len() > 1
                    && crate::name::closest(
                        &name.to_lowercase(),
                        manifest.datasets.keys().map(String::as_str),
                    )
                    .is_none() =>
                {
                    let others: Vec<&str> = names
                        .iter()
                        .map(String::as_str)
                        .filter(|other| other != name)
                        .collect();
                    let instead = format!("fetchloom remove {}", others.join(" "));
                    error.help(format!(
                        "leave it out, as in `{}`",
                        super::meant(&[name], &[], instead)
                    ))
                }
                None => error,
            }
        })?;
    }
    Ok(())
}

/// the help for a path given where remove takes a dataset's name: a dataset's own folder names
/// the dataset, and `exclude` leaves out files below it.
fn exclusion(manifest: &Manifest, typed: &str) -> Option<String> {
    let path = typed.trim_start_matches("./").trim_end_matches('/');
    let command = crate::suggested::command;
    // the form `path` takes, `iris/Iris.csv`, names a file of a dataset too
    if let Some((name, rest)) = path.split_once('/')
        && manifest.datasets.contains_key(name)
        && !rest.is_empty()
    {
        let file = format!("{}/{rest}", plan::folder(manifest, name));
        return Some(format!(
            "exclude leaves out files by their paths, as in `{}`",
            command(&format!("exclude {}", crate::suggested::shell_word(&file)))
        ));
    }
    path.strip_prefix(&format!("{}/", manifest.data_dir))?;
    if let Some(name) = manifest
        .datasets
        .keys()
        .find(|name| plan::folder(manifest, name) == path)
    {
        return Some(format!(
            "did you mean `{}`?",
            command(&format!("remove {name}"))
        ));
    }
    Some(format!(
        "exclude leaves out files by their paths, as in `{}`",
        command(&format!("exclude {}", crate::suggested::shell_word(typed)))
    ))
}

/// a debug build's tests ask `stop` before the name at the index `FETCHLOOM_TEST_STOP_AFTER`
/// gives, as a ctrl-c then would.
fn stop_for_tests(stop: &Stop, at: usize) {
    if crate::machine::pretended("FETCHLOOM_TEST_STOP_AFTER")
        .and_then(|after| usize::try_from(after).ok())
        == Some(at)
    {
        stop.ask();
    }
}

/// the first question a removal of `names` asks: whether to remove the imports among them, since
/// no source can give their files back once gc frees them from the cache. an output's files stay
/// in its folder, so removing one asks nothing.
struct ImportQuestion {
    /// the imports, listed.
    name: String,
    /// why the removal asks, the first part of the question.
    why: String,
    question: String,
    object_pronoun: &'static str,
    possessive: &'static str,
}

/// the question a removal of `names` from `manifest` asks first, or none when it asks nothing.
fn import_question(manifest: &Manifest, names: &[String]) -> Option<ImportQuestion> {
    let imports: Vec<&str> = names
        .iter()
        .filter(|name| {
            manifest
                .datasets
                .get(name.as_str())
                .is_some_and(|entry| entry.is_import() && !entry.is_output())
        })
        .map(String::as_str)
        .collect();
    if imports.is_empty() {
        return None;
    }
    let name = crate::units::listed(&imports, "and");
    let (was, object_pronoun, possessive) = if imports.len() == 1 {
        ("was", "it", "its")
    } else {
        ("were", "them", "their")
    };
    let folders: Vec<String> = imports
        .iter()
        .map(|import| crate::plan::folder(manifest, import))
        .collect();
    let why = format!("{name} {was} imported from files, and no source can give them back");
    let question = format!(
        "{why} once {} and the cache's copy are gone. remove {object_pronoun} anyway?",
        crate::units::listed(&folders, "and")
    );
    Some(ImportQuestion {
        name,
        why,
        question,
        object_pronoun,
        possessive,
    })
}

/// `remove --dry-run`'s note that the removal asks first, as `add --dry-run` gives its own. it is
/// left out when `--yes` answers the question. `gone` holds the entries of `names`.
fn tell_would_ask(context: &Context, gone: &Manifest, names: &[String]) {
    if let Some(asked) = import_question(gone, names).filter(|_| !context.yes) {
        context.output.hint(&format!(
            "without --dry-run, the removal asks first: {} [y/N]",
            asked.question
        ));
    }
}

/// asks before removing the imports among `names`. with nobody to ask it refuses, unless `--yes`
/// is given.
fn ask_import(context: &Context, manifest: &Manifest, names: &[String]) -> Result<(), Error> {
    if context.yes {
        return Ok(());
    }
    let Some(ImportQuestion {
        name,
        why,
        question,
        object_pronoun,
        possessive,
    }) = import_question(manifest, names)
    else {
        return Ok(());
    };
    let cancel = format!("the removal of {name}");
    match context
        .output
        .confirm(&question)
        .map_err(|error| error.cancelling(&cancel))?
    {
        Some(true) => Ok(()),
        Some(false) => Err(
            Error::new(Kind::Unconfirmed, format!("did not remove {name}"))
                .cancelled(cancel)
                .unchanged(),
        ),
        None => Err(Error::new(
            Kind::Unconfirmed,
            format!("{why}, so removing {object_pronoun} needs a yes"),
        )
        .help(format!(
            "answer yes at a terminal, or run `{}` once you keep {possessive} files elsewhere",
            crate::suggested::command(&format!("remove {} --yes", names.join(" ")))
        ))),
    }
}

/// the error for `remove` given no name, listing the datasets, since only a person knows which.
fn unnamed(context: &Context) -> Error {
    const NAMED: usize = 10;
    let error = Error::new(Kind::Usage, "remove needs <name>");
    let Some((_, manifest)) = find(context)
        .ok()
        .and_then(|project| project.manifest().ok())
    else {
        return error.help("`fetchloom remove --help` says what it takes");
    };
    let names: Vec<&str> = manifest.datasets.keys().map(String::as_str).collect();
    let Some(first) = names.first() else {
        return error.help("data.toml has no datasets yet, so there is nothing to remove");
    };
    let more = match names.len().saturating_sub(NAMED) {
        0 => String::new(),
        more => format!(" and {} more", crate::units::grouped(more as u64)),
    };
    error
        .detail(format!(
            "datasets: {}{more}",
            names[..names.len().min(NAMED)].join(", ")
        ))
        .help(format!(
            "name one of them, as in `{}`",
            crate::suggested::command(&format!("remove {first}"))
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::manifest::tests::reads;

    /// under the hold, the data.toml read before it is kept with no second parse while its text
    /// is the same, and parsed anew once an edit came in while the removal waited.
    #[test]
    fn data_toml_is_parsed_again_only_once_it_changed() {
        let folder = tempfile::tempdir().unwrap();
        let project = Project::at(folder.path().to_path_buf());
        let path = folder.path().join(manifest::FILE);
        std::fs::write(&path, "[datasets.a]\nref = \"zenodo:1\"\n").unwrap();
        let read = project.manifest().unwrap();
        let names = |manifest: &Manifest| manifest.datasets.keys().cloned().collect::<Vec<_>>();
        let before = reads();
        let (_, same) = read_again(&project, Some(read.clone())).unwrap();
        assert_eq!(reads(), before);
        assert_eq!(names(&same), ["a"]);
        std::fs::write(&path, "[datasets.b]\nref = \"zenodo:2\"\n").unwrap();
        let (text, edited) = read_again(&project, Some(read)).unwrap();
        assert_eq!(reads(), before + 1);
        assert_eq!(text, "[datasets.b]\nref = \"zenodo:2\"\n");
        assert_eq!(names(&edited), ["b"]);
        let (_, unread) = read_again(&project, None).unwrap();
        assert_eq!(reads(), before + 2);
        assert_eq!(names(&unread), ["b"]);
    }
}
