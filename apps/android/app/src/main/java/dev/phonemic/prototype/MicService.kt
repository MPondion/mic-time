package dev.phonemic.prototype

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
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

        fun start(context: Context) {
            context.startForegroundService(intent(context, START))
        }

        fun stop(context: Context) = send(context, STOP)
        fun toggleMute(context: Context) = send(context, MUTE)

        // Called from the screen while the service runs, on the main thread.
        fun openPairing() = instance?.mic?.openPairing()
        fun closePairing() = instance?.mic?.closePairing()
        fun answerPairing(matches: Boolean) = instance?.mic?.answerPairing(matches)
        fun forget(pc: SavedPc) {
            instance?.mic?.forgetPc(pc.key)
            instance?.update()
        }

        private var instance: MicService? = null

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
    private var announced: NsdManager.RegistrationListener? = null
    private lateinit var wake: PowerManager.WakeLock
    private lateinit var wifi: WifiManager.WifiLock

    private val refresh = object : Runnable {
        override fun run() {
            update()
            main.postDelayed(this, 150)
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        instance = this
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Microphone", NotificationManager.IMPORTANCE_LOW),
        )
        wake = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "phonemic:live")
        wifi = getSystemService(WifiManager::class.java)
            .createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "phonemic:live")
        wake.setReferenceCounted(false)
        wifi.setReferenceCounted(false)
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
            announce(name, started.fingerprint())
            main.post(refresh)
        } catch (e: Exception) {
            startError = e.message ?: "Could not start"
            stopSelf()
        }
    }

    private fun update() {
        val mic = mic ?: return
        val now = mic.snapshot()
        val pcs = mic.savedPcs()
        if (pcs.map { it.key.toList() } != saved.map { it.key.toList() }) {
            saved = pcs
            Vault.savePcs(this, pcs)
        }
        running = Running(localAddresses(), now, pcs, mic.fingerprint())
        val state = Triple(now.live, now.muted, now.peer)
        if (state == shown) return
        shown = state
        if (now.live) {
            wake.acquire()
            wifi.acquire()
        } else {
            release()
        }
        getSystemService(NotificationManager::class.java)
            .notify(NOTIFICATION, notification(now.live, now.muted, now.peer))
    }

    private fun release() {
        if (wake.isHeld) wake.release()
        if (wifi.isHeld) wifi.release()
    }

    /** Lets the PC find this phone without typing its address. */
    private fun announce(name: String, fingerprint: String) {
        val info = NsdServiceInfo().apply {
            serviceName = name
            serviceType = "_micit._tcp"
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
