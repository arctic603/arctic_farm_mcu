package com.arctic.farmer

import android.app.Application
import android.content.Context
import android.net.Uri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.arctic.farmer.protocol.CanFrame
import com.arctic.farmer.protocol.Dm
import com.arctic.farmer.protocol.J1939
import com.arctic.farmer.protocol.Lamps
import com.arctic.farmer.protocol.ProtoEvent
import com.arctic.farmer.protocol.Session
import com.arctic.farmer.protocol.Signal
import com.arctic.farmer.protocol.Signals
import com.arctic.farmer.protocol.fmiText
import com.arctic.farmer.protocol.spnName
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.io.IOException
import java.net.ConnectException
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import kotlin.math.abs
import kotlin.math.sin
import kotlin.coroutines.coroutineContext

/** 连接状态（用户端只分三种）。 */
enum class ConnState { DISCONNECTED, CONNECTING, CONNECTED }

/** 一条故障（按用户能看懂的方式呈现）。 */
data class FaultItem(val spn: Int, val fmi: Int, val oc: Int, val cm: Boolean) {
    /** 系统 / 部件名（中文）。未知 SPN 用中性文案，不露 SPN 编号。 */
    val title: String get() = spnName(spn) ?: "其他故障"
    /** 故障现象（FMI 中文）。 */
    val detail: String get() = fmiText(fmi)
}

/** 整个界面用的状态快照（不可变，Compose 直接读）。 */
data class UiState(
    val conn: ConnState = ConnState.DISCONNECTED,
    val connNote: String = "",
    val linkAlive: Boolean = false,
    val demo: Boolean = false,
    val host: String = "192.168.4.1:9000",
    // ---- 仪表量（null = 还没有数据）----
    val rpm: Float? = null,
    val coolantC: Float? = null,
    val oilTempC: Float? = null,
    val speedKmh: Float? = null,
    val fuelRateLh: Float? = null,
    val oilPressureKpa: Float? = null,
    val engineHours: Float? = null,
    val vbatV: Float? = null,
    // ---- 故障 ----
    val lamps: Lamps = Lamps.off(),
    val hasDm1: Boolean = false,
    val activeFaults: List<FaultItem> = emptyList(),
    val historyFaults: List<FaultItem> = emptyList(),
    val can1BusOff: Boolean = false,
    // ---- 回放提示 ----
    val replayNote: String = "",
)

/**
 * 用户端页面的状态机 + 数据源。
 *
 * 数据源三种：
 * - 真机：TCP 连 ESP32 透传（默认 192.168.4.1:9000），断线自动重连；
 * - 演示：本地生成模拟 CAN 帧喂同一个 Session（不接硬件也能看界面）；
 * - 回放：把 .bin 录像文件喂同一个 Session（开发调试用）。
 */
class FarmerViewModel(app: Application) : AndroidViewModel(app) {
    private val prefs = app.getSharedPreferences("farmer", Context.MODE_PRIVATE)
    private val _ui = MutableStateFlow(
        UiState(host = prefs.getString(KEY_HOST, "192.168.4.1:9000") ?: "192.168.4.1:9000"),
    )
    val ui: StateFlow<UiState> = _ui.asStateFlow()

    private var job: Job? = null
    private var socket: Socket? = null
    @Volatile
    private var wantConnected = false

    init {
        if (prefs.getBoolean(KEY_DEMO, false)) startDemo()
    }

    /** 用户点「连接」。解析地址并开始（或重连）TCP 数据源。 */
    fun connect(hostText: String) {
        val parsed = parseHost(hostText)
        if (parsed == null) {
            _ui.update { it.copy(connNote = "地址格式不对，示例：192.168.4.1:9000") }
            return
        }
        prefs.edit().putString(KEY_HOST, hostText.trim()).putBoolean(KEY_DEMO, false).apply()
        wantConnected = true
        startReal(parsed.first, parsed.second)
    }

    /** 用户点「断开」。 */
    fun disconnect() {
        wantConnected = false
        stopJobs()
        resetVehicle()
        _ui.update {
            it.copy(
                conn = ConnState.DISCONNECTED,
                connNote = "",
                linkAlive = false,
                demo = false,
                replayNote = "",
            )
        }
        prefs.edit().putBoolean(KEY_DEMO, false).apply()
    }

    /** 演示模式开关。 */
    fun setDemo(on: Boolean) {
        prefs.edit().putBoolean(KEY_DEMO, on).apply()
        wantConnected = false
        if (on) {
            startDemo()
        } else {
            stopJobs()
            resetVehicle()
            _ui.update {
                it.copy(
                    conn = ConnState.DISCONNECTED,
                    connNote = "",
                    linkAlive = false,
                    demo = false,
                    replayNote = "",
                )
            }
        }
    }

