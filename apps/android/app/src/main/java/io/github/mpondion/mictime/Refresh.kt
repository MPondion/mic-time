package io.github.mpondion.mictime

/** How often the service looks at the engine. Nothing is redrawn unless it changed. */
object Refresh {
    /** State: live, muted, pairing, saved PCs. Hidden, only the notification needs it. */
    fun stateEveryMs(visible: Boolean): Long = if (visible) 250L else 1000L

    /** The level dial, only while someone can see it move. Null: not polled. */
    fun levelEveryMs(visible: Boolean, live: Boolean): Long? = if (visible && live) 50L else null
}
