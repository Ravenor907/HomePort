package app.homeport

import android.content.Context
import android.os.Build
import android.provider.Settings
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.fragment.app.FragmentActivity

/** Picture-quality presets, shared by Settings and the in-session quality picker. */
val QUALITIES = listOf(
    Triple("Best", 25000, 60), Triple("Balanced", 12000, 60),
    Triple("Mobile data", 4000, 30), Triple("Weak signal", 1500, 30),
)

/** "25 Mbit/s · 60 fps" under a preset's name. */
fun qualityLabel(kbps: Int, fps: Int) = "${kbps / 1000f} Mbit/s · $fps fps".replace(".0 ", " ")

/** The phone's name as the PC sees it. */
fun deviceName(context: Context): String =
    Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)
        ?: "${Build.MANUFACTURER} ${Build.MODEL}"

private val BIOMETRIC_AUTH =
    BiometricManager.Authenticators.BIOMETRIC_WEAK or BiometricManager.Authenticators.DEVICE_CREDENTIAL

/** False when the phone has no lock to check against (no fingerprint, face or screen lock). */
fun canBiometric(activity: FragmentActivity) =
    BiometricManager.from(activity).canAuthenticate(BIOMETRIC_AUTH) == BiometricManager.BIOMETRIC_SUCCESS

/** Asks for the phone's fingerprint/face/screen lock; [onResult] gets true on success, false on error or cancel. */
fun promptBiometric(activity: FragmentActivity, title: String, subtitle: String, onResult: (Boolean) -> Unit) {
    BiometricPrompt(activity, androidx.core.content.ContextCompat.getMainExecutor(activity), object : BiometricPrompt.AuthenticationCallback() {
        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) = onResult(true)
        override fun onAuthenticationError(errorCode: Int, errString: CharSequence) = onResult(false)
    }).authenticate(
        BiometricPrompt.PromptInfo.Builder()
            .setTitle(title)
            .setSubtitle(subtitle)
            .setAllowedAuthenticators(BIOMETRIC_AUTH)
            .build(),
    )
}

/** A full-screen, scrollable, centred Column (scrolls so its buttons can be reached on a phone held sideways). */
@Composable
fun Centered(pad: Dp = 0.dp, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(pad),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
        content = content,
    )
}