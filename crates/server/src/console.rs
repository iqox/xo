use std::io::{self, BufRead, Read};

use tokio::sync::mpsc;

use crate::level::LevelCommand;

const MAX_LINE_BYTES: usize = 4_096;

pub(crate) fn read_console(level: mpsc::WeakSender<LevelCommand>) -> Result<(), io::Error> {
    std::thread::Builder::new()
        .name("console".to_owned())
        .spawn(move || {
            if let Err(err) = read_lines(&mut io::stdin().lock(), &level) {
                tracing::warn!(%err, "the console stopped, the server continues without it");
            }
        })?;
    Ok(())
}

fn read_lines(
    input: &mut impl BufRead,
    level: &mpsc::WeakSender<LevelCommand>,
) -> Result<(), io::Error> {
    let mut line = Vec::new();
    let mut is_too_long = false;
    loop {
        line.clear();
        let limit = MAX_LINE_BYTES as u64;
        if input.by_ref().take(limit).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let is_whole = line.ends_with(b"\n") || line.len() < MAX_LINE_BYTES;
        let was_too_long = std::mem::replace(&mut is_too_long, !is_whole);
        if is_too_long || was_too_long {
            if is_whole {
                tracing::warn!("the command is too long");
            }
            continue;
        }
        let text = String::from_utf8_lossy(&line).trim().to_owned();
        if text.is_empty() {
            continue;
        }
        let Some(level) = level.upgrade() else {
            return Ok(());
        };
        if level.blocking_send(LevelCommand::Console(text)).is_err() {
            return Ok(());
        }
    }
}
