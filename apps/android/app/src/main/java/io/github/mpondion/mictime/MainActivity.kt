package io.github.mpondion.mictime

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
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import io.github.mpondion.mictime.ui.DEFAULT_MOTION
import io.github.mpondion.mictime.ui.Demo
import io.github.mpondion.mictime.ui.LocalMotion
import io.github.mpondion.mictime.ui.Mark
import io.github.mpondion.mictime.ui.Motion
import io.github.mpondion.mictime.ui.spec
import io.github.mpondion.mictime.ui.HomeActions
import io.github.mpondion.mictime.ui.HomeScreen
import io.github.mpondion.mictime.ui.HomeState
import io.github.mpondion.mictime.ui.MicTheme
import io.github.mpondion.mictime.ui.Missing
import io.github.mpondion.mictime.ui.PairState
import io.github.mpondion.mictime.ui.PairingScreen
import io.github.mpondion.mictime.ui.PcRow
import io.github.mpondion.mictime.ui.Phase
import io.github.mpondion.mictime.ui.SettingsSheet

/** Hosts the screens and connects them to MicService. */
class MainActivity : ComponentActivity() {
    private var missing by mutableStateOf<Missing?>(null)
    private var sheet by mutableStateOf(false)
    /** Saved PCs while the mic is off, read from storage. */
    private var stored by mutableStateOf(emptyList<PcRow>())
    private var motion by mutableStateOf(DEFAULT_MOTION)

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
        // Another app's window over a button must not collect the tap that confirms a pairing.
        window.decorView.filterTouchesWhenObscured = true
        motion = Motion.saved(this)
        val demo = intent.getStringExtra("demo")?.takeIf { debuggable }
        setContent {
            MicTheme(motion = motion) {
                var marked by rememberSaveable { mutableStateOf(motion == Motion.Off) }
                if (!marked) Mark { marked = true } else if (demo != null) Demo(demo) else Live()
            }
        }
    }

    override fun onStart() {
        super.onStart()
        MicService.visible = true
        readStored()
        // Back from Android's settings, where the permission may have been granted.
        if (missing != null) missing = lacking()
    }

    private fun readStored() {
        stored = Vault.pcs(this).map { PcRow(it.name, it.fingerprint) }
    }

    override fun onStop() {
        MicService.visible = false
        super.onStop()
    }

    /** What the app may not do yet, or null when it can start. */
    private fun lacking(): Missing? {
        val granted = { p: String -> checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED }
        val mic = !granted(Manifest.permission.RECORD_AUDIO)
        val network = asksLocalNetwork && !granted(localNetwork)
        return if (mic || network) Missing(mic, network) else null
    }

    private fun startIfAllowed() {
        missing = lacking()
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
        val pairing = now?.takeIf { it.pairCode.isNotEmpty() }?.let { PairState(it.pairWith, it.pairCode, it.pairWaiting) }
        Sliding(pairing) { pair ->
            if (pair != null) PairingScreen(pair) { MicService.answerPairing(pair.code, it) } else LiveHome(running)
        }
    }

    @Composable
    private fun LiveHome(running: Running?) {
        val now = running?.now
        // A PC paired since the app opened is still paired after Stop.
        LaunchedEffect(running == null) { readStored() }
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
                motion = motion,
                choose = ::choose,
                forget = ::forget,
                close = { sheet = false },
            )
        }
    }

    private fun forget(row: PcRow) {
        val running = MicService.running
        if (running == null) {
            Vault.forget(this, row.name, row.fingerprint)
            readStored()
        } else {
            running.saved.firstOrNull { it.name == row.name && it.fingerprint == row.fingerprint }
                ?.let(MicService::forget)
        }
    }

    private fun choose(m: Motion) {
        motion = m
        m.save(this)
    }

    /** The pairing screen slides in from the right, 240 ms, and out to the left after the answer. */
    @Composable
    private fun Sliding(pairing: PairState?, content: @Composable (PairState?) -> Unit) {
        val m = LocalMotion.current
        AnimatedContent(
            targetState = pairing,
            contentKey = { it?.code },
            transitionSpec = {
                if (m == Motion.Off) {
                    EnterTransition.None togetherWith ExitTransition.None
                } else if (targetState != null) {
                    slideInHorizontally(m.spec(240)) { it } togetherWith slideOutHorizontally(m.spec(240)) { -it / 3 }
                } else {
                    slideInHorizontally(m.spec(240)) { it / 3 } togetherWith slideOutHorizontally(m.spec(240)) { -it }
                }
            },
            label = "pairing",
        ) { content(it) }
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
            SettingsSheet(home.paired, home.fingerprint, "demo", motion, ::choose, {}, { sheet = false })
        }
    }
}
