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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.arctic.farmer.ConnState
import com.arctic.farmer.UiState
import com.arctic.farmer.protocol.Lamp
import com.arctic.farmer.protocol.Lamps
import java.util.Locale

/**
 * 仪表主页面（农机 HUD 风格，参考 FS25 座舱 HUD）：
 * 顶栏状态 → DM1 四灯 → 深色圆角面板里的分段转速表（中心车速 + 细线 + 工时）+ 右侧水温/油压竖柱
 * → 底部两条横向进度线（油耗 / 油温）。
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
        Spacer(Modifier.height(8.dp))

        // 农机 HUD 主面板：半透明深色圆角面板包住表盘 + 右侧两根竖柱
        Surface(
            shape = RoundedCornerShape(22.dp),
            color = MaterialTheme.colorScheme.surface,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(272.dp)
                    .padding(end = 6.dp),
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
                Row(
                    modifier = Modifier.height(214.dp),
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    VerticalGauge(
                        label = "水温",
                        valueText = s.coolantC?.let { String.format(Locale.US, "%.0f°C", it) } ?: "—",
                        fraction = s.coolantC?.let { ((it - 40f) / 80f).coerceIn(0f, 1f) },
                        barColor = coolantBarColor(s.coolantC),
                    )
                    VerticalGauge(
                        label = "油压",
                        valueText = s.oilPressureKpa?.let { String.format(Locale.US, "%.0f kPa", it) } ?: "—",
                        fraction = s.oilPressureKpa?.let { (it / 800f).coerceIn(0f, 1f) },
                        barColor = oilPressureBarColor(s.oilPressureKpa),
                    )
                }
            }
        }

        Spacer(Modifier.height(8.dp))
        // 底部横向进度线（FS25 顶部“水 [bar] 995l”那种线条样式）
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surface,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                HudLine(
                    label = "油耗",
                    fraction = s.fuelRateLh?.let { (it / 30f).coerceIn(0f, 1f) },
                    color = Palette.HudBlue,
                    valueText = s.fuelRateLh?.let { String.format(Locale.US, "%.1f L/h", it) } ?: "—",
                )
                Spacer(Modifier.height(10.dp))
                HudLine(
                    label = "油温",
                    fraction = s.oilTempC?.let { ((it - 40f) / 100f).coerceIn(0f, 1f) },
                    color = Palette.HudOrange,
                    valueText = s.oilTempC?.let { String.format(Locale.US, "%.0f °C", it) } ?: "—",
                )
            }
        }
        Spacer(Modifier.height(6.dp))
    }
}

@Composable
private fun HudLine(label: String, fraction: Float?, color: Color, valueText: String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(
            text = label,
            fontSize = 13.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.width(36.dp),
        )
        Box(
            modifier = Modifier
                .weight(1f)
                .height(6.dp)
                .clip(RoundedCornerShape(3.dp))
                .background(Color(0xFF0A111C)),
        ) {
            if (fraction != null && fraction > 0f) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(fraction.coerceIn(0f, 1f))
                        .fillMaxHeight()
                        .background(color),
                )
            }
        }
        Spacer(Modifier.width(10.dp))
        Text(
            text = valueText,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onSurface,
            textAlign = TextAlign.End,
            modifier = Modifier.width(84.dp),
        )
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
            .width(52.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(label, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.height(6.dp))
        Box(
            modifier = Modifier
                .weight(1f)
                .width(10.dp)
                .clip(RoundedCornerShape(5.dp))
                .background(Color(0xFF0A111C)),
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

private fun coolantBarColor(v: Float?): Color = when {
    v == null -> Palette.HudBlue
    v >= 110f -> Palette.Danger
    v >= 105f -> Palette.Warn
    else -> Palette.HudBlue
}

private fun oilPressureBarColor(v: Float?): Color = when {
    v == null -> Palette.HudOrange
    v < 100f -> Palette.Danger
    else -> Palette.HudOrange
}
