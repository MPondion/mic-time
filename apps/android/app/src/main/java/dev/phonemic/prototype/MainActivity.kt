package dev.phonemic.prototype

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

/** Bare test screen. The real look is designed and approved later (milestone M5). */
class MainActivity : ComponentActivity() {
    private var refused by mutableStateOf(false)
    private var networkRefused by mutableStateOf(false)

    /** Android 17 asks before an app may talk to devices on the Wi-Fi. */
    private val localNetwork = "android.permission.ACCESS_LOCAL_NETWORK"
    private val asksLocalNetwork = Build.VERSION.SDK_INT >= 37

    private val ask =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
            startIfAllowed()
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            val colors = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()
            MaterialTheme(colors) {
                Surface(Modifier.fillMaxSize()) { Screen() }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        MicService.visible = true
    }

    override fun onStop() {
        MicService.visible = false
        super.onStop()
    }

    private fun startIfAllowed() {
        val granted = { p: String -> checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED }
        refused = !granted(Manifest.permission.RECORD_AUDIO)
        networkRefused = asksLocalNetwork && !granted(localNetwork)
        if (!refused && !networkRefused) MicService.start(this)
    }

    private fun requestStart() {
        val wanted = buildList {
            add(Manifest.permission.RECORD_AUDIO)
            if (Build.VERSION.SDK_INT >= 33) add(Manifest.permission.POST_NOTIFICATIONS)
            if (asksLocalNetwork) add(localNetwork)
        }
        ask.launch(wanted.toTypedArray())
    }

    @Composable
    private fun Screen() {
        Column(
            Modifier.safeDrawingPadding().padding(24.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            when (val running = MicService.running) {
                null -> Off()
                else -> On(running)
            }
        }
    }

    @Composable
    private fun Off() {
        Text("Microphone is off", style = MaterialTheme.typography.headlineSmall)
        if (refused) {
            Text("Microphone access was refused. Allow it in Settings, Apps, Phone mic (test).")
        }
        if (networkRefused) {
            Text(
                "Your PC can't reach the phone without access to devices on your Wi-Fi. " +
                    "Allow Nearby devices in Settings, Apps, Phone mic (test), Permissions.",
            )
        }
        MicService.startError?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        Button(onClick = ::requestStart) { Text("Start") }
    }

    @Composable
    private fun On(running: Running) {
        val now = running.now
        if (now.pairCode.isNotEmpty()) return Pairing(now.pairCode, now.pairWith, now.pairWaiting)
        val title = when {
            now.live && now.muted -> "Muted"
            now.live -> "Live on ${now.peer}"
            running.saved.isEmpty() -> "Pair your PC to begin"
            else -> "Waiting for your PC"
        }
        Text(title, style = MaterialTheme.typography.headlineSmall)
        Text(
            "Address  " + running.addresses.joinToString(" or ").ifEmpty { "connect to Wi-Fi first" },
            style = MaterialTheme.typography.titleLarge,
        )
        if (now.pairingOpen) {
            Text("Pairing is open for two minutes. On the PC, run connect with this address.")
            OutlinedButton(onClick = { MicService.closePairing() }) { Text("Stop pairing") }
        } else {
            OutlinedButton(onClick = { MicService.openPairing() }) { Text("Pair a PC") }
        }
        LinearProgressIndicator(
            progress = { MicService.level.coerceIn(0f, 1f) },
            modifier = Modifier.fillMaxWidth(),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Button(onClick = { MicService.toggleMute(this@MainActivity) }) {
                Text(if (now.muted) "Unmute" else "Mute")
            }
            OutlinedButton(onClick = { MicService.stop(this@MainActivity) }) { Text("Stop") }
        }
        if (now.error.isNotEmpty()) Text(now.error, color = MaterialTheme.colorScheme.error)
        for (pc in running.saved) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("${pc.name}  ${pc.fingerprint}", Modifier.weight(1f))
                OutlinedButton(onClick = { MicService.forget(pc) }) { Text("Forget") }
            }
        }
        Text("Encrypted. This phone: ${running.fingerprint}", style = MaterialTheme.typography.bodySmall)
        if (now.mic.isNotEmpty() && now.live) {
            Text(
                "${now.mic}\nMic delay ${now.micDelayUs.toInt() / 1000} ms, " +
                    "${now.packetsSent} packets sent, ${now.samplesDropped} samples dropped",
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }

    @Composable
    private fun Pairing(code: String, pc: String, waiting: Boolean) {
        Text("$pc wants to connect", style = MaterialTheme.typography.headlineSmall)
        if (waiting) {
            Text(code, style = MaterialTheme.typography.displayMedium)
            Text("Now confirm the same code on $pc. Pairing finishes when both sides have said yes, or stops after a minute.")
            return
        }
        Text("Does the PC show this code?")
        Text(code, style = MaterialTheme.typography.displayMedium)
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Button(onClick = { MicService.answerPairing(true) }) { Text("It matches") }
            OutlinedButton(onClick = { MicService.answerPairing(false) }) { Text("It doesn't") }
        }
    }
}
