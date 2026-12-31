package com.arctic.farmer.protocol

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class LinkTest {
    @Test
    fun crcKnownVector() {
        // CRC-16/CCITT-FALSE("123456789") = 0x29B1
        assertEquals(0x29B1, Link.crc16("123456789".toByteArray(Charsets.US_ASCII)))
    }

    @Test
    fun buildParseRoundtrip() {
        val payload = byteArrayOf(0xDE.toByte(), 0xAD.toByte(), 0xBE.toByte(), 0xEF.toByte())
        val raw = Link.build(Link.Msg.CAN_FRAME, 0x01, 0x1234, payload)
        assertEquals(Link.HEADER_LEN + 4 + 2, raw.size)
        val f = Link.parse(raw)
        assertNotNull(f)
        f!!
        assertEquals(Link.Msg.CAN_FRAME, f.msgType)
        assertEquals(0x01, f.flags)
        assertEquals(0x1234, f.seq)
        assertArrayEquals(payload, f.payload)
    }

    @Test
    fun rejectsBadMagicBadCrcAndTruncated() {
        val raw = Link.build(Link.Msg.STATUS, 0, 0, ByteArray(0))
        val badMagic = raw.copyOf()
        badMagic[0] = 0
        assertNull(Link.parse(badMagic))

        val badCrc = Link.build(Link.Msg.STATUS, 0, 1, byteArrayOf(1, 2, 3))
        badCrc[badCrc.size - 1] = (badCrc[badCrc.size - 1].toInt() xor 0xFF).toByte()
        assertNull(Link.parse(badCrc))

        assertNull(Link.parse(raw.copyOf(raw.size - 1)))
        assertNull(Link.parse(ByteArray(5)))
    }

    @Test
    fun status23ByteLayout() {
        // 与 vci-core link.rs 的 status_layout_is_stable 同一组字节
        val buf = byteArrayOf(
            0x44, 0x33, 0x22, 0x11,
            0x88.toByte(), 0x77, 0x66, 0x55,
            0xCC.toByte(), 0xBB.toByte(), 0xAA.toByte(), 0x99.toByte(),
            0x00, 0xFF.toByte(), 0xEE.toByte(), 0xDD.toByte(),
            0x5A,
            0x34, 0x12,
            0x78, 0x56,
            0x00, 0x00,
        )
        val s = Link.Status.decode(buf)
        assertNotNull(s)
        s!!
        assertEquals(0x11223344L, s.uptimeS)
        assertEquals(0x55667788L, s.can1Rx)
        assertEquals(0x99AABBCCL, s.can2Rx)
        assertEquals(0xDDEEFF00L, s.klineRx)
        assertEquals(0x5A, s.flags)
        assertEquals(0x1234, s.slipErrors)
        assertEquals(0x5678, s.txDrop)
        // 旧版 27 字节 / 不足 23 字节都拒绝
        assertNull(Link.Status.decode(ByteArray(20)))
    }

    @Test
    fun ackDecode() {
        val a = Link.Ack.decode(byteArrayOf(0x11, 0x00, 0x08, 0x00))
        assertNotNull(a)
        a!!
        assertEquals(Link.Cmd.TX_CAN_FRAME, a.cmd)
        assertEquals(Link.AckStatus.OK, a.status)
        assertEquals(8, a.detail)
        assertNull(Link.Ack.decode(byteArrayOf(0, 0, 0)))
    }
}
