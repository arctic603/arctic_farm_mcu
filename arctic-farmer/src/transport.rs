//! 传输层：把「字节从哪来 / 往哪去」和 UI 隔开。
//!
//! 四种：
//! - `File`：读一个抓好的 SLIP 字节流文件，一次性喂给 [`Session`]（回放）
//! - `Tcp`：连 ESP32-C3 的透传端口，非阻塞读（实时）
//! - `Serial`：串口（USB-TTL 飞线接 USART2，或以后的 USB CDC 虚拟串口）
//! - `Zlg`：ZLG USBCAN-II（`ControlCAN.dll` 直连 CAN 总线）——
//!   这一路**没有 SLIP / link 层**，上行是 CAN 帧（走 `Session::feed_can`），
//!   下行是 `VCI_Transmit`，见 [`crate::zlgcan`]。
//!
//! ⚠️ 别把 **USART2（921600）** 当成 PC 口：它是 STM32 ↔ ESP32 的**内部**串口，
//! PC 直连板子走的是 Type-C → U10 → STM32 USB（PA11/PA12，CDC），
//! 而 `vci-fw` 目前**没有实现 USB CDC**。所以 PC 侧现在能连的只有：
//! 1. 文件回放（离线）；
//! 2. TCP（ESP32 WiFi 固件，需先烧 ESP32）；
//! 3. USB-TTL 飞线接 USART2（921600）——抓包 / 注入；
//! 4. ZLG USBCAN-II（板子还没到货时的替代硬件）。
//!
//! `Transport` 只负责「字节进 / 字节出」，协议状态机在 [`Session`]。
//! 以后加 BLE 桥只需要再写一个枚举分支，UI 一行不用改。
//!
//! [`Session`]: vci_bridge::Session

use std::fs;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use serialport::SerialPort;
use vci_core::can::CanFrame;

use crate::zlgcan::ZlgCan;

/// 数据源 / 数据去向。
pub enum Transport {
    /// 回放一个抓包文件。
    ///
    /// `pos` 是已经喂出去的位置；喂完就停（`read` 返回 0）。
    File {
        /// 整个文件的字节。
        data: Vec<u8>,
        /// 下一次要读的偏移。
        pos: usize,
    },
    /// 实时 TCP 连接（ESP32 透传）。
    Tcp {
        /// 非阻塞套接字。
        stream: TcpStream,
    },
    /// 串口（921600 8N1）。
    Serial {
        /// `serialport` 的串口对象（读超时 5 ms）。
        port: Box<dyn SerialPort>,
    },
    /// ZLG USBCAN-II：经 `ControlCAN.dll` 直连 CAN 总线（无 SLIP / link 层）。
    Zlg {
        /// 已打开的设备（双通道）。
        dev: ZlgCan,
    },
}

impl Transport {
    /// 打开一个回放文件。
    ///
    /// 整个文件读进内存：抓包文件通常几十 KB ~ 几 MB，够用。
    pub fn file(path: &str) -> io::Result<Self> {
        let data = fs::read(path)?;
        Ok(Transport::File { data, pos: 0 })
    }

    /// 连一个 TCP 端点。
    ///
    /// 设成非阻塞：UI 线程每帧 poll 一次，绝不因为对端没数据而卡住界面。
    pub fn tcp(addr: &str) -> io::Result<Self> {
        let stream = TcpStream::connect(addr)?;
        stream.set_nonblocking(true)?;
        // 小帧场景下关掉 Nagle：命令发出去立刻走，不用等凑包。
        stream.set_nodelay(true)?;
        Ok(Transport::Tcp { stream })
    }

    /// 打开一个串口（921600 8N1，读超时 5 ms）。
    pub fn serial(port_name: &str, baud: u32) -> io::Result<Self> {
        let port = serialport::new(port_name, baud)
            .timeout(Duration::from_millis(5))
            .open()
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
        Ok(Transport::Serial { port })
    }

    /// 是不是回放模式（回放不能发命令）。
    pub fn is_replay(&self) -> bool {
        matches!(self, Transport::File { .. })
    }

    /// 打开 ZLG USBCAN-II（`bps` = [CAN1, CAN2]）。
    pub fn zlg(bps: [u32; 2]) -> Result<Self, String> {
        let dev = ZlgCan::open(bps)?;
        Ok(Transport::Zlg { dev })
    }

