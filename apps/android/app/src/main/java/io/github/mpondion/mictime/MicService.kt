package io.github.mpondion.mictime

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkRequest
import android.graphics.drawable.Icon
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.net.Inet4Address
import java.net.NetworkInterface
import uniffi.mic_android.PhoneMic
import uniffi.mic_android.SavedPc
import uniffi.mic_android.Snapshot

/** What the screen shows. Null while the mic is off. */
data class Running(
    val addresses: List<String>,
    val now: Snapshot,
    val saved: List<SavedPc>,
    val fingerprint: String,
)

/** Keeps the microphone link alive with the screen off. Sound itself is handled in Rust. */
class MicService : Service() {
    companion object {
        private const val START = "start"
        private const val STOP = "stop"
        private const val MUTE = "mute"
        private const val CHANNEL = "mic"
        private const val NOTIFICATION = 1

        var running by mutableStateOf<Running?>(null)
            private set
        var startError by mutableStateOf<String?>(null)
            private set

        /** Loudest sound since the last look, 0 to 1. Polled only while seen and live. */
        var level by mutableFloatStateOf(0f)
            private set

        /** The screen is on and showing the app. Set by the activity. */
        var visible = false
            set(value) {
                if (field == value) return
                field = value
                instance?.reschedule()
            }

        fun start(context: Context) {
            context.startForegroundService(intent(context, START))
        }

        fun stop(context: Context) = send(context, STOP)
        fun toggleMute(context: Context) = send(context, MUTE)

        // Called from the screen while the service runs, on the main thread.
        fun openPairing() = instance?.mic?.openPairing()
        fun closePairing() = instance?.mic?.closePairing()
        fun answerPairing(code: String, matches: Boolean) = instance?.mic?.answerPairing(code, matches)
        fun forget(pc: SavedPc) {
            instance?.mic?.forgetPc(pc.key)
            instance?.update()
        }

        private var instance: MicService? = null

        /** Pair a PC was tapped while off: open pairing as soon as the engine runs. */
        var pairWhenStarted = false

        /** This phone's fingerprint from the last start, so the screen can show it while off. */
        fun lastFingerprint(context: Context): String =
            context.getSharedPreferences("mic", Context.MODE_PRIVATE).getString("fingerprint", "").orEmpty()

        // Only reachable while the service runs, so a plain start is allowed.
        private fun send(context: Context, action: String) {
            context.startService(intent(context, action))
        }

        private fun intent(context: Context, action: String) =
            Intent(context, MicService::class.java).setAction(action)
    }

    private val main = Handler(Looper.getMainLooper())
    private var mic: PhoneMic? = null
    private var shown: Triple<Boolean, Boolean, String>? = null
    private var saved: List<SavedPc> = emptyList()
    private var seen: ULong? = null
    private var fingerprint = ""
    private var addresses: List<String> = emptyList()
    private var watching: ConnectivityManager.NetworkCallback? = null
    private var announced: NsdManager.RegistrationListener? = null
    private lateinit var wake: PowerManager.WakeLock
    private lateinit var wifi: List<WifiManager.WifiLock>

    private val refresh = object : Runnable {
        override fun run() {
            update()
            main.postDelayed(this, Refresh.stateEveryMs(visible))
        }
    }

    private val meter = object : Runnable {
        override fun run() {
            val every = Refresh.levelEveryMs(visible, running?.now?.live == true)
            val mic = mic
            if (every == null || mic == null) {
                level = 0f
                return
            }
            level = mic.level()
            main.postDelayed(this, every)
        }
    }

