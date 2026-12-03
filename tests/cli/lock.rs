//! `lock`: pinning, checking and upgrading data.lock.

use std::fs;

use crate::project::{IRIS, PATH, added};
use crate::support::{Result, Sandbox, Server, file, json, ok, reply, text, zip_of};

/// an upgrade of a link whose bytes changed names the link once, since the ref did not move.
#[test]
fn an_upgrade_of_changed_bytes_names_its_link_once() -> Result {
    let sandbox = Sandbox::new()?;
    let changed = file(b"species\nsetosa\n", "\"v2\"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), changed])?;
    added(&sandbox, &server)?;
    let upgraded = text(&sandbox.run(&["lock", "--upgrade"])?.stderr)?;
    assert!(
        upgraded.contains(&format!("Upgraded iris · {} · 1 file changed", server.url)),
        "{upgraded}"
    );
    assert!(!upgraded.contains('→'), "{upgraded}");
    Ok(())
}

#[test]
fn lock_check_fails_until_the_lock_follows_data_toml() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let manifest = sandbox.work().join("data.toml");
    let text_before = fs::read_to_string(&manifest)?;
    fs::write(&manifest, format!("{text_before}select = \"*.csv\"\n"))?;
    let stale = sandbox.run(&["lock", "--check"])?;
    assert_eq!(stale.status.code(), Some(1));
    assert!(
        text(&stale.stderr)?.contains("iris changed in data.toml"),
        "{}",
        text(&stale.stderr)?
    );
    let lock_before = fs::read(sandbox.work().join("data.lock"))?;
    let locked = sandbox.run(&["sync", "--locked"])?;
    assert_eq!(locked.status.code(), Some(1));
    assert!(
        text(&locked.stderr)?.contains("or sync without --locked"),
        "{}",
        text(&locked.stderr)?
    );
    assert_eq!(
        fs::read(sandbox.work().join("data.lock"))?,
        lock_before,
        "--locked writes nothing"
    );
    let relocked = sandbox.run(&["lock"])?;
    assert_eq!(
        relocked.status.code(),
        Some(0),
        "{}",
        text(&relocked.stderr)?
    );
    assert_eq!(
        server.requests().len(),
        1,
        "a new filter on the same version downloads nothing"
    );
    // a check that passes says so, as lock does, and -q keeps it quiet
    let checked = sandbox.run(&["lock", "--check"])?;
    assert_eq!(checked.status.code(), Some(0));
    assert_eq!(
        text(&checked.stderr)?,
        "         Ok data.lock matches data.toml\n"
    );
    assert_eq!(text(&sandbox.run(&["-q", "lock", "--check"])?.stderr)?, "");
    assert_eq!(sandbox.run(&["sync", "--locked"])?.status.code(), Some(0));
    let empty = sandbox.folder("empty")?;
    fs::write(empty.join("data.toml"), "")?;
    let refused = sandbox.command_in(&empty, &["sync", "--locked"]).output()?;
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused.stderr)?);
    assert!(
        !empty.join("data.lock").exists(),
        "--locked never writes data.lock"
    );
    Ok(())
}

#[test]
fn upgrading_to_the_same_data_leaves_the_lock_alone() -> Result {
    let sandbox = Sandbox::new()?;
    let unchanged = reply("304 Not Modified", &[("ETag", "\"v1\"")], b"");
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), unchanged])?;
    added(&sandbox, &server)?;
    let path = sandbox.work().join("data.lock");
    let pinned = fs::read_to_string(&path)?;
    let start = pinned.find("locked = \"").ok_or("no locked line")? + "locked = \"".len();
    let dated = format!(
        "{}2001-02-03T04:05:06Z{}",
        &pinned[..start],
        &pinned[start + 20..]
    );
    fs::write(&path, &dated)?;
    let output = sandbox.run(&["lock", "--upgrade"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(
        stderr,
        "         Ok data.lock is already up to date, nothing to do\n"
    );
    assert_eq!(
        fs::read_to_string(&path)?,
        dated,
        "a pin dates from when its data last changed"
    );
    let asked = &server.requests()[1];
    assert!(
        asked.contains("if-none-match: \"v1\""),
        "an upgrade asks whether an unpinned file changed: {asked}"
    );
    Ok(())
}

#[test]
fn upgrading_a_link_whose_bytes_changed_pins_the_new_bytes() -> Result {
    let sandbox = Sandbox::new()?;
    let changed = b"sepal_length,species\n9.9,new\n";
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\""), file(changed, "\"v2\"")])?;
    added(&sandbox, &server)?;
    let before = fs::read_to_string(sandbox.work().join("data.lock"))?;
    let output = sandbox.run(&["lock", "--upgrade"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let after = fs::read_to_string(sandbox.work().join("data.lock"))?;
    assert_ne!(before, after);
    assert!(
        after.contains(&format!("size = {}", changed.len())),
        "{after}"
    );
    Ok(())
}

/// a link no checksum pins is a file to fetch, not a change, since only its bytes can tell.
#[test]
fn lock_dry_run_tells_what_would_change_and_writes_nothing() -> Result {
    let sandbox = Sandbox::new()?;
    let server = Server::start(PATH, vec![file(IRIS, "\"v1\"")])?;
    added(&sandbox, &server)?;
    let cows = Server::start("/files/cows.csv", vec![file(b"cow\n", "\"c\"")])?;
    sandbox.allow(&cows.url);
    let manifest = sandbox.work().join("data.toml");
    let updated = format!(
        "{}\n[datasets.cows]\nref = \"{}\"\n",
        fs::read_to_string(&manifest)?,
        cows.url
    );
    fs::write(&manifest, updated)?;
    let lock = fs::read(sandbox.work().join("data.lock"))?;
    let output = sandbox.run(&["lock", "--upgrade", "--dry-run"])?;
    let stderr = text(&output.stderr)?;
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("  Would pin cows, new in data.lock:"),
        "{stderr}"
    );
    assert!(stderr.contains("Would fetch iris/iris.csv"), "{stderr}");
    assert!(!stderr.contains("upgrade iris"), "{stderr}");
    assert!(stderr.contains("dry run, nothing was changed"), "{stderr}");
    let document = json(&sandbox.run(&["--json", "lock", "--upgrade", "-n"])?)?;
    let result = &document["result"];
    assert_eq!(result["dry_run"], true, "{document}");
    assert_eq!(result["lock_changed"], true);
    assert_eq!(result["datasets"], serde_json::json!(["cows"]));
    assert_eq!(result["placement"], serde_json::Value::Null);
    assert_eq!(
        result["changes"]["download"],
        serde_json::json!([
            { "path": "cows/cows.csv", "size": null },
            { "path": "iris/iris.csv", "size": null },
        ])
    );
    assert_eq!(fs::read(sandbox.work().join("data.lock"))?, lock);
    assert_eq!(server.requests().len(), 1, "only the first add downloads");
    assert_eq!(cows.requests().len(), 0);
    Ok(())
}

