package xyz.safiroko.zerovc.ui.main

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ExitToApp
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.CallEnd
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.MicOff
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.SystemUpdate
import androidx.compose.material.icons.filled.Tag
import androidx.compose.material.icons.filled.VolumeUp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import coil.compose.AsyncImage
import kotlinx.coroutines.launch
import uniffi.zerovc_ffi.FfiChannel
import uniffi.zerovc_ffi.FfiDmRoom
import uniffi.zerovc_ffi.FfiGuild
import uniffi.zerovc_ffi.FfiMessage
import uniffi.zerovc_ffi.FfiUpdateInfo
import xyz.safiroko.zerovc.core.ActiveConversation
import xyz.safiroko.zerovc.core.VoiceUiState
import xyz.safiroko.zerovc.ui.theme.ZeroVcColors

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MainScreen(
    viewModel: MainViewModel,
    onRequestMicPermission: (FfiChannel) -> Unit
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val composerText by viewModel.composerText.collectAsStateWithLifecycle()
    val recovery by viewModel.recoveryDialog.collectAsStateWithLifecycle()
    val drawerState = rememberDrawerState(initialValue = DrawerValue.Closed)
    val scope = rememberCoroutineScope()
    val context = LocalContext.current

    val activeTitle = when (val active = state.activeConversation) {
        is ActiveConversation.GuildChannel -> "# ${active.channel.name}"
        is ActiveConversation.DirectMessage -> active.dm.recipient.displayName ?: active.dm.recipient.username
        null -> "ZeroVC"
    }

    val activeIsE2ee = when (val active = state.activeConversation) {
        is ActiveConversation.GuildChannel -> active.channel.e2eeEnabled
        is ActiveConversation.DirectMessage -> active.dm.e2eeEnabled
        null -> false
    }

    ModalNavigationDrawer(
        drawerState = drawerState,
        drawerContent = {
            ModalDrawerSheet(
                drawerContainerColor = ZeroVcColors.Background,
                drawerContentColor = ZeroVcColors.TextPrimary,
                modifier = Modifier.width(320.dp)
            ) {
                Row(modifier = Modifier.fillMaxSize()) {
                    // Rail de Servidores
                    GuildRail(
                        guilds = state.guilds,
                        selectedGuildId = state.selectedGuildId,
                        onSelectGuild = { guildId -> viewModel.selectGuild(guildId) },
                        onOpenRecovery = { viewModel.openRecoveryDialog() },
                        onLogout = { viewModel.logout() }
                    )

                    // Lista de canais e DMs
                    ChannelSidebar(
                        selectedGuild = state.guilds.firstOrNull { it.id == state.selectedGuildId },
                        channels = state.channelsByGuild[state.selectedGuildId].orEmpty(),
                        dmRooms = state.dmRooms,
                        activeConversation = state.activeConversation,
                        username = state.currentUser?.displayName ?: state.currentUser?.username ?: "Usuário",
                        serverUrl = state.serverUrl,
                        wsConnected = state.wsConnected,
                        onSelectChannel = { guildId, ch ->
                            viewModel.openChannel(guildId, ch)
                            scope.launch { drawerState.close() }
                        },
                        onJoinVoice = { ch ->
                            onRequestMicPermission(ch)
                            scope.launch { drawerState.close() }
                        },
                        onSelectDm = { dm ->
                            viewModel.openDm(dm)
                            scope.launch { drawerState.close() }
                        },
                        modifier = Modifier.weight(1f)
                    )
                }
            }
        }
    ) {
        Scaffold(
            containerColor = ZeroVcColors.Background,
            topBar = {
                TopAppBar(
                    colors = TopAppBarDefaults.topAppBarColors(
                        containerColor = ZeroVcColors.Surface,
                        titleContentColor = ZeroVcColors.TextPrimary
                    ),
                    navigationIcon = {
                        IconButton(onClick = { scope.launch { drawerState.open() } }) {
                            Icon(
                                imageVector = Icons.Default.Menu,
                                contentDescription = "Abrir canais",
                                tint = ZeroVcColors.TextPrimary
                            )
                        }
                    },
                    title = {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            Text(
                                text = activeTitle,
                                fontWeight = FontWeight.SemiBold,
                                fontSize = 16.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                            if (activeIsE2ee) {
                                Icon(
                                    imageVector = Icons.Default.Lock,
                                    contentDescription = "Criptografia E2EE ativa",
                                    tint = ZeroVcColors.Success,
                                    modifier = Modifier.size(16.dp)
                                )
                            }
                        }
                    },
                    actions = {
                        IconButton(onClick = { viewModel.openRecoveryDialog() }) {
                            Icon(
                                imageVector = Icons.Default.Key,
                                contentDescription = "Restaurar chave de recuperação",
                                tint = if (state.e2eeReady) ZeroVcColors.Success else ZeroVcColors.Warning
                            )
                        }
                    }
                )
            }
        ) { innerPadding ->
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding)
                    .imePadding()
            ) {
                state.availableUpdate?.let { update ->
                    UpdateBanner(
                        update = update,
                        onOpen = {
                            runCatching {
                                context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(update.url)))
                            }
                        },
                        onDismiss = viewModel::dismissUpdateBanner
                    )
                }

                state.lastError?.let { err ->
                    InlineAlertBanner(
                        text = err,
                        color = ZeroVcColors.Danger,
                        onDismiss = viewModel::clearError
                    )
                }

                state.statusNotice?.let { notice ->
                    InlineAlertBanner(
                        text = notice,
                        color = ZeroVcColors.Success,
                        onDismiss = viewModel::clearNotice
                    )
                }

                if (state.voice.connected || state.voice.connecting) {
                    ActiveVoiceBar(
                        voice = state.voice,
                        onToggleMute = viewModel::toggleMute,
                        onLeave = viewModel::leaveVoice
                    )
                }

                // Lista de mensagens
                MessageList(
                    messages = state.messages,
                    loading = state.loadingMessages,
                    modifier = Modifier.weight(1f)
                )

                // Campo de envio
                if (state.activeConversation != null) {
                    MessageComposer(
                        text = composerText,
                        sending = state.sendingMessage,
                        isE2ee = activeIsE2ee,
                        onTextChange = viewModel::onComposerChange,
                        onSend = viewModel::sendMessage
                    )
                }
            }
        }
    }

    if (recovery.open) {
        RecoveryKeyDialog(
            state = recovery,
            onKeyChange = viewModel::onRecoveryKeyChange,
            onDismiss = viewModel::closeRecoveryDialog,
            onSubmit = viewModel::submitRecoveryKey
        )
    }
}

