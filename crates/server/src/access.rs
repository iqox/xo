use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use tokio::sync::watch;
use tokio::task::spawn_blocking;
use xo_config::AccessList;

pub(crate) const ACCESS_PATH: &str = "access.toml";
const UNFINISHED_PATH: &str = "access.toml.new";
const MAX_ACCESS_BYTES: u64 = 32 * 1024 * 1024;

pub(crate) fn read_access() -> Result<AccessList, io::Error> {
    let path = Path::new(ACCESS_PATH);
    let source = match crate::read_settings(path, MAX_ACCESS_BYTES) {
        Ok(source) => source,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(AccessList::default()),
        Err(err) => return Err(err),
    };
    AccessList::parse(&source).map_err(|err| io::Error::other(format!("{ACCESS_PATH}: {err}")))
}

pub(crate) async fn keep_access(mut changes: watch::Receiver<AccessList>) {
    while changes.changed().await.is_ok() {
        let access = changes.borrow_and_update().to_toml();
        match spawn_blocking(move || write_access(&access)).await {
            Ok(Ok(())) => tracing::info!(path = ACCESS_PATH, "access list saved"),
            Ok(Err(err)) => {
                tracing::error!(%err, "access list not saved, a restart loses the changes")
            }
            Err(err) => tracing::error!(%err, "access list not saved, a restart loses the changes"),
        }
    }
}

fn write_access(access: &str) -> Result<(), io::Error> {
    let mut file = File::create(UNFINISHED_PATH)?;
    file.write_all(access.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(UNFINISHED_PATH, ACCESS_PATH)
}
