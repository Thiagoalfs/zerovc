package xyz.safiroko.zerovc.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

object ZeroVcColors {
    val Background = Color(0xFF0B0D12)
    val Surface = Color(0xFF141720)
    val SurfaceElevated = Color(0xFF1C202B)
    val SurfaceHighest = Color(0xFF252A38)
    val Border = Color(0xFF2B3040)
    val Primary = Color(0xFF5865F2)
    val PrimaryPressed = Color(0xFF4752C4)
    val Success = Color(0xFF23A55A)
    val Warning = Color(0xFFF0B232)
    val Danger = Color(0xFFDA373C)
    val TextPrimary = Color(0xFFF2F3F5)
    val TextSecondary = Color(0xFFB5BAC1)
    val TextMuted = Color(0xFF80848E)
}

private val ZeroVcDarkColorScheme = darkColorScheme(
    primary = ZeroVcColors.Primary,
    onPrimary = Color.White,
    secondary = ZeroVcColors.SurfaceElevated,
    onSecondary = ZeroVcColors.TextPrimary,
    background = ZeroVcColors.Background,
    onBackground = ZeroVcColors.TextPrimary,
    surface = ZeroVcColors.Surface,
    onSurface = ZeroVcColors.TextPrimary,
    surfaceVariant = ZeroVcColors.SurfaceElevated,
    onSurfaceVariant = ZeroVcColors.TextSecondary,
    error = ZeroVcColors.Danger,
    onError = Color.White,
    outline = ZeroVcColors.Border
)

@Composable
fun ZeroVcTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = ZeroVcDarkColorScheme,
        content = content
    )
}
