use std::io::Write;
use std::net::{TcpListener, UdpSocket};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const COMMANDS: usize = 100;
const PATIENCE: Duration = Duration::from_secs(60);

fn free_port() -> u16 {
    loop {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        if UdpSocket::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

#[test]
fn a_terminal_that_stops_reading_does_not_stop_the_server() {
    let folder = std::env::temp_dir().join(format!("xo-terminal-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let port = free_port();
    let settings = format!(
        "[server]\nport = {port}\nlisten_address = \"127.0.0.1\"\nxbox_auth = false\nlan = false\n"
    );
    std::fs::write(folder.join("xo.toml"), settings).unwrap();
    let mut server = Command::new(env!("CARGO_BIN_EXE_xo"))
        .current_dir(&folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let unread = server.stdout.take();
    let mut input = server.stdin.take().unwrap();
    input
        .write_all("help\n".repeat(COMMANDS).as_bytes())
        .unwrap();
    input.write_all(b"stop\n").unwrap();
    let started = Instant::now();
    let mut ended = server.try_wait().unwrap();
    while ended.is_none() && started.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(100));
        ended = server.try_wait().unwrap();
    }
    let _ = server.kill();
    let _ = server.wait();
    drop(unread);
    let _ = std::fs::remove_dir_all(&folder);
    assert!(ended.is_some_and(|status| status.success()));
}