@Composable
private fun GuildRail(
    guilds: List<FfiGuild>,
    selectedGuildId: String?,
    onSelectGuild: (String) -> Unit,
    onOpenRecovery: () -> Unit,
    onLogout: () -> Unit
) {
    Column(
        modifier = Modifier
            .width(68.dp)
            .fillMaxHeight()
            .background(Color(0xFF080A0E))
            .padding(vertical = 12.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        guilds.forEach { guild ->
            val selected = guild.id == selectedGuildId
            Box(
                modifier = Modifier
                    .size(46.dp)
                    .clip(RoundedCornerShape(if (selected) 14.dp else 23.dp))
                    .background(if (selected) ZeroVcColors.Primary else ZeroVcColors.SurfaceElevated)
                    .clickable { onSelectGuild(guild.id) },
                contentAlignment = Alignment.Center
            ) {
                if (!guild.iconUrl.isNullOrBlank()) {
                    AsyncImage(
                        model = guild.iconUrl,
                        contentDescription = guild.name,
                        modifier = Modifier.fillMaxSize()
                    )
                } else {
                    Text(
                        text = guild.name.take(2).uppercase(),
                        color = Color.White,
                        fontWeight = FontWeight.Bold,
                        fontSize = 14.sp
                    )
                }
            }
        }

        Spacer(modifier = Modifier.weight(1f))

        IconButton(onClick = onOpenRecovery) {
            Icon(
                imageVector = Icons.Default.Key,
                contentDescription = "Chave de recuperação",
                tint = ZeroVcColors.TextSecondary
            )
        }
        IconButton(onClick = onLogout) {
            Icon(
                imageVector = Icons.AutoMirrored.Filled.ExitToApp,
                contentDescription = "Sair",
                tint = ZeroVcColors.Danger
            )
        }
    }
}

@Composable
private fun ChannelSidebar(
    selectedGuild: FfiGuild?,
    channels: List<FfiChannel>,
    dmRooms: List<FfiDmRoom>,
    activeConversation: ActiveConversation?,
    username: String,
    serverUrl: String,
    wsConnected: Boolean,
    onSelectChannel: (String, FfiChannel) -> Unit,
    onJoinVoice: (FfiChannel) -> Unit,
    onSelectDm: (FfiDmRoom) -> Unit,
    modifier: Modifier = Modifier
) {
    Column(
        modifier = modifier
            .fillMaxHeight()
            .background(ZeroVcColors.Surface)
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 14.dp)) {
            Text(
                text = selectedGuild?.name ?: "Mensagens Diretas",
                color = ZeroVcColors.TextPrimary,
                fontWeight = FontWeight.Bold,
                fontSize = 15.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Spacer(modifier = Modifier.height(2.dp))
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .clip(CircleShape)
                        .background(if (wsConnected) ZeroVcColors.Success else ZeroVcColors.Warning)
                )
                Text(
                    text = if (wsConnected) "$username • online" else "$username • conectando",
                    color = ZeroVcColors.TextMuted,
                    fontSize = 11.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
            if (serverUrl.isNotBlank()) {
                Spacer(modifier = Modifier.height(2.dp))
                Text(
                    text = serverUrl,
                    color = ZeroVcColors.TextMuted.copy(alpha = 0.8f),
                    fontSize = 10.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }

        HorizontalDivider(color = ZeroVcColors.Border)

        LazyColumn(
            modifier = Modifier.weight(1f),
            contentPadding = PaddingValues(vertical = 8.dp)
        ) {
            val textChannels = channels.filter { it.channelType == "text" }
            val voiceChannels = channels.filter { it.channelType == "voice" }

            if (selectedGuild != null && textChannels.isNotEmpty()) {
                item {
                    SectionLabel("CANAIS DE TEXTO")
                }
                items(textChannels, key = { it.id }) { ch ->
                    val active = activeConversation is ActiveConversation.GuildChannel &&
                        activeConversation.channel.id == ch.id
                    SidebarRow(
                        label = ch.name,
                        selected = active,
                        e2ee = ch.e2eeEnabled,
                        icon = {
                            Icon(
                                imageVector = Icons.Default.Tag,
                                contentDescription = null,
                                tint = if (active) Color.White else ZeroVcColors.TextMuted,
                                modifier = Modifier.size(18.dp)
                            )
                        },
                        onClick = { onSelectChannel(selectedGuild.id, ch) }
                    )
                }
            }

            if (selectedGuild != null && voiceChannels.isNotEmpty()) {
                item {
                    Spacer(modifier = Modifier.height(10.dp))
                    SectionLabel("CANAIS DE VOZ")
                }
                items(voiceChannels, key = { it.id }) { ch ->
                    SidebarRow(
                        label = ch.name,
                        selected = false,
                        e2ee = ch.e2eeEnabled,
                        badge = if (ch.voiceUserCount > 0u) ch.voiceUserCount.toString() else null,
                        icon = {
                            Icon(
                                imageVector = Icons.Default.VolumeUp,
                                contentDescription = null,
                                tint = ZeroVcColors.TextMuted,
                                modifier = Modifier.size(18.dp)
                            )
                        },
                        onClick = { onJoinVoice(ch) }
                    )
                }
            }

            if (dmRooms.isNotEmpty()) {
                item {
                    Spacer(modifier = Modifier.height(10.dp))
                    SectionLabel("MENSAGENS DIRETAS")
                }
                items(dmRooms, key = { it.id }) { dm ->
                    val active = activeConversation is ActiveConversation.DirectMessage &&
                        activeConversation.dm.id == dm.id
                    SidebarRow(
                        label = dm.recipient.displayName ?: dm.recipient.username,
                        selected = active,
                        e2ee = dm.e2eeEnabled,
                        icon = {
                            Icon(
                                imageVector = Icons.Default.Person,
                                contentDescription = null,
                                tint = if (active) Color.White else ZeroVcColors.TextMuted,
                                modifier = Modifier.size(18.dp)
                            )
                        },
                        onClick = { onSelectDm(dm) }
                    )
                }
            }
        }
    }
}

@Composable
private fun SectionLabel(text: String) {
    Text(
        text = text,
        color = ZeroVcColors.TextMuted,
        fontSize = 10.sp,
        fontWeight = FontWeight.Bold,
        letterSpacing = 0.8.sp,
        modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp)
    )
}

@Composable
private fun SidebarRow(
    label: String,
    selected: Boolean,
    e2ee: Boolean,
    badge: String? = null,
    icon: @Composable () -> Unit,
    onClick: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp, vertical = 2.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(if (selected) ZeroVcColors.SurfaceHighest else Color.Transparent)
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        icon()
        Text(
            text = label,
            color = if (selected) ZeroVcColors.TextPrimary else ZeroVcColors.TextSecondary,
            fontSize = 14.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f)
        )
        if (e2ee) {
            Icon(
                imageVector = Icons.Default.Lock,
                contentDescription = "E2EE",
                tint = ZeroVcColors.Success,
                modifier = Modifier.size(13.dp)
            )
        }
        if (badge != null) {
            Text(
                text = badge,
                color = ZeroVcColors.TextMuted,
                fontSize = 11.sp
            )
        }
    }
}

