// SPDX-License-Identifier: LGPL-3.0-or-later

//! The scalability workloads that `bench/compare.py` runs against two versions of the
//! library, for `bench_host stream`. Each prints one JSON object. A run counts only if
//! everything was delivered; it always ends within its deadline.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpSocket, TcpStream, lookup_host};
use tokio::task::JoinSet;

/// How long a workload may take beyond its planned time.
const GRACE: Duration = Duration::from_secs(20);
/// A ping answered later than this counts as timed out.
const PING_TIMEOUT: Duration = Duration::from_secs(1);
/// The receive buffer of a client that does not read.
const STALLED_BUFFER: u32 = 4096;

type Result<T> = std::result::Result<T, String>;

/// Runs a workload within `planned` plus [`GRACE`]; returns its JSON and whether it counts.
/// Its clients are gone when this returns.
pub async fn report(
    workload: Value,
    planned: Duration,
    run: impl Future<Output = Result<Value>>,
) -> (Value, bool) {
    let outcome = tokio::time::timeout(planned + GRACE, run)
        .await
        .unwrap_or_else(|_| Err("not finished in time".into()));
    match outcome {
        Ok(measured) => (
            json!({"workload": workload, "valid": true, "measured": measured}),
            true,
        ),
        Err(problem) => (
            json!({"workload": workload, "valid": false, "problem": problem}),
            false,
        ),
    }
}

/// The values received by one subscriber.
struct Received {
    latencies: Vec<f64>,
    bytes: usize,
    last: Instant,
}

/// `subscribers` clients get `paced` values at the host's rate, for the latency, then
/// `burst` values at once, for the throughput.
pub async fn fanout(addr: &str, subscribers: usize, paced: u32, burst: u32) -> Result<Value> {
    let mut clients = Vec::new();
    for _ in 0..subscribers {
        let mut client = Client::connect(addr).await?;
        client.send("activate").await?;
        client.until("active").await?;
        clients.push(client);
    }
    let mut control = Client::connect(addr).await?;

    let (back, received, _) = stream(clients, &mut control, i64::from(paced), paced).await?;
    let mut latencies: Vec<f64> = Vec::new();
    let mut bytes = 0;
    for r in &received {
        latencies.extend(&r.latencies);
        bytes += r.bytes;
    }
    let (_, received, start) = stream(back, &mut control, -i64::from(burst), burst).await?;
    let end = received.iter().map(|r| r.last).max().unwrap_or(start);
    bytes += received.iter().map(|r| r.bytes).sum::<usize>();
    let burst_total = received.iter().map(|r| r.latencies.len()).sum::<usize>();
    #[allow(clippy::cast_precision_loss)]
    let throughput = burst_total as f64 / (end - start).as_secs_f64();
    Ok(json!({
        "delivered": latencies.len() + burst_total,
        "payload_bytes": bytes,
        "timeouts": 0,
        "latency_ms": percentiles(&mut latencies),
        "throughput_per_s": throughput,
    }))
}

/// Asks the host for `count` values and receives them on all clients, in order and
/// complete. Returns the clients, what each received, and when the host was asked.
async fn stream(
    clients: Vec<Client>,
    control: &mut Client,
    request: i64,
    count: u32,
) -> Result<(Vec<Client>, Vec<Received>, Instant)> {
    // ends all clients if one fails
    let mut tasks = JoinSet::new();
    for mut client in clients {
        tasks.spawn(async move {
            let received = client.values(count).await?;
            Ok::<_, String>((client, received))
        });
    }
    let start = Instant::now();
    control.send(&format!("change m:w {request}")).await?;
    control.until("changed m:w ").await?;
    let (mut clients, mut all) = (Vec::new(), Vec::new());
    while let Some(done) = tasks.join_next().await {
        let (client, received) = done.map_err(|e| e.to_string())??;
        clients.push(client);
        all.push(received);
    }
    Ok((clients, all, start))
}

