use std::mem::offset_of;
use std::net::{Ipv4Addr, Ipv6Addr};

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP_STATE_CLOSED, MIB_TCP_STATE_CLOSE_WAIT,
    MIB_TCP_STATE_CLOSING, MIB_TCP_STATE_DELETE_TCB, MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_FIN_WAIT1,
    MIB_TCP_STATE_FIN_WAIT2, MIB_TCP_STATE_LAST_ACK, MIB_TCP_STATE_LISTEN, MIB_TCP_STATE_SYN_RCVD,
    MIB_TCP_STATE_SYN_SENT, MIB_TCP_STATE_TIME_WAIT, MIB_TCP6ROW_OWNER_PID,
    MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_LH, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    MIB_UDP6ROW_OWNER_PID, MIB_UDP6TABLE_OWNER_PID, MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID,
    SetTcpEntry, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{ADDRESS_FAMILY, AF_INET, AF_INET6};

use crate::config::{AppError, AppResult, PROTOCOL_TCP, PROTOCOL_UDP, STATUS_LISTEN, STATUS_UDP_BOUND};

#[derive(Debug, Clone)]
pub struct RawSocketEntry {
    pub protocol: &'static str,
    pub ip_version: &'static str,
    pub local_ip: String,
    pub local_port: u16,
    pub remote_ip: String,
    pub remote_port: Option<u16>,
    pub status: &'static str,
    pub is_listening: bool,
    pub pid: Option<u32>,
}

fn tcp_state_name(state: u32) -> &'static str {
    if state == MIB_TCP_STATE_CLOSED.0 as u32 {
        "CLOSED"
    } else if state == MIB_TCP_STATE_LISTEN.0 as u32 {
        STATUS_LISTEN
    } else if state == MIB_TCP_STATE_SYN_SENT.0 as u32 {
        "SYN_SENT"
    } else if state == MIB_TCP_STATE_SYN_RCVD.0 as u32 {
        "SYN_RECV"
    } else if state == MIB_TCP_STATE_ESTAB.0 as u32 {
        "ESTABLISHED"
    } else if state == MIB_TCP_STATE_FIN_WAIT1.0 as u32 {
        "FIN_WAIT1"
    } else if state == MIB_TCP_STATE_FIN_WAIT2.0 as u32 {
        "FIN_WAIT2"
    } else if state == MIB_TCP_STATE_CLOSE_WAIT.0 as u32 {
        "CLOSE_WAIT"
    } else if state == MIB_TCP_STATE_CLOSING.0 as u32 {
        "CLOSING"
    } else if state == MIB_TCP_STATE_LAST_ACK.0 as u32 {
        "LAST_ACK"
    } else if state == MIB_TCP_STATE_TIME_WAIT.0 as u32 {
        "TIME_WAIT"
    } else if state == MIB_TCP_STATE_DELETE_TCB.0 as u32 {
        "DELETE_TCB"
    } else {
        "UNKNOWN"
    }
}

