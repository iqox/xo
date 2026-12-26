use std::net::{TcpListener, UdpSocket};
use std::process::{Command, Stdio};

#[test]
fn a_port_in_use_is_explained() {
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = udp.local_addr().unwrap().port();
    let _tcp = TcpListener::bind(("127.0.0.1", port));
    let folder = std::env::temp_dir().join(format!("xo-port-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let settings = format!(
        "[server]\nport = {port}\nlisten_address = \"127.0.0.1\"\nlan = false\nxbox_auth = false\n"
    );
    std::fs::write(folder.join("xo.toml"), settings).unwrap();
    let ended = Command::new(env!("CARGO_BIN_EXE_xo"))
        .current_dir(&folder)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    let told = String::from_utf8_lossy(&ended.stdout);
    let reason = format!("port {port} is used by another program");
    assert!(told.contains(&reason), "{told}");
    assert!(!ended.status.success());
}
