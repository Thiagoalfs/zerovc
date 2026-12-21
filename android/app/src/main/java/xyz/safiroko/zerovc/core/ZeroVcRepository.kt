package xyz.safiroko.zerovc.core

import android.content.Context
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.zerovc_ffi.FfiChannel
import uniffi.zerovc_ffi.FfiCoreEvent
import uniffi.zerovc_ffi.FfiDmRoom
import uniffi.zerovc_ffi.FfiEventKind
import uniffi.zerovc_ffi.FfiEventListener
import uniffi.zerovc_ffi.FfiException
import uniffi.zerovc_ffi.FfiGuild
import uniffi.zerovc_ffi.FfiLoginOutcome
import uniffi.zerovc_ffi.FfiMessage
import uniffi.zerovc_ffi.FfiRegisterResult
import uniffi.zerovc_ffi.FfiServerHealth
import uniffi.zerovc_ffi.FfiUpdateInfo
import uniffi.zerovc_ffi.FfiUser
import uniffi.zerovc_ffi.FfiVoiceConnection
import uniffi.zerovc_ffi.ZeroVcClient
import xyz.safiroko.zerovc.BuildConfig
import java.io.File

data class VoiceUiState(
    val connected: Boolean = false,
    val connecting: Boolean = false,
    val channelId: String? = null,
    val channelName: String? = null,
    val roomName: String? = null,
    val muted: Boolean = false,
    val e2eeEnabled: Boolean = false
)

sealed interface ActiveConversation {
    data class GuildChannel(
        val guildId: String,
        val channel: FfiChannel
    ) : ActiveConversation

    data class DirectMessage(
        val dm: FfiDmRoom
    ) : ActiveConversation
}

data class ZeroVcState(
    val initializing: Boolean = true,
    val serverUrl: String = "",
    val isAuthenticated: Boolean = false,
    val currentUser: FfiUser? = null,
    val wsConnected: Boolean = false,
    val e2eeReady: Boolean = false,
    val guilds: List<FfiGuild> = emptyList(),
    val channelsByGuild: Map<String, List<FfiChannel>> = emptyMap(),
    val selectedGuildId: String? = null,
    val dmRooms: List<FfiDmRoom> = emptyList(),
    val activeConversation: ActiveConversation? = null,
    val messages: List<FfiMessage> = emptyList(),
    val loadingMessages: Boolean = false,
    val sendingMessage: Boolean = false,
    val voice: VoiceUiState = VoiceUiState(),
    val availableUpdate: FfiUpdateInfo? = null,
    val lastError: String? = null,
    val statusNotice: String? = null
)

/**
 * Repositório singleton que gerencia a instância nativa [ZeroVcClient] (Rust UniFFI)
 * e expõe o estado reativo da aplicação via [StateFlow].
 */
class ZeroVcRepository private constructor(context: Context) {

    private val appContext = context.applicationContext
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _state = MutableStateFlow(ZeroVcState())
    val state: StateFlow<ZeroVcState> = _state.asStateFlow()

    private val listener = object : FfiEventListener {
        override fun onEvent(event: FfiCoreEvent) {
            handleCoreEvent(event)
        }
    }

    private val client: ZeroVcClient by lazy {
        val dataDir = File(appContext.filesDir, "zerovc-core").apply { mkdirs() }
        val secretStore = AndroidSecretStore(appContext)
        ZeroVcClient(
            dataDir = dataDir.absolutePath,
            baseUrl = "",
            secretStore = secretStore,
            listener = listener
        )
    }

    fun initialize() {
        scope.launch {
            try {
                val currentServerUrl = client.getServerUrl()
                _state.update { it.copy(serverUrl = currentServerUrl) }
                val hasSession = client.hasSavedSession()
                if (hasSession) {
                    bootstrapAndConnect()
                } else {
                    _state.update {
                        it.copy(
                            initializing = false,
                            serverUrl = currentServerUrl,
                            isAuthenticated = false
                        )
                    }
                }
            } catch (e: Exception) {
                _state.update {
                    it.copy(
                        initializing = false,
                        isAuthenticated = false,
                        lastError = formatError(e)
                    )
                }
            }
            checkForUpdates()
        }
    }

    // ---- Server Config ----

