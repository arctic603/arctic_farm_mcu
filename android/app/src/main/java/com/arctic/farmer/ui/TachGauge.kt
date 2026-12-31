package com.arctic.farmer.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Locale
import kotlin.math.cos
import kotlin.math.sin

/**
 * 转速表：240° 圆弧表盘（0–6000 r/min），中心大数字。
 * 用 Canvas 自绘，不依赖任何图表库。
 */
@Composable
fun TachGauge(rpm: Float?, modifier: Modifier = Modifier) {
    val measurer = rememberTextMeasurer()
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val track = Palette.Track
    val accent = MaterialTheme.colorScheme.primary
    val danger = Palette.Danger

    Box(modifier = modifier, contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val stroke = 16.dp.toPx()
            val minSide = minOf(size.width, size.height)
            val radius = (minSide - stroke) / 2f - 8.dp.toPx()
            val cx = size.width / 2f
            val cy = size.height / 2f
            val startAngle = 135f
            val sweepAngle = 270f
            val arcTopLeft = Offset(cx - radius, cy - radius)
            val arcSize = Size(radius * 2f, radius * 2f)

            // 底弧
            drawArc(
                color = track,
                startAngle = startAngle,
                sweepAngle = sweepAngle,
                useCenter = false,
                topLeft = arcTopLeft,
                size = arcSize,
                style = Stroke(width = stroke, cap = StrokeCap.Round),
            )

            // 数值弧
            val v = (rpm ?: 0f).coerceIn(0f, MAX_RPM)
            if (rpm != null && v > 0f) {
                drawArc(
                    color = if (v >= 4500f) danger else accent,
                    startAngle = startAngle,
                    sweepAngle = sweepAngle * v / MAX_RPM,
                    useCenter = false,
                    topLeft = arcTopLeft,
                    size = arcSize,
                    style = Stroke(width = stroke, cap = StrokeCap.Round),
                )
            }

            // 刻度 + 数字（0..6，单位 ×1000）
            for (i in 0..6) {
                val rad = Math.toRadians((startAngle + sweepAngle * i / 6f).toDouble())
                val cosA = cos(rad).toFloat()
                val sinA = sin(rad).toFloat()
                val rOuter = radius - stroke / 2f - 4.dp.toPx()
                val rInner = rOuter - 10.dp.toPx()
                drawLine(
                    color = if (i >= 5) danger.copy(alpha = 0.9f) else dim.copy(alpha = 0.8f),
                    start = Offset(cx + cosA * rOuter, cy + sinA * rOuter),
                    end = Offset(cx + cosA * rInner, cy + sinA * rInner),
                    strokeWidth = 3.dp.toPx(),
                    cap = StrokeCap.Round,
                )
                val layout = measurer.measure(
                    text = "$i",
                    style = TextStyle(color = dim, fontSize = 12.sp),
                )
                val rText = rInner - 16.dp.toPx()
                drawText(
                    textLayoutResult = layout,
                    topLeft = Offset(
                        cx + cosA * rText - layout.size.width / 2f,
                        cy + sinA * rText - layout.size.height / 2f,
                    ),
                )
            }
        }

        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(
                text = rpm?.let { String.format(Locale.US, "%.0f", it) } ?: "—",
                fontSize = 56.sp,
                fontWeight = FontWeight.Bold,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Text(text = "转 / 分", fontSize = 14.sp, color = dim)
        }
    }
}

private const val MAX_RPM = 6000f