fn query_tcp_table(family: ADDRESS_FAMILY) -> AppResult<Vec<u8>> {
    let mut buf = vec![0u8; 64 * 1024];
    for _ in 0..8 {
        let mut size = buf.len() as u32;
        // SAFETY: buf is writable for `size` bytes.
        let status = unsafe {
            GetExtendedTcpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                false,
                family.0 as u32,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER.0 {
            buf.resize((size as usize).max(buf.len() * 2), 0);
            continue;
        }
        if status != 0 {
            return Err(AppError::internal(format!(
                "GetExtendedTcpTable 调用失败 (Win32={status})"
            )));
        }
        buf.truncate(size as usize);
        return Ok(buf);
    }
    Err(AppError::internal("TCP 套接字表缓冲区扩容超过重试上限"))
}

fn query_udp_table(family: ADDRESS_FAMILY) -> AppResult<Vec<u8>> {
    let mut buf = vec![0u8; 32 * 1024];
    for _ in 0..8 {
        let mut size = buf.len() as u32;
        // SAFETY: buf is writable for `size` bytes.
        let status = unsafe {
            GetExtendedUdpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                false,
                family.0 as u32,
                UDP_TABLE_OWNER_PID,
                0,
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER.0 {
            buf.resize((size as usize).max(buf.len() * 2), 0);
            continue;
        }
        if status != 0 {
            return Err(AppError::internal(format!(
                "GetExtendedUdpTable 调用失败 (Win32={status})"
            )));
        }
        buf.truncate(size as usize);
        return Ok(buf);
    }
    Err(AppError::internal("UDP 套接字表缓冲区扩容超过重试上限"))
}

fn append_tcp_v4(out: &mut Vec<RawSocketEntry>) -> AppResult<()> {
    let buf = query_tcp_table(AF_INET)?;
    let Some(hdr) = buf.get(..4) else {
        return Ok(());
    };
    let count = u32::from_ne_bytes(hdr.try_into().unwrap()) as usize;
    let offset = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    let row_size = size_of::<MIB_TCPROW_OWNER_PID>();
    let Some(end) = count.checked_mul(row_size).and_then(|n| offset.checked_add(n)) else {
        return Ok(());
    };
    let Some(rows) = buf.get(offset..end) else {
        return Ok(());
    };
    for chunk in rows.chunks_exact(row_size) {
        // SAFETY: chunk matches MIB_TCPROW_OWNER_PID size; read_unaligned avoids alignment UB.
        let row = unsafe { chunk.as_ptr().cast::<MIB_TCPROW_OWNER_PID>().read_unaligned() };
        let local_port = u16::from_be(row.dwLocalPort as u16);
        let remote_port_raw = u16::from_be(row.dwRemotePort as u16);
        let state = tcp_state_name(row.dwState);
        let is_listening = row.dwState == MIB_TCP_STATE_LISTEN.0 as u32;
        let remote_ip = if is_listening {
            String::new()
        } else {
            Ipv4Addr::from(row.dwRemoteAddr.to_ne_bytes()).to_string()
        };
        let remote_port = if is_listening || remote_port_raw == 0 {
            None
        } else {
            Some(remote_port_raw)
        };
        let pid = (row.dwOwningPid > 0).then_some(row.dwOwningPid);
        out.push(RawSocketEntry {
            protocol: PROTOCOL_TCP,
            ip_version: "IPv4",
            local_ip: Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).to_string(),
            local_port,
            remote_ip,
            remote_port,
            status: state,
            is_listening,
            pid,
        });
    }
    Ok(())
}

fn append_tcp_v6(out: &mut Vec<RawSocketEntry>) -> AppResult<()> {
    let buf = query_tcp_table(AF_INET6)?;
    let Some(hdr) = buf.get(..4) else {
        return Ok(());
    };
    let count = u32::from_ne_bytes(hdr.try_into().unwrap()) as usize;
    let offset = offset_of!(MIB_TCP6TABLE_OWNER_PID, table);
    let row_size = size_of::<MIB_TCP6ROW_OWNER_PID>();
    let Some(end) = count.checked_mul(row_size).and_then(|n| offset.checked_add(n)) else {
        return Ok(());
    };
    let Some(rows) = buf.get(offset..end) else {
        return Ok(());
    };
    for chunk in rows.chunks_exact(row_size) {
        // SAFETY: chunk matches MIB_TCP6ROW_OWNER_PID size.
        let row = unsafe { chunk.as_ptr().cast::<MIB_TCP6ROW_OWNER_PID>().read_unaligned() };
        let local_port = u16::from_be(row.dwLocalPort as u16);
        let remote_port_raw = u16::from_be(row.dwRemotePort as u16);
        let state = tcp_state_name(row.dwState);
        let is_listening = row.dwState == MIB_TCP_STATE_LISTEN.0 as u32;
        let remote_ip = if is_listening {
            String::new()
        } else {
            Ipv6Addr::from(row.ucRemoteAddr).to_string()
        };
        let remote_port = if is_listening || remote_port_raw == 0 {
            None
        } else {
            Some(remote_port_raw)
        };
        let pid = (row.dwOwningPid > 0).then_some(row.dwOwningPid);
        out.push(RawSocketEntry {
            protocol: PROTOCOL_TCP,
            ip_version: "IPv6",
            local_ip: Ipv6Addr::from(row.ucLocalAddr).to_string(),
            local_port,
            remote_ip,
            remote_port,
            status: state,
            is_listening,
            pid,
        });
    }
    Ok(())
}

fn append_udp_v4(out: &mut Vec<RawSocketEntry>) -> AppResult<()> {
    let buf = query_udp_table(AF_INET)?;
    let Some(hdr) = buf.get(..4) else {
        return Ok(());
    };
    let count = u32::from_ne_bytes(hdr.try_into().unwrap()) as usize;
    let offset = offset_of!(MIB_UDPTABLE_OWNER_PID, table);
    let row_size = size_of::<MIB_UDPROW_OWNER_PID>();
    let Some(end) = count.checked_mul(row_size).and_then(|n| offset.checked_add(n)) else {
        return Ok(());
    };
    let Some(rows) = buf.get(offset..end) else {
        return Ok(());
    };
    for chunk in rows.chunks_exact(row_size) {
        // SAFETY: chunk matches MIB_UDPROW_OWNER_PID size.
        let row = unsafe { chunk.as_ptr().cast::<MIB_UDPROW_OWNER_PID>().read_unaligned() };
        let pid = (row.dwOwningPid > 0).then_some(row.dwOwningPid);
        out.push(RawSocketEntry {
            protocol: PROTOCOL_UDP,
            ip_version: "IPv4",
            local_ip: Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).to_string(),
            local_port: u16::from_be(row.dwLocalPort as u16),
            remote_ip: String::new(),
            remote_port: None,
            status: STATUS_UDP_BOUND,
            is_listening: true,
            pid,
        });
    }
    Ok(())
}

