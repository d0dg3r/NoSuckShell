use std::time::Duration;

use base64::Engine;
use freya::terminal::{TerminalBackend, TerminalError, TerminalOutput};
use futures_util::{SinkExt, StreamExt};
use reqwest::Url;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::timeout;
use tokio_native_tls::TlsStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::proxmux_api::{console_ticket, ConsoleTicket, InventoryItem};
use crate::proxmux_store::StoredCluster;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const KEEP_ALIVE: Duration = Duration::from_secs(30);

type ConsoleSocket = WebSocketStream<TlsStream<TcpStream>>;

enum ConsoleInput {
    Data(Vec<u8>),
    Size { rows: u16, cols: u16 },
}

/// An LXC console or a node shell, drawn by the session view.
pub struct ConsoleBackend {
    cluster: StoredCluster,
    http_proxy_url: String,
    item: InventoryItem,
    input: Option<UnboundedSender<ConsoleInput>>,
}

impl ConsoleBackend {
    pub fn new(cluster: StoredCluster, http_proxy_url: String, item: InventoryItem) -> Self {
        Self {
            cluster,
            http_proxy_url,
            item,
            input: None,
        }
    }
}

impl TerminalBackend for ConsoleBackend {
    fn start(&mut self, output: TerminalOutput) -> Result<(), TerminalError> {
        // Dropping the backend drops the sender, which ends the task and closes the connection.
        let (sender, receiver) = unbounded_channel();
        self.input = Some(sender);
        let cluster = self.cluster.clone();
        let proxy = self.http_proxy_url.clone();
        let item = self.item.clone();
        tokio::spawn(async move {
            let end = run_console(cluster, proxy, item, receiver, &output).await;
            let message = match end {
                Ok(()) => "The console closed.".to_string(),
                Err(message) => message,
            };
            let _ = output.write(format!("\r\n{message}\r\n").into_bytes());
        });
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> Result<(), TerminalError> {
        self.send(ConsoleInput::Data(data.to_vec()))
            .ok_or_else(|| TerminalError::WriteError("The console is not open.".to_string()))
    }

    fn resize(&mut self, rows: u16, cols: u16) {
        let _ = self.send(ConsoleInput::Size { rows, cols });
    }
}

impl ConsoleBackend {
    fn send(&self, input: ConsoleInput) -> Option<()> {
        self.input.as_ref()?.send(input).ok()
    }
}

async fn run_console(
    cluster: StoredCluster,
    proxy: String,
    item: InventoryItem,
    mut input: UnboundedReceiver<ConsoleInput>,
    output: &TerminalOutput,
) -> Result<(), String> {
    let asked = (cluster.clone(), proxy.clone());
    let ticket = tokio::task::spawn_blocking(move || console_ticket(&asked.0, &asked.1, &item))
        .await
        .map_err(|_| "The console ticket request failed.".to_string())?
        .map_err(|err| err.message)?;
    let mut socket = open_socket(&cluster, &proxy, &ticket).await?;
    let lost = |_| "The console connection was lost.".to_string();
    socket
        .send(Message::text(format!("{}:{}\n", ticket.user, ticket.ticket)))
        .await
        .map_err(lost)?;

    let mut signed_in = false;
    let mut early = Vec::new();
    let mut size = None;
    let mut keep_alive = tokio::time::interval(KEEP_ALIVE);
    loop {
        tokio::select! {
            message = socket.next() => {
                let bytes = match message {
                    Some(Ok(Message::Binary(bytes))) => bytes.to_vec(),
                    Some(Ok(Message::Text(text))) => text.as_bytes().to_vec(),
                    Some(Ok(Message::Close(_))) | None => return Ok(()),
                    Some(Ok(_)) => continue,
                    Some(Err(_)) => return Err("The console connection was lost.".to_string()),
                };
                if bytes.is_empty() {
                    continue;
                }
                if signed_in {
                    if output.write(bytes).is_err() {
                        return Ok(());
                    }
                    continue;
                }
                let Some(rest) = bytes.strip_prefix(b"OK") else {
                    return Err("The console ticket was refused.".to_string());
                };
                signed_in = true;
                let _ = output.write(rest.to_vec());
                if let Some((rows, cols)) = size {
                    socket.send(size_message(rows, cols)).await.map_err(lost)?;
                }
                if !early.is_empty() {
                    socket.send(data_message(&early)).await.map_err(lost)?;
                    early.clear();
                }
            }
            next = input.recv() => match next {
                None => {
                    let _ = timeout(CONNECT_TIMEOUT, socket.close(None)).await;
                    return Ok(());
                }
                Some(ConsoleInput::Data(data)) if signed_in => {
                    socket.send(data_message(&data)).await.map_err(lost)?;
                }
                Some(ConsoleInput::Data(data)) => early.extend(data),
                Some(ConsoleInput::Size { rows, cols }) => {
                    size = Some((rows, cols));
                    if signed_in {
                        socket.send(size_message(rows, cols)).await.map_err(lost)?;
                    }
                }
            },
            _ = keep_alive.tick() => if signed_in {
                socket.send(Message::text("2")).await.map_err(lost)?;
            },
        }
    }
}

// The Proxmox VE terminal protocol: 0 is input with its byte length, 1 is the size, 2 is a ping.
fn data_message(data: &[u8]) -> Message {
    let mut frame = format!("0:{}:", data.len()).into_bytes();
    frame.extend_from_slice(data);
    match String::from_utf8(frame) {
        Ok(text) => Message::text(text),
        Err(raw) => Message::binary(raw.into_bytes()),
    }
}

fn size_message(rows: u16, cols: u16) -> Message {
    Message::text(format!("1:{cols}:{rows}:"))
}

// Connect to the origin that issued the ticket, under the TLS and proxy rules of its API.
async fn open_socket(
    cluster: &StoredCluster,
    proxy: &str,
    ticket: &ConsoleTicket,
) -> Result<ConsoleSocket, String> {
    let unusable = || "The cluster URL could not be used for a console.".to_string();
    let mut url = Url::parse(&format!("{}/api2/json{}/vncwebsocket", ticket.base, ticket.path))
        .map_err(|_| unusable())?;
    url.set_scheme("wss").map_err(|_| unusable())?;
    url.query_pairs_mut()
        .append_pair("port", &ticket.port)
        .append_pair("vncticket", &ticket.ticket);
    let host = url.host_str().ok_or_else(unusable)?.to_string();
    let port = url.port_or_known_default().unwrap_or(443);

    let slow = |_| "The console connection timed out.".to_string();
    let stream = timeout(CONNECT_TIMEOUT, open_stream(proxy, &host, port))
        .await
        .map_err(slow)??;
    let _ = stream.set_nodelay(true);
    let connector = tls_connector(cluster)?;
    let name = host.trim_start_matches('[').trim_end_matches(']');
    let stream = timeout(CONNECT_TIMEOUT, connector.connect(name, stream))
        .await
        .map_err(slow)?
        .map_err(|_| "The console connection failed. Check the cluster certificate.".to_string())?;

    let mut request = url.as_str().into_client_request().map_err(|_| unusable())?;
    let cookie = HeaderValue::from_str(&ticket.cookie).map_err(|_| unusable())?;
    request.headers_mut().insert("Cookie", cookie);
    request
        .headers_mut()
        .insert("Sec-WebSocket-Protocol", HeaderValue::from_static("binary"));
    timeout(CONNECT_TIMEOUT, tokio_tungstenite::client_async(request, stream))
        .await
        .map_err(slow)?
        .map(|(socket, _)| socket)
        .map_err(|_| "The cluster refused the console connection.".to_string())
}

fn tls_connector(cluster: &StoredCluster) -> Result<tokio_native_tls::TlsConnector, String> {
    let mut builder = native_tls::TlsConnector::builder();
    let pem = cluster.trusted_cert_pem.trim();
    if cluster.allow_insecure_tls {
        builder
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true);
    } else if !pem.is_empty() {
        let cert = native_tls::Certificate::from_pem(pem.as_bytes())
            .map_err(|_| "The stored cluster certificate could not be read.".to_string())?;
        builder
            .disable_built_in_roots(true)
            .add_root_certificate(cert);
    }
    builder
        .build()
        .map(tokio_native_tls::TlsConnector::from)
        .map_err(|_| "The console connection could not be prepared.".to_string())
}