/// For `duration`, one client sends a ping every millisecond, or once the last one is
/// answered. Meanwhile `stalled` clients activate, one after the other, and do not read.
/// Then they read, and must get everything.
pub async fn stalled(addr: &str, stalled: usize, duration: Duration) -> Result<Value> {
    let mut ping = Client::connect(addr).await?;
    let start = tokio::time::Instant::now();
    let end = start + duration;
    let joining = async {
        let mut clients = Vec::new();
        for i in 0..stalled {
            #[allow(clippy::cast_possible_truncation)]
            let at = start + duration.mul_f64(0.8) * i as u32 / stalled as u32;
            tokio::time::sleep_until(at).await;
            let mut client = Client::connect_with(addr, Some(STALLED_BUFFER)).await?;
            client.send("activate").await?;
            clients.push(client);
        }
        Ok::<_, String>(clients)
    };
    let pinging = async {
        let (mut latencies, mut timeouts) = (Vec::new(), 0);
        while tokio::time::Instant::now() < end {
            let sent = Instant::now();
            let n = latencies.len();
            ping.send(&format!("ping {n}")).await?;
            ping.until(&format!("pong {n} ")).await?;
            let latency = sent.elapsed();
            timeouts += usize::from(latency > PING_TIMEOUT);
            latencies.push(latency.as_secs_f64() * 1e3);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        Ok((latencies, timeouts))
    };
    let (clients, (mut latencies, timeouts)) = tokio::try_join!(joining, pinging)?;

    let (mut bytes, mut lines) = (0, None);
    for mut client in clients {
        let (n, size) = client.until("active").await?;
        // the snapshots are of the same parameters, so none is cut
        if *lines.get_or_insert(n) != n {
            return Err(format!("snapshots of {n} and {lines:?} lines"));
        }
        bytes += size;
    }
    Ok(json!({
        "delivered": lines.unwrap_or(0) * stalled,
        "payload_bytes": bytes,
        "timeouts": timeouts,
        "latency_ms": percentiles(&mut latencies),
        "throughput_per_s": null,
    }))
}

/// A connection that fails when the node closes it.
struct Client {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    line: String,
}

impl Client {
    async fn connect(addr: &str) -> Result<Self> {
        Self::connect_with(addr, None).await
    }

    async fn connect_with(addr: &str, receive_buffer: Option<u32>) -> Result<Self> {
        let connecting = async {
            let addr = lookup_host(addr)
                .await?
                .next()
                .ok_or(std::io::ErrorKind::NotFound)?;
            let socket = if addr.is_ipv4() {
                TcpSocket::new_v4()?
            } else {
                TcpSocket::new_v6()?
            };
            if let Some(size) = receive_buffer {
                socket.set_recv_buffer_size(size)?;
            }
            let stream: TcpStream = socket.connect(addr).await?;
            stream.set_nodelay(true)?;
            Ok::<_, std::io::Error>(stream)
        };
        let stream = connecting.await.map_err(|e| format!("connect: {e}"))?;
        let (reader, writer) = stream.into_split();
        Ok(Self {
            reader: BufReader::new(reader),
            writer,
            line: String::new(),
        })
    }

    async fn send(&mut self, request: &str) -> Result<()> {
        self.writer
            .write_all(format!("{request}\n").as_bytes())
            .await
            .map_err(|e| format!("{request}: {e}"))
    }

    async fn read(&mut self) -> Result<&str> {
        next_line(&mut self.reader, &mut self.line).await
    }

    /// Reads until a line starting with `reply`; returns how many lines and bytes came. An
    /// error reply to a request is a failure.
    async fn until(&mut self, reply: &str) -> Result<(usize, usize)> {
        let (mut lines, mut bytes) = (0, 0);
        loop {
            let line = self.read().await?;
            lines += 1;
            bytes += line.len();
            if line.starts_with(reply) {
                return Ok((lines, bytes));
            }
            if line.starts_with("error_") && !line.starts_with("error_update") {
                return Err(line.trim_end().to_owned());
            }
        }
    }

    /// Receives the values 1 to `count` of `m:value`.
    async fn values(&mut self, count: u32) -> Result<Received> {
        let mut received = Received {
            latencies: Vec::new(),
            bytes: 0,
            last: Instant::now(),
        };
        for expected in 1..=count {
            let line = loop {
                let line = self.read().await?;
                if line.starts_with("update m:value ") {
                    break line;
                }
            };
            let now = unix_time();
            received.bytes += line.len();
            let (value, pushed) =
                value_and_time(line).ok_or_else(|| format!("unexpected {line:?}"))?;
            #[allow(clippy::float_cmp)]
            if value != f64::from(expected) {
                return Err(format!("value {value} instead of {expected}"));
            }
            received.latencies.push((now - pushed) * 1e3);
        }
        received.last = Instant::now();
        Ok(received)
    }
}

async fn next_line<'a>(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &'a mut String,
) -> Result<&'a str> {
    line.clear();
    match reader.read_line(line).await {
        Ok(0) => Err("the node closed the connection".into()),
        Ok(_) => Ok(line),
        Err(e) => Err(format!("read: {e}")),
    }
}

/// The value and timestamp of an update line with a number.
fn value_and_time(line: &str) -> Option<(f64, f64)> {
    let report: Value = serde_json::from_str(line.splitn(3, ' ').nth(2)?).ok()?;
    Some((report[0].as_f64()?, report[1]["t"].as_f64()?))
}

