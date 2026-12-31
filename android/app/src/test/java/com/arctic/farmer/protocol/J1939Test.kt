package com.arctic.farmer.protocol

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class J1939Test {
    @Test
    fun pdu1PgnHasZeroLowByte() {
        // 0x18EAFF00：priority 6, PF 0xEA, PS 0xFF（DA）, SA 0
        val info = J1939.parseExtId(0x18EAFF00L)
        assertEquals(6, info.priority)
        assertEquals(0xEA, info.pduFormat)
        assertEquals(0x00EA00, info.pgn)
        assertEquals(0xFF, info.da)
        assertEquals(0, info.sa)
    }

    @Test
    fun pdu2PgnIncludesGroupExtension() {
        // 0x18FEF100：PF 0xFE（≥240）→ PGN 0x00FEF1
        val info = J1939.parseExtId(0x18FEF100L)
        assertEquals(0x00FEF1, info.pgn)
        assertNull(info.da)
        assertEquals(0, info.sa)
    }

    @Test
    fun buildIsInverseOfParse() {
        val id = J1939.buildExtId(6, 0x00FEF1, 0x22)
        val info = J1939.parseExtId(id)
        assertEquals(0x00FEF1, info.pgn)
        assertEquals(0x22, info.sa)
        assertEquals(6, info.priority)
        assertNull(info.da)

        val id2 = J1939.buildExtId(3, 0x00EA00, 0x11, 0xFF)
        val info2 = J1939.parseExtId(id2)
        assertEquals(0x00EA00, info2.pgn)
        assertEquals(0xFF, info2.da)
    }

    private fun bam(len: Int, target: Int): ByteArray {
        val d = ByteArray(8) { 0xFF.toByte() }
        d[0] = 0x20
        d[1] = (len and 0xFF).toByte()
        d[2] = ((len ushr 8) and 0xFF).toByte()
        d[3] = ((len + 6) / 7).toByte()
        d[5] = (target and 0xFF).toByte()
        d[6] = ((target ushr 8) and 0xFF).toByte()
        d[7] = ((target ushr 16) and 0xFF).toByte()
        return d
    }

    private fun dt(seq: Int, bytes: ByteArray): ByteArray {
        val d = ByteArray(8)
        d[0] = seq.toByte()
        bytes.copyInto(d, 1)
        return d
    }

    @Test
    fun reassembleBam() {
        val target = 0x00FEF1
        val payload = ByteArray(20) { it.toByte() }
        val idCm = J1939.buildExtId(6, J1939.PGN_TP_CM, 0x33)
        val idDt = J1939.buildExtId(6, J1939.PGN_TP_DT, 0x33)
        val tp = J1939.TpReceiver()

        val started = tp.onFrame(idCm, bam(payload.size, target)) as J1939.TpOutcome.Started
        assertEquals(target, started.pgn)
        assertEquals(0x33, started.sa)
        assertEquals(20, started.len)

        // 20 字节 → 3 包（7 + 7 + 6）
        var i = 0
        var seq = 1
        while (i < payload.size) {
            val n = minOf(7, payload.size - i)
            val out = tp.onFrame(idDt, dt(seq, payload.copyOfRange(i, i + n)))
            i += 7
            seq++
            if (i < payload.size) {
                assertTrue(out is J1939.TpOutcome.Progress)
            } else {
                assertTrue(out is J1939.TpOutcome.Complete)
            }
        }
        assertArrayEquals(payload, tp.payload())
        assertTrue(!tp.isActive())
    }

    @Test
    fun badSequenceAborts() {
        val tp = J1939.TpReceiver()
        val idCm = J1939.buildExtId(6, J1939.PGN_TP_CM, 0x33)
        val idDt = J1939.buildExtId(6, J1939.PGN_TP_DT, 0x33)
        tp.onFrame(idCm, bam(20, 0x00FEF1))
        // 序号应该从 1 开始，这里故意发 2 → abort
        val out = tp.onFrame(idDt, dt(2, byteArrayOf(1, 2, 3)))
        assertTrue(out is J1939.TpOutcome.Aborted)
        assertTrue(!tp.isActive())
    }

    @Test
    fun invalidLengthDoesNotStartSession() {
        val tp = J1939.TpReceiver()
        val idCm = J1939.buildExtId(6, J1939.PGN_TP_CM, 0x33)
        val out = tp.onFrame(idCm, bam(0, 0x00FEF1))
        assertTrue(out is J1939.TpOutcome.Aborted)
        assertTrue(!tp.isActive())
    }
}
