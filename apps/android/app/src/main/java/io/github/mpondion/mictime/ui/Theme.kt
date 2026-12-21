package io.github.mpondion.mictime.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import io.github.mpondion.mictime.R

@Immutable
data class Palette(
    val surface: Color,
    val raised: Color,
    val well: Color,
    val line: Color,
    val text: Color,
    val muted: Color,
    val live: Color,
    val dialOff: Color,
    val focus: Color,
)

val LightPalette = Palette(
    surface = Color(0xFFF6F5F2), raised = Color(0xFFFFFFFF), well = Color(0xFFECEAE5),
    line = Color(0xFFD3D0C9), text = Color(0xFF1C1C1B), muted = Color(0xFF5C5A55),
    live = Color(0xFFD63A26), dialOff = Color(0xFFDAD7D0), focus = Color(0xFF2F6FD6),
)

val DarkPalette = Palette(
    surface = Color(0xFF141413), raised = Color(0xFF1F1F1E), well = Color(0xFF0E0E0D),
    line = Color(0xFF353431), text = Color(0xFFECEAE5), muted = Color(0xFFA7A49D),
    live = Color(0xFFF0583F), dialOff = Color(0xFF2E2D2A), focus = Color(0xFF8DB4F5),
)

val LocalPalette = staticCompositionLocalOf { LightPalette }

/** Hanken Grotesk (SIL OFL 1.1), one variable file for every weight. */
private fun hanken(weight: Int) = Font(
    R.font.hanken_grotesk,
    FontWeight(weight),
    variationSettings = FontVariation.Settings(FontVariation.weight(weight)),
)

val Hanken = FontFamily(hanken(400), hanken(600), hanken(700))

private fun style(size: Int, weight: FontWeight, line: Int) =
    TextStyle(fontFamily = Hanken, fontSize = size.sp, fontWeight = weight, lineHeight = line.sp)

object Type {
    val brand = style(17, FontWeight.Bold, 22)
    val state = style(14, FontWeight.SemiBold, 18)
    val title = style(30, FontWeight.Bold, 36)
    val body = style(15, FontWeight.Normal, 21)
    val button = style(16, FontWeight.SemiBold, 20)
    val dial = style(20, FontWeight.Bold, 24)
    val code = style(40, FontWeight.Bold, 48)
    val small = style(13, FontWeight.Normal, 18)
}

@Composable
fun MicTheme(dark: Boolean = isSystemInDarkTheme(), motion: Motion = DEFAULT_MOTION, content: @Composable () -> Unit) {
    val p = if (dark) DarkPalette else LightPalette
    val base = if (dark) darkColorScheme() else lightColorScheme()
    val colors = base.copy(
        primary = p.text, onPrimary = p.surface, background = p.surface, onBackground = p.text,
        surface = p.surface, onSurface = p.text, surfaceContainerLow = p.raised,
        surfaceContainer = p.raised, onSurfaceVariant = p.muted, outline = p.line, error = p.live,
    )
    CompositionLocalProvider(LocalPalette provides p, LocalMotion provides motion) {
        MaterialTheme(colorScheme = colors, typography = Typography(bodyLarge = Type.body), content = content)
    }
}
