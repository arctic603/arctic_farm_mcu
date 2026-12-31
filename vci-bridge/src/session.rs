//! 会话：一个连接（BLE / 串口 / 回放）对应一个 `Session`。
//!
//! 数据面 `feed` 与控制面 `build_command` 都是**同步纯函数**：
//! 不建线程、不碰 IO，调用方（Dart 回调 / 桌面读循环 / 测试回放）驱动。

use crate::command::{build_bytes, check_can, BridgeError, Command};
use crate::event::{AckOutcome, DecodeDiag, Event, LinkStats};
use vci_core::can::CanFrame;
use vci_core::isotp;
use vci_core::j1939::{self, TpOutcome};
use vci_core::link::{self, Ack};
use vci_core::slip;

/// 会话状态。
///
/// 一个实例对应一条到 VCI 的字节流连接。断线重连 = 新建一个。
pub struct Session {
    /// SLIP 字节流状态机（帧边界的唯一裁决者）。
    slip: slip::Decoder,
    /// 下行帧计数器（每次 build_command 自增）。
    tx_seq: u16,
    /// link 层健康统计。
    stats: LinkStats,
    /// J1939 TP 重组机（一次一个会话，与固件同取舍）。
    tp: j1939::TpReceiver,
    /// TP 会话的目标 PGN（`TpReceiver` 未暴露 getter，在 `Started` 时记下）。
    tp_last_pgn: u32,
    /// ISO-TP 重组机（UDS 应答用）。
    isotp: isotp::Reassembler,
    /// 协议栈自动产生、待发到总线上的帧（目前只有 ISO-TP 流控）。
    auto_tx: Vec<CanFrame>,
}

impl Session {
    /// 新建会话。
    pub fn new() -> Self {
        Self {
            slip: slip::Decoder::new(),
            tx_seq: 0,
            stats: LinkStats::default(),
            tp: j1939::TpReceiver::new(),
            tp_last_pgn: 0,
            isotp: isotp::Reassembler::new(),
            auto_tx: Vec::new(),
        }
    }

    /// 当前链路健康快照。
    pub fn stats(&self) -> LinkStats {
        self.stats
    }

    // ---------------- 数据面 ----------------

