use std::future::Future;
use std::io;
use std::time::Duration;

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

const CLOSING_PATIENCE: Duration = Duration::from_secs(15);

#[cfg(windows)]
pub(crate) type Interruptions = tokio::signal::windows::CtrlC;
#[cfg(unix)]
pub(crate) type Interruptions = tokio::signal::unix::Signal;

#[cfg(windows)]
pub(crate) fn listen_for_interruptions() -> io::Result<Interruptions> {
    tokio::signal::windows::ctrl_c()
}

#[cfg(unix)]
pub(crate) fn listen_for_interruptions() -> io::Result<Interruptions> {
    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
}

pub(crate) async fn give_up_closing(mut interruptions: Interruptions) {
    let ignored = async { while interruptions.recv().await.is_some() {} };
    let _ = tokio::time::timeout(CLOSING_PATIENCE, ignored).await;
    tracing::warn!(
        "closing takes long, press Ctrl+C to stop now and lose what was not saved, or wait"
    );
    let _ = interruptions.recv().await;
}
