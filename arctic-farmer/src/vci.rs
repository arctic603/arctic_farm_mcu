//! VCI 兼容 CAN 卡后端：经旧版 VCI 接口的 `ControlCAN.dll` 直接收发 CAN。
//!
//! 与 `Transport::Serial` / `Tcp`（走本项目固件的 SLIP/link 协议）不同，
//! 这类卡把 CAN 帧直接交给 PC —— 没有 SLIP、没有 link 帧、
//! 没有板载 ADC、没有 K 线。所以这一路只服务 CAN（J1939 / UDS / 原始帧）：
//! 上行帧喂给 [`vci_bridge::Session::feed_can`]，下行由本模块直接调
//! `VCI_Transmit`。
//!
//! ## 驱动库
//!
//! 旧版 VCI 二次开发库（x64）里的三个文件：
//!
//! - `ControlCAN.dll`
//! - `kerneldlls/kerneldll.ini`
//! - `kerneldlls/USBCAN.dll`（设备类型 4 对应的内核 DLL）
//!
//! 驱动库**不随仓库分发**（第三方版权件，已 gitignore），由使用者自备，
//! 放在仓库的 `arctic-farmer/vci/` 或 exe 同目录。为方便改名存放，
//! `ControlCAN.dll` 可以原样改名为 `vci_dll.dll`——两者都被识别，优先前者
//! 的中立名 `vci_dll.dll`；也可以用环境变量 `ARCTIC_VCI_DLL` 直接指定任意
//! 路径（此时不限制文件名）。完整候选顺序见 [`candidate_paths`]。
//!
//! ## 设备类型
//!
//! 只用设备类型 4（对应双通道 USB-CAN 兼容卡），设备索引固定 0，
//! 两个通道分别对应本项目的 CAN1（bus 0）与 CAN2（bus 1）。
//!
//! ## 线程
//!
//! `VciCan` 由 `AppState` 的 `Mutex<Inner>` 包着，只在锁内使用。
//! 底层 `libloading::Library` 是 `Send + Sync`，函数指针也都是 `Send`。

use libloading::Library;
use vci_core::can::CanFrame;

/// 旧版 VCI 接口里的设备类型 4（双通道 USB-CAN 兼容卡）。
pub const DEV_TYPE_VCI: u32 = 4;

/// 通道数（双通道卡）。
pub const CHANNELS: usize = 2;

/// 单次 `VCI_Receive` 最多取的帧数。
const BATCH: usize = 64;

// ---------------------------------------------------------------------------
// FFI 结构体（与 ControlCAN.h 逐字段对齐）
// ---------------------------------------------------------------------------

/// `VCI_CAN_OBJ`（24 字节）：`ControlCAN.h` 里的收发共用对象。
// FFI 布局：字段与 ControlCAN.h 一一对应，未读的字段（时间戳等）也必须保留
#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
struct VciCanObj {
    id: u32,
    time_stamp: u32,
    time_flag: u8,
    send_type: u8,
    remote_flag: u8,
    extern_flag: u8,
    data_len: u8,
    data: [u8; 8],
    reserved: [u8; 3],
}

impl VciCanObj {
    const fn zero() -> Self {
        Self {
            id: 0,
            time_stamp: 0,
            time_flag: 0,
            send_type: 0,
            remote_flag: 0,
            extern_flag: 0,
            data_len: 0,
            data: [0; 8],
            reserved: [0; 3],
        }
    }
}

/// `VCI_INIT_CONFIG`（16 字节）。
///
/// `Timing0/Timing1` 是 SJA1000 的 BTR0/BTR1（取值见 [`timing_for`]）。
/// `Filter = 0` = 双滤波，`Mode = 0` = 正常模式。
// FFI 布局：字段与 ControlCAN.h 一一对应，只写出不读回的字段也保留
#[allow(dead_code)]
#[repr(C)]
struct VciInitConfig {
    acc_code: u32,
    acc_mask: u32,
    reserved: u32,
    filter: u8,
    timing0: u8,
    timing1: u8,
    mode: u8,
}

