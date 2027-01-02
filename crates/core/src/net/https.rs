//! 进程内 HTTP(S) 客户端：更新的「下载/取清单」用它，不再依赖系统 curl / wget / PowerShell。
//!
//! 只做自更新需要的最小集合：GET、跟随 3xx、chunked 与 Content-Length 两种响应体、
//! 写文件或读进内存。TLS 用 rustls + 编译进程序的内置根证书（webpki-roots），
//! 因此在 Windows PE、精简系统、Wine 里也能直接联网，不需要外部命令行工具。

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Parsed {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(url: &str) -> Result<Parsed, String> {
    let (https, rest) = if let Some(x) = url.strip_prefix("https://") {
        (true, x)
    } else if let Some(x) = url.strip_prefix("http://") {
        (false, x)
    } else {
        return Err("只支持 http/https 地址".into());
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    if hostport.is_empty() {
        return Err("地址缺少主机名".into());
    }
    let (host, port) = if hostport.starts_with('[') {
        let end = hostport.find(']').ok_or("IPv6 地址格式错误")?;
        let h = hostport[..=end].to_string();
        let p = match hostport[end + 1..].strip_prefix(':') {
            Some(p) => p.parse().map_err(|_| "端口错误")?,
            None => if https { 443 } else { 80 },
        };
        (h, p)
    } else if let Some((h, p)) = hostport.rsplit_once(':') {
        (h.to_string(), p.parse().map_err(|_| "端口错误")?)
    } else {
        (hostport.to_string(), if https { 443 } else { 80 })
    };
    Ok(Parsed { https, host, port, path })
}

enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(buf),
            Conn::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(buf),
            Conn::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

fn connect(p: &Parsed) -> Result<Conn, String> {
    let addr = if p.host.contains(':') {
        format!("[{}]:{}", p.host.trim_matches(['[', ']']), p.port)
    } else {
        format!("{}:{}", p.host, p.port)
    };
    let sock_addr = addr
        .to_socket_addrs()
        .map_err(|e| format!("解析 {addr} 失败：{e}"))?
        .next()
        .ok_or_else(|| format!("解析 {addr} 无结果"))?;
    let tcp = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(15))
        .map_err(|e| format!("连接 {addr} 失败：{e}"))?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(60)));
    let _ = tcp.set_nodelay(true);
    if !p.https {
        return Ok(Conn::Plain(tcp));
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // 再并入操作系统证书库（Windows 的 ROOT 存储 / Linux 的 /etc/ssl/certs）：
    // 企业代理、校园网关、杀软做 TLS 检查时会换成自己的根证书，只认 Mozilla 根会报 UnknownIssuer
    #[cfg(not(windows))]
    {
        let native = rustls_native_certs::load_native_certs();
        for c in native.certs {
            let _ = roots.add(c);
        }
    }
    let cfg = rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
    let sn = rustls::pki_types::ServerName::try_from(p.host.trim_matches(['[', ']']).to_string())
        .map_err(|_| "TLS 主机名无效".to_string())?;
    let conn = rustls::ClientConnection::new(Arc::new(cfg), sn).map_err(|e| format!("TLS 初始化失败：{e}"))?;
    Ok(Conn::Tls(Box::new(rustls::StreamOwned::new(conn, tcp))))
}

fn request_head(p: &Parsed, ua: &str) -> String {
    format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        p.path, p.host, ua
    )
}

/// 相对 Location → 绝对地址
fn absolutize(base: &Parsed, loc: &str) -> String {
    let loc = loc.trim();
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return loc.to_string();
    }
    let scheme = if base.https { "https" } else { "http" };
    let hostport = if (base.https && base.port == 443) || (!base.https && base.port == 80) {
        base.host.clone()
    } else {
        format!("{}:{}", base.host, base.port)
    };
    if loc.starts_with('/') {
        format!("{scheme}://{hostport}{loc}")
    } else {
        // 同一目录下的相对路径
        let dir = match base.path.rfind('/') {
            Some(i) => &base.path[..=i],
            None => "/",
        };
        format!("{scheme}://{hostport}{dir}{loc}")
    }
}

