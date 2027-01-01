use std::io::Read;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::Duration;

use crate::hosts::{load_host_list, ListedHost};
use crate::proxmux_api::{guest_power, guest_state, ConnectError, InventoryItem};
use crate::proxmux_store::StoredCluster;

const SSH_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PowerAction {
    Start,
    Shutdown,
    Stop,
    Reboot,
    Reset,
    Suspend,
    Pause,
    Resume,
}

impl PowerAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Start guest",
            Self::Shutdown => "Shutdown",
            Self::Stop => "Stop guest",
            Self::Reboot => "Reboot guest",
            Self::Reset => "Reset guest",
            Self::Suspend => "Suspend guest",
            Self::Pause => "Pause guest",
            Self::Resume => "Resume guest",
        }
    }

    /// The question and the confirming button for an action that asks first.
    pub fn question(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Stop => Some(("Stop this guest?", "Confirm stop")),
            Self::Reset => Some(("Reset this guest?", "Confirm reset")),
            Self::Suspend => Some(("Suspend this guest?", "Confirm suspend")),
            _ => None,
        }
    }

    pub fn requested(self) -> &'static str {
        match self {
            Self::Start => "The guest is starting.",
            Self::Shutdown => "The guest is shutting down.",
            Self::Stop => "The guest is stopping.",
            Self::Reboot => "The guest is rebooting.",
            Self::Reset => "The guest is resetting.",
            Self::Suspend => "The guest is being suspended.",
            Self::Pause => "The guest is pausing.",
            Self::Resume => "The guest is resuming.",
        }
    }

    // Proxmox VE has no pause request. Without todisk, suspend pauses the guest in memory.
    fn request(self) -> (&'static str, &'static [(&'static str, &'static str)]) {
        match self {
            Self::Start => ("start", &[]),
            Self::Shutdown => ("shutdown", &[]),
            Self::Stop => ("stop", &[]),
            Self::Reboot => ("reboot", &[]),
            Self::Reset => ("reset", &[]),
            Self::Suspend => ("suspend", &[("todisk", "1")]),
            Self::Pause => ("suspend", &[]),
            Self::Resume => ("resume", &[]),
        }
    }
}

pub fn is_guest(item: &InventoryItem) -> bool {
    !item.template && item.vmid != 0 && (item.kind == "VM" || item.kind == "LXC")
}

pub fn offered_power_actions(item: &InventoryItem, paused: bool) -> Vec<PowerAction> {
    use PowerAction::*;
    if !is_guest(item) {
        return Vec::new();
    }
    if item.status != "running" {
        return vec![Start];
    }
    if !item.qemu {
        return vec![Shutdown, Stop, Reboot];
    }
    if paused {
        return vec![Resume, Stop, Reset];
    }
    vec![Shutdown, Stop, Reboot, Reset, Suspend, Pause]
}

pub fn run_power_action(
    cluster: &StoredCluster,
    http_proxy_url: &str,
    item: &InventoryItem,
    action: PowerAction,
) -> Result<(), ConnectError> {
    let (endpoint, form) = action.request();
    guest_power(cluster, http_proxy_url, item, endpoint, form)
}

