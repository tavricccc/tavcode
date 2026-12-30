//! Direct connections from the same network. The service itself only listens on this computer;
//! while the setting is on, it also listens on each private address the computer has.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

/// Adapters that only reach virtual machines and containers on this computer.
const VIRTUAL_ADAPTERS: [&str; 7] = ["vethernet", "virtualbox", "vmware", "docker", "br-", "veth", "virbr"];

#[derive(Default)]
pub struct LanListeners {
    open: Mutex<HashMap<Ipv4Addr, JoinHandle<()>>>,
}

impl LanListeners {
    /// Opens and closes listeners to match `addresses`, and returns those that listen.
    pub async fn sync(&self, addresses: Vec<Ipv4Addr>, port: u16, app: impl Fn() -> axum::Router) -> Vec<Ipv4Addr> {
        let mut open = self.open.lock().await;
        open.retain(|ip, server| {
            let keep = addresses.contains(ip) && !server.is_finished();
            if !keep {
                server.abort();
            }
            keep
        });
        for ip in &addresses {
            if open.contains_key(ip) {
                continue;
            }
            let listener = match TcpListener::bind((*ip, port)).await {
                Ok(listener) => listener,
                Err(error) => {
                    eprintln!("[tavcode-daemon] cannot listen on {ip}:{port}: {error}");
                    continue;
                }
            };
            let service = app().into_make_service_with_connect_info::<SocketAddr>();
            open.insert(*ip, tokio::spawn(async move {
                let _ = axum::serve(listener, service).await;
            }));
        }
        addresses.into_iter().filter(|ip| open.contains_key(ip)).collect()
    }
}

/// Home and office networks, and the range Tailscale uses.
fn is_private_network(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_private() || (a == 100 && (64..128).contains(&b))
}

/// Private addresses of this computer, the one that leads to the internet first.
pub fn private_addresses() -> Vec<Ipv4Addr> {
    // Connecting a UDP socket sends nothing. It only picks the outgoing address.
    let main = UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| {
            socket.connect("1.1.1.1:53")?;
            socket.local_addr()
        })
        .ok()
        .map(|addr| addr.ip());
    let mut found: Vec<Ipv4Addr> = sysinfo::Networks::new_with_refreshed_list()
        .iter()
        .filter(|(name, _)| {
            let name = name.to_ascii_lowercase();
            !VIRTUAL_ADAPTERS.iter().any(|prefix| name.starts_with(prefix))
        })
        .flat_map(|(_, network)| network.ip_networks().iter().map(|net| net.addr))
        .filter_map(|ip| match ip {
            IpAddr::V4(ip) if is_private_network(ip) => Some(ip),
            _ => None,
        })
        .collect();
    found.sort_by_key(|ip| (Some(IpAddr::V4(*ip)) != main, *ip));
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_networks_count() {
        for ip in ["192.168.1.10", "10.0.0.2", "172.20.1.1", "100.100.4.5"] {
            assert!(is_private_network(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "127.0.0.1", "169.254.3.4", "100.20.1.1", "172.40.1.1"] {
            assert!(!is_private_network(ip.parse().unwrap()), "{ip}");
        }
    }

    #[tokio::test]
    async fn listeners_follow_the_addresses() {
        let lan = LanListeners::default();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let here = Ipv4Addr::LOCALHOST;
        assert_eq!(lan.sync(vec![here], port, axum::Router::new).await, [here]);
        assert!(tokio::net::TcpStream::connect((here, port)).await.is_ok());
        assert!(lan.sync(vec![], port, axum::Router::new).await.is_empty());
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(tokio::net::TcpStream::connect((here, port)).await.is_err());
    }
}
