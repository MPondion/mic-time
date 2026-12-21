package io.github.mpondion.mictime.ui

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp

const val SEGMENTS = 30
private const val STEP = 9f
private const val GAP = 2.5f

/** How many segments light up for a level from 0 to 1. */
fun litSegments(level: Float): Int = (level.coerceIn(0f, 1f) * SEGMENTS + 0.5f).toInt()

/**
 * The 264 dp dial: a 270° segmented ring around the Start/Stop button. The level is read only
 * inside the draw phase, so a changing level redraws the ring without recomposing anything, and
 * only when another segment lights up or goes out.
 */
@Composable
fun Dial(word: String, running: Boolean, live: Boolean, level: () -> Float, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val p = LocalPalette.current
    // Start fills the track along the arc and Stop empties it, 260 ms. Read only while drawing.
    val armed = animateFloatAsState(if (running) 1f else 0f, LocalMotion.current.spec(260), label = "armed")
    val track = p.muted.copy(alpha = 0.45f)
    val isLive by rememberUpdatedState(live)
    val now by rememberUpdatedState(level)
    val litNow = remember { derivedStateOf { if (isLive) litSegments(now()) else 0 } }
    Box(
        modifier.size(264.dp).drawBehind {
            val stroke = 12.dp.toPx()
            val inset = stroke / 2
            val lit = litNow.value
            val filled = armed.value * SEGMENTS
            for (i in 0 until SEGMENTS) {
                drawArc(
                    color = when {
                        i < lit -> p.live
                        i < filled -> track
                        else -> p.dialOff
                    },
                    startAngle = 135f + i * STEP,
                    sweepAngle = STEP - GAP,
                    useCenter = false,
                    topLeft = Offset(inset, inset),
                    size = Size(size.width - stroke, size.height - stroke),
                    style = Stroke(stroke),
                )
            }
        },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier.padding(32.dp).fillMaxSize().clip(CircleShape).background(p.raised)
                .border(1.dp, p.line, CircleShape)
                .clickable(role = Role.Button, onClick = onClick),
            contentAlignment = Alignment.Center,
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                Spacer(Modifier.size(44.dp).drawBehind { micGlyph(if (live) p.live else p.text, 44.dp) })
                Text(word, style = Type.dial, color = p.text, modifier = Modifier.padding(top = 6.dp))
            }
        }
    }
}
