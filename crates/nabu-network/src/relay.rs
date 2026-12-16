use std::io;
use std::net::{IpAddr, TcpListener};
use std::time::Duration;

use base64::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use url::Url;

fn credential(value: &str) -> io::Result<String> {
    percent_encoding::percent_decode_str(value)
        .decode_utf8()
        .map(String::from)
        .map_err(io::Error::other)
}

pub(crate) fn start(upstream: Option<String>) -> io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    listener.set_nonblocking(true)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("nabu-proxy".into())
        .spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                    return;
                };
                let upstream = upstream.and_then(|value| Url::parse(&value).ok());
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    let upstream = upstream.clone();
                    tokio::spawn(async move { serve(stream, upstream.as_ref()).await });
                }
            });
        })?;
    Ok(format!("http://{address}"))
}

async fn head(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut byte = [0];
    while !bytes.ends_with(b"\r\n\r\n") {
        if bytes.len() >= 65536 {
            return Err(io::Error::other("proxy request headers are too large"));
        }
        stream.read_exact(&mut byte).await?;
        bytes.push(byte[0]);
    }
    Ok(bytes)
}

pub async fn serve(mut client: TcpStream, upstream: Option<&Url>) {
    let connected =
        tokio::time::timeout(Duration::from_secs(20), prepare(&mut client, upstream)).await;
    let mut remote = match connected {
        Ok(Ok(remote)) => remote,
        result => {
            let reason = match result {
                Ok(Err(error)) => error.to_string(),
                _ => "proxy connection timed out".into(),
            };
            let body = format!("NabuCode proxy: {reason}");
            let response = format!(
                "HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = client.write_all(response.as_bytes()).await;
            return;
        }
    };
    let _ = tokio::io::copy_bidirectional(&mut client, &mut remote).await;
}

async fn prepare(client: &mut TcpStream, upstream: Option<&Url>) -> io::Result<TcpStream> {
    let raw = head(client).await?;
    let header = std::str::from_utf8(&raw).map_err(io::Error::other)?;
    let line = header
        .lines()
        .next()
        .ok_or_else(|| io::Error::other("empty proxy request"))?;
    let mut parts = line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| io::Error::other("missing method"))?;
    let target = parts
        .next()
        .ok_or_else(|| io::Error::other("missing target"))?;
    let version = parts
        .next()
        .ok_or_else(|| io::Error::other("missing HTTP version"))?;
    let tunnel = method == "CONNECT";
    let url =
        Url::parse(if tunnel { "http://invalid" } else { target }).map_err(io::Error::other)?;
    let authority = if tunnel {
        Url::parse(&format!("https://{target}")).map_err(io::Error::other)?
    } else {
        url.clone()
    };
    let host = authority
        .host_str()
        .ok_or_else(|| io::Error::other("missing target host"))?
        .trim_matches(['[', ']']);
    let port = authority
        .port_or_known_default()
        .ok_or_else(|| io::Error::other("missing target port"))?;
    let mut remote = connect(host, port, upstream).await?;
    if tunnel {
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
    } else {
        if !matches!(url.scheme(), "http" | "ws") {
            return Err(io::Error::other("HTTPS requests must use CONNECT"));
        }
        let mut path = url.path().to_owned();
        if let Some(query) = url.query() {
            path.push('?');
            path.push_str(query);
        }
        let mut request = format!("{method} {path} {version}\r\n");
        for line in header.lines().skip(1).filter(|line| !line.is_empty()) {
            let name = line.split(':').next().unwrap_or("");
            if !name.eq_ignore_ascii_case("proxy-authorization")
                && !name.eq_ignore_ascii_case("proxy-connection")
                && !name.eq_ignore_ascii_case("connection")
            {
                request.push_str(line);
                request.push_str("\r\n");
            }
        }
        if header.lines().any(|line| {
            line.split(':')
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("upgrade"))
        }) {
            request.push_str("Connection: Upgrade\r\n\r\n");
        } else {
            request.push_str("Connection: close\r\n\r\n");
        }
        remote.write_all(request.as_bytes()).await?;
    }
    Ok(remote)
}

