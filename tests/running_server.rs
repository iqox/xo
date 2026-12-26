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
        Self::start_with(name, |_| {})
    }

    fn start_with(name: &str, prepare: impl FnOnce(&Path)) -> Self {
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
        prepare(&folder);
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

#[test]
fn a_plugin_creates_its_options_file_and_reloads_changes() {
    let plugin_wasm = wat::parse_str(
        r#"(module
            (import "wasi_snapshot_preview1" "fd_write"
                (func $write (param i32 i32 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (data (i32.const 64) "\02\06\01\09countdown\07Seconds\03\05")
            (func (export "xo1:event:start"))
            (func (export "xo1:options")
                (i32.store (i32.const 0) (i32.const 64))
                (i32.store (i32.const 4) (i32.const 23))
                (drop (call $write (i32.const 4) (i32.const 0) (i32.const 1) (i32.const 8)))))"#,
    )
    .unwrap();
    let mut server = RunningServer::start_with("plugin-options", |folder| {
        std::fs::create_dir_all(folder.join("plugins")).unwrap();
        std::fs::write(folder.join("plugins/arena.wasm"), &plugin_wasm).unwrap();
    });
    let options_path = server.folder.join("config/arena.toml");
    let created = std::fs::read_to_string(&options_path).unwrap();
    assert_eq!(created, "# Seconds\ncountdown = 5\n");

    let edited = "# Custom\ncountdown = 12\n";
    std::fs::write(&options_path, edited).unwrap();
    server.type_line("reload");
    let applied = server.wait_for("applied");
    assert!(applied.contains("plugins"), "{applied}");
    assert_eq!(std::fs::read_to_string(&options_path).unwrap(), edited);

    std::fs::write(&options_path, "countdown = \"ten\"\n").unwrap();
    server.type_line("reload");
    let refused = server.wait_for("Nothing changed");
    assert!(
        refused.contains("config/arena.toml") && refused.contains("countdown"),
        "{refused}"
    );
}
