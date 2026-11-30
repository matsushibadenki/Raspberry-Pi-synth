use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

use raspberry_pi_synth::ump::RouteAddress;
use raspberry_pi_synth::{
    Parameters,
    effects::EffectStatus,
    preset::{OutputParameters, ProgramAddress},
};
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use serde::Serialize;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

const PORT: u16 = 8765;
const SNAPSHOT_PATH: &str = "/api/v1/snapshot";
const UPDATE_INTERVAL: Duration = Duration::from_secs(1);
const STALE_AFTER: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    Running,
    WaitingForPcm,
}

#[derive(Clone, Copy, Serialize)]
pub struct Status {
    pub engine_state: EngineState,
    pub midi_connected: bool,
    pub pcm_connected: bool,
    pub active_voices: usize,
    pub xruns: u64,
    pub sample_rate_hz: Option<u32>,
    pub period_frames: Option<usize>,
    pub pcm_format: Option<&'static str>,
}

#[derive(Clone, Copy, Default, Serialize)]
pub struct RouteStatus {
    pub group: u8,
    pub channel: u8,
    pub active_voices: usize,
    pub bank_number: Option<u16>,
    pub program_number: Option<u8>,
    pub effects: Option<EffectStatus>,
}

struct RouteStatuses(Vec<RouteStatus>);

impl Default for RouteStatuses {
    fn default() -> Self {
        Self(Vec::with_capacity(RouteAddress::COUNT))
    }
}

struct Snapshot {
    captured_at: Instant,
    sequence: u64,
    status: Status,
    parameters: Parameters,
    output: OutputParameters,
    active_program: Option<ProgramAddress>,
    routes: RouteStatuses,
}

#[derive(Serialize)]
struct SnapshotResponse<'a> {
    instance_id: &'a str,
    sequence: u64,
    age_ms: u128,
    status: Status,
    parameters: Parameters,
    output: OutputParameters,
    bank_number: Option<u16>,
    program_number: Option<u8>,
    preset_name: Option<&'a str>,
    routes: &'a [RouteStatus],
}

pub struct Publisher {
    slot: Producer<Snapshot>,
    recycled: Consumer<RouteStatuses>,
    available: Option<RouteStatuses>,
    last_attempt: Option<Instant>,
    sequence: u64,
}

impl Publisher {
    /// Called at an audio block boundary. Publishing uses fixed storage and
    /// never waits for the HTTP thread.
    pub fn publish(
        &mut self,
        now: Instant,
        capture: impl FnOnce(
            &mut Vec<RouteStatus>,
        ) -> (Status, Parameters, OutputParameters, Option<ProgramAddress>),
    ) {
        if self
            .last_attempt
            .is_some_and(|last| now.duration_since(last) < UPDATE_INTERVAL)
        {
            return;
        }
        self.last_attempt = Some(now);
        if self.slot.is_full() {
            return;
        }
        let Some(mut routes) = self.available.take().or_else(|| self.recycled.pop().ok()) else {
            return;
        };
        routes.0.clear();
        let (status, parameters, output, active_program) = capture(&mut routes.0);
        let sequence = self.sequence + 1;
        match self.slot.push(Snapshot {
            captured_at: now,
            sequence,
            status,
            parameters,
            output,
            active_program,
            routes,
        }) {
            Ok(()) => self.sequence = sequence,
            Err(PushError::Full(snapshot)) => self.available = Some(snapshot.routes),
        }
    }
}

pub fn start(preset_name: Option<String>) -> io::Result<Publisher> {
    let (address, publisher) = start_on(PORT, preset_name)?;
    eprintln!("Monitor: http://{address}{SNAPSHOT_PATH}");
    Ok(publisher)
}

fn start_on(port: u16, preset_name: Option<String>) -> io::Result<(SocketAddrV4, Publisher)> {
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let listener = std::net::TcpListener::bind(address)?;
    let std::net::SocketAddr::V4(address) = listener.local_addr()? else {
        unreachable!("monitor listener was bound to an IPv4 address");
    };
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    let instance_id = format!("{:032x}", u128::from_be_bytes(random));
    let server = Server::from_listener(listener, None).map_err(io::Error::other)?;
    let (slot, consumer) = RingBuffer::new(1);
    let (mut recycle, recycled) = RingBuffer::new(1);
    let _ = recycle.push(RouteStatuses::default());
    std::thread::Builder::new()
        .name("synth-monitor".into())
        .spawn(move || serve(server, consumer, recycle, instance_id, preset_name))?;
    Ok((
        address,
        Publisher {
            slot,
            recycled,
            available: Some(RouteStatuses::default()),
            last_attempt: None,
            sequence: 0,
        },
    ))
}

fn serve(
    server: Server,
    mut slot: Consumer<Snapshot>,
    mut recycle: Producer<RouteStatuses>,
    instance_id: String,
    preset_name: Option<String>,
) {
    let mut latest = None;
    while !slot.is_abandoned() {
        let request = match server.recv_timeout(Duration::from_millis(100)) {
            Ok(request) => request,
            Err(error) => {
                eprintln!("Monitor stopped: {error}");
                break;
            }
        };
        if let Ok(snapshot) = slot.pop() {
            if let Some(previous) = latest.replace(snapshot) {
                let _ = recycle.push(previous.routes);
            }
        }
        if let Some(request) = request {
            respond(
                request,
                latest.as_ref(),
                &instance_id,
                preset_name.as_deref(),
            );
        }
    }
}

