//! git as a person runs it in a sandbox, with none of the machine's settings.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use super::{Result, Routes, Sandbox, file, ok, skipped, text};

/// git in `folder`, as a person with a name runs it, without the machine's git settings. none
/// when git is not installed.
pub(crate) fn git(sandbox: &Sandbox, folder: &Path, args: &[&str]) -> Result<Option<Output>> {
    let home = sandbox.folder("home")?;
    // git refuses a repository on a disk that records no owner, as FAT does, unless the person
    // trusts it; fetchloom's git, run with this home too, then reads the base as theirs does
    let config = home.join(".gitconfig");
    if !config.exists() {
        fs::write(&config, "[safe]\n\tdirectory = *\n")?;
    }
    let mut command = Command::new("git");
    for name in git_variables() {
        command.env_remove(name);
    }
    let identity = [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.org",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "init.defaultBranch=main",
    ];
    let output = command
        .args(identity)
        .args(args)
        .current_dir(folder)
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output();
    match output {
        Ok(output) => Ok(Some(output)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            skipped("git", "git is not installed")?;
            Ok(None)
        }
        Err(err) => Err(err.into()),
    }
}

/// git in the work folder, which must succeed. none when git is not installed.
pub(crate) fn git_ok(sandbox: &Sandbox, args: &[&str]) -> Result<Option<()>> {
    let Some(output) = git(sandbox, &sandbox.work(), args)? else {
        return Ok(None);
    };
    assert!(
        output.status.success(),
        "{args:?}: {}",
        text(&output.stderr)?
    );
    Ok(Some(()))
}

/// the variables of whatever runs the tests that set up git, such as `GIT_DIR`, which git and
/// fetchloom run without here, so git reads only what a test gives it.
pub(crate) fn git_variables() -> impl Iterator<Item = std::ffi::OsString> {
    std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| name.to_string_lossy().starts_with("GIT_"))
}

/// fetchloom in the work folder, where git was given no settings of the machine's.
pub(crate) fn run_without_git_settings(sandbox: &Sandbox, args: &[&str]) -> Result<Output> {
    let mut command = sandbox.command(args);
    for name in git_variables() {
        command.env_remove(name);
    }
    Ok(command.output()?)
}

/// a repository whose main branch added alpha and whose branch theirs added beta, both beside
/// core, merged in `style` until git stopped at the conflicts. none without git.
pub(crate) fn two_additions(sandbox: &Sandbox, routes: &Routes, style: &str) -> Result<Option<()>> {
    let add = |name: &str| -> Result {
        ok(&run_without_git_settings(
            sandbox,
            &["add", &format!("{}/{name}.csv", routes.url)],
        )?)
    };
    if git_ok(sandbox, &["init", "-q"])?.is_none() {
        return Ok(None);
    }
    add("core")?;
    git_ok(sandbox, &["add", "."])?;
    git_ok(sandbox, &["commit", "-qm", "core"])?;
    git_ok(sandbox, &["checkout", "-qb", "theirs"])?;
    add("beta")?;
    git_ok(sandbox, &["commit", "-qam", "beta"])?;
    git_ok(sandbox, &["checkout", "-q", "main"])?;
    add("alpha")?;
    git_ok(sandbox, &["commit", "-qam", "alpha"])?;
    let merged = git(
        sandbox,
        &sandbox.work(),
        &[
            "-c",
            &format!("merge.conflictStyle={style}"),
            "merge",
            "-q",
            "theirs",
        ],
    )?
    .ok_or("git went away")?;
    assert!(
        !merged.status.success(),
        "git merged both additions by itself"
    );
    for name in ["data.toml", "data.lock"] {
        let conflicted = fs::read_to_string(sandbox.work().join(name))?;
        assert!(conflicted.contains("<<<<<<< HEAD"), "{conflicted}");
    }
    Ok(Some(()))
}

/// a source serving alpha, beta and core, each as a one-line csv file.
pub(crate) fn three_files() -> Result<Routes> {
    Routes::start(
        ["alpha", "beta", "core"]
            .map(|name| (format!("/{name}.csv"), file(name.as_bytes(), "\"1\"")))
            .into(),
    )
}
