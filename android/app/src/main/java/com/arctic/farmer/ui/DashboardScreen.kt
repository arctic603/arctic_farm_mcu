package com.arctic.farmer.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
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

/** 仪表主页面：连接状态 + DM1 四灯 + 转速表 + 6 个数值卡（不展示任何原始报文）。 */
@Composable
fun DashboardScreen(s: UiState) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 10.dp),
    ) {
        StatusHeader(s)
        Spacer(Modifier.height(10.dp))
        LampsRow(s.lamps)

        TachGauge(
            rpm = s.rpm,
            modifier = Modifier
                .fillMaxWidth()
                .height(250.dp),
        )

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ValueCard(
                label = "车速",
                value = s.speedKmh,
                unit = "km/h",
                modifier = Modifier.weight(1f),
                decimals = 0,
                valueSize = 34,
            )
            ValueCard(
                label = "冷却液温度",
                value = s.coolantC,
                unit = "°C",
                modifier = Modifier.weight(1f),
                decimals = 0,
                valueSize = 34,
                valueColor = coolantColor(s.coolantC),
            )
        }
        Spacer(Modifier.height(10.dp))
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ValueCard("机油压力", s.oilPressureKpa, "kPa", Modifier.weight(1f), decimals = 0)
            ValueCard("燃油消耗", s.fuelRateLh, "L/h", Modifier.weight(1f), decimals = 1)
        }
        Spacer(Modifier.height(10.dp))
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ValueCard("发动机小时", s.engineHours, "h", Modifier.weight(1f), decimals = 1)
            ValueCard(
                label = "电瓶电压",
                value = s.vbatV,
                unit = "V",
                modifier = Modifier.weight(1f),
                decimals = 1,
                valueColor = vbatColor(s.vbatV),
            )
        }
        Spacer(Modifier.height(8.dp))
        Text(
            text = "机油温度：${fmt(s.oilTempC, 0)} °C",
            fontSize = 12.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.height(8.dp))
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
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(
                    Modifier
                        .size(12.dp)
                        .clip(CircleShape)
                        .background(dot),
                )
                Spacer(Modifier.width(8.dp))
                Text(text, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.weight(1f))
                Text(
                    text = s.vbatV?.let { "电瓶 " + fmt(it, 1) + " V" } ?: "电瓶 — V",
                    fontSize = 15.sp,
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
        shape = RoundedCornerShape(12.dp),
        color = if (on) color.copy(alpha = 0.22f) else MaterialTheme.colorScheme.surface,
    ) {
        Row(
            modifier = Modifier.padding(vertical = 8.dp, horizontal = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Box(
                Modifier
                    .size(10.dp)
                    .clip(CircleShape)
                    .background(if (on) color else Color(0xFF3A4A60)),
            )
            Spacer(Modifier.width(6.dp))
            Text(
                text = label,
                fontSize = 12.sp,
                lineHeight = 14.sp,
                fontWeight = if (on) FontWeight.Bold else FontWeight.Normal,
                color = if (on) color else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun ValueCard(
    label: String,
    value: Float?,
    unit: String,
    modifier: Modifier = Modifier,
    decimals: Int = 0,
    valueSize: Int = 28,
    valueColor: Color? = null,
) {
    Surface(modifier = modifier, shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surface) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
            Text(
                text = label,
                fontSize = 13.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(4.dp))
            Row(verticalAlignment = Alignment.Bottom) {
                Text(
                    text = fmt(value, decimals),
                    fontSize = valueSize.sp,
                    fontWeight = FontWeight.Bold,
                    color = if (value == null) {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    } else {
                        valueColor ?: MaterialTheme.colorScheme.onSurface
                    },
                )
                if (value != null) {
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
}

private fun fmt(v: Float?, decimals: Int): String =
    if (v == null) "—" else String.format(Locale.US, "%.${decimals}f", v)

private fun coolantColor(v: Float?): Color? = when {
    v == null -> null
    v >= 110f -> Palette.Danger
    v >= 105f -> Palette.Warn
    else -> null
}

private fun vbatColor(v: Float?): Color? = when {
    v == null -> null
    v < 11.0f -> Palette.Danger
    v < 12.0f -> Palette.Warn
    else -> null
}