#[derive(Debug, Clone, PartialEq)]
pub enum SshTarget {
    Saved(String),
    Address(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GuestDetails {
    pub key: String,
    pub paused: bool,
    pub ssh: Option<SshTarget>,
}

/// Ask the cluster about the selected guest, and whether SSH answers at a known address.
pub fn guest_details(
    cluster: &StoredCluster,
    http_proxy_url: &str,
    item: &InventoryItem,
) -> GuestDetails {
    let mut details = GuestDetails {
        key: item.key.clone(),
        ..GuestDetails::default()
    };
    if !is_guest(item) || item.status != "running" {
        return details;
    }
    let Ok(state) = guest_state(cluster, http_proxy_url, item) else {
        return details;
    };
    details.paused = state.paused;
    let hosts = load_host_list().hosts;
    details.ssh = state.addresses.iter().find_map(|address| {
        let saved = saved_host(&hosts, &[address, &item.name]);
        let port = saved.map(|host| host.port).unwrap_or(22);
        ssh_answers(address, port).then(|| match saved {
            Some(host) => SshTarget::Saved(host.alias.clone()),
            None => SshTarget::Address(address.clone()),
        })
    });
    details
}

pub fn node_ssh_target(node: &str) -> SshTarget {
    match saved_host(&load_host_list().hosts, &[node]) {
        Some(host) => SshTarget::Saved(host.alias.clone()),
        None => SshTarget::Address(node.to_string()),
    }
}

// Earlier names win, so an address match beats a host that only shares the guest name.
fn saved_host<'a>(hosts: &'a [ListedHost], names: &[&str]) -> Option<&'a ListedHost> {
    names.iter().find_map(|name| {
        hosts.iter().find(|host| {
            host.host_name.eq_ignore_ascii_case(name) || host.alias.eq_ignore_ascii_case(name)
        })
    })
}

fn ssh_answers(address: &str, port: u16) -> bool {
    let Ok(ip) = address.parse::<IpAddr>() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&SocketAddr::new(ip, port), SSH_PROBE_TIMEOUT)
    else {
        return false;
    };
    let mut start = [0_u8; 4];
    stream.set_read_timeout(Some(SSH_PROBE_TIMEOUT)).is_ok()
        && stream.read_exact(&mut start).is_ok()
        && &start == b"SSH-"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    fn item(kind: &str, status: &str) -> InventoryItem {
        InventoryItem {
            key: "k".into(),
            kind: kind.into(),
            name: "web".into(),
            template: kind == "Template",
            uptime: 0,
            cpu: 0.0,
            mem: 0,
            maxmem: 0,
            node: "nodeone".into(),
            vmid: 7,
            status: status.into(),
            qemu: kind == "VM",
        }
    }

    #[test]
    fn power_actions_follow_guest_kind_and_state() {
        use PowerAction::*;
        let offered = |kind, status, paused| offered_power_actions(&item(kind, status), paused);
        assert_eq!(offered("VM", "running", false), [Shutdown, Stop, Reboot, Reset, Suspend, Pause]);
        assert_eq!(offered("VM", "running", true), [Resume, Stop, Reset]);
        assert_eq!(offered("VM", "stopped", false), [Start]);
        assert_eq!(offered("LXC", "running", false), [Shutdown, Stop, Reboot]);
        assert_eq!(offered("LXC", "stopped", false), [Start]);
        assert!(offered("Template", "stopped", false).is_empty());
        assert!(offered("Node", "online", false).is_empty());
    }

    #[test]
    fn pause_stays_in_memory_and_suspend_goes_to_disk() {
        assert_eq!(PowerAction::Pause.request(), ("suspend", &[][..]));
        assert_eq!(PowerAction::Suspend.request(), ("suspend", &[("todisk", "1")][..]));
    }

    #[test]
    fn an_address_match_beats_a_name_match() {
        let host = |alias: &str, name: &str| ListedHost {
            alias: alias.into(),
            host_name: name.into(),
            user: String::new(),
            port: 22,
        };
        let hosts = [host("web", "other.example"), host("front", "192.0.2.5")];
        let alias = |names: &[&str]| saved_host(&hosts, names).map(|host| host.alias.clone());
        assert_eq!(alias(&["192.0.2.5", "web"]).as_deref(), Some("front"));
        assert_eq!(alias(&["192.0.2.9", "WEB"]).as_deref(), Some("web"));
        assert_eq!(alias(&["192.0.2.9", "db"]), None);
    }

    #[test]
    fn only_an_ssh_banner_counts_as_an_answer() {
        for (banner, expected) in [("SSH-2.0-test\r\n", true), ("HTTP/1.1 400\r\n", false)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.write_all(banner.as_bytes());
            });
            assert_eq!(ssh_answers("127.0.0.1", port), expected);
            server.join().unwrap();
        }
    }
}
