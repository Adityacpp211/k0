//! Optional K0 relay service.
//!
//! The relay is a thin, stateless fan-out server: it validates each protocol
//! envelope, groups connections by session id, and forwards traffic to the
//! other participants of the same session. It never inspects document content
//! beyond envelope validation and never persists anything.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use anyhow::Context;
use futures_util::{SinkExt, StreamExt};
use k0_protocol::{Envelope, MAX_MESSAGE_BYTES};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, Mutex};
use tokio_tungstenite::tungstenite::Message;

type Frame = (u64, Vec<u8>);
type Rooms = Arc<Mutex<HashMap<String, broadcast::Sender<Frame>>>>;

static NEXT_CONNECTION_ID: AtomicU64 = AtomicU64::new(1);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();

    let address = std::env::var("K0_RELAY_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".to_owned());
    let listener = TcpListener::bind(&address)
        .await
        .with_context(|| format!("binding relay listener on {address}"))?;
    tracing::info!(%address, "k0-relay listening");

    let rooms: Rooms = Arc::new(Mutex::new(HashMap::new()));
    loop {
        let (stream, peer) = listener.accept().await?;
        let rooms = Arc::clone(&rooms);
        tokio::spawn(async move {
            if let Err(error) = serve(stream, peer, rooms).await {
                tracing::debug!(%error, %peer, "relay connection ended");
            }
        });
    }
}

async fn serve(stream: TcpStream, peer: SocketAddr, rooms: Rooms) -> anyhow::Result<()> {
    let websocket = tokio_tungstenite::accept_async(stream)
        .await
        .context("completing websocket handshake")?;
    let (sink, mut source) = websocket.split();

    let first = loop {
        match source.next().await {
            Some(Ok(Message::Binary(bytes))) => break bytes.to_vec(),
            Some(Ok(Message::Text(text))) => break text.as_bytes().to_vec(),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(Message::Close(_))) | None => return Ok(()),
            Some(Ok(Message::Frame(_))) => continue,
            Some(Err(error)) => return Err(error.into()),
        }
    };

    if first.len() > MAX_MESSAGE_BYTES {
        anyhow::bail!("first frame exceeds the maximum message size");
    }

    let envelope = Envelope::decode(&first).context("decoding first relay envelope")?;
    envelope
        .validate()
        .context("validating first relay envelope")?;
    let session = envelope.session_id.as_uuid().to_string();
    tracing::debug!(%peer, %session, "relay participant joined");

    let (sender, mut receiver) = {
        let mut rooms = rooms.lock().await;
        match rooms.get(&session) {
            Some(sender) => {
                let receiver = sender.subscribe();
                (sender.clone(), receiver)
            }
            None => {
                let (sender, receiver) = broadcast::channel(256);
                rooms.insert(session.clone(), sender.clone());
                let _ = receiver;
                (sender, sender.subscribe())
            }
        }
    };

    let connection_id = NEXT_CONNECTION_ID.fetch_add(1, Ordering::Relaxed);
    let forward = tokio::spawn(async move {
        let mut sink = sink;
        loop {
            match receiver.recv().await {
                Ok((origin, bytes)) => {
                    if origin == connection_id {
                        continue;
                    }
                    if sink.send(Message::Binary(bytes.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::debug!(%peer, skipped, "relay client lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let _ = sender.send((connection_id, first));

    while let Some(message) = source.next().await {
        let bytes = match message {
            Ok(Message::Binary(bytes)) => bytes.to_vec(),
            Ok(Message::Text(text)) => text.as_bytes().to_vec(),
            Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => continue,
            Ok(Message::Close(_)) | Err(_) => break,
        };
        if bytes.len() > MAX_MESSAGE_BYTES {
            continue;
        }
        match Envelope::decode(&bytes).and_then(|envelope| {
            envelope.validate()?;
            Ok(envelope)
        }) {
            Ok(parsed) if parsed.session_id.as_uuid().to_string() == session => {
                let _ = sender.send((connection_id, bytes));
            }
            Ok(_) => tracing::debug!(%peer, "relay dropped cross-session frame"),
            Err(error) => tracing::debug!(%error, %peer, "relay dropped invalid frame"),
        }
    }

    tracing::debug!(%peer, %session, "relay participant left");
    drop(sender);
    let empty = {
        let mut rooms = rooms.lock().await;
        match rooms.get(&session) {
            Some(sender) if sender.receiver_count() == 0 => {
                rooms.remove(&session);
                true
            }
            None => true,
            _ => false,
        }
    };
    if empty {
        tracing::debug!(%session, "relay session closed");
    }
    forward.abort();
    Ok(())
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}
