package io.github.mpondion.mictime.ui

/** Made-up states for layout checks (debug builds only): `adb shell am start ... --es demo live`. */
object Demo {
    private val pc = listOf(PcRow("MY-PC", "4F-2A-91-C7"))
    private const val ME = "B3-70-1E-5D"

    fun home(name: String): HomeState? = when (name) {
        "off" -> HomeState(Phase.Off, paired = pc, fingerprint = ME)
        "waiting" -> HomeState(Phase.Waiting, paired = pc, fingerprint = ME)
        "live" -> HomeState(Phase.Live, pc = "MY-PC", paired = pc, fingerprint = ME)
        "muted" -> HomeState(Phase.Muted, pc = "MY-PC", paired = pc, fingerprint = ME)
        "nopc" -> HomeState(Phase.Off)
        "refused" -> HomeState(Phase.Off, paired = pc, fingerprint = ME, missing = Missing(mic = true, network = true))
        "error" -> HomeState(Phase.Off, paired = pc, fingerprint = ME, error = "Could not open the microphone: another app is using it.")
        else -> null
    }

    fun pairing(name: String): PairState? = if (name == "pairing") PairState("MY-PC", "361 408", false) else null

    const val LEVEL = 0.62f
}
