package io.github.mpondion.mictime.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class MotionTest {
    @Test fun off_means_zero_everywhere() {
        for (base in listOf(30, 160, 220, 540)) assertEquals(0, Motion.Off.ms(base))
    }

    @Test fun slow_is_one_and_a_half_times_normal() {
        assertEquals(Motion.Normal.ms(220) * 3 / 2, Motion.Slow.ms(220))
        assertEquals(110, Motion.Fast.ms(220))
    }

    @Test fun unchosen_follows_DEFAULT_MOTION() {
        assertEquals(DEFAULT_MOTION, Motion.from(null))
        assertEquals(DEFAULT_MOTION, Motion.from("nonsense"))
        assertEquals(Motion.Normal, DEFAULT_MOTION)
        assertEquals(Motion.Slow, Motion.from("Slow"))
    }
}
