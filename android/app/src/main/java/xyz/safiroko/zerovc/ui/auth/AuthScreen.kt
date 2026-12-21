package xyz.safiroko.zerovc.ui.auth

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import xyz.safiroko.zerovc.ui.theme.ZeroVcColors

@Composable
fun AuthScreen(viewModel: AuthViewModel) {
    val state by viewModel.ui.collectAsStateWithLifecycle()
    var passwordVisible by remember { mutableStateOf(false) }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(ZeroVcColors.Background)
            .imePadding()
            .padding(20.dp),
        contentAlignment = Alignment.Center
    ) {
        Card(
            modifier = Modifier
                .widthIn(max = 420.dp)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState()),
            shape = RoundedCornerShape(20.dp),
            colors = CardDefaults.cardColors(containerColor = ZeroVcColors.Surface)
        ) {
            Column(
                modifier = Modifier
                    .padding(24.dp)
                    .animateContentSize(),
                verticalArrangement = Arrangement.spacedBy(14.dp),
                horizontalAlignment = Alignment.CenterHorizontally
            ) {
                Box(
                    modifier = Modifier
                        .size(56.dp)
                        .background(ZeroVcColors.Primary.copy(alpha = 0.16f), RoundedCornerShape(16.dp)),
                    contentAlignment = Alignment.Center
                ) {
                    Icon(
                        imageVector = Icons.Default.Lock,
                        contentDescription = null,
                        tint = ZeroVcColors.Primary,
                        modifier = Modifier.size(28.dp)
                    )
                }

                Text(
                    text = if (!state.serverConfirmed) {
                        "Conectar a um servidor"
                    } else when (state.mode) {
                        AuthMode.LOGIN -> "Entrar no ZeroVC"
                        AuthMode.TWO_FA -> "Verificação em 2 etapas"
                        AuthMode.REGISTER -> "Criar conta"
                        AuthMode.VERIFY_EMAIL -> "Confirmar e-mail"
                        AuthMode.FORGOT_EMAIL -> "Recuperar senha"
                        AuthMode.FORGOT_CODE -> "Código de recuperação"
                        AuthMode.FORGOT_NEW_PASSWORD -> "Nova senha"
                    },
                    style = MaterialTheme.typography.headlineSmall.copy(
                        fontWeight = FontWeight.Bold,
                        color = ZeroVcColors.TextPrimary
                    ),
                    textAlign = TextAlign.Center
                )

                Text(
                    text = if (!state.serverConfirmed) {
                        "Informe o IP ou URL do servidor ZeroVC"
                    } else when (state.mode) {
                        AuthMode.LOGIN -> "Chat e voz criptografados ponta a ponta"
                        AuthMode.TWO_FA -> "Digite o código de 6 dígitos do seu autenticador"
                        AuthMode.REGISTER -> "Crie sua conta nativa sem sair do app"
                        AuthMode.VERIFY_EMAIL -> "Insira o código enviado para ${state.email}"
                        AuthMode.FORGOT_EMAIL -> "Informe o e-mail da sua conta"
                        AuthMode.FORGOT_CODE -> "Enviamos um código para ${state.email}"
                        AuthMode.FORGOT_NEW_PASSWORD -> "Escolha uma senha forte para sua conta"
                    },
                    style = MaterialTheme.typography.bodyMedium.copy(color = ZeroVcColors.TextSecondary),
                    textAlign = TextAlign.Center
                )

                if (!state.serverConfirmed) {
                    val offlineErr = (state.serverStatus as? ServerHealthUiState.Offline)?.error
                    if (offlineErr != null) {
                        StatusBanner(text = offlineErr, color = ZeroVcColors.Danger)
                    }
                    AuthTextField(
                        value = state.serverUrl,
                        onValueChange = viewModel::onServerUrlChange,
                        label = "Servidor (IP ou URL)",
                        keyboardType = KeyboardType.Uri
                    )
                    if (isInsecurePublicHttpUrl(state.serverUrl)) {
                        StatusBanner(
                            text = INSECURE_HTTP_WARNING,
                            color = ZeroVcColors.Warning
                        )
                    }
                    PrimaryAuthButton(
                        text = "Conectar",
                        loading = state.serverStatus is ServerHealthUiState.Checking,
                        onClick = viewModel::testServerConnection
                    )
                }

                AnimatedVisibility(
                    visible = state.serverConfirmed,
                    enter = expandVertically() + fadeIn(),
                    exit = shrinkVertically() + fadeOut()
                ) {
                    Column(
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                        horizontalAlignment = Alignment.CenterHorizontally
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(ZeroVcColors.Background, RoundedCornerShape(10.dp))
                                .padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            Row(
                                modifier = Modifier.weight(1f),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                Box(
                                    modifier = Modifier
                                        .size(8.dp)
                                        .clip(CircleShape)
                                        .background(ZeroVcColors.Success)
                                )
                                Text(
                                    text = state.serverUrl,
                                    color = ZeroVcColors.TextSecondary,
                                    fontSize = 12.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                            TextButton(
                                onClick = viewModel::changeServer,
                                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 0.dp)
                            ) {
                                Text("Trocar", color = ZeroVcColors.Primary, fontSize = 12.sp)
                            }
                        }

                        if (isInsecurePublicHttpUrl(state.serverUrl)) {
                            StatusBanner(
                                text = INSECURE_HTTP_WARNING,
                                color = ZeroVcColors.Warning
                            )
                        }
                        if (state.error != null) {
                            StatusBanner(text = state.error!!, color = ZeroVcColors.Danger)
                        }
                        if (state.info != null) {
                            StatusBanner(text = state.info!!, color = ZeroVcColors.Success)
                        }

                        when (state.mode) {
                    AuthMode.LOGIN -> {
                        AuthTextField(
                            value = state.email,
                            onValueChange = viewModel::onEmailChange,
                            label = "E-mail",
                            keyboardType = KeyboardType.Email
                        )
                        PasswordTextField(
                            value = state.password,
                            onValueChange = viewModel::onPasswordChange,
                            label = "Senha",
                            visible = passwordVisible,
                            onToggleVisible = { passwordVisible = !passwordVisible }
                        )
                        PrimaryAuthButton(
                            text = "Entrar",
                            loading = state.loading,
                            onClick = viewModel::submitLogin
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            TextButton(onClick = { viewModel.setMode(AuthMode.FORGOT_EMAIL) }) {
                                Text("Esqueci a senha", color = ZeroVcColors.TextSecondary, fontSize = 13.sp)
                            }
                            TextButton(onClick = { viewModel.setMode(AuthMode.REGISTER) }) {
                                Text("Criar conta", color = ZeroVcColors.Primary, fontSize = 13.sp)
                            }
                        }
                    }

                    AuthMode.TWO_FA -> {
                        AuthTextField(
                            value = state.code,
                            onValueChange = viewModel::onCodeChange,
                            label = "Código TOTP (6 dígitos)",
                            keyboardType = KeyboardType.NumberPassword
                        )
                        PrimaryAuthButton(
                            text = "Confirmar código",
                            loading = state.loading,
                            onClick = viewModel::submitTwoFactor
                        )
                        TextButton(onClick = { viewModel.setMode(AuthMode.LOGIN) }) {
                            Text("Voltar para login", color = ZeroVcColors.TextSecondary)
                        }
                    }

                    AuthMode.REGISTER -> {
                        AuthTextField(
                            value = state.username,
                            onValueChange = viewModel::onUsernameChange,
                            label = "Nome de usuário",
                            keyboardType = KeyboardType.Text
                        )
                        AuthTextField(
                            value = state.email,
                            onValueChange = viewModel::onEmailChange,
                            label = "E-mail",
                            keyboardType = KeyboardType.Email
                        )
                        PasswordTextField(
                            value = state.password,
                            onValueChange = viewModel::onPasswordChange,
                            label = "Senha",
                            visible = passwordVisible,
                            onToggleVisible = { passwordVisible = !passwordVisible }
                        )
                        PrimaryAuthButton(
                            text = "Cadastrar",
                            loading = state.loading,
                            onClick = viewModel::submitRegister
                        )
                        TextButton(onClick = { viewModel.setMode(AuthMode.LOGIN) }) {
                            Text("Já tenho conta", color = ZeroVcColors.TextSecondary)
                        }
                    }

                    AuthMode.VERIFY_EMAIL -> {
                        AuthTextField(
                            value = state.code,
                            onValueChange = viewModel::onCodeChange,
                            label = "Código de verificação",
                            keyboardType = KeyboardType.Number
                        )
                        PrimaryAuthButton(
                            text = "Verificar e-mail",
                            loading = state.loading,
                            onClick = viewModel::submitVerifyEmail
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            TextButton(onClick = viewModel::resendVerification, enabled = !state.loading) {
                                Text("Reenviar código", color = ZeroVcColors.Primary, fontSize = 13.sp)
                            }
                            TextButton(onClick = { viewModel.setMode(AuthMode.LOGIN) }) {
                                Text("Voltar", color = ZeroVcColors.TextSecondary, fontSize = 13.sp)
                            }
                        }
                    }

                    AuthMode.FORGOT_EMAIL -> {
                        AuthTextField(
                            value = state.email,
                            onValueChange = viewModel::onEmailChange,
                            label = "E-mail",
                            keyboardType = KeyboardType.Email
                        )
                        PrimaryAuthButton(
                            text = "Enviar código",
                            loading = state.loading,
                            onClick = viewModel::submitForgotEmail
                        )
                        TextButton(onClick = { viewModel.setMode(AuthMode.LOGIN) }) {
                            Text("Voltar para login", color = ZeroVcColors.TextSecondary)
                        }
                    }

                    AuthMode.FORGOT_CODE -> {
                        AuthTextField(
                            value = state.code,
                            onValueChange = viewModel::onCodeChange,
                            label = "Código recebido",
                            keyboardType = KeyboardType.Number
                        )
                        PrimaryAuthButton(
                            text = "Validar código",
                            loading = state.loading,
                            onClick = viewModel::submitForgotCode
                        )
                        TextButton(onClick = { viewModel.setMode(AuthMode.FORGOT_EMAIL) }) {
                            Text("Alterar e-mail", color = ZeroVcColors.TextSecondary)
                        }
                    }

                    AuthMode.FORGOT_NEW_PASSWORD -> {
                        PasswordTextField(
                            value = state.newPassword,
                            onValueChange = viewModel::onNewPasswordChange,
                            label = "Nova senha",
                            visible = passwordVisible,
                            onToggleVisible = { passwordVisible = !passwordVisible }
                        )
                        PrimaryAuthButton(
                            text = "Redefinir senha",
                            loading = state.loading,
                            onClick = viewModel::submitResetPassword
                        )
                        Spacer(modifier = Modifier.height(2.dp))
                    }
                }
                    }
                }
            }
        }
    }
}

