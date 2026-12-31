package com.arctic.farmer.protocol

/**
 * 经典 CAN 帧（对应 `vci-core/src/can.rs` 的 `CanFrame`）。
 *
 * 载荷布局（即 link CAN_FRAME 或 TX_CAN_FRAME 的 payload）：
 * `bus_id(1) | flags(1) | dlc(1) | id(4, 小端) | data(dlc)`，
 * flags 的 bit0 = 扩展帧、bit1 = 远程帧。
 */
class CanFrame(
    val id: Long,
    val data: ByteArray,
    val extended: Boolean = false,
    val rtr: Boolean = false,
) {
    val dlc: Int get() = data.size

    companion object {
        const val HEADER_LEN = 7
        const val FLAG_EXTENDED = 0x01
        const val FLAG_RTR = 0x02

        /** 解 link `CAN_FRAME` 载荷，返回 `(busId, frame)`；格式不对返回 null。 */
        fun decodePayload(buf: ByteArray): Pair<Int, CanFrame>? {
            if (buf.size < HEADER_LEN) return null
            val busId = buf[0].toInt() and 0xFF
            val flags = buf[1].toInt() and 0xFF
            val dlc = buf[2].toInt() and 0xFF
            if (dlc > 8) return null
            if (buf.size < HEADER_LEN + dlc) return null
            val id = le32(buf, 3)
            val data = buf.copyOfRange(HEADER_LEN, HEADER_LEN + dlc)
            return Pair(
                busId,
                CanFrame(
                    id = id,
                    data = data,
                    extended = (flags and FLAG_EXTENDED) != 0,
                    rtr = (flags and FLAG_RTR) != 0,
                ),
            )
        }

        /** 编码为 link `CAN_FRAME` / `TX_CAN_FRAME` 载荷。 */
        fun encodePayload(busId: Int, frame: CanFrame): ByteArray {
            val dlc = frame.dlc.coerceAtMost(8)
            val out = ByteArray(HEADER_LEN + dlc)
            out[0] = busId.toByte()
            out[1] = ((if (frame.extended) FLAG_EXTENDED else 0) or (if (frame.rtr) FLAG_RTR else 0)).toByte()
            out[2] = dlc.toByte()
            putLe32(out, 3, frame.id)
            frame.data.copyInto(out, HEADER_LEN, 0, dlc)
            return out
        }
    }
}