async fn connect(host: &str, port: u16, upstream: Option<&Url>) -> io::Result<TcpStream> {
    if host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    {
        return TcpStream::connect((host, port)).await;
    }
    let proxy = upstream.ok_or_else(|| {
        io::Error::other(
            "no proxy is configured or detected; direct external connections are disabled",
        )
    })?;
    let proxy_host = proxy
        .host_str()
        .ok_or_else(|| io::Error::other("missing proxy host"))?
        .trim_matches(['[', ']']);
    let proxy_port = proxy
        .port_or_known_default()
        .ok_or_else(|| io::Error::other("missing proxy port"))?;
    let mut stream = TcpStream::connect((proxy_host, proxy_port)).await?;
    stream.set_nodelay(true)?;
    match proxy.scheme() {
        "http" => {
            let target = if host.contains(':') {
                format!("[{host}]:{port}")
            } else {
                format!("{host}:{port}")
            };
            let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
            if !proxy.username().is_empty() || proxy.password().is_some() {
                let credentials = base64::engine::general_purpose::STANDARD.encode(format!(
                    "{}:{}",
                    credential(proxy.username())?,
                    credential(proxy.password().unwrap_or(""))?
                ));
                request.push_str(&format!("Proxy-Authorization: Basic {credentials}\r\n"));
            }
            request.push_str("\r\n");
            stream.write_all(request.as_bytes()).await?;
            let response = head(&mut stream).await?;
            if std::str::from_utf8(&response)
                .ok()
                .and_then(|text| text.split_whitespace().nth(1))
                != Some("200")
            {
                return Err(io::Error::other("upstream proxy refused CONNECT"));
            }
        }
        "socks5" | "socks5h" => {
            let auth = !proxy.username().is_empty() || proxy.password().is_some();
            let method = if auth { 2 } else { 0 };
            stream.write_all(&[5, 1, method]).await?;
            let mut reply = [0; 2];
            stream.read_exact(&mut reply).await?;
            if reply != [5, method] {
                return Err(io::Error::other("SOCKS5 authentication method rejected"));
            }
            if auth {
                let user = credential(proxy.username())?;
                let password = credential(proxy.password().unwrap_or(""))?;
                if user.len() > 255 || password.len() > 255 {
                    return Err(io::Error::other("SOCKS5 credentials are too long"));
                }
                let mut login = vec![1, user.len() as u8];
                login.extend_from_slice(user.as_bytes());
                login.push(password.len() as u8);
                login.extend_from_slice(password.as_bytes());
                stream.write_all(&login).await?;
                stream.read_exact(&mut reply).await?;
                if reply != [1, 0] {
                    return Err(io::Error::other("SOCKS5 authentication rejected"));
                }
            }
            if host.len() > 255 {
                return Err(io::Error::other("target hostname is too long"));
            }
            let mut request = vec![5, 1, 0, 3, host.len() as u8];
            request.extend_from_slice(host.as_bytes());
            request.extend_from_slice(&port.to_be_bytes());
            stream.write_all(&request).await?;
            let mut reply = [0; 4];
            stream.read_exact(&mut reply).await?;
            if reply[0] != 5 || reply[1] != 0 {
                return Err(io::Error::other("SOCKS5 proxy refused CONNECT"));
            }
            let count = match reply[3] {
                1 => 4,
                4 => 16,
                3 => stream.read_u8().await? as usize,
                _ => return Err(io::Error::other("invalid SOCKS5 reply")),
            };
            let mut remaining = vec![0; count + 2];
            stream.read_exact(&mut remaining).await?;
        }
        _ => return Err(io::Error::other("unsupported upstream proxy scheme")),
    }
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    async fn client(upstream: Option<String>, request: &[u8]) -> TcpStream {
        let gateway = start(upstream).unwrap();
        let mut client = TcpStream::connect(gateway.trim_start_matches("http://"))
            .await
            .unwrap();
        client.write_all(request).await.unwrap();
        client
    }

    async fn response(mut client: TcpStream) -> String {
        let mut bytes = Vec::new();
        tokio::time::timeout(Duration::from_secs(3), client.read_to_end(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        String::from_utf8(bytes).unwrap()
    }

    #[tokio::test]
    async fn missing_proxy_rejects_external_requests() {
        for request in [
            b"CONNECT upstream.invalid:443 HTTP/1.1\r\nHost: upstream.invalid\r\n\r\n".as_slice(),
            b"GET http://upstream.invalid/path HTTP/1.1\r\nHost: upstream.invalid\r\n\r\n"
                .as_slice(),
        ] {
            let reply = response(client(None, request).await).await;
            assert!(reply.starts_with("HTTP/1.1 502"));
            assert!(reply.contains("direct external connections are disabled"));
        }
    }

    #[tokio::test]
    async fn failed_proxy_does_not_fall_back_to_direct() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let reply = response(
            client(
                Some(proxy),
                b"CONNECT upstream.invalid:443 HTTP/1.1\r\n\r\n",
            )
            .await,
        )
        .await;
        assert!(reply.starts_with("HTTP/1.1 502"));
    }

    #[tokio::test]
    async fn http_connect_forwards_dns_and_streams_without_buffering() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = format!("http://user:p%40ss@{}", listener.local_addr().unwrap());
        let remote = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = String::from_utf8(head(&mut stream).await.unwrap()).unwrap();
            assert!(request.starts_with("CONNECT upstream.invalid:443 HTTP/1.1\r\n"));
            assert!(request.contains("Proxy-Authorization: Basic dXNlcjpwQHNz\r\n"));
            stream
                .write_all(b"HTTP/1.1 200 OK\r\n\r\ndata: first\n\n")
                .await
                .unwrap();
            let mut ack = [0; 3];
            stream.read_exact(&mut ack).await.unwrap();
            assert_eq!(&ack, b"ack");
            stream.write_all(b"data: last\n\n").await.unwrap();
        });
        let mut client = client(
            Some(proxy),
            b"CONNECT upstream.invalid:443 HTTP/1.1\r\n\r\n",
        )
        .await;
        assert!(
            head(&mut client)
                .await
                .unwrap()
                .starts_with(b"HTTP/1.1 200")
        );
        let mut first = [0; 13];
        tokio::time::timeout(Duration::from_secs(3), client.read_exact(&mut first))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&first, b"data: first\n\n");
        client.write_all(b"ack").await.unwrap();
        assert_eq!(response(client).await, "data: last\n\n");
        remote.await.unwrap();
    }

    #[tokio::test]
    async fn http_requests_and_websocket_upgrades_use_the_upstream_tunnel() {
        for websocket in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let proxy = format!("http://{}", listener.local_addr().unwrap());
            let remote = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let tunnel = String::from_utf8(head(&mut stream).await.unwrap()).unwrap();
                assert!(tunnel.starts_with("CONNECT upstream.invalid:80 HTTP/1.1"));
                stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                let request = String::from_utf8(head(&mut stream).await.unwrap()).unwrap();
                assert!(request.starts_with("GET /path?q=yes HTTP/1.1\r\n"));
                assert!(!request.to_ascii_lowercase().contains("proxy-authorization"));
                assert!(request.contains(if websocket {
                    "Connection: Upgrade\r\n"
                } else {
                    "Connection: close\r\n"
                }));
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK")
                    .await
                    .unwrap();
            });
            let upgrade = if websocket {
                "Upgrade: websocket\r\nConnection: Upgrade\r\n"
            } else {
                "Connection: keep-alive\r\n"
            };
            let request = format!(
                "GET http://upstream.invalid/path?q=yes HTTP/1.1\r\nHost: upstream.invalid\r\nProxy-Authorization: secret\r\n{upgrade}\r\n"
            );
            assert!(
                response(client(Some(proxy), request.as_bytes()).await)
                    .await
                    .ends_with("OK")
            );
            remote.await.unwrap();
        }
    }

    #[tokio::test]
    async fn socks_resolves_target_remotely_and_supports_authentication() {
        for auth in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let proxy = format!(
                "socks5://{}{}",
                if auth { "user:p%40ss@" } else { "" },
                listener.local_addr().unwrap()
            );
            let remote = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut greeting = [0; 3];
                stream.read_exact(&mut greeting).await.unwrap();
                assert_eq!(greeting, [5, 1, if auth { 2 } else { 0 }]);
                stream.write_all(&[5, greeting[2]]).await.unwrap();
                if auth {
                    let mut login = [0; 11];
                    stream.read_exact(&mut login).await.unwrap();
                    assert_eq!(&login, b"\x01\x04user\x04p@ss");
                    stream.write_all(&[1, 0]).await.unwrap();
                }
                let mut request = [0; 5];
                stream.read_exact(&mut request).await.unwrap();
                assert_eq!(&request[..4], &[5, 1, 0, 3]);
                let mut target = vec![0; request[4] as usize + 2];
                stream.read_exact(&mut target).await.unwrap();
                assert_eq!(&target[..target.len() - 2], b"upstream.invalid");
                assert_eq!(&target[target.len() - 2..], &443u16.to_be_bytes());
                stream
                    .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 1])
                    .await
                    .unwrap();
                stream.write_all(b"proxied").await.unwrap();
            });
            let mut client = client(
                Some(proxy),
                b"CONNECT upstream.invalid:443 HTTP/1.1\r\n\r\n",
            )
            .await;
            assert!(
                head(&mut client)
                    .await
                    .unwrap()
                    .starts_with(b"HTTP/1.1 200")
            );
            assert_eq!(response(client).await, "proxied");
            remote.await.unwrap();
        }
    }

    #[tokio::test]
    async fn local_ipc_works_without_an_external_proxy() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let remote = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            head(&mut stream).await.unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nlocal")
                .await
                .unwrap();
        });
        let request = format!("GET http://{address}/ HTTP/1.1\r\nHost: {address}\r\n\r\n");
        assert!(
            response(client(None, request.as_bytes()).await)
                .await
                .ends_with("local")
        );
        remote.await.unwrap();
    }
}
