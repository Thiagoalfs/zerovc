package xyz.safiroko.zerovc.ui.auth

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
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
                modifier = Modifier.padding(24.dp),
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
                    text = when (state.mode) {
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
                    text = when (state.mode) {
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