    suspend fun setServerUrl(rawUrl: String): String = withContext(Dispatchers.IO) {
        val previous = _state.value.serverUrl
        val normalized = client.setServerUrl(rawUrl.trim())
        if (normalized != previous) {
            _state.update { current ->
                current.copy(
                    serverUrl = normalized,
                    isAuthenticated = false,
                    currentUser = null,
                    wsConnected = false,
                    e2eeReady = false,
                    guilds = emptyList(),
                    channelsByGuild = emptyMap(),
                    selectedGuildId = null,
                    dmRooms = emptyList(),
                    activeConversation = null,
                    messages = emptyList(),
                    loadingMessages = false,
                    sendingMessage = false,
                    lastError = null,
                    statusNotice = null
                )
            }
        } else {
            _state.update { it.copy(serverUrl = normalized) }
        }
        normalized
    }

    suspend fun checkServerHealth(rawUrl: String): FfiServerHealth = withContext(Dispatchers.IO) {
        client.checkServerHealth(rawUrl.trim())
    }

    // ---- Auth ----

    suspend fun login(
        email: String,
        password: String,
        code: String? = null,
        twofaChallenge: String? = null
    ): FfiLoginOutcome = withContext(Dispatchers.IO) {
        val outcome = client.login(email.trim(), password, code?.trim(), twofaChallenge)
        if (outcome is FfiLoginOutcome.Authenticated) {
            bootstrapAndConnect()
        }
        outcome
    }

    suspend fun register(
        username: String,
        email: String,
        password: String
    ): FfiRegisterResult = withContext(Dispatchers.IO) {
        val result = client.register(username.trim(), email.trim(), password)
        if (!result.requiresVerification && client.hasSavedSession()) {
            bootstrapAndConnect()
        }
        result
    }

    suspend fun verifyEmail(email: String, code: String): FfiUser = withContext(Dispatchers.IO) {
        val user = client.verifyEmail(email.trim(), code.trim())
        bootstrapAndConnect()
        user
    }

    suspend fun resendVerification(email: String) = withContext(Dispatchers.IO) {
        client.resendVerification(email.trim())
    }

    suspend fun forgotPassword(email: String) = withContext(Dispatchers.IO) {
        client.forgotPassword(email.trim())
    }

    suspend fun verifyResetToken(email: String, code: String) = withContext(Dispatchers.IO) {
        client.verifyResetToken(email.trim(), code.trim())
    }

    suspend fun resetPassword(email: String, code: String, newPassword: String) =
        withContext(Dispatchers.IO) {
            client.resetPassword(email.trim(), code.trim(), newPassword)
        }

    suspend fun logout() = withContext(Dispatchers.IO) {
        try {
            client.disconnectWs()
            client.logout()
        } finally {
            _state.value = ZeroVcState(
                initializing = false,
                serverUrl = _state.value.serverUrl,
                isAuthenticated = false,
                availableUpdate = _state.value.availableUpdate
            )
        }
    }

    // ---- Session & Data ----

    suspend fun bootstrapAndConnect() = withContext(Dispatchers.IO) {
        client.bootstrapSession()
        client.connectWs()
        refreshSnapshot(autoSelectFirst = true)
    }

    fun refreshSnapshot(autoSelectFirst: Boolean = false) {
        scope.launch {
            runCatching {
                val user = client.getCurrentUser()
                val guilds = client.listGuilds()
                val dms = client.listDmChannels()
                val e2ee = client.hasE2eeReady()
                val channelsMap = guilds.associate { g -> g.id to client.listChannels(g.id) }

                _state.update { current ->
                    val nextGuildId = current.selectedGuildId?.takeIf { id -> guilds.any { it.id == id } }
                        ?: if (autoSelectFirst) guilds.firstOrNull()?.id else null

                    val nextActive = current.activeConversation ?: if (autoSelectFirst && nextGuildId != null) {
                        channelsMap[nextGuildId]
                            ?.firstOrNull { it.channelType == "text" }
                            ?.let { ActiveConversation.GuildChannel(nextGuildId, it) }
                            ?: dms.firstOrNull()?.let { ActiveConversation.DirectMessage(it) }
                    } else {
                        null
                    }

                    current.copy(
                        initializing = false,
                        isAuthenticated = user != null || client.hasSavedSession(),
                        currentUser = user,
                        e2eeReady = e2ee,
                        guilds = guilds,
                        channelsByGuild = channelsMap,
                        selectedGuildId = nextGuildId,
                        dmRooms = dms,
                        activeConversation = nextActive
                    )
                }

                val active = _state.value.activeConversation
                if (active != null && _state.value.messages.isEmpty()) {
                    loadMessagesFor(active)
                }
            }.onFailure { e ->
                _state.update { it.copy(initializing = false, lastError = formatError(e)) }
            }
        }
    }

