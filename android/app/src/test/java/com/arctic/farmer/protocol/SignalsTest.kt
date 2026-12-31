package com.arctic.farmer.protocol

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SignalsTest {
    private fun valOf(pgn: Int, data: ByteArray, sig: Signal): Double? =
        Signals.decode(pgn, data).firstOrNull { it.first == sig }?.second

    @Test
    fun eec1EngineSpeedIs0125RpmPerBit() {
        // 与 vci-bridge signals.rs 同一帧：0x12EC = 4844 → 605.5 r/min
        val d = byteArrayOf(0x10, 0x7D, 0x86.toByte(), 0xEC.toByte(), 0x12, 0x00, 0x04, 0x86.toByte())
        val v = valOf(Signals.PGN_EEC1, d, Signal.RPM)
        assertNotNull(v)
        assertEquals(605.5, v!!, 1e-9)
    }

    @Test
    fun et1CoolantAndOilTemp() {
        val d = byteArrayOf(0x50, 0x00, 0x10, 0x27, 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte())
        assertEquals(40.0, valOf(Signals.PGN_ET1, d, Signal.COOLANT)!!, 1e-9)
        assertEquals(39.5, valOf(Signals.PGN_ET1, d, Signal.OIL_TEMP)!!, 1e-9)
    }

    @Test
    fun ccvs1SpeedIs1Over256KmhPerBit() {
        val d = byteArrayOf(0x00, 0x34, 0x12, 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte())
        assertEquals(18.203125, valOf(Signals.PGN_CCVS1, d, Signal.SPEED)!!, 1e-9)
    }

    @Test
    fun lfe1FuelRateIs005LhPerBit() {
        val d = byteArrayOf(0x64, 0x00, 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte())
        assertEquals(5.0, valOf(Signals.PGN_LFE1, d, Signal.FUEL_RATE)!!, 1e-9)
    }

    @Test
    fun eflP1OilPressureIs4KpaPerBit() {
        val d = byteArrayOf(0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0x64, 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte())
        assertEquals(400.0, valOf(Signals.PGN_EFL_P1, d, Signal.OIL_PRESSURE)!!, 1e-9)
    }

    @Test
    fun ehEngineHoursIs005hPerBit() {
        val d = byteArrayOf(0x10, 0x27, 0x00, 0x00, 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte())
        assertEquals(500.0, valOf(Signals.PGN_EH, d, Signal.ENGINE_HOURS)!!, 1e-9)
    }

    @Test
    fun allOnesMeansNotAvailable() {
        val ff = ByteArray(8) { 0xFF.toByte() }
        assertTrue(Signals.decode(Signals.PGN_EEC1, ff).isEmpty())
        assertTrue(Signals.decode(Signals.PGN_ET1, ff).isEmpty())
        assertTrue(Signals.decode(Signals.PGN_CCVS1, ff).isEmpty())
        assertTrue(Signals.decode(Signals.PGN_LFE1, ff).isEmpty())
        assertTrue(Signals.decode(Signals.PGN_EFL_P1, ff).isEmpty())
        assertTrue(Signals.decode(Signals.PGN_EH, ff).isEmpty())
    }

    @Test
    fun shortPayloadAndUnknownPgnAreSafe() {
        assertTrue(Signals.decode(Signals.PGN_EEC1, byteArrayOf(0, 1)).isEmpty())
        assertTrue(Signals.decode(Signals.PGN_EH, byteArrayOf(0x10, 0x27)).isEmpty())
        assertTrue(Signals.decode(J1939.PGN_DM1, ByteArray(8)).isEmpty())
        assertTrue(Signals.decode(Signals.PGN_ET1, ByteArray(0)).isEmpty())
        // ET1 只有前 4 字节也能解
        val d = byteArrayOf(0x50, 0x00, 0x10, 0x27)
        assertEquals(40.0, valOf(Signals.PGN_ET1, d, Signal.COOLANT)!!, 1e-9)
        assertNull(valOf(Signals.PGN_EEC1, d, Signal.RPM))
    }
}
