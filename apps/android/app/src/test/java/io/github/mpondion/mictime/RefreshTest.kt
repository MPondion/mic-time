package io.github.mpondion.mictime

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RefreshTest {
    @Test fun hidden_checks_state_once_a_second() = assertEquals(1000L, Refresh.stateEveryMs(visible = false))

    @Test fun visible_checks_state_four_times_a_second() = assertEquals(250L, Refresh.stateEveryMs(visible = true))

    @Test fun level_is_not_polled_when_hidden_or_not_live() {
        assertNull(Refresh.levelEveryMs(visible = false, live = true))
        assertNull(Refresh.levelEveryMs(visible = true, live = false))
        assertNull(Refresh.levelEveryMs(visible = false, live = false))
    }

    @Test fun level_is_polled_20_times_a_second_when_seen_and_live() =
        assertEquals(50L, Refresh.levelEveryMs(visible = true, live = true))
}