@Composable
private fun MessageList(
    messages: List<FfiMessage>,
    loading: Boolean,
    modifier: Modifier = Modifier
) {
    val listState = rememberLazyListState()

    LaunchedEffect(messages.size) {
        if (messages.isNotEmpty()) {
            listState.scrollToItem(messages.lastIndex)
        }
    }

    Box(modifier = modifier.fillMaxWidth()) {
        if (loading && messages.isEmpty()) {
            CircularProgressIndicator(
                color = ZeroVcColors.Primary,
                modifier = Modifier.align(Alignment.Center)
            )
        } else if (messages.isEmpty()) {
            Text(
                text = "Nenhuma mensagem ainda. Abra o menu lateral para escolher um canal ou DM.",
                color = ZeroVcColors.TextMuted,
                fontSize = 14.sp,
                modifier = Modifier
                    .align(Alignment.Center)
                    .padding(24.dp)
            )
        } else {
            LazyColumn(
                state = listState,
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                items(messages, key = { it.id }) { msg ->
                    MessageItem(msg)
                }
            }
        }
    }
}

@Composable
private fun MessageItem(message: FfiMessage) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.Top
    ) {
        Box(
            modifier = Modifier
                .size(36.dp)
                .clip(CircleShape)
                .background(ZeroVcColors.SurfaceElevated),
            contentAlignment = Alignment.Center
        ) {
            if (!message.author.avatarUrl.isNullOrBlank()) {
                AsyncImage(
                    model = message.author.avatarUrl,
                    contentDescription = message.author.username,
                    modifier = Modifier.fillMaxSize()
                )
            } else {
                Text(
                    text = (message.author.displayName ?: message.author.username).take(1).uppercase(),
                    color = ZeroVcColors.TextPrimary,
                    fontWeight = FontWeight.Bold
                )
            }
        }

        Column(modifier = Modifier.weight(1f)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = message.author.displayName ?: message.author.username,
                    color = ZeroVcColors.TextPrimary,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 14.sp
                )
                if (message.encrypted) {
                    Icon(
                        imageVector = Icons.Default.Lock,
                        contentDescription = "Mensagem criptografada",
                        tint = if (message.decryptionStatus == "error") ZeroVcColors.Warning else ZeroVcColors.Success,
                        modifier = Modifier.size(12.dp)
                    )
                }
                Text(
                    text = message.createdAt.take(16).replace("T", " "),
                    color = ZeroVcColors.TextMuted,
                    fontSize = 11.sp
                )
            }
            Spacer(modifier = Modifier.height(2.dp))
            Text(
                text = message.content,
                color = if (message.decryptionStatus == "error") ZeroVcColors.Warning else ZeroVcColors.TextSecondary,
                fontSize = 14.sp
            )
        }
    }
}

