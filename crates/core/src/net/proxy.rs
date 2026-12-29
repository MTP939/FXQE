//! 无 TUN 模式（Android 等）下的 SOCKS5 出站支持。
//! EasyTier --no-tun --socks5 <port> 在本机暴露 SOCKS5，通过它访问虚拟网 10.126.0.0/16。
//! 只有设置了环境变量 FXQE_SOCKS5（形如 127.0.0.1:23456）且目标是公网直连虚拟 IP（10.126.*）时
//! 才走代理；局域网地址、汇聚服务器等仍然直连。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

fn env_proxy() -> Option<String> {
    std::env::var("FXQE_SOCKS5").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// 解析 `host:port`，拆出主机与端口（主机可能是 IPv4 或域名）
fn split_host_port(addr: &str) -> Option<(String, u16)> {
    let addr = addr.trim();
    if let Ok(sa) = addr.parse::<SocketAddr>() {
        return Some((sa.ip().to_string(), sa.port()));
    }
    let (h, p) = addr.rsplit_once(':')?;
    Some((h.trim_matches(['[', ']']).to_string(), p.parse().ok()?))
}

fn is_public_mesh_host(host: &str) -> bool {
    host.starts_with("10.126.")
}

/// 统一的对等节点出站连接：普通地址直连，公网直连地址在设置 FXQE_SOCKS5 时走 SOCKS5。
pub fn connect_peer(addr: &str, timeout_ms: u64) -> std::io::Result<TcpStream> {
    let timeout = Duration::from_millis(timeout_ms.max(500));
    if let (Some(proxy), Some((host, port))) = (env_proxy(), split_host_port(addr)) {
        if is_public_mesh_host(&host) && proxy_host_port(&host, port) != addr.trim() {
            // 防止把代理地址自身再代理
        }
        if is_public_mesh_host(&host) {
            return socks5_connect(&proxy, &host, port, timeout);
        }
    }
    let sock = addr.to_socket_addrs()?.next().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "无法解析地址")
    })?;
    let s = TcpStream::connect_timeout(&sock, timeout)?;
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(timeout)).ok();
    Ok(s)
}

fn proxy_host_port(host: &str, port: u16) -> String {
    format!("{host}:{port}")
}

fn socks5_connect(proxy: &str, host: &str, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    let psock = proxy.to_socket_addrs()?.next().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "无法解析 SOCKS5 代理地址")
    })?;
    let mut s = TcpStream::connect_timeout(&psock, timeout)?;
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(timeout)).ok();
    s.set_nodelay(true).ok();
    // 1) 方法协商：无认证
    s.write_all(&[0x05, 0x01, 0x00])?;
    let mut m = [0u8; 2];
    s.read_exact(&mut m)?;
    if m[0] != 0x05 || m[1] != 0x00 {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "SOCKS5 代理拒绝无认证连接"));
    }
    // 2) CONNECT 请求
    let mut req = vec![0x05, 0x01, 0x00];
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        req.push(0x01);
        req.extend_from_slice(&ip.octets());
    } else if let Ok(ip) = host.parse::<std::net::Ipv6Addr>() {
        req.push(0x04);
        req.extend_from_slice(&ip.octets());
    } else if host.len() <= 255 {
        req.push(0x03);
        req.push(host.len() as u8);
        req.extend_from_slice(host.as_bytes());
    } else {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "目标主机名过长"));
    }
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req)?;
    // 3) 读取响应
    let mut rep = [0u8; 4];
    s.read_exact(&mut rep)?;
    if rep[0] != 0x05 || rep[1] != 0x00 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            format!("SOCKS5 代理连接目标失败（回复码 {}）", rep[1]),
        ));
    }
    let skip = match rep[3] {
        0x01 => 4 + 2,
        0x03 => {
            let mut len = [0u8; 1];
            s.read_exact(&mut len)?;
            len[0] as usize + 2
        }
        0x04 => 16 + 2,
        _ => return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "SOCKS5 响应地址类型非法")),
    };
    let mut junk = vec![0u8; skip];
    s.read_exact(&mut junk)?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok();
    s.set_write_timeout(Some(Duration::from_secs(30))).ok();
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn socks5_connect_public_mesh() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let paddr = l.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut g = [0u8; 3];
            c.read_exact(&mut g).unwrap();
            assert_eq!(g, [5, 1, 0]);
            c.write_all(&[5, 0]).unwrap();
            let mut h = [0u8; 4];
            c.read_exact(&mut h).unwrap();
            assert_eq!(h, [5, 1, 0, 1]);
            let mut rest = [0u8; 6];
            c.read_exact(&mut rest).unwrap();
            assert_eq!(&rest[..4], &[10, 126, 1, 2]);
            assert_eq!(u16::from_be_bytes([rest[4], rest[5]]), 12000);
            c.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).unwrap();
            let mut b = [0u8; 4];
            c.read_exact(&mut b).unwrap();
            c.write_all(&b).unwrap();
        });
        std::env::set_var("FXQE_SOCKS5", paddr.to_string());
        let mut s = connect_peer("10.126.1.2:12000", 3000).unwrap();
        s.write_all(b"ping").unwrap();
        let mut buf = [0u8; 4];
        s.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ping");
        std::env::remove_var("FXQE_SOCKS5");
        srv.join().unwrap();
    }
}
