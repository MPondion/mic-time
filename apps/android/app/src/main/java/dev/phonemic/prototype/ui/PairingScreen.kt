package dev.phonemic.prototype.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.phonemic.prototype.R

/**
 * Asks whether the PC shows the same code. After "It matches" the buttons stay gone, also across
 * a rotation, until the engine moves on: a second tap must not be possible.
 */
@Composable
fun PairingScreen(s: PairState, answer: (Boolean) -> Unit) {
    val p = LocalPalette.current
    var answered by rememberSaveable(s.code) { mutableStateOf(false) }
    val waiting = s.waiting || answered
    Box(Modifier.fillMaxSize().background(p.surface)) {
        Column(
            Modifier.safeDrawingPadding().verticalScroll(rememberScrollState())
                .padding(start = 22.dp, end = 22.dp, top = 28.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(22.dp),
        ) {
            Text(stringResource(R.string.app_name), style = Type.brand, color = p.text)
            Text(stringResource(R.string.pair_title, s.pc), style = Type.title, color = p.text, modifier = Modifier.semantics { heading() })
            if (!waiting) Text(stringResource(R.string.pair_ask), style = Type.body, color = p.muted)
            Text(s.code, style = Type.code, color = p.text)
            if (waiting) {
                Text(stringResource(R.string.pair_confirm, s.pc), style = Type.body, color = p.muted)
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    MicButton(stringResource(R.string.pair_yes), { answered = true; answer(true) }, Modifier.weight(1f), main = true)
                    MicButton(stringResource(R.string.pair_no), { answer(false) }, Modifier.weight(1f))
                }
            }
        }
    }
}