@Composable
private fun MessageComposer(
    text: String,
    sending: Boolean,
    isE2ee: Boolean,
    onTextChange: (String) -> Unit,
    onSend: () -> Unit
) {
    Surface(
        color = ZeroVcColors.Surface,
        modifier = Modifier.fillMaxWidth()
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            OutlinedTextField(
                value = text,
                onValueChange = onTextChange,
                placeholder = {
                    Text(
                        if (isE2ee) "Mensagem criptografada (E2EE)..." else "Escreva uma mensagem...",
                        color = ZeroVcColors.TextMuted,
                        fontSize = 14.sp
                    )
                },
                maxLines = 4,
                shape = RoundedCornerShape(22.dp),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = ZeroVcColors.Primary,
                    unfocusedBorderColor = ZeroVcColors.Border,
                    focusedContainerColor = ZeroVcColors.Background,
                    unfocusedContainerColor = ZeroVcColors.Background,
                    focusedTextColor = ZeroVcColors.TextPrimary,
                    unfocusedTextColor = ZeroVcColors.TextPrimary
                ),
                modifier = Modifier.weight(1f)
            )
            IconButton(
                onClick = onSend,
                enabled = !sending && text.isNotBlank(),
                modifier = Modifier
                    .size(44.dp)
                    .clip(CircleShape)
                    .background(
                        if (text.isNotBlank() && !sending) ZeroVcColors.Primary else ZeroVcColors.SurfaceElevated
                    )
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.Send,
                    contentDescription = "Enviar mensagem",
                    tint = Color.White,
                    modifier = Modifier.size(20.dp)
                )
            }
        }
    }
}

