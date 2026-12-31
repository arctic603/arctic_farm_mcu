package com.arctic.farmer.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/** 夜间深色主题：仪表盘在驾驶室里不刺眼，数字对比度高。 */
private val FarmerColors = darkColorScheme(
    primary = Color(0xFF35D07F),
    onPrimary = Color(0xFF00391C),
    primaryContainer = Color(0xFF0E3B26),
    onPrimaryContainer = Color(0xFFB4F5D0),
    secondary = Color(0xFF58C7E8),
    onSecondary = Color(0xFF003544),
    background = Color(0xFF0A1220),
    onBackground = Color(0xFFE6ECF5),
    surface = Color(0xFF111C2E),
    onSurface = Color(0xFFE6ECF5),
    surfaceVariant = Color(0xFF1A2940),
    onSurfaceVariant = Color(0xFF9FB0C6),
    outline = Color(0xFF33465E),
    error = Color(0xFFFF5A4F),
    onError = Color(0xFF2B0000),
)

/** 语义色（各页面共用）。 */
object Palette {
    val Good = Color(0xFF35D07F)
    val Warn = Color(0xFFF5B301)
    val Danger = Color(0xFFFF5A4F)
    val Info = Color(0xFF58C7E8)
    val Dim = Color(0xFF7C8CA3)
    val Track = Color(0xFF1B2B42)
    // 农机 HUD（FS25 风格）主色：亮蓝 + 橙
    val HudBlue = Color(0xFF37A9EE)
    val HudOrange = Color(0xFFF5A623)
}

@Composable
fun FarmerTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = FarmerColors, content = content)
}
