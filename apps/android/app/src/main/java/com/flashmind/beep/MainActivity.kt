package com.flashmind.beep

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.tooling.preview.Preview
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import com.flashmind.beep.core.BeepBackend
import com.flashmind.beep.core.BeepUiState
import com.flashmind.beep.core.BeepViewModel
import com.flashmind.beep.core.EncryptedBeepPreferencesStore
import com.flashmind.beep.core.PreviewBeepBackend
import com.flashmind.beep.screens.BeepNavHost
import com.flashmind.beep.theme.BeepTheme
import com.flashmind.beep.theme.ThemePreference

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)

        val prefsStore = EncryptedBeepPreferencesStore(applicationContext)

        setContent {
            // Once `scripts/android-ffi.sh` generates `uniffi.beep_mobile_ffi`, swap
            // `PreviewBeepBackend()` for `UniFfiBeepBackend(filesDir.resolve("beep-mesh").absolutePath)`.
            val backend: BeepBackend = remember { PreviewBeepBackend() }
            val viewModel: BeepViewModel = viewModel(
                factory = BeepViewModel.Factory(
                    backend = backend,
                    prefs = prefsStore,
                ),
            )
            val uiState by viewModel.uiState.collectAsStateWithLifecycle()

            BeepTheme(themePreference = uiState.themePreference) {
                BeepNavHost(
                    uiState = uiState,
                    onEvent = viewModel::onEvent,
                )
            }
        }
    }
}

@Preview(showBackground = true, widthDp = 393, heightDp = 852)
@Composable
private fun BeepAppDarkPreview() {
    val previewBackend = remember { PreviewBeepBackend() }
    val state = remember {
        BeepUiState(
            banner = previewBackend.meshBanner(),
            machines = previewBackend.machines(),
            projects = previewBackend.projects(),
            sessions = previewBackend.sessions(),
            openSession = previewBackend.openSession(),
            openDiff = previewBackend.openDiff(),
            models = previewBackend.models(),
            themePreference = ThemePreference.DARK,
        )
    }
    BeepTheme(themePreference = ThemePreference.DARK) {
        BeepNavHost(
            uiState = state,
            onEvent = {},
        )
    }
}
