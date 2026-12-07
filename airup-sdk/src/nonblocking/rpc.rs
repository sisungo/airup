use crate::{
    error::ApiError,
    rpc::{Error as IpcError, MessageProto, Request, Response},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    future::Future,
    ops::{Deref, DerefMut},
    path::Path,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};

#[derive(Debug)]
pub struct Connection {
    stream: MessageProto<UnixStream>,
    buf: Vec<u8>,
}
impl Connection {
    /// Connects to the specified socket.
    pub async fn connect<P: AsRef<Path>>(path: P) -> std::io::Result<Self> {
        let stream = MessageProto::new(UnixStream::connect(path).await?, usize::MAX);
        Ok(Self {
            stream,
            buf: Vec::with_capacity(128),
        })
    }

    /// Receives a datagram and deserializes it from CBOR to `T`.
    pub async fn recv<T: DeserializeOwned>(&mut self) -> Result<T, IpcError> {
        self.buf.clear();
        self.stream.recv(&mut self.buf).await?;
        Ok(ciborium::from_reader(&self.buf[..])?)
    }

    /// Receives a request from the underlying protocol.
    pub async fn recv_req(&mut self) -> Result<Request, IpcError> {
        self.buf.clear();
        self.stream.recv(&mut self.buf).await?;
        let req: Request = ciborium::from_reader(&self.buf[..]).unwrap_or_else(|err| {
            Request::new(
                "debug.echo_raw",
                Response::Err(ApiError::bad_request("InvalidCbor", err.to_string())),
            )
        });
        Ok(req)
    }

    /// Sends a datagram with CBOR-serialized given object.
    pub async fn send<T: Serialize>(&mut self, obj: &T) -> Result<(), IpcError> {
        self.buf.clear();
        ciborium::into_writer(obj, &mut self.buf)?;
        self.stream.send(&self.buf).await
    }

    /// Returns the underlying message protocol.
    pub fn into_inner(self) -> MessageProto<UnixStream> {
        self.stream
    }
}
impl Deref for Connection {
    type Target = MessageProto<UnixStream>;

    fn deref(&self) -> &Self::Target {
        &self.stream
    }
}
impl DerefMut for Connection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.stream
    }
}

/// A wrap of `UnixListener` that accepts [`Connection`].
#[derive(Debug)]
pub struct Server(UnixListener);
impl Server {
    /// Creates a new instance, binding to the given path.
    pub fn new<P: AsRef<Path>>(path: P) -> std::io::Result<Self> {
        Ok(Self(UnixListener::bind(path)?))
    }

    /// Accepts an connection.
    pub async fn accept(&self) -> std::io::Result<Connection> {
        let stream = self.0.accept().await?.0.into();
        Ok(Connection {
            stream,
            buf: Vec::with_capacity(128),
        })
    }
}

pub trait MessageProtoRecvExt {
    /// Receives a message from the stream.
    fn recv(&mut self, buf: &mut Vec<u8>) -> impl Future<Output = Result<(), IpcError>>;
}
pub trait MessageProtoSendExt {
    /// Sends a message to the stream.
    fn send(&mut self, blob: &[u8]) -> impl Future<Output = Result<(), IpcError>>;
}
impl<T: AsyncRead + Unpin> MessageProtoRecvExt for MessageProto<T> {
    async fn recv(&mut self, buf: &mut Vec<u8>) -> Result<(), IpcError> {
        let len = self.inner.read_u64_le().await? as usize;
        if len > self.size_limit {
            return Err(IpcError::MessageTooLong(len));
        }
        buf.resize(len, 0u8);
        self.inner.read_exact(buf).await?;

        Ok(())
    }
}
impl<T: AsyncWrite + Unpin> MessageProtoSendExt for MessageProto<T> {
    async fn send(&mut self, blob: &[u8]) -> Result<(), IpcError> {
        self.inner.write_u64_le(blob.len() as _).await?;
        self.inner.write_all(blob).await?;

        Ok(())
    }
}
