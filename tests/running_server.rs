#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

struct RunningServer {
    folder: PathBuf,
    process: Child,
    lines: Box<dyn Iterator<Item = String>>,
}

impl RunningServer {
    fn start(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("xo-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let settings = format!(
            "[server]\nport = {}\nlisten_address = \"127.0.0.1\"\nxbox_auth = false\n",
            free_port()
        );
        std::fs::write(folder.join("xo.toml"), settings).unwrap();
        std::fs::write(folder.join("access.toml"), "").unwrap();
        let open_to_all = std::fs::Permissions::from_mode(0o644);
        std::fs::set_permissions(folder.join("access.toml"), open_to_all).unwrap();
        let mut process = Command::new(env!("CARGO_BIN_EXE_xo"))
            .current_dir(&folder)
            .env("RUST_LOG", "info")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(process.stdout.take().unwrap());
        let mut lines = Box::new(output.lines().map_while(Result::ok));
        assert!(lines.any(|line| line.contains("nethernet signaling listening")));
        Self {
            folder,
            process,
            lines,
        }
    }

    fn signal(&mut self, name: &str) {
        let id = self.process.id().to_string();
        let sent = Command::new("kill").args(["-s", name, &id]).status();
        assert!(sent.unwrap().success());
    }

    fn type_line(&mut self, line: &str) {
        let input = self.process.stdin.as_mut().unwrap();
        writeln!(input, "{line}").unwrap();
    }

    fn wait_for(&mut self, text: &str) -> String {
        self.lines.find(|line| line.contains(text)).unwrap()
    }

    fn mode(&self, file: &str) -> u32 {
        let metadata = std::fs::metadata(self.folder.join(Path::new(file))).unwrap();
        metadata.permissions().mode() & 0o777
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn free_port() -> u16 {
    loop {
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = tcp.local_addr().unwrap().port();
        if UdpSocket::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

fn saves_before_leaving(signal: &str) {
    let mut server = RunningServer::start(signal);
    server.signal(signal);
    let last: Vec<String> = server.lines.by_ref().collect();
    let says = |text: &str| last.iter().any(|line| line.contains(text));
    assert!(says("world saved"), "{last:#?}");
    assert!(says("listener closed"), "{last:#?}");
    assert!(server.process.wait().unwrap().success(), "{last:#?}");
}

#[test]
fn a_termination_signal_saves_the_world() {
    saves_before_leaving("TERM");
}

#[test]
fn a_closed_terminal_saves_the_world() {
    saves_before_leaving("HUP");
}

#[test]
fn only_the_owner_reads_the_key_the_access_list_and_the_data() {
    let server = RunningServer::start("private");
    assert_eq!(server.mode("nethernet_identity.key"), 0o600);
    assert_eq!(server.mode("access.toml"), 0o600);
    assert_eq!(server.mode("data.redb"), 0o600);
}

#[test]
fn a_backup_is_made_while_the_server_runs() {
    let mut server = RunningServer::start("backup");
    server.type_line("world create arena");
    loop {
        server.type_line("world list");
        if server.wait_for(" worlds:").contains("2 worlds") {
            break;
        }
    }
    server.type_line("backup now");
    let told = server.wait_for(" finished, with ");
    assert!(told.contains("with 2 worlds"), "{told}");
    let backups = std::fs::read_dir(server.folder.join("backups")).unwrap();
    let backup = backups.map(|entry| entry.unwrap().path()).next().unwrap();
    for file in [
        "world.redb",
        "worlds/arena.redb",
        "data.redb",
        "access.toml",
        "xo.toml",
        "config/combat.toml",
    ] {
        assert!(backup.join(file).is_file(), "{file}");
    }
}