/// `VCI_BOARD_INFO`（80 字节，含尾部对齐）。
// FFI 布局：字段与 ControlCAN.h 一一对应，只用到 can_num / serial / hw_type
#[allow(dead_code)]
#[repr(C)]
struct VciBoardInfo {
    hw_version: u16,
    fw_version: u16,
    dr_version: u16,
    in_version: u16,
    irq_num: u16,
    can_num: u8,
    serial: [u8; 20],
    hw_type: [u8; 40],
    reserved: [u16; 4],
}

impl VciBoardInfo {
    const fn zero() -> Self {
        Self {
            hw_version: 0,
            fw_version: 0,
            dr_version: 0,
            in_version: 0,
            irq_num: 0,
            can_num: 0,
            serial: [0; 20],
            hw_type: [0; 40],
            reserved: [0; 4],
        }
    }
}

// ---------------------------------------------------------------------------
// 导出函数指针（DWORD 在 Windows LLP64 下是 32 位 → u32）
// ---------------------------------------------------------------------------

type FnOpenDevice = unsafe extern "system" fn(u32, u32, u32) -> u32;
type FnCloseDevice = unsafe extern "system" fn(u32, u32) -> u32;
type FnInitCan = unsafe extern "system" fn(u32, u32, u32, *mut VciInitConfig) -> u32;
type FnStartCan = unsafe extern "system" fn(u32, u32, u32) -> u32;
type FnGetReceiveNum = unsafe extern "system" fn(u32, u32, u32) -> u32;
type FnTransmit = unsafe extern "system" fn(u32, u32, u32, *mut VciCanObj, u32) -> u32;
type FnReceive = unsafe extern "system" fn(u32, u32, u32, *mut VciCanObj, u32, i32) -> u32;
type FnReadBoardInfo = unsafe extern "system" fn(u32, u32, *mut VciBoardInfo) -> u32;

struct Api {
    open_device: FnOpenDevice,
    close_device: FnCloseDevice,
    init_can: FnInitCan,
    start_can: FnStartCan,
    get_receive_num: FnGetReceiveNum,
    transmit: FnTransmit,
    receive: FnReceive,
    read_board_info: FnReadBoardInfo,
}

impl Api {
    /// 从已加载的 DLL 取齐 8 个导出函数。
    ///
    /// # Safety
    ///
    /// `lib` 必须是 VCI 兼容驱动库（`vci_dll.dll` / `ControlCAN.dll`）；
    /// 取到的函数指针只在 `lib` 存活期间可用
    ///（[`VciCan`] 把 `Library` 持有到 Drop，且 Drop 里先关设备）。
    unsafe fn load(lib: &Library) -> Result<Self, String> {
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let s = unsafe { lib.get::<$ty>(concat!($name, "\0").as_bytes()) }
                    .map_err(|e| e.to_string())?;
                *s
            }};
        }
        Ok(Self {
            open_device: sym!("VCI_OpenDevice", FnOpenDevice),
            close_device: sym!("VCI_CloseDevice", FnCloseDevice),
            init_can: sym!("VCI_InitCAN", FnInitCan),
            start_can: sym!("VCI_StartCAN", FnStartCan),
            get_receive_num: sym!("VCI_GetReceiveNum", FnGetReceiveNum),
            transmit: sym!("VCI_Transmit", FnTransmit),
            receive: sym!("VCI_Receive", FnReceive),
            read_board_info: sym!("VCI_ReadBoardInfo", FnReadBoardInfo),
        })
    }
}

// ---------------------------------------------------------------------------
// 波特率 / 帧转换（纯函数，可单测）
// ---------------------------------------------------------------------------

