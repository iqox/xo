use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use xo_storage::put_in_place;

#[cfg(unix)]
const OWNER_ONLY: u32 = 0o600;

pub(crate) fn write(path: &Path, content: &[u8]) -> Result<(), io::Error> {
    let mut unfinished = path.as_os_str().to_owned();
    unfinished.push(".new");
    let unfinished = Path::new(&unfinished);
    let mut file = create(unfinished)?;
    protect(unfinished)?;
    file.write_all(content)?;
    file.sync_all()?;
    drop(file);
    put_in_place(unfinished, path)
}

fn create(path: &Path) -> Result<File, io::Error> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, OWNER_ONLY);
    options.open(path)
}

#[cfg(unix)]
pub(crate) fn protect(path: &Path) -> Result<(), io::Error> {
    use std::os::unix::fs::PermissionsExt;

    match std::fs::set_permissions(path, std::fs::Permissions::from_mode(OWNER_ONLY)) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

#[cfg(not(unix))]
pub(crate) fn protect(_: &Path) -> Result<(), io::Error> {
    Ok(())
}
