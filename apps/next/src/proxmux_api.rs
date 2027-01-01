use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::Certificate;
use serde_json::Value;

use crate::proxmux_store::StoredCluster;

#[derive(Debug, Clone)]
pub struct ConnectError {
    pub message: String,
}

pub fn normalize_base_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

pub fn http_client(cluster: &StoredCluster, http_proxy_url: &str) -> Result<Client, ConnectError> {
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(8))
        .tls_danger_accept_invalid_certs(cluster.allow_insecure_tls);
    let proxy = http_proxy_url.trim();
    if !proxy.is_empty() {
        let proxy = reqwest::Proxy::all(proxy).map_err(|_| ConnectError {
            message: "The HTTP proxy URL could not be used.".to_string(),
        })?;
        builder = builder.proxy(proxy);
    }
    let pem = cluster.trusted_cert_pem.trim();
    if !pem.is_empty() && !cluster.allow_insecure_tls {
        let cert = Certificate::from_pem(pem.as_bytes()).map_err(|_| ConnectError {
            message: "The stored cluster certificate could not be read.".to_string(),
        })?;
        builder = builder.tls_certs_only([cert]);
    }
    builder.build().map_err(|_| ConnectError {
        message: "The cluster connection could not be prepared.".to_string(),
    })
}

fn error_text(err: &reqwest::Error) -> String {
    let mut text = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(err) = source {
        text.push(' ');
        text.push_str(&err.to_string());
        source = err.source();
    }
    text.to_lowercase()
}

fn fail_connect(cluster: &StoredCluster, err: reqwest::Error) -> ConnectError {
    let text = error_text(&err);
    let tls = text.contains("certificate")
        || text.contains("tls")
        || text.contains("ssl")
        || text.contains("handshake")
        || text.contains("unknown issuer")
        || text.contains("unknownissuer");
    if tls && !cluster.allow_insecure_tls {
        if !cluster.trusted_cert_pem.trim().is_empty() {
            return ConnectError {
                message: "The cluster certificate changed.".to_string(),
            };
        }
        return ConnectError {
            message: "This cluster did not connect. The certificate is not trusted.".to_string(),
        };
    }
    ConnectError {
        message: "This cluster did not connect.".to_string(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InventoryItem {
    pub key: String,
    pub kind: String,
    pub name: String,
    pub node: String,
    pub vmid: u64,
    pub guest_type: String,
    pub status: String,
    pub template: bool,
    pub uptime: u64,
    pub cpu: f64,
    pub mem: u64,
    pub maxmem: u64,
}

fn cluster_bases(cluster: &StoredCluster) -> Vec<String> {
    let mut bases = vec![normalize_base_url(&cluster.url)];
    for url in &cluster.failover_urls {
        let base = normalize_base_url(url);
        if !base.is_empty() && !bases.iter().any(|seen| seen == &base) {
            bases.push(base);
        }
    }
    bases
}

struct ClusterAuth {
    ticket: String,
    csrf: String,
}

fn ticket_for(client: &Client, cluster: &StoredCluster, base: &str) -> Result<String, ConnectError> {
    Ok(auth_for(client, cluster, base)?.ticket)
}

fn auth_for(client: &Client, cluster: &StoredCluster, base: &str) -> Result<ClusterAuth, ConnectError> {
    let ticket_url = format!("{base}/api2/json/access/ticket");
    let mut form = vec![
        ("username", cluster.user.as_str()),
        ("password", cluster.password.as_str()),
    ];
    let totp = cluster.totp.trim();
    if !totp.is_empty() {
        form.push(("otp", totp));
    }
    let response = client
        .post(&ticket_url)
        .form(&form)
        .send()
        .map_err(|err| fail_connect(cluster, err))?;
    if !response.status().is_success() {
        return Err(ConnectError {
            message: "This cluster did not connect.".to_string(),
        });
    }
    let body: Value = response.json().map_err(|_| ConnectError {
        message: "This cluster did not connect.".to_string(),
    })?;
    let ticket = body
        .pointer("/data/ticket")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if ticket.is_empty() {
        return Err(ConnectError {
            message: "This cluster did not connect.".to_string(),
        });
    }
    let csrf = body
        .pointer("/data/CSRFPreventionToken")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok(ClusterAuth { ticket, csrf })
}

fn fetch_inventory_from(
    client: &Client,
    cluster: &StoredCluster,
    base: &str,
) -> Result<Vec<InventoryItem>, ConnectError> {
    let ticket = ticket_for(client, cluster, base)?;
    let response = client
        .get(format!("{base}/api2/json/cluster/resources"))
        .header("Cookie", format!("PVEAuthCookie={ticket}"))
        .send()
        .map_err(|err| fail_connect(cluster, err))?;
    if !response.status().is_success() {
        return Err(ConnectError {
            message: "The cluster inventory could not be read.".to_string(),
        });
    }
    let body: Value = response.json().map_err(|_| ConnectError {
        message: "The cluster inventory could not be read.".to_string(),
    })?;
    let rows = body
        .get("data")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    for row in rows {
        let kind = row.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let template = row
            .get("template")
            .map(|v| v.as_bool().unwrap_or(false) || v.as_i64().unwrap_or(0) != 0 || v.as_u64().unwrap_or(0) != 0)
            .unwrap_or(false);
        let item = match kind {
            "node" => {
                let node = row
                    .get("node")
                    .and_then(|v| v.as_str())
                    .unwrap_or("node")
                    .to_string();
                InventoryItem {
                    key: format!("node:{node}"),
                    kind: "Node".to_string(),
                    name: node.clone(),
                    node,
                    vmid: 0,
                    guest_type: String::new(),
                    status: row
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    template: false,
                    uptime: row.get("uptime").and_then(|v| v.as_u64()).unwrap_or(0),
                    cpu: row.get("cpu").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    mem: row.get("mem").and_then(|v| v.as_u64()).unwrap_or(0),
                    maxmem: row.get("maxmem").and_then(|v| v.as_u64()).unwrap_or(0),
                }
            }
            "qemu" | "lxc" => {
                let vmid = row
                    .get("vmid")
                    .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|n| n as u64)))
                    .unwrap_or(0);
                InventoryItem {
                    key: format!("{kind}:{vmid}"),
                    kind: if template {
                        "Template".to_string()
                    } else if kind == "lxc" {
                        "LXC".to_string()
                    } else {
                        "VM".to_string()
                    },
                    name: row
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("guest")
                        .to_string(),
                    node: row
                        .get("node")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    vmid,
                    guest_type: kind.to_string(),
                    status: row
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    template,
                    uptime: row.get("uptime").and_then(|v| v.as_u64()).unwrap_or(0),
                    cpu: row.get("cpu").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    mem: row.get("mem").and_then(|v| v.as_u64()).unwrap_or(0),
                    maxmem: row.get("maxmem").and_then(|v| v.as_u64()).unwrap_or(0),
                }
            }
            _ => continue,
        };
        items.push(item);
    }
    Ok(items)
}

