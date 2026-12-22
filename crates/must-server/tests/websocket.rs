// SPDX-License-Identifier: LGPL-3.0-or-later

//! SECoP over WebSockets (transport, RFC 107), over loopback TCP with a minimal client.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{Client, Sim, node};
use must_server::{ConnectionId, Module, NodeEvent, Parameter, RunningNode};
use must_types::{DataInfo, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::runtime::Handle;

fn start() -> RunningNode {
    start_with(true)
}

fn start_with(websockets: bool) -> RunningNode {
    node(Arc::new(Sim::default()))
        .max_line_length(1024)
        .websockets(websockets)
        .build()
        .unwrap()
        .spawn(&Handle::current())
        .unwrap()
}

const UPGRADE: &str = "GET /secop HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n\
    Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
    Sec-WebSocket-Version: 13\r\n\r\n";

/// A WebSocket client: masked frames out, server frames in.
struct WsClient {
    stream: TcpStream,
}

impl WsClient {
    async fn connect(node: &RunningNode) -> Self {
        Self::connect_sending(node, b"").await
    }

    /// Connects, sending `after` right behind the upgrade request.
    async fn connect_sending(node: &RunningNode, after: &[u8]) -> Self {
        let mut stream = TcpStream::connect(node.local_addr()).await.unwrap();
        let mut request = UPGRADE.as_bytes().to_vec();
        request.extend_from_slice(after);
        stream.write_all(&request).await.unwrap();
        let mut response = Vec::new();
        while !response.ends_with(b"\r\n\r\n") {
            response.push(stream.read_u8().await.unwrap());
        }
        let response = String::from_utf8(response).unwrap();
        assert!(response.starts_with("HTTP/1.1 101 "), "{response}");
        // header names are case-insensitive
        let accept = "sec-websocket-accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";
        assert!(
            response
                .to_ascii_lowercase()
                .contains(&accept.to_ascii_lowercase())
        );
        Self { stream }
    }

    async fn send_frame(&mut self, first: u8, payload: &[u8]) {
        let mask = [1, 2, 3, 4];
        let mut frame = vec![first];
        match payload.len() {
            n @ 0..=125 => frame.push(0x80 | u8::try_from(n).unwrap()),
            n => {
                frame.push(0xFE);
                frame.extend_from_slice(&u16::try_from(n).unwrap().to_be_bytes());
            }
        }
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.stream.write_all(&frame).await.unwrap();
    }

    async fn send(&mut self, message: &str) {
        self.send_frame(0x81, message.as_bytes()).await;
    }

    /// The next frame: opcode and payload; panics after 5 s.
    async fn frame(&mut self) -> (u8, Vec<u8>) {
        tokio::time::timeout(Duration::from_secs(5), async {
            let first = self.stream.read_u8().await.unwrap();
            let len = match self.stream.read_u8().await.unwrap() {
                126 => usize::from(self.stream.read_u16().await.unwrap()),
                127 => usize::try_from(self.stream.read_u64().await.unwrap()).unwrap(),
                n => usize::from(n),
            };
            let mut payload = vec![0; len];
            self.stream.read_exact(&mut payload).await.unwrap();
            assert_eq!(first & 0x80, 0x80, "unfragmented");
            (first & 0x0F, payload)
        })
        .await
        .expect("no frame within 5 s")
    }

    /// The next SECoP message, from a TEXT frame.
    async fn message(&mut self) -> String {
        let (opcode, payload) = self.frame().await;
        assert_eq!(opcode, 1, "TEXT frame");
        String::from_utf8(payload).unwrap()
    }

    async fn request(&mut self, message: &str) -> String {
        self.send(message).await;
        self.message().await
    }

    /// The next frame, which must be a close frame: its status code.
    async fn close_code(&mut self) -> u16 {
        let (opcode, payload) = self.frame().await;
        assert_eq!(opcode, 8, "CLOSE frame");
        u16::from_be_bytes([payload[0], payload[1]])
    }
}

/// A masked client frame, as [`WsClient::send_frame`] sends it.
fn masked(first: u8, payload: &[u8]) -> Vec<u8> {
    let mask = [1, 2, 3, 4];
    let mut frame = vec![first, 0x80 | u8::try_from(payload.len()).unwrap()];
    frame.extend_from_slice(&mask);
    frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    frame
}

#[tokio::test]
async fn messages_in_frames() {
    let n = start();
    let mut c = WsClient::connect(&n).await;
    // one message per frame, with or without the line ending; replies have none
    assert!(c.request("*IDN?").await.starts_with("ISSE,SECoP,"));
    let reply = c.request("read t1:value\n").await;
    assert!(reply.starts_with("reply t1:value [295.0,"), "{reply}");
    // a message split over two frames, and a BINARY message
    c.send_frame(0x01, b"ping ").await;
    c.send_frame(0x80, b"42").await;
    assert!(c.message().await.starts_with("pong 42 [null,"));
    c.send_frame(0x82, b"ping 43").await;
    assert!(c.message().await.starts_with("pong 43 [null,"));
    // updates are frames too
    c.send("activate t2").await;
    loop {
        let message = c.message().await;
        if message == "active t2" {
            break;
        }
        assert!(message.starts_with("update t2:"), "{message}");
    }
    // the same errors as over TCP
    let error = c.request("meas:volt?").await;
    assert!(error.starts_with("error_meas:volt? "), "{error}");
}

/// The line-length limit applies to messages; a longer one closes the WebSocket.
#[tokio::test]
async fn too_long_message_closes_with_1009() {
    let n = start();
    let mut c = WsClient::connect(&n).await;
    // within the limit, a trailing line ending included
    let change = format!("change t1:target {}", "1".repeat(1000));
    let reply = c.request(&format!("{change:<1024}\n")).await;
    assert!(reply.starts_with("error_change t1:target "), "{reply}");
    c.send(&format!("change t1:target {}", "1".repeat(2000)))
        .await;
    assert_eq!(c.close_code().await, 1009);
}

/// A client may send its first frame right behind the request.
#[tokio::test]
async fn frame_right_after_the_request() {
    let n = start();
    let mut c = WsClient::connect_sending(&n, &masked(0x81, b"*IDN?")).await;
    assert!(c.message().await.starts_with("ISSE,SECoP,"));
}

#[tokio::test]
async fn node_stop_closes_with_1001() {
    let n = start();
    let mut c = WsClient::connect(&n).await;
    assert!(c.request("*IDN?").await.starts_with("ISSE,SECoP,"));
    n.stop().await;
    assert_eq!(c.close_code().await, 1001);
}

/// Turned off, `GET /` is an unknown action, as without WebSocket support.
#[tokio::test]
async fn turned_off() {
    let n = start_with(false);
    let mut c = Client::connect(n.local_addr()).await;
    c.send_raw(UPGRADE.as_bytes()).await;
    let error = c.line().await;
    assert!(error.starts_with("error_GET "), "{error}");
}

#[tokio::test]
async fn ping_and_close() {
    let n = start();
    let mut c = WsClient::connect(&n).await;
    c.send_frame(0x89, b"hi").await;
    assert_eq!(c.frame().await, (0xA, b"hi".to_vec()));
    c.send_frame(0x88, &1000u16.to_be_bytes()).await;
    assert_eq!(c.close_code().await, 1000);
    let mut rest = Vec::new();
    let closed = tokio::time::timeout(Duration::from_secs(5), c.stream.read_to_end(&mut rest));
    assert!(closed.await.is_ok(), "the node closes the connection");
}

#[tokio::test]
async fn unmasked_frame_closes_with_protocol_error() {
    let n = start();
    let mut c = WsClient::connect(&n).await;
    c.stream.write_all(&[0x81, 2, b'h', b'i']).await.unwrap();
    assert_eq!(c.close_code().await, 1002);
}

#[tokio::test]
async fn plain_http_get_is_refused() {
    let n = start();
    let mut stream = TcpStream::connect(n.local_addr()).await.unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 400 "), "{response}");
}

/// A raw TCP client is not affected, also when its first bytes arrive one at a time.
#[tokio::test]
async fn raw_tcp_still_works() {
    let n = start();
    let mut c = Client::connect(n.local_addr()).await;
    for b in b"*IDN?\n" {
        c.send_raw(std::slice::from_ref(b)).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(c.line().await.starts_with("ISSE,SECoP,"));
}

/// A module `big` with three cached strings, together more than the sockets take of a
/// client that does not read.
fn big() -> Module {
    let mut module = Module::new("big", "large values").interface_classes([]);
    for name in ["a", "b", "c"] {
        let info = DataInfo::string().build().unwrap();
        let parameter = Parameter::new(name, info, "text")
            .cached()
            .initial_value(Value::String("x".repeat(BIG_LEN)));
        module = module.parameter(parameter).unwrap();
    }
    module
}

const BIG_LEN: usize = 6 << 20;

type Events = tokio::sync::broadcast::Receiver<NodeEvent>;

async fn event(events: &mut Events) -> NodeEvent {
    tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("no event")
        .unwrap()
}

/// Waits until a client activated; returns which.
async fn activated(events: &mut Events) -> ConnectionId {
    loop {
        if let NodeEvent::ClientActivated { id, .. } = event(events).await {
            return id;
        }
    }
}

/// The lines announced as sent until a client disconnects.
async fn announced_until_the_end(events: &mut Events) -> Vec<String> {
    let mut lines = Vec::new();
    loop {
        match event(events).await {
            NodeEvent::MessageSent { line, .. } => lines.push(line.to_string()),
            NodeEvent::ClientDisconnected { .. } => return lines,
            _ => {}
        }
    }
}

/// Checks for equality, without printing the large lines.
fn assert_same(announced: &[String], received: &[String]) {
    let starts = |lines: &[String]| -> Vec<String> {
        lines.iter().map(|line| format!("{line:.20}")).collect()
    };
    assert_eq!(starts(announced), starts(received));
    assert!(announced == received, "the lines differ further on");
}

#[tokio::test]
async fn activation_larger_than_the_limit() {
    let n = node(Arc::new(Sim::default()))
        .module(big())
        .unwrap()
        .max_outgoing_bytes(50_000);
    let n = n.build().unwrap().spawn(&Handle::current()).unwrap();
    let mut other = Client::connect(n.local_addr()).await;
    let mut c = WsClient::connect(&n).await;
    let mut events = n.subscribe();
    c.send("activate big").await;
    c.send("ping end").await;
    let id = activated(&mut events).await;

    // while it does not read: others go on, and an update comes after its snapshot
    n.update("big", "c", Value::String("new".into())).unwrap();
    assert!(other.request("ping other").await.starts_with("pong other "));

    let mut received = Vec::new();
    while received
        .last()
        .is_none_or(|m: &String| !m.starts_with("pong"))
    {
        received.push(c.message().await);
    }
    assert_eq!(received.len(), 6);
    for (line, name) in received.iter().zip(["a", "b", "c"]) {
        assert!(line.starts_with(&format!("update big:{name} [\"xxx")) && line.len() > BIG_LEN);
    }
    assert_eq!(received[3], "active big");
    assert!(received[4].starts_with("update big:c [\"new\","));

    // how much the sockets take at once varies, so the order is only certain per client
    let (mut announced, mut to_other) = (Vec::new(), Vec::new());
    while announced.len() < received.len() || to_other.is_empty() {
        if let NodeEvent::MessageSent { id: to, line } = event(&mut events).await {
            let lines = if to == id {
                &mut announced
            } else {
                &mut to_other
            };
            lines.push(line.to_string());
        }
    }
    assert_same(&announced, &received);
    assert!(to_other.len() == 1 && to_other[0].starts_with("pong other "));
}

impl WsClient {
    /// Activates `big`, and returns while one of its lines is being sent.
    async fn stall(&mut self) {
        self.send("activate big").await;
        let mut first = [0];
        let arriving = self.stream.peek(&mut first);
        let arriving = tokio::time::timeout(Duration::from_secs(5), arriving).await;
        assert_eq!(arriving.expect("nothing arrives").unwrap(), 1);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    /// The messages up to the close frame.
    async fn rest(&mut self) -> Vec<String> {
        let mut received = Vec::new();
        loop {
            match self.frame().await {
                (1, line) => received.push(String::from_utf8(line).unwrap()),
                (opcode, _) => {
                    assert_eq!(opcode, 8);
                    return received;
                }
            }
        }
    }
}

/// A line that arrives complete although the node stops while sending it is announced.
#[tokio::test(flavor = "multi_thread")]
async fn line_sent_before_the_nodes_close_frame() {
    let n = node(Arc::new(Sim::default())).module(big()).unwrap();
    let n = n.build().unwrap().spawn(&Handle::current()).unwrap();
    let mut c = WsClient::connect(&n).await;
    let mut events = n.subscribe();
    c.stall().await;
    let stopping = tokio::spawn(async move { n.stop().await });
    let received = c.rest().await;
    stopping.await.unwrap();
    assert_ne!(received.len(), 0);
    assert_same(&announced_until_the_end(&mut events).await, &received);
}

/// The same if the client closes. Several times, as the reading or the writing half of the
/// connection may be the one to send the rest of the line.
#[tokio::test(flavor = "multi_thread")]
async fn line_sent_before_the_answer_to_a_close_frame() {
    let n = node(Arc::new(Sim::default())).module(big()).unwrap();
    let n = n.build().unwrap().spawn(&Handle::current()).unwrap();
    for _ in 0..8 {
        let mut c = WsClient::connect(&n).await;
        let mut events = n.subscribe();
        c.stall().await;
        c.send_frame(0x88, &1000u16.to_be_bytes()).await;
        let received = c.rest().await;
        assert_ne!(received.len(), 0);
        assert_same(&announced_until_the_end(&mut events).await, &received);
    }
}

/// A client that closes but does not read on is disconnected all the same.
#[tokio::test(flavor = "multi_thread")]
async fn client_closes_without_reading() {
    let n = node(Arc::new(Sim::default())).module(big()).unwrap();
    let n = n.build().unwrap().spawn(&Handle::current()).unwrap();
    let mut c = WsClient::connect(&n).await;
    let mut events = n.subscribe();
    c.stall().await;
    c.send_frame(0x88, &1000u16.to_be_bytes()).await;
    announced_until_the_end(&mut events).await;
}

/// A close is answered, also when the node is in the middle of sending many small lines.
#[tokio::test(flavor = "multi_thread")]
async fn close_during_a_snapshot_is_answered() {
    let mut module = Module::new("many", "small values").interface_classes([]);
    for i in 0..200 {
        let info = DataInfo::string().build().unwrap();
        let parameter = Parameter::new(&format!("p{i}"), info, "text")
            .cached()
            .initial_value(Value::String("x".into()));
        module = module.parameter(parameter).unwrap();
    }
    let n = node(Arc::new(Sim::default())).module(module).unwrap();
    let n = n.build().unwrap().spawn(&Handle::current()).unwrap();
    for _ in 0..200 {
        let mut c = WsClient::connect(&n).await;
        let mut events = n.subscribe();
        c.send("activate many").await;
        let mut received = vec![c.message().await];
        c.send_frame(0x88, &1000u16.to_be_bytes()).await;
        received.extend(c.rest().await);
        assert_same(&announced_until_the_end(&mut events).await, &received);
    }
}

/// A line is not announced if the client resets the connection before it was sent, even
/// right after a close frame. Not on Windows, which may take the whole line at once.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn line_cut_off_by_a_reset_after_a_close() {
    let n = node(Arc::new(Sim::default())).module(big()).unwrap();
    let n = n.build().unwrap().spawn(&Handle::current()).unwrap();
    for _ in 0..10 {
        let mut c = WsClient::connect(&n).await;
        let mut events = n.subscribe();
        c.stall().await;
        c.send_frame(0x88, &1000u16.to_be_bytes()).await;
        c.stream.set_zero_linger().unwrap();
        drop(c);
        assert_same(&announced_until_the_end(&mut events).await, &[]);
    }
}
