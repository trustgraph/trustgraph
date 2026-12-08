//! Setup the end-to-end tests share: a temporary directory, and directories
//! and files made with the modes a umask of `022` gives them, whatever the
//! umask (#452). `trust` refuses a home, or a directory or file in it, that
//! others can write (#417), so under a umask of `002` the tests' own setup
//! would make what `trust` correctly refuses.

#![allow(dead_code)] // Each test file uses only some of these.

use std::fs;
use std::io::{self, Write as _};
use std::path::Path;

/// A new temporary directory only its owner can write.
/// [`tempfile::tempdir`] makes one `0777` less the umask.
pub fn tempdir() -> io::Result<tempfile::TempDir> {
    #[cfg(unix)]
    {
        tempfile::Builder::new().permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700)).tempdir()
    }
    #[cfg(not(unix))]
    {
        tempfile::tempdir()
    }
}

/// [`fs::create_dir`], making the directory `0755` on Unix.
pub fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    dir_builder(false).create(path)
}

/// [`fs::create_dir_all`], making each directory `0755` on Unix.
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    dir_builder(true).create(path)
}

fn dir_builder(recursive: bool) -> fs::DirBuilder {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o755);
    builder
}

/// [`fs::File::create`], making a new file `0644` on Unix. A file that
/// exists keeps its mode, as with [`fs::File::create`].
pub fn create(path: impl AsRef<Path>) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
    options.open(path)
}

/// [`fs::write`], making a new file `0644` on Unix (see [`create`]).
pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    create(path)?.write_all(contents.as_ref())
}