struct Head {
    status: u16,
    location: Option<String>,
    chunked: bool,
    length: Option<u64>,
}

fn read_head<R: BufRead>(r: &mut R) -> Result<Head, String> {
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| format!("读取响应失败：{e}"))?;
    let status: u16 = line
        .split_whitespace()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .ok_or_else(|| format!("无法解析 HTTP 状态行：{}", line.trim()))?;
    let mut h = Head { status, location: None, chunked: false, length: None };
    loop {
        let mut l = String::new();
        let n = r.read_line(&mut l).map_err(|e| format!("读取响应头失败：{e}"))?;
        if n == 0 {
            break;
        }
        let t = l.trim_end_matches(['\r', '\n']);
        if t.is_empty() {
            break;
        }
        if let Some((k, v)) = t.split_once(':') {
            let v = v.trim();
            if k.eq_ignore_ascii_case("location") {
                h.location = Some(v.to_string());
            } else if k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked") {
                h.chunked = true;
            } else if k.eq_ignore_ascii_case("content-length") {
                h.length = v.parse().ok();
            }
        }
    }
    Ok(h)
}

/// 把（可能 chunked 的）响应体写进 sink
fn copy_body<R: BufRead>(r: &mut R, h: &Head, sink: &mut dyn Write, limit: Option<u64>) -> Result<u64, String> {
    let mut total = 0u64;
    if h.chunked {
        loop {
            let mut sz_line = String::new();
            if r.read_line(&mut sz_line).map_err(|e| e.to_string())? == 0 {
                break;
            }
            let sz = usize::from_str_radix(sz_line.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
            if sz == 0 {
                break;
            }
            let mut buf = vec![0u8; sz.min(1 << 20)];
            let mut left = sz;
            while left > 0 {
                let want = left.min(buf.len());
                let n = r.read(&mut buf[..want]).map_err(|e| format!("读取数据失败：{e}"))?;
                if n == 0 {
                    return Err("响应体提前结束".into());
                }
                sink.write_all(&buf[..n]).map_err(|e| format!("写入失败：{e}"))?;
                left -= n;
                total += n as u64;
                if let Some(l) = limit {
                    if total > l {
                        return Ok(total);
                    }
                }
            }
            let mut crlf = String::new();
            let _ = r.read_line(&mut crlf);
        }
    } else if let Some(len) = h.length {
        let mut left = len;
        let mut buf = vec![0u8; 64 * 1024];
        while left > 0 {
            let want = (left as usize).min(buf.len());
            let n = r.read(&mut buf[..want]).map_err(|e| format!("读取数据失败：{e}"))?;
            if n == 0 {
                break;
            }
            let take = match limit {
                Some(l) if total + n as u64 > l => (l - total) as usize,
                _ => n,
            };
            sink.write_all(&buf[..take]).map_err(|e| format!("写入失败：{e}"))?;
            total += take as u64;
            left -= n as u64;
            if let Some(l) = limit {
                if total >= l {
                    break;
                }
            }
        }
    } else {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = r.read(&mut buf).map_err(|e| format!("读取数据失败：{e}"))?;
            if n == 0 {
                break;
            }
            let take = match limit {
                Some(l) if total + n as u64 > l => (l - total) as usize,
                _ => n,
            };
            sink.write_all(&buf[..take]).map_err(|e| format!("写入失败：{e}"))?;
            total += take as u64;
            if let Some(l) = limit {
                if total >= l {
                    break;
                }
            }
        }
    }
    Ok(total)
}

pub struct Got {
    pub final_url: String,
    pub status: u16,
    pub bytes: u64,
    pub elapsed_ms: u64,
}

