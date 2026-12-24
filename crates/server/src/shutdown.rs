use std::future::Future;
use std::io;

#[cfg(windows)]
pub(crate) fn listen_for_shutdown() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::windows;

    let mut interrupted = windows::ctrl_c()?;
    let mut broken = windows::ctrl_break()?;
    let mut window_closed = windows::ctrl_close()?;
    let mut logged_off = windows::ctrl_logoff()?;
    let mut turned_off = windows::ctrl_shutdown()?;
    Ok(async move {
        let cause = tokio::select! {
            _ = interrupted.recv() => "Ctrl+C",
            _ = broken.recv() => "Ctrl+Break",
            _ = window_closed.recv() => "the window was closed",
            _ = logged_off.recv() => "the user logged off",
            _ = turned_off.recv() => "the computer is turning off",
        };
        tracing::info!(cause, "shutdown requested");
    })
}

#[cfg(unix)]
pub(crate) fn listen_for_shutdown() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut interrupted = signal(SignalKind::interrupt())?;
    let mut terminated = signal(SignalKind::terminate())?;
    let mut hung_up = signal(SignalKind::hangup())?;
    Ok(async move {
        let cause = tokio::select! {
            _ = interrupted.recv() => "SIGINT",
            _ = terminated.recv() => "SIGTERM",
            _ = hung_up.recv() => "SIGHUP",
        };
        tracing::info!(cause, "shutdown requested");
    })
}
