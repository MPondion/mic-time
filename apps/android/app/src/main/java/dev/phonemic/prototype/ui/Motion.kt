package dev.phonemic.prototype.ui

import android.content.Context
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** Animation speed, chosen in Settings. Durations are multiplied by `scale`; Off is instant. */
enum class Motion(val scale: Float) {
    Off(0f), Fast(0.5f), Normal(1f), Slow(1.5f);

    fun ms(base: Int): Int = (base * scale).toInt()

    fun save(context: Context) = prefs(context).edit().putString(KEY, name).apply()

    companion object {
        private const val KEY = "motion"
        private fun prefs(context: Context) = context.getSharedPreferences("mic", Context.MODE_PRIVATE)

        fun from(name: String?): Motion = entries.firstOrNull { it.name == name } ?: DEFAULT_MOTION

        fun saved(context: Context): Motion = from(prefs(context).getString(KEY, null))
    }
}

/** Until chosen: Normal, even when Android's own animations are off (Liam, 2026-12-20). */
val DEFAULT_MOTION = Motion.Normal

/** The desktop app's easing, cubic-bezier(0.2, 0, 0, 1): quick start, long soft landing. */
val Ease = CubicBezierEasing(0.2f, 0f, 0f, 1f)

val LocalMotion = staticCompositionLocalOf { DEFAULT_MOTION }

fun <T> Motion.spec(base: Int) = tween<T>(ms(base), easing = Ease)

/**
 * Opening: rises 14 dp and fades in, 220 ms, 30 ms after the step before (at most 7 steps).
 * Runs once; `done` (true after a rotation) shows it in place at once.
 */
@Composable
fun Modifier.rise(step: Int, done: Boolean): Modifier {
    val m = LocalMotion.current
    val instant = done || m == Motion.Off
    val p = remember { Animatable(if (instant) 1f else 0f) }
    LaunchedEffect(Unit) {
        if (!instant) {
            delay(m.ms(30 * step.coerceIn(0, 6)).toLong())
            p.animateTo(1f, m.spec(220))
        }
    }
    val dy = with(LocalDensity.current) { 14.dp.toPx() }
    return graphicsLayer {
        alpha = p.value
        translationY = (1f - p.value) * dy
    }
}
