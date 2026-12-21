package xyz.safiroko.zerovc.ui.auth

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.zerovc_ffi.FfiLoginOutcome
import xyz.safiroko.zerovc.core.ZeroVcRepository

enum class AuthMode {
    LOGIN,
    TWO_FA,
    REGISTER,
    VERIFY_EMAIL,
    FORGOT_EMAIL,
    FORGOT_CODE,
    FORGOT_NEW_PASSWORD
}

sealed interface ServerHealthUiState {
    data object Idle : ServerHealthUiState
    data object Checking : ServerHealthUiState
    data class Online(val normalizedUrl: String, val version: String?) : ServerHealthUiState
    data class Offline(val error: String) : ServerHealthUiState
}

data class AuthUiState(
    val mode: AuthMode = AuthMode.LOGIN,
    val serverUrl: String = "",
    val serverStatus: ServerHealthUiState = ServerHealthUiState.Idle,
    val serverConfirmed: Boolean = false,
    val username: String = "",
    val email: String = "",
    val password: String = "",
    val newPassword: String = "",
    val code: String = "",
    val twofaChallenge: String? = null,
    val loading: Boolean = false,
    val error: String? = null,
    val info: String? = null
)

class AuthViewModel(private val repository: ZeroVcRepository) : ViewModel() {

    private val _ui = MutableStateFlow(
        AuthUiState(serverUrl = repository.state.value.serverUrl)
    )
    val ui: StateFlow<AuthUiState> = _ui.asStateFlow()

    init {
        viewModelScope.launch {
            repository.state.collect { repoState ->
                if (repoState.serverUrl.isNotBlank()) {
                    _ui.update { current ->
                        if (current.serverUrl.isBlank()) {
                            current.copy(serverUrl = repoState.serverUrl)
                        } else {
                            current
                        }
                    }
                }
            }
        }
    }

    fun setMode(mode: AuthMode) {
        _ui.update { it.copy(mode = mode, error = null, info = null, code = "") }
    }

    fun onServerUrlChange(value: String) = _ui.update {
        it.copy(serverUrl = value, serverStatus = ServerHealthUiState.Idle, error = null)
    }

    fun changeServer() = _ui.update {
        it.copy(
            serverConfirmed = false,
            serverStatus = ServerHealthUiState.Idle,
            mode = AuthMode.LOGIN,
            error = null,
            info = null,
            code = ""
        )
    }

    fun testServerConnection() {
        val rawUrl = _ui.value.serverUrl.trim()
        if (rawUrl.isBlank()) {
            _ui.update {
                it.copy(serverStatus = ServerHealthUiState.Offline("Informe o IP ou URL do servidor."))
            }
            return
        }
        viewModelScope.launch {
            _ui.update { it.copy(serverStatus = ServerHealthUiState.Checking, error = null) }
            runCatching {
                repository.checkServerHealth(rawUrl)
            }.onSuccess { health ->
                _ui.update {
                    it.copy(
                        serverUrl = health.normalizedUrl,
                        serverConfirmed = true,
                        serverStatus = ServerHealthUiState.Online(
                            normalizedUrl = health.normalizedUrl,
                            version = health.version
                        )
                    )
                }
            }.onFailure { e ->
                _ui.update {
                    it.copy(serverStatus = ServerHealthUiState.Offline(ZeroVcRepository.formatError(e)))
                }
            }
        }
    }

    fun onUsernameChange(value: String) = _ui.update { it.copy(username = value, error = null) }
    fun onEmailChange(value: String) = _ui.update { it.copy(email = value, error = null) }
    fun onPasswordChange(value: String) = _ui.update { it.copy(password = value, error = null) }
    fun onNewPasswordChange(value: String) = _ui.update { it.copy(newPassword = value, error = null) }
    fun onCodeChange(value: String) = _ui.update { it.copy(code = value.filter { c -> c.isDigit() || c.isLetter() }.take(8), error = null) }

    fun submitLogin() {
        val s = _ui.value
        if (s.email.isBlank() || s.password.isBlank()) {
            _ui.update { it.copy(error = "Preencha e-mail e senha.") }
            return
        }
        viewModelScope.launch {
            _ui.update { it.copy(loading = true, error = null, info = null) }
            runCatching {
                val normalized = repository.setServerUrl(s.serverUrl)
                _ui.update { it.copy(serverUrl = normalized) }
                repository.login(s.email, s.password)
            }.onSuccess { outcome ->
                when (outcome) {
                    is FfiLoginOutcome.Authenticated -> {
                        _ui.update { it.copy(loading = false) }
                    }
                    is FfiLoginOutcome.Requires2fa -> {
                        _ui.update {
                            it.copy(
                                loading = false,
                                mode = AuthMode.TWO_FA,
                                twofaChallenge = outcome.twofaChallenge,
                                code = "",
                                info = "Digite o código de 6 dígitos do seu app autenticador."
                            )
                        }
                    }
                    is FfiLoginOutcome.RequiresEmailVerification -> {
                        _ui.update {
                            it.copy(
                                loading = false,
                                mode = AuthMode.VERIFY_EMAIL,
                                email = outcome.email,
                                code = "",
                                info = outcome.message.ifBlank { "Verifique seu e-mail para continuar." }
                            )
                        }
                    }
                }
            }.onFailure { e ->
                _ui.update { it.copy(loading = false, error = ZeroVcRepository.formatError(e)) }
            }
        }
    }