@Composable
private fun ServerUrlSection(
    serverUrl: String,
    status: ServerHealthUiState,
    enabled: Boolean,
    onServerUrlChange: (String) -> Unit,
    onTestClick: () -> Unit
) {
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            OutlinedTextField(
                value = serverUrl,
                onValueChange = onServerUrlChange,
                enabled = enabled,
                label = { Text("Servidor (IP ou URL)") },
                placeholder = {
                    Text(
                        text = "26.x.x.x:8080 ou https://...",
                        color = ZeroVcColors.TextMuted,
                        fontSize = 13.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                shape = RoundedCornerShape(12.dp),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = ZeroVcColors.Primary,
                    unfocusedBorderColor = ZeroVcColors.Border,
                    focusedTextColor = ZeroVcColors.TextPrimary,
                    unfocusedTextColor = ZeroVcColors.TextPrimary,
                    focusedContainerColor = ZeroVcColors.Background,
                    unfocusedContainerColor = ZeroVcColors.Background,
                    focusedLabelColor = ZeroVcColors.Primary,
                    unfocusedLabelColor = ZeroVcColors.TextMuted
                ),
                modifier = Modifier.weight(1f)
            )
            OutlinedButton(
                onClick = onTestClick,
                enabled = enabled && status !is ServerHealthUiState.Checking,
                shape = RoundedCornerShape(12.dp),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 0.dp),
                modifier = Modifier
                    .height(52.dp)
                    .padding(top = 6.dp)
            ) {
                if (status is ServerHealthUiState.Checking) {
                    CircularProgressIndicator(
                        color = ZeroVcColors.Primary,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(16.dp)
                    )
                } else {
                    Text(
                        text = "Testar",
                        color = ZeroVcColors.TextPrimary,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
        }

        when (status) {
            is ServerHealthUiState.Online -> {
                val suffix = buildString {
                    if (!status.version.isNullOrBlank()) {
                        append("v${status.version}")
                    } else {
                        append(status.normalizedUrl)
                    }
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.padding(horizontal = 4.dp)
                ) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(ZeroVcColors.Success)
                    )
                    Text(
                        text = "Online · $suffix",
                        color = ZeroVcColors.Success,
                        fontSize = 12.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
            is ServerHealthUiState.Offline -> {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.padding(horizontal = 4.dp)
                ) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(ZeroVcColors.Danger)
                    )
                    Text(
                        text = status.error,
                        color = ZeroVcColors.Danger,
                        fontSize = 12.sp,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
            ServerHealthUiState.Checking -> {
                Text(
                    text = "Testando conexão com o servidor...",
                    color = ZeroVcColors.TextMuted,
                    fontSize = 12.sp,
                    modifier = Modifier.padding(horizontal = 4.dp)
                )
            }
            ServerHealthUiState.Idle -> Unit
        }
    }
}

@Composable
private fun AuthTextField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    keyboardType: KeyboardType
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(label) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = keyboardType),
        shape = RoundedCornerShape(12.dp),
        colors = OutlinedTextFieldDefaults.colors(
            focusedBorderColor = ZeroVcColors.Primary,
            unfocusedBorderColor = ZeroVcColors.Border,
            focusedTextColor = ZeroVcColors.TextPrimary,
            unfocusedTextColor = ZeroVcColors.TextPrimary,
            focusedContainerColor = ZeroVcColors.Background,
            unfocusedContainerColor = ZeroVcColors.Background,
            focusedLabelColor = ZeroVcColors.Primary,
            unfocusedLabelColor = ZeroVcColors.TextMuted
        ),
        modifier = Modifier.fillMaxWidth()
    )
}