fn respond(
    request: Request,
    latest: Option<&Snapshot>,
    instance_id: &str,
    preset_name: Option<&str>,
) {
    let mut hosts = request
        .headers()
        .iter()
        .filter(|header| header.field.equiv("Host"));
    let host_ok = hosts.next().is_some_and(|header| {
        let value = header.value.as_str();
        let name = if let Some((name, port)) = value.split_once(':') {
            if port.parse::<u16>().is_err() {
                return false;
            }
            name
        } else {
            value
        };
        name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost")
    }) && hosts.next().is_none();

    let (status, body) = if !host_ok {
        (400, r#"{"error":"invalid_host"}"#.into())
    } else if request.url() != SNAPSHOT_PATH {
        (404, r#"{"error":"not_found"}"#.into())
    } else if request.method() != &Method::Get {
        (405, r#"{"error":"method_not_allowed"}"#.into())
    } else if let Some(snapshot) = latest {
        let age = snapshot.captured_at.elapsed();
        if age >= STALE_AFTER {
            (503, r#"{"error":"stale_snapshot"}"#.into())
        } else {
            let program_name = snapshot.active_program.map(|address| {
                if address.bank == 0 {
                    address.program.to_string()
                } else {
                    format!("{}/{}", address.bank, address.program)
                }
            });
            let payload = SnapshotResponse {
                instance_id,
                sequence: snapshot.sequence,
                age_ms: age.as_millis(),
                status: snapshot.status,
                parameters: snapshot.parameters,
                output: snapshot.output,
                bank_number: snapshot.active_program.map(|address| address.bank),
                program_number: snapshot.active_program.map(|address| address.program),
                preset_name: program_name.as_deref().or(preset_name),
                routes: &snapshot.routes.0,
            };
            match serde_json::to_string(&payload) {
                Ok(json) => (200, json),
                Err(_) => (500, r#"{"error":"serialization_failed"}"#.into()),
            }
        }
    } else {
        (503, r#"{"error":"snapshot_not_ready"}"#.into())
    };
    let mut response = Response::from_string(body)
        .with_status_code(StatusCode(status))
        .with_header(Header::from_bytes("Content-Type", "application/json").unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
    if status == 405 {
        response.add_header(Header::from_bytes("Allow", "GET").unwrap());
    }
    if status == 503 {
        response.add_header(Header::from_bytes("Retry-After", "1").unwrap());
    }
    // A client disconnect affects only its response.
    let _ = request.respond(response);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn request(
        address: SocketAddrV4,
        method: &str,
        path: &str,
        host: &str,
    ) -> (u16, String, serde_json::Value) {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        let (headers, body) = raw.split_once("\r\n\r\n").unwrap();
        let status = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
        (
            status,
            headers.to_ascii_lowercase(),
            serde_json::from_str(body).unwrap(),
        )
    }

    #[test]
    fn serves_current_json_and_rejects_writes_and_stale_data() {
        let (address, mut publisher) = start_on(0, Some("test-patch".into())).unwrap();
        assert!(address.ip().is_loopback());
        let get = || request(address, "GET", SNAPSHOT_PATH, "127.0.0.1");
        let (code, headers, body) = get();
        assert_eq!(code, 503);
        assert!(headers.contains("retry-after: 1"));
        assert_eq!(body["error"], "snapshot_not_ready");
        let (code, headers, _) = request(address, "POST", SNAPSHOT_PATH, "localhost");
        assert_eq!(code, 405);
        assert!(headers.contains("allow: get"));
        assert_eq!(request(address, "GET", "/unknown", "localhost").0, 404);
        assert_eq!(
            request(address, "GET", SNAPSHOT_PATH, "example.test").0,
            400
        );

        let status = Status {
            engine_state: EngineState::WaitingForPcm,
            midi_connected: false,
            pcm_connected: false,
            active_voices: 0,
            xruns: 3,
            sample_rate_hz: None,
            period_frames: None,
            pcm_format: None,
        };
        let start = Instant::now();
        publisher.publish(start - Duration::from_secs(4), |_| {
            (
                status,
                Parameters::default(),
                OutputParameters::default(),
                None,
            )
        });
        let (code, _, body) = get();
        assert_eq!(code, 503);
        assert_eq!(body["error"], "stale_snapshot");

        let mut status = status;
        status.engine_state = EngineState::Running;
        status.pcm_connected = true;
        status.sample_rate_hz = Some(48_000);
        status.period_frames = Some(128);
        status.pcm_format = Some("S16_LE");
        let parameters = Parameters {
            gain_db: -12.0,
            ..Parameters::default()
        };
        publisher.publish(start, |_| {
            (status, parameters, OutputParameters::default(), None)
        });
        publisher.publish(start + Duration::from_millis(1), |_| {
            panic!("published faster than 1 Hz")
        });
        let (code, headers, body) = get();
        assert_eq!(code, 200);
        assert!(headers.contains("cache-control: no-store"));
        assert_eq!(body["sequence"], 2);
        assert_eq!(body["instance_id"].as_str().unwrap().len(), 32);
        assert!(body["age_ms"].as_u64().unwrap() < 3_000);
        assert_eq!(body["status"]["engine_state"], "running");
        assert_eq!(body["status"]["sample_rate_hz"], 48_000);
        assert_eq!(body["status"]["period_frames"], 128);
        assert_eq!(body["status"]["pcm_format"], "S16_LE");
        assert_eq!(body["status"]["xruns"], 3);
        assert_eq!(body["parameters"]["gain_db"], -12.0);
        assert_eq!(body["preset_name"], "test-patch");
    }
}
