//! the programs the tests run: the fetchloom binary, and stand-ins for the tools it may find.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[cfg(unix)]
use super::Result;
use super::paths::relocated;

/// writes a program at `path` that runs `script` in sh, as a `credential_process` or the AWS CLI.
#[cfg(unix)]
pub(crate) fn program(path: &Path, script: &str) -> Result {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{script}\n"))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

/// the fetchloom binary cargo built for these tests.
pub(crate) fn executable() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        relocated(
            std::env::var_os("CARGO_BIN_EXE_fetchloom"),
            env!("CARGO_BIN_EXE_fetchloom"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_paths_replace_the_build_machines_paths() {
        let runtime = PathBuf::from("relocated").join("program");
        assert_eq!(
            relocated(Some(runtime.clone().into_os_string()), "build/program"),
            runtime
        );
    }

    #[test]
    fn cargo_test_keeps_the_compiled_path_when_no_runtime_path_is_set() {
        assert_eq!(relocated(None, "build/program"), Path::new("build/program"));
    }
}
