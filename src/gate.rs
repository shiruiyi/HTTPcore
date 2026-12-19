//! 客户端门禁（在 TLS 之后、HTTP 解析之前）。
//!
//! 目标：**非 HTTPcore 客户端请求不会得到任何 HTTP 响应**——无论请求来自局域网、
//! DDNS 还是 frp（它们都落到同一个监听端口/TLS 服务端，所以同一道门禁全部覆盖）。
//!
//! 做法：每个 TLS 连接读完第一个请求头后，检查 `X-HC-Client` 头。HTTPcore App
//! 的 OkHttp 拦截器会给每个请求（包括配对前的 `/api/info`、WebSocket 握手）加上
//! 这个头；浏览器、curl、扫描器、其他服务没有这个头，连接直接返回 EOF（不发
//! 任何 HTTP 状态行/响应体），看起来就是「服务器没响应」。
//!
//! 注意：这里不是认证。真正的认证仍是 Bearer + client_key 请求签名；门禁只负责
//! 不向非客户端暴露「这里有一个 HTTP 服务」。

use axum_server::accept::Accept;
use axum_server::tls_rustls::{RustlsAcceptor, RustlsConfig};
use axum_server::Server;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Duration, Instant, Sleep};

/// 客户端请求头里必须出现的标记头（名字不区分大小写）。
const HEADER: &str = "x-hc-client";
/// 一个请求头最多允许这么大；超过仍未读完就断开（防止慢速/畸形请求占用连接）。
const MAX_HEADER: usize = 16 * 1024;
/// 等待请求头的超时。
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct GateAcceptor {
    inner: RustlsAcceptor,
}

impl GateAcceptor {
    pub fn new(config: RustlsConfig) -> Self {
        Self { inner: RustlsAcceptor::new(config) }
    }
}

impl<I, S> Accept<I, S> for GateAcceptor
where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    S: Send + 'static,
    RustlsAcceptor: Accept<I, S, Service = S>,
    <RustlsAcceptor as Accept<I, S>>::Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    <RustlsAcceptor as Accept<I, S>>::Future: Send + 'static,
{
    type Stream = GateStream<<RustlsAcceptor as Accept<I, S>>::Stream>;
    type Service = S;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, Self::Service)>> + Send>>;

    fn accept(&self, stream: I, service: S) -> Self::Future {
        let fut = self.inner.accept(stream, service);
        Box::pin(async move {
            let (io, svc) = fut.await?;
            Ok((GateStream::new(io), svc))
        })
    }
}

/// 直接用门禁 acceptor 构造 TLS 服务器（v4/v6 共用）。
pub fn tls_server(listener: std::net::TcpListener, config: RustlsConfig) -> Server<GateAcceptor> {
    Server::from_tcp(listener).acceptor(GateAcceptor::new(config))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Checking,
    Pass,
    Reject,
}

pub struct GateStream<S> {
    inner: S,
    state: State,
    buf: Vec<u8>,
    pos: usize,
    deadline: Pin<Box<Sleep>>,
}

impl<S> GateStream<S> {
    fn new(inner: S) -> Self {
        Self {
            inner,
            state: State::Checking,
            buf: Vec::with_capacity(2048),
            pos: 0,
            deadline: Box::pin(tokio::time::sleep_until(Instant::now() + HEADER_TIMEOUT)),
        }
    }
}

/// 检查缓冲内容：None = 头部还没收全；Some(true) = 是客户端；Some(false) = 不是。
fn check_header(buf: &[u8]) -> Option<bool> {
    let end = find_header_end(buf)?;
    let head = String::from_utf8_lossy(&buf[..end]);
    // HTTP/2 connection preface 之类不是 HTTP/1.1 文本请求，直接拒绝。
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let is_http11 = {
        let mut parts = request_line.split_whitespace();
        let _method = parts.next();
        let _target = parts.next();
        matches!(parts.next(), Some("HTTP/1.1"))
    };
    if !is_http11 {
        return Some(false);
    }
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case(HEADER) {
                let v = value.trim();
                // 只需要标记存在且是版本数字开头（当前客户端发 "2"）。
                if !v.is_empty() && v.as_bytes()[0].is_ascii_digit() {
                    return Some(true);
                }
            }
        }
    }
    Some(false)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    // 标准 CRLFCRLF；也兼容极少数只发 LFLF 的客户端（不依赖它通过门禁）。
    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some(p + 4);
    }
    if let Some(p) = buf.windows(2).position(|w| w == b"\n\n") {
        return Some(p + 2);
    }
    None
}

impl<S: AsyncRead + Unpin> AsyncRead for GateStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            match self.state {
                State::Reject => return Poll::Ready(Ok(())), // EOF：一个字节都不回
                State::Pass => {
                    if self.pos < self.buf.len() {
                        let n = (self.buf.len() - self.pos).min(out.remaining());
                        if n > 0 {
                            out.put_slice(&self.buf[self.pos..self.pos + n]);
                            self.pos += n;
                        }
                        return Poll::Ready(Ok(()));
                    }
                    return Pin::new(&mut self.inner).poll_read(cx, out);
                }
                State::Checking => {
                    // 超时：断开（无响应）
                    if self.deadline.as_mut().poll(cx).is_ready() {
                        self.state = State::Reject;
                        return Poll::Ready(Ok(()));
                    }
                    let mut tmp = [0u8; 2048];
                    let mut rb = ReadBuf::new(&mut tmp);
                    match Pin::new(&mut self.inner).poll_read(cx, &mut rb) {
                        Poll::Pending => return Poll::Pending,
                        Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                        Poll::Ready(Ok(())) => {
                            let n = rb.filled().len();
                            if n == 0 {
                                self.state = State::Reject;
                                return Poll::Ready(Ok(()));
                            }
                            self.buf.extend_from_slice(rb.filled());
                            match check_header(&self.buf) {
                                Some(true) => {
                                    self.state = State::Pass;
                                    self.pos = 0;
                                    // 继续循环，把这批已读到的字节交给调用方
                                    if out.remaining() == 0 {
                                        return Poll::Ready(Ok(()));
                                    }
                                    continue;
                                }
                                Some(false) => {
                                    self.state = State::Reject;
                                    return Poll::Ready(Ok(()));
                                }
                                None if self.buf.len() > MAX_HEADER => {
                                    self.state = State::Reject;
                                    return Poll::Ready(Ok(()));
                                }
                                None => continue,
                            }
                        }
                    }
                }
            }
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for GateStream<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        if self.state == State::Reject {
            // 调用方不应写；真写了就当作对端已关闭。
            return Poll::Ready(Err(io::Error::new(io::ErrorKind::BrokenPipe, "client gate rejected")));
        }
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_header_required() {
        let ok = b"GET /api/info HTTP/1.1\r\nHost: x\r\nX-HC-Client: 2\r\n\r\n";
        assert_eq!(check_header(ok), Some(true));
        let lower = b"POST /api/pair HTTP/1.1\r\nhost: x\r\nx-hc-client: 2\r\n\r\n";
        assert_eq!(check_header(lower), Some(true));
        let browser = b"GET / HTTP/1.1\r\nHost: x\r\nUser-Agent: Mozilla\r\n\r\n";
        assert_eq!(check_header(browser), Some(false));
        let partial = b"GET /api/info HTTP/1.1\r\nX-HC-Client: 2\r\n";
        assert_eq!(check_header(partial), None);
        let h2 = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
        assert_eq!(check_header(h2), Some(false));
    }
}
