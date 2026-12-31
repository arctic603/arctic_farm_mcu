package com.arctic.farmer.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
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
 * 农机 HUD 风格的分段转速表（参考 FS25 座舱 HUD）：
 * 36 格分段弧（0–6000 r/min，亮蓝点亮）+ 外圈细环 + 中心大车速 + 分隔线 + 工时（沙漏）。
 */
@Composable
fun HudDial(
    rpm: Float?,
    speedKmh: Float?,
    engineHours: Float?,
    modifier: Modifier = Modifier,
) {
    val measurer = rememberTextMeasurer()
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val accent = Palette.HudBlue
    val unlit = Color(0xFF3A4048)

    Box(modifier = modifier, contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val w = size.width
            val h = size.height
            val cx = w / 2f
            val cy = h / 2f
            val stroke = 14.dp.toPx()
            val radius = minOf(w, h) / 2f - 22.dp.toPx()
            val startAngle = 150f
            val sweep = 240f
            val blocks = 36
            val pitch = sweep / blocks
            val blockSweep = pitch - 2.2f
            val rpmPerBlock = MAX_RPM / blocks
            val litBlocks = if (rpm == null) 0 else (rpm / rpmPerBlock).toInt().coerceIn(0, blocks)

            // 表盘底
            drawCircle(
                color = Color(0xFF0B1522),
                radius = radius + 17.dp.toPx(),
                center = Offset(cx, cy),
            )

            // 外圈细环：底环 + 随转速走的亮蓝弧（FS25 外圈环）
            val ringR = radius + 12.dp.toPx()
            val ringTopLeft = Offset(cx - ringR, cy - ringR)
            val ringSize = Size(ringR * 2f, ringR * 2f)
            drawArc(
                color = Color(0xFF1D2B3A),
                startAngle = startAngle,
                sweepAngle = sweep,
                useCenter = false,
                topLeft = ringTopLeft,
                size = ringSize,
                style = Stroke(width = 2.5.dp.toPx(), cap = StrokeCap.Round),
            )
            if (rpm != null && rpm > 0f) {
                drawArc(
                    color = accent,
                    startAngle = startAngle,
                    sweepAngle = sweep * (rpm.coerceIn(0f, MAX_RPM) / MAX_RPM),
                    useCenter = false,
                    topLeft = ringTopLeft,
                    size = ringSize,
                    style = Stroke(width = 2.5.dp.toPx(), cap = StrokeCap.Round),
                )
            }

            // 36 格分段弧：点亮 = 亮蓝，未点亮 = 灰
            val topLeft = Offset(cx - radius, cy - radius)
            val arcSize = Size(radius * 2f, radius * 2f)
            for (i in 0 until blocks) {
                val start = startAngle + i * pitch + 1.1f
                drawArc(
                    color = if (i < litBlocks) accent else unlit,
                    startAngle = start,
                    sweepAngle = blockSweep,
                    useCenter = false,
                    topLeft = topLeft,
                    size = arcSize,
                    style = Stroke(width = stroke, cap = StrokeCap.Butt),
                )
            }

            // 刻度数字：10,20,...,60（×100 r/min）
            val labelR = radius - stroke - 15.dp.toPx()
            for (k in 1..6) {
                val angle = Math.toRadians((startAngle + sweep * k / 6f).toDouble())
                val layout = measurer.measure(
                    text = "${k * 10}",
                    style = TextStyle(color = dim, fontSize = 13.sp),
                )
                drawText(
                    textLayoutResult = layout,
                    topLeft = Offset(
                        cx + cos(angle).toFloat() * labelR - layout.size.width / 2f,
                        cy + sin(angle).toFloat() * labelR - layout.size.height / 2f,
                    ),
                )
            }

            // 弧底缺口：RPM / ×100（亮蓝，FS25 样式）
            val small = TextStyle(color = accent.copy(alpha = 0.9f), fontSize = 11.sp, fontWeight = FontWeight.Bold)
            val lLeft = measurer.measure("RPM", small)
            val lRight = measurer.measure("×100", small)
            val baseY = cy + radius * 0.62f
            drawText(lLeft, topLeft = Offset(cx - radius * 0.60f, baseY))
            drawText(lRight, topLeft = Offset(cx + radius * 0.28f, baseY))
        }

        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(
                text = if (speedKmh == null) "—" else String.format(Locale.US, "%.0f", speedKmh),
                fontSize = 56.sp,
                lineHeight = 56.sp,
                fontWeight = FontWeight.Bold,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Text(
                text = "KM/H",
                fontSize = 14.sp,
                letterSpacing = 2.sp,
                fontWeight = FontWeight.Bold,
                color = accent,
            )
            Spacer(Modifier.height(6.dp))
            Box(
                Modifier
                    .width(112.dp)
                    .height(1.5.dp)
                    .background(accent.copy(alpha = 0.8f)),
            )
            Spacer(Modifier.height(6.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                HourglassIcon(color = accent, modifier = Modifier.size(12.dp))
                Spacer(Modifier.width(6.dp))
                Text(
                    text = if (engineHours == null) "— h" else String.format(Locale.US, "%.1f h", engineHours),
                    fontSize = 19.sp,
                    fontWeight = FontWeight.Bold,
                    color = MaterialTheme.colorScheme.onSurface,
                )
            }
        }
    }
}

/** HUD 里的沙漏图标（工时）。 */
@Composable
private fun HourglassIcon(color: Color, modifier: Modifier = Modifier) {
    Canvas(modifier) {
        val w = size.width
        val h = size.height
        val top = Path().apply {
            moveTo(w * 0.15f, h * 0.05f)
            lineTo(w * 0.85f, h * 0.05f)
            lineTo(w * 0.5f, h * 0.5f)
            close()
        }
        val bottom = Path().apply {
            moveTo(w * 0.15f, h * 0.95f)
            lineTo(w * 0.85f, h * 0.95f)
            lineTo(w * 0.5f, h * 0.5f)
            close()
        }
        drawPath(top, color)
        drawPath(bottom, color)
    }
}

private const val MAX_RPM = 6000f
