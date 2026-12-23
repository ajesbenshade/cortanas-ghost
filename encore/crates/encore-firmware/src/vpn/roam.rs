//! WireGuard roaming helpers: IPv4 preference, local-address change
//! detection, and split-tunnel / full-tunnel route planning.
//!
//! The speaker is a WireGuard client of `cortana.esbenshade.online:51821`.
//! When it travels or switches Wi-Fi, the UDP socket stays bound to the old
//! path unless we rebind, and a full-tunnel AllowedIPs of `0.0.0.0/0` will
//! swallow the encrypted packets unless the peer endpoint has a host route
//! via the LAN gateway.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// Prefer an IPv4 address when DNS returns a mixed set. The Invoke kernel
/// path and the home WireGuard listener are IPv4.
pub fn prefer_ipv4(addrs: impl IntoIterator<Item = SocketAddr>) -> Option<SocketAddr> {
    let mut first = None;
    for addr in addrs {
        if first.is_none() {
            first = Some(addr);
        }
        if addr.is_ipv4() {
            return Some(addr);
        }
    }
    first
}

/// True when AllowedIPs would capture the WireGuard UDP packets themselves.
pub fn needs_endpoint_host_route(allowed_ips: &str) -> bool {
    allowed_ips.split(',').any(|cidr| {
        let cidr = cidr.trim();
        cidr == "0.0.0.0/0" || cidr == "::/0"
    })
}

/// Rebind the UDP socket when the peer moved or this speaker's addresses changed.
pub fn should_rebind(endpoint_changed: bool, local_changed: bool, send_failed: bool) -> bool {
    endpoint_changed || local_changed || send_failed
}

/// Parse `host:port`, including a bare IPv4 host.
pub fn split_endpoint(endpoint: &str) -> Option<(&str, u16)> {
    let (host, port) = endpoint.rsplit_once(':')?;
    if host.is_empty() {
        return None;
    }
    let port = port.parse().ok()?;
    Some((host.trim_matches(|c| c == '[' || c == ']'), port))
}

/// Host route target for the resolved peer.
pub fn host_route_cidr(endpoint: SocketAddr) -> String {
    match endpoint.ip() {
        IpAddr::V4(ip) => format!("{ip}/32"),
        IpAddr::V6(ip) => format!("{ip}/128"),
    }
}

/// Compare two local-address snapshots without caring about order.
pub fn local_addrs_changed(before: &[Ipv4Addr], after: &[Ipv4Addr]) -> bool {
    let mut a = before.to_vec();
    let mut b = after.to_vec();
    a.sort();
    b.sort();
    a != b
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6};

    #[test]
    fn prefers_ipv4_over_ipv6() {
        let v6 = SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 51821, 0, 0));
        let v4 = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 8), 51821));
        assert_eq!(prefer_ipv4([v6, v4]), Some(v4));
        assert_eq!(prefer_ipv4([v6]), Some(v6));
        assert_eq!(prefer_ipv4([]), None);
    }

    #[test]
    fn full_tunnel_needs_a_host_route() {
        assert!(needs_endpoint_host_route("0.0.0.0/0"));
        assert!(needs_endpoint_host_route("10.77.0.0/24, 0.0.0.0/0"));
        assert!(!needs_endpoint_host_route("10.77.0.0/24"));
        assert!(!needs_endpoint_host_route(""));
    }

    #[test]
    fn rebind_on_roam_or_send_failure() {
        assert!(should_rebind(true, false, false));
        assert!(should_rebind(false, true, false));
        assert!(should_rebind(false, false, true));
        assert!(!should_rebind(false, false, false));
    }

    #[test]
    fn portable_endpoint_parses() {
        assert_eq!(
            split_endpoint("cortana.esbenshade.online:51821"),
            Some(("cortana.esbenshade.online", 51821))
        );
        assert_eq!(
            split_endpoint("10.77.0.1:51821"),
            Some(("10.77.0.1", 51821))
        );
        assert_eq!(split_endpoint("no-port"), None);
    }

    #[test]
    fn local_address_order_does_not_look_like_a_roam() {
        let a = [Ipv4Addr::new(192, 168, 1, 84), Ipv4Addr::new(10, 55, 55, 1)];
        let b = [Ipv4Addr::new(10, 55, 55, 1), Ipv4Addr::new(192, 168, 1, 84)];
        assert!(!local_addrs_changed(&a, &b));
        assert!(local_addrs_changed(
            &a,
            &[Ipv4Addr::new(192, 168, 1, 19), Ipv4Addr::new(10, 55, 55, 1)]
        ));
    }
}
