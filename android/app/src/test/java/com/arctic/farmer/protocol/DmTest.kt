package com.arctic.farmer.protocol

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class DmTest {
    private val dtc1 = byteArrayOf(0x64, 0x00, 0x01, 0x05) // SPN 100 FMI 1 OC 5 CM 0

    @Test
    fun parseSingleDtc() {
        val data = byteArrayOf(0x01, 0x00) + dtc1
        val dm = Dm.parse(data)
        assertNotNull(dm)
        dm!!
        assertEquals(Lamp.ON, dm.lamps.mil)
        assertEquals(Lamp.OFF, dm.lamps.red)
        assertEquals(Lamp.OFF, dm.lamps.amber)
        assertEquals(Lamp.OFF, dm.lamps.protect)
        val list = dm.dtcs()
        assertEquals(1, list.size)
        assertEquals(100, list[0].spn)
        assertEquals(1, list[0].fmi)
        assertEquals(5, list[0].oc)
        assertEquals(false, list[0].cm)
    }

    @Test
    fun lampsDecodeAllFour() {
        // 0b11_01_00_01：protect=NA, amber=On, red=Off, mil=On
        val dm = Dm.parse(byteArrayOf(0b11010001.toByte(), 0x00))!!
        assertEquals(Lamp.ON, dm.lamps.mil)
        assertEquals(Lamp.OFF, dm.lamps.red)
        assertEquals(Lamp.ON, dm.lamps.amber)
        assertEquals(Lamp.NOT_AVAILABLE, dm.lamps.protect)
    }

    @Test
    fun parseMultipleDtcsAndTrailingFragment() {
        val data = byteArrayOf(0x05, 0x00) +
            byteArrayOf(0x64, 0x00, 0x01, 0x03) + // 100 / 1 / 3
            byteArrayOf(0x6E, 0x00, 0x00, 0x01) + // 110 / 0 / 1
            byteArrayOf(0xBE.toByte(), 0x00, 0x08, 0x02) + // 190 / 8 / 2
            byteArrayOf(0xAA.toByte(), 0xBB.toByte()) // 不足 4 字节的尾巴
        val dm = Dm.parse(data)!!
        val list = dm.dtcs()
        assertEquals(3, list.size)
        assertEquals(100, list[0].spn)
        assertEquals(110, list[1].spn)
        assertEquals(190, list[2].spn)
        assertEquals(8, list[2].fmi)
        assertEquals(2, list[2].oc)
    }

    @Test
    fun shortPayloadIsRejected() {
        assertNull(Dm.parse(ByteArray(0)))
        assertNull(Dm.parse(byteArrayOf(0x01)))
        // 只有灯、没有 DTC：合法，0 条
        val dm = Dm.parse(byteArrayOf(0x00, 0x00))!!
        assertEquals(0, dm.dtcs().size)
    }

    @Test
    fun spnAndFmiTables() {
        assertEquals("机油压力", spnName(100))
        assertEquals("冷却液温度", spnName(110))
        assertEquals("发动机转速", spnName(190))
        assertNull(spnName(999999))
        assertEquals("数值超上限（最严重）", fmiText(0))
        assertEquals("数值低于下限（最严重）", fmiText(1))
        assertEquals("条件存在", fmiText(31))
        assertEquals("未知", fmiText(200))
    }
}