/// GET 一个地址：`dest=None` 时读进内存（`limit` 限制最大字节），否则流式写文件。
/// 自动跟随最多 6 次重定向；只有 2xx 才算成功。
pub fn get(url: &str, dest: Option<&Path>, limit: Option<u64>, ua: &str) -> Result<(Got, Vec<u8>), String> {
    let started = Instant::now();
    let mut cur = url.trim().to_string();
    let mut mem: Vec<u8> = Vec::new();
    for _hop in 0..7 {
        let p = parse_url(&cur)?;
        let conn = connect(&p)?;
        let mut w = conn;
        w.write_all(request_head(&p, ua).as_bytes()).map_err(|e| format!("发送请求失败：{e}"))?;
        w.flush().ok();
        let mut r = BufReader::new(w);
        let h = read_head(&mut r)?;
        if (300..400).contains(&h.status) {
            let loc = h.location.clone().ok_or_else(|| format!("HTTP {} 但缺少 Location", h.status))?;
            cur = absolutize(&p, &loc);
            continue;
        }
        if !(200..300).contains(&h.status) {
            return Err(format!("HTTP {}（{cur}）", h.status));
        }
        let bytes = match dest {
            Some(path) => {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let mut f = File::create(path).map_err(|e| format!("创建文件失败：{e}"))?;
                let n = copy_body(&mut r, &h, &mut f, limit)?;
                f.flush().ok();
                n
            }
            None => {
                let mut sink: Vec<u8> = Vec::new();
                let n = copy_body(&mut r, &h, &mut sink, limit)?;
                mem = sink;
                n
            }
        };
        return Ok((
            Got { final_url: cur.clone(), status: h.status, bytes, elapsed_ms: started.elapsed().as_millis() as u64 },
            mem,
        ));
    }
    Err("重定向次数过多".into())
}

/// 取一段文本（更新清单、JSON 之类），最大 8 MB
pub fn get_text(url: &str, ua: &str) -> Result<String, String> {
    let (_g, body) = get(url, None, Some(8 << 20), ua)?;
    String::from_utf8(body).map_err(|_| "返回内容不是 UTF-8 文本".to_string())
}

/// 下载到文件，返回最终落地的地址（经过重定向后）
pub fn download(url: &str, dest: &Path, ua: &str) -> Result<Got, String> {
    let (g, _) = get(url, Some(dest), None, ua)?;
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::net::TcpListener;

    /// 起一个只回一次的迷你 HTTP 服务，返回端口
    fn dummy(resp: &'static [u8], times: usize) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for _ in 0..times {
                if let Ok((mut s, _)) = l.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf);
                    let _ = s.write_all(resp);
                    let _ = s.flush();
                }
            }
        });
        port
    }

    #[test]
    fn http_get_plain_body() {
        let port = dummy(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello", 1);
        let url = format!("http://127.0.0.1:{port}/x.txt");
        assert_eq!(get_text(&url, "FXQE-Test").unwrap(), "hello");
    }

    #[test]
    fn http_get_follows_redirect() {
        let target = dummy(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc", 1);
        let resp = format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{target}/final\r\nContent-Length: 0\r\n\r\n");
        let leak: &'static [u8] = Box::leak(resp.into_bytes().into_boxed_slice());
        let first = dummy(leak, 1);
        let url = format!("http://127.0.0.1:{first}/go");
        let (g, body) = get(&url, None, None, "FXQE-Test").unwrap();
        assert_eq!(g.status, 200);
        assert_eq!(body, b"abc");
        assert!(g.final_url.ends_with("/final"));
    }

    #[test]
    fn http_get_decodes_chunked() {
        let port = dummy(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n3\r\nabc\r\n0\r\n\r\n", 1);
        let url = format!("http://127.0.0.1:{port}/c");
        assert_eq!(get_text(&url, "FXQE-Test").unwrap(), "helloabc");
    }

    #[test]
    fn relative_location_made_absolute() {
        let base = Parsed { https: true, host: "a.com".into(), port: 443, path: "/x/y.json".into() };
        assert_eq!(absolutize(&base, "/z"), "https://a.com/z");
        assert_eq!(absolutize(&base, "w"), "https://a.com/x/w");
        assert_eq!(absolutize(&base, "http://b.com/q"), "http://b.com/q");
    }
}