/// 波特率 → SJA1000 的 `Timing0` / `Timing1`，与旧版 VCI 接口公开示例的
/// 定时值表一致（SJA1000 BTR0/BTR1，9 档白名单）。
///
/// 覆盖 `vci_bridge::Bps` 白名单里的全部 9 档。
pub fn timing_for(bps: u32) -> Option<(u8, u8)> {
    Some(match bps {
        10_000 => (0x31, 0x1C),
        20_000 => (0x18, 0x1C),
        50_000 => (0x09, 0x1C),
        100_000 => (0x04, 0x1C),
        125_000 => (0x03, 0x1C),
        250_000 => (0x01, 0x1C),
        500_000 => (0x00, 0x1C),
        800_000 => (0x00, 0x16),
        1_000_000 => (0x00, 0x14),
        _ => return None,
    })
}

/// `CanFrame` → `VCI_CAN_OBJ`（发送用）。
fn obj_from_frame(frame: &CanFrame) -> VciCanObj {
    let mut o = VciCanObj::zero();
    o.id = if frame.extended {
        frame.id & 0x1FFF_FFFF
    } else {
        frame.id & 0x07FF
    };
    o.extern_flag = frame.extended as u8;
    o.remote_flag = frame.rtr as u8;
    let dlc = (frame.dlc as usize).min(8);
    o.data_len = dlc as u8;
    o.data[..dlc].copy_from_slice(&frame.data[..dlc]);
    o
}

/// `VCI_CAN_OBJ` → `CanFrame`（接收用）。
fn frame_from_obj(o: &VciCanObj) -> CanFrame {
    let dlc = (o.data_len as usize).min(8);
    let mut f = CanFrame::new(o.id, &o.data[..dlc], o.extern_flag != 0);
    f.rtr = o.remote_flag != 0;
    f
}

/// C 字符数组 → 字符串（截到第一个 NUL，去空白）。
fn cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_string()
}

// ---------------------------------------------------------------------------
// DLL 定位
// ---------------------------------------------------------------------------

/// 驱动库候选文件名：中性名 `vci_dll.dll` 在前，原文件名 `ControlCAN.dll` 在后。
/// 两者同时存在时用前者；把驱动库改名成 `vci_dll.dll` 存放同样能被识别。
const DLL_NAMES: [&str; 2] = ["vci_dll.dll", "ControlCAN.dll"];

