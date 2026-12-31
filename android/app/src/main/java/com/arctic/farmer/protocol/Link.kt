package com.arctic.farmer.protocol

/**
 * link 帧格式（MCU ↔ ESP32 ↔ 上位机），与 `vci-core/src/link.rs` / `docs/HOST_PROTOCOL.md` 对齐。
 *
 * 帧布局（小端）：MAGIC(0xA5) VERSION(0x01) msg_type flags seq(u16) payload_len(u16)
 * payload(0..512) CRC16-CCITT(u16，覆盖帧头+载荷)。
 */
object Link {
    const val MAGIC = 0xA5
    const val VERSION = 0x01
    const val HEADER_LEN = 8
    const val MAX_PAYLOAD = 512
    const val MAX_FRAME = HEADER_LEN + MAX_PAYLOAD + 2

    object Msg {
        const val CAN_FRAME = 0x01
        const val KLINE_FRAME = 0x03
        const val ADC_SNAPSHOT = 0x04
        const val STATUS = 0x05
        const val COMMAND = 0x10
        const val CMD_ACK = 0x11
    }

    object Cmd {
        const val PING = 0x01
        const val TX_CAN_FRAME = 0x11
    }

    object AckStatus {
        const val OK = 0x00
        const val BUSY = 0x01
        const val BAD_ARG = 0x02
        const val NOT_SUPPORTED = 0x03
        const val BUS_OFF = 0x04
    }

    /** CRC-16/CCITT-FALSE：poly 0x1021，init 0xFFFF，不反射，无最终异或。 */
    fun crc16(data: ByteArray, offset: Int = 0, length: Int = data.size - offset): Int {
        var crc = 0xFFFF
        for (i in offset until offset + length) {
            crc = crc xor ((data[i].toInt() and 0xFF) shl 8)
            repeat(8) {
                crc = if (crc and 0x8000 != 0) ((crc shl 1) xor 0x1021) else (crc shl 1)
                crc = crc and 0xFFFF
            }
        }
        return crc
    }

    /** 组一帧（含帧头与 CRC，不含 SLIP 定界）。 */
    fun build(msgType: Int, flags: Int, seq: Int, payload: ByteArray): ByteArray {
        require(payload.size <= MAX_PAYLOAD) { "payload too long: ${payload.size}" }
        val total = HEADER_LEN + payload.size + 2
        val out = ByteArray(total)
        out[0] = MAGIC.toByte()
        out[1] = VERSION.toByte()
        out[2] = msgType.toByte()
        out[3] = flags.toByte()
        putLe16(out, 4, seq)
        putLe16(out, 6, payload.size)
        payload.copyInto(out, HEADER_LEN)
        val crc = crc16(out, 0, HEADER_LEN + payload.size)
        putLe16(out, HEADER_LEN + payload.size, crc)
        return out
    }

    class Frame(
        val msgType: Int,
        val flags: Int,
        val seq: Int,
        val payload: ByteArray,
    )

    /** 解析一个候选帧（从 MAGIC 开始）；MAGIC / VERSION / 长度 / CRC 任一不过返回 null。 */
    fun parse(frame: ByteArray): Frame? {
        if (frame.size < HEADER_LEN + 2) return null
        if ((frame[0].toInt() and 0xFF) != MAGIC) return null
        if ((frame[1].toInt() and 0xFF) != VERSION) return null
        val msgType = frame[2].toInt() and 0xFF
        val flags = frame[3].toInt() and 0xFF
        val seq = le16(frame, 4)
        val payloadLen = le16(frame, 6)
        if (payloadLen > MAX_PAYLOAD) return null
        val total = HEADER_LEN + payloadLen + 2
        if (frame.size < total) return null
        val crc = le16(frame, HEADER_LEN + payloadLen)
        if (crc != crc16(frame, 0, HEADER_LEN + payloadLen)) return null
        return Frame(msgType, flags, seq, frame.copyOfRange(HEADER_LEN, HEADER_LEN + payloadLen))
    }

    /** STATUS 心跳载荷（V1.4 起 23 字节）。 */
    data class Status(
        val uptimeS: Long,
        val can1Rx: Long,
        val can2Rx: Long,
        val klineRx: Long,
        val flags: Int,
        val slipErrors: Int,
        val txDrop: Int,
    ) {
        val can1BusOff: Boolean get() = flags and FLAG_CAN1_BUS_OFF != 0
        val can2BusOff: Boolean get() = flags and FLAG_CAN2_BUS_OFF != 0

        companion object {
            const val LEN = 23
            const val FLAG_CAN1_BUS_OFF = 0x04
            const val FLAG_CAN2_BUS_OFF = 0x08

            /** 只接受 V1.4 的 23 字节布局（27 字节旧布局直接拒绝，避免错位）。 */
            fun decode(buf: ByteArray): Status? {
                if (buf.size < LEN) return null
                return Status(
                    uptimeS = le32(buf, 0),
                    can1Rx = le32(buf, 4),
                    can2Rx = le32(buf, 8),
                    klineRx = le32(buf, 12),
                    flags = buf[16].toInt() and 0xFF,
                    slipErrors = le16(buf, 17),
                    txDrop = le16(buf, 19),
                )
            }
        }
    }

    /** CMD_ACK 载荷（4 字节）。 */
    data class Ack(val cmd: Int, val status: Int, val detail: Int) {
        companion object {
            const val LEN = 4
            fun decode(buf: ByteArray): Ack? {
                if (buf.size < LEN) return null
                return Ack(buf[0].toInt() and 0xFF, buf[1].toInt() and 0xFF, le16(buf, 2))
            }
        }
    }
}
