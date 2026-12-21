package io.github.mpondion.mictime.ui

import android.graphics.Bitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import java.io.File
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Renders every demo state at 390 x 844 dp, light and dark, to build/shots for review. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w390dp-h844dp-xxhdpi")
class ShotsTest {
    @get:Rule val rule = createComposeRule()

    private fun shoot(name: String, dark: Boolean) {
        val home = Demo.home(name)
        val pair = Demo.pairing(name)
        rule.setContent {
            MicTheme(dark = dark) {
                if (pair != null) PairingScreen(pair) {} else HomeScreen(home!!, HomeActions()) { Demo.LEVEL }
            }
        }
        val out = File(System.getProperty("shots.dir") ?: "build/shots").apply { mkdirs() }
        val bitmap = rule.onRoot().captureToImage().asAndroidBitmap()
        val scale = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.content.Context>()
            .resources.configuration.fontScale
        val tag = if (scale > 1f) "-text${scale}" else ""
        File(out, "$name-${if (dark) "dark" else "light"}$tag.png").outputStream().use {
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    @Test fun live_light() = shoot("live", false)
    @Test fun live_dark() = shoot("live", true)
    @Test fun off_light() = shoot("off", false)
    @Test fun nopc_dark() = shoot("nopc", true)
    @Test fun pairing_light() = shoot("pairing", false)
    @Test fun refused_dark() = shoot("refused", true)

    // Hardest case: a small phone with the largest text size.
    @Config(qualifiers = "w320dp-h640dp-xhdpi", fontScale = 2.0f)
    @Test fun live_small_big_text() = shoot("live", false)

    @Config(qualifiers = "w320dp-h640dp-xhdpi", fontScale = 2.0f)
    @Test fun pairing_small_big_text() = shoot("pairing", true)
}