/// `lock --check` names the first pin, in data.lock's order, whose size is not that of its bytes:
/// past an archive's members, beside a folder whose name starts the same, and with data.lock's
/// rows swapped by hand.
#[test]
fn lock_check_names_the_first_wrong_size_in_lock_order() -> Result {
    let sandbox = Sandbox::new()?;
    for name in ["a", "a-b", "b"] {
        let folder = sandbox.folder(name)?;
        for row in 1..=3 {
            fs::write(
                folder.join(format!("f{row}.csv")),
                format!("{name} {row}\n"),
            )?;
        }
    }
    let members: Vec<(String, Vec<u8>)> = (0..40)
        .map(|member| {
            (
                format!("m{member:02}.txt"),
                format!("{member}\n").into_bytes(),
            )
        })
        .collect();
    let members: Vec<(&str, &[u8])> = members
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let folder = sandbox.folder("a")?;
    fs::write(folder.join("pack.zip"), zip_of(&members)?)?;
    fs::write(folder.join("q.csv"), "past the members\n")?;
    for name in ["a", "a-b", "b"] {
        ok(&sandbox.run(&["add", &format!("../{name}")])?)?;
    }
    let lock = sandbox.work().join("data.lock");
    let pinned = fs::read_to_string(&lock)?;
    let row = |dataset: &str, file: &str| -> Result<String> {
        let at = pinned
            .find(&format!("name = \"{dataset}\"\n"))
            .ok_or("no dataset")?;
        let line = pinned[at..]
            .lines()
            .find(|line| line.contains(&format!("path = \"{file}\"")))
            .ok_or("no file")?;
        Ok(line.to_owned())
    };
    let sized = |line: &str, size: usize, to: usize| {
        line.replace(&format!("size = {size},"), &format!("size = {to},"))
    };
    let check = |edited: &str| -> Result<(Option<i32>, String)> {
        fs::write(&lock, edited)?;
        let output = sandbox.run(&["lock", "--check"])?;
        Ok((output.status.code(), text(&output.stderr)?))
    };
    let (q, a_b, b) = (
        row("a", "q.csv")?,
        row("a-b", "f3.csv")?,
        row("b", "f2.csv")?,
    );
    let wrong = pinned
        .replace(&q, &sized(&q, 17, 18))
        .replace(&a_b, &sized(&a_b, 6, 5))
        .replace(&b, &sized(&b, 4, 5));
    let (code, said) = check(&wrong)?;
    assert_eq!(code, Some(50), "{said}");
    assert!(
        said.contains("data.lock pins a/q.csv at 18 bytes, but its SHA-256 is that of 17 bytes"),
        "{said}"
    );
    let (code, said) = check(&wrong.replace(&sized(&q, 17, 18), &q))?;
    assert_eq!(code, Some(50), "{said}");
    assert!(
        said.contains("data.lock pins a-b/f3.csv at 5 bytes, but its SHA-256 is that of 6 bytes"),
        "{said}"
    );
    let b1 = row("b", "f1.csv")?;
    let swapped = pinned
        .replace(&b1, "\u{0}")
        .replace(&b, &b1)
        .replace('\u{0}', &b)
        .replace(&b1, &sized(&b1, 4, 5));
    let (code, said) = check(&swapped)?;
    assert_eq!(code, Some(50), "{said}");
    assert!(
        said.contains("data.lock pins b/f1.csv at 5 bytes"),
        "{said}"
    );
    let (code, said) = check(&pinned)?;
    assert_eq!(code, Some(0), "{said}");
    Ok(())
}
