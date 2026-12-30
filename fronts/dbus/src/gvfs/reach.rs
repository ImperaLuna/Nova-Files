use std::net::{TcpStream, ToSocketAddrs as _};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use nova_files_network_api::Server;

const SMB_PORT: u16 = 445;
const TIMEOUT: Duration = Duration::from_secs(5);
const THREAD: &str = "nova-files-dbus-reach";

pub fn answers(server: &Server) -> bool {
    let (server, port) = (server.name.clone(), server.port.unwrap_or(SMB_PORT));
    let (sender, answered) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name(THREAD.to_owned())
        .spawn(move || {
            let connected = (server.as_str(), port)
                .to_socket_addrs()
                .is_ok_and(|mut all| {
                    all.any(|address| TcpStream::connect_timeout(&address, TIMEOUT).is_ok())
                });
            sender.send(connected).ok();
        });
    spawned.is_ok() && answered.recv_timeout(TIMEOUT) == Ok(true)
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn at(server: &str, port: u16) -> Server {
        Server {
            name: server.to_owned(),
            port: Some(port),
            user: None,
        }
    }

    #[test]
    fn only_a_server_that_listens_answers() {
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        assert!(answers(&at("127.0.0.1", port)));
        drop(server);
        assert!(!answers(&at("127.0.0.1", port)));
        assert!(!answers(&at("nowhere.invalid", port)));
    }
}
