package xyz.safiroko.zerovc.voice

import android.content.Context
import android.util.Base64
import io.livekit.android.LiveKit
import io.livekit.android.RoomOptions
import io.livekit.android.e2ee.BaseKeyProvider
import io.livekit.android.e2ee.E2EEOptions
import io.livekit.android.room.Room
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import uniffi.zerovc_ffi.FfiVoiceConnection
import xyz.safiroko.zerovc.core.VoiceUiState
import xyz.safiroko.zerovc.core.ZeroVcRepository

/**
 * Gerencia a sala LiveKit (com suporte a E2EE via [BaseKeyProvider]) e o [VoiceCallService].
 */
class VoiceManager(
    context: Context,
    private val repository: ZeroVcRepository
) {
    private val appContext = context.applicationContext
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private var activeRoom: Room? = null

    fun join(channelId: String, channelName: String) {
        scope.launch {
            repository.updateVoiceState {
                it.copy(
                    connecting = true,
                    connected = false,
                    channelId = channelId,
                    channelName = channelName
                )
            }
            try {
                // Desconecta sala anterior caso exista
                disconnectInternal(notifyBackend = false)

                val conn: FfiVoiceConnection = repository.joinVoiceChannel(channelId)
                val roomOptions = buildRoomOptions(conn)
                val room = LiveKit.create(appContext = appContext, options = roomOptions)
                activeRoom = room

                room.connect(url = conn.livekitUrl, token = conn.token)
                room.localParticipant.setMicrophoneEnabled(true)

                VoiceCallService.start(appContext, channelName)

                repository.updateVoiceState {
                    VoiceUiState(
                        connected = true,
                        connecting = false,
                        channelId = channelId,
                        channelName = channelName,
                        roomName = conn.roomName,
                        muted = false,
                        e2eeEnabled = conn.e2eeEnabled
                    )
                }
            } catch (e: Exception) {
                disconnectInternal(notifyBackend = true)
                repository.updateVoiceState { VoiceUiState() }
                repository.clearNotice()
                repository.joinVoiceError(e)
            }
        }
    }

    fun toggleMute() {
        val room = activeRoom ?: return
        val currentlyMuted = repository.state.value.voice.muted
        val nextMuted = !currentlyMuted
        scope.launch {
            runCatching {
                room.localParticipant.setMicrophoneEnabled(!nextMuted)
                repository.updateVoiceState { it.copy(muted = nextMuted) }
            }
        }
    }

    fun leave() {
        scope.launch {
            disconnectInternal(notifyBackend = true)
            repository.updateVoiceState { VoiceUiState() }
        }
    }

    private suspend fun disconnectInternal(notifyBackend: Boolean) {
        activeRoom?.let { room ->
            runCatching { room.disconnect() }
            runCatching { room.release() }
        }
        activeRoom = null
        runCatching { VoiceCallService.stop(appContext) }
        if (notifyBackend) {
            runCatching { repository.leaveVoiceChannel() }
        }
    }

    private fun buildRoomOptions(conn: FfiVoiceConnection): RoomOptions {
        val keyB64 = conn.e2eeKeyBase64
        if (conn.e2eeEnabled && !keyB64.isNullOrBlank()) {
            val rawKey = runCatching { Base64.decode(keyB64, Base64.DEFAULT) }.getOrNull()
            if (rawKey != null && rawKey.isNotEmpty()) {
                val keyProvider = BaseKeyProvider(isSharedKey = true)
                keyProvider.setSharedKey(rawKey, keyIndex = 0)
                val e2eeOptions = E2EEOptions(keyProvider = keyProvider)
                return RoomOptions(
                    adaptiveStream = true,
                    dynacast = true,
                    e2eeOptions = e2eeOptions
                )
            }
        }
        return RoomOptions(
            adaptiveStream = true,
            dynacast = true
        )
    }

    private fun ZeroVcRepository.joinVoiceError(e: Exception) {
        // Reutiliza o canal de erro do repositório via aviso no estado
        updateVoiceState { VoiceUiState() }
        reportError("Não foi possível entrar na chamada: ${ZeroVcRepository.formatError(e)}")
    }
}
