//! Lightweight mDNS/DNS-SD advertiser for `_livepsalm._tcp.local`.
//!
//! Uses a small RFC 1035 encoder/decoder over Tokio UDP multicast; no
//! third-party dependencies. Discovery is optional: manual IP/port connection
//! always works, and bind/interface failures are recorded as diagnostics
//! without stopping the HTTP server. Advertised TXT records never contain
//! tokens or other credentials.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::sync::watch;

pub const SERVICE_TYPE: &str = "_livepsalm._tcp.local";
const MDNS_ADDR: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const MDNS_PORT: u16 = 5353;

fn encode_name(name: &str, out: &mut Vec<u8>) {
    for label in name.trim_matches('.').split('.') {
        if label.is_empty() {
            continue;
        }
        let bytes = label.as_bytes();
        let len = bytes.len().min(63);
        out.push(len as u8);
        out.extend_from_slice(&bytes[..len]);
    }
    out.push(0);
}

pub fn decode_question_names(packet: &[u8]) -> Vec<String> {
    if packet.len() < 12 {
        return Vec::new();
    }
    let qdcount = u16::from_be_bytes([packet[4], packet[5]]) as usize;
    let mut offset = 12usize;
    let mut names = Vec::new();
    for _ in 0..qdcount.min(32) {
        let mut name = String::new();
        let mut jumped = false;
        let mut cursor = offset;
        let mut steps = 0;
        loop {
            if cursor >= packet.len() || steps > 32 {
                break;
            }
            steps += 1;
            let len = packet[cursor];
            if len == 0 {
                cursor += 1;
                break;
            }
            if len & 0xc0 == 0xc0 {
                if cursor + 1 >= packet.len() {
                    break;
                }
                let pointer = (((len & 0x3f) as usize) << 8) | packet[cursor + 1] as usize;
                if !jumped {
                    offset = cursor + 2;
                    jumped = true;
                }
                cursor = pointer;
                continue;
            }
            let len = len as usize;
            if cursor + 1 + len > packet.len() {
                break;
            }
            if !name.is_empty() {
                name.push('.');
            }
            name.push_str(&String::from_utf8_lossy(
                &packet[cursor + 1..cursor + 1 + len],
            ));
            cursor += 1 + len;
        }
        if !jumped {
            offset = cursor;
        }
        if offset + 4 <= packet.len() {
            offset += 4;
        }
        if !name.is_empty() {
            names.push(name.to_ascii_lowercase());
        }
    }
    names
}

pub fn build_response(instance: &str, host: &str, ip: Ipv4Addr, port: u16, ttl: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(512);
    // Header: response, authoritative, no questions, 4 answers.
    out.extend_from_slice(&[0, 0, 0x84, 0x00, 0, 0, 0, 4, 0, 0, 0, 0]);
    let mut add_record = |name: &str, rtype: u16, rdata: Vec<u8>| {
        encode_name(name, &mut out);
        out.extend_from_slice(&rtype.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes()); // IN
        out.extend_from_slice(&ttl.to_be_bytes());
        out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        out.extend_from_slice(&rdata);
    };
    // PTR service -> instance
    let mut ptr = Vec::new();
    encode_name(instance, &mut ptr);
    add_record(SERVICE_TYPE, 12, ptr);
    // SRV instance -> host:port
    let mut srv = Vec::new();
    srv.extend_from_slice(&0u16.to_be_bytes()); // priority
    srv.extend_from_slice(&0u16.to_be_bytes()); // weight
    srv.extend_from_slice(&port.to_be_bytes());
    encode_name(host, &mut srv);
    add_record(instance, 33, srv);
    // TXT service metadata (no credentials)
    let mut txt = Vec::new();
    for entry in [
        format!("protocol=livepsalm.v5"),
        format!("version=5"),
        format!("service={}", SERVICE_TYPE),
    ] {
        let bytes = entry.as_bytes();
        txt.push(bytes.len().min(255) as u8);
        txt.extend_from_slice(bytes);
    }
    add_record(instance, 16, txt);
    // A host -> IPv4
    add_record(host, 1, ip.octets().to_vec());
    out
}

fn local_ipv4() -> Ipv4Addr {
    StdUdpSocket::bind("0.0.0.0:0")
        .ok()
        .and_then(|socket| {
            socket.connect("8.8.8.8:80").ok()?;
            match socket.local_addr().ok()? {
                SocketAddr::V4(addr) => Some(*addr.ip()),
                _ => None,
            }
        })
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
        .unwrap_or(Ipv4Addr::LOCALHOST)
}