/// 候选 DLL 路径（按优先级）。全都不存在时再让 `LoadLibrary` 去系统 PATH 找。
fn candidate_paths() -> Vec<String> {
    let mut out = Vec::new();
    // 1. 环境变量直接指定（任意路径 / 任意文件名，最高优先级）
    if let Ok(p) = std::env::var("ARCTIC_VCI_DLL") {
        let p = p.trim().to_string();
        if !p.is_empty() {
            out.push(p);
        }
    }
    // 2. exe 同目录；exe 在 <repo>/target/debug 或 target/release 时再找仓库的 vci/
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for n in DLL_NAMES {
                out.push(dir.join(n).to_string_lossy().into_owned());
            }
            if let Some(repo) = dir.parent().and_then(|p| p.parent()) {
                for n in DLL_NAMES {
                    out.push(
                        repo.join("arctic-farmer")
                            .join("vci")
                            .join(n)
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
    }
    // 3. 当前工作目录下的 arctic-farmer/vci/ 与 vci/
    if let Ok(cwd) = std::env::current_dir() {
        for base in [cwd.join("arctic-farmer").join("vci"), cwd.join("vci")] {
            for n in DLL_NAMES {
                out.push(base.join(n).to_string_lossy().into_owned());
            }
        }
    }
    // 4. 系统 PATH / System32（装过厂商驱动时可能已有）
    for n in DLL_NAMES {
        out.push(n.to_string());
    }
    out
}

fn load_api() -> Result<(Api, Library), String> {
    let mut tried: Vec<String> = Vec::new();
    for path in candidate_paths() {
        // SAFETY: 只是把候选路径交给 LoadLibrary；加载失败就试下一个候选。
        let lib = match unsafe { Library::new(&path) } {
            Ok(l) => l,
            Err(e) => {
                tried.push(format!("{path}（{e}）"));
                continue;
            }
        };
        // SAFETY: lib 是刚加载的 VCI 兼容驱动库，只按约定名字取导出函数。
        match unsafe { Api::load(&lib) } {
            Ok(api) => return Ok((api, lib)),
            Err(e) => tried.push(format!("{path}（缺少导出：{e}）")),
        }
    }
    Err(format!(
        "未找到可用的 VCI 兼容驱动库（vci_dll.dll / ControlCAN.dll）。可把驱动库放到 exe 同目录或 vci/ 目录，或设 ARCTIC_VCI_DLL 指向它。已尝试：{}",
        tried.join("；")
    ))
}

// ---------------------------------------------------------------------------
// 设备
// ---------------------------------------------------------------------------

/// 一台已打开的 VCI 兼容卡（两个通道各自记录波特率）。
pub struct VciCan {
    api: Api,
    /// 让 DLL 在 `VciCan` 存活期间保持加载；Drop 时先关设备再卸库。
    _lib: Library,
    dev_type: u32,
    dev_index: u32,
    opened: bool,
    /// 每通道是否初始化并启动成功（单通道兼容设备上通道 2 可能失败）。
    chan_ok: [bool; CHANNELS],
    /// 当前波特率设置（改波特率会重开设备时用到）。
    bps: [u32; CHANNELS],
    /// 板卡信息摘要（`VCI_ReadBoardInfo`，读不到就用默认串）。
    info: String,
}

impl VciCan {
    /// 打开设备并启动两个通道（`bps[0]` = CAN1，`bps[1]` = CAN2）。
    pub fn open(bps: [u32; CHANNELS]) -> Result<Self, String> {
        for (i, &b) in bps.iter().enumerate() {
            if timing_for(b).is_none() {
                return Err(format!("VCI 兼容卡不支持波特率 {b} bps（通道 {}）", i + 1));
            }
        }
        let (api, lib) = load_api()?;
        let mut me = Self {
            api,
            _lib: lib,
            dev_type: DEV_TYPE_VCI,
            dev_index: 0,
            opened: false,
            chan_ok: [false; CHANNELS],
            bps,
            info: "VCI 兼容卡".to_string(),
        };
        me.open_device()?;
        Ok(me)
    }

    /// 板卡信息摘要（显示在连接状态栏）。
    pub fn info(&self) -> &str {
        &self.info
    }

    fn open_device(&mut self) -> Result<(), String> {
        // SAFETY: 设备类型/索引是常量；驱动库的 OpenDevice 对未插入设备返回 0。
        let ok = unsafe { (self.api.open_device)(self.dev_type, self.dev_index, 0) };
        if ok == 0 {
            return Err(
                "VCI_OpenDevice 返回 0（设备未插入、驱动未安装，或被其它程序占用）".to_string(),
            );
        }
        self.opened = true;

        // 板卡信息：读不到不致命，只影响显示
        let mut bi = VciBoardInfo::zero();
        // SAFETY: bi 是合法的出参缓冲，尺寸按 VCI_BOARD_INFO 布局。
        let r = unsafe { (self.api.read_board_info)(self.dev_type, self.dev_index, &mut bi) };
        if r != 0 {
            let hw = cstr(&bi.hw_type);
            let sn = cstr(&bi.serial);
            self.info = format!(
                "{} · SN {} · {} 通道",
                if hw.is_empty() { "VCI 兼容卡" } else { &hw },
                if sn.is_empty() { "—" } else { &sn },
                bi.can_num
            );
        }

        // 通道 1 必须成功；通道 2 失败（单通道兼容设备）不阻塞。
        if let Err(e) = self.init_channel(0) {
            self.close();
            return Err(e);
        }
        self.chan_ok[0] = true;
        self.chan_ok[1] = self.init_channel(1).is_ok();
        Ok(())
    }

    /// 初始化并启动一个通道。
    fn init_channel(&mut self, ch: u32) -> Result<(), String> {
        let (t0, t1) = timing_for(self.bps[ch as usize])
            .ok_or_else(|| format!("VCI 兼容卡不支持波特率 {} bps", self.bps[ch as usize]))?;
        let mut cfg = VciInitConfig {
            acc_code: 0,
            acc_mask: 0xFFFF_FFFF, // 全通：J1939 / UDS 需要看到所有 ID
            reserved: 0,
            filter: 0, // 双滤波
            timing0: t0,
            timing1: t1,
            mode: 0, // 正常收发
        };
        // SAFETY: cfg 布局与 ControlCAN.h 一致；通道号 0/1 合法。
        let r = unsafe { (self.api.init_can)(self.dev_type, self.dev_index, ch, &mut cfg) };
        if r == 0 {
            return Err(format!("VCI_InitCAN 通道 {} 失败", ch + 1));
        }
        // SAFETY: 初始化成功后启动该通道。
        let r = unsafe { (self.api.start_can)(self.dev_type, self.dev_index, ch) };
        if r == 0 {
            return Err(format!("VCI_StartCAN 通道 {} 失败", ch + 1));
        }
        Ok(())
    }

    fn close(&mut self) {
        if self.opened {
            // SAFETY: 配对关闭已打开的同一设备。
            unsafe {
                (self.api.close_device)(self.dev_type, self.dev_index);
            }
        }
        self.opened = false;
        self.chan_ok = [false; CHANNELS];
    }

    /// 读两路通道已到达的 CAN 帧（非阻塞）。
    pub fn receive(&mut self) -> Vec<(u8, CanFrame)> {
        let mut out = Vec::new();
        if !self.opened {
            return out;
        }
        for ch in 0..CHANNELS {
            if !self.chan_ok[ch] {
                continue;
            }
            let ch = ch as u32;
            // SAFETY: 查询该通道接收队列长度，无出参。
            let n = unsafe { (self.api.get_receive_num)(self.dev_type, self.dev_index, ch) };
            if n == 0 {
                continue;
            }
            let want = n.min(BATCH as u32) as usize;
            let mut buf = [VciCanObj::zero(); BATCH];
            // SAFETY: buf 是 BATCH 个 VCI_CAN_OBJ，want ≤ BATCH；WaitTime=0 非阻塞。
            let got = unsafe {
                (self.api.receive)(
                    self.dev_type,
                    self.dev_index,
                    ch,
                    buf.as_mut_ptr(),
                    want as u32,
                    0,
                )
            };
            if got == 0 || got == u32::MAX {
                continue;
            }
            let got = (got as usize).min(want);
            for obj in &buf[..got] {
                out.push((ch as u8, frame_from_obj(obj)));
            }
        }
        out
    }

    /// 发一帧 CAN。`bus`：0 = CAN1，1 = CAN2。
    pub fn transmit(&mut self, bus: u8, frame: &CanFrame) -> Result<(), String> {
        if !self.opened {
            return Err("设备未打开".to_string());
        }
        let ch = bus as usize;
        if ch >= CHANNELS || !self.chan_ok[ch] {
            return Err(format!("CAN{} 通道未启用", ch + 1));
        }
        let mut obj = obj_from_frame(frame);
        // SAFETY: obj 是合法 VCI_CAN_OBJ；返回 1 表示已交给驱动发送。
        let sent =
            unsafe { (self.api.transmit)(self.dev_type, self.dev_index, ch as u32, &mut obj, 1) };
        if sent == 1 {
            Ok(())
        } else {
            Err("VCI_Transmit 返回 0（USB 忙或总线错误）".to_string())
        }
    }

    /// 改某通道波特率：驱动库的定时值只在 InitCan 生效，所以
    /// 关设备 → 重新打开 → 重新 Init/Start 两个通道。失败时回滚旧波特率。
    pub fn set_bitrate(&mut self, bus: u8, bps: u32) -> Result<(), String> {
        if timing_for(bps).is_none() {
            return Err(format!("VCI 兼容卡不支持波特率 {bps} bps"));
        }
        let ch = bus as usize;
        if ch >= CHANNELS {
            return Err(format!("CAN 通道号无效：{bus}"));
        }
        if self.bps[ch] == bps && self.opened {
            return Ok(());
        }
        let old = self.bps;
        self.bps[ch] = bps;
        self.close();
        // USB 驱动关闭后立刻重开偶发失败，稍等一会
        std::thread::sleep(std::time::Duration::from_millis(50));
        match self.open_device() {
            Ok(()) => Ok(()),
            Err(e) => {
                // 回滚：用旧波特率尽力恢复
                self.bps = old;
                let _ = self.open_device();
                Err(format!("切换波特率失败：{e}"))
            }
        }
    }
}

impl Drop for VciCan {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn ffi_struct_sizes_match_header() {
        assert_eq!(size_of::<VciCanObj>(), 24);
        assert_eq!(size_of::<VciInitConfig>(), 16);
        assert_eq!(size_of::<VciBoardInfo>(), 80);
    }

    #[test]
    fn timing_table_matches_reference() {
        // 与旧版 VCI 接口公开示例的定时值表逐一核对
        assert_eq!(timing_for(10_000), Some((0x31, 0x1C)));
        assert_eq!(timing_for(20_000), Some((0x18, 0x1C)));
        assert_eq!(timing_for(50_000), Some((0x09, 0x1C)));
        assert_eq!(timing_for(100_000), Some((0x04, 0x1C)));
        assert_eq!(timing_for(125_000), Some((0x03, 0x1C)));
        assert_eq!(timing_for(250_000), Some((0x01, 0x1C)));
        assert_eq!(timing_for(500_000), Some((0x00, 0x1C)));
        assert_eq!(timing_for(800_000), Some((0x00, 0x16)));
        assert_eq!(timing_for(1_000_000), Some((0x00, 0x14)));
        // 不在白名单
        assert_eq!(timing_for(33_333), None);
    }

    #[test]
    fn frame_and_obj_roundtrip() {
        // 扩展帧
        let f = CanFrame::new(0x18FE_F100, &[0x11, 0x22, 0x33, 0x44], true);
        let o = obj_from_frame(&f);
        assert_eq!(o.id, 0x18FE_F100);
        assert_eq!(o.extern_flag, 1);
        assert_eq!(o.remote_flag, 0);
        assert_eq!(o.data_len, 4);
        assert_eq!(&o.data[..4], &[0x11, 0x22, 0x33, 0x44]);
        let back = frame_from_obj(&o);
        assert_eq!(back, f);

        // 标准帧
        let s = CanFrame::new(0x7E0, &[0x02, 0x10, 0x03], false);
        let o = obj_from_frame(&s);
        assert_eq!(o.id, 0x7E0);
        assert_eq!(o.extern_flag, 0);
        assert_eq!(frame_from_obj(&o), s);

        // 远程帧 + 8 字节
        let mut r = CanFrame::new(0x123, &[0u8; 8], false);
        r.rtr = true;
        let o = obj_from_frame(&r);
        assert_eq!(o.remote_flag, 1);
        assert!(frame_from_obj(&o).rtr);
    }

    #[test]
    fn cstr_stops_at_nul() {
        let mut b = [0u8; 20];
        b[..5].copy_from_slice(b"VCI-2");
        assert_eq!(cstr(&b), "VCI-2");
        assert_eq!(cstr(&[0u8; 8]), "");
    }

    #[test]
    fn candidate_paths_include_env_and_siblings() {
        let v = candidate_paths();
        assert!(!v.is_empty());
        // 原名与中立改名的驱动库都要在候选里
        assert!(v.iter().any(|p| p.ends_with("ControlCAN.dll")));
        assert!(v.iter().any(|p| p.ends_with("vci_dll.dll")));
        // 目录名已改为中性的 vci/
        assert!(v.iter().any(|p| p.contains("vci")));
    }
}
