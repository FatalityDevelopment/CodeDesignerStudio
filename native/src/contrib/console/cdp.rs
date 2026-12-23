//! The Console Debug Protocol client (`server/src/console/target.ts`'s gRPC side, without the server): the
//! generated `consoledbg.v1` clients over one channel, on a tokio runtime of their own, with results handed back
//! to GPUI's executor.

use std::{future::Future, sync::OnceLock, time::Duration};

use tonic::transport::{Channel, Endpoint};

#[allow(clippy::all, dead_code)]
pub mod pb {
    tonic::include_proto!("consoledbg.v1");
}

/// The PS2's network capture and online servers' services (`ps2debug.v1`: `Network`, `Online`), served beside CDP
/// by Ps2Emulator and by the standalone online server.
#[allow(clippy::all, dead_code)]
pub mod ps2pb {
    tonic::include_proto!("ps2debug.v1");
}

/// Messages up to 64 MiB, as the web build's server allows (memory reads, frames).
const MAX_MESSAGE: usize = 64 << 20;

fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("cdp")
            .enable_all()
            .build()
            .expect("the CDP runtime starts")
    })
}

/// Runs `future` on the CDP runtime; the returned future can be awaited from GPUI's executor.
pub fn run<T: Send + 'static>(
    future: impl Future<Output = T> + Send + 'static,
) -> impl Future<Output = Result<T, String>> {
    let handle = runtime().spawn(future);
    async move { handle.await.map_err(|e| e.to_string()) }
}

/// Runs `future` on the CDP runtime without waiting for it (a stream that feeds a channel).
pub fn spawn(future: impl Future<Output = ()> + Send + 'static) {
    drop(runtime().spawn(future));
}

/// A gRPC failure as a person reads it ("Unavailable: connection refused").
pub fn describe(status: &tonic::Status) -> String {
    match (status.code(), status.message()) {
        (tonic::Code::Unimplemented, "") => "the emulator does not support this".into(),
        (code, "") => format!("{code:?}"),
        (code, message) => format!("{code:?}: {message}"),
    }
}

/// The connected emulator's services.
#[derive(Clone)]
pub struct Cdp {
    channel: Channel,
}

macro_rules! clients {
    ($($method:ident => $client:ident),* $(,)?) => {
        impl Cdp {
            $(
                pub fn $method(&self) -> pb::$method::$client<Channel> {
                    pb::$method::$client::new(self.channel.clone())
                        .max_decoding_message_size(MAX_MESSAGE)
                        .max_encoding_message_size(MAX_MESSAGE)
                }
            )*
        }
    };
}

clients! {
    target_client => TargetClient,
    session_client => SessionClient,
    execution_client => ExecutionClient,
    registers_client => RegistersClient,
    breakpoints_client => BreakpointsClient,
    storage_client => StorageClient,
    memory_client => MemoryClient,
    code_client => CodeClient,
    modules_client => ModulesClient,
    threads_client => ThreadsClient,
    media_client => MediaClient,
    input_client => InputClient,
    symbols_client => SymbolsClient,
    expansions_client => ExpansionsClient,
    snapshots_client => SnapshotsClient,
    cheats_client => CheatsClient,
    state_client => StateClient,
    search_client => SearchClient,
    trace_client => TraceClient,
}

impl Cdp {
    /// The network capture (`ps2debug.v1.Network`): the PS2's adapter on the emulator, a server's own traffic on a
    /// standalone online server.
    pub fn network_client(&self) -> ps2pb::network_client::NetworkClient<Channel> {
        ps2pb::network_client::NetworkClient::new(self.channel.clone())
            .max_decoding_message_size(MAX_MESSAGE)
            .max_encoding_message_size(MAX_MESSAGE)
    }

    /// The online servers' state and log (`ps2debug.v1.Online`).
    pub fn online_client(&self) -> ps2pb::online_client::OnlineClient<Channel> {
        ps2pb::online_client::OnlineClient::new(self.channel.clone())
            .max_decoding_message_size(MAX_MESSAGE)
            .max_encoding_message_size(MAX_MESSAGE)
    }

    /// A channel to `address` with no hello: a standalone online server's control port serves Network and
    /// Online, not CDP's Target.
    pub async fn open(address: String) -> Result<Cdp, String> {
        let endpoint = Endpoint::from_shared(format!("http://{address}"))
            .map_err(|e| e.to_string())?
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30));
        let channel = endpoint
            .connect()
            .await
            .map_err(|e| format!("Could not connect to {address}: {e}"))?;
        Ok(Cdp { channel })
    }
}

impl Cdp {
    /// Connects to `address` (host:port) and says hello, as the web build's server does on attach.
    pub async fn connect(address: String) -> Result<(Cdp, pb::HelloReply), String> {
        let endpoint = Endpoint::from_shared(format!("http://{address}"))
            .map_err(|e| e.to_string())?
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30));
        let channel = endpoint
            .connect()
            .await
            .map_err(|e| format!("Could not connect to {address}: {e}"))?;
        let cdp = Cdp { channel };
        let hello = cdp
            .target_client()
            .hello(pb::HelloRequest {
                client: "Code Designer Studio".into(),
                protocol_versions: vec!["1.0".into()],
            })
            .await
            .map_err(|s| format!("Could not connect to {address}: {}", describe(&s)))?
            .into_inner();
        Ok((cdp, hello))
    }
}