fn append_udp_v6(out: &mut Vec<RawSocketEntry>) -> AppResult<()> {
    let buf = query_udp_table(AF_INET6)?;
    let Some(hdr) = buf.get(..4) else {
        return Ok(());
    };
    let count = u32::from_ne_bytes(hdr.try_into().unwrap()) as usize;
    let offset = offset_of!(MIB_UDP6TABLE_OWNER_PID, table);
    let row_size = size_of::<MIB_UDP6ROW_OWNER_PID>();
    let Some(end) = count.checked_mul(row_size).and_then(|n| offset.checked_add(n)) else {
        return Ok(());
    };
    let Some(rows) = buf.get(offset..end) else {
        return Ok(());
    };
    for chunk in rows.chunks_exact(row_size) {
        // SAFETY: chunk matches MIB_UDP6ROW_OWNER_PID size.
        let row = unsafe { chunk.as_ptr().cast::<MIB_UDP6ROW_OWNER_PID>().read_unaligned() };
        let pid = (row.dwOwningPid > 0).then_some(row.dwOwningPid);
        out.push(RawSocketEntry {
            protocol: PROTOCOL_UDP,
            ip_version: "IPv6",
            local_ip: Ipv6Addr::from(row.ucLocalAddr).to_string(),
            local_port: u16::from_be(row.dwLocalPort as u16),
            remote_ip: String::new(),
            remote_port: None,
            status: STATUS_UDP_BOUND,
            is_listening: true,
            pid,
        });
    }
    Ok(())
}

/// 枚举本机 IPv4 TCP + UDP 全部套接字表
pub fn list_ipv4_inet_sockets() -> AppResult<Vec<RawSocketEntry>> {
    let mut out = Vec::with_capacity(256);
    append_tcp_v4(&mut out)?;
    append_udp_v4(&mut out)?;
    Ok(out)
}

/// 枚举本机 IPv4 + IPv6 TCP/UDP 全部套接字表（供项目与脚本运行态端口探测使用）
pub fn list_all_inet_sockets() -> AppResult<Vec<RawSocketEntry>> {
    let mut out = Vec::with_capacity(384);
    append_tcp_v4(&mut out)?;
    let _ = append_tcp_v6(&mut out);
    append_udp_v4(&mut out)?;
    let _ = append_udp_v6(&mut out);
    Ok(out)
}

/// 调用 `SetTcpEntry` 在不终止宿主进程的前提下直接断开单条已建立的 IPv4 TCP 连接
pub fn close_tcp_v4_connection(
    local_ip: &str,
    local_port: u16,
    remote_ip: &str,
    remote_port: u16,
) -> Result<(), (bool, String)> {
    let lip: Ipv4Addr = local_ip
        .trim()
        .parse()
        .map_err(|_| (false, format!("无效的本地 IPv4 地址: {local_ip}")))?;
    let rip: Ipv4Addr = remote_ip
        .trim()
        .parse()
        .map_err(|_| (false, format!("无效的远端 IPv4 地址: {remote_ip}")))?;

    let mut row = MIB_TCPROW_LH::default();
    row.Anonymous.dwState = MIB_TCP_STATE_DELETE_TCB.0 as u32;
    row.dwLocalAddr = u32::from_ne_bytes(lip.octets());
    row.dwLocalPort = (local_port.to_be()) as u32;
    row.dwRemoteAddr = u32::from_ne_bytes(rip.octets());
    row.dwRemotePort = (remote_port.to_be()) as u32;

    // SAFETY: row is initialized with MIB_TCP_STATE_DELETE_TCB and valid network-order endpoints.
    let status = unsafe { SetTcpEntry(&row) };
    if status == 0 {
        Ok(())
    } else if status == ERROR_ACCESS_DENIED.0 {
        Err((true, "权限不足，请以管理员身份运行软件后重试".to_owned()))
    } else {
        Err((
            false,
            format!("断开 TCP 连接失败 (Win32={status})，连接可能已自动关闭"),
        ))
    }
}
