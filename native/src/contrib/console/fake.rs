//! A small debug server for tests, answering what the emulators at hand do not all have: sound (Media.Audio),
//! execution traces with their coverage, and changing the game (Target.LoadGame).

use std::{
    net::SocketAddr,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use futures::{Stream, channel::mpsc};
use gpui_kit::{App, TestAppContext};
use tonic::{Request, Response, Status};

use super::{cdp, target};

#[allow(clippy::all, dead_code)]
mod pb {
    include!(concat!(env!("OUT_DIR"), "/servers/consoledbg.v1.rs"));
}

type Reply<T> = Result<Response<T>, Status>;
type Streamed<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send>>;

#[derive(Default)]
struct World {
    game: Option<String>,
    keeps_its_game: bool,
    loads: Vec<String>,
    paused: bool,
    breakpoints: Vec<pb::Breakpoint>,
    registers: std::collections::HashMap<String, pb::Value>,
    /// The trace running or stopped last, and how many were started.
    trace: Option<u64>,
    recording: bool,
    traces: u64,
    counts: std::collections::BTreeMap<u64, u64>,
    coverage_reads: usize,
    listeners: Vec<mpsc::UnboundedSender<Result<pb::AudioChunk, Status>>>,
    events: Vec<mpsc::UnboundedSender<Result<pb::Event, Status>>>,
}

impl World {
    fn tell(&mut self, kind: pb::event::Kind) {
        let event = pb::Event {
            kind: Some(kind),
            ..Default::default()
        };
        self.events
            .retain(|tx| tx.unbounded_send(Ok(event.clone())).is_ok());
    }

    fn put_in(&mut self, path: Option<&str>) {
        self.game = path.map(str::to_owned);
        self.tell(pb::event::Kind::DescriptionChanged(
            pb::DescriptionChanged { revision: 1 },
        ));
    }

    /// "C:/games/B.nds" is the game "Game B" with the serial "B".
    fn describe_game(&self) -> Option<pb::Game> {
        let path = self.game.clone()?;
        let serial = path.rsplit('/').next()?.trim_end_matches(".nds").to_owned();
        Some(pb::Game {
            title: format!("Game {serial}"),
            serial,
            path,
            ..Default::default()
        })
    }
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }
}

#[tonic::async_trait]
impl pb::target_server::Target for Fake {
    async fn hello(&self, _: Request<pb::HelloRequest>) -> Reply<pb::HelloReply> {
        Ok(Response::new(pb::HelloReply {
            protocol_version: "1.0".into(),
            emulator_name: "Fake".into(),
            ..Default::default()
        }))
    }

