package com.arctic.farmer.protocol

/**
 * J1939 常用 PGN 的数值换算（仪表用），与 `vci-bridge/src/signals.rs` 一致。
 * 全 1（`0xFF` / `0xFFFF` / `0xFFFF_FFFF`）表示"不可用"，对应量直接不返回。
 */
enum class Signal(val unit: String) {
    RPM("r/min"),
    COOLANT("°C"),
    OIL_TEMP("°C"),
    SPEED("km/h"),
    FUEL_RATE("L/h"),
    OIL_PRESSURE("kPa"),
    ENGINE_HOURS("h"),
}

object Signals {
    const val PGN_EEC1 = 0x00F004
    const val PGN_ET1 = 0x00FEEE
    const val PGN_CCVS1 = 0x00FEF1
    const val PGN_LFE1 = 0x00FEF2
    const val PGN_EFL_P1 = 0x00FEEF
    const val PGN_EH = 0x00FEE5

    fun decode(pgn: Int, data: ByteArray): List<Pair<Signal, Double>> {
        val out = ArrayList<Pair<Signal, Double>>()
        when (pgn) {
            PGN_EEC1 -> {
                val raw = u16At(data, 3)
                if (raw != null && raw != 0xFFFF) {
                    out.add(Signal.RPM to raw * 0.125)
                }
            }
            PGN_ET1 -> {
                if (data.isNotEmpty()) {
                    val raw = data[0].toInt() and 0xFF
                    if (raw != 0xFF) out.add(Signal.COOLANT to (raw - 40.0))
                }
                val oil = u16At(data, 2)
                if (oil != null && oil != 0xFFFF) {
                    out.add(Signal.OIL_TEMP to (oil * 0.03125 - 273.0))
                }
            }
            PGN_CCVS1 -> {
                val raw = u16At(data, 1)
                if (raw != null && raw != 0xFFFF) {
                    out.add(Signal.SPEED to raw / 256.0)
                }
            }
            PGN_LFE1 -> {
                val raw = u16At(data, 0)
                if (raw != null && raw != 0xFFFF) {
                    out.add(Signal.FUEL_RATE to raw * 0.05)
                }
            }
            PGN_EFL_P1 -> {
                if (data.size > 3) {
                    val raw = data[3].toInt() and 0xFF
                    if (raw != 0xFF) out.add(Signal.OIL_PRESSURE to raw * 4.0)
                }
            }
            PGN_EH -> {
                if (data.size >= 4) {
                    val raw = le32(data, 0)
                    if (raw != 0xFFFFFFFFL) {
                        out.add(Signal.ENGINE_HOURS to raw * 0.05)
                    }
                }
            }
        }
        return out
    }

    private fun u16At(data: ByteArray, off: Int): Int? {
        if (off + 1 >= data.size) return null
        return le16(data, off)
    }
}
