package io.github.mpondion.mictime.ui

/** Plain state for the screens. MainActivity builds it from MicService; the demo builds it from made-up data. */
enum class Phase { Off, Waiting, Live, Muted }

data class PcRow(val name: String, val fingerprint: String)

/** What the system refused. Shown instead of starting. */
data class Missing(val mic: Boolean, val network: Boolean)

data class HomeState(
    val phase: Phase,
    /** The PC on the other end while live or muted. */
    val pc: String = "",
    val paired: List<PcRow> = emptyList(),
    /** This phone's fingerprint, empty until the engine has run once. */
    val fingerprint: String = "",
    val error: String? = null,
    val missing: Missing? = null,
    val pairingOpen: Boolean = false,
)

data class PairState(val pc: String, val code: String, val waiting: Boolean)

class HomeActions(
    val start: () -> Unit = {},
    val stop: () -> Unit = {},
    val mute: () -> Unit = {},
    val pair: () -> Unit = {},
    val stopPairing: () -> Unit = {},
    val openSettings: () -> Unit = {},
    val openSheet: () -> Unit = {},
)