    fun selectGuild(guildId: String) {
        val channels = _state.value.channelsByGuild[guildId].orEmpty()
        val firstText = channels.firstOrNull { it.channelType == "text" }
        _state.update {
            it.copy(
                selectedGuildId = guildId,
                activeConversation = firstText?.let { ch -> ActiveConversation.GuildChannel(guildId, ch) }
                    ?: it.activeConversation
            )
        }
        if (firstText != null) {
            scope.launch { loadMessagesFor(ActiveConversation.GuildChannel(guildId, firstText)) }
        }
    }

    fun openGuildChannel(guildId: String, channel: FfiChannel) {
        val target = ActiveConversation.GuildChannel(guildId, channel)
        _state.update {
            it.copy(
                selectedGuildId = guildId,
                activeConversation = target,
                messages = emptyList(),
                loadingMessages = true
            )
        }
        scope.launch { loadMessagesFor(target) }
    }

    fun openDm(dm: FfiDmRoom) {
        val target = ActiveConversation.DirectMessage(dm)
        _state.update {
            it.copy(
                activeConversation = target,
                messages = emptyList(),
                loadingMessages = true
            )
        }
        scope.launch { loadMessagesFor(target) }
    }

    private suspend fun loadMessagesFor(conversation: ActiveConversation) =
        withContext(Dispatchers.IO) {
            val channelId = when (conversation) {
                is ActiveConversation.GuildChannel -> conversation.channel.id
                is ActiveConversation.DirectMessage -> conversation.dm.id
            }
            _state.update { it.copy(loadingMessages = true) }
            runCatching {
                val list = client.listMessages(channelId, null)
                _state.update { current ->
                    val currentId = when (val active = current.activeConversation) {
                        is ActiveConversation.GuildChannel -> active.channel.id
                        is ActiveConversation.DirectMessage -> active.dm.id
                        null -> null
                    }
                    if (currentId == channelId) {
                        current.copy(messages = list, loadingMessages = false)
                    } else {
                        current.copy(loadingMessages = false)
                    }
                }
            }.onFailure { e ->
                _state.update { it.copy(loadingMessages = false, lastError = formatError(e)) }
            }
        }

    fun refreshActiveMessages() {
        val active = _state.value.activeConversation ?: return
        scope.launch { loadMessagesFor(active) }
    }

    fun sendMessage(content: String) {
        val trimmed = content.trim()
        if (trimmed.isEmpty()) return
        val active = _state.value.activeConversation ?: return

        scope.launch {
            _state.update { it.copy(sendingMessage = true) }
            runCatching {
                val sent = when (active) {
                    is ActiveConversation.GuildChannel ->
                        client.sendMessage(active.channel.id, trimmed, null)
                    is ActiveConversation.DirectMessage ->
                        client.sendDmMessage(active.dm.id, trimmed)
                }
                _state.update { current ->
                    val merged = (current.messages + sent).distinctBy { it.id }
                    current.copy(messages = merged, sendingMessage = false)
                }
            }.onFailure { e ->
                _state.update { it.copy(sendingMessage = false, lastError = formatError(e)) }
            }
        }
    }

    fun joinInvite(code: String) {
        val clean = code.trim()
        if (clean.isEmpty()) return
        scope.launch {
            runCatching {
                val guildId = client.joinInvite(clean)
                refreshSnapshot(autoSelectFirst = false)
                _state.update {
                    it.copy(
                        selectedGuildId = guildId,
                        statusNotice = "Você entrou no servidor pelo convite."
                    )
                }
            }.onFailure { e ->
                _state.update { it.copy(lastError = "Falha ao entrar no convite: ${formatError(e)}") }
            }
        }
    }

