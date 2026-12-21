package io.github.mpondion.mictime.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.github.mpondion.mictime.R

@Composable
fun SettingsContent(
    paired: List<PcRow>,
    fingerprint: String,
    version: String,
    motion: Motion,
    choose: (Motion) -> Unit,
    forget: (PcRow) -> Unit,
) {
    val p = LocalPalette.current
    // Forgetting means pairing again, so it takes a second tap.
    var sure by remember { mutableStateOf<PcRow?>(null) }
    Column(
        Modifier.verticalScroll(rememberScrollState()).navigationBarsPadding()
            .padding(start = 22.dp, end = 22.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Text(stringResource(R.string.settings), style = Type.title, color = p.text)
        Text(stringResource(R.string.sheet_motion), style = Type.state, color = p.muted)
        val speed = @Composable { m: Motion, mod: Modifier ->
            MicButton(
                stringResource(motionName(m)), { choose(m) },
                mod.semantics { selected = m == motion }, main = m == motion, pad = 4.dp,
            )
        }
        if (LocalDensity.current.fontScale < 1.3f) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (m in Motion.entries) speed(m, Modifier.weight(1f))
            }
        } else {
            for ((a, b) in Motion.entries.chunked(2)) ButtonPair({ speed(a, it) }, { speed(b, it) })
        }
        Text(stringResource(R.string.sheet_pcs), style = Type.state, color = p.muted)
        if (paired.isEmpty()) Text(stringResource(R.string.sheet_none), style = Type.body, color = p.text)
        for (pc in paired) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(pc.name, style = Type.button, color = p.text)
                    Text(pc.fingerprint, style = Type.small, color = p.muted)
                }
                if (sure == pc) {
                    MicButton(stringResource(R.string.forget_sure), { sure = null; forget(pc) }, main = true)
                } else {
                    MicButton(stringResource(R.string.forget), { sure = pc })
                }
            }
        }
        if (fingerprint.isNotEmpty()) {
            Text(stringResource(R.string.sheet_phone), style = Type.state, color = p.muted)
            Text(fingerprint, style = Type.body, color = p.text)
        }
        Text(stringResource(R.string.sheet_version, version), style = Type.small, color = p.muted)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsSheet(
    paired: List<PcRow>,
    fingerprint: String,
    version: String,
    motion: Motion,
    choose: (Motion) -> Unit,
    forget: (PcRow) -> Unit,
    close: () -> Unit,
) {
    val p = LocalPalette.current
    ModalBottomSheet(onDismissRequest = close, containerColor = p.raised) {
        SettingsContent(paired, fingerprint, version, motion, choose, forget)
    }
}

private fun motionName(m: Motion) = when (m) {
    Motion.Off -> R.string.motion_off
    Motion.Fast -> R.string.motion_fast
    Motion.Normal -> R.string.motion_normal
    Motion.Slow -> R.string.motion_slow
}
