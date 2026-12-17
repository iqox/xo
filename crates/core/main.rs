#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::SocketAddr;
use std::pin::pin;

use xo_raknet::{ListenerConfig, RakNetListener, ServerAdvertisement};

const SERVER_PORT: u16 = 19132;
const SERVER_GUID: i64 = 0x424242424242;

#[tokio::main]
async fn main() -> Result<(), std::io::Error> {
    let advertisement = ServerAdvertisement {
        motd: "xo".to_owned(),
        protocol: 2259,
        version: "1.26.70".to_owned(),
        online_players: 0,
        max_players: 20,
        server_guid: SERVER_GUID,
        sub_motd: "xo".to_owned(),
        gamemode: "Survival".to_owned(),
        port_v4: SERVER_PORT,
        port_v6: 19133,
    };

    let config = ListenerConfig::new(advertisement);
    let bind_addr = SocketAddr::from(([0, 0, 0, 0], SERVER_PORT));
    let mut listener = RakNetListener::bind(bind_addr, config).await?;

    println!("xo listening on {}", listener.local_addr());

    let mut shutdown = pin!(tokio::signal::ctrl_c());

    loop {
        tokio::select! {
            conn = listener.accept() => {
                let Some(conn) = conn else {
                    break;
                };
                println!(
                    "connection from {} (mtu={}, client_guid={:#x})",
                    conn.peer(),
                    conn.mtu(),
                    conn.client_guid()
                );
            }
            signal = &mut shutdown => {
                signal?;
                println!("shutdown signal received");
                break;
            }
        }
    }

    listener.close().await;
    println!("listener closed");
    Ok(())
}