@Composable
private fun PasswordTextField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    visible: Boolean,
    onToggleVisible: () -> Unit
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(label) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
        visualTransformation = if (visible) VisualTransformation.None else PasswordVisualTransformation(),
        trailingIcon = {
            IconButton(onClick = onToggleVisible) {
                Icon(
                    imageVector = if (visible) Icons.Default.VisibilityOff else Icons.Default.Visibility,
                    contentDescription = if (visible) "Ocultar senha" else "Mostrar senha",
                    tint = ZeroVcColors.TextSecondary
                )
            }
        },
        shape = RoundedCornerShape(12.dp),
        colors = OutlinedTextFieldDefaults.colors(
            focusedBorderColor = ZeroVcColors.Primary,
            unfocusedBorderColor = ZeroVcColors.Border,
            focusedTextColor = ZeroVcColors.TextPrimary,
            unfocusedTextColor = ZeroVcColors.TextPrimary,
            focusedContainerColor = ZeroVcColors.Background,
            unfocusedContainerColor = ZeroVcColors.Background,
            focusedLabelColor = ZeroVcColors.Primary,
            unfocusedLabelColor = ZeroVcColors.TextMuted
        ),
        modifier = Modifier.fillMaxWidth()
    )
}

@Composable
private fun PrimaryAuthButton(
    text: String,
    loading: Boolean,
    onClick: () -> Unit
) {
    Button(
        onClick = onClick,
        enabled = !loading,
        shape = RoundedCornerShape(12.dp),
        colors = ButtonDefaults.buttonColors(
            containerColor = ZeroVcColors.Primary,
            contentColor = Color.White
        ),
        modifier = Modifier
            .fillMaxWidth()
            .height(50.dp)
    ) {
        if (loading) {
            CircularProgressIndicator(
                color = Color.White,
                strokeWidth = 2.dp,
                modifier = Modifier.size(20.dp)
            )
        } else {
            Text(text = text, fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
        }
    }
}

@Composable
private fun StatusBanner(text: String, color: Color) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .background(color.copy(alpha = 0.14f), RoundedCornerShape(10.dp))
            .padding(horizontal = 12.dp, vertical = 10.dp)
    ) {
        Text(text = text, color = color, fontSize = 13.sp)
    }
}

