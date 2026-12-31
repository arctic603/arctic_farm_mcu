package com.arctic.farmer.protocol

import java.io.ByteArrayOutputStream

/**
 * SLIP（RFC 1055）编解码，行为与固件侧的 `vci-core/src/slip.rs` 逐条对齐：
 * - `0xC0` 帧定界，`0xDB` 转义，`0xC0 → DB DC`、`0xDB → DB DD`；
 * - 连续 `0xC0` 视为空帧丢弃；
 * - 坏转义（`ESC` 后跟别的字节）按原样保留，不丢帧，靠上层 CRC 兜底；
 * - 单帧超过 [MAX_FRAME] 字节后置溢出，丢弃到下一个 `0xC0`。
 */
object Slip {
    const val END = 0xC0
    const val ESC = 0xDB
    const val ESC_END = 0xDC
    const val ESC_ESC = 0xDD
    const val MAX_FRAME = 1024

    /** 把一帧编码成线上字节流（首尾各一个 END）。 */
    fun encode(frame: ByteArray): ByteArray {
        val out = ByteArrayOutputStream(frame.size + 4)
        out.write(END)
        for (b in frame) {
            val v = b.toInt() and 0xFF
            when (v) {
                END -> {
                    out.write(ESC)
                    out.write(ESC_END)
                }
                ESC -> {
                    out.write(ESC)
                    out.write(ESC_ESC)
                }
                else -> out.write(v)
            }
        }
        out.write(END)
        return out.toByteArray()
    }

    /** 增量式 SLIP 解码器（字节流可任意切块，帧边界只由 END 决定）。 */
    class Decoder {
        private val buf = ByteArray(MAX_FRAME)
        private var len = 0
        private var esc = false
        private var started = false
        private var overflow = false

        /** 成功解出的帧数。 */
        var frames = 0
            private set

        /** 出错次数（溢出 + 坏转义）。 */
        var errors = 0
            private set

        /** 喂一个字节；凑出一帧时返回该帧内容，否则返回 null。 */
        fun push(byte: Int): ByteArray? {
            val b = byte and 0xFF
            if (b == END) {
                if (started && len > 0 && !overflow) {
                    val frame = buf.copyOf(len)
                    len = 0
                    started = false
                    overflow = false
                    esc = false
                    frames++
                    return frame
                }
                dropPartial()
                return null
            }

            started = true
            var v = b
            if (esc) {
                esc = false
                v = when (b) {
                    ESC_END -> END
                    ESC_ESC -> ESC
                    else -> {
                        errors++
                        b
                    }
                }
            } else if (b == ESC) {
                esc = true
                return null
            }

            if (overflow) return null
            if (len >= MAX_FRAME) {
                overflow = true
                errors++
                len = 0
                return null
            }
            buf[len++] = v.toByte()
            return null
        }

        fun dropPartial() {
            len = 0
            esc = false
            started = false
            overflow = false
        }

        fun clear() {
            dropPartial()
            frames = 0
            errors = 0
        }
    }
}
