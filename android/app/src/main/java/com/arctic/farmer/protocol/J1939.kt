package com.arctic.farmer.protocol

/**
 * SAE J1939：29 位标识符解析 + 传输层（TP）重组。
 * 与 `vci-core/src/j1939.rs` 的接收侧实现对齐（BAM / RTS 都收，一次一个会话）。
 */
object J1939 {
    const val PGN_TP_CM = 0x00EC00
    const val PGN_TP_DT = 0x00EB00
    const val PGN_DM1 = 0x00FECA
    const val PGN_DM2 = 0x00FECB
    const val TP_MAX_LEN = 1785

    private const val TP_CM_RTS = 0x10
    private const val TP_CM_BAM = 0x20
    private const val TP_CM_ABORT = 0xFF

    class IdInfo(
        val priority: Int,
        val pgn: Int,
        val sa: Int,
        val da: Int?,
        val pduFormat: Int,
        val ps: Int,
    )

    /** 拆解 29 位扩展帧标识符（纯标识符，不含 IDE / RTR 位）。 */
    fun parseExtId(id: Long): IdInfo {
        val priority = ((id ushr 26) and 0x07L).toInt()
        val dp = ((id ushr 24) and 0x01L).toInt()
        val pf = ((id ushr 16) and 0xFFL).toInt()
        val ps = ((id ushr 8) and 0xFFL).toInt()
        val sa = (id and 0xFFL).toInt()
        return if (pf < 240) {
            // PDU1：PS 是目标地址，PGN 低 8 位为 0
            IdInfo(priority, (dp shl 16) or (pf shl 8), sa, ps, pf, ps)
        } else {
            // PDU2：PS 是组扩展
            IdInfo(priority, (dp shl 16) or (pf shl 8) or ps, sa, null, pf, ps)
        }
    }

    /** 组 29 位标识符（PDU1 用 da，PDU2 忽略 da）。 */
    fun buildExtId(priority: Int, pgn: Int, sa: Int, da: Int? = null): Long {
        val pf = (pgn ushr 8) and 0xFF
        val ps = if (pf < 240) (da ?: 0xFF) else (pgn and 0xFF)
        val dp = (pgn ushr 16) and 0x01
        return ((priority and 0x07).toLong() shl 26) or
            (dp.toLong() shl 24) or
            (pf.toLong() shl 16) or
            (ps.toLong() shl 8) or
            (sa and 0xFF).toLong()
    }

    sealed interface TpOutcome {
        /** 不是 TP 帧，或 SA 不匹配 / 会话未开始。 */
        object Ignored : TpOutcome

        /** 收到首帧（BAM/RTS），会话开始。 */
        data class Started(val pgn: Int, val sa: Int, val len: Int) : TpOutcome

        /** 中间包已消费，继续等。 */
        object Progress : TpOutcome

        /** 收齐了，数据在 [TpReceiver.payload]。 */
        object Complete : TpOutcome

        /** 被对端中止或本地判定失序。 */
        data class Aborted(val pgn: Int) : TpOutcome
    }

    /** J1939 传输层接收机（同一时刻只跟一个会话）。 */
    class TpReceiver {
        private var active = false
        private var pgn = 0

        /** 会话发送方源地址（Complete 后取用）。 */
        var sa = 0
            private set

        private var expected = 0
        private var received = 0
        private var nextSeq = 1
        private val buf = ByteArray(TP_MAX_LEN)

        fun isActive(): Boolean = active

        /** 已收齐的载荷（长度 = min(received, expected)）。 */
        fun payload(): ByteArray = buf.copyOf(minOf(received, expected))

        fun onFrame(id: Long, data: ByteArray): TpOutcome {
            val info = parseExtId(id)
            return when (info.pgn) {
                PGN_TP_CM -> onCm(info, data)
                PGN_TP_DT -> onDt(info, data)
                else -> TpOutcome.Ignored
            }
        }

        private fun onCm(info: IdInfo, data: ByteArray): TpOutcome {
            if (data.size < 8) return TpOutcome.Ignored
            val ctrl = data[0].toInt() and 0xFF
            return when (ctrl) {
                TP_CM_BAM, TP_CM_RTS -> {
                    val len = le16(data, 1)
                    val target = (data[5].toInt() and 0xFF) or
                        ((data[6].toInt() and 0xFF) shl 8) or
                        ((data[7].toInt() and 0xFF) shl 16)
                    if (len == 0 || len > TP_MAX_LEN) {
                        TpOutcome.Aborted(target)
                    } else {
                        active = true
                        pgn = target
                        sa = info.sa
                        expected = len
                        received = 0
                        nextSeq = 1
                        TpOutcome.Started(target, sa, len)
                    }
                }
                TP_CM_ABORT -> {
                    val prev = pgn
                    abort()
                    TpOutcome.Aborted(prev)
                }
                else -> TpOutcome.Ignored
            }
        }

        private fun onDt(info: IdInfo, data: ByteArray): TpOutcome {
            if (!active || info.sa != sa || data.isEmpty()) return TpOutcome.Ignored
            val seq = data[0].toInt() and 0xFF
            if (seq == 0 || seq != nextSeq) {
                val prev = pgn
                abort()
                return TpOutcome.Aborted(prev)
            }
            val chunkEnd = minOf(data.size, 8)
            val chunkLen = chunkEnd - 1
            val remain = expected - received
            val n = minOf(chunkLen, remain)
            if (n > 0) {
                data.copyInto(buf, received, 1, 1 + n)
                received += n
            }
            // 序号 1..=255 循环（J1939-21 §5.10.1.1）
            nextSeq = if (nextSeq >= 0xFF) 1 else nextSeq + 1

            return if (received >= expected) {
                active = false
                TpOutcome.Complete
            } else {
                TpOutcome.Progress
            }
        }

        private fun abort() {
            active = false
            received = 0
            expected = 0
            pgn = 0
        }
    }
}