    /// 喂入任意长度的字节块，返回本次新产生的事件。
    ///
    /// **BLE 特别注意**：一次通知可能是半帧、一帧或几帧，
    /// 这里逐字节推进 SLIP 状态机，调用方不需要关心边界。
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        let mut events = Vec::new();
        for &b in bytes {
            let closed = self.slip.push(b);
            if closed.is_none() {
                // SLIP 的错误计数（坏转义 / 溢出）在 push 内部自增，
                // 这里检测增量并上报一次。
                if self.slip.errors as u64 > self.stats.slip_errors {
                    self.stats.slip_errors = self.slip.errors as u64;
                    events.push(Event::DecodeErr(DecodeDiag::SlipOverflow));
                }
                continue;
            }
            // 一帧闭合：交给 link 层。
            // 拷贝出一份（slip::frame() 的生命周期只到下一次 push）
            let frame = self.slip.frame().to_vec();
            self.handle_link_frame(&frame, &mut events);
        }
        events
    }

    /// 处理一个 SLIP 解出的候选帧。
    fn handle_link_frame(&mut self, frame: &[u8], events: &mut Vec<Event>) {
        let Some((hdr, payload)) = link::parse(frame) else {
            self.stats.crc_errors += 1;
            events.push(Event::DecodeErr(DecodeDiag::BadFrame { len: frame.len() }));
            return;
        };

        // seq 差值估算丢帧（u16 回绕安全：用 wrapping_sub）
        if let Some(last) = self.stats.last_seq {
            let gap = hdr.seq.wrapping_sub(last.wrapping_add(1)) as u64;
            if gap > 0 && gap < 0x8000 {
                // gap >= 0x8000 视为对端复位/换会话，不算丢帧
                self.stats.seq_gap += gap;
            }
        }
        self.stats.last_seq = Some(hdr.seq);
        self.stats.good_frames += 1;
        events.push(Event::Link(self.stats));

        match hdr.msg_type {
            link::msg::STATUS => {
                if let Some(s) = link::Status::decode(payload) {
                    // STATUS 里的 slip_errors 是**固件侧**的计数，
                    // 与本端 stats（APP 侧）互补：固件发坏了 / 我们收坏了。
                    events.push(Event::Status(s));
                }
            }
            link::msg::CAN_FRAME => {
                if let Some((bus, frame)) = CanFrame::decode(payload) {
                    self.dispatch_can(bus, frame, events);
                }
            }
            link::msg::KLINE_FRAME => {
                if payload.len() >= 2 {
                    let len = payload[1] as usize;
                    let end = (2 + len).min(payload.len());
                    events.push(Event::Kline {
                        flags: payload[0],
                        bytes: payload[2..end].to_vec(),
                    });
                }
            }
            link::msg::ADC_SNAPSHOT => {
                if payload.len() >= vci_core::adc::CHANNEL_COUNT * 2 {
                    let mut vals = [0u16; vci_core::adc::CHANNEL_COUNT];
                    for (i, v) in vals.iter_mut().enumerate() {
                        *v = u16::from_le_bytes([payload[i * 2], payload[i * 2 + 1]]);
                    }
                    events.push(Event::Adc(vals));
                }
            }
            link::msg::CMD_ACK => {
                if let Some(ack) = Ack::decode(payload) {
                    events.push(Event::Ack {
                        cmd: ack.cmd,
                        outcome: AckOutcome::from_ack(&ack),
                        detail: ack.detail,
                    });
                }
            }
            // 未知 msg_type：协议说收到就丢，不当错误
            _ => {}
        }
    }

    /// 直接喂一帧 CAN（绕过 SLIP / link 帧）。
    ///
    /// 给「直连 CAN 卡」类数据源用：例如 ZLG USBCAN-II 通过厂商
    /// `ControlCAN.dll` 直接收发 CAN 帧，没有本项目的 SLIP/link 层。
    /// 事件序列与从 [`link::msg::CAN_FRAME`] 解出来的完全一致：
    /// 原始帧 + J1939（含 TP）+ ISO-TP（含自动流控帧进 [`Self::take_auto_tx`]）。
    pub fn feed_can(&mut self, bus: u8, frame: CanFrame) -> Vec<Event> {
        let mut events = Vec::new();
        self.dispatch_can(bus, frame, &mut events);
        events
    }

    /// CAN 帧分发：`feed()` 的 `CAN_FRAME` 与 [`Self::feed_can`] 共用同一份逻辑。
    fn dispatch_can(&mut self, bus: u8, frame: CanFrame, events: &mut Vec<Event>) {
        // 原始视图事件
        events.push(Event::CanFrame { bus, frame });
        // 29 位 ISO-TP（0x18DA..）不是 J1939 报文，别两边都解析
        let is_iso29 = frame.extended && !frame.rtr && isotp::is_obd29_id(frame.id);
        // J1939 视图（只在 CAN1 且是 29 位扩展帧时有意义）
        if bus == 0 && frame.extended && !frame.rtr && !is_iso29 {
            self.handle_j1939(&frame, events);
        }
        // ISO-TP 视图（CAN1；11 位 OBD 范围，或 29 位 0x18DA.. 正常固定寻址）
        let iso11 = !frame.extended && isotp::is_obd_id(frame.id);
        if bus == 0 && !frame.rtr && (iso11 || is_iso29) {
            self.handle_isotp(&frame, events);
        }
    }

    /// CAN 帧之上的 J1939 解析（含 TP 重组）。
    fn handle_j1939(&mut self, frame: &CanFrame, events: &mut Vec<Event>) {
        let id = frame.id;
        let data = &frame.data[..frame.dlc as usize];

        // 先过 TP：TP.CM/TP.DT 帧 consumed 之后不再出普通 J1939 事件
        let outcome = self.tp.on_frame(id, data);
        match outcome {
            TpOutcome::Started { pgn, sa, len } => {
                self.tp_last_pgn = pgn;
                events.push(Event::J1939TpProgress {
                    pgn,
                    sa,
                    received: 0,
                    expected: len,
                });
            }
            TpOutcome::Complete => {
                let (received, expected) = self.tp.progress();
                debug_assert_eq!(received, expected);
                // PGN / SA 用会话记下的值（最后一帧 DT 的 id 里只有 TP.PGN，
                // 被传输的真实 PGN 记录在 TP.CM 里，TpReceiver 未暴露）。
                let pgn = self.tp_last_pgn;
                // SA：DT 帧的 SA 与会话 SA 一致（on_dt 的匹配约束），直接用
                let info = j1939::parse_ext_id(id);
                events.push(Event::J1939 {
                    id: j1939::IdInfo { pgn, ..info },
                    pgn_name: crate::pgn_db::name(pgn),
                    data: self.tp.payload().to_vec(),
                });
            }
            TpOutcome::Aborted { pgn } => {
                events.push(Event::J1939TpProgress {
                    pgn,
                    sa: 0,
                    received: 0,
                    expected: 0, // 0/0 = 已中止的标记，UI 显示"重组失败"
                });
            }
            // 中间 DT 包：已被 TP 消费，不是独立报文，不出事件。
            // 否则它的 PGN 0xEB00 会被当普通 J1939 帧上报，抢在重组结果前面。
            TpOutcome::Progress => {}
            TpOutcome::Ignored => {
                // 普通单帧 PGN
                let info = j1939::parse_ext_id(id);
                events.push(Event::J1939 {
                    id: info,
                    pgn_name: crate::pgn_db::name(info.pgn),
                    data: data.to_vec(),
                });
            }
        }
    }

    /// CAN 帧之上的 ISO-TP 解析（UDS 应答重组）。
    ///
    /// 收到首帧时**自动生成**一个流控帧（CTS，BS=0，STmin=0）放进
    /// [`Session::take_auto_tx`] 队列——调用方取出来发到总线即可。
    fn handle_isotp(&mut self, frame: &CanFrame, events: &mut Vec<Event>) {
        let data = &frame.data[..frame.dlc as usize];
        match self.isotp.on_frame(data) {
            isotp::Outcome::Complete => {
                events.push(Event::IsoTp {
                    id: frame.id,
                    data: self.isotp.payload().to_vec(),
                });
            }
            isotp::Outcome::Started { .. } => {
                // 首帧自带 6 字节数据，所以进度不是 0 而是 6/len。
                let (received, expected) = self.isotp.progress();
                events.push(Event::IsoTpProgress {
                    id: frame.id,
                    received,
                    expected,
                });
                // 自动回 FC(CTS)：BS=0（不限块大小）、STmin=0（立即发）。
                // 11 位：响应 ID − 8 = 请求 ID（0x7E8 → 0x7E0）；0x7DF 功能寻址不回。
                // 29 位：交换末两字节（0x18DAF100 → 0x18DA00F1），按扩展帧回。
                let target = if frame.extended {
                    isotp::obd29_peer(frame.id).map(|id| (id, true))
                } else if frame.id >= 0x7E8 {
                    Some((frame.id - 8, false))
                } else {
                    None
                };
                if let Some((tid, ext)) = target {
                    let mut buf = [0u8; 8];
                    let n = isotp::encode_flow(isotp::fs::CTS, 0, 0, &mut buf);
                    let fc = CanFrame::new(tid, &buf[..n], ext);
                    self.auto_tx.push(fc);
                }
            }
            isotp::Outcome::Progress { received, expected } => {
                events.push(Event::IsoTpProgress {
                    id: frame.id,
                    received,
                    expected,
                });
            }
            // 流控帧：本机作为接收方时忽略，作为发送方时交给上层（uds::Tester）
            isotp::Outcome::FlowControl {
                flow,
                block,
                st_min,
            } => {
                events.push(Event::IsoTpFlow {
                    id: frame.id,
                    flow,
                    block,
                    st_min,
                });
            }
            isotp::Outcome::Ignored => {}
        }
    }

    // ---------------- 控制面 ----------------

    /// 构造一条下行命令的完整线上字节（link 帧 + SLIP）。
    ///
    /// 返回的 `Vec<u8>` 原样写给 BLE write / 串口。
    /// 非法参数（超范围 ID / 超长载荷）在这一层返回 `Err`，不会上线。
    pub fn build_command(&mut self, cmd: &Command) -> Result<Vec<u8>, BridgeError> {
        // 前置校验（与 encode_payload 内部一致，提前给出清晰错误）
        if let Command::SendCan { frame, .. } = cmd {
            check_can(frame)?;
        }
        let seq = self.tx_seq;
        self.tx_seq = self.tx_seq.wrapping_add(1);
        build_bytes(cmd, seq)
    }

    /// 取出协议栈自动产生的发送帧（目前只有 ISO-TP 流控）。
    ///
    /// 调用方在 `feed` 之后立刻调用，把返回的帧用 `Command::SendCan`
    /// 发到总线上。`take` 语义——不清空会一直堆着。
    pub fn take_auto_tx(&mut self) -> Vec<CanFrame> {
        std::mem::take(&mut self.auto_tx)
    }

    /// 下一帧下行 seq（测试用）。
    pub fn tx_seq(&self) -> u16 {
        self.tx_seq
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Bps, Bus};

    /// 造一个"固件发的"上行 link+SLIP 字节流。
    fn wire(msg_type: u8, seq: u16, payload: &[u8]) -> Vec<u8> {
        let mut frame = [0u8; link::MAX_FRAME];
        let n = link::build(msg_type, 0, seq, payload, &mut frame).unwrap();
        let mut out = vec![0u8; slip::encoded_max(n)];
        let m = slip::encode(&frame[..n], &mut out).unwrap();
        out.truncate(m);
        out
    }

    /// STATUS 载荷。
    fn status_payload(uptime: u32) -> Vec<u8> {
        let s = link::Status {
            uptime_s: uptime,
            can1_rx: uptime * 10,
            ..Default::default()
        };
        let mut p = vec![0u8; link::Status::LEN];
        s.encode(&mut p).unwrap();
        p
    }

    #[test]
    fn status_roundtrip_via_feed() {
        let mut sess = Session::new();
        let events = sess.feed(&wire(link::msg::STATUS, 0, &status_payload(42)));
        // Link + Status 两条
        assert!(events.len() >= 2);
        let st = events.iter().find_map(|e| match e {
            Event::Status(s) => Some(s.clone()),
            _ => None,
        });
        let st = st.expect("应该有 STATUS 事件");
        assert_eq!(st.uptime_s, 42);
        assert_eq!(st.can1_rx, 420);
        assert_eq!(sess.stats().good_frames, 1);
    }

    /// **核心测试**：BLE 通知是任意切碎的字节块，帧边界必须完全由
    /// bridge 决定。整块喂 vs 逐字节喂，事件序列必须一致。
    #[test]
    fn chunked_feed_equals_bulk_feed() {
        // 三种帧混一起：STATUS + CAN + ACK
        let mut stream = Vec::new();
        stream.extend(wire(link::msg::STATUS, 0, &status_payload(1)));
        stream.extend(wire(link::msg::STATUS, 1, &status_payload(2)));

        let can_payload = {
            let f = CanFrame::new(0x18EE_FF11, &[0x00; 8], true);
            let mut p = vec![0u8; 15];
            f.encode(0, &mut p).unwrap();
            p
        };
        stream.extend(wire(link::msg::CAN_FRAME, 2, &can_payload));

        let ack_payload = [link::cmd::TX_CAN_FRAME, link::ack::BUSY, 0x00, 0x00];
        stream.extend(wire(link::msg::CMD_ACK, 3, &ack_payload));

        // 整块喂
        let mut bulk = Session::new();
        let events_bulk = bulk.feed(&stream);

        // 按 7 字节一块乱切（刻意跨帧边界）
        let mut chunked = Session::new();
        let mut events_chunked = Vec::new();
        for c in stream.chunks(7) {
            events_chunked.extend(chunked.feed(c));
        }

        // 比较（Debug 输出全等）
        assert_eq!(
            format!("{events_bulk:?}"),
            format!("{events_chunked:?}")
        );

        // 最后再核几个语义点
        assert!(events_bulk.iter().any(|e| matches!(e, Event::Status(s) if s.uptime_s == 2)));
        assert!(events_bulk.iter().any(|e| matches!(e, Event::Ack { outcome: AckOutcome::Busy { .. }, .. })));
    }

    #[test]
    fn j1939_single_frame_event_has_pgn_name() {
        let mut sess = Session::new();
        // 地址声明 0x18EEFF11 → PGN 0x00EE00 → 名字表命中
        let f = CanFrame::new(0x18EE_FF11, &[0x11, 2, 3, 4, 5, 6, 7, 8], true);
        let mut p = vec![0u8; 15];
        f.encode(0, &mut p).unwrap();
        let events = sess.feed(&wire(link::msg::CAN_FRAME, 0, &p));

        let ev = events.iter().find_map(|e| match e {
            Event::J1939 { id, pgn_name, .. } => Some((id.clone(), *pgn_name)),
            _ => None,
        });
        let (id, name) = ev.expect("应该有 J1939 事件");
        assert_eq!(id.pgn, 0x00_EE00);
        assert_eq!(id.sa, 0x11);
        assert_eq!(name, Some("地址声明"));
    }

    /// ISO-TP：10 字节长应答（首帧 + 续帧）→ 重组出完整报文，并自动回 FC。
    #[test]
    fn isotp_long_response_reassembles_and_auto_fc() {
        let mut sess = Session::new();

        // 首帧：0x7E8，10 字节报文
        let mut ff = [0u8; 8];
        isotp::encode_first(10, &[0x62, 0xF1, 0x90, 1, 2, 3], &mut ff).unwrap();
        let f = CanFrame::new(0x7E8, &ff, false);
        let mut p = vec![0u8; 15];
        f.encode(0, &mut p).unwrap();
        let events = sess.feed(&wire(link::msg::CAN_FRAME, 0, &p));
        assert!(events.iter().any(|e| matches!(
            e,
            Event::IsoTpProgress {
                id: 0x7E8,
                received: 6,
                expected: 10
            }
        )));

        // 自动回的流控帧：0x7E0（0x7E8 − 8），CTS / BS=0 / STmin=0
        let fc = sess.take_auto_tx();
        assert_eq!(fc.len(), 1);
        assert_eq!(fc[0].id, 0x7E0);
        assert_eq!(&fc[0].data[..3], &[0x30, 0x00, 0x00]);
        assert!(!fc[0].extended);
        // take 之后队列应清空
        assert!(sess.take_auto_tx().is_empty());

        // 续帧：序号 1，剩 4 字节
        let mut cf = [0u8; 8];
        isotp::encode_consecutive(1, &[4, 5, 6, 7], &mut cf).unwrap();
        let f = CanFrame::new(0x7E8, &cf, false);
        let mut p = vec![0u8; 15];
        f.encode(0, &mut p).unwrap();
        let events = sess.feed(&wire(link::msg::CAN_FRAME, 1, &p));

        let iso = events.iter().find_map(|e| match e {
            Event::IsoTp { id, data } => Some((*id, data.clone())),
            _ => None,
        });
        let (id, data) = iso.expect("应该有 IsoTp 事件");
        assert_eq!(id, 0x7E8);
        assert_eq!(data, vec![0x62, 0xF1, 0x90, 1, 2, 3, 4, 5, 6, 7]);
    }

    /// ISO-TP：单帧（短应答）直接出完整报文，不产生流控。
    #[test]
    fn isotp_single_frame_has_no_flow_control() {
        let mut sess = Session::new();
        let mut sf = [0u8; 8];
        isotp::encode_single(&[0x7F, 0x22, 0x31], &mut sf).unwrap();
        let f = CanFrame::new(0x7E8, &sf, false);
        let mut p = vec![0u8; 15];
        f.encode(0, &mut p).unwrap();
        let events = sess.feed(&wire(link::msg::CAN_FRAME, 0, &p));

        let iso = events.iter().find_map(|e| match e {
            Event::IsoTp { id, data } => Some((*id, data.clone())),
            _ => None,
        });
        assert_eq!(iso, Some((0x7E8, vec![0x7F, 0x22, 0x31])));
        assert!(sess.take_auto_tx().is_empty());
    }

    /// ISO-TP：非 OBD 范围的 11 位标准帧不该被当成 ISO-TP。
    #[test]
    fn non_obd_standard_frame_is_not_isotp() {
        let mut sess = Session::new();
        // 0x123 的 data[0] = 0x03 看起来像单帧，但 ID 不在 0x7E0..0x7EF
        let f = CanFrame::new(0x123, &[0x03, 0x22, 0xF1, 0x90, 0, 0, 0, 0], false);
        let mut p = vec![0u8; 15];
        f.encode(0, &mut p).unwrap();
        let events = sess.feed(&wire(link::msg::CAN_FRAME, 0, &p));
        assert!(!events.iter().any(|e| matches!(e, Event::IsoTp { .. })));
    }

    /// TP 重组：BAM + 2 个 DT 包 → Complete 事件带全量数据与正确 PGN。
    #[test]
    fn tp_reassembly_via_feed() {
        let mut sess = Session::new();

        // TP.CM BAM：len=9, 2 包, 目标 PGN = DM1 (0x00_FEC8 常用诊断口)
        let pgn_target = 0x00_FEC8u32;
        let mut cm = [0xFFu8; 8];
        cm[0] = j1939::TP_CM_BAM;
        cm[1..3].copy_from_slice(&9u16.to_le_bytes());
        cm[3] = 2; // 总包数
        cm[5..8].copy_from_slice(&pgn_target.to_le_bytes()[..3]);

        let sa = 0x00u8;
        let id_cm = j1939::build_ext_id(6, j1939::PGN_TP_CM, sa, None);
        let id_dt = j1939::build_ext_id(6, j1939::PGN_TP_DT, sa, None);

        let mut stream = Vec::new();
        let f = CanFrame::new(id_cm, &cm, true);
        let mut p = vec![0u8; 15];
        f.encode(0, &mut p).unwrap();
        stream.extend(wire(link::msg::CAN_FRAME, 0, &p));

        // DT 包 1：序号 1 + 7 字节
        let f = CanFrame::new(id_dt, &[1, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x11, 0x22], true);
        let mut p = vec![0u8; 15];
        f.encode(0, &mut p).unwrap();
        stream.extend(wire(link::msg::CAN_FRAME, 1, &p));

        // DT 包 2：序号 2 + 2 字节（9 = 7 + 2）
        let f = CanFrame::new(id_dt, &[2, 0x33, 0x44, 0, 0, 0, 0, 0], true);
        let mut p = vec![0u8; 15];
        f.encode(0, &mut p).unwrap();
        stream.extend(wire(link::msg::CAN_FRAME, 2, &p));

        let events = sess.feed(&stream);

        // Started 进度 + Complete
        let prog = events.iter().find_map(|e| match e {
            Event::J1939TpProgress { pgn, received, expected, .. } => Some((*pgn, *received, *expected)),
            _ => None,
        });
        assert_eq!(prog, Some((pgn_target, 0, 9)));

        let done = events.iter().find_map(|e| match e {
            Event::J1939 { id, data, .. } => Some((id.pgn, data.clone())),
            _ => None,
        });
        let (pgn, data) = done.expect("TP 完成应该出 J1939 事件");
        assert_eq!(pgn, pgn_target);
        assert_eq!(data, vec![0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x11, 0x22, 0x33, 0x44]);
    }

    #[test]
    fn ack_classification() {
        let mut sess = Session::new();
        // 四种结果码逐一分类
        for (status, want) in [
            (link::ack::OK, AckOutcome::Ok),
            (link::ack::BUSY, AckOutcome::Busy { retry_after_ms: 50 }),
            (link::ack::BAD_ARG, AckOutcome::BadArg),
            (link::ack::BUS_OFF, AckOutcome::BusOff),
        ] {
            let payload = [link::cmd::TX_CAN_FRAME, status, 0, 0];
            let events = sess.feed(&wire(link::msg::CMD_ACK, 0, &payload));
            let got = events.iter().find_map(|e| match e {
                Event::Ack { outcome, .. } => Some(outcome.clone()),
                _ => None,
            });
            assert_eq!(got, Some(want));
        }
    }

    #[test]
    fn crc_error_is_reported_not_fatal() {
        let mut sess = Session::new();
        let mut bytes = wire(link::msg::STATUS, 0, &status_payload(1));
        // 篡改最后一个字节（CRC 低字节）→ CRC 失败
        let last = bytes.len() - 2;
        bytes[last] ^= 0xFF;
        let events = sess.feed(&bytes);
        assert!(events.iter().any(|e| matches!(e, Event::DecodeErr(DecodeDiag::BadFrame { .. }))));
        assert_eq!(sess.stats().crc_errors, 1);

        // 后续好帧不受影响
        let events = sess.feed(&wire(link::msg::STATUS, 1, &status_payload(2)));
        assert!(events.iter().any(|e| matches!(e, Event::Status(s) if s.uptime_s == 2)));
    }

    #[test]
    fn command_tx_seq_increments() {
        let mut sess = Session::new();
        assert_eq!(sess.tx_seq(), 0);
        sess.build_command(&Command::Ping).unwrap();
        assert_eq!(sess.tx_seq(), 1);
        sess.build_command(&Command::SetCan1Bitrate(Bps::K250)).unwrap();
        assert_eq!(sess.tx_seq(), 2);
    }

    /// build_command 出的字节，回喂给另一个 Session 的 SLIP 解码器，
    /// 应能还原出 COMMAND 帧（自环验证，无需真实设备）。
    #[test]
    fn build_command_wire_is_self_consistent() {
        use crate::command::build_bytes;

        let cmd = Command::SendCan {
            bus: Bus::Can1,
            frame: CanFrame::new(0x18EA_FF00, &[0x00, 0xEE, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], true),
        };
        let bytes = build_bytes(&cmd, 0x1234).unwrap();

        let mut dec = slip::Decoder::new();
        for &b in &bytes {
            dec.push(b);
        }
        let (hdr, payload) = link::parse(dec.frame()).unwrap();
        assert_eq!(hdr.msg_type, link::msg::COMMAND);
        assert_eq!(hdr.seq, 0x1234);
        assert_eq!(payload[0], link::cmd::TX_CAN_FRAME);
        let (_, frame) = CanFrame::decode(&payload[1..]).unwrap();
        assert_eq!(frame.id, 0x18EA_FF00);
    }

    #[test]
    fn unknown_msg_type_is_ignored_silently() {
        let mut sess = Session::new();
        // 0x77 不在协议表里：应该只出 Link 事件，不报错
        let events = sess.feed(&wire(0x77, 0, &[1, 2, 3]));
        assert!(events.iter().all(|e| matches!(e, Event::Link(_))));
    }

    // ---- 直连 CAN 数据源（ZLG USBCAN-II 等，绕过 SLIP/link）----------------

    /// `feed_can` 与 link 帧路径产出同样的事件（除 Link 统计）。
    #[test]
    fn feed_can_matches_link_frame_path() {
        let f = CanFrame::new(
            0x18EE_FF11,
            &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
            true,
        );
        let mut payload = vec![0u8; 15];
        f.encode(1, &mut payload).unwrap(); // CAN2，不触发 J1939 分支

        let mut via_link = Session::new();
        let ev_link: Vec<String> = via_link
            .feed(&wire(link::msg::CAN_FRAME, 0, &payload))
            .iter()
            .filter(|e| !matches!(e, Event::Link(_)))
            .map(|e| format!("{e:?}"))
            .collect();

        let mut via_can = Session::new();
        let ev_can: Vec<String> = via_can
            .feed_can(1, f)
            .iter()
            .map(|e| format!("{e:?}"))
            .collect();

        assert_eq!(ev_link, ev_can);
        assert!(ev_can.iter().any(|s| s.contains("CanFrame")));
    }

    /// 直连 CAN 数据源同样走 ISO-TP：收到首帧要自动排队流控帧（CTS / BS=0 / STmin=0）。
    #[test]
    fn feed_can_iso_tp_produces_auto_flow_control() {
        let mut sess = Session::new();
        // 0x7E8 的首帧：总长 16 字节（0x010），带前 6 字节数据
        let ff = CanFrame::new(
            0x7E8,
            &[0x10, 0x10, 0x59, 0x02, 0xFF, 0x11, 0x22, 0x33],
            false,
        );
        let events = sess.feed_can(0, ff);
        assert!(events
            .iter()
            .any(|e| matches!(e, Event::IsoTpProgress { .. })));
        let auto = sess.take_auto_tx();
        assert_eq!(auto.len(), 1);
        assert_eq!(auto[0].id, 0x7E0); // 响应 ID − 8
        assert_eq!(auto[0].data[0], 0x30); // FC / CTS
    }

    /// 收到 ECU 的流控帧要上报 `Event::IsoTpFlow`（发送侧多帧靠它推进）。
    #[test]
    fn feed_can_iso_tp_flow_control_emits_event() {
        let mut sess = Session::new();
        // 0x7E8：FC CTS / BS=0 / STmin=10
        let fc = CanFrame::new(
            0x7E8,
            &[0x30, 0x00, 0x0A, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC],
            false,
        );
        let events = sess.feed_can(0, fc);
        assert!(events.iter().any(|e| matches!(
            e,
            Event::IsoTpFlow {
                id: 0x7E8,
                flow: 0,
                block: 0,
                st_min: 10
            }
        )));
        // 流控帧不能被误判成一条 UDS 报文
        assert!(!events.iter().any(|e| matches!(e, Event::IsoTp { .. })));
    }

    /// 29 位 ISO-TP（0x18DA..）：单帧 / 首帧都走 ISO-TP，不当作 J1939；
    /// 自动流控帧按交换末两字节回给请求方。
    #[test]
    fn extended_iso_tp_29bit_addressing() {
        let mut sess = Session::new();
        // ECU(0x00) → Tester(0xF1) 的单帧应答：02 50 03（正响应 0x10 03）
        let sf = CanFrame::new(0x18DA_F100, &[0x02, 0x50, 0x03, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC], true);
        let events = sess.feed_can(0, sf);
        assert!(events.iter().any(|e| matches!(
            e,
            Event::IsoTp { id, data } if *id == 0x18DA_F100 && data.len() == 2 && data[0] == 0x50
        )));
        assert!(!events.iter().any(|e| matches!(e, Event::J1939 { .. })));

        // 首帧 → 自动 FC 回到 0x18DA00F1（扩展帧）
        let ff = CanFrame::new(0x18DA_F100, &[0x10, 0x10, 0x59, 0x02, 0xFF, 0x11, 0x22, 0x33], true);
        let events = sess.feed_can(0, ff);
        assert!(events.iter().any(|e| matches!(e, Event::IsoTpProgress { .. })));
        let auto = sess.take_auto_tx();
        assert_eq!(auto.len(), 1);
        assert_eq!(auto[0].id, 0x18DA_00F1);
        assert!(auto[0].extended);
        assert_eq!(auto[0].data[0], 0x30);
    }

    /// 直连 CAN 数据源走 J1939：CAN1 上的 29 位扩展帧产生 J1939 事件。
    #[test]
    fn feed_can_j1939_produces_j1939_event() {
        let mut sess = Session::new();
        let f = CanFrame::new(
            0x18FE_F100,
            &[0x00, 0x00, 0x12, 0x00, 0x00, 0xFF, 0xFF, 0xFF],
            true,
        );
        let events = sess.feed_can(0, f);
        assert!(events.iter().any(|e| matches!(e, Event::J1939 { .. })));
    }

    // ---- 异常路径（对齐 mock.cpp 的 Fault 注入思路）----------------------

    /// 半帧：先喂一半，不产生任何事件；补全后正常解析。
    #[test]
    fn half_frame_waits_for_the_rest() {
        let mut sess = Session::new();
        let full = wire(link::msg::STATUS, 0, &status_payload(7));
        let (head, tail) = full.split_at(full.len() / 2);

        let events = sess.feed(head);
        assert!(events.is_empty(), "半帧不该产生事件");

        let events = sess.feed(tail);
        assert!(events.iter().any(|e| matches!(e, Event::Status(s) if s.uptime_s == 7)));
    }

    /// 截断的 link 帧（SLIP 边界完整但内容缺字节）→ 报 BadFrame，不 panic。
    #[test]
    fn truncated_link_frame_is_reported() {
        let mut sess = Session::new();
        let full = wire(link::msg::STATUS, 0, &status_payload(3));
        // 砍掉尾部 8 字节（含 CRC 与 END），再补一个 END 让 SLIP 闭合
        let mut cut = full[..full.len() - 8].to_vec();
        cut.push(slip::END);
        let events = sess.feed(&cut);
        assert!(events
            .iter()
            .any(|e| matches!(e, Event::DecodeErr(DecodeDiag::BadFrame { .. }))));
    }

    /// STATUS 载荷不足 23 字节 → 静默丢弃（不产生 Status 事件）。
    #[test]
    fn short_status_payload_is_dropped() {
        let mut sess = Session::new();
        let events = sess.feed(&wire(link::msg::STATUS, 0, &[0u8; 10]));
        assert!(!events.iter().any(|e| matches!(e, Event::Status(_))));
        // 帧本身是合法 link 帧，所以 Link 事件还在
        assert!(events.iter().any(|e| matches!(e, Event::Link(_))));
    }

    /// CAN_FRAME 载荷不足 / dlc 越界 → 不产生 CanFrame 事件。
    #[test]
    fn malformed_can_payload_is_dropped() {
        let mut sess = Session::new();

        // 只有 3 字节，连 7 字节头都不够
        let events = sess.feed(&wire(link::msg::CAN_FRAME, 0, &[0u8; 3]));
        assert!(!events.iter().any(|e| matches!(e, Event::CanFrame { .. })));

        // dlc 声明 9（超过 MAX_DATA = 8）
        let mut p = vec![0u8; 16];
        p[2] = 9;
        let events = sess.feed(&wire(link::msg::CAN_FRAME, 1, &p));
        assert!(!events.iter().any(|e| matches!(e, Event::CanFrame { .. })));
    }

    /// SLIP 溢出（超过 MAX_FRAME）→ 报 SlipOverflow；喂 END 后可恢复。
    #[test]
    fn slip_overflow_is_reported_and_recovers() {
        let mut sess = Session::new();
        let junk = vec![0x11u8; slip::MAX_FRAME + 8];
        let events = sess.feed(&junk);
        assert!(events
            .iter()
            .any(|e| matches!(e, Event::DecodeErr(DecodeDiag::SlipOverflow))));
        assert!(sess.stats().slip_errors > 0);

        // 一个 END 让 SLIP 状态机复位，之后好帧照常
        let events = sess.feed(&[slip::END]);
        assert!(events.is_empty());
        let events = sess.feed(&wire(link::msg::STATUS, 0, &status_payload(9)));
        assert!(events.iter().any(|e| matches!(e, Event::Status(s) if s.uptime_s == 9)));
    }

    /// 坏帧之后紧跟好帧：好帧必须照常解析（不能因为上一帧坏了就卡死）。
    #[test]
    fn bad_frame_then_good_frame_recovers() {
        let mut sess = Session::new();
        let mut bad = wire(link::msg::STATUS, 0, &status_payload(1));
        let last = bad.len() - 2;
        bad[last] ^= 0xFF;
        let good = wire(link::msg::STATUS, 1, &status_payload(2));

        let mut stream = bad;
        stream.extend(good);
        let events = sess.feed(&stream);

        assert!(events
            .iter()
            .any(|e| matches!(e, Event::DecodeErr(DecodeDiag::BadFrame { .. }))));
        assert!(events.iter().any(|e| matches!(e, Event::Status(s) if s.uptime_s == 2)));
        assert_eq!(sess.stats().crc_errors, 1);
        assert_eq!(sess.stats().good_frames, 1);
    }
}

