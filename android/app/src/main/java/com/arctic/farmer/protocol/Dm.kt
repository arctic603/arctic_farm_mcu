package com.arctic.farmer.protocol

/** DM1 / DM2 故障报文解析（与 `vci-core/src/dm.rs` 对齐）。 */

/** 灯的 2 bit 状态。 */
enum class Lamp(val text: String) {
    OFF("灭"),
    ON("亮"),
    RESERVED("保留"),
    NOT_AVAILABLE("不可用");

    companion object {
        fun fromBits(b: Int): Lamp = when (b and 0x03) {
            0 -> OFF
            1 -> ON
            2 -> RESERVED
            else -> NOT_AVAILABLE
        }
    }
}

/** 四个灯的状态（DM1 / DM2 字节 0）：MIL / 红色停机 / 黄色警告 / 保护灯。 */
data class Lamps(
    val mil: Lamp,
    val red: Lamp,
    val amber: Lamp,
    val protect: Lamp,
) {
    companion object {
        fun off(): Lamps = Lamps(Lamp.OFF, Lamp.OFF, Lamp.OFF, Lamp.OFF)
    }
}

/** 一条故障码（4 字节）。 */
data class Dtc(
    val spn: Int,
    val fmi: Int,
    /** 发生次数（0..=127）。 */
    val oc: Int,
    /** SPN 转换方法位。 */
    val cm: Boolean,
) {
    companion object {
        fun fromBytes(b0: Int, b1: Int, b2: Int, b3: Int): Dtc = Dtc(
            spn = (b0 and 0xFF) or ((b1 and 0xFF) shl 8) or (((b2 ushr 5) and 0x07) shl 16),
            fmi = b2 and 0x1F,
            oc = b3 and 0x7F,
            cm = (b3 and 0x80) != 0,
        )
    }
}

/** 解析后的 DM1 / DM2。 */
class Dm private constructor(
    val lamps: Lamps,
    private val raw: ByteArray,
) {
    /** 迭代出全部 DTC；尾部不足 4 字节的残片忽略。 */
    fun dtcs(): List<Dtc> {
        val out = ArrayList<Dtc>()
        var i = 2
        while (i + 4 <= raw.size) {
            out.add(
                Dtc.fromBytes(
                    raw[i].toInt(),
                    raw[i + 1].toInt(),
                    raw[i + 2].toInt(),
                    raw[i + 3].toInt(),
                ),
            )
            i += 4
        }
        return out
    }

    companion object {
        /** 载荷不足 2 字节（灯状态）返回 null；只有灯、没有 DTC 是合法的。 */
        fun parse(data: ByteArray): Dm? {
            if (data.size < 2) return null
            val b0 = data[0].toInt() and 0xFF
            val lamps = Lamps(
                mil = Lamp.fromBits(b0),
                red = Lamp.fromBits(b0 ushr 2),
                amber = Lamp.fromBits(b0 ushr 4),
                protect = Lamp.fromBits(b0 ushr 6),
            )
            return Dm(lamps, data)
        }
    }
}

/** SPN 中文名（只收常见参数；未知返回 null，由 UI 兜底显示）。 */
fun spnName(spn: Int): String? = when (spn) {
    // ---- 发动机 ----
    84 -> "车速"
    91 -> "油门踏板位置"
    92 -> "发动机负载百分比"
    94 -> "燃油压力"
    98 -> "机油液位"
    100 -> "机油压力"
    102 -> "进气歧管压力"
    103 -> "涡轮增压器转速"
    105 -> "进气歧管温度"
    107 -> "空气滤清器堵塞"
    108 -> "大气压力"
    110 -> "冷却液温度"
    111 -> "冷却液液位"
    157 -> "燃油轨压力"
    166 -> "进气温度"
    167 -> "充电系统电压"
    168 -> "电池电压"
    171 -> "环境温度"
    172 -> "进气温度"
    173 -> "机油温度"
    174 -> "燃油温度"
    175 -> "机油温度 1"
    176 -> "燃油温度"
    190 -> "发动机转速"
    237 -> "车辆识别码 VIN"
    247 -> "发动机总小时数"
    249 -> "总燃油消耗"
    250 -> "行程燃油消耗"
    251 -> "时钟"
    252 -> "日期"
    513 -> "实际发动机扭矩百分比"
    515 -> "请求发动机扭矩"
    899 -> "发动机扭矩限制"
    976 -> "PTO 转速"
    1127 -> "涡轮增压压力"
    1180 -> "VGT 涡轮入口温度"
    1184 -> "涡轮出口温度"
    2630 -> "中冷器出口温度"
    2791 -> "EGR 阀驱动电路"
    3226 -> "NOx 传感器"
    3251 -> "DPF 压差"
    4364 -> "SCR 转化效率"
    else -> null
}

/** FMI 中文描述（SAE J1939-73 的 31 个故障模式）。 */
fun fmiText(fmi: Int): String = when (fmi) {
    0 -> "数值超上限（最严重）"
    1 -> "数值低于下限（最严重）"
    2 -> "数据不稳/间歇/错误"
    3 -> "电压高于正常（短路到高电平）"
    4 -> "电压低于正常（短路到低电平）"
    5 -> "电流低于正常（开路）"
    6 -> "电流高于正常（短路到地）"
    7 -> "机械系统无响应"
    8 -> "频率/脉宽/周期异常"
    9 -> "更新速率异常"
    10 -> "变化速率异常"
    11 -> "故障模式不可识别"
    12 -> "智能设备/部件损坏"
    13 -> "未标定"
    14 -> "特殊说明"
    15 -> "数值超上限（轻微）"
    16 -> "数值超上限（中等）"
    17 -> "数值低于下限（轻微）"
    18 -> "数值低于下限（中等）"
    19 -> "网络数据错误"
    in 20..30 -> "保留"
    31 -> "条件存在"
    else -> "未知"
}