    // ---- E2EE ----

    suspend fun restoreRecoveryKey(recoveryKey: String): UInt = withContext(Dispatchers.IO) {
        val restored = client.restoreRecoveryKey(recoveryKey.trim())
        _state.update {
            it.copy(
                e2eeReady = client.hasE2eeReady(),
                statusNotice = "Chaves restauradas: $restored sessão(ões)."
            )
        }
        refreshActiveMessages()
        restored
    }

    // ---- Voice ----

    suspend fun joinVoiceChannel(channelId: String): FfiVoiceConnection =
        withContext(Dispatchers.IO) {
            client.joinVoiceChannel(channelId)
        }

    suspend fun leaveVoiceChannel() = withContext(Dispatchers.IO) {
        client.leaveVoiceChannel()
    }

    fun updateVoiceState(transform: (VoiceUiState) -> VoiceUiState) {
        _state.update { it.copy(voice = transform(it.voice)) }
    }

    // ---- Updates ----

    fun checkForUpdates() {
        scope.launch {
            runCatching {
                client.checkAndroidUpdate(BuildConfig.VERSION_NAME)
            }.onSuccess { info ->
                _state.update { it.copy(availableUpdate = info) }
            }
        }
    }

    fun dismissUpdateBanner() {
        _state.update { it.copy(availableUpdate = null) }
    }

    fun reportError(message: String) {
        _state.update { it.copy(lastError = message) }
    }

    fun clearError() {
        _state.update { it.copy(lastError = null) }
    }

    fun clearNotice() {
        _state.update { it.copy(statusNotice = null) }
    }

    // ---- Eventos vindos do core Rust ----

    private fun handleCoreEvent(event: FfiCoreEvent) {
        when (event.kind) {
            FfiEventKind.GATEWAY_CONNECTED -> {
                _state.update { it.copy(wsConnected = true) }
            }
            FfiEventKind.GATEWAY_DISCONNECTED -> {
                _state.update { it.copy(wsConnected = false) }
            }
            FfiEventKind.HYDRATED,
            FfiEventKind.GUILD_UPDATED,
            FfiEventKind.GUILD_DELETED,
            FfiEventKind.CHANNEL_CREATED,
            FfiEventKind.CHANNEL_UPDATED,
            FfiEventKind.CHANNEL_DELETED,
            FfiEventKind.VOICE_STATE_UPDATED,
            FfiEventKind.USER_UPDATED -> {
                refreshSnapshot(autoSelectFirst = false)
            }
            FfiEventKind.MESSAGE_RECEIVED,
            FfiEventKind.MESSAGE_UPDATED,
            FfiEventKind.MESSAGE_DELETED,
            FfiEventKind.DM_MESSAGE_RECEIVED,
            FfiEventKind.DM_MESSAGE_UPDATED,
            FfiEventKind.DM_MESSAGE_DELETED,
            FfiEventKind.E2EE_TO_DEVICE -> {
                refreshActiveMessages()
                _state.update { it.copy(e2eeReady = client.hasE2eeReady()) }
            }
            FfiEventKind.SESSION_REVOKED -> {
                _state.value = ZeroVcState(
                    initializing = false,
                    serverUrl = _state.value.serverUrl,
                    isAuthenticated = false,
                    lastError = "Sua sessão expirou. Faça login novamente."
                )
            }
            FfiEventKind.ERROR -> {
                _state.update { it.copy(lastError = event.payloadJson) }
            }
            else -> Unit
        }
    }

    companion object {
        @Volatile
        private var INSTANCE: ZeroVcRepository? = null

        fun getInstance(context: Context): ZeroVcRepository {
            return INSTANCE ?: synchronized(this) {
                INSTANCE ?: ZeroVcRepository(context).also { INSTANCE = it }
            }
        }

        fun formatError(err: Throwable): String {
            return when (err) {
                is FfiException.Http -> err.detail
                is FfiException.Storage -> err.detail
                is FfiException.Runtime -> err.detail
                is FfiException.E2ee -> err.detail
                is FfiException.Network -> err.detail
                is FfiException.Callback -> err.detail
                else -> err.message ?: "Erro inesperado."
            }
        }
    }
}