    async fn describe(&self, _: Request<pb::DescribeRequest>) -> Reply<pb::TargetDescription> {
        Ok(Response::new(pb::TargetDescription {
            system: Some(pb::System {
                id: "fake".into(),
                name: "Fake".into(),
                ..Default::default()
            }),
            game: self.world().describe_game(),
            cpus: vec![pb::Cpu {
                id: "cpu".into(),
                code_space: "cpu".into(),
                register_groups: vec![pb::RegisterGroup {
                    id: "gpr".into(),
                    registers: ["a0", "s0"]
                        .map(|id| pb::Register {
                            id: id.into(),
                            name: id.into(),
                            bits: 32,
                            ..Default::default()
                        })
                        .to_vec(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            capabilities: ["media.audio", "trace.execution"]
                .map(String::from)
                .to_vec(),
            ..Default::default()
        }))
    }

    async fn list_systems(
        &self,
        _: Request<pb::ListSystemsRequest>,
    ) -> Reply<pb::ListSystemsReply> {
        Ok(Response::new(Default::default()))
    }

    async fn select_system(
        &self,
        _: Request<pb::SelectSystemRequest>,
    ) -> Reply<pb::SelectSystemReply> {
        Ok(Response::new(Default::default()))
    }

    async fn load_game(&self, request: Request<pb::LoadGameRequest>) -> Reply<pb::LoadGameReply> {
        let r = request.into_inner();
        let mut w = self.world();
        if w.keeps_its_game {
            return Err(Status::unimplemented("one game per launch"));
        }
        if !matches!(r.system.as_str(), "" | "fake") {
            return Err(Status::not_found("no such system"));
        }
        if r.path.contains("broken") {
            return Err(Status::invalid_argument("not a game"));
        }
        w.loads.push(r.path.clone());
        w.put_in(Some(&r.path));
        Ok(Response::new(pb::LoadGameReply {
            game: w.describe_game(),
        }))
    }

    async fn unload_game(&self, _: Request<pb::UnloadGameRequest>) -> Reply<pb::UnloadGameReply> {
        self.world().put_in(None);
        Ok(Response::new(Default::default()))
    }
}

#[tonic::async_trait]
impl pb::session_server::Session for Fake {
    async fn status(&self, _: Request<pb::StatusRequest>) -> Reply<pb::StatusReply> {
        let state = if self.world().paused {
            pb::RunState::Paused
        } else {
            pb::RunState::Running
        };
        Ok(Response::new(pb::StatusReply {
            state: state.into(),
            ..Default::default()
        }))
    }

    type EventsStream = Streamed<pb::Event>;

    async fn events(&self, _: Request<pb::EventsRequest>) -> Reply<Self::EventsStream> {
        let (tx, rx) = mpsc::unbounded();
        self.world().events.push(tx);
        Ok(Response::new(Box::pin(rx)))
    }
}

#[tonic::async_trait]
impl pb::execution_server::Execution for Fake {
    async fn pause(&self, _: Request<pb::PauseRequest>) -> Reply<pb::PauseReply> {
        self.world().paused = true;
        Ok(Response::new(Default::default()))
    }

    async fn resume(&self, _: Request<pb::ResumeRequest>) -> Reply<pb::ResumeReply> {
        self.world().paused = false;
        Ok(Response::new(Default::default()))
    }

    async fn step(&self, _: Request<pb::StepRequest>) -> Reply<pb::StepReply> {
        Err(Status::unimplemented(""))
    }

    async fn run_to(&self, _: Request<pb::RunToRequest>) -> Reply<pb::RunToReply> {
        Err(Status::unimplemented(""))
    }

    async fn frame_advance(
        &self,
        _: Request<pb::FrameAdvanceRequest>,
    ) -> Reply<pb::FrameAdvanceReply> {
        Err(Status::unimplemented(""))
    }

    async fn reset(&self, _: Request<pb::ResetRequest>) -> Reply<pb::ResetReply> {
        Err(Status::unimplemented(""))
    }
}

#[tonic::async_trait]
impl pb::registers_server::Registers for Fake {
    async fn read(&self, _: Request<pb::ReadRegistersRequest>) -> Reply<pb::ReadRegistersReply> {
        Ok(Response::new(pb::ReadRegistersReply {
            values: self.world().registers.clone(),
            ..Default::default()
        }))
    }

    async fn write(&self, _: Request<pb::WriteRegisterRequest>) -> Reply<pb::WriteRegisterReply> {
        Err(Status::unimplemented(""))
    }
}

#[tonic::async_trait]
impl pb::breakpoints_server::Breakpoints for Fake {
    async fn set(
        &self,
        request: Request<pb::SetBreakpointRequest>,
    ) -> Reply<pb::SetBreakpointReply> {
        let mut b = request.into_inner().breakpoint.unwrap_or_default();
        let mut w = self.world();
        b.id = w.breakpoints.iter().map(|b| b.id).max().unwrap_or(0) + 1;
        w.breakpoints.push(b.clone());
        Ok(Response::new(pb::SetBreakpointReply {
            breakpoint: Some(b),
        }))
    }

    async fn remove(
        &self,
        request: Request<pb::RemoveBreakpointRequest>,
    ) -> Reply<pb::RemoveBreakpointReply> {
        let id = request.into_inner().id;
        self.world().breakpoints.retain(|b| b.id != id);
        Ok(Response::new(Default::default()))
    }

    async fn set_enabled(
        &self,
        _: Request<pb::SetBreakpointEnabledRequest>,
    ) -> Reply<pb::SetBreakpointEnabledReply> {
        Err(Status::unimplemented(""))
    }

    async fn list(
        &self,
        _: Request<pb::ListBreakpointsRequest>,
    ) -> Reply<pb::ListBreakpointsReply> {
        Ok(Response::new(pb::ListBreakpointsReply {
            breakpoints: self.world().breakpoints.clone(),
        }))
    }
}

#[tonic::async_trait]
impl pb::media_server::Media for Fake {
    async fn screenshot(&self, _: Request<pb::ScreenshotRequest>) -> Reply<pb::Frame> {
        Err(Status::unimplemented(""))
    }

    type FramesStream = Streamed<pb::Frame>;

    async fn frames(&self, _: Request<pb::FramesRequest>) -> Reply<Self::FramesStream> {
        Err(Status::unimplemented(""))
    }

    type AudioStream = Streamed<pb::AudioChunk>;

    async fn audio(&self, _: Request<pb::AudioRequest>) -> Reply<Self::AudioStream> {
        let (tx, rx) = mpsc::unbounded();
        self.world().listeners.push(tx);
        Ok(Response::new(Box::pin(rx)))
    }
}

#[tonic::async_trait]
impl pb::trace_server::Trace for Fake {
    async fn start(&self, request: Request<pb::StartTraceRequest>) -> Reply<pb::StartTraceReply> {
        assert_eq!(request.into_inner().kind(), pb::TraceKind::Execution);
        let mut w = self.world();
        w.traces += 1;
        w.trace = Some(w.traces);
        w.recording = true;
        w.counts.clear();
        Ok(Response::new(pb::StartTraceReply {
            id: w.traces.to_string(),
        }))
    }

    async fn stop(&self, request: Request<pb::StopTraceRequest>) -> Reply<pb::StopTraceReply> {
        let mut w = self.world();
        if w.trace.map(|t| t.to_string()) != Some(request.into_inner().id) {
            return Err(Status::not_found("no such trace"));
        }
        w.recording = false;
        Ok(Response::new(Default::default()))
    }

    type RecordsStream = Streamed<pb::TraceRecord>;

    async fn records(&self, _: Request<pb::TraceRecordsRequest>) -> Reply<Self::RecordsStream> {
        Err(Status::unimplemented(""))
    }

    async fn coverage(&self, request: Request<pb::CoverageRequest>) -> Reply<pb::CoverageReply> {
        let mut w = self.world();
        if w.trace.map(|t| t.to_string()) != Some(request.into_inner().id) {
            return Err(Status::not_found("no such trace"));
        }
        w.coverage_reads += 1;
        Ok(Response::new(pb::CoverageReply {
            entries: w
                .counts
                .iter()
                .map(|(address, count)| pb::CoverageEntry {
                    cpu: "cpu".into(),
                    address: *address,
                    count: *count,
                })
                .collect(),
        }))
    }
}

/// Every instruction names the game it was read from: `code-A`, or `code-none` with no game.
#[tonic::async_trait]
impl pb::code_server::Code for Fake {
    async fn disassemble(
        &self,
        request: Request<pb::DisassembleRequest>,
    ) -> Reply<pb::DisassembleReply> {
        let r = request.into_inner();
        let game = self.world().describe_game();
        let mnemonic = format!("code-{}", game.map_or("none".into(), |g| g.serial));
        let from = r.address.unwrap_or_default().address - u64::from(r.before) * 4;
        Ok(Response::new(pb::DisassembleReply {
            instructions: (0..u64::from(r.before + r.count))
                .map(|i| pb::Instruction {
                    address: from + i * 4,
                    operands: "a0".into(),
                    bytes: vec![0; 4],
                    mnemonic: mnemonic.clone(),
                    text: mnemonic.clone(),
                    ..Default::default()
                })
                .collect(),
        }))
    }

    async fn assemble(&self, _: Request<pb::AssembleRequest>) -> Reply<pb::AssembleReply> {
        Err(Status::unimplemented(""))
    }

    async fn search(&self, _: Request<pb::CodeSearchRequest>) -> Reply<pb::CodeSearchReply> {
        Err(Status::unimplemented(""))
    }
}

/// The server on a free loopback port, with "A.nds" running; it goes away with the test's process.
pub struct Server {
    fake: Fake,
    address: SocketAddr,
}

impl Server {
    pub fn start() -> Self {
        let fake = Fake::default();
        fake.world().game = Some("C:/games/A.nds".into());
        let (tx, rx) = std::sync::mpsc::channel();
        let served = fake.clone();
        cdp::spawn(async move {
            let incoming =
                tonic::transport::server::TcpIncoming::bind("127.0.0.1:0".parse().unwrap())
                    .unwrap();
            tx.send(incoming.local_addr().unwrap()).unwrap();
            let _ = tonic::transport::Server::builder()
                .add_service(pb::target_server::TargetServer::new(served.clone()))
                .add_service(pb::session_server::SessionServer::new(served.clone()))
                .add_service(pb::execution_server::ExecutionServer::new(served.clone()))
                .add_service(pb::registers_server::RegistersServer::new(served.clone()))
                .add_service(pb::breakpoints_server::BreakpointsServer::new(
                    served.clone(),
                ))
                .add_service(pb::media_server::MediaServer::new(served.clone()))
                .add_service(pb::trace_server::TraceServer::new(served.clone()))
                .add_service(pb::code_server::CodeServer::new(served))
                .serve_with_incoming(incoming)
                .await;
        });
        Self {
            fake,
            address: rx.recv().unwrap(),
        }
    }

    /// Connects Studio to it, as Attach does.
    pub fn attach(&self, cx: &mut TestAppContext) {
        // Its answers come from other threads.
        cx.executor().allow_parking();
        cx.update(|cx| target::attach(self.address.to_string(), cx));
        self.wait(cx, "the connection", |cx| target::is_connected(cx));
        // What happens before it listens is not told to it.
        self.wait(cx, "listener", |_| !self.fake.world().events.is_empty());
    }

    /// Lets both sides run until `f` holds.
    pub fn wait(&self, cx: &mut TestAppContext, what: &str, mut f: impl FnMut(&mut App) -> bool) {
        let begun = Instant::now();
        loop {
            cx.run_until_parked();
            if cx.update(&mut f) {
                return;
            }
            assert!(begun.elapsed() < Duration::from_secs(20), "no {what}");
            cx.executor().advance_clock(Duration::from_millis(100));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The game stops by itself at `pc` for `reason`, a0 holding `a0`.
    pub fn stop_at(&self, reason: cdp::pb::PauseReason, pc: u64, a0: u64) {
        let mut w = self.fake.world();
        for (id, value) in [("a0", a0), ("s0", 7)] {
            let value = pb::Value {
                bytes: Vec::new(),
                u64: Some(value),
            };
            w.registers.insert(id.into(), value);
        }
        w.paused = true;
        w.tell(pb::event::Kind::Paused(pb::PauseInfo {
            reason: reason as i32,
            cpu: "cpu".into(),
            pcs: [("cpu".to_owned(), pc)].into(),
            ..Default::default()
        }));
    }

    pub fn go_on(&self) {
        let mut w = self.fake.world();
        w.paused = false;
        w.tell(pb::event::Kind::Resumed(Default::default()));
    }

    /// 20 ms of sound, every sample `value`.
    pub fn play(&self, value: i16) {
        let chunk = pb::AudioChunk {
            sample_rate: 48_000,
            channels: 1,
            pcm: value.to_le_bytes().repeat(960),
            frame: 0,
        };
        self.fake
            .world()
            .listeners
            .retain(|tx| tx.unbounded_send(Ok(chunk.clone())).is_ok());
    }

    pub fn listeners(&self) -> usize {
        self.fake.world().listeners.len()
    }

    /// The game ran these instructions this often.
    pub fn run_code(&self, code: &[(u64, u64)]) {
        let mut w = self.fake.world();
        assert!(w.recording);
        for (address, times) in code {
            *w.counts.entry(*address).or_default() += times;
        }
    }

    pub fn coverage_reads(&self) -> usize {
        self.fake.world().coverage_reads
    }

    pub fn traces(&self) -> u64 {
        self.fake.world().traces
    }

    /// Another trace took its place.
    pub fn lose_trace(&self) {
        self.fake.world().trace = None;
    }

    pub fn put_in(&self, path: &str) {
        self.fake.world().put_in(Some(path));
    }

    pub fn take_out(&self) {
        self.fake.world().put_in(None);
    }

    /// As the PS2's and the Xbox's: one game per launch.
    pub fn keep_the_game(&self) {
        self.fake.world().keeps_its_game = true;
    }

    /// The files it loaded.
    pub fn loads(&self) -> Vec<String> {
        self.fake.world().loads.clone()
    }
}
