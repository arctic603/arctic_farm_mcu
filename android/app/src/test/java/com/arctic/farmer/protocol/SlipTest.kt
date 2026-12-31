package com.arctic.farmer.protocol

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SlipTest {
    private fun decodeAll(wire: ByteArray): ByteArray? {
        val dec = Slip.Decoder()
        var got: ByteArray? = null
        for (b in wire) {
            dec.push(b.toInt())?.let { got = it }
        }
        return got
    }

    @Test
    fun roundtripPlain() {
        val wire = Slip.encode(byteArrayOf(1, 2, 3))
        assertArrayEquals(byteArrayOf(Slip.END.toByte(), 1, 2, 3, Slip.END.toByte()), wire)
        assertArrayEquals(byteArrayOf(1, 2, 3), decodeAll(wire))
    }

    @Test
    fun roundtripEscaped() {
        val src = byteArrayOf(Slip.END.toByte(), Slip.ESC.toByte(), 0, Slip.END.toByte(), Slip.ESC.toByte())
        val wire = Slip.encode(src)
        val expect = byteArrayOf(
            Slip.END.toByte(),
            Slip.ESC.toByte(), Slip.ESC_END.toByte(),
            Slip.ESC.toByte(), Slip.ESC_ESC.toByte(),
            0,
            Slip.ESC.toByte(), Slip.ESC_END.toByte(),
            Slip.ESC.toByte(), Slip.ESC_ESC.toByte(),
            Slip.END.toByte(),
        )
        assertArrayEquals(expect, wire)
        assertArrayEquals(src, decodeAll(wire))
    }

    @Test
    fun consecutiveEndsAreEmptyFrames() {
        val dec = Slip.Decoder()
        assertNull(dec.push(Slip.END))
        assertNull(dec.push(Slip.END))
        assertNull(dec.push(Slip.END))
        assertEquals(0, dec.frames)
    }

    @Test
    fun badEscapeKeepsByte() {
        val dec = Slip.Decoder()
        dec.push(Slip.END)
        dec.push(0x01)
        dec.push(Slip.ESC)
        dec.push(0x99)
        val out = dec.push(Slip.END)
        assertArrayEquals(byteArrayOf(0x01, 0x99.toByte()), out)
        assertEquals(1, dec.errors)
        assertEquals(1, dec.frames)
    }

    @Test
    fun overflowDropsFrameUntilNextEnd() {
        val dec = Slip.Decoder()
        dec.push(Slip.END)
        repeat(Slip.MAX_FRAME + 10) {
            assertNull(dec.push(0x55))
        }
        assertNull(dec.push(Slip.END))
        assertEquals(1, dec.errors)
        assertEquals(0, dec.frames)
    }

    @Test
    fun twoFramesBackToBack() {
        val wire = Slip.encode(byteArrayOf(0xAA.toByte())) + Slip.encode(byteArrayOf(0xBB.toByte(), 0xCC.toByte()))
        val dec = Slip.Decoder()
        val frames = ArrayList<ByteArray>()
        for (b in wire) {
            dec.push(b.toInt())?.let { frames.add(it) }
        }
        assertEquals(2, frames.size)
        assertArrayEquals(byteArrayOf(0xAA.toByte()), frames[0])
        assertArrayEquals(byteArrayOf(0xBB.toByte(), 0xCC.toByte()), frames[1])
    }
}
