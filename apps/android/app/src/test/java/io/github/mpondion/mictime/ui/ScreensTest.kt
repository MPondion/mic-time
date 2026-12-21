package io.github.mpondion.mictime.ui

import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
class ScreensTest {
    @get:Rule val rule = createComposeRule()

    private val pc = listOf(PcRow("MY-PC", "AB-CD-EF-01"))
    private fun home(state: HomeState, actions: HomeActions = HomeActions()) =
        rule.setContent { MicTheme(dark = false) { HomeScreen(state, actions, level = { 0.5f }) } }

    private fun shows(vararg texts: String) = texts.forEach {
        rule.onNodeWithText(it).performScrollTo().assertIsDisplayed()
    }

    @Test fun off_offers_start() {
        home(HomeState(Phase.Off, paired = pc))
        shows("Off", "Ready when you are", "The microphone is closed until you tap Start.")
        rule.onNodeWithText("Start").assertHasClickAction()
    }

    @Test fun waiting_offers_stop() {
        home(HomeState(Phase.Waiting, paired = pc))
        shows("Waiting", "Waiting for your PC", "Open Mic Time on your PC. Both need the same Wi-Fi.")
        rule.onNodeWithText("Stop").assertHasClickAction()
    }

    @Test fun live_names_the_pc() {
        home(HomeState(Phase.Live, pc = "MY-PC", paired = pc))
        shows("Live", "Live on MY-PC", "Encrypted, on Wi-Fi.")
        rule.onNodeWithText("Mute").assertHasClickAction()
    }

    @Test fun muted_offers_unmute() {
        home(HomeState(Phase.Muted, pc = "MY-PC", paired = pc))
        shows("Muted", "Muted on MY-PC")
        rule.onNodeWithText("Unmute").assertHasClickAction()
    }

    @Test fun no_pc_makes_pairing_the_main_button() {
        var paired = false
        home(HomeState(Phase.Off), HomeActions(pair = { paired = true }))
        shows("Pair your PC to begin")
        rule.onNodeWithText("Pair a PC").performScrollTo().performClick()
        assertTrue(paired)
    }

    @Test fun engine_error_is_shown() {
        home(HomeState(Phase.Off, paired = pc, error = "Could not open the microphone"))
        shows("Could not open the microphone")
    }

    @Test fun missing_permission_offers_settings() {
        var opened = false
        home(HomeState(Phase.Off, paired = pc, missing = Missing(mic = true, network = true)),
            HomeActions(openSettings = { opened = true }))
        shows("Mic Time needs permission")
        rule.onNodeWithText("Microphone", substring = true).performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Nearby devices", substring = true).performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Open settings").performScrollTo().performClick()
        assertTrue(opened)
    }

    @Test fun pairing_asks_about_the_code() {
        var answer: Boolean? = null
        rule.setContent {
            MicTheme(dark = false) { PairingScreen(PairState("MY-PC", "361 408", false), { answer = it }) }
        }
        shows("MY-PC wants to connect", "361 408")
        rule.onNodeWithText("It doesn't").performClick()
        assertEquals(false, answer)
    }

    @Test fun pairing_answer_survives_rotation() {
        val tester = StateRestorationTester(rule)
        tester.setContent {
            MicTheme(dark = false) { PairingScreen(PairState("MY-PC", "361 408", false), {}) }
        }
        rule.onNodeWithText("It matches").performClick()
        tester.emulateSavedInstanceStateRestore()
        shows("Now confirm the same code on MY-PC.")
        rule.onNodeWithText("It matches").assertDoesNotExist()
    }

    private fun stateChange(motion: Motion) {
        rule.mainClock.autoAdvance = false
        var state by mutableStateOf(HomeState(Phase.Waiting, paired = pc))
        rule.setContent { MicTheme(dark = false, motion = motion) { HomeScreen(state, HomeActions(), level = { 0f }) } }
        rule.mainClock.advanceTimeBy(5_000)
        rule.runOnUiThread {
            state = HomeState(Phase.Live, pc = "MY-PC", paired = pc)
            Snapshot.sendApplyNotifications()
        }
        rule.mainClock.advanceTimeByFrame()
        rule.mainClock.advanceTimeByFrame()
    }

    @Test fun state_change_with_motion_off_is_instant() {
        stateChange(Motion.Off)
        rule.onNodeWithText("Waiting for your PC").assertDoesNotExist()
        rule.onNodeWithText("Live on MY-PC").assertExists()
    }

    @Test fun state_change_with_normal_motion_cross_fades() {
        stateChange(Motion.Normal)
        rule.onNodeWithText("Waiting for your PC").assertExists()
        rule.mainClock.advanceTimeBy(400)
        rule.onNodeWithText("Waiting for your PC").assertDoesNotExist()
    }

    @Test fun settings_sheet_changes_animation_speed() {
        var chosen: Motion? = null
        rule.setContent { MicTheme(dark = false) { SettingsContent(pc, "B3-70", "0.1", Motion.Normal, { chosen = it }) {} } }
        rule.onNodeWithText("Slow").performClick()
        assertEquals(Motion.Slow, chosen)
    }

    @Test fun forgetting_a_pc_takes_a_second_tap() {
        var gone: PcRow? = null
        val pc = PcRow("MY-PC", "B3-70")
        rule.setContent { MicTheme(dark = false) { SettingsContent(listOf(pc), "", "0.1", Motion.Normal, {}) { gone = it } } }
        rule.onNodeWithText("Forget").performScrollTo().performClick()
        assertEquals(null, gone)
        rule.onNodeWithText("Yes, forget it").performClick()
        assertEquals(pc, gone)
    }

    @Test fun the_settings_button_has_a_name_for_screen_readers() {
        var opened = false
        home(HomeState(Phase.Off), HomeActions(openSheet = { opened = true }))
        rule.onNodeWithContentDescription("Settings").performClick()
        assertTrue(opened)
    }

    @Config(qualifiers = "w320dp-h640dp", fontScale = 2.0f)
    @Test fun paired_buttons_stack_at_large_text() {
        rule.setContent {
            MicTheme(dark = false) { PairingScreen(PairState("MY-PC", "361 408", false), {}) }
        }
        val yes = rule.onNodeWithText("It matches").fetchSemanticsNode().boundsInRoot
        val no = rule.onNodeWithText("It doesn't").fetchSemanticsNode().boundsInRoot
        assertEquals(yes.left, no.left, 1f)
        assertTrue("stacked", no.top >= yes.bottom)
    }

    @Test fun every_button_is_at_least_48dp() {
        home(HomeState(Phase.Live, pc = "MY-PC", paired = pc))
        val min = with(rule.density) { 48.dp.toPx() } - 0.5f
        val nodes = rule.onAllNodes(hasClickAction()).fetchSemanticsNodes()
        assertTrue(nodes.size >= 4)
        for (n in nodes) {
            // Laid-out size, not on-screen bounds: buttons scrolled off the small test screen count too.
            val size = n.size
            assertTrue("${n.config} is ${size.width} x ${size.height}", size.width >= min && size.height >= min)
        }
    }
}
