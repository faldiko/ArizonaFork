//! Measure ICMP round trips to the game hosts returned by the server feed.
//! The UI only requests a refresh, never supplies a network address.
use crate::{config::Game, net::Server};
use serde_json::{Value, json};
use std::{
    net::{Ipv4Addr, ToSocketAddrs},
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    NetworkManagement::IpHelper::{ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho},
};

fn echo(ip: Ipv4Addr) -> Option<u32> {
    let data = *b"ArizonaFork";
    let mut buf = [0usize; 32];
    // SAFETY: IcmpSendEcho is synchronous, buf is aligned and has room for
    // ICMP_ECHO_REPLY, the request payload and the documented extra eight bytes.
    unsafe {
        let handle = IcmpCreateFile();
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let count = IcmpSendEcho(
            handle,
            u32::from_ne_bytes(ip.octets()),
            data.as_ptr().cast(),
            data.len() as u16,
            std::ptr::null(),
            buf.as_mut_ptr().cast(),
            std::mem::size_of_val(&buf) as u32,
            900,
        );
        IcmpCloseHandle(handle);
        if count == 0 {
            return None;
        }
        let reply = &*buf.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (reply.Status == 0 && reply.Address == u32::from_ne_bytes(ip.octets()))
            .then_some(reply.RoundTripTime)
    }
}
fn measure(s: &Server) -> Option<u32> {
    if !s.ip.ends_with(".arizona-rp.com") {
        return None;
    }
    let ip = (s.ip.as_str(), s.port)
        .to_socket_addrs()
        .ok()?
        .find_map(|addr| match addr.ip() {
            std::net::IpAddr::V4(ip)
                if !ip.is_private()
                    && !ip.is_loopback()
                    && !ip.is_link_local()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !ip.is_broadcast() =>
            {
                Some(ip)
            }
            _ => None,
        })?;
    echo(ip)
}
pub fn sample(servers: &Value, game: Game, selected: u32, all: bool) -> Value {
    let mut rows: Vec<_> = servers[game.id()]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["number"].as_u64())
        .filter(|&n| all || n == u64::from(selected))
        .take(80)
        .filter_map(|n| Server::select(servers, game, n as u32).ok())
        .collect();
    rows.sort_by_key(|s| s.number != selected);
    let pending = Mutex::new(rows.into_iter());
    let result = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..if all { 6 } else { 1 } {
            scope.spawn(|| {
                loop {
                    let Some(s) = pending.lock().unwrap().next() else {
                        break;
                    };
                    let ms = measure(&s);
                    result
                        .lock()
                        .unwrap()
                        .push(json!({"number":s.number,"host":s.ip,"ms":ms}));
                }
            });
        }
    });
    json!({"event":"pings","game":game,"items":result.into_inner().unwrap()})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unavailable_ping_is_not_zero() {
        let data = json!({"arizona":[{"number":1,"ip":"example.org","name":"Offline","port":7777,"maxplayers":500}]});
        let result = sample(&data, Game::Arizona, 1, false);
        assert_eq!(result["items"].as_array().unwrap().len(), 1);
        assert!(result["items"][0]["ms"].is_null());
    }
    #[test]
    #[ignore = "Uses Windows ICMP loopback"]
    fn loopback() {
        assert!(echo(Ipv4Addr::LOCALHOST).is_some());
        let host = Server {
            number: 21,
            name: "Queen-Creek".into(),
            ip: "queencreek.arizona-rp.com".into(),
            port: 7777,
            maxplayers: 1000,
            additional_ips: vec![],
        };
        println!("ICMP Queen-Creek: {:?}", measure(&host));
    }
}