fn unix_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Count, percentiles (nearest rank) and maximum.
fn percentiles(samples: &mut [f64]) -> Value {
    samples.sort_by(f64::total_cmp);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let at = |q: f64| {
        let rank = (samples.len() as f64 * q).ceil() as usize;
        samples.get(rank.max(1) - 1)
    };
    json!({
        "samples": samples.len(),
        "p50": at(0.5),
        "p95": at(0.95),
        "p99": at(0.99),
        "max": samples.last(),
    })
}

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;

    use super::*;

    /// How the node below misbehaves.
    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        None,
        /// Leaves out the value 5.
        Gap,
        /// Closes a subscriber's connection after the value 5.
        Close,
        /// Never sends `active`.
        Silent,
    }

    /// A node with `m:value` and `m:w` like `bench_host stream`, as far as needed.
    async fn node(fault: Fault) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let (pushes, _) = tokio::sync::broadcast::channel(16);
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                tokio::spawn(serve(stream, pushes.clone(), fault));
            }
        });
        addr
    }

    async fn serve(
        stream: TcpStream,
        pushes: tokio::sync::broadcast::Sender<i64>,
        fault: Fault,
    ) -> Option<()> {
        let mut pushed = pushes.subscribe();
        let (reader, mut writer) = stream.into_split();
        let mut lines = BufReader::new(reader).lines();
        let mut active = false;
        loop {
            let answer = tokio::select! {
                line = lines.next_line() => {
                    let line = line.ok()??;
                    let (action, rest) = line.split_once(' ').unwrap_or((&line, ""));
                    match action {
                        "ping" => format!("pong {rest} [null, {{}}]\n"),
                        "activate" if fault == Fault::Silent => String::new(),
                        "activate" => {
                            active = true;
                            let big = "x".repeat(1 << 20);
                            format!("update m:image [\"{big}\", {{}}]\nupdate m:value [1.5, {{}}]\nactive\n")
                        }
                        "change" => {
                            let count = rest.split_once(' ')?.1.parse().ok()?;
                            pushes.send(count).ok()?;
                            format!("changed m:w [{count}, {{}}]\n")
                        }
                        _ => return None,
                    }
                }
                count = pushed.recv() => {
                    if !active {
                        continue;
                    }
                    let mut text = String::new();
                    for i in 1..=count.ok()?.abs() {
                        if i == 6 && fault == Fault::Close {
                            writer.write_all(text.as_bytes()).await.ok()?;
                            return None;
                        }
                        if i != 5 || fault != Fault::Gap {
                            let t = unix_time();
                            text += &format!("update m:value [{i}.0, {{\"t\": {t}}}]\n");
                        }
                    }
                    text
                }
            };
            writer.write_all(answer.as_bytes()).await.ok()?;
        }
    }

    #[tokio::test]
    async fn fanout_counts_everything() {
        let addr = node(Fault::None).await;
        let measured = fanout(&addr, 3, 20, 100).await.unwrap();
        assert_eq!(measured["delivered"], 3 * 120);
        assert_eq!(measured["latency_ms"]["samples"], 3 * 20);
        assert!(measured["throughput_per_s"].as_f64().unwrap() > 0.0);
        assert!(measured["payload_bytes"].as_u64().unwrap() > 3 * 120 * 20);
    }

    #[tokio::test]
    async fn incomplete_delivery_is_a_failure() {
        for (fault, problem) in [
            (Fault::Gap, "value 6 instead of 5"),
            (Fault::Close, "the node closed the connection"),
        ] {
            let addr = node(fault).await;
            let (report, valid) =
                report(json!("fanout"), Duration::ZERO, fanout(&addr, 2, 20, 20)).await;
            assert!(!valid);
            assert_eq!(report["problem"], problem);
            assert_eq!(report["valid"], false);
        }
    }

    #[tokio::test]
    async fn stalled_clients_get_their_snapshot() {
        let addr = node(Fault::None).await;
        let measured = stalled(&addr, 3, Duration::from_millis(200)).await.unwrap();
        assert_eq!(measured["delivered"], 3 * 3);
        assert!(measured["payload_bytes"].as_u64().unwrap() > 3 << 20);
        assert_eq!(measured["timeouts"], 0);
        assert!(measured["latency_ms"]["samples"].as_u64().unwrap() > 5);
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_node_ends_at_the_deadline() {
        let addr = node(Fault::Silent).await;
        let run = fanout(&addr, 1, 1, 1);
        let (report, valid) = report(json!("fanout"), Duration::from_secs(1), run).await;
        assert!(!valid);
        assert_eq!(report["problem"], "not finished in time");
    }

    #[test]
    fn nearest_rank() {
        let mut samples: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        let p = percentiles(&mut samples);
        assert_eq!(
            p,
            json!({"samples": 100, "p50": 50.0, "p95": 95.0, "p99": 99.0, "max": 100.0})
        );
        assert_eq!(percentiles(&mut [])["p99"], Value::Null);
        assert_eq!(percentiles(&mut [2.0])["p50"], 2.0);
    }
}