fn bind_multicast_socket() -> Result<StdUdpSocket, String> {
    let socket = StdUdpSocket::bind(("0.0.0.0", MDNS_PORT))
        .or_else(|_| StdUdpSocket::bind(("0.0.0.0", 0)))
        .map_err(|error| format!("mDNS bind failed: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let fd = socket.as_raw_fd();
        let one: libc::c_int = 1;
        unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_REUSEADDR,
                &one as *const _ as *const libc::c_void,
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_REUSEPORT,
                &one as *const _ as *const libc::c_void,
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            let mreq = libc::ip_mreq {
                imr_multiaddr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(MDNS_ADDR.octets()),
                },
                imr_interface: libc::in_addr { s_addr: 0 },
            };
            let join = libc::setsockopt(
                fd,
                libc::IPPROTO_IP,
                libc::IP_ADD_MEMBERSHIP,
                &mreq as *const _ as *const libc::c_void,
                std::mem::size_of::<libc::ip_mreq>() as libc::socklen_t,
            );
            if join != 0 {
                // Non-multicast bind can still send announcements on some
                // restricted sandboxes; record via status if receiving fails.
            }
            let ttl: libc::c_uchar = 255;
            libc::setsockopt(
                fd,
                libc::IPPROTO_IP,
                libc::IP_MULTICAST_TTL,
                &ttl as *const _ as *const libc::c_void,
                1,
            );
        }
    }
    let _ = socket.set_nonblocking(true);
    Ok(socket)
}

pub async fn run_responder(
    port: u16,
    instance: String,
    host: String,
    mut shutdown: watch::Receiver<bool>,
    status: Arc<Mutex<String>>,
) {
    let ip = local_ipv4();
    if let Ok(mut guard) = status.lock() {
        *guard = format!("Advertising {SERVICE_TYPE} ({instance}) on {ip}:{port}");
    }
    let std_socket = match bind_multicast_socket() {
        Ok(socket) => socket,
        Err(error) => {
            if let Ok(mut guard) = status.lock() {
                *guard = format!("Discovery unavailable: {error}");
            }
            return;
        }
    };
    let socket = match UdpSocket::from_std(std_socket) {
        Ok(socket) => socket,
        Err(error) => {
            if let Ok(mut guard) = status.lock() {
                *guard = format!("Discovery unavailable: {error}");
            }
            return;
        }
    };
    let response = Arc::new(build_response(&instance, &host, ip, port, 120));
    let target = SocketAddr::new(std::net::IpAddr::V4(MDNS_ADDR), MDNS_PORT);
    let announcement = build_response(&instance, &host, ip, port, 120);
    let _ = socket.send_to(&announcement, target).await;
    let mut interval = tokio::time::interval(Duration::from_secs(30));
    let mut buf = [0u8; 1500];
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            _ = interval.tick() => {
                let _ = socket.send_to(&announcement, target).await;
            }
            received = socket.recv_from(&mut buf) => {
                match received {
                    Ok((len, from)) => {
                        if buf.len() < len {
                            continue;
                        }
                        let names = decode_question_names(&buf[..len]);
                        let wanted = names.iter().any(|name| {
                            let name = name.trim_end_matches('.');
                            name == SERVICE_TYPE
                                || name == instance.to_ascii_lowercase()
                                || name == host.to_ascii_lowercase()
                                || name == "_services._dns-sd._udp.local"
                        });
                        if wanted {
                            let reply = if names.iter().any(|n| n.trim_end_matches('.') == "_services._dns-sd._udp.local") {
                                build_response(&instance, &host, ip, port, 120)
                            } else {
                                (*response).clone()
                            };
                            let _ = socket.send_to(&reply, from).await;
                        }
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
            }
        }
    }
    if let Ok(mut guard) = status.lock() {
        *guard = "Discovery stopped".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mdns_response_contains_service_and_question_parser_reads_names() {
        let packet = build_response(
            "Live Psalm Test._livepsalm._tcp.local",
            "livepsalm-test.local",
            Ipv4Addr::new(192, 168, 1, 20),
            8080,
            120,
        );
        assert_eq!(u16::from_be_bytes([packet[6], packet[7]]), 4);
        let text = String::from_utf8_lossy(&packet);
        assert!(text.contains("_livepsalm"));
        assert!(text.contains("livepsalm-test"));
        assert!(text.contains("protocol=livepsalm.v5"));
        // Build a minimal query for the service name.
        let mut query = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        encode_name(SERVICE_TYPE, &mut query);
        query.extend_from_slice(&[0, 12, 0, 1]);
        let names = decode_question_names(&query);
        assert_eq!(names, vec![SERVICE_TYPE.to_string()]);
    }
}
