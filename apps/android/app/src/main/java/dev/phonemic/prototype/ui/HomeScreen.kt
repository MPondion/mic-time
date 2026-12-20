package dev.phonemic.prototype.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.phonemic.prototype.R

/** Words for the state line, title and line below it. */
private data class Words(val state: String, val title: String, val body: String)

@Composable
private fun words(s: HomeState): Words {
    val state = stringResource(
        when (s.phase) {
            Phase.Off -> R.string.state_off
            Phase.Waiting -> R.string.state_waiting
            Phase.Live -> R.string.state_live
            Phase.Muted -> R.string.state_muted
        },
    )
    return when {
        s.missing != null -> Words(state, stringResource(R.string.missing_title), "")
        s.phase == Phase.Live -> Words(state, stringResource(R.string.live_title, s.pc), stringResource(R.string.live_body))
        s.phase == Phase.Muted -> Words(state, stringResource(R.string.muted_title, s.pc), stringResource(R.string.muted_body))
        s.pairingOpen -> Words(state, stringResource(R.string.nopc_title), stringResource(R.string.pairing_open))
        s.paired.isEmpty() -> Words(state, stringResource(R.string.nopc_title), stringResource(R.string.nopc_body))
        s.phase == Phase.Waiting -> Words(state, stringResource(R.string.waiting_title), stringResource(R.string.waiting_body))
        else -> Words(state, stringResource(R.string.off_title), stringResource(R.string.off_body))
    }
}

@Composable
fun HomeScreen(s: HomeState, actions: HomeActions, level: () -> Float) {
    val p = LocalPalette.current
    val w = words(s)
    val live = s.phase == Phase.Live
    val running = s.phase != Phase.Off
    Box(Modifier.fillMaxSize().background(p.surface)) {
        Column(
            Modifier.safeDrawingPadding().verticalScroll(rememberScrollState())
                .padding(start = 22.dp, end = 22.dp, top = 28.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(22.dp),
        ) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.app_name), style = Type.brand, color = p.text, modifier = Modifier.weight(1f))
                SettingsButton(stringResource(R.string.settings), actions.openSheet)
            }
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                StateLine(w.state, live)
                Text(w.title, style = Type.title, color = p.text, modifier = Modifier.semantics { heading() })
                if (w.body.isNotEmpty()) Text(w.body, style = Type.body, color = p.muted)
                s.error?.let { Text(it, style = Type.body, color = p.live) }
            }
            s.missing?.let { Missing(it, actions.openSettings) } ?: Controls(s, actions, level, running)
            Footer(s)
        }
    }
}

@Composable
private fun Missing(m: Missing, openSettings: () -> Unit) {
    val p = LocalPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (m.mic) Text(stringResource(R.string.missing_mic), style = Type.body, color = p.text)
        if (m.network) Text(stringResource(R.string.missing_network), style = Type.body, color = p.text)
        MicButton(stringResource(R.string.open_settings), openSettings, Modifier.fillMaxWidth(), main = true)
    }
}

@Composable
private fun Controls(s: HomeState, a: HomeActions, level: () -> Float, running: Boolean) {
    val noPc = s.paired.isEmpty() && s.phase != Phase.Live && s.phase != Phase.Muted
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Dial(
            word = stringResource(if (running) R.string.stop else R.string.start),
            live = s.phase == Phase.Live,
            level = level,
            onClick = if (running) a.stop else a.start,
        )
    }
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        MicButton(
            stringResource(if (s.phase == Phase.Muted) R.string.unmute else R.string.mute),
            a.mute,
            Modifier.weight(1f),
            enabled = s.phase == Phase.Live || s.phase == Phase.Muted,
        )
        MicButton(
            stringResource(if (s.pairingOpen) R.string.stop_pairing else R.string.pair),
            if (s.pairingOpen) a.stopPairing else a.pair,
            Modifier.weight(1f),
            main = noPc && !s.pairingOpen,
        )
    }
}

@Composable
private fun Footer(s: HomeState) {
    val p = LocalPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(p.line))
        s.paired.firstOrNull()?.let { pc ->
            Row(Modifier.fillMaxWidth()) {
                Text(pc.name, style = Type.state, color = p.text, modifier = Modifier.weight(1f))
                Text(stringResource(R.string.paired), style = Type.small, color = p.muted)
            }
        }
        val who = if (s.fingerprint.isEmpty()) stringResource(R.string.footer_new)
        else stringResource(R.string.footer, s.fingerprint)
        val off = if (s.phase == Phase.Off && s.paired.isNotEmpty()) " " + stringResource(R.string.footer_off) else ""
        Text(who + off, style = Type.small, color = p.muted)
    }
}
