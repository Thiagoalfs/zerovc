package xyz.safiroko.zerovc

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import uniffi.zerovc_ffi.FfiChannel
import xyz.safiroko.zerovc.ui.auth.AuthScreen
import xyz.safiroko.zerovc.ui.auth.AuthViewModel
import xyz.safiroko.zerovc.ui.main.MainScreen
import xyz.safiroko.zerovc.ui.main.MainViewModel
import xyz.safiroko.zerovc.ui.theme.ZeroVcColors
import xyz.safiroko.zerovc.ui.theme.ZeroVcTheme

class MainActivity : ComponentActivity() {

    private var pendingVoiceChannel: FfiChannel? = null
    private var pendingInviteCode: String? = null

    private val micPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { grants ->
        val audioGranted = grants[Manifest.permission.RECORD_AUDIO] == true
        val target = pendingVoiceChannel
        pendingVoiceChannel = null
        if (audioGranted && target != null) {
            (application as ZeroVcApp).voiceManager.join(target.id, target.name)
        } else if (!audioGranted) {
            (application as ZeroVcApp).repository.reportError(
                "Permissão de microfone necessária para entrar em canais de voz."
            )
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        captureInviteFromIntent(intent)

        val app = application as ZeroVcApp

        setContent {
            ZeroVcTheme {
                val repoState by app.repository.state.collectAsStateWithLifecycle()

                LaunchedEffect(repoState.isAuthenticated) {
                    val code = pendingInviteCode
                    if (repoState.isAuthenticated && !code.isNullOrBlank()) {
                        pendingInviteCode = null
                        app.repository.joinInvite(code)
                    }
                }

                when {
                    repoState.initializing -> {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(ZeroVcColors.Background),
                            contentAlignment = Alignment.Center
                        ) {
                            CircularProgressIndicator(color = ZeroVcColors.Primary)
                        }
                    }

                    !repoState.isAuthenticated -> {
                        val authVm: AuthViewModel = viewModel(
                            factory = AuthViewModel.Factory(app.repository)
                        )
                        AuthScreen(viewModel = authVm)
                    }

                    else -> {
                        val mainVm: MainViewModel = viewModel(
                            factory = MainViewModel.Factory(app.repository, app.voiceManager)
                        )
                        MainScreen(
                            viewModel = mainVm,
                            onRequestMicPermission = { channel ->
                                ensureAudioPermissionAndJoin(channel)
                            }
                        )
                    }
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        captureInviteFromIntent(intent)
        val app = application as ZeroVcApp
        val code = pendingInviteCode
        if (app.repository.state.value.isAuthenticated && !code.isNullOrBlank()) {
            pendingInviteCode = null
            app.repository.joinInvite(code)
        }
    }

    private fun captureInviteFromIntent(intent: Intent?) {
        val uri = intent?.data ?: return
        if (uri.scheme == "zerovc" && uri.host == "invite") {
            val code = uri.pathSegments.firstOrNull()?.takeIf { it.isNotBlank() }
                ?: uri.lastPathSegment?.takeIf { it.isNotBlank() }
            if (code != null) {
                pendingInviteCode = code
            }
        }
    }

    private fun ensureAudioPermissionAndJoin(channel: FfiChannel) {
        val hasMic = ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.RECORD_AUDIO
        ) == PackageManager.PERMISSION_GRANTED

        if (hasMic) {
            (application as ZeroVcApp).voiceManager.join(channel.id, channel.name)
            return
        }

        pendingVoiceChannel = channel
        val permissions = mutableListOf(Manifest.permission.RECORD_AUDIO)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            permissions += Manifest.permission.BLUETOOTH_CONNECT
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            permissions += Manifest.permission.POST_NOTIFICATIONS
        }
        micPermissionLauncher.launch(permissions.toTypedArray())
    }
}
