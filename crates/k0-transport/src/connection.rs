//! A single WebSocket connection carrying validated protocol envelopes.

use futures_util::{SinkExt, StreamExt};
use k0_protocol::Envelope;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{accept_async, connect_async, MaybeTlsStream, WebSocketStream};

use crate::error::TransportError;
use crate::retry::RetryPolicy;

/// A connected, framed K0 session transport.
pub struct Connection<S> {
    stream: WebSocketStream<S>,
}

impl Connection<MaybeTlsStream<TcpStream>> {
    /// Dial a `ws://` or `wss://` endpoint.
    pub async fn connect(url: impl AsRef<str>) -> Result<Self, TransportError> {
        let (stream, _response) = connect_async(url.as_ref()).await?;
        Ok(Self { stream })
    }

    /// Dial with bounded exponential-backoff retries.
    pub async fn connect_with_retry(
        url: impl AsRef<str>,
        policy: &RetryPolicy,
    ) -> Result<Self, TransportError> {
        let url = url.as_ref();
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            match Self::connect(url).await {
                Ok(connection) => {
                    tracing::info!(attempt, url, "connected to session host");
                    return Ok(connection);
                }
                Err(error) => {
                    if let Some(max) = policy.max_attempts {
                        if attempt >= max {
                            return Err(TransportError::ConnectFailed {
                                attempts: attempt,
                                last: error.to_string(),
                            });
                        }
                    }
                    let delay = policy.delay_for(attempt);
                    tracing::warn!(attempt, ?delay, %error, "connection failed; retrying");
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }
}

impl Connection<TcpStream> {
    /// Accept a server-side WebSocket handshake on an established TCP stream.
    pub async fn accept(stream: TcpStream) -> Result<Self, TransportError> {
        let stream = accept_async(stream).await?;
        Ok(Self { stream })
    }
}

impl<S> Connection<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    /// Send a validated envelope.
    pub async fn send(&mut self, envelope: &Envelope) -> Result<(), TransportError> {
        let bytes = envelope.encode()?;
        self.stream.send(Message::Binary(bytes.into())).await?;
        Ok(())
    }

    /// Receive the next envelope, transparently answering pings.
    pub async fn recv(&mut self) -> Result<Option<Envelope>, TransportError> {
        loop {
            match self.stream.next().await {
                None => return Ok(None),
                Some(Err(error)) => return Err(error.into()),
                Some(Ok(Message::Text(text))) => {
                    return Ok(Some(Envelope::decode(text.as_bytes())?));
                }
                Some(Ok(Message::Binary(bytes))) => {
                    return Ok(Some(Envelope::decode(&bytes)?));
                }
                Some(Ok(Message::Ping(payload))) => {
                    self.stream.send(Message::Pong(payload)).await?;
                }
                Some(Ok(Message::Pong(_))) => {}
                Some(Ok(Message::Close(_))) => return Ok(None),
                Some(Ok(Message::Frame(_))) => {}
            }
        }
    }

    /// Close the connection gracefully.
    pub async fn close(mut self) -> Result<(), TransportError> {
        self.stream.close(None).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listener::Listener;
    use k0_domain::{ParticipantId, SessionId};
    use k0_protocol::message::Ping;
    use k0_protocol::MessageBody;
    use std::time::Duration;

    fn ping(nonce: u64) -> Envelope {
        Envelope::new(
            SessionId::new(),
            ParticipantId::new(),
            MessageBody::Ping(Ping { nonce }),
        )
    }

    #[tokio::test]
    async fn client_and_server_exchange_envelopes() {
        let listener = Listener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let mut connection = listener.accept().await.unwrap();
            let envelope = connection.recv().await.unwrap().unwrap();
            connection.send(&envelope).await.unwrap();
        });

        let mut client = Connection::connect(format!("ws://{address}"))
            .await
            .unwrap();
        let envelope = ping(7);
        client.send(&envelope).await.unwrap();
        let echoed = client.recv().await.unwrap().unwrap();
        assert_eq!(echoed, envelope);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn connect_with_retry_gives_up_after_max_attempts() {
        // Reserve a port, then drop the listener so nothing is accepting.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);

        let policy = RetryPolicy {
            initial: Duration::from_millis(1),
            max: Duration::from_millis(5),
            multiplier: 1.0,
            max_attempts: Some(2),
        };
        let result =
            Connection::connect_with_retry(format!("ws://{address}"), &policy).await;
        assert!(matches!(
            result,
            Err(TransportError::ConnectFailed { attempts: 2, .. })
        ));
    }
}