    /** 回放一个录像文件（.bin，就是串口/TCP 抓到的原始字节）。 */
    fun replay(uri: Uri) {
        wantConnected = false
        stopJobs()
        resetVehicle()
        val app = getApplication<Application>()
        _ui.update {
            it.copy(
                conn = ConnState.DISCONNECTED,
                demo = false,
                connNote = "",
                linkAlive = false,
                replayNote = "正在回放…",
            )
        }
        job = viewModelScope.launch(Dispatchers.IO) {
            val session = Session()
            var total = 0
            try {
                val stream = app.contentResolver.openInputStream(uri)
                    ?: throw IOException("无法打开文件")
                stream.use { ins ->
                    val buf = ByteArray(8192)
                    val events = ArrayList<ProtoEvent>()
                    while (true) {
                        val n = ins.read(buf)
                        if (n <= 0) break
                        total += n
                        events.clear()
                        session.feedBytes(buf.copyOf(n)) { events.add(it) }
                        for (e in events) applyEvent(e)
                    }
                }
                _ui.update { it.copy(replayNote = "回放完成：共 $total 字节") }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                _ui.update { it.copy(replayNote = "回放失败：${e.message ?: e.javaClass.simpleName}") }
            }
        }
    }

    override fun onCleared() {
        wantConnected = false
        stopJobs()
        super.onCleared()
    }

    // ------------------------------------------------------------------
    // 数据源
    // ------------------------------------------------------------------

