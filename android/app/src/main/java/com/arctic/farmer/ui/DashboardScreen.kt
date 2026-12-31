package com.arctic.farmer.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.arctic.farmer.ConnState
import com.arctic.farmer.UiState
import com.arctic.farmer.protocol.Lamp
import com.arctic.farmer.protocol.Lamps
import java.util.Locale

/**
 * 仪表主页面（农机 HUD 风格，参考《模拟农场》座舱仪表）：
 * 顶栏状态 → DM1 四灯 → 分段转速表（中心车速 + 工时）+ 右侧水温/油压竖柱 → 底部油耗/油温条。
 * 用户端不展示任何原始报文或故障码编号。
 */
@Composable
fun DashboardScreen(s: UiState) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 10.dp, vertical = 10.dp),
    ) {
        StatusHeader(s)
        Spacer(Modifier.height(8.dp))
        LampsRow(s.lamps)
        Spacer(Modifier.height(6.dp))

        // 表盘 + 右侧竖柱（模拟《模拟农场》HUD 的竖条）
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(276.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            HudDial(
                rpm = s.rpm,
                speedKmh = s.speedKmh,
                engineHours = s.engineHours,
                modifier = Modifier
                    .weight(1f)
                    .fillMaxHeight(),
            )
            Spacer(Modifier.width(4.dp))
            Row(
                modifier = Modifier.height(224.dp),
                horizontalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                VerticalGauge(
                    label = "水温",
                    valueText = s.coolantC?.let { String.format(Locale.US, "%.0f°C", it) } ?: "—",
                    fraction = s.coolantC?.let { ((it - 40f) / 80f).coerceIn(0f, 1f) },
                    barColor = coolantColor(s.coolantC) ?: Palette.Info,
                )
                VerticalGauge(
                    label = "油压",
                    valueText = s.oilPressureKpa?.let { String.format(Locale.US, "%.0f kPa", it) } ?: "—",
                    fraction = s.oilPressureKpa?.let { (it / 800f).coerceIn(0f, 1f) },
                    barColor = oilPressureColor(s.oilPressureKpa),
                )
            }
        }

        Spacer(Modifier.height(4.dp))
        // 底部信息条：燃油消耗率 / 机油温度
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surface,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 18.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                HudStat(
                    label = "燃油消耗",
                    value = s.fuelRateLh?.let { String.format(Locale.US, "%.1f", it) } ?: "—",
                    unit = "L/h",
                    modifier = Modifier.weight(1f),
                )
                Box(
                    Modifier
                        .width(1.dp)
                        .height(32.dp)
                        .background(MaterialTheme.colorScheme.outline),
                )
                HudStat(
                    label = "机油温度",
                    value = s.oilTempC?.let { String.format(Locale.US, "%.0f", it) } ?: "—",
                    unit = "°C",
                    modifier = Modifier.weight(1f),
                )
            }
        }
        Spacer(Modifier.height(6.dp))
    }
}

@Composable
private fun HudStat(label: String, value: String, unit: String, modifier: Modifier = Modifier) {
    Column(modifier = modifier) {
        Text(label, fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.height(2.dp))
        Row(verticalAlignment = Alignment.Bottom) {
            Text(
                text = value,
                fontSize = 24.sp,
                fontWeight = FontWeight.Bold,
                color = MaterialTheme.colorScheme.onSurface,
            )
            if (value != "—") {
                Spacer(Modifier.width(4.dp))
                Text(
                    text = unit,
                    fontSize = 13.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(bottom = 3.dp),
                )
            }
        }
    }
}

@Composable
private fun VerticalGauge(
    label: String,
    valueText: String,
    fraction: Float?,
    barColor: Color,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .fillMaxHeight()
            .width(54.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(label, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.height(6.dp))
        Box(
            modifier = Modifier
                .weight(1f)
                .width(13.dp)
                .clip(RoundedCornerShape(7.dp))
                .background(Palette.Track),
        ) {
            if (fraction != null && fraction > 0f) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .fillMaxHeight(fraction.coerceIn(0f, 1f))
                        .align(Alignment.BottomCenter)
                        .background(barColor),
                )
            }
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = valueText,
            fontSize = 11.sp,
            fontWeight = FontWeight.Bold,
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
        )
    }
}

@Composable
private fun StatusHeader(s: UiState) {
    val dot: Color
    val text: String
    when {
        s.demo -> {
            dot = Palette.Info
            text = "演示模式"
        }
        s.conn == ConnState.CONNECTED && s.linkAlive -> {
            dot = Palette.Good
            text = "已连接"
        }
        s.conn == ConnState.CONNECTED -> {
            dot = Palette.Warn
            text = "等待设备响应…"
        }
        s.conn == ConnState.CONNECTING -> {
            dot = Palette.Warn
            text = "正在连接…"
        }
        s.replayNote.startsWith("回放完成") -> {
            dot = Palette.Info
            text = "回放数据"
        }
        else -> {
            dot = Palette.Dim
            text = "未连接"
        }
    }

    Surface(shape = RoundedCornerShape(14.dp), color = MaterialTheme.colorScheme.surface) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 9.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(
                    Modifier
                        .size(11.dp)
                        .clip(CircleShape)
                        .background(dot),
                )
                Spacer(Modifier.width(8.dp))
                Text(text, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.weight(1f))
                Text(
                    text = s.vbatV?.let { "电瓶 " + String.format(Locale.US, "%.1f", it) + " V" } ?: "电瓶 — V",
                    fontSize = 14.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (s.can1BusOff) {
                Spacer(Modifier.height(4.dp))
                Text(
                    text = "数据总线异常，请检查插头与接线",
                    fontSize = 13.sp,
                    color = Palette.Warn,
                )
            }
        }
    }
}

@Composable
private fun LampsRow(lamps: Lamps) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        LampChip("发动机\n故障", lamps.mil == Lamp.ON, Palette.Warn, Modifier.weight(1f))
        LampChip("停机\n警告", lamps.red == Lamp.ON, Palette.Danger, Modifier.weight(1f))
        LampChip("一般\n警告", lamps.amber == Lamp.ON, Palette.Warn, Modifier.weight(1f))
        LampChip("保护\n指示", lamps.protect == Lamp.ON, Palette.Info, Modifier.weight(1f))
    }
}

@Composable
private fun LampChip(
    label: String,
    on: Boolean,
    color: Color,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(10.dp),
        color = if (on) color.copy(alpha = 0.20f) else MaterialTheme.colorScheme.surface,
    ) {
        Row(
            modifier = Modifier.padding(vertical = 7.dp, horizontal = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Box(
                Modifier
                    .size(9.dp)
                    .clip(CircleShape)
                    .background(if (on) color else Color(0xFF3A4A60)),
            )
            Spacer(Modifier.width(5.dp))
            Text(
                text = label,
                fontSize = 11.sp,
                lineHeight = 13.sp,
                fontWeight = if (on) FontWeight.Bold else FontWeight.Normal,
                color = if (on) color else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

private fun coolantColor(v: Float?): Color? = when {
    v == null -> null
    v >= 110f -> Palette.Danger
    v >= 105f -> Palette.Warn
    else -> Palette.Info
}

private fun oilPressureColor(v: Float?): Color = when {
    v == null -> Palette.Track
    v < 100f -> Palette.Danger
    else -> Palette.Info
}
