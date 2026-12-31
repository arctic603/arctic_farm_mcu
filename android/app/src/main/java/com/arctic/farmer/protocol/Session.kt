package com.arctic.farmer.protocol

/** 协议会话产生的事件（用户端只消费其中一部分）。 */
sealed interface ProtoEvent {
    /** 原始 CAN 帧（本 APP 不展示，保留给诊断/后续扩展）。 */
    class CanSeen(val bus: Int, val frame: CanFrame) : ProtoEvent

    /** J1939 报文（单帧或 TP 重组完成）。 */
    class J1939Data(val pgn: Int, val sa: Int, val data: ByteArray) : ProtoEvent

    /** STATUS 心跳。 */
    class Status(val status: Link.Status) : ProtoEvent

    /** 命令应答。 */
    class Ack(val ack: Link.Ack) : ProtoEvent

    /** ADC 快照，单位毫伏（channels[0] = 电瓶电压）。 */
    class Adc(val channelsMv: IntArray) : ProtoEvent
}

/**
 * 上位机协议会话：SLIP 字节流 → link 帧 → CAN / J1939（含 TP）事件。
 * 与 `vci-bridge::Session` 的分流规则一致，但只保留用户端需要的部分
 * （不解析 ISO-TP/UDS，也不发流控帧）。
 *
 * 线程约定：实例不是线程安全的，同一个实例只在一个协程里用。
 */
class Session {
    private val slip = Slip.Decoder()
    private val tp = J1939.TpReceiver()
    private var tpLastPgn = 0
    private var txSeq = 0

    var goodFrames = 0
        private set
    var crcErrors = 0
        private set
    val slipErrors: Int get() = slip.errors

    /** 喂任意长度字节块（BLE / TCP 每次读到的字节数不固定，帧边界由 SLIP 决定）。 */
    fun feedBytes(bytes: ByteArray, onEvent: (ProtoEvent) -> Unit) {
        for (b in bytes) {
            val frame = slip.push(b.toInt()) ?: continue
            onLinkFrame(frame, onEvent)
        }
    }

    /** 直接喂一帧 CAN（演示模式 / 单测用），走与 link 通道完全相同的 J1939 分流。 */
    fun feedCan(bus: Int, frame: CanFrame, onEvent: (ProtoEvent) -> Unit) {
        dispatchCan(bus, frame, onEvent)
    }

    /** 构造一条下行命令的线上字节（含 SLIP 编码）。 */
    fun command(cmd: Int, args: ByteArray = ByteArray(0)): ByteArray {
        val payload = ByteArray(1 + args.size)
        payload[0] = cmd.toByte()
        args.copyInto(payload, 1)
        return Slip.encode(Link.build(Link.Msg.COMMAND, 0, txSeq++ and 0xFFFF, payload))
    }

    /** PING：让设备立刻回一帧 STATUS。 */
    fun ping(): ByteArray = command(Link.Cmd.PING)

    private fun onLinkFrame(frame: ByteArray, onEvent: (ProtoEvent) -> Unit) {
        val f = Link.parse(frame)
        if (f == null) {
            crcErrors++
            return
        }
        goodFrames++
        when (f.msgType) {
            Link.Msg.CAN_FRAME -> {
                val (bus, cf) = CanFrame.decodePayload(f.payload) ?: return
                dispatchCan(bus, cf, onEvent)
            }
            Link.Msg.ADC_SNAPSHOT -> {
                val p = f.payload
                val n = p.size / 2
                val ch = IntArray(n) { le16(p, it * 2) }
                onEvent(ProtoEvent.Adc(ch))
            }
            Link.Msg.STATUS -> Link.Status.decode(f.payload)?.let { onEvent(ProtoEvent.Status(it)) }
            Link.Msg.CMD_ACK -> Link.Ack.decode(f.payload)?.let { onEvent(ProtoEvent.Ack(it)) }
            else -> Unit // K 线等：用户端不关心
        }
    }

    private fun dispatchCan(bus: Int, frame: CanFrame, onEvent: (ProtoEvent) -> Unit) {
        onEvent(ProtoEvent.CanSeen(bus, frame))
        // 用户端只看 CAN1 上的 J1939（29 位扩展帧、非远程帧）
        if (bus != 0 || !frame.extended || frame.rtr) return
        handleJ1939(frame, onEvent)
    }

    private fun handleJ1939(frame: CanFrame, onEvent: (ProtoEvent) -> Unit) {
        val id = frame.id
        val data = frame.data
        when (val out = tp.onFrame(id, data)) {
            is J1939.TpOutcome.Started -> {
                tpLastPgn = out.pgn
            }
            J1939.TpOutcome.Complete -> {
                onEvent(ProtoEvent.J1939Data(tpLastPgn, tp.sa, tp.payload()))
            }
            J1939.TpOutcome.Progress -> Unit
            J1939.TpOutcome.Ignored -> {
                val info = J1939.parseExtId(id)
                onEvent(ProtoEvent.J1939Data(info.pgn, info.sa, data))
            }
            is J1939.TpOutcome.Aborted -> Unit
        }
    }
}