async fn open_stream(proxy: &str, host: &str, port: u16) -> Result<TcpStream, String> {
    let proxy = proxy.trim();
    if proxy.is_empty() {
        let address = format!("{host}:{port}");
        return TcpStream::connect(address)
            .await
            .map_err(|_| "The console connection failed.".to_string());
    }
    let failed = || "The HTTP proxy did not open the console connection.".to_string();
    let url = Url::parse(proxy).map_err(|_| failed())?;
    if url.scheme() != "http" {
        return Err("A console needs an http:// proxy URL.".to_string());
    }
    let proxy_host = url.host_str().ok_or_else(failed)?;
    let address = format!("{proxy_host}:{}", url.port_or_known_default().unwrap_or(80));
    let mut stream = TcpStream::connect(address).await.map_err(|_| failed())?;
    let mut request = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
    if !url.username().is_empty() {
        let mut login = percent_decoded(url.username());
        login.push(b':');
        login.extend(percent_decoded(url.password().unwrap_or("")));
        let login = base64::engine::general_purpose::STANDARD.encode(login);
        request.push_str(&format!("Proxy-Authorization: Basic {login}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await.map_err(|_| failed())?;
    // Read byte by byte, so nothing after the proxy answer is taken from the TLS stream.
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n\r\n") {
        if answer.len() > 8192 {
            return Err(failed());
        }
        answer.push(stream.read_u8().await.map_err(|_| failed())?);
    }
    let accepted = String::from_utf8_lossy(&answer)
        .split_whitespace()
        .nth(1)
        .is_some_and(|code| code.starts_with('2'));
    if accepted { Ok(stream) } else { Err(failed()) }
}

fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%')
            .then(|| text.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        decoded.push(escaped.unwrap_or(bytes[index]));
        index += if escaped.is_some() { 3 } else { 1 };
    }
    decoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_frames_follow_the_proxmox_terminal_protocol() {
        assert_eq!(data_message("ä\r".as_bytes()), Message::text("0:3:ä\r"));
        assert_eq!(data_message(&[0xff]), Message::binary(b"0:1:\xff".to_vec()));
        assert_eq!(size_message(24, 80), Message::text("1:80:24:"));
    }

    #[test]
    fn a_proxy_password_is_decoded() {
        assert_eq!(percent_decoded("a%40b%"), b"a@b%");
    }

    #[test]
    fn a_console_reaches_the_cluster_through_the_http_proxy() {
        use std::io::{Read, Write};
        for (answer, accepted) in [("200 OK", true), ("407 Denied", false)] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let proxy = format!("http://me:a%40b@{}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                write!(stream, "HTTP/1.1 {answer}\r\n\r\nTLS").unwrap();
                String::from_utf8(request).unwrap()
            });
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let stream = open_stream(&proxy, "pve.example", 8006).await;
                assert_eq!(stream.is_ok(), accepted);
                if let Ok(mut stream) = stream {
                    let mut rest = [0; 3];
                    stream.read_exact(&mut rest).await.unwrap();
                    assert_eq!(&rest, b"TLS");
                }
            });
            let request = server.join().unwrap();
            assert!(request.starts_with("CONNECT pve.example:8006 HTTP/1.1\r\n"));
            assert!(request.contains("Proxy-Authorization: Basic bWU6YUBi\r\n"));
        }
    }
}