    private fun startReal(host: String, port: Int) {
        stopJobs()
        resetVehicle()
        val session = Session()
        job = viewModelScope.launch(Dispatchers.IO) {
            var first = true
            while (isActive && wantConnected) {
                _ui.update {
                    it.copy(
                        conn = ConnState.CONNECTING,
                        demo = false,
                        linkAlive = false,
                        replayNote = "",
                        connNote = if (first) "正在连接 $host:$port…" else "连接已断开，正在重连…",
                    )
                }
                first = false
                try {
                    Socket().use { sock ->
                        socket = sock
                        sock.tcpNoDelay = true
                        sock.connect(InetSocketAddress(host, port), 3000)
                        sock.soTimeout = 800
                        val out = sock.getOutputStream()
                        out.write(session.ping())
                        out.flush()
                        _ui.update { it.copy(conn = ConnState.CONNECTED, connNote = "") }
                        runReader(sock, session, System.currentTimeMillis())
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    if (isActive && wantConnected) {
                        _ui.update {
                            it.copy(
                                conn = ConnState.CONNECTING,
                                linkAlive = false,
                                connNote = "连接失败：${friendlyError(e)}",
                            )
                        }
                    }
                } finally {
                    socket = null
                }
                _ui.update { it.copy(linkAlive = false) }
                if (isActive && wantConnected) delay(2000)
            }
        }
    }

    private suspend fun runReader(sock: Socket, session: Session, connectedAt: Long) {
        val input = sock.getInputStream()
        val buf = ByteArray(2048)
        var lastStatus = 0L
        while (wantConnected && coroutineContext.isActive) {
            val n = try {
                input.read(buf)
            } catch (e: SocketTimeoutException) {
                0
            }
            val now = System.currentTimeMillis()
            if (n < 0) throw IOException("连接被设备关闭")
            if (n > 0) {
                val events = ArrayList<ProtoEvent>()
                session.feedBytes(buf.copyOf(n)) { events.add(it) }
                for (e in events) {
                    if (e is ProtoEvent.Status) lastStatus = now
                    applyEvent(e)
                }
            }
            if (lastStatus == 0L) {
                // 连上后 4 秒还没收到一帧 STATUS，当作无响应
                if (now - connectedAt > 4000) throw IOException("设备没有响应")
            } else if (now - lastStatus > 3500) {
                // STATUS 每秒一帧；3.5 秒没有 = 设备掉线 / 链路断
                _ui.update { it.copy(linkAlive = false) }
                throw IOException("设备心跳超时")
            }
        }
    }

    /** 演示模式：本地构造 J1939 帧喂同一个协议栈，界面上一切数据都走真实解析路径。 */
    private fun startDemo() {
        stopJobs()
        resetVehicle()
        val session = Session()
        _ui.update {
            it.copy(
                conn = ConnState.CONNECTED,
                connNote = "演示模式（模拟数据，未连接真实设备）",
                linkAlive = true,
                demo = true,
                replayNote = "",
            )
        }
        job = viewModelScope.launch(Dispatchers.Default) {
            var tick = 0
            while (isActive) {
                val t = tick * 0.5
                val rpm = 900.0 + 1400.0 * (0.5 + 0.5 * sin(t / 4.0))
                val speed = abs(sin(t / 7.0)) * 22.0
                val coolant = 72.0 + 10.0 * sin(t / 11.0)
                val oilTemp = 68.0 + 8.0 * sin(t / 13.0)
                val fuel = 4.0 + 5.0 * (0.5 + 0.5 * sin(t / 5.0))
                val oilP = 320.0 + 120.0 * (0.5 + 0.5 * sin(t / 3.0))
                val hours = 1234.5
                val vbat = 12.65f + 0.15f * sin(t / 9.0).toFloat()

                // EEC1：转速在字节 4-5（u16 LE，×0.125）
                sendDemo(session, Signals.PGN_EEC1, byteArrayOf(0, 0, 0, (rpm * 8).toInt().lo(), (rpm * 8).toInt().hi(), 0, 0, 0))
                // ET1：冷却液字节 1（+40），机油温度字节 3-4
                val coolRaw = (coolant + 40.0).toInt()
                val oilRaw = ((oilTemp + 273.0) * 32.0).toInt()
                sendDemo(session, Signals.PGN_ET1, byteArrayOf(coolRaw.toByte(), 0, oilRaw.lo(), oilRaw.hi(), 0, 0, 0, 0))
                // CCVS1：车速字节 2-3（×1/256）
                val spdRaw = (speed * 256.0).toInt()
                sendDemo(session, Signals.PGN_CCVS1, byteArrayOf(0, spdRaw.lo(), spdRaw.hi(), 0, 0, 0, 0, 0))
                // LFE1：燃油消耗字节 1-2（×0.05）
                val fuelRaw = (fuel * 20.0).toInt()
                sendDemo(session, Signals.PGN_LFE1, byteArrayOf(fuelRaw.lo(), fuelRaw.hi(), 0, 0, 0, 0, 0, 0))
                // EFL/P1：机油压力字节 4（×4 kPa）
                sendDemo(session, Signals.PGN_EFL_P1, byteArrayOf(0, 0, 0, (oilP / 4.0).toInt().toByte(), 0, 0, 0, 0))
                // EH：发动机小时字节 1-4（×0.05）
                val hRaw = (hours * 20.0).toInt()
                sendDemo(session, Signals.PGN_EH, byteArrayOf(hRaw.lo(), hRaw.hi(), 0, 0, 0, 0, 0, 0))
                // 电瓶电压走 ADC 快照（毫伏）
                applyEvent(ProtoEvent.Adc(intArrayOf((vbat * 1000).toInt(), 0, 0)))

                // DM1 每 2 秒（10 字节 = 2 条 DTC，走 BAM 多帧，顺便验证 TP 重组）
                if (tick % 4 == 0) {
                    val dm1 = byteArrayOf(
                        0x11, 0x00, // MIL 亮 + 黄色警告灯亮
                        0x6E.toByte(), 0x00, 0x00, 0x02, // SPN 110 冷却液温度 FMI 0（超上限）OC 2
                        0x64, 0x00, 0x01, 0x01, // SPN 100 机油压力 FMI 1（低于下限）OC 1
                    )
                    sendDemoTp(session, J1939.PGN_DM1, dm1)
                }
                tick++
                delay(500)
            }
        }
    }

    private fun Int.lo(): Byte = (this and 0xFF).toByte()
    private fun Int.hi(): Byte = ((this ushr 8) and 0xFF).toByte()

    private fun sendDemo(session: Session, pgn: Int, data: ByteArray) {
        val events = ArrayList<ProtoEvent>()
        session.feedCan(0, demoFrame(pgn, data)) { events.add(it) }
        events.forEach { applyEvent(it) }
    }

    /** 构造一帧 J1939 29 位扩展帧（源地址固定 0x00）。 */
    private fun demoFrame(pgn: Int, data: ByteArray, sa: Int = 0x00): CanFrame =
        CanFrame(id = J1939.buildExtId(6, pgn, sa), data = data, extended = true)

    /** 用 J1939 BAM 多帧发送一条长报文（> 8 字节）。 */
    private fun sendDemoTp(session: Session, targetPgn: Int, payload: ByteArray) {
        val bam = ByteArray(8) { 0xFF.toByte() }
        bam[0] = 0x20 // BAM
        bam[1] = payload.size.lo()
        bam[2] = payload.size.hi()
        bam[3] = ((payload.size + 6) / 7).toByte()
        bam[5] = targetPgn.lo()
        bam[6] = (targetPgn ushr 8).lo()
        bam[7] = (targetPgn ushr 16).lo()
        sendDemo(session, J1939.PGN_TP_CM, bam)

        var offset = 0
        var seq = 1
        while (offset < payload.size) {
            val dt = ByteArray(8)
            dt[0] = seq.toByte()
            val n = minOf(7, payload.size - offset)
            System.arraycopy(payload, offset, dt, 1, n)
            sendDemo(session, J1939.PGN_TP_DT, dt)
            offset += 7
            seq++
        }
    }

    // ------------------------------------------------------------------
    // 事件 → 状态
    // ------------------------------------------------------------------

    private fun applyEvent(e: ProtoEvent) {
        when (e) {
            is ProtoEvent.Status -> {
                val s = e.status
                _ui.update {
                    it.copy(
                        conn = ConnState.CONNECTED,
                        linkAlive = true,
                        can1BusOff = s.can1BusOff,
                    )
                }
            }
            is ProtoEvent.Adc -> {
                val v = e.channelsMv.firstOrNull() ?: return
                _ui.update { it.copy(vbatV = v / 1000f) }
            }
            is ProtoEvent.J1939Data -> applyJ1939(e.pgn, e.data)
            is ProtoEvent.Ack -> Unit
            is ProtoEvent.CanSeen -> Unit
        }
    }

    private fun applyJ1939(pgn: Int, data: ByteArray) {
        when (pgn) {
            J1939.PGN_DM1 -> {
                val dm = Dm.parse(data) ?: return
                val faults = dm.dtcs().map { FaultItem(it.spn, it.fmi, it.oc, it.cm) }
                _ui.update {
                    it.copy(lamps = dm.lamps, hasDm1 = true, activeFaults = faults)
                }
            }
            J1939.PGN_DM2 -> {
                val dm = Dm.parse(data) ?: return
                val faults = dm.dtcs().map { FaultItem(it.spn, it.fmi, it.oc, it.cm) }
                _ui.update { it.copy(historyFaults = faults) }
            }
            else -> {
                for ((sig, v) in Signals.decode(pgn, data)) {
                    _ui.update { st ->
                        when (sig) {
                            Signal.RPM -> st.copy(rpm = v.toFloat())
                            Signal.COOLANT -> st.copy(coolantC = v.toFloat())
                            Signal.OIL_TEMP -> st.copy(oilTempC = v.toFloat())
                            Signal.SPEED -> st.copy(speedKmh = v.toFloat())
                            Signal.FUEL_RATE -> st.copy(fuelRateLh = v.toFloat())
                            Signal.OIL_PRESSURE -> st.copy(oilPressureKpa = v.toFloat())
                            Signal.ENGINE_HOURS -> st.copy(engineHours = v.toFloat())
                        }
                    }
                }
            }
        }
    }

    private fun resetVehicle() {
        _ui.update {
            it.copy(
                rpm = null,
                coolantC = null,
                oilTempC = null,
                speedKmh = null,
                fuelRateLh = null,
                oilPressureKpa = null,
                engineHours = null,
                vbatV = null,
                lamps = Lamps.off(),
                hasDm1 = false,
                activeFaults = emptyList(),
                historyFaults = emptyList(),
                can1BusOff = false,
            )
        }
    }

    private fun stopJobs() {
        try {
            socket?.close()
        } catch (_: Exception) {
        }
        socket = null
        job?.cancel()
        job = null
    }

    private fun friendlyError(e: Exception): String = when (e) {
        is SocketTimeoutException -> "连接超时（确认手机已连接设备 WiFi 热点）"
        is ConnectException -> "无法连接（设备未上电，或手机不在设备热点上）"
        is UnknownHostException -> "找不到这个地址"
        is IOException -> e.message ?: "网络错误"
        else -> e.message ?: e.javaClass.simpleName
    }

    companion object {
        private const val KEY_HOST = "host"
        private const val KEY_DEMO = "demo"

        /** 解析 `host` 或 `host:port`；默认端口 9000。非法返回 null。 */
        fun parseHost(text: String): Pair<String, Int>? {
            val s = text.trim()
            if (s.isEmpty()) return null
            val i = s.lastIndexOf(':')
            if (i <= 0) return s to 9000
            val host = s.substring(0, i).trim()
            val port = s.substring(i + 1).trim().toIntOrNull() ?: return null
            if (host.isEmpty() || port !in 1..65535) return null
            return host to port
        }
    }
}
