package dev.phonemic.prototype

import android.Manifest
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import dev.phonemic.prototype.ui.Demo
import dev.phonemic.prototype.ui.HomeActions
import dev.phonemic.prototype.ui.HomeScreen
import dev.phonemic.prototype.ui.HomeState
import dev.phonemic.prototype.ui.MicTheme
import dev.phonemic.prototype.ui.Missing
import dev.phonemic.prototype.ui.PairState
import dev.phonemic.prototype.ui.PairingScreen
import dev.phonemic.prototype.ui.PcRow
import dev.phonemic.prototype.ui.Phase
import dev.phonemic.prototype.ui.SettingsSheet

/** Hosts the screens and connects them to MicService. */
class MainActivity : ComponentActivity() {
    private var missing by mutableStateOf<Missing?>(null)
    private var sheet by mutableStateOf(false)
    /** Saved PCs while the mic is off, read from storage. */
    private var stored by mutableStateOf(emptyList<PcRow>())

    /** Android 17 asks before an app may talk to devices on the Wi-Fi. */
    private val localNetwork = "android.permission.ACCESS_LOCAL_NETWORK"
    private val asksLocalNetwork = Build.VERSION.SDK_INT >= 37

    private val ask =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
            startIfAllowed()
        }

    private val debuggable get() = applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val demo = intent.getStringExtra("demo")?.takeIf { debuggable }
        setContent { MicTheme { if (demo != null) Demo(demo) else Live() } }
    }

    override fun onStart() {
        super.onStart()
        MicService.visible = true
        stored = Vault.pcs(this).map { PcRow(it.name, it.fingerprint) }
    }

    override fun onStop() {
        MicService.visible = false
        super.onStop()
    }

    private fun startIfAllowed() {
        val granted = { p: String -> checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED }
        val mic = !granted(Manifest.permission.RECORD_AUDIO)
        val network = asksLocalNetwork && !granted(localNetwork)
        missing = if (mic || network) Missing(mic, network) else null
        if (missing == null) MicService.start(this) else MicService.pairWhenStarted = false
    }

    private fun requestStart() {
        val wanted = buildList {
            add(Manifest.permission.RECORD_AUDIO)
            if (Build.VERSION.SDK_INT >= 33) add(Manifest.permission.POST_NOTIFICATIONS)
            if (asksLocalNetwork) add(localNetwork)
        }
        ask.launch(wanted.toTypedArray())
    }

    private fun openAppSettings() {
        startActivity(
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)),
        )
    }

    private val actions = HomeActions(
        start = ::requestStart,
        stop = { MicService.stop(this) },
        mute = { MicService.toggleMute(this) },
        pair = {
            if (MicService.running == null) {
                MicService.pairWhenStarted = true
                requestStart()
            } else {
                MicService.openPairing()
            }
        },
        stopPairing = { MicService.closePairing() },
        openSettings = ::openAppSettings,
        openSheet = { sheet = true },
    )

    @Composable
    private fun Live() {
        val running = MicService.running
        val now = running?.now
        if (now != null && now.pairCode.isNotEmpty()) {
            return PairingScreen(PairState(now.pairWith, now.pairCode, now.pairWaiting)) {
                MicService.answerPairing(it)
            }
        }
        val paired = running?.saved?.map { PcRow(it.name, it.fingerprint) } ?: stored
        val state = HomeState(
            phase = when {
                now == null -> Phase.Off
                now.live && now.muted -> Phase.Muted
                now.live -> Phase.Live
                else -> Phase.Waiting
            },
            pc = now?.peer.orEmpty(),
            paired = paired,
            fingerprint = running?.fingerprint ?: MicService.lastFingerprint(this),
            error = now?.error?.takeIf { it.isNotEmpty() } ?: MicService.startError,
            missing = missing,
            pairingOpen = now?.pairingOpen == true,
        )
        HomeScreen(state, actions) { MicService.level }
        if (sheet) {
            SettingsSheet(
                paired = paired,
                fingerprint = state.fingerprint,
                version = packageManager.getPackageInfo(packageName, 0).versionName.orEmpty(),
                forget = { row -> running?.saved?.firstOrNull { it.name == row.name && it.fingerprint == row.fingerprint }?.let(MicService::forget) },
                close = { sheet = false },
            )
        }
    }

    @Composable
    private fun Demo(name: String) {
        val home = remember { Demo.home(name) }
        val pair = remember { Demo.pairing(name) }
        when {
            pair != null -> PairingScreen(pair) {}
            home != null -> HomeScreen(home, HomeActions(openSheet = { sheet = true })) { Demo.LEVEL }
        }
        if (sheet && home != null) {
            SettingsSheet(home.paired, home.fingerprint, "demo", {}, { sheet = false })
        }
    }
}