@Composable
private fun ActiveVoiceBar(
    voice: VoiceUiState,
    onToggleMute: () -> Unit,
    onLeave: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(ZeroVcColors.Success.copy(alpha = 0.16f))
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Icon(
            imageVector = Icons.Default.VolumeUp,
            contentDescription = null,
            tint = ZeroVcColors.Success,
            modifier = Modifier.size(20.dp)
        )
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = if (voice.connecting) "Conectando na voz..." else "Voz conectada${if (voice.e2eeEnabled) " • E2EE" else ""}",
                color = ZeroVcColors.Success,
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold
            )
            Text(
                text = voice.channelName ?: voice.roomName.orEmpty(),
                color = ZeroVcColors.TextPrimary,
                fontSize = 13.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
        IconButton(onClick = onToggleMute, enabled = voice.connected) {
            Icon(
                imageVector = if (voice.muted) Icons.Default.MicOff else Icons.Default.Mic,
                contentDescription = if (voice.muted) "Desmutar" else "Mutar",
                tint = if (voice.muted) ZeroVcColors.Warning else ZeroVcColors.TextPrimary
            )
        }
        IconButton(onClick = onLeave) {
            Icon(
                imageVector = Icons.Default.CallEnd,
                contentDescription = "Sair da chamada",
                tint = ZeroVcColors.Danger
            )
        }
    }
}

@Composable
private fun UpdateBanner(
    update: FfiUpdateInfo,
    onOpen: () -> Unit,
    onDismiss: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(ZeroVcColors.Primary.copy(alpha = 0.18f))
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Icon(
            imageVector = Icons.Default.SystemUpdate,
            contentDescription = null,
            tint = ZeroVcColors.Primary,
            modifier = Modifier.size(20.dp)
        )
        Text(
            text = "Nova versão disponível: v${update.version}",
            color = ZeroVcColors.TextPrimary,
            fontSize = 13.sp,
            modifier = Modifier.weight(1f)
        )
        TextButton(onClick = onOpen) {
            Text("Atualizar", color = ZeroVcColors.Primary, fontWeight = FontWeight.Bold)
        }
        IconButton(onClick = onDismiss, modifier = Modifier.size(28.dp)) {
            Icon(
                imageVector = Icons.Default.Close,
                contentDescription = "Fechar",
                tint = ZeroVcColors.TextSecondary,
                modifier = Modifier.size(16.dp)
            )
        }
    }
}

@Composable
private fun InlineAlertBanner(
    text: String,
    color: Color,
    onDismiss: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(color.copy(alpha = 0.15f))
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = text,
            color = color,
            fontSize = 12.sp,
            modifier = Modifier.weight(1f)
        )
        IconButton(onClick = onDismiss, modifier = Modifier.size(26.dp)) {
            Icon(
                imageVector = Icons.Default.Close,
                contentDescription = "Fechar aviso",
                tint = color,
                modifier = Modifier.size(16.dp)
            )
        }
    }
}

@Composable
private fun RecoveryKeyDialog(
    state: RecoveryDialogState,
    onKeyChange: (String) -> Unit,
    onDismiss: () -> Unit,
    onSubmit: () -> Unit
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = ZeroVcColors.Surface,
        title = {
            Text(
                "Restaurar Chave de Recuperação",
                color = ZeroVcColors.TextPrimary,
                fontWeight = FontWeight.Bold,
                fontSize = 17.sp
            )
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    "Cole sua chave de recuperação E2EE para descriptografar mensagens antigas neste dispositivo.",
                    color = ZeroVcColors.TextSecondary,
                    fontSize = 13.sp
                )
                OutlinedTextField(
                    value = state.keyInput,
                    onValueChange = onKeyChange,
                    label = { Text("Chave de recuperação") },
                    singleLine = false,
                    maxLines = 3,
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = ZeroVcColors.Primary,
                        unfocusedBorderColor = ZeroVcColors.Border,
                        focusedTextColor = ZeroVcColors.TextPrimary,
                        unfocusedTextColor = ZeroVcColors.TextPrimary
                    ),
                    modifier = Modifier.fillMaxWidth()
                )
                if (state.error != null) {
                    Text(state.error, color = ZeroVcColors.Danger, fontSize = 12.sp)
                }
            }
        },
        confirmButton = {
            Button(
                onClick = onSubmit,
                enabled = !state.loading,
                colors = ButtonDefaults.buttonColors(containerColor = ZeroVcColors.Primary)
            ) {
                Text(if (state.loading) "Restaurando..." else "Restaurar")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("Cancelar", color = ZeroVcColors.TextSecondary)
            }
        }
    )
}