    /** Starts over with the timing for what is seen now, and catches up at once. */
    private fun reschedule() {
        main.removeCallbacks(refresh)
        main.removeCallbacks(meter)
        if (mic == null) return
        main.post(refresh)
        main.post(meter)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        instance = this
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Microphone", NotificationManager.IMPORTANCE_LOW),
        )
        wake = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "mictime:live")
        // Low latency works only while the screen is on. Up to Android 13 the older mode also keeps
        // the Wi-Fi awake with the screen off; later versions treat it as low latency.
        @Suppress("DEPRECATION")
        val modes = listOf(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, WifiManager.WIFI_MODE_FULL_HIGH_PERF)
        wifi = modes.map { getSystemService(WifiManager::class.java).createWifiLock(it, "mictime:live") }
        wake.setReferenceCounted(false)
        wifi.forEach { it.setReferenceCounted(false) }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            START -> begin()
            MUTE -> mic?.let {
                it.setMuted(!it.snapshot().muted)
                update()
            }
            else -> stopSelf()
        }
        // Android refuses to reopen a microphone from the background, so never restart alone.
        return START_NOT_STICKY
    }

    private fun begin() {
        startError = null
        startForeground(
            NOTIFICATION,
            notification(live = false, muted = false, peer = ""),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE,
        )
        if (mic != null) return
        try {
            saved = Vault.pcs(this)
            val name = Settings.Global.getString(contentResolver, "device_name")
                ?: android.os.Build.MODEL
            val started = PhoneMic.start(Vault.identity(this), name, saved)
            mic = started
            fingerprint = started.fingerprint()
            getSharedPreferences("mic", MODE_PRIVATE).edit().putString("fingerprint", fingerprint).apply()
            if (pairWhenStarted) {
                pairWhenStarted = false
                started.openPairing()
            }
            announce(name, fingerprint)
            watchNetworks()
            reschedule()
        } catch (e: Exception) {
            startError = e.message ?: "Could not start"
            stopSelf()
        }
    }

    private fun update() {
        val mic = mic ?: return
        val changes = mic.changes()
        if (changes == seen) return
        seen = changes
        val now = mic.snapshot()
        val pcs = mic.savedPcs()
        if (pcs.map { it.key.toList() } != saved.map { it.key.toList() }) {
            saved = pcs
            Vault.savePcs(this, pcs)
        }
        val wasLive = running?.now?.live == true
        running = Running(addresses, now, pcs, fingerprint)
        if (now.live != wasLive) reschedule()
        val state = Triple(now.live, now.muted, now.peer)
        if (state == shown) return
        shown = state
        if (now.live) {
            wake.acquire()
            wifi.forEach { it.acquire() }
        } else {
            release()
        }
        getSystemService(NotificationManager::class.java)
            .notify(NOTIFICATION, notification(now.live, now.muted, now.peer))
    }

    /** The address shown changes only when the network does, so it is not listed on every look. */
    private fun watchNetworks() {
        addresses = localAddresses()
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onLinkPropertiesChanged(network: Network, link: LinkProperties) = changed()
            override fun onLost(network: Network) = changed()
            private fun changed() {
                main.post {
                    val now = localAddresses()
                    if (now == addresses) return@post
                    addresses = now
                    running = running?.copy(addresses = now)
                }
            }
        }
        runCatching {
            // Every network, not only the default: the Wi-Fi may not be the default one.
            getSystemService(ConnectivityManager::class.java)
                .registerNetworkCallback(NetworkRequest.Builder().build(), callback)
            watching = callback
        }
    }

    private fun release() {
        if (wake.isHeld) wake.release()
        wifi.filter { it.isHeld }.forEach { it.release() }
    }

    /** Lets the PC find this phone without typing its address. */
    private fun announce(name: String, fingerprint: String) {
        val info = NsdServiceInfo().apply {
            serviceName = name
            serviceType = "_mictime._tcp"
            port = 47801
            setAttribute("id", fingerprint)
            setAttribute("v", "1")
        }
        val listener = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) {}
            override fun onRegistrationFailed(info: NsdServiceInfo, error: Int) {}
            override fun onServiceUnregistered(info: NsdServiceInfo) {}
            override fun onUnregistrationFailed(info: NsdServiceInfo, error: Int) {}
        }
        // Finding is a convenience: typing the address still works if this fails.
        runCatching {
            getSystemService(NsdManager::class.java)
                .registerService(info, NsdManager.PROTOCOL_DNS_SD, listener)
            announced = listener
        }
    }

    override fun onDestroy() {
        announced?.let { l ->
            runCatching { getSystemService(NsdManager::class.java).unregisterService(l) }
        }
        announced = null
        main.removeCallbacks(refresh)
        main.removeCallbacks(meter)
        watching?.let { c ->
            runCatching { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(c) }
        }
        watching = null
        mic?.stop()
        mic?.close()
        mic = null
        running = null
        instance = null
        release()
        super.onDestroy()
    }

    private fun notification(live: Boolean, muted: Boolean, peer: String): Notification {
        val title = when {
            live && muted -> "Muted on $peer"
            live -> "Mic is live on $peer"
            else -> "Waiting for your PC"
        }
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_mic)
            .setContentTitle(title)
            .setContentIntent(open)
            .setOngoing(true)
            .setForegroundServiceBehavior31()
            .addAction(action(if (muted) "Unmute" else "Mute", MUTE, 1))
            .addAction(action("Stop", STOP, 2))
            .build()
    }

    /** Newer phones delay this notification by ten seconds unless told not to. */
    private fun Notification.Builder.setForegroundServiceBehavior31() = apply {
        if (android.os.Build.VERSION.SDK_INT >= 31) {
            setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        }
    }

    private fun action(label: String, action: String, id: Int): Notification.Action {
        val tap = PendingIntent.getService(
            this, id, intent(this, action), PendingIntent.FLAG_IMMUTABLE,
        )
        val icon = Icon.createWithResource(this, R.drawable.ic_mic)
        return Notification.Action.Builder(icon, label, tap).build()
    }

    private fun localAddresses(): List<String> = runCatching {
        NetworkInterface.getNetworkInterfaces().toList()
            // Mobile data interfaces can look private too, so keep Wi-Fi, hotspot and cable.
            .filter { it.isUp && Regex("(wlan|swlan|ap|eth|rndis|ncm).*").matches(it.name) }
            .flatMap { it.inetAddresses.toList() }
            .filter { it is Inet4Address && it.isSiteLocalAddress }
            .mapNotNull { it.hostAddress }
    }.getOrDefault(emptyList())
}
