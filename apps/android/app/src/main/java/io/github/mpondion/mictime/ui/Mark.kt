package io.github.mpondion.mictime.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.dp
import io.github.mpondion.mictime.R
import androidx.compose.ui.res.stringResource

/** Start-up mark: the dial's 270° arc draws itself around the microphone, then `done` is called. */
@Composable
fun Mark(done: () -> Unit) {
    val p = LocalPalette.current
    val m = LocalMotion.current
    val sweep = remember { Animatable(0f) }
    LaunchedEffect(Unit) {
        sweep.animateTo(1f, m.spec(540))
        done()
    }
    Box(Modifier.fillMaxSize().background(p.surface), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(18.dp)) {
            Box(
                Modifier.size(96.dp).drawBehind {
                    val w = 5.dp.toPx()
                    drawArc(
                        p.live, 135f, 270f * sweep.value, false,
                        Offset(w / 2, w / 2), Size(size.width - w, size.height - w),
                        style = Stroke(w, cap = StrokeCap.Round),
                    )
                    micGlyph(p.text, 40.dp)
                },
            )
            Text(stringResource(R.string.app_name), style = Type.brand, color = p.text, modifier = Modifier.padding(top = 2.dp))
        }
    }
}
