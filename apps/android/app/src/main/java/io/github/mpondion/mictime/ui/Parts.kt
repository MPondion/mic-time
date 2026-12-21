package io.github.mpondion.mictime.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

private val Shape = RoundedCornerShape(14.dp)

/** The 52 dp button. `main` is filled with the text colour; the other is raised with a hairline. */
@Composable
fun MicButton(label: String, onClick: () -> Unit, modifier: Modifier = Modifier, main: Boolean = false, enabled: Boolean = true, pad: Dp = 16.dp) {
    val p = LocalPalette.current
    val fill = if (main) p.text else p.raised
    val ink = when {
        !enabled -> p.muted
        main -> p.surface
        else -> p.text
    }
    Box(
        modifier
            .heightIn(min = 52.dp)
            .clip(Shape)
            .background(fill)
            .then(if (main) Modifier else Modifier.border(BorderStroke(1.dp, p.line), Shape))
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = pad, vertical = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, style = Type.button, color = ink, textAlign = TextAlign.Center)
    }
}

/** A small dot before the state word; red only while live. */
@Composable
fun StateLine(word: String, live: Boolean) {
    val p = LocalPalette.current
    val color by animateColorAsState(if (live) p.live else p.muted, LocalMotion.current.spec(200), label = "dot")
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(8.dp).clip(RoundedCornerShape(4.dp)).drawBehind { drawRect(color) })
        Text(word, style = Type.state, color = color, modifier = Modifier.padding(start = 8.dp))
    }
}

/** Settings: three slider lines, drawn so no icon library is needed. 44 dp, 48 dp touch target. */
@Composable
fun SettingsButton(label: String, onClick: () -> Unit) {
    val p = LocalPalette.current
    Box(
        Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(44.dp).border(1.dp, p.line, RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) {
            Canvas(Modifier.size(20.dp)) {
                val w = 1.6.dp.toPx()
                for ((i, knob) in listOf(0.3f, 0.7f, 0.45f).withIndex()) {
                    val y = size.height * (0.2f + 0.3f * i)
                    drawLine(p.text, Offset(0f, y), Offset(size.width, y), w, StrokeCap.Round)
                    drawCircle(p.raised, 3.4.dp.toPx(), Offset(size.width * knob, y))
                    drawCircle(p.text, 3.4.dp.toPx(), Offset(size.width * knob, y), style = Stroke(w))
                }
            }
        }
    }
}

/** A microphone: capsule, cradle and stand, in `color`. */
fun DrawScope.micGlyph(color: Color, side: Dp) {
    val s = side.toPx()
    val w = s * 0.07f
    val o = Offset((size.width - s) / 2, (size.height - s) / 2)
    drawRoundRect(color, o + Offset(s * 0.36f, s * 0.08f), Size(s * 0.28f, s * 0.5f), CornerRadius(s * 0.14f))
    drawArc(color, 0f, 180f, false, o + Offset(s * 0.24f, s * 0.22f), Size(s * 0.52f, s * 0.5f), style = Stroke(w, cap = StrokeCap.Round))
    drawLine(color, o + Offset(s * 0.5f, s * 0.72f), o + Offset(s * 0.5f, s * 0.88f), w, StrokeCap.Round)
    drawLine(color, o + Offset(s * 0.36f, s * 0.9f), o + Offset(s * 0.64f, s * 0.9f), w, StrokeCap.Round)
}

/** Large text stacks paired buttons, so no label breaks inside a word. */
@Composable
fun stackButtons(): Boolean = LocalDensity.current.fontScale >= 1.5f

/** Two buttons side by side, or one above the other when the text is large. */
@Composable
fun ButtonPair(first: @Composable (Modifier) -> Unit, second: @Composable (Modifier) -> Unit, modifier: Modifier = Modifier) {
    if (stackButtons()) {
        Column(modifier, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            first(Modifier.fillMaxWidth())
            second(Modifier.fillMaxWidth())
        }
    } else {
        Row(modifier, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            first(Modifier.weight(1f))
            second(Modifier.weight(1f))
        }
    }
}