    fun submitTwoFactor() {
        val s = _ui.value
        val code = s.code.trim()
        if (code.length < 6) {
            _ui.update { it.copy(error = "Digite o código de 6 dígitos.") }
            return
        }
        viewModelScope.launch {
            _ui.update { it.copy(loading = true, error = null, info = null) }
            runCatching {
                repository.login(s.email, s.password, code = code, twofaChallenge = s.twofaChallenge)
            }.onSuccess { outcome ->
                when (outcome) {
                    is FfiLoginOutcome.Authenticated -> _ui.update { it.copy(loading = false) }
                    is FfiLoginOutcome.Requires2fa -> _ui.update {
                        it.copy(
                            loading = false,
                            twofaChallenge = outcome.twofaChallenge,
                            error = "Código 2FA inválido."
                        )
                    }
                    is FfiLoginOutcome.RequiresEmailVerification -> _ui.update {
                        it.copy(
                            loading = false,
                            mode = AuthMode.VERIFY_EMAIL,
                            email = outcome.email,
                            info = outcome.message
                        )
                    }
                }
            }.onFailure { e ->
                _ui.update { it.copy(loading = false, error = ZeroVcRepository.formatError(e)) }
            }
        }
    }

    fun submitRegister() {
        val s = _ui.value
        if (s.username.isBlank() || s.email.isBlank() || s.password.length < 6) {
            _ui.update { it.copy(error = "Preencha usuário, e-mail e uma senha com ao menos 6 caracteres.") }
            return
        }
        viewModelScope.launch {
            _ui.update { it.copy(loading = true, error = null, info = null) }
            runCatching {
                val normalized = repository.setServerUrl(s.serverUrl)
                _ui.update { it.copy(serverUrl = normalized) }
                repository.register(s.username, s.email, s.password)
            }.onSuccess { res ->
                if (res.requiresVerification) {
                    _ui.update {
                        it.copy(
                            loading = false,
                            mode = AuthMode.VERIFY_EMAIL,
                            email = res.email ?: s.email,
                            code = "",
                            info = "Enviamos um código de verificação para seu e-mail."
                        )
                    }
                } else {
                    _ui.update { it.copy(loading = false) }
                }
            }.onFailure { e ->
                _ui.update { it.copy(loading = false, error = ZeroVcRepository.formatError(e)) }
            }
        }
    }

    fun submitVerifyEmail() {
        val s = _ui.value
        if (s.code.isBlank()) {
            _ui.update { it.copy(error = "Informe o código recebido por e-mail.") }
            return
        }
        viewModelScope.launch {
            _ui.update { it.copy(loading = true, error = null, info = null) }
            runCatching {
                repository.verifyEmail(s.email, s.code)
            }.onSuccess {
                _ui.update { it.copy(loading = false) }
            }.onFailure { e ->
                _ui.update { it.copy(loading = false, error = ZeroVcRepository.formatError(e)) }
            }
        }
    }

    fun resendVerification() {
        val email = _ui.value.email
        if (email.isBlank()) return
        viewModelScope.launch {
            _ui.update { it.copy(loading = true, error = null, info = null) }
            runCatching {
                repository.resendVerification(email)
            }.onSuccess {
                _ui.update { it.copy(loading = false, info = "Novo código enviado para $email.") }
            }.onFailure { e ->
                _ui.update { it.copy(loading = false, error = ZeroVcRepository.formatError(e)) }
            }
        }
    }

    fun submitForgotEmail() {
        val email = _ui.value.email.trim()
        if (email.isBlank()) {
            _ui.update { it.copy(error = "Informe seu e-mail.") }
            return
        }
        viewModelScope.launch {
            _ui.update { it.copy(loading = true, error = null, info = null) }
            runCatching {
                val normalized = repository.setServerUrl(_ui.value.serverUrl)
                _ui.update { it.copy(serverUrl = normalized) }
                repository.forgotPassword(email)
            }.onSuccess {
                _ui.update {
                    it.copy(
                        loading = false,
                        mode = AuthMode.FORGOT_CODE,
                        code = "",
                        info = "Se o e-mail existir, enviamos um código de recuperação."
                    )
                }
            }.onFailure { e ->
                _ui.update { it.copy(loading = false, error = ZeroVcRepository.formatError(e)) }
            }
        }
    }

    fun submitForgotCode() {
        val s = _ui.value
        if (s.code.isBlank()) {
            _ui.update { it.copy(error = "Informe o código recebido.") }
            return
        }
        viewModelScope.launch {
            _ui.update { it.copy(loading = true, error = null, info = null) }
            runCatching {
                repository.verifyResetToken(s.email, s.code)
            }.onSuccess {
                _ui.update {
                    it.copy(
                        loading = false,
                        mode = AuthMode.FORGOT_NEW_PASSWORD,
                        newPassword = "",
                        info = "Código confirmado! Defina sua nova senha."
                    )
                }
            }.onFailure { e ->
                _ui.update { it.copy(loading = false, error = ZeroVcRepository.formatError(e)) }
            }
        }
    }

    fun submitResetPassword() {
        val s = _ui.value
        if (s.newPassword.length < 6) {
            _ui.update { it.copy(error = "A nova senha deve ter ao menos 6 caracteres.") }
            return
        }
        viewModelScope.launch {
            _ui.update { it.copy(loading = true, error = null, info = null) }
            runCatching {
                repository.resetPassword(s.email, s.code, s.newPassword)
            }.onSuccess {
                _ui.update {
                    it.copy(
                        loading = false,
                        mode = AuthMode.LOGIN,
                        password = "",
                        newPassword = "",
                        code = "",
                        info = "Senha redefinida com sucesso! Faça login."
                    )
                }
            }.onFailure { e ->
                _ui.update { it.copy(loading = false, error = ZeroVcRepository.formatError(e)) }
            }
        }
    }

    class Factory(private val repository: ZeroVcRepository) : ViewModelProvider.Factory {
        @Suppress("UNCHECKED_CAST")
        override fun <T : ViewModel> create(modelClass: Class<T>): T {
            return AuthViewModel(repository) as T
        }
    }
}