pub fn fetch_inventory(
    cluster: &StoredCluster,
    http_proxy_url: &str,
) -> Result<Vec<InventoryItem>, ConnectError> {
    if cluster.password.trim().is_empty() {
        return Err(ConnectError {
            message: "Sign in again. This cluster has no password.".to_string(),
        });
    }
    let client = http_client(cluster, http_proxy_url)?;
    let mut last = ConnectError {
        message: "This cluster did not connect.".to_string(),
    };
    for base in cluster_bases(cluster) {
        match fetch_inventory_from(&client, cluster, &base) {
            Ok(items) => return Ok(items),
            Err(err) => last = err,
        }
    }
    Err(last)
}

fn test_connection_at(
    client: &Client,
    cluster: &StoredCluster,
    base: &str,
) -> Result<(), ConnectError> {
    let ticket = ticket_for(client, cluster, base)?;
    let version = client
        .get(format!("{base}/api2/json/version"))
        .header("Cookie", format!("PVEAuthCookie={ticket}"))
        .send()
        .map_err(|err| fail_connect(cluster, err))?;
    if !version.status().is_success() {
        return Err(ConnectError {
            message: "This cluster did not connect.".to_string(),
        });
    }
    Ok(())
}

pub fn test_connection(cluster: &StoredCluster, http_proxy_url: &str) -> Result<(), ConnectError> {
    if cluster.password.trim().is_empty() {
        return Err(ConnectError {
            message: "Sign in again. This cluster has no password.".to_string(),
        });
    }
    let client = http_client(cluster, http_proxy_url)?;
    let mut last = ConnectError {
        message: "This cluster did not connect.".to_string(),
    };
    for base in cluster_bases(cluster) {
        match test_connection_at(&client, cluster, &base) {
            Ok(()) => return Ok(()),
            Err(err) => last = err,
        }
    }
    Err(last)
}

pub fn guest_power(
    cluster: &StoredCluster,
    http_proxy_url: &str,
    node: &str,
    guest_type: &str,
    vmid: u64,
    action: &str,
) -> Result<(), ConnectError> {
    if cluster.password.trim().is_empty() {
        return Err(ConnectError {
            message: "Sign in again. This cluster has no password.".to_string(),
        });
    }
    let client = http_client(cluster, http_proxy_url)?;
    let mut last = ConnectError {
        message: "The guest power action failed.".to_string(),
    };
    for base in cluster_bases(cluster) {
        match guest_power_at(&client, cluster, &base, node, guest_type, vmid, action) {
            Ok(()) => return Ok(()),
            Err(err) => last = err,
        }
    }
    Err(last)
}

fn guest_power_at(
    client: &Client,
    cluster: &StoredCluster,
    base: &str,
    node: &str,
    guest_type: &str,
    vmid: u64,
    action: &str,
) -> Result<(), ConnectError> {
    let auth = auth_for(client, cluster, base)?;
    let response = client
        .post(format!(
            "{base}/api2/json/nodes/{node}/{guest_type}/{vmid}/status/{action}"
        ))
        .header("Cookie", format!("PVEAuthCookie={}", auth.ticket))
        .header("CSRFPreventionToken", auth.csrf)
        .send()
        .map_err(|err| fail_connect(cluster, err))?;
    if !response.status().is_success() {
        return Err(ConnectError {
            message: "The guest power action failed.".to_string(),
        });
    }
    Ok(())
}
