use crate::app::{API_VERSION, App, Shared};
use socket2::{Domain, Protocol, Socket, Type};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;
use tokio::net::UdpSocket;

const GROUP: Ipv4Addr = Ipv4Addr::new(239, 0, 0, 250);
const PORTS: [u16; 2] = [32410, 32414];

pub async fn run(app: Shared, port: u16) {
    for listen in PORTS {
        tokio::spawn(answer(app.clone(), listen, port));
    }
}

fn open(port: u16) -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.set_reuse_port(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)).into())?;
    let _ = socket.join_multicast_v4(&GROUP, &Ipv4Addr::UNSPECIFIED);
    UdpSocket::from_std(socket.into())
}

fn reply(app: &App, port: u16) -> String {
    format!(
        "HTTP/1.0 200 OK\r\nContent-Type: plex/media-server\r\nName: {}\r\nPort: {port}\r\nResource-Identifier: {}\r\nUpdated-At: {}\r\nVersion: {API_VERSION}\r\n\r\n",
        app.friendly_name().replace(['\r', '\n'], " "),
        app.machine_id,
        app.started_at,
    )
}

async fn answer(app: Shared, listen: u16, port: u16) {
    let socket = match open(listen) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("other devices cannot find this server by themselves: port {listen} is not available ({e})");
            return;
        }
    };
    let mut buf = [0u8; 1500];
    loop {
        let Ok((n, from)) = socket.recv_from(&mut buf).await else {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        };
        let is_near = matches!(from, SocketAddr::V4(a) if near(a));
        if is_near && buf[..n].starts_with(b"M-SEARCH ") && app.prefs.flag("GdmEnabled") {
            let _ = socket.send_to(reply(&app, port).as_bytes(), from).await;
        }
    }
}

fn near(a: SocketAddrV4) -> bool {
    crate::auth::is_private((*a.ip()).into())
}
