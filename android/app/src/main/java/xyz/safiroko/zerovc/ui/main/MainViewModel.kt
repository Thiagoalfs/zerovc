package xyz.safiroko.zerovc.ui.main

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.zerovc_ffi.FfiChannel
import uniffi.zerovc_ffi.FfiDmRoom
import xyz.safiroko.zerovc.core.ZeroVcRepository
import xyz.safiroko.zerovc.core.ZeroVcState
import xyz.safiroko.zerovc.voice.VoiceManager

data class RecoveryDialogState(
    val open: Boolean = false,
    val keyInput: String = "",
    val loading: Boolean = false,
    val error: String? = null
)

class MainViewModel(
    private val repository: ZeroVcRepository,
    private val voiceManager: VoiceManager
) : ViewModel() {

    val state: StateFlow<ZeroVcState> = repository.state

    private val _composerText = MutableStateFlow("")
    val composerText: StateFlow<String> = _composerText.asStateFlow()

    private val _recoveryDialog = MutableStateFlow(RecoveryDialogState())
    val recoveryDialog: StateFlow<RecoveryDialogState> = _recoveryDialog.asStateFlow()

    fun onComposerChange(text: String) {
        _composerText.value = text
    }

    fun sendMessage() {
        val text = _composerText.value
        if (text.isBlank()) return
        _composerText.value = ""
        repository.sendMessage(text)
    }

    fun selectGuild(guildId: String) = repository.selectGuild(guildId)

    fun openChannel(guildId: String, channel: FfiChannel) = repository.openGuildChannel(guildId, channel)

    fun openDm(dm: FfiDmRoom) = repository.openDm(dm)

    fun joinVoice(channel: FfiChannel) = voiceManager.join(channel.id, channel.name)

    fun toggleMute() = voiceManager.toggleMute()

    fun leaveVoice() = voiceManager.leave()

    fun openRecoveryDialog() {
        _recoveryDialog.value = RecoveryDialogState(open = true)
    }

    fun closeRecoveryDialog() {
        _recoveryDialog.value = RecoveryDialogState(open = false)
    }

    fun onRecoveryKeyChange(value: String) {
        _recoveryDialog.update { it.copy(keyInput = value, error = null) }
    }

    fun submitRecoveryKey() {
        val key = _recoveryDialog.value.keyInput.trim()
        if (key.isEmpty()) {
            _recoveryDialog.update { it.copy(error = "Cole sua chave de recuperação.") }
            return
        }
        viewModelScope.launch {
            _recoveryDialog.update { it.copy(loading = true, error = null) }
            runCatching {
                repository.restoreRecoveryKey(key)
            }.onSuccess {
                _recoveryDialog.value = RecoveryDialogState(open = false)
            }.onFailure { e ->
                _recoveryDialog.update {
                    it.copy(loading = false, error = ZeroVcRepository.formatError(e))
                }
            }
        }
    }

    fun joinInvite(code: String) = repository.joinInvite(code)

    fun dismissUpdateBanner() = repository.dismissUpdateBanner()

    fun clearError() = repository.clearError()

    fun clearNotice() = repository.clearNotice()

    fun logout() {
        voiceManager.leave()
        viewModelScope.launch {
            repository.logout()
        }
    }

    class Factory(
        private val repository: ZeroVcRepository,
        private val voiceManager: VoiceManager
    ) : ViewModelProvider.Factory {
        @Suppress("UNCHECKED_CAST")
        override fun <T : ViewModel> create(modelClass: Class<T>): T {
            return MainViewModel(repository, voiceManager) as T
        }
    }
}