private const val INSECURE_HTTP_WARNING =
    "Atenção: HTTP sem criptografia em endereço público expõe sua senha e sessão. Prefira HTTPS ou VPN (Radmin/Tailscale)."

private fun isInsecurePublicHttpUrl(rawUrl: String): Boolean {
    val trimmed = rawUrl.trim()
    if (!trimmed.startsWith("http://", ignoreCase = true)) return false

    val host = trimmed
        .substringAfter("://")
        .substringBefore('/')
        .substringBefore('?')
        .substringBefore('#')
        .substringAfterLast('@')
        .let { authority ->
            if (authority.startsWith('[')) {
                authority.substringAfter('[').substringBefore(']')
            } else {
                authority.substringBefore(':')
            }
        }
        .lowercase()
        .trimEnd('.')

    if (host.isEmpty()) return false
    if (host == "localhost" || host.endsWith(".localhost") || host == "::1") return false

    val octets = host.split('.')
    if (octets.size == 4) {
        val parsed = octets.mapNotNull { it.toIntOrNull()?.takeIf { n -> n in 0..255 } }
        if (parsed.size == 4) {
            val a = parsed[0]
            val b = parsed[1]
            return when {
                a == 127 -> false // Loopback
                a == 10 -> false // RFC 1918
                a == 192 && b == 168 -> false // RFC 1918
                a == 172 && b in 16..31 -> false // RFC 1918
                a == 26 -> false // Radmin VPN
                a == 100 && b in 64..127 -> false // Tailscale / CGNAT (RFC 6598)
                else -> true
            }
        }
    }

    return true
}
