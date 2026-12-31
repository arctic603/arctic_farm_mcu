package com.arctic.farmer.protocol

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionTest {
    private fun linkCanFrame(bus: Int, frame: CanFrame): ByteArray =
        Slip.encode(Link.build(Link.Msg.CAN_FRAME, 0, 0, CanFrame.encodePayload(bus, frame)))

    @Test
    fun feedsLinkCanFrameInOddChunks() {
        val data = byteArrayOf(0x10, 0x7D, 0x86.toByte(), 0xEC.toByte(), 0x12, 0x00, 0x04, 0x86.toByte())
        val frame = CanFrame(J1939.buildExtId(6, Signals.PGN_EEC1, 0), data, extended = true)
        val wire = linkCanFrame(0, frame)
        val session = Session()
        val events = ArrayList<ProtoEvent>()
        var i = 0
        while (i < wire.size) {
            // 故意按 7 字节乱切（模拟 BLE/TCP 每次读到任意长度）
            val n = minOf(7, wire.size - i)
            session.feedBytes(wire.copyOfRange(i, i + n)) { events.add(it) }
            i += n
        }
        assertEquals(1, session.goodFrames)
        val j = events.filterIsInstance<ProtoEvent.J1939Data>()
        assertEquals(1, j.size)
        assertEquals(Signals.PGN_EEC1, j[0].pgn)
        val rpm = Signals.decode(j[0].pgn, j[0].data).firstOrNull { it.first == Signal.RPM }?.second
        assertNotNull(rpm)
        assertEquals(605.5, rpm!!, 1e-9)
    }

    @Test
    fun statusAdcAndAckEvents() {
        val session = Session()
        val events = ArrayList<ProtoEvent>()

        // STATUS：uptime = 5，CAN1 bus-off 标志位
        val statusPayload = ByteArray(23)
        statusPayload[0] = 5
        statusPayload[16] = 0x04
        session.feedBytes(Slip.encode(Link.build(Link.Msg.STATUS, 0, 0, statusPayload))) { events.add(it) }

        // ADC：12000 mV（电瓶），0，0
        val adc = ByteArray(6)
        adc[0] = (12000 and 0xFF).toByte()
        adc[1] = ((12000 shr 8) and 0xFF).toByte()
        session.feedBytes(Slip.encode(Link.build(Link.Msg.ADC_SNAPSHOT, 0, 1, adc))) { events.add(it) }

        // ACK：TX_CAN_FRAME OK detail 8
        session.feedBytes(
            Slip.encode(Link.build(Link.Msg.CMD_ACK, 0, 2, byteArrayOf(0x11, 0, 8, 0))),
        ) { events.add(it) }

        val st = events.filterIsInstance<ProtoEvent.Status>().single().status
        assertEquals(5L, st.uptimeS)
        assertTrue(st.can1BusOff)

        val a = events.filterIsInstance<ProtoEvent.Adc>().single()
        assertEquals(12000, a.channelsMv[0])

        val ack = events.filterIsInstance<ProtoEvent.Ack>().single().ack
        assertEquals(Link.Cmd.TX_CAN_FRAME, ack.cmd)
        assertEquals(Link.AckStatus.OK, ack.status)
        assertEquals(8, ack.detail)
    }

    @Test
    fun singleFrameDm1YieldsOneDtc() {
        val data = byteArrayOf(0x01, 0x00, 0x64, 0x00, 0x01, 0x05, 0xFF.toByte(), 0xFF.toByte())
        val frame = CanFrame(J1939.buildExtId(6, J1939.PGN_DM1, 0), data, extended = true)
        val session = Session()
        val events = ArrayList<ProtoEvent>()
        session.feedBytes(linkCanFrame(0, frame)) { events.add(it) }
        val j = events.filterIsInstance<ProtoEvent.J1939Data>().single()
        assertEquals(J1939.PGN_DM1, j.pgn)
        val dm = Dm.parse(j.data)!!
        assertEquals(Lamp.ON, dm.lamps.mil)
        val dtcs = dm.dtcs()
        assertEquals(1, dtcs.size)
        assertEquals(100, dtcs[0].spn)
    }

    @Test
    fun dm1WithTwoDtcsArrivesThroughTp() {
        val payload = byteArrayOf(0x11, 0x00, 0x6E, 0x00, 0x00, 0x02, 0x64, 0x00, 0x01, 0x01)
        val sa = 0x33
        val bam = ByteArray(8) { 0xFF.toByte() }
        bam[0] = 0x20
        bam[1] = payload.size.toByte()
        bam[2] = ((payload.size ushr 8) and 0xFF).toByte()
        bam[3] = 2
        bam[5] = (J1939.PGN_DM1 and 0xFF).toByte()
        bam[6] = ((J1939.PGN_DM1 ushr 8) and 0xFF).toByte()
        bam[7] = ((J1939.PGN_DM1 ushr 16) and 0xFF).toByte()

        val session = Session()
        val events = ArrayList<ProtoEvent>()
        session.feedBytes(
            linkCanFrame(0, CanFrame(J1939.buildExtId(6, J1939.PGN_TP_CM, sa), bam, extended = true)),
        ) { events.add(it) }

        val dt1 = ByteArray(8)
        dt1[0] = 1
        payload.copyInto(dt1, 1, 0, 7)
        val dt2 = ByteArray(8)
        dt2[0] = 2
        payload.copyInto(dt2, 1, 7, 10)

        session.feedBytes(
            linkCanFrame(0, CanFrame(J1939.buildExtId(6, J1939.PGN_TP_DT, sa), dt1, extended = true)),
        ) { events.add(it) }
        // 中间包不产生 J1939Data
        assertTrue(events.filterIsInstance<ProtoEvent.J1939Data>().isEmpty())

        session.feedBytes(
            linkCanFrame(0, CanFrame(J1939.buildExtId(6, J1939.PGN_TP_DT, sa), dt2, extended = true)),
        ) { events.add(it) }
        val j = events.filterIsInstance<ProtoEvent.J1939Data>().single()
        assertEquals(J1939.PGN_DM1, j.pgn)
        assertEquals(sa, j.sa)
        assertEquals(10, j.data.size)
        assertEquals(2, Dm.parse(j.data)!!.dtcs().size)
    }

    @Test
    fun bogusLinkFrameCountsCrcError() {
        val session = Session()
        val raw = Link.build(Link.Msg.STATUS, 0, 0, ByteArray(23))
        raw[raw.size - 1] = (raw[raw.size - 1].toInt() xor 1).toByte()
        val events = ArrayList<ProtoEvent>()
        session.feedBytes(Slip.encode(raw)) { events.add(it) }
        assertEquals(1, session.crcErrors)
        assertEquals(0, session.goodFrames)
        assertTrue(events.isEmpty())
    }

    @Test
    fun pingEncodesAsSlipLinkCommand() {
        val session = Session()
        val wire = session.ping()
        val dec = Slip.Decoder()
        var frame: ByteArray? = null
        for (b in wire) {
            dec.push(b.toInt())?.let { frame = it }
        }
        assertNotNull(frame)
        val f = Link.parse(frame!!)!!
        assertEquals(Link.Msg.COMMAND, f.msgType)
        assertEquals(1, f.payload.size)
        assertEquals(Link.Cmd.PING.toByte(), f.payload[0])
    }

    @Test
    fun otherBusOrStandardFrameIsNotJ1939() {
        val data = byteArrayOf(0x10, 0x7D, 0x86.toByte(), 0xEC.toByte(), 0x12, 0x00, 0x04, 0x86.toByte())
        val ext = CanFrame(J1939.buildExtId(6, Signals.PGN_EEC1, 0), data, extended = true)
        val session = Session()
        val events = ArrayList<ProtoEvent>()
        session.feedCan(1, ext) { events.add(it) } // CAN2 不参与 J1939
        session.feedBytes(linkCanFrame(0, CanFrame(0x123, data, extended = false))) { events.add(it) }
        assertTrue(events.filterIsInstance<ProtoEvent.J1939Data>().isEmpty())
        assertTrue(events.any { it is ProtoEvent.CanSeen })
    }
}