    /// 是不是 ZLG USBCAN-II 数据源（决定 `poll` 走 CAN 帧分支还是字节流分支）。
    pub fn is_zlg(&self) -> bool {
        matches!(self, Transport::Zlg { .. })
    }

    /// 板卡信息（只有 ZLG 有）。
    pub fn zlg_info(&self) -> Option<&str> {
        match self {
            Transport::Zlg { dev } => Some(dev.info()),
            _ => None,
        }
    }

    /// ZLG：取走已到达的 CAN 帧（非 ZLG 返回空）。
    pub fn zlg_poll(&mut self) -> Vec<(u8, CanFrame)> {
        match self {
            Transport::Zlg { dev } => dev.receive(),
            _ => Vec::new(),
        }
    }

    /// ZLG：发一帧 CAN。
    pub fn zlg_send(&mut self, bus: u8, frame: &CanFrame) -> io::Result<()> {
        match self {
            Transport::Zlg { dev } => dev
                .transmit(bus, frame)
                .map_err(|e| io::Error::new(io::ErrorKind::Other, e)),
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "当前数据源不是 USBCAN-II",
            )),
        }
    }

    /// ZLG：改某通道波特率。
    pub fn zlg_set_bitrate(&mut self, bus: u8, bps: u32) -> io::Result<()> {
        match self {
            Transport::Zlg { dev } => dev
                .set_bitrate(bus, bps)
                .map_err(|e| io::Error::new(io::ErrorKind::Other, e)),
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "当前数据源不是 USBCAN-II",
            )),
        }
    }

    /// 读一批字节。
    ///
    /// 返回 `0` 表示「暂时没有数据」（TCP 非阻塞 / 串口超时）或「已经读完」（文件）。
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Transport::File { data, pos } => {
                let n = (data.len() - *pos).min(buf.len());
                if n == 0 {
                    return Ok(0);
                }
                buf[..n].copy_from_slice(&data[*pos..*pos + n]);
                *pos += n;
                Ok(n)
            }
            Transport::Tcp { stream } => match stream.read(buf) {
                Ok(n) => Ok(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(0),
                Err(e) => Err(e),
            },
            Transport::Serial { port } => match port.read(buf) {
                Ok(n) => Ok(n),
                // 读超时 = 这段时间没数据，不是错误
                Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(0),
                Err(e) => Err(e),
            },
            // ZLG 不走字节流：`poll` 已按 `is_zlg()` 分流到 `zlg_poll()`
            Transport::Zlg { .. } => Ok(0),
        }
    }

    /// 写一段字节（回放模式不能写）。
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Transport::File { .. } => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "回放模式不能发送命令",
            )),
            Transport::Tcp { stream } => {
                // 非阻塞 socket 上 write_all 可能返回 WouldBlock。
                // 小命令帧（< 80 字节）不会填满发送缓冲，直接写就行。
                stream.write_all(bytes)
            }
            Transport::Serial { port } => port.write_all(bytes),
            Transport::Zlg { .. } => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "USBCAN-II 请走 zlg_send（无 link 协议层）",
            )),
        }
    }
}

/// 列出本机可用串口（枚举失败返回空列表，不报错）。
pub fn list_ports() -> Vec<String> {
    serialport::available_ports()
        .map(|list| list.into_iter().map(|p| p.port_name).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn file_reads_to_eof() {
        let mut t = Transport::File {
            data: vec![1, 2, 3, 4, 5],
            pos: 0,
        };
        let mut buf = [0u8; 2];

        assert_eq!(t.read(&mut buf).unwrap(), 2);
        assert_eq!(&buf[..2], &[1, 2]);

        assert_eq!(t.read(&mut buf).unwrap(), 2);
        assert_eq!(&buf[..2], &[3, 4]);

        assert_eq!(t.read(&mut buf).unwrap(), 1);
        assert_eq!(buf[0], 5);

        // 读完之后返回 0（EOF）
        assert_eq!(t.read(&mut buf).unwrap(), 0);
        // 再读还是 0，不会 panic
        assert_eq!(t.read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn file_write_is_rejected() {
        let mut t = Transport::File {
            data: vec![],
            pos: 0,
        };
        let e = t.write(&[1, 2, 3]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn replay_flag_is_true_for_file() {
        let t = Transport::File {
            data: vec![],
            pos: 0,
        };
        assert!(t.is_replay());
    }
}
