//! a project with a source, a mirror made from its cache, and clones that start cold.

use std::fs;
use std::path::{Path, PathBuf};

use super::{Result, Routes, Sandbox, clone, file, ok, sha256_hex, workspace};

pub(crate) const MIRROR_IRIS: &[u8] = b"sepal_length,sepal_width,species\n5.1,3.5,setosa\n";

/// every file tests/fixtures/archives/python.zip holds, by its path under the zip's top folder.
pub(crate) const MEMBERS: [(&str, &[u8]); 5] = [
    ("README.md", b"# sample dataset\n"),
    ("data/caf\u{e9}.csv", b"a,b\n"),
    ("data/empty.txt", b""),
    ("data/train.csv", b"x,y\n1,2\n3,4\n"),
    (
        "long/a-file-name-longer-than-one-hundred-bytes-so-old-tar-headers-cannot-hold-it-and-pax-or-gnu-records-must.txt",
        b"long path\n",
    ),
];

/// a source serving one csv file and one zip, and a project in the sandbox's work folder that
/// pins both, synced once there so the sandbox's cache holds them.
pub(crate) fn project(sandbox: &Sandbox) -> Result<Routes> {
    let zip = fs::read(workspace().join("tests/fixtures/archives/python.zip"))?;
    let source = Routes::start(vec![
        ("/files/iris.csv".to_owned(), file(MIRROR_IRIS, "\"i1\"")),
        ("/files/dataset.zip".to_owned(), file(&zip, "\"z1\"")),
    ])?;
    sandbox.allow(&source.url);
    for path in ["/files/iris.csv", "/files/dataset.zip"] {
        ok(&sandbox.run(&["add", &format!("{}{path}", source.url)])?)?;
    }
    Ok(source)
}

/// a folder mirror at `root` holding every object the sandbox's cache holds and the tree of every
/// archive it unpacked, as pushing fills one.
pub(crate) fn mirror_of(sandbox: &Sandbox, root: &Path) -> Result {
    fs::create_dir_all(root)?;
    fs::write(root.join("fetchloom-mirror"), "fetchloom mirror 1\n")?;
    for fan in fs::read_dir(sandbox.cache().join("objects"))? {
        let fan = fan?;
        for object in fs::read_dir(fan.path())? {
            let object = object?;
            let to = root.join("objects").join(fan.file_name());
            fs::create_dir_all(&to)?;
            fs::copy(object.path(), to.join(object.file_name()))?;
        }
    }
    // a cache that unpacked no archive has no records of any
    for record in fs::read_dir(sandbox.cache().join("unpacked"))
        .into_iter()
        .flatten()
    {
        let bytes = fs::read(record?.path())?;
        let hex = sha256_hex(&bytes);
        let to = root.join("trees").join(&hex[..2]);
        fs::create_dir_all(&to)?;
        fs::write(to.join(&hex[2..]), bytes)?;
    }
    Ok(())
}

/// a web mirror under `/m` holding what [`mirror_of`] puts in a folder mirror.
pub(crate) fn web_mirror_of(sandbox: &Sandbox) -> Result<Routes> {
    let root = sandbox.folder("web-mirror")?;
    mirror_of(sandbox, &root)?;
    let mut routes = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let below = path
                .strip_prefix(&root)?
                .to_string_lossy()
                .replace('\\', "/");
            routes.push((format!("/m/{below}"), file(&fs::read(&path)?, "\"m\"")));
        }
    }
    Routes::start(routes)
}

/// a fresh clone of the project in the sandbox's work folder, with a cache of its own.
pub(crate) fn cold(sandbox: &Sandbox, name: &str) -> Result<(PathBuf, PathBuf)> {
    Ok((
        clone(sandbox, name)?,
        sandbox.folder(&format!("{name}-cache"))?,
    ))
}

/// the clone at `folder` holds the csv file and every file of the zip.
pub(crate) fn holds_the_project(folder: &Path) -> Result {
    assert_eq!(fs::read(folder.join("data/iris/iris.csv"))?, MIRROR_IRIS);
    for (path, bytes) in MEMBERS {
        assert_eq!(
            fs::read(folder.join("data/dataset").join(path))?,
            bytes,
            "{path}"
        );
    }
    Ok(())
}
